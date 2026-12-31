//! What requests and answers look like, learned from the running program and kept in
//! `shapes.json`. The description of the public API is made from it, and while the tests run
//! every answer of an operation is held against it, so the description cannot say something
//! else than the program does.

// What learns the shapes runs only while the tests do.
#![cfg_attr(not(debug_assertions), allow(dead_code))]

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[cfg(test)]
use super::table;

/// The form of a value: which types it had, and the forms of what is inside.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Shape {
    /// How often it was seen, as text, number, whole number, yes/no, nothing.
    #[serde(rename = "t", skip_serializing_if = "BTreeMap::is_empty")]
    pub types: BTreeMap<String, u32>,
    /// `date`, `month`, `money` or `moment`, when every text of it was one.
    #[serde(rename = "f", skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// How many objects there were. A field that each of them had is always there.
    #[serde(rename = "n", skip_serializing_if = "is_zero")]
    pub objects: u32,
    #[serde(rename = "p", skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, (u32, Shape)>,
    #[serde(rename = "i", skip_serializing_if = "Option::is_none")]
    pub items: Option<Box<Shape>>,
    /// An object whose names are data, as amounts by account.
    #[serde(rename = "m", skip_serializing_if = "Option::is_none")]
    pub map: Option<Box<Shape>>,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn is_field(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && name.len() <= 40
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn format_of(text: &str) -> &'static str {
    let form: String = text
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    let amount = text.strip_prefix('-').unwrap_or(text);
    match form.as_str() {
        "0000-00-00" => "date",
        "0000-00" => "month",
        _ if form.starts_with("0000-00-00T00:00") => "moment",
        _ if amount.split_once('.').is_some_and(|(whole, part)| {
            !whole.is_empty()
                // Amounts, quantities and prices have up to four decimals, rates six. An
                // analytic account, as 401.00001, has five figures and is no number.
                && matches!(part.len(), 2..=4 | 6)
                && whole
                    .chars()
                    .chain(part.chars())
                    .all(|c| c.is_ascii_digit())
        }) =>
        {
            "money"
        }
        _ => "",
    }
}

impl Shape {
    pub(crate) fn of(value: &Value) -> Shape {
        let mut shape = Shape::default();
        let mut saw = |kind: &str| {
            shape.types.insert(kind.to_owned(), 1);
        };
        match value {
            Value::Null => saw("null"),
            Value::Bool(_) => saw("boolean"),
            Value::Number(n) if n.is_i64() || n.is_u64() => saw("integer"),
            Value::Number(_) => saw("number"),
            Value::String(text) => {
                saw("string");
                shape.format = Some(format_of(text).to_owned());
            }
            Value::Array(items) => {
                saw("array");
                let mut form = Shape::default();
                // The first ones tell; a long list only repeats them.
                for item in items.iter().take(200) {
                    form.join(Shape::of(item));
                }
                shape.items = Some(Box::new(form));
            }
            Value::Object(object) => {
                saw("object");
                if object.keys().all(|name| is_field(name)) && object.len() <= 150 {
                    shape.objects = 1;
                    shape.fields = object
                        .iter()
                        .map(|(name, value)| (name.clone(), (1, Shape::of(value))))
                        .collect();
                } else {
                    let mut form = Shape::default();
                    for value in object.values() {
                        form.join(Shape::of(value));
                    }
                    shape.map = Some(Box::new(form));
                }
            }
        }
        shape
    }

