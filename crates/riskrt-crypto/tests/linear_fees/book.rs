use super::*;
use common::Temp;
use registry::{Claim, Policy, Registry, Totals};

fn policy() -> Policy {
    let l = Lab::new();
    Policy {
        scope: data(l.cp.clone()).1.package.scope,
        history: 500,
        sources: [11, 22],
        max_rows: 6,
    }
}
fn claim(h: u128, f: u128, m: u128, amount: i128) -> Claim {
    let l = Lab::new();
    let (c, w, mut x) = setup_at(&l, h);
    let saved = l.bytes();
    for (a, b) in x.0.rows.iter_mut().zip(&mut x.1.rows) {
        a.id += f;
        b.id += m;
        b.fee_id = a.id;
    }
    x.0.rows[0].atoms = amount;
    x.1.rows[0].atoms = amount;
    x.0.debit = amount.unsigned_abs();
    x.1.debit = x.0.debit;
    let r = w.linear_fees(T, evidence(&x)).unwrap();
    drop(w);
    x.0.rows.reverse();
    x.1.rows.extend_from_within(..);
    let check = |pin: &[u8]| Claim::linear(&c, &l.primary.0, T, evidence(&x), pin);
    assert!(matches!(
        check(&r.checkpoint()[1..]),
        Err(Error::Checkpoint)
    ));
    let q = check(r.checkpoint()).unwrap();
    assert_eq!(saved, l.bytes());
    q
}
fn bytes(a: &Path, b: &Path) -> [Vec<u8>; 2] {
    [a, b].map(|p| fs::read(p.join("fees.bin")).unwrap())
}

#[test]
fn uniqueness_and_recovery() {
    let _guard = SERIAL.lock().unwrap();
    let (a, b) = (Temp::new(), Temp::new());
    let (p, q) = (&a.0, &b.0);
    let history = [claim(73, 0, 0, -D), claim(74, 10, 10, -D)];
    let [first, next] = &history;
    let read = |archive: &[Claim]| Registry::recover(p, q, policy(), archive);
    let mut s = Registry::create(p, q, policy()).unwrap();
    assert!(s.register(first).unwrap());
    assert!(read(&history[..1]).is_err());
    let one = bytes(p, q);
    drop(s);
    let mut s = read(&history[..1]).unwrap();
    assert!(!s.register(first).unwrap());
    assert!(matches!(
        s.register(&claim(73, 10, 10, -D)),
        Err(Error::Conflict)
    ));
    for x in [claim(74, 0, 10, -D), claim(74, 10, 0, -D)] {
        assert!(matches!(s.register(&x), Err(Error::Identity)));
    }
    assert_eq!(bytes(p, q), one);
    assert!(s.register(next).unwrap());
    let t = Totals {
        packages: 2,
        rows: 6,
        debit: 2 * D as u128,
        credit: 2 * C as u128,
        net: 2 * (C - D),
    };
    assert_eq!(s.totals().unwrap(), t);
    let both = bytes(p, q);
    assert!(matches!(
        s.register(&claim(75, 20, 20, -D)),
        Err(Error::Capacity)
    ));
    drop(s);
    assert!(read(&history[..1]).is_err());
    assert!(read(&[next.clone(), first.clone()]).is_err());
    assert!(read(&[first.clone(), first.clone()]).is_err());
    assert!(read(&[first.clone(), claim(74, 10, 40, -D)]).is_err());
    assert!(
        Registry::recover(
            p,
            q,
            Policy {
                history: 501,
                ..policy()
            },
            &history
        )
        .is_err()
    );
    let mut s = read(&history).unwrap();
    assert_eq!(s.totals().unwrap(), t);
    assert!(!s.register(first).unwrap());
    assert!(matches!(
        s.register(&claim(75, 10, 20, -D)),
        Err(Error::Identity)
    ));
    drop(s);
    assert_eq!(bytes(p, q), both);
    for (i, file) in [p, q].map(|x| x.join("fees.bin")).iter().enumerate() {
        let mut corrupt = both[i].clone();
        corrupt[100] ^= 1;
        for broken in [&corrupt[..], &both[i][..both[i].len() - 1], &one[i][..]] {
            fs::write(file, broken).unwrap();
            assert!(read(&history).is_err());
            assert_eq!(fs::read(file).unwrap(), broken);
        }
        fs::write(file, &both[i]).unwrap();
    }
    for (root, old) in [p, q].into_iter().zip(one) {
        fs::write(root.join("fees.bin"), old).unwrap()
    }
    assert!(read(&history).is_err());
    println!("PASS fee registry {t:?} retries unchanged and rollback refused");
}

