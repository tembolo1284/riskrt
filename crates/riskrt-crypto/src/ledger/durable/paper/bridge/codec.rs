//! Bounded version-one paper request encoding.
//!
//! Mutation requests reuse the coordinated paper event
//! encoding with an outer sequence of zero.
//!
//! Journal sequence numbers are assigned exclusively
//! by the journal owner, never by the request sender.

use std::io::Cursor;

use crate::ledger::{LedgerEnvironment, LedgerScope};

use crate::ledger::durable::frame::{encode_frame, read_frame};

use super::super::codec::{decode as decode_event, encode as encode_event};

use super::super::event::PaperEvent;

use super::{BridgeCommand, BridgeError, MAX_PAPER_REQUEST_BYTES, PAPER_REQUEST_MAGIC};

const QUERY_STATUS: u8 = 16;

const QUERY_APPROVAL: u8 = 17;

type Result<T> = std::result::Result<T, BridgeError>;

fn put_string(output: &mut Vec<u8>, value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 128 || !value.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(BridgeError::Protocol("invalid request identifier"));
    }

    output.push(
        u8::try_from(value.len())
            .map_err(|_| BridgeError::Protocol("identifier length overflow"))?,
    );

    output.extend_from_slice(value.as_bytes());

    Ok(())
}

fn take_string(input: &mut &[u8]) -> Result<String> {
    let Some((&length, tail)) = input.split_first() else {
        return Err(BridgeError::Protocol("missing identifier length"));
    };

    let length = usize::from(length);

    if length == 0 || length > 128 || tail.len() < length {
        return Err(BridgeError::Protocol("invalid identifier length"));
    }

    let (bytes, remaining) = tail.split_at(length);

    if !bytes.iter().all(|byte| byte.is_ascii_graphic()) {
        return Err(BridgeError::Protocol("invalid identifier bytes"));
    }

    *input = remaining;

    let value = std::str::from_utf8(bytes)
        .map_err(|_| BridgeError::Protocol("invalid identifier encoding"))?;

    Ok(value.to_owned())
}

fn put_scope(output: &mut Vec<u8>, scope: &LedgerScope) -> Result<()> {
    if scope.environment != LedgerEnvironment::Paper {
        return Err(BridgeError::Protocol("unsupported environment"));
    }

    // Explicit environment discriminator.
    output.push(1);

    put_string(output, &scope.venue)?;

    put_string(output, &scope.account_id)?;

    put_string(output, &scope.portfolio_id)?;

    Ok(())
}

fn take_scope(input: &mut &[u8]) -> Result<LedgerScope> {
    let Some((&environment, remaining)) = input.split_first() else {
        return Err(BridgeError::Protocol("missing environment"));
    };

    if environment != 1 {
        return Err(BridgeError::Protocol("unsupported environment"));
    }

    *input = remaining;

    Ok(LedgerScope {
        environment: LedgerEnvironment::Paper,

        venue: take_string(input)?,

        account_id: take_string(input)?,

        portfolio_id: take_string(input)?,
    })
}

fn encode_payload(command: &BridgeCommand) -> Result<Vec<u8>> {
    let event = match command {
        BridgeCommand::Create(genesis) => PaperEvent::Genesis(genesis.clone()),

        BridgeCommand::Admit(command) => PaperEvent::Admit(command.clone()),

        BridgeCommand::Consume { intent, at } => PaperEvent::Consume {
            intent: intent.clone(),
            at: *at,
        },

        BridgeCommand::Fill(fill) => PaperEvent::Fill(fill.clone()),

        BridgeCommand::Terminal(evidence) => PaperEvent::Terminal(evidence.clone()),

        BridgeCommand::Status(scope) => {
            let mut payload = 0_u64.to_le_bytes().to_vec();

            payload.push(QUERY_STATUS);

            put_scope(&mut payload, scope)?;

            return Ok(payload);
        }

        BridgeCommand::Approval { scope, approval_id } => {
            let mut payload = 0_u64.to_le_bytes().to_vec();

            payload.push(QUERY_APPROVAL);

            put_scope(&mut payload, scope)?;

            put_string(&mut payload, approval_id)?;

            return Ok(payload);
        }
    };

    Ok(encode_event(0, &event)?)
}

