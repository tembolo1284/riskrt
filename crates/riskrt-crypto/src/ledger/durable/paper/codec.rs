//! Explicit binary encoding for coordinated paper events.
//!
//! Existing ledger payloads are embedded as bounded,
//! length-prefixed records with nested sequence zero.

use std::collections::BTreeMap;

use crate::{Asset, Policy, ProductLimits, Units};

use super::super::codec::{decode_record, encode_record};

use super::super::event::{LedgerEvent, LedgerRecord};

use super::super::{DurableLedgerError as Error, HaltReason, MAX_LEDGER_RECORD_BYTES};

use super::event::PaperEvent;

use super::{AdmissionCommand, MarketEvidence, MarketMark, PaperGenesis, PaperIntent};

type Result<T> = std::result::Result<T, Error>;

const GENESIS: u8 = 1;
const ADMIT: u8 = 2;
const CONSUME: u8 = 3;
const FILL: u8 = 4;
const TERMINAL: u8 = 5;
const HALT: u8 = 6;

#[derive(Default)]
struct Writer(Vec<u8>);

pub(super) fn policy_bytes(p: &Policy) -> Result<Vec<u8>> {
    let mut w = Writer::default();
    w.policy(p)?;
    Ok(w.0)
}

impl Writer {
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

    fn boolean(&mut self, value: bool) {
        self.u8(u8::from(value));
    }

    fn string(&mut self, value: &str) -> Result<()> {
        if value.len() > 128 {
            return Err(Error::InvalidEncoding);
        }

        self.u8(u8::try_from(value.len()).map_err(|_| Error::InvalidEncoding)?);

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

    fn units(&mut self, units: Units) {
        self.u64(units.quantity_atoms);
        self.u32(units.quantity_scale);
        self.u64(units.price_atoms);
        self.u32(units.price_scale);
    }

    fn count(&mut self, count: usize) -> Result<()> {
        if !(1..=Asset::ALL.len()).contains(&count) {
            return Err(Error::InvalidEncoding);
        }

        self.u8(u8::try_from(count).map_err(|_| Error::InvalidEncoding)?);

        Ok(())
    }

    fn nested(&mut self, event: LedgerEvent) -> Result<()> {
        let record = LedgerRecord { sequence: 0, event };

        let payload = encode_record(&record)?;

        let length = u32::try_from(payload.len()).map_err(|_| Error::InvalidLength)?;

        self.u32(length);

        self.0.extend_from_slice(&payload);

        Ok(())
    }

    fn policy(&mut self, policy: &Policy) -> Result<()> {
        self.boolean(policy.enabled);
        self.u64(policy.version);
        self.string(&policy.portfolio_id)?;

        self.u64(policy.max_age_seconds);
        self.u32(policy.max_price_deviation_bps);
        self.u32(policy.fee_buffer_bps);
        self.u128(policy.max_gross_position_cents);

        self.count(policy.products.len())?;

        for (&asset, limits) in &policy.products {
            self.asset(asset);
            self.units(limits.units);

            self.u64(limits.max_order_lots);
            self.u128(limits.max_order_cents);
            self.u128(limits.max_position_cents);
        }

        Ok(())
    }

    fn intent(&mut self, intent: &PaperIntent) -> Result<()> {
        self.nested(LedgerEvent::Reserve(intent.order.clone()))?;

        self.string(&intent.proposal_id)?;
        self.string(&intent.leg_id)?;
        self.u64(intent.requested_expires_at);

        Ok(())
    }

    fn market(&mut self, market: &MarketEvidence) -> Result<()> {
        self.string(&market.venue)?;
        self.u64(market.sequence);
        self.boolean(market.complete);

        self.count(market.marks.len())?;

        for (&asset, mark) in &market.marks {
            self.asset(asset);
            self.units(mark.units);

            self.u64(mark.ticks);
            self.u64(mark.observed_at);
        }

        Ok(())
    }

    fn halt(&mut self, reason: HaltReason) {
        self.u8(match reason {
            HaltReason::ReservationConflict => 1,

            HaltReason::FillRejected => 2,

            HaltReason::TerminalRejected => 3,
        });
    }
}

struct Reader<'a> {
    remaining: &'a [u8],
}

