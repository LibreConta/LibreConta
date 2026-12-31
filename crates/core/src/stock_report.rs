//! Stock status, item cards, the management report and the commercial reports.

use std::collections::{BTreeMap, HashSet, VecDeque};

use chrono::NaiveDate;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::catalog::{GroupCategory, Warehouse, WarehouseKind};
use crate::decimal::{Percent, Price, Quantity, divide};
use crate::document::{Direction, DocumentFilter};
use crate::ledger::Ledger;
use crate::lots::{LotSums, lot_sums};
use crate::money::Money;
use crate::stock::{
    Catalog, IN_USE, Movement, Origin, Source, StockKind, Taken, Value, unit_price,
};
use crate::stock_doc::StockDocument;
use crate::{Error, Result};

/// The key of a row for what is only on orders without a warehouse.
const NOWHERE: i64 = -1;

/// Bought and sold pieces still open, by warehouse, when a line names one, and article.
type OpenOrders = BTreeMap<(Option<i64>, i64), (i64, i64)>;

#[derive(Debug, Clone, Default)]
pub struct StockFilter {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub warehouse: Option<i64>,
    pub item: Option<i64>,
    pub item_type: Option<String>,
    pub group: Option<i64>,
    /// Only the items ever bought from this supplier.
    pub supplier: Option<i64>,
    /// One row for each lot still in stock, with the date it came in.
    pub by_date: bool,
    pub below_min: bool,
    /// Values at the sale price of the item, with VAT.
    pub sale_price: bool,
    /// One row for each lot in stock.
    pub by_lot: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct StockRow {
    pub warehouse: String,
    pub item: i64,
    pub code: String,
    pub name: String,
    pub unit: String,
    pub item_type: String,
    /// Only by date of receipt.
    pub date: Option<NaiveDate>,
    /// Only by lot.
    pub lot: String,
    pub expiry: Option<NaiveDate>,
    pub initial: Quantity,
    pub received: Quantity,
    pub issued: Quantity,
    pub left: Quantity,
    pub price: Price,
    pub initial_value: Money,
    pub received_value: Money,
    pub issued_value: Money,
    pub left_value: Money,
    /// What is still to come on orders to suppliers, and to go on orders of customers.
    pub ordered_in: Quantity,
    pub ordered_out: Quantity,
    /// The stock with what is to come, without what is to go.
    pub available: Quantity,
}

#[derive(Debug, Clone, Serialize)]
pub struct CardLine {
    pub date: NaiveDate,
    pub number: String,
    pub explanation: String,
    pub warehouse: String,
    pub received: Quantity,
    pub issued: Quantity,
    pub price: Price,
    pub received_value: Money,
    pub issued_value: Money,
    pub left: Quantity,
    pub left_value: Money,
    /// The operation screen and the document of the line, to jump to it.
    pub screen: &'static str,
    pub document: i64,
    pub lot: String,
    pub activity: String,
    /// The receipts that an issue was taken from.
    pub sources: Vec<ReceiptPart>,
    /// The issues that took pieces of this receipt, to the end of the period.
    pub uses: Vec<ReceiptPart>,
}

/// Pieces of one receipt: what an issue took of it, or what is left of it in stock.
#[derive(Debug, Clone, Serialize)]
pub struct ReceiptPart {
    /// Empty for the average cost, which mixes the receipts.
    pub date: Option<NaiveDate>,
    pub number: String,
    pub source: String,
    pub partner: String,
    pub quantity: Quantity,
    pub price: Price,
    pub value: Money,
    pub lot: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ItemCard {
    pub initial: Quantity,
    pub initial_value: Money,
    pub left: Quantity,
    pub left_value: Money,
    pub price: Price,
    pub lines: Vec<CardLine>,
    /// What makes up the stock at the end.
    pub remaining: Vec<ReceiptPart>,
}

#[derive(Debug, Clone, Default)]
pub struct CardFilter {
    pub item: i64,
    pub warehouse: Option<i64>,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub activity: Option<i64>,
    pub lot: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ManagementLine {
    pub date: NaiveDate,
    pub explanation: String,
    pub number: String,
    pub received: Money,
    pub issued: Money,
    /// The operation screen and the document of the line; empty for an entry without one.
    pub screen: &'static str,
    pub document: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ManagementReport {
    pub opening: Money,
    pub received: Money,
    pub issued: Money,
    pub closing: Money,
    pub lines: Vec<ManagementLine>,
    /// What makes the balances differ: a sale at another price than the one carried, or at
    /// another VAT rate than that of the warehouse.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Report {
    Purchases,
    Sales,
    Consumption,
    /// Inventory objects.
    Objects,
    Production,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReportRow {
    pub date: NaiveDate,
    pub number: String,
    pub kind: String,
    pub name: String,
    pub code: String,
    pub unit: String,
    pub warehouse: String,
    pub partner: String,
    /// The code of the partner and the VAT rate. Only for purchases and sales.
    pub partner_code: String,
    pub rate: Option<Percent>,
    pub quantity: Quantity,
    pub price: Price,
    pub value: Money,
    pub markup: Option<Money>,
    /// The markup over the cost.
    pub percent: Option<Percent>,
    pub item: i64,
    pub document: i64,
    pub screen: &'static str,
    pub item_type: String,
    pub group: String,
    pub activity: String,
    pub project: String,
    pub lot: String,
    /// The suppliers that the pieces came from, where the books still know them.
    pub supplier: String,
    /// The number of the production order of a production note and of its consumption.
    pub order: String,
    /// The agent of the invoice. Only for purchases and sales.
    pub agent: String,
    /// Only for purchases and sales.
    pub vat: Option<Money>,
    pub total: Option<Money>,
    pub validated: bool,
    /// The account of a purchase or sale line.
    pub account: String,
    /// Who receives the objects of a put-into-use or scrapping voucher.
    pub employee: String,
    /// Of an entry of inventory objects: the pieces now in use and the pieces scrapped, with
    /// the day of the last voucher of each.
    pub in_use: Option<Quantity>,
    pub scrapped: Option<Quantity>,
    pub used_on: Option<NaiveDate>,
    pub scrapped_on: Option<NaiveDate>,
}

fn warehouse_name(catalog: &Catalog, id: i64) -> String {
    match catalog.warehouses.get(&id) {
        Some(warehouse) => warehouse.name.clone(),
        None if id == IN_USE => "În folosință".to_owned(),
        None => String::new(),
    }
}

/// The screen on which the document of a movement is typed.
pub(crate) const fn screen_of(source: Source) -> &'static str {
    match source {
        Source::Purchase => "purchases",
        Source::Sale => "sales",
        Source::Stock(kind) => match kind {
            StockKind::Opening => "openingStock",
            StockKind::Transfer => "transfers",
            StockKind::Consumption => "consumption",
            StockKind::Production => "production",
            StockKind::Count => "stocktaking",
            StockKind::Use | StockKind::Scrap => "objectUse",
            StockKind::Disassembly => "disassembly",
            StockKind::Special => "specialOperations",
            StockKind::Adjustment => "adjustments",
            StockKind::Price => "priceChanges",
        },
    }
}

/// What the reports say about the lines besides their movements.
struct Extras {
    lots: BTreeMap<i64, (String, Option<NaiveDate>)>,
    /// Names of activities and projects.
    groups: BTreeMap<i64, String>,
    activities: BTreeMap<i64, i64>,
    stock_activities: BTreeMap<i64, i64>,
    projects: BTreeMap<i64, i64>,
    stock_projects: BTreeMap<i64, i64>,
    /// The receipt that made each origin: date, number, source, partner.
    receipts: BTreeMap<Origin, (NaiveDate, String, Source, String)>,
    /// Purchases in currency and sales in currency.
    currency: HashSet<i64>,
}

impl Extras {
    fn lot(&self, id: Option<i64>) -> String {
        id.and_then(|id| self.lots.get(&id))
            .map_or_else(String::new, |l| l.0.clone())
    }

    /// The activity of a line, or else that of the item or of the warehouse.
    fn activity(&self, catalog: &Catalog, movement: &Movement) -> Option<i64> {
        let lines = match movement.source {
            Source::Stock(_) => &self.stock_activities,
            _ => &self.activities,
        };
        lines.get(&movement.line).copied().or_else(|| {
            // The product of a production has no line of its own.
            if movement.line != 0 {
                return None;
            }
            let item = catalog.item(movement.item).ok()?.activity;
            item.or_else(|| catalog.warehouses.get(&movement.warehouse)?.activity)
        })
    }

    fn name(&self, group: Option<i64>) -> String {
        group
            .and_then(|id| self.groups.get(&id).cloned())
            .unwrap_or_default()
    }

    fn part(&self, origin: Option<Origin>, quantity: Quantity, value: Money) -> ReceiptPart {
        let receipt = origin.and_then(|o| self.receipts.get(&o));
        ReceiptPart {
            date: receipt.map(|r| r.0),
            number: receipt.map_or_else(String::new, |r| r.1.clone()),
            source: receipt.map_or_else(|| "Cost mediu".to_owned(), |r| r.2.label().to_owned()),
            partner: receipt.map_or_else(String::new, |r| r.3.clone()),
            quantity,
            price: unit_price(value, quantity),
            value,
            lot: String::new(),
        }
    }

    /// The suppliers that the pieces of a movement came from.
    fn suppliers(&self, movement: &Movement) -> String {
        let mut names: Vec<&str> = movement
            .from
            .iter()
            .filter_map(|t| self.receipts.get(&t.origin?))
            .filter(|r| r.2 == Source::Purchase)
            .map(|r| r.3.as_str())
            .collect();
        names.sort_unstable();
        names.dedup();
        names.join(", ")
    }

    fn screen(&self, source: Source, document: i64) -> &'static str {
        match source {
            Source::Purchase if self.currency.contains(&document) => "purchasesFx",
            Source::Sale if self.currency.contains(&document) => "salesFx",
            _ => screen_of(source),
        }
    }
}

/// What the explanations of stock documents name.
struct Texts {
    /// From which warehouse to which each line of a transfer moved its pieces.
    routes: BTreeMap<(i64, i64), (String, String)>,
    /// The notes of each stock document, and its product.
    documents: BTreeMap<i64, (String, Option<String>)>,
}

/// What tells the movements of one article apart.
type LineKey = (Source, i64, i64, i64, bool, Option<i64>);

fn line_key(m: &Movement) -> LineKey {
    let out = m.quantity.units() < 0;
    (m.source, m.document, m.line, m.warehouse, out, m.lot)
}

/// A receipt, and the quantity and value left of it.
type Heap = (Option<Origin>, i64, Money);

/// The receipts that really lie in the warehouses, first in and first out. The average cost
/// mixes them for the value, but the pieces that left still came with a document.
#[derive(Default)]
struct Physical {
    /// By warehouse and lot.
    heaps: BTreeMap<(i64, Option<i64>), VecDeque<Heap>>,
}

impl Physical {
    /// Follows one movement, and says where the pieces of an issue came from.
    fn follow(&mut self, movement: &Movement) -> Result<Vec<Taken>> {
        let heap = self
            .heaps
            .entry((movement.warehouse, movement.lot))
            .or_default();
        let units = movement.quantity.units();
        if units > 0 {
            heap.push_back((movement.receipt, units, movement.value.total()));
            return Ok(Vec::new());
        }
        let mixed = movement.from.iter().any(|t| t.origin.is_none());
        // A stocktaking that replaces the stock says nothing about its pieces.
        let unknown = [Taken {
            origin: None,
            arrival: None,
            tag: movement.lot,
            quantity: Quantity::from_units(-units),
            value: Value::default(),
        }];
        let pieces = if movement.from.is_empty() {
            &unknown[..]
        } else {
            &movement.from
        };
        let mut found = Vec::new();
        for piece in pieces {
            let mut left = piece.quantity.units();
            while left > 0 {
                // The receipt that the engine names, or else the oldest one.
                let at = heap
                    .iter()
                    .position(|h| piece.origin.is_some() && h.0 == piece.origin)
                    .unwrap_or(0);
                let Some(receipt) = heap.get_mut(at) else {
                    break;
                };
                let part = left.min(receipt.1);
                let value = receipt.2.scaled(part, receipt.1)?;
                found.push(Taken {
                    origin: receipt.0,
                    arrival: None,
                    tag: movement.lot,
                    quantity: Quantity::from_units(part),
                    value: Value::cost(value),
                });
                receipt.1 -= part;
                receipt.2 -= value;
                left -= part;
                if receipt.1 == 0 {
                    heap.remove(at);
                }
            }
        }
        // Where the cost follows the receipts, the engine knows them and what they cost.
        Ok(if mixed && !found.is_empty() {
            found
        } else {
            movement.from.clone()
        })
    }
}

/// The number and the explanation of what made each receipt.
pub(crate) type ReceiptTexts = BTreeMap<Origin, (String, String)>;

/// The explanation of a movement, naming what made it as the reference program does.
fn explanation(movement: &Movement, texts: &Texts) -> String {
    let partner = &movement.partner;
    let label = || movement.source.label().to_owned();
    let document = || texts.documents.get(&movement.document);
    let noted = |start: &str| match document() {
        Some((notes, _)) if !notes.is_empty() => format!("{start} - {notes}"),
        _ => label(),
    };
    match movement.source {
        Source::Purchase => format!("NIR - {partner}"),
        Source::Stock(StockKind::Transfer) => {
            match texts.routes.get(&(movement.document, movement.line)) {
                Some((from, to)) => format!("Notă transfer - {from} -> {to}"),
                None => label(),
            }
        }
        Source::Stock(StockKind::Consumption) => noted("Bon consum"),
        Source::Stock(StockKind::Use) => noted("Dare în fol. ob. inv."),
        Source::Stock(StockKind::Production) => match document() {
            Some((_, Some(product))) => format!("Producție {product}"),
            _ => label(),
        },
        Source::Stock(StockKind::Count) => "Inventar - diferențe".to_owned(),
        _ if partner.is_empty() => label(),
        _ => format!("{} - {partner}", label()),
    }
}

#[derive(Default)]
struct Totals {
    initial: (i64, Money),
    received: (i64, Money),
    issued: (i64, Money),
}

impl Totals {
    fn add(&mut self, movement: &Movement, from: NaiveDate) {
        let (quantity, value) = (movement.quantity.units(), movement.value.total());
        if movement.date < from {
            self.initial.0 += quantity;
            self.initial.1 += value;
        } else if quantity > 0 || quantity == 0 && !value.is_negative() {
            self.received.0 += quantity;
            self.received.1 += value;
        } else {
            self.issued.0 -= quantity;
            self.issued.1 -= value;
        }
    }

