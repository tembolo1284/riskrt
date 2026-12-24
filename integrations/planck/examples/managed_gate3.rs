//! Pinned, local managed restart experiment. Only the two initial modes can dispatch.
#[path = "managed/audit.rs"]
mod audit;
#[path = "dirac_lab/model.rs"]
#[allow(dead_code)]
mod base;
#[path = "managed/decision.rs"]
mod decision;
#[path = "risk_lab/evidence.rs"]
mod evidence;
#[path = "risk_lab/input.rs"]
mod input;
#[path = "managed/model.rs"]
mod model;
#[path = "dirac_lab/next_order.rs"]
mod next_order;
#[path = "restart/review.rs"]
mod review;
#[path = "restart/settle.rs"]
mod settle;
#[path = "risk_lab/store.rs"]
mod store;
#[path = "managed/trade.rs"]
mod trade;

mod fixture {
    pub const ACCOUNT_ID: &str = "paper-account-001";
}

use input::{LabInput, Mode, invalid};
use model::{Case, Day, LabResult};
use pauli_planck::continuation::{Resume, verified};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read},
    path::Path,
    time::{Duration, Instant},
};

fn check(ok: bool, reason: &'static str) -> LabResult<()> {
    if !ok {
        return Err(invalid(reason).into());
    }
    Ok(())
}

fn pause(root: &Path) -> LabResult<()> {
    audit::write(
        root,
        "partial.json",
        &serde_json::json!({"held_cents":549,"remaining":6000}),
    )?;
    wait_for(root, "stopped")
}

fn wait_for(root: &Path, marker: &str) -> LabResult<()> {
    let start = Instant::now();
    while !root.join(marker).try_exists()? {
        check(
            start.elapsed() < Duration::from_secs(30),
            "stop barrier timed out",
        )?;
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn main() -> LabResult<()> {
    let mut args = std::env::args().skip(1);
    let stage = args.next().ok_or("missing stage")?;
    let pin = args.next().ok_or("missing runner pin")?;
    let opening = matches!(stage.as_str(), "closed" | "open");
    let mode = if opening { "execute" } else { "recover" };
    let mut text = String::new();
    io::stdin().take(129).read_to_string(&mut text)?;
    let input = LabInput::parse(std::iter::once(mode.to_owned()).chain(args), &text)?;
    let dir = &input.state_dir;
    let run = dir.parent().ok_or("missing run")?;
    let original = fs::read(run.join("case.json"))?;
    let case: Case = serde_json::from_slice(&original)?;
    case.validate(&input)?;
    let day = Day::read(run, 2, case.review_ns)?;
    let next = Day::read(run, 7, case.next_ns)?;
    check(
        day.p.proposal_id() != next.p.proposal_id(),
        "proposal collision",
    )?;
    if input.mode == Mode::Execute {
        check(
            pin == format!("{:x}", Sha256::digest(&original)),
            "wrong case",
        )?;
        return if stage == "closed" {
            trade::execute(&input, &case, &day)
        } else {
            trade::run(&input, &case, &day, Some(pause))
        };
    }
    if stage == "observe" {
        let bytes = fs::read(run.join("probe.json"))?;
        check(
            pin == format!("{:x}", Sha256::digest(&bytes)),
            "probe changed",
        )?;
        let resume: Resume = serde_json::from_slice(&bytes)?;
        resume.validate(&case.history, case.generation, case.epoch)?;
        let mut sockets = Vec::new();
        for (role, token) in case.roles(&day).into_iter().zip(input.tokens) {
            let c = store::ClientStore::recover(dir, role)?;
            role.verify(&c)?;
            sockets.push(resume.observe(
                &dir.join(role.directory()),
                &c.ids,
                &c.registry,
                &c.reports,
                token,
            )?);
        }
        audit::write(
            dir,
            "observed.json",
            &serde_json::json!({"clients":sockets.len()}),
        )?;
        return wait_for(dir, "offline");
    }
    check(
        matches!(stage.as_str(), "settle" | "interrupt" | "repeat" | "decide"),
        "unknown stage",
    )?;
    let proof = verified(run, &pin)?;
    proof.validate(&case.history, case.generation, case.epoch)?;
    let receipt = settle::reconcile(dir, &case, &day, &proof, stage == "interrupt")?;
    if stage == "settle" {
        return audit::write(dir, "settled.json", &receipt);
    }
    check(
        serde_json::from_slice::<serde_json::Value>(&fs::read(dir.join("settled.json"))?)?
            == receipt,
        "settlement changed",
    )?;
    if stage == "repeat" {
        return audit::write(dir, "replayed.json", &receipt);
    }
    check(
        fs::read(dir.join("settled.json"))? == fs::read(dir.join("replayed.json"))?,
        "receipt bytes differ",
    )?;
    review::decide(dir, &case, &day, &next)
}
