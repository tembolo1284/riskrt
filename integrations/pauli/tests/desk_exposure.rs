//! The desk exposure summary, from Pauli's desk files to the
//! sealed riskrt file.
//!
//! The balances and marks are Pauli's own fictional fixtures,
//! byte for byte. Live cases are built from them here and sealed
//! the way Pauli seals them.

use riskrt_pauli::desk::{
    AssetLine, DeskError, Exposure, GrossLine, ParCash, PortfolioLine, Refusal, assess,
    assess_valued,
};

use serde_json::{Value, json};

use sha2::{Digest, Sha256};

const BALANCES: &str = include_str!("../fixtures/desk/pauli-desk-observation-v1.json");
const MARKS: &str = include_str!("../fixtures/desk/pauli-desk-marks-v1.json");
const POLICY: &str = include_str!("../fixtures/desk/exposure-policy.json");
const EXPOSURE: &str = include_str!("../fixtures/desk/desk-exposure-v1.json");

const BALANCES_SCHEMA: &str = "pauli.desk-observation.v1";
const MARKS_SCHEMA: &str = "pauli.desk-marks.v1";
const EXPOSURE_SCHEMA: &str = "riskrt.desk-exposure.v1";

/// When the fixture's balances were first read.
const BALANCES_START_MS: u64 = 1_798_300_800_000;

/// The end of the fixture's marks, its last clock.
const FIXTURE_END_MS: u64 = 1_798_300_801_150;

/// A wall clock five seconds after the fixture evidence.
const NOW_MS: u64 = FIXTURE_END_MS + 5_000;

const HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn body(text: &str) -> Value {
    serde_json::from_str::<Value>(text).unwrap()["body"].clone()
}

/// Pauli's seal: SHA-256 of the body as compact JSON with
/// sorted keys.
fn seal(schema: &str, body: &Value) -> Vec<u8> {
    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(body).unwrap()));

    serde_json::to_vec_pretty(&json!({"schema": schema, "body_sha256": digest, "body": body}))
        .unwrap()
}

/// A change to one JSON input.
type Edit = fn(&mut Value);

/// The three inputs of one assessment, as editable JSON.
struct Case {
    balances: Value,

    marks: Value,

    policy: Value,
}

impl Case {
    fn fixture() -> Self {
        Self {
            balances: body(BALANCES),

            marks: body(MARKS),

            policy: serde_json::from_str(POLICY).unwrap(),
        }
    }

    fn live() -> Self {
        let mut case = Self::fixture();

        case.balances["environment"] = json!("live");

        case.marks["environment"] = json!("live");

        case
    }

    fn at(&self, now_ms: u64) -> Result<Exposure, DeskError> {
        assess(
            &seal(BALANCES_SCHEMA, &self.balances),
            &seal(MARKS_SCHEMA, &self.marks),
            &serde_json::to_vec(&self.policy).unwrap(),
            now_ms,
        )
    }

    fn run(&self) -> Exposure {
        self.at(NOW_MS).unwrap()
    }

    /// The same assessment, asked for the portfolio value too.
    fn valued(&self) -> Exposure {
        assess_valued(
            &seal(BALANCES_SCHEMA, &self.balances),
            &seal(MARKS_SCHEMA, &self.marks),
            &serde_json::to_vec(&self.policy).unwrap(),
            NOW_MS,
        )
        .unwrap()
    }

    fn refusal(&self) -> DeskError {
        self.at(NOW_MS).unwrap_err()
    }

    /// Add a wallet with a balance and keep the counts true.
    fn add_wallet(&mut self, currency: &str, total: &str, available: &str, held: &str) {
        self.balances["positions"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "account_hash": HASH,
                "currency": currency,
                "total": total,
                "available": available,
                "held": held,
            }));

        self.count_one_more();
    }

    fn add_unreadable(&mut self, currency: &str) {
        self.add_unreadable_for(currency, "account is not ready");
    }

    fn add_unreadable_for(&mut self, currency: &str, reason: &str) {
        self.balances["unreadable_accounts"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "account_hash": HASH,
                "currency": currency,
                "reason": reason,
            }));

        self.count_one_more();
    }

    /// Add a mark read at the same moments as the fixture's last one.
    fn add_mark(&mut self, product: &str, bid: &str, ask: &str) {
        let marks = self.marks["marks"].as_array_mut().unwrap();

        let mut mark = marks.last().unwrap().clone();

        mark["product"] = json!(product);
        mark["bid"] = json!(bid);
        mark["ask"] = json!(ask);

        marks.push(mark);
    }

    fn count_one_more(&mut self) {
        let count = self.balances["accounts_observed"].as_u64().unwrap();

        self.balances["accounts_observed"] = json!(count + 1);
    }
}

struct Measured<'a> {
    total: &'a str,
    available: &'a str,
    position_lots: u64,
    mark_ticks: u64,
    price_scale: Option<u8>,
    marked_usd: &'a str,
    utilization_bps: u64,
    headroom_usd: &'a str,
    excess_usd: &'a str,
    breached: bool,
    concentration_bps: Option<u64>,
}

fn measured<'a>(exposure: &'a Exposure, product: &str) -> Measured<'a> {
    let line = exposure
        .assets
        .iter()
        .find(|line| line.product() == product)
        .unwrap_or_else(|| panic!("no {product} line"));

    match line {
        AssetLine::Measured {
            total,
            available,
            position_lots,
            mark_ticks,
            price_scale,
            marked_usd,
            utilization_bps,
            headroom_usd,
            excess_usd,
            breached,
            concentration_bps,
            ..
        } => Measured {
            total,
            available,
            position_lots: *position_lots,
            mark_ticks: *mark_ticks,
            price_scale: *price_scale,
            marked_usd,
            utilization_bps: *utilization_bps,
            headroom_usd,
            excess_usd,
            breached: *breached,
            concentration_bps: *concentration_bps,
        },

        AssetLine::Unknown { reason, .. } => panic!("{product} is unknown: {reason}"),
    }
}

fn unknown_reason<'a>(exposure: &'a Exposure, product: &str) -> &'a str {
    match exposure
        .assets
        .iter()
        .find(|line| line.product() == product)
    {
        Some(AssetLine::Unknown { reason, .. }) => reason,

        other => panic!("expected an unknown {product} line, found {other:?}"),
    }
}

