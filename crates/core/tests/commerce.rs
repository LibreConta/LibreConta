//! Associated costs, vouchers from a purchase, serials, partner rules, cheques and notes,
//! statements, deferrals, orders, contracts, the point of sale and foreign sales.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use common::{
    balance, books, day, draft, entries, header, lei, line, partner, post, sym, unpaid, user,
    validated,
};
use libreconta_core::Error;
use libreconta_core::account::Symbol;
use libreconta_core::associated::AssociatedInput;
use libreconta_core::catalog::{Group, GroupCategory, Item, Warehouse, WarehouseKind};
use libreconta_core::company::Company;
use libreconta_core::contract::{Contract, ContractType, Generation, Recurrence};
use libreconta_core::currency::Rate;
use libreconta_core::deferral::{Deferral, DeferralKind};
use libreconta_core::document::{Deductibility, Direction, NewLine};
use libreconta_core::fx::{FxHeader, NewFxLine, TariffPosition};
use libreconta_core::fx_treasury::{FxAllocation, FxCashLine, FxPayment};
use libreconta_core::instrument::{
    Changed, InstrumentFilter, InstrumentShare, NewInstrument, NewSettlement,
};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::order::{OrderHeader, OrderLineInput, OrderPick};
use libreconta_core::partner::{Partner, PartnerKind, PartnerStatus};
use libreconta_core::partner_report::{ReportKind, ReportQuery};
use libreconta_core::pos::{NewReceipt, PosLine, ReceiptChange, ZKind, ZLine, ZReport};
use libreconta_core::serial::Serial;
use libreconta_core::statement::Matching;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::NewStockLine;
use libreconta_core::treasury::{Allocation, CashLine};

fn unsure() -> Actor {
    Actor {
        confirmed: false,
        ..user()
    }
}

struct Shop {
    ledger: Ledger,
    warehouse: i64,
    supplier: i64,
    customer: i64,
}

impl Shop {
    fn new() -> Shop {
        let mut ledger = books();
        let warehouse = Warehouse {
            name: "DEPOZIT".into(),
            kind: WarehouseKind::QuantityValue,
            ..Warehouse::default()
        };
        let warehouse = ledger.save_warehouse(&user(), None, &warehouse).unwrap().id;
        let supplier = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR", 0);
        let customer = partner(&mut ledger, PartnerKind::Customer, "CLIENT", 0);
        Shop {
            ledger,
            warehouse,
            supplier,
            customer,
        }
    }

    fn item(&mut self, name: &str, type_name: &str, price_with_vat: &str) -> (i64, String) {
        let kind = self
            .ledger
            .item_types()
            .unwrap()
            .into_iter()
            .find(|t| t.name == type_name)
            .unwrap()
            .code;
        let item = Item {
            name: name.into(),
            unit: "BUC".into(),
            item_type: kind.clone(),
            price_with_vat: Some(price_with_vat.parse().unwrap()),
            ..Item::default()
        };
        let id = self.ledger.save_item(&user(), None, &item).unwrap().id;
        (id, kind)
    }

    fn goods(&self, item: &(i64, String), quantity: &str, price: &str) -> NewLine {
        NewLine {
            item_type: Some(item.1.clone()),
            warehouse: Some(self.warehouse),
            item: Some(item.0),
            quantity: quantity.parse().unwrap(),
            price: price.parse().unwrap(),
            ..NewLine::default()
        }
    }
}

#[test]
fn a_transport_invoice_goes_into_the_cost_of_the_goods() {
    let mut shop = Shop::new();
    let a = shop.item("A", "Mărfuri", "24.20");
    let b = shop.item("B", "Mărfuri", "60.50");
    let goods = [shop.goods(&a, "10", "10"), shop.goods(&b, "10", "30")];
    let head = header(Direction::In, "F1", shop.supplier, "2026-01-05");
    let purchase = draft(&mut shop.ledger, &head, &goods);
    let head = header(Direction::In, "T1", shop.supplier, "2026-01-06");
    let transport = validated(&mut shop.ledger, &head, &[line("1", "40", "624")]);
    shop.ledger
        .associate_costs(&user(), purchase, &[transport])
        .unwrap();
    let lines = shop.ledger.lines(purchase).unwrap();
    let shares: Vec<String> = shop
        .ledger
        .allocations(purchase, &lines)
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(shares, ["10.00", "30.00"]);
    // The receiving note prints the cost that goes into stock.
    let cost = shop.ledger.acquisitions(purchase, &lines).unwrap();
    assert_eq!(
        cost.iter().map(|c| c.value.to_string()).collect::<Vec<_>>(),
        ["110.00", "330.00"]
    );
    shop.ledger
        .validate_documents(&user(), &[purchase])
        .unwrap();
    // The cost leaves 624 for the stock account.
    assert_eq!(balance(&shop.ledger, "624"), "0.00");
    assert_eq!(balance(&shop.ledger, "371"), "440.00");
    let stock = shop.ledger.current_stock().unwrap();
    assert_eq!(
        stock
            .iter()
            .map(|s| s.value.to_string())
            .collect::<Vec<_>>(),
        ["110.00", "330.00"]
    );
    assert!(
        shop.ledger
            .devalidate_document(&user(), transport, false)
            .is_err()
    );
    let markups = shop
        .ledger
        .purchase_markups(&shop.ledger.document(purchase).unwrap())
        .unwrap();
    assert_eq!(markups[0].cost.to_string(), "11.0000");
    assert_eq!(markups[0].markup.to_string(), "9.0000");
    assert_eq!(markups[0].percent.to_string(), "81.82");
}

#[test]
fn the_vat_that_cannot_be_deducted_is_part_of_the_acquisition_cost() {
    let mut ledger = books();
    let from = partner(&mut ledger, PartnerKind::Supplier, "Partener Nou SRL", 0);
    let half = NewLine {
        deductibility: Deductibility::Half,
        ..line("1", "100", "371")
    };
    let head = header(Direction::In, "F1", from, "2026-01-05");
    let id = draft(&mut ledger, &head, &[half]);
    let lines = ledger.lines(id).unwrap();
    let cost = ledger.acquisitions(id, &lines).unwrap()[0];
    assert_eq!((cost.value, cost.vat), (lei("110.50"), lei("10.50")));
}

/// The reference program fills one voucher for materials and one for inventory objects from the same link and
/// leaves both to be changed before their validation.
#[test]
fn vouchers_of_a_purchase_wait_for_their_validation_and_go_with_it() {
    let mut shop = Shop::new();
    let fuel = shop.item("MOTORINA", "Combustibili", "0");
    let tool = shop.item("BORMASINA", "Obiecte de inventar", "0");
    let head = header(Direction::In, "F9", shop.supplier, "2026-01-05");
    let goods = [shop.goods(&fuel, "10", "7"), shop.goods(&tool, "2", "100")];
    let purchase = validated(&mut shop.ledger, &head, &goods);
    let made = shop.ledger.make_vouchers(&user(), purchase).unwrap();
    assert_eq!(made.len(), 2);
    let texts = [
        (
            StockKind::Consumption,
            "Consum factura F9/05.01.2026",
            "70.00",
        ),
        (
            StockKind::Use,
            "Ob. inv. aferente facturii F9/05.01.2026",
            "200.00",
        ),
    ];
    for (voucher, (kind, notes, value)) in made.iter().zip(texts) {
        assert_eq!(voucher.kind, kind);
        let (document, lines) = shop.ledger.stock_document(voucher.id).unwrap();
        assert!(!document.validated);
        assert_eq!(document.header.notes, notes);
        assert_eq!(document.header.date, day("2026-01-05"));
        assert_eq!(document.lines_value.to_string(), value);
        assert_eq!(lines.len(), 1);
    }
    let stock = |shop: &Shop| -> Vec<String> {
        let levels = shop.ledger.current_stock().unwrap();
        levels.iter().map(|l| l.quantity.to_string()).collect()
    };
    assert_eq!(stock(&shop), ["10.000", "2.000"]);
    // The link opens the same vouchers again while nothing is left for others.
    let again = shop.ledger.make_vouchers(&user(), purchase).unwrap();
    assert_eq!(again[0].id, made[0].id);

    // The user consumes less than was bought; the link then offers the rest.
    let line = shop.ledger.stock_document(made[0].id).unwrap().1[0].id;
    let less = NewStockLine {
        item: fuel.0,
        quantity: "4".parse().unwrap(),
        ..NewStockLine::default()
    };
    shop.ledger
        .save_stock_line(&user(), made[0].id, Some(line), &less)
        .unwrap();
    shop.ledger
        .validate_stock_document(&user(), made[0].id)
        .unwrap();
    assert_eq!(stock(&shop), ["6.000", "2.000"]);
    let rest = shop.ledger.make_vouchers(&user(), purchase).unwrap();
    let rest = shop.ledger.stock_document(rest[0].id).unwrap().1;
    assert_eq!(rest[0].quantity.to_string(), "6.000");

    shop.ledger
        .devalidate_document(&user(), purchase, false)
        .unwrap();
    assert!(shop.ledger.current_stock().unwrap().is_empty());
    assert!(shop.ledger.stock_document(made[0].id).is_err());
}

