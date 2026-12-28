# Phase 11 paper portfolio review

Batch 1 follows 042526e and builds on c1d3103. Run the synthetic native DAY v2 example with

    cargo run --offline --locked --manifest-path integrations/planck/Cargo.toml --example portfolio_impact

Pass day_impact the trusted run, replay clock, wall time, independently pinned
Cut and a complete collector envelope. Source IDs must identify separate
account and mark feeds. The caller authenticates both, resolves gaps, retains
the journal floor and assigns one scope and version to every row. Supply all
enabled symbols including zero positions. Stale, future, missing, duplicate
or conflicting inputs block a valuation. Age equal to the maximum is valid.
An observation must cover the latest accounting event. Use a new market
sequence after admission. No clock or sequence is advanced by review.

Report.status.ledger preserves total, held and free USD at scale 18 and
inventory in product atoms. Match at most one open spot order exactly.
Working requires independent confirmation. Use Uncertain after a lost
reply. Every open or halted book has a restriction. Never retry a send.
Exposure rounds inventory up to lots and each position up to cents.
Committed includes remaining buys without pending sale credit. Projected
adds the proposed buy. Both use the highest applicable mark or buy limit
for the full position. Delta includes repricing. Available lots round down.
Free after reservation subtracts limit principal and a fee rounded up to
cents on conservative notional. A separate cents check follows spot policy.
No forecast amount becomes spendable. A breach retains the numbers.
An empty restriction list carries no authority.

Use Book::paired_risk under Planck locks. Report paired resources separately
as Outside::Paired even when net is zero. Preserve the independent sequence
floor. Never pool these balances. Derivatives and collateral also block a
complete spot report. This batch trusts normalized synthetic evidence.
No journal changes, order submission, settlement or live account access.

The example checks the 2000 and 2001 cent endpoints and stale SOL. Core
portfolio_impact tests cover conflicts, overflow, reservations and restart.
Package hedge tests check frozen and residual exposure. Next reconcile
external evidence and stable posting identities before financial postings.

## Phase 11 Batch 2

On Unix, riskrt_pauli::desk::reconcile::review checks a Batch 1 paper
assessment against two saved Pauli v1 fixtures. Supply the expected Cut,
SHA-256 of each complete file and distinct account hashes for USD and
each product from an independent record. Keep that Pin with the Review.
This identity describes the two source files at a ledger and market cut.
A digest detects changes only if the original pin remains trusted.

This adapter uses coinbase-spot fixture scope. The paper portfolio ID is
the fixture portfolio string that Pauli hashes. The mapping to the local
account and the complete order and outside-exposure inventory still come
from the independent collector. The desk cannot establish an idle book.

Each file must fit in 64 KiB and match the original sorted pretty JSON
encoding with a final newline. Require a single USD wallet and one named
wallet and mark per enabled asset. V1 omits identities for inactive and
empty wallets, so either count blocks this review. Unreadable accounts,
unavailable prices and extra currencies also block it. The original
display remains diagnostic and can show partial coverage.

Use whole Unix seconds for review. Check millisecond collection bounds
before flooring wallet start and the earlier of venue and request time.
Match exact total, held and available balances at ledger scales and the
ask at the configured price increment. Never round a discrepancy away.
The fixture test uses ETH lots of 0.000002 and ticks of 0.05.
No replay credit, posting, hold release or trading authority follows.
Execution and funding event identities still need separate evidence.
