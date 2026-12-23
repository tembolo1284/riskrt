# Pauli Planck and riskrt Paper Integration

## Purpose

The riskrt-planck integration workspace connects Pauli's
durable Planck order registrations and execution reports
to riskrt's unified paper portfolio coordinator.

The adapter provides:

- Exact instrument and order normalization.
- Scope-preserving execution identities.
- SHA-256 binding fingerprints.
- Portfolio-aware risk admission.
- Single-use risk approval consumption.
- Execution evidence normalization.
- Fixed-point portfolio accounting.
- Cross-journal restart recovery.
- Duplicate execution protection.
- Persistent reconciliation halts.

## Workspace

The adapter is a standalone integration workspace:

    integrations/planck

It depends on:

- riskrt-crypto
- pauli-core
- pauli-planck
- planck-wire
- sha2

The existing riskrt workspace and Coinbase-oriented
integration workspace do not depend on this adapter.

## Component authority

### Pauli

Pauli owns:

- Exact registered order instructions.
- Numeric Planck client identifiers.
- Instrument metadata and versions.
- Venue report persistence.
- Report sequence validation.
- Economic order reconstruction.
- Supervised paper execution plans.
- Durable submission claims.

### riskrt

riskrt owns:

- Portfolio risk assessment.
- Approval issuance.
- Accounting reservations.
- Approval consumption.
- Cash and inventory accounting.
- Terminal reconciliation.
- Reconciliation-required state.

The two journals have distinct responsibilities.

This adapter does not claim distributed atomicity
between the Pauli and riskrt journals.

## Instrument mapping

Supported economic destination symbols are:

- BTC-USD
- ETH-USD
- SOL-USD

Numeric Planck symbol identifiers do not establish
the economic identity of an instrument.

An explicitly configured Pauli InstrumentSpec
establishes the destination symbol, base quantity
increment, price increment, and minimum quantity.

The existing fictional PAPER-ASSET-USD instrument
must not be silently interpreted as cryptocurrency.

## Scope mapping

The riskrt venue identifier is:

    planck:<instance-id>

Account and portfolio identifiers are preserved.

Only Pauli's Paper execution environment is accepted.

OfflineSimulation and Live environments are not
automatically treated as paper trading.

## Fingerprint

The binding fingerprint uses SHA-256 with domain:

    riskrt-pauli-planck-binding-v1

The fingerprint covers:

- Venue instance.
- Account identity.
- Portfolio identity.
- Approval identity.
- Client order identity.
- Proposal and leg identities.
- Instrument identity.
- Destination symbol.
- Quantity and price increments.
- Minimum order quantity.
- Historical instrument metadata version.
- Original registration report boundary.
- Planck session client identity.
- Planck session epoch.
- Exact registered wire-order bytes.
- Maximum fee budget.
- Requested approval expiry.
- Report clock mapping.
- Zero-actual-fee paper convention.

Variable-length fields are length-prefixed.

The current report cursor is not included because it
advances during execution.

The original registration remains immutable.

The fingerprint is a deterministic correlation
mechanism, not cryptographic approval authentication.

## Admission

The integration reconstructs the Pauli order book from
the registration and report journals.

It accepts a registered order only when the currently
observed lifecycle state is Created.

The exact normalized order is passed to riskrt together
with independently supplied market evidence.

The riskrt coordinator establishes its own cash,
inventory, and portfolio risk snapshot.

The maximum fee budget supplied in the correlation must
match the risk policy-derived fee reserve.

Successful admission durably establishes both approval
and resource reservation.

## Approval consumption

Before consumption, the adapter reconstructs and
validates the original immutable order fingerprint.

riskrt checks:

- Approval identity.
- Complete normalized intent.
- Approval lifecycle.
- Exclusive expiry.
- Active reservation.
- Reconciliation halt state.

The returned receipt is not a network submission.

Pauli's existing paper plan validation, operator
confirmation, session readiness checks, and
one-send claim remain necessary.

The current adapter does not modify Pauli's TCP
submission implementation to enforce the riskrt
permit. That orchestration integration remains a
separate development milestone.

A Created order does not prove that submission
never occurred.

## Execution evidence

