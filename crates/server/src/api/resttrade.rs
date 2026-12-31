//! Routes of the trade functions of the third round.

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use chrono::{Local, NaiveDate};
use libreconta_core::Error;
use libreconta_core::associated::AssociatedInput;
use libreconta_core::d394::product_codes;
use libreconta_core::excise::SaleExcise;
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::PartnerKind;
use serde::Deserialize;

use super::route::{add_to, change, change_in, read, read_of, remove_in};
use super::{Shared, User, ok, with_ledger};

/// An old workbook of a few thousand rows.
const XLS_LIMIT: usize = 1024 * 1024;

#[derive(Deserialize)]
struct NoQuery {}

#[derive(Deserialize)]
struct Interval {
    from: NaiveDate,
    to: NaiveDate,
}

#[derive(Deserialize)]
struct NotesQuery {
    kind: Kind,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Suppliers,
    Customers,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route(
            "/partner-notes",
            read(|l, q: NotesQuery| {
                let kind = match q.kind {
                    Kind::Suppliers => PartnerKind::Supplier,
                    Kind::Customers => PartnerKind::Customer,
                };
                l.partner_notes(kind, Local::now().date_naive())
            }),
        )
        .route(
            "/documents/{id}/excise",
            read_of(|l, id, _: NoQuery| l.sale_excise(id)).merge(change(
                |l, user, id, excise: SaleExcise| {
                    // As the reference program: a typed excise has both accounts, else nothing would book it.
                    // An import keeps it without them until they are chosen on the sale.
                    let blank = excise.debit.trim().is_empty() || excise.credit.trim().is_empty();
                    if blank && !excise.amount.is_zero() {
                        return Err(Error::MissingField("Conturile de accize"));
                    }
                    l.save_sale_excise(user, id, &excise)
                },
            )),
        )
        .route(
            "/entry-currencies",
            read(|l, q: Interval| l.entry_currencies(q.from, q.to)),
        )
        .route(
            "/opening/turnover-entries",
            read(|l, _: NoQuery| l.turnover_entries()),
        )
        .route(
            "/reverse-codes",
            read(|_, _: NoQuery| Ok(product_codes().collect::<Vec<_>>())),
        )
        .route(
            "/documents/{id}/associated",
            read_of(|l, id, _: NoQuery| l.associated_invoices(id)).merge(add_to(
                |l, user, goods, input: AssociatedInput| {
                    l.save_associated(user, goods, None, &input)
                },
            )),
        )
        .route(
            "/documents/{id}/associated/{at}",
            change_in(|l, user, goods, id, input: AssociatedInput| {
                l.save_associated(user, goods, Some(id), &input)
            })
            .merge(remove_in(Ledger::delete_associated)),
        )
        .route(
            "/distributed-costs",
            read(|l, _: NoQuery| l.distributed_costs()),
        )
        .route(
            "/assets/import-xls",
            post(assets_from_xls).layer(DefaultBodyLimit::max(XLS_LIMIT)),
        )
}

async fn assets_from_xls(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    headers: HeaderMap,
    file: Bytes,
) -> Response {
    // This content type cannot be sent by another site without a preflight.
    let binary = headers
        .get(header::CONTENT_TYPE)
        .is_some_and(|kind| kind == "application/octet-stream");
    if !binary {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    with_ledger(
        shared,
        code,
        move |l| ok(l.import_assets_xls(&user, &file)?),
    )
    .await
}
