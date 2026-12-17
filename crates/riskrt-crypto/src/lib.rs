//! Offline, single-order, USD-quoted spot risk assessment.
//!
//! No networking, clock reads, floating point, mutable reservations or
//! approval authentication. The caller must provide a trusted, complete,
//! reconciled snapshot. A passing assessment is NOT a live authorization.

#![forbid(unsafe_code)]

mod math;
mod model;
mod review;

pub mod approval;
pub mod codec;
pub mod event;
pub mod journal;
pub mod registry;
pub mod replay;
pub mod reservation;

pub use model::*;
pub use review::assess_spot;
