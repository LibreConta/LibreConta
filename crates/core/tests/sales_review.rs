//! Regression tests for the findings of the second review of the trade code.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use libreconta_core::catalog::{Item, Warehouse, WarehouseKind};
use libreconta_core::contract::{Contract, ContractLine, ContractType, Generation, Recurrence};
use libreconta_core::deferral::{Deferral, DeferralKind};
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::fx::{FxHeader, NewFxLine, TariffPosition};
use libreconta_core::fx_treasury::FxPayment;
use libreconta_core::ledger::{Ledger, Settings, VatMode};
use libreconta_core::order::{OrderHeader, OrderLineInput};
use libreconta_core::partner::{Partner, PartnerKind, PartnerStatus};
use libreconta_core::partner_rules::TradeOptions;
use libreconta_core::pos::{ZKind, ZLine, ZReport};
use libreconta_core::treasury::NewPayment;

const IN: Direction = Direction::In;
const OUT: Direction = Direction::Out;

fn rates(ledger: &mut Ledger) {
    ledger
        .save_exchange_rate(&user(), "EUR", day("2026-01-02"), "5".parse().unwrap())
        .unwrap();
}

fn abroad(ledger: &mut Ledger, name: &str, country: &str) -> i64 {
    let partner = Partner {
        name: name.into(),
        country: country.into(),
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &partner)
        .unwrap()
        .id
}

fn eur(number: &str, partner: i64, rate: &str) -> FxHeader {
    FxHeader {
        header: header(IN, number, partner, "2026-01-05"),
        currency: "EUR".into(),
        rate: Some(rate.parse().unwrap()),
        reception_rate: Some(rate.parse().unwrap()),
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    }
}

/// An import of ten pieces at 10 EUR with a tariff position, sold in full, with or without
/// the carrier's invoice associated. Gives the VAT base and account 371 before and after
/// the stock step.
fn import_and_sell(with_carrier: bool) -> (String, String, String) {
    let mut ledger = books();
    rates(&mut ledger);
    let warehouse = Warehouse {
        name: "DEPOZIT".into(),
        kind: WarehouseKind::QuantityValue,
        ..Warehouse::default()
    };
    let warehouse = ledger.save_warehouse(&user(), None, &warehouse).unwrap().id;
    let kind = ledger
        .item_types()
        .unwrap()
        .into_iter()
        .find(|t| t.name == "Mărfuri")
        .unwrap()
        .code;
    let item = Item {
        name: "MARFA".into(),
        unit: "BUC".into(),
        item_type: kind.clone(),
        ..Item::default()
    };
    let item = ledger.save_item(&user(), None, &item).unwrap().id;
    let goods = |quantity: &str, price: &str| NewLine {
        item_type: Some(kind.clone()),
        warehouse: Some(warehouse),
        item: Some(item),
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        ..NewLine::default()
    };
    let china = abroad(&mut ledger, "CHINA", "CN");
    let id = ledger
        .save_fx_document(&user(), None, &eur("I1", china, "5"))
        .unwrap()
        .id;
    let position = TariffPosition {
        code: "8471".into(),
        transport: lei("30"),
        duty: lei("20"),
        commission: lei("10"),
        ..TariffPosition::default()
    };
    ledger
        .save_tariff_position(&user(), id, None, &position)
        .unwrap();
    let tariff = ledger.tariff_positions(id).unwrap()[0].id;
    let new = NewFxLine {
        line: goods("10", "10"),
        tariff: Some(tariff),
        ..NewFxLine::default()
    };
    ledger.save_fx_line(&user(), id, None, &new).unwrap();
    if with_carrier {
        let carrier = supplier(&mut ledger);
        let invoice = validated(
            &mut ledger,
            &header(IN, "T1", carrier, "2026-01-05"),
            &[line("1", "30", "624")],
        );
        ledger.associate_costs(&user(), id, &[invoice]).unwrap();
    }
    ledger.validate_documents(&user(), &[id]).unwrap();
    let base = ledger.fx_document(id).unwrap().1[0].fx.vat_base.to_string();
    let bought = balance(&ledger, "371");
    let to = customer(&mut ledger);
    validated(
        &mut ledger,
        &header(OUT, "1", to, "2026-01-10"),
        &[goods("10", "100")],
    );
    ledger.close_stock(&user()).unwrap();
    (base, bought, balance(&ledger, "371"))
}

