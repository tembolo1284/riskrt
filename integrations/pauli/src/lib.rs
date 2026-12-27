//! Offline integration between riskrt and Pauli.
//!
//! The adapter translates immutable Pauli order intents into
//! riskrt's normalized risk representation.
//!
//! Both stateless and stateful offline integration paths
//! are available.
//!
//! Neither path provides authenticated live execution authority.

#![forbid(unsafe_code)]

pub mod desk;
pub mod durable;
pub mod stateful;

use std::error::Error;
use std::fmt;

use pauli_core::{ClientOrderId, OrderKind, Side as PauliSide, TimeInForce};

use pauli_intent::IntentError;
use pauli_intent::approval::RiskApproval;
use pauli_intent::intent::OrderIntent;

use riskrt_crypto::approval::MAX_APPROVAL_LIFETIME_SECONDS;

use riskrt_crypto::{
    Assessment, Asset, Policy, Reject, Side, Snapshot, SpotOrder, Units, assess_spot,
};

/// Explicit classification supplied by the offline orchestrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewPurpose {
    StandaloneSpot,
    MultiLeg,
}

/// Trusted offline review context.
///
/// Proposal and leg identifiers must be established independently
/// by the orchestrator.
#[derive(Debug, Clone, Copy)]
pub struct ReviewContext<'a> {
    pub purpose: ReviewPurpose,

    pub proposal_id: &'a str,

    pub leg_id: &'a str,

    /// Exclusive proposal validity deadline in Unix seconds.
    pub valid_until: u64,

    /// Maximum requested approval lifetime.
    pub approval_ttl_seconds: u64,
}

#[derive(Debug)]
pub enum ReviewError {
    UnsupportedPurpose,
    UnsupportedInstruction,
    UnsupportedProduct,
    UnsupportedDestination,
    WrongIntentIdentity,
    ExpiredProposal,
    InvalidApprovalLifetime,
    ArithmeticOverflow,
    RiskRejected(Reject),
    Pauli(IntentError),
}

impl fmt::Display for ReviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedPurpose => {
                f.write_str("standalone spot review does not support multi-leg proposals")
            }

            Self::UnsupportedInstruction => {
                f.write_str("only post-only GTC limit orders are supported")
            }

            Self::UnsupportedProduct => f.write_str("unsupported USD spot product"),

            Self::UnsupportedDestination => f.write_str("unsupported execution destination"),

            Self::WrongIntentIdentity => {
                f.write_str("intent does not match the expected proposal and leg")
            }

            Self::ExpiredProposal => f.write_str("proposal validity has expired"),

            Self::InvalidApprovalLifetime => f.write_str("invalid requested approval lifetime"),

            Self::ArithmeticOverflow => f.write_str("approval timestamp arithmetic overflow"),

            Self::RiskRejected(reason) => {
                write!(f, "risk assessment rejected: {reason}")
            }

            Self::Pauli(error) => {
                write!(f, "Pauli approval error: {error}")
            }
        }
    }
}

impl Error for ReviewError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::RiskRejected(error) => Some(error),
            Self::Pauli(error) => Some(error),
            _ => None,
        }
    }
}

impl From<Reject> for ReviewError {
    fn from(value: Reject) -> Self {
        Self::RiskRejected(value)
    }
}

impl From<IntentError> for ReviewError {
    fn from(value: IntentError) -> Self {
        Self::Pauli(value)
    }
}

/// Stateless offline assessment and approval.
#[derive(Debug, Clone)]
pub struct OfflineApproval {
    assessment: Assessment,
    approval: RiskApproval,
}

impl OfflineApproval {
    pub fn assessment(&self) -> &Assessment {
        &self.assessment
    }

    pub fn approval(&self) -> &RiskApproval {
        &self.approval
    }

    pub fn expires_at(&self) -> u64 {
        self.approval.expires_at()
    }
}

