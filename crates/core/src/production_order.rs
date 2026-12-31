//! `Comenzi de producție` of the variable production: what is to be made, and the production
//! notes that hand it over in parts. An order books nothing; its notes do.
//! Production notes from a list of products.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Row, Transaction, named_params, params};
use serde::{Deserialize, Serialize};

use crate::catalog::{GroupCategory, WarehouseKind};
use crate::decimal::{Price, Quantity};
use crate::import_file::FileData;
use crate::ledger::{Actor, Ledger, check_day, log};
use crate::money::Money;
use crate::stock::{Source, StockKind};
use crate::stock_doc::{StockDocument, StockHeader};
use crate::stock_import::{day_of, read_field, rounded};
use crate::{Error, Result};

/// The columns of a list of products.
pub const PRODUCT_FIELDS: [&str; 7] = [
    "cod",
    "cod_bare",
    "denumire",
    "cantitate",
    "pret",
    "data",
    "activitate",
];
/// More rows than a day of any workshop has; each makes a document.
const ROWS: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductionOrder {
    /// The highest number and one when empty.
    #[serde(default)]
    pub number: String,
    pub date: NaiveDate,
    pub item: i64,
    pub quantity: Quantity,
    /// `Preț prestabilit`, with which the hand-overs start.
    #[serde(default)]
    pub price: Price,
    #[serde(default)]
    pub notes: String,
}

