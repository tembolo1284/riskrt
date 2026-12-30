use super::*;
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
    instrument::{DecimalIncrement, InstrumentSpec},
    venue::{ExecutionEnvironment, ExecutionScope, ScopedClientOrderId, VenueId},
};
use pauli_planck::{CancelClaims, PlanckAdapter, ReportCursor, SymbolBinding};
use pauli_submit::venue::{VenueClientOrderId, VenueOrder, VenueProduct};
use riskrt_crypto::{Asset, LinearInstrumentId};
use std::num::{NonZeroU16, NonZeroU64};

// The managed history in Lab::inputs, on a disposable local fixture.
pub const VENUE: planck_wire::VenueId = planck_wire::VenueId {
    history_high: 0,
    history_low: 1,
    generation: 1,
};

pub struct Lab {
    pub hedge: Option<Role>,
    pub risk: common::Lab,
    pub source: common::Temp,
    pub cfg: Config,
    pub r: Request,
    pub route: Route,
}

impl Lab {
    pub fn new() -> Self {
        let risk = common::Lab::new();
        let now = riskrt_planck::gate::unix_millis().unwrap() / 1000;
        let (cfg, r, route) = Self::inputs(risk.cp.clone(), now);
        let lab = Self {
            hedge: None,
            risk,
            source: common::Temp::new(),
            cfg,
            r,
            route,
        };
        fs::create_dir(&lab.source.0).unwrap();
        for role in [Spot, Linear] {
            lab.register(role)
        }
        lab
    }
    pub fn inputs(
        cp: riskrt_crypto::collateral::durable::Checkpoint,
        now: u64,
    ) -> (Config, Request, Route) {
        let (mut cfg, mut r, t, _) = seed::fixture(cp);
        let o = &mut cfg.opening;
        let scope = ExecutionScope::new(
            VenueId::Planck,
            ExecutionEnvironment::Paper,
            "managed-v1-00000000000000000000000000000001",
            &o.scope.account_id,
            &o.scope.portfolio_id,
        )
        .unwrap();
        o.scope = riskrt_planck::risk_scope(&scope).unwrap();
        r.package.scope = o.scope.clone();
        let delta = now - t;
        r.proposed_at = now;
        r.requested_expires_at = now + 20;
        o.plan.start_at += delta;
        o.plan.end_at += delta;
        o.plan.financing.get_mut(&Asset::Btc).unwrap().observed_at = now;
        o.snapshot.observed_at = now;
        o.snapshot
            .spot
            .get_mut(&Asset::Btc)
            .unwrap()
            .mark_observed_at = now;
        o.universe.max_age_seconds = 30;
        let old = &r.package.change.instrument_id;
        let id = LinearInstrumentId::new(&o.scope.venue, "BTC-PERP");
        let mut spec = o.universe.linear.remove(old).unwrap();
        spec.instrument_id = id.clone();
        o.universe.linear.insert(id.clone(), spec);
        let mut holding = o.snapshot.linear.remove(old).unwrap();
        holding.mark.observed_at = now;
        holding.position.instrument_id = id.clone();
        holding.mark.instrument_id = id.clone();
        o.snapshot.linear.insert(id.clone(), holding);
        let mut f = o.plan.funding.remove(old).unwrap();
        f.first_at += delta;
        f.observed_at = now;
        o.plan.funding.insert(id.clone(), f);
        let rate = o.rates.remove(old).unwrap();
        o.rates.insert(id.clone(), rate);
        for s in &mut o.scenarios {
            let n = s.linear_bps.remove(old).unwrap();
            s.linear_bps.insert(id.clone(), n);
        }
        r.package.change.instrument_id = id;
        r.spot.post_only = false;
        r.linear.post_only = false;
        r.spot.client_order_id = client_id(&r, Spot);
        r.linear.client_order_id = client_id(&r, Linear);
        let channel = |client, symbol| Channel {
            client: NonZeroU16::new(client).unwrap(),
            symbol: NonZeroU16::new(symbol).unwrap(),
        };
        let route = Route {
            scope,
            epoch: NonZeroU64::new(100).unwrap(),
            spot: channel(7, 3),
            linear: channel(8, 4),
        };
        (cfg, r, route)
    }

