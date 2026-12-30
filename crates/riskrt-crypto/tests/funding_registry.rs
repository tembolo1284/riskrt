#![cfg(unix)]
#[path = "support/funding.rs"]
mod support;
use riskrt_crypto::funding::{Error, Movement, Payment, durable::*};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
use support::{Case, sample};

fn window(after: u64, values: &[i128]) -> Case {
    let (mut c, mut p, mut m) = sample();
    c.window.after = after;
    c.window.interval = 1;
    c.window.through = after + values.len() as u64;
    p.window = c.window.clone();
    m.window = c.window.clone();
    p.rows.clear();
    m.rows.clear();
    p.debit = 0;
    p.credit = 0;
    for (i, &v) in values.iter().enumerate() {
        let start = after + i as u64;
        let payment = Payment {
            id: format!("p{start}"),
            start,
            end: start + 1,
            usd_atoms: v,
        };
        p.rows.push(payment.clone());
        m.rows.push(Movement {
            id: format!("c{start}"),
            payment,
        });
        if v < 0 {
            p.debit += v.unsigned_abs()
        } else {
            p.credit += v.unsigned_abs()
        }
    }
    m.debit = p.debit;
    m.credit = p.credit;
    (c, p, m)
}
fn seq() -> Case {
    window(10, &[-5, 7, 0])
}
fn add(b: &mut Store, (c, p, m): Case) -> Result<usize, Failure> {
    b.ingest(&c, 1000000, &p, &m)
}
struct Lab(PathBuf, PathBuf, Series);
impl Lab {
    fn new(case: &Case) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "riskrt-funding-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(
            root.join("primary"),
            root.join("copy"),
            Series {
                history: 123,
                first: case.0.clone(),
            },
        )
    }
    fn create(&self) -> Store {
        Store::create(&self.0, &self.1, self.2.clone()).unwrap()
    }
    fn recover(&self, n: usize) -> Result<Store, Failure> {
        Store::recover(&self.0, &self.1, self.2.clone(), n, 1000000)
    }
    fn files(&self) -> [PathBuf; 2] {
        [self.0.join("events.bin"), self.1.join("retained.bin")]
    }
    fn bytes(&self) -> [Vec<u8>; 2] {
        self.files().map(|f| fs::read(f).unwrap())
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

#[test]
fn restart_overlaps_repeat_without_writes() {
    let l = Lab::new(&seq());
    let mut b = l.create();
    assert!(l.recover(0).is_err());
    assert_eq!(add(&mut b, seq()).unwrap(), 3);
    drop(b);
    let mut b = l.recover(3).unwrap();
    assert_eq!(add(&mut b, window(11, &[7, 0, -1, 8])).unwrap(), 2);
    let v = Totals {
        count: 5,
        through: 15,
        debit: 6,
        credit: 15,
        net: 9,
    };
    assert_eq!(b.view().unwrap(), v);
    drop(b);
    let saved = l.bytes();
    let mut b = l.recover(5).unwrap();
    assert_eq!(add(&mut b, seq()).unwrap(), 0);
    let mut x = window(10, &[-5, 7, 0, -1, 8]);
    x.1.rows.reverse();
    x.2.rows.push(x.2.rows[0].clone());
    assert_eq!(add(&mut b, x).unwrap(), 0);
    assert_eq!(b.event(13).unwrap().unwrap().payment.usd_atoms, 0);
    assert_eq!(b.view().unwrap(), v);
    assert_eq!(saved, l.bytes());
}

#[test]
fn conflict_or_gap_rejects_entire_window() {
    let l = Lab::new(&seq());
    add(&mut l.create(), seq()).unwrap();
    let mut b = l.recover(3).unwrap();
    let saved = l.bytes();
    for mut x in [
        window(12, &[1, 8]),
        window(14, &[8]),
        window(9, &[0, -5]),
        window(11, &[8, -1, 5]),
    ] {
        x.1.rows.reverse();
        assert!(add(&mut b, x).is_err())
    }
    let mut x = window(13, &[1, 2]);
    x.1.rows[1].id = "p10".into();
    x.2.rows[1].payment = x.1.rows[1].clone();
    assert!(matches!(
        add(&mut b, x),
        Err(Failure::Review(Error::Identity))
    ));
    let mut x = window(13, &[1, 2]);
    x.2.rows[1].id = "c10".into();
    assert!(add(&mut b, x).is_err());
    let mut x = window(13, &[1]);
    x.0.cash_source = 52;
    x.2.source = 52;
    assert!(add(&mut b, x).is_err());
    assert_eq!(saved, l.bytes());
    assert_eq!(add(&mut b, window(13, &[1])).unwrap(), 1);
}

#[test]
fn overflow_across_accepted_windows_is_atomic() {
    for (first, next) in [
        (vec![i128::MAX], 1),
        (vec![i128::MIN], -1),
        (vec![i128::MIN, i128::MAX], i128::MIN),
    ] {
        let x = window(10, &first);
        let l = Lab::new(&x);
        let mut b = l.create();
        add(&mut b, x).unwrap();
        let t = b.view().unwrap();
        let saved = l.bytes();
        assert!(matches!(
            add(&mut b, window(t.through, &[next])),
            Err(Failure::Review(Error::Overflow))
        ));
        assert_eq!(b.view().unwrap(), t);
        assert_eq!(saved, l.bytes());
        drop(b);
        assert_eq!(l.recover(t.count).unwrap().view().unwrap(), t);
    }
}

#[test]
fn reject_either_missing_suffix_and_joint_rollback() {
    let l = Lab::new(&seq());
    let mut b = l.create();
    add(&mut b, seq()).unwrap();
    let before = l.bytes();
    add(&mut b, window(13, &[4])).unwrap();
    drop(b);
    let after = l.bytes();
    for (i, f) in l.files().iter().enumerate() {
        fs::write(f, &before[i]).unwrap();
        assert!(l.recover(3).is_err());
        fs::write(f, &after[i]).unwrap()
    }
    for (f, data) in l.files().into_iter().zip(before) {
        fs::write(f, data).unwrap()
    }
    assert!(matches!(l.recover(4), Err(Failure::Rollback)));
}

#[test]
fn torn_or_corrupt_frame_never_repaired() {
    let l = Lab::new(&seq());
    add(&mut l.create(), seq()).unwrap();
    let f = &l.files()[0];
    let bytes = fs::read(f).unwrap();
    for len in 0..bytes.len() {
        fs::write(f, &bytes[..len]).unwrap();
        assert!(l.recover(0).is_err());
        assert_eq!(fs::metadata(f).unwrap().len(), len as u64);
    }
    let mut bad = bytes;
    *bad.last_mut().unwrap() ^= 1;
    fs::write(f, bad).unwrap();
    assert!(l.recover(0).is_err());
}

#[test]
fn matched_totals_do_not_hide_changed_evidence() {
    let a = Lab::new(&seq());
    let b = Lab::new(&seq());
    add(&mut a.create(), seq()).unwrap();
    let mut x = seq();
    x.2.rows[0].id = "replacement".into();
    add(&mut b.create(), x).unwrap();
    fs::copy(&b.files()[1], &a.files()[1]).unwrap();
    assert!(a.recover(3).is_err());
}

#[test]
fn history_identity_clock_and_locks() {
    let mut l = Lab::new(&seq());
    assert!(Store::create(&l.0, &l.0, l.2.clone()).is_err());
    let mut b = l.create();
    add(&mut b, seq()).unwrap();
    drop(b);
    assert!(Store::recover(&l.0, &l.1, l.2.clone(), 3, 12).is_err());
    l.2.history += 1;
    assert!(l.recover(0).is_err());
    l.2.history -= 1;
    l.2.first.window.scope.account_id = "other".into();
    assert!(l.recover(0).is_err());
    l.2.first.window.scope.account_id = "a1".into();
    let b = l.recover(3).unwrap();
    let f = &l.files()[0];
    fs::hard_link(f, l.0.join("alias")).unwrap();
    assert!(b.view().is_err());
    drop(b);
    assert!(l.recover(3).is_err());
}

#[test]
fn maximum_window_and_multiframe_replay() {
    let x = window(10, &[1; 4096]);
    let l = Lab::new(&x);
    assert_eq!(add(&mut l.create(), x).unwrap(), 4096);
    let mut b = l.recover(4096).unwrap();
    assert_eq!(add(&mut b, window(4105, &[1, -4096])).unwrap(), 1);
    assert_eq!(b.view().unwrap().net, 0);
    drop(b);
    assert_eq!(l.recover(4097).unwrap().view().unwrap().count, 4097);
}
