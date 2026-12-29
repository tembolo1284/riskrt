use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::model::{Authority, Binding};
use crate::validate::Validated;
use crate::{Error, Result, require};

const MAX_RECEIPTS: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Admission {
    pub schema: &'static str,
    pub sequence: usize,
    pub binding: Binding,

    pub receipt_body_sha256: String,
    pub receipt_sha256: String,

    pub new_orders: usize,
    pub reused_orders: usize,

    pub new_executions: usize,
    pub reused_executions: usize,

    pub new_filled_base_atoms: String,
    pub new_gross_quote_atoms: String,

    pub authority: Authority,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub schema: &'static str,
    pub binding: Binding,

    pub receipts: usize,
    pub unique_orders: usize,
    pub unique_executions: usize,

    pub unique_filled_base_atoms: String,
    pub unique_gross_quote_atoms: String,

    pub authority: Authority,
}

#[derive(Default)]
pub(crate) struct Index {
    receipts: HashMap<String, Admission>,
    orders: HashMap<String, String>,

    clients: HashSet<String>,
    venues: HashSet<String>,

    entries: HashSet<String>,
    trades: HashSet<String>,
    executions: HashSet<String>,

    total_base: u128,
    total_gross: u128,
}

pub(crate) struct Prepared {
    pub admission: Admission,
    total_base: u128,
    total_gross: u128,
}

fn add(a: u128, b: u128) -> Result<u128> {
    a.checked_add(b)
        .ok_or(Error::Invalid("registry total overflow"))
}

impl Index {
    pub fn existing(&self, v: &Validated) -> Result<Option<&Admission>> {
        let value = self.receipts.get(&v.receipt.body_sha256);

        if let Some(accepted) = value
            && accepted.receipt_sha256 != v.file_sha256
        {
            return Err(Error::Conflict("receipt body identity"));
        }

        Ok(value)
    }

    pub fn plan(&self, binding: &Binding, v: &Validated) -> Result<Prepared> {
        require(self.receipts.len() < MAX_RECEIPTS, "registry receipt limit")?;

        let mut admission = Admission {
            schema: "riskrt.execution-replay-admission.v1",
            sequence: self.receipts.len() + 1,
            binding: binding.clone(),

            receipt_body_sha256: v.receipt.body_sha256.clone(),
            receipt_sha256: v.file_sha256.clone(),

            new_orders: 0,
            reused_orders: 0,
            new_executions: 0,
            reused_executions: 0,

            new_filled_base_atoms: String::new(),
            new_gross_quote_atoms: String::new(),

            authority: Authority::default(),
        };

        let (mut base, mut gross) = (0_u128, 0_u128);

        for (order, fingerprint) in v.receipt.body.orders.iter().zip(&v.order_hashes) {
            if let Some(previous) = self.orders.get(&order.export_id) {
                if previous != fingerprint {
                    return Err(Error::Conflict("altered known export"));
                }

                admission.reused_orders += 1;
                admission.reused_executions += order.executions.len();

                continue;
            }

            if self.clients.contains(&order.client_order_id)
                || self.venues.contains(&order.venue_order_id)
            {
                return Err(Error::Conflict("reused order identity"));
            }

            for f in &order.executions {
                if self.entries.contains(&f.entry_id)
                    || self.trades.contains(&f.trade_id)
                    || self.executions.contains(&f.execution_id)
                {
                    return Err(Error::Conflict("reused execution identity"));
                }
            }

            admission.new_orders += 1;
            admission.new_executions += order.executions.len();

            base = add(base, order.filled_base_atoms.0)?;
            gross = add(gross, order.gross_quote_atoms.0)?;
        }

        admission.new_filled_base_atoms = base.to_string();
        admission.new_gross_quote_atoms = gross.to_string();

        Ok(Prepared {
            admission,
            total_base: add(self.total_base, base)?,
            total_gross: add(self.total_gross, gross)?,
        })
    }

    // All validation and arithmetic succeeded before the journal commit.
    pub fn apply(&mut self, v: Validated, prepared: Prepared) {
        for (order, fingerprint) in v.receipt.body.orders.into_iter().zip(v.order_hashes) {
            if self.orders.contains_key(&order.export_id) {
                continue;
            }

            self.orders.insert(order.export_id, fingerprint);
            self.clients.insert(order.client_order_id);
            self.venues.insert(order.venue_order_id);

            for f in order.executions {
                self.entries.insert(f.entry_id);
                self.trades.insert(f.trade_id);
                self.executions.insert(f.execution_id);
            }
        }

        self.total_base = prepared.total_base;
        self.total_gross = prepared.total_gross;

        self.receipts
            .insert(v.receipt.body_sha256, prepared.admission);
    }

    pub fn summary(&self, binding: &Binding) -> Summary {
        Summary {
            schema: "riskrt.execution-replay-registry.v1",
            binding: binding.clone(),

            receipts: self.receipts.len(),
            unique_orders: self.orders.len(),
            unique_executions: self.executions.len(),

            unique_filled_base_atoms: self.total_base.to_string(),
            unique_gross_quote_atoms: self.total_gross.to_string(),

            authority: Authority::default(),
        }
    }
}

impl crate::Registry {
    /// Digest of the binding and every accepted file hash in admission order.
    /// Retain separately when the registry is known to be current.
    pub fn anchor(&self) -> Result<String> {
        self.journal.ensure_current()?;
        require(
            self.binding.scope.mode == crate::Mode::OfflineOnly,
            "paper only",
        )?;
        let mut rows: Vec<_> = self
            .index
            .receipts
            .values()
            .map(|r| (r.sequence, &r.receipt_sha256))
            .collect();
        rows.sort_unstable();
        Ok(crate::model::hash(&crate::model::canonical(&(
            "riskrt-paper-anchor-v1",
            &self.binding,
            rows,
        ))?))
    }
}
