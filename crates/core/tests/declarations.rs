//! Financial statements, SAF-T, shareholders, management situations, vehicles, per diem
//! and work norms.
#![allow(clippy::unwrap_used)]

mod common;

use std::process::Command;

use common::february::february;
use common::payroll::{hire, popescu};
use common::{books, closed_january, day, dump, entries, lei, sym, user};
use libreconta_core::asset::Asset;
use libreconta_core::catalog::{Group, GroupCategory};
use libreconta_core::catalog::{Warehouse, WarehouseKind};
use libreconta_core::dashboard::{ActivityRow, Weight};
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::per_diem::{HOME, NewPerDiem};
use libreconta_core::saft::{Declaration, SaftCompany, SaftRequest};
use libreconta_core::shareholder::{NewDividend, Shareholder};
use libreconta_core::statements::{
    Edit, EntityType, FormCode, FormulaEdit, GeneralData, Statement,
};
use libreconta_core::vehicle::{Leg, Paper, PaperKind, Trip, Vehicle};
use libreconta_core::work_norm::{NewRecord, Norm};

fn failed(statement: &Statement) -> Vec<&str> {
    statement
        .checks
        .iter()
        .filter(|c| !c.ok)
        .map(|c| c.detail.as_str())
        .collect()
}

fn depot(ledger: &mut Ledger) -> i64 {
    let store = Warehouse {
        id: 0,
        code: String::new(),
        name: "DEPOZIT".into(),
        kind: WarehouseKind::QuantityValue,
        keeper: String::new(),
        at_sale_price: false,
        analytic_371: None,
        analytic_378: None,
        analytic_4428: None,
        analytic_607: None,
        analytic_707: None,
        vat: None,
        activity: None,
    };
    ledger.save_warehouse(&user(), None, &store).unwrap().id
}

fn goods(ledger: &mut Ledger) -> i64 {
    let item = libreconta_core::catalog::Item {
        name: "PRODUS STOC".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        ..Default::default()
    };
    ledger.save_item(&user(), None, &item).unwrap().id
}

fn stocked(store: i64, item: i64, quantity: &str, price: &str, account: &str) -> NewLine {
    NewLine {
        item_type: Some("01".into()),
        warehouse: Some(store),
        item: Some(item),
        ..common::line(quantity, price, account)
    }
}

/// February with its stock: 20 pieces bought and 15 sold, then the month closed.
fn closed_february() -> Ledger {
    let mut ledger = february();
    let (store, item) = (depot(&mut ledger), goods(&mut ledger));
    let supplier = ledger.partners(PartnerKind::Supplier).unwrap()[0].id;
    let customer = ledger.partners(PartnerKind::Customer).unwrap()[0].id;
    for (number, date, price) in [("S1", "2026-02-17", "10"), ("S2", "2026-02-18", "12")] {
        common::validated(
            &mut ledger,
            &common::header(Direction::In, number, supplier, date),
            &[stocked(store, item, "10", price, "371")],
        );
    }
    common::validated(
        &mut ledger,
        &common::header(Direction::Out, "", customer, "2026-02-19"),
        &[stocked(store, item, "15", "20", "707")],
    );
    ledger.close_stock(&user()).unwrap();
    ledger.close_vat(&user(), true).unwrap();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
    ledger
}

#[test]
fn the_balance_sheet_and_the_profit_account_agree_after_january() {
    let ledger = closed_january();
    for (entity, profit_row, result_row) in [
        (EntityType::Micro, "008", "043"),
        (EntityType::Small, "069", "043"),
        (EntityType::Large, "069", "097"),
    ] {
        let statement = ledger.statement(day("2026-01-31"), Some(entity)).unwrap();
        assert_eq!(failed(&statement), Vec::<&str>::new(), "{entity:?}");
        assert!(statement.problems.is_empty(), "{:?}", statement.problems);
        assert!(statement.interim);
        assert_eq!(statement.form(FormCode::F20).value(profit_row, 1), 500);
        assert_eq!(statement.form(FormCode::F10).value(result_row, 1), 500);
        // Informative data: one unit with a profit of 500.
        let informative = statement.form(FormCode::F30);
        assert_eq!(
            (informative.value("001", 0), informative.value("001", 1)),
            (1, 500)
        );
    }
    let statement = ledger
        .statement(day("2026-01-31"), Some(EntityType::Micro))
        .unwrap();
    let sheet = statement.form(FormCode::F10);
    // 1 500.50 in the bank and 1 815 to collect, against 1 210 to pay, 105 of VAT, the
    // capital and the profit.
    assert_eq!([sheet.value("008", 0), sheet.value("030", 0)], [1501, 1501]);
    assert_eq!([sheet.value("008", 1), sheet.value("006", 1)], [1501, 1815]);
    assert_eq!(statement.form(FormCode::F20).value("001", 1), 1500);
}

