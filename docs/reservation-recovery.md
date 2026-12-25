# Paper reservation recovery

For paired paper approvals see [leg consumption](package-consumption.md).
Use the full journal sequence as the recovery floor after leg activity.

Phase 8B Batch 3 adds Checkpoint under riskrt_crypto::collateral::durable.
The checkpoint records evidence. Only Book computes reservation economics.
This procedure grants no execution, accounting or release authority.

## Provisioning

1. Use one owner and one active package per paper account. Keep the funds
   isolated from SpotLedger and any other book. Use trusted Unix storage
   with working locks and fsync. The Linux failure test needs Bash and prlimit.
2. Retain the original reconciled Opening, capacity and a unique nonzero
   u128 history ID outside the primary book. Keep an independent minimum
   sequence for the last confirmed event. Never recycle a history ID.
3. Select two fresh, disjoint directories under existing trusted parents.
   Use a separate retention volume with independent backup and restore.
   The code enforces separate paths. It cannot establish physical isolation.
4. Construct Checkpoint::new(retention, history) and call
   create(primary, opening, capacity) once. Reopen with recover. Never
   create over missing, partially initialized or damaged state.

## What is durable

The command, receipt and checkpoint are appended and synced in that order.
The checkpoint includes the command length and complete canonical receipt,
which starts with the command. Each file binds the same opening and history.
The writer returns success only after all required syncs and file checks.
A duplicate returns the historical receipt. Use view for current balances.

Version 2 uses R8BC0002 and R8BR0002 for commands.bin and receipts.bin.
The independent checkpoints.bin uses R8BK0001. Legacy Store methods only
open v1. No automatic conversion or fallback is available. Keep active v1
books on their established recovery path. Provision a new book only from
an independently reconciled idle opening with no outstanding obligations.

## Recovery drill

1. Stop all writers and dispatch. Preserve all originals and evidence.
   An interrupted write invalidates the handle. Never retry an uncertain
   submission. Do not truncate records or infer a release from expiry.
2. Use retained_sequence(&opening, capacity) for read-only diagnostics.
   It replays the retained stream alone and gives no spendable balance.
3. Run inspect(primary, opening, capacity, minimum) with the externally
   retained floor. Recovery compares every record, including earlier
   commands when two histories have identical final balances.
4. If the primary pair is older, quarantine it. Stage a complete known-good
   pair in a fresh private directory away from retention. Repeat inspect
   against the original independent checkpoints. Never promote an unmatched
   suffix, lower the minimum, or rebuild retention from a suspect book.
5. If any file is missing, damaged, ahead of its peers or mismatched,
   keep the account blocked pending independent reconciliation. If inspection
   succeeds, establish a single canonical primary path and use recover with
   the same inputs and floor. Verify frozen holds before resuming paper work.
   ReleaseUnsent still requires trusted proof that neither leg was sent.

A coordinated rollback of all three files needs the external minimum.
A coordinated rewrite at the same sequence needs authenticated external
evidence. CRC32 detects accidental damage. This batch supplies neither an
off-host service nor authentication. The example uses synthetic local paths.
