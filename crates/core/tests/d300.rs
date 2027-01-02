//! Return 300: the rows of the period, typed changes, carried balances and the file.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, document, keep, march, rated, signed_books};
use common::lei;
use common::{day, header, payment, user, validated};
use libreconta_core::declaration::Fields;
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::ledger::{Ledger, Settings, VatMode};
use libreconta_core::period::Month;

fn month(text: &str) -> Month {
    text.parse().unwrap()
}

fn cell(ledger: &Ledger, period: &str, row: &str) -> (i64, i64) {
    let data = ledger.return_300(month(period)).unwrap();
    let row = data.rows.iter().find(|r| r.row == row).unwrap();
    (row.base.unwrap_or(0), row.vat.unwrap_or(0))
}

fn fields(pairs: &[(&str, &str)]) -> Fields {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// The value of an attribute of the file.
fn attribute<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let (_, after) = xml.split_once(&format!(" {name}=\""))?;
    after.split_once('"').map(|(value, _)| value)
}

#[test]
fn a_month_fills_the_rows_and_the_file() {
    let mut ledger = signed_books();
    march(&mut ledger);
    for (row, expected) in [
        ("1", (600, 0)),
        ("3", (150, 0)),
        ("3.1", (150, 0)),
        ("5", (500, 105)),
        ("5.1", (500, 105)),
        ("7", (100, 21)),
        ("7.1", (100, 21)),
        ("9", (4050, 851)),
        ("10", (200, 22)),
        ("12", (300, 63)),
        ("13", (800, 0)),
        ("14", (90, 0)),
        ("19", (6790, 1062)),
        ("20", (500, 105)),
        ("22", (100, 21)),
        ("24", (1200, 252)),
        ("25", (100, 11)),
        ("26", (300, 63)),
        ("29", (70, 0)),
        ("30", (2200, 452)),
        ("31", (0, 431)),
        ("33", (100, 9)),
        ("35", (0, 440)),
        ("36", (0, 0)),
        ("37", (0, 622)),
        ("44", (0, 622)),
    ] {
        assert_eq!(cell(&ledger, "2026-03", row), expected, "row {row}");
    }
    // `Rezultate contabile` come from the accounts of VAT, not from the rows.
    let data = ledger.return_300(month("2026-03")).unwrap();
    let books = data.books;
    assert_eq!(
        (books.collected, books.deductible),
        (lei("1061.50"), lei("461"))
    );
    assert_eq!(data.rows.len(), 55);
    assert_eq!(
        (data.rows[8].row, data.rows[8].account, data.rows[8].name),
        (
            "7",
            "4427",
            "Alte achiziții de bunuri și servicii cu taxare inversă, din care:"
        )
    );
    let file = ledger.return_300_xml(&company(), month("2026-03")).unwrap();
    keep("d300-march", &file);
    assert_eq!(file.name, "D300_98765438_2026-03.xml");
    for (name, value) in [
        ("luna", "3"),
        ("an", "2026"),
        ("cui", "98765438"),
        ("den", "EXEMPLU &amp; FIII SRL"),
        ("tip_decont", "L"),
        ("R5_1_1", "500"),
        ("R5_1_2", "105"),
        ("R17_2", "1062"),
        ("R27_2", "452"),
        ("R28_2", "431"),
        ("R34_2", "622"),
        ("R41_2", "622"),
        ("solicit_ramb", "N"),
    ] {
        assert_eq!(attribute(&file.xml, name), Some(value), "{name}");
    }
}

#[test]
fn the_saved_return_carries_its_balance_to_the_next_one() {
    let mut ledger = signed_books();
    let partners = march(&mut ledger);
    // March is payable; after the VAT closing it is saved.
    let start = ledger.current_month().unwrap();
    assert_eq!(start.to_string(), "2026-01");
    for period in ["2026-01", "2026-02", "2026-03"] {
        ledger.close_vat(&user(), false).unwrap();
        if period == "2026-03" {
            ledger.save_return_300(&user(), month(period)).unwrap();
        }
        ledger.close_result(&user()).unwrap();
        ledger.close_month(&user()).unwrap();
    }
    document(
        &mut ledger,
        Direction::In,
        "",
        "A1",
        partners.supplier,
        "2026-04-05",
        &[rated("1000", "371", "21")],
    );
    let data = ledger.return_300(month("2026-04")).unwrap();
    assert!(data.notices.iter().any(|n| n.contains("nu este închis")));
    assert_eq!(cell(&ledger, "2026-04", "38"), (0, 0));
    ledger.close_vat(&user(), false).unwrap();
    assert_eq!(cell(&ledger, "2026-04", "38"), (0, 622));
    assert_eq!(cell(&ledger, "2026-04", "40"), (0, 622));
    assert_eq!(cell(&ledger, "2026-04", "43"), (0, 210));
    assert_eq!(cell(&ledger, "2026-04", "44"), (0, 412));
    keep(
        "d300-carried",
        &ledger.return_300_xml(&company(), month("2026-04")).unwrap(),
    );
    // Not carrying, and typing a row by hand.
    let typed = fields(&[("carry", "0"), ("row:39", ";15"), ("row:16", "100;21")]);
    ledger
        .save_declaration_fields(&user(), "300", "2026-04", &typed)
        .unwrap();
    assert_eq!(cell(&ledger, "2026-04", "38"), (0, 0));
    assert_eq!(cell(&ledger, "2026-04", "19"), (100, 21));
    assert_eq!(cell(&ledger, "2026-04", "40"), (0, 15));
    assert_eq!(cell(&ledger, "2026-04", "45"), (0, 189 - 15));
    let manual = ledger.return_300(month("2026-04")).unwrap();
    assert!(manual.rows.iter().any(|r| r.row == "16" && r.manual));
    keep(
        "d300-manual",
        &ledger.return_300_xml(&company(), month("2026-04")).unwrap(),
    );
    ledger
        .save_declaration_fields(&user(), "300", "2026-04", &fields(&[("row:19", "1;1")]))
        .unwrap();
    assert!(ledger.return_300(month("2026-04")).is_err());
    ledger.delete_return_300(&user(), month("2026-03")).unwrap();
    assert!(ledger.delete_return_300(&user(), month("2026-03")).is_err());
}

