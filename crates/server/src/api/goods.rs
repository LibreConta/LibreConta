//! Routes of the stock features besides the documents themselves: spreadsheets, lots,
//! production cycles and costs, stocktaking and transfer choices, pictures and printouts.

use std::collections::BTreeMap;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use chrono::NaiveDate;
use libreconta_core::codes::{CodeList, search_codes};
use libreconta_core::decimal::Price;
use libreconta_core::import_file::{FILE_LIMIT, FileData, field_name, read};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::lots::{Chosen, ItemFlags, Lot};
use libreconta_core::money::Money;
use libreconta_core::opening_stock::NewOpeningLine;
use libreconta_core::period::Month;
use libreconta_core::production::{Alternative, RecipeCard};
use libreconta_core::production_order::{PRODUCT_FIELDS, ProductionImportOptions, ProductionOrder};
use libreconta_core::serial::{Serial, read_serials};
use libreconta_core::stock_doc::StockHeader;
use libreconta_core::stock_extra::IMAGE_LIMIT;
use libreconta_core::stock_import::{
    LINE_FIELDS, OPENING_FIELDS, OpeningOptions, opening_template,
};
use libreconta_core::stock_rules::CountType;
use libreconta_core::{Error, Result};
use serde::Deserialize;
use serde_json::json;

use super::documents::Nothing;
use super::route::{add, add_to, change, read as reading, remove, replace};
use super::{Input, Shared, User, ok, with_companies, with_ledger};

const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

#[derive(Deserialize)]
struct FileQuery {
    file: String,
    /// `OpeningOptions`, or the mapping of the columns, as JSON.
    #[serde(default)]
    options: String,
}

#[derive(Deserialize)]
struct TakeOver {
    source: String,
    #[serde(default)]
    month: Option<Month>,
}

#[derive(Deserialize)]
struct Cost {
    id: Option<i64>,
    date: NaiveDate,
    name: String,
    value: Money,
}

#[derive(Deserialize)]
struct Kind {
    kind: Option<CountType>,
}

#[derive(Deserialize)]
struct NewPrice {
    price: Option<Price>,
    value: Option<Money>,
}

#[derive(Deserialize)]
struct Serials {
    serials: Vec<Serial>,
}

#[derive(Deserialize)]
struct Project {
    project: Option<i64>,
}

#[derive(Deserialize)]
struct NoQuery {}

#[derive(Deserialize)]
struct Closing {
    date: NaiveDate,
}

#[derive(Deserialize)]
struct Start {
    month: Month,
}

#[derive(Deserialize)]
struct CodeQuery {
    list: CodeList,
    #[serde(default)]
    query: String,
}

#[derive(Deserialize)]
struct SoldQuery {
    warehouse: i64,
    date: NaiveDate,
}

#[derive(Deserialize)]
struct AvailableQuery {
    item: i64,
    warehouse: i64,
}

#[derive(Deserialize)]
struct Interval {
    from: NaiveDate,
    to: NaiveDate,
}

#[derive(Deserialize)]
struct ItemQuery {
    item: i64,
}

#[derive(Deserialize)]
struct PriceQuery {
    item: i64,
    date: NaiveDate,
}

#[derive(Deserialize)]
struct Setting {
    value: String,
}

