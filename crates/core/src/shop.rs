//! The online shops: the stock that goes to them, and their orders that come back as drafts
//! of sales through the import of invoices.
//!
//! Each client follows the public documents of its platform, read 27.12.2026:
//! - WooCommerce REST API v3, <https://woocommerce.github.io/woocommerce-rest-api-docs/>;
//! - PrestaShop webservice, <https://devdocs.prestashop-project.org/9/webservice/>;
//! - MerchantPro API v2, <https://docs.merchantpro.com/api/>;
//! - eMAG Marketplace API 4.5.2, <https://marketplace-api.emag.ro/api-doc>, with the field
//!   tables of its document 4.4.4.
//!
//! The requests go through [`Http`]. Every answer is hostile input. No error carries a
//! credential, a request or the body of an answer.
//!
//! An article is matched by its code: the SKU of WooCommerce and MerchantPro, the reference
//! of PrestaShop, the part number of eMAG.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};

use chrono::{Days, NaiveDate};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};

use crate::base64;
use crate::company::Company;
use crate::decimal::{Percent, Price, Quantity, divide};
use crate::fiscal::county;
use crate::import::{ImportKind, ImportOptions, ImportReport, Outcome, RowResult};
use crate::import_file::{Fields, FileData, Record};
use crate::ledger::{Actor, Ledger};
use crate::money::Money;
use crate::online_store::{Connection, Service};
use crate::spv::{Http, Method, Request, encoded};
use crate::xml::Writer;
use crate::{Error, Result};

const EMAG: &str = "https://marketplace-api.emag.ro/api-3";
/// The longest answer that is read.
const ANSWER: usize = 8 * 1024 * 1024;
/// All the answers of one run together: what they hold stays in the memory meanwhile.
const RUN: usize = 80 * 1024 * 1024;
/// Rows of one page, and the most pages of one list.
const PAGE: usize = 100;
const PAGES: usize = 200;
/// The most orders of one run.
pub const ORDERS: usize = 500;
/// The most days between the two dates of one run.
pub const DAYS: i64 = 366;
/// The codes that a report names.
const NAMED: usize = 100;

/* Stock */

#[derive(Debug, Clone, Serialize)]
pub struct StockLine {
    pub code: String,
    pub name: String,
    pub unit: String,
    pub barcode: String,
    /// In the chosen warehouses; never below zero.
    pub quantity: Quantity,
    /// The sale price without VAT of the article.
    pub price: Price,
    pub vat: Option<Percent>,
}

/// What a shop did with the stock.
#[derive(Debug, Default, Serialize)]
pub struct ExportReport {
    pub updated: usize,
    /// Articles that the shop does not have, and the first of their codes.
    pub missing: usize,
    pub missing_codes: Vec<String>,
    pub failed: Vec<String>,
}

impl ExportReport {
    fn not_there(&mut self, code: &str) {
        self.missing += 1;
        if self.missing_codes.len() < NAMED {
            self.missing_codes.push(code.to_owned());
        }
    }

    fn refused(&mut self, code: &str, why: &str) {
        if self.failed.len() < NAMED {
            self.failed.push(format!("{code}: {why}"));
        }
    }
}

/// Whole pieces, as the shops count them.
fn pieces(quantity: Quantity) -> i64 {
    quantity.units().max(0) / 1_000
}

impl Ledger {
    /// The articles that can be sold, with what the chosen warehouses hold of each; all
    /// quantity-value warehouses when none is chosen. An article without stock goes with
    /// zero, so that the shop stops selling it.
    pub fn shop_stock(&self, warehouses: &[i64]) -> Result<Vec<StockLine>> {
        let types = self.item_types()?;
        let mut held: HashMap<i64, i64> = HashMap::new();
        for level in self.current_stock()? {
            if warehouses.is_empty() || warehouses.contains(&level.warehouse) {
                *held.entry(level.item).or_default() += level.quantity.units();
            }
        }
        Ok(self
            .items()?
            .into_iter()
            .filter(|item| !item.blocked && !item.code.is_empty())
            .filter(|item| {
                types
                    .iter()
                    .any(|t| t.code == item.item_type && t.sellable && !t.unstocked)
            })
            .map(|item| StockLine {
                quantity: Quantity::from_units(held.get(&item.id).copied().unwrap_or(0).max(0)),
                price: item.price.unwrap_or_default(),
                vat: item.vat,
                code: item.code,
                name: item.name,
                unit: item.unit,
                barcode: item.barcode,
            })
            .collect())
    }
}

/// The stock as XML, LibreConta's own format: the reference program does not publish its format.
pub fn stock_xml(company: &Company, date: NaiveDate, lines: &[StockLine]) -> String {
    let mut w = Writer::new();
    let date = date.to_string();
    w.open(
        "Stocuri",
        &[
            ("versiune", "1"),
            ("data", date.as_str()),
            ("codFiscal", company.tax_code.as_str()),
        ],
    );
    for line in lines {
        w.start("Articol");
        w.leaf("Cod", &line.code);
        w.leaf("Denumire", &line.name);
        w.optional("UM", &line.unit);
        w.optional("CodBare", &line.barcode);
        w.leaf("Cantitate", &line.quantity.to_string());
        w.leaf("Pret", &line.price.to_string());
        if let Some(vat) = line.vat {
            w.leaf("TVA", &vat.to_string());
        }
        w.close();
    }
    w.finish()
}

/// Uploads the XML of the stock to the address that the Admin typed.
pub fn upload_stock_xml(connection: &Connection, http: &dyn Http, xml: String) -> Result<()> {
    let answer = http.send(Request {
        method: Method::Post,
        url: connection.address.clone(),
        headers: vec![("Content-Type", "application/xml".to_owned())],
        body: xml.into_bytes(),
        limit: ANSWER,
    })?;
    status(Service::Stockxml, answer.status)
}

