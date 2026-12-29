//! Explicit little-endian binary encoding for ledger records.
//!
//! No native structure layouts, floating point, or unbounded
//! allocations are used when decoding an individual record.

use std::collections::BTreeMap;

use crate::approval::TerminalOutcome;
use crate::{Asset, Side, Units};

use super::super::{
    LedgerEnvironment, LedgerFill, LedgerOrder, LedgerScope, LedgerTerminalEvidence,
};

use super::event::{HaltReason, LedgerEvent, LedgerGenesis, LedgerRecord};

use super::{DurableLedgerError as Error, MAX_LEDGER_RECORD_BYTES};

const MAX_STRING_BYTES: usize = 128;

const GENESIS: u8 = 1;
const RESERVE: u8 = 2;
const FILL: u8 = 3;
const TERMINAL: u8 = 4;
const HALT: u8 = 5;

type Result<T> = std::result::Result<T, Error>;

#[derive(Default)]
struct Encoder {
    bytes: Vec<u8>,
}

impl Encoder {
    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn u128(&mut self, value: u128) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn string(&mut self, value: &str) -> Result<()> {
        if value.len() > MAX_STRING_BYTES {
            return Err(Error::InvalidEncoding);
        }

        let length = u8::try_from(value.len()).map_err(|_| Error::InvalidEncoding)?;

        self.u8(length);
        self.bytes.extend_from_slice(value.as_bytes());

        Ok(())
    }

    fn asset(&mut self, value: Asset) {
        self.u8(match value {
            Asset::Btc => 1,
            Asset::Eth => 2,
            Asset::Sol => 3,
            Asset::Ada => 4,
            Asset::Xrp => 5,
            Asset::Link => 6,
        });
    }

    fn side(&mut self, value: Side) {
        self.u8(match value {
            Side::Buy => 1,
            Side::Sell => 2,
        });
    }

    fn units(&mut self, value: Units) {
        self.u64(value.quantity_atoms);
        self.u32(value.quantity_scale);
        self.u64(value.price_atoms);
        self.u32(value.price_scale);
    }

    fn scope(&mut self, value: &LedgerScope) -> Result<()> {
        self.u8(match value.environment {
            LedgerEnvironment::Paper => 1,
            LedgerEnvironment::Live => 2,
        });

        self.string(&value.venue)?;
        self.string(&value.account_id)?;
        self.string(&value.portfolio_id)?;

        Ok(())
    }

    fn outcome(&mut self, value: TerminalOutcome) {
        self.u8(match value {
            TerminalOutcome::Filled => 1,
            TerminalOutcome::Cancelled => 2,
            TerminalOutcome::Rejected => 3,
            TerminalOutcome::Expired => 4,
            TerminalOutcome::NotSubmitted => 5,
        });
    }

    fn halt_reason(&mut self, value: HaltReason) {
        self.u8(match value {
            HaltReason::ReservationConflict => 1,
            HaltReason::FillRejected => 2,
            HaltReason::TerminalRejected => 3,
        });
    }

    fn genesis(&mut self, value: &LedgerGenesis) -> Result<()> {
        self.scope(&value.scope)?;
        self.u128(value.cash_usd_atoms);

        let capacity = u64::try_from(value.history_capacity).map_err(|_| Error::InvalidEncoding)?;

        self.u64(capacity);

        if value.products.is_empty()
            || value.products.len() > Asset::ALL.len()
            || value.products.len() != value.balances.len()
        {
            return Err(Error::InvalidEncoding);
        }

        let count = u8::try_from(value.products.len()).map_err(|_| Error::InvalidEncoding)?;

        self.u8(count);

        for (&asset, &units) in &value.products {
            let balance = value
                .balances
                .get(&asset)
                .copied()
                .ok_or(Error::InvalidEncoding)?;

            self.asset(asset);
            self.units(units);
            self.u128(balance);
        }

        Ok(())
    }

    fn order(&mut self, value: &LedgerOrder) -> Result<()> {
        self.scope(&value.scope)?;
        self.string(&value.approval_id)?;
        self.string(&value.client_order_id)?;
        self.string(&value.fingerprint)?;

        self.asset(value.asset);
        self.side(value.side);
        self.units(value.units);

        self.u64(value.lots);
        self.u64(value.limit_ticks);
        self.u128(value.max_fee_usd_atoms);

        Ok(())
    }

    fn fill(&mut self, value: &LedgerFill) -> Result<()> {
        self.scope(&value.scope)?;
        self.string(&value.client_order_id)?;
        self.string(&value.fingerprint)?;
        self.string(&value.execution_id)?;

        self.asset(value.asset);
        self.side(value.side);
        self.units(value.units);

        self.u64(value.lots);
        self.u64(value.fill_ticks);
        self.u128(value.quote_usd_atoms);
        self.u128(value.fee_usd_atoms);
        self.u64(value.executed_at);

        Ok(())
    }