    fn left(&self) -> (i64, Money) {
        (
            self.initial.0 + self.received.0 - self.issued.0,
            self.initial.1 + self.received.1 - self.issued.1,
        )
    }
}

impl Ledger {
    fn texts(&self, catalog: &Catalog, movements: &[Movement]) -> Result<Texts> {
        let mut routes: BTreeMap<(i64, i64), (String, String)> = BTreeMap::new();
        let transfer = Source::Stock(StockKind::Transfer);
        for m in movements.iter().filter(|m| m.source == transfer) {
            let (from, to) = routes.entry((m.document, m.line)).or_default();
            let side = if m.quantity.units() < 0 { from } else { to };
            *side = warehouse_name(catalog, m.warehouse);
        }
        let mut statement = self.conn.prepare("SELECT id, notes, item FROM stock_doc")?;
        let rows = statement.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i64>>(2)?,
            ))
        })?;
        let mut documents = BTreeMap::new();
        for row in rows {
            let (id, notes, item) = row?;
            let product = item.and_then(|item| catalog.item(item).ok());
            let product = product.map(|i| format!("{} ({})", i.name, i.code));
            documents.insert(id, (notes, product));
        }
        Ok(Texts { routes, documents })
    }

    pub(crate) fn receipt_texts(&self, movements: &[Movement]) -> Result<ReceiptTexts> {
        let named = self.texts(&self.catalog()?, movements)?;
        let mut texts = ReceiptTexts::new();
        for movement in movements {
            if let Some(origin) = movement.receipt {
                texts
                    .entry(origin)
                    .or_insert_with(|| (movement.number.clone(), explanation(movement, &named)));
            }
        }
        Ok(texts)
    }

    fn extras(&self, movements: &[Movement]) -> Result<Extras> {
        let pairs = |sql: &str| -> Result<BTreeMap<i64, i64>> {
            let mut statement = self.conn.prepare(sql)?;
            let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let mut groups = BTreeMap::new();
        for category in [GroupCategory::Activities, GroupCategory::Projects] {
            groups.extend(self.groups(category)?.into_iter().map(|g| (g.id, g.name)));
        }
        let mut receipts = BTreeMap::new();
        for movement in movements {
            if let Some(origin) = movement.receipt {
                receipts.entry(origin).or_insert_with(|| {
                    (
                        movement.date,
                        movement.number.clone(),
                        movement.source,
                        movement.partner.clone(),
                    )
                });
            }
        }
        Ok(Extras {
            lots: self.lot_names()?,
            groups,
            activities: pairs("SELECT line, activity FROM line_activity")?,
            stock_activities: pairs("SELECT line, activity FROM stock_line_activity")?,
            projects: pairs("SELECT line, project FROM line_project")?,
            stock_projects: pairs("SELECT line, project FROM stock_line_project")?,
            receipts,
            currency: pairs("SELECT document, document FROM document_fx")?
                .into_keys()
                .collect(),
        })
    }

    pub fn stock_report(&self, filter: &StockFilter) -> Result<Vec<StockRow>> {
        if filter.to < filter.from {
            return Err(Error::InvalidPeriod);
        }
        let catalog = self.catalog()?;
        let book = self.stock_book_until(None, Some(filter.to))?;
        let bought: Option<HashSet<i64>> = filter
            .supplier
            .map(|supplier| {
                let mut statement = self.conn.prepare(
                    "SELECT DISTINCT l.item FROM document_line l
                     JOIN document d ON d.id = l.document
                     WHERE d.direction = 'in' AND d.partner = ?1 AND l.item IS NOT NULL",
                )?;
                let rows = statement.query_map([supplier], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()
            })
            .transpose()?;
        let wanted = |warehouse: i64, item: i64| -> bool {
            let Ok(article) = catalog.item(item) else {
                return false;
            };
            warehouse != IN_USE
                && self.sees_warehouse(warehouse)
                && filter.warehouse.is_none_or(|w| w == warehouse)
                && filter.item.is_none_or(|i| i == item)
                && filter
                    .item_type
                    .as_ref()
                    .is_none_or(|t| *t == article.item_type)
                && filter.group.is_none_or(|g| article.group == Some(g))
                && bought.as_ref().is_none_or(|b| b.contains(&item))
        };
        let mut totals: BTreeMap<(i64, i64), Totals> = BTreeMap::new();
        for movement in &book.movements {
            if wanted(movement.warehouse, movement.item) {
                totals
                    .entry((movement.warehouse, movement.item))
                    .or_default()
                    .add(movement, filter.from);
            }
        }
        let mut coming: BTreeMap<(i64, i64), (i64, i64)> = BTreeMap::new();
        if !filter.by_date && !filter.by_lot {
            for ((warehouse, item), (bought, sold)) in self.open_orders(filter.to)? {
                // A line without a warehouse counts where the article is first listed.
                let listed = totals.keys().find(|k| k.1 == item).copied();
                let key = match (warehouse, listed) {
                    (Some(warehouse), _) if wanted(warehouse, item) => (warehouse, item),
                    (None, Some(listed)) => listed,
                    (None, None) if filter.warehouse.is_none() && wanted(NOWHERE, item) => {
                        (NOWHERE, item)
                    }
                    _ => continue,
                };
                totals.entry(key).or_default();
                let sum = coming.entry(key).or_default();
                sum.0 += bought;
                sum.1 += sold;
            }
        }
        // By the date of their entry the pieces are listed as they lie in the warehouses, each
        // at the price it came in with, whatever the cost method mixes.
        let mut lying: BTreeMap<i64, Physical> = BTreeMap::new();
        let mut dates = BTreeMap::new();
        if filter.by_date {
            for movement in &book.movements {
                lying.entry(movement.item).or_default().follow(movement)?;
                if let Some(origin) = movement.receipt {
                    dates.entry(origin).or_insert(movement.date);
                }
            }
        }
        let lot_names = self.lot_names()?;
        let before = match filter.from.pred_opt() {
            Some(day) if filter.by_lot => Some(self.stock_book_until(None, Some(day))?),
            _ => None,
        };
        let mut rows = Vec::new();
        for (&(warehouse, item), sums) in &totals {
            let article = catalog.item(item)?;
            let empty = StockRow {
                warehouse: warehouse_name(&catalog, warehouse),
                item,
                code: article.code.clone(),
                name: article.name.clone(),
                unit: article.unit.to_uppercase(),
                item_type: catalog.item_type(item)?.name.clone(),
                date: None,
                lot: String::new(),
                expiry: None,
                initial: Quantity::ZERO,
                received: Quantity::ZERO,
                issued: Quantity::ZERO,
                left: Quantity::ZERO,
                price: Price::ZERO,
                initial_value: Money::ZERO,
                received_value: Money::ZERO,
                issued_value: Money::ZERO,
                left_value: Money::ZERO,
                ordered_in: Quantity::ZERO,
                ordered_out: Quantity::ZERO,
                available: Quantity::ZERO,
            };
            if filter.by_date {
                let heaps = lying.get(&item).into_iter().flat_map(|p| &p.heaps);
                for (_, heap) in heaps.filter(|((place, _), _)| *place == warehouse) {
                    for &(origin, units, value) in heap {
                        let quantity = Quantity::from_units(units);
                        rows.push(StockRow {
                            date: origin.and_then(|o| dates.get(&o)).copied(),
                            left: quantity,
                            available: quantity,
                            price: unit_price(value, quantity),
                            left_value: value,
                            ..empty.clone()
                        });
                    }
                }
                continue;
            }
            if filter.by_lot {
                let key = (warehouse, item);
                let start = before.as_ref().and_then(|b| b.piles.get(&key));
                let start = start.map(lot_sums).unwrap_or_default();
                let end = book.piles.get(&key).map(lot_sums).unwrap_or_default();
                let mut moved: BTreeMap<Option<i64>, Totals> = BTreeMap::new();
                for tag in start.keys().chain(end.keys()) {
                    moved.entry(*tag).or_default();
                }
                for movement in book.movements.iter().filter(|m| m.date >= filter.from) {
                    if (movement.warehouse, movement.item) == key {
                        for part in movement.by_lot()? {
                            let sum = moved.entry(part.lot).or_default();
                            sum.add(&part, filter.from);
                        }
                    }
                }
                for (tag, mut sums) in moved {
                    let sum = |lots: &LotSums| {
                        let own = lots.get(&tag).copied().unwrap_or_default();
                        (own.0, own.1.total())
                    };
                    let left = sum(&end);
                    sums.initial = sum(&start);
                    // What changed the pieces of every lot, like a new price, is on no line of
                    // this one. It counts as received or issued.
                    let known = sums.left();
                    let (quantity, value) = (left.0 - known.0, left.1 - known.1);
                    sums.received.0 += quantity.max(0);
                    sums.issued.0 -= quantity.min(0);
                    if value.is_negative() {
                        sums.issued.1 -= value;
                    } else {
                        sums.received.1 += value;
                    }
                    let rows_of = [sums.initial, sums.received, sums.issued, left];
                    if rows_of.iter().all(|r| r.0 == 0 && r.1.is_zero()) {
                        continue;
                    }
                    let (code, expiry) = tag
                        .and_then(|id| lot_names.get(&id).cloned())
                        .unwrap_or_default();
                    let quantity = Quantity::from_units(left.0);
                    rows.push(StockRow {
                        lot: code,
                        expiry,
                        initial: Quantity::from_units(sums.initial.0),
                        received: Quantity::from_units(sums.received.0),
                        issued: Quantity::from_units(sums.issued.0),
                        left: quantity,
                        available: quantity,
                        price: unit_price(left.1, quantity),
                        initial_value: sums.initial.1,
                        received_value: sums.received.1,
                        issued_value: sums.issued.1,
                        left_value: left.1,
                        ..empty.clone()
                    });
                }
                continue;
            }
            let left = sums.left();
            let (bought, sold) = coming.get(&(warehouse, item)).copied().unwrap_or_default();
            rows.push(StockRow {
                ordered_in: Quantity::from_units(bought),
                ordered_out: Quantity::from_units(sold),
                available: Quantity::from_units(left.0 + bought - sold),
                initial: Quantity::from_units(sums.initial.0),
                received: Quantity::from_units(sums.received.0),
                issued: Quantity::from_units(sums.issued.0),
                left: Quantity::from_units(left.0),
                price: unit_price(left.1, Quantity::from_units(left.0)),
                initial_value: sums.initial.1,
                received_value: sums.received.1,
                issued_value: sums.issued.1,
                left_value: left.1,
                ..empty
            });
        }
        if filter.below_min {
            let mut held: BTreeMap<i64, i64> = BTreeMap::new();
            for row in &rows {
                *held.entry(row.item).or_default() += row.left.units();
            }
            rows.retain(|row| {
                let minimum = catalog.item(row.item).map_or(0, |i| i.min_stock.units());
                let total = held[&row.item];
                total < minimum || total < 0
            });
        }
        if filter.sale_price {
            for row in &mut rows {
                let price = catalog.item(row.item)?.price_with_vat.unwrap_or_default();
                row.price = price;
                row.initial_value = row.initial.times_shown(price);
                row.received_value = row.received.times_shown(price);
                row.issued_value = row.issued.times_shown(price);
                row.left_value = row.left.times_shown(price);
            }
        }
        if filter.by_date {
            rows.sort_by_key(|r| (r.date, r.item));
        }
        Ok(rows)
    }

    /// The quantities of the open order lines that no invoice took yet, by warehouse and
    /// article: what is bought and what is sold.
    fn open_orders(&self, to: NaiveDate) -> Result<OpenOrders> {
        let mut statement = self.conn.prepare(
            "SELECT o.direction, t.warehouse, l.item, l.quantity - (
                 SELECT coalesce(sum(d.quantity), 0) FROM order_link k
                 JOIN document_line d ON d.id = k.line WHERE k.order_line = l.id)
             FROM order_line l JOIN trade_order o ON o.id = l.trade_order
             LEFT JOIN order_line_tag t ON t.line = l.id
             WHERE l.item IS NOT NULL AND l.closed IS NULL AND o.closed IS NULL AND o.date <= ?1",
        )?;
        let mut rows = statement.query([to])?;
        let mut open = OpenOrders::new();
        while let Some(row) = rows.next()? {
            let left = row.get::<_, i64>(3)?.max(0);
            if left == 0 {
                continue;
            }
            let sum = open.entry((row.get(1)?, row.get(2)?)).or_default();
            if row.get::<_, String>(0)? == "in" {
                sum.0 += left;
            } else {
                sum.1 += left;
            }
        }
        Ok(open)
    }

    pub fn item_card(
        &self,
        item: i64,
        warehouse: Option<i64>,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<ItemCard> {
        self.item_ledger(&CardFilter {
            item,
            warehouse,
            from,
            to,
            ..CardFilter::default()
        })
    }

    pub fn item_ledger(&self, filter: &CardFilter) -> Result<ItemCard> {
        let CardFilter {
            item,
            warehouse,
            from,
            to,
            ..
        } = *filter;
        if to < from {
            return Err(Error::InvalidPeriod);
        }
        let catalog = self.catalog()?;
        catalog.item(item)?;
        let mut card = ItemCard {
            initial: Quantity::ZERO,
            initial_value: Money::ZERO,
            left: Quantity::ZERO,
            left_value: Money::ZERO,
            price: Price::ZERO,
            lines: Vec::new(),
            remaining: Vec::new(),
        };
        let (mut quantity, mut value) = (0, Money::ZERO);
        let book = self.stock_book_until(None, Some(to))?;
        let extras = self.extras(&book.movements)?;
        let named = self.texts(&catalog, &book.movements)?;
        // What each receipt gave to the issues after it.
        let mut taken: BTreeMap<Origin, Vec<ReceiptPart>> = BTreeMap::new();
        let mut physical = Physical::default();
        let mut real: BTreeMap<LineKey, Vec<Taken>> = BTreeMap::new();
        for movement in book.movements.iter().filter(|m| m.item == item) {
            for part in movement.by_lot()? {
                let from = physical.follow(&part)?;
                if !self.sees_warehouse(part.warehouse) {
                    continue;
                }
                for piece in &from {
                    let Some(origin) = piece.origin else { continue };
                    taken.entry(origin).or_default().push(ReceiptPart {
                        date: Some(part.date),
                        number: part.number.clone(),
                        source: part.source.label().to_owned(),
                        partner: part.partner.clone(),
                        quantity: piece.quantity,
                        price: unit_price(piece.value.total(), piece.quantity),
                        value: piece.value.total(),
                        lot: extras.lot(piece.tag),
                    });
                }
                real.insert(line_key(&part), from);
            }
        }
        // The reference program writes the receipt of a transfer before its issue.
        let transfer = Source::Stock(StockKind::Transfer);
        let mut ordered: Vec<&Movement> = book.movements.iter().collect();
        for document in ordered.chunk_by_mut(|a, b| {
            a.source == transfer && b.source == transfer && a.document == b.document
        }) {
            document.sort_by_key(|m| m.quantity.units() < 0);
        }
        // A line that took from more than one lot has a row for each of them.
        let mut by_lot = Vec::new();
        for movement in ordered {
            if movement.item == item
                && movement.warehouse != IN_USE
                && self.sees_warehouse(movement.warehouse)
                && warehouse.is_none_or(|w| w == movement.warehouse)
            {
                by_lot.extend(movement.by_lot()?);
            }
        }
        for movement in &by_lot {
            let shown = filter
                .activity
                .is_none_or(|a| extras.activity(&catalog, movement) == Some(a))
                && filter
                    .lot
                    .as_ref()
                    .is_none_or(|l| extras.lot(movement.lot) == *l);
            if !shown {
                continue;
            }
            let (units, change) = (movement.quantity.units(), movement.value.total());
            quantity += units;
            value += change;
            if movement.date < from {
                card.initial = Quantity::from_units(quantity);
                card.initial_value = value;
                continue;
            }
            let receipt = units > 0 || units == 0 && !change.is_negative();
            let side = |on: bool, units: i64, amount: Money| {
                if on {
                    (Quantity::from_units(units), amount)
                } else {
                    (Quantity::ZERO, Money::ZERO)
                }
            };
            let received = side(receipt, units, change);
            let issued = side(!receipt, -units, -change);
            let sources = real
                .get(&line_key(movement))
                .into_iter()
                .flatten()
                .map(|t| ReceiptPart {
                    lot: extras.lot(t.tag),
                    ..extras.part(t.origin, t.quantity, t.value.total())
                })
                .collect();
            let uses = movement
                .receipt
                .filter(|_| receipt)
                .and_then(|origin| taken.get(&origin).cloned())
                .unwrap_or_default();
            card.lines.push(CardLine {
                date: movement.date,
                number: movement.number.clone(),
                explanation: explanation(movement, &named),
                warehouse: warehouse_name(&catalog, movement.warehouse),
                received: received.0,
                issued: issued.0,
                price: unit_price(change, movement.quantity),
                received_value: received.1,
                issued_value: issued.1,
                left: Quantity::from_units(quantity),
                left_value: value,
                screen: extras.screen(movement.source, movement.document),
                document: movement.document,
                lot: extras.lot(movement.lot),
                activity: extras.name(extras.activity(&catalog, movement)),
                sources,
                uses,
            });
        }
        card.left = Quantity::from_units(quantity);
        card.left_value = value;
        card.price = unit_price(value, card.left);
        for (&(place, article), pile) in &book.piles {
            if article != item
                || place == IN_USE
                || !self.sees_warehouse(place)
                || warehouse.is_some_and(|w| w != place)
            {
                continue;
            }
            for lot in &pile.lots {
                let name = extras.lot(lot.tag);
                if filter.lot.as_ref().is_some_and(|l| name != *l) {
                    continue;
                }
                let quantity = Quantity::from_units(lot.quantity);
                card.remaining.push(ReceiptPart {
                    date: Some(lot.date),
                    lot: name,
                    ..extras.part(lot.origin, quantity, lot.value.total())
                });
            }
        }
        card.remaining.sort_by_key(|r| r.date);
        Ok(card)
    }

    /// Receipts and issues of one warehouse, by value. A global-value warehouse takes in
    /// what its stock account is debited with, and gives out its sales with VAT.
    pub fn management_report(
        &self,
        warehouse: i64,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<ManagementReport> {
        if to < from {
            return Err(Error::InvalidPeriod);
        }
        if !self.sees_warehouse(warehouse) {
            return Err(Error::Forbidden("a opera pe această gestiune"));
        }
        let catalog = self.catalog()?;
        let place = catalog.warehouse(warehouse)?;
        let mut opening = Money::ZERO;
        let mut all: Vec<ManagementLine> = Vec::new();
        if place.kind == WarehouseKind::QuantityValue {
            let mut last = None;
            let movements = self.stock_book_until(None, Some(to))?.movements;
            let named = self.texts(&catalog, &movements)?;
            let extras = self.extras(&movements)?;
            for movement in movements {
                // The report covers only goods.
                let goods = catalog
                    .item_type(movement.item)?
                    .account
                    .as_ref()
                    .is_some_and(|a| a.belongs_to("371"));
                if movement.warehouse != warehouse || !goods {
                    continue;
                }
                let key = (movement.date, movement.source, movement.document);
                if last != Some(key) {
                    last = Some(key);
                    all.push(ManagementLine {
                        date: movement.date,
                        explanation: explanation(&movement, &named),
                        number: movement.number.clone(),
                        received: Money::ZERO,
                        issued: Money::ZERO,
                        screen: extras.screen(movement.source, movement.document),
                        document: movement.document,
                    });
                }
                let change = movement.value.total();
                let quantity = movement.quantity.units();
                if let Some(line) = all.last_mut() {
                    if quantity > 0 || quantity == 0 && !change.is_negative() {
                        line.received += change;
                    } else {
                        line.issued -= change;
                    }
                }
            }
        } else {
            let account = place.analytic(&"371".parse()?);
            opening = self
                .opening()?
                .iter()
                .filter(|o| o.account == account)
                .map(|o| o.prior.net())
                .sum();
            let mut statement = self.conn.prepare(
                "SELECT e.date, e.explanation, e.document, e.amount, 0, t.id, t.direction
                 FROM entry e LEFT JOIN document_entry de ON de.entry = e.id
                 LEFT JOIN document t ON t.id = de.document
                 WHERE e.debit = ?1 AND e.date <= ?2
                 UNION ALL
                 SELECT d.date, 'Ieșire - ' || p.name, d.number, sum(l.total), 1, d.id, 'out'
                 FROM document d JOIN document_line l ON l.document = d.id
                 JOIN partner p ON p.id = d.partner
                 WHERE d.direction = 'out' AND d.account IS NOT NULL AND l.warehouse = ?3
                     AND d.date <= ?2
                 GROUP BY d.id
                 ORDER BY 1",
            )?;
            let rows = statement.query_map(rusqlite::params![account, to, warehouse], |r| {
                let amount: Money = r.get(3)?;
                let sale: bool = r.get(4)?;
                let direction: Option<String> = r.get(6)?;
                Ok(ManagementLine {
                    date: r.get(0)?,
                    explanation: r.get(1)?,
                    number: r.get(2)?,
                    received: if sale { Money::ZERO } else { amount },
                    issued: if sale { amount } else { Money::ZERO },
                    screen: match direction.as_deref() {
                        Some("in") => "purchases",
                        Some("out") => "sales",
                        _ => "",
                    },
                    document: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
                })
            })?;
            for row in rows {
                all.push(row?);
            }
        }
        let mut report = ManagementReport {
            opening,
            received: Money::ZERO,
            issued: Money::ZERO,
            closing: Money::ZERO,
            lines: Vec::new(),
            warnings: self.management_warnings(place, from, to)?,
        };
        for line in all {
            if line.date < from {
                report.opening += line.received - line.issued;
            } else {
                report.received += line.received;
                report.issued += line.issued;
                report.lines.push(line);
            }
        }
        report.closing = report.opening + report.received - report.issued;
        Ok(report)
    }

    /// The sales of a warehouse kept at sale price that leave a difference behind.
    fn management_warnings(
        &self,
        place: &Warehouse,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<String>> {
        let by_value = place.kind == WarehouseKind::GlobalValue;
        if !by_value && !place.at_sale_price {
            return Ok(Vec::new());
        }
        let mut warnings = if by_value {
            Vec::new()
        } else {
            self.price_differences(place, from)?
        };
        let filter = DocumentFilter {
            from: Some(from),
            to: Some(to),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let items = self.items()?;
        for document in self.documents(Direction::Out, &filter)? {
            let number = &document.header.number;
            for line in self.lines(document.id)? {
                if line.warehouse != Some(place.id) {
                    continue;
                }
                if by_value {
                    if let Some(rate) = place.vat.filter(|r| *r != line.rate) {
                        warnings.push(format!(
                            "{number}: {}: vândut cu TVA {}%, gestiunea are {rate}%",
                            line.name, line.rate
                        ));
                    }
                } else if let Some(carried) = line
                    .item
                    .and_then(|id| items.iter().find(|i| i.id == id))
                    .and_then(|i| i.price_with_vat)
                    && line.quantity.units() > 0
                    && unit_price(line.total, line.quantity) != carried
                {
                    warnings.push(format!(
                        "{number}: {}: vândut la alt preț decât {carried} din Articole; lipsește \
                         un proces verbal de schimbare de preț?",
                        line.name
                    ));
                }
            }
        }
        Ok(warnings)
    }

    /// The opening balance of a warehouse at sale price is the previous closing one: what
    /// the movements carry. It differs from the same pieces at the price of the day when a
    /// price was changed without the minutes of "Schimbare preț de vânzare".
    fn price_differences(&self, place: &Warehouse, from: NaiveDate) -> Result<Vec<String>> {
        let Some(before) = from.pred_opt() else {
            return Ok(Vec::new());
        };
        let catalog = self.catalog()?;
        let book = self.stock_book_until(None, Some(before))?;
        // The price in force at `from`: the one that a later change replaced, else the
        // price of the article.
        let mut replaced = self.conn.prepare(
            "SELECT l.previous_price FROM stock_line l JOIN stock_doc d ON d.id = l.doc
             WHERE d.kind = 'price' AND d.validated = 1 AND l.item = ?1 AND d.date >= ?2
                 AND l.previous_price IS NOT NULL ORDER BY d.date, d.id LIMIT 1",
        )?;
        let mut lines = Vec::new();
        let (mut carried, mut priced) = (Money::ZERO, Money::ZERO);
        for (&(warehouse, item), pile) in &book.piles {
            let article = catalog.item(item)?;
            let goods = catalog
                .item_type(item)?
                .account
                .as_ref()
                .is_some_and(|a| a.belongs_to("371"));
            if warehouse != place.id || !goods || pile.quantity() == 0 {
                continue;
            }
            let old: Option<Price> = replaced
                .query_row(rusqlite::params![item, from], |r| r.get(0))
                .optional()?;
            let Some(price) = old.or(article.price_with_vat) else {
                continue;
            };
            let quantity = Quantity::from_units(pile.quantity());
            let held = pile.value().total();
            let worth = quantity.times(price)?;
            carried += held;
            priced += worth;
            // Partial issues round to bani.
            if (worth - held).abs() > Money::from_bani(5) {
                lines.push(format!(
                    "{} {}: {quantity} buc. în evidență la {held} lei, la prețul de vânzare {worth} \
                     lei",
                    article.code, article.name
                ));
            }
        }
        if !lines.is_empty() {
            lines.insert(
                0,
                format!(
                    "Sold precedent {carried} lei, sold inițial la prețurile de vânzare {priced} \
                     lei: lipsește un proces verbal de schimbare de preț"
                ),
            );
        }
        Ok(lines)
    }

    /// The management report of every warehouse together.
    pub fn management_total(&self, from: NaiveDate, to: NaiveDate) -> Result<ManagementReport> {
        if to < from {
            return Err(Error::InvalidPeriod);
        }
        let mut total = ManagementReport {
            opening: Money::ZERO,
            received: Money::ZERO,
            issued: Money::ZERO,
            closing: Money::ZERO,
            lines: Vec::new(),
            warnings: Vec::new(),
        };
        for warehouse in self.warehouses()? {
            if !self.sees_warehouse(warehouse.id) {
                continue;
            }
            let one = self.management_report(warehouse.id, from, to)?;
            total.opening += one.opening;
            total.received += one.received;
            total.issued += one.issued;
            total.closing += one.closing;
            total.warnings.extend(one.warnings);
            total
                .lines
                .extend(one.lines.into_iter().map(|line| ManagementLine {
                    explanation: format!("{}: {}", warehouse.name, line.explanation),
                    ..line
                }));
        }
        total.lines.sort_by_key(|l| l.date);
        Ok(total)
    }

    pub fn commercial_report(
        &self,
        report: Report,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<ReportRow>> {
        if to < from {
            return Err(Error::InvalidPeriod);
        }
        let catalog = self.catalog()?;
        if matches!(report, Report::Purchases | Report::Sales) {
            return self.trade_report(&catalog, report, from, to);
        }
        let mut rows = Vec::new();
        let book = self.stock_book_until(None, Some(to))?;
        let extras = self.extras(&book.movements)?;
        let groups = self.groups(GroupCategory::Items)?;
        let mut by_lot = Vec::with_capacity(book.movements.len());
        for movement in &book.movements {
            by_lot.extend(movement.by_lot()?);
        }
        // What a product of the period consumed before it goes with the product.
        let made: HashSet<i64> = match report {
            Report::Production => self
                .conn
                .prepare(
                    "SELECT id FROM stock_doc
                     WHERE kind = 'production' AND validated AND date BETWEEN ?1 AND ?2",
                )?
                .query_map([from, to], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?,
            _ => HashSet::new(),
        };
        for movement in &by_lot {
            if !self.sees_warehouse(movement.warehouse) {
                continue;
            }
            let incoming = movement.quantity.units() > 0;
            let object = catalog
                .item_type(movement.item)?
                .account
                .as_ref()
                .is_some_and(|a| a.belongs_to("303"));
            let in_use = movement.warehouse == IN_USE;
            // What a production consumed, or gave back for a sale taken back.
            let component =
                movement.source == Source::Stock(StockKind::Production) && movement.line != 0;
            let kind = match (report, movement.source) {
                (Report::Consumption, Source::Stock(StockKind::Consumption)) => "Bon de consum",
                (Report::Consumption, Source::Stock(StockKind::Production)) if component => {
                    "Consum producție"
                }
                (Report::Production, Source::Stock(StockKind::Production)) if !component => {
                    "Produs"
                }
                (Report::Production, Source::Stock(StockKind::Production)) => "Consum",
                (Report::Objects, Source::Purchase) if object => "Intrare",
                (Report::Objects, Source::Stock(StockKind::Opening)) if object => "Stoc inițial",
                (Report::Objects, Source::Stock(StockKind::Use)) if !in_use => "Dare în folosință",
                (Report::Objects, Source::Stock(StockKind::Scrap)) => "Casare",
                _ => continue,
            };
            if movement.date < from && !(component && made.contains(&movement.document)) {
                continue;
            }
            let article = catalog.item(movement.item)?;
            // What leaves the stock shows as a positive amount. A purchase keeps its sign.
            let bought = matches!(
                movement.source,
                Source::Purchase | Source::Stock(StockKind::Opening)
            );
            let sign = if bought || incoming && !component {
                1
            } else {
                -1
            };
            let quantity = Quantity::from_units(sign * movement.quantity.units());
            let value = movement.value.total().scaled(sign, 1)?;
            let projects = match movement.source {
                Source::Stock(_) => &extras.stock_projects,
                _ => &extras.projects,
            };
            rows.push(ReportRow {
                item: movement.item,
                document: movement.document,
                screen: extras.screen(movement.source, movement.document),
                item_type: catalog.item_type(movement.item)?.name.clone(),
                group: groups
                    .iter()
                    .find(|g| Some(g.id) == article.group)
                    .map_or_else(String::new, |g| g.name.clone()),
                activity: extras.name(extras.activity(&catalog, movement)),
                project: extras.name(projects.get(&movement.line).copied()),
                lot: extras.lot(movement.lot),
                supplier: extras.suppliers(movement),
                order: String::new(),
                partner_code: String::new(),
                rate: None,
                agent: String::new(),
                vat: None,
                total: None,
                validated: true,
                account: String::new(),
                employee: String::new(),
                in_use: None,
                scrapped: None,
                used_on: None,
                scrapped_on: None,
                date: movement.date,
                number: movement.number.clone(),
                kind: kind.to_owned(),
                name: article.name.clone(),
                code: article.code.clone(),
                unit: article.unit.to_uppercase(),
                warehouse: warehouse_name(&catalog, movement.warehouse),
                partner: movement.partner.clone(),
                quantity,
                price: unit_price(value, quantity),
                value,
                markup: None,
                percent: None,
            });
        }
        if report == Report::Production {
            self.add_services(&catalog, from, to, &mut rows)?;
        }
        if report == Report::Objects {
            self.follow_objects(&book.movements, &mut rows);
        }
        self.add_drafts(&catalog, report, from, to, &mut rows)?;
        if report == Report::Objects {
            self.name_receivers(&mut rows)?;
        }
        if report == Report::Production {
            let orders = self.orders_of_notes()?;
            for row in &mut rows {
                if let Some((_, number)) = orders.get(&row.document) {
                    row.order.clone_from(number);
                }
            }
        }
        Ok(rows)
    }

    /// A service is handed over without ever being in stock, so no movement shows it.
    fn add_services(
        &self,
        catalog: &Catalog,
        from: NaiveDate,
        to: NaiveDate,
        rows: &mut Vec<ReportRow>,
    ) -> Result<()> {
        let groups = self.groups(GroupCategory::Items)?;
        for document in self.stock_documents(StockKind::Production, from, to)? {
            let header = &document.header;
            let Some(item) = header.item else { continue };
            // `stock_documents` leaves out the closed warehouses already.
            if !document.validated || catalog.stocked(item) {
                continue;
            }
            let article = catalog.item(item)?;
            rows.push(ReportRow {
                date: header.date,
                number: header.number.clone(),
                kind: "Produs".to_owned(),
                name: article.name.clone(),
                code: article.code.clone(),
                unit: article.unit.to_uppercase(),
                warehouse: header
                    .warehouse
                    .map_or_else(String::new, |w| warehouse_name(catalog, w)),
                partner: String::new(),
                partner_code: String::new(),
                rate: None,
                quantity: header.quantity,
                price: header.price,
                value: header.quantity.times(header.price)?,
                markup: None,
                percent: None,
                item,
                document: document.id,
                screen: screen_of(Source::Stock(StockKind::Production)),
                item_type: catalog.item_type(item)?.name.clone(),
                group: groups
                    .iter()
                    .find(|g| Some(g.id) == article.group)
                    .map_or_else(String::new, |g| g.name.clone()),
                activity: String::new(),
                project: String::new(),
                lot: String::new(),
                supplier: String::new(),
                order: String::new(),
                agent: String::new(),
                vat: None,
                total: None,
                validated: true,
                account: String::new(),
                employee: String::new(),
                in_use: None,
                scrapped: None,
                used_on: None,
                scrapped_on: None,
            });
        }
        rows.sort_by_key(|r| (r.date, r.document));
        Ok(())
    }

    /// Who received what was put into use or scrapped.
    fn name_receivers(&self, rows: &mut [ReportRow]) -> Result<()> {
        let names: BTreeMap<i64, String> = self
            .conn
            .prepare(
                "SELECT s.doc, e.name || ' ' || e.first_name FROM stock_doc_employee s
                 JOIN employee e ON e.id = s.employee",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for row in rows.iter_mut().filter(|r| r.screen == "objectUse") {
            row.employee = names.get(&row.document).cloned().unwrap_or_default();
        }
        Ok(())
    }

    /// What became of the pieces of each entry of inventory objects. A voucher names the
    /// entry where its pieces came from one; the others are counted against the oldest.
    fn follow_objects(&self, movements: &[Movement], rows: &mut [ReportRow]) {
        struct Entry {
            item: i64,
            origin: Origin,
            pieces: i64,
            used: (i64, Option<NaiveDate>),
            scrapped: (i64, Option<NaiveDate>),
        }
        let mut entries: Vec<Entry> = movements
            .iter()
            .filter(|m| {
                matches!(
                    m.source,
                    Source::Purchase | Source::Stock(StockKind::Opening)
                ) && m.quantity.units() > 0
            })
            .filter_map(|m| {
                Some(Entry {
                    item: m.item,
                    origin: m.receipt?,
                    pieces: m.quantity.units(),
                    used: (0, None),
                    scrapped: (0, None),
                })
            })
            .collect();
        let count = |sum: &mut (i64, Option<NaiveDate>), part: i64, date: NaiveDate| {
            if part > 0 {
                sum.0 += part;
                sum.1 = sum.1.max(Some(date));
            }
        };
        for scrap in [false, true] {
            let kind = if scrap {
                StockKind::Scrap
            } else {
                StockKind::Use
            };
            let mut loose: BTreeMap<i64, Vec<(i64, NaiveDate)>> = BTreeMap::new();
            for movement in movements.iter().filter(|m| {
                m.source == Source::Stock(kind)
                    && m.quantity.units() < 0
                    && (m.warehouse == IN_USE) == scrap
            }) {
                let mut unnamed = -movement.quantity.units();
                for taken in &movement.from {
                    let entry = entries
                        .iter_mut()
                        .find(|e| e.item == movement.item && Some(e.origin) == taken.origin);
                    if let Some(entry) = entry {
                        let part = taken.quantity.units().abs().min(unnamed);
                        unnamed -= part;
                        let sum = if scrap {
                            &mut entry.scrapped
                        } else {
                            &mut entry.used
                        };
                        count(sum, part, movement.date);
                    }
                }
                loose
                    .entry(movement.item)
                    .or_default()
                    .push((unnamed, movement.date));
            }
            for entry in &mut entries {
                let mut room = if scrap {
                    entry.used.0 - entry.scrapped.0
                } else {
                    entry.pieces - entry.used.0
                };
                for (left, date) in loose.entry(entry.item).or_default() {
                    let part = (*left).min(room.max(0));
                    *left -= part;
                    room -= part;
                    let sum = if scrap {
                        &mut entry.scrapped
                    } else {
                        &mut entry.used
                    };
                    count(sum, part, *date);
                }
            }
        }
        let origin_of = |row: &ReportRow| {
            movements
                .iter()
                .find(|m| {
                    m.document == row.document
                        && m.item == row.item
                        && m.quantity == row.quantity
                        && m.number == row.number
                })
                .and_then(|m| m.receipt)
        };
        for row in rows
            .iter_mut()
            .filter(|r| r.kind == "Intrare" || r.kind == "Stoc inițial")
        {
            let origin = origin_of(row);
            if let Some(entry) = entries.iter().find(|e| Some(e.origin) == origin) {
                row.in_use = Some(Quantity::from_units(entry.used.0 - entry.scrapped.0));
                row.scrapped = Some(Quantity::from_units(entry.scrapped.0));
                row.used_on = entry.used.1;
                row.scrapped_on = entry.scrapped.1;
            }
        }
    }

    /// The vouchers that are not validated yet, for the filter "validated or not".
    fn add_drafts(
        &self,
        catalog: &Catalog,
        report: Report,
        from: NaiveDate,
        to: NaiveDate,
        rows: &mut Vec<ReportRow>,
    ) -> Result<()> {
        let kinds: &[StockKind] = match report {
            Report::Consumption => &[StockKind::Consumption, StockKind::Production],
            Report::Production => &[StockKind::Production],
            Report::Objects => &[StockKind::Use, StockKind::Scrap],
            Report::Purchases | Report::Sales => &[],
        };
        let groups = self.groups(GroupCategory::Items)?;
        let row = |document: &StockDocument,
                   kind: &str,
                   item: i64,
                   warehouse: Option<i64>,
                   quantity: Quantity,
                   value: Money|
         -> Result<ReportRow> {
            let article = catalog.item(item)?;
            Ok(ReportRow {
                date: document.header.date,
                number: document.header.number.clone(),
                kind: kind.to_owned(),
                name: article.name.clone(),
                code: article.code.clone(),
                unit: article.unit.to_uppercase(),
                warehouse: warehouse.map_or_else(String::new, |w| warehouse_name(catalog, w)),
                partner: String::new(),
                partner_code: String::new(),
                rate: None,
                quantity,
                price: unit_price(value, quantity),
                value,
                markup: None,
                percent: None,
                item,
                document: document.id,
                screen: screen_of(Source::Stock(document.header.kind)),
                item_type: catalog.item_type(item)?.name.clone(),
                group: groups
                    .iter()
                    .find(|g| Some(g.id) == article.group)
                    .map_or_else(String::new, |g| g.name.clone()),
                activity: String::new(),
                project: String::new(),
                lot: String::new(),
                supplier: String::new(),
                order: String::new(),
                agent: String::new(),
                vat: None,
                total: None,
                validated: false,
                account: String::new(),
                employee: String::new(),
                in_use: None,
                scrapped: None,
                used_on: None,
                scrapped_on: None,
            })
        };
        for &kind in kinds {
            for draft in self.stock_documents(kind, from, to)? {
                if draft.validated {
                    continue;
                }
                let (document, lines) = self.stock_document(draft.id)?;
                let header = &document.header;
                if report == Report::Production
                    && let Some(item) = header.item
                {
                    let value = header.quantity.times(header.price)?;
                    rows.push(row(
                        &document,
                        "Produs",
                        item,
                        header.warehouse,
                        header.quantity,
                        value,
                    )?);
                }
                let label = match (report, kind) {
                    (Report::Production, _) => "Consum",
                    (_, StockKind::Production) => "Consum producție",
                    (_, StockKind::Use) => "Dare în folosință",
                    (_, StockKind::Scrap) => "Casare",
                    _ => "Bon de consum",
                };
                for line in lines {
                    let warehouse = line.warehouse.or(header.warehouse);
                    if warehouse.is_some_and(|w| !self.sees_warehouse(w)) {
                        continue;
                    }
                    let object = catalog
                        .item_type(line.item)?
                        .account
                        .as_ref()
                        .is_some_and(|a| a.belongs_to("303"));
                    if report == Report::Objects && !object {
                        continue;
                    }
                    rows.push(row(
                        &document,
                        label,
                        line.item,
                        warehouse,
                        line.quantity,
                        line.value,
                    )?);
                }
            }
        }
        rows.sort_by_key(|r| (r.date, r.document));
        Ok(())
    }

    /// The lines of the validated purchases or sales.
    fn trade_report(
        &self,
        catalog: &Catalog,
        report: Report,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<ReportRow>> {
        let sales = report == Report::Sales;
        let direction = if sales { Direction::Out } else { Direction::In };
        let markups = if sales {
            self.sale_markups()?.lines
        } else {
            BTreeMap::new()
        };
        // Validated or not: the screen filters.
        let filter = DocumentFilter {
            from: Some(from),
            to: Some(to),
            ..DocumentFilter::default()
        };
        let mut rows = Vec::new();
        let book = self.stock_book_until(None, Some(to))?;
        let extras = self.extras(&book.movements)?;
        let groups = self.groups(GroupCategory::Items)?;
        let chosen = self.chosen_lots(false)?;
        let agents = self.agents()?;
        for document in self.documents(direction, &filter)? {
            let agent = document
                .header
                .agent
                .and_then(|id| agents.iter().find(|a| a.id == id))
                .map_or_else(String::new, |a| a.name.clone());
            for line in self.lines(document.id)? {
                // What a delivery note brought is counted by the note, not again by its
                // invoice, as in the reference program.
                if line.note_line.is_some()
                    || line.warehouse.is_some_and(|w| !self.sees_warehouse(w))
                {
                    continue;
                }
                let article = line.item.and_then(|id| catalog.items.get(&id));
                let movement = book.movements.iter().find(|m| {
                    m.line == line.id && matches!(m.source, Source::Purchase | Source::Sale)
                });
                let supplier = if sales {
                    movement.map_or_else(String::new, |m| extras.suppliers(m))
                } else {
                    document.partner_name.clone()
                };
                let activity = extras.activities.get(&line.id).copied();
                let item_type = line
                    .item
                    .and_then(|id| catalog.item_type(id).ok())
                    .map_or_else(String::new, |t| t.name.clone());
                let markup = markups.get(&line.id).copied();
                let percent = markup.and_then(|markup| {
                    let cost = i128::from((line.value - markup).bani());
                    let share =
                        (cost > 0).then(|| divide(i128::from(markup.bani()) * 10_000, cost))?;
                    i64::try_from(share).ok().map(Percent::from_units)
                });
                rows.push(ReportRow {
                    item: line.item.unwrap_or_default(),
                    document: document.id,
                    screen: extras.screen(
                        if sales {
                            Source::Sale
                        } else {
                            Source::Purchase
                        },
                        document.id,
                    ),
                    item_type,
                    group: article
                        .and_then(|a| groups.iter().find(|g| Some(g.id) == a.group))
                        .map_or_else(String::new, |g| g.name.clone()),
                    activity: extras.name(activity),
                    project: extras.name(extras.projects.get(&line.id).copied()),
                    lot: extras.lot(chosen.get(&line.id).copied()),
                    supplier,
                    order: String::new(),
                    agent: agent.clone(),
                    vat: Some(line.vat),
                    total: Some(line.total),
                    validated: document.validated,
                    account: line.account.as_str().to_owned(),
                    employee: String::new(),
                    in_use: None,
                    scrapped: None,
                    used_on: None,
                    scrapped_on: None,
                    date: document.header.date,
                    number: document.header.number.clone(),
                    kind: document.header.kind.clone(),
                    name: line.name,
                    code: line.code,
                    unit: line.unit,
                    warehouse: line
                        .warehouse
                        .map_or_else(String::new, |w| warehouse_name(catalog, w)),
                    partner: document.partner_name.clone(),
                    partner_code: document.partner_code.clone(),
                    rate: Some(line.rate),
                    quantity: line.quantity,
                    price: line.price,
                    value: line.value,
                    markup,
                    percent,
                });
            }
        }
        Ok(rows)
    }
}
