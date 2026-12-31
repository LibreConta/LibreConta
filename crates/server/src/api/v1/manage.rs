//! What an Admin does about the programs outside: their keys and the addresses for messages.
//! And the list "De aprobat", where any person decides about what an assistant asked for, with
//! the rights that the person has.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Router};
use blake2::{Blake2s256, Digest};
use libreconta_core::Error;
use libreconta_core::automation::{ApiKey, Approval, Automation, Webhook};
use libreconta_core::feed::EVENTS;
use libreconta_core::ledger::Ledger;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::access::{self, Identity};
use super::super::{Input, Shared, blocking, ok};
use super::{Call, Gateway, PREFIX, TABLE, in_thread, operation_of, stands_of, text};
use crate::hooks;

/// The secret of an address for messages, as the common libraries take it.
fn secret_text(secret: &[u8]) -> String {
    format!("whsec_{}", libreconta_core::base64::encode(secret))
}

type At = State<Arc<Gateway>>;

fn known(gateway: &Gateway, key: &ApiKey) -> Result<(), Error> {
    if gateway.auth.users().get(key.user)?.is_none() {
        return Err(Error::Refused(
            "Alegeți utilizatorul în numele căruia lucrează cheia",
        ));
    }
    let companies = super::lock(&gateway.companies);
    for code in &key.companies {
        companies.get(code)?;
    }
    Ok(())
}

async fn keys(State(gateway): At) -> Response {
    blocking(move || {
        let users: Vec<Value> = gateway
            .auth
            .users()
            .list()?
            .into_iter()
            .map(|u| json!({ "id": u.id, "name": u.name, "admin": u.admin }))
            .collect();
        ok(json!({ "keys": gateway.store().keys()?, "users": users }))
    })
    .await
}

async fn add_key(
    State(gateway): At,
    Extension(Identity(who)): Extension<Identity>,
    Input(key): Input<ApiKey>,
) -> Response {
    blocking(move || {
        known(&gateway, &key)?;
        let secret = format!("{PREFIX}{}", &access::secret()?[..48]);
        let hash = Blake2s256::digest(secret.as_bytes());
        let made = gateway.store().add_key(&key, &hash, &secret[..8])?;
        gateway.auth.record(&who.name, "cheie API nouă", &made.name);
        // The only time that the key itself is shown.
        ok(json!({ "key": made, "secret": secret }))
    })
    .await
}

async fn change_key(
    State(gateway): At,
    Extension(Identity(who)): Extension<Identity>,
    Path(id): Path<i64>,
    Input(key): Input<ApiKey>,
) -> Response {
    blocking(move || {
        known(&gateway, &key)?;
        let changed = gateway.store().change_key(id, &key)?;
        gateway
            .auth
            .record(&who.name, "cheie API modificată", &changed.name);
        ok(changed)
    })
    .await
}

#[derive(Deserialize)]
struct Stopped {
    stopped: bool,
}

async fn stop_key(
    State(gateway): At,
    Extension(Identity(who)): Extension<Identity>,
    Path(id): Path<i64>,
    Input(Stopped { stopped }): Input<Stopped>,
) -> Response {
    blocking(move || {
        let key = gateway.store().stop_key(id, stopped)?;
        let what = if stopped {
            "cheie API oprită"
        } else {
            "cheie API pornită"
        };
        gateway.auth.record(&who.name, what, &key.name);
        ok(key)
    })
    .await
}

async fn drop_key(
    State(gateway): At,
    Extension(Identity(who)): Extension<Identity>,
    Path(id): Path<i64>,
) -> Response {
    blocking(move || {
        let key = gateway.store().drop_key(id)?;
        gateway
            .auth
            .record(&who.name, "cheie API ștearsă", &key.name);
        ok(())
    })
    .await
}

async fn webhooks(State(gateway): At) -> Response {
    blocking(move || {
        let store = gateway.store();
        let mut list = Vec::new();
        for hook in store.webhooks()? {
            let mut shown = json!(hook);
            shown["failed"] = json!(
                store
                    .deliveries(hook.id)?
                    .iter()
                    .filter(|d| d.state == "failed")
                    .count()
            );
            list.push(shown);
        }
        ok(json!({ "webhooks": list, "events": EVENTS }))
    })
    .await
}

