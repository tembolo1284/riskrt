# Paper review of one BTC-USD bracket

Use Marks::review_bracket for a historical decision at the first flat
[capacity](paper-capacity.md) observation. No approval, reservation,
cancellation or order is produced. A fit only describes this instant.
Keep each input and report, including rejected proposals, for replay.

## One entry, two alternative exits

Plan models a passive buy at or below the bid. Both Sell records name
the entry and each other. Use four distinct nonzero IDs for proposal,
entry, stop and target. Both children must be reduce-only and cover
the full proposed E8 quantity. One BTC is 100000000 lots. Prices are
USD cents per BTC. Require positive stress below stop, stop below
entry and target above ask. No averaging down or outside positions.

These are intended instructions. Before any later paper execution,
Pauli must prove that only filled inventory can be sold. A partial
exit reduces the sibling's executable balance. A full exit cancels
it. Missing or conflicting reports require reconciliation. Never
reserve two independent sells or treat a price trigger as a fill.

## Independent inputs

Requery stream 9 through Maxwell. Require the same session, publication,
sequence, ask and size. Rebuild the exact equity sample including bid,
depth, source times and wallet. Require evaluation before exclusive
proposal expiry, which may not exceed the quote deadline. Invalidation
and monotonic expiry block reuse. Retain the original SPOT1 rows and
both clocks. A new observation needs a new review.

Pass a separate complete portfolio assessment input, with matching
scope, sources, versions, balances and mark. Check the wallet and book
times at the portfolio API's whole-second precision. Equity still
checks nanoseconds. Both inputs come from trusted offline collectors.
The plan cannot select fees, slippage, policy or drawdown scale.

## Interpreting the result

Hold means there is no usable decision. Inspect the nested error.
For a report, read risk.reasons, impact.restrictions and blocks together.
Use only the outer fits() and max_lots. None means no reliable maximum.
Some(0) means no positive size fits. Preserve the requested size.
A different size needs a new proposal and review. This read-only
function does not enforce uniqueness across calls.

Charge entry principal plus the coordinator's conservative fee buffer.
Round the higher of ask and limit notional up to cents and round its
fee up to cents. Subtract slipped stop proceeds net of the equity exit
rate. This replaces the linear buy fee exactly once. Compare that USD18
loss with trade, aggregate, daily and weekly room. Also check cash,
quantity, collar, product and gross limits, both displayed depths and
the per-order cap at the higher target price. Recheck execution rules
at activation. Displayed depth cannot guarantee a future exit price.

Each size test is constant or becomes stricter as lots increase at a
fixed cut. Binary search finds the largest fitting whole quantity.
Target net is sale proceeds after exit fees. Subtract required_atoms
to assess the modeled outcome. Even a higher target can lose money
after fees. Strategy profitability is a separate Dirac question.

## Worked synthetic case

USD 10000 equity on Monday at 00:00 UTC. Bid 100000, ask 100000.01,
buy at bid, stop 98000, adverse move 200, target 110000. Buy buffer
100 bp, exit cost 10 bp. The coordinator caps each order at USD 50.

| E8 lots | Result |
|---:|---|
| 50000 | Entry at the ask mark rounds to USD 50.01 and target exceeds the cap |
| 45455 | Entry fits but target rounds to USD 50.01 |
| 45454 | Target rounds to USD 50.00 and the complete plan fits |

At 45454 lots, entry cash is USD 45.914 including a USD 0.46 buffer.
Stop loss is USD 1.504442012. Modeled target gain is USD 4.0354006.
With wider caps, 757999 lots cost USD 24.997301022 of stop risk.
One more costs USD 25.007324 and breaches the USD 25 trade budget.

    cargo test --offline --locked --manifest-path integrations/maxwell/Cargo.toml --test equity bracket_cases:: -- --nocapture --test-threads=1

Repeat with --release. Expect eight matching PASS bracket lines and
identical reports after rebuilding the stream and reopening the paper,
equity and capacity journals. A later batch must persist acceptances
and denials and bind actual Dirac and Pauli messages. The single flat
cut does not prove entry after a drawdown or implement tier recovery.
