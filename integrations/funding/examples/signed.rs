#[cfg(unix)]
#[path = "../tests/support/mod.rs"]
mod support;
#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use riskrt_funding::Registry;
    use support::{NOW, packets, trust};
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [action, root] = args.as_slice() else {
        return Err("expected create|extend|retry DIRECTORY".into());
    };
    let root = std::path::Path::new(root);
    let (a, b) = (root.join("primary"), root.join("copy"));
    let pair = packets();
    let (mut r, i, expected) = match action.as_str() {
        "create" => (Registry::create(&a, &b, trust())?, 0, 3),
        "extend" => (
            Registry::recover(&a, &b, trust(), 3, NOW, &pair[..1])?,
            1,
            1,
        ),
        "retry" => (Registry::recover(&a, &b, trust(), 4, NOW, &pair)?, 1, 0),
        _ => return Err("unknown action".into()),
    };
    let added = r.ingest(pair[i], NOW)?;
    assert_eq!(added, expected);
    let t = r.view()?;
    assert_eq!(
        (t.count, t.net),
        if i == 0 {
            (3, -3750000000000001)
        } else {
            (4, 1)
        }
    );
    println!("PASS signed {action} added={added} {t:?}");
    Ok(())
}
#[cfg(not(unix))]
fn main() {
    eprintln!("Unix required")
}
