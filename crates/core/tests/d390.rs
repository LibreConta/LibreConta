//! Declaration 390 for the trade with other member states, and 301 for a company outside
//! VAT.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, document, keep, march, partner, rated, signed_books};
use common::user;
use libreconta_core::declaration::Fields;
use libreconta_core::document::Direction;
use libreconta_core::ledger::{Ledger, Settings, VatMode};
use libreconta_core::partner::PartnerKind;
use libreconta_core::payment_order::OrderSource;
use libreconta_core::period::Month;

fn month() -> Month {
    "2026-03".parse().unwrap()
}

fn operators(ledger: &Ledger) -> Vec<(String, String, &'static str, i64)> {
    ledger
        .declaration_390(month())
        .unwrap()
        .operators
        .into_iter()
        .map(|o| (o.country, o.code, o.operation, o.amount))
        .collect()
}

#[test]
fn goods_and_services_of_other_member_states() {
    let mut ledger = signed_books();
    march(&mut ledger);
    let row = |country: &str, code: &str, op, amount| (country.into(), code.into(), op, amount);
    assert_eq!(
        operators(&ledger),
        [
            row("DE", "136695976", "A", 500),
            row("DE", "136695976", "S", 100),
            row("FR", "40303265045", "L", 600),
            row("FR", "40303265045", "P", 150),
        ]
    );
    let file = ledger.declaration_390_xml(&company(), month()).unwrap();
    keep("d390-march", &file);
    assert!(file.xml.contains(
        "<rezumat nr_pag=\"1\" nrOPI=\"4\" bazaA=\"500\" bazaL=\"600\" bazaT=\"0\" \
         bazaP=\"150\" bazaS=\"100\" bazaR=\"0\" total_baza=\"1350\"/>"
    ));
    assert!(file.xml.contains("totalPlata_A=\"1354\""));
    // The same amounts are in rows 5.1, 7.1, 1 and 3.1 of return 300.
    let rows = ledger.return_300(month()).unwrap().rows;
    let base = |wanted: &str| rows.iter().find(|r| r.row == wanted).unwrap().base.unwrap();
    assert_eq!(
        [base("5.1"), base("7.1"), base("1"), base("3.1")],
        [500, 100, 600, 150]
    );
    let skip = ledger.declaration_390(month()).unwrap().operators[0]
        .key
        .clone();
    let typed: Fields = [(skip, "1".to_owned()), ("rectifying".into(), "1".into())]
        .into_iter()
        .collect();
    ledger
        .save_declaration_fields(&user(), "390", "2026-03", &typed)
        .unwrap();
    let file = ledger.declaration_390_xml(&company(), month()).unwrap();
    keep("d390-rectifying", &file);
    assert!(file.xml.contains("d_rec=\"1\"") && file.xml.contains("nrOPI=\"3\""));
}

#[test]
fn a_company_outside_vat_declares_its_acquisitions_in_301() {
    let mut ledger = signed_books();
    assert!(ledger.declaration_301(month()).is_err());
    let settings = Settings {
        vat: VatMode::None,
        ..Settings::default()
    };
    ledger.save_settings(&user(), &settings).unwrap();
    let german = partner(
        &mut ledger,
        PartnerKind::Supplier,
        "LIEFERANT GMBH",
        "DE136695976",
        "DE",
    );
    let american = partner(&mut ledger, PartnerKind::Supplier, "CLOUD INC", "", "US");
    document(
        &mut ledger,
        Direction::In,
        "T",
        "EU1",
        german,
        "2026-03-12",
        &[rated("500.40", "371", "21"), rated("100", "628", "21")],
    );
    document(
        &mut ledger,
        Direction::In,
        "T",
        "US1",
        american,
        "2026-03-13",
        &[rated("200", "628", "21")],
    );
    let data = ledger.declaration_301(month()).unwrap();
    let rows: Vec<(u8, i64, i64)> = data
        .acquisitions
        .iter()
        .map(|a| (a.section, a.base, a.vat))
        .collect();
    assert_eq!(rows, [(1, 500, 105), (4, 200, 42), (5, 100, 21)]);
    let file = ledger.declaration_301_xml(&company(), month()).unwrap();
    keep("d301-march", &file);
    assert!(file.xml.contains("data_doc=\"12.03.2026\""));

    // The two kinds of entity that file 301: registered for these acquisitions, or not.
    assert!(file.xml.contains("pers_inreg=\"2\""));
    let typed: Fields = [("registered".to_owned(), "0".to_owned())]
        .into_iter()
        .collect();
    ledger
        .save_declaration_fields(&user(), "301", "2026-03", &typed)
        .unwrap();
    let file = ledger.declaration_301_xml(&company(), month()).unwrap();
    assert!(file.xml.contains("pers_inreg=\"1\""));

    // Payment orders only for a month with an acquisition.
    let orders = |of: &str| {
        let month = of.parse().unwrap();
        let day = "2026-04-20".parse().unwrap();
        ledger.payment_orders(&company(), OrderSource::Return301, month, day)
    };
    assert_eq!(orders("2026-03").unwrap()[0].amount.to_string(), "168.00");
    assert!(orders("2026-02").is_err());
}