#[test]
fn serials_are_checked_and_found() {
    let mut shop = Shop::new();
    let phone = shop.item("TELEFON", "Mărfuri", "121");
    let head = header(Direction::In, "F1", shop.supplier, "2026-01-05");
    let goods = [shop.goods(&phone, "2", "50")];
    let purchase = draft(&mut shop.ledger, &head, &goods);
    let bought = shop.ledger.lines(purchase).unwrap()[0].id;
    let serials = ["S1", "S2"].map(Serial::from);
    shop.ledger
        .save_serials(&user(), purchase, bought, &serials)
        .unwrap();
    shop.ledger
        .validate_documents(&user(), &[purchase])
        .unwrap();
    let head = header(Direction::Out, "", shop.customer, "2026-01-06");
    let goods = [shop.goods(&phone, "1", "100")];
    let sale = draft(&mut shop.ledger, &head, &goods);
    let sold = shop.ledger.lines(sale).unwrap()[0].id;
    assert!(
        shop.ledger
            .save_serials(&user(), sale, sold, &serials)
            .is_err(),
        "more serials than pieces"
    );
    let unknown = shop
        .ledger
        .save_serials(&unsure(), sale, sold, &["S9".into()]);
    assert!(matches!(unknown, Err(Error::Confirm(_))));
    shop.ledger
        .save_serials(&user(), sale, sold, &serials[..1])
        .unwrap();
    assert_eq!(
        shop.ledger.available_serials(phone.0).unwrap(),
        [Serial::from("S2")]
    );
    assert_eq!(shop.ledger.find_serial("S1").unwrap().len(), 2);
}

#[test]
fn blocked_partners_and_balance_limits() {
    let mut ledger = books();
    let save = |ledger: &mut Ledger, name: &str, status, limit: &str| {
        let partner = Partner {
            name: name.into(),
            status,
            balance_limit: lei(limit),
            ..Partner::default()
        };
        ledger
            .save_partner(&user(), PartnerKind::Customer, None, &partner)
            .unwrap()
            .id
    };
    let blocked = save(&mut ledger, "BLOCAT", PartnerStatus::Blocked, "0");
    let head = header(Direction::Out, "", blocked, "2026-01-05");
    assert!(ledger.save_document(&user(), None, &head).is_err());
    let warned = save(&mut ledger, "ATENTIE", PartnerStatus::Warning, "0");
    let head = header(Direction::Out, "", warned, "2026-01-05");
    let asked = ledger.save_document(&unsure(), None, &head);
    assert!(matches!(asked, Err(Error::Confirm(_))));
    let limited = save(&mut ledger, "LIMITA", PartnerStatus::Active, "100");
    let head = header(Direction::Out, "", limited, "2026-01-05");
    let sale = draft(&mut ledger, &head, &[line("1", "100", "707")]);
    // Observed in the reference program: "Validez" refuses the sale that passes the limit.
    let refused = ledger.require_within_balance_limits(&[sale]).unwrap_err();
    assert!(refused.to_string().contains("limita de sold 100.00"));
    // An import or a takeover only warns: its sales exist already.
    let report = ledger.validate_documents(&unsure(), &[sale]).unwrap();
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("depășește limita"))
    );
}

#[test]
fn a_promissory_note_settles_an_invoice_and_the_bank_settles_the_note() {
    let mut ledger = books();
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR", 0);
    let head = header(Direction::In, "F1", supplier, "2026-01-05");
    let invoice = validated(&mut ledger, &head, &[line("1", "100", "628")]);
    let note = NewInstrument {
        account: sym("403"),
        partner: supplier,
        number: "BO1".into(),
        date: day("2026-01-10"),
        due: day("2026-02-10"),
        amount: lei("121"),
        alert: true,
        notes: String::new(),
        settle: vec![Allocation {
            document: invoice,
            amount: lei("121"),
        }],
    };
    let id = ledger.add_instrument(&user(), &note).unwrap();
    assert_eq!(unpaid(&ledger, invoice), "0.00");
    assert!(entries(&ledger).contains(&"401.00001=403 121.00".to_owned()));
    assert!(
        ledger
            .instrument_alerts(day("2026-02-01"))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        ledger.instrument_alerts(day("2026-02-05")).unwrap().len(),
        1
    );
    // It stands among the alerts too, and without an explanation it has the partner's name.
    let alerts = ledger.alerts(day("2026-02-05")).unwrap();
    assert!(
        alerts
            .iter()
            .any(|a| a.kind == "instrument" && a.days_left == 5)
    );
    let filter = InstrumentFilter::default();
    let held = ledger.instruments(&filter).unwrap().remove(0);
    assert_eq!(held.partner_account, Some(sym("401.00001")));
    assert_eq!(held.notes, held.partner_name);
    let later = Changed {
        due: day("2026-02-20"),
        alert: false,
        notes: "amânat".into(),
    };
    ledger.update_instrument(&user(), id, &later).unwrap();
    assert!(
        ledger
            .alerts(day("2026-02-05"))
            .unwrap()
            .iter()
            .all(|a| a.kind != "instrument")
    );
    let settlement = NewSettlement {
        entry: None,
        date: Some(day("2026-02-10")),
        number: "OP1".into(),
        bank: Some(sym("5121")),
        shares: vec![InstrumentShare {
            instrument: id,
            amount: lei("121"),
        }],
    };
    ledger.settle_instruments(&user(), &settlement).unwrap();
    assert_eq!(balance(&ledger, "403"), "0.00");
    assert!(ledger.delete_instrument(&user(), id).is_err());
    let lines = ledger.instrument_settlements(&sym("403")).unwrap();
    assert_eq!(lines[0].unlinked.to_string(), "0.00");

    // A cheque received and not yet cashed.
    let customer = partner(&mut ledger, PartnerKind::Customer, "CLIENT", 0);
    let cheque = NewInstrument {
        account: sym("5112"),
        partner: customer,
        amount: lei("50"),
        settle: Vec::new(),
        ..note
    };
    let cheque = ledger.add_instrument(&user(), &cheque).unwrap();
    assert!(entries(&ledger).contains(&"5112=4111.00001 50.00".to_owned()));
    ledger.delete_instrument(&user(), cheque).unwrap();
    assert_eq!(balance(&ledger, "5112"), "0.00");
}

