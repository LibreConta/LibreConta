//! The opening data in a foreign currency: the same accounts and columns as in lei, with no
//! exchange rate. The lei stay in the lei columns; the currency sums stand beside them.
//!
//! For cash, banks and advances the net of the sums is also the balance in currency that the
//! registers and the revaluation start from (`opening_fx`), one currency for each analytic.

use std::collections::BTreeSet;

use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::{Sides, Symbol};
use crate::currency::currency_code;
use crate::fx_treasury::is_currency_money;
use crate::ledger::{Actor, Ledger, Opening, log};
use crate::money::Money;
use crate::period::Month;
use crate::{Error, Result};

/// The currencies that BNR publishes a rate for, the usual ones first.
const COMMON: [&str; 35] = [
    "EUR", "USD", "GBP", "CHF", "HUF", "AED", "AUD", "BRL", "CAD", "CNY", "CZK", "DKK", "EGP",
    "HKD", "IDR", "ILS", "INR", "ISK", "JPY", "KRW", "MDL", "MXN", "MYR", "NOK", "NZD", "PHP",
    "PLN", "RSD", "RUB", "SEK", "SGD", "THB", "TRY", "UAH", "ZAR",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpeningCurrency {
    pub account: Symbol,
    pub currency: String,
    pub initial: Sides,
    pub prior: Sides,
}

impl Ledger {
    /// The currencies to choose from, those with a rate or an amount in the books first.
    pub fn opening_currencies(&self) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare(
            "SELECT currency FROM exchange_rate UNION SELECT currency FROM opening_currency
             UNION SELECT currency FROM opening_fx ORDER BY 1",
        )?;
        let rows = statement.query_map([], |r| r.get(0))?;
        let mut list: Vec<String> = rows.collect::<rusqlite::Result<_>>()?;
        let known: BTreeSet<&str> = list.iter().map(String::as_str).collect();
        let others: Vec<String> = COMMON
            .into_iter()
            .filter(|c| !known.contains(c))
            .map(str::to_owned)
            .collect();
        list.extend(others);
        Ok(list)
    }

    /// The sums of one currency, account by account. A balance that was given only as one
    /// amount (from the currency registers) shows on the side of its sign.
    pub fn opening_in_currency(&self, currency: &str) -> Result<Vec<OpeningCurrency>> {
        let currency = currency_code(currency)?;
        let mut statement = self.conn.prepare(
            "SELECT account, debit_initial, credit_initial, debit_prior, credit_prior
             FROM opening_currency WHERE currency = ?1 ORDER BY account",
        )?;
        let rows = statement.query_map([&currency], |r| {
            Ok(OpeningCurrency {
                account: r.get(0)?,
                currency: currency.clone(),
                initial: Sides::new(r.get(1)?, r.get(2)?),
                prior: Sides::new(r.get(3)?, r.get(4)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Sets the sums of an account in a currency. Zero sums remove them.
    pub fn set_opening_currency(&mut self, actor: &Actor, line: &OpeningCurrency) -> Result<()> {
        let currency = currency_code(&line.currency)?;
        let tx = self.write()?;
        if self.start_month()?.is_some() {
            return Err(Error::AlreadyStarted);
        }
        self.account(&line.account)?;
        let held = is_currency_money(&line.account) || line.account.belongs_to("542");
        if held {
            let other: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM opening_fx WHERE account = ?1 AND currency <> ?2)",
                params![line.account, currency],
                |r| r.get(0),
            )?;
            if other && !(line.initial.is_zero() && line.prior.is_zero()) {
                return Err(Error::Invalid(format!(
                    "Contul {} are deja sold în altă monedă. Folosiți un analitic pentru fiecare \
                     monedă",
                    line.account
                )));
            }
        }
        store(&tx, line, &currency)?;
        if held {
            let net = line.prior.net();
            tx.execute(
                "DELETE FROM opening_fx WHERE account = ?1 AND currency = ?2",
                params![line.account, currency],
            )?;
            if !net.is_zero() {
                tx.execute(
                    "INSERT INTO opening_fx VALUES (?1, ?2, ?3)",
                    params![line.account, currency, net],
                )?;
            }
        }
        log(
            &tx,
            actor,
            "preluare sold în valută",
            &format!("{} {currency}", line.account),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The rules of the takeover for the currency sums: a January start has no sums of
    /// earlier months, and a currency amount without its lei is asked about.
    pub(crate) fn validate_opening_currency(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        start: Month,
        lei: &[Opening],
    ) -> Result<()> {
        let mut statement = tx.prepare(
            "SELECT account, currency, debit_initial, credit_initial, debit_prior, credit_prior
             FROM opening_currency ORDER BY account, currency",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(OpeningCurrency {
                account: r.get(0)?,
                currency: r.get(1)?,
                initial: Sides::new(r.get(2)?, r.get(3)?),
                prior: Sides::new(r.get(4)?, r.get(5)?),
            })
        })?;
        let mut unmatched = Vec::new();
        for line in rows.collect::<rusqlite::Result<Vec<_>>>()? {
            let mut line = line;
            if start.is_january() {
                if line.prior.is_zero() {
                    line.prior = line.initial;
                    store(tx, &line, &line.currency)?;
                } else if line.prior != line.initial {
                    return Err(Error::PriorInJanuary(line.account.to_string()));
                }
            }
            let own = lei
                .iter()
                .find(|o| o.account == line.account)
                .map_or(Money::ZERO, |o| o.prior.net());
            let held = line.prior.net();
            if !held.is_zero() && (own.is_zero() || own.is_negative() != held.is_negative()) {
                unmatched.push(format!("{} {} {}", line.account, held, line.currency));
            }
        }
        if !unmatched.is_empty() {
            actor.confirm(format!(
                "Solduri în valută fără sold corespunzător în lei: {}. Continuați?",
                unmatched.join("; ")
            ))?;
        }
        Ok(())
    }
}

/// Writes the four sums, or removes the row when all are zero.
pub(crate) fn store(tx: &Transaction<'_>, line: &OpeningCurrency, currency: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM opening_currency WHERE account = ?1 AND currency = ?2",
        params![line.account, currency],
    )?;
    if !(line.initial.is_zero() && line.prior.is_zero()) {
        tx.execute(
            "INSERT INTO opening_currency VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                line.account,
                currency,
                line.initial.debit,
                line.initial.credit,
                line.prior.debit,
                line.prior.credit
            ],
        )?;
    }
    Ok(())
}
