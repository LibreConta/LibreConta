//! `Preluare stocuri inițiale`: the stock of before the program as one flat table. Its lines
//! stand in stock documents of the kind `opening`, which are validated together.

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::catalog::check_sale_price;
use crate::decimal::{Price, Quantity};
use crate::document::ValidationReport;
use crate::ledger::{Actor, Ledger, log};
use crate::lots::Lines;
use crate::money::Money;
use crate::period::Month;
use crate::stock::{Source, StockKind, unit_price};
use crate::stock_doc::{NewStockLine, StockHeader};
use crate::{Error, Result};

#[derive(Debug, Clone, Serialize)]
pub struct OpeningLine {
    pub id: i64,
    /// The stock document that holds the line, for its serial numbers and lots.
    pub document: i64,
    pub date: NaiveDate,
    pub validated: bool,
    pub warehouse: i64,
    pub warehouse_name: String,
    pub item: i64,
    pub code: String,
    pub name: String,
    /// The code and the name of the type of the article.
    pub item_type: String,
    pub type_name: String,
    pub unit: String,
    pub quantity: Quantity,
    pub price: Price,
    pub value: Money,
    /// The sale price with VAT: that of the day for goods kept at it, or else today's.
    pub sale_price: Price,
}

#[derive(Debug, Clone, Serialize)]
pub struct OpeningStock {
    /// `Luna de începere a folosirii programului`, for the stock.
    pub month: Month,
    pub lines: Vec<OpeningLine>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewOpeningLine {
    /// The month chosen above the table; kept as it is when empty.
    #[serde(default)]
    pub month: Option<Month>,
    pub warehouse: i64,
    pub item: i64,
    pub quantity: Quantity,
    pub price: Price,
    /// Quantity by price when empty.
    #[serde(default)]
    pub value: Option<Money>,
    /// Kept as the article has it when empty.
    #[serde(default)]
    pub sale_price: Option<Price>,
}

impl Ledger {
    /// The documents of the opening stock: number, day and whether they are validated.
    fn opening_documents(&self) -> Result<Vec<(i64, NaiveDate, bool)>> {
        let mut statement = self.conn.prepare(
            "SELECT id, date, validated FROM stock_doc WHERE kind = 'opening' ORDER BY date, id",
        )?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let mut shown = Vec::new();
        for row in rows {
            let (id, date, validated) = row?;
            // A document that touches a closed warehouse is not listed.
            let places = self.stock_document_warehouses(id)?;
            if places.iter().all(|&w| self.sees_warehouse(w)) {
                shown.push((id, date, validated));
            }
        }
        Ok(shown)
    }

    /// The month of what is typed, or of what was taken over last, or else the first month of
    /// the books that is still open.
    fn opening_month(&self, documents: &[(i64, NaiveDate, bool)]) -> Result<Month> {
        let open = documents.iter().rfind(|d| !d.2);
        if let Some(document) = open.or(documents.last()) {
            return Ok(Month::of(document.1));
        }
        let start = self.require_start()?;
        let mut month = start;
        // Books of a hundred years are none; the start then says why it cannot be used.
        for _ in 0..1_200 {
            if self.opening_day(month).is_ok() {
                return Ok(month);
            }
            month = month.next();
        }
        Ok(start)
    }

    /// The day of new opening stock: of the given month, or of the one of the table.
    pub(crate) fn opening_start(&self, month: Option<Month>) -> Result<NaiveDate> {
        let month = match month {
            Some(month) => month,
            None => self.opening_month(&self.opening_documents()?)?,
        };
        self.opening_day(month)
    }

