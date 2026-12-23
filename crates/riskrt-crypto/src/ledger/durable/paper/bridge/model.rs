//! Public command and response contracts.

use crate::ledger::{
    FillReceipt, LedgerEnvironment, LedgerFill, LedgerScope, LedgerTerminalEvidence,
    TerminalReceipt,
};

use crate::ledger::durable::paper::{
    AdmissionCommand, PaperAdmission, PaperApproval, PaperExecutionPermit, PaperGenesis,
    PaperIntent, PaperStatus,
};

use super::BridgeError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeCommand {
    Create(Box<PaperGenesis>),

    Admit(Box<AdmissionCommand>),

    Consume {
        intent: Box<PaperIntent>,

        at: u64,
    },

    Fill(Box<LedgerFill>),

    Terminal(Box<LedgerTerminalEvidence>),

    Status(LedgerScope),

    Approval {
        scope: LedgerScope,

        approval_id: String,
    },
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.bytes().all(|byte| byte.is_ascii_graphic())
}

impl BridgeCommand {
    pub fn scope(&self) -> &LedgerScope {
        match self {
            Self::Create(genesis) => &genesis.ledger.scope,

            Self::Admit(command) => &command.intent.order.scope,

            Self::Consume { intent, .. } => &intent.order.scope,

            Self::Fill(fill) => &fill.scope,

            Self::Terminal(evidence) => &evidence.scope,

            Self::Status(scope) => scope,

            Self::Approval { scope, .. } => scope,
        }
    }

    pub fn action(&self) -> &'static str {
        match self {
            Self::Create(_) => "create",

            Self::Admit(_) => "admit",

            Self::Consume { .. } => "consume",

            Self::Fill(_) => "fill",

            Self::Terminal(_) => "terminal",

            Self::Status(_) => "status",

            Self::Approval { .. } => "approval",
        }
    }

    pub(crate) fn validate(&self) -> Result<(), BridgeError> {
        let scope = self.scope();

        if scope.environment != LedgerEnvironment::Paper {
            return Err(BridgeError::Protocol(
                "only paper environments are supported",
            ));
        }

        if !valid_identifier(&scope.venue)
            || !valid_identifier(&scope.account_id)
            || !valid_identifier(&scope.portfolio_id)
        {
            return Err(BridgeError::Protocol("invalid paper account scope"));
        }

        if let Self::Approval { approval_id, .. } = self
            && !valid_identifier(approval_id)
        {
            return Err(BridgeError::Protocol("invalid approval identifier"));
        }

        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgePayload {
    Created,

    Admitted(Box<PaperAdmission>),

    Consumed(Box<PaperExecutionPermit>),

    FillApplied(Box<FillReceipt>),

    TerminalReconciled(Box<TerminalReceipt>),

    Status,

    Approval(Option<Box<PaperApproval>>),
}

impl BridgePayload {
    pub fn action(&self) -> &'static str {
        match self {
            Self::Created => "create",

            Self::Admitted(_) => "admit",

            Self::Consumed(_) => "consume",

            Self::FillApplied(_) => "fill",

            Self::TerminalReconciled(_) => "terminal",

            Self::Status => "status",

            Self::Approval(_) => "approval",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeReply {
    /// True only when this invocation appended a new
    /// successful durable event.
    ///
    /// Historical duplicates return false.
    pub newly_committed: bool,

    /// Current coordinated state after the command.
    pub status: PaperStatus,

    /// Operation-specific receipt.
    ///
    /// Historical receipts can have older accounting
    /// versions than the current status.
    pub payload: BridgePayload,
}
