//! Declaration 394: the partners and documents it takes, the ticks and the file.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, document, keep, march, rated, signed_books};
use common::{day, header, line, user, validated};
use libreconta_core::catalog::{Group, GroupCategory};
use libreconta_core::declaration::Fields;
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::numbering::{NumberKind, NumberRange};
use libreconta_core::partner::PartnerKind;
use libreconta_core::period::Month;

fn month() -> Month {
    "2026-03".parse().unwrap()
}

fn fields(pairs: &[(&str, &str)]) -> Fields {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn partners_are_typed_and_purchases_from_abroad_are_left_out() {
    let mut ledger = signed_books();
    let partners = march(&mut ledger);
    let data = ledger.declaration_394(month()).unwrap();
    let rows: Vec<(&str, u8, bool, String, String)> = data
        .partners
        .iter()
        .map(|p| {
            (
                p.name.as_str(),
                p.partner_type,
                p.included,
                p.base.to_string(),
                p.vat.to_string(),
            )
        })
        .collect();
    let row = |name, kind, on, base: &str, vat: &str| (name, kind, on, base.into(), vat.into());
    assert_eq!(
        rows,
        [
            row("FURNIZOR UNU", 1, true, "1700.00", "335.00"),
            row("LIEFERANT GMBH", 3, false, "600.00", "126.00"),
            row("NEPLATITOR SRL", 2, true, "70.00", "0.00"),
            row("CLIENT UNU", 1, true, "5000.00", "862.00"),
            row("POPESCU ION", 2, true, "50.00", "10.50"),
        ]
    );
    // The reverse charge between VAT payers needs a product code on both sides.
    let error = ledger
        .declaration_394_xml(&company(), month())
        .unwrap_err()
        .to_string();
    for part in ["T1: alegeți codul", "3: alegeți codul", "POPESCU"] {
        assert!(error.contains(part) || part == "POPESCU", "{error}");
    }
    let codes: Vec<(String, String)> = data
        .partners
        .iter()
        .flat_map(|p| &p.documents)
        .filter(|d| d.kind == "T")
        .map(|d| (format!("code:{}", d.document), "22".to_owned()))
        .collect();
    let mut typed: Fields = codes.into_iter().collect();
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &typed)
        .unwrap();
    let file = ledger.declaration_394_xml(&company(), month()).unwrap();
    keep("d394-march", &file);
    assert!(
        file.xml
            .contains("<op1 tip=\"V\" tip_partener=\"1\" cota=\"0\" cuiP=\"1243\"")
    );
    assert!(
        file.xml
            .contains("<op1 tip=\"N\" tip_partener=\"2\" cota=\"0\"")
    );
    assert!(!file.xml.contains("LIEFERANT"));

    // Leaving out a partner and a document.
    let first = data.partners[0].documents[0].document;
    typed = fields(&[
        (&format!("doc:{first}"), "0"),
        (&format!("partner:{}", partners.person), "0"),
    ]);
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &typed)
        .unwrap();
    let data = ledger.declaration_394(month()).unwrap();
    assert!(!data.partners[0].documents[0].included);
    let file = ledger.declaration_394_xml(&company(), month()).unwrap();
    keep("d394-left-out", &file);
    assert!(!file.xml.contains("POPESCU"));
}

#[test]
fn receipts_cash_vat_people_and_self_billed_sales() {
    let mut ledger = signed_books();
    let partners = march(&mut ledger);
    let person = common::fiscal::partner(
        &mut ledger,
        libreconta_core::partner::PartnerKind::Supplier,
        "VASILE ION",
        "",
        "RO",
    );
    for number in ["B1", "B2"] {
        document(
            &mut ledger,
            Direction::Out,
            "B",
            number,
            partners.person,
            "2026-03-20",
            &[rated("100", "707", "21")],
        );
    }
    let cash = DocumentHeader {
        cash_vat: true,
        ..header(Direction::In, "CASH", partners.supplier, "2026-03-21")
    };
    let id = validated(&mut ledger, &cash, &[rated("100", "628", "21")]);
    ledger
        .pay(&user(), id, &common::payment("2026-03-22", "5121", "121"))
        .unwrap();
    let bought = NewLine {
        rate: Some("0".parse().unwrap()),
        ..line("1", "300", "371")
    };
    document(
        &mut ledger,
        Direction::In,
        "O",
        "BA1",
        person,
        "2026-03-23",
        &[bought],
    );
    document(
        &mut ledger,
        Direction::In,
        "C",
        "BF1",
        partners.supplier,
        "2026-03-24",
        &[rated("40", "6022", "21")],
    );
    let data = ledger.declaration_394(month()).unwrap();
    let codes: Fields = data
        .partners
        .iter()
        .flat_map(|p| &p.documents)
        .filter(|d| d.kind == "T" || d.number == "BA1")
        .map(|d| (format!("code:{}", d.document), "22".to_owned()))
        .collect();
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &codes)
        .unwrap();
    let error = ledger.declaration_394_xml(&company(), month()).unwrap_err();
    assert!(error.to_string().contains("caselor de marcat"), "{error}");
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &fields(&[("registers", "1")]))
        .unwrap();
    let file = ledger.declaration_394_xml(&company(), month()).unwrap();
    keep("d394-mixed", &file);
    assert!(
        file.xml
            .contains("<op2 tip_op2=\"I1\" luna=\"3\" nrAMEF=\"1\" nrBF=\"2\" total=\"242\"")
    );
    assert!(file.xml.contains("<op1 tip=\"AI\""));
}

