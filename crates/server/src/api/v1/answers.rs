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

/// Does the cover stand anywhere in this text, in any case?
fn is_cover(text: &str) -> bool {
    text.as_bytes()
        .windows(COVERED.len())
        .any(|part| part.eq_ignore_ascii_case(COVERED.as_bytes()))
}

/// Refuses a request that brings back what stood in the place of a value: it would be kept as
/// the value itself.
pub(super) fn cover_sent_back(body: &[u8]) -> Option<Reply> {
    let mut found = Vec::new();
    match serde_json::from_slice::<Value>(body) {
        Ok(sent) => {
            let fits = |_: &str, v: &Value| v.as_str().is_some_and(is_cover);
            places(&sent, "", &fits, &mut found);
            if found.is_empty() && !is_cover(&sent.to_string()) {
                return None;
            }
        }
        Err(_) if is_cover(&String::from_utf8_lossy(body)) => {}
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

/// Is it a personal numeric code, with a day that there was and its check figure?
fn personal_code(text: &[u8]) -> bool {
    const WEIGHTS: [u32; 12] = [2, 7, 9, 1, 4, 6, 3, 5, 8, 2, 7, 9];
    if text.len() != 13 || !text.iter().all(u8::is_ascii_digit) || text[0] == b'0' {
        return false;
    }
    let figure = |at: usize| u32::from(text[at] - b'0');
    let two = |at: usize| figure(at) * 10 + figure(at + 1);
    let sum: u32 = WEIGHTS.iter().zip(0..).map(|(w, at)| w * figure(at)).sum();
    let check = if sum % 11 == 10 { 1 } else { sum % 11 };
    let centuries: &[i32] = match text[0] {
        b'1' | b'2' => &[1900],
        b'3' | b'4' => &[1800],
        b'5' | b'6' => &[2000],
        _ => &[1900, 2000],
    };
    let there_was = |century: &i32| {
        let year = i32::try_from(two(1)).map_or(0, |year| century + year);
        // The bar codes of Romanian goods look like people who are born after 2090.
        let born = chrono::NaiveDate::from_ymd_opt(year, two(3), two(5));
        born.is_some_and(|day| day <= chrono::Local::now().date_naive())
    };
    check == figure(12) && centuries.iter().any(there_was)
}

/// How long the bank accounts of each country are.
const ACCOUNTS: &str = "AD24 AE23 AL28 AT20 AZ28 BA20 BE16 BG22 BH22 BI27 BR29 BY28 CH21 CR22 CY28 CZ24 \
    DE22 DJ27 DK18 DO28 EE20 EG29 ES24 FI18 FK18 FO18 FR27 GB22 GE22 GI23 GL18 GR27 GT28 HN28 HR21 HU28 \
    IE22 IL23 IQ23 IS26 IT27 JO30 KW30 KZ20 LB28 LC32 LI21 LT20 LU20 LV21 LY25 MC27 MD24 ME22 MK19 MN20 \
    MR27 MT31 MU30 NI28 NL18 NO15 OM23 PK24 PL28 PS29 PT25 QA29 RO24 RS22 RU33 SA24 SC31 SD18 SE24 SI19 \
    SK24 SM27 SO23 ST25 SV28 TL23 TN24 TR26 UA29 VA22 VG24 XK20 YE30";

/// Does the word before say that a bank account follows? A document number looks like one of a
/// country that is not in the list.
fn account_is_named(text: &[u8], from: usize) -> bool {
    let before = String::from_utf8_lossy(&text[from.saturating_sub(16)..from]).to_lowercase();
    let words = before.split(|sign: char| !sign.is_alphabetic());
    let words = words.filter(|word| !word.is_empty());
    let names = ["iban", "cont", "account"];
    let mut last = words.rev().take(2);
    last.any(|word| names.iter().any(|name| word.starts_with(name)))
}

/// Where the bank account ends that begins here, when it is one: its check figures are right.
fn account_end(text: &[u8], from: usize) -> Option<usize> {
    let mut close = [0u8; 34];
    let (mut long, mut at, mut wanted, mut spaced) = (0, from, close.len(), false);
    while long < wanted {
        match text.get(at) {
            Some(sign) if sign.is_ascii_alphanumeric() => {
                close[long] = sign.to_ascii_uppercase();
                long += 1;
            }
            Some(b' ') if text.get(at + 1).is_some_and(u8::is_ascii_alphanumeric) => spaced = true,
            _ => break,
        }
        at += 1;
        if long == 4 && wanted == close.len() {
            let [a, b, c, d, ..] = close;
            if ![a, b].iter().all(u8::is_ascii_uppercase) || ![c, d].iter().all(u8::is_ascii_digit)
            {
                return None;
            }
            let country = ACCOUNTS
                .split(' ')
                .find(|c| c.as_bytes().starts_with(&[a, b]));
            // Of an unknown country only a whole word can be one: else its end is a guess.
            match country.and_then(|c| c[2..].parse().ok()) {
                Some(length) => wanted = length,
                None if spaced || !account_is_named(text, from) => return None,
                None => {
                    wanted = text[from..]
                        .iter()
                        .take_while(|s| s.is_ascii_alphanumeric())
                        .count()
                        .min(close.len())
                }
            }
        }
    }
    let ends = !text.get(at).is_some_and(u8::is_ascii_alphanumeric);
    if long != wanted || long < 15 || !ends {
        return None;
    }
    let left = close[4..long]
        .iter()
        .chain(&close[..4])
        .fold(0u32, |left, sign| match sign {
            b'0'..=b'9' => (left * 10 + u32::from(sign - b'0')) % 97,
            _ => (left * 100 + u32::from(sign - b'A') + 10) % 97,
        });
    (left == 1).then_some(at)
}

/// The series and the number of an identity card after the word that begins here.
fn card_after(text: &[u8], from: usize) -> Option<(usize, usize)> {
    let word = |at: usize, words: &[&str]| {
        words.iter().find_map(|word| {
            let end = at + word.len();
            let said = text.get(at..end)?;
            said.eq_ignore_ascii_case(word.as_bytes()).then_some(end)
        })
    };
    let gap = |mut at: usize| {
        while matches!(text.get(at), Some(b' ' | b'.' | b':' | b',' | b'-')) {
            at += 1;
        }
        at
    };
    let letters = |at: usize| text.get(at).is_some_and(u8::is_ascii_alphabetic);
    const SERIES: [&str; 2] = ["seria", "serie"];
    let card = word(from, &["C.I", "B.I", "CI", "BI"]);
    let named = card.or_else(|| word(from, &SERIES))?;
    if text.get(named).is_some_and(u8::is_ascii_alphanumeric) {
        return None;
    }
    // An invoice has a series and a number too.
    if card.is_none() {
        let before = String::from_utf8_lossy(&text[from.saturating_sub(24)..from]).to_lowercase();
        let paper = |word: &str| {
            const WHOLE: [&str; 13] = [
                "fact", "fac", "chit", "bon", "bonul", "cec", "cecul", "bilet", "biletul",
                "polita", "polița", "poliță", "proces",
            ];
            let begun = ["factur", "chitan", "aviz", "dispozi"];
            WHOLE.contains(&word) || begun.iter().any(|paper| word.starts_with(paper))
        };
        // Whole words: a name can begin like a paper.
        if before.split(|sign: char| !sign.is_alphabetic()).any(paper) {
            return None;
        }
    }
    let mut series = gap(named);
    if let Some(end) = word(series, &SERIES).filter(|_| card.is_some()) {
        series = gap(end);
    }
    if !(letters(series) && letters(series + 1)) {
        return None;
    }
    let number = gap(series + 2);
    let number = word(number, &["numărul", "numarul", "număr", "numar", "nr"]).map_or(number, gap);
    let figures = text[number.min(text.len())..]
        .iter()
        .take_while(|s| s.is_ascii_digit())
        .count();
    (figures == 6).then_some((series, number + figures))
}

/// Where the personal codes, the bank accounts and the identity cards stand in a text.
fn personal_parts(text: &[u8]) -> Vec<(usize, usize)> {
    let mut parts = Vec::new();
    if text.iter().filter(|s| s.is_ascii_digit()).nth(1).is_none() {
        return parts;
    }
    let figure = |at: usize| text.get(at).is_some_and(u8::is_ascii_digit);
    let mut at = 0;
    while at < text.len() {
        if text[at].is_ascii_digit() {
            let long = text[at..].iter().take_while(|s| s.is_ascii_digit()).count();
            if personal_code(&text[at..at + long]) {
                parts.push((at, at + long));
            }
            at += long;
            continue;
        }
        let begins = at == 0 || !text[at - 1].is_ascii_alphanumeric();
        let mut found = None;
        if text[at].is_ascii_alphabetic() {
            // Two letters and two figures; their word can stand right before them.
            if figure(at + 2) || text.get(at + 2) == Some(&b' ') && figure(at + 3) {
                let after = |word: &[u8]| {
                    at >= word.len() && text[at - word.len()..at].eq_ignore_ascii_case(word)
                };
                if begins || after(b"iban") || after(b"cont") {
                    found = account_end(text, at).map(|end| (at, end));
                }
            }
            if begins && matches!(text[at], b'C' | b'c' | b'B' | b'b' | b'S' | b's') {
                found = found.or_else(|| card_after(text, at));
            }
        }
        match found {
            Some((from, to)) => {
                parts.push((from, to));
                at = to;
            }
            None => at += 1,
        }
    }
    parts
}

/// Covers what is personal inside a text and leaves the rest of it.
fn cover_text(text: &str) -> Option<String> {
    let parts = personal_parts(text.as_bytes());
    if parts.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (from, to) in parts {
        out.push_str(&text[done..from]);
        out.push_str(COVERED);
        done = to;
    }
    out.push_str(&text[done..]);
    Some(out)
}

const SECRET: [&str; 16] = [
    "cnp",
    "iban",
    "salary",
    "salariu",
    "wage",
    "gross",
    "net_pay",
    "id_number",
    "id_series",
    "id_card",
    "id_document",
    "id_issuer",
    "id_date",
    "personal_code",
    "identity",
    "bank_account",
];

/// Is it a field of personal data, by one of these names, alone or beside another word?
fn is_secret(name: &str) -> bool {
    // The weight of an article is no wage.
    name != "gross_weight"
        && SECRET.iter().any(|secret| {
            name == *secret
                || name
                    .strip_prefix(secret)
                    .is_some_and(|rest| rest.starts_with('_'))
                || name
                    .strip_suffix(secret)
                    .is_some_and(|rest| rest.ends_with('_'))
        })
}

/// Covers what is personal, and says whether there was anything.
fn cover(value: &mut Value) -> bool {
    const OF_GOODS: [&str; 3] = ["barcode", "ean", "gtin"];
    match value {
        Value::Object(object) => {
            let mut any = false;
            for (name, value) in object.iter_mut() {
                // One bar code in some hundreds has the check figure of a person.
                let goods = OF_GOODS.contains(&name.as_str())
                    && as_text(value).bytes().all(|sign| sign.is_ascii_digit());
                if goods {
                    continue;
                }
                if is_secret(name) && !value.is_null() && !value.is_object() && !value.is_array() {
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
        Value::Number(number) if personal_code(number.to_string().as_bytes()) => {
            *value = json!(COVERED);
            true
        }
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

    #[test]
    fn a_personal_value_is_covered_in_any_writing_and_the_rest_of_the_text_stays() {
        for (text, shown) in [
            ("cont ro49aaaa1b31007593840000.", "cont [ascuns]."),
            (
                "RO49 AAAA 1B31 0075 9384 0000 pana vineri",
                "[ascuns] pana vineri",
            ),
            ("IBANRO49AAAA1B31007593840000", "IBAN[ascuns]"),
            ("DE89 3704 0044 0532 0130 00", "[ascuns]"),
            ("no9386011117947", "[ascuns]"),
            ("CNP1960101410019", "CNP[ascuns]"),
            ("ț1960101410019ț", "ț[ascuns]ț"),
            ("CI seria KX nr 123456", "CI seria [ascuns]"),
            ("CI KX 123456, valabil", "CI [ascuns], valabil"),
            ("bi seria kx nr. 123456", "bi seria [ascuns]"),
            ("act: seria KX număr 123456", "act: seria [ascuns]"),
            ("C.I. KX123456", "C.I. [ascuns]"),
            (
                "Popescu Cecilia, seria KX nr 123456",
                "Popescu Cecilia, seria [ascuns]",
            ),
            (
                "abonat Ionescu, seria KX nr 123456",
                "abonat Ionescu, seria [ascuns]",
            ),
            (
                "procesat: Ionescu seria KX nr 123456",
                "procesat: Ionescu seria [ascuns]",
            ),
            (
                "1960101410019 și RO49AAAA1B31007593840000",
                "[ascuns] și [ascuns]",
            ),
        ] {
            assert_eq!(cover_text(text).as_deref(), Some(shown), "{text}");
        }
        for text in [
            "RO49AAAA1B31007593840001",
            "RO48 AAAA 1B31 0075 9384 0000",
            "FA12345678901234567",
            "19601014100191",
            "1960101410018",
            // The check figure is right, the day is not.
            "1961301410017",
            "Factura seria KX nr 123456",
            "Factura fiscală seria AB nr 123456",
            "Incasare factura cu seria LC nr. 000123",
            "Aviz de însoțire seria XY nr 123456",
            "Polita RCA seria RO nr 123456",
            "Proces-verbal seria RO nr 123456",
            // A bar code of Romania, whose check figure is that of a person too.
            "5940101035981",
            "CIF RO123456",
            "CI seria KX nr 1234567",
            "serviciile din 2026-01-05, 12 buc",
            "",
        ] {
            assert_eq!(cover_text(text), None, "{text}");
        }
    }

    #[test]
    fn numbers_of_goods_and_papers_are_no_personal_data() {
        // Every hundredth of them has the check figures of a bank account.
        let papers = (0..2_000).map(|n| format!("FA26{n:012}"));
        assert!(papers.into_iter().all(|paper| cover_text(&paper).is_none()));
        let numbers = (0..200).map(|n| format!("FA26{n:012}"));
        let mut named = numbers.filter(|n| cover_text(&format!("IBAN {n}")).is_some());
        let account = named.next().expect("after the word it is one");
        for word in ["IBAN", "IBAN-ul", "Cont:", "in contul: ", "cont nr."] {
            assert!(cover_text(&format!("{word} {account}")).is_some(), "{word}");
        }
        let mut goods = json!({ "barcode": "1960101410019", "ean": 1_960_101_410_019_i64, "gross_weight": "2.5" });
        let same = goods.clone();
        assert!(!cover(&mut goods) && goods == same);
    }

    #[test]
    fn a_personal_code_sent_as_a_number_and_the_fields_of_an_identity_card_are_covered() {
        let mut value = json!({
            "code": 1_960_101_410_019_i64, "id_card": "KX 1", "id_document": "x", "id_issuer": "SPCLEP",
            "id_date": "2020-01-01", "id": 7, "total": 12.5, "list": [1_960_101_410_019_i64, 1_960_101_410_018_i64],
        });
        assert!(cover(&mut value));
        for name in ["code", "id_card", "id_document", "id_issuer", "id_date"] {
            assert_eq!(value[name], COVERED, "{name}");
        }
        assert_eq!((&value["id"], &value["total"]), (&json!(7), &json!(12.5)));
        assert_eq!(value["list"], json!([COVERED, 1_960_101_410_018_i64]));
    }

    #[test]
    fn a_big_list_is_covered_in_a_moment() {
        let row = json!({ "id": 1234, "name": "Partener Nou SRL", "code": "00005", "tax_code": "RO98765438",
            "city": "Cluj-Napoca", "address": "Str. Exemplu 1, bl. 2, ap. 34", "date": "2026-01-10", "total": "1210.00",
            "phone": "0700000000", "notes": "livrare la 12 zile, factura FX 100200 din 2026-01-05, comanda 778899" });
        let mut rows = vec![row; 9000];
        rows[8999]["notes"] = json!("CNP1960101410019");
        let whole = Reply::json(StatusCode::OK, &Value::Array(rows));
        let size = whole.body.len();
        assert!(size > 2_000_000, "{size}");
        let since = std::time::Instant::now();
        let read = whole.value();
        let reading = since.elapsed();
        drop(read);
        let since = std::time::Instant::now();
        let shown = masked(whole);
        let covering = since.elapsed();
        eprintln!("{size} bytes: read in {reading:?}, covered in {covering:?}");
        assert!(shown.body.ends_with(b"}]") && !shown.body.is_empty());
        assert_eq!(shown.value()[8999]["notes"], "CNP[ascuns]");
        // The covering reads and writes the whole once; the rest must stay in proportion.
        assert!(covering < reading * 20, "{covering:?} against {reading:?}");
    }
}