#[test]
fn a_refund_needs_a_closed_month_and_five_thousand_lei() {
    let mut ledger = signed_books();
    let partners = march(&mut ledger);
    document(
        &mut ledger,
        Direction::In,
        "",
        "BIG",
        partners.supplier,
        "2026-01-05",
        &[rated("30000", "371", "21")],
    );
    let january = month("2026-01");
    ledger
        .save_declaration_fields(&user(), "300", "2026-01", &fields(&[("refund", "1")]))
        .unwrap();
    let error = ledger.return_300_xml(&company(), january).unwrap_err();
    assert!(error.to_string().contains("după închiderea TVA"), "{error}");
    ledger.close_vat(&user(), false).unwrap();
    let file = ledger.return_300_xml(&company(), january).unwrap();
    assert_eq!(attribute(&file.xml, "solicit_ramb"), Some("D"));
    keep("d300-refund", &file);
}

#[test]
fn a_quarter_and_cash_vat() {
    let mut ledger = signed_books();
    let settings = Settings {
        vat: VatMode::Quarterly,
        ..Settings::default()
    };
    ledger.save_settings(&user(), &settings).unwrap();
    let partners = march(&mut ledger);
    let cash = DocumentHeader {
        cash_vat: true,
        ..header(Direction::In, "CASH", partners.supplier, "2026-02-10")
    };
    let id = validated(&mut ledger, &cash, &[rated("100", "628", "21")]);
    ledger
        .pay(&user(), id, &payment("2026-03-01", "5121", "60.50"))
        .unwrap();
    assert!(ledger.return_300(month("2026-01")).is_err());
    assert_eq!(cell(&ledger, "2026-03", "24"), (1250, 263));
    let file = ledger.return_300_xml(&company(), month("2026-03")).unwrap();
    keep("d300-quarter", &file);
    assert_eq!(attribute(&file.xml, "tip_decont"), Some("T"));
    assert_eq!(attribute(&file.xml, "valoare_b"), Some("50"));
    assert_eq!(attribute(&file.xml, "tva_b"), Some("11"));
}

#[test]
fn what_the_header_lacks_is_listed() {
    let ledger = common::books();
    let mut lacking = company();
    lacking.caen.clear();
    lacking.iban_1.clear();
    let message = ledger
        .return_300_xml(&lacking, month("2026-03"))
        .unwrap_err()
        .to_string();
    for part in ["declarantului", "CAEN", "contul"] {
        assert!(message.contains(part), "{message}");
    }
}

#[test]
fn a_paid_balance_is_not_carried_as_unpaid() {
    let mut ledger = signed_books();
    let partners = march(&mut ledger);
    for period in ["2026-01", "2026-02", "2026-03"] {
        ledger.close_vat(&user(), false).unwrap();
        if period == "2026-03" {
            ledger.save_return_300(&user(), month(period)).unwrap();
        }
        ledger.close_result(&user()).unwrap();
        ledger.close_month(&user()).unwrap();
    }
    common::post(&mut ledger, "2026-04-25", "OP", "4423", "5121", "622");
    document(
        &mut ledger,
        Direction::In,
        "",
        "A1",
        partners.supplier,
        "2026-04-05",
        &[rated("1000", "371", "21")],
    );
    ledger.close_vat(&user(), false).unwrap();
    assert_eq!(cell(&ledger, "2026-04", "38"), (0, 0));
    assert_eq!(cell(&ledger, "2026-04", "44"), (0, 0));
    assert_eq!(cell(&ledger, "2026-04", "45"), (0, 210));
    let notices = ledger.return_300(month("2026-04")).unwrap().notices;
    assert!(
        notices.iter().any(|n| n.contains("Rândul 38")),
        "{notices:?}"
    );
}