    /// Takes in another one of the same thing. True when it brought something new.
    pub(crate) fn join(&mut self, other: Shape) -> bool {
        let mut new = false;
        for (kind, count) in other.types {
            let seen = self.types.entry(kind).or_insert(0);
            new |= *seen == 0;
            *seen = seen.saturating_add(count);
        }
        self.format = match (self.format.take(), other.format) {
            (Some(a), Some(b)) if a != b => {
                new |= !a.is_empty();
                Some(String::new())
            }
            (None, b) => {
                new |= b.is_some();
                b
            }
            (a, _) => a,
        };
        let before = self.objects;
        self.objects = self.objects.saturating_add(other.objects);
        for (name, (count, shape)) in &mut self.fields {
            if !other.fields.contains_key(name) && other.objects > 0 && *count == before {
                // From now on it is not always there.
                new = true;
            }
            let _ = shape;
        }
        for (name, (count, shape)) in other.fields {
            let there = self.fields.entry(name).or_default();
            new |= there.0 == 0;
            there.0 = there.0.saturating_add(count);
            new |= there.1.join(shape);
        }
        for (mine, its) in [(&mut self.items, other.items), (&mut self.map, other.map)] {
            if let Some(its) = its {
                new |= mine.is_none();
                new |= mine.get_or_insert_default().join(*its);
            }
        }
        // An object that had other names once has data for names always.
        if self.map.is_some() && !self.fields.is_empty() {
            let mut form = self.map.take().unwrap_or_default();
            for (_, (_, shape)) in std::mem::take(&mut self.fields) {
                form.join(shape);
            }
            self.map = Some(form);
            self.objects = 0;
        }
        new
    }

    /// Was a value here ever something else than nothing? Else nothing is promised.
    fn promises(&self) -> bool {
        self.types.keys().any(|t| t != "null")
    }

