# riskrt

A multithreaded real-time portfolio risk engine in Rust. It turns streaming rate quotes into versioned yield curves and produces incremental PV, DV01 and par-quote bucket ladders for a portfolio of swaps and bonds, with [ferrumquant](https://github.com/tembolo1284/ferrumquant) as the pricing kernel.

The problem it solves is the one every rates desk has. Quotes tick thousands of times a second, every tick on a curve dirties every trade on that curve, and the desk wants to see the current risk, not a backlog of stale risk. riskrt is built so that each stage keeps up with the one below it by conflating work rather than queueing it, and so that a reader can never observe a half-applied update.

On a 10-second run with 2,000 trades on 3 curves and 6,000 ticks per second, the engine produced 1,492 full portfolio reprices (about 149 per second, 2.98 million trade prices with ladders) with zero failures and the risk snapshot never more than one curve set behind the market.

When something does fail, it is visible rather than silent. Every curve carries a health status and every trade carries a pricing status, both of them in the snapshot, over gRPC and on the CLI. A curve that cannot be rebuilt or a trade that cannot be priced keeps its last good numbers and is flagged, so a reader always knows which numbers reflect the market and which have stopped updating.

## Pipeline

```
feed threads ──channel──▶ conflator ──▶ quote store ──▶ curve builder ──▶ scheduler + workers ──channel──▶ aggregator ──▶ risk snapshots ──▶ gRPC server
 (N threads)              (1 thread)    (ArcSwap)       (1 thread +        (1 thread +                       (1 thread)     (ArcSwap)         (optional)
                                                         rayon pool)        rayon pool)
```

Data flows left to right. Two boundaries are bounded channels (backpressure); the rest are immutable versioned snapshots behind an `ArcSwap` that a slow consumer skips through to the latest (conflation). Every number carries the `MarketVersion` it was computed against. Shutdown runs the same direction: closing the feeds drains every stage in order with no stop flags.

| Crate | Role |
|---|---|
| `riskrt-core` | Plain data: ids, ticks, positions, portfolio, risk numbers |
| `riskrt-feed` | Tick sources, feed threads, the conflator |
| `riskrt-market` | The versioned quote store |
| `riskrt-curves` | Bootstrap with par-quote Jacobian, `CurveSet` with per-curve health, the curve builder |
| `riskrt-deps` | Curve-to-trades index and dirty set |
| `riskrt-pricing` | The `Pricer` trait, result validation, the ferrumquant adapter |
| `riskrt-sched` | Scheduler and pricing worker pool |
| `riskrt-agg` | Per-trade result table, `RiskSnapshot` with per-trade status |
| `riskrt-engine` | Wires the stages, owns shutdown, demo inputs, benches |
| `riskrt-proto`, `riskrt-grpc` | Protobuf schema and a gRPC server streaming risk, curves and quotes |
| `riskrt-cli` | The `riskrt` binary |

## Quick start

Rust 1.85 or later, and ferrumquant checked out beside this repository.

```
git clone https://github.com/tembolo1284/ferrumquant ../ferrumquant
./build.sh check                                   # fmt, build, test, clippy -D warnings
./build.sh run --trades 2000 --curves 3 --seconds 10
./build.sh run --grpc 127.0.0.1:50051              # same, served over gRPC
./build.sh bench quote_to_risk -- --iters 1000     # tick-to-risk latency percentiles
```

## Cryptocurrency and derivatives risk

riskrt is expanding beyond traditional fixed-income
valuation into a multi-asset quantitative portfolio
risk and pre-trade approval engine.

The `riskrt-crypto` crate provides deterministic,
fixed-point cryptocurrency risk calculations,
portfolio accounting, exposure management and
durable risk approval infrastructure.

### Supported functionality

| Capability | Status |
|---|---|
| BTC, ETH and SOL spot risk | Implemented |
| Pre-trade exposure and notional limits | Implemented |
| Cash and inventory sufficiency | Implemented |
| Durable risk approval issuance | Implemented |
| Single-use approval consumption | Implemented |
| Cash and inventory reservations | Implemented |
| Journal replay and restart recovery | Implemented |
| Partial-fill spot accounting | Implemented |
| Dirac-Pauli-Planck paper integration | Implemented |
| Linear dated futures exposure | Implemented |
| Linear perpetual futures exposure | Implemented |
| Combined spot and futures exposure | Implemented |
| Basis and directional stress testing | Implemented |
| Multi-leg fill endpoint analysis | Implemented |
| Indicative initial and maintenance margin | Implemented |
| Funding and financing forecasts | Implemented |
| Stressed collateral adequacy | Implemented |
| Durable multi-leg reservations | Planned |
| Multi-leg risk approval issuance | Planned |
| Derivatives settlement and reconciliation | Planned |
| Options Greeks and volatility risk | Planned |
| GPU-accelerated scenario revaluation | Planned |

Implemented derivatives analytics are diagnostic.
They do not currently constitute a live derivatives
execution approval or a venue-specific margin engine.

### Trading ecosystem

riskrt serves as the independent risk authority
within a broader quantitative trading ecosystem.

| Project | Responsibility |
|---|---|
| Dirac | Strategy research and trade proposals |
| FerrumQuant | Instrument valuation and financial analytics |
| cuPricer | GPU-accelerated pricing and scenario revaluation |
| Maxwell | Market data ingestion and distribution |
| riskrt | Portfolio risk, exposure limits and approvals |
| Pauli | Execution orchestration and connectivity |
| Planck | Paper matching and execution |
| FerrumDesk | Trade accounting and portfolio reporting |
| FerrumLog | Operational events and observability |
| Faraday | Infrastructure, deployment and integration testing |

### Crypto development roadmap

See [Crypto Development Roadmap](docs/crypto-roadmap.md)
for development phases, completed milestones,
architectural boundaries and upcoming integration work.

See also:

- [Crypto pre-trade risk](docs/crypto-pretrade.md)
- [Crypto persistence](docs/crypto-persistence.md)
- [Pauli integration](docs/pauli-riskrt-integration.md)
- [Desk exposure summary](docs/desk-exposure.md)
- [Risk-gated Planck execution](docs/crypto-risk-gated-planck.md)
- [Basis package risk](docs/crypto-basis-package-risk.md)
- [Carry and stressed collateral](docs/crypto-basis-carry-collateral.md)

### Crypto validation

The crypto crate can be validated independently:

    cargo fmt -p riskrt-crypto -- --check

    cargo test --offline --locked -p riskrt-crypto

    cargo clippy --offline --locked \
        -p riskrt-crypto --all-targets -- -D warnings

Run the basis risk demonstrations:

    cargo run --offline --locked \
        -p riskrt-crypto --example basis_package

    cargo run --offline --locked \
        -p riskrt-crypto --example basis_carry

## Documentation

| Document | Read it for |
|---|---|
| [docs/design.md](docs/design.md) | Each stage in detail, failure handling, the architectural decisions and the threading model |
| [docs/layout.md](docs/layout.md) | The workspace tree, dependencies, where things go |
| [docs/building.md](docs/building.md) | `build.sh`, CLI flags and what the output means, CI, the ferrumquant path dependency |
| [docs/validation.md](docs/validation.md) | Every correctness guarantee and its test, the flake loop, benchmarks and measured numbers |
| [docs/finance.md](docs/finance.md) | What is priced and how, risk conventions, what riskrt asked of ferrumquant, the commodities slice |

## Status

Done: the full pipeline with conflation and versioning, par-quote bucket risk through a Jacobian, per-curve health and per-trade status with failure injection tests, gRPC streaming of risk, curve shapes and quotes, CI, and criterion plus end-to-end latency benches. 161 tests.

On a 16-core laptop a tick reaches a published curve in 1.4 ms and every trade on that curve is repriced with ladders in 4.7 ms (median, 5.9 ms p99); a full 2,000-trade reprice is 5.3 ms. Details and the 2-core figures in [docs/validation.md](docs/validation.md#benchmarks).

Known limitations: one valuation date per session, an immutable portfolio per session, single-curve swaps only, and ferrumquant unpinned by choice while both repositories move.

Next: real instruments and a portfolio file (on-the-run Treasuries, a futures strip, spot OIS) and replayable market data for the desk screen; a commodities slice on ferrumquant's `fq-commod-core`, `fq-gas` and `fq-oil`; `riskrt-scenario` for whole-portfolio shifts and twists.
