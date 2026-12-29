use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use riskrt_coinbase_replay::{Binding, Error, Mode, Registry, read_receipt};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const GOLDEN: &[u8] = include_bytes!("../fixtures/execution-replay-v1.json");

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "riskrt-replay-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));

        DirBuilder::new().mode(0o700).create(&p).unwrap();

        Self(p)
    }

    fn journal(&self) -> PathBuf {
        self.0.join("evidence.journal")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn binding() -> Binding {
    Binding::new("test-account", Mode::OfflineOnly, "paper-portfolio-001").unwrap()
}

fn value() -> Value {
    serde_json::from_slice(GOLDEN).unwrap()
}

fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn hash_json(v: &Value) -> String {
    hash(&serde_json::to_vec(v).unwrap())
}

fn seal(mut v: Value) -> Vec<u8> {
    v["body_sha256"] = json!(hash_json(&v["body"]));

    let mut data = serde_json::to_vec(&v).unwrap();

    data.push(b'\n');

    data
}

fn sums(v: &mut Value) {
    let mut base = 0_u128;
    let mut gross = 0_u128;
    let mut count = 0;

    let orders = v["body"]["orders"].as_array_mut().unwrap();

    orders.sort_by_key(|o| o["export_id"].as_str().unwrap().to_owned());

    for o in orders.iter() {
        base += o["filled_base_atoms"]
            .as_str()
            .unwrap()
            .parse::<u128>()
            .unwrap();

        gross += o["gross_quote_atoms"]
            .as_str()
            .unwrap()
            .parse::<u128>()
            .unwrap();

        count += o["executions"].as_array().unwrap().len();
    }

    v["body"]["totals"] = json!({
        "order_count": orders.len(),
        "execution_count": count,
        "filled_base_atoms": base.to_string(),
        "gross_quote_atoms": gross.to_string()
    });
}

fn distinct() -> Value {
    let mut order = value()["body"]["orders"][0].clone();

    order["client_order_id"] = json!("client-two");
    order["venue_order_id"] = json!("order-two");

    order["export_id"] = json!(hash_json(&json!([
        "pauli-execution-export-v1",
        "OfflineOnly",
        "coinbase-spot",
        "paper-portfolio-001",
        "client-two",
        "order-two"
    ])));

    for (i, fill) in order["executions"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        let entry = format!("new-entry-{i}");

        fill["entry_id"] = json!(entry);
        fill["trade_id"] = json!(format!("new-trade-{i}"));

        fill["execution_id"] = json!(hash_json(&json!([
            "pauli-execution-entry-v1",
            "OfflineOnly",
            "coinbase-spot",
            "paper-portfolio-001",
            "order-two",
            entry
        ])));
    }

    order
}

#[test]
fn golden_exact_redelivery_and_recovery() {
    assert_eq!(
        hash(GOLDEN),
        "ea573c35db600f55c1cfa69d4a745eb3f758b6ca9e6117f9bb090c9db9ee61f5"
    );

    let temp = Temp::new();
    let path = temp.journal();

    let mut r = Registry::create(&path, binding()).unwrap();

    let first = r.ingest(GOLDEN).unwrap();

    assert_eq!(first.sequence, 1);

    assert_eq!((first.new_orders, first.new_executions), (1, 2));

    assert_eq!(first.new_filled_base_atoms, "10000000000000000");

    assert_eq!(first.new_gross_quote_atoms, "999850000000000000");

    let before = fs::read(&path).unwrap();

    assert_eq!(first, r.ingest(GOLDEN).unwrap());

    let summary = r.summary().unwrap();

    drop(r);

    let mut r = Registry::open(&path, binding()).unwrap();

    assert_eq!(first, r.ingest(GOLDEN).unwrap());
    assert_eq!(summary, r.summary().unwrap());
    assert_eq!(before, fs::read(&path).unwrap());
}

#[test]
fn overlapping_batches_count_only_new_orders() {
    let temp = Temp::new();
    let path = temp.journal();

    let mut r = Registry::create(&path, binding()).unwrap();

    let first = r.ingest(GOLDEN).unwrap();

    let mut v = value();

    v["body"]["orders"].as_array_mut().unwrap().push(distinct());

    sums(&mut v);

    let data = seal(v);

    let second = r.ingest(&data).unwrap();

    assert_eq!(second.sequence, 2);

    assert_eq!((second.new_orders, second.reused_orders), (1, 1));

    assert_eq!((second.new_executions, second.reused_executions), (2, 2));

    let mut v = value();

    v["body"]["orders"] = json!([distinct()]);

    sums(&mut v);

    let subset = seal(v);

    let third = r.ingest(&subset).unwrap();

    assert_eq!((third.new_orders, third.reused_orders), (0, 1));

    assert_eq!(third.new_gross_quote_atoms, "0");

    let summary = r.summary().unwrap();

    assert_eq!(
        (
            summary.receipts,
            summary.unique_orders,
            summary.unique_executions
        ),
        (3, 2, 4)
    );

    assert_eq!(summary.unique_gross_quote_atoms, "1999700000000000000");

    drop(r);

    let mut r = Registry::open(&path, binding()).unwrap();

    assert_eq!(first, r.ingest(GOLDEN).unwrap());
    assert_eq!(second, r.ingest(&data).unwrap());
    assert_eq!(third, r.ingest(&subset).unwrap());
    assert_eq!(summary, r.summary().unwrap());
}

#[test]
fn conflict_and_wrong_scope_never_append() {
    let temp = Temp::new();
    let path = temp.journal();

    let mut r = Registry::create(&path, binding()).unwrap();

    r.ingest(GOLDEN).unwrap();

    let before = fs::read(&path).unwrap();

    let mut changed = value();

    changed["body"]["orders"][0]["source"]["claim_sha256"] = json!("e".repeat(64));

    assert!(matches!(r.ingest(&seal(changed)), Err(Error::Conflict(_))));

    let mut order = distinct();

    order["executions"][0]["trade_id"] = json!("trade-1");

    let mut v = value();

    v["body"]["orders"] = json!([order]);

    assert!(matches!(r.ingest(&seal(v)), Err(Error::Conflict(_))));

    let mut wrong = value();

    wrong["body"]["scope"]["portfolio_id"] = json!("wrong-portfolio");

    assert!(r.ingest(&seal(wrong)).is_err());

    assert_eq!(before, fs::read(&path).unwrap());
    assert_eq!(r.summary().unwrap().unique_orders, 1);
}

#[test]
fn malformed_or_inconsistent_receipts_refuse() {
    let temp = Temp::new();
    let path = temp.journal();

    let mut r = Registry::create(&path, binding()).unwrap();

    let before = fs::read(&path).unwrap();

    for (pointer, replacement) in [
        ("/schema", json!("legacy")),
        ("/body/amount_scale", json!(8)),
        ("/body/scope/mode", json!("SupervisedLive")),
        ("/body/accounting_posted", json!(true)),
        ("/body/reservation_released", json!(true)),
        (
            "/body/orders/0/executions/0/commission_currency",
            json!("USD"),
        ),
        ("/body/orders/0/executions/0/gross_quote_atoms", json!("1")),
        (
            "/body/orders/0/executions/0/execution_id",
            json!("0".repeat(64)),
        ),
        ("/body/orders/0/terminal_status", json!("FILLED")),
        (
            "/body/orders/0/filled_base_atoms",
            json!("10000000000000001"),
        ),
        ("/body/orders/0/unfilled_base_atoms", json!("00")),
        (
            "/body/orders/0/limit_price_atoms",
            json!("340282366920938463463374607431768211456"),
        ),
        ("/body/totals/order_count", json!(2)),
    ] {
        let mut v = value();

        *v.pointer_mut(pointer).unwrap() = replacement;

        assert!(r.ingest(&seal(v)).is_err(), "{pointer}");
    }

    let mut v = value();

    v["body_sha256"] = json!("0".repeat(64));

    let mut forged = serde_json::to_vec(&v).unwrap();

    forged.push(b'\n');

    assert!(r.ingest(&forged).is_err());

    let mut v = value();

    v["body"]["orders"][0]["executions"][0]
        .as_object_mut()
        .unwrap()
        .remove("commission_currency");

    assert!(r.ingest(&seal(v)).is_err());

    let duplicate = String::from_utf8(GOLDEN.to_vec()).unwrap().replace(
        "\"amount_scale\":18",
        "\"amount_scale\":18,\"amount_scale\":18",
    );

    assert!(r.ingest(duplicate.as_bytes()).is_err());

    assert!(r.ingest(&GOLDEN[..GOLDEN.len() - 1]).is_err());

    assert_eq!(before, fs::read(&path).unwrap());
}

#[test]
fn zero_fill_terminal_is_retained() {
    let temp = Temp::new();

    let mut r = Registry::create(&temp.journal(), binding()).unwrap();

    let mut v = value();

    let o = &mut v["body"]["orders"][0];

    o["executions"] = json!([]);
    o["filled_base_atoms"] = json!("0");

    o["unfilled_base_atoms"] = o["requested_base_atoms"].clone();

    o["gross_quote_atoms"] = json!("0");
    o["commission_reported_atoms"] = json!("0");

    sums(&mut v);

    let accepted = r.ingest(&seal(v)).unwrap();

    assert_eq!((accepted.new_orders, accepted.new_executions), (1, 0));

    assert_eq!(accepted.new_gross_quote_atoms, "0");
}

#[test]
fn multiplication_is_exact_beyond_u128_intermediate() {
    let temp = Temp::new();

    let mut r = Registry::create(&temp.journal(), binding()).unwrap();

    let mut v = value();

    let o = &mut v["body"]["orders"][0];

    o["executions"].as_array_mut().unwrap().truncate(1);

    o["terminal_status"] = json!("FILLED");

    for field in [
        "requested_base_atoms",
        "filled_base_atoms",
        "limit_price_atoms",
    ] {
        o[field] = json!("100000000000000000000");
    }

    o["unfilled_base_atoms"] = json!("0");
    o["gross_quote_atoms"] = json!("10000000000000000000000");
    o["commission_reported_atoms"] = json!("0");

    let f = &mut o["executions"][0];

    f["base_atoms"] = json!("100000000000000000000");
    f["price_atoms"] = json!("100000000000000000000");
    f["gross_quote_atoms"] = json!("10000000000000000000000");
    f["commission_reported_atoms"] = json!("0");

    sums(&mut v);

    assert_eq!(
        r.ingest(&seal(v)).unwrap().new_gross_quote_atoms,
        "10000000000000000000000"
    );
}

#[test]
fn locking_and_binding_are_enforced() {
    let temp = Temp::new();
    let path = temp.journal();

    assert!(Registry::open(&path, binding()).is_err());

    let r = Registry::create(&path, binding()).unwrap();

    assert!(Registry::create(&path, binding()).is_err());

    assert!(matches!(
        Registry::open(&path, binding()),
        Err(Error::LockBusy)
    ));

    drop(r);

    for wrong in [
        Binding::new("other-account", Mode::OfflineOnly, "paper-portfolio-001").unwrap(),
        Binding::new("test-account", Mode::SupervisedLive, "paper-portfolio-001").unwrap(),
        Binding::new("test-account", Mode::OfflineOnly, "other-portfolio").unwrap(),
    ] {
        assert!(Registry::open(&path, wrong).is_err());
    }

    assert_eq!(
        Registry::open(&path, binding())
            .unwrap()
            .summary()
            .unwrap()
            .receipts,
        0
    );
}

#[test]
fn torn_and_altered_frames_fail_closed() {
    let temp = Temp::new();
    let path = temp.journal();

    let mut r = Registry::create(&path, binding()).unwrap();

    r.ingest(GOLDEN).unwrap();

    drop(r);

    let complete = fs::read(&path).unwrap();

    let file = OpenOptions::new().write(true).open(&path).unwrap();

    file.set_len(complete.len() as u64 - 1).unwrap();

    assert!(Registry::open(&path, binding()).is_err());

    fs::write(&path, &complete).unwrap();

    let mut f = OpenOptions::new().write(true).open(&path).unwrap();

    f.seek(SeekFrom::End(-2)).unwrap();
    f.write_all(b"X").unwrap();

    drop(f);

    assert!(Registry::open(&path, binding()).is_err());
}

#[test]
fn symlinks_and_nonprivate_paths_refuse() {
    let temp = Temp::new();
    let path = temp.journal();

    let r = Registry::create(&path, binding()).unwrap();

    let link = temp.0.join("link");

    symlink(&path, &link).unwrap();

    assert!(Registry::open(&link, binding()).is_err());
    assert!(read_receipt(&link).is_err());

    drop(r);

    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

    assert!(Registry::open(&path, binding()).is_err());
}

#[test]
fn saved_live_scope_remains_evidence_only() {
    let temp = Temp::new();
    let path = temp.journal();

    let live = Binding::new(
        "test-live-account",
        Mode::SupervisedLive,
        "paper-portfolio-001",
    )
    .unwrap();

    let mut r = Registry::create(&path, live.clone()).unwrap();

    assert!(r.ingest(GOLDEN).is_err());

    let mut v = value();

    v["body"]["scope"]["mode"] = json!("SupervisedLive");

    let o = &mut v["body"]["orders"][0];

    o["export_id"] = json!(hash_json(&json!([
        "pauli-execution-export-v1",
        "SupervisedLive",
        "coinbase-spot",
        "paper-portfolio-001",
        "paper-client-001",
        "paper-order-001"
    ])));

    for f in o["executions"].as_array_mut().unwrap() {
        f["execution_id"] = json!(hash_json(&json!([
            "pauli-execution-entry-v1",
            "SupervisedLive",
            "coinbase-spot",
            "paper-portfolio-001",
            "paper-order-001",
            f["entry_id"]
        ])));
    }

    let data = seal(v);

    let a = r.ingest(&data).unwrap();

    let proof = serde_json::to_value(&a).unwrap();

    for flag in proof["authority"].as_object().unwrap().values() {
        assert_eq!(flag, &json!(false));
    }

    drop(r);

    assert_eq!(
        Registry::open(&path, live).unwrap().ingest(&data).unwrap(),
        a
    );
}

#[path = "replay/accounting.rs"]
mod accounting;
