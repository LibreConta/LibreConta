//! The month-end revaluation of what is kept in foreign currency, and the closing steps
//! of the trade module.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;

use crate::account::{Function, Symbol};
use crate::currency::{Rate, in_lei};
use crate::delivery::piece;
use crate::document::Direction;
use crate::fx_treasury::is_currency_money;
use crate::ledger::{Actor, Entry, Ledger, NewEntry, insert_entry, log};
use crate::money::Money;
use crate::period::Month;
use crate::{Error, Result};

/// A closing step kept apart from the accounting ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TradeStep {
    Revaluation,
    Deferral,
}

impl TradeStep {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            TradeStep::Revaluation => "revaluation",
            TradeStep::Deferral => "deferral",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            TradeStep::Revaluation => "Calcul diferențe de curs",
            TradeStep::Deferral => "Înregistrare cheltuieli/venituri în avans",
        }
    }
}

/// The part of a delivery note that is not invoiced.
#[derive(Debug, Default)]
pub(crate) struct NoteLeft {
    pub foreign: Money,
    /// The lei booked by the note and not reversed, without revaluations.
    pub lei: Money,
    /// The revaluations already taken back by invoices.
    pub taken_back: Money,
}

/// An account with a balance in currency. The amounts are on the side of the account:
/// debit for an asset, credit for a liability.
#[derive(Debug, Clone, Serialize)]
pub struct RevaluationRow {
    pub account: Symbol,
    pub name: String,
    pub currency: String,
    pub rate: Rate,
    pub balance_fx: Money,
    pub balance_lei: Money,
    pub recomputed: Money,
    /// Positive for a loss, negative for a gain.
    pub difference: Money,
    /// The documents behind a partner account and what their booked lei grow by.
    #[serde(skip)]
    documents: Vec<(i64, Money)>,
}

/// A row of a month that was validated, and whether its difference was booked.
#[derive(Debug, Clone, Serialize)]
pub struct ValidatedRow {
    #[serde(flatten)]
    pub row: RevaluationRow,
    pub taken: bool,
}

impl Ledger {
    pub fn trade_step_done(&self, month: Month, step: TradeStep) -> Result<bool> {
        let sql = "SELECT 1 FROM trade_step WHERE month = ?1 AND step = ?2";
        Ok(self
            .conn
            .prepare(sql)?
            .exists(params![month.to_string(), step.code()])?)
    }

    /// The entries of a step of this module in the current month.
    pub fn trade_step_entries(&self, step: TradeStep) -> Result<Vec<Entry>> {
        self.trade_step_entries_of(self.current_month()?, step)
    }

