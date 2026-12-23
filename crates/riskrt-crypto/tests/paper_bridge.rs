#![cfg(unix)]

#[path = "support/paper.rs"]
mod fixture;

use std::fs;

use std::path::{Path, PathBuf};

use std::sync::atomic::{AtomicU64, Ordering};

use riskrt_crypto::ledger::{LedgerEnvironment, USD_ATOMS_PER_CENT};

use riskrt_crypto::ledger::durable::paper::PaperError;

use riskrt_crypto::ledger::durable::paper::bridge::{
    BridgeCommand, BridgeError, BridgePayload, BridgeReply, MAX_PAPER_REQUEST_BYTES,
    decode_request, encode_request, execute, render_error, render_reply,
};

use riskrt_crypto::Asset;

use fixture::scenario;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);

        let path = std::env::temp_dir().join(format!(
            "riskrt-paper-bridge-{}-{sequence}",
            std::process::id(),
        ));

        fs::create_dir(&path).unwrap();

        Self(path)
    }

    fn journal(&self) -> PathBuf {
        self.0.join("paper.riskp")
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn invoke(path: &Path, command: BridgeCommand) -> Result<BridgeReply, BridgeError> {
    // Exercise the wire format rather than passing
    // the command directly to the coordinator.
    let bytes = encode_request(&command)?;

    let decoded = decode_request(&bytes)?;

    execute(path, decoded)
}

#[test]
fn all_commands_round_trip() {
    let scenario = scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    let commands = [
        BridgeCommand::Create(Box::new(scenario.genesis)),
        BridgeCommand::Admit(Box::new(scenario.command.clone())),
        BridgeCommand::Consume {
            intent: Box::new(scenario.command.intent),

            at: 1_001,
        },
        BridgeCommand::Fill(Box::new(scenario.fill)),
        BridgeCommand::Terminal(Box::new(scenario.terminal)),
        BridgeCommand::Status(scope.clone()),
        BridgeCommand::Approval {
            scope,

            approval_id: "approval-1".to_owned(),
        },
    ];

    for command in commands {
        let bytes = encode_request(&command).unwrap();

        assert!(bytes.len() <= MAX_PAPER_REQUEST_BYTES);

        assert_eq!(decode_request(&bytes).unwrap(), command,);
    }
}

#[test]
fn rejects_incompatible_magic() {
    let scenario = scenario();

    let mut bytes = encode_request(&BridgeCommand::Create(Box::new(scenario.genesis))).unwrap();

    bytes[0] ^= 1;

    assert!(matches!(
        decode_request(&bytes),
        Err(BridgeError::Protocol(_)),
    ));
}

#[test]
fn rejects_corrupted_frame() {
    let scenario = scenario();

    let mut bytes = encode_request(&BridgeCommand::Create(Box::new(scenario.genesis))).unwrap();

    let last = bytes.len() - 1;

    bytes[last] ^= 1;

    assert!(matches!(
        decode_request(&bytes),
        Err(BridgeError::Framing(_)),
    ));
}

#[test]
fn rejects_truncated_frame() {
    let scenario = scenario();

    let mut bytes = encode_request(&BridgeCommand::Create(Box::new(scenario.genesis))).unwrap();

    bytes.pop();

    assert!(decode_request(&bytes).is_err());
}

#[test]
fn rejects_trailing_request_bytes() {
    let scenario = scenario();

    let mut bytes = encode_request(&BridgeCommand::Create(Box::new(scenario.genesis))).unwrap();

    bytes.push(0);

    assert!(matches!(
        decode_request(&bytes),
        Err(BridgeError::Protocol(_)),
    ));
}

#[test]
fn rejects_oversized_requests() {
    let bytes = vec![0; MAX_PAPER_REQUEST_BYTES + 1];

    assert!(matches!(
        decode_request(&bytes),
        Err(BridgeError::Protocol(_)),
    ));
}

#[test]
fn rejects_live_environment_before_journal_creation() {
    let directory = Directory::new();

    let path = directory.journal();

    let mut scenario = scenario();

    scenario.genesis.ledger.scope.environment = LedgerEnvironment::Live;

    assert!(matches!(
        execute(&path, BridgeCommand::Create(Box::new(scenario.genesis),),),
        Err(BridgeError::Protocol(_)),
    ));

    assert!(!path.exists());
}

#[test]
fn paper_lifecycle_through_encoded_commands() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    let created = invoke(&path, BridgeCommand::Create(Box::new(scenario.genesis))).unwrap();

    assert_eq!(created.status.last_sequence, 1,);

    assert!(created.newly_committed);

    let admitted = invoke(
        &path,
        BridgeCommand::Admit(Box::new(scenario.command.clone())),
    )
    .unwrap();

    assert_eq!(admitted.status.last_sequence, 2,);

    assert!(admitted.newly_committed);

    assert_eq!(
        admitted.status.ledger.held_usd_atoms,
        5_050 * USD_ATOMS_PER_CENT,
    );

    let consumed = invoke(
        &path,
        BridgeCommand::Consume {
            intent: Box::new(scenario.command.intent),
            at: 1_001,
        },
    )
    .unwrap();

    assert_eq!(consumed.status.last_sequence, 3,);

    assert!(consumed.newly_committed);

    let filled = invoke(&path, BridgeCommand::Fill(Box::new(scenario.fill.clone()))).unwrap();

    assert_eq!(filled.status.last_sequence, 4,);

    let duplicate = invoke(&path, BridgeCommand::Fill(Box::new(scenario.fill))).unwrap();

    assert!(!duplicate.newly_committed);

    assert_eq!(duplicate.payload, filled.payload,);

    assert_eq!(duplicate.status.last_sequence, 4,);

    let terminal = invoke(&path, BridgeCommand::Terminal(Box::new(scenario.terminal))).unwrap();

    assert_eq!(terminal.status.last_sequence, 5,);

    assert_eq!(
        terminal.status.ledger.cash_usd_atoms,
        7_980 * USD_ATOMS_PER_CENT,
    );

    assert_eq!(
        terminal.status.ledger.assets[&Asset::Btc].position_atoms,
        40_000,
    );

    assert!(terminal.status.ledger.active_order_id.is_none());

    let status = invoke(&path, BridgeCommand::Status(scope)).unwrap();

    assert!(!status.newly_committed);

    assert_eq!(status.status, terminal.status);
}

