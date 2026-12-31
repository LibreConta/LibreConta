//! Routes of the master data of the trade module.

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{get, put};
use libreconta_core::Result;
use libreconta_core::catalog::{GroupCategory, barcode_from_code, sale_prices};
use libreconta_core::decimal::{Percent, Price};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::master::List;
use libreconta_core::partner::PartnerKind;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Input, Shared, User, ok, with_ledger};

/// List and add on the collection, change and delete on one record.
pub(super) fn resource<T, K>(
    path: &str,
    list: impl Fn(&Ledger) -> Result<Vec<T>> + Copy + Send + Sync + 'static,
    save: impl Fn(&mut Ledger, &Actor, Option<K>, &T) -> Result<T> + Copy + Send + Sync + 'static,
    remove: impl Fn(&mut Ledger, &Actor, K) -> Result<()> + Copy + Send + Sync + 'static,
) -> Router<Shared>
where
    T: Serialize + DeserializeOwned + Send + 'static,
    K: DeserializeOwned + Send + 'static,
{
    Router::new()
        .route(
            path,
            get(
                move |State(shared): State<Shared>, Path(code): Path<String>| {
                    with_ledger(shared, code, move |l| ok(list(l)?))
                },
            )
            .post(
                move |State(shared): State<Shared>,
                      Path(code): Path<String>,
                      User(user): User,
                      Input(record): Input<T>| {
                    with_ledger(shared, code, move |l| ok(save(l, &user, None, &record)?))
                },
            ),
        )
        .route(
            &format!("{path}/{{id}}"),
            put(
                move |State(shared): State<Shared>,
                      Path((code, id)): Path<(String, K)>,
                      User(user): User,
                      Input(record): Input<T>| {
                    with_ledger(shared, code, move |l| {
                        ok(save(l, &user, Some(id), &record)?)
                    })
                },
            )
            .delete(
                move |State(shared): State<Shared>,
                      Path((code, id)): Path<(String, K)>,
                      User(user): User| {
                    with_ledger(shared, code, move |l| ok(remove(l, &user, id)?))
                },
            ),
        )
}

pub fn routes() -> Router<Shared> {
    let mut router = Router::new()
        .merge(resource(
            "/agents",
            Ledger::agents,
            Ledger::save_agent,
            Ledger::delete_agent,
        ))
        .merge(resource(
            "/warehouses",
            Ledger::warehouses,
            Ledger::save_warehouse,
            Ledger::delete_warehouse,
        ))
        .merge(resource(
            "/items",
            Ledger::items,
            |l, user, id, item| {
                l.confirm_item(user, id, item)?;
                l.save_item(user, id, item)
            },
            Ledger::delete_item,
        ))
        .merge(resource(
            "/item-types",
            Ledger::item_types,
            |l, user, code: Option<String>, t| l.save_item_type(user, code.as_deref(), t),
            |l, user, code: String| l.delete_item_type(user, &code),
        ))
        .route("/next-code/{list}", get(next_code))
        .route("/barcode", get(barcode))
        .route("/item-price", get(item_price));
    for (path, kind) in [
        ("/suppliers", PartnerKind::Supplier),
        ("/customers", PartnerKind::Customer),
    ] {
        router = router.merge(resource(
            path,
            move |l| l.partners(kind),
            move |l, user, id, partner| {
                l.confirm_partner(user, kind, id, partner)?;
                l.save_partner(user, kind, id, partner)
            },
            move |l, user, id| l.delete_partner(user, kind, id),
        ));
    }
    for category in GroupCategory::ALL {
        router = router.merge(resource(
            &format!("/groups/{}", category.code()),
            move |l| l.groups(category),
            move |l, user, id, group| l.save_group(user, category, id, group),
            move |l, user, id| l.delete_group(user, category, id),
        ));
    }
    router
}

async fn next_code(
    State(shared): State<Shared>,
    Path((code, list)): Path<(String, List)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.next_code(list)?)).await
}

#[derive(Deserialize)]
struct BarcodeQuery {
    code: String,
}

async fn barcode(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<BarcodeQuery>,
) -> Response {
    with_ledger(shared, code, move |_| ok(barcode_from_code(&q.code)?)).await
}

/// Text, so that a typing mistake gets the program's own message.
#[derive(Deserialize)]
struct PriceQuery {
    vat: String,
    price: Option<String>,
    price_with_vat: Option<String>,
}

async fn item_price(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<PriceQuery>,
) -> Response {
    with_ledger(shared, code, move |_| {
        let read = |text: Option<String>| text.map(|t| t.parse::<Price>()).transpose();
        let vat: Percent = q.vat.parse()?;
        let (price, price_with_vat) = sale_prices(read(q.price)?, read(q.price_with_vat)?, vat)?;
        ok(json!({ "price": price, "price_with_vat": price_with_vat }))
    })
    .await
}
