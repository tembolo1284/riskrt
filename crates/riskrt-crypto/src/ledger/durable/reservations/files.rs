use super::super::journal::FrameJournal;
use super::{Error, Result, codec};
use crate::collateral::Record;
use std::fs::{self, DirBuilder, File};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

const COMMANDS: &str = "commands.bin";
const RECEIPTS: &str = "receipts.bin";

fn directory(p: &Path) -> Result<()> {
    let m = fs::symlink_metadata(p)?;
    if !m.is_dir() || m.mode() & 0o077 != 0 {
        return Err(Error::UnsafePath);
    }
    Ok(())
}

fn stamp(p: &Path) -> Result<(i64, i64)> {
    let m = fs::symlink_metadata(p)?;
    if !m.is_file() || m.nlink() != 1 {
        return Err(Error::UnsafePath);
    }
    Ok((m.ctime(), m.ctime_nsec()))
}

fn packet(seq: u64, tag: u8, bytes: &[u8]) -> Vec<u8> {
    let mut v = seq.to_le_bytes().to_vec();
    v.push(tag);
    v.extend_from_slice(bytes);
    v
}

fn connect(
    p: &Path,
    magic: &[u8; 8],
    header: &[u8],
    create: bool,
    write: bool,
) -> Result<FrameJournal> {
    let mut f = if create {
        FrameJournal::create(p, magic)?
    } else {
        stamp(p)?;
        FrameJournal::open(p, write, magic)?
    };
    // Funding plans can span several 4096-byte frames.
    for part in header.chunks(4000) {
        let want = packet(f.next_sequence(), b'H', part);
        if create {
            f.append(&want)?;
        } else if f.read_next()?.as_ref() != Some(&want) {
            return Err(Error::Binding);
        }
    }
    Ok(f)
}

pub(super) struct Files {
    root: PathBuf,
    commands: FrameJournal,
    receipts: FrameJournal,
    stamps: [(i64, i64); 2],
}

impl Files {
    pub fn open(p: &Path, header: &[u8], create: bool, write: bool) -> Result<Self> {
        if create {
            DirBuilder::new().mode(0o700).create(p)?;
            let parent = p
                .parent()
                .filter(|x| !x.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            File::open(parent)?.sync_all()?;
        }
        directory(p)?;
        let root = fs::canonicalize(p)?;
        let a = root.join(COMMANDS);
        let b = root.join(RECEIPTS);
        let commands = connect(&a, b"R8BC0001", header, create, write)?;
        let receipts = connect(&b, b"R8BR0001", header, create, write)?;
        Ok(Self {
            root,
            commands,
            receipts,
            stamps: [stamp(&a)?, stamp(&b)?],
        })
    }

    pub fn check(&self, resync: bool) -> Result<()> {
        directory(&self.root)?;
        let a = self.root.join(COMMANDS);
        let b = self.root.join(RECEIPTS);
        self.commands.verify_path(&a, resync)?;
        self.receipts.verify_path(&b, resync)?;
        if self.stamps != [stamp(&a)?, stamp(&b)?] {
            return Err(Error::Diverged);
        }
        Ok(())
    }

    pub fn next(&mut self) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
        match (self.commands.read_next()?, self.receipts.read_next()?) {
            (None, None) => Ok(None),
            (Some(a), Some(b)) if a.get(8) == Some(&b'C') && b.get(8) == Some(&b'R') => {
                Ok(Some((a[9..].to_vec(), b[9..].to_vec())))
            }
            _ => Err(Error::Diverged),
        }
    }

    pub fn append(&mut self, row: &Record) -> Result<()> {
        let mut data = codec::command(&row.event);
        let seq = self.commands.next_sequence();
        let cmd = packet(seq, b'C', &data);
        codec::balances(&mut data, &row.after);
        let receipt = packet(seq, b'R', &data);
        self.commands.append(&cmd)?;
        self.receipts.append(&receipt)?;
        self.stamps = [
            stamp(&self.root.join(COMMANDS))?,
            stamp(&self.root.join(RECEIPTS))?,
        ];
        self.check(false)
    }
}
