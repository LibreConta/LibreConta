//! Routes of the purchase and sale tools, cheques and notes, statements, orders,
//! contracts, deferrals, the point of sale and the cash register files.

use std::collections::BTreeMap;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{MethodRouter, delete, get, put};
use chrono::{Local, NaiveDate};
use libreconta_core::Result;
use libreconta_core::account::Symbol;
use libreconta_core::cash_register::{FiscalSettings, Tender};
use libreconta_core::contract::{Contract, ContractType, Generation};
use libreconta_core::decimal::{Percent, Price, Quantity};
use libreconta_core::deferral::Deferral;
use libreconta_core::delivery::Taken;
use libreconta_core::discount::Discount;
use libreconta_core::document::Direction;
use libreconta_core::fiscal_drivers::{REGISTERS, RegisterPrograms};
use libreconta_core::instrument::{Changed, InstrumentFilter, NewInstrument, NewSettlement};
use libreconta_core::landed::Acquisition;
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::money::Money;
use libreconta_core::order::{OrderFilter, OrderHeader, OrderLineInput, OrderPick};
use libreconta_core::partner_rules::TradeOptions;
use libreconta_core::period::Month;
use libreconta_core::pos::{NewReceipt, ReceiptChange, ZReport};
use libreconta_core::purchase_tools::{Markup, PriceChoice, PricePanel, SalePrice};
use libreconta_core::revaluation::TradeStep;
use libreconta_core::serial::Serial;
use libreconta_core::statement::Matching;
use serde::{Deserialize, Serialize};

use super::documents::Nothing;
use super::route::{add, add_to, change, change_in, read, read_of, remove, remove_in, replace};
use super::{Input, Shared, User, ok, with_ledger};

fn today() -> NaiveDate {
    Local::now().date_naive()
}

#[derive(Deserialize)]
struct NoQuery {}

#[derive(Deserialize)]
struct Recent {
    #[serde(default)]
    recent: bool,
}

#[derive(Deserialize)]
struct Range {
    from: NaiveDate,
    to: NaiveDate,
    partner: Option<i64>,
    currency: Option<String>,
}

#[derive(Deserialize)]
struct Ids {
    ids: Vec<i64>,
}

#[derive(Deserialize)]
struct Devalidations {
    ids: Vec<i64>,
    #[serde(default)]
    delete_payments: bool,
}

/// What a document screen shows beside the lines.
#[derive(Serialize)]
struct Extras {
    allocations: BTreeMap<i64, Money>,
    /// For the receiving note of a purchase.
    acquisitions: BTreeMap<i64, Acquisition>,
    markups: Vec<Markup>,
    serials: BTreeMap<i64, Vec<Serial>>,
    activities: BTreeMap<i64, i64>,
    /// An unvalidated document can take lines of delivery notes or of orders.
    open_notes: bool,
    open_orders: bool,
}

fn extras(ledger: &mut Ledger, id: i64, _: NoQuery) -> Result<Extras> {
    let document = ledger.document(id)?;
    let lines = ledger.lines(id)?;
    let shares = ledger.allocations(id, &lines)?;
    let acquisitions = match document.header.direction {
        Direction::In => ledger.acquisitions(id, &lines)?,
        Direction::Out => Vec::new(),
    };
    let draft = !document.validated;
    Ok(Extras {
        allocations: lines
            .iter()
            .zip(shares)
            .filter(|(_, share)| !share.is_zero())
            .map(|(line, share)| (line.id, share))
            .collect(),
        acquisitions: lines.iter().map(|l| l.id).zip(acquisitions).collect(),
        markups: ledger.purchase_markups(&document)?,
        serials: ledger.serials(id)?,
        activities: ledger.line_activities(id)?,
        open_notes: draft && !ledger.open_note_lines(id, false)?.is_empty(),
        open_orders: draft && !ledger.open_order_lines(id)?.is_empty(),
    })
}

#[derive(Deserialize)]
struct Serials {
    serials: Vec<Serial>,
}

#[derive(Deserialize)]
struct Activity {
    activity: Option<i64>,
}

#[derive(Deserialize)]
struct SerialQuery {
    serial: String,
}

#[derive(Deserialize)]
struct ItemQuery {
    item: i64,
}

#[derive(Deserialize)]
struct Margin {
    /// The markup to propose a price with. The current prices when empty.
    percent: Option<Percent>,
}

#[derive(Serialize)]
struct Proposal {
    #[serde(flatten)]
    markup: Markup,
    proposed: Price,
}

fn price_panel(ledger: &mut Ledger, id: i64, _: NoQuery) -> Result<PricePanel> {
    ledger.price_panel(id)
}

