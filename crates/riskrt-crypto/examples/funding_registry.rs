#[cfg(unix)]
#[path = "../tests/support/funding.rs"]
mod support;

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use riskrt_crypto::funding::{
        Movement, Payment,
        durable::{Series, Store},
    };
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [action, root] = args.as_slice() else {
        return Err("expected create|extend|retry DIRECTORY".into());
    };
    let root = std::path::Path::new(root);
    let (a, b) = (root.join("primary"), root.join("copy"));
    let (c, p, m) = support::sample();
    let series = Series {
        history: 1105,
        first: c.clone(),
    };
    if action == "create" {
        let mut s = Store::create(&a, &b, series)?;
        assert_eq!(s.ingest(&c, 259200, &p, &m)?, 3);
        println!("PASS initial {:?}", s.view()?);
        return Ok(());
    }
    let n = match action.as_str() {
        "extend" => 3,
        "retry" => 4,
        _ => return Err("unknown mode".into()),
    };
    let mut s = Store::recover(&a, &b, series, n, 288000)?;
    assert_eq!(s.ingest(&c, 288000, &p, &m)?, 0);
    let (mut c, mut p, mut m) = (c, p, m);
    c.window.after = 201600;
    c.window.through = 288000;
    p.window = c.window.clone();
    m.window = c.window.clone();
    p.rows.remove(0);
    m.rows.remove(1);
    p.rows.push(Payment {
        id: "f4".into(),
        start: 259200,
        end: 288000,
        usd_atoms: 3750000000000002,
    });
    m.rows.push(Movement {
        id: "m4".into(),
        payment: Payment {
            id: "f4".into(),
            start: 259200,
            end: 288000,
            usd_atoms: 3750000000000002,
        },
    });
    p.debit = 0;
    m.debit = 0;
    p.credit = 12500000000000002;
    m.credit = 12500000000000002;
    let added = s.ingest(&c, 288000, &p, &m)?;
    assert_eq!(added, 4 - n);
    let t = s.view()?;
    assert_eq!(
        (t.count, t.through, t.debit, t.credit, t.net),
        (4, 288000, 12500000000000001, 12500000000000002, 1)
    );
    println!("PASS {action} added={added} {t:?}");
    Ok(())
}
#[cfg(not(unix))]
fn main() {
    eprintln!("Requires Unix storage")
}
