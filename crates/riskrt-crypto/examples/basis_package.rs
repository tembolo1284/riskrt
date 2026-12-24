#[path = "../tests/support/basis.rs"]
mod support;

use riskrt_crypto::basis::{
    BasisError,
    Breach,
    evaluate_package,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut f = support::fixture();

    let report = evaluate_package(
        &f.universe,

        &f.snapshot,

        &f.change,

        &f.scenarios,

        &f.rates,

        &f.limits,

        f.now,
    )?;

    println!("Synthetic BTC spot/dated-future package");

    println!(
        "All monetary values in USD cents; \
         base atoms use scale 18."
    );

    println!(
        "{:12} {:>12} {:>12} {:>12} {:>12}",

        "Phase",

        "Gross",

        "Abs delta",

        "Worst loss",

        "Init margin",
    );

    for row in &report.phases {
        println!(
            "{:12} {:>12} {:>12} {:>12} {:>12}",

            format!("{:?}", row.phase),

            row.summary.gross_cents,

            row.summary.absolute_net_spot_delta_cents,

            row.worst_loss_cents,

            row.margin.initial_cents,
        );

        for scenario in &row.stress {
            println!(
                "  {}: P&L = {}",

                scenario.name,

                scenario.total_pnl_cents,
            );
        }
    }

    if !report.all_within_limits {
        return Err(
            BasisError::InvalidPackage.into(),
        );
    }

    // --------------------------------------------------
    // Tighten the directional exposure limit.
    //
    // The completed hedge should still satisfy it,
    // but both single-leg endpoints must breach it.
    // --------------------------------------------------

    f.limits.max_abs_net_delta_cents = 89_999;

    let tight = evaluate_package(
        &f.universe,

        &f.snapshot,

        &f.change,

        &f.scenarios,

        &f.rates,

        &f.limits,

        f.now,
    )?;

    assert!(!tight.all_within_limits);

    assert!(
        tight.phases[1]
            .breaches
            .contains(&Breach::NetDelta)
    );

    assert!(
        tight.phases[2]
            .breaches
            .contains(&Breach::NetDelta)
    );

    assert!(
        tight.phases[3]
            .breaches
            .is_empty()
    );

    println!(
        "Completed hedge: within illustrative limits."
    );

    println!(
        "Unhedged endpoints: rejected by tighter \
         illustrative delta cap."
    );

    println!(
        "Diagnostic only: no approval, reservation \
         or order issued."
    );

    Ok(())
}