    pub fn opening_stock(&self) -> Result<OpeningStock> {
        let documents = self.opening_documents()?;
        let catalog = self.catalog()?;
        let mut lines = Vec::new();
        for &(document, date, validated) in &documents {
            let place = self.stock_place(document)?;
            for line in self.stored_stock_lines(document)? {
                let item = catalog.item(line.item)?;
                let kind = catalog.item_type(line.item)?;
                let warehouse = line
                    .warehouse
                    .or(place)
                    .ok_or(Error::MissingField("Gestiunea"))?;
                let retail = line.retail.map(|value| unit_price(value, line.quantity));
                lines.push(OpeningLine {
                    id: line.id,
                    document,
                    date,
                    validated,
                    warehouse,
                    warehouse_name: catalog.warehouse(warehouse)?.name.clone(),
                    item: line.item,
                    code: item.code.clone(),
                    name: item.name.clone(),
                    item_type: kind.code.clone(),
                    type_name: kind.name.clone(),
                    unit: item.unit.to_uppercase(),
                    quantity: line.quantity,
                    price: line.price,
                    value: line.value,
                    sale_price: retail.or(item.price_with_vat).unwrap_or_default(),
                });
            }
        }
        Ok(OpeningStock {
            month: self.opening_month(&documents)?,
            lines,
        })
    }

    fn stock_place(&self, document: i64) -> Result<Option<i64>> {
        let sql = "SELECT warehouse FROM stock_doc WHERE id = ?1";
        Ok(self.conn.query_row(sql, [document], |r| r.get(0))?)
    }

    /// Adds a line when `id` is empty, or else changes that one.
    pub fn save_opening_line(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        new: &NewOpeningLine,
    ) -> Result<i64> {
        let tx = self.write()?;
        let documents = self.opening_documents()?;
        let document = match id {
            Some(id) => self.open_opening_line(id)?,
            None => {
                let day = self.opening_start(new.month)?;
                let open = documents.iter().find(|d| !d.2 && d.1 == day);
                match open {
                    Some(open) => open.0,
                    None => {
                        let header = StockHeader {
                            kind: StockKind::Opening,
                            number: String::new(),
                            date: day,
                            warehouse: Some(new.warehouse),
                            target: None,
                            item: None,
                            quantity: Quantity::ZERO,
                            price: Price::ZERO,
                            notes: String::new(),
                        };
                        self.put_stock_document(&tx, actor, None, &header)?
                    }
                }
            }
        };
        let header = self.stock_document(document)?.0.header;
        self.opening_day(Month::of(header.date))?;
        self.check_date(actor, header.date)?;
        self.usable_item(new.item)?;
        let catalog = self.catalog()?;
        let typed = NewStockLine {
            warehouse: Some(new.warehouse).filter(|w| Some(*w) != header.warehouse),
            item: new.item,
            quantity: new.quantity,
            price: new.price,
            value: new.value,
            ..NewStockLine::default()
        };
        let mut line = self.complete_stock_line(&catalog, &header, &typed)?;
        // A typed value gives the price back.
        if new.price == Price::ZERO && new.value.is_some() {
            line.price = unit_price(line.value.unwrap_or_default(), line.quantity);
        }
        if let Some(id) = id {
            let same = "SELECT 1 FROM stock_line WHERE id = ?1 AND item = ?2 AND warehouse IS ?3";
            if !tx
                .prepare_cached(same)?
                .exists(params![id, line.item, line.warehouse])?
            {
                self.drop_choice(&tx, Lines::Stock, id)?;
            }
        }
        let written = self.write_stock_line(&tx, document, id, &line)?;
        if let Some(price) = new.sale_price {
            self.price_of_opening(&tx, actor, new.item, price)?;
        }
        let name = &catalog.item(new.item)?.name;
        log(&tx, actor, "salvare stoc inițial", name)?;
        tx.commit()?;
        Ok(written)
    }

    /// The sale price of the table is the one of the article.
    fn price_of_opening(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        item: i64,
        price: Price,
    ) -> Result<()> {
        if price.is_negative() {
            return Err(Error::OutOfRange("Preț vânzare"));
        }
        check_sale_price(price)?;
        let catalog = self.catalog()?;
        let article = catalog.item(item)?;
        let known = article.price_with_vat.unwrap_or_default();
        if known == price {
            return Ok(());
        }
        if known != Price::ZERO {
            actor.confirm(format!(
                "Articolul {} are prețul de vânzare cu TVA {known}. Îl schimbați în {price}?",
                article.name
            ))?;
        }
        self.set_sale_price(tx, item, price)
    }

