//! Behaviour of the reference program as seen on 27.12.2026, where LibreConta differed from it:
//! settings, master data, orders, stock reports and the registers around them.
#![allow(clippy::unwrap_used)]

mod common;

use common::shop::{item, line, stock_header, warehouse};
use common::{
    books, customer, day, draft, header, lei, line as free_line, post, supplier, user, validated,
};
use libreconta_core::company::{Companies, Company};
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::fiscal_change::FiscalChange;
use libreconta_core::intrastat::Flow;
use libreconta_core::ledger::{Ledger, VatMode};
use libreconta_core::numbering::{NumberKind, NumberRange};
use libreconta_core::order::{OrderHeader, OrderLineInput};
use libreconta_core::partner::{DeliveryAddress, Partner, PartnerKind};
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::NewStockLine;
use libreconta_core::stock_report::{Report, StockFilter};
use libreconta_core::vehicle::{Leg, Paper, PaperKind, Trip, Vehicle};

#[test]
fn the_address_is_written_from_its_parts() {
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let parts = Company {
        name: "EXEMPLU SRL".into(),
        tax_code: "98765438".into(),
        county: "Cluj".into(),
        city: "Cluj-Napoca".into(),
        street: "Memorandumului".into(),
        number: "1".into(),
        block: "A".into(),
        floor: "2".into(),
        apartment: "7".into(),
        ..Company::default()
    };
    let made = companies.create(&user(), &parts).unwrap();
    assert_eq!(
        made.address,
        "Str. Memorandumului, nr. 1, bl. A, et. 2, ap. 7"
    );
    // A company typed with the single field keeps it as it is.
    let single = Company {
        name: "UNU SRL".into(),
        address: "Aleea Veche 3".into(),
        county: "Cluj".into(),
        ..parts.clone()
    };
    let single = Company {
        street: String::new(),
        number: String::new(),
        block: String::new(),
        floor: String::new(),
        apartment: String::new(),
        ..single
    };
    let single = companies.create(&user(), &single).unwrap();
    assert_eq!(single.address, "Aleea Veche 3");
    drop(companies);
    let companies = Companies::open(folder.path()).unwrap();
    assert_eq!(companies.get(&made.code).unwrap(), made);
    assert_eq!(companies.get(&single.code).unwrap(), single);

    // The fiscal address has the same twelve fields.
    let mut ledger = books();
    let mut options = ledger.options().unwrap();
    options.fiscal_city = "Turda".into();
    options.fiscal_street = "Bd. Eroilor".into();
    options.fiscal_number = "5".into();
    options.fiscal_staircase = "2".into();
    ledger.save_options(&user(), &options).unwrap();
    assert_eq!(
        ledger.options().unwrap().fiscal_address,
        "Bd. Eroilor, nr. 5, sc. 2"
    );
}

#[test]
fn explanations_and_the_branch_index_follow_their_ticks() {
    let mut ledger = books();
    let mut options = ledger.options().unwrap();
    assert!(options.partner_in_explanation && options.partner_in_explanation_out);
    assert!(!options.item_in_explanation && !options.item_in_explanation_out);
    options.partner_in_explanation_out = false;
    options.item_in_explanation = true;
    options.branch_index = "1A".into();
    assert!(ledger.save_options(&user(), &options).is_err());
    options.branch_index = "A1".into();
    options.branch_customers = false;
    ledger.save_options(&user(), &options).unwrap();

    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let suppliers = ledger.partners(PartnerKind::Supplier).unwrap();
    let customers = ledger.partners(PartnerKind::Customer).unwrap();
    assert_eq!(
        (suppliers[0].code.as_str(), customers[0].code.as_str()),
        ("00001A1", "00001")
    );
    let bought = validated(
        &mut ledger,
        &header(Direction::In, "F1", from, "2026-01-10"),
        &[free_line("1", "100", "628")],
    );
    let sold = validated(
        &mut ledger,
        &header(Direction::Out, "1", to, "2026-01-10"),
        &[free_line("1", "100", "707")],
    );
    let first = |ledger: &Ledger, id| ledger.document_entries(id).unwrap()[0].explanation.clone();
    assert_eq!(first(&ledger, bought), "Intrare FURNIZOR: ARTICOL");
    assert_eq!(first(&ledger, sold), "Ieșire");
}

