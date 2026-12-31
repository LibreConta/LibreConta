//! Cash and bank in foreign currency, and the payments of documents in currency.
//!
//! A payment books what it settles at the rate at which the debt is booked. The lei that
//! really moved give the exchange difference, booked as its own entry on the
//! exchange accounts of "Conturi automate".

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::{Sides, Symbol};
use crate::currency::{Rate, currency_code, in_currency, in_lei};
use crate::document::{Direction, Document};
use crate::ledger::{Actor, Ledger, NewEntry, confirm_vat, insert_entry, log};
use crate::money::Money;
use crate::opening_currency::OpeningCurrency;
use crate::partner::PartnerKind;
use crate::period::year_start;
use crate::treasury::{RegisterDay, RegisterLine, check_amount, kind_of};
use crate::{Error, Result};

/// Cash and bank accounts that keep a currency.
pub(crate) fn is_currency_money(account: &Symbol) -> bool {
    account.belongs_to("5314") || account.belongs_to("5124")
}

fn yes() -> bool {
    true
}

/// Advances are kept in lei or in currency, one of the two on each account of 542.
fn is_advance(account: &Symbol) -> bool {
    account.belongs_to("542")
}

/// What a currency register shows of one day in one currency.
#[derive(Debug, Clone, Serialize)]
pub struct CurrencyMovement {
    pub currency: String,
    pub opening: Money,
    pub receipts: Money,
    pub payments: Money,
    pub closing: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct CurrencyDay {
    /// The booked lei of the day.
    #[serde(flatten)]
    pub lei: RegisterDay,
    /// One entry when the account keeps one currency, as it should.
    pub currencies: Vec<CurrencyMovement>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CurrencyRegisterLine {
    #[serde(flatten)]
    pub line: RegisterLine,
    /// The amount is signed like the lei one. Empty for an exchange difference.
    pub fx: Option<EntryCurrency>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CurrencyRegister {
    pub days: Vec<CurrencyDay>,
    pub lines: Vec<CurrencyRegisterLine>,
}

/// The smaller of the two in size.
pub(crate) fn smaller(a: Money, b: Money) -> Money {
    if a.abs() < b.abs() { a } else { b }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FxPayment {
    pub date: NaiveDate,
    pub account: Symbol,
    /// In the currency of the account: lei for a lei account.
    pub amount: Money,
    /// The currency of the account, when it keeps one. Else that of the document.
    #[serde(default)]
    pub currency: Option<String>,
    /// The rate of the payment.
    #[serde(default)]
    pub rate: Option<Rate>,
    /// What is settled in the currency of the document. The amount when both match.
    #[serde(default)]
    pub settled: Option<Money>,
    #[serde(default)]
    pub number: String,
    /// Books the exchange difference.
    #[serde(default = "yes")]
    pub differences: bool,
    #[serde(default)]
    pub difference_account: Option<Symbol>,
}

/// An entry typed in a cash or bank register in currency.
#[derive(Debug, Clone, Deserialize)]
pub struct FxCashLine {
    pub account: Symbol,
    pub date: NaiveDate,
    #[serde(default)]
    pub number: String,
    pub currency: String,
    /// The stored rate of the date when empty.
    #[serde(default)]
    pub rate: Option<Rate>,
    pub debit: Symbol,
    pub credit: Symbol,
    /// In the currency.
    pub amount: Money,
    #[serde(default)]
    pub explanation: String,
    #[serde(default)]
    pub partner: Option<i64>,
    #[serde(default)]
    pub settle: Vec<FxAllocation>,
    #[serde(default)]
    pub project: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FxAllocation {
    pub document: i64,
    /// In the currency of the document.
    pub amount: Money,
    /// In the currency of the line, needed when it differs.
    #[serde(default)]
    pub paid: Option<Money>,
}

/// The currency side of one payment of a document.
#[derive(Debug, Clone, Serialize)]
pub struct FxSettlement {
    pub id: i64,
    pub date: NaiveDate,
    pub number: String,
    pub account: Option<Symbol>,
    pub settled: Money,
    /// The booked lei and the lei that moved.
    pub booked: Money,
    pub cash: Money,
}

/// The currency of one entry, as the journal shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntryCurrency {
    pub currency: String,
    pub rate: Rate,
    pub amount: Money,
}

struct Link<'a> {
    document: &'a Document,
    date: NaiveDate,
    money: &'a Symbol,
    /// The entry that moved the money.
    entry: i64,
    settled: Money,
    cash: Money,
    differences: bool,
    difference_account: Option<&'a Symbol>,
}

impl Ledger {
    /// What the entry with the partner takes of a payment: all that was booked, and the
    /// exchange difference corrects the money account. An account in lei never shows more
    /// than the lei that moved, as on the statement of the bank.
    fn main_part(&self, money: &Symbol, cash: Money, booked: Money) -> Result<Money> {
        Ok(if self.keeps_money_currency(money)? {
            booked
        } else {
            smaller(cash, booked)
        })
    }

    pub fn entry_currency(&self, entry: i64) -> Result<Option<EntryCurrency>> {
        // The partner side first, then the money account.
        Ok(self
            .conn
            .query_row(
                "SELECT currency, rate, abs(amount) FROM entry_fx WHERE entry = ?1
                 ORDER BY account LIMIT 1",
                [entry],
                |r| {
                    Ok(EntryCurrency {
                        currency: r.get(0)?,
                        rate: r.get(1)?,
                        amount: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    /// The currency of each entry of an interval that has one, as `entry_currency`.
    pub fn entry_currencies(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<BTreeMap<i64, EntryCurrency>> {
        let mut statement = self.conn.prepare(
            "SELECT f.entry, f.currency, f.rate, abs(f.amount) FROM entry_fx f
             JOIN entry e ON e.id = f.entry WHERE e.date BETWEEN ?1 AND ?2
             ORDER BY f.entry, f.account",
        )?;
        let mut rows = statement.query([from, to])?;
        let mut found = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let currency = EntryCurrency {
                currency: row.get(1)?,
                rate: row.get(2)?,
                amount: row.get(3)?,
            };
            found.entry(row.get(0)?).or_insert(currency);
        }
        Ok(found)
    }

    /// The rate at which what is unpaid is booked: of the last revaluation, else of the
    /// document.
    pub fn booked_rate(&self, document: i64) -> Result<Rate> {
        let revalued: Option<Rate> = self
            .conn
            .query_row(
                "SELECT rate FROM revalued_document WHERE document = ?1
                 ORDER BY month DESC LIMIT 1",
                [document],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(rate) = revalued {
            return Ok(rate);
        }
        let fx = self
            .document_fx(document)?
            .ok_or(Error::UnknownRecord("Documentul în valută"))?;
        Ok(match self.document(document)?.header.direction {
            Direction::In => fx.reception_rate,
            Direction::Out => fx.rate,
        })
    }

    /// The booked lei of a part of what is unpaid: of the document and of revaluations.
    pub(crate) fn booked_share(
        &self,
        document: &Document,
        settled: Money,
    ) -> Result<(Money, Money)> {
        let unpaid = self.unpaid_fx(document.id)?;
        let revalued: Money = self.conn.query_row(
            "SELECT (SELECT coalesce(sum(difference), 0) FROM revalued_document
                     WHERE document = ?1)
                  - (SELECT coalesce(sum(f.revalued), 0) FROM payment_fx f
                     JOIN payment p ON p.id = f.payment WHERE p.document = ?1)",
            [document.id],
            |r| r.get(0),
        )?;
        if settled == unpaid || unpaid.is_zero() {
            Ok((document.unpaid, revalued))
        } else {
            let share = |amount: Money| amount.scaled(settled.bani(), unpaid.bani());
            Ok((share(document.unpaid)?, share(revalued)?))
        }
    }

    /// Links a payment of a document in currency and books its exchange difference.
    fn link_fx(&self, tx: &Transaction<'_>, link: &Link<'_>) -> Result<()> {
        let document = link.document;
        let header = &document.header;
        let partner = document
            .account
            .clone()
            .ok_or_else(|| Error::NotValidated(header.number.clone()))?;
        let (historic, revalued) = self.booked_share(document, link.settled)?;
        let booked = historic + revalued;
        let excess = link.cash - booked;
        let mut difference = None;
        if link.differences && !excess.is_zero() {
            let over = link.cash.abs() > booked.abs();
            let amount = if over { excess } else { -excess };
            let paying = header.direction == Direction::In;
            // Paying more or collecting less is a loss.
            let loss = paying == over;
            let result: Symbol = match link.difference_account {
                Some(account) => account.clone(),
                None => self.exchange_account(loss)?,
            };
            let whole = over || self.keeps_money_currency(link.money)?;
            let other = if whole { link.money } else { &partner };
            let (debit, credit) = if loss {
                (result, other.clone())
            } else {
                (other.clone(), result)
            };
            self.check_pair(&debit, &credit)?;
            let entry = NewEntry {
                date: link.date,
                document: self.entry(link.entry)?.document,
                debit,
                credit,
                amount,
                explanation: format!("Dif. curs {}", document.partner_name),
                kind: money_kind(link.money),
            };
            difference = Some(insert_entry(tx, &entry, None)?);
        }
        let cash = Some((link.money, link.entry));
        self.add_payment(tx, document, link.date, historic, cash, None)?;
        let payment: i64 = tx.query_row("SELECT max(id) FROM payment", [], |r| r.get(0))?;
        tx.execute(
            "INSERT INTO payment_fx VALUES (?1, ?2, ?3, ?4, ?5)",
            params![payment, link.settled, revalued, link.cash, difference],
        )?;
        Ok(())
    }

    /// What the payment window starts with.
    pub fn fx_payment_defaults(&self, id: i64) -> Result<FxPayment> {
        let document = self.document(id)?;
        let header = &document.header;
        if !document.validated {
            return Err(Error::NotValidated(header.number.clone()));
        }
        let currency = self
            .currency_of(id)?
            .ok_or(Error::UnknownRecord("Documentul în valută"))?;
        let last: Option<Symbol> = self
            .conn
            .query_row(
                "SELECT p.account FROM payment p JOIN payment_fx f ON f.payment = p.id
                 JOIN document d ON d.id = p.document
                 WHERE d.partner = ?1 AND p.account IS NOT NULL ORDER BY p.id DESC LIMIT 1",
                [header.partner],
                |r| r.get(0),
            )
            .optional()?;
        Ok(FxPayment {
            date: header.date,
            account: match last {
                Some(account) => account,
                None => "5314".parse()?,
            },
            amount: self.unpaid_fx(id)?,
            currency: Some(currency),
            rate: Some(self.booked_rate(id)?),
            settled: None,
            number: header.number.clone(),
            differences: true,
            difference_account: None,
        })
    }

    /// Pays or collects a document in currency.
    pub fn pay_fx(&mut self, actor: &Actor, id: i64, new: &FxPayment) -> Result<()> {
        let tx = self.write()?;
        let document = self.document(id)?;
        let header = &document.header;
        let (Some(partner), Some(currency)) = (document.account.clone(), self.currency_of(id)?)
        else {
            return Err(Error::NotValidated(header.number.clone()));
        };
        self.require_treasury(&new.account)?;
        self.check_date(actor, new.date)?;
        // A first payment from an advance account makes it one in currency.
        let in_currency_account = self.keeps_money_currency(&new.account)?
            || is_advance(&new.account)
                && new.currency.is_some()
                && self.advance_lei(&new.account, None)?.is_zero();
        let money = if in_currency_account {
            Some(match &new.currency {
                Some(code) => currency_code(code)?,
                None => currency.clone(),
            })
        } else {
            None
        };
        let booked = self.booked_rate(id)?;
        let rate = new.rate.unwrap_or(booked);
        if rate.units() <= 0 {
            return Err(Error::OutOfRange("Curs"));
        }
        let cash = match &money {
            Some(_) => in_lei(new.amount, rate)?,
            None => new.amount,
        };
        let settled = match (new.settled, &money) {
            (Some(settled), _) => settled,
            (None, Some(code)) if *code == currency => new.amount,
            (None, None) => in_currency(cash, rate)?,
            (None, Some(_)) => return Err(Error::MissingField("Sumă stinsă")),
        };
        check_amount(settled, self.unpaid_fx(id)?)?;
        let (historic, revalued) = self.booked_share(&document, settled)?;
        let main = if new.differences {
            self.main_part(&new.account, cash, historic + revalued)?
        } else {
            cash
        };
        let paying = header.direction == Direction::In;
        let (debit, credit, what) = if paying {
            (partner.clone(), new.account.clone(), "Achit.")
        } else {
            (new.account.clone(), partner.clone(), "Încas.")
        };
        self.check_pair(&debit, &credit)?;
        let entry = NewEntry {
            date: new.date,
            document: new.number.trim().to_owned(),
            debit,
            credit,
            amount: main,
            explanation: format!("{what} {} nr.: {}", document.partner_name, header.number),
            kind: money_kind(&new.account),
        };
        let entry = insert_entry(&tx, &entry, None)?;
        let sign = |amount: Money, debit: bool| if debit { amount } else { -amount };
        add_entry_fx(
            &tx,
            entry,
            &partner,
            &currency,
            sign(settled, paying),
            booked,
        )?;
        if let Some(code) = &money {
            let at = if *code == currency { booked } else { rate };
            add_entry_fx(
                &tx,
                entry,
                &new.account,
                code,
                sign(new.amount, !paying),
                at,
            )?;
        }
        let link = Link {
            document: &document,
            date: new.date,
            money: &new.account,
            entry,
            settled,
            cash,
            differences: new.differences,
            difference_account: new.difference_account.as_ref(),
        };
        self.link_fx(&tx, &link)?;
        let detail = format!("{} {} {currency}", header.number, settled);
        log(&tx, actor, "plată / încasare în valută", &detail)?;
        tx.commit()?;
        Ok(())
    }

    /// An entry of a register in currency, which may settle documents of a partner.
    pub fn add_fx_line(&mut self, actor: &Actor, line: &FxCashLine) -> Result<i64> {
        let tx = self.write()?;
        let id = self.put_fx_cash_line(&tx, actor, line)?;
        tx.commit()?;
        Ok(id)
    }

    /// Puts another line in the place of one of a register in currency. A line that settles
    /// documents is deleted and typed again, so that no link goes unseen.
    pub fn change_fx_line(&mut self, actor: &Actor, id: i64, line: &FxCashLine) -> Result<i64> {
        let tx = self.write()?;
        if !self.cash_line_settlement(id)?.is_empty() {
            return Err(Error::Refused(
                "Linia stinge documente. Ștergeți-o și adăugați-o din nou",
            ));
        }
        self.drop_cash_line(&tx, actor, id)?;
        let id = self.put_fx_cash_line(&tx, actor, line)?;
        tx.commit()?;
        Ok(id)
    }

    /// `add_fx_line` inside a transaction of the caller.
    pub(crate) fn put_fx_cash_line(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        line: &FxCashLine,
    ) -> Result<i64> {
        self.require_treasury(&line.account)?;
        if !self.takes_currency(&line.account)? {
            return Err(Error::Refused(
                "Alegeți un cont de casă, de bancă în valută sau 542",
            ));
        }
        let receipt = line.debit == line.account;
        if receipt == (line.credit == line.account) {
            return Err(Error::Refused(
                "Unul dintre conturi trebuie să fie contul de trezorerie ales",
            ));
        }
        let currency = currency_code(&line.currency)?;
        self.check_date(actor, line.date)?;
        let rate = self.rate_or_stored(line.rate, &currency, line.date)?;
        let total = in_lei(line.amount, rate)?;
        let mut other = if receipt { &line.credit } else { &line.debit }.clone();
        // As in lei: a line on the own account of a partner is a line of that partner.
        let named = match line.partner {
            Some(id) => Some(id),
            None => self.partner_of_account(&other)?,
        };
        if let Some(partner) = named {
            self.usable_partner(Some(actor), partner)?;
        }
        let mut partner = None;
        if let Some(id) = line.partner {
            let direction: Direction = tx
                .query_row(
                    "SELECT CASE kind WHEN 'S' THEN 'in' ELSE 'out' END FROM partner
                     WHERE id = ?1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(Error::UnknownRecord("Terțul"))?;
            let party = self.party(direction, id)?;
            let synthetic = match direction.partner_kind() {
                PartnerKind::Supplier => "401",
                PartnerKind::Customer => "4111",
            };
            if other != party.account && other.as_str() != synthetic {
                return Err(Error::Refused(
                    "Contul nu corespunde terțului. Folosiți 401, 4111 sau analiticul lui",
                ));
            }
            other = party.account.clone();
            partner = Some((id, direction, party));
        } else if !line.settle.is_empty() {
            return Err(Error::MissingField("Terț"));
        }
        // Money in for a customer or out for a supplier settles; the reverse refunds.
        let settles = partner
            .as_ref()
            .is_some_and(|(_, direction, _)| receipt == (*direction == Direction::Out));
        let mut parts = Vec::new();
        let (mut allocated, mut allocated_lei, mut main) = (Money::ZERO, Money::ZERO, Money::ZERO);
        for allocation in line.settle.iter().filter(|a| !a.amount.is_zero()) {
            let document = self.document(allocation.document)?;
            let Some((id, direction, _)) = &partner else {
                return Err(Error::MissingField("Terț"));
            };
            if document.header.partner != *id || document.header.direction != *direction {
                return Err(Error::Refused("Documentul este al altui terț"));
            }
            if parts
                .iter()
                .any(|(d, _, _): &(Document, Money, Money)| d.id == document.id)
            {
                return Err(Error::Refused("Un document apare de două ori"));
            }
            let of = self
                .currency_of(document.id)?
                .ok_or(Error::Refused("Documentul este în lei"))?;
            let paid = match allocation.paid {
                Some(paid) => paid,
                None if of == currency => allocation.amount,
                None => return Err(Error::MissingField("Sumă plătită")),
            };
            let settled = if settles {
                allocation.amount
            } else {
                -allocation.amount
            };
            let paid = if settles { paid } else { -paid };
            check_amount(settled, self.unpaid_fx(document.id)?)?;
            allocated += paid;
            // The last share takes what rounding leaves.
            let cash = if allocated.abs() == line.amount.abs() {
                (if settles { total } else { -total }) - allocated_lei
            } else {
                in_lei(paid, rate)?
            };
            allocated_lei += cash;
            let (historic, revalued) = self.booked_share(&document, settled)?;
            main += self.main_part(&line.account, cash, historic + revalued)?;
            parts.push((document, settled, cash));
        }
        if allocated.abs() > line.amount.abs() {
            return Err(Error::Refused("Sumele stinse depășesc suma liniei"));
        }
        let signed_total = if settles || partner.is_none() {
            total
        } else {
            -total
        };
        let rest_lei = signed_total - allocated_lei;
        main += rest_lei;
        let amount = if parts.is_empty() {
            total
        } else if settles {
            main
        } else {
            -main
        };
        let (debit, credit) = if receipt {
            (line.account.clone(), other.clone())
        } else {
            (other.clone(), line.account.clone())
        };
        self.check_pair(&debit, &credit)?;
        confirm_vat(actor, [&debit, &credit])?;
        let explanation = match (line.explanation.trim(), &partner) {
            ("", Some((_, _, party))) => {
                let what = if receipt { "Încas." } else { "Achit." };
                let numbers: Vec<&str> = parts
                    .iter()
                    .map(|(d, _, _)| d.header.number.as_str())
                    .collect();
                match numbers.as_slice() {
                    [] => party.name.clone(),
                    _ => format!("{what} {} nr.: {}", party.name, numbers.join(",")),
                }
            }
            ("", None) => self.account(&other)?.name,
            (text, _) => text.to_owned(),
        };
        let entry = NewEntry {
            date: line.date,
            document: self.cash_number(
                actor,
                &line.account,
                line.date,
                receipt,
                partner
                    .as_ref()
                    .is_some_and(|(_, direction, _)| *direction == Direction::Out),
                &line.number,
            )?,
            debit,
            credit,
            amount,
            explanation,
            kind: money_kind(&line.account),
        };
        // Asked before the entry exists, which would count as lei on the other account.
        let other_in_currency = self.takes_currency(&other)?;
        let id = insert_entry(tx, &entry, None)?;
        self.keep_entry_project(tx, id, line.project)?;
        let sign = |amount: Money, debit: bool| if debit { amount } else { -amount };
        add_entry_fx(
            tx,
            id,
            &line.account,
            &currency,
            sign(line.amount, receipt),
            rate,
        )?;
        // The partner or a second currency account, such as an analytic of 5124.
        if partner.is_some() || other_in_currency {
            let mut of = currency.clone();
            let mut value = line.amount - if settles { allocated } else { -allocated };
            let mut at = rate;
            if let Some((document, _, _)) = parts.first() {
                of = self.currency_of(document.id)?.unwrap_or_default();
                if parts.iter().any(|(d, _, _)| {
                    self.currency_of(d.id).ok().flatten().as_deref() != Some(of.as_str())
                }) {
                    return Err(Error::Refused(
                        "Stingeți separat facturile în monede diferite",
                    ));
                }
                let settled: Money = parts
                    .iter()
                    .map(|(_, s, _)| if settles { *s } else { -*s })
                    .sum();
                value = if of == currency {
                    value + settled
                } else {
                    settled
                };
                at = self.booked_rate(document.id)?;
            }
            add_entry_fx(tx, id, &other, &of, sign(value, !receipt), at)?;
        }
        for (document, settled, cash) in &parts {
            let link = Link {
                document,
                date: line.date,
                money: &line.account,
                entry: id,
                settled: *settled,
                cash: *cash,
                differences: true,
                difference_account: None,
            };
            self.link_fx(tx, &link)?;
        }
        let detail = format!(
            "#{id} {} {}={} {} {currency}",
            entry.date, entry.debit, entry.credit, line.amount
        );
        log(tx, actor, "linie de trezorerie în valută", &detail)?;
        Ok(id)
    }

    /// Sets the opening balance of a money account in its currency.
    pub fn set_opening_fx(
        &mut self,
        actor: &Actor,
        account: &Symbol,
        currency: &str,
        amount: Money,
    ) -> Result<()> {
        let currency = currency_code(currency)?;
        if !is_currency_money(account) && !is_advance(account) {
            return Err(Error::Refused(
                "Alegeți un cont de casă, de bancă în valută sau 542",
            ));
        }
        let tx = self.write()?;
        self.account(account)?;
        tx.execute("DELETE FROM opening_fx WHERE account = ?1", [account])?;
        tx.execute("DELETE FROM opening_currency WHERE account = ?1", [account])?;
        if !amount.is_zero() {
            tx.execute(
                "INSERT INTO opening_fx VALUES (?1, ?2, ?3)",
                params![account, currency, amount],
            )?;
            // The takeover screen shows it on its side.
            let side = if amount.is_negative() {
                Sides::credit(-amount)
            } else {
                Sides::debit(amount)
            };
            let line = OpeningCurrency {
                account: account.clone(),
                currency: currency.clone(),
                initial: side,
                prior: side,
            };
            crate::opening_currency::store(&tx, &line, &currency)?;
        }
        let detail = format!("{account} {amount} {currency}");
        log(&tx, actor, "sold în valută", &detail)?;
        tx.commit()?;
        Ok(())
    }

    pub fn opening_fx(&self) -> Result<Vec<(Symbol, String, Money)>> {
        let mut statement = self
            .conn
            .prepare("SELECT account, currency, amount FROM opening_fx ORDER BY account")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The balance in currency of a money account at the end of a day.
    pub fn currency_balance(
        &self,
        account: &Symbol,
        day: NaiveDate,
    ) -> Result<Vec<(String, Money)>> {
        let mut statement = self.conn.prepare(
            "SELECT currency, sum(amount) FROM (
                 SELECT f.currency, f.amount FROM entry_fx f JOIN entry e ON e.id = f.entry
                 WHERE f.account = ?1 AND e.date <= ?2
                 UNION ALL SELECT currency, amount FROM opening_fx WHERE account = ?1)
             GROUP BY currency ORDER BY currency",
        )?;
        let rows = statement.query_map(params![account, day], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every movement of a currency account by day, in currency and in booked lei.
    pub fn currency_register(
        &self,
        account: &Symbol,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<CurrencyRegister> {
        let register = self.cash_register(account, from, to)?;
        let first = year_start(from).max(self.require_start()?.first_day());
        let before = from.max(first).pred_opt().ok_or(Error::InvalidPeriod)?;
        let held: BTreeMap<String, Money> = self
            .currency_balance(account, before)?
            .into_iter()
            .collect();

        let mut found = self.conn.prepare(
            "SELECT currency, rate, amount FROM entry_fx WHERE entry = ?1 AND account = ?2",
        )?;
        let mut lines = Vec::new();
        for line in register.lines {
            let received = line.entry.debit == *account;
            let fx = found
                .query_row(params![line.entry.id, account], |r| {
                    let amount: Money = r.get(2)?;
                    Ok(EntryCurrency {
                        currency: r.get(0)?,
                        rate: r.get(1)?,
                        amount: if received { amount } else { -amount },
                    })
                })
                .optional()?;
            lines.push(CurrencyRegisterLine { line, fx });
        }

        let currencies: BTreeSet<&String> = held
            .keys()
            .chain(
                lines
                    .iter()
                    .filter_map(|l| l.fx.as_ref().map(|f| &f.currency)),
            )
            .collect();
        let mut balances = held.clone();
        let mut days = Vec::new();
        // The balance brought into the period is a day of its own, also in currency.
        let brought = from <= first && held.values().any(|amount| !amount.is_zero());
        let mut lei_days = register.days;
        if brought && lei_days.first().is_none_or(|d| d.date != before) {
            lei_days.insert(
                0,
                RegisterDay {
                    date: before,
                    ..RegisterDay::default()
                },
            );
        }
        for day in lei_days {
            let is_brought = day.date == before;
            let mut moved = Vec::new();
            for &currency in &currencies {
                let mut movement = CurrencyMovement {
                    currency: currency.clone(),
                    opening: Money::ZERO,
                    receipts: Money::ZERO,
                    payments: Money::ZERO,
                    closing: Money::ZERO,
                };
                let balance = balances.entry(currency.clone()).or_default();
                if is_brought {
                    movement.receipts = *balance;
                } else {
                    movement.opening = *balance;
                    for line in lines.iter().filter(|l| l.line.entry.date == day.date) {
                        let Some(fx) = line.fx.as_ref().filter(|f| f.currency == *currency) else {
                            continue;
                        };
                        if line.line.entry.debit == *account {
                            movement.receipts += fx.amount;
                            *balance += fx.amount;
                        } else {
                            movement.payments += fx.amount;
                            *balance -= fx.amount;
                        }
                    }
                }
                movement.closing = *balance;
                moved.push(movement);
            }
            days.push(CurrencyDay {
                lei: day,
                currencies: moved,
            });
        }
        Ok(CurrencyRegister { days, lines })
    }

    /// Money kept in currency: cash and bank in currency, and an account of 542 that holds
    /// an amount in currency.
    pub fn keeps_money_currency(&self, account: &Symbol) -> Result<bool> {
        if is_currency_money(account) {
            return Ok(true);
        }
        Ok(is_advance(account)
            && self
                .conn
                .prepare_cached(
                    "SELECT 1 FROM entry_fx WHERE account = ?1
                     UNION ALL SELECT 1 FROM opening_fx WHERE account = ?1",
                )?
                .exists([account])?)
    }

    /// The accounts of 542 that are kept in currency.
    pub fn currency_advance_accounts(&self) -> Result<Vec<Symbol>> {
        let mut statement = self.conn.prepare(
            "SELECT account FROM entry_fx WHERE account LIKE '542%'
             UNION SELECT account FROM opening_fx WHERE account LIKE '542%' ORDER BY 1",
        )?;
        let rows = statement.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The lei of an account of 542 that are in no currency: typed lines in lei and an
    /// opening balance in lei. Exchange differences are not among them.
    pub(crate) fn advance_lei(&self, account: &Symbol, day: Option<NaiveDate>) -> Result<Money> {
        Ok(self.conn.query_row(
            "SELECT coalesce((SELECT sum(CASE WHEN e.debit = ?1 THEN e.amount ELSE -e.amount END)
                 FROM entry e
                 WHERE (e.debit = ?1 OR e.credit = ?1) AND (?2 IS NULL OR e.date <= ?2)
                     AND (CASE WHEN e.debit = ?1 THEN e.credit ELSE e.debit END) NOT LIKE '665%'
                     AND (CASE WHEN e.debit = ?1 THEN e.credit ELSE e.debit END) NOT LIKE '765%'
                     AND NOT EXISTS
                         (SELECT 1 FROM entry_fx f WHERE f.entry = e.id AND f.account = ?1)), 0)
             + coalesce((SELECT debit_initial - credit_initial + debit_prior - credit_prior
                 FROM opening WHERE account = ?1
                     AND NOT EXISTS (SELECT 1 FROM opening_fx WHERE account = ?1)), 0)",
            params![account, day],
            |r| r.get(0),
        )?)
    }

    /// Whether a movement in currency goes to this account as currency. An account of 542
    /// takes it unless it holds lei, which a currency amount must not join.
    fn takes_currency(&self, account: &Symbol) -> Result<bool> {
        if is_currency_money(account) {
            return Ok(true);
        }
        if !is_advance(account) {
            return Ok(false);
        }
        if !self.advance_lei(account, None)?.is_zero() {
            return Err(Error::Rule(format!(
                "Contul {account} are sume în lei. Pentru un avans în valută folosiți un \
                 analitic separat al contului 542"
            )));
        }
        Ok(true)
    }

    pub fn fx_payments(&self, document: i64) -> Result<Vec<FxSettlement>> {
        let mut statement = self.conn.prepare(
            "SELECT p.id, p.date, coalesce(e.document, o.number), p.account, f.amount,
                 p.amount + f.revalued, f.cash
             FROM payment p JOIN payment_fx f ON f.payment = p.id
             LEFT JOIN entry e ON e.id = p.entry LEFT JOIN document o ON o.id = p.other
             WHERE p.document = ?1 ORDER BY p.date, p.id",
        )?;
        let rows = statement.query_map([document], |r| {
            Ok(FxSettlement {
                id: r.get(0)?,
                date: r.get(1)?,
                number: r.get(2)?,
                account: r.get(3)?,
                settled: r.get(4)?,
                booked: r.get(5)?,
                cash: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes the exchange difference of a payment that goes.
    pub(crate) fn drop_fx_difference(&self, tx: &Transaction<'_>, payment: i64) -> Result<()> {
        let entry: Option<Option<i64>> = tx
            .query_row(
                "SELECT difference FROM payment_fx WHERE payment = ?1",
                [payment],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(Some(entry)) = entry {
            tx.execute(
                "UPDATE payment_fx SET difference = NULL WHERE payment = ?1",
                [payment],
            )?;
            tx.execute("DELETE FROM entry WHERE id = ?1", [entry])?;
        }
        Ok(())
    }

    /// The amount of the money entry that one currency payment made on its own.
    pub(crate) fn fx_main_amount(&self, payment: i64, amount: Money) -> Result<Option<Money>> {
        let found: Option<(Money, Money, Option<i64>, Option<Symbol>)> = self
            .conn
            .query_row(
                "SELECT f.cash, f.revalued, f.difference, p.account FROM payment_fx f
                 JOIN payment p ON p.id = f.payment WHERE f.payment = ?1",
                [payment],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        found
            .map(
                |(cash, revalued, difference, money)| match (difference, money) {
                    (Some(_), Some(money)) => self.main_part(&money, cash, amount + revalued),
                    (Some(_), None) => Ok(smaller(cash, amount + revalued)),
                    _ => Ok(cash),
                },
            )
            .transpose()
    }
}

pub(crate) fn money_kind(account: &Symbol) -> String {
    if is_currency_money(account) {
        format!("{} - valută", kind_of(account))
    } else {
        kind_of(account).to_owned()
    }
}

pub(crate) fn add_entry_fx(
    tx: &Transaction<'_>,
    entry: i64,
    account: &Symbol,
    currency: &str,
    amount: Money,
    rate: Rate,
) -> Result<()> {
    if !amount.is_zero() {
        tx.execute(
            "INSERT INTO entry_fx VALUES (?1, ?2, ?3, ?4, ?5)",
            params![entry, account, currency, amount, rate],
        )?;
    }
    Ok(())
}