pub fn routes() -> Router<Shared> {
    let files = Router::new()
        .route("/goods/opening-stock", post(import_opening))
        .route("/goods/columns", post(columns))
        .route("/goods/serials", post(file_serials))
        .route("/goods/productions", post(import_productions))
        .route("/stock-documents/{id}/import", post(import_lines))
        .route("/goods/images/{name}", put(save_image))
        .layer(DefaultBodyLimit::max(FILE_LIMIT + 1));
    Router::new()
        .route("/goods/opening-stock/template", get(template))
        .route("/goods/opening-stock/take-over", post(take_over))
        .route("/stock-documents/{id}/count-sheet", get(count_sheet))
        .route("/stock-documents/{id}/goods", get(stock_extras))
        .route("/stock-documents/{id}/production-costs", post(save_cost))
        .route(
            "/stock-documents/{id}/production-costs/{line}",
            delete(delete_cost),
        )
        .route(
            "/stock-documents/{id}/consumption-validation",
            post(validate_consumption).delete(devalidate_consumption),
        )
        .route("/stock-documents/{id}/alternatives", post(substitute))
        .route("/stock-documents/{id}/count-type", put(count_type))
        .route("/stock-documents/{id}/product-lot", put(product_lot))
        .route(
            "/stock-documents/{id}/product-serials",
            get(product_serials).put(save_product_serials),
        )
        .route(
            "/stock-documents/{id}/lines/{line}/transfer-price",
            put(transfer_price),
        )
        .route(
            "/stock-documents/{id}/lines/{line}/stock-choice",
            put(stock_choice),
        )
        .route(
            "/stock-documents/{id}/lines/{line}/project",
            put(stock_project),
        )
        .route("/documents/{id}/goods", get(document_extras))
        .route(
            "/documents/{id}/lines/{line}/stock-choice",
            put(line_choice),
        )
        .route("/documents/{id}/lines/{line}/project", put(line_project))
        .route(
            "/goods/item-flags",
            reading(|l, _: NoQuery| l.item_flags())
                .merge(replace(|l, user, f: ItemFlags| l.save_item_flags(user, &f))),
        )
        .route("/documents/{id}/open-discharges", get(open_discharges))
        .route("/documents/{id}/lines/{line}/discharge", get(discharge))
        .route(
            "/stock-documents/{id}/open-discharges",
            get(open_stock_discharges),
        )
        .route(
            "/stock-documents/{id}/lines/{line}/discharge",
            get(stock_discharge),
        )
        .route(
            "/production-orders",
            reading(|l, q: Interval| {
                Ok(json!({
                    "orders": l.production_orders(q.from, q.to)?,
                    "notes": l.orders_of_notes()?,
                }))
            })
            .merge(add(|l, user, o: ProductionOrder| {
                l.save_production_order(user, None, &o)
            })),
        )
        .route(
            "/production-orders/{id}",
            change(|l, user, id, o: ProductionOrder| l.save_production_order(user, Some(id), &o))
                .merge(remove(Ledger::delete_production_order)),
        )
        .route(
            "/production-orders/{id}/notes",
            add_to(|l, user, id, h: StockHeader| l.add_handover(user, id, &h)),
        )
        .route(
            "/production-orders/{id}/closing",
            add_to(|l, user, id, c: Closing| l.close_production_order(user, id, c.date))
                .merge(remove(Ledger::reopen_production_order)),
        )
        .route("/opening-stock", reading(|l, _: NoQuery| l.opening_stock()))
        .route(
            "/opening-stock/lines",
            add(|l, user, new: NewOpeningLine| l.save_opening_line(user, None, &new)),
        )
        .route(
            "/opening-stock/lines/{id}",
            change(|l, user, id, new: NewOpeningLine| l.save_opening_line(user, Some(id), &new))
                .merge(remove(Ledger::delete_opening_line)),
        )
        .route(
            "/opening-stock/month",
            replace(|l, user, s: Start| l.set_opening_month(user, s.month)),
        )
        .route(
            "/opening-stock/validation",
            add(|l, user, _: Nothing| l.validate_opening_stock(user)),
        )
        .route(
            "/opening-stock/devalidation",
            add(|l, user, _: Nothing| l.devalidate_opening_stock(user)),
        )
        .route(
            "/goods/lots",
            reading(|l, q: ItemQuery| l.lots(q.item)).merge(replace(|l, user, lot: Lot| {
                l.save_lot(user, &lot).map(|_| ())
            })),
        )
        .route("/goods/lots/{id}", delete(delete_lot))
        .route(
            "/goods/available",
            reading(|l, q: AvailableQuery| l.available(q.item, q.warehouse)),
        )
        .route(
            "/goods/price-changes",
            reading(|l, q: Interval| l.price_changes(q.from, q.to)),
        )
        .route(
            "/goods/price-differences",
            reading(|l, q: SoldQuery| l.sold_prices(q.warehouse, q.date)),
        )
        .route("/goods/recipes", reading(|l, _: NoQuery| l.recipe_cards()))
        .route(
            "/items/{id}/recipe-card",
            get(recipe_card).put(save_recipe_card),
        )
        .route(
            "/goods/general-prices",
            reading(|l, q: ItemQuery| l.general_prices(q.item)),
        )
        .route(
            "/goods/currency-price",
            reading(|l, q: PriceQuery| {
                let (rate, price) = l.currency_price(q.item, q.date)?;
                Ok(json!({ "rate": rate, "price": price }))
            }),
        )
        .route(
            "/goods/codes",
            reading(|_, q: CodeQuery| Ok(search_codes(q.list, &q.query))),
        )
        .route("/pos/deposits", reading(|l, _: NoQuery| l.sgr_deposits()))
        .route(
            "/items/{id}/alternatives",
            get(alternatives).put(save_alternatives),
        )
        .route("/goods/images/{name}", get(image).delete(delete_image))
        .route("/goods/settings/{key}", put(save_setting))
        .merge(files)
}