/* The requests */

/// What the status of an answer means. The body is not shown: it can repeat the request.
fn status(service: Service, status: u16) -> Result<()> {
    let why = match status {
        200..=299 => return Ok(()),
        300..=399 => "redirecționează; scrieți adresa finală, programul nu urmează redirecționări",
        401 | 403 => "a refuzat accesul: verificați datele de conectare și drepturile lor",
        404 => "nu are această adresă: verificați adresa scrisă",
        429 => "a primit prea multe cereri; încercați mai târziu",
        500..=599 => "are o eroare internă; încercați mai târziu",
        _ => "a respins cererea",
    };
    Err(Error::Invalid(format!(
        "{}: serviciul {why} (cod {status})",
        service.title()
    )))
}

fn unreadable(service: Service) -> Error {
    Error::Invalid(format!("{}: răspunsul nu poate fi citit", service.title()))
}

struct Api<'a> {
    http: &'a dyn Http,
    service: Service,
    base: String,
    authorization: String,
    /// Bytes of the answers of this run.
    read: Cell<usize>,
}

impl<'a> Api<'a> {
    fn new(service: Service, connection: &Connection, http: &'a dyn Http) -> Result<Self> {
        let (user, secret) = (&connection.user, &connection.secret);
        let basic = match service {
            // PrestaShop takes the key as the user, with an empty password.
            Service::Prestashop => format!("{secret}:"),
            _ => format!("{user}:{secret}"),
        };
        let base = match service {
            Service::Emag => EMAG,
            Service::Woocommerce | Service::Prestashop | Service::Merchantpro => {
                connection.address.trim_end_matches('/')
            }
            _ => return Err(Error::Refused("Serviciul nu este un magazin")),
        };
        Ok(Api {
            http,
            service,
            base: base.to_owned(),
            authorization: format!("Basic {}", base64::encode(basic.as_bytes())),
            read: Cell::new(0),
        })
    }

    fn call(&self, method: Method, path: &str, body: Option<(&str, Vec<u8>)>) -> Result<Value> {
        let mut headers = vec![
            ("Authorization", self.authorization.clone()),
            ("Accept", "application/json".to_owned()),
        ];
        let mut content = Vec::new();
        if let Some((kind, bytes)) = body {
            headers.push(("Content-Type", kind.to_owned()));
            content = bytes;
        }
        let answer = self.http.send(Request {
            method,
            url: format!("{}{path}", self.base),
            headers,
            body: content,
            limit: ANSWER,
        })?;
        status(self.service, answer.status)?;
        if answer.body.len() > ANSWER {
            return Err(unreadable(self.service));
        }
        self.read
            .set(self.read.get().saturating_add(answer.body.len()));
        if self.read.get() > RUN {
            return Err(Error::Invalid(format!(
                "{}: magazinul trimite prea multe date într-o singură rulare",
                self.service.title()
            )));
        }
        // A change can answer with XML or with nothing.
        if method == Method::Patch && self.service == Service::Prestashop {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&answer.body).map_err(|_| unreadable(self.service))
    }

    fn get(&self, path: &str) -> Result<Value> {
        self.call(Method::Get, path, None)
    }

    fn send(&self, method: Method, path: &str, body: &Value) -> Result<Value> {
        let body = body.to_string().into_bytes();
        self.call(method, path, Some(("application/json", body)))
    }