#[test]
fn the_transport_of_a_tariff_position_raises_the_vat_base_only() {
    let figures = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
    // 500 of goods, 20 of duty and 10 of commission are booked; 30 raise the VAT base.
    assert_eq!(import_and_sell(false), figures("560.00", "530.00", "0.00"));
    // The carrier's invoice brings the transport into the cost, once.
    assert_eq!(import_and_sell(true), figures("560.00", "560.00", "0.00"));
}

#[test]
fn a_kept_currency_payment_does_not_fit_another_rate() {
    let mut ledger = books();
    rates(&mut ledger);
    let germany = abroad(&mut ledger, "LIEFERANT", "DE");
    let id = ledger
        .save_fx_document(&user(), None, &eur("F", germany, "5"))
        .unwrap()
        .id;
    let new = NewFxLine {
        line: line("1", "100", "371"),
        ..NewFxLine::default()
    };
    ledger.save_fx_line(&user(), id, None, &new).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    let start = ledger.fx_payment_defaults(id).unwrap();
    let payment = FxPayment {
        date: day("2026-01-20"),
        account: sym("5124"),
        ..start
    };
    ledger.pay_fx(&user(), id, &payment).unwrap();

    // The same rate takes the payment back.
    ledger.devalidate_document(&user(), id, false).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(balance(&ledger, "401.00001"), "0.00");

    ledger.devalidate_document(&user(), id, false).unwrap();
    // The type that the program set is on the form, and goes back with it.
    let mut changed = eur("F", germany, "5.2");
    changed.header.kind = "T".into();
    ledger
        .save_fx_document(&user(), Some(id), &changed)
        .unwrap();
    let refused = ledger.validate_documents(&user(), &[id]).unwrap_err();
    assert!(refused.to_string().contains("alt curs"), "{refused}");
    // Without the old payment the document books at the new rate, all of it unpaid.
    let line = ledger
        .entries(day("2026-01-20"), day("2026-01-20"))
        .unwrap()[0]
        .id;
    ledger.delete_cash_line(&user(), line).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(balance(&ledger, "401.00001"), "-520.00");
    assert_eq!(ledger.unpaid_fx(id).unwrap(), lei("100"));
}

#[test]
fn a_schedule_recorded_after_its_first_step_still_ends() {
    let mut ledger = books();
    let close = |ledger: &mut Ledger| {
        ledger.close_vat(&user(), false).unwrap();
        ledger.close_result(&user()).unwrap();
        ledger.close_month(&user()).unwrap();
    };
    post(&mut ledger, "2026-01-10", "P", "471", "401", "300");
    ledger.close_deferrals(&user()).unwrap();
    let schedule = Deferral {
        id: 0,
        kind: DeferralKind::Expense,
        number: "ASIG".into(),
        start: day("2026-01-10"),
        stop: None,
        months: 3,
        account: sym("471"),
        counterpart: sym("613"),
        value: lei("300"),
        months_left: None,
        value_left: None,
        notes: String::new(),
        activity: None,
        monthly: lei("0"),
        posted: lei("0"),
    };
    ledger.save_deferral(&user(), None, &schedule).unwrap();
    close(&mut ledger);
    let february = ledger.close_deferrals(&user()).unwrap();
    assert_eq!(february[0].amount, lei("100"));
    close(&mut ledger);
    // The last month takes all that is left.
    let march = ledger.close_deferrals(&user()).unwrap();
    assert_eq!(march[0].amount, lei("200"));
    assert_eq!(balance(&ledger, "471"), "0.00");
    ledger.undo_deferrals(&user()).unwrap();
    assert_eq!(ledger.deferrals().unwrap()[0].value_left, Some(lei("200")));
}

