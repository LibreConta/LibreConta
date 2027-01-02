//! Declaration 394, the national trade of a VAT payer (schema v5, OPANAF of 2025): the
//! partners and their documents, which the accountant can leave out, and the file.
//!
//! Not built, and refused when the period has them: simplified invoices (type M).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use rusqlite::params;
use serde::Serialize;

use crate::company::Company;
use crate::company::has_valid_control_digit;
use crate::decimal::Percent;
use crate::declaration::{Draft, Fields, XmlFile, header_caen};
use crate::document::{Direction, Document, DocumentFilter, Line};
use crate::fiscal::{county, digits};
use crate::ledger::{Ledger, VatMode};
use crate::money::Money;
use crate::numbering::{NumberKind, split};
use crate::partner::{Partner, PartnerKind, PartnerStatus};
use crate::period::Month;
use crate::sgr::DEPOSIT_ACCOUNT;
use crate::vat::{Place, lei, nature};
use crate::xml::Writer;
use crate::{Error, Result};

const FORM: &str = "394";

/// The product codes of art. 331 for a reverse charge between VAT payers.
pub const REVERSE_CODES: [(&str, &str); 24] = [
    ("1001", "Grâu și meslin"),
    ("1002", "Secară"),
    ("1003", "Orz"),
    ("1004", "Ovăz"),
    ("1005", "Porumb"),
    ("1201", "Boabe de soia"),
    ("1205", "Semințe de rapiță"),
    ("120600", "Semințe de floarea-soarelui"),
    ("121291", "Sfeclă de zahăr"),
    ("10086000", "Triticale"),
    ("120400", "Semințe de in"),
    ("22", "Deșeuri feroase și neferoase"),
    ("23", "Masă lemnoasă"),
    ("24", "Certificate de emisii"),
    ("25", "Energie electrică"),
    ("26", "Certificate verzi"),
    ("27", "Construcții și terenuri"),
    ("28", "Aur de investiții"),
    ("29", "Telefoane mobile"),
    ("30", "Microprocesoare"),
    ("31", "Console de jocuri, tablete PC și laptopuri"),
    ("36", "Gaze naturale"),
    ("32", "Terenuri (achiziții de la persoane)"),
    ("33", "Construcții (achiziții de la persoane)"),
];

/// The codes of purchases from people who are not VAT payers.
pub const PERSON_CODES: [(&str, &str); 6] = [
    ("22", "Deșeuri feroase și neferoase"),
    ("23", "Masă lemnoasă"),
    ("32", "Terenuri"),
    ("33", "Construcții"),
    ("34", "Alte bunuri"),
    ("35", "Servicii"),
];

/// Every code that an article can carry.
pub fn product_codes() -> impl Iterator<Item = (&'static str, &'static str)> {
    let person = PERSON_CODES
        .into_iter()
        .filter(|p| REVERSE_CODES.iter().all(|r| r.0 != p.0));
    REVERSE_CODES.into_iter().chain(person)
}

/// The operations that a request for a refund marks, by their attribute of the form.
const REFUND_REASONS: [&str; 44] = [
    "achizitiiPE",
    "achizitiiCR",
    "achizitiiCB",
    "achizitiiCI",
    "achizitiiA",
    "achizitiiB24",
    "achizitiiB21",
    "achizitiiB11",
    "achizitiiB20",
    "achizitiiB19",
    "achizitiiB9",
    "achizitiiB5",
    "achizitiiS24",
    "achizitiiS21",
    "achizitiiS11",
    "achizitiiS20",
    "achizitiiS19",
    "achizitiiS9",
    "achizitiiS5",
    "importB",
    "acINecorp",
    "livrariBI",
    "BUN24",
    "BUN21",
    "BUN11",
    "BUN20",
    "BUN19",
    "BUN9",
    "BUN5",
    "valoareScutit",
    "BunTI",
    "Export",
    "LIntra",
    "Prest24",
    "Prest21",
    "Prest11",
    "Prest20",
    "Prest19",
    "Prest9",
    "Prest5",
    "PrestIntra",
    "PrestScutit",
    "livINecorp",
    "efectuat",
];

