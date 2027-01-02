use super::{Asset, CENT, Marks, Time};
use riskrt_crypto::ledger::durable::paper::{
    PaperCoordinator,
    equity::{
        Wallet,
        capacity::{
            Book,
            bracket::{Checks, Hold, Plan, Report},
        },
    },
};

impl Marks {
    /// Requery the same historical stream before each review, including retries.
    pub fn review_bracket(
        &mut self,
        p: &PaperCoordinator,
        b: &Book<'_>,
        wallet: Wallet,
        at: Time,
        checks: Checks<'_>,
        x: &Plan,
    ) -> Result<Report, Hold> {
        let o = self.bracket_observation(p, wallet, at, checks)?;
        b.review_bracket(p, &o.sample, o.ask, checks, x)
    }
}

use riskrt_crypto::ledger::durable::paper::equity::capacity::bracket::decisions::Observation;
impl Marks {
    /// Read both sides at the same historical instant, including on retry.
    pub fn bracket_observation<'a>(
        &mut self,
        p: &PaperCoordinator,
        w: Wallet,
        t: Time,
        checks: Checks<'a>,
    ) -> Result<Observation<'a>, Hold> {
        let sample = self.paper_equity(p, w, t).map_err(|_| Hold::Market)?;
        let m = self
            .mark(Asset::Btc, 0, t)
            .map_err(|_| Hold::Market)?
            .ok_or(Hold::Market)?;
        Ok(Observation {
            sample,
            ask: (m.top.ask / CENT, m.top.ask_size),
            mono: t.mono,
            error: self.error,
            age: m.book_age_ns,
            checks,
        })
    }
}
