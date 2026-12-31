//! Offline 10C.2 evidence only.
//! Emit nothing until all six histories match.

mod book;

use book::Book;
pub use book::Guard;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use std::{fs, io::Read, path::Path};

const PLAN: &str = "b63707b9234030e70494a17e27f4187228a5f32c3fe5cc3005ca6def858e5819";

const SCHEMA: &str = "dirac-paper-exit-review-v1";

const CASES: [(&str, usize); 6] = [
    ("acceptance", 15),
    ("cancel_race", 15),
    ("stale_and_thesis", 13),
    ("deadline_priority", 4),
    ("high_then_low", 10),
    ("low_then_high", 8),
];

fn hash(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}

fn size(path: &Path, n: usize) -> Result<(), String> {
    if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("directory".into());
    }

    let mut count = 0;

    for (i, e) in fs::read_dir(path)
        .map_err(|_| "read directory")?
        .enumerate()
    {
        e.map_err(|_| "directory entry")?;

        count = i + 1;

        if count > n {
            return Err("extra entry".into());
        }
    }

    if count != n {
        return Err("missing entry".into());
    }

    Ok(())
}

fn record(path: &Path, i: usize, prev: &str, b: Book) -> Result<(Book, String), &'static str> {
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err("file");
    }

    let mut s = String::new();

    fs::File::open(path)
        .map_err(|_| "open")?
        .take(16385)
        .read_to_string(&mut s)
        .map_err(|_| "read")?;

    if s.len() > 16384 || !s.is_ascii() {
        return Err("length");
    }

    let mut lines = s.strip_suffix('\n').ok_or("newline")?.split('\n');

    let header = lines.next().ok_or("header")?;

    if header != format!("dirac-exit-log-v1 {i} {prev}") {
        return Err("chain");
    }

    let cmd = lines.next().ok_or("command")?;

    let next = if i == 0 {
        if cmd != "plan" {
            return Err("plan");
        }

        b
    } else {
        b.next(cmd)?
    };

    let raw = lines.next().ok_or("review")?;

    let v: Value = serde_json::from_str(raw).map_err(|_| "json")?;

    let encoded = serde_json::to_vec(&v).map_err(|_| "canonical")?;
    if lines.next().is_some() || encoded.as_slice() != raw.as_bytes() {
        return Err("canonical");
    }

    if v["schema"] != SCHEMA
        || v["execution_authorized"].as_bool() != Some(false)
        || v["plan_id"] != PLAN
        || hash(
            json!([SCHEMA, "plan", &v["binding"]])
                .to_string()
                .as_bytes(),
        ) != PLAN
    {
        return Err("binding");
    }

    next.compare(&v)?;

    Ok((next, hash(s.as_bytes())))
}

pub fn reconcile(root: &Path) -> Result<String, String> {
    size(root, 7)?;

    if !root
        .join("summary.txt")
        .symlink_metadata()
        .is_ok_and(|m| m.is_file())
    {
        return Err("summary".into());
    }

    let mut cuts = String::new();

    let mut csv = String::from(
        "case,index,event,open,reserved,protected,shortfall,pending_buy,max_open,gap_ms,breached,closed,guard,block_increase,execution_authorized\n",
    );

    for (case, n) in CASES {
        let dir = root.join(case);

        size(&dir, n)?;

        let mut b = Book::start();
        let mut prev = String::from("-");

        for i in 0..n {
            (b, prev) = record(&dir.join(format!("{i:04}.rec")), i, &prev, b)
                .map_err(|e| format!("{case}/{i}: {e}"))?;

            csv.push_str(&format!("{case},{i},{}\n", b.row()));
        }

        cuts.push_str(&format!("{case} {n} {prev}\n"));
    }

    if cuts != include_str!("../cuts.txt") {
        return Err("checkpoint".into());
    }

    Ok(csv)
}
