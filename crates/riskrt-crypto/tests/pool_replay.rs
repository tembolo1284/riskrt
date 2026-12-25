#[path = "support/pools.rs"]
mod pools;
use pools::*;
use riskrt_crypto::collateral::*;

#[test]
fn every_prefix_recovers_and_continues() {
    let (o, e) = setup();
    let mut second = e.clone();
    second.sequence = 3;
    second.package.id = "basis-2".into();
    let commands = [e.clone(), release(&e), second];
    let mut b = Book::open(o.clone(), 2).unwrap();
    for cmd in &commands {
        b.apply(cmd.clone()).unwrap();
    }
    for cut in 0..=commands.len() {
        let mut recovered =
            Book::replay(o.clone(), 2, &commands[..cut], &b.records()[..cut]).unwrap();
        for cmd in &commands[cut..] {
            recovered.apply(cmd.clone()).unwrap();
        }
        assert_eq!(recovered.records(), b.records());
    }
}

#[test]
fn duplicates_return_original_receipts_without_reopening() {
    let (o, e) = setup();
    let mut b = Book::open(o, 1).unwrap();
    let held = b.apply(e.clone()).unwrap().clone();
    let done = b.apply(release(&e)).unwrap().clone();
    assert_eq!(b.apply(e.clone()), Ok(&held));
    assert_eq!(b.apply(release(&e)), Ok(&done));
    assert_eq!(b.view(), &done.after);
    assert_eq!(b.records().len(), 2);
}

#[test]
fn ambiguity_survives_expiry_and_replay() {
    let (o, e) = setup();
    let mut b = Book::open(o.clone(), 1).unwrap();
    let mut unknown = release(&e);
    unknown.action = Action::Freeze;
    let commands = [e.clone(), unknown];
    for cmd in &commands {
        b.apply(cmd.clone()).unwrap();
    }
    let mut recovered = Book::replay(o, 1, &commands, b.records()).unwrap();
    let mut close = release(&e);
    close.sequence = 3;
    close.at = u64::MAX;
    assert_eq!(recovered.apply(close), Err(Error::Frozen));
    assert!(recovered.view().active.as_ref().unwrap().frozen);
    assert_eq!(recovered.records(), b.records());
}

#[test]
fn altered_record_missing_tail_and_reordering_are_refused() {
    let (o, e) = setup();
    let commands = [e.clone(), release(&e)];
    let mut b = Book::open(o.clone(), 1).unwrap();
    for cmd in &commands {
        b.apply(cmd.clone()).unwrap();
    }
    let check = |rows: &[Record]| {
        assert_eq!(
            Book::replay(o.clone(), 1, &commands, rows).unwrap_err(),
            Error::Replay
        );
    };
    check(&b.records()[..1]);
    let mut bad = b.records().to_vec();
    bad[0].after.cash_free_atoms += 1;
    check(&bad);
    bad.clone_from_slice(b.records());
    bad[1].event.action = Action::ReleaseUnsent("other".into());
    check(&bad);
    bad.clone_from_slice(b.records());
    bad.reverse();
    check(&bad);
}

#[test]
fn changed_duplicate_gap_overlap_and_wrong_release_are_atomic() {
    let (o, e) = setup();
    let mut b = Book::open(o, 2).unwrap();
    let first = b.apply(e.clone()).unwrap().clone();
    let mut wrong = e.clone();
    wrong.package.spot_limit_ticks += 1;
    assert_eq!(b.apply(wrong.clone()), Err(Error::Conflict));
    assert_eq!(b.apply(release(&wrong)), Err(Error::Conflict));
    wrong.sequence = 3;
    assert_eq!(b.apply(wrong.clone()), Err(Error::Version));
    wrong.sequence = 2;
    wrong.package.id.push('x');
    assert_eq!(b.apply(wrong), Err(Error::Active));
    assert_eq!(b.records(), &[first]);
}

#[test]
fn expiry_stops_new_reservations_but_preserves_release() {
    let (o, mut e) = setup();
    let mut b = Book::open(o, 1).unwrap();
    e.at = b.view().valid_until;
    assert_eq!(b.apply(e.clone()), Err(Error::Time));
    e.at -= 1;
    b.apply(e.clone()).unwrap();
    let mut close = release(&e);
    close.at -= 1;
    assert_eq!(b.apply(close.clone()), Err(Error::Time));
    close.at += 2;
    b.apply(close).unwrap();
    assert!(b.view().active.is_none());
}

#[test]
fn capacity_never_strands_the_last_hold() {
    let (o, mut e) = setup();
    assert_eq!(Book::open(o.clone(), 0).unwrap_err(), Error::Capacity);
    let mut b = Book::open(o, 1).unwrap();
    b.apply(e.clone()).unwrap();
    b.apply(release(&e)).unwrap();
    e.sequence = 3;
    assert_eq!(b.apply(e.clone()), Err(Error::Duplicate));
    e.package.id.push('x');
    assert_eq!(b.apply(e), Err(Error::Capacity));
}

#[test]
fn a_release_reference_cannot_clear_two_packages() {
    let (o, mut e) = setup();
    let mut b = Book::open(o, 2).unwrap();
    b.apply(e.clone()).unwrap();
    b.apply(release(&e)).unwrap();
    e.sequence = 3;
    e.package.id.push('x');
    b.apply(e.clone()).unwrap();
    assert_eq!(b.apply(release(&e)), Err(Error::Duplicate));
    let mut wrong = release(&e);
    wrong.action = Action::ReleaseUnsent(String::new());
    assert_eq!(b.apply(wrong), Err(Error::Identity));
    assert!(b.view().active.is_some());
}
