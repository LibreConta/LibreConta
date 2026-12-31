//! e-Factura: the UBL 2.1 invoice and credit note of CIUS-RO (OMF 1366/2021, RO_CIUS 1.0.1,
//! validation artefacts 1.0.9 of mfinante.gov.ro) made from a validated document.
//!
//! The local checks cover the rules that these documents can break. ANAF's validator stays
//! the judge.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;

use crate::base64;
use crate::catalog::is_gln;
use crate::company::{Company, has_valid_control_digit};
use crate::decimal::{Percent, Price, Quantity};
use crate::document::{Direction, Document, DocumentFilter, DocumentHeader, Line};
use crate::efactura_auto::RETRY;
use crate::efactura_settings::{EfacturaSettings, bank_of};
use crate::fiscal::{county, digits, plain, sector};
use crate::fx::LineFx;
use crate::ledger::{Actor, Ledger, VatMode, log};
use crate::money::Money;
use crate::partner::Partner;
use crate::spv::UNSURE;
use crate::xml::Writer;
use crate::{Error, Result};

const CUSTOMIZATION: &str =
    "urn:cen.eu:en16931:2017#compliant#urn:efactura.mfinante.ro:CIUS-RO:1.0.1";
const UNITS: &str = include_str!("../data/units.tsv");

/// Says of a document `d` and its file `f`, when it has one, that ANAF has the invoice or may
/// have it. A file that is made again says nothing of the upload before it, but the history
/// does: only what ANAF rejected last is not there.
fn at_anaf_sql() -> String {
    format!(
        "f.id IS NULL AND d.direction = 'out' AND d.spv_id <> ''
         OR f.state IN ('sent', 'accepted') OR f.message LIKE '{UNSURE}%'
         OR f.state = 'generated' AND coalesce(
             (SELECT text FROM efactura_event WHERE document = d.id
                  AND (text LIKE 'Transmisă%' OR text LIKE 'Respinsă%') ORDER BY id DESC LIMIT 1),
             iif(d.spv_id <> '', '', 'Respinsă')) NOT LIKE 'Respinsă%'
         OR EXISTS (SELECT 1 FROM efactura_event
             WHERE document = d.id AND text LIKE 'Acceptată%')"
    )
}

/// What can be typed for one document and is found nowhere else.
pub const EXTRA_FIELDS: &[&str] = &[
    "buyer_reference",
    "project",
    "contract",
    "order",
    "receipt_advice",
    "despatch_advice",
    "accounting_reference",
    "delivery_date",
    "delivery_code",
    "delivery_name",
    "delivery_address",
    "delivery_city",
    "delivery_county",
    "exemption_code",
    "exemption_reason",
    "payee_name",
    "payee_id",
    "payee_legal_id",
    "enforcement",
    "credit_note",
    "original_number",
    "original_date",
    "note",
    "unit_code",
    "buyer_contact",
    "seller_contact",
    "no_due",
    "payment_terms",
];

pub type Extra = BTreeMap<String, String>;

/// The exemption codes that can be chosen, with the VAT category each one means.
pub const EXEMPTIONS: [(&str, &str, &str); 12] = [
    ("VATEX-EU-IC", "K", "Livrare intracomunitară scutită"),
    ("VATEX-EU-G", "G", "Export în afara Uniunii Europene"),
    ("VATEX-EU-AE", "AE", "Taxare inversă"),
    ("VATEX-EU-O", "O", "Operațiune în afara sferei TVA"),
    ("VATEX-EU-D", "E", "Regimul special al agențiilor de turism"),
    (
        "VATEX-EU-F",
        "E",
        "Regimul special pentru bunuri second-hand",
    ),
    ("VATEX-EU-I", "E", "Regimul special pentru opere de artă"),
    (
        "VATEX-EU-J",
        "E",
        "Regimul special pentru antichități și colecții",
    ),
    (
        "VATEX-EU-132",
        "E",
        "Scutire, art. 132 din Directiva 2006/112/CE",
    ),
    (
        "VATEX-EU-143",
        "E",
        "Scutire la import, art. 143 din Directiva 2006/112/CE",
    ),
    (
        "VATEX-EU-148",
        "E",
        "Scutire, art. 148 din Directiva 2006/112/CE",
    ),
    (
        "VATEX-EU-151",
        "E",
        "Scutire, art. 151 din Directiva 2006/112/CE",
    ),
];

/// One rule that was checked before the file is written.
#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub rule: &'static str,
    pub ok: bool,
    pub message: String,
}

/// A validated document that can be sent as an e-invoice.
#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub document: i64,
    /// `out` for a sale, `in` for a self-billed purchase.
    pub direction: Direction,
    pub partner: i64,
    pub kind: String,
    pub number: String,
    pub code: String,
    pub name: String,
    pub tax_code: String,
    pub date: NaiveDate,
    pub total: Money,
    pub currency: String,
    /// What the register said when the partner was last verified.
    pub registered: Option<bool>,
    /// Empty while no file was made.
    pub state: String,
    pub file: Option<i64>,
    pub upload_id: String,
}

/// A generated file and what happened to it.
#[derive(Debug, Clone, Serialize)]
pub struct SentFile {
    pub id: i64,
    pub document: i64,
    pub number: String,
    pub date: NaiveDate,
    pub partner: String,
    pub name: String,
    pub state: String,
    pub upload_id: String,
    pub message: String,
    pub created: String,
}

#[derive(Debug, Clone, Default)]
struct Party {
    name: String,
    /// BT-31 or BT-48.
    vat_id: String,
    /// BT-32, only for a seller outside VAT.
    tax_id: String,
    /// BT-30 or BT-47.
    legal_id: String,
    /// BT-29 or BT-46.
    identifier: String,
    street: String,
    city: String,
    /// `RO-CJ` inside Romania.
    county: String,
    country: String,
    contact: String,
    phone: String,
    email: String,
}

/// BT-136 to BT-140.
#[derive(Debug, Clone)]
struct LineAllowance {
    amount: Money,
    base: Money,
    reason: &'static str,
}

#[derive(Debug, Clone, Default)]
struct InvoiceLine {
    name: String,
    description: String,
    /// BT-127.
    note: String,
    unit: String,
    quantity: Quantity,
    /// BT-146 in hundred millionths.
    price: u128,
    /// BT-148, when the line itself was lowered by a discount.
    gross_price: Option<u128>,
    net: Money,
    vat: Money,
    category: &'static str,
    rate: Percent,
    code: String,
    buyer_code: String,
    barcode: String,
    nc: String,
    cpv: String,
    serials: Vec<String>,
    /// The lot chosen for the line, with its expiry.
    lots: Vec<String>,
    allowances: Vec<LineAllowance>,
}

#[derive(Debug, Clone)]
struct Allowance {
    /// A charge, such as the green tax, instead of a discount.
    charge: bool,
    amount: Money,
    vat: Money,
    reason: &'static str,
    category: &'static str,
    rate: Percent,
}

#[derive(Debug, Clone)]
struct Subtotal {
    category: &'static str,
    rate: Percent,
    taxable: Money,
    vat: Money,
    code: String,
    reason: String,
}

#[derive(Debug, Clone, Default)]
struct Delivery {
    date: Option<NaiveDate>,
    /// BT-71, a GLN or the name of the place.
    location: String,
    name: String,
    street: String,
    city: String,
    county: String,
    postal_code: String,
    country: String,
}

struct Invoice {
    number: String,
    date: NaiveDate,
    /// Empty when the invoice says that it has no due date.
    due: Option<NaiveDate>,
    type_code: &'static str,
    credit: bool,
    currency: String,
    notes: Vec<String>,
    order: String,
    contract: String,
    despatch: String,
    preceding: Vec<(String, Option<NaiveDate>)>,
    seller: Party,
    buyer: Party,
    delivery: Option<Delivery>,
    accounts: Vec<(String, String)>,
    lines: Vec<InvoiceLine>,
    allowances: Vec<Allowance>,
    subtotals: Vec<Subtotal>,
    line_total: Money,
    allowance_total: Money,
    charge_total: Money,
    exclusive: Money,
    vat: Money,
    /// BT-111, only for an invoice in currency.
    vat_lei: Option<Money>,
    inclusive: Money,
    prepaid: Money,
    payable: Money,
    payment_terms: String,
    /// Name, type and content of the attached files.
    attachments: Vec<(String, String, Vec<u8>)>,
    /// BT-160, the explanation of the serial numbers.
    serial_label: String,
    extra: Extra,
    /// Problems found while the data was gathered.
    problems: Vec<Check>,
}

/// A line of the document with its amounts in the currency of the invoice.
struct Source {
    line: Line,
    price: Price,
    value: Money,
    vat: Money,
}

/// What happened to the e-invoice of a document.
#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub at: String,
    pub text: String,
}

fn problem(rule: &'static str, message: impl Into<String>) -> Check {
    Check {
        rule,
        ok: false,
        message: message.into(),
    }
}

/// The units of the list: as they are typed, their UN/ECE code and their name.
pub(crate) fn units() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    let lines = UNITS.lines().filter(|l| !l.starts_with('#'));
    lines.filter_map(|l| {
        let mut cells = l.split('\t');
        Some((cells.next()?, cells.next()?, cells.next()?))
    })
}

/// The UN/ECE code of a unit of the program.
pub(crate) fn unit_code(unit: &str) -> Option<&'static str> {
    let wanted = unit.trim().trim_end_matches('.').to_uppercase();
    if wanted.is_empty() {
        return Some("C62");
    }
    // A unit typed as its code stays as it is.
    let found = units().find(|(name, code, _)| *name == wanted || *code == wanted);
    found.map(|(_, code, _)| code).filter(|code| *code != "-")
}

/// The program's unit of a UN/ECE code, or the code itself.
pub(crate) fn unit_of_code(code: &str) -> String {
    units()
        .find(|(_, c, _)| *c == code)
        .map_or_else(|| code.to_owned(), |(name, _, _)| name.to_owned())
}

fn cut(text: &str, limit: usize) -> String {
    text.trim().chars().take(limit).collect()
}