fn gross_usd(exposure: &Exposure) -> (&str, u64, bool) {
    match &exposure.gross {
        GrossLine::Measured {
            marked_usd,
            utilization_bps,
            breached,
            ..
        } => (marked_usd, *utilization_bps, *breached),

        GrossLine::Unknown { reason, .. } => panic!("gross is unknown: {reason}"),
    }
}

fn outside(exposure: &Exposure) -> Vec<(&str, &str)> {
    exposure
        .outside
        .iter()
        .map(|entry| (entry.currency.as_str(), entry.reason.as_str()))
        .collect()
}

#[test]
fn pauli_fixtures_produce_the_committed_exposure_file() {
    let exposure = assess(
        BALANCES.as_bytes(),
        MARKS.as_bytes(),
        POLICY.as_bytes(),
        NOW_MS,
    )
    .unwrap();

    assert_eq!(exposure.to_json().unwrap(), EXPOSURE);
    assert_eq!(Exposure::open(EXPOSURE.as_bytes()).unwrap(), exposure);

    assert_eq!(exposure.environment, "fixture");
    assert_eq!(exposure.venue, "coinbase-spot");
    assert_eq!(exposure.valuation, "ask");
    assert!(!exposure.complete_and_idle);
    assert!(!exposure.accounting_posted);
    assert!(!exposure.trading_authorized);

    // 0.015 BTC at 100000.01 is 1500.00015, rounded up.
    let btc = measured(&exposure, "BTC-USD");

    assert_eq!(btc.total, "0.015");
    assert_eq!(btc.position_lots, 1_500_000);
    assert_eq!(btc.mark_ticks, 10_000_001);
    assert_eq!(btc.marked_usd, "1500.01");
    assert_eq!(btc.utilization_bps, 7_501);
    assert_eq!(btc.headroom_usd, "499.99");
    assert!(!btc.breached);
    assert_eq!(btc.concentration_bps, Some(5_556));

    // 0.3 ETH at 4000.01 is 1200.003, over its 1000.00 limit.
    let eth = measured(&exposure, "ETH-USD");

    assert_eq!(eth.total, "0.3");
    assert_eq!(eth.available, "0.25");
    assert_eq!(eth.marked_usd, "1200.01");
    assert_eq!(eth.utilization_bps, 12_001);
    assert_eq!(eth.headroom_usd, "0.00");
    assert_eq!(eth.excess_usd, "200.01");
    assert!(eth.breached);
    assert_eq!(eth.concentration_bps, Some(4_445));

    // No SOL wallet holds anything: a measured zero.
    let sol = measured(&exposure, "SOL-USD");

    assert_eq!(sol.total, "0");
    assert_eq!(sol.marked_usd, "0.00");
    assert_eq!(sol.concentration_bps, Some(0));

    assert_eq!(gross_usd(&exposure), ("2700.02", 5_401, false));
    assert!(exposure.outside.is_empty());
    assert!(exposure.has_breach());

    assert_eq!(
        exposure.counts(),
        "3 measured, 0 unknown, gross measured, LIMIT BREACHED, 0 outside"
    );

    let report = exposure.report();

    assert!(report.contains("ETH-USD  0.3 at 4000.01 = 1200.01 USD, 120.01% of limit 1000.00"));
    assert!(report.contains("BREACHED"));
    assert!(report.contains("Not a complete or reconciled portfolio"));
}

#[test]
fn a_fixture_is_assessed_on_its_own_clock() {
    let case = Case::fixture();

    let early = case.at(0).unwrap();

    assert_eq!(early, case.at(u64::MAX).unwrap());
    assert_eq!(early.assessed_at_ms, FIXTURE_END_MS);
    assert_eq!(early.evidence_as_of_ms, BALANCES_START_MS);
}

#[test]
fn live_evidence_is_assessed_on_the_wall_clock() {
    let case = Case::live();

    let exposure = case.run();

    assert_eq!(exposure.environment, "live");
    assert_eq!(exposure.assessed_at_ms, NOW_MS);
    assert_eq!(gross_usd(&exposure).0, "2700.02");

    // The limit is 120 seconds from the start of the balances.
    let edge = BALANCES_START_MS + 120_000;

    assert!(case.at(edge).is_ok());

    let stale = case.at(edge + 1).unwrap_err();

    assert_eq!(stale.refusal, Refusal::Stale);
    assert_eq!(
        stale.reason,
        "balances are 120 seconds old, the limit is 120"
    );

    let future = case.at(BALANCES_START_MS - 1).unwrap_err();

    assert_eq!(future.refusal, Refusal::Future);
}

#[test]
fn a_mark_that_cannot_be_used_makes_only_its_product_unknown() {
    // The BTC book time is 200 seconds before the balances.
    let mut stale = Case::live();

    stale.marks["marks"][0]["venue_time_ms"] = json!(BALANCES_START_MS - 200_000);

    let exposure = stale.run();

    assert_eq!(
        unknown_reason(&exposure, "BTC-USD"),
        "the BTC-USD mark is 206 seconds old, the limit is 120"
    );

    // The other products are still measured against their own
    // limits, but no total and no share is stated.
    let eth = measured(&exposure, "ETH-USD");

    assert_eq!(eth.marked_usd, "1200.01");
    assert!(eth.breached);
    assert_eq!(eth.concentration_bps, None);

    match &exposure.gross {
        GrossLine::Unknown { limit_usd, reason } => {
            assert_eq!(limit_usd, "5000.00");
            assert_eq!(reason, "1 of 3 covered products could not be measured");
        }

        other => panic!("expected an unknown gross, found {other:?}"),
    }

    assert_eq!(
        exposure.counts(),
        "2 measured, 1 unknown, gross unknown, LIMIT BREACHED, 0 outside"
    );

    // An unknown line survives the file and its self-check.
    let text = exposure.to_json().unwrap();

    assert_eq!(Exposure::open(text.as_bytes()).unwrap(), exposure);

    // A mark dated after the assessment is not used either.
    let mut future = Case::live();

    let mark = &mut future.marks["marks"][2];

    mark["venue_time_ms"] = json!(NOW_MS + 1_000);
    mark["requested_at_ms"] = json!(NOW_MS + 1_000);
    mark["received_at_ms"] = json!(NOW_MS + 1_100);
    future.marks["observed_end_ms"] = json!(NOW_MS + 1_200);

    assert_eq!(
        unknown_reason(&future.run(), "SOL-USD"),
        "the SOL-USD mark is dated after the assessment"
    );
}

