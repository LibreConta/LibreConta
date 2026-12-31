//! The operations of the public API. The list is a file, held against the routes of the program
//! by a test; the description is made from it and from the learned shapes.

use std::collections::HashMap;
use std::sync::LazyLock;

use axum::http::{Method, StatusCode};
use chrono::NaiveDate;
use libreconta_core::stand::Stand;
use serde_json::{Map, Value, json};

use super::Reply;
use super::answers::plain;
use super::shapes::Shapes;

const FILE: &str = include_str!("operations.tsv");
pub(super) static SHAPES: LazyLock<Shapes> =
    LazyLock::new(|| serde_json::from_str(include_str!("shapes.json")).unwrap_or_default());
pub(super) static TABLE: LazyLock<Table> = LazyLock::new(Table::read);

pub(crate) struct Operation {
    pub(super) method: Method,
    /// The address inside a company, with the names of its parameters.
    pub(super) path: &'static str,
    pub(super) group: &'static str,
    /// It changes nothing, whatever its method is.
    pub(super) read: bool,
    /// It does something beyond the books: a letter, a request to ANAF.
    pub(super) outside: bool,
    pub(super) personal: bool,
    /// A decision for the whole company or for money, which has no draft.
    pub(super) decides: bool,
    pub(super) ro: &'static str,
    pub(super) en: &'static str,
    /// The kind of its records in the history, for "changed since".
    pub(super) record: Option<&'static str>,
    /// What it changes, as the head of the file says.
    pub(super) changes: &'static str,
}

pub(super) struct Table(pub(super) Vec<Operation>);

/// Lists whose records have a history.
const RECORDS: [(&str, &str); 6] = [
    ("/documents", "document"),
    ("/entries", "entry"),
    ("/suppliers", "partner"),
    ("/customers", "partner"),
    ("/items", "item"),
    ("/stock-documents", "stock"),
];

/// What changes the books at once, without a draft that a person validates later.
const BOOKED: [&str; 14] = [
    "/entries",
    "/compounds",
    "/treasury",
    "/opening",
    "/closing",
    "/fx/register",
    "/fx/revaluation",
    "/imports",
    "/bank-import",
    "/pos/posting",
    "/recode",
    "/payment-links",
    "/instruments",
    "/dividends",
];

impl Operation {
    fn fits(&self, path: &str) -> bool {
        let (mut own, mut asked) = (self.path.split('/'), path.split('/'));
        loop {
            match (own.next(), asked.next()) {
                (None, None) => return true,
                (Some(o), Some(a)) if o == a || o.starts_with('{') && !a.is_empty() => {}
                _ => return false,
            }
        }
    }

    /// Nobody needs to look at it: it changes nothing, here or elsewhere.
    pub(super) fn only_reads(&self) -> bool {
        self.read && !self.outside
    }

    fn fixed(&self) -> usize {
        self.path.split('/').filter(|p| !p.starts_with('{')).count()
    }

    /// The values in the address, by the names of the parameters.
    pub(super) fn parameters(&self, path: &str) -> HashMap<String, String> {
        self.path
            .split('/')
            .zip(path.split('/'))
            .filter_map(|(own, value)| {
                let name = own.strip_prefix('{')?.strip_suffix('}')?;
                Some((name.to_owned(), value.to_owned()))
            })
            .collect()
    }

    /// The records that a request is about, as the books keep them, also those that it only names.
    pub(super) fn stands(&self, path: &str, body: &Value) -> Vec<Stand> {
        self.records(path, body, true)
    }

    /// Those that it changes.
    pub(super) fn touches(&self, path: &str, body: &Value) -> Vec<Stand> {
        self.records(path, body, false)
    }

    fn records(&self, path: &str, body: &Value, named: bool) -> Vec<Stand> {
        let path = path.split('?').next().unwrap_or_default();
        let parameters = self.parameters(path);
        let mut stands = Vec::new();
        for place in self.changes.split(' ').filter(|p| p.len() > 1) {
            let place = match place.strip_prefix('&') {
                Some(_) if !named => continue,
                Some(place) => place,
                None => place,
            };
            let (table, rest) = place.split_once('.').unwrap_or((place, ""));
            let (column, from) = rest.split_once('=').unwrap_or_default();
            let mut keys = Vec::new();
            if let Some(name) = from.strip_prefix('{').and_then(|f| f.strip_suffix('}')) {
                keys.extend(parameters.get(name).cloned());
            } else if let Some(fixed) = from.strip_prefix('\'') {
                keys.push(fixed.trim_end_matches('\'').to_owned());
            } else if from.is_empty() {
                keys.push(String::new());
            } else {
                named_in(body, from, &mut keys);
            }
            stands.extend(keys.into_iter().map(|key| Stand {
                table,
                column,
                key: one_way(column, &key),
            }));
        }
        stands
    }

