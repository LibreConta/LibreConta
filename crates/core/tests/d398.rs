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
