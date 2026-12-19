use std::collections::BTreeMap;

use std::fs::{self, File};

use std::io::Write;

use std::path::{Path, PathBuf};

use std::process::Command;

use std::sync::{Mutex, MutexGuard};

use std::sync::atomic::{AtomicU64, Ordering};

use riskrt_crypto::{Asset, AssetState, Policy, ProductLimits, Side, Snapshot, SpotOrder, Units};

use riskrt_crypto::approval::{ApprovalRequest, ApprovalState};

use riskrt_crypto::event::RiskEvent;

use riskrt_crypto::journal::JournalError;

use riskrt_crypto::replay::{JournaledRegistry, ReplayError, inspect_journal};

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

const NOW: u64 = 1_000;

const PROBE_MODE: &str = "RISKRT_JOURNAL_LOCK_PROBE_MODE";

const PROBE_PATH: &str = "RISKRT_JOURNAL_LOCK_PROBE_PATH";

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// Prevent independent test cases from interfering with
/// journal ownership through concurrent subprocess creation.
///
/// This mutex exists only in the test executable.
/// Production riskrt journal ownership continues to be
/// enforced by operating-system file locks.
static TEST_SERIALIZER: Mutex<()> = Mutex::new(());

fn test_guard() -> MutexGuard<'static, ()> {
    // The mutex protects test scheduling rather than
    // mutable application state. Recovering a poisoned
    // guard lets subsequent tests report their own results.

    TEST_SERIALIZER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);

            let directory =
                std::env::temp_dir().join(format!("riskrt-ownership-{}-{id}", std::process::id(),));

            match fs::create_dir(&directory) {
                Ok(()) => return Self(directory),

                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }

                Err(error) => {
                    panic!("could not create scratch directory: {error}");
                }
            }
        }
    }

    fn path(&self) -> PathBuf {
        self.0.join("approval.riskj")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn assert_writer_blocked(path: &Path) {
    assert!(matches!(
        JournaledRegistry::recover(path),
        Err(ReplayError::Journal(JournalError::LockBusy))
    ));
}

fn assert_inspector_blocked(path: &Path) {
    assert!(matches!(
        inspect_journal(path),
        Err(ReplayError::Journal(JournalError::LockBusy))
    ));
}

fn run_child_probe(path: &Path, mode: &str) {
    let executable = std::env::current_exe().unwrap();

    let output = Command::new(executable)
        .args(["--exact", "journal_lock_child_probe", "--nocapture"])
        .env(PROBE_MODE, mode)
        .env(PROBE_PATH, path)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "child process failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );

    assert!(
        String::from_utf8_lossy(&output.stdout).contains("riskrt lock probe passed"),
        "child probe did not execute"
    );
}

/// Invoked separately by the parent tests.
///
/// During an ordinary test suite run, no probe environment
/// exists and this test returns immediately.
#[test]
fn journal_lock_child_probe() {
    let Some(mode) = std::env::var_os(PROBE_MODE) else {
        return;
    };

    let path = PathBuf::from(std::env::var_os(PROBE_PATH).unwrap());

    // This mutex belongs to the independent child process
    // and is distinct from the parent's mutex.

    let _guard = test_guard();

    match mode.to_str().unwrap() {
        "blocked" => {
            assert_writer_blocked(&path);

            assert_inspector_blocked(&path);

            println!("riskrt lock probe passed");
        }

        "exit-with-lock" => {
            let owner = JournaledRegistry::recover(&path).unwrap();

            assert_eq!(owner.last_sequence(), 1);

            assert_writer_blocked(&path);

            println!("riskrt lock probe passed");

            std::io::stdout().flush().unwrap();

            // Terminate without running Rust destructors.
            // The operating system must release ownership.

            std::process::exit(0);
        }

        other => {
            panic!("unsupported probe mode: {other}");
        }
    }
}

#[test]
fn second_writer_cannot_recover_owned_journal() {
    let _guard = test_guard();

    let scratch = Scratch::new();

    let path = scratch.path();

    let first = JournaledRegistry::create(&path, PORTFOLIO, 32).unwrap();

    assert_eq!(first.last_sequence(), 1);

    assert_writer_blocked(&path);

    assert_inspector_blocked(&path);

    drop(first);

    let second = JournaledRegistry::recover(&path).unwrap();

    assert_eq!(second.last_sequence(), 1);

    assert!(!second.registry().is_busy());
}

#[test]
fn independent_process_cannot_acquire_owned_journal() {
    let _guard = test_guard();

    let scratch = Scratch::new();

    let path = scratch.path();

    let first = JournaledRegistry::create(&path, PORTFOLIO, 32).unwrap();

    run_child_probe(&path, "blocked");

    assert_eq!(first.last_sequence(), 1);

    drop(first);

    let recovered = JournaledRegistry::recover(&path).unwrap();

    assert_eq!(recovered.last_sequence(), 1);
}

#[test]
fn process_exit_releases_journal_ownership() {
    let _guard = test_guard();

    let scratch = Scratch::new();

    let path = scratch.path();

    {
        let _first = JournaledRegistry::create(&path, PORTFOLIO, 32).unwrap();
    }

    run_child_probe(&path, "exit-with-lock");

    // The child exited without dropping its Rust registry.
    // The kernel must nevertheless release file ownership.

    let recovered = JournaledRegistry::recover(&path).unwrap();

    assert_eq!(recovered.last_sequence(), 1);

    assert!(!recovered.is_poisoned());
}

#[test]
fn shared_readers_block_writer_but_allow_inspection() {
    let _guard = test_guard();

    let scratch = Scratch::new();

    let path = scratch.path();

    {
        let _owner = JournaledRegistry::create(&path, PORTFOLIO, 32).unwrap();
    }

    let first_reader = File::open(&path).unwrap();

    first_reader.try_lock_shared().unwrap();

    let second_reader = File::open(&path).unwrap();

    second_reader.try_lock_shared().unwrap();

    assert_writer_blocked(&path);

    let inspection = inspect_journal(&path).unwrap();

    assert_eq!(inspection.last_sequence(), 1);

    drop(first_reader);

    // The remaining reader still prevents writer recovery.

    assert_writer_blocked(&path);

    drop(second_reader);

    let recovered = JournaledRegistry::recover(&path).unwrap();

    assert_eq!(recovered.last_sequence(), 1);
}

#[cfg(unix)]
#[test]
fn hard_link_alias_cannot_bypass_journal_ownership() {
    let _guard = test_guard();

    let scratch = Scratch::new();

    let path = scratch.path();

    let alias = scratch.0.join("alias.riskj");

    let owner = JournaledRegistry::create(&path, PORTFOLIO, 32).unwrap();

    fs::hard_link(&path, &alias).unwrap();

    // Both names reference the same underlying file.

    assert_writer_blocked(&alias);

    assert_inspector_blocked(&alias);

    drop(owner);

    let recovered = JournaledRegistry::recover(&alias).unwrap();

    assert_eq!(recovered.last_sequence(), 1);
}

#[test]
fn structured_status_matches_independent_recovery() {
    let _guard = test_guard();

    let scratch = Scratch::new();

    let path = scratch.path();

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

    let order = SpotOrder {
        portfolio_id: PORTFOLIO.to_owned(),

        asset: Asset::Btc,

        side: Side::Buy,

        units,

        lots: 10_000,

        limit_ticks: 9_000_000,
    };

    let fingerprint = "a".repeat(64);

    let request = ApprovalRequest {
        approval_id: "approval-1".to_owned(),

        client_order_id: "order-1".to_owned(),

        proposal_id: "proposal-1".to_owned(),

        leg_id: "spot-leg".to_owned(),

        fingerprint: fingerprint.clone(),

        requested_expires_at: NOW + 30,
    };

    let mut owner = JournaledRegistry::create(&path, PORTFOLIO, 32).unwrap();

    let initial = owner.status();

    assert_eq!(initial.last_sequence, 1);

    assert_eq!(initial.historical_approvals, 0);

    assert_eq!(initial.remaining_registry_capacity(), 32);

    assert!(!initial.is_busy());

    owner
        .commit(RiskEvent::Reserved {
            policy: policy.clone(),

            snapshot: snapshot.clone(),

            request,

            order,

            now: NOW,
        })
        .unwrap();

    let reserved = owner.status();

    assert_eq!(reserved.last_sequence, 2);

    assert!(reserved.is_busy());

    assert_eq!(reserved.latest_policy_version, Some(1));

    assert_eq!(reserved.latest_snapshot_version, Some(1));

    let approval = reserved.active_approval.as_ref().unwrap();

    assert_eq!(approval.state(), ApprovalState::Reserved);

    assert_eq!(approval.reservation().reserved_usd_cents(), 909);

    owner
        .commit(RiskEvent::Consumed {
            approval_id: "approval-1".to_owned(),

            fingerprint,

            policy,

            snapshot,

            now: NOW + 1,
        })
        .unwrap();

    let consumed = owner.status();

    assert_eq!(consumed.last_sequence, 3);

    assert_eq!(consumed.historical_approvals, 1);

    assert_eq!(consumed.remaining_registry_capacity(), 31);

    assert!(!consumed.poisoned);

    assert!(consumed.is_busy());

    let approval = consumed.active_approval.as_ref().unwrap();

    assert_eq!(approval.state(), ApprovalState::Consumed { at: NOW + 1 });

    assert_eq!(approval.reservation().reserved_usd_cents(), 909);

    drop(owner);

    let inspection = inspect_journal(&path).unwrap();

    let recovered = inspection.status();

    assert_eq!(recovered, consumed);
}
