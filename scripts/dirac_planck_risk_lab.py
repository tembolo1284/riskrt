#!/usr/bin/env python3
"""Validate external Dirac DAY artifacts or run the synthetic paper lab."""

import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile

import planck_risk_lab as lab


ROOT = Path(__file__).resolve().parents[1]

EXAMPLES = (
    ROOT / "integrations/planck/target/debug/examples"
)

MAX_DOCUMENT_BYTES = 3 * 1024 * 1024

REPLAY_TWO = 1704067201001000000
REPLAY_SEVEN = 1704067208001000000


def new_json(path: Path, value: dict) -> None:
    with path.open("x", encoding="utf-8") as stream:
        json.dump(value, stream, indent=2)
        stream.write("\n")
        stream.flush()
        os.fsync(stream.fileno())


def read_json(path: Path) -> dict:
    value = json.loads(
        path.read_text(encoding="utf-8")
    )

    if not isinstance(value, dict):
        raise ValueError(
            f"expected JSON object: {path}"
        )

    return value


def copy_external(
    source: Path,
    destination: Path,
) -> None:
    source = (
        source.expanduser().resolve(strict=True)
    )

    if not source.is_file():
        raise ValueError(
            f"not a regular artifact: {source}"
        )

    with source.open("rb") as stream:
        data = stream.read(
            MAX_DOCUMENT_BYTES + 1
        )

    if not data or len(data) > MAX_DOCUMENT_BYTES:
        raise ValueError(
            f"invalid artifact size: {source}"
        )

    # Never reserialize, repair or substitute input bytes.
    with destination.open("xb") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())


def run_fixture(
    binary: Path,
    run: Path,
) -> None:
    with (run / "fixture.log").open("xb") as log:
        subprocess.run(
            [
                str(binary),
                "fixture",
                str(run),
            ],
            cwd=run,
            env=lab.CHILD_ENV,
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=subprocess.STDOUT,
            timeout=30,
            check=True,
        )


def intake(
    gate: Path,
    run: Path,
    replay_two: int,
    replay_seven: int,
) -> None:
    with (run / "intake.json").open("xb") as out, (
        run / "intake.stderr.log"
    ).open("xb") as err:
        subprocess.run(
            [
                str(gate),
                str(run / "day-sequence-2.json"),
                str(run / "day-sequence-7.json"),
                str(replay_two),
                str(replay_seven),
            ],
            cwd=run,
            env=lab.CHILD_ENV,
            stdin=subprocess.DEVNULL,
            stdout=out,
            stderr=err,
            timeout=30,
            check=True,
        )

    receipt = read_json(
        run / "intake.json"
    )

    if (
        receipt.get("mode")
        != "dirac-native-day-intake"
        or receipt.get("status") != "passed"
        or any(
            receipt.get(key) is not False
            for key in (
                "approval_issued",
                "reservation_created",
                "submission_transmitted",
                "live_trading",
            )
        )
    ):
        raise RuntimeError(
            "invalid intake receipt"
        )


def venue_command(
    planckd: Path,
    run: Path,
    feed_port: int,
) -> list[str]:
    command = lab.venue_command(
        planckd,
        run,
        feed_port,
    )

    command[
        command.index("--band-low") + 1
    ] = "8999000"

    return command


def combined_report(run: Path) -> dict:
    state = run / "riskrt-state"

    executed = read_json(
        state / "executed.json"
    )

    recovered = read_json(
        state / "recovered.json"
    )

    seven = read_json(
        state / "sequence-7-decision.json"
    )

    accepted = read_json(
        run / "intake.json"
    )["proposals"]

    if executed != recovered:
        raise RuntimeError(
            "independent recovery receipt mismatch"
        )

    required_execution = {
        "mode": "dirac-riskrt-planck-paper",

        "source_sequence": 2,

        "day_proposal_id":
            accepted[0]["proposal_id"],

        "origin_proposal_id":
            accepted[0]["origin_id"],

        "filled_lots": 4000,
        "canceled_lots": 6000,
        "cash_conservation": True,
        "inventory_conservation": True,
        "active_reservations": 0,
    }

    required_seven = {
        "source_sequence": 7,

        "proposal_id":
            accepted[1]["proposal_id"],

        "origin_proposal_id":
            accepted[1]["origin_id"],

        "risk_decision": "rejected",
        "reason": "InsufficientUsd",
        "send_claim_created": False,
        "submission_transmitted": False,
        "risk_state_unchanged": True,
    }

    for document, expected in (
        (executed, required_execution),
        (seven, required_seven),
    ):
        for key, value in expected.items():
            if (
                type(document.get(key))
                is not type(value)
                or document[key] != value
            ):
                raise RuntimeError(
                    f"receipt mismatch: {key}"
                )

    return {
        "mode": "dirac-riskrt-planck-paper",
        "status": "passed",

        "intake": read_json(
            run / "intake.json"
        ),

        "execution": executed,
        "recovery_receipt_match": True,
        "sequence_7": seven,
        "live_trading": False,
    }


