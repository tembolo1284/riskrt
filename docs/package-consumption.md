# Paired paper leg consumption

Phase 9 Batch 2 builds on a0bc5462c401717f24a456b2f3106ccfd7f42eda.
Use riskrt_crypto::collateral::durable::packages on Unix. Follow
[reservation recovery](reservation-recovery.md) for storage and ownership.

## Operating rules

1. Use one issuer per reconciled paper budget. Keep the approved request,
   trusted opening, policy version, unique history and latest confirmed
   journal sequence independently. Supply a trusted nondecreasing clock.
2. Compare the independently normalized limit order with the approved
   instruction. Check the full approval, role, client and leg IDs, product,
   quantity sign and units, scope, limit, proposal digest and post-only flag.
   The demo generates synthetic terms. No external orders are sent.
3. Either role may go first. Consume once with a unique attempt identifier.
   A successful consumption spends that role. If the caller loses a result,
   stop and inspect the history. Never repeat an uncertain submission.
4. A pending consumption blocks both new uses and release. Record paper
   acceptance only after independent positive evidence for that exact
   consumption. The API trusts the caller. A string alone proves nothing.
   Exact repeated evidence returns the prior receipt. A changed reference
   or cross-leg reuse fails. Acceptance is separate from fill accounting.
5. The second role must still be unused and strictly before expiry. Late
   evidence may resolve a pending observation without extending the deadline.
   Freeze unresolved execution uncertainty. A frozen history retains the
   entire hold and blocks subsequent evidence and consumption in this API.
6. A package that has never been consumed may still use the independently
   verified unsent release path. After any consumption all resources remain
   held until a separate terminal reconciliation proves what can be returned.

## Recovery and compatibility

Use Progress.sequence for Config::recover, inspect and inspect_progress.
It counts every durable event. Snapshot.balances.sequence counts only
balance book transitions. Status::Reserved describes the hold. Consult
progress before interpreting leg usage. Never rely on a cached receipt
as a fresh authorization.

| Event | Progress sequence | Balance sequence |
|---|---:|---:|
| Issue | 1 | 1 |
| Consume spot | 2 | 1 |
| Record spot acceptance | 3 | 1 |
| Consume linear | 4 | 1 |
| Record linear acceptance | 5 | 1 |
| Optional freeze | 6 | 2 |

R9L1 records use the same locked R9A command, receipt and checkpoint
streams. Legacy unconsumed histories retain their original bytes. Once a
leg is consumed use Batch 2 or later readers. No truncation, repair or
migration is attempted. Retain a separate recovery floor to detect rollback
of all copies. CRCs detect accidental damage. Trust in the source of the
evidence and protection of the independent copy remain essential.

## Validation and next steps

    cargo test --locked --offline -p riskrt-crypto --test leg_consumption --test leg_recovery --test leg_process
    cargo run --locked --offline -p riskrt-crypto --example package_legs -- "$(mktemp -d)/paper"

The Linux failure suite uses SIGKILL and prlimit. Existing Faraday Gates 2
and 3 cover the managed spot regression. They do not exercise two-leg
execution. Batch 3 adds the adapter below. Phase 10 starts with fills.
Hedge completion requires separate review. No live execution,
wallet posting, collateral release on fills or automatic hedge is enabled.

## Verified paper claims

Phase 9 Batch 3 uses riskrt_planck::package on Unix with Pauli
9e85841d44c93c74a0db38d5acc198a3e1000d18. Use a fresh Desk for one
dedicated pair. Keep the trusted account, opening, proposal, mapping,
nonzero managed history, login epoch and sequence floor independently.
The configured epoch must match exactly. Never treat an epoch change
as authorization to resend. The economic client IDs omit the login epoch.

1. Derive both request client IDs with client_id before registration.
   Use two dedicated clients and distinct nonzero catalog symbols under
   the same managed paper scope. Both orders are DAY limits with post-only
   disabled. Use the product name for both Pauli instrument ID and symbol,
   one lot minimum, and the universe version for the instrument version.
   A linear lot represents one contract with the exact underlying increment
   in the approved specification. No live or exchange futures support.
2. Supply stopped Pauli directories named spot and linear under a trusted
   root. Each has ids, orders, reports, claims and cancels journals with
   the .journal suffix, one registered wire ID 1 and no earlier history.
   Use trusted local storage and a single coordinating process.
3. Use Desk::create, Book::issue, then Book::consume for one role.
   The risk journal commits the exact plan digest before returning an
   unapproved Pauli plan. A human would still need to confirm it. Only the
   loopback tests simulate that action. The adapter never submits.
4. Book::record reopens all five journals per role with Pauli locks.
   Native recovery validates the claim and its report boundary. The
   pinned v1 reader also projects plan digest and clock fields from the
   locked claim because the native digest getter is private. Review the
   projection before changing Pauli versions. A completed write plus
   matching acceptance is required. Digests establish consistency only.
   The caller remains responsible for journal and clock provenance.
