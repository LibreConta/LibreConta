use std::fmt;
use std::iter::Sum;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::decimal::{divide, parse_fixed, write_fixed};
use crate::{Error, Result};

/// An amount in hundredths of the currency unit (bani for RON).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct Money(i64);

impl Money {
    pub const ZERO: Money = Money(0);

    pub const fn from_bani(bani: i64) -> Self {
        Money(bani)
    }

    pub const fn bani(self) -> i64 {
        self.0
    }

    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    pub const fn is_negative(self) -> bool {
        self.0 < 0
    }

    pub const fn abs(self) -> Self {
        Money(self.0.abs())
    }

    /// `self * numerator / denominator`, rounded half away from zero.
    pub(crate) fn scaled(self, numerator: i64, denominator: i64) -> Result<Self> {
        let sign = if denominator < 0 { -1 } else { 1 };
        let product = i128::from(self.0) * i128::from(numerator) * sign;
        i64::try_from(divide(product, i128::from(denominator) * sign))
            .map(Money)
            .map_err(|_| Error::TooLarge)
    }
}

/// Ten thousand million lei. Millions of such amounts still fit into a sum.
pub(crate) const MAX_AMOUNT: Money = Money(1_000_000_000_000);

impl Money {
    /// The amount, when it is not beyond what one operation can carry.
    pub(crate) fn limited(self) -> Result<Money> {
        if self.0.unsigned_abs() > MAX_AMOUNT.0.unsigned_abs() {
            return Err(Error::TooLarge);
        }
        Ok(self)
    }
}

impl FromStr for Money {
    type Err = Error;

    /// Accepts `1234.56`, `1234,56`, `1.234,56` and `1 234,56`.
    fn from_str(text: &str) -> Result<Self> {
        let amount = parse_fixed(text, 2)
            .map(Money)
            .ok_or_else(|| Error::InvalidAmount(text.to_owned()))?;
        amount.limited()
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_fixed(f, self.0, 2)
    }
}

impl Serialize for Money {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Money {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

impl Add for Money {
    type Output = Money;
    fn add(self, other: Money) -> Money {
        Money(self.0 + other.0)
    }
}

impl Sub for Money {
    type Output = Money;
    fn sub(self, other: Money) -> Money {
        Money(self.0 - other.0)
    }
}

impl Neg for Money {
    type Output = Money;
    fn neg(self) -> Money {
        Money(-self.0)
    }
}

impl AddAssign for Money {
    fn add_assign(&mut self, other: Money) {
        self.0 += other.0;
    }
}

impl SubAssign for Money {
    fn sub_assign(&mut self, other: Money) {
        self.0 -= other.0;
    }
}

impl Sum for Money {
    fn sum<I: Iterator<Item = Money>>(iter: I) -> Money {
        iter.fold(Money::ZERO, Add::add)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_romanian_and_plain_notation() {
        for (text, bani) in [
            ("0", 0),
            ("12", 1200),
            ("12.5", 1250),
            ("1234,56", 123_456),
            ("1.234,56", 123_456),
            ("1 234,56", 123_456),
            ("-0,01", -1),
        ] {
            assert_eq!(text.parse::<Money>().unwrap().bani(), bani, "{text}");
        }
    }

    #[test]
    fn rejects_malformed_amounts() {
        for text in [
            "",
            "-",
            "abc",
            "1,234",
            "1.2.3",
            "99999999999999999999",
            "1,2,3",
        ] {
            assert!(text.parse::<Money>().is_err(), "{text}");
        }
    }

    #[test]
    fn display_round_trips() {
        for bani in [0, 1, -1, 99, 100, -12_345] {
            let money = Money::from_bani(bani);
            assert_eq!(money.to_string().parse::<Money>().unwrap(), money);
        }
    }
}
