#[cfg(unix)]
#[path = "../tests/support/mod.rs"]
mod support;
#[cfg(unix)]
#[path = "../tests/support/verdict.rs"]
mod verdict;
#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use riskrt_crypto::funding::durable::Failure;
    use riskrt_funding::{Case, Error, Registry};
    use support::{NOW, P2, packets};
    use verdict::{evidence, policy, verdict};
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [action, dir] = args.as_slice() else {
        return Err("expected stop|close|retry|fault DIRECTORY".into());
    };
    let root = std::path::Path::new(dir);
    let (a, b) = (root.join("primary"), root.join("copy"));
    let p = packets();
    let text = P2.replace("settled", "correction");
    let e = evidence(&p[..1], &text);
    let sig = verdict();
    let open = |pin| Case::open(&a, &b, policy(), NOW, e, pin);
    match action.as_str() {
        "stop" => {
            let mut r = Registry::create(&a, &b, policy())?;
            assert_eq!(r.ingest(p[0], NOW)?, 3);
            assert!(matches!(r.ingest(e.dispute, NOW), Err(Error::ManualReview)));
            assert!(r.suspended()?);
            println!("PASS disputed history frozen");
        }
        "close" | "retry" => {
            let retry = action == "retry";
            let mut c = open(retry.then_some(sig))?;
            let added = c.uphold(sig)?;
            assert_ne!(added, retry);
            let (decision, t) = c.status()?;
            assert_eq!(
                (decision, t.count, t.net),
                (Some(sig), 3, -3750000000000001)
            );
            println!("PASS {action} recorded={added} frozen=true {t:?}");
        }
        "fault" => {
            let mut c = open(None)?;
            assert!(matches!(
                c.uphold(sig),
                Err(Error::Registry(Failure::Storage(_)))
            ));
            assert!(matches!(
                c.status(),
                Err(Error::Registry(Failure::Poisoned))
            ));
            drop(c);
            assert!(open(None).is_err() && open(Some(sig)).is_err());
            println!("PASS partial decision refused both replay modes");
        }
        _ => return Err("unknown action".into()),
    }
    Ok(())
}
#[cfg(not(unix))]
fn main() {
    eprintln!("Unix required")
}
