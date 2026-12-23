//! Shared Dirac -> riskrt -> Pauli -> Planck laboratory.

#[path = "../fixtures/dirac_shared.rs"]
mod fixture;

#[path = "risk_lab/input.rs"]
mod input;

#[path = "risk_lab/store.rs"]
mod store;

#[path = "risk_lab/evidence.rs"]
mod evidence;

#[path = "dirac_lab/model.rs"]
mod model;

#[path = "dirac_lab/next_order.rs"]
mod next_order;

#[path = "dirac_lab/receipt.rs"]
mod receipt;

#[path = "dirac_lab/scenario.rs"]
mod scenario;

use std::io::{self, Read};
use std::path::Path;

use input::{LabInput, Mode};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> =
        std::env::args()
            .skip(1)
            .collect();

    // Explicit fixture production, separate from
    // the risk approval and execution paths.
    if let [command, directory] =
        args.as_slice()
        && command == "fixture"
    {
        fixture::write_artifacts(
            Path::new(directory),
        )?;

        println!(
            "Dirac sequence 2 and 7 artifacts generated."
        );

        println!(
            "No risk approval or order transmitted."
        );

        return Ok(());
    }

    let mut tokens = String::new();

    io::stdin()
        .take(129)
        .read_to_string(&mut tokens)?;

    let input = LabInput::parse(
        args,
        &tokens,
    )?;

    println!(
        "Dirac / riskrt / Pauli / Planck integration"
    );

    match input.mode {
        Mode::Execute => {
            scenario::execute(&input)?;
        }

        Mode::Recover => {
            scenario::recover(&input)?;
        }
    }

    println!(
        "Paper-only experiment complete."
    );

    println!(
        "No Coinbase order was transmitted."
    );

    Ok(())
}
