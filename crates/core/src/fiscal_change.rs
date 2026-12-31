//! "D700, impozit si TVA": the changes of the tax and VAT status of a company, with the
//! day each took effect. The newest one of a kind is the setting that holds.

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FiscalChange {
    #[serde(default)]
    pub id: i64,
    /// `vat` (the period of the returns), `cash_vat` or `tax`.
    pub kind: String,
    /// `monthly`, `quarterly` or `none`; `yes` or `no`; `profit` or `micro`.
    pub value: String,
    pub effective: NaiveDate,
    #[serde(default)]
    pub note: String,
}

impl Ledger {
    pub fn fiscal_changes(&self) -> Result<Vec<FiscalChange>> {
        let mut statement = self.conn.prepare(
            "SELECT id, kind, value, effective, note FROM fiscal_change
             ORDER BY effective DESC, id DESC",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(FiscalChange {
                id: r.get(0)?,
                kind: r.get(1)?,
                value: r.get(2)?,
                effective: r.get(3)?,
                note: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Records a change that has taken effect, or changes one when `id` is given, and sets
    /// the company accordingly.
    pub fn save_fiscal_change(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        change: &FiscalChange,
        today: NaiveDate,
    ) -> Result<i64> {
        if settings_of(&change.kind, &change.value).is_none() {
            return Err(Error::OutOfRange("Modificare"));
        }
        if change.effective > today {
            return Err(Error::Refused(
                "Modificarea se înregistrează de la data la care are efect",
            ));
        }
        let note = change.note.trim();
        if note.chars().count() > 200 {
            return Err(Error::OutOfRange("Observații"));
        }
        let tx = self.write()?;
        let before = id.map(|id| self.fiscal_change(id)).transpose()?;
        tx.execute(
            "INSERT INTO fiscal_change (id, kind, value, effective, note)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET (kind, value, effective, note) = (?2, ?3, ?4, ?5)",
            params![id, change.kind, change.value, change.effective, note],
        )?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        apply_newest(&tx, &change.kind)?;
        if let Some(before) = before.filter(|b| b.kind != change.kind) {
            apply_newest(&tx, &before.kind)?;
        }
        let detail = format!(
            "{} {} de la {}",
            change.kind, change.value, change.effective
        );
        log(&tx, actor, "modificare fiscală", &detail)?;
        tx.commit()?;
        Ok(id)
    }

    /// The newest change that is left of its kind sets the company. Without one the setting
    /// stays as it is, because what held before is not known.
    pub fn delete_fiscal_change(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let gone = self.fiscal_change(id)?;
        tx.execute("DELETE FROM fiscal_change WHERE id = ?1", [id])?;
        apply_newest(&tx, &gone.kind)?;
        let detail = format!("{} {} de la {}", gone.kind, gone.value, gone.effective);
        log(&tx, actor, "ștergere modificare fiscală", &detail)?;
        tx.commit()?;
        Ok(())
    }

    fn fiscal_change(&self, id: i64) -> Result<FiscalChange> {
        self.fiscal_changes()?
            .into_iter()
            .find(|c| c.id == id)
            .ok_or(Error::UnknownRecord("Modificarea"))
    }
}

/// The settings that a change of this kind and value makes.
fn settings_of(kind: &str, value: &str) -> Option<(&'static str, &'static str)> {
    Some(match (kind, value) {
        ("vat", "monthly") => ("vat", "monthly"),
        ("vat", "quarterly") => ("vat", "quarterly"),
        ("vat", "none") => ("vat", "none"),
        ("cash_vat", "yes") => ("option.cash_vat", "1"),
        ("cash_vat", "no") => ("option.cash_vat", "0"),
        ("tax", "profit") => ("tax.regime", "profit"),
        ("tax", "micro") => ("tax.regime", "micro"),
        _ => return None,
    })
}

/// An older change typed late does not undo a newer one.
fn apply_newest(tx: &Transaction<'_>, kind: &str) -> Result<()> {
    let newest: Option<(String, NaiveDate)> = tx
        .query_row(
            "SELECT value, effective FROM fiscal_change WHERE kind = ?1
             ORDER BY effective DESC, id DESC LIMIT 1",
            [kind],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((value, effective)) = newest else {
        return Ok(());
    };
    if let Some((key, setting)) = settings_of(kind, &value) {
        put_setting(tx, key, setting)?;
        if kind == "tax" {
            put_setting(tx, "tax.since", &effective.to_string())?;
        }
    }
    Ok(())
}
