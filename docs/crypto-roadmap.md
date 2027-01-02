# riskrt Cryptocurrency Development Roadmap

Last updated: 2026-12-30
Development session: Part 3, Phase 11 portfolio snapshots
Ecosystem integration design: Revision 0.5

Cross-project priorities are governed by the canonical
integration design maintained in Faraday.

The cryptocurrency development phases in this document
are distinct from the ecosystem integration gates.

## 1. Mission

Develop riskrt into a deterministic, real-time,
multi-asset portfolio risk engine supporting traditional
financial instruments and cryptocurrency markets.

riskrt is responsible for:

- Independent portfolio risk assessment.
- Pre-trade risk limit enforcement.
- Durable resource reservations.
- Bounded, single-use execution approvals.
- Portfolio accounting and reconciliation.
- Exposure and sensitivity aggregation.
- Scenario analysis.
- Continuous risk publication.
- Deterministic recovery.

Strategy generation, venue execution transport and
instrument valuation remain separate responsibilities.

riskrt must support the existing fixed-income
infrastructure while expanding into cryptocurrency,
derivatives and eventually additional asset classes.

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
- Single-writer ownership of durable account state.
- No silent reconciliation failures.
- Separation of analytics from execution authority.
- Separation of paper and live trading environments.
- Explicit support for partial and uncertain execution.
- Stable economic identities across verified recovery.
- No automatic repetition of ambiguous submissions.

Research proposals, market observations and valuation
results do not independently authorize execution.

Unknown execution outcomes retain their relevant holds
until authoritative reconciliation resolves them.

## 3. Current development status

Status definitions:

- Validated: implementation and reported local or
  integration validation completed.

- Implemented: functionality delivered, with final
  regression confirmation still outstanding.

- Active: current ecosystem integration priority.

- Parked: deferred until a required integration
  milestone is complete.

- Planned: future development.

| Phase | Description | Status |
|---|---|---|
| 1 | Spot pre-trade risk and approval issuance | Validated |
| 2 | Durable spot reservations and accounting | Validated |
| 3 | Dirac-Pauli-Planck paper integration | Validated baseline; integration expanding |
| 4 | Combined spot and linear futures exposure | Validated |
| 5 | Basis stress and indicative margin | Validated |
| 6 | Multi-leg fill endpoint risk | Validated |
| 7 | Funding and financing forecasts | Implemented |
| 8A | Stressed collateral adequacy | Implemented |
| 8B | Cash and collateral reservation model | Independent paper checkpoints implemented |
| 9 | Durable multi-leg approval issuance | Paper issuance, consumption and verified claims implemented |
| 10 | Partial-fill hedge completion and recovery | Validated for paper hedge replay. Managed paired execution remains open. |
| 11 | Realized funding and settlement accounting | Paper diagnostics implemented. Postings planned. |
| 12 | Options and volatility risk | Planned |
| 13 | Portfolio scenario revaluation | Planned |
| 14 | Continuous real-time crypto risk streaming | Planned |
| 15 | Multi-venue portfolio risk | Planned |
| 16 | Controlled production integration | Planned |

## 4. Completed foundations

### Phase 1: Spot pre-trade risk

Supported products:

- BTC/USD.
- ETH/USD.
- SOL/USD.

Capabilities:

- Exact quantity and price normalization.
- Maximum order quantity and notional.
- Per-asset exposure limits.
- Aggregate gross exposure limits.
- Cash and inventory sufficiency.
- Fee buffers.
- Price collars.
- Market evidence freshness.
- Risk kill switch.
- Expiring execution approvals.

### Phase 2: Durable spot accounting

Capabilities:

- Cash and inventory reservations.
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

Execution workflow:

    Dirac
      -> riskrt
      -> Pauli
      -> Planck
      -> reconciliation
      -> portfolio ledger

Responsibilities:

- Dirac produces reproducible research proposals.
- riskrt independently evaluates and reserves risk.
- Pauli binds execution to the approved intent.
- Planck provides authoritative paper execution.
- riskrt reconciles execution evidence.

Requirements:

- Preserve proposal identity and order instructions.
- Reject incompatible instruction versions.
- Bind exact quantity and price units.
- Reject duplicate transmission.
- Retain reservations during uncertain execution.
- Verify terminal execution and cancellation evidence.
- Reconcile portfolio balances after restart.

The earlier combined paper laboratory passed.

Native Dirac v2 intake has subsequently been
implemented and functionally validated.

Gate 2 established managed identity and client restart.
Gate 3 validated a verified venue restart in one single-shard paper history.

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

