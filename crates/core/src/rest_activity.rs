//! The journal of one activity, and the sums of the balance by activity. An entry
//! belongs to the activities of the lines of its document, of its part of the payroll, or
//! to the activity chosen for it by hand.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;

use crate::account::{Sides, Symbol};
use crate::catalog::GroupCategory;
use crate::closing::is_result_account;
use crate::currency::currency_code;
use crate::currency_books::CurrencyEntry;
use crate::ledger::{Actor, Entry, Ledger, log};
use crate::money::Money;
use crate::period::{Month, year_start};
use crate::report::Sums;
use crate::{Error, Result};

/// One part of an entry: the activity, or none, and the amount.
type Shares = Vec<(Option<i64>, Money)>;

/// What the source lines of an entry are asked about.
#[derive(Clone, Copy)]
enum Mark {
    Activity,
    Project,
}

/// The lines of one document: account, activity or project, and value.
type Lines = Vec<(Option<Symbol>, Option<i64>, Money)>;

/// The marks and values of the lines of the account of an entry, or else of all lines.
fn of_entry(lines: &Lines, entry: &Entry) -> Vec<(Option<i64>, Money)> {
    let own = |a: &Option<Symbol>| {
        a.as_ref()
            .is_some_and(|a| *a == entry.debit || *a == entry.credit)
    };
    let any = lines.iter().any(|l| own(&l.0));
    lines
        .iter()
        .filter(|l| !any || own(&l.0))
        .map(|l| (l.1, l.2))
        .collect()
}

/// An entry of the journal of an activity, with the amount that belongs to it.
#[derive(Debug, Clone, Serialize)]
pub struct ActivityEntry {
    #[serde(flatten)]
    pub entry: Entry,
    pub share: Money,
    /// The column `Auto` of the register, as in journal_origin.rs.
    pub auto: String,
}

/// The amount shared by the values of the lines; rounding goes to the last part.
fn shared(amount: Money, weights: &[(Option<i64>, Money)]) -> Result<Shares> {
    let mut sums: BTreeMap<Option<i64>, i64> = BTreeMap::new();
    for (activity, value) in weights {
        *sums.entry(*activity).or_default() += value.bani().saturating_abs();
    }
    let total: i64 = sums.values().sum();
    if total == 0 {
        return Ok(vec![(None, amount)]);
    }
    let mut left = amount;
    let count = sums.len();
    let mut parts = Vec::with_capacity(count);
    for (at, (activity, weight)) in sums.into_iter().enumerate() {
        let part = if at + 1 == count {
            left
        } else {
            amount.scaled(weight, total)?
        };
        left -= part;
        parts.push((activity, part));
    }
    Ok(parts)
}