fn decode_payload(payload: &[u8]) -> Result<BridgeCommand> {
    if payload.len() < 9 {
        return Err(BridgeError::Protocol("request payload is too short"));
    }

    if payload[..8] != [0_u8; 8] {
        return Err(BridgeError::Protocol(
            "external request sequence must be zero",
        ));
    }

    match payload[8] {
        QUERY_STATUS => {
            let mut remaining = &payload[9..];

            let scope = take_scope(&mut remaining)?;

            if !remaining.is_empty() {
                return Err(BridgeError::Protocol("trailing status request bytes"));
            }

            Ok(BridgeCommand::Status(scope))
        }

        QUERY_APPROVAL => {
            let mut remaining = &payload[9..];

            let scope = take_scope(&mut remaining)?;

            let approval_id = take_string(&mut remaining)?;

            if !remaining.is_empty() {
                return Err(BridgeError::Protocol("trailing approval request bytes"));
            }

            Ok(BridgeCommand::Approval { scope, approval_id })
        }

        _ => {
            let event = decode_event(payload)?;

            match event {
                PaperEvent::Genesis(genesis) => Ok(BridgeCommand::Create(genesis)),

                PaperEvent::Admit(command) => Ok(BridgeCommand::Admit(command)),

                PaperEvent::Consume { intent, at } => Ok(BridgeCommand::Consume { intent, at }),

                PaperEvent::Fill(fill) => Ok(BridgeCommand::Fill(fill)),

                PaperEvent::Terminal(evidence) => Ok(BridgeCommand::Terminal(evidence)),

                PaperEvent::Halt(_) => {
                    Err(BridgeError::Protocol("raw halt events are not commands"))
                }
            }
        }
    }
}

/// Encode one complete request artifact.
pub fn encode_request(command: &BridgeCommand) -> Result<Vec<u8>> {
    command.validate()?;

    let payload = encode_payload(command)?;

    let frame = encode_frame(&payload)?;

    let mut output = Vec::with_capacity(PAPER_REQUEST_MAGIC.len() + frame.len());

    output.extend_from_slice(PAPER_REQUEST_MAGIC);

    output.extend_from_slice(&frame);

    if output.len() > MAX_PAPER_REQUEST_BYTES {
        return Err(BridgeError::Protocol("request exceeds maximum size"));
    }

    Ok(output)
}

/// Decode exactly one complete request artifact.
pub fn decode_request(bytes: &[u8]) -> Result<BridgeCommand> {
    if bytes.len() > MAX_PAPER_REQUEST_BYTES {
        return Err(BridgeError::Protocol("request exceeds maximum size"));
    }

    let Some(magic) = bytes.get(..8) else {
        return Err(BridgeError::Protocol("missing request magic"));
    };

    if magic != PAPER_REQUEST_MAGIC {
        return Err(BridgeError::Protocol("incompatible request format"));
    }

    let mut reader = Cursor::new(&bytes[8..]);

    let payload = read_frame(&mut reader)?.ok_or(BridgeError::Protocol("missing request frame"))?;

    if reader.position() != (bytes.len() - 8) as u64 {
        return Err(BridgeError::Protocol("unexpected trailing request data"));
    }

    let command = decode_payload(&payload)?;

    command.validate()?;

    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> LedgerScope {
        LedgerScope {
            environment: LedgerEnvironment::Paper,

            venue: "planck-paper".to_owned(),

            account_id: "account-1".to_owned(),

            portfolio_id: "portfolio-1".to_owned(),
        }
    }

    #[test]
    fn status_round_trip() {
        let command = BridgeCommand::Status(scope());

        let bytes = encode_request(&command).unwrap();

        assert_eq!(decode_request(&bytes).unwrap(), command,);
    }

    #[test]
    fn approval_query_round_trip() {
        let command = BridgeCommand::Approval {
            scope: scope(),

            approval_id: "approval-1".to_owned(),
        };

        let bytes = encode_request(&command).unwrap();

        assert_eq!(decode_request(&bytes).unwrap(), command,);
    }

    #[test]
    fn rejects_raw_halt_event() {
        use crate::ledger::durable::HaltReason;

        let payload = encode_event(0, &PaperEvent::Halt(HaltReason::FillRejected)).unwrap();

        let mut bytes = PAPER_REQUEST_MAGIC.to_vec();

        bytes.extend_from_slice(&encode_frame(&payload).unwrap());

        assert!(matches!(
            decode_request(&bytes),
            Err(BridgeError::Protocol(_)),
        ));
    }
}
