use std::{fs, io::Read, net::SocketAddr, num::NonZeroU16, ops::Deref, path::Path};

pub use crate::base::{
    CANCEL_LOTS, INITIAL_CASH, LabResult, MAKER_FEE, MAKER_INITIAL_HOLD, MAKER_LOTS,
    MAKER_PARTIAL_HOLD, PRICE_TICKS, SYMBOL_ID, TAKER_LOTS, TRADE_QUOTE, WIRE_ID,
    independent_market, instrument, market, report_clock,
};
use crate::{base, check, fixture::ACCOUNT_ID, input::LabInput, store::ClientStore};
use dirac_planck_intake::{ExecutionIds, Mapping, ReplayClock, bind_json};
use pauli_core::{
    ClientOrderId,
    venue::{ExecutionEnvironment, ExecutionScope, VenueId},
};
use riskrt_crypto::ledger::{USD_ATOMS_PER_CENT, durable::paper::PaperGenesis};
use riskrt_planck::dirac::{DayProposal, MAX_DOCUMENT_BYTES, MAX_REPLAY_AGE_NS, read_day_proposal};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub history: String,
    pub generation: u64,
    pub epoch: u64,
    pub endpoint: SocketAddr,
    pub cash_cents: u64,
    pub review_ns: u64,
    pub dispatch_ns: u64,
    pub next_ns: u64,
}

impl Case {
    pub fn validate(&self, input: &LabInput) -> LabResult<()> {
        let run = input.state_dir.parent().ok_or("missing run")?;
        self.check_identity(&fs::read_to_string(run.join("venue.log"))?)?;
        check(
            self.history.len() == 32
                && self
                    .history
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
                && self.history.bytes().any(|b| b != b'0')
                && self.generation == 1
                && self.epoch > 0
                && self.endpoint == input.endpoint
                && matches!(self.cash_cents, 1000 | 10000)
                && self.review_ns < self.dispatch_ns
                && self.dispatch_ns < self.next_ns,
            "invalid managed run",
        )
    }

    fn check_identity(&self, banner: &str) -> LabResult<()> {
        let mut lines = banner.lines().filter(|line| line.starts_with("identity "));
        let expected = format!(
            "identity history={} generation=1 epoch={}",
            self.history, self.epoch
        );
        check(
            lines.next() == Some(expected.as_str()) && lines.next().is_none(),
            "venue identity mismatch",
        )
    }

    pub fn cash(&self) -> u128 {
        u128::from(self.cash_cents) * USD_ATOMS_PER_CENT
    }

    pub fn roles<'a>(&'a self, day: &'a Day) -> [Role<'a>; 2] {
        [
            Role(self, base::Role::Maker(&day.p)),
            Role(self, base::Role::Taker),
        ]
    }
}

// Reuse the original bindings and policy. Only the managed scope and buyer funding vary.
#[derive(Clone, Copy)]
pub struct Role<'a>(pub &'a Case, pub base::Role<'a>);
impl<'a> Deref for Role<'a> {
    type Target = base::Role<'a>;
    fn deref(&self) -> &Self::Target {
        &self.1
    }
}
impl Role<'_> {
    pub fn scope(self, _: &Path) -> LabResult<ExecutionScope> {
        let (account, portfolio) = match self.1 {
            base::Role::Maker(_) => (ACCOUNT_ID, "paper-portfolio-001"),
            base::Role::Taker => ("shared-seller-account", "shared-seller-portfolio"),
        };
        Ok(ExecutionScope::new(
            VenueId::Planck,
            ExecutionEnvironment::Paper,
            format!("managed-v1-{}", self.0.history),
            account,
            portfolio,
        )?)
    }

    pub fn verify(self, c: &ClientStore) -> LabResult<()> {
        let cp = c.reports.checkpoint();
        check(
            cp.scope() == c.ids.scope()
                && cp.client_id() == self.client_id()
                && cp.epoch().get() == self.0.epoch,
            "managed login mismatch",
        )
    }
}

pub fn genesis(scope: &ExecutionScope, role: Role<'_>) -> LabResult<PaperGenesis> {
    let mut g = base::genesis(scope, role.1)?;
    if matches!(role.1, base::Role::Maker(_)) {
        g.ledger.cash_usd_atoms = role.0.cash();
    }
    Ok(g)
}

pub struct Day {
    pub p: DayProposal,
    pub now: u64,
    text: String,
}
impl Day {
    pub fn read(root: &Path, seq: u64, now: u64) -> LabResult<Self> {
        let pin = match seq {
            2 => "0f527afc02ad47bd39a934baa8b1e13166064c0f6815c27462904168e107c131",
            7 => "cdb0305b54b7d3d60f4f8655c6793015cffdcc7c562a2183f75d15f3f9473574",
            _ => return Err("unexpected sequence".into()),
        };
        let path = root.join(format!("day-sequence-{seq}.json"));
        check(
            fs::symlink_metadata(&path)?.is_file(),
            "invalid proposal path",
        )?;
        let mut text = String::new();
        fs::File::open(path)?
            .take((MAX_DOCUMENT_BYTES + 1) as u64)
            .read_to_string(&mut text)?;
        let p = read_day_proposal(&text, "paper-run-001", ACCOUNT_ID)?;
        p.validate_replay(now)?;
        check(
            format!("{:x}", Sha256::digest(&text)) == pin
                && p.sequence() == seq
                && p.spec_version() == 1
                && p.lots() == u64::from(MAKER_LOTS)
                && p.limit_ticks() == u64::try_from(PRICE_TICKS)?,
            "wrong Dirac export",
        )?;
        Ok(Self { p, now, text })
    }

    pub fn request(&self, c: &ClientStore, id: u64) -> LabResult<String> {
        let b = c.registry.get(id).ok_or("missing Pauli order")?;
        let request = bind_json(
            &self.text,
            &Mapping {
                expected_run: "paper-run-001".into(),
                scope: c.ids.scope().clone(),
                instrument: b.spec().clone(),
                spec_version: b.spec_version(),
                symbol_id: NonZeroU16::new(b.wire().symbol_id).ok_or("zero symbol")?,
            },
            ExecutionIds {
                leg_id: ClientOrderId::new("spot-leg")?,
                client_order_id: b.order().client_order_id().clone(),
            },
            ReplayClock {
                now_ns: self.now,
                max_input_age_ns: MAX_REPLAY_AGE_NS,
            },
        )?;
        check(
            request.order() == b.order()
                && request.scope() == b.key().scope()
                && b.wire().symbol_id == SYMBOL_ID
                && b.wire().client_order_id == id
                && b.order().client_order_id().as_str() == self.p.client_order_id()
                && !request.post_only(),
            "Dirac/Pauli request differs",
        )?;
        Ok(request.fingerprint().into())
    }
}

#[test]
fn require_one_exact_banner() {
    let case = Case {
        history: "0123456789abcdef0123456789abcdef".into(),
        generation: 1,
        epoch: 42,
        endpoint: "127.0.0.1:1234".parse().unwrap(),
        cash_cents: 1000,
        review_ns: 1,
        dispatch_ns: 2,
        next_ns: 3,
    };
    let line = format!("identity history={} generation=1 epoch=42", case.history);
    assert!(case.check_identity(&line).is_ok());
    for bad in [
        String::new(),
        format!("{line}\n{line}"),
        line.replace("0123", "1123"),
        line.replace("epoch=42", "epoch=43"),
        line.replace("generation=1", "generation=2"),
    ] {
        assert!(case.check_identity(&bad).is_err());
    }
}