#[test]
fn binding_and_overflow() {
    let _guard = SERIAL.lock().unwrap();
    let a = Temp::new();
    let b = Temp::new();
    let x = claim(73, 0, 0, i128::MIN);
    let y = claim(74, 10, 10, i128::MIN);
    assert!(Registry::create(&a.0, &a.0, policy()).is_err());
    assert!(
        Registry::create(
            &a.0,
            &b.0,
            Policy {
                sources: [11, 11],
                ..policy()
            }
        )
        .is_err()
    );
    let mut live = policy();
    live.scope.environment = LedgerEnvironment::Live;
    assert!(matches!(
        Registry::create(&a.0, &b.0, live),
        Err(Error::Binding)
    ));
    for mut policy in [
        policy(),
        Policy {
            sources: [11, 23],
            ..policy()
        },
    ] {
        if policy.sources == [11, 22] {
            policy.scope.portfolio_id = "other".into()
        }
        let (p, q) = (Temp::new(), Temp::new());
        let mut book = Registry::create(&p.0, &q.0, policy).unwrap();
        assert!(matches!(book.register(&x), Err(Error::Binding)));
    }
    let mut book = Registry::create(&a.0, &b.0, policy()).unwrap();
    book.register(&x).unwrap();
    let before = bytes(&a.0, &b.0);
    for z in [y, claim(74, 10, 10, -D)] {
        assert!(matches!(book.register(&z), Err(Error::Overflow)));
    }
    assert_eq!(bytes(&a.0, &b.0), before);
    assert_eq!(book.totals().unwrap().packages, 1);
    let copy = b.0.join("fees.bin");
    fs::rename(&copy, b.0.join("old")).unwrap();
    fs::write(copy, &before[1]).unwrap();
    assert!(book.totals().is_err() && book.register(&x).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn process() {
    let _guard = SERIAL.lock().unwrap();
    if let Some(root) = env::var_os("RISKRT_FEE_BOOK_READ") {
        let p = Path::new(&root);
        let (c, _, x) = data(Checkpoint::new(env::var_os("RISKRT_FEE_COPY").unwrap(), 73).unwrap());
        let entry = Claim::linear(
            &c,
            p,
            T,
            evidence(&x),
            include_bytes!("../support/linear-fees-v1.bin"),
        )
        .unwrap();
        let a = p.with_file_name("fees");
        let b = p.with_file_name("copy");
        if env::var_os("RISKRT_FEE_FAULT").is_some() {
            let (u, v) = (Temp::new(), Temp::new());
            let mut s = Registry::create(&u.0, &v.0, policy()).unwrap();
            assert!(matches!(s.register(&entry), Err(Error::Journal(_))));
            assert_eq!(bytes(&u.0, &v.0)[0].len(), 512);
            assert!(s.totals().is_err() && s.register(&entry).is_err());
            drop(s);
            assert!(Registry::recover(&u.0, &v.0, policy(), &[]).is_err());
        } else {
            let mut s = Registry::recover(&a, &b, policy(), std::slice::from_ref(&entry)).unwrap();
            assert!(!s.register(&entry).unwrap());
            assert_eq!(s.totals().unwrap().net, C - D);
        }
        return;
    }
    let l = Lab::new();
    let (c, w, x) = setup(&l);
    drop(w);
    let p = &l.primary.0;
    let a = p.with_file_name("fees");
    let b = p.with_file_name("copy");
    let mut s = Registry::create(&a, &b, policy()).unwrap();
    s.register(
        &Claim::linear(
            &c,
            p,
            T,
            evidence(&x),
            include_bytes!("../support/linear-fees-v1.bin"),
        )
        .unwrap(),
    )
    .unwrap();
    drop(s);
    let saved = bytes(&a, &b);
    for fault in [false, true] {
        let mut cmd = Command::new("bash");
        cmd.arg("-c")
            .arg(if fault {
                r#"trap '' XFSZ && exec prlimit --fsize=512 -- "$1" --exact book::process"#
            } else {
                r#"exec "$1" --exact book::process"#
            })
            .arg("child")
            .arg(env::current_exe().unwrap())
            .env_remove("BASH_ENV")
            .env_remove("RISKRT_FEE_FAULT")
            .env("RISKRT_FEE_BOOK_READ", p)
            .env("RISKRT_FEE_COPY", &l.archive.0);
        if fault {
            cmd.env("RISKRT_FEE_FAULT", "1");
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains("1 passed"),
            "{out:?}"
        );
    }
    assert_eq!(bytes(&a, &b), saved);
    println!("PASS fee registry restart and partial write refusal");
}
#[test]
fn multiple_frames() {
    let _guard = SERIAL.lock().unwrap();
    let l = Lab::new();
    let (mut c, mut r, mut x) = data(l.cp.clone());
    let id = &r.package.change.instrument_id;
    let k = c.opening.universe.linear.get_mut(id).unwrap();
    k.units.quantity_scale = 4;
    let row = c.opening.snapshot.linear.get_mut(id).unwrap();
    row.mark.units = k.units;
    row.position.units = k.units;
    r.package.change.contracts_delta = -100;
    let cut = &mut x.0.cut;
    cut.signed_contracts = -100;
    cut.sequence = 46;
    cut.end.cancelled = 60;
    cut.contract = k.clone();
    x.1.cut = cut.clone();
    let f = x.0.rows[0].fill;
    x.0.rows.clear();
    x.1.rows.clear();
    for i in 1..=40u64 {
        let id = u128::from(i);
        let atoms = match i {
            1 => -D,
            2 => C,
            _ => 0,
        };
        x.0.rows.push(Fee {
            id,
            atoms,
            fill: PairFill {
                match_id: i,
                leaves: 100 - i,
                ..f
            },
        });
        x.1.rows.push(Cash {
            id,
            fee_id: id,
            match_id: i,
            atoms,
        });
    }
    let (c, w, x) = build(&l, c, r, x);
    let r = w.linear_fees(T, evidence(&x)).unwrap();
    drop(w);
    assert!(r.checkpoint().len() > 4000);
    let claim = Claim::linear(&c, &l.primary.0, T, evidence(&x), r.checkpoint()).unwrap();
    let (a, b) = (Temp::new(), Temp::new());
    let p = Policy {
        max_rows: 40,
        ..policy()
    };
    let mut s = Registry::create(&a.0, &b.0, p.clone()).unwrap();
    assert!(s.register(&claim).unwrap());
    drop(s);
    let s = Registry::recover(&a.0, &b.0, p, &[claim]).unwrap();
    assert_eq!(s.totals().unwrap().rows, 40);
}
