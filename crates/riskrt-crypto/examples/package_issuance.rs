#[cfg(unix)]
#[path = "../tests/support/pools.rs"]
mod common;
#[cfg(unix)]
#[path = "../tests/support/packages.rs"]
mod support;

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use riskrt_crypto::collateral::durable::{Checkpoint, packages::Status};
    use std::{fs, path::PathBuf};
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("supply a fresh demo path")?,
    );
    fs::create_dir(&root)?;
    let p = root.join("book");
    let (cfg, r, t, proof) = support::fixture(Checkpoint::new(root.join("retention"), 73)?);
    let first = cfg.create(&p)?.issue(&r, t)?;
    let a = &first.approval;
    let end = a.expires_at();
    let mut writer = cfg.recover(&p, 1)?;
    assert_eq!(writer.issue(&r, t + 1)?, first);
    assert_eq!(writer.issue(&r, end)?.status, Status::ExpiredHeld);
    assert!(writer.snapshot(end)?.balances.active.is_some());
    writer.release_unsent(a, &proof, end)?;
    drop(writer);
    let view = cfg.inspect(&p, 2, end)?;
    assert_eq!(view.latest.unwrap().status, Status::Released);
    assert!(view.balances.active.is_none());
    assert_eq!(cfg.retained_sequence()?, 2);
    println!(
        "paper approval={:?} expires={end} replay=identical expiry=held release=unsent orders=0",
        a.id()
    );
    Ok(())
}

#[cfg(not(unix))]
fn main() {
    panic!("requires Unix file locking")
}
