# Pauli and riskrt Integration Contract

## Purpose

riskrt is the independent pre-trade risk authority in the
Ferrum crypto trading architecture.

Pauli remains responsible for execution preparation,
submission, order lifecycle management, reconciliation
and execution recovery.

The projects intentionally maintain distinct responsibilities.

## Architecture

```text
Dirac
  |
  | Strategy proposal
  v
Pauli immutable OrderIntent
  |
  | Exact financial and execution identity
  v
riskrt durable review coordinator
  |
  | Risk assessment
  | Cash and inventory reservation
  | Durable approval consumption
  v
Pauli execution preparation
  |
  | Future authenticated submission gate
  v
Execution venue
  |
  | Execution and terminal evidence
  v
Pauli reconciliation
  |
  | Reconciled portfolio snapshot
  v
riskrt reservation release
```

The implemented integration is offline.

The authenticated live submission gate remains future work.

## Supported Instruments

The current risk implementation supports:

- BTC-USD spot.
- ETH-USD spot.
- SOL-USD spot.

Each product requires explicit risk policy configuration.

The current intent adapter supports the coinbase-spot
destination and standalone post-only GTC limit orders.

Futures, perpetuals, options and multi-leg execution
are not yet supported.

## Integration Workspaces

The core risk implementation resides in:

```text
riskrt/crates/riskrt-crypto
```

The Pauli-specific adapter resides in:

```text
riskrt/integrations/pauli
```

The integration workspace depends on:

- riskrt-crypto
- pauli-core
- pauli-intent

The fixed-income riskrt workspace does not depend on Pauli.

## Integration Interfaces

Three offline integration paths are available.

### Stateless

```text
riskrt_pauli::review_offline
```

Provides deterministic assessment and fingerprint-bound
offline approval.

It is retained for contract testing.

It does not enforce reservations or single-use consumption.

### Stateful In-Memory

```text
riskrt_pauli::stateful::StatefulReviewer
```

Provides reservation, single-use consumption and terminal
reconciliation in process memory.

It does not survive process restarts.

### Durable Stateful

```text
riskrt_pauli::durable::DurableReviewer
```

This is the preferred interface for further durable offline
integration with Pauli.

Public operations include:

- create
- recover
- reserve
- prepare_and_consume
- cancel_unconsumed
- expire_unconsumed
- reconcile
- registry
- last_sequence
- is_poisoned

## Establishing the Coordinator

Create a new portfolio journal only during initialization.

```rust
let reviewer = DurableReviewer::create(
    journal_path,
    portfolio_id,
    capacity,
)?;
```

Recover an existing journal after restart.

```rust
let reviewer = DurableReviewer::recover(
    journal_path,
    expected_portfolio_id,
)?;
```

Recovery checks the requested portfolio against the persisted
journal genesis.

Never replace a damaged or existing journal with a newly
created empty journal to resume execution.

## Reservation

Pauli supplies the immutable OrderIntent.

The review orchestrator independently supplies:

- Risk policy.
- Current complete portfolio snapshot.
- Proposal identity.
- Leg identity.
- Proposal deadline.
- Requested approval lifetime.
- Review timestamp.

The adapter normalizes financial fields directly from
the original intent.

A successful reservation returns:

```text
DurableReservation
    sequence
    record
```

The sequence identifies the successfully synchronized
risk journal transition.

The record contains the approval metadata, risk assessment
and reservation amounts.

The receipt does not authorize order transmission.

## Preparation and Consumption

The durable adapter exposes:

```rust
reviewer.prepare_and_consume(
    &approval_id,
    &intent,
    &policy,
    &snapshot,
    &execution_limits,
    now,
)?;
```

The operation:

1. Resolves the existing reservation.
2. Checks its lifecycle state.
3. Checks the exact Pauli fingerprint.
4. Checks normalized economic fields.
5. Checks expiry.
6. Applies Pauli's independent execution limits.
7. Revalidates risk evidence.
8. Durably journals consumption.
9. Returns a prepared offline order.

The result includes:

```text
DurablePrepared
    sequence
    prepared
```

The sequence identifies the synchronized consumption event.

No reusable Pauli RiskApproval is exposed by this method.