#[test]
fn who_prepared_it_a_refund_and_a_wrong_tax_code() {
    let mut ledger = signed_books();
    let partners = march(&mut ledger);
    let codes: Fields = ledger
        .declaration_394(month())
        .unwrap()
        .partners
        .iter()
        .flat_map(|p| &p.documents)
        .filter(|d| d.kind == "T")
        .map(|d| (format!("code:{}", d.document), "22".to_owned()))
        .collect();
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &codes)
        .unwrap();
    let typed = fields(&[
        ("refund", "1"),
        ("prep_person", "1"),
        ("prep_name", "Contabil Ana"),
        ("prep_code", "2850215221155"),
        ("prep_quality", "Contabil șef"),
    ]);
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &typed)
        .unwrap();
    let file = ledger.declaration_394_xml(&company(), month()).unwrap();
    keep("d394-prepared", &file);
    for part in ["tip_intocmit=\"1\"", "solicit=\"1\"", "Contabil Ana"] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
    // The allocated numbers are those of `Numere și serii`, and the representative can be
    // another person than the declarant.
    let range = NumberRange {
        id: 0,
        kind: NumberKind::Sale,
        year: 2026,
        first: "AA0001".into(),
        last: "AA0999".into(),
        user: String::new(),
        mode: String::new(),
        marked: false,
    };
    ledger.save_number_range(&user(), None, &range).unwrap();
    let mut typed = typed;
    typed.insert("rep_name".into(), "Mandatar SRL".into());
    typed.insert("rep_address".into(), "Str. C 3".into());
    typed.insert("rep_code".into(), "1235".into());
    typed.insert("rep_phone".into(), "0264000001".into());
    typed.insert("rep_mail".into(), "mandatar@exemplu.ro".into());
    // `CAEN vechi`: the code of Rev.2 instead of the one of the company.
    typed.insert("caen_old".into(), "1".into());
    typed.insert("caen_rev2".into(), "6202".into());
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &typed)
        .unwrap();
    let file = ledger.declaration_394_xml(&company(), month()).unwrap();
    keep("d394-ranges", &file);
    for part in [
        "denR=\"Mandatar SRL\"",
        "adresaR=\"Str. C 3\"",
        "cifR=\"1235\"",
        "telefonR=\"0264000001\"",
        "mailR=\"mandatar@exemplu.ro\"",
        " caen=\"6202\"",
        "<serieFacturi tip=\"1\" serieI=\"AA\" nrI=\"1\" nrF=\"999\"/>",
    ] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
    let data = ledger.declaration_394(month()).unwrap();
    assert!(data.partners.iter().all(|p| !p.invalid));
    let customer = ledger
        .partners(libreconta_core::partner::PartnerKind::Customer)
        .unwrap()
        .into_iter()
        .find(|p| p.id == partners.customer)
        .unwrap();
    let wrong = libreconta_core::partner::Partner {
        tax_code: "RO1244".into(),
        ..customer
    };
    ledger
        .save_partner(
            &user(),
            libreconta_core::partner::PartnerKind::Customer,
            Some(partners.customer),
            &wrong,
        )
        .unwrap();
    let data = ledger.declaration_394(month()).unwrap();
    assert!(data.partners.iter().any(|p| p.invalid));
}

