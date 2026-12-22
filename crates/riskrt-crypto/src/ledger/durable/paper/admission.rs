//! Coordinated risk assessment, reservation, and
//! single-use paper approval consumption.

use crate::{SpotOrder, assess_spot};

use crate::approval::MAX_APPROVAL_LIFETIME_SECONDS;

use super::super::super::USD_ATOMS_PER_CENT;
use super::super::HaltReason;

use super::market::build_snapshot;
use super::state::PaperState;

use super::{
    AdmissionCommand, PaperAdmission, PaperApproval, PaperError, PaperExecutionPermit, PaperIntent,
};

fn valid_identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.bytes().all(|byte| byte.is_ascii_graphic())
}

impl PaperState {
    pub(super) fn admit(
        &mut self,
        command: AdmissionCommand,
    ) -> Result<PaperAdmission, PaperError> {
        let AdmissionCommand {
            intent,
            market,
            now,
        } = command;

        let approval_id = intent.order.approval_id.clone();

        // An exact repeated admission command returns
        // its original receipt, not another reservation.
        if let Some(existing) = self.approvals.get(&approval_id) {
            if existing.admission.intent == intent
                && existing.admitted_market == market
                && existing.admission.assessment.assessed_at == now
            {
                return Ok(existing.admission.clone());
            }

            self.halt(HaltReason::ReservationConflict);

            return Err(PaperError::DuplicateIdentity);
        }

        if self.halt_reason.is_some() {
            return Err(PaperError::Halted);
        }

        if !valid_identifier(&intent.proposal_id)
            || !valid_identifier(&intent.leg_id)
            || &intent.order.scope != self.ledger.scope()
            || now == 0
        {
            return Err(PaperError::InvalidIntent);
        }

        if now < self.last_event_at {
            return Err(PaperError::ClockRegression);
        }

        if intent.requested_expires_at <= now {
            return Err(PaperError::Expired);
        }

        if market.sequence <= self.last_market_sequence {
            return Err(PaperError::MarketRegression);
        }

        let view = self.ledger.view()?;

        let snapshot = build_snapshot(&view, &self.policy, &market, now)?;

        let order = &intent.order;

        let spot_order = SpotOrder {
            portfolio_id: order.scope.portfolio_id.clone(),

            asset: order.asset,

            side: order.side,

            units: order.units,

            lots: order.lots,

            limit_ticks: order.limit_ticks,
        };

        let assessment = assess_spot(&self.policy, &snapshot, &spot_order, now)?;

        // The accounting fee budget must agree with a
        // deterministic policy-derived buffer.
        //
        // Conservative marked notional is used rather
        // than an independently supplied fee estimate.
        let fee_cents = assessment
            .conservative_order_cents
            .checked_mul(u128::from(self.policy.fee_buffer_bps))
            .ok_or(PaperError::ArithmeticOverflow)?
            .div_ceil(10_000);

        let fee_atoms = fee_cents
            .checked_mul(USD_ATOMS_PER_CENT)
            .ok_or(PaperError::ArithmeticOverflow)?;

        if order.max_fee_usd_atoms != fee_atoms {
            return Err(PaperError::FeeBudgetMismatch);
        }

        let maximum_expiry = now
            .checked_add(MAX_APPROVAL_LIFETIME_SECONDS)
            .ok_or(PaperError::ArithmeticOverflow)?;

        let expires_at = intent
            .requested_expires_at
            .min(maximum_expiry)
            .min(assessment.valid_until);

        if expires_at <= now {
            return Err(PaperError::Expired);
        }

        let reservation = match self.ledger.reserve(order.clone()) {
            Ok(receipt) => receipt,

            Err(error) => {
                if self.ledger.reconciliation_required() {
                    self.halt(HaltReason::ReservationConflict);
                }

                return Err(error.into());
            }
        };

        let admission = PaperAdmission {
            intent,

            assessment,

            reservation,

            expires_at,
        };

        self.last_market_sequence = market.sequence;

        self.last_event_at = now;

        self.approvals.insert(
            approval_id,
            PaperApproval {
                admission: admission.clone(),

                admitted_market: market,

                consumed_at: None,

                latest_fill_at: None,

                terminal: None,
            },
        );

        Ok(admission)
    }

    pub(super) fn consume(
        &mut self,
        intent: PaperIntent,
        at: u64,
    ) -> Result<PaperExecutionPermit, PaperError> {
        if self.halt_reason.is_some() {
            return Err(PaperError::Halted);
        }

        let approval = self
            .approvals
            .get_mut(&intent.order.approval_id)
            .ok_or(PaperError::UnknownApproval)?;

        if approval.admission.intent != intent {
            return Err(PaperError::IntentMismatch);
        }

        if approval.terminal.is_some() {
            return Err(PaperError::AlreadyTerminal);
        }

        if approval.consumed_at.is_some() {
            return Err(PaperError::AlreadyConsumed);
        }

        if at < self.last_event_at || at < approval.admission.assessment.assessed_at {
            return Err(PaperError::ClockRegression);
        }

        if at >= approval.admission.expires_at {
            return Err(PaperError::Expired);
        }

        if self.ledger.active_order_id() != Some(intent.order.client_order_id.as_str()) {
            return Err(PaperError::InvariantViolation);
        }

        approval.consumed_at = Some(at);

        self.last_event_at = at;

        Ok(PaperExecutionPermit {
            admission: approval.admission.clone(),

            consumed_at: at,
        })
    }
}