#[test]
fn the_year_to_date_after_february_and_its_typed_values() {
    let mut ledger = closed_february();
    let end = day("2026-02-28");
    let statement = ledger.statement(end, Some(EntityType::Micro)).unwrap();
    // January made 500 and February lost 325.50.
    assert_eq!(statement.form(FormCode::F20).value("008", 1), 175);
    assert_eq!(statement.form(FormCode::F10).value("043", 1), 175);
    // Each row is rounded on its own, so the two sides differ by one leu.
    let apart = failed(&statement);
    assert_eq!(apart.len(), 1, "{apart:?}");
    assert!(
        apart[0].contains("este 1 676 lei") && apart[0].contains("dă 1 675 lei"),
        "{apart:?}"
    );
    assert!(apart[0].ends_with("Diferența este de 1 lei."), "{apart:?}");
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    assert!(
        ledger
            .save_statement_version(&careful, end, EntityType::Micro, "v1")
            .is_err()
    );

    // The accountant settles it by hand, and the total follows the typed value.
    let edit = |value| Edit {
        end,
        entity: EntityType::Micro,
        form: FormCode::F10,
        code: "008".into(),
        column: 1,
        value,
    };
    let cash = statement.form(FormCode::F10).value("008", 1);
    ledger
        .save_statement_value(&user(), &edit(Some(cash + 1)))
        .unwrap();
    let changed = ledger.statement(end, Some(EntityType::Micro)).unwrap();
    assert_eq!(
        changed.form(FormCode::F10).value("009", 1),
        statement.form(FormCode::F10).value("009", 1) + 1
    );
    assert_eq!(failed(&changed), Vec::<&str>::new());
    let version = ledger
        .save_statement_version(&user(), end, EntityType::Micro, "v1")
        .unwrap();
    ledger.save_statement_value(&user(), &edit(None)).unwrap();
    let values = ledger.statement_version_values(version).unwrap();
    let kept = values
        .iter()
        .find(|v| v.form == "F10" && v.code == "008" && v.column == 1)
        .unwrap();
    assert_eq!((kept.value, kept.typed), (cash + 1, true));
    assert_eq!(ledger.statement_versions().unwrap().len(), 1);
    ledger.delete_statement_version(&user(), version).unwrap();

    let formula = |formula: &str| FormulaEdit {
        entity: EntityType::Micro,
        form: FormCode::F10,
        code: "008".into(),
        column: 0,
        formula: formula.into(),
    };
    ledger
        .save_statement_formula(&user(), &formula("5121,d"))
        .unwrap();
    let changed = ledger.statement(end, Some(EntityType::Micro)).unwrap();
    assert!(changed.form(FormCode::F10).value("008", 1) < cash);
    // The cash account is now in no row, and the screen says so.
    assert!(
        changed.problems.iter().any(|p| p.contains("Contul 5311")),
        "{:?}",
        changed.problems
    );
    for wrong in ["5121,x", "r999", "r009"] {
        assert!(
            ledger
                .save_statement_formula(&user(), &formula(wrong))
                .is_err(),
            "{wrong}"
        );
    }
    ledger
        .save_statement_formula(&user(), &formula(""))
        .unwrap();
    assert_eq!(
        ledger
            .statement(end, Some(EntityType::Micro))
            .unwrap()
            .form(FormCode::F10)
            .value("008", 1),
        cash
    );
}

