# Joint paper cash review

Use riskrt-funding Registry::joint_cash for an isolated USD18 account
containing one signed perpetual funding series and one fee history.
This is a read-only comparison. It creates no spendable balances,
positions, hold releases, new journal records or execution approvals.

## Required evidence

1. Pin the paper venue, account, portfolio, contract, interval, trusted
   keys, distinct history IDs and expected coverage outside the journals.
   Recover the [signed funding archive](funding-evidence.md) with its
   independent minimum count. A suspended history stays ineligible.
2. Rebuild all accepted [fee claims](package-consumption.md) in registry
   order. Supply both closed fee journals and the independent fee-only
   statement. The fee control balance never funds the combined account.
3. Authenticate the combined statement and its order independently.
   Pin its source, exact version, opening atoms and age limit separately
   from the statement. Both account statements must be settled USD18
   with the same as-of time. Neither is authenticated by this comparison.
4. Use one cash movement namespace, different funding and fee sources
   and two further accounting sources. Numeric funding references
   must never reuse a fee cash ID, even with leading zeros or on a zero.
   Authenticate source mappings before intake. IDs alone prove no trust.

## Cut and arithmetic

The opening is just after the funding window start. Supply unsigned
Unix nanoseconds for as-of and review time. Funding endpoints use Unix
seconds. Include every scheduled endpoint through the cut, including
an endpoint exactly at the cut. A fee package settles as one group at
review, with its last terminal time inside the window.

Follow the external statement order. Preserve funding endpoint order
and fee acceptance order within it. Do not infer the interleaving from
trade times. Match each funding movement and each complete package
exactly, including the original approval, all hedge rows and zeros.
Within a package use the same line order as the fee book.

Apply each signed movement or atomic package net to the one opening
balance. Reject every unsigned underflow or overflow, even if a later
movement would undo it. Check both gross sides, signed net and close.

| Synthetic USD18 atoms | Debit | Credit | Net |
|---|---:|---:|---:|
| Fees | 45500000000000001 | 9100000000000000 | -36400000000000001 |
| Funding | 12500000000000001 | 12500000000000002 | 1 |
| Combined | 58000000000000002 | 21600000000000002 | -36400000000000000 |

Opening 1000000000000000000 gives closing 963600000000000000.
The one-atom difference from the fee-only close must survive recovery.

## Replay and refusal

Retain the R11J1 SHA-256 checkpoint independently after acceptance.
It binds the fee checkpoint, signed series configuration and keys,
account controls, ordered economic records and totals. Equivalent
signed delivery retries leave the economic result unchanged. A different
interleaving requires a different checkpoint even at the same close.

Recover both histories with their external evidence, repeat the review
at the original time and call Report::verify with the retained bytes.
Recheck freshness for any new review. A digest alone cannot establish
authenticity or detect rollback of every copy. Preserve all evidence on
failure. Never lower the expected cut or repair a journal on replay.

    cargo test --offline --locked --manifest-path integrations/funding/Cargo.toml --test intake joint:: -- --nocapture
    cargo test --offline --locked -p riskrt-crypto --test linear_fees --test fill_process