    /// The one record that an address names with its last part, and that a body replaces.
    pub(super) fn replaces(&self, path: &str) -> Option<Stand> {
        let (_, from) = self.changes.split(' ').next()?.split_once('=')?;
        let own = self.method == Method::PUT && self.path.ends_with(&format!("/{from}"));
        own.then(|| self.stands(path, &Value::Null))
            .and_then(|all| {
                let [one] = <[Stand; 1]>::try_from(all).ok()?;
                Some(one)
            })
    }

    pub(super) fn booked(&self) -> bool {
        BOOKED
            .iter()
            .any(|b| self.path == *b || self.path.starts_with(&format!("{b}/")))
    }

    fn known(&self) -> Option<&'static super::shapes::Known> {
        SHAPES.get(&format!("{} {}", self.method, self.path))
    }

    /// Does it answer with a list, which then comes in pages?
    pub(super) fn is_list(&self) -> bool {
        self.method == Method::GET
            && self
                .known()
                .and_then(|k| k.given.as_ref())
                .is_some_and(|shape| shape.types.contains_key("array"))
    }

    /// A name for tools and for programs made from the description: `get_documents_id_lines`.
    pub(super) fn id(&self) -> String {
        let words: Vec<&str> = self
            .path
            .split(['/', '-', '{', '}'])
            .filter(|w| !w.is_empty())
            .collect();
        format!(
            "{}_{}",
            self.method.as_str().to_lowercase(),
            words.join("_")
        )
    }

    pub(super) fn takes(&self) -> Option<Value> {
        self.known()?.sent.as_ref().map(|s| s.schema(false))
    }

    pub(super) fn query(&self) -> Vec<(String, Value)> {
        let Some(known) = self.known() else {
            return Vec::new();
        };
        known
            .query
            .iter()
            .map(|(name, shape)| (name.clone(), shape.schema(false)))
            .collect()
    }
}

impl Table {
    fn read() -> Table {
        let lines = FILE
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty());
        Table(
            lines
                .filter_map(|line| {
                    let mut parts = line.split('\t');
                    let method = parts.next()?.parse().ok()?;
                    let path = parts.next()?;
                    let group = parts.next()?;
                    let marks: Vec<&str> = parts.next()?.split(',').collect();
                    Some(Operation {
                        read: marks.contains(&"read"),
                        outside: marks.contains(&"outside"),
                        personal: marks.contains(&"personal"),
                        decides: marks.contains(&"decides"),
                        record: RECORDS
                            .iter()
                            .find(|(list, _)| *list == path)
                            .map(|(_, what)| *what),
                        ro: parts.next()?,
                        en: parts.next()?,
                        changes: parts.next().unwrap_or("-"),
                        method,
                        path,
                        group,
                    })
                })
                .collect(),
        )
    }

    /// The operation behind an address. The one with the most fixed words is meant.
    pub(super) fn find(&self, method: &Method, path: &str) -> Result<&Operation, Reply> {
        let fits: Vec<&Operation> = self.0.iter().filter(|o| o.fits(path)).collect();
        let Some(most) = fits.iter().map(|o| o.fixed()).max() else {
            return Err(Reply::refused(
                StatusCode::NOT_FOUND,
                "not_found",
                "Această adresă nu face parte din API. Lista este la /api/v1/docs",
            ));
        };
        let found = fits
            .iter()
            .find(|o| o.fixed() == most && o.method == *method);
        found.copied().ok_or_else(|| {
            let known: Vec<&str> = fits
                .iter()
                .filter(|o| o.fixed() == most)
                .map(|o| o.method.as_str())
                .collect();
            Reply::refused(
                StatusCode::METHOD_NOT_ALLOWED,
                "method",
                &format!("La această adresă se poate folosi: {}", known.join(", ")),
            )
        })
    }
}

/// The values that a body has under this name, however deep.
fn named_in(body: &Value, name: &str, keys: &mut Vec<String>) {
    let mut keep = |value: &Value| match value {
        Value::String(text) => keys.push(text.clone()),
        Value::Number(number) => keys.push(number.to_string()),
        _ => {}
    };
    match body {
        Value::Object(fields) => {
            match fields.get(name) {
                Some(Value::Array(list)) => list.iter().for_each(&mut keep),
                Some(value) => keep(value),
                None => {}
            }
            fields.values().for_each(|v| named_in(v, name, keys));
        }
        Value::Array(list) => list.iter().for_each(|v| named_in(v, name, keys)),
        _ => {}
    }
}

/// A number or a day can be written in more than one way, and all of them mean the same record.
fn one_way(column: &str, key: &str) -> String {
    let key = key.trim();
    match column {
        "id" | "record" => key.parse::<i64>().map(|id| id.to_string()).ok(),
        "date" => key.parse::<NaiveDate>().map(|day| day.to_string()).ok(),
        _ => None,
    }
    .unwrap_or_else(|| key.to_owned())
}

