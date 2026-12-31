//! "Verificare date": sound books pass, broken ones are named and identifiers repaired.
#![allow(clippy::unwrap_used)]

mod common;

use common::{february::february, january, user};
use libreconta_core::ledger::Ledger;

#[test]
fn the_recorded_sessions_pass_the_checks() {
    assert_eq!(january().verify().unwrap(), Vec::<String>::new());
    assert_eq!(february().verify().unwrap(), Vec::<String>::new());
    let mut books = common::fiscal::signed_books();
    common::fiscal::march(&mut books);
    assert_eq!(books.verify().unwrap(), Vec::<String>::new());
}

#[test]
fn repair_leaves_sound_books_alone() {
    let mut ledger = Ledger::in_memory().unwrap();
    assert_eq!(ledger.repair_identifiers(&user()).unwrap(), 0);
}

#[test]
fn the_history_names_who_changed_each_line() {
    use common::{day, sym};
    use libreconta_core::document::{Direction, DocumentHeader, NewLine};
    use libreconta_core::ledger::Actor;
    use libreconta_core::partner::{Partner, PartnerKind};

    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
    let other = Actor {
        name: "OPERATOR".into(),
        ..user()
    };
    let partner = Partner {
        name: "Client".into(),
        ..Partner::default()
    };
    let client = ledger
        .save_partner(&other, PartnerKind::Customer, None, &partner)
        .unwrap();
    let header = DocumentHeader {
        direction: Direction::Out,
        kind: String::new(),
        number: "H1".into(),
        partner: client.id,
        cash_vat: false,
        date: day("2026-02-01"),
        due: None,
        spv_id: String::new(),
        document_date: None,
        notes: String::new(),
        agent: None,
    };
    let made = ledger.save_document(&other, None, &header).unwrap();
    let line = NewLine {
        name: "Serviciu".into(),
        account: Some(sym("704")),
        quantity: "1".parse().unwrap(),
        price: "10".parse().unwrap(),
        ..NewLine::default()
    };
    ledger.save_line(&other, made.id, None, &line).unwrap();
    // The copy writes its lines after the header is logged.
    let copy = ledger
        .duplicate_document(&user(), made.id, day("2026-02-02"))
        .unwrap();
    ledger
        .save_partner(&other, PartnerKind::Customer, Some(client.id), &partner)
        .unwrap();
    let history = ledger.record_history("document", copy.id).unwrap();
    assert_eq!(history.len(), 2);
    assert!(history.iter().all(|c| c.user == "ADMIN"), "{history:?}");
    assert!(ledger.added_by("partner", client.id, "OPERATOR").unwrap());
    assert!(!ledger.added_by("document", copy.id, "OPERATOR").unwrap());
}