impl Ledger {
    fn lines_by(&self, sql: &str, key: &[&dyn rusqlite::ToSql]) -> Result<Lines> {
        let mut statement = self.conn.prepare_cached(sql)?;
        let rows = statement.query_map(key, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The lines that an entry comes from, when it comes from a document.
    fn source_lines(&self, entry: &Entry, mark: Mark) -> Result<Lines> {
        let (of_document, of_stock) = match mark {
            Mark::Activity => (
                "SELECT l.account, a.activity, l.value FROM document_line l
                 LEFT JOIN line_activity a ON a.line = l.id WHERE l.document = ?1",
                "SELECT l.account, a.activity, l.value FROM stock_line l
                 JOIN stock_doc d ON d.id = l.doc
                 LEFT JOIN stock_line_activity a ON a.line = l.id
                 WHERE d.number = ?1 AND d.date BETWEEN ?2 AND ?3",
            ),
            Mark::Project => (
                "SELECT l.account, a.project, l.value FROM document_line l
                 LEFT JOIN line_project a ON a.line = l.id WHERE l.document = ?1",
                "SELECT l.account, a.project, l.value FROM stock_line l
                 JOIN stock_doc d ON d.id = l.doc
                 LEFT JOIN stock_line_project a ON a.line = l.id
                 WHERE d.number = ?1 AND d.date BETWEEN ?2 AND ?3",
            ),
        };
        let linked: Vec<i64> = self
            .conn
            .prepare_cached("SELECT document FROM document_entry WHERE entry = ?1")?
            .query_map([entry.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if let Some(&document) = linked.first() {
            return self.lines_by(of_document, params![document]);
        }
        // The cost of what was sold or consumed has the number and month of its document.
        let closed: bool = self
            .conn
            .prepare_cached(
                "SELECT 1 FROM closing_entry c JOIN closing_step s ON s.id = c.step
                 WHERE c.entry = ?1 AND s.step = 'stock'",
            )?
            .exists([entry.id])?;
        if !closed || entry.document.is_empty() {
            return Ok(Vec::new());
        }
        let linked: Option<i64> = self
            .conn
            .prepare_cached("SELECT document FROM stock_entry_sale WHERE entry = ?1")?
            .query_row([entry.id], |r| r.get(0))
            .optional()?;
        if let Some(document) = linked {
            return self.lines_by(of_document, params![document]);
        }
        let month = Month::of(entry.date);
        let (first, last) = (month.first_day(), month.last_day());
        let sold: Vec<i64> = self
            .conn
            .prepare_cached(
                "SELECT id FROM document WHERE direction = 'out' AND number = ?1
                     AND date BETWEEN ?2 AND ?3",
            )?
            .query_map(params![entry.document, first, last], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if let [document] = sold[..] {
            return self.lines_by(of_document, params![document]);
        }
        self.lines_by(of_stock, params![entry.document, first, last])
    }

    /// The entries that close the accounts of income and expense at the end of a month.
    fn result_closings(&self) -> Result<HashSet<i64>> {
        let mut statement = self.conn.prepare(
            "SELECT c.entry FROM closing_entry c JOIN closing_step s ON s.id = c.step
             WHERE s.step = 'result'",
        )?;
        let rows = statement.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The activities of each entry. `entries` start on 1 January, when the accounts of
    /// income and expense hold nothing.
    fn activity_shares(&self, entries: &[Entry]) -> Result<HashMap<i64, Shares>> {
        let chosen: HashMap<i64, i64> = self
            .conn
            .prepare(
                "SELECT entry, activity FROM rest_entry_activity
                 UNION ALL SELECT entry, activity FROM payroll_activity",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let closings = self.result_closings()?;
        let mut shares = HashMap::with_capacity(entries.len());
        // Debit less credit of each account of income and expense, by activity.
        let mut held: HashMap<&Symbol, BTreeMap<i64, Money>> = HashMap::new();
        // An account is closed after everything else of its day.
        let mut order: Vec<&Entry> = entries.iter().collect();
        order.sort_by_key(|e| (e.date, closings.contains(&e.id)));
        for entry in order {
            if closings.contains(&entry.id) {
                let (closed, sign) = if is_result_account(&entry.credit) {
                    (&entry.credit, 1)
                } else {
                    (&entry.debit, -1)
                };
                let mut left = entry.amount;
                let mut parts = Vec::new();
                for (activity, net) in held.remove(closed).unwrap_or_default() {
                    let part = net.scaled(sign, 1)?;
                    left -= part;
                    parts.push((Some(activity), part));
                }
                parts.push((None, left));
                shares.insert(entry.id, parts);
                continue;
            }
            let own = self.shares_of(entry, &chosen)?;
            for (account, sign) in [(&entry.debit, 1), (&entry.credit, -1)] {
                if is_result_account(account) {
                    for (activity, part) in &own {
                        if let Some(activity) = activity {
                            *held
                                .entry(account)
                                .or_default()
                                .entry(*activity)
                                .or_default() += part.scaled(sign, 1)?;
                        }
                    }
                }
            }
            shares.insert(entry.id, own);
        }
        Ok(shares)
    }

    /// Keeps the project chosen for a line of a register.
    pub(crate) fn keep_entry_project(
        &self,
        tx: &Transaction<'_>,
        entry: i64,
        project: Option<i64>,
    ) -> Result<()> {
        let Some(project) = project else {
            return Ok(());
        };
        let known = "SELECT 1 FROM grp WHERE id = ?1 AND category = ?2";
        if !tx
            .prepare(known)?
            .exists(params![project, GroupCategory::Projects.code()])?
        {
            return Err(Error::UnknownRecord("Proiectul"));
        }
        tx.execute(
            "INSERT INTO entry_project VALUES (?1, ?2)",
            [entry, project],
        )?;
        Ok(())
    }

    /// The project of each entry: the one chosen for it, or else the one that all its source
    /// lines have.
    pub fn entry_projects(&self, entries: &[Entry]) -> Result<Vec<(i64, i64)>> {
        let chosen: HashMap<i64, i64> = self
            .conn
            .prepare("SELECT entry, project FROM entry_project")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut found = Vec::new();
        for entry in entries {
            if let Some(&project) = chosen.get(&entry.id) {
                found.push((entry.id, project));
                continue;
            }
            let marks = of_entry(&self.source_lines(entry, Mark::Project)?, entry);
            if let Some((Some(project), _)) = marks.first()
                && marks.iter().all(|m| m.0 == Some(*project))
            {
                found.push((entry.id, *project));
            }
        }
        Ok(found)
    }

    /// The activities of an entry that closes nothing: the one chosen for it, or those of
    /// the lines that it comes from.
    fn shares_of(&self, entry: &Entry, chosen: &HashMap<i64, i64>) -> Result<Shares> {
        if let Some(&activity) = chosen.get(&entry.id) {
            return Ok(vec![(Some(activity), entry.amount)]);
        }
        let weights = of_entry(&self.source_lines(entry, Mark::Activity)?, entry);
        shared(entry.amount, &weights)
    }

    /// What the entries from 1 January put on each account for each activity, in lei or in a
    /// currency. The balances of 1 January belong to none.
    pub(crate) fn activity_sums(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        currency: Option<&str>,
    ) -> Result<BTreeMap<(Symbol, i64), Sums>> {
        let january = year_start(to);
        let entries = self.entries(january, to)?;
        let shares = self.activity_shares(&entries)?;
        let moved: Vec<CurrencyEntry> = match currency {
            Some(currency) => self.currency_entries(&currency_code(currency)?, january, to)?,
            None => entries
                .into_iter()
                .map(|e| CurrencyEntry {
                    id: e.id,
                    date: e.date,
                    debit: (e.debit, e.amount),
                    credit: (e.credit, e.amount),
                })
                .collect(),
        };
        let mut sums: BTreeMap<(Symbol, i64), Sums> = BTreeMap::new();
        for entry in moved {
            let own = &shares[&entry.id];
            if own.iter().all(|s| s.0.is_none()) {
                continue;
            }
            for (account, amount, side) in [
                (
                    &entry.debit.0,
                    entry.debit.1,
                    Sides::debit as fn(Money) -> Sides,
                ),
                (&entry.credit.0, entry.credit.1, Sides::credit),
            ] {
                // The shares are of the amount in lei; that in currency is split like it.
                let parts = if currency.is_some() {
                    shared(amount, own)?
                } else {
                    own.clone()
                };
                for (activity, part) in parts {
                    if let Some(activity) = activity {
                        sums.entry((account.clone(), activity))
                            .or_default()
                            .count(entry.date >= from, side(part));
                    }
                }
            }
        }
        sums.retain(|_, s| !s.is_empty());
        Ok(sums)
    }

    /// `Toate activitățile` of the journal register.
    pub fn activity_journal(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        activity: i64,
    ) -> Result<Vec<ActivityEntry>> {
        // What closes an account is split like what the year put on it.
        let entries = self.entries(year_start(from), to)?;
        let shares = self.activity_shares(&entries)?;
        let marks = self.origins(from, to)?;
        Ok(entries
            .into_iter()
            .filter(|entry| entry.date >= from)
            .filter_map(|entry| {
                let share: Money = shares[&entry.id]
                    .iter()
                    .filter(|s| s.0 == Some(activity))
                    .map(|s| s.1)
                    .sum();
                (!share.is_zero()).then_some(ActivityEntry {
                    auto: marks.of(entry.id),
                    entry,
                    share,
                })
            })
            .collect())
    }

    /// The activities chosen by hand, by entry.
    pub fn entry_activities(&self) -> Result<Vec<(i64, i64)>> {
        let mut statement = self
            .conn
            .prepare("SELECT entry, activity FROM rest_entry_activity ORDER BY entry")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Chooses the activity of an entry, or takes it away.
    pub fn save_entry_activity(
        &mut self,
        actor: &Actor,
        entry: i64,
        activity: Option<i64>,
    ) -> Result<()> {
        let tx = self.write()?;
        let found = self.entry(entry)?;
        self.check_date(actor, found.date)?;
        if let Some(activity) = activity
            && !self
                .groups(GroupCategory::Activities)?
                .iter()
                .any(|g| g.id == activity)
        {
            return Err(Error::UnknownRecord("Activitatea"));
        }
        tx.execute("DELETE FROM rest_entry_activity WHERE entry = ?1", [entry])?;
        if let Some(activity) = activity {
            tx.execute(
                "INSERT INTO rest_entry_activity VALUES (?1, ?2)",
                [entry, activity],
            )?;
        }
        log(&tx, actor, "activitatea articolului", &entry.to_string())?;
        tx.commit()?;
        Ok(())
    }
}
