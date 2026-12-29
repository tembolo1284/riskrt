//! Durable, evidence-only intake. No ledger or venue dependencies.
#![forbid(unsafe_code)]

pub mod accounting;
mod index;
mod journal;
mod model;
mod validate;

use std::path::Path;

use index::Index;
use journal::Journal;
use validate::validate;

pub use index::{Admission, Summary};
pub use model::{Authority, Binding, Mode};

pub const MAX_RECEIPT_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Json(serde_json::Error),
    Invalid(&'static str),
    Conflict(&'static str),
    LockBusy,
    Poisoned,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "replay I/O: {e}"),
            Self::Json(e) => write!(f, "replay JSON: {e}"),
            Self::Invalid(s) => write!(f, "invalid replay: {s}"),
            Self::Conflict(s) => write!(f, "replay conflict: {s}"),
            Self::LockBusy => f.write_str("registry already locked"),
            Self::Poisoned => f.write_str("registry poisoned; recovery required"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn require(ok: bool, msg: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(Error::Invalid(msg)) }
}

pub fn read_receipt(path: &Path) -> Result<Vec<u8>> {
    journal::read_receipt(path)
}

/// A single local evidence registry, bound to an explicitly supplied scope.
/// Never open a risk ledger or Pauli execution journal with this API.
pub struct Registry {
    journal: Journal,
    binding: Binding,
    index: Index,
}

impl Registry {
    /// Explicit create-new. Does not silently initialize on open or ingest.
    pub fn create(path: &Path, binding: Binding) -> Result<Self> {
        let journal = Journal::create(path, &model::canonical(&binding)?)?;
        Ok(Self {
            journal,
            binding,
            index: Index::default(),
        })
    }

    /// Strict recovery of every frame; no automatic truncation or repair.
    pub fn open(path: &Path, binding: Binding) -> Result<Self> {
        Self::recover_with(path, binding, |_| Ok(()))
    }

    fn recover_with(
        path: &Path,
        binding: Binding,
        mut visit: impl FnMut(&validate::Validated) -> Result<()>,
    ) -> Result<Self> {
        let mut journal = Journal::open(path)?;
        let genesis = journal
            .read_next()?
            .ok_or(Error::Invalid("missing binding"))?;
        require(genesis == model::canonical(&binding)?, "registry binding")?;

        let mut index = Index::default();

        while let Some(data) = journal.read_next()? {
            let validated = validate(&binding, &data)?;

            require(
                index.existing(&validated)?.is_none(),
                "duplicate journal frame",
            )?;

            let prepared = index.plan(&binding, &validated)?;
            visit(&validated)?;
            index.apply(validated, prepared);
        }

        journal.finish_recovery()?;

        Ok(Self {
            journal,
            binding,
            index,
        })
    }

    /// An exact redelivery returns the original acceptance receipt.
    /// A different valid envelope can repeat already known orders but
    /// cannot introduce conflicting economic identities.
    pub fn ingest(&mut self, data: &[u8]) -> Result<Admission> {
        self.journal.ensure_current()?;

        let validated = validate(&self.binding, data)?;

        if let Some(existing) = self.index.existing(&validated)? {
            return Ok(existing.clone());
        }

        let prepared = self.index.plan(&self.binding, &validated)?;
        let admission = prepared.admission.clone();

        // Commit point: synchronize before publishing the new index.
        self.journal.append(data)?;
        self.index.apply(validated, prepared);

        Ok(admission)
    }

    pub fn summary(&self) -> Result<Summary> {
        self.journal.ensure_current()?;
        Ok(self.index.summary(&self.binding))
    }
}
