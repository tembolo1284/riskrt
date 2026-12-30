use super::*;
use riskrt_crypto::funding::durable::{Failure, Store};

impl Lab {
    fn marks(&self) -> [PathBuf; 2] {
        [self.0.join("review.bin"), self.1.join("review.bin")]
    }
    fn snapshot(&self) -> [Vec<u8>; 2] {
        self.marks().map(|p| fs::read(p).unwrap())
    }
    fn stopped(&self, d: Delivery<'_>) -> Result<Registry, Error> {
        Registry::recover_suspended(&self.0, &self.1, trust(), 3, NOW, &packets()[..1], d)
    }
}

#[test]
fn every_trigger_freezes_only_its_own_history() {
    let [x, y] = packets();
    let a = P2.replace("settled", "correction");
    let c = M2.replace("settled", "reversal");
    let r = M2.replace("m3", "other");
    let duplicate = P2.replace("settled 2", "settled 3") + "230400 259200 f3 1\n";
    let change = |s: &str| {
        s.replace("f3 0", "f3 1")
            .replace("2 0 3750000000000002", "2 0 3750000000000003")
    };
    let p = change(P2);
    let m = change(M2);
    for disputed in [
        Delivery {
            funding: signed(&a, 11),
            ..y
        },
        Delivery {
            cash: signed(&c, 22),
            ..y
        },
        Delivery {
            cash: signed(&r, 22),
            ..y
        },
        Delivery {
            funding: signed(&duplicate, 11),
            ..y
        },
        Delivery {
            funding: signed(&p, 11),
            cash: signed(&m, 22),
            ..y
        },
    ] {
        let l = Lab::new();
        let mut b = l.open();
        b.ingest(x, NOW).unwrap();
        let old = l.bytes();
        let clear = l.snapshot();
        let t = b.view().unwrap();
        assert!(matches!(b.ingest(disputed, NOW), Err(Error::ManualReview)));
        assert!(b.suspended().unwrap());
        let sealed = l.snapshot();
        for i in 0..2 {
            assert!(sealed[i].len() > clear[i].len());
        }
        assert!(matches!(b.ingest(y, NOW), Err(Error::ManualReview)));
        drop(b);
        assert!(matches!(l.recover(3, &[x]), Err(Error::ManualReview)));
        let mut b = l.stopped(disputed).unwrap();
        assert!(b.suspended().unwrap());
        assert_eq!(b.view().unwrap(), t);
        for d in [x, y, disputed] {
            assert!(matches!(b.ingest(d, NOW), Err(Error::ManualReview)));
        }
        assert_eq!(l.snapshot(), sealed);
        assert_eq!(l.bytes(), old);
    }
}

#[test]
fn malformed_unbound_or_future_notice_cannot_suspend() {
    let [x, y] = packets();
    let l = Lab::new();
    let mut b = l.open();
    b.ingest(x, NOW).unwrap();
    let before = l.snapshot();
    let text = P2.replace("settled", "correction");
    let d = Delivery {
        funding: signed(&text, 11),
        ..y
    };
    let wrong = M2.replace(" a1 ", " other ");
    let bad = text.replace("f3 0", "f3 +0");
    let mut bogus = d;
    bogus.cash.signature[0] ^= 1;
    for input in [
        bogus,
        Delivery {
            cash: signed(&wrong, 22),
            ..d
        },
        Delivery {
            funding: signed(&bad, 11),
            ..d
        },
    ] {
        assert!(b.ingest(input, NOW).is_err());
    }
    assert!(b.ingest(d, NOW - 1).is_err());
    assert!(!b.suspended().unwrap());
    assert_eq!(l.snapshot(), before);
    assert_eq!(b.ingest(y, NOW).unwrap(), 1);
}

#[test]
fn first_delivery_can_stop_an_empty_history() {
    let l = Lab::new();
    let mut b = l.open();
    let s = M.replace("settled", "reversal");
    let x = packets()[0];
    let d = Delivery {
        cash: signed(&s, 22),
        ..x
    };
    assert!(matches!(b.ingest(d, NOW), Err(Error::ManualReview)));
    drop(b);
    let mut b = Registry::recover_suspended(&l.0, &l.1, trust(), 0, NOW, &[], d).unwrap();
    assert_eq!(b.view().unwrap().count, 0);
    assert!(matches!(b.ingest(x, NOW), Err(Error::ManualReview)));
}

