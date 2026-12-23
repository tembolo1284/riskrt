# Cryptocurrency Paper Trading Integration Bridge

## Purpose

The paper bridge exposes riskrt's unified paper risk
and portfolio coordinator to external orchestration
components.

The initial integration targets are:

- Dirac.
- Pauli.
- Planck.
- Faraday.

The bridge provides a local Rust API and a standalone
command-line executable.

It does not submit external exchange orders.

## Executable

    riskrt-paper <journal-path> <request-path>

The journal path is selected by the local operator or
trusted orchestration component.

The external request does not select a filesystem
location.

Each invocation processes one request artifact and
returns one JSON response.

Successful execution returns exit code zero.

Unsuccessful or ambiguous execution returns a nonzero
exit code.

## Request format

Version one uses magic:

    RRPC0001

A request contains:

    8-byte magic
    u32 little-endian payload length
    encoded request payload
    u32 little-endian CRC32

The maximum complete request size is 4112 bytes.

The request payload begins with an eight-byte sequence
field, which must be zero.

Journal sequence numbers are assigned exclusively by
the journal owner.

A request must contain exactly one frame.

Trailing bytes, oversized records, truncated frames,
invalid encodings, and checksum mismatches are rejected.

CRC32 provides accidental corruption detection.

It does not authenticate the request sender.

## Commands

### Create

Creates a new coordinated paper journal.

The genesis establishes:

- Paper account scope.
- Product metadata.
- Opening cash.
- Opening inventory.
- History capacity.
- Immutable risk policy.

An existing journal cannot be overwritten.

### Admit

Requests risk assessment and portfolio reservation.

The command contains:

- Immutable paper order intent.
- Proposal identity.
- Leg identity.
- Approval identity.
- Expected market evidence.
- Synthetic or trusted local command time.

Successful admission durably creates the approval and
the accounting hold in one transaction.

An exact repeated request returns its historical
admission receipt.

### Consume

Consumes one previously issued approval.

The command must contain the exact admitted intent.

Consumption is single use.

A duplicate consumption attempt is rejected.

An approval query or admission receipt must never be
treated as a fresh execution permit.

### Fill

Applies correlated execution evidence.

The order must have a previously consumed approval.

Execution evidence includes exact quantity, price,
quote amount, fee amount, scope, and execution identity.

Exact historical duplicates do not append additional
journal records.

Conflicting evidence may persist a reconciliation halt.

### Terminal

Reconciles cumulative execution evidence.

Successful terminal reconciliation releases only the
unused reservation resources.

Historical duplicate terminal evidence is idempotent.

### Status

Returns the current coordinated portfolio status.

This operation uses shared-lock read-only inspection.

The expected account scope must match the journal.

### Approval

Returns the current lifecycle state of one approval.

An unknown approval returns a null receipt.

The initial implementation recovers under exclusive
journal ownership but does not append or modify records.

## Response format

Successful responses include:

    schema
    status
    action
    newly_committed
    journal_sequence
    portfolio
    receipt

The response schema identifier is:

    riskrt-paper-response-v1

Financial quantities and accounting amounts use decimal
integer strings.

Sequence numbers, timestamps, and versions also use
decimal integer strings.

Boolean fields use JSON booleans.

USD accounting amounts have 18 decimal places.

Base asset amounts use product-specific quantity scales.

Prices use the configured product tick representation.

No floating-point conversion is required.

## Newly committed flag

The newly_committed field distinguishes a successful
new durable event from an idempotent historical response
or read-only query.

An exact duplicate fill returns:

    newly_committed = false

Its receipt may contain an older accounting version
than the current portfolio status.

This is intentional.

The historical receipt describes the original accepted
operation.

The portfolio field describes the current state.

## Error responses

Error responses include:

    schema
    status
    code
    message
    requires_status_check

A failed command does not necessarily mean that the
journal was unchanged.

Examples include:

- Evidence rejection with a durably committed halt.
- Ambiguous synchronization failure.
- Process failure after durable commit.
- Loss of standard output after durable commit.

The caller must establish current state before further
execution decisions.

## Recovery contract

If an admission response is lost, the exact same
admission request can be used to obtain the historical
receipt, subject to journal recovery.

If a consumption response is lost, the caller must not
blindly transmit the order.

The caller must query the approval lifecycle and
reconcile its own durable execution state.

A consumed approval is not evidence that an order has
actually reached the matching engine.

A missing response is not evidence that an order was
never transmitted.

## Scope enforcement

All commands identify a paper account scope.

The bridge rejects live account environments.

Recovery validates the expected scope against the
journal.

A caller cannot adopt another account's journal merely
by supplying a different account identity.

## Market evidence

The bridge carries normalized market evidence to the
risk coordinator.

The coordinator validates completeness assertions,
units, source sequence, observation freshness, and
risk limits.

The bridge does not independently authenticate the
market data source.

Maxwell or another trusted market data adapter must
establish the evidence's provenance.

## Pauli responsibilities

Pauli must maintain the relationship between:

- Dirac proposal.
- Immutable execution intent.
- riskrt approval.
- Client order identity.
- Planck order identity.
- Execution identity.
- Terminal evidence.

Pauli must durably establish execution state before
making submission or recovery decisions.

It must not interpret a historical admission receipt
as authority to submit again.

The v1 bridge is paper-only.

It must not be connected directly to the Coinbase live
execution transport.

## Faraday responsibilities

Faraday may use the bridge to test:

- Artifact-based orchestration.
- Independent process invocations.
- Journal recovery.
- Duplicate delivery.
- Correlated execution evidence.
- Failure handling.
- Deterministic results.
- Portfolio accounting consistency.

## Performance scope

The first implementation recovers journal state for
each command.

This is suitable for initial correctness-oriented paper
integration and development.

It is not the intended low-latency execution path.

A future service will maintain one authoritative
in-memory coordinator, use a bounded command queue,
and expose controlled IPC or another transport.

The service must preserve the same durable transaction
and ownership semantics.

## Security scope

The bridge assumes local, trusted orchestration.

It does not provide:

- Network authentication.
- Remote authorization.
- Cryptographic approval signatures.
- Untrusted user isolation.
- Distributed journal fencing.
- Trusted wall-clock attestation.
- Live venue connectivity.

Malformed request artifacts are rejected before
dispatch. They do not automatically create a ledger
reconciliation halt.

An execution orchestrator must preserve and investigate
any evidence that cannot be decoded or accepted rather
than silently discarding it.

## Validation

Generate deterministic request artifacts:

    cargo run --offline --locked \
        -p riskrt-crypto \
        --example paper_bridge \
        -- artifacts/example-requests

Run each artifact using the riskrt-paper executable.

The expected final paper journal sequence is six.

The final available USD balance is $29.30.

The final settled USD balance is $79.80.

The final BTC inventory is 0.0004 BTC.

The second synthetic paper reservation remains active.

No external exchange order is transmitted.
