use crate::common::{release, setup};
use riskrt_crypto::collateral::{
    Action,
    durable::{Checkpoint, packages::*},
};

pub fn fixture(cp: Checkpoint) -> (Config, Request, u64, String) {
    let (opening, e) = setup();
    let Action::ReleaseUnsent(proof) = release(&e).action else {
        unreachable!()
    };
    let leg = |name: &str| Leg {
        leg_id: name.into(),
        client_order_id: format!("order-{name}"),
        post_only: true,
    };
    let request = Request {
        version: 1,
        history: 73,
        policy_version: 7,
        proposal_id: "carry-1".into(),
        proposal_digest: [1; 32],
        proposed_at: e.at,
        requested_expires_at: e.at + 30,
        package: e.package,
        linear_limit_ticks: 9_100_000,
        spot: leg("spot"),
        linear: leg("linear"),
    };
    (
        Config {
            opening,
            capacity: 2,
            policy_version: 7,
            checkpoint: cp,
        },
        request,
        e.at,
        proof,
    )
}
