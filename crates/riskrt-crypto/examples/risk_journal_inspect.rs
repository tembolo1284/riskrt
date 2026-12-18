//! Read-only crypto risk journal inspection.
//!
//! Usage:
//! cargo run -p riskrt-crypto \
//!     --example risk_journal_inspect -- PATH

use std::error::Error;
use std::io;
use std::path::PathBuf;

use riskrt_crypto::replay::inspect_journal;

fn usd(cents: u128) -> String {
    format!("${}.{:02}", cents / 100, cents % 100,)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);

    let path = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected journal path"))?;

    if args.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected exactly one journal path",
        )
        .into());
    }

    let inspection = inspect_journal(&path)?;

    let registry = inspection.registry();

    println!("riskrt journal inspection");

    println!("=========================");

    println!("Journal: {}", path.display());

    println!("Portfolio: {}", registry.portfolio_id());

    println!("Last sequence: {}", inspection.last_sequence());

    println!("Historical approvals: {}", registry.len());

    println!("Registry capacity: {}", registry.capacity());

    println!(
        "Latest policy version: {:?}",
        registry.last_policy_version()
    );

    println!(
        "Latest snapshot version: {:?}",
        registry.last_snapshot_version()
    );

    println!("Active reservation: {}", registry.is_busy());

    if let Some(record) = registry.active() {
        println!();

        println!("Outstanding approval:");

        println!("  Approval ID: {}", record.approval_id());

        println!("  Client order ID: {}", record.client_order_id());

        println!("  Fingerprint: {}", record.fingerprint());

        println!("  State: {:?}", record.state());

        println!("  Issued at: {}", record.issued_at());

        println!("  Expires at: {}", record.expires_at());

        println!(
            "  Reserved USD: {}",
            usd(record.reservation().reserved_usd_cents())
        );

        println!(
            "  Reserved sell lots: {}",
            record.reservation().reserved_sell_lots()
        );

        println!(
            "  Pending buy lots: {}",
            record.reservation().pending_buy_lots()
        );
    }

    println!();

    println!("Structural and semantic replay: PASSED");

    println!("Read-only inspection complete.");

    Ok(())
}