Margin rates remain explicitly configured assumptions,
not authoritative venue margin rules.

### Phase 6: Multi-leg endpoint risk

Evaluate:

- Existing portfolio.
- Spot leg filled.
- Futures leg filled.
- Both legs filled.

Detect temporary unhedged exposure even when the
completed package has zero net underlying delta.

Endpoint analysis does not establish safety for every
intermediate partial-fill combination.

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

## 5. Ecosystem integration gates

Only one integration gate should be active at a time.

Do not expand the reservation or accounting model
while the existing cross-system execution and
recovery contracts are being validated.

### Gate 1: Native Dirac proposal intake

Closed. Faraday records all 66 integration tests, Clippy and five refusal diagnostics.

Validated on December 24, 2026.

Native schema:

    dirac-paper-day-handoff-v2

Required instruction:

    limit-day
    post_only=false

The riskrt reader uses Dirac's own DayHandoff decoder
and reproduction API.

The historical riskrt wrapper:

    dirac-planck-day-limit-v1

remains readable through a separate historical type.

It cannot be converted into a new admissible native
DAY proposal.

The original v1 post-only GTC artifact remains valid
research provenance where appropriate, but cannot be
accepted as a standalone DAY execution instruction.

Implemented boundaries:

- Native proposal identity preservation.
- Original research proposal identity preservation.
- Strict run and account validation.
- Exact instrument version validation.
- Exact quantity and price validation.
- Independent recorded replay clock.
- Source and receipt freshness validation at review.
- Exclusive proposal expiry.
- Bounded paper authorization lifetime.
- Maximum five whole seconds, rounded down.
- Rejection of zero remaining authorization lifetime.
- External-file ingestion without fixture fallback.
- Read-only acceptance receipts.

Native sequence 2 proposal ID:

    7879b57e2b2a8465ee6f405f01ef6bb96eeb917932f358025b27b2f014933310

Native sequence 7 proposal ID:

    0f31350bbd4125fcfd67a94113ea8a2cb91c93d0e5c79cd8795f34a64e725b03

Both native proposals represent:

- BTC/USD.
- Instrument specification version 1.
- Quantity: 10,000 lots.
- Base increment: one satoshi.
- Quantity: 0.00010000 BTC.
- Price: 9,000,000 ticks.
- Price increment: one USD cent.
- Limit price: $90,000.
- Maximum principal: $9.00.

Canonical artifacts:

    dirac/fixtures/gate1/day-sequence-2.json
    dirac/fixtures/gate1/day-sequence-7.json
    dirac/fixtures/gate1/SHA256SUMS

Supporting negative cases:

    altered.json
    expired.json
    legacy-v1.json
    negative-cases.json

Positive acceptance runs:

    run-yw8k1c31
    run-qpwrnohy

Both returned PASSED.

Negative acceptance runs:

    run-mk8nwyh8
    run-_i7jcqym
    run-jlvm1n7z
    run-f0asq28n
    run-ernaj696

All five returned a nonzero result, as expected.

The cases cover:

- Altered economics.
- Legacy instruction.
- Missing artifact.
- Expired proposal.
- Stale proposal.

The isolated development validation also passed all
22 proposal-reader and replay tests and strict Clippy.

The negative runner confirms refusal by exit status;
inspect the corresponding error logs to verify the
specific refusal reason.

Formal closeout additionally records the full
post-change integration regression suite and strict
Clippy results.

No venue submission, approval issuance or reservation
creation occurs during the standalone intake test.

The acceptance receipt is not an execution authority.

### Gate 2: Managed local paper workflow

Closed on riskrt 8141dc8 and Faraday 7865aff. Both account cases passed.

Participating repositories:

- riskrt.
- Pauli.
- Faraday.
- Planck only if a defect requires correction.

Objectives:

- Use unchanged native Dirac v2 artifacts.
- Establish Faraday-managed pinned source checkouts.
- Introduce a single composed-run manifest.
- Use Planck managed venue identity.
- Start the venue with a dedicated paper catalog.
- Bind the actual account and venue instance.
- Eliminate reliance on demonstration venue IDs.
- Preserve distinct proposal, request and risk
  fingerprints.
- Establish history-keyed execution evidence.
- Verify the independent replay clock at dispatch.
- Validate risk approval expiry at dispatch.
- Run isolated constrained and funded accounts.
- Restart the execution client.
- Redeliver fill and terminal evidence.
- Confirm idempotent accounting and recovery.

Paper catalog:

    PLANCK-INSTRUMENTS 1
    1 1 BTC-USD BTC USD 0.01 0.00000001 8999000 4096