fn sale_prices(ledger: &mut Ledger, id: i64, q: Margin) -> Result<Vec<Proposal>> {
    let document = ledger.document(id)?;
    ledger
        .purchase_markups(&document)?
        .into_iter()
        .map(|markup| {
            let proposed = match q.percent {
                Some(percent) => Ledger::price_for_markup(markup.cost, percent, markup.rate)?,
                None => markup.price_with_vat,
            };
            Ok(Proposal { markup, proposed })
        })
        .collect()
}

#[derive(Deserialize)]
struct PartnerAt {
    partner: i64,
    date: NaiveDate,
}

#[derive(Deserialize)]
struct Receipt {
    #[serde(default)]
    tender: Tender,
}

#[derive(Serialize)]
struct CommandFile {
    name: String,
    text: String,
}

/// The command file of a receipt. It is remembered: the e-invoice of the sale says so.
async fn print_receipt(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Query(q): Query<Receipt>,
) -> Response {
    with_ledger(shared, code, move |l| ok(receipt_file(l, id, q)?)).await
}

fn receipt_file(ledger: &mut Ledger, id: i64, q: Receipt) -> Result<CommandFile> {
    Ok(CommandFile {
        name: ledger
            .fiscal_settings()?
            .protocol
            .file_name(&id.to_string()),
        text: ledger.document_receipt(id, q.tender)?,
    })
}

/// The settings of the cash register, with the programs that serve each register.
#[derive(Serialize)]
struct FiscalView {
    #[serde(flatten)]
    settings: FiscalSettings,
    registers: &'static [RegisterPrograms],
}

#[derive(Deserialize)]
struct Account {
    account: Symbol,
}

#[derive(Deserialize)]
struct Late {
    date: NaiveDate,
    #[serde(default)]
    days: i64,
    partner: Option<i64>,
    from: Option<NaiveDate>,
    currency: Option<String>,
}

#[derive(Deserialize)]
struct Link {
    entry: i64,
    document: i64,
    amount: Money,
}

#[derive(Deserialize)]
struct Match {
    partner: Option<i64>,
    #[serde(default)]
    fifo: bool,
}

/// The statements of one side.
fn statements(prefix: &str, direction: Direction) -> Router<Shared> {
    // The handlers are plain functions, so the side is told by the path.
    macro_rules! on {
        ($direction:expr) => {
            Router::new()
                .route(
                    "/totals",
                    read(|l, q: Range| {
                        l.statement_totals($direction, q.from, q.to, q.currency.as_deref())
                    }),
                )
                .route(
                    "/page",
                    read(|l, q: Range| {
                        let partner = q.partner.unwrap_or_default();
                        let currency = q.currency.as_deref();
                        l.statement_partner_page($direction, partner, q.from, q.to, currency)
                    }),
                )
                .route(
                    "/overdue",
                    read(|l, q: Late| {
                        let currency = q.currency.as_deref();
                        l.overdue($direction, q.date, q.days, q.partner, q.from, currency)
                    }),
                )
                .route(
                    "/advances",
                    read(|l, q: Range| {
                        l.advances($direction, q.partner.unwrap_or_default(), q.from, q.to)
                    }),
                )
                .route(
                    "/advance-totals",
                    read(|l, q: Range| l.advance_totals($direction, q.from, q.to)),
                )
                .route(
                    "/notes",
                    read(|l, q: Range| l.delivery_notes($direction, q.partner, q.from, q.to)),
                )
                .route(
                    "/broken-links",
                    read(|l, _: NoQuery| l.broken_links($direction)),
                )
                .route(
                    "/matching",
                    add(|l, user, m: Match| {
                        let matching = Matching { fifo: m.fifo };
                        l.match_payments(user, $direction, m.partner, &matching)
                    }),
                )
        };
    }
    let routes = match direction {
        Direction::In => on!(Direction::In),
        Direction::Out => on!(Direction::Out),
    };
    Router::new().nest(prefix, routes)
}

#[derive(Serialize)]
struct StepState {
    month: Month,
    done: bool,
    due: bool,
}

fn deferral_state(l: &mut Ledger, _: NoQuery) -> Result<StepState> {
    let month = l.current_month()?;
    Ok(StepState {
        month,
        done: l.trade_step_done(month, TradeStep::Deferral)?,
        due: l.deferral_due(month)?,
    })
}

#[derive(Deserialize)]
struct Consumption {
    item: i64,
    quantity: Quantity,
}

#[derive(Deserialize)]
struct Invoice {
    date: NaiveDate,
    warehouse: Option<i64>,
}