#[test]
fn statements_refuse_what_they_cannot_do() {
    let mut ledger = closed_january();
    assert!(ledger.statement(day("2024-12-31"), None).is_err());
    assert!(ledger.statement(day("2026-01-30"), None).is_err());
    // Without closing, the result is missing from 121 and the screen says so.
    let mut open = common::january();
    let statement = open
        .statement(day("2026-01-31"), Some(EntityType::Micro))
        .unwrap();
    assert!(
        statement.problems[0].contains("închiderea"),
        "{:?}",
        statement.problems
    );
    assert!(!failed(&statement).is_empty());
    assert_eq!(statement.suggested, EntityType::Micro);
    // A debtor balance on a debt account goes to no row, and is named.
    common::post(&mut open, "2026-01-31", "X", "401", "5121", "5000");
    let statement = open
        .statement(day("2026-01-31"), Some(EntityType::Micro))
        .unwrap();
    assert!(
        statement
            .problems
            .iter()
            .any(|p| p.starts_with("Contul 401 are sold debitor")),
        "{:?}",
        statement.problems
    );
    let data = GeneralData {
        entity: Some(EntityType::Small),
        administrator: "Popescu Ion".into(),
        ..GeneralData::default()
    };
    ledger.save_general_data(&user(), &data).unwrap();
    assert_eq!(ledger.general_data().unwrap(), data);
    assert_eq!(
        ledger.statement(day("2026-01-31"), None).unwrap().entity,
        EntityType::Small
    );
}

