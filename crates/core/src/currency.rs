//! Exchange rates, typed or read from the XML file that the National Bank publishes.
//!
//! The dates are publication dates. Two rules pick a rate:
//! - an operation uses the rate published on the last banking day before it (Codul fiscal
//!   art. 290 with pct. 35(1) of its norms; OMFP 1802/2014 pct. 304 and 319);
//! - the month-end revaluation uses the rate published on the last banking day of the
//!   month (OMFP 1802/2014 pct. 325).

use chrono::{Days, NaiveDate};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::decimal::{Decimal, divide};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::period::Month;
use crate::{Error, Result};

/// Lei for one unit of a currency.
pub type Rate = Decimal<6>;

/// Holidays never close the bank for longer. An older rate means that rates are missing.
const STALE_DAYS: u64 = 7;

/// A file of a whole year has about 9 000 rates.
const MAX_RATES: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExchangeRate {
    pub currency: String,
    /// The day of publication.
    pub date: NaiveDate,
    pub rate: Rate,
    /// `typed` or `bnr`.
    pub source: String,
}

/// A currency code: three capital letters, not lei.
pub fn currency_code(text: &str) -> Result<String> {
    let code = text.trim().to_ascii_uppercase();
    if code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) && code != "RON" {
        Ok(code)
    } else {
        Err(Error::OutOfRange("Moneda"))
    }
}

/// An amount in currency at a rate, in lei.
pub fn in_lei(amount: Money, rate: Rate) -> Result<Money> {
    amount.scaled(rate.units(), 1_000_000)?.limited()
}

/// An amount in lei at a rate, in the currency.
pub fn in_currency(amount: Money, rate: Rate) -> Result<Money> {
    if rate.units() <= 0 {
        return Err(Error::OutOfRange("Curs"));
    }
    amount.scaled(1_000_000, rate.units())
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[start..].split('"').next()
}

/// The rates of the bank's file, one `Cube` for each day. A rate given for more than one
/// unit is brought to one.
pub fn parse_bnr(xml: &str) -> Result<Vec<(String, NaiveDate, Rate)>> {
    let refused = || Error::Refused("Fișierul nu are formatul cursurilor BNR");
    if !xml.contains("<Cube") || !xml.contains("<OrigCurrency>RON</OrigCurrency>") {
        return Err(refused());
    }
    let mut rates = Vec::new();
    let mut date: Option<NaiveDate> = None;
    for piece in xml.split('<').skip(1) {
        let (tag, text) = piece.split_once('>').ok_or_else(refused)?;
        if tag.starts_with("Cube ") {
            let day = attribute(tag, "date").ok_or_else(refused)?;
            date = Some(day.parse().map_err(|_| refused())?);
        } else if tag.starts_with("Rate ") {
            let currency = currency_code(attribute(tag, "currency").ok_or_else(refused)?)?;
            let units: i64 = match attribute(tag, "multiplier") {
                Some(text) => text
                    .parse()
                    .ok()
                    .filter(|m| (1..=1_000_000).contains(m))
                    .ok_or_else(refused)?,
                None => 1,
            };
            // A day without a quotation shows a dash.
            let Ok(value) = text.trim().parse::<Rate>() else {
                continue;
            };
            let value = i64::try_from(divide(i128::from(value.units()), i128::from(units)))
                .map_err(|_| refused())?;
            if value <= 0 {
                continue;
            }
            rates.push((currency, date.ok_or_else(refused)?, Rate::from_units(value)));
            if rates.len() > MAX_RATES {
                return Err(Error::TooLarge);
            }
        }
    }
    if rates.is_empty() {
        return Err(refused());
    }
    Ok(rates)
}