/// A form of another web site cannot send this type.
fn not_a_file(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .is_none_or(|k| k != "application/octet-stream")
}

fn options<T: Default + serde::de::DeserializeOwned>(text: &str) -> Result<T> {
    if text.is_empty() {
        return Ok(T::default());
    }
    serde_json::from_str(text)
        .map_err(|_| Error::Invalid("Opțiunile importului nu sunt valide".to_owned()))
}

/// Reads an uploaded file and hands it to the ledger.
async fn with_file<F>(
    shared: Shared,
    code: String,
    headers: HeaderMap,
    name: String,
    body: Bytes,
    work: F,
) -> Response
where
    F: FnOnce(&mut Ledger, FileData) -> super::Answer + Send + 'static,
{
    if not_a_file(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    with_ledger(shared, code, move |l| work(l, read(&name, &body)?)).await
}

/// The columns of a file and the fields they can go to.
async fn columns(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<FileQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    with_file(shared, code, headers, q.file, body, |_, data| {
        // A column named like a field is proposed for it.
        let proposed: BTreeMap<&str, &str> = data
            .columns
            .iter()
            .filter_map(|c| {
                let own = field_name(c);
                let field = OPENING_FIELDS
                    .iter()
                    .chain(&LINE_FIELDS)
                    .chain(&PRODUCT_FIELDS)
                    .find(|f| field_name(f) == own)?;
                Some((c.as_str(), *field))
            })
            .collect();
        ok(json!({
            "columns": data.columns,
            "fields": OPENING_FIELDS,
            "line_fields": LINE_FIELDS,
            "product_fields": PRODUCT_FIELDS,
            "proposed": proposed,
            "records": data.records.len(),
        }))
    })
    .await
}

/// The serial numbers of a file, for the table where the user checks and saves them.
async fn file_serials(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<FileQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    with_file(shared, code, headers, q.file, body, |_, data| {
        ok(read_serials(&data)?)
    })
    .await
}

/// Production notes from a list of products.
async fn import_productions(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Query(q): Query<FileQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let chosen = q.options;
    with_file(shared, code, headers, q.file, body, move |l, data| {
        let chosen: ProductionImportOptions = options(&chosen)?;
        let today = chrono::Local::now().date_naive();
        ok(l.import_productions(&user, &data, &chosen, today)?)
    })
    .await
}

async fn import_opening(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Query(q): Query<FileQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let chosen = q.options;
    with_file(shared, code, headers, q.file, body, move |l, data| {
        let chosen: OpeningOptions = options(&chosen)?;
        ok(l.import_opening_stock(&user, &data, &chosen)?)
    })
    .await
}

async fn import_lines(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Query(q): Query<FileQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let mapping = q.options;
    with_file(shared, code, headers, q.file, body, move |l, data| {
        let mapping: BTreeMap<String, String> = options(&mapping)?;
        ok(l.import_stock_lines(&user, id, &data, &mapping)?)
    })
    .await
}

fn download(bytes: Vec<u8>, kind: &str, name: &str) -> Response {
    (
        [
            (header::CONTENT_TYPE, kind.to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
        ],
        bytes,
    )
        .into_response()
}

async fn template(Path(_code): Path<String>) -> Response {
    match opening_template() {
        Ok(bytes) => download(bytes, XLSX, "macheta-stocuri.xlsx"),
        Err(error) => super::Failure::from(error).into_response(),
    }
}

async fn take_over(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(from): Input<TakeOver>,
) -> Response {
    with_companies(shared, move |c| {
        ok(c.take_over_stock(&user, &code, &from.source, from.month)?)
    })
    .await
}

async fn count_sheet(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        Ok(download(l.count_sheet(id)?, XLSX, "inventar.xlsx"))
    })
    .await
}

/// What a stock document has besides its lines.
async fn stock_extras(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(json!({
            "production": l.production_info(id)?,
            "substitutions": l.substitutions(id)?,
            "short": l.short_lines(id)?,
            "count_type": l.count_type(id)?,
            "transfer_prices": l.transfer_prices(id)?,
            "choices": l.line_choices(id, true)?,
            "product": l.product_choice(id)?,
            "projects": l.line_projects(id, true)?,
        }))
    })
    .await
}

async fn document_extras(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(json!({
            "choices": l.line_choices(id, false)?,
            "projects": l.line_projects(id, false)?,
        }))
    })
    .await
}

async fn save_cost(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(cost): Input<Cost>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_production_cost(&user, id, cost.id, cost.date, &cost.name, cost.value)?)
    })
    .await
}