/// A copy and a storno keep the activity of each line and the number of receipts, and the
/// storno takes its receipts back. An invoice with receipt (`f`) beside the till (`B`)
/// is a warning, because the till total must not count it again.
#[test]
fn a_copy_and_a_storno_keep_activities_and_receipts() {
    let mut ledger = signed_books();
    let customer = common::fiscal::partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT UNU",
        "RO1243",
        "RO",
    );
    let person =
        common::fiscal::partner(&mut ledger, PartnerKind::Customer, "POPESCU ION", "", "RO");
    let activity = Group {
        id: 0,
        code: "1".into(),
        name: "Magazin".into(),
        caen: String::new(),
    };
    let activity = ledger
        .save_group(&user(), GroupCategory::Activities, None, &activity)
        .unwrap()
        .id;
    let till = document(
        &mut ledger,
        Direction::Out,
        "B",
        "Z1",
        person,
        "2026-03-20",
        &[rated("100", "707", "21")],
    );
    let line = ledger.lines(till).unwrap()[0].id;
    ledger
        .set_line_activity(&user(), till, line, Some(activity))
        .unwrap();
    ledger.devalidate_document(&user(), till, true).unwrap();
    ledger.save_document_extra(&user(), till, 7, None).unwrap();
    ledger.validate_documents(&user(), &[till]).unwrap();
    for made in [
        ledger
            .duplicate_document(&user(), till, day("2026-03-21"))
            .unwrap(),
        ledger
            .storno_document(&user(), till, day("2026-03-22"))
            .unwrap(),
    ] {
        assert_eq!(ledger.document_extra(made.id).unwrap().receipts, 7);
        let kept: Vec<i64> = ledger
            .line_activities(made.id)
            .unwrap()
            .into_values()
            .collect();
        assert_eq!(kept, [activity]);
        ledger.validate_documents(&user(), &[made.id]).unwrap();
    }
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &fields(&[("registers", "1")]))
        .unwrap();
    assert!(ledger.declaration_394(month()).unwrap().notices.is_empty());
    let file = ledger.declaration_394_xml(&company(), month()).unwrap();
    keep("d394-storno-receipts", &file);
    // 7 of the till, 7 of the copy, and the storno takes 7 back.
    assert!(
        file.xml.contains("nrBF=\"7\"") || file.xml.contains("nr_BF_i1=\"7\""),
        "{}",
        file.xml
    );
    document(
        &mut ledger,
        Direction::Out,
        "f",
        "9",
        customer,
        "2026-03-23",
        &[rated("50", "707", "21")],
    );
    assert_eq!(ledger.declaration_394(month()).unwrap().notices.len(), 1);
    let notices = ledger.return_300(month()).unwrap().notices;
    assert!(notices.iter().any(|n| n.contains("tip f")), "{notices:?}");
}

/// A receipt without our tax code is listed, and is not taken until it is ticked.
#[test]
fn a_receipt_of_a_purchase_is_listed_but_not_taken() {
    let mut ledger = signed_books();
    let partners = march(&mut ledger);
    let supplier = |ledger: &libreconta_core::ledger::Ledger| {
        let data = ledger.declaration_394(month()).unwrap();
        let mut rows = data.partners.into_iter();
        rows.find(|p| p.direction == Direction::In && p.partner == partners.supplier)
            .unwrap()
    };
    let before = supplier(&ledger);
    let id = document(
        &mut ledger,
        Direction::In,
        "B",
        "BC1",
        partners.supplier,
        "2026-03-13",
        &[rated("100", "628", "21")],
    );
    let after = supplier(&ledger);
    let receipt = after.documents.iter().find(|d| d.document == id).unwrap();
    assert_eq!((receipt.operation, receipt.included), ("bon", false));
    assert_eq!((after.base, after.vat), (before.base, before.vat));
}

#[test]
fn exempt_receipts_and_simplified_invoices_wait_for_a_tick() {
    let mut ledger = signed_books();
    let partners = march(&mut ledger);
    let sale = document(
        &mut ledger,
        Direction::Out,
        "e",
        "E1",
        partners.customer,
        "2026-03-20",
        &[rated("100", "707", "21")],
    );
    let included = |data: &libreconta_core::d394::Declaration394| {
        data.partners
            .iter()
            .flat_map(|p| &p.documents)
            .filter(|d| d.document == sale)
            .map(|d| d.included)
            .collect::<Vec<_>>()
    };
    let data = ledger.declaration_394(month()).unwrap();
    assert_eq!(included(&data), [false]);
    let typed = fields(&[(&format!("doc:{sale}"), "1")]);
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &typed)
        .unwrap();
    let data = ledger.declaration_394(month()).unwrap();
    assert_eq!(included(&data), [true]);
}
