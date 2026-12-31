//! What a program gets back: pages of the long lists, mistakes with their field, and the
//! personal data covered for a key without the right to them.

use std::cmp::Ordering;
use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::{Value, json};

use super::{Bytes, Client, Gateway, Reply, in_thread};

const USUAL: usize = 200;
const MOST: usize = 1000;

/// Which part of a list is asked for.
#[derive(Debug, Default)]
pub(super) struct Page {
    limit: Option<usize>,
    offset: usize,
    sort: Option<String>,
    wanted: Vec<(String, String)>,
    pub(super) since: Option<String>,
}

/// `%XX` and `+` of an address as text.
pub(super) fn plain(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|two| u8::from_str_radix(two, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(if bytes[at] == b'+' { b' ' } else { bytes[at] });
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A moment as the operation log writes it: UTC, up to the second.
fn moment(text: &str) -> Option<String> {
    let day = |t: &str| t.parse::<chrono::NaiveDate>().ok();
    if let Some(day) = day(text) {
        return Some(format!("{day}T00:00:00Z"));
    }
    let read = chrono::DateTime::parse_from_rfc3339(text).ok()?;
    let utc = read.with_timezone(&chrono::Utc);
    Some(utc.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

impl Page {
    pub(super) fn rows(offset: usize, limit: usize) -> Page {
        Page {
            limit: Some(limit),
            offset,
            ..Page::default()
        }
    }

    /// Takes the words of the pages out of an address and leaves the others for the program.
    pub(super) fn read(query: &str) -> Result<(Page, String), String> {
        let mut page = Page::default();
        let mut rest = Vec::new();
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            let (name, value) = (plain(name), plain(value));
            let number = || {
                value
                    .parse::<usize>()
                    .map_err(|_| format!("{name} este un număr întreg"))
            };
            match name.as_str() {
                "limit" => {
                    let limit = number()?;
                    if !(1..=MOST).contains(&limit) {
                        return Err(format!("limit este între 1 și {MOST}"));
                    }
                    page.limit = Some(limit);
                }
                "offset" => page.offset = number()?,
                "sort" => page.sort = Some(value),
                "changed_since" => {
                    page.since =
                        Some(moment(&value).ok_or(
                            "changed_since este un moment, de exemplu 2026-01-31T09:00:00Z",
                        )?);
                }
                _ => match name
                    .strip_prefix("where[")
                    .and_then(|n| n.strip_suffix(']'))
                {
                    Some(field) => page.wanted.push((field.to_owned(), value)),
                    None => rest.push(pair),
                },
            }
        }
        Ok((page, rest.join("&")))
    }
}

/// The value of a field, also inside another one: `partner.code`.
fn inside<'a>(row: &'a Value, field: &str) -> &'a Value {
    field.split('.').fold(row, |value, name| &value[name])
}

fn as_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn compare(a: &Value, b: &Value) -> Ordering {
    let number = |v: &Value| match v {
        Value::Number(n) => n.as_f64(),
        Value::String(text) => text.parse::<f64>().ok(),
        _ => None,
    };
    match (number(a), number(b)) {
        (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
        _ => as_text(a).cmp(&as_text(b)),
    }
}

/// One page of a list, with how many rows there are and where the next page starts.
pub(super) fn paged(list: Value, page: &Page) -> Reply {
    let Value::Array(mut rows) = list else {
        return Reply::json(StatusCode::OK, &list);
    };
    if let Some(missing) = page
        .wanted
        .iter()
        .map(|(field, _)| field)
        .chain(page.sort.as_ref())
        .map(|field| field.trim_start_matches('-'))
        .find(|field| !rows.is_empty() && rows.iter().all(|r| inside(r, field).is_null()))
    {
        // An empty list for a field with a mistake in its name would look like an answer.
        let known = rows[0]
            .as_object()
            .is_some_and(|o| o.contains_key(missing.split('.').next().unwrap_or_default()));
        if !known {
            return Reply::refused(
                StatusCode::BAD_REQUEST,
                "invalid",
                &format!("Rândurile listei nu au câmpul {missing}"),
            );
        }
    }
    rows.retain(|row| {
        page.wanted
            .iter()
            .all(|(field, value)| as_text(inside(row, field)) == *value)
    });
    if let Some(sort) = &page.sort {
        let (field, down) = sort
            .strip_prefix('-')
            .map_or((sort.as_str(), false), |field| (field, true));
        rows.sort_by(|a, b| {
            let order = compare(inside(a, field), inside(b, field));
            if down { order.reverse() } else { order }
        });
    }
    let total = rows.len();
    let limit = page.limit.unwrap_or(USUAL);
    let end = page.offset.saturating_add(limit);
    let data: Vec<Value> = rows.into_iter().skip(page.offset).take(limit).collect();
    let next = (end < total).then_some(end);
    Reply::json(
        StatusCode::OK,
        &json!({ "data": data, "total": total, "next_offset": next }),
    )
}

/// The page of an answer of the program, when it is a list. `changed` keeps only those records.
pub(super) fn page_of(reply: Reply, page: &Page, changed: Option<&[i64]>) -> Reply {
    if !reply.status.is_success() || !reply.is_json() || reply.body.first() != Some(&b'[') {
        return reply;
    }
    let mut list = reply.value();
    if let (Some(changed), Value::Array(rows)) = (changed, &mut list) {
        rows.retain(|row| row["id"].as_i64().is_some_and(|id| changed.contains(&id)));
    }
    paged(list, page)
}

/// The words of the screens for a field, and its names in the requests.
const FIELDS: [(&str, &[&str]); 17] = [
    ("Cantitate", &["quantity"]),
    ("Preț vânzare", &["sale_price", "price"]),
    ("Preț", &["price", "unit_price"]),
    ("Sum", &["amount", "value", "total"]),
    ("Valoare", &["value", "amount"]),
    ("Curs", &["rate"]),
    ("Scaden", &["due"]),
    ("Data", &["date"]),
    ("Denumire", &["name"]),
    ("Cod fiscal", &["tax_code"]),
    ("Codul fiscal", &["tax_code"]),
    ("Cont", &["account", "debit", "credit"]),
    ("Gestiune", &["warehouse"]),
    ("Articol", &["item"]),
    ("Terț", &["partner"]),
    ("Nr. doc", &["number", "document"]),
    ("Discount", &["discount"]),
];

/// The places of the values for which `fits` says yes, as `lines[0].account`.
fn places(value: &Value, at: &str, fits: &dyn Fn(&str, &Value) -> bool, out: &mut Vec<String>) {
    match value {
        Value::Object(object) => {
            for (name, value) in object {
                let place = if at.is_empty() {
                    name.clone()
                } else {
                    format!("{at}.{name}")
                };
                if fits(name, value) {
                    out.push(place.clone());
                }
                places(value, &place, fits, out);
            }
        }
        Value::Array(list) => {
            for (index, value) in list.iter().enumerate() {
                places(value, &format!("{at}[{index}]"), fits, out);
            }
        }
        _ => {}
    }
}

/// Which field of the request the message speaks of, as far as it can be told.
fn field_of(text: &str, sent: &Value) -> Option<String> {
    let one = |found: Vec<String>| (found.len() == 1).then(|| found[0].clone());
    if let Some(name) = text.strip_prefix("Lipsește câmpul ") {
        return Some(name.to_owned());
    }
    let named = |names: &[&str]| {
        names.iter().find_map(|name| {
            let mut found = Vec::new();
            places(sent, "", &|n, _| n == *name, &mut found);
            found.into_iter().next().or_else(|| {
                // Nothing was sent for it, and that is the mistake.
                text.contains("lipsește").then(|| (*name).to_owned())
            })
        })
    };
    let quoted: Vec<&str> = text
        .split('„')
        .skip(1)
        .filter_map(|t| t.split('”').next())
        .collect();
    for quote in &quoted {
        if let Some((_, names)) = FIELDS.iter().find(|(label, _)| quote.starts_with(label)) {
            return named(names);
        }
        let mut found = Vec::new();
        places(sent, "", &|_, v| as_text(v) == *quote, &mut found);
        if let Some(place) = one(found) {
            return Some(place);
        }
    }
    // A value of the request that stands in the message: an account, a code, a date.
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ':' | '(' | ')'))
        .map(|w| w.trim_end_matches('.'))
        .filter(|w| w.len() >= 3 && w.chars().any(|c| c.is_ascii_digit()))
        .collect();
    for word in words {
        let mut found = Vec::new();
        places(
            sent,
            "",
            &|_, v| !v.is_object() && !v.is_array() && as_text(v) == word,
            &mut found,
        );
        if let Some(place) = one(found) {
            return Some(place);
        }
    }
    None
}