5. Use Desk::recover with the last confirmed Progress.sequence. Recheck
   both histories before any new use. Replay the observation only. Never
   recreate a lost plan or repeat an uncertain submission. For unresolved
   or conflicting evidence stop, preserve the original files, inspect risk
   separately with Desk::inspect and use Desk::freeze for uncertainty.
   Manual freeze is irreversible here. Keep the hold until reconciliation.
   Any fill or cancellation claim blocks new original consumption.

The R9P1 header extension pins the route in all three streams. Ordinary
Batch 2 books retain their bytes. Never use low-level issuers as a
substitute for the adapter. No wallet posting, automatic hedge or new
venue gate is included.

    cargo test --offline --locked --manifest-path integrations/planck/Cargo.toml --test package_claims --test package_claim_process

## Paired fill recovery

For unmonitored histories, after Book::record call Book::sync_fills with the
original approval. When an acceptance and fills arrive together, record
the verified acceptance first. Recovery checks evidence without writing.
Reconcile again after recovery. Never resend an order to recover evidence.

The adapter compares both locked histories with their recorded prefixes.
The pinned route, approval, role, client, order and match identify a fill.
An identical repeat is inert. Changed terms, missing history, an unknown
outcome or a cancellation require review. A fill observed before the
second leg was consumed blocks that plan immediately. Keep the entire
hold even if both orders fill or the approval expires.

Each distinct execution adds one R10F event to the three existing streams.
Use a Phase 10 reader from then on. Retain Progress.sequence externally.
Both suffixes are checked before the first write. Within a sync, order new
events by venue nanoseconds with spot first on ties and preserve client
order. Later arrivals do not rewrite earlier receipts. This is an observation
history, not a proof of inter-client timing. Each leg permits 4096 unique
fills. Stop for review on capacity, clock regression or ambiguous storage.
Discard the writer after an I/O error. Never trim a torn stream. Inspect
the last durable view with Desk::inspect_exposure if the risk streams agree.
This view alone cannot establish source completeness.

Amounts are scale 18. Quote means unsigned gross USD notional before fees.
Remaining is the unfilled target in native lots or contracts. Unmatched
exposure is the signed base sum for this package only. For example, buying
0.004 BTC then selling a 0.01 BTC contract leaves -0.006 BTC. Buying the
remaining 0.006 BTC makes the package flat. No settlement, new approval,
automatic hedging or release follows. Coinbase replay stays separate.

    cargo test --offline --locked -p riskrt-crypto --test fill_process
    cargo test --offline --locked --manifest-path integrations/planck/Cargo.toml --test package_fills

## Paper exposure monitoring

For a new paired paper history select Config::with_exposure_limits before
Desk creation. Use the same limits for recovery. R10P pins the asset,
absolute base cap (scale 18), USD cap (cents), maximum continuous duration
and mark lifetime (nanoseconds) in all three headers. Existing histories
keep their original format. These thresholds escalate observed fills.
The pre-trade limits still apply independently.

After verified acceptance and the first fill, call Book::monitor with the
approval and an independent SpotMark on every report and timer tick.
Use Unix nanoseconds and the configured price ticks. Pass None when marks
are missing. There is no background timer. The caller must verify source,
units and clocks. A successful call records evidence even on breach.
Stop for review on any error or ExposureReview::escalated(). Continue
collecting evidence. Never resend or release based on a review.

Each new observation adds R10M after its R10F events. Preserve the sequence
outside the journals. The peak includes the opening residual and each fill.
Value both peak and current absolute base at the poll mark, rounding up
to cents. This cannot detect price excursions between observations.
Size and USD alert above the cap. Time alerts at the deadline, including
without new fills. Only exact zero ends the timer. A sign change keeps it
running. The longest interval includes elapsed time before this poll.

Alerts persist even after offset and restart. Missing, stale (age at
least the lifetime), conflicting, regressing, future, zero or wrong-asset
marks and unpriceable amounts trigger market review. Late fills, unresolved
claims and a complete fill prefix interrupted before measurement flag
uncertainty. Torn streams fail recovery. Book::last_review reads historical
evidence only. Poll again after recovery. No hedge, release or posting
is authorized.

    cargo test --offline --locked --manifest-path integrations/planck/Cargo.toml --example dirac_risk_lab

## Paper hedge decisions

For a new paper history call Config::with_exposure_limits then
with_hedge_slippage(bps). R10H pins the symmetric tolerance, bounded by
the opening collar. Recover with the identical config and external sequence
floor. Older histories cannot opt in retrospectively.

