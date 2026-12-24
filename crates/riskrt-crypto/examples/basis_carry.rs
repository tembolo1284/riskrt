#[path = "../tests/support/carry.rs"]
mod support;

use riskrt_crypto::basis::carry::CarryBreach;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let f = support::fixture(-1_000);

    let report = f.review()?;

    assert!(report.all_within_limits);

    println!(
        "Synthetic perpetual basis funding \
         and collateral (USD cents)"
    );

    println!(
        "{:12} {:>10} {:>10} {:>12} {:>12}",
        "Phase", "Funding", "Financing", "Net carry", "Worst init",
    );

    for row in &report.phases {
        let worst = row
            .collateral
            .iter()
            .map(|c| c.initial_required_cents)
            .max()
            .unwrap_or(0);

        let phase = format!("{:?}", row.phase);

        println!(
            "{:12} {:>10} {:>10} {:>12} {:>12}",
            phase,
            row.carry.funding_debit_cents,
            row.carry.financing_debit_cents,
            row.carry.net_carry_cents,
            worst,
        );
    }

    let both = &report.phases[3];

    let up = &both.collateral[1];

    println!("Stress variation loss: {}", up.variation_loss_cents,);

    println!("Stressed initial margin: {}", up.initial_margin_cents,);

    println!("Stressed funding reserve: {}", up.funding_reserve_cents,);

    println!("Collateral buffer: {}", up.buffer_cents,);

    println!(
        "Total stressed initial requirement: {}",
        up.initial_required_cents,
    );

    // --------------------------------------------------
    // Demonstrate stressed collateral rejection.
    // --------------------------------------------------

    let mut tight = support::fixture(-1_000);

    tight.base.snapshot.collateral_cents = 19_800;

    let refused = tight.review()?;

    assert!(!refused.all_within_limits);

    assert!(
        refused.phases[3]
            .breaches
            .contains(&CarryBreach::InitialShortfall)
    );

    println!(
        "Stressed collateral shortfall: {}",
        refused.phases[3].collateral[1].initial_shortfall_cents,
    );

    println!(
        "Diagnostic only; no funding booked, \
         collateral reserved or order authorized."
    );

    Ok(())
}
