# Durable Paper Spot Portfolio Accounting

## Purpose

The durable spot portfolio ledger provides persistent,
deterministic accounting for USD-quoted cryptocurrency
paper trading.

It is part of riskrt's portfolio accounting infrastructure
and complements the existing crypto pre-trade approval
and reservation registry.

The initial supported products are BTC-USD, ETH-USD,
and SOL-USD.

## Scope

The ledger currently supports:

- Paper trading account scope.
- Exact fixed-point USD accounting.
- Exact cryptocurrency inventory accounting.
- One active order per ledger scope.
- Cash and inventory reservations.
- Partial and complete fills.
- USD-denominated execution fees.
- Terminal reconciliation.
- Duplicate execution protection.
- Durable restart recovery.
- Read-only inspection.
- Persistent reconciliation-required state.

Live account admission is deliberately rejected.

## Ownership

The ledger scope contains:

- Environment.
- Venue.
- Account identifier.
- Portfolio identifier.

The journal owns one immutable scope.

Recovery requires an expected scope supplied by the
caller.

One exclusive writer may own a journal at a time.

The ownership mechanism uses native filesystem locks.

It is not distributed fencing, a distributed lock
service, or protection against applications that bypass
the locking protocol.

## Accounting precision

USD balances and fees are represented using 18 decimal
places.

Base asset inventory is represented in the exact base
atom scale specified by the product metadata.

Risk-facing balances are conservatively converted:

- Available cash is rounded down to USD cents.
- Total inventory exposure is rounded up to lots.
- Available inventory is rounded down to lots.

No floating-point arithmetic participates in accounting.

## Journal format

The journal has the following magic:

    RRTL0001

Each record contains:

    u32 payload length
    u64 sequence number
    u8 event discriminator
    event-specific fields
    u32 CRC32

Integer fields use explicit little-endian encoding.

The sequence number is included in the checksummed
payload.

The maximum record payload is 4096 bytes.

Strings are length-prefixed and bounded.

CRC32 detects accidental corruption. It does not
authenticate a journal or protect it against a malicious
writer capable of recomputing checksums.

## Event types

### Genesis

Establishes the opening account scope, product metadata,
settled cash, inventory, and history capacity.

Exactly one genesis event must exist.

Genesis is always the first event.

### Reserve

Establishes the paper order hold and immutable order
correlations.

The order's approval identifier is a correlation field.

The ledger does not independently verify that an approval
has been issued by the risk approval registry.

### Fill

Applies an exact execution quantity, execution price,
quote amount, and USD fee.

A successful fill updates cash, inventory, cumulative
execution quantities, and the remaining reservation.

Duplicate execution identifiers with identical evidence
return the original receipt without appending an event.

Conflicting execution evidence requires reconciliation.

### Terminal

Reconciles the order against its cumulative applied
execution evidence.

A terminal transition releases the unused reservation.

Previously booked fills are not reversed simply because
the remainder of an order was cancelled.

### Halt

Persists the reconciliation-required state.

A halt does not itself change cash, inventory, or the
accounting version.

A halt does advance the journal sequence number.

The current halt format records the first rejection
category, not the rejected raw evidence.

An external audit and reconciliation system remains
responsible for retaining and investigating the evidence.

There is no automatic halt-clear operation.

## Durable transaction boundary

Each mutation follows this process:

1. Clone the current ledger into a candidate state.
2. Apply the accounting operation to the candidate.
3. Validate the candidate's invariants.
4. Encode the event.
5. Append a checksummed record.
6. Synchronize the journal.
7. Publish the candidate as the current in-memory state.
8. Acknowledge the successful operation.

If an append fails, the running writer is poisoned.

The caller must recover before attempting additional
mutations.

A caller cannot infer that a failed synchronization means
the event is absent. The recorded event might have reached
persistent storage.

Successful recovery establishes the available local
accounting history.

## Rejected evidence

An invalid ordinary admission request may be rejected
without changing the journal.

