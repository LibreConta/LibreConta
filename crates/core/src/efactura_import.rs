//! Received e-invoices, and issued ones sent by another program: the file as it came from
//! SPV (XML, or the ZIP with the signature) is kept, read and turned into an unvalidated
//! purchase or sale.
//!
//! Everything in such a file is hostile input: sizes are limited, names are cleaned, and
//! the amounts must agree with each other.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::base64;
use crate::catalog::{Item, ItemType, WarehouseKind};
use crate::company::Company;
use crate::currency::{Rate, currency_code};
use crate::decimal::{Percent, Price, Quantity};
use crate::document::{Direction, DocumentFilter, DocumentHeader, NewLine};
use crate::efactura::unit_of_code;
use crate::efactura_settings::{EfacturaSettings, file_name as clean_name, mime_of};
use crate::fiscal::{county, digits, plain};
use crate::fx::{NewFxLine, Zone, zone_of};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::partner::Partner;
use crate::vat::standard_rate;
use crate::xml::{self, Node};
use crate::{Error, Result};

/// The e-invoice files of one company that were added by hand, with what SPV sent.
const STORED: i64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Received {
    pub id: i64,
    pub upload_id: String,
    pub received: String,
    pub file_name: String,
    /// The other party: the supplier, or the customer of an issued invoice.
    pub supplier: String,
    pub tax_code: String,
    pub number: String,
    pub date: NaiveDate,
    pub total: Money,
    pub currency: String,
    /// `new`, `imported` or `cancelled`.
    pub state: &'static str,
    pub document: Option<i64>,
    /// A document with the same number and partner that is not linked to this invoice.
    pub existing: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Supplier {
    pub name: String,
    pub tax_code: String,
    pub trade_register: String,
    pub country: String,
    pub county: String,
    pub city: String,
    pub address: String,
    pub iban: String,
    pub bank: String,
    pub phone: String,
    pub email: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReceivedLine {
    pub name: String,
    pub unit: String,
    pub quantity: Quantity,
    pub price: Price,
    /// Without VAT.
    pub value: Money,
    pub vat: Money,
    pub rate: Percent,
    /// The VAT category of the invoice.
    pub category: String,
    /// The proposed account.
    pub account: Symbol,
    /// The code of the seller for the article.
    pub code: String,
    /// The code of the buyer for the article.
    pub buyer_code: String,
    pub barcode: String,
    pub note: String,
    pub item: Option<i64>,
    pub item_type: Option<String>,
    pub warehouse: Option<i64>,
    /// The group for a new article.
    pub group: Option<i64>,
}

/// A document of the books that may be this invoice.
#[derive(Debug, Clone, Serialize)]
pub struct Existing {
    pub id: i64,
    pub number: String,
    pub date: NaiveDate,
    pub total: Money,
}

/// A file inside the invoice or beside it in the archive.
#[derive(Debug, Clone, Serialize)]
pub struct Embedded {
    pub name: String,
    pub mime: String,
    pub size: usize,
}

/// The invoice as read from its file, with what is proposed for the import.
#[derive(Debug, Clone, Serialize)]
pub struct ReceivedInvoice {
    pub number: String,
    pub date: NaiveDate,
    pub due: Option<NaiveDate>,
    pub type_code: String,
    pub supplier: Supplier,
    /// The partner of the books with the same tax code.
    pub partner: Option<i64>,
    pub lines: Vec<ReceivedLine>,
    pub value: Money,
    pub vat: Money,
    pub total: Money,
    pub paid: Money,
    pub reverse_charge: bool,
    /// The invoice says that VAT is due when it is paid.
    pub cash_vat: bool,
    pub notes: String,
    pub warnings: Vec<String>,
    pub currency: String,
    /// The stored rate of the date, or the one that the VAT in lei shows.
    pub rate: Option<Rate>,
    /// The invoices that this one corrects (BT-25).
    pub references: Vec<String>,
    pub attachments: Vec<Embedded>,
    pub existing: Vec<Existing>,
}

/// What the accountant chose for one line. An empty field keeps the proposal.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LineChoice {
    pub name: Option<String>,
    pub account: Option<Symbol>,
    /// An empty code leaves the line without a type.
    pub item_type: Option<String>,
    /// Zero leaves the line without an article.
    pub item: Option<i64>,
    /// Zero leaves the line without a warehouse.
    pub warehouse: Option<i64>,
}

/// What the accountant chose.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ImportChoice {
    /// A new partner is made from the invoice when empty.
    pub partner: Option<i64>,
    /// One account for each line. The proposal stays where empty.
    pub accounts: Vec<Option<Symbol>>,
    pub lines: Vec<LineChoice>,
    /// Lines that become one, each group by the positions of its lines.
    pub merge: Vec<Vec<usize>>,
    /// The rate of an invoice in currency.
    pub rate: Option<Rate>,
}

/// What happened to one invoice of "Accept".
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub id: i64,
    pub number: String,
    pub document: Option<i64>,
    pub message: String,
}

/// A remembered link between an article of a partner and the books.
#[derive(Debug, Clone, Serialize)]
pub struct ItemLink {
    pub partner: i64,
    pub partner_name: String,
    pub key: String,
    pub label: String,
    pub account: String,
    pub item: Option<i64>,
    pub item_name: Option<String>,
}

