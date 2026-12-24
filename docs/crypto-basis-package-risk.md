# Crypto basis package risk

## Purpose

Produce deterministic analytics for a spot position
and USD-quoted linear dated or perpetual futures
positions.

Dirac can use these analytics when screening basis
proposals.

They are separate from the existing spot-only paper
approval and ledger path.

## Inputs and invariants

- An explicitly versioned universe of spot assets
  and linear contract specifications.

- A complete, idle portfolio snapshot with matching
  identity, exact units and exactly one row for every
  configured instrument, including flat positions.

- Independent timestamped marks for spot and each
  derivative.

- The exclusive validity deadline is the earliest
  evidence or contract expiry.

- Independent spot and futures stress shocks in
  basis points.

- Explicit hypothetical margin rates per contract.

- A separately budgeted USD collateral amount,
  not spot inventory or assumed sale proceeds.

The collector is responsible for authenticating data
sources, ensuring completeness, detecting duplicates
before constructing maps, and establishing that the
scope includes every exposure being modeled.

## Arithmetic

Base quantities are normalized to scale 18 before
signed netting per asset.

Gross USD exposure is the sum of absolute,
independently marked notionals rounded upward.

Directional net exposure is valued at the underlying
spot mark and rounded away from zero.

Opposite positions in different assets do not offset.

Scenario P&L applies the relative price shock
independently to each instrument.

Gains round down and losses round away from zero
per leg, before summation.

This may conservatively overstate small net losses.

Intermediate overflow fails closed rather than
truncating.

Hypothetical margin applies the configured rates
to gross derivative notional, rounding upward per
contract position.

No cross-margin offsets are used.

## Endpoint analysis

Evaluate:

1. Current portfolio state.
2. Spot leg filled.
3. Futures leg filled.
4. Both legs filled.

Report cap breaches for:

- Gross exposure.
- Absolute net directional exposure.
- Scenario loss.
- Initial margin.
- Initial collateral shortfall.
- Maintenance collateral shortfall.

Synthetic example:

Buy 0.01 BTC at a $90,000 mark and short one
0.01 BTC contract at a $91,000 mark.

The completed package has $1,810 gross exposure
and zero net base delta.

A -10% spot / +10% futures shock loses $181.

Both single-leg endpoints carry $900 of
spot-equivalent absolute delta.

A tighter $899.99 delta cap rejects both single-leg
endpoints even when the final package meets its
limits.

## Boundary

This functionality does not provide:

- Executable prices.
- Fill guarantees.
- Order fees.
- Funding.
- Basis carry.
- Settlement.
- Liquidation.
- Actual venue margin.
- Cash-budget sufficiency.
- Dynamic stressed collateral.
- A proof covering every intermediate partial-fill
  combination.

The inputs and changes are diagnostic.

Projected snapshots are not persisted as actual
balances.

Do not use this report as an execution approval.

Multi-leg approval, reservation, hedge completion
and recovery require a separate durable workflow
with authenticated venue evidence.

## Validation

From the riskrt repository:

    cargo fmt -p riskrt-crypto

    cargo test --offline --locked \
        -p riskrt-crypto --test basis_risk

    cargo test --offline --locked \
        -p riskrt-crypto

    cargo clippy --offline --locked \
        -p riskrt-crypto --all-targets \
        -- -D warnings

    cargo run --offline --locked \
        -p riskrt-crypto --example basis_package
