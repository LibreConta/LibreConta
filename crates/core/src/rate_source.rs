//! The two sources of exchange rates: the National Bank of Romania (bnr_fetch.rs) and the
//! euro reference rates of the European Central Bank, and whether the program asks for a
//! rate on its own.
//!
//! The ECB file is `eurofxref-hist-90d.xml`
//! (<https://www.ecb.europa.eu/stats/policy_and_exchange_rates/euro_reference_exchange_rates/html/index.en.html>,
//! read 27.12.2026): for each working day, the units of each currency for one euro, updated
//! around 16:00 CET. The lei for one unit of a currency is the lei for one euro divided by
//! the units of that currency for one euro. Only the request leaves the computer.
//!
//! The reference program's second source is infovalutar.ro. That site publishes no format or terms for its
//! feeds, so it is not used.

use chrono::NaiveDate;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::currency::{Rate, currency_code};
use crate::decimal::divide;
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::spv::{Http, Method, Request};
use crate::{Error, Result, xml};

const ECB: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-hist-90d.xml";
/// The file of 90 days is some hundred kilobytes.
const LIMIT: usize = 2 * 1024 * 1024;
const MAX_RATES: usize = 20_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RateSource {
    #[default]
    Bnr,
    Ecb,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RateSettings {
    pub source: RateSource,
    /// The Admin's switch of the downloads. With it, a currency document without a stored
    /// rate also asks the source for it.
    pub automatic: bool,
}

fn unreadable() -> Error {
    Error::Refused("Răspunsul BCE nu poate fi citit")
}

/// The lei rates of the ECB file: for the euro the rate of the leu, for another currency
/// that rate divided by the rate of the currency.
pub fn parse_ecb(bytes: &[u8]) -> Result<Vec<(String, NaiveDate, Rate)>> {
    let root = xml::parse(bytes).map_err(|_| unreadable())?;
    let days = root.child("Cube").ok_or_else(unreadable)?;
    let mut rates = Vec::new();
    for day in days.all("Cube") {
        let date: NaiveDate = day.attribute("time").parse().map_err(|_| unreadable())?;
        let quoted = |wanted: &str| {
            day.all("Cube")
                .find(|c| c.attribute("currency") == wanted)
                .and_then(|c| c.attribute("rate").parse::<Rate>().ok())
                .filter(|r| r.units() > 0)
        };
        // A day without the leu gives no lei rate.
        let Some(leu) = quoted("RON") else {
            continue;
        };
        rates.push(("EUR".to_owned(), date, leu));
        for quote in day.all("Cube") {
            let currency = quote.attribute("currency");
            if currency == "RON" || currency == "EUR" {
                continue;
            }
            // A value with more decimals than a rate has is left out.
            let Ok(units) = quote.attribute("rate").parse::<Rate>() else {
                continue;
            };
            if units.units() <= 0 {
                continue;
            }
            let lei = divide(
                i128::from(leu.units()) * 1_000_000,
                i128::from(units.units()),
            );
            let Ok(lei) = i64::try_from(lei) else {
                continue;
            };
            if lei > 0 {
                rates.push((currency_code(currency)?, date, Rate::from_units(lei)));
            }
        }
        if rates.len() > MAX_RATES {
            return Err(Error::TooLarge);
        }
    }
    if rates.is_empty() {
        return Err(unreadable());
    }
    Ok(rates)
}

impl Ledger {
    pub fn rate_settings(&self) -> Result<RateSettings> {
        Ok(RateSettings {
            source: match self.setting("option.rate_source")?.as_deref() {
                Some("ecb") => RateSource::Ecb,
                _ => RateSource::Bnr,
            },
            automatic: self.setting("option.rate_auto")?.as_deref() == Some("1"),
        })
    }

    /// Only an Admin chooses the source and lets the program ask on its own.
    pub fn save_rate_settings(
        &mut self,
        actor: &Actor,
        settings: &RateSettings,
    ) -> Result<RateSettings> {
        if !actor.admin {
            return Err(Error::AdminOnly);
        }
        let tx = self.write()?;
        let source = match settings.source {
            RateSource::Bnr => "bnr",
            RateSource::Ecb => "ecb",
        };
        put_setting(&tx, "option.rate_source", source)?;
        put_setting(
            &tx,
            "option.rate_auto",
            if settings.automatic { "1" } else { "0" },
        )?;
        let detail = format!("{source}, automat: {}", settings.automatic);
        log(&tx, actor, "sursa cursului valutar", &detail)?;
        tx.commit()?;
        Ok(*settings)
    }

    /// The rates of the chosen source. Gives their number.
    pub fn fetch_rates(&mut self, actor: &Actor, http: &dyn Http) -> Result<usize> {
        match self.rate_settings()?.source {
            RateSource::Bnr => self.fetch_bnr_rates(actor, http),
            RateSource::Ecb => self.fetch_ecb_rates(actor, http),
        }
    }

    fn fetch_ecb_rates(&mut self, actor: &Actor, http: &dyn Http) -> Result<usize> {
        let answer = http.send(Request {
            method: Method::Get,
            url: ECB.to_owned(),
            headers: Vec::new(),
            body: Vec::new(),
            limit: LIMIT,
        })?;
        if answer.status != 200 || answer.body.len() > LIMIT {
            return Err(unreadable());
        }
        let rates = parse_ecb(&answer.body)?;
        let tx = self.write()?;
        let mut stored = 0;
        {
            // A rate that the user typed stays.
            let mut insert = tx.prepare(
                "INSERT INTO exchange_rate VALUES (?1, ?2, ?3, 'ecb')
                 ON CONFLICT (currency, date) DO UPDATE SET rate = ?3, source = 'ecb'
                     WHERE source <> 'typed'",
            )?;
            for (currency, date, rate) in &rates {
                stored += insert.execute(params![currency, date, rate])?;
            }
        }
        log(&tx, actor, "import cursuri BCE", &stored.to_string())?;
        tx.commit()?;
        Ok(stored)
    }
}
