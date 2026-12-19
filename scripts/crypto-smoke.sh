#!/usr/bin/env bash
# Run synthetic examples and retain a verified journal.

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
root=artifacts/crypto-ci

mkdir -p "$root"

run_dir=$(mktemp -d "$root/run.XXXXXX")

journal="$run_dir/approval.riskj"
results="$run_dir/results.env"

printf 'result=failed\n' > "$results"

printf 'Smoke artifacts: %s\n' "$run_dir"

run_example() {
    local name="$1"
    shift

    cargo run "${mode[@]}" --locked \
        --manifest-path "$manifest" \
        --example "$name" -- "$@" 2>&1 |
        tee "$run_dir/$name.log"
}

require_line() {
    local file="$1"
    local line="$2"

    if ! grep -Fxq -- "$line" "$file"; then
        printf 'Missing expected output in %s: %s\n' \
            "$file" "$line" >&2

        exit 1
    fi
}

# ------------------------------------------------------------
# 1. Stateless offline approval
# ------------------------------------------------------------

run_example spot_approval

# ------------------------------------------------------------
# 2. Stateful offline approval
# ------------------------------------------------------------

run_example stateful_approval

# ------------------------------------------------------------
# 3. Durable approval and restart recovery
# ------------------------------------------------------------

run_example durable_approval "$journal"

test -s "$journal"

cp -- "$journal" "$run_dir/before-inspection.riskj"

# ------------------------------------------------------------
# 4. Independent journal inspection
# ------------------------------------------------------------

cargo run "${mode[@]}" --locked \
    -p riskrt-crypto \
    --example risk_journal_inspect -- "$journal" 2>&1 |
    tee "$run_dir/inspection.log"

# Read-only inspection must not change the journal bytes.

cmp -- "$journal" "$run_dir/before-inspection.riskj"

rm -- "$run_dir/before-inspection.riskj"

# ------------------------------------------------------------
# 5. Verify the expected final portfolio state
# ------------------------------------------------------------

require_line "$run_dir/inspection.log" \
    "Last sequence: 4"

require_line "$run_dir/inspection.log" \
    "Historical approvals: 1"

require_line "$run_dir/inspection.log" \
    "Latest snapshot version: Some(2)"

require_line "$run_dir/inspection.log" \
    "Active reservation: false"

require_line "$run_dir/inspection.log" \
    "Structural and semantic replay: PASSED"

# ------------------------------------------------------------
# 6. Publish successful validation evidence
# ------------------------------------------------------------

printf '%s\n' \
    'result=passed' \
    'mode=offline_synthetic' \
    'last_sequence=4' \
    'snapshot_version=2' \
    'active_reservation=false' \
    'inspection_read_only=true' \
    > "$results"

printf '\nCrypto smoke check passed.\nArtifacts: %s\n' \
    "$run_dir"