fn checked(gateway: &Gateway, hook: &Webhook) -> Result<(), Error> {
    hooks::allowed(&hook.url, gateway.network.settings().messages_inside)?;
    super::lock(&gateway.companies).get(&hook.company)?;
    if let Some(event) = hook
        .events
        .iter()
        .find(|e| !EVENTS.iter().any(|(known, _)| known == e))
    {
        return Err(Error::Invalid(format!("Evenimentul {event} nu există")));
    }
    Ok(())
}

/// From now on, not from the beginning of the books. When others listen already, the place
/// goes on by itself.
fn begin_here(gateway: &Gateway, store: &mut Automation, hook: &Webhook) -> Result<(), Error> {
    let others = store
        .webhooks()?
        .iter()
        .any(|w| w.id != hook.id && w.company == hook.company && !w.stopped);
    if !others {
        let place = super::lock(&gateway.companies)
            .ledger(&hook.company)?
            .place()?;
        store.queue(&hook.company, &json!(place).to_string(), &[])?;
    }
    Ok(())
}

async fn add_webhook(
    State(gateway): At,
    Extension(Identity(who)): Extension<Identity>,
    Input(hook): Input<Webhook>,
) -> Response {
    blocking(move || {
        checked(&gateway, &hook)?;
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret)
            .map_err(|_| Error::Refused("Sistemul nu poate genera numere aleatoare"))?;
        let mut store = gateway.store();
        let made = store.save_webhook(None, &hook, &secret)?;
        begin_here(&gateway, &mut store, &made)?;
        drop(store);
        gateway
            .auth
            .record(&who.name, "adresă pentru mesaje nouă", &made.url);
        // The only time that the secret is shown.
        let mut shown = json!(made);
        shown["secret"] = json!(secret_text(&secret));
        ok(shown)
    })
    .await
}

async fn change_webhook(
    State(gateway): At,
    Extension(Identity(who)): Extension<Identity>,
    Path(id): Path<i64>,
    Input(hook): Input<Webhook>,
) -> Response {
    blocking(move || {
        checked(&gateway, &hook)?;
        let mut store = gateway.store();
        let moved = store.webhook(id)?.company != hook.company;
        let saved = store.save_webhook(Some(id), &hook, &[])?;
        if moved {
            begin_here(&gateway, &mut store, &saved)?;
        }
        drop(store);
        gateway
            .auth
            .record(&who.name, "adresă pentru mesaje modificată", &saved.url);
        ok(saved)
    })
    .await
}

async fn stop_webhook(
    State(gateway): At,
    Extension(Identity(who)): Extension<Identity>,
    Path(id): Path<i64>,
    Input(Stopped { stopped }): Input<Stopped>,
) -> Response {
    blocking(move || {
        let mut store = gateway.store();
        let hook = store.webhook(id)?;
        if !stopped {
            begin_here(&gateway, &mut store, &hook)?;
        }
        let hook = store.stop_webhook(id, stopped)?;
        drop(store);
        let what = if stopped {
            "adresă pentru mesaje oprită"
        } else {
            "adresă pentru mesaje pornită"
        };
        gateway.auth.record(&who.name, what, &hook.url);
        ok(hook)
    })
    .await
}

async fn drop_webhook(
    State(gateway): At,
    Extension(Identity(who)): Extension<Identity>,
    Path(id): Path<i64>,
) -> Response {
    blocking(move || {
        let store = gateway.store();
        let hook = store.webhook(id)?;
        store.drop_webhook(id)?;
        drop(store);
        gateway
            .auth
            .record(&who.name, "adresă pentru mesaje ștearsă", &hook.url);
        ok(())
    })
    .await
}

async fn deliveries(State(gateway): At, Path(id): Path<i64>) -> Response {
    blocking(move || ok(gateway.store().deliveries(id)?)).await
}

async fn send_again(State(gateway): At, Path(id): Path<i64>) -> Response {
    blocking(move || {
        gateway.store().again(id)?;
        ok(())
    })
    .await
}

/// A message without meaning, to see that the other side hears it.
async fn try_webhook(State(gateway): At, Path(id): Path<i64>) -> Response {
    blocking(move || {
        let mut store = gateway.store();
        let hook = store.webhook(id)?;
        let place = store
            .place(&hook.company)?
            .unwrap_or_else(|| json!(libreconta_core::feed::Place::default()).to_string());
        let body = hooks::message("test", &hook.company, &json!({}));
        store.queue(&hook.company, &place, &[(id, "test".to_owned(), body)])?;
        ok(())
    })
    .await
}