    /// An answer of eMAG, which says of itself whether it is an error.
    fn emag(&self, path: &str, body: &Value) -> Result<Value> {
        let answer = self.send(Method::Post, path, body)?;
        match answer.get("isError").and_then(Value::as_bool) {
            Some(false) => Ok(answer),
            Some(true) => Err(Error::Invalid(
                "eMAG a respins cererea. Verificați utilizatorul API, drepturile lui și \
                 lista de adrese IP permise în contul eMAG"
                    .to_owned(),
            )),
            None => Err(unreadable(self.service)),
        }
    }
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// A value as text: without control characters and not too long. Some platforms give
/// numbers as text and some text as numbers.
pub(crate) fn text(value: &Value, key: &str) -> String {
    let found = match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    };
    found
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&ndash;", "-")
        .replace("&#8211;", "-")
        .chars()
        .filter(|c| !c.is_control())
        .take(300)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// A decimal of an answer in units of `places`, rounded half away from zero.
fn number(value: &Value, key: &str, places: u32) -> Option<i64> {
    let text = match value.get(key)? {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.as_str()),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let numeric = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || whole.len() > 12 || !numeric(whole) || !numeric(fraction) {
        return None;
    }
    let width = places as usize;
    let mut kept: String = fraction.chars().take(width).collect();
    while kept.len() < width {
        kept.push('0');
    }
    let mut units = whole.parse::<i64>().ok()?.checked_mul(10_i64.pow(places))?;
    units = units.checked_add(format!("0{kept}").parse().ok()?)?;
    if fraction.as_bytes().get(width).is_some_and(|d| *d >= b'5') {
        units = units.checked_add(1)?;
    }
    Some(if negative { -units } else { units })
}

pub(crate) fn money(value: &Value, key: &str) -> Option<Money> {
    let bani = number(value, key, 2)?;
    Money::from_bani(bani).limited().ok()
}

/// An amount that an order may leave out. One that it names must be usable.
fn money_or_zero(value: &Value, key: &str) -> Option<Money> {
    match value.get(key) {
        None | Some(Value::Null) => Some(Money::ZERO),
        Some(Value::String(text)) if text.trim().is_empty() => Some(Money::ZERO),
        _ => money(value, key),
    }
}

/// A VAT rate of an answer, from 0 to 100 %, in hundredths of a percent.
fn rate_of(units: i64) -> Option<Percent> {
    (0..=10_000)
        .contains(&units)
        .then(|| Percent::from_units(units))
}

/* The export of the stock */

/// Sends the stock to a shop: the quantity of each article that the shop has.
pub fn send_stock(
    service: Service,
    connection: &Connection,
    http: &dyn Http,
    lines: &[StockLine],
) -> Result<ExportReport> {
    let api = Api::new(service, connection, http)?;
    let mut report = ExportReport::default();
    match service {
        Service::Woocommerce => woo_stock(&api, lines, &mut report)?,
        Service::Prestashop => presta_stock(&api, lines, &mut report)?,
        Service::Merchantpro => merchantpro_stock(&api, lines, &mut report)?,
        Service::Emag => emag_stock(&api, lines, &mut report)?,
        _ => return Err(Error::Refused("Serviciul nu este un magazin")),
    }
    Ok(report)
}

fn woo_stock(api: &Api, lines: &[StockLine], report: &mut ExportReport) -> Result<()> {
    let mut ids: HashMap<String, i64> = HashMap::new();
    for page in 1..=PAGES {
        let found = api.get(&format!(
            "/wp-json/wc/v3/products?per_page={PAGE}&page={page}"
        ))?;
        let products = found.as_array().ok_or_else(|| unreadable(api.service))?;
        for product in products {
            let sku = text(product, "sku");
            if let Some(id) = product.get("id").and_then(Value::as_i64)
                && !sku.is_empty()
            {
                ids.insert(sku, id);
            }
        }
        if products.len() < PAGE {
            break;
        }
    }
    let mut updates = Vec::new();
    for line in lines {
        match ids.get(&line.code) {
            Some(id) => updates.push((
                line.code.clone(),
                json!({ "id": id, "manage_stock": true, "stock_quantity": pieces(line.quantity) }),
            )),
            None => report.not_there(&line.code),
        }
    }
    for batch in updates.chunks(PAGE) {
        let body: Vec<&Value> = batch.iter().map(|(_, v)| v).collect();
        let answer = api.send(
            Method::Post,
            "/wp-json/wc/v3/products/batch",
            &json!({ "update": body }),
        )?;
        let done = list(&answer, "update");
        for (at, (code, _)) in batch.iter().enumerate() {
            match done.get(at) {
                Some(row) if row.get("error").is_none() => report.updated += 1,
                _ => report.refused(code, "refuzat de magazin"),
            }
        }
    }
    Ok(())
}

/// Every row of a list of PrestaShop. An empty list comes as `[]`, a filled one as an
/// object with the name of the resource.
fn presta_list(api: &Api, resource: &str, fields: &str) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for page in 0..PAGES {
        let found = api.get(&format!(
            "/api/{resource}?output_format=JSON&display={}&limit={},{PAGE}",
            encoded(fields),
            page * PAGE
        ))?;
        let part = match &found {
            Value::Array(empty) if empty.is_empty() => &[][..],
            _ => found
                .get(resource)
                .and_then(Value::as_array)
                .ok_or_else(|| unreadable(api.service))?
                .as_slice(),
        };
        rows.extend_from_slice(part);
        if part.len() < PAGE {
            break;
        }
    }
    Ok(rows)
}

fn presta_stock(api: &Api, lines: &[StockLine], report: &mut ExportReport) -> Result<()> {
    let products: HashMap<String, String> = presta_list(api, "products", "[id,reference]")?
        .iter()
        .map(|p| (text(p, "reference"), text(p, "id")))
        .filter(|(reference, _)| !reference.is_empty())
        .collect();
    // The stock of a product without combinations has the attribute 0.
    let stocks: HashMap<String, String> = presta_list(
        api,
        "stock_availables",
        "[id,id_product,id_product_attribute]",
    )?
    .iter()
    .filter(|s| text(s, "id_product_attribute") == "0")
    .map(|s| (text(s, "id_product"), text(s, "id")))
    .collect();
    for line in lines {
        let stock = products
            .get(&line.code)
            .and_then(|product| stocks.get(product))
            // The id goes into the address.
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
        let Some(id) = stock else {
            report.not_there(&line.code);
            continue;
        };
        let mut w = Writer::new();
        w.start("prestashop");
        w.start("stock_available");
        w.leaf("id", id);
        w.leaf("quantity", &pieces(line.quantity).to_string());
        w.close();
        w.close();
        api.call(
            Method::Patch,
            &format!("/api/stock_availables/{id}"),
            Some(("text/xml", w.finish().into_bytes())),
        )?;
        report.updated += 1;
    }
    Ok(())
}

fn merchantpro_stock(api: &Api, lines: &[StockLine], report: &mut ExportReport) -> Result<()> {
    // The document allows 20 records in a batch.
    for batch in lines.chunks(20) {
        let data: Vec<Value> = batch
            .iter()
            .map(|l| json!({ "sku": l.code, "stock": pieces(l.quantity) }))
            .collect();
        let answer = api.send(
            Method::Patch,
            "/api/v2/inventory/stock/batch",
            &json!({ "data": data }),
        )?;
        let done: HashMap<String, bool> = list(&answer, "data")
            .iter()
            .map(|row| {
                let ok = row.get("success").and_then(Value::as_bool) == Some(true);
                (text(row, "sku"), ok)
            })
            .collect();
        for line in batch {
            match done.get(&line.code) {
                Some(true) => report.updated += 1,
                _ => report.not_there(&line.code),
            }
        }
    }
    Ok(())
}

/// eMAG strips spaces, commas and semicolons from a part number.
fn part_number(code: &str) -> String {
    code.chars()
        .filter(|c| !matches!(c, ' ' | ',' | ';'))
        .collect()
}

