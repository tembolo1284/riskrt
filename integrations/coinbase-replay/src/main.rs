use std::path::Path;

use riskrt_coinbase_replay::{Binding, Error, Registry, Result, read_receipt};

fn usage() -> Error {
    Error::Invalid(
        "usage: riskrt-coinbase-replay init|inspect|anchor JOURNAL ACCOUNT MODE PORTFOLIO\n\
         or: riskrt-coinbase-replay ingest JOURNAL ACCOUNT MODE PORTFOLIO RECEIPT\n\
         or: riskrt-coinbase-replay preview JOURNAL ACCOUNT MODE PORTFOLIO ANCHOR FEE_SHA256 FILE",
    )
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let [command, path, account, mode, portfolio, rest @ ..] = args.as_slice() else {
        return Err(usage());
    };

    let binding = Binding::new(account, mode.parse()?, portfolio)?;

    let path = Path::new(path);

    let output = match (command.as_str(), rest) {
        ("init", []) => serde_json::to_string(&Registry::create(path, binding)?.summary()?)?,

        ("inspect", []) => serde_json::to_string(&Registry::open(path, binding)?.summary()?)?,

        ("ingest", [receipt]) => {
            let data = read_receipt(Path::new(receipt))?;

            let mut registry = Registry::open(path, binding)?;

            serde_json::to_string(&registry.ingest(&data)?)?
        }

        ("anchor", []) => Registry::open(path, binding)?.anchor()?,

        ("preview", [pin, sha, file]) => {
            serde_json::to_string(&riskrt_coinbase_replay::accounting::preview(
                path,
                binding,
                pin,
                sha,
                &read_receipt(Path::new(file))?,
            )?)?
        }

        _ => return Err(usage()),
    };

    println!("{output}");

    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Intake refused: {error}");
        std::process::exit(1);
    }
}
