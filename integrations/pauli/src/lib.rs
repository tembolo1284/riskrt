//! Offline integration between riskrt and Pauli.
//!
//! The adapter translates an immutable Pauli spot intent into
//! riskrt's normalized risk representation.
//!
//! A Pauli RiskApproval is constructed only after the exact
//! intent passes the configured risk assessment.
//!
//! IMPORTANT:
//!
//! This is an offline integration contract. It does not provide:
//!
//! - Authentication.
//! - Durable approval issuance.
//! - Balance reservations.
//! - Approval consumption or replay protection.
//! - Multi-leg execution authorization.
//! - Live order submission.

#![forbid(unsafe_code)]

use std::error::Error;
use std::fmt;

use pauli_core::{
    ClientOrderId,
    OrderKind,
    Side as PauliSide,
    TimeInForce,
};

use pauli_intent::IntentError;
use pauli_intent::approval::RiskApproval;
use pauli_intent::intent::OrderIntent;

use riskrt_crypto::{
    Asset,
    Assessment,
    Policy,
    Reject,
    Side,
    Snapshot,
    SpotOrder,
    Units,
    assess_spot,
};

const MAX_APPROVAL_TTL_SECONDS: u64 = 300;

/// Explicit classification supplied by the offline orchestrator.
///
/// A multi-leg proposal must never pass through the standalone
/// spot approval path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewPurpose {
    StandaloneSpot,
    MultiLeg,
}

/// Trusted offline review context.
///
/// These identifiers must come from the orchestrator's independently
/// established review context, not merely be echoed from an
/// untrusted incoming order request.
#[derive(Debug, Clone, Copy)]
pub struct ReviewContext<'a> {
    pub purpose: ReviewPurpose,

    pub proposal_id: &'a str,

    pub leg_id: &'a str,

    /// Exclusive proposal validity deadline, in Unix seconds.
    pub valid_until: u64,

    /// Maximum requested approval lifetime.
    pub approval_ttl_seconds: u64,
}

/// Integration-level rejection reasons.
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
                f.write_str(
                    "standalone spot review does not support multi-leg proposals",
                )
            }

            Self::UnsupportedInstruction => {
                f.write_str(
                    "only post-only GTC limit orders are supported",
                )
            }

            Self::UnsupportedProduct => {
                f.write_str("unsupported USD spot product")
            }

            Self::UnsupportedDestination => {
                f.write_str("unsupported execution destination")
            }

            Self::WrongIntentIdentity => {
                f.write_str(
                    "intent does not match the expected proposal and leg",
                )
            }

            Self::ExpiredProposal => {
                f.write_str("proposal validity has expired")
            }

            Self::InvalidApprovalLifetime => {
                f.write_str("invalid requested approval lifetime")
            }

            Self::ArithmeticOverflow => {
                f.write_str("approval timestamp arithmetic overflow")
            }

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

/// Combined risk assessment and exact-intent approval.
///
/// The approval is suitable only for offline integration tests
/// until a trusted service boundary and approval lifecycle
/// have been implemented.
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

/// Resolve only explicitly supported spot products.
fn resolve_asset(product: &str) -> Result<Asset, ReviewError> {
    match product {
        "BTC-USD" => Ok(Asset::Btc),
        "ETH-USD" => Ok(Asset::Eth),
        "SOL-USD" => Ok(Asset::Sol),

        _ => Err(ReviewError::UnsupportedProduct),
    }
}

/// Normalize a Pauli intent without recreating its economic fields
/// from unrelated caller-supplied values.
///
/// Quantity, price, units, portfolio and side are extracted directly
/// from the immutable intent that will later be fingerprint-bound.
pub fn normalize_intent(
    intent: &OrderIntent,
) -> Result<SpotOrder, ReviewError> {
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

    let asset = resolve_asset(
        instrument.destination_symbol(),
    )?;

    let quantity_increment =
        instrument.quantity_increment();

    let price_increment =
        instrument.price_increment();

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
        portfolio_id: intent
            .identity()
            .portfolio_id()
            .to_owned(),

        asset,
        side,
        units,

        lots: order.quantity().lots(),

        limit_ticks: price.ticks(),
    })
}

/// Review a standalone Pauli spot intent and construct an
/// exact-fingerprint offline approval.
///
/// The approval expires at the earliest of:
///
/// - The requested approval lifetime.
/// - The proposal validity deadline.
/// - The risk assessment evidence deadline.
///
/// No approval is constructed for rejected orders.
pub fn review_offline(
    policy: &Policy,
    snapshot: &Snapshot,
    context: ReviewContext<'_>,
    intent: &OrderIntent,
    approval_id: ClientOrderId,
    now: u64,
) -> Result<OfflineApproval, ReviewError> {
    // ------------------------------------------------------------
    // 1. Reject unsupported proposal classifications.
    // ------------------------------------------------------------

    if context.purpose != ReviewPurpose::StandaloneSpot {
        return Err(ReviewError::UnsupportedPurpose);
    }

    // ------------------------------------------------------------
    // 2. Bind the independently established review context.
    // ------------------------------------------------------------

    if context.proposal_id
        != intent.identity().proposal_id().as_str()
        || context.leg_id
            != intent.identity().leg_id().as_str()
    {
        return Err(ReviewError::WrongIntentIdentity);
    }

    if now >= context.valid_until {
        return Err(ReviewError::ExpiredProposal);
    }

    // ------------------------------------------------------------
    // 3. Validate the requested approval lifetime.
    // ------------------------------------------------------------

    if context.approval_ttl_seconds == 0
        || context.approval_ttl_seconds
            > MAX_APPROVAL_TTL_SECONDS
    {
        return Err(ReviewError::InvalidApprovalLifetime);
    }

    let requested_expiry = now
        .checked_add(context.approval_ttl_seconds)
        .ok_or(ReviewError::ArithmeticOverflow)?;

    // ------------------------------------------------------------
    // 4. Normalize the exact Pauli order intent.
    // ------------------------------------------------------------

    let normalized = normalize_intent(intent)?;

    // ------------------------------------------------------------
    // 5. Obtain riskrt's independent assessment.
    // ------------------------------------------------------------

    let assessment = assess_spot(
        policy,
        snapshot,
        &normalized,
        now,
    )?;

    // ------------------------------------------------------------
    // 6. Enforce the earliest validity deadline.
    // ------------------------------------------------------------

    let expires_at = requested_expiry
        .min(context.valid_until)
        .min(assessment.valid_until);

    if expires_at <= now {
        return Err(ReviewError::InvalidApprovalLifetime);
    }

    // ------------------------------------------------------------
    // 7. Bind approval to the original immutable Pauli intent.
    // ------------------------------------------------------------

    let approval = RiskApproval::from_trusted_service(
        approval_id,
        intent.fingerprint(),
        now,
        expires_at,
    )?;

    // Verify the constructed approval matches the exact intent.
    approval.validate(intent, now)?;

    Ok(OfflineApproval {
        assessment,
        approval,
    })
}