Initial execution scenario:

- Sequence 2 requests 10,000 satoshis.
- Maximum principal: $9.00.
- Fee allowance: $0.09.
- Initial reservation: $9.09.
- Filled quantity: 4,000 satoshis.
- Remaining quantity: 6,000 satoshis.
- Actual execution cash: $3.60.
- Simulated execution fee: zero.
- Cancel and reconcile the remaining quantity.

Expected accounting:

| Checkpoint | Constrained | Funded |
|---|---:|---:|
| Initial USD | $10.00 | $100.00 |
| Initial reservation | $9.09 | $9.09 |
| Free after reservation | $0.91 | $90.91 |
| Cash after partial fill | $6.40 | $96.40 |
| Remaining hold | $5.49 | $5.49 |
| Free after terminal cancellation | $6.40 | $96.40 |
| BTC acquired | 0.00004000 | 0.00004000 |
| Sequence 7 decision | InsufficientUsd | Approve |
| Free after sequence 7 decision | $6.40 | $87.31 |

The funded sequence 7 approval must be distinct.

Expire or release its reservation, returning the
funded account to $96.40 free USD.

Do not transmit a second order in this acceptance run.

The seller begins with $10.00 and 4,000 satoshis.
The seller ends with $13.60 and no BTC.

Acceptance requires cash and inventory conservation,
identical replay receipts, no duplicate economic
postings and no duplicate sends.

### Gate 3: Managed venue restart

Paper acceptance passed on ASUS on 2026-12-24 in gate3-CdallecT.
Gate 2 matched both receipts. All six restart cases passed with
the constrained and funded accounts. Sequence 7 was never sent.

The accepted gate3-main.pins contained

    dirac 7115cb99ae456ea7bd4bb31b1a1cb8965485cd4f7af00c008468d704758c8968
    riskrt 34bf72fe182e8b2c7f94600bb7240239582b38b4
    pauli 9e85841d44c93c74a0db38d5acc198a3e1000d18
    planck 94cf821f6632282c1f361f66dcae0ab2da0d5c28
    faraday e82e099a534ff4192d689be43a6c8563ad74d99e

Run from the sibling workspace with Rust 1.97.0 and a fresh pin filename.

    bash faraday/scripts/paper_spot_recovery.sh pin "$PWD" gate3.pins
    bash faraday/scripts/managed_restart.sh "$PWD" gate3.pins

Faraday records the source pins, executable digests, audits and results in
a new artifacts/paper-spot/gate3-* directory. A failed run must retain its
evidence. Never replay a submission to resolve uncertainty.

The original claims, approvals, transactions and reports retain their old
identities. Pauli stages both streams separately. The ordinary login still
refuses epoch changes. The trusted local runner checks the stopped checkpoint,
catalog, exact added command and both audits before riskrt settles anything.
The runner supplies an independent in-process digest to each offline step.
This assumes an isolated local writer and does not authenticate remote hosts.

For 3A, only the command fingerprint may change. For 3B, the one recovery
cancellation changes the state, report and market fingerprints. Verify the
entire retained prefix, the new report, one removal event and a stable client
fingerprint. Hold 549 cents until both sides agree. Partial replay, unknown
history and unmatched reports leave the experiment blocked. A fresh sequence
7 review uses the resumed epoch with no transport. A crash during sequence
7 requires inspection. The runner never repeats that decision automatically.

Participating repositories:

- Planck.
- Pauli.
- riskrt.
- Faraday.

Objectives:

- Stable economic identity across venue generations.
- Verified venue history continuation.
- Distinguish login epoch from economic history.
- Stable order, match and retained report identities
  across verified managed resume.
- Out-of-band continuation evidence.
- Replay comparison with existing execution journal.
- Reject conflicting histories.
- Exact-once ledger application.
- Retain uncertain holds until terminal evidence.

Acceptance cases:

3A. Restart after explicit cancellation.

Expected:

- Replay only.
- No new posting.
- No new send.
- No duplicate release.

3B. Restart with remaining open quantity.

Run both clean shutdown and forced termination.

Expected:

- One $3.60 fill posting per economic side.
- One new terminal cancellation from venue recovery.
- Remaining hold released.
- Free cash restored to $6.40 or $96.40.

3C. Different venue history reusing order numbers.

Expected:

- Execution scope remains blocked.
- No unsafe reconciliation.
- No new submission.

3D. New sequence 7 decision after restart.

Expected:

- Fresh review only after reconciliation completes.

Existing historical epoch-keyed evidence must remain
readable. Do not silently rewrite historical journals.

