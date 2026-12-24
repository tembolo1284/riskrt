//! Faraday's managed, loopback-only paper client. No fixture generator.
#[path = "dirac_lab/model.rs"]
#[allow(dead_code)]
mod base;
#[path = "risk_lab/evidence.rs"]
mod evidence;
#[path = "risk_lab/input.rs"]
mod input;
#[path = "dirac_lab/next_order.rs"]
mod next_order;
#[path = "risk_lab/store.rs"]
mod store;

#[path = "managed/audit.rs"]
mod audit;
#[path = "managed/decision.rs"]
mod decision;
#[path = "managed/model.rs"]
mod model;
#[path = "managed/recovery.rs"]
mod recovery;
#[path = "managed/trade.rs"]
mod trade;

mod fixture {
    pub const ACCOUNT_ID: &str = "paper-account-001";
}

use input::{LabInput, Mode, invalid};
use model::{Case, Day, LabResult};
use std::{
    fs,
    io::{self, Read},
};

fn check(ok: bool, reason: &'static str) -> LabResult<()> {
    if !ok {
        return Err(invalid(reason).into());
    }
    Ok(())
}

fn main() -> LabResult<()> {
    let mut tokens = String::new();
    io::stdin().take(129).read_to_string(&mut tokens)?;
    let input = LabInput::parse(std::env::args().skip(1), &tokens)?;
    let root = input.state_dir.parent().ok_or("missing run")?;
    let case: Case = serde_json::from_slice(&fs::read(root.join("case.json"))?)?;
    case.validate(&input)?;
    let first = Day::read(root, 2, case.review_ns)?;
    let next = Day::read(root, 7, case.next_ns)?;
    check(
        first.p.proposal_id() != next.p.proposal_id(),
        "proposal collision",
    )?;
    match input.mode {
        Mode::Execute => trade::execute(&input, &case, &first),
        Mode::Recover => recovery::recover(&input, &case, &first, &next),
    }
}
