//! Taking over the books of before: invoices dated before the starting month, the
//! analytic balances of partners made from them, and the data of another company.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::params;

use crate::account::{Sides, Symbol};
use crate::company::Companies;
use crate::decimal::{Percent, Price};
use crate::document::{Deductibility, Direction, Document, DocumentHeader, NewLine, vat_groups};
use crate::ledger::{Actor, Ledger, Opening, log};
use crate::money::Money;
use crate::opening_currency::OpeningCurrency;
use crate::partner::PartnerKind;
use crate::period::Month;
use crate::{Error, Result};

impl Ledger {
    /// Whether the takeover balances hold something for this kind of partner, so there can
    /// be unpaid invoices of before.
    fn takes_over(&self, direction: Direction) -> Result<bool> {
        let synthetic = self.partner_synthetic(direction.partner_kind())?;
        Ok(self.opening()?.iter().any(|line| {
            line.account.belongs_to(synthetic.as_str())
                && !(line.initial.is_zero() && line.prior.is_zero())
        }))
    }

    /// Whether a document of this date belongs to the books of before the program.
    pub(crate) fn taken_over(&self, date: NaiveDate) -> Result<bool> {
        Ok(date < self.require_start()?.first_day())
    }

    /// A document may be dated before the starting month, to record what is still unpaid
    /// from then. Otherwise the rules of closed months apply.
    pub(crate) fn check_document_date(
        &self,
        actor: &Actor,
        direction: Direction,
        date: NaiveDate,
    ) -> Result<()> {
        if self.taken_over(date)? && self.takes_over(direction)? {
            Ok(())
        } else {
            self.check_date(actor, date)
        }
    }

    /// Spreads the balances of the supplier and customer accounts over the analytic
    /// accounts, from the validated invoices dated before `start`. Running it again gives
    /// the same result. Returns the number of analytic accounts.
    pub fn take_partner_balances(&mut self, actor: &Actor, start: Month) -> Result<usize> {
        if self.start_month()?.is_some() {
            return Err(Error::Refused(
                "Devalidați întâi preluarea datelor, apoi preluați soldurile terților",
            ));
        }
        let first = start.first_day();
        let mut unpaid: BTreeMap<(PartnerKind, Symbol), Money> = BTreeMap::new();
        {
            let mut statement = self.conn.prepare(
                "SELECT d.direction, d.account, d.owed - (SELECT coalesce(sum(amount), 0)
                     FROM payment WHERE document = d.id AND date < ?1)
                 FROM document d WHERE d.account IS NOT NULL AND d.date < ?1",
            )?;
            let mut rows = statement.query([first])?;
            while let Some(row) = rows.next()? {
                let direction: Direction = row.get(0)?;
                let account: Symbol = row.get(1)?;
                let amount: Money = row.get(2)?;
                *unpaid
                    .entry((direction.partner_kind(), account))
                    .or_default() += amount;
            }
        }
        if unpaid.is_empty() {
            return Err(Error::Refused(
                "Nu există facturi validate, datate înaintea lunii de începere",
            ));
        }
        let mut lines: BTreeMap<Symbol, Opening> = self
            .opening()?
            .into_iter()
            .map(|line| (line.account.clone(), line))
            .collect();
        let empty = |account: &Symbol| Opening {
            account: account.clone(),
            initial: Sides::default(),
            prior: Sides::default(),
        };
        let mut moved_accounts = 0;
        let mut differences = Vec::new();
        let mut changed = Vec::new();
        for kind in [PartnerKind::Supplier, PartnerKind::Customer] {
            let synthetic = self.partner_synthetic(kind)?;
            let mut total = empty(&synthetic);
            if let Some(line) = lines.get(&synthetic) {
                total = line.clone();
            }
            let mut moved = Money::ZERO;
            let mut touched = false;
            for ((of, account), amount) in &unpaid {
                // An invoice on the synthetic account itself has nothing to move.
                if *of != kind || *account == synthetic {
                    continue;
                }
                touched = true;
                moved_accounts += 1;
                moved += *amount;
                let side = match kind {
                    PartnerKind::Supplier => Sides::credit(*amount),
                    PartnerKind::Customer => Sides::debit(*amount),
                };
                let old = lines
                    .get(account)
                    .cloned()
                    .unwrap_or_else(|| empty(account));
                let new = Opening {
                    account: account.clone(),
                    initial: if start.is_january() {
                        side
                    } else {
                        Sides::default()
                    },
                    prior: side,
                };
                // The synthetic account gives up exactly what the analytic one gains.
                for (all, before, after) in [
                    (&mut total.initial, old.initial, new.initial),
                    (&mut total.prior, old.prior, new.prior),
                ] {
                    all.debit += before.debit - after.debit;
                    all.credit += before.credit - after.credit;
                }
                changed.push(new);
            }
            if !touched {
                continue;
            }
            let left = match kind {
                PartnerKind::Supplier => total.prior.credit - total.prior.debit,
                PartnerKind::Customer => total.prior.debit - total.prior.credit,
            };
            if !left.is_zero() {
                differences.push(format!(
                    "facturile de {moved} lei lasă în contul {synthetic} un sold de {left} lei"
                ));
            }
            lines.insert(synthetic, total.clone());
            changed.push(total);
        }
        if !differences.is_empty() {
            actor.confirm(format!(
                "Soldurile nu se potrivesc: {}. Continuați?",
                differences.join("; ")
            ))?;
        }
        // All lines change together: a half-done move would unbalance the takeover.
        let tx = self.write()?;
        for line in &changed {
            tx.execute("DELETE FROM opening WHERE account = ?1", [&line.account])?;
            if !(line.initial.is_zero() && line.prior.is_zero()) {
                tx.execute(
                    "INSERT INTO opening VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        line.account,
                        line.initial.debit,
                        line.initial.credit,
                        line.prior.debit,
                        line.prior.credit
                    ],
                )?;
            }
        }
        log(
            &tx,
            actor,
            "preluare solduri terți",
            &format!("{moved_accounts} conturi analitice"),
        )?;
        tx.commit()?;
        Ok(moved_accounts)
    }
}

