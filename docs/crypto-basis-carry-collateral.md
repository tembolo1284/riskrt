# Crypto basis carry and stressed collateral

## Purpose

Extend the existing basis risk subsystem with:

- Perpetual funding forecasts.
- Spot financing costs.
- Carry debit and credit accounting estimates.
- Stressed collateral requirements.
- Portfolio endpoint risk limits.

These calculations are independent of execution
venue connectivity and approval issuance.

## Phase A: funding and financing forecasts

For each configured perpetual, require an explicit
periodic funding schedule.

Include every event in (start_at, end_at].

The first event must be after start_at and at most
one declared interval away.

Rates are signed parts per million per event:

- Positive means longs pay shorts.
- Negative means shorts pay longs.

The forecast must be fresh.

At most 4096 events are supported per instrument,
with a forecast horizon of at most 90 days.

Dated contracts have no funding schedule.

A holding horizon that reaches any configured dated
contract's expiry is rejected because settlement
and delivery are not modeled.

Model funding using constant position and marked
USD exposure.

Apply rates to exact notional rather than
independently rounded USD cents.

Debits round up and credits round down per event.

Keep funding debit and credit forecasts separate.

Spot financing is simple ACT/365 fixed interest on
full marked inventory, with an explicit nonnegative
annual rate in ppm.

It is an opportunity-cost model, not an actual
loan accounting ledger.

## Phase B: stressed collateral

Evaluate all four existing basis portfolio endpoints:

1. Baseline.
2. Spot leg filled.
3. Futures leg filled.
4. Both legs filled.

For each endpoint, evaluate an unshocked collateral
case plus every configured market stress scenario.

For each scenario:

- Revalue each derivative at the shocked mark.

- Recompute hypothetical initial and maintenance
  gross margin.

- Reserve the sum of adverse derivative variation
  losses without favorable offsets.

- Reserve the larger of baseline and shocked
  funding debits per perpetual.

- Never use forecast funding credits as eligible
  collateral.

- Add an explicit USD collateral buffer.

- Compare total requirements against the same
  independently reported eligible USD collateral
  pool.

The caller must establish that the collateral pool
is genuinely accessible to the modeled derivatives
and is not double-budgeted for spot purchases.

Venue-segregated or ineligible collateral requires
separate treatment.

## Risk limits

Preserve the original basis risk limits:

- Gross exposure.
- Absolute net directional exposure.
- Stress loss.
- Initial margin.

Additionally evaluate:

- Financing cost.
- Worst funding reserve.
- Worst gross carry debit.
- Stressed initial collateral requirement.
- Initial collateral shortfall.
- Maintenance collateral shortfall.

No forecast funding credit offsets gross carry
obligations or collateral requirements.

## Synthetic fixture

Spot position:

- Quantity: 0.01 BTC.
- Spot mark: $90,000.
- Spot notional: $900.

Perpetual position:

- Short one 0.01 BTC contract.
- Futures mark: $91,000.
- Gross derivative notional: $910.

Funding and financing:

- Negative funding of 1000 ppm per event.
- Three funding events in one day.
- Funding debits: $2.73.
- Illustrative annual financing rate: 10%.
- Spot financing cost: $0.25 rounded up.
- Net forecast carry: -$2.98.

Under a +10% futures shock:

- Initial margin: $100.10.
- Adverse derivative variation loss: $91.00.
- Funding reserve: $3.03.
- Buffer: $5.00.
- Total stressed initial requirement: $199.13.

A separate $198 collateral pool therefore fails
the stressed initial collateral check by $1.13.

## Architectural boundary

These are constant-position what-if forecasts
using hypothetical rates.

They are not:

- Venue margin rules.
- Guaranteed future funding.
- Actual booked accruals.
- A liquidation engine.
- An execution approval.
- A cash reservation.

Spot financing cash is not reserved by the
derivative collateral calculation.

Funding rates are unchanged in market price
stresses. Rate stresses require additional
forecasts.

No path-dependent settlement or proof covering
all possible partial fills is implied.

Durable package approval, multi-leg reservation,
hedge completion and recovery remain separate
development phases.

## Validation

    cargo fmt -p riskrt-crypto

    cargo test --offline --locked \
        -p riskrt-crypto \
        --test basis_carry

    cargo test --offline --locked \
        -p riskrt-crypto \
        --test basis_collateral

    cargo clippy --offline --locked \
        -p riskrt-crypto \
        --all-targets -- -D warnings

    cargo run --offline --locked \
        -p riskrt-crypto \
        --example basis_carry
