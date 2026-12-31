//! Work norms: what each employee made, by norm. Payroll does not use these records.
//! A record keeps the norm as it was on the day it was typed.

use chrono::NaiveDate;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::decimal::{Decimal, Price};
use crate::ledger::{Actor, Ledger, log};
use crate::master::{delete_record, required, taken};
use crate::money::Money;
use crate::{Error, Result};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Norm {
    pub id: i64,
    pub name: String,
    pub unit: String,
    /// Time of one unit.
    pub minutes: u32,
    pub price: Price,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewRecord {
    pub date: NaiveDate,
    pub employee: i64,
    pub norm: i64,
    pub quantity: Decimal<4>,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Record {
    pub id: i64,
    pub date: NaiveDate,
    pub employee: i64,
    pub employee_name: String,
    pub norm: i64,
    pub norm_name: String,
    pub unit: String,
    pub minutes: u32,
    pub quantity: Decimal<4>,
    /// Quantity times the time of one unit.
    pub total_minutes: i64,
    pub price: Price,
    pub value: Money,
    pub note: String,
}

impl Ledger {
    pub fn norms(&self) -> Result<Vec<Norm>> {
        let mut statement = self
            .conn
            .prepare("SELECT id, name, unit, minutes, price FROM work_norm ORDER BY name")?;
        let rows = statement.query_map([], |r| {
            Ok(Norm {
                id: r.get(0)?,
                name: r.get(1)?,
                unit: r.get(2)?,
                minutes: r.get(3)?,
                price: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_norm(&mut self, actor: &Actor, id: Option<i64>, norm: &Norm) -> Result<i64> {
        let name = required(&norm.name, "Norma")?;
        if norm.price.is_negative() || norm.price.units() > 10_000_000_000_000 {
            return Err(Error::OutOfRange("Preț"));
        }
        if norm.minutes > 100_000 {
            return Err(Error::OutOfRange("Ore/UM"));
        }
        if let Some(id) = id
            && !self.norms()?.iter().any(|n| n.id == id)
        {
            return Err(Error::UnknownRecord("Norma"));
        }
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO work_norm VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET name = ?2, unit = ?3, minutes = ?4, price = ?5",
            params![
                id,
                name,
                norm.unit.trim().to_uppercase(),
                norm.minutes,
                norm.price
            ],
        )
        .map_err(taken(&name))?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(&tx, actor, "salvare normă", &name)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn delete_norm(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let sql = "DELETE FROM work_norm WHERE id = ?1";
        delete_record(&tx, actor, sql, id, "ștergere normă", format!("norma {id}"))?;
        tx.commit()?;
        Ok(())
    }

    /// The records of the interval, each with the norm as it was when the record was typed.
    pub fn work_records(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<Record>> {
        let mut statement = self.conn.prepare(
            "SELECT r.id, r.date, r.employee, trim(e.name || ' ' || e.first_name), r.norm,
                 r.norm_name, r.unit, r.minutes, r.quantity, r.price, r.note
             FROM work_record r JOIN employee e ON e.id = r.employee
             WHERE r.date BETWEEN ?1 AND ?2 ORDER BY r.date, r.id",
        )?;
        let rows = statement.query_map([from, to], |r| {
            Ok(Record {
                id: r.get(0)?,
                date: r.get(1)?,
                employee: r.get(2)?,
                employee_name: r.get(3)?,
                norm: r.get(4)?,
                norm_name: r.get(5)?,
                unit: r.get(6)?,
                minutes: r.get(7)?,
                quantity: r.get(8)?,
                price: r.get(9)?,
                note: r.get(10)?,
                total_minutes: 0,
                value: Money::ZERO,
            })
        })?;
        rows.map(|row| {
            let mut record = row?;
            record.total_minutes = record
                .quantity
                .scaled(i64::from(record.minutes), 10_000)?
                .units();
            // Ten-thousandths times ten-thousandths give millionths of a ban.
            let value = record.price.scaled(record.quantity.units(), 1_000_000)?;
            record.value = Money::from_bani(value.units());
            Ok(record)
        })
        .collect()
    }

    pub fn save_work_record(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        record: &NewRecord,
    ) -> Result<()> {
        if record.quantity.units() <= 0 || record.quantity.units() > 10_000_000_000 {
            return Err(Error::OutOfRange("Cantitate"));
        }
        self.employee(record.employee)?;
        if !self.norms()?.iter().any(|n| n.id == record.norm) {
            return Err(Error::UnknownRecord("Norma"));
        }
        let tx = self.write()?;
        // A record that stays with its norm keeps what the norm was when it was typed.
        tx.execute(
            "INSERT INTO work_record
                 (id, date, employee, norm, quantity, note, norm_name, unit, minutes, price)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, name, unit, minutes, price FROM work_norm
                 WHERE id = ?4
             ON CONFLICT (id) DO UPDATE SET date = ?2, employee = ?3, quantity = ?5, note = ?6,
                 norm = ?4,
                 norm_name = iif(work_record.norm = ?4, work_record.norm_name, excluded.norm_name),
                 unit = iif(work_record.norm = ?4, work_record.unit, excluded.unit),
                 minutes = iif(work_record.norm = ?4, work_record.minutes, excluded.minutes),
                 price = iif(work_record.norm = ?4, work_record.price, excluded.price)",
            params![
                id,
                record.date,
                record.employee,
                record.norm,
                record.quantity,
                record.note.trim()
            ],
        )?;
        let detail = format!("{} {}", record.date, record.quantity);
        log(&tx, actor, "normare", &detail)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_work_record(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        if tx.execute("DELETE FROM work_record WHERE id = ?1", [id])? == 0 {
            return Err(Error::UnknownRecord("Norma realizată"));
        }
        log(&tx, actor, "ștergere normare", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }
}
