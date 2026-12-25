use super::super::journal::FrameJournal;
use super::{Error, Result};
use std::fs::{self, DirBuilder, File};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

fn private(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.mode() & 0o077 != 0 {
        return Err(Error::UnsafePath);
    }
    Ok(())
}

// Resolve only the parent. Never follow a symlink in the last component.
pub(super) fn target(path: &Path, create: bool) -> Result<PathBuf> {
    let path = path.components().collect::<PathBuf>();
    if !create {
        private(&path)?;
        return Ok(fs::canonicalize(path)?);
    }
    let parent = path
        .parent()
        .filter(|x| !x.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let p = fs::canonicalize(parent)?.join(path.file_name().ok_or(Error::UnsafePath)?);
    match fs::symlink_metadata(&p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(p),
        Err(e) => Err(e.into()),
        Ok(_) => Err(Error::UnsafePath),
    }
}

pub(super) fn initialize(root: &Path) -> Result<()> {
    DirBuilder::new().mode(0o700).create(root)?;
    File::open(root.parent().ok_or(Error::UnsafePath)?)?.sync_all()?;
    private(root)
}

fn stamp(path: &Path) -> Result<(i64, i64)> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.nlink() != 1 {
        return Err(Error::UnsafePath);
    }
    Ok((m.ctime(), m.ctime_nsec()))
}

pub(super) struct Stream {
    path: PathBuf,
    journal: FrameJournal,
    stamp: (i64, i64),
}

impl Stream {
    pub fn open(
        path: PathBuf,
        magic: &[u8; 8],
        header: &[u8],
        create: bool,
        write: bool,
    ) -> Result<Self> {
        let journal = if create {
            FrameJournal::create(&path, magic)?
        } else {
            stamp(&path)?;
            FrameJournal::open(&path, write, magic)?
        };
        let mut s = Self {
            stamp: stamp(&path)?,
            path,
            journal,
        };
        for part in header.chunks(4000) {
            if create {
                s.append(b'H', part)?;
            } else if s.read(b'H')?.as_deref() != Some(part) {
                return Err(Error::Binding);
            }
        }
        Ok(s)
    }

    pub fn check(&self, resync: bool) -> Result<()> {
        private(self.path.parent().ok_or(Error::UnsafePath)?)?;
        self.journal.verify_path(&self.path, resync)?;
        if self.stamp != stamp(&self.path)? {
            return Err(Error::Diverged);
        }
        Ok(())
    }

    pub fn read(&mut self, tag: u8) -> Result<Option<Vec<u8>>> {
        let Some(row) = self.journal.read_next()? else {
            return Ok(None);
        };
        if row.get(8) != Some(&tag) {
            return Err(Error::Diverged);
        }
        Ok(Some(row[9..].to_vec()))
    }

    pub fn append(&mut self, tag: u8, data: &[u8]) -> Result<()> {
        self.check(false)?;
        let mut row = self.journal.next_sequence().to_le_bytes().to_vec();
        row.push(tag);
        row.extend_from_slice(data);
        self.journal.append(&row)?;
        self.stamp = stamp(&self.path)?;
        self.check(false)
    }
}
