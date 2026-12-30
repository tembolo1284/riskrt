//! Publish riskrt's exposure summary into a desk snapshot
//! directory.
//!
//! ~~~text
//! desk_exposure publish SNAPSHOT_DIR POLICY_FILE [--portfolio] [--watch SECONDS]
//! desk_exposure verify EXPOSURE_FILE [--counts-only]
//! ~~~
//!
//! With `--portfolio` the file also states what the holdings
//! and the cash are worth. A reader that predates that section
//! refuses a file that carries it, so it is off unless asked for.
//!
//! `publish` reads the two files Pauli publishes for the desk,
//!
//! ~~~text
//! SNAPSHOT_DIR/pauli/coinbase-accounts.json
//! SNAPSHOT_DIR/pauli/coinbase-marks.json
//! ~~~
//!
//! and writes
//!
//! ~~~text
//! SNAPSHOT_DIR/riskrt/crypto-exposure.json
//! ~~~
//!
//! It loads no credentials and opens no network connection.
//! It writes only that one file, staged beside it and renamed
//! into place. When the evidence cannot be used, nothing is
//! written and the previous file is left to age.
//!
//! The lines it prints carry no amount. `verify` without
//! `--counts-only` prints every number in a file.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use riskrt_pauli::desk::{Exposure, assess, assess_valued};

const MARKER_FILE: &str = "DESK_SNAPSHOT";
const MARKER_PREFIX: &str = "ferrumdesk-snapshot-v1";

const BALANCES: &str = "pauli/coinbase-accounts.json";
const MARKS: &str = "pauli/coinbase-marks.json";

const OUTPUT_DIRECTORY: &str = "riskrt";
const OUTPUT_FILE: &str = "crypto-exposure.json";

const MAX_BYTES: u64 = 1024 * 1024;

const MIN_WATCH_SECONDS: u64 = 5;
const MAX_WATCH_SECONDS: u64 = 3_600;

const PORTFOLIO: &str = "--portfolio";

const USAGE: &str = "usage:
  desk_exposure publish SNAPSHOT_DIR POLICY_FILE [--portfolio] [--watch SECONDS]
  desk_exposure verify EXPOSURE_FILE [--counts-only]";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    let mut arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();

    // The one optional word of `publish`, directly after the policy file.
    let valued = arguments.first() == Some(&"publish") && arguments.get(3) == Some(&PORTFOLIO);

    if valued {
        arguments.remove(3);
    }

    let result = match arguments.as_slice() {
        ["publish", directory, policy] => {
            publish(Path::new(directory), Path::new(policy), valued, None)
        }

        ["publish", directory, policy, "--watch", seconds] => match seconds.parse::<u64>() {
            Ok(seconds) if (MIN_WATCH_SECONDS..=MAX_WATCH_SECONDS).contains(&seconds) => publish(
                Path::new(directory),
                Path::new(policy),
                valued,
                Some(seconds),
            ),

            _ => Err(format!(
                "--watch takes {MIN_WATCH_SECONDS} to {MAX_WATCH_SECONDS} seconds"
            )),
        },

        ["verify", file] => verify(Path::new(file), false),

        ["verify", file, "--counts-only"] => verify(Path::new(file), true),

        _ => Err(USAGE.to_owned()),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,

        Err(reason) => {
            eprintln!("desk_exposure: {reason}");

            ExitCode::FAILURE
        }
    }
}

fn publish(
    directory: &Path,
    policy: &Path,
    valued: bool,
    watch: Option<u64>,
) -> Result<(), String> {
    policy_is_outside(directory, policy)?;

    let Some(seconds) = watch else {
        let (path, exposure) = cycle(directory, policy, valued)?;

        println!("{} {}: {}", now_ms(), path.display(), exposure.counts());

        return Ok(());
    };

    loop {
        match cycle(directory, policy, valued) {
            Ok((path, exposure)) => {
                println!("{} {}: {}", now_ms(), path.display(), exposure.counts());
            }

            Err(reason) => println!("{} refused: {reason}. Nothing was written.", now_ms()),
        }

        let _ = io::stdout().flush();

        thread::sleep(Duration::from_secs(seconds));
    }
}

