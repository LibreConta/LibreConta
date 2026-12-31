//! "Situatie comenzi": the lines of the orders of a period, one row each, with what the
//! screen filters and shows.

use std::collections::HashMap;

use chrono::NaiveDate;
use serde::Serialize;

use crate::Result;
use crate::catalog::GroupCategory;
use crate::decimal::{Price, Quantity};
use crate::document::Direction;
use crate::ledger::Ledger;
use crate::money::Money;
use crate::order::OrderFilter;
use crate::partner::PartnerKind;

#[derive(Debug, Clone, Serialize)]
pub struct OrderStatusRow {
    pub order: i64,
    pub date: NaiveDate,
    pub number: String,
    pub partner: String,
    /// The agent of the partner.
    pub agent: String,
    /// The type of the article.
    pub item_type: String,
    pub name: String,
    pub code: String,
    pub unit: String,
    pub group: String,
    pub warehouse: String,
    pub quantity: Quantity,
    pub price: Price,
    pub value: Money,
    /// Of the line, or else of the order.
    pub delivery: Option<NaiveDate>,
    pub closed: Option<NaiveDate>,
    pub days_late: i64,
    /// The numbers of the invoices that took pieces of the line.
    pub invoices: String,
    pub invoiced: Quantity,
}

impl Ledger {
    pub fn order_status(
        &self,
        direction: Direction,
        from: NaiveDate,
        to: NaiveDate,
        today: NaiveDate,
    ) -> Result<Vec<OrderStatusRow>> {
        let kind = match direction {
            Direction::Out => PartnerKind::Customer,
            Direction::In => PartnerKind::Supplier,
        };
        let agents: HashMap<i64, String> =
            self.agents()?.into_iter().map(|a| (a.id, a.name)).collect();
        let agent_of: HashMap<i64, String> = self
            .partners(kind)?
            .into_iter()
            .filter_map(|p| Some((p.id, agents.get(&p.agent?)?.clone())))
            .collect();
        let items: HashMap<i64, _> = self.items()?.into_iter().map(|i| (i.id, i)).collect();
        let types: HashMap<String, String> = self
            .item_types()?
            .into_iter()
            .map(|t| (t.code, t.name))
            .collect();
        let groups: HashMap<i64, String> = self
            .groups(GroupCategory::Items)?
            .into_iter()
            .map(|g| (g.id, g.name))
            .collect();
        let warehouses: HashMap<i64, String> = self
            .warehouses()?
            .into_iter()
            .map(|w| (w.id, w.name))
            .collect();
        let mut invoices = self.conn.prepare(
            "SELECT DISTINCT d.number FROM order_link k
             JOIN document_line l ON l.id = k.line JOIN document d ON d.id = l.document
             WHERE k.order_line = ?1 ORDER BY d.date, d.id",
        )?;
        let filter = OrderFilter {
            direction: Some(direction),
            from: Some(from),
            to: Some(to),
            ..OrderFilter::default()
        };
        let mut rows = Vec::new();
        for order in self.orders(&filter, today)? {
            for line in self.order_lines(order.id)? {
                if line.tag.warehouse.is_some_and(|w| !self.sees_warehouse(w)) {
                    continue;
                }
                let article = line.input.item.and_then(|id| items.get(&id));
                let delivery = line.input.delivery.or(order.header.delivery);
                let closed = line.input.closed.or(order.header.closed);
                let numbers: Vec<String> = invoices
                    .query_map([line.id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                rows.push(OrderStatusRow {
                    order: order.id,
                    date: order.header.date,
                    number: order.header.number.clone(),
                    partner: order.partner_name.clone(),
                    agent: agent_of
                        .get(&order.header.partner)
                        .cloned()
                        .unwrap_or_default(),
                    item_type: line
                        .input
                        .item_type
                        .as_ref()
                        .or_else(|| article.map(|a| &a.item_type))
                        .and_then(|code| types.get(code))
                        .cloned()
                        .unwrap_or_default(),
                    code: line.code,
                    group: article
                        .and_then(|a| groups.get(&a.group?))
                        .cloned()
                        .unwrap_or_default(),
                    warehouse: line
                        .tag
                        .warehouse
                        .and_then(|w| warehouses.get(&w))
                        .cloned()
                        .unwrap_or_default(),
                    name: line.input.name,
                    unit: line.input.unit,
                    quantity: line.input.quantity,
                    price: line.input.price,
                    value: line.value,
                    delivery,
                    closed,
                    days_late: delivery
                        .map_or(0, |d| (closed.unwrap_or(today) - d).num_days().max(0)),
                    invoices: numbers.join(", "),
                    invoiced: line.invoiced,
                });
            }
        }
        Ok(rows)
    }
}