fn refuse(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

/// A decimal of XML rounded to `places`, half away from zero.
fn number(text: &str, places: u32) -> Result<i64> {
    let text = text.trim();
    let bad = || refuse(format!("Număr greșit în factură: „{}”", cut(text, 30)));
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let numeric = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.len() + fraction.len() == 0
        || whole.len() > 14
        || !numeric(whole)
        || !numeric(fraction)
    {
        return Err(bad());
    }
    let mut value: i128 = 0;
    let width = places as usize;
    let kept = fraction.chars().chain(std::iter::repeat('0')).take(width);
    for c in whole.chars().chain(kept) {
        value = value * 10 + i128::from(c.to_digit(10).unwrap_or(0));
    }
    if fraction.as_bytes().get(width).is_some_and(|d| *d >= b'5') {
        value += 1;
    }
    let value = i64::try_from(value).map_err(|_| bad())?;
    Ok(if negative { -value } else { value })
}

/// Amounts larger than the program takes anywhere else are refused here too.
fn money(text: &str) -> Result<Money> {
    if text.trim().is_empty() {
        return Ok(Money::ZERO);
    }
    let bani = number(text, 2)?;
    if bani.abs() > 100_000_000_000_000 {
        return Err(Error::TooLarge);
    }
    Ok(Money::from_bani(bani))
}

fn date(text: &str) -> Result<NaiveDate> {
    text.parse()
        .map_err(|_| refuse(format!("Dată greșită în factură: „{}”", cut(text, 30))))
}

fn cut(text: &str, limit: usize) -> String {
    text.trim().chars().take(limit).collect()
}

/// The tax code of a party: the VAT one, or else the legal one.
fn party(node: &Node) -> Supplier {
    let vat = node
        .all("PartyTaxScheme")
        .map(|s| s.value("CompanyID"))
        .find(|c| !c.is_empty())
        .unwrap_or("");
    let legal = node.value("PartyLegalEntity/CompanyID");
    let country = node.value("PostalAddress/Country/IdentificationCode");
    let county_text = node.value("PostalAddress/CountrySubentity");
    let name = match node.value("PartyLegalEntity/RegistrationName") {
        "" => node.value("PartyName/Name"),
        name => name,
    };
    // Thirteen zeros stand for a person whose code is not given.
    let code = if vat.is_empty() { legal } else { vat };
    let code = if code.bytes().all(|b| b == b'0') {
        ""
    } else {
        code
    };
    Supplier {
        name: cut(name, 200),
        tax_code: cut(code, 20).replace(' ', ""),
        trade_register: if vat.is_empty() {
            String::new()
        } else {
            cut(legal, 40)
        },
        country: if country.len() == 2 && country.bytes().all(|b| b.is_ascii_alphabetic()) {
            country.to_ascii_uppercase()
        } else {
            "RO".to_owned()
        },
        county: county(county_text).map_or_else(|| cut(county_text, 50), |c| c.code.to_owned()),
        city: cut(node.value("PostalAddress/CityName"), 50),
        address: cut(node.value("PostalAddress/StreetName"), 150),
        phone: cut(node.value("Contact/Telephone"), 40),
        email: cut(node.value("Contact/ElectronicMail"), 100),
        ..Supplier::default()
    }
}

/// One line before the VAT is shared out and the account proposed.
#[derive(Default)]
struct RawLine {
    name: String,
    unit: String,
    quantity: Quantity,
    price: Price,
    value: Money,
    rate: Percent,
    category: String,
    account: Option<&'static str>,
    code: String,
    buyer_code: String,
    barcode: String,
    note: String,
}

/// "TVA la încasare" in a note, or the VAT date code 432 (paid to date) of BT-8.
fn says_cash_vat(root: &Node) -> bool {
    let code = root.value("InvoicePeriod/DescriptionCode") == "432";
    code || root.all("Note").any(|note| {
        let text = plain(&note.text);
        text.contains("tvalaincasare")
            && !["nuaplic", "nusesaplic", "nuseaplic"]
                .iter()
                .any(|no| text.contains(no))
    })
}

/// The percent of a tax category node, and its code.
fn tax(node: Option<&Node>) -> Result<(String, Percent)> {
    let Some(node) = node else {
        return Err(refuse("O linie a facturii nu are categoria de TVA"));
    };
    let percent = node.value("Percent");
    let rate = if percent.is_empty() {
        0
    } else {
        number(percent, 2)?
    };
    if !(0..=10_000).contains(&rate) {
        return Err(refuse("Cota de TVA din factură nu este validă"));
    }
    Ok((cut(node.value("ID"), 3), Percent::from_units(rate)))
}

fn lines_of(root: &Node, credit: bool) -> Result<Vec<RawLine>> {
    let (element, quantity_element) = if credit {
        ("CreditNoteLine", "CreditedQuantity")
    } else {
        ("InvoiceLine", "InvoicedQuantity")
    };
    let mut lines = Vec::new();
    for line in root.all(element) {
        let (category, rate) = tax(line.at("Item/ClassifiedTaxCategory"))?;
        let quantity_node = line.child(quantity_element);
        let mut quantity = quantity_node.map_or(Ok(1_000), |n| number(&n.text, 3))?;
        let unit = quantity_node.map_or("", |n| n.attribute("unitCode"));
        // The net amount of the line: its discounts and charges are inside (BG-27).
        let value = money(line.value("LineExtensionAmount"))?;
        let base = line.value("Price/BaseQuantity");
        let base = if base.is_empty() {
            1_000
        } else {
            number(base, 3)?
        };
        if base <= 0 {
            return Err(refuse("Cantitatea de bază a prețului nu este validă"));
        }
        let amount = line.value("Price/PriceAmount");
        let price = if amount.is_empty() {
            0
        } else {
            number(amount, 4)?
        };
        let price = i64::try_from(i128::from(price) * 1_000 / i128::from(base))
            .map_err(|_| Error::TooLarge)?;
        if quantity == 0 {
            quantity = 1_000;
        }
        let mut name = cut(line.value("Item/Name"), 200);
        if name.is_empty() {
            name = "Articol".to_owned();
        }
        lines.push(RawLine {
            name,
            unit: unit_of_code(&cut(unit, 3)),
            quantity: Quantity::from_units(quantity),
            price: Price::from_units(price),
            value,
            rate,
            category,
            account: None,
            code: cut(line.value("Item/SellersItemIdentification/ID"), 64),
            buyer_code: cut(line.value("Item/BuyersItemIdentification/ID"), 64),
            barcode: cut(line.value("Item/StandardItemIdentification/ID"), 20),
            note: cut(line.value("Note"), 300),
        });
    }
    // Discounts and charges of the whole invoice become lines of their own.
    for charge in root.all("AllowanceCharge") {
        let is_charge = charge.value("ChargeIndicator") == "true";
        let (category, rate) = tax(charge.child("TaxCategory"))?;
        let amount = money(charge.value("Amount"))?;
        let reason = cut(charge.value("AllowanceChargeReason"), 80);
        let financial = plain(&reason).contains("scont");
        lines.push(RawLine {
            name: match (is_charge, reason.is_empty()) {
                (true, true) => "Taxă suplimentară".to_owned(),
                (false, true) => "Reducere".to_owned(),
                _ => reason,
            },
            quantity: Quantity::from_units(if is_charge { 1_000 } else { -1_000 }),
            price: Price::from_units(amount.bani().saturating_mul(100)),
            value: if is_charge { amount } else { -amount },
            rate,
            category,
            account: (!is_charge).then_some(if financial { "767" } else { "609" }),
            ..RawLine::default()
        });
    }
    if lines.is_empty() {
        return Err(refuse("Factura nu are nicio linie"));
    }
    if lines.len() > 1_000 {
        return Err(refuse("Factura are prea multe linii"));
    }
    Ok(lines)
}

/// Splits the VAT of each rate over its lines, so that the sum is the one of the invoice.
fn share_vat(lines: &[RawLine], subtotals: &[(String, Percent, Money)]) -> Result<Vec<Money>> {
    let mut vat = lines
        .iter()
        .map(|l| l.value.scaled(l.rate.units(), 10_000))
        .collect::<Result<Vec<_>>>()?;
    for (category, rate, wanted) in subtotals {
        let members: Vec<usize> = (0..lines.len())
            .filter(|&i| lines[i].category == *category && lines[i].rate == *rate)
            .collect();
        let computed: Money = members.iter().map(|&i| vat[i]).sum();
        let difference = *wanted - computed;
        let Some(&largest) = members.iter().max_by_key(|&&i| lines[i].value.abs()) else {
            return Err(refuse("Totalul de TVA nu are linii corespunzătoare"));
        };
        // One leu is the tolerance of EN 16931.
        if difference.abs() >= Money::from_bani(100) {
            return Err(refuse(
                "TVA-ul din factură nu corespunde liniilor. Înregistrați factura manual",
            ));
        }
        vat[largest] += difference;
    }
    Ok(vat)
}

/// The XML of the invoice inside the kept file, the PDF files beside it, and the upload
/// index in the name of the XML.
struct Unpacked {
    xml: Vec<u8>,
    pdfs: Vec<(String, Vec<u8>)>,
    index: Option<String>,
}

fn unpack(file_name: &str, original: &[u8]) -> Result<Unpacked> {
    let index = |name: &str| {
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        (!stem.is_empty() && stem.len() <= 20 && stem.bytes().all(|b| b.is_ascii_digit()))
            .then(|| stem.to_owned())
    };
    if !xml::is_zip(original) {
        return Ok(Unpacked {
            xml: original.to_vec(),
            pdfs: Vec::new(),
            index: index(file_name),
        });
    }
    let (mut invoices, mut pdfs) = (Vec::new(), Vec::new());
    for (name, content) in xml::unzip(original)? {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".pdf") {
            pdfs.push((name, content));
        } else if !lower.starts_with("semnatura") {
            invoices.push((name, content));
        }
    }
    let (Some((name, content)), true) = (invoices.pop(), invoices.is_empty()) else {
        return Err(refuse("Arhiva trebuie să conțină o singură factură XML"));
    };
    Ok(Unpacked {
        xml: content,
        pdfs,
        index: index(&name),
    })
}