/// What the lines to copy for an assistant are made of.
async fn places(
    State(gateway): At,
    Extension(network): Extension<crate::net::Network>,
) -> Response {
    blocking(move || {
        let data = super::lock(&gateway.companies).folder().to_owned();
        let data = std::path::absolute(data).map_err(Error::from)?;
        let program = crate::service::program().map_err(Error::from)?;
        // Without encryption only while the door of the office is really open.
        let address = network
            .address()
            .filter(|a| a.starts_with("https://") || network.heard_by_others());
        ok(json!({ "program": program, "data": data, "address": address }))
    })
    .await
}

/// What a person is asked, with the words of the operation.
fn may(gateway: &Gateway, who: &access::Account, asked: &Approval) -> bool {
    let (path, query) = asked.path.split_once('?').unwrap_or((&asked.path, ""));
    let Ok(method) = asked.method.parse() else {
        return false;
    };
    let Ok(operation) = TABLE.find(&method, path) else {
        return false;
    };
    access::may(
        who,
        &gateway.companies,
        operation.path,
        &asked.company,
        &method,
        operation.parameters(path),
        query,
        Some(asked.body.clone()),
    )
    .is_ok()
}

/// The documents that a request speaks of, as a person knows them.
fn about(ledger: &Ledger, asked: &Approval) -> Vec<String> {
    stands_of(asked)
        .iter()
        .filter(|stand| stand.table == "document")
        .filter_map(|stand| stand.key.parse::<i64>().ok())
        .take(50)
        .map(|id| match ledger.document_line(id) {
            Ok(line) => line,
            Err(_) => format!("documentul {id}, care nu mai există"),
        })
        .collect()
}

