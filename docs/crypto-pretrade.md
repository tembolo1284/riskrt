# Crypto Pre-Trade Risk

## Overview

The crypto risk subsystem extends riskrt beyond fixed-income
valuation and risk streaming into deterministic pre-trade
risk assessment.

The initial implementation supports standalone USD-quoted
spot cryptocurrency orders.

Supported product identifiers are:

- BTC-USD
- ETH-USD
- SOL-USD
- ADA-USD
- XRP-USD
- LINK-USD

Each product must be explicitly enabled by the risk policy.

The Pauli and Planck adapters still admit only the first
three. The desk exposure summary values all six.

Futures, perpetual swaps, options and multi-leg basis
transactions are not yet supported.

## Architecture

The intended responsibilities of the participating projects
are:

| Project | Responsibility |
|---------|----------------|
| Dirac | Strategy analysis, carry, basis and trade proposals |
| ferrumquant | Quantitative valuation and risk models |
| riskrt | Independent portfolio risk assessment and approval |
| Pauli | Order preparation, submission, execution and recovery |
| ferrumdesk | Execution accounting and position reconciliation |
| Faraday | Deployment, orchestration and integration testing |

The initial integration flow is:

```text
Standalone trade intent
         |
         v
Pauli immutable OrderIntent
         |
         v
riskrt-pauli integration adapter
         |
         v
riskrt-crypto deterministic assessment
         |
         +---- rejection
         |
         v
Fingerprint-bound offline approval
         |
         v
Pauli offline execution preparation
```

This flow does not yet implement authenticated live
approval issuance or order submission.

## Repository Layout

```text
riskrt/
  crates/
    riskrt-crypto/
      Cargo.toml
      src/
        lib.rs
        model.rs
        math.rs
        review.rs

  integrations/
    pauli/
      Cargo.toml
      src/
        lib.rs
      tests/
        approval.rs
      examples/
        spot_approval.rs

  docs/
    crypto-pretrade.md
```

The riskrt-crypto crate belongs to the main workspace
and has no external dependencies.

The riskrt-pauli integration crate is an independent
workspace with path dependencies on riskrt-crypto,
pauli-core and pauli-intent.

This preserves the independence of the existing
fixed-income valuation pipeline.

## Numeric Conventions

Quantities are represented as integer lots.

Prices are represented as integer ticks.

An instrument defines:

- Quantity increment atoms.
- Quantity increment decimal scale.
- Price increment atoms.
- Price increment decimal scale.

All USD accounting values are represented as integer
cents using u128.

No floating-point arithmetic is used in the pre-trade
risk assessment.

The order notional in USD cents is:

```text
lots * quantity_atoms * ticks * price_atoms * 100
-------------------------------------------------
        10^(quantity_scale + price_scale)
```

Fractional cents are rounded upward.

Arithmetic operations that exceed their supported
integer range cause a rejection.

The implementation intentionally fails closed on
intermediate arithmetic overflow, even when a different
arithmetic arrangement might fit into the integer range.

## Risk Policy

A policy defines an explicitly configured risk envelope:

- Enable or disable crypto risk assessment.
- Policy version.
- Destination portfolio identity.
- Maximum permitted evidence age.
- Permitted price deviation in basis points.
- Buy-side fee buffer.
- Maximum aggregate projected spot exposure.

Each enabled product also defines:

- Exact instrument units.
- Maximum order quantity.
- Maximum conservative order notional.
- Maximum projected position exposure.

There are no permissive default product limits.

## Portfolio Evidence

A snapshot represents the independently reconciled
portfolio and market state.

The snapshot includes:

- Snapshot version.
- Portfolio identity.
- Account observation timestamp.
- Available USD balance.
- Total settled inventory for each enabled asset.
- Available settled inventory for sale.
- Independent market reference prices.
- Market observation timestamps.

Every enabled product must have a corresponding snapshot
entry, including products with zero inventory.

For exposure calculations, fractional lots must be
rounded upward.

For available inventory and available USD, quantities
must be rounded downward.

The complete_and_idle field is a trusted collector
assertion that the supplied snapshot represents a complete
spot-only portfolio without unmodeled exposures, working
orders, submission uncertainty or outstanding reservations.

The risk engine cannot independently verify this assertion.

## Risk Assessment

The review engine evaluates the following conditions:

1. Risk policy is enabled and valid.
2. Portfolio identity agrees across the policy, snapshot
   and proposed order.
3. Portfolio completeness and reconciliation are established.
4. Account and market evidence is sufficiently recent.
5. Requested product is explicitly enabled.
6. Instrument quantity and price increments agree exactly.
7. Proposed order quantity and price are positive.
8. Maximum order quantity is respected.
9. Price deviation is within the configured collar.
10. Conservative order notional is within its limit.
11. Available USD or sell-side inventory is sufficient.
12. Projected position exposure is within its limit.
13. Projected aggregate exposure is within its limit.
14. All arithmetic completes without overflow.

Failure of any condition produces a structured rejection.

Passing every condition produces an Assessment value.

## Exposure Conventions

The risk engine independently computes the actual
limit-price notional and the conservative risk notional.

For the requested asset, the conservative reference
price is:

```text
risk_price = max(independent_market_mark, limit_price)
```

The projected position assumes the order fills completely.

Other enabled products are valued using their independent
market marks.

Aggregate spot exposure is the sum of projected asset
exposures, rounded conservatively to USD cents.

The initial engine does not grant hedge offsets,
cross-product netting or diversification credit.