/// Read the evidence, assess it and publish one file.
fn cycle(directory: &Path, policy: &Path, valued: bool) -> Result<(PathBuf, Exposure), String> {
    let marker = marker(directory)?;

    let balances = read(&directory.join(BALANCES))?;

    let marks = read(&directory.join(MARKS))?;

    let policy = read(policy)?;

    let assessed = if valued {
        assess_valued(&balances, &marks, &policy, now_ms())
    } else {
        assess(&balances, &marks, &policy, now_ms())
    };

    let exposure = assessed.map_err(|error| error.to_string())?;

    let expected = match marker {
        Marker::Live => "live",
        Marker::Paper => "fixture",
    };

    if exposure.environment != expected {
        return Err(format!(
            "the evidence is {}, but the snapshot directory is marked {}",
            exposure.environment,
            marker.word()
        ));
    }

    let text = exposure.to_json().map_err(|error| error.to_string())?;

    // Never publish a file this program would not accept itself.
    Exposure::open(text.as_bytes()).map_err(|error| error.to_string())?;

    let path = directory.join(OUTPUT_DIRECTORY).join(OUTPUT_FILE);

    write_atomic(&path, text.as_bytes())
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;

    Ok((path, exposure))
}

fn verify(file: &Path, counts_only: bool) -> Result<(), String> {
    let exposure = Exposure::open(&read(file)?).map_err(|error| error.to_string())?;

    if !counts_only {
        print!("{}", exposure.report());
    }

    println!("{}: verified, {}", file.display(), exposure.counts());

    Ok(())
}

#[derive(Clone, Copy)]
enum Marker {
    Live,
    Paper,
}

impl Marker {
    const fn word(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Paper => "paper",
        }
    }
}

/// The desk reads a directory only when it carries this marker,
/// so this program writes into no other directory.
fn marker(directory: &Path) -> Result<Marker, String> {
    let path = directory.join(MARKER_FILE);

    let text =
        String::from_utf8(read(&path)?).map_err(|_| format!("{} is not text", path.display()))?;

    let mut words = text.split_whitespace();

    match (words.next(), words.next(), words.next()) {
        (Some(MARKER_PREFIX), Some("live"), None) => Ok(Marker::Live),

        (Some(MARKER_PREFIX), Some("paper"), None) => Ok(Marker::Paper),

        _ => Err(format!(
            "{} must be one line: {MARKER_PREFIX} paper|live",
            path.display()
        )),
    }
}

/// A limits file inside the snapshot directory would be read
/// by the desk as a damaged source.
fn policy_is_outside(directory: &Path, policy: &Path) -> Result<(), String> {
    let resolve = |path: &Path| {
        fs::canonicalize(path).map_err(|error| format!("cannot open {}: {error}", path.display()))
    };

    if resolve(policy)?.starts_with(resolve(directory)?) {
        return Err(format!(
            "keep the policy file outside the snapshot directory {}",
            directory.display()
        ));
    }

    Ok(())
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();

    File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;

    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("{} is larger than 1 MiB", path.display()));
    }

    Ok(bytes)
}

/// Write beside the destination, sync, then rename over it,
/// so a reader never sees a partial file. The staged name
/// starts with a dot, which the desk skips.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("no parent directory"))?;

    fs::create_dir_all(parent)?;

    let staged = parent.join(format!(".{OUTPUT_FILE}.{}.tmp", std::process::id()));

    let result = File::create(&staged)
        .and_then(|mut file| {
            file.write_all(bytes)?;

            file.sync_all()
        })
        .and_then(|()| fs::rename(&staged, path));

    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }

    result
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}
