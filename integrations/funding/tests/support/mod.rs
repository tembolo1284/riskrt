// Synthetic paper statements. Independent Ed25519 vectors from Python cryptography.
#[path = "../../../../crates/riskrt-crypto/tests/support/funding.rs"]
mod sample;
use riskrt_crypto::funding::durable::Series;
use riskrt_funding::{Delivery, Signed, Trust};

pub const NOW: u64 = 288000;
pub const P:&str="R11S1 funding 1106 11 22 paper paper a1 p1 BTC-PERP BTC-USD perp 1 3 1 2 172800 259200 28800 USD 18
settled 3 12500000000000001 8750000000000000
172800 201600 f1 -12500000000000001
201600 230400 f2 8750000000000000
230400 259200 f3 0
";
pub const M:&str="R11S1 cash 1106 11 22 paper paper a1 p1 BTC-PERP BTC-USD perp 1 3 1 2 172800 259200 28800 USD 18
settled 3 12500000000000001 8750000000000000
230400 259200 f3 0 m3
172800 201600 f1 -12500000000000001 m1
201600 230400 f2 8750000000000000 m2
";
pub const P2:&str="R11S1 funding 1106 11 22 paper paper a1 p1 BTC-PERP BTC-USD perp 1 3 1 2 230400 288000 28800 USD 18
settled 2 0 3750000000000002
230400 259200 f3 0
259200 288000 f4 3750000000000002
";
pub const M2:&str="R11S1 cash 1106 11 22 paper paper a1 p1 BTC-PERP BTC-USD perp 1 3 1 2 230400 288000 28800 USD 18
settled 2 0 3750000000000002
259200 288000 f4 3750000000000002 m4
230400 259200 f3 0 m3
";

fn hex<const N: usize>(s: &str) -> [u8; N] {
    assert_eq!(s.len(), N * 2);
    std::array::from_fn(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
}
pub fn series() -> Series {
    Series {
        history: 1106,
        first: sample::sample().0,
    }
}
pub fn trust() -> Trust {
    Trust::new(
        series(),
        hex("66be7e332c7a453332bd9d0a7f7db055f5c5ef1a06ada66d98b39fb6810c473a"),
        hex("511c34a1a2cb521df16bb246b8de8e7997ce235c7e76b22a3d7503a24819dd8a"),
    )
    .unwrap()
}
pub fn packets() -> [Delivery<'static>; 2] {
    [
        Delivery {
            after: 172800,
            through: 259200,
            funding: Signed {
                bytes: P.as_bytes(),
                signature: hex(
                    "22e0beb3448059a097352a7be9bfcebc47a94744723f561de1834cd8f0f5bb762546dfe39f644cd25b4194be38daad7aef157f104c101b9d6f359bfe379a830b",
                ),
            },
            cash: Signed {
                bytes: M.as_bytes(),
                signature: hex(
                    "0c5ff87e6d7e896d787c299408896080b8d2fc3f5b496b95deee3000c0dc9349b9f521f9f7249373a0f9d0a572264ced1b6b21dd7aeb7d58656e14116e2ce908",
                ),
            },
        },
        Delivery {
            after: 230400,
            through: 288000,
            funding: Signed {
                bytes: P2.as_bytes(),
                signature: hex(
                    "4c318780997eae5e54a431dbd3a97c18b8a1df164010b99bb65bdd84654f162b3bedcebbe674b50f31006ca266eb001ddc1a82522603f753ca3badcff0c98d0a",
                ),
            },
            cash: Signed {
                bytes: M2.as_bytes(),
                signature: hex(
                    "4d1fb8dac4e20a343689452b72b49cfe1e1cf85f62c7f88062a06d519264e819ce469df67636aaf2191167577dcd19f03afbbb7e2a85fc4c9f6187bc13aaca0e",
                ),
            },
        },
    ]
}