/// The files embedded in the XML (BG-24) and the PDF files of the archive.
fn embedded(root: &Node, pdfs: Vec<(String, Vec<u8>)>) -> Vec<(String, &'static str, Vec<u8>)> {
    let inside = root.all("AdditionalDocumentReference").filter_map(|r| {
        let object = r.at("Attachment/EmbeddedDocumentBinaryObject")?;
        let content = base64::decode(&object.text)?;
        Some((clean_name(object.attribute("filename")), content))
    });
    let beside = pdfs.into_iter().map(|(n, c)| (clean_name(&n), c));
    inside
        .chain(beside)
        .take(60)
        .map(|(name, content)| {
            // The declared type is not trusted.
            let mime = mime_of(&name, &content).unwrap_or("application/octet-stream");
            (name, mime, content)
        })
        .collect()
}

/// Where the upload index of a file comes from.
enum Index<'a> {
    /// Typed beside a file uploaded by hand: it must agree with the name inside.
    Typed(Option<&'a str>),
    /// Of the message of SPV that brought the archive: it counts, whatever the name.
    OfMessage(&'a str),
}

struct Parsed {
    /// The party that stands for the company itself.
    own: Supplier,
    invoice: ReceivedInvoice,
}

/// What a line of an earlier document of the partner tells.
struct Used {
    name: String,
    account: Symbol,
    item_type: Option<String>,
    item: Option<i64>,
    warehouse: Option<i64>,
}

/// The keys under which the link of a line is remembered, the surest first.
fn keys(line: &ReceivedLine) -> Vec<String> {
    let mut keys = Vec::new();
    if !line.code.is_empty() {
        keys.push(format!("c:{}", line.code));
    }
    if !line.barcode.is_empty() {
        keys.push(format!("b:{}", line.barcode));
    }
    keys.push(format!("n:{}", plain(&line.name)));
    keys
}

impl Ledger {
    /// Reads an invoice and checks that its amounts agree.
    fn read_invoice(&self, content: &[u8], direction: Direction) -> Result<(Parsed, Node)> {
        let root = xml::parse(content)?;
        let credit = root.name == "CreditNote";
        if !(credit || root.name == "Invoice") {
            return Err(refuse(
                "Fișierul nu este o factură sau o notă de credit UBL",
            ));
        }
        let number = cut(root.value("ID"), 200);
        if number.is_empty() {
            return Err(refuse("Factura nu are număr"));
        }
        let issued = date(root.value("IssueDate"))?;
        let currency =
            currency_code(root.value("DocumentCurrencyCode")).unwrap_or_else(|_| "RON".to_owned());
        let type_code = cut(
            root.value(if credit {
                "CreditNoteTypeCode"
            } else {
                "InvoiceTypeCode"
            }),
            3,
        );
        if type_code == "389" && direction == Direction::In {
            return Err(refuse(
                "Autofactura emisă de client se înregistrează în Ieșiri",
            ));
        }
        let seller = root
            .at("AccountingSupplierParty/Party")
            .ok_or_else(|| refuse("Factura nu are vânzător"))?;
        let buyer = root
            .at("AccountingCustomerParty/Party")
            .ok_or_else(|| refuse("Factura nu are cumpărător"))?;
        let (mut supplier, own) = match direction {
            Direction::In => (party(seller), party(buyer)),
            Direction::Out => (party(buyer), party(seller)),
        };
        if supplier.name.is_empty() {
            return Err(refuse(match direction {
                Direction::In => "Vânzătorul nu are denumire",
                Direction::Out => "Cumpărătorul nu are denumire",
            }));
        }
        if direction == Direction::In {
            supplier.iban = cut(root.value("PaymentMeans/PayeeFinancialAccount/ID"), 34);
            supplier.bank = cut(root.value("PaymentMeans/PayeeFinancialAccount/Name"), 100);
        }
        let due = match root.value("DueDate") {
            "" => root.value("PaymentMeans/PaymentDueDate"),
            due => due,
        };
        let due = (!due.is_empty()).then(|| date(due)).transpose()?;
        let raw = lines_of(&root, credit)?;
        let total_node = root
            .child("LegalMonetaryTotal")
            .ok_or_else(|| refuse("Factura nu are totaluri"))?;
        let payable = total_node.child("PayableAmount");
        if payable.is_some_and(|n| {
            let stated = n.attribute("currencyID");
            !stated.is_empty() && stated != currency
        }) {
            return Err(refuse(format!(
                "Sumele din factură nu sunt în moneda ei ({currency}): valută amestecată"
            )));
        }
        let exclusive = money(total_node.value("TaxExclusiveAmount"))?;
        let inclusive = money(total_node.value("TaxInclusiveAmount"))?;
        let rounding = money(total_node.value("PayableRoundingAmount"))?;
        let paid = money(total_node.value("PrepaidAmount"))?;

        let mut subtotals = Vec::new();
        let (mut vat_stated, mut vat_lei) = (None, None);
        for total in root.all("TaxTotal") {
            let amount = total.child("TaxAmount");
            if total.child("TaxSubtotal").is_none() {
                vat_lei = amount.map(|a| money(&a.text)).transpose()?;
                continue;
            }
            vat_stated = amount.map(|a| money(&a.text)).transpose()?;
            for subtotal in total.all("TaxSubtotal") {
                let (category, rate) = tax(subtotal.child("TaxCategory"))?;
                subtotals.push((category, rate, money(subtotal.value("TaxAmount"))?));
            }
        }
        let reverse = |category: &str| category == "AE" || category == "K";
        let reverse_charge = raw.iter().any(|l| reverse(&l.category));
        if reverse_charge && !raw.iter().all(|l| reverse(&l.category)) {
            return Err(refuse(
                "Factura amestecă taxarea inversă cu alte categorii de TVA. Înregistrați-o manual",
            ));
        }
        let shared = share_vat(&raw, &subtotals)?;
        let value: Money = raw.iter().map(|l| l.value).sum();
        let vat: Money = shared.iter().copied().sum();
        if value != exclusive || value + vat != inclusive {
            return Err(refuse(format!(
                "Totalurile facturii ({exclusive} și {inclusive}) nu corespund liniilor \
                 ({value} și {})",
                value + vat
            )));
        }
        let sign = |amount: Money| if credit { -amount } else { amount };

        let mut warnings = Vec::new();
        let mut lines = Vec::new();
        for (line, vat) in raw.into_iter().zip(shared) {
            // Under reverse charge the buyer applies the Romanian rate itself.
            let (rate, vat) = match direction {
                Direction::In if reverse_charge => {
                    let rate = standard_rate(issued);
                    (rate, line.value.scaled(rate.units(), 10_000)?)
                }
                // A sale under reverse charge keeps the rate of the goods and no VAT.
                Direction::Out if line.category == "AE" => (standard_rate(issued), Money::ZERO),
                _ => (line.rate, vat),
            };
            lines.push(ReceivedLine {
                name: line.name,
                unit: line.unit,
                quantity: if credit {
                    Quantity::from_units(-line.quantity.units())
                } else {
                    line.quantity
                },
                price: line.price,
                value: sign(line.value),
                vat: sign(vat),
                rate,
                category: line.category,
                account: line.account.unwrap_or("628").parse()?,
                code: line.code,
                buyer_code: line.buyer_code,
                barcode: line.barcode,
                note: line.note,
                item: None,
                item_type: None,
                warehouse: None,
                group: None,
            });
        }
        if !rounding.is_zero() {
            let amount = sign(rounding);
            // Money paid in the rounding of a sale is income, of a purchase an expense.
            let more = amount.is_negative() != (direction == Direction::Out);
            lines.push(ReceivedLine {
                name: "Rotunjire".to_owned(),
                unit: String::new(),
                quantity: Quantity::from_units(1_000),
                price: Price::from_units(amount.bani().saturating_mul(100)),
                value: amount,
                vat: Money::ZERO,
                rate: Percent::ZERO,
                category: "O".to_owned(),
                account: if more { "7588" } else { "6588" }.parse()?,
                code: String::new(),
                buyer_code: String::new(),
                barcode: String::new(),
                note: String::new(),
                item: None,
                item_type: None,
                warehouse: None,
                group: None,
            });
        }
        if reverse_charge && direction == Direction::In {
            warnings.push(format!(
                "Taxare inversă: TVA se calculează la cota {}%. Verificați cota",
                standard_rate(issued).units() / 100
            ));
        }
        if !paid.is_zero() {
            warnings.push(format!(
                "Factura arată suma achitată {paid}. Plata nu se înregistrează automat"
            ));
        }
        let references: Vec<String> = root
            .all("BillingReference")
            .map(|r| cut(r.value("InvoiceDocumentReference/ID"), 200))
            .filter(|r| !r.is_empty())
            .take(20)
            .collect();
        if !references.is_empty() {
            warnings.push(format!(
                "Factura corectează: {}. După validare reglați stornarea",
                references.join(", ")
            ));
        }
        let rate = if currency == "RON" {
            None
        } else {
            match self.rate_for(&currency, issued)? {
                Some(stored) => Some(stored.rate),
                // The VAT in lei and in the currency show the rate of the supplier.
                None => vat_lei.zip(vat_stated).and_then(|(lei, foreign)| {
                    let units = i128::from(lei.bani()) * 1_000_000;
                    let units = units.checked_div(i128::from(foreign.bani()))?;
                    let units = i64::try_from(units).ok().filter(|u| *u > 0)?;
                    Some(Rate::from_units(units))
                }),
            }
        };
        let value: Money = lines.iter().map(|l| l.value).sum();
        let vat: Money = lines.iter().map(|l| l.vat).sum();
        let notes: Vec<String> = root.all("Note").map(|n| cut(&n.text, 300)).collect();
        let parsed = Parsed {
            own,
            invoice: ReceivedInvoice {
                number,
                date: issued,
                due,
                type_code,
                partner: None,
                supplier,
                lines,
                value,
                vat,
                total: sign(inclusive + rounding),
                paid,
                reverse_charge,
                cash_vat: says_cash_vat(&root),
                notes: cut(&notes.join(" "), 2000),
                warnings,
                currency,
                rate,
                references,
                attachments: Vec::new(),
                existing: Vec::new(),
            },
        };
        Ok((parsed, root))
    }

    /// The partner of the books for the party of an invoice: by the tax code, or by the
    /// name for a person without one.
    fn matching_partner(&self, direction: Direction, party: &Supplier) -> Result<Option<i64>> {
        let code = digits(&party.tax_code);
        Ok(self
            .partners(direction.partner_kind())?
            .into_iter()
            .find(|p| {
                p.country == party.country
                    && if code.is_empty() {
                        plain(&p.name) == plain(&party.name)
                    } else {
                        digits(&p.tax_code) == code
                    }
            })
            .map(|p| p.id))
    }

    fn used_lines(&self, partner: i64, direction: Direction) -> Result<Vec<Used>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT l.name, l.account, l.item_type, l.item, l.warehouse
             FROM document_line l JOIN document d ON d.id = l.document
             WHERE d.partner = ?1 AND d.direction = ?2 ORDER BY d.date DESC, l.id DESC LIMIT 500",
        )?;
        let rows = statement.query_map(params![partner, direction.code()], |r| {
            Ok(Used {
                name: r.get(0)?,
                account: r.get(1)?,
                item_type: r.get(2)?,
                item: r.get(3)?,
                warehouse: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Fills each line: from the remembered link, else from the article of the books with
    /// the same barcode, code or name, from earlier documents of the partner and from the
    /// settings.
    fn propose(
        &self,
        direction: Direction,
        partner: Option<i64>,
        lines: &mut [ReceivedLine],
    ) -> Result<()> {
        let settings = self.efactura_settings()?;
        let items: BTreeMap<i64, Item> = self.items()?.into_iter().map(|i| (i.id, i)).collect();
        let types: BTreeMap<String, ItemType> = self
            .item_types()?
            .into_iter()
            .map(|t| (t.code.clone(), t))
            .collect();
        let used = match partner {
            Some(partner) => self.used_lines(partner, direction)?,
            None => Vec::new(),
        };
        let usable = |code: &str| {
            types.get(code).filter(|t| match direction {
                Direction::In => t.purchasable,
                Direction::Out => t.sellable,
            })
        };
        let fixed = |text: &str| Some(text.to_owned()).filter(|t| !t.is_empty());
        let (default_account, default_type) = match direction {
            Direction::In => (&settings.account, fixed(&settings.item_type)),
            Direction::Out => (&settings.sale_account, fixed(&settings.item_type)),
        };
        let default_account: Symbol = default_account.parse()?;
        let default_warehouse: Option<i64> = settings.warehouse.parse().ok();
        for line in lines {
            // Discounts, charges and rounding keep the account that says what they are.
            if line.account.as_str() != "628" {
                continue;
            }
            let mut link = None;
            if let Some(partner) = partner {
                for key in keys(line) {
                    link = self
                        .conn
                        .query_row(
                            "SELECT account, item_type, item, warehouse FROM efactura_item_link
                             WHERE partner = ?1 AND key = ?2",
                            params![partner, key],
                            |r| {
                                Ok((
                                    r.get::<_, Symbol>(0)?,
                                    r.get::<_, Option<String>>(1)?,
                                    r.get::<_, Option<i64>>(2)?,
                                    r.get::<_, Option<i64>>(3)?,
                                ))
                            },
                        )
                        .optional()?;
                    if link.is_some() {
                        break;
                    }
                }
            }
            if let Some((account, item_type, item, warehouse)) = link {
                (line.account, line.item_type) = (account, item_type);
                (line.item, line.warehouse) = (item, warehouse);
                continue;
            }
            let barcode = digits(&line.barcode);
            let own_code = match direction {
                Direction::In => &line.buyer_code,
                Direction::Out => &line.code,
            };
            let name = plain(&line.name);
            let item = items
                .values()
                .find(|i| !barcode.is_empty() && digits(&i.barcode) == barcode)
                .or_else(|| {
                    items
                        .values()
                        .find(|i| !own_code.is_empty() && i.code == *own_code)
                })
                .or_else(|| items.values().find(|i| plain(&i.name) == name));
            let same = used
                .iter()
                .find(|u| plain(&u.name) == name || item.is_some_and(|i| u.item == Some(i.id)));
            let last = same.or_else(|| used.first());
            line.item = item.map(|i| i.id);
            line.item_type = item
                .map(|i| i.item_type.clone())
                .or_else(|| {
                    settings
                        .item_type_from_history
                        .then(|| same.and_then(|u| u.item_type.clone()))
                        .flatten()
                })
                .or_else(|| default_type.clone())
                .filter(|code| usable(code).is_some());
            let of_type =
                line.item_type
                    .as_deref()
                    .and_then(usable)
                    .and_then(|t| match direction {
                        Direction::In => t.account.clone(),
                        Direction::Out => t.income_account.clone(),
                    });
            line.account = last
                .filter(|_| settings.account_from_history)
                .map(|u| u.account.clone())
                .or_else(|| of_type.filter(|_| item.is_some()))
                .unwrap_or_else(|| default_account.clone());
            line.warehouse = last
                .filter(|_| settings.warehouse_from_history)
                .and_then(|u| u.warehouse)
                .or(default_warehouse);
            line.group = last
                .filter(|_| settings.group_from_history)
                .and_then(|u| u.item)
                .and_then(|id| items.get(&id))
                .and_then(|i| i.group)
                .or_else(|| settings.group.parse().ok());
        }
        Ok(())
    }

    /// Refuses a file that would take the kept invoices over `limit` bytes.
    fn require_room(&self, adding: usize, limit: i64) -> Result<()> {
        let held: i64 = self.conn.query_row(
            "SELECT coalesce(sum(length(original)), 0) FROM efactura_received",
            [],
            |r| r.get(0),
        )?;
        let adding = i64::try_from(adding).unwrap_or(i64::MAX);
        if held.saturating_add(adding) > limit {
            return Err(refuse(format!(
                "Fișierele e-Factura păstrate ar depăși {} MB",
                limit / (1024 * 1024)
            )));
        }
        Ok(())
    }

    fn receive_file(
        &mut self,
        actor: &Actor,
        company: &Company,
        direction: Direction,
        file_name: &str,
        content: &[u8],
        index: Index<'_>,
    ) -> Result<Received> {
        if content.len() > xml::ZIP_LIMIT {
            return Err(refuse("Fișierul este prea mare"));
        }
        let file_name = cut(file_name, 200);
        let unpacked = unpack(&file_name, content)?;
        let (typed, from_spv) = match index {
            Index::Typed(typed) => (typed, false),
            Index::OfMessage(index) => (Some(index), true),
        };
        let typed = typed.map(str::trim).filter(|t| !t.is_empty());
        if let Some(typed) = typed
            && (typed.len() > 20 || !typed.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(refuse("ID-ul de încărcare are doar cifre"));
        }
        let upload_id = match (typed, unpacked.index.filter(|_| !from_spv)) {
            (Some(typed), Some(found)) if typed != found => {
                return Err(refuse(format!(
                    "ID-ul scris ({typed}) nu este cel din fișier ({found})"
                )));
            }
            (Some(typed), _) => typed.to_owned(),
            (None, Some(found)) => found,
            (None, None) => {
                return Err(refuse(
                    "Numele fișierului nu conține ID-ul de încărcare. Scrieți-l",
                ));
            }
        };
        let tx = self.write()?;
        // What SPV sends is kept anyway; files added by hand stop at a total.
        if !from_spv {
            self.require_room(content.len(), STORED)?;
        }
        let sql = "SELECT number FROM efactura_received WHERE upload_id = ?1";
        let twin: Option<String> = tx.query_row(sql, [&upload_id], |r| r.get(0)).optional()?;
        if let Some(number) = twin {
            return Err(refuse(format!(
                "Factura cu ID-ul de încărcare {upload_id} a fost deja preluată (nr. {number})"
            )));
        }
        let (Parsed { own, invoice }, _) = self.read_invoice(&unpacked.xml, direction)?;
        if digits(&own.tax_code) != digits(&company.tax_code) {
            let side = match direction {
                Direction::In => "Cumpărătorul",
                Direction::Out => "Vânzătorul",
            };
            actor.confirm(format!(
                "{side} din factură ({} {}) nu este societatea. Preluați fișierul?",
                own.name, own.tax_code
            ))?;
        }
        tx.execute(
            "INSERT INTO efactura_received
                 (upload_id, file_name, original, supplier, tax_code, number, date, total,
                  direction, currency)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                upload_id,
                file_name,
                content,
                invoice.supplier.name,
                invoice.supplier.tax_code,
                invoice.number,
                invoice.date,
                invoice.total,
                direction.code(),
                invoice.currency
            ],
        )?;
        let id = tx.last_insert_rowid();
        log(&tx, actor, "preluare e-Factura", &upload_id)?;
        tx.commit()?;
        self.received_one(id)
    }

    /// Keeps an archive that SPV gave for a message with this index. The index is the one
    /// of the message, whatever the files inside are called.
    pub(crate) fn receive_from_spv(
        &mut self,
        actor: &Actor,
        company: &Company,
        direction: Direction,
        upload_id: &str,
        archive: &[u8],
    ) -> Result<Received> {
        let name = format!("{upload_id}.zip");
        let index = Index::OfMessage(upload_id);
        self.receive_file(actor, company, direction, &name, archive, index)
    }

    /// Keeps a received file. The upload index identifies the invoice: a second one with
    /// the same index is refused.
    pub fn efactura_receive(
        &mut self,
        actor: &Actor,
        company: &Company,
        file_name: &str,
        content: &[u8],
        upload_id: Option<&str>,
    ) -> Result<Received> {
        let index = Index::Typed(upload_id);
        self.receive_file(actor, company, Direction::In, file_name, content, index)
    }

    /// Keeps the file of an invoice of the company that another program sent to SPV.
    pub fn efactura_receive_issued(
        &mut self,
        actor: &Actor,
        company: &Company,
        file_name: &str,
        content: &[u8],
        upload_id: Option<&str>,
    ) -> Result<Received> {
        let index = Index::Typed(upload_id);
        self.receive_file(actor, company, Direction::Out, file_name, content, index)
    }

    fn received_list(&self, direction: Direction) -> Result<Vec<Received>> {
        let mut statement = self
            .conn
            .prepare("SELECT * FROM efactura_received WHERE direction = ?1 ORDER BY date, id")?;
        let rows = statement.query_map([direction.code()], received_from_row)?;
        let mut list: Vec<Received> = rows.collect::<rusqlite::Result<_>>()?;
        for received in &mut list {
            if received.state == "new" {
                received.existing = self.twins(direction, received)?.first().map(|e| e.id);
            }
        }
        Ok(list)
    }

    /// How many received invoices still wait to be taken over.
    pub fn efactura_waiting(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM efactura_received
             WHERE direction = 'in' AND document IS NULL AND NOT cancelled",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn efactura_received(&self) -> Result<Vec<Received>> {
        self.received_list(Direction::In)
    }

    pub fn efactura_issued(&self) -> Result<Vec<Received>> {
        self.received_list(Direction::Out)
    }

    /// Documents with the same number: of the same supplier for a purchase, any sale.
    fn twins(&self, direction: Direction, received: &Received) -> Result<Vec<Existing>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT d.id, d.number, d.date,
                 (SELECT coalesce(sum(total), 0) FROM document_line WHERE document = d.id),
                 p.tax_code, p.name
             FROM document d JOIN partner p ON p.id = d.partner
             WHERE d.direction = ?1 AND d.number = ?2
                 AND d.id NOT IN (SELECT document FROM efactura_received
                                  WHERE document IS NOT NULL)",
        )?;
        let rows = statement.query_map(params![direction.code(), received.number], |r| {
            let found = Existing {
                id: r.get(0)?,
                number: r.get(1)?,
                date: r.get(2)?,
                total: r.get(3)?,
            };
            Ok((found, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
        })?;
        let mut twins = Vec::new();
        for row in rows {
            let (found, tax_code, name) = row?;
            let code = digits(&received.tax_code);
            let same = if code.is_empty() {
                plain(&name) == plain(&received.supplier)
            } else {
                digits(&tax_code) == code
            };
            if direction == Direction::Out || same {
                twins.push(found);
            }
        }
        Ok(twins)
    }

    fn received_one(&self, id: i64) -> Result<Received> {
        self.conn
            .query_row(
                "SELECT * FROM efactura_received WHERE id = ?1",
                [id],
                received_from_row,
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Factura primită"))
    }

    /// Whether a kept invoice is a purchase or an issued sale.
    pub fn efactura_direction(&self, id: i64) -> Result<Direction> {
        self.conn
            .query_row(
                "SELECT direction FROM efactura_received WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Factura primită"))
    }

    /// The file exactly as it arrived.
    pub fn efactura_original(&self, id: i64) -> Result<(String, Vec<u8>)> {
        self.conn
            .query_row(
                "SELECT file_name, original FROM efactura_received WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Factura primită"))
    }

    /// The XML of a kept invoice.
    pub fn efactura_received_xml(&self, id: i64) -> Result<String> {
        let (file_name, original) = self.efactura_original(id)?;
        String::from_utf8(unpack(&file_name, &original)?.xml)
            .map_err(|_| refuse("Factura nu este în UTF-8"))
    }

    /// The files of a kept invoice: name, type and content.
    fn received_files(&self, id: i64) -> Result<Vec<(String, &'static str, Vec<u8>)>> {
        let (file_name, original) = self.efactura_original(id)?;
        let unpacked = unpack(&file_name, &original)?;
        Ok(embedded(&xml::parse(&unpacked.xml)?, unpacked.pdfs))
    }

    /// One of the files listed by `efactura_detail`, by its position.
    pub fn efactura_attachment(&self, id: i64, at: usize) -> Result<(String, Vec<u8>)> {
        self.received_files(id)?
            .into_iter()
            .nth(at)
            .map(|(name, _, content)| (name, content))
            .ok_or(Error::UnknownRecord("Atașamentul"))
    }

    pub fn efactura_detail(&self, id: i64) -> Result<ReceivedInvoice> {
        let received = self.received_one(id)?;
        let direction = self.efactura_direction(id)?;
        let (file_name, original) = self.efactura_original(id)?;
        let unpacked = unpack(&file_name, &original)?;
        let (parsed, root) = self.read_invoice(&unpacked.xml, direction)?;
        let mut invoice = parsed.invoice;
        invoice.partner = self.matching_partner(direction, &invoice.supplier)?;
        self.propose(direction, invoice.partner, &mut invoice.lines)?;
        invoice.attachments = embedded(&root, unpacked.pdfs)
            .into_iter()
            .map(|(name, mime, content)| Embedded {
                name,
                mime: mime.to_owned(),
                size: content.len(),
            })
            .collect();
        if received.state == "new" {
            invoice.existing = self.twins(direction, &received)?;
            // A purchase typed with another number may still be this invoice.
            if invoice.existing.is_empty()
                && let Some(partner) = invoice.partner
            {
                let filter = DocumentFilter {
                    partner: Some(partner),
                    ..DocumentFilter::default()
                };
                invoice.existing = self
                    .documents(direction, &filter)?
                    .into_iter()
                    .filter(|d| d.total == invoice.total && d.header.spv_id.is_empty())
                    .map(|d| Existing {
                        id: d.id,
                        number: d.header.number,
                        date: d.header.date,
                        total: d.total,
                    })
                    .collect();
            }
        }
        Ok(invoice)
    }

    /// Hides an invoice that will not be imported, or brings it back.
    pub fn efactura_cancel(&mut self, actor: &Actor, id: i64, cancelled: bool) -> Result<()> {
        let tx = self.write()?;
        let received = self.received_one(id)?;
        if received.document.is_some() {
            return Err(Error::Refused("Factura este deja înregistrată"));
        }
        tx.execute(
            "UPDATE efactura_received SET cancelled = ?2 WHERE id = ?1",
            params![id, cancelled],
        )?;
        log(&tx, actor, "anulare e-Factura", &received.upload_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Ties a kept invoice to a document that was entered by hand.
    pub fn efactura_link(&mut self, actor: &Actor, id: i64, document: i64) -> Result<()> {
        let tx = self.write()?;
        let received = self.received_one(id)?;
        if received.state != "new" {
            return Err(Error::Refused(
                "Factura este deja înregistrată sau este anulată",
            ));
        }
        let direction = self.efactura_direction(id)?;
        let target = self.document(document)?;
        if target.header.direction != direction {
            return Err(Error::UnknownRecord("Documentul"));
        }
        let taken: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM efactura_received WHERE document = ?1)",
            [document],
            |r| r.get(0),
        )?;
        if taken {
            return Err(Error::Refused("Documentul are deja o e-Factură"));
        }
        let partner = self
            .partners(direction.partner_kind())?
            .into_iter()
            .find(|p| p.id == target.header.partner)
            .ok_or(Error::UnknownRecord("Partenerul"))?;
        if digits(&partner.tax_code) != digits(&received.tax_code) || target.total != received.total
        {
            actor.confirm(format!(
                "Documentul {} ({}, {}) diferă de factură ({}, {}) la partener sau la total. \
                 Îl legați?",
                target.header.number, partner.name, target.total, received.supplier, received.total
            ))?;
        }
        tx.execute(
            "UPDATE efactura_received SET document = ?2 WHERE id = ?1",
            params![id, document],
        )?;
        tx.execute(
            "UPDATE document SET spv_id = ?2 WHERE id = ?1",
            params![document, received.upload_id],
        )?;
        log(&tx, actor, "legare e-Factura", &received.upload_id)?;
        tx.commit()?;
        Ok(())
    }

    fn remember_link(
        &self,
        tx: &Transaction<'_>,
        partner: i64,
        line: &ReceivedLine,
        saved: &crate::document::Line,
    ) -> Result<()> {
        let Some(key) = keys(line).into_iter().next() else {
            return Ok(());
        };
        tx.execute(
            "INSERT INTO efactura_item_link
                 (partner, key, label, account, item_type, item, warehouse)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (partner, key) DO UPDATE SET (label, account, item_type, item,
                 warehouse) = (?3, ?4, ?5, ?6, ?7)",
            params![
                partner,
                key,
                cut(&line.name, 200),
                saved.account,
                saved.item_type,
                saved.item,
                saved.warehouse
            ],
        )?;
        Ok(())
    }

    /// The remembered links, to look at and to delete.
    pub fn efactura_item_links(&self) -> Result<Vec<ItemLink>> {
        let mut statement = self.conn.prepare(
            "SELECT k.partner, p.name, k.key, k.label, k.account, k.item, i.name
             FROM efactura_item_link k JOIN partner p ON p.id = k.partner
             LEFT JOIN item i ON i.id = k.item ORDER BY p.name, k.label",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(ItemLink {
                partner: r.get(0)?,
                partner_name: r.get(1)?,
                key: r.get(2)?,
                label: r.get(3)?,
                account: r.get(4)?,
                item: r.get(5)?,
                item_name: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_efactura_item_link(
        &mut self,
        actor: &Actor,
        partner: i64,
        key: &str,
    ) -> Result<()> {
        let tx = self.write()?;
        let removed = tx.execute(
            "DELETE FROM efactura_item_link WHERE partner = ?1 AND key = ?2",
            params![partner, key],
        )?;
        if removed == 0 {
            return Err(Error::UnknownRecord("Asocierea"));
        }
        log(&tx, actor, "ștergere asociere articol", &cut(key, 200))?;
        tx.commit()?;
        Ok(())
    }

    /// Makes the unvalidated purchase or sale of a kept invoice, with a new partner when
    /// none was chosen. Gives the number of the document.
    pub fn efactura_import(
        &mut self,
        actor: &Actor,
        id: i64,
        choice: &ImportChoice,
    ) -> Result<i64> {
        let tx = self.write()?;
        let received = self.received_one(id)?;
        if received.state != "new" {
            return Err(Error::Refused(
                "Factura este deja înregistrată sau este anulată",
            ));
        }
        let direction = self.efactura_direction(id)?;
        let mut invoice = self.efactura_detail(id)?;
        let partner = match choice.partner.or(invoice.partner) {
            Some(partner) => partner,
            None => {
                let from = &invoice.supplier;
                let new = Partner {
                    name: from.name.clone(),
                    tax_code: from.tax_code.clone(),
                    trade_register: from.trade_register.clone(),
                    country: from.country.clone(),
                    county: from.county.clone(),
                    city: from.city.clone(),
                    address: from.address.clone(),
                    iban: from.iban.clone(),
                    bank: from.bank.clone(),
                    phone: from.phone.clone(),
                    email: from.email.clone(),
                    ..Partner::default()
                };
                self.put_partner(&tx, actor, direction.partner_kind(), None, &new)?
                    .id
            }
        };
        // The links are those of the chosen partner.
        if Some(partner) != invoice.partner {
            for line in &mut invoice.lines {
                if line.item.is_none()
                    && !["609", "767", "6588", "7588"].contains(&line.account.as_str())
                {
                    line.account = "628".parse()?;
                }
            }
            self.propose(direction, Some(partner), &mut invoice.lines)?;
        }
        let twin: Option<NaiveDate> = tx
            .query_row(
                "SELECT date FROM document WHERE direction = ?1 AND number = ?2
                     AND (?1 = 'out' OR partner = ?3)",
                params![direction.code(), invoice.number, partner],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(date) = twin {
            actor.confirm(format!(
                "Există deja documentul {} din {}. Importați factura?",
                invoice.number,
                date.format("%d.%m.%Y")
            ))?;
        }
        let country: String = tx.query_row(
            "SELECT country FROM partner WHERE id = ?1",
            [partner],
            |r| r.get(0),
        )?;
        let foreign = invoice.currency != "RON";
        let kind = match (direction, invoice.type_code.as_str()) {
            // Purchases from the EU are under reverse charge.
            (Direction::In, _)
                if invoice.reverse_charge || foreign && zone_of(&country) == Zone::Eu =>
            {
                "T"
            }
            (Direction::Out, "389") => "L",
            (Direction::Out, "751") => "f",
            (Direction::Out, _) if invoice.lines.iter().all(|l| l.category == "AE") => "T",
            _ => "",
        };
        // Cash VAT as the invoice says it, or else as for any document of the partner.
        // Reverse charge and foreign partners have none.
        let cash_vat = kind != "T"
            && zone_of(&country) == Zone::Domestic
            && (invoice.cash_vat || self.partner_defaults(partner, invoice.date)?.cash_vat);
        let header = DocumentHeader {
            direction,
            kind: kind.to_owned(),
            number: invoice.number.clone(),
            partner,
            cash_vat,
            date: invoice.date,
            due: invoice.due,
            spv_id: received.upload_id.clone(),
            document_date: None,
            notes: invoice.notes.clone(),
            agent: None,
        };
        let document = self.put_document(&tx, actor, None, &header, foreign)?;
        if foreign {
            let rate = choice.rate.or(invoice.rate).ok_or_else(|| {
                refuse(format!(
                    "Scrieți cursul pentru {} din {}",
                    invoice.currency,
                    invoice.date.format("%d.%m.%Y")
                ))
            })?;
            if rate.units() <= 0 {
                return Err(Error::OutOfRange("Curs"));
            }
            tx.execute(
                "INSERT INTO document_fx (document, currency, rate, reception_rate)
                 VALUES (?1, ?2, ?3, ?3)",
                params![document, invoice.currency, rate],
            )?;
        }

        let chosen: Vec<ReceivedLine> = self.chosen_lines(choice, &invoice.lines)?;
        let warehouses = self.warehouses()?;
        let items: BTreeMap<i64, Item> = self.items()?.into_iter().map(|i| (i.id, i)).collect();
        for line in &chosen {
            let item = line
                .item
                .map(|id| items.get(&id).ok_or(Error::UnknownRecord("Articolul")))
                .transpose()?;
            let by_quantity = line.warehouse.is_some_and(|id| {
                warehouses
                    .iter()
                    .any(|w| w.id == id && w.kind == WarehouseKind::QuantityValue)
            });
            if by_quantity && item.is_none() && line.value > Money::ZERO {
                return Err(refuse(format!(
                    "{}: alegeți articolul, pentru că gestiunea este cantitativ-valorică",
                    line.name
                )));
            }
            let new = NewLine {
                // The type follows the article; a line without one has none.
                item_type: item.map(|i| i.item_type.clone()),
                item: line.item,
                warehouse: line.warehouse.filter(|_| line.value > Money::ZERO),
                name: line.name.clone(),
                unit: line.unit.clone(),
                rate: Some(line.rate),
                quantity: line.quantity,
                price: line.price,
                value: Some(line.value),
                vat: Some(line.vat),
                account: Some(line.account.clone()),
                notes: line.note.clone(),
                ..NewLine::default()
            };
            let saved_id = if foreign {
                let header = self.document(document)?;
                let new = NewFxLine {
                    line: new,
                    ..NewFxLine::default()
                };
                self.write_fx_line(&tx, &header, None, &new, true)?
            } else {
                self.put_document_line(&tx, actor, document, None, &new)?.id
            };
            let saved = self
                .lines(document)?
                .into_iter()
                .find(|l| l.id == saved_id)
                .ok_or(Error::UnknownRecord("Linia"))?;
            if line.category != "O" && line.value > Money::ZERO {
                self.remember_link(&tx, partner, line, &saved)?;
            }
        }
        tx.execute(
            "UPDATE efactura_received SET document = ?2 WHERE id = ?1",
            params![id, document],
        )?;
        log(&tx, actor, "import e-Factura", &received.upload_id)?;
        tx.commit()?;
        Ok(document)
    }

    /// The lines with what the accountant chose, the merged ones as one.
    fn chosen_lines(
        &self,
        choice: &ImportChoice,
        proposed: &[ReceivedLine],
    ) -> Result<Vec<ReceivedLine>> {
        let mut lines = proposed.to_vec();
        for (at, line) in lines.iter_mut().enumerate() {
            if let Some(Some(account)) = choice.accounts.get(at) {
                line.account = account.clone();
            }
            let Some(wanted) = choice.lines.get(at) else {
                continue;
            };
            if let Some(name) = wanted.name.as_deref().filter(|n| !n.trim().is_empty()) {
                line.name = cut(name, 200);
            }
            if let Some(account) = &wanted.account {
                line.account = account.clone();
            }
            if let Some(kind) = &wanted.item_type {
                line.item_type = Some(kind.clone()).filter(|k| !k.is_empty());
            }
            if let Some(item) = wanted.item {
                line.item = Some(item).filter(|i| *i != 0);
            }
            if let Some(warehouse) = wanted.warehouse {
                line.warehouse = Some(warehouse).filter(|w| *w != 0);
            }
        }
        let mut gone = vec![false; lines.len()];
        for group in &choice.merge {
            let Some((&first, rest)) = group.split_first() else {
                continue;
            };
            let bad = || refuse("Liniile cumulate au aceeași cotă de TVA și același cont");
            let mut merged = lines.get(first).cloned().ok_or_else(bad)?;
            for &at in rest {
                let other = lines.get(at).ok_or_else(bad)?;
                if at == first
                    || gone[at]
                    || (other.rate, &other.account) != (merged.rate, &merged.account)
                {
                    return Err(bad());
                }
                merged.value += other.value;
                merged.vat += other.vat;
                gone[at] = true;
            }
            if !rest.is_empty() {
                merged.quantity = Quantity::from_units(1_000);
                merged.price = Price::from_units(merged.value.bani().saturating_mul(100));
                (merged.item, merged.item_type) = (None, None);
                merged.unit.clear();
                lines[first] = merged;
            }
        }
        Ok(lines
            .into_iter()
            .zip(gone)
            .filter(|(_, gone)| !gone)
            .map(|(line, _)| line)
            .collect())
    }

    /// "Accept": imports each ticked invoice with the proposals. One that is already in the
    /// books, or that needs a choice, stays and says why.
    pub fn efactura_accept(&mut self, actor: &Actor, ids: &[i64]) -> Result<Vec<Outcome>> {
        let careful = Actor {
            confirmed: false,
            ..actor.clone()
        };
        let mut outcomes = Vec::new();
        for &id in ids {
            let received = self.received_one(id)?;
            let direction = self.efactura_direction(id)?;
            let outcome = if received.state != "new" {
                Err(refuse("Factura este deja înregistrată sau este anulată"))
            } else if !self.twins(direction, &received)?.is_empty() {
                Err(refuse("Factura este deja înregistrată cu acest număr"))
            } else {
                self.efactura_import(&careful, id, &ImportChoice::default())
            };
            let (document, message) = match outcome {
                Ok(document) => (Some(document), "Importată, nevalidată".to_owned()),
                Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error),
                Err(error) => (None, error.to_string()),
            };
            outcomes.push(Outcome {
                id,
                number: received.number,
                document,
                message,
            });
        }
        Ok(outcomes)
    }
}

impl EfacturaSettings {
    /// Days of SPV messages to ask for.
    pub(crate) fn period(&self) -> u32 {
        self.days.parse().unwrap_or(30).clamp(1, 60)
    }
}

fn received_from_row(row: &Row<'_>) -> rusqlite::Result<Received> {
    let cancelled: bool = row.get("cancelled")?;
    let document: Option<i64> = row.get("document")?;
    Ok(Received {
        id: row.get("id")?,
        upload_id: row.get("upload_id")?,
        received: row.get("received")?,
        file_name: row.get("file_name")?,
        supplier: row.get("supplier")?,
        tax_code: row.get("tax_code")?,
        number: row.get("number")?,
        date: row.get("date")?,
        total: row.get("total")?,
        currency: row.get("currency")?,
        state: match () {
            _ if document.is_some() => "imported",
            _ if cancelled => "cancelled",
            _ => "new",
        },
        document,
        existing: None,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_kept_invoices_stop_at_a_total() {
        let ledger = Ledger::in_memory().unwrap();
        ledger
            .conn
            .execute(
                "INSERT INTO efactura_received
                     (upload_id, file_name, original, supplier, tax_code, number, date, total,
                      direction, currency)
                 VALUES ('1', 'a.xml', zeroblob(900), '', '', '', '2026-01-01', 0, 'in', 'RON')",
                [],
            )
            .unwrap();
        assert!(ledger.require_room(100, 1000).is_ok());
        assert!(ledger.require_room(101, 1000).is_err());
        assert!(ledger.require_room(usize::MAX, STORED).is_err());
    }
}
