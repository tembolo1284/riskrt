use std::collections::BTreeMap;

use std::fs::{self, OpenOptions};

use std::io::Write;

use std::path::{Path, PathBuf};

use std::sync::atomic::{AtomicU64, Ordering};

use riskrt_crypto::{
    Asset, AssetState, Policy, ProductLimits, Reject, Side, Snapshot, SpotOrder, Units,
};

use riskrt_crypto::approval::{ApprovalRequest, ApprovalState, TerminalOutcome};

use riskrt_crypto::codec::{CodecError, decode_record, encode_record};

use riskrt_crypto::event::{EventError, OwnedTerminalEvidence, RiskEvent, RiskRecord};

use riskrt_crypto::journal::{JOURNAL_MAGIC, JournalError};

use riskrt_crypto::registry::RegistryError;

use riskrt_crypto::replay::{JournaledRegistry, ReplayError};

const NOW: u64 = 1_000;

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

const UNITS: Units = Units {
    quantity_atoms: 1,
    quantity_scale: 8,
    price_atoms: 1,
    price_scale: 2,
};

static NEXT_SCRATCH_ID: AtomicU64 = AtomicU64::new(0);

/// Dependency-free temporary test directory.
struct Scratch {
    directory: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        loop {
            let id = NEXT_SCRATCH_ID.fetch_add(1, Ordering::Relaxed);

            let directory =
                std::env::temp_dir().join(format!("riskrt-recovery-{}-{id}", std::process::id(),));

            match fs::create_dir(&directory) {
                Ok(()) => {
                    return Self { directory };
                }

                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }

                Err(error) => {
                    panic!("could not create test directory: {error}");
                }
            }
        }
    }

    fn path(&self) -> PathBuf {
        self.directory.join("approval.riskj")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn fixture() -> (Policy, Snapshot, SpotOrder) {
    let policy = Policy {
        enabled: true,

        version: 1,

        portfolio_id: PORTFOLIO.to_owned(),

        max_age_seconds: 10,

        max_price_deviation_bps: 100,

        fee_buffer_bps: 100,

        max_gross_position_cents: 1_000,

        products: BTreeMap::from([(
            Asset::Btc,
            ProductLimits {
                units: UNITS,

                max_order_lots: 10_000,

                max_order_cents: 900,

                max_position_cents: 1_000,
            },
        )]),
    };

    let snapshot = Snapshot {
        version: 1,

        portfolio_id: PORTFOLIO.to_owned(),

        observed_at: NOW,

        complete_and_idle: true,

        available_usd_cents: 1_000,

        assets: BTreeMap::from([(
            Asset::Btc,
            AssetState {
                units: UNITS,

                position_lots: 0,

                available_lots: 0,

                mark_ticks: 9_000_000,

                mark_observed_at: NOW,
            },
        )]),
    };

    let order = SpotOrder {
        portfolio_id: PORTFOLIO.to_owned(),

        asset: Asset::Btc,

        side: Side::Buy,

        units: UNITS,

        lots: 10_000,

        limit_ticks: 9_000_000,
    };

    (policy, snapshot, order)
}

fn request(number: u64) -> ApprovalRequest {
    ApprovalRequest {
        approval_id: format!("approval-{number}"),

        client_order_id: format!("order-{number}"),

        proposal_id: format!("proposal-{number}"),

        leg_id: "spot-leg".to_owned(),

        fingerprint: format!("{number:064x}"),

        requested_expires_at: NOW + 30,
    }
}

fn reserve_event(
    policy: &Policy,
    snapshot: &Snapshot,
    order: &SpotOrder,
    number: u64,
    now: u64,
) -> RiskEvent {
    RiskEvent::Reserved {
        policy: policy.clone(),

        snapshot: snapshot.clone(),

        request: request(number),

        order: order.clone(),

        now,
    }
}

fn consume_event(policy: &Policy, snapshot: &Snapshot) -> RiskEvent {
    RiskEvent::Consumed {
        approval_id: "approval-1".to_owned(),

        fingerprint: request(1).fingerprint,

        policy: policy.clone(),

        snapshot: snapshot.clone(),

        now: NOW + 1,
    }
}

fn filled_snapshot(original: &Snapshot) -> Snapshot {
    let mut snapshot = original.clone();

    snapshot.version = 2;

    snapshot.observed_at = NOW + 3;

    snapshot.available_usd_cents = 91;

    let btc = snapshot.assets.get_mut(&Asset::Btc).unwrap();

    btc.position_lots = 10_000;

    btc.available_lots = 10_000;

    btc.mark_observed_at = NOW + 3;

    snapshot
}

fn reconcile_event(snapshot: &Snapshot) -> RiskEvent {
    RiskEvent::Reconciled {
        approval_id: "approval-1".to_owned(),

        evidence: OwnedTerminalEvidence {
            client_order_id: "order-1".to_owned(),

            fingerprint: request(1).fingerprint,

            outcome: TerminalOutcome::Filled,

            terminal_at: NOW + 2,
        },

        snapshot: snapshot.clone(),

        now: NOW + 3,
    }
}

fn create_registry(path: &Path) -> JournaledRegistry {
    JournaledRegistry::create(path, PORTFOLIO, 32).unwrap()
}

#[test]
fn codec_round_trips_all_lifecycle_events() {
    let (policy, snapshot, order) = fixture();

    let reconciled = filled_snapshot(&snapshot);

    let events = [
        RiskEvent::Opened {
            portfolio_id: PORTFOLIO.to_owned(),

            capacity: 32,
        },
        reserve_event(&policy, &snapshot, &order, 1, NOW),
        consume_event(&policy, &snapshot),
        RiskEvent::Cancelled {
            approval_id: "approval-2".to_owned(),

            now: NOW + 2,
        },
        RiskEvent::Expired {
            approval_id: "approval-3".to_owned(),

            now: NOW + 11,
        },
        reconcile_event(&reconciled),
    ];

    for (index, event) in events.into_iter().enumerate() {
        let record = RiskRecord {
            sequence: index as u64 + 1,

            event,
        };

        let encoded = encode_record(&record).unwrap();

        let decoded = decode_record(&encoded).unwrap();

        assert_eq!(decoded, record);

        assert_eq!(encode_record(&decoded).unwrap(), encoded);
    }
}

#[test]
fn codec_round_trips_a_policy_and_snapshot_naming_every_asset() {
    let (mut policy, mut snapshot, mut order) = fixture();

    let limits = policy.products[&Asset::Btc];

    let state = snapshot.assets[&Asset::Btc];

    for asset in Asset::ALL {
        policy.products.insert(asset, limits);

        snapshot.assets.insert(asset, state);
    }

    assert_eq!(policy.products.len(), 6);

    for (index, asset) in Asset::ALL.into_iter().enumerate() {
        order.asset = asset;

        let record = RiskRecord {
            sequence: index as u64 + 1,

            event: reserve_event(&policy, &snapshot, &order, 1, NOW),
        };

        let encoded = encode_record(&record).unwrap();

        let decoded = decode_record(&encoded).unwrap();

        assert_eq!(decoded, record);

        assert_eq!(encode_record(&decoded).unwrap(), encoded);
    }
}

#[test]
fn codec_rejects_trailing_and_truncated_bytes() {
    let record = RiskRecord {
        sequence: 1,

        event: RiskEvent::Opened {
            portfolio_id: PORTFOLIO.to_owned(),

            capacity: 32,
        },
    };

    let encoded = encode_record(&record).unwrap();

    let mut trailing = encoded.clone();

    trailing.push(0);

    assert_eq!(decode_record(&trailing), Err(CodecError::TrailingBytes));

    let truncated = &encoded[..encoded.len() - 1];

    assert_eq!(decode_record(truncated), Err(CodecError::Truncated));

    let mut unsupported = encoded;

    unsupported[0] = 255;

    assert_eq!(
        decode_record(&unsupported),
        Err(CodecError::UnsupportedVersion)
    );
}

#[test]
fn reserved_approval_survives_restart() {
    let scratch = Scratch::new();

    let path = scratch.path();

    let (policy, snapshot, order) = fixture();

    {
        let mut durable = create_registry(&path);

        assert_eq!(durable.last_sequence(), 1);

        let sequence = durable
            .commit(reserve_event(&policy, &snapshot, &order, 1, NOW))
            .unwrap();

        assert_eq!(sequence, 2);
    }

    let recovered = JournaledRegistry::recover(&path).unwrap();

    assert_eq!(recovered.last_sequence(), 2);

    assert!(recovered.registry().is_busy());

    assert_eq!(
        recovered.registry().active().unwrap().state(),
        ApprovalState::Reserved
    );

    assert_eq!(
        recovered
            .registry()
            .active_reservation()
            .unwrap()
            .reserved_usd_cents(),
        909
    );
}

#[test]
fn consumed_approval_survives_restart_and_blocks_new_orders() {
    let scratch = Scratch::new();

    let path = scratch.path();

    let (policy, snapshot, order) = fixture();

    {
        let mut durable = create_registry(&path);

        durable
            .commit(reserve_event(&policy, &snapshot, &order, 1, NOW))
            .unwrap();

        durable.commit(consume_event(&policy, &snapshot)).unwrap();

        assert_eq!(durable.last_sequence(), 3);
    }

    let mut recovered = JournaledRegistry::recover(&path).unwrap();

    assert_eq!(
        recovered.registry().active().unwrap().state(),
        ApprovalState::Consumed { at: NOW + 1 }
    );

    assert!(recovered.registry().is_busy());

    let duplicate = recovered.commit(reserve_event(&policy, &snapshot, &order, 2, NOW + 2));

    assert!(matches!(
        duplicate,
        Err(ReplayError::Event(EventError::Registry(
            RegistryError::PortfolioBusy
        )))
    ));

    let expiry_attempt = recovered.commit(RiskEvent::Expired {
        approval_id: "approval-1".to_owned(),

        now: NOW + 12,
    });

    assert!(matches!(
        expiry_attempt,
        Err(ReplayError::Event(EventError::Registry(
            RegistryError::InvalidTransition
        )))
    ));

    assert_eq!(recovered.last_sequence(), 3);

    assert!(recovered.registry().is_busy());
}

#[test]
fn reconciliation_and_snapshot_watermark_survive_restart() {
    let scratch = Scratch::new();

    let path = scratch.path();

    let (policy, snapshot, order) = fixture();

    let reconciled = filled_snapshot(&snapshot);

    {
        let mut durable = create_registry(&path);

        durable
            .commit(reserve_event(&policy, &snapshot, &order, 1, NOW))
            .unwrap();

        durable.commit(consume_event(&policy, &snapshot)).unwrap();

        durable.commit(reconcile_event(&reconciled)).unwrap();

        assert!(!durable.registry().is_busy());

        assert_eq!(durable.last_sequence(), 4);
    }

    let mut recovered = JournaledRegistry::recover(&path).unwrap();

    assert_eq!(recovered.last_sequence(), 4);

    assert!(!recovered.registry().is_busy());

    assert_eq!(recovered.registry().last_snapshot_version(), Some(2));

    assert_eq!(
        recovered.registry().get("approval-1").unwrap().state(),
        ApprovalState::Reconciled {
            at: NOW + 3,

            snapshot_version: 2,

            outcome: TerminalOutcome::Filled,
        }
    );

    let old_snapshot = recovered.commit(reserve_event(&policy, &snapshot, &order, 2, NOW + 3));

    assert!(matches!(
        old_snapshot,
        Err(ReplayError::Event(EventError::Registry(
            RegistryError::SnapshotVersionRegressed
        )))
    ));

    let current_snapshot =
        recovered.commit(reserve_event(&policy, &reconciled, &order, 2, NOW + 3));

    assert!(matches!(
        current_snapshot,
        Err(ReplayError::Event(EventError::Registry(
            RegistryError::RiskRejected(Reject::InsufficientUsd)
        )))
    ));

    assert_eq!(recovered.last_sequence(), 4);
}

#[test]
fn cancelled_approval_tombstone_survives_restart() {
    let scratch = Scratch::new();

    let path = scratch.path();

    let (policy, snapshot, order) = fixture();

    {
        let mut durable = create_registry(&path);

        durable
            .commit(reserve_event(&policy, &snapshot, &order, 1, NOW))
            .unwrap();

        durable
            .commit(RiskEvent::Cancelled {
                approval_id: "approval-1".to_owned(),

                now: NOW + 1,
            })
            .unwrap();
    }

    let mut recovered = JournaledRegistry::recover(&path).unwrap();

    assert!(!recovered.registry().is_busy());

    assert_eq!(recovered.registry().len(), 1);

    let duplicate = recovered.commit(reserve_event(&policy, &snapshot, &order, 1, NOW + 1));

    assert!(matches!(
        duplicate,
        Err(ReplayError::Event(EventError::Registry(
            RegistryError::DuplicateApprovalId
        )))
    ));
}

#[test]
fn rejected_transition_does_not_change_journal() {
    let scratch = Scratch::new();

    let path = scratch.path();

    let (policy, snapshot, order) = fixture();

    let mut durable = create_registry(&path);

    let original_bytes = fs::read(&path).unwrap();

    let mut insufficient = snapshot.clone();

    insufficient.available_usd_cents = 908;

    let result = durable.commit(reserve_event(&policy, &insufficient, &order, 1, NOW));

    assert!(matches!(
        result,
        Err(ReplayError::Event(EventError::Registry(
            RegistryError::RiskRejected(Reject::InsufficientUsd)
        )))
    ));

    assert_eq!(fs::read(&path).unwrap(), original_bytes);

    assert_eq!(durable.last_sequence(), 1);

    assert!(durable.registry().is_empty());

    assert!(!durable.is_poisoned());

    durable
        .commit(reserve_event(&policy, &snapshot, &order, 1, NOW))
        .unwrap();

    assert_eq!(durable.last_sequence(), 2);
}

#[test]
fn recovery_rejects_incomplete_trailing_frame() {
    let scratch = Scratch::new();

    let path = scratch.path();

    let (policy, snapshot, order) = fixture();

    {
        let mut durable = create_registry(&path);

        durable
            .commit(reserve_event(&policy, &snapshot, &order, 1, NOW))
            .unwrap();
    }

    let length = fs::metadata(&path).unwrap().len();

    OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(length - 1)
        .unwrap();

    let result = JournaledRegistry::recover(&path);

    assert!(matches!(
        result,
        Err(ReplayError::Journal(JournalError::TruncatedFrame))
    ));
}

#[test]
fn recovery_rejects_checksum_corruption() {
    let scratch = Scratch::new();

    let path = scratch.path();

    {
        let _durable = create_registry(&path);
    }

    let mut bytes = fs::read(&path).unwrap();

    let last = bytes.last_mut().unwrap();

    *last ^= 0x01;

    fs::write(&path, bytes).unwrap();

    let result = JournaledRegistry::recover(&path);

    assert!(matches!(
        result,
        Err(ReplayError::Journal(JournalError::BadChecksum))
    ));
}

#[test]
fn recovery_rejects_duplicate_sequence() {
    let scratch = Scratch::new();

    let path = scratch.path();

    {
        let _durable = create_registry(&path);
    }

    let bytes = fs::read(&path).unwrap();

    // Duplicate the complete genesis frame, including
    // its valid checksum and original sequence number.

    let frame = &bytes[JOURNAL_MAGIC.len()..];

    let mut file = OpenOptions::new().append(true).open(&path).unwrap();

    file.write_all(frame).unwrap();

    file.sync_all().unwrap();

    drop(file);

    let result = JournaledRegistry::recover(&path);

    assert!(matches!(
        result,
        Err(ReplayError::Journal(JournalError::SequenceMismatch {
            expected: 2,
            actual: 1,
        }))
    ));
}

#[test]
fn creation_never_overwrites_existing_journal() {
    let scratch = Scratch::new();

    let path = scratch.path();

    {
        let _durable = create_registry(&path);
    }

    let original = fs::read(&path).unwrap();

    let result = JournaledRegistry::create(&path, PORTFOLIO, 32);

    assert!(matches!(
        result,
        Err(ReplayError::Journal(JournalError::Io(_)))
    ));

    assert_eq!(fs::read(&path).unwrap(), original);

    let recovered = JournaledRegistry::recover(&path).unwrap();

    assert_eq!(recovered.last_sequence(), 1);
}
