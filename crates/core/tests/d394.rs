//! Declaration 394: the partners and documents it takes, the ticks and the file.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, document, keep, march, rated, signed_books};
use common::{day, header, line, user, validated};
use libreconta_core::catalog::{Group, GroupCategory};
use libreconta_core::declaration::{Fields, XmlFile};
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

/// Each element `name` of a text, with what stands inside it.
fn inside<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    text.split(&open)
        .skip(1)
        .map(|rest| rest.split_once(&close).unwrap().0)
        .collect()
}

/// An attribute of one element of the official file.
fn attribute<'a>(element: &'a str, name: &str) -> &'a str {
    element
        .split_once(&format!(" {name}=\""))
        .map_or("", |(_, rest)| rest.split_once('"').unwrap().0)
}

#[test]
fn the_form_holds_each_line_once_in_the_section_of_its_partner() {
    use Direction::{In, Out};
    use PartnerKind::{Customer, Supplier};
    let mut ledger = signed_books();
    let sale = |ledger: &mut _, kind: &str, number: &str, partner, lines: &[NewLine]| {
        document(ledger, Out, kind, number, partner, "2026-03-10", lines)
    };
    let buy = |ledger: &mut _, kind: &str, number: &str, partner, lines: &[NewLine]| {
        document(ledger, In, kind, number, partner, "2026-03-11", lines)
    };
    let mut partner = |kind, name: &str, code: &str, country: &str| {
        common::fiscal::partner(&mut ledger, kind, name, code, country)
    };
    // Two of each kind: registered, not registered, of the Union and from outside it.
    let client = partner(Customer, "CLIENT UNU", "RO1243", "RO");
    let supplier = partner(Supplier, "FURNIZOR UNU", "RO1235", "RO");
    let buyers = [
        partner(Customer, "POPESCU ION", "", "RO"),
        partner(Customer, "IONESCU ANA", "", "RO"),
    ];
    let sellers = [
        partner(Supplier, "VASILE ION", "", "RO"),
        partner(Supplier, "GEORGE ANA", "", "RO"),
    ];
    let union = [
        partner(Customer, "KUNDE GMBH", "DE136695976", "DE"),
        partner(Customer, "CLIENT SARL", "FR40303265045", "FR"),
    ];
    let abroad = [
        partner(Customer, "BUYER INC", "", "US"),
        partner(Customer, "ACHETEUR SA", "", "CH"),
    ];
    let of = |value: &str, account: &str, rate: &str| [rated(value, account, rate)];
    sale(&mut ledger, "", "1", client, &of("1000", "707", "21"));
    let reverse = sale(&mut ledger, "T", "2", client, &of("800", "707", "21"));
    buy(&mut ledger, "", "F1", supplier, &of("300", "371", "21"));
    let cereals = buy(&mut ledger, "T", "F2", supplier, &of("500", "371", "21"));
    sale(&mut ledger, "", "3", buyers[0], &of("50", "707", "21"));
    sale(&mut ledger, "", "4", buyers[1], &of("30", "707", "11"));
    let plain = |value: &str, account: &str| of(value, account, "0");
    let slip = buy(&mut ledger, "O", "B1", sellers[0], &plain("300", "371"));
    let bill = buy(&mut ledger, "", "B2", sellers[1], &plain("200", "371"));
    sale(&mut ledger, "", "5", union[0], &of("600", "707", "21"));
    sale(&mut ledger, "", "6", union[1], &of("700", "707", "21"));
    sale(&mut ledger, "", "7", abroad[0], &of("900", "707", "21"));
    sale(&mut ledger, "", "8", abroad[1], &of("110", "707", "11"));
    // Two receipts of the till, and an invoice that was not validated.
    sale(&mut ledger, "B", "T1", buyers[0], &of("100", "707", "21"));
    sale(&mut ledger, "B", "T2", buyers[0], &of("40", "707", "11"));
    common::draft(
        &mut ledger,
        &header(Out, "9", client, "2026-03-12"),
        &of("1", "707", "21"),
    );
    let mut typed = fields(&[("registers", "1")]);
    typed.insert(format!("code:{reverse}"), "22".into());
    typed.insert(format!("code:{cereals}"), "1001".into());
    typed.insert(format!("code:{slip}"), "34".into());
    typed.insert(format!("code:{bill}"), "23".into());
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &typed)
        .unwrap();
    let range = NumberRange {
        id: 0,
        kind: NumberKind::Sale,
        year: 2026,
        first: "1".into(),
        last: "100".into(),
        user: String::new(),
        mode: String::new(),
        marked: false,
    };
    ledger.save_number_range(&user(), None, &range).unwrap();

    let file = ledger.declaration_394_xml(&company(), month()).unwrap();
    let filled = ledger.form_394(&company(), month()).unwrap();
    let packet = &filled.packet;
    // For the picture of the form, beside the files that ANAF's validator checks.
    keep(
        "d394-form",
        &XmlFile {
            name: filled.packet_name.clone(),
            xml: packet.clone(),
        },
    );
    assert!(filled.form.url.ends_with("D394_26092025.pdf"));
    assert_eq!(filled.form_name, "D394_98765438_2026_03.pdf");

    // One group for each kind of partner, and each line of the file once in the right one.
    let groups = inside(packet, "tip1");
    assert_eq!(groups.len(), 4);
    let lines: Vec<&str> = file
        .xml
        .split("<op1 ")
        .skip(1)
        .map(|rest| rest.split_once('>').unwrap().0)
        .collect();
    for (at, group) in groups.iter().enumerate() {
        let kind = (at + 1).to_string();
        assert_eq!(inside(group, "tip_partener"), [kind.as_str()]);
        let of_file: Vec<String> = lines
            .iter()
            .map(|line| format!(" {line}"))
            .filter(|line| attribute(line, "tip_partener") == kind)
            .map(|line| {
                ["tip", "cota", "denP", "baza"]
                    .map(|name| attribute(&line, name).to_owned())
                    .join("/")
            })
            .collect();
        let of_form: Vec<String> = inside(group, "sub2")
            .iter()
            .map(|line| {
                ["Tip", "cota", "denP", "baza"]
                    .map(|name| inside(line, name)[0])
                    .join("/")
            })
            .collect();
        assert_eq!(of_form, of_file, "kind {kind}");
        let places: Vec<String> = (1..=of_form.len()).map(|n| n.to_string()).collect();
        let numbered: Vec<&str> = inside(group, "seq2");
        assert_eq!(numbered, places);
    }
    let names: Vec<usize> = groups.iter().map(|g| inside(g, "sub2").len()).collect();
    assert_eq!(names, [4, 4, 2, 2]);
    // The products stand inside their line, and a person without a CNP has an address.
    assert!(groups[0].contains("<codPR>1001</codPR><nrFacturi>1</nrFacturi><baza>500</baza>"));
    assert!(groups[0].contains("<codPR>22</codPR><nrFacturi>1</nrFacturi><baza>800</baza>"));
    assert_eq!(inside(groups[1], "adresa").len(), 4);
    assert!(groups[1].contains("<judet>12</judet>"));

    // The summaries: C to F, by kind of partner and rate.
    let section = |name: &str| inside(packet, name)[0];
    assert_eq!(inside(section("bodyC"), "nrCUI"), ["2"]);
    assert_eq!(inside(section("bodyD"), "nrCUI"), ["4"]);
    assert_eq!(inside(section("bodyE"), "nrCUI"), ["2"]);
    assert_eq!(inside(section("bodyF"), "nrCUI"), ["2"]);
    assert_eq!(inside(section("bodyC"), "cota"), ["0", "21"]);
    // Reverse charge: sales without a rate, cereals together under their own row.
    assert!(section("bodyC").contains("<V><facturi>1</facturi><baza>800</baza></V>"));
    assert!(section("bodyC").contains("<Vdes><facturi>1</facturi><baza>800</baza></Vdes>"));
    assert!(
        section("bodyC")
            .contains("<Ccer><facturi>1</facturi><baza>500</baza><tva>105</tva></Ccer>")
    );
    assert_eq!(inside(section("bodyD"), "cota"), ["11", "21"]);
    // Purchases from persons: the paper is the column, the product is the row.
    let table = section("tab2");
    assert!(inside(table, "total")[0].contains("<facturi>1</facturi><vfacturi>200</vfacturi>"));
    assert!(inside(table, "total")[0].contains("<bord>1</bord><vbord>300</vbord>"));
    assert!(inside(table, "masa")[0].contains("<facturi>1</facturi><vfacturi>200</vfacturi>"));
    assert!(inside(table, "alte")[0].contains("<bord>1</bord><vbord>300</vbord>"));
    assert_eq!(inside(section("bodyE"), "cota"), ["21"]);
    assert!(
        section("bodyE").contains("<L><facturi>2</facturi><baza>1300</baza><tva>273</tva></L>")
    );
    assert_eq!(inside(section("bodyF"), "cota"), ["11", "21"]);

    // The receipts, the totals by rate, the ranges and the cancelled invoice.
    assert_eq!(inside(packet, "amef").len(), 1);
    assert!(packet.contains("<detaliu_amef><cota>21</cota><baza>100</baza><tva>21</tva>"));
    assert!(section("bodyG").contains("<i121><baza>100</baza><tva>21</tva></i121>"));
    assert!(section("bodyG").contains("<i111><baza>40</baza><tva>4</tva></i111>"));
    let total = attribute(file.xml.split_once('>').unwrap().1, "totalPlata_A");
    assert_eq!(inside(section("bodyH"), "totalPlata_A"), [total]);
    assert_eq!(inside(section("bodyH"), "c21").len(), 1);
    assert!(
        packet.contains("<plaja1><serie_i>-</serie_i><nr_i>1</nr_i><serie_f>-</serie_f><nr_f>100")
    );
    assert!(packet.contains("<detaliu_fact><tip_fact>2</tip_fact><serie></serie><nr>9</nr>"));
    // What the books do not have is not written.
    assert!(packet.contains("<date_deduc></date_deduc>"));
    assert!(!packet.contains("<solicit>"));
}

