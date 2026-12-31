//! The account sheet and the sums of the trial balance in one foreign currency, and the
//! currency side of an entry typed in the journal. Amounts are those of `entry_fx`, signed as debits.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::account::{Sides, Symbol};
use crate::currency::{Rate, currency_code};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::period::year_start;
use crate::report::Sums;
use crate::{Error, Result};

/// The accounts that keep a balance in currency: money, partners and loans.
fn keeps_currency(account: &Symbol) -> bool {
    [
        "5124", "5125", "5314", "4", "16", "267", "508", "519", "542",
    ]
    .iter()
    .any(|p| account.as_str().starts_with(p))
}

#[derive(Debug, Clone, Serialize)]
pub struct CurrencyLine {
    /// The entry of the line.
    pub id: i64,
    pub date: NaiveDate,
    pub document: String,
    /// The account of the sheet, or its analytic, that the line is on.
    pub account: Symbol,
    pub counterpart: Symbol,
    pub explanation: String,
    pub rate: Rate,
    pub debit: Money,
    pub credit: Money,
    /// Debit minus credit after the line.
    pub balance: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct CurrencySheet {
    pub currencies: Vec<String>,
    pub opening: Money,
    pub lines: Vec<CurrencyLine>,
}

/// An entry with what each of its sides is in one currency.
pub(crate) struct CurrencyEntry {
    pub(crate) id: i64,
    pub(crate) date: NaiveDate,
    pub(crate) debit: (Symbol, Money),
    pub(crate) credit: (Symbol, Money),
}

impl Ledger {
    /// The currencies that the books hold amounts in.
    pub fn book_currencies(&self) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare(
            "SELECT currency FROM entry_fx UNION SELECT currency FROM opening_fx
             UNION SELECT currency FROM opening_currency ORDER BY 1",
        )?;
        let rows = statement.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The balance in currency of each account at the start of a day.
    pub(crate) fn currency_opening(
        &self,
        currency: &str,
        day: NaiveDate,
    ) -> Result<BTreeMap<Symbol, Money>> {
        let mut statement = self.conn.prepare(
            "SELECT account, sum(amount) FROM (
                 SELECT f.account, f.amount FROM entry_fx f JOIN entry e ON e.id = f.entry
                 WHERE f.currency = ?1 AND e.date < ?2
                 UNION ALL SELECT account, amount FROM opening_fx WHERE currency = ?1
                 -- The accounts that are not money have their sums only here.
                 UNION ALL SELECT account, debit_prior - credit_prior FROM opening_currency c
                     WHERE currency = ?1 AND NOT EXISTS
                         (SELECT 1 FROM opening_fx f WHERE f.account = c.account))
             GROUP BY account",
        )?;
        let rows = statement.query_map(params![currency, day], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The sheet of an account, with its analytics, in one currency.
    pub fn currency_sheet(
        &self,
        account: &Symbol,
        currency: &str,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<CurrencySheet> {
        let currencies = self.book_currencies()?;
        let mut opening = Money::ZERO;
        for (symbol, amount) in self.currency_opening(currency, from)? {
            if symbol.belongs_to(account.as_str()) {
                opening += amount;
            }
        }
        let mut statement = self.conn.prepare(
            "SELECT e.date, e.document, e.debit, e.credit, e.explanation, f.account, f.rate,
                 f.amount, e.id
             FROM entry_fx f JOIN entry e ON e.id = f.entry
             WHERE f.currency = ?1 AND e.date BETWEEN ?2 AND ?3 ORDER BY e.date, e.id",
        )?;
        let mut rows = statement.query(params![currency, from, to])?;
        let mut lines = Vec::new();
        let mut balance = opening;
        while let Some(row) = rows.next()? {
            let own: Symbol = row.get(5)?;
            if !own.belongs_to(account.as_str()) {
                continue;
            }
            let (debit_account, credit_account): (Symbol, Symbol) = (row.get(2)?, row.get(3)?);
            let amount: Money = row.get(7)?;
            balance += amount;
            let debited = debit_account == own;
            lines.push(CurrencyLine {
                id: row.get(8)?,
                date: row.get(0)?,
                document: row.get(1)?,
                account: own.clone(),
                counterpart: if debited {
                    credit_account
                } else {
                    debit_account
                },
                explanation: row.get(4)?,
                rate: row.get(6)?,
                debit: if debited { amount } else { Money::ZERO },
                credit: if debited { Money::ZERO } else { -amount },
                balance,
            });
        }
        Ok(CurrencySheet {
            currencies,
            opening,
            lines,
        })
    }

    /// The entries that have an amount in the currency. The amount belongs to the whole
    /// entry, as in the journal of the reference program, so an account that keeps no currency, like one of
    /// stock, takes that of the other side; one that is kept in another currency has none.
    pub(crate) fn currency_entries(
        &self,
        currency: &str,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<CurrencyEntry>> {
        let mut statement = self.conn.prepare(
            "SELECT e.id, e.date, e.debit, e.credit, d.currency, d.amount, c.currency, c.amount
             FROM entry e
             LEFT JOIN entry_fx d ON d.entry = e.id AND d.account = e.debit
             LEFT JOIN entry_fx c ON c.entry = e.id AND c.account = e.credit
             WHERE e.date BETWEEN ?2 AND ?3 AND ?1 IN (d.currency, c.currency)
             ORDER BY e.date, e.id",
        )?;
        let mut rows = statement.query(params![currency, from, to])?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            let (debit, credit): (Symbol, Symbol) = (row.get(2)?, row.get(3)?);
            let kept = |at: usize| -> Result<Option<(bool, Money)>> {
                let own: Option<String> = row.get(at)?;
                Ok(match own {
                    Some(own) => Some((own == currency, row.get(at + 1)?)),
                    None => None,
                })
            };
            let (of_debit, of_credit) = (kept(4)?, kept(6)?);
            // The amounts are signed as debits. One row stands for both sides when an entry
            // has the same account on both.
            let credited = of_credit.map(|(own, m)| (own, if debit == credit { m } else { -m }));
            let side = |own: Option<(bool, Money)>, other: Option<(bool, Money)>| match (own, other)
            {
                (Some((true, amount)), _) | (None, Some((true, amount))) => amount,
                _ => Money::ZERO,
            };
            entries.push(CurrencyEntry {
                id: row.get(0)?,
                date: row.get(1)?,
                debit: (debit, side(of_debit, credited)),
                credit: (credit, side(credited, of_debit)),
            });
        }
        Ok(entries)
    }

    /// The sums of a balance in one currency. Another year starts with what the accounts
    /// kept in the currency hold; the others, like those of stock, start again from zero.
    pub(crate) fn currency_sums(
        &self,
        currency: &str,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<BTreeMap<Symbol, Sums>> {
        let currency = currency_code(currency)?;
        let start = self.require_start()?;
        if to < from || year_start(from) != year_start(to) || to < start.first_day() {
            return Err(Error::InvalidPeriod);
        }
        let january = year_start(to);
        let mut sums: BTreeMap<Symbol, Sums> = BTreeMap::new();
        if january == start.year_start() {
            for line in self.opening_in_currency(&currency)? {
                let sum = sums.entry(line.account).or_default();
                (sum.initial, sum.prior) = (line.initial, line.prior);
            }
            // A balance given only as one amount, from the registers in currency.
            for (account, own, amount) in self.opening_fx()? {
                if own == currency && !sums.contains_key(&account) {
                    let sides = self.account(&account)?.function.split(amount);
                    let sum = sums.entry(account).or_default();
                    sum.prior = sides;
                    if start.is_january() {
                        sum.initial = sides;
                    }
                }
            }
        } else {
            for (account, net) in self.currency_opening(&currency, january)? {
                let sides = self.account(&account)?.function.split(net);
                let sum = sums.entry(account).or_default();
                (sum.initial, sum.prior) = (sides, sides);
            }
        }
        for entry in self.currency_entries(&currency, january, to)? {
            for (account, amount) in [
                (entry.debit.0, Sides::debit(entry.debit.1)),
                (entry.credit.0, Sides::credit(entry.credit.1)),
            ] {
                sums.entry(account)
                    .or_default()
                    .count(entry.date >= from, amount);
            }
        }
        sums.retain(|_, s| !s.is_empty());
        Ok(sums)
    }

    /// Keeps what an entry typed in the journal is in currency, on each of its accounts
    /// that keeps currency. A zero amount takes it away.
    pub fn set_entry_currency(
        &mut self,
        actor: &Actor,
        id: i64,
        currency: &str,
        rate: Rate,
        amount: Money,
    ) -> Result<()> {
        let tx = self.write()?;
        let entry = self.entry(id)?;
        self.require_free_entry(id)?;
        self.check_date(actor, entry.date)?;
        let linked: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM document_entry WHERE entry = ?1
                 UNION SELECT 1 FROM payment WHERE entry = ?1 OR vat_entry = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        if linked.is_some() {
            return Err(Error::Refused(
                "Valuta articolului vine din documentul sau din plata care l-a făcut",
            ));
        }
        tx.execute("DELETE FROM entry_fx WHERE entry = ?1", [id])?;
        if !amount.is_zero() {
            let currency = currency_code(currency)?;
            if rate.units() <= 0 {
                return Err(Error::OutOfRange("Curs"));
            }
            let sides = [(&entry.debit, amount), (&entry.credit, -amount)];
            let mut kept = 0;
            for (account, signed) in sides.into_iter().filter(|s| keeps_currency(s.0)) {
                tx.execute(
                    "INSERT INTO entry_fx VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![id, account, currency, signed, rate],
                )?;
                kept += 1;
            }
            if kept == 0 {
                return Err(Error::Refused(
                    "Niciunul dintre conturile articolului nu ține valută",
                ));
            }
        }
        log(&tx, actor, "valuta articolului", &format!("#{id} {amount}"))?;
        tx.commit()?;
        Ok(())
    }
}
