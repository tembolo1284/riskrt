//! Register a subsequent independent Dirac proposal.
//!
//! Registration is not risk approval or transmission.

use std::num::NonZeroU64;

use pauli_core::venue::ScopedClientOrderId;

use pauli_core::{
    ClientOrderId,
    NewOrder,
    OrderKind,
    PriceTicks,
    Quantity,
    Side,
    TimeInForce,
};

use pauli_planck::{
    PlanckAdapter,
    SymbolBinding,
};

use pauli_submit::venue::{
    VenueClientOrderId,
    VenueOrder,
    VenueProduct,
};

use riskrt_planck::dirac::DayProposal;

use super::model::{
    LabResult,
    SYMBOL_ID,
    instrument,
};

use super::store::ClientStore;

pub fn register_next(
    store: &mut ClientStore,
    proposal: &DayProposal,
) -> LabResult<u64> {
    let scope =
        store.ids.scope().clone();

    let spec = instrument()?;

    let version = NonZeroU64::new(
        proposal.spec_version(),
    )
    .ok_or_else(|| {
        std::io::Error::other(
            "invalid instrument version",
        )
    })?;

    let adapter = PlanckAdapter::new(
        scope.clone(),

        vec![
            SymbolBinding::new(
                SYMBOL_ID,
                spec.clone(),
                version,
            ),
        ],
    )?;

    let internal_id =
        ClientOrderId::new(
            proposal.client_order_id(),
        )?;

    let key = ScopedClientOrderId::new(
        scope.clone(),
        internal_id.clone(),
    );

    let wire_id =
        store.ids.allocate(&key)?;

    let order = NewOrder::new(
        internal_id,

        spec.id().clone(),

        Side::Buy,

        Quantity::new(
            proposal.lots(),
        )?,

        OrderKind::Limit {
            price: PriceTicks::new(
                proposal.limit_ticks(),
            )?,
        },

        TimeInForce::Day,
    );

    let request = VenueOrder::new(
        scope,

        order,

        spec,

        version,

        VenueProduct::PlanckSymbol(
            SYMBOL_ID,
        ),

        VenueClientOrderId::Planck(
            wire_id,
        ),

        false,
    )?;

    let registered =
        store.registry.register(
            &store.ids,
            &store.reports,
            &adapter,
            &request,
        )?;

    Ok(registered)
}
