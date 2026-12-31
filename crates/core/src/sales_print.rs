//! The content of the printed invoice, delivery note and cash documents. The browser lays
//! it out; what the law asks for is gathered here: Cod fiscal (Legea 227/2015) art. 319
//! alin. (20) for invoices, OMFP 2634/2015 for the other documents.

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::account::Symbol;
use crate::company::Company;
use crate::currency::Rate;
use crate::decimal::{Percent, Price, Quantity};
use crate::document::{Direction, Document, DocumentFilter, Line};
use crate::ledger::{Ledger, VatMode};
use crate::lots::PrintedLot;
use crate::money::Money;
use crate::partner::{DeliveryAddress, Partner, PartnerKind};
use crate::vat::{EU, goods};
use crate::words::amount_in_words;
use crate::{Error, Result};

#[derive(Debug, Clone, Default, Serialize)]
pub struct PartyCard {
    pub name: String,
    pub tax_code: String,
    pub trade_register: String,
    pub capital: String,
    pub county: String,
    pub city: String,
    pub address: String,
    pub iban: String,
    pub bank: String,
    pub phone: String,
    pub email: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PrintLine {
    pub code: String,
    /// The code under which the customer knows the item, when recorded.
    pub client_code: String,
    pub name: String,
    pub notes: String,
    pub unit: String,
    pub quantity: Quantity,
    pub price: Price,
    pub value: Money,
    pub rate: Percent,
    pub vat: Money,
    pub total: Money,
    /// Price, value and VAT in the currency of the document.
    pub foreign: Option<(Price, Money, Money)>,
    pub serials: Vec<String>,
    pub lots: Vec<PrintedLot>,
    /// What the article says of itself, for the print forms that ask for it.
    pub nc_code: String,
    pub barcode: String,
    pub item_notes: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VatSummary {
    pub rate: Percent,
    pub base: Money,
    pub vat: Money,
}

/// Who takes the goods: the delegate of the customer or the sales agent.
#[derive(Debug, Clone, Serialize)]
pub struct Person {
    pub role: &'static str,
    pub name: String,
    pub id_series: String,
    pub id_number: String,
    pub id_issuer: String,
    pub vehicle: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PrintCurrency {
    pub code: String,
    pub rate: Rate,
    pub value: Money,
    pub vat: Money,
    pub total: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct PrintInvoice {
    pub title: &'static str,
    pub number: String,
    pub date: NaiveDate,
    pub due: NaiveDate,
    /// The day of the delivery, when it is before the day of issue.
    pub delivery: Option<NaiveDate>,
    pub supplier: PartyCard,
    pub customer: PartyCard,
    pub lines: Vec<PrintLine>,
    pub vat: Vec<VatSummary>,
    pub value: Money,
    pub vat_total: Money,
    pub total: Money,
    pub currency: Option<PrintCurrency>,
    pub mentions: Vec<String>,
    pub persons: Vec<Person>,
    pub addresses: Vec<DeliveryAddress>,
    pub notes: String,
    pub ref_rate: Option<Rate>,
    /// The kilograms of the articles that have a weight.
    pub weight: Quantity,
    pub validated: bool,
    /// The bank accounts of the company that can be printed, and the one chosen for this
    /// invoice. Empty means the accounts of the company setup.
    pub accounts: Vec<String>,
    pub account: String,
    /// The text that the print settings put under every invoice.
    pub invoice_note: String,
    /// The link of euPlătesc or Netopia for what is still owed.
    pub payment_link: Option<String>,
    /// The customer is a natural person, so his tax code is a CNP.
    pub person: bool,
    /// What the card of the customer notes about him.
    pub client_notes: String,
    /// What was collected or paid against the document so far.
    pub collections: Vec<Collected>,
    /// The cash collections, as their receipts.
    pub receipts: Vec<CashPaper>,
    /// What the customer owed at the date of the invoice, this one included.
    pub balance: Option<Money>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Collected {
    pub date: NaiveDate,
    pub number: String,
    pub amount: Money,
}

/// One line of the cash register or of the bank journal, as a document is made from it.
#[derive(Debug, Clone, Serialize)]
pub struct CashPaper {
    pub company: PartyCard,
    pub number: String,
    pub date: NaiveDate,
    /// Money came into the account.
    pub incoming: bool,
    pub account: Symbol,
    pub other: Symbol,
    pub amount: Money,
    /// Empty for lei.
    pub currency: String,
    pub words: String,
    pub explanation: String,
    pub partner: Option<PartyCard>,
    /// The documents that the line settles.
    pub settles: Vec<String>,
    /// Name, first name and position of the person who signs for the company.
    pub representative: (String, String, String),
}

impl Ledger {
    pub(crate) fn company_card(&self, company: &Company) -> Result<PartyCard> {
        let options = self.options()?;
        let prefix = if self.settings()?.vat == VatMode::None {
            ""
        } else {
            "RO"
        };
        Ok(PartyCard {
            name: company.name.clone(),
            tax_code: format!("{prefix}{}", company.tax_code),
            trade_register: company.trade_register.clone(),
            capital: company.share_capital.clone(),
            county: company.county.clone(),
            city: company.city.clone(),
            address: company.address.clone(),
            iban: company.iban_1.clone(),
            bank: company.bank_1.clone(),
            phone: options.phone,
            email: options.email,
        })
    }

    pub(crate) fn partner_of(&self, direction: Direction, id: i64) -> Result<Partner> {
        self.partners(direction.partner_kind())?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or(Error::UnknownRecord("Terțul"))
    }

    /// The invoices that a negative document takes back: the linked ones, else the ones
    /// that it was settled against.
    pub(crate) fn originals(&self, document: i64) -> Result<Vec<(String, NaiveDate)>> {
        let mut statement = self.conn.prepare(
            "SELECT number, date FROM document WHERE id IN
                 (SELECT original FROM storno_link WHERE document = ?1
                  UNION SELECT other FROM payment WHERE document = ?1 AND other <> ?1)
             ORDER BY date, id",
        )?;
        let rows = statement.query_map([document], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The legal mentions of an invoice, art. 319 alin. (20) lit. j) to r).
    fn mentions(
        &self,
        document: &Document,
        lines: &[Line],
        country: &str,
        autofactura: bool,
    ) -> Result<Vec<String>> {
        let header = &document.header;
        let mut mentions = Vec::new();
        let payer = self.settings()?.vat != VatMode::None;
        let chosen = self.print_settings()?;
        if !payer {
            let reason = match chosen.no_vat_reason.as_str() {
                "exempt" => {
                    "Operațiune scutită de TVA fără drept de deducere, art. 292 din Codul fiscal"
                }
                _ => "Neplătitor de TVA: regim special de scutire, art. 310 din Codul fiscal",
            };
            mentions.push(reason.to_owned());
        }
        if header.cash_vat {
            mentions.push("TVA la încasare".to_owned());
        }
        if autofactura {
            mentions.push("Autofactură".to_owned());
        }
        let kind = match header.kind.as_str() {
            "T" => Some("Taxare inversă"),
            "U" => Some("Regimul marjei - agenții de turism"),
            "H" => Some(match chosen.margin_goods.as_str() {
                "art" => "Regimul marjei - opere de artă",
                "antiques" => "Regimul marjei - obiecte de colecție și antichități",
                _ => "Regimul marjei - bunuri second-hand",
            }),
            "S" => Some("Scutit de TVA cu drept de deducere"),
            "D" => Some(
                "Scutit de TVA cu drept de deducere, art. 294 alin. (5) lit. a) și b) din \
                 Codul fiscal",
            ),
            "d" => Some(
                "Scutit de TVA cu drept de deducere, art. 294 alin. (5) lit. c) și d) din \
                 Codul fiscal",
            ),
            "n" => Some("Operațiune neimpozabilă în România"),
            "E" => Some("Neimpozabil în România, art. 278 alin. (4) - (7) din Codul fiscal"),
            "Y" => Some("Servicii, art. 278 alin. (1) din Codul fiscal"),
            "W" => Some("Transfer de bunuri, art. 270 alin. (10) din Codul fiscal"),
            "N" => Some("Nontransfer, art. 270 alin. (12) din Codul fiscal"),
            "X" => Some("Regim special, art. 314 - 315 din Codul fiscal"),
            _ => None,
        };
        mentions.extend(kind.map(str::to_owned));
        let untaxed = lines.iter().any(|l| l.rate == Percent::ZERO);
        if payer && kind.is_none() && untaxed {
            let abroad = country != "RO";
            let union = abroad && EU.contains(&country);
            let goods = lines.iter().find_map(|l| goods(&l.account, Direction::Out));
            let text = match (abroad, union, goods) {
                (true, true, Some(true)) => {
                    "Scutit de TVA cu drept de deducere, art. 294 alin. (2) lit. a) din Codul \
                     fiscal (livrare intracomunitară)"
                }
                (true, true, _) => "Taxare inversă, art. 278 alin. (2) din Codul fiscal",
                (true, false, Some(true)) => {
                    "Scutit de TVA cu drept de deducere, art. 294 alin. (1) lit. a) sau b) din \
                     Codul fiscal (export)"
                }
                (true, false, _) => "Neimpozabil în România, art. 278 alin. (2) din Codul fiscal",
                _ => "Scutit de TVA",
            };
            mentions.push(text.to_owned());
        }
        for (number, date) in self.originals(document.id)? {
            if document.total.is_negative() {
                let date = date.format("%d.%m.%Y");
                mentions.push(format!("Stornare la factura nr. {number} din {date}"));
            }
        }
        Ok(mentions)
    }

    /// The invoice or delivery note of a sale, or the invoice that the company writes in
    /// the name of a supplier (purchase type `L`).
    pub fn print_invoice(&self, company: &Company, id: i64) -> Result<PrintInvoice> {
        let document = self.document(id)?;
        let header = &document.header;
        let self_issued = header.direction == Direction::In && header.kind == "L";
        if header.direction == Direction::In && !self_issued {
            return Err(Error::Refused(
                "Factura se tipărește pentru ieșiri și pentru intrările de tip L",
            ));
        }
        let partner = self.partner_of(header.direction, header.partner)?;
        let own = self.company_card(company)?;
        let other = PartyCard {
            name: partner.name.clone(),
            tax_code: partner.tax_code.clone(),
            trade_register: partner.trade_register.clone(),
            capital: String::new(),
            county: partner.county.clone(),
            city: partner.city.clone(),
            address: partner.address.clone(),
            iban: partner.iban.clone(),
            bank: partner.bank.clone(),
            phone: partner.phone.clone(),
            email: partner.email.clone(),
        };
        // A sale to the company's own tax code is a self-invoice.
        let digits = |text: &str| {
            text.chars()
                .filter(char::is_ascii_digit)
                .collect::<String>()
        };
        let autofactura = self_issued
            || header.kind == "L"
            || digits(&partner.tax_code) == company.tax_code && !company.tax_code.is_empty();
        let lines = self.lines(id)?;
        let fx = self.document_fx(id)?;
        let serials = self.serials(id)?;
        let mut lots = self.printed_lots(id)?;
        let buyer = (header.direction == Direction::Out).then_some(header.partner);
        let mut known = self.conn.prepare(
            "SELECT i.weight, coalesce(c.code, ''), i.nc_code, i.barcode, i.notes FROM item i
             LEFT JOIN item_code c ON c.item = i.id AND c.partner = ?2 WHERE i.id = ?1",
        )?;
        let mut grams: i128 = 0;
        let mut printed = Vec::new();
        let mut vat: Vec<VatSummary> = Vec::new();
        let (mut foreign_value, mut foreign_vat) = (Money::ZERO, Money::ZERO);
        for line in &lines {
            let foreign = match &fx {
                Some(_) => self.line_fx(line.id)?.map(|f| (f.price, f.value, f.vat)),
                None => None,
            };
            if let Some((_, value, tax)) = foreign {
                foreign_value += value;
                foreign_vat += tax;
            }
            match vat.iter_mut().find(|v| v.rate == line.rate) {
                Some(sum) => {
                    sum.base += line.value;
                    sum.vat += line.vat;
                }
                None => vat.push(VatSummary {
                    rate: line.rate,
                    base: line.value,
                    vat: line.vat,
                }),
            }
            let mut article: [String; 4] = Default::default();
            if let Some(item) = line.item {
                let weight: Quantity = known.query_row(params![item, buyer], |r| {
                    for (at, text) in article.iter_mut().enumerate() {
                        *text = r.get(at + 1)?;
                    }
                    r.get(0)
                })?;
                grams += i128::from(weight.units()) * i128::from(line.quantity.units());
            }
            let [client_code, nc_code, barcode, item_notes] = article;
            printed.push(PrintLine {
                code: line.code.clone(),
                client_code,
                name: line.name.clone(),
                notes: line.notes.clone(),
                unit: line.unit.clone(),
                quantity: line.quantity,
                price: line.price,
                value: line.value,
                rate: line.rate,
                vat: line.vat,
                total: line.total,
                foreign,
                serials: serials
                    .get(&line.id)
                    .into_iter()
                    .flatten()
                    .map(|s| s.serial.clone())
                    .collect(),
                lots: lots.remove(&line.id).unwrap_or_default(),
                nc_code,
                barcode,
                item_notes,
            });
        }
        let mut persons = Vec::new();
        if !partner.delegate.is_empty() {
            persons.push(Person {
                role: "Delegat",
                name: partner.delegate.clone(),
                id_series: partner.id_series.clone(),
                id_number: partner.id_number.clone(),
                id_issuer: partner.id_issuer.clone(),
                vehicle: partner.vehicle.clone(),
            });
        }
        // An agent shows only with at least the series and number of the identity card.
        let agent = match header.agent {
            Some(agent) => self.agents()?.into_iter().find(|a| a.id == agent),
            None => None,
        };
        if let Some(agent) = agent
            && !agent.id_series.is_empty()
            && !agent.id_number.is_empty()
        {
            persons.push(Person {
                role: "Agent",
                name: agent.name,
                id_series: agent.id_series,
                id_number: agent.id_number,
                id_issuer: agent.id_issuer,
                vehicle: agent.vehicle,
            });
        }
        let note_date: Option<NaiveDate> = self.conn.query_row(
            "SELECT min(d.date) FROM note_link n JOIN document_line i ON i.id = n.line
             JOIN document_line o ON o.id = n.note_line JOIN document d ON d.id = o.document
             WHERE i.document = ?1",
            [id],
            |r| r.get(0),
        )?;
        let date = header.document_date.unwrap_or(header.date);
        let title = match header.kind.as_str() {
            "A" => "Aviz de însoțire a mărfii",
            "M" => "Factură simplificată",
            _ => "Factură",
        };
        let mentions = if header.kind == "A" {
            Vec::new()
        } else {
            self.mentions(&document, &lines, &partner.country, autofactura)?
        };
        let mut mentions = mentions;
        let excise = self.sale_excise(id)?.amount;
        if !excise.is_zero() {
            mentions.push(format!("Din care accize: {excise} lei"));
        }
        let currency = fx.map(|fx| PrintCurrency {
            code: fx.currency,
            rate: fx.rate,
            value: foreign_value,
            vat: foreign_vat,
            total: foreign_value + foreign_vat,
        });
        let (supplier, customer) = if self_issued {
            (other, own)
        } else {
            (own, other)
        };
        let ref_rate = self
            .conn
            .query_row(
                "SELECT ref_rate FROM sale_extra WHERE document = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let (accounts, account) = if header.direction == Direction::Out {
            self.invoice_accounts(company, id)?
        } else {
            (Vec::new(), String::new())
        };
        let collections = self
            .payments(id)?
            .into_iter()
            // A storno document settles without money.
            .filter(|p| p.account.is_some())
            .map(|p| Collected {
                date: p.date,
                number: p.number,
                amount: p.amount,
            })
            .collect();
        let out = header.direction == Direction::Out;
        let mut receipts = Vec::new();
        if out {
            let mut cash = self.conn.prepare(
                "SELECT DISTINCT entry FROM payment
                 WHERE document = ?1 AND account LIKE '531%' ORDER BY date, entry",
            )?;
            let entries: Vec<i64> = cash
                .query_map([id], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for entry in entries {
                receipts.push(self.cash_paper(company, entry)?);
            }
        }
        let balance = out
            .then(|| self.client_balance(header.partner, date))
            .transpose()?;
        let person = partner.country == "RO"
            && partner.tax_code.len() == 13
            && partner.tax_code.bytes().all(|b| b.is_ascii_digit());
        // Both have three decimals: the product has six, rounded half away from zero.
        let kilograms = (grams + grams.signum() * 500) / 1000;
        Ok(PrintInvoice {
            title,
            weight: Quantity::from_units(i64::try_from(kilograms).map_err(|_| Error::TooLarge)?),
            number: header.number.clone(),
            date,
            due: header.due.unwrap_or(header.date),
            delivery: note_date.filter(|d| *d < date),
            supplier,
            customer,
            lines: printed,
            vat,
            value: document.value,
            vat_total: document.vat,
            total: document.total,
            currency,
            mentions,
            persons,
            addresses: partner.addresses,
            notes: header.notes.clone(),
            ref_rate,
            validated: document.validated,
            accounts,
            account,
            invoice_note: self.print_settings()?.invoice_note,
            payment_link: self
                .payment_link(id)?
                .filter(|link| link.current)
                .map(|link| link.url),
            person,
            client_notes: partner.notes,
            collections,
            receipts,
            balance,
        })
    }

    /// What the validated sales to a customer up to a day still have to collect.
    pub(crate) fn client_balance(&self, partner: i64, until: NaiveDate) -> Result<Money> {
        let filter = DocumentFilter {
            to: Some(until),
            partner: Some(partner),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        Ok(self
            .documents(Direction::Out, &filter)?
            .iter()
            .map(|d| d.unpaid)
            .sum())
    }

    /// The partner of a register line: the one of the documents that it settles, else the
    /// one whose account is the other side.
    fn cash_partner(&self, entry: i64, other: &Symbol) -> Result<Option<Partner>> {
        let linked: Option<i64> = self
            .conn
            .query_row(
                "SELECT d.partner FROM payment p JOIN document d ON d.id = p.document
                 WHERE p.entry = ?1 LIMIT 1",
                [entry],
                |r| r.get(0),
            )
            .optional()?;
        let found: Option<(i64, String)> = self
            .conn
            .query_row(
                "SELECT id, kind FROM partner WHERE id = ?1 OR (?1 IS NULL AND account = ?2)
                 LIMIT 1",
                params![linked, other],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((id, kind)) = found else {
            return Ok(None);
        };
        let kind = if kind == "S" {
            PartnerKind::Supplier
        } else {
            PartnerKind::Customer
        };
        Ok(self.partners(kind)?.into_iter().find(|p| p.id == id))
    }

    /// The data of a receipt, a payment or collection disposition, a payment order, a
    /// transfer note or a loan contract for one line of a register.
    pub fn cash_paper(&self, company: &Company, entry: i64) -> Result<CashPaper> {
        let found = self.entry(entry)?;
        let treasury = self.settings()?.treasury;
        let money = |a: &Symbol| treasury.iter().any(|t| a.belongs_to(t.as_str()));
        let incoming = money(&found.debit);
        if !incoming && !money(&found.credit) {
            return Err(Error::Refused(
                "Alegeți o linie de casă, bancă sau deconturi",
            ));
        }
        let (account, other) = if incoming {
            (found.debit.clone(), found.credit.clone())
        } else {
            (found.credit.clone(), found.debit.clone())
        };
        let currency = self
            .conn
            .query_row(
                "SELECT currency, abs(amount) FROM entry_fx WHERE entry = ?1 AND account = ?2",
                params![entry, account],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Money>(1)?)),
            )
            .optional()?;
        let (amount, words) = match &currency {
            Some((code, amount)) => (*amount, amount_in_words(*amount, Some(code))),
            None => (found.amount, amount_in_words(found.amount, None)),
        };
        let mut statement = self.conn.prepare(
            "SELECT d.number || ' din ' || strftime('%d.%m.%Y', d.date) FROM payment p
             JOIN document d ON d.id = p.document WHERE p.entry = ?1 ORDER BY d.date, d.id",
        )?;
        let settles = statement
            .query_map([entry], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let partner = self.cash_partner(entry, &other)?.map(|p| PartyCard {
            name: p.name,
            tax_code: p.tax_code,
            trade_register: p.trade_register,
            capital: String::new(),
            county: p.county,
            city: p.city,
            address: p.address,
            iban: p.iban,
            bank: p.bank,
            phone: p.phone,
            email: p.email,
        });
        let declarant = self.declarant()?;
        Ok(CashPaper {
            company: self.company_card(company)?,
            number: found.document,
            date: found.date,
            incoming,
            account,
            other,
            amount,
            currency: currency.map(|c| c.0).unwrap_or_default(),
            words,
            explanation: found.explanation,
            partner,
            settles,
            representative: (
                declarant.last_name,
                declarant.first_name,
                declarant.function,
            ),
        })
    }
}