After acceptance and a fill, call Book::monitor. With no outstanding alert,
submit a HedgeRequest to Book::approve_hedge against the latest review.
Pass the same approval and independently verified current terms to
Book::consume_hedge exactly once. Both calls lock and compare both original
Pauli histories. Any new fills require monitoring first. Every new poll
invalidates an unused approval. Changed marks require fresh review.
The caller owns independent price provenance and clock verification.

Only a never-consumed opposite leg qualifies. Use native signed lots or
contracts within the parent quantity and limit. Never round to a larger
hedge. Marks must cover the latest fill. The exclusive deadline must fit
the original approval, both price lifetimes and continuous exposure timer.
No adverse derivative entry slippage is funded.

Reprice the pinned opening plus observed fills and repeat with the entire
working source filled. Each case checks package and portfolio direction,
gross, delta, stress, margin, carry, cash, inventory and held collateral.
A hedge may reduce exposure without reaching zero. No crossing is allowed.
The account owner must exclude unrelated changes during this short window.
These checks cover modeled endpoints and cannot establish live balances.

R10D binds the approval or spend to the existing journals. A spend is
permanently unresolved in this batch. Inspect hedge_record after a restart
and keep monitoring. Never retry, infer a fill or release a hold from a
spend. There is no wire plan, Coinbase authorization or accounting posting.

    cargo test --locked --offline -p riskrt-crypto --test fill_process hedge_
    cargo test --locked --offline --manifest-path integrations/planck/Cargo.toml --test package_fills hedge_

## Terminal paper reconciliation

Use the locked Planck adapter for the original pair. Keep the same route,
epoch, verified clock and dedicated Pauli files. The low-level Issuer
trusts its caller. Never construct LegEnd from a timeout or an operator guess.

1. Record each acceptance with Book::record. Synchronize all fills with
   Book::sync_fills or use Book::monitor on monitored histories with fills.
   Include fills received while a cancel was in flight.
2. Call Book::reconcile_terminal with the original approval. Both histories
   must agree with the recorded fills. Require a completed submission and
   rejection, full execution, or authoritative cancellation of the exact
   remainder for each consumed leg. The other leg may be unused. A user
   cancellation needs a verified Pauli claim and confirmation. Disconnect
   requires a venue cancellation report. A rejected cancel alone proves
   nothing about the remaining order. Preserve uncertainty without retry.
3. Retain Progress.sequence externally and recover with Desk::recover.
   Read Book::terminal_receipt to recheck both histories. Progress.pending
   tracks missing acceptance even for a rejected order. Use the receipt
   for final status. An identical redelivery returns the original receipt.
   A missing or changed history blocks recovery. Desk::inspect remains
   historical only. Never reuse this opening for another package.

R10T adds one event to the existing three streams. Replay recomputes
the receipt. Use a Batch 4 reader after the first R10T record. Gross USD
is opening cash adjusted by actual spot fills before fees. Spot lots and
signed linear contracts describe the original pair only. Derivative
notional, sale proceeds and acquired inventory create no spendable credit.

| Original pair evidence | Change to the existing hold |
|---|---|
| No fills and all uses resolved | Return the full hold once |
| Matched fills with clean evidence | Return cancelled spot lots or their value at the buy limit |
| Residual, alert, stale monitored mark or spent hedge | Keep the entire hold |
| Missing, contradictory or incomplete evidence | Refuse closure and preserve the hold |

For a monitored partial return the last review must still be current
and strictly inside the mark lifetime. After any fill retain executed
principal or inventory, price improvement, fee buffer and collateral.
A late buy taking the total to 0.006 BTC against 0.004 BTC sold leaves
+0.002 BTC. Continue monitoring. A separate HedgeUse stays unresolved
across restart. An unused hedge approval can no longer be spent.
This transition sends no orders and makes no wallet or settlement posting.

    cargo test --locked --offline -p riskrt-crypto --test fill_process terminal_
    cargo test --locked --offline --manifest-path integrations/planck/Cargo.toml --test package_fills terminal_

## Independent paper hedge recovery

