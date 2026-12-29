#[path = "../tests/support/funding.rs"]
mod support;
use riskrt_crypto::funding::{reconcile, recover};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (c, p, m) = support::sample();
    let r = match std::env::args_os().nth(1) {
        None => reconcile(&c, 259200, &p, &m)?,
        Some(path) => recover(&c, 259200, &p, &m, &std::fs::read_to_string(path)?)?,
    };
    print!("{}", r.checkpoint());
    Ok(())
}
