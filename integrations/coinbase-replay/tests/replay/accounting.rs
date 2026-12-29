use super::*;
use riskrt_coinbase_replay::accounting::preview;
const FEES: &[u8] = include_bytes!("../../fixtures/paper-fees-v1.json");
const PIN: &str = "5b494e4b0aab5cef027c7d55f706d226a9ad523d30e0cfe5819556f652f7e17f";

fn run(
    p: &std::path::Path,
    pin: &str,
    fees: &[u8],
) -> riskrt_coinbase_replay::Result<riskrt_coinbase_replay::accounting::Preview> {
    preview(p, binding(), pin, &hash(fees), fees)
}
fn encode(v: &Value) -> Vec<u8> {
    format!("{v}\n").into_bytes()
}
fn statement() -> Value {
    serde_json::from_slice(FEES).unwrap()
}
fn seed(p: &std::path::Path) {
    let mut r = Registry::create(p, binding()).unwrap();
    let a = r.ingest(GOLDEN).unwrap();
    assert_eq!(r.ingest(GOLDEN).unwrap(), a);
    assert_eq!(r.anchor().unwrap(), PIN);
    assert!(matches!(run(p, PIN, FEES), Err(Error::LockBusy)));
}

#[test]
fn exact_preview_has_no_authority() {
    let t = Temp::new();
    let p = t.journal();
    seed(&p);
    let before = fs::read(&p).unwrap();
    let a = run(&p, PIN, FEES).unwrap();
    assert_eq!(a, run(&p, PIN, FEES).unwrap());
    assert_eq!(a.executions.len(), 2);
    assert_eq!(a.fee_usd_atoms, "3000000000000000");
    assert_eq!(a.net_debit_usd_atoms, "1002850000000000000");
    let r = &a.executions[statement()["charges"][0]["execution_id"].as_str().unwrap()];
    assert_eq!(
        r.base_credit_id,
        "9222dd464497f9db2358f647ad6e9ca801d5384c2a96319a3c9979a2a81ae694"
    );
    assert_eq!(
        r.gross_debit_id,
        "42b0e4ba957a6d4bee61226f1cd5176ce30d2366ad7855b279684f26dd540b96"
    );
    assert_eq!(
        r.fee_debit_id,
        "b2c4a81d06726d0d27d2abf56958f53891277f26387b594f10ef2810ce95dfc4"
    );
    assert_eq!(r.net_debit_usd_atoms, "500900000000000000");
    let flags = json!(a.evidence.authority);
    assert_eq!(flags.as_object().unwrap().len(), 7);
    assert!(flags.as_object().unwrap().values().all(|v| v == false));
    assert_eq!(before, fs::read(&p).unwrap());
}

#[test]
fn invalid_statement_never_mutates_evidence() {
    let t = Temp::new();
    let p = t.journal();
    seed(&p);
    let before = fs::read(&p).unwrap();
    for (ptr, bad) in [
        ("/schema", json!("old")),
        ("/account_id", json!("other")),
        ("/scope/mode", json!("SupervisedLive")),
        ("/scope/portfolio_id", json!("wrong")),
        ("/scope/product_id", json!("ETH-USD")),
        ("/scope/venue", json!("other")),
        ("/amount_scale", json!(8)),
        ("/charges/0/currency", json!(null)),
        ("/charges/0/currency", json!("BTC")),
        ("/charges/0/fee_id", json!("charge-2")),
        ("/charges/0/fee_id", json!("")),
        ("/charges/0/execution_id", json!("other")),
        ("/charges/0/trade_id", json!("trade-2")),
        ("/charges/0/base_atoms", json!("5000000000000001")),
        ("/charges/0/gross_quote_atoms", json!("499900000000000001")),
        ("/charges/0/fee_atoms", json!("1000000000000001")),
        ("/charges/0/fee_atoms", json!("01")),
        ("/fee_usd_atoms", json!("0")),
        ("/net_debit_usd_atoms", json!("1002850000000000001")),
        ("/charges", json!([])),
    ] {
        let mut v = statement();
        *v.pointer_mut(ptr).unwrap() = bad;
        assert!(run(&p, PIN, &encode(&v)).is_err(), "{ptr}");
    }
    let mut v = statement();
    let c = v["charges"].as_array_mut().unwrap();
    let mut extra = c[0].clone();
    extra["fee_id"] = json!("charge-3");
    c.push(extra);
    assert!(run(&p, PIN, &encode(&v)).is_err());
    v["charges"][2]["execution_id"] = json!("orphan");
    assert!(run(&p, PIN, &encode(&v)).is_err());
    v["charges"].as_array_mut().unwrap().truncate(1);
    assert!(run(&p, PIN, &encode(&v)).is_err());
    let mut v = statement();
    v["accounting_posted"] = json!(true);
    assert!(run(&p, PIN, &encode(&v)).is_err());
    assert!(preview(&p, binding(), PIN, &"0".repeat(64), FEES).is_err());
    let live = Binding::new("test-account", Mode::SupervisedLive, "paper-portfolio-001").unwrap();
    assert!(matches!(
        preview(&p, live, PIN, &hash(FEES), FEES),
        Err(Error::Invalid("offline anchor"))
    ));
    assert_eq!(before, fs::read(&p).unwrap());
}