impl<'a> Reader<'a> {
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

    fn boolean(&mut self) -> Result<bool> {
        match self.u8()? {
            0 => Ok(false),

            1 => Ok(true),

            _ => Err(Error::InvalidEncoding),
        }
    }

    fn string(&mut self) -> Result<String> {
        let length = usize::from(self.u8()?);

        if length > 128 {
            return Err(Error::InvalidEncoding);
        }

        let bytes = self.take(length)?;

        Ok(std::str::from_utf8(bytes)
            .map_err(|_| Error::InvalidEncoding)?
            .to_owned())
    }

    fn count(&mut self) -> Result<u8> {
        let count = self.u8()?;

        if !(1..=Asset::ALL.len()).contains(&usize::from(count)) {
            return Err(Error::InvalidEncoding);
        }

        Ok(count)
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

    fn units(&mut self) -> Result<Units> {
        Ok(Units {
            quantity_atoms: self.u64()?,

            quantity_scale: self.u32()?,

            price_atoms: self.u64()?,

            price_scale: self.u32()?,
        })
    }

    fn nested(&mut self) -> Result<LedgerEvent> {
        let length = usize::try_from(self.u32()?).map_err(|_| Error::InvalidLength)?;

        if length == 0 || length > MAX_LEDGER_RECORD_BYTES {
            return Err(Error::InvalidLength);
        }

        let record = decode_record(self.take(length)?)?;

        if record.sequence != 0 {
            return Err(Error::InvalidEncoding);
        }

        Ok(record.event)
    }

    fn policy(&mut self) -> Result<Policy> {
        let enabled = self.boolean()?;

        let version = self.u64()?;

        let portfolio_id = self.string()?;

        let max_age_seconds = self.u64()?;

        let max_price_deviation_bps = self.u32()?;

        let fee_buffer_bps = self.u32()?;

        let max_gross_position_cents = self.u128()?;

        let mut products = BTreeMap::new();

        for _ in 0..self.count()? {
            let asset = self.asset()?;

            let limits = ProductLimits {
                units: self.units()?,

                max_order_lots: self.u64()?,

                max_order_cents: self.u128()?,

                max_position_cents: self.u128()?,
            };

            if products.insert(asset, limits).is_some() {
                return Err(Error::InvalidEncoding);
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

    fn intent(&mut self) -> Result<PaperIntent> {
        let LedgerEvent::Reserve(order) = self.nested()? else {
            return Err(Error::InvalidEncoding);
        };

        Ok(PaperIntent {
            order,

            proposal_id: self.string()?,

            leg_id: self.string()?,

            requested_expires_at: self.u64()?,
        })
    }

    fn market(&mut self) -> Result<MarketEvidence> {
        let venue = self.string()?;

        let sequence = self.u64()?;

        let complete = self.boolean()?;

        let mut marks = BTreeMap::new();

        for _ in 0..self.count()? {
            let asset = self.asset()?;

            let mark = MarketMark {
                units: self.units()?,

                ticks: self.u64()?,

                observed_at: self.u64()?,
            };

            if marks.insert(asset, mark).is_some() {
                return Err(Error::InvalidEncoding);
            }
        }

        Ok(MarketEvidence {
            venue,
            sequence,
            complete,
            marks,
        })
    }

    fn halt(&mut self) -> Result<HaltReason> {
        match self.u8()? {
            1 => Ok(HaltReason::ReservationConflict),

            2 => Ok(HaltReason::FillRejected),

            3 => Ok(HaltReason::TerminalRejected),

            _ => Err(Error::InvalidEncoding),
        }
    }
}

pub(super) fn encode(sequence: u64, event: &PaperEvent) -> Result<Vec<u8>> {
    let mut writer = Writer::default();

    writer.u64(sequence);

    match event {
        PaperEvent::Genesis(genesis) => {
            writer.u8(GENESIS);

            writer.nested(LedgerEvent::Genesis(genesis.ledger.clone()))?;

            writer.policy(&genesis.policy)?;
        }

        PaperEvent::Admit(command) => {
            writer.u8(ADMIT);

            writer.intent(&command.intent)?;

            writer.market(&command.market)?;

            writer.u64(command.now);
        }

        PaperEvent::Consume { intent, at } => {
            writer.u8(CONSUME);

            writer.intent(intent)?;

            writer.u64(*at);
        }

        PaperEvent::Fill(fill) => {
            writer.u8(FILL);

            writer.nested(LedgerEvent::Fill((**fill).clone()))?;
        }

        PaperEvent::Terminal(evidence) => {
            writer.u8(TERMINAL);

            writer.nested(LedgerEvent::Terminal((**evidence).clone()))?;
        }

        PaperEvent::Halt(reason) => {
            writer.u8(HALT);

            writer.halt(*reason);
        }
    }

    if writer.0.len() > MAX_LEDGER_RECORD_BYTES {
        return Err(Error::InvalidLength);
    }

    Ok(writer.0)
}

pub(super) fn decode(payload: &[u8]) -> Result<PaperEvent> {
    if payload.len() > MAX_LEDGER_RECORD_BYTES {
        return Err(Error::InvalidLength);
    }

    let mut reader = Reader { remaining: payload };

    // FrameJournal has already verified this sequence.
    let _sequence = reader.u64()?;

    let event = match reader.u8()? {
        GENESIS => {
            let LedgerEvent::Genesis(ledger) = reader.nested()? else {
                return Err(Error::InvalidEncoding);
            };

            PaperEvent::Genesis(Box::new(PaperGenesis {
                ledger,
                policy: reader.policy()?,
            }))
        }

        ADMIT => PaperEvent::Admit(Box::new(AdmissionCommand {
            intent: reader.intent()?,

            market: reader.market()?,

            now: reader.u64()?,
        })),

        CONSUME => PaperEvent::Consume {
            intent: Box::new(reader.intent()?),

            at: reader.u64()?,
        },

        FILL => {
            let LedgerEvent::Fill(fill) = reader.nested()? else {
                return Err(Error::InvalidEncoding);
            };

            PaperEvent::Fill(Box::new(fill))
        }

        TERMINAL => {
            let LedgerEvent::Terminal(evidence) = reader.nested()? else {
                return Err(Error::InvalidEncoding);
            };

            PaperEvent::Terminal(Box::new(evidence))
        }

        HALT => PaperEvent::Halt(reader.halt()?),

        _ => return Err(Error::InvalidEncoding),
    };

    if !reader.remaining.is_empty() {
        return Err(Error::InvalidEncoding);
    }

    Ok(event)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_asset_keeps_its_tag() {
        for (asset, tag) in Asset::ALL.into_iter().zip(1_u8..) {
            let mut writer = Writer(Vec::new());
            writer.asset(asset);
            assert_eq!(writer.0, [tag]);
            let mut reader = Reader { remaining: &[tag] };
            assert_eq!(reader.asset().unwrap(), asset);
        }
        for tag in [0, 7, 255] {
            let mut reader = Reader { remaining: &[tag] };
            assert!(matches!(reader.asset(), Err(Error::InvalidEncoding)));
        }
    }

    #[test]
    fn one_record_may_name_every_asset_and_no_more() {
        let mut writer = Writer(Vec::new());
        assert!(writer.count(Asset::ALL.len()).is_ok());
        assert!(writer.count(Asset::ALL.len() + 1).is_err());
        assert!(writer.count(0).is_err());
        let mut reader = Reader { remaining: &[6, 7] };
        assert_eq!(reader.count().unwrap(), 6);
        assert!(reader.count().is_err());
    }

    #[test]
    fn halt_event_round_trip() {
        let event = PaperEvent::Halt(HaltReason::FillRejected);

        let payload = encode(7, &event).unwrap();

        assert_eq!(decode(&payload).unwrap(), event,);
    }

    #[test]
    fn rejects_trailing_bytes() {
        let event = PaperEvent::Halt(HaltReason::TerminalRejected);

        let mut payload = encode(1, &event).unwrap();

        payload.push(255);

        assert!(matches!(decode(&payload), Err(Error::InvalidEncoding),));
    }
}
