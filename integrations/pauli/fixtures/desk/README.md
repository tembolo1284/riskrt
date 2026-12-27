# Desk exposure fixtures

All values are fictional.

| File | Origin |
| --- | --- |
| `pauli-desk-observation-v1.json` | Byte-for-byte copy of `pauli/crates/pauli-submit/fixtures/desk-observation-v1.json` at pauli commit `ba40c91`. |
| `pauli-desk-marks-v1.json` | Byte-for-byte copy of `pauli/crates/pauli-submit/fixtures/desk-marks-v1.json` at pauli commit `ba40c91`. |
| `exposure-policy.json` | Fictional limits, written by hand. The ETH limit is below the fixture's ETH value so one line shows a breach. |
| `desk-exposure-v1.json` | Written by `desk_exposure publish` from the three files above. |

`SHA256SUMS` lists the digest of each file. The tests fail when
`desk-exposure-v1.json` is no longer what the code produces.

No real balance, price or limit is kept here.
