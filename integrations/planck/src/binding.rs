//! Exact translation of durable Planck order bindings.

use pauli_core::{OrderKind, Side as PauliSide, TimeInForce};

use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, VenueId};

use pauli_planck::{OrderBinding, ReconciledBook, ReportCheckpoint};

use riskrt_crypto::{Asset, Side, Units};

use riskrt_crypto::ledger::{LedgerEnvironment, LedgerOrder, LedgerScope};

use riskrt_crypto::ledger::durable::paper::PaperIntent;

use sha2::{Digest, Sha256};

use crate::IntegrationError as Error;

type Result<T> = std::result::Result<T, Error>;

/// Explicit mapping from the report timestamp domain
/// into riskrt Unix seconds.
///
/// The caller must independently establish the clock
/// domain and anchor. The adapter does not guess whether
/// venue timestamps represent nanoseconds, milliseconds,
/// or another unit.
///
/// A changed clock mapping changes the order fingerprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportClock {
    pub venue_origin: u64,

    pub unix_origin_seconds: u64,

    pub ticks_per_second: u64,
}

impl ReportClock {
    pub fn validate(self) -> Result<()> {
        if self.unix_origin_seconds == 0 || self.ticks_per_second == 0 {
            return Err(Error::InvalidClock);
        }

        Ok(())
    }

