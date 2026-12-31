//! Sporuri permanente: the base of each bonus, fixed amounts, the mobility clause and the
//! dates of an assignment.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::decimal::Percent;
use crate::employee::{Bonus, whole_lei};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::period::Month;
use crate::salary::share;
use crate::{Error, Result};

const KINDS: &str = include_str!("../data/bonus-kinds.tsv");

/// `Tip spor`: the predefined types of the REGES nomenclature, each with its identifier.
pub fn bonus_types() -> Vec<(&'static str, &'static str)> {
    KINDS
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BonusRule {
    pub bonus: i64,
    /// A fixed monthly amount. Zero means the percentage of the list.
    pub amount: Money,
    /// `Aplicat la`: the salary for the worked time or the salary of the contract for that
    /// time, never both, and other bonuses.
    pub on_worked: bool,
    pub on_salary: bool,
    pub bases: Vec<i64>,
    /// `CO`: is paid for the time of annual leave too.
    pub in_leave: bool,
    /// The mobility clause: not taxed and not on the payroll, but in the register.
    pub mobility: bool,
}

impl Default for BonusRule {
    fn default() -> Self {
        BonusRule {
            bonus: 0,
            amount: Money::ZERO,
            on_worked: true,
            on_salary: false,
            bases: Vec::new(),
            in_leave: true,
            mobility: false,
        }
    }
}

/// One bonus of one employee.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Assignment {
    pub employee: i64,
    pub bonus: i64,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Replace the percentage or the amount of the list.
    pub percent: Option<Percent>,
    pub amount: Option<Money>,
}

/// What one bonus gives on one payroll line.
pub(crate) struct Granted {
    pub bonus: i64,
    pub name: String,
    /// Empty for a fixed amount.
    pub percent: Option<Percent>,
    /// What the percentage was taken of.
    pub base: Option<Money>,
    pub amount: Money,
    pub in_leave: bool,
    pub mobility: bool,
}

/// The percentage of a bonus with its base, or neither for a fixed amount, and what it gives.
type Value = (Option<(Percent, Money)>, Money);

/// The bonuses of the list with their rules and every assignment.
pub(crate) struct BonusBook {
    bonuses: Vec<Bonus>,
    rules: BTreeMap<i64, BonusRule>,
    assignments: Vec<Assignment>,
}

/// The base and the share of the month that a line has.
#[derive(Clone, Copy)]
pub(crate) struct Worked {
    pub salary: Money,
    pub salary_worked: Money,
    pub hours: u32,
    /// The salary and the hours of annual leave.
    pub leave: (Money, u32),
    /// Hours of technical unemployment and of the days off for parents, which an
    /// indemnity pays. As the reference program, a bonus on the salary of the contract stays whole.
    pub idle: u32,
    pub norm_hours: u32,
}

impl BonusBook {
    pub(crate) fn of(&self, employee: i64, month: Month, worked: Worked) -> Result<Vec<Granted>> {
        let held: BTreeMap<i64, &Assignment> = self
            .assignments
            .iter()
            .filter(|a| {
                a.employee == employee
                    && a.from.is_none_or(|d| d <= month.last_day())
                    && a.to.is_none_or(|d| d >= month.first_day())
            })
            .map(|a| (a.bonus, a))
            .collect();
        let mut done = BTreeMap::new();
        for &bonus in held.keys() {
            self.value(bonus, &held, worked, &mut done, 0)?;
        }
        Ok(self
            .bonuses
            .iter()
            .filter_map(|b| {
                let (share, amount) = *done.get(&b.id)?;
                let rule = self.rules.get(&b.id);
                let fixed = held[&b.id].amount.or(rule.map(|r| r.amount));
                Some(Granted {
                    bonus: b.id,
                    name: b.name.clone(),
                    percent: share.map(|s| s.0),
                    base: share.map(|s| s.1),
                    amount,
                    in_leave: rule.is_none_or(|r| r.in_leave)
                        || fixed.is_some_and(|a| !a.is_zero()),
                    mobility: rule.is_some_and(|r| r.mobility),
                })
            })
            .collect())
    }

    /// A bonus may stand on others, which are computed first.
    fn value(
        &self,
        bonus: i64,
        held: &BTreeMap<i64, &Assignment>,
        worked: Worked,
        done: &mut BTreeMap<i64, Value>,
        depth: usize,
    ) -> Result<Money> {
        if let Some(&(_, amount)) = done.get(&bonus) {
            return Ok(amount);
        }
        let (Some(assigned), Some(listed)) = (
            held.get(&bonus),
            self.bonuses.iter().find(|b| b.id == bonus),
        ) else {
            return Ok(Money::ZERO);
        };
        if depth > self.bonuses.len() {
            return Err(Error::Refused("Sporurile se calculează unul din altul"));
        }
        let rule = self.rules.get(&bonus).cloned().unwrap_or_default();
        let percent = assigned.percent.unwrap_or(listed.percent);
        let fixed = assigned.amount.unwrap_or(rule.amount);
        let (leave_salary, leave_hours) = match rule.in_leave {
            true => worked.leave,
            false => (Money::ZERO, 0),
        };
        let mut share_of = None;
        let amount = if fixed.is_zero() {
            let mut base = Money::ZERO;
            if rule.on_worked {
                base += worked.salary_worked + leave_salary;
            }
            if rule.on_salary {
                let hours = i64::from(worked.hours + leave_hours + worked.idle);
                base += share(worked.salary, hours, worked.norm_hours.max(1).into())?;
            }
            for &other in &rule.bases {
                base += self.value(other, held, worked, done, depth + 1)?;
            }
            share_of = Some((percent, base));
            share(base, percent.units(), 10_000)?
        } else if worked.hours + worked.leave.1 == 0 {
            Money::ZERO
        } else {
            fixed
        };
        done.insert(bonus, (share_of, amount));
        Ok(amount)
    }
}

