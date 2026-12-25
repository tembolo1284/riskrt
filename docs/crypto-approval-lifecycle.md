# Stateful Crypto Approval Lifecycle

For paired paper approvals see [leg consumption](package-consumption.md).
Use the full journal sequence as the recovery floor after leg activity.

## Overview

The stateful crypto approval subsystem extends the deterministic
riskrt spot risk engine with reservation management, approval
consumption and terminal reconciliation.

The existing stateless review interface remains available for
offline contract tests.

The stateful coordinator introduces stronger local lifecycle
controls but does not yet provide authenticated live execution
authority.

See `crypto-pretrade.md` for numeric conventions, portfolio
evidence requirements and the original spot risk implementation.

## Components

| Component | Responsibility |
|-----------|----------------|
| riskrt-crypto::approval | Approval identity and lifecycle metadata |
| riskrt-crypto::reservation | Cash, inventory and exposure reservations |
| riskrt-crypto::registry | Single-owner bounded approval registry |
| riskrt-pauli::stateful | Immutable intent integration and preparation |

## Ownership

Each ApprovalRegistry covers one portfolio.

The registry is single-owner and requires exclusive mutable
access for state transitions.

The StatefulReviewer owns the registry and exposes read-only
inspection of approval records and active reservations.

This matches the deterministic single-owner design used
throughout the Ferrum trading infrastructure.

## Concurrency Policy

The initial stateful implementation allows at most one
active approval reservation per portfolio.

This is intentionally conservative.

It prevents multiple orders from consuming the same available
cash, inventory or risk capacity before working-order and
partial-fill exposure accounting has been introduced.

The reservation remains active during both the Reserved
and Consumed states.

## Approval Identity

Every approval binds:

- Approval identifier.
- Client order identifier.
- Proposal identifier.
- Leg identifier.
- Original Pauli intent fingerprint.
- Normalized economic order.
- Risk policy version.
- Portfolio snapshot version.
- Assessment timestamp.
- Exclusive expiry timestamp.

The fingerprint originates from Pauli's immutable OrderIntent.

riskrt does not reproduce Pauli's cryptographic hashing
algorithm.

The registry rejects duplicate identifiers, fingerprints
and proposal-leg pairs within its retained history.

## Lifecycle

```text
                   successful risk assessment
                              |
                              v
                          Reserved
                              |
           +------------------+------------------+
           |                  |                  |
           v                  v                  v
       Cancelled           Expired            Consumed
       before use         before use              |
           |                  |                   |
           v                  v                   v
        Released           Released        Terminal evidence
                                                  |
                                                  v
                                          Newer reconciled
                                          portfolio snapshot
                                                  |
                                                  v
                                             Reconciled
                                                  |
                                                  v
                                               Released
```

Cancelled-before-consume, expired-before-consume and reconciled
records remain in the registry as duplicate-protection
tombstones.

## Reservation

Reservation consists of a fresh deterministic risk assessment
and recording its associated resource commitments.

The registry performs the assessment itself.

The caller cannot supply an arbitrary successful Assessment
to create a reservation.

For a purchase, the reservation records:

- Required USD including the configured fee buffer.
- Potential additional inventory.
- Projected asset exposure.
- Projected aggregate portfolio exposure.

For a sale, the reservation records available settled inventory
committed to the sale.

The entire portfolio is unavailable for another approval
while an active reservation exists.

## Stateful Pauli Preparation

The StatefulReviewer performs the following sequence:

1. Validate the trusted review context.
2. Normalize the immutable Pauli order intent.
3. Assess risk and create a reservation.
4. Resolve the existing reservation during preparation.
5. Compare the original fingerprint.
6. Compare normalized economic fields.
7. Construct a temporary internal Pauli RiskApproval.
8. Apply Pauli's independent execution limits.
9. Consume the registry approval exactly once.
10. Return the locally prepared order.

If Pauli's execution preparation rejects the order,
the reservation remains unconsumed.

If registry consumption fails, the locally prepared order
is discarded.

The temporary Pauli RiskApproval is not returned through
the stateful interface.

## Consumption

Consumption is the local transition that prevents an approval
from being used twice through the stateful coordinator.

It requires:

- A currently reserved approval.
- An exact matching fingerprint.
- An unexpired approval.
- Identical policy and snapshot evidence.
- Successful revalidation of the risk assessment.
- Successful local Pauli execution preparation.

The consumed state does not prove that the execution venue
received the order.