#[test]
fn management_situations_show_the_profit_of_each_month() {
    let ledger = closed_february();
    let series = ledger
        .management_series(day("2026-01-01"), day("2026-02-28"))
        .unwrap();
    assert!(!series.daily);
    let profit: Vec<String> = series.points.iter().map(|p| p.profit.to_string()).collect();
    assert_eq!(profit, ["500.00", "-325.50"]);
    let january = ledger
        .management_series(day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert!(january.daily);
    assert_eq!(january.points.len(), 31);
    assert_eq!(january.total.profit, lei("500"));
    let activities = ledger
        .activity_profit(day("2026-01-01"), day("2026-02-28"), Weight::Income)
        .unwrap();
    assert!(activities.unshared);
    assert_eq!(
        activities.total_income - activities.total_expense,
        lei("174.50")
    );
}

/// The figures seen in the reference program: entries with an activity of their own, one of an upper
/// level, and 90 lei with none, shared by the direct expenses.
#[test]
fn activities_take_the_entries_given_to_them_and_share_the_rest() {
    let mut ledger = books();
    let mut activity = |code: &str| {
        let group = Group {
            code: code.into(),
            name: code.into(),
            ..Group::default()
        };
        ledger
            .save_group(&user(), GroupCategory::Activities, None, &group)
            .unwrap()
            .id
    };
    let (upper, first, _second) = (activity("001"), activity("001.01"), activity("001.02"));
    for (debit, credit, amount, chosen) in [
        ("628", "462", "100", Some(first)),
        ("628", "462", "50", Some(upper)),
        ("628", "462", "90", None),
        ("461", "707", "300", Some(first)),
    ] {
        common::post(&mut ledger, "2026-01-10", "NC", debit, credit, amount);
        let entry = entries(&ledger).len();
        let id = ledger
            .entries(day("2026-01-01"), day("2026-01-31"))
            .unwrap()[entry - 1]
            .id;
        ledger.save_entry_activity(&user(), id, chosen).unwrap();
    }
    let report = |weight| {
        ledger
            .activity_profit(day("2026-01-01"), day("2026-01-31"), weight)
            .unwrap()
    };
    let expense = |rows: &[ActivityRow]| -> Vec<String> {
        rows.iter()
            .map(|r| format!("{} {} {}", r.code, r.direct_expense, r.indirect_expense))
            .collect()
    };
    let shared = report(Weight::Expense);
    assert_eq!(
        expense(&shared.rows),
        [
            "001 150.00 90.00",
            "001.01 100.00 140.00",
            "001.02 0.00 0.00"
        ]
    );
    assert_eq!(shared.all.direct_expense, lei("150"));
    assert_eq!(shared.all.indirect_expense, lei("90"));
    assert_eq!(shared.rows[1].direct_income, lei("300"));
    assert_eq!(shared.rows[1].profit, lei("60"));
    assert_eq!(shared.rows[1].accounts.len(), 2);
    let kept = report(Weight::None);
    assert_eq!(
        expense(&kept.rows),
        ["001 150.00 0.00", "001.01 100.00 0.00", "001.02 0.00 0.00"]
    );
    assert!(!kept.unshared);
}

#[test]
fn a_person_who_lives_in_romania_is_saved_from_the_form_only_with_a_cnp() {
    let typed = |tax_code: &str, legal_person, country: &str| {
        let data = Shareholder {
            tax_code: tax_code.into(),
            legal_person,
            country: country.into(),
            ..Shareholder::default()
        };
        data.check_typed()
    };
    assert!(typed("", false, "").is_err());
    assert!(typed("1800101221145", false, "RO").is_err());
    assert!(typed("1800101221144", false, "ro").is_ok());
    // Companies and persons from abroad have other codes.
    assert!(typed("", true, "RO").is_ok());
    assert!(typed("", false, "DE").is_ok());
}

#[test]
fn dividends_are_split_taxed_and_booked() {
    let mut ledger = closed_january();
    let mut holder = |name: &str, share: &str| {
        let data = Shareholder {
            name: name.into(),
            share: share.parse().unwrap(),
            ..Shareholder::default()
        };
        ledger.save_shareholder(&user(), None, &data).unwrap()
    };
    let first = holder("ALFA", "75");
    holder("BETA", "20");
    assert_eq!(first.dividend_account, Some(sym("457.0001")));
    assert_eq!(ledger.beneficial_owners().unwrap().len(), 1);
    let new = NewDividend {
        number: "1/2026".into(),
        date: day("2026-02-10"),
        year: 2025,
        total: lei("1000"),
        exempt: Vec::new(),
    };
    assert!(
        ledger.split_dividend(&new).is_err(),
        "the shares are not 100%"
    );
    let third = Shareholder {
        name: "GAMA".into(),
        share: "5".parse().unwrap(),
        ..Shareholder::default()
    };
    ledger.save_shareholder(&user(), None, &third).unwrap();
    let too_much = Shareholder {
        name: "DELTA".into(),
        share: "0.01".parse().unwrap(),
        ..Shareholder::default()
    };
    assert!(ledger.save_shareholder(&user(), None, &too_much).is_err());
    let before = entries(&ledger).len();
    let id = ledger.distribute_dividend(&user(), &new).unwrap();
    assert_eq!(
        entries(&ledger)[before..],
        [
            "117=457.0001 750.00",
            "457.0001=446 120.00",
            "117=457.0002 200.00",
            "457.0002=446 32.00",
            "117=457.0003 50.00",
            "457.0003=446 8.00",
        ]
    );
    let dividend = &ledger.dividends().unwrap()[0];
    assert_eq!(dividend.tax_deadline, day("2027-01-25"));
    assert!(ledger.delete_shareholder(&user(), first.id).is_err());
    common::post(&mut ledger, "2026-02-11", "OP", "457.0001", "5121", "630");
    assert!(ledger.delete_dividend(&user(), id).is_err(), "paid");
    let paid = ledger
        .entries(day("2026-02-11"), day("2026-02-11"))
        .unwrap()[0]
        .id;
    ledger.delete_entry(&user(), paid).unwrap();
    ledger.delete_dividend(&user(), id).unwrap();
    assert_eq!(entries(&ledger).len(), before);
}

fn trip(employee: i64, country: &str, granted: Option<&str>) -> NewPerDiem {
    NewPerDiem {
        employee,
        country: country.into(),
        currency: String::new(),
        departure: "2026-07-06T08:00".into(),
        arrival: "2026-07-11T08:00".into(),
        rate: Some("4.9248".parse().unwrap()),
        granted: granted.map(lei),
        account: None,
        paid_on: None,
        purpose: "Montaj".into(),
        destination: "Berlin".into(),
    }
}

#[test]
fn per_diem_follows_both_limits_of_the_tax_code() {
    let mut ledger = books();
    // July 2026 has 23 working days.
    let employee = hire(&mut ledger, &popescu("3000"));
    let home = ledger
        .per_diem_amounts(&trip(employee, HOME, Some("60")))
        .unwrap()
        .0;
    assert_eq!(
        (home.half_days, home.total, home.exempt, home.taxable),
        (10, lei("300"), lei("287.50"), lei("12.50"))
    );
    // Abroad the salary limit is lower: 3000 / 23 * 3 * 5 days.
    let abroad = ledger
        .per_diem_amounts(&trip(employee, "Germania", Some("87.50")))
        .unwrap()
        .0;
    assert_eq!(
        (abroad.total, abroad.exempt, abroad.taxable),
        (lei("2154.60"), lei("1956.45"), lei("198.15"))
    );
    let id = ledger
        .save_per_diem(&user(), None, &trip(employee, "Germania", Some("87.50")))
        .unwrap();
    let saved = ledger.per_diem(id).unwrap();
    assert_eq!(saved.account, sym("542.000001"));
    ledger
        .pay_per_diem(&user(), id, day("2026-07-13"), &sym("5121"), None)
        .unwrap();
    // The free part is a travel expense at once.
    assert_eq!(
        entries(&ledger),
        ["542.000001=5121 1956.45", "625=542.000001 1956.45"]
    );
    assert!(
        ledger
            .save_per_diem(&user(), Some(id), &trip(employee, HOME, None))
            .is_err()
    );
    assert!(
        ledger.per_diem_to_payroll(&user(), id).is_err(),
        "no payroll yet"
    );
    let payroll = ledger
        .create_payroll(&user(), "2026-07".parse().unwrap(), None)
        .unwrap()
        .id;
    assert_eq!(ledger.per_diem_to_payroll(&user(), id).unwrap(), lei("198"));
    assert_eq!(ledger.per_diem_to_payroll(&user(), id).unwrap(), lei("198"));
    assert_eq!(
        ledger.payroll_lines(payroll).unwrap()[0].input.items[3],
        lei("198")
    );
    let euro_needed = NewPerDiem {
        currency: "USD".into(),
        ..trip(employee, "Germania", None)
    };
    assert!(ledger.per_diem_amounts(&euro_needed).is_err());
}

#[test]
fn vehicles_warn_before_a_document_expires() {
    let mut ledger = books();
    let car = Vehicle {
        registration: "cj 01 abc".into(),
        consumption: "7.5".parse().unwrap(),
        ..Vehicle::default()
    };
    let id = ledger.save_vehicle(&user(), None, &car).unwrap();
    assert!(ledger.save_vehicle(&user(), None, &car).is_err());
    let paper = |kind, until: &str| Paper {
        vehicle: id,
        kind,
        valid_from: Some(day("2026-01-01")),
        valid_until: Some(day(until)),
        cost: lei("100"),
        ..Paper::default()
    };
    ledger
        .save_vehicle_paper(&user(), &paper(PaperKind::Insurance, "2026-03-06"))
        .unwrap();
    ledger
        .save_vehicle_paper(&user(), &paper(PaperKind::Inspection, "2027-03-06"))
        .unwrap();
    let state = &ledger.vehicles(day("2026-03-01")).unwrap()[0];
    assert_eq!(state.vehicle.registration, "CJ 01 ABC");
    assert_eq!(
        state.alerts,
        ["CJ 01 ABC Asigurare obligatorie expiră la 06.03.2026"]
    );
    // Ten days ahead, as in the reference program.
    assert_eq!(
        ledger.vehicles(day("2026-02-24")).unwrap()[0].alerts.len(),
        1
    );
    assert!(
        ledger.vehicles(day("2026-02-23")).unwrap()[0]
            .alerts
            .is_empty()
    );
    assert!(
        ledger.vehicles(day("2026-02-01")).unwrap()[0]
            .alerts
            .is_empty()
    );
    let leg = |from: &str, to: &str, km| Leg {
        origin: from.into(),
        target: to.into(),
        km,
    };
    let route = Trip {
        vehicle: id,
        date: Some(day("2026-03-02")),
        odometer_start: 1000,
        legs: vec![leg("Cluj", "Turda", 40), leg("Turda", "Cluj", 40)],
        ..Trip::default()
    };
    ledger.save_trip(&user(), &route).unwrap();
    let sheet = &ledger
        .trips(id, day("2026-03-01"), day("2026-03-31"))
        .unwrap()[0];
    assert_eq!(
        (
            sheet.km,
            sheet.trip.odometer_end,
            sheet.normal_fuel.to_string()
        ),
        (80, 1080, "6.00".to_owned())
    );
    assert_eq!(
        ledger
            .paper_report(None, day("2026-01-01"), day("2026-12-31"))
            .unwrap()
            .len(),
        2
    );
    ledger.delete_vehicle(&user(), id).unwrap();
    assert!(ledger.vehicle_papers(id).unwrap().is_empty());
}

#[test]
fn work_norms_add_up_time_and_value() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &popescu("5000"));
    let norm = Norm {
        name: "PIESA X".into(),
        unit: "buc".into(),
        minutes: 30,
        price: "50".parse().unwrap(),
        ..Norm::default()
    };
    let defined = norm.clone();
    let norm = ledger.save_norm(&user(), None, &norm).unwrap();
    let record = NewRecord {
        date: day("2026-02-03"),
        employee,
        norm,
        quantity: "2.5".parse().unwrap(),
        note: String::new(),
    };
    ledger.save_work_record(&user(), None, &record).unwrap();
    let saved = &ledger
        .work_records(day("2026-02-01"), day("2026-02-28"))
        .unwrap()[0];
    assert_eq!((saved.total_minutes, saved.value), (75, lei("125")));
    assert!(ledger.delete_norm(&user(), norm).is_err());
    // As in the reference program, a change of the list leaves what was recorded before.
    let changed = Norm {
        name: "PIESA Y".into(),
        price: "60".parse().unwrap(),
        ..defined
    };
    ledger.save_norm(&user(), Some(norm), &changed).unwrap();
    let records = |ledger: &Ledger| {
        ledger
            .work_records(day("2026-02-01"), day("2026-02-28"))
            .unwrap()
    };
    let kept = &records(&ledger)[0];
    assert_eq!(
        (kept.norm_name.as_str(), kept.value),
        ("PIESA X", lei("125"))
    );
    // Four decimals: 3 pieces at 10.555 make 31.67.
    let fine = Norm {
        name: "PIESA Z".into(),
        price: "10.555".parse().unwrap(),
        ..Norm::default()
    };
    let fine = ledger.save_norm(&user(), None, &fine).unwrap();
    let again = NewRecord {
        norm: fine,
        quantity: "3".parse().unwrap(),
        ..record.clone()
    };
    ledger
        .save_work_record(&user(), Some(kept.id), &again)
        .unwrap();
    assert_eq!(records(&ledger)[0].value, lei("31.67"));
}

