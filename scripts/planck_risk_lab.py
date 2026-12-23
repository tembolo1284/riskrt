#!/usr/bin/env python3
"""Run actual Planck matching with riskrt paper approvals."""

import argparse
import json
import os
from pathlib import Path
import re
import secrets
import socket
import subprocess
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]

BANNER = re.compile(
    r"order entry on 127\.0\.0\.1:([0-9]{1,5})"
)

CHILD_ENV = {
    "PATH": os.defpath,
    "LANG": "C",
    "LC_ALL": "C",
}

STAGE_TIMEOUT = 60


def executable(path: Path) -> Path:
    path = path.expanduser().resolve(strict=True)

    if not path.is_file():
        raise ValueError(
            f"not a regular executable: {path}"
        )

    if not os.access(path, os.X_OK):
        raise ValueError(
            f"file is not executable: {path}"
        )

    return path


def tokens() -> tuple[int, int]:
    first = secrets.randbelow((1 << 64) - 1) + 1

    second = first

    while second == first:
        second = secrets.randbelow((1 << 64) - 1) + 1

    return first, second


def venue_command(
    planckd: Path,
    run: Path,
    feed_port: int,
) -> list[str]:
    return [
        str(planckd),

        "--listen", "127.0.0.1:0",

        "--feed", f"127.0.0.1:{feed_port}",

        "--retransmit", "127.0.0.1:0",

        "--shards", "1",

        "--symbols", "1",

        # USD 49,990 lower price boundary.
        # Price scale is two decimal places.
        "--band-low", "4999000",

        "--band-ticks", "4096",

        "--orders", "1024",

        "--clients", str(run / "clients.txt"),

        "--journal", str(run / "venue-journal"),

        "--durable",

        "--on-journal-failure", "stop",

        "--retain-reports", "1024",

        "--retain-sessions", "8",

        "--heartbeat", "0",

        "--idle-timeout", "0",

        "--huge", "off",

        "--idle", "sleep",
    ]


def ready_endpoint(text: str) -> str | None:
    lines = text.splitlines()

    if "ready" not in lines:
        return None

    entries = [
        line
        for line in lines
        if line.startswith("order entry on ")
    ]

    if len(entries) != 1:
        raise ValueError(
            "missing or repeated order-entry banner"
        )

    match = BANNER.fullmatch(entries[0])

    if match is None:
        raise ValueError(
            "expected loopback venue endpoint"
        )

    port = int(match[1])

    if not 1 <= port <= 65535:
        raise ValueError(
            "invalid advertised venue port"
        )

    return f"127.0.0.1:{port}"


def wait_ready(
    process: subprocess.Popen,
    log: Path,
) -> str:
    deadline = time.monotonic() + 20.0

    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(
                "Planck exited before readiness"
            )

        endpoint = ready_endpoint(
            log.read_text(
                encoding="utf-8",
                errors="replace",
            )
        )

        if endpoint is not None:
            return endpoint

        time.sleep(0.05)

    raise TimeoutError(
        "Planck readiness timeout"
    )


def stop_venue(
    process: subprocess.Popen,
) -> bool:
    if process.poll() is not None:
        return False

    process.terminate()

    try:
        return process.wait(timeout=10) == 0

    except subprocess.TimeoutExpired:
        process.kill()

        process.wait(timeout=5)

        return False


def run_stage(
    binary: Path,
    mode: str,
    endpoint: str,
    run: Path,
    credentials: tuple[int, int],
) -> int:
    if mode not in ("execute", "recover"):
        raise ValueError(
            "unexpected experiment stage"
        )

    with (run / f"{mode}.log").open("xb") as log:
        completed = subprocess.run(
            [
                str(binary),
                mode,
                endpoint,
                str(run / "riskrt-state"),
            ],
            input=(
                f"{credentials[0]}\n"
                f"{credentials[1]}\n"
            ).encode("ascii"),
            stdout=log,
            stderr=subprocess.STDOUT,
            cwd=run,
            env=CHILD_ENV,
            timeout=STAGE_TIMEOUT,
            check=False,
            start_new_session=True,
        )

    return completed.returncode


def verify_receipts(state: Path) -> bool:
    first = state / "executed.receipt"

    second = state / "recovered.receipt"

    if not first.is_file() or not second.is_file():
        return False

    first_bytes = first.read_bytes()

    if not first_bytes or first_bytes != second.read_bytes():
        return False

    expected = {
        b"mode=actual-planck-paper-risk",
        b"cash_conservation=true",
        b"inventory_conservation=true",
        b"active_reservations=0",
        b"live_trading=false",
    }

    return expected.issubset(
        set(first_bytes.splitlines())
    )


