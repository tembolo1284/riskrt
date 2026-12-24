#[path = "../fixtures/dirac_shared.rs"]
mod fixture;

use riskrt_planck::dirac::{
    DayProposal,
    DiracError,
    day_proposal_id,
    read_day_proposal,
    read_historical_day_proposal,
    replay_deadline,
};

use fixture::{
    ACCOUNT_ID,
    RUN_ID,
    day_json,
    historical_json,
    legacy_json,
};

fn proposal(sequence: u64) -> DayProposal {
    read_day_proposal(
        &day_json(sequence).unwrap(),
        RUN_ID,
        ACCOUNT_ID,
    )
    .unwrap()
}

#[test]
fn legacy_post_only_instruction_is_rejected() {
    let legacy = legacy_json(2).unwrap();

    assert!(matches!(
        read_day_proposal(
            &legacy,
            RUN_ID,
            ACCOUNT_ID,
        ),
        Err(DiracError::UnsupportedInstruction)
    ));
}

#[test]
fn sequence_two_reproduces_exact_economics() {
    let p = proposal(2);

    assert_eq!(p.sequence(), 2);
    assert_eq!(p.lots(), 10_000);
    assert_eq!(p.limit_ticks(), 9_000_000);

    assert_eq!(
        p.instrument_id(),
        "CRYPTO:SPOT:BTC:USD",
    );
}

