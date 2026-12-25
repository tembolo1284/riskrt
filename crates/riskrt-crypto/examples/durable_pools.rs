#[cfg(unix)]
#[path = "../tests/support/pools.rs"]
mod pools;

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use riskrt_crypto::USD_ATOMS_PER_CENT as C;
    use riskrt_crypto::collateral::{
        Action, Error as Risk,
        durable::{Error, Store, inspect},
    };
    let dir = std::env::args_os()
        .nth(1)
        .ok_or("supply a new journal directory")?;
    let (opening, event) = pools::setup();
    let first = Store::create(&dir, opening.clone(), 1)?.apply(event.clone())?;
    let v = inspect(&dir, opening.clone(), 1, 1)?;
    assert_eq!(v, first.after);
    println!(
        "recovered seq={} free_cash_cents={} free_collateral_cents={}",
        v.sequence,
        v.cash_free_atoms / C,
        v.collateral_free_atoms / C
    );
    let mut w = Store::recover(&dir, opening.clone(), 1, 1)?;
    assert_eq!(w.apply(event.clone())?, first);
    let mut freeze = pools::release(&event);
    freeze.action = Action::Freeze;
    w.apply(freeze)?;
    drop(w);
    let mut w = Store::recover(&dir, opening, 1, 2)?;
    let mut release = pools::release(&event);
    release.sequence = 3;
    assert!(matches!(w.apply(release), Err(Error::Book(Risk::Frozen))));
    println!(
        "frozen seq={} duplicate matched and release refused",
        w.view()?.sequence
    );
    Ok(())
}

#[cfg(not(unix))]
fn main() {
    panic!("requires Unix file locking");
}
