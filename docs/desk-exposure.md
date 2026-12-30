# Desk Exposure Summary

## Purpose

The desk shows what Pauli and riskrt recorded. It computes
no risk number of its own.

This summary is the riskrt half of that: current marked
exposure in BTC, ETH, SOL, ADA, XRP and LINK, each measured
against an explicit limit, written as one file the desk can
display.

It lives in the Pauli adapter:

~~~text
riskrt/integrations/pauli/src/desk.rs
riskrt/integrations/pauli/examples/desk_exposure.rs
~~~

## Inputs and Output

Pauli publishes two sealed files into a desk snapshot
directory. riskrt reads both and writes a third.

~~~text
SNAPSHOT_DIR/pauli/coinbase-accounts.json    pauli.desk-observation.v1
SNAPSHOT_DIR/pauli/coinbase-marks.json       pauli.desk-marks.v1
SNAPSHOT_DIR/riskrt/crypto-exposure.json     riskrt.desk-exposure.v1
~~~

The tool loads no credentials and opens no network
connection. It writes only the third file, staged beside it
and renamed into place.

## Rules

- The arithmetic is riskrt-crypto's own: `marked_exposure`,
  `limit_utilization` and `concentration_bps`.
- Long inventory is valued at the ask.
- Rounding is always against the holder. Quantities round up
  to lots of 0.00000001, marks round up to ticks, and values
  round up to cents.
- A tick is one cent for BTC, ETH and SOL. For ADA, XRP and
  LINK it is 0.000001 USD, because a whole cent would
  overstate a coin priced near a dollar by a percent or more.
  Such a line states its own `price_scale`. The file's `units`
  and every other line are unchanged.
- Balances older than `max_age_seconds`, or dated after the
  assessment, refuse the whole summary. Nothing is written
  and the previous file is left to age.
- A product whose wallet Pauli could not read, or whose mark
  is missing or too old, is reported as unknown with the
  reason. It is never reported as zero.
- When any covered product is unknown, no gross total and no
  concentration is stated.
- Wallets riskrt does not model, or that have no limit, are
  named under `outside`. They are not valued.
- Pauli may give the venue's amounts for a wallet that is not
  ready to trade. They are checked like any wallet row and
  used for nothing: the wallet is still unreadable here.
- A wallet the venue reports as not ready is named as
  `wallet not ready`. One Pauli could not read for any other
  reason is `wallet unreadable`.
- A fixture is fictional. It is assessed on its own clock
  and is never written into a live snapshot.

## What It Is Not

The summary is diagnostic.

- It rests on venue-observed wallet balances, not on a
  reconciled riskrt ledger. `summarize_portfolio` is not
  used, because it requires a complete and idle snapshot.
- `complete_and_idle`, `accounting_posted` and
  `trading_authorized` are always false.
- It reserves nothing and approves no order. Every order
  still needs its own pre-trade review.
- The gross limit is measured against the covered products
  only.

## Limits File

Limits are stated in a JSON file kept outside the repository
and outside the snapshot directory. There are no defaults.

~~~json
{
  "schema": "riskrt.desk-exposure-policy.v1",
  "version": 1,
  "max_age_seconds": 120,
  "max_gross_position_usd": "5000",
  "products": {
    "BTC-USD": { "max_position_usd": "2000" },
    "ETH-USD": { "max_position_usd": "1000" },
    "SOL-USD": { "max_position_usd": "500" }
  }
}
~~~

Amounts are dollars with at most two decimals, written as
text. Only BTC-USD, ETH-USD, SOL-USD, ADA-USD, XRP-USD and
LINK-USD can be named. The version and checksum of the file
that was used are recorded in every summary.

The file may also name wallets to count as cash:

~~~json
  "cash_at_par": ["USDC"]
~~~

The portfolio value then counts each unit in those wallets as
one dollar. No mark supports that price. It is the file's own
statement, made by whoever wrote the file. It changes no
exposure and no limit, and the wallets stay under `outside`.
At most four currencies can be named, and neither USD nor a
currency riskrt prices can be one of them.

## Portfolio Value

Asked with `--portfolio`, the summary also states what the
holdings and the cash are worth, under `portfolio`.

- It is a value, not an exposure. Holdings are priced at the
  bid, and each holding and the cash round down to cents
  before they are added. The exposure never understates and
  the value never overstates, so the two differ by design.
- The cash is the total of the USD wallets, as the venue
  states it. Cash in another currency is not converted.
- The value is stated only when every covered product and
  the cash are measured. Otherwise the line is unknown, with
  the reason.
- A wallet the limits file names under `cash_at_par` is
  listed under `par_cash` at one dollar a unit, rounded down
  to cents, and joins the net. A named currency with no
  wallet counts as nothing. If the venue reports such a
  wallet as not ready, or pauli could not read it, no value
  is stated.
- The other wallets under `outside` are counted as
  `unvalued_wallets`. No amount includes them, so the net is
  the worth of the covered products, the cash and the cash
  at par, not of the whole account.
- It states no cost and no profit or loss.
- The section is off unless asked for. A reader written
  before it existed refuses a file that carries it. The same
  holds for `par_cash`, which is written only when the limits
  file names a wallet.

## Running

From the riskrt repository root:

~~~bash
cargo run \
    --offline \
    --locked \
    --manifest-path integrations/pauli/Cargo.toml \
    --example desk_exposure \
    -- publish SNAPSHOT_DIR POLICY_FILE --watch 15
~~~

Without `--watch` it publishes once. The lines it prints
carry no amount. `--portfolio` goes directly after the
limits file, before `--watch`.

To check a file and print every number in it:

~~~bash
cargo run \
    --offline \
    --locked \
    --manifest-path integrations/pauli/Cargo.toml \
    --example desk_exposure \
    -- verify SNAPSHOT_DIR/riskrt/crypto-exposure.json
~~~

`verify` accepts a file only when every number in it can be
derived again from the quantities, marks and limits it
records, and a portfolio value only when it follows from the
recorded quantities, bids and cash.

## Validation

~~~bash
./scripts/check-crypto.sh --offline
~~~

The fixtures under `integrations/pauli/fixtures/desk` are
Pauli's own fictional desk files and the summary riskrt
produces from them.