/// One document, operation type and rate.
#[derive(Debug, Clone, Serialize)]
pub struct Operation {
    pub document: i64,
    /// The type of the document in Intrări or Ieșiri.
    pub kind: String,
    pub date: NaiveDate,
    pub number: String,
    pub cash_vat: bool,
    /// `L`, `LS`, `A`, `AI`, `AS`, `N`, `V` or `C`; `bon` for a receipt of a cash register.
    pub operation: &'static str,
    /// Whole percent.
    pub rate: u32,
    pub base: Money,
    pub vat: Money,
    pub included: bool,
    #[serde(skip)]
    goods: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartnerRow {
    pub partner: i64,
    pub direction: Direction,
    pub code: String,
    pub name: String,
    pub country: String,
    /// Without the country prefix.
    pub tax_code: String,
    /// A Romanian tax code or CNP whose control digit is wrong.
    pub invalid: bool,
    pub county: String,
    pub city: String,
    pub address: String,
    pub affiliate: bool,
    /// 1 VAT payer in Romania, 2 not registered, 3 other member state, 4 outside the EU.
    pub partner_type: u8,
    pub person: bool,
    pub included: bool,
    pub documents: Vec<Operation>,
    pub base: Money,
    pub vat: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Declaration394 {
    pub month: Month,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub partners: Vec<PartnerRow>,
    pub fields: Fields,
    /// What the user should check by hand.
    pub notices: Vec<String>,
}

/// `charged` says that the documents of the period show the partner to be registered for
/// VAT, whatever the typed code looks like.
fn partner_type(partner: &Partner, charged: bool) -> u8 {
    let prefixed = partner.tax_code.trim().to_uppercase().starts_with("RO");
    // A CNP or no code at all shows nothing.
    let company = !matches!(digits(&partner.tax_code).len(), 0 | 13);
    match Place::of(&partner.country) {
        Place::Home if prefixed || charged && company => 1,
        Place::Home => 2,
        Place::Union => 3,
        Place::Abroad => 4,
    }
}

/// The operation of a group of lines and its rate. Empty when the declaration does not
/// take it.
fn operation(
    direction: Direction,
    document: &Document,
    rate: Percent,
    partner_type: u8,
    // The supplier applies cash VAT.
    cash: bool,
) -> Option<(&'static str, u32)> {
    let kind = document.header.kind.as_str();
    let rate = u32::try_from(rate.units() / 100).unwrap_or(0);
    match direction {
        Direction::Out => match kind {
            "A" | "n" => None,
            "B" | "C" => Some(("bon", rate)),
            "T" if partner_type == 1 => Some(("V", 0)),
            "U" | "H" => Some(("LS", 0)),
            _ => (rate != 0).then_some(("L", rate)),
        },
        Direction::In => match kind {
            "A" | "n" => None,
            // One without our tax code is only listed, not taken.
            "B" => (rate != 0).then_some(("bon", rate)),
            // A receipt with our tax code is a simplified invoice.
            "C" => (rate != 0 && partner_type == 1).then_some(("bon", rate)),
            "T" => (rate != 0 && partner_type != 2).then_some(("C", rate)),
            "U" | "H" => (partner_type == 1).then_some((if cash { "ASI" } else { "AS" }, 0)),
            _ if partner_type == 2 => Some(("N", 0)),
            _ => (partner_type == 1 && rate != 0).then_some((if cash { "AI" } else { "A" }, rate)),
        },
    }
}

/// The amounts of a self-invoice, by rate.
const SELF_INVOICE: [(u32, &str, &str); 7] = [
    (24, "baza24", "tva24"),
    (21, "baza21", "tva21"),
    (20, "baza20", "tva20"),
    (19, "baza19", "tva19"),
    (11, "baza11", "tva11"),
    (9, "baza9", "tva9"),
    (5, "baza5", "tva5"),
];

/// What groups the operations of the file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    partner_type: u8,
    operation: &'static str,
    rate: u32,
    partner: i64,
    /// The kind of paper of a purchase from a person.
    paper: Option<u8>,
    /// 1 goods, 2 services, where the form wants it.
    goods: Option<u8>,
}

#[derive(Default)]
struct Sum {
    documents: BTreeSet<i64>,
    base: Money,
    vat: Money,
    /// By product code, for reverse charge and for purchases from people.
    products: BTreeMap<String, (BTreeSet<i64>, Money, Money)>,
}

/// What was typed, or else what the books say.
fn or_else<'a>(typed: &'a str, known: &'a str) -> &'a str {
    if typed.is_empty() { known } else { typed }
}

impl Ledger {
    pub(crate) fn declaration_period(&self, month: Month) -> Result<(NaiveDate, NaiveDate, u32)> {
        if self.settings()?.vat == VatMode::None {
            return Err(Error::NotVatPayer);
        }
        let months = match self.settings()?.vat {
            VatMode::Quarterly => {
                if month.first_day().month0().is_multiple_of(3) {
                    return Err(Error::Refused(
                        "Plătitorul trimestrial alege luna a doua sau a treia din trimestru",
                    ));
                }
                month.first_day().month0() % 3 + 1
            }
            _ => 1,
        };
        let from = month
            .first_day()
            .checked_sub_months(chrono::Months::new(months - 1))
            .ok_or(Error::InvalidPeriod)?;
        let months = if months == 1 { 1 } else { 3 };
        Ok((from, month.last_day(), months))
    }