#[test]
fn recovery_requires_original_dispute_count_and_accepted_sources() {
    let l = Lab::new();
    let [x, y] = packets();
    let mut b = l.open();
    b.ingest(x, NOW).unwrap();
    let p = P2.replace("settled", "correction");
    let d = Delivery {
        funding: signed(&p, 11),
        ..y
    };
    assert!(matches!(b.ingest(d, NOW), Err(Error::ManualReview)));
    drop(b);
    let before = l.snapshot();
    let other = M2.replace("settled", "reversal");
    assert!(
        l.stopped(Delivery {
            cash: signed(&other, 22),
            ..d
        })
        .is_err()
    );
    let mut fake = d;
    fake.funding.bytes = P2.as_bytes();
    assert!(matches!(l.stopped(fake), Err(Error::FundingSignature)));
    assert!(Registry::recover_suspended(&l.0, &l.1, trust(), 2, NOW, &[x], d).is_err());
    assert!(Registry::recover_suspended(&l.0, &l.1, trust(), 3, NOW, &[], d).is_err());
    assert!(Registry::recover_suspended(&l.0, &l.1, trust(), 3, NOW - 1, &[x], d).is_err());
    assert!(l.stopped(d).unwrap().suspended().unwrap());
    assert_eq!(l.snapshot(), before);
}

#[test]
fn one_or_two_rolled_back_markers_never_satisfy_retained_dispute() {
    let [x, y] = packets();
    let l = Lab::new();
    let mut b = l.open();
    b.ingest(x, NOW).unwrap();
    let clear = l.snapshot();
    let r = M2.replace("m3", "m9");
    let d = Delivery {
        cash: signed(&r, 22),
        ..y
    };
    assert!(matches!(b.ingest(d, NOW), Err(Error::ManualReview)));
    drop(b);
    let [a, c] = l.marks();
    let sealed = l.snapshot();
    fs::write(&c, &clear[1]).unwrap();
    assert!(l.recover(3, &[x]).is_err());
    assert!(l.stopped(d).is_err());
    fs::write(&a, &clear[0]).unwrap();
    assert!(matches!(
        l.stopped(d),
        Err(Error::Registry(Failure::Rollback))
    ));
    for (path, data) in l.marks().into_iter().zip(&sealed) {
        let mut corrupt = data.clone();
        let n = corrupt.len();
        corrupt[n - 1] ^= 1;
        fs::write(path, corrupt).unwrap();
    }
    assert!(l.stopped(d).is_err());
    fs::write(&a, &sealed[0]).unwrap();
    fs::write(&c, &sealed[1][..sealed[1].len() - 1]).unwrap();
    assert!(l.stopped(d).is_err());
    assert_eq!(fs::read(&c).unwrap().len(), sealed[1].len() - 1);
}

fn keys() -> [[u8; 32]; 2] {
    [11, 22].map(|i| SigningKey::from_bytes(&[i; 32]).verifying_key().to_bytes())
}

#[test]
fn a_stored_claim_is_not_proof_of_a_conflict() {
    let l = Lab::new();
    let [x, y] = packets();
    l.open().ingest(x, NOW).unwrap();
    let mut s = Store::guarded(&l.0, &l.1, series(), keys(), Some((3, NOW)), None).unwrap();
    let mut id = [0; 128];
    id[..64].copy_from_slice(&y.funding.signature);
    id[64..].copy_from_slice(&y.cash.signature);
    s.suspend(id).unwrap();
    drop(s);
    assert!(matches!(
        l.stopped(y),
        Err(Error::Registry(Failure::Diverged))
    ));
}

#[test]
fn profile_keys_ownership_and_missing_files_are_checked() {
    let l = Lab::new();
    let mut b = l.open();
    assert!(l.recover(0, &[]).is_err());
    drop(b);
    let [a, c] = keys();
    let swapped = Trust::new(series(), c, a).unwrap();
    assert!(Registry::recover(&l.0, &l.1, swapped, 0, NOW, &[]).is_err());
    assert!(Store::recover(&l.0, &l.1, series(), 0, NOW).is_err());
    b = l.recover(0, &[]).unwrap();
    let old = l.bytes();
    for path in l.marks() {
        fs::remove_file(path).unwrap();
    }
    assert!(b.ingest(packets()[0], NOW).is_err());
    drop(b);
    assert!(l.recover(0, &[]).is_err());
    assert_eq!(l.bytes(), old);
    let plain = Lab::new();
    drop(Store::create(&plain.0, &plain.1, series()).unwrap());
    assert!(plain.recover(0, &[]).is_err());
}
