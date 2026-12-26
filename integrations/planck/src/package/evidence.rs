use super::{Desk, Error, Result, binding, now};
use super::{MAX_FILLS_PER_LEG, PairFill};
use pauli_planck::{
    CancelClaims, ClientIds, OrderRegistry, PaperClaims, PaperWriteOutcome, ReconciledBook,
    ReportJournal,
};
use planck_wire::{Liquidity, VenueMessage};
use riskrt_crypto::collateral::durable::packages::{LegRecord, Role};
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
        let root = d.root.join(match role {
            Role::Spot => "spot",
            Role::Linear => "linear",
        });
        if !fs::symlink_metadata(&root)?.is_dir() {
            return Err(Error::Evidence);
        }
        let paths = ["ids", "reports", "orders", "claims", "cancels"]
            .map(|n| root.join(format!("{n}.journal")));
        let stamps = || paths.iter().map(|p| stamp(p)).collect::<Result<Vec<_>>>();
        let before = stamps()?;
        let ch = d.route.channel(role);
        let ids = ClientIds::recover(&paths[0], d.route.scope.clone(), ch.client)?;
        let reports = ReportJournal::recover(&paths[1], &ids)?;
        let orders = OrderRegistry::recover(&paths[2], &ids, &reports)?;
        let claims = PaperClaims::recover(&paths[3], &orders, &reports)?;
        // Native validation also checks report boundaries and claim ownership.
        let cancels = CancelClaims::recover(&paths[4], &claims, &orders, &reports)?;
        if reports.checkpoint().epoch() != d.route.epoch
            || ids.high_water() != 1
            || orders.len() != 1
            || !cancels.is_empty()
        {
            return Err(Error::Evidence);
        }
        binding::check(
            &d.config,
            &d.request,
            role,
            orders.get(1).ok_or(Error::Order)?,
            ch,
        )?;
        let book = ReconciledBook::rebuild(&orders, &reports)?;
        let ack = book.get(1).ok_or(Error::Order)?.accepted();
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
                    last.get_or_insert(a.timestamp);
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
            if ack.is_some() {
                return Err(Error::Evidence);
            }
            None
        } else {
            let used = &row.ok_or(Error::Evidence)?.consumption;
            if claims.len() != 1
                || claims.write_outcome(1) != Some(PaperWriteOutcome::WriteCompleted)
            {
                return Err(Error::Unresolved);
            }
            // The pinned Pauli API keeps the digest private. Read only the
            // fields needed from its already validated and locked v1 record.
            let bytes = fs::read(&paths[3])?;
            let line = bytes
                .split(|b| *b == b'\n')
                .nth(1)
                .and_then(|l| l.get(65..))
                .ok_or(Error::Evidence)?;
            let c = serde_json::from_slice::<Envelope>(line)
                .map_err(|_| Error::Evidence)?
                .data;
            if c.digest != used.attempt_id
                || c.plan.report_boundary != 1
                || c.approved_ms / 1000 < used.at
                || c.claimed_ms > now()?
                || c.plan.expires_ms > super::deadline(used.approval())?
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
        if before != stamps()? {
            return Err(Error::Evidence);
        }
        Ok(Self {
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

#[derive(Deserialize)]
struct Envelope {
    data: Claim,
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
