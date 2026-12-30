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

## Phase 11 Batch 6

Use integrations/funding on Unix for offline paper statements. Its Registry
owns a Batch 5 store. Only this adapter verifies the detached signatures.
An existing unsigned store on its own cannot establish provenance.

Pin the Series, both Ed25519 public keys and highest confirmed period count
outside both journals. Use distinct keys and independently establish who
owns each source. Never take keys from the message. Bind one immutable
mapping per history. This verifies the configured signers of a synthetic
format. Venue authenticity, key provisioning, revocation, freshness beyond
the caller's cut and real-world source independence are external duties.

### R11S1 signed bytes

Use exact ASCII with one space between fields and LF after every line.
Numbers are canonical decimal without padding, plus signs or negative zero.
Identifiers are printable ASCII without whitespace, 1 to 128 bytes.
Each role signs its own entire statement, including row order and final LF.
The 64 signature bytes travel separately. Limit each input to 3 MiB,
8192 rows and 4096 intervals. The header has the following fields in order.

    R11S1 role history funding_id cash_id paper venue account portfolio product asset_pair perp quantity_atoms quantity_scale price_atoms price_scale after through interval USD 18
    settled row_count gross_debit gross_credit
    start end payment_id signed_usd_atoms

Use funding or cash for role. Append a cash movement ID to each cash row.
Times are Unix seconds. Amounts are USD atoms. The caller supplies the
expected (after, through] range. Only settled records can extend history.

### Corrections and restarts

A signed correction or reversal in place of settled, or conflicting
redelivery of an existing endpoint, requires manual review. Reject the
whole window, including new rows. Preserve the original records and both
incoming statements. The operator must suspend the affected feed pending
investigation. Batch 7 adds a durable stop. No automatic
amendment, compensation, posting, hold release or execution is supported.

Archive the original signed inputs outside the journals before ingestion.
Retain the ordered list of extensions and the count separately. A delivery
that adds zero periods needs no replay entry. After a lost reply, include
a pending extension only if it matches the recovered history. Never lower
the independent count. Recovery checks every signature and reconciled
movement, including overlaps, against the recovered registry without
appending. It requires full coverage starting at the first cut. Stop on
any discrepancy. Equivalent signed inputs can establish the same movements.
Exact delivery history still depends on the external archive.

Run the signed example with create, extend and retry on one fresh directory.
The public test fixtures use synthetic signatures generated independently
with Python cryptography. All test keys are public and unsuitable for use
outside these fixtures.

## Phase 11 Batch 7

Use fresh private directories and a new history ID for the signed R11G1
profile. All four files bind the series and both ordered public keys.
The unsigned Store keeps its existing format. Never upgrade older journals
in place or treat a missing review file as clearance.

Archive each signed pair before delivery. Both signatures, headers, row
syntax and the elapsed interval grid must pass before an explicit correction
or reversal can stop the history. The notice rows never enter accounting.
For settled statements a conflicting duplicate endpoint or a reconciled
rewrite of accepted history also stops intake. Other invalid inputs are
refused without creating a review record.

Each review.bin has its own role and uses the existing locked, sequenced,
synced frames. The first stop appends the funding and cash signatures and
accepted totals to both files. ManualReview blocks all further deliveries,
including retries. Use suspended() and view() for diagnosis. There is no
release, amendment, cash posting or execution path.

Retain the exact first dispute, accepted count and ordered extensions
independently. Use recover_suspended with those inputs after a stop.
It rechecks the original signatures and trigger and can only recover a
blocked history. Ordinary recovery refuses a recorded stop. A count alone
cannot detect coordinated rollback of both review files. Never discard the
external dispute or fall back to ordinary recovery after a failed check.

On an uncertain write or lost reply, suspend intake externally and preserve
all files and pending evidence. A crash before the first durable write can
leave no local trace. Never infer clearance from a missing acknowledgement.
Keep incomplete or divergent histories offline for investigation.

For a synthetic restart run signed create, then review stop and review
recover in separate processes on the same directory. The fault action
requires a disposable second fixture and a Linux file size limit.

## Phase 11 Batch 8

Use Trust::with_reviewer before creation for R11G2. Pin a distinct third
Ed25519 public key independently of the delivery and decision. Establish
reviewer independence externally. Use fresh private directories and a
unique history ID. R11G1 stays readable with its original two keys.
No in-place upgrade or reviewer substitution is supported.

After a stop, retain the accepted count, ordered signed extensions, first
dispute and a nonzero u128 ticket independently. Open Case with that
evidence and no prior decision only for a pending case. The reviewer
checks the original records and independently reconstructs the message.
The only decision upholds the accepted history and rejects the disputed
replacement. The history remains frozen even after closure.

### Signing bytes

Use ASCII R11D1 uphold-and-close followed by one NUL, the ticket and a
32-byte SHA-256 digest. Encode integers big-endian. The ticket and
history are u128. The digest covers these fields in order.

1. History, then the raw funding, cash and reviewer keys, 32 bytes each.
2. First after, first through, accepted count, accepted through and
   extension count, all u64.
3. Gross debit and credit as u128, then net as two's complement i128.
4. Ordered extensions followed by the original disputed delivery.
   For each delivery include funding then cash. Each contributes its
   u64 byte length, exact statement bytes and 64-byte signature.

Retain the detached reviewer signature externally before calling uphold.
Each review journal appends one D frame with ticket and signature after
the original R frame. Exact retries write nothing. For closed replay pass
the retained signature to Case::open. It rechecks both sources, the
dispute, the two journals and the reviewer signature. Raw storage claims
alone establish no authority.

Never drop an external decision pin to recover an earlier state. A
coordinated rollback of both copies requires independent evidence to
detect. If a write is uncertain preserve all evidence, keep the history
offline and investigate. No automatic recovery from a partial decision,
cash adjustment, hold release, posting or execution is authorized.