An accounting evidence conflict may set the ledger's
reconciliation-required flag.

That transition is persisted as a Halt event before the
rejection is returned.

Restarting the process cannot clear a durably committed
reconciliation halt.

New order admission remains blocked while reconciliation
is required.

## Replay

Recovery verifies:

- Journal magic.
- Bounded record lengths.
- Record checksums.
- Consecutive sequence numbers.
- Genesis placement.
- Event decoding.
- Accounting invariants.
- Accounting version advancement.
- Reconciliation halt consistency.
- Expected account scope.

A duplicate event physically appended to the journal is
not canonical.

Legitimate duplicate submissions are resolved using
historical receipts without another append.

Incomplete trailing records are rejected.

Recovery does not silently truncate or repair a damaged
journal.

## Demonstration

The synthetic scenario begins with $100.00 in settled USD.

The first order reserves:

- 0.001 BTC at $50,000 per BTC.
- $50.00 maximum principal.
- $0.50 maximum USD fee.

The total initial hold is $50.50.

A partial fill purchases 0.0004 BTC for $20.00 and incurs
a $0.20 fee.

The resulting settled cash is $79.80.

The remaining hold is $30.30.

Available cash is $49.50.

Cancellation of the remainder releases the unused hold.

After terminal reconciliation:

- Settled cash: $79.80.
- Available cash: $79.80.
- BTC inventory: 0.0004 BTC.
- Remaining hold: $0.00.

A second synthetic order can then reserve $50.50.

Available cash becomes $29.30.

This demonstrates local paper accounting and recovery,
not real-world settlement or live execution readiness.

## Integration responsibilities

### Dirac

Produces strategy proposals and supporting analytical
evidence.

Dirac does not own portfolio accounting.

### Pauli

Owns normalized execution intent, execution lifecycle,
external execution evidence, and transport.

Pauli must supply appropriately correlated execution
and terminal reconciliation evidence.

### riskrt

Owns pre-trade risk assessment, approval state, and the
local authoritative portfolio accounting model.

The current portfolio journal is distinct from the
existing risk approval journal.

A subsequent coordinator must establish a consistent
transaction boundary between these components.

### Planck

Provides authoritative matching results for the
controlled paper trading environment.

### Maxwell

Provides validated market data and feed recovery.

Ledger state alone does not establish market data
freshness.

### Ferrumdesk

Consumes portfolio, execution, and risk views.

It must not directly modify the ledger's journal.

### ferrumquant and cuPricer

Provide valuation and risk calculation capabilities.

They do not own execution accounting.

### Ferrumlog

Consumes audit and operational evidence downstream.

It is not the authoritative accounting journal.

### Faraday

Exercises integration scenarios, process restarts,
duplicate evidence, persistence, and failure recovery.

## Current limitations

- Paper trading only.
- Single active order per ledger scope.
- Spot instruments only.
- USD-denominated execution fees.
- No partial fee reconciliation independent of fills.
- No derivatives margin or collateral accounting.
- No distributed ownership or fencing.
- No cryptographically authenticated execution evidence.
- No automatic journal repair.
- No accounting history compaction.
- No atomic transaction across the existing approval
  journal and the new portfolio journal.
- No production power-loss certification.

The implementation uses a clone-based candidate state.
This favors correctness and simplicity in the initial
paper integration. Large-scale operation will require
measurement and a more efficient transactional design.

Writable journal operation currently targets Unix
systems with directory synchronization.

Filesystem durability guarantees depend on the
underlying filesystem, operating system, and storage.

## Validation

Run:

    cargo fmt -p riskrt-crypto

    cargo test --offline --locked -p riskrt-crypto \
        --test durable_spot_ledger -- --nocapture

    cargo run --offline --locked -p riskrt-crypto \
        --example durable_spot_ledger

Then run the complete crypto integration checks:

    ./scripts/check-crypto.sh --offline

    ./build.sh check

No live trading credentials are required.