It establishes that the approval must no longer be reused
and that the reserved risk capacity cannot yet be released.

## Expiry

Approval validity is bounded by the earliest of:

- Requested approval lifetime.
- Proposal validity deadline.
- Risk evidence validity deadline.

An expired unconsumed reservation may be released.

A consumed reservation must not be released solely because
the approval has expired.

Execution uncertainty may remain after the original
approval validity window has ended.

## Policy and Snapshot Versions

Accepted policy and snapshot versions are retained as
local version watermarks.

Older versions are rejected.

Different content using the same version is rejected.

Consumption requires the supplied current policy and
snapshot to agree exactly with the evidence used during
reservation.

The caller remains responsible for obtaining genuinely
current trusted evidence.

The registry does not independently collect exchange
balances or market observations.

## Terminal Reconciliation

A consumed approval may be released only after the caller
establishes terminal execution evidence corresponding to
the exact order identity and fingerprint.

Supported terminal classifications include:

- Filled.
- Cancelled.
- Rejected.
- Expired.
- Confirmed not submitted.

Uncertain submission is not a terminal classification.

The replacement portfolio snapshot must:

- Belong to the same portfolio.
- Be complete and idle.
- Have a strictly newer version.
- Be observed after the terminal outcome.
- Be sufficiently recent.

After reconciliation, the replacement snapshot becomes
the new portfolio version watermark.

This prevents reuse of the original pre-execution cash
and inventory evidence.

TerminalEvidence is currently a trusted-caller contract.
The adapter does not independently authenticate or verify
the asserted venue outcome.

## Failure Handling

The stateful coordinator fails closed on:

- Risk assessment rejection.
- Unsupported product or order instruction.
- Multi-leg proposal classification.
- Incorrect proposal or leg identity.
- Incorrect order fingerprint.
- Expired approval.
- Changed risk evidence.
- Duplicate approval or consumption.
- Active portfolio reservation.
- Stale portfolio snapshot.
- Clock regression.
- Invalid terminal reconciliation evidence.
- Registry capacity exhaustion.

Failed validation does not intentionally create new
reservations or release existing active reservations.

## Registry Capacity

Historical records are retained in a bounded registry.

Terminal records are not automatically deleted.

When the configured record capacity is exhausted,
new reservations are rejected.

This preserves local duplicate protection rather than
silently evicting historical approval identities.

Durable tombstone storage and controlled retention will
be addressed in the persistence phase.

## Validation

From the riskrt repository root:

```bash
cargo test \
    --offline \
    -p riskrt-crypto
```

Validate the Pauli integration workspace:

```bash
cargo fmt \
    --manifest-path integrations/pauli/Cargo.toml

cargo test \
    --offline \
    --manifest-path integrations/pauli/Cargo.toml \
    --all-targets
```

Run the stateful demonstration:

```bash
cargo run \
    --offline \
    --manifest-path integrations/pauli/Cargo.toml \
    --example stateful_approval
```

The demonstration reserves a hypothetical nine-dollar BTC
order against a synthetic ten-dollar portfolio, consumes
the approval through Pauli preparation and establishes a
synthetic terminal fill.

A second order is rejected while the first reservation is
active.

After synthetic reconciliation, reuse of the original
snapshot is rejected and insufficient remaining cash
prevents the second order from being approved.

No order is transmitted.

## Remaining Limitations

The stateful implementation is deliberately offline.

The following capabilities remain outstanding:

- Durable approval and reservation records.
- Restart recovery of consumed and reserved approvals.
- Authenticated risk service boundaries.
- Trusted current-policy and snapshot collection.
- Integration with Pauli's actual submission lifecycle.
- Verified terminal evidence from venue reconciliation.
- Cross-process single-use enforcement.
- Working-order exposure.
- Partial-fill exposure and reservation reduction.
- Multiple simultaneous reservations.
- Futures margin and liquidation risk.
- Multi-leg proposal and hedge coordination.

The existing stateless approval API is not a substitute
for the stateful lifecycle.

Returning a locally prepared order does not authorize
actual order submission.

Live execution must remain disabled until durable state,
authenticated approval consumption and verified execution
reconciliation are connected.

## Next Development Phase

The next phase introduces durable risk lifecycle records,
journal validation and deterministic restart recovery.

The system must be able to establish whether an approval
was reserved, consumed, cancelled or reconciled before
allowing further activity following a process restart.
