//! Versioned binary codec for crypto risk journal records.
//!
//! No floating-point values or native-memory representations
//! are persisted.
//!
//! All integer fields use little-endian encoding.

use std::collections::BTreeMap;
use std::fmt;

use crate::approval::{ApprovalRequest, TerminalOutcome};

use crate::event::{OwnedTerminalEvidence, RiskEvent, RiskRecord};

use crate::{Asset, AssetState, Policy, ProductLimits, Side, Snapshot, SpotOrder, Units};

const VERSION: u8 = 1;

const MAX_TEXT_BYTES: usize = 128;

pub const MAX_PAYLOAD_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecError {
    Truncated,

    TrailingBytes,

    UnsupportedVersion,

    InvalidTag,

    InvalidBoolean,

    InvalidUtf8,

    InvalidLength,

    DuplicateAsset,

    ZeroSequence,
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for CodecError {}

struct Encoder(Vec<u8>);

impl Encoder {
    fn new() -> Self {
        Self(Vec::new())
    }

    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn u128(&mut self, value: u128) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn flag(&mut self, value: bool) {
        self.u8(u8::from(value));
    }

    fn text(&mut self, value: &str) -> Result<(), CodecError> {
        if value.len() > MAX_TEXT_BYTES {
            return Err(CodecError::InvalidLength);
        }

        self.u32(value.len() as u32);

        self.0.extend_from_slice(value.as_bytes());

        Ok(())
    }

    fn asset(&mut self, asset: Asset) {
        self.u8(match asset {
            Asset::Btc => 1,
            Asset::Eth => 2,
            Asset::Sol => 3,
            Asset::Ada => 4,
            Asset::Xrp => 5,
            Asset::Link => 6,
        });
    }

    fn side(&mut self, side: Side) {
        self.u8(match side {
            Side::Buy => 1,
            Side::Sell => 2,
        });
    }

    fn units(&mut self, units: Units) {
        self.u64(units.quantity_atoms);

        self.u32(units.quantity_scale);

        self.u64(units.price_atoms);

        self.u32(units.price_scale);
    }

    fn policy(&mut self, value: &Policy) -> Result<(), CodecError> {
        self.flag(value.enabled);

        self.u64(value.version);

        self.text(&value.portfolio_id)?;

        self.u64(value.max_age_seconds);

        self.u32(value.max_price_deviation_bps);

        self.u32(value.fee_buffer_bps);

        self.u128(value.max_gross_position_cents);

        if value.products.len() > Asset::ALL.len() {
            return Err(CodecError::InvalidLength);
        }

        self.u8(value.products.len() as u8);

        for (asset, limits) in &value.products {
            self.asset(*asset);

            self.units(limits.units);

            self.u64(limits.max_order_lots);

            self.u128(limits.max_order_cents);

            self.u128(limits.max_position_cents);
        }

        Ok(())
    }

    fn snapshot(&mut self, value: &Snapshot) -> Result<(), CodecError> {
        self.u64(value.version);

        self.text(&value.portfolio_id)?;

        self.u64(value.observed_at);

        self.flag(value.complete_and_idle);

        self.u128(value.available_usd_cents);

        if value.assets.len() > Asset::ALL.len() {
            return Err(CodecError::InvalidLength);
        }

        self.u8(value.assets.len() as u8);

        for (asset, state) in &value.assets {
            self.asset(*asset);

            self.units(state.units);

            self.u64(state.position_lots);

            self.u64(state.available_lots);

            self.u64(state.mark_ticks);

            self.u64(state.mark_observed_at);
        }

        Ok(())
    }

    fn order(&mut self, value: &SpotOrder) -> Result<(), CodecError> {
        self.text(&value.portfolio_id)?;

        self.asset(value.asset);

        self.side(value.side);

        self.units(value.units);

        self.u64(value.lots);

        self.u64(value.limit_ticks);

        Ok(())
    }

    fn request(&mut self, value: &ApprovalRequest) -> Result<(), CodecError> {
        self.text(&value.approval_id)?;

        self.text(&value.client_order_id)?;

        self.text(&value.proposal_id)?;

        self.text(&value.leg_id)?;

        self.text(&value.fingerprint)?;

        self.u64(value.requested_expires_at);

        Ok(())
    }

    fn terminal(&mut self, value: &OwnedTerminalEvidence) -> Result<(), CodecError> {
        self.text(&value.client_order_id)?;

        self.text(&value.fingerprint)?;

        self.u8(match value.outcome {
            TerminalOutcome::Filled => 1,
            TerminalOutcome::Cancelled => 2,
            TerminalOutcome::Rejected => 3,
            TerminalOutcome::Expired => 4,
            TerminalOutcome::NotSubmitted => 5,
        });

        self.u64(value.terminal_at);

        Ok(())
    }
}

struct Decoder<'a> {
    input: &'a [u8],

    position: usize,
}

