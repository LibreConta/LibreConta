//! Intrastat rows from the documents of a month, the typed values and the file.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, document, keep, partner, rated, signed_books};
use common::user;
use libreconta_core::catalog::{Item, ItemType};
use libreconta_core::declaration::Fields;
use libreconta_core::delivery::Taken;
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::intrastat::{Flow, VERSION_FIELDS};
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::PartnerKind;
use libreconta_core::period::Month;

fn month() -> Month {
    "2026-03".parse().unwrap()
}

/// A service item, which needs no warehouse, with an NC code and a weight in kilograms.
fn goods(ledger: &mut Ledger) -> NewLine {
    let kind = ItemType {
        name: "Fără stoc".into(),
        account: Some("371".parse().unwrap()),
        income_account: Some("707".parse().unwrap()),
        purchasable: true,
        sellable: true,
        unstocked: true,
        ..ItemType::default()
    };
    let kind = ledger.save_item_type(&user(), None, &kind).unwrap().code;
    let item = Item {
        name: "Șuruburi".into(),
        unit: "BUC".into(),
        item_type: kind.clone(),
        nc_code: "7318 15 95".into(),
        weight: "0.250".parse().unwrap(),
        ..Item::default()
    };
    let id = ledger.save_item(&user(), None, &item).unwrap().id;
    NewLine {
        item_type: Some(kind),
        item: Some(id),
        account: None,
        ..rated("10", "707", "0")
    }
}

fn save(ledger: &mut Ledger, form: &str, period: &str, pairs: &[(String, String)]) {
    let fields: Fields = pairs.iter().cloned().collect();
    ledger
        .save_declaration_fields(&user(), form, period, &fields)
        .unwrap();
}

#[test]
fn dispatches_and_arrivals_with_their_defaults() {
    let mut ledger = signed_books();
    let french = partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT SARL",
        "FR40303265045",
        "FR",
    );
    let german = partner(
        &mut ledger,
        PartnerKind::Supplier,
        "LIEFERANT & CO",
        "DE136695976",
        "DE",
    );
    let line = goods(&mut ledger);
    let sold = NewLine {
        quantity: "100".parse().unwrap(),
        ..line.clone()
    };
    let returned = NewLine {
        quantity: "-2".parse().unwrap(),
        ..line.clone()
    };
    document(
        &mut ledger,
        Direction::Out,
        "",
        "1",
        french,
        "2026-03-10",
        &[sold.clone(), returned, rated("5", "704", "0")],
    );
    let bought = sold;
    document(
        &mut ledger,
        Direction::In,
        "T",
        "R-1",
        german,
        "2026-03-11",
        &[NewLine {
            rate: Some("21".parse().unwrap()),
            ..bought
        }],
    );

    let data = ledger.intrastat(month(), Flow::Dispatches).unwrap();
    assert_eq!(data.rows.len(), 2, "the free line has no NC code");
    let row = &data.rows[0];
    assert_eq!(
        (row.nc_code.as_str(), row.net_mass, row.invoice_value),
        ("73181595", 25, 1000)
    );
    assert_eq!(
        (data.rows[1].nature_a.as_str(), data.rows[1].invoice_value),
        ("2", 20)
    );
    assert_eq!(data.estimate, 980);
    let error = ledger
        .intrastat_xml(&company(), month(), Flow::Dispatches, false)
        .unwrap_err()
        .to_string();
    for part in ["persoanei de contact", "CountryVer", "origine", "livrare"] {
        assert!(error.contains(part), "{part}: {error}");
    }

    let mut config: Vec<(String, String)> = [
        ("contact_last", "Popescu"),
        ("contact_first", "Ion"),
        ("contact_phone", "0264000000"),
        ("origin", "RO"),
        ("nature_a", "1"),
        ("nature_b", "1"),
        ("terms", "EXW"),
        ("mode", "3"),
    ]
    .iter()
    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
    .collect();
    config.extend(
        VERSION_FIELDS
            .iter()
            .filter(|v| v.0 != "cn_version")
            .map(|v| (v.0.to_owned(), "1".to_owned())),
    );
    save(&mut ledger, "intrastat", "", &config);
    let file = ledger
        .intrastat_xml(&company(), month(), Flow::Dispatches, false)
        .unwrap();
    keep("intrastat-dispatch", &file);
    assert!(file.xml.contains("<VatNr>0098765438</VatNr>"));
    assert!(file.xml.contains("<CnVer>2026</CnVer>"));
    assert!(
        file.xml
            .contains("<PartnerVatNr>40303265045</PartnerVatNr>")
    );

    let arrival = ledger.intrastat(month(), Flow::Arrivals).unwrap().rows[0].line;
    let typed = [
        ("transport", "50"),
        ("supplementary_unit", "p/st"),
        ("supplementary_quantity", "100"),
        ("origin", "CN"),
    ]
    .map(|(k, v)| (format!("{arrival}:{k}"), v.to_owned()));
    save(&mut ledger, "intrastat-arrivals", "2026-03", &typed);
    let row = ledger.intrastat(month(), Flow::Arrivals).unwrap().rows[0].clone();
    assert_eq!(
        (row.value, row.invoice_value, row.statistical_value),
        (1000, 1050, 1050)
    );
    // A transport that the goods value holds already is not added again.
    let held = [("transport_in_value".to_owned(), "1".to_owned())];
    save(&mut ledger, "intrastat", "", &held);
    let row = ledger.intrastat(month(), Flow::Arrivals).unwrap().rows[0].clone();
    assert_eq!((row.invoice_value, row.statistical_value), (1000, 1050));
    let file = ledger
        .intrastat_xml(&company(), month(), Flow::Arrivals, false)
        .unwrap();
    keep("intrastat-arrival", &file);
    assert!(
        file.xml
            .contains("<CountryOfConsignment>DE</CountryOfConsignment>")
    );
    assert!(
        ledger
            .intrastat_xml(&company(), month(), Flow::Arrivals, true)
            .is_err()
    );
    let empty = ledger
        .intrastat_xml(&company(), "2026-02".parse().unwrap(), Flow::Arrivals, true)
        .unwrap();
    keep("intrastat-nil", &empty);
    assert!(empty.xml.contains("<InsNillArrival"));

    let revised = [("revised".to_owned(), "1".to_owned())];
    save(&mut ledger, "intrastat-arrivals", "2026-03", &revised);
    let file = ledger
        .intrastat_xml(&company(), month(), Flow::Arrivals, false)
        .unwrap();
    keep("intrastat-revised", &file);
    assert!(file.xml.contains("<InsRevisedArrival"));
}

