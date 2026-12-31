//! Supplier and customer statements: the general page, the invoices and payments of one
//! partner with their links, the overdue list and the advances.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::document::{Direction, Document, DocumentFilter};
use crate::ledger::{Actor, Entry, Ledger, log};
use crate::money::Money;
use crate::partner::Partner;
use crate::report::Sums;
use crate::treasury::{Payment, check_amount};
use crate::{Error, Result};

#[derive(Debug, Clone, Serialize)]
pub struct PartnerTotals {
    pub partner: i64,
    pub code: String,
    pub name: String,
    pub email: String,
    /// Unpaid at the start of the period.
    pub initial: Money,
    pub invoiced: Money,
    pub paid: Money,
    /// The accounting balance at the end of the period of the account that is the partner's
    /// own, with the money that no invoice stands for. Without such an account, as with a
    /// cash account or a collective one, what the three columns before it leave.
    pub r#final: Money,
    /// What a payment could settle today of the invoices up to the end of the period.
    pub today: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct StatementInvoice {
    #[serde(flatten)]
    pub document: Document,
    pub payments: Vec<Payment>,
    /// What is owed on it, what was paid by the end of the period and what stood open then.
    pub owed: Money,
    pub paid: Money,
    pub r#final: Money,
}

/// Money on the partner account that may or may not be linked to invoices.
#[derive(Debug, Clone, Serialize)]
pub struct StatementPayment {
    #[serde(flatten)]
    pub entry: Entry,
    pub unlinked: Money,
    /// The invoices that it settles.
    pub documents: Vec<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartnerPage {
    pub invoices: Vec<StatementInvoice>,
    pub payments: Vec<StatementPayment>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Overdue {
    pub partner: String,
    pub code: String,
    pub tax_code: String,
    pub account: Option<Symbol>,
    /// The index under which SPV took the invoice.
    pub spv: String,
    pub document: i64,
    pub number: String,
    pub date: NaiveDate,
    pub due: NaiveDate,
    pub days: i64,
    pub total: Money,
    pub unpaid: Money,
    /// The interval of days late, as `0-30`.
    pub interval: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct Advance {
    pub date: NaiveDate,
    pub number: String,
    pub account: Symbol,
    pub explanation: String,
    /// Paid or received, and then invoiced or returned.
    pub given: Money,
    pub settled: Money,
    pub entry: i64,
}

/// The advances of one partner: what stood at the start of the period and moved in it.
#[derive(Debug, Clone, Serialize)]
pub struct AdvanceTotal {
    pub partner: i64,
    pub code: String,
    pub name: String,
    pub initial: Money,
    pub given: Money,
    pub settled: Money,
}

/// A link between a payment and an invoice that the books do not bear out.
#[derive(Debug, Clone, Serialize)]
pub struct BrokenLink {
    pub id: i64,
    pub date: NaiveDate,
    /// The number of the payment and that of the invoice.
    pub number: String,
    pub invoice: String,
    pub amount: Money,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Matching {
    /// The oldest invoices dated before the payment, instead of equal amounts.
    pub fifo: bool,
}

fn interval(days: i64) -> &'static str {
    match days {
        ..=30 => "0-30",
        31..=60 => "31-60",
        61..=90 => "61-90",
        91..=120 => "91-120",
        121..=180 => "121-180",
        _ => "peste 180",
    }
}

/// The balance of a partner account, positive when it is owed.
pub(crate) fn partner_balance(
    balances: &BTreeMap<Symbol, Sums>,
    direction: Direction,
    account: Option<&Symbol>,
) -> Money {
    account
        .and_then(|a| balances.get(a))
        .map_or(Money::ZERO, |s| {
            let net = (s.prior + s.current).net();
            match direction {
                Direction::In => -net,
                Direction::Out => net,
            }
        })
}

/// Entries that are not money of the partner: documents, exchange differences, closing
/// steps and revaluations.
const NOT_A_PAYMENT: &str = "e.id NOT IN (SELECT entry FROM document_entry)
    AND e.id NOT IN (SELECT entry FROM closing_entry)
    AND e.id NOT IN (SELECT entry FROM trade_step_entry)
    AND e.id NOT IN (SELECT difference FROM payment_fx WHERE difference IS NOT NULL)
    AND e.id NOT IN (SELECT vat_entry FROM payment WHERE vat_entry IS NOT NULL)";

impl Ledger {
    fn statement_partner(&self, direction: Direction, id: i64) -> Result<Partner> {
        self.partners(direction.partner_kind())?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or(Error::UnknownRecord("Terțul"))
    }

    /// What was paid on each document until two days, in lei or in its currency. A correction
    /// of the unpaid amount moved no money, so it is not among them.
    fn paid_by_document(
        &self,
        currency: bool,
        before: NaiveDate,
        to: NaiveDate,
    ) -> Result<HashMap<i64, (Money, Money)>> {
        let (amount, join) = if currency {
            ("f.amount", "JOIN payment_fx f ON f.payment = p.id")
        } else {
            ("p.amount", "")
        };
        let mut statement = self.conn.prepare(&format!(
            "SELECT p.document, coalesce(sum(CASE WHEN p.date <= ?1 THEN {amount} END), 0),
                    coalesce(sum(CASE WHEN p.date <= ?2 THEN {amount} END), 0)
             FROM payment p {join} WHERE p.document IS NOT NULL AND p.other IS NOT p.document
             GROUP BY p.document"
        ))?;
        let rows =
            statement.query_map([before, to], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What the month-end revaluations added to each document until two days and until now,
    /// without the part that its payments settled.
    fn revalued_by_document(
        &self,
        before: NaiveDate,
        to: NaiveDate,
    ) -> Result<HashMap<i64, [Money; 5]>> {
        let mut statement = self.conn.prepare(
            "SELECT document, sum(CASE WHEN date <= ?1 THEN added ELSE 0 END),
                    sum(CASE WHEN date <= ?2 THEN added ELSE 0 END),
                    sum(CASE WHEN date <= ?1 THEN settled ELSE 0 END),
                    sum(CASE WHEN date <= ?2 THEN settled ELSE 0 END), sum(added) - sum(settled)
             FROM (SELECT document, date(month || '-01', '+1 month', '-1 day') AS date,
                          difference AS added, 0 AS settled FROM revalued_document
                   UNION ALL
                   SELECT p.document, p.date, 0, f.revalued
                   FROM payment_fx f JOIN payment p ON p.id = f.payment
                   WHERE p.document IS NOT NULL)
             GROUP BY document",
        )?;
        let rows = statement.query_map([before, to], |r| {
            Ok((
                r.get(0)?,
                [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?],
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The general page: one row for each partner. Without a currency it is everything, in
    /// lei; `LEI` is only what was invoiced in lei.
    pub fn statement_totals(
        &self,
        direction: Direction,
        from: NaiveDate,
        to: NaiveDate,
        currency: Option<&str>,
    ) -> Result<Vec<PartnerTotals>> {
        if to < from {
            return Err(Error::InvalidPeriod);
        }
        let filter = DocumentFilter {
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let documents = self.documents(direction, &filter)?;
        let before = from.pred_opt().ok_or(Error::InvalidPeriod)?;
        // In one question each: a company has ten thousands of documents.
        let only_lei = currency == Some("LEI");
        let paid = self.paid_by_document(currency.is_some() && !only_lei, before, to)?;
        let revalued = if currency.is_none() {
            self.revalued_by_document(before, to)?
        } else {
            HashMap::new()
        };
        let foreign: HashSet<i64> = self
            .conn
            .prepare("SELECT document FROM document_fx")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut of_partner: HashMap<i64, Vec<&Document>> = HashMap::new();
        for document in &documents {
            let partner = document.header.partner;
            of_partner.entry(partner).or_default().push(document);
        }
        let balances = self.sums(crate::period::Month::of(to).first_day(), to)?;
        let mut rows = Vec::new();
        for partner in self.partners(direction.partner_kind())? {
            let mut row = PartnerTotals {
                partner: partner.id,
                code: partner.code,
                name: partner.name,
                email: partner.email,
                initial: Money::ZERO,
                invoiced: Money::ZERO,
                paid: Money::ZERO,
                r#final: Money::ZERO,
                today: Money::ZERO,
            };
            for document in of_partner.remove(&partner.id).unwrap_or_default() {
                let fx = if currency.is_some() && foreign.contains(&document.id) {
                    self.document_fx(document.id)?
                } else {
                    None
                };
                let (owed, today) = match (currency, fx) {
                    (None | Some("LEI"), None) => (document.owed, document.unpaid),
                    (Some(wanted), Some(fx)) if fx.currency == wanted => {
                        (fx.owed.unwrap_or_default(), self.unpaid_fx(document.id)?)
                    }
                    _ => continue,
                };
                let (early, late) = paid.get(&document.id).copied().unwrap_or_default();
                if document.header.date < from {
                    row.initial += owed - early;
                } else if document.header.date <= to {
                    row.invoiced += owed;
                }
                row.paid += late - early;
                // What a payment could settle of the invoices up to the end of the period.
                if document.header.date <= to {
                    row.today += today;
                }
                if let Some([added, added_to, settled, settled_to, left]) =
                    revalued.get(&document.id).copied()
                {
                    row.initial += added - settled;
                    row.invoiced += added_to - added;
                    row.paid += settled_to - settled;
                    if document.header.date <= to {
                        row.today += left;
                    }
                }
            }
            row.r#final = match (currency, &partner.account) {
                (None, Some(account)) if self.partner_of_account(account)? == Some(partner.id) => {
                    partner_balance(&balances, direction, Some(account))
                }
                _ => row.initial + row.invoiced - row.paid,
            };
            let has = [row.initial, row.invoiced, row.paid, row.today];
            if currency.is_none() || has.iter().any(|sum| !sum.is_zero()) {
                rows.push(row);
            }
        }
        Ok(rows)
    }

    /// The currency of each document in a currency.
    fn document_currencies(&self) -> Result<HashMap<i64, String>> {
        let mut statement = self
            .conn
            .prepare("SELECT document, currency FROM document_fx")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The money entries of a partner account. In a currency their amounts are in it, and
    /// only the entries that moved it or settled its invoices are there.
    fn partner_money(
        &self,
        direction: Direction,
        account: &Symbol,
        from: NaiveDate,
        to: NaiveDate,
        currency: Option<&str>,
    ) -> Result<Vec<StatementPayment>> {
        let side = match direction {
            Direction::In => "debit",
            Direction::Out => "credit",
        };
        let mut statement = self.conn.prepare(&format!(
            "SELECT e.*, (SELECT coalesce(sum(amount), 0) FROM payment WHERE entry = e.id)
                 AS linked,
                 (SELECT coalesce(max(amount), 0) FROM entry_fx
                  WHERE entry = e.id AND currency = ?4) AS held,
                 (SELECT coalesce(sum(f.amount), 0) FROM payment p
                  JOIN payment_fx f ON f.payment = p.id
                  JOIN document_fx d ON d.document = p.document
                  WHERE p.entry = e.id AND d.currency = ?4) AS settled,
                 EXISTS (SELECT 1 FROM entry_fx WHERE entry = e.id) AS foreign_money
             FROM entry e WHERE e.{side} = ?1 AND e.date BETWEEN ?2 AND ?3 AND {NOT_A_PAYMENT}
             ORDER BY e.date, e.id"
        ))?;
        let rows = statement.query_map(params![account, from, to, currency], |row| {
            let entry = Entry::from_row(row)?;
            let linked: Money = row.get("linked")?;
            Ok(match currency {
                None => Some((entry, linked)),
                Some("LEI") => (!row.get::<_, bool>("foreign_money")?).then_some((entry, linked)),
                Some(_) => {
                    let held: Money = row.get("held")?;
                    let settled: Money = row.get("settled")?;
                    let amount = if held.is_zero() { settled } else { held };
                    (!amount.is_zero()).then_some((Entry { amount, ..entry }, settled))
                }
            })
        })?;
        let mut documents = self
            .conn
            .prepare("SELECT document FROM payment WHERE entry = ?1 ORDER BY document")?;
        let mut payments = Vec::new();
        for row in rows {
            let Some((entry, linked)) = row? else {
                continue;
            };
            let mut unlinked = entry.amount - linked;
            // A currency payment books the difference apart, so its links can be larger.
            if !linked.is_zero() && unlinked.is_negative() != entry.amount.is_negative() {
                unlinked = Money::ZERO;
            }
            payments.push(StatementPayment {
                documents: documents
                    .query_map([entry.id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?,
                entry,
                unlinked,
            });
        }
        Ok(payments)
    }

    /// The invoices of the period and the payments made in it, in the currency of the
    /// general page.
    pub fn statement_partner_page(
        &self,
        direction: Direction,
        partner: i64,
        from: NaiveDate,
        to: NaiveDate,
        currency: Option<&str>,
    ) -> Result<PartnerPage> {
        let account = self.party(direction, partner)?.account;
        let filter = DocumentFilter {
            from: Some(from),
            to: Some(to),
            partner: Some(partner),
            validated: Some(true),
        };
        let currencies = self.document_currencies()?;
        let mut invoices = Vec::new();
        for mut document in self.documents(direction, &filter)? {
            let own = currencies.get(&document.id).map(String::as_str);
            let shown = match currency {
                None => true,
                Some("LEI") => own.is_none(),
                wanted => own == wanted,
            };
            if document.header.kind == "A" || !shown {
                continue;
            }
            let mut payments = self.payments(document.id)?;
            let mut owed = document.owed;
            if currency.is_some_and(|c| c != "LEI") {
                owed = self
                    .document_fx(document.id)?
                    .and_then(|fx| fx.owed)
                    .unwrap_or_default();
                document.unpaid = self.unpaid_fx(document.id)?;
                for payment in &mut payments {
                    payment.amount = self.payment_in_currency(payment.id)?;
                }
            }
            let paid = payments
                .iter()
                .filter(|p| p.date <= to && p.other != Some(document.id))
                .map(|p| p.amount)
                .sum();
            invoices.push(StatementInvoice {
                owed,
                paid,
                r#final: owed - paid,
                payments,
                document,
            });
        }
        Ok(PartnerPage {
            invoices,
            payments: self.partner_money(direction, &account, from, to, currency)?,
        })
    }

    /// What a payment of a document in a currency settled of it, in that currency.
    fn payment_in_currency(&self, payment: i64) -> Result<Money> {
        Ok(self
            .conn
            .query_row(
                "SELECT amount FROM payment_fx WHERE payment = ?1",
                [payment],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default())
    }

    /// Open invoices that are due for at least `days` at a date.
    pub fn overdue(
        &self,
        direction: Direction,
        date: NaiveDate,
        days: i64,
        partner: Option<i64>,
        from: Option<NaiveDate>,
        currency: Option<&str>,
    ) -> Result<Vec<Overdue>> {
        let filter = DocumentFilter {
            from,
            to: Some(date),
            partner,
            validated: Some(true),
        };
        let tax_codes: HashMap<i64, String> = self
            .partners(direction.partner_kind())?
            .into_iter()
            .map(|p| (p.id, p.tax_code))
            .collect();
        let currencies = self.document_currencies()?;
        let mut late = Vec::new();
        for mut document in self.documents(direction, &filter)? {
            let own = currencies.get(&document.id).map(String::as_str);
            match currency {
                None => {}
                Some("LEI") if own.is_none() => {}
                wanted @ Some(code) if code != "LEI" && own == wanted => {
                    document.unpaid = self.unpaid_fx(document.id)?;
                    document.total = self
                        .document_fx(document.id)?
                        .and_then(|fx| fx.owed)
                        .unwrap_or_default();
                }
                Some(_) => continue,
            }
            let due = document.header.due.unwrap_or(document.header.date);
            let behind = self.days_late(due, date)?;
            if document.unpaid.is_zero() || behind < days {
                continue;
            }
            late.push(Overdue {
                partner: document.partner_name.clone(),
                code: document.partner_code.clone(),
                tax_code: tax_codes
                    .get(&document.header.partner)
                    .cloned()
                    .unwrap_or_default(),
                account: document.account.clone(),
                spv: document.header.spv_id.clone(),
                document: document.id,
                number: document.header.number.clone(),
                date: document.header.date,
                due,
                days: behind,
                total: document.total,
                unpaid: document.unpaid,
                interval: interval(behind),
            });
        }
        late.sort_by(|a, b| (&a.partner, a.due).cmp(&(&b.partner, b.due)));
        Ok(late)
    }

    /// The movements on 409 (suppliers) or 419 (customers), each with its partner: that of
    /// the document which made it, of the other account or of the analytic.
    fn advance_movements(
        &self,
        direction: Direction,
        partners: &[Partner],
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<(i64, Advance)>> {
        let synthetic = match direction {
            Direction::In => "409",
            Direction::Out => "419",
        };
        let mut of_document = self.conn.prepare(
            "SELECT d.partner FROM document_entry x JOIN document d ON d.id = x.document
             WHERE x.entry = ?1",
        )?;
        let by_account: HashMap<&Symbol, i64> = partners
            .iter()
            .filter_map(|p| Some((p.account.as_ref()?, p.id)))
            .collect();
        let by_code: HashMap<&str, i64> =
            partners.iter().map(|p| (p.code.as_str(), p.id)).collect();
        let mut advances = Vec::new();
        for entry in self.entries(from, to)? {
            let debit = entry.debit.as_str().starts_with(synthetic);
            let advance = if debit {
                &entry.debit
            } else if entry.credit.as_str().starts_with(synthetic) {
                &entry.credit
            } else {
                continue;
            };
            let other = if debit { &entry.credit } else { &entry.debit };
            let made_by: Option<i64> =
                of_document.query_row([entry.id], |r| r.get(0)).optional()?;
            let analytic = advance.as_str().rsplit_once('.').map(|(_, code)| code);
            let Some(partner) = made_by
                .or_else(|| by_account.get(other).copied())
                .or_else(|| by_code.get(analytic?).copied())
            else {
                continue;
            };
            // A supplier advance grows on debit, a customer one on credit.
            let grows = debit == (direction == Direction::In);
            advances.push((
                partner,
                Advance {
                    date: entry.date,
                    number: entry.document.clone(),
                    account: advance.clone(),
                    explanation: entry.explanation.clone(),
                    given: if grows { entry.amount } else { Money::ZERO },
                    settled: if grows { Money::ZERO } else { entry.amount },
                    entry: entry.id,
                },
            ));
        }
        Ok(advances)
    }

    /// The advances of one partner in a period.
    pub fn advances(
        &self,
        direction: Direction,
        partner: i64,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<Advance>> {
        self.statement_partner(direction, partner)?;
        let partners = self.partners(direction.partner_kind())?;
        let movements = self.advance_movements(direction, &partners, from, to)?;
        Ok(movements
            .into_iter()
            .filter(|(of, _)| *of == partner)
            .map(|(_, advance)| advance)
            .collect())
    }

    /// The advances of every partner that has some: before the period and in it.
    pub fn advance_totals(
        &self,
        direction: Direction,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<AdvanceTotal>> {
        if to < from {
            return Err(Error::InvalidPeriod);
        }
        let partners = self.partners(direction.partner_kind())?;
        let mut sums: HashMap<i64, [Money; 3]> = HashMap::new();
        for (partner, advance) in
            self.advance_movements(direction, &partners, NaiveDate::MIN, to)?
        {
            let [initial, given, settled] = sums.entry(partner).or_default();
            if advance.date < from {
                *initial += advance.given - advance.settled;
            } else {
                *given += advance.given;
                *settled += advance.settled;
            }
        }
        Ok(partners
            .into_iter()
            .filter_map(|p| {
                let [initial, given, settled] = sums.remove(&p.id)?;
                Some(AdvanceTotal {
                    partner: p.id,
                    code: p.code,
                    name: p.name,
                    initial,
                    given,
                    settled,
                })
            })
            .collect())
    }

    fn require_adjustable(&self, document: &Document) -> Result<()> {
        self.require_lei(document.id)?;
        if document.cash_vat() {
            return Err(Error::Refused(
                "Facturile cu TVA la încasare nu se reglează din situație",
            ));
        }
        Ok(())
    }

    fn link_entry(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        entry: &Entry,
        document: &Document,
        amount: Money,
    ) -> Result<()> {
        self.require_adjustable(document)?;
        self.check_date(actor, entry.date)?;
        let account = document
            .account
            .clone()
            .ok_or_else(|| Error::NotValidated(document.header.number.clone()))?;
        let other = match document.header.direction {
            Direction::In if entry.debit == account => &entry.credit,
            Direction::Out if entry.credit == account => &entry.debit,
            _ => return Err(Error::Refused("Plata este pe alt cont decât factura")),
        };
        check_amount(amount, document.unpaid)?;
        tx.execute(
            "INSERT INTO payment (document, date, amount, account, entry)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![document.id, entry.date, amount, other, entry.id],
        )?;
        Ok(())
    }

    /// Links a part of an unlinked payment to an invoice. No accounting entry changes.
    pub fn link_payment(
        &mut self,
        actor: &Actor,
        entry: i64,
        document: i64,
        amount: Money,
    ) -> Result<()> {
        let tx = self.write()?;
        let entry = self.entry(entry)?;
        let document = self.document(document)?;
        let sql = format!("SELECT 1 FROM entry e WHERE e.id = ?1 AND {NOT_A_PAYMENT}");
        if !tx.prepare(&sql)?.exists([entry.id])? {
            return Err(Error::Refused("Înregistrarea nu este o plată"));
        }
        let linked: Money = tx.query_row(
            "SELECT coalesce(sum(amount), 0) FROM payment WHERE entry = ?1",
            [entry.id],
            |r| r.get(0),
        )?;
        check_amount(amount, entry.amount - linked)?;
        self.link_entry(&tx, actor, &entry, &document, amount)?;
        log(&tx, actor, "reglare plată", &document.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// Takes back the link of a payment to an invoice. The accounting entry stays.
    pub fn unlink_payment(&mut self, actor: &Actor, payment: i64) -> Result<()> {
        let tx = self.write()?;
        let (document, other): (i64, Option<i64>) = tx.query_row(
            "SELECT document, other FROM payment WHERE id = ?1",
            [payment],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let document = self.document(document)?;
        self.require_adjustable(&document)?;
        let waits = "SELECT 1 FROM payment_deferred WHERE payment = ?1
             UNION ALL SELECT 1 FROM instrument_vat WHERE paid = ?1";
        if tx.prepare(waits)?.exists([payment])? {
            return Err(Error::Refused(
                "Legătura vine dintr-un cec sau bilet la ordin. Ștergeți instrumentul",
            ));
        }
        if other.is_some() {
            // A storno settlement goes from both documents.
            self.remove_payment(&tx, actor, payment)?;
        } else {
            tx.execute("DELETE FROM payment WHERE id = ?1", [payment])?;
        }
        log(
            &tx,
            actor,
            "anulare legătură plată",
            &document.header.number,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The links that no longer fit: another account, or more than the entry or invoice.
    pub fn broken_links(&self, direction: Direction) -> Result<Vec<BrokenLink>> {
        let mut statement = self.conn.prepare(
            "SELECT p.id, p.date, coalesce(e.document, ''), d.number, p.amount
             FROM payment p JOIN document d ON d.id = p.document
             LEFT JOIN entry e ON e.id = p.entry
             WHERE d.direction = ?1 AND d.account IS NOT NULL AND p.id NOT IN
                 (SELECT payment FROM payment_fx)
             AND ((e.id IS NOT NULL AND d.account NOT IN (e.debit, e.credit))
                 OR (SELECT sum(amount) FROM payment WHERE document = d.id) * sign(d.owed)
                     > abs(d.owed)
                 OR (e.id IS NOT NULL AND e.id NOT IN (SELECT entry FROM payment_fx x
                         JOIN payment q ON q.id = x.payment WHERE q.entry IS NOT NULL)
                     AND (SELECT sum(abs(amount)) FROM payment WHERE entry = e.id
                             AND id NOT IN (SELECT back FROM instrument_vat
                                 UNION ALL SELECT paid FROM instrument_vat))
                         > abs(e.amount)))
             ORDER BY p.id",
        )?;
        let rows = statement.query_map([direction.code()], |r| {
            Ok(BrokenLink {
                id: r.get(0)?,
                date: r.get(1)?,
                number: r.get(2)?,
                invoice: r.get(3)?,
                amount: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Links the unlinked payments of a partner to its open invoices, and the storno
    /// documents to the positive ones. Gives the number of links made.
    pub fn match_payments(
        &mut self,
        actor: &Actor,
        direction: Direction,
        partner: Option<i64>,
        matching: &Matching,
    ) -> Result<usize> {
        let tx = self.write()?;
        let partners: Vec<i64> = match partner {
            Some(id) => vec![id],
            None => self
                .partners(direction.partner_kind())?
                .iter()
                .map(|p| p.id)
                .collect(),
        };
        let mut made = 0;
        for partner in partners {
            let account = self.party(direction, partner)?.account;
            // Dates are compared as text, so the bounds have four-digit years.
            let day = |year| NaiveDate::from_ymd_opt(year, 1, 1).ok_or(Error::InvalidPeriod);
            let money = self.partner_money(direction, &account, day(1900)?, day(9999)?, None)?;
            for payment in money {
                let mut left = payment.unlinked;
                let mut open = self.open_documents(direction, partner)?;
                open.retain(|d| !d.unpaid.is_negative() && self.require_adjustable(d).is_ok());
                open.sort_by_key(|d| (d.header.date, d.id));
                if matching.fifo {
                    open.retain(|d| d.header.date <= payment.entry.date);
                } else {
                    open.retain(|d| d.unpaid == left);
                    open.truncate(1);
                }
                for document in open {
                    if left <= Money::ZERO {
                        break;
                    }
                    let amount = left.min(document.unpaid);
                    self.link_entry(&tx, actor, &payment.entry, &document, amount)?;
                    left -= amount;
                    made += 1;
                }
            }
        }
        log(&tx, actor, "reglare automată", &made.to_string())?;
        tx.commit()?;
        Ok(made)
    }
}
