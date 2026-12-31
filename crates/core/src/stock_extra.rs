//! Smaller tools of the stock screens: the last receipts of an article, the employee of a
//! put-into-use voucher and price-change minutes made in bulk.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::decimal::{Percent, Price, Quantity};
use crate::document::Direction;
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::period::Month;
use crate::stock::{IN_USE, Movement, Origin, Source, StockKind, unit_price};
use crate::{Error, Result};

/// One row of the price change screen: each article has its own minute.
#[derive(Debug, Clone, Serialize)]
pub struct PriceChange {
    pub id: i64,
    pub number: String,
    pub date: NaiveDate,
    pub validated: bool,
    pub item: i64,
    pub line: i64,
    pub code: String,
    pub name: String,
    /// In the warehouses kept at sale price only.
    pub stock: Quantity,
    pub old: Price,
    pub new: Price,
    /// What the stock is worth more, or less, at the new price.
    pub difference: Money,
}

/// Whether pieces came in with this movement. What a production gives back is not a receipt.
fn is_receipt(m: &Movement) -> bool {
    m.quantity.units() > 0
        && !(m.source == Source::Stock(StockKind::Production) && m.line != 0)
        && matches!(
            m.source,
            Source::Purchase
                | Source::Stock(
                    StockKind::Opening
                        | StockKind::Production
                        | StockKind::Transfer
                        | StockKind::Disassembly
                )
        )
}

/// An article that a sale took at another price than its own.
#[derive(Debug, Clone, Serialize)]
pub struct PriceDifference {
    pub item: i64,
    pub name: String,
    /// The day on which its price is to change.
    pub date: NaiveDate,
    pub current: Price,
    pub price: Price,
}

/// One receipt of an article.
#[derive(Debug, Clone, Serialize)]
pub struct Receipt {
    pub date: NaiveDate,
    pub number: String,
    pub source: &'static str,
    pub partner: String,
    pub quantity: Quantity,
    /// The cost of one piece.
    pub price: Price,
    /// The pieces of this receipt that are still in stock.
    pub left: Quantity,
}

/// The largest picture that a printout takes.
pub const IMAGE_LIMIT: usize = 1024 * 1024;

fn image_name(name: &str) -> Result<()> {
    if matches!(name, "label" | "offer" | "invoice" | "warranty") {
        Ok(())
    } else {
        Err(Error::UnknownRecord("Imaginea"))
    }
}

