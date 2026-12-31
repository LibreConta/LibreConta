//! Rules of stock documents beyond their lines: the kinds of stocktaking, the counted
//! prices, the new values of a transfer, one sale price a day and one article for each
//! price minute, and scrapping what the employee holds.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::catalog::check_sale_price;
use crate::decimal::{Price, Quantity};
use crate::ledger::{Actor, Ledger, StockMethod, log};
use crate::money::Money;
use crate::stock::{StockKind, unit_price};
use crate::stock_doc::{StockDocument, StoredLine};
use crate::{Error, Result};

/// A stocktaking that is not the standard comparison with the books.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CountType {
    /// The company starts to pay VAT: the stock goes on at cost without VAT.
    ToPayer,
    /// The company stops paying VAT: the cost takes the VAT in.
    ToNonPayer,
    /// The stock moves to expense when the intermittent inventory starts.
    Intermittent,
}

impl CountType {
    const fn code(self) -> &'static str {
        match self {
            CountType::ToPayer => "to_payer",
            CountType::ToNonPayer => "to_non_payer",
            CountType::Intermittent => "intermittent",
        }
    }

    fn parse(code: &str) -> Option<Self> {
        [
            CountType::ToPayer,
            CountType::ToNonPayer,
            CountType::Intermittent,
        ]
        .into_iter()
        .find(|t| t.code() == code)
    }
}

/// The price at which a counted line was carried, and the sale price counted.
pub(crate) type CountPrices = (Option<Price>, Option<Price>);

impl Ledger {
    pub(crate) fn count_types(&self) -> Result<BTreeMap<i64, CountType>> {
        let mut statement = self.conn.prepare("SELECT doc, kind FROM count_type")?;
        let rows =
            statement.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut types = BTreeMap::new();
        for row in rows {
            let (doc, code) = row?;
            if let Some(kind) = CountType::parse(&code) {
                types.insert(doc, kind);
            }
        }
        Ok(types)
    }

