//! Offline, read-only Gate 1 acceptance
//! of the two canonical Dirac exports.

use std::error::Error;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use riskrt_planck::dirac::{
    DAY_SCHEMA,
    MAX_DOCUMENT_BYTES,
    read_day_proposal,
    replay_deadline,
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const RUN_ID: &str =
    "paper-run-001";

const ACCOUNT_ID: &str =
    "paper-account-001";

const MODEL_WALL_SECONDS: u64 = 1_000;

struct Case {
    sequence: u64,
    proposal_id: &'static str,
    origin_id: &'static str,
    sha256: &'static str,
}

const CASES: [Case; 2] = [
    Case {
        sequence: 2,

        proposal_id:
            "7879b57e2b2a8465ee6f405f01ef6bb96eeb917932f358025b27b2f014933310",

        origin_id:
            "c13970d8fcc17ccd9d5400f86ee2d54a871ce83d19cf7a237285d836e95ac4ee",

        sha256:
            "0f527afc02ad47bd39a934baa8b1e13166064c0f6815c27462904168e107c131",
    },

    Case {
        sequence: 7,

        proposal_id:
            "0f31350bbd4125fcfd67a94113ea8a2cb91c93d0e5c79cd8795f34a64e725b03",

        origin_id:
            "bccd1d1b0d68b4d54648ba307ab96842fb97165830c43a019cda782122d59839",

        sha256:
            "cdb0305b54b7d3d60f4f8655c6793015cffdcc7c562a2183f75d15f3f9473574",
    },
];

fn invalid(message: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        message,
    )
}

fn inspect(
    path: &Path,
    now: u64,
    case: &Case,
) -> Result<Value, Box<dyn Error>> {
    if !fs::metadata(path)?.is_file() {
        return Err(
            invalid(
                "not a regular artifact file",
            )
            .into(),
        );
    }

    let mut text = String::new();

    File::open(path)?
        .take((MAX_DOCUMENT_BYTES + 1) as u64)
        .read_to_string(&mut text)?;

    let p = read_day_proposal(
        &text,
        RUN_ID,
        ACCOUNT_ID,
    )?;

    p.validate_replay(now)?;

    let deadline = replay_deadline(
        &p,
        now,
        MODEL_WALL_SECONDS,
    )?;

    let digest = format!(
        "{:x}",
        Sha256::digest(text.as_bytes()),
    );

    if p.sequence() != case.sequence
        || p.proposal_id() != case.proposal_id
        || p.origin_id() != case.origin_id
        || p.lots() != 10_000
        || p.limit_ticks() != 9_000_000
        || p.spec_version() != 1
        || digest != case.sha256
    {
        return Err(
            invalid(
                "artifact does not match the pinned Dirac export",
            )
            .into(),
        );
    }

    Ok(json!({
        "sequence": p.sequence(),

        "proposal_id": p.proposal_id(),

        "origin_id": p.origin_id(),

        "sha256": digest,

        "lots": p.lots(),

        "limit_ticks": p.limit_ticks(),

        "instrument": p.instrument_id(),

        "spec_version": p.spec_version(),

        "replay_now_ns": now,

        "valid_until_ns": p.valid_until_ns(),

        "modeled_wall_ttl_seconds":
            deadline - MODEL_WALL_SECONDS,
    }))
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> =
        std::env::args().skip(1).collect();

    let [
        first,
        second,
        replay_two,
        replay_seven,
    ] = args.as_slice()
    else {
        return Err(
            invalid(
                "usage: dirac_gate1 SEQUENCE2 SEQUENCE7 REPLAY2_NS REPLAY7_NS",
            )
            .into(),
        );
    };

    let one = inspect(
        Path::new(first),
        replay_two.parse()?,
        &CASES[0],
    )?;

    let two = inspect(
        Path::new(second),
        replay_seven.parse()?,
        &CASES[1],
    )?;

    let report = json!({
        "mode": "dirac-native-day-intake",
        "status": "passed",
        "schema": DAY_SCHEMA,

        "run_id": RUN_ID,
        "account_id": ACCOUNT_ID,

        "instruction": "limit-day",
        "post_only": false,

        "proposals": [one, two],

        "approval_issued": false,
        "reservation_created": false,
        "submission_transmitted": false,
        "live_trading": false,
    });

    println!(
        "{}",
        serde_json::to_string_pretty(&report)?,
    );

    Ok(())
}