async fn delete_cost(
    State(shared): State<Shared>,
    Path((code, id, line)): Path<(String, i64, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_production_cost(&user, id, line)?)
    })
    .await
}

async fn validate_consumption(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.validate_consumption(&user, id)?),
    )
    .await
}

async fn devalidate_consumption(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.devalidate_consumption(&user, id)?)
    })
    .await
}

async fn substitute(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.substitute(&user, id)?)).await
}

async fn count_type(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(body): Input<Kind>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.set_count_type(&user, id, body.kind)?)
    })
    .await
}

async fn product_lot(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(chosen): Input<Chosen>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.choose_product_lot(&user, id, &chosen)?)
    })
    .await
}

async fn product_serials(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.product_serials(id)?)).await
}

async fn save_product_serials(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(body): Input<Serials>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_product_serials(&user, id, &body.serials)?)
    })
    .await
}

async fn transfer_price(
    State(shared): State<Shared>,
    Path((code, id, line)): Path<(String, i64, i64)>,
    User(user): User,
    Input(new): Input<NewPrice>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.set_transfer_price(&user, id, line, new.price, new.value)?)
    })
    .await
}

async fn stock_choice(
    State(shared): State<Shared>,
    Path((code, id, line)): Path<(String, i64, i64)>,
    User(user): User,
    Input(chosen): Input<Chosen>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.choose_stock_line(&user, id, line, &chosen)?)
    })
    .await
}

/// The lines whose lots or receipts have to be chosen before the validation.
async fn open_discharges(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.open_discharges(id, false)?)).await
}

async fn open_stock_discharges(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.open_discharges(id, true)?)).await
}

async fn discharge(
    State(shared): State<Shared>,
    Path((code, id, line)): Path<(String, i64, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.discharge(id, line, false)?)).await
}

/// Line 0 is the product of a disassembly.
async fn stock_discharge(
    State(shared): State<Shared>,
    Path((code, id, line)): Path<(String, i64, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.discharge(id, line, true)?)).await
}

async fn delete_lot(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_lot(&user, id)?)).await
}

async fn line_choice(
    State(shared): State<Shared>,
    Path((code, id, line)): Path<(String, i64, i64)>,
    User(user): User,
    Input(chosen): Input<Chosen>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.choose_line(&user, id, line, &chosen)?)
    })
    .await
}

async fn stock_project(
    State(shared): State<Shared>,
    Path((code, id, line)): Path<(String, i64, i64)>,
    User(user): User,
    Input(body): Input<Project>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.set_line_project(&user, id, true, line, body.project)?)
    })
    .await
}

async fn line_project(
    State(shared): State<Shared>,
    Path((code, id, line)): Path<(String, i64, i64)>,
    User(user): User,
    Input(body): Input<Project>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.set_line_project(&user, id, false, line, body.project)?)
    })
    .await
}

async fn recipe_card(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.recipe_card(id)?)).await
}

async fn save_recipe_card(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(card): Input<RecipeCard>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_recipe_card(&user, id, &card)?)
    })
    .await
}

async fn alternatives(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.recipe_alternatives(id)?)).await
}

async fn save_alternatives(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(list): Input<Vec<Alternative>>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_recipe_alternatives(&user, id, &list)?)
    })
    .await
}

async fn image(
    State(shared): State<Shared>,
    Path((code, name)): Path<(String, String)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        Ok(match l.goods_image(&name)? {
            Some((kind, data)) => ([(header::CONTENT_TYPE, kind)], data).into_response(),
            None => StatusCode::NO_CONTENT.into_response(),
        })
    })
    .await
}

async fn save_image(
    State(shared): State<Shared>,
    Path((code, name)): Path<(String, String)>,
    User(user): User,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if not_a_file(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    if body.len() > IMAGE_LIMIT {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    with_ledger(shared, code, move |l| {
        ok(l.save_goods_image(&user, &name, &body)?)
    })
    .await
}

async fn delete_image(
    State(shared): State<Shared>,
    Path((code, name)): Path<(String, String)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_goods_image(&user, &name)?)
    })
    .await
}

fn put_setting(ledger: &mut Ledger, user: &Actor, key: &str, value: &str) -> Result<()> {
    if !matches!(key, "warranty" | "offers") {
        return Err(Error::UnknownRecord("Setarea"));
    }
    ledger.save_screen_setting(user, key, value)
}

async fn save_setting(
    State(shared): State<Shared>,
    Path((code, key)): Path<(String, String)>,
    User(user): User,
    Input(setting): Input<Setting>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(put_setting(l, &user, &key, &setting.value)?)
    })
    .await
}
