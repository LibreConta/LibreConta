//! Who starts with TVA I, and how the journals split what was paid.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{partner as fiscal_partner, signed_books};
use common::{balance, day, header, lei, sym, user, validated};
use libreconta_core::document::{
    Deductibility, Direction, DocumentFilter, DocumentHeader, NewLine,
};
use libreconta_core::import::{ImportKind, ImportOptions};
use libreconta_core::import_file::read;
use libreconta_core::ledger::Ledger;
use libreconta_core::money::Money;
use libreconta_core::partner::PartnerKind;
use libreconta_core::treasury::NewPayment;

/// Books of a company that applies cash VAT, with a supplier and a customer.
fn cash_company() -> (Ledger, i64, i64) {
    let mut ledger = signed_books();
    let supplier = fiscal_partner(
        &mut ledger,
        PartnerKind::Supplier,
        "FURNIZOR",
        "RO1235",
        "RO",
    );
    let customer = fiscal_partner(&mut ledger, PartnerKind::Customer, "CLIENT", "RO1243", "RO");
    let mut options = ledger.trade_options().unwrap();
    options.cash_vat = true;
    ledger.save_trade_options(&user(), &options).unwrap();
    (ledger, supplier, customer)
}

#[test]
fn a_company_with_cash_vat_starts_its_purchases_with_it() {
    let (mut ledger, from, to) = cash_company();
    let abroad = fiscal_partner(
        &mut ledger,
        PartnerKind::Supplier,
        "LIEFERANT GMBH",
        "DE136695976",
        "DE",
    );
    let on = |partner| {
        ledger
            .partner_defaults(partner, day("2026-03-10"))
            .unwrap()
            .cash_vat
    };
    assert_eq!((on(to), on(from)), (true, true));
    // An acquisition from abroad is not deferred (art. 297 (3)).
    assert!(!on(abroad));
}

#[test]
fn an_imported_invoice_without_the_tag_starts_like_a_typed_one() {
    let (mut ledger, ..) = cash_company();
    let invoice = |number: &str, supplier: &str, buyer: &str, tags: &str| {
        format!(
            "<Factura><Antet><FurnizorCIF>{supplier}</FurnizorCIF><FurnizorNume>F</FurnizorNume>\
             <ClientCIF>{buyer}</ClientCIF><ClientNume>C</ClientNume>\
             <FacturaNumar>{number}</FacturaNumar><FacturaData>05.02.2026</FacturaData>{tags}\
             </Antet><Detalii><Continut><Linie><LinieNrCrt>1</LinieNrCrt>\
             <Descriere>Servicii</Descriere><UM>BUC</UM><Cantitate>1</Cantitate>\
             <Pret>100</Pret><Valoare>100.00</Valoare><ProcTVA>21</ProcTVA><TVA>21.00</TVA>\
             </Linie></Continut></Detalii></Factura>"
        )
    };
    let no = "<FacturaTVAIncasare>Nu</FacturaTVAIncasare>";
    let reverse = "<FacturaTaxareInversa>Da</FacturaTaxareInversa>";
    let file = [
        invoice("S1", "1235", "1243", ""),
        invoice("S2", "1235", "1243", no),
        invoice("P1", "RO1243", "1235", ""),
        // The supplier does not apply the system, the buyer does.
        invoice("P2", "RO1243", "1235", no),
        invoice("P3", "RO1243", "1235", reverse),
    ]
    .concat();
    let file = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><Facturi>{file}</Facturi>");
    let data = read("F_1235.xml", file.as_bytes()).unwrap();
    let options = ImportOptions {
        company_tax_code: "1235".into(),
        ..ImportOptions::default()
    };
    ledger
        .import(&user(), ImportKind::Invoices, "F_1235.xml", &data, &options)
        .unwrap();
    let mut started: Vec<(String, bool)> = [Direction::In, Direction::Out]
        .into_iter()
        .flat_map(|d| ledger.documents(d, &DocumentFilter::default()).unwrap())
        .map(|d| (d.header.number, d.header.cash_vat))
        .collect();
    started.sort();
    let expected = [
        ("P1", true),
        ("P2", true),
        ("P3", false),
        ("S1", true),
        ("S2", false),
    ];
    assert_eq!(started, expected.map(|(n, c)| (n.to_owned(), c)));
}

