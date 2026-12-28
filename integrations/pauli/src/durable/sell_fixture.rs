//! Explicit fixture-only BTC-USD sell admission.
//! No payload, RiskApproval, prepared order or live authorization escapes.
//! Does not change standalone buy or multi-leg reservation behavior.

use pauli_core::{ClientOrderId, OrderKind, Side as PauliSide, TimeInForce};
use pauli_intent::intent::OrderIntent;
use riskrt_crypto::approval::{ApprovalRequest, ApprovalState};
use riskrt_crypto::event::RiskEvent;
use riskrt_crypto::registry::RegistryError;
use riskrt_crypto::{Asset, Policy, Side, Snapshot, SpotOrder, Units};

use super::{DurableError, DurableReservation, DurableReviewer};
use crate::{ReviewContext, validate_review_context};

/// Reserved synthetic scope, distinct from both buy fixtures.
pub const SELL_FIXTURE_PORTFOLIO: &str = "44444444-4444-4444-4444-444444444444";

/// Normalize only BTC-USD SELL post-only GTC or non-post-only IOC in this fixture.
pub fn normalize_sell_fixture(intent: &OrderIntent) -> Result<SpotOrder, DurableError> {
    if intent.identity().portfolio_id() != SELL_FIXTURE_PORTFOLIO {
        return Err(DurableError::WrongJournalPortfolio);
    }
    let order = intent.order();
    let spec = intent.instrument();
    if intent.destination() != "coinbase-spot"
        || spec.destination_symbol() != "BTC-USD"
        || spec.id().as_str() != "CRYPTO:SPOT:BTC:USD"
        || order.side() != PauliSide::Sell
        || !matches!(
            (order.time_in_force(), intent.post_only()),
            (TimeInForce::GoodTillCancelled, true) | (TimeInForce::ImmediateOrCancel, false)
        )
    {
        return Err(DurableError::IntentMismatch);
    }
    let OrderKind::Limit { price } = order.kind() else {
        return Err(DurableError::IntentMismatch);
    };
    let q = spec.quantity_increment();
    let p = spec.price_increment();
    // Pin the BTC fixture grid; never reinterpret quantities using a new scale.
    if (q.atoms(), q.scale(), p.atoms(), p.scale()) != (1, 8, 1, 2) {
        return Err(DurableError::IntentMismatch);
    }
    Ok(SpotOrder {
        portfolio_id: SELL_FIXTURE_PORTFOLIO.into(),
        asset: Asset::Btc,
        side: Side::Sell,
        units: Units {
            quantity_atoms: q.atoms(),
            quantity_scale: q.scale(),
            price_atoms: p.atoms(),
            price_scale: p.scale(),
        },
        lots: order.quantity().lots(),
        limit_ticks: price.ticks(),
    })
}

impl DurableReviewer {
    fn check_sell_fixture_scope(
        &self,
        policy: &Policy,
        snapshot: &Snapshot,
    ) -> Result<(), DurableError> {
        self.ensure_healthy()?;
        if self.registry().portfolio_id() != SELL_FIXTURE_PORTFOLIO
            || policy.portfolio_id != SELL_FIXTURE_PORTFOLIO
            || snapshot.portfolio_id != SELL_FIXTURE_PORTFOLIO
        {
            return Err(DurableError::WrongJournalPortfolio);
        }
        Ok(())
    }

    /// Journal a riskrt-assessed reservation; no prepared execution object.
    pub fn reserve_sell_fixture(
        &mut self,
        policy: &Policy,
        snapshot: &Snapshot,
        context: ReviewContext<'_>,
        intent: &OrderIntent,
        approval_id: ClientOrderId,
        now: u64,
    ) -> Result<DurableReservation, DurableError> {
        self.check_sell_fixture_scope(policy, snapshot)?;
        let order = normalize_sell_fixture(intent)?;
        let requested_expires_at = validate_review_context(context, intent, now)?;
        let request = ApprovalRequest {
            approval_id: approval_id.as_str().to_owned(),
            client_order_id: intent.order().client_order_id().as_str().to_owned(),
            proposal_id: intent.identity().proposal_id().as_str().to_owned(),
            leg_id: intent.identity().leg_id().as_str().to_owned(),
            fingerprint: intent.fingerprint().to_string(),
            requested_expires_at,
        };
        let sequence = self.durable.commit(RiskEvent::Reserved {
            policy: policy.clone(),
            snapshot: snapshot.clone(),
            request,
            order,
            now,
        })?;
        let record = self
            .registry()
            .get(approval_id.as_str())
            .cloned()
            .ok_or(DurableError::MissingCommittedRecord)?;
        Ok(DurableReservation { sequence, record })
    }

    /// Journal single-use consumption. The caller must independently check
    /// current market evidence. Riskrt checks the original risk evidence again.
    /// The hold remains active. No payload or execution token is constructed.
    pub fn consume_sell_fixture(
        &mut self,
        approval_id: &ClientOrderId,
        intent: &OrderIntent,
        policy: &Policy,
        snapshot: &Snapshot,
        now: u64,
    ) -> Result<u64, DurableError> {
        self.check_sell_fixture_scope(policy, snapshot)?;
        let normalized = normalize_sell_fixture(intent)?;
        let record = self
            .registry()
            .get(approval_id.as_str())
            .ok_or(RegistryError::UnknownApproval)?;
        if record.state() != ApprovalState::Reserved {
            return Err(RegistryError::InvalidTransition.into());
        }
        let fingerprint = intent.fingerprint().to_string();
        if record.fingerprint() != fingerprint {
            return Err(RegistryError::FingerprintMismatch.into());
        }
        if record.is_expired(now) {
            return Err(RegistryError::ApprovalExpired.into());
        }
        if record.order() != &normalized
            || record.client_order_id() != intent.order().client_order_id().as_str()
            || record.request().proposal_id != intent.identity().proposal_id().as_str()
            || record.request().leg_id != intent.identity().leg_id().as_str()
        {
            return Err(DurableError::IntentMismatch);
        }
        Ok(self.durable.commit(RiskEvent::Consumed {
            approval_id: approval_id.as_str().to_owned(),
            fingerprint,
            policy: policy.clone(),
            snapshot: snapshot.clone(),
            now,
        })?)
    }
}
