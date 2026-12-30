# Paper funding evidence

Phase 11 Batch 4 builds on 955c761. Run the fixture with

    cargo run --offline --locked -p riskrt-crypto --example funding

Supply the saved checkpoint path as the sole example argument after -- to
replay the same synthetic statements. Tests use an independent golden file.

Use riskrt_crypto::funding::reconcile for a complete, closed interval of one
USD linear perpetual. The caller provides an independently trusted Cut,
current Unix time in seconds and two normalized settled statements.
Bind each to the paper venue, account, portfolio, contract, units, window
and its own source. Distinct source IDs alone cannot establish independence.
The adapter must verify provenance, completion, mapping and denomination.

Require one payment and one matching cash reference for every scheduled
endpoint in (after, through], including zero. The cash record repeats the
payment ID, start, end and signed USD amount. Reject mixed, provisional or
reversed statements before normalization. No interpolation, extrapolation
or forecast substitutions. Amounts are scale-18 atoms. Positive means a
credit to this account. Gross sides use checked u128 sums. Convert only
the final difference to i128. Verify gross sides on both statements.

At most 4096 periods and 8192 input rows per side. Exact repeats collapse.
A different row at one endpoint, a reused reference across periods or an
unmatched row blocks the report. Reference uniqueness is per feed within
the window. The v1 economic key contains the paper venue, account, portfolio,
product and settlement endpoint. All identifiers are printable ASCII without
whitespace. This model permits one net payment per product per endpoint.
A changed amount or reference must never create a second payment.

Retain the full R11F1 checkpoint independently at a trusted cut. Recovery
requires the two original statements and compares all normalized records,
metadata and totals exactly. Ordering and identical retries may differ.
A regenerated checkpoint cannot establish freshness. A complete shorter
history cannot prove the original cut. Use the Batch 5 registry for overlaps.

This pure review has no journal writer, venue transport, wallet posting,
collateral update, hold release or approval path. Phase 7 remains a forecast.
Actual source authentication, corrections and financial posting remain open.

## Phase 11 Batch 5

On Unix, funding::durable::Store indexes one synthetic series. Keep its
nonzero history ID, original first Cut and highest confirmed unique event
count independently. Use a single trusted owner, private local storage
with working file locks and fsync, and disjoint new directories. Retain
the copy separately. Different paths cannot guarantee physical isolation.

Create once. The first window must match the first Cut. Later reviews
must preserve venue, account, portfolio, contract, interval and source
bindings. Each window passes Batch 4 reconciliation. For a duplicate,
compare the entire payment and cash reference. Every new endpoint must
extend the contiguous series. Neither feed can reuse IDs across endpoints.
Reject conflicts, gaps, corrections and overflow before any append.
Ingest returns the number of newly recognized endpoints. View reports
gross debits and credits and signed net USD atoms. Never add view totals
from overlapping windows. The 65536-event limit requires separate planning
for rotation. Batch 4 limits still apply per input.

Each extension records a summary followed by chunks of up to eight new
movements. The files events.bin and retained.bin have different
magic values and the existing sequenced CRC frames. Compare every frame,
rebuild both ID indexes, and recompute every summary during recovery.
Retain the count after each success. An exact retry writes no frames.
A fully persisted extension may survive a lost reply. Recover with the
trusted minimum before redelivery. A partial write poisons the handle.
On disagreement preserve both histories and stop. Never trim either
file, repair from the other alone or lower the external minimum.

The files capture normalized economic evidence only. Retain original
source statements separately. Neither CRC nor a minimum count detects
a coordinated same-length rewrite of both copies. Trusted external
evidence is still required. No wallet, collateral, approval or venue
operation follows. This is local deduplication within one history.

Use the funding_registry example with create, extend and retry in separate
processes under the same fresh directory. The fixture adds 3, 1 and 0
events. Four distinct periods leave a net credit of one USD atom.