A local prepared order is not itself live execution authority.

## Interaction With Pauli's Execution Journal

Pauli already maintains durable execution intent and order
lifecycle functionality.

The next integration should associate its durable order
identity with riskrt's approval ID, intent fingerprint and
journal consumption sequence.

The intended ordering is:

```text
Durable Pauli execution intent
          |
          v
Durable risk reservation
          |
          v
Local execution preparation
          |
          v
Durable risk consumption
          |
          v
Future authenticated submission gate
          |
          v
Venue submission and reconciliation
          |
          v
Durable terminal execution evidence
          |
          v
Durable risk reconciliation
```

This ordering is a proposed integration contract, not a
completed cross-service transaction.

Pauli and riskrt have independent journals.

A future integration must explicitly handle failures and
crash windows between successful writes in the two systems.

There is no distributed atomic commit at present.

## Restart Behavior

After restart:

1. Recover Pauli's execution lifecycle state.
2. Recover the matching riskrt portfolio journal.
3. Inspect the active risk reservation.
4. Match approval ID, order ID and intent fingerprint.
5. Establish whether an execution outcome remains uncertain.
6. Reconcile uncertain execution with the destination.
7. Release risk resources only after terminal evidence
   and a newer reconciled portfolio snapshot.

Do not resubmit an order solely because a prepared order
object was lost during a process restart.

Do not consume an approval twice.

An already consumed approval remains active in riskrt
until terminal reconciliation.

## Terminal Reconciliation

The durable reconciliation interface requires:

```text
OwnedTerminalEvidence
    client_order_id
    fingerprint
    outcome
    terminal_at
```

Along with a complete, newer portfolio snapshot.

The evidence must be independently established from
Pauli's execution reconciliation process.

Constructing OwnedTerminalEvidence does not authenticate
the actual outcome.

The NotSubmitted outcome is valid only when the execution
subsystem has established that no transmission occurred.

Uncertain submission must not be converted into NotSubmitted
merely because a local response or process was lost.

## Offline Demonstration

From the riskrt repository root:

```bash
cargo run \
    --offline \
    --manifest-path integrations/pauli/Cargo.toml \
    --example durable_approval
```

The demonstration:

1. Creates a portfolio risk journal.
2. Durably reserves a hypothetical BTC order.
3. Closes and recovers the journal.
4. Prepares and durably consumes the approval.
5. Closes and recovers the journal again.
6. Confirms that further approvals remain blocked.
7. Provides synthetic terminal reconciliation.
8. Recovers the final reconciled state.
9. Rejects reuse of the old portfolio snapshot.
10. Rejects a second order against insufficient cash.

No credentials are loaded.

No exchange order is transmitted.

## Current Integration Readiness

The offline riskrt contract provides:

- Deterministic spot risk assessment.
- Exact fixed-point instrument units.
- Portfolio exposure limits.
- Cash and inventory sufficiency checks.
- Fingerprint-bound reservation identity.
- Single-use durable consumption.
- Persistent duplicate protection.
- Restart recovery.
- Policy and snapshot version watermarks.
- Terminal reconciliation-driven reservation release.
- Read-only journal inspection.

This is sufficient to continue developing and testing
Pauli's integration with riskrt.

## Remaining Requirements Before Live Execution

The following remain outstanding:

- Authenticated approval service boundary.
- Exclusive writer enforcement.
- Trusted current portfolio and market snapshot collection.
- Durable cross-project identity correlation.
- Integration into Pauli's actual live submission gate.
- Venue-authenticated terminal reconciliation.
- Recovery tests spanning both execution and risk journals.
- Controlled handling of uncertain submission and partial fills.
- Authenticated policy management and emergency controls.
- Operational deployment and monitoring.

There is no authorization to enable live trading merely
because the durable offline integration tests pass.

## Future Multi-Leg Support

Dirac basis proposals will require additional risk models for:

- Linear futures.
- Contract multipliers.
- Margin and collateral.
- Gross and net exposure.
- Basis exposure.
- Temporary unhedged positions.
- Partial fills and hedge completion.

The standalone spot approval path must continue rejecting
multi-leg proposals until those capabilities are implemented.