/// A refusal of the program in the form of the API: the words of the screens, a code for the
/// machine, and the field when it is known.
pub(super) fn explained(reply: &Reply, sent: &Value, path: &str) -> Reply {
    let value = reply.value();
    if value.get("question").is_some() {
        let mut value = value;
        value["error"] = value["question"].clone();
        value["code"] = json!("question");
        return Reply::json(reply.status, &value);
    }
    let text = value["error"].as_str().map_or_else(
        || match reply.status {
            StatusCode::UNSUPPORTED_MEDIA_TYPE => {
                "Trimiteți Content-Type: application/json, sau application/octet-stream pentru un fișier".to_owned()
            }
            StatusCode::BAD_REQUEST => format!("Adresa {path} are un parametru greșit sau lipsă"),
            StatusCode::PAYLOAD_TOO_LARGE => "Fișierul este prea mare".to_owned(),
            other => format!("Refuzat ({})", other.as_u16()),
        },
        str::to_owned,
    );
    let code = match reply.status.as_u16() {
        400 | 415 | 422 => "invalid",
        403 => "forbidden",
        404 => "not_found",
        409 => "conflict",
        413 => "too_large",
        _ => "internal",
    };
    let place = value["field"]
        .as_str()
        .filter(|f| !f.is_empty() && *f != ".")
        .map(str::to_owned)
        .or_else(|| field_of(&text, sent));
    let Some(place) = place else {
        return Reply::json(reply.status, &json!({ "error": text, "code": code }));
    };
    // What a field names does not exist: the address itself is right.
    let (status, code) = if reply.status == StatusCode::NOT_FOUND {
        (StatusCode::UNPROCESSABLE_ENTITY, "invalid")
    } else {
        (reply.status, code)
    };
    let fields = json!([{ "field": place, "error": text }]);
    Reply::json(
        status,
        &json!({ "error": text, "code": code, "fields": fields }),
    )
}

