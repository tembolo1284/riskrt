"""Compare riskrt with frozen Dirac observations and challenge the reader."""

import csv
import json
import shutil
import subprocess
import sys
import tempfile

from collections import Counter
from pathlib import Path

exe, src, dest = map(Path, sys.argv[1:])


def require(ok, msg):
    if not ok:
        raise SystemExit(msg)


def run(path):
    return subprocess.run(
        [exe.resolve(), path],
        capture_output=True,
        timeout=30,
    )


a, b = run(src), run(src)

for p in (a, b):
    require(p.returncode == 0, p.stderr.decode())

require(a.stdout == b.stdout, "replay changed")

rows = list(
    csv.DictReader(a.stdout.decode().splitlines())
)

counts = Counter(r["guard"] for r in rows)

require(
    counts == dict(
        Gap=26,
        Unresolved=3,
        Breach=7,
        Review=29,
    ),
    counts,
)

keys = set()

for r in rows:
    case, i = r["case"], int(r["index"])

    keys.add((case, i))

    d = json.loads(
        (src/case/f"{i:04}.rec")
        .read_bytes()
        .splitlines()[2]
    )

    x = d["inventory"]

    buy = (
        0 if d["entry_state"] == "done"
        else 100-x["bought"]
    )

    guard = (
        "Breach" if d["breached"]
        else "Gap" if x["shortfall"]
        else "Unresolved" if d["freeze"]
        else "Review"
    )

    expected = [
        d["event_id"],
        x["open"],
        x["reserved"],
        x["protected"],
        x["shortfall"],
        buy,
        x["open"]+buy,
        d["gap_ms"],
        d["breached"],
        d["closed"],
    ]

    require(
        list(r.values())[2:]
        == [str(z).lower() for z in expected]
        + [guard, str(d["freeze"]).lower(), "false"],
        r,
    )

    require(
        d["freeze"] == (guard != "Review"),
        r,
    )

require(len(keys) == 65, "coverage")

print(
    "65 snapshots | 36 blocks | "
    "29 require review | zero authorizations"
)

print("case event open reserved protected guard")

for r in rows:
    if (r["case"], r["event"]) in {
        ("acceptance", "8"),
        ("acceptance", "15"),
        ("acceptance", "16"),
        ("cancel_race", "5"),
        ("cancel_race", "11"),
        ("cancel_race", "18"),
    }:
        print(
            r["case"],
            r["event"],
            r["open"],
            r["reserved"],
            r["protected"],
            r["guard"],
        )

with tempfile.TemporaryDirectory() as tmp:
    copy = shutil.copytree(src, Path(tmp)/"test")

    def refuse(reason):
        p = run(copy)

        require(
            p.returncode == 2
            and not p.stdout
            and p.stderr.decode().strip().endswith(reason),
            (reason, p.stderr),
        )

    def change(name, old, new, why):
        path = copy/(name+".rec")
        raw = path.read_bytes()

        require(raw.count(old) == 1, old)

        path.write_bytes(raw.replace(old, new))

        refuse(why)

        path.write_bytes(raw)

    part = "acceptance/0007"
    change(part, b'"protected":0', b'"protected": 0', "canonical")
    change(part, b'"protected":0', b'"protected":1,"protected":0', "canonical")

    change(
        part,
        b'"protected":0',
        b'"protected":30',
        "inventory",
    )

    change(
        part,
        b'"reserved":30',
        b'"reserved":0',
        "inventory",
    )

    change(
        part,
        b'"execution_authorized":false',
        b'"execution_authorized":true',
        "binding",
    )

    change(
        part,
        b'synthetic-001',
        b'synthetic-002',
        "binding",
    )

    change(
        part,
        b'take 1 10',
        b'take 2 10',
        "event",
    )

    change(
        part,
        b'take 1 10',
        b'take 1 41',
        "report",
    )

    change(
        part,
        b'\n8 1704',
        b'\n7 1704',
        "sequence",
    )

    change(
        "acceptance/0013",
        b'"closed":false',
        b'"closed":true',
        "lifecycle",
    )

    change(
        "cancel_race/0013",
        b'"freeze":true',
        b'"freeze":false',
        "protection",
    )

    change(
        "acceptance/0014",
        b'"high_ticks":1160',
        b'"high_ticks":1161',
        "checkpoint",
    )

    change(
        part,
        b'log-v1',
        b'log-v2',
        "chain",
    )

    (copy/"acceptance/0014.rec").unlink()

    refuse("missing entry")

dest.mkdir()

(dest/"first.csv").write_bytes(a.stdout)
(dest/"second.csv").write_bytes(b.stdout)

print("PASS 14 negative checks. Both reports identical.")
