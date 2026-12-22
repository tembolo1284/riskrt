# Unified Cryptocurrency Paper Trading Coordinator

## Purpose

The paper coordinator combines risk assessment, approval
issuance, resource reservation, approval consumption,
execution accounting, and terminal reconciliation into
one durable local transaction authority.

Its initial purpose is the controlled integration of
Dirac, Pauli, riskrt, and Planck.

## Supported products

- BTC-USD
- ETH-USD
- SOL-USD

Only USD-quoted paper spot orders are currently admitted.

## Ownership

A coordinator owns one immutable paper account scope:

- Environment.
- Venue.
- Account identifier.
- Portfolio identifier.

The coordinator also owns one immutable risk policy.

Writable ownership requires an exclusive journal lock.

The initial implementation permits one active order
within the account scope.

## Journal

The coordinated journal uses magic:

    RRTP0001

The existing risk approval journal uses:

    RRTJ0001

The standalone portfolio ledger journal uses:

    RRTL0001

These formats are distinct.

The coordinated journal does not require a transaction
across the two earlier journal files.

It reconstructs both approval and portfolio accounting
state from one event stream.

## Event model

### Genesis

Establishes:

- Account scope.
- Product metadata.
- Opening settled cash.
- Opening asset inventory.
- History capacity.
- Immutable risk policy.

Exactly one genesis event must exist.

### Admit

Performs pre-trade risk assessment, creates the approval,
and reserves portfolio resources.

These transitions are represented by a single durable
event.

There is no acknowledged intermediate state containing
an approval without its corresponding hold.

### Consume

Consumes an existing reserved approval exactly once.

Consumption requires:

- Exact previously admitted intent.
- An unexpired approval.
- Matching account scope.
- An active accounting reservation.
- No reconciliation halt.

A repeated consumption request is rejected.

The consumption receipt is a local orchestration record.
It is not an authenticated execution authorization.

### Fill

Applies correlated execution evidence.

A fill requires a previously consumed approval.

Accounting updates include:

- Settled USD.
- Asset inventory.
- Execution fees.
- Cumulative fill quantity.
- Remaining reservation.

Exact duplicate evidence returns the historical receipt
without another journal append.

### Terminal

Validates cumulative execution evidence and releases
unused reservation resources.

An unconsumed approval may close as NotSubmitted
under the controlled paper execution contract.

Consumed orders require trusted terminal evidence.

### Halt

Persists the reconciliation-required state.

New admission and approval consumption are blocked.

No automatic halt-clear operation is provided.

Existing valid execution evidence may still be processed
while the coordinator requires reconciliation.

## Market evidence

A market observation contains:

- Venue.
- Monotonic market sequence.
- Completeness assertion.
- Product-specific normalized units.
- Mark price ticks.
- Observation timestamps.

The coordinator constructs risk snapshots from the
authoritative local portfolio ledger.

It does not accept independently asserted cash or
inventory from the strategy layer.

Market evidence must cover the configured assets.

The existing pre-trade risk engine validates mark
freshness, price collars, order limits, position limits,
gross exposure, and cash sufficiency.

Successful new admission requires a market sequence
greater than the previously admitted sequence.

## Approval expiry

The effective exclusive expiry is the minimum of:

- Requested expiry.
- Maximum approval lifetime.
- Risk evidence expiry.

Expiry prevents consumption.

It does not automatically release a reservation.

A trusted terminal NotSubmitted transition is required
to close an unconsumed approval.

## Execution fee budget

The reservation fee budget is derived using:

    conservative_order_notional_cents
        * policy_fee_buffer_bps
        / 10000

The result is rounded upward to integer USD cents.

The caller's accounting fee budget must agree exactly
with the derived value.

The ledger independently validates that the required
cash and inventory can be reserved.

## Transaction boundary

For each command:

1. Clone the current combined state.
2. Apply risk and accounting transitions.
3. Validate the candidate state.
4. Encode the coordinated event.
5. Append a checksummed journal frame.
6. Synchronize to disk.
7. Publish the candidate state.
8. Return the operation receipt.

Rejected evidence may instead persist a Halt event.

An ambiguous or failed journal append poisons the writer.

The caller must stop admission and recover the journal.

A failed append does not prove that the event is absent
from persistent storage.

## Recovery

Recovery validates:

- Journal magic.
- Record size bounds.
- Checksums.
- Consecutive sequences.
- Genesis placement.
- Event encoding.
- Semantic risk and accounting replay.
- Approval and reservation consistency.
- Reconciliation halt consistency.
- Expected account scope.

Physical duplicate events are rejected.

Legitimate duplicate commands do not append additional
events.

Incomplete trailing records are rejected rather than
silently truncated.

## Crash after approval consumption

A durable consumption event may exist even if the caller
did not receive the consumption receipt.

Recovery must not automatically transmit the order.

The execution subsystem must first establish whether
the corresponding order was submitted.

If submission cannot be ruled out, the reservation
remains active pending reconciliation.

## Initial paper integration

The intended component responsibilities are:

### Dirac

- Research.
- Strategy decisions.
- Immutable proposal identity.

### Pauli

- Normalize the order intent.
- Correlate the proposal and execution identity.
- Request admission and consume approval.
- Submit controlled paper orders.
- Obtain and reconcile execution evidence.

### riskrt

- Evaluate risk limits.
- Reserve portfolio capacity.
- Issue and consume paper approvals.
- Maintain authoritative paper portfolio accounting.

### Planck

- Authoritative controlled matching results.
- Partial fills.
- Order status and cancellation.

### Maxwell

- Validated normalized market observations.
- Data completeness and recovery.

### Ferrumdesk

- Read-only views of portfolio and execution state.
- Operator commands through an authorized service.

### Ferrumlog

- Downstream audit and operational evidence.

### Faraday

- Integration orchestration.
- Restart testing.
- Duplicate delivery.
- Failure injection.
- Artifact collection.

## Limitations

- Paper trading only.
- One active order per account scope.
- Spot instruments only.
- One immutable policy per journal.
- No dynamic risk policy update or kill-switch event.
- No cryptographic approval authentication.
- No autonomous live execution.
- No authenticated market evidence.
- No distributed fencing.
- No futures margin accounting.
- No collateral or liquidation infrastructure.
- No options position accounting.
- No multi-leg execution reservation.
- No automatic reconciliation halt clearance.

The initial implementation uses candidate-state cloning.

This prioritizes clear ownership and deterministic
behavior rather than maximum throughput.

Production deployment requires additional performance,
security, reconciliation, and failure testing.

## Validation

Run:

    cargo fmt -p riskrt-crypto

    cargo test --offline --locked \
        -p riskrt-crypto \
        --test paper_coordinator

    cargo run --offline --locked \
        -p riskrt-crypto \
        --example paper_coordinator

Then run the existing complete integration gate:

    ./scripts/check-crypto.sh --offline

    ./build.sh check

No real exchange order should be transmitted by any
of these commands.
