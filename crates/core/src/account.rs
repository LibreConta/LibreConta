use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::money::Money;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Function {
    #[serde(rename = "A")]
    Asset,
    #[serde(rename = "P")]
    Liability,
    #[serde(rename = "B")]
    Both,
}

impl Function {
    pub const fn code(self) -> &'static str {
        match self {
            Function::Asset => "A",
            Function::Liability => "P",
            Function::Both => "B",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "A" => Some(Function::Asset),
            "P" => Some(Function::Liability),
            "B" | "A/P" => Some(Function::Both),
            _ => None,
        }
    }

    /// Splits a net balance (debit minus credit) into its debit and credit columns.
    /// Asset accounts stay on debit and liability accounts on credit, with a
    /// negative sign when the balance is contrary to the function.
    pub fn split(self, net: Money) -> Sides {
        match self {
            Function::Asset => Sides::debit(net),
            Function::Liability => Sides::credit(-net),
            Function::Both if net.is_negative() => Sides::credit(-net),
            Function::Both => Sides::debit(net),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Sides {
    pub debit: Money,
    pub credit: Money,
}

impl Sides {
    pub const fn new(debit: Money, credit: Money) -> Self {
        Sides { debit, credit }
    }

    pub const fn debit(debit: Money) -> Self {
        Sides::new(debit, Money::ZERO)
    }

    pub const fn credit(credit: Money) -> Self {
        Sides::new(Money::ZERO, credit)
    }

    pub fn net(self) -> Money {
        self.debit - self.credit
    }

    pub const fn is_zero(self) -> bool {
        self.debit.is_zero() && self.credit.is_zero()
    }

    pub fn is_balanced(self) -> bool {
        self.debit == self.credit
    }
}

impl std::ops::Add for Sides {
    type Output = Sides;
    fn add(self, other: Sides) -> Sides {
        Sides::new(self.debit + other.debit, self.credit + other.credit)
    }
}

impl std::ops::AddAssign for Sides {
    fn add_assign(&mut self, other: Sides) {
        *self = *self + other;
    }
}

/// An account symbol: three or four digits, then optional analytic parts
/// separated by dots (`121`, `4426`, `5121.1`, `401.00015`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Symbol(String);

impl Symbol {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_analytic(&self) -> bool {
        self.0.contains('.')
    }

    pub fn synthetic(&self) -> &str {
        self.0.split_once('.').map_or(self.as_str(), |(s, _)| s)
    }

    pub fn grade1(&self) -> &str {
        &self.0[..3]
    }

    /// Classes 8 and 9 do not take part in the balance sheet.
    pub fn is_off_balance(&self) -> bool {
        self.0.starts_with(['8', '9'])
    }

    /// True when `self` is `prefix` or one of its analytics.
    pub fn belongs_to(&self, prefix: &str) -> bool {
        self.0
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    }
}

impl FromStr for Symbol {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let text = text.trim();
        let mut parts = text.split('.');
        let synthetic = parts.next().unwrap_or_default();
        let synthetic_ok = matches!(synthetic.len(), 3 | 4)
            && synthetic.bytes().all(|b| b.is_ascii_digit())
            && !synthetic.starts_with('0');
        let analytics_ok =
            parts.all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric()));
        if synthetic_ok && analytics_ok {
            Ok(Symbol(text.to_owned()))
        } else {
            Err(Error::InvalidSymbol(text.to_owned()))
        }
    }
}

impl TryFrom<String> for Symbol {
    type Error = Error;
    fn try_from(text: String) -> Result<Self> {
        text.parse()
    }
}

impl From<Symbol> for String {
    fn from(symbol: Symbol) -> String {
        symbol.0
    }
}

impl fmt::Display for Symbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub symbol: Symbol,
    pub name: String,
    pub function: Function,
    #[serde(default)]
    pub blocked: bool,
    /// The analytic of 121 that closes this income or expense account.
    #[serde(default)]
    pub closing_account: Option<Symbol>,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_documented_symbol_forms() {
        for text in ["121", "4426", "5121.1", "121.anX", "401.00015", "5121.1.2"] {
            assert!(text.parse::<Symbol>().is_ok(), "{text}");
        }
        for text in [
            "", "12", "51211", "5121.", "5121..1", "ABC", "5121 1", "012",
        ] {
            assert!(text.parse::<Symbol>().is_err(), "{text}");
        }
    }

    #[test]
    fn balance_side_follows_the_account_function() {
        let plus = Money::from_bani(500);
        let minus = Money::from_bani(-500);
        assert_eq!(Function::Asset.split(plus), Sides::debit(plus));
        assert_eq!(Function::Asset.split(minus), Sides::debit(minus));
        assert_eq!(Function::Liability.split(minus), Sides::credit(plus));
        assert_eq!(Function::Liability.split(plus), Sides::credit(minus));
        assert_eq!(Function::Both.split(plus), Sides::debit(plus));
        assert_eq!(Function::Both.split(minus), Sides::credit(plus));
    }

    #[test]
    fn belongs_to_does_not_match_longer_synthetics() {
        let symbol: Symbol = "4426.1".parse().unwrap();
        assert!(symbol.belongs_to("4426"));
        assert!(!symbol.belongs_to("442"));
    }
}