/// Can this be a number, a code or a name in an address?
pub(super) fn is_part(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' '))
}

/// An address with each of its parts read once, so that what is checked and what is done speak
/// of the same record. Nothing when a part has a sign that no number and no code has.
pub(super) fn read_once(path: &str) -> Option<String> {
    let parts: Vec<String> = path
        .split('/')
        .map(|part| plain(&part.replace('+', "%2B")))
        .collect();
    parts.iter().all(|p| is_part(p)).then(|| parts.join("/"))
}

/// Only letters, figures and a few signs go into an address; the rest is written as `%XX`.
pub(super) fn coded(text: &str) -> String {
    text.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
        out
    })
}

fn parameter(name: &str, place: &str, schema: &Value, about: &str) -> Value {
    let mut parameter =
        json!({ "name": name, "in": place, "required": place == "path", "schema": schema });
    if !about.is_empty() {
        parameter["description"] = json!(about);
    }
    parameter
}

const GROUPS: [(&str, &str, &str); 11] = [
    (
        "documente",
        "Intrări, ieșiri și celelalte documente",
        "Purchases, sales and other documents",
    ),
    (
        "parteneri",
        "Furnizori, clienți, agenți, situații",
        "Suppliers, customers, agents, statements",
    ),
    (
        "articole",
        "Articole, prețuri, loturi, rețete",
        "Items, prices, lots, recipes",
    ),
    (
        "stocuri",
        "Gestiuni, mișcări și rapoarte de stoc",
        "Warehouses, stock moves and reports",
    ),
    (
        "contabilitate",
        "Plan de conturi, articole contabile, balanțe, închideri",
        "Accounts, entries, balances, closings",
    ),
    (
        "trezorerie",
        "Casă, bancă, valută, POS",
        "Cash, bank, foreign currency, POS",
    ),
    (
        "comenzi-contracte",
        "Comenzi și contracte",
        "Orders and contracts",
    ),
    (
        "efactura",
        "RO e-Factura și e-Transport",
        "RO e-Factura and e-Transport",
    ),
    (
        "declaratii",
        "TVA, SAF-T, bilanț și alte declarații",
        "VAT, SAF-T, statements and other returns",
    ),
    (
        "salarii",
        "Salariați, state de salarii, declarații personale",
        "Employees, payrolls, personal returns",
    ),
    ("liste", "Liste ajutătoare", "Helper lists"),
];

/// Shared by every description of an operation.
const ABOUT: &str = include_str!("about.md");

