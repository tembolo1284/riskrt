//! Linux local-filesystem journal. A private directory and a
//! single authoritative path are required.

use std::fs::{self, File, Metadata, OpenOptions, TryLockError};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::{Error, MAX_RECEIPT_BYTES, Result, require};

const MAGIC: &[u8; 8] = b"RRCB0001";
const MAX_JOURNAL_BYTES: u64 = 128 * 1024 * 1024;
const FRAME_OVERHEAD: u64 = 36;

fn file_options() -> OpenOptions {
    let mut options = OpenOptions::new();

    options
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);

    options
}

pub(crate) fn read_receipt(path: &Path) -> Result<Vec<u8>> {
    let file = file_options().open(path)?;

    require(file.metadata()?.is_file(), "regular receipt required")?;

    let mut data = Vec::new();

    file.take(MAX_RECEIPT_BYTES as u64 + 1)
        .read_to_end(&mut data)?;

    require(data.len() <= MAX_RECEIPT_BYTES, "receipt too large")?;

    Ok(data)
}

fn private_metadata(meta: &Metadata) -> bool {
    meta.mode() & 0o077 == 0
}

fn private_parent(path: &Path) -> Result<File> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let dir = file_options()
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(parent)?;

    require(
        private_metadata(&dir.metadata()?),
        "private journal directory required",
    )?;

    Ok(dir)
}

fn lock(file: &File) -> Result<()> {
    match file.try_lock() {
        Ok(()) => Ok(()),

        Err(TryLockError::WouldBlock) => Err(Error::LockBusy),

        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

fn frame_hash(previous: &[u8; 32], length: &[u8; 4], data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();

    hasher.update(previous);
    hasher.update(length);
    hasher.update(data);

    hasher.finalize().into()
}

pub(crate) struct Journal {
    file: File,
    dir: File,
    path: PathBuf,

    offset: u64,
    previous: [u8; 32],

    ready: bool,
    poisoned: bool,
}

impl Journal {
    fn from_file(path: &Path, dir: File, file: File) -> Result<Self> {
        let meta = file.metadata()?;

        require(
            meta.is_file()
                && private_metadata(&meta)
                && meta.nlink() == 1
                && meta.uid() == dir.metadata()?.uid()
                && meta.len() <= MAX_JOURNAL_BYTES,
            "private regular single-link journal required",
        )?;

        lock(&file)?;

        let journal = Self {
            file,
            dir,
            path: path.to_owned(),

            offset: 0,
            previous: [0; 32],

            ready: false,
            poisoned: false,
        };

        journal.check_path()?;

        Ok(journal)
    }

    pub fn create(path: &Path, genesis: &[u8]) -> Result<Self> {
        let dir = private_parent(path)?;

        let file = file_options()
            .append(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;

        let mut journal = Self::from_file(path, dir, file)?;

        journal.file.write_all(MAGIC)?;
        journal.offset = MAGIC.len() as u64;

        journal.ready = true;

        journal.append(genesis)?;
        journal.dir.sync_all()?;

        Ok(journal)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let dir = private_parent(path)?;

        let file = file_options().append(true).open(path)?;

        let mut journal = Self::from_file(path, dir, file)?;

        let mut magic = [0; MAGIC.len()];

        journal.file.read_exact(&mut magic)?;

        require(&magic == MAGIC, "journal magic")?;

        journal.offset = MAGIC.len() as u64;

        Ok(journal)
    }

    fn check_path(&self) -> Result<Metadata> {
        let meta = self.file.metadata()?;
        let path_meta = fs::symlink_metadata(&self.path)?;

        require(
            meta.dev() == path_meta.dev()
                && meta.ino() == path_meta.ino()
                && meta.nlink() == 1
                && meta.is_file()
                && private_metadata(&meta),
            "journal path changed",
        )?;

        Ok(meta)
    }

    pub fn ensure_current(&self) -> Result<()> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }

        require(
            self.ready && self.check_path()?.len() == self.offset,
            "journal changed or not recovered",
        )
    }

    pub fn read_next(&mut self) -> Result<Option<Vec<u8>>> {
        require(!self.ready, "journal already recovered")?;

        let mut length = [0; 4];

        if self.file.read(&mut length[..1])? == 0 {
            require(self.check_path()?.len() == self.offset, "journal changed")?;

            return Ok(None);
        }

        self.file.read_exact(&mut length[1..])?;

        let len = u32::from_le_bytes(length) as usize;

        require(len > 0 && len <= MAX_RECEIPT_BYTES, "frame length")?;

        let end = self.offset + FRAME_OVERHEAD + len as u64;

        require(end <= MAX_JOURNAL_BYTES, "journal size")?;

        let mut digest = [0; 32];

        self.file.read_exact(&mut digest)?;

        let mut data = vec![0; len];

        self.file.read_exact(&mut data)?;

        require(
            digest == frame_hash(&self.previous, &length, &data),
            "frame checksum or chain",
        )?;

        self.previous = digest;
        self.offset = end;

        Ok(Some(data))
    }

    pub fn finish_recovery(&mut self) -> Result<()> {
        require(self.check_path()?.len() == self.offset, "journal changed")?;

        // Confirm durability of a complete tail left by a prior process.
        self.file.sync_all()?;
        self.dir.sync_all()?;

        self.ready = true;

        Ok(())
    }

    pub fn append(&mut self, data: &[u8]) -> Result<()> {
        self.ensure_current()?;

        require(
            !data.is_empty() && data.len() <= MAX_RECEIPT_BYTES,
            "frame length",
        )?;

        let end = self.offset + FRAME_OVERHEAD + data.len() as u64;

        require(end <= MAX_JOURNAL_BYTES, "journal size limit")?;

        // Any ambiguous write or synchronization result
        // poisons the handle.
        self.poisoned = true;

        let length = (data.len() as u32).to_le_bytes();
        let digest = frame_hash(&self.previous, &length, data);

        self.file.write_all(&length)?;
        self.file.write_all(&digest)?;
        self.file.write_all(data)?;

        self.file.sync_all()?;

        require(
            self.check_path()?.len() == end,
            "journal changed after write",
        )?;

        self.previous = digest;
        self.offset = end;
        self.poisoned = false;

        Ok(())
    }
}
