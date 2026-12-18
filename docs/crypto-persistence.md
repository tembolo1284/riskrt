# Crypto Risk Persistence and Recovery

## Overview

The crypto risk persistence subsystem provides an append-only,
versioned journal for approval lifecycle transitions.

Its objective is to preserve risk reservations, single-use
consumption state, duplicate protection and portfolio version
watermarks across process restarts.

The initial implementation is dependency-free.

## Components

| Module | Responsibility |
|--------|----------------|
| event | Persistable approval lifecycle transitions |
| codec | Versioned binary serialization |
| journal | Framing, checksums and synchronized append |
| replay | Deterministic state reconstruction |
| risk_journal_inspect | Read-only journal inspection |

## Journal Genesis

Every journal begins with a genesis event establishing:

- Portfolio identity.
- Registry capacity.

The genesis event must be the first event and may not occur
again in the journal.

An incomplete journal without a valid genesis event fails
recovery.

Journal creation never overwrites an existing file.

## Journal Format

```text
File header:
    RRTJ0001

Frame:
    payload_length: u32 little-endian
    payload:         encoded RiskRecord
    checksum:        CRC32 little-endian

Payload:
    version:         u8
    sequence:        u64 little-endian
    event_tag:       u8
    event_fields:    version-specific binary representation
```

The maximum payload size is 16 KiB.

Strings have a maximum encoded length of 128 bytes.

Sequence numbers begin at one and increase contiguously.

All monetary and quantity fields retain integer representations.

## Event Types

| Event | Meaning |
|-------|---------|
| Opened | Establish portfolio scope and capacity |
| Reserved | Record accepted risk assessment and reservation |
| Consumed | Record single-use approval consumption |
| Cancelled | Release an unconsumed approval |
| Expired | Release an expired unconsumed approval |
| Reconciled | Release a consumed approval after terminal evidence |

Events preserve the inputs needed to reconstruct the registry.

Final registry state is not trusted merely because it was
serialized previously.

Replay applies the original registry validation rules to
each event in sequence.

## Commit Protocol

Every mutation follows the sequence below:

```text
Published registry
        |
        v
Clone candidate registry
        |
        v
Validate and apply event
        |
        +---- rejection: discard candidate
        |
        v
Encode and append event
        |
        v
Synchronize journal
        |
        +---- I/O failure: poison writer
        |
        v
Publish candidate registry
```

A failed risk or lifecycle validation does not append an event.

A failed journal append or synchronization does not publish
the candidate registry.

Following an uncertain I/O failure, no additional state
transitions are permitted through the poisoned writer.

## Recovery

Recovery reconstructs registry state from the genesis event.

Every following record is checked for:

- Valid frame length.
- Complete payload and checksum.
- Matching CRC32.
- Supported codec version.
- Contiguous sequence number.
- Valid event encoding.
- Valid semantic registry transition.

Recovery fails closed on structural or semantic errors.

Incomplete trailing records are not automatically removed.

The caller must investigate journal damage before allowing
additional risk activity.

## Uncertain Synchronization

A failed synchronization call does not prove that the record
was absent from durable storage.

The complete event might still be visible during recovery.

Consequently, callers must not interpret a failed commit as
proof that the lifecycle transition never happened.

The writer is poisoned and must stop.

Recovery determines which complete valid records are present.

Additional operational reconciliation is required where the
execution outcome remains uncertain.

## Consumed Approvals

A consumed approval retains portfolio reservations even if:

- Its original approval lifetime has expired.
- The process restarts.
- A local prepared order is lost.
- No terminal execution outcome has yet been established.

Terminal execution evidence and a newer reconciled snapshot
are required before releasing the reservation.

## Read-Only Inspection

Run inspection against a stopped or quiescent journal:

```bash
cargo run \
    --offline \
    -p riskrt-crypto \
    --example risk_journal_inspect \
    -- /path/to/approval.riskj
```

Inspection opens the journal read-only.

It performs the same structural and semantic replay validation
as recovery without providing a mutation interface.

## Single-Writer Ownership

Exactly one owner may recover and mutate a journal at a time.

The initial implementation does not acquire OS-level file
locks or implement distributed ownership.

File-length checks detect some external modifications,
but do not provide mutual exclusion.

Deployment must ensure exclusive ownership before opening
a journal for mutation.

## Durability Scope

New journal creation synchronizes the file and, on Unix,
its parent directory entry.

Successful appends synchronize the file.

The intended initial deployment environment is Linux.

Non-Unix directory-entry durability requires further
platform-specific work.

Durability also depends on the underlying filesystem,
storage device and operating system honoring synchronization.

CRC32 detects accidental corruption.

It does not authenticate records or prevent malicious
modification.

Contiguous sequences cannot independently detect removal
of a complete suffix of valid journal records.

Authenticated records, independent checkpoints and durable
replication remain future work.

## Performance

The current implementation clones the bounded registry before
validating each proposed mutation.

This makes the publication rule straightforward and keeps
rejected transitions isolated from published state.

The cost grows with retained approval history.

The persistence path is currently intended for controlled
crypto execution, not ultra-low-latency order matching.

Future optimization should introduce a prepared transition
representation and avoid copying historical approval records.

## Validation

```bash
cargo test \
    --offline \
    -p riskrt-crypto \
    -- --nocapture
```

Tests cover:

- Binary event round trips.
- Unsupported formats.
- Reservation recovery.
- Consumed approval recovery.
- Terminal reconciliation recovery.
- Duplicate protection.
- Snapshot watermark recovery.
- Invalid transition rejection.
- Partial frame rejection.
- Checksum corruption.
- Duplicate sequence rejection.
- Simulated write failure.
- Simulated synchronization failure.
- Read-only inspection.
- External file modification.
- Missing genesis.
- Semantically invalid complete records.

Simulated I/O failures validate the application error-handling
paths. They do not constitute a physical power-loss test.

## Operational Restrictions

This subsystem provides durable local risk lifecycle state.

It does not yet provide:

- Authenticated remote risk authority.
- Cross-process approval consumption.
- Automatic recovery from journal corruption.
- Compaction or durable historical tombstone retention
  beyond the configured registry capacity.
- Journal replication.
- Independent verification of exchange terminal outcomes.
- Multi-order reservation accounting.

The journal must not be treated as sufficient, by itself,
to authorize live trading.