/// The accounts of a real reference program session, one line each: what its declaration 390 made of them.
const REFERENCE: &str = include_str!("data/reference-goods-services.tsv");

/// The tables of accounts of D390, of 1 leu for each account.
#[test]
fn accounts_are_goods_or_services_as_in_the_reference() {
    let mut ledger = signed_books();
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "A", "DE136695976", "DE");
    let customer = partner(&mut ledger, PartnerKind::Customer, "B", "DE136695976", "DE");
    let mut expected: std::collections::BTreeMap<&str, i64> = std::collections::BTreeMap::new();
    for (at, row) in REFERENCE
        .lines()
        .filter(|l| !l.starts_with('#'))
        .enumerate()
    {
        let cells: Vec<&str> = row.split('\t').collect();
        let (reference, ours, accounts) = (cells[0], cells[1], cells[2]);
        let buying = matches!(reference, "A" | "S");
        let (direction, kind, who, rate) = if buying {
            (Direction::In, "T", supplier, "21")
        } else {
            (Direction::Out, "", customer, "0")
        };
        let lines: Vec<_> = accounts
            .split(' ')
            .map(|account| rated("1", account, rate))
            .collect();
        *expected.entry(ours).or_default() += lines.len() as i64;
        document(
            &mut ledger,
            direction,
            kind,
            &format!("{}", at + 1),
            who,
            "2026-03-12",
            &lines,
        );
    }
    // 7581 stands on a line of its own in neither: damages are outside VAT.
    expected.remove("-");
    let mut found: std::collections::BTreeMap<&str, i64> = std::collections::BTreeMap::new();
    for (.., operation, amount) in operators(&ledger) {
        *found.entry(operation).or_default() += amount;
    }
    assert_eq!(found, expected);
    // The same sums are in return 300, which no account stops.
    let rows = ledger.return_300(month()).unwrap().rows;
    for (row, operation) in [("5.1", "A"), ("7.1", "S"), ("1", "L"), ("3.1", "P")] {
        let base = rows.iter().find(|r| r.row == row).unwrap().base;
        assert_eq!(base, Some(expected[operation]), "row {row}");
    }
    let notices = ledger.declaration_390(month()).unwrap().notices;
    let about = |account: &str| {
        notices
            .iter()
            .any(|n| n.contains(&format!("contul {account} ")))
    };
    assert!(about("471") && about("7581"), "{notices:?}");
    // The accounts that say it leave no note.
    let mut ledger = signed_books();
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "A", "DE136695976", "DE");
    let customer = partner(&mut ledger, PartnerKind::Customer, "B", "DE136695976", "DE");
    let bought = [rated("1", "6588", "21"), rated("1", "4093", "21")];
    let sold = [rated("1", "7588", "0"), rated("1", "419", "0")];
    let day = "2026-03-12";
    document(&mut ledger, Direction::In, "T", "1", supplier, day, &bought);
    document(&mut ledger, Direction::Out, "", "2", customer, day, &sold);
    let data = ledger.declaration_390(month()).unwrap();
    assert_eq!(data.operators.len(), 4);
    assert!(data.notices.is_empty(), "{:?}", data.notices);
}

/// Codul fiscal art. 284 (2) and 325: the month of the invoice, also when it is recorded later.
#[test]
fn a_late_invoice_is_declared_in_the_month_of_its_date() {
    use common::{day, header, validated};
    let mut ledger = signed_books();
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "A", "DE136695976", "DE");
    let head = libreconta_core::document::DocumentHeader {
        kind: "T".into(),
        document_date: Some(day("2026-02-15")),
        ..header(Direction::In, "EU9", supplier, "2026-03-28")
    };
    validated(&mut ledger, &head, &[rated("300", "371", "21")]);
    let of = |month: &str| ledger.declaration_390(month.parse().unwrap()).unwrap();
    let february = of("2026-02");
    assert_eq!(february.operators.len(), 1);
    assert_eq!(february.operators[0].amount, 300);
    assert!(
        february
            .notices
            .iter()
            .any(|n| n.contains("EU9") && n.contains("rectificativă"))
    );
    assert!(!february.notices.iter().any(|n| n.contains("diferă")));
    let march = of("2026-03");
    assert!(march.operators.is_empty());
    assert!(
        march
            .notices
            .iter()
            .any(|n| n.contains("EU9") && n.contains("2026-02"))
    );
    // Return 300 takes it on the adjustment rows of the month in which it is recorded.
    let rows = ledger.return_300(month()).unwrap().rows;
    let base = |row: &str| rows.iter().find(|r| r.row == row).unwrap().base;
    assert_eq!(
        (base("5"), base("6"), base("21")),
        (Some(0), Some(300), Some(300))
    );
}