fn company() -> SaftCompany {
    SaftCompany {
        name: "FIRMA & FIII SRL".into(),
        tax_code: "1235".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. Memorandumului 1".into(),
        iban: "RO49AAAA1B31007593840000".into(),
    }
}

fn represented(ledger: &mut Ledger) {
    let data = GeneralData {
        contact_first_name: "Ion".into(),
        contact_last_name: "Popescu".into(),
        phone: "0264000000".into(),
        ..GeneralData::default()
    };
    ledger.save_general_data(&user(), &data).unwrap();
    for kind in [PartnerKind::Supplier, PartnerKind::Customer] {
        for partner in ledger.partners(kind).unwrap() {
            let located = Partner {
                city: "Cluj-Napoca".into(),
                county: "CJ".into(),
                ..partner.clone()
            };
            ledger
                .save_partner(&user(), kind, Some(partner.id), &located)
                .unwrap();
        }
    }
}

fn request(declaration: Declaration, month: &str) -> SaftRequest {
    SaftRequest {
        declaration,
        month: month.parse().unwrap(),
        test: true,
        vat_status: String::new(),
    }
}

/// Writes the file and checks it against the ANAF schema with `xmllint`, when the
/// program is installed or `XMLLINT` names it.
fn written(ledger: &Ledger, request: &SaftRequest) -> String {
    let mut bytes = Vec::new();
    let company = company();
    ledger
        .saft_file(&company, request)
        .unwrap()
        .write(&mut bytes)
        .unwrap();
    let xml = String::from_utf8(bytes).unwrap();
    let kind = format!("{:?}", request.declaration).to_lowercase();
    dump(&format!("d406-{kind}.xml"), xml.as_bytes());
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("d406.xml");
    std::fs::write(&path, &xml).unwrap();
    let xmllint = std::env::var("XMLLINT").unwrap_or_else(|_| "xmllint".into());
    let schema = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/Ro_SAFT_Schema_v249_2025.xsd"
    );
    match Command::new(xmllint)
        .args(["--noout", "--schema", schema])
        .arg(&path)
        .output()
    {
        Ok(out) => assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        ),
        Err(_) => eprintln!("xmllint is not installed; the schema was not checked"),
    }
    xml
}

