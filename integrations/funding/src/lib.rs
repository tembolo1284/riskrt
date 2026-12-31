//! Signed, offline evidence for one paper funding history.
#![cfg(unix)]
mod decision;
pub mod joint;
mod wire;
pub use decision::{Case, Evidence};
use ed25519_dalek::{Signature, VerifyingKey};
use riskrt_crypto::funding::{
    self, Cut, Movement, Payment, Statement,
    durable::{Failure, LIMIT, Series, Store, Totals},
};
use std::path::Path;

#[derive(Debug)]
pub enum Error {
    Trust,
    Size,
    FundingSignature,
    CashSignature,
    Binding,
    Format,
    ManualReview,
    Archive,
    Decision,
    Registry(Failure),
}
impl From<Failure> for Error {
    fn from(e: Failure) -> Self {
        match e {
            Failure::Review(funding::Error::Conflict) | Failure::Suspended => Self::ManualReview,
            other => Self::Registry(other),
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "funding intake: {self:?}")
    }
}
impl std::error::Error for Error {}
type Result<T> = std::result::Result<T, Error>;
type Records = (Cut, Statement<Payment>, Statement<Movement>);

#[derive(Clone, Copy)]
pub struct Signed<'a> {
    pub bytes: &'a [u8],
    pub signature: [u8; 64],
}
#[derive(Clone, Copy)]
pub struct Delivery<'a> {
    pub after: u64,
    pub through: u64,
    pub funding: Signed<'a>,
    pub cash: Signed<'a>,
}

/// Set independently of both signed inputs. Keep immutable for this history.
#[derive(Clone)]
pub struct Trust {
    series: Series,
    funding: VerifyingKey,
    cash: VerifyingKey,
    reviewer: Option<VerifyingKey>,
}
impl Trust {
    fn key(bytes: [u8; 32]) -> Result<VerifyingKey> {
        let k = VerifyingKey::from_bytes(&bytes).map_err(|_| Error::Trust)?;
        let point = k.to_edwards();
        if k.is_weak() || !point.is_torsion_free() || point.compress().to_bytes() != bytes {
            return Err(Error::Trust);
        }
        Ok(k)
    }
    pub fn new(series: Series, funding: [u8; 32], cash: [u8; 32]) -> Result<Self> {
        if funding == cash {
            return Err(Error::Trust);
        }
        Ok(Self {
            series,
            funding: Self::key(funding)?,
            cash: Self::key(cash)?,
            reviewer: None,
        })
    }
    fn keys(&self) -> [[u8; 32]; 2] {
        [self.funding.to_bytes(), self.cash.to_bytes()]
    }
    fn verify(&self, d: Delivery<'_>, now: u64) -> Result<Records> {
        for input in [d.funding, d.cash] {
            if input.bytes.is_empty() || input.bytes.len() > 3 * 1024 * 1024 {
                return Err(Error::Size);
            }
        }
        self.funding
            .verify_strict(
                d.funding.bytes,
                &Signature::from_bytes(&d.funding.signature),
            )
            .map_err(|_| Error::FundingSignature)?;
        self.cash
            .verify_strict(d.cash.bytes, &Signature::from_bytes(&d.cash.signature))
            .map_err(|_| Error::CashSignature)?;
        let mut cut = self.series.first.clone();
        cut.window.after = d.after;
        cut.window.through = d.through;
        let p = wire::payments(self.series.history, &cut, d.funding.bytes)?;
        let m = wire::movements(self.series.history, &cut, d.cash.bytes)?;
        let w = &self.series.first.window;
        if d.after < w.after
            || d.through <= d.after
            || d.through > now
            || !(d.after - w.after).is_multiple_of(w.interval)
            || !(d.through - d.after).is_multiple_of(w.interval)
            || (d.through - d.after) / w.interval
                > riskrt_crypto::basis::carry::MAX_FUNDING_EVENTS as u64
        {
            return Err(Error::Binding);
        }
        match (p, m) {
            (Some(p), Some(m)) => Ok((cut, p, m)),
            _ => Err(Error::ManualReview),
        }
    }
}