fn resolve_asset(product: &str) -> Result<Asset, ReviewError> {
    match product {
        "BTC-USD" => Ok(Asset::Btc),
        "ETH-USD" => Ok(Asset::Eth),
        "SOL-USD" => Ok(Asset::Sol),

        _ => Err(ReviewError::UnsupportedProduct),
    }
}

/// Validate the review context shared by both integration paths.
///
/// Returns the earlier of the requested approval expiry and
/// the proposal validity deadline.
pub(crate) fn validate_review_context(
    context: ReviewContext<'_>,
    intent: &OrderIntent,
    now: u64,
) -> Result<u64, ReviewError> {
    if context.purpose != ReviewPurpose::StandaloneSpot {
        return Err(ReviewError::UnsupportedPurpose);
    }

    if context.proposal_id != intent.identity().proposal_id().as_str()
        || context.leg_id != intent.identity().leg_id().as_str()
    {
        return Err(ReviewError::WrongIntentIdentity);
    }

    if now >= context.valid_until {
        return Err(ReviewError::ExpiredProposal);
    }

    if context.approval_ttl_seconds == 0
        || context.approval_ttl_seconds > MAX_APPROVAL_LIFETIME_SECONDS
    {
        return Err(ReviewError::InvalidApprovalLifetime);
    }

    let requested_expiry = now
        .checked_add(context.approval_ttl_seconds)
        .ok_or(ReviewError::ArithmeticOverflow)?;

    Ok(requested_expiry.min(context.valid_until))
}

/// Normalize economic fields directly from the immutable
/// Pauli order intent.
pub fn normalize_intent(intent: &OrderIntent) -> Result<SpotOrder, ReviewError> {
    if intent.destination() != "coinbase-spot" {
        return Err(ReviewError::UnsupportedDestination);
    }

    let order = intent.order();
    let instrument = intent.instrument();

    if order.time_in_force() != TimeInForce::GoodTillCancelled {
        return Err(ReviewError::UnsupportedInstruction);
    }

    if !intent.post_only() {
        return Err(ReviewError::UnsupportedInstruction);
    }

    let price = match order.kind() {
        OrderKind::Limit { price } => price,

        OrderKind::Market => {
            return Err(ReviewError::UnsupportedInstruction);
        }
    };

    let asset = resolve_asset(instrument.destination_symbol())?;

    let quantity_increment = instrument.quantity_increment();

    let price_increment = instrument.price_increment();

    let units = Units {
        quantity_atoms: quantity_increment.atoms(),
        quantity_scale: quantity_increment.scale(),
        price_atoms: price_increment.atoms(),
        price_scale: price_increment.scale(),
    };

    let side = match order.side() {
        PauliSide::Buy => Side::Buy,
        PauliSide::Sell => Side::Sell,
    };

    Ok(SpotOrder {
        portfolio_id: intent.identity().portfolio_id().to_owned(),

        asset,
        side,
        units,

        lots: order.quantity().lots(),

        limit_ticks: price.ticks(),
    })
}

/// Original stateless offline approval path.
///
/// This remains available for contract testing, but does not
/// provide reservation or single-use consumption enforcement.
pub fn review_offline(
    policy: &Policy,
    snapshot: &Snapshot,
    context: ReviewContext<'_>,
    intent: &OrderIntent,
    approval_id: ClientOrderId,
    now: u64,
) -> Result<OfflineApproval, ReviewError> {
    let requested_expiry = validate_review_context(context, intent, now)?;

    let normalized = normalize_intent(intent)?;

    let assessment = assess_spot(policy, snapshot, &normalized, now)?;

    let expires_at = requested_expiry.min(assessment.valid_until);

    if expires_at <= now {
        return Err(ReviewError::InvalidApprovalLifetime);
    }

    let approval =
        RiskApproval::from_trusted_service(approval_id, intent.fingerprint(), now, expires_at)?;

    approval.validate(intent, now)?;

    Ok(OfflineApproval {
        assessment,
        approval,
    })
}
