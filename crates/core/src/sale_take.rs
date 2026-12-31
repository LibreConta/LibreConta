//! The pieces that a validated sale took, kept so that its cost stays: a receipt of an earlier
//! day that is typed later is for the sales after it, and so is another method of discharge.
//!
//! What goes out before such a sale leaves it its pieces. When a month is booked, what the
//! sales after it hold is written down, because its costs stay as they were booked whatever
//! these sales become.

use std::collections::{HashMap, VecDeque};

use chrono::NaiveDate;

use rusqlite::{Row, Transaction, params};

use crate::Result;
use crate::closing::Step;
use crate::ledger::Ledger;
use crate::period::Month;
use crate::stock::{Book, LotKey, Movement, Origin, Source, Value};

/// Pieces of one lot that a sale line took, and their value then.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Kept {
    pub key: LotKey,
    /// In thousandths.
    pub quantity: i64,
    pub value: Value,
}

/// What a validated sale line took.
#[derive(Debug, Clone, Default)]
pub(crate) struct KeptSale {
    /// In the order in which the pieces were taken.
    pub parts: Vec<Kept>,
    /// The value that no pieces had, when the line took the last of them.
    pub leftover: Value,
}

/// Pieces that the sales after a month held when it was booked.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Held {
    pub warehouse: i64,
    pub item: i64,
    pub key: LotKey,
    pub quantity: i64,
}

/// A month whose stock step is booked.
#[derive(Debug)]
pub(crate) struct Booked {
    pub last: NaiveDate,
    pub held: Vec<Held>,
}

impl Ledger {
    /// By sale line.
    pub(crate) fn kept_takes(&self) -> Result<HashMap<i64, KeptSale>> {
        let mut statement = self.conn.prepare(
            "SELECT line, receipt, arrival, lot, quantity, cost, markup, vat FROM sale_take
             ORDER BY line, place",
        )?;
        let mut rows = statement.query([])?;
        let mut kept: HashMap<i64, KeptSale> = HashMap::new();
        while let Some(row) = rows.next()? {
            kept.entry(row.get(0)?).or_default().parts.push(Kept {
                key: key_of(row, 1)?,
                quantity: row.get(4)?,
                value: value_of(row, 5)?,
            });
        }
        let mut statement = self
            .conn
            .prepare("SELECT line, cost, markup, vat FROM sale_leftover")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            kept.entry(row.get(0)?).or_default().leftover = value_of(row, 1)?;
        }
        Ok(kept)
    }

    /// The months whose stock step is booked, in their order.
    pub(crate) fn booked_months(&self) -> Result<VecDeque<Booked>> {
        let mut statement = self.conn.prepare(
            "SELECT s.month, h.receipt, h.arrival, h.lot, h.warehouse, h.item, h.quantity
             FROM closing_step s LEFT JOIN booked_hold h ON h.step = s.id
             WHERE s.step = ?1 ORDER BY s.month",
        )?;
        let mut rows = statement.query([Step::Stock.code()])?;
        let mut booked: VecDeque<Booked> = VecDeque::new();
        while let Some(row) = rows.next()? {
            let last = row.get::<_, String>(0)?.parse::<Month>()?.last_day();
            if booked.back().is_none_or(|b| b.last != last) {
                let held = Vec::new();
                booked.push_back(Booked { last, held });
            }
            if let (Some(month), Some(quantity)) = (booked.back_mut(), row.get(6)?) {
                month.held.push(Held {
                    warehouse: row.get(4)?,
                    item: row.get(5)?,
                    key: key_of(row, 1)?,
                    quantity,
                });
            }
        }
        Ok(booked)
    }

    /// Writes down what the sales after a month hold, when its stock step is booked. The rows
    /// go with the step.
    pub(crate) fn keep_holds(&self, tx: &Transaction<'_>, month: Month) -> Result<()> {
        tx.execute(
            "INSERT INTO booked_hold
             SELECT s.id, l.warehouse, l.item, t.receipt, t.arrival, t.lot, sum(t.quantity)
             FROM closing_step s, sale_take t JOIN document_line l ON l.id = t.line
                 JOIN document d ON d.id = l.document
             WHERE s.month = ?1 AND s.step = ?2 AND d.date > ?3 AND t.arrival <> ''
             GROUP BY l.warehouse, l.item, t.receipt, t.arrival, t.lot",
            params![month.to_string(), Step::Stock.code(), month.last_day()],
        )?;
        Ok(())
    }

    /// Keeps what the sales among `documents` take in `book`, when they are validated.
    pub(crate) fn keep_takes(
        &self,
        tx: &Transaction<'_>,
        book: &Book,
        documents: &[i64],
    ) -> Result<()> {
        let mut insert = tx.prepare(
            "INSERT OR REPLACE INTO sale_take VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?;
        let sold = book
            .movements
            .iter()
            .filter(|m| m.source == Source::Sale && documents.contains(&m.document));
        for movement in sold {
            self.keep_leftover(tx, movement)?;
            let taken = movement.from.iter().filter(|t| t.quantity.units() > 0);
            for (place, part) in (0_i64..).zip(taken) {
                insert.execute(params![
                    movement.line,
                    place,
                    part.origin.map(Origin::key).unwrap_or_default(),
                    part.tag,
                    part.quantity.units(),
                    part.value.cost,
                    part.value.markup,
                    part.value.vat,
                    part.arrival.map(Origin::key).unwrap_or_default(),
                ])?;
            }
        }
        Ok(())
    }

    /// Of a sale that took the last pieces: what they cost above their own value.
    fn keep_leftover(&self, tx: &Transaction<'_>, sale: &Movement) -> Result<()> {
        let pieces: i64 = sale.from.iter().map(|t| t.quantity.units()).sum();
        let own = sale
            .from
            .iter()
            .fold(Value::default(), |sum, t| sum + t.value);
        let leftover = -sale.value - own;
        // Pieces that were missing have a price of their own.
        if pieces + sale.quantity.units() == 0 && leftover != Value::default() {
            tx.execute(
                "INSERT OR REPLACE INTO sale_leftover VALUES (?1, ?2, ?3, ?4)",
                params![sale.line, leftover.cost, leftover.markup, leftover.vat],
            )?;
        }
        Ok(())
    }

    /// Forgets what the sales of a document took, when it is devalidated.
    pub(crate) fn forget_takes(&self, tx: &Transaction<'_>, document: i64) -> Result<()> {
        for table in ["sale_take", "sale_leftover"] {
            let sql = format!(
                "DELETE FROM {table} WHERE line IN
                     (SELECT id FROM document_line WHERE document = ?1)"
            );
            tx.execute(&sql, [document])?;
        }
        Ok(())
    }
}

/// The columns cost, markup and vat of a row, from `at` on.
fn value_of(row: &Row<'_>, at: usize) -> Result<Value> {
    Ok(Value {
        cost: row.get(at)?,
        markup: row.get(at + 1)?,
        vat: row.get(at + 2)?,
    })
}

/// The columns receipt, arrival and lot of a row, from `at` on.
fn key_of(row: &Row<'_>, at: usize) -> Result<LotKey> {
    let origin = |at| row.get::<_, String>(at).map(|text| Origin::parse(&text));
    Ok(LotKey {
        receipt: origin(at)?,
        arrival: origin(at + 1)?,
        lot: row.get(at + 2)?,
    })
}
