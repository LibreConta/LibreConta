//! The printed reports of the partner statements: unpaid invoices, invoices with their
//! payments, payments with the invoices that they settle, and the balance confirmation.

use chrono::NaiveDate;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::company::Company;
use crate::document::{Direction, DocumentFilter};
use crate::ledger::Ledger;
use crate::money::Money;
use crate::sales_print::PartyCard;
use crate::words::amount_in_words;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReportKind {
    /// The invoices with something unpaid at the end date.
    Unpaid,
    /// The invoices of the period with the payments made in it.
    Invoices,
    /// The payments of the period with the invoices that they settle.
    Payments,
}

/// A payment of an invoice, or an invoice that a payment settles.
#[derive(Debug, Clone, Serialize)]
pub struct Settled {
    pub date: NaiveDate,
    pub number: String,
    /// The part of the invoice that the payment settles.
    pub amount: Money,
    /// The money account of a payment, or the partner account of an invoice.
    pub account: Option<Symbol>,
    pub explanation: String,
    /// Of a settled invoice: its due date, the days from then to the payment and its sum.
    pub due: Option<NaiveDate>,
    pub days: i64,
    pub total: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReportRow {
    pub date: NaiveDate,
    pub number: String,
    pub due: Option<NaiveDate>,
    /// The invoice total, or the amount of the payment.
    pub total: Money,
    /// Unpaid of the invoice, or the part of the payment that settles nothing.
    pub open: Money,
    /// Of an invoice: unpaid at the start of the period, invoiced in it and paid in it.
    pub initial: Money,
    pub invoiced: Money,
    pub paid: Money,
    /// The partner account of an invoice, or the money account of a payment.
    pub account: Option<Symbol>,
    pub explanation: String,
    /// The index under which SPV took the invoice.
    pub spv: String,
    /// The payments of an invoice, or the invoices of a payment.
    pub links: Vec<Settled>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartnerReport {
    pub partner: i64,
    pub code: String,
    pub email: String,
    pub card: PartyCard,
    /// The partner account and, for everything in lei, its balance at the end of the period
    /// when the account is the partner's own.
    pub account: Option<Symbol>,
    pub balance: Option<Money>,
    pub rows: Vec<ReportRow>,
    pub total: Money,
    pub open: Money,
    /// The open sum in words, for the confirmation.
    pub words: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub company: PartyCard,
    pub partners: Vec<PartnerReport>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReportQuery {
    pub kind: ReportKind,
    pub from: NaiveDate,
    pub to: NaiveDate,
    #[serde(default)]
    pub partner: Option<i64>,
    #[serde(default)]
    pub currency: Option<String>,
}

/// A payment of the period, before what it settles is added.
fn payment_row(
    date: NaiveDate,
    number: String,
    account: Option<Symbol>,
    explanation: String,
) -> ReportRow {
    ReportRow {
        date,
        number,
        due: None,
        total: Money::ZERO,
        open: Money::ZERO,
        initial: Money::ZERO,
        invoiced: Money::ZERO,
        paid: Money::ZERO,
        account,
        explanation,
        spv: String::new(),
        links: Vec::new(),
    }
}

impl Ledger {
    pub fn partner_report(
        &self,
        company: &Company,
        direction: Direction,
        query: &ReportQuery,
    ) -> Result<Report> {
        let ReportQuery {
            kind,
            from,
            to,
            partner,
            ref currency,
        } = *query;
        if to < from {
            return Err(Error::InvalidPeriod);
        }
        let currency = currency.as_deref().filter(|c| !c.is_empty());
        let filter = DocumentFilter {
            to: Some(to),
            partner,
            validated: Some(true),
            ..DocumentFilter::default()
        };
        // Every validated invoice to the end date, in the wanted currency.
        let mut invoices = Vec::new();
        for document in self.documents(direction, &filter)? {
            if document.header.kind == "A" {
                continue;
            }
            let fx = self.document_fx(document.id)?;
            let (owed, total) = match (currency, fx) {
                (None, None) => (document.owed, document.total),
                (Some(wanted), Some(fx)) if fx.currency == wanted => {
                    let (_, lines) = self.fx_document(document.id)?;
                    let total = lines.iter().map(|l| l.fx.value + l.fx.vat).sum();
                    (fx.owed.unwrap_or_default(), total)
                }
                _ => continue,
            };
            invoices.push((document, owed, total));
        }
        // Payments of one document, by a date, in the wanted currency, and apart from them
        // what corrections of the unpaid amount took off it.
        let sql = match currency {
            None => {
                "SELECT p.date, coalesce(e.document, o.number, ''), p.amount, p.account,
                     coalesce(e.explanation, ''), coalesce(p.other = p.document, 0)
                 FROM payment p LEFT JOIN entry e ON e.id = p.entry
                 LEFT JOIN document o ON o.id = p.other
                 WHERE p.document = ?1 AND p.date <= ?2 AND p.id NOT IN
                     (SELECT back FROM instrument_vat UNION ALL SELECT paid FROM instrument_vat)
                 ORDER BY p.date, p.id"
            }
            Some(_) => {
                "SELECT p.date, coalesce(e.document, o.number), f.amount, p.account,
                     coalesce(e.explanation, ''), 0 FROM payment p
                 JOIN payment_fx f ON f.payment = p.id LEFT JOIN entry e ON e.id = p.entry
                 LEFT JOIN document o ON o.id = p.other
                 WHERE p.document = ?1 AND p.date <= ?2 ORDER BY p.date, p.id"
            }
        };
        let mut statement = self.conn.prepare(sql)?;
        let mut paid = |document: i64| -> Result<(Vec<Settled>, Money)> {
            let rows = statement.query_map(params![document, to], |r| {
                let settled = Settled {
                    date: r.get(0)?,
                    number: r.get(1)?,
                    amount: r.get(2)?,
                    account: r.get(3)?,
                    explanation: r.get(4)?,
                    due: None,
                    days: 0,
                    total: Money::ZERO,
                };
                Ok((settled, r.get::<_, bool>(5)?))
            })?;
            let mut links = Vec::new();
            let mut corrected = Money::ZERO;
            for row in rows {
                let (settled, correction) = row?;
                if correction {
                    corrected += settled.amount;
                } else {
                    links.push(settled);
                }
            }
            Ok((links, corrected))
        };
        let company = self.company_card(company)?;
        let balances = match currency {
            None => Some(self.sums(crate::period::Month::of(to).first_day(), to)?),
            Some(_) => None,
        };
        let mut partners = Vec::new();
        for found in self.partners(direction.partner_kind())? {
            if partner.is_some_and(|id| id != found.id) {
                continue;
            }
            let own = invoices
                .iter()
                .filter(|(d, _, _)| d.header.partner == found.id);
            let mut rows = Vec::new();
            match kind {
                ReportKind::Unpaid | ReportKind::Invoices => {
                    for (document, owed, total) in own {
                        let (links, corrected) = paid(document.id)?;
                        let settled: Money = links.iter().map(|l| l.amount).sum();
                        let open = *owed - settled - corrected;
                        let early: Money = links
                            .iter()
                            .filter(|l| l.date < from)
                            .map(|l| l.amount)
                            .sum();
                        let date = document.header.date;
                        let (initial, invoiced, paid_now) = if date < from {
                            (*owed - early, Money::ZERO, settled - early)
                        } else {
                            (Money::ZERO, *owed, settled)
                        };
                        let wanted = match kind {
                            ReportKind::Unpaid => !open.is_zero(),
                            _ => date >= from,
                        };
                        if wanted {
                            rows.push(ReportRow {
                                date,
                                number: document.header.number.clone(),
                                due: document.header.due,
                                total: *total,
                                open,
                                initial,
                                invoiced,
                                paid: paid_now,
                                account: document.account.clone(),
                                explanation: String::new(),
                                spv: document.header.spv_id.clone(),
                                links: links.into_iter().filter(|l| l.date >= from).collect(),
                            });
                        }
                    }
                }
                ReportKind::Payments => {
                    // Money entries, with what they settle; older invoices included.
                    let own: Vec<_> = own.collect();
                    let mut by_number: Vec<ReportRow> = Vec::new();
                    let mut entries: Vec<i64> = Vec::new();
                    for (document, owed, _) in &own {
                        for link in paid(document.id)?.0.into_iter().filter(|l| l.date >= from) {
                            let due = document.header.due.unwrap_or(document.header.date);
                            let settled = Settled {
                                date: document.header.date,
                                number: document.header.number.clone(),
                                account: document.account.clone(),
                                explanation: String::new(),
                                due: Some(due),
                                days: self.days_late(due, link.date)?,
                                total: *owed,
                                ..link.clone()
                            };
                            // The same number from another money account is another payment.
                            match by_number.iter_mut().find(|r| {
                                (r.date, &r.number, &r.account)
                                    == (link.date, &link.number, &link.account)
                            }) {
                                Some(row) => {
                                    row.total += link.amount;
                                    row.links.push(settled);
                                }
                                None => by_number.push(ReportRow {
                                    total: link.amount,
                                    links: vec![settled],
                                    ..payment_row(
                                        link.date,
                                        link.number,
                                        link.account,
                                        link.explanation,
                                    )
                                }),
                            }
                        }
                    }
                    // Payments that settle nothing yet show with their open part.
                    if currency.is_none() {
                        let page =
                            self.statement_partner_page(direction, found.id, from, to, None)?;
                        for payment in page.payments {
                            if payment.unlinked.is_zero() || entries.contains(&payment.entry.id) {
                                continue;
                            }
                            entries.push(payment.entry.id);
                            let entry = payment.entry;
                            let money = match direction {
                                Direction::In => entry.credit,
                                Direction::Out => entry.debit,
                            };
                            let money = Some(money);
                            match by_number.iter_mut().find(|r| {
                                (r.date, &r.number, &r.account)
                                    == (entry.date, &entry.document, &money)
                            }) {
                                Some(row) => {
                                    row.open += payment.unlinked;
                                    row.total += payment.unlinked;
                                }
                                None => by_number.push(ReportRow {
                                    total: payment.unlinked,
                                    open: payment.unlinked,
                                    ..payment_row(
                                        entry.date,
                                        entry.document,
                                        money,
                                        entry.explanation,
                                    )
                                }),
                            }
                        }
                    }
                    by_number.sort_by(|a, b| (a.date, &a.number).cmp(&(b.date, &b.number)));
                    rows = by_number;
                }
            }
            if rows.is_empty() {
                continue;
            }
            let total = rows.iter().map(|r| r.total).sum();
            let open: Money = rows.iter().map(|r| r.open).sum();
            let own_account = match &found.account {
                Some(account) => self.partner_of_account(account)? == Some(found.id),
                None => false,
            };
            let balance = balances.as_ref().filter(|_| own_account).map(|sums| {
                crate::statement::partner_balance(sums, direction, found.account.as_ref())
            });
            partners.push(PartnerReport {
                partner: found.id,
                code: found.code,
                email: found.email,
                account: found.account,
                balance,
                card: PartyCard {
                    name: found.name,
                    tax_code: found.tax_code,
                    trade_register: found.trade_register,
                    county: found.county,
                    city: found.city,
                    address: found.address,
                    iban: found.iban,
                    bank: found.bank,
                    ..PartyCard::default()
                },
                rows,
                total,
                open,
                words: amount_in_words(open, currency),
            });
        }
        Ok(Report { company, partners })
    }
}