const COVERED: &str = "[ascuns]";

/// Would a key without the right to personal data see this field covered?
pub(super) fn is_covered(name: &str, text: &str) -> bool {
    cover(&mut json!({ name: text }))
}

/// Refuses a request that brings back what stood in the place of a value: it would be kept as
/// the value itself.
pub(super) fn cover_sent_back(body: &[u8]) -> Option<Reply> {
    let mut found = Vec::new();
    match serde_json::from_slice::<Value>(body) {
        Ok(sent) => {
            let fits = |_: &str, v: &Value| v.as_str().is_some_and(|t| t.contains(COVERED));
            places(&sent, "", &fits, &mut found);
            if found.is_empty() && !sent.to_string().contains(COVERED) {
                return None;
            }
        }
        Err(_) if String::from_utf8_lossy(body).contains(COVERED) => {}
        Err(_) => return None,
    }
    let refused = |what: &str| {
        format!(
            "{what} are „{COVERED}” în locul unei date pe care cheia nu o vede. Lăsați câmpul afară din cerere: ce este în program rămâne neschimbat"
        )
    };
    let Some(place) = found.first() else {
        let text = refused("Cererea");
        return Some(Reply::refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid",
            &text,
        ));
    };
    let text = refused(&format!("Câmpul {place}"));
    let fields: Vec<Value> = found
        .iter()
        .map(|place| json!({ "field": place, "error": refused(&format!("Câmpul {place}")) }))
        .collect();
    Some(Reply::json(
        StatusCode::UNPROCESSABLE_ENTITY,
        &json!({ "error": text, "code": "invalid", "fields": fields }),
    ))
}

/// Is it a personal numeric code, with its check figure?
fn personal_code(text: &str) -> bool {
    const WEIGHTS: [u32; 12] = [2, 7, 9, 1, 4, 6, 3, 5, 8, 2, 7, 9];
    let figures: Vec<u32> = text.chars().filter_map(|c| c.to_digit(10)).collect();
    if figures.len() != 13 || text.len() != 13 || figures[0] == 0 {
        return false;
    }
    let sum: u32 = figures.iter().zip(WEIGHTS).map(|(f, w)| f * w).sum();
    let check = if sum % 11 == 10 { 1 } else { sum % 11 };
    check == figures[12]
}

