# Historical Maxwell spot exposure

Use riskrt-maxwell with output from a successful offline replay-events
of a retained Maxwell v2 tape. Pin the tape, starting ID, drill mode,
positions and producer revision independently. SPOT1 cannot authenticate
its own contents. Rebuild from the beginning on restart.

The synthetic fixture uses Maxwell f203d84623d60212530e832c664230d70c27f1de
and its drill test with a second heartbeat ending each session. Streams
9, 10 and 11 carry BTC, ETH and SOL. Base session offsets are 0, 3 and 6.
The drill replaces ETH with offset 4. Limit input to 8192 LF records
of at most 512 bytes each. Reject sequence gaps and malformed input.
Fault repeats source metadata, increments publication and prevents a
successful finish. End and Unavailable also withdraw the matching mark.

Replay simulates delivery at the running maximum receive time and returns
historical observations only after all expected sessions end. For incremental
paper tests provide wall time, monotonic time and a fixed clock error in ns.
Recheck mark before use. Close on disconnect or reader failure. A heartbeat
cannot reset depth age. The earlier deadline wins, including equality.

Use the ask for gross long exposure. Convert exact E8 prices to cent ticks
and externally supplied E8 positions to lots. Round exposure up once in
riskrt-crypto. Available inventory stays zero. The seconds timestamp is
descriptive only. This supplies no sale proceeds, reservations or approvals.

Run cargo test --offline --locked --manifest-path integrations/maxwell/Cargo.toml
from the repository root. Gate 6C remains open across consumers.