/// The description of the API in the form that other programs read.
pub(super) fn openapi() -> Value {
    let mut paths: Map<String, Value> = Map::new();
    paths.insert(
        "/companies".to_owned(),
        json!({ "get": {
            "operationId": "get_companies", "tags": ["liste"],
            "summary": "Societățile la care cheia are acces", "description": "The companies that the key may open.",
            "responses": { "200": { "description": "Lista", "content": { "application/json": { "schema": list(&json!({
                "type": "object", "required": ["code", "name", "tax_code", "blocked"],
                "properties": { "code": { "type": "string" }, "name": { "type": "string" }, "tax_code": { "type": "string" }, "blocked": { "type": "boolean" } },
            })) } } } },
        } }),
    );
    for operation in &TABLE.0 {
        let known = operation.known();
        let mut parameters = vec![parameter(
            "company",
            "path",
            &json!({ "type": "string", "examples": ["0001"] }),
            "Codul societății / The code of the company",
        )];
        for part in operation.path.split('/') {
            if let Some(name) = part.strip_prefix('{').and_then(|p| p.strip_suffix('}')) {
                parameters.push(parameter(name, "path", &json!({ "type": "string" }), ""));
            }
        }
        parameters.extend(
            operation
                .query()
                .iter()
                .map(|(name, schema)| parameter(name, "query", schema, "")),
        );
        if operation.is_list() {
            for name in ["limit", "offset", "sort"] {
                parameters.push(json!({ "$ref": format!("#/components/parameters/{name}") }));
            }
            if operation.record.is_some() {
                parameters.push(json!({ "$ref": "#/components/parameters/changed_since" }));
            }
        }
        if !operation.read {
            for name in ["Idempotency-Key", "Check-Only", "Confirmed"] {
                parameters.push(json!({ "$ref": format!("#/components/parameters/{name}") }));
            }
        }
        let good = if let Some(kind) = known.and_then(|k| k.gives.as_deref()) {
            let kind = kind.split(';').next().unwrap_or(kind);
            json!({ "description": "Fișierul", "content": { kind: { "schema": { "type": "string", "format": "binary" } } } })
        } else {
            let given = known.and_then(|k| k.given.as_ref()).map(|s| s.schema(true));
            let schema = match given {
                Some(schema) if operation.is_list() => list(&schema["items"]),
                Some(schema) => schema,
                None => json!({}),
            };
            json!({ "description": "Răspunsul", "content": { "application/json": { "schema": schema } } })
        };
        let mut described = json!({
            "operationId": operation.id(), "tags": [operation.group], "summary": operation.ro,
            "description": operation.en, "parameters": parameters,
            "responses": {
                "200": good,
                "409": { "$ref": "#/components/responses/Question" },
                "4XX": { "$ref": "#/components/responses/Refused" },
            },
        });
        if operation.read {
            described["responses"]
                .as_object_mut()
                .map(|r| r.remove("409"));
        }
        if let Some(schema) = operation
            .takes()
            .filter(|_| operation.method != Method::GET)
        {
            described["requestBody"] =
                json!({ "content": { "application/json": { "schema": schema } } });
        } else if let Some(kind) = known.and_then(|k| k.takes.as_deref()) {
            described["requestBody"] = json!({ "content": { kind: { "schema": { "type": "string", "format": "binary" } } } });
        }
        if operation.personal {
            described["x-personal-data"] = json!(true);
        }
        if operation.decides {
            described["x-decides"] = json!(true);
        }
        let place = format!("/companies/{{company}}{}", operation.path);
        let methods = paths.entry(place).or_insert_with(|| json!({}));
        methods[operation.method.as_str().to_lowercase()] = described;
    }
    json!({
        "openapi": "3.1.0",
        "info": { "title": "LibreConta", "version": "1", "description": ABOUT, "license": { "name": "AGPL-3.0-or-later", "identifier": "AGPL-3.0-or-later" } },
        "servers": [{ "url": "/api/v1" }],
        "security": [{ "key": [] }],
        "tags": GROUPS.map(|(name, ro, en)| json!({ "name": name, "description": format!("{ro} / {en}") })),
        "paths": paths,
        "components": {
            "securitySchemes": { "key": { "type": "http", "scheme": "bearer", "description": "Cheia făcută în Administrare, Acces API" } },
            "parameters": {
                "limit": parameter("limit", "query", &json!({ "type": "integer", "minimum": 1, "maximum": 1000, "default": 200 }), "Câte rânduri pe pagină / Rows of a page"),
                "offset": parameter("offset", "query", &json!({ "type": "integer", "minimum": 0, "default": 0 }), "De la al câtelea rând / From which row on"),
                "sort": parameter("sort", "query", &json!({ "type": "string", "examples": ["-date"] }), "Câmpul după care se ordonează; cu - descrescător / The field to sort by; - for descending. Orice alt câmp al rândului se filtrează cu where[câmp]=valoare / Any other field of a row is filtered with where[field]=value"),
                "changed_since": parameter("changed_since", "query", &json!({ "type": "string", "format": "date-time" }), "Numai ce s-a adăugat sau modificat de atunci, UTC / Only what was added or changed since, UTC"),
                "Idempotency-Key": parameter("Idempotency-Key", "header", &json!({ "type": "string", "maxLength": 200 }), "Un text ales de dumneavoastră. Aceeași cerere trimisă din nou cu același text se face o singură dată / The same request sent again with the same text is done once"),
                "Check-Only": parameter("Check-Only", "header", &json!({ "type": "boolean" }), "Se fac toate verificările și nu se salvează nimic / Runs every check and keeps nothing"),
                "Confirmed": parameter("Confirmed", "header", &json!({ "type": "string" }), "Cheile întrebărilor la care răspundeți da / The keys of the questions answered with yes"),
            },
            "responses": {
                "Question": { "description": "Programul întreabă ceva. Trimiteți din nou cu Confirmed: key / The program asks; send again with Confirmed: key", "content": { "application/json": { "schema": {
                    "type": "object", "required": ["question", "key"], "properties": { "question": { "type": "string" }, "key": { "type": "string" }, "yes": { "type": "boolean" } } } } } },
                "Refused": { "description": "Refuzat, cu motivul / Refused, with the reason", "content": { "application/json": { "schema": {
                    "type": "object", "required": ["error", "code"], "properties": { "error": { "type": "string" }, "code": { "type": "string" },
                        "fields": { "type": "array", "items": { "type": "object", "required": ["field", "error"], "properties": { "field": { "type": "string" }, "error": { "type": "string" } } } } } } } } },
            },
        },
    })
}

fn list(row: &Value) -> Value {
    json!({ "type": "object", "required": ["data", "total", "next_offset"], "properties": {
        "data": { "type": "array", "items": row }, "total": { "type": "integer" }, "next_offset": { "type": ["integer", "null"] } } })
}