The two-client procedure above leaves a consumed hedge unresolved.
Never attach a new order to that spend. A new three-client history starts
with Desk::new_with_hedge. Follow the [Batch 5 procedure](crypto-roadmap.md#batch-5-independent-paper-hedge-execution-and-handoff).

Book::reconcile_terminal preserves the original pair receipt. Once all
three locked histories agree, Book::reconcile_hedge records the combined
outcome. Read Book::hedge_history after recovery with an R10X-capable
reader and the retained sequence floor. Missing evidence blocks closure.
Never retry an uncertain submission.

The combined receipt can show zero net exposure while the original hold
remains frozen. Settlement still requires separate evidence for fees,
funding, collateral and ledger postings. No live authority follows.

## Phase 11 Batch 9

Use Issuer::linear_fees for one terminal paper package with original
linear fills, no spent hedge and no later events. Time is Unix seconds.
Both normalized statements must identify the same scope, contract,
approval, signed order quantity, terminal sequence and linear LegEnd.
Pin the two source IDs independently. The caller authenticates both
sources, the contract mapping, the terminal evidence and completeness.

Each match requires a fee ID, the exact PairFill and a signed USD18
amount. Cash repeats the match, fee ID and amount with its own ID.
Negative pays, positive receives. Include explicit zeros. Exact retries
collapse. Limit each feed to 8192 rows. Nonzero IDs are unique per
feed in this order. Check both gross sides before taking the net.
Recompute notional from ticks and contract units. No rate inference.

Retain the full binary R11L1 checkpoint independently with the opening,
source pins, statements and journal cut. Config::replay_linear_fees
opens all three journals read-only and compares regenerated bytes in
fill order. The checkpoint uses little-endian integers and length-prefixed
text. The linear_fees test checks an independent synthetic fixture, a
process restart, changed references, overflow and torn journals.

No spot fees, hedge fees, funding, P&L, position changes, cash posting,
hold release or trading authority. A frozen package stays frozen.

## Phase 11 Batch 10

Issuer::hedged_fees reviews a terminal paper package with one filled
or partially filled original order, the opposite original leg unused
and one terminal completion hedge. Either market can be the hedge.
Use Unix seconds. Authenticate both feeds and pin the same distinct
source IDs for both orders. Each OrderCut names the scope, market and
units, approval, signed order quantity, terminal sequence and LegEnd
for that order. Use spot lots or linear contracts as applicable.

Apply the Batch 9 row rules separately to each history. Match IDs
are order-local. A fee ID or cash movement ID can occur on only one
order within its feed. Include explicit zeros for free fills. A hedge
with no fills needs two empty settled statements with zero totals.
Check both notionals independently and add gross debits and credits
with checked arithmetic before computing the combined signed net.

Retain the R11H1 bytes independently with the configuration, source
pins and statements. They bind the unused leg digest, hedge attempt,
acknowledgement reference if any, timestamps, both length-prefixed
R11O1 reports in original then hedge order, and totals. Use
Config::replay_hedged_fees to rebuild from all three journals read-only.
The Batch 9 R11L1 format is unchanged. This review neither authenticates
sources nor deduplicates across packages. It posts no cash, releases
no hold and grants no trading authority.

## Phase 11 Batch 11

Give one Unix Registry exclusive ownership of a paper ledger scope
and a fixed pair of independently trusted fee and cash sources. Persist
its unique nonzero history and Policy separately. Use two new private
directories on independent storage. Never split a payment namespace
between writers or reset a full registry.

Authenticate and retain statements, package journals, configuration
and the independent Batch 9 or 10 checkpoint. Claim::linear and
Claim::hedged recheck these inputs under read-only package locks.
Archive the intended claim before registration. Retain the original
acceptance order, excluding retries. Identical package approvals and
checkpoint bytes return false. Changed evidence for an accepted key,
overlapping approvals or reused fee or movement IDs fail. Each source
has its own ID space. Match IDs remain local to each order. All fills
count, including zeros. Limits are 4096 packages and a configured
1 to 65536 rows. Totals are gross USD18 debits, credits and signed net.

Each fees.bin stores a policy header, checkpoint chunks and a totals
record per accepted package. Rebuild the complete ordered claim list
from independent evidence before Registry::recover. Both files must
match every record and end at the same cut. After an uncertain write,
stop and review the pending claim against both copies. Never truncate,
repair automatically or lower the retained cut. Simultaneous rollback
of all evidence cannot be detected locally.

This registry records reviewed fees. Source authentication, distributed
ownership, cash posting, P&L and hold release remain separate.

## Phase 11 Batch 12

Use fees::registry::Policy::reconcile_cash with the complete ordered
Batch 11 archive and both closed journals. Authenticate a separate
settled USD18 fee account statement. Independently pin its source,
exact version, opening atoms and age limit. Supply Unix nanoseconds.
The snapshot must cover every reported order end. Bind the registry
history, scope, fee and cash sources and package count.

Match every movement once by cash ID with its fee, approval, match
and signed amount. Preserve explicit zeros without a posting. Debit
fee expense and credit cash for fees. Debit cash and credit rebate
income for rebates. Apply each package net atomically in acceptance
order. Every balance must fit unsigned USD18. Compare both gross
sides and closing cash. This is an isolated fee account, with no
funding, trading proceeds, collateral, hold release or spend authority.

Retain Book::checkpoint independently. R11C1 contains the account,
policy, statement cut and totals followed by length-prefixed R11L1
or R11H1 checkpoints. Rebuild with the retained inputs and verify
before use. For historical replay retain the original review time.
Recheck freshness for current use. No journal format changes.

    cargo test --locked --offline -p riskrt-crypto --test linear_fees --test fill_process -- --nocapture