#[test]
fn day_identity_is_distinct_from_original() {
    let p = proposal(2);

    assert_ne!(
        p.proposal_id(),
        p.origin_id(),
    );

    assert_eq!(
        p.proposal_id(),
        "7879b57e2b2a8465ee6f405f01ef6bb96eeb917932f358025b27b2f014933310",
    );

    assert_eq!(
        p.origin_id(),
        "c13970d8fcc17ccd9d5400f86ee2d54a871ce83d19cf7a237285d836e95ac4ee",
    );

    assert_ne!(
        p.proposal_id(),
        day_proposal_id(p.origin_id()).unwrap(),
    );

    assert_eq!(
        p.client_order_id().len(),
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

    assert_eq!(
        second.proposal_id(),
        "0f31350bbd4125fcfd67a94113ea8a2cb91c93d0e5c79cd8795f34a64e725b03",
    );
}

#[test]
fn rejected_research_sequence_cannot_export() {
    assert!(day_json(3).is_err());
    assert!(day_json(4).is_err());
    assert!(day_json(6).is_err());
}

#[test]
fn wrong_run_is_rejected() {
    let document = day_json(2).unwrap();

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
    let document = day_json(2).unwrap();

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
        Err(DiracError::UnsupportedInstruction)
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
        serde_json::json!("0".repeat(64));

    assert!(matches!(
        read_day_proposal(
            &document.to_string(),
            RUN_ID,
            ACCOUNT_ID,
        ),
        Err(DiracError::InvalidIdentity)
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
        Err(DiracError::InvalidDocument)
    ));
}

#[test]
fn replay_time_before_creation_is_rejected() {
    let p = proposal(2);

    assert!(matches!(
        replay_deadline(
            &p,
            p.created_at_ns() - 1,
            1_000,
        ),
        Err(DiracError::ReplayNotYetValid)
    ));
}

#[test]
fn replay_expiry_is_exclusive() {
    let p = proposal(2);

    assert!(matches!(
        replay_deadline(
            &p,
            p.valid_until_ns(),
            1_000,
        ),
        Err(DiracError::ReplayExpired)
    ));
}

#[test]
fn remaining_replay_lifetime_bounds_paper_expiry() {
    let p = proposal(2);

    let expiry = replay_deadline(
        &p,
        p.created_at_ns(),
        1_000,
    )
    .unwrap();

    assert_eq!(expiry, 1_005);

    let shortened = replay_deadline(
        &p,
        p.created_at_ns() + 1_500_000_000,
        1_000,
    )
    .unwrap();

    assert_eq!(shortened, 1_003);
}

#[test]
fn subsecond_remaining_lifetime_is_not_extended() {
    let p = proposal(2);

    assert!(matches!(
        replay_deadline(
            &p,
            p.valid_until_ns() - 1,
            1_000,
        ),
        Err(DiracError::ReplayLifetimeTooShort)
    ));
}

#[test]
fn invalid_wall_clock_is_rejected() {
    let p = proposal(2);

    assert!(matches!(
        replay_deadline(
            &p,
            p.created_at_ns(),
            0,
        ),
        Err(DiracError::InvalidClock)
    ));
}

#[test]
fn historical_wrapper_is_readable_but_not_new_admission() {
    let text = historical_json(2).unwrap();

    assert!(matches!(
        read_day_proposal(
            &text,
            RUN_ID,
            ACCOUNT_ID,
        ),
        Err(DiracError::UnsupportedInstruction)
    ));

    let old = read_historical_day_proposal(
        &text,
        RUN_ID,
        ACCOUNT_ID,
    )
    .unwrap();

    assert_eq!(
        old.proposal_id(),
        "236715e26a5a77a97836cfeaca6a331cd72d5ca4ea225d4e5cac2d8c60dda072",
    );

    assert_eq!(
        old.origin_id(),
        proposal(2).origin_id(),
    );

    assert_eq!(
        (
            old.sequence(),
            old.lots(),
            old.limit_ticks(),
        ),
        (2, 10_000, 9_000_000),
    );

    assert!(
        read_historical_day_proposal(
            &day_json(2).unwrap(),
            RUN_ID,
            ACCOUNT_ID,
        )
        .is_err(),
    );
}

#[test]
fn historical_wrapper_tampering_is_rejected() {
    let mut document: serde_json::Value =
        serde_json::from_str(
            &historical_json(7).unwrap(),
        )
        .unwrap();

    document["proposal_id"] =
        serde_json::json!("0".repeat(64));

    assert!(matches!(
        read_historical_day_proposal(
            &document.to_string(),
            RUN_ID,
            ACCOUNT_ID,
        ),
        Err(DiracError::InvalidIdentity)
    ));
}

#[test]
fn native_basis_economics_cannot_be_changed() {
    let mut document: serde_json::Value =
        serde_json::from_str(
            &day_json(2).unwrap(),
        )
        .unwrap();

    document["recorded_basis"]["quantity_lots"] =
        serde_json::json!("10001");

    assert!(
        read_day_proposal(
            &document.to_string(),
            RUN_ID,
            ACCOUNT_ID,
        )
        .is_err(),
    );
}

#[test]
fn native_post_only_cannot_be_enabled() {
    let mut document: serde_json::Value =
        serde_json::from_str(
            &day_json(2).unwrap(),
        )
        .unwrap();

    document["post_only"] =
        serde_json::json!(true);

    assert!(matches!(
        read_day_proposal(
            &document.to_string(),
            RUN_ID,
            ACCOUNT_ID,
        ),
        Err(DiracError::UnsupportedInstruction)
    ));
}

#[test]
fn independent_replay_clock_checks_age_and_expiry() {
    let p = proposal(2);

    p.validate_replay(
        1_704_067_201_001_000_000,
    )
    .unwrap();

    assert!(matches!(
        p.validate_replay(
            1_704_067_202_000_000_001,
        ),
        Err(DiracError::StaleReplayInput)
    ));

    assert!(matches!(
        p.validate_replay(
            1_704_067_206_001_000_000,
        ),
        Err(DiracError::ReplayExpired)
    ));

    assert!(matches!(
        p.validate_replay(
            1_704_067_201_000_999_999,
        ),
        Err(DiracError::ReplayNotYetValid)
    ));
}

#[test]
fn native_fixture_bytes_match_exporter() {
    use sha2::{Digest, Sha256};

    for (sequence, expected) in [
        (
            2,
            "0f527afc02ad47bd39a934baa8b1e13166064c0f6815c27462904168e107c131",
        ),
        (
            7,
            "cdb0305b54b7d3d60f4f8655c6793015cffdcc7c562a2183f75d15f3f9473574",
        ),
    ] {
        let text = day_json(sequence).unwrap();

        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(text.as_bytes()),
            ),
            expected,
        );
    }
}
