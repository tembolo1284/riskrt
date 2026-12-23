//! Independent risk review of an exact registered
//! Dirac DAY-limit paper order.

use pauli_core::{
    OrderKind, Side, TimeInForce,
};

use pauli_core::venue::{
    ExecutionEnvironment,
    ExecutionScope,
    VenueId,
};

use pauli_planck::{
    OrderRegistry,
    ReportJournal,
};

use planck_wire::{
    OrderType,
    Side as WireSide,
    TimeInForce as WireTimeInForce,
};

use riskrt_crypto::ledger::durable::paper::{
    MarketEvidence,
    PaperAdmission,
    PaperCoordinator,
};

use crate::{
    OrderCorrelation,
    ReportClock,
    admit_registered,
    risk_scope,
};

use super::{
    DayProposal,
    DiracError,
    DiracResult,
};

const NANOS_PER_SECOND: u64 =
    1_000_000_000;

const MAX_PAPER_TTL_SECONDS: u64 = 5;

/// The historical proposal validity is checked on
/// its replay timeline.
///
/// A separate, bounded paper authorization is then
/// established against local wall-clock time.
pub fn replay_deadline(
    proposal: &DayProposal,
    replay_now_ns: u64,
    wall_now_seconds: u64,
) -> DiracResult<u64> {
    if wall_now_seconds == 0 {
        return Err(
            DiracError::InvalidClock,
        );
    }

    if replay_now_ns < proposal.created_at_ns() {
        return Err(
            DiracError::ReplayNotYetValid,
        );
    }

    if replay_now_ns >= proposal.valid_until_ns() {
        return Err(
            DiracError::ReplayExpired,
        );
    }

    let remaining_ns =
        proposal.valid_until_ns()
            - replay_now_ns;

    // Round down, never extending the remaining
    // recorded proposal validity.
    let remaining_seconds =
        remaining_ns / NANOS_PER_SECOND;

    let ttl = remaining_seconds.min(
        MAX_PAPER_TTL_SECONDS,
    );

    if ttl == 0 {
        return Err(
            DiracError::ReplayLifetimeTooShort,
        );
    }

    wall_now_seconds
        .checked_add(ttl)
        .ok_or(
            DiracError::InvalidClock,
        )
}

pub struct ReplayReview<'a> {
    pub expected_scope: &'a ExecutionScope,

    pub wire_client_id: u64,

    pub expected_symbol_id: u16,

    pub replay_now_ns: u64,

    pub wall_now_seconds: u64,

    pub clock: ReportClock,

    /// Independently configured risk fee budget.
    pub max_fee_usd_atoms: u128,
}

fn validate_registered(
    proposal: &DayProposal,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    review: &ReplayReview<'_>,
) -> DiracResult<()> {
    let scope = review.expected_scope;

    if scope.venue() != VenueId::Planck
        || scope.environment()
            != ExecutionEnvironment::Paper
        || scope.account_id() != proposal.account_id()
        || reports.checkpoint().scope() != scope
    {
        return Err(
            DiracError::WrongScope,
        );
    }

    registry.ensure_healthy()?;

    reports.ensure_healthy()?;

    let binding = registry
        .get(review.wire_client_id)
        .ok_or(
            DiracError::IntentMismatch,
        )?;

    let order = binding.order();

    let spec = binding.spec();

    if binding.key().scope() != scope
        || order.client_order_id().as_str()
            != proposal.client_order_id()
        || order.instrument_id().as_str()
            != proposal.instrument_id()
        || spec.id().as_str()
            != proposal.instrument_id()
        || spec.destination_symbol() != "BTC-USD"
        || binding.spec_version().get()
            != proposal.spec_version()
    {
        return Err(
            DiracError::IntentMismatch,
        );
    }

    let quantity_increment =
        spec.quantity_increment();

    let price_increment =
        spec.price_increment();

    if quantity_increment.atoms() != 1
        || quantity_increment.scale() != 8
        || price_increment.atoms() != 1
        || price_increment.scale() != 2
        || spec.minimum_quantity().lots() != 1
    {
        return Err(
            DiracError::UnsupportedInstrument,
        );
    }

    let OrderKind::Limit { price } =
        order.kind()
    else {
        return Err(
            DiracError::UnsupportedInstruction,
        );
    };

    if order.side() != Side::Buy
        || order.time_in_force() != TimeInForce::Day
        || order.quantity().lots() != proposal.lots()
        || price.ticks() != proposal.limit_ticks()
    {
        return Err(
            DiracError::IntentMismatch,
        );
    }

    let wire = binding.wire();

    if wire.client_order_id != review.wire_client_id
        || wire.symbol_id != review.expected_symbol_id
        || wire.side != WireSide::Buy
        || wire.order_type != OrderType::Limit
        || wire.tif != WireTimeInForce::Day
        || u64::from(wire.qty) != proposal.lots()
        || u64::try_from(wire.price).ok()
            != Some(proposal.limit_ticks())
    {
        return Err(
            DiracError::IntentMismatch,
        );
    }

    Ok(())
}

/// This function performs admission only.
///
/// It cannot transmit, consume the issued approval,
/// or substitute Dirac's quote for independent
/// market evidence.
pub fn review_registered_day(
    paper: &mut PaperCoordinator,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    proposal: &DayProposal,
    market: MarketEvidence,
    review: ReplayReview<'_>,
) -> DiracResult<PaperAdmission> {
    validate_registered(
        proposal,
        registry,
        reports,
        &review,
    )?;

    let scope = risk_scope(
        review.expected_scope,
    )?;

    if paper.status()?.ledger.scope != scope {
        return Err(
            DiracError::WrongScope,
        );
    }

    let approval_id = proposal.approval_id();

    // Historical admissions cannot be used to
    // generate additional economic exposure.
    if paper.approval(&approval_id)?.is_some() {
        return Err(
            DiracError::DuplicateProposal,
        );
    }

    let deadline = replay_deadline(
        proposal,
        review.replay_now_ns,
        review.wall_now_seconds,
    )?;

    let correlation = OrderCorrelation {
        approval_id,

        proposal_id:
            proposal.proposal_id().to_owned(),

        leg_id: "spot-leg".to_owned(),

        requested_expires_at: deadline,

        max_fee_usd_atoms:
            review.max_fee_usd_atoms,

        clock: review.clock,
    };

    Ok(admit_registered(
        paper,
        registry,
        reports,
        review.wire_client_id,
        correlation,
        market,
        review.wall_now_seconds,
    )?)
}