    pub fn unix_seconds(self, timestamp: u64) -> Result<u64> {
        self.validate()?;

        if timestamp == 0 {
            return Err(Error::InvalidClock);
        }

        let elapsed = timestamp
            .checked_sub(self.venue_origin)
            .ok_or(Error::InvalidClock)?;

        self.unix_origin_seconds
            .checked_add(elapsed / self.ticks_per_second)
            .ok_or(Error::ArithmeticOverflow)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderCorrelation {
    pub approval_id: String,

    pub proposal_id: String,

    pub leg_id: String,

    pub requested_expires_at: u64,

    pub max_fee_usd_atoms: u128,

    pub clock: ReportClock,
}

fn valid_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.bytes().all(|byte| byte.is_ascii_graphic())
}

/// Preserve the Planck instance identity in the
/// riskrt venue identifier.
///
/// Different Planck instances must not accidentally
/// share a portfolio journal.
pub fn risk_scope(scope: &ExecutionScope) -> Result<LedgerScope> {
    if scope.venue() != VenueId::Planck || scope.environment() != ExecutionEnvironment::Paper {
        return Err(Error::InvalidScope);
    }

    let result = LedgerScope {
        environment: LedgerEnvironment::Paper,

        venue: format!("planck:{}", scope.instance_id(),),

        account_id: scope.account_id().to_owned(),

        portfolio_id: scope.portfolio_id().to_owned(),
    };

    if !result.is_valid() {
        return Err(Error::InvalidScope);
    }

    Ok(result)
}

fn resolve_asset(binding: &OrderBinding) -> Result<Asset> {
    match binding.spec().destination_symbol() {
        "BTC-USD" => Ok(Asset::Btc),

        "ETH-USD" => Ok(Asset::Eth),

        "SOL-USD" => Ok(Asset::Sol),

        _ => Err(Error::UnsupportedProduct),
    }
}

fn instrument_units(binding: &OrderBinding) -> Units {
    let quantity = binding.spec().quantity_increment();

    let price = binding.spec().price_increment();

    Units {
        quantity_atoms: quantity.atoms(),

        quantity_scale: quantity.scale(),

        price_atoms: price.atoms(),

        price_scale: price.scale(),
    }
}

fn hash_field(hasher: &mut Sha256, value: &[u8]) {
    // Length-prefix all variable-sized fields.
    hasher.update((value.len() as u64).to_le_bytes());

    hasher.update(value);
}

fn fingerprint(
    binding: &OrderBinding,
    checkpoint: &ReportCheckpoint,
    intent: &PaperIntent,
    clock: ReportClock,
) -> String {
    let mut hasher = Sha256::new();

    hasher.update(b"riskrt-pauli-planck-binding-v1\n");

    let order = &intent.order;

    for value in [
        order.scope.venue.as_str(),
        order.scope.account_id.as_str(),
        order.scope.portfolio_id.as_str(),
        order.approval_id.as_str(),
        order.client_order_id.as_str(),
        intent.proposal_id.as_str(),
        intent.leg_id.as_str(),
        binding.spec().id().as_str(),
        binding.spec().destination_symbol(),
    ] {
        hash_field(&mut hasher, value.as_bytes());
    }

    hasher.update(checkpoint.client_id().get().to_le_bytes());

    hasher.update(checkpoint.epoch().get().to_le_bytes());

    hasher.update(binding.first_report().to_le_bytes());

    hasher.update(binding.spec_version().get().to_le_bytes());

    hasher.update(binding.spec().minimum_quantity().lots().to_le_bytes());

    let units = order.units;

    hasher.update(units.quantity_atoms.to_le_bytes());

    hasher.update(units.quantity_scale.to_le_bytes());

    hasher.update(units.price_atoms.to_le_bytes());

    hasher.update(units.price_scale.to_le_bytes());

    hash_field(&mut hasher, &binding.wire().to_bytes());

    hasher.update(order.max_fee_usd_atoms.to_le_bytes());

    hasher.update(intent.requested_expires_at.to_le_bytes());

    hasher.update(clock.venue_origin.to_le_bytes());

    hasher.update(clock.unix_origin_seconds.to_le_bytes());

    hasher.update(clock.ticks_per_second.to_le_bytes());

    // v1 deliberately models zero actual execution fees.
    hasher.update(b"paper-zero-fees-v1");

    format!("{:x}", hasher.finalize())
}

/// Normalize an already durably registered Pauli order.
///
/// This function does not issue an approval or send
/// an order to the matching engine.
pub fn bind_intent(
    book: &ReconciledBook,
    wire_client_id: u64,
    correlation: OrderCorrelation,
) -> Result<PaperIntent> {
    correlation.clock.validate()?;

    if !valid_id(&correlation.approval_id)
        || !valid_id(&correlation.proposal_id)
        || !valid_id(&correlation.leg_id)
        || correlation.requested_expires_at == 0
    {
        return Err(Error::InvalidIdentity);
    }

    let reconciled = book.get(wire_client_id).ok_or(Error::UnknownOrder)?;

    let binding = reconciled.binding();

    let checkpoint = book.checkpoint();

    if binding.key().scope() != checkpoint.scope()
        || binding.wire().client_order_id != wire_client_id
    {
        return Err(Error::InvalidScope);
    }

    let scope = risk_scope(checkpoint.scope())?;

    let pauli_order = binding.order();

    if pauli_order.time_in_force() != TimeInForce::Day {
        return Err(Error::UnsupportedInstruction);
    }

    let OrderKind::Limit { price } = pauli_order.kind() else {
        return Err(Error::UnsupportedInstruction);
    };

    let asset = resolve_asset(binding)?;

    let side = match pauli_order.side() {
        PauliSide::Buy => Side::Buy,

        PauliSide::Sell => Side::Sell,
    };

    let units = instrument_units(binding);

    let mut intent = PaperIntent {
        order: LedgerOrder {
            scope,

            approval_id: correlation.approval_id,

            client_order_id: pauli_order.client_order_id().as_str().to_owned(),

            fingerprint: String::new(),

            asset,

            side,

            units,

            lots: pauli_order.quantity().lots(),

            limit_ticks: price.ticks(),

            max_fee_usd_atoms: correlation.max_fee_usd_atoms,
        },

        proposal_id: correlation.proposal_id,

        leg_id: correlation.leg_id,

        requested_expires_at: correlation.requested_expires_at,
    };

    intent.order.fingerprint = fingerprint(binding, checkpoint, &intent, correlation.clock);

    if !intent.order.valid_identity() {
        return Err(Error::InvalidIdentity);
    }

    Ok(intent)
}

/// Reconstruct the original binding from durable Pauli
/// history and compare the entire admitted intent.
///
/// The current report cursor may advance, but the
/// original registration and session identities must
/// remain unchanged.
pub fn verify_intent(
    book: &ReconciledBook,
    wire_client_id: u64,
    expected: &PaperIntent,
    clock: ReportClock,
) -> Result<()> {
    let correlation = OrderCorrelation {
        approval_id: expected.order.approval_id.clone(),

        proposal_id: expected.proposal_id.clone(),

        leg_id: expected.leg_id.clone(),

        requested_expires_at: expected.requested_expires_at,

        max_fee_usd_atoms: expected.order.max_fee_usd_atoms,

        clock,
    };

    let reconstructed = bind_intent(book, wire_client_id, correlation)?;

    if reconstructed != *expected {
        return Err(Error::IntentMismatch);
    }

    Ok(())
}