    pub fn declaration_394(&self, month: Month) -> Result<Declaration394> {
        let (from, to, _) = self.declaration_period(month)?;
        let fields = self.declaration_fields(FORM, &month.to_string())?;
        let ticked = |key: String, default: bool| fields.get(&key).map_or(default, |v| v == "1");
        // A company with cash VAT ticks TVA I on all its purchases, so the suppliers that
        // apply it are those checked in the settings.
        let trade = self.trade_options()?;
        let mut partners = Vec::new();
        for (direction, kind) in [
            (Direction::In, PartnerKind::Supplier),
            (Direction::Out, PartnerKind::Customer),
        ] {
            let known: BTreeMap<i64, Partner> = self
                .partners(kind)?
                .into_iter()
                .map(|p| (p.id, p))
                .collect();
            let filter = DocumentFilter {
                from: Some(from),
                to: Some(to),
                validated: Some(true),
                ..DocumentFilter::default()
            };
            let registered = self.registered_by_documents(direction, from, to)?;
            let mut rows: BTreeMap<i64, PartnerRow> = BTreeMap::new();
            for document in self.documents(direction, &filter)? {
                let Some(partner) = known.get(&document.header.partner) else {
                    continue;
                };
                let kind = partner_type(partner, registered.contains(&partner.id));
                let mut groups: BTreeMap<(&str, u32, Option<bool>), (Money, Money)> =
                    BTreeMap::new();
                let lines: Vec<Line> = self.lines(document.id)?;
                for line in &lines {
                    if line.account.belongs_to(DEPOSIT_ACCOUNT) {
                        continue;
                    }
                    let theirs = if trade.cash_vat {
                        trade.cash_vat_suppliers.contains(&partner.id)
                    } else {
                        document.header.cash_vat
                    };
                    let Some((op, rate)) = operation(direction, &document, line.rate, kind, theirs)
                    else {
                        continue;
                    };
                    let nature = matches!(op, "V" | "C" | "N")
                        .then(|| nature(&line.account, direction))
                        .flatten();
                    let sum = groups.entry((op, rate, nature)).or_default();
                    // Regimes that do not show VAT declare the whole amount.
                    if matches!(op, "LS" | "AS" | "ASI" | "N") {
                        sum.0 += line.total;
                    } else {
                        sum.0 += line.value;
                        sum.1 += if op == "V" { Money::ZERO } else { line.vat };
                    }
                }
                if groups.is_empty() {
                    continue;
                }
                let row = rows.entry(partner.id).or_insert_with(|| PartnerRow {
                    partner: partner.id,
                    direction,
                    code: partner.code.clone(),
                    name: partner.name.clone(),
                    country: partner.country.clone(),
                    tax_code: digits(&partner.tax_code),
                    invalid: partner.country == "RO"
                        && !partner.tax_code.trim().is_empty()
                        && !has_valid_control_digit(partner.tax_code.trim()),
                    county: partner.county.clone(),
                    city: partner.city.clone(),
                    address: partner.address.clone(),
                    affiliate: partner.status == PartnerStatus::Affiliate,
                    partner_type: kind,
                    person: partner.country == "RO"
                        && matches!(digits(&partner.tax_code).len(), 0 | 13),
                    // Purchases from abroad are declared in 390 and 301, not here.
                    included: ticked(
                        format!("partner:{}", partner.id),
                        !(direction == Direction::In && kind > 2),
                    ),
                    documents: Vec::new(),
                    base: Money::ZERO,
                    vat: Money::ZERO,
                });
                // Receipts exempt from the cash register (e), simplified invoices (M) and
                // receipts of purchases (B) start unticked, as in the reference program.
                let receipt = direction == Direction::In && document.header.kind == "B";
                let included = ticked(
                    format!("doc:{}", document.id),
                    !receipt && !matches!(document.header.kind.as_str(), "e" | "M"),
                );
                for ((op, rate, nature), (base, vat)) in groups {
                    if included {
                        row.base += base;
                        row.vat += vat;
                    }
                    row.documents.push(Operation {
                        document: document.id,
                        kind: document.header.kind.clone(),
                        date: document.header.date,
                        number: document.header.number.clone(),
                        cash_vat: document.header.cash_vat,
                        operation: op,
                        rate,
                        base,
                        vat,
                        included,
                        goods: nature,
                    });
                }
            }
            partners.extend(rows.into_values());
        }
        Ok(Declaration394 {
            month,
            from,
            to,
            partners,
            fields,
            notices: self.receipt_invoice_notice(from, to)?.into_iter().collect(),
        })
    }

