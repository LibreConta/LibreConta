//! "Decont de cheltuieli": the account of an advance over a period, as its holder justifies
//! it: what he got, what the papers show as spent and what he gave back.

use chrono::NaiveDate;
use serde::Serialize;

use crate::account::Symbol;
use crate::ledger::Ledger;
use crate::money::Money;
use crate::words::amount_in_words;
use crate::{Error, Result};

/// One justification paper.
#[derive(Debug, Clone, Serialize)]
pub struct ExpenseLine {
    pub entry: i64,
    pub date: NaiveDate,
    pub number: String,
    pub explanation: String,
    /// The account on the other side.
    pub account: Symbol,
    pub amount: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExpenseReport {
    /// The name of the account, which is the person for an analytic of 542.
    pub holder: String,
    /// What the holder still had from before the period. Negative: he was owed.
    pub carried: Money,
    /// The day of the first advance of the period.
    pub advance_date: Option<NaiveDate>,
    /// The carried balance and the advances received before the first expense.
    pub at_departure: Money,
    /// The advances received after it.
    pub during: Money,
    pub lines: Vec<ExpenseLine>,
    pub spent: Money,
    /// Money that went back to a cash or bank account, and the numbers of those papers.
    pub returned: Money,
    pub returns: Vec<String>,
    /// Exchange differences booked on an advance in currency.
    pub differences: Money,
    /// Positive: the holder has to give it back. Negative: the company owes it to him.
    pub left: Money,
    pub spent_words: String,
}

impl Ledger {
    /// The expense report of a register account between two days.
    pub fn expense_report(
        &self,
        account: &Symbol,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<ExpenseReport> {
        if to < from {
            return Err(Error::InvalidPeriod);
        }
        // The register gives the lines and the balance brought before the first of them.
        let register = self.cash_register(account, from, to)?;
        let begin = from.max(self.require_start()?.first_day());
        let carried = self
            .sums(begin, begin)?
            .get(account)
            .map_or(Money::ZERO, |s| s.prior.net());
        let mut report = ExpenseReport {
            holder: self.account(account)?.name,
            carried,
            advance_date: None,
            at_departure: carried,
            during: Money::ZERO,
            lines: Vec::new(),
            spent: Money::ZERO,
            returned: Money::ZERO,
            returns: Vec::new(),
            differences: Money::ZERO,
            left: Money::ZERO,
            spent_words: String::new(),
        };
        // What he got up to his first expense he took with him when he left.
        let spends = |credit: &Symbol, debit: &Symbol| {
            credit == account && !debit.as_str().starts_with('5') && !debit.belongs_to("665")
        };
        let first_expense = register
            .lines
            .iter()
            .filter(|l| spends(&l.entry.credit, &l.entry.debit))
            .map(|l| l.entry.date)
            .min();
        for line in register.lines {
            let entry = line.entry;
            let incoming = entry.debit == *account;
            let other = if incoming {
                &entry.credit
            } else {
                &entry.debit
            };
            if other.belongs_to(if incoming { "765" } else { "665" }) {
                report.differences += if incoming {
                    entry.amount
                } else {
                    -entry.amount
                };
            } else if incoming {
                report.advance_date.get_or_insert(entry.date);
                if first_expense.is_none_or(|day| entry.date <= day) {
                    report.at_departure += entry.amount;
                } else {
                    report.during += entry.amount;
                }
            } else if other.as_str().starts_with('5') {
                report.returned += entry.amount;
                if !entry.document.is_empty() {
                    report.returns.push(entry.document);
                }
            } else {
                report.spent += entry.amount;
                report.lines.push(ExpenseLine {
                    entry: entry.id,
                    date: entry.date,
                    number: entry.document,
                    explanation: entry.explanation,
                    account: other.clone(),
                    amount: entry.amount,
                });
            }
        }
        report.left = report.at_departure + report.during + report.differences
            - report.spent
            - report.returned;
        report.spent_words = amount_in_words(report.spent, None);
        Ok(report)
    }
}
