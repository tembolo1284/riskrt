//! Signed, offline evidence for one paper funding history.
#![cfg(unix)]
mod wire;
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
    Registry(Failure),
}
impl From<Failure> for Error {
    fn from(e: Failure) -> Self {
        match e {
            Failure::Review(funding::Error::Conflict) => Self::ManualReview,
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
}
impl Trust {
    pub fn new(series: Series, funding: [u8; 32], cash: [u8; 32]) -> Result<Self> {
        fn key(bytes: [u8; 32]) -> Result<VerifyingKey> {
            let k = VerifyingKey::from_bytes(&bytes).map_err(|_| Error::Trust)?;
            let point = k.to_edwards();
            if k.is_weak() || !point.is_torsion_free() || point.compress().to_bytes() != bytes {
                return Err(Error::Trust);
            }
            Ok(k)
        }
        if funding == cash {
            return Err(Error::Trust);
        }
        Ok(Self {
            series,
            funding: key(funding)?,
            cash: key(cash)?,
        })
    }
    fn verify(&self, d: Delivery<'_>) -> Result<Records> {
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
        Ok((cut, p, m))
    }
}

pub struct Registry {
    trust: Trust,
    store: Store,
}
impl Registry {
    pub fn create(a: &Path, b: &Path, trust: Trust) -> Result<Self> {
        let store = Store::create(a, b, trust.series.clone())?;
        Ok(Self { trust, store })
    }
    pub fn view(&self) -> Result<Totals> {
        Ok(self.store.view()?)
    }
    pub fn ingest(&mut self, d: Delivery<'_>, now: u64) -> Result<usize> {
        let (cut, p, m) = self.trust.verify(d)?;
        Ok(self.store.ingest(&cut, now, &p, &m)?)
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
        if archive.len() > LIMIT {
            return Err(Error::Archive);
        }
        let store = Store::recover(a, b, trust.series.clone(), minimum, now)?;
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
            let (cut, p, m) = trust.verify(d)?;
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
        store.view()?;
        Ok(Self { trust, store })
    }
}
