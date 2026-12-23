#[path = "../fixtures/dirac_shared.rs"]
mod fixture;

use riskrt_planck::dirac::{
    DiracError,
    day_proposal_id,
    read_day_proposal,
    replay_deadline,
};

use fixture::{
    ACCOUNT_ID,
    RUN_ID,
    day_json,
    legacy_json,
};

fn proposal(
    sequence: u64,
) -> riskrt_planck::dirac::DayProposal {
    read_day_proposal(
        &day_json(sequence).unwrap(),
        RUN_ID,
        ACCOUNT_ID,
    )
    .unwrap()
}

#[test]
fn legacy_post_only_instruction_is_rejected() {
    let legacy =
        legacy_json(2).unwrap();

    assert!(matches!(
        read_day_proposal(
            &legacy,
            RUN_ID,
            ACCOUNT_ID,
        ),
        Err(
            DiracError::UnsupportedInstruction,
        )
    ));
}

#[test]
fn sequence_two_reproduces_exact_economics() {
    let candidate = proposal(2);

    assert_eq!(
        candidate.sequence(),
        2,
    );

    assert_eq!(
        candidate.lots(),
        10_000,
    );

    assert_eq!(
        candidate.limit_ticks(),
        9_000_000,
    );

    assert_eq!(
        candidate.instrument_id(),
        "CRYPTO:SPOT:BTC:USD",
    );
}

#[test]
fn day_identity_is_distinct_from_original() {
    let candidate = proposal(2);

    assert_ne!(
        candidate.proposal_id(),
        candidate.origin_id(),
    );

    assert_eq!(
        candidate.proposal_id(),
        day_proposal_id(
            candidate.origin_id(),
        )
        .unwrap(),
    );

    assert_eq!(
        candidate.client_order_id().len(),
        64,
    );
}

#[test]
fn repeated_reproduction_is_deterministic() {
    let first = proposal(2);

    let second = proposal(2);

    assert_eq!(
        first.proposal_id(),
        second.proposal_id(),
    );
}

#[test]
fn sequence_seven_has_an_independent_identity() {
    let first = proposal(2);

    let second = proposal(7);

    assert_ne!(
        first.proposal_id(),
        second.proposal_id(),
    );

    assert_ne!(
        first.approval_id(),
        second.approval_id(),
    );

    assert_ne!(
        first.client_order_id(),
        second.client_order_id(),
    );
}

#[test]
fn rejected_research_sequence_cannot_export() {
    assert!(
        day_json(3).is_err(),
    );

    assert!(
        day_json(4).is_err(),
    );

    assert!(
        day_json(6).is_err(),
    );
}

#[test]
fn wrong_run_is_rejected() {
    let document =
        day_json(2).unwrap();

    assert!(
        read_day_proposal(
            &document,
            "different-run",
            ACCOUNT_ID,
        )
        .is_err(),
    );
}

#[test]
fn wrong_account_is_rejected() {
    let document =
        day_json(2).unwrap();

    assert!(
        read_day_proposal(
            &document,
            RUN_ID,
            "different-account",
        )
        .is_err(),
    );
}

#[test]
fn changed_instruction_is_rejected() {
    let mut document: serde_json::Value =
        serde_json::from_str(
            &day_json(2).unwrap(),
        )
        .unwrap();

    document["instruction"] =
        serde_json::json!("post-only-gtc");

    assert!(matches!(
        read_day_proposal(
            &document.to_string(),
            RUN_ID,
            ACCOUNT_ID,
        ),
        Err(
            DiracError::UnsupportedInstruction,
        )
    ));
}

#[test]
fn changed_proposal_identity_is_rejected() {
    let mut document: serde_json::Value =
        serde_json::from_str(
            &day_json(2).unwrap(),
        )
        .unwrap();

    document["proposal_id"] =
        serde_json::json!(
            "0".repeat(64),
        );

    assert!(matches!(
        read_day_proposal(
            &document.to_string(),
            RUN_ID,
            ACCOUNT_ID,
        ),
        Err(
            DiracError::InvalidIdentity,
        )
    ));
}

#[test]
fn unknown_document_fields_are_rejected() {
    let mut document: serde_json::Value =
        serde_json::from_str(
            &day_json(2).unwrap(),
        )
        .unwrap();

    document["allow_live_execution"] =
        serde_json::json!(true);

    assert!(matches!(
        read_day_proposal(
            &document.to_string(),
            RUN_ID,
            ACCOUNT_ID,
        ),
        Err(
            DiracError::InvalidDocument,
        )
    ));
}

#[test]
fn replay_time_before_creation_is_rejected() {
    let candidate = proposal(2);

    assert!(matches!(
        replay_deadline(
            &candidate,
            candidate.created_at_ns() - 1,
            1_000,
        ),
        Err(
            DiracError::ReplayNotYetValid,
        )
    ));
}

#[test]
fn replay_expiry_is_exclusive() {
    let candidate = proposal(2);

    assert!(matches!(
        replay_deadline(
            &candidate,
            candidate.valid_until_ns(),
            1_000,
        ),
        Err(
            DiracError::ReplayExpired,
        )
    ));
}

#[test]
fn remaining_replay_lifetime_bounds_paper_expiry() {
    let candidate = proposal(2);

    let expiry = replay_deadline(
        &candidate,
        candidate.created_at_ns(),
        1_000,
    )
    .unwrap();

    assert_eq!(
        expiry,
        1_005,
    );

    let shortened = replay_deadline(
        &candidate,

        candidate.created_at_ns()
            + 1_500_000_000,

        1_000,
    )
    .unwrap();

    assert_eq!(
        shortened,
        1_003,
    );
}

#[test]
fn subsecond_remaining_lifetime_is_not_extended() {
    let candidate = proposal(2);

    assert!(matches!(
        replay_deadline(
            &candidate,
            candidate.valid_until_ns() - 1,
            1_000,
        ),
        Err(
            DiracError::ReplayLifetimeTooShort,
        )
    ));
}

#[test]
fn invalid_wall_clock_is_rejected() {
    let candidate = proposal(2);

    assert!(matches!(
        replay_deadline(
            &candidate,
            candidate.created_at_ns(),
            0,
        ),
        Err(
            DiracError::InvalidClock,
        )
    ));
}
