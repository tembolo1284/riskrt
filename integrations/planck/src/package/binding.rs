use super::{Error, Result};
use crate::risk_scope;
use pauli_core::{OrderKind, Side, TimeInForce, venue::ExecutionScope};
use pauli_planck::OrderBinding;
use riskrt_crypto::collateral::durable::packages::{Config, HedgeApproval, Request, Role};
use sha2::{Digest, Sha256};
use std::num::{NonZeroU16, NonZeroU64};

#[derive(Clone, Copy, Debug)]
pub struct Channel {
    pub client: NonZeroU16,
    pub symbol: NonZeroU16,
}

/// Trusted paper catalog and login identity. One dedicated client per role.
#[derive(Clone, Debug)]
pub struct Route {
    pub scope: ExecutionScope,
    pub epoch: NonZeroU64,
    pub spot: Channel,
    pub linear: Channel,
}

fn field(h: &mut Sha256, s: &str) {
    h.update((s.len() as u64).to_le_bytes());
    h.update(s.as_bytes());
}

impl Route {
    pub(super) fn channel(&self, role: Role) -> Channel {
        match role {
            Role::Spot => self.spot,
            Role::Linear => self.linear,
        }
    }

    pub(super) fn bind(&self, config: Config, extra: Option<NonZeroU16>) -> Result<Config> {
        let id = self
            .scope
            .instance_id()
            .strip_prefix("managed-v1-")
            .ok_or(Error::Route)?;
        if id.len() != 32
            || id.bytes().all(|b| b == b'0')
            || !id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || self.spot.client == self.linear.client
            || self.spot.symbol == self.linear.symbol
            || risk_scope(&self.scope).map_err(|_| Error::Route)? != config.opening.scope
        {
            return Err(Error::Route);
        }
        // The opening already binds managed history, account and portfolio.
        let mut h = Sha256::new();
        h.update(b"riskrt-pauli-package-v1");
        h.update(self.epoch.get().to_le_bytes());
        for c in [self.spot, self.linear] {
            h.update(c.client.get().to_le_bytes());
            h.update(c.symbol.get().to_le_bytes());
        }
        if let Some(client) = extra {
            if [self.spot.client, self.linear.client].contains(&client) {
                return Err(Error::Route);
            }
            h.update(b"hedge-client-v1");
            h.update(client.get().to_le_bytes());
        }
        Ok(config.with_adapter_pin(h.finalize().into())?)
    }
}

/// Set both Pauli internal IDs before registration. Never include a login epoch
/// in the economic identity of an order.
pub fn client_id(r: &Request, role: Role) -> String {
    let mut h = Sha256::new();
    h.update(b"riskrt-pair-client-v1");
    h.update(r.history.to_le_bytes());
    h.update(r.proposal_digest);
    let p = &r.package;
    for s in [
        &p.scope.venue,
        &p.scope.account_id,
        &p.scope.portfolio_id,
        &p.id,
        &r.proposal_id,
    ] {
        field(&mut h, s);
    }
    let (tag, leg) = match role {
        Role::Spot => (1, &r.spot),
        Role::Linear => (2, &r.linear),
    };
    h.update([tag]);
    field(&mut h, &leg.leg_id);
    format!("{:x}", h.finalize())
}

/// Directed to a third registered Pauli client. Independent of the login epoch.
pub fn hedge_client_id(a: &HedgeApproval) -> String {
    let q = &a.request;
    let mut h = Sha256::new();
    h.update(b"riskrt-hedge-client-v1");
    field(&mut h, &client_id(a.parent.request(), q.role));
    h.update(a.sequence.to_le_bytes());
    h.update(q.signed_quantity.to_le_bytes());
    h.update(q.limit_ticks.to_le_bytes());
    h.update(q.expires_ns.to_le_bytes());
    format!("{:x}", h.finalize())
}

pub(super) fn check(
    c: &Config,
    r: &Request,
    role: Role,
    b: &OrderBinding,
    channel: Channel,
    hedge: Option<&HedgeApproval>,
) -> Result<()> {
    let p = &r.package;
    let x = &p.change;
    let u = &c.opening.universe;
    let spot = x.asset.product();
    let linear = &x.instrument_id;
    if matches!(
        linear.product_id.as_str(),
        "BTC-USD" | "ETH-USD" | "SOL-USD"
    ) || linear.venue != p.scope.venue
        || p.scope != c.opening.scope
    {
        return Err(Error::Order);
    }
    let (leg, name, signed, ticks, units) = match role {
        Role::Spot => (
            &r.spot,
            spot,
            x.spot_lots_delta,
            p.spot_limit_ticks,
            u.spot.get(&x.asset),
        ),
        Role::Linear => (
            &r.linear,
            linear.product_id.as_str(),
            x.contracts_delta,
            r.linear_limit_ticks,
            u.linear
                .get(linear)
                .filter(|s| s.asset == x.asset)
                .map(|s| &s.units),
        ),
    };
    let (signed, ticks, id) = if let Some(a) = hedge {
        let q = &a.request;
        if a.parent.request() != r || q.role != role {
            return Err(Error::Order);
        }
        (q.signed_quantity, q.limit_ticks, hedge_client_id(a))
    } else {
        (signed, ticks, leg.client_order_id.clone())
    };
    let o = b.order();
    let spec = b.spec();
    let q = spec.quantity_increment();
    let t = spec.price_increment();
    let units = units.ok_or(Error::Order)?;
    if leg.post_only
        || leg.client_order_id != client_id(r, role)
        || o.client_order_id().as_str() != id
        || spec.id().as_str() != name
        || spec.destination_symbol() != name
        || b.wire().symbol_id != channel.symbol.get()
        || b.first_report() != 1
        || b.spec_version().get() != u.version
        || spec.minimum_quantity().lots() != 1
        || (q.atoms(), q.scale(), t.atoms(), t.scale())
            != (
                units.quantity_atoms,
                units.quantity_scale,
                units.price_atoms,
                units.price_scale,
            )
        || o.quantity().lots() != signed.unsigned_abs()
        || (o.side() == Side::Buy) != (signed > 0)
        || o.time_in_force() != TimeInForce::Day
        || !matches!(o.kind(), OrderKind::Limit { price } if price.ticks() == ticks)
    {
        return Err(Error::Order);
    }
    Ok(())
}