Do not relax the epoch-change guard without verified
continuation evidence.

### Gate 4: Distributed acceptance and logging

Open in Faraday. At 7ff7d96 the native Gate 4D package rehearses BTC
paper recovery and a separate Maxwell fixture locally. Remote identity,
single-writer fencing and distributed acceptance remain open. Keep the
wire v4 epoch guard. The managed spot tests do not cover a paired hedge.

Participating repositories include Maxwell, Ferrumlog,
Faraday and Planck packaging.

Objectives:

- Validated live or replayed market data.
- Feed sequence integrity.
- Order-book recovery.
- Pinned deployment images.
- Distributed acceptance testing.
- Operational log recovery.
- Archive and restore exercises.
- Decision on wire protocol v5 identity fields.

Riskrt consumes validated market evidence.

Recorded market data does not automatically become
live market evidence.

### Gate 5: Remote desk and supervised integration

Status: Planned after Gate 4.

Objectives:

- Ferrumdesk integration.
- Authenticated operator identity.
- Execution blocking reasons.
- Approval and claim visibility.
- Late-fill reconciliation.
- Restart and reconnect behavior.
- Supervised operational controls.

Live execution requires independent authorization
and a separately validated execution policy.

## 6. Remaining quantitative risk development

### Phase 8B: Cash and collateral reservation model

The first offline batch passed 266 crypto tests including 20 new tests,
formatting, strict Clippy and the atomic_pools demonstration on Rust 1.97.0.

Use riskrt_crypto::collateral::Book for one synthetic paper account,
one venue and one active package. Open from a trusted frozen snapshot.
Allocate collateral from total settled USD once. The difference is cash.
Only available spot lots can be sold. Keep this book isolated from other
writers, including SpotLedger. Never fund two books from the same balances.

Phase 8A evaluates all four endpoints under every configured shock and
the unshocked case. Protect the baseline including the policy buffer.
Reserve only the increase to the largest complete initial or maintenance
requirement. It includes adverse variation and gross funding debits.
No sale proceeds or forecast credits are spendable. Spot financing remains
a diagnostic cost. Cash uses 18-decimal USD atoms. Quote and fee budgets
round up to cents. Sell fees use the greater of mark and limit.

#### Batch 2, durable paper reservations

Built on f931e4b, including 9abe2b3 and Coinbase intake 6a7d1cc.
The Unix API is riskrt_crypto::collateral::durable. Store wraps the
existing Book. Use a trusted local filesystem and one private directory
per account. Store::create requires a fresh path. Store::recover and
inspect require the same trusted Opening, package capacity and a minimum
sequence retained independently. Limits are 256 contracts in the universe
and 65,536 distinct packages. Only one package may be active.

commands.bin and receipts.bin use the existing length, CRC32, lock and
sync machinery with distinct versioned headers. Frozen inputs use ordered
keys and little-endian integers. Both files must agree on the entire
opening. The receipt includes its command and the computed balances.
The writer publishes only after synchronizing both files. A failed write
invalidates the handle. Never retry an uncertain operation automatically.
Inspection uses shared locks. Recovery refuses an incomplete pair, changed
inputs or mismatched replay. Preserve both files on failure. Never trim
or initialize over them. A trusted recovery decision is required.

CRC32 detects accidental damage. Coordinated rollback of both files
needs the independent minimum sequence. Authentication and off-host
checkpoint storage remain separate. ReleaseUnsent requires the caller
to verify neither leg was sent. Freeze survives restart and expiry.
No approvals, trading, wallet postings or Coinbase-triggered releases.

The new tests include process kill, lock contention, restart, duplicate
delivery, inventory, split writes, framing damage and rollback checks.
On Linux a Bash child with a 1 KiB file limit forces a short receipt write.
The demo retains a frozen synthetic hold in a new directory.

#### Batch 3, independent paper checkpoints

Built on ccde329. The optional v2 Checkpoint API retains each accepted
command and receipt in a separately locked journal. A mismatched prefix,
an incomplete write or a missing checkpoint blocks recovery. The v1
format remains available for existing books. See the
[paper reservation recovery procedure](reservation-recovery.md).

The Linux tests cover a process kill after freeze, a short checkpoint
write during release, rollback, conflicting histories, lock contention
and recovery from a matching backup. No new trading authority is issued.

Objectives:

- Independently funded resource pools.
- Separate spot cash and derivative collateral.
- Settled cryptocurrency inventory.
- Prevention of double-budgeting.
- Spot purchase and fee reservations.
- Spot inventory reservations.
- Derivative collateral reservations.
- Funding and adverse variation reserves.
- Atomic package-level reservations.

