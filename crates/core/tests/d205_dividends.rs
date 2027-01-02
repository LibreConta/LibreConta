//! The dividends of the shareholders in declaration 205.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, signed_books};
use common::{day, dump, lei, user};
use libreconta_core::d205::{D205Row, d205_xml, d205_xml_of};
use libreconta_core::payroll_setup::Representative;
use libreconta_core::shareholder::{NewDividend, Shareholder};

#[test]
fn a_shareholder_dividend_is_declared_with_what_was_paid() {
    let mut ledger = signed_books();
    let owner = Shareholder {
        name: "ASOCIAT".into(),
        first_name: "UNIC".into(),
        tax_code: "1800101221144".into(),
        share: "100".parse().unwrap(),
        ..Shareholder::default()
    };
    ledger.save_shareholder(&user(), None, &owner).unwrap();
    common::post(&mut ledger, "2026-01-05", "1", "5121", "117", "10000");
    let dividend = NewDividend {
        number: "1".into(),
        date: day("2026-03-10"),
        year: 2025,
        total: lei("1000"),
        exempt: Vec::new(),
    };
    ledger.distribute_dividend(&user(), &dividend).unwrap();
    common::post(&mut ledger, "2026-04-02", "OP", "457.0001", "5121", "420");
    let rows = ledger.refresh_d205(&user(), 2026).unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(
        (row.base, row.tax, row.distributed, row.paid),
        (lei("1000"), lei("160"), lei("1000"), lei("500"))
    );
    let signer = Representative {
        name: "POPESCU".into(),
        first_name: "ION".into(),
        function: "Administrator".into(),
    };
    let xml = d205_xml(&company(), &signer, 2026, &rows).unwrap();
    dump("d205-dividends.xml", &xml);
}

/// The rectifying return, for ANAF's validator: a correction and a position taken out with
/// its amounts at zero.
#[test]
fn a_rectifying_return_says_so() {
    let signer = Representative {
        name: "POPESCU".into(),
        first_name: "ION".into(),
        function: "Administrator".into(),
    };
    let corrected = D205Row {
        year: 2026,
        kind: "08".into(),
        name: "Ionescu Ana".into(),
        cnp: "1960101410019".into(),
        regime: 2,
        base: lei("900"),
        tax: lei("144"),
        distributed: lei("900"),
        paid: lei("900"),
        ..D205Row::default()
    };
    let taken_out = D205Row {
        name: "Popescu Ion".into(),
        cnp: "1800101221144".into(),
        base: lei("0"),
        tax: lei("0"),
        distributed: lei("0"),
        paid: lei("0"),
        ..corrected.clone()
    };
    let rows = [corrected, taken_out];
    for (rectifying, flag) in [(false, "d_rec=\"0\""), (true, "d_rec=\"1\"")] {
        let xml = d205_xml_of(&company(), &signer, 2026, &rows, rectifying).unwrap();
        dump(&format!("d205-rectifying-{rectifying}.xml"), &xml);
        assert!(String::from_utf8(xml).unwrap().contains(flag));
    }
}

/// ANAF's form holds one group for each kind of income, with one line for each person.
#[test]
fn the_form_of_205_groups_the_persons_by_kind_of_income() {
    let mut ledger = signed_books();
    let none = ledger.form_205(&company(), 2026, false, None).unwrap_err();
    assert!(none.to_string().contains("nu are poziții"), "{none}");

    let row = |kind: &str, name: &str, cnp: &str, amount: &str, tax: &str| D205Row {
        year: 2026,
        kind: kind.into(),
        name: name.into(),
        cnp: cnp.into(),
        regime: 2,
        base: lei(amount),
        tax: lei(tax),
        ..D205Row::default()
    };
    let mut dividends = row("08", "Exemplu Ana", "1800101120017", "1000", "160");
    dividends.distributed = lei("1200");
    dividends.paid = lei("700");
    let mut ids = Vec::new();
    for new in [
        row("09", "Exemplu Cristina", "1800101221144", "300", "30"),
        dividends,
        row("08", "Exemplu Bogdan", "1960101410019", "500", "80"),
    ] {
        ids.push(ledger.save_d205_row(&user(), None, &new).unwrap().id);
    }

    // Nobody is set to sign: the XML waits for that, the form takes it typed there.
    let rows = ledger.d205_rows(2026).unwrap();
    assert!(d205_xml(&company(), &Representative::default(), 2026, &rows).is_err());
    let filled = ledger.form_205(&company(), 2026, false, None).unwrap();
    assert_eq!(filled.form_name, "D205_98765438_2026_12.pdf");
    assert!(filled.form.url.ends_with("D205_XML_2025_120226.pdf"));

    let packet = &filled.packet;
    for part in [
        "<d_rec>0</d_rec><an_r>2026</an_r><luna_r>12</luna_r>",
        "<cif>98765438</cif><RO>RO</RO><den>EXEMPLU &amp; FIII SRL</den>",
        "<telefon>0264000000</telefon>",
        "<CATEGORII><V08>1</V08><V09>1</V09></CATEGORII>",
    ] {
        assert!(packet.contains(part), "{part} {packet}");
    }
    let groups: Vec<&str> = packet.split("<T3>").skip(1).collect();
    assert_eq!(groups.len(), 2);
    assert!(
        groups[0].starts_with(
            "<repet><CATEG>08. Venituri din dividende</CATEG></repet>\
             <repet1><seq1>1</seq1><NUME_BENEF>Exemplu Ana</NUME_BENEF>"
        ),
        "{}",
        groups[0]
    );
    assert!(groups[0].contains(
        "<CNP_BENEF>1800101120017</CNP_BENEF><CNP_BENEF_S></CNP_BENEF_S><NATURA>2</NATURA>\
         <CASTIG>1200</CASTIG><PIERDERE>700</PIERDERE><BAZA>1000</BAZA><IMPOZIT>160</IMPOZIT></repet1>\
         <repet1><seq1>2</seq1><NUME_BENEF>Exemplu Bogdan</NUME_BENEF>"
    ));
    assert_eq!(groups[0].matches("<repet1>").count(), 2);
    assert!(
        groups[1].starts_with(
            "<repet><CATEG>09. Venituri din dobanzi</CATEG></repet>\
             <repet1><seq1>1</seq1><NUME_BENEF>Exemplu Cristina</NUME_BENEF>"
        ),
        "{}",
        groups[1]
    );
    // Interest has neither of the two columns of the dividends.
    assert!(!groups[1].contains("CASTIG") && groups[1].contains("<BAZA>300</BAZA>"));

    // A rectifying return holds the chosen positions only.
    let filled = ledger
        .form_205(&company(), 2026, true, Some(&ids[..1]))
        .unwrap();
    assert!(filled.packet.contains("<d_rec>1</d_rec>"));
    assert_eq!(filled.packet.matches("<repet1>").count(), 1);
    assert!(filled.packet.contains("Exemplu Cristina"));

    // There is no form of ANAF yet for the income of 2027.
    let next = D205Row {
        year: 2027,
        ..row("09", "Exemplu Cristina", "1800101221144", "300", "30")
    };
    ledger.save_d205_row(&user(), None, &next).unwrap();
    let later = ledger.form_205(&company(), 2027, false, None).unwrap_err();
    assert!(
        later
            .to_string()
            .contains("nu are formularul ANAF al declarației"),
        "{later}"
    );
}
