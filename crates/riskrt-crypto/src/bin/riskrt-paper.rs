//! Local command-line interface for riskrt paper trading.
//!
//! Usage:
//!
//! `riskrt-paper <journal-path> <request-path>`
//!
//! Exactly one JSON response is written to stdout.
//!
//! No network or exchange requests are performed.

use std::fs::File;

use std::io::{self, Read, Write};

use std::path::PathBuf;

use std::process::ExitCode;

use riskrt_crypto::ledger::durable::paper::bridge::{
    BridgeError, BridgeReply, MAX_PAPER_REQUEST_BYTES, decode_request, execute, render_error,
    render_reply,
};

fn run() -> Result<BridgeReply, BridgeError> {
    let mut arguments = std::env::args_os().skip(1);

    let journal = arguments
        .next()
        .map(PathBuf::from)
        .ok_or(BridgeError::Protocol(
            "usage: riskrt-paper \
             <journal-path> <request-path>",
        ))?;

    let request = arguments
        .next()
        .map(PathBuf::from)
        .ok_or(BridgeError::Protocol("missing request path"))?;

    if arguments.next().is_some() {
        return Err(BridgeError::Protocol("unexpected command-line arguments"));
    }

    let file = File::open(&request)?;

    let mut bytes = Vec::new();

    file.take(MAX_PAPER_REQUEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;

    if bytes.len() > MAX_PAPER_REQUEST_BYTES {
        return Err(BridgeError::Protocol("request file exceeds maximum size"));
    }

    let command = decode_request(&bytes)?;

    execute(journal, command)
}

fn main() -> ExitCode {
    let (response, success) = match run() {
        Ok(reply) => (render_reply(&reply), true),

        Err(error) => (render_error(&error), false),
    };

    let mut stdout = io::stdout().lock();

    if writeln!(stdout, "{response}").is_err() || stdout.flush().is_err() {
        // A lost response does not undo an already
        // committed durable transaction.
        return ExitCode::FAILURE;
    }

    if success {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