#[test]
fn a_third_party_declarant_and_a_standard_declaration_from_the_general_data() {
    let mut ledger = signed_books();
    let french = partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT SARL",
        "FR40303265045",
        "FR",
    );
    let line = goods(&mut ledger);
    let sold = NewLine {
        quantity: "4".parse().unwrap(),
        ..line
    };
    document(
        &mut ledger,
        Direction::Out,
        "",
        "1",
        french,
        "2026-03-10",
        &[sold],
    );
    let general = libreconta_core::statements::GeneralData {
        contact_last_name: "Popescu".into(),
        contact_first_name: "Ion".into(),
        phone: "0264000000".into(),
        ..Default::default()
    };
    ledger.save_general_data(&user(), &general).unwrap();
    let mut config: Vec<(String, String)> = [
        ("origin", "RO"),
        ("nature_a", "1"),
        ("nature_b", "1"),
        ("terms", "EXW"),
        ("mode", "3"),
        ("generation", "standard"),
        ("dtp", "1"),
        ("dtp_cui", "1235"),
        ("dtp_name", "DECLARANT SRL"),
        ("dtp_street", "Strada Mare"),
        ("dtp_locality", "54975"),
        ("dtp_county", "12"),
    ]
    .iter()
    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
    .collect();
    config.extend(
        VERSION_FIELDS
            .iter()
            .filter(|v| v.0 != "cn_version")
            .map(|v| (v.0.to_owned(), "1".to_owned())),
    );
    save(&mut ledger, "intrastat", "", &config);
    let file = ledger
        .intrastat_xml(&company(), month(), Flow::Dispatches, false)
        .unwrap();
    keep("intrastat-third-party", &file);
    assert!(file.xml.contains("<LastName>Popescu</LastName>"));
    assert!(file.xml.contains("<DTPDetails>"));
    assert!(!file.xml.contains("StatisticalValue"));

    // The list of localities knows the county; the block, stair and flat go as they are.
    let fields = [
        ("dtp_county", ""),
        ("dtp_locality", "54984"),
        ("dtp_number", "3"),
        ("dtp_block", "B2"),
        ("dtp_stair", "A"),
        ("dtp_apartment", "14"),
    ];
    let fields = fields.map(|(k, v)| (k.to_owned(), v.to_owned()));
    save(&mut ledger, "intrastat", "", &fields);
    let file = ledger
        .intrastat_xml(&company(), month(), Flow::Dispatches, false)
        .unwrap();
    keep("intrastat-third-party-block", &file);
    let flat = |text: &str| text.replace([' ', '\n', '\r'], "");
    assert!(flat(&file.xml).contains(
        "<StreetNumber>3</StreetNumber><Block>B2</Block><Stairs>A</Stairs>\
         <Apartment>14</Apartment><LocalityCode>54984</LocalityCode><CountyCode>12</CountyCode>"
    ));
}

