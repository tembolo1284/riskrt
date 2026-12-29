# Pauli Part 7A Batch 2 — durable Coinbase evidence intake

The standalone riskrt-coinbase-replay integration crate accepts
canonical pauli.execution-replay.v1 receipts for Coinbase BTC-USD
BUY orders. Both explicitly selected modes accept saved evidence only.

It has no dependency on the execution adapter, ledger, approval path
or network client. Gate 3 journals and APIs are unchanged.

## Integrity and economics

Typed JSON rejects unknown fields and duplicate members. Canonical
bytes, including the final newline, must match Pauli's representation.
The body digest, stable export and execution IDs, source checksum
syntax, scope, terminal status, quantity and price grids, fees, exact
gross and aggregate amounts are independently checked.

Integer atom strings use scale 18. Checked u128 arithmetic reduces
the gross denominator before multiplying, with no rounding.

A receipt hash is not a signature. Original Pauli export reconstruction,
source provenance, actual account mapping and commission denomination
are separate conditions. The demo independently invokes Pauli's
original export verifier. Rust intake does not establish provenance.

## Durable identity and binding

An explicit local account label, expected mode, Coinbase portfolio,
venue and BTC-USD product bind a journal at creation.

Use exactly one authoritative evidence registry per scope on the
Linux host. The local label is not proof of actual account ownership.

The journal stores a scope genesis and each distinct accepted receipt
in checksum-chained, length-delimited frames. Creation is exclusive.

A nonblocking exclusive file lock guards every operation, including
recovery. Successful appends are fsynced before returning an admission.
The containing directory must be private. Initialize explicitly,
never create a replacement on missing or corrupt state.

Every restart reconstructs the entire index by repeating validation.

Identical receipt redelivery returns the original admission including
its original sequence and counts, without appending.

A new receipt can repeat previously accepted exact orders. Only new
order economics increment unique evidence totals.

Reusing an export identity with altered content, or reusing client,
venue order, entry, trade or execution identity under a different
order, rejects the entire receipt.

Unfilled quantity is not a released hold. Gross quote is not a net
USD debit. Commission currency stays unknown. All seven authority
flags stay false.

The index does not post or release anything; even a first acceptance
is not an accounting approval.

## Operation

From riskrt with the sibling Pauli checkout:

    bash scripts/coinbase_replay_intake_demo.sh

The temporary synthetic registry is initialized, then ingested and
recovered by separate processes. The demo compares acceptance bytes
and unchanged journal bytes; a wrong account is refused.

The CLI requires an explicit command:

    riskrt-coinbase-replay init JOURNAL ACCOUNT MODE PORTFOLIO
    riskrt-coinbase-replay ingest JOURNAL ACCOUNT MODE PORTFOLIO RECEIPT
    riskrt-coinbase-replay inspect JOURNAL ACCOUNT MODE PORTFOLIO

MODE is OfflineOnly or SupervisedLive (saved evidence only).
BTC-USD and coinbase-spot are fixed by this version.

Limits:

- 32 orders per receipt.
- 10,000 fills per receipt.
- 32 MiB per receipt.
- 1,024 distinct accepted receipts.
- 128 MiB journal.

The local filesystem must support file locks and fsync. Do not use
a network filesystem, untrusted path ancestors or a shared writable
directory.

No rotation, automatic retry, tail repair or truncation is provided.

Stop on any ambiguous I/O result and recover the existing journal
under supervision. A torn or altered frame refuses recovery.

The hash chain does not detect replacement with an earlier complete
valid prefix, or a coordinated rewrite of all hashes. Protect and
back up the authoritative path. External checkpoint anchoring and
disaster restoration are not implemented here.

Separate registries, hosts and modes do not share deduplication state.
No live journal handoff is authorized.

## Next batch

Establish verified provenance and account binding, known fee currency,
independent wallet reconciliation, opening balances and durable
ledger posting identities in the authoritative riskrt accounting
service.

Keep this evidence registry distinct from that ledger.

## Phase 11 Batch 3

Run bash scripts/coinbase_replay_intake_demo.sh with sibling Pauli.
The demo reconstructs the replay, checks the fixture pins and compares
two fresh preview processes and unchanged registry bytes.

    riskrt-coinbase-replay anchor JOURNAL ACCOUNT OfflineOnly PORTFOLIO
    riskrt-coinbase-replay preview JOURNAL ACCOUNT OfflineOnly PORTFOLIO ANCHOR FEE_SHA256 FILE

Retain the anchor separately at a trusted cut. It commits to the account
binding and the ordered sequence and file digest of every admission.
Pin the exact fee file separately. Regenerating either pin from suspect
inputs defeats that check. Neither digest proves venue provenance.

The fee statement is a synthetic BTC-USD BUY fixture with explicit USD
charges. Supply one row per distinct execution, including zero fees.
Each execution ID, trade ID, base, gross and fee must agree. Amounts are
canonical scale-18 atom strings. Use compact JSON with sorted object
keys and one final LF, as for replay. The preview accepts at most 10,000
charges and 4 MiB. Empty statements and unsupported currencies fail.

The three proposed posting IDs hash canonical JSON arrays containing
riskrt-paper-post-v1, the binding, execution ID and component label.
Receipt grouping, fee references and amounts cannot change the keys.
Reject different economics under a reused key before any future posting.
Output order is deterministic. Reordered receipt history changes its anchor.

Every original authority flag remains false. This comparison provides
no spendable funds, durable posting, hold release or permission to trade.
The replay fee currency remains unknown. Actual fee denomination, funding
events, source authentication and wallet settlement remain separate work.
