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
history cannot prove the original cut. Keep overlapping windows separate
until a durable cross-window registry can check their common events.

This pure review has no journal writer, venue transport, wallet posting,
collateral update, hold release or approval path. Phase 7 remains a forecast.
Actual source authentication, corrections and financial posting remain open.
