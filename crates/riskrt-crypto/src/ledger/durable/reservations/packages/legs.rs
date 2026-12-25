//! Consumption records are historical evidence. They never authorize transport.
use super::{Approval, Leg};
use crate::{Asset, LedgerScope, LinearInstrumentId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Spot,
    Linear,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Product {
    Spot(Asset),
    Linear(LinearInstrumentId),
}

/// Compare these normalized terms against the independent paper order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instruction {
    pub approval_id: (u128, u64),
    pub proposal_digest: [u8; 32],
    pub scope: LedgerScope,
    pub role: Role,
    pub product: Product,
    /// Positive means buy. Units are spot lots or linear contracts.
    pub signed_quantity: i64,
    pub limit_ticks: u64,
    pub leg: Leg,
}

impl Approval {
    pub fn instruction(&self, role: Role) -> Instruction {
        let r = self.request();
        let p = &r.package;
        let c = &p.change;
        let (product, signed_quantity, limit_ticks, leg) = match role {
            Role::Spot => (
                Product::Spot(c.asset),
                c.spot_lots_delta,
                p.spot_limit_ticks,
                r.spot.clone(),
            ),
            Role::Linear => (
                Product::Linear(c.instrument_id.clone()),
                c.contracts_delta,
                r.linear_limit_ticks,
                r.linear.clone(),
            ),
        };
        Instruction {
            approval_id: self.id(),
            proposal_digest: r.proposal_digest,
            scope: p.scope.clone(),
            role,
            product,
            signed_quantity,
            limit_ticks,
            leg,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Consumption {
    pub(super) approval: Approval,
    pub instruction: Instruction,
    pub attempt_id: String,
    pub sequence: u64,
    pub at: u64,
}

impl Consumption {
    pub fn approval(&self) -> &Approval {
        &self.approval
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Acceptance {
    pub consumption_id: (u128, u64),
    pub reference: String,
    pub sequence: u64,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegRecord {
    pub consumption: Consumption,
    /// None means unresolved. Preserve all holds and block the other leg.
    pub acceptance: Option<Acceptance>,
}

/// Sequence and time cover every durable event including approvals and holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub sequence: u64,
    pub at: u64,
    pub spot: Option<LegRecord>,
    pub linear: Option<LegRecord>,
}

impl Progress {
    pub(super) fn new(at: u64) -> Self {
        Self {
            sequence: 0,
            at,
            spot: None,
            linear: None,
        }
    }
    pub fn record(&self, role: Role) -> Option<&LegRecord> {
        match role {
            Role::Spot => self.spot.as_ref(),
            Role::Linear => self.linear.as_ref(),
        }
    }
    pub fn pending(&self) -> Option<&Consumption> {
        self.records()
            .find(|x| x.acceptance.is_none())
            .map(|x| &x.consumption)
    }
    pub(super) fn records(&self) -> impl Iterator<Item = &LegRecord> {
        self.spot.iter().chain(&self.linear)
    }
    pub(super) fn used(&self) -> bool {
        self.spot.is_some() || self.linear.is_some()
    }
}
