//! Ownership and recovery of one risk-controlled
//! paper execution portfolio.

use std::fs;
use std::net::SocketAddr;
use std::num::NonZeroU64;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use pauli_core::venue::ScopedClientOrderId;

use pauli_core::{ClientOrderId, NewOrder, OrderKind, PriceTicks, Quantity, TimeInForce};

use pauli_planck::{
    CancelClaims, ClientIds, OrderRegistry, PaperClaims, PlanckAdapter, PlanckError,
    ReportCheckpoint, ReportJournal, SymbolBinding, TcpSession,
};

use pauli_submit::venue::{VenueClientOrderId, VenueOrder, VenueProduct};

use planck_wire::{LoginRejectReason, VenueMessage};

use riskrt_crypto::ledger::durable::paper::{PaperAdmission, PaperCoordinator};

use riskrt_planck::{admit_registered, risk_scope};

use riskrt_planck::gate::unix_millis;

use super::input::invalid;

use super::model::{LabResult, PRICE_TICKS, Role, SYMBOL_ID, WIRE_ID, genesis, instrument, market};

const CONNECT_LIMIT: Duration = Duration::from_secs(5);

const IO_TIMEOUT: Duration = Duration::from_secs(5);

pub struct ClientStore {
    pub ids: ClientIds,

    pub registry: OrderRegistry,

    pub reports: ReportJournal,

    pub claims: PaperClaims,

    pub cancels: CancelClaims,

    pub paper: PaperCoordinator,
}

/// Retry only an explicitly refused login while
/// Planck retires an earlier connection.
///
/// Never retry order or cancellation transmission.
pub fn connect<'a>(
    address: SocketAddr,
    ids: &'a ClientIds,
    checkpoint: Option<&ReportCheckpoint>,
    token: u64,
) -> Result<TcpSession<'a>, PlanckError> {
    let deadline = Instant::now() + CONNECT_LIMIT;

    loop {
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .min(IO_TIMEOUT);

        if timeout.is_zero() {
            return Err(PlanckError::LoginRefused(
                LoginRejectReason::AlreadyLoggedIn,
            ));
        }

        match TcpSession::connect(address, ids, checkpoint, token, timeout) {
            Err(PlanckError::LoginRefused(LoginRejectReason::AlreadyLoggedIn)) => {
                let remaining = deadline.saturating_duration_since(Instant::now());

                thread::sleep(Duration::from_millis(25).min(remaining));
            }

            result => return result,
        }
    }
}

pub fn require_ready(session: &TcpSession<'_>, high_water: u64) -> LabResult<()> {
    if !session.is_open()
        || !session.replay_complete()
        || session.idle_timeout_ms() != 0
        || session.venue_high_water() != high_water
    {
        return Err(invalid("unexpected paper session state").into());
    }

    Ok(())
}

impl ClientStore {
    pub fn create(root: &Path, role: Role, address: SocketAddr, token: u64) -> LabResult<Self> {
        let directory = root.join(role.directory());

        // Refuse an existing experiment.
        fs::create_dir(&directory)?;

        let scope = role.scope(root)?;

        let ids = ClientIds::create(
            &directory.join("ids.journal"),
            scope.clone(),
            role.client_id(),
        )?;

        let checkpoint = {
            let mut session = connect(address, &ids, None, token)?;

            require_ready(&session, 0)?;

            let checkpoint = session.checkpoint().clone();

            session.close();

            checkpoint
        };

        let reports = ReportJournal::create(&directory.join("reports.journal"), &ids, &checkpoint)?;

        let registry = OrderRegistry::create(&directory.join("orders.journal"), &ids, &reports)?;

        let claims = PaperClaims::create(&directory.join("claims.journal"), &registry, &reports)?;

        let cancels = CancelClaims::create(
            &directory.join("cancels.journal"),
            &claims,
            &registry,
            &reports,
        )?;

        let paper =
            PaperCoordinator::create(directory.join("riskrt.paper"), genesis(&scope, role)?)?;

        Ok(Self {
            ids,
            registry,
            reports,
            claims,
            cancels,
            paper,
        })
    }

    pub fn recover(root: &Path, role: Role) -> LabResult<Self> {
        let directory = root.join(role.directory());

        if !fs::symlink_metadata(&directory)?.is_dir() {
            return Err(invalid("invalid recovered client directory").into());
        }

        for filename in [
            "ids.journal",
            "orders.journal",
            "reports.journal",
            "claims.journal",
            "cancels.journal",
            "riskrt.paper",
        ] {
            if !fs::symlink_metadata(directory.join(filename))?.is_file() {
                return Err(invalid("missing or invalid journal").into());
            }
        }

        let scope = role.scope(root)?;

        let ids = ClientIds::recover(
            &directory.join("ids.journal"),
            scope.clone(),
            role.client_id(),
        )?;

        let reports = ReportJournal::recover(&directory.join("reports.journal"), &ids)?;

        let registry = OrderRegistry::recover(&directory.join("orders.journal"), &ids, &reports)?;

        let claims = PaperClaims::recover(&directory.join("claims.journal"), &registry, &reports)?;

        let cancels = CancelClaims::recover(
            &directory.join("cancels.journal"),
            &claims,
            &registry,
            &reports,
        )?;

        let paper =
            PaperCoordinator::recover(directory.join("riskrt.paper"), &risk_scope(&scope)?)?;

        Ok(Self {
            ids,
            registry,
            reports,
            claims,
            cancels,
            paper,
        })
    }

    pub fn register(&mut self, role: Role) -> LabResult<()> {
        let scope = self.ids.scope().clone();

        let spec = instrument()?;

        let adapter = PlanckAdapter::new(
            scope.clone(),
            vec![SymbolBinding::new(SYMBOL_ID, spec.clone(), NonZeroU64::MIN)],
        )?;

        let client_id = ClientOrderId::new(role.client_order_id())?;

        let key = ScopedClientOrderId::new(scope.clone(), client_id.clone());

        let wire_id = self.ids.allocate(&key)?;

        if wire_id.get() != WIRE_ID {
            return Err(invalid("unexpected first wire client identifier").into());
        }

        let order = NewOrder::new(
            client_id,
            spec.id().clone(),
            role.side(),
            Quantity::new(role.lots())?,
            OrderKind::Limit {
                price: PriceTicks::new(u64::try_from(PRICE_TICKS)?)?,
            },
            TimeInForce::Day,
        );

        let request = VenueOrder::new(
            scope,
            order,
            spec,
            NonZeroU64::MIN,
            VenueProduct::PlanckSymbol(SYMBOL_ID),
            VenueClientOrderId::Planck(wire_id),
            false,
        )?;

        let registered = self
            .registry
            .register(&self.ids, &self.reports, &adapter, &request)?;

        if registered != WIRE_ID {
            return Err(invalid("registered wire identifier mismatch").into());
        }

        Ok(())
    }

    pub fn admit(&mut self, role: Role) -> LabResult<PaperAdmission> {
        let now = unix_millis()? / 1_000;

        let evidence = market(self.ids.scope(), now)?;

        Ok(admit_registered(
            &mut self.paper,
            &self.registry,
            &self.reports,
            WIRE_ID,
            role.correlation(now)?,
            evidence,
            now,
        )?)
    }

    pub fn messages(&self) -> Vec<VenueMessage> {
        self.reports
            .reports()
            .iter()
            .map(|report| report.message)
            .collect()
    }
}