fn emag_stock(api: &Api, lines: &[StockLine], report: &mut ExportReport) -> Result<()> {
    let mut offers: HashMap<String, i64> = HashMap::new();
    for page in 1..=PAGES {
        let found = api.emag(
            "/product_offer/read",
            &json!({ "currentPage": page, "itemsPerPage": PAGE }),
        )?;
        let results = list(&found, "results");
        for offer in results {
            if let Some(id) = number(offer, "id", 0) {
                offers.insert(text(offer, "part_number"), id);
            }
        }
        if results.len() < PAGE {
            break;
        }
    }
    for line in lines {
        let Some(id) = offers.get(&part_number(&line.code)) else {
            report.not_there(&line.code);
            continue;
        };
        let body = json!({ "data": { "stock": [
            { "warehouse_id": 1, "value": pieces(line.quantity).min(65_535) }
        ] } });
        let answer = api.send(Method::Patch, &format!("/offer_stock/{id}"), &body)?;
        if answer.get("isError").and_then(Value::as_bool) == Some(true) {
            report.refused(&line.code, "refuzat de eMAG");
        } else {
            report.updated += 1;
        }
    }
    Ok(())
}

/* The orders */

/// The buyer of an order.
#[derive(Debug, Clone, Default)]
pub struct Buyer {
    pub name: String,
    pub tax_code: String,
    pub registration: String,
    /// Two letters, or empty.
    pub country: String,
    pub county: String,
    pub city: String,
    pub address: String,
    pub email: String,
    pub phone: String,
}

#[derive(Debug, Clone)]
pub struct OrderLine {
    pub code: String,
    pub name: String,
    pub quantity: Quantity,
    /// Without VAT, after the discounts of the line.
    pub value: Money,
    pub vat: Money,
    pub rate: Option<Percent>,
}

#[derive(Debug, Clone)]
pub struct Order {
    /// The number of the order in the shop.
    pub id: String,
    /// The number of the invoice that the shop made, when it says one.
    pub invoice: String,
    pub date: NaiveDate,
    pub currency: String,
    /// With VAT, when the shop says it.
    pub total: Option<Money>,
    pub buyer: Buyer,
    pub lines: Vec<OrderLine>,
    pub notes: Vec<String>,
}

/// The percent that a VAT is of a value, to a whole percent.
fn percent_of(vat: Money, value: Money) -> Option<Percent> {
    if value.is_zero() {
        return None;
    }
    let (sign, value) = if value.is_negative() {
        (-1, -i128::from(value.bani()))
    } else {
        (1, i128::from(value.bani()))
    };
    let whole = divide(sign * i128::from(vat.bani()) * 100, value);
    i64::try_from(whole)
        .ok()
        .filter(|p| (0..=100).contains(p))
        .map(|p| Percent::from_units(p * 100))
}

/// A line of an amount that the shop gives with VAT, such as a fee of delivery.
fn gross_line(name: &str, gross: Money, rate: Percent) -> Result<OrderLine> {
    let value = gross.scaled(10_000, 10_000 + rate.units())?;
    Ok(OrderLine {
        code: String::new(),
        name: name.to_owned(),
        quantity: Quantity::from_units(1_000),
        value,
        vat: gross - value,
        rate: Some(rate),
    })
}

fn line(code: String, name: String, quantity: Quantity, value: Money, vat: Money) -> OrderLine {
    OrderLine {
        rate: percent_of(vat, value),
        code,
        name,
        quantity,
        value,
        vat,
    }
}

const ONE: Quantity = Quantity::from_units(1_000);

fn day_of(value: &Value, key: &str) -> Option<NaiveDate> {
    text(value, key).get(..10)?.parse().ok()
}

fn country_of(name: &str) -> String {
    let name = name.trim();
    if name.len() == 2 && name.bytes().all(|b| b.is_ascii_alphabetic()) {
        return name.to_ascii_uppercase();
    }
    match name.to_lowercase().as_str() {
        "romania" | "românia" => "RO",
        "bulgaria" => "BG",
        "hungary" | "ungaria" => "HU",
        _ => "",
    }
    .to_owned()
}

fn joined(parts: &[String], between: &str) -> String {
    let parts: Vec<&str> = parts
        .iter()
        .map(String::as_str)
        .filter(|p| !p.is_empty())
        .collect();
    parts.join(between)
}

fn woo_order(order: &Value) -> Option<Order> {
    let empty = Value::Null;
    let billing = order.get("billing").unwrap_or(&empty);
    let person = joined(
        &[text(billing, "first_name"), text(billing, "last_name")],
        " ",
    );
    let company = text(billing, "company");
    let mut lines = Vec::new();
    for (key, code_key, name_key) in [
        ("line_items", "sku", "name"),
        ("shipping_lines", "", "method_title"),
        ("fee_lines", "", "name"),
    ] {
        for row in list(order, key) {
            let value = money(row, "total")?;
            let vat = money(row, "total_tax")?;
            if value.is_zero() && vat.is_zero() {
                continue;
            }
            let quantity = if key == "line_items" {
                Quantity::from_units(number(row, "quantity", 3)?)
            } else {
                ONE
            };
            let code = if code_key.is_empty() {
                String::new()
            } else {
                text(row, code_key)
            };
            lines.push(line(code, text(row, name_key), quantity, value, vat));
        }
    }
    let mut notes = Vec::new();
    if !list(order, "refunds").is_empty() {
        notes.push("Comanda are rambursări în magazin: verificați.".to_owned());
    }
    Some(Order {
        id: text(order, "id"),
        invoice: String::new(),
        date: day_of(order, "date_created")?,
        currency: text(order, "currency"),
        total: money(order, "total"),
        buyer: Buyer {
            name: if company.is_empty() { person } else { company },
            country: country_of(&text(billing, "country")),
            county: text(billing, "state"),
            city: text(billing, "city"),
            address: joined(
                &[text(billing, "address_1"), text(billing, "address_2")],
                ", ",
            ),
            email: text(billing, "email"),
            phone: text(billing, "phone"),
            ..Buyer::default()
        },
        lines,
        notes,
    })
}

