use super::{Desk, EndKind, Error, LegEnd, Result, binding, now};
use super::{MAX_FILLS_PER_LEG, PairFill};
use pauli_planck::{
    CancelClaims, ClientIds, OrderRegistry, PaperClaims, PaperWriteOutcome, ReconciledBook,
    ReportJournal,
};
use planck_wire::{Liquidity, VenueMessage};
use riskrt_crypto::collateral::durable::packages::{HedgeRecord, LegRecord, Role};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::MetadataExt, path::Path};

// Keep Pauli's exclusive locks through the riskrt transition.
pub(super) struct Evidence {
    _ids: ClientIds,
    pub orders: OrderRegistry,
    pub reports: ReportJournal,
    _claims: PaperClaims,
    _cancels: CancelClaims,
    pub reference: Option<String>,
    pub order_id: Option<u64>,
    pub fills: Vec<PairFill>,
    pub end: Option<LegEnd>,
    pub blocked: bool,
}

fn stamp(path: &Path) -> Result<(u64, u64, i64, i64)> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.nlink() != 1 {
        return Err(Error::Evidence);
    }
    Ok((m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
}

impl Evidence {
    pub fn read(d: &Desk, role: Role, row: Option<&LegRecord>) -> Result<Self> {
        Self::open(d, role, row, None)
    }
    pub fn hedge(d: &Desk, h: &HedgeRecord) -> Result<Self> {
        Self::open(d, h.approval.request.role, None, Some(h))
    }
    fn open(
        d: &Desk,
        role: Role,
        row: Option<&LegRecord>,
        hedge: Option<&HedgeRecord>,
    ) -> Result<Self> {
        let root = d.root.join(if hedge.is_some() {
            "hedge"
        } else {
            match role {
                Role::Spot => "spot",
                Role::Linear => "linear",
            }
        });
        if !fs::symlink_metadata(&root)?.is_dir() {
            return Err(Error::Evidence);
        }
        let paths = ["ids", "reports", "orders", "claims", "cancels"]
            .map(|n| root.join(format!("{n}.journal")));
        let stamps = || paths.iter().map(|p| stamp(p)).collect::<Result<Vec<_>>>();
        let before = stamps()?;
        let mut ch = d.route.channel(role);
        if hedge.is_some() {
            ch.client = d.extra.ok_or(Error::Route)?;
        }
        let used = hedge.and_then(|h| h.used.as_ref());
        let seq = used.map_or_else(|| row.map_or(0, |v| v.consumption.sequence), |u| u.sequence);
        let ids = ClientIds::recover(&paths[0], d.route.scope.clone(), ch.client)?;
        let reports = ReportJournal::recover(&paths[1], &ids)?;
        let orders = OrderRegistry::recover(&paths[2], &ids, &reports)?;
        let claims = PaperClaims::recover(&paths[3], &orders, &reports)?;
        // Native validation also checks report boundaries and claim ownership.
        let cancels = CancelClaims::recover(&paths[4], &claims, &orders, &reports)?;
        if reports.checkpoint().epoch() != d.route.epoch
            || ids.high_water() != 1
            || orders.len() != 1
            || cancels.len() > 1
        {
            return Err(Error::Evidence);
        }
        binding::check(
            &d.config,
            &d.request,
            role,
            orders.get(1).ok_or(Error::Order)?,
            ch,
            hedge.map(|h| &h.approval),
        )?;
        let book = ReconciledBook::rebuild(&orders, &reports)?;
        let order = book.get(1).ok_or(Error::Order)?;
        let ack = order.accepted();
        let canceled = order.canceled();
        let rejection = order.rejected();
        let explicit =
            canceled.is_some_and(|v| v.reason == planck_wire::CancelReason::UserRequested);
        if canceled
            .is_some_and(|v| !explicit && v.reason != planck_wire::CancelReason::Disconnected)
        {
            return Err(Error::Evidence);
        }
        let blocked = !cancels.is_empty() || canceled.is_some() || rejection.is_some();
        // A socket write, a rejected cancel or an unobserved reply is never proof of removal.
        let resolved = if cancels.is_empty() {
            if explicit || order.cancel_rejection_count() != 0 {
                return Err(Error::Evidence);
            }
            true
        } else {
            use pauli_planck::CancelDisposition as D;
            let accepted = ack.ok_or(Error::Evidence)?;
            let id = accepted.order_id;
            let ms = read_claim::<CancelTime>(&fs::read(&paths[4])?)?.claimed_ms;
            if ms > now()?
                || ms < accepted.timestamp / 1_000_000
                || canceled.is_some_and(|v| explicit && v.timestamp / 1_000_000 < ms)
            {
                return Err(Error::Evidence);
            }
            let v = pauli_planck::inspect_cancel(&cancels, &claims, &orders, &reports, id)?;
            if v.wire_client_id != 1 || v.venue_order_id != id {
                return Err(Error::Evidence);
            }
            match (v.local_write_outcome, v.disposition) {
                (Some(PaperWriteOutcome::WriteCompleted), D::Confirmed(c)) => Some(c) == canceled,
                (Some(PaperWriteOutcome::WriteCompleted), D::Rejected(_)) => v.order_is_terminal(),
                (Some(PaperWriteOutcome::NotSent), D::NotSent) => v.order_is_terminal(),
                _ => false,
            }
        };
        let mut proof = Sha256::new();
        proof.update(b"riskrt-terminal-v1");
        if hedge.is_some() {
            proof.update(b"hedge-v1");
        }
        proof.update([super::index(role) as u8]);
        for path in &paths[3..] {
            proof.update(Sha256::digest(fs::read(path)?))
        }
        let mut cancel_seen = false;
        let mut denial = None;
        let mut reject_seen = false;
        // Native replay verified order, side, limit, quantity and exact repeats.
        // Preserve journal order even when match IDs decrease.
        let wall = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| Error::Clock)?
            .as_nanos();
        let mut fills = Vec::new();
        let mut seen = std::collections::BTreeMap::new();
        let mut last = None;
        for x in reports.reports() {
            match x.message {
                VenueMessage::OrderAccepted(a) if Some(a) == ack => {
                    if u128::from(a.timestamp) > wall {
                        return Err(Error::Evidence);
                    }
                    if last.is_none() {
                        proof.update(a.to_bytes());
                        last = Some(a.timestamp)
                    }
                }
                VenueMessage::OrderRejected(v) if rejection == Some(v) => {
                    if !reject_seen {
                        proof.update(v.to_bytes());
                        reject_seen = true
                    }
                }
                VenueMessage::Canceled(v) if canceled == Some(v) => {
                    if !cancel_seen {
                        if v.timestamp < last.ok_or(Error::Evidence)?
                            || u128::from(v.timestamp) > wall
                        {
                            return Err(Error::Evidence);
                        }
                        proof.update(v.to_bytes());
                        cancel_seen = true;
                    }
                }
                VenueMessage::CancelRejected(v) => {
                    if let Some(old) = denial {
                        if v != old {
                            return Err(Error::Evidence);
                        }
                    } else {
                        proof.update(v.to_bytes());
                        denial = Some(v)
                    }
                }
                VenueMessage::Executed(f) => {
                    if let Some(old) = seen.insert(f.match_id, f) {
                        if old != f {
                            return Err(Error::Evidence);
                        }
                        continue;
                    }
                    if f.timestamp < last.ok_or(Error::Evidence)?
                        || u128::from(f.timestamp) > wall
                        || fills.len() >= MAX_FILLS_PER_LEG
                    {
                        return Err(Error::Evidence);
                    }
                    if cancel_seen {
                        return Err(Error::Evidence);
                    }
                    proof.update(f.to_bytes());
                    last = Some(f.timestamp);
                    fills.push(PairFill {
                        order_id: f.order_id,
                        match_id: f.match_id,
                        qty: f.qty.into(),
                        ticks: f.price.try_into().map_err(|_| Error::Evidence)?,
                        leaves: f.leaves.into(),
                        timestamp_ns: f.timestamp,
                        taker: matches!(f.liquidity, Liquidity::Taker),
                    });
                }
                _ => return Err(Error::Evidence),
            }
        }
        let reference = if claims.is_empty() {
            if ack.is_some() || rejection.is_some() {
                return Err(Error::Evidence);
            }
            None
        } else {
            let (digest, start, deadline) = if let Some(h) = hedge {
                let u = used.ok_or(Error::Evidence)?;
                if ack.is_some_and(|a| a.timestamp < u.at_ns) {
                    return Err(Error::Evidence);
                }
                (
                    &u.attempt_id,
                    u.at_ns / 1_000_000,
                    h.approval.request.expires_ns / 1_000_000,
                )
            } else {
                let v = &row.ok_or(Error::Evidence)?.consumption;
                (
                    &v.attempt_id,
                    v.at.checked_mul(1000).ok_or(Error::Clock)?,
                    super::deadline(v.approval())?,
                )
            };
            if claims.len() != 1
                || claims.write_outcome(1) != Some(PaperWriteOutcome::WriteCompleted)
            {
                return Err(Error::Unresolved);
            }
            // The pinned Pauli API keeps the digest private. Read only the
            // fields needed from its already validated and locked v1 record.
            let bytes = fs::read(&paths[3])?;
            let c = read_claim::<Claim>(&bytes)?;
            if c.digest != *digest
                || c.plan.report_boundary != 1
                || c.approved_ms < start
                || c.claimed_ms > now()?
                || c.plan.expires_ms > deadline
            {
                return Err(Error::Evidence);
            }
            if let Some(a) = ack {
                let ms = a.timestamp / 1_000_000;
                if ms < c.claimed_ms || ms > now()? {
                    return Err(Error::Evidence);
                }
                let mut hash = Sha256::new();
                hash.update(b"riskrt-pauli-accept-v1");
                hash.update(Sha256::digest(bytes));
                hash.update(a.to_bytes());
                Some(format!("{:x}", hash.finalize()))
            } else {
                None
            }
        };
        if let Some(old) = row.and_then(|r| r.acceptance.as_ref())
            && reference.as_ref() != Some(&old.reference)
        {
            return Err(Error::Evidence);
        }
        let closed = if !resolved {
            None
        } else if seq == 0 && claims.is_empty() {
            Some((EndKind::Unused, 0))
        } else if rejection.is_some() {
            Some((EndKind::Rejected, 0))
        } else if let Some(v) = canceled {
            Some((
                if explicit {
                    EndKind::Cancelled
                } else {
                    EndKind::Disconnected
                },
                v.timestamp,
            ))
        } else if order.open_lots() == Some(0) && order.filled_lots() > 0 {
            Some((EndKind::Filled, last.ok_or(Error::Evidence)?))
        } else {
            None
        };
        let end = closed.map(|(kind, at_ns)| LegEnd {
            kind,
            at_ns,
            use_sequence: seq,
            order_id: ack.map_or(0, |a| a.order_id),
            cancelled: order.cancelled_lots(),
            digest: proof.finalize().into(),
        });
        if before != stamps()? {
            return Err(Error::Evidence);
        }
        Ok(Self {
            end,
            blocked,
            _ids: ids,
            fills,
            orders,
            reports,
            _claims: claims,
            _cancels: cancels,
            reference,
            order_id: ack.map(|a| a.order_id),
        })
    }
}

fn read_claim<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let line = bytes
        .split(|b| *b == b'\n')
        .nth(1)
        .and_then(|l| l.get(65..))
        .ok_or(Error::Evidence)?;
    Ok(serde_json::from_slice::<Envelope<T>>(line)
        .map_err(|_| Error::Evidence)?
        .data)
}

#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
}
#[derive(Deserialize)]
struct CancelTime {
    claimed_ms: u64,
}
#[derive(Deserialize)]
struct Claim {
    plan: Plan,
    digest: String,
    approved_ms: u64,
    claimed_ms: u64,
}
#[derive(Deserialize)]
struct Plan {
    report_boundary: u64,
    expires_ms: u64,
}