/// The screen offers a schedule that starts in the month of work or later whole, because the
/// first month is booked whole, also when the start is its last day.
#[test]
fn a_schedule_takes_its_first_month_whole_and_nothing_before_it() {
    let mut ledger = books();
    post(&mut ledger, "2026-01-10", "P", "471", "401", "2400");
    let mut schedule = Deferral {
        id: 0,
        kind: DeferralKind::Expense,
        number: "IAN".into(),
        start: day("2026-01-31"),
        stop: None,
        months: 12,
        account: sym("471"),
        counterpart: sym("613"),
        value: lei("1200"),
        months_left: None,
        value_left: None,
        notes: String::new(),
        activity: None,
        monthly: lei("0"),
        posted: lei("0"),
    };
    ledger.save_deferral(&user(), None, &schedule).unwrap();
    schedule.number = "FEB".into();
    schedule.start = day("2026-02-01");
    ledger.save_deferral(&user(), None, &schedule).unwrap();
    let january = ledger.close_deferrals(&user()).unwrap();
    assert_eq!(january.len(), 1);
    assert_eq!(january[0].amount, lei("100"));
    let left: Vec<_> = ledger
        .deferrals()
        .unwrap()
        .iter()
        .map(|d| (d.number.clone(), d.months_left, d.value_left))
        .collect();
    assert_eq!(
        left,
        [
            ("IAN".to_string(), Some(11), Some(lei("1100"))),
            ("FEB".to_string(), Some(12), Some(lei("1200"))),
        ]
    );
}

#[test]
fn an_order_invoice_starts_with_cash_vat_when_the_company_applies_it() {
    let mut ledger = books();
    let options = TradeOptions {
        cash_vat: true,
        cash_vat_suppliers: Vec::new(),
    };
    ledger.save_trade_options(&user(), &options).unwrap();
    let to = customer(&mut ledger);
    let head = OrderHeader {
        direction: OUT,
        number: String::new(),
        date: day("2026-01-05"),
        delivery: None,
        closed: None,
        partner: to,
        currency: String::new(),
        notes: String::new(),
    };
    let order = ledger.save_order(&user(), None, &head).unwrap();
    let wanted = OrderLineInput {
        name: "MONTAJ".into(),
        rate: Some("21".parse().unwrap()),
        quantity: "1".parse().unwrap(),
        price: "100".parse().unwrap(),
        ..OrderLineInput::default()
    };
    ledger
        .save_order_line(&user(), order, None, &wanted)
        .unwrap();
    let made = ledger
        .invoice_order(&user(), order, day("2026-01-06"), None)
        .unwrap();
    assert!(made.header.cash_vat);
    // The line of an order has no account: the user gives it before validating.
    let mut new = line("1", "100", "704");
    new.name = "MONTAJ".into();
    let id = ledger.lines(made.id).unwrap().first().map(|l| l.id);
    ledger.save_line(&user(), made.id, id, &new).unwrap();
    ledger.validate_documents(&user(), &[made.id]).unwrap();
    assert!(entries(&ledger).contains(&"4111.00001=4428.TI 21.00".to_owned()));
}

/// Books with a contract of 1 000 lei in monthly instalments, with an advance.
fn contract(advance: &str, installments: u32) -> (Ledger, i64) {
    let mut ledger = books();
    let to = customer(&mut ledger);
    let kind = ContractType {
        id: 0,
        name: "Servicii".into(),
        recurrence: Recurrence::Monthly,
        currency: String::new(),
        unlimited: false,
        penalty: Default::default(),
        penalty_net: false,
        due_days: 0,
        income_account: sym("704"),
        penalty_account: None,
        advance_account: None,
        rate_text: String::new(),
        activity: None,
        unit: "BUC".into(),
        price: Default::default(),
        vat: Some("21".parse().unwrap()),
    };
    let kind = ledger.save_contract_type(&user(), None, &kind).unwrap();
    let contract = Contract {
        id: 0,
        contract_type: kind,
        number: "C1".into(),
        partner: to,
        advance: lei(advance),
        value: lei("1000"),
        installments,
        amount: lei("0"),
        start: day("2026-01-05"),
        closed: false,
        notes: String::new(),
        lines: Vec::new(),
    };
    let today = day("2026-02-28");
    let id = ledger
        .save_contract(&user(), None, &contract, today)
        .unwrap();
    (ledger, id)
}

/// The figures of the reference program, except that the last instalment takes the rest.
#[test]
fn the_instalments_share_the_value_without_the_advance() {
    let (ledger, id) = contract("300", 3);
    let amounts: Vec<String> = ledger
        .installments(id)
        .unwrap()
        .iter()
        .map(|i| i.amount.to_string())
        .collect();
    assert_eq!(amounts, ["300.00", "233.33", "233.33", "233.34"]);
}