impl Ledger {
    /// A picture of the printouts with its type.
    pub fn goods_image(&self, name: &str) -> Result<Option<(String, Vec<u8>)>> {
        image_name(name)?;
        Ok(self
            .conn
            .query_row(
                "SELECT kind, data FROM goods_image WHERE name = ?1",
                [name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Keeps a PNG or JPEG picture. The type is read from the bytes, not from a name.
    pub fn save_goods_image(&mut self, actor: &Actor, name: &str, data: &[u8]) -> Result<()> {
        image_name(name)?;
        let kind = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
            "image/jpeg"
        } else {
            return Err(Error::Invalid(
                "Imaginea trebuie să fie de tip PNG sau JPEG".to_owned(),
            ));
        };
        if data.len() > IMAGE_LIMIT {
            return Err(Error::Invalid("Imaginea depășește 1 MB".to_owned()));
        }
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO goods_image VALUES (?1, ?2, ?3)
             ON CONFLICT (name) DO UPDATE SET (kind, data) = (?2, ?3)",
            params![name, kind, data],
        )?;
        log(&tx, actor, "imagine pentru tipărire", name)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_goods_image(&mut self, actor: &Actor, name: &str) -> Result<()> {
        image_name(name)?;
        let tx = self.write()?;
        tx.execute("DELETE FROM goods_image WHERE name = ?1", [name])?;
        log(&tx, actor, "ștergere imagine", name)?;
        tx.commit()?;
        Ok(())
    }

    /// The newest receipts of an article, in one warehouse or in all.
    pub fn last_receipts(
        &self,
        item: i64,
        warehouse: Option<i64>,
        count: usize,
        in_stock: bool,
    ) -> Result<Vec<Receipt>> {
        let book = self.stock_book(None)?;
        // What is in stock by the receipt it came with, and what the average cost mixed,
        // by warehouse.
        let mut known: BTreeMap<Origin, i64> = BTreeMap::new();
        let mut mixed: BTreeMap<i64, i64> = BTreeMap::new();
        for (&(place, article), pile) in &book.piles {
            if article != item || place == IN_USE || warehouse.is_some_and(|w| w != place) {
                continue;
            }
            for lot in &pile.lots {
                match lot.origin {
                    Some(origin) => *known.entry(origin).or_default() += lot.quantity,
                    None => *mixed.entry(place).or_default() += lot.quantity,
                }
            }
        }
        let mut receipts: Vec<Receipt> = book
            .movements
            .iter()
            .filter(|m| {
                m.item == item && warehouse.is_none_or(|w| w == m.warehouse) && is_receipt(m)
            })
            .rev()
            .map(|m| {
                // The newest receipts hold what is left of mixed pieces.
                let mut left = 0;
                let by_origin = m.receipt.and_then(|origin| known.get_mut(&origin));
                for stock in [by_origin, mixed.get_mut(&m.warehouse)]
                    .into_iter()
                    .flatten()
                {
                    let part = (*stock).min(m.quantity.units() - left);
                    *stock -= part;
                    left += part;
                }
                Receipt {
                    date: m.date,
                    number: m.number.clone(),
                    source: m.source.label(),
                    partner: m.partner.clone(),
                    quantity: m.quantity,
                    price: unit_price(m.value.cost, m.quantity),
                    left: Quantity::from_units(left),
                }
            })
            .collect();
        receipts.retain(|r| !in_stock || r.left != Quantity::ZERO);
        receipts.truncate(count.min(100));
        Ok(receipts)
    }

    /// The price without VAT of the last receipt of each article.
    pub(crate) fn last_costs(&self) -> Result<BTreeMap<i64, Price>> {
        let book = self.stock_book(None)?;
        Ok(book
            .movements
            .iter()
            .filter(|m| is_receipt(m))
            .map(|m| (m.item, unit_price(m.value.cost, m.quantity)))
            .collect())
    }

    pub fn price_changes(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<PriceChange>> {
        let documents = self.stock_documents(StockKind::Price, from, to)?;
        let catalog = self.catalog()?;
        let book = self.stock_book(None)?;
        let mut rows = Vec::new();
        for document in documents {
            for line in self.stored_stock_lines(document.id)? {
                let article = catalog.item(line.item)?;
                let own = book.movements.iter().filter(|m| {
                    m.source == Source::Stock(StockKind::Price)
                        && m.document == document.id
                        && m.line == line.id
                });
                let (mut stock, mut difference) = (0, Money::ZERO);
                for movement in own {
                    stock += movement.before.units();
                    difference += movement.value.total();
                }
                let old = line
                    .previous_price
                    .or(article.price_with_vat)
                    .unwrap_or_default();
                // Before validation the difference is what it would be.
                if !document.validated {
                    stock = book
                        .movements
                        .iter()
                        .filter(|m| {
                            // As validation will count it: the receipts of the day are in
                            // the stock already, what leaves it that day is not yet out.
                            let received = matches!(
                                m.source,
                                Source::Purchase | Source::Stock(StockKind::Opening)
                            );
                            m.item == line.item
                                && (m.date < document.header.date
                                    || received && m.date == document.header.date)
                                && catalog.at_sale_price(m.warehouse)
                                && self.sees_warehouse(m.warehouse)
                        })
                        .map(|m| m.quantity.units())
                        .sum();
                    let quantity = Quantity::from_units(stock);
                    difference = quantity.times_shown(line.price) - quantity.times_shown(old);
                }
                rows.push(PriceChange {
                    id: document.id,
                    number: document.header.number.clone(),
                    date: document.header.date,
                    validated: document.validated,
                    item: line.item,
                    line: line.id,
                    code: article.code.clone(),
                    name: article.name.clone(),
                    stock: Quantity::from_units(stock),
                    old,
                    new: line.price,
                    difference,
                });
            }
        }
        Ok(rows)
    }

    /// The preset price last used for a product.
    pub fn last_preset_price(&self, item: i64) -> Result<Option<Price>> {
        Ok(self
            .conn
            .query_row(
                "SELECT price FROM stock_doc WHERE kind = 'production' AND item = ?1
                 AND price > 0 ORDER BY date DESC, id DESC LIMIT 1",
                [item],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn stock_employee(&self, document: i64) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT employee FROM stock_doc_employee WHERE doc = ?1",
                [document],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Who receives the objects of a put-into-use or scrapping voucher.
    pub fn set_stock_employee(
        &mut self,
        actor: &Actor,
        document: i64,
        employee: Option<i64>,
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.stock_document(document)?.0;
        if !matches!(header.header.kind, StockKind::Use | StockKind::Scrap) {
            return Err(Error::Refused(
                "Salariatul se alege la darea în folosință și la casare",
            ));
        }
        tx.execute("DELETE FROM stock_doc_employee WHERE doc = ?1", [document])?;
        if let Some(employee) = employee {
            let sql = "SELECT code, name FROM employee WHERE id = ?1";
            self.find(sql, [employee], "Salariatul")?;
            tx.execute(
                "INSERT INTO stock_doc_employee VALUES (?1, ?2)",
                [document, employee],
            )?;
        }
        log(
            &tx,
            actor,
            "salariat pe proces verbal",
            &header.header.number,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Makes one unvalidated price-change minute for each article with stock movements in a
    /// warehouse kept at sale price: its price changes by `percent`, rounded to `decimals`.
    pub fn generate_price_changes(
        &mut self,
        actor: &Actor,
        warehouse: i64,
        date: NaiveDate,
        percent: Percent,
        decimals: u32,
    ) -> Result<usize> {
        let tx = self.write()?;
        self.check_date(actor, date)?;
        let catalog = self.catalog()?;
        if !catalog.at_sale_price(warehouse) {
            return Err(Error::Refused("Alegeți o gestiune la preț de vânzare"));
        }
        if decimals > 4 {
            return Err(Error::OutOfRange("Zecimale"));
        }
        let book = self.stock_book_until(None, Some(date))?;
        let mut wanted: BTreeMap<i64, Price> = BTreeMap::new();
        let step = 10_i64.pow(4 - decimals);
        for movement in book.movements.iter().filter(|m| m.warehouse == warehouse) {
            let article = catalog.item(movement.item)?;
            let old = article.price_with_vat.unwrap_or_default();
            let new = old.scaled(10_000 + percent.units(), 10_000)?;
            let rounded = new.scaled(1, step)?.units() * step;
            wanted.insert(movement.item, Price::from_units(rounded));
        }
        let mut made = 0;
        for (item, price) in wanted {
            let current = catalog.item(item)?.price_with_vat.unwrap_or_default();
            if price == current || price <= Price::ZERO {
                continue;
            }
            let number = self.next_stock_number(StockKind::Price)?;
            // The new price counts in every warehouse at sale price, not only this one.
            tx.execute(
                "INSERT INTO stock_doc (kind, number, date, quantity, price, notes)
                 VALUES ('price', ?1, ?2, 0, 0, '')",
                params![number, date],
            )?;
            tx.execute(
                "INSERT INTO stock_line (doc, item, quantity, price, value, notes)
                 VALUES (?1, ?2, 0, ?3, 0, '')",
                params![tx.last_insert_rowid(), item, price],
            )?;
            made += 1;
        }
        log(&tx, actor, "generare schimbări de preț", &made.to_string())?;
        tx.commit()?;
        Ok(made)
    }

    /// The articles that the sales of a warehouse kept at sale price, up to a date, took at
    /// another price than theirs; for each the last such sale. As the reference program, the change of the
    /// price is dated the day before that sale.
    pub fn sold_prices(&self, warehouse: i64, date: NaiveDate) -> Result<Vec<PriceDifference>> {
        let catalog = self.catalog()?;
        if !catalog.at_sale_price(warehouse) {
            return Err(Error::Refused("Alegeți o gestiune la preț de vânzare"));
        }
        let filter = crate::document::DocumentFilter {
            to: Some(date),
            validated: Some(true),
            ..crate::document::DocumentFilter::default()
        };
        let mut sold: BTreeMap<i64, (NaiveDate, Price)> = BTreeMap::new();
        for document in self.documents(Direction::Out, &filter)? {
            for line in self.lines(document.id)? {
                let (Some(place), Some(item)) = (line.warehouse, line.item) else {
                    continue;
                };
                if place != warehouse || line.quantity.units() <= 0 {
                    continue;
                }
                // Documents come by date, so the last sale wins.
                let price = unit_price(line.total, line.quantity);
                sold.insert(item, (document.header.date, price));
            }
        }
        let open = self.current_month()?;
        let mut found = Vec::new();
        for (item, (on, price)) in sold {
            let article = catalog.item(item)?;
            let current = article.price_with_vat.unwrap_or_default();
            if price == current || price <= Price::ZERO {
                continue;
            }
            // A day of a closed month takes no price change.
            let before = on.pred_opt().filter(|d| Month::of(*d) >= open);
            found.push(PriceDifference {
                item,
                name: article.name.clone(),
                date: before.unwrap_or(on),
                current,
                price,
            });
        }
        Ok(found)
    }
}
