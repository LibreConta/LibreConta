//! The One Stop Shop return 398 of the union scheme (art. 314–315 Cod fiscal): the sales
//! in currency of type `X`, by country of the customer, VAT rate, goods or services and
//! currency, with their amounts in EUR, and the journal behind them. `tax_files.rs` writes
//! the file.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use serde::Serialize;

use crate::decimal::Percent;
use crate::declaration::Fields;
use crate::document::{Direction, DocumentFilter};
use crate::ledger::Ledger;
use crate::money::Money;
use crate::period::Month;
use crate::tax_files::is_standard;
use crate::vat::{nature, unclear};
use crate::{Error, Result};

/// The document type of a sale under the special regime.
const SPECIAL_REGIME: &str = "X";

/// One sale of the journal: a document, rate and nature.
#[derive(Debug, Clone, Serialize)]
pub struct OssEntry {
    pub document: i64,
    pub date: NaiveDate,
    pub number: String,
    pub customer: String,
    pub country: String,
    pub rate: Percent,
    pub service: bool,
    pub currency: String,
    pub base: Money,
    pub vat: Money,
    pub base_lei: Money,
    pub vat_lei: Money,
    /// Empty without the exchange rate of the currency.
    pub base_eur: Option<Money>,
    pub vat_eur: Option<Money>,
    /// What the customer paid of the whole document, and the last day of it (art. 63c of
    /// Regulation (EU) 282/2011).
    pub paid: Money,
    pub paid_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OssLine {
    pub country: String,
    pub rate: Percent,
    /// `Tip rată TVA`: the standard rate of the state, or a reduced one.
    pub standard: bool,
    pub service: bool,
    pub currency: String,
    pub base: Money,
    pub vat: Money,
    /// The same at the rate of each document.
    pub base_lei: Money,
    pub vat_lei: Money,
    /// `Curs trim. BCE relativ la EUR`, as typed. Empty for EUR.
    pub ecb: String,
    pub base_eur: Option<Money>,
    pub vat_eur: Option<Money>,
    /// `Preluat`, and the field that leaves the line out.
    pub included: bool,
    pub key: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Declaration398 {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub lines: Vec<OssLine>,
    pub journal: Vec<OssEntry>,
    pub notices: Vec<String>,
    pub fields: Fields,
}

/// Which of the VAT returns the books of the company call for.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct VatOffers {
    /// A validated document with a partner outside Romania: 390, and 301 outside VAT.
    pub abroad: bool,
    /// A sale under the One Stop Shop regime: 398.
    pub oss: bool,
    /// Registered for VAT, with no deregistration in `D700`: 300 and 394.
    pub payer: bool,
}

/// Currency units of one EUR, typed with up to four decimals.
fn in_eur(amount: Money, per_eur: Money) -> Option<Money> {
    // `per_eur` holds two decimals more than lei.
    amount.scaled(10_000, per_eur.bani()).ok()
}

fn four_decimals(text: &str) -> Result<Money> {
    let text = text.trim().replace(',', ".");
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let refused = || Error::OutOfRange("Curs BCE");
    if part.len() > 4 || !part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(refused());
    }
    let whole: i64 = whole.parse().map_err(|_| refused())?;
    let part: i64 = format!("{part:0<4}").parse().map_err(|_| refused())?;
    let units = whole
        .checked_mul(10_000)
        .and_then(|w| w.checked_add(part))
        .filter(|u| *u > 0)
        .ok_or_else(refused)?;
    Ok(Money::from_bani(units))
}

impl Ledger {
    pub fn vat_offers(&self) -> Result<VatOffers> {
        let exists = |sql: &str| -> Result<bool> { Ok(self.conn.prepare(sql)?.exists([])?) };
        Ok(VatOffers {
            abroad: exists(
                "SELECT 1 FROM document d JOIN partner p ON p.id = d.partner
                 WHERE d.owed IS NOT NULL AND p.country <> 'RO'",
            )?,
            oss: exists("SELECT 1 FROM document WHERE direction = 'out' AND type = 'X'")?,
            payer: self.settings()?.vat != crate::ledger::VatMode::None,
        })
    }

