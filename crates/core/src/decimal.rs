use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::money::Money;
use crate::{Error, Result};

/// A number with `PLACES` decimals, at least one, kept as a count of its smallest unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct Decimal<const PLACES: u32>(i64);

pub type Quantity = Decimal<3>;
pub type Price = Decimal<4>;
pub type Percent = Decimal<2>;

impl<const PLACES: u32> Decimal<PLACES> {
    pub const ZERO: Self = Decimal(0);

    pub const fn from_units(units: i64) -> Self {
        Decimal(units)
    }

    pub const fn units(self) -> i64 {
        self.0
    }

    pub const fn is_negative(self) -> bool {
        self.0 < 0
    }

    /// The product for a report, which shows what is stored: one above the limit of an
    /// operation is shown as it is, and never stops the page.
    pub(crate) fn times_shown<const OTHER: u32>(self, other: Decimal<OTHER>) -> Money {
        let product = i128::from(self.0) * i128::from(other.0);
        let scale = 10_i128.pow((PLACES + OTHER).saturating_sub(2));
        let bani = divide(product, scale);
        Money::from_bani(i64::try_from(bani).unwrap_or(if bani < 0 { i64::MIN } else { i64::MAX }))
    }

    /// The product as money, rounded half away from zero. Refused when it is beyond what one
    /// operation can carry, so that the sums of many products still fit.
    pub fn times<const OTHER: u32>(self, other: Decimal<OTHER>) -> Result<Money> {
        let product = i128::from(self.0) * i128::from(other.0);
        let places = PLACES + OTHER;
        let bani = if places >= 2 {
            Some(divide(product, 10_i128.pow(places - 2)))
        } else {
            product.checked_mul(10_i128.pow(2 - places))
        };
        bani.and_then(|b| i64::try_from(b).ok())
            .map(Money::from_bani)
            .ok_or(Error::TooLarge)?
            .limited()
    }

    /// `self * numerator / denominator`, rounded half away from zero.
    /// The denominator is positive.
    pub(crate) fn scaled(self, numerator: i64, denominator: i64) -> Result<Self> {
        let product = i128::from(self.0) * i128::from(numerator);
        i64::try_from(divide(product, i128::from(denominator)))
            .map(Decimal)
            .map_err(|_| Error::TooLarge)
    }
}

/// Rounds half away from zero. The divisor is positive.
pub(crate) fn divide(value: i128, divisor: i128) -> i128 {
    let half = divisor / 2;
    (value + if value < 0 { -half } else { half }) / divisor
}

/// Accepts `1234.56`, `1234,56`, `1.234,56` and `1 234,56`, with at most `places` decimals.
pub(crate) fn parse_fixed(text: &str, places: u32) -> Option<i64> {
    let cleaned: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let (negative, digits) = match cleaned.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, cleaned.as_str()),
    };
    let (whole, fraction) = if let Some((whole, fraction)) = digits.rsplit_once(',') {
        (whole.replace('.', ""), fraction)
    } else if let Some((whole, fraction)) = digits.rsplit_once('.') {
        (whole.to_owned(), fraction)
    } else {
        (digits.to_owned(), "")
    };
    let numeric = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let width = places as usize;
    if whole.is_empty() || !numeric(&whole) || !numeric(fraction) || fraction.len() > width {
        return None;
    }
    let whole: i64 = whole.parse().ok()?;
    let fraction: i64 = format!("0{fraction:0<width$}").parse().ok()?;
    let units = whole
        .checked_mul(10_i64.pow(places))
        .and_then(|w| w.checked_add(fraction))?;
    Some(if negative { -units } else { units })
}

pub(crate) fn write_fixed(f: &mut fmt::Formatter<'_>, units: i64, places: u32) -> fmt::Result {
    let sign = if units < 0 { "-" } else { "" };
    let scale = 10_u64.pow(places);
    let units = units.unsigned_abs();
    let width = places as usize;
    write!(f, "{sign}{}.{:0width$}", units / scale, units % scale)
}

impl<const PLACES: u32> FromStr for Decimal<PLACES> {
    type Err = Error;
    fn from_str(text: &str) -> Result<Self> {
        parse_fixed(text, PLACES)
            .map(Decimal)
            .ok_or_else(|| Error::InvalidNumber(text.to_owned()))
    }
}

impl<const PLACES: u32> fmt::Display for Decimal<PLACES> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_fixed(f, self.0, PLACES)
    }
}

impl<const PLACES: u32> Serialize for Decimal<PLACES> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de, const PLACES: u32> Deserialize<'de> for Decimal<PLACES> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn quantity(text: &str) -> Quantity {
        text.parse().unwrap()
    }

    fn price(text: &str) -> Price {
        text.parse().unwrap()
    }

    #[test]
    fn parses_and_displays_its_own_number_of_decimals() {
        assert_eq!(quantity("1.000").units(), 1_000);
        assert_eq!(quantity("1.234,5").units(), 1_234_500);
        assert_eq!(price("33,3333").units(), 333_333);
        assert_eq!(price("-0.0001").to_string(), "-0.0001");
        assert_eq!(quantity("2").to_string(), "2.000");
        for text in ["", "-", "abc", "1.2345", "1,2,3", "9999999999999999999"] {
            assert!(text.parse::<Quantity>().is_err(), "{text}");
        }
        for units in [0, 1, -1, 9_999, -12_345_678] {
            let value = Price::from_units(units);
            assert_eq!(price(&value.to_string()), value);
        }
    }

    #[test]
    fn product_is_money_rounded_half_away_from_zero() {
        for (q, p, bani) in [
            ("3.000", "33.3333", 10_000),
            ("1", "0.005", 1),
            ("1", "0.0049", 0),
            ("-1", "0.005", -1),
            ("-1", "0.0049", 0),
            ("0.5", "0.01", 1),
            ("1234.567", "8.9012", 1_098_913),
        ] {
            let money = quantity(q).times(price(p)).unwrap();
            assert_eq!(money, Money::from_bani(bani), "{q} x {p}");
        }
        let huge = Price::from_units(i64::MAX);
        assert!(matches!(
            Quantity::from_units(i64::MAX).times(huge),
            Err(Error::TooLarge)
        ));
        let most = quantity("1000000").times(price("10000")).unwrap();
        assert_eq!(most, Money::from_bani(1_000_000_000_000));
        assert!(matches!(
            quantity("1000000").times(price("10000.01")),
            Err(Error::TooLarge)
        ));
    }
}
