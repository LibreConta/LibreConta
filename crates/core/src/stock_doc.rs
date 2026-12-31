//! Opening stock, transfers, consumption, production and the other stock operations: one
//! header with lines, validated and devalidated like a purchase. Recipes of products.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Datelike, Months, NaiveDate};
use rusqlite::{OptionalExtension, Row, Transaction, named_params, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::catalog::{WarehouseKind, check_sale_price};
use crate::decimal::{Percent, Price, Quantity};
use crate::document::{ValidationReport, check_size};
use crate::ledger::{Actor, Ledger, log};
use crate::lots::Lines;
use crate::money::Money;
use crate::numbering::NumberKind;
use crate::period::Month;
use crate::stock::{
    Book, Catalog, IN_USE, Movement, Posting, SaleTerms, Source, StockKind, unit_price,
};
use crate::stock_rules::CountType;
use crate::{Error, Result};

/// Larger quantities are typing mistakes, and their products must stay inside 64 bits.
const LIMIT: i64 = 1_000_000_000_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StockHeader {
    pub kind: StockKind,
    /// The next one of its kind when empty.
    #[serde(default)]
    pub number: String,
    pub date: NaiveDate,
    #[serde(default)]
    pub warehouse: Option<i64>,
    /// The receiving warehouse of a transfer.
    #[serde(default)]
    pub target: Option<i64>,
    /// The product of a production, or the item that is taken apart.
    #[serde(default)]
    pub item: Option<i64>,
    #[serde(default)]
    pub quantity: Quantity,
    /// The preset price of a product.
    #[serde(default)]
    pub price: Price,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct StockDocument {
    pub id: i64,
    #[serde(flatten)]
    pub header: StockHeader,
    pub validated: bool,
    /// The product at its preset price, the cost of what is taken apart, or else the lines.
    pub value: Money,
    /// The consumption of a production, or what a disassembly gives.
    pub lines_value: Money,
    /// Who got the objects of a put-into-use or scrapping voucher; filled for the list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub employee: Option<i64>,
    /// What a stocktaking found more and less, and its type; filled for the list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<Found>,
}

/// The sums of the differences of a stocktaking.
#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub plus: Money,
    pub minus: Money,
    pub count_type: Option<CountType>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NewStockLine {
    /// Empty for the warehouse of the document.
    pub warehouse: Option<i64>,
    pub item: i64,
    /// The receiving item of a transfer, when it is another one.
    pub target: Option<i64>,
    pub quantity: Quantity,
    pub price: Price,
    pub value: Option<Money>,
    pub account: Option<Symbol>,
    pub notes: String,
    /// The sale price counted by a stocktaking of a warehouse kept at sale price.
    pub sale_price: Option<Price>,
    /// The day of a consumption line of a long production; the document date when empty.
    pub date: Option<NaiveDate>,
}

/// A line as stored.
#[derive(Debug, Clone)]
pub(crate) struct StoredLine {
    pub id: i64,
    pub warehouse: Option<i64>,
    pub item: i64,
    pub target: Option<i64>,
    pub quantity: Quantity,
    pub price: Price,
    pub value: Money,
    pub account: Option<Symbol>,
    pub notes: String,
    pub retail: Option<Money>,
    pub retail_vat: Option<Money>,
    pub sale_price: Option<Price>,
    pub sale_rate: Option<Percent>,
    pub previous_price: Option<Price>,
}

impl StoredLine {
    pub fn terms(&self) -> Option<SaleTerms> {
        self.sale_price.zip(self.sale_rate)
    }
}

/// A line with its cost, computed for what leaves the stock.
#[derive(Debug, Clone, Serialize)]
pub struct StockLine {
    pub id: i64,
    pub warehouse: Option<i64>,
    pub item: i64,
    pub code: String,
    pub name: String,
    pub unit: String,
    pub target: Option<i64>,
    pub quantity: Quantity,
    pub price: Price,
    pub value: Money,
    pub account: Option<Symbol>,
    pub notes: String,
    /// The stock before the line, for a stocktaking and a price change.
    pub book: Option<Quantity>,
    /// The name of the item type.
    pub kind_name: String,
    /// The sale price before a price change.
    pub previous: Option<Price>,
    /// The price at which the books carried a counted article.
    pub listed: Option<Price>,
    /// The sale price counted.
    pub sale_price: Option<Price>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeLine {
    pub component: i64,
    /// For one piece of the product.
    pub quantity: Quantity,
}

fn in_range(quantity: Quantity) -> bool {
    quantity.units().abs() <= LIMIT
}

/// Values that stay on an article with no quantity at the end of `date`, by warehouse and
/// article.
fn leftovers(book: &Book, date: NaiveDate) -> BTreeMap<(i64, i64), Money> {
    let mut held = BTreeMap::<(i64, i64), (i64, Money)>::new();
    for movement in book.movements.iter().filter(|m| m.date <= date) {
        let entry = held.entry((movement.warehouse, movement.item)).or_default();
        entry.0 += movement.quantity.units();
        entry.1 += movement.value.total();
    }
    held.into_iter()
        .filter(|(_, (quantity, value))| *quantity == 0 && !value.is_zero())
        .map(|(key, (_, value))| (key, value))
        .collect()
}

fn header_from_row(row: &Row<'_>) -> rusqlite::Result<StockDocument> {
    Ok(StockDocument {
        id: row.get("id")?,
        header: StockHeader {
            kind: row.get("kind")?,
            number: row.get("number")?,
            date: row.get("date")?,
            warehouse: row.get("warehouse")?,
            target: row.get("target")?,
            item: row.get("item")?,
            quantity: row.get("quantity")?,
            price: row.get("price")?,
            notes: row.get("notes")?,
        },
        validated: row.get("validated")?,
        value: Money::ZERO,
        lines_value: Money::ZERO,
        employee: None,
        found: None,
    })
}

fn line_from_row(row: &Row<'_>) -> rusqlite::Result<StoredLine> {
    Ok(StoredLine {
        id: row.get("id")?,
        warehouse: row.get("warehouse")?,
        item: row.get("item")?,
        target: row.get("target")?,
        quantity: row.get("quantity")?,
        price: row.get("price")?,
        value: row.get("value")?,
        account: row.get("account")?,
        notes: row.get("notes")?,
        retail: row.get("retail")?,
        retail_vat: row.get("retail_vat")?,
        sale_price: row.get("sale_price")?,
        sale_rate: row.get("sale_rate")?,
        previous_price: row.get("previous_price")?,
    })
}

/// The first movement of each line of the stock documents, by document and line.
type Moved<'a> = HashMap<(i64, i64), &'a Movement>;

fn moved(book: &Book) -> Moved<'_> {
    let mut moved = Moved::new();
    for movement in &book.movements {
        if matches!(movement.source, Source::Stock(_)) {
            moved
                .entry((movement.document, movement.line))
                .or_insert(movement);
        }
    }
    moved
}

/// The lines with their costs, and the header with its values.
fn valued(
    catalog: &Catalog,
    moved: &Moved<'_>,
    document: &mut StockDocument,
    lines: Vec<StoredLine>,
) -> Result<Vec<StockLine>> {
    let kind = document.header.kind;
    let id = document.id;
    let own = |line: i64| moved.get(&(id, line)).copied();
    let mut shown = Vec::with_capacity(lines.len());
    for line in lines {
        let item = catalog.item(line.item)?;
        let movement = own(line.id);
        let cost = movement.map_or(Money::ZERO, |m| m.value.total());
        let issue = match kind {
            StockKind::Transfer | StockKind::Consumption | StockKind::Production => true,
            StockKind::Use | StockKind::Scrap => true,
            StockKind::Special => line.quantity.is_negative(),
            _ => false,
        };
        let value = match kind {
            _ if issue => -cost,
            StockKind::Count | StockKind::Price => cost,
            _ => line.value,
        };
        let book_quantity = matches!(kind, StockKind::Count | StockKind::Price)
            .then(|| movement.map(|m| m.compared))
            .flatten();
        let price = match kind {
            StockKind::Count | StockKind::Price | StockKind::Adjustment => line.price,
            // An issue at average cost shows the average, not the rounded value per piece.
            _ => movement
                .and_then(|m| m.average)
                // A discharge of special operations has a negative quantity, not price.
                .unwrap_or_else(|| {
                    Price::from_units(unit_price(value, line.quantity).units().abs())
                }),
        };
        shown.push(StockLine {
            id: line.id,
            warehouse: line.warehouse,
            item: line.item,
            code: item.code.clone(),
            name: item.name.clone(),
            unit: item.unit.to_uppercase(),
            target: line.target,
            quantity: line.quantity,
            price,
            value,
            account: line.account,
            notes: line.notes,
            book: book_quantity,
            kind_name: catalog.item_type(line.item)?.name.clone(),
            previous: (kind == StockKind::Price)
                .then(|| line.previous_price.or(item.price_with_vat))
                .flatten(),
            listed: None,
            sale_price: None,
        });
    }
    document.lines_value = shown.iter().map(|l| l.value).sum();
    document.value = match kind {
        StockKind::Production => document.header.quantity.times(document.header.price)?,
        StockKind::Disassembly => own(0).map_or(Money::ZERO, |m| -m.value.total()),
        _ => document.lines_value,
    };
    Ok(shown)
}

impl Ledger {
    pub(crate) fn counted_stock_documents(
        &self,
        preview: Option<i64>,
    ) -> Result<Vec<StockDocument>> {
        let mut statement = self.conn.prepare(
            "SELECT * FROM stock_doc WHERE validated OR id = ?1 OR id IN (
                 SELECT l.doc FROM production_line p JOIN stock_line l ON l.id = p.line
                 WHERE p.validated)
             ORDER BY id",
        )?;
        let rows = statement.query_map([preview], header_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn stored_stock_lines(&self, document: i64) -> Result<Vec<StoredLine>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT * FROM stock_line WHERE doc = ?1 ORDER BY id")?;
        let rows = statement.query_map([document], line_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn stock_header(&self, id: i64) -> Result<StockDocument> {
        self.conn
            .query_row(
                "SELECT * FROM stock_doc WHERE id = ?1",
                [id],
                header_from_row,
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Documentul"))
    }

    pub fn stock_documents(
        &self,
        kind: StockKind,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<StockDocument>> {
        let mut statement = self.conn.prepare(
            "SELECT * FROM stock_doc WHERE kind = ?1 AND date BETWEEN ?2 AND ?3 ORDER BY date, id",
        )?;
        let mut documents: Vec<StockDocument> = statement
            .query_map(params![kind.code(), from, to], header_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        // A document that touches a closed warehouse is not listed.
        if !self.restriction.borrow().warehouses.is_empty() {
            let mut shown = Vec::new();
            for document in documents {
                let places = self.stock_document_warehouses(document.id)?;
                if places.iter().all(|&w| self.sees_warehouse(w)) {
                    shown.push(document);
                }
            }
            documents = shown;
        }
        let catalog = self.catalog()?;
        let book = self.stock_book(None)?;
        let moved = moved(&book);
        for document in &mut documents {
            let lines = self.stored_stock_lines(document.id)?;
            let lines = valued(&catalog, &moved, document, lines)?;
            if kind == StockKind::Count {
                let values = lines.iter().map(|l| l.value);
                document.found = Some(Found {
                    plus: values.clone().filter(|v| !v.is_negative()).sum(),
                    minus: -values.filter(|v| v.is_negative()).sum::<Money>(),
                    count_type: self.count_type(document.id)?,
                });
            }
            if matches!(kind, StockKind::Use | StockKind::Scrap) {
                document.employee = self.stock_employee(document.id)?;
            }
        }
        Ok(documents)
    }

    /// One document with its lines. Costs are shown before validation too.
    pub fn stock_document(&self, id: i64) -> Result<(StockDocument, Vec<StockLine>)> {
        let mut document = self.stock_header(id)?;
        let lines = self.stored_stock_lines(id)?;
        let book = self.stock_book(Some(id))?;
        let mut lines = valued(&self.catalog()?, &moved(&book), &mut document, lines)?;
        if document.header.kind == StockKind::Count {
            let prices = self.count_prices()?;
            for line in &mut lines {
                (line.listed, line.sale_price) = prices.get(&line.id).copied().unwrap_or_default();
            }
        }
        Ok((document, lines))
    }

    /// The entries that the document gets from the stock step of the month closing.
    pub fn stock_document_entries(&self, id: i64) -> Result<Vec<Posting>> {
        let from = (Source::Stock(self.stock_header(id)?.header.kind), id);
        let mut postings = self.stock_book(Some(id))?.postings;
        postings.retain(|p| p.from == from);
        Ok(postings)
    }

    /// An unvalidated document whose month is open and not yet booked.
    fn open_stock_document(&self, actor: &Actor, id: i64) -> Result<StockDocument> {
        let document = self.stock_header(id)?;
        if document.validated {
            return Err(Error::Validated(document.header.number));
        }
        if let Some(sale) = self.sale_of_production(id)? {
            return Err(Error::Rule(format!(
                "Bonul este generat din ieșirea {sale}. Devalidați ieșirea"
            )));
        }
        self.require_note_of_order(id, None)?;
        // The consumption of a long production has its own days; the product date is only
        // expected.
        if !self.is_long(id)? {
            self.check_date(actor, document.header.date)?;
        }
        Ok(document)
    }

    /// The first day of the month from which the stock is followed here. It can be a later
    /// one than that of the books, but not a closed one.
    pub(crate) fn opening_day(&self, month: Month) -> Result<NaiveDate> {
        if let Some(closed) = self.closed_through()?.filter(|closed| month <= *closed) {
            return Err(Error::Rule(format!(
                "Luna {} este închisă. Alegeți o lună de începere după {}",
                month.title(),
                closed.title()
            )));
        }
        let start = self.require_start()?;
        if month < start {
            return Err(Error::Rule(format!(
                "Datele contabile încep din {}. Stocurile nu pot începe mai devreme",
                start.title()
            )));
        }
        let day = month.first_day();
        self.require_unbooked_stock(day)?;
        Ok(day)
    }

    fn quantity_warehouse(&self, catalog: &Catalog, id: Option<i64>) -> Result<i64> {
        let id = id.ok_or(Error::MissingField("Gestiunea"))?;
        if catalog.warehouse(id)?.kind == WarehouseKind::QuantityValue {
            Ok(id)
        } else {
            Err(Error::Refused("Alegeți o gestiune cantitativ-valorică"))
        }
    }

    pub fn save_stock_document(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        header: &StockHeader,
    ) -> Result<StockDocument> {
        let tx = self.write()?;
        let id = self.put_stock_document(&tx, actor, id, header)?;
        tx.commit()?;
        Ok(self.stock_document(id)?.0)
    }

    pub(crate) fn put_stock_document(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        id: Option<i64>,
        header: &StockHeader,
    ) -> Result<i64> {
        let kind = header.kind;
        let catalog = self.catalog()?;
        let options = self.options()?;
        // A production keeps the cycle it was made with.
        let long = match id {
            Some(id) => self.is_long(id)?,
            None => {
                kind == StockKind::Production
                    && (options.long_production || options.variable_production)
            }
        };
        if let Some(id) = id {
            let old = self.open_stock_document(actor, id)?;
            if old.header.kind != kind {
                return Err(Error::UnknownRecord("Documentul"));
            }
            self.require_note_of_order(id, header.item)?;

            // The book quantities of the lines are those of the day and the warehouse.
            if kind == StockKind::Count
                && (old.header.date, old.header.warehouse) != (header.date, header.warehouse)
                && !self.stored_stock_lines(id)?.is_empty()
            {
                return Err(Error::Refused(
                    "Inventarul are linii. Data și gestiunea lui nu se mai schimbă",
                ));
            }
        }
        let mut saved = header.clone();
        if kind == StockKind::Opening {
            saved.date = self.opening_day(Month::of(saved.date))?;
        }
        self.check_date(actor, saved.date)?;
        saved.warehouse = match kind {
            // The warehouse of a scrapping only says where the minute belongs, as in the reference program:
            // what is scrapped is in use.
            StockKind::Scrap => saved
                .warehouse
                .map(|w| catalog.warehouse(w).map(|_| w))
                .transpose()?,
            // A price change without one counts in every warehouse at sale price.
            StockKind::Price if saved.warehouse.is_none() => {
                let any = catalog
                    .warehouses
                    .values()
                    .any(|w| w.at_sale_price && w.kind == WarehouseKind::QuantityValue);
                if !any {
                    return Err(Error::Refused("Nu există gestiuni la preț de vânzare"));
                }
                None
            }
            _ => Some(self.quantity_warehouse(&catalog, saved.warehouse)?),
        };
        saved.target = match kind {
            StockKind::Transfer => {
                let target = saved
                    .target
                    .ok_or(Error::MissingField("Gestiunea primitoare"))?;
                catalog.warehouse(target)?;
                Some(target)
            }
            _ => None,
        };
        if kind == StockKind::Price && saved.warehouse.is_some_and(|w| !catalog.at_sale_price(w)) {
            return Err(Error::Refused("Alegeți o gestiune la preț de vânzare"));
        }
        if matches!(kind, StockKind::Production | StockKind::Disassembly) {
            let item = saved.item.ok_or(Error::MissingField("Articol"))?;
            let article = catalog.item_type(item)?;
            // A long service in progress is followed too.
            if (article.unstocked && !long) || kind == StockKind::Production && !article.produced {
                return Err(Error::Refused(
                    "Articolul nu este de un tip permis în acest document",
                ));
            }
            // The output of a variable production is known only when it is ready.
            let unknown = long && options.variable_production && saved.quantity == Quantity::ZERO;
            if (saved.quantity.units() <= 0 && !unknown) || !in_range(saved.quantity) {
                return Err(Error::OutOfRange("Cantitate"));
            }
            if saved.price.is_negative() {
                return Err(Error::OutOfRange("Preț"));
            }
            saved.quantity.times(saved.price)?;
        } else {
            (saved.item, saved.quantity, saved.price) = (None, Quantity::ZERO, Price::ZERO);
        }
        saved.number = saved.number.trim().to_owned();
        if saved.number.is_empty() {
            let range = match kind {
                StockKind::Transfer => Some(NumberKind::Transfer),
                StockKind::Consumption => Some(NumberKind::Consumption),
                StockKind::Production | StockKind::Disassembly => Some(NumberKind::Production),
                StockKind::Special => Some(NumberKind::Special),
                StockKind::Count => Some(NumberKind::Count),
                StockKind::Use => Some(NumberKind::Use),
                StockKind::Scrap => Some(NumberKind::Scrap),
                StockKind::Price => Some(NumberKind::Price),
                StockKind::Opening | StockKind::Adjustment => None,
            };
            let ranged = match range {
                Some(range) => self.range_number(actor, range, saved.date.year())?,
                None => None,
            };
            saved.number = match ranged {
                Some(number) => number,
                None => self.next_stock_number(kind)?,
            };
        }
        tx.execute(
            "INSERT INTO stock_doc (id, kind, number, date, warehouse, target, item, quantity,
                 price, notes)
             VALUES (:id, :kind, :number, :date, :warehouse, :target, :item, :quantity,
                 :price, :notes)
             ON CONFLICT (id) DO UPDATE SET (number, date, warehouse, target, item, quantity,
                 price, notes)
             = (:number, :date, :warehouse, :target, :item, :quantity, :price, :notes)",
            named_params! {
                ":id": id,
                ":kind": kind.code(),
                ":number": saved.number,
                ":date": saved.date,
                ":warehouse": saved.warehouse,
                ":target": saved.target,
                ":item": saved.item,
                ":quantity": saved.quantity,
                ":price": saved.price,
                ":notes": saved.notes,
            },
        )?;
        let new = id.is_none();
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        if new && long {
            tx.execute("INSERT INTO production_long VALUES (?1)", [id])?;
        }
        // A new stocktaking starts from the book stock, and a production from the recipe.
        if new && matches!(kind, StockKind::Count | StockKind::Production) {
            self.add_computed_lines(tx, id, &saved)?;
        }
        let detail = format!("{} {}", kind.label(), saved.number);
        log(tx, actor, "salvare document de stoc", &detail)?;
        Ok(id)
    }

    /// One adjustment for each warehouse where articles keep a value without quantity
    /// at the end of `date`. An article that already waits on an adjustment stays out,
    /// so a second call adds nothing. Gives the number of documents and of lines.
    pub fn adjust_every_warehouse(
        &mut self,
        actor: &Actor,
        date: NaiveDate,
    ) -> Result<(usize, usize)> {
        let tx = self.write()?;
        let catalog = self.catalog()?;
        let waiting: HashSet<(i64, i64)> = tx
            .prepare(
                "SELECT d.warehouse, l.item FROM stock_line l JOIN stock_doc d ON d.id = l.doc
                 WHERE d.kind = ?1 AND NOT d.validated",
            )?
            .query_map([StockKind::Adjustment.code()], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut found = BTreeMap::<i64, Vec<(i64, Money)>>::new();
        for ((warehouse, item), value) in leftovers(&self.stock_book(None)?, date) {
            // Objects in use are in no warehouse, and a warehouse by value has no quantities.
            let counted = catalog
                .warehouses
                .get(&warehouse)
                .is_some_and(|w| w.kind == WarehouseKind::QuantityValue);
            if counted && !waiting.contains(&(warehouse, item)) {
                found.entry(warehouse).or_default().push((item, value));
            }
        }
        let mut lines = 0;
        for (&warehouse, items) in &found {
            let header = StockHeader {
                kind: StockKind::Adjustment,
                number: String::new(),
                date,
                warehouse: Some(warehouse),
                target: None,
                item: None,
                quantity: Quantity::ZERO,
                price: Price::ZERO,
                notes: "Reglare automată".to_owned(),
            };
            let id = self.put_stock_document(&tx, actor, None, &header)?;
            for &(item, value) in items {
                let new = NewStockLine {
                    item,
                    value: Some(value),
                    ..NewStockLine::default()
                };
                let new = self.complete_stock_line(&catalog, &header, &new)?;
                self.write_stock_line(&tx, id, None, &new)?;
                lines += 1;
            }
        }
        tx.commit()?;
        Ok((found.len(), lines))
    }

    /// Productions and disassemblies share their numbers.
    pub(crate) fn next_stock_number(&self, kind: StockKind) -> Result<String> {
        let other = match kind {
            StockKind::Production => StockKind::Disassembly,
            StockKind::Disassembly => StockKind::Production,
            same => same,
        };
        let next: i64 = self.conn.query_row(
            "SELECT coalesce(max(CAST(number AS INTEGER)), 0) + 1 FROM stock_doc
             WHERE kind IN (?1, ?2) AND length(number) <= 18 AND number NOT GLOB '*[^0-9]*'",
            [kind.code(), other.code()],
            |r| r.get(0),
        )?;
        Ok(next.to_string())
    }

    pub fn delete_stock_document(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let document = self.open_stock_document(actor, id)?;
        if self.has_validated_consumption(id)? {
            return Err(Error::Refused(
                "Consumurile sunt validate. Devalidați-le mai întâi",
            ));
        }
        tx.execute("DELETE FROM stock_doc WHERE id = ?1", [id])?;
        let detail = format!(
            "{} {}",
            document.header.kind.label(),
            document.header.number
        );
        log(&tx, actor, "ștergere document de stoc", &detail)?;
        tx.commit()?;
        Ok(())
    }

    fn require_stock_line(&self, document: i64, id: i64) -> Result<()> {
        let sql = "SELECT 1 FROM stock_line WHERE id = ?1 AND doc = ?2";
        if self.conn.prepare(sql)?.exists([id, document])? {
            Ok(())
        } else {
            Err(Error::UnknownRecord("Linia"))
        }
    }

    /// Checks a typed line against the rules of its document.
    pub(crate) fn complete_stock_line(
        &self,
        catalog: &Catalog,
        header: &StockHeader,
        new: &NewStockLine,
    ) -> Result<NewStockLine> {
        let kind = header.kind;
        let item_type = catalog.item_type(new.item)?;
        let refused = Error::Refused("Articolul nu este de un tip permis în acest document");
        if item_type.unstocked {
            return Err(refused);
        }
        let consumed = matches!(kind, StockKind::Consumption | StockKind::Production);
        let object = item_type
            .account
            .as_ref()
            .is_some_and(|a| a.belongs_to("303"));
        if consumed && !item_type.consumable
            || matches!(kind, StockKind::Use | StockKind::Scrap) && !object
        {
            return Err(refused);
        }
        let units = new.quantity.units();
        let fits = match kind {
            StockKind::Count => units >= 0,
            StockKind::Special => units != 0,
            StockKind::Adjustment | StockKind::Price => true,
            _ => units > 0,
        };
        if !fits || !in_range(new.quantity) {
            return Err(Error::OutOfRange("Cantitate"));
        }
        if new.price.is_negative() {
            return Err(Error::OutOfRange("Preț"));
        }
        let mut line = new.clone();
        if matches!(kind, StockKind::Adjustment | StockKind::Price) {
            line.quantity = Quantity::ZERO;
        }
        line.warehouse = match kind {
            StockKind::Opening | StockKind::Production | StockKind::Disassembly => new
                .warehouse
                .map(|w| self.quantity_warehouse(catalog, Some(w)))
                .transpose()?,
            _ => None,
        };
        line.target = new
            .target
            .filter(|t| kind == StockKind::Transfer && *t != new.item);
        if let Some(target) = line.target
            && catalog.item_type(target)?.unstocked
        {
            return Err(refused);
        }
        if kind == StockKind::Special && units > 0 && new.value.is_some() {
            // A typed value gives the price back.
            line.price = unit_price(new.value.unwrap_or_default(), new.quantity);
        }
        line.value = Some(match kind {
            StockKind::Adjustment => new
                .value
                .filter(|v| !v.is_zero())
                .ok_or(Error::MissingField("Valoare"))?,
            StockKind::Opening | StockKind::Disassembly => match new.value {
                Some(value) => value,
                None => new.quantity.times(new.price)?,
            },
            StockKind::Special if units > 0 => match new.value {
                Some(value) => value,
                None => new.quantity.times(new.price)?,
            },
            _ => Money::ZERO,
        });
        check_size(new.quantity, line.value.unwrap_or_default())?;
        line.account = match kind {
            StockKind::Special => {
                let account = new
                    .account
                    .clone()
                    .ok_or(Error::MissingField("Cont corespondent"))?;
                self.account(&account)?;
                Some(account)
            }
            _ => None,
        };
        // In these two the price is a sale price.
        if kind == StockKind::Price && new.price == Price::ZERO {
            return Err(Error::MissingField("Preț nou"));
        }
        if matches!(kind, StockKind::Price | StockKind::Transfer) {
            check_sale_price(line.price)?;
        }
        Ok(line)
    }

    pub(crate) fn write_stock_line(
        &self,
        tx: &Transaction<'_>,
        document: i64,
        id: Option<i64>,
        line: &NewStockLine,
    ) -> Result<i64> {
        tx.execute(
            "INSERT INTO stock_line (id, doc, warehouse, item, target, quantity, price, value,
                 account, notes)
             VALUES (:id, :doc, :warehouse, :item, :target, :quantity, :price, :value,
                 :account, :notes)
             ON CONFLICT (id) DO UPDATE SET (warehouse, item, target, quantity, price, value,
                 account, notes)
             = (:warehouse, :item, :target, :quantity, :price, :value, :account, :notes)",
            named_params! {
                ":id": id,
                ":doc": document,
                ":warehouse": line.warehouse,
                ":item": line.item,
                ":target": line.target,
                ":quantity": line.quantity,
                ":price": line.price,
                ":value": line.value.unwrap_or_default(),
                ":account": line.account,
                ":notes": line.notes,
            },
        )?;
        let written = id.unwrap_or_else(|| tx.last_insert_rowid());
        if id.is_none() {
            self.follow_activity(tx, true, written, line.item, line.warehouse, document)?;
        }
        Ok(written)
    }

    /// Adds a line when `id` is empty, or else changes that one.
    pub fn save_stock_line(
        &mut self,
        actor: &Actor,
        document: i64,
        id: Option<i64>,
        new: &NewStockLine,
    ) -> Result<i64> {
        let tx = self.write()?;
        let header = self.open_stock_document(actor, document)?.header;
        if let Some(id) = id {
            self.require_stock_line(document, id)?;
            self.require_open_consumption(id)?;
        }
        self.usable_item(new.item)?;
        if header.kind == StockKind::Transfer {
            let taken = "SELECT 1 FROM stock_line WHERE doc = ?1 AND item = ?2 AND id IS NOT ?3";
            if tx.prepare(taken)?.exists(params![document, new.item, id])? {
                return Err(Error::Refused("Articolul este deja pe transfer"));
            }
        }
        let long = self.is_long(document)?;
        let mut new = new.clone();
        // As in the reference program the value left without quantity is worked out. A typed one stays.
        if header.kind == StockKind::Adjustment && new.value.is_none_or(|v| v.is_zero()) {
            let left = leftovers(&self.stock_book(None)?, header.date);
            let value = header
                .warehouse
                .and_then(|w| left.get(&(w, new.item)).copied());
            new.value = Some(value.ok_or(Error::Refused(
                "Articolul nu are o valoare rămasă fără cantitate. Scrieți valoarea",
            ))?);
        }
        let mut line = self.complete_stock_line(&self.catalog()?, &header, &new)?;
        // A later change of the header must not move a consumption that counts.
        if long {
            line.warehouse = line.warehouse.or(header.warehouse);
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
        let id = self.write_stock_line(&tx, document, id, &line)?;
        if long {
            let date = new.date.unwrap_or(header.date);
            self.set_consumption_day(&tx, actor, id, date)?;
        }
        if header.kind == StockKind::Count {
            self.save_count_sale_price(&tx, id, new.sale_price)?;
        }
        let detail = format!("{} {}", header.kind.label(), header.number);
        log(&tx, actor, "salvare linie de stoc", &detail)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn delete_stock_line(&mut self, actor: &Actor, document: i64, id: i64) -> Result<()> {
        let tx = self.write()?;
        let header = self.open_stock_document(actor, document)?.header;
        self.require_stock_line(document, id)?;
        self.require_open_consumption(id)?;
        tx.execute("DELETE FROM stock_line WHERE id = ?1", [id])?;
        let detail = format!("{} {}", header.kind.label(), header.number);
        log(&tx, actor, "ștergere linie de stoc", &detail)?;
        tx.commit()?;
        Ok(())
    }

    pub fn fill_stock_document(&mut self, actor: &Actor, id: i64) -> Result<usize> {
        let tx = self.write()?;
        let header = self.open_stock_document(actor, id)?.header;
        let added = self.add_computed_lines(&tx, id, &header)?;
        let detail = format!("{} {}", header.kind.label(), header.number);
        log(&tx, actor, "completare automată", &detail)?;
        tx.commit()?;
        Ok(added)
    }

    /// Adds the lines that the program can work out: the book stock of a stocktaking, the
    /// recipe of a product, the leftover values to adjust, the objects used for a year,
    /// or the items whose price can change. Items already on a line stay as they are.
    fn add_computed_lines(
        &self,
        tx: &Transaction<'_>,
        id: i64,
        header: &StockHeader,
    ) -> Result<usize> {
        let catalog = self.catalog()?;
        let present: Vec<i64> = self
            .stored_stock_lines(id)?
            .iter()
            .map(|l| l.item)
            .collect();
        // A recipe does not ask what is in stock.
        let book = match header.kind {
            StockKind::Production => Book::default(),
            _ => self.stock_book(None)?,
        };
        let place = header.warehouse.unwrap_or(IN_USE);
        // Quantity and value of each item of the warehouse on the date of the document.
        let mut held = BTreeMap::<i64, (i64, Money)>::new();
        let mut costs = BTreeMap::<i64, (i64, Money)>::new();
        let everywhere = header.kind == StockKind::Price && header.warehouse.is_none();
        for movement in &book.movements {
            let here = movement.warehouse == place
                || everywhere && catalog.at_sale_price(movement.warehouse);
            if here && movement.date <= header.date {
                let entry = held.entry(movement.item).or_default();
                entry.0 += movement.quantity.units();
                entry.1 += movement.value.total();
                let entry = costs.entry(movement.item).or_default();
                entry.0 += movement.quantity.units();
                entry.1 += movement.value.cost;
            }
        }
        let line = |item, quantity, value| NewStockLine {
            item,
            quantity: Quantity::from_units(quantity),
            value: Some(value),
            ..NewStockLine::default()
        };
        let mut lines = Vec::new();
        match header.kind {
            StockKind::Count => {
                for (&item, &(quantity, _)) in held.iter().filter(|(_, h)| h.0 != 0) {
                    lines.push(line(item, quantity.max(0), Money::ZERO));
                }
            }
            StockKind::Adjustment => {
                for ((warehouse, item), value) in leftovers(&book, header.date) {
                    if warehouse == place {
                        lines.push(line(item, 0, value));
                    }
                }
            }
            StockKind::Price => {
                for (&item, _) in held.iter().filter(|(_, h)| h.0 > 0) {
                    let price = catalog.item(item)?.price_with_vat.unwrap_or_default();
                    if price != Price::ZERO {
                        lines.push(NewStockLine {
                            price,
                            ..line(item, 0, Money::ZERO)
                        });
                    }
                }
            }
            StockKind::Scrap => {
                let limit = header.date.checked_sub_months(Months::new(12));
                for (&(warehouse, item), pile) in &book.piles {
                    let old: i64 = pile
                        .lots
                        .iter()
                        .filter(|l| limit.is_some_and(|limit| l.date < limit))
                        .map(|l| l.quantity)
                        .sum();
                    if warehouse == IN_USE && old > 0 {
                        lines.push(line(item, old, Money::ZERO));
                    }
                }
            }
            StockKind::Production => {
                let product = header.item.ok_or(Error::MissingField("Articol"))?;
                for (component, quantity, warehouse) in
                    self.recipe_needs(product, header.quantity)?
                {
                    lines.push(NewStockLine {
                        warehouse,
                        ..line(component, quantity.units(), Money::ZERO)
                    });
                }
            }
            _ => return Err(Error::Refused("Documentul nu se completează automat")),
        }
        let long = self.is_long(id)?;
        let tracked = self.lot_items()?;
        let mut added = 0;
        for new in lines.iter().filter(|l| !present.contains(&l.item)) {
            // A counted article that is followed by lot has one line for each lot.
            if header.kind == StockKind::Count && tracked.contains(&new.item) {
                for lot in self.available_until(new.item, place, Some(header.date))? {
                    let mut part = self.complete_stock_line(&catalog, header, new)?;
                    part.quantity = lot.quantity;
                    let line = self.write_stock_line(tx, id, None, &part)?;
                    let code = self.lot_of(tx, new.item, &lot.lot, lot.expiry)?;
                    self.set_stock_lot(tx, line, Some(code))?;
                    self.save_count_reference(tx, line, lot.price)?;
                    added += 1;
                }
                continue;
            }
            if header.kind == StockKind::Production {
                self.usable_item(new.item)?;
            }
            let mut new = self.complete_stock_line(&catalog, header, new)?;
            if long {
                new.warehouse = new.warehouse.or(header.warehouse);
            }
            let line = self.write_stock_line(tx, id, None, &new)?;
            if long {
                // Today's consumption, or of the document's day when that is earlier.
                let today = chrono::Local::now().date_naive().min(header.date);
                tx.execute(
                    "INSERT INTO production_line VALUES (?1, ?2, 0)",
                    params![line, today],
                )?;
            }
            if header.kind == StockKind::Count
                && let Some(&(quantity, cost)) = costs.get(&new.item)
                && quantity > 0
            {
                let price = unit_price(cost, Quantity::from_units(quantity));
                self.save_count_reference(tx, line, price)?;
            }
            added += 1;
        }
        Ok(added)
    }

    pub fn validate_stock_document(&mut self, actor: &Actor, id: i64) -> Result<ValidationReport> {
        let tx = self.write()?;
        let document = self.open_stock_document(actor, id)?;
        let header = &document.header;
        let kind = header.kind;
        let number = &header.number;
        self.require_unbooked_stock(header.date)?;
        let catalog = self.catalog()?;
        let lines = self.stored_stock_lines(id)?;
        if lines.is_empty() && kind != StockKind::Production {
            return Err(Error::NoLines(number.clone()));
        }
        if self.is_long(id)? {
            self.check_date(actor, header.date)?;
            self.require_finished_consumption(&document)?;
        }
        let mut advice = self.check_document_rules(&document, &lines)?;
        let change_of_vat = self
            .count_type(id)?
            .is_some_and(|t| t != CountType::Intermittent);
        for line in &lines {
            let place = line.warehouse.or(header.warehouse);
            match kind {
                StockKind::Opening | StockKind::Transfer => {
                    let (warehouse, item, price) = if kind == StockKind::Transfer {
                        let target = header.target.ok_or(Error::MissingField("Gestiunea"))?;
                        if Some(target) == header.warehouse && line.target.is_none() {
                            return Err(Error::Refused(
                                "Transferul în aceeași gestiune schimbă articolul",
                            ));
                        }
                        (target, line.target.unwrap_or(line.item), line.price)
                    } else {
                        let place = place.ok_or(Error::MissingField("Gestiunea"))?;
                        (place, line.item, Price::ZERO)
                    };
                    let retail = catalog.retail(warehouse, item, line.quantity, Some(price))?;
                    if let Some((value, _)) = retail {
                        value.limited()?;
                    }
                    if retail.is_none() && catalog.at_sale_price(warehouse) {
                        return Err(Error::Report(vec![format!(
                            "{}: completați prețul de vânzare",
                            catalog.item(item)?.name
                        )]));
                    }
                    tx.execute(
                        "UPDATE stock_line SET retail = ?2, retail_vat = ?3 WHERE id = ?1",
                        params![line.id, retail.map(|r| r.0), retail.map(|r| r.1)],
                    )?;
                }
                StockKind::Price => {
                    let article = catalog.item(line.item)?;
                    // The minute of the latest date gives the price of Articole, whatever
                    // the order of validation, as in the reference program.
                    let later: Option<Option<Price>> = tx
                        .query_row(
                            "SELECT l.previous_price FROM stock_line l
                             JOIN stock_doc d ON d.id = l.doc
                             WHERE d.kind = 'price' AND d.validated AND l.item = ?1
                                 AND d.date > ?2
                             ORDER BY d.date, d.id LIMIT 1",
                            params![line.item, header.date],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let previous = later
                        .flatten()
                        .unwrap_or_else(|| article.price_with_vat.unwrap_or_default());
                    let rate = match place {
                        Some(warehouse) => catalog.retail_rate(warehouse, line.item)?,
                        None => match article.vat {
                            Some(rate) => rate,
                            None => self.default_vat()?,
                        },
                    };
                    tx.execute(
                        "UPDATE stock_line SET previous_price = ?2, sale_rate = ?3 WHERE id = ?1",
                        params![line.id, previous, rate],
                    )?;
                    if later.is_none() {
                        self.set_sale_price(&tx, article.id, line.price)?;
                    }
                }
                // The rate that leaves or enters the cost is that of the day.
                StockKind::Count if change_of_vat => {
                    let article = catalog.item(line.item)?;
                    let rate = match article.vat {
                        Some(rate) => rate,
                        None => self.default_vat()?,
                    };
                    tx.execute(
                        "UPDATE stock_line SET sale_price = ?2, sale_rate = ?3 WHERE id = ?1",
                        params![line.id, article.price_with_vat, rate],
                    )?;
                }
                StockKind::Special | StockKind::Disassembly | StockKind::Count => {
                    let warehouse = place.ok_or(Error::MissingField("Gestiunea"))?;
                    if let Some((price, rate)) = catalog.sale_terms(warehouse, line.item)? {
                        tx.execute(
                            "UPDATE stock_line SET sale_price = ?2, sale_rate = ?3 WHERE id = ?1",
                            params![line.id, price, rate],
                        )?;
                    }
                }
                _ => {}
            }
        }
        if kind == StockKind::Production && header.price == Price::ZERO {
            let product = header.item.ok_or(Error::MissingField("Articol"))?;
            let consumed = self.production_total(id)?;
            let price = unit_price(consumed, header.quantity);
            if price == Price::ZERO {
                return Err(Error::MissingField("Preț prestabilit"));
            }
            actor.confirm(format!(
                "Prețul prestabilit al articolului {} este {price}, conform consumurilor. Îl \
                 folosiți?",
                catalog.item(product)?.name
            ))?;
            tx.execute(
                "UPDATE stock_doc SET price = ?2 WHERE id = ?1",
                params![id, price],
            )?;
        }
        if let (StockKind::Production, Some(product), Some(warehouse)) =
            (kind, header.item, header.warehouse)
            && let Some((price, rate)) = catalog.sale_terms(warehouse, product)?
        {
            tx.execute(
                "UPDATE stock_doc SET sale_price = ?2, sale_rate = ?3 WHERE id = ?1",
                params![id, price, rate],
            )?;
        }
        tx.execute("UPDATE stock_doc SET validated = 1 WHERE id = ?1", [id])?;
        let book = self.stock_book(None)?;
        // Only what was given in use can be scrapped.
        self.require_objects_in_use(&book)?;
        if kind == StockKind::Scrap {
            self.require_held_by(&document, &lines)?;
        }
        let own = |source, document| source == Source::Stock(kind) && document == id;
        self.require_choices(&book, own)?;
        let mut warnings = self.shortage_warnings(&book, own)?;
        if !warnings.is_empty() {
            if self.options()?.forbid_negative_stock {
                return Err(Error::Report(warnings));
            }
            actor.confirm(format!(
                "{}\nStocul devine negativ. Sunteți sigur că doriți să continuați?",
                warnings.join("\n")
            ))?;
        }
        warnings.append(&mut advice);
        let detail = format!("{} {number}", kind.label());
        log(&tx, actor, "validare document de stoc", &detail)?;
        tx.commit()?;
        Ok(ValidationReport { warnings })
    }

    /// The product of a long cycle is taken over after all its consumption.
    fn require_finished_consumption(&self, document: &StockDocument) -> Result<()> {
        let id = document.id;
        if document.header.quantity == Quantity::ZERO {
            return Err(Error::MissingField("Cantitatea obținută"));
        }
        let info = self.production_info(id)?;
        let dated = info
            .days
            .values()
            .copied()
            .chain(info.costs.iter().map(|c| (c.date, c.validated)));
        for (date, validated) in dated {
            if !validated {
                return Err(Error::Refused("Validați mai întâi consumurile"));
            }
            if date > document.header.date {
                return Err(Error::Refused(
                    "Există consumuri după data predării produsului",
                ));
            }
        }
        Ok(())
    }

    fn require_objects_in_use(&self, book: &Book) -> Result<()> {
        if book
            .movements
            .iter()
            .any(|m| m.warehouse == IN_USE && m.shortage() > 0)
        {
            return Err(Error::Refused(
                "Se pot casa doar obiectele de inventar date în folosință",
            ));
        }
        Ok(())
    }

    /// Both sale prices of an item, from the one with VAT.
    pub(crate) fn set_sale_price(
        &self,
        tx: &Transaction<'_>,
        item: i64,
        with_vat: Price,
    ) -> Result<()> {
        let catalog = self.catalog()?;
        let vat = match catalog.item(item)?.vat {
            Some(vat) => vat,
            None => self.default_vat()?,
        };
        let without = with_vat.scaled(10_000, 10_000 + vat.units())?;
        check_sale_price(without)?;
        tx.execute(
            "UPDATE item SET price = ?2, price_with_vat = ?3 WHERE id = ?1",
            params![item, without, with_vat],
        )?;
        Ok(())
    }

    pub fn devalidate_stock_document(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let document = self.stock_header(id)?;
        let header = &document.header;
        if !document.validated {
            return Err(Error::NotValidated(header.number.clone()));
        }
        if let Some(sale) = self.sale_of_production(id)? {
            return Err(Error::Rule(format!(
                "Bonul este generat din ieșirea {sale}. Devalidați ieșirea"
            )));
        }
        self.require_note_of_order(id, None)?;
        self.check_date(actor, header.date)?;
        self.require_unbooked_stock(header.date)?;
        for line in self.stored_stock_lines(id)? {
            // A price set later stays. Without this minute the latest of the others counts.
            let current = self.catalog()?.item(line.item)?.price_with_vat;
            if let Some(previous) = line.previous_price
                && current == Some(line.price)
            {
                let other: Option<Price> = tx
                    .query_row(
                        "SELECT l.price FROM stock_line l JOIN stock_doc d ON d.id = l.doc
                         WHERE d.kind = 'price' AND d.validated AND l.item = ?1 AND d.id <> ?2
                         ORDER BY d.date DESC, d.id DESC LIMIT 1",
                        params![line.item, id],
                        |r| r.get(0),
                    )
                    .optional()?;
                self.set_sale_price(&tx, line.item, other.unwrap_or(previous))?;
            }
        }
        tx.execute(
            "UPDATE stock_line SET retail = NULL, retail_vat = NULL, previous_price = NULL,
                 sale_price = NULL, sale_rate = NULL
             WHERE doc = ?1",
            [id],
        )?;
        tx.execute(
            "UPDATE stock_doc SET validated = 0, sale_price = NULL, sale_rate = NULL WHERE id = ?1",
            [id],
        )?;
        self.require_objects_in_use(&self.stock_book(None)?)?;
        let detail = format!("{} {}", header.kind.label(), header.number);
        log(&tx, actor, "devalidare document de stoc", &detail)?;
        tx.commit()?;
        Ok(())
    }

    pub fn recipe(&self, item: i64) -> Result<Vec<RecipeLine>> {
        let mut statement = self
            .conn
            .prepare("SELECT component, quantity FROM recipe WHERE item = ?1 ORDER BY component")?;
        let rows = statement.query_map([item], |r| {
            Ok(RecipeLine {
                component: r.get(0)?,
                quantity: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Replaces the components of the recipe of an item. Any item can have one; only
    /// what is produced uses it.
    pub fn save_recipe(&mut self, actor: &Actor, item: i64, lines: &[RecipeLine]) -> Result<()> {
        let tx = self.write()?;
        let name = self.catalog()?.item(item)?.name.clone();
        self.put_recipe(&tx, item, lines)?;
        log(&tx, actor, "salvare rețetă", &name)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn put_recipe(
        &self,
        tx: &Transaction<'_>,
        item: i64,
        lines: &[RecipeLine],
    ) -> Result<()> {
        let catalog = self.catalog()?;
        tx.execute("DELETE FROM recipe WHERE item = ?1", [item])?;
        for line in lines {
            let part = catalog.item_type(line.component)?;
            if line.component == item || part.unstocked || !part.consumable {
                return Err(Error::Refused(
                    "Rețeta conține doar alte articole consumabile",
                ));
            }
            if line.quantity.units() <= 0 || !in_range(line.quantity) {
                return Err(Error::OutOfRange("Cantitate"));
            }
            tx.execute(
                "INSERT INTO recipe VALUES (?1, ?2, ?3)
                 ON CONFLICT (item, component) DO UPDATE SET quantity = quantity + ?3",
                params![item, line.component, line.quantity],
            )?;
        }
        Ok(())
    }
}