/// Invoices of an earlier period, recorded now, are regularisations: rows 16 and 33 at
/// home (instructions of OPANAF 174/2026), rows 6 and 8 for intra-community acquisitions
/// and rows 2 and 4 for supplies. With cash VAT the tax is due when the money moves, so
/// the date of the invoice does not make it late.
#[test]
fn late_invoices_go_to_the_regularisation_rows() {
    let mut ledger = signed_books();
    let p = march(&mut ledger);
    let late = |direction, kind: &str, number: &str, partner, lines: &[NewLine]| {
        let mut head = header(direction, number, partner, "2026-04-10");
        head.kind = kind.into();
        head.document_date = Some(day("2026-03-20"));
        (head, lines.to_vec())
    };
    let cash = DocumentHeader {
        cash_vat: true,
        document_date: Some(day("2026-03-20")),
        ..header(Direction::In, "LC1", p.supplier, "2026-04-10")
    };
    let cash = validated(&mut ledger, &cash, &[rated("100", "628", "21")]);
    ledger
        .pay(&user(), cash, &payment("2026-04-11", "5121", "121"))
        .unwrap();
    for (head, lines) in [
        late(
            Direction::In,
            "T",
            "L1",
            p.german_supplier,
            &[rated("400", "371", "21")],
        ),
        late(
            Direction::In,
            "T",
            "L2",
            p.german_supplier,
            &[rated("50", "628", "21")],
        ),
        late(
            Direction::In,
            "T",
            "L3",
            p.supplier,
            &[rated("300", "371", "21")],
        ),
        late(
            Direction::Out,
            "",
            "7",
            p.french_customer,
            &[rated("200", "707", "0")],
        ),
        late(
            Direction::Out,
            "",
            "8",
            p.french_customer,
            &[rated("70", "704", "0")],
        ),
    ] {
        validated(&mut ledger, &head, &lines);
    }
    for (row, expected) in [
        ("2", (200, 0)),
        ("4", (70, 0)),
        ("6", (400, 84)),
        ("8", (50, 11)),
        ("16", (300, 63)),
        ("21", (400, 84)),
        ("23", (50, 11)),
        ("24", (100, 21)),
        ("33", (300, 63)),
    ] {
        assert_eq!(cell(&ledger, "2026-04", row), expected, "row {row}");
    }
    let file = ledger.return_300_xml(&company(), month("2026-04")).unwrap();
    keep("d300-late", &file);
}

/// The form takes a return that still has gaps, because they can be filled in there.
#[test]
fn the_form_opens_with_gaps_but_not_without_a_declarant() {
    let mut lacking = company();
    lacking.caen.clear();
    lacking.iban_1.clear();
    let without = common::books();
    let error = without.form_300(&lacking, month("2026-03")).unwrap_err();
    assert!(error.to_string().contains("declarantului"), "{error}");

    let mut ledger = signed_books();
    march(&mut ledger);
    assert!(ledger.return_300_xml(&lacking, month("2026-03")).is_err());
    let filled = ledger.form_300(&lacking, month("2026-03")).unwrap();
    assert!(filled.packet.contains("<iban>Fara cont</iban>"));
    assert!(filled.packet.contains("<r9><c2>4050</c2><c3>851</c3></r9>"));
    assert!(filled.packet.contains(&filled.form_name));
    assert!(filled.form.url.ends_with("D300_v12.0.2_12022026.pdf"));
    // What the official XML is refused for is said before the form opens.
    let open = filled.open.join("\n");
    assert!(
        open.contains("banca și contul") && open.contains("CAEN"),
        "{open}"
    );
    let whole = ledger.form_300(&company(), month("2026-03")).unwrap();
    assert_eq!(whole.open, Vec::<String>::new());
}

#[test]
fn the_form_has_the_mail_and_the_old_class_in_their_own_fields() {
    let mut ledger = signed_books();
    march(&mut ledger);
    let mut declarant = ledger.declarant().unwrap();
    declarant.email = "ana@exemplu.ro".into();
    ledger.save_declarant(&user(), &declarant).unwrap();
    let form = |ledger: &Ledger| {
        ledger
            .form_300(&company(), month("2026-03"))
            .unwrap()
            .packet
    };
    let new = form(&ledger);
    assert!(new.contains("<email>ana@exemplu.ro</email>"));
    assert!(new.contains("<caen1>") && !new.contains("<caen>"));
    ledger
        .save_declaration_fields(
            &user(),
            "300",
            "2026-03",
            &fields(&[("caen_old", "1"), ("caen_rev2", "4791")]),
        )
        .unwrap();
    let old = form(&ledger);
    assert!(old.contains("<caen>4791</caen>") && !old.contains("<caen1>"));
}