/// A row of a shop that the program cannot turn into an order.
fn odd(service: Service, id: &str) -> Error {
    Error::Invalid(format!(
        "{}: comanda {id} nu poate fi citită",
        service.title()
    ))
}

fn push(orders: &mut Vec<Order>, order: Order) -> Result<()> {
    if orders.len() == ORDERS {
        return Err(Error::Invalid(format!(
            "Sunt mai mult de {ORDERS} comenzi în perioadă. Alegeți o perioadă mai scurtă"
        )));
    }
    orders.push(order);
    Ok(())
}

fn woo_orders(api: &Api, from: NaiveDate, to: NaiveDate) -> Result<Vec<Order>> {
    let mut orders = Vec::new();
    for page in 1..=PAGES {
        let found = api.get(&format!(
            "/wp-json/wc/v3/orders?status={}&after={}&before={}&orderby=date&order=asc\
             &per_page={PAGE}&page={page}",
            encoded("processing,completed"),
            encoded(&format!("{from}T00:00:00")),
            encoded(&format!("{to}T23:59:59")),
        ))?;
        let rows = found.as_array().ok_or_else(|| unreadable(api.service))?;
        for row in rows {
            let order = woo_order(row).ok_or_else(|| odd(api.service, &text(row, "id")))?;
            push(&mut orders, order)?;
        }
        if rows.len() < PAGE {
            break;
        }
    }
    Ok(orders)
}

/// One record of PrestaShop by its id, kept for the next order.
fn presta_record(
    api: &Api,
    kept: &mut HashMap<(String, String), Value>,
    resource: &str,
    single: &str,
    id: &str,
) -> Result<Value> {
    if id.is_empty() || id == "0" || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(Value::Null);
    }
    let key = (resource.to_owned(), id.to_owned());
    if let Some(found) = kept.get(&key) {
        return Ok(found.clone());
    }
    let found = api.get(&format!("/api/{resource}/{id}?output_format=JSON"))?;
    let record = found
        .get(single)
        .cloned()
        .ok_or_else(|| unreadable(api.service))?;
    kept.insert(key, record.clone());
    Ok(record)
}

fn presta_order(
    api: &Api,
    kept: &mut HashMap<(String, String), Value>,
    order: &Value,
) -> Result<Order> {
    let id = text(order, "id");
    let bad = || odd(api.service, &id);
    let address = presta_record(
        api,
        kept,
        "addresses",
        "address",
        &text(order, "id_address_invoice"),
    )?;
    let currency = presta_record(
        api,
        kept,
        "currencies",
        "currency",
        &text(order, "id_currency"),
    )?;
    let country = presta_record(
        api,
        kept,
        "countries",
        "country",
        &text(&address, "id_country"),
    )?;
    let rows = order
        .get("associations")
        .map_or(&[][..], |a| list(a, "order_rows"));
    let mut lines = Vec::new();
    for row in rows {
        let quantity = Quantity::from_units(number(row, "product_quantity", 3).ok_or_else(bad)?);
        let without = number(row, "unit_price_tax_excl", 6).ok_or_else(bad)?;
        let with = number(row, "unit_price_tax_incl", 6).ok_or_else(bad)?;
        // Millionths of a leu times thousandths of a piece, to bani.
        let total = |unit: i64| {
            let bani = divide(i128::from(unit) * i128::from(quantity.units()), 10_000_000);
            let bani = i64::try_from(bani).map_err(|_| bad())?;
            Money::from_bani(bani).limited().map_err(|_| bad())
        };
        let value = total(without)?;
        lines.push(line(
            text(row, "product_reference"),
            text(row, "product_name"),
            quantity,
            value,
            total(with)? - value,
        ));
    }
    // Delivery, wrapping and the discount of the whole order.
    for (name, excl, incl, sign) in [
        (
            "Transport",
            "total_shipping_tax_excl",
            "total_shipping_tax_incl",
            1,
        ),
        (
            "Ambalare",
            "total_wrapping_tax_excl",
            "total_wrapping_tax_incl",
            1,
        ),
        (
            "Discount",
            "total_discounts_tax_excl",
            "total_discounts_tax_incl",
            -1,
        ),
    ] {
        let value = money_or_zero(order, excl).ok_or_else(bad)?;
        let gross = money_or_zero(order, incl).ok_or_else(bad)?;
        if gross.is_zero() {
            continue;
        }
        let (quantity, value, vat) = if sign < 0 {
            (Quantity::from_units(-1_000), -value, value - gross)
        } else {
            (ONE, value, gross - value)
        };
        lines.push(line(String::new(), name.to_owned(), quantity, value, vat));
    }
    let company = text(&address, "company");
    let person = joined(
        &[text(&address, "firstname"), text(&address, "lastname")],
        " ",
    );
    Ok(Order {
        invoice: String::new(),
        date: day_of(order, "date_add").ok_or_else(bad)?,
        currency: text(&currency, "iso_code"),
        total: money(order, "total_paid_tax_incl"),
        buyer: Buyer {
            name: if company.is_empty() { person } else { company },
            tax_code: text(&address, "vat_number"),
            country: country_of(&text(&country, "iso_code")),
            city: text(&address, "city"),
            address: joined(
                &[text(&address, "address1"), text(&address, "address2")],
                ", ",
            ),
            phone: joined(&[text(&address, "phone")], ""),
            ..Buyer::default()
        },
        lines,
        notes: Vec::new(),
        id,
    })
}

