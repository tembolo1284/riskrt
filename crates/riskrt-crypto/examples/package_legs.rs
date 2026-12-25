#[cfg(unix)]
#[path = "../tests/support/pools.rs"]
mod common;
#[cfg(unix)]
#[path = "../tests/support/packages.rs"]
mod seed;

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use riskrt_crypto::collateral::{
        Error as Risk,
        durable::{Checkpoint, Error, packages::Role},
    };
    use std::{fs, path::PathBuf};
    let root = PathBuf::from(std::env::args_os().nth(1).ok_or("supply a fresh path")?);
    fs::create_dir(&root)?;
    let p = root.join("book");
    let (c, r, t, proof) = seed::fixture(Checkpoint::new(root.join("retention"), 73)?);
    let mut w = c.create(&p)?;
    let a = w.issue(&r, t)?.approval;
    let spot = a.instruction(Role::Spot);
    let hedge = a.instruction(Role::Linear);
    w.consume(&a, &spot, "spot-1", t + 1)?;
    drop(w);
    let mut w = c.recover(&p, 2)?;
    let progress = w.progress(t + 2)?;
    let used = progress.pending().ok_or("expected unresolved spot")?;
    assert!(matches!(
        w.consume(&a, &spot, "spot-1", t + 2),
        Err(Error::Book(Risk::Duplicate))
    ));
    assert!(matches!(
        w.consume(&a, &hedge, "hedge-1", t + 2),
        Err(Error::Book(Risk::Active))
    ));
    assert!(matches!(
        w.release_unsent(&a, &proof, t + 2),
        Err(Error::Book(Risk::Active))
    ));
    // Synthetic acceptance evidence only. The example never contacts a venue.
    w.record_paper_acceptance(used, "simulated-spot", t + 2)?;
    let second = w.consume(&a, &hedge, "hedge-1", t + 3)?;
    w.record_paper_acceptance(&second, "simulated-hedge", t + 4)?;
    let done = w.progress(t + 4)?;
    drop(w);
    assert_eq!(c.retained_sequence()?, 5);
    assert_eq!(c.inspect_progress(&p, 5, t + 4)?, done);
    assert_eq!(c.inspect(&p, 5, t + 4)?.balances, a.reservation().after);
    println!(
        "paper legs=2 sequence=5 duplicate=refused unresolved=blocked holds=unchanged orders=0"
    );
    Ok(())
}
#[cfg(not(unix))]
fn main() {
    panic!("requires Unix file locking")
}
