#!/usr/bin/env bash
set -euo pipefail
umask 077

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
PAULI="${1:-$ROOT/../pauli}"
MANIFEST="$ROOT/integrations/coinbase-replay/Cargo.toml"

export PYTHONDONTWRITEBYTECODE=1
export CARGO_NET_OFFLINE=true

RUN="$(mktemp -d)"
trap 'rm -rf -- "$RUN"' EXIT

FIX="$PAULI/crates/pauli-submit/fixtures/execution-export-v1.json"

ARGS=(
    --mode OfflineOnly
    --portfolio-id paper-portfolio-001
    --product-id BTC-USD
)

python3 "$PAULI/scripts/replay_execution_exports.py" build \
    "${ARGS[@]}" \
    --receipt "$RUN/receipt.json" \
    "$FIX"

python3 "$PAULI/scripts/replay_execution_exports.py" verify \
    "${ARGS[@]}" \
    --receipt "$RUN/receipt.json" \
    "$FIX"

cmp \
    "$RUN/receipt.json" \
    "$ROOT/integrations/coinbase-replay/fixtures/execution-replay-v1.json"

intake() {
    cargo run \
        --offline \
        --locked \
        --quiet \
        --manifest-path "$MANIFEST" \
        -- "$@"
}

BINDING=(
    "$RUN/evidence.journal"
    test-account
    OfflineOnly
    paper-portfolio-001
)

intake init \
    "${BINDING[@]}" \
    > "$RUN/initial.json"

intake ingest \
    "${BINDING[@]}" \
    "$RUN/receipt.json" \
    > "$RUN/first.json"

cp \
    "$RUN/evidence.journal" \
    "$RUN/before.journal"

intake ingest \
    "${BINDING[@]}" \
    "$RUN/receipt.json" \
    > "$RUN/second.json"

cmp "$RUN/first.json" "$RUN/second.json"

cmp \
    "$RUN/evidence.journal" \
    "$RUN/before.journal"

intake inspect \
    "${BINDING[@]}" \
    > "$RUN/summary.json"

if intake ingest \
    "$RUN/evidence.journal" \
    wrong-account \
    OfflineOnly \
    paper-portfolio-001 \
    "$RUN/receipt.json"
then
    echo "ERROR: wrong account accepted" >&2
    exit 1
fi

cmp \
    "$RUN/evidence.journal" \
    "$RUN/before.journal"

python3 - "$RUN" <<'PY'
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])

admission = json.loads(
    (root / "first.json").read_text()
)

summary = json.loads(
    (root / "summary.json").read_text()
)

assert admission["new_orders"] == 1
assert admission["new_executions"] == 2

assert admission["new_filled_base_atoms"] == "10000000000000000"
assert admission["new_gross_quote_atoms"] == "999850000000000000"

assert summary["receipts"] == 1
assert summary["unique_orders"] == 1
assert summary["unique_executions"] == 2

assert summary["unique_filled_base_atoms"] == "10000000000000000"
assert summary["unique_gross_quote_atoms"] == "999850000000000000"

assert all(
    v is False for v in admission["authority"].values()
)

assert all(
    v is False for v in summary["authority"].values()
)

print(json.dumps(summary, indent=2, sort_keys=True))
PY

sha256sum "$RUN/first.json" "$RUN/second.json"

echo "DURABLE COINBASE REPLAY INTAKE PASSED"
echo "No venue connections, ledger postings or reservation releases."