    /// The document of a line that can still change.
    fn open_opening_line(&self, line: i64) -> Result<i64> {
        let found: Option<(i64, bool, String)> = self
            .conn
            .query_row(
                "SELECT d.id, d.validated, d.number FROM stock_line l
                 JOIN stock_doc d ON d.id = l.doc WHERE l.id = ?1 AND d.kind = 'opening'",
                [line],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        match found {
            Some((document, false, _)) => Ok(document),
            Some((_, true, number)) => Err(Error::Validated(number)),
            None => Err(Error::UnknownRecord("Linia")),
        }
    }

    pub fn delete_opening_line(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let document = self.open_opening_line(id)?;
        tx.execute("DELETE FROM stock_line WHERE id = ?1", [id])?;
        // A document without lines is of no use, and could not be validated.
        tx.execute(
            "DELETE FROM stock_doc WHERE id = ?1
                 AND NOT EXISTS (SELECT 1 FROM stock_line WHERE doc = ?1)",
            [document],
        )?;
        log(&tx, actor, "ștergere stoc inițial", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Moves what is not validated yet to another start month.
    pub fn set_opening_month(&mut self, actor: &Actor, month: Month) -> Result<()> {
        let tx = self.write()?;
        let day = self.opening_day(month)?;
        self.check_date(actor, day)?;
        for (document, _, validated) in self.opening_documents()? {
            if !validated {
                tx.execute(
                    "UPDATE stock_doc SET date = ?2 WHERE id = ?1",
                    params![document, day],
                )?;
            }
        }
        log(&tx, actor, "luna stocurilor inițiale", &month.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Validates the whole table, or nothing.
    pub fn validate_opening_stock(&mut self, actor: &Actor) -> Result<ValidationReport> {
        let open: Vec<(i64, NaiveDate)> = self
            .opening_documents()?
            .into_iter()
            .filter(|d| !d.2)
            .map(|d| (d.0, d.1))
            .collect();
        if open.is_empty() {
            return Err(Error::Refused("Nu există stocuri inițiale nevalidate"));
        }
        self.confirm_earlier_stock(actor, &open)?;
        // Tried on a copy first, so that a refusal leaves the table as it was.
        let mut report = ValidationReport::default();
        for ledger in [&mut self.scratch()?, self] {
            report.warnings.clear();
            for &(document, _) in &open {
                let made = ledger.validate_stock_document(actor, document)?;
                report.warnings.extend(made.warnings);
            }
        }
        Ok(report)
    }

    /// With a later start month the stock can have movements before it, and what is taken
    /// over is then added to them.
    fn confirm_earlier_stock(&self, actor: &Actor, open: &[(i64, NaiveDate)]) -> Result<()> {
        let catalog = self.catalog()?;
        let book = self.stock_book(None)?;
        let mut names: Vec<&str> = Vec::new();
        for &(document, day) in open {
            let place = self.stock_place(document)?;
            for line in self.stored_stock_lines(document)? {
                let warehouse = line.warehouse.or(place);
                let moved = book.movements.iter().any(|m| {
                    m.date < day
                        && m.item == line.item
                        && Some(m.warehouse) == warehouse
                        && m.source != Source::Stock(StockKind::Opening)
                });
                if moved {
                    names.push(&catalog.item(line.item)?.name);
                }
            }
        }
        names.sort_unstable();
        names.dedup();
        if names.is_empty() {
            return Ok(());
        }
        let count = names.len();
        names.truncate(10);
        actor.confirm(format!(
            "Articole cu mișcări de stoc înainte de luna de începere ({count}): {}. Stocul inițial \
             se adaugă la ele. Continuați?",
            names.join(", ")
        ))
    }

    /// Takes back the validation of the months that are still open.
    pub fn devalidate_opening_stock(&mut self, actor: &Actor) -> Result<()> {
        let mut refused = None;
        let mut open = Vec::new();
        for (document, date, validated) in self.opening_documents()? {
            if !validated {
                continue;
            }
            match self.require_unbooked_stock(date) {
                Ok(()) => open.push(document),
                Err(error) => refused = Some(error),
            }
        }
        if open.is_empty() {
            return Err(refused.unwrap_or(Error::Refused("Nu există stocuri inițiale validate")));
        }
        for ledger in [&mut self.scratch()?, self] {
            for &document in &open {
                ledger.devalidate_stock_document(actor, document)?;
            }
        }
        Ok(())
    }
}