impl Ledger {
    /// The stored rates, newest first. All currencies when `currency` is empty.
    pub fn exchange_rates(&self, currency: Option<&str>) -> Result<Vec<ExchangeRate>> {
        let mut statement = self.conn.prepare(
            "SELECT currency, date, rate, source FROM exchange_rate
             WHERE ?1 IS NULL OR currency = ?1 ORDER BY date DESC, currency LIMIT 2000",
        )?;
        let rows = statement.query_map([currency], |r| {
            Ok(ExchangeRate {
                currency: r.get(0)?,
                date: r.get(1)?,
                rate: r.get(2)?,
                source: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_exchange_rate(
        &mut self,
        actor: &Actor,
        currency: &str,
        published: NaiveDate,
        rate: Rate,
    ) -> Result<()> {
        let currency = currency_code(currency)?;
        if rate.units() <= 0 {
            return Err(Error::OutOfRange("Curs"));
        }
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO exchange_rate VALUES (?1, ?2, ?3, 'typed')
             ON CONFLICT (currency, date) DO UPDATE SET rate = ?3, source = 'typed'",
            params![currency, published, rate],
        )?;
        let detail = format!("{currency} {published} {rate}");
        log(&tx, actor, "curs valutar", &detail)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_exchange_rate(
        &mut self,
        actor: &Actor,
        currency: &str,
        published: NaiveDate,
    ) -> Result<()> {
        let tx = self.write()?;
        tx.execute(
            "DELETE FROM exchange_rate WHERE currency = ?1 AND date = ?2",
            params![currency, published],
        )?;
        log(
            &tx,
            actor,
            "ștergere curs",
            &format!("{currency} {published}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Stores every rate of the bank's file and gives their number.
    pub fn import_bnr_rates(&mut self, actor: &Actor, xml: &str) -> Result<usize> {
        let rates = parse_bnr(xml)?;
        let tx = self.write()?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO exchange_rate VALUES (?1, ?2, ?3, 'bnr')
                 ON CONFLICT (currency, date) DO UPDATE SET rate = ?3, source = 'bnr'",
            )?;
            for (currency, date, rate) in &rates {
                insert.execute(params![currency, date, rate])?;
            }
        }
        log(&tx, actor, "import cursuri BNR", &rates.len().to_string())?;
        tx.commit()?;
        Ok(rates.len())
    }

    fn published_until(&self, currency: &str, day: NaiveDate) -> Result<Option<ExchangeRate>> {
        let oldest = day.checked_sub_days(Days::new(STALE_DAYS));
        Ok(self
            .conn
            .query_row(
                "SELECT currency, date, rate, source FROM exchange_rate
                 WHERE currency = ?1 AND date <= ?2 AND date >= ?3 ORDER BY date DESC LIMIT 1",
                params![currency, day, oldest],
                |r| {
                    Ok(ExchangeRate {
                        currency: r.get(0)?,
                        date: r.get(1)?,
                        rate: r.get(2)?,
                        source: r.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    /// The rate of an operation: published on the last banking day before it.
    pub fn rate_for(&self, currency: &str, day: NaiveDate) -> Result<Option<ExchangeRate>> {
        match day.pred_opt() {
            Some(previous) => self.published_until(currency, previous),
            None => Ok(None),
        }
    }

    /// The rate published on `day`, or the last one before it.
    pub(crate) fn rate_of_day(
        &self,
        currency: &str,
        day: NaiveDate,
    ) -> Result<Option<ExchangeRate>> {
        self.published_until(currency, day)
    }

    /// The rate of the month-end revaluation: of the last banking day of the month.
    pub fn closing_rate(&self, currency: &str, month: Month) -> Result<Option<ExchangeRate>> {
        self.published_until(currency, month.last_day())
    }

    /// The rate typed by the user, or else the stored one of the operation.
    pub(crate) fn rate_or_stored(
        &self,
        typed: Option<Rate>,
        currency: &str,
        day: NaiveDate,
    ) -> Result<Rate> {
        let rate = match typed {
            Some(rate) => Some(rate),
            None => self.rate_for(currency, day)?.map(|r| r.rate),
        };
        rate.filter(|r| r.units() > 0)
            // A plain refusal: on "Salvez" nothing is being validated.
            .ok_or_else(|| {
                Error::Invalid(format!(
                    "Nu există cursul {currency} pentru {}. Introduceți-l sau importați fișierul BNR",
                    day.format("%d.%m.%Y")
                ))
            })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const FILE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<DataSet xmlns="http://www.bnr.ro/xsd">
<Header><Publisher>National Bank of Romania</Publisher></Header>
<Body><Subject>Reference rates</Subject><OrigCurrency>RON</OrigCurrency>
<Cube date="2026-03-09"><Rate currency="EUR">5.0912</Rate><Rate currency="HUF" multiplier="100">1.2957</Rate></Cube>
<Cube date="2026-03-10"><Rate currency="EUR">5.1000</Rate><Rate currency="XDR">-</Rate></Cube>
</Body></DataSet>"#;

    #[test]
    fn reads_the_file_of_the_bank() {
        let rates = parse_bnr(FILE).unwrap();
        let shown: Vec<String> = rates
            .iter()
            .map(|(c, d, r)| format!("{c} {d} {r}"))
            .collect();
        assert_eq!(
            shown,
            [
                "EUR 2026-03-09 5.091200",
                "HUF 2026-03-09 0.012957",
                "EUR 2026-03-10 5.100000",
            ]
        );
        assert!(parse_bnr("<html></html>").is_err());
        assert!(parse_bnr("<OrigCurrency>RON</OrigCurrency><Cube date=\"x\">").is_err());
    }

    #[test]
    fn converts_both_ways() {
        let rate: Rate = "5.0912".parse().unwrap();
        let amount: Money = "100".parse().unwrap();
        assert_eq!(in_lei(amount, rate).unwrap().to_string(), "509.12");
        let lei: Money = "509.12".parse().unwrap();
        assert_eq!(in_currency(lei, rate).unwrap(), amount);
        assert!(currency_code("ron").is_err());
        assert_eq!(currency_code(" eur ").unwrap(), "EUR");
    }
}
