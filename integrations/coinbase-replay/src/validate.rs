use std::collections::HashSet;

use crate::model::*;
use crate::{Error, MAX_RECEIPT_BYTES, Result, require};

pub(crate) struct Validated {
    pub receipt: Envelope,
    pub file_sha256: String,
    pub order_hashes: Vec<String>,
}

fn sum(a: u128, b: u128) -> Result<u128> {
    a.checked_add(b).ok_or(Error::Invalid("aggregate overflow"))
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

// Exact q*p/SCALE without overflowing an intermediate u128 product.
// Reduce the denominator first; no rounding permitted.
fn exact_gross(q: u128, p: u128, gross: u128) -> bool {
    let g = gcd(q, SCALE);
    let denominator = SCALE / g;

    p.is_multiple_of(denominator) && (q / g).checked_mul(p / denominator) == Some(gross)
}

fn validate_order(scope: &Scope, o: &Order) -> Result<()> {
    require(
        identifier(&o.client_order_id) && identifier(&o.venue_order_id),
        "order identity",
    )?;

    require(
        o.export_id
            == identity(&[
                "pauli-execution-export-v1",
                scope.mode.as_str(),
                &scope.venue,
                &scope.portfolio_id,
                &o.client_order_id,
                &o.venue_order_id,
            ])?,
        "export identity",
    )?;

    for digest in [
        &o.export_body_sha256,
        &o.source.plan_digest,
        &o.source.claim_sha256,
        &o.source.completion_sha256,
        &o.source.evidence_file_sha256,
    ] {
        require(checksum(digest), "invalid source checksum")?;
    }

    require(
        o.side == "BUY" && o.base_asset == "BTC" && o.quote_asset == "USD",
        "unsupported side or asset",
    )?;

    require(
        matches!(
            o.terminal_status.as_str(),
            "FILLED" | "CANCELLED" | "EXPIRED"
        ),
        "nonterminal or unsupported status",
    )?;

    let requested = o.requested_base_atoms.0;
    let limit = o.limit_price_atoms.0;
    let base_increment = o.base_increment_atoms.0;
    let price_increment = o.price_increment_atoms.0;

    require(
        requested > 0 && limit > 0 && base_increment > 0 && price_increment > 0,
        "zero order units",
    )?;

    require(
        requested.is_multiple_of(base_increment) && limit.is_multiple_of(price_increment),
        "order grid mismatch",
    )?;

    let (mut base, mut gross, mut fee) = (0_u128, 0_u128, 0_u128);
    let mut last = "";

    for f in &o.executions {
        require(
            identifier(&f.entry_id)
                && identifier(&f.trade_id)
                && identifier(&f.trade_time)
                && f.entry_id.as_str() > last,
            "invalid or unsorted fill identity",
        )?;

        last = &f.entry_id;

        require(
            f.execution_id
                == identity(&[
                    "pauli-execution-entry-v1",
                    scope.mode.as_str(),
                    &scope.venue,
                    &scope.portfolio_id,
                    &o.venue_order_id,
                    &f.entry_id,
                ])?,
            "execution identity",
        )?;

        let q = f.base_atoms.0;
        let p = f.price_atoms.0;
        let v = f.gross_quote_atoms.0;

        require(
            q > 0
                && p > 0
                && p <= limit
                && q.is_multiple_of(base_increment)
                && p.is_multiple_of(price_increment)
                && exact_gross(q, p, v),
            "fill grid or economics",
        )?;

        require(
            f.commission_currency.is_none(),
            "fee currency must remain unknown",
        )?;

        base = sum(base, q)?;
        gross = sum(gross, v)?;
        fee = sum(fee, f.commission_reported_atoms.0)?;
    }

    require(
        base <= requested
            && o.filled_base_atoms.0 == base
            && o.unfilled_base_atoms.0 == requested - base
            && o.gross_quote_atoms.0 == gross
            && o.commission_reported_atoms.0 == fee
            && (o.terminal_status != "FILLED" || base == requested),
        "order totals or terminal quantity",
    )
}

pub(crate) fn validate(binding: &Binding, data: &[u8]) -> Result<Validated> {
    require(data.len() <= MAX_RECEIPT_BYTES, "receipt size")?;

    let receipt: Envelope = serde_json::from_slice(data)?;

    let mut encoded = canonical(&receipt)?;
    encoded.push(b'\n');

    // Also refuses omitted null fields, duplicate members,
    // alternate numeric encodings and noncanonical ordering.
    require(encoded == data, "noncanonical receipt bytes")?;

    require(
        receipt.schema == "pauli.execution-replay.v1",
        "receipt schema",
    )?;

    let b = &receipt.body;

    require(hash(&canonical(b)?) == receipt.body_sha256, "body checksum")?;

    require(
        b.scope == binding.scope && b.amount_scale == 18,
        "scope or scale",
    )?;

    require(
        !b.source_provenance_verified
            && !b.account_mapping_verified
            && !b.fee_denomination_verified
            && !b.wallet_reconciled
            && !b.accounting_posted
            && !b.reservation_released
            && !b.trading_authorized,
        "unsupported authority",
    )?;

    require(!b.orders.is_empty() && b.orders.len() <= 32, "order count")?;

    let (mut base, mut gross, mut count) = (0_u128, 0_u128, 0_usize);

    let (mut clients, mut orders, mut entries, mut trades, mut executions) = (
        HashSet::new(),
        HashSet::new(),
        HashSet::new(),
        HashSet::new(),
        HashSet::new(),
    );

    let mut last = "";
    let mut order_hashes = Vec::with_capacity(b.orders.len());

    for o in &b.orders {
        require(
            o.export_id.as_str() > last
                && clients.insert(&o.client_order_id)
                && orders.insert(&o.venue_order_id),
            "duplicate or unsorted order",
        )?;

        last = &o.export_id;

        count = count
            .checked_add(o.executions.len())
            .ok_or(Error::Invalid("fill count overflow"))?;

        require(count <= 10_000, "fill count limit")?;

        validate_order(&b.scope, o)?;

        for f in &o.executions {
            require(
                entries.insert(&f.entry_id)
                    && trades.insert(&f.trade_id)
                    && executions.insert(&f.execution_id),
                "duplicate fill identity",
            )?;
        }

        order_hashes.push(hash(&canonical(o)?));

        base = sum(base, o.filled_base_atoms.0)?;
        gross = sum(gross, o.gross_quote_atoms.0)?;
    }

    require(
        b.totals.order_count == b.orders.len()
            && b.totals.execution_count == count
            && b.totals.filled_base_atoms.0 == base
            && b.totals.gross_quote_atoms.0 == gross,
        "receipt totals",
    )?;

    Ok(Validated {
        receipt,
        file_sha256: hash(data),
        order_hashes,
    })
}
