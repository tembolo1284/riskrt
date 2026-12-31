# Phase 12 Batch 1 — Paper BTC equity

This Unix diagnostic values one fixed-capital BTC-USD paper account.
Start at ledger and journal version 1 with positive USD and zero BTC.
Support one buy, up to one fill, including a partial fill, and cancellation
of its remainder. Require a fresh bid even when flat. No transfers, shorts,
second fill, sell, outside positions, linked exits or derivatives.
Never add the isolated [fee and funding cash](joint-cash.md) to this wallet.

## Assemble an observation

1. Pin the paper scope, unique history, policy version, opening USD18,
   two distinct source IDs (wallet then market), Maxwell session, maximum
   age in ns and exit cost in integer bp. Create two new private sibling
   directories through History::create. Use one owner on a local filesystem.
2. Independently authenticate a complete wallet and [SPOT1](maxwell-spot.md)
   recording. Retain both with the original paper journal and clock trace.
   Bind each wallet to the ledger version, journal sequence and BTC
   publication. Include total cash, held cash, BTC E8 and actual USD fees.
   Amounts alone cannot prove completeness, origin or absence of transfers.
3. Rebuild Marks in original delivery order. Call Marks::paper_equity
   at the recorded wall and monotonic times. It checks the bid again.
   The lower-level equity_sample expects an already validated bid.
   A synthetic Planck fill and a historical Maxwell quote demonstrate
   a calculation only. They establish no executable cross-venue price.
4. Call History::record in sequence from 1. Wall time, publication and
   BTC sequence must advance. An exact retry of the last sample returns
   false. Refuse gaps, conflicts, missing depth, future or stale evidence,
   a halted ledger or a wallet mismatch. The local age limit is inclusive.
   Both SPOT1 deadlines are exclusive. Require book and wallet times
   to cover the last paper event at its recorded second.

## Accounting

For a buy, reconcile opening cash to settled cash plus actual principal
and the paid fee. Reconcile position to filled lots. Holds reduce free
cash but remain in total cash. Never deduct a posted fee a second time.

The ask measures upper gross exposure. For liquidation equity use the
bid only when displayed bid size covers the entire long. No extrapolation.
With E8 lots Q and cent price P, gross G = Q × P × 100000000 USD18 atoms.
Every G is divisible by 10000. Exit estimate F = (G / 10000) × exit_bp
is exact, even when the full product before division would overflow.
Check E = total cash + (G − F). Refuse overflow or zero equity.

Initialize H to opening cash. Update H = max(H, E) only on acceptance.
Report drawdown as the exact pair (H − E, H). Never round a ratio for
a limit comparison. No rollover, tier, reset or approval is implemented.

## Synthetic USD example

Buy 0.0004 BTC at 50000 for 20 plus 0.20 paid, leaving 9979.80 cash.
The unfilled order holds 30.30 until cancellation. Assume 10 bp to exit.

| Observation | Bid | Gross | Exit cost | Equity | High |
|---|---:|---:|---:|---:|---:|
| Flat | 46917.50 | 0 | 0 | 10000 | 10000 |
| Reserved | 50000 | 0 | 0 | 10000 | 10000 |
| Partial | 50000 | 20 | 0.020 | 9999.780 | 10000 |
| Remainder cancelled | 60000 | 24 | 0.024 | 10003.776 | 10003.776 |
| Next day | 45000 | 18 | 0.018 | 9997.782 | 10003.776 |

The final loss from peak is 5.994. The one-extra-atom fee case reduces
both the final equity and peak by exactly one atom.

## Recovery

Retain the full ordered input history independently. Recreate the samples
at the original cuts and times. History::recover recomputes the reports
and compares every encoded row and end of file under both locks.
A missing or extra row, damaged frame, changed policy or changed economic
input fails recovery. Rollback detection depends on the external archive.
A write failure poisons the handle. Preserve both files for review.
Never rebuild a new opening from the last balance after a failure.

History::last is historical only. A rejected input must block downstream
use even if an earlier report remains readable. No admission, order,
automatic liquidation or change to spendable cash follows from this API.

    cargo test --offline --locked --manifest-path integrations/maxwell/Cargo.toml --test equity -- --nocapture

Expect the five observations above, recovery in a fresh process and
refusal of damaged or rolled-back histories. On Linux the partial write
test limits a child process to 512 bytes per file and checks that both
the running handle and restart refuse the damaged history.