#[derive(Deserialize)]
struct DueMonth {
    month: Month,
}

#[derive(Deserialize)]
struct Posting {
    ids: Vec<i64>,
    date: NaiveDate,
}

#[derive(Deserialize, Serialize)]
struct Setting {
    value: String,
}

#[derive(Deserialize)]
struct Key {
    key: String,
}

#[derive(Deserialize)]
struct LastReceipts {
    item: i64,
    warehouse: Option<i64>,
    /// Every receipt with pieces still in stock, instead of the last five.
    #[serde(default)]
    open: bool,
}

#[derive(Deserialize, Serialize)]
struct Employee {
    employee: Option<i64>,
}

#[derive(Deserialize)]
struct PriceChanges {
    warehouse: i64,
    date: NaiveDate,
    percent: Percent,
    #[serde(default)]
    decimals: u32,
}

fn stock() -> Router<Shared> {
    Router::new()
        .route(
            "/last-receipts",
            read(|l, q: LastReceipts| {
                let count = if q.open { 100 } else { 5 };
                l.last_receipts(q.item, q.warehouse, count, q.open)
            }),
        )
        .route(
            "/last-preset-price",
            read(|l, q: ItemQuery| l.last_preset_price(q.item)),
        )
        .route(
            "/stock-documents/{id}/employee",
            read_of(|l, id, _: NoQuery| {
                Ok(Employee {
                    employee: l.stock_employee(id)?,
                })
            })
            .merge(change(|l, user, id, e: Employee| {
                l.set_stock_employee(user, id, e.employee)
            })),
        )
        .route(
            "/price-change-generation",
            add(|l, user, p: PriceChanges| {
                l.generate_price_changes(user, p.warehouse, p.date, p.percent, p.decimals)
            }),
        )
}

fn documents() -> Router<Shared> {
    Router::new()
        .route("/documents/{id}/extras", read_of(extras))
        .route(
            "/documents/{id}/note-lines",
            read_of(|l, id, q: Recent| l.open_note_lines(id, q.recent)).merge(add_to(
                |l, user, id, taken: Vec<Taken>| l.take_from_notes(user, id, &taken),
            )),
        )
        .route(
            "/documents/{id}/order-lines",
            read_of(|l, id, _: NoQuery| l.open_order_lines(id)).merge(add_to(
                |l, user, id, picks: Vec<OrderPick>| l.take_from_orders(user, id, &picks),
            )),
        )
        .route(
            "/documents/{id}/discount-preview",
            add_to(|l, _, id, d: Discount| l.discount_shares(id, &d)),
        )
        .route(
            "/documents/{id}/discount",
            add_to(|l, user, id, d: Discount| l.apply_discount(user, id, &d)),
        )
        .route(
            "/documents/{id}/cost-documents",
            read_of(|l, id, _: NoQuery| l.cost_documents(id)).merge(change(
                |l, user, id, chosen: Ids| l.associate_costs(user, id, &chosen.ids),
            )),
        )
        .route(
            "/documents/{id}/lines/{line}/serials",
            change_in(|l, user, id, line, s: Serials| l.save_serials(user, id, line, &s.serials)),
        )
        .route(
            "/documents/{id}/lines/{line}/activity",
            change_in(|l, user, id, line, a: Activity| {
                l.set_line_activity(user, id, line, a.activity)
            }),
        )
        .route(
            "/stock-documents/{id}/serials",
            read_of(|l, id, _: NoQuery| l.stock_serials(id)),
        )
        .route(
            "/stock-documents/{id}/lines/{line}/serials",
            change_in(|l, user, id, line, s: Serials| {
                l.save_stock_serials(user, id, line, &s.serials)
            }),
        )
        .route(
            "/stock-documents/{id}/activities",
            read_of(|l, id, _: NoQuery| l.stock_line_activities(id)),
        )
        .route(
            "/stock-documents/{id}/lines/{line}/activity",
            change_in(|l, user, id, line, a: Activity| {
                l.set_stock_line_activity(user, id, line, a.activity)
            }),
        )
        .route(
            "/serials",
            read(|l, q: SerialQuery| l.find_serial(&q.serial)),
        )
        .route(
            "/available-serials",
            read(|l, q: ItemQuery| l.available_serials(q.item)),
        )
        .route(
            "/documents/{id}/vouchers",
            add_to(|l, user, id, _: Nothing| l.make_vouchers(user, id)),
        )
        .route("/documents/{id}/sale-prices", read_of(sale_prices))
        .route(
            "/items/{id}/price-panel",
            read_of(price_panel).merge(add_to(|l, user, id, c: PriceChoice| {
                l.save_price_panel(user, id, &c)
            })),
        )
        .route(
            "/sale-prices",
            add(|l, user, prices: Vec<SalePrice>| l.set_sale_prices(user, &prices)),
        )
        .route(
            "/documents/devalidation",
            add(|l, user, d: Devalidations| {
                l.devalidate_documents(user, &d.ids, d.delete_payments)
            }),
        )
        .route(
            "/documents/{id}/deferral-suggestions",
            read_of(|l, id, _: NoQuery| l.deferral_suggestions(id)),
        )
        .route(
            "/documents/{id}/asset-suggestions",
            read_of(|l, id, _: NoQuery| l.asset_suggestions(id)),
        )
        .route("/documents/{id}/receipt-file", get(print_receipt))
        .route(
            "/partner-defaults",
            read(|l, q: PartnerAt| l.partner_defaults(q.partner, q.date)),
        )
        .route(
            "/trade-options",
            read(|l, _: NoQuery| l.trade_options()).merge(replace(|l, user, o: TradeOptions| {
                l.save_trade_options(user, &o)
            })),
        )
}