#[test]
fn a_missing_price_is_unknown_with_paulis_reason() {
    let mut unavailable = Case::live();

    unavailable.marks["marks"].as_array_mut().unwrap().remove(2);

    unavailable.marks["unavailable"] = json!([
        {"product": "SOL-USD", "reason": "public book request failed"},
    ]);

    assert_eq!(
        unknown_reason(&unavailable.run(), "SOL-USD"),
        "pauli has no SOL-USD price: public book request failed"
    );

    let mut not_asked = Case::live();

    not_asked.marks["marks"].as_array_mut().unwrap().remove(2);

    assert_eq!(
        unknown_reason(&not_asked.run(), "SOL-USD"),
        "pauli published no SOL-USD mark"
    );
}

#[test]
fn an_unreadable_covered_wallet_is_unknown_and_never_zero() {
    let mut case = Case::live();

    // The ETH wallet is replaced by an unreadable one.
    case.balances["positions"].as_array_mut().unwrap().remove(1);

    case.balances["unreadable_accounts"] = json!([
        {"account_hash": HASH, "currency": "ETH", "reason": "account is not ready"},
    ]);

    let exposure = case.run();

    assert_eq!(
        unknown_reason(&exposure, "ETH-USD"),
        "the venue reports the ETH wallet as not ready"
    );

    assert!(!exposure.gross.is_measured());

    // A covered product is never also listed as outside.
    assert!(exposure.outside.is_empty());

    // Any other reason is a wallet Pauli could not read.
    case.balances["unreadable_accounts"][0]["reason"] = json!("account request failed");

    assert_eq!(
        unknown_reason(&case.run(), "ETH-USD"),
        "pauli could not read the ETH wallet"
    );
}

#[test]
fn quantities_and_marks_round_against_the_holder() {
    let mut case = Case::live();

    let wallet = &mut case.balances["positions"][0];

    wallet["total"] = json!("0.000279761234567891");
    wallet["available"] = json!("0.000279761234567891");
    wallet["held"] = json!("0");

    case.marks["marks"][0]["bid"] = json!("49280.79");
    case.marks["marks"][0]["ask"] = json!("49280.801");

    let exposure = case.run();

    let btc = measured(&exposure, "BTC-USD");

    // The quantity is kept exactly and rounds up to lots.
    assert_eq!(btc.total, "0.000279761234567891");
    assert_eq!(btc.position_lots, 27_977);

    // The ask rounds up to cents.
    assert_eq!(btc.mark_ticks, 4_928_081);

    // 27977 lots at 4928081 ticks is 1378.74 cents, rounded up.
    assert_eq!(btc.marked_usd, "13.79");
    assert_eq!(btc.utilization_bps, 69);
}

#[test]
fn wallets_of_one_currency_are_summed() {
    let mut case = Case::live();

    case.add_wallet("BTC", "0.005", "0.004", "0.001");

    let exposure = case.run();

    let btc = measured(&exposure, "BTC-USD");

    assert_eq!(btc.total, "0.02");
    assert_eq!(btc.available, "0.019");
    assert_eq!(btc.position_lots, 2_000_000);

    // 0.02 BTC at 100000.01 is 2000.0002, one cent over.
    assert_eq!(btc.marked_usd, "2000.01");
    assert_eq!(btc.excess_usd, "0.01");
    assert_eq!(btc.utilization_bps, 10_001);
    assert!(btc.breached);
}

#[test]
fn a_limit_met_exactly_is_not_a_breach() {
    let mut case = Case::live();

    case.policy["products"]["BTC-USD"]["max_position_usd"] = json!("1500.01");

    let exposure = case.run();

    let btc = measured(&exposure, "BTC-USD");

    assert_eq!(btc.utilization_bps, 10_000);
    assert_eq!(btc.headroom_usd, "0.00");
    assert_eq!(btc.excess_usd, "0.00");
    assert!(!btc.breached);

    case.policy["products"]["BTC-USD"]["max_position_usd"] = json!("1500");

    let exposure = case.run();

    let btc = measured(&exposure, "BTC-USD");

    assert_eq!(btc.excess_usd, "0.01");
    assert!(btc.breached);
}

#[test]
fn wallets_outside_the_limits_are_named_and_not_valued() {
    let mut case = Case::live();

    case.add_wallet("USDC", "100", "100", "0");
    case.add_wallet("GRT", "2.503442231234567891", "2.503442231234567891", "0");
    case.add_unreadable("CLV");
    case.add_unreadable_for("USDS", "account request failed");

    let exposure = case.run();

    // A wallet the venue reports as not ready is named as such. One
    // Pauli could not read for another reason stays unreadable.
    assert_eq!(
        outside(&exposure),
        [
            ("CLV", "wallet not ready"),
            ("GRT", "not modelled by riskrt"),
            ("USDC", "not modelled by riskrt"),
            ("USDS", "wallet unreadable"),
        ]
    );

    // Nothing outside changes a number.
    assert_eq!(gross_usd(&exposure), ("2700.02", 5_401, false));

    assert_eq!(
        exposure.counts(),
        "3 measured, 0 unknown, gross measured, LIMIT BREACHED, 4 outside"
    );

    assert!(
        exposure
            .report()
            .contains("outside  GRT: not modelled by riskrt")
    );

    // A modelled product without a limit is outside as well.
    case.policy["products"] = json!({"BTC-USD": {"max_position_usd": "2000"}});

    let exposure = case.run();

    assert_eq!(exposure.assets.len(), 1);
    assert_eq!(
        measured(&exposure, "BTC-USD").concentration_bps,
        Some(10_000)
    );
    assert_eq!(gross_usd(&exposure).0, "1500.01");

    assert_eq!(
        outside(&exposure),
        [
            ("CLV", "wallet not ready"),
            ("ETH", "no limit in the policy"),
            ("GRT", "not modelled by riskrt"),
            ("USDC", "not modelled by riskrt"),
            ("USDS", "wallet unreadable"),
        ]
    );
}

