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
        let s = self.paper_equity(p, wallet, at).map_err(|_| Hold::Market)?;
        let t = self
            .mark(Asset::Btc, 0, at)
            .map_err(|_| Hold::Market)?
            .ok_or(Hold::Market)?
            .top;
        b.review_bracket(p, &s, (t.ask / CENT, t.ask_size), checks, x)
    }
}