/// Splits a long note into the pieces that BR-RO-L300 allows.
fn pieces(text: &str, limit: usize) -> Vec<String> {
    let chars: Vec<char> = text.trim().chars().collect();
    chars.chunks(limit).map(|c| c.iter().collect()).collect()
}

/// The text after a label such as `Contract:` in the notes of a document.
fn labelled(notes: &str, label: &str) -> String {
    notes
        .lines()
        .find_map(|line| line.trim().strip_prefix(label))
        .map(|rest| rest.trim().to_owned())
        .unwrap_or_default()
}

/// The unit price that gives the value: the typed one, or else with up to eight decimals,
/// because the base quantity (BT-149) is not sent.
fn unit_price(value: Money, quantity: Quantity, price: Price) -> u128 {
    let value = u128::from(value.bani().unsigned_abs());
    let units = u128::from(quantity.units().unsigned_abs());
    let typed = u128::from(price.units().unsigned_abs()) * 10_000;
    let fits = quantity
        .times(price)
        .is_ok_and(|product| u128::from(product.bani().unsigned_abs()) == value);
    if fits || units == 0 {
        typed
    } else {
        (value * 1_000_000_000 + units / 2) / units
    }
}

/// Between four and eight decimals.
fn price_text(price: u128) -> String {
    let mut text = format!("{}.{:08}", price / 100_000_000, price % 100_000_000);
    let keep = text.len() - 4;
    while text.len() > keep && text.ends_with('0') {
        text.pop();
    }
    text
}

fn discount_reason(account: &str) -> &'static str {
    let under = |list: &[&str]| list.iter().any(|a| account.starts_with(a));
    match () {
        _ if under(&["667", "767", "676"]) => "scont",
        _ if under(&["709", "609"]) => "reducere comercială",
        _ => "discount",
    }
}

/// A line that takes money off the invoice: on an account of discounts, or named so.
fn is_discount_line(line: &Line) -> bool {
    let name = plain(&line.name);
    discount_reason(line.account.as_str()) != "discount"
        || name.starts_with("discount")
        || name.starts_with("reducere")
}

fn two(amount: Money) -> String {
    amount.to_string()
}

fn percent(rate: Percent) -> String {
    rate.to_string()
}

/// The documents that go to RO e-Factura: sales and self-billed purchases. A sale of type
/// `L` was issued by the customer, so it goes only when asked for.
fn sendable(direction: Direction, kind: &str) -> bool {
    match direction {
        Direction::Out => matches!(
            kind,
            "" | "f" | "M" | "T" | "S" | "D" | "d" | "U" | "H" | "e" | "E" | "X" | "Y" | "L" | "s"
        ),
        Direction::In => kind == "L",
    }
}

/// The county code and the city of an address inside Romania. Bucharest names its sector.
fn place(country: &str, county_text: &str, city: &str, street: &str) -> (String, String) {
    // Abroad the region stays as typed.
    if country != "RO" {
        return (county_text.trim().to_owned(), city.trim().to_owned());
    }
    let Some(found) = county(county_text) else {
        return (String::new(), city.trim().to_owned());
    };
    let city = match found.code {
        "B" => sector(&[city, street]).map_or_else(|| city.to_owned(), |s| format!("SECTOR{s}")),
        _ => city.to_owned(),
    };
    let city = if city.trim().is_empty() {
        "Fără".to_owned()
    } else {
        city.trim().to_owned()
    };
    (format!("RO-{}", found.code), city)
}

fn or_missing(text: &str) -> String {
    match text.trim() {
        "" => "Fără".to_owned(),
        text => text.to_owned(),
    }
}

/// A partner as the buyer, or as the seller of a self-billed invoice.
fn partner_party(partner: &Partner) -> Party {
    let tax: String = partner
        .tax_code
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase();
    let prefixed = tax.len() > 2 && tax.chars().take(2).all(|c| c.is_ascii_alphabetic());
    let (county, city) = place(
        &partner.country,
        &partner.county,
        &partner.city,
        &partner.address,
    );
    let person = partner.country == "RO" && !prefixed && (tax.is_empty() || tax.len() == 13);
    let register = partner.trade_register.trim();
    let legal_id = match () {
        _ if person && tax.is_empty() => "0000000000000".to_owned(),
        // The trade register of a VAT payer, the tax code of anyone else.
        _ if prefixed && partner.country == "RO" && !register.is_empty() => register.to_owned(),
        _ => digits(&tax),
    };
    Party {
        name: partner.name.clone(),
        vat_id: if prefixed { tax.clone() } else { String::new() },
        tax_id: String::new(),
        legal_id,
        identifier: if person { String::new() } else { digits(&tax) },
        street: or_missing(&partner.address),
        city,
        county,
        country: partner.country.clone(),
        contact: partner.delegate.clone(),
        phone: partner.phone.clone(),
        email: partner.email.clone(),
    }
}