impl<'a> Decoder<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self { input, position: 0 }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], CodecError> {
        let end = self
            .position
            .checked_add(count)
            .ok_or(CodecError::InvalidLength)?;

        let bytes = self
            .input
            .get(self.position..end)
            .ok_or(CodecError::Truncated)?;

        self.position = end;

        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, CodecError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, CodecError> {
        let bytes = self
            .take(4)?
            .try_into()
            .map_err(|_| CodecError::Truncated)?;

        Ok(u32::from_le_bytes(bytes))
    }

    fn u64(&mut self) -> Result<u64, CodecError> {
        let bytes = self
            .take(8)?
            .try_into()
            .map_err(|_| CodecError::Truncated)?;

        Ok(u64::from_le_bytes(bytes))
    }

    fn u128(&mut self) -> Result<u128, CodecError> {
        let bytes = self
            .take(16)?
            .try_into()
            .map_err(|_| CodecError::Truncated)?;

        Ok(u128::from_le_bytes(bytes))
    }

    fn flag(&mut self) -> Result<bool, CodecError> {
        match self.u8()? {
            0 => Ok(false),

            1 => Ok(true),

            _ => Err(CodecError::InvalidBoolean),
        }
    }

    fn text(&mut self) -> Result<String, CodecError> {
        let length = usize::try_from(self.u32()?).map_err(|_| CodecError::InvalidLength)?;

        if length > MAX_TEXT_BYTES {
            return Err(CodecError::InvalidLength);
        }

        let bytes = self.take(length)?;

        let value = std::str::from_utf8(bytes).map_err(|_| CodecError::InvalidUtf8)?;

        Ok(value.to_owned())
    }

    fn asset(&mut self) -> Result<Asset, CodecError> {
        match self.u8()? {
            1 => Ok(Asset::Btc),

            2 => Ok(Asset::Eth),

            3 => Ok(Asset::Sol),

            4 => Ok(Asset::Ada),

            5 => Ok(Asset::Xrp),

            6 => Ok(Asset::Link),

            _ => Err(CodecError::InvalidTag),
        }
    }

    fn side(&mut self) -> Result<Side, CodecError> {
        match self.u8()? {
            1 => Ok(Side::Buy),

            2 => Ok(Side::Sell),

            _ => Err(CodecError::InvalidTag),
        }
    }

    fn units(&mut self) -> Result<Units, CodecError> {
        Ok(Units {
            quantity_atoms: self.u64()?,

            quantity_scale: self.u32()?,

            price_atoms: self.u64()?,

            price_scale: self.u32()?,
        })
    }

    fn policy(&mut self) -> Result<Policy, CodecError> {
        let enabled = self.flag()?;

        let version = self.u64()?;

        let portfolio_id = self.text()?;

        let max_age_seconds = self.u64()?;

        let max_price_deviation_bps = self.u32()?;

        let fee_buffer_bps = self.u32()?;

        let max_gross_position_cents = self.u128()?;

        let count = self.u8()?;

        if usize::from(count) > Asset::ALL.len() {
            return Err(CodecError::InvalidLength);
        }

        let mut products = BTreeMap::new();

        for _ in 0..count {
            let asset = self.asset()?;

            let limits = ProductLimits {
                units: self.units()?,

                max_order_lots: self.u64()?,

                max_order_cents: self.u128()?,

                max_position_cents: self.u128()?,
            };

            if products.insert(asset, limits).is_some() {
                return Err(CodecError::DuplicateAsset);
            }
        }

        Ok(Policy {
            enabled,

            version,

            portfolio_id,

            max_age_seconds,

            max_price_deviation_bps,

            fee_buffer_bps,

            max_gross_position_cents,

            products,
        })
    }

    fn snapshot(&mut self) -> Result<Snapshot, CodecError> {
        let version = self.u64()?;

        let portfolio_id = self.text()?;

        let observed_at = self.u64()?;

        let complete_and_idle = self.flag()?;

        let available_usd_cents = self.u128()?;

        let count = self.u8()?;

        if usize::from(count) > Asset::ALL.len() {
            return Err(CodecError::InvalidLength);
        }

        let mut assets = BTreeMap::new();

        for _ in 0..count {
            let asset = self.asset()?;

            let state = AssetState {
                units: self.units()?,

                position_lots: self.u64()?,

                available_lots: self.u64()?,

                mark_ticks: self.u64()?,

                mark_observed_at: self.u64()?,
            };

            if assets.insert(asset, state).is_some() {
                return Err(CodecError::DuplicateAsset);
            }
        }

        Ok(Snapshot {
            version,

            portfolio_id,

            observed_at,

            complete_and_idle,

            available_usd_cents,

            assets,
        })
    }

    fn order(&mut self) -> Result<SpotOrder, CodecError> {
        Ok(SpotOrder {
            portfolio_id: self.text()?,

            asset: self.asset()?,

            side: self.side()?,

            units: self.units()?,

            lots: self.u64()?,

            limit_ticks: self.u64()?,
        })
    }

    fn request(&mut self) -> Result<ApprovalRequest, CodecError> {
        Ok(ApprovalRequest {
            approval_id: self.text()?,

            client_order_id: self.text()?,

            proposal_id: self.text()?,

            leg_id: self.text()?,

            fingerprint: self.text()?,

            requested_expires_at: self.u64()?,
        })
    }

    fn terminal(&mut self) -> Result<OwnedTerminalEvidence, CodecError> {
        let client_order_id = self.text()?;

        let fingerprint = self.text()?;

        let outcome = match self.u8()? {
            1 => TerminalOutcome::Filled,

            2 => TerminalOutcome::Cancelled,

            3 => TerminalOutcome::Rejected,

            4 => TerminalOutcome::Expired,

            5 => TerminalOutcome::NotSubmitted,

            _ => return Err(CodecError::InvalidTag),
        };

        let terminal_at = self.u64()?;

        Ok(OwnedTerminalEvidence {
            client_order_id,

            fingerprint,

            outcome,

            terminal_at,
        })
    }

    fn finished(&self) -> bool {
        self.position == self.input.len()
    }
}