#[test]
fn amounts_on_a_not_ready_wallet_are_checked_and_change_nothing() {
    let mut plain = Case::live();
    plain.add_unreadable("CLV");
    let expected = plain.run();

    // The same wallet, now with the amounts the venue reports for it.
    let with_amounts = |extra: Value| {
        let mut case = Case::live();
        case.add_unreadable("CLV");
        let entry = &mut case.balances["unreadable_accounts"][0];
        for (key, value) in extra.as_object().unwrap() {
            entry[key] = value.clone();
        }
        case
    };

    let case = with_amounts(json!({"total": "12.75", "available": "12.5", "held": "0.25"}));
    let exposure = case.run();

    // It stays outside, and no number moves.
    assert_eq!(outside(&exposure), [("CLV", "wallet not ready")]);
    assert_eq!(gross_usd(&exposure), gross_usd(&expected));
    assert_eq!(exposure.counts(), expected.counts());

    // A covered wallet that is not ready stays unknown, never zero and
    // never the amount it reports.
    let mut covered = Case::live();
    covered.balances["positions"]
        .as_array_mut()
        .unwrap()
        .remove(1);
    covered.balances["unreadable_accounts"] = json!([{
        "account_hash": HASH,
        "currency": "ETH",
        "reason": "account is not ready",
        "total": "0.3",
        "available": "0.3",
        "held": "0",
    }]);
    assert!(covered.run().counts().starts_with("2 measured, 1 unknown"));

    // Amounts come all together or not at all, and must add up.
    for bad in [
        json!({"total": "12.75"}),
        json!({"available": "12.5", "held": "0.25"}),
        json!({"total": "12.76", "available": "12.5", "held": "0.25"}),
        json!({"total": "0", "available": "0", "held": "0"}),
        json!({"total": "-12.75", "available": "12.5", "held": "0.25"}),
        json!({"total": "12.75", "available": "12.5", "held": "0.25", "note": "x"}),
    ] {
        let error = with_amounts(bad.clone()).refusal();
        assert_eq!(error.refusal, Refusal::Balances, "{bad}");
    }
}

/// A live case holding 1000.5 ADA, quoted at 0.3812 to 0.38125, with
/// a 500.00 limit.
fn ada_case() -> Case {
    let mut case = Case::live();

    case.add_wallet("ADA", "1000.5", "1000.5", "0");
    case.add_mark("ADA-USD", "0.3812", "0.38125");
    case.policy["products"]["ADA-USD"] = json!({"max_position_usd": "500"});

    case
}

#[test]
fn a_coin_priced_near_a_dollar_is_measured_in_a_finer_tick() {
    let exposure = ada_case().run();

    // 1000.5 ADA at 0.38125 is 381.440625, rounded up to a cent. With a
    // tick of one cent the ask would be 0.39 and the value 390.20.
    let ada = measured(&exposure, "ADA-USD");

    assert_eq!(ada.position_lots, 100_050_000_000);
    assert_eq!(ada.mark_ticks, 381_250);
    assert_eq!(ada.price_scale, Some(6));
    assert_eq!(ada.marked_usd, "381.45");
    assert_eq!(ada.utilization_bps, 7_629);
    assert_eq!(ada.headroom_usd, "118.55");
    assert!(!ada.breached);

    // BTC, ETH and SOL keep a tick of one cent and their numbers.
    for product in ["BTC-USD", "ETH-USD", "SOL-USD"] {
        assert_eq!(measured(&exposure, product).price_scale, None);
    }

    assert_eq!(measured(&exposure, "BTC-USD").mark_ticks, 10_000_001);
    assert_eq!(measured(&exposure, "BTC-USD").marked_usd, "1500.01");
    assert_eq!(measured(&exposure, "ETH-USD").marked_usd, "1200.01");

    // Lines stay in riskrt's asset order, and the gross is their sum.
    let products: Vec<&str> = exposure.assets.iter().map(AssetLine::product).collect();

    assert_eq!(products, ["BTC-USD", "ETH-USD", "SOL-USD", "ADA-USD"]);
    assert_eq!(gross_usd(&exposure).0, "3081.47");
    assert!(exposure.outside.is_empty());

    // A mark with more than six decimals still rounds up.
    let mut deep = ada_case();

    deep.marks["marks"][3]["ask"] = json!("0.3812501");

    assert_eq!(measured(&deep.run(), "ADA-USD").mark_ticks, 381_251);

    // XRP and LINK are measured the same way.
    let mut more = ada_case();

    more.add_wallet("XRP", "10", "10", "0");
    more.add_mark("XRP-USD", "2.1344", "2.1345");
    more.policy["products"]["XRP-USD"] = json!({"max_position_usd": "500"});
    more.add_wallet("LINK", "2", "2", "0");
    more.add_mark("LINK-USD", "14.123", "14.125");
    more.policy["products"]["LINK-USD"] = json!({"max_position_usd": "500"});

    let exposure = more.run();

    assert_eq!(measured(&exposure, "XRP-USD").mark_ticks, 2_134_500);
    assert_eq!(measured(&exposure, "XRP-USD").marked_usd, "21.35");
    assert_eq!(measured(&exposure, "LINK-USD").price_scale, Some(6));
    assert_eq!(measured(&exposure, "LINK-USD").marked_usd, "28.25");
    assert_eq!(exposure.assets.len(), 6);
}

#[test]
fn a_finer_tick_is_stated_on_its_line_and_checked() {
    let exposure = ada_case().run();

    let text = exposure.to_json().unwrap();

    assert_eq!(Exposure::open(text.as_bytes()).unwrap(), exposure);

    // The file's units stay lots of 0.00000001 and ticks of a cent.
    // Only the ADA line names a scale of its own.
    let sealed = body(&text);

    assert_eq!(
        sealed["units"],
        json!({"quantity_scale": 8, "price_scale": 2})
    );
    assert_eq!(sealed["assets"][3]["price_scale"], json!(6));

    for line in 0..3 {
        assert!(sealed["assets"][line].get("price_scale").is_none());
    }

    let reason = |edit: Edit| {
        let mut body = sealed.clone();

        edit(&mut body);

        let error = Exposure::open(&seal(EXPOSURE_SCHEMA, &body)).unwrap_err();

        assert_eq!(error.refusal, Refusal::Document);

        error.reason
    };

    let derived = "numbers do not follow from the recorded quantities and marks";

    // The scale of a line follows from its product and cannot be edited.
    assert_eq!(
        reason(|body| body["assets"][3]["price_scale"] = json!(2)),
        derived
    );
    assert_eq!(
        reason(|body| {
            body["assets"][3]
                .as_object_mut()
                .unwrap()
                .remove("price_scale");
        }),
        derived
    );
    assert_eq!(
        reason(|body| body["assets"][0]["price_scale"] = json!(6)),
        derived
    );
    assert_eq!(
        reason(|body| body["assets"][3]["mark_ticks"] = json!(39)),
        derived
    );
}

