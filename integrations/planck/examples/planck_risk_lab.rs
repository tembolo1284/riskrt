//! Actual Planck paper matching with riskrt-authorized
//! execution on both sides of a fictional trade.

#[path = "risk_lab/input.rs"]
mod input;

#[path = "risk_lab/model.rs"]
mod model;

#[path = "risk_lab/store.rs"]
mod store;

#[path = "risk_lab/evidence.rs"]
mod evidence;

#[path = "risk_lab/receipt.rs"]
mod receipt;

#[path = "risk_lab/scenario.rs"]
mod scenario;

use std::io::{self, Read};

use input::{LabInput, Mode};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut tokens = String::new();

    io::stdin().take(129).read_to_string(&mut tokens)?;

    let input = LabInput::parse(std::env::args().skip(1), &tokens)?;

    println!("riskrt / Pauli / Planck paper laboratory");
    println!("=======================================");
    println!("Mode: {:?}", input.mode);
    println!("Endpoint: {}", input.endpoint);

    match input.mode {
        Mode::Execute => scenario::execute(&input)?,

        Mode::Recover => scenario::recover(&input)?,
    }

    println!("No Coinbase order was transmitted.");

    Ok(())
}
