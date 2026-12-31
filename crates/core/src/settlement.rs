//! Settlements that do not go through the payment window: a negative invoice against the
//! one that it takes back (in lei and in currency), an invoice in lei paid from an account
//! in currency, a correction of what is unpaid and the removal of all links of a payment.

use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;

use crate::account::Symbol;
use crate::currency::{currency_code, in_lei};
use crate::document::{Direction, Document, DocumentFilter};
use crate::fx_treasury::{FxPayment, add_entry_fx, money_kind, smaller};
use crate::ledger::{Actor, Ledger, NewEntry, insert_entry, log};
use crate::money::Money;
use crate::treasury::{Allocation, check_amount};
use crate::{Error, Result};

/// A positive invoice of the same partner, which a negative one can take back.
#[derive(Debug, Clone, Serialize)]
pub struct StornoTarget {
    pub id: i64,
    pub number: String,
    pub date: chrono::NaiveDate,
    pub account: Option<Symbol>,
    /// In the currency of the documents.
    pub total: Money,
    pub unpaid: Money,
    /// What the link settles at validation.
    pub linked: Option<Money>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StornoState {
    pub currency: Option<String>,
    pub total: Money,
    pub unpaid: Money,
    pub targets: Vec<StornoTarget>,
}

impl Ledger {
    /// The invoices that a negative document can be set against, and the links made.
    pub fn storno_targets(&self, id: i64) -> Result<StornoState> {
        let storno = self.document(id)?;
        let currency = self.currency_of(id)?;
        let filter = DocumentFilter {
            partner: Some(storno.header.partner),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let amounts = |d: &Document| -> Result<(Money, Money)> {
            Ok(match &currency {
                Some(_) => {
                    let (_, lines) = self.fx_document(d.id)?;
                    let total = lines.iter().map(|l| l.fx.value + l.fx.vat).sum();
                    (total, self.unpaid_fx(d.id)?)
                }
                None => (d.total, d.unpaid),
            })
        };
        let mut targets = Vec::new();
        for document in self.documents(storno.header.direction, &filter)? {
            if document.id == id
                || document.total <= Money::ZERO
                || self.currency_of(document.id)? != currency
            {
                continue;
            }
            let linked: Option<Money> = self
                .conn
                .query_row(
                    "SELECT amount FROM storno_link WHERE document = ?1 AND original = ?2",
                    [id, document.id],
                    |r| r.get(0),
                )
                .optional()?;
            let (total, unpaid) = amounts(&document)?;
            if linked.is_none() && unpaid <= Money::ZERO {
                continue;
            }
            targets.push(StornoTarget {
                id: document.id,
                number: document.header.number.clone(),
                date: document.header.date,
                account: document.account.clone(),
                total,
                unpaid,
                linked,
            });
        }
        let (total, unpaid) = amounts(&storno)?;
        Ok(StornoState {
            currency,
            total,
            unpaid,
            targets,
        })
    }

    /// Links a negative document that is not validated yet to the invoices that it takes
    /// back. The amounts are settled when it is validated.
    pub fn link_storno(&mut self, actor: &Actor, id: i64, lines: &[Allocation]) -> Result<()> {
        let tx = self.write()?;
        let storno = self.document(id)?;
        self.open_document(actor, &storno)?;
        let state = self.storno_targets(id)?;
        if !state.total.is_negative() {
            return Err(Error::Refused("Doar o factură negativă se stornează"));
        }
        tx.execute("DELETE FROM storno_link WHERE document = ?1", [id])?;
        let mut left = -state.total;
        for line in lines {
            let Some(target) = state.targets.iter().find(|t| t.id == line.document) else {
                return Err(Error::Refused(
                    "Alegeți o factură pozitivă a aceluiași terț, în aceeași monedă",
                ));
            };
            if line.amount.is_negative() || line.amount > left || line.amount > target.unpaid {
                return Err(Error::PaymentAmount(target.unpaid.min(left)));
            }
            left -= line.amount;
            tx.execute(
                "INSERT INTO storno_link VALUES (?1, ?2, ?3)",
                params![id, target.id, line.amount],
            )?;
        }
        log(&tx, actor, "legare stornare", &storno.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// A negative cash-VAT invoice names the invoice that it takes back before it is
    /// validated.
    pub(crate) fn require_storno_link(&self, document: &Document, account: &Symbol) -> Result<()> {
        let header = &document.header;
        if !header.cash_vat
            || header.kind == "A"
            || account.as_str().starts_with('5')
            || document.total >= Money::ZERO
        {
            return Ok(());
        }
        let linked = self
            .conn
            .prepare(
                "SELECT 1 FROM storno_link s JOIN document d ON d.id = s.original
                 WHERE s.document = ?1 AND d.account IS NOT NULL",
            )?
            .exists([document.id])?;
        if linked {
            Ok(())
        } else {
            Err(Error::Report(vec![
                "factura negativă cu TVA la încasare se asociază cu factura inițială înainte de \
                 validare (Reglare stornare)"
                    .to_owned(),
            ]))
        }
    }

    /// Settles the amounts that were linked before validation.
    pub(crate) fn settle_links(&self, tx: &Transaction<'_>, actor: &Actor, id: i64) -> Result<()> {
        let links: Vec<Allocation> = tx
            .prepare("SELECT original, amount FROM storno_link WHERE document = ?1 AND amount > 0")?
            .query_map([id], |r| {
                Ok(Allocation {
                    document: r.get(0)?,
                    amount: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        if links.is_empty() {
            return Ok(());
        }
        // Payments that stayed from before a devalidation settle it already.
        if !self.payments(id)?.is_empty() {
            return Ok(());
        }
        self.put_storno_settlement(tx, actor, id, &links)
    }

    /// Sets a validated negative document against positive ones, without money.
    pub(crate) fn put_storno_settlement(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        id: i64,
        lines: &[Allocation],
    ) -> Result<()> {
        let storno = self.document(id)?;
        let currency = self.currency_of(id)?;
        let unpaid = |d: &Document| -> Result<Money> {
            match &currency {
                Some(_) => self.unpaid_fx(d.id),
                None => Ok(d.unpaid),
            }
        };
        if !storno.validated || !unpaid(&storno)?.is_negative() {
            return Err(Error::Refused(
                "Documentul nu are o sumă de stornare nestinsă",
            ));
        }
        for line in lines.iter().filter(|l| !l.amount.is_zero()) {
            let target = self.document(line.document)?;
            let same = target.validated
                && target.header.direction == storno.header.direction
                && target.header.partner == storno.header.partner
                && self.currency_of(target.id)? == currency;
            if !same || unpaid(&target)?.is_negative() {
                return Err(Error::Refused(
                    "Stornarea se poate stinge doar cu documente neachitate ale aceluiași terț, \
                     în aceeași monedă",
                ));
            }
            check_amount(line.amount, unpaid(&target)?)?;
            let storno = self.document(id)?;
            check_amount(-line.amount, unpaid(&storno)?)?;
            let date = storno.header.date.max(target.header.date);
            self.check_date(actor, date)?;
            if currency.is_none() {
                self.add_payment(tx, &target, date, line.amount, None, Some(id))?;
                self.add_payment(tx, &storno, date, -line.amount, None, Some(target.id))?;
                continue;
            }
            let (historic, revalued) = self.booked_share(&target, line.amount)?;
            let (back, back_revalued) = self.booked_share(&storno, -line.amount)?;
            // What stays booked on the partner once both are settled is a rate difference.
            let rest = historic + revalued + back + back_revalued;
            let difference = self.book_rest(tx, &target, date, rest)?;
            let sides = [
                (&target, id, historic, line.amount, revalued, difference),
                (&storno, target.id, back, -line.amount, back_revalued, None),
            ];
            for (document, other, lei, settled, revalued, difference) in sides {
                self.add_payment(tx, document, date, lei, None, Some(other))?;
                let payment: i64 = tx.query_row("SELECT max(id) FROM payment", [], |r| r.get(0))?;
                tx.execute(
                    "INSERT INTO payment_fx VALUES (?1, ?2, ?3, 0, ?4)",
                    params![payment, settled, revalued, difference],
                )?;
            }
        }
        Ok(())
    }

    /// Books off what a settlement without money leaves on the partner account.
    fn book_rest(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        date: chrono::NaiveDate,
        rest: Money,
    ) -> Result<Option<i64>> {
        if rest.is_zero() {
            return Ok(None);
        }
        let header = &document.header;
        let partner = document
            .account
            .clone()
            .ok_or_else(|| Error::NotValidated(header.number.clone()))?;
        // A debt that stays is a gain to write off, a claim that stays is a loss.
        let gain = (header.direction == Direction::In) != rest.is_negative();
        let result = self.exchange_account(!gain)?;
        let (debit, credit) = if gain {
            (partner, result)
        } else {
            (result, partner)
        };
        self.check_pair(&debit, &credit)?;
        let entry = NewEntry {
            date,
            document: header.number.clone(),
            debit,
            credit,
            amount: rest.abs(),
            explanation: format!("Dif. curs {}", document.partner_name),
            kind: "Diverse".to_owned(),
        };
        Ok(Some(insert_entry(tx, &entry, None)?))
    }

    /// Pays or collects an invoice in lei from an account that keeps a currency. `settled`
    /// is the part of the invoice in lei; the lei that moved give the rate difference.
    pub fn pay_from_currency(&mut self, actor: &Actor, id: i64, new: &FxPayment) -> Result<()> {
        let tx = self.write()?;
        let document = self.document(id)?;
        let header = &document.header;
        let Some(partner) = document.account.clone() else {
            return Err(Error::NotValidated(header.number.clone()));
        };
        self.require_lei(id)?;
        self.require_treasury(&new.account)?;
        if !self.keeps_money_currency(&new.account)? {
            return Err(Error::Refused(
                "Alegeți un cont de casă sau bancă în valută",
            ));
        }
        self.check_date(actor, new.date)?;
        let currency = currency_code(new.currency.as_deref().unwrap_or_default())?;
        let rate = self.rate_or_stored(new.rate, &currency, new.date)?;
        if rate.units() <= 0 {
            return Err(Error::OutOfRange("Curs"));
        }
        if new.amount <= Money::ZERO && document.unpaid > Money::ZERO {
            return Err(Error::OutOfRange("Sumă"));
        }
        let cash = in_lei(new.amount, rate)?;
        let settled = new
            .settled
            .unwrap_or_else(|| smaller(cash, document.unpaid));
        check_amount(settled, document.unpaid)?;
        let paying = header.direction == Direction::In;
        let (debit, credit, what) = if paying {
            (partner.clone(), new.account.clone(), "Achit.")
        } else {
            (new.account.clone(), partner.clone(), "Încas.")
        };
        self.check_pair(&debit, &credit)?;
        let main = if new.differences {
            smaller(cash, settled)
        } else {
            cash
        };
        let entry = NewEntry {
            date: new.date,
            document: new.number.trim().to_owned(),
            debit,
            credit,
            amount: main,
            explanation: format!("{what} {} nr.: {}", document.partner_name, header.number),
            kind: money_kind(&new.account),
        };
        let entry_id = insert_entry(&tx, &entry, None)?;
        let signed = if paying { -new.amount } else { new.amount };
        add_entry_fx(&tx, entry_id, &new.account, &currency, signed, rate)?;
        let excess = cash - settled;
        let mut difference = None;
        if new.differences && !excess.is_zero() {
            let over = cash.abs() > settled.abs();
            let amount = if over { excess } else { -excess };
            let loss = paying == over;
            let result: Symbol = match &new.difference_account {
                Some(account) => account.clone(),
                None => self.exchange_account(loss)?,
            };
            let other = if over { &new.account } else { &partner };
            let (debit, credit) = if loss {
                (result, other.clone())
            } else {
                (other.clone(), result)
            };
            self.check_pair(&debit, &credit)?;
            let entry = NewEntry {
                date: new.date,
                document: entry.document.clone(),
                debit,
                credit,
                amount,
                explanation: format!("Dif. curs {}", document.partner_name),
                kind: money_kind(&new.account),
            };
            difference = Some(insert_entry(&tx, &entry, None)?);
        }
        let money = Some((&new.account, entry_id));
        self.add_payment(&tx, &document, new.date, settled, money, None)?;
        let payment: i64 = tx.query_row("SELECT max(id) FROM payment", [], |r| r.get(0))?;
        tx.execute(
            "INSERT INTO payment_fx VALUES (?1, ?2, 0, ?3, ?4)",
            params![payment, settled, cash, difference],
        )?;
        let detail = format!("{} {} {currency}", header.number, new.amount);
        log(&tx, actor, "plată / încasare din cont în valută", &detail)?;
        tx.commit()?;
        Ok(())
    }

    /// Corrects what an invoice has unpaid, when the links are wrong and the books are
    /// right. No entry is made. Only for invoices without cash VAT.
    pub fn set_unpaid(&mut self, actor: &Actor, id: i64, unpaid: Money) -> Result<()> {
        let tx = self.write()?;
        let document = self.document(id)?;
        let header = &document.header;
        if !document.validated {
            return Err(Error::NotValidated(header.number.clone()));
        }
        self.require_lei(id)?;
        if document.cash_vat() {
            return Err(Error::Refused(
                "Facturile cu TVA la încasare nu se reglează din situație",
            ));
        }
        let owed = document.owed;
        let fits = unpaid.is_zero()
            || unpaid.is_negative() == owed.is_negative() && unpaid.abs() <= owed.abs();
        if !fits {
            return Err(Error::PaymentAmount(owed));
        }
        let change = document.unpaid - unpaid;
        if change.is_zero() {
            return Ok(());
        }
        // An invoice of before the program can be corrected like any other.
        self.check_document_date(actor, header.direction, header.date)?;
        tx.execute(
            "INSERT INTO payment (document, other, date, amount) VALUES (?1, ?1, ?2, ?3)",
            params![id, header.date, change],
        )?;
        let detail = format!("{} {unpaid}", header.number);
        log(&tx, actor, "corectare neachitat", &detail)?;
        tx.commit()?;
        Ok(())
    }

    /// Takes back every link of one payment. The accounting entry stays.
    pub fn unlink_entry(&mut self, actor: &Actor, entry: i64) -> Result<usize> {
        let tx = self.write()?;
        let found = self.entry(entry)?;
        let fx = tx
            .prepare(
                "SELECT 1 FROM payment p JOIN payment_fx f ON f.payment = p.id WHERE p.entry = ?1",
            )?
            .exists([entry])?;
        if fx {
            return Err(Error::Refused(
                "Plata este în valută. Ștergeți linia din registru",
            ));
        }
        let cash_vat = tx
            .prepare(
                "SELECT 1 FROM payment p JOIN payment_vat v ON v.payment = p.id WHERE p.entry = ?1",
            )?
            .exists([entry])?;
        if cash_vat {
            return Err(Error::Refused(
                "Facturile cu TVA la încasare nu se reglează din situație",
            ));
        }
        self.check_date(actor, found.date)?;
        let removed = tx.execute("DELETE FROM payment WHERE entry = ?1", [entry])?;
        log(&tx, actor, "anulare legături plată", &found.document)?;
        tx.commit()?;
        Ok(removed)
    }
}