impl Ledger {
    pub fn bonus_rules(&self) -> Result<Vec<BonusRule>> {
        let mut bases = self
            .conn
            .prepare_cached("SELECT base FROM bonus_base WHERE bonus = ?1 ORDER BY base")?;
        let mut statement = self.conn.prepare_cached(
            "SELECT bonus, amount, on_worked, on_salary, in_leave, mobility FROM bonus_rule
             ORDER BY bonus",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(BonusRule {
                bonus: r.get(0)?,
                amount: r.get(1)?,
                on_worked: r.get(2)?,
                on_salary: r.get(3)?,
                in_leave: r.get(4)?,
                mobility: r.get(5)?,
                bases: Vec::new(),
            })
        })?;
        let mut rules: Vec<BonusRule> = rows.collect::<rusqlite::Result<_>>()?;
        for rule in &mut rules {
            rule.bases = bases
                .query_map([rule.bonus], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
        }
        Ok(rules)
    }

    pub fn save_bonus_rule(&mut self, actor: &Actor, rule: &BonusRule) -> Result<()> {
        let tx = self.write()?;
        let bonuses = self.bonuses()?;
        let known = |id: i64| bonuses.iter().any(|b| b.id == id);
        if !known(rule.bonus) || !rule.bases.iter().all(|&b| known(b)) {
            return Err(Error::UnknownRecord("Sporul"));
        }
        whole_lei(rule.amount, "Suma fixă")?;
        if rule.on_worked && rule.on_salary {
            return Err(Error::Refused(
                "Sporul se aplică fie la salariul de bază, fie la salariul aferent timpului lucrat",
            ));
        }
        // Follow the bases: none may lead back to this bonus.
        let others = self.bonus_rules()?;
        let mut open = rule.bases.clone();
        let mut seen = BTreeSet::new();
        while let Some(next) = open.pop() {
            if next == rule.bonus {
                return Err(Error::Refused("Sporurile se calculează unul din altul"));
            }
            if seen.insert(next)
                && let Some(found) = others.iter().find(|r| r.bonus == next)
            {
                open.extend(&found.bases);
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO bonus_rule VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                rule.bonus,
                rule.amount,
                rule.on_worked,
                rule.on_salary,
                rule.in_leave,
                rule.mobility
            ],
        )?;
        tx.execute("DELETE FROM bonus_base WHERE bonus = ?1", [rule.bonus])?;
        for base in &rule.bases {
            tx.execute(
                "INSERT OR IGNORE INTO bonus_base VALUES (?1, ?2)",
                [rule.bonus, *base],
            )?;
        }
        log(&tx, actor, "regulă spor permanent", &rule.bonus.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Every assignment of a permanent bonus, with its dates and replacements.
    pub fn bonus_assignments(&self) -> Result<Vec<Assignment>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT b.employee, b.bonus, t.start, t.stop, t.percent, t.amount
             FROM employee_bonus b LEFT JOIN employee_bonus_term t
                 ON t.employee = b.employee AND t.bonus = b.bonus
             ORDER BY b.employee, b.bonus",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(Assignment {
                employee: r.get(0)?,
                bonus: r.get(1)?,
                from: r.get(2)?,
                to: r.get(3)?,
                percent: r.get(4)?,
                amount: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Replaces the bonuses of one employee.
    pub fn assign_bonuses(
        &mut self,
        actor: &Actor,
        employee: i64,
        assignments: &[Assignment],
    ) -> Result<()> {
        let tx = self.write()?;
        let who = self.employee(employee)?;
        let bonuses = self.bonuses()?;
        tx.execute("DELETE FROM employee_bonus WHERE employee = ?1", [employee])?;
        tx.execute(
            "DELETE FROM employee_bonus_term WHERE employee = ?1",
            [employee],
        )?;
        for a in assignments {
            if !bonuses.iter().any(|b| b.id == a.bonus) {
                return Err(Error::UnknownRecord("Sporul"));
            }
            if a.from.zip(a.to).is_some_and(|(from, to)| to < from) {
                return Err(Error::InvalidPeriod);
            }
            if a.percent
                .is_some_and(|p| !(0..=100_000).contains(&p.units()))
            {
                return Err(Error::OutOfRange("Procent"));
            }
            whole_lei(a.amount.unwrap_or_default(), "Suma")?;
            tx.execute(
                "INSERT INTO employee_bonus VALUES (?1, ?2)",
                [employee, a.bonus],
            )?;
            tx.execute(
                "INSERT INTO employee_bonus_term VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![employee, a.bonus, a.from, a.to, a.percent, a.amount],
            )?;
        }
        log(&tx, actor, "sporuri salariat", &who.code)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn bonus_book(&self) -> Result<BonusBook> {
        Ok(BonusBook {
            bonuses: self.bonuses()?,
            rules: self
                .bonus_rules()?
                .into_iter()
                .map(|r| (r.bonus, r))
                .collect(),
            assignments: self.bonus_assignments()?,
        })
    }
}
