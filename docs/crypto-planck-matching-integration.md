# Actual Planck paper matching with riskrt approvals

## Objective

Demonstrate actual matching-engine execution using
independent risk-approved buyer and seller portfolios.

This extends the controlled loopback protocol tests to
the real Planck C++ matching engine.

No live exchange integration is performed.

## Components

| Component | Responsibility |
|-----------|----------------|
| riskrt | Pre-trade limits, approval, reservation and accounting |
| Pauli | Order registration, durable claims and TCP execution |
| Planck | Order matching and authoritative execution reports |
| Laboratory harness | Isolated process launch and verification |

## Paper instrument

- Product: BTC-USD
- Planck symbol ID: 1
- Quantity scale: 8
- Price scale: 2
- Quantity increment: 0.00000001 BTC
- Price increment: USD 0.01
- Fictional limit price: USD 50,000
- Price ticks: 5,000,000

## Independent portfolio configuration

### Maker

- Initial cash: USD 100
- Initial BTC: 0
- Side: Buy
- Order quantity: 0.001 BTC
- Limit notional: USD 50
- Fee budget: USD 0.50
- Initial reservation: USD 50.50

### Taker

- Initial cash: USD 100
- Initial BTC: 0.0004 BTC
- Side: Sell
- Order quantity: 0.0004 BTC
- Limit notional: USD 20
- Fee budget: USD 0.20
- Initial inventory reservation: 0.0004 BTC

The test portfolios use independent account identifiers,
portfolio identifiers, risk approval identifiers and
client sessions.

## Execution lifecycle

1. Launch an isolated Planck process.
2. Establish authenticated local paper client sessions.
3. Capture the actual venue epoch.
4. Create six durable journals per client.
5. Register both exact spot limit orders.
6. Issue independent risk approvals.
7. Reserve buyer cash and seller inventory.
8. Consume maker approval.
9. Persist and transmit maker order.
10. Observe actual maker acceptance.
11. Consume taker approval.
12. Persist and transmit taker order.
13. Observe both reports for the common match.
14. Reconcile the maker partial fill.
15. Reconcile the taker full fill.
16. Supervise cancellation of maker residual quantity.
17. Observe confirmed maker cancellation.
18. Reconcile terminal accounting.
19. Verify cross-portfolio conservation.
20. Recover both client stores in an independent process.
21. Reconcile historical evidence idempotently.
22. Verify both venue resume checkpoints.
23. Compare deterministic receipts.

## Timestamp contract

The inspected Planck matching-engine source emits
timestamps in Unix nanoseconds.

riskrt ledger event timestamps use Unix seconds.

The execution fingerprint includes a ReportClock
configuration with:

- venue_origin = 1,000,000,000
- unix_origin_seconds = 1
- ticks_per_second = 1,000,000,000

This provides exact truncation to Unix seconds.

For this local paper experiment, raw report timestamps
must also be within five seconds of the local wall clock
at observation time.

Invalid clock evidence stops the experiment.

Historical report replay must not be compared with the
current wall clock.

## Durable journals

Each client owns:

1. ids.journal
2. orders.journal
3. reports.journal
4. claims.journal
5. cancels.journal
6. riskrt.paper

All twelve client-side journals are recovered in a
separate process.

The Planck engine maintains its own venue journal.

## Order and trade identity

Each client independently allocates wire order ID one.

Wire IDs are scoped by their execution session.

The two accepted venue order IDs must differ.

Both execution reports must have identical:

- Match ID.
- Execution price.
- Execution quantity.
- Matching-command timestamp.

Maker and taker liquidity indicators must agree
with the expected scenario.

## Expected economics

The actual matched quantity is 0.0004 BTC.

The execution notional is USD 20.

The Planck paper protocol does not provide execution
fees, so the laboratory uses a zero actual fee convention.

### Final maker

- Settled cash: USD 80
- BTC position: 0.0004
- Outstanding reservations: 0
- Terminal outcome: Cancelled after partial fill

### Final taker

- Settled cash: USD 120
- BTC position: 0
- Outstanding reservations: 0
- Terminal outcome: Filled

### Conservation

Total initial cash: USD 200.

Total final cash: USD 200.

Total initial inventory: 0.0004 BTC.

Total final inventory: 0.0004 BTC.

No cash or BTC is created or lost.

## Failure handling

A completed TCP write is not a venue acceptance.

A cancellation send is not a confirmed cancellation.

A transport error or missing report must not
automatically release risk reservations.

The laboratory performs no automatic order retry.

Only explicitly refused login attempts can be retried
while Planck retires an earlier connection.

Failed experiment journals are preserved for inspection.

## Build

From riskrt:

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

cargo build \
    --offline \
    --locked \
    --manifest-path integrations/planck/Cargo.toml \
    --example planck_risk_lab
```

## Run

```bash
python3 scripts/planck_risk_lab.py \
    --planckd \
    "$HOME/cpp-workspace/planck/build/gcc-release/apps/planckd"
```

An isolated loopback venue is created automatically.

Artifacts are retained under:

```text
artifacts/planck-risk-lab/run-*/
```

## Acceptance criteria

- Both pre-trade approvals succeed.
- Both approvals are durably consumed.
- A real Planck match occurs.
- Independent fill reports agree.
- Maker remaining exposure stays reserved until cancellation.
- Both portfolios reach terminal accounting states.
- Cash and BTC conservation pass.
- Twelve client-side journals recover.
- Historical report reconciliation is idempotent.
- Same-epoch venue resume passes.
- Execution and recovery receipts are identical.
- No order is transmitted during recovery.
- No live exchange requests occur.

## Limitations

This experiment uses fictional portfolios and prices.

The Planck process is isolated and local.

The underlying market mark is a deterministic fixture,
not an independently authenticated Maxwell market feed.

The recovery stage restarts the Rust client process
while the Planck venue remains running.

It does not establish matching-engine restart recovery
for the risk integration.

Local synthetic confirmations are not authenticated
production execution approvals.

The integration does not authorize live Coinbase
or leveraged derivatives trading.

## Next development phase

1. Actual matching-engine crash and restart.
2. Interrupted risk accounting recovery.
3. Cross-component checkpoint verification.
4. Maxwell market evidence integration.
5. Independent FerrumDesk accounting reconciliation.
6. Faraday orchestration.
7. Derivatives exposure and margin integration.