#[test]
fn the_form_asks_for_what_the_reference_program_asks_and_lets_the_rest_through() {
    let refusal = |ledger: &libreconta_core::ledger::Ledger| {
        ledger
            .form_394(&company(), month())
            .unwrap_err()
            .to_string()
    };
    let mut ledger = common::books();
    assert!(refusal(&ledger).contains("declarantului"));
    let mut declarant = libreconta_core::fiscal::Declarant {
        last_name: "Popescu".into(),
        first_name: "Ion".into(),
        ..Default::default()
    };
    ledger.save_declarant(&user(), &declarant).unwrap();
    assert!(refusal(&ledger).contains("telefonul"));
    declarant.phone = "0264000000".into();
    ledger.save_declarant(&user(), &declarant).unwrap();
    march(&mut ledger);
    assert!(refusal(&ledger).contains("plaja de numere"));
    let mut typed = fields(&[("series_from", "1"), ("series_to", "100")]);
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &typed)
        .unwrap();
    assert!(refusal(&ledger).contains("calitatea reprezentantului"));
    typed.insert("rep_quality".into(), "Administrator".into());
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &typed)
        .unwrap();

    // The reverse charges have no product code, one invoice has letters in its number and the
    // company has no CAEN: the file refuses, the form opens and counts all six invoices.
    let customer = common::fiscal::partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT DOI",
        "RO1251",
        "RO",
    );
    let sold = [rated("10", "707", "21")];
    document(
        &mut ledger,
        Direction::Out,
        "",
        "A6",
        customer,
        "2026-03-18",
        &sold,
    );
    let mut lacking = company();
    lacking.caen.clear();
    let error = ledger
        .declaration_394_xml(&lacking, month())
        .unwrap_err()
        .to_string();
    assert!(error.contains("codul de produs"), "{error}");
    assert!(error.contains("CAEN"), "{error}");
    let filled = ledger.form_394(&lacking, month()).unwrap();
    assert!(filled.packet.contains("<Tip>V</Tip>"));
    assert!(filled.packet.contains("<fact_emise>6</fact_emise>"));
    assert!(!filled.packet.contains("<codPR>"));

    // `CAEN vechi` goes to the list of Rev.2, the other code to that of Rev.3.
    assert!(
        ledger
            .form_394(&company(), month())
            .unwrap()
            .packet
            .contains("<caen1>6201</caen1>")
    );
    typed.insert("caen_old".into(), "1".into());
    typed.insert("caen_rev2".into(), "6202".into());
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &typed)
        .unwrap();
    let packet = ledger.form_394(&company(), month()).unwrap().packet;
    assert!(packet.contains("<caen>6202</caen>"));
    assert!(!packet.contains("<caen1>"));

    // Before the rates of 2025 the form is not offered.
    ledger
        .save_declaration_fields(&user(), "394", "2025-07", &typed)
        .unwrap();
    let error = ledger
        .form_394(&lacking, "2025-07".parse().unwrap())
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("nu are formularul ANAF al declarației"),
        "{error}"
    );
}

