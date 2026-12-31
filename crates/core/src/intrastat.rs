//! The Intrastat declaration of arrivals and dispatches: its rows from the documents of
//! the month, what is typed for them, and the XML of the National Institute of Statistics
//! ("Ghid de implementare pentru fișierul XML", 2026, intrastat.ro).
//!
//! The goods traded with partners in other member states: the articles with an NC code, and
//! any line booked on an account of goods, also bought for own use without an article (INS,
//! the statistical value of all goods that enter the country). Their code is typed here.
//! Amounts are whole lei. The first document that moves the goods is declared: a delivery
//! note, and not again the invoice lines taken from it.

use std::collections::{HashMap, HashSet};

use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::company::Company;
use crate::decimal::Quantity;
use crate::declaration::{Fields, XmlFile, refuse_if};
use crate::document::{Direction, DocumentFilter};
use crate::fiscal::{county, digits};
use crate::ledger::Ledger;
use crate::localities::locality_of;
use crate::money::Money;
use crate::partner::PartnerKind;
use crate::period::Month;
use crate::vat::{Place, goods, lei};
use crate::xml::Writer;
use crate::{Error, Result};

const CONFIG: &str = "intrastat";

/// The supplementary unit of the NC codes that have one, `code<TAB>unit` lines.
const UNITS: &str = include_str!("../data/nc-units-2026.tsv");

/// The nature of the transaction, the terms of delivery and the modes of transport.
const CODES: &str = include_str!("../data/intrastat-codes.tsv");

/// A list of the declaration, `nature_a`, `nature_b`, `terms` or `mode`: codes and names.
pub fn intrastat_codes(list: &str) -> Vec<(&'static str, &'static str)> {
    CODES
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split('\t');
            (fields.next()? == list).then_some(())?;
            Some((fields.next()?, fields.next()?))
        })
        .collect()
}

/// What a row can take from an earlier declaration for the same partner and article.
const REPEATED: [&str; 7] = [
    "nc_code",
    "origin",
    "consignment",
    "nature_a",
    "nature_b",
    "terms",
    "mode",
];

/// The values of a row that can be typed.
pub const ROW_FIELDS: [&str; 14] = [
    "nc_code",
    "origin",
    "consignment",
    "net_mass",
    "supplementary_unit",
    "supplementary_quantity",
    "invoice_value",
    "statistical_value",
    "transport",
    "nature_a",
    "nature_b",
    "terms",
    "mode",
    "excluded",
];

