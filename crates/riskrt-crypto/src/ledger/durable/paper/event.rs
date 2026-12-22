//! Persistent coordinated paper trading events.

use super::super::super::{LedgerFill, LedgerTerminalEvidence};

use super::super::HaltReason;

use super::state::PaperState;

use super::{AdmissionCommand, PaperError, PaperGenesis, PaperIntent};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PaperEvent {
    Genesis(Box<PaperGenesis>),

    Admit(Box<AdmissionCommand>),

    Consume { intent: Box<PaperIntent>, at: u64 },

    Fill(Box<LedgerFill>),

    Terminal(Box<LedgerTerminalEvidence>),

    Halt(HaltReason),
}

impl PaperEvent {
    pub(super) fn apply(self, state: &mut PaperState) -> Result<(), PaperError> {
        match self {
            Self::Genesis(_) => {
                return Err(PaperError::InvariantViolation);
            }

            Self::Admit(command) => {
                state.admit(*command)?;
            }

            Self::Consume { intent, at } => {
                state.consume(*intent, at)?;
            }

            Self::Fill(fill) => {
                state.apply_fill(*fill)?;
            }

            Self::Terminal(evidence) => {
                state.reconcile_terminal(*evidence)?;
            }

            Self::Halt(reason) => {
                if state.halt_reason.is_some() {
                    return Err(PaperError::InvariantViolation);
                }

                state.halt(reason);
            }
        }

        state.validate()
    }
}
