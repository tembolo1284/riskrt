//! Paper reservations for a single reconciled account. Book is in memory.
//! On Unix, durable::Store adds exclusive ownership and recovery.
//! On Unix, durable::packages issues paired paper approvals. No transport or fill settlement.
mod book;
mod funding;
mod model;

#[cfg(unix)]
pub use crate::ledger::durable::reservations as durable;
pub use book::Book;
pub use model::*;

use crate::basis::carry::CarryError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Configuration,
    Scope,
    Identity,
    Version,
    Time,
    Price,
    Overflow,
    InsufficientCash,
    InsufficientCollateral,
    Limits,
    Active,
    Duplicate,
    Frozen,
    Conflict,
    Capacity,
    Replay,
    Review(CarryError),
}

impl From<CarryError> for Error {
    fn from(e: CarryError) -> Self {
        Self::Review(e)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "paper reservation {self:?}")
    }
}

impl std::error::Error for Error {}