/// The contract with two instalments, all invoiced.
fn advance_contract(advance: &str) -> (Ledger, Vec<i64>) {
    let (mut ledger, id) = contract(advance, 2);
    let today = day("2026-02-28");
    let due = ledger
        .due_installments(&user(), "2026-02".parse().unwrap(), today)
        .unwrap();
    assert_eq!(ledger.installments(id).unwrap().len(), 3);
    let chosen = |installment| Generation {
        installment,
        date: None,
        due: None,
        previous_index: None,
        current_index: None,
        rate: None,
    };
    // An instalment does not go out before the advance that it takes back.
    let advance_first = due.iter().find(|i| !i.advance).unwrap().id;
    assert!(
        ledger
            .invoice_installments(&user(), &[chosen(advance_first)], today)
            .is_err()
    );
    // The order of the ticks does not matter.
    let mut all: Vec<Generation> = due.iter().map(|i| chosen(i.id)).collect();
    all.reverse();
    let made = ledger.invoice_installments(&user(), &all, today).unwrap();
    (ledger, made.documents)
}

#[test]
fn the_instalment_invoices_of_a_contract_take_its_advance_off() {
    for (advance, values) in [
        ("200", ["200.00", "400.00", "400.00"]),
        ("700", ["700.00", "150.00", "150.00"]),
    ] {
        let (ledger, made) = advance_contract(advance);
        let billed: Vec<String> = made
            .iter()
            .map(|&id| ledger.document(id).unwrap().value.to_string())
            .collect();
        assert_eq!(billed, values, "advance {advance}");
        assert_eq!(balance(&ledger, "419"), "0.00");
        assert_eq!(balance(&ledger, "704"), "-1000.00");
        assert_eq!(balance(&ledger, "4427"), "-210.00");
        let minus = entries(&ledger)
            .into_iter()
            .filter(|e| e.starts_with("4111.00001=419 -"))
            .count();
        assert!(minus > 0, "4111=419 with a minus");
    }
}

#[test]
fn a_z_report_gives_the_warnings_of_its_validation() {
    let mut ledger = books();
    let settings = Settings {
        vat: VatMode::None,
        ..ledger.settings().unwrap()
    };
    ledger.save_settings(&user(), &settings).unwrap();
    let cash = Partner {
        name: "CASA".into(),
        account: Some(sym("5311")),
        ..Partner::default()
    };
    let cash = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &cash)
        .unwrap()
        .id;
    let report = ZReport {
        date: day("2026-01-05"),
        number: "1".into(),
        kind: ZKind::Services,
        warehouse: None,
        receipts: None,
        lines: vec![ZLine {
            partner: cash,
            rate: "21".parse().unwrap(),
            total: lei("121"),
        }],
    };
    let made = ledger.record_z_report(&user(), &report).unwrap();
    assert_eq!(made.documents.len(), 1);
    assert_eq!(made.warnings.len(), 1, "{:?}", made.warnings);
    assert!(made.warnings[0].contains("nu este plătitoare de TVA"));
}

/// The reference program makes validated sales. When one of them cannot be made, none is made and the
/// message names it.
#[test]
fn one_instalment_that_cannot_be_invoiced_stops_the_batch() {
    let (mut ledger, _) = contract("0", 1);
    let mut other = Partner {
        name: "Alt client".into(),
        ..Partner::default()
    };
    other = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &other)
        .unwrap();
    let second = Contract {
        id: 0,
        number: "C2".into(),
        partner: other.id,
        ..ledger.contracts().unwrap().remove(0)
    };
    let today = day("2026-02-28");
    ledger.save_contract(&user(), None, &second, today).unwrap();
    other.status = PartnerStatus::Blocked;
    ledger
        .save_partner(&user(), PartnerKind::Customer, Some(other.id), &other)
        .unwrap();
    let due = ledger
        .due_installments(&user(), "2026-02".parse().unwrap(), today)
        .unwrap();
    let all: Vec<Generation> = due.iter().map(|i| ticked(i.id)).collect();
    assert_eq!(all.len(), 2);
    let refused = ledger
        .invoice_installments(&user(), &all, today)
        .unwrap_err()
        .to_string();
    assert!(refused.contains("Contractul C2, rata 1"), "{refused}");
    let sales = ledger
        .documents(Direction::Out, &Default::default())
        .unwrap();
    assert!(sales.is_empty(), "nothing of the batch is left");
    assert!(balance(&ledger, "704") == "0.00");
    let due = ledger
        .due_installments(&user(), "2026-02".parse().unwrap(), today)
        .unwrap();
    assert!(due.iter().all(|i| i.document.is_none()));
}

