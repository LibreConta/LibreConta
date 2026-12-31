//! Routes of foreign currency: rates, documents, payments, registers and revaluation.

use std::collections::BTreeMap;

use axum::Router;
use axum::extract::{Path, State};
use axum::routing::delete;
use chrono::NaiveDate;
use libreconta_core::Result;
use libreconta_core::account::Symbol;
use libreconta_core::currency::Rate;
use libreconta_core::document::{Direction, DocumentFilter};
use libreconta_core::fx::{
    DocumentFx, FxDocument, FxHeader, FxLineView, NewFxLine, TariffPosition,
};
use libreconta_core::fx_treasury::{FxCashLine, FxPayment, FxSettlement};
use libreconta_core::ledger::Ledger;
use libreconta_core::money::Money;
use libreconta_core::period::Month;
use libreconta_core::revaluation::{RevaluationRow, TradeStep};
use libreconta_core::treasury::Payment;
use serde::{Deserialize, Serialize};

use super::documents::Nothing;
use super::route::{add, add_to, change, change_in, read, read_of, remove_in, replace};
use super::{Shared, User, ok, with_ledger};

#[derive(Deserialize)]
struct NoQuery {}

#[derive(Deserialize)]
struct CurrencyQuery {
    currency: Option<String>,
}

#[derive(Deserialize)]
struct RateInput {
    currency: String,
    date: NaiveDate,
    rate: Rate,
}

#[derive(Deserialize)]
struct RateDay {
    currency: String,
    date: NaiveDate,
}

#[derive(Deserialize)]
struct BnrFile {
    xml: String,
}

#[derive(Deserialize)]
struct ListQuery {
    direction: Direction,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    partner: Option<i64>,
}

#[derive(Serialize)]
struct Detail {
    document: FxDocument,
    /// The rates and the customs accounts of the header.
    fx: Option<DocumentFx>,
    lines: Vec<FxLineView>,
    payments: Vec<Payment>,
    fx_payments: Vec<FxSettlement>,
    tariffs: Vec<TariffPosition>,
}

fn detail(l: &mut Ledger, id: i64, _: NoQuery) -> Result<Detail> {
    let (document, lines) = l.fx_document(id)?;
    Ok(Detail {
        document,
        fx: l.document_fx(id)?,
        lines,
        payments: l.payments(id)?,
        fx_payments: l.fx_payments(id)?,
        tariffs: l.tariff_positions(id)?,
    })
}

#[derive(Deserialize)]
struct LineLei {
    value: Option<Money>,
    vat: Option<Money>,
}

#[derive(Deserialize)]
struct RegisterQuery {
    account: Symbol,
    from: NaiveDate,
    to: NaiveDate,
}

#[derive(Deserialize, Serialize)]
struct OpeningBalance {
    account: Symbol,
    currency: String,
    amount: Money,
}

fn opening(l: &mut Ledger, _: NoQuery) -> Result<Vec<OpeningBalance>> {
    Ok(l.opening_fx()?
        .into_iter()
        .map(|(account, currency, amount)| OpeningBalance {
            account,
            currency,
            amount,
        })
        .collect())
}

#[derive(Serialize)]
struct RevaluationState {
    month: Month,
    done: bool,
    /// The currencies held at the end of the month and the stored closing rate of each.
    currencies: Vec<(String, Option<Rate>)>,
}

fn revaluation_state(l: &mut Ledger, _: NoQuery) -> Result<RevaluationState> {
    let month = l.current_month()?;
    Ok(RevaluationState {
        month,
        done: l.trade_step_done(month, TradeStep::Revaluation)?,
        currencies: l.revaluation_currencies(month)?,
    })
}

#[derive(Deserialize)]
struct Rates {
    rates: BTreeMap<String, Rate>,
    #[serde(default)]
    accounts: Vec<Symbol>,
}

fn rates() -> Router<Shared> {
    Router::new()
        .route(
            "/rates",
            read(|l, q: CurrencyQuery| l.exchange_rates(q.currency.as_deref())).merge(add(
                |l, user, r: RateInput| l.save_exchange_rate(user, &r.currency, r.date, r.rate),
            )),
        )
        .route(
            "/rates/removal",
            add(|l, user, r: RateDay| l.delete_exchange_rate(user, &r.currency, r.date)),
        )
        .route(
            "/rates/import",
            add(|l, user, f: BnrFile| l.import_bnr_rates(user, &f.xml)),
        )
        .route(
            "/rates/of",
            read(|l, q: RateDay| l.rate_for(&q.currency, q.date)),
        )
}