#[test]
fn saft_of_february_lists_what_it_cannot_tell_and_then_writes_the_file() {
    let mut ledger = closed_february();
    let month = request(Declaration::Monthly, "2026-02");
    assert!(ledger.saft_file(&company(), &month).is_err());
    represented(&mut ledger);

    assert!(
        ledger
            .save_saft_document_code(&user(), 1, "21".parse().unwrap(), "999999")
            .is_err()
    );

    let preview = ledger.saft_preview(&company(), &month).unwrap();
    assert!(preview.problems.iter().all(|p| !p.blocking));
    let codes: Vec<String> = preview
        .entries
        .iter()
        .filter(|e| !e.debit_code.is_empty() || !e.credit_code.is_empty())
        .map(|e| {
            format!(
                "{} {}={} {} {}|{}",
                e.document, e.debit, e.credit, e.amount, e.debit_code, e.credit_code
            )
        })
        .collect();
    // The codes that the reference program gives the same month: they stand on the base of the tax,
    // as ANAF's guide of D406 (section 3) says.
    for expected in [
        "FF10 628=401.00001 100.00 301104|",
        // Half of the fuel VAT cannot be deducted. The reference program has 301104 on the base; the list of
        // ANAF has a code for each half.
        "FF10 6022=401.00001 200.00 341104 391104|",
        "FF10 6022=4426 21.00 |391104",
        // Reverse charge.
        "FT1 371=401.00001 100.00 300906|",
        "FT1 4426=4427 21.00 300906|300906",
        // Purchases under the pro-rata.
        "NI1 628=401.00001 100.00 361104|",
        "NP1 628=401.00001 100.00 361104|",
        // Delivery note: VAT not yet due.
        "AV1 371=408.00001 100.00 380106|",
        // Cash VAT waits for the payment, which has the code of the deduction.
        "TI1 628=401.00001 100.00 301305|",
        "TI1 4426=4428.TP 10.50 301104|301305",
        "1 4111.00001=707 255.50 |310344",
    ] {
        assert!(
            codes.iter().any(|c| c == expected),
            "{expected}\n{codes:#?}"
        );
    }

    let xml = written(&ledger, &month);
    for expected in [
        "<HeaderComment>L</HeaderComment>",
        "<Name>FIRMA &amp; FIII SRL</Name>",
        "<RegistrationNumber>RO1235</RegistrationNumber>",
        "<SupplierID>001235</SupplierID>",
        "<AccountID>40100001</AccountID>",
        "<AccountID>411100001</AccountID>",
        "<TaxCode>310344</TaxCode>",
        "<TaxCode>000000</TaxCode>",
        "<PaymentMethod>03</PaymentMethod>",
    ] {
        assert!(xml.contains(expected), "{expected}");
    }
    // The journal balances, and its totals are those of the entries.
    let total: libreconta_core::money::Money = preview.entries.iter().map(|e| e.amount).sum();
    assert!(xml.contains(&format!("<TotalDebit>{total}</TotalDebit>")));
    let quarter = request(Declaration::Quarterly, "2026-02");
    assert!(ledger.saft_preview(&company(), &quarter).is_err());
}