fn presta_orders(api: &Api, from: NaiveDate, to: NaiveDate) -> Result<Vec<Order>> {
    let mut orders = Vec::new();
    let mut kept = HashMap::new();
    for page in 0..PAGES {
        let found = api.get(&format!(
            "/api/orders?output_format=JSON&display=full&date=1&filter%5Bdate_add%5D={}\
             &sort={}&limit={},{PAGE}",
            encoded(&format!("[{from} 00:00:00,{to} 23:59:59]")),
            encoded("[date_add_ASC]"),
            page * PAGE
        ))?;
        let rows = match &found {
            Value::Array(empty) if empty.is_empty() => &[][..],
            _ => found
                .get("orders")
                .and_then(Value::as_array)
                .ok_or_else(|| unreadable(api.service))?
                .as_slice(),
        };
        for row in rows {
            // The usual states: 6 cancelled, 7 refunded, 8 payment error.
            if matches!(text(row, "current_state").as_str(), "6" | "7" | "8") {
                continue;
            }
            let order = presta_order(api, &mut kept, row)?;
            push(&mut orders, order)?;
        }
        if rows.len() < PAGE {
            break;
        }
    }
    Ok(orders)
}

fn merchantpro_order(order: &Value) -> Option<Order> {
    let company = text(order, "billing_type") == "company";
    let mut lines = Vec::new();
    let mut shipped = false;
    for row in list(order, "line_items") {
        let value = money(row, "line_subtotal_net")?;
        let vat = money_or_zero(row, "line_tax_amount")?;
        if value.is_zero() && vat.is_zero() {
            continue;
        }
        shipped |= text(row, "item_type") == "shipping";
        let mut quantity = Quantity::from_units(number(row, "quantity", 3).unwrap_or(1_000));
        // A discount takes away, so its quantity is negative and its price is not.
        if value.is_negative() && !quantity.is_negative() || quantity == Quantity::ZERO {
            quantity = Quantity::from_units(-quantity.units().max(1_000));
        }
        let mut made = line(
            text(row, "product_sku"),
            text(row, "product_name"),
            quantity,
            value,
            vat,
        );
        if let Some(rate) = number(row, "product_tax_percent", 2) {
            made.rate = Some(rate_of(rate)?);
        }
        lines.push(made);
    }
    let delivery = money_or_zero(order, "shipping_amount")?;
    if !shipped && !delivery.is_zero() {
        let rate = rate_of(number(order, "shipping_tax_percent", 2).unwrap_or(0))?;
        lines.push(gross_line("Transport", delivery, rate).ok()?);
    }
    let invoice = list(order, "invoices")
        .iter()
        .find(|i| i.get("cancelled").and_then(Value::as_bool) != Some(true));
    let number_of = invoice.map_or_else(String::new, |i| {
        format!("{}{}", text(i, "prefix"), text(i, "number"))
    });
    let date = invoice
        .and_then(|i| day_of(i, "date"))
        .or_else(|| day_of(order, "date_created"))?;
    Some(Order {
        id: text(order, "id"),
        invoice: number_of,
        date,
        currency: text(order, "currency"),
        total: money(order, "total_amount"),
        buyer: Buyer {
            name: if company {
                text(order, "billing_company_name")
            } else {
                text(order, "billing_name")
            },
            tax_code: if company {
                text(order, "billing_company_vat")
            } else {
                String::new()
            },
            registration: text(order, "billing_company_number"),
            country: country_of(&text(order, "billing_country_code")),
            county: text(order, "billing_state"),
            city: text(order, "billing_city"),
            address: text(order, "billing_address"),
            email: text(order, "customer_email"),
            phone: text(order, "billing_phone"),
        },
        lines,
        notes: Vec::new(),
    })
}

const MERCHANTPRO_FIELDS: &str = "id,date_created,currency,shipping_status,billing_type,\
    billing_name,billing_company_name,billing_company_vat,billing_company_number,\
    billing_address,billing_city,billing_state,billing_country_code,billing_phone,\
    customer_email,shipping_amount,shipping_tax_percent,total_amount,line_items,invoices";

fn merchantpro_orders(api: &Api, from: NaiveDate, to: NaiveDate) -> Result<Vec<Order>> {
    let mut orders = Vec::new();
    for page in 0..PAGES {
        let found = api.get(&format!(
            "/api/v2/orders?sort=date_created.desc&fields={}&start={}&limit={PAGE}",
            encoded(MERCHANTPRO_FIELDS),
            page * PAGE
        ))?;
        let rows = found
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| unreadable(api.service))?;
        let mut older = false;
        for row in rows {
            let created =
                day_of(row, "date_created").ok_or_else(|| odd(api.service, &text(row, "id")))?;
            older = created < from;
            let left_out = matches!(
                text(row, "shipping_status").as_str(),
                "temporary" | "cancelled" | "returned"
            );
            if created < from || created > to || left_out {
                continue;
            }
            let order = merchantpro_order(row).ok_or_else(|| odd(api.service, &text(row, "id")))?;
            push(&mut orders, order)?;
        }
        // The newest come first, so nothing after an older one is wanted.
        if older || rows.len() < PAGE {
            break;
        }
    }
    Ok(orders)
}

/// The rate of an eMAG line: a fraction such as `0.21`.
fn emag_rate(row: &Value) -> Option<Percent> {
    let units = number(row, "vat", 4)?;
    let percent = if units.abs() <= 10_000 {
        units
    } else {
        units / 100
    };
    (0..=10_000)
        .contains(&percent)
        .then(|| Percent::from_units(percent))
}

