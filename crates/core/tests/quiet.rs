//! Declarations of quiet periods: a company with nothing booked in the month, without stock
//! and without assets. The files must hold for the schemas and the validators of ANAF. For
//! SAF-T that means no list with totals and no records.
#![allow(clippy::unwrap_used)]

mod common;

use common::{books, dump, fiscal, post, user};
use libreconta_core::ledger::Ledger;
use libreconta_core::saft::{Declaration, SaftCompany, SaftRequest};
use libreconta_core::statements::GeneralData;

fn company() -> SaftCompany {
    SaftCompany {
        name: "FIRMA LINISTITA SRL".into(),
        tax_code: "1235".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. Memorandumului 1".into(),
        iban: "RO49AAAA1B31007593840000".into(),
    }
}

fn contact(ledger: &mut Ledger) {
    let data = GeneralData {
        contact_first_name: "Ion".into(),
        contact_last_name: "Popescu".into(),
        phone: "0264000000".into(),
        ..GeneralData::default()
    };
    ledger.save_general_data(&user(), &data).unwrap();
}

fn request(declaration: Declaration) -> SaftRequest {
    SaftRequest {
        declaration,
        month: "2026-02".parse().unwrap(),
        test: true,
        vat_status: String::new(),
    }
}

fn written(ledger: &Ledger, declaration: Declaration, name: &str) -> String {
    let mut bytes = Vec::new();
    ledger
        .saft_file(&company(), &request(declaration))
        .unwrap()
        .write(&mut bytes)
        .unwrap();
    dump(&format!("d406-empty-{name}.xml"), &bytes);
    String::from_utf8(bytes).unwrap()
}

#[test]
fn a_quiet_month_has_no_list_with_only_totals() {
    let mut ledger = books();
    contact(&mut ledger);
    post(&mut ledger, "2026-01-05", "1", "456", "1012", "200");
    for (declaration, name) in [
        (Declaration::Monthly, "month"),
        (Declaration::Assets, "assets"),
    ] {
        let xml = written(&ledger, declaration, name);
        for list in [
            "GeneralLedgerEntries",
            "SalesInvoices",
            "PurchaseInvoices",
            "Payments",
            "MovementOfGoods",
        ] {
            assert!(xml.contains(&format!("<{list}/>")), "{name} {list}: {xml}");
        }
    }
}

#[test]
fn a_company_without_anything_has_nothing_to_declare() {
    let mut ledger = books();
    contact(&mut ledger);
    let error = ledger
        .saft_file(&company(), &request(Declaration::Monthly))
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("de declarat"), "{error}");

    post(&mut ledger, "2026-01-05", "1", "456", "1012", "200");
    let error = ledger
        .saft_file(&company(), &request(Declaration::Stock))
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("Nu există stocuri"), "{error}");
}

/// One entry without a partner, a purchase or a payment of an invoice.
#[test]
fn a_month_with_one_entry_has_only_the_journal() {
    let mut ledger = books();
    contact(&mut ledger);
    post(&mut ledger, "2026-02-28", "1", "627", "5121", "10");
    let xml = written(&ledger, Declaration::Monthly, "one-entry");
    assert!(xml.contains("<Payments/>"), "{xml}");
}

/// A VAT payer files both returns also for a month without documents.
#[test]
fn the_vat_returns_of_a_quiet_month_are_written() {
    let ledger = fiscal::signed_books();
    let month = "2026-02".parse().unwrap();
    let file = ledger.return_300_xml(&fiscal::company(), month).unwrap();
    fiscal::keep("d300-quiet", &file);
    let file = ledger
        .declaration_394_xml(&fiscal::company(), month)
        .unwrap();
    fiscal::keep("d394-quiet", &file);
}
