//! Generate deterministic paper coordinator request files.
//!
//! The generated artifacts may be submitted individually
//! with the riskrt-paper executable.

#[path = "../tests/support/paper.rs"]
mod fixture;

use std::error::Error;

use std::fs;

use std::path::{Path, PathBuf};

use riskrt_crypto::ledger::durable::paper::bridge::{BridgeCommand, encode_request};

fn write_request(
    directory: &Path,
    filename: &str,
    command: BridgeCommand,
) -> Result<(), Box<dyn Error>> {
    let bytes = encode_request(&command)?;

    let path = directory.join(filename);

    fs::write(&path, bytes)?;

    println!("  {:24} {}", command.action(), path.display(),);

    Ok(())
}

fn generate(directory: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir(directory)?;

    let scenario = fixture::scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    println!("riskrt paper request generator");

    println!("==============================");

    write_request(
        directory,
        "00-create.rrpc",
        BridgeCommand::Create(Box::new(scenario.genesis)),
    )?;

    write_request(
        directory,
        "01-admit.rrpc",
        BridgeCommand::Admit(Box::new(scenario.command.clone())),
    )?;

    write_request(
        directory,
        "02-consume.rrpc",
        BridgeCommand::Consume {
            intent: Box::new(scenario.command.intent.clone()),

            at: 1_001,
        },
    )?;

    write_request(
        directory,
        "03-fill.rrpc",
        BridgeCommand::Fill(Box::new(scenario.fill.clone())),
    )?;

    write_request(
        directory,
        "04-duplicate-fill.rrpc",
        BridgeCommand::Fill(Box::new(scenario.fill)),
    )?;

    write_request(
        directory,
        "05-terminal.rrpc",
        BridgeCommand::Terminal(Box::new(scenario.terminal)),
    )?;

    write_request(
        directory,
        "06-status.rrpc",
        BridgeCommand::Status(scope.clone()),
    )?;

    write_request(
        directory,
        "07-approval.rrpc",
        BridgeCommand::Approval {
            scope: scope.clone(),

            approval_id: "approval-1".to_owned(),
        },
    )?;

    let mut second = scenario.command;

    second.intent.order.approval_id = "approval-2".to_owned();

    second.intent.order.client_order_id = "order-2".to_owned();

    second.intent.order.fingerprint = "b".repeat(64);

    second.intent.proposal_id = "proposal-2".to_owned();

    second.market.sequence = 2;

    second.now = 1_004;

    for mark in second.market.marks.values_mut() {
        mark.observed_at = second.now;
    }

    write_request(
        directory,
        "08-second-admit.rrpc",
        BridgeCommand::Admit(Box::new(second)),
    )?;

    write_request(
        directory,
        "09-final-status.rrpc",
        BridgeCommand::Status(scope),
    )?;

    println!("\nGenerated 10 paper request artifacts.");

    println!(
        "No journal mutation or exchange request \
         was performed."
    );

    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1);

    let directory = arguments
        .next()
        .map(PathBuf::from)
        .ok_or("usage: paper_bridge <new-output-directory>")?;

    if arguments.next().is_some() {
        return Err("unexpected command-line arguments".into());
    }

    generate(&directory)
}
