//! Changing, in the journal, an entry that a document, a payment or an operation made.
//!
//! The source keeps its own figures, so only what does not contradict them can change:
//! never the accounts of partners, VAT and money, and the amount only where none of them
//! is touched. The VAT journals are made from the documents, so they stay right. The change
//! lasts until the source is devalidated, which deletes the entry.

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;

use crate::account::Symbol;
use crate::ledger::{Actor, Entry, Ledger, NewEntry, Side, log};
use crate::period::Month;
use crate::{Error, Result};

#[derive(Debug, Clone, Serialize)]
pub struct EntryMarks {
    pub edited: Vec<i64>,
    /// Made by documents and the month closing.
    pub generated: Vec<i64>,
}

/// Where the entry comes from, as far as the rules differ.
#[derive(PartialEq, Eq)]
enum Source {
    /// A document, or the stock and result steps of the month closing: accounts and
    /// amounts of the entry may change.
    Booking,
    /// Cash, bank and settlement lines: only their texts.
    Payment,
    /// What a register of its own keeps (payroll, assets, dividends and so on): the income
    /// and expense accounts.
    Register,
}

impl Ledger {
    /// The entries of a period that the program made, and those a user changed after.
    pub fn entry_marks(&self, from: NaiveDate, to: NaiveDate) -> Result<EntryMarks> {
        let ids = |sql: &str| -> Result<Vec<i64>> {
            let mut statement = self.conn.prepare(&format!(
                "SELECT id FROM entry WHERE date BETWEEN ?1 AND ?2 AND id IN ({sql}) ORDER BY id"
            ))?;
            let rows = statement.query_map([from, to], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        Ok(EntryMarks {
            edited: ids("SELECT entry FROM entry_edit")?,
            generated: ids(
                "SELECT entry FROM document_entry UNION SELECT entry FROM closing_entry",
            )?,
        })
    }

    fn edit_rules(&self, id: i64) -> Result<Source> {
        let has = |sql: &str| -> Result<bool> { Ok(self.conn.prepare(sql)?.exists([id])?) };
        Ok(
            if has("SELECT 1 FROM payment WHERE ?1 IN (entry, vat_entry)")? {
                Source::Payment
            } else if has("SELECT 1 FROM document_entry WHERE entry = ?1")?
                || has(
                    "SELECT 1 FROM closing_entry c JOIN closing_step s ON s.id = c.step
                     WHERE c.entry = ?1 AND s.step IN ('stock', 'result', 'discharge')",
                )?
            {
                Source::Booking
            } else {
                Source::Register
            },
        )
    }

    /// Partners, VAT and money: what the source keeps its own account of.
    fn is_tied_account(&self, account: &Symbol, treasury: &[Symbol]) -> Result<bool> {
        if account.as_str().starts_with("442")
            || treasury.iter().any(|t| account.belongs_to(t.as_str()))
        {
            return Ok(true);
        }
        let synthetic = [
            "401", "403", "404", "405", "408", "409", "411", "413", "418", "419", "421",
        ];
        if synthetic.iter().any(|s| account.as_str().starts_with(s)) {
            return Ok(true);
        }
        let sql = "SELECT 1 FROM partner WHERE account = ?1";
        Ok(self.conn.prepare(sql)?.exists([account])?)
    }

    /// Changes a generated entry where the rules allow it, after a question. `owner` is the
    /// answer to a change that they do not allow.
    pub(crate) fn update_generated_entry(
        &self,
        tx: Transaction<'_>,
        actor: &Actor,
        old: &Entry,
        new: &NewEntry,
        owner: Error,
    ) -> Result<()> {
        let source = self.edit_rules(old.id)?;
        let treasury = self.settings()?.treasury;
        let sides = [(&old.debit, &new.debit), (&old.credit, &new.credit)];
        let mut tied = false;
        for (before, after) in sides {
            tied |= self.is_tied_account(before, &treasury)?;
            if before == after {
                continue;
            }
            let allowed = match source {
                Source::Booking => {
                    !self.is_tied_account(before, &treasury)?
                        && !self.is_tied_account(after, &treasury)?
                }
                Source::Payment => false,
                Source::Register => {
                    let result = |a: &Symbol| a.as_str().starts_with(['6', '7']);
                    result(before) && result(after)
                }
            };
            if !allowed {
                return Err(owner);
            }
        }
        // The shared side of a compound entry belongs to all its lines.
        let shared_moved = match old.header_side {
            Some(Side::Debit) => old.debit != new.debit,
            Some(Side::Credit) => old.credit != new.credit,
            None => false,
        };
        let currency = self
            .conn
            .prepare("SELECT 1 FROM entry_fx WHERE entry = ?1")?
            .exists([old.id])?;
        let figures =
            old.amount != new.amount || old.debit != new.debit || old.credit != new.credit;
        if shared_moved
            || currency && figures
            || old.amount != new.amount && (tied || source != Source::Booking)
            || Month::of(old.date) != Month::of(new.date)
            || old.date != new.date && source != Source::Booking
        {
            return Err(owner);
        }
        actor.confirm(format!(
            "Articolul este generat de program. Modificarea nu schimbă documentul sau operația din \
             care provine: la devalidare articolul se șterge și modificarea se pierde. Continuați? \
             ({})",
            owner
        ))?;
        tx.execute(
            "UPDATE entry SET date = ?2, document = ?3, debit = ?4, credit = ?5, amount = ?6,
                    explanation = ?7, kind = ?8
             WHERE id = ?1",
            params![
                old.id,
                new.date,
                new.document,
                new.debit,
                new.credit,
                new.amount,
                new.explanation,
                new.kind
            ],
        )?;
        tx.execute("INSERT OR IGNORE INTO entry_edit VALUES (?1)", [old.id])?;
        let detail = format!(
            "#{} {}={} {} devine {} {}={} {}",
            old.id, old.debit, old.credit, old.amount, new.date, new.debit, new.credit, new.amount
        );
        log(&tx, actor, "modificare articol generat", &detail)?;
        tx.commit()?;
        Ok(())
    }

    /// Asks before entries that a user changed are deleted with their source. `entries` is a
    /// query of the program that selects their ids by `?1`.
    pub(crate) fn confirm_edits_lost(
        &self,
        actor: &Actor,
        entries: &str,
        id: i64,
        what: &str,
    ) -> Result<()> {
        let count: Option<i64> = self
            .conn
            .query_row(
                &format!("SELECT count(*) FROM entry_edit WHERE entry IN ({entries})"),
                [id],
                |r| r.get(0),
            )
            .optional()?;
        match count.unwrap_or_default() {
            0 => Ok(()),
            count => actor.confirm(format!(
                "{what}: {count} articole au fost modificate de mână în Articole contabile. \
                 Devalidarea le șterge. Continuați?"
            )),
        }
    }
}
