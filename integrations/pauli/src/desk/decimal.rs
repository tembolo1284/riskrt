//! Plain nonnegative decimals, as Pauli writes them.
//!
//! Digits, then optionally a point and one to eighteen more
//! digits. No sign and no exponent. Nothing here uses floating
//! point.

const MAX_DECIMALS: usize = 18;
const MAX_TEXT: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Decimal {
    atoms: u128,

    /// Decimal places.
    scale: u32,
}

impl Decimal {
    pub(crate) const ZERO: Self = Self { atoms: 0, scale: 0 };

    pub(crate) fn parse(text: &str) -> Option<Self> {
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));

        let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());

        if whole.is_empty()
            || text.len() > MAX_TEXT
            || text.ends_with('.')
            || fraction.len() > MAX_DECIMALS
            || !digits(whole)
            || !digits(fraction)
        {
            return None;
        }

        let fraction = fraction.trim_end_matches('0');

        let mut atoms = 0_u128;

        for byte in whole.bytes().chain(fraction.bytes()) {
            atoms = atoms
                .checked_mul(10)?
                .checked_add(u128::from(byte - b'0'))?;
        }

        Some(Self {
            atoms,

            scale: u32::try_from(fraction.len()).ok()?,
        })
    }

    pub(crate) const fn is_zero(self) -> bool {
        self.atoms == 0
    }

    /// The same value with `scale` decimal places, when that
    /// is exact.
    pub(crate) fn exact_at(self, scale: u32) -> Option<u128> {
        let factor = 10_u128.checked_pow(scale.checked_sub(self.scale)?)?;

        self.atoms.checked_mul(factor)
    }

    /// The value at `scale` decimal places, rounded up.
    pub(crate) fn ceil_at(self, scale: u32) -> Option<u128> {
        if scale >= self.scale {
            return self.exact_at(scale);
        }

        let divisor = 10_u128.checked_pow(self.scale - scale)?;

        Some(self.atoms.div_ceil(divisor))
    }

    /// The value at `scale` decimal places, rounded down.
    pub(crate) fn floor_at(self, scale: u32) -> Option<u128> {
        if scale >= self.scale {
            return self.exact_at(scale);
        }

        let divisor = 10_u128.checked_pow(self.scale - scale)?;

        Some(self.atoms / divisor)
    }

    pub(crate) fn checked_add(self, other: Self) -> Option<Self> {
        let scale = self.scale.max(other.scale);

        let atoms = self.exact_at(scale)?.checked_add(other.exact_at(scale)?)?;

        Some(Self { atoms, scale })
    }

    /// The exact product.
    pub(crate) fn checked_mul(self, other: Self) -> Option<Self> {
        let atoms = self.atoms.checked_mul(other.atoms)?;

        let scale = self.scale.checked_add(other.scale)?;

        Some(Self { atoms, scale })
    }

    /// Exact comparison of `self` with `a + b`.
    pub(crate) fn is_sum_of(self, a: Self, b: Self) -> bool {
        let scale = self.scale.max(a.scale).max(b.scale);

        match (self.exact_at(scale), a.exact_at(scale), b.exact_at(scale)) {
            (Some(total), Some(a), Some(b)) => a.checked_add(b) == Some(total),
            _ => false,
        }
    }

    pub(crate) fn at_most(self, other: Self) -> bool {
        let scale = self.scale.max(other.scale);

        match (self.exact_at(scale), other.exact_at(scale)) {
            (Some(a), Some(b)) => a <= b,
            _ => false,
        }
    }

    /// Shortest exact decimal text.
    pub(crate) fn text(self) -> String {
        let digits = self.atoms.to_string();

        let scale = self.scale as usize;

        if scale == 0 {
            return digits;
        }

        let padded = format!("{digits:0>width$}", width = scale + 1);

        let (whole, fraction) = padded.split_at(padded.len() - scale);

        let fraction = fraction.trim_end_matches('0');

        if fraction.is_empty() {
            whole.to_owned()
        } else {
            format!("{whole}.{fraction}")
        }
    }
}

/// USD cents as decimal text with exactly two decimals.
pub(crate) fn usd(cents: u128) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

/// The inverse of [`usd`]. Exactly two decimals are required.
pub(crate) fn cents(text: &str) -> Option<u128> {
    let (_, fraction) = text.split_once('.')?;

    if fraction.len() != 2 {
        return None;
    }

    Decimal::parse(text)?.exact_at(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(text: &str) -> Decimal {
        Decimal::parse(text).unwrap()
    }

    #[test]
    fn parses_plain_decimals_only() {
        assert_eq!(decimal("0.015").text(), "0.015");
        assert_eq!(decimal("0.01500000").text(), "0.015");
        assert_eq!(decimal("100").text(), "100");
        assert_eq!(decimal("100.00").text(), "100");
        assert_eq!(decimal("0").text(), "0");
        assert!(decimal("0.000").is_zero());

        for bad in [
            "",
            ".",
            "1.",
            ".5",
            "-1",
            "+1",
            "1e6",
            "1,5",
            " 1",
            "1 ",
            "0x10",
            "1.2.3",
            "0.1234567890123456789",
        ] {
            assert_eq!(Decimal::parse(bad), None, "{bad:?}");
        }

        assert_eq!(Decimal::parse(&"9".repeat(65)), None);
        assert_eq!(Decimal::parse(&"9".repeat(40)), None);
    }

    #[test]
    fn rounds_in_the_stated_direction() {
        let value = decimal("0.000279761234567891");

        assert_eq!(value.ceil_at(8), Some(27_977));
        assert_eq!(value.floor_at(8), Some(27_976));
        assert_eq!(value.exact_at(8), None);
        assert_eq!(value.exact_at(18), Some(279_761_234_567_891));

        let exact = decimal("0.00163807");

        assert_eq!(exact.ceil_at(8), Some(163_807));
        assert_eq!(exact.floor_at(8), Some(163_807));

        assert_eq!(decimal("49280.8").ceil_at(2), Some(4_928_080));
        assert_eq!(decimal("59.831").ceil_at(2), Some(5_984));
        assert_eq!(decimal("59.831").floor_at(2), Some(5_983));
    }

    #[test]
    fn adds_and_compares_exactly() {
        let sum = decimal("0.1").checked_add(decimal("0.025")).unwrap();

        assert_eq!(sum.text(), "0.125");

        assert!(decimal("0.3").is_sum_of(decimal("0.250000000000000000"), decimal("0.05")));
        assert!(!decimal("0.3").is_sum_of(decimal("0.25"), decimal("0.06")));

        assert!(decimal("0.25").at_most(decimal("0.250")));
        assert!(!decimal("0.2501").at_most(decimal("0.25")));
    }

    #[test]
    fn writes_cents_as_two_decimal_dollars() {
        assert_eq!(usd(0), "0.00");
        assert_eq!(usd(5), "0.05");
        assert_eq!(usd(150_001), "1500.01");
        assert_eq!(usd(60_000_000), "600000.00");

        assert_eq!(cents("1500.01"), Some(150_001));
        assert_eq!(cents("0.00"), Some(0));
        assert_eq!(cents("1500"), None);
        assert_eq!(cents("1500.1"), None);
        assert_eq!(cents("1500.010"), None);
    }
}