fn bank_account(text: &str) -> bool {
    let bytes = text.as_bytes();
    (15..=34).contains(&bytes.len())
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..4].iter().all(u8::is_ascii_digit)
        && bytes[4..].iter().all(u8::is_ascii_alphanumeric)
        && bytes[4..].iter().any(u8::is_ascii_digit)
}

/// Covers the personal codes and the bank accounts inside a text.
fn cover_text(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    let mut word = String::new();
    let mut end = |word: &mut String, out: &mut String| {
        if personal_code(word) || bank_account(word) {
            out.push_str(COVERED);
            changed = true;
        } else {
            out.push_str(word);
        }
        word.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            word.push(c);
        } else {
            end(&mut word, &mut out);
            out.push(c);
        }
    }
    end(&mut word, &mut out);
    // An account is often written in groups of four.
    let close: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if !changed && close.len() != text.len() && bank_account(&close) {
        return Some(COVERED.to_owned());
    }
    changed.then_some(out)
}

const SECRET: [&str; 12] = [
    "cnp",
    "iban",
    "salary",
    "salariu",
    "wage",
    "gross",
    "net_pay",
    "id_number",
    "id_series",
    "personal_code",
    "identity",
    "bank_account",
];

/// Covers what is personal, and says whether there was anything.
fn cover(value: &mut Value) -> bool {
    match value {
        Value::Object(object) => {
            let mut any = false;
            for (name, value) in object.iter_mut() {
                let secret = SECRET.iter().any(|s| {
                    name == s
                        || name.starts_with(&format!("{s}_"))
                        || name.ends_with(&format!("_{s}"))
                });
                if secret && !value.is_null() && !value.is_object() && !value.is_array() {
                    if as_text(value).is_empty() {
                        continue;
                    }
                    *value = json!(COVERED);
                    any = true;
                } else {
                    any |= cover(value);
                }
            }
            any
        }
        Value::Array(list) => {
            let mut any = false;
            for one in list {
                any |= cover(one);
            }
            any
        }
        Value::String(text) => cover_text(text).is_some_and(|covered| {
            *text = covered;
            true
        }),
        _ => false,
    }
}

/// An answer for a key without the right to personal data. A file goes out only as text in
/// which the same is covered.
pub(super) fn masked(reply: Reply) -> Reply {
    if reply.is_json() {
        let mut value = reply.value();
        if !cover(&mut value) {
            // To the letter as the screens get it.
            return reply;
        }
        return Reply {
            body: Bytes::from(value.to_string()),
            ..reply
        };
    }
    match std::str::from_utf8(&reply.body) {
        Ok(text) => {
            let covered = cover_text(text).unwrap_or_else(|| text.to_owned());
            Reply {
                body: Bytes::from(covered),
                ..reply
            }
        }
        Err(_) => Reply::refused(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Fișierul poate avea date personale, iar cheia nu are bifa „Date personale”",
        ),
    }
}

/// The version is not for strangers: who comes from the internet shows a key first.
pub(super) async fn about(
    State(gateway): State<Arc<Gateway>>,
    Extension(client): Extension<Client>,
    headers: HeaderMap,
) -> Response {
    let mut about = json!({
        "program": "LibreConta", "api": 1,
        "docs": "/api/v1/docs", "openapi": "/api/v1/openapi.json",
    });
    let known = client.inside
        || in_thread(&gateway, move |gateway| gateway.key(&headers))
            .await
            .is_ok();
    if known {
        about["version"] = json!(env!("CARGO_PKG_VERSION"));
    }
    Json(about).into_response()
}

