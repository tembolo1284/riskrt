# riskrt cryptocurrency development roadmap

Last updated: 2026-12-24

## 1. Mission

Develop riskrt into a deterministic, real-time,
multi-asset portfolio risk engine supporting
traditional financial instruments and cryptocurrency
markets.

riskrt is responsible for independently assessing
portfolio risk, enforcing risk limits, reserving
resources, issuing bounded execution approvals,
and reconciling authoritative execution evidence.

Strategy generation and execution transport remain
outside the core risk engine.

## 2. Architectural principles

- Exact fixed-point accounting where applicable.
- Checked arithmetic and explicit rounding conventions.
- Fail-closed risk decisions.
- Independent market and portfolio evidence.
- Versioned risk policies and instrument specifications.
- Deterministic journal replay.
- Durable resource reservations.
- Single-use execution approvals.
- Explicit approval expiration.
- Bounded resource consumption.
- No silent reconciliation failures.
- Separation of analytics from execution authority.
- Separation of paper and live trading environments.
- Explicit support for partial and uncertain execution.

## 3. Development status

Status definitions:

- Validated: implementation and reported integration
  or local regression validation completed.

- Implemented: functionality delivered, with final
  local regression confirmation still outstanding.

- Next: prioritized for the upcoming development batch.

- Planned: future development.

| Phase | Description | Status |
|---|---|---|
| 1 | Spot pre-trade risk and approval issuance | Validated |
| 2 | Durable spot reservations and accounting | Validated |
| 3 | Dirac-Pauli-Planck paper integration | Validated |
| 4 | Combined spot and linear futures exposure | Validated |
| 5 | Basis stress and indicative margin | Validated |
| 6 | Multi-leg fill endpoint risk | Validated |
| 7 | Funding and financing forecasts | Implemented |
| 8A | Stressed collateral adequacy | Implemented |
| 8B | Cash and collateral reservation model | Next |
| 9 | Durable multi-leg approval issuance | Next |
| 10 | Partial-fill hedge completion and recovery | Planned |
| 11 | Realized funding and settlement accounting | Planned |
| 12 | Options and volatility risk | Planned |
| 13 | Portfolio scenario revaluation | Planned |
| 14 | Continuous real-time crypto risk streaming | Planned |
| 15 | Multi-venue portfolio risk | Planned |
| 16 | Controlled production integration | Planned |

## 4. Completed foundations

### Phase 1: Spot pre-trade risk

Supported initial products:

- BTC/USD.
- ETH/USD.
- SOL/USD.

Capabilities:

- Exact quantity and price normalization.
- Maximum order quantity.
- Maximum order notional.
- Per-asset exposure limits.
- Aggregate gross exposure limits.
- Cash and inventory checks.
- Fee buffers.
- Price collars.
- Market evidence freshness.
- Risk kill switch.
- Expiring execution approvals.

### Phase 2: Durable spot accounting

Capabilities:

- Cash reservations.
- Inventory reservations.
- Single-use approval consumption.
- Partial-fill accounting.
- Execution identity binding.
- Duplicate execution protection.
- Terminal reconciliation.
- Exclusive journal writer ownership.
- Read-only journal inspection.
- Restart recovery.
- Structural and semantic replay validation.

### Phase 3: Cross-system paper integration

Integrate:

    Dirac -> riskrt -> Pauli -> Planck

Responsibilities:

- Dirac produces reproducible paper proposals.
- riskrt independently evaluates and reserves risk.
- Pauli binds execution to the approved intent.
- Planck provides authoritative paper execution.
- riskrt reconciles execution evidence.

Requirements:

- Preserve proposal identity and order instructions.
- Reject incompatible instruction versions.
- Bind exact quantity and price units.
- Reject duplicate order transmission.
- Retain reservations during uncertain execution.
- Verify terminal execution and cancellation evidence.
- Reconcile portfolio balances after restart.

Paper integration is not live trading authorization.

### Phase 4: Combined portfolio exposure

Supported instruments:

- Cryptocurrency spot.
- USD-quoted linear dated futures.
- USD-quoted linear perpetual futures.

Capabilities:

- Signed underlying exposure.
- Exact contract multiplier normalization.
- Gross exposure.
- Net underlying exposure.
- Spot-equivalent directional exposure.
- Independent instrument reference marks.

Different underlying assets do not offset directional
exposure merely because their USD values are similar.

### Phase 5: Basis stress and indicative margin

Capabilities:

- Independent spot price shocks.
- Independent futures price shocks.
- Conservative scenario P&L.
- Gross initial margin estimates.
- Gross maintenance margin estimates.
- Collateral shortfall detection.

Margin rates are explicitly configured assumptions,
not authoritative venue margin rules.

