//! Offline comparison only. No financial events are applied.
use crate::{Error, Registry, Result, Summary, model::*, require};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Statement {
    schema: String,
    account_id: String,
    scope: Scope,
    amount_scale: u8,
    charges: Vec<Charge>,
    fee_usd_atoms: Atoms,
    net_debit_usd_atoms: Atoms,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Charge {
    execution_id: String,
    trade_id: String,
    fee_id: String,
    currency: String,
    base_atoms: Atoms,
    gross_quote_atoms: Atoms,
    fee_atoms: Atoms,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Line {
    pub export_id: String,
    pub trade_id: String,
    pub fee_id: String,
    pub base_credit_id: String,
    pub gross_debit_id: String,
    pub fee_debit_id: String,
    pub base_atoms: String,
    pub gross_quote_atoms: String,
    pub fee_usd_atoms: String,
    pub net_debit_usd_atoms: String,
}
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Preview {
    pub schema: &'static str,
    pub amount_scale: u8,
    pub anchor: String,
    pub statement_sha256: String,
    pub evidence: Summary,
    pub executions: BTreeMap<String, Line>,
    pub fee_usd_atoms: String,
    pub net_debit_usd_atoms: String,
}

fn add(a: u128, b: u128) -> Result<u128> {
    a.checked_add(b).ok_or(Error::Invalid("preview overflow"))
}

/// Supply both expected digests from outside this review. The caller retains
/// provenance and account mapping responsibility. No authority flags change.
pub fn preview(
    path: &Path,
    binding: Binding,
    anchor: &str,
    digest: &str,
    bytes: &[u8],
) -> Result<Preview> {
    require(
        binding.scope.mode == Mode::OfflineOnly && checksum(anchor),
        "offline anchor",
    )?;
    require(
        bytes.len() <= 4 * 1024 * 1024 && hash(bytes) == digest,
        "fee file",
    )?;
    let s: Statement = serde_json::from_slice(bytes)?;
    require(
        s.schema == "riskrt.paper-fees.v1"
            && s.amount_scale == 18
            && s.scope == binding.scope
            && Binding::new(&s.account_id, s.scope.mode, &s.scope.portfolio_id)? == binding,
        "fee scope",
    )?;
    require(
        !s.charges.is_empty() && s.charges.len() <= 10000,
        "fee coverage",
    )?;
    let mut encoded = canonical(&s)?;
    encoded.push(b'\n');
    require(encoded == bytes, "noncanonical fee file")?;
    let mut fees = BTreeMap::new();
    let mut ids = BTreeSet::new();
    for c in s.charges {
        require(
            c.currency == "USD"
                && identifier(&c.fee_id)
                && ids.insert(c.fee_id.clone())
                && fees.insert(c.execution_id.clone(), c).is_none(),
            "duplicate or unsupported fee",
        )?;
    }
    let mut executions = BTreeMap::new();
    let (mut total, mut net) = (0, 0);
    let registry = Registry::recover_with(path, binding.clone(), |v| {
        // Index::plan already rejected any conflicting reuse of a known export.
        for order in &v.receipt.body.orders {
            for f in &order.executions {
                let id = &f.execution_id;
                if executions.contains_key(id) {
                    continue;
                }
                let c = fees
                    .remove(id)
                    .ok_or(Error::Invalid("unmatched execution"))?;
                require(
                    c.trade_id == f.trade_id
                        && c.base_atoms == f.base_atoms
                        && c.gross_quote_atoms == f.gross_quote_atoms
                        && c.fee_atoms == f.commission_reported_atoms,
                    "fee economics",
                )?;
                let key = |leg: &str| -> Result<String> {
                    Ok(hash(&canonical(&(
                        "riskrt-paper-post-v1",
                        &binding,
                        id,
                        leg,
                    ))?))
                };
                let debit = add(f.gross_quote_atoms.0, c.fee_atoms.0)?;
                total = add(total, c.fee_atoms.0)?;
                net = add(net, debit)?;
                executions.insert(
                    id.clone(),
                    Line {
                        export_id: order.export_id.clone(),
                        trade_id: c.trade_id,
                        fee_id: c.fee_id,
                        base_credit_id: key("BTC-credit")?,
                        gross_debit_id: key("USD-gross")?,
                        fee_debit_id: key("USD-fee")?,
                        base_atoms: f.base_atoms.into(),
                        gross_quote_atoms: f.gross_quote_atoms.into(),
                        fee_usd_atoms: c.fee_atoms.into(),
                        net_debit_usd_atoms: debit.to_string(),
                    },
                );
            }
        }
        Ok(())
    })?;
    require(registry.anchor()? == anchor, "journal anchor")?;
    let evidence = registry.summary()?;
    require(
        fees.is_empty() && executions.len() == evidence.unique_executions,
        "incomplete match",
    )?;
    require(
        s.fee_usd_atoms.0 == total && s.net_debit_usd_atoms.0 == net,
        "fee statement totals",
    )?;
    Ok(Preview {
        schema: "riskrt.paper-preview.v1",
        amount_scale: 18,
        anchor: anchor.into(),
        statement_sha256: digest.into(),
        evidence,
        executions,
        fee_usd_atoms: total.to_string(),
        net_debit_usd_atoms: net.to_string(),
    })
}