pub(super) async fn docs() -> Response {
    let page = include_str!("../../../ui/api-docs.html");
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], page).into_response()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn rows() -> Value {
        json!([
            { "id": 1, "total": "9.00", "partner": { "code": "A" }, "kind": "x" },
            { "id": 2, "total": "100.00", "partner": { "code": "B" }, "kind": "x" },
            { "id": 3, "total": "20.00", "partner": { "code": "A" }, "kind": "y" },
        ])
    }

    #[test]
    fn a_list_is_filtered_sorted_and_cut_into_pages() {
        let (page, rest) =
            Page::read("direction=in&where%5Bkind%5D=x&sort=-total&limit=1&offset=0").unwrap();
        assert_eq!(rest, "direction=in");
        let got = paged(rows(), &page).value();
        assert_eq!(got["data"][0]["id"], 2, "as numbers, not as texts");
        assert_eq!((&got["total"], &got["next_offset"]), (&json!(2), &json!(1)));
        let (page, _) = Page::read("where[partner.code]=A&offset=1").unwrap();
        let got = paged(rows(), &page).value();
        assert_eq!(got["data"][0]["id"], 3);
        assert!(got["next_offset"].is_null());
        let (page, _) = Page::read("where[partener]=A").unwrap();
        assert_eq!(paged(rows(), &page).status, StatusCode::BAD_REQUEST);
        for wrong in ["limit=0", "limit=x", "limit=5000", "changed_since=ieri"] {
            assert!(Page::read(wrong).is_err(), "{wrong}");
        }
        let (page, _) = Page::read("changed_since=2026-01-31T10:00:00%2B02:00").unwrap();
        assert_eq!(page.since.unwrap(), "2026-01-31T08:00:00Z");
    }

    #[test]
    fn a_mistake_is_put_beside_its_field() {
        let sent = json!({ "date": "2026-01-05", "debit": "628", "lines": [{ "account": "9999", "quantity": "x" }] });
        for (text, place) in [
            (
                "Contul 9999 nu există în planul de conturi",
                "lines[0].account",
            ),
            (
                "Valoarea din câmpul „Cantitate” nu este permisă",
                "lines[0].quantity",
            ),
            ("Numărul „x” nu este valid", "lines[0].quantity"),
            ("Lipsește câmpul number", "number"),
            ("Data 2026-01-05 este anterioară lunii de începere", "date"),
        ] {
            assert_eq!(field_of(text, &sent).as_deref(), Some(place), "{text}");
        }
        assert_eq!(field_of("Luna este închisă", &sent), None);
    }

    #[test]
    fn an_answer_with_nothing_to_cover_stays_as_it_is_to_the_letter() {
        let answer = |body: &'static str| {
            let reply = Reply::json(StatusCode::OK, &Value::Null);
            let body = Bytes::from(body);
            masked(Reply { body, ..reply }).body
        };
        let plain = r#"{"name": "Ana", "amount": 1.50, "code": "1"}"#;
        assert_eq!(answer(plain), plain);
        // Every one of them, not only the first.
        let two = answer(r#"[{"iban":"x","cnp":"y"},{"iban":"z","notes":"CNP 1960101410019"}]"#);
        let hidden =
            r#"[{"cnp":"[ascuns]","iban":"[ascuns]"},{"iban":"[ascuns]","notes":"CNP [ascuns]"}]"#;
        assert_eq!(two, hidden);
    }

    #[test]
    fn personal_data_are_covered_wherever_they_stand() {
        let mut value = json!({
            "cnp": "x", "iban": "RO49AAAA1B31007593840000", "gross_salary": "5000.00", "name": "Ana",
            "notes": "plată 1960101410019, cont RO49 AAAA 1B31 0075 9384 0000", "tax_code": "1234567890123",
            "lines": [{ "explanation": "CNP 1960101410019" }], "salary": null, "total": "12.00",
        });
        cover(&mut value);
        assert_eq!(value["cnp"], COVERED);
        assert_eq!(value["iban"], COVERED);
        assert_eq!(value["gross_salary"], COVERED);
        assert!(value["name"] == "Ana" && value["total"] == "12.00" && value["salary"].is_null());
        assert!(!value["notes"].as_str().unwrap().contains("1960101410019"));
        assert_eq!(value["lines"][0]["explanation"], "CNP [ascuns]");
        assert_eq!(
            value["tax_code"], "1234567890123",
            "no check figure, no code"
        );
        assert_eq!(
            cover_text("RO49 AAAA 1B31 0075 9384 0000").unwrap(),
            COVERED
        );
    }
}