### Phase 6: Multi-leg endpoint risk

Evaluate:

- Existing portfolio.
- Spot leg filled.
- Futures leg filled.
- Both legs filled.

Detect temporary unhedged exposure even when the
completed package has zero net underlying delta.

Endpoint analysis does not establish safety for
every intermediate partial-fill combination.

### Phase 7: Funding and financing forecasts

Capabilities:

- Signed perpetual funding rates.
- Explicit scheduled funding events.
- Exact funding debit and credit forecasts.
- Conservative monetary rounding.
- ACT/365 fixed spot financing calculations.
- Gross carry obligations.
- Net forecast carry.
- Forecast freshness validation.
- Dated contract expiry checks.

Funding forecasts are not realized accruals.

### Phase 8A: Stressed collateral adequacy

Capabilities:

- Stressed derivative notionals.
- Recalculated initial and maintenance margin.
- Adverse variation loss reserves.
- Stressed funding debit reserves.
- Explicit collateral buffers.
- Initial and maintenance collateral shortfalls.
- Assessment at all four leg-fill endpoints.

Forecast funding credits and favorable unrealized
P&L are not recognized as immediately available
collateral.

## 5. Upcoming development

### Phase 8B: Cash and collateral reservation model

Priority: Critical.

Objectives:

- Represent independently funded resource pools.
- Separate spot USD cash from derivative collateral.
- Represent settled cryptocurrency inventory.
- Prevent double-budgeting of resources.
- Reserve spot purchase cost and fees.
- Reserve spot inventory for sell orders.
- Reserve derivative collateral requirements.
- Reserve funding and adverse variation buffers.
- Support atomic package-level reservation.
- Reject insufficient resources without partial holds.

Completion criteria:

- Exact resource accounting.
- No double reservations.
- No negative free balances.
- Atomic all-or-nothing reservation.
- Deterministic release and reconciliation.
- Explicit handling of venue-segregated collateral.

### Phase 9: Durable multi-leg approval issuance

Priority: Critical.

Objectives:

- Versioned package approval requests.
- Exact proposal and leg identity.
- Independent risk recomputation.
- Binding of policy and market evidence.
- Binding of instrument specifications.
- Durable package reservations.
- Per-leg execution authorization.
- Package-level expiry and consumption rules.
- Duplicate package and order protection.
- Deterministic journal recovery.

Completion criteria:

- An approved package owns all required resources.
- Expired approvals cannot authorize new sends.
- Altered order instructions are rejected.
- Partial consumption cannot authorize duplicate legs.
- Restart preserves active reservations.
- Unknown execution outcomes retain relevant holds.

### Phase 10: Partial-fill hedge completion and recovery

Priority: Critical.

Objectives:

- Track cumulative execution per leg.
- Track remaining hedge quantities.
- Recalculate actual temporary unhedged exposure.
- Enforce maximum unmatched exposure.
- Enforce maximum unhedged duration.
- Reconcile partial fills and cancellations.
- Support separately approved hedge completion.
- Preserve reservations during uncertain execution.
- Recover deterministic state after restart.

Completion criteria:

- Partial fills cannot be mistaken for complete
  package execution.

- Cancellation requests cannot be mistaken for
  confirmed cancellation.

- Hedge completion uses current portfolio evidence
  and fresh authorization.

- Replayed reports do not duplicate accounting.

### Phase 11: Realized funding and settlement

Priority: High.

Objectives:

- Authoritative funding payment ingestion.
- Funding event identity and deduplication.
- Actual derivative fee accounting.
- Realized and unrealized P&L separation.
- Variation margin accounting.
- Collateral balance reconciliation.
- Dated futures expiry.
- Cash settlement where supported.
- Position closing and terminal accounting.

Forecast obligations must remain separate from
realized accounting events.

### Phase 12: Options and volatility risk

Priority: High.

Initial instrument coverage:

- European cryptocurrency calls and puts.

Risk measures:

- Delta.
- Gamma.
- Vega.
- Theta.
- Rho.
- Implied volatility.
- Volatility skew.
- Term structure.
- Strike-bucket and expiry-bucket exposure.

Integrate FerrumQuant valuation and volatility
surface infrastructure.

Later extensions:

- American options.
- Barrier options.
- Asian options.
- Digital options.
- Multi-leg option strategies.
- Structured cryptocurrency products.

### Phase 13: Portfolio scenario revaluation

Priority: High.

Objectives:

- Full portfolio scenario revaluation.
- Spot and futures shocks.
- Volatility surface shocks.
- Funding and financing curve shocks.
- Correlation stress.
- Basis widening and convergence scenarios.
- Historical scenario replay.
- Scenario-level P&L attribution.
- CPU and optional GPU pricing paths.