    /// The quarter that holds the month.
    pub fn declaration_398(&self, month: Month) -> Result<Declaration398> {
        let first = (month.first_day().month0() / 3) * 3 + 1;
        let from = Month::new(month.year(), first)?.first_day();
        let to = Month::new(month.year(), first + 2)?.last_day();
        let period = Month::new(month.year(), first + 2)?.to_string();
        let fields = self.declaration_fields("398", &period)?;
        let mut notices = Vec::new();
        let mut rates: BTreeMap<String, Money> = BTreeMap::new();
        for (name, value) in &fields {
            if let Some(currency) = name.strip_prefix("ecb:") {
                rates.insert(currency.to_owned(), four_decimals(value)?);
            }
        }
        let filter = DocumentFilter {
            from: Some(from),
            to: Some(to),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let mut journal = Vec::new();
        for document in self.documents(Direction::Out, &filter)? {
            if document.header.kind != SPECIAL_REGIME {
                continue;
            }
            let number = document.header.number.clone();
            let currency = self
                .currency_of(document.id)?
                .ok_or(Error::UnknownRecord("Documentul în valută"))?;
            let country: String = self.conn.query_row(
                "SELECT country FROM partner WHERE id = ?1",
                [document.header.partner],
                |r| r.get(0),
            )?;
            let per_eur = (currency != "EUR").then(|| rates.get(&currency).copied());
            let mut groups: BTreeMap<(Percent, bool), [Money; 4]> = BTreeMap::new();
            for line in self.lines(document.id)? {
                if let Some(note) = unclear(&number, &line.account, Direction::Out)
                    && !notices.contains(&note)
                {
                    notices.push(note);
                }
                let Some(goods) = nature(&line.account, Direction::Out) else {
                    continue;
                };
                let service = !goods;
                let typed = self.line_fx(line.id)?.unwrap_or_default();
                let sum = groups.entry((line.rate, service)).or_default();
                for (sum, part) in
                    sum.iter_mut()
                        .zip([typed.value, typed.vat, line.value, line.vat])
                {
                    *sum += part;
                }
            }
            let (paid, paid_on): (Money, Option<NaiveDate>) = self.conn.query_row(
                "SELECT coalesce(sum(amount), 0), max(date) FROM payment
                 WHERE document = ?1 AND other IS NULL",
                [document.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            for ((rate, service), [base, vat, base_lei, vat_lei]) in groups {
                let converted = |amount: Money| match per_eur {
                    None => Some(amount),
                    Some(per_eur) => per_eur.and_then(|r| in_eur(amount, r)),
                };
                journal.push(OssEntry {
                    document: document.id,
                    date: document.header.date,
                    number: number.clone(),
                    customer: document.partner_name.clone(),
                    country: country.clone(),
                    rate,
                    service,
                    currency: currency.clone(),
                    base,
                    vat,
                    base_lei,
                    vat_lei,
                    base_eur: converted(base),
                    vat_eur: converted(vat),
                    paid,
                    paid_on,
                });
            }
        }
        journal.sort_by(|a, b| (a.date, &a.number).cmp(&(b.date, &b.number)));
        let mut sums: BTreeMap<(String, Percent, bool, String), [Money; 4]> = BTreeMap::new();
        for e in &journal {
            let key = (e.country.clone(), e.rate, e.service, e.currency.clone());
            let sum = sums.entry(key).or_default();
            for (sum, part) in sum.iter_mut().zip([e.base, e.vat, e.base_lei, e.vat_lei]) {
                *sum += part;
            }
        }
        let mut lines = Vec::new();
        for ((country, rate, service, currency), [base, vat, base_lei, vat_lei]) in sums {
            let converted = |amount: Money| {
                if currency == "EUR" {
                    Some(amount)
                } else {
                    rates.get(&currency).and_then(|r| in_eur(amount, *r))
                }
            };
            let (base_eur, vat_eur) = (converted(base), converted(vat));
            if base_eur.is_none() {
                let missing = format!(
                    "Introduceți cursul BCE din {} pentru {currency}",
                    to.format("%d.%m.%Y")
                );
                if !notices.contains(&missing) {
                    notices.push(missing);
                }
            }
            let key = format!("skip:{country}:{rate}:{}:{currency}", u8::from(service));
            lines.push(OssLine {
                included: fields.get(&key).is_none_or(|v| v != "1"),
                key,
                standard: is_standard(&country, rate, to)?,
                ecb: fields
                    .get(&format!("ecb:{currency}"))
                    .cloned()
                    .unwrap_or_default(),
                country,
                rate,
                service,
                currency,
                base,
                vat,
                base_lei,
                vat_lei,
                base_eur,
                vat_eur,
            });
        }
        Ok(Declaration398 {
            from,
            to,
            lines,
            journal,
            notices,
            fields,
        })
    }
}
