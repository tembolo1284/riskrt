//! Native DAY v2 reproduction for read-only portfolio diagnostics.
use super::{DiracError, read_day_proposal, replay_deadline};
use riskrt_crypto::{
    Asset, Units,
    ledger::durable::paper::{PaperCoordinator, portfolio::*},
};

#[derive(Debug)]
pub enum Failure {
    Proposal(DiracError),
    Portfolio(Block),
}

pub fn day_impact(
    paper: &PaperCoordinator,
    pin: &Cut,
    e: &Evidence,
    text: &str,
    run: &str,
    replay_ns: u64,
    now: u64,
) -> Result<Report, Failure> {
    if pin
        .scope
        .venue
        .strip_prefix("planck:")
        .is_none_or(str::is_empty)
    {
        return Err(Failure::Proposal(DiracError::WrongScope));
    }
    let p = read_day_proposal(text, run, &pin.scope.account_id).map_err(Failure::Proposal)?;
    p.validate_replay(replay_ns).map_err(Failure::Proposal)?;
    let deadline = replay_deadline(&p, replay_ns, now).map_err(Failure::Proposal)?;
    let b = Buy {
        id: p.proposal_id().into(),
        asset: Asset::Btc,
        units: Units {
            quantity_atoms: 1,
            quantity_scale: 8,
            price_atoms: 1,
            price_scale: 2,
        },
        lots: p.lots(),
        limit_ticks: p.limit_ticks(),
    };
    let mut r = paper
        .portfolio_impact(pin, e, &b, now)
        .map_err(Failure::Portfolio)?;
    r.expires = r.expires.min(deadline);
    Ok(r)
}