#[test]
fn saft_declarations_of_assets_and_stock_follow_the_schema() {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-02".parse().unwrap())
        .unwrap();
    represented(&mut ledger);
    let asset = Asset {
        id: 0,
        number: String::new(),
        name: "LAPTOP".into(),
        document: "F9".into(),
        warehouse: None,
        class: "2.2.9.".into(),
        date: Some(day("2026-01-10")),
        value: lei("6000"),
        months: 0,
        method: libreconta_core::asset::Method::Linear,
        account: Some(sym("214")),
        depreciation_account: Some(sym("2814")),
        expense_account: Some(sym("6811")),
        remaining: None,
        remaining_months: None,
    };
    ledger.save_asset(&user(), None, &asset).unwrap();
    ledger.close_depreciation(&user()).unwrap();
    let year = request(Declaration::Assets, "2026-12");
    let xml = written(&ledger, &year);
    assert!(xml.contains("<HeaderComment>A</HeaderComment>"));
    assert!(xml.contains("<AssetTransactionType>30</AssetTransactionType>"));
    assert!(xml.contains("<BookValueEnd>"));

    let (store, item) = (depot(&mut ledger), goods(&mut ledger));
    let supplier = common::supplier(&mut ledger);
    represented(&mut ledger);
    common::validated(
        &mut ledger,
        &common::header(Direction::In, "A1", supplier, "2026-02-04"),
        &[stocked(store, item, "10", "3", "371")],
    );
    let stock = request(Declaration::Stock, "2026-02");
    let xml = written(&ledger, &stock);
    for expected in [
        "<ClosingStockQuantity>10.000</ClosingStockQuantity>",
        "<MovementType>10</MovementType>",
        "<ProductCode>00000001</ProductCode>",
    ] {
        assert!(xml.contains(expected), "{expected}");
    }
}

