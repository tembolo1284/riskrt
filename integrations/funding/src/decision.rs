//! One signed disposition of a frozen paper series. No resumption.
use super::{Delivery, Error, Registry, Result, Signature, Store, Totals, Trust, VerifyingKey};
use riskrt_crypto::funding::durable::ReviewPolicy;
use sha2::{Digest, Sha256};
use std::path::Path;

impl Trust {
    pub fn with_reviewer(mut self, key: [u8; 32]) -> Result<Self> {
        if self.reviewer.is_some() || self.keys().contains(&key) {
            return Err(Error::Trust);
        }
        self.reviewer = Some(Self::key(key)?);
        Ok(self)
    }
    pub(super) fn open(
        &self,
        a: &Path,
        b: &Path,
        pin: Option<(usize, u64)>,
        dispute: Option<[u8; 128]>,
        decision: Option<[u8; 80]>,
    ) -> Result<Store> {
        let policy = self.reviewer.map(|k| ReviewPolicy {
            reviewer: k.to_bytes(),
            decision,
        });
        Ok(Store::open_signed(
            a,
            b,
            self.series.clone(),
            self.keys(),
            pin,
            dispute,
            policy,
        )?)
    }
}

#[derive(Clone, Copy)]
pub struct Evidence<'a> {
    pub ticket: u128,
    pub count: usize,
    pub archive: &'a [Delivery<'a>],
    pub dispute: Delivery<'a>,
}

impl Evidence<'_> {
    fn message(&self, r: &Registry, key: VerifyingKey) -> Result<Vec<u8>> {
        let mut hash = Sha256::new();
        let s = &r.trust.series;
        let w = &s.first.window;
        let t = r.view()?;
        hash.update(s.history.to_be_bytes());
        for k in r.trust.keys() {
            hash.update(k)
        }
        hash.update(key.to_bytes());
        for n in [
            w.after,
            w.through,
            t.count as u64,
            t.through,
            self.archive.len() as u64,
        ] {
            hash.update(n.to_be_bytes())
        }
        hash.update(t.debit.to_be_bytes());
        hash.update(t.credit.to_be_bytes());
        hash.update(t.net.to_be_bytes());
        for d in self.archive.iter().chain([&self.dispute]) {
            for v in [d.funding, d.cash] {
                hash.update((v.bytes.len() as u64).to_be_bytes());
                hash.update(v.bytes);
                hash.update(v.signature);
            }
        }
        let mut m = b"R11D1 uphold-and-close\0".to_vec();
        m.extend(self.ticket.to_be_bytes());
        m.extend(hash.finalize());
        Ok(m)
    }
}

fn seal(ticket: u128, sig: [u8; 64]) -> [u8; 80] {
    let mut out = [0; 80];
    out[..16].copy_from_slice(&ticket.to_be_bytes());
    out[16..].copy_from_slice(&sig);
    out
}

pub struct Case {
    registry: Registry,
    key: VerifyingKey,
    ticket: u128,
    message: Vec<u8>,
    decision: Option<[u8; 64]>,
}
impl Case {
    /// Supply the independently retained signature on every closed-case replay.
    pub fn open(
        a: &Path,
        b: &Path,
        trust: Trust,
        now: u64,
        e: Evidence<'_>,
        decision: Option<[u8; 64]>,
    ) -> Result<Self> {
        let key = trust.reviewer.ok_or(Error::Trust)?;
        if e.ticket == 0 {
            return Err(Error::Decision);
        }
        let claim = decision.map(|s| seal(e.ticket, s));
        let registry = Registry::restore(
            a,
            b,
            trust,
            e.count,
            now,
            e.archive,
            Some((e.dispute, claim)),
        )?;
        let message = e.message(&registry, key)?;
        let case = Self {
            registry,
            key,
            ticket: e.ticket,
            message,
            decision,
        };
        if let Some(sig) = decision {
            case.verify(sig)?
        }
        case.status()?;
        Ok(case)
    }
    fn verify(&self, sig: [u8; 64]) -> Result<()> {
        self.key
            .verify_strict(&self.message, &Signature::from_bytes(&sig))
            .map_err(|_| Error::Decision)
    }
    pub fn signing_bytes(&self) -> &[u8] {
        &self.message
    }
    /// The decision, if present, and the unchanged accepted totals.
    pub fn status(&self) -> Result<(Option<[u8; 64]>, Totals)> {
        if !self.registry.suspended()? {
            return Err(Error::Decision);
        }
        Ok((self.decision, self.registry.view()?))
    }
    /// True once, false for an exact retry. Original records remain frozen.
    pub fn uphold(&mut self, sig: [u8; 64]) -> Result<bool> {
        self.status()?;
        self.verify(sig)?;
        if self.decision.is_some_and(|old| old != sig) {
            return Err(Error::Decision);
        }
        let added = self.registry.store.record_claim(seal(self.ticket, sig))?;
        self.decision = Some(sig);
        Ok(added)
    }
}