#[test]
fn duplicate_consumption_never_returns_new_permit() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    invoke(&path, BridgeCommand::Create(Box::new(scenario.genesis))).unwrap();

    invoke(
        &path,
        BridgeCommand::Admit(Box::new(scenario.command.clone())),
    )
    .unwrap();

    let consume = BridgeCommand::Consume {
        intent: Box::new(scenario.command.intent),

        at: 1_001,
    };

    invoke(&path, consume.clone()).unwrap();

    let error = invoke(&path, consume).unwrap_err();

    assert!(matches!(
        error,
        BridgeError::Paper(PaperError::AlreadyConsumed,),
    ));

    let response = render_error(&error);

    assert!(response.contains("\"code\":\"already_consumed\""));
}

#[test]
fn approval_query_returns_current_lifecycle_state() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    invoke(&path, BridgeCommand::Create(Box::new(scenario.genesis))).unwrap();

    invoke(
        &path,
        BridgeCommand::Admit(Box::new(scenario.command.clone())),
    )
    .unwrap();

    let query = BridgeCommand::Approval {
        scope,

        approval_id: "approval-1".to_owned(),
    };

    let reserved = invoke(&path, query.clone()).unwrap();

    let BridgePayload::Approval(Some(value)) = reserved.payload else {
        panic!("missing reserved approval");
    };

    assert!(value.is_reserved());

    invoke(
        &path,
        BridgeCommand::Consume {
            intent: Box::new(scenario.command.intent),
            at: 1_001,
        },
    )
    .unwrap();

    let consumed = invoke(&path, query).unwrap();

    let json = render_reply(&consumed);

    assert!(json.contains("\"state\":\"consumed\""));

    assert!(!consumed.newly_committed);
}

#[test]
fn missing_approval_returns_null_receipt() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    invoke(&path, BridgeCommand::Create(Box::new(scenario.genesis))).unwrap();

    let reply = invoke(
        &path,
        BridgeCommand::Approval {
            scope,

            approval_id: "missing".to_owned(),
        },
    )
    .unwrap();

    assert!(matches!(reply.payload, BridgePayload::Approval(None),));

    assert!(!reply.newly_committed);

    assert!(render_reply(&reply).contains("\"receipt\":null"));
}

#[test]
fn status_rejects_wrong_account_scope() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let mut scope = scenario.genesis.ledger.scope.clone();

    invoke(&path, BridgeCommand::Create(Box::new(scenario.genesis))).unwrap();

    scope.account_id = "different-account".to_owned();

    assert!(matches!(
        invoke(&path, BridgeCommand::Status(scope),),
        Err(BridgeError::Paper(PaperError::ScopeMismatch,)),
    ));
}

#[test]
fn read_only_queries_preserve_journal_bytes() {
    let directory = Directory::new();

    let path = directory.journal();

    let scenario = scenario();

    let scope = scenario.genesis.ledger.scope.clone();

    invoke(&path, BridgeCommand::Create(Box::new(scenario.genesis))).unwrap();

    invoke(&path, BridgeCommand::Admit(Box::new(scenario.command))).unwrap();

    let before = fs::read(&path).unwrap();

    invoke(&path, BridgeCommand::Status(scope.clone())).unwrap();

    invoke(
        &path,
        BridgeCommand::Approval {
            scope,

            approval_id: "approval-1".to_owned(),
        },
    )
    .unwrap();

    assert_eq!(before, fs::read(&path).unwrap(),);
}

#[test]
fn json_preserves_exact_accounting_amounts() {
    let directory = Directory::new();

    let scenario = scenario();

    let reply = invoke(
        &directory.journal(),
        BridgeCommand::Create(Box::new(scenario.genesis)),
    )
    .unwrap();

    let json = render_reply(&reply);

    assert!(json.contains("\"cash_usd_atoms\":\"100000000000000000000\""));

    assert!(json.contains("\"journal_sequence\":\"1\""));

    assert!(json.contains("\"newly_committed\":true"));
}
