//! Production beyond the simple note: costs that take nothing from stock, a cycle longer
//! than a month or of unknown output with its work in progress, the note that a sale of a
//! service with a recipe makes, and alternative components.

use std::collections::{BTreeMap, HashSet};

use chrono::{Datelike, NaiveDate};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::catalog::WarehouseKind;
use crate::decimal::{Quantity, divide};
use crate::document::{Direction, Document, Line, ValidationReport};
use crate::ledger::{Actor, Ledger, NewEntry, log};
use crate::money::Money;
use crate::numbering::NumberKind;
use crate::period::Month;
use crate::serial::{Serial, cleaned, serial_from_row};
use crate::stock::{Catalog, Source, StockKind, unit_price};
use crate::stock_doc::RecipeLine;
use crate::{Error, Result};

#[derive(Debug, Clone, Serialize)]
pub struct ProductionCost {
    pub id: i64,
    pub date: NaiveDate,
    pub name: String,
    pub value: Money,
    pub validated: bool,
}

/// What a production has besides its consumption lines.
#[derive(Debug, Clone, Serialize)]
pub struct ProductionInfo {
    /// Consumption is validated apart from the product.
    pub long: bool,
    /// The day of each consumption line of a long production, and whether it is validated.
    pub days: BTreeMap<i64, (NaiveDate, bool)>,
    pub costs: Vec<ProductionCost>,
    /// The number of the sale that made this note.
    pub sale: Option<String>,
    /// The number of the production order that it hands over from.
    pub order: Option<String>,
}

/// What one piece of a product consumes instead of a component.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alternative {
    pub component: i64,
    pub alternative: i64,
    pub quantity: Quantity,
    #[serde(default)]
    pub warehouse: Option<i64>,
}

/// One component of a recipe, for the reporting quantity of the product.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardComponent {
    pub component: i64,
    pub quantity: Quantity,
    /// The warehouse it is taken from; that of the production when empty.
    #[serde(default)]
    pub warehouse: Option<i64>,
}

/// A recipe as the window of an item edits and prints it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecipeCard {
    #[serde(default)]
    pub item: i64,
    /// The quantity of product that the components are written for.
    pub quantity: Quantity,
    #[serde(default)]
    pub lines: Vec<CardComponent>,
    #[serde(default)]
    pub alternatives: Vec<Alternative>,
}

/// One piece: the reporting quantity of a recipe that says nothing else.
const ONE: Quantity = Quantity::from_units(1_000);

/// A consumption line that asks for more than is in stock.
#[derive(Debug, Clone, Serialize)]
pub struct ShortLine {
    pub line: i64,
    pub code: String,
    pub name: String,
}

/// A part of a component line that an alternative can cover.
#[derive(Debug, Clone, Serialize)]
pub struct Substitution {
    pub line: i64,
    pub component: i64,
    pub component_name: String,
    /// What stays of the component.
    pub kept: Quantity,
    pub alternative: i64,
    pub alternative_name: String,
    pub quantity: Quantity,
}

/// The pieces that a warehouse holds of each item, as they stand in the books.
type Held = BTreeMap<(i64, i64), i64>;

