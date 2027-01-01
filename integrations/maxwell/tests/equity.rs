#![cfg(unix)]
#[path = "../../../crates/riskrt-crypto/tests/support/paper.rs"]
mod fixture;
use riskrt_crypto::{
    Asset, USD_ATOMS_PER_CENT as C, USD_ATOMS_PER_DOLLAR as USD,
    ledger::durable::paper::{PaperCoordinator, equity::*, portfolio::Cut},
};
use riskrt_maxwell::{Marks, Time};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

// Fork can temporarily inherit another test's journal descriptors.
static FORK: std::sync::RwLock<()> = std::sync::RwLock::new(());
const START: u64 = 1_798_286_400;
const NS: u64 = 1_000_000_000;
const OPEN: u128 = 10_000 * USD;
const DATA: &str = include_str!("drill.spot1");
struct Lab(PathBuf);
impl Lab {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "eq12-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn open(&self, p: Policy, x: Option<&[Sample]>) -> Result<History, Error> {
        let a = self.0.join("a");
        let b = self.0.join("b");
        match x {
            None => History::create(&a, &b, p),
            Some(v) => History::recover(&a, &b, p, v),
        }
    }
    fn paths(&self) -> [PathBuf; 2] {
        ["a", "b"].map(|s| self.0.join(s).join("equity.bin"))
    }
    fn bytes(&self) -> [Vec<u8>; 2] {
        self.paths().map(|p| fs::read(p).unwrap())
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn policy() -> Policy {
    Policy {
        scope: fixture::scenario().genesis.ledger.scope,
        history: 1201,
        version: 1,
        sources: [81, 9],
        session: 42,
        opening: OPEN,
        max_age_ns: NS,
        exit_bps: 10,
    }
}
fn at(i: u64) -> Time {
    let wall = (START + i) * NS + 4;
    Time { wall, mono: wall }
}
fn tape() -> Marks {
    let mut m = Marks::new(42, true, 0).unwrap();
    for l in DATA.split_inclusive('\n').take(5) {
        m.push(l.as_bytes(), at(0)).unwrap();
    }
    m
}
fn wallet(i: usize) -> Wallet {
    let (ledger, journal, held) = [(1, 1, 0), (2, 2, 5050), (3, 4, 3030), (4, 5, 0), (4, 5, 0)][i];
    let filled = i >= 2;
    Wallet {
        cut: Cut {
            scope: policy().scope,
            policy: 1,
            ledger,
            journal,
            market: i as u64 + 5,
            account_source: 81,
            mark_source: 9,
        },
        number: i as u64 + 1,
        observed_ns: at([0, 1, 3, 4, 86400][i]).wall,
        complete: true,
        cash: if filled { OPEN - 2020 * C } else { OPEN },
        held: held * C,
        btc_e8: if filled { 40000 } else { 0 },
        fees: if filled { 20 * C } else { 0 },
    }
}
fn samples(size: u64) -> Vec<Sample> {
    series(size, OPEN, 0)
}
fn series(size: u64, capital: u128, extra: u128) -> Vec<Sample> {
    let lab = Lab::new();
    let path = lab.0.join("paper");
    let mut s = fixture::scenario();
    s.genesis.ledger.cash_usd_atoms = capital;
    s.fill.fee_usd_atoms += extra;
    s.terminal.cumulative_fee_usd_atoms += extra;
    s.command.now = START + 1;
    s.command
        .market
        .marks
        .get_mut(&Asset::Btc)
        .unwrap()
        .observed_at = START + 1;
    s.command.intent.requested_expires_at = START + 10;
    s.fill.executed_at = START + 3;
    s.terminal.terminal_at = START + 4;
    let mut p = PaperCoordinator::create(&path, s.genesis).unwrap();
    let mut m = tape();
    let account = |i| {
        let mut w = wallet(i);
        if i >= 2 {
            w.fees += extra;
            w.held = if i == 2 { 3030 * C - extra } else { 0 };
        }
        w.cash = capital - (OPEN - w.cash) - if i >= 2 { extra } else { 0 };
        w
    };
    let mut rows = vec![m.paper_equity(&p, account(0), at(0)).unwrap()];
    let a = p.admit(s.command).unwrap();
    for i in 1..5 {
        if i == 2 {
            p.consume(a.intent.clone(), START + 2).unwrap();
            p.apply_fill(s.fill.clone()).unwrap();
        }
        if i == 3 {
            p.reconcile_terminal(s.terminal.clone()).unwrap();
        }
        let w = account(i);
        let n = i + 5;
        let seq = n - 1;
        let t = w.observed_ns;
        let bid = [0, 50000, 50000, 60000, 45000][i] * 100_000_000u64;
        let ask = bid + 1_000_000;
        let row = format!(
            "SPOT1 n={n} product=BTC-USD stream=9 session=42 sequence={seq} receive_ns={t} exchange_ns={t} price_dp=8 size_dp=8 frame=Update state=quote bid_e8={bid} bid_size_e8={size} ask_e8={ask} ask_size_e8=1 book_age_ns=0 ttl_ns=3000000000\n"
        );
        let now = Time { wall: t, mono: t };
        m.push(row.as_bytes(), now).unwrap();
        let original = fs::read(&path).unwrap();
        rows.push(m.paper_equity(&p, w, now).unwrap());
        assert_eq!(original, fs::read(&path).unwrap());
    }
    rows
}

#[test]
fn bridge() {
    let _guard = FORK.read().unwrap();
    let x = samples(40000);
    let l = Lab::new();
    let mut h = l.open(policy(), None).unwrap();
    let values = [
        OPEN,
        OPEN,
        OPEN - 22 * C,
        OPEN + 3776 * (USD / 1000),
        OPEN - 2218 * (USD / 1000),
    ];
    for (i, row) in x.iter().enumerate() {
        assert!(h.record(row).unwrap());
        let r = h.last().unwrap().unwrap();
        assert_eq!(r.number(), i as u64 + 1);
        assert_eq!(r.equity(), values[i]);
        assert_eq!(r.high(), *values[..=i].iter().max().unwrap());
        if i == 2 {
            assert_eq!(r.proceeds(), (20 * USD, 2 * C))
        }
        let before = l.bytes();
        assert!(!h.record(row).unwrap());
        assert!(l.open(policy(), Some(&x[..=i])).is_err());
        drop(h);
        h = l.open(policy(), Some(&x[..=i])).unwrap();
        assert_eq!(h.last().unwrap(), Some(r));
        assert_eq!(before, l.bytes())
    }
    let r = h.last().unwrap().unwrap();
    assert_eq!(r.drawdown(), (5994 * (USD / 1000), values[3]));
    println!(
        "PASS USD18 equity={} high={} loss={} holds and fees counted once",
        r.equity(),
        r.high(),
        r.drawdown().0
    );
}

#[test]
fn bad_inputs() {
    let _guard = FORK.read().unwrap();
    let l = Lab::new();
    let mut s = fixture::scenario();
    s.genesis.ledger.cash_usd_atoms = OPEN;
    let p = PaperCoordinator::create(l.0.join("paper"), s.genesis).unwrap();
    let mut m = tape();
    for i in 0..10 {
        let mut w = wallet(0);
        match i {
            0 => w.cash += 1,
            1 => w.held += 1,
            2 => w.btc_e8 += 1,
            3 => w.fees += 1,
            4 => w.cut.ledger += 1,
            5 => w.cut.market += 1,
            6 => w.cut.journal += 1,
            7 => w.cut.scope.account_id.push('x'),
            8 => w.complete = false,
            _ => w.cut.policy += 1,
        }
        assert!(m.paper_equity(&p, w, at(0)).is_err())
    }
    let mut h = l.open(policy(), None).unwrap();
    for i in 0..6 {
        let mut w = wallet(0);
        match i {
            0 => w.observed_ns -= NS + 1,
            1 => w.observed_ns += 1,
            2 => w.cut.account_source = 10,
            3 => w.cut.mark_source = 10,
            4 => w.number = 0,
            _ => w.number = 2,
        }
        assert!(h.record(&m.paper_equity(&p, w, at(0)).unwrap()).is_err())
    }
    let mut stale = tape();
    assert!(stale.paper_equity(&p, wallet(0), at(3)).is_err());
    m.push(DATA.split_inclusive('\n').nth(5).unwrap().as_bytes(), at(1))
        .unwrap();
    assert!(m.paper_equity(&p, wallet(0), at(1)).is_err());
    assert_eq!(h.last().unwrap(), None);
}
#[test]
fn depth_and_order() {
    let _guard = FORK.read().unwrap();
    let l = Lab::new();
    let mut h = l.open(policy(), None).unwrap();
    let x = samples(39999);
    for row in &x[..2] {
        h.record(row).unwrap();
    }
    let before = l.bytes();
    assert!(matches!(h.record(&x[2]), Err(Error::Depth)));
    assert!(matches!(h.record(&x[0]), Err(Error::Order)));
    assert!(h.record(&samples(40000)[3]).is_err());
    assert_eq!(before, l.bytes());
    assert_eq!(h.last().unwrap().unwrap().number(), 2);
}
#[test]
fn damage() {
    let _guard = FORK.read().unwrap();
    let l = Lab::new();
    let x = samples(40000);
    let mut h = l.open(policy(), None).unwrap();
    for r in &x[..3] {
        h.record(r).unwrap();
    }
    let earlier = l.bytes();
    for r in &x[3..] {
        h.record(r).unwrap();
    }
    let good = l.bytes();
    drop(h);
    let recover = |v: &[Sample]| l.open(policy(), Some(v));
    assert!(recover(&x[..4]).is_err());
    assert!(recover(&samples(40001)).is_err());
    let mut p = policy();
    p.exit_bps += 1;
    assert!(l.open(p, Some(&x)).is_err());
    for i in 0..2 {
        let mut damaged = good.clone();
        damaged[i].pop();
        for bytes in [&damaged[i], &earlier[i]] {
            fs::write(&l.paths()[i], bytes).unwrap();
            assert!(recover(&x).is_err());
            assert_eq!(&l.bytes()[i], bytes)
        }
        fs::write(&l.paths()[i], &good[i]).unwrap()
    }
    assert!(recover(&x).is_ok());
    for (path, bytes) in l.paths().into_iter().zip(earlier) {
        fs::write(path, bytes).unwrap()
    }
    assert!(recover(&x).is_err());
    println!("PASS divergent, torn and dual rollback refused")
}

#[test]
fn atom_and_overflow() {
    let _guard = FORK.read().unwrap();
    let a = Lab::new();
    let mut h = a.open(policy(), None).unwrap();
    for row in series(40000, OPEN, 1) {
        h.record(&row).unwrap();
    }
    let r = h.last().unwrap().unwrap();
    assert_eq!(r.high(), OPEN + 3776 * (USD / 1000) - 1);
    assert_eq!(r.equity(), OPEN - 2218 * (USD / 1000) - 1);
    let b = Lab::new();
    let p = Policy {
        opening: u128::MAX,
        ..policy()
    };
    let mut h = b.open(p, None).unwrap();
    let rows = series(40000, u128::MAX, 0);
    for row in &rows[..3] {
        h.record(row).unwrap();
    }
    let before = b.bytes();
    assert!(matches!(h.record(&rows[3]), Err(Error::Overflow)));
    assert_eq!(b.bytes(), before);
}
#[test]
fn process() {
    let _guard = FORK.write().unwrap();
    use std::process::Command;
    let x = samples(40000);
    if std::env::var_os("RISKRT_EQ12_CHILD").is_some() {
        let mut h = History::recover("a".as_ref(), "b".as_ref(), policy(), &x[..4]).unwrap();
        assert_eq!(
            h.last().unwrap().unwrap().equity(),
            OPEN + 3776 * (USD / 1000)
        );
        assert!(!h.record(&x[3]).unwrap());
        assert!(h.record(&x[4]).unwrap());
        return;
    }
    let l = Lab::new();
    let mut h = l.open(policy(), None).unwrap();
    for s in &x[..4] {
        h.record(s).unwrap();
    }
    drop(h);
    assert!(
        Command::new(std::env::current_exe().unwrap())
            .current_dir(&l.0)
            .env("RISKRT_EQ12_CHILD", "1")
            .args(["--exact", "process"])
            .status()
            .unwrap()
            .success()
    );
    let r = l.open(policy(), Some(&x)).unwrap().last().unwrap().unwrap();
    assert_eq!(r.drawdown().0, 5994 * (USD / 1000));
    println!("PASS fresh process restored peak and continued across UTC day");
}

#[cfg(target_os = "linux")]
#[test]
fn partial_write() {
    let _guard = FORK.write().unwrap();
    if std::env::var_os("RISKRT_EQ12_LIMIT").is_none() {
        let child = std::process::Command::new("bash")
            .args([
                "-c",
                r#"trap '' XFSZ && exec prlimit --fsize=512 -- "$1" --exact partial_write"#,
                "child",
            ])
            .arg(std::env::current_exe().unwrap())
            .env_remove("BASH_ENV")
            .env("RISKRT_EQ12_LIMIT", "1")
            .output()
            .unwrap();
        assert!(child.status.success(), "{child:?}");
        println!("PASS partial equity write poisoned handle and refused recovery");
        return;
    }
    let l = Lab::new();
    let mut s = fixture::scenario();
    s.genesis.ledger.cash_usd_atoms = OPEN;
    let p = PaperCoordinator::create(l.0.join("paper"), s.genesis).unwrap();
    let mut h = l.open(policy(), None).unwrap();
    let mut m = tape();
    let x = m.paper_equity(&p, wallet(0), at(0)).unwrap();
    h.record(&x).unwrap();
    let t = at(1).wall;
    let line = format!(
        "SPOT1 n=6 product=BTC-USD stream=9 session=42 sequence=5 receive_ns={t} exchange_ns={t} price_dp=8 size_dp=8 frame=Update state=quote bid_e8=5000000000000 bid_size_e8=1 ask_e8=5000001000000 ask_size_e8=1 book_age_ns=0 ttl_ns=3000000000\n"
    );
    m.push(line.as_bytes(), at(1)).unwrap();
    let mut w = wallet(0);
    w.number = 2;
    w.cut.market = 6;
    w.observed_ns = t;
    let y = m.paper_equity(&p, w, at(1)).unwrap();
    assert!(matches!(h.record(&y), Err(Error::Storage(_))));
    assert_eq!(l.bytes()[0].len(), 512);
    assert!(matches!(h.last(), Err(Error::Poisoned)));
    assert!(matches!(h.record(&y), Err(Error::Poisoned)));
    drop(h);
    assert!(l.open(policy(), Some(&[x])).is_err());
}

#[test]
fn sizing_replay() {
    use sizing::{Failure, Long, Outcome, Scale};
    let _guard = FORK.read().unwrap();
    let l = Lab::new();
    let x = samples(40000);
    let p = Long {
        lots: 1_041_666,
        entry_cents: 10_000_000,
        stop_cents: 9_800_000,
        slip_cents: 20_000,
        target_cents: 11_000_000,
        fees_bps: Some([20, 0]),
    };
    let q = Long {
        lots: p.lots + 1,
        ..p
    };
    let f = |h: &History, i: usize, v| h.size_long(&x[i], v, Scale::Full);
    let mut h = l.open(policy(), None).unwrap();
    assert!(matches!(f(&h, 0, p), Err(Failure::NoSample)));
    assert!(h.record(&x[0]).unwrap());
    let before = l.bytes();
    let ok = f(&h, 0, p).unwrap();
    let no = f(&h, 0, q).unwrap();
    assert_eq!(
        (ok.observation, ok.equity, ok.estimate.budget),
        (1, OPEN, 25 * USD)
    );
    assert_eq!(
        (ok.estimate.max_lots, ok.estimate.loss, ok.estimate.outcome),
        (p.lots, 24_999_984_000_000_000_000, Outcome::WithinModel)
    );
    assert_eq!(
        (
            no.proposal,
            no.estimate.max_lots,
            no.estimate.loss,
            no.estimate.outcome
        ),
        (q, p.lots, 25_000_008_000_000_000_000, Outcome::TradeBudget)
    );
    assert_eq!(before, l.bytes());
    drop(h);
    let mut h = l.open(policy(), Some(&x[..1])).unwrap();
    assert_eq!(f(&h, 0, p).unwrap(), ok);
    assert_eq!(f(&h, 0, q).unwrap(), no);
    assert_eq!(before, l.bytes());
    for (i, row) in x.iter().enumerate().skip(1) {
        assert!(h.record(row).unwrap());
        assert!(matches!(f(&h, 0, p), Err(Failure::WrongSample)));
        assert!(matches!(f(&h, i, p), Err(Failure::Busy)));
    }
    println!(
        "PASS sizing USD18 budget={} max={} loss={} next={} rejected unchanged journals",
        ok.estimate.budget, ok.estimate.max_lots, ok.estimate.loss, no.estimate.loss
    );
}

#[path = "equity/capacity.rs"]
mod risk_cases;

#[path = "equity/ladder.rs"]
mod ladder_cases;

#[path = "equity/recovery.rs"]
mod recovery_cases;

#[path = "equity/bracket.rs"]
mod bracket_cases;
