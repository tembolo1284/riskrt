# Risk-gated Planck paper execution

## Purpose

riskrt provides an explicit pre-trade risk authority for
supervised paper execution through Pauli's Planck adapter.

This integration combines:

- Exact instrument metadata.
- Durable risk approval issuance.
- Portfolio accounting reservations.
- Single-use risk approval consumption.
- Expiring supervised Pauli execution plans.
- Durable order send claims.
- TCP order transmission.
- Durable venue report observation.
- Execution and terminal accounting reconciliation.

The integration remains paper-only.

## Architectural ownership

| Component | Responsibility |
|-----------|----------------|
| Dirac | Research and trade proposal generation |
| FerrumQuant | Valuation and financial analytics |
| Maxwell | Market data and market-state evidence |
| riskrt | Risk approval, exposure limits and accounting holds |
| Pauli | Execution orchestration and transport |
| Planck | Authoritative paper matching and execution |
| FerrumDesk | Downstream trade accounting |
| FerrumLog | Operational event collection |
| Faraday | Deployment and cross-system integration |

## Execution ordering

The supervised path follows this ordering:

1. Register the exact Pauli order.
2. Establish complete market evidence.
3. Assess risk.
4. Persist admission and the accounting reservation.
5. Prepare an exact, risk-bound execution plan.
6. Obtain explicit local operator confirmation.
7. Validate the active risk approval.
8. Verify session readiness and report boundaries.
9. Durably consume the risk approval.
10. Persist Pauli's one-send claim.
11. Revalidate execution authorization expiry.
12. Transmit the order.
13. Observe and persist venue reports.
14. Reconcile execution evidence in riskrt.
15. Release remaining holds on terminal evidence.

A successful TCP write is not venue acceptance.

A cancellation request is not a confirmed cancellation.

## Deadline contract

riskrt expresses approval expiry in Unix seconds.

Pauli expresses supervised execution-plan expiry in
Unix milliseconds.

Both expiry values are exclusive.

The Pauli plan deadline must not exceed the riskrt
approval deadline.

Checked arithmetic is mandatory.

The execution path requires a trustworthy local wall
clock. Report-clock conversion is separately configured
and included in the risk intent binding.

## Failure handling

| Failure | Required behavior |
|---------|-------------------|
| Missing risk approval | Do not prepare the supervised send |
| Changed exact intent | Reject the execution plan |
| Expired approval | Do not transmit |
| Incomplete report replay | Do not consume approval |
| Risk halt | Block new exposure |
| Duplicate consumption | Do not transmit again |
| Risk journal failure | Do not proceed to Pauli submission |
| Failure after risk consumption | Retain the accounting hold |
| Uncertain TCP outcome | Reconcile before further admission |
| Missing acceptance report | Retain consumed approval |
| Partial execution | Apply exact fill and retain remaining hold |
| Cancel request transmitted | Retain remaining hold |
| Confirmed terminal evidence | Reconcile and release remaining hold |

## Cancellation

A risk kill switch blocks new exposure.

It must not unnecessarily prevent cancellation of
already working orders.

The supervised cancellation path requires:

- A correlated consumed risk approval.
- A durable original Pauli send claim.
- An observed working venue order.
- An exact supervised cancellation authorization.

Cancellation does not require a second risk reservation.

Only confirmed terminal evidence releases the remaining
accounting hold.

## Recovery

The implementation uses separate durable journals for
riskrt and Pauli.

They do not constitute a distributed atomic transaction.

Consequently, risk approval consumption can commit
before Pauli records a send claim.

In that case, the risk reservation remains outstanding.

The implementation must not infer non-submission
solely from absence of a later journal record.

A separate evidence-based administrative resolution
workflow is required for such cases.

Venue reports are persisted before risk accounting.

After interruption, persisted execution reports can be
replayed through risk reconciliation.

Exact duplicate execution and terminal evidence must
not modify balances a second time.

## Synthetic TCP fixture

The controlled test peer uses the Planck wire protocol
over a loopback TCP socket.

The synthetic portfolio begins with USD 100.

The registered spot order is:

- Product: BTC-USD
- Side: Buy
- Quantity: 0.001 BTC
- Limit price: USD 50,000
- Notional: USD 50
- Maximum fee reserve: USD 0.50

The peer emits:

1. Order acceptance.
2. Partial execution of 0.0004 BTC.
3. Cancellation of the remaining 0.0006 BTC.

The synthetic execution fee is zero.

Expected accounting:

| State | Settled USD | Held USD | Available USD |
|-------|-------------|----------|---------------|
| Initial | 100.00 | 0.00 | 100.00 |
| Reserved | 100.00 | 50.50 | 49.50 |
| Partial fill | 80.00 | 30.50 | 49.50 |
| Canceled | 80.00 | 0.00 | 80.00 |

Final BTC inventory:

0.0004 BTC or 40,000 base atoms at scale eight.

These prices and balances are fictional fixtures.

## Validation

From the riskrt repository:

```bash
cargo fmt \
    --manifest-path integrations/planck/Cargo.toml

cargo test \
    --offline \
    --locked \
    --manifest-path integrations/planck/Cargo.toml \
    --all-targets

cargo clippy \
    --offline \
    --locked \
    --manifest-path integrations/planck/Cargo.toml \
    --all-targets \
    -- -D warnings

cargo run \
    --offline \
    --locked \
    --manifest-path integrations/planck/Cargo.toml \
    --example risk_gated_paper
```

## Current limitations

The gate is a local opt-in orchestration boundary.

It does not yet make the underlying Pauli TCP API
inaccessible to other callers.

Local operator confirmation is not a cryptographic
authentication mechanism.

The controlled TCP peer is not the actual Planck
matching engine.

This integration does not establish:

- Independent market-data authentication.
- Live exchange trading authorization.
- Distributed transaction atomicity.
- Automatic resolution of ambiguous submissions.
- Futures or perpetual margin sufficiency.
- Portfolio-wide cross-venue reconciliation.

No Coinbase request is performed.

## Next development stage

Run the same risk-gated workflow against an actual
Planck paper matching-engine process.

Establish and verify:

- Engine instance identity.
- Protocol and instrument configuration.
- Report-clock semantics.
- Matching-engine restart behavior.
- Cross-system fill and cancellation evidence.
- Independent accounting agreement.

Following that stage, connect Maxwell market evidence
and Faraday's integration harness.
