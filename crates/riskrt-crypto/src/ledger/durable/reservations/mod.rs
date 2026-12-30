//! Durable paper reservations. Use Checkpoint for independent retention.
//! One trusted account owner and local Unix file locking are required.
use super::DurableLedgerError;
use crate::collateral::{self, Book, Event, Opening, Record, View};
use std::{io, path::Path};

mod checkpoint;
mod codec;
mod files;
mod header;
pub mod packages;
pub(crate) mod stream;

pub use checkpoint::Checkpoint;
use files::Files;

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

fn prepare(o: &Opening, capacity: usize, cp: Option<&Checkpoint>) -> Result<(Book, Vec<u8>)> {
    if o.universe.linear.len() > 256 || capacity > 65_536 {
        return Err(collateral::Error::Capacity.into());
    }
    let book = Book::open(o.clone(), capacity)?;
    let mut header = header::encode(o, capacity, book.view());
    if let Some(c) = cp {
        header.extend_from_slice(&c.history.to_le_bytes());
    }
    Ok((book, header))
}

fn replay(book: &mut Book, o: &Opening, command: &[u8], receipt: &[u8]) -> Result<()> {
    let event = codec::decode(command, o)?;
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
    if expected != receipt {
        return Err(Error::Diverged);
    }
    Ok(())
}

/// An exclusive paper writer. Any ambiguous write invalidates this handle.
pub struct Store {
    files: Files,
    book: Option<Book>,
}

impl Store {
    /// Create a fresh two-file v1 book. For v2 use Checkpoint::create.
    pub fn create(path: impl AsRef<Path>, opening: Opening, capacity: usize) -> Result<Self> {
        Self::load(path.as_ref(), opening, capacity, 0, true, true, None)
    }

    /// Recover v1 using an independently retained minimum sequence.
    pub fn recover(
        path: impl AsRef<Path>,
        opening: Opening,
        capacity: usize,
        minimum: u64,
    ) -> Result<Self> {
        Self::load(path.as_ref(), opening, capacity, minimum, false, true, None)
    }

    fn load(
        path: &Path,
        o: Opening,
        capacity: usize,
        minimum: u64,
        create: bool,
        write: bool,
        cp: Option<&Checkpoint>,
    ) -> Result<Self> {
        let (mut book, header) = prepare(&o, capacity, cp)?;
        let mut files = Files::open(path, &header, create, write, files::Domain::Pools(cp))?;
        if !create {
            while let Some((command, receipt)) = files.next()? {
                replay(&mut book, &o, &command, &receipt)?;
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
        // Publish only after every required journal has been synchronized.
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

/// Shared-lock inspection of v1. For v2 use Checkpoint::inspect.
pub fn inspect(
    path: impl AsRef<Path>,
    opening: Opening,
    capacity: usize,
    minimum: u64,
) -> Result<View> {
    let store = Store::load(
        path.as_ref(),
        opening,
        capacity,
        minimum,
        false,
        false,
        None,
    )?;
    Ok(store.view()?.clone())
}
