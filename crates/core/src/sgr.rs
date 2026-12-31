//! The deposit-return system (SGR, HG 1074/2021): packaging items, the deposit line that
//! follows an item line, and the report of packaging received and issued.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::decimal::{Percent, Price, Quantity};
use crate::document::{Line, NewLine};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::{Error, Result};

/// The item type of packaging in the program.
pub const PACKAGING_TYPE: &str = "GR";
/// The account of the deposits.
pub(crate) const DEPOSIT_ACCOUNT: &str = "461.SGR";
/// HG 1074/2021: 0.50 lei for each container.
pub const DEPOSIT: Price = Price::from_units(5_000);

/// A packaging item or a sellable item with its packaging.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SgrItem {
    pub item: i64,
    pub code: String,
    pub name: String,
    /// Millilitres of a packaging item.
    pub volume: Option<u32>,
    /// `plastic`, `metal` or `glass`, for a packaging item.
    pub material: String,
    /// The packaging in which a sellable item comes.
    pub packaging: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Packaging {
    pub item: i64,
    pub code: String,
    pub name: String,
    pub material: String,
    pub volume: u32,
    /// What was in hand before the interval.
    pub opening: Quantity,
    pub received: Quantity,
    pub issued: Quantity,
    pub closing: Quantity,
    pub unit: String,
    /// The weight of one piece, as the article has it.
    pub weight: Quantity,
    /// The deposit of one piece.
    pub price: Price,
    pub opening_value: Money,
    pub received_value: Money,
    pub issued_value: Money,
    pub closing_value: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Movement {
    pub item: i64,
    pub date: NaiveDate,
    pub document: String,
    pub partner: String,
    pub received: Quantity,
    pub issued: Quantity,
    pub value: Money,
    pub code: String,
    pub warehouse: String,
    pub price: Price,
    pub received_value: Money,
    pub issued_value: Money,
}

/// The sums of one day and packaging.
#[derive(Debug, Clone, Serialize)]
pub struct Day {
    pub date: NaiveDate,
    pub item: i64,
    pub received: Quantity,
    pub issued: Quantity,
}

#[derive(Debug, Clone, Serialize)]
pub struct PackagingReport {
    pub packaging: Vec<Packaging>,
    pub movements: Vec<Movement>,
    pub days: Vec<Day>,
}

fn add(a: Quantity, b: Quantity) -> Quantity {
    Quantity::from_units(a.units().saturating_add(b.units()))
}

impl Ledger {
    /// Every item with its SGR data.
    pub fn sgr_items(&self) -> Result<Vec<SgrItem>> {
        let mut statement = self.conn.prepare(
            "SELECT i.id, i.code, i.name, p.volume, coalesce(p.material, ''), l.packaging,
                 i.item_type
             FROM item i LEFT JOIN sgr_packaging p ON p.item = i.id
             LEFT JOIN sgr_link l ON l.item = i.id ORDER BY i.code",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(SgrItem {
                item: r.get(0)?,
                code: r.get(1)?,
                name: r.get(2)?,
                volume: r.get(3)?,
                material: r.get(4)?,
                packaging: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Saves the volume and material of a packaging item, or the packaging of another item.
    pub fn save_sgr_item(&mut self, actor: &Actor, data: &SgrItem) -> Result<()> {
        let tx = self.write()?;
        let item = self
            .items()?
            .into_iter()
            .find(|i| i.id == data.item)
            .ok_or(Error::UnknownRecord("Articolul"))?;
        if item.item_type == PACKAGING_TYPE {
            let volume =
                data.volume
                    .filter(|v| (100..=3_000).contains(v))
                    .ok_or(Error::Refused(
                        "Volumul unui ambalaj SGR este între 100 și 3000 ml",
                    ))?;
            if !["plastic", "metal", "glass"].contains(&data.material.as_str()) {
                return Err(Error::MissingField("Material"));
            }
            tx.execute(
                "INSERT INTO sgr_packaging VALUES (?1, ?2, ?3)
                 ON CONFLICT (item) DO UPDATE SET (volume, material) = (?2, ?3)",
                params![item.id, volume, data.material],
            )?;
        } else {
            tx.execute("DELETE FROM sgr_link WHERE item = ?1", [item.id])?;
            if let Some(packaging) = data.packaging {
                let sql = "SELECT 1 FROM sgr_packaging WHERE item = ?1";
                if !tx.prepare(sql)?.exists([packaging])? {
                    return Err(Error::Refused(
                        "Completați mai întâi volumul și materialul ambalajului",
                    ));
                }
                tx.execute(
                    "INSERT INTO sgr_link VALUES (?1, ?2)",
                    params![item.id, packaging],
                )?;
            }
        }
        log(&tx, actor, "ambalaj SGR", &item.name)?;
        tx.commit()?;
        Ok(())
    }

    /// The lines of a document that were typed, without the deposits added for them.
    pub(crate) fn lines_without_deposits(&self, document: i64) -> Result<Vec<Line>> {
        let mut deposit = self
            .conn
            .prepare_cached("SELECT 1 FROM sgr_line WHERE line = ?1")?;
        let mut lines = self.lines(document)?;
        let mut added = Vec::new();
        for line in &lines {
            if deposit.exists([line.id])? {
                added.push(line.id);
            }
        }
        lines.retain(|l| !added.contains(&l.id));
        Ok(lines)
    }

    /// Deletes the deposit line that was added for a line.
    pub(crate) fn drop_packaging(&self, tx: &Transaction<'_>, source: i64) -> Result<()> {
        tx.execute(
            "DELETE FROM document_line WHERE id IN (SELECT line FROM sgr_line WHERE source = ?1)",
            [source],
        )?;
        Ok(())
    }

    /// Adds, changes or removes the deposit line of a line that was just saved: one deposit
    /// for each piece of an item that has packaging.
    pub(crate) fn follow_packaging(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        document: i64,
        line: &Line,
    ) -> Result<()> {
        // A deposit line changed by hand stays as typed.
        let own = "SELECT 1 FROM sgr_line WHERE line = ?1";
        if tx.prepare(own)?.exists([line.id])? {
            return Ok(());
        }
        let existing: Option<i64> = tx
            .query_row(
                "SELECT line FROM sgr_line WHERE source = ?1",
                [line.id],
                |r| r.get(0),
            )
            .optional()?;
        let linked: Option<i64> = match line.item {
            Some(item) => tx
                .query_row(
                    "SELECT packaging FROM sgr_link WHERE item = ?1",
                    [item],
                    |r| r.get(0),
                )
                .optional()?,
            None => None,
        };
        let Some(packaging) = linked else {
            return self.drop_packaging(tx, line.id);
        };
        let new = NewLine {
            item_type: Some(PACKAGING_TYPE.to_owned()),
            item: Some(packaging),
            rate: Some(Percent::ZERO),
            quantity: line.quantity,
            price: DEPOSIT,
            account: Some(DEPOSIT_ACCOUNT.parse()?),
            ..NewLine::default()
        };
        let saved = self.put_priced_line(tx, actor, document, existing, &new, None)?;
        if existing.is_none() {
            tx.execute(
                "INSERT INTO sgr_line VALUES (?1, ?2)",
                params![saved.id, line.id],
            )?;
        }
        Ok(())
    }

    /// The same for a line that the program copied into a document, which only a document
    /// in lei takes.
    pub(crate) fn follow_packaging_of(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        document: i64,
        line: i64,
    ) -> Result<()> {
        if self.currency_of(document)?.is_some() {
            return Ok(());
        }
        match self.lines(document)?.into_iter().find(|l| l.id == line) {
            Some(line) => self.follow_packaging(tx, actor, document, &line),
            None => Ok(()),
        }
    }

    /// What one piece of each item with packaging adds as deposit, with its packaging.
    pub fn sgr_deposits(&self) -> Result<BTreeMap<i64, Price>> {
        let mut statement = self.conn.prepare("SELECT item FROM sgr_link")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, DEPOSIT)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Packaging received and issued, from the validated documents other than delivery notes,
    /// of one warehouse or partner when they are given.
    pub fn sgr_report(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        warehouse: Option<i64>,
        partner: Option<i64>,
    ) -> Result<PackagingReport> {
        if to < from {
            return Err(Error::InvalidPeriod);
        }
        let mut statement = self.conn.prepare(
            "SELECT s.item, i.code, i.name, s.material, s.volume, d.date, d.number, p.name,
                 d.direction, l.quantity, l.total, i.unit, i.weight, coalesce(w.name, ''),
                 l.price
             FROM sgr_packaging s JOIN item i ON i.id = s.item
             JOIN document_line l ON l.item = s.item
             JOIN document d ON d.id = l.document JOIN partner p ON p.id = d.partner
             LEFT JOIN warehouse w ON w.id = l.warehouse
             WHERE d.account IS NOT NULL AND d.type <> 'A' AND d.date <= ?1
               AND (?2 IS NULL OR l.warehouse = ?2) AND (?3 IS NULL OR d.partner = ?3)
             ORDER BY d.date, d.id, l.id",
        )?;
        let mut rows = statement.query(params![to, warehouse, partner])?;
        let mut packaging: BTreeMap<String, Packaging> = BTreeMap::new();
        let mut movements = Vec::new();
        let mut days: BTreeMap<(NaiveDate, i64), (Quantity, Quantity)> = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let item: i64 = row.get(0)?;
            let code: String = row.get(1)?;
            let date: NaiveDate = row.get(5)?;
            let quantity: Quantity = row.get(9)?;
            let direction: String = row.get(8)?;
            let (received, issued) = if direction == "in" {
                (quantity, Quantity::ZERO)
            } else {
                (Quantity::ZERO, quantity)
            };
            let balance = Quantity::from_units(received.units() - issued.units());
            let value: Money = row.get(10)?;
            let (received_value, issued_value) = if direction == "in" {
                (value, Money::ZERO)
            } else {
                (Money::ZERO, value)
            };
            let unit: String = row.get(11)?;
            let entry = match packaging.entry(code.clone()) {
                std::collections::btree_map::Entry::Occupied(found) => found.into_mut(),
                std::collections::btree_map::Entry::Vacant(free) => free.insert(Packaging {
                    item,
                    code: code.clone(),
                    name: row.get(2)?,
                    material: row.get(3)?,
                    volume: row.get(4)?,
                    opening: Quantity::ZERO,
                    received: Quantity::ZERO,
                    issued: Quantity::ZERO,
                    closing: Quantity::ZERO,
                    unit: unit.to_uppercase(),
                    weight: row.get(12)?,
                    price: DEPOSIT,
                    opening_value: Money::ZERO,
                    received_value: Money::ZERO,
                    issued_value: Money::ZERO,
                    closing_value: Money::ZERO,
                }),
            };
            entry.closing = add(entry.closing, balance);
            entry.closing_value += received_value - issued_value;
            if date < from {
                entry.opening = add(entry.opening, balance);
                entry.opening_value += received_value - issued_value;
                continue;
            }
            entry.received = add(entry.received, received);
            entry.issued = add(entry.issued, issued);
            entry.received_value += received_value;
            entry.issued_value += issued_value;
            let day = days.entry((date, item)).or_default();
            day.0 = add(day.0, received);
            day.1 = add(day.1, issued);
            movements.push(Movement {
                item,
                date,
                document: row.get(6)?,
                partner: row.get(7)?,
                received,
                issued,
                value,
                code,
                warehouse: row.get(13)?,
                price: row.get(14)?,
                received_value,
                issued_value,
            });
        }
        let packaging = packaging
            .into_values()
            .filter(|p| {
                [p.opening, p.received, p.issued, p.closing]
                    .iter()
                    .any(|q| *q != Quantity::ZERO)
            })
            .collect();
        let days = days
            .into_iter()
            .map(|((date, item), (received, issued))| Day {
                date,
                item,
                received,
                issued,
            })
            .collect();
        Ok(PackagingReport {
            packaging,
            movements,
            days,
        })
    }
}
