use super::{verdict::*, *};
use riskrt_crypto::funding::durable::{ReviewPolicy, Store};
use riskrt_funding::{Case, Evidence};

fn key(n: u8) -> [u8; 32] {
    SigningKey::from_bytes(&[n; 32]).verifying_key().to_bytes()
}
impl Lab {
    fn seed_case(&self, e: Evidence<'_>) {
        let mut r = Registry::create(&self.0, &self.1, policy()).unwrap();
        assert_eq!(r.ingest(e.archive[0], NOW).unwrap(), 3);
        assert!(matches!(r.ingest(e.dispute, NOW), Err(Error::ManualReview)));
    }
    fn case(&self, e: Evidence<'_>, sig: Option<[u8; 64]>) -> Result<Case, Error> {
        Case::open(&self.0, &self.1, policy(), NOW, e, sig)
    }
    fn journals(&self) -> [Vec<u8>; 2] {
        [&self.0, &self.1].map(|p| fs::read(p.join("review.bin")).unwrap())
    }
}
#[test]
fn reviewer_must_be_distinct_and_pinned_at_creation() {
    for k in [key(11), key(22), [0; 32]] {
        assert!(trust().with_reviewer(k).is_err())
    }
    assert!(policy().with_reviewer(key(44)).is_err());
    let l = Lab::new();
    drop(Registry::create(&l.0, &l.1, policy()).unwrap());
    let wrong = trust().with_reviewer(key(44)).unwrap();
    for t in [wrong, trust()] {
        assert!(Registry::recover(&l.0, &l.1, t, 0, NOW, &[]).is_err());
    }
    let p = packets();
    let text = P2.replace("settled", "correction");
    let e = evidence(&p[..1], &text);
    assert!(l.case(e, None).is_err());
    assert!(
        !Registry::recover(&l.0, &l.1, policy(), 0, NOW, &[])
            .unwrap()
            .suspended()
            .unwrap()
    );
    let old = Lab::new();
    drop(old.open());
    assert!(Registry::recover(&old.0, &old.1, policy(), 0, NOW, &[]).is_err());
}
#[test]
fn bad_authority_ticket_and_signature_do_not_write() {
    let p = packets();
    let text = P2.replace("settled", "correction");
    let e = evidence(&p[..1], &text);
    let l = Lab::new();
    l.seed_case(e);
    let before = l.journals();
    assert!(l.case(Evidence { ticket: 0, ..e }, None).is_err());
    assert!(l.case(Evidence { count: 2, ..e }, None).is_err());
    assert!(
        l.case(Evidence { ticket: 88, ..e }, None)
            .unwrap()
            .uphold(verdict())
            .is_err()
    );
    let mut c = l.case(e, None).unwrap();
    assert!(l.case(e, None).is_err());
    for n in [11, 22, 44] {
        let bad = SigningKey::from_bytes(&[n; 32])
            .sign(c.signing_bytes())
            .to_bytes();
        assert!(matches!(c.uphold(bad), Err(Error::Decision)));
    }
    let mut bad = verdict();
    bad[0] ^= 1;
    assert!(matches!(c.uphold(bad), Err(Error::Decision)));
    assert_eq!(c.status().unwrap().0, None);
    assert_eq!(l.journals(), before);
}
#[test]
fn external_verdict_is_final_idempotent_and_never_reopens() {
    let p = packets();
    let text = P2.replace("settled", "correction");
    let e = evidence(&p[..1], &text);
    let l = Lab::new();
    l.seed_case(e);
    let old = l.bytes();
    let before = l.journals();
    let sig = verdict();
    assert!(l.case(e, Some(sig)).is_err());
    let mut c = l.case(e, None).unwrap();
    let t = c.status().unwrap().1;
    assert_eq!((t.count, t.net), (3, -3750000000000001));
    assert!(c.uphold(sig).unwrap());
    let done = l.journals();
    for (new, prev) in done.iter().zip(before) {
        assert!(new.starts_with(&prev) && new.len() > prev.len());
    }
    assert!(!c.uphold(sig).unwrap());
    assert!(c.uphold([0; 64]).is_err());
    drop(c);
    assert!(l.case(e, None).is_err());
    assert!(Registry::recover(&l.0, &l.1, policy(), 3, NOW, e.archive).is_err());
    assert!(
        Registry::recover_suspended(&l.0, &l.1, policy(), 3, NOW, e.archive, e.dispute).is_err()
    );
    assert!(l.case(Evidence { ticket: 88, ..e }, Some(sig)).is_err());
    let mut c = l.case(e, Some(sig)).unwrap();
    assert_eq!(c.status().unwrap(), (Some(sig), t));
    assert!(!c.uphold(sig).unwrap());
    assert_eq!(l.journals(), done);
    assert_eq!(l.bytes(), old);
}
#[test]
fn equally_valid_reordered_source_cannot_reuse_decision() {
    let p = packets();
    let text = P2.replace("settled", "correction");
    let e = evidence(&p[..1], &text);
    let l = Lab::new();
    l.seed_case(e);
    l.case(e, None).unwrap().uphold(verdict()).unwrap();
    let mut rows: Vec<_> = P.lines().collect();
    rows.swap(2, 3);
    let s = rows.join("\n") + "\n";
    let other = [Delivery {
        funding: signed(&s, 11),
        ..p[0]
    }];
    let changed = Evidence {
        archive: &other,
        ..e
    };
    assert!(matches!(
        l.case(changed, Some(verdict())),
        Err(Error::Decision)
    ));
    assert!(l.case(e, Some(verdict())).is_ok());
}
#[test]
fn failed_closed_replay_for_truncation_divergence_and_rollback() {
    let p = packets();
    let text = P2.replace("settled", "correction");
    let e = evidence(&p[..1], &text);
    let l = Lab::new();
    l.seed_case(e);
    let old = l.journals();
    let sig = verdict();
    l.case(e, None).unwrap().uphold(sig).unwrap();
    let done = l.journals();
    let a = l.0.join("review.bin");
    let b = l.1.join("review.bin");
    fs::write(&b, &done[1][..done[1].len() - 1]).unwrap();
    assert!(l.case(e, Some(sig)).is_err());
    fs::write(&b, &old[1]).unwrap();
    assert!(l.case(e, Some(sig)).is_err());
    assert!(l.case(e, None).is_err());
    fs::write(&a, &old[0]).unwrap();
    assert!(l.case(e, Some(sig)).is_err());
    assert_eq!(l.journals(), old);
}
#[test]
fn matching_storage_claims_still_need_reviewer_authentication() {
    let p = packets();
    let text = P2.replace("settled", "correction");
    let e = evidence(&p[..1], &text);
    let l = Lab::new();
    l.seed_case(e);
    let mut id = [0; 128];
    id[..64].copy_from_slice(&e.dispute.funding.signature);
    id[64..].copy_from_slice(&e.dispute.cash.signature);
    let config = ReviewPolicy {
        reviewer: key(33),
        decision: None,
    };
    let mut raw = Store::open_signed(
        &l.0,
        &l.1,
        series(),
        [key(11), key(22)],
        Some((3, NOW)),
        Some(id),
        Some(config),
    )
    .unwrap();
    let mut claim = [0; 80];
    claim[..16].copy_from_slice(&87u128.to_be_bytes());
    assert!(raw.record_claim(claim).unwrap());
    assert!(raw.suspended().unwrap());
    drop(raw);
    assert!(matches!(l.case(e, Some([0; 64])), Err(Error::Decision)));
}