    pub(crate) fn trade_step_entries_of(
        &self,
        month: Month,
        step: TradeStep,
    ) -> Result<Vec<Entry>> {
        let month = month.to_string();
        let mut statement = self.conn.prepare(
            "SELECT e.* FROM entry e JOIN trade_step_entry s ON s.entry = e.id
             WHERE s.month = ?1 AND s.step = ?2 ORDER BY e.id",
        )?;
        let rows = statement.query_map(params![month, step.code()], Entry::from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A step runs once a month, before income and expenses are closed.
    pub(crate) fn open_trade_step(&self, actor: &Actor, step: TradeStep) -> Result<Month> {
        let month = self.current_month()?;
        self.check_date(actor, month.last_day())?;
        if self.trade_step_done(month, step)? {
            return Err(Error::AlreadyValidated(month.title()));
        }
        self.require_open_expenses(month)?;
        Ok(month)
    }

    pub(crate) fn record_trade_step(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        month: Month,
        step: TradeStep,
        entries: &[NewEntry],
    ) -> Result<Vec<i64>> {
        tx.execute(
            "INSERT INTO trade_step VALUES (?1, ?2)",
            params![month.to_string(), step.code()],
        )?;
        let mut booked = Vec::new();
        for entry in entries {
            self.check_pair(&entry.debit, &entry.credit)?;
            let id = insert_entry(tx, entry, None)?;
            tx.execute(
                "INSERT INTO trade_step_entry VALUES (?1, ?2, ?3)",
                params![month.to_string(), step.code(), id],
            )?;
            booked.push(id);
        }
        log(tx, actor, "validare", &format!("{} {month}", step.label()))?;
        Ok(booked)
    }

    pub(crate) fn drop_trade_step(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        month: Month,
        step: TradeStep,
    ) -> Result<()> {
        let keys = params![month.to_string(), step.code()];
        tx.execute(
            "DELETE FROM entry WHERE id IN
                 (SELECT entry FROM trade_step_entry WHERE month = ?1 AND step = ?2)",
            keys,
        )?;
        tx.execute(
            "DELETE FROM trade_step WHERE month = ?1 AND step = ?2",
            keys,
        )?;
        log(
            tx,
            actor,
            "devalidare",
            &format!("{} {month}", step.label()),
        )
    }

    pub(crate) fn require_undo(&self, actor: &Actor, step: TradeStep) -> Result<Month> {
        let month = self.current_month()?;
        self.check_date(actor, month.last_day())?;
        if !self.trade_step_done(month, step)? {
            return Err(Error::NothingToUndo);
        }
        self.require_open_expenses(month)?;
        Ok(month)
    }

    pub(crate) fn has_trade_step(&self, month: Month) -> Result<bool> {
        Ok(self.trade_step_done(month, TradeStep::Revaluation)?
            || self.trade_step_done(month, TradeStep::Deferral)?)
    }

    /// Asks before income and expenses are closed without a step that has work to do.
    pub(crate) fn confirm_trade_steps(&self, actor: &Actor, month: Month) -> Result<()> {
        for (step, due) in [
            (TradeStep::Revaluation, self.revaluation_due(month)?),
            (TradeStep::Deferral, self.deferral_due(month)?),
        ] {
            if due && !self.trade_step_done(month, step)? {
                actor.confirm(format!(
                    "Operația „{}” nu este validată. Continuați fără ea?",
                    step.label()
                ))?;
            }
        }
        Ok(())
    }

    /// Whether something is held in currency at the end of the month.
    pub fn revaluation_due(&self, month: Month) -> Result<bool> {
        match self.revaluation_currencies(month) {
            Ok(currencies) => Ok(!currencies.is_empty()),
            // Mixed currencies stop the revaluation, not the rest of the closing.
            Err(Error::Report(_)) => Ok(true),
            Err(error) => Err(error),
        }
    }

    fn money_balances(&self, month: Month) -> Result<Vec<(Symbol, String, Money, Money)>> {
        let mut statement = self.conn.prepare(
            "SELECT account FROM entry_fx UNION SELECT account FROM opening_fx ORDER BY 1",
        )?;
        let accounts: Vec<Symbol> = statement
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let sums = self.sums(month.first_day(), month.last_day())?;
        let mut balances = Vec::new();
        let kept = |a: &Symbol| is_currency_money(a) || a.belongs_to("542");
        for account in accounts.into_iter().filter(kept) {
            // Lei mixed into an advance in currency would be written off as a difference.
            if account.belongs_to("542")
                && !self
                    .advance_lei(&account, Some(month.last_day()))?
                    .is_zero()
            {
                return Err(Error::Report(vec![format!(
                    "Contul {account} are sume în lei și în valută. Mutați sumele în lei pe alt \
                     analitic al contului 542"
                )]));
            }
            let held = self.currency_balance(&account, month.last_day())?;
            if held.len() > 1 {
                return Err(Error::Report(vec![format!(
                    "Contul {account} are operații în mai multe monede. Folosiți un analitic \
                     pentru fiecare monedă"
                )]));
            }
            let lei = sums
                .get(&account)
                .map_or(Money::ZERO, |s| (s.prior + s.current).net());
            if let Some((currency, amount)) = held.into_iter().next()
                && !(amount.is_zero() && lei.is_zero())
            {
                balances.push((account, currency, amount, lei));
            }
        }
        Ok(balances)
    }

    /// The documents still unpaid at the end of the month: id, unpaid in currency and
    /// booked lei.
    fn open_fx_documents(&self, month: Month) -> Result<Vec<(i64, String, Money, Money)>> {
        let mut statement = self.conn.prepare(
            "SELECT d.id, f.currency,
                 f.owed - (SELECT coalesce(sum(x.amount), 0) FROM payment p
                     JOIN payment_fx x ON x.payment = p.id
                     WHERE p.document = d.id AND p.date <= ?1),
                 d.owed - (SELECT coalesce(sum(amount), 0) FROM payment
                     WHERE document = d.id AND date <= ?1)
                 + (SELECT coalesce(sum(difference), 0) FROM revalued_document
                     WHERE document = d.id AND month < ?2)
                 - (SELECT coalesce(sum(x.revalued), 0) FROM payment p
                     JOIN payment_fx x ON x.payment = p.id
                     WHERE p.document = d.id AND p.date <= ?1)
             FROM document d JOIN document_fx f ON f.document = d.id
             WHERE f.owed IS NOT NULL AND d.date <= ?1 AND d.type <> 'A'
                 AND d.account NOT LIKE '5%'
             ORDER BY d.date, d.id",
        )?;
        let rows = statement.query_map(params![month.last_day(), month.to_string()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        let mut open: Vec<(i64, String, Money, Money)> = rows.collect::<rusqlite::Result<_>>()?;
        open.retain(|(_, _, unpaid, _)| !unpaid.is_zero());
        Ok(open)
    }

    /// The delivery notes in currency that are not invoiced in full at the end of the
    /// month: id, what is left in currency and its booked lei. 408 and 418 are revalued
    /// like the invoices; the advances on 409 and 419 are not (OMFP 1802/2014 pct. 316
    /// alin. (2)).
    fn open_fx_notes(&self, month: Month) -> Result<Vec<(i64, String, Money, Money)>> {
        let ids: Vec<(i64, String)> = self
            .conn
            .prepare(
                "SELECT d.id, f.currency FROM document d JOIN document_fx f ON f.document = d.id
                 WHERE d.type = 'A' AND d.account IS NOT NULL AND d.date <= ?1
                 ORDER BY d.date, d.id",
            )?
            .query_map([month.last_day()], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut open = Vec::new();
        for (id, currency) in ids {
            let left = self.note_left(id, month.last_day())?;
            let revalued: Money = self.conn.query_row(
                "SELECT coalesce(sum(difference), 0) FROM revalued_document
                 WHERE document = ?1 AND month < ?2",
                params![id, month.to_string()],
                |r| r.get(0),
            )?;
            if !left.foreign.is_zero() {
                let booked = left.lei + revalued - left.taken_back;
                open.push((id, currency, left.foreign, booked));
            }
        }
        Ok(open)
    }

    /// What the invoices up to a day have left of a note.
    pub(crate) fn note_left(&self, note: i64, day: chrono::NaiveDate) -> Result<NoteLeft> {
        let mut left = NoteLeft::default();
        let mut invoiced = self.conn.prepare(
            "SELECT coalesce(sum(i.quantity), 0), coalesce(sum(n.value + n.vat), 0),
                 coalesce(sum(r.amount), 0)
             FROM note_link n JOIN document_line i ON i.id = n.line
             JOIN document d ON d.id = i.document
             LEFT JOIN note_revaluation r ON r.line = n.line
             WHERE n.note_line = ?1 AND n.value IS NOT NULL AND d.date <= ?2",
        )?;
        for line in self.lines(note)? {
            let (pieces, reversed, taken_back): (i64, Money, Money) = invoiced
                .query_row(params![line.id, day], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
            let fx = self.line_fx(line.id)?.unwrap_or_default();
            let whole = line.quantity.units();
            let foreign = piece(fx.value + fx.vat, pieces, whole - pieces, whole)?;
            left.foreign += foreign;
            left.lei += line.total - reversed;
            left.taken_back += taken_back;
        }
        Ok(left)
    }

    /// The currencies held at the end of the month, with the stored closing rate of each.
    pub fn revaluation_currencies(&self, month: Month) -> Result<Vec<(String, Option<Rate>)>> {
        let mut currencies: Vec<String> = self
            .money_balances(month)?
            .into_iter()
            .map(|b| b.1)
            .chain(self.open_fx_documents(month)?.into_iter().map(|d| d.1))
            .chain(self.open_fx_notes(month)?.into_iter().map(|d| d.1))
            .collect();
        currencies.sort();
        currencies.dedup();
        currencies
            .into_iter()
            .map(|c| {
                let rate = self.closing_rate(&c, month)?.map(|r| r.rate);
                Ok((c, rate))
            })
            .collect()
    }

    /// Every account with a balance in currency at the end of the current month.
    pub fn revaluation(&self, rates: &BTreeMap<String, Rate>) -> Result<Vec<RevaluationRow>> {
        let month = self.current_month()?;
        let end = month.last_day();
        let rate_of = |currency: &str| {
            rates
                .get(currency)
                .copied()
                .filter(|r| r.units() > 0)
                .ok_or(Error::Report(vec![format!(
                    "Completați cursurile de referință: lipsește {currency}"
                )]))
        };
        let mut rows: BTreeMap<(Symbol, String), RevaluationRow> = BTreeMap::new();
        for (account, currency, amount, lei) in self.money_balances(month)? {
            let rate = rate_of(&currency)?;
            let found = self.account(&account)?;
            let sign = |m: Money| {
                if found.function == Function::Liability {
                    -m
                } else {
                    m
                }
            };
            let target = in_lei(amount, rate)?;
            rows.insert(
                (account.clone(), currency.clone()),
                RevaluationRow {
                    account,
                    name: found.name,
                    currency,
                    rate,
                    balance_fx: sign(amount),
                    balance_lei: sign(lei),
                    recomputed: sign(target),
                    difference: lei - target,
                    documents: Vec::new(),
                },
            );
        }
        let mut held = self.open_fx_documents(month)?;
        held.extend(self.open_fx_notes(month)?);
        for (id, currency, unpaid, booked) in held {
            let document = self.document(id)?;
            let later = "SELECT 1 FROM payment WHERE document = ?1 AND date > ?2";
            if self.conn.prepare(later)?.exists(params![id, end])? {
                return Err(Error::Report(vec![format!(
                    "Factura {} are plăți în lunile următoare. Ștergeți-le și refaceți-le după \
                     reevaluare",
                    document.header.number
                )]));
            }
            let Some(account) = document.account.clone() else {
                continue;
            };
            let rate = rate_of(&currency)?;
            let target = in_lei(unpaid, rate)?;
            let loss = match document.header.direction {
                Direction::In => target - booked,
                Direction::Out => booked - target,
            };
            let name = self.account(&account)?.name;
            let row = rows
                .entry((account.clone(), currency.clone()))
                .or_insert(RevaluationRow {
                    account,
                    name,
                    currency,
                    rate,
                    balance_fx: Money::ZERO,
                    balance_lei: Money::ZERO,
                    recomputed: Money::ZERO,
                    difference: Money::ZERO,
                    documents: Vec::new(),
                });
            row.balance_fx += unpaid;
            row.balance_lei += booked;
            row.recomputed += target;
            row.difference += loss;
            row.documents.push((id, target - booked));
        }
        Ok(rows.into_values().collect())
    }

    /// Books the differences of the chosen accounts on the last day of the month.
    pub fn close_revaluation(
        &mut self,
        actor: &Actor,
        rates: &BTreeMap<String, Rate>,
        accounts: &[Symbol],
    ) -> Result<Vec<Entry>> {
        let tx = self.write()?;
        let month = self.open_trade_step(actor, TradeStep::Revaluation)?;
        // Differences typed by hand would be booked a second time.
        let typed: i64 = self.conn.query_row(
            "SELECT count(*) FROM entry WHERE date BETWEEN ?1 AND ?2
                 AND (debit LIKE '665%' OR credit LIKE '765%')
                 AND id NOT IN (SELECT entry FROM closing_entry)
                 AND id NOT IN (SELECT difference FROM payment_fx WHERE difference IS NOT NULL)
                 AND id NOT IN (SELECT entry FROM document_entry)",
            [month.first_day(), month.last_day()],
            |r| r.get(0),
        )?;
        if typed > 0 {
            actor.confirm(format!(
                "În {} există {typed} articole de diferențe de curs introduse de mână (665 sau \
                 765). Calculul automat le-ar putea dubla. Continuați?",
                month.title()
            ))?;
        }
        let rows = self.revaluation(rates)?;
        let chosen: Vec<&RevaluationRow> = rows
            .iter()
            .filter(|r| accounts.contains(&r.account))
            .collect();
        let mut entries = Vec::new();
        for row in chosen.iter().filter(|r| !r.difference.is_zero()) {
            let loss = !row.difference.is_negative();
            let result: Symbol = self.exchange_account(loss)?;
            let (debit, credit) = if loss {
                (result, row.account.clone())
            } else {
                (row.account.clone(), result)
            };
            entries.push(NewEntry {
                date: month.last_day(),
                document: String::new(),
                debit,
                credit,
                amount: row.difference.abs(),
                explanation: format!("Reevaluare {} - {}", row.currency, row.name),
                kind: "Închidere".to_owned(),
            });
        }
        self.record_trade_step(&tx, actor, month, TradeStep::Revaluation, &entries)?;
        for row in &rows {
            tx.execute(
                "INSERT INTO revaluation_row
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    month.to_string(),
                    row.account,
                    row.currency,
                    row.name,
                    row.rate,
                    row.balance_fx,
                    row.balance_lei,
                    row.recomputed,
                    row.difference,
                    accounts.contains(&row.account)
                ],
            )?;
        }
        for row in &chosen {
            for (document, difference) in &row.documents {
                tx.execute(
                    "INSERT INTO revalued_document (month, document, difference, rate)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![month.to_string(), document, difference, row.rate],
                )?;
            }
        }
        tx.commit()?;
        self.trade_step_entries(TradeStep::Revaluation)
    }

    /// The table of a month as it was validated. A month that an earlier version validated has
    /// none.
    pub fn validated_revaluation(&self, month: Month) -> Result<Vec<ValidatedRow>> {
        let mut statement = self.conn.prepare(
            "SELECT account, name, currency, rate, balance_fx, balance_lei, recomputed,
                 difference, taken
             FROM revaluation_row WHERE month = ?1 ORDER BY account, currency",
        )?;
        let rows = statement.query_map([month.to_string()], |r| {
            Ok(ValidatedRow {
                row: RevaluationRow {
                    account: r.get(0)?,
                    name: r.get(1)?,
                    currency: r.get(2)?,
                    rate: r.get(3)?,
                    balance_fx: r.get(4)?,
                    balance_lei: r.get(5)?,
                    recomputed: r.get(6)?,
                    difference: r.get(7)?,
                    documents: Vec::new(),
                },
                taken: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn undo_revaluation(&mut self, actor: &Actor) -> Result<()> {
        let tx = self.write()?;
        let month = self.require_undo(actor, TradeStep::Revaluation)?;
        let used: Option<String> = tx
            .query_row(
                "SELECT d.number FROM revalued_document r JOIN document d ON d.id = r.document
                 JOIN payment p ON p.document = d.id JOIN payment_fx x ON x.payment = p.id
                 WHERE r.month = ?1 AND x.revalued <> 0 AND p.date > ?2 LIMIT 1",
                params![month.to_string(), month.last_day()],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(number) = used {
            return Err(Error::Report(vec![format!(
                "Factura {number} are plăți la cursul reevaluat. Ștergeți-le mai întâi"
            )]));
        }
        let reversed: Option<String> = tx
            .query_row(
                "SELECT d.number FROM revalued_document r
                 JOIN document_line o ON o.document = r.document
                 JOIN note_link n ON n.note_line = o.id AND n.value IS NOT NULL
                 JOIN note_revaluation v ON v.line = n.line
                 JOIN document_line i ON i.id = n.line JOIN document d ON d.id = i.document
                 WHERE r.month = ?1 AND v.amount <> 0 AND d.date > ?2 LIMIT 1",
                params![month.to_string(), month.last_day()],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(number) = reversed {
            return Err(Error::Report(vec![format!(
                "Factura {number} a reluat un aviz reevaluat. Devalidați-o mai întâi"
            )]));
        }
        tx.execute(
            "DELETE FROM revaluation_row WHERE month = ?1",
            [month.to_string()],
        )?;
        self.drop_trade_step(&tx, actor, month, TradeStep::Revaluation)?;
        tx.commit()?;
        Ok(())
    }

    /// A revalued document stays validated.
    pub(crate) fn require_not_revalued(&self, document: i64) -> Result<()> {
        let sql = "SELECT 1 FROM revalued_document WHERE document = ?1";
        if self.conn.prepare(sql)?.exists([document])? {
            return Err(Error::Refused(
                "Factura este reevaluată. Devalidați calculul diferențelor de curs",
            ));
        }
        Ok(())
    }
}
