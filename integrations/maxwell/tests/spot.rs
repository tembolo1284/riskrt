use riskrt_crypto::Asset::{Btc, Eth, Sol};
use riskrt_maxwell::*;
const DATA: &[u8] = include_bytes!("drill.spot1");
const RX: u64 = 1_798_286_400_000_000_004;
const TTL: u64 = 2_998_999_998;
fn rows() -> Vec<&'static str> {
    std::str::from_utf8(DATA)
        .unwrap()
        .split_inclusive('\n')
        .collect()
}
fn at(delay: u64, mono: u64) -> Time {
    Time {
        wall: RX + delay,
        mono,
    }
}
fn prefix(n: usize) -> Marks {
    let mut m = Marks::new(42, true, 5).unwrap();
    for row in &rows()[..n] {
        m.push(row.as_bytes(), at(7, 0)).unwrap();
    }
    m
}
#[test]
fn drill() {
    let read = |b: &[u8], d| replay(b, 42, d, [1, 100_000_001, u64::MAX]);
    let v = read(DATA, true).unwrap();
    assert_eq!(v, read(DATA, true).unwrap());
    assert_eq!(v.len(), 4);
    for (j, ((m, a), id)) in v
        .iter()
        .zip([Btc, Eth, Sol, Eth])
        .zip([42, 45, 48, 46])
        .enumerate()
    {
        let x = m.exposure;
        assert_eq!(
            (x.asset, m.session, m.sequence, m.publication),
            (a, id, 4, 5 + j as u64 * 6)
        );
        assert_eq!(
            (m.book_ns, m.received_ns, m.top.bid_size),
            (RX - 1, RX, id * 1_000_000)
        );
        assert_eq!((x.mark_ticks, x.available_lots), (4_691_800, 0));
        assert_eq!(
            x.marked_position_cents,
            (u128::from(x.position_lots) * 4_691_800).div_ceil(100_000_000)
        );
    }
    let normal = rows()[..18].concat();
    assert_eq!(read(normal.as_bytes(), false).unwrap(), v[..3]);
    assert!(read(DATA, false).is_err());
    assert!(replay(DATA, 43, true, [0; 3]).is_err());
    for n in 0..DATA.len() {
        assert!(read(&DATA[..n], true).is_err())
    }
    println!("PASS SPOT1 24 records, BTC ETH SOL ETH, exact cents, all prefixes refused");
}
#[test]
fn deadlines() {
    let left = TTL - 12;
    let mut m = prefix(5);
    assert!(m.mark(Btc, 1, at(7, left - 1)).unwrap().is_some());
    assert!(m.mark(Btc, 1, at(7, left)).unwrap().is_none());
    assert_eq!(m.mark(Btc, 1, at(7, 0)), Err(Error::Clock));
    assert_eq!(m.mark(Btc, 1, at(7, left)), Err(Error::Closed));
    let mut m = prefix(5);
    assert!(m.mark(Btc, 1, at(TTL - 6, 1)).unwrap().is_some());
    assert!(m.mark(Btc, 1, at(TTL - 5, 1)).unwrap().is_none());
    assert_eq!(m.mark(Btc, 1, at(7, 2)), Err(Error::Clock));
    let mut m = prefix(4);
    m.push(rows()[4].as_bytes(), at(TTL, 0)).unwrap();
    assert!(m.mark(Btc, 1, at(TTL, 0)).unwrap().is_none());
    assert!(Marks::new(u64::MAX, false, 0).is_err());
    assert!(
        prefix(5)
            .mark(
                Btc,
                1,
                Time {
                    wall: u64::MAX,
                    mono: 0
                }
            )
            .is_err()
    );
}
#[test]
fn heartbeat() {
    let mut m = prefix(5);
    let q = rows()[4]
        .replace("n=5 ", "n=6 ")
        .replace("sequence=4", "sequence=5");
    let t = at(8, TTL);
    m.push(q.as_bytes(), t).unwrap();
    assert!(m.mark(Btc, 1, t).unwrap().is_none());
    for bad in [
        q.replace("42000000", "42000001"),
        q.replace("age_ns=1000000", "age_ns=0"),
    ] {
        assert!(prefix(5).push(bad.as_bytes(), t).is_err());
    }
}
#[test]
fn fault() {
    let r = rows();
    let mut m = prefix(5);
    for (n, row) in r[6..11].iter().enumerate() {
        m.push(
            row.replacen(&format!("n={} ", n + 7), &format!("n={} ", n + 6), 1)
                .as_bytes(),
            at(7, 1),
        )
        .unwrap();
    }
    let f = format!(
        "{}state=invalid reason=Fault\n",
        r[4].split("state=")
            .next()
            .unwrap()
            .replace("n=5 ", "n=11 ")
    );
    let t = at(7, 2);
    m.push(f.as_bytes(), t).unwrap();
    assert!(m.mark(Btc, 1, t).unwrap().is_none());
    assert!(m.mark(Eth, 1, t).unwrap().is_some());
    assert!(m.push(f.replace("n=11 ", "n=12 ").as_bytes(), t).is_err());
    assert_eq!(m.mark(Eth, 1, t), Err(Error::Closed));
}
#[test]
fn withdrawal() {
    let r = rows();
    let mut m = prefix(5);
    let t = at(7, 1);
    let lost = r[5]
        .replace("Heartbeat", "Update")
        .replace("End", "Unavailable");
    m.push(lost.as_bytes(), t).unwrap();
    assert!(m.mark(Btc, 1, t).unwrap().is_none());
    let q = r[4]
        .replace("n=5 ", "n=7 ")
        .replace("sequence=4", "sequence=6")
        .replace("Heartbeat", "Update")
        .replace("age_ns=1000000", "age_ns=0")
        .replace(&RX.to_string(), &(RX + 2).to_string());
    m.push(q.as_bytes(), t).unwrap();
    assert_eq!(m.mark(Btc, 1, t).unwrap().unwrap().book_ns, RX + 2);
    m.close();
    assert_eq!(m.mark(Btc, 1, t), Err(Error::Closed));
    assert!(prefix(6).mark(Btc, 1, t).unwrap().is_none());
    assert!(prefix(12).mark(Eth, 1, t).unwrap().is_none());
}
#[test]
fn mutations() {
    let r = rows();
    for (a, b) in [
        ("SPOT1", "SPOT2"),
        ("n=5 ", "n=6 "),
        ("n=5 ", "n=05 "),
        ("n=5 ", "n=+5 "),
        ("BTC", "ADA"),
        ("stream=9", "stream=8"),
        ("session=42", "session=43"),
        ("sequence=4", "sequence=3"),
        ("price_dp=8", "price_dp=2"),
        ("size_dp=8", "size_dp=7"),
        ("Heartbeat", "Update"),
        ("bid_e8=469175", "bid_e8=469180"),
        ("bid_e8=469175", "bid_e8=469181"),
        ("4691800000000", "4691800000001"),
        ("42000000", "0"),
        ("42000000", "18446744073709551616"),
        ("ttl_ns=2998999998", "ttl_ns=0"),
        ("2998999998", "2998999999"),
        ("state=", "state=quote state="),
        ("\n", "\r\n"),
        ("\n", ""),
        (" ", "  "),
    ] {
        let bad = r[4].replacen(a, b, 1);
        assert_ne!(bad, r[4]);
        assert!(prefix(4).push(bad.as_bytes(), at(7, 0)).is_err(), "{bad}");
    }
    for bad in [
        vec![0; 513],
        vec![255, 10],
        r[4].into(),
        r[5].replace("End", "Fault").into(),
        r[5].replace("End", "Other").into(),
        r[6].into(),
    ] {
        let mut m = prefix(5);
        assert!(m.push(&bad, at(7, 0)).is_err());
        assert_eq!(m.mark(Btc, 1, at(7, 0)), Err(Error::Closed));
    }
}
