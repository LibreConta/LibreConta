//! Vehicle alarms, overdue working days, travel order amounts, unlinking a payment and the
//! jump from a journal entry.
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{hire, popescu};
use common::{day, lei, post, sym, user};
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::options::CompanyOptions;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::per_diem::NewPerDiem;
use libreconta_core::treasury::NewPayment;
use libreconta_core::vehicle::{Paper, PaperKind, Vehicle};

fn books() -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
    ledger
}

#[test]
fn a_vehicle_paper_raises_its_alarm_ten_days_before() {
    let mut ledger = books();
    let car = Vehicle {
        registration: "CJ01ABC".into(),
        ..Vehicle::default()
    };
    let car = ledger.save_vehicle(&user(), None, &car).unwrap();
    let paper = Paper {
        vehicle: car,
        kind: PaperKind::Insurance,
        valid_from: Some(day("2025-03-10")),
        valid_until: Some(day("2026-03-10")),
        ..Paper::default()
    };
    ledger.save_vehicle_paper(&user(), &paper).unwrap();
    let alarms = |on: &str| {
        ledger
            .alerts(day(on))
            .unwrap()
            .into_iter()
            .filter(|a| a.kind == "vehicle")
            .map(|a| a.text)
            .collect::<Vec<_>>()
    };
    assert!(alarms("2026-02-27").is_empty());
    let shown = alarms("2026-02-28");
    assert_eq!(shown.len(), 1);
    assert!(shown[0].starts_with("CJ01ABC:"), "{shown:?}");
}

#[test]
fn a_payment_can_be_unlinked_and_an_entry_leads_to_its_screen() {
    let mut ledger = books();
    let customer = Partner {
        name: "Client".into(),
        ..Partner::default()
    };
    let customer = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &customer)
        .unwrap();
    let header = DocumentHeader {
        direction: Direction::Out,
        kind: String::new(),
        number: "V1".into(),
        partner: customer.id,
        cash_vat: false,
        date: day("2026-02-02"),
        // A Friday.
        due: Some(day("2026-02-06")),
        spv_id: String::new(),
        document_date: None,
        notes: String::new(),
        agent: None,
    };
    let made = ledger.save_document(&user(), None, &header).unwrap();
    let line = NewLine {
        name: "Serviciu".into(),
        account: Some(sym("704")),
        quantity: "1".parse().unwrap(),
        price: "100".parse().unwrap(),
        ..NewLine::default()
    };
    ledger.save_line(&user(), made.id, None, &line).unwrap();
    ledger.validate_documents(&user(), &[made.id]).unwrap();

    // Overdue days in calendar days, then in working days: Friday to Tuesday.
    let late = |ledger: &Ledger| {
        ledger
            .overdue(Direction::Out, day("2026-02-10"), 0, None, None, None)
            .unwrap()[0]
            .days
    };
    assert_eq!(late(&ledger), 4);
    let working = CompanyOptions {
        due_working_days: true,
        ..CompanyOptions::default()
    };
    ledger.save_options(&user(), &working).unwrap();
    assert_eq!(late(&ledger), 2);

    let payment = NewPayment {
        date: day("2026-02-09"),
        account: sym("5121"),
        amount: lei("50"),
        number: "OP1".into(),
    };
    ledger.pay(&user(), made.id, &payment).unwrap();
    let entries = ledger
        .entries(day("2026-02-01"), day("2026-02-28"))
        .unwrap();
    for entry in &entries {
        let source = ledger.entry_source(entry.id).unwrap();
        assert_eq!((source.screen, source.id), ("sales", made.id));
    }
    let money = entries.iter().find(|e| e.debit == sym("5121")).unwrap();
    assert_eq!(ledger.unlink_entry(&user(), money.id).unwrap(), 1);
    assert_eq!(ledger.document(made.id).unwrap().unpaid, lei("121.00"));
    // The entry stays, and now belongs to the bank journal.
    assert_eq!(ledger.entry_source(money.id).unwrap().screen, "bank");
}

#[test]
fn a_travel_order_shows_the_advance_and_the_expenses_of_its_days() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &popescu("5000"));
    let trip = NewPerDiem {
        employee,
        country: "România".into(),
        currency: String::new(),
        departure: "2026-03-02T08:00".into(),
        arrival: "2026-03-04T18:00".into(),
        rate: None,
        granted: None,
        account: Some(sym("542")),
        paid_on: None,
        purpose: "Delegație".into(),
        destination: "Cluj".into(),
    };
    let id = ledger.save_per_diem(&user(), None, &trip).unwrap();
    post(&mut ledger, "2026-03-02", "1", "542", "5311", "300");
    post(&mut ledger, "2026-03-04", "2", "625", "542", "120");
    // Outside the days of the trip.
    post(&mut ledger, "2026-03-09", "3", "542", "5311", "999");
    let amounts = ledger.travel_amounts(id).unwrap();
    assert_eq!(amounts.advance, lei("300"));
    assert_eq!(amounts.spent, lei("120"));
}