Completion criteria:

- Exact resource accounting.
- No double reservations.
- No unsupported negative free balances.
- All-or-nothing reservation.
- Deterministic release and reconciliation.
- Explicit venue-segregated collateral.

### Phase 9: Durable multi-leg approval issuance

Batch 1 builds on the independently retained Phase 8B book at
773e55328fa7c500d2426f24c734f8c1f013a4bc. On Unix use
`collateral::durable::packages::Config` with a fresh primary,
a separate trusted checkpoint directory, a unique nonzero history,
a positive policy version and a reconciled paper opening. Keep the
opening, policy, history and minimum sequence independently. Follow
[reservation recovery](reservation-recovery.md) for storage precautions.
Use the package API for every read and write. Never duplicate an account
budget across histories. A simultaneous rollback of all three streams
requires an external sequence floor to detect.

A version 1 request binds one spot and one linear USD limit leg to
a proposal, signed sizes, products, limits, post-only flags, client
IDs, scope and versions. Leg names are local to a proposal. Package,
proposal, digest and client identities stay reserved within the history.
The trusted caller supplies the clock, verified proposal digest and
evidence that neither leg was sent. These inputs are not authenticated
by riskrt. The issuing book checks the frozen opening, all four exposure
endpoints, funding, stress, fees, inventory and cash. Both limits must
pass the collar. The linear limit must also be at least the mark for
sales or at most the mark for buys because the model has no derivative
entry slippage allowance.

Each issue records one approval and hold together. The history ID and
issue sequence identify the receipt. One package can be active at a time.
Requests last at most 300 seconds from proposal time. Expiry is exclusive
and capped by evidence freshness and the review horizon. Read status
using trusted nondecreasing Unix seconds. A duplicate returns the original
receipt with status as of the supplied time. Expiry retains resources.
Release requires a unique unsent reference. Freeze on uncertainty and
stop. No automatic retry, release, order, fill, or wallet posting.

R9A streams require all three synchronized files. R8B formats remain
separate. Recover only from matching histories. Refusals cover valid
frames spliced across proposals, stale copies, corruption, a killed
writer, and short writes in each file. Run the synthetic example with

    cargo run --locked --offline -p riskrt-crypto --example package_issuance -- "$(mktemp -d)/demo"