/// An order with what its notes did so far.
#[derive(Debug, Clone, Serialize)]
pub struct OrderState {
    pub id: i64,
    #[serde(flatten)]
    pub order: ProductionOrder,
    /// The day on which it was closed.
    pub closed: Option<NaiveDate>,
    pub value: Money,
    /// The pieces and the value of the validated hand-overs.
    pub handed: Quantity,
    pub handed_value: Money,
    /// The validated consumption, also of what is not handed over yet.
    pub consumed: Money,
    /// Its production notes, validated or not.
    pub documents: Vec<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ProductionImportOptions {
    /// The field of each column of the file; a column named like a field needs none.
    pub mapping: BTreeMap<String, String>,
    /// Where the products go; the only warehouse when empty.
    pub warehouse: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ProductionImport {
    /// The notes that were made, not validated.
    pub ids: Vec<i64>,
    pub numbers: Vec<String>,
    pub first: Option<NaiveDate>,
    pub last: Option<NaiveDate>,
    /// Products without a recipe: their notes have no consumption yet.
    pub without_recipe: Vec<String>,
}

fn order_from_row(row: &Row<'_>) -> rusqlite::Result<(i64, ProductionOrder, Option<NaiveDate>)> {
    let order = ProductionOrder {
        number: row.get("number")?,
        date: row.get("date")?,
        item: row.get("item")?,
        quantity: row.get("quantity")?,
        price: row.get("price")?,
        notes: row.get("notes")?,
    };
    Ok((row.get("id")?, order, row.get("closed")?))
}

impl Ledger {
    /// The orders of an interval, and those before it that are still open.
    pub fn production_orders(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<OrderState>> {
        let mut statement = self.conn.prepare(
            "SELECT * FROM production_order
             WHERE date <= ?2 AND (date >= ?1 OR closed IS NULL) ORDER BY date, id",
        )?;
        let orders = statement
            .query_map([from, to], order_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if orders.is_empty() {
            return Ok(Vec::new());
        }
        self.order_states(orders)
    }

    pub fn production_order(&self, id: i64) -> Result<OrderState> {
        let order = self.stored_order(id)?;
        self.order_states(vec![order])?
            .pop()
            .ok_or(Error::UnknownRecord("Comanda"))
    }

    fn stored_order(&self, id: i64) -> Result<(i64, ProductionOrder, Option<NaiveDate>)> {
        let sql = "SELECT * FROM production_order WHERE id = ?1";
        self.conn
            .query_row(sql, [id], order_from_row)
            .optional()?
            .ok_or(Error::UnknownRecord("Comanda"))
    }

    fn order_states(
        &self,
        orders: Vec<(i64, ProductionOrder, Option<NaiveDate>)>,
    ) -> Result<Vec<OrderState>> {
        // Only the validated notes and the validated consumption are in the stock.
        let mut consumed: HashMap<i64, Money> = HashMap::new();
        for movement in &self.stock_book(None)?.movements {
            if movement.source == Source::Stock(StockKind::Production) && movement.line != 0 {
                *consumed.entry(movement.document).or_default() -= movement.value.total();
            }
        }
        let mut costs = self.conn.prepare(
            "SELECT coalesce(sum(value), 0) FROM production_cost WHERE doc = ?1 AND validated",
        )?;
        let mut notes = self.conn.prepare(
            "SELECT d.id, d.quantity, d.price, d.validated FROM production_handover h
             JOIN stock_doc d ON d.id = h.doc WHERE h.production_order = ?1
             ORDER BY d.date, d.id",
        )?;
        let mut states = Vec::with_capacity(orders.len());
        for (id, order, closed) in orders {
            let mut state = OrderState {
                id,
                value: order.quantity.times(order.price)?,
                order,
                closed,
                handed: Quantity::ZERO,
                handed_value: Money::ZERO,
                consumed: Money::ZERO,
                documents: Vec::new(),
            };
            let rows = notes.query_map([id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Quantity>(1)?,
                    r.get::<_, Price>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            })?;
            for row in rows {
                let (document, quantity, price, validated) = row?;
                state.documents.push(document);
                state.consumed += consumed.get(&document).copied().unwrap_or_default();
                state.consumed += costs.query_row([document], |r| r.get::<_, Money>(0))?;
                if validated {
                    let units = state.handed.units() + quantity.units();
                    state.handed = Quantity::from_units(units);
                    state.handed_value += quantity.times(price)?;
                }
            }
            states.push(state);
        }
        Ok(states)
    }

    /// Adds an order when `id` is empty, or else changes that one. The notes that it has
    /// keep their prices.
    pub fn save_production_order(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        order: &ProductionOrder,
    ) -> Result<OrderState> {
        let tx = self.write()?;
        check_day(order.date)?;
        let kind = self.catalog()?.item_type(order.item)?.clone();
        if !kind.produced {
            return Err(Error::Refused("Comanda se face pentru un articol produs"));
        }
        if order.quantity.units() <= 0 || order.quantity.units() > 1_000_000_000_000 {
            return Err(Error::OutOfRange("Cantitate"));
        }
        if order.price.is_negative() {
            return Err(Error::OutOfRange("Preț prestabilit"));
        }
        order.quantity.times(order.price)?;
        let mut number = order.number.trim().to_owned();
        if number.chars().count() > 30 {
            return Err(Error::OutOfRange("Nr. comandă"));
        }
        if let Some(id) = id {
            let old = self.production_order(id)?;
            self.require_open_order(id)?;
            if old.order.item != order.item && !old.documents.is_empty() {
                return Err(Error::Refused(
                    "Comanda are predări. Articolul ei nu se mai schimbă",
                ));
            }
            if number.is_empty() {
                number = old.order.number;
            }
        }
        if number.is_empty() {
            number = self.next_order_number()?;
        }
        let twin = "SELECT 1 FROM production_order WHERE number = ?1 AND id IS NOT ?2";
        if tx.prepare(twin)?.exists(params![number, id])? {
            actor.confirm(format!(
                "Există deja o comandă de producție cu numărul {number}. Continuați?"
            ))?;
        }
        tx.execute(
            "INSERT INTO production_order (id, number, date, item, quantity, price, notes)
             VALUES (:id, :number, :date, :item, :quantity, :price, :notes)
             ON CONFLICT (id) DO UPDATE SET (number, date, item, quantity, price, notes)
             = (:number, :date, :item, :quantity, :price, :notes)",
            named_params! {
                ":id": id,
                ":number": number,
                ":date": order.date,
                ":item": order.item,
                ":quantity": order.quantity,
                ":price": order.price,
                ":notes": order.notes.trim(),
            },
        )?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(&tx, actor, "salvare comandă de producție", &number)?;
        let state = self.production_order(id)?;
        tx.commit()?;
        Ok(state)
    }

    fn next_order_number(&self) -> Result<String> {
        let next: i64 = self.conn.query_row(
            "SELECT coalesce(max(CAST(number AS INTEGER)), 0) + 1 FROM production_order
             WHERE length(number) <= 18 AND number NOT GLOB '*[^0-9]*'",
            [],
            |r| r.get(0),
        )?;
        Ok(next.to_string())
    }

    /// The order that a production note hands over from.
    pub(crate) fn order_of_note(&self, document: i64) -> Result<Option<i64>> {
        let sql = "SELECT production_order FROM production_handover WHERE doc = ?1";
        Ok(self
            .conn
            .prepare_cached(sql)?
            .query_row([document], |r| r.get(0))
            .optional()?)
    }

    pub(crate) fn order_number_of_note(&self, document: i64) -> Result<Option<String>> {
        let order = self.order_of_note(document)?;
        order
            .map(|id| Ok(self.stored_order(id)?.1.number))
            .transpose()
    }

    /// The orders of the production notes, for their list.
    pub fn orders_of_notes(&self) -> Result<BTreeMap<i64, (i64, String)>> {
        let mut statement = self.conn.prepare(
            "SELECT h.doc, o.id, o.number FROM production_handover h
             JOIN production_order o ON o.id = h.production_order",
        )?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn require_open_order(&self, id: i64) -> Result<()> {
        let (_, order, closed) = self.stored_order(id)?;
        if closed.is_some() {
            return Err(Error::Rule(format!(
                "Comanda de producție {} este închisă. Redeschideți-o mai întâi",
                order.number
            )));
        }
        Ok(())
    }

    /// Refuses to change a production note of a closed order, or to give it another article.
    pub(crate) fn require_note_of_order(&self, document: i64, item: Option<i64>) -> Result<()> {
        let Some(id) = self.order_of_note(document)? else {
            return Ok(());
        };
        self.require_open_order(id)?;
        if item.is_some_and(|item| self.stored_order(id).is_ok_and(|o| o.1.item != item)) {
            return Err(Error::Refused("O predare are articolul comenzii ei"));
        }
        Ok(())
    }

    /// Adds a hand-over of an order: a production note with its article and, unless another
    /// is typed, its price. Its consumption comes from the recipe.
    pub fn add_handover(
        &mut self,
        actor: &Actor,
        order: i64,
        header: &StockHeader,
    ) -> Result<StockDocument> {
        let tx = self.write()?;
        self.require_open_order(order)?;
        let (_, wanted, _) = self.stored_order(order)?;
        let mut header = header.clone();
        if header.kind != StockKind::Production {
            return Err(Error::UnknownRecord("Documentul"));
        }
        if header.item.is_some_and(|item| item != wanted.item) {
            return Err(Error::Refused("O predare are articolul comenzii ei"));
        }
        header.item = Some(wanted.item);
        if header.price == Price::ZERO {
            header.price = wanted.price;
        }
        let id = self.put_stock_document(&tx, actor, None, &header)?;
        tx.execute(
            "INSERT INTO production_handover VALUES (?1, ?2)",
            [id, order],
        )?;
        tx.commit()?;
        Ok(self.stock_document(id)?.0)
    }

    /// Deletes an order with the hand-overs that nobody validated.
    pub fn delete_production_order(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        self.require_open_order(id)?;
        let order = self.production_order(id)?;
        for &document in &order.documents {
            if self.stock_document(document)?.0.validated {
                return Err(Error::Refused(
                    "Devalidați mai întâi toate bonurile de producție ale comenzii",
                ));
            }
            if self.has_validated_consumption(document)? {
                return Err(Error::Refused(
                    "Devalidați mai întâi toate consumurile comenzii",
                ));
            }
        }
        for document in &order.documents {
            tx.execute("DELETE FROM stock_doc WHERE id = ?1", [document])?;
        }
        tx.execute("DELETE FROM production_order WHERE id = ?1", [id])?;
        let number = &order.order.number;
        log(&tx, actor, "ștergere comandă de producție", number)?;
        tx.commit()?;
        Ok(())
    }

    /// Closes an order, which then takes no more hand-overs. What it consumed must be handed
    /// over first: a closed order would keep it as production in progress for ever.
    pub fn close_production_order(
        &mut self,
        actor: &Actor,
        id: i64,
        date: NaiveDate,
    ) -> Result<()> {
        let tx = self.write()?;
        self.require_open_order(id)?;
        check_day(date)?;
        let order = self.production_order(id)?;
        for &document in &order.documents {
            let note = self.stock_document(document)?.0;
            if !note.validated {
                return Err(Error::Rule(format!(
                    "Bonul de producție {} nu este validat. Validați-l sau ștergeți-l mai întâi",
                    note.header.number
                )));
            }
            if note.header.date > date {
                return Err(Error::Refused(
                    "Comanda are predări după data închiderii ei",
                ));
            }
        }
        if order.handed.units() < order.order.quantity.units() {
            actor.confirm(format!(
                "Din comanda {} s-au predat {} din {}. O închideți așa?",
                order.order.number, order.handed, order.order.quantity
            ))?;
        }
        self.set_order_closed(&tx, id, Some(date))?;
        let number = &order.order.number;
        log(&tx, actor, "închidere comandă de producție", number)?;
        tx.commit()?;
        Ok(())
    }

    pub fn reopen_production_order(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (_, order, closed) = self.stored_order(id)?;
        if closed.is_none() {
            return Err(Error::Refused("Comanda nu este închisă"));
        }
        self.set_order_closed(&tx, id, None)?;
        log(
            &tx,
            actor,
            "redeschidere comandă de producție",
            &order.number,
        )?;
        tx.commit()?;
        Ok(())
    }

    fn set_order_closed(
        &self,
        tx: &Transaction<'_>,
        id: i64,
        date: Option<NaiveDate>,
    ) -> Result<()> {
        tx.execute(
            "UPDATE production_order SET closed = ?2 WHERE id = ?1",
            params![id, date],
        )?;
        Ok(())
    }

    /// Makes one production note for each row of a list of products, with the consumption of
    /// its recipe, all or none. They wait for their validation. A row without a date is of
    /// `today`.
    pub fn import_productions(
        &mut self,
        actor: &Actor,
        data: &FileData,
        options: &ProductionImportOptions,
        today: NaiveDate,
    ) -> Result<ProductionImport> {
        if data.records.len() > ROWS {
            return Err(Error::Refused("Fișierul are peste 2000 de produse"));
        }
        let tx = self.write()?;
        let catalog = self.catalog()?;
        let mut shops = catalog
            .warehouses
            .values()
            .filter(|w| w.kind == WarehouseKind::QuantityValue);
        let warehouse = match (options.warehouse, shops.next(), shops.next()) {
            (Some(id), _, _) => id,
            (None, Some(only), None) => only.id,
            _ => return Err(Error::MissingField("Gestiunea implicită")),
        };
        let mut codes = HashMap::new();
        let mut barcodes = HashMap::new();
        let mut names = HashMap::new();
        for item in catalog.items.values() {
            codes.insert(item.code.as_str(), item.id);
            names.insert(item.name.to_lowercase(), item.id);
            if !item.barcode.is_empty() {
                barcodes.insert(item.barcode.as_str(), item.id);
            }
        }
        let activities = self.groups(GroupCategory::Activities)?;
        let mut problems = Vec::new();
        let mut wanted = Vec::new();
        for (at, record) in data.records.iter().enumerate() {
            // The first line of the file holds the names.
            let row = at + 2;
            let get = |field| read_field(&record.fields, &options.mapping, field);
            let (code, barcode, name) = (get("cod"), get("cod_bare"), get("denumire"));
            let item = if !code.is_empty() {
                codes.get(code)
            } else if !barcode.is_empty() {
                barcodes.get(barcode)
            } else {
                names.get(&name.to_lowercase())
            };
            let Some(&item) = item else {
                let shown = [code, barcode, name].into_iter().find(|t| !t.is_empty());
                problems.push(match shown {
                    Some(shown) => {
                        format!("Rândul {row}: articolul „{shown}” nu există în Articole")
                    }
                    None => format!("Rândul {row}: lipsește codul articolului"),
                });
                continue;
            };
            let Some(quantity) = rounded(get("cantitate"), 3).filter(|q| *q > 0) else {
                problems.push(format!(
                    "Rândul {row}: cantitatea lipsește sau nu este pozitivă"
                ));
                continue;
            };
            let price = get("pret");
            let Some(price) = (match price {
                "" => Some(0),
                text => rounded(text, 4).filter(|p| *p >= 0),
            }) else {
                problems.push(format!("Rândul {row}: prețul nu este valid"));
                continue;
            };
            let Some(date) = (match get("data") {
                "" => Some(today),
                text => day_of(text),
            }) else {
                problems.push(format!("Rândul {row}: data nu este validă"));
                continue;
            };
            let activity = get("activitate");
            let known = activities
                .iter()
                .find(|g| g.code == activity || g.name.to_lowercase() == activity.to_lowercase());
            if known.is_none() && !activity.is_empty() {
                problems.push(format!("Rândul {row}: activitatea „{activity}” nu există"));
                continue;
            }
            let header = StockHeader {
                kind: StockKind::Production,
                number: String::new(),
                date,
                warehouse: Some(warehouse),
                target: None,
                item: Some(item),
                quantity: Quantity::from_units(quantity),
                price: Price::from_units(price),
                notes: String::new(),
            };
            wanted.push((row, header, known.map(|g| g.id)));
        }
        if wanted.is_empty() && problems.is_empty() {
            problems.push("Fișierul nu are niciun rând cu produse".to_owned());
        }
        let mut twins = 0;
        let mut same = tx.prepare(
            "SELECT 1 FROM stock_doc
             WHERE kind = 'production' AND item = ?1 AND date = ?2 AND quantity = ?3",
        )?;
        for (_, header, _) in &wanted {
            if same.exists(params![header.item, header.date, header.quantity])? {
                twins += 1;
            }
        }
        drop(same);
        if twins > 0 && problems.is_empty() {
            actor.confirm(format!(
                "Există deja bonuri de producție cu același produs, aceeași dată și cantitate \
                 pentru {twins} rânduri. Le adăugați încă o dată?"
            ))?;
        }
        let mut result = ProductionImport::default();
        for (row, header, activity) in &wanted {
            let made = self.put_stock_document(&tx, actor, None, header);
            let id = match made {
                Ok(id) => id,
                Err(Error::Confirm(question)) => return Err(Error::Confirm(question)),
                Err(error) => {
                    problems.push(format!("Rândul {row}: {error}"));
                    continue;
                }
            };
            let lines = self.stored_stock_lines(id)?;
            if let Some(activity) = activity {
                for line in &lines {
                    tx.execute(
                        "INSERT INTO stock_line_activity VALUES (?1, ?2)
                         ON CONFLICT (line) DO UPDATE SET activity = ?2",
                        [line.id, *activity],
                    )?;
                }
            }
            if lines.is_empty()
                && let Some(item) = header.item
            {
                let name = &catalog.item(item)?.name;
                if !result.without_recipe.contains(name) {
                    result.without_recipe.push(name.clone());
                }
            }
            result.ids.push(id);
            let number = "SELECT number FROM stock_doc WHERE id = ?1";
            result
                .numbers
                .push(tx.query_row(number, [id], |r| r.get(0))?);
            result.first = Some(result.first.map_or(header.date, |d| d.min(header.date)));
            result.last = Some(result.last.map_or(header.date, |d| d.max(header.date)));
        }
        if !problems.is_empty() {
            problems.truncate(50);
            return Err(Error::Report(problems));
        }
        let detail = format!("{} bonuri", result.ids.len());
        log(&tx, actor, "import producție", &detail)?;
        tx.commit()?;
        Ok(result)
    }
}
