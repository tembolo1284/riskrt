//! Shared deterministic synthetic paper trading scenario.

use std::collections::BTreeMap;

use riskrt_crypto::approval::TerminalOutcome;

use riskrt_crypto::ledger::{
    LedgerEnvironment, LedgerFill, LedgerOrder, LedgerScope, LedgerTerminalEvidence,
    USD_ATOMS_PER_CENT, USD_ATOMS_PER_DOLLAR,
};

use riskrt_crypto::ledger::durable::LedgerGenesis;

use riskrt_crypto::ledger::durable::paper::{
    AdmissionCommand, MarketEvidence, MarketMark, PaperGenesis, PaperIntent,
};

use riskrt_crypto::{Asset, Policy, ProductLimits, Side, Units};

pub struct Scenario {
    pub genesis: PaperGenesis,

    pub command: AdmissionCommand,

    pub fill: LedgerFill,

    pub terminal: LedgerTerminalEvidence,
}

pub fn scenario() -> Scenario {
    let scope = LedgerScope {
        environment: LedgerEnvironment::Paper,

        venue: "planck-paper".to_owned(),

        account_id: "paper-account-1".to_owned(),

        portfolio_id: "paper-portfolio-1".to_owned(),
    };

    let units = Units {
        quantity_atoms: 1,

        quantity_scale: 8,

        price_atoms: 1,

        price_scale: 2,
    };

    let genesis = PaperGenesis {
        ledger: LedgerGenesis {
            scope: scope.clone(),

            cash_usd_atoms: 100 * USD_ATOMS_PER_DOLLAR,

            products: BTreeMap::from([(Asset::Btc, units)]),

            balances: BTreeMap::from([(Asset::Btc, 0)]),

            history_capacity: 64,
        },

        policy: Policy {
            enabled: true,

            version: 1,

            portfolio_id: scope.portfolio_id.clone(),

            max_age_seconds: 10,

            max_price_deviation_bps: 100,

            fee_buffer_bps: 100,

            max_gross_position_cents: 10_000,

            products: BTreeMap::from([(
                Asset::Btc,
                ProductLimits {
                    units,

                    max_order_lots: 100_000,

                    max_order_cents: 5_000,

                    max_position_cents: 10_000,
                },
            )]),
        },
    };

    let command = AdmissionCommand {
        intent: PaperIntent {
            order: LedgerOrder {
                scope: scope.clone(),

                approval_id: "approval-1".to_owned(),

                client_order_id: "order-1".to_owned(),

                fingerprint: "a".repeat(64),

                asset: Asset::Btc,

                side: Side::Buy,

                units,

                lots: 100_000,

                limit_ticks: 5_000_000,

                max_fee_usd_atoms: 50 * USD_ATOMS_PER_CENT,
            },

            proposal_id: "proposal-1".to_owned(),

            leg_id: "spot-leg".to_owned(),

            requested_expires_at: 1_050,
        },

        market: MarketEvidence {
            venue: scope.venue.clone(),

            sequence: 1,

            complete: true,

            marks: BTreeMap::from([(
                Asset::Btc,
                MarketMark {
                    units,

                    ticks: 5_000_000,

                    observed_at: 1_000,
                },
            )]),
        },

        now: 1_000,
    };

    let fill = LedgerFill {
        scope: scope.clone(),

        client_order_id: "order-1".to_owned(),

        fingerprint: "a".repeat(64),

        execution_id: "execution-1".to_owned(),

        asset: Asset::Btc,

        side: Side::Buy,

        units,

        lots: 40_000,

        fill_ticks: 5_000_000,

        quote_usd_atoms: 2_000 * USD_ATOMS_PER_CENT,

        fee_usd_atoms: 20 * USD_ATOMS_PER_CENT,

        executed_at: 1_002,
    };

    let terminal = LedgerTerminalEvidence {
        scope,

        client_order_id: "order-1".to_owned(),

        fingerprint: "a".repeat(64),

        terminal_id: "terminal-1".to_owned(),

        outcome: TerminalOutcome::Cancelled,

        cumulative_filled_lots: 40_000,

        cumulative_quote_usd_atoms: 2_000 * USD_ATOMS_PER_CENT,

        cumulative_fee_usd_atoms: 20 * USD_ATOMS_PER_CENT,

        terminal_at: 1_003,
    };

    Scenario {
        genesis,
        command,
        fill,
        terminal,
    }
}
