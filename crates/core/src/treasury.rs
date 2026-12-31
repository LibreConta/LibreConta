//! Payments and collections, the settlement of storno documents, the cash register,
//! bank journal and settlements, and the partner statements.

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::document::{Direction, Document, DocumentFilter, vat_groups};
use crate::ledger::{Actor, Entry, Ledger, NewEntry, confirm_vat, insert_entry, log};
use crate::money::Money;
use crate::partner::PartnerKind;
use crate::period::year_start;
use crate::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPayment {
    pub date: NaiveDate,
    pub account: Symbol,
    pub amount: Money,
    #[serde(default)]
    pub number: String,
}

/// What settled a part of a document.
#[derive(Debug, Clone, Serialize)]
pub struct Payment {
    pub id: i64,
    pub date: NaiveDate,
    /// The number of the payment, or of the storno document.
    pub number: String,
    /// Empty when a storno document settled it.
    pub account: Option<Symbol>,
    pub amount: Money,
    /// Cash VAT that became due.
    pub vat: Money,
    pub other: Option<i64>,
    /// The register of the payment, as `Banca`, and what it says there.
    pub register: String,
    pub explanation: String,
}

impl Payment {
    /// `sum`: the amount in the currency of the document, when it has one.
    pub(crate) fn describe(&self, sum: Option<&str>) -> String {
        let date = self.date.format("%d.%m.%Y");
        let number = &self.number;
        let amount = sum.map_or_else(|| self.amount.to_string(), str::to_owned);
        match &self.account {
            Some(account) => format!("{date}, nr. {number}, {amount}, contul {account}"),
            None if number.is_empty() => format!("{date}, corectare a neachitatului, {amount}"),
            None => format!("{date}, stornare cu documentul {number}, {amount}"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Allocation {
    pub document: i64,
    pub amount: Money,
}

/// A line typed in the cash register, bank journal or settlements.
#[derive(Debug, Clone, Deserialize)]
pub struct CashLine {
    /// The treasury account of the register. It is one side of the entry.
    pub account: Symbol,
    pub date: NaiveDate,
    #[serde(default)]
    pub number: String,
    pub debit: Symbol,
    pub credit: Symbol,
    pub amount: Money,
    #[serde(default)]
    pub explanation: String,
    #[serde(default)]
    pub partner: Option<i64>,
    /// The documents of the partner that this line settles.
    #[serde(default)]
    pub settle: Vec<Allocation>,
    #[serde(default)]
    pub project: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RegisterDay {
    pub date: NaiveDate,
    pub opening: Money,
    pub receipts: Money,
    pub payments: Money,
    pub closing: Money,
    /// The gross amount and the VAT of the day's cash-VAT collections.
    pub base_in: Money,
    pub vat_in: Money,
    /// The same for cash-VAT payments.
    pub base_out: Money,
    pub vat_out: Money,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// A plain entry, changed like any other.
    Free,
    /// It settles documents, so it can only be deleted.
    Payment,
    /// It belongs to a document and follows it.
    Document,
}

#[derive(Debug, Clone, Serialize)]
pub struct RegisterLine {
    #[serde(flatten)]
    pub entry: Entry,
    pub vat: Money,
    pub source: Source,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Register {
    pub days: Vec<RegisterDay>,
    pub lines: Vec<RegisterLine>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StatementLine {
    pub id: i64,
    pub number: String,
    pub date: NaiveDate,
    pub due: NaiveDate,
    pub total: Money,
    pub unpaid: Money,
    pub overdue: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Statement {
    pub partner: i64,
    pub code: String,
    pub name: String,
    pub total: Money,
    pub unpaid: Money,
    pub overdue: Money,
    /// The documents that still have something unpaid.
    pub documents: Vec<StatementLine>,
}

/// The amount goes towards the limit and does not pass it.
fn within(amount: Money, limit: Money) -> bool {
    amount.is_zero() || amount.is_negative() == limit.is_negative() && amount.abs() <= limit.abs()
}

pub(crate) fn check_amount(amount: Money, unpaid: Money) -> Result<()> {
    if !amount.is_zero() && within(amount, unpaid) {
        Ok(())
    } else {
        Err(Error::PaymentAmount(unpaid))
    }
}

pub(crate) fn kind_of(account: &Symbol) -> &'static str {
    let any = |list: [&str; 2]| list.iter().any(|a| account.belongs_to(a));
    if any(["5311", "5314"]) {
        "Casa"
    } else if any(["5121", "5124"]) {
        "Banca"
    } else {
        "Deconturi"
    }
}

impl Ledger {
    pub fn payments(&self, document: i64) -> Result<Vec<Payment>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT p.id, p.date,
                 CASE WHEN p.other = p.document THEN '' ELSE coalesce(e.document, o.number) END,
                 p.account, p.amount, p.other,
                 (SELECT coalesce(sum(vat), 0) FROM payment_vat WHERE payment = p.id),
                 coalesce(e.kind, ''), coalesce(e.explanation, '')
             FROM payment p LEFT JOIN entry e ON e.id = p.entry
             LEFT JOIN document o ON o.id = p.other
             WHERE p.document = ?1 ORDER BY p.date, p.id",
        )?;
        let rows = statement.query_map([document], |r| {
            Ok(Payment {
                id: r.get(0)?,
                date: r.get(1)?,
                number: r.get(2)?,
                account: r.get(3)?,
                amount: r.get(4)?,
                other: r.get(5)?,
                vat: r.get(6)?,
                register: r.get(7)?,
                explanation: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The values that the payment dialog starts with.
    pub fn payment_defaults(&self, id: i64, today: NaiveDate) -> Result<NewPayment> {
        let document = self.document(id)?;
        let header = &document.header;
        if !document.validated {
            return Err(Error::NotValidated(header.number.clone()));
        }
        let last: Option<Symbol> = self
            .conn
            .query_row(
                "SELECT p.account FROM payment p JOIN document d ON d.id = p.document
                 WHERE d.partner = ?1 AND p.account IS NOT NULL ORDER BY p.id DESC LIMIT 1",
                [header.partner],
                |r| r.get(0),
            )
            .optional()?;
        Ok(NewPayment {
            date: match header.direction {
                Direction::In => today,
                Direction::Out => header.date,
            },
            account: match last {
                Some(account) => account,
                None => "5311".parse()?,
            },
            amount: document.unpaid,
            number: header.number.clone(),
        })
    }

    /// Pays a supplier's document or collects a sale.
    pub fn pay(&mut self, actor: &Actor, id: i64, new: &NewPayment) -> Result<()> {
        let tx = self.write()?;
        let document = self.document(id)?;
        let header = &document.header;
        let Some(partner) = document.account.clone() else {
            return Err(Error::NotValidated(header.number.clone()));
        };
        self.require_lei(id)?;
        check_amount(new.amount, document.unpaid)?;
        self.require_treasury(&new.account)?;
        self.require_lei_account(&new.account)?;
        self.check_date(actor, new.date)?;
        let (debit, credit, what) = match header.direction {
            Direction::In => (partner, new.account.clone(), "Achit."),
            Direction::Out => (new.account.clone(), partner, "Încas."),
        };
        self.check_pair(&debit, &credit)?;
        let money_in = header.direction == Direction::Out;
        let number = self.cash_number(
            actor,
            &new.account,
            new.date,
            money_in,
            money_in,
            &new.number,
        )?;
        let entry = NewEntry {
            date: new.date,
            document: number,
            debit,
            credit,
            amount: new.amount,
            explanation: format!("{what} {} nr.: {}", document.partner_name, header.number),
            kind: self.money_kind(&new.account)?.to_owned(),
        };
        let entry_id = insert_entry(&tx, &entry, None)?;
        let cash = Some((&new.account, entry_id));
        self.add_payment(&tx, &document, new.date, new.amount, cash, None)?;
        let detail = format!("{} {}", header.number, new.amount);
        log(&tx, actor, "plată / încasare", &detail)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn add_payment(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        date: NaiveDate,
        amount: Money,
        cash: Option<(&Symbol, i64)>,
        other: Option<i64>,
    ) -> Result<()> {
        let payment = self.insert_payment(tx, document, date, amount, cash, other)?;
        self.post_payment_vat(tx, document.id, payment)
    }

    /// `add_payment` without the cash VAT.
    pub(crate) fn insert_payment(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        date: NaiveDate,
        amount: Money,
        cash: Option<(&Symbol, i64)>,
        other: Option<i64>,
    ) -> Result<i64> {
        if document.cash_vat() && date < document.header.date {
            return Err(Error::Refused(
                "La TVA la încasare, plata nu poate fi anterioară documentului",
            ));
        }
        tx.execute(
            "INSERT INTO payment (document, other, date, amount, account, entry)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                document.id,
                other,
                date,
                amount,
                cash.map(|c| c.0),
                cash.map(|c| c.1)
            ],
        )?;
        Ok(tx.last_insert_rowid())
    }

    /// Moves the VAT that a payment makes due.
    pub(crate) fn post_payment_vat(
        &self,
        tx: &Transaction<'_>,
        document: i64,
        payment: i64,
    ) -> Result<()> {
        let document = self.document(document)?;
        let header = &document.header;
        let moved = self.split_payment_vat(tx, &document, payment)?;
        if moved.is_zero() {
            return Ok(());
        }
        let (date, number): (NaiveDate, String) = tx.query_row(
            "SELECT p.date, coalesce(e.document, o.number) FROM payment p
             LEFT JOIN entry e ON e.id = p.entry LEFT JOIN document o ON o.id = p.other
             WHERE p.id = ?1",
            [payment],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let vat = self.vat_accounts()?;
        let (debit, credit, what, kind) = match header.direction {
            Direction::In => (
                vat.deductible,
                vat.deferred_paid,
                "deductibilă la plată",
                "TVA - plată",
            ),
            Direction::Out => (
                vat.deferred_collected,
                vat.collected,
                "colectată la încasare",
                "TVA - încasare",
            ),
        };
        let entry = NewEntry {
            date,
            document: number,
            debit,
            credit,
            amount: moved,
            explanation: format!(
                "TVA {what} {} nr.: {}",
                document.partner_name, header.number
            ),
            kind: kind.to_owned(),
        };
        self.check_pair(&entry.debit, &entry.credit)?;
        let entry = insert_entry(tx, &entry, None)?;
        tx.execute(
            "UPDATE payment SET vat_entry = ?2 WHERE id = ?1",
            [payment, entry],
        )?;
        Ok(())
    }

    /// Records which VAT a payment makes due and gives what of it can be deducted or is
    /// collected. Each part is the payment's share of the document, and the last payment
    /// takes what is left, so 4428 closes to zero.
    pub(crate) fn split_payment_vat(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        payment: i64,
    ) -> Result<Money> {
        let waits = "SELECT 1 FROM payment_deferred WHERE payment = ?1";
        if !document.cash_vat()
            || document.owed.is_zero()
            || tx.prepare(waits)?.exists([payment])?
        {
            return Ok(Money::ZERO);
        }
        let amount: Money =
            tx.query_row("SELECT amount FROM payment WHERE id = ?1", [payment], |r| {
                r.get(0)
            })?;
        let earlier: Money = tx.query_row(
            "SELECT coalesce(sum(amount), 0) FROM payment WHERE document = ?1 AND id < ?2
                 AND id NOT IN (SELECT payment FROM payment_deferred)",
            [document.id, payment],
            |r| r.get(0),
        )?;
        let last = earlier + amount == document.owed;
        let mut running = [Money::ZERO; 3];
        let mut given = [Money::ZERO; 3];
        let mut moved = Money::ZERO;
        for group in vat_groups(&self.lines(document.id)?)? {
            let whole = [group.total, group.vat, group.nondeductible];
            let mut part = [Money::ZERO; 3];
            if last {
                let before: [Money; 3] = tx.query_row(
                    "SELECT coalesce(sum(v.total), 0), coalesce(sum(v.vat), 0),
                         coalesce(sum(v.nondeductible), 0)
                     FROM payment_vat v JOIN payment p ON p.id = v.payment
                     WHERE p.document = ?1 AND p.id < ?2 AND v.rate = ?3 AND v.deductibility = ?4",
                    params![document.id, payment, group.rate, group.deductibility.code()],
                    |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?]),
                )?;
                for i in 0..3 {
                    part[i] = whole[i] - before[i];
                }
            } else {
                for i in 0..3 {
                    running[i] += whole[i];
                    let upto = running[i].scaled(amount.bani(), document.owed.bani())?;
                    part[i] = upto - given[i];
                    given[i] = upto;
                }
            }
            tx.execute(
                "INSERT INTO payment_vat VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    payment,
                    group.rate,
                    group.deductibility.code(),
                    part[0],
                    part[1],
                    part[2]
                ],
            )?;
            moved += part[1] - part[2];
        }
        Ok(moved)
    }

    /// Links the recorded payments again when a document is validated.
    pub(crate) fn restore_payments(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        id: i64,
    ) -> Result<()> {
        let document = self.document(id)?;
        let other_account: i64 = tx.query_row(
            "SELECT count(*) FROM payment p JOIN entry e ON e.id = p.entry
             WHERE p.document = ?1 AND ?2 NOT IN (e.debit, e.credit)",
            params![id, document.account],
            |r| r.get(0),
        )?;
        let paid = document.owed - document.unpaid;
        if other_account > 0 || !within(paid, document.owed) {
            return Err(Error::Refused(
                "Plățile înregistrate depășesc documentul sau sunt pe alt cont. Ștergeți-le",
            ));
        }
        self.require_same_rate(tx, id)?;
        if !document.cash_vat() {
            return Ok(());
        }
        let mut payments = self.payments(id)?;
        payments.sort_by_key(|p| p.id);
        for payment in payments {
            self.check_date(actor, payment.date)?;
            if payment.date < document.header.date {
                return Err(Error::Refused(
                    "La TVA la încasare, plata nu poate fi anterioară documentului",
                ));
            }
            self.post_payment_vat(tx, id, payment.id)?;
        }
        Ok(())
    }

    /// A payment in currency booked the debt at the rate of then. When the document came
    /// back with another rate or currency, the books would never close.
    fn require_same_rate(&self, tx: &Transaction<'_>, id: i64) -> Result<()> {
        let Some(fx) = self.document_fx(id)? else {
            return Ok(());
        };
        let (count, lei, foreign): (i64, Money, Money) = tx.query_row(
            "SELECT count(*), coalesce(sum(p.amount), 0), coalesce(sum(f.amount), 0)
             FROM payment p JOIN payment_fx f ON f.payment = p.id WHERE p.document = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        if count == 0 {
            return Ok(());
        }
        let other_currency = tx
            .prepare(
                "SELECT 1 FROM payment p JOIN document d ON d.id = p.document
                 JOIN entry_fx x ON x.entry = p.entry AND x.account = d.account
                 WHERE p.document = ?1 AND x.currency <> ?2",
            )?
            .exists(params![id, fx.currency])?;
        let owed_lei = self.document(id)?.owed;
        let owed = fx.owed.unwrap_or_default();
        // The last payment takes what is left, so a paid document fits to the ban.
        let fits = if foreign == owed {
            lei == owed_lei
        } else {
            (lei - owed_lei.scaled(foreign.bani(), owed.bani())?)
                .abs()
                .bani()
                <= count
        };
        if other_currency || !fits {
            return Err(Error::Refused(
                "Plățile în valută înregistrate sunt la alt curs sau în altă monedă. Ștergeți-le \
                 din registru și înregistrați-le din nou",
            ));
        }
        Ok(())
    }

    /// Takes back the cash VAT of a payment that stays recorded.
    pub(crate) fn drop_payment_vat(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        payment: i64,
    ) -> Result<()> {
        let due: Option<(i64, NaiveDate)> = tx
            .query_row(
                "SELECT e.id, e.date FROM payment p JOIN entry e ON e.id = p.vat_entry
                 WHERE p.id = ?1",
                [payment],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((entry, date)) = due {
            self.check_date(actor, date)?;
            tx.execute(
                "UPDATE payment SET vat_entry = NULL WHERE id = ?1",
                [payment],
            )?;
            tx.execute("DELETE FROM entry WHERE id = ?1", [entry])?;
        }
        tx.execute("DELETE FROM payment_vat WHERE payment = ?1", [payment])?;
        Ok(())
    }

    /// The document that a payment settles.
    pub fn payment_document(&self, payment: i64) -> Result<i64> {
        self.conn
            .query_row(
                "SELECT document FROM payment WHERE id = ?1",
                [payment],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Plata"))
    }

    /// The documents that an entry settles.
    pub fn entry_documents(&self, entry: i64) -> Result<Vec<i64>> {
        let sql = "SELECT DISTINCT document FROM payment WHERE entry = ?1";
        let mut statement = self.conn.prepare(sql)?;
        let rows = statement.query_map([entry], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes one link. Its cash entry goes too when the link holds its whole amount,
    /// and a storno settlement goes from both documents.
    pub(crate) fn remove_payment(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        payment: i64,
    ) -> Result<()> {
        type Row = (i64, Option<i64>, Money, Option<i64>, NaiveDate);
        let (document, other, amount, entry, date): Row = tx.query_row(
            "SELECT document, other, amount, entry, date FROM payment WHERE id = ?1",
            [payment],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        self.check_date(actor, date)?;
        self.drop_payment_vat(tx, actor, payment)?;
        let main = self.fx_main_amount(payment, amount)?;
        let settled: Option<Money> = tx
            .query_row(
                "SELECT amount FROM payment_fx WHERE payment = ?1",
                [payment],
                |r| r.get(0),
            )
            .optional()?;
        self.drop_fx_difference(tx, payment)?;
        tx.execute("DELETE FROM payment WHERE id = ?1", [payment])?;
        if let Some(entry) = entry {
            let whole = self.entry(entry)?.amount.abs() == main.unwrap_or(amount).abs();
            let shared = tx
                .prepare("SELECT 1 FROM payment WHERE entry = ?1")?
                .exists([entry])?;
            if whole && !shared && !self.is_instrument_entry(entry)? {
                tx.execute("DELETE FROM entry WHERE id = ?1", [entry])?;
            }
        }
        // A correction of what is unpaid links a document to itself and has no mirror.
        if let Some(other) = other.filter(|other| *other != document) {
            let mirror: Option<i64> = tx
                .query_row(
                    "SELECT id FROM payment p
                     WHERE document = ?1 AND other = ?2 AND date = ?3 AND (?5 IS NULL
                         AND amount = ?4 OR EXISTS (SELECT 1 FROM payment_fx f
                             WHERE f.payment = p.id AND f.amount = ?5))
                     LIMIT 1",
                    params![other, document, date, -amount, settled.map(|s| -s)],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(mirror) = mirror {
                self.drop_payment_vat(tx, actor, mirror)?;
                self.drop_fx_difference(tx, mirror)?;
                tx.execute("DELETE FROM payment WHERE id = ?1", [mirror])?;
            }
        }
        Ok(())
    }

    /// The validated documents of a partner that still have something unpaid.
    pub fn open_documents(&self, direction: Direction, partner: i64) -> Result<Vec<Document>> {
        let filter = DocumentFilter {
            partner: Some(partner),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let mut documents = self.documents(direction, &filter)?;
        documents.retain(|d| !d.unpaid.is_zero());
        // Documents in currency are settled from the currency screens.
        let currency = self.fx_documents(direction, &filter)?;
        documents.retain(|d| currency.iter().all(|f| f.document.id != d.id));
        Ok(documents)
    }

    /// Sets a negative document against positive ones of the partner, without money.
    pub fn settle_storno(&mut self, actor: &Actor, id: i64, lines: &[Allocation]) -> Result<()> {
        let tx = self.write()?;
        self.put_storno_settlement(&tx, actor, id, lines)?;
        let number = self.document(id)?.header.number;
        log(&tx, actor, "reglare stornare", &number)?;
        tx.commit()?;
        Ok(())
    }

    /// The one partner that has this analytic account for its own. Synthetic accounts,
    /// the collective accounts of the partners and the money accounts are shared.
    pub(crate) fn partner_of_account(&self, account: &Symbol) -> Result<Option<i64>> {
        if !account.as_str().contains('.') || account.as_str().starts_with('5') {
            return Ok(None);
        }
        for kind in [PartnerKind::Supplier, PartnerKind::Customer] {
            if *account == self.partner_synthetic(kind)? {
                return Ok(None);
            }
        }
        let mut statement = self
            .conn
            .prepare_cached("SELECT id FROM partner WHERE account = ?1 LIMIT 2")?;
        let found: Vec<i64> = statement
            .query_map([account], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(match found.as_slice() {
            [only] => Some(*only),
            _ => None,
        })
    }

    fn require_lei_account(&self, account: &Symbol) -> Result<()> {
        if self.keeps_money_currency(account)? {
            Err(Error::Refused(
                "Contul este în valută. Folosiți registrul sau plata în valută",
            ))
        } else {
            Ok(())
        }
    }

    pub(crate) fn require_treasury(&self, account: &Symbol) -> Result<()> {
        let treasury = self.settings()?.treasury;
        if !treasury.iter().any(|t| account.belongs_to(t.as_str())) {
            return Err(Error::NotTreasury(account.to_string()));
        }
        self.account(account)?;
        Ok(())
    }

    /// An entry of the register, which may settle documents of a partner.
    pub fn add_cash_line(&mut self, actor: &Actor, line: &CashLine) -> Result<i64> {
        let tx = self.write()?;
        let id = self.put_cash_line(&tx, actor, line)?;
        tx.commit()?;
        Ok(id)
    }

    /// `add_cash_line` inside a transaction of the caller.
    pub(crate) fn put_cash_line(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        line: &CashLine,
    ) -> Result<i64> {
        self.require_treasury(&line.account)?;
        self.require_lei_account(&line.account)?;
        let receipt = line.debit == line.account;
        if receipt == (line.credit == line.account) {
            return Err(Error::Refused(
                "Unul dintre conturi trebuie să fie contul de trezorerie ales",
            ));
        }
        self.check_date(actor, line.date)?;
        let mut other = if receipt { &line.credit } else { &line.debit }.clone();
        // A line on the own account of a partner is a line of that partner, with its rules.
        let named = match line.partner {
            Some(id) => Some(id),
            None => self.partner_of_account(&other)?,
        };
        if let Some(partner) = named {
            self.usable_partner(Some(actor), partner)?;
        }
        let partner = match named {
            Some(id) => {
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
                let synthetic = self.partner_synthetic(direction.partner_kind())?;
                if other != party.account && other != synthetic {
                    return Err(Error::Refused(
                        "Contul nu corespunde terțului. Folosiți 401, 4111 sau analiticul lui",
                    ));
                }
                other = party.account.clone();
                Some((id, direction, party))
            }
            None if line.settle.is_empty() => None,
            None => return Err(Error::MissingField("Terț")),
        };
        let (debit, credit) = if receipt {
            (line.account.clone(), other.clone())
        } else {
            (other.clone(), line.account.clone())
        };
        self.check_pair(&debit, &credit)?;
        confirm_vat(actor, [&debit, &credit])?;

        let mut targets = Vec::new();
        for allocation in line.settle.iter().filter(|a| !a.amount.is_zero()) {
            let id = allocation.document;
            if targets.iter().any(|(d, _): &(Document, Money)| d.id == id) {
                return Err(Error::Refused("Un document apare de două ori"));
            }
            targets.push((self.document(allocation.document)?, allocation.amount));
        }
        let explanation = match (line.explanation.trim(), &partner) {
            ("", Some((_, _, party))) => {
                let what = if receipt { "Încas." } else { "Achit." };
                let numbers: Vec<&str> = targets
                    .iter()
                    .map(|(d, _)| d.header.number.as_str())
                    .collect();
                // As the reference program words it: the name alone when no invoice is settled.
                match numbers.as_slice() {
                    [] => party.name.clone(),
                    _ => format!("{what} {} nr.: {}", party.name, numbers.join(",")),
                }
            }
            ("", None) => self.account(&other)?.name,
            (text, _) => text.to_owned(),
        };
        let customer = partner
            .as_ref()
            .is_some_and(|(_, direction, _)| *direction == Direction::Out);
        let number = self.cash_number(
            actor,
            &line.account,
            line.date,
            receipt,
            customer,
            &line.number,
        )?;
        let entry = NewEntry {
            date: line.date,
            document: number,
            debit,
            credit,
            amount: line.amount,
            explanation,
            kind: self.money_kind(&line.account)?.to_owned(),
        };
        let id = insert_entry(tx, &entry, None)?;
        self.keep_entry_project(tx, id, line.project)?;

        if let Some((partner, direction, _)) = partner {
            // Money paid to a supplier or received from a customer settles; the other way
            // round it is a refund, which settles negative documents.
            let paid = if receipt == (direction == Direction::Out) {
                line.amount
            } else {
                -line.amount
            };
            let mut rest = paid;
            for (target, amount) in targets {
                if target.header.partner != partner || target.header.direction != direction {
                    return Err(Error::Refused("Documentul este al altui terț"));
                }
                self.require_lei(target.id)?;
                check_amount(amount, self.document(target.id)?.unpaid)?;
                rest -= amount;
                let cash = Some((&line.account, id));
                self.add_payment(tx, &target, line.date, amount, cash, None)?;
            }
            if !rest.is_zero() {
                if !within(rest, paid) {
                    return Err(Error::Refused("Sumele stinse depășesc suma liniei"));
                }
                let open = self.open_documents(direction, partner)?;
                if open.iter().any(Document::cash_vat) {
                    return Err(Error::Refused(
                        "Terțul are facturi cu TVA la încasare. Repartizați toată suma pe facturi",
                    ));
                }
            }
        }
        let detail = format!(
            "#{id} {} {}={} {}",
            entry.date, entry.debit, entry.credit, entry.amount
        );
        log(tx, actor, "linie de trezorerie", &detail)?;
        Ok(id)
    }

    /// What a line of the register settles, with the documents as they are without it.
    pub fn cash_line_settlement(&self, id: i64) -> Result<Vec<(Document, Money)>> {
        let mut settled = Vec::new();
        let mut statement = self.conn.prepare(
            "SELECT document, sum(amount) FROM payment WHERE entry = ?1 GROUP BY document",
        )?;
        let mut rows = statement.query([id])?;
        while let Some(row) = rows.next()? {
            let amount: Money = row.get(1)?;
            let mut document = self.document(row.get(0)?)?;
            document.unpaid += amount;
            settled.push((document, amount));
        }
        Ok(settled)
    }

    /// Puts another line in the place of one. What the old one settled is settled again only as
    /// the new one says.
    pub fn change_cash_line(&mut self, actor: &Actor, id: i64, line: &CashLine) -> Result<i64> {
        let tx = self.write()?;
        self.drop_cash_line(&tx, actor, id)?;
        let id = self.put_cash_line(&tx, actor, line)?;
        tx.commit()?;
        Ok(id)
    }

    /// Deletes a line of the register and what it settled.
    pub fn delete_cash_line(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        self.drop_cash_line(&tx, actor, id)?;
        tx.commit()?;
        Ok(())
    }

    /// The lines of one day of a register, the last one first.
    fn day_lines(&self, account: &Symbol, date: NaiveDate) -> Result<Vec<i64>> {
        let mut statement = self.conn.prepare(
            "SELECT id FROM entry WHERE date = ?2 AND (debit = ?1 OR credit = ?1) ORDER BY id DESC",
        )?;
        let rows = statement.query_map(params![account, date], |r| r.get(0))?;
        let lines: Vec<i64> = rows.collect::<rusqlite::Result<_>>()?;
        if lines.is_empty() {
            return Err(Error::UnknownRecord("Ziua"));
        }
        Ok(lines)
    }

    /// Deletes every line of a day, or none when one of them may not go.
    pub fn delete_cash_day(
        &mut self,
        actor: &Actor,
        account: &Symbol,
        date: NaiveDate,
    ) -> Result<()> {
        self.require_treasury(account)?;
        let tx = self.write()?;
        for id in self.day_lines(account, date)? {
            // A line of a compound entry goes with its first one.
            if tx
                .prepare("SELECT 1 FROM entry WHERE id = ?1")?
                .exists([id])?
            {
                self.drop_cash_line(&tx, actor, id)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Moves the lines of a day to another date. A line that settles invoices stays where it
    /// is: its payments, exchange difference and VAT hang on its date.
    pub fn move_cash_day(
        &mut self,
        actor: &Actor,
        account: &Symbol,
        date: NaiveDate,
        to: NaiveDate,
    ) -> Result<()> {
        self.require_treasury(account)?;
        let tx = self.write()?;
        self.check_date(actor, date)?;
        self.check_date(actor, to)?;
        for id in self.day_lines(account, date)? {
            if tx
                .prepare("SELECT 1 FROM payment WHERE entry = ?1")?
                .exists([id])?
            {
                return Err(Error::Refused(
                    "Ziua are linii care sting facturi. Modificați data fiecărei linii",
                ));
            }
            self.require_free_entry(id)?;
            tx.execute(
                "UPDATE entry SET date = ?2
                 WHERE id = ?1 OR compound = (SELECT compound FROM entry WHERE id = ?1)",
                params![id, to],
            )?;
        }
        let detail = format!("{account} {date} -> {to}");
        log(&tx, actor, "mutare zi de trezorerie", &detail)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn drop_cash_line(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        id: i64,
    ) -> Result<()> {
        let entry = self.entry(id)?;
        if self.require_treasury(&entry.debit).is_err() {
            self.require_treasury(&entry.credit)?;
        }
        let payments: Vec<i64> = tx
            .prepare("SELECT id FROM payment WHERE entry = ?1")?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        self.check_date(actor, entry.date)?;
        let undone = self.drop_instrument_vat(tx, actor, id)?;
        if payments.is_empty() && !undone {
            self.require_free_entry(id)?;
        }
        for payment in payments {
            self.drop_payment_vat(tx, actor, payment)?;
            self.drop_fx_difference(tx, payment)?;
            tx.execute("DELETE FROM payment WHERE id = ?1", [payment])?;
        }
        tx.execute(
            "DELETE FROM entry WHERE id = ?1 OR compound = ?2",
            params![id, entry.compound],
        )?;
        let detail = format!(
            "#{id} {} {}={} {}",
            entry.date, entry.debit, entry.credit, entry.amount
        );
        log(tx, actor, "ștergere linie de trezorerie", &detail)
    }

    /// Every movement of one treasury account, by day. The balance brought into the year
    /// is a day of its own, the day before the year or the starting month. An interval
    /// without an end, as the reference program proposes it, goes on through the years after `from`.
    pub fn cash_register(
        &self,
        account: &Symbol,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Register> {
        self.require_treasury(account)?;
        let first = year_start(from).max(self.require_start()?.first_day());
        let begin = from.max(first);
        if to < begin {
            return Err(Error::InvalidPeriod);
        }
        let mut balance = self
            .sums(begin, begin)?
            .get(account)
            .map_or(Money::ZERO, |s| s.prior.net());
        let mut register = Register::default();
        if from <= first && !balance.is_zero() {
            register.days.push(RegisterDay {
                date: first.pred_opt().ok_or(Error::InvalidPeriod)?,
                receipts: balance,
                closing: balance,
                ..RegisterDay::default()
            });
        }
        let mut source = self.conn.prepare(
            "SELECT EXISTS (SELECT 1 FROM document_entry WHERE entry = ?1),
                    EXISTS (SELECT 1 FROM payment WHERE entry = ?1)",
        )?;
        let mut due = self.conn.prepare(
            "SELECT d.direction, sum(p.amount),
                 sum((SELECT sum(vat) FROM payment_vat WHERE payment = p.id))
             FROM payment p JOIN document d ON d.id = p.document
             WHERE (p.entry = ?1
                     OR p.id IN (SELECT paid FROM instrument_vat WHERE settlement = ?1))
                 AND EXISTS (SELECT 1 FROM payment_vat WHERE payment = p.id)
             GROUP BY d.direction",
        )?;
        for entry in self.entries(begin, to)? {
            if entry.debit != *account && entry.credit != *account {
                continue;
            }
            if register.days.last().is_none_or(|d| d.date != entry.date) {
                register.days.push(RegisterDay {
                    date: entry.date,
                    opening: balance,
                    closing: balance,
                    ..RegisterDay::default()
                });
            }
            let Some(day) = register.days.last_mut() else {
                continue;
            };
            if entry.debit == *account {
                day.receipts += entry.amount;
                balance += entry.amount;
            } else {
                day.payments += entry.amount;
                balance -= entry.amount;
            }
            day.closing = balance;
            let mut vat = Money::ZERO;
            let mut rows = due.query([entry.id])?;
            while let Some(row) = rows.next()? {
                let (base, part): (Money, Money) = (row.get(1)?, row.get(2)?);
                match row.get(0)? {
                    Direction::Out => {
                        day.base_in += base;
                        day.vat_in += part;
                    }
                    Direction::In => {
                        day.base_out += base;
                        day.vat_out += part;
                    }
                }
                vat += part;
            }
            let (document, payment): (bool, bool) =
                source.query_row([entry.id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            register.lines.push(RegisterLine {
                entry,
                vat,
                source: match (document, payment) {
                    (true, _) => Source::Document,
                    (false, true) => Source::Payment,
                    (false, false) => Source::Free,
                },
            });
        }
        Ok(register)
    }

    /// Each partner's documents, unpaid and overdue amounts at a date.
    pub fn partner_statement(
        &self,
        direction: Direction,
        date: NaiveDate,
    ) -> Result<Vec<Statement>> {
        let filter = DocumentFilter {
            to: Some(date),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let mut documents = self.documents(direction, &filter)?;
        documents.sort_by(|a, b| a.partner_code.cmp(&b.partner_code));
        let mut paid_by_then = self.conn.prepare(
            "SELECT coalesce(sum(amount), 0) FROM payment WHERE document = ?1 AND date <= ?2",
        )?;
        let mut statements: Vec<Statement> = Vec::new();
        for document in documents {
            let paid: Money = paid_by_then.query_row(params![document.id, date], |r| r.get(0))?;
            let unpaid = document.owed - paid;
            let due = document.header.due.unwrap_or(document.header.date);
            let overdue = if due < date { unpaid } else { Money::ZERO };
            if statements
                .last()
                .is_none_or(|s| s.partner != document.header.partner)
            {
                statements.push(Statement {
                    partner: document.header.partner,
                    code: document.partner_code.clone(),
                    name: document.partner_name.clone(),
                    total: Money::ZERO,
                    unpaid: Money::ZERO,
                    overdue: Money::ZERO,
                    documents: Vec::new(),
                });
            }
            let Some(statement) = statements.last_mut() else {
                continue;
            };
            statement.total += document.total;
            statement.unpaid += unpaid;
            statement.overdue += overdue;
            if !unpaid.is_zero() {
                statement.documents.push(StatementLine {
                    id: document.id,
                    number: document.header.number,
                    date: document.header.date,
                    due,
                    total: document.total,
                    unpaid,
                    overdue,
                });
            }
        }
        Ok(statements)
    }
}