#[derive(Deserialize)]
struct SheetInCurrency {
    account: Symbol,
    #[serde(default)]
    currency: String,
    from: NaiveDate,
    to: NaiveDate,
}

#[derive(Deserialize)]
struct EntryInCurrency {
    #[serde(default)]
    currency: String,
    #[serde(default)]
    rate: Rate,
    #[serde(default)]
    amount: Money,
}

pub fn routes() -> Router<Shared> {
    rates()
        .route(
            "/currency-sheet",
            read(|l, q: SheetInCurrency| l.currency_sheet(&q.account, &q.currency, q.from, q.to)),
        )
        .route(
            "/book-currencies",
            read(|l, _: Nothing| l.book_currencies()),
        )
        .route(
            "/entries/{id}/currency",
            add_to(|l, user, id, e: EntryInCurrency| {
                l.set_entry_currency(user, id, &e.currency, e.rate, e.amount)
            }),
        )
        .route(
            "/fx/documents",
            read(|l, q: ListQuery| {
                let filter = DocumentFilter {
                    from: q.from,
                    to: q.to,
                    partner: q.partner,
                    validated: None,
                };
                let mut documents = l.fx_documents(q.direction, &filter)?;
                // The transport invoices typed inside a purchase show only there.
                let inside = l.associated_documents()?;
                documents.retain(|d| !inside.contains(&d.document.id));
                Ok(documents)
            })
            .merge(add(|l, user, h: FxHeader| {
                l.save_fx_document(user, None, &h)
            })),
        )
        .route(
            "/fx/documents/{id}",
            read_of(detail).merge(change(|l, user, id, h: FxHeader| {
                l.save_fx_document(user, Some(id), &h)
            })),
        )
        .route(
            "/fx/documents/{id}/lines",
            add_to(|l, user, id, line: NewFxLine| l.save_fx_line(user, id, None, &line)),
        )
        .route(
            "/fx/documents/{id}/lines/{line}",
            change_in(|l, user, id, line, new: NewFxLine| {
                l.save_fx_line(user, id, Some(line), &new)
            }),
        )
        .route(
            "/fx/documents/{id}/lines/{line}/lei",
            change_in(|l, user, id, line, typed: LineLei| {
                l.set_fx_line_lei(user, id, line, typed.value, typed.vat)
            }),
        )
        .route(
            "/fx/documents/{id}/tariffs",
            add_to(|l, user, id, p: TariffPosition| l.save_tariff_position(user, id, None, &p)),
        )
        .route(
            "/fx/documents/{id}/tariffs/{tariff}",
            change_in(|l, user, id, tariff, p: TariffPosition| {
                l.save_tariff_position(user, id, Some(tariff), &p)
            })
            .merge(remove_in(Ledger::delete_tariff_position)),
        )
        .route(
            "/fx/documents/{id}/payment",
            read_of(|l, id, _: NoQuery| l.fx_payment_defaults(id))
                .merge(add_to(|l, user, id, p: FxPayment| l.pay_fx(user, id, &p))),
        )
        .route(
            "/fx/register",
            read(|l, q: RegisterQuery| l.currency_register(&q.account, q.from, q.to))
                .merge(add(|l, user, line: FxCashLine| l.add_fx_line(user, &line))),
        )
        .route(
            "/fx/register/{id}",
            change(|l, user, id, line: FxCashLine| l.change_fx_line(user, id, &line)),
        )
        .route(
            "/currency-advances",
            read(|l, _: NoQuery| l.currency_advance_accounts()),
        )
        .route(
            "/fx/opening",
            read(opening).merge(replace(|l, user, o: OpeningBalance| {
                l.set_opening_fx(user, &o.account, &o.currency, o.amount)
            })),
        )
        .route(
            "/fx/revaluation",
            read(revaluation_state)
                .merge(add(|l, user, r: Rates| {
                    l.close_revaluation(user, &r.rates, &r.accounts)
                }))
                .merge(delete(
                    |State(shared): State<Shared>, Path(code): Path<String>, User(user): User| {
                        with_ledger(shared, code, move |l| ok(l.undo_revaluation(&user)?))
                    },
                )),
        )
        .route(
            "/fx/revaluation/preview",
            add(|l, _, r: Rates| -> Result<Vec<RevaluationRow>> { l.revaluation(&r.rates) }),
        )
        .route(
            "/fx/revaluation/validated",
            read(|l, _: NoQuery| l.validated_revaluation(l.current_month()?)),
        )
        .route(
            "/fx/revaluation/entries",
            read(|l, _: NoQuery| l.trade_step_entries(TradeStep::Revaluation)),
        )
}
