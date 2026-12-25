#[cfg(unix)]
#[path = "../tests/support/pools.rs"]
mod pools;

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use riskrt_crypto::collateral::durable::{Checkpoint, Error};
    use std::{fs, path::PathBuf};
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("supply a fresh demo path")?,
    );
    fs::create_dir(&root)?;
    let primary = root.join("book");
    let backup = root.join("stale-copy");
    let cp = Checkpoint::new(root.join("retention"), 73)?;
    let (o, event) = pools::setup();
    let receipt = cp.create(&primary, o.clone(), 1)?.apply(event.clone())?;
    assert_eq!(cp.retained_sequence(&o, 1)?, 1);
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(&backup)?;
    for name in ["commands.bin", "receipts.bin"] {
        fs::copy(primary.join(name), backup.join(name))?;
    }
    let mut w = cp.recover(&primary, o.clone(), 1, 1)?;
    assert_eq!(w.apply(event.clone())?, receipt);
    let close = w.apply(pools::release(&event))?;
    drop(w);
    assert_eq!(cp.retained_sequence(&o, 1)?, 2);
    assert!(matches!(
        cp.inspect(backup, o.clone(), 1, 0),
        Err(Error::Rollback)
    ));
    assert_eq!(cp.inspect(primary, o, 1, 2)?, close.after);
    println!("checkpoint=2 duplicate=matched stale_pair=refused verified_release=unsent");
    Ok(())
}

#[cfg(not(unix))]
fn main() {
    panic!("requires Unix file locking");
}
