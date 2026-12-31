//! Two people on one record. Each page of a browser is a station with a name of its own, and
//! says with every change how old the data are that it shows. When somebody else has saved the
//! same record since, the user is asked before those changes are written over.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::{Body, to_bytes};
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use libreconta_core::Error;
use serde_json::Value;

use super::{Failure, access};

const STATION: &str = "station";
const SEEN: HeaderName = HeaderName::from_static("seen");
/// How many changes are kept in mind. The oldest half goes when there are more.
const KEPT: usize = 20_000;
/// The largest body of a list, where the record is named inside.
const BODY: usize = 1024 * 1024;
/// What names the record inside the body of a route without a number.
const NAMES: [&str; 13] = [
    "code", "symbol", "account", "currency", "id", "partner", "item", "employee", "date", "month",
    "year", "kind", "key",
];

struct Change {
    turn: u64,
    station: String,
    user: String,
    at: String,
}

struct Changes {
    /// Goes up with every change. It starts at the time of the start, so what a page saw
    /// before the program was started again is older than everything since.
    turn: u64,
    last: HashMap<String, Change>,
}

#[derive(Clone)]
pub(super) struct Stations(Arc<Mutex<Changes>>);

impl Stations {
    pub(super) fn new() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0));
        Stations(Arc::new(Mutex::new(Changes {
            turn: now,
            last: HashMap::new(),
        })))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Changes> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn turn(&self) -> u64 {
        self.lock().turn
    }

    /// Notes a change that is about to be made, or gives the question to ask before it. The
    /// change before it comes back, for one that then fails.
    fn enter(
        &self,
        record: &str,
        by: Change,
        seen: Option<u64>,
        agreed: impl FnOnce(&str) -> bool,
    ) -> Result<Option<Change>, String> {
        let mut changes = self.lock();
        if let (Some(last), Some(seen)) = (changes.last.get(record), seen)
            && last.turn > seen
            && last.station != by.station
        {
            let question = format!(
                "Între timp {} a modificat aceeași înregistrare, la ora {}. Dacă mergeți mai \
                 departe, modificările acelea se pierd. Continuați?",
                last.user, last.at
            );
            if !agreed(&question) {
                return Err(question);
            }
        }
        changes.turn += 1;
        let turn = changes.turn;
        if changes.last.len() >= KEPT {
            let mut turns: Vec<u64> = changes.last.values().map(|c| c.turn).collect();
            turns.sort_unstable();
            let middle = turns[turns.len() / 2];
            changes.last.retain(|_, change| change.turn > middle);
        }
        Ok(changes
            .last
            .insert(record.to_owned(), Change { turn, ..by }))
    }

    /// The change was refused, so what was there before it counts again.
    fn undo(&self, record: &str, before: Option<Change>) {
        let mut changes = self.lock();
        match before {
            Some(before) => changes.last.insert(record.to_owned(), before),
            None => changes.last.remove(record),
        };
    }
}

fn text(headers: &HeaderMap, name: &str) -> Option<String> {
    Some(headers.get(name)?.to_str().ok()?.to_owned())
}

/// The path, and what the body names when the path is that of a whole list.
fn record(path: &str, body: Option<&Value>) -> String {
    let mut record = path.to_owned();
    for name in NAMES {
        match body.and_then(|b| b.get(name)) {
            Some(Value::String(value)) => record.push_str(&format!("|{name}={value}")),
            Some(Value::Number(value)) => record.push_str(&format!("|{name}={value}")),
            _ => {}
        }
    }
    record
}

/// Stands behind [`access::enforce`], which says who the user is.
pub(super) async fn watch(
    State(stations): State<Stations>,
    request: Request,
    next: Next,
) -> Response {
    let changing = matches!(*request.method(), Method::PUT | Method::DELETE);
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|route| route.as_str().to_owned())
        .unwrap_or_default();
    if !route.starts_with("/api/companies") {
        return next.run(request).await;
    }
    // Before the data are read, so that a change made meanwhile counts as not seen.
    let turn = stations.turn();
    if !changing {
        let mut response = next.run(request).await;
        if let Ok(value) = HeaderValue::from_str(&turn.to_string()) {
            response.headers_mut().insert(SEEN, value);
        }
        return response;
    }
    let of_a_list = route.matches('{').count() < 2;
    let (parts, body) = request.into_parts();
    let (body, named) = if of_a_list {
        let Ok(bytes) = to_bytes(body, BODY).await else {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        let named: Option<Value> = serde_json::from_slice(&bytes).ok();
        (Body::from(bytes), named)
    } else {
        (body, None)
    };
    let record = record(parts.uri.path(), named.as_ref());
    let by = Change {
        turn: 0,
        station: text(&parts.headers, STATION).unwrap_or_default(),
        user: parts
            .extensions
            .get::<access::Identity>()
            .map(|access::Identity(user)| user.name.clone())
            .unwrap_or_default(),
        at: chrono::Local::now().format("%H:%M").to_string(),
    };
    let seen = text(&parts.headers, SEEN.as_str()).and_then(|t| t.parse().ok());
    let answered = text(&parts.headers, "confirmed").unwrap_or_default();
    let agreed = |question: &str| {
        let key = libreconta_core::question::key(question);
        answered
            .split(',')
            .any(|k| k.trim() == "1" || k.trim() == key)
    };
    let before = match stations.enter(&record, by, seen, agreed) {
        Ok(before) => before,
        Err(question) => return Failure(Error::Confirm(question)).into_response(),
    };
    let response = next.run(Request::from_parts(parts, body)).await;
    if !response.status().is_success() {
        stations.undo(&record, before);
    }
    response
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn by(station: &str, user: &str) -> Change {
        Change {
            turn: 0,
            station: station.to_owned(),
            user: user.to_owned(),
            at: "14:35".to_owned(),
        }
    }

    #[test]
    fn only_the_changes_of_others_since_then_are_asked_about() {
        let stations = Stations::new();
        let seen = Some(stations.turn());
        let no = |_: &str| false;
        assert!(stations.enter("/a/1", by("1", "ANA"), seen, no).is_ok());
        // The same page again, another record, and an answer without data.
        assert!(stations.enter("/a/1", by("1", "ANA"), seen, no).is_ok());
        assert!(stations.enter("/a/2", by("2", "DAN"), seen, no).is_ok());
        assert!(stations.enter("/a/1", by("2", "DAN"), None, no).is_ok());

        let question = stations.enter("/a/1", by("1", "ANA"), seen, no).err();
        assert!(question.unwrap().contains("DAN a modificat"));
        // A page that was drawn after the change, or a user who said yes.
        let now = Some(stations.turn());
        assert!(stations.enter("/a/1", by("1", "ANA"), now, no).is_ok());
        assert!(
            stations
                .enter("/a/1", by("2", "DAN"), seen, |_| true)
                .is_ok()
        );
    }

    #[test]
    fn a_change_that_failed_does_not_count() {
        let stations = Stations::new();
        let seen = Some(stations.turn());
        let no = |_: &str| false;
        let before = stations.enter("/a/1", by("1", "ANA"), seen, no).unwrap();
        stations.undo("/a/1", before);
        assert!(stations.enter("/a/1", by("2", "DAN"), seen, no).is_ok());
    }

    #[test]
    fn a_record_of_a_whole_list_is_named_in_the_body() {
        let body = serde_json::json!({ "symbol": "401", "name": "x", "year": 2026 });
        assert_eq!(
            record("/accounts", Some(&body)),
            "/accounts|symbol=401|year=2026"
        );
    }
}