fn emag_order(order: &Value) -> Option<Order> {
    let empty = Value::Null;
    let buyer = order.get("customer").unwrap_or(&empty);
    let mut lines = Vec::new();
    let mut notes = Vec::new();
    let mut currency = String::new();
    for row in list(order, "products") {
        // Zero is a cancelled product.
        if text(row, "status") == "0" {
            continue;
        }
        let quantity = Quantity::from_units(number(row, "quantity", 3)?);
        let unit = Price::from_units(number(row, "sale_price", 4)?);
        let value = quantity.times(unit).ok()?;
        let rate = emag_rate(row);
        let vat = match rate {
            Some(rate) => value.scaled(rate.units(), 10_000).ok()?,
            None => Money::ZERO,
        };
        if rate.is_none() {
            notes.push("eMAG nu a trimis cota de TVA a unei linii: verificați.".to_owned());
        }
        currency = text(row, "currency");
        let code = text(row, "part_number");
        let name = text(row, "name");
        lines.push(OrderLine {
            name: if name.is_empty() { code.clone() } else { name },
            code,
            quantity,
            value,
            vat,
            rate,
        });
    }
    for voucher in list(order, "vouchers") {
        let value = money_or_zero(voucher, "sale_price")?;
        let vat = money_or_zero(voucher, "sale_price_vat")?;
        if value.is_zero() {
            continue;
        }
        let mut made = line(
            String::new(),
            joined(&["Voucher".to_owned(), text(voucher, "voucher_name")], " "),
            Quantity::from_units(-1_000),
            value,
            vat,
        );
        made.rate = emag_rate(voucher).or(made.rate);
        lines.push(made);
    }
    let delivery = money_or_zero(order, "shipping_tax")?;
    if !delivery.is_zero() {
        let rate = lines.iter().find_map(|l| l.rate).unwrap_or(Percent::ZERO);
        lines.push(gross_line("Transport", delivery, rate).ok()?);
        notes.push("Transportul eMAG este considerat cu TVA inclus: verificați.".to_owned());
    }
    let company = text(buyer, "legal_entity") == "1";
    let code = text(buyer, "code");
    let digits = !code.is_empty() && code.bytes().all(|b| b.is_ascii_digit());
    let first = |keys: &[&str]| {
        keys.iter()
            .map(|k| text(buyer, k))
            .find(|v| !v.is_empty())
            .unwrap_or_default()
    };
    Some(Order {
        id: text(order, "id"),
        invoice: String::new(),
        date: day_of(order, "date")?,
        currency: if currency.is_empty() {
            "RON".to_owned()
        } else {
            currency
        },
        total: None,
        buyer: Buyer {
            name: first(&["billing_name", "company", "name"]),
            tax_code: match () {
                // The code of a person can be a personal code; it is not taken.
                _ if !company => String::new(),
                _ if digits && text(buyer, "is_vat_payer") == "1" => format!("RO{code}"),
                _ => code.clone(),
            },
            registration: if company {
                text(buyer, "registration_number")
            } else {
                String::new()
            },
            country: country_of(&text(buyer, "billing_country")),
            county: text(buyer, "billing_suburb"),
            city: text(buyer, "billing_city"),
            address: text(buyer, "billing_street"),
            // The address of eMAG is not the buyer's.
            email: String::new(),
            phone: first(&["billing_phone", "phone_1"]),
        },
        lines,
        notes,
    })
}

fn emag_orders(api: &Api, from: NaiveDate, to: NaiveDate) -> Result<Vec<Order>> {
    let mut orders = Vec::new();
    let mut start = from;
    // The service takes at most one month between the two dates.
    while start <= to {
        let end = start
            .checked_add_days(Days::new(27))
            .map_or(to, |d| d.min(to));
        for page in 1..=PAGES {
            let found = api.emag(
                "/order/read",
                // 4 is finalized.
                &json!({
                    "status": 4,
                    "createdAfter": format!("{start} 00:00:00"),
                    "createdBefore": format!("{end} 23:59:59"),
                    "currentPage": page,
                    "itemsPerPage": PAGE,
                }),
            )?;
            let rows = list(&found, "results");
            for row in rows {
                let order = emag_order(row).ok_or_else(|| odd(api.service, &text(row, "id")))?;
                push(&mut orders, order)?;
            }
            if rows.len() < PAGE {
                break;
            }
        }
        match end.succ_opt() {
            Some(next) => start = next,
            None => break,
        }
    }
    Ok(orders)
}

/// The orders of the shop between two days.
pub fn fetch_orders(
    service: Service,
    connection: &Connection,
    http: &dyn Http,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<Order>> {
    if from > to || (to - from).num_days() > DAYS {
        return Err(Error::InvalidPeriod);
    }
    let api = Api::new(service, connection, http)?;
    match service {
        Service::Woocommerce => woo_orders(&api, from, to),
        Service::Prestashop => presta_orders(&api, from, to),
        Service::Merchantpro => merchantpro_orders(&api, from, to),
        Service::Emag => emag_orders(&api, from, to),
        _ => Err(Error::Refused("Serviciul nu este un magazin")),
    }
}

/* The drafts of sales */

/// How the orders become sales.
#[derive(Debug, Clone, Default)]
pub struct ShopImport {
    /// The warehouse of the lines with a stocked article.
    pub warehouse: Option<i64>,
    /// The program numbers the invoices, also when the shop gives a number.
    pub own_numbers: bool,
    /// The screens that the user may not add to.
    pub closed_screens: Vec<&'static str>,
}

const fn platform(service: Service) -> &'static str {
    match service {
        Service::Woocommerce => "woocommerce",
        Service::Prestashop => "prestashop",
        Service::Emag => "emag",
        Service::Merchantpro => "merchantpro",
        _ => "other",
    }
}

/// The letters before the number of an order, when it numbers the invoice.
const fn prefix(service: Service) -> &'static str {
    match service {
        Service::Woocommerce => "WC",
        Service::Prestashop => "PS",
        Service::Emag => "EM",
        _ => "MP",
    }
}

/// Where orders come from.
#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub title: &'a str,
    /// The letters before the number of an order, when it numbers the invoice.
    pub prefix: &'a str,
    pub platform: &'a str,
}