fn instruments() -> Router<Shared> {
    Router::new()
        .route(
            "/instruments",
            read(|l, f: InstrumentFilter| l.instruments(&f)).merge(add(
                |l, user, new: NewInstrument| l.add_instrument(user, &new),
            )),
        )
        .route(
            "/instruments/{id}",
            remove(Ledger::delete_instrument).merge(put(
                move |State(shared): State<Shared>,
                      Path((code, id)): Path<(String, i64)>,
                      User(user): User,
                      Input(new): Input<Changed>| {
                    with_ledger(shared, code, move |l| {
                        ok(l.update_instrument(&user, id, &new)?)
                    })
                },
            )),
        )
        .route(
            "/instrument-alerts",
            read(|l, _: NoQuery| l.instrument_alerts(today())),
        )
        .route(
            "/instrument-settlements",
            read(|l, q: Account| l.instrument_settlements(&q.account)).merge(add(
                |l, user, new: NewSettlement| l.settle_instruments(user, &new),
            )),
        )
}

fn links() -> Router<Shared> {
    Router::new()
        .route(
            "/payment-links",
            add(|l, user, k: Link| l.link_payment(user, k.entry, k.document, k.amount)),
        )
        .route("/payment-links/{id}", remove(Ledger::unlink_payment))
}

fn orders() -> Router<Shared> {
    Router::new()
        .route(
            "/orders",
            read(|l, f: OrderFilter| l.orders(&f, today()))
                .merge(add(|l, user, h: OrderHeader| l.save_order(user, None, &h))),
        )
        .route(
            "/orders/{id}",
            read_of(|l, id, _: NoQuery| l.order(id, today()))
                .merge(change(|l, user, id, h: OrderHeader| {
                    l.save_order(user, Some(id), &h)
                }))
                .merge(remove(Ledger::delete_order)),
        )
        .route(
            "/orders/{id}/lines",
            add_to(|l, user, id, line: OrderLineInput| l.save_order_line(user, id, None, &line)),
        )
        .route(
            "/orders/{id}/lines/{line}",
            change_in(|l, user, id, line, input: OrderLineInput| {
                l.save_order_line(user, id, Some(line), &input)
            })
            .merge(remove_in(Ledger::delete_order_line)),
        )
        .route(
            "/orders/{id}/consumptions",
            add_to(|l, user, id, c: Consumption| {
                l.add_order_consumption(user, id, c.item, c.quantity)
            }),
        )
        .route(
            "/orders/{id}/consumptions/{line}",
            remove_in(Ledger::delete_order_consumption).merge(change_in(
                |l, user, order, id, c: Consumption| {
                    l.change_order_consumption(user, order, id, c.item, c.quantity)
                },
            )),
        )
        .route(
            "/orders/{id}/invoice",
            add_to(|l, user, id, i: Invoice| l.invoice_order(user, id, i.date, i.warehouse)),
        )
}

