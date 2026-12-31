//! Expenses and income booked in advance (471, 472) and moved to their accounts month by
//! month, as a step of the month closing.

use chrono::{Months, NaiveDate};
use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::document::{Direction, line_costs};
use crate::ledger::{Actor, Entry, Ledger, NewEntry, log};
use crate::money::Money;
use crate::period::Month;
use crate::revaluation::TradeStep;
use crate::{Error, Result};

const MAX_MONTHS: u32 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeferralKind {
    #[default]
    Expense,
    Income,
}

impl DeferralKind {
    const fn code(self) -> &'static str {
        match self {
            DeferralKind::Expense => "expense",
            DeferralKind::Income => "income",
        }
    }

    const fn account(self) -> &'static str {
        match self {
            DeferralKind::Expense => "471",
            DeferralKind::Income => "472",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deferral {
    #[serde(default)]
    pub id: i64,
    pub kind: DeferralKind,
    #[serde(default)]
    pub number: String,
    pub start: NaiveDate,
    /// The last day of the last month when empty.
    #[serde(default)]
    pub stop: Option<NaiveDate>,
    pub months: u32,
    /// `471` or `472`, or an analytic.
    pub account: Symbol,
    pub counterpart: Symbol,
    pub value: Money,
    /// The whole duration and value when empty.
    #[serde(default)]
    pub months_left: Option<u32>,
    #[serde(default)]
    pub value_left: Option<Money>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub activity: Option<i64>,
    /// The amount of the next month and what is booked already.
    #[serde(default, skip_deserializing)]
    pub monthly: Money,
    #[serde(default, skip_deserializing)]
    pub posted: Money,
}

/// The amount of one month: what is left over the months left, without the part under one
/// ban. The last month takes the rest.
fn monthly(left: Money, months: u32) -> Money {
    match months {
        0 => Money::ZERO,
        n => Money::from_bani(left.bani() / i64::from(n)),
    }
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Deferral> {
    let kind: String = row.get("kind")?;
    let value: Money = row.get("value")?;
    let value_left: Money = row.get("value_left")?;
    let months_left: u32 = row.get("months_left")?;
    Ok(Deferral {
        id: row.get("id")?,
        kind: if kind == "income" {
            DeferralKind::Income
        } else {
            DeferralKind::Expense
        },
        number: row.get("number")?,
        start: row.get("start")?,
        stop: row.get("stop")?,
        months: row.get("months")?,
        account: row.get("account")?,
        counterpart: row.get("counterpart")?,
        value,
        months_left: Some(months_left),
        value_left: Some(value_left),
        notes: row.get("notes")?,
        activity: row.get("activity")?,
        monthly: monthly(value_left, months_left),
        posted: value - value_left,
    })
}

impl Ledger {
    pub fn deferrals(&self) -> Result<Vec<Deferral>> {
        let mut statement = self
            .conn
            .prepare("SELECT * FROM deferral ORDER BY kind, start, id")?;
        let rows = statement.query_map([], from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds a schedule when `id` is empty, or else changes that one.
    pub fn save_deferral(&mut self, actor: &Actor, id: Option<i64>, new: &Deferral) -> Result<i64> {
        let tx = self.write()?;
        if !(1..=MAX_MONTHS).contains(&new.months) {
            return Err(Error::OutOfRange("Durata"));
        }
        if !new.account.belongs_to(new.kind.account()) {
            return Err(Error::WrongAnalytic(
                new.account.to_string(),
                new.kind.account(),
            ));
        }
        self.check_pair(&new.account, &new.counterpart)?;
        let start = Month::of(new.start);
        let stop = match new.stop {
            Some(stop) => stop,
            None => start
                .first_day()
                .checked_add_months(Months::new(new.months - 1))
                .map(|d| Month::of(d).last_day())
                .ok_or(Error::OutOfRange("Până la"))?,
        };
        if stop < new.start {
            return Err(Error::InvalidPeriod);
        }
        let months_left = new.months_left.unwrap_or(new.months);
        let value_left = new.value_left.unwrap_or(new.value);
        if months_left > new.months {
            return Err(Error::OutOfRange("Durată rămasă"));
        }
        if value_left.abs() > new.value.abs() {
            return Err(Error::OutOfRange("Valoare rămasă"));
        }
        if let Some(activity) = new.activity {
            let sql = "SELECT code, name FROM grp WHERE id = ?1 AND category = 'activities'";
            self.find(sql, [activity], "Activitatea")?;
        }
        tx.execute(
            "INSERT INTO deferral (id, kind, number, start, stop, months, account, counterpart,
                 value, months_left, value_left, notes, activity)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT (id) DO UPDATE SET (kind, number, start, stop, months, account,
                 counterpart, value, months_left, value_left, notes, activity)
             = (?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                id,
                new.kind.code(),
                new.number.trim(),
                new.start,
                stop,
                new.months,
                new.account,
                new.counterpart,
                new.value,
                months_left,
                value_left,
                new.notes,
                new.activity
            ],
        )?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        let detail = format!("{} {}", new.number, new.value);
        log(&tx, actor, "cheltuială / venit în avans", &detail)?;
        tx.commit()?;
        Ok(id)
    }

    /// Deleting a schedule stops its postings. The entries already booked stay.
    pub fn delete_deferral(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        tx.execute("DELETE FROM deferral WHERE id = ?1", [id])?;
        log(&tx, actor, "ștergere cheltuială / venit în avans", "")?;
        tx.commit()?;
        Ok(())
    }

    /// The schedules that the lines of a document on 471 or 472 ask for.
    pub fn deferral_suggestions(&self, document: i64) -> Result<Vec<Deferral>> {
        let header = self.document(document)?;
        let kind = match header.header.direction {
            Direction::In => DeferralKind::Expense,
            Direction::Out => DeferralKind::Income,
        };
        let lines = self.lines(document)?;
        let mut suggestions = Vec::new();
        for (line, cost) in lines.iter().zip(line_costs(&lines)?) {
            if !line.account.belongs_to(kind.account()) {
                continue;
            }
            suggestions.push(Deferral {
                id: 0,
                kind,
                number: header.header.number.clone(),
                start: header.header.date,
                stop: None,
                months: 12,
                account: line.account.clone(),
                counterpart: line.account.clone(),
                value: cost,
                months_left: None,
                value_left: None,
                notes: line.name.clone(),
                activity: None,
                monthly: monthly(cost, 12),
                posted: Money::ZERO,
            });
        }
        Ok(suggestions)
    }

    fn deferrals_of(&self, month: Month) -> Result<Vec<Deferral>> {
        let mut due = self.deferrals()?;
        due.retain(|d| {
            d.months_left.is_some_and(|m| m > 0)
                && d.value_left.is_some_and(|v| !v.is_zero())
                // A schedule stays due until nothing is left, also when months were
                // closed before it was recorded.
                && Month::of(d.start) <= month
        });
        Ok(due)
    }

    pub fn deferral_due(&self, month: Month) -> Result<bool> {
        Ok(!self.deferrals_of(month)?.is_empty())
    }

    /// Books the month of every schedule.
    pub fn close_deferrals(&mut self, actor: &Actor) -> Result<Vec<Entry>> {
        let tx = self.write()?;
        let month = self.open_trade_step(actor, TradeStep::Deferral)?;
        let due = self.deferrals_of(month)?;
        let mut entries = Vec::new();
        let mut activities = Vec::new();
        let mut postings = Vec::new();
        for deferral in &due {
            // The last month, and any month after it, takes all that is left.
            let last = deferral.stop.is_none_or(|stop| Month::of(stop) <= month);
            let amount = match deferral.value_left {
                Some(left) if last => left,
                _ => deferral.monthly,
            };
            let (debit, credit, what) = match deferral.kind {
                DeferralKind::Expense => (
                    deferral.counterpart.clone(),
                    deferral.account.clone(),
                    "Ch. în avans nr.",
                ),
                DeferralKind::Income => (
                    deferral.account.clone(),
                    deferral.counterpart.clone(),
                    "Ven. în avans nr.",
                ),
            };
            if !amount.is_zero() {
                activities.push(deferral.activity);
                entries.push(NewEntry {
                    date: month.last_day(),
                    document: String::new(),
                    debit,
                    credit,
                    amount,
                    explanation: format!("{what} {} {}", deferral.number, deferral.notes)
                        .trim()
                        .to_owned(),
                    kind: "Închidere".to_owned(),
                });
            }
            postings.push((deferral.id, amount));
        }
        let booked = self.record_trade_step(&tx, actor, month, TradeStep::Deferral, &entries)?;
        for (entry, activity) in booked.into_iter().zip(activities) {
            if let Some(activity) = activity {
                tx.execute(
                    "INSERT INTO rest_entry_activity VALUES (?1, ?2)",
                    [entry, activity],
                )?;
            }
        }
        for (id, amount) in postings {
            tx.execute(
                "INSERT INTO deferral_posting (month, deferral, amount) VALUES (?1, ?2, ?3)",
                params![month.to_string(), id, amount],
            )?;
            tx.execute(
                "UPDATE deferral SET months_left = months_left - 1, value_left = value_left - ?2
                 WHERE id = ?1",
                params![id, amount],
            )?;
        }
        tx.commit()?;
        self.trade_step_entries(TradeStep::Deferral)
    }

    pub fn undo_deferrals(&mut self, actor: &Actor) -> Result<()> {
        let tx = self.write()?;
        let month = self.require_undo(actor, TradeStep::Deferral)?;
        tx.execute(
            "UPDATE deferral SET
                 months_left = months_left + 1,
                 value_left = value_left + (SELECT amount FROM deferral_posting p
                     WHERE p.deferral = deferral.id AND p.month = ?1)
             WHERE id IN (SELECT deferral FROM deferral_posting WHERE month = ?1)",
            [month.to_string()],
        )?;
        self.drop_trade_step(&tx, actor, month, TradeStep::Deferral)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_months_add_up_to_the_value() {
        // As the reference program books them: 100 in 3 months, and 1 000 in 12.
        for (value, count, months) in [
            ("100", 3, "33.33 2, 33.34 1"),
            ("1000", 12, "83.33 8, 83.34 4"),
        ] {
            let mut left: Money = value.parse().unwrap();
            let mut parts: Vec<(String, u32)> = Vec::new();
            for months in (1..=count).rev() {
                let part = monthly(left, months);
                left -= part;
                match parts.last_mut() {
                    Some((text, times)) if *text == part.to_string() => *times += 1,
                    _ => parts.push((part.to_string(), 1)),
                }
            }
            let parts: Vec<String> = parts.iter().map(|(p, n)| format!("{p} {n}")).collect();
            assert_eq!(parts.join(", "), months);
            assert!(left.is_zero());
        }
    }
}