FerrumQuant owns instrument valuation.

cuPricer provides optional batched GPU acceleration.

riskrt owns scenario orchestration, aggregation,
limits and publication.

### Phase 14: Real-time crypto risk streaming

Priority: High.

Objectives:

- Maxwell market data integration.
- Versioned cryptocurrency market snapshots.
- Incremental position revaluation.
- Dirty-instrument tracking.
- Snapshot conflation.
- Bounded processing queues.
- Parallel risk calculation.
- gRPC risk publication.
- Latency and throughput benchmarks.

Reuse the concurrency architecture of the existing
fixed-income risk engine where appropriate.

### Phase 15: Multi-venue portfolio risk

Priority: Medium to high.

Objectives:

- Venue-qualified instrument identities.
- Venue-qualified position and resource pools.
- Independent margin policies.
- Venue-specific collateral restrictions.
- Exchange concentration limits.
- Counterparty exposure limits.
- Cross-venue execution risk.
- FX conversion for non-USD quote currencies.
- Stablecoin and collateral haircut models.
- Portfolio-wide gross and net limits.

Do not assume that collateral at one venue is
available to support positions at another venue.

### Phase 16: Controlled production integration

Priority: Dependent on prior completion.

Objectives:

- Authenticated market and balance evidence.
- Authoritative venue-specific margin policies.
- Durable derivative position accounting.
- Explicit live approval authority.
- Account and venue scope isolation.
- Operational risk kill switches.
- Production monitoring and alerting.
- Automated failure-injection exercises.
- Faraday deployment and recovery validation.
- Explicit operator authorization.

Live execution remains disabled until the relevant
risk, accounting, execution and operational gates
have been independently validated.

## 6. Product coverage roadmap

| Product | Exposure analytics | Durable pre-trade support |
|---|---|---|
| BTC/USD spot | Implemented | Paper and offline |
| ETH/USD spot | Implemented | Paper and offline |
| SOL/USD spot | Implemented | Paper and offline |
| Linear dated futures | Implemented | Planned |
| Linear perpetual futures | Implemented | Planned |
| Spot-futures basis packages | Implemented | Planned |
| Inverse futures | Planned | Planned |
| European options | Planned | Planned |
| Cryptocurrency lending | Planned | Planned |
| Cryptocurrency swaps | Planned | Planned |
| Exotic options | Planned | Planned |
| Structured products | Planned | Planned |

Instrument analytics coverage does not imply
execution venue connectivity or trading permission.

## 7. Cross-project integration contracts

| Project | riskrt integration responsibility |
|---|---|
| Dirac | Receive versioned proposals and return risk decisions |
| FerrumQuant | Consume validated valuation and sensitivity results |
| cuPricer | Schedule optional batched scenario revaluation |
| Maxwell | Consume complete, fresh market evidence |
| Pauli | Issue and reconcile exact execution authorizations |
| Planck | Reconcile authoritative paper execution reports |
| FerrumDesk | Publish reconciled position and accounting evidence |
| FerrumLog | Emit structured operational risk events |
| Faraday | Support deployment, integration and recovery tests |

## 8. Definition of done

Every development phase should include:

- Explicit public interfaces.
- Documented input assumptions.
- Deterministic calculations.
- Positive and negative tests.
- Arithmetic boundary tests.
- Stale evidence tests.
- Failure and recovery tests where applicable.
- Demonstration programs.
- Strict Clippy validation.
- Documentation of unsupported cases.

For execution-related phases, additionally require:

- Durable identity binding.
- Reservation ownership.
- Duplicate execution prevention.
- Restart and replay validation.
- Independent execution evidence.
- Fail-closed handling of ambiguous outcomes.

## 9. Validation

Run the core crypto checks:

    cargo fmt -p riskrt-crypto -- --check

    cargo test --offline --locked -p riskrt-crypto

    cargo clippy --offline --locked \
        -p riskrt-crypto --all-targets -- -D warnings

Run the package demonstrations:

    cargo run --offline --locked \
        -p riskrt-crypto --example basis_package

    cargo run --offline --locked \
        -p riskrt-crypto --example basis_carry

Validate the Planck integration independently:

    cargo test --offline --locked \
        --manifest-path integrations/planck/Cargo.toml \
        --all-targets

    cargo clippy --offline --locked \
        --manifest-path integrations/planck/Cargo.toml \
        --all-targets -- -D warnings

## 10. Roadmap maintenance

After each completed development batch:

1. Update the phase status.
2. Record new test and demonstration coverage.
3. Document architectural decisions.
4. Record remaining limitations.
5. Identify the next development batch.
6. Update cross-project handoff documentation
   whenever an integration contract changes.

This document is a living engineering roadmap,
not a commitment to delivery dates.