    /// Where the value says something else than the shape, as `lines[].vat: missing`. Empty
    /// when it fits.
    #[cfg(test)]
    pub(crate) fn unknown(&self, value: &Value, at: &str, out: &mut Vec<String>) {
        let kind = match value {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        let here = if at.is_empty() {
            "the whole answer"
        } else {
            at
        };
        let whole = kind == "integer" && self.types.contains_key("number");
        if self.promises() && !self.types.contains_key(kind) && !whole {
            let known: Vec<&str> = self.types.keys().map(String::as_str).collect();
            out.push(format!("{here}: {kind}, not {}", known.join(" or ")));
        }
        match value {
            Value::String(text) => {
                if let Some(format) = self.format.as_deref()
                    && !format.is_empty()
                    && format_of(text) != format
                {
                    out.push(format!("{here}: a text that is not {format}"));
                }
            }
            Value::Array(items) => {
                if let Some(form) = &self.items {
                    for item in items.iter().take(200) {
                        form.unknown(item, &format!("{at}[]"), out);
                    }
                }
            }
            Value::Object(object) => {
                let inside = |name: &str| {
                    if at.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{at}.{name}")
                    }
                };
                if let Some(form) = &self.map {
                    for value in object.values() {
                        form.unknown(value, &inside("*"), out);
                    }
                } else if self.objects > 0 {
                    for (name, value) in object {
                        match self.fields.get(name) {
                            Some((_, form)) => form.unknown(value, &inside(name), out),
                            None => out.push(format!("{}: new", inside(name))),
                        }
                    }
                    for (name, (count, _)) in &self.fields {
                        if *count >= self.objects && !object.contains_key(name) {
                            out.push(format!("{}: missing", inside(name)));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Makes what is kept ready to take in `now`, all that the tests saw at this place. The
    /// tests do not reach everything, so what is kept stays, except what they show to be no
    /// longer so: a field that was always there and never came, and a kind of value that gave
    /// way to another. A field that is new and was in every object counts as always there.
    #[cfg(test)]
    fn give_way(&mut self, now: &Shape, at: &str, gone: &mut Vec<String>) {
        let kinds = |shape: &Shape| -> Vec<String> {
            let names = shape.types.keys().filter(|t| *t != "null");
            names.map(|t| t.replace("integer", "number")).collect()
        };
        let (before, after) = (kinds(self), kinds(now));
        if !before.is_empty() && !after.is_empty() && !before.iter().any(|k| after.contains(k)) {
            gone.push(format!("{at}: {}", before.join(" or ")));
            let nothing = self.types.remove("null");
            *self = Shape::default();
            self.types
                .extend(nothing.map(|count| ("null".to_owned(), count)));
            return;
        }
        let always = self.objects;
        if now.objects > 0 {
            self.fields.retain(|name, (count, _)| {
                let stays = *count < always || now.fields.contains_key(name);
                if !stays {
                    gone.push(format!("{at}.{name}"));
                }
                stays
            });
            for (name, (count, _)) in &now.fields {
                if always > 0 && *count >= now.objects && !self.fields.contains_key(name) {
                    self.fields.insert(name.clone(), (always, Shape::default()));
                }
            }
        }
        for (name, (_, form)) in &mut self.fields {
            if let Some((_, now)) = now.fields.get(name) {
                form.give_way(now, &format!("{at}.{name}"), gone);
            }
        }
        for (mine, its, mark) in [
            (&mut self.items, &now.items, "[]"),
            (&mut self.map, &now.map, ".*"),
        ] {
            if let (Some(mine), Some(its)) = (mine, its) {
                mine.give_way(its, &format!("{at}{mark}"), gone);
            }
        }
    }

    /// Makes the counts as small as they can be with the same meaning, so that a line of
    /// `shapes.json` changes only when the shape does.
    #[cfg(test)]
    fn settle(&mut self) {
        self.types.values_mut().for_each(|count| *count = 1);
        if self.objects > 0 {
            let before = self.objects;
            let sometimes = self.fields.values().any(|(count, _)| *count < before);
            self.objects = if sometimes { 2 } else { 1 };
            for (count, _) in self.fields.values_mut() {
                *count = if *count >= before { self.objects } else { 1 };
            }
        }
        self.fields.values_mut().for_each(|(_, form)| form.settle());
        for form in [&mut self.items, &mut self.map].into_iter().flatten() {
            form.settle();
        }
    }

    /// The same as JSON Schema, for the description. In a request nothing is promised as
    /// always there, because a missing field often has a usual value.
    pub(crate) fn schema(&self, answer: bool) -> Value {
        let mut types: Vec<Value> = self
            .types
            .keys()
            .filter(|t| !(t.as_str() == "integer" && self.types.contains_key("number")))
            .filter(|_| self.promises())
            .map(|t| json!(t))
            .collect();
        let mut schema = Map::new();
        match types.len() {
            0 => {}
            1 => {
                schema.insert("type".to_owned(), types.remove(0));
            }
            _ => {
                schema.insert("type".to_owned(), Value::Array(types));
            }
        }
        if self.types.contains_key("string") {
            let (format, example) = match self.format.as_deref() {
                Some("date") => ("date", "2026-01-31"),
                Some("moment") => ("date-time", "2026-01-31T09:30:00Z"),
                Some("month") => ("month", "2026-01"),
                Some("money") => ("decimal", "1210.00"),
                _ => ("", ""),
            };
            if !format.is_empty() {
                schema.insert("format".to_owned(), json!(format));
                schema.insert("examples".to_owned(), json!([example]));
            }
        }
        if let Some(items) = &self.items {
            schema.insert("items".to_owned(), items.schema(answer));
        }
        if !self.fields.is_empty() {
            let fields = self
                .fields
                .iter()
                .map(|(name, (_, form))| (name.clone(), form.schema(answer)));
            schema.insert("properties".to_owned(), Value::Object(fields.collect()));
            let always: Vec<&String> = self
                .fields
                .iter()
                .filter(|(_, (count, _))| answer && *count >= self.objects)
                .map(|(name, _)| name)
                .collect();
            if !always.is_empty() {
                schema.insert("required".to_owned(), json!(always));
            }
        }
        if let Some(map) = &self.map {
            schema.insert("additionalProperties".to_owned(), map.schema(answer));
        }
        Value::Object(schema)
    }
}

/// What is known about one operation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Known {
    /// The parameters of the address after `?`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub query: BTreeMap<String, Shape>,
    #[serde(rename = "in", skip_serializing_if = "Option::is_none")]
    pub sent: Option<Shape>,
    #[serde(rename = "out", skip_serializing_if = "Option::is_none")]
    pub given: Option<Shape>,
    /// The kinds of the files that it takes and gives.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub takes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gives: Option<String>,
}

impl Known {
    pub(crate) fn join(&mut self, other: Known) -> bool {
        let mut new = false;
        for (name, shape) in other.query {
            new |= !self.query.contains_key(&name);
            new |= self.query.entry(name).or_default().join(shape);
        }
        for (mine, its) in [(&mut self.sent, other.sent), (&mut self.given, other.given)] {
            if let Some(its) = its {
                new |= mine.is_none();
                new |= mine.get_or_insert_default().join(its);
            }
        }
        for (mine, its) in [
            (&mut self.takes, other.takes),
            (&mut self.gives, other.gives),
        ] {
            if its.is_some() && *mine != its && mine.as_deref() != Some(ANY_FILE) {
                // More than one kind of file, as with attached pictures: any of them.
                *mine = if mine.is_none() {
                    its
                } else {
                    Some(ANY_FILE.to_owned())
                };
                new = true;
            }
        }
        new
    }

    /// Where a successful answer says something else than what is known of the operation.
    #[cfg(test)]
    pub(crate) fn unknown(&self, kind: Option<&str>, body: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        let short = |kind: &str| kind.split(';').next().unwrap_or_default().to_owned();
        match kind.map(short).as_deref() {
            Some("application/json") => match (&self.given, serde_json::from_slice(body)) {
                (Some(shape), Ok(value)) => shape.unknown(&value, "", &mut out),
                (None, _) => {
                    out.push("the whole answer: JSON, of which nothing is known".to_owned())
                }
                (_, Err(_)) => out.push("the whole answer: not the JSON that it says".to_owned()),
            },
            Some(kind) => {
                let known = self.gives.as_deref().map(short);
                if known.as_deref() != Some(kind) && known.as_deref() != Some(ANY_FILE) {
                    out.push(format!("the whole answer: a file of the kind {kind}"));
                }
            }
            None => {
                if self.given.is_some() || self.gives.is_some() {
                    out.push("the whole answer: empty".to_owned());
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Takes in what the tests saw now. See `Shape::give_way`; a request keeps what it had,
    /// because a test seldom sends every field that may be sent.
    #[cfg(test)]
    fn renew(&mut self, now: Known, at: &str, gone: &mut Vec<String>) {
        self.gives = None;
        match (&mut self.given, &now.given) {
            (Some(kept), Some(now)) => kept.give_way(now, at, gone),
            (Some(_), None) => {
                gone.push(format!("{at}: the answer in JSON"));
                self.given = None;
            }
            (None, _) => {}
        }
        self.join(now);
    }

    #[cfg(test)]
    fn settle(&mut self) {
        let shapes = self.query.values_mut().chain(&mut self.sent);
        shapes.chain(&mut self.given).for_each(Shape::settle);
    }
}

const ANY_FILE: &str = "*/*";

pub(crate) type Shapes = BTreeMap<String, Known>;

/// The hook behind every address of a company. With `LIBRECONTA_SHAPES` it learns from the
/// program while it is used and writes what it saw beside that path. Without it, a build for
/// tests holds every answer of an operation against its shape. A build for users has none of
/// this.
#[cfg(any(test, debug_assertions))]
pub(crate) mod learning {
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock, PoisonError};

    use axum::body::{Body, to_bytes};
    use axum::extract::{MatchedPath, Request};
    use axum::http::header::CONTENT_TYPE;
    use axum::middleware::Next;
    use axum::response::Response;

    use super::super::super::access::PROGRAM;
    use super::super::table::TABLE;
    use super::{Known, Shape, Shapes};

    static SEEN: Mutex<Shapes> = Mutex::new(Shapes::new());

    fn place() -> Option<&'static PathBuf> {
        static PLACE: OnceLock<Option<PathBuf>> = OnceLock::new();
        PLACE
            .get_or_init(|| std::env::var_os("LIBRECONTA_SHAPES").map(PathBuf::from))
            .as_ref()
    }

    fn json(kind: Option<&str>) -> bool {
        kind.is_some_and(|k| k.starts_with("application/json"))
    }

    pub(crate) async fn learn(request: Request, next: Next) -> Response {
        let place = place();
        if place.is_none() && !cfg!(test) {
            return next.run(request).await;
        }
        // Under the name of the operation: the router can call a part of the address by
        // another name, or have one route for each value of it.
        let route = request
            .extensions()
            .get::<MatchedPath>()
            .and_then(|m| m.as_str().strip_prefix("/api/companies/{code}"))
            .and_then(|path| TABLE.find(request.method(), path).ok())
            .map(|operation| format!("{} {}", operation.method, operation.path));
        let Some(route) = route else {
            return next.run(request).await;
        };
        // Who asks with a key, and whether he only tries. A trial keeps nothing, and the key
        // gets no other answer to it than that it was checked.
        let program = PROGRAM.try_with(|p| p.as_ref().map(|(_, trial)| *trial));
        let program = program.unwrap_or_default();
        if program == Some(true) {
            return next.run(request).await;
        }
        let mut known = Known::default();
        for pair in request.uri().query().unwrap_or_default().split('&') {
            if let Some((name, value)) = pair.split_once('=') {
                let value = serde_json::Value::String(value.to_owned());
                known.query.insert(name.to_owned(), Shape::of(&value));
            }
        }
        let kind = |headers: &axum::http::HeaderMap| {
            Some(headers.get(CONTENT_TYPE)?.to_str().ok()?.to_owned())
        };
        let (parts, body) = request.into_parts();
        let Ok(bytes) = to_bytes(body, 1 << 30).await else {
            return Response::default();
        };
        let sent = kind(&parts.headers);
        // What a key sends does not teach the request: the tests of what a key may not do send
        // one body with everything to every operation, and the program leaves out what it does
        // not know.
        if program.is_some() {
        } else if json(sent.as_deref()) {
            known.sent = serde_json::from_slice(&bytes).ok().map(|v| Shape::of(&v));
        } else if !bytes.is_empty() {
            known.takes = sent.or_else(|| Some("application/octet-stream".to_owned()));
        }
        let response = next
            .run(Request::from_parts(parts, Body::from(bytes)))
            .await;
        if !response.status().is_success() {
            return response;
        }
        let (parts, body) = response.into_parts();
        let Ok(bytes) = to_bytes(body, 1 << 30).await else {
            return Response::default();
        };
        let given = kind(&parts.headers);
        let Some(place) = place else {
            #[cfg(test)]
            super::contract::hold(&route, parts.status, given.as_deref(), &bytes);
            return Response::from_parts(parts, Body::from(bytes));
        };
        if json(given.as_deref()) {
            known.given = serde_json::from_slice(&bytes).ok().map(|v| Shape::of(&v));
        } else {
            known.gives = given;
        }
        let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        // An operation that takes and gives nothing is learned too: that it has nothing.
        let first = !seen.contains_key(&route);
        if seen.entry(route).or_default().join(known) || first {
            let file = place.with_extension(format!("{}.json", std::process::id()));
            if let Some(folder) = file.parent() {
                let _ = std::fs::create_dir_all(folder);
            }
            if let Ok(text) = serde_json::to_vec(&*seen) {
                let _ = std::fs::write(file, text);
            }
        }
        drop(seen);
        Response::from_parts(parts, Body::from(bytes))
    }
}

/// The promise of the description, held while the tests run.
#[cfg(test)]
pub(crate) mod contract {
    use std::cell::Cell;

    use axum::http::StatusCode;

    use super::super::table::SHAPES;
    use super::Known;

    thread_local! {
        /// The same text as the panic. A handler that ran in a task of its own keeps the panic
        /// to itself, so the helper of the tests that sends a request looks here too.
        pub(crate) static BROKEN: Cell<Option<String>> = const { Cell::new(None) };
    }

    const RENEW: &str = "If the change is meant, renew the shapes and read the diff:
  rm -rf /tmp/libreconta-shapes
  LIBRECONTA_SHAPES=/tmp/libreconta-shapes/run cargo test -p libreconta-server --lib
  LIBRECONTA_SHAPES_FROM=/tmp/libreconta-shapes cargo test -p libreconta-server --lib -- --ignored join_shapes
join_shapes names what it took out. A field that is only sometimes there stays until you take
it out of the line of its operation by hand.";

    pub(super) fn text(
        route: &str,
        known: Option<&Known>,
        kind: Option<&str>,
        body: &[u8],
    ) -> Option<String> {
        let found = known.cloned().unwrap_or_default();
        let mut wrong = found.unknown(kind, body);
        if known.is_none() {
            wrong.insert(0, "nothing is known of this operation".to_owned());
        }
        (!wrong.is_empty()).then(|| {
            format!(
                "The answer of {route} is not the one that the description of the public API promises \
                 (crates/server/src/api/v1/shapes.json):\n  {}\n{RENEW}",
                wrong.join("\n  ")
            )
        })
    }

    pub(super) fn hold(route: &str, status: StatusCode, kind: Option<&str>, body: &[u8]) {
        let known = SHAPES.get(route);
        // "No content" is how an operation that gives a file says that there is none.
        if status == StatusCode::NO_CONTENT && known.is_some_and(|k| k.gives.is_some()) {
            return;
        }
        if let Some(text) = text(route, known, kind, body) {
            BROKEN.set(Some(text.clone()));
            panic!("{text}");
        }
    }
}

/// What is kept, renewed with what the tests saw now. Also says what was taken out.
#[cfg(test)]
fn renewed(kept: Shapes, now: Shapes) -> (Shapes, Vec<String>) {
    let mut all = Shapes::new();
    for (route, known) in kept {
        // What is no operation is not described.
        let operation = route
            .split_once(' ')
            .and_then(|(method, path)| table::TABLE.find(&method.parse().ok()?, path).ok());
        if let Some(operation) = operation {
            let route = format!("{} {}", operation.method, operation.path);
            all.entry(route).or_default().join(known);
        }
    }
    let mut gone = Vec::new();
    for (route, known) in now {
        let entry = all.entry(route.clone()).or_default();
        entry.renew(known, &route, &mut gone);
    }
    all.values_mut().for_each(Known::settle);
    (all, gone)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn shape(all: &[Value]) -> Shape {
        let mut shape = Shape::default();
        for value in all {
            shape.join(Shape::of(value));
        }
        shape
    }

    #[test]
    fn what_was_always_there_is_promised_and_the_rest_is_not() {
        let seen = shape(&[
            json!({ "id": 1, "date": "2026-01-05", "total": "12.00", "agent": null }),
            json!({ "id": 2, "date": "2026-02-05", "total": "-3.50", "agent": 7, "notes": "x" }),
        ]);
        let schema = seen.schema(true);
        assert_eq!(schema["required"], json!(["agent", "date", "id", "total"]));
        assert_eq!(
            schema["properties"]["agent"]["type"],
            json!(["integer", "null"])
        );
        assert_eq!(schema["properties"]["date"]["format"], "date");
        assert_eq!(schema["properties"]["total"]["format"], "decimal");
        assert!(schema["properties"]["notes"].get("format").is_none());
        assert!(seen.schema(false).get("required").is_none());

        let mut out = Vec::new();
        seen.unknown(
            &json!({ "id": 3, "date": "2026-01-05", "total": "1.00", "agent": 4 }),
            "",
            &mut out,
        );
        assert!(out.is_empty(), "{out:?}");
        seen.unknown(
            &json!({ "id": "3", "date": "2026-01-05", "total": "1.00", "vat": 4 }),
            "",
            &mut out,
        );
        assert_eq!(
            out,
            ["id: string, not integer", "vat: new", "agent: missing"]
        );
    }

    fn wrong(shape: &Shape, value: &Value) -> Vec<String> {
        let mut out = Vec::new();
        shape.unknown(value, "", &mut out);
        out
    }

    #[test]
    fn another_kind_of_value_is_found_wherever_it_stands() {
        let seen = shape(&[json!({
            "lines": [{ "vat": "21.00", "day": "2026-01-05" }],
            "sums": { "5121": { "debit": "1.00" }, "401": { "debit": "2.00" } },
        })]);
        let line = json!({ "vat": "21.00", "day": "2026-01-05" });
        let sums = json!({ "4111": { "debit": "3.00" } });
        assert!(wrong(&seen, &json!({ "lines": [line], "sums": sums })).is_empty());
        for (lines, place) in [
            (
                json!([{ "vat": 21, "day": "2026-01-05" }]),
                "lines[].vat: integer, not string",
            ),
            (
                json!([{ "vat": null, "day": "2026-01-05" }]),
                "lines[].vat: null, not string",
            ),
            (
                json!([{ "vat": "21", "day": "2026-01-05" }]),
                "lines[].vat: a text that is not money",
            ),
            (
                json!([{ "vat": "21.00", "day": "05.01.2026" }]),
                "lines[].day: a text that is not date",
            ),
        ] {
            let value = json!({ "lines": lines, "sums": sums });
            assert_eq!(wrong(&seen, &value), [place]);
        }
        // The names of this object are data, but what stands under them is not.
        let value = json!({ "lines": [], "sums": { "4111": { "credit": "3.00" } } });
        assert_eq!(
            wrong(&seen, &value),
            ["sums.*.credit: new", "sums.*.debit: missing"]
        );
    }

    #[test]
    fn an_analytic_account_is_not_promised_as_a_number() {
        let seen = shape(&[json!({ "account": "401.00001", "price": "1.0000",
            "rate": "4.970000" })]);
        let schema = seen.schema(true);
        assert!(schema["properties"]["account"].get("format").is_none());
        assert_eq!(schema["properties"]["price"]["format"], "decimal");
        assert_eq!(schema["properties"]["rate"]["format"], "decimal");
    }

    #[test]
    fn where_only_nothing_was_seen_nothing_is_promised() {
        let seen = shape(&[json!({ "agent": null, "notes": [] })]);
        assert!(
            seen.schema(true)["properties"]["agent"]
                .get("type")
                .is_none()
        );
        let value = json!({ "agent": 7, "notes": [{ "text": "x" }] });
        assert!(wrong(&seen, &value).is_empty());
    }

    #[test]
    fn an_answer_of_another_form_is_found() {
        let json_answer = Known {
            given: Some(Shape::of(&json!({ "id": 1 }))),
            ..Known::default()
        };
        let file = Known {
            gives: Some("application/xml; charset=utf-8".to_owned()),
            ..Known::default()
        };
        let nothing = Known::default();
        let json = Some("application/json");
        assert!(json_answer.unknown(json, br#"{"id":2}"#).is_empty());
        assert!(file.unknown(Some("application/xml"), b"<a/>").is_empty());
        assert!(nothing.unknown(None, b"").is_empty());
        assert_eq!(json_answer.unknown(None, b""), ["the whole answer: empty"]);
        assert_eq!(
            file.unknown(json, b"{}"),
            ["the whole answer: JSON, of which nothing is known"]
        );
        assert_eq!(
            json_answer.unknown(Some("text/csv"), b"a"),
            ["the whole answer: a file of the kind text/csv"]
        );
        let text = contract::text("GET /x", Some(&json_answer), json, br#"{"nr":2}"#).unwrap();
        for part in ["GET /x", "nr: new", "id: missing", "join_shapes"] {
            assert!(text.contains(part), "{text}");
        }
        assert!(contract::text("GET /x", None, None, b"").is_some());
    }

    #[test]
    fn renewing_keeps_what_the_tests_do_not_reach_and_takes_out_what_is_no_longer_so() {
        let known = |value: Value| Known {
            given: Some(Shape::of(&value)),
            ..Known::default()
        };
        let mut before = known(json!([{ "id": 1, "vat": "1.00", "code": 4, "rare": "x" }]));
        before.join(known(json!([{ "id": 2, "vat": "1.00", "code": 4 }])));
        let kept = Shapes::from([
            ("GET /entries".to_owned(), before),
            ("GET /units".to_owned(), known(json!(["buc"]))),
            ("GET /groups/items".to_owned(), known(json!([{ "id": 1 }]))),
            ("GET /spv/status".to_owned(), known(json!({ "id": 1 }))),
        ]);
        let now = Shapes::from([(
            "GET /entries".to_owned(),
            known(json!([{ "id": 3, "vat_amount": "1.00", "code": "4" }])),
        )]);
        let (all, gone) = renewed(kept.clone(), now);
        assert_eq!(gone, ["GET /entries[].vat", "GET /entries[].code: number"]);
        let row = all["GET /entries"].given.as_ref().unwrap().schema(true);
        let names: Vec<&String> = row["items"]["properties"]
            .as_object()
            .unwrap()
            .keys()
            .collect();
        assert_eq!(names, ["code", "id", "rare", "vat_amount"]);
        assert_eq!(row["items"]["properties"]["code"]["type"], "string");
        assert_eq!(
            row["items"]["required"],
            json!(["code", "id", "vat_amount"])
        );
        assert_eq!(all["GET /units"], kept["GET /units"]);
        // The address of the router gives way to the one of the operation.
        assert!(all.contains_key("GET /groups/{category}") && all.len() == 3);
        // Renewing again with the same changes nothing.
        let again = renewed(all.clone(), Shapes::new()).0;
        assert_eq!(again, all);
    }

    #[test]
    fn names_that_are_data_do_not_become_fields() {
        let seen = shape(&[
            json!({ "5121": "1.00", "4111.A": "2.00" }),
            json!({ "vat": "3.00" }),
        ]);
        assert!(seen.fields.is_empty());
        assert_eq!(
            seen.schema(true)["additionalProperties"]["format"],
            "decimal"
        );
    }

    /// Renews `shapes.json` with what a run of the tests wrote:
    /// `LIBRECONTA_SHAPES_FROM=folder cargo test -- --ignored join_shapes`.
    #[test]
    #[ignore = "a tool, not a test"]
    fn join_shapes() {
        let folder = std::env::var("LIBRECONTA_SHAPES_FROM").unwrap();
        let mut now = Shapes::new();
        for file in std::fs::read_dir(&folder).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let part: Shapes = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            for (route, known) in part {
                now.entry(route).or_default().join(known);
            }
        }
        assert!(!now.is_empty(), "nothing was learned in {folder}");
        let place = concat!(env!("CARGO_MANIFEST_DIR"), "/src/api/v1/shapes.json");
        let kept: Shapes = serde_json::from_slice(&std::fs::read(place).unwrap()).unwrap();
        let (all, gone) = renewed(kept, now);
        let lines: Vec<String> = all
            .iter()
            .map(|(route, known)| {
                format!(
                    "{}: {}",
                    json!(route),
                    serde_json::to_string(known).unwrap()
                )
            })
            .collect();
        std::fs::write(place, format!("{{\n{}\n}}\n", lines.join(",\n"))).unwrap();
        for what in gone {
            println!("taken out: {what}");
        }
        println!("{} operations", all.len());
    }
}