#[test]
fn statements_show_and_repair_the_links() {
    let mut ledger = books();
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR", 0);
    let head = header(Direction::In, "F1", supplier, "2026-01-05");
    let first = validated(&mut ledger, &head, &[line("1", "100", "628")]);
    let head = header(Direction::In, "F2", supplier, "2026-02-05");
    let second = validated(&mut ledger, &head, &[line("1", "200", "628")]);
    // Paid from the bank journal without choosing the invoice.
    let money = CashLine {
        account: sym("5121"),
        date: day("2026-02-10"),
        number: "OP1".into(),
        debit: sym("401.00001"),
        credit: sym("5121"),
        amount: lei("121"),
        explanation: String::new(),
        partner: None,
        settle: Vec::new(),
        project: None,
    };
    let entry = ledger.add_cash_line(&user(), &money).unwrap();
    let range = (day("2026-02-01"), day("2026-02-28"));
    let totals = ledger
        .statement_totals(Direction::In, range.0, range.1, None)
        .unwrap();
    let row = &totals[0];
    assert_eq!(
        (row.initial, row.invoiced, row.paid, row.r#final, row.today),
        (lei("121"), lei("242"), lei("0"), lei("242"), lei("363"))
    );
    let page = ledger
        .statement_partner_page(Direction::In, supplier, range.0, range.1, None)
        .unwrap();
    assert_eq!(page.payments[0].unlinked, lei("121"));
    ledger
        .link_payment(&user(), entry, first, lei("100"))
        .unwrap();
    let payment = ledger.payments(first).unwrap()[0].id;
    ledger.unlink_payment(&user(), payment).unwrap();
    assert_eq!(unpaid(&ledger, first), "121.00");
    let made = ledger
        .match_payments(&user(), Direction::In, None, &Matching { fifo: true })
        .unwrap();
    assert_eq!(made, 1);
    assert_eq!(unpaid(&ledger, first), "0.00");
    assert_eq!(unpaid(&ledger, second), "242.00");
    assert!(ledger.broken_links(Direction::In).unwrap().is_empty());
    let late = ledger
        .overdue(Direction::In, day("2026-04-30"), 30, None, None, None)
        .unwrap();
    assert_eq!((late[0].days, late[0].interval), (84, "61-90"));
    // As the reference program, "late by 84 days" keeps the invoice that is 84 days late.
    let late = |days| {
        ledger
            .overdue(Direction::In, day("2026-04-30"), days, None, None, None)
            .unwrap()
    };
    assert_eq!((late(84).len(), late(85).len()), (1, 0));
    assert_eq!(late(0)[0].code, "00001");
    // An advance paid to the supplier.
    let advance = CashLine {
        debit: sym("409"),
        number: "OP2".into(),
        date: day("2026-02-20"),
        amount: lei("30"),
        ..money
    };
    ledger.add_cash_line(&user(), &advance).unwrap();
    assert!(
        ledger
            .advances(Direction::In, supplier, range.0, range.1)
            .unwrap()
            .is_empty(),
        "409 without the analytic of the supplier belongs to nobody"
    );
    // One booked against the account of the supplier is theirs: given in January, partly
    // settled in February.
    post(&mut ledger, "2026-01-20", "AV1", "409", "401.00001", "50");
    post(&mut ledger, "2026-02-25", "AV2", "401.00001", "409", "20");
    let totals = ledger
        .advance_totals(Direction::In, range.0, range.1)
        .unwrap();
    let row = &totals[0];
    assert_eq!(
        (row.partner, row.initial, row.given, row.settled),
        (supplier, lei("50"), lei("0"), lei("20"))
    );
    let moved = ledger
        .advances(Direction::In, supplier, range.0, range.1)
        .unwrap();
    assert_eq!((moved.len(), moved[0].settled), (1, lei("20")));
    let page = ledger
        .statement_partner_page(Direction::In, supplier, range.0, range.1, None)
        .unwrap();
    let row = &page.invoices[0];
    assert_eq!(
        (row.owed, row.paid, row.r#final),
        (lei("242"), lei("0"), lei("242"))
    );
}

#[test]
fn deferred_expenses_move_month_by_month() {
    let mut ledger = books();
    let activity = activity(&mut ledger);
    let schedule = Deferral {
        id: 0,
        kind: DeferralKind::Expense,
        number: "ASIG".into(),
        start: day("2026-01-10"),
        stop: None,
        months: 3,
        account: sym("471"),
        counterpart: sym("613"),
        value: lei("100"),
        months_left: None,
        value_left: None,
        notes: "asigurare".into(),
        activity: Some(activity),
        monthly: lei("0"),
        posted: lei("0"),
    };
    ledger.save_deferral(&user(), None, &schedule).unwrap();
    ledger.close_vat(&user(), false).unwrap();
    let asked = ledger.close_result(&unsure());
    assert!(matches!(asked, Err(Error::Confirm(_))), "{asked:?}");
    let made = ledger.close_deferrals(&user()).unwrap();
    assert_eq!(made[0].amount, lei("33.33"));
    assert_eq!(made[0].debit, sym("613"));
    assert_eq!(made[0].explanation, "Ch. în avans nr. ASIG asigurare");
    assert_eq!(
        ledger.deferrals().unwrap()[0].value_left,
        Some(lei("66.67"))
    );
    ledger.undo_deferrals(&user()).unwrap();
    assert_eq!(ledger.deferrals().unwrap()[0].value_left, Some(lei("100")));
    let again = ledger.close_deferrals(&user()).unwrap();
    // "Profit pe activități" reads the activity of the entry.
    assert_eq!(
        ledger.entry_activities().unwrap(),
        [(again[0].id, activity)]
    );
    ledger.close_result(&user()).unwrap();
    assert!(ledger.undo_deferrals(&user()).is_err());
}

#[test]
fn an_order_becomes_an_invoice() {
    let mut shop = Shop::new();
    let product = shop.item("MASA", "Produse finite", "121");
    let part = shop.item("LEMN", "Materii prime", "0");
    let recipe = [libreconta_core::stock_doc::RecipeLine {
        component: part.0,
        quantity: "2".parse().unwrap(),
    }];
    shop.ledger
        .save_recipe(&user(), product.0, &recipe)
        .unwrap();
    let head = OrderHeader {
        direction: Direction::Out,
        number: String::new(),
        date: day("2026-01-05"),
        delivery: Some(day("2026-01-10")),
        closed: None,
        partner: shop.customer,
        currency: String::new(),
        notes: String::new(),
    };
    let order = shop.ledger.save_order(&user(), None, &head).unwrap();
    let wanted = OrderLineInput {
        item: Some(product.0),
        quantity: "3".parse().unwrap(),
        price: "100".parse().unwrap(),
        ..OrderLineInput::default()
    };
    shop.ledger
        .save_order_line(&user(), order, None, &wanted)
        .unwrap();
    let view = shop.ledger.order(order, day("2026-01-15")).unwrap();
    assert_eq!(view.order.header.number, "1");
    assert_eq!(view.order.total, lei("363"));
    assert_eq!(view.order.days_late, 5);
    assert_eq!(view.consumptions[0].quantity.to_string(), "6.000");
    // A quantity changed by hand stays while the line keeps its article and quantity.
    let used = &view.consumptions[0];
    shop.ledger
        .change_order_consumption(&user(), order, used.id, used.item, "5".parse().unwrap())
        .unwrap();
    shop.ledger
        .save_order_line(&user(), order, Some(view.lines[0].id), &wanted)
        .unwrap();
    let again = shop.ledger.order(order, day("2026-01-15")).unwrap();
    assert_eq!(again.consumptions[0].quantity.to_string(), "5.000");

    let head = header(Direction::Out, "", shop.customer, "2026-01-12");
    let invoice = draft(&mut shop.ledger, &head, &[]);
    let open = shop.ledger.open_order_lines(invoice).unwrap();
    let pick = OrderPick {
        order_line: open[0].1.id,
        quantity: "1".parse().unwrap(),
        warehouse: Some(shop.warehouse),
    };
    shop.ledger
        .take_from_orders(&user(), invoice, &[pick])
        .unwrap();
    assert!(shop.ledger.delete_order(&user(), order).is_err());
    let rest = shop
        .ledger
        .invoice_order(&user(), order, day("2026-01-13"), Some(shop.warehouse))
        .unwrap();
    assert_eq!(rest.value, lei("200"));
    let view = shop.ledger.order(order, day("2026-01-15")).unwrap();
    assert_eq!(view.order.uninvoiced, lei("0"));
}

fn activity(ledger: &mut Ledger) -> i64 {
    let new = Group {
        id: 0,
        code: "001".into(),
        name: "Închirieri".into(),
        caen: String::new(),
    };
    ledger
        .save_group(&user(), GroupCategory::Activities, None, &new)
        .unwrap()
        .id
}

#[test]
fn contracts_give_their_invoices() {
    let mut ledger = books();
    let customer = partner(&mut ledger, PartnerKind::Customer, "CHIRIAS", 0);
    let activity = activity(&mut ledger);
    ledger
        .save_exchange_rate(
            &user(),
            "EUR",
            day("2026-01-30"),
            "5".parse::<Rate>().unwrap(),
        )
        .unwrap();
    let kind = ContractType {
        id: 0,
        name: "Chirie".into(),
        recurrence: Recurrence::Monthly,
        currency: "EUR".into(),
        unlimited: true,
        penalty: "0.1".parse().unwrap(),
        penalty_net: false,
        due_days: 15,
        income_account: sym("706"),
        penalty_account: Some(sym("7581")),
        advance_account: None,
        rate_text: "lunară".into(),
        activity: Some(activity),
        unit: "LUNA".into(),
        price: Default::default(),
        vat: Some("21".parse().unwrap()),
    };
    let kind = ledger.save_contract_type(&user(), None, &kind).unwrap();
    let contract = Contract {
        id: 0,
        contract_type: kind,
        number: "C1".into(),
        partner: customer,
        advance: lei("0"),
        value: lei("0"),
        installments: 0,
        amount: lei("100"),
        start: day("2026-01-31"),
        closed: false,
        notes: String::new(),
        lines: Vec::new(),
    };
    let today = day("2026-01-31");
    let id = ledger
        .save_contract(&user(), None, &contract, today)
        .unwrap();
    assert_eq!(ledger.installments(id).unwrap().len(), 1);
    let month = "2026-02".parse().unwrap();
    assert!(ledger.due_installments(&user(), month, today).is_err());
    let due = ledger
        .due_installments(&user(), month, day("2026-02-28"))
        .unwrap();
    assert_eq!(due.len(), 2);
    assert_eq!(due[1].date, day("2026-02-28"));
    let chosen = [Generation {
        installment: due[0].id,
        date: None,
        due: None,
        previous_index: None,
        current_index: None,
        rate: None,
    }];
    let made = ledger
        .invoice_installments(&user(), &chosen, day("2026-02-28"))
        .unwrap()
        .documents;
    let invoice = ledger.document(made[0]).unwrap();
    assert!(invoice.validated);
    assert_eq!(invoice.value, lei("500"));
    let line = ledger.lines(invoice.id).unwrap()[0].id;
    let chosen_activities = ledger.line_activities(invoice.id).unwrap();
    assert_eq!(chosen_activities.get(&line), Some(&activity));
    assert_eq!(invoice.header.due, Some(day("2026-02-15")));
    assert!(
        ledger
            .invoice_installments(&user(), &chosen, day("2026-02-28"))
            .is_err()
    );

    // 605 lei with VAT, ten days late at 0.1% a day.
    let rate = due[0].id;
    let row = |ledger: &Ledger, on: &str| {
        let row = ledger.installment_rows(id, day(on)).unwrap().remove(0);
        (row.penalty, row.penalty_booked)
    };
    assert_eq!(row(&ledger, "2026-02-25"), (lei("6.05"), lei("0")));
    let made = ledger
        .book_penalty(&user(), rate, day("2026-02-25"))
        .unwrap();
    assert_eq!((made.debit.as_str(), made.credit.as_str()), ("461", "7581"));
    assert_eq!(made.amount, lei("6.05"));
    // Nothing is booked twice; three days later only their part is.
    assert!(
        ledger
            .book_penalty(&user(), rate, day("2026-02-25"))
            .is_err()
    );
    let more = ledger
        .book_penalty(&user(), rate, day("2026-02-28"))
        .unwrap();
    assert_eq!(more.amount, lei("1.82"));
    // An entry deleted from the journal can be made again.
    ledger.delete_entry(&user(), more.id).unwrap();
    assert_eq!(row(&ledger, "2026-02-28"), (lei("7.87"), lei("6.05")));
    // A contract with the penalty on the value without VAT: 500 lei.
    let mut net = ledger.contract_types().unwrap().remove(0);
    net.penalty_net = true;
    ledger
        .save_contract_type(&user(), Some(net.id), &net)
        .unwrap();
    assert_eq!(row(&ledger, "2026-02-25").0, lei("5"));
}

#[test]
fn receipts_and_the_z_report() {
    let mut shop = Shop::new();
    let bread = shop.item("PAINE", "Mărfuri", "5");
    let receipt = |quantity: &str, accumulate| NewReceipt {
        date: day("2026-01-05"),
        partner: shop.customer,
        warehouse: shop.warehouse,
        lines: vec![PosLine {
            item: bread.0,
            quantity: quantity.parse().unwrap(),
            price: None,
        }],
        accumulate,
    };
    let (one, two, three) = (receipt("1", false), receipt("2", true), receipt("3", true));
    let sold = shop.ledger.record_receipt(&user(), &one).unwrap();
    let document = sold.document.unwrap();
    assert_eq!(document.total, lei("5"));
    assert_eq!(document.header.kind, "B");
    let first = shop.ledger.record_receipt(&user(), &two).unwrap();
    let second = shop.ledger.record_receipt(&user(), &three).unwrap();
    assert_eq!(shop.ledger.pending_receipts().unwrap().len(), 2);
    let ids = [first.receipt.unwrap(), second.receipt.unwrap()];
    // How a receipt was paid: what is not by card or with tickets is cash.
    let paid = |tickets: &str, card: &str| ReceiptChange {
        tickets: lei(tickets),
        card: lei(card),
        ok: true,
    };
    let changed = shop
        .ledger
        .change_receipt(&user(), ids[0], &paid("4", "1"))
        .unwrap();
    assert_eq!(
        (changed.number, changed.total, changed.cash),
        (1, lei("10"), lei("5"))
    );
    assert!(
        shop.ledger
            .change_receipt(&user(), ids[0], &paid("6", "5"))
            .is_err()
    );
    let together = shop
        .ledger
        .post_receipts(&user(), &ids, day("2026-01-05"))
        .unwrap();
    assert_eq!(together.total, lei("25"));
    assert_eq!(shop.ledger.lines(together.id).unwrap().len(), 1);
    assert!(shop.ledger.pending_receipts().unwrap().is_empty());
    // `Nr. bonuri`.
    assert_eq!(shop.ledger.document_extra(together.id).unwrap().receipts, 2);

    let cash = Partner {
        name: "CASA".into(),
        account: Some(sym("5311")),
        ..Partner::default()
    };
    let cash = shop
        .ledger
        .save_partner(&user(), PartnerKind::Customer, None, &cash)
        .unwrap()
        .id;
    let report = ZReport {
        date: day("2026-01-05"),
        number: "0001".into(),
        kind: ZKind::Goods,
        warehouse: None,
        receipts: Some(7),
        lines: vec![
            ZLine {
                partner: cash,
                rate: "21".parse().unwrap(),
                total: lei("121"),
            },
            ZLine {
                partner: cash,
                rate: "11".parse().unwrap(),
                total: lei("111"),
            },
        ],
    };
    let made = shop.ledger.record_z_report(&user(), &report).unwrap();
    assert!(made.documents[0].validated);
    let extra = shop.ledger.document_extra(made.documents[0].id).unwrap();
    assert_eq!(extra.receipts, 7);
    assert_eq!(balance(&shop.ledger, "5311"), "232.00");
    assert_eq!(balance(&shop.ledger, "707"), "-200.00");
    let text = shop
        .ledger
        .document_receipt(document.id, libreconta_core::cash_register::Tender::Cash)
        .unwrap();
    assert!(text.starts_with("S^PAINE^500^1000^BUC^1^1"), "{text}");
}

fn fx_header(direction: Direction, number: &str, partner: i64, date: &str) -> FxHeader {
    FxHeader {
        header: header(direction, number, partner, date),
        currency: "EUR".into(),
        rate: None,
        reception_rate: None,
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    }
}

fn foreign(ledger: &mut Ledger, kind: PartnerKind, name: &str, country: &str) -> i64 {
    let partner = Partner {
        name: name.into(),
        country: country.into(),
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), kind, None, &partner)
        .unwrap()
        .id
}

fn fx_line(quantity: &str, price: &str, account: &str) -> NewFxLine {
    NewFxLine {
        line: line(quantity, price, account),
        ..NewFxLine::default()
    }
}

fn rates(ledger: &mut Ledger) {
    for (date, value) in [("2026-01-02", "5"), ("2026-01-08", "4.9")] {
        ledger
            .save_exchange_rate(&user(), "EUR", day(date), value.parse().unwrap())
            .unwrap();
    }
}

#[test]
fn the_rate_is_of_the_previous_banking_day() {
    let mut ledger = books();
    rates(&mut ledger);
    let of = |date: &str| {
        ledger
            .rate_for("EUR", day(date))
            .unwrap()
            .map(|r| r.date.to_string())
    };
    // The rate published on a day counts from the next one.
    assert_eq!(of("2026-01-02"), None);
    assert_eq!(of("2026-01-03"), Some("2026-01-02".into()));
    assert_eq!(of("2026-01-08"), Some("2026-01-02".into()));
    assert_eq!(of("2026-01-09"), Some("2026-01-08".into()));
    // A rate older than a week means that rates are missing.
    assert_eq!(of("2026-01-20"), None);
    let month = "2026-01".parse().unwrap();
    assert_eq!(ledger.closing_rate("EUR", month).unwrap(), None);
}

#[test]
fn an_import_books_the_customs_amounts() {
    let mut ledger = books();
    rates(&mut ledger);
    let supplier = foreign(&mut ledger, PartnerKind::Supplier, "SELLER", "CN");
    let head = fx_header(Direction::In, "DVI1", supplier, "2026-01-05");
    let id = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    let position = TariffPosition {
        code: "8517".into(),
        transport: lei("30"),
        duty: lei("20"),
        commission: lei("10"),
        ..TariffPosition::default()
    };
    ledger
        .save_tariff_position(&user(), id, None, &position)
        .unwrap();
    let tariff = ledger.tariff_positions(id).unwrap()[0].id;
    for account in ["371", "371"] {
        let new = NewFxLine {
            tariff: Some(tariff),
            ..fx_line("10", "10", account)
        };
        ledger.save_fx_line(&user(), id, None, &new).unwrap();
    }
    let (shown, lines) = ledger.fx_document(id).unwrap();
    // Transport, duty and commission, which the list counts in the total.
    assert_eq!(shown.charges, lei("60"));
    assert_eq!(lines[0].fx.duty, lei("10"));
    assert_eq!(lines[0].fx.vat_base, lei("530"));
    ledger.validate_documents(&user(), &[id]).unwrap();
    // Goods, duty and commission; the VAT of customs is deducted.
    let stored = ledger.lines(id).unwrap();
    let cost = ledger.acquisitions(id, &stored).unwrap();
    assert_eq!((cost[0].value, cost[0].vat), (lei("515"), stored[0].vat));
    assert_eq!(
        entries(&ledger),
        [
            "371=401.00001 1000.00",
            "371=446 20.00",
            "371=446 10.00",
            "4426=462 222.60",
        ]
    );
    assert_eq!(ledger.unpaid_fx(id).unwrap(), lei("200"));
    let journal = ledger
        .vat_journal(Direction::In, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert_eq!(journal.totals[0].amounts.base, lei("1060"));
    let rows = ledger
        .vat_return(day("2026-01-01"), day("2026-01-31"))
        .unwrap()
        .rows;
    let row24 = rows.iter().find(|r| r.row == "24").unwrap();
    assert_eq!((row24.base, row24.vat), (Some(1060), Some(223)));
}

#[test]
fn eu_trade_has_its_own_rows_of_return_300() {
    let mut ledger = books();
    rates(&mut ledger);
    let supplier = foreign(&mut ledger, PartnerKind::Supplier, "SUPPLIER", "DE");
    let customer = foreign(&mut ledger, PartnerKind::Customer, "BUYER", "FR");
    let head = fx_header(Direction::In, "EU1", supplier, "2026-01-05");
    let bought = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    for account in ["371", "628"] {
        ledger
            .save_fx_line(&user(), bought, None, &fx_line("1", "100", account))
            .unwrap();
    }
    let head = fx_header(Direction::Out, "", customer, "2026-01-05");
    let sold = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    for account in ["707", "704"] {
        let mut new = fx_line("1", "200", account);
        new.line.rate = Some("0".parse().unwrap());
        ledger.save_fx_line(&user(), sold, None, &new).unwrap();
    }
    ledger.validate_documents(&user(), &[bought, sold]).unwrap();
    let rows = ledger
        .vat_return(day("2026-01-01"), day("2026-01-31"))
        .unwrap()
        .rows;
    let found: BTreeMap<&str, (Option<i64>, Option<i64>)> =
        rows.iter().map(|r| (r.row, (r.base, r.vat))).collect();
    assert_eq!(found["1"], (Some(1000), None));
    assert_eq!(found["3"], (Some(1000), None));
    assert_eq!(found["3.1"], (Some(1000), None));
    assert_eq!(found["5"], (Some(500), Some(105)));
    assert_eq!(found["7"], (Some(500), Some(105)));
    assert_eq!(found["7.1"], (Some(500), Some(105)));
    assert_eq!(found["20"], (Some(500), Some(105)));
    assert_eq!(found["22"], (Some(500), Some(105)));
    assert_eq!(found["19"].1, Some(210));
    assert_eq!(found["30"].1, Some(210));
    assert!(!found.contains_key("12"));
}

#[test]
fn a_collection_in_another_currency_and_a_register_line() {
    let mut ledger = books();
    rates(&mut ledger);
    ledger
        .save_exchange_rate(&user(), "USD", day("2026-01-02"), "4".parse().unwrap())
        .unwrap();
    let customer = foreign(&mut ledger, PartnerKind::Customer, "BUYER", "US");
    let head = fx_header(Direction::Out, "", customer, "2026-01-05");
    let sale = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    let mut new = fx_line("1", "100", "704");
    new.line.rate = Some("0".parse().unwrap());
    ledger.save_fx_line(&user(), sale, None, &new).unwrap();
    ledger.validate_documents(&user(), &[sale]).unwrap();
    // 50 of the 100 EUR paid with 60 USD at 4.00: 240 lei for 250 booked.
    let payment = FxPayment {
        date: day("2026-01-06"),
        account: sym("5124"),
        amount: lei("60"),
        currency: Some("USD".into()),
        rate: Some("4".parse().unwrap()),
        settled: Some(lei("50")),
        number: "I1".into(),
        differences: true,
        difference_account: None,
    };
    ledger.pay_fx(&user(), sale, &payment).unwrap();
    assert_eq!(
        entries(&ledger)[1..],
        ["5124=4111.00001 250.00", "6651=5124 10.00"]
    );
    assert_eq!(ledger.unpaid_fx(sale).unwrap(), lei("50"));
    // The other half comes through the currency register, at 4.9.
    let money = FxCashLine {
        account: sym("5124"),
        date: day("2026-01-09"),
        number: "I2".into(),
        currency: "EUR".into(),
        rate: None,
        debit: sym("5124"),
        credit: sym("4111"),
        amount: lei("50"),
        explanation: String::new(),
        partner: Some(customer),
        settle: vec![FxAllocation {
            document: sale,
            amount: lei("50"),
            paid: None,
        }],
        project: None,
    };
    // The dollars are on 5124, so the euros get an analytic of their own.
    let other = sym("5124.1");
    ledger
        .add_account(
            &user(),
            &libreconta_core::account::Account {
                symbol: other.clone(),
                name: "EUR".into(),
                function: libreconta_core::account::Function::Both,
                blocked: false,
                closing_account: None,
            },
        )
        .unwrap();
    let money = FxCashLine {
        account: other.clone(),
        debit: other.clone(),
        ..money
    };
    ledger.add_fx_line(&user(), &money).unwrap();
    let balances: Vec<(String, String)> = ledger
        .currency_balance(&other, day("2026-01-31"))
        .unwrap()
        .into_iter()
        .map(|(c, a)| (c, a.to_string()))
        .collect();
    assert_eq!(balances, [("EUR".to_owned(), "50.00".to_owned())]);
    assert_eq!(ledger.unpaid_fx(sale).unwrap(), lei("0"));
    // 245 lei came for 250 booked.
    let last: Vec<String> = entries(&ledger)[3..].to_vec();
    assert_eq!(last, ["5124.1=4111.00001 250.00", "6651=5124.1 5.00"]);
    assert_eq!(balance(&ledger, "4111.00001"), "0.00");
    // Deleting the register line takes the difference with it.
    let line: Symbol = sym("5124.1");
    let entry = ledger
        .entries(day("2026-01-09"), day("2026-01-09"))
        .unwrap()
        .into_iter()
        .find(|e| e.debit == line)
        .unwrap();
    ledger.delete_cash_line(&user(), entry.id).unwrap();
    assert_eq!(entries(&ledger).len(), 3);
    assert_eq!(ledger.unpaid_fx(sale).unwrap(), lei("50"));
}

#[test]
fn a_record_of_a_journal_leads_to_its_screen_also_in_currency() {
    let mut ledger = books();
    rates(&mut ledger);
    let abroad = foreign(&mut ledger, PartnerKind::Supplier, "Partener Nou SRL", "CN");
    let head = fx_header(Direction::In, "DVI1", abroad, "2026-01-05");
    let bought = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    let home = partner(&mut ledger, PartnerKind::Customer, "Exemplu SRL", 0);
    let head = header(Direction::Out, "", home, "2026-01-05");
    let sold = ledger.save_document(&user(), None, &head).unwrap().id;
    let screen = |id| ledger.document_source(id).unwrap().screen;
    assert_eq!((screen(bought), screen(sold)), ("purchasesFx", "sales"));
    // Lines of the registers and an entry typed by hand, as the VAT journals show them.
    for (debit, credit) in [
        ("4426", "5311"),
        ("6588", "5314"),
        ("6588", "5124"),
        ("581", "5121"),
        ("4426", "401"),
    ] {
        post(&mut ledger, "2026-01-07", "B1", debit, credit, "21");
    }
    let found: Vec<_> = ledger
        .entries(day("2026-01-07"), day("2026-01-07"))
        .unwrap()
        .iter()
        .map(|e| {
            let source = ledger.entry_source(e.id).unwrap();
            assert_eq!(source.id, e.id);
            (source.screen, source.account.map(|a| a.to_string()))
        })
        .collect();
    let register = |screen, account: &str| (screen, Some(account.to_owned()));
    assert_eq!(
        found,
        [
            register("cash", "5311"),
            register("cashFx", "5314"),
            register("bankFx", "5124"),
            register("bank", "5121"),
            ("entries", None),
        ]
    );
}

/// Observed in the reference program: 15 pieces worth 185.00 at average cost, 3 of them transferred
/// between two warehouses that share account 371.
#[test]
fn a_transfer_between_equal_accounts_raises_both_turnovers() {
    use libreconta_core::ledger::{NewEntry, Settings, StockMethod};
    use libreconta_core::report::SheetOptions;
    use libreconta_core::stock::StockKind;
    use libreconta_core::stock_doc::{NewStockLine, StockHeader};

    let mut shop = Shop::new();
    let settings = Settings {
        stock_method: StockMethod::Average,
        ..shop.ledger.settings().unwrap()
    };
    shop.ledger.save_settings(&user(), &settings).unwrap();
    let other = Warehouse {
        name: "MAGAZIN".into(),
        kind: WarehouseKind::QuantityValue,
        ..Warehouse::default()
    };
    let other = shop
        .ledger
        .save_warehouse(&user(), None, &other)
        .unwrap()
        .id;
    let item = shop.item("PRODUS STOC", "Mărfuri", "24.20");
    let head = header(Direction::In, "S1", shop.supplier, "2026-01-05");
    let goods = [shop.goods(&item, "10", "12"), shop.goods(&item, "5", "13")];
    validated(&mut shop.ledger, &head, &goods);
    let head = StockHeader {
        kind: StockKind::Transfer,
        number: String::new(),
        date: day("2026-01-22"),
        warehouse: Some(shop.warehouse),
        target: Some(other),
        item: None,
        quantity: "0".parse().unwrap(),
        price: "0".parse().unwrap(),
        notes: String::new(),
    };
    let transfer = shop
        .ledger
        .save_stock_document(&user(), None, &head)
        .unwrap()
        .id;
    let moved = NewStockLine {
        item: item.0,
        quantity: "3".parse().unwrap(),
        ..NewStockLine::default()
    };
    shop.ledger
        .save_stock_line(&user(), transfer, None, &moved)
        .unwrap();
    shop.ledger
        .validate_stock_document(&user(), transfer)
        .unwrap();
    let booked = shop.ledger.close_stock(&user()).unwrap();
    assert_eq!(booked.len(), 1);
    let entry = &booked[0];
    assert_eq!((&entry.debit, &entry.credit), (&sym("371"), &sym("371")));
    assert_eq!(entry.amount, lei("37"));
    assert_eq!(entry.document, "1");
    assert_eq!(
        entry.explanation,
        format!("Transfer articole ({})", "00000001")
    );
    let sheet = shop
        .ledger
        .account_sheet(
            &sym("371"),
            day("2026-01-01"),
            day("2026-01-31"),
            &SheetOptions::default(),
        )
        .unwrap();
    assert_eq!(sheet.turnover.debit, lei("222"));
    assert_eq!(sheet.turnover.credit, lei("37"));
    // By hand, equal accounts stay refused.
    let typed = NewEntry {
        date: day("2026-01-22"),
        document: String::new(),
        debit: sym("371"),
        credit: sym("371"),
        amount: lei("1"),
        explanation: "Transfer articole (x)".into(),
        kind: "Diverse".into(),
    };
    // The reference program keeps such an entry when it is typed; here the user is asked first.
    let asking = Actor {
        confirmed: false,
        ..user()
    };
    assert!(matches!(
        shop.ledger.post(&asking, &typed),
        Err(Error::Confirm(_))
    ));
    shop.ledger.post(&user(), &typed).unwrap();
}

#[test]
fn currency_documents_take_notes_discounts_and_reversals() {
    use libreconta_core::delivery::Taken;
    use libreconta_core::discount::{Discount, DiscountKind};

    let mut ledger = books();
    rates(&mut ledger);
    let supplier = foreign(&mut ledger, PartnerKind::Supplier, "SUPPLIER", "DE");
    let mut head = fx_header(Direction::In, "AV", supplier, "2026-01-05");
    head.header.kind = "A".into();
    let note = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    ledger
        .save_fx_line(&user(), note, None, &fx_line("10", "10", "371"))
        .unwrap();
    ledger.validate_documents(&user(), &[note]).unwrap();

    let head = fx_header(Direction::In, "F", supplier, "2026-01-06");
    let invoice = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    let open = ledger.open_note_lines(invoice, false).unwrap();
    let taken = [Taken {
        note_line: open[0].line.id,
        quantity: "10".parse().unwrap(),
    }];
    ledger.take_from_notes(&user(), invoice, &taken).unwrap();
    ledger.validate_documents(&user(), &[invoice]).unwrap();
    assert_eq!(balance(&ledger, "408.00001"), "0.00");
    assert_eq!(ledger.unpaid_fx(invoice).unwrap(), lei("100"));

    let copy = ledger
        .storno_document(&user(), invoice, day("2026-01-07"))
        .unwrap();
    ledger.validate_documents(&user(), &[copy.id]).unwrap();
    assert_eq!(ledger.unpaid_fx(copy.id).unwrap(), lei("-100"));

    let head = fx_header(Direction::In, "D", supplier, "2026-01-08");
    let discounted = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    ledger
        .save_fx_line(&user(), discounted, None, &fx_line("1", "200", "628"))
        .unwrap();
    let separate = Discount {
        percent: Some("10".parse().unwrap()),
        ..Discount::default()
    };
    ledger
        .apply_discount(&user(), discounted, &separate)
        .unwrap();
    let lowered = Discount {
        kind: DiscountKind::Lines,
        value: Some(lei("30")),
        ..Discount::default()
    };
    ledger
        .apply_discount(&user(), discounted, &lowered)
        .unwrap();
    let (shown, lines) = ledger.fx_document(discounted).unwrap();
    // 200 less 10% on its own line, then 30 less on the goods line.
    assert_eq!(shown.value_fx, lei("150"));
    assert_eq!(lines[1].fx.value, lei("-20"));
    // At 5.00: the rate published on 08.01 counts only from 09.01.
    assert_eq!(shown.document.value, lei("750"));
}

/// Not observed in the reference program: the manual says that a later payment starts from the rate of the
/// revaluation.
#[test]
fn a_payment_after_revaluation_uses_the_revalued_rate() {
    let mut ledger = books();
    rates(&mut ledger);
    ledger
        .save_exchange_rate(&user(), "EUR", day("2026-01-30"), "5.05".parse().unwrap())
        .unwrap();
    let supplier = foreign(&mut ledger, PartnerKind::Supplier, "SUPPLIER", "DE");
    let head = fx_header(Direction::In, "F", supplier, "2026-01-05");
    let id = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    ledger
        .save_fx_line(&user(), id, None, &fx_line("1", "100", "371"))
        .unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    let rates = BTreeMap::from([("EUR".to_owned(), "5.05".parse::<Rate>().unwrap())]);
    ledger
        .close_revaluation(&user(), &rates, &[sym("401.00001")])
        .unwrap();
    let start = ledger.fx_payment_defaults(id).unwrap();
    assert_eq!(start.rate, Some("5.05".parse().unwrap()));
    let payment = FxPayment {
        date: day("2026-02-02"),
        account: sym("5124"),
        rate: Some("5.1".parse().unwrap()),
        ..start
    };
    ledger.pay_fx(&user(), id, &payment).unwrap();
    assert_eq!(
        entries(&ledger)[3..],
        ["401.00001=5124 505.00", "6651=5124 5.00"]
    );
    assert_eq!(balance(&ledger, "401.00001"), "0.00");
    // The revaluation stays while a payment used its rate.
    assert!(ledger.undo_revaluation(&user()).is_err());
}

/// Observed in the reference program, March 2026: an invoice of 100 EUR at 5.00, 60 EUR paid at its
/// rate and a revaluation at 5.05. The statement of all invoices is in lei and has the
/// revaluation among them; "Lei" leaves the partner out.
#[test]
fn the_statement_in_lei_has_the_currency_invoices_and_their_revaluation() {
    let mut ledger = books();
    rates(&mut ledger);
    let supplier = foreign(&mut ledger, PartnerKind::Supplier, "LIEFERANT GMBH", "DE");
    let head = fx_header(Direction::In, "EU1", supplier, "2026-01-05");
    let id = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    ledger
        .save_fx_line(&user(), id, None, &fx_line("1", "100", "371"))
        .unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    let start = ledger.fx_payment_defaults(id).unwrap();
    let payment = FxPayment {
        date: day("2026-01-12"),
        account: sym("5124"),
        amount: lei("60"),
        rate: Some("5.00".parse().unwrap()),
        ..start
    };
    ledger.pay_fx(&user(), id, &payment).unwrap();
    let rates = BTreeMap::from([("EUR".to_owned(), "5.05".parse::<Rate>().unwrap())]);
    ledger
        .close_revaluation(&user(), &rates, &[sym("401.00001")])
        .unwrap();
    let totals = |from: &str, to: &str, currency: Option<&str>| {
        ledger
            .statement_totals(Direction::In, day(from), day(to), currency)
            .unwrap()
            .into_iter()
            .map(|r| [r.initial, r.invoiced, r.paid, r.r#final, r.today].map(|m| m.to_string()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        totals("2026-01-01", "2026-01-31", None),
        [["0.00", "502.00", "300.00", "202.00", "202.00"]]
    );
    assert_eq!(
        totals("2026-02-01", "2026-02-28", None),
        [["202.00", "0.00", "0.00", "202.00", "202.00"]]
    );
    assert!(totals("2026-01-01", "2026-01-31", Some("LEI")).is_empty());
    assert_eq!(
        totals("2026-01-01", "2026-01-31", Some("EUR")),
        [["0.00", "100.00", "60.00", "40.00", "40.00"]]
    );

    // The partner page and the late list show the same figures in the currency.
    let page = |currency: &str| {
        let (from, to) = (day("2026-01-01"), day("2026-01-31"));
        ledger
            .statement_partner_page(Direction::In, supplier, from, to, Some(currency))
            .unwrap()
    };
    let euros = page("EUR");
    let invoice = &euros.invoices[0];
    let figures = [invoice.owed, invoice.paid, invoice.r#final];
    assert_eq!(figures.map(|m| m.to_string()), ["100.00", "60.00", "40.00"]);
    assert_eq!(invoice.document.unpaid, lei("40"));
    assert_eq!(euros.payments[0].entry.amount, lei("60"));
    assert_eq!(euros.payments[0].unlinked, lei("0"));
    let in_lei = page("LEI");
    assert!(in_lei.invoices.is_empty() && in_lei.payments.is_empty());
    let late = ledger
        .overdue(Direction::In, day("2026-04-30"), 0, None, None, Some("EUR"))
        .unwrap();
    assert_eq!((late[0].total, late[0].unpaid), (lei("100"), lei("40")));
}

/// Observed in the reference program: a supplier without fiscal code or address, one with the name of
/// another and a wrong IBAN are each asked about. A foreign one needs no fiscal code.
#[test]
fn a_typed_partner_is_asked_about_what_the_declarations_need() {
    let ledger = {
        let mut ledger = books();
        partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR", 0);
        ledger
    };
    let asked = |p: &Partner| {
        let actor = Actor {
            confirmed: false,
            ..user()
        };
        let kind = PartnerKind::Supplier;
        ledger
            .confirm_partner(&actor, kind, None, p)
            .map_err(|e| e.to_string())
    };
    let whole = Partner {
        name: "ALT FURNIZOR".into(),
        tax_code: "RO1243".into(),
        address: "Str. Lungă 1".into(),
        country: "RO".into(),
        ..Partner::default()
    };
    assert!(asked(&whole).is_ok());
    let without = Partner {
        address: String::new(),
        ..whole.clone()
    };
    assert!(asked(&without).unwrap_err().contains("394 și 406"));
    let foreign = Partner {
        country: "DE".into(),
        ..without
    };
    assert!(asked(&foreign).is_ok());
    let again = Partner {
        name: "furnizor".into(),
        ..whole.clone()
    };
    assert!(asked(&again).unwrap_err().contains("codul 00001"));
    let wrong = Partner {
        iban: "RO00XXXX123".into(),
        ..whole.clone()
    };
    assert!(asked(&wrong).unwrap_err().contains("IBAN"));
}

/// Observed in the reference program: cash collected from a customer is numbered without a range,
/// from 1; a payment keeps an empty number.
#[test]
fn a_cash_collection_without_a_range_is_numbered() {
    let mut ledger = books();
    let customer = partner(&mut ledger, PartnerKind::Customer, "CLIENT", 0);
    let collected = CashLine {
        account: sym("5311"),
        date: day("2026-02-10"),
        number: String::new(),
        debit: sym("5311"),
        credit: sym("4111.00001"),
        amount: lei("10"),
        explanation: String::new(),
        partner: Some(customer),
        settle: Vec::new(),
        project: None,
    };
    let paid = CashLine {
        debit: sym("628"),
        credit: sym("5311"),
        partner: None,
        ..collected.clone()
    };
    for line in [&collected, &paid, &collected] {
        ledger.add_cash_line(&user(), line).unwrap();
    }
    let numbers: Vec<String> = ledger
        .entries(day("2026-02-10"), day("2026-02-10"))
        .unwrap()
        .into_iter()
        .map(|e| e.document)
        .collect();
    assert_eq!(numbers, ["1", "", "2"]);
}

/// Observed in the reference program, supplier from the EU: type E is reverse charged, stands under
/// reference 11-12 and fills rows 7 and 22 of return 300. A type that books its VAT on the
/// supplier, as N, leaves it unpaid with its VAT.
#[test]
fn currency_purchases_of_types_e_and_n_from_the_union() {
    let mut ledger = books();
    rates(&mut ledger);
    let supplier = foreign(&mut ledger, PartnerKind::Supplier, "LIEFERANT GMBH", "DE");
    let mut buy = |number: &str, kind: &str| {
        let mut head = fx_header(Direction::In, number, supplier, "2026-01-05");
        head.header.kind = kind.into();
        let id = ledger.save_fx_document(&user(), None, &head).unwrap().id;
        let new = fx_line("1", "100", "628");
        ledger.save_fx_line(&user(), id, None, &new).unwrap();
        ledger.validate_documents(&user(), &[id]).unwrap();
        let booked: Vec<String> = ledger
            .document_entries(id)
            .unwrap()
            .iter()
            .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
            .collect();
        (booked, ledger.unpaid_fx(id).unwrap().to_string())
    };
    let (booked, unpaid) = buy("E1", "E");
    assert_eq!(booked, ["628=401.00001 500.00", "4426=4427 105.00"]);
    assert_eq!(unpaid, "100.00");
    let (booked, unpaid) = buy("N1", "N");
    assert_eq!(booked, ["628=401.00001 500.00", "4426=401.00001 105.00"]);
    assert_eq!(unpaid, "121.00");

    let range = (day("2026-01-01"), day("2026-01-31"));
    let journal = ledger.vat_journal(Direction::In, range.0, range.1).unwrap();
    let references: Vec<(&str, &str)> = journal
        .rows
        .iter()
        .map(|r| (r.number.as_str(), r.reference))
        .collect();
    assert_eq!(references, [("E1", "11-12"), ("N1", "2-3")]);
    let cells = ledger.vat_return(range.0, range.1).unwrap().rows;
    let base = |row: &str| cells.iter().find(|c| c.row == row).and_then(|c| c.base);
    assert_eq!((base("7"), base("22")), (Some(500), Some(500)));
    assert_eq!(base("7.1"), None);
}

#[test]
fn a_self_billed_currency_purchase_from_the_union_is_reverse_charged() {
    let mut ledger = books();
    rates(&mut ledger);
    let supplier = foreign(&mut ledger, PartnerKind::Supplier, "LIEFERANT GMBH", "DE");
    let mut head = fx_header(Direction::In, "L1", supplier, "2026-01-05");
    head.header.kind = "L".into();
    head.header.cash_vat = true;
    // A reverse charge does not wait for the payment.
    let saved = ledger.save_fx_document(&user(), None, &head).unwrap();
    assert!(!saved.header.cash_vat);
    let id = saved.id;
    head.header.cash_vat = false;
    let new = fx_line("1", "100", "371");
    ledger.save_fx_line(&user(), id, None, &new).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    let booked: Vec<String> = ledger
        .document_entries(id)
        .unwrap()
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect();
    assert_eq!(booked, ["371=401.00001 500.00", "4426=4427 105.00"]);
    assert_eq!(ledger.unpaid_fx(id).unwrap().to_string(), "100.00");

    let range = (day("2026-01-01"), day("2026-01-31"));
    let journal = ledger.vat_journal(Direction::In, range.0, range.1).unwrap();
    assert_eq!(journal.rows[0].reference, "11-12");
    let cells = ledger.vat_return(range.0, range.1).unwrap().rows;
    let base = |row: &str| cells.iter().find(|c| c.row == row).and_then(|c| c.base);
    assert_eq!((base("5"), base("20")), (Some(500), Some(500)));
    let statement = ledger.declaration_390("2026-01".parse().unwrap()).unwrap();
    let rows: Vec<(&str, &str, i64)> = statement
        .operators
        .iter()
        .map(|r| (r.country.as_str(), r.operation, r.amount))
        .collect();
    assert_eq!(rows, [("DE", "A", 500)]);
}

#[test]
fn the_types_of_a_currency_sale_to_the_union_choose_the_rows_of_the_return() {
    let mut ledger = books();
    rates(&mut ledger);
    let customer = foreign(&mut ledger, PartnerKind::Customer, "BUYER", "FR");
    let mut sell = |kind: &str, account: &str, price: &str| {
        let mut head = fx_header(Direction::Out, "", customer, "2026-01-05");
        head.header.kind = kind.into();
        let id = ledger.save_fx_document(&user(), None, &head).unwrap().id;
        let mut new = fx_line("1", price, account);
        new.line.rate = Some("0".parse().unwrap());
        ledger.save_fx_line(&user(), id, None, &new).unwrap();
        ledger.validate_documents(&user(), &[id]).unwrap();
    };
    sell("T", "704", "1");
    sell("N", "704", "2");
    sell("s", "704", "4");
    sell("W", "707", "8");
    sell("N", "707", "16");

    let range = (day("2026-01-01"), day("2026-01-31"));
    let cells = ledger.vat_return(range.0, range.1).unwrap().rows;
    let base = |row: &str| cells.iter().find(|c| c.row == row).and_then(|c| c.base);
    // At 5 lei for one euro. A non-transfer of goods stands in no row.
    assert_eq!(base("14"), Some(5));
    assert_eq!((base("3"), base("3.1")), (Some(10), Some(10)));
    assert_eq!(base("15"), Some(20));
    assert_eq!(base("1"), Some(40));
    let statement = ledger.declaration_390("2026-01".parse().unwrap()).unwrap();
    let rows: Vec<(&str, i64)> = statement
        .operators
        .iter()
        .map(|r| (r.operation, r.amount))
        .collect();
    // The transfer is of goods; the sales T and N of services add up.
    assert_eq!(rows, [("L", 40), ("P", 15)]);
}

#[test]
fn a_tariff_position_is_split_by_value_with_the_rest_on_the_last_line() {
    let mut ledger = books();
    rates(&mut ledger);
    let supplier = foreign(&mut ledger, PartnerKind::Supplier, "SELLER", "CN");
    let head = fx_header(Direction::In, "DVI2", supplier, "2026-01-05");
    let id = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    let position = TariffPosition {
        code: "8517".into(),
        transport: lei("100.01"),
        commission: lei("40"),
        ..TariffPosition::default()
    };
    ledger
        .save_tariff_position(&user(), id, None, &position)
        .unwrap();
    let tariff = ledger.tariff_positions(id).unwrap()[0].id;
    for price in ["100", "300"] {
        let new = NewFxLine {
            tariff: Some(tariff),
            ..fx_line("1", price, "371")
        };
        ledger.save_fx_line(&user(), id, None, &new).unwrap();
    }
    let (_, lines) = ledger.fx_document(id).unwrap();
    let parts: Vec<_> = lines
        .iter()
        .map(|l| (l.fx.transport, l.fx.commission))
        .collect();
    assert_eq!(parts, [(lei("25"), lei("10")), (lei("75.01"), lei("30"))]);
}

#[test]
fn a_note_taken_at_another_rate_is_asked_about() {
    use libreconta_core::delivery::Taken;

    let mut ledger = books();
    rates(&mut ledger);
    let supplier = foreign(&mut ledger, PartnerKind::Supplier, "SUPPLIER", "DE");
    let mut head = fx_header(Direction::In, "AV", supplier, "2026-01-05");
    head.header.kind = "A".into();
    let note = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    ledger
        .save_fx_line(&user(), note, None, &fx_line("10", "10", "371"))
        .unwrap();
    ledger.validate_documents(&user(), &[note]).unwrap();

    // The rate of 08.01 is another one.
    let head = fx_header(Direction::In, "F", supplier, "2026-01-09");
    let invoice = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    let open = ledger.open_note_lines(invoice, false).unwrap();
    let taken = [Taken {
        note_line: open[0].line.id,
        quantity: "10".parse().unwrap(),
    }];
    let asking = Actor {
        confirmed: false,
        ..user()
    };
    let asked = ledger.take_from_notes(&asking, invoice, &taken);
    assert!(matches!(asked, Err(Error::Confirm(_))));
    assert_eq!(ledger.lines(invoice).unwrap().len(), 0);
    ledger.take_from_notes(&user(), invoice, &taken).unwrap();
    assert_eq!(ledger.lines(invoice).unwrap().len(), 1);
}

#[test]
fn a_transport_invoice_in_currency_is_split_and_owed_in_it() {
    let mut ledger = books();
    rates(&mut ledger);
    let supplier = foreign(&mut ledger, PartnerKind::Supplier, "LIEFERANT", "DE");
    let carrier = foreign(&mut ledger, PartnerKind::Supplier, "SPEDITION", "DE");
    let head = fx_header(Direction::In, "EU1", supplier, "2026-01-05");
    let id = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    for price in ["100", "300"] {
        let new = fx_line("1", price, "371");
        ledger.save_fx_line(&user(), id, None, &new).unwrap();
    }
    let input = AssociatedInput {
        number: "T1".into(),
        partner: carrier,
        kind: "T".into(),
        cash_vat: false,
        date: day("2026-01-05"),
        due: None,
        value: lei("10"),
        rate: None,
        vat: None,
        currency: "EUR".into(),
        exchange: None,
    };
    let transport = ledger.save_associated(&user(), id, None, &input).unwrap();
    let typed = ledger.associated_invoices(id).unwrap().remove(0);
    assert_eq!(typed.currency.as_deref(), Some("EUR"));
    assert_eq!(typed.value_fx, lei("10"));
    assert_eq!(typed.document.value, lei("50"));
    let lines = ledger.lines(id).unwrap();
    let shares = ledger.allocations(id, &lines).unwrap();
    assert_eq!(shares, [lei("12.50"), lei("37.50")]);

    ledger.validate_documents(&user(), &[id]).unwrap();
    let booked: Vec<String> = ledger
        .document_entries(transport)
        .unwrap()
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect();
    assert_eq!(booked, ["371=401.00002 50.00", "4426=4427 10.50"]);
    assert_eq!(ledger.unpaid_fx(transport).unwrap(), lei("10"));
}

/// `Neachitat final` of the statements and the accounting balance of the printed reports.
#[test]
fn an_account_that_others_move_says_nothing_of_what_one_partner_owes() {
    let mut ledger = books();
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR", 0);
    // Money without an invoice stands only in the books, on the partner's own account.
    post(&mut ledger, "2026-02-03", "N1", "628", "401.00001", "40");
    let mut customer_at = |name: &str, account: &str| {
        let new = Partner {
            name: name.into(),
            account: Some(sym(account)),
            ..Partner::default()
        };
        let kind = PartnerKind::Customer;
        ledger.save_partner(&user(), kind, None, &new).unwrap().id
    };
    // Receipts paid at once stand on the cash account, two others share a collective one.
    let receipts = customer_at("BONURI", "5311");
    let first = customer_at("PRIMUL", "461");
    let second = customer_at("AL DOILEA", "461");
    post(&mut ledger, "2026-02-01", "C1", "5311", "5121", "500");
    for (number, customer, price) in [
        ("B1", receipts, "100"),
        ("A1", first, "100"),
        ("A2", second, "200"),
    ] {
        let head = header(Direction::Out, number, customer, "2026-02-05");
        validated(&mut ledger, &head, &[line("1", price, "707")]);
    }
    let range = (day("2026-02-01"), day("2026-02-28"));
    let finals = |direction| {
        ledger
            .statement_totals(direction, range.0, range.1, None)
            .unwrap()
            .into_iter()
            .map(|r| (r.partner, r.r#final, r.today))
            .collect::<Vec<_>>()
    };
    assert_eq!(finals(Direction::In), [(supplier, lei("40"), lei("0"))]);
    assert_eq!(
        finals(Direction::Out),
        [
            (receipts, lei("0"), lei("0")),
            (first, lei("121"), lei("121")),
            (second, lei("242"), lei("242")),
        ]
    );
    let balances = |direction| {
        let query = ReportQuery {
            kind: ReportKind::Unpaid,
            from: range.0,
            to: range.1,
            partner: None,
            currency: None,
        };
        ledger
            .partner_report(&Company::default(), direction, &query)
            .unwrap()
            .partners
            .into_iter()
            .map(|p| (p.partner, p.balance))
            .collect::<Vec<_>>()
    };
    assert_eq!(balances(Direction::Out), [(first, None), (second, None)]);
}