/// A sale with cash VAT to a customer abroad: goods 1 000 + 210 on 707 and a service
/// 1 000 + 210 on 704. Half is collected, 1 210 lei, and the books move 210 lei to 4427.
#[test]
fn a_collection_of_a_cash_vat_sale_abroad_counts_once() {
    let mut ledger = signed_books();
    let french = fiscal_partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT SARL",
        "FR40303265045",
        "FR",
    );
    let head = DocumentHeader {
        cash_vat: true,
        ..header(Direction::Out, "", french, "2026-03-10")
    };
    let lines = [
        common::line("1", "1000", "707"),
        common::line("1", "1000", "704"),
    ];
    let id = validated(&mut ledger, &head, &lines);
    let half = NewPayment {
        date: day("2026-03-20"),
        account: sym("5121"),
        amount: lei("1210"),
        number: "OP1".into(),
    };
    ledger.pay(&user(), id, &half).unwrap();
    let journal = ledger
        .vat_journal(Direction::Out, day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    let sum = |amount: fn(&libreconta_core::vat::JournalRow) -> Money| -> Money {
        journal.rows.iter().map(amount).sum()
    };
    assert_eq!(sum(|r| r.paid.unwrap().total), lei("1210"));
    assert_eq!(sum(|r| r.paid.unwrap().vat), lei("210"));
    assert_eq!(sum(|r| r.unpaid.unwrap().vat), lei("210"));
    assert_eq!(balance(&ledger, "4427"), "-210.00");
    let filed = ledger
        .vat_return(day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    let row_9 = filed.rows.iter().find(|r| r.row == "9").unwrap().vat;
    assert_eq!(row_9, Some(210));
}

/// The purchase and sales journals, return 300 and the balances of 4426 and 4427 agree for
/// a month with a reverse charge, a half-deductible line, a purchase and a sale with cash
/// VAT paid in part, a receipt and a storno.
#[test]
fn journals_return_300_and_the_vat_accounts_agree() {
    let mut ledger = signed_books();
    let from = fiscal_partner(
        &mut ledger,
        PartnerKind::Supplier,
        "FURNIZOR",
        "RO1235",
        "RO",
    );
    let to = fiscal_partner(&mut ledger, PartnerKind::Customer, "CLIENT", "RO1243", "RO");
    let rated = |value: &str, account: &str, rate: &str| NewLine {
        rate: Some(rate.parse().unwrap()),
        ..common::line("1", value, account)
    };
    let document =
        |ledger: &mut Ledger, direction, kind: &str, cash_vat, number: &str, lines: &[NewLine]| {
            let partner = if direction == Direction::In { from } else { to };
            let head = DocumentHeader {
                kind: kind.into(),
                cash_vat,
                ..header(direction, number, partner, "2026-03-10")
            };
            validated(ledger, &head, lines)
        };
    let half = NewLine {
        deductibility: Deductibility::Half,
        ..rated("200", "6022", "21")
    };
    let (bought, sold) = (Direction::In, Direction::Out);
    let lines = [
        rated("1000.55", "371", "21"),
        rated("100", "628", "11"),
        half,
    ];
    document(&mut ledger, bought, "", false, "M1", &lines);
    let lines = [rated("300", "371", "21")];
    document(&mut ledger, bought, "T", false, "T1", &lines);
    let lines = [rated("333.33", "628", "21")];
    let later = document(&mut ledger, bought, "", true, "TI1", &lines);
    let lines = [rated("50", "6028", "21")];
    document(&mut ledger, bought, "B", false, "BC1", &lines);
    let lines = [rated("4000", "707", "21"), rated("200", "704", "11")];
    document(&mut ledger, sold, "", false, "", &lines);
    let lines = [rated("777.77", "707", "21")];
    let collected = document(&mut ledger, sold, "", true, "", &lines);
    let back = NewLine {
        quantity: "-1".parse().unwrap(),
        ..rated("120", "707", "21")
    };
    document(&mut ledger, sold, "", false, "", &[back]);
    for (id, amount) in [(later, "100"), (collected, "500")] {
        let part = NewPayment {
            date: day("2026-03-25"),
            account: sym("5121"),
            amount: lei(amount),
            number: "OP".into(),
        };
        ledger.pay(&user(), id, &part).unwrap();
    }
    let (from_day, to_day) = (day("2026-03-01"), day("2026-03-31"));
    let mut deducted = Money::ZERO;
    let mut due = Money::ZERO;
    for row in ledger.vat_journal(bought, from_day, to_day).unwrap().rows {
        deducted += row.paid.unwrap_or(row.amounts).vat - row.nondeductible;
        if row.kind == "T" {
            due += row.amounts.vat;
        }
    }
    for row in ledger.vat_journal(sold, from_day, to_day).unwrap().rows {
        due += row.paid.unwrap_or(row.amounts).vat;
    }
    assert_eq!(balance(&ledger, "4426"), deducted.to_string());
    assert_eq!(balance(&ledger, "4427"), format!("-{due}"));
    let filed = ledger.vat_return(from_day, to_day).unwrap();
    let cell = |name: &str| {
        let row = filed.rows.iter().find(|r| r.row == name);
        row.and_then(|r| r.vat).unwrap_or(0)
    };
    // Whole lei, each row rounded on its own.
    assert!((cell("19") * 100 - due.bani()).abs() <= 200);
    assert!((cell("35") * 100 - deducted.bani()).abs() <= 200);
}