This is a simple spot exposure model, not a stress loss,
VaR, margin or liquidation-risk model.

## Buy-Side Cash Requirements

A buy order must have sufficient available USD for
its limit-price notional plus the configured fee buffer.

The buffered requirement is conservatively rounded upward.

The configured fee buffer is not a destination fee quote
and does not replace Pauli's venue-specific preflight.

## Sell-Side Inventory

A sell order must not exceed the available settled
inventory.

Short selling is not supported.

Projected sell-side exposure assumes complete execution.

The USD requirement returned by the initial sell-side
assessment is zero. Venue-specific fee handling,
settlement behavior and remaining exposure while an
order is working must be handled by subsequent controls.

## Pauli Integration

The integration adapter accepts an immutable Pauli
OrderIntent.

It extracts the following fields directly from the
original intent:

- Execution destination.
- Portfolio identity.
- Product identifier.
- Quantity increment.
- Price increment.
- Order side.
- Quantity in lots.
- Limit price in ticks.

The current integration supports only standalone,
post-only GTC spot limit orders on coinbase-spot.

A proposal classified as multi-leg must not be routed
through the standalone approval path.

The caller must provide an independently established
review context containing the expected proposal and
leg identifiers.

The adapter checks the review context against the
immutable intent before risk assessment.

## Approval Binding

After riskrt successfully completes its assessment,
the adapter constructs Pauli's existing RiskApproval
record.

No separate fingerprint algorithm is implemented
inside riskrt.

The approval binds the original Pauli intent fingerprint.

Changes to fingerprint-bound order fields invalidate
the approval.

The offline approval includes:

- Approval identifier.
- Intent fingerprint.
- Issuance time.
- Exclusive expiry time.

The expiry is the earliest of:

- The requested approval lifetime.
- The proposal validity deadline.
- The risk evidence validity deadline.

Pauli's maximum approval lifetime is respected.

Approval construction remains an offline trusted-caller
contract. It is not yet a cryptographically authenticated
riskrt service.

## Independent Execution Controls

Passing riskrt does not bypass Pauli's execution limits.

Pauli may independently reject an approved intent if
the order exceeds its quantity or quote notional caps.

Pauli additionally remains responsible for destination
product rules, permissions, fee evidence, available
balance validation and execution lifecycle handling.

## Initial Demonstration

The offline example uses synthetic values:

| Parameter | Value |
|-----------|-------|
| Product | BTC-USD |
| Available USD | 10.00 |
| Quantity | 0.00010000 BTC |
| Limit price | 90000.00 USD |
| Order notional | 9.00 USD |
| Fee buffer | 100 bps |
| Required USD | 9.09 USD |
| Projected BTC exposure | 9.00 USD |

The example performs:

1. Pauli intent construction.
2. Independent risk policy configuration.
3. Synthetic reconciled snapshot construction.
4. Risk assessment.
5. Exact-intent offline approval construction.
6. Pauli execution preparation.
7. Cross-system notional agreement verification.

No credentials are loaded and no order is transmitted.

## Validation

From the riskrt repository root:

```bash
cargo fmt -p riskrt-crypto

cargo test --offline -p riskrt-crypto
```

Run the separate integration workspace:

```bash
cargo fmt \
    --manifest-path integrations/pauli/Cargo.toml

cargo test \
    --offline \
    --manifest-path integrations/pauli/Cargo.toml
```

Run the offline example:

```bash
cargo run \
    --offline \
    --manifest-path integrations/pauli/Cargo.toml \
    --example spot_approval
```

The integration tests cover normalization, risk rejection,
approval issuance, exact fingerprint binding, independent
execution limits and approval expiry.

## Current Limitations

The initial implementation deliberately does not provide:

- Authenticated approval issuance.
- Durable risk approval records.
- Unique approval ID enforcement.
- Single-use approval consumption.
- Duplicate order prevention across approvals.
- Concurrent pre-trade reservation management.
- Approval revocation.
- Working order exposure.
- Partial-fill exposure.
- Futures margin and liquidation risk.
- Multi-leg spread risk.
- Automatic hedge execution.
- Live portfolio snapshot collection.

A successful offline assessment or approval must not
be interpreted as live execution authority.

Multiple approvals using the same portfolio snapshot
could otherwise overcommit available cash or exposure.

## Development Roadmap

### Phase 1: Deterministic spot risk

- Exact numeric units.
- Risk policies.
- Portfolio snapshots.
- Pre-trade assessment.
- Structured rejection reasons.

### Phase 2: Offline Pauli integration

- Immutable intent normalization.
- Fingerprint-bound approval.
- Expiry enforcement.
- Independent execution preparation.
- Integration tests.

### Phase 3: Stateful approval lifecycle

- Durable approval registry.
- Portfolio version enforcement.
- Cash and inventory reservations.
- Single-use approval consumption.
- Idempotency and reconciliation.
- Approval cancellation and revocation.

### Phase 4: Futures and multi-leg risk

- Linear futures representation.
- Contract multipliers and expiry.
- Gross and net exposure.
- Margin requirements.
- Basis and spread exposure.
- Temporary unhedged exposure.
- Partial-fill risk.

### Phase 5: Dirac integration

- Proposal-to-risk translation.
- Independent risk review.
- Multi-leg scenario assessment.
- Cost and carry context.
- Safe routing to Pauli.

### Phase 6: Operational integration

- Authenticated risk service.
- Position and execution feedback.
- Restart recovery.
- Faraday integration tests.
- Controlled live execution readiness.
