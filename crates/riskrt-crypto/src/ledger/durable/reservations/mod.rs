//! Paper-only paired command and receipt journals. No execution authority.
//! Use a trusted local directory and one canonical path per account.
use super::DurableLedgerError;
use crate::collateral;
use std::io;

mod codec;
mod files;
mod header;
use crate::collateral::{Book, Event, Opening, Record, View};
use files::Files;
use std::path::Path;

#[derive(Debug)]
pub enum Error {
    Book(collateral::Error),
    Disk(DurableLedgerError),
    Binding,
    InvalidRecord,
    Diverged,
    Rollback,
    UnsafePath,
    Poisoned,
}

impl From<collateral::Error> for Error {
    fn from(e: collateral::Error) -> Self {
        Self::Book(e)
    }
}

impl From<DurableLedgerError> for Error {
    fn from(e: DurableLedgerError) -> Self {
        Self::Disk(e)
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Disk(e.into())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "reservation journal {self:?}")
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// An exclusive paper writer. Any ambiguous write invalidates this handle.
pub struct Store {
    files: Files,
    book: Option<Book>,
}

impl Store {
    /// Create a new private directory. An existing path is never reused.
    pub fn create(path: impl AsRef<Path>, opening: Opening, capacity: usize) -> Result<Self> {
        Self::load(path.as_ref(), opening, capacity, 0, true, true)
    }

    /// Supply the original opening and the last independently confirmed sequence.
    pub fn recover(
        path: impl AsRef<Path>,
        opening: Opening,
        capacity: usize,
        minimum: u64,
    ) -> Result<Self> {
        Self::load(path.as_ref(), opening, capacity, minimum, false, true)
    }

    fn load(
        path: &Path,
        o: Opening,
        capacity: usize,
        minimum: u64,
        create: bool,
        write: bool,
    ) -> Result<Self> {
        if o.universe.linear.len() > 256 || capacity > 65_536 {
            return Err(crate::collateral::Error::Capacity.into());
        }
        let mut book = Book::open(o.clone(), capacity)?;
        let header = header::encode(&o, capacity, book.view());
        let mut files = Files::open(path, &header, create, write)?;
        if !create {
            while let Some((command, receipt)) = files.next()? {
                let event = codec::decode(&command, &o)?;
                if event.sequence
                    != book
                        .view()
                        .sequence
                        .checked_add(1)
                        .ok_or(Error::InvalidRecord)?
                {
                    return Err(Error::Diverged);
                }
                let row = book.apply(event)?;
                let mut expected = codec::command(&row.event);
                if expected != command {
                    return Err(Error::InvalidRecord);
                }
                codec::balances(&mut expected, &row.after);
                if receipt != expected {
                    return Err(Error::Diverged);
                }
            }
        }
        if book.view().sequence < minimum {
            return Err(Error::Rollback);
        }
        files.check(true)?;
        Ok(Self {
            files,
            book: Some(book),
        })
    }

    pub fn view(&self) -> Result<&View> {
        let book = self.book.as_ref().ok_or(Error::Poisoned)?;
        self.files.check(false)?;
        Ok(book.view())
    }

    pub fn apply(&mut self, event: Event) -> Result<Record> {
        // Keep the candidate inaccessible until both syncs succeed.
        let mut book = self.book.take().ok_or(Error::Poisoned)?;
        self.files.check(false)?;
        let fresh = event.sequence > book.view().sequence;
        let row = match book.apply(event) {
            Ok(row) => row.clone(),
            Err(e) => {
                self.book = Some(book);
                return Err(e.into());
            }
        };
        if fresh {
            self.files.append(&row)?;
        }
        self.book = Some(book);
        Ok(row)
    }
}

/// Shared lock, complete validation and a detached balance snapshot.
pub fn inspect(
    path: impl AsRef<Path>,
    opening: Opening,
    capacity: usize,
    minimum: u64,
) -> Result<View> {
    let store = Store::load(path.as_ref(), opening, capacity, minimum, false, false)?;
    Ok(store.view()?.clone())
}