#[test]
fn inputs_from_different_places_are_refused() {
    let mut mixed = Case::live();

    mixed.marks["environment"] = json!("fixture");

    let error = mixed.refusal();

    assert_eq!(error.refusal, Refusal::Disagreement);
    assert_eq!(error.reason, "balances are live, marks are fixture");

    let mut venue = Case::live();

    venue.marks["venue"] = json!("other-venue");

    assert_eq!(venue.refusal().refusal, Refusal::Disagreement);

    // The two files cannot stand in for each other.
    let swapped = assess(
        MARKS.as_bytes(),
        BALANCES.as_bytes(),
        POLICY.as_bytes(),
        NOW_MS,
    )
    .unwrap_err();

    assert_eq!(swapped.refusal, Refusal::Balances);
    assert!(
        swapped
            .reason
            .contains("expected pauli.desk-observation.v1")
    );
}

#[test]
fn damaged_or_authoritative_inputs_are_refused() {
    let edited = BALANCES.replace("\"total\": \"0.015\"", "\"total\": \"0.016\"");

    let error = assess(
        edited.as_bytes(),
        MARKS.as_bytes(),
        POLICY.as_bytes(),
        NOW_MS,
    )
    .unwrap_err();

    assert_eq!(error.refusal, Refusal::Balances);
    assert!(error.reason.contains("checksum"));

    // Sealed again, the total no longer adds up.
    let mut resealed = Case::live();

    resealed.balances["positions"][0]["total"] = json!("0.016");

    let error = resealed.refusal();

    assert_eq!(error.refusal, Refusal::Balances);
    assert_eq!(error.reason, "inconsistent BTC wallet amounts");

    let mut authority = Case::live();

    authority.balances["trading_authorized"] = json!(true);

    assert!(authority.refusal().reason.contains("authority"));

    let mut scope = Case::live();

    scope.balances["key_scope"] = json!("trade");

    assert!(scope.refusal().reason.contains("authority"));

    let mut counts = Case::live();

    counts.balances["accounts_observed"] = json!(9);

    assert_eq!(counts.refusal().reason, "wallet counts do not add up");

    let mut extra = Case::live();

    extra.balances["positions"][0]["usd_value"] = json!("1500");

    assert!(extra.refusal().reason.contains("unexpected layout"));

    let mut crossed = Case::live();

    crossed.marks["marks"][1]["bid"] = json!("4000.02");

    let error = crossed.refusal();

    assert_eq!(error.refusal, Refusal::Marks);
    assert_eq!(error.reason, "inconsistent ETH-USD mark");

    let mut zero = Case::live();

    zero.marks["marks"][0]["bid"] = json!("0");

    assert_eq!(zero.refusal().refusal, Refusal::Marks);
}

#[test]
fn the_policy_has_no_defaults_and_no_loose_ends() {
    let cases: [(&str, Edit); 11] = [
        ("expected riskrt.desk-exposure-policy.v1", |policy| {
            policy["schema"] = json!("riskrt.desk-exposure-policy.v2");
        }),
        ("version must be at least 1", |policy| {
            policy["version"] = json!(0);
        }),
        ("max_age_seconds must be between", |policy| {
            policy["max_age_seconds"] = json!(0);
        }),
        ("max_age_seconds must be between", |policy| {
            policy["max_age_seconds"] = json!(3_601);
        }),
        (
            "max_gross_position_usd must be a positive amount",
            |policy| {
                policy["max_gross_position_usd"] = json!("0");
            },
        ),
        (
            "max_gross_position_usd must be a positive amount",
            |policy| {
                policy["max_gross_position_usd"] = json!("5000.001");
            },
        ),
        ("unexpected layout", |policy| {
            policy["max_gross_position_usd"] = json!(5000);
        }),
        ("products must name at least one product", |policy| {
            policy["products"] = json!({});
        }),
        ("riskrt does not model GRT-USD", |policy| {
            policy["products"]["GRT-USD"] = json!({"max_position_usd": "100"});
        }),
        (
            "BTC-USD max_position_usd must be a positive amount",
            |policy| {
                policy["products"]["BTC-USD"]["max_position_usd"] = json!("-1");
            },
        ),
        ("unexpected layout", |policy| {
            policy["products"]["BTC-USD"]["max_order_usd"] = json!("1");
        }),
    ];

    for (expected, edit) in cases {
        let mut case = Case::live();

        edit(&mut case.policy);

        let error = case.refusal();

        assert_eq!(error.refusal, Refusal::Policy, "{expected}");
        assert!(error.reason.contains(expected), "{}", error.reason);
    }

    let missing = assess(BALANCES.as_bytes(), MARKS.as_bytes(), b"", NOW_MS).unwrap_err();

    assert_eq!(missing.refusal, Refusal::Policy);
}

#[test]
fn the_policy_that_was_used_is_recorded() {
    let first = Case::live().run();

    let mut changed = Case::live();

    changed.policy["version"] = json!(2);

    let second = changed.run();

    assert_eq!(first.policy.version, 1);
    assert_eq!(second.policy.version, 2);
    assert_ne!(first.policy.sha256, second.policy.sha256);

    assert_eq!(first.inputs.balances.observed_start_ms, BALANCES_START_MS);
    assert_eq!(first.inputs.marks.observed_end_ms, FIXTURE_END_MS);
}

