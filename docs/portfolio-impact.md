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