/// 1 000 lei granted at home, of which 287.50 are free and 712.50 taxable.
#[test]
fn the_taxable_per_diem_is_not_paid_twice() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &popescu("3000"));
    let granted = trip(employee, HOME, Some("200"));
    let id = ledger.save_per_diem(&user(), None, &granted).unwrap();
    let payroll = ledger
        .create_payroll(&user(), "2026-07".parse().unwrap(), None)
        .unwrap()
        .id;
    ledger
        .pay_per_diem(&user(), id, day("2026-07-13"), &sym("5311"), None)
        .unwrap();
    assert_eq!(ledger.per_diem_to_payroll(&user(), id).unwrap(), lei("713"));
    // With the taxable part on the payroll, cash pays the free part only.
    assert!(
        ledger
            .pay_per_diem(
                &user(),
                id,
                day("2026-07-14"),
                &sym("5311"),
                Some(lei("712.50"))
            )
            .is_err()
    );
    ledger.validate_payroll(&user(), payroll).unwrap();
    assert_eq!(common::balance(&ledger, "625"), "287.50");
    assert_eq!(common::balance(&ledger, "542.000001"), "0.00");
}

#[test]
fn the_taxable_per_diem_comes_with_the_update_and_a_trip_abroad_is_paid_in_currency() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &popescu("3000"));
    let payroll = ledger
        .create_payroll(&user(), "2026-07".parse().unwrap(), None)
        .unwrap()
        .id;
    let home = trip(employee, HOME, Some("200"));
    let id = ledger.save_per_diem(&user(), None, &home).unwrap();
    ledger
        .pay_per_diem(&user(), id, day("2026-07-13"), &sym("5311"), None)
        .unwrap();
    ledger.refresh_payroll(&user(), payroll).unwrap();
    let line = ledger.payroll_lines(payroll).unwrap().remove(0);
    assert_eq!(line.input.items[3], lei("713"));

    let abroad = trip(employee, "Germania", Some("87.50"));
    let id = ledger.save_per_diem(&user(), None, &abroad).unwrap();
    let rate = "4.9".parse().unwrap();
    let pay = |ledger: &mut Ledger, amount: Option<&str>| {
        ledger.pay_per_diem_at(
            &user(),
            id,
            day("2026-07-13"),
            &sym("5314"),
            amount.map(lei),
            Some(rate),
        )
    };
    pay(&mut ledger, Some("280")).unwrap();
    // 280 EUR at 4.9 lei, and no expense booked before the decont.
    let entry = ledger
        .entries(day("2026-07-13"), day("2026-07-13"))
        .unwrap()
        .into_iter()
        .find(|e| e.credit == sym("5314"))
        .unwrap();
    assert_eq!(entry.amount, lei("1372"));
    assert!(pay(&mut ledger, Some("10")).is_err(), "paid once");
}

#[test]
fn cash_above_the_free_per_diem_is_asked_about_before_the_payroll_takes_it() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &popescu("3000"));
    let granted = trip(employee, HOME, Some("200"));
    let id = ledger.save_per_diem(&user(), None, &granted).unwrap();
    ledger
        .create_payroll(&user(), "2026-07".parse().unwrap(), None)
        .unwrap();
    ledger
        .pay_per_diem(
            &user(),
            id,
            day("2026-07-13"),
            &sym("5311"),
            Some(lei("1000")),
        )
        .unwrap();
    assert_eq!(
        entries(&ledger),
        ["542.000001=5311 1000.00", "625=542.000001 287.50"]
    );
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let asked = ledger.per_diem_to_payroll(&careful, id).unwrap_err();
    assert!(asked.to_string().contains("712.50 lei"), "{asked}");
    // Removing the payment takes its expense with it.
    let paid = ledger
        .entries(day("2026-07-13"), day("2026-07-13"))
        .unwrap()[0]
        .id;
    ledger.delete_entry(&user(), paid).unwrap();
    assert!(entries(&ledger).is_empty());
}
