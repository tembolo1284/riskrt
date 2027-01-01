//! Historical BTC-USD long sizing on one flat paper observation.
//! Every amount except prices (cents) and quantities (E8) is in USD18.
use super::{History, Sample};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Long {
    pub lots: u64,
    pub entry_cents: u64,
    pub stop_cents: u64,
    pub slip_cents: u64,
    pub target_cents: u64,
    /// Proportional entry and exit fees, in that order. Explicit zero is valid.
    pub fees_bps: Option<[u16; 2]>,
}

/// Sensitivity cases only. No automatic tier selection or reset.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scale {
    Full,
    ThreeQuarters,
    Half,
    Quarter,
    Frozen,
}

impl Scale {
    pub(super) fn budget(self, e: u128) -> u128 {
        let k = match self {
            Self::Full => 4,
            Self::ThreeQuarters => 3,
            Self::Half => 2,
            Self::Quarter => 1,
            Self::Frozen => 0,
        };
        // 25 bp times k/4. The first term is integral, with no lost fraction.
        (e / 1600) * k + (e % 1600) * k / 1600
    }
}

#[derive(Debug)]
pub enum Failure {
    History(super::Error),
    NoSample,
    WrongSample,
    Busy,
    ZeroLots,
    Prices,
    MissingFees,
    FeeRate,
    Overflow,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    WithinModel,
    TradeBudget,
    Cash,
    Both,
    Frozen,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Assessment {
    pub history: u128,
    pub version: u64,
    pub observation: u64,
    pub proposal: Long,
    pub scale: Scale,
    pub equity: u128,
    pub estimate: Estimate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Estimate {
    pub budget: u128,
    pub principal: u128,
    pub entry_fee: u128,
    pub stop_gross: u128,
    pub exit_fee: u128,
    pub loss_per_lot: u128,
    pub loss: u128,
    /// Maximum under this trade budget and cash alone. Never an approval.
    pub max_lots: u64,
    pub outcome: Outcome,
}

impl History {
    /// Require the exact latest recorded sample. No mutation or order authority.
    pub fn size_long(
        &self,
        expected: &Sample,
        x: Long,
        scale: Scale,
    ) -> Result<Assessment, Failure> {
        self.check(false).map_err(Failure::History)?;
        let (s, r) = self.last.as_ref().ok_or(Failure::NoSample)?;
        if s != expected {
            return Err(Failure::WrongSample);
        }
        if !s.order.is_empty() || s.w.held != 0 || s.w.btc_e8 != 0 {
            return Err(Failure::Busy);
        }
        Ok(Assessment {
            history: self.p.history,
            version: self.p.version,
            observation: r.number(),
            proposal: x,
            scale,
            equity: r.equity(),
            estimate: calculate(r.equity(), x, scale)?,
        })
    }
}

pub(super) fn calculate(e: u128, x: Long, scale: Scale) -> Result<Estimate, Failure> {
    use Failure::*;
    if x.lots == 0 {
        return Err(ZeroLots);
    }
    if x.target_cents <= x.entry_cents
        || x.entry_cents <= x.stop_cents
        || x.stop_cents <= x.slip_cents
    {
        return Err(Prices);
    }
    let [buy, sell] = x.fees_bps.ok_or(MissingFees)?;
    if buy > 10000 || sell > 10000 {
        return Err(FeeRate);
    }
    // Per lot, cents * 10^8 fits in 91 bits and is divisible by 10^4.
    let price = |c: u64| u128::from(c) * 100_000_000;
    let entry = price(x.entry_cents);
    let stop = price(x.stop_cents - x.slip_cents);
    let fee_in = entry / 10000 * u128::from(buy);
    let fee_out = stop / 10000 * u128::from(sell);
    let cost = entry + fee_in;
    let loss_per_lot = cost - (stop - fee_out);
    let total = |n: u128| n.checked_mul(u128::from(x.lots)).ok_or(Overflow);
    let debit = total(cost)?;
    let loss = total(loss_per_lot)?;
    let budget = scale.budget(e);
    let bound = (budget / loss_per_lot).min(e / cost);
    let max_lots = u64::try_from(bound).unwrap_or(u64::MAX);
    let outcome = match (scale, loss > budget, debit > e) {
        (Scale::Frozen, _, _) => Outcome::Frozen,
        (_, true, true) => Outcome::Both,
        (_, true, false) => Outcome::TradeBudget,
        (_, false, true) => Outcome::Cash,
        (_, false, false) => Outcome::WithinModel,
    };
    Ok(Estimate {
        budget,
        principal: total(entry)?,
        entry_fee: total(fee_in)?,
        stop_gross: total(stop)?,
        exit_fee: total(fee_out)?,
        loss_per_lot,
        loss,
        max_lots,
        outcome,
    })
}

#[cfg(test)]
mod tests;