def run_lab(
    planckd: Path,
    binary: Path,
    artifact_root: Path,
) -> tuple[Path, bool]:
    planckd = executable(planckd)

    binary = executable(binary)

    artifact_root.mkdir(
        parents=True,
        exist_ok=True,
    )

    run = Path(
        tempfile.mkdtemp(
            prefix="run-",
            dir=artifact_root.resolve(),
        )
    )

    credentials = tokens()

    clients = run / "clients.txt"

    result = {
        "mode": "actual-planck-paper-risk",
        "status": "failed",
        "endpoint": None,
        "execute_exit": None,
        "recover_exit": None,
        "receipt_match": False,
        "venue_exit": None,
        "venue_clean_shutdown": False,
        "live_trading": False,
    }

    try:
        with clients.open(
            "x",
            encoding="ascii",
        ) as file:
            os.fchmod(file.fileno(), 0o600)

            file.write(
                f"7 {credentials[0]}\n"
                f"8 {credentials[1]}\n"
            )

        (run / "venue-journal").mkdir()

        with socket.socket(
            socket.AF_INET,
            socket.SOCK_DGRAM,
        ) as sink:
            sink.bind(("127.0.0.1", 0))

            with (run / "venue.log").open("xb") as log:
                process = subprocess.Popen(
                    venue_command(
                        planckd,
                        run,
                        sink.getsockname()[1],
                    ),
                    cwd=run,
                    env=CHILD_ENV,
                    stdin=subprocess.DEVNULL,
                    stdout=log,
                    stderr=subprocess.STDOUT,
                    start_new_session=True,
                )

                try:
                    endpoint = wait_ready(
                        process,
                        run / "venue.log",
                    )

                    result["endpoint"] = endpoint

                    result["execute_exit"] = run_stage(
                        binary,
                        "execute",
                        endpoint,
                        run,
                        credentials,
                    )

                    if result["execute_exit"] != 0:
                        raise RuntimeError(
                            "execution failed; "
                            "no automatic order retry"
                        )

                    if process.poll() is not None:
                        raise RuntimeError(
                            "Planck exited before recovery"
                        )

                    result["recover_exit"] = run_stage(
                        binary,
                        "recover",
                        endpoint,
                        run,
                        credentials,
                    )

                    if result["recover_exit"] != 0:
                        raise RuntimeError(
                            "independent recovery failed"
                        )

                    result["receipt_match"] = (
                        verify_receipts(
                            run / "riskrt-state"
                        )
                    )

                    if not result["receipt_match"]:
                        raise RuntimeError(
                            "execution and recovery "
                            "receipts differ"
                        )

                finally:
                    result["venue_clean_shutdown"] = (
                        stop_venue(process)
                    )

                    result["venue_exit"] = (
                        process.returncode
                    )

    except (
        OSError,
        ValueError,
        RuntimeError,
        subprocess.SubprocessError,
    ) as error:
        result["error"] = str(error)

    except KeyboardInterrupt:
        result["error"] = "interrupted"

    finally:
        # Remove disposable local login credentials.
        # Preserve all execution and risk journals.
        clients.unlink(missing_ok=True)

        if (
            result["execute_exit"] == 0
            and result["recover_exit"] == 0
            and result["receipt_match"]
            and result["venue_clean_shutdown"]
            and "error" not in result
        ):
            result["status"] = "passed"

        (run / "result.json").write_text(
            json.dumps(
                result,
                indent=2,
            ) + "\n",
            encoding="utf-8",
        )

    return run, result["status"] == "passed"


def main() -> int:
    parser = argparse.ArgumentParser(
        description=__doc__,
    )

    parser.add_argument(
        "--planckd",
        type=Path,
        required=True,
    )

    parser.add_argument(
        "--binary",
        type=Path,
        default=(
            ROOT
            / "integrations/planck/target/debug/examples"
            / "planck_risk_lab"
        ),
    )

    parser.add_argument(
        "--artifacts",
        type=Path,
        default=(
            ROOT / "artifacts/planck-risk-lab"
        ),
    )

    args = parser.parse_args()

    try:
        run, passed = run_lab(
            args.planckd,
            args.binary,
            args.artifacts,
        )

    except (OSError, ValueError) as error:
        parser.exit(
            1,
            f"Planck risk laboratory: {error}\n",
        )

    print(f"Run directory: {run}")

    print(
        f"Result: {'PASS' if passed else 'FAIL'}"
    )

    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