#[test]
fn the_form_of_301_holds_each_purchase_in_its_table() {
    let mut ledger = common::books();
    // A VAT payer gets no 301, as on the page.
    let error = ledger.form_301(&company(), month()).unwrap_err();
    assert!(error.to_string().contains("neplătitoare"), "{error}");
    let settings = Settings {
        vat: VatMode::None,
        ..Settings::default()
    };
    ledger.save_settings(&user(), &settings).unwrap();
    let mut supplier = |name: &str, code: &str, country: &str| {
        partner(&mut ledger, PartnerKind::Supplier, name, code, country)
    };
    let german = supplier("LIEFERANT GMBH", "DE136695976", "DE");
    let american = supplier("CLOUD INC", "", "US");
    let mut buy = |number: &str, partner, lines: &[_]| {
        document(
            &mut ledger,
            Direction::In,
            "T",
            number,
            partner,
            "2026-03-12",
            lines,
        );
    };
    buy(
        "EU1",
        german,
        &[rated("500.40", "371", "21"), rated("100", "628", "21")],
    );
    buy("EU2", german, &[rated("70", "371", "11")]);
    buy("US1", american, &[rated("200", "628", "21")]);

    // Without who signs, a telephone, a bank or an account the form opens all the same.
    let mut lacking = company();
    lacking.bank_1.clear();
    lacking.iban_1.clear();
    assert!(ledger.declaration_301_xml(&lacking, month()).is_err());
    let filled = ledger.form_301(&lacking, month()).unwrap();
    assert!(
        filled
            .packet
            .contains("<banca>Fara banca</banca><cont>Fara cont</cont>")
    );
    assert!(filled.packet.contains("<text_telefon></text_telefon>"));
    assert!(filled.packet.contains("<nume></nume>"));

    let declarant = libreconta_core::fiscal::Declarant {
        last_name: "Popescu".into(),
        first_name: "Ion".into(),
        function: "Administrator".into(),
        phone: "0264000000".into(),
        email: "ion&co@exemplu.ro".into(),
    };
    ledger.save_declarant(&user(), &declarant).unwrap();
    let filled = ledger.form_301(&company(), month()).unwrap();
    let packet = &filled.packet;
    assert_eq!(filled.form_name, "D301_98765438_2026_03.pdf");
    assert!(filled.form.url.ends_with("D301_XML_2026_041226.pdf"));
    let row = |table: u8, place: u8, number: &str, value: &str, base: &str, vat: &str| {
        format!(
            "<rx{table}><TextField7>{place}</TextField7><NR_DOCUMENT>{number}</NR_DOCUMENT>\
             <DATA_DOCUMENT>12/03/2026</DATA_DOCUMENT><VALOARE_VALUTA>{value}</VALOARE_VALUTA>\
             <TIP_VALUTA>RON</TIP_VALUTA><CURS_VALUTAR>1.0000</CURS_VALUTAR>\
             <BAZA_IMPOZITARE>{base}</BAZA_IMPOZITARE><TVA_DATORAT>{vat}</TVA_DATORAT></rx{table}>"
        )
    };
    // Goods of the Union in the first table, services from outside it in the fourth, and
    // intra-Community services in the fourth and again in the fifth, its part.
    let tables = [
        format!(
            "<Table1>{}{}</Table1>",
            row(1, 1, "EU1", "500.40", "500", "105"),
            row(1, 2, "EU2", "70.00", "70", "8")
        ),
        "<Table2></Table2><Table3></Table3>".to_owned(),
        format!(
            "<Table4>{}{}</Table4>",
            row(4, 1, "US1", "200.00", "200", "42"),
            row(4, 2, "EU1", "100.00", "100", "21")
        ),
        format!(
            "<Table5>{}</Table5>",
            row(5, 1, "EU1", "100.00", "100", "21")
        ),
    ];
    assert!(packet.contains(&tables.concat()), "{packet}");
    for part in [
        "<mtn>0</mtn><d_rec>0</d_rec><d_recN>0</d_recN>",
        "<text_telefon>0264000000</text_telefon>",
        "<text_email>ion&amp;co@exemplu.ro</text_email>",
        "<TIP_PERSOANA>2</TIP_PERSOANA>",
        "<nume>Popescu</nume><prenume>Ion</prenume><functie>Administrator</functie>",
        // The form adds up its summary itself.
        "<rezumat></rezumat>",
    ] {
        assert!(packet.contains(part), "{part}: {packet}");
    }
    keep(
        "d301-form",
        &libreconta_core::declaration::XmlFile {
            name: filled.packet_name.clone(),
            xml: packet.clone(),
        },
    );
}