    /// The partners whom their documents prove to be registered for VAT: only such a
    /// supplier charges it, and a domestic reverse charge needs two of them.
    fn registered_by_documents(
        &self,
        direction: Direction,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<BTreeSet<i64>> {
        let mut statement = self.conn.prepare(
            "SELECT d.partner FROM document d WHERE d.direction = ?1 AND d.account IS NOT NULL
                 AND d.date BETWEEN ?2 AND ?3 AND d.type <> 'A'
                 AND (d.type = 'T' OR d.direction = 'in' AND EXISTS (
                     SELECT 1 FROM document_line WHERE document = d.id AND vat <> 0))",
        )?;
        let rows =
            statement.query_map(rusqlite::params![direction.code(), from, to], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The receipts behind the receipt documents: the typed number of each, else one. A
    /// storno takes back those of what it cancels.
    fn receipt_count(&self, documents: &BTreeSet<i64>) -> Result<usize> {
        let mut count = 0;
        for &id in documents {
            let typed = self.document_extra(id)?.receipts.max(1);
            count += if self.document(id)?.total.is_negative() {
                -typed
            } else {
                typed
            };
        }
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// An invoice for a sale with a fiscal receipt (`f`) beside the receipts of the till
    /// (`B`): the typed total of the till must not hold the invoiced sales. ANAF, D394
    /// section G: receipts with an invoice of the period are not counted.
    pub(crate) fn receipt_invoice_notice(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Option<String>> {
        let both = self
            .conn
            .prepare(
                "SELECT 1 FROM document WHERE direction = 'out' AND owed IS NOT NULL
                     AND date BETWEEN ?1 AND ?2 AND type IN ('f', 'B')
                 GROUP BY direction HAVING count(DISTINCT type) = 2",
            )?
            .exists(params![from, to])?;
        Ok(both.then(|| {
            "Perioada are facturi cu bon fiscal (tip f) și bonuri de casă (tip B). Totalul \
             de tip B nu trebuie să cuprindă vânzările facturate, altfel ele se numără de \
             două ori în decontul 300 și în D394."
                .to_owned()
        }))
    }

    /// Invoices with a number that are not validated, or that have no line: the return
    /// lists them as cancelled.
    fn cancelled_invoices(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare(
            "SELECT number FROM document d WHERE direction = 'out' AND date BETWEEN ?1 AND ?2
                 AND type NOT IN ('A', 'B', 'C', 'n', 'L')
                 AND (account IS NULL
                     OR NOT EXISTS (SELECT 1 FROM document_line WHERE document = d.id))
             ORDER BY date, id",
        )?;
        let rows = statement.query_map(rusqlite::params![from, to], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Cash VAT that became due in the period, on documents of one direction, by rate and
    /// by whether the other side applies the system. A purchase can wait only because the
    /// company applies it.
    fn settled_vat(
        &self,
        direction: Direction,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<BTreeMap<(u32, bool), Money>> {
        let own = direction == Direction::In && self.options()?.cash_vat;
        let mut statement = self.conn.prepare(
            "SELECT v.rate, NOT ?4 OR d.partner IN (SELECT partner FROM cash_vat_partner),
                 sum(v.vat - v.nondeductible)
             FROM payment_vat v JOIN payment p ON p.id = v.payment
             JOIN document d ON d.id = p.document
             WHERE d.direction = ?1 AND p.date BETWEEN ?2 AND ?3 GROUP BY 1, 2",
        )?;
        let rows =
            statement.query_map(rusqlite::params![direction.code(), from, to, own], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, bool>(1)?,
                    r.get::<_, Money>(2)?,
                ))
            })?;
        let mut sums = BTreeMap::new();
        for row in rows {
            let (rate, theirs, vat) = row?;
            sums.insert((u32::try_from(rate / 100).unwrap_or(0), theirs), vat);
        }
        Ok(sums)
    }

    pub fn declaration_394_xml(&self, company: &Company, month: Month) -> Result<XmlFile> {
        self.declaration_394_draft(company, month)?.finished()
    }

    pub(crate) fn declaration_394_draft(&self, company: &Company, month: Month) -> Result<Draft> {
        let data = self.declaration_394(month)?;
        let months = self.declaration_period(month)?.2;
        let field = |name: &str| data.fields.get(name).map_or("", String::as_str);
        let mut problems = Vec::new();
        let payer = self.payer(company, &mut problems)?;
        let caen = header_caen(company, &data.fields, &mut problems);
        if payer.declarant.phone.is_empty() {
            problems.push("Completați telefonul declarantului".to_owned());
        }

        let mut known: BTreeMap<(i64, u8), Partner> = BTreeMap::new();
        for (side, kind) in [(0, PartnerKind::Supplier), (1, PartnerKind::Customer)] {
            for partner in self.partners(kind)? {
                known.insert((partner.id, side), partner);
            }
        }
        let mut sums: BTreeMap<Key, Sum> = BTreeMap::new();
        let mut receipts: BTreeSet<i64> = BTreeSet::new();
        let mut till: BTreeMap<u32, (Money, Money)> = BTreeMap::new();
        let mut till_total = Money::ZERO;
        let mut bought_receipts: BTreeMap<u32, (Money, Money)> = BTreeMap::new();
        let mut cash_system = field("cash_vat") == "1" || self.options()?.cash_vat;
        let mut issued: Vec<i64> = Vec::new();
        // Also those whose number is not one, which the file refuses.
        let mut invoices = 0;
        for row in &data.partners {
            let selling = row.direction == Direction::Out;
            // Self-invoices are listed on their own, not with the partners.
            if selling && row.tax_code == payer.cui {
                continue;
            }
            for op in &row.documents {
                if selling && op.cash_vat {
                    cash_system = true;
                }
                if !row.included || !op.included {
                    continue;
                }
                if op.kind == "M" {
                    problems.push(format!(
                        "{}: facturile simplificate nu se pot declara încă în D394",
                        op.number
                    ));
                    continue;
                }
                if op.operation == "bon" {
                    let sums = if selling {
                        receipts.insert(op.document);
                        till_total += op.base + op.vat;
                        &mut till
                    } else {
                        &mut bought_receipts
                    };
                    let sum = sums.entry(op.rate).or_default();
                    sum.0 += op.base;
                    sum.1 += op.vat;
                    continue;
                }
                let paper = (op.operation == "N").then_some(match op.kind.as_str() {
                    "O" => 2,
                    "Z" => 3,
                    "R" => 4,
                    _ => 1,
                });
                let wants_nature = matches!(op.operation, "V" | "C" | "N");
                let nature = op.goods.map(|g| if g { 1 } else { 2 });
                if wants_nature && row.partner_type <= 2 && nature.is_none() {
                    problems.push(format!(
                        "{}: din contul liniilor nu rezultă dacă sunt bunuri sau servicii",
                        op.number
                    ));
                }
                let sum = sums
                    .entry(Key {
                        partner_type: row.partner_type,
                        operation: op.operation,
                        rate: op.rate,
                        partner: row.partner,
                        paper,
                        goods: nature.filter(|_| wants_nature && row.partner_type <= 2),
                    })
                    .or_default();
                sum.documents.insert(op.document);
                sum.base += op.base;
                sum.vat += op.vat;
                let reverse = matches!(op.operation, "V" | "C") && row.partner_type == 1;
                let person = op.operation == "N" && row.person;
                if reverse || person {
                    // The code typed for the document, or else the one of its item.
                    let own = match field(&format!("code:{}", op.document)) {
                        "" => self.reverse_code_of(op.document)?,
                        typed => typed.to_owned(),
                    };
                    let code = own.as_str();
                    let listed = if person {
                        PERSON_CODES.iter().any(|c| c.0 == code)
                    } else {
                        REVERSE_CODES.iter().any(|c| c.0 == code)
                    };
                    if !listed {
                        problems.push(format!(
                            "{}: alegeți codul de produs pentru declarația 394",
                            op.number
                        ));
                        continue;
                    }
                    let product = sum.products.entry(code.to_owned()).or_default();
                    product.0.insert(op.document);
                    product.1 += op.base;
                    product.2 += op.vat;
                }
            }
        }
        // The invoices that the company issued, and those issued for it by customers.
        let filter = DocumentFilter {
            from: Some(data.from),
            to: Some(data.to),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let mut by_customers = Vec::new();
        for document in self.documents(Direction::Out, &filter)? {
            match document.header.kind.as_str() {
                "A" | "n" | "B" | "C" => {}
                "L" => by_customers.push(document),
                _ => {
                    invoices += 1;
                    if let Ok(number) = document.header.number.parse::<i64>() {
                        issued.push(number);
                    } else {
                        problems.push(format!(
                            "{}: seria facturilor cere numere formate doar din cifre",
                            document.header.number
                        ));
                    }
                }
            }
        }
        let registers = field("registers").parse::<u32>().unwrap_or(0);
        if !receipts.is_empty() && registers == 0 {
            problems.push("Completați numărul caselor de marcat (Alte informații)".to_owned());
        }
        let receipt_count = match field("receipts").parse::<usize>() {
            Ok(typed) => typed,
            Err(_) => self.receipt_count(&receipts)?,
        };

        let mut w = Writer::new();
        let text = |limit: usize, text: &str| text.chars().take(limit).collect::<String>();
        let signer = format!(
            "{} {}",
            payer.declarant.last_name, payer.declarant.first_name
        );

        let distinct = |wanted: u8| {
            let partners: BTreeSet<i64> = sums
                .keys()
                .filter(|k| k.partner_type == wanted)
                .map(|k| k.partner)
                .collect();
            partners.len()
        };
        let people_rows = sums.keys().filter(|k| k.partner_type == 2).count();
        let counts = [distinct(1), people_rows, distinct(3), distinct(4)];
        // The sums of the file in whole lei, each rounded once.
        let mut rows = Vec::new();
        for (key, sum) in &sums {
            rows.push((key.clone(), lei(sum.base)?, lei(sum.vat)?, sum));
        }
        let mut rates: BTreeSet<u32> = rows
            .iter()
            .filter(|r| r.0.rate != 0)
            .map(|r| r.0.rate)
            .collect();
        rates.extend(till.keys().filter(|r| **r != 0));
        rates.extend(bought_receipts.keys().filter(|r| **r != 0));
        // The receipts have a column for every rate, and each needs its summary.
        if !receipts.is_empty() {
            rates.extend([5, 9, 11, 19, 20, 21]);
        }
        let mut control: i64 = counts.iter().map(|c| *c as i64).sum();
        let summed = |operations: &[&str], rate: u32| {
            rows.iter()
                .filter(|r| operations.contains(&r.0.operation) && r.0.rate == rate)
                .fold((0, 0, 0), |a, r| {
                    (a.0 + r.3.documents.len(), a.1 + r.1, a.2 + r.2)
                })
        };
        for &rate in &rates {
            control +=
                summed(&["L"], rate).1 + summed(&["A", "C"], rate).1 + summed(&["AI"], rate).1;
        }

        // A self-invoice is an operation too (rule R200.1).
        let self_invoiced = data.partners.iter().any(|row| {
            row.direction == Direction::Out
                && row.tax_code == payer.cui
                && row.included
                && row.documents.iter().any(|op| op.included)
        });
        let efectuat = !rows.is_empty() || !receipts.is_empty() || self_invoiced;
        let kind = if months == 1 { "L" } else { "T" };
        let number = month.first_day().month().to_string();
        // Who prepared the file: the company, or the person or firm that was typed.
        let preparer = match (field("prep_name"), field("prep_code")) {
            ("", "") => (payer.name.as_str(), payer.cui.as_str()),
            (name, code) => {
                if name.is_empty() || !has_valid_control_digit(code) {
                    problems.push(
                        "Completați numele și codul fiscal sau CNP-ul celui care întocmește"
                            .to_owned(),
                    );
                }
                (name, code)
            }
        };
        let representative = field("rep_code");
        if !representative.is_empty() && !has_valid_control_digit(representative) {
            problems.push("CNP-ul sau NIF-ul reprezentantului nu este corect".to_owned());
        }
        let mut header: Vec<(&str, String)> = vec![
            ("xmlns", "mfp:anaf:dgti:d394:declaratie:v5".to_owned()),
            ("luna", number.clone()),
            ("an", month.year().to_string()),
            ("tip_D394", kind.to_owned()),
            ("sistemTVA", u8::from(cash_system).to_string()),
            ("op_efectuate", u8::from(efectuat).to_string()),
            ("prsAfiliat", {
                let any = data.partners.iter().any(|p| p.affiliate && p.included);
                u8::from(any).to_string()
            }),
            ("cui", payer.cui.clone()),
            ("caen", caen),
            ("den", payer.name.clone()),
            ("adresa", payer.address.clone()),
            ("telefon", text(15, &payer.declarant.phone)),
            ("totalPlata_A", control.to_string()),
            ("denR", text(200, or_else(field("rep_name"), &signer))),
            (
                "functie_reprez",
                text(
                    100,
                    or_else(field("rep_quality"), &payer.declarant.function),
                ),
            ),
            (
                "adresaR",
                text(200, or_else(field("rep_address"), &payer.address)),
            ),
            (
                "tip_intocmit",
                u8::from(field("prep_person") == "1").to_string(),
            ),
            ("den_intocmit", text(75, preparer.0)),
            ("cif_intocmit", preparer.1.to_owned()),
            ("optiune", u8::from(field("consult") == "1").to_string()),
        ];
        if field("prep_person") == "1" {
            header.push(("functie_intocmit", text(75, field("prep_quality"))));
        } else {
            let quality = match field("prep_quality") {
                "" => "Persoană juridică",
                typed => typed,
            };
            header.push(("calitate_intocmit", text(75, quality)));
        }
        if !payer.declarant.email.is_empty() {
            header.push(("mail", text(200, &payer.declarant.email)));
        }
        for (name, typed, limit) in [
            ("cifR", "rep_code", 13),
            ("telefonR", "rep_phone", 15),
            ("mailR", "rep_mail", 200),
        ] {
            if !field(typed).is_empty() {
                header.push((name, text(limit, field(typed))));
            }
        }
        w.open("declaratie394", &header);

        // The cash-VAT information of the period.
        let paid_bought = self.settled_vat(Direction::In, data.from, data.to)?;
        let paid_sold = self.settled_vat(Direction::Out, data.from, data.to)?;
        let of = |sums: &BTreeMap<(u32, bool), Money>, rate: u32, theirs: bool| -> Result<i64> {
            sums.get(&(rate, theirs)).map_or(Ok(0), |vat| lei(*vat))
        };
        let benefit_invoices = by_customers.len();
        let mut info: Vec<(String, String)> = Vec::new();
        let mut add = |name: &str, value: String| info.push((name.to_owned(), value));
        for (at, count) in counts.iter().enumerate() {
            add(&format!("nrCui{}", at + 1), count.to_string());
        }
        add("nr_BF_i1", receipt_count.to_string());
        add("incasari_i1", lei(till_total)?.to_string());
        add("incasari_i2", "0".to_owned());
        add("nrFacturi_terti", "0".to_owned());
        add("nrFacturi_benef", benefit_invoices.to_string());
        add("nrFacturi", invoices.to_string());
        add("nrFacturiL_PF", "0".to_owned());
        add("nrFacturiLS_PF", "0".to_owned());
        add("val_LS_PF", "0".to_owned());
        for rate in [24, 21, 11, 20, 19, 9, 5] {
            add(
                &format!("tvaDedAI{rate}"),
                of(&paid_bought, rate, true)?.to_string(),
            );
            if cash_system {
                add(
                    &format!("tvaDed{rate}"),
                    of(&paid_bought, rate, false)?.to_string(),
                );
                add(
                    &format!("tvaCol{rate}"),
                    of(&paid_sold, rate, true)?.to_string(),
                );
            }
        }
        // The refund of the negative balance asked in return 300.
        let refund = field("refund") == "1";
        add("solicit", u8::from(refund).to_string());
        // With a refund the form asks what kind of operations made the balance.
        if refund {
            for name in REFUND_REASONS {
                add(name, u8::from(field(name) == "1").to_string());
            }
        }
        w.empty("informatii", &info);

        // Section rezumat1: one for each partner type and rate, and for each paper.
        let mut summaries: BTreeSet<(u8, u32, Option<u8>)> = BTreeSet::new();
        for (key, ..) in &rows {
            summaries.insert((key.partner_type, key.rate, key.paper));
        }
        for &(partner_type, rate, paper) in &summaries {
            let mine = |operation: &str| {
                rows.iter()
                    .filter(|r| {
                        let k = &r.0;
                        (k.partner_type, k.rate, k.paper) == (partner_type, rate, paper)
                            && k.operation == operation
                    })
                    .fold((0, 0, 0), |a, r| {
                        (a.0 + r.3.documents.len(), a.1 + r.1, a.2 + r.2)
                    })
            };
            let mut attributes: Vec<(String, String)> = vec![
                ("tip_partener".to_owned(), partner_type.to_string()),
                ("cota".to_owned(), rate.to_string()),
            ];
            let mut three = |names: [&str; 3], values: (usize, i64, i64), vat: bool| {
                attributes.push((names[0].to_owned(), values.0.to_string()));
                attributes.push((names[1].to_owned(), values.1.to_string()));
                if vat {
                    attributes.push((names[2].to_owned(), values.2.to_string()));
                }
            };
            if rate != 0 {
                three(["facturiL", "bazaL", "tvaL"], mine("L"), true);
                if partner_type == 1 {
                    three(["facturiA", "bazaA", "tvaA"], mine("A"), true);
                    three(["facturiAI", "bazaAI", "tvaAI"], mine("AI"), true);
                }
                if partner_type != 2 {
                    three(["facturiC", "bazaC", "tvaC"], mine("C"), true);
                }
            } else {
                if partner_type != 2 || paper.is_none_or(|p| p == 1) {
                    three(["facturiLS", "bazaLS", ""], mine("LS"), false);
                }
                if partner_type == 1 {
                    three(["facturiAS", "bazaAS", ""], mine("AS"), false);
                    three(["facturiV", "bazaV", ""], mine("V"), false);
                }
                if partner_type == 2 && paper.is_some() {
                    let bought = mine("N");
                    attributes.push(("facturiN".to_owned(), bought.0.to_string()));
                    attributes.push(("document_N".to_owned(), paper.unwrap_or(1).to_string()));
                    attributes.push(("bazaN".to_owned(), bought.1.to_string()));
                }
            }
            // The products of this summary, cereals together under code 21.
            type Detail = [(usize, i64, i64); 3];
            let mut details: BTreeMap<String, Detail> = BTreeMap::new();
            for (key, _, _, sum) in &rows {
                if (key.partner_type, key.rate, key.paper) != (partner_type, rate, paper) {
                    continue;
                }
                let at = match key.operation {
                    "V" => 0,
                    "C" => 1,
                    "N" => 2,
                    _ => continue,
                };
                for (code, (documents, base, vat)) in &sum.products {
                    let cereal = code.len() >= 4;
                    let code = if cereal { "21" } else { code.as_str() };
                    let cell = &mut details.entry(code.to_owned()).or_default()[at];
                    cell.0 += documents.len();
                    cell.1 += lei(*base)?;
                    cell.2 += lei(*vat)?;
                }
            }
            if details.is_empty() {
                w.empty("rezumat1", &attributes);
                continue;
            }
            w.open("rezumat1", &attributes);
            for (code, [sold, bought, people]) in details {
                let mut detail = vec![("bun".to_owned(), code)];
                let mut push = |name: &str, value: String| detail.push((name.to_owned(), value));
                if partner_type == 1 && rate == 0 {
                    push("nrLivV", sold.0.to_string());
                    push("bazaLivV", sold.1.to_string());
                }
                if partner_type == 1 && rate != 0 {
                    push("nrAchizC", bought.0.to_string());
                    push("bazaAchizC", bought.1.to_string());
                    push("tvaAchizC", bought.2.to_string());
                }
                if partner_type == 2 {
                    push("nrN", people.0.to_string());
                    push("valN", people.1.to_string());
                }
                w.empty("detaliu", &detail);
            }
            w.close();
        }

        for &rate in &rates {
            let sold = summed(&["L"], rate);
            let bought = summed(&["A", "C"], rate);
            let cash = summed(&["AI"], rate);
            let read = |sums: &BTreeMap<u32, (Money, Money)>| -> Result<(i64, i64)> {
                let (base, vat) = sums.get(&rate).copied().unwrap_or_default();
                Ok((lei(base)?, lei(vat)?))
            };
            let paid = read(&bought_receipts)?;
            let till = read(&till)?;
            let mut attributes = vec![("cota", i64::from(rate))];
            for name in [
                "bazaFSLcod",
                "TVAFSLcod",
                "bazaFSL",
                "TVAFSL",
                "bazaFSA",
                "TVAFSA",
                "bazaFSAI",
                "TVAFSAI",
            ] {
                attributes.push((name, 0));
            }
            attributes.extend([
                ("bazaBFAI", paid.0),
                ("TVABFAI", paid.1),
                ("nrFacturiL", sold.0 as i64),
                ("bazaL", sold.1),
                ("tvaL", sold.2),
                ("nrFacturiA", bought.0 as i64),
                ("bazaA", bought.1),
                ("tvaA", bought.2),
                ("nrFacturiAI", cash.0 as i64),
                ("bazaAI", cash.1),
                ("tvaAI", cash.2),
                ("bazaL_PF", 0),
                ("tvaL_PF", 0),
            ]);
            attributes.extend([
                ("baza_incasari_i1", till.0),
                ("tva_incasari_i1", till.1),
                ("baza_incasari_i2", 0),
                ("tva_incasari_i2", 0),
            ]);
            let attributes: Vec<(&str, String)> = attributes
                .into_iter()
                .map(|(k, v)| (k, v.to_string()))
                .collect();
            w.empty("rezumat2", &attributes);
        }

        issued.sort_unstable();
        if let (Some(first), Some(last)) = (issued.first(), issued.last()) {
            let series = field("series");
            let typed = |name: &str, own: i64| match field(name) {
                "" => own.to_string(),
                text => text.to_owned(),
            };
            // The allocated ranges are those typed here, else those of `Numere și serii`
            // for sales of the year, else what was issued.
            let mut allocated = Vec::new();
            if field("series_from").is_empty() && field("series_to").is_empty() {
                for range in self.number_ranges()? {
                    if range.kind == NumberKind::Sale
                        && range.year == month.year()
                        && let (Some((own, from, _)), Some((_, to, _))) =
                            (split(&range.first), split(&range.last))
                    {
                        let own = if own.is_empty() { series } else { own };
                        allocated.push((1, own.to_owned(), from.to_string(), to.to_string()));
                    }
                }
            }
            if allocated.is_empty() {
                let (from, to) = (typed("series_from", *first), typed("series_to", *last));
                allocated.push((1, series.to_owned(), from, to));
            }
            allocated.push((2, series.to_owned(), first.to_string(), last.to_string()));
            for (kind, series, from, to) in allocated {
                let mut attributes = vec![("tip", kind.to_string())];
                if !series.is_empty() {
                    attributes.push(("serieI", text(20, &series)));
                }
                attributes.extend([("nrI", from), ("nrF", to)]);
                w.empty("serieFacturi", &attributes);
            }
        }
        for document in &by_customers {
            let buyer = known.get(&(document.header.partner, 1));
            let mut attributes = vec![
                ("tip", "3".to_owned()),
                ("nrI", text(20, &document.header.number)),
                ("nrF", text(20, &document.header.number)),
            ];
            if let Some(buyer) = buyer {
                attributes.push(("den", text(100, &buyer.name)));
                attributes.push(("cui", digits(&buyer.tax_code)));
            }
            w.empty("serieFacturi", &attributes);
        }

        for number in self.cancelled_invoices(data.from, data.to)? {
            let mut attributes = vec![("tip_factura", "2".to_owned())];
            attributes.push(("serie", text(20, field("series"))));
            attributes.push(("nr", text(20, &number)));
            attributes.retain(|(_, value)| !value.is_empty());
            w.empty("facturi", &attributes);
        }
        for row in &data.partners {
            if row.direction != Direction::Out || row.tax_code != payer.cui || !row.included {
                continue;
            }
            for op in row.documents.iter().filter(|op| op.included) {
                let mut attributes = vec![
                    ("tip_factura", "3".to_owned()),
                    ("nr", text(20, &op.number)),
                ];
                for rate in [24, 21, 20, 19, 11, 9, 5] {
                    let (base, vat) = if op.rate == rate {
                        (lei(op.base)?, lei(op.vat)?)
                    } else {
                        (0, 0)
                    };
                    let names = SELF_INVOICE
                        .iter()
                        .find(|(r, _, _)| *r == rate)
                        .map(|(_, base, vat)| (*base, *vat));
                    if let Some((base_name, vat_name)) = names {
                        attributes.push((base_name, base.to_string()));
                        attributes.push((vat_name, vat.to_string()));
                    }
                }
                w.empty("facturi", &attributes);
            }
        }

        for (key, base, vat, sum) in &rows {
            let side = u8::from(matches!(key.operation, "L" | "LS" | "V"));
            let Some(partner) = known.get(&(key.partner, side)) else {
                continue;
            };
            let code = digits(&partner.tax_code);
            let mut attributes: Vec<(&str, String)> = vec![
                ("tip", key.operation.to_owned()),
                ("tip_partener", key.partner_type.to_string()),
                ("cota", key.rate.to_string()),
            ];
            if !code.is_empty() {
                attributes.push(("cuiP", code.clone()));
            }
            attributes.push(("denP", text(200, &partner.name)));
            if key.partner_type == 2 && code.is_empty() {
                let found = county(&partner.county);
                if found.is_none() || partner.city.trim().is_empty() {
                    problems.push(format!(
                        "{}: completați județul și localitatea persoanei fără CNP",
                        partner.name
                    ));
                }
                attributes.push(("taraP", "RO".to_owned()));
                attributes.push(("locP", text(75, &partner.city)));
                attributes.push(("judP", format!("{:02}", found.map_or(0, |c| c.number))));
                attributes.push(("strP", text(75, &partner.address)));
            }
            if let Some(paper) = key.paper {
                attributes.push(("tip_document", paper.to_string()));
            }
            attributes.push(("nrFact", sum.documents.len().to_string()));
            attributes.push(("baza", base.to_string()));
            if matches!(key.operation, "L" | "C" | "A" | "AI") {
                attributes.push(("tva", vat.to_string()));
            }
            if sum.products.is_empty() {
                w.empty("op1", &attributes);
                continue;
            }
            w.open("op1", &attributes);
            // A document with several products counts once, with the largest of them.
            let mut counted: BTreeSet<i64> = BTreeSet::new();
            let mut products: Vec<_> = sum.products.iter().collect();
            products.sort_by_key(|p| std::cmp::Reverse(p.1.1.abs()));
            for (code, (documents, base, vat)) in products {
                let fresh = documents.iter().filter(|d| counted.insert(**d)).count();
                let mut detail = vec![
                    ("nrFactPR", fresh.to_string()),
                    ("codPR", code.clone()),
                    ("bazaPR", lei(*base)?.to_string()),
                ];
                if key.operation == "C" {
                    detail.push(("tvaPR", lei(*vat)?.to_string()));
                }
                w.empty("op11", &detail);
            }
            w.close();
        }

        if !receipts.is_empty() {
            let mut attributes: Vec<(&str, String)> = vec![
                ("tip_op2", "I1".to_owned()),
                ("luna", number),
                ("nrAMEF", registers.to_string()),
                ("nrBF", receipt_count.to_string()),
                ("total", lei(till_total)?.to_string()),
            ];
            for (base_name, vat_name, rate) in [
                ("baza20", "TVA20", 20),
                ("baza9", "TVA9", 9),
                ("baza5", "TVA5", 5),
                ("baza19", "TVA19", 19),
                ("baza21", "TVA21", 21),
                ("baza11", "TVA11", 11),
            ] {
                let (base, vat) = till.get(&rate).copied().unwrap_or_default();
                attributes.push((base_name, lei(base)?.to_string()));
                attributes.push((vat_name, lei(vat)?.to_string()));
            }
            w.empty("op2", &attributes);
        }
        Ok(Draft {
            file: XmlFile {
                name: format!("D394_{}_{month}.xml", payer.cui),
                xml: w.finish(),
            },
            problems,
        })
    }
}
