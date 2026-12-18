use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use std::sync::atomic::{AtomicU64, Ordering};

use riskrt_crypto::{Asset, AssetState, Policy, ProductLimits, Side, Snapshot, SpotOrder, Units};

use riskrt_crypto::approval::{ApprovalRequest, ApprovalState};

use riskrt_crypto::codec::encode_record;

use riskrt_crypto::event::{EventError, RiskEvent, RiskRecord};

use riskrt_crypto::journal::{JOURNAL_MAGIC, JournalError};

use riskrt_crypto::replay::{JournaledRegistry, ReplayError, inspect_journal};

const NOW: u64 = 1_000;

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);

            let directory =
                std::env::temp_dir().join(format!("riskrt-integrity-{}-{id}", std::process::id(),));

            match fs::create_dir(&directory) {
                Ok(()) => return Self(directory),

                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }

                Err(error) => {
                    panic!("could not create directory: {error}");
                }
            }
        }
    }

    fn path(&self) -> PathBuf {
        self.0.join("integrity.riskj")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn reservation() -> RiskEvent {
    let units = Units {
        quantity_atoms: 1,

        quantity_scale: 8,

        price_atoms: 1,

        price_scale: 2,
    };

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
                units,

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
                units,

                position_lots: 0,

                available_lots: 0,

                mark_ticks: 9_000_000,

                mark_observed_at: NOW,
            },
        )]),
    };

    let request = ApprovalRequest {
        approval_id: "approval-1".to_owned(),

        client_order_id: "order-1".to_owned(),

        proposal_id: "proposal-1".to_owned(),

        leg_id: "spot-leg".to_owned(),

        fingerprint: "a".repeat(64),

        requested_expires_at: NOW + 30,
    };

    let order = SpotOrder {
        portfolio_id: PORTFOLIO.to_owned(),

        asset: Asset::Btc,

        side: Side::Buy,

        units,

        lots: 10_000,

        limit_ticks: 9_000_000,
    };

    RiskEvent::Reserved {
        policy,

        snapshot,

        request,

        order,

        now: NOW,
    }
}

/// Independent test helper for constructing a structurally
/// valid frame whose event may be semantically invalid.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;

    for byte in bytes {
        crc ^= u32::from(*byte);

        for _ in 0..8 {
            if crc & 1 == 1 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }

    !crc
}

#[test]
fn inspection_reconstructs_state_without_modification() {
    let scratch = Scratch::new();

    let path = scratch.path();

    {
        let mut durable = JournaledRegistry::create(&path, PORTFOLIO, 32).unwrap();

        durable.commit(reservation()).unwrap();
    }

    let before = fs::read(&path).unwrap();

    let inspection = inspect_journal(&path).unwrap();

    assert_eq!(inspection.last_sequence(), 2);

    assert_eq!(
        inspection.registry().active().unwrap().state(),
        ApprovalState::Reserved
    );

    assert_eq!(
        inspection
            .registry()
            .active_reservation()
            .unwrap()
            .reserved_usd_cents(),
        909
    );

    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn external_modification_poisons_writer_without_publishing() {
    let scratch = Scratch::new();

    let path = scratch.path();

    let mut durable = JournaledRegistry::create(&path, PORTFOLIO, 32).unwrap();

    // Simulate an external process modifying the file.
    // This must not happen during normal operation.

    {
        let mut external = OpenOptions::new().append(true).open(&path).unwrap();

        external.write_all(&[0]).unwrap();

        external.sync_all().unwrap();
    }

    let result = durable.commit(reservation());

    assert!(matches!(
        result,
        Err(ReplayError::Journal(JournalError::ExternalModification))
    ));

    assert!(durable.is_poisoned());

    assert_eq!(durable.last_sequence(), 1);

    assert!(durable.registry().is_empty());

    assert!(matches!(
        durable.commit(reservation()),
        Err(ReplayError::Journal(JournalError::Poisoned))
    ));

    drop(durable);

    assert!(matches!(
        JournaledRegistry::recover(&path),
        Err(ReplayError::Journal(JournalError::TruncatedFrame))
    ));
}

#[test]
fn recovery_rejects_semantically_invalid_complete_record() {
    let scratch = Scratch::new();

    let path = scratch.path();

    {
        let _durable = JournaledRegistry::create(&path, PORTFOLIO, 32).unwrap();
    }

    // The second genesis event has a correct sequence
    // number and a correct checksum, but violates the
    // registry's event semantics.

    let invalid = RiskRecord {
        sequence: 2,

        event: RiskEvent::Opened {
            portfolio_id: PORTFOLIO.to_owned(),

            capacity: 32,
        },
    };

    let payload = encode_record(&invalid).unwrap();

    let length = payload.len() as u32;

    let checksum = crc32(&payload);

    {
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();

        file.write_all(&length.to_le_bytes()).unwrap();

        file.write_all(&payload).unwrap();

        file.write_all(&checksum.to_le_bytes()).unwrap();

        file.sync_all().unwrap();
    }

    let before = fs::read(&path).unwrap();

    assert!(matches!(
        JournaledRegistry::recover(&path),
        Err(ReplayError::Event(EventError::UnexpectedGenesis))
    ));

    assert!(matches!(
        inspect_journal(&path),
        Err(ReplayError::Event(EventError::UnexpectedGenesis))
    ));

    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn journal_without_genesis_fails_closed() {
    let scratch = Scratch::new();

    let path = scratch.path();

    // A crash during initial journal creation could
    // leave only a valid file header.

    fs::write(&path, JOURNAL_MAGIC).unwrap();

    assert!(matches!(
        JournaledRegistry::recover(&path),
        Err(ReplayError::MissingGenesis)
    ));

    assert!(matches!(
        inspect_journal(&path),
        Err(ReplayError::MissingGenesis)
    ));

    assert_eq!(fs::read(&path).unwrap(), JOURNAL_MAGIC.to_vec());
}