Execution evidence is reconstructed from the
Pauli ReportJournal in original report sequence order.

The ReconciledBook validates:

- Order identity.
- Acceptance identity.
- Execution identity.
- Quantity conservation.
- Leaves quantity.
- Limit price compliance.
- Lifecycle transitions.
- Duplicate report consistency.

The adapter independently establishes:

- Exact risk intent correlation.
- Stable execution identifiers.
- Exact quote accounting amounts.
- Report timestamp conversion.
- Previously applied execution prefix consistency.

## Time conversion

The adapter does not assume an undocumented venue
timestamp unit.

A trusted ReportClock configuration supplies:

- Venue timestamp origin.
- Corresponding Unix seconds.
- Venue timestamp ticks per second.

The mapping is part of the immutable intent
fingerprint.

A changed mapping causes intent verification failure.

Clock wraps, epoch changes, invalid offsets, and
unestablished time domains require reconciliation.

The included fixture uses a synthetic clock mapping.

## Fees

Current Planck execution reports do not supply
execution fee amounts or fee currencies.

The version-one paper integration explicitly models
zero actual execution fees.

The pre-trade risk policy may still reserve a
conservative maximum fee budget.

This fee convention cannot be reused for a real
exchange execution adapter.

## Terminal reconciliation

Supported automatic terminal transitions:

- Fully filled order.
- Explicitly cancelled remainder.

A venue rejection is not automatically reconciled
because the inspected Planck rejection message does
not include an authoritative timestamp.

The reservation is retained and reconciliation is
required until adequate evidence is available.

Missing reports, missing acknowledgments, and
registered-but-unobserved orders do not establish
NotSubmitted.

## Recovery

Pauli and riskrt recover independently.

The riskrt approval is compared against the recovered
Pauli order registration.

The adapter reconstructs the complete normalized
execution history and compares it against the exact
already booked execution prefix.

If the prefix matches, previously applied fills are
idempotent.

If the recovered evidence is older than or conflicts
with the accounting history, riskrt establishes a
durable reconciliation halt.

Each new fill is committed independently.

A crash between fills is recovered by replaying the
complete normalized execution history.

Terminal reconciliation occurs only after all
normalized fills have been applied.

## Validation scenario

Opening portfolio:

    Settled USD: 100.00
    BTC inventory: 0

Registered paper order:

    Product: BTC-USD
    Quantity: 0.001 BTC
    Limit price: 50000.00 USD
    Maximum principal: 50.00 USD
    Maximum reserved fee: 0.50 USD

Partial fill:

    Quantity: 0.0004 BTC
    Execution value: 20.00 USD
    Actual simulated fee: 0.00 USD

After partial fill:

    Settled USD: 80.00
    Reserved USD: 30.50
    Available USD: 49.50

After cancellation of the remainder:

    Settled USD: 80.00
    Reserved USD: 0.00
    Available USD: 80.00
    BTC inventory: 0.0004

Expected coordinated journal sequence:

    1 Genesis
    2 Admission
    3 Consumption
    4 Fill
    5 Terminal

Repeated recovery and reconciliation do not append
another event.

## Current limitations

- Paper trading only.
- Spot instruments only.
- One active riskrt order per account scope.
- Explicit zero actual paper execution fees.
- Synthetic report timestamps in the fixture.
- No automatic timestamp-less rejection settlement.
- No network execution in the integration example.
- No enforced risk gate in Pauli's TCP send path yet.
- No distributed transaction or fencing.
- No live Coinbase execution approval.

The integration example uses genuine Pauli durable
registration, report, and reconstruction APIs but
injects synthetic reports.

A subsequent Faraday integration will exercise actual
Planck loopback execution and process interruption.

## Validation

Generate the local integration lockfile:

    cargo generate-lockfile --offline \
        --manifest-path integrations/planck/Cargo.toml

Format and test:

    cargo fmt \
        --manifest-path integrations/planck/Cargo.toml

    cargo test --offline --locked \
        --manifest-path integrations/planck/Cargo.toml \
        --all-targets

Run the example with a new state directory.

Inspect the resulting riskrt journal using the
existing riskrt-paper executable.