impl Ledger {
    pub(crate) fn long_productions(&self) -> Result<HashSet<i64>> {
        let mut statement = self.conn.prepare("SELECT doc FROM production_long")?;
        let rows = statement.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn is_long(&self, document: i64) -> Result<bool> {
        let sql = "SELECT 1 FROM production_long WHERE doc = ?1";
        Ok(self.conn.prepare(sql)?.exists([document])?)
    }

    /// The day of every consumption line of the long productions, and whether it counts.
    pub(crate) fn consumption_days(&self) -> Result<BTreeMap<i64, (NaiveDate, bool)>> {
        let mut statement = self
            .conn
            .prepare("SELECT line, date, validated FROM production_line")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn production_costs(&self, document: i64) -> Result<Vec<ProductionCost>> {
        let mut statement = self.conn.prepare(
            "SELECT id, date, name, value, validated FROM production_cost WHERE doc = ?1
             ORDER BY date, id",
        )?;
        let rows = statement.query_map([document], |r| {
            Ok(ProductionCost {
                id: r.get(0)?,
                date: r.get(1)?,
                name: r.get(2)?,
                value: r.get(3)?,
                validated: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The number of the sale that made a production note.
    pub(crate) fn sale_of_production(&self, document: i64) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT d.number FROM sale_production p JOIN document d ON d.id = p.document
                 WHERE p.doc = ?1",
                [document],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn production_info(&self, document: i64) -> Result<ProductionInfo> {
        let lines = self.stored_stock_lines(document)?;
        let mut days = self.consumption_days()?;
        days.retain(|line, _| lines.iter().any(|l| l.id == *line));
        Ok(ProductionInfo {
            long: self.is_long(document)?,
            days,
            costs: self.production_costs(document)?,
            sale: self.sale_of_production(document)?,
            order: self.order_number_of_note(document)?,
        })
    }

    /// The consumed value and the other costs of a production, for its price.
    pub(crate) fn production_total(&self, document: i64) -> Result<Money> {
        let consumed: Money = self
            .stock_document(document)?
            .1
            .iter()
            .map(|l| l.value)
            .sum();
        let other: Money = self
            .production_costs(document)?
            .iter()
            .map(|c| c.value)
            .sum();
        Ok(consumed + other)
    }

    pub fn product_serials(&self, document: i64) -> Result<Vec<Serial>> {
        let mut statement = self
            .conn
            .prepare("SELECT * FROM stock_doc_serial WHERE doc = ?1 ORDER BY serial")?;
        let rows = statement.query_map([document], serial_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The serial numbers of the pieces that a production makes, at most one for each.
    pub fn save_product_serials(
        &mut self,
        actor: &Actor,
        document: i64,
        serials: &[Serial],
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.stock_document(document)?.0;
        if header.header.kind != StockKind::Production {
            return Err(Error::UnknownRecord("Documentul"));
        }
        if header.validated {
            return Err(Error::Validated(header.header.number));
        }
        if !self.is_long(document)? {
            self.check_date(actor, header.header.date)?;
        }
        let list = cleaned(serials)?;
        if list.len() as i64 * 1_000 > header.header.quantity.units() {
            return Err(Error::Refused("Sunt mai multe serii decât bucăți produse"));
        }
        tx.execute("DELETE FROM stock_doc_serial WHERE doc = ?1", [document])?;
        let item = header.header.item.ok_or(Error::MissingField("Articol"))?;
        let known = self.available_serials(item)?;
        for serial in &list {
            if known.iter().any(|k| k.serial == serial.serial) {
                return Err(Error::Report(vec![format!(
                    "Seria {} este deja în stoc",
                    serial.serial
                )]));
            }
            tx.execute(
                "INSERT INTO stock_doc_serial VALUES (?1, ?2, ?3)",
                params![document, serial.serial, serial.explanation],
            )?;
        }
        log(&tx, actor, "serii produs", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// Adds a cost of a production when `id` is empty, or else changes that one.
    pub fn save_production_cost(
        &mut self,
        actor: &Actor,
        document: i64,
        id: Option<i64>,
        date: NaiveDate,
        name: &str,
        value: Money,
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.stock_document(document)?.0;
        if header.header.kind != StockKind::Production {
            return Err(Error::UnknownRecord("Documentul"));
        }
        let long = self.is_long(document)?;
        if header.validated {
            return Err(Error::Validated(header.header.number));
        }
        // Without a long cycle the costs are of the day of the note.
        let date = if long { date } else { header.header.date };
        self.check_date(actor, date)?;
        let name = name.trim();
        if name.is_empty() || name.len() > 200 {
            return Err(Error::MissingField("Denumire cheltuială"));
        }
        if value.bani() <= 0 || value.bani() > 100_000_000_000_000 {
            return Err(Error::OutOfRange("Valoare"));
        }
        match id {
            Some(id) => {
                let changed = tx.execute(
                    "UPDATE production_cost SET date = ?3, name = ?4, value = ?5
                     WHERE id = ?1 AND doc = ?2 AND NOT validated",
                    params![id, document, date, name, value],
                )?;
                if changed == 0 {
                    return Err(Error::UnknownRecord("Cheltuiala nevalidată"));
                }
            }
            None => {
                tx.execute(
                    "INSERT INTO production_cost (doc, date, name, value, validated)
                     VALUES (?1, ?2, ?3, ?4, 0)",
                    params![document, date, name, value],
                )?;
            }
        }
        log(&tx, actor, "cheltuială de producție", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_production_cost(&mut self, actor: &Actor, document: i64, id: i64) -> Result<()> {
        let tx = self.write()?;
        let header = self.stock_document(document)?.0;
        if header.validated {
            return Err(Error::Validated(header.header.number));
        }
        let deleted = tx.execute(
            "DELETE FROM production_cost WHERE id = ?1 AND doc = ?2 AND NOT validated",
            [id, document],
        )?;
        if deleted == 0 {
            return Err(Error::UnknownRecord("Cheltuiala nevalidată"));
        }
        log(&tx, actor, "ștergere cheltuială", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// The day on which a consumption line of a long production counts.
    pub(crate) fn set_consumption_day(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        line: i64,
        date: NaiveDate,
    ) -> Result<()> {
        self.check_date(actor, date)?;
        tx.execute(
            "INSERT INTO production_line VALUES (?1, ?2, 0)
             ON CONFLICT (line) DO UPDATE SET date = ?2",
            params![line, date],
        )?;
        Ok(())
    }

    /// Refuses to change a consumption line that is validated.
    pub(crate) fn require_open_consumption(&self, line: i64) -> Result<()> {
        let sql = "SELECT 1 FROM production_line WHERE line = ?1 AND validated";
        if self.conn.prepare(sql)?.exists([line])? {
            return Err(Error::Refused(
                "Consumul este validat. Devalidați mai întâi consumurile",
            ));
        }
        Ok(())
    }

    pub(crate) fn has_validated_consumption(&self, document: i64) -> Result<bool> {
        let sql = "SELECT 1 FROM production_line p JOIN stock_line l ON l.id = p.line
                   WHERE l.doc = ?1 AND p.validated
                   UNION ALL SELECT 1 FROM production_cost WHERE doc = ?1 AND validated";
        Ok(self.conn.prepare(sql)?.exists([document])?)
    }

    /// Validates the consumption of a long production that is not validated yet.
    pub fn validate_consumption(
        &mut self,
        actor: &Actor,
        document: i64,
    ) -> Result<ValidationReport> {
        let tx = self.write()?;
        let header = self.stock_document(document)?.0;
        let number = header.header.number.clone();
        if !self.is_long(document)? {
            return Err(Error::Refused(
                "Consumurile se validează separat doar la producția cu ciclu lung",
            ));
        }
        if header.validated {
            return Err(Error::Validated(number));
        }
        let days = self.consumption_days()?;
        let pending: Vec<(i64, NaiveDate)> = self
            .stored_stock_lines(document)?
            .iter()
            .filter_map(|l| {
                let (date, done) = days.get(&l.id)?;
                (!done).then_some((l.id, *date))
            })
            .collect();
        let costs: Vec<NaiveDate> = self
            .production_costs(document)?
            .iter()
            .filter(|c| !c.validated)
            .map(|c| c.date)
            .collect();
        if pending.is_empty() && costs.is_empty() {
            return Err(Error::Refused("Nu există consumuri de validat"));
        }
        for date in pending.iter().map(|p| p.1).chain(costs) {
            self.check_date(actor, date)?;
            self.require_unbooked_stock(date)?;
        }
        for (line, _) in &pending {
            tx.execute(
                "UPDATE production_line SET validated = 1 WHERE line = ?1",
                [line],
            )?;
        }
        tx.execute(
            "UPDATE production_cost SET validated = 1 WHERE doc = ?1",
            [document],
        )?;
        let book = self.stock_book(None)?;
        let picked = |source: Source, id: i64| {
            source == Source::Stock(StockKind::Production) && id == document
        };
        self.require_choices(&book, picked)?;
        let warnings = self.shortage_warnings(&book, picked)?;
        if !warnings.is_empty() && self.options()?.forbid_negative_stock {
            return Err(Error::Report(warnings));
        }
        log(&tx, actor, "validare consumuri", &number)?;
        tx.commit()?;
        Ok(ValidationReport { warnings })
    }

    /// Takes back the validation of the consumption of the months not yet booked.
    pub fn devalidate_consumption(&mut self, actor: &Actor, document: i64) -> Result<()> {
        let tx = self.write()?;
        let header = self.stock_document(document)?.0;
        if header.validated {
            return Err(Error::Validated(header.header.number));
        }
        let days = self.consumption_days()?;
        let lines = self.stored_stock_lines(document)?;
        let mut open = 0;
        let mut booked = None;
        for line in &lines {
            let Some(&(date, true)) = days.get(&line.id) else {
                continue;
            };
            match self
                .check_date(actor, date)
                .and_then(|()| self.require_unbooked_stock(date))
            {
                Ok(()) => {
                    tx.execute(
                        "UPDATE production_line SET validated = 0 WHERE line = ?1",
                        [line.id],
                    )?;
                    open += 1;
                }
                Err(error) => booked = Some(error),
            }
        }
        for cost in self.production_costs(document)? {
            if cost.validated && self.require_unbooked_stock(cost.date).is_ok() {
                self.check_date(actor, cost.date)?;
                tx.execute(
                    "UPDATE production_cost SET validated = 0 WHERE id = ?1",
                    [cost.id],
                )?;
                open += 1;
            }
        }
        if open == 0 {
            return Err(booked.unwrap_or(Error::Refused("Nu există consumuri validate")));
        }
        log(&tx, actor, "devalidare consumuri", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// The entries of the unfinished production of a month: what its validated consumption
    /// cost by the end of the month goes into work in progress on the last day, and out
    /// again on the first day of the next one.
    pub(crate) fn work_in_progress(&self, month: Month) -> Result<Vec<NewEntry>> {
        let long = self.long_productions()?;
        if long.is_empty() {
            return Ok(Vec::new());
        }
        let end = month.last_day();
        let catalog = self.catalog()?;
        let days = self.consumption_days()?;
        let book = self.stock_book_until(None, Some(end))?;
        let mut entries = Vec::new();
        for document in long {
            let header = self.stock_document(document)?.0;
            if header.validated && header.header.date <= end {
                continue;
            }
            let consumed: Money = book
                .movements
                .iter()
                .filter(|m| {
                    m.source == Source::Stock(StockKind::Production)
                        && m.document == document
                        && days.get(&m.line).is_some_and(|d| d.1)
                })
                .map(|m| -m.value.total())
                .sum();
            let other: Money = self
                .production_costs(document)?
                .iter()
                .filter(|c| c.validated && c.date <= end)
                .map(|c| c.value)
                .sum();
            let amount = consumed + other;
            let item = header.header.item.ok_or(Error::MissingField("Articol"))?;
            if amount.is_zero() {
                continue;
            }
            // A service in progress has its own accounts.
            let (progress, income) = if catalog.stocked(item) {
                ("331", "711")
            } else {
                ("332", "712")
            };
            let name = &catalog.item(item)?.name;
            let entry = |date, debit: &str, credit: &str, what: &str| -> Result<NewEntry> {
                Ok(NewEntry {
                    date,
                    document: header.header.number.clone(),
                    debit: debit.parse()?,
                    credit: credit.parse()?,
                    amount,
                    explanation: format!("{what} {name}"),
                    kind: "Diverse".to_owned(),
                })
            };
            entries.push(entry(end, progress, income, "Producție în curs")?);
            let next = month.next().first_day();
            entries.push(entry(next, income, progress, "Reluare producție în curs")?);
        }
        entries.sort_by(|a, b| (a.date, &a.document).cmp(&(b.date, &b.document)));
        Ok(entries)
    }

    /// The production notes that validated sales made.
    pub(crate) fn sale_productions(&self, document: i64) -> Result<Vec<i64>> {
        let mut statement = self
            .conn
            .prepare("SELECT doc FROM sale_production WHERE document = ?1 ORDER BY doc")?;
        let rows = statement.query_map([document], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What every quantity-value warehouse holds of every item on a date.
    fn held_on(&self, date: NaiveDate, preview: Option<i64>) -> Result<Held> {
        let mut held = Held::new();
        for movement in &self.stock_book_until(preview, Some(date))?.movements {
            *held.entry((movement.warehouse, movement.item)).or_default() +=
                movement.quantity.units();
        }
        Ok(held)
    }

    /// A sale of a service with a recipe (not stocked, produced and sellable) makes its
    /// production note and takes the components out of stock.
    pub(crate) fn make_sale_productions(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        document: &Document,
        lines: &[Line],
    ) -> Result<()> {
        if document.header.direction != Direction::Out || lines.iter().all(|l| l.item.is_none()) {
            return Ok(());
        }
        let catalog = self.catalog()?;
        let date = document.header.date;
        let mut substituted = Vec::new();
        for line in lines {
            let Some(item) = line.item else { continue };
            let kind = catalog.item_type(item)?;
            // A line taken from a delivery note was produced by the note.
            if !(kind.unstocked && kind.produced && kind.sellable) || line.note_line.is_some() {
                continue;
            }
            if line.quantity.units() <= 0 {
                self.return_sale_production(tx, actor, document, line, item)?;
                continue;
            }
            let recipe = self.recipe_needs(item, line.quantity)?;
            if recipe.is_empty() {
                continue;
            }
            self.require_unbooked_stock(date)?;
            let quantity_value = |id: &i64| {
                catalog
                    .warehouses
                    .get(id)
                    .is_some_and(|w| w.kind == WarehouseKind::QuantityValue)
            };
            let mut shops: Vec<i64> = catalog
                .warehouses
                .keys()
                .copied()
                .filter(quantity_value)
                .collect();
            shops.sort_by_key(|id| catalog.warehouses[id].code.clone());
            // A single warehouse needs no choice; between several the user decides, as in the reference program.
            let main = match (line.warehouse.filter(quantity_value), &shops[..]) {
                (Some(chosen), _) => chosen,
                (None, &[only]) => only,
                (None, &[]) => {
                    return Err(Error::Refused(
                        "Producția are nevoie de o gestiune cantitativ-valorică",
                    ));
                }
                (None, _) => {
                    return Err(Error::Invalid(format!(
                        "Alegeți gestiunea pentru articolul {}",
                        line.name
                    )));
                }
            };
            let number = match self.range_number(actor, NumberKind::Production, date.year())? {
                Some(number) => number,
                None => self.next_stock_number(StockKind::Production)?,
            };
            tx.execute(
                "INSERT INTO stock_doc (kind, number, date, warehouse, item, quantity, price,
                     notes)
                 VALUES ('production', ?1, ?2, ?3, ?4, ?5, 0, ?6)",
                params![
                    number,
                    date,
                    main,
                    item,
                    line.quantity,
                    format!("Din ieșirea {}", document.header.number)
                ],
            )?;
            let production = tx.last_insert_rowid();
            let mut held = self.held_on(date, None)?;
            let alternatives = self.recipe_alternatives(item)?;
            let written = self.recipe(item)?;
            for &(part_item, part_quantity, place) in &recipe {
                let needed = part_quantity.units();
                if needed <= 0 {
                    continue;
                }
                let total = |held: &Held, item: i64| -> i64 {
                    shops
                        .iter()
                        .map(|w| held.get(&(*w, item)).copied().unwrap_or(0).max(0))
                        .sum()
                };
                let per = written
                    .iter()
                    .find(|r| r.component == part_item)
                    .map_or(ONE, |r| r.quantity);
                let mut wanted = vec![(part_item, needed)];
                let have = total(&held, part_item);
                if have < needed {
                    let short = needed - have;
                    let fits = alternatives
                        .iter()
                        .filter(|a| {
                            a.component == part_item && self.usable_item(a.alternative).is_ok()
                        })
                        .find_map(|a| {
                            let other = scaled(short, a.quantity, per)?;
                            (total(&held, a.alternative) >= other).then_some((a, other))
                        });
                    if let Some((alternative, other)) = fits {
                        wanted = vec![(alternative.alternative, other)];
                        if have > 0 {
                            wanted.insert(0, (part_item, have));
                        }
                        substituted.push(format!(
                            "{} → {}",
                            catalog.item(part_item)?.name,
                            catalog.item(alternative.alternative)?.name
                        ));
                    }
                }
                for (component, quantity) in wanted {
                    self.usable_item(component)?;
                    // The warehouse of the recipe first, then that of the sale.
                    let first = place.unwrap_or(main);
                    self.take_component(
                        tx, &catalog, production, date, component, quantity, first, &shops,
                        &mut held,
                    )?;
                }
            }
            tx.execute(
                "UPDATE stock_doc SET validated = 1 WHERE id = ?1",
                [production],
            )?;
            let consumed = self.production_total(production)?;
            tx.execute(
                "UPDATE stock_doc SET price = ?2 WHERE id = ?1",
                params![production, unit_price(consumed, line.quantity)],
            )?;
            tx.execute(
                "INSERT INTO sale_production VALUES (?1, ?2)",
                [production, document.id],
            )?;
        }
        if !substituted.is_empty() {
            actor.confirm(format!(
                "{}: unele componente nu sunt în stoc și se folosesc alternativele: {}. \
                 Continuați?",
                document.header.number,
                substituted.join(", ")
            ))?;
        }
        Ok(())
    }

    /// A sale that is taken back gets its components back, by a note with negative
    /// quantities. Only what the sales named by the storno still hold can come back.
    fn return_sale_production(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        document: &Document,
        line: &Line,
        item: i64,
    ) -> Result<()> {
        let waiting: Option<String> = tx
            .query_row(
                "SELECT d.number FROM storno_link s JOIN document d ON d.id = s.original
                 WHERE s.document = ?1 AND d.account IS NULL",
                [document.id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(number) = waiting {
            return Err(Error::Rule(format!(
                "Validați mai întâi ieșirea stornată {number}"
            )));
        }
        let date = document.header.date;
        let mut left = -line.quantity.units();
        // The notes of those sales, or of the delivery notes that they invoiced, with what
        // each made and what already came back.
        let sql = "SELECT d.id, d.warehouse, d.quantity,
                 -coalesce((SELECT sum(b.quantity) FROM sale_return r
                     JOIN stock_doc b ON b.id = r.doc WHERE r.note = d.id), 0)
             FROM stock_doc d JOIN sale_production p ON p.doc = d.id
             WHERE d.item = ?2 AND p.document IN (
                 SELECT original FROM storno_link WHERE document = ?1
                 UNION SELECT n.document FROM storno_link s
                     JOIN document_line l ON l.document = s.original
                     JOIN note_link k ON k.line = l.id
                     JOIN document_line n ON n.id = k.note_line
                     WHERE s.document = ?1)
             ORDER BY d.date, d.id";
        let notes: Vec<(i64, i64, i64, i64)> = tx
            .prepare(sql)?
            .query_map([document.id, item], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        for (note, warehouse, made, returned) in notes {
            let part = left.min(made - returned);
            if part <= 0 {
                continue;
            }
            left -= part;
            self.require_unbooked_stock(date)?;
            let number = match self.range_number(actor, NumberKind::Production, date.year())? {
                Some(number) => number,
                None => self.next_stock_number(StockKind::Production)?,
            };
            tx.execute(
                "INSERT INTO stock_doc (kind, number, date, warehouse, item, quantity, price,
                     notes, validated)
                 VALUES ('production', ?1, ?2, ?3, ?4, ?5, 0, ?6, 1)",
                params![
                    number,
                    date,
                    warehouse,
                    item,
                    Quantity::from_units(-part),
                    format!("Din stornarea {}", document.header.number)
                ],
            )?;
            let back = tx.last_insert_rowid();
            for consumed in self.stored_stock_lines(note)? {
                // The parts of all the returns add up to what was consumed.
                let whole = consumed.quantity;
                let quantity = whole.scaled(returned + part, made)?.units()
                    - whole.scaled(returned, made)?.units();
                if quantity == 0 {
                    continue;
                }
                tx.execute(
                    "INSERT INTO stock_line (doc, warehouse, item, quantity, price, value, notes)
                     VALUES (?1, ?2, ?3, ?4, 0, 0, '')",
                    params![
                        back,
                        consumed.warehouse,
                        consumed.item,
                        Quantity::from_units(-quantity)
                    ],
                )?;
                tx.execute(
                    "INSERT INTO stock_line_lot
                     SELECT ?1, lot FROM stock_line_lot WHERE line = ?2",
                    [tx.last_insert_rowid(), consumed.id],
                )?;
            }
            let price = unit_price(self.production_total(back)?, Quantity::from_units(-part));
            tx.execute(
                "UPDATE stock_doc SET price = ?2 WHERE id = ?1",
                params![back, price],
            )?;
            tx.execute(
                "INSERT INTO sale_production VALUES (?1, ?2)",
                [back, document.id],
            )?;
            tx.execute("INSERT INTO sale_return VALUES (?1, ?2)", [back, note])?;
        }
        Ok(())
    }

    /// Adds the lines of one component to a generated note: from the warehouse of the sale
    /// first, then from the others; by lot when the item is followed by lot.
    #[allow(clippy::too_many_arguments)]
    fn take_component(
        &self,
        tx: &Transaction<'_>,
        catalog: &Catalog,
        production: i64,
        date: NaiveDate,
        item: i64,
        quantity: i64,
        main: i64,
        shops: &[i64],
        held: &mut Held,
    ) -> Result<()> {
        let followed = self.lot_items()?.contains(&item);
        let mut order: Vec<i64> = shops.to_vec();
        order.sort_by_key(|w| *w != main);
        let insert = |warehouse: i64, quantity: i64, lot: &str| -> Result<()> {
            tx.execute(
                "INSERT INTO stock_line (doc, warehouse, item, quantity, price, value, notes)
                 VALUES (?1, ?2, ?3, ?4, 0, 0, '')",
                params![production, warehouse, item, Quantity::from_units(quantity)],
            )?;
            if !lot.is_empty() {
                let line = tx.last_insert_rowid();
                tx.execute(
                    "INSERT INTO stock_line_lot
                     SELECT ?1, id FROM lot WHERE item = ?2 AND code = ?3",
                    params![line, item, lot],
                )?;
            }
            Ok(())
        };
        let mut left = quantity;
        for &warehouse in &order {
            let here = held.get(&(warehouse, item)).copied().unwrap_or(0);
            let mut part = left.min(here.max(0));
            if part == 0 {
                continue;
            }
            *held.entry((warehouse, item)).or_default() -= part;
            left -= part;
            if !followed {
                insert(warehouse, part, "")?;
                continue;
            }
            // The lot that expires first goes first.
            // What was there on that day and no later document took since.
            let still = self.available(item, warehouse)?;
            for lot in self.available_until(item, warehouse, Some(date))? {
                let free = still.iter().find(|l| l.lot == lot.lot);
                let free = free.map_or(0, |l| l.quantity.units());
                let taken = part.min(lot.quantity.units()).min(free);
                if taken > 0 {
                    insert(warehouse, taken, &lot.lot)?;
                    part -= taken;
                }
            }
            left += part;
        }
        // What no warehouse holds is taken from the main one, as a sale would.
        if left > 0 {
            *held.entry((main, item)).or_default() -= left;
            insert(main, left, "")?;
        }
        catalog.item(item)?;
        Ok(())
    }

    /// Removes the notes that the validation of a sale made.
    pub(crate) fn remove_sale_productions(
        &self,
        tx: &Transaction<'_>,
        document: i64,
    ) -> Result<()> {
        for production in self.sale_productions(document)? {
            let returned: Option<String> = tx
                .query_row(
                    "SELECT d.number FROM sale_return r
                     JOIN sale_production p ON p.doc = r.doc
                     JOIN document d ON d.id = p.document WHERE r.note = ?1",
                    [production],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(number) = returned {
                return Err(Error::Rule(format!(
                    "Consumurile au fost restituite prin stornarea {number}. Devalidați mai \
                     întâi stornarea"
                )));
            }
            let date = self.stock_document(production)?.0.header.date;
            self.require_unbooked_stock(date)?;
            tx.execute("DELETE FROM stock_doc WHERE id = ?1", [production])?;
        }
        Ok(())
    }

    pub fn recipe_alternatives(&self, item: i64) -> Result<Vec<Alternative>> {
        let mut statement = self.conn.prepare(
            "SELECT component, alternative, quantity, warehouse FROM recipe_alternative
             WHERE item = ?1 ORDER BY component, alternative",
        )?;
        let rows = statement.query_map([item], |r| {
            Ok(Alternative {
                component: r.get(0)?,
                alternative: r.get(1)?,
                quantity: r.get(2)?,
                warehouse: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn put_alternatives(
        &self,
        tx: &Transaction<'_>,
        item: i64,
        alternatives: &[Alternative],
    ) -> Result<()> {
        let catalog = self.catalog()?;
        let recipe = self.recipe(item)?;
        tx.execute("DELETE FROM recipe_alternative WHERE item = ?1", [item])?;
        for line in alternatives {
            if !recipe.iter().any(|r| r.component == line.component) {
                return Err(Error::Refused(
                    "Alternativa ține de o componentă din rețetă",
                ));
            }
            let part = catalog.item_type(line.alternative)?;
            if [item, line.component].contains(&line.alternative)
                || part.unstocked
                || !part.consumable
            {
                return Err(Error::Refused(
                    "Alternativa este alt articol consumabil, ținut în stoc",
                ));
            }
            if line.quantity.units() <= 0 || line.quantity.units() > 1_000_000_000_000 {
                return Err(Error::OutOfRange("Cantitate"));
            }
            if let Some(warehouse) = line.warehouse {
                catalog.warehouse(warehouse)?;
            }
            tx.execute(
                "INSERT INTO recipe_alternative VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (item, component, alternative) DO UPDATE SET quantity = ?4",
                params![
                    item,
                    line.component,
                    line.alternative,
                    line.quantity,
                    line.warehouse
                ],
            )?;
        }
        Ok(())
    }

    /// Replaces the alternatives of a recipe.
    pub fn save_recipe_alternatives(
        &mut self,
        actor: &Actor,
        item: i64,
        alternatives: &[Alternative],
    ) -> Result<()> {
        let tx = self.write()?;
        let name = self.catalog()?.item(item)?.name.clone();
        self.put_alternatives(&tx, item, alternatives)?;
        log(&tx, actor, "articole alternative", &name)?;
        tx.commit()?;
        Ok(())
    }

    /// The quantity of product for which the recipe of an item is written.
    fn report_quantity(&self, item: i64) -> Result<Quantity> {
        Ok(self
            .conn
            .query_row(
                "SELECT quantity FROM recipe_report WHERE item = ?1",
                [item],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(ONE))
    }

    fn recipe_places(&self, item: i64) -> Result<BTreeMap<i64, i64>> {
        let mut statement = self
            .conn
            .prepare("SELECT component, warehouse FROM recipe_place WHERE item = ?1")?;
        let rows = statement.query_map([item], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What `made` pieces of a product take of each component, and from which warehouse.
    pub(crate) fn recipe_needs(
        &self,
        item: i64,
        made: Quantity,
    ) -> Result<Vec<(i64, Quantity, Option<i64>)>> {
        let report = self.report_quantity(item)?;
        let places = self.recipe_places(item)?;
        self.recipe(item)?
            .into_iter()
            .map(|part| {
                let needed = part.quantity.scaled(made.units(), report.units())?;
                Ok((part.component, needed, places.get(&part.component).copied()))
            })
            .collect()
    }

    pub fn recipe_card(&self, item: i64) -> Result<RecipeCard> {
        let places = self.recipe_places(item)?;
        Ok(RecipeCard {
            item,
            quantity: self.report_quantity(item)?,
            lines: self
                .recipe(item)?
                .into_iter()
                .map(|part| CardComponent {
                    component: part.component,
                    quantity: part.quantity,
                    warehouse: places.get(&part.component).copied(),
                })
                .collect(),
            alternatives: self.recipe_alternatives(item)?,
        })
    }

    /// Every item with a recipe, for printing them all.
    pub fn recipe_cards(&self) -> Result<Vec<RecipeCard>> {
        let mut statement = self.conn.prepare(
            "SELECT DISTINCT r.item FROM recipe r JOIN item i ON i.id = r.item ORDER BY i.code",
        )?;
        let items: Vec<i64> = statement
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        items.into_iter().map(|i| self.recipe_card(i)).collect()
    }

    /// Replaces the recipe of an item, its components, warehouses and alternatives.
    pub fn save_recipe_card(&mut self, actor: &Actor, item: i64, card: &RecipeCard) -> Result<()> {
        let tx = self.write()?;
        let catalog = self.catalog()?;
        let name = catalog.item(item)?.name.clone();
        if card.quantity.units() <= 0 || card.quantity.units() > 1_000_000_000_000 {
            return Err(Error::OutOfRange("Cantitate de raportare"));
        }
        let lines: Vec<RecipeLine> = card
            .lines
            .iter()
            .map(|l| RecipeLine {
                component: l.component,
                quantity: l.quantity,
            })
            .collect();
        if lines.iter().any(|l| l.component == 0) {
            return Err(Error::MissingField("Articol pe fiecare linie"));
        }
        self.put_recipe(&tx, item, &lines)?;
        tx.execute("DELETE FROM recipe_report WHERE item = ?1", [item])?;
        if card.quantity != ONE {
            tx.execute(
                "INSERT INTO recipe_report VALUES (?1, ?2)",
                params![item, card.quantity],
            )?;
        }
        tx.execute("DELETE FROM recipe_place WHERE item = ?1", [item])?;
        for line in &card.lines {
            if let Some(warehouse) = line.warehouse {
                if catalog.warehouse(warehouse)?.kind != WarehouseKind::QuantityValue {
                    return Err(Error::Refused("Alegeți o gestiune cantitativ-valorică"));
                }
                tx.execute(
                    "INSERT OR REPLACE INTO recipe_place VALUES (?1, ?2, ?3)",
                    params![item, line.component, warehouse],
                )?;
            }
        }
        self.put_alternatives(&tx, item, &card.alternatives)?;
        log(&tx, actor, "salvare rețetă", &name)?;
        tx.commit()?;
        Ok(())
    }

    /// The component lines of a production that lack stock and have an alternative in
    /// stock that covers what is missing.
    pub fn substitutions(&self, document: i64) -> Result<Vec<Substitution>> {
        let (header, lines) = self.stock_document(document)?;
        if header.header.kind != StockKind::Production || header.validated {
            return Ok(Vec::new());
        }
        let Some(product) = header.header.item else {
            return Ok(Vec::new());
        };
        let alternatives = self.recipe_alternatives(product)?;
        if alternatives.is_empty() {
            return Ok(Vec::new());
        }
        let recipe = self.recipe(product)?;
        let catalog = self.catalog()?;
        let mut held = self.held_on(header.header.date, None)?;
        let mut found = Vec::new();
        for line in &lines {
            let warehouse = line
                .warehouse
                .or(header.header.warehouse)
                .ok_or(Error::MissingField("Gestiunea"))?;
            let have = held
                .get(&(warehouse, line.item))
                .copied()
                .unwrap_or(0)
                .max(0);
            let needed = line.quantity.units();
            let used = needed.min(have);
            *held.entry((warehouse, line.item)).or_default() -= used;
            if used == needed {
                continue;
            }
            let Some(part) = recipe.iter().find(|r| r.component == line.item) else {
                continue;
            };
            let fits = alternatives
                .iter()
                .filter(|a| a.component == line.item && self.usable_item(a.alternative).is_ok())
                .find_map(|a| {
                    let other = scaled(needed - used, a.quantity, part.quantity)?;
                    let stock = held.get(&(warehouse, a.alternative)).copied().unwrap_or(0);
                    (stock >= other).then_some((a.alternative, other))
                });
            if let Some((alternative, quantity)) = fits {
                *held.entry((warehouse, alternative)).or_default() -= quantity;
                found.push(Substitution {
                    line: line.id,
                    component: line.item,
                    component_name: line.name.clone(),
                    kept: Quantity::from_units(used),
                    alternative,
                    alternative_name: catalog.item(alternative)?.name.clone(),
                    quantity: Quantity::from_units(quantity),
                });
            }
        }
        Ok(found)
    }

    /// The consumption lines of an unvalidated production that the stock does not cover.
    pub fn short_lines(&self, document: i64) -> Result<Vec<ShortLine>> {
        let (header, lines) = self.stock_document(document)?;
        if header.header.kind != StockKind::Production || header.validated {
            return Ok(Vec::new());
        }
        let mut held = self.held_on(header.header.date, None)?;
        let mut short = Vec::new();
        for line in lines {
            let Some(warehouse) = line.warehouse.or(header.header.warehouse) else {
                continue;
            };
            let have = held.entry((warehouse, line.item)).or_default();
            let enough = line.quantity.units() <= (*have).max(0);
            *have -= line.quantity.units();
            if !enough {
                short.push(ShortLine {
                    line: line.id,
                    code: line.code,
                    name: line.name,
                });
            }
        }
        Ok(short)
    }

    /// Puts the alternatives in the place of what is missing.
    pub fn substitute(&mut self, actor: &Actor, document: i64) -> Result<usize> {
        let found = self.substitutions(document)?;
        let tx = self.write()?;
        let header = self.stock_document(document)?.0;
        if header.validated {
            return Err(Error::Validated(header.header.number));
        }
        self.check_date(actor, header.header.date)?;
        for change in &found {
            self.require_open_consumption(change.line)?;
            tx.execute(
                "INSERT INTO stock_line (doc, warehouse, item, quantity, price, value, notes)
                 SELECT doc, warehouse, ?2, ?3, 0, 0, ?4 FROM stock_line WHERE id = ?1",
                params![
                    change.line,
                    change.alternative,
                    change.quantity,
                    format!("Înlocuiește {}", change.component_name)
                ],
            )?;
            let new = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO production_line SELECT ?2, date, 0 FROM production_line
                 WHERE line = ?1",
                [change.line, new],
            )?;
            if change.kept == Quantity::ZERO {
                tx.execute("DELETE FROM stock_line WHERE id = ?1", [change.line])?;
            } else {
                tx.execute(
                    "UPDATE stock_line SET quantity = ?2 WHERE id = ?1",
                    params![change.line, change.kept],
                )?;
            }
        }
        log(&tx, actor, "articole alternative", &header.header.number)?;
        tx.commit()?;
        Ok(found.len())
    }
}

/// The pieces of an alternative for `short` thousandths of a component, when a piece of
/// product takes `per` of the component or `other` of the alternative.
fn scaled(short: i64, other: Quantity, per: Quantity) -> Option<i64> {
    let product = i128::from(short) * i128::from(other.units());
    i64::try_from(divide(product, i128::from(per.units().max(1)))).ok()
}