/// An order as a record of the import of invoices. `company` is its tax code and name.
pub(crate) fn record(
    source: Source<'_>,
    company: [&str; 2],
    order: &Order,
    own_numbers: bool,
) -> Record {
    let number_ = match () {
        _ if own_numbers => String::new(),
        _ if !order.invoice.is_empty() => order.invoice.clone(),
        _ => format!("{}{}", source.prefix, order.id),
    };
    let buyer = &order.buyer;
    let county = county(&buyer.county).map_or_else(|| buyer.county.clone(), |c| c.code.to_owned());
    let mut head = Fields::new();
    for (key, value) in [
        ("furnizorcif", company[0].to_owned()),
        ("furnizornume", company[1].to_owned()),
        ("clientnume", buyer.name.clone()),
        ("clientcif", buyer.tax_code.clone()),
        ("clientnrregcom", buyer.registration.clone()),
        ("clienttara", buyer.country.clone()),
        ("clientjudet", county),
        ("clientlocalitate", buyer.city.clone()),
        ("clientadresa", buyer.address.clone()),
        ("clientmail", buyer.email.clone()),
        ("clienttelefon", buyer.phone.clone()),
        ("facturanumar", number_),
        // Names the row of the report when the program numbers.
        ("numar", format!("{} {}", source.title, order.id)),
        ("facturadata", order.date.to_string()),
        ("facturamoneda", order.currency.clone()),
        (
            "facturainformatiisuplimentare",
            format!("Comandă {} {}", source.title, order.id),
        ),
        ("guidfactura", guid(source.platform, &order.id)),
    ] {
        head.insert(key.to_owned(), value);
    }
    let lines = order
        .lines
        .iter()
        .map(|line| {
            let mut fields = Fields::new();
            // Value by quantity: millionths over thousandths give ten thousandths.
            let price = divide(
                i128::from(line.value.bani()) * 100_000,
                i128::from(line.quantity.units().max(1).max(-line.quantity.units())),
            );
            let price = i64::try_from(price.abs()).map_or(Price::ZERO, Price::from_units);
            for (key, value) in [
                ("descriere", line.name.clone()),
                ("codarticolclient", line.code.clone()),
                ("cantitate", line.quantity.to_string()),
                ("pret", price.to_string()),
                ("valoare", line.value.to_string()),
                ("tva", line.vat.to_string()),
                (
                    "proctva",
                    line.rate.map_or_else(String::new, |r| r.to_string()),
                ),
            ] {
                fields.insert(key.to_owned(), value);
            }
            fields
        })
        .collect();
    Record {
        fields: head,
        lines,
    }
}

fn guid(platform: &str, id: &str) -> String {
    format!("shop:{platform}:{id}")
}

impl Ledger {
    /// Whether an order became a sale that is still in the books.
    fn order_taken(&self, service: Service, id: &str) -> Result<bool> {
        Ok(self
            .conn
            .prepare("SELECT 1 FROM shop_order WHERE platform = ?1 AND order_id = ?2")?
            .exists(params![platform(service), id])?)
    }

    /// Makes a draft sale of each order that has none yet, through the import of invoices:
    /// nothing is validated, and the import can be undone from "Import date".
    pub fn import_shop_orders(
        &mut self,
        actor: &Actor,
        company: &Company,
        service: Service,
        orders: &[Order],
        wanted: &ShopImport,
    ) -> Result<ImportReport> {
        let mut new: Vec<&Order> = Vec::new();
        let mut before = Vec::new();
        for order in orders {
            let repeated = new.iter().any(|o| o.id == order.id);
            if order.id.is_empty() || repeated || self.order_taken(service, &order.id)? {
                before.push(RowResult {
                    row: 0,
                    label: format!("{} {}", service.title(), order.id),
                    outcome: Outcome::Skipped,
                    message: "Comanda a fost preluată deja.".to_owned(),
                    candidates: Vec::new(),
                });
            } else {
                new.push(order);
            }
        }
        let mut report = if new.is_empty() {
            ImportReport {
                batch: None,
                rows: Vec::new(),
                notes: Vec::new(),
            }
        } else {
            let data = FileData {
                root: "facturi".to_owned(),
                columns: Vec::new(),
                records: new
                    .iter()
                    .map(|o| {
                        let source = Source {
                            title: service.title(),
                            prefix: prefix(service),
                            platform: platform(service),
                        };
                        let company = [company.tax_code.as_str(), company.name.as_str()];
                        record(source, company, o, wanted.own_numbers)
                    })
                    .collect(),
            };
            let options = ImportOptions {
                company_tax_code: company.tax_code.clone(),
                sale_account: "704".to_owned(),
                warehouse: wanted.warehouse,
                closed_screens: wanted.closed_screens.clone(),
                number_sales: true,
                mapping: BTreeMap::new(),
                ..ImportOptions::default()
            };
            let file = format!("comenzi {}", service.title());
            self.import(actor, ImportKind::Invoices, &file, &data, &options)?
        };
        for (row, order) in report.rows.iter_mut().zip(&new) {
            if row.outcome != Outcome::Added {
                continue;
            }
            let Some(document) = self.external("document", &guid(platform(service), &order.id))?
            else {
                continue;
            };
            let tx = self.write()?;
            tx.execute(
                "INSERT OR REPLACE INTO shop_order (platform, order_id, document)
                 VALUES (?1, ?2, ?3)",
                params![platform(service), order.id, document],
            )?;
            tx.commit()?;
            let saved = self.document(document)?;
            let mut notes = order.notes.clone();
            let lei: bool = self
                .conn
                .query_row(
                    "SELECT 1 FROM document_fx WHERE document = ?1",
                    [document],
                    |_| Ok(false),
                )
                .optional()?
                .unwrap_or(true);
            if let Some(total) = order.total.filter(|t| lei && *t != saved.total) {
                notes.push(format!(
                    "Totalul din magazin este {total}, iar al documentului {}: verificați.",
                    saved.total
                ));
            }
            if !notes.is_empty() {
                row.message = format!("{} {}", row.message, notes.join(" "));
            }
        }
        report.rows.extend(before);
        for (at, row) in report.rows.iter_mut().enumerate() {
            row.row = at + 1;
        }
        Ok(report)
    }
}
