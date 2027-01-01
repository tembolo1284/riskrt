# Phase 12.2 — Sizing a paper BTC long

Call History::size_long with the latest accepted [equity sample](paper-equity.md),
the unmodified proposal and a sensitivity scale. Retain the assessment with
the source history, market recording and evaluation time. Compare the full
sample on replay. History and observation numbers alone are insufficient.
Stop on missing, rejected or stale evidence, even if an older sample is
readable. This historical calculation does not refresh quotes.

The first case starts flat with no holds and no previous order. Cash equals
equity. The target must exceed entry, entry must exceed the stop, and the
stop must exceed nonnegative slippage. A favorable target earns no risk
credit. Use cent prices per BTC, positive E8 lots and separate proportional
fees in 0 through 10000 bp on each leg. Supply explicit zero for a free leg.
These assumptions exclude rebates, minimum fees and venue rounding.

## Exact arithmetic

A lot is 0.00000001 BTC. One cent per BTC costs 100000000 USD18 atoms
per lot. Divide each leg's gross atoms by 10000 before multiplying by
its fee rate. Division is exact at this tick and lot size. Debit is entry
plus its fee. Net proceeds are stop less slippage, valued after exit fees.
Loss is debit less net proceeds. It is strictly positive.

For equity E in atoms use floor(E * k / 1600). Full, ThreeQuarters, Half,
Quarter and Frozen use k of 4, 3, 2, 1 and 0. The normal paper fraction
is 25 bp. Half preserves 12.5 bp. Split E into quotient and remainder
before multiplication so even the largest u128 can be scaled exactly.
Floor the trade budget and cash independently into whole lots. Take the
smaller bound, capped by the u64 lot domain. Both costs are linear and
positive, so the next representable lot must exceed at least one bound.

## Worked examples

At USD 10000 use entry 100000, target 110000, trigger 98000, slippage
200 and fees of 20 bp in and zero out. Per BTC, debit is 100200 and
proceeds are 97800. Full budget is USD 25.

| Requested lots | Modeled loss in USD | Result |
|---:|---:|---|
| 1 | 0.000024 | WithinModel |
| 1041666 | 24.999984 | WithinModel |
| 1041667 | 25.000008 | TradeBudget |

With 10 bp each way the exit charge uses 97800 and loss is 2397.80
per BTC. In the small boundary test, one lot at two cents exiting at
one cent costs 100030000 atoms of risk including fees of 20000 and
10000 atoms. One less atom of budget rejects it. At 100000 entry,
a one-cent stop distance and 1 bp entry fee, cash limits size to
9999000 lots. A larger gap can exceed the modeled loss. If an exit
fails, inventory remains exposed. With zero recovery the stress loss
is the entire debit.

## Interpretation and recovery

TradeBudget, Cash and Both identify breached limits. Frozen gives zero.
WithinModel grants no permission. A changed size requires a new proposal
and fresh evidence. Never submit or resize from this result. Missing
history, a mismatched sample, an occupied account, bad prices, missing
or invalid fees, zero lots and overflow return errors without a maximum.
For example u64::MAX lots at 100000000000 cents with a 10000 bp entry
fee overflow USD18 on debit even though principal fits.

No journal format changes. Recover the equity history and re-evaluate
the same sample, proposal and scale. The test compares both results and
both files. Scales are synthetic scenarios. Tier selection, period limits,
reservations, depth, collars, protection and approval remain separate.

    cargo test --offline --locked -p riskrt-crypto --lib sizing::
    cargo test --offline --locked --manifest-path integrations/maxwell/Cargo.toml --test equity sizing_replay -- --nocapture

Expect five arithmetic tests and a replay with maximum 1041666.
