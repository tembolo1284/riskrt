# Paired paper leg consumption

Phase 9 Batch 2 builds on a0bc5462c401717f24a456b2f3106ccfd7f42eda.
Use riskrt_crypto::collateral::durable::packages on Unix. Follow
[reservation recovery](reservation-recovery.md) for storage and ownership.

## Operating rules

1. Use one issuer per reconciled paper budget. Keep the approved request,
   trusted opening, policy version, unique history and latest confirmed
   journal sequence independently. Supply a trusted nondecreasing clock.
2. Compare the independently normalized limit order with the approved
   instruction. Check the full approval, role, client and leg IDs, product,
   quantity sign and units, scope, limit, proposal digest and post-only flag.
   The demo generates synthetic terms. No external orders are sent.
3. Either role may go first. Consume once with a unique attempt identifier.
   A successful consumption spends that role. If the caller loses a result,
   stop and inspect the history. Never repeat an uncertain submission.
4. A pending consumption blocks both new uses and release. Record paper
   acceptance only after independent positive evidence for that exact
   consumption. The API trusts the caller. A string alone proves nothing.
   Exact repeated evidence returns the prior receipt. A changed reference
   or cross-leg reuse fails. Acceptance is separate from fill accounting.
5. The second role must still be unused and strictly before expiry. Late
   evidence may resolve a pending observation without extending the deadline.
   Freeze unresolved execution uncertainty. A frozen history retains the
   entire hold and blocks subsequent evidence and consumption in this API.
6. A package that has never been consumed may still use the independently
   verified unsent release path. After any consumption all resources remain
   held even after both acceptances. Reconciliation belongs to a later batch.

## Recovery and compatibility

Use Progress.sequence for Config::recover, inspect and inspect_progress.
It counts every durable event. Snapshot.balances.sequence counts only
balance book transitions. Status::Reserved describes the hold. Consult
progress before interpreting leg usage. Never rely on a cached receipt
as a fresh authorization.

| Event | Progress sequence | Balance sequence |
|---|---:|---:|
| Issue | 1 | 1 |
| Consume spot | 2 | 1 |
| Record spot acceptance | 3 | 1 |
| Consume linear | 4 | 1 |
| Record linear acceptance | 5 | 1 |
| Optional freeze | 6 | 2 |

R9L1 records use the same locked R9A command, receipt and checkpoint
streams. Legacy unconsumed histories retain their original bytes. Once a
leg is consumed use Batch 2 or later readers. No truncation, repair or
migration is attempted. Retain a separate recovery floor to detect rollback
of all copies. CRCs detect accidental damage. Trust in the source of the
evidence and protection of the independent copy remain essential.

## Validation and next steps

    cargo test --locked --offline -p riskrt-crypto --test leg_consumption --test leg_recovery --test leg_process
    cargo run --locked --offline -p riskrt-crypto --example package_legs -- "$(mktemp -d)/paper"

The Linux failure suite uses SIGKILL and prlimit. Existing Faraday Gates 2
and 3 cover the managed spot regression. They do not exercise two-leg
execution. Batch 3 adds the adapter below. Phase 10 will cover
partial fills and separately reviewed hedge completion. No live execution,
wallet posting, collateral release after use or automatic hedge is enabled.

## Verified paper claims

Phase 9 Batch 3 uses riskrt_planck::package on Unix with Pauli
9e85841d44c93c74a0db38d5acc198a3e1000d18. Use a fresh Desk for one
dedicated pair. Keep the trusted account, opening, proposal, mapping,
nonzero managed history, login epoch and sequence floor independently.
The configured epoch must match exactly. Never treat an epoch change
as authorization to resend. The economic client IDs omit the login epoch.

1. Derive both request client IDs with client_id before registration.
   Use two dedicated clients and distinct nonzero catalog symbols under
   the same managed paper scope. Both orders are DAY limits with post-only
   disabled. Use the product name for both Pauli instrument ID and symbol,
   one lot minimum, and the universe version for the instrument version.
   A linear lot represents one contract with the exact underlying increment
   in the approved specification. No live or exchange futures support.
2. Supply stopped Pauli directories named spot and linear under a trusted
   root. Each has ids, orders, reports, claims and cancels journals with
   the .journal suffix, one registered wire ID 1 and no earlier history.
   Use trusted local storage and a single coordinating process.
3. Use Desk::create, Book::issue, then Book::consume for one role.
   The risk journal commits the exact plan digest before returning an
   unapproved Pauli plan. A human would still need to confirm it. Only the
   loopback tests simulate that action. The adapter never submits.
4. Book::record reopens all five journals per role with Pauli locks.
   Native recovery validates the claim and its report boundary. The
   pinned v1 reader also projects plan digest and clock fields from the
   locked claim because the native digest getter is private. Review the
   projection before changing Pauli versions. A completed write plus
   matching acceptance is required. Digests establish consistency only.
   The caller remains responsible for journal and clock provenance.
5. Use Desk::recover with the last confirmed Progress.sequence. Recheck
   both histories before any new use. Replay the observation only. Never
   recreate a lost plan or repeat an uncertain submission. For unresolved
   or conflicting evidence stop, preserve the original files, inspect risk
   separately with Desk::inspect and use Desk::freeze for uncertainty.
   Freeze is irreversible here. Keep the full hold after any consumption.
   Fills and cancellations block further use pending Phase 10.

The R9P1 header extension pins the route in all three streams. Ordinary
Batch 2 books retain their bytes. Never use low-level issuers as a
substitute for the adapter. No wallet posting, automatic hedge or new
venue gate is included.

    cargo test --offline --locked --manifest-path integrations/planck/Cargo.toml --test package_claims --test package_claim_process