    pub fn primary(&self) -> &Path {
        &self.risk.primary.0
    }
    pub fn desk(&self) -> Desk {
        Desk::new(
            self.cfg.clone(),
            self.route.clone(),
            self.r.clone(),
            &self.source.0,
        )
        .unwrap()
    }
    pub fn dir(&self, role: Role) -> PathBuf {
        if self.hedge == Some(role) {
            return self.source.0.join("hedge");
        }
        self.source
            .0
            .join(if role == Spot { "spot" } else { "linear" })
    }
    pub fn ids(&self, role: Role) -> ClientIds {
        ClientIds::recover(
            &self.dir(role).join("ids.journal"),
            self.route.scope.clone(),
            if role == Spot {
                self.route.spot
            } else {
                self.route.linear
            }
            .client,
        )
        .unwrap()
    }

    pub fn register(&self, role: Role) {
        let dir = self.dir(role);
        fs::create_dir(&dir).unwrap();
        let scope = &self.route.scope;
        let (ch, name, scale, leg, side, qty, ticks) = if role == Spot {
            (
                self.route.spot,
                "BTC-USD",
                8,
                &self.r.spot,
                Side::Buy,
                1_000_000,
                9_000_000,
            )
        } else {
            (
                self.route.linear,
                "BTC-PERP",
                2,
                &self.r.linear,
                Side::Sell,
                1,
                9_100_000,
            )
        };
        let mut ids =
            ClientIds::create(&dir.join("ids.journal"), scope.clone(), ch.client).unwrap();
        let one = NonZeroU64::MIN;
        let cp = ReportCursor::from_login(
            &ids,
            None,
            planck_wire::LoginAccepted {
                session_id: ch.client.get(),
                epoch: self.route.epoch.get(),
                next_report: 1,
                live_from: 1,
                last_client_order_id: 0,
                idle_timeout_ms: 0,
                venue: VENUE,
            },
        )
        .unwrap()
        .checkpoint()
        .clone();
        let reports = ReportJournal::create(&dir.join("reports.journal"), &ids, &cp).unwrap();
        let mut orders =
            OrderRegistry::create(&dir.join("orders.journal"), &ids, &reports).unwrap();
        let claims = PaperClaims::create(&dir.join("claims.journal"), &orders, &reports).unwrap();
        CancelClaims::create(&dir.join("cancels.journal"), &claims, &orders, &reports).unwrap();
        let id = ClientOrderId::new(&leg.client_order_id).unwrap();
        let wire = ids
            .allocate(&ScopedClientOrderId::new(scope.clone(), id.clone()))
            .unwrap();
        let inc = |s| DecimalIncrement::new(one, s).unwrap();
        let spec = InstrumentSpec::new(
            InstrumentId::new(name).unwrap(),
            name,
            inc(scale),
            inc(2),
            Quantity::new(1).unwrap(),
        )
        .unwrap();
        let order = NewOrder::new(
            id,
            spec.id().clone(),
            side,
            Quantity::new(qty).unwrap(),
            OrderKind::Limit {
                price: PriceTicks::new(ticks).unwrap(),
            },
            TimeInForce::Day,
        );
        let symbol = ch.symbol.get();
        let adapter = PlanckAdapter::new(
            scope.clone(),
            vec![SymbolBinding::new(symbol, spec.clone(), one)],
        )
        .unwrap();
        let request = VenueOrder::new(
            scope.clone(),
            order,
            spec,
            one,
            VenueProduct::PlanckSymbol(symbol),
            VenueClientOrderId::Planck(wire),
            false,
        )
        .unwrap();
        assert_eq!(
            orders.register(&ids, &reports, &adapter, &request).unwrap(),
            1
        );
    }
}
