#!/usr/bin/env python3
"""Run the shared Dirac/riskrt/Pauli/Planck paper fixture."""

import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile

import planck_risk_lab as lab


ROOT = Path(__file__).resolve().parents[1]


def run_fixture(
    binary: Path,
    run: Path,
) -> None:
    with (run / "fixture.log").open("xb") as log:
        completed = subprocess.run(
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
            check=False,
        )

    if completed.returncode != 0:
        raise RuntimeError(
            "Dirac fixture production failed"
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

    index = command.index("--band-low")

    # BTC price represented using cent ticks.
    command[index + 1] = "8999000"

    return command


def read_json(path: Path) -> dict:
    return json.loads(
        path.read_text(
            encoding="utf-8",
        )
    )


def combined_report(
    run: Path,
) -> dict:
    state = run / "riskrt-state"

    executed = read_json(
        state / "executed.json"
    )

    recovered = read_json(
        state / "recovered.json"
    )

    sequence_seven = read_json(
        state / "sequence-7-decision.json"
    )

    if executed != recovered:
        raise RuntimeError(
            "independent recovery receipt mismatch"
        )

    if executed.get("mode") != (
        "dirac-riskrt-planck-paper"
    ):
        raise RuntimeError(
            "unexpected integration mode"
        )

    if executed.get("source_sequence") != 2:
        raise RuntimeError(
            "unexpected executed proposal sequence"
        )

    if executed.get("filled_lots") != 4000:
        raise RuntimeError(
            "unexpected matched quantity"
        )

    if executed.get("canceled_lots") != 6000:
        raise RuntimeError(
            "unexpected canceled quantity"
        )

    if executed.get("cash_conservation") is not True:
        raise RuntimeError(
            "cash conservation failed"
        )

    if executed.get("inventory_conservation") is not True:
        raise RuntimeError(
            "inventory conservation failed"
        )

    if executed.get("active_reservations") != 0:
        raise RuntimeError(
            "unreleased terminal reservations"
        )

    if sequence_seven.get("source_sequence") != 7:
        raise RuntimeError(
            "unexpected fresh proposal sequence"
        )

    if sequence_seven.get("risk_decision") != "rejected":
        raise RuntimeError(
            "sequence seven was not rejected"
        )

    if sequence_seven.get("reason") != "InsufficientUsd":
        raise RuntimeError(
            "unexpected risk rejection reason"
        )

    if sequence_seven.get("send_claim_created") is not False:
        raise RuntimeError(
            "rejected proposal created a send claim"
        )

    if sequence_seven.get("submission_transmitted") is not False:
        raise RuntimeError(
            "rejected proposal was transmitted"
        )

    if sequence_seven.get("risk_state_unchanged") is not True:
        raise RuntimeError(
            "rejected proposal changed risk state"
        )

    if sequence_seven.get("proposal_id") == (
        executed.get("day_proposal_id")
    ):
        raise RuntimeError(
            "proposal identity was reused"
        )

    return {
        "mode": "dirac-riskrt-planck-paper",
        "status": "passed",
        "execution": executed,
        "recovery_receipt_match": True,
        "sequence_7": sequence_seven,
        "live_trading": False,
    }


def run_integration(
    planckd: Path,
    binary: Path,
    artifacts: Path,
) -> tuple[Path, bool]:
    planckd = lab.executable(planckd)

    binary = lab.executable(binary)

    artifacts.mkdir(
        parents=True,
        exist_ok=True,
    )

    run = Path(
        tempfile.mkdtemp(
            prefix="run-",
            dir=artifacts.resolve(),
        )
    )

    credentials = lab.tokens()

    clients = run / "clients.txt"

    result = {
        "mode": "dirac-riskrt-planck-paper",
        "status": "failed",
        "endpoint": None,
        "execute_exit": None,
        "recover_exit": None,
        "receipt_match": False,
        "sequence_7_rejected": False,
        "venue_clean_shutdown": False,
        "venue_exit": None,
        "live_trading": False,
    }

    try:
        run_fixture(
            binary,
            run,
        )

        with clients.open(
            "x",
            encoding="ascii",
        ) as file:
            os.fchmod(
                file.fileno(),
                0o600,
            )

            file.write(
                f"7 {credentials[0]}\n"
                f"8 {credentials[1]}\n"
            )

        (run / "venue-journal").mkdir()

        with socket.socket(
            socket.AF_INET,
            socket.SOCK_DGRAM,
        ) as sink:
            sink.bind(
                ("127.0.0.1", 0)
            )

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

                    result["execute_exit"] = (
                        lab.run_stage(
                            binary,
                            "execute",
                            endpoint,
                            run,
                            credentials,
                        )
                    )

                    if result["execute_exit"] != 0:
                        raise RuntimeError(
                            "execution failed; "
                            "no automatic retry"
                        )

                    result["recover_exit"] = (
                        lab.run_stage(
                            binary,
                            "recover",
                            endpoint,
                            run,
                            credentials,
                        )
                    )

                    if result["recover_exit"] != 0:
                        raise RuntimeError(
                            "independent recovery failed"
                        )

                    report = combined_report(
                        run,
                    )

                    with (run / "report.json").open(
                        "x",
                        encoding="utf-8",
                    ) as file:
                        json.dump(
                            report,
                            file,
                            indent=2,
                        )

                        file.write("\n")

                        file.flush()

                        os.fsync(
                            file.fileno()
                        )

                    result["receipt_match"] = True

                    result["sequence_7_rejected"] = True

                finally:
                    result["venue_clean_shutdown"] = (
                        lab.stop_venue(process)
                    )

                    result["venue_exit"] = (
                        process.returncode
                    )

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
        clients.unlink(
            missing_ok=True,
        )

        if (
            result["execute_exit"] == 0
            and result["recover_exit"] == 0
            and result["receipt_match"]
            and result["sequence_7_rejected"]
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
            / "dirac_risk_lab"
        ),
    )

    parser.add_argument(
        "--artifacts",
        type=Path,
        default=(
            ROOT / "artifacts/dirac-planck-risk"
        ),
    )

    args = parser.parse_args()

    try:
        run, passed = run_integration(
            args.planckd,
            args.binary,
            args.artifacts,
        )

    except (OSError, ValueError) as error:
        parser.exit(
            1,
            f"Dirac integration: {error}\n",
        )

    print(f"Run directory: {run}")

    print(
        f"Result: {'PASS' if passed else 'FAIL'}"
    )

    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