#[test]
fn an_operation_on_tax_and_vat_can_be_changed_and_deleted() {
    let mut ledger = books();
    let today = day("2026-02-01");
    let change = |value: &str| FiscalChange {
        id: 0,
        kind: "vat".into(),
        value: value.into(),
        effective: day("2026-01-01"),
        note: String::new(),
    };
    let id = ledger
        .save_fiscal_change(&user(), None, &change("quarterly"), today)
        .unwrap();
    ledger
        .save_fiscal_change(&user(), Some(id), &change("none"), today)
        .unwrap();
    assert_eq!(ledger.fiscal_changes().unwrap().len(), 1);
    assert_eq!(ledger.settings().unwrap().vat, VatMode::None);
    ledger.delete_fiscal_change(&user(), id).unwrap();
    assert!(ledger.fiscal_changes().unwrap().is_empty());
    // What held before is not known, so the setting stays.
    assert_eq!(ledger.settings().unwrap().vat, VatMode::None);
    assert!(
        ledger
            .save_fiscal_change(&user(), Some(id), &change("monthly"), today)
            .is_err()
    );
}

#[test]
fn delivery_addresses_have_a_phone_and_an_email() {
    let mut ledger = books();
    let new = Partner {
        name: "CLIENT".into(),
        addresses: vec![DeliveryAddress {
            code: "D1".into(),
            address: "Str. Gării 2".into(),
            city: "Turda".into(),
            county: "CJ".into(),
            phone: "0264000111".into(),
            email: "depozit@example.ro".into(),
            ..DeliveryAddress::default()
        }],
        ..Partner::default()
    };
    let saved = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &new)
        .unwrap();
    let kept = &ledger.partners(PartnerKind::Customer).unwrap()[0].addresses;
    assert_eq!(kept, &new.addresses);
    let place = &ledger.places(Some(saved.id)).unwrap()[0];
    assert_eq!(
        (place.phone.as_str(), place.email.as_str()),
        ("0264000111", "depozit@example.ro")
    );
}

#[test]
fn a_document_is_ticked_once_and_a_range_has_a_numbering_mode() {
    let mut ledger = books();
    let range = NumberRange {
        id: 0,
        kind: NumberKind::Sale,
        year: 2026,
        first: "AA1".into(),
        last: "AA9".into(),
        user: String::new(),
        mode: "automat".into(),
        marked: false,
    };
    ledger.save_number_range(&user(), None, &range).unwrap();
    let saved = &ledger.number_ranges().unwrap()[0];
    assert_eq!((saved.mode.as_str(), saved.marked), ("automat", true));
    ledger
        .mark_number_kinds(&user(), &[NumberKind::Sale], false)
        .unwrap();
    ledger
        .mark_number_kinds(&user(), &[NumberKind::Payroll], true)
        .unwrap();
    assert!(!ledger.number_ranges().unwrap()[0].marked);
    // Every kind is ticked until it is unticked, as in the reference program.
    let ticked = ledger.marked_number_kinds().unwrap();
    assert_eq!(ticked.len(), NumberKind::ALL.len() - 1);
    assert!(!ticked.contains(&NumberKind::Sale));
}

fn order(ledger: &mut Ledger, direction: Direction, partner: i64, item: i64, quantity: &str) {
    let head = OrderHeader {
        direction,
        number: String::new(),
        date: day("2026-01-10"),
        delivery: Some(day("2026-01-15")),
        closed: None,
        partner,
        currency: String::new(),
        notes: String::new(),
    };
    let id = ledger.save_order(&user(), None, &head).unwrap();
    let new = OrderLineInput {
        item: Some(item),
        quantity: quantity.parse().unwrap(),
        price: "10".parse().unwrap(),
        ..OrderLineInput::default()
    };
    ledger.save_order_line(&user(), id, None, &new).unwrap();
}

#[test]
fn open_orders_show_in_the_order_status_and_in_the_stock() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let place = warehouse(&mut ledger, "DEPOZIT", false);
    let goods = item(&mut ledger, "MARFA", "01", "12.10");
    validated(
        &mut ledger,
        &header(Direction::In, "F1", from, "2026-01-05"),
        &[line(goods, "01", place, "5", "8")],
    );
    order(&mut ledger, Direction::Out, to, goods, "2");
    order(&mut ledger, Direction::In, from, goods, "10");

    let filter = StockFilter {
        from: day("2026-01-01"),
        to: day("2026-01-31"),
        ..StockFilter::default()
    };
    let row = &ledger.stock_report(&filter).unwrap()[0];
    assert_eq!(
        [row.left, row.ordered_in, row.ordered_out, row.available].map(|q| q.to_string()),
        ["5.000", "10.000", "2.000", "13.000"]
    );

    let rows = ledger
        .order_status(
            Direction::Out,
            day("2026-01-01"),
            day("2026-01-31"),
            day("2026-01-20"),
        )
        .unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(
        (row.item_type.as_str(), row.code.as_str(), row.days_late),
        ("Mărfuri", "00000001", 5)
    );
    assert_eq!((row.value, row.invoices.as_str()), (lei("20"), ""));
    let listed = ledger
        .orders(&Default::default(), day("2026-01-20"))
        .unwrap();
    assert_eq!(
        (listed[0].partner_code.as_str(), listed[0].consumptions),
        ("00001", 0)
    );
}