/// The table "Rate": what is invoiced, collected and late, and an instalment taken out.
#[test]
fn a_rate_shows_its_invoice_and_one_not_invoiced_can_be_deleted() {
    let (mut ledger, id) = contract("0", 2);
    let mut kind = ContractType {
        penalty: "0.1".parse().unwrap(),
        penalty_net: false,
        due_days: 10,
        ..ledger.contract_types().unwrap().remove(0)
    };
    // A penalty has to know its account.
    assert!(
        ledger
            .save_contract_type(&user(), Some(kind.id), &kind)
            .is_err()
    );
    kind.penalty_account = Some(sym("7581"));
    ledger
        .save_contract_type(&user(), Some(kind.id), &kind)
        .unwrap();
    assert!(ledger.delete_contract_type(&user(), kind.id).is_err());
    let today = day("2026-02-28");
    let first = ledger.installments(id).unwrap()[0].id;
    let made = ledger
        .invoice_installments(&user(), &[ticked(first)], today)
        .unwrap();
    let invoice = ledger.document(made.documents[0]).unwrap();
    assert!(invoice.validated);
    assert_eq!(invoice.header.due, Some(day("2026-01-15")));
    ledger
        .pay(
            &user(),
            invoice.id,
            &NewPayment {
                date: day("2026-01-25"),
                account: sym("5311"),
                number: "1".into(),
                amount: lei("105"),
            },
        )
        .unwrap();
    let rows = ledger.installment_rows(id, day("2026-02-04")).unwrap();
    let row = &rows[0];
    assert_eq!(
        (row.invoiced, row.collected, row.late_days),
        (Some(lei("500")), lei("105"), 20)
    );
    // 605.00: 105.00 ten days late and 500.00 twenty days late, 0.1% for each day.
    assert_eq!(row.penalty, lei("11.05"));
    assert_eq!(rows[1].due, Some(day("2026-02-15")));

    let second = rows[1].installment.id;
    assert!(ledger.delete_installment(&user(), first).is_err());
    ledger.delete_installment(&user(), second).unwrap();
    // Saving the contract again does not bring it back.
    let same = ledger.contracts().unwrap().remove(0);
    ledger
        .save_contract(&user(), Some(id), &same, today)
        .unwrap();
    assert_eq!(ledger.installments(id).unwrap().len(), 1);
}

fn ticked(installment: i64) -> Generation {
    Generation {
        installment,
        date: None,
        due: None,
        previous_index: None,
        current_index: None,
        rate: None,
    }
}

/// As the reference program: the lines of the content are invoiced with their account, and they make the
/// value of the contract.
#[test]
fn the_content_of_a_contract_makes_its_value_and_its_invoices() {
    let (mut ledger, id) = contract("0", 4);
    let mut kept = ledger.contracts().unwrap().remove(0);
    kept.value = lei("1000");
    kept.lines = vec![ContractLine {
        name: "Abonament".into(),
        unit: "BUC".into(),
        rate: Some("21".parse().unwrap()),
        quantity: "1".parse().unwrap(),
        price: "50".parse().unwrap(),
        item_type: None,
        warehouse: None,
        item: None,
        account: Some(sym("708")),
    }];
    let today = day("2026-02-28");
    ledger
        .save_contract(&user(), Some(id), &kept, today)
        .unwrap();
    let saved = ledger.contracts().unwrap().remove(0);
    assert_eq!((saved.value, saved.amount), (lei("200"), lei("50")));
    let first = ledger.installments(id).unwrap()[0].id;
    let made = ledger
        .invoice_installments(&user(), &[ticked(first)], today)
        .unwrap();
    let lines = ledger.lines(made.documents[0]).unwrap();
    assert_eq!(lines[0].account, sym("708"));
    assert_eq!(lines[0].total, lei("60.50"));
}
