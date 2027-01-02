//! The One Stop Shop return from sales in currency of type `X`.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, keep, partner, signed_books};
use common::{day, header, lei, line, user};
use libreconta_core::currency::Rate;
use libreconta_core::declaration::Fields;
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::PartnerKind;

fn sale(ledger: &mut Ledger, customer: i64, currency: &str, date: &str, account: &str) {
    let head = FxHeader {
        header: DocumentHeader {
            kind: "X".into(),
            ..header(Direction::Out, "", customer, date)
        },
        currency: currency.into(),
        rate: None,
        reception_rate: None,
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let id = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    let new = NewFxLine {
        line: NewLine {
            rate: Some("19".parse().unwrap()),
            ..line("1", "100", account)
        },
        ..NewFxLine::default()
    };
    ledger.save_fx_line(&user(), id, None, &new).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
}

#[test]
fn a_quarter_by_country_rate_nature_and_currency_in_eur() {
    let mut ledger = signed_books();
    for on in ["2026-01-09", "2026-02-09", "2026-03-09"] {
        for (currency, rate) in [("EUR", "5.0900"), ("USD", "4.4000")] {
            let rate: Rate = rate.parse().unwrap();
            ledger
                .save_exchange_rate(&user(), currency, day(on), rate)
                .unwrap();
        }
    }
    let german = partner(&mut ledger, PartnerKind::Customer, "HANS", "", "DE");
    assert!(!ledger.vat_offers().unwrap().oss);
    sale(&mut ledger, german, "EUR", "2026-01-10", "707");
    sale(&mut ledger, german, "EUR", "2026-02-10", "707");
    sale(&mut ledger, german, "USD", "2026-03-10", "704");
    let offers = ledger.vat_offers().unwrap();
    assert!(offers.oss && offers.abroad);

    let month = "2026-02".parse().unwrap();
    let data = ledger.declaration_398(month).unwrap();
    assert_eq!((data.from, data.to), (day("2026-01-01"), day("2026-03-31")));
    assert_eq!(data.journal.len(), 3);
    let goods = data.lines.iter().find(|l| !l.service).unwrap();
    assert_eq!(
        (goods.base, goods.vat, goods.base_eur, goods.vat_eur),
        (lei("200"), lei("38"), Some(lei("200")), Some(lei("38")))
    );
    // 19% is the standard rate of Germany; in lei at the rate of each document.
    assert!(goods.standard);
    assert_eq!(
        (goods.base_lei, goods.vat_lei),
        (lei("1018"), lei("193.42"))
    );
    let dollars = data.lines.iter().find(|l| l.currency == "USD").unwrap();
    assert_eq!(dollars.base_eur, None);
    assert!(data.notices.iter().any(|n| n.contains("cursul BCE")));

    let typed: Fields = [
        ("ecb:USD".to_owned(), "1.2500".to_owned()),
        (goods.key.clone(), "1".to_owned()),
        ("e_int".to_owned(), "1".to_owned()),
        ("vat_code".to_owned(), "1235".to_owned()),
    ]
    .into();
    ledger
        .save_declaration_fields(&user(), "398", "2026-03", &typed)
        .unwrap();
    let data = ledger.declaration_398(month).unwrap();
    let dollars = data.lines.iter().find(|l| l.currency == "USD").unwrap();
    assert_eq!(
        (dollars.base_eur, dollars.vat_eur),
        (Some(lei("80")), Some(lei("15.20")))
    );
    assert!(data.lines.iter().any(|l| !l.included));

    // The goods are left out; what is corrected for another state is added to the total.
    let fixes: Fields = [(
        "corrections".to_owned(),
        "IT 2025-12 4.80; DE 2025-09 -0.20".to_owned(),
    )]
    .into();
    ledger
        .save_declaration_fields(&user(), "398", "2026-03", &fixes)
        .unwrap();
    let file = ledger.declaration_398_xml(&company(), month).unwrap();
    keep("d398", &file);
    for part in [
        r#"luna_r="3""#,
        r#"nil_vat_return="0""#,
        r#"e_int="1""#,
        r#"vat_id_no="RO1235""#,
        r#"grand_total_vat_due="19.80""#,
        r#"mscon_state="DE" grand_total="15.20""#,
        r#"due_balance="15.00""#,
        r#"supply_type="2" vat_rate_type="1" vat_rate="19.00" taxable_amount="80.00" vat_amount="15.20""#,
        r#"mscon_state_correction="IT" vat_return_correction_period="12" year="2025" vat_amount_correction="4.80""#,
    ] {
        assert!(file.xml.contains(part), "{part} {}", file.xml);
    }
    let quiet = signed_books()
        .declaration_398_xml(&company(), month)
        .unwrap();
    keep("d398-nil", &quiet);
    assert!(quiet.xml.contains(r#"nil_vat_return="1""#));
    for wrong in ["DE", "DE 2025-11 3", "DE 2025-12 0"] {
        let fixes: Fields = [("corrections".to_owned(), wrong.to_owned())].into();
        ledger
            .save_declaration_fields(&user(), "398", "2026-03", &fixes)
            .unwrap();
        assert!(
            ledger.declaration_398_xml(&company(), month).is_err(),
            "{wrong}"
        );
    }
}

#[test]
fn the_form_of_398_holds_each_supply_and_correction_in_its_row() {
    let mut ledger = signed_books();
    for (currency, rate) in [("EUR", "5.0900"), ("USD", "4.4000")] {
        let rate: Rate = rate.parse().unwrap();
        ledger
            .save_exchange_rate(&user(), currency, day("2026-01-09"), rate)
            .unwrap();
    }
    let mut customer =
        |name: &str, country: &str| partner(&mut ledger, PartnerKind::Customer, name, "", country);
    let german = customer("HANS", "DE");
    let greek = customer("NIKOS", "GR");
    sale(&mut ledger, german, "EUR", "2026-01-10", "707");
    sale(&mut ledger, german, "EUR", "2026-01-10", "704");
    sale(&mut ledger, greek, "USD", "2026-01-10", "707");
    let month = "2026-02".parse().unwrap();

    // Without the ECB rate the sale in dollars would be missing from the form.
    let error = ledger.form_398(&company(), month).unwrap_err();
    assert!(error.to_string().contains("cursul BCE"), "{error}");
    let typed: Fields = [
        ("ecb:USD", "1.2500"),
        (
            "corrections",
            "IT 2025-12 4.80; XI 2025-09 -0.20; GB 2025-03 1",
        ),
        // A wrong code of registration: the file refuses it, the form lets it be corrected.
        ("vat_code", "1236"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .into();
    ledger
        .save_declaration_fields(&user(), "398", "2026-03", &typed)
        .unwrap();
    assert!(ledger.declaration_398_xml(&company(), month).is_err());
    let filled = ledger.form_398(&company(), month).unwrap();
    let packet = &filled.packet;
    assert_eq!(filled.form_name, "D398_98765438_2026_03.pdf");
    assert!(filled.form.url.ends_with("D398_v1.0.11_28042025.pdf"));
    // The state is the number that the list of the form saves, and the rate has no zeros.
    let supply = |kind: u8, state: &str, rate: &str, letter: &str, base: &str, vat: &str| {
        format!(
            "<Row1><type>{kind}</type><statMembru>{state}</statMembru><typeRateVAT>\
             <type>{letter}</type><rateVAT>{rate}</rateVAT></typeRateVAT>\
             <amount>{base}</amount><VAT>{vat}</VAT></Row1>"
        )
    };
    let supplies = [
        supply(2, "276", "19", "S", "100.00", "19.00"),
        supply(1, "276", "19", "S", "100.00", "19.00"),
        supply(1, "300", "19", "R", "80.00", "15.20"),
    ];
    assert!(
        packet.contains(&format!("<Table1>{}</Table1>", supplies.concat())),
        "{packet}"
    );
    let correction = |month: u8, state: &str, vat: &str| {
        format!(
            "<Row1><month>{month}</month><year>2025</year><statMembru>{state}</statMembru>\
             <VAT>{vat}</VAT></Row1>"
        )
    };
    let corrections = [
        correction(3, "826", "1.00"),
        correction(12, "380", "4.80"),
        correction(9, "827", "-0.20"),
    ];
    assert!(
        packet.contains(&format!("<Table1>{}</Table1>", corrections.concat())),
        "{packet}"
    );
    for part in [
        "<an_r>2026</an_r><d_rec>0</d_rec><luna_r>3</luna_r><totalPlata_A>1</totalPlata_A>",
        "<form><type>1</type></form><scheme><type>1</type><e_int>0</e_int></scheme>",
        "<country>RO</country><cif>1236</cif><den>EXEMPLU &amp; FIII SRL</den>",
        "<period>3</period>",
    ] {
        assert!(packet.contains(part), "{part}: {packet}");
    }
    keep(
        "d398-form",
        &libreconta_core::declaration::XmlFile {
            name: filled.packet_name.clone(),
            xml: packet.clone(),
        },
    );

    // A quarter without sales: the other kind of return, and no row.
    let quiet = signed_books().form_398(&company(), month).unwrap().packet;
    assert!(quiet.contains("<form><type>0</type></form>"));
    assert!(quiet.contains("<Table1></Table1>"));
}
