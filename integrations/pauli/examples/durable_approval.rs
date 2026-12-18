//! Durable offline risk-to-Pauli lifecycle demonstration.
//!
//! Optional argument: a new journal path to retain after
//! execution. Without an argument, a temporary journal
//! is automatically cleaned up.

#[path = "../fixtures/mod.rs"]
mod fixtures;

use std::error::Error;
use std::io;
use std::path::PathBuf;

use fixtures::{
    NOW, PORTFOLIO, TempJournal, approval_id, filled_evidence, filled_snapshot, fixture, intent,
    limits, reserve,
};

use riskrt_crypto::approval::ApprovalState;

use riskrt_crypto::event::EventError;

use riskrt_crypto::registry::RegistryError;

use riskrt_crypto::replay::ReplayError;

use riskrt_crypto::Reject;

use riskrt_pauli::durable::{DurableError, DurableReviewer};

fn usd(cents: u128) -> String {
    format!("${}.{:02}", cents / 100, cents % 100,)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);

    let supplied = args.next().map(PathBuf::from);

    if args.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected at most one journal path",
        )
        .into());
    }

    let temporary = if supplied.is_none() {
        Some(TempJournal::new())
    } else {
        None
    };

    let path = supplied.unwrap_or_else(|| temporary.as_ref().unwrap().path());

    let (policy, snapshot) = fixture();

    let original = intent(1, 10_000);

    let next = intent(2, 10_000);

    println!("riskrt -> Pauli durable offline demonstration");

    println!("============================================");

    println!("Journal: {}", path.display());

    println!(
        "Initial available cash: {}",
        usd(snapshot.available_usd_cents)
    );

    // --------------------------------------------------------
    // 1. Create durable reservation.
    // --------------------------------------------------------

    {
        let mut reviewer = DurableReviewer::create(&path, PORTFOLIO, 32)?;

        let reservation = reserve(&mut reviewer, &policy, &snapshot, &original, 1, NOW)?;

        println!();

        println!("Durable reservation: PASSED");

        println!("  Sequence: {}", reservation.sequence);

        println!(
            "  Reserved cash: {}",
            usd(reservation.record.reservation().reserved_usd_cents())
        );
    }

    // --------------------------------------------------------
    // 2. Reopen the journal and consume the approval.
    // --------------------------------------------------------

    {
        let mut reviewer = DurableReviewer::recover(&path, PORTFOLIO)?;

        assert_eq!(
            reviewer.registry().active().unwrap().state(),
            ApprovalState::Reserved
        );

        println!();

        println!("Reserved approval recovery: PASSED");

        let prepared = reviewer.prepare_and_consume(
            &approval_id(1),
            &original,
            &policy,
            &snapshot,
            &limits(900),
            NOW + 1,
        )?;

        println!("Durable consumption: PASSED");

        println!("  Sequence: {}", prepared.sequence);

        println!(
            "  Prepared notional: {}",
            usd(u128::from(prepared.prepared.notional_quote_atoms()))
        );
    }

    // --------------------------------------------------------
    // 3. Reopen after consumption but before reconciliation.
    // --------------------------------------------------------

    let refreshed = filled_snapshot(&snapshot);

    {
        let mut reviewer = DurableReviewer::recover(&path, PORTFOLIO)?;

        let record = reviewer
            .registry()
            .active()
            .expect("consumed approval exists")
            .clone();

        assert_eq!(record.state(), ApprovalState::Consumed { at: NOW + 1 });

        println!();

        println!("Consumed approval recovery: PASSED");

        assert!(matches!(
            reserve(&mut reviewer, &policy, &snapshot, &next, 2, NOW + 2,),
            Err(DurableError::Persistence(ReplayError::Event(
                EventError::Registry(RegistryError::PortfolioBusy)
            )))
        ));

        println!("New approval blocked after restart: PASSED");

        let sequence = reviewer.reconcile(
            &approval_id(1),
            filled_evidence(&record),
            &refreshed,
            NOW + 3,
        )?;

        println!("Synthetic durable reconciliation: PASSED");

        println!("  Sequence: {sequence}");
    }

    // --------------------------------------------------------
    // 4. Recover the final reconciled portfolio state.
    // --------------------------------------------------------

    let mut reviewer = DurableReviewer::recover(&path, PORTFOLIO)?;

    assert!(!reviewer.registry().is_busy());

    assert_eq!(reviewer.registry().last_snapshot_version(), Some(2));

    assert!(matches!(
        reserve(&mut reviewer, &policy, &snapshot, &next, 2, NOW + 3,),
        Err(DurableError::Persistence(ReplayError::Event(
            EventError::Registry(RegistryError::SnapshotVersionRegressed)
        )))
    ));

    println!();

    println!("Old snapshot reuse rejected after restart: PASSED");

    assert!(matches!(
        reserve(&mut reviewer, &policy, &refreshed, &next, 2, NOW + 3,),
        Err(DurableError::Persistence(ReplayError::Event(
            EventError::Registry(RegistryError::RiskRejected(Reject::InsufficientUsd))
        )))
    ));

    println!("Insufficient cash rejection after restart: PASSED");

    println!();

    println!("Final durable registry:");

    println!("  Last sequence: {}", reviewer.last_sequence());

    println!("  Historical approvals: {}", reviewer.registry().len());

    println!("  Active reservation: {}", reviewer.registry().is_busy());

    println!(
        "  Latest snapshot: {:?}",
        reviewer.registry().last_snapshot_version()
    );

    println!(
        "  Synthetic remaining USD: {}",
        usd(refreshed.available_usd_cents)
    );

    println!();

    println!("Durable offline integration complete.");

    println!("No Coinbase order was transmitted.");

    Ok(())
}
