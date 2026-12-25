//! Offline BTC spot and perpetual resource reservation.
#[path = "../tests/support/pools.rs"]
mod pools;
use riskrt_crypto::USD_ATOMS_PER_CENT as C;
use riskrt_crypto::collateral::{Book, View};

fn show(stage: &str, v: &View) {
    println!(
        "{stage} seq={} cash_free_cents={} collateral_free_cents={} active={}",
        v.sequence,
        v.cash_free_atoms / C,
        v.collateral_free_atoms / C,
        v.active.is_some()
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (opening, order) = pools::setup();
    let commands = [order.clone(), pools::release(&order)];
    let mut book = Book::open(opening.clone(), 1)?;
    show("opened", book.view());
    for (stage, cmd) in ["held", "released"].into_iter().zip(&commands) {
        show(stage, &book.apply(cmd.clone())?.after);
    }
    let restored = Book::replay(opening, 1, &commands, book.records())?;
    assert_eq!(restored.view(), book.view());
    println!("Replay matched. No approval, submission or live access.");
    Ok(())
}