fn contracts() -> Router<Shared> {
    Router::new()
        .route(
            "/contract-types",
            read(|l, _: NoQuery| l.contract_types()).merge(add(|l, user, t: ContractType| {
                l.save_contract_type(user, None, &t)
            })),
        )
        .route(
            "/contract-types/{id}",
            change(|l, user, id, t: ContractType| l.save_contract_type(user, Some(id), &t))
                .merge(remove(Ledger::delete_contract_type)),
        )
        .route(
            "/contracts",
            read(|l, _: NoQuery| l.contracts()).merge(add(|l, user, c: Contract| {
                l.save_contract(user, None, &c, today())
            })),
        )
        .route(
            "/contracts/{id}",
            change(|l, user, id, c: Contract| l.save_contract(user, Some(id), &c, today()))
                .merge(remove(Ledger::delete_contract)),
        )
        .route(
            "/contracts/{id}/installments",
            read_of(|l, id, _: NoQuery| l.installment_rows(id, today())),
        )
        .route("/installments/{id}", remove(Ledger::delete_installment))
        .route(
            "/installments/{id}/penalty",
            add_to(|l, user, id, d: PenaltyDay| l.book_penalty(user, id, d.date)),
        )
        .route(
            "/order-status",
            read(|l, q: OrderStatusQuery| l.order_status(q.direction, q.from, q.to, today())),
        )
        .route(
            "/installments/due",
            add(|l, user, d: DueMonth| l.due_installments(user, d.month, today())),
        )
        .route(
            "/installments/invoices",
            add(|l, user, chosen: Vec<Generation>| l.invoice_installments(user, &chosen, today())),
        )
        .route(
            "/installments/printed",
            add(|l, user, chosen: Ids| l.mark_printed(user, &chosen.ids)),
        )
}

#[derive(Deserialize)]
struct PenaltyDay {
    date: NaiveDate,
}

#[derive(Deserialize)]
struct OrderStatusQuery {
    direction: Direction,
    from: NaiveDate,
    to: NaiveDate,
}

fn deferrals() -> Router<Shared> {
    Router::new()
        .route(
            "/deferrals",
            read(|l, _: NoQuery| l.deferrals())
                .merge(add(|l, user, d: Deferral| l.save_deferral(user, None, &d))),
        )
        .route(
            "/deferrals/{id}",
            change(|l, user, id, d: Deferral| l.save_deferral(user, Some(id), &d))
                .merge(remove(Ledger::delete_deferral)),
        )
        .route(
            "/deferral-closing",
            read(deferral_state)
                .merge(add(|l, user, _: Nothing| l.close_deferrals(user)))
                .merge(delete_deferrals()),
        )
        .route(
            "/deferral-closing/entries",
            read(|l, _: NoQuery| l.trade_step_entries(TradeStep::Deferral)),
        )
}

fn delete_deferrals() -> MethodRouter<Shared> {
    use axum::extract::{Path, State};

    use super::{User, ok, with_ledger};
    delete(
        |State(shared): State<Shared>, Path(code): Path<String>, User(user): User| {
            with_ledger(shared, code, move |l| ok(l.undo_deferrals(&user)?))
        },
    )
}

fn sale_point() -> Router<Shared> {
    Router::new()
        .route(
            "/pos/receipts",
            read(|l, _: NoQuery| l.pending_receipts())
                .merge(add(|l, user, r: NewReceipt| l.record_receipt(user, &r))),
        )
        .route(
            "/pos/receipts/{id}",
            remove(Ledger::delete_receipt).merge(change(|l, user, id, new: ReceiptChange| {
                l.change_receipt(user, id, &new)
            })),
        )
        .route(
            "/pos/receipts/{id}/receipt",
            add_to(|l, user, id, _: NoQuery| l.send_pending_receipt(user, id)),
        )
        .route(
            "/pos/posting",
            add(|l, user, p: Posting| l.post_receipts(user, &p.ids, p.date)),
        )
        .route(
            "/z-report",
            add(|l, user, z: ZReport| l.record_z_report(user, &z)),
        )
        .route(
            "/fiscal-settings",
            read(|l, _: NoQuery| {
                Ok(FiscalView {
                    settings: l.fiscal_settings()?,
                    registers: &REGISTERS,
                })
            })
            .merge(replace(|l, user, s: FiscalSettings| {
                l.save_fiscal_settings(user, &s)
            })),
        )
        .route(
            "/screen-settings",
            read(|l, q: Key| {
                Ok(Setting {
                    value: l.screen_setting(&q.key)?.unwrap_or_default(),
                })
            }),
        )
        .route("/screen-settings/labels", replace(save_labels))
}

fn save_labels(ledger: &mut Ledger, user: &Actor, setting: Setting) -> Result<()> {
    ledger.save_screen_setting(user, "labels", &setting.value)
}

pub fn routes() -> Router<Shared> {
    documents()
        .merge(stock())
        .merge(instruments())
        .merge(links())
        .merge(statements("/statement/in", Direction::In))
        .merge(statements("/statement/out", Direction::Out))
        .merge(orders())
        .merge(contracts())
        .merge(deferrals())
        .merge(sale_point())
}