#[test]
fn overlap_reordering_and_complete_prefix_rollback() {
    let t = Temp::new();
    let p = t.journal();
    seed(&p);
    let first = run(&p, PIN, FEES).unwrap();
    let prefix = fs::read(&p).unwrap();
    let mut receipt = value();
    let order = distinct();
    receipt["body"]["orders"]
        .as_array_mut()
        .unwrap()
        .push(order.clone());
    sums(&mut receipt);
    let both = seal(receipt);
    let mut v = statement();
    for (i, f) in order["executions"].as_array().unwrap().iter().enumerate() {
        let mut c = v["charges"][i].clone();
        c["execution_id"] = f["execution_id"].clone();
        c["trade_id"] = f["trade_id"].clone();
        c["fee_id"] = json!(format!("other-{i}"));
        v["charges"].as_array_mut().unwrap().push(c);
    }
    v["fee_usd_atoms"] = json!("6000000000000000");
    v["net_debit_usd_atoms"] = json!("2005700000000000000");
    let fees = encode(&v);
    let mut r = Registry::open(&p, binding()).unwrap();
    r.ingest(&both).unwrap();
    let tip = r.anchor().unwrap();
    drop(r);
    assert!(matches!(
        run(&p, PIN, &fees),
        Err(Error::Invalid("journal anchor"))
    ));
    let full = run(&p, &tip, &fees).unwrap();
    assert_eq!(full.executions.len(), 4);
    for (id, a) in first.executions {
        assert_eq!(full.executions[&id], a)
    }
    let t2 = Temp::new();
    let p2 = t2.journal();
    let mut other = Registry::create(&p2, binding()).unwrap();
    other.ingest(&both).unwrap();
    other.ingest(GOLDEN).unwrap();
    let second = other.anchor().unwrap();
    drop(other);
    v["charges"].as_array_mut().unwrap().reverse();
    assert_ne!(tip, second);
    assert!(run(&p2, &tip, &fees).is_err());
    assert_eq!(
        run(&p2, &second, &encode(&v)).unwrap().executions,
        full.executions
    );
    fs::write(&p, prefix).unwrap();
    assert!(matches!(
        run(&p, &tip, &fees),
        Err(Error::Invalid("journal anchor"))
    ));
}

#[test]
fn positional_and_noncanonical_statements_are_refused() {
    let t = Temp::new();
    let p = t.journal();
    seed(&p);
    let mut v = statement();
    v["scope"] = json!([
        "OfflineOnly",
        "coinbase-spot",
        "paper-portfolio-001",
        "BTC-USD"
    ]);
    for bytes in [encode(&v), FEES[..FEES.len() - 1].to_vec()] {
        assert!(matches!(
            run(&p, PIN, &bytes),
            Err(Error::Invalid("noncanonical fee file"))
        ));
    }
    let mut v = statement();
    v["charges"][1].as_object_mut().unwrap().remove("fee_atoms");
    assert!(run(&p, PIN, &encode(&v)).is_err());
    let duplicate = String::from_utf8(FEES.to_vec()).unwrap().replacen(
        '{',
        r#"{"account_id":"test-account","#,
        1,
    );
    assert!(matches!(
        run(&p, PIN, duplicate.as_bytes()),
        Err(Error::Json(_))
    ));
}

#[test]
fn explicit_zero_requires_a_row_and_preserves_posting_ids() {
    let t = Temp::new();
    let p = t.journal();
    seed(&p);
    let first = run(&p, PIN, FEES).unwrap();
    let mut v = value();
    let mut s = statement();
    let o = &mut v["body"]["orders"][0];
    o["commission_reported_atoms"] = json!("2000000000000000");
    o["executions"][0]["commission_reported_atoms"] = json!("0");
    let t2 = Temp::new();
    let p2 = t2.journal();
    let mut r = Registry::create(&p2, binding()).unwrap();
    r.ingest(&seal(v)).unwrap();
    let pin = r.anchor().unwrap();
    drop(r);
    assert_ne!(pin, PIN);
    assert!(run(&p2, &pin, FEES).is_err());
    s["charges"][0]["fee_atoms"] = json!("0");
    s["charges"][0]["fee_id"] = json!("waived");
    s["fee_usd_atoms"] = json!("2000000000000000");
    s["net_debit_usd_atoms"] = json!("1001850000000000000");
    let other = run(&p2, &pin, &encode(&s)).unwrap();
    let id = s["charges"][0]["execution_id"].as_str().unwrap();
    assert_eq!(
        other.executions[id].fee_debit_id,
        first.executions[id].fee_debit_id
    );
    assert_eq!(
        other.executions[id].net_debit_usd_atoms,
        "499900000000000000"
    );
    s["charges"].as_array_mut().unwrap().remove(0);
    assert!(matches!(
        run(&p2, &pin, &encode(&s)),
        Err(Error::Invalid("unmatched execution"))
    ));
}

#[test]
fn net_overflow_is_refused() {
    let t = Temp::new();
    let p = t.journal();
    let mut v = value();
    let mut s = statement();
    let o = &mut v["body"]["orders"][0];
    o["executions"].as_array_mut().unwrap().truncate(1);
    o["filled_base_atoms"] = json!("5000000000000000");
    o["unfilled_base_atoms"] = json!("15000000000000000");
    o["gross_quote_atoms"] = json!("499900000000000000");
    o["commission_reported_atoms"] = json!(u128::MAX.to_string());
    o["executions"][0]["commission_reported_atoms"] = json!(u128::MAX.to_string());
    sums(&mut v);
    let mut r = Registry::create(&p, binding()).unwrap();
    r.ingest(&seal(v)).unwrap();
    let pin = r.anchor().unwrap();
    drop(r);
    s["charges"].as_array_mut().unwrap().truncate(1);
    s["charges"][0]["fee_atoms"] = json!(u128::MAX.to_string());
    assert!(matches!(
        run(&p, &pin, &encode(&s)),
        Err(Error::Invalid("preview overflow"))
    ));
}