#[test]
fn an_exposure_file_must_follow_from_what_it_records() {
    let reason = |edit: Edit| {
        let mut body = body(EXPOSURE);

        edit(&mut body);

        let error = Exposure::open(&seal(EXPOSURE_SCHEMA, &body)).unwrap_err();

        assert_eq!(error.refusal, Refusal::Document);

        error.reason
    };

    let derived = "numbers do not follow from the recorded quantities and marks";

    assert_eq!(
        reason(|body| body["assets"][0]["marked_usd"] = json!("1400.01")),
        derived
    );
    assert_eq!(
        reason(|body| body["assets"][0]["position_lots"] = json!(1)),
        derived
    );
    assert_eq!(
        reason(|body| body["assets"][1]["breached"] = json!(false)),
        derived
    );
    assert_eq!(
        reason(|body| body["assets"][2]["concentration_bps"] = json!(1)),
        derived
    );
    assert_eq!(
        reason(|body| body["gross"]["marked_usd"] = json!("2700.03")),
        derived
    );
    assert_eq!(
        reason(|body| {
            body["gross"] = json!({"status": "unknown", "limit_usd": "5000.00", "reason": "x"});
        }),
        derived
    );

    assert_eq!(
        reason(|body| body["complete_and_idle"] = json!(true)),
        "file claims authority a summary never has"
    );
    assert_eq!(
        reason(|body| body["trading_authorized"] = json!(true)),
        "file claims authority a summary never has"
    );
    assert_eq!(
        reason(|body| body["valuation"] = json!("mid")),
        "unknown basis, quote currency or valuation"
    );
    assert_eq!(
        reason(|body| body["assets"].as_array_mut().unwrap().swap(0, 1)),
        "products are repeated or out of order"
    );
    assert_eq!(
        reason(|body| body["assets"][0]["total"] = json!("0.0150")),
        "invalid BTC-USD amount"
    );
    assert_eq!(
        reason(|body| {
            body["outside"] = json!([{"currency": "BTC", "reason": "not modelled by riskrt"}]);
        }),
        "invalid, repeated or covered wallet outside"
    );

    assert!(reason(|body| body["assets"][0]["usd_value"] = json!("1")).contains("layout"));
    assert!(reason(|body| body["note"] = json!("x")).contains("layout"));

    // Without a new seal an edit is caught by the checksum.
    let edited = EXPOSURE.replace("\"marked_usd\": \"1500.01\"", "\"marked_usd\": \"1.01\"");

    assert!(
        Exposure::open(edited.as_bytes())
            .unwrap_err()
            .reason
            .contains("checksum")
    );

    // Pauli's files are not exposure files.
    assert!(Exposure::open(BALANCES.as_bytes()).is_err());
}

/// The value line of a valued summary: valuation, exact cash,
/// cash, holdings and net in cents, each product's value, and
/// the count of wallets left out.
type Worth<'a> = (&'a str, &'a str, [&'a str; 3], Vec<(&'a str, &'a str)>, u64);

fn value(exposure: &Exposure) -> Worth<'_> {
    match exposure.portfolio.as_ref().unwrap() {
        PortfolioLine::Measured {
            valuation,
            cash,
            cash_usd,
            holdings,
            holdings_usd,
            net_usd,
            unvalued_wallets,
            ..
        } => (
            valuation,
            cash,
            [cash_usd, holdings_usd, net_usd],
            holdings
                .iter()
                .map(|line| (line.product.as_str(), line.value_usd.as_str()))
                .collect(),
            *unvalued_wallets,
        ),

        PortfolioLine::Unknown { reason } => panic!("the value is unknown: {reason}"),
    }
}

fn no_value(exposure: &Exposure) -> &str {
    match exposure.portfolio.as_ref().unwrap() {
        PortfolioLine::Unknown { reason } => reason,

        PortfolioLine::Measured { .. } => panic!("the value is measured"),
    }
}

#[test]
fn the_value_is_stated_only_when_asked_for() {
    let case = Case::fixture();

    // The plain summary, and so the committed file, is unchanged.
    assert_eq!(case.run().portfolio, None);
    assert!(!EXPOSURE.contains("portfolio"));

    let valued = case.valued();

    assert!(valued.portfolio.as_ref().unwrap().is_measured());

    // Everything else is the plain summary.
    let mut plain = valued.clone();

    plain.portfolio = None;

    assert_eq!(plain, case.run());

    // The valued file is sealed, opens again and is checked.
    let text = valued.to_json().unwrap();

    assert_eq!(Exposure::open(text.as_bytes()).unwrap(), valued);
    assert!(valued.report().contains(
        "  value    3975.75 USD at the bid: holdings 2700.00, cash 1275.75, 0 wallets not valued\n"
    ));
    assert!(!case.run().report().contains("  value  "));

    // The line without amounts says whether a value is stated.
    assert!(valued.counts().ends_with("0 outside, value measured"));
    assert!(case.run().counts().ends_with("0 outside"));
}

#[test]
fn holdings_are_valued_at_the_bid_and_rounded_down() {
    // 0.015 BTC at 100000.00 and 0.3 ETH at 4000.00, with no SOL,
    // beside 1275.75 USD. The exposure prices the same holdings
    // at the ask and rounds up.
    let exposure = Case::fixture().valued();

    assert_eq!(
        value(&exposure),
        (
            "bid",
            "1275.75",
            ["1275.75", "2700.00", "3975.75"],
            vec![
                ("BTC-USD", "1500.00"),
                ("ETH-USD", "1200.00"),
                ("SOL-USD", "0.00")
            ],
            0
        )
    );
    assert_eq!(gross_usd(&exposure).0, "2700.02");

    // Fractions of a cent are dropped from each holding and from
    // the cash before they are added: 0.01234567 at 99999.99 is
    // 1234.5668765433, 3.3333 at 3999.99 is 13333.166667, and the
    // two cash wallets hold 10.019 and 0.009.
    let mut case = Case::live();

    case.balances["positions"][0]["total"] = json!("0.01234567");
    case.balances["positions"][0]["available"] = json!("0.01234567");
    case.balances["positions"][1]["total"] = json!("3.3333");
    case.balances["positions"][1]["available"] = json!("3.2833");
    case.marks["marks"][0]["bid"] = json!("99999.99");
    case.marks["marks"][1]["bid"] = json!("3999.99");
    case.balances["cash"][0]["total"] = json!("10.019");
    case.balances["cash"][0]["available"] = json!("10.019");
    case.balances["cash"][0]["held"] = json!("0");

    let second = json!({
        "account_hash": HASH,
        "currency": "USD",
        "total": "0.009",
        "available": "0.009",
        "held": "0",
    });

    case.balances["cash"].as_array_mut().unwrap().push(second);
    case.count_one_more();

    let exposure = case.valued();

    assert_eq!(
        value(&exposure),
        (
            "bid",
            "10.028",
            ["10.02", "14567.72", "14577.74"],
            vec![
                ("BTC-USD", "1234.56"),
                ("ETH-USD", "13333.16"),
                ("SOL-USD", "0.00")
            ],
            0
        )
    );

    // A wallet outside the limits is counted, never valued.
    case.add_wallet("DOGE", "1000", "1000", "0");

    assert_eq!(value(&case.valued()).4, 1);
    assert_eq!(value(&case.valued()).2, ["10.02", "14567.72", "14577.74"]);
}

