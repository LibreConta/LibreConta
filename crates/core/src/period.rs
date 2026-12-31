use std::fmt;
use std::str::FromStr;

use chrono::{Datelike, Months, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

const NAMES: [&str; 12] = [
    "Ianuarie",
    "Februarie",
    "Martie",
    "Aprilie",
    "Mai",
    "Iunie",
    "Iulie",
    "August",
    "Septembrie",
    "Octombrie",
    "Noiembrie",
    "Decembrie",
];

/// A calendar month, written as `YYYY-MM`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Month {
    first: NaiveDate,
}

impl Month {
    pub fn new(year: i32, month: u32) -> Result<Self> {
        NaiveDate::from_ymd_opt(year, month, 1)
            .filter(|_| (1900..=9999).contains(&year))
            .map(|first| Month { first })
            .ok_or(Error::InvalidPeriod)
    }

    pub fn of(date: NaiveDate) -> Self {
        Month {
            first: date.with_day(1).unwrap_or(date),
        }
    }

    pub const fn first_day(self) -> NaiveDate {
        self.first
    }

    pub fn last_day(self) -> NaiveDate {
        self.next().first.pred_opt().unwrap_or(self.first)
    }

    pub fn next(self) -> Self {
        Month {
            first: self.first + Months::new(1),
        }
    }

    pub fn year(self) -> i32 {
        self.first.year()
    }

    /// The month as people write it: `Ianuarie 2026`.
    pub fn title(self) -> String {
        format!("{} {}", NAMES[self.first.month0() as usize], self.year())
    }

    pub fn is_january(self) -> bool {
        self.first.month() == 1
    }

    pub fn is_quarter_end(self) -> bool {
        self.first.month().is_multiple_of(3)
    }

    pub fn is_year_end(self) -> bool {
        self.first.month() == 12
    }

    pub fn year_start(self) -> NaiveDate {
        year_start(self.first)
    }
}

pub fn year_start(date: NaiveDate) -> NaiveDate {
    date.with_ordinal(1).unwrap_or(date)
}

impl fmt::Display for Month {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.first.year(), self.first.month())
    }
}

impl FromStr for Month {
    type Err = Error;
    fn from_str(text: &str) -> Result<Self> {
        let (year, month) = text.split_once('-').ok_or(Error::InvalidPeriod)?;
        Month::new(
            year.parse().map_err(|_| Error::InvalidPeriod)?,
            month.parse().map_err(|_| Error::InvalidPeriod)?,
        )
    }
}

impl TryFrom<String> for Month {
    type Error = Error;
    fn try_from(text: String) -> Result<Self> {
        text.parse()
    }
}

impl From<Month> for String {
    fn from(month: Month) -> String {
        month.to_string()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn month_boundaries() {
        let feb: Month = "2028-02".parse().unwrap();
        assert_eq!(
            feb.last_day(),
            NaiveDate::from_ymd_opt(2028, 2, 29).unwrap()
        );
        let dec: Month = "2026-12".parse().unwrap();
        assert_eq!(dec.next().to_string(), "2027-01");
        assert_eq!(dec.title(), "Decembrie 2026");
        assert!(dec.is_quarter_end());
        assert!(!feb.is_quarter_end());
        assert!("2026-13".parse::<Month>().is_err());
    }
}