#[test]
fn a_delivery_note_is_declared_and_not_again_with_its_invoice() {
    let mut ledger = signed_books();
    let german = partner(
        &mut ledger,
        PartnerKind::Supplier,
        "LIEFERANT & CO",
        "DE136695976",
        "DE",
    );
    let line = NewLine {
        account: None,
        ..goods(&mut ledger)
    };
    let note = document(
        &mut ledger,
        Direction::In,
        "A",
        "AV-1",
        german,
        "2026-03-10",
        std::slice::from_ref(&line),
    );
    let head = common::header(Direction::In, "F-1", german, "2026-03-20");
    let invoice = ledger.save_document(&user(), None, &head).unwrap().id;
    let taken = Taken {
        note_line: ledger.lines(note).unwrap()[0].id,
        quantity: line.quantity,
    };
    ledger.take_from_notes(&user(), invoice, &[taken]).unwrap();
    ledger.validate_documents(&user(), &[invoice]).unwrap();
    let data = ledger.intrastat(month(), Flow::Arrivals).unwrap();
    let numbers: Vec<&str> = data.rows.iter().map(|r| r.number.as_str()).collect();
    assert_eq!(numbers, ["AV-1"]);
}

/// `Actualizare date` of the reference program: nature 1 and 1.1, and the presets of each flow.
#[test]
fn natures_presets_and_values_of_an_earlier_declaration() {
    let mut ledger = signed_books();
    let supplier = PartnerKind::Supplier;
    let german = partner(&mut ledger, supplier, "LIEFERANT", "DE136695976", "DE");
    let line = goods(&mut ledger);
    for (number, date) in [("R-1", "2026-02-11"), ("R-2", "2026-03-11")] {
        document(
            &mut ledger,
            Direction::In,
            "T",
            number,
            german,
            date,
            &[NewLine {
                rate: Some("21".parse().unwrap()),
                ..line.clone()
            }],
        );
    }
    let february: Month = "2026-02".parse().unwrap();
    let row = |ledger: &Ledger, month: Month| {
        ledger.intrastat(month, Flow::Arrivals).unwrap().rows[0].clone()
    };
    let first = row(&ledger, february);
    assert_eq!(
        (
            first.nature_a.as_str(),
            first.nature_b.as_str(),
            first.excluded
        ),
        ("1", "1.1", false)
    );
    assert_eq!((first.origin.as_str(), first.terms.as_str()), ("", ""));

    let set = |ledger: &mut Ledger, pairs: &[(&str, &str)]| {
        let pairs: Vec<_> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        save(ledger, "intrastat", "", &pairs);
    };
    // A preset of one flow is not one of the other.
    set(
        &mut ledger,
        &[
            ("arrivals_terms", "DAP"),
            ("arrivals_same_origin", "1"),
            ("dispatches_terms", "EXW"),
        ],
    );
    let march = row(&ledger, month());
    assert_eq!((march.terms.as_str(), march.origin.as_str()), ("DAP", "DE"));

    // The values typed in February come back for the same partner and article.
    let typed = [
        ("terms", "FCA"),
        ("mode", "3"),
        ("origin", "CN"),
        ("net_mass", "9"),
    ]
    .map(|(k, v)| (format!("{}:{k}", first.line), v.to_owned()));
    save(&mut ledger, "intrastat-arrivals", "2026-02", &typed);
    assert_eq!(row(&ledger, month()).terms, "DAP");
    set(&mut ledger, &[("arrivals_previous", "1")]);
    let march = row(&ledger, month());
    assert_eq!(
        (
            march.terms.as_str(),
            march.mode.as_str(),
            march.origin.as_str()
        ),
        ("FCA", "3", "CN")
    );
    assert_ne!(march.net_mass, 9, "amounts are of their own month");

    // The transport is not added again when the price has it.
    let cost = [(format!("{}:transport", march.line), "7".to_owned())];
    save(&mut ledger, "intrastat-arrivals", "2026-03", &cost);
    let of = |ledger: &Ledger| {
        let r = row(ledger, month());
        (r.invoice_value - r.value, r.statistical_value - r.value)
    };
    assert_eq!(of(&ledger), (7, 7));
    set(&mut ledger, &[("arrivals_transport_in_value", "1")]);
    assert_eq!(of(&ledger), (0, 7));
}