    fn terminal(&mut self, value: &LedgerTerminalEvidence) -> Result<()> {
        self.scope(&value.scope)?;
        self.string(&value.client_order_id)?;
        self.string(&value.fingerprint)?;
        self.string(&value.terminal_id)?;

        self.outcome(value.outcome);

        self.u64(value.cumulative_filled_lots);
        self.u128(value.cumulative_quote_usd_atoms);
        self.u128(value.cumulative_fee_usd_atoms);
        self.u64(value.terminal_at);

        Ok(())
    }
}

struct Decoder<'a> {
    remaining: &'a [u8],
}

impl<'a> Decoder<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { remaining: bytes }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        if self.remaining.len() < count {
            return Err(Error::InvalidEncoding);
        }

        let (head, tail) = self.remaining.split_at(count);

        self.remaining = tail;

        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| Error::InvalidEncoding)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn u128(&mut self) -> Result<u128> {
        Ok(u128::from_le_bytes(self.array()?))
    }

    fn string(&mut self) -> Result<String> {
        let length = usize::from(self.u8()?);

        if length > MAX_STRING_BYTES {
            return Err(Error::InvalidEncoding);
        }

        let bytes = self.take(length)?;

        let value = std::str::from_utf8(bytes).map_err(|_| Error::InvalidEncoding)?;

        Ok(value.to_owned())
    }

    fn asset(&mut self) -> Result<Asset> {
        match self.u8()? {
            1 => Ok(Asset::Btc),
            2 => Ok(Asset::Eth),
            3 => Ok(Asset::Sol),
            4 => Ok(Asset::Ada),
            5 => Ok(Asset::Xrp),
            6 => Ok(Asset::Link),
            _ => Err(Error::InvalidEncoding),
        }
    }

    fn side(&mut self) -> Result<Side> {
        match self.u8()? {
            1 => Ok(Side::Buy),
            2 => Ok(Side::Sell),
            _ => Err(Error::InvalidEncoding),
        }
    }

    fn units(&mut self) -> Result<Units> {
        Ok(Units {
            quantity_atoms: self.u64()?,
            quantity_scale: self.u32()?,
            price_atoms: self.u64()?,
            price_scale: self.u32()?,
        })
    }

    fn scope(&mut self) -> Result<LedgerScope> {
        let environment = match self.u8()? {
            1 => LedgerEnvironment::Paper,
            2 => LedgerEnvironment::Live,
            _ => return Err(Error::InvalidEncoding),
        };

        Ok(LedgerScope {
            environment,
            venue: self.string()?,
            account_id: self.string()?,
            portfolio_id: self.string()?,
        })
    }

    fn outcome(&mut self) -> Result<TerminalOutcome> {
        match self.u8()? {
            1 => Ok(TerminalOutcome::Filled),
            2 => Ok(TerminalOutcome::Cancelled),
            3 => Ok(TerminalOutcome::Rejected),
            4 => Ok(TerminalOutcome::Expired),
            5 => Ok(TerminalOutcome::NotSubmitted),
            _ => Err(Error::InvalidEncoding),
        }
    }

    fn halt_reason(&mut self) -> Result<HaltReason> {
        match self.u8()? {
            1 => Ok(HaltReason::ReservationConflict),
            2 => Ok(HaltReason::FillRejected),
            3 => Ok(HaltReason::TerminalRejected),
            _ => Err(Error::InvalidEncoding),
        }
    }

    fn genesis(&mut self) -> Result<LedgerGenesis> {
        let scope = self.scope()?;
        let cash_usd_atoms = self.u128()?;

        let history_capacity = usize::try_from(self.u64()?).map_err(|_| Error::InvalidEncoding)?;

        let count = self.u8()?;

        if count == 0 || usize::from(count) > Asset::ALL.len() {
            return Err(Error::InvalidEncoding);
        }

        let mut products = BTreeMap::new();
        let mut balances = BTreeMap::new();

        for _ in 0..count {
            let asset = self.asset()?;
            let units = self.units()?;
            let balance = self.u128()?;

            if products.insert(asset, units).is_some() {
                return Err(Error::InvalidEncoding);
            }

            balances.insert(asset, balance);
        }

        Ok(LedgerGenesis {
            scope,
            cash_usd_atoms,
            products,
            balances,
            history_capacity,
        })
    }

    fn order(&mut self) -> Result<LedgerOrder> {
        Ok(LedgerOrder {
            scope: self.scope()?,
            approval_id: self.string()?,
            client_order_id: self.string()?,
            fingerprint: self.string()?,
            asset: self.asset()?,
            side: self.side()?,
            units: self.units()?,
            lots: self.u64()?,
            limit_ticks: self.u64()?,
            max_fee_usd_atoms: self.u128()?,
        })
    }

    fn fill(&mut self) -> Result<LedgerFill> {
        Ok(LedgerFill {
            scope: self.scope()?,
            client_order_id: self.string()?,
            fingerprint: self.string()?,
            execution_id: self.string()?,
            asset: self.asset()?,
            side: self.side()?,
            units: self.units()?,
            lots: self.u64()?,
            fill_ticks: self.u64()?,
            quote_usd_atoms: self.u128()?,
            fee_usd_atoms: self.u128()?,
            executed_at: self.u64()?,
        })
    }

    fn terminal(&mut self) -> Result<LedgerTerminalEvidence> {
        Ok(LedgerTerminalEvidence {
            scope: self.scope()?,
            client_order_id: self.string()?,
            fingerprint: self.string()?,
            terminal_id: self.string()?,
            outcome: self.outcome()?,
            cumulative_filled_lots: self.u64()?,
            cumulative_quote_usd_atoms: self.u128()?,
            cumulative_fee_usd_atoms: self.u128()?,
            terminal_at: self.u64()?,
        })
    }

    fn finish(&self) -> Result<()> {
        if self.remaining.is_empty() {
            Ok(())
        } else {
            Err(Error::InvalidEncoding)
        }
    }
}