/// A stock voucher with one line, validated or not.
fn voucher(
    ledger: &mut Ledger,
    kind: StockKind,
    date: &str,
    place: i64,
    goods: i64,
    pieces: &str,
) -> i64 {
    let id = ledger
        .save_stock_document(&user(), None, &stock_header(kind, date, place))
        .unwrap()
        .id;
    let new = NewStockLine {
        item: goods,
        quantity: pieces.parse().unwrap(),
        ..NewStockLine::default()
    };
    ledger.save_stock_line(&user(), id, None, &new).unwrap();
    id
}

#[test]
fn reports_list_drafts_and_follow_inventory_objects() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let place = warehouse(&mut ledger, "DEPOZIT", false);
    let tool = item(&mut ledger, "BORMASINA", "06", "121");
    let goods = item(&mut ledger, "MATERIE", "02", "12.10");
    let buy = |ledger: &mut Ledger, number: &str, date: &str, new: NewLine| {
        validated(ledger, &header(Direction::In, number, from, date), &[new]);
    };
    buy(
        &mut ledger,
        "F1",
        "2026-01-05",
        line(tool, "06", place, "2", "100"),
    );
    buy(
        &mut ledger,
        "F2",
        "2026-01-06",
        line(tool, "06", place, "3", "100"),
    );
    buy(
        &mut ledger,
        "F3",
        "2026-01-07",
        line(goods, "02", place, "5", "8"),
    );
    // Three of the five go into use and one of them is scrapped.
    let used = voucher(&mut ledger, StockKind::Use, "2026-01-08", place, tool, "3");
    ledger.validate_stock_document(&user(), used).unwrap();
    let scrapped = voucher(
        &mut ledger,
        StockKind::Scrap,
        "2026-01-09",
        place,
        tool,
        "1",
    );
    ledger.validate_stock_document(&user(), scrapped).unwrap();
    voucher(
        &mut ledger,
        StockKind::Consumption,
        "2026-01-10",
        place,
        goods,
        "1",
    );
    draft(
        &mut ledger,
        &header(Direction::In, "F4", from, "2026-01-11"),
        &[line(goods, "02", place, "1", "9")],
    );

    let (start, end) = (day("2026-01-01"), day("2026-01-31"));
    let objects = ledger
        .commercial_report(Report::Objects, start, end)
        .unwrap();
    let entries: Vec<(String, String)> = objects
        .iter()
        .filter(|r| r.kind == "Intrare")
        .map(|r| {
            let shown = |q: Option<_>| {
                q.map_or_else(String::new, |q: libreconta_core::decimal::Quantity| {
                    q.to_string()
                })
            };
            (shown(r.in_use), shown(r.scrapped))
        })
        .collect();
    // The oldest entry is used up first: two of it and one of the next.
    assert_eq!(
        entries,
        [
            ("1.000".to_owned(), "1.000".to_owned()),
            ("1.000".to_owned(), "0.000".to_owned())
        ]
    );
    // The columns of the reference program show the days.
    let days: Vec<_> = objects
        .iter()
        .filter(|r| r.kind == "Intrare")
        .map(|r| (r.used_on, r.scrapped_on))
        .collect();
    assert_eq!(
        days,
        [
            (Some(day("2026-01-08")), Some(day("2026-01-09"))),
            (Some(day("2026-01-08")), None)
        ]
    );
    let consumed = ledger
        .commercial_report(Report::Consumption, start, end)
        .unwrap();
    assert_eq!(consumed.len(), 1);
    assert!(!consumed[0].validated);
    let bought = ledger
        .commercial_report(Report::Purchases, start, end)
        .unwrap();
    let drafts: Vec<(&str, &str)> = bought
        .iter()
        .filter(|r| !r.validated)
        .map(|r| (r.number.as_str(), r.account.as_str()))
        .collect();
    assert_eq!(drafts, [("F4", "301")]);
}

/// The reference program: 500 lei of goods from a supplier in the Union in 2026, nothing in 2025.
#[test]
fn intrastat_shows_the_goods_of_the_year_before_and_of_this_one() {
    let mut ledger = books();
    let new = Partner {
        name: "LIEFERANT".into(),
        country: "DE".into(),
        ..Partner::default()
    };
    let german = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &new)
        .unwrap()
        .id;
    let head = DocumentHeader {
        kind: "T".into(),
        ..header(Direction::In, "EU1", german, "2026-03-12")
    };
    validated(&mut ledger, &head, &[free_line("10", "50", "371")]);
    validated(
        &mut ledger,
        &DocumentHeader {
            kind: "T".into(),
            ..header(Direction::In, "EU2", german, "2026-02-12")
        },
        &[free_line("1", "70", "628")],
    );
    let data = ledger
        .intrastat("2026-03".parse().unwrap(), Flow::Arrivals)
        .unwrap();
    assert_eq!(data.years, [(2025, 0), (2026, 500)]);
}