/// The versions of the nomenclatures that the file names, in the order of the schema.
pub const VERSION_FIELDS: [(&str, &str); 10] = [
    ("country_version", "CountryVer"),
    ("eu_country_version", "EuCountryVer"),
    ("cn_version", "CnVer"),
    ("mode_version", "ModeOfTransportVer"),
    ("terms_version", "DeliveryTermsVer"),
    ("nature_a_version", "NatureOfTransactionAVer"),
    ("nature_b_version", "NatureOfTransactionBVer"),
    ("county_version", "CountyVer"),
    ("locality_version", "LocalityVer"),
    ("unit_version", "UnitVer"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Flow {
    Arrivals,
    Dispatches,
}

impl Flow {
    /// The start of the names of its settings.
    const fn code(self) -> &'static str {
        match self {
            Flow::Arrivals => "arrivals",
            Flow::Dispatches => "dispatches",
        }
    }

    pub const fn form(self) -> &'static str {
        match self {
            Flow::Arrivals => "intrastat-arrivals",
            Flow::Dispatches => "intrastat-dispatches",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct IntrastatRow {
    /// The line of the document, which identifies the row.
    pub line: i64,
    pub number: String,
    pub date: NaiveDate,
    pub product_code: String,
    pub product: String,
    pub partner: String,
    pub partner_tax_code: String,
    pub partner_country: String,
    pub unit: String,
    pub quantity: Quantity,
    pub nc_code: String,
    /// The article has no code, or there is none: the code is typed on the row.
    pub typed_code: bool,
    pub origin: String,
    pub consignment: String,
    pub net_mass: i64,
    pub supplementary_unit: String,
    pub supplementary_quantity: i64,
    /// The goods as invoiced, without VAT.
    pub value: i64,
    pub transport: i64,
    pub invoice_value: i64,
    pub statistical_value: i64,
    pub nature_a: String,
    pub nature_b: String,
    pub terms: String,
    pub mode: String,
    pub excluded: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Intrastat {
    pub month: Month,
    pub flow: Flow,
    pub rows: Vec<IntrastatRow>,
    /// The goods of the month, an estimate for the threshold.
    pub estimate: i64,
    /// The goods of the whole year before and of the year of the month, from the documents,
    /// without VAT.
    pub years: [(i32, i64); 2],
    pub config: Fields,
}

/// The supplementary units of a line, when its own unit says them: the unit of the code
/// itself, or pieces for a code counted by the piece.
fn counted(unit: &str, own: &str, quantity: Quantity) -> i64 {
    let own = own.trim().to_lowercase();
    let pieces = unit == "p/st" && matches!(own.as_str(), "buc" | "bucată" | "bucata" | "pcs");
    if unit.is_empty() || !(pieces || own == unit.to_lowercase()) {
        return 0;
    }
    (quantity.units().saturating_abs() + 500) / 1_000
}

fn whole(text: &str) -> Result<i64> {
    text.trim()
        .parse::<i64>()
        .ok()
        .filter(|n| (0..=999_999_999_999).contains(n))
        .ok_or(Error::OutOfRange("Număr întreg"))
}

fn is_country(text: &str) -> bool {
    text.len() == 2 && text.bytes().all(|b| b.is_ascii_uppercase())
}

/// The preset of a flow (`arrivals_terms`), or the one that was common to both (`terms`).
fn preset(config: &Fields, flow: Flow, name: &str) -> String {
    let own = config.get(&format!("{}_{name}", flow.code()));
    own.or_else(|| config.get(name))
        .cloned()
        .unwrap_or_default()
}

/// Whether the account of a line stands for goods that are carried: not an advance, a
/// discount or the energy of a network.
fn carried(account: &Symbol, direction: Direction) -> bool {
    let not_carried = ["409", "419", "605", "609", "709"];
    goods(account, direction) == Some(true)
        && !not_carried.iter().any(|a| account.as_str().starts_with(a))
}

impl Ledger {
    /// What was typed in the declarations before the month: by partner, article and name of the
    /// field. The latest value stands.
    fn earlier_rows(
        &self,
        month: Month,
        flow: Flow,
    ) -> Result<HashMap<(i64, i64, String), String>> {
        let mut statement = self.conn.prepare(
            "SELECT d.partner, l.item, substr(f.field, instr(f.field, ':') + 1), f.value
             FROM declaration_field f
             JOIN document_line l ON l.id = CAST(f.field AS INTEGER)
             JOIN document d ON d.id = l.document
             WHERE f.form = ?1 AND f.period < ?2 AND instr(f.field, ':') > 0
                 AND l.item IS NOT NULL
             ORDER BY f.period, d.date, l.id",
        )?;
        let rows = statement.query_map([flow.form(), &month.to_string()], |r| {
            Ok(((r.get(0)?, r.get(1)?, r.get(2)?), r.get(3)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn intrastat(&self, month: Month, flow: Flow) -> Result<Intrastat> {
        let mut config = self.declaration_fields(CONFIG, "")?;
        // The contact of the balance sheet, until one is typed here.
        let general = self.general_data()?;
        for (name, own) in [
            ("contact_last", general.contact_last_name),
            ("contact_first", general.contact_first_name),
            ("contact_phone", general.phone),
        ] {
            let typed = config.entry(name.to_owned()).or_default();
            if typed.is_empty() {
                *typed = own;
            }
        }
        let typed = self.declaration_fields(flow.form(), &month.to_string())?;
        let on = |name: &str| preset(&config, flow, name) == "1";
        let earlier = if on("previous") {
            self.earlier_rows(month, flow)?
        } else {
            HashMap::new()
        };
        let included = |name: &str| flow == Flow::Arrivals && on(name);
        let (direction, kind) = match flow {
            Flow::Arrivals => (Direction::In, PartnerKind::Supplier),
            Flow::Dispatches => (Direction::Out, PartnerKind::Customer),
        };
        let partners = self.partners(kind)?;
        let items = self.items()?;
        let filter = DocumentFilter {
            from: Some(month.first_day()),
            to: Some(month.last_day()),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let units: HashMap<&str, &str> = UNITS
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once('\t'))
            .collect();
        let mut rows = Vec::new();
        let mut estimate = Money::ZERO;
        for document in self.documents(direction, &filter)? {
            if matches!(document.header.kind.as_str(), "n" | "B" | "C") {
                continue;
            }
            let Some(partner) = partners.iter().find(|p| p.id == document.header.partner) else {
                continue;
            };
            if Place::of(&partner.country) != Place::Union {
                continue;
            }
            let country = match partner.country.as_str() {
                "GR" => "EL",
                other => other,
            };
            let lines = self.lines(document.id)?;
            // What the associated invoices, such as transport, put on each line.
            let shares = match flow {
                Flow::Arrivals => self.allocations(document.id, &lines)?,
                Flow::Dispatches => vec![Money::ZERO; lines.len()],
            };
            for (line, share) in lines.into_iter().zip(shares) {
                let item = line.item.and_then(|id| items.iter().find(|i| i.id == id));
                let own_code = item.map_or("", |i| i.nc_code.trim());
                if own_code.is_empty() && !carried(&line.account, direction) {
                    continue;
                }
                // The estimate is of what is invoiced.
                if document.header.kind != "A" {
                    estimate += line.value;
                }
                let linked = "SELECT 1 FROM note_link WHERE line = ?1";
                if self.conn.prepare_cached(linked)?.exists([line.id])? {
                    continue;
                }
                // Returned goods are declared with a positive value and nature 2.
                let returned = line.quantity.is_negative();
                // Goods bought in currency are declared at the rate of the invoice, not at
                // the one of their reception.
                let invoiced = match flow {
                    Flow::Arrivals => self.vat_base(&line)?.0,
                    Flow::Dispatches => line.value,
                };
                let value = lei(invoiced.abs())?;
                let get = |name: &str| typed.get(&format!("{}:{name}", line.id));
                let number = |name: &str, own: i64| get(name).map_or(Ok(own), |v| whole(v));
                let text = |name: &str, own: String| {
                    let before =
                        REPEATED.contains(&name).then_some(item).flatten().map(|i| {
                            earlier.get(&(document.header.partner, i.id, name.to_owned()))
                        });
                    let known = get(name).or(before.flatten().filter(|_| !returned));
                    known.cloned().unwrap_or(own)
                };
                let default = |name: &str| preset(&config, flow, name);
                let consignment = text("consignment", country.to_owned());
                // Goods sold leave from Romania.
                let sent_from = match flow {
                    Flow::Arrivals => consignment.clone(),
                    Flow::Dispatches => "RO".to_owned(),
                };
                let origin = if on("same_origin") {
                    sent_from
                } else {
                    default("origin")
                };
                // As the reference program, a purchase or a sale (1, 1.1) unless the settings say otherwise.
                let or = |value: String, own: &str| {
                    if value.is_empty() {
                        own.to_owned()
                    } else {
                        value
                    }
                };
                let nature_a = text(
                    "nature_a",
                    if returned {
                        "2".to_owned()
                    } else {
                        or(default("nature_a"), "1")
                    },
                );
                let own_b = match nature_a.as_str() {
                    "1" => or(default("nature_b"), "1.1"),
                    "2" if returned => "2.1".to_owned(),
                    _ => Some(default("nature_b"))
                        .filter(|b| b.starts_with(&nature_a))
                        .unwrap_or_default(),
                };
                let nature_b = text("nature_b", own_b);
                // The weight of the item, at least one kilogram when it has one.
                let weight = item.map_or(0, |i| i.weight.units());
                let grams = i128::from(weight) * i128::from(line.quantity.units());
                let mass = i64::try_from((grams.abs() + 500_000) / 1_000_000)
                    .map_err(|_| Error::TooLarge)?;
                let mass = if weight > 0 { mass.max(1) } else { 0 };
                let transport = number("transport", lei(share.abs())?)?;
                let nc_code = match own_code {
                    "" => digits(&text("nc_code", String::new())),
                    own => digits(own),
                };
                let supplementary = units.get(nc_code.as_str()).copied().unwrap_or_default();
                // `Transport inclus`: the price of the goods has it already.
                let with_transport = |inside: bool| match inside {
                    true => value,
                    false => value.saturating_add(transport),
                };
                let invoice = with_transport(included("transport_in_value"));
                let statistical = with_transport(included("transport_in_statistical"));
                rows.push(IntrastatRow {
                    line: line.id,
                    number: document.header.number.clone(),
                    date: document.header.date,
                    product_code: item.map(|i| i.code.clone()).unwrap_or_default(),
                    product: line.name.clone(),
                    partner: partner.name.clone(),
                    partner_tax_code: partner.tax_code.clone(),
                    partner_country: country.to_owned(),
                    unit: line.unit.clone(),
                    quantity: line.quantity,
                    nc_code,
                    typed_code: own_code.is_empty(),
                    origin: text("origin", origin),
                    consignment,
                    net_mass: number("net_mass", mass)?,
                    supplementary_unit: text("supplementary_unit", supplementary.to_owned()),
                    supplementary_quantity: number(
                        "supplementary_quantity",
                        counted(supplementary, &line.unit, line.quantity),
                    )?,
                    value,
                    transport,
                    invoice_value: number("invoice_value", invoice)?,
                    statistical_value: number("statistical_value", statistical)?,
                    nature_a,
                    nature_b,
                    terms: text("terms", default("terms")),
                    mode: text("mode", default("mode")),
                    excluded: get("excluded").is_some_and(|v| v == "1"),
                });
            }
        }
        Ok(Intrastat {
            month,
            flow,
            rows,
            estimate: lei(estimate)?,
            years: [
                (month.year() - 1, self.union_goods(flow, month.year() - 1)?),
                (month.year(), self.union_goods(flow, month.year())?),
            ],
            config,
        })
    }

    /// The goods bought from or sold to the Union in a year, in whole lei: the lines of an
    /// article with a CN code, or booked on an account of goods.
    fn union_goods(&self, flow: Flow, year: i32) -> Result<i64> {
        let (direction, kind) = match flow {
            Flow::Arrivals => (Direction::In, PartnerKind::Supplier),
            Flow::Dispatches => (Direction::Out, PartnerKind::Customer),
        };
        let union: HashSet<i64> = self
            .partners(kind)?
            .into_iter()
            .filter(|p| Place::of(&p.country) == Place::Union)
            .map(|p| p.id)
            .collect();
        let coded: HashSet<i64> = self
            .items()?
            .into_iter()
            .filter(|i| !i.nc_code.trim().is_empty())
            .map(|i| i.id)
            .collect();
        let filter = DocumentFilter {
            from: NaiveDate::from_ymd_opt(year, 1, 1),
            to: NaiveDate::from_ymd_opt(year, 12, 31),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let mut sum = Money::ZERO;
        for document in self.documents(direction, &filter)? {
            if matches!(document.header.kind.as_str(), "n" | "B" | "C" | "A")
                || !union.contains(&document.header.partner)
            {
                continue;
            }
            for line in self.lines(document.id)? {
                if line.item.is_some_and(|id| coded.contains(&id))
                    || carried(&line.account, direction)
                {
                    sum += line.value;
                }
            }
        }
        lei(sum)
    }

    /// The declaration file. `nil` declares that there was nothing in the month.
    pub fn intrastat_xml(
        &self,
        company: &Company,
        month: Month,
        flow: Flow,
        nil: bool,
    ) -> Result<XmlFile> {
        let data = self.intrastat(month, flow)?;
        let typed = self.declaration_fields(flow.form(), &month.to_string())?;
        let get = |name: &str| data.config.get(name).map_or("", String::as_str).trim();
        let rows: Vec<&IntrastatRow> = data.rows.iter().filter(|r| !r.excluded).collect();
        let mut problems = Vec::new();
        let cui = digits(&company.tax_code);
        if cui.is_empty() || cui.len() > 10 {
            problems.push("Codul fiscal al societății nu este un CUI".to_owned());
        }
        for (name, label) in [
            ("contact_last", "numele"),
            ("contact_first", "prenumele"),
            ("contact_phone", "telefonul"),
        ] {
            if get(name).is_empty() {
                problems.push(format!("Completați {label} persoanei de contact"));
            }
        }
        let mut versions = Vec::new();
        for (field, element) in VERSION_FIELDS {
            let version = match get(field) {
                "" if field == "cn_version" => month.year().to_string(),
                text => text.to_owned(),
            };
            if version.is_empty() {
                problems.push(format!(
                    "Completați versiunea nomenclatorului {element} (Configurare)"
                ));
            }
            versions.push((element, version));
        }
        if nil && !rows.is_empty() {
            problems.push("Există operațiuni în lună, declarația nu poate fi nulă".to_owned());
        }
        if !nil && rows.is_empty() {
            problems.push("Nu există operațiuni. Alegeți declarația nulă".to_owned());
        }
        for row in &rows {
            let who = format!("{} {}", row.number, row.product);
            let mut require = |ok: bool, what: &str| {
                if !ok {
                    problems.push(format!("{who}: {what}"));
                }
            };
            require(row.nc_code.len() == 8, "completați codul NC, din 8 cifre");
            require(is_country(&row.origin), "completați țara de origine");
            require(
                flow == Flow::Dispatches || is_country(&row.consignment),
                "completați țara de expediere",
            );
            require(row.net_mass > 0, "completați masa netă");
            require(
                row.invoice_value > 0,
                "valoarea facturată este mai mare ca zero",
            );
            require(!row.nature_a.is_empty(), "completați natura tranzacției A");
            require(
                row.nature_b.is_empty() || row.nature_b.starts_with(&row.nature_a),
                "natura tranzacției B nu este din grupa celei A",
            );
            require(!row.terms.is_empty(), "completați termenii de livrare");
            require(!row.mode.is_empty(), "completați modul de transport");
            require(
                row.supplementary_unit.is_empty() == (row.supplementary_quantity == 0),
                "unitatea suplimentară și numărul de unități merg împreună",
            );
            require(
                flow == Flow::Arrivals || !digits(&row.partner_tax_code).is_empty(),
                "completați codul de TVA al clientului",
            );
        }
        // Another company may file the declaration (`declarant terț`).
        let third_party = get("dtp") == "1";
        // The list of localities knows the county of each.
        let county_code = match get("dtp_county") {
            "" => get("dtp_locality")
                .parse()
                .ok()
                .and_then(locality_of)
                .and_then(|(code, _)| county(code))
                .map_or_else(String::new, |c| c.number.to_string()),
            typed => typed.to_owned(),
        };
        if third_party {
            for (value, label) in [
                (get("dtp_cui"), "codul fiscal"),
                (get("dtp_name"), "denumirea"),
                (get("dtp_street"), "strada"),
                (get("dtp_locality"), "localitatea"),
                (county_code.as_str(), "județul"),
            ] {
                if value.is_empty() {
                    problems.push(format!("Declarant terț: completați {label}"));
                }
            }
        }
        refuse_if(problems)?;

        // As the reference program, standard unless the extended one is chosen, which adds the statistical
        // value.
        let extended = get("generation") == "extended";
        let revised = typed.get("revised").is_some_and(|v| v == "1");
        let (kind, item) = match flow {
            Flow::Arrivals => ("Arrival", "InsArrivalItem"),
            Flow::Dispatches => ("Dispatch", "InsDispatchItem"),
        };
        let root = match (nil, revised) {
            (true, _) => format!("InsNill{kind}"),
            (false, true) => format!("InsRevised{kind}"),
            (false, false) => format!("InsNew{kind}"),
        };
        let mut w = Writer::new();
        w.open(
            &root,
            &[
                ("xmlns", "http://www.intrastat.ro/xml/InsSchema"),
                ("SchemaVersion", "1.0"),
            ],
        );
        w.start("InsCodeVersions");
        for (element, version) in &versions {
            w.leaf(element, version);
        }
        w.close();
        w.start("InsDeclarationHeader");
        w.leaf("VatNr", &format!("{cui:0>10}"));
        w.leaf("FirmName", company.name.trim());
        w.leaf("RefPeriod", &month.to_string());
        w.leaf(
            "CreateDt",
            &Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
        );
        w.start("ContactPerson");
        w.leaf("LastName", get("contact_last"));
        w.leaf("FirstName", get("contact_first"));
        w.optional("Email", get("contact_email"));
        w.leaf("Phone", get("contact_phone"));
        w.optional("Position", get("contact_position"));
        w.close();
        if third_party {
            w.start("DTPDetails");
            w.leaf("VatNr", &format!("{:0>10}", digits(get("dtp_cui"))));
            w.leaf("FirmName", get("dtp_name"));
            w.start("DTPAddress");
            w.leaf("Street", get("dtp_street"));
            w.optional("StreetNumber", get("dtp_number"));
            w.optional("Block", get("dtp_block"));
            w.optional("Stairs", get("dtp_stair"));
            w.optional("Apartment", get("dtp_apartment"));
            w.leaf("LocalityCode", get("dtp_locality"));
            w.leaf("CountyCode", &county_code);
            w.optional("PostalCode", get("dtp_postal"));
            w.close();
            w.close();
        }
        w.close();
        if !nil {
            for (index, row) in rows.iter().enumerate() {
                w.open(item, &[("OrderNr", (index + 1).to_string())]);
                w.leaf("Cn8Code", &row.nc_code);
                w.leaf("InvoiceValue", &row.invoice_value.to_string());
                if extended && row.statistical_value > 0 {
                    w.leaf("StatisticalValue", &row.statistical_value.to_string());
                }
                w.leaf("NetMass", &row.net_mass.to_string());
                w.leaf("NatureOfTransactionACode", &row.nature_a);
                w.optional("NatureOfTransactionBCode", &row.nature_b);
                w.leaf("DeliveryTermsCode", &row.terms);
                w.leaf("ModeOfTransportCode", &row.mode);
                w.leaf("CountryOfOrigin", &row.origin);
                if !row.supplementary_unit.is_empty() {
                    w.start("InsSupplUnitsInfo");
                    w.leaf("SupplUnitCode", &row.supplementary_unit);
                    w.leaf("QtyInSupplUnits", &row.supplementary_quantity.to_string());
                    w.close();
                }
                match flow {
                    Flow::Arrivals => w.leaf("CountryOfConsignment", &row.consignment),
                    Flow::Dispatches => {
                        w.leaf("CountryOfDestination", &row.partner_country);
                        w.leaf("PartnerCountryCode", &row.partner_country);
                        let code: String = row
                            .partner_tax_code
                            .chars()
                            .filter(char::is_ascii_alphanumeric)
                            .collect();
                        let code = code
                            .strip_prefix(&row.partner_country)
                            .unwrap_or(&code)
                            .to_owned();
                        w.leaf("PartnerVatNr", &code);
                    }
                }
                w.close();
            }
        }
        Ok(XmlFile {
            name: format!("Intrastat_{cui}_{}_{month}.xml", kind.to_lowercase()),
            xml: w.finish(),
        })
    }
}
