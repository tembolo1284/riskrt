#!/usr/bin/env bash
# Verify the core crypto crate and the separate Pauli adapter.

set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

mode=()

case "${1:-}" in
    "")
        ;;
    --offline)
        mode+=(--offline)
        shift
        ;;
    *)
        echo "Usage: $0 [--offline]" >&2
        exit 2
        ;;
esac

[[ $# -eq 0 ]] || exit 2

manifest=integrations/pauli/Cargo.toml

step() {
    printf '\n==> %s\n' "$*"
}

need_file() {
    [[ -f "$1" ]] || {
        printf 'Missing required file: %s\n' "$1" >&2
        exit 1
    }
}

# ------------------------------------------------------------
# Validate repository layout and dependency manifests
# ------------------------------------------------------------

need_file ../ferrumquant/crates/fq-rates/Cargo.toml

need_file ../pauli/crates/pauli-core/Cargo.toml

need_file ../pauli/crates/pauli-intent/Cargo.toml

need_file Cargo.lock

need_file integrations/pauli/Cargo.lock

# ------------------------------------------------------------
# Core crypto crate
# ------------------------------------------------------------

step "Crypto core formatting"

cargo fmt \
    -p riskrt-crypto \
    -- --check

step "Crypto core tests and examples"

cargo test "${mode[@]}" \
    --locked \
    -p riskrt-crypto \
    --all-targets

cargo test "${mode[@]}" \
    --locked \
    -p riskrt-crypto \
    --doc

step "Crypto core Clippy"

cargo clippy "${mode[@]}" \
    --locked \
    -p riskrt-crypto \
    --all-targets \
    --no-deps \
    -- -D warnings

# ------------------------------------------------------------
# Pauli integration workspace
# ------------------------------------------------------------

step "Pauli adapter formatting"

cargo fmt \
    --manifest-path "$manifest" \
    -- --check

step "Pauli adapter tests and examples"

cargo test "${mode[@]}" \
    --locked \
    --manifest-path "$manifest" \
    --all-targets

cargo test "${mode[@]}" \
    --locked \
    --manifest-path "$manifest" \
    --doc

step "Pauli adapter Clippy"

cargo clippy "${mode[@]}" \
    --locked \
    --manifest-path "$manifest" \
    --all-targets \
    --no-deps \
    -- -D warnings

# ------------------------------------------------------------
# Synthetic end-to-end validation
# ------------------------------------------------------------

step "Synthetic end-to-end smoke test"

bash scripts/crypto-smoke.sh "${mode[@]}"

step "Signed paper funding"
fund=integrations/funding/Cargo.toml
cargo fmt --manifest-path "$fund" -- --check
cargo test "${mode[@]}" --locked --manifest-path "$fund" --all-targets
cargo clippy "${mode[@]}" --locked --manifest-path "$fund" --all-targets -- -D warnings

step "Maxwell SPOT1 paper marks"
mx=integrations/maxwell/Cargo.toml
cargo fmt --manifest-path "$mx" -- --check
cargo test --offline --locked --manifest-path "$mx" --all-targets
cargo clippy --offline --locked --manifest-path "$mx" --all-targets -- -D warnings

step "Crypto integration check passed"