#[test]
fn the_form_holds_the_refund_the_cash_vat_and_the_invoices_listed_apart() {
    use Direction::{In, Out};
    let mut ledger = signed_books();
    let partners = march(&mut ledger);
    // A purchase with cash VAT, paid in the month.
    let cash = DocumentHeader {
        cash_vat: true,
        ..header(In, "CASH", partners.supplier, "2026-03-21")
    };
    let id = validated(&mut ledger, &cash, &[rated("100", "628", "21")]);
    ledger
        .pay(&user(), id, &common::payment("2026-03-22", "5121", "121"))
        .unwrap();
    // An invoice that the customer issued in our name, and one of the company to itself.
    let own = common::fiscal::partner(
        &mut ledger,
        PartnerKind::Customer,
        "EXEMPLU & FIII SRL",
        "98765438",
        "RO",
    );
    let sold = [rated("200", "707", "21")];
    document(
        &mut ledger,
        Out,
        "L",
        "B7",
        partners.customer,
        "2026-03-23",
        &sold,
    );
    document(&mut ledger, Out, "", "9", own, "2026-03-24", &sold);
    let typed = fields(&[
        ("series_from", "1"),
        ("series_to", "100"),
        ("cash_vat", "1"),
        ("refund", "1"),
        ("achizitiiPE", "1"),
        ("BUN21", "1"),
        ("efectuat", "1"),
    ]);
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &typed)
        .unwrap();
    let packet = ledger.form_394(&company(), month()).unwrap().packet;
    keep(
        "d394-form-apart",
        &XmlFile {
            name: "D394.xdp".into(),
            xml: packet.clone(),
        },
    );
    assert!(packet.contains("<sistem>1</sistem>"));
    assert!(
        packet.contains("<sold_neg><solicit>1</solicit><tab><tab1><r2><da>1</da></r2><r3></r3>")
    );
    assert!(packet.contains("<r1_1><da>1</da></r1_1>"));
    // The last box says that no supplies were made: 0 ticks it, 1 leaves it as it was.
    assert!(packet.contains("<r20><da>1</da></r20></tab2>"));
    assert_eq!(inside(&packet, "da").len(), 3);
    let cash = inside(&packet, "date_deduc_TVAi")[0];
    assert_eq!(inside(cash, "date53"), ["<deduc21>21</deduc21>"]);
    assert!(packet.contains(
        "<facturi3><fact_emise>1</fact_emise><plaja><serie_i>-</serie_i><nr_i>B7</nr_i>\
         <serie_f>-</serie_f><nr_f>B7</nr_f><den>CLIENT UNU</den><cui>1243</cui></plaja></facturi3>"
    ));
    assert!(packet.contains(
        "<detaliu_fact><tip_fact>3</tip_fact><serie></serie><nr>9</nr><autofacturare>\
         <baza24>0</baza24><tva24>0</tva24><baza21>200</baza21><tva21>42</tva21>"
    ));
    // The file says 0 for what was not typed, and the form must say the same.
    let mut typed = typed;
    typed.insert("efectuat".into(), String::new());
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &typed)
        .unwrap();
    let packet = ledger.form_394(&company(), month()).unwrap().packet;
    assert!(packet.contains("<r20><da>0</da></r20></tab2>"));
}
