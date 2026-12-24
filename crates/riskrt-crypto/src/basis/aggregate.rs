use std::collections::BTreeMap;

use crate::{
    marked_exposure,
    marked_linear_exposure,
};

use super::arithmetic::{
    add,
    delta_cents,
    normalize,
    signed_add,
    total_base,
};

use super::validate::validate;

use super::{
    AssetBasisRisk,
    BasisError as Error,
    BasisResult,
    BasisSnapshot,
    BasisSummary,
    BasisUniverse,
};

pub fn summarize_basis(
    universe: &BasisUniverse,
    snapshot: &BasisSnapshot,
    now: u64,
) -> BasisResult<BasisSummary> {
    let mut valid_until =
        validate(universe, snapshot, now)?;

    let mut assets = BTreeMap::new();

    let mut linear = BTreeMap::new();

    // --------------------------------------------------
    // 1. Establish spot exposure.
    // --------------------------------------------------

    for (&asset, state) in &snapshot.spot {
        let spot = marked_exposure(asset, state)?;

        let atoms = total_base(
            state.position_lots,
            state.units,
        )?;

        assets.insert(
            asset,

            AssetBasisRisk {
                asset,

                spot_base_atoms: atoms,

                linear_base_atoms: 0,

                net_base_atoms: atoms,

                spot_gross_cents: spot.marked_position_cents,

                linear_gross_cents: 0,

                gross_cents: spot.marked_position_cents,

                net_spot_delta_cents: 0,
            },
        );
    }

    // --------------------------------------------------
    // 2. Aggregate signed linear futures exposure.
    // --------------------------------------------------

    for (id, spec) in &universe.linear {
        let holding = &snapshot.linear[id];

        let exposure = marked_linear_exposure(
            spec,

            &holding.position,

            &holding.mark,

            now,

            universe.max_age_seconds,
        )?;

        valid_until =
            valid_until.min(exposure.valid_until);

        let row = assets
            .get_mut(&spec.asset)
            .ok_or(Error::InvalidUniverse)?;

        let atoms = normalize(
            exposure.signed_base_atoms,

            exposure.base_scale,
        )?;

        row.linear_base_atoms =
            signed_add(row.linear_base_atoms, atoms)?;

        row.linear_gross_cents = add(
            row.linear_gross_cents,

            exposure.gross_notional_cents,
        )?;

        linear.insert(id.clone(), exposure);
    }

    // --------------------------------------------------
    // 3. Calculate net directional and gross exposure.
    // --------------------------------------------------

    let mut gross = 0;

    let mut abs_net = 0;

    for (asset, row) in &mut assets {
        row.net_base_atoms = signed_add(
            row.spot_base_atoms,

            row.linear_base_atoms,
        )?;

        row.gross_cents = add(
            row.spot_gross_cents,

            row.linear_gross_cents,
        )?;

        let spot = &snapshot.spot[asset];

        row.net_spot_delta_cents = delta_cents(
            row.net_base_atoms,

            spot.mark_ticks,

            spot.units,
        )?;

        gross = add(
            gross,

            row.gross_cents,
        )?;

        abs_net = add(
            abs_net,

            row.net_spot_delta_cents.unsigned_abs(),
        )?;
    }

    // --------------------------------------------------
    // 4. Return deterministic portfolio risk evidence.
    // --------------------------------------------------

    Ok(BasisSummary {
        portfolio_id: snapshot.portfolio_id.clone(),

        universe_version: universe.version,

        snapshot_version: snapshot.version,

        assessed_at: now,

        valid_until,

        assets,

        linear,

        gross_cents: gross,

        absolute_net_spot_delta_cents: abs_net,
    })
}
