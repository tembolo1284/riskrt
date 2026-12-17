//! Crypto spot risk reservations.
//!
//! Reservations record the cash, inventory and projected exposure
//! associated with an approved order.
//!
//! The initial registry supports one active reservation per
//! portfolio. It does not yet aggregate multiple simultaneous
//! working-order reservations.

use crate::{Assessment, Asset, Side, SpotOrder};

/// Resources committed to an approved spot order.
///
/// Amounts are calculated from the successful risk assessment,
/// rather than independently supplied by the execution caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reservation {
    asset: Asset,

    /// USD required for a purchase, including the fee buffer.
    reserved_usd_cents: u128,

    /// Base lots reserved for an inventory sale.
    reserved_sell_lots: u64,

    /// Potential additional base inventory from a buy order.
    pending_buy_lots: u64,

    /// Projected position exposure following complete execution.
    projected_position_cents: u128,

    /// Projected aggregate portfolio exposure.
    projected_gross_cents: u128,
}

impl Reservation {
    pub(crate) fn from_assessment(order: &SpotOrder, assessment: &Assessment) -> Self {
        let (reserved_usd_cents, reserved_sell_lots, pending_buy_lots) = match order.side {
            Side::Buy => (assessment.required_usd_cents, 0, order.lots),

            Side::Sell => (0, order.lots, 0),
        };

        Self {
            asset: order.asset,

            reserved_usd_cents,

            reserved_sell_lots,

            pending_buy_lots,

            projected_position_cents: assessment.projected_position_cents,

            projected_gross_cents: assessment.projected_gross_cents,
        }
    }

    pub const fn asset(&self) -> Asset {
        self.asset
    }

    pub const fn reserved_usd_cents(&self) -> u128 {
        self.reserved_usd_cents
    }

    pub const fn reserved_sell_lots(&self) -> u64 {
        self.reserved_sell_lots
    }

    pub const fn pending_buy_lots(&self) -> u64 {
        self.pending_buy_lots
    }

    pub const fn projected_position_cents(&self) -> u128 {
        self.projected_position_cents
    }

    pub const fn projected_gross_cents(&self) -> u128 {
        self.projected_gross_cents
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Units;

    fn order(side: Side) -> SpotOrder {
        SpotOrder {
            portfolio_id: "test-portfolio".to_owned(),

            asset: Asset::Btc,

            side,

            units: Units {
                quantity_atoms: 1,
                quantity_scale: 8,
                price_atoms: 1,
                price_scale: 2,
            },

            lots: 10_000,

            limit_ticks: 9_000_000,
        }
    }

    fn assessment(side: Side) -> Assessment {
        let required_usd_cents = match side {
            Side::Buy => 909,
            Side::Sell => 0,
        };

        let projected_position_lots = match side {
            Side::Buy => 10_000,
            Side::Sell => 0,
        };

        let projected_position_cents = match side {
            Side::Buy => 900,
            Side::Sell => 0,
        };

        Assessment {
            policy_version: 1,

            snapshot_version: 1,

            assessed_at: 1_000,

            valid_until: 1_005,

            limit_notional_cents: 900,

            conservative_order_cents: 900,

            required_usd_cents,

            projected_position_lots,

            projected_position_cents,

            projected_gross_cents: projected_position_cents,
        }
    }

    #[test]
    fn buy_reserves_cash_and_pending_inventory() {
        let reservation = Reservation::from_assessment(&order(Side::Buy), &assessment(Side::Buy));

        assert_eq!(reservation.asset(), Asset::Btc);

        assert_eq!(reservation.reserved_usd_cents(), 909);

        assert_eq!(reservation.reserved_sell_lots(), 0);

        assert_eq!(reservation.pending_buy_lots(), 10_000);

        assert_eq!(reservation.projected_position_cents(), 900);

        assert_eq!(reservation.projected_gross_cents(), 900);
    }

    #[test]
    fn sell_reserves_available_inventory() {
        let reservation = Reservation::from_assessment(&order(Side::Sell), &assessment(Side::Sell));

        assert_eq!(reservation.asset(), Asset::Btc);

        assert_eq!(reservation.reserved_usd_cents(), 0);

        assert_eq!(reservation.reserved_sell_lots(), 10_000);

        assert_eq!(reservation.pending_buy_lots(), 0);

        assert_eq!(reservation.projected_gross_cents(), 0);
    }
}
