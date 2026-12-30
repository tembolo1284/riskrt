// Public Python cryptography fixtures. No reviewer secret in the example.
use crate::support::{packets, trust};
use riskrt_funding::{Delivery, Evidence, Signed, Trust};

fn hex<const N: usize>(s: &str) -> [u8; N] {
    assert_eq!(s.len(), N * 2);
    std::array::from_fn(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
}
pub fn policy() -> Trust {
    trust()
        .with_reviewer(hex(
            "884b8857f4eaa1613c61504db34d4beaf346517a0e31de3cddd4d9b4201d9d0b",
        ))
        .unwrap()
}
pub fn verdict() -> [u8; 64] {
    hex(
        "79d3094e29f62e1c4fbbe6e8f6511b5644448c0b3eb65fce54db7696c0ff859c772986430f110bb12332faa1c7b8ea8d9a22af69314d520b82b09a606da20e0c",
    )
}
pub fn evidence<'a>(archive: &'a [Delivery<'a>], text: &'a str) -> Evidence<'a> {
    let signature = hex(
        "2b408050069b7cd92652c361ba312d58cf1f9aaf2e85a232e44fec8aff927482017f804b06b9b14a6f690a5733e4e4a5b19d224eb7e16137866b0dfe65a2c201",
    );
    let dispute = Delivery {
        funding: Signed {
            bytes: text.as_bytes(),
            signature,
        },
        ..packets()[1]
    };
    Evidence {
        ticket: 87,
        count: 3,
        archive,
        dispute,
    }
}