def paper_lab(
    planckd: Path,
    binary: Path,
    run: Path,
    result: dict,
) -> None:
    credentials = lab.tokens()
    clients = run / "clients.txt"

    try:
        with clients.open(
            "x",
            encoding="ascii",
        ) as stream:
            os.fchmod(
                stream.fileno(),
                0o600,
            )

            stream.write(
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
                    env=lab.CHILD_ENV,
                    stdin=subprocess.DEVNULL,
                    stdout=log,
                    stderr=subprocess.STDOUT,
                    start_new_session=True,
                )

                try:
                    endpoint = lab.wait_ready(
                        process,
                        run / "venue.log",
                    )

                    result["endpoint"] = endpoint

                    for stage in (
                        "execute",
                        "recover",
                    ):
                        code = lab.run_stage(
                            binary,
                            stage,
                            endpoint,
                            run,
                            credentials,
                        )

                        result[
                            f"{stage}_exit"
                        ] = code

                        if code != 0:
                            raise RuntimeError(
                                f"{stage} failed; "
                                "no automatic retry"
                            )

                    new_json(
                        run / "report.json",
                        combined_report(run),
                    )

                    result["receipt_match"] = True

                    result[
                        "sequence_7_rejected"
                    ] = True

                finally:
                    result[
                        "venue_clean_shutdown"
                    ] = lab.stop_venue(process)

                    result["venue_exit"] = (
                        process.returncode
                    )

        if not result["venue_clean_shutdown"]:
            raise RuntimeError(
                "venue shutdown failed"
            )

    finally:
        clients.unlink(missing_ok=True)


def main() -> int:
    parser = argparse.ArgumentParser(
        description=__doc__,
    )

    parser.add_argument(
        "--planckd",
        type=Path,
    )

    parser.add_argument(
        "--binary",
        type=Path,
        default=EXAMPLES / "dirac_risk_lab",
    )

    parser.add_argument(
        "--gate-binary",
        type=Path,
        default=EXAMPLES / "dirac_gate1",
    )

    parser.add_argument(
        "--artifacts",
        type=Path,
        default=(
            ROOT / "artifacts/dirac-planck-risk"
        ),
    )

    parser.add_argument(
        "--sequence-2",
        type=Path,
    )

    parser.add_argument(
        "--sequence-7",
        type=Path,
    )

    parser.add_argument(
        "--replay-2-ns",
        type=int,
        default=REPLAY_TWO,
    )

    parser.add_argument(
        "--replay-7-ns",
        type=int,
        default=REPLAY_SEVEN,
    )

    parser.add_argument(
        "--intake-only",
        action="store_true",
    )

    parser.add_argument(
        "--fixture",
        action="store_true",
    )

    args = parser.parse_args()

    external = (
        args.sequence_2 is not None
        or args.sequence_7 is not None
    )

    if external and (
        args.sequence_2 is None
        or args.sequence_7 is None
    ):
        parser.error(
            "external mode requires both "
            "--sequence-2 and --sequence-7"
        )

    if external and args.fixture:
        parser.error(
            "external and fixture modes are "
            "mutually exclusive"
        )

    if args.intake_only and not external:
        parser.error(
            "--intake-only requires "
            "two external files"
        )

    if (
        args.intake_only
        and args.planckd is not None
    ):
        parser.error(
            "--intake-only must not receive "
            "a venue executable"
        )

    if (
        not args.intake_only
        and args.planckd is None
    ):
        parser.error(
            "the full paper lab requires --planckd"
        )

    if not args.intake_only and (
        args.replay_2_ns != REPLAY_TWO
        or args.replay_7_ns != REPLAY_SEVEN
    ):
        parser.error(
            "the paper lab uses the two fixed "
            "case replay clocks"
        )

    args.artifacts.mkdir(
        parents=True,
        exist_ok=True,
    )

    run = Path(
        tempfile.mkdtemp(
            prefix="run-",
            dir=args.artifacts.resolve(),
        )
    )

    result = {
        "mode": (
            "dirac-native-day-intake"
            if args.intake_only
            else "dirac-riskrt-planck-paper"
        ),

        "source": (
            "external"
            if external
            else "native-synthetic-fixture"
        ),

        "status": "failed",
        "intake_passed": False,
        "live_trading": False,

        "endpoint": None,
        "execute_exit": None,
        "recover_exit": None,

        "receipt_match": False,
        "sequence_7_rejected": False,

        "venue_clean_shutdown": False,
        "venue_exit": None,
    }

    try:
        gate = lab.executable(
            args.gate_binary
        )

        if external:
            copy_external(
                args.sequence_2,
                run / "day-sequence-2.json",
            )

            copy_external(
                args.sequence_7,
                run / "day-sequence-7.json",
            )

        else:
            run_fixture(
                lab.executable(args.binary),
                run,
            )

        intake(
            gate,
            run,
            args.replay_2_ns,
            args.replay_7_ns,
        )

        result["intake_passed"] = True

        # No credentials, venue process, journal
        # or risk state before this point.

        if not args.intake_only:
            paper_lab(
                lab.executable(args.planckd),
                lab.executable(args.binary),
                run,
                result,
            )

        result["status"] = "passed"

    except (
        OSError,
        ValueError,
        RuntimeError,
        KeyError,
        subprocess.SubprocessError,
    ) as error:
        result["error"] = str(error)

    except KeyboardInterrupt:
        result["error"] = "interrupted"

    finally:
        new_json(
            run / "result.json",
            result,
        )

    print(f"Run directory: {run}")

    print(
        f"Result: {result['status'].upper()}"
    )

    return (
        0
        if result["status"] == "passed"
        else 1
    )


if __name__ == "__main__":
    raise SystemExit(main())
