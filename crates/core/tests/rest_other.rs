//! Deferred VAT adjustments, the pro-rata of return 300, the payslips of a whole payroll
//! and the declaration that goes with parental days.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, signed_books};
use common::payroll::{february_payroll, popescu};
use common::{books, day, header, lei, line, partner, post, user, validated};
use libreconta_core::declaration::Fields;
use libreconta_core::document::{Direction, DocumentHeader};
use libreconta_core::employee::{Employee, Leave, LeaveKind};
use libreconta_core::partner::PartnerKind;
use libreconta_core::per_diem::NewPerDiem;

#[test]
fn the_deferred_vat_is_brought_to_the_unsettled_invoices() {
    let mut ledger = books();
    assert!(ledger.vat_adjustments().unwrap().is_empty());
    // VAT that waits for a collection which no invoice explains.
    post(&mut ledger, "2026-01-10", "N1", "4111", "4428.TI", "210");
    let found: Vec<String> = ledger
        .vat_adjustments()
        .unwrap()
        .iter()
        .map(|a| format!("{}={} {}", a.debit, a.credit, a.amount))
        .collect();
    assert_eq!(found, ["4428.TI=4427 210.00"]);
    let entries = ledger.close_vat_with(&user(), false, true).unwrap();
    assert!(
        entries
            .iter()
            .any(|e| e.explanation.starts_with("Reglare TVA neexigibilă")
                && e.debit.as_str() == "4428.TI")
    );
    assert!(ledger.vat_adjustments().unwrap().is_empty());
}

#[test]
fn the_pro_rata_takes_from_the_purchases_of_type_p() {
    let mut ledger = signed_books();
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR", 0);
    let purchase = DocumentHeader {
        kind: "P".into(),
        ..header(Direction::In, "F1", supplier, "2026-01-10")
    };
    validated(&mut ledger, &purchase, &[line("10", "100", "628")]);
    let deducted = |ledger: &libreconta_core::ledger::Ledger| {
        let data = ledger.return_300("2026-01".parse().unwrap()).unwrap();
        let row = data.rows.iter().find(|r| r.row == "31").unwrap();
        row.vat.unwrap_or(0)
    };
    assert_eq!(deducted(&ledger), 210);
    let typed: Fields = [("pro_rata".to_owned(), "50".to_owned())].into();
    ledger
        .save_declaration_fields(&user(), "300", "2026-01", &typed)
        .unwrap();
    assert_eq!(deducted(&ledger), 105);
}

#[test]
fn the_payslips_of_all_with_an_address_go_into_one_archive() {
    let (mut ledger, payroll) = february_payroll(&popescu("5000"));
    ledger.validate_payroll(&user(), payroll).unwrap();
    assert!(ledger.payslip_mails(&user(), &company(), payroll).is_err());
    let (mut ledger, payroll) = february_payroll(&Employee {
        email: "ion@example.ro".into(),
        ..popescu("5000")
    });
    ledger.validate_payroll(&user(), payroll).unwrap();
    let archive = ledger.payslip_mails(&user(), &company(), payroll).unwrap();
    assert_eq!(archive.name, "fluturasi.zip");
    assert!(archive.content.starts_with(b"PK"));
}

#[test]
fn parental_days_have_their_declaration() {
    let (mut ledger, payroll) = february_payroll(&popescu("5000"));
    let employee = ledger.payroll_lines(payroll).unwrap()[0].employee;
    let leave = |kind| Leave {
        id: 0,
        employee,
        kind,
        from: day("2026-02-09"),
        to: day("2026-02-10"),
        note: String::new(),
    };
    let annual = ledger
        .save_leave(&user(), None, &leave(LeaveKind::Annual))
        .unwrap();
    assert!(
        ledger
            .parental_declaration(&company(), annual.id, day("2026-02-09"))
            .is_err()
    );
    ledger.delete_leave(&user(), annual.id).unwrap();
    let parental = ledger
        .save_leave(&user(), None, &leave(LeaveKind::Parental))
        .unwrap();
    let paper = ledger
        .parental_declaration(&company(), parental.id, day("2026-02-09"))
        .unwrap();
    assert!(paper.body.contains("POPESCU ION"), "{}", paper.body);
    assert!(paper.body.contains("celălalt părinte"), "{}", paper.body);
}

/// Art. 76 (2) k): the limit of the country in its own currency, whatever is paid.
#[test]
fn a_trip_abroad_can_be_paid_in_lei() {
    let (mut ledger, payroll) = february_payroll(&popescu("3000"));
    let employee = ledger.payroll_lines(payroll).unwrap()[0].employee;
    ledger
        .save_exchange_rate(&user(), "EUR", day("2026-07-03"), "4.9248".parse().unwrap())
        .unwrap();
    let trip = NewPerDiem {
        employee,
        country: "Germania".into(),
        currency: "RON".into(),
        departure: "2026-07-06T08:00".into(),
        arrival: "2026-07-11T08:00".into(),
        rate: None,
        granted: Some(lei("400")),
        account: None,
        paid_on: None,
        purpose: "Montaj".into(),
        destination: "Berlin".into(),
    };
    let (amounts, currency, _) = ledger.per_diem_amounts(&trip).unwrap();
    assert_eq!(currency, "RON");
    // Three salaries a month of 23 working days, for five days.
    assert_eq!(
        (amounts.total, amounts.exempt, amounts.taxable),
        (lei("2000"), lei("1956.45"), lei("43.55"))
    );
}

/// `Data` of the connection: what happened before it was sent from the portal.
#[test]
fn suspensions_before_the_date_of_the_connection_are_not_taken() {
    let (mut ledger, payroll) = february_payroll(&popescu("5000"));
    let employee = ledger.payroll_lines(payroll).unwrap()[0].employee;
    let leave = Leave {
        id: 0,
        employee,
        kind: LeaveKind::Unpaid,
        from: day("2026-06-01"),
        to: day("2026-06-05"),
        note: String::new(),
    };
    ledger.save_leave(&user(), None, &leave).unwrap();
    let mut take = |since| {
        ledger
            .take_reges_suspensions(&user(), day("2026-06-01"), since)
            .unwrap()
    };
    assert_eq!(take(Some(day("2026-07-01"))), 0);
    assert_eq!(take(None), 1);
}

/// The supplies of 390 are those of return 300; a difference is told.
#[test]
fn a_difference_between_390_and_300_is_told() {
    let mut ledger = signed_books();
    let month = "2026-01".parse().unwrap();
    assert!(ledger.declaration_390(month).unwrap().notices.is_empty());
    let typed: Fields = [("row:1".to_owned(), "1000;".to_owned())].into();
    ledger
        .save_declaration_fields(&user(), "300", "2026-01", &typed)
        .unwrap();
    let notices = ledger.declaration_390(month).unwrap().notices;
    assert_eq!(
        notices,
        ["Operațiunile L din 390 (0 lei) diferă de rândul 1 din decontul 300 (1000 lei)"]
    );
}