Batch 2 implements [single-use per-leg consumption](package-consumption.md)
on the published Batch 1 revision a0bc5462c401717f24a456b2f3106ccfd7f42eda.
Both execution orders, partial restart, duplicate refusal, expiry, freeze,
rollback, live process termination and interrupted writes are covered.
Batch 3 adds [verified paper claims](package-consumption.md#verified-paper-claims)
on 0951bacb6e6cf6863ee5057b864c40ddd5818768. Pauli owns submission claims
and transport. The adapter checks each consumed plan against locked Pauli
journals and an observed Planck acceptance. Loopback tests cover both
orders, duplicates, damaged or contradictory evidence, interruption and
restart. Managed Gates 2 and 3 still cover spot only. The paired venue
catalog is synthetic. Coinbase replay remains separate.

Objectives:

- Versioned package approval requests.
- Exact proposal and leg identity.
- Independent risk recomputation.
- Binding of policy, market evidence and instrument
  specifications.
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

Batch 1 builds on d07f3fe6b7969a49e653984cff8488939203c543.
[Paired fill recovery](package-consumption.md#paired-fill-recovery) tracks
signed base exposure and gross USD notional per leg. Tests use synthetic
Planck reports and locked Pauli journals. Managed Gates 2 and 3 remain
spot regressions. Fill observation alone preserves every hold.

Batch 2 adds [paper exposure monitoring](package-consumption.md#paper-exposure-monitoring).
A separate native Dirac DAY regression checks a BTC buy with ETH and SOL
inventory. The configured spot book can veto a trade on portfolio gross
or a stale mark in another asset. The demo uses synthetic holdings.
A full portfolio decision still needs verified account mapping, balances,
positions, open and uncertain commitments, and independent fresh marks
across the intended venues. Reconcile those inputs before enabling a
combined decision. Keep one reservation owner and reject incomplete state.

Batch 3 adds [independent paper hedge decisions](package-consumption.md#paper-hedge-decisions)
on d969116 with Pauli 224e393. The synthetic BTC-USD BUY IOC fixture stays
separate. Completion only spends a risk decision. The original paired hold
remains intact. Transport and settlement require separate evidence.

Batch 4 builds on riskrt 0862c4a with Pauli 224e393. See
[terminal paper reconciliation](package-consumption.md#terminal-paper-reconciliation).
Reconcile both original orders under the Pauli locks. Return the whole
hold only for proven zero execution. For balanced fills return at most
the cancelled spot principal or inventory. Preserve fee and collateral
reserves. A residual, stale review, alert or consumed hedge blocks that
partial return. Keep the synthetic IOC and Coinbase evidence paths separate.

Coverage includes late fills, rejected cancels, duplicate reports,
restarts and interrupted journal writes. These paired tests use a local
paper peer. Managed Gates 2 and 3 continue to test spot recovery.

Objectives:

- Cumulative fills per leg.
- Remaining hedge quantities.
- Actual temporary unhedged exposure.
- Maximum unmatched exposure.
- Maximum unhedged duration.
- Partial-fill and cancellation reconciliation.
- Separately approved hedge completion.
- Durable preservation of uncertain reservations.
- Deterministic recovery.

Partial fills cannot be mistaken for complete
package execution.

Cancellation requests cannot be mistaken for
confirmed cancellation.

Hedge completion uses current portfolio evidence
and fresh authorization.

Replayed reports must not duplicate accounting.

#### Batch 5 independent paper hedge execution and handoff

Base 336df8d includes terminal reconciliation and read-only desk exposure.
Batch 5 first passed with Pauli e17b698. The published riskrt merge
1a03426 combines hedge recovery (c8bca48) and the synthetic sell adapter
(291b683). The combined run used Rust 1.97.0 and Pauli 9dad4a4.
Five hedge tests passed in debug and release. Managed spot Gates 2 and 3
matched eight receipt pairs. Sequence 7 stayed unsent in every case.
Keep merge.pins, the evidence checksums and the external sequence floor.
The two-client instructions in package-consumption.md still apply to
existing histories. Never attach a new plan to an earlier risk-only spend.

1. Start a fresh Desk::new_with_hedge with monitored limits, slippage
   and a third dedicated client. Keep the original scope and login epoch.
   Use Book::monitor and approve_hedge on a never-used opposite leg.
2. Register one DAY limit through Pauli under the hedge directory using
   hedge_client_id, the approved signed quantity, limit and target symbol.
   Book::prepare_hedge checks all three histories and spends the decision
   before returning one unapproved plan. Only Pauli owns transport.
   Lost replies require investigation. Never prepare or send again.
3. Record a verified acceptance via Book::record_hedge. Monitor all
   fills, including late reports. A rejected order needs its completed
   claim and venue rejection. A missing reply cannot close a hedge.
4. Use reconcile_terminal for the originals. That receipt stays immutable.
   Use reconcile_hedge for the combined result, then read hedge_history.
   Recovery checks all three locked histories and the R10X journal events.
   Keep the new reader and the external floor after the first such event.
5. The only cash adjustment in the gross figures is actual spot notional.
   A flat package still retains the frozen hold. No fees, funding, wallet
   posting, collateral release or live authority follow from this result.

    cargo test --offline --locked --manifest-path integrations/planck/Cargo.toml --test package_hedges

These loopback tests use real Pauli claims and a synthetic wire peer.
Retain separate evidence for managed spot Gates 2 and 3. Before settlement
reconcile account and instrument mappings, open and uncertain commitments,
independent marks and posting identities against the portfolio ledger.

### Phase 11: Realized funding and settlement

#### Batch 1, independent portfolio review

See [portfolio impact](portfolio-impact.md) for inputs and regression coverage.

#### Batch 2, wallet fixtures

Reconcile pinned wallet and mark fixtures in the Pauli adapter (ac27ad0).
External ownership and open commitments still require separate proof.

#### Batch 3, offline execution and fee comparison

See [replay intake](coinbase-replay-intake.md) for stable paper posting IDs
and exact fixture debits.
Financial posting remains open.

#### Batch 4, settled paper funding

See [funding evidence](funding-evidence.md) for independent payment and
cash reconciliation, exact signed atoms and full-window recovery.

#### Batch 5, durable paper funding registry

Builds on 007daf1. See [funding evidence](funding-evidence.md) for
cross-window deduplication, dual journals and restart checks.

#### Batch 6, signed paper funding intake

Verify two signed statements, refer corrections for manual review and
recheck retained evidence against recovered events. See [funding evidence](funding-evidence.md).

#### Batch 7, durable suspension of disputed signed funding

Retain the first dispute across restarts. Freeze the signed paper history
without changing accepted movements.

#### Batch 8, independent review of signed paper funding

A third pinned signer can uphold the accepted history and close a dispute.
See [funding evidence](funding-evidence.md). The history stays frozen.
Amendment, resumption and real source onboarding remain open.

#### Batch 9, linear execution fees and rebates

On de32d76, compare settled fee and cash rows with each original linear
fill. See [package consumption](package-consumption.md). Review only.

#### Batch 10, original and hedge execution fees

On 6a8d48a, reconcile both execution histories against settled USD18
fees and cash. Reject reused payment identities across the orders and
verify the combined checkpoint on restart. The hold stays frozen.

#### Batch 11, durable cross-package fee checks

Use fees::registry for independently replayed linear and hedged paper
packages. See [package consumption](package-consumption.md). Keep the
accepted claim order outside both journals. Cash posting remains open.

#### Batch 12, fee account reconciliation

On 3c74d62, derive balanced paper entries under shared locks. Check an
independent fee account statement and replay an exact USD18 checkpoint.
See [package consumption](package-consumption.md) for the isolated fee account.

#### Batch 13, historical Maxwell marks

Gate 6C starts with [SPOT1 paper marks](maxwell-spot.md). Execution authority is unchanged.

#### Batch 14, fee and funding cash reconciliation

See [joint paper cash](joint-cash.md). Shared cash posting remains open.
The next portfolio work covers equity and high-water marks, loss at stop,
open-risk reservations, drawdown limits and deterministic recovery.

Gate 4 remains open. The remaining settlement objectives follow.

Priority: High.

Objectives:

- Authoritative funding payment ingestion.
- Funding event identity and deduplication.
- Derivative fee accounting.
- Realized and unrealized P&L separation.
- Variation margin accounting.
- Collateral balance reconciliation.
- Dated futures expiry.
- Cash settlement where supported.
- Position closing and terminal accounting.

Forecast obligations must remain separate from
realized accounting events.

### Phase 12.1 — Paper equity and high-water marks

On 896b9bd, [paper BTC equity](paper-equity.md) reconciles a single
buy and replays peak equity across restarts. This policy track precedes
the existing options work.

### Phase 12.2 — Historical BTC long sizing

[Paper sizing](paper-sizing.md) checks modeled stop loss and cash on a
flat observation. Oversize proposals retain their requested quantity.

### Phase 12.3 — Paper risk reservations

[One BTC reservation](paper-capacity.md) tracks pending and open loss,
cancellation races and shared exit coverage across restart.

### Phase 12.4 — Drawdown and period limits

[Paper ladder](paper-ladder.md) derives six tiers and UTC loss limits
from historical equity and reviews BTC proposals.

### Phase 12.5 — Controlled paper recovery

[Recovery](paper-recovery.md) records one-step trial decisions and replays
them against independent evidence. Default tiers remain sticky.

### Phase 12.6A — Joint BTC bracket review

On 7166626 the [bracket review](paper-bracket.md) combines historical
Maxwell depth, the risk ladder, and spot policy for one buy and two
contingent sells.

Phase 12.6B adds [durable decisions](paper-bracket.md) at one flat BTC
anchor. Both fits and denials retain their IDs. Recovery rechecks both
copies and the independent archive. Conflicts freeze the log. Single-use
approval, atomic reservation, Dirac intake and linked execution remain open.

### Phase 12: Options and volatility risk

Priority: High.

Initial instruments:

- European cryptocurrency calls.
- European cryptocurrency puts.

Risk measures:

- Delta.
- Gamma.
- Vega.
- Theta.
- Rho.
- Implied volatility.
- Volatility skew.
- Term structure.
- Strike-bucket exposure.
- Expiry-bucket exposure.

Integrate FerrumQuant valuation and volatility
surface infrastructure after the relevant
ecosystem integration gates.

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
- CPU and optional GPU valuation paths.

FerrumQuant owns instrument valuation.

cuPricer provides optional validated batched
GPU acceleration.

riskrt owns scenario orchestration, aggregation,
limits and risk publication.

### Phase 14: Real-time cryptocurrency risk streaming

Priority: High, coordinated with Gate 4.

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
- Venue-qualified positions and resources.
- Independent margin policies.
- Venue-specific collateral restrictions.
- Exchange concentration limits.
- Counterparty exposure limits.
- Cross-venue execution risk.
- FX conversion for non-USD quote currencies.
- Stablecoin and collateral haircut models.
- Portfolio-wide gross and net limits.

Collateral at one venue is not automatically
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

The completion of a paper integration gate
does not authorize live execution.

## 7. Product coverage roadmap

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

## 8. Cross-project ownership

| Project | Responsibility |
|---|---|
| Dirac | Research, provenance and proposal generation |
| riskrt | Independent risk, reservations, approvals and portfolio application |
| Pauli | Durable execution identity, claims, transport and reconciliation evidence |
| Planck | Authoritative deterministic paper matching and venue history |
| Faraday | Pinned environments, composed acceptance and recovery drills |
| Maxwell | Normalized market evidence and feed recovery |
| FerrumQuant | Instrument economics, valuation and sensitivities |
| cuPricer | Validated optional GPU analytics |
| FerrumDesk | Portfolio and operator views |
| FerrumLog | Committed operational audit events and replay |

The composed paper coordinator remains in:

    riskrt/integrations/planck

Faraday owns the cross-system test runner and
reproducible environment. The coordinator stays in riskrt through Gate 3.

From Gate 2 onward, acceptance evidence should be
generated by Faraday using pinned source revisions.

Local repository harnesses remain regression tests.

## 9. Definition of done

Every development phase includes:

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

Execution-related phases additionally require:

- Durable identity binding.
- Reservation ownership.
- Duplicate execution prevention.
- Restart and replay validation.
- Independent execution evidence.
- Fail-closed handling of ambiguous outcomes.
- No automatic repeat of uncertain transmissions.

Do not mark an implementation as production-ready
based only on a successful example or unit test.

## 10. Validation commands

Core cryptocurrency checks:

```bash
cargo fmt -p riskrt-crypto -- --check

cargo test --offline --locked -p riskrt-crypto

cargo clippy --offline --locked \
    -p riskrt-crypto \
    --all-targets -- -D warnings
```

Risk demonstrations:

```bash
cargo run --offline --locked \
    -p riskrt-crypto \
    --example portfolio_risk

cargo run --offline --locked \
    -p riskrt-crypto \
    --example basis_package

cargo run --offline --locked \
    -p riskrt-crypto \
    --example basis_carry

cargo run --offline --locked -p riskrt-crypto --example atomic_pools
cargo run --offline --locked -p riskrt-crypto --example checkpoint_pools -- "$(mktemp -d)/drill"
cargo run --offline --locked -p riskrt-crypto --example durable_pools -- "$(mktemp -d)/book"
```

Planck integration checks:

```bash
cargo fmt \
    --manifest-path integrations/planck/Cargo.toml \
    -- --check

cargo test --offline --locked \
    --manifest-path integrations/planck/Cargo.toml \
    --all-targets

cargo clippy --offline --locked \
    --manifest-path integrations/planck/Cargo.toml \
    --all-targets -- -D warnings
```

Build the native intake executable:

```bash
cargo build --offline --locked \
    --manifest-path integrations/planck/Cargo.toml \
    --example dirac_gate1 \
    --example dirac_risk_lab
```

Native external-file intake:

```bash
python3 scripts/dirac_planck_risk_lab.py \
    --intake-only \
    --sequence-2 \
        ../dirac/fixtures/gate1/day-sequence-2.json \
    --sequence-7 \
        ../dirac/fixtures/gate1/day-sequence-7.json
```

No matching engine is required for Gate 1 intake.

## 11. Development environment

Preferred shared workspace layout:

    rust-workspace/
        riskrt/
        pauli/
        dirac/
        planck/
        ferrumquant/

The Planck sibling may be a symbolic link to the
C++ workspace checkout.

Target shared Rust toolchain:

    1.97.0

Keep manifests and lockfiles consistent with the
agreed cross-project source revisions.

Coordinate toolchain changes across repositories.

## 12. Immediate next development priorities

1. Retain the accepted Gate 3 pins and local evidence.
2. Retain independent checkpoints and rehearse recovery for paper packages.
3. Batch 2 cross-checks pinned Pauli fixture files. Next verify external account,
   positions, cash, holds, working orders, uncertain submissions and fresh
   marks to one version. Refuse incomplete inputs. Keep the desk view read-only.
4. Evaluate exit rules in Dirac paper research before considering live use.
   Include executable spread, fees, funding, time limits and hedge failure.
   Keep independent risk limits and execution claims separate from signals.

## 13. Roadmap maintenance

After each completed development batch:

1. Update phase and integration gate status.
2. Record actual test and demonstration coverage.
3. Document architectural decisions.
4. Record remaining limitations.
5. Identify the next development batch.
6. Record relevant source commit identities.
7. Update cross-project handoff documentation when
   an integration contract changes.

Distinguish implementation, functional validation,
complete regression validation and production readiness.

This document is a living engineering roadmap,
not a commitment to delivery dates.
