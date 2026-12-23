//! Risk-bound supervised paper execution plans.

use pauli_planck::{ApprovedPaperPlan, OrderRegistry, PaperPlan, ReportJournal};

use riskrt_crypto::ledger::durable::paper::{PaperCoordinator, PaperIntent};

use super::clock::{bounded_lifetime, deadline_ms, unix_millis, verify_deadlines};

use super::{GateError, GateResult, RiskOrderRef, load_reserved};

#[derive(Debug)]
pub struct PreparedRiskSend {
    order: RiskOrderRef,

    intent: PaperIntent,

    risk_deadline_ms: u64,

    plan: PaperPlan,
}

impl PreparedRiskSend {
    pub fn approval_id(&self) -> &str {
        &self.order.approval_id
    }

    pub fn fingerprint(&self) -> &str {
        &self.intent.order.fingerprint
    }

    pub fn expires_ms(&self) -> u64 {
        self.plan.expires_ms()
    }

    pub fn risk_deadline_ms(&self) -> u64 {
        self.risk_deadline_ms
    }

    pub fn plan_digest(&self) -> &str {
        self.plan.digest()
    }

    /// Local operator confirmation covering both the
    /// exact risk intent and Pauli execution plan.
    pub fn confirmation(&self) -> String {
        format!(
            "APPROVE RISK-GATED PAPER ORDER {} {}",
            self.fingerprint(),
            self.plan_digest(),
        )
    }

    pub fn approve(self, confirmation: &str) -> GateResult<ApprovedRiskSend> {
        if confirmation != self.confirmation() {
            return Err(GateError::ConfirmationMismatch);
        }

        verify_deadlines(
            unix_millis()?,
            self.plan.expires_ms(),
            self.risk_deadline_ms,
        )?;

        let report_boundary = self.plan.report_boundary();

        let pauli_confirmation = self.plan.confirmation();

        let plan = self.plan.approve(&pauli_confirmation)?;

        Ok(ApprovedRiskSend {
            order: self.order,

            intent: self.intent,

            risk_deadline_ms: self.risk_deadline_ms,

            report_boundary,

            plan,
        })
    }
}

/// Single-use local authorization.
///
/// Intentionally not Clone.
#[derive(Debug)]
pub struct ApprovedRiskSend {
    pub(super) order: RiskOrderRef,

    pub(super) intent: PaperIntent,

    pub(super) risk_deadline_ms: u64,

    pub(super) report_boundary: u64,

    pub(super) plan: ApprovedPaperPlan,
}

impl ApprovedRiskSend {
    pub fn approval_id(&self) -> &str {
        &self.order.approval_id
    }

    pub fn wire_client_id(&self) -> u64 {
        self.order.wire_client_id
    }

    pub fn expires_ms(&self) -> u64 {
        self.plan.expires_ms()
    }
}

/// Prepare an exact send plan.
///
/// No risk approval is consumed.
/// No send claim is created.
/// No order is transmitted.
pub fn prepare_risk_send(
    paper: &PaperCoordinator,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    order: RiskOrderRef,
    requested_lifetime_ms: u64,
) -> GateResult<PreparedRiskSend> {
    let approval = load_reserved(paper, registry, reports, &order)?;

    let risk_deadline_ms = deadline_ms(approval.admission.expires_at)?;

    let now = unix_millis()?;

    if now / 1_000 < paper.status()?.last_event_at {
        return Err(GateError::ClockFailure);
    }

    let lifetime = bounded_lifetime(now, risk_deadline_ms, requested_lifetime_ms)?;

    let plan = PaperPlan::prepare(registry, reports, order.wire_client_id, lifetime)?;

    verify_deadlines(unix_millis()?, plan.expires_ms(), risk_deadline_ms)?;

    Ok(PreparedRiskSend {
        order,

        intent: approval.admission.intent,

        risk_deadline_ms,

        plan,
    })
}
