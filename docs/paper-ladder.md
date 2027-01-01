# Phase 12.4 — BTC paper entry review

Use this fixed policy for offline tests on one unleveraged long.
A review evaluates new risk only. It cannot authorize an order,
liquidate a position or cancel a protective exit. Retain the exact
proposal, policy revision, source history and observations for replay.

## Reading a report

Every accepted [equity](paper-equity.md) observation derives a ladder
view at its original evaluation time. H is the highest accepted equity
and E is current liquidation equity, both in USD18. Drawdown is (H-E)/H.
Current describes the latest mark. Tier retains the strictest state
ever reached, including across midnight and fresh highs. There is no
automatic relaxation. Critical requires manual review.

| Drawdown | Tier | Scale | Trade budget at H of USD 10000 |
|---|---|---:|---:|
| Under 3% | Normal | 1 | 25 at a new high |
| 3% to under 5% | Caution | 3/4 | 18.1875 at 9700 |
| 5% to under 8% | Defensive | 1/2 | 11.875 at 9500 |
| 8% to under 10% | Restricted | 1/4 | 5.75 at 9200 |
| 10% to under 15% | Halted | 0 | 0 |
| 15% or more | Critical | 0 | 0 |

For threshold t in basis points, enter at E <= floor(H*(10000-t)/10000).
Split H into quotient and remainder before multiplying. This is exact
even at u128::MAX. Check the strictest threshold first. Apply the scale
to 25 bp of E before flooring once. The aggregate ceiling is 1% of E.
The equity journal rejects zero. A synthetic zero reaches Critical.

## Period loss and remaining capacity

Require a validated observation exactly at 00:00 UTC each day and
Monday 00:00 UTC each week. Time is Unix nanoseconds. Never infer an
opening from a later quote. A missing opening blocks new entries for
that period. A day halt at 150 bp of opening equity and a week halt at
300 bp latch independently. Only a verified new opening for the affected
period clears its halt. Neither opening resets the high or tier.

For opening O and threshold k, the halt comparison uses the same exact
formula as drawdown. Spendable risk before prior commitments is zero on
halt. Otherwise subtract O minus floor(O*k/10000) from E, floored at zero.
This conservative rounding can leave no usable atoms just above a halt.
An exact fit can consume the remaining model budget. Gaps, fees and
failed exits can still cause losses beyond the modeled stop.

Subtract pending and original open risk from aggregate capacity.
Subtract pending and additional downside from the liquidation mark
from each period's room. Charging original open loss again here would
double count losses already reflected in E. Excess usage leaves zero
capacity. Preserve every applicable reason.

## Reviewing a proposal

Use ladder::scenario for synthetic (sequence, time, equity) tuples from
sequence one, with increasing timestamps and explicit modeled charges.
It assumes a complete synthetic path. It does not validate venue data.
Supply zero charges only when flat and unreserved.

Book::review_long checks the exact latest sample and reads the actual
[reservation](paper-capacity.md). The existing book uses a fixed flat
first observation. Its configured cap and scale can tighten the review.
An occupied book cannot admit a second entry, even after closing on the
same cut. After an entry fill, the flat anchor lacks a current mark.
Hold until independently reconciled. Never use zero for unknown risk.

Review::fits applies the loss and sizing checks in this model. It does
not check product limits, collars, execution depth or venue ownership.
For example, a USD 1000 entry can fit this risk budget while exceeding
the separate USD 50 order cap in the synthetic coordinator fixture.
Review::max_lots combines the
[sizing](paper-sizing.md) cash and trade bounds with aggregate and both
period limits. Estimate alone omits those extra constraints. Missing
evidence or unresolved conflicts give no reliable maximum. Otherwise
zero means no size fits. Reject invalid terms and arithmetic overflow.
Never silently resize. Require a new proposal and fresh inputs.

At USD 10000 the example long risks USD 24. At USD 9700 on a verified
new Monday its Caution budget is USD 18.1875. A maximum of 757812 lots
risks USD 18.187488, while 757813 risks USD 18.187512. On a day opening
at USD 10000 with current equity USD 9870, daily room is USD 20 before
commitments. Only 833333 lots fit despite a USD 24.675 trade budget.

The existing sensitivity and event replay APIs remain historical models.
This read-only review issues no approval and changes no journal bytes.
Replay derives the view from the entire verified history. In the USD 100 replay the
peak is 103.776 and the close is 97.782. Both runs reach Defensive.
Keep the original policy code pinned. Durable reset decisions and execution
enforcement require later batches. Stop on any rejected or stale input.

    cargo test --offline --locked --manifest-path integrations/maxwell/Cargo.toml --test equity ladder_cases:: -- --nocapture --test-threads=1

Expect eight tests and nine PASS ladder lines including Normal and
Caution. Repeat with --release before the test filter and compare.
