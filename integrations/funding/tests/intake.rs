#![cfg(unix)]
#[path = "intake/decision.rs"]
mod decision;
#[path = "intake/review.rs"]
mod review;
mod support;
#[path = "support/verdict.rs"]
mod verdict;
use ed25519_dalek::{Signer, SigningKey};
use riskrt_funding::{Delivery, Error, Registry, Signed, Trust};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
use support::*;

fn signed(text: &str, seed: u8) -> Signed<'_> {
    let bytes = text.as_bytes();
    Signed {
        bytes,
        signature: SigningKey::from_bytes(&[seed; 32]).sign(bytes).to_bytes(),
    }
}
struct Lab(PathBuf, PathBuf);
impl Lab {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "r11s-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root.join("primary"), root.join("copy"))
    }
    fn open(&self) -> Registry {
        Registry::create(&self.0, &self.1, trust()).unwrap()
    }
    fn recover(&self, n: usize, d: &[Delivery<'_>]) -> Result<Registry, Error> {
        Registry::recover(&self.0, &self.1, trust(), n, NOW, d)
    }
    fn bytes(&self) -> [Vec<u8>; 2] {
        [self.0.join("events.bin"), self.1.join("retained.bin")].map(|p| fs::read(p).unwrap())
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

#[test]
fn external_vectors_overlap_and_retry() {
    let [x, y] = packets();
    let l = Lab::new();
    let mut b = l.open();
    assert_eq!(b.ingest(x, NOW).unwrap(), 3);
    drop(b);
    let mut b = l.recover(3, &[x]).unwrap();
    assert_eq!(b.ingest(y, NOW).unwrap(), 1);
    drop(b);
    let old = l.bytes();
    let mut b = l.recover(4, &[x, y]).unwrap();
    assert_eq!(b.ingest(x, NOW).unwrap(), 0);
    assert_eq!(b.ingest(y, NOW).unwrap(), 0);
    assert_eq!(b.view().unwrap().net, 1);
    assert_eq!(l.bytes(), old)
}

#[test]
fn independent_keys_and_both_signatures_required() {
    let key = SigningKey::from_bytes(&[11; 32]).verifying_key().to_bytes();
    assert!(Trust::new(series(), key, key).is_err());
    assert!(Trust::new(series(), key, [0; 32]).is_err());
    let [x, _] = packets();
    let l = Lab::new();
    let mut b = l.open();
    let old = l.bytes();
    let mut d = x;
    d.funding.signature[1] ^= 1;
    assert!(matches!(b.ingest(d, NOW), Err(Error::FundingSignature)));
    let mut d = x;
    d.cash.bytes = P.as_bytes();
    assert!(matches!(b.ingest(d, NOW), Err(Error::CashSignature)));
    let mut d = x;
    d.cash = signed(M, 11);
    assert!(matches!(b.ingest(d, NOW), Err(Error::CashSignature)));
    let mut d = x;
    std::mem::swap(&mut d.cash, &mut d.funding);
    assert!(b.ingest(d, NOW).is_err());
    assert_eq!(l.bytes(), old)
}

#[test]
fn signed_but_wrong_scope_or_cut() {
    let l = Lab::new();
    let mut b = l.open();
    let old = l.bytes();
    for (from, to) in [
        ("funding", "cash"),
        ("1106", "1107"),
        ("11 22", "11 23"),
        (" a1 ", " b1 "),
        (" p1 ", " p2 "),
        ("BTC-PERP", "ETH-PERP"),
        ("BTC-USD", "LINK-USD"),
        ("1 3 1 2", "1 3 1 6"),
        ("28800 USD", "3600 USD"),
        ("USD 18", "USD 8"),
        ("paper", "live"),
    ] {
        let s = P.replace(from, to);
        let mut d = packets()[0];
        d.funding = signed(&s, 11);
        assert!(matches!(b.ingest(d, NOW), Err(Error::Binding)))
    }
    let mut d = packets()[0];
    d.through -= 28800;
    assert!(matches!(b.ingest(d, NOW), Err(Error::Binding)));
    assert!(b.ingest(packets()[0], 259199).is_err());
    assert_eq!(l.bytes(), old)
}

#[test]
fn malformed_even_when_signed() {
    let l = Lab::new();
    let mut b = l.open();
    let old = l.bytes();
    for s in [
        P.replace("settled", "pending"),
        P.replace("settled", "forecast"),
        P.replace("f3 0", "f3 -0"),
        P.replace("f3 0", "f3 +0"),
        P.replace("f3 0", "f3 00"),
        P.replace("f3 0", "f3 1.0"),
        P.replace("f3 0", "f3 170141183460469231731687303715884105728"),
        P.replace("f3", ""),
        P.replace("f3", &"x".repeat(129)),
        P.replace("f3", "f3 extra"),
        P.replace("settled 3", "settled 8193"),
        P.replace("settled 3", "settled 2"),
        P.trim_end().to_owned(),
        format!("{P}\n"),
        P.replace('\n', "\r\n"),
    ] {
        let mut d = packets()[0];
        d.funding = signed(&s, 11);
        assert!(b.ingest(d, NOW).is_err(), "{s}");
    }
    let huge = vec![0; 3 * 1024 * 1024 + 1];
    let mut d = packets()[0];
    d.cash.bytes = &huge;
    assert!(matches!(b.ingest(d, NOW), Err(Error::Size)));
    assert_eq!(l.bytes(), old)
}

#[test]
fn two_valid_signatures_still_require_reconciliation() {
    let l = Lab::new();
    let mut b = l.open();
    let old = l.bytes();
    for s in [
        M.replace("f3 0", "f3 1"),
        M.replace("m2", "m1"),
        M.replace("8750000000000000", "0"),
        M.replace("f2", "changed"),
        M.replace("230400 259200", "230401 259200"),
    ] {
        let mut d = packets()[0];
        d.cash = signed(&s, 22);
        assert!(matches!(b.ingest(d, NOW), Err(Error::Registry(_))))
    }
    assert_eq!(l.bytes(), old)
}

#[test]
fn signed_corrections_and_rewritten_overlap_block_the_whole_suffix() {
    let [x, y] = packets();
    let l = Lab::new();
    let mut b = l.open();
    b.ingest(x, NOW).unwrap();
    let old = l.bytes();
    let a = P2.replace("settled", "correction");
    let c = M2.replace("settled", "reversal");
    let replacement = M2.replace("m3", "other");
    let change = |s: &str| {
        s.replace("f3 0", "f3 1")
            .replace("2 0 3750000000000002", "2 0 3750000000000003")
    };
    let p = change(P2);
    let m = change(M2);
    for d in [
        Delivery {
            funding: signed(&a, 11),
            ..y
        },
        Delivery {
            cash: signed(&c, 22),
            ..y
        },
        Delivery {
            cash: signed(&replacement, 22),
            ..y
        },
        Delivery {
            funding: signed(&p, 11),
            cash: signed(&m, 22),
            ..y
        },
    ] {
        assert!(matches!(b.ingest(d, NOW), Err(Error::ManualReview)));
        assert_eq!(l.bytes(), old);
        assert_eq!(b.view().unwrap().count, 3)
    }
}

#[test]
fn recovery_needs_every_extension_and_original_bytes_for_each_signature() {
    let [x, y] = packets();
    let l = Lab::new();
    let mut b = l.open();
    b.ingest(x, NOW).unwrap();
    b.ingest(y, NOW).unwrap();
    drop(b);
    let old = l.bytes();
    let mut bad = y;
    bad.cash.signature[0] ^= 1;
    for archive in [
        vec![],
        vec![x],
        vec![y],
        vec![y, x],
        vec![x, x, y],
        vec![x, bad],
    ] {
        assert!(l.recover(0, &archive).is_err());
    }
    assert!(l.recover(5, &[x, y]).is_err());
    assert_eq!(l.bytes(), old);
    assert_eq!(l.recover(4, &[x, y]).unwrap().view().unwrap().count, 4)
}

#[test]
fn complete_replacement_of_both_journals_disagrees_with_retained_sources() {
    let [x, y] = packets();
    let l = Lab::new();
    let mut b = l.open();
    let s = M.replace("m1", "z1");
    let altered = Delivery {
        cash: signed(&s, 22),
        ..x
    };
    b.ingest(altered, NOW).unwrap();
    b.ingest(y, NOW).unwrap();
    drop(b);
    assert_eq!(l.recover(4, &[altered, y]).unwrap().view().unwrap().net, 1);
    let old = l.bytes();
    assert!(matches!(l.recover(4, &[x, y]), Err(Error::Archive)));
    assert_eq!(old, l.bytes())
}

#[test]
fn signed_minimum_amount_is_exact() {
    let l = Lab::new();
    let mut b = l.open();
    let change = |s: &str| {
        s.replace("12500000000000001", &i128::MIN.unsigned_abs().to_string())
            .replace("8750000000000000", "0")
    };
    let p = change(P);
    let m = change(M);
    let x = Delivery {
        funding: signed(&p, 11),
        cash: signed(&m, 22),
        ..packets()[0]
    };
    b.ingest(x, NOW).unwrap();
    drop(b);
    let t = l.recover(3, &[x]).unwrap().view().unwrap();
    assert_eq!((t.debit, t.credit, t.net), (1u128 << 127, 0, i128::MIN));
}
#[path = "../../../crates/riskrt-crypto/tests/support/checkpoints.rs"]
mod common;
#[path = "intake/joint.rs"]
mod joint;
#[path = "../../../crates/riskrt-crypto/tests/support/linear_case.rs"]
mod linear_case;
#[path = "../../../crates/riskrt-crypto/tests/support/packages.rs"]
mod seed;