#[test]
fn no_value_is_stated_when_a_product_or_the_cash_is_unknown() {
    // One product without a usable price.
    let mut case = Case::live();

    case.marks["marks"].as_array_mut().unwrap().remove(1);

    let exposure = case.valued();

    assert_eq!(
        no_value(&exposure),
        "1 of 3 covered products could not be measured"
    );
    assert!(!exposure.gross.is_measured());
    assert!(exposure.counts().ends_with("0 outside, value unknown"));
    assert_eq!(
        Exposure::open(exposure.to_json().unwrap().as_bytes()).unwrap(),
        exposure
    );
    assert!(
        exposure
            .report()
            .contains("  value    UNKNOWN: 1 of 3 covered products could not be measured\n")
    );

    // The cash wallet is listed as unreadable instead of read.
    let mut case = Case::live();

    case.balances["cash"] = json!([]);
    case.balances["unreadable_accounts"] = json!([{
        "account_hash": HASH,
        "currency": "USD",
        "reason": "account is not ready",
    }]);

    let exposure = case.valued();

    assert_eq!(
        no_value(&exposure),
        "the venue reports the USD wallet as not ready"
    );
    assert!(exposure.gross.is_measured());

    case.balances["unreadable_accounts"][0]["reason"] = json!("venue timeout");

    assert_eq!(
        no_value(&case.valued()),
        "pauli could not read the USD wallet"
    );

    // Cash in another currency is not converted.
    let mut case = Case::live();

    case.balances["cash_currency"] = json!("EUR");
    case.balances["cash"][0]["currency"] = json!("EUR");

    assert_eq!(no_value(&case.valued()), "cash is held in EUR, not USD");

    // No cash wallet at all is a cash total of zero.
    let mut case = Case::live();

    case.balances["cash"] = json!([]);

    let count = case.balances["accounts_observed"].as_u64().unwrap();

    case.balances["accounts_observed"] = json!(count - 1);

    assert_eq!(value(&case.valued()).1, "0");
    assert_eq!(value(&case.valued()).2, ["0.00", "2700.00", "2700.00"]);
}

#[test]
fn a_value_must_follow_from_what_the_file_records() {
    let valued = body(&Case::fixture().valued().to_json().unwrap());

    let reason = |edit: Edit| {
        let mut body = valued.clone();

        edit(&mut body);

        let error = Exposure::open(&seal(EXPOSURE_SCHEMA, &body)).unwrap_err();

        assert_eq!(error.refusal, Refusal::Document);

        error.reason
    };

    let derived = "the value does not follow from the recorded quantities, bids and cash";

    assert_eq!(
        reason(|body| body["portfolio"]["net_usd"] = json!("3975.76")),
        derived
    );
    assert_eq!(
        reason(|body| body["portfolio"]["holdings_usd"] = json!("2700.02")),
        derived
    );
    assert_eq!(
        reason(|body| body["portfolio"]["holdings"][0]["value_usd"] = json!("1500.01")),
        derived
    );
    assert_eq!(
        reason(|body| body["portfolio"]["holdings"][1]["product"] = json!("SOL-USD")),
        derived
    );
    assert_eq!(
        reason(|body| body["portfolio"]["cash"] = json!("2275.75")),
        derived
    );
    assert_eq!(
        reason(|body| body["portfolio"]["cash_usd"] = json!("1275.76")),
        derived
    );
    assert_eq!(
        reason(|body| body["portfolio"]["unvalued_wallets"] = json!(1)),
        derived
    );

    // A measured file cannot be relabelled unknown, and an
    // unknown one needs a reason.
    assert_eq!(
        reason(|body| {
            body["portfolio"] = json!({"status": "unknown", "reason": ""});
        }),
        "invalid portfolio line"
    );
    assert_eq!(
        reason(|body| body["portfolio"]["valuation"] = json!("ask")),
        "unknown portfolio valuation"
    );
    assert_eq!(
        reason(|body| body["portfolio"]["cash"] = json!("1275.750")),
        "invalid cash amount"
    );
    assert!(reason(|body| body["portfolio"]["pnl_usd"] = json!("1.00")).contains("layout"));

    // A value cannot be claimed while a product is unknown.
    let mut case = Case::live();

    case.marks["marks"].as_array_mut().unwrap().remove(1);

    let mut unknown = body(&case.valued().to_json().unwrap());

    unknown["portfolio"] = valued["portfolio"].clone();

    assert_eq!(
        Exposure::open(&seal(EXPOSURE_SCHEMA, &unknown))
            .unwrap_err()
            .reason,
        derived
    );
}

/// The wallets counted as cash at par, and their sum.
fn par(exposure: &Exposure) -> (Vec<(&str, &str, &str)>, Option<&str>) {
    match exposure.portfolio.as_ref().unwrap() {
        PortfolioLine::Measured {
            par_cash,
            par_cash_usd,
            ..
        } => (
            par_cash
                .iter()
                .map(|entry: &ParCash| {
                    (
                        entry.currency.as_str(),
                        entry.total.as_str(),
                        entry.value_usd.as_str(),
                    )
                })
                .collect(),
            par_cash_usd.as_deref(),
        ),

        PortfolioLine::Unknown { reason } => panic!("the value is unknown: {reason}"),
    }
}

#[test]
fn a_wallet_the_limits_file_counts_as_cash_is_valued_at_one_dollar() {
    // 350.019 USDC beside the fixture's 0.015 BTC, 0.3 ETH and
    // 1275.75 USD. Nothing prices USDC, so it is outside.
    let mut case = Case::live();

    case.add_wallet("USDC", "350.019", "350.019", "0");

    let undeclared = case.valued();

    assert_eq!(par(&undeclared), (vec![], None));
    assert_eq!(value(&undeclared).2, ["1275.75", "2700.00", "3975.75"]);
    assert_eq!(value(&undeclared).4, 1);
    assert!(!undeclared.to_json().unwrap().contains("par_cash"));

    // The limits file says to count it as cash. It is valued at
    // one dollar a unit, rounded down, and joins the net.
    case.policy["cash_at_par"] = json!(["USDC"]);

    let declared = case.valued();

    assert_eq!(
        par(&declared),
        (vec![("USDC", "350.019", "350.01")], Some("350.01"))
    );
    assert_eq!(value(&declared).2, ["1275.75", "2700.00", "4325.76"]);
    assert_eq!(value(&declared).4, 0);
    assert!(declared.report().contains(
        "  value    4325.76 USD at the bid: holdings 2700.00, cash 1275.75, \
         cash at par 350.01, 0 wallets not valued\n"
    ));

    // It changes no exposure. The wallet stays outside every
    // limit, and only the recorded policy differs.
    assert_eq!(outside(&declared), [("USDC", "not modelled by riskrt")]);
    assert_eq!(declared.assets, undeclared.assets);
    assert_eq!(declared.gross, undeclared.gross);
    assert_ne!(declared.policy, undeclared.policy);
    assert_eq!(case.run().portfolio, None);

    // The file opens again and is checked.
    assert_eq!(
        Exposure::open(declared.to_json().unwrap().as_bytes()).unwrap(),
        declared
    );

    // Another wallet outside is still counted and not valued.
    case.add_wallet("DOGE", "1000", "1000", "0");

    assert_eq!(value(&case.valued()).4, 1);
    assert_eq!(value(&case.valued()).2, ["1275.75", "2700.00", "4325.76"]);

    // Two wallets of the currency are summed first, and a named
    // currency with no wallet counts as nothing.
    let mut case = Case::live();

    case.policy["cash_at_par"] = json!(["USDT", "USDC"]);
    case.add_wallet("USDC", "0.006", "0.006", "0");
    case.add_wallet("USDC", "0.006", "0.006", "0");

    assert_eq!(
        par(&case.valued()),
        (
            vec![("USDC", "0.012", "0.01"), ("USDT", "0", "0.00")],
            Some("0.01")
        )
    );
    assert_eq!(value(&case.valued()).2, ["1275.75", "2700.00", "3975.76"]);
}

