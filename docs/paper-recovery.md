# Phase 12.5 — Paper recovery decisions

This historical experiment follows one fixed-capital BTC buy. It issues
no orders, approvals, liquidations, cancellations or releases. It never
updates the [reservation book](paper-capacity.md) or its sizing scale.

## What can change

Use Rules with a nonzero version and trial set to None for the sticky
[paper ladder](paper-ladder.md). No recovery threshold or waiting period
has been adopted. Only an explicit Trial enables the experiment.

The report keeps the worst tier ever reached, the high-water mark and
both UTC periods. State.effective starts Normal and always tightens to at
least the current drawdown tier. A rebound alone changes no restriction.
An Applied decision relaxes only the experimental tier, exactly one rung.
Moving from Critical to Halted still permits zero risk. The next step
requires a new qualifying observation, another full wait and new IDs.

## Evidence at each observation

Use Log::create with two new private directory paths, the equity Policy
and Rules. Supply every Row in observation order, including denials.
The equity validator checks each Sample. The wallet and quote must match
the paper coordinator and policy. Time comes from the quote evaluation
in Unix nanoseconds. The cover and request are trusted paper inputs.
Their IDs refer to externally retained records. They do not authenticate
an operator or establish that a venue installed the exits.

For a trial, choose a strict recovery threshold B from 1 to 300 bp and
a positive wait in nanoseconds. Require E > floor(H*(10000-B)/10000).
H and E are USD18. A qualifying observation also needs all of the following.

- A reconciled cover at the same instant naming the exact execution.
  No pending lots or cash holds. Both exit quantities equal the E8
  inventory. Flat requires no order and zero charges.
- Positive original open risk for a position, strictly below aggregate
  capacity. Additional marked risk must leave room in both periods.
  A missing opening, a latch or a coverage gap breaks the wait.
- To carry time forward, require the next quote sequence, advancing
  book, exchange and wallet times, the same fill and a previous quote
  still valid at the next cut. Prior evidence must still meet max age.
  Otherwise start at the new qualifying mark. Never infer unsampled prices.

Bind the request to history, recovery version, observation number,
evaluation time, prior tier and immediate successor toward Normal.
Reason 2 records a manual Critical review. Reason 1 records ordinary
reconciliation. Use separate nonzero decision and evidence IDs. Retire
both even on denial. Keep fill identifiers within 255 bytes.

Observed means no request. Reused flags spent IDs. Binding flags invalid
fields. Disabled keeps the sticky policy. Blocked means the evidence
fails a condition. Waiting means the interval is short. Only Applied
changes the experimental tier toward Normal. Never route from this state.

## Recovery and worked example

Retain the full ordered input separately. Log::recover recomputes up to
4096 rows and compares both recovery.bin streams through EOF, including
rule parameters, clocks, charges, decisions and resulting state. Paired
rollback detection requires the independent complete archive. The two
files have distinct role tags. An exact last retry returns None. Stop on
any error. After uncertain writes the handle is poisoned. Preserve both
copies for review. Never truncate or start over to clear a hold.

In the test, USD 100 less USD 20.20 paid plus USD 3.996 of net inventory
leaves USD 83.796. A rebound to USD 100.1796 cannot clear the weekly halt.
After a verified Monday opening the trial requires drawdown strictly
below 100 bp for one second. Half a second fails. The next request
records Critical to Halted. Five distinct decisions reach Normal.
Another decline returns immediately to Critical with the peak intact.

    cargo test --locked --offline --manifest-path integrations/maxwell/Cargo.toml --test equity recovery_cases:: -- --nocapture --test-threads=1

On Linux expect eight tests. Repeat with --release and compare the eight
PASS recovery lines. Include a fresh-process restart, an interrupted
write, two identical runs and recovery before and after every step.
