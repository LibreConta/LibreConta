//! Management situations: income, expenses, profit, collections and payments over time,
//! and the profit of each activity.

use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::catalog::GroupCategory;
use crate::ledger::Ledger;
use crate::money::Money;
use crate::stock::{Source, StockKind};
use crate::{Error, Result};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Point {
    /// `2026-01` for a month, `2026-01-05` for a day.
    pub period: String,
    pub income: Money,
    pub expense: Money,
    pub profit: Money,
    pub collections: Money,
    pub payments: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Series {
    pub daily: bool,
    pub points: Vec<Point>,
    pub total: Point,
}

/// What shares out the amounts that have no activity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Weight {
    #[default]
    Income,
    Expense,
    /// Nothing is shared out.
    None,
}

/// What one account of income or expense gives to an activity.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AccountPart {
    pub account: String,
    pub direct: Money,
    pub indirect: Money,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ActivityRow {
    pub code: String,
    pub name: String,
    pub direct_income: Money,
    pub direct_expense: Money,
    pub indirect_income: Money,
    pub indirect_expense: Money,
    pub profit: Money,
    pub accounts: Vec<AccountPart>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Activities {
    pub rows: Vec<ActivityRow>,
    /// Everything of the period, also what no activity takes.
    pub all: ActivityRow,
    pub total_income: Money,
    pub total_expense: Money,
    /// Set when no activity has anything of its own, so nothing can be shared out.
    pub unshared: bool,
}

/// Income and expenses come from classes 7 and 6, without the entries that close them.
/// Money that moves between cash and bank accounts is neither collected nor paid.
const DAILY: &str = "SELECT date,
    sum(CASE WHEN substr(credit, 1, 1) = '7' AND substr(debit, 1, 3) <> '121' THEN amount
             WHEN substr(debit, 1, 1) = '7' AND substr(credit, 1, 3) <> '121' THEN -amount
             ELSE 0 END),
    sum(CASE WHEN substr(debit, 1, 1) = '6' AND substr(credit, 1, 3) <> '121' THEN amount
             WHEN substr(credit, 1, 1) = '6' AND substr(debit, 1, 3) <> '121' THEN -amount
             ELSE 0 END),
    sum(CASE WHEN substr(debit, 1, 3) IN ('531', '512')
              AND substr(credit, 1, 3) NOT IN ('531', '512', '581') THEN amount ELSE 0 END),
    sum(CASE WHEN substr(credit, 1, 3) IN ('531', '512')
              AND substr(debit, 1, 3) NOT IN ('531', '512', '581') THEN amount ELSE 0 END)
    FROM entry WHERE date BETWEEN ?1 AND ?2 GROUP BY date ORDER BY date";

impl Ledger {
    pub fn management_series(&self, from: NaiveDate, to: NaiveDate) -> Result<Series> {
        if to < from || (to - from).num_days() > 3_660 {
            return Err(Error::InvalidPeriod);
        }
        let daily = (from.year(), from.month()) == (to.year(), to.month());
        let key = |date: NaiveDate| {
            date.format(if daily { "%Y-%m-%d" } else { "%Y-%m" })
                .to_string()
        };
        let mut points: BTreeMap<String, Point> = BTreeMap::new();
        let mut day = from;
        while day <= to {
            points.entry(key(day)).or_default().period = key(day);
            day = day.succ_opt().ok_or(Error::InvalidPeriod)?;
        }
        let mut statement = self.conn.prepare(DAILY)?;
        let rows = statement.query_map([from, to], |r| {
            Ok((
                r.get::<_, NaiveDate>(0)?,
                [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?],
            ))
        })?;
        let mut total = Point::default();
        for row in rows {
            let (date, [income, expense, collections, payments]): (_, [Money; 4]) = row?;
            let point = points.entry(key(date)).or_default();
            for sum in [point, &mut total] {
                sum.income += income;
                sum.expense += expense;
                sum.profit += income - expense;
                sum.collections += collections;
                sum.payments += payments;
            }
        }
        Ok(Series {
            daily,
            points: points.into_values().collect(),
            total,
        })
    }

    /// Direct amounts come from the entries with a chosen activity, from the invoice lines
    /// and the stock that they moved (the activity of the line, or else of the item or of
    /// the warehouse) and from the payroll. The rest of classes 6 and 7 is shared out by
    /// the chosen weight, account by account.
    pub fn activity_profit(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        weight: Weight,
    ) -> Result<Activities> {
        let total = self.management_series(from, to)?.total;
        let mut groups = self.groups(GroupCategory::Activities)?;
        groups.sort_by(|a, b| a.code.cmp(&b.code));
        let direct = self.direct_amounts(from, to)?;
        // Income and expense of the period, by account.
        let mut all: BTreeMap<String, Money> = BTreeMap::new();
        let mut statement = self.conn.prepare(
            "SELECT debit, credit, sum(amount) FROM entry
             WHERE date BETWEEN ?1 AND ?2 GROUP BY 1, 2",
        )?;
        let rows = statement.query_map([from, to], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        for row in rows {
            let (debit, credit, amount): (String, String, Money) = row?;
            for (account, amount) in results(&debit, &credit, amount) {
                *all.entry(account).or_default() += amount;
            }
        }
        for (_, account) in direct.keys() {
            all.entry(account.clone()).or_default();
        }

        let leaf: Vec<bool> = groups
            .iter()
            .map(|g| {
                let prefix = format!("{}.", g.code);
                !groups.iter().any(|other| other.code.starts_with(&prefix))
            })
            .collect();
        // The rows of an activity and of those under it.
        let under: Vec<Vec<usize>> = groups
            .iter()
            .map(|g| {
                let prefix = format!("{}.", g.code);
                (0..groups.len())
                    .filter(|&i| groups[i].id == g.id || groups[i].code.starts_with(&prefix))
                    .collect()
            })
            .collect();
        let own = |at: usize, account: &str| {
            direct
                .get(&(groups[at].id, account.to_owned()))
                .copied()
                .unwrap_or_default()
        };
        // The leaves take their part of what is shared by their own direct amounts.
        let weights: Vec<i64> = (0..groups.len())
            .map(|at| {
                let amount: Money = all
                    .keys()
                    .filter(|account| match weight {
                        Weight::Expense => account.starts_with('6'),
                        _ => account.starts_with('7'),
                    })
                    .map(|account| own(at, account))
                    .sum();
                if leaf[at] { amount.bani().max(0) } else { 0 }
            })
            .collect();
        let unshared = weight != Weight::None && weights.iter().all(|&w| w == 0);

        let mut rows: Vec<ActivityRow> = groups
            .iter()
            .map(|g| ActivityRow {
                code: g.code.clone(),
                name: g.name.clone(),
                ..ActivityRow::default()
            })
            .collect();
        let mut whole = ActivityRow {
            code: "0000".to_owned(),
            name: "Sume totale (+ nealocate)".to_owned(),
            ..ActivityRow::default()
        };
        for (account, &sum) in &all {
            let amounts: Vec<Money> = (0..groups.len()).map(|at| own(at, account)).collect();
            let mut shared = vec![Money::ZERO; groups.len()];
            if weight != Weight::None {
                // What an upper level holds goes down to the activities under it.
                for at in (0..groups.len()).filter(|&at| !leaf[at] && !amounts[at].is_zero()) {
                    let below: Vec<usize> =
                        under[at].iter().copied().filter(|&i| leaf[i]).collect();
                    let mut shares: Vec<i64> = below.iter().map(|&i| weights[i]).collect();
                    if shares.iter().all(|&w| w == 0) {
                        shares.fill(1);
                    }
                    for (&i, part) in below.iter().zip(split(amounts[at], &shares)?) {
                        shared[i] += part;
                    }
                }
                let rest = sum - amounts.iter().copied().sum::<Money>();
                if !unshared {
                    for (to, part) in shared.iter_mut().zip(split(rest, &weights)?) {
                        *to += part;
                    }
                }
            }
            let given: Money = amounts.iter().copied().sum();
            whole.add(account, given, sum - given);
            for (at, row) in rows.iter_mut().enumerate() {
                // An upper level counts its own amounts as direct, so they are not counted
                // again in what its activities took from it.
                let direct: Money = under[at].iter().map(|&i| amounts[i]).sum();
                let held: Money = under[at]
                    .iter()
                    .filter(|&&i| !leaf[i] && weight != Weight::None)
                    .map(|&i| amounts[i])
                    .sum();
                let indirect: Money = under[at].iter().map(|&i| shared[i]).sum();
                row.add(account, direct, indirect - held);
            }
        }
        Ok(Activities {
            rows,
            all: whole,
            total_income: total.income,
            total_expense: total.expense,
            unshared,
        })
    }

    /// The income and expenses that belong to an activity, by activity and account.
    fn direct_amounts(&self, from: NaiveDate, to: NaiveDate) -> Result<Direct> {
        let mut direct = Direct::new();
        // Entries with an activity chosen by hand, but not those of the stock step, whose
        // amounts come from the movements.
        let mut chosen = self.conn.prepare(
            "SELECT a.activity, e.debit, e.credit, e.amount FROM rest_entry_activity a
             JOIN entry e ON e.id = a.entry
             WHERE e.date BETWEEN ?1 AND ?2 AND NOT EXISTS (
                 SELECT 1 FROM closing_entry c JOIN closing_step s ON s.id = c.step
                 WHERE c.entry = e.id AND s.step = 'stock')
             UNION ALL
             SELECT p.activity, e.debit, e.credit, e.amount FROM payroll_activity p
             JOIN entry e ON e.id = p.entry
             WHERE e.date BETWEEN ?1 AND ?2
                 AND p.entry NOT IN (SELECT entry FROM rest_entry_activity)",
        )?;
        let rows = chosen.query_map([from, to], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        for row in rows {
            let (activity, debit, credit, amount): (i64, String, String, Money) = row?;
            for (account, amount) in results(&debit, &credit, amount) {
                *direct.entry((activity, account)).or_default() += amount;
            }
        }
        // Invoice lines, but not those whose entry was given to an activity by hand.
        let mut statement = self.conn.prepare(
            "SELECT coalesce(a.activity, i.activity, w.activity), l.account, sum(l.value)
             FROM document d JOIN document_line l ON l.document = d.id
             LEFT JOIN line_activity a ON a.line = l.id
             LEFT JOIN item i ON i.id = l.item LEFT JOIN warehouse w ON w.id = l.warehouse
             WHERE d.account IS NOT NULL AND d.date BETWEEN ?1 AND ?2
               AND coalesce(a.activity, i.activity, w.activity) IS NOT NULL
               AND substr(l.account, 1, 1) = CASE d.direction WHEN 'out' THEN '7' ELSE '6' END
               AND NOT EXISTS (
                   SELECT 1 FROM document_entry de
                   JOIN rest_entry_activity h ON h.entry = de.entry
                   JOIN entry e ON e.id = de.entry
                   WHERE de.document = d.id AND l.account IN (e.debit, e.credit))
             GROUP BY 1, 2",
        )?;
        let rows = statement.query_map([from, to], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        for row in rows {
            let (activity, account, value): (i64, String, Money) = row?;
            *direct.entry((activity, account)).or_default() += value;
        }
        // The cost of what was sold or consumed out of stock.
        let catalog = self.catalog()?;
        let chosen_lines = |sql: &str| -> Result<HashMap<i64, i64>> {
            let mut statement = self.conn.prepare(sql)?;
            let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let sold = chosen_lines("SELECT line, activity FROM line_activity")?;
        let consumed = chosen_lines("SELECT line, activity FROM stock_line_activity")?;
        for movement in self.stock_book(None)?.movements {
            let lines = match movement.source {
                Source::Sale => &sold,
                Source::Stock(StockKind::Consumption) => &consumed,
                _ => continue,
            };
            if movement.date < from || movement.date > to {
                continue;
            }
            let activity = lines.get(&movement.line).copied().or_else(|| {
                let item = catalog.items.get(&movement.item).and_then(|i| i.activity);
                item.or_else(|| catalog.warehouses.get(&movement.warehouse)?.activity)
            });
            let account = catalog
                .item_type(movement.item)?
                .expense_account
                .as_ref()
                .map(
                    |account| match catalog.warehouses.get(&movement.warehouse) {
                        Some(warehouse) => warehouse.analytic(account),
                        None => account.clone(),
                    },
                );
            if let (Some(activity), Some(account)) = (activity, account) {
                *direct.entry((activity, account.to_string())).or_default() -= movement.value.cost;
            }
        }
        Ok(direct)
    }
}

type Direct = BTreeMap<(i64, String), Money>;

/// What an entry means for the result: the account of income or expense and the amount. The
/// entries that close them into 121 mean nothing.
fn results(debit: &str, credit: &str, amount: Money) -> Vec<(String, Money)> {
    let mut found = Vec::new();
    for (account, other, class, sign) in [
        (credit, debit, '7', 1),
        (debit, credit, '7', -1),
        (debit, credit, '6', 1),
        (credit, debit, '6', -1),
    ] {
        if account.starts_with(class) && !other.starts_with("121") {
            found.push((account.to_owned(), if sign > 0 { amount } else { -amount }));
        }
    }
    found
}

impl ActivityRow {
    /// Adds the part of one account to the totals and to the list of accounts.
    fn add(&mut self, account: &str, direct: Money, indirect: Money) {
        if direct.is_zero() && indirect.is_zero() {
            return;
        }
        let sum = direct + indirect;
        if account.starts_with('7') {
            self.direct_income += direct;
            self.indirect_income += indirect;
            self.profit += sum;
        } else {
            self.direct_expense += direct;
            self.indirect_expense += indirect;
            self.profit -= sum;
        }
        self.accounts.push(AccountPart {
            account: account.to_owned(),
            direct,
            indirect,
        });
    }
}

/// `amount` in parts that follow the weights and add up to it.
fn split(amount: Money, weights: &[i64]) -> Result<Vec<Money>> {
    let mut rest: i64 = weights.iter().sum();
    let mut left = amount;
    weights
        .iter()
        .map(|&weight| {
            if weight == 0 {
                return Ok(Money::ZERO);
            }
            let part = left.scaled(weight, rest)?;
            left -= part;
            rest -= weight;
            Ok(part)
        })
        .collect()
}