impl Delivery<'_> {
    fn signatures(self) -> [u8; 128] {
        let mut out = [0; 128];
        out[..64].copy_from_slice(&self.funding.signature);
        out[64..].copy_from_slice(&self.cash.signature);
        out
    }
}

pub struct Registry {
    trust: Trust,
    store: Store,
}
impl Registry {
    pub fn create(a: &Path, b: &Path, trust: Trust) -> Result<Self> {
        let store = trust.open(a, b, None, None, None)?;
        Ok(Self { trust, store })
    }
    pub fn view(&self) -> Result<Totals> {
        Ok(self.store.view()?)
    }
    pub fn ingest(&mut self, d: Delivery<'_>, now: u64) -> Result<usize> {
        if self.suspended()? {
            return Err(Error::ManualReview);
        }
        if now < self.view()?.through {
            return Err(Error::Binding);
        }
        let result = self
            .trust
            .verify(d, now)
            .and_then(|(cut, p, m)| Ok(self.store.ingest(&cut, now, &p, &m)?));
        if matches!(result, Err(Error::ManualReview)) {
            self.store.suspend(d.signatures())?;
        }
        result
    }

    /// A suspended registry can only report the previously accepted totals.
    pub fn suspended(&self) -> Result<bool> {
        Ok(self.store.suspended()?)
    }

    /// Verify every retained extension against both recovered journals without writing.
    pub fn recover(
        a: &Path,
        b: &Path,
        trust: Trust,
        minimum: usize,
        now: u64,
        archive: &[Delivery<'_>],
    ) -> Result<Self> {
        Self::restore(a, b, trust, minimum, now, archive, None)
    }

    /// The independently retained first dispute is mandatory for a stopped history.
    pub fn recover_suspended(
        a: &Path,
        b: &Path,
        trust: Trust,
        count: usize,
        now: u64,
        archive: &[Delivery<'_>],
        dispute: Delivery<'_>,
    ) -> Result<Self> {
        Self::restore(a, b, trust, count, now, archive, Some((dispute, None)))
    }

    fn restore(
        a: &Path,
        b: &Path,
        trust: Trust,
        minimum: usize,
        now: u64,
        archive: &[Delivery<'_>],
        dispute: Option<(Delivery<'_>, Option<[u8; 80]>)>,
    ) -> Result<Self> {
        if archive.len() > LIMIT {
            return Err(Error::Archive);
        }
        let (dispute, decision) = match dispute {
            Some((d, s)) => (Some(d), s),
            None => (None, None),
        };
        let store = trust.open(
            a,
            b,
            Some((minimum, now)),
            dispute.map(Delivery::signatures),
            decision,
        )?;
        let first = &trust.series.first.window;
        let mut end = first.after;
        let totals = store.view()?;
        for (index, &d) in archive.iter().enumerate() {
            if d.after > end
                || d.through <= end
                || d.through > totals.through
                || (index == 0 && (d.after != first.after || d.through != first.through))
            {
                return Err(Error::Archive);
            }
            let (cut, p, m) = trust.verify(d, now)?;
            let r = funding::reconcile(&cut, now, &p, &m).map_err(Failure::Review)?;
            for e in r.events() {
                if store.event(e.movement.payment.end)? != Some(&e.movement) {
                    return Err(Error::Archive);
                }
            }
            end = d.through;
        }
        if end != totals.through {
            return Err(Error::Archive);
        }
        if let Some(d) = dispute {
            if totals.count != minimum {
                return Err(Error::Archive);
            }
            match trust.verify(d, now) {
                Err(Error::ManualReview) => (),
                Err(e) => return Err(e),
                Ok((cut, p, m)) => store.verify_conflict(&cut, now, &p, &m)?,
            }
        }
        store.view()?;
        Ok(Self { trust, store })
    }
}