/// A machine for own use, bought as a free line, enters the country like any goods. A service,
/// an advance and a discount do not.
#[test]
fn intrastat_takes_goods_for_own_use_without_an_article() {
    let mut ledger = books();
    let new = Partner {
        name: "LIEFERANT".into(),
        country: "DE".into(),
        ..Partner::default()
    };
    let german = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &new)
        .unwrap()
        .id;
    let head = DocumentHeader {
        kind: "T".into(),
        ..header(Direction::In, "EU1", german, "2026-03-12")
    };
    let lines = ["2131", "3028", "628", "4091", "609"].map(|to| free_line("1", "100", to));
    validated(&mut ledger, &head, &lines);
    let month = "2026-03".parse().unwrap();
    let data = ledger.intrastat(month, Flow::Arrivals).unwrap();
    assert_eq!((data.rows.len(), data.estimate), (2, 200));
    assert!(
        data.rows
            .iter()
            .all(|r| r.typed_code && r.nc_code.is_empty())
    );

    let own = libreconta_core::company::Company {
        tax_code: "98765438".into(),
        name: "EXEMPLU SRL".into(),
        ..libreconta_core::company::Company::default()
    };
    let refused = ledger.intrastat_xml(&own, month, Flow::Arrivals, false);
    assert!(refused.unwrap_err().to_string().contains("codul NC"));
    let row = data.rows[0].line;
    let typed = [(format!("{row}:nc_code"), "84571090".to_owned())].into();
    ledger
        .save_declaration_fields(&user(), "intrastat-arrivals", "2026-03", &typed)
        .unwrap();
    let data = ledger.intrastat(month, Flow::Arrivals).unwrap();
    assert_eq!(data.rows[0].nc_code, "84571090");
}

#[test]
fn a_vehicle_has_every_paper_of_the_reference_and_a_trip_its_times() {
    let mut ledger = books();
    let car = Vehicle {
        registration: "CJ 02 XYZ".into(),
        consumption: "7".parse().unwrap(),
        ..Vehicle::default()
    };
    let id = ledger.save_vehicle(&user(), None, &car).unwrap();
    for (kind, until) in [
        (PaperKind::Casco, "2026-06-01"),
        (PaperKind::OtherInsurance, "2026-07-01"),
        (PaperKind::Licence, "2026-08-01"),
        (PaperKind::Tachograph, "2026-09-01"),
        (PaperKind::Tax, "2026-10-01"),
    ] {
        let paper = Paper {
            vehicle: id,
            kind,
            valid_from: Some(day("2026-01-01")),
            valid_until: Some(day(until)),
            ..Paper::default()
        };
        ledger.save_vehicle_paper(&user(), &paper).unwrap();
    }
    let state = &ledger.vehicles(day("2026-01-01")).unwrap()[0];
    assert_eq!(
        [
            state.casco,
            state.other_insurance,
            state.licence,
            state.tachograph,
            state.tax
        ],
        [
            "2026-06-01",
            "2026-07-01",
            "2026-08-01",
            "2026-09-01",
            "2026-10-01"
        ]
        .map(|d| Some(day(d)))
    );
    let trip = Trip {
        vehicle: id,
        departure: "2026-03-02T08:00".into(),
        arrival: "2026-03-02T17:30".into(),
        value: lei("80"),
        norm: Some("8".parse().unwrap()),
        legs: vec![Leg {
            origin: "Cluj".into(),
            target: "Turda".into(),
            km: 100,
        }],
        ..Trip::default()
    };
    ledger.save_trip(&user(), &trip).unwrap();
    let sheet = &ledger
        .trips(id, day("2026-03-01"), day("2026-03-31"))
        .unwrap()[0];
    assert_eq!(sheet.trip.date, Some(day("2026-03-02")));
    assert_eq!(
        (sheet.normal_fuel.to_string(), sheet.trip.value),
        ("8.00".to_owned(), lei("80"))
    );
    let backwards = Trip {
        arrival: "2026-03-01T08:00".into(),
        ..trip
    };
    assert!(ledger.save_trip(&user(), &backwards).is_err());
}

/// The reference program: 2 055.50 lei are 403.16 EUR at the rate of 31 December of the year before.
#[test]
fn the_turnover_in_euro_is_at_the_rate_of_the_year_end() {
    let mut ledger = books();
    ledger
        .save_exchange_rate(&user(), "EUR", day("2025-12-31"), "5.0985".parse().unwrap())
        .unwrap();
    post(&mut ledger, "2026-01-10", "1", "4111", "707", "2055.50");
    let turnover = ledger.closing_turnover().unwrap();
    assert_eq!(turnover.euro, Some(lei("403.16")));
}
