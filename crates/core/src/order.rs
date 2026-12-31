//! Orders from customers and to suppliers, their consumptions by recipe, and the invoices
//! made from them.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::currency::{currency_code, in_lei};
use crate::decimal::{Percent, Price, Quantity};
use crate::document::{Direction, Document, DocumentHeader, NewLine};
use crate::fx::Zone;
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::stock::unit_price;
use crate::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderHeader {
    pub direction: Direction,
    /// The next of its direction when empty.
    #[serde(default)]
    pub number: String,
    pub date: NaiveDate,
    #[serde(default)]
    pub delivery: Option<NaiveDate>,
    #[serde(default)]
    pub closed: Option<NaiveDate>,
    pub partner: i64,
    /// Empty for lei.
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OrderLineInput {
    pub item_type: Option<String>,
    pub item: Option<i64>,
    pub name: String,
    pub unit: String,
    pub rate: Option<Percent>,
    pub quantity: Quantity,
    pub price: Price,
    pub delivery: Option<NaiveDate>,
    pub closed: Option<NaiveDate>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Order {
    pub id: i64,
    #[serde(flatten)]
    pub header: OrderHeader,
    pub partner_name: String,
    pub partner_code: String,
    /// How many lines of consumption the order has, and what they cost at the last price of
    /// receipt of each article.
    pub consumptions: usize,
    pub consumption_value: Money,
    pub value: Money,
    pub vat: Money,
    pub total: Money,
    /// The value without VAT not yet invoiced.
    pub uninvoiced: Money,
    pub days_late: i64,
}

/// What a line of an order file says beyond what it orders.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct OrderLineTag {
    pub warehouse: Option<i64>,
    pub activity: Option<i64>,
    pub notes: String,
    /// For a warehouse kept at sale price, on an order to a supplier.
    pub sale_price: Option<Price>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OrderLine {
    pub id: i64,
    #[serde(flatten)]
    pub input: OrderLineInput,
    #[serde(flatten)]
    pub tag: OrderLineTag,
    /// The code of the article; empty for a free line.
    pub code: String,
    pub value: Money,
    pub vat: Money,
    pub total: Money,
    pub invoiced: Quantity,
}

#[derive(Debug, Clone, Serialize)]
pub struct OrderConsumption {
    pub id: i64,
    /// The order line whose recipe gave it, or nothing when typed.
    pub line: Option<i64>,
    pub item: i64,
    pub name: String,
    pub unit: String,
    pub quantity: Quantity,
}

#[derive(Debug, Clone, Serialize)]
pub struct OrderView {
    #[serde(flatten)]
    pub order: Order,
    pub lines: Vec<OrderLine>,
    pub consumptions: Vec<OrderConsumption>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OrderFilter {
    pub direction: Option<Direction>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub partner: Option<i64>,
    /// Still open, or closed.
    pub open: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OrderPick {
    pub order_line: i64,
    pub quantity: Quantity,
    /// Needed for a stocked article.
    #[serde(default)]
    pub warehouse: Option<i64>,
}

fn header_from_row(row: &Row<'_>) -> rusqlite::Result<(i64, OrderHeader, String)> {
    Ok((
        row.get("id")?,
        OrderHeader {
            direction: row.get("direction")?,
            number: row.get("number")?,
            date: row.get("date")?,
            delivery: row.get("delivery")?,
            closed: row.get("closed")?,
            partner: row.get("partner")?,
            currency: row.get("currency")?,
            notes: row.get("notes")?,
        },
        row.get("partner_name")?,
    ))
}

const ORDERS: &str = "SELECT o.*, p.name AS partner_name FROM trade_order o
    JOIN partner p ON p.id = o.partner";

impl Ledger {
    pub(crate) fn order_lines(&self, order: i64) -> Result<Vec<OrderLine>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT o.*, (SELECT coalesce(sum(l.quantity), 0) FROM order_link k
                 JOIN document_line l ON l.id = k.line WHERE k.order_line = o.id) AS invoiced,
                 t.warehouse, t.activity, t.notes, t.sale_price,
                 coalesce(i.code, '') AS code
             FROM order_line o LEFT JOIN order_line_tag t ON t.line = o.id
             LEFT JOIN item i ON i.id = o.item
             WHERE o.trade_order = ?1 ORDER BY o.id",
        )?;
        let rows = statement.query_map([order], |r| {
            Ok((
                r.get::<_, i64>("id")?,
                OrderLineInput {
                    item_type: r.get("item_type")?,
                    item: r.get("item")?,
                    name: r.get("name")?,
                    unit: r.get("unit")?,
                    rate: Some(r.get("rate")?),
                    quantity: r.get("quantity")?,
                    price: r.get("price")?,
                    delivery: r.get("delivery")?,
                    closed: r.get("closed")?,
                },
                r.get::<_, Quantity>("invoiced")?,
                OrderLineTag {
                    warehouse: r.get("warehouse")?,
                    activity: r.get("activity")?,
                    notes: r.get::<_, Option<String>>("notes")?.unwrap_or_default(),
                    sale_price: r.get("sale_price")?,
                },
                r.get::<_, String>("code")?,
            ))
        })?;
        rows.map(|row| {
            let (id, input, invoiced, tag, code) = row?;
            let value = input.quantity.times(input.price)?;
            let vat = value.scaled(input.rate.unwrap_or_default().units(), 10_000)?;
            Ok(OrderLine {
                id,
                input,
                tag,
                code,
                value,
                vat,
                total: value + vat,
                invoiced,
            })
        })
        .collect()
    }

    fn order_of(
        &self,
        id: i64,
        header: OrderHeader,
        partner_name: String,
        lines: &[OrderLine],
        costs: &BTreeMap<i64, Price>,
        today: NaiveDate,
    ) -> Result<Order> {
        let value: Money = lines.iter().map(|l| l.value).sum();
        let vat: Money = lines.iter().map(|l| l.vat).sum();
        let mut uninvoiced = Money::ZERO;
        for line in lines {
            let whole = line.input.quantity.units();
            let left = (whole - line.invoiced.units()).max(0);
            uninvoiced += line.value.scaled(left, whole)?;
        }
        let days_late = header.delivery.map_or(0, |delivery| {
            (header.closed.unwrap_or(today) - delivery)
                .num_days()
                .max(0)
        });
        let partner_code = self.conn.query_row(
            "SELECT code FROM partner WHERE id = ?1",
            [header.partner],
            |r| r.get(0),
        )?;
        let mut statement = self.conn.prepare_cached(
            "SELECT item, quantity FROM order_consumption WHERE trade_order = ?1",
        )?;
        let consumed: Vec<(i64, Quantity)> = statement
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut consumption_value = Money::ZERO;
        for &(item, quantity) in &consumed {
            consumption_value += quantity.times(costs.get(&item).copied().unwrap_or_default())?;
        }
        Ok(Order {
            id,
            header,
            partner_name,
            partner_code,
            consumptions: consumed.len(),
            consumption_value,
            value,
            vat,
            total: value + vat,
            uninvoiced,
            days_late,
        })
    }

    /// The prices of the consumed articles, worked out only when an order consumes something.
    fn consumption_costs(&self) -> Result<BTreeMap<i64, Price>> {
        let consumed: bool =
            self.conn
                .query_row("SELECT EXISTS (SELECT 1 FROM order_consumption)", [], |r| {
                    r.get(0)
                })?;
        if consumed {
            self.last_costs()
        } else {
            Ok(BTreeMap::new())
        }
    }

    pub fn orders(&self, filter: &OrderFilter, today: NaiveDate) -> Result<Vec<Order>> {
        let mut statement = self
            .conn
            .prepare(&format!("{ORDERS} ORDER BY o.date, o.id"))?;
        let heads: Vec<(i64, OrderHeader, String)> = statement
            .query_map([], header_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        let costs = self.consumption_costs()?;
        let mut orders = Vec::new();
        for (id, header, partner_name) in heads {
            let wanted = filter.direction.is_none_or(|d| d == header.direction)
                && filter.from.is_none_or(|from| header.date >= from)
                && filter.to.is_none_or(|to| header.date <= to)
                && filter.partner.is_none_or(|p| p == header.partner)
                && filter
                    .open
                    .is_none_or(|open| open == header.closed.is_none());
            if wanted {
                let lines = self.order_lines(id)?;
                orders.push(self.order_of(id, header, partner_name, &lines, &costs, today)?);
            }
        }
        Ok(orders)
    }

    fn order_head(&self, id: i64) -> Result<(i64, OrderHeader, String)> {
        self.conn
            .query_row(&format!("{ORDERS} WHERE o.id = ?1"), [id], header_from_row)
            .optional()?
            .ok_or(Error::UnknownRecord("Comanda"))
    }

    pub fn order(&self, id: i64, today: NaiveDate) -> Result<OrderView> {
        let (id, header, partner_name) = self.order_head(id)?;
        let lines = self.order_lines(id)?;
        let mut statement = self.conn.prepare(
            "SELECT c.id, c.line, c.item, i.name, i.unit, c.quantity FROM order_consumption c
             JOIN item i ON i.id = c.item WHERE c.trade_order = ?1 ORDER BY c.id",
        )?;
        let consumptions = statement
            .query_map([id], |r| {
                Ok(OrderConsumption {
                    id: r.get(0)?,
                    line: r.get(1)?,
                    item: r.get(2)?,
                    name: r.get(3)?,
                    unit: r.get(4)?,
                    quantity: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(OrderView {
            order: self.order_of(
                id,
                header,
                partner_name,
                &lines,
                &self.consumption_costs()?,
                today,
            )?,
            lines,
            consumptions,
        })
    }

    /// Adds an order when `id` is empty, or else changes that one.
    pub fn save_order(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        header: &OrderHeader,
    ) -> Result<i64> {
        let tx = self.write()?;
        let id = self.put_order(&tx, actor, id, header)?;
        tx.commit()?;
        Ok(id)
    }

    /// `save_order` inside a transaction of the caller.
    pub(crate) fn put_order(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        id: Option<i64>,
        header: &OrderHeader,
    ) -> Result<i64> {
        self.party(header.direction, header.partner)?;
        let currency = if header.currency.trim().is_empty() {
            String::new()
        } else {
            currency_code(&header.currency)?
        };
        if let Some(id) = id {
            let old = self.order_head(id)?.1;
            if old.direction != header.direction {
                return Err(Error::UnknownRecord("Comanda"));
            }
            if old.partner != header.partner && header.direction == Direction::Out {
                let lines = self.order_lines(id)?;
                let priced = lines.iter().map(|l| (l.input.item, l.input.price));
                self.require_prices_of(header.partner, header.date, priced)?;
            }
        }
        let mut number = header.number.trim().to_owned();
        if number.is_empty() {
            let next: i64 = tx.query_row(
                "SELECT coalesce(max(CAST(number AS INTEGER)), 0) + 1 FROM trade_order
                 WHERE direction = ?1 AND length(number) <= 18 AND number NOT GLOB '*[^0-9]*'",
                [header.direction.code()],
                |r| r.get(0),
            )?;
            number = next.to_string();
        }
        tx.execute(
            "INSERT INTO trade_order (id, direction, number, date, delivery, closed, partner,
                 currency, notes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (id) DO UPDATE SET (number, date, delivery, closed, partner, currency,
                 notes) = (?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                header.direction.code(),
                number,
                header.date,
                header.delivery,
                header.closed,
                header.partner,
                currency,
                header.notes
            ],
        )?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(tx, actor, "salvare comandă", &number)?;
        Ok(id)
    }

    fn require_uninvoiced(&self, order: i64) -> Result<()> {
        let used = "SELECT 1 FROM order_link k JOIN order_line o ON o.id = k.order_line
                    WHERE o.trade_order = ?1";
        if self.conn.prepare(used)?.exists([order])? {
            return Err(Error::Refused(
                "Comanda are linii facturate și nu poate fi ștearsă",
            ));
        }
        Ok(())
    }

    pub fn delete_order(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let number = self.order_head(id)?.1.number;
        self.require_uninvoiced(id)?;
        tx.execute("DELETE FROM trade_order WHERE id = ?1", [id])?;
        log(&tx, actor, "ștergere comandă", &number)?;
        tx.commit()?;
        Ok(())
    }

    /// The consumption that the recipe of an ordered product asks for.
    fn recipe_consumption(&self, tx: &Transaction<'_>, order: i64, line: i64) -> Result<()> {
        tx.execute("DELETE FROM order_consumption WHERE line = ?1", [line])?;
        let (item, quantity): (Option<i64>, Quantity) = tx.query_row(
            "SELECT item, quantity FROM order_line WHERE id = ?1",
            [line],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let Some(item) = item else { return Ok(()) };
        if self.order_head(order)?.1.direction != Direction::Out {
            return Ok(());
        }
        for (component, needed, _) in self.recipe_needs(item, quantity)? {
            if needed.units() > 0 {
                tx.execute(
                    "INSERT INTO order_consumption (trade_order, line, item, quantity)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![order, line, component, needed],
                )?;
            }
        }
        Ok(())
    }

    pub fn save_order_line(
        &mut self,
        actor: &Actor,
        order: i64,
        id: Option<i64>,
        new: &OrderLineInput,
    ) -> Result<i64> {
        let tx = self.write()?;
        let id = self.put_order_line(&tx, actor, order, id, new)?;
        tx.commit()?;
        Ok(id)
    }

    /// `save_order_line` inside a transaction of the caller.
    pub(crate) fn put_order_line(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        order: i64,
        id: Option<i64>,
        new: &OrderLineInput,
    ) -> Result<i64> {
        let number = self.order_head(order)?.1.number;
        if new.quantity.units() <= 0 || new.quantity.units() > 1_000_000_000_000 {
            return Err(Error::OutOfRange("Cantitate"));
        }
        if new.price.is_negative() {
            return Err(Error::OutOfRange("Preț"));
        }
        new.quantity.times(new.price)?;
        let mut line = new.clone();
        if let Some(item) = new.item {
            let article = self.item(item)?;
            line.item_type = Some(article.item_type);
            line.name = article.name;
            line.unit = article.unit;
            line.rate = line.rate.or(article.vat);
        } else {
            line.item_type = None;
        }
        if line.name.trim().is_empty() {
            return Err(Error::MissingField("Denumire"));
        }
        let rate = line.rate.map_or_else(|| self.default_vat(), Ok)?;
        crate::catalog::check_vat(rate)?;
        if let Some(id) = id {
            let sql = "SELECT 1 FROM order_line WHERE id = ?1 AND trade_order = ?2";
            if !tx.prepare(sql)?.exists([id, order])? {
                return Err(Error::UnknownRecord("Linia"));
            }
        }
        // An order becomes an invoice with its prices, so they are checked here.
        let header = self.order_head(order)?.1;
        if let Some(item) = line.item
            && header.direction == Direction::Out
        {
            let sql = "SELECT 1 FROM order_line WHERE id = ?1 AND item = ?2 AND price = ?3";
            if !tx.prepare(sql)?.exists(params![id, item, line.price])? {
                self.require_proposed_price(item, header.partner, line.price, header.date)?;
            }
        }
        let same = "SELECT 1 FROM order_line WHERE id = ?1 AND item IS ?2 AND quantity = ?3";
        let unchanged = tx
            .prepare(same)?
            .exists(params![id, line.item, line.quantity])?;
        tx.execute(
            "INSERT INTO order_line (id, trade_order, item_type, item, name, unit, rate,
                 quantity, price, delivery, closed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT (id) DO UPDATE SET (item_type, item, name, unit, rate, quantity, price,
                 delivery, closed) = (?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                id,
                order,
                line.item_type,
                line.item,
                line.name.trim(),
                line.unit.trim().to_uppercase(),
                rate,
                line.quantity,
                line.price,
                line.delivery,
                line.closed
            ],
        )?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        // As the consumption can be changed by hand, the recipe writes it again only for
        // another article or quantity.
        if !unchanged {
            self.recipe_consumption(tx, order, id)?;
        }
        log(tx, actor, "salvare linie de comandă", &number)?;
        Ok(id)
    }

    /// Keeps what a file says beyond the order line itself.
    pub(crate) fn tag_order_line(&self, line: i64, tag: &OrderLineTag) -> Result<()> {
        if *tag == OrderLineTag::default() {
            return Ok(());
        }
        self.conn.execute(
            "INSERT OR REPLACE INTO order_line_tag VALUES (?1, ?2, ?3, ?4, ?5)",
            params![line, tag.warehouse, tag.activity, tag.notes, tag.sale_price],
        )?;
        Ok(())
    }

    pub fn delete_order_line(&mut self, actor: &Actor, order: i64, id: i64) -> Result<()> {
        let tx = self.write()?;
        let number = self.order_head(order)?.1.number;
        let used = "SELECT 1 FROM order_link WHERE order_line = ?1";
        if tx.prepare(used)?.exists([id])? {
            return Err(Error::Refused("Linia este facturată"));
        }
        tx.execute(
            "DELETE FROM order_line WHERE id = ?1 AND trade_order = ?2",
            [id, order],
        )?;
        log(&tx, actor, "ștergere linie de comandă", &number)?;
        tx.commit()?;
        Ok(())
    }

    /// A consumption typed by hand, for products without a recipe.
    pub fn add_order_consumption(
        &mut self,
        actor: &Actor,
        order: i64,
        item: i64,
        quantity: Quantity,
    ) -> Result<()> {
        let tx = self.write()?;
        let number = self.order_head(order)?.1.number;
        self.catalog()?.item(item)?;
        if quantity.units() <= 0 {
            return Err(Error::OutOfRange("Cantitate"));
        }
        tx.execute(
            "INSERT INTO order_consumption (trade_order, item, quantity) VALUES (?1, ?2, ?3)",
            params![order, item, quantity],
        )?;
        log(&tx, actor, "consum pe comandă", &number)?;
        tx.commit()?;
        Ok(())
    }

    pub fn change_order_consumption(
        &mut self,
        actor: &Actor,
        order: i64,
        id: i64,
        item: i64,
        quantity: Quantity,
    ) -> Result<()> {
        let tx = self.write()?;
        let number = self.order_head(order)?.1.number;
        self.catalog()?.item(item)?;
        if quantity.units() <= 0 {
            return Err(Error::OutOfRange("Cantitate"));
        }
        let changed = tx.execute(
            "UPDATE order_consumption SET item = ?3, quantity = ?4
             WHERE id = ?1 AND trade_order = ?2",
            params![id, order, item, quantity],
        )?;
        if changed == 0 {
            return Err(Error::UnknownRecord("Consumul"));
        }
        log(&tx, actor, "modificare consum pe comandă", &number)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_order_consumption(&mut self, actor: &Actor, order: i64, id: i64) -> Result<()> {
        let tx = self.write()?;
        tx.execute(
            "DELETE FROM order_consumption WHERE id = ?1 AND trade_order = ?2",
            [id, order],
        )?;
        log(&tx, actor, "ștergere consum pe comandă", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// The order lines of the partner that an unvalidated document can still take.
    pub fn open_order_lines(&self, document: i64) -> Result<Vec<(Order, OrderLine)>> {
        let found = self.document(document)?;
        let currency = self.currency_of(document)?.unwrap_or_default();
        let filter = OrderFilter {
            direction: Some(found.header.direction),
            partner: Some(found.header.partner),
            open: Some(true),
            ..OrderFilter::default()
        };
        let mut open = Vec::new();
        for order in self.orders(&filter, found.header.date)? {
            if order.header.currency != currency {
                continue;
            }
            for line in self.order_lines(order.id)? {
                if line.input.closed.is_none() && line.invoiced < line.input.quantity {
                    open.push((order.clone(), line));
                }
            }
        }
        Ok(open)
    }

    fn order_invoice_line(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        line: &OrderLine,
        quantity: Quantity,
        warehouse: Option<i64>,
        price: Price,
    ) -> Result<i64> {
        let input = &line.input;
        let account = if input.item.is_some() {
            None
        } else {
            // A free line takes a usual account, which the user can change.
            Some(
                match document.header.direction {
                    Direction::In => "628",
                    Direction::Out => "704",
                }
                .parse()?,
            )
        };
        let new = NewLine {
            item_type: input.item_type.clone(),
            item: input.item,
            warehouse,
            name: input.name.clone(),
            unit: input.unit.clone(),
            rate: input.rate,
            quantity,
            price,
            account,
            notes: line.tag.notes.clone(),
            sale_price: line
                .tag
                .sale_price
                .filter(|_| document.header.direction == Direction::In),
            ..NewLine::default()
        };
        let id = self.add_line(tx, document, &new, false)?;
        if let Some(activity) = line.tag.activity {
            tx.execute(
                "INSERT OR REPLACE INTO line_activity VALUES (?1, ?2)",
                [id, activity],
            )?;
        }
        tx.execute(
            "INSERT INTO order_link (line, order_line) VALUES (?1, ?2)",
            [id, line.id],
        )?;
        Ok(id)
    }

    /// Copies order lines into an unvalidated document of the same partner.
    pub fn take_from_orders(
        &mut self,
        actor: &Actor,
        document: i64,
        picks: &[OrderPick],
    ) -> Result<usize> {
        let tx = self.write()?;
        let found = self.document(document)?;
        self.open_document(actor, &found)?;
        let open = self.open_order_lines(document)?;
        let mut added = 0;
        for pick in picks.iter().filter(|p| p.quantity != Quantity::ZERO) {
            let Some((_, line)) = open.iter().find(|(_, l)| l.id == pick.order_line) else {
                return Err(Error::Refused("Linia de comandă nu poate fi preluată"));
            };
            let left = line.input.quantity.units() - line.invoiced.units();
            if pick.quantity.units() < 0 || pick.quantity.units() > left {
                return Err(Error::OutOfRange("Cantitate"));
            }
            let price = line.input.price;
            let warehouse = pick.warehouse.or(line.tag.warehouse);
            let id = self.order_invoice_line(&tx, &found, line, pick.quantity, warehouse, price)?;
            self.follow_packaging_of(&tx, actor, document, id)?;
            added += 1;
        }
        log(&tx, actor, "asociere comenzi", &found.header.number)?;
        tx.commit()?;
        Ok(added)
    }

    /// Makes the sale of everything not yet invoiced of a customer order. A currency order
    /// of a foreign customer gives a sale in that currency, of a Romanian one a sale in
    /// lei.
    pub fn invoice_order(
        &mut self,
        actor: &Actor,
        order: i64,
        date: NaiveDate,
        warehouse: Option<i64>,
    ) -> Result<Document> {
        let tx = self.write()?;
        let (_, header, _) = self.order_head(order)?;
        if header.direction != Direction::Out {
            return Err(Error::Refused(
                "Factura se generează din comenzile de la clienți",
            ));
        }
        self.check_date(actor, date)?;
        let lines: Vec<OrderLine> = self
            .order_lines(order)?
            .into_iter()
            .filter(|l| l.input.closed.is_none() && l.invoiced < l.input.quantity)
            .collect();
        if lines.is_empty() {
            return Err(Error::Refused("Comanda nu mai are nimic de facturat"));
        }
        let rate = if header.currency.is_empty() {
            None
        } else {
            Some(self.rate_or_stored(None, &header.currency, date)?)
        };
        let in_currency = rate.is_some() && self.zone_of_partner(header.partner)? != Zone::Domestic;
        let new = DocumentHeader {
            direction: Direction::Out,
            kind: String::new(),
            number: String::new(),
            partner: header.partner,
            // A sale in currency to another country has no cash VAT.
            cash_vat: !in_currency && self.partner_defaults(header.partner, date)?.cash_vat,
            date,
            due: None,
            spv_id: String::new(),
            document_date: None,
            notes: String::new(),
            agent: None,
        };
        self.usable_partner(Some(actor), header.partner)?;
        let id = self.put_document(&tx, actor, None, &new, in_currency)?;
        if let Some(rate) = rate.filter(|_| in_currency) {
            tx.execute(
                "INSERT INTO document_fx (document, currency, rate, reception_rate)
                 VALUES (?1, ?2, ?3, ?3)",
                params![id, header.currency, rate],
            )?;
        }
        let document = self.document(id)?;
        for line in &lines {
            let left = Quantity::from_units(line.input.quantity.units() - line.invoiced.units());
            let price = match rate {
                // A Romanian customer is invoiced in lei at the rate of the day.
                Some(rate) if !in_currency => {
                    let value = in_lei(left.times(line.input.price)?, rate)?;
                    unit_price(value, left)
                }
                _ => line.input.price,
            };
            // The warehouse that the line itself names wins over the one for the whole invoice.
            let warehouse = line
                .tag
                .warehouse
                .or(warehouse)
                .filter(|_| line.input.item.is_some());
            let id = self.order_invoice_line(&tx, &document, line, left, warehouse, price)?;
            self.follow_packaging_of(&tx, actor, document.id, id)?;
        }
        // As the reference program, the order and its lines are closed on the day of the invoice.
        tx.execute(
            "UPDATE trade_order SET closed = ?2 WHERE id = ?1 AND closed IS NULL",
            params![order, date],
        )?;
        tx.execute(
            "UPDATE order_line SET closed = ?2 WHERE trade_order = ?1 AND closed IS NULL",
            params![order, date],
        )?;
        log(&tx, actor, "factură din comandă", &header.number)?;
        tx.commit()?;
        self.document(id)
    }
}
