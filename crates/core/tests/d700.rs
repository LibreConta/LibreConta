//! Declaration 700 for the changes that the program records.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, keep, signed_books};
use common::{books, day, user};
use libreconta_core::fiscal_change::FiscalChange;
use libreconta_core::tax_files::{Request700, reasons};

fn change(kind: &str, value: &str) -> FiscalChange {
    FiscalChange {
        id: 0,
        kind: kind.into(),
        value: value.into(),
        effective: day("2026-04-01"),
        note: String::new(),
    }
}

#[test]
fn every_change_has_its_boxes() {
    let mut ledger = signed_books();
    let kinds = [
        ("vat", "monthly"),
        ("vat", "quarterly"),
        ("vat", "none"),
        ("cash_vat", "yes"),
        ("cash_vat", "no"),
        ("tax", "profit"),
        ("tax", "micro"),
    ];
    let mut seen = 0;
    for (kind, value) in kinds {
        let id = ledger
            .save_fiscal_change(&user(), None, &change(kind, value), day("2026-04-01"))
            .unwrap();
        for (reason, label) in reasons(kind, value) {
            let above = matches!((kind, *reason), ("vat" | "cash_vat", "exceeded"));
            let request = Request700 {
                change: id,
                reason: (*reason).to_owned(),
                date: Some(day("2026-04-03")),
                turnover: Some(if above { 6_000_000 } else { 200_000 }),
                turnover_now: Some(50_000),
                from: Some(day("2025-01-01")),
                to: Some(day("2025-12-31")),
                event: Some(day("2026-03-20")),
                profit_period: String::new(),
            };
            let file = ledger.declaration_700_xml(&company(), &request).unwrap();
            keep(&format!("d700-{kind}-{value}-{reason}"), &file);
            let section = if kind == "tax" { "C" } else { "B" };
            assert!(
                file.xml.contains(&format!(r#"Bifa_{section}="1""#)),
                "{label}"
            );
            assert!(
                file.xml.contains("01.04.2026") || reason_without_day(kind, reason),
                "{label}"
            );
            seen += 1;
        }
        let wrong = Request700 {
            change: id,
            reason: "altul".into(),
            ..Request700::default()
        };
        assert!(ledger.declaration_700_xml(&company(), &wrong).is_err());
    }
    assert_eq!(seen, 16);
}

/// These boxes have a month, or no day at all.
fn reason_without_day(kind: &str, reason: &str) -> bool {
    kind == "vat" && !matches!(reason, "1" | "2" | "5")
}

#[test]
fn what_is_missing_is_named() {
    let mut ledger = books();
    let id = ledger
        .save_fiscal_change(&user(), None, &change("cash_vat", "yes"), day("2026-04-01"))
        .unwrap();
    let request = Request700 {
        change: id,
        reason: "start".into(),
        ..Request700::default()
    };
    let said = ledger.declaration_700_xml(&company(), &request);
    let said = said.map(|f| f.xml).unwrap_err().to_string();
    for part in [
        "declarantului",
        "cifra de afaceri",
        "începutul",
        "sfârșitul",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
}

/// The data of ANAF's form for one change and reason, with everything typed.
fn form_of(kind: &str, value: &str, reason: &str) -> String {
    let mut ledger = signed_books();
    let id = ledger
        .save_fiscal_change(&user(), None, &change(kind, value), day("2026-04-01"))
        .unwrap();
    let request = Request700 {
        change: id,
        reason: reason.to_owned(),
        date: Some(day("2026-04-03")),
        turnover: Some(200_000),
        turnover_now: Some(50_000),
        from: Some(day("2025-01-01")),
        to: Some(day("2025-12-31")),
        event: Some(day("2026-03-20")),
        profit_period: "04".into(),
    };
    let filled = ledger.form_700(&company(), &request).unwrap();
    assert_eq!(filled.form_name, "D700_98765438_2026_04.pdf");
    assert!(filled.form.url.ends_with("D700_XML_0126_110326.pdf"));
    for part in [
        "<Form1><SubA><w_dec>010</w_dec></SubA><cif>98765438</cif>",
        "<dec_inreg>010</dec_inreg><DM>1</DM><DR>0</DR><inf4><Bifa_4>1</Bifa_4><DA>0</DA><NU>1</NU></inf4>",
        "<final><nume1>Popescu</nume1><pren1>Ion</pren1><func1>Administrator</func1><data1>03.04.2026</data1></final></Form1>",
    ] {
        assert!(filled.packet.contains(part), "{part} {}", filled.packet);
    }
    filled.packet
}

/// Every section that the XML of the program can write, in the fields of ANAF's form that it
/// writes them from. The sections that a change does not have are left out.
#[test]
fn the_form_of_700_has_each_section() {
    let start = "<Bifa_B4>1</Bifa_B4><Bifa_4b1201>1</Bifa_4b1201><Bifa1_4b1201>1</Bifa1_4b1201>\
                 <Data1_4b1201>2025-01-01</Data1_4b1201><Data2_4b1201>2025-12-31</Data2_4b1201>\
                 <CifAf_4b1201>200000</CifAf_4b1201><Data3_4b1201>2026-04-01</Data3_4b1201>";
    let exceeded = "<Bifa_B4>1</Bifa_B4><Bifa_4b1202>1</Bifa_4b1202><Bifa1_4b1202>1</Bifa1_4b1202>\
                    <Data1_4b1202>2025-01-01</Data1_4b1202><Data2_4b1202>2025-12-31</Data2_4b1202>\
                    <CifAf1_4b1202>200000</CifAf1_4b1202><Data3_4b1202>2026-04-01</Data3_4b1202>";
    let renounced = "<Bifa_B4>1</Bifa_B4><Bifa_4b1202>1</Bifa_4b1202><Bifa2_4b1202>1</Bifa2_4b1202>\
                     <Data4_4b1202>2025-01-01</Data4_4b1202><Data5_4b1202>2025-12-31</Data5_4b1202>\
                     <CifAf2_4b1202>200000</CifAf2_4b1202><Data6_4b1202>2026-04-01</Data6_4b1202>";
    let registered = |way: &str, day: &str, period: &str| {
        format!(
            "<Bifa_B1>1</Bifa_B1><Bifa_1b2>1</Bifa_1b2>{way}<data_1b>{day}</data_1b>\
             <CifAf_1b11>200000</CifAf_1b11><d_modif_B1>0</d_modif_B1><Per_1b116>{period}</Per_1b116>"
        )
    };
    let cancelled = |boxes: &str, turnover: &str, day: &str| {
        format!("<Bifa_B8>1</Bifa_B8>{boxes}{turnover}<Data_8b137>{day}</Data_8b137>")
    };
    let both = "<CifAf_8b1341>200000</CifAf_8b1341><CifAf_8b1342>50000</CifAf_8b1342>";
    let cases: [(&str, &str, &str, &str, String); 14] = [
        (
            "vat",
            "monthly",
            "union",
            "inf2_B",
            "<Bifa_B2>1</Bifa_B2><Bifa_2b117>1</Bifa_2b117><Luna_2b1171>3</Luna_2b1171>\
             <An_2b1171>2026</An_2b1171><Luna_2b1172>4</Luna_2b1172><An_2b1172>2026</An_2b1172>\
             <Per_2b117>01</Per_2b117>"
                .into(),
        ),
        (
            "vat",
            "quarterly",
            "quarter",
            "inf2_B",
            "<Bifa_B2>1</Bifa_B2><Bifa_2b118>1</Bifa_2b118><CifAf_2b1181>200000</CifAf_2b1181>\
             <Per_2b1182>02</Per_2b1182>"
                .into(),
        ),
        (
            "vat",
            "monthly",
            "exceeded",
            "inf1_B",
            registered("<Bifa_1b16>1</Bifa_1b16>", "20.03.2026", "01"),
        ),
        (
            "vat",
            "quarterly",
            "option",
            "inf1_B",
            registered("<Bifa_1b17>1</Bifa_1b17>", "", "02"),
        ),
        (
            "vat",
            "none",
            "1",
            "inf8_B",
            cancelled("<Bifa_8b131>1</Bifa_8b131>", "", "2026-04-01"),
        ),
        (
            "vat",
            "none",
            "2",
            "inf8_B",
            cancelled("<Bifa_8b132>1</Bifa_8b132>", "", "2026-04-01"),
        ),
        (
            "vat",
            "none",
            "3",
            "inf8_B",
            cancelled("<Bifa_8b133>1</Bifa_8b133>", "", ""),
        ),
        (
            "vat",
            "none",
            "4",
            "inf8_B",
            cancelled("<Bifa_8b134>1</Bifa_8b134>", both, ""),
        ),
        (
            "vat",
            "none",
            "5",
            "inf8_B",
            cancelled("<Bifa_8b135>1</Bifa_8b135>", "", "2026-04-01"),
        ),
        ("cash_vat", "yes", "start", "inf4_B", start.into()),
        ("cash_vat", "no", "exceeded", "inf4_B", exceeded.into()),
        ("cash_vat", "no", "renounced", "inf4_B", renounced.into()),
        (
            "tax",
            "profit",
            "profit",
            "inf1_C",
            "<Bifa_C>1</Bifa_C><Bifa_MP>1</Bifa_MP><Bifa_C1>1</Bifa_C1><Bifa_1c13>1</Bifa_1c13>\
             <d_modif_C1>0</d_modif_C1><d_dizolv_C1>0</d_dizolv_C1><Data_1c11>2026-04-01</Data_1c11>\
             <Data_1c12></Data_1c12><Per_1c13>04</Per_1c13></inf1_C>\
             <inf2_C><Bifa_C2>1</Bifa_C2><Data1_2c></Data1_2c><Data2_2c>2026-03-31</Data2_2c>"
                .into(),
        ),
        (
            "tax",
            "micro",
            "micro",
            "inf1_C",
            "<Bifa_C>1</Bifa_C><Bifa_PM>1</Bifa_PM><Bifa_C1>1</Bifa_C1><Bifa_1c13>1</Bifa_1c13>\
             <d_modif_C1>0</d_modif_C1><d_dizolv_C1>0</d_dizolv_C1><Data_1c11></Data_1c11>\
             <Data_1c12>2026-03-31</Data_1c12><Per_1c13></Per_1c13></inf1_C>\
             <inf2_C><Bifa_C2>1</Bifa_C2><Data1_2c>2026-04-01</Data1_2c><Data2_2c></Data2_2c>"
                .into(),
        ),
    ];
    for (kind, value, reason, section, boxes) in cases {
        let packet = form_of(kind, value, reason);
        let last = if kind == "tax" { "inf2_C" } else { section };
        let whole = format!("<{section}>{boxes}</{last}>");
        assert!(packet.contains(&whole), "{kind} {reason}: {whole} {packet}");
        let sections = packet.matches("<inf").count();
        let expected = if kind == "tax" { 3 } else { 2 };
        assert_eq!(sections, expected, "{kind} {reason}: {packet}");
    }
}

#[test]
fn the_form_of_700_opens_with_gaps_but_not_without_a_reason() {
    let mut ledger = books();
    let id = ledger
        .save_fiscal_change(&user(), None, &change("cash_vat", "yes"), day("2026-04-01"))
        .unwrap();
    let request = Request700 {
        change: id,
        reason: "start".into(),
        ..Request700::default()
    };
    assert!(ledger.declaration_700_xml(&company(), &request).is_err());
    let filled = ledger.form_700(&company(), &request).unwrap();
    assert_eq!(filled.form_name, "D700_98765438_2026_04.pdf");
    assert!(filled.packet.contains(
        "<Data1_4b1201></Data1_4b1201><Data2_4b1201></Data2_4b1201><CifAf_4b1201></CifAf_4b1201>"
    ));
    assert!(filled.packet.contains("<nume1></nume1>"));

    let wrong = Request700 {
        reason: "altul".into(),
        ..request.clone()
    };
    assert!(ledger.form_700(&company(), &wrong).is_err());
    let lost = Request700 {
        change: id + 1,
        ..request
    };
    assert!(ledger.form_700(&company(), &lost).is_err());
}