impl Ledger {
    /// The typed fields of a document.
    pub fn efactura_extra(&self, document: i64) -> Result<Extra> {
        let mut statement = self
            .conn
            .prepare("SELECT field, value FROM efactura_extra WHERE document = ?1")?;
        let rows = statement.query_map([document], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_efactura_extra(
        &mut self,
        actor: &Actor,
        document: i64,
        extra: &Extra,
    ) -> Result<()> {
        let tx = self.write()?;
        let number = self.document(document)?.header.number;
        tx.execute("DELETE FROM efactura_extra WHERE document = ?1", [document])?;
        for (field, value) in extra {
            if !EXTRA_FIELDS.contains(&field.as_str()) {
                return Err(Error::Invalid(format!("Câmpul „{field}” nu există")));
            }
            if value.chars().count() > 500 {
                return Err(Error::Invalid(format!("Câmpul „{field}” este prea lung")));
            }
            if field.ends_with("_date") && !value.is_empty() {
                value
                    .parse::<NaiveDate>()
                    .map_err(|_| Error::OutOfRange("Data"))?;
            }
            if !value.trim().is_empty() {
                tx.execute(
                    "INSERT INTO efactura_extra VALUES (?1, ?2, ?3)",
                    params![document, field, value.trim()],
                )?;
            }
        }
        log(&tx, actor, "date e-Factura", &number)?;
        tx.commit()?;
        Ok(())
    }

    /// Sales and self-billed purchases of the period. Those already sent or accepted only
    /// with `all`.
    pub fn efactura_candidates(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        all: bool,
    ) -> Result<Vec<Candidate>> {
        if to < from {
            return Err(Error::InvalidPeriod);
        }
        let filter = DocumentFilter {
            from: Some(from),
            to: Some(to),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let files = self.efactura_files()?;
        let settings = self.efactura_settings()?;
        let mut candidates = Vec::new();
        for direction in [Direction::Out, Direction::In] {
            let partners: BTreeMap<i64, Partner> = self
                .partners(direction.partner_kind())?
                .into_iter()
                .map(|p| (p.id, p))
                .collect();
            for document in self.documents(direction, &filter)? {
                if !sendable(direction, &document.header.kind) {
                    continue;
                }
                let file = files.iter().find(|f| f.document == document.id);
                let state = file.map_or("", |f| f.state.as_str()).to_owned();
                if !all && matches!(state.as_str(), "sent" | "accepted") {
                    continue;
                }
                let partner = partners.get(&document.header.partner);
                // A foreign customer gets the invoice through SPV only when it has VAT.
                let foreign = partner.is_some_and(|p| p.country != "RO");
                if direction == Direction::Out
                    && foreign
                    && document.vat.is_zero()
                    && !settings.currency_without_vat
                {
                    continue;
                }
                let registered = self
                    .conn
                    .query_row(
                        "SELECT registered FROM efactura_partner WHERE partner = ?1",
                        [document.header.partner],
                        |r| r.get::<_, Option<bool>>(0),
                    )
                    .optional()?
                    .flatten();
                candidates.push(Candidate {
                    registered,
                    document: document.id,
                    direction,
                    partner: document.header.partner,
                    kind: document.header.kind.clone(),
                    number: document.header.number.clone(),
                    code: document.partner_code,
                    name: document.partner_name,
                    tax_code: partner.map(|p| p.tax_code.clone()).unwrap_or_default(),
                    date: document.header.date,
                    total: document.total,
                    currency: self
                        .currency_of(document.id)?
                        .unwrap_or_else(|| "RON".to_owned()),
                    state,
                    file: file.map(|f| f.id),
                    upload_id: file.map_or_else(String::new, |f| f.upload_id.clone()),
                });
            }
        }
        candidates.sort_by_key(|c| (c.date, c.document));
        Ok(candidates)
    }

    fn partner(&self, direction: Direction, id: i64) -> Result<Partner> {
        self.partners(direction.partner_kind())?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or(Error::UnknownRecord("Partenerul"))
    }

    fn company_party(&self, company: &Company, settings: &EfacturaSettings) -> Result<Party> {
        let declarant = self.declarant()?;
        let options = self.options()?;
        let outside = self.settings()?.vat == VatMode::None;
        let cui = digits(&company.tax_code);
        let (county, city) = place("RO", &company.county, &company.city, &company.address);
        let first = |own: &str, other: &str| {
            let own = own.trim();
            if own.is_empty() { other.trim() } else { own }.to_owned()
        };
        Ok(Party {
            name: company.name.clone(),
            vat_id: if outside {
                String::new()
            } else {
                format!("RO{cui}")
            },
            tax_id: if outside { cui.clone() } else { String::new() },
            legal_id: match company.trade_register.trim() {
                "" => cui.clone(),
                register => register.to_owned(),
            },
            identifier: first(&settings.seller_identifier, &cui),
            street: or_missing(&company.address),
            city,
            county,
            country: "RO".to_owned(),
            contact: first(
                &settings.seller_contact,
                &format!("{} {}", declarant.last_name, declarant.first_name),
            ),
            phone: first(&options.phone, &declarant.phone),
            email: first(&options.email, &declarant.email),
        })
    }

    /// The category of a line and why it has no VAT: the code and the text.
    fn category(
        &self,
        document: &Document,
        source: &Source,
        outside: bool,
        abroad: bool,
        extra: &Extra,
    ) -> std::result::Result<(&'static str, String, String), Check> {
        let line = &source.line;
        let kind = document.header.kind.as_str();
        let get = |key: &str| extra.get(key).map_or("", String::as_str);
        let chosen = EXEMPTIONS.iter().find(|e| e.0 == get("exemption_code"));
        let reason = get("exemption_reason");
        let with = |category, code: &str, text: &str| {
            let text = if reason.is_empty() { text } else { reason };
            Ok((category, code.to_owned(), cut(text, 100)))
        };
        if !get("exemption_code").is_empty() && chosen.is_none() {
            return Err(problem("BR-CL-22", "Codul de scutire nu este cunoscut"));
        }
        if outside {
            return with("O", "VATEX-EU-O", "Neplătitor de TVA");
        }
        let sale = document.header.direction == Direction::Out;
        if kind == "T" && sale {
            return with("AE", "VATEX-EU-AE", "Taxare inversă");
        }
        // Margin schemes do not show the VAT (art. 311 and 312 of the Fiscal Code).
        if kind == "U" {
            return with(
                "E",
                "VATEX-EU-D",
                "Regim special agenții de turism, art. 311 Cod fiscal",
            );
        }
        if kind == "H" {
            // Goods of another kind than those of the company are chosen on the invoice.
            if let Some((code, category, text)) =
                chosen.filter(|c| ["VATEX-EU-F", "VATEX-EU-I", "VATEX-EU-J"].contains(&c.0))
            {
                return with(category, code, text);
            }
            let goods = self.print_settings().unwrap_or_default().margin_goods;
            let (code, text) = match goods.as_str() {
                "art" => (
                    "VATEX-EU-I",
                    "Regim special opere de artă, art. 312 Cod fiscal",
                ),
                "antiques" => (
                    "VATEX-EU-J",
                    "Regim special obiecte de colecție și antichități, art. 312 Cod fiscal",
                ),
                _ => (
                    "VATEX-EU-F",
                    "Regim special bunuri second-hand, art. 312 Cod fiscal",
                ),
            };
            return with("E", code, text);
        }
        if line.rate != Percent::ZERO {
            if matches!(kind, "S" | "D" | "d" | "s") {
                return Err(problem(
                    "BR-E-05",
                    format!("{}: un document scutit are cota TVA zero", line.name),
                ));
            }
            return with("S", "", "");
        }
        if let Some((code, category, text)) = chosen {
            return with(category, code, text);
        }
        match kind {
            "S" => with("E", "", "Scutit cu drept de deducere"),
            "s" => with(
                "E",
                "",
                "Scutit fără drept de deducere, art. 292 Cod fiscal",
            ),
            "D" => with(
                "E",
                "",
                "Scutit cu drept de deducere, art. 294 alin. (5) lit. a) și b) Cod fiscal",
            ),
            "d" => with(
                "E",
                "",
                "Scutit cu drept de deducere, art. 294 alin. (5) lit. c) și d) Cod fiscal",
            ),
            // Services taxed where the customer is (art. 278 (2), written as `Y`).
            "Y" if abroad => with("AE", "VATEX-EU-AE", "Taxare inversă"),
            _ if abroad => Err(problem(
                "BR-E-10",
                format!(
                    "{}: partener din străinătate cu TVA zero, alegeți motivul scutirii",
                    line.name
                ),
            )),
            _ => Ok(("Z", String::new(), String::new())),
        }
    }

    /// The numbers of the contract, the order and the delivery notes that the document
    /// was made from, and the delivery date of the order.
    fn sources(&self, document: i64) -> Result<(String, String, String, Option<NaiveDate>)> {
        let list = |sql: &str| -> Result<Vec<String>> {
            let mut statement = self.conn.prepare(sql)?;
            let rows = statement.query_map([document], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let contract = list(
            "SELECT c.number FROM installment i JOIN contract c ON c.id = i.contract
             WHERE i.document = ?1",
        )?;
        let order = list(
            "SELECT DISTINCT o.number FROM order_link k
             JOIN order_line l ON l.id = k.order_line
             JOIN trade_order o ON o.id = l.trade_order
             JOIN document_line d ON d.id = k.line WHERE d.document = ?1 ORDER BY o.number",
        )?;
        let notes = list(
            "SELECT DISTINCT n.number FROM note_link k
             JOIN document_line l ON l.id = k.line
             JOIN document_line source ON source.id = k.note_line
             JOIN document n ON n.id = source.document WHERE l.document = ?1 ORDER BY n.number",
        )?;
        let delivered: Option<NaiveDate> = self.conn.query_row(
            "SELECT max(coalesce(l.delivery, o.delivery)) FROM order_link k
             JOIN order_line l ON l.id = k.order_line
             JOIN trade_order o ON o.id = l.trade_order
             JOIN document_line d ON d.id = k.line WHERE d.document = ?1",
            [document],
            |r| r.get(0),
        )?;
        Ok((
            contract.join(", "),
            order.join(", "),
            notes.join(", "),
            delivered,
        ))
    }

    /// The lines with their amounts in the currency of the document.
    fn invoice_sources(&self, document: i64, foreign: bool) -> Result<Vec<Source>> {
        let mut sources = Vec::new();
        for line in self.lines(document)? {
            let fx: Option<LineFx> = if foreign {
                Some(self.line_fx(line.id)?.unwrap_or_default())
            } else {
                None
            };
            let (price, value, vat) = match fx {
                Some(fx) => (fx.price, fx.value, fx.vat),
                None => (line.price, line.value, line.vat),
            };
            sources.push(Source {
                line,
                price,
                value,
                vat,
            });
        }
        Ok(sources)
    }

    /// The discounts that belong to single lines: the target of each separate discount
    /// line, and the lines that were lowered, each with the amount. Records that no longer
    /// match their line are left out.
    fn line_discounts(
        &self,
        document: i64,
        sources: &[Source],
    ) -> Result<(BTreeMap<i64, i64>, BTreeMap<i64, Money>)> {
        let mut statement = self.conn.prepare(
            "SELECT k.line, k.target, k.amount, k.value FROM line_discount k
             JOIN document_line l ON l.id = k.line WHERE l.document = ?1",
        )?;
        let rows = statement.query_map([document], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, Money>(2)?,
                r.get::<_, Money>(3)?,
            ))
        })?;
        let (mut folded, mut lowered) = (BTreeMap::new(), BTreeMap::new());
        for row in rows {
            let (line, target, amount, value) = row?;
            let Some(source) = sources.iter().find(|s| s.line.id == line) else {
                continue;
            };
            if source.value != value {
                continue;
            }
            let Some(target) = target else {
                lowered.insert(line, amount);
                continue;
            };
            let fits = sources.iter().any(|s| {
                s.line.id == target
                    && s.value >= amount
                    && s.line.rate == source.line.rate
                    && source.value == -amount
            });
            if fits {
                folded.insert(line, target);
            }
        }
        Ok((folded, lowered))
    }

    fn invoice_notes(
        &self,
        document: &Document,
        partner: &Partner,
        settings: &EfacturaSettings,
        typed: &str,
        excise: Money,
    ) -> Result<Vec<String>> {
        let header = &document.header;
        let mut notes = Vec::new();
        let mut add = |text: &str| notes.extend(pieces(text, 300));
        if header.kind == "M" {
            add("Factură simplificată");
        }
        if header.kind == "L" {
            add("Autofactură");
        }
        // The mention that art. 319 (20) lit. p) of the Fiscal Code asks for.
        if header.cash_vat && header.direction == Direction::Out {
            add("TVA la încasare");
        }
        if settings.header_info {
            add(&header.notes);
        }
        add(typed);
        if let Some(fx) = self.document_fx(document.id)? {
            // Rates have six decimals; four say the same for those of BNR.
            let rate = price_text(u128::from(fx.rate.units().unsigned_abs()) * 100);
            if settings.reference_rate {
                add(&format!(
                    "Curs de referință: 1 {} = {rate} RON",
                    fx.currency
                ));
            }
            // Self-billed imports book the goods and the VAT at different rates.
            if header.kind == "L" && fx.rate != fx.reception_rate {
                add(&format!("Cursul facturii: 1 {} = {rate} RON", fx.currency));
            }
        }
        if settings.client_info && header.direction == Direction::Out {
            add(&partner.notes);
        }
        for text in [
            &settings.extra_info_1,
            &settings.extra_info_2,
            &settings.extra_info_3,
        ] {
            add(text);
        }
        if !excise.is_zero() {
            add(&format!("Accize, cu titlu informativ: {excise} lei"));
        }
        if settings.client_balance && header.direction == Direction::Out {
            let balance = self.client_balance(header.partner, header.date)?;
            add(&format!(
                "Sold client la {}: {balance} lei",
                header.date.format("%d.%m.%Y")
            ));
        }
        if settings.collections {
            for payment in self.payments(document.id)? {
                add(&format!(
                    "Încasat {} lei la {}, document {}",
                    payment.amount,
                    payment.date.format("%d.%m.%Y"),
                    payment.number
                ));
            }
        }
        Ok(notes)
    }

    /// The typed delivery data over that of the chosen place of the customer.
    fn delivery(
        &self,
        partner: &Partner,
        extra: &Extra,
        cross_border: bool,
        ordered: Option<NaiveDate>,
    ) -> Result<Option<Delivery>> {
        let get = |key: &str| extra.get(key).map_or("", String::as_str);
        // The place is the one chosen from the list, or the one with the typed address.
        let (code, typed) = (get("delivery_code"), get("delivery_address"));
        let chosen = self.places(Some(partner.id))?.into_iter().find(|p| {
            if code.is_empty() {
                !typed.is_empty() && p.street == typed
            } else {
                p.code == code
            }
        });
        let chosen = chosen.unwrap_or_default();
        let date = get("delivery_date").parse().ok().or(ordered);
        // An intra-Community supply needs the place of delivery (BR-IC-12). Without a
        // typed one the goods go to the buyer.
        let buyer = cross_border && get("delivery_address").is_empty() && chosen.street.is_empty();
        let pick = |key: &str, placed: &str, own: &str| match get(key) {
            "" if buyer => own.to_owned(),
            "" => placed.to_owned(),
            value => value.to_owned(),
        };
        let street = pick("delivery_address", &chosen.street, &partner.address);
        let name = pick("delivery_name", &chosen.name, "");
        if date.is_none() && street.is_empty() && name.is_empty() && !cross_border {
            return Ok(None);
        }
        let (county, city) = place(
            &partner.country,
            &pick("delivery_county", &chosen.county, &partner.county),
            &pick("delivery_city", &chosen.city, &partner.city),
            &street,
        );
        Ok(Some(Delivery {
            date,
            location: if is_gln(&chosen.code) {
                chosen.code
            } else {
                cut(&name, 200)
            },
            name: cut(&name, 200),
            street: cut(&street, 150),
            city,
            county,
            postal_code: chosen.postal_code,
            country: partner.country.clone(),
        }))
    }

    fn invoice(&self, company: &Company, id: i64) -> Result<Invoice> {
        let document = self.document(id)?;
        let header = document.header.clone();
        if !document.validated {
            return Err(Error::NotValidated(header.number));
        }
        if !sendable(header.direction, &header.kind) {
            return Err(Error::Refused(
                "Se transmit facturile din Ieșiri și autofacturile (tip L) din Intrări. \
                 Bonurile, avizele și operațiunile neimpozabile nu",
            ));
        }
        let extra = self.efactura_extra(id)?;
        let get = |key: &str| extra.get(key).map_or("", String::as_str);
        let settings = self.efactura_settings_in_use()?;
        let partner = self.partner(header.direction, header.partner)?;
        let fx = self.document_fx(id)?;
        let foreign = fx.is_some();
        let currency = fx.map_or_else(|| "RON".to_owned(), |f| f.currency);

        let mut own = self.company_party(company, &settings)?;
        let mut other = partner_party(&partner);
        let identifier = match header.direction {
            Direction::Out => self.buyer_identifier(partner.id)?,
            Direction::In => String::new(),
        };
        if !identifier.is_empty() {
            other.identifier = identifier;
        }
        let person = partner.country == "RO"
            && other.vat_id.is_empty()
            && other.identifier.is_empty()
            && other.legal_id.len() == 13;
        if person && !settings.cnp {
            other.legal_id = "0000000000000".to_owned();
        }
        if header.direction == Direction::Out {
            if !settings.buyer_contact {
                other.contact.clear();
            }
            // The sales agent answers for the invoice when nobody else is named.
            if let Some(agent) = header.agent
                && settings.seller_contact.is_empty()
                && let Some(agent) = self.agents()?.into_iter().find(|a| a.id == agent)
            {
                own.contact = agent.name;
            }
        }
        // A self-invoice names the company as seller and as buyer (ANAF, ghid cod 389).
        let self_invoice = self.is_self_invoice(id)?;
        if self_invoice {
            other = own.clone();
        }
        let (mut seller, mut buyer) = match header.direction {
            Direction::Out => (own, other),
            Direction::In => (other, own),
        };
        for (party, key) in [
            (&mut seller, "seller_contact"),
            (&mut buyer, "buyer_contact"),
        ] {
            if !get(key).is_empty() {
                get(key).clone_into(&mut party.contact);
            }
        }
        // A supplier outside VAT shows its tax registration instead.
        if seller.vat_id.is_empty() && seller.tax_id.is_empty() {
            seller.tax_id = digits(&seller.legal_id);
        }
        let outside = seller.vat_id.is_empty();
        let abroad = partner.country != "RO";
        let sources = self.invoice_sources(id, foreign)?;
        let (folded, lowered) = self.line_discounts(id, &sources)?;
        let margin = matches!(header.kind.as_str(), "U" | "H");
        let credit = document.total.is_negative() && get("credit_note") == "da";
        let sign = |amount: Money| if credit { -amount } else { amount };
        let items: BTreeMap<i64, _> = self.items()?.into_iter().map(|i| (i.id, i)).collect();
        let mut serials = if settings.serials {
            self.serials(id)?
        } else {
            BTreeMap::new()
        };

        let lots = self.printed_lots(id)?;
        let mut problems = Vec::new();
        for (ok, what) in [
            (!company.name.trim().is_empty(), "denumirea"),
            (!digits(&company.tax_code).is_empty(), "codul fiscal"),
            (county(&company.county).is_some(), "județul"),
        ] {
            if !ok {
                problems.push(problem(
                    "SOCIETATE",
                    format!("Completați {what} în Configurare societăți"),
                ));
            }
        }
        // Where each line that stays went, so that its discounts can find it.
        let mut made: Vec<InvoiceLine> = Vec::new();
        let mut positions: BTreeMap<i64, usize> = BTreeMap::new();
        let mut allowances = Vec::new();
        let mut reasons: BTreeMap<(&str, Percent), (String, String)> = BTreeMap::new();
        for source in &sources {
            let line = &source.line;
            if folded.contains_key(&line.id) {
                continue;
            }
            let (category, code, reason) =
                match self.category(&document, source, outside, abroad, &extra) {
                    Ok(found) => found,
                    Err(check) => {
                        problems.push(check);
                        continue;
                    }
                };
            let rate = if category == "S" {
                line.rate
            } else {
                Percent::ZERO
            };
            if category != "S" && !margin && !source.vat.is_zero() {
                problems.push(problem(
                    "BR-CO-17",
                    format!(
                        "{}: linia are TVA, dar categoria {category} nu are",
                        line.name
                    ),
                ));
            }
            reasons.insert((category, rate), (code, reason));
            let (net, vat) = if margin {
                (source.value + source.vat, Money::ZERO)
            } else {
                (source.value, source.vat)
            };
            // The green tax is a charge of the whole invoice (BG-21).
            if line.item_type.as_deref() == Some("TV") && !net.is_negative() {
                allowances.push(Allowance {
                    charge: true,
                    amount: net,
                    vat,
                    reason: "Taxă verde",
                    category,
                    rate,
                });
                continue;
            }
            if net.is_negative() && !document.total.is_negative() && is_discount_line(line) {
                allowances.push(Allowance {
                    charge: false,
                    amount: -net,
                    vat,
                    reason: discount_reason(line.account.as_str()),
                    category,
                    rate,
                });
                continue;
            }
            // The price is never negative (BR-27): the sign goes to the quantity.
            let mut quantity = Quantity::from_units(line.quantity.units().abs());
            let backwards = if net.is_zero() {
                line.quantity.is_negative() != source.price.is_negative()
            } else {
                net.is_negative()
            };
            if backwards != credit {
                quantity = Quantity::from_units(-quantity.units());
            }
            let typed_unit = get("unit_code");
            let unit = unit_code(if typed_unit.is_empty() {
                &line.unit
            } else {
                typed_unit
            });
            let Some(unit) = unit else {
                problems.push(problem(
                    "BR-CL-23",
                    format!(
                        "{}: unitatea de măsură „{}” nu are un cod UN/ECE cunoscut",
                        line.name, line.unit
                    ),
                ));
                continue;
            };
            let item = line.item.and_then(|id| items.get(&id));
            // The name is at most 60 characters; a longer one goes on in the description.
            let name = cut(&line.name, 60);
            let mut description = if settings.line_info {
                line.notes.trim().to_owned()
            } else {
                String::new()
            };
            if name != line.name.trim() {
                description = format!("{} {description}", line.name.trim());
            }
            let buyer_code: Option<String> = match line.item {
                Some(item) if settings.item_code && header.direction == Direction::Out => self
                    .conn
                    .query_row(
                        "SELECT code FROM item_code WHERE item = ?1 AND partner = ?2",
                        [item, header.partner],
                        |r| r.get(0),
                    )
                    .optional()?,
                _ => None,
            };
            let price = unit_price(net, line.quantity, source.price);
            let gross_price = lowered
                .get(&line.id)
                .map(|amount| unit_price(net + *amount, line.quantity, Price::ZERO));
            positions.insert(line.id, made.len());
            made.push(InvoiceLine {
                name,
                description: cut(&description, 200),
                note: item
                    .filter(|_| settings.item_info)
                    .map_or_else(String::new, |i| cut(&i.notes, 300)),
                unit: unit.to_owned(),
                quantity,
                price,
                gross_price: gross_price.filter(|gross| *gross > price),
                net: sign(net),
                vat: sign(vat),
                category,
                rate,
                code: if settings.item_code {
                    line.code.clone()
                } else {
                    String::new()
                },
                buyer_code: buyer_code.unwrap_or_default(),
                barcode: item.map(|i| digits(&i.barcode)).unwrap_or_default(),
                nc: item.map(|i| digits(&i.nc_code)).unwrap_or_default(),
                cpv: item
                    .map(|i| i.cpv_code.trim().to_owned())
                    .unwrap_or_default(),
                serials: serials
                    .remove(&line.id)
                    .into_iter()
                    .flatten()
                    .map(|s| s.serial)
                    .collect(),
                lots: lots
                    .get(&line.id)
                    .into_iter()
                    .flatten()
                    .map(|l| match l.expiry {
                        Some(day) => format!("{} / {day}", l.code),
                        None => l.code.clone(),
                    })
                    .collect(),
                allowances: Vec::new(),
            });
        }
        // The separate discount line of one article becomes a deduction of its line.
        for source in &sources {
            let Some(target) = folded.get(&source.line.id) else {
                continue;
            };
            let base = sources.iter().find(|s| s.line.id == *target);
            let (Some(&at), Some(base)) = (positions.get(target), base) else {
                continue;
            };
            let line = &mut made[at];
            line.net += sign(source.value);
            line.vat += sign(source.vat);
            line.allowances.push(LineAllowance {
                amount: sign(-source.value),
                base: sign(base.value),
                reason: discount_reason(source.line.account.as_str()),
            });
        }

        let mut sums: BTreeMap<(&str, Percent), (Money, Money)> = BTreeMap::new();
        for line in &made {
            let sum = sums.entry((line.category, line.rate)).or_default();
            sum.0 += line.net;
            sum.1 += line.vat;
        }
        for allowance in &allowances {
            let sum = sums
                .entry((allowance.category, allowance.rate))
                .or_default();
            if allowance.charge {
                sum.0 += sign(allowance.amount);
            } else {
                sum.0 -= sign(allowance.amount);
            }
            sum.1 += sign(allowance.vat);
        }
        let subtotals: Vec<Subtotal> = sums
            .into_iter()
            .map(|(key, (taxable, vat))| {
                let (code, reason) = reasons.get(&key).cloned().unwrap_or_default();
                Subtotal {
                    category: key.0,
                    rate: key.1,
                    taxable,
                    vat,
                    code,
                    reason,
                }
            })
            .collect();
        // Outside the scope of VAT no side shows a VAT code (BR-O-02).
        if subtotals.iter().any(|s| s.category == "O") {
            if !seller.vat_id.is_empty() {
                seller.tax_id = digits(&seller.vat_id);
                seller.vat_id.clear();
            }
            buyer.vat_id.clear();
        }
        let line_total: Money = made.iter().map(|l| l.net).sum();
        let total_of = |charge: bool| -> Money {
            let chosen = allowances.iter().filter(|a| a.charge == charge);
            sign(chosen.map(|a| a.amount).sum())
        };
        let (allowance_total, charge_total) = (total_of(false), total_of(true));
        let exclusive = line_total - allowance_total + charge_total;
        let vat: Money = subtotals.iter().map(|s| s.vat).sum();
        let inclusive = exclusive + vat;
        let vat_lei = foreign.then(|| {
            let lines = sources.iter().filter(|_| !margin);
            sign(lines.map(|s| s.line.vat).sum())
        });
        // What was settled up to the date of the invoice.
        let paid: Money = if foreign {
            self.conn.query_row(
                "SELECT coalesce(sum(f.amount), 0) FROM payment_fx f
                 JOIN payment p ON p.id = f.payment WHERE p.document = ?1 AND p.date <= ?2",
                params![id, header.date],
                |r| r.get(0),
            )?
        } else {
            self.payments(id)?
                .iter()
                .filter(|p| p.date <= header.date)
                .map(|p| p.amount)
                .sum()
        };
        let prepaid = sign(paid);

        let mut preceding = Vec::new();
        if document.total.is_negative() {
            if !get("original_number").is_empty() {
                preceding.push((
                    get("original_number").to_owned(),
                    get("original_date").parse().ok(),
                ));
            } else {
                let mut statement = self.conn.prepare(
                    "SELECT DISTINCT d.number, d.date FROM payment p
                     JOIN document d ON d.id = p.other WHERE p.document = ?1 ORDER BY d.date",
                )?;
                let rows = statement.query_map([id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<NaiveDate>>(1)?))
                })?;
                preceding = rows.collect::<rusqlite::Result<_>>()?;
            }
        }

        let (contract, order, despatch, ordered) = self.sources(id)?;
        let cross_border = subtotals.iter().any(|s| s.category == "K");
        let delivery = self.delivery(&partner, &extra, cross_border, ordered)?;

        let mut accounts: Vec<(String, String)> = match header.direction {
            Direction::Out => vec![
                (company.iban_1.clone(), company.bank_1.clone()),
                (company.iban_2.clone(), company.bank_2.clone()),
                (settings.iban_3.clone(), settings.bank_3.clone()),
                (settings.iban_4.clone(), settings.bank_4.clone()),
            ],
            Direction::In => vec![(partner.iban.clone(), partner.bank.clone())],
        };
        for (iban, bank) in &mut accounts {
            *iban = iban.replace(' ', "").to_uppercase();
            if bank.trim().is_empty() {
                bank_of(iban).clone_into(bank);
            }
        }
        let mut seen = BTreeSet::new();
        accounts.retain(|(iban, _)| !iban.is_empty() && seen.insert(iban.clone()));

        let mut excise = Money::ZERO;
        if foreign {
            for source in &sources {
                excise += self.line_fx(source.line.id)?.unwrap_or_default().excise;
            }
        }
        let notes = self.invoice_notes(&document, &partner, &settings, get("note"), excise)?;
        // A typed value stands over what the program knows.
        let typed = |key: &str, found: String, label: &str| match get(key) {
            "" if found.is_empty() => labelled(&header.notes, label),
            "" => found,
            typed => typed.to_owned(),
        };
        let kind = header.kind.as_str();
        // A fiscal receipt printed by the program makes the invoice an informative one.
        let receipt: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sale_extra WHERE document = ?1 AND receipt_made)",
            [id],
            |r| r.get(0),
        )?;
        let no_due = get("no_due") == "da" || document.header.due.is_none();
        let payment_terms = match get("payment_terms") {
            "" if no_due => "Fără scadență la plată".to_owned(),
            typed => cut(typed, 300),
        };
        Ok(Invoice {
            number: header.number.clone(),
            date: header.date,
            due: document.header.due.filter(|_| !no_due),
            type_code: match () {
                _ if credit => "381",
                _ if kind == "L" || self_invoice => "389",
                _ if kind == "f" || (receipt && kind.is_empty()) => "751",
                _ => "380",
            },
            credit,
            currency,
            notes,
            order: typed("order", order, "Comanda:"),
            contract: typed("contract", contract, "Contract:"),
            despatch: typed("despatch_advice", despatch, "Aviz:"),
            preceding,
            seller,
            buyer,
            delivery,
            accounts,
            lines: made,
            allowances: allowances
                .into_iter()
                .map(|a| Allowance {
                    amount: sign(a.amount),
                    vat: sign(a.vat),
                    ..a
                })
                .collect(),
            subtotals,
            line_total,
            allowance_total,
            charge_total,
            exclusive,
            vat,
            vat_lei,
            inclusive,
            prepaid,
            payable: inclusive - prepaid,
            payment_terms,
            attachments: self.attachment_contents(id)?,
            serial_label: settings.serial_label,
            problems,
            extra,
        })
    }

    /// The rules checked for the file of a document, the broken ones first.
    pub fn efactura_checks(&self, company: &Company, document: i64) -> Result<Vec<Check>> {
        Ok(check(&self.invoice(company, document)?))
    }

    /// Writes the file of a document and keeps it. Refused while a rule is broken.
    pub fn efactura_generate(
        &mut self,
        actor: &Actor,
        company: &Company,
        document: i64,
    ) -> Result<SentFile> {
        let tx = self.write()?;
        let invoice = self.invoice(company, document)?;
        let broken: Vec<String> = check(&invoice)
            .into_iter()
            .filter(|c| !c.ok)
            .map(|c| format!("[{}] {}", c.rule, c.message))
            .collect();
        if !broken.is_empty() {
            return Err(Error::Checks(broken));
        }
        let header = self.document(document)?.header;
        if header.direction == Direction::Out && header.kind == "L" {
            actor.confirm(format!(
                "Factura {} este emisă de client (tip L): de regulă o transmite clientul. \
                 Generați fișierul?",
                invoice.number
            ))?;
        }
        let old: Option<(String, String)> = tx
            .query_row(
                "SELECT state, message FROM efactura_file WHERE document = ?1",
                [document],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (state, message) = old.unwrap_or_default();
        // Making the file again does not close an upload without an answer.
        let message = Some(message)
            .filter(|m| m.starts_with(UNSURE))
            .unwrap_or_default();
        if state == "sent" || state == "accepted" {
            actor.confirm(format!(
                "Factura {} a fost deja transmisă. Generați fișierul din nou, pentru o nouă \
                 transmitere?",
                invoice.number
            ))?;
        }
        if let Some(why) = self.sent_otherwise(document)? {
            actor.confirm(format!("{why}. O transmiteți încă o dată?"))?;
        }
        let safe: String = invoice
            .number
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .take(40)
            .collect();
        let name = format!(
            "F_{}_{safe}_{}.xml",
            digits(&company.tax_code),
            invoice.date.format("%Y-%m-%d")
        );
        tx.execute(
            "INSERT INTO efactura_file (document, name, xml, state, upload_id, message)
             VALUES (?1, ?2, ?3, 'generated', '', ?4)
             ON CONFLICT (document) DO UPDATE SET (name, xml, state, upload_id, message, created)
             = (?2, ?3, 'generated', '', ?4, excluded.created)",
            params![document, name, write(&invoice), message],
        )?;
        record_event(&tx, document, "Fișier generat")?;
        log(&tx, actor, "generare e-Factura", &invoice.number)?;
        tx.commit()?;
        self.efactura_files()?
            .into_iter()
            .find(|f| f.document == document)
            .ok_or(Error::UnknownRecord("Fișierul"))
    }

    /// What sending these documents would ask. All of it is asked before anything is
    /// sent: an answer given in the middle would repeat the uploads before it.
    pub fn efactura_questions(&self, documents: &[i64]) -> Result<Vec<String>> {
        let files = self.efactura_files()?;
        let mut questions = Vec::new();
        for &id in documents {
            let header = self.document(id)?.header;
            let number = header.number;
            if header.direction == Direction::Out && header.kind == "L" {
                questions.push(format!("Factura {number} este emisă de client (tip L)"));
            }
            questions.extend(self.sent_otherwise(id)?);
            let Some(file) = files.iter().find(|f| f.document == id) else {
                continue;
            };
            if file.state == "sent" || file.state == "accepted" {
                questions.push(format!("Factura {number} a fost deja transmisă"));
            }
            if file.message.starts_with(UNSURE) {
                questions.push(format!(
                    "La transmiterea facturii {number} nu a venit un răspuns clar de la ANAF: \
                     verificați în răspunsurile SPV că nu a ajuns"
                ));
            }
        }
        Ok(questions)
    }

    /// Why ANAF may have an invoice already although no file of its own says so: a sale has the
    /// index of SPV from another program, or another sale went there under its number, or SPV
    /// lists one. A number is used once a year.
    fn sent_otherwise(&self, document: i64) -> Result<Option<String>> {
        let at_anaf = at_anaf_sql();
        let found = self.conn.query_row(
            &format!(
                "SELECT s.number,
                     s.spv_id <> '' AND s.id NOT IN (SELECT document FROM efactura_file)
                     OR EXISTS (SELECT 1 FROM document d
                         LEFT JOIN efactura_file f ON f.document = d.id
                         WHERE d.id <> s.id AND d.direction = 'out' AND d.number = s.number
                             AND d.date BETWEEN substr(s.date, 1, 4) || '-01-01'
                                 AND substr(s.date, 1, 4) || '-12-31' AND ({at_anaf}))
                     OR EXISTS (SELECT 1 FROM efactura_received r WHERE r.direction = 'out'
                         AND r.number = s.number AND substr(r.date, 1, 4) = substr(s.date, 1, 4))
                 FROM document s WHERE s.id = ?1 AND s.direction = 'out'"
            ),
            [document],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)),
        );
        Ok(found.optional()?.filter(|f| f.1).map(|(number, _)| {
            format!(
                "O factură cu numărul {number} a ajuns deja la ANAF, din altă înregistrare sau din \
                 alt program"
            )
        }))
    }

    /// Whether ANAF has the invoice of a document, or may have it. `kept`: only by its file.
    fn at_anaf(&self, document: i64, kept: bool) -> Result<bool> {
        let sql = format!(
            "SELECT 1 FROM document d LEFT JOIN efactura_file f ON f.document = d.id
             WHERE d.id = ?1 AND ({}) AND (f.id IS NOT NULL OR NOT ?2)",
            at_anaf_sql()
        );
        Ok(self.conn.prepare(&sql)?.exists(params![document, kept])?)
    }

    /// What ANAF tells an invoice apart by stays as it was sent. Under another number it would
    /// be as good as deleted, and its number would go a second time.
    pub(crate) fn require_same_at_anaf(
        &self,
        document: i64,
        old: &DocumentHeader,
        new: &DocumentHeader,
    ) -> Result<()> {
        let same = old.number == new.number.trim()
            && (old.date, &old.kind, old.partner) == (new.date, &new.kind, new.partner);
        if same || !self.at_anaf(document, true)? {
            return Ok(());
        }
        Err(Error::Invalid(format!(
            "Factura {} a fost transmisă la ANAF sau poate să fi ajuns acolo: numărul, data, tipul \
             și partenerul ei rămân. Corectați-o cu o factură storno",
            old.number
        )))
    }

    /// The devalidation takes nothing back from ANAF. One question for all the documents.
    pub(crate) fn confirm_kept_by_anaf(&self, actor: &Actor, documents: &[i64]) -> Result<()> {
        let mut numbers = Vec::new();
        for &id in documents {
            let document = self.document(id)?;
            if document.validated && self.at_anaf(id, false)? {
                numbers.push(document.header.number);
            }
        }
        if numbers.is_empty() {
            return Ok(());
        }
        let more = numbers.len().saturating_sub(10);
        numbers.truncate(10);
        let more = if more > 0 {
            format!(" și încă {more}")
        } else {
            String::new()
        };
        actor.confirm(format!(
            "ANAF are sau poate să aibă deja: {}{more}. Devalidarea nu retrage factura de acolo, iar \
             ce ați schimba aici nu ajunge la client: legea cere o factură storno. Continuați?",
            numbers.join(", ")
        ))
    }

    /// The same for the deletion of a sale that only has the index of SPV. A person who types it
    /// again would send it a second time.
    pub(crate) fn confirm_index_lost(&self, actor: &Actor, document: i64) -> Result<()> {
        let found = self.document(document)?;
        if found.validated || self.at_anaf(document, true)? || !self.at_anaf(document, false)? {
            return Ok(());
        }
        actor.confirm(format!(
            "Factura {} are un index de încărcare SPV, deci a ajuns la ANAF. Introdusă din nou, ar \
             putea fi transmisă a doua oară. O ștergeți?",
            found.header.number
        ))
    }

    /// An invoice that ANAF has, or may have, is not deleted: without the record of its
    /// sending, the same invoice typed again would go a second time. One with a file that may
    /// have been uploaded by hand is asked about.
    pub(crate) fn require_not_at_anaf(
        &self,
        actor: &Actor,
        document: i64,
        number: &str,
    ) -> Result<()> {
        if self.at_anaf(document, true)? {
            return Err(Error::Invalid(format!(
                "Factura {number} a fost transmisă la ANAF sau poate să fi ajuns acolo și nu se \
                 șterge. Corectați-o cu o factură storno"
            )));
        }
        let made: bool = self
            .conn
            .prepare(
                "SELECT 1 FROM efactura_file
                 WHERE document = ?1 AND state = 'generated' AND message NOT LIKE ?2 || '%'",
            )?
            .exists(params![document, RETRY])?;
        if made {
            actor.confirm(format!(
                "Pentru factura {number} s-a făcut un fișier e-Factura. Dacă l-ați încărcat în \
                 SPV, nu o ștergeți: faceți o factură storno. O ștergeți?"
            ))?;
        }
        Ok(())
    }

    pub fn efactura_files(&self) -> Result<Vec<SentFile>> {
        let mut statement = self.conn.prepare(
            "SELECT f.id, f.document, d.number, d.date, p.name, f.name, f.state, f.upload_id,
                 f.message, f.created
             FROM efactura_file f JOIN document d ON d.id = f.document
             JOIN partner p ON p.id = d.partner ORDER BY d.date, d.id",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(SentFile {
                id: r.get(0)?,
                document: r.get(1)?,
                number: r.get(2)?,
                date: r.get(3)?,
                partner: r.get(4)?,
                name: r.get(5)?,
                state: r.get(6)?,
                upload_id: r.get(7)?,
                message: r.get(8)?,
                created: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The files kept for a document: the XML that was made for it, the invoice that came
    /// from SPV and what is attached. The names are safe for a folder.
    pub fn efactura_folder_files(&self, document: i64) -> Result<Vec<(String, Vec<u8>)>> {
        self.named_files(
            "SELECT name, CAST(xml AS BLOB) FROM efactura_file WHERE document = ?1
             UNION ALL SELECT file_name, original FROM efactura_received WHERE document = ?1
             UNION ALL SELECT name, content FROM efactura_attachment WHERE document = ?1",
            document,
        )
    }

    /// The invoice of SPV as it came.
    pub fn received_folder_files(&self, received: i64) -> Result<Vec<(String, Vec<u8>)>> {
        self.named_files(
            "SELECT file_name, original FROM efactura_received WHERE id = ?1",
            received,
        )
    }

    fn named_files(&self, sql: &str, id: i64) -> Result<Vec<(String, Vec<u8>)>> {
        let mut statement = self.conn.prepare(sql)?;
        let rows = statement.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        for row in rows {
            let (name, content): (String, Vec<u8>) = row?;
            let plain: String = name
                .chars()
                .map(|c| match c {
                    c if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') => c,
                    _ => '_',
                })
                .collect();
            files.push((format!("{id}-{}", plain.trim_matches('.')), content));
        }
        Ok(files)
    }

    /// The name and the text of a kept file.
    pub fn efactura_file(&self, id: i64) -> Result<(String, String)> {
        self.conn
            .query_row(
                "SELECT name, xml FROM efactura_file WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Fișierul"))
    }

    /// "Istoric transmiteri": what happened to the e-invoice of a document.
    pub fn efactura_history(&self, document: i64) -> Result<Vec<Event>> {
        let mut statement = self
            .conn
            .prepare("SELECT at, text FROM efactura_event WHERE document = ?1 ORDER BY id")?;
        let rows = statement.query_map([document], |r| {
            Ok(Event {
                at: r.get(0)?,
                text: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Records what happened to a file that was uploaded by hand or by a client.
    pub fn efactura_state(
        &mut self,
        actor: &Actor,
        id: i64,
        state: &str,
        upload_id: &str,
        message: &str,
    ) -> Result<()> {
        if !["generated", "sent", "accepted", "rejected"].contains(&state) {
            return Err(Error::OutOfRange("Stare"));
        }
        let upload_id = upload_id.trim();
        if state != "generated" && !upload_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Refused("ID-ul de încărcare are doar cifre"));
        }
        let tx = self.write()?;
        let (name, _) = self.efactura_file(id)?;
        let message = cut(message, 2000);
        tx.execute(
            "UPDATE efactura_file SET state = ?2, upload_id = ?3, message = ?4 WHERE id = ?1",
            params![id, state, upload_id, message],
        )?;
        tx.execute(
            "UPDATE document SET spv_id = ?2
             WHERE id = (SELECT document FROM efactura_file WHERE id = ?1)",
            params![id, upload_id],
        )?;
        let document: i64 = tx.query_row(
            "SELECT document FROM efactura_file WHERE id = ?1",
            [id],
            |r| r.get(0),
        )?;
        let said = match state {
            "sent" => "Transmisă",
            "accepted" => "Acceptată",
            "rejected" => "Respinsă",
            _ => "Fișier generat",
        };
        record_event(
            &tx,
            document,
            format!("{said} {upload_id} {message}").trim(),
        )?;
        log(&tx, actor, "stare e-Factura", &format!("{name} {state}"))?;
        tx.commit()?;
        Ok(())
    }
}

pub(crate) fn record_event(tx: &Transaction<'_>, document: i64, text: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO efactura_event (document, text) VALUES (?1, ?2)",
        params![document, cut(text, 2000)],
    )?;
    Ok(())
}

/// The local rules of EN 16931 and CIUS-RO that this program's data can break.
fn check(invoice: &Invoice) -> Vec<Check> {
    let mut checks = invoice.problems.clone();
    let mut rule = |id: &'static str, ok: bool, message: &str| {
        checks.push(Check {
            rule: id,
            ok,
            message: message.to_owned(),
        });
    };
    let (seller, buyer) = (&invoice.seller, &invoice.buyer);
    let number = &invoice.number;
    rule(
        "BR-RO-010",
        number.chars().any(|c| c.is_ascii_digit()) && number.chars().count() <= 200,
        "Numărul facturii are cel puțin o cifră și cel mult 200 de caractere",
    );
    rule(
        "BR-16",
        !invoice.lines.is_empty(),
        "Factura are cel puțin o linie",
    );
    rule(
        "BR-25",
        invoice.lines.iter().all(|l| !l.name.is_empty()),
        "Fiecare linie are denumirea articolului",
    );
    rule("BR-06", !seller.name.is_empty(), "Vânzătorul are denumire");
    rule("BR-07", !buyer.name.is_empty(), "Cumpărătorul are denumire");
    let long = |party: &Party| {
        party.name.chars().count() > 200
            || party.street.chars().count() > 150
            || party.city.chars().count() > 50
    };
    rule(
        "BR-RO-L200",
        !long(seller) && !long(buyer),
        "Denumirea (200), adresa (150) și localitatea (50) au lungimea permisă",
    );
    for (who, party, county_rule, city_rule, sector_rule) in [
        (
            "vânzătorului",
            seller,
            "BR-RO-110",
            "BR-RO-090",
            "BR-RO-100",
        ),
        (
            "cumpărătorului",
            buyer,
            "BR-RO-111",
            "BR-RO-092",
            "BR-RO-101",
        ),
    ] {
        rule(
            city_rule,
            !party.city.is_empty(),
            &format!("Localitatea {who} este completată"),
        );
        if party.country == "RO" {
            rule(
                county_rule,
                !party.county.is_empty(),
                &format!("Județul {who} este cunoscut (de exemplu CJ sau Cluj)"),
            );
            if party.county == "RO-B" {
                rule(
                    sector_rule,
                    party.city.starts_with("SECTOR"),
                    &format!("Adresa {who} din București are sectorul"),
                );
            }
        }
    }
    let categories: Vec<&str> = invoice.subtotals.iter().map(|s| s.category).collect();
    let has = |wanted: &[&str]| categories.iter().any(|c| wanted.contains(c));
    let outside = has(&["O"]);
    rule(
        "BR-O-11",
        !outside || categories.len() == 1,
        "O factură în afara sferei TVA nu are alte categorii",
    );
    rule(
        "BR-RO-065",
        !seller.vat_id.is_empty() || !seller.tax_id.is_empty(),
        "Vânzătorul are cod de TVA sau cod de înregistrare fiscală",
    );
    if has(&["S", "Z", "G", "K"]) {
        rule(
            "BR-S-02",
            !seller.vat_id.is_empty(),
            "Vânzătorul are cod de TVA",
        );
    }
    rule(
        "BR-RO-120",
        !buyer.legal_id.is_empty() || !buyer.vat_id.is_empty(),
        "Cumpărătorul are cod fiscal sau număr de înregistrare",
    );
    if has(&["AE", "K"]) {
        rule(
            "BR-AE-02",
            !buyer.vat_id.is_empty() || !buyer.legal_id.is_empty(),
            "La taxare inversă cumpărătorul are cod de TVA sau de înregistrare",
        );
    }
    if has(&["K"]) {
        rule(
            "BR-IC-02",
            !buyer.vat_id.is_empty(),
            "La livrarea intracomunitară cumpărătorul are cod de TVA",
        );
        rule(
            "BR-IC-11",
            invoice.delivery.as_ref().is_some_and(|d| d.date.is_some()),
            "La livrarea intracomunitară completați data livrării",
        );
    }
    for (prefix, party) in [("vânzătorului", seller), ("cumpărătorului", buyer)] {
        let vat = &party.vat_id;
        rule(
            "BR-CO-09",
            vat.is_empty() || vat.chars().take(2).all(|c| c.is_ascii_uppercase()),
            &format!("Codul de TVA al {prefix} începe cu codul țării"),
        );
        // ANAF refuses a Romanian code with a wrong control digit. A typed identifier
        // may be of another kind.
        let code = if party.vat_id.starts_with("RO") {
            &party.vat_id
        } else if party.tax_id.is_empty() {
            &party.identifier
        } else {
            &party.tax_id
        };
        let fiscal = code.len() <= 10 || code.len() == 13 && !is_gln(code);
        if party.country == "RO" && !code.is_empty() && fiscal {
            rule(
                "ANAF",
                has_valid_control_digit(code),
                &format!("Codul fiscal al {prefix} are cifra de control corectă"),
            );
        }
    }
    if let Some(delivery) = &invoice.delivery
        && (!delivery.street.is_empty() || has(&["K"]))
    {
        rule(
            "BR-RO-200",
            !delivery.street.is_empty() && !delivery.city.is_empty() && !delivery.county.is_empty(),
            "Adresa de livrare are strada, localitatea și județul sau regiunea",
        );
    }
    for subtotal in &invoice.subtotals {
        if matches!(subtotal.category, "E" | "AE" | "K" | "G" | "O") {
            rule(
                "BR-E-10",
                !subtotal.code.is_empty() || !subtotal.reason.is_empty(),
                "Scutirea de TVA are motiv",
            );
        }
        // EN 16931 allows one unit between the VAT and the rate applied to the base.
        let computed = subtotal.taxable.scaled(subtotal.rate.units(), 10_000);
        rule(
            "BR-CO-17",
            computed.is_ok_and(|c| (c - subtotal.vat).abs() < Money::from_bani(100)),
            &format!(
                "TVA categoria {} {}: {} față de baza {}",
                subtotal.category, subtotal.rate, subtotal.vat, subtotal.taxable
            ),
        );
    }
    if invoice.exclusive.is_negative() {
        rule(
            "BR-55",
            !invoice.preceding.is_empty(),
            "Factura de stornare are referința la factura inițială. Reglați stornarea sau \
             completați numărul facturii inițiale",
        );
    }
    rule(
        "BR-RO-A020",
        invoice.notes.len() <= 20,
        "Factura are cel mult 20 de note",
    );
    checks.sort_by_key(|c| c.ok);
    checks
}

fn tax_category(w: &mut Writer, name: &str, category: &str, rate: Percent, why: (&str, &str)) {
    w.start(name);
    w.leaf("cbc:ID", category);
    if category != "O" {
        w.leaf("cbc:Percent", &percent(rate));
    }
    w.optional("cbc:TaxExemptionReasonCode", why.0);
    w.optional("cbc:TaxExemptionReason", why.1);
    w.start("cac:TaxScheme");
    w.leaf("cbc:ID", "VAT");
    w.close();
    w.close();
}

fn address(w: &mut Writer, street: &str, city: &str, postal: &str, county: &str, country: &str) {
    w.optional("cbc:StreetName", street);
    w.optional("cbc:CityName", city);
    w.optional("cbc:PostalZone", postal);
    w.optional("cbc:CountrySubentity", county);
    w.start("cac:Country");
    w.leaf("cbc:IdentificationCode", country);
    w.close();
}

/// An identifier, with the scheme of a global location number when it is one.
fn identifier(w: &mut Writer, id: &str) {
    if is_gln(id) {
        w.leaf_with("cbc:ID", &[("schemeID", "0088")], id);
    } else {
        w.leaf("cbc:ID", id);
    }
}

fn party(w: &mut Writer, name: &str, party: &Party) {
    w.start(name);
    w.start("cac:Party");
    if !party.identifier.is_empty() {
        w.start("cac:PartyIdentification");
        identifier(w, &party.identifier);
        w.close();
    }
    w.start("cac:PostalAddress");
    address(
        w,
        &party.street,
        &party.city,
        "",
        &party.county,
        &party.country,
    );
    w.close();
    let vat = (&party.vat_id, "VAT");
    let tax = (&party.tax_id, "FC");
    for (code, scheme) in [vat, tax] {
        if code.is_empty() {
            continue;
        }
        w.start("cac:PartyTaxScheme");
        w.leaf("cbc:CompanyID", code);
        w.start("cac:TaxScheme");
        w.leaf("cbc:ID", scheme);
        w.close();
        w.close();
    }
    w.start("cac:PartyLegalEntity");
    w.leaf("cbc:RegistrationName", &party.name);
    w.optional("cbc:CompanyID", &party.legal_id);
    w.close();
    let contact = [&party.contact, &party.phone, &party.email];
    if contact.iter().any(|c| !c.trim().is_empty()) {
        w.start("cac:Contact");
        w.optional("cbc:Name", &cut(&party.contact, 100));
        w.optional("cbc:Telephone", &cut(&party.phone, 100));
        w.optional("cbc:ElectronicMail", &cut(&party.email, 100));
        w.close();
    }
    w.close();
    w.close();
}

fn reference(w: &mut Writer, name: &str, id: &str) {
    if !id.is_empty() {
        w.start(name);
        w.leaf("cbc:ID", &cut(id, 200));
        w.close();
    }
}

/// The UBL document, with its elements in the order of the schema.
fn write(invoice: &Invoice) -> String {
    let get = |key: &str| invoice.extra.get(key).map_or("", String::as_str);
    let currency = invoice.currency.as_str();
    let amount = |w: &mut Writer, name: &str, value: Money| {
        w.leaf_with(name, &[("currencyID", currency)], &two(value));
    };
    let price = |w: &mut Writer, name: &str, value: u128| {
        w.leaf_with(name, &[("currencyID", currency)], &price_text(value));
    };
    let credit = invoice.credit;
    let root = if credit { "CreditNote" } else { "Invoice" };
    let namespace = format!("urn:oasis:names:specification:ubl:schema:xsd:{root}-2");
    let mut w = Writer::new();
    w.open(
        root,
        &[
            ("xmlns", namespace.as_str()),
            (
                "xmlns:cac",
                "urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2",
            ),
            (
                "xmlns:cbc",
                "urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2",
            ),
        ],
    );
    w.leaf("cbc:CustomizationID", CUSTOMIZATION);
    w.leaf("cbc:ID", &invoice.number);
    w.leaf("cbc:IssueDate", &invoice.date.to_string());
    if let Some(due) = invoice.due.filter(|_| !credit) {
        w.leaf("cbc:DueDate", &due.to_string());
    }
    let type_element = if credit {
        "cbc:CreditNoteTypeCode"
    } else {
        "cbc:InvoiceTypeCode"
    };
    w.leaf(type_element, invoice.type_code);
    for note in &invoice.notes {
        w.leaf("cbc:Note", note);
    }
    w.leaf("cbc:DocumentCurrencyCode", currency);
    // The VAT is accounted in lei also on an invoice in another currency (BR-RO-030).
    if invoice.vat_lei.is_some() && currency != "RON" {
        w.leaf("cbc:TaxCurrencyCode", "RON");
    }
    w.optional("cbc:AccountingCost", &cut(get("accounting_reference"), 100));
    w.optional("cbc:BuyerReference", &cut(get("buyer_reference"), 200));
    reference(&mut w, "cac:OrderReference", &invoice.order);
    for (number, date) in &invoice.preceding {
        w.start("cac:BillingReference");
        w.start("cac:InvoiceDocumentReference");
        w.leaf("cbc:ID", &cut(number, 200));
        if let Some(date) = date {
            w.leaf("cbc:IssueDate", &date.to_string());
        }
        w.close();
        w.close();
    }
    reference(&mut w, "cac:DespatchDocumentReference", &invoice.despatch);
    reference(
        &mut w,
        "cac:ReceiptDocumentReference",
        get("receipt_advice"),
    );
    reference(&mut w, "cac:ContractDocumentReference", &invoice.contract);
    for (at, (name, mime, content)) in invoice.attachments.iter().enumerate() {
        w.start("cac:AdditionalDocumentReference");
        w.leaf("cbc:ID", &format!("ATT{}", at + 1));
        w.leaf("cbc:DocumentDescription", &cut(name, 100));
        w.start("cac:Attachment");
        w.leaf_with(
            "cbc:EmbeddedDocumentBinaryObject",
            &[("mimeCode", mime.as_str()), ("filename", name.as_str())],
            &base64::encode(content),
        );
        w.close();
        w.close();
    }
    if !credit {
        reference(&mut w, "cac:ProjectReference", get("project"));
    } else if !get("project").is_empty() {
        // A credit note carries the project as a document of type 50.
        w.start("cac:AdditionalDocumentReference");
        w.leaf("cbc:ID", &cut(get("project"), 200));
        w.leaf("cbc:DocumentTypeCode", "50");
        w.close();
    }
    party(&mut w, "cac:AccountingSupplierParty", &invoice.seller);
    party(&mut w, "cac:AccountingCustomerParty", &invoice.buyer);
    if !get("payee_name").is_empty() {
        w.start("cac:PayeeParty");
        if !get("payee_id").is_empty() {
            w.start("cac:PartyIdentification");
            identifier(&mut w, get("payee_id"));
            w.close();
        }
        w.start("cac:PartyName");
        w.leaf("cbc:Name", &cut(get("payee_name"), 200));
        w.close();
        if !get("payee_legal_id").is_empty() {
            w.start("cac:PartyLegalEntity");
            w.leaf("cbc:CompanyID", get("payee_legal_id"));
            w.close();
        }
        w.close();
    }
    if let Some(delivery) = &invoice.delivery {
        w.start("cac:Delivery");
        if let Some(date) = delivery.date {
            w.leaf("cbc:ActualDeliveryDate", &date.to_string());
        }
        if !delivery.street.is_empty() || !delivery.location.is_empty() {
            w.start("cac:DeliveryLocation");
            if !delivery.location.is_empty() {
                identifier(&mut w, &delivery.location);
            }
            if !delivery.street.is_empty() {
                w.start("cac:Address");
                address(
                    &mut w,
                    &delivery.street,
                    &delivery.city,
                    &delivery.postal_code,
                    &delivery.county,
                    &delivery.country,
                );
                w.close();
            }
            w.close();
        }
        if !delivery.name.is_empty() {
            w.start("cac:DeliveryParty");
            w.start("cac:PartyName");
            w.leaf("cbc:Name", &delivery.name);
            w.close();
            w.close();
        }
        w.close();
    }
    for (index, (iban, bank)) in invoice.accounts.iter().enumerate() {
        w.start("cac:PaymentMeans");
        w.leaf("cbc:PaymentMeansCode", "42");
        if let Some(due) = invoice.due.filter(|_| credit && index == 0) {
            w.leaf("cbc:PaymentDueDate", &due.to_string());
        }
        w.start("cac:PayeeFinancialAccount");
        w.leaf("cbc:ID", iban);
        w.optional("cbc:Name", &cut(bank, 200));
        w.close();
        w.close();
    }
    // A credit note has no due date of its own: without an account the term is a text.
    let terms = match invoice.due {
        Some(due) if credit && invoice.accounts.is_empty() && invoice.payment_terms.is_empty() => {
            format!("Scadență {}", due.format("%d.%m.%Y"))
        }
        _ => invoice.payment_terms.clone(),
    };
    if !terms.is_empty() {
        w.start("cac:PaymentTerms");
        w.leaf("cbc:Note", &terms);
        w.close();
    }
    for allowance in &invoice.allowances {
        w.start("cac:AllowanceCharge");
        w.leaf("cbc:ChargeIndicator", &allowance.charge.to_string());
        if !allowance.charge {
            w.leaf("cbc:AllowanceChargeReasonCode", "95");
        }
        w.leaf("cbc:AllowanceChargeReason", allowance.reason);
        amount(&mut w, "cbc:Amount", allowance.amount);
        tax_category(
            &mut w,
            "cac:TaxCategory",
            allowance.category,
            allowance.rate,
            ("", ""),
        );
        w.close();
    }
    w.start("cac:TaxTotal");
    amount(&mut w, "cbc:TaxAmount", invoice.vat);
    for subtotal in &invoice.subtotals {
        w.start("cac:TaxSubtotal");
        amount(&mut w, "cbc:TaxableAmount", subtotal.taxable);
        amount(&mut w, "cbc:TaxAmount", subtotal.vat);
        tax_category(
            &mut w,
            "cac:TaxCategory",
            subtotal.category,
            subtotal.rate,
            (&subtotal.code, &subtotal.reason),
        );
        w.close();
    }
    w.close();
    if let Some(lei) = invoice.vat_lei.filter(|_| currency != "RON") {
        w.start("cac:TaxTotal");
        w.leaf_with("cbc:TaxAmount", &[("currencyID", "RON")], &two(lei));
        w.close();
    }
    w.start("cac:LegalMonetaryTotal");
    amount(&mut w, "cbc:LineExtensionAmount", invoice.line_total);
    amount(&mut w, "cbc:TaxExclusiveAmount", invoice.exclusive);
    amount(&mut w, "cbc:TaxInclusiveAmount", invoice.inclusive);
    if invoice.allowances.iter().any(|a| !a.charge) {
        amount(&mut w, "cbc:AllowanceTotalAmount", invoice.allowance_total);
    }
    if invoice.allowances.iter().any(|a| a.charge) {
        amount(&mut w, "cbc:ChargeTotalAmount", invoice.charge_total);
    }
    if !invoice.prepaid.is_zero() {
        amount(&mut w, "cbc:PrepaidAmount", invoice.prepaid);
    }
    amount(&mut w, "cbc:PayableAmount", invoice.payable);
    w.close();
    for (index, line) in invoice.lines.iter().enumerate() {
        w.start(if credit {
            "cac:CreditNoteLine"
        } else {
            "cac:InvoiceLine"
        });
        w.leaf("cbc:ID", &(index + 1).to_string());
        w.optional("cbc:Note", &line.note);
        let quantity = if credit {
            "cbc:CreditedQuantity"
        } else {
            "cbc:InvoicedQuantity"
        };
        w.leaf_with(
            quantity,
            &[("unitCode", line.unit.as_str())],
            &line.quantity.to_string(),
        );
        amount(&mut w, "cbc:LineExtensionAmount", line.net);
        for deduction in &line.allowances {
            w.start("cac:AllowanceCharge");
            w.leaf("cbc:ChargeIndicator", "false");
            w.leaf("cbc:AllowanceChargeReasonCode", "95");
            w.leaf("cbc:AllowanceChargeReason", deduction.reason);
            if !deduction.base.is_zero() {
                // Hundredths of a percent.
                let part = deduction.amount.scaled(10_000, deduction.base.bani());
                let part = part.map_or(0, |p| p.bani());
                w.leaf(
                    "cbc:MultiplierFactorNumeric",
                    &Money::from_bani(part).to_string(),
                );
            }
            amount(&mut w, "cbc:Amount", deduction.amount);
            amount(&mut w, "cbc:BaseAmount", deduction.base);
            w.close();
        }
        w.start("cac:Item");
        w.optional("cbc:Description", &line.description);
        w.leaf("cbc:Name", &line.name);
        for (element, code) in [
            ("cac:BuyersItemIdentification", &line.buyer_code),
            ("cac:SellersItemIdentification", &line.code),
        ] {
            if !code.is_empty() {
                w.start(element);
                w.leaf("cbc:ID", code);
                w.close();
            }
        }
        let barcode = matches!(line.barcode.len(), 8 | 12 | 13 | 14);
        if barcode {
            w.start("cac:StandardItemIdentification");
            w.leaf_with("cbc:ID", &[("schemeID", "0160")], &line.barcode);
            w.close();
        }
        // UNTDID 7143: TSP is the Combined Nomenclature, STI the CPV, EN the article
        // number of the barcode, SN a serial number and NB a batch number.
        let mut classes: Vec<(&str, &str)> = vec![("TSP", &line.nc), ("STI", &line.cpv)];
        if barcode {
            classes.push(("EN", &line.barcode));
        }
        classes.extend(line.serials.iter().take(50).map(|s| ("SN", s.as_str())));
        classes.extend(line.lots.iter().map(|l| ("NB", l.as_str())));
        for (list, code) in classes {
            if code.is_empty() {
                continue;
            }
            w.start("cac:CommodityClassification");
            w.leaf_with("cbc:ItemClassificationCode", &[("listID", list)], code);
            w.close();
        }
        tax_category(
            &mut w,
            "cac:ClassifiedTaxCategory",
            line.category,
            line.rate,
            ("", ""),
        );
        let label = match invoice.serial_label.trim() {
            "" => "Serie produs",
            label => label,
        };
        for serial in line.serials.iter().take(50) {
            w.start("cac:AdditionalItemProperty");
            w.leaf("cbc:Name", &cut(label, 50));
            w.leaf("cbc:Value", &cut(serial, 100));
            w.close();
        }
        w.close();
        w.start("cac:Price");
        price(&mut w, "cbc:PriceAmount", line.price);
        if let Some(gross) = line.gross_price {
            w.start("cac:AllowanceCharge");
            w.leaf("cbc:ChargeIndicator", "false");
            price(&mut w, "cbc:Amount", gross - line.price);
            price(&mut w, "cbc:BaseAmount", gross);
            w.close();
        }
        w.close();
        w.close();
    }
    w.finish()
}