/// Encode a record using the version-one binary format.
pub fn encode_record(record: &RiskRecord) -> Result<Vec<u8>, CodecError> {
    if record.sequence == 0 {
        return Err(CodecError::ZeroSequence);
    }

    let mut encoder = Encoder::new();

    encoder.u8(VERSION);

    encoder.u64(record.sequence);

    match &record.event {
        RiskEvent::Opened {
            portfolio_id,
            capacity,
        } => {
            encoder.u8(1);

            encoder.text(portfolio_id)?;

            encoder.u64(*capacity);
        }

        RiskEvent::Reserved {
            policy,
            snapshot,
            request,
            order,
            now,
        } => {
            encoder.u8(2);

            encoder.policy(policy)?;

            encoder.snapshot(snapshot)?;

            encoder.request(request)?;

            encoder.order(order)?;

            encoder.u64(*now);
        }

        RiskEvent::Consumed {
            approval_id,
            fingerprint,
            policy,
            snapshot,
            now,
        } => {
            encoder.u8(3);

            encoder.text(approval_id)?;

            encoder.text(fingerprint)?;

            encoder.policy(policy)?;

            encoder.snapshot(snapshot)?;

            encoder.u64(*now);
        }

        RiskEvent::Cancelled { approval_id, now } => {
            encoder.u8(4);

            encoder.text(approval_id)?;

            encoder.u64(*now);
        }

        RiskEvent::Expired { approval_id, now } => {
            encoder.u8(5);

            encoder.text(approval_id)?;

            encoder.u64(*now);
        }

        RiskEvent::Reconciled {
            approval_id,
            evidence,
            snapshot,
            now,
        } => {
            encoder.u8(6);

            encoder.text(approval_id)?;

            encoder.terminal(evidence)?;

            encoder.snapshot(snapshot)?;

            encoder.u64(*now);
        }
    }

    if encoder.0.len() > MAX_PAYLOAD_BYTES {
        return Err(CodecError::InvalidLength);
    }

    Ok(encoder.0)
}

/// Decode one complete record.
///
/// Unknown versions, invalid tags, truncated values and
/// trailing bytes are rejected.
pub fn decode_record(bytes: &[u8]) -> Result<RiskRecord, CodecError> {
    if bytes.len() > MAX_PAYLOAD_BYTES {
        return Err(CodecError::InvalidLength);
    }

    let mut decoder = Decoder::new(bytes);

    if decoder.u8()? != VERSION {
        return Err(CodecError::UnsupportedVersion);
    }

    let sequence = decoder.u64()?;

    if sequence == 0 {
        return Err(CodecError::ZeroSequence);
    }

    let event = match decoder.u8()? {
        1 => RiskEvent::Opened {
            portfolio_id: decoder.text()?,

            capacity: decoder.u64()?,
        },

        2 => RiskEvent::Reserved {
            policy: decoder.policy()?,

            snapshot: decoder.snapshot()?,

            request: decoder.request()?,

            order: decoder.order()?,

            now: decoder.u64()?,
        },

        3 => RiskEvent::Consumed {
            approval_id: decoder.text()?,

            fingerprint: decoder.text()?,

            policy: decoder.policy()?,

            snapshot: decoder.snapshot()?,

            now: decoder.u64()?,
        },

        4 => RiskEvent::Cancelled {
            approval_id: decoder.text()?,

            now: decoder.u64()?,
        },

        5 => RiskEvent::Expired {
            approval_id: decoder.text()?,

            now: decoder.u64()?,
        },

        6 => RiskEvent::Reconciled {
            approval_id: decoder.text()?,

            evidence: decoder.terminal()?,

            snapshot: decoder.snapshot()?,

            now: decoder.u64()?,
        },

        _ => return Err(CodecError::InvalidTag),
    };

    if !decoder.finished() {
        return Err(CodecError::TrailingBytes);
    }

    Ok(RiskRecord { sequence, event })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_asset_keeps_its_tag() {
        for (asset, tag) in Asset::ALL.into_iter().zip(1_u8..) {
            let mut encoder = Encoder::new();
            encoder.asset(asset);
            assert_eq!(encoder.0, [tag]);
            assert_eq!(Decoder::new(&[tag]).asset(), Ok(asset));
        }
        for tag in [0, 7, 255] {
            assert_eq!(Decoder::new(&[tag]).asset(), Err(CodecError::InvalidTag));
        }
    }
}
