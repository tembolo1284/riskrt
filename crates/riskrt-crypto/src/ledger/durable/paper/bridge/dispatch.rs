//! Execute one paper command against a durable journal.
//!
//! Each mutation recovers the authoritative state under
//! exclusive ownership before attempting a transaction.

use std::path::Path;

use crate::ledger::durable::paper::{PaperCoordinator, PaperError, inspect_paper};

use super::{BridgeCommand, BridgeError, BridgePayload, BridgeReply};

type Result<T> = std::result::Result<T, BridgeError>;

/// Execute one locally trusted paper command.
///
/// The journal location is supplied by the operator,
/// not encoded in the incoming request.
pub fn execute(path: impl AsRef<Path>, command: BridgeCommand) -> Result<BridgeReply> {
    command.validate()?;

    let path = path.as_ref();

    let expected_scope = command.scope().clone();

    match command {
        BridgeCommand::Create(genesis) => {
            let paper = PaperCoordinator::create(path, *genesis)?;

            Ok(BridgeReply {
                newly_committed: true,

                status: paper.status()?,

                payload: BridgePayload::Created,
            })
        }

        BridgeCommand::Status(scope) => {
            // Read-only shared-lock inspection.
            let status = inspect_paper(path)?;

            if status.ledger.scope != scope {
                return Err(PaperError::ScopeMismatch.into());
            }

            Ok(BridgeReply {
                newly_committed: false,

                status,

                payload: BridgePayload::Status,
            })
        }

        other => {
            let mut paper = PaperCoordinator::recover(path, &expected_scope)?;

            let before = paper.last_sequence();

            let payload = match other {
                BridgeCommand::Admit(command) => {
                    BridgePayload::Admitted(Box::new(paper.admit(*command)?))
                }

                BridgeCommand::Consume { intent, at } => {
                    BridgePayload::Consumed(Box::new(paper.consume(*intent, at)?))
                }

                BridgeCommand::Fill(fill) => {
                    BridgePayload::FillApplied(Box::new(paper.apply_fill(*fill)?))
                }

                BridgeCommand::Terminal(evidence) => BridgePayload::TerminalReconciled(Box::new(
                    paper.reconcile_terminal(*evidence)?,
                )),

                BridgeCommand::Approval { approval_id, .. } => {
                    BridgePayload::Approval(paper.approval(&approval_id)?.map(Box::new))
                }

                BridgeCommand::Create(_) | BridgeCommand::Status(_) => {
                    return Err(BridgeError::Protocol("invalid dispatch state"));
                }
            };

            let status = paper.status()?;

            Ok(BridgeReply {
                newly_committed: status.last_sequence != before,

                status,

                payload,
            })
        }
    }
}