    pub(crate) fn count_prices(&self) -> Result<BTreeMap<i64, CountPrices>> {
        let mut statement = self
            .conn
            .prepare("SELECT line, book_price, sale_price FROM count_price")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn transfer_values(&self) -> Result<BTreeMap<i64, Money>> {
        let mut statement = self
            .conn
            .prepare("SELECT line, value FROM transfer_price")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The new price and value of each line of a transfer that has them.
    pub fn transfer_prices(&self, document: i64) -> Result<BTreeMap<i64, (Price, Money)>> {
        let mut statement = self.conn.prepare(
            "SELECT t.line, t.price, t.value FROM transfer_price t
             JOIN stock_line l ON l.id = t.line WHERE l.doc = ?1",
        )?;
        let rows = statement.query_map([document], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn count_type(&self, document: i64) -> Result<Option<CountType>> {
        let code: Option<String> = self
            .conn
            .query_row(
                "SELECT kind FROM count_type WHERE doc = ?1",
                [document],
                |r| r.get(0),
            )
            .optional()?;
        Ok(code.and_then(|c| CountType::parse(&c)))
    }

    fn open_draft(&self, actor: &Actor, document: i64, kind: StockKind) -> Result<String> {
        let header = self.stock_document(document)?.0;
        if header.header.kind != kind {
            return Err(Error::UnknownRecord("Documentul"));
        }
        if header.validated {
            return Err(Error::Validated(header.header.number));
        }
        self.check_date(actor, header.header.date)?;
        Ok(header.header.number)
    }

    pub fn set_count_type(
        &mut self,
        actor: &Actor,
        document: i64,
        kind: Option<CountType>,
    ) -> Result<()> {
        let tx = self.write()?;
        let number = self.open_draft(actor, document, StockKind::Count)?;
        tx.execute("DELETE FROM count_type WHERE doc = ?1", [document])?;
        if let Some(kind) = kind {
            tx.execute(
                "INSERT INTO count_type VALUES (?1, ?2)",
                params![document, kind.code()],
            )?;
        }
        log(&tx, actor, "tip de inventar", &number)?;
        tx.commit()?;
        Ok(())
    }

    /// A new entry price or value for what a transfer line brings; neither removes it.
    /// A typed value gives the price back, so no rounding is lost.
    pub fn set_transfer_price(
        &mut self,
        actor: &Actor,
        document: i64,
        line: i64,
        price: Option<Price>,
        value: Option<Money>,
    ) -> Result<()> {
        let tx = self.write()?;
        let number = self.open_draft(actor, document, StockKind::Transfer)?;
        let found = self
            .stored_stock_lines(document)?
            .into_iter()
            .find(|l| l.id == line)
            .ok_or(Error::UnknownRecord("Linia"))?;
        tx.execute("DELETE FROM transfer_price WHERE line = ?1", [line])?;
        let new = match (price, value) {
            (_, Some(value)) => Some((unit_price(value, found.quantity), value)),
            (Some(price), None) => Some((price, found.quantity.times(price)?)),
            (None, None) => None,
        };
        if let Some((price, value)) = new {
            if price.is_negative() || value.is_negative() {
                return Err(Error::OutOfRange("Preț nou"));
            }
            check_sale_price(price)?;
            tx.execute(
                "INSERT INTO transfer_price VALUES (?1, ?2, ?3)",
                params![line, price, value],
            )?;
        }
        log(&tx, actor, "preț nou la transfer", &number)?;
        tx.commit()?;
        Ok(())
    }

    /// Whether the intermittent inventory is the method of a day.
    pub(crate) fn intermittent_on(&self, date: NaiveDate) -> Result<bool> {
        let methods = self.stock_methods()?;
        let method = methods.iter().rev().find(|(since, _)| *since <= date);
        Ok(method.is_some_and(|(_, m)| *m == StockMethod::Intermittent))
    }

    /// The price at which a counted article is carried, kept with its line.
    pub(crate) fn save_count_reference(
        &self,
        tx: &Transaction<'_>,
        line: i64,
        book_price: Price,
    ) -> Result<()> {
        tx.execute(
            "INSERT INTO count_price VALUES (?1, ?2, NULL)
             ON CONFLICT (line) DO UPDATE SET book_price = ?2",
            params![line, book_price],
        )?;
        Ok(())
    }

    pub(crate) fn save_count_sale_price(
        &self,
        tx: &Transaction<'_>,
        line: i64,
        sale_price: Option<Price>,
    ) -> Result<()> {
        if sale_price.is_some_and(Price::is_negative) {
            return Err(Error::OutOfRange("Preț vânzare"));
        }
        tx.execute(
            "INSERT INTO count_price VALUES (?1, NULL, ?2)
             ON CONFLICT (line) DO UPDATE SET sale_price = ?2",
            params![line, sale_price],
        )?;
        Ok(())
    }

    /// What stops a validation besides the lines themselves.
    pub(crate) fn check_document_rules(
        &self,
        document: &StockDocument,
        lines: &[StoredLine],
    ) -> Result<Vec<String>> {
        let header = &document.header;
        match header.kind {
            StockKind::Price => {
                if lines.len() > 1 {
                    return Err(Error::Refused(
                        "Fiecare articol are propriul proces verbal de schimbare a prețului",
                    ));
                }
                let twin = "SELECT d.number FROM stock_line l JOIN stock_doc d ON d.id = l.doc
                            WHERE d.kind = 'price' AND d.validated AND d.date = ?1
                                AND l.item = ?2 AND d.id <> ?3 LIMIT 1";
                for line in lines {
                    let number: Option<String> = self
                        .conn
                        .query_row(twin, params![header.date, line.item, document.id], |r| {
                            r.get(0)
                        })
                        .optional()?;
                    if let Some(number) = number {
                        return Err(Error::Rule(format!(
                            "Articolul are deja un preț schimbat în aceeași zi, prin procesul \
                             verbal {number}"
                        )));
                    }
                }
            }
            StockKind::Count => return self.check_count(document),
            _ => {}
        }
        Ok(Vec::new())
    }

    /// Objects are scrapped by the same employee, or none, as they were put into use.
    pub(crate) fn require_held_by(
        &self,
        document: &StockDocument,
        lines: &[StoredLine],
    ) -> Result<()> {
        let employee = self.stock_employee(document.id)?;
        let mut wanted: BTreeMap<i64, i64> = BTreeMap::new();
        for line in lines {
            *wanted.entry(line.item).or_default() += line.quantity.units();
        }
        let held = "SELECT coalesce(sum(CASE d.kind WHEN 'use' THEN l.quantity
                        ELSE -l.quantity END), 0)
                    FROM stock_line l JOIN stock_doc d ON d.id = l.doc
                    LEFT JOIN stock_doc_employee e ON e.doc = d.id
                    WHERE d.validated AND d.id <> ?1 AND l.item = ?2 AND e.employee IS ?3
                        AND (d.kind = 'scrap' OR d.kind = 'use' AND d.date <= ?4)";
        let catalog = self.catalog()?;
        for (item, quantity) in wanted {
            let has: i64 = self.conn.query_row(
                held,
                params![document.id, item, employee, document.header.date],
                |r| r.get(0),
            )?;
            if has < quantity {
                return Err(Error::Rule(format!(
                    "{}: salariatul ales are în folosință {} bucăți. Alegeți salariatul de la \
                     darea în folosință (sau niciunul, dacă atunci nu a fost ales)",
                    catalog.item(item)?.name,
                    Quantity::from_units(has)
                )));
            }
        }
        Ok(())
    }

    fn check_count(&self, document: &StockDocument) -> Result<Vec<String>> {
        let date = document.header.date;
        match self.count_type(document.id)? {
            None => Ok(Vec::new()),
            Some(CountType::Intermittent) => {
                let method = self
                    .stock_methods()?
                    .last()
                    .map_or(StockMethod::Fifo, |(_, m)| *m);
                Ok(if method == StockMethod::Intermittent {
                    Vec::new()
                } else {
                    vec![
                        "Alegeți metoda inventarului intermitent în Informații generale".to_owned(),
                    ]
                })
            }
            Some(_) => {
                // The change of VAT needs all the stock documents up to its date.
                let pending = "SELECT number FROM stock_doc
                               WHERE NOT validated AND date <= ?1 AND id <> ?2
                               UNION ALL SELECT d.number FROM document d
                               WHERE d.account IS NULL AND d.date <= ?1 AND EXISTS (
                                   SELECT 1 FROM document_line WHERE document = d.id
                                   AND warehouse IS NOT NULL)";
                let mut statement = self.conn.prepare(pending)?;
                let pending: Vec<String> = statement
                    .query_map(params![date, document.id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                if !pending.is_empty() {
                    return Err(Error::Rule(format!(
                        "Validați mai întâi documentele de stoc până la data inventarului: {}",
                        pending.join(", ")
                    )));
                }
                let later = "SELECT 1 FROM stock_doc WHERE validated AND date > ?1
                                 AND kind IN ('transfer', 'consumption', 'production', 'use',
                                     'disassembly', 'special')
                             UNION ALL SELECT 1 FROM document d
                             WHERE d.direction = 'out' AND d.account IS NOT NULL AND d.date > ?1
                                 AND EXISTS (SELECT 1 FROM document_line
                                     WHERE document = d.id AND warehouse IS NOT NULL)";
                if self.conn.prepare(later)?.exists([date])? {
                    return Err(Error::Refused(
                        "Există ieșiri din stoc după data inventarului de schimbare a TVA",
                    ));
                }
                Ok(Vec::new())
            }
        }
    }
}