pub(super) fn encode_record(record: &LedgerRecord) -> Result<Vec<u8>> {
    let mut encoder = Encoder::default();

    encoder.u64(record.sequence);

    match &record.event {
        LedgerEvent::Genesis(value) => {
            encoder.u8(GENESIS);
            encoder.genesis(value)?;
        }

        LedgerEvent::Reserve(value) => {
            encoder.u8(RESERVE);
            encoder.order(value)?;
        }

        LedgerEvent::Fill(value) => {
            encoder.u8(FILL);
            encoder.fill(value)?;
        }

        LedgerEvent::Terminal(value) => {
            encoder.u8(TERMINAL);
            encoder.terminal(value)?;
        }

        LedgerEvent::Halt(value) => {
            encoder.u8(HALT);
            encoder.halt_reason(*value);
        }
    }

    if encoder.bytes.len() > MAX_LEDGER_RECORD_BYTES {
        return Err(Error::InvalidLength);
    }

    Ok(encoder.bytes)
}

pub(super) fn decode_record(bytes: &[u8]) -> Result<LedgerRecord> {
    if bytes.len() > MAX_LEDGER_RECORD_BYTES {
        return Err(Error::InvalidLength);
    }

    let mut decoder = Decoder::new(bytes);

    let sequence = decoder.u64()?;

    let event = match decoder.u8()? {
        GENESIS => LedgerEvent::Genesis(decoder.genesis()?),

        RESERVE => LedgerEvent::Reserve(decoder.order()?),

        FILL => LedgerEvent::Fill(decoder.fill()?),

        TERMINAL => LedgerEvent::Terminal(decoder.terminal()?),

        HALT => LedgerEvent::Halt(decoder.halt_reason()?),

        _ => return Err(Error::InvalidEncoding),
    };

    decoder.finish()?;

    Ok(LedgerRecord { sequence, event })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_asset_keeps_its_tag() {
        for (asset, tag) in Asset::ALL.into_iter().zip(1_u8..) {
            let mut encoder = Encoder { bytes: Vec::new() };
            encoder.asset(asset);
            assert_eq!(encoder.bytes, [tag]);
            assert_eq!(Decoder::new(&[tag]).asset().unwrap(), asset);
        }
        for tag in [0, 7, 255] {
            assert!(matches!(
                Decoder::new(&[tag]).asset(),
                Err(Error::InvalidEncoding)
            ));
        }
    }

    #[test]
    fn halt_record_round_trip() {
        let original = LedgerRecord {
            sequence: 17,
            event: LedgerEvent::Halt(HaltReason::FillRejected),
        };

        let bytes = encode_record(&original).unwrap();

        assert_eq!(decode_record(&bytes).unwrap(), original,);
    }

    #[test]
    fn rejects_trailing_bytes() {
        let record = LedgerRecord {
            sequence: 1,
            event: LedgerEvent::Halt(HaltReason::TerminalRejected),
        };

        let mut bytes = encode_record(&record).unwrap();

        bytes.push(0);

        assert!(matches!(decode_record(&bytes), Err(Error::InvalidEncoding),));
    }

    #[test]
    fn rejects_unknown_event_type() {
        let mut bytes = 1_u64.to_le_bytes().to_vec();

        bytes.push(255);

        assert!(matches!(decode_record(&bytes), Err(Error::InvalidEncoding),));
    }

    #[test]
    fn rejects_short_record() {
        assert!(matches!(
            decode_record(&[1, 2, 3]),
            Err(Error::InvalidEncoding),
        ));
    }
}
