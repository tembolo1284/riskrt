# Phase 12.3 — One paper BTC reservation

Use a dedicated [equity history](paper-equity.md) at observation 1.
Keep this historical anchor flat and fixed. Hold both directory locks.
Book::create opens two new capacity.bin files beside the equity journals.
Give it a fixed sizing scale and a ceiling from 1 through 100 basis points.
Use 100 for the draft policy. The book borrows the history exclusively.
Keep one authoritative directory pair per scenario. Independent copies
cannot enforce a shared limit.

## Accounting

Submit a Row with sequence 1, a nonzero order ID and Reserve(Long).
The book repeats [sizing](paper-sizing.md) against the recorded sample.
The cap is floor(opening USD18 equity times bps divided by 10000).
Split the product at the denominator to preserve every atom.
Charge pending and filled lots at the original modeled loss per lot.
Their sum cannot grow on a fill. Pending cash includes modeled entry
fees. A fill removes that pending cash without crediting spendable cash.
This book records conservative risk at entry. Current marked headroom,
actual cash settlement and period loss accounting belong to separate cuts.

With the sizing example, one million E8 lots reserve USD 24 of risk and
USD 1002 of entry cash. The two exits share the same inventory.

| Event | Pending loss USD | Open loss USD | Covered lots |
|---|---:|---:|---:|
| Reserve | 24 | 0 | 0 |
| Buy 400000 | 14.4 | 9.6 | 0 |
| Request cancel | 14.4 | 9.6 | 0 |
| Buy another 100000 | 12 | 12 | 0 |
| Confirm 500000 cancelled | 0 | 12 | 0 |
| Both exits confirmed | 0 | 12 | 500000 |
| Target sells 200000 | 0 | 7.2 | 0 |
| Both exits reconciled | 0 | 7.2 | 300000 |
| Stop sells 300000 | 0 | 0 | 0 |

A second entry cannot reuse this cut, even after close. Start a new
scenario only after independent reconciliation. Limit preserves the
model result, aggregate breach and occupancy. The maximum is zero
while occupied. No automatic resizing. The 10 bp stress fixture has
USD 10 capacity. Two USD 6 proposals each fit alone. Together they
breach that cap as well as the one-entry restriction.

## Evidence contract

Retain ordered synthetic rows independently. A new row uses the next
sequence. A declined proposal consumes no sequence. Record every
Recorded or Review row, including conflicting evidence. Exact duplicate
rows return Retry without changing either file. Never infer cancellation
from time. Require a request and terminal evidence for the exact
unfilled balance. Execution IDs and cash IDs are independently unique.

Every fill clears protection. State::gap signals uncovered inventory.
Require both siblings to report the remaining position against the last
fill sequence before another exit. Missing or inconsistent sibling
evidence, overfills, bad identities and sequence conflicts enter frozen
review. Preserve the last verified charges. Frozen figures may differ
from actual exposure. Stop and reconcile. There is no automated reset.

Recover the flat history first. Book::recover takes the same limits and
complete external record. Both files must match every recomputed input,
state and charge through EOF. Keep the external archive independently
to detect rollback of both copies. A write error poisons the handle.
Preserve both files. Never retry an uncertain append on a new empty book.
The bound is 4096 rows. Stop on any failure or exhausted capacity.

This local model trusts supplied historical reports. It does not prove
venue protection, refresh quotes, transfer funds, issue approvals or
submit orders. No automatic tier selection or shared remote ownership.

    cargo test --locked --offline --manifest-path integrations/maxwell/Cargo.toml --test equity risk_cases:: -- --nocapture --test-threads=1

On Linux expect six tests covering nine recovery cuts, competition, eleven
conflicts, damage, an interrupted write and restart during cancellation.
