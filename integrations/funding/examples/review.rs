#[cfg(unix)]
#[path = "../tests/support/mod.rs"]
mod support;
#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use ed25519_dalek::{Signer, SigningKey};
    use riskrt_crypto::funding::durable::Failure;
    use riskrt_funding::{Delivery, Error, Registry, Signed};
    use support::{NOW, packets, trust};
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [action, root] = args.as_slice() else {
        return Err("expected stop|recover|fault DIRECTORY".into());
    };
    let root = std::path::Path::new(root);
    let (a, b) = (root.join("primary"), root.join("copy"));
    let pair = packets();
    let text = support::P2.replace("settled", "correction");
    let bytes = text.as_bytes();
    let signature = SigningKey::from_bytes(&[11; 32]).sign(bytes).to_bytes();
    let d = Delivery {
        funding: Signed { bytes, signature },
        ..pair[1]
    };
    let open = || Registry::recover(&a, &b, trust(), 3, NOW, &pair[..1]);
    let mut r = match action.as_str() {
        "recover" => {
            assert!(matches!(open(), Err(Error::ManualReview)));
            Registry::recover_suspended(&a, &b, trust(), 3, NOW, &pair[..1], d)?
        }
        "fault" => {
            let mut r = open()?;
            assert!(matches!(
                r.ingest(d, NOW),
                Err(Error::Registry(Failure::Storage(_)))
            ));
            assert!(matches!(r.view(), Err(Error::Registry(Failure::Poisoned))));
            assert!(matches!(
                r.ingest(pair[1], NOW),
                Err(Error::Registry(Failure::Poisoned))
            ));
            drop(r);
            assert!(open().is_err());
            assert!(Registry::recover_suspended(&a, &b, trust(), 3, NOW, &pair[..1], d).is_err());
            println!("PASS partial review write poisoned handle and refused restart");
            return Ok(());
        }
        "stop" => {
            let mut r = open()?;
            assert!(matches!(r.ingest(d, NOW), Err(Error::ManualReview)));
            r
        }
        _ => return Err("unknown action".into()),
    };
    assert!(r.suspended()?);
    assert!(matches!(r.ingest(pair[1], NOW), Err(Error::ManualReview)));
    let t = r.view()?;
    assert_eq!((t.count, t.net), (3, -3750000000000001));
    println!("PASS signed {action} suspended=true added=0 {t:?}");
    Ok(())
}
#[cfg(not(unix))]
fn main() {
    eprintln!("Unix required")
}