#[test]
fn cash_at_par_that_cannot_be_read_leaves_the_value_unknown() {
    let mut case = Case::live();

    case.policy["cash_at_par"] = json!(["USDC"]);
    case.add_unreadable("USDC");

    assert_eq!(
        no_value(&case.valued()),
        "the venue reports the USDC wallet as not ready"
    );

    let mut case = Case::live();

    case.policy["cash_at_par"] = json!(["USDC"]);
    case.add_unreadable_for("USDC", "venue timeout");

    let exposure = case.valued();

    assert_eq!(no_value(&exposure), "pauli could not read the USDC wallet");
    assert!(exposure.gross.is_measured());
    assert_eq!(
        Exposure::open(exposure.to_json().unwrap().as_bytes()).unwrap(),
        exposure
    );
}

#[test]
fn the_limits_file_names_cash_at_par_strictly() {
    let cases: [(&str, Edit); 7] = [
        (
            "cash_at_par names usdc, which is not a currency code",
            |policy| {
                policy["cash_at_par"] = json!(["usdc"]);
            },
        ),
        (
            "cash_at_par must not name USD, which is the cash itself",
            |policy| {
                policy["cash_at_par"] = json!(["USD"]);
            },
        ),
        (
            "cash_at_par must not name BTC, which riskrt prices",
            |policy| {
                policy["cash_at_par"] = json!(["BTC"]);
            },
        ),
        // LINK is priced by riskrt even where the file sets no limit for it.
        (
            "cash_at_par must not name LINK, which riskrt prices",
            |policy| {
                policy["cash_at_par"] = json!(["LINK"]);
            },
        ),
        ("cash_at_par names USDC twice", |policy| {
            policy["cash_at_par"] = json!(["USDC", "USDC"]);
        }),
        ("cash_at_par may name at most 4 currencies", |policy| {
            policy["cash_at_par"] = json!(["USDC", "USDT", "DAI", "PYUSD", "USDS"]);
        }),
        ("unexpected layout", |policy| {
            policy["cash_at_par"] = json!("USDC");
        }),
    ];

    for (expected, edit) in cases {
        let mut case = Case::live();

        edit(&mut case.policy);

        let error = case.at(NOW_MS).unwrap_err();

        assert_eq!(error.refusal, Refusal::Policy, "{expected}");
        assert!(error.reason.contains(expected), "{}", error.reason);
    }

    // An empty list is the same as none.
    let mut case = Case::live();

    case.policy["cash_at_par"] = json!([]);

    assert_eq!(par(&case.valued()), (vec![], None));
}

#[test]
fn cash_at_par_must_follow_from_what_the_file_records() {
    let mut case = Case::live();

    case.policy["cash_at_par"] = json!(["USDC", "USDT"]);
    case.add_wallet("USDC", "350.019", "350.019", "0");
    case.add_wallet("USDT", "2", "2", "0");

    let valued = body(&case.valued().to_json().unwrap());

    let reason = |edit: Edit| {
        let mut body = valued.clone();

        edit(&mut body);

        let error = Exposure::open(&seal(EXPOSURE_SCHEMA, &body)).unwrap_err();

        assert_eq!(error.refusal, Refusal::Document);

        error.reason
    };

    let derived = "the value does not follow from the recorded quantities, bids and cash";

    assert_eq!(
        reason(|body| body["portfolio"]["par_cash"][0]["value_usd"] = json!("350.02")),
        derived
    );
    assert_eq!(
        reason(|body| body["portfolio"]["par_cash"][0]["total"] = json!("351.019")),
        derived
    );
    assert_eq!(
        reason(|body| body["portfolio"]["par_cash_usd"] = json!("352.02")),
        derived
    );
    assert_eq!(
        reason(|body| {
            body["portfolio"]
                .as_object_mut()
                .unwrap()
                .remove("par_cash_usd");
        }),
        derived
    );
    // Dropping a wallet from the list leaves the net and the
    // count of wallets not valued wrong.
    assert_eq!(
        reason(|body| {
            body["portfolio"]["par_cash"].as_array_mut().unwrap().pop();
        }),
        derived
    );
    assert_eq!(
        reason(|body| body["portfolio"]["unvalued_wallets"] = json!(2)),
        derived
    );

    let invalid = "invalid cash at par wallet";

    assert_eq!(
        reason(|body| body["portfolio"]["par_cash"][0]["currency"] = json!("USD")),
        invalid
    );
    assert_eq!(
        reason(|body| body["portfolio"]["par_cash"][0]["currency"] = json!("usdc")),
        invalid
    );
    // One entry a currency, in currency order.
    assert_eq!(
        reason(|body| body["portfolio"]["par_cash"][1]["currency"] = json!("USDC")),
        invalid
    );
    assert_eq!(
        reason(|body| {
            body["portfolio"]["par_cash"]
                .as_array_mut()
                .unwrap()
                .swap(0, 1);
        }),
        invalid
    );
    assert_eq!(
        reason(|body| body["portfolio"]["par_cash"][0]["total"] = json!("350.0190")),
        "invalid cash at par amount"
    );
    assert!(
        reason(|body| body["portfolio"]["par_cash"][0]["bid"] = json!("1.00")).contains("layout")
    );
}

#[cfg(unix)]
#[path = "desk_exposure/reconciliation.rs"]
mod reconciliation;