/// A mark of how everything stands that a request is about. The list of a person carries it,
/// and an approval counts only while it is the same.
fn mark(ledger: &Ledger, asked: &Approval) -> Result<String, Error> {
    let mut sum = Blake2s256::new();
    for stand in stands_of(asked) {
        ledger.tell_stand(&stand, &mut |bytes| sum.update(bytes))?;
    }
    Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

async fn approvals(State(gateway): At, Extension(Identity(who)): Extension<Identity>) -> Response {
    blocking(move || {
        let list = |waiting| -> Result<Vec<Value>, Error> {
            let mut all = gateway.store().approvals(waiting)?;
            all.retain(|asked| may(&gateway, &who, asked));
            let shown = all.iter().map(|asked| {
                let mut shown = json!(asked);
                if waiting
                    && let Ok(ledger) = super::lock(&gateway.companies).ledger(&asked.company)
                {
                    // The mark first: what changes while the lines are read counts as unseen.
                    shown["seen"] = json!(mark(&ledger, asked).ok());
                    shown["about"] = json!(about(&ledger, asked));
                }
                shown
            });
            Ok(shown.collect())
        };
        ok(json!({ "waiting": list(true)?, "decided": list(false)? }))
    })
    .await
}

async fn refuse(
    State(gateway): At,
    Extension(Identity(who)): Extension<Identity>,
    Path(id): Path<i64>,
) -> Response {
    blocking(move || {
        let asked = gateway.store().approval(id)?;
        if !may(&gateway, &who, &asked) {
            return Err(Error::Forbidden("această operație").into());
        }
        if !gateway.store().take(id, &who.name)? {
            return Err(Error::Refused("Altcineva a hotărât deja").into());
        }
        gateway
            .store()
            .decided(id, Some(("refused", &Value::Null)))?;
        gateway
            .auth
            .record(&who.name, "cerere de asistent refuzată", &asked.summary);
        ok(())
    })
    .await
}

#[derive(Deserialize)]
struct Seen {
    /// How the records stood when the list was shown.
    seen: String,
}

/// Does what the assistant asked for, in the name of the person and with the rights of the
/// person. A question of the program goes to the person, as on any screen.
async fn approve(
    State(gateway): At,
    Extension(Identity(who)): Extension<Identity>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Input(Seen { seen }): Input<Seen>,
) -> Response {
    let confirmed = text(&headers, "confirmed");
    let taken = {
        in_thread(&gateway, move |gateway| {
            let refused = |text: &str| {
                super::Reply::refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid", text)
            };
            let asked = gateway
                .store()
                .approval(id)
                .map_err(|e| refused(&e.to_string()))?;
            if !may(gateway, &who, &asked) {
                return Err(refused("Nu aveți dreptul să faceți această operație"));
            }
            let key = gateway
                .store()
                .key(asked.key)
                .map_err(|_| refused("Cheia asistentului a fost ștearsă"))?;
            if key.stopped {
                return Err(refused(
                    "Cheia asistentului a fost oprită. Ce a cerut nu se mai face",
                ));
            }
            if super::has_ended(&key) {
                return Err(refused(
                    "Cheia asistentului a expirat. Ce a cerut nu se mai face",
                ));
            }
            let body = if asked.body.is_null() {
                Bytes::new()
            } else {
                Bytes::from(asked.body.to_string())
            };
            let call = Call {
                key,
                method: asked.method.parse().unwrap_or_default(),
                company: asked.company.clone(),
                path: asked.path.clone(),
                kind: (!body.is_empty()).then(|| "application/json".to_owned()),
                body,
                confirmed,
                trial: false,
                approved: Some((*who).clone()),
            };
            let still = match operation_of(&asked).map(|o| gateway.may_ask(&call, o)) {
                Some(Err(Error::Refused(_))) | None => false,
                Some(Err(error)) => return Err(super::internal(error)),
                Some(Ok(())) => true,
            };
            let taken = gateway
                .store()
                .take(id, &who.name)
                .map_err(super::internal)?;
            if !taken {
                return Err(refused("Altcineva a hotărât deja, sau cererea a expirat"));
            }
            if !still {
                let said = "Cheia asistentului nu mai are dreptul pentru această cerere. Ce a cerut nu se mai face";
                let answer = json!({ "error": said });
                let store = gateway.store();
                store
                    .decided(id, Some(("failed", &answer)))
                    .map_err(super::internal)?;
                return Err(refused(said));
            }
            // It is taken, so no assistant changes the record from here on.
            let ledger = super::lock(&gateway.companies).ledger(&asked.company);
            if !ledger.is_ok_and(|l| mark(&l, &asked).is_ok_and(|now| now == seen)) {
                let store = gateway.store();
                store.decided(id, None).map_err(super::internal)?;
                return Err(refused(
                    "Înregistrarea s-a schimbat de când ați deschis lista. Deschideți din nou „De aprobat” și citiți-o",
                ));
            }
            Ok(call)
        })
        .await
    };
    let call = match taken {
        Ok(call) => call,
        Err(reply) => return reply.into_response(),
    };
    // It goes on also when the person closes the page in the middle of it.
    let done = tokio::spawn(async move {
        let reply = gateway.run(call).await;
        let state = match reply.status {
            StatusCode::CONFLICT => None,
            status if status.is_success() => Some("approved"),
            _ => Some("failed"),
        };
        let answer = reply.value();
        let noted = in_thread(&gateway, move |gateway| {
            gateway
                .store()
                .decided(id, state.map(|state| (state, &answer)))
                .map_err(super::internal)
        })
        .await;
        if let Err(error) = noted {
            return error;
        }
        reply
    });
    match done.await {
        Ok(reply) => reply.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// How many wait, for the number on the desktop.
async fn waiting(State(gateway): At, Extension(Identity(who)): Extension<Identity>) -> Response {
    blocking(move || {
        let all = gateway.store().approvals(true)?;
        ok(all.iter().filter(|a| may(&gateway, &who, a)).count())
    })
    .await
}

pub(in crate::api) fn routes(gateway: Arc<Gateway>) -> Router<Shared> {
    Router::new()
        .route("/api/automation/places", get(places))
        .route("/api/automation/keys", get(keys).post(add_key))
        .route(
            "/api/automation/keys/{id}",
            put(change_key).delete(drop_key),
        )
        .route("/api/automation/keys/{id}/stopped", put(stop_key))
        .route("/api/automation/webhooks", get(webhooks).post(add_webhook))
        .route(
            "/api/automation/webhooks/{id}",
            put(change_webhook).delete(drop_webhook),
        )
        .route("/api/automation/webhooks/{id}/stopped", put(stop_webhook))
        .route("/api/automation/webhooks/{id}/deliveries", get(deliveries))
        .route("/api/automation/webhooks/{id}/test", post(try_webhook))
        .route("/api/automation/deliveries/{id}/again", post(send_again))
        .route("/api/approvals", get(approvals))
        .route("/api/approvals/waiting", get(waiting))
        .route("/api/approvals/{id}", delete(refuse).post(approve))
        .with_state(gateway)
}