impl Ledger {
    /// What was still unpaid of a document at the end of a day.
    fn unpaid_at(&self, document: &Document, end: NaiveDate) -> Result<Money> {
        let paid: Money = self.conn.query_row(
            "SELECT coalesce(sum(amount), 0) FROM payment WHERE document = ?1 AND date <= ?2",
            params![document.id, end],
            |r| r.get(0),
        )?;
        Ok(document.owed - paid)
    }

    /// The unpaid part of a document as lines to take over, one for each VAT rate: cash VAT
    /// still has to become due, and the journal and the return have to see the rates. A
    /// document whose VAT is not part of the debt, as under reverse charge, gives one line
    /// without VAT.
    fn unpaid_lines(
        &self,
        document: &Document,
        end: NaiveDate,
        unpaid: Money,
    ) -> Result<Vec<NewLine>> {
        let account: Symbol = match document.header.direction {
            Direction::In => "628",
            Direction::Out => "704",
        }
        .parse()?;
        let line = |name: String, rate, value: Money, vat: Money, deductibility| {
            Ok::<_, Error>(NewLine {
                name,
                account: Some(account.clone()),
                quantity: "1".parse()?,
                price: Price::from_units(value.bani().checked_mul(100).ok_or(Error::TooLarge)?),
                rate: Some(rate),
                value: Some(value),
                vat: Some(vat),
                total: Some(value + vat),
                deductibility,
                ..NewLine::default()
            })
        };
        if document.owed != document.total {
            let whole = line(
                "Sold".to_owned(),
                Percent::ZERO,
                unpaid,
                Money::ZERO,
                Deductibility::Full,
            )?;
            return Ok(vec![whole]);
        }
        let mut lines = Vec::new();
        // Shares of the running sums, so that the parts add up to what is unpaid.
        let (mut total, mut vat) = (Money::ZERO, Money::ZERO);
        let (mut given_total, mut given_vat) = (Money::ZERO, Money::ZERO);
        for group in vat_groups(&self.lines(document.id)?)? {
            let (left_total, left_vat) = if document.cash_vat() {
                // What the payments have not yet made due, as recorded for each of them.
                let (paid_total, paid_vat): (Money, Money) = self.conn.query_row(
                    "SELECT coalesce(sum(v.total), 0), coalesce(sum(v.vat), 0)
                     FROM payment_vat v JOIN payment p ON p.id = v.payment
                     WHERE p.document = ?1 AND p.date <= ?2 AND v.rate = ?3
                         AND v.deductibility = ?4",
                    params![document.id, end, group.rate, group.deductibility.code()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                (group.total - paid_total, group.vat - paid_vat)
            } else {
                total += group.total;
                vat += group.vat;
                let upto_total = total.scaled(unpaid.bani(), document.owed.bani())?;
                let upto_vat = vat.scaled(unpaid.bani(), document.owed.bani())?;
                let part = (upto_total - given_total, upto_vat - given_vat);
                (given_total, given_vat) = (upto_total, upto_vat);
                part
            };
            if left_total.is_zero() && left_vat.is_zero() {
                continue;
            }
            let rate = group.rate.to_string();
            let rate = rate.trim_end_matches('0').trim_end_matches('.');
            lines.push(line(
                format!("Sold cota {rate}%"),
                group.rate,
                left_total - left_vat,
                left_vat,
                group.deductibility,
            )?);
        }
        Ok(lines)
    }

    /// Takes the whole content of other books, in one step.
    fn replace_with(&mut self, other: &Ledger) -> Result<()> {
        rusqlite::backup::Backup::new(&other.conn, &mut self.conn)?.run_to_completion(
            512,
            std::time::Duration::from_millis(20),
            None,
        )?;
        Ok(())
    }
}

impl Companies {
    /// Fills an empty company with the accounts, balances, partners and unpaid invoices of
    /// another one, as they stand at the end of the year before `start`.
    pub fn take_over(&self, actor: &Actor, code: &str, source: &str, start: Month) -> Result<()> {
        if code == source {
            return Err(Error::Refused("Alegeți altă societate decât cea curentă"));
        }
        if !start.is_january() {
            return Err(Error::Refused(
                "Preluarea din altă societate se face cu luna ianuarie",
            ));
        }
        let from = self.ledger(source)?;
        let mut target = self.ledger(code)?;
        // Everything is built on a copy, so a refusal leaves the new company empty.
        let mut into = target.scratch()?;
        let used = "SELECT 1 FROM partner UNION ALL SELECT 1 FROM opening
                    UNION ALL SELECT 1 FROM entry UNION ALL SELECT 1 FROM document";
        if into.start_month()?.is_some() || into.conn.prepare(used)?.exists([])? {
            return Err(Error::Refused(
                "Preluarea din altă societate se face într-o societate nouă, fără date",
            ));
        }
        from.require_start()?;
        let end = start.first_day().pred_opt().ok_or(Error::InvalidPeriod)?;
        let in_currency: bool = from.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM document d JOIN document_fx f ON f.document = d.id
             WHERE d.date <= ?1 AND f.owed IS NOT NULL)",
            [end],
            |r| r.get(0),
        )?;
        actor.confirm(format!(
            "Se preiau din societatea {source} soldurile la {}, terții și facturile neachitate. \
             {}Continuați?",
            end.format("%d.%m.%Y"),
            if in_currency {
                "Facturile în valută se preiau în lei. "
            } else {
                ""
            }
        ))?;
        let sure = Actor {
            confirmed: true,
            ..actor.clone()
        };

        for account in from.accounts()? {
            if into.account(&account.symbol).is_err() {
                into.add_account(&sure, &account)?;
            }
        }
        let balances: Vec<(Symbol, i64)> = {
            let mut statement = from.conn.prepare(
                "SELECT account, sum(amount) FROM (
                     SELECT account, debit_prior - credit_prior AS amount FROM opening
                     UNION ALL SELECT debit, amount FROM entry WHERE date <= ?1
                     UNION ALL SELECT credit, -amount FROM entry WHERE date <= ?1
                 ) GROUP BY account HAVING sum(amount) <> 0 ORDER BY account",
            )?;
            let rows = statement.query_map([end], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if balances
            .iter()
            .any(|(a, _)| a.as_str().starts_with(['6', '7']))
        {
            return Err(Error::Refused(
                "Societatea sursă are venituri și cheltuieli neînchise la sfârșitul anului",
            ));
        }
        for (account, net) in balances {
            let net = Money::from_bani(net);
            let side = if net.is_negative() {
                Sides::credit(-net)
            } else {
                Sides::debit(net)
            };
            let line = Opening {
                account,
                initial: side,
                prior: side,
            };
            into.set_opening(&sure, &line)?;
        }

        // The balances in currency of the accounts, at the same day.
        for currency in from.book_currencies()? {
            for (account, amount) in from.currency_opening(&currency, start.first_day())? {
                if amount.is_zero() {
                    continue;
                }
                let side = if amount.is_negative() {
                    Sides::credit(-amount)
                } else {
                    Sides::debit(amount)
                };
                let line = OpeningCurrency {
                    account,
                    currency: currency.clone(),
                    initial: side,
                    prior: side,
                };
                into.set_opening_currency(&sure, &line)?;
            }
        }

        // Partners keep their codes and accounts; lists they point to are not copied.
        let mut ids = BTreeMap::new();
        for kind in [PartnerKind::Supplier, PartnerKind::Customer] {
            for partner in from.partners(kind)? {
                let old = partner.id;
                let copy = crate::partner::Partner {
                    id: 0,
                    agent: None,
                    group: None,
                    ..partner
                };
                ids.insert(old, into.save_partner(&sure, kind, None, &copy)?.id);
            }
        }
        into.validate_opening(&sure, start)?;

        for direction in [Direction::In, Direction::Out] {
            for document in from.documents(direction, &Default::default())? {
                if !document.validated || document.header.date > end {
                    continue;
                }
                // The balances are those of that day, so the invoices must be too.
                let unpaid = from.unpaid_at(&document, end)?;
                if unpaid.is_zero() {
                    continue;
                }
                let lines = from.unpaid_lines(&document, end, unpaid)?;
                let partner = ids
                    .get(&document.header.partner)
                    .copied()
                    .ok_or(Error::UnknownRecord("Terțul"))?;
                let header = DocumentHeader {
                    partner,
                    agent: None,
                    // Only the unpaid part is left, so the type no longer matters.
                    kind: String::new(),
                    ..document.header
                };
                let made = into.save_document(&sure, None, &header)?;
                for line in &lines {
                    into.save_line(&sure, made.id, None, line)?;
                }
                into.validate_documents(&sure, &[made.id])?;
                // The entries of a payment go to the account of the source invoice.
                into.conn.execute(
                    "UPDATE document SET account = ?2 WHERE id = ?1",
                    params![made.id, document.account],
                )?;
            }
        }
        into.note(actor, "preluare din altă societate", source)?;
        target.replace_with(&into)
    }
}
