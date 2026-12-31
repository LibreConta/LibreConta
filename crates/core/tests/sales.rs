//! Settlements, delivery notes in currency, negative cash-VAT invoices, the bank statement
//! import, the line import, the printed documents, the partner reports and the order file.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use common::fiscal::{company, keep, partner, signed_books};
use common::*;
use libreconta_core::Error;
use libreconta_core::catalog::{Group, GroupCategory, Item};
use libreconta_core::contract::{Contract, ContractType, Generation, Recurrence};
use libreconta_core::currency::Rate;
use libreconta_core::declaration::Fields;
use libreconta_core::detail_import::DetailOptions;
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::efactura::Extra;
use libreconta_core::fx::{FxHeader, NewFxLine, TariffPosition};
use libreconta_core::fx_treasury::FxPayment;
use libreconta_core::ledger::Ledger;
use libreconta_core::order::{OrderHeader, OrderLineInput};
use libreconta_core::partner::{Agent, DeliveryAddress, Partner, PartnerKind, PartnerStatus};
use libreconta_core::partner_report::{ReportKind, ReportQuery};
use libreconta_core::purchase_tools::FreeVoucher;
use libreconta_core::treasury::Allocation;

const IN: Direction = Direction::In;
const OUT: Direction = Direction::Out;

fn rates(ledger: &mut Ledger) {
    for (date, value) in [
        ("2026-01-02", "5"),
        ("2026-01-30", "5.05"),
        ("2026-02-06", "5.20"),
    ] {
        ledger
            .save_exchange_rate(&user(), "EUR", day(date), value.parse().unwrap())
            .unwrap();
    }
}

fn eur(direction: Direction, kind: &str, number: &str, partner: i64, date: &str) -> FxHeader {
    FxHeader {
        header: DocumentHeader {
            kind: kind.into(),
            ..header(direction, number, partner, date)
        },
        currency: "EUR".into(),
        rate: None,
        reception_rate: None,
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    }
}

fn eur_line(quantity: &str, price: &str, account: &str) -> NewFxLine {
    let mut new = line(quantity, price, account);
    new.rate = Some("0".parse().unwrap());
    NewFxLine {
        line: new,
        ..NewFxLine::default()
    }
}

fn eur_document(ledger: &mut Ledger, head: &FxHeader, lines: &[NewFxLine]) -> i64 {
    let id = ledger.save_fx_document(&user(), None, head).unwrap().id;
    for new in lines {
        ledger.save_fx_line(&user(), id, None, new).unwrap();
    }
    id
}

fn revalue(ledger: &mut Ledger, rate: &str, accounts: &[&str]) {
    let rates = BTreeMap::from([("EUR".to_owned(), rate.parse::<Rate>().unwrap())]);
    let accounts: Vec<_> = accounts.iter().map(|a| sym(a)).collect();
    ledger
        .close_revaluation(&user(), &rates, &accounts)
        .unwrap();
}

#[test]
fn the_table_of_a_validated_revaluation_stays_until_it_is_undone() {
    let mut ledger = books();
    rates(&mut ledger);
    let to = partner(&mut ledger, PartnerKind::Customer, "KUNDE", "", "DE");
    let sold = eur_document(
        &mut ledger,
        &eur(OUT, "", "1", to, "2026-01-05"),
        &[eur_line("1", "100", "704")],
    );
    ledger.validate_documents(&user(), &[sold]).unwrap();
    let month = "2026-01".parse().unwrap();
    assert!(ledger.validated_revaluation(month).unwrap().is_empty());
    revalue(&mut ledger, "5.05", &["4111.00001"]);
    let kept = ledger.validated_revaluation(month).unwrap();
    assert_eq!(kept.len(), 1);
    assert!(kept[0].taken);
    let row = &kept[0].row;
    assert_eq!(row.rate, "5.05".parse::<Rate>().unwrap());
    assert_eq!((row.balance_fx, row.recomputed), (lei("100"), lei("505")));
    assert_eq!(row.balance_lei - row.recomputed, row.difference);
    ledger.undo_revaluation(&user()).unwrap();
    assert!(ledger.validated_revaluation(month).unwrap().is_empty());
}

#[test]
fn a_currency_storno_is_settled_against_its_original_and_leaves_nothing() {
    let mut ledger = books();
    rates(&mut ledger);
    let to = partner(&mut ledger, PartnerKind::Customer, "KUNDE", "", "DE");
    let original = eur_document(
        &mut ledger,
        &eur(OUT, "", "1", to, "2026-01-05"),
        &[eur_line("1", "100", "704")],
    );
    ledger.validate_documents(&user(), &[original]).unwrap();
    // January closes with the debt revalued, so the storno of February uses another rate.
    revalue(&mut ledger, "5.05", &["4111.00001"]);
    let storno = ledger
        .storno_document(&user(), original, day("2026-02-03"))
        .unwrap()
        .id;
    ledger.validate_documents(&user(), &[storno]).unwrap();
    let state = ledger.storno_targets(storno).unwrap();
    assert_eq!(state.currency.as_deref(), Some("EUR"));
    assert_eq!(state.unpaid, lei("-100"));
    assert_eq!(state.targets[0].unpaid, lei("100"));
    let line = Allocation {
        document: original,
        amount: lei("100"),
    };
    ledger.settle_storno(&user(), storno, &[line]).unwrap();
    assert_eq!(ledger.unpaid_fx(original).unwrap(), lei("0"));
    assert_eq!(ledger.unpaid_fx(storno).unwrap(), lei("0"));
    assert_eq!(
        (unpaid(&ledger, original), unpaid(&ledger, storno)),
        ("0.00".into(), "0.00".into())
    );
    // The revaluation gain of January goes back as a loss: nothing stays on the customer.
    assert_eq!(balance(&ledger, "4111.00001"), "0.00");
    assert_eq!(entries(&ledger).last().unwrap(), "6651=4111.00001 5.00");
    // Taking one link back takes the other and the difference too.
    let link = ledger.payments(storno).unwrap()[0].id;
    ledger.devalidate_document(&user(), storno, false).unwrap();
    assert!(
        ledger
            .payments(original)
            .unwrap()
            .iter()
            .all(|p| p.id != link)
    );
    assert_eq!(ledger.unpaid_fx(original).unwrap(), lei("100"));
    assert!(!entries(&ledger).contains(&"6651=4111.00001 5.00".to_owned()));
}

#[test]
fn an_invoice_in_lei_is_collected_from_an_account_in_currency() {
    let mut ledger = books();
    rates(&mut ledger);
    let to = customer(&mut ledger);
    let id = validated(
        &mut ledger,
        &header(OUT, "1", to, "2026-02-09"),
        &[line("1", "1000", "704")],
    );
    let payment = FxPayment {
        date: day("2026-02-10"),
        account: sym("5124"),
        amount: lei("240"),
        currency: Some("EUR".into()),
        rate: None,
        settled: Some(lei("1210")),
        number: "B1".into(),
        differences: true,
        difference_account: None,
    };
    ledger.pay_from_currency(&user(), id, &payment).unwrap();
    assert_eq!(unpaid(&ledger, id), "0.00");
    // 240 EUR at 5.20 are 1248 lei: 38 lei more than the invoice.
    assert_eq!(
        entries(&ledger)[2..],
        ["5124=4111.00001 1210.00", "5124=7651 38.00"]
    );
    let held = ledger
        .currency_balance(&sym("5124"), day("2026-02-28"))
        .unwrap();
    assert_eq!(held, [("EUR".to_owned(), lei("240"))]);
    let entry = ledger.payments(id).unwrap()[0].id;
    assert!(entry > 0);
    let line = ledger
        .entries(day("2026-02-10"), day("2026-02-10"))
        .unwrap()[0]
        .id;
    ledger.delete_cash_line(&user(), line).unwrap();
    assert_eq!(unpaid(&ledger, id), "1210.00");
    assert_eq!(balance(&ledger, "5124"), "0.00");
}

#[test]
fn a_delivery_note_in_currency_is_revalued_and_taken_back_by_its_invoice() {
    let mut ledger = books();
    rates(&mut ledger);
    let from = partner(&mut ledger, PartnerKind::Supplier, "LIEFERANT", "", "DE");
    let note = eur_document(
        &mut ledger,
        &eur(IN, "A", "AV1", from, "2026-01-05"),
        &[eur_line("10", "10", "371")],
    );
    ledger.validate_documents(&user(), &[note]).unwrap();
    assert_eq!(balance(&ledger, "408.00001"), "-500.00");
    revalue(&mut ledger, "5.05", &["408.00001"]);
    assert_eq!(balance(&ledger, "408.00001"), "-505.00");
    assert_eq!(entries(&ledger).last().unwrap(), "6651=408.00001 5.00");

    // Six of the ten pieces are invoiced in February: 6/10 of the revaluation goes back.
    let invoice = eur_document(&mut ledger, &eur(IN, "", "F1", from, "2026-02-09"), &[]);
    let line = ledger.lines(note).unwrap()[0].id;
    let taken = libreconta_core::delivery::Taken {
        note_line: line,
        quantity: "6".parse().unwrap(),
    };
    ledger.take_from_notes(&user(), invoice, &[taken]).unwrap();
    ledger.validate_documents(&user(), &[invoice]).unwrap();
    assert!(
        entries(&ledger).contains(&"408.00001=7651 3.00".to_owned()),
        "{:?}",
        entries(&ledger)
    );
    assert_eq!(balance(&ledger, "408.00001"), "-202.00");
    // Devalidation takes the reversal back with the rest.
    ledger.devalidate_document(&user(), invoice, false).unwrap();
    assert_eq!(balance(&ledger, "408.00001"), "-505.00");
    ledger.validate_documents(&user(), &[invoice]).unwrap();
    assert_eq!(balance(&ledger, "408.00001"), "-202.00");
    // A note that an invoice took lines from keeps its revaluation.
    assert!(ledger.undo_revaluation(&user()).is_err());
}

#[test]
fn a_negative_cash_vat_invoice_is_linked_before_validation() {
    let mut ledger = books();
    let to = customer(&mut ledger);
    let head = DocumentHeader {
        cash_vat: true,
        ..header(OUT, "1", to, "2026-02-05")
    };
    let sale = validated(&mut ledger, &head, &[line("1", "100", "704")]);
    let back = DocumentHeader {
        cash_vat: true,
        ..header(OUT, "2", to, "2026-02-10")
    };
    let storno = draft(&mut ledger, &back, &[line("-1", "100", "704")]);
    let refused = ledger.validate_documents(&user(), &[storno]).unwrap_err();
    assert!(
        refused.to_string().contains("Reglare stornare"),
        "{refused}"
    );
    let too_much = Allocation {
        document: sale,
        amount: lei("122"),
    };
    assert!(ledger.link_storno(&user(), storno, &[too_much]).is_err());
    let link = Allocation {
        document: sale,
        amount: lei("121"),
    };
    ledger.link_storno(&user(), storno, &[link]).unwrap();
    ledger.validate_documents(&user(), &[storno]).unwrap();
    assert_eq!(
        (unpaid(&ledger, sale), unpaid(&ledger, storno)),
        ("0.00".into(), "0.00".into())
    );
    // The VAT of both became due and cancels out.
    assert_eq!(balance(&ledger, "4428.TI"), "0.00");
    assert_eq!(balance(&ledger, "4427"), "0.00");
    ledger.devalidate_document(&user(), storno, false).unwrap();
    assert_eq!(unpaid(&ledger, sale), "121.00");
}

const MT940: &str = "{1:F01BANKRO22AXXX}{4:
:20:EXTRAS1
:25:RO49AAAA1B31007593840000
:28C:00001/001
:60F:C260201RON1000,00
:61:2602100210CN121,00NTRFREF-77//BANK1
:86:Incasare factura 101 CLIENT SRL RO12ABCD0000000000000001
:61:260211D250,00NCHGNONREF//BANK2
:86:Comision administrare cont
:61:260212D363,00NTRFOP9
:86:?00Plata?20Factura FF22?32FURNIZOR SA?31RO98BBBB1B31007593840000
:62F:C260212RON508,00
-}";

const CAMT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns="urn:iso:std:iso:20022:tech:xsd:camt.053.001.08"><BkToCstmrStmt><Stmt>
<Acct><Id><IBAN>RO49AAAA1B31007593840000</IBAN></Id><Ccy>RON</Ccy></Acct>
<Bal><Tp><CdOrPrtry><Cd>OPBD</Cd></CdOrPrtry></Tp><Amt Ccy="RON">1000.00</Amt><CdtDbtInd>CRDT</CdtDbtInd></Bal>
<Ntry><Amt Ccy="RON">121.00</Amt><CdtDbtInd>CRDT</CdtDbtInd><Sts><Cd>BOOK</Cd></Sts>
<BookgDt><Dt>2026-02-10</Dt></BookgDt><AcctSvcrRef>REF-77</AcctSvcrRef><NtryDtls><TxDtls>
<RltdPties><Dbtr><Pty><Nm>CLIENT SRL</Nm></Pty></Dbtr><DbtrAcct><Id><IBAN>RO12ABCD0000000000000001</IBAN></Id></DbtrAcct></RltdPties>
<RmtInf><Ustrd>factura 101</Ustrd></RmtInf></TxDtls></NtryDtls></Ntry>
<Ntry><Amt Ccy="RON">9.00</Amt><CdtDbtInd>DBIT</CdtDbtInd><Sts><Cd>PDNG</Cd></Sts><BookgDt><Dt>2026-02-10</Dt></BookgDt></Ntry>
</Stmt></BkToCstmrStmt></Document>"#;

fn trade() -> (Ledger, i64, i64) {
    let mut ledger = books();
    let to = partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT SRL",
        "RO1243",
        "RO",
    );
    let from = partner(
        &mut ledger,
        PartnerKind::Supplier,
        "FURNIZOR SA",
        "RO1235",
        "RO",
    );
    let sale = validated(
        &mut ledger,
        &header(OUT, "101", to, "2026-02-02"),
        &[line("1", "100", "704")],
    );
    let purchase = validated(
        &mut ledger,
        &header(IN, "FF22", from, "2026-02-03"),
        &[line("1", "300", "628")],
    );
    (ledger, sale, purchase)
}

#[test]
fn a_bank_statement_is_matched_and_recorded_at_once() {
    let (mut ledger, sale, purchase) = trade();
    let account = sym("5121");
    let none = BTreeMap::new();
    let found = ledger
        .preview_statement(&account, "extras.sta", MT940.as_bytes(), &none)
        .unwrap();
    assert_eq!(found.file.format, "MT940");
    assert_eq!(found.file.opening, Some(lei("1000")));
    assert_eq!(found.file.closing, Some(lei("508")));
    let seen: Vec<String> = found
        .proposals
        .iter()
        .map(|p| {
            format!(
                "{} {} {} {} {}",
                p.transaction.amount,
                p.transaction.incoming,
                p.account,
                p.documents
                    .iter()
                    .map(|d| format!("{}:{}", d.number, d.amount))
                    .collect::<String>(),
                p.transaction.reference
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            "121.00 true 4111.00001 101:121.00 REF-77",
            "250.00 false 627  BANK2",
            "363.00 false 401.00001 FF22:363.00 OP9",
        ]
    );
    let lines: Vec<_> = found
        .proposals
        .iter()
        .map(|p| libreconta_core::bank_import::Posted {
            date: p.transaction.date,
            amount: p.transaction.amount,
            incoming: p.transaction.incoming,
            account: p.account.clone(),
            partner: p.partner.as_ref().map(|x| x.id),
            number: p.transaction.reference.clone(),
            explanation: String::new(),
            settle: p
                .documents
                .iter()
                .map(|d| Allocation {
                    document: d.document,
                    amount: d.amount,
                })
                .collect(),
        })
        .collect();
    // One bad line records nothing.
    let mut bad = lines.clone();
    bad[2].settle[0].amount = lei("999");
    assert!(ledger.post_statement(&user(), &account, "", &bad).is_err());
    assert_eq!(unpaid(&ledger, sale), "121.00");
    assert_eq!(
        ledger
            .post_statement(&user(), &account, "", &lines)
            .unwrap(),
        3
    );
    assert_eq!(
        (unpaid(&ledger, sale), unpaid(&ledger, purchase)),
        ("0.00".into(), "0.00".into())
    );
    assert_eq!(balance(&ledger, "5121"), "-492.00");

    let again = ledger
        .preview_statement(&account, "x.xml", CAMT.as_bytes(), &none)
        .unwrap();
    assert_eq!(again.file.format, "camt.053");
    // The pending entry is not money yet; the booked one is recorded already.
    assert_eq!(again.proposals.len(), 1);
    assert!(again.proposals[0].recorded);
    assert_eq!(
        again.proposals[0].transaction.iban,
        "RO12ABCD0000000000000001"
    );
    assert!(
        ledger
            .preview_statement(&sym("5124"), "x.xml", CAMT.as_bytes(), &none)
            .is_err(),
        "a statement in lei does not go to an account in currency"
    );
}

#[test]
fn a_table_file_is_mapped_by_its_columns() {
    let (ledger, _, _) = trade();
    let account = sym("5121");
    let csv =
        b"Data;Suma ramburs;Destinatar;AWB\n12.02.2026;121,00;CLIENT SRL;AWB1\n;121,00;Total;\n";
    let found = ledger
        .preview_statement(&account, "curier.csv", csv, &BTreeMap::new())
        .unwrap();
    assert_eq!(found.file.mapping["amount"], "Suma ramburs");
    assert_eq!(found.proposals.len(), 1);
    assert_eq!(found.proposals[0].documents[0].number, "101");
    let unknown = b"a;b\n1;2\n";
    let asked = ledger
        .preview_statement(&account, "x.csv", unknown, &BTreeMap::new())
        .unwrap();
    assert!(asked.proposals.is_empty() && asked.file.columns == ["a", "b"]);
    let chosen = BTreeMap::from([
        ("date".to_owned(), "a".to_owned()),
        ("amount".to_owned(), "b".to_owned()),
    ]);
    let bad = ledger.preview_statement(&account, "x.csv", unknown, &chosen);
    assert!(matches!(bad, Err(Error::Invalid(_))), "1 is not a date");
}

#[test]
fn lines_come_from_a_file_with_the_customs_amounts() {
    let mut ledger = books();
    rates(&mut ledger);
    let from = partner(&mut ledger, PartnerKind::Supplier, "CHINA LTD", "", "CN");
    let id = eur_document(&mut ledger, &eur(IN, "", "F1", from, "2026-02-09"), &[]);
    let csv = "Denumire;Cantitate;Pret unitar;Cota TVA;Cont;Taxe vamale;Comision;Transport\n\
               SURUB;10;1,50;21;371;12,00;3,00;5,00\n";
    // An article of the same name does not bind a row without a code, as in the reference program.
    let article = Item {
        name: "SURUB".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        ..Item::default()
    };
    ledger.save_item(&user(), None, &article).unwrap();
    let options = DetailOptions::default();
    let seen = ledger
        .import_lines(&user(), id, "dvi.csv", csv.as_bytes(), &options, true)
        .unwrap();
    assert_eq!((seen.lines, seen.matched), (1, 0));
    assert!(
        ledger.lines(id).unwrap().is_empty(),
        "a preview adds nothing"
    );
    ledger
        .import_lines(&user(), id, "dvi.csv", csv.as_bytes(), &options, false)
        .unwrap();
    let (_, lines) = ledger.fx_document(id).unwrap();
    let fx = &lines[0].fx;
    assert_eq!(
        (fx.value, fx.duty, fx.commission, fx.transport),
        (lei("15"), lei("12"), lei("3"), lei("5"))
    );
    // 15 EUR at 5.20 are 78 lei; the VAT base adds the customs amounts and the transport.
    assert_eq!(fx.vat_base, lei("98"));
    assert_eq!(lines[0].line.vat, lei("20.58"));
    // A bad row adds none of the file.
    let bad = "Denumire;Cantitate;Pret\nA;1;2\nB;x;2\n";
    let options = DetailOptions {
        account: Some("371".into()),
        ..DetailOptions::default()
    };
    let refused = ledger.import_lines(&user(), id, "a.csv", bad.as_bytes(), &options, false);
    assert!(refused.unwrap_err().to_string().contains("Rândul 3"));
    assert_eq!(ledger.lines(id).unwrap().len(), 1);
}

#[test]
fn the_printed_invoice_names_what_the_law_asks() {
    let mut ledger = books();
    let to = partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT SRL",
        "RO1243",
        "RO",
    );
    let head = DocumentHeader {
        cash_vat: true,
        document_date: Some(day("2026-01-30")),
        ..header(OUT, "101", to, "2026-02-02")
    };
    let sale = validated(&mut ledger, &head, &[line("2", "50", "704")]);
    let printed = ledger.print_invoice(&company(), sale).unwrap();
    assert_eq!(printed.title, "Factură");
    assert_eq!(
        printed.date,
        day("2026-01-30"),
        "the date of the real invoice"
    );
    assert_eq!(printed.supplier.tax_code, "RO98765438");
    assert_eq!(printed.customer.tax_code, "RO1243");
    assert_eq!(printed.mentions, ["TVA la încasare"]);
    assert_eq!(
        (printed.value, printed.vat_total, printed.total),
        (lei("100"), lei("21"), lei("121"))
    );

    let reverse = DocumentHeader {
        kind: "T".into(),
        ..header(OUT, "102", to, "2026-02-03")
    };
    let sale = validated(&mut ledger, &reverse, &[line("1", "100", "704")]);
    assert_eq!(
        ledger.print_invoice(&company(), sale).unwrap().mentions,
        ["Taxare inversă"]
    );

    // An invoice written for a supplier swaps the sides and says so.
    let from = supplier(&mut ledger);
    let own = DocumentHeader {
        kind: "L".into(),
        ..header(IN, "A1", from, "2026-02-03")
    };
    let id = validated(&mut ledger, &own, &[line("1", "100", "628")]);
    let printed = ledger.print_invoice(&company(), id).unwrap();
    assert_eq!(printed.supplier.name, "FURNIZOR");
    assert_eq!(printed.customer.name, company().name);
    assert!(printed.mentions.contains(&"Autofactură".to_owned()));
    let purchase = validated(
        &mut ledger,
        &header(IN, "X", from, "2026-02-03"),
        &[line("1", "1", "628")],
    );
    assert!(ledger.print_invoice(&company(), purchase).is_err());
}

/// Cod fiscal art. 319 (20) o) and l): the kind of goods of the margin scheme and the reason of
/// the exemption are the company's choice.
#[test]
fn the_mentions_follow_what_the_company_sells() {
    let mut ledger = books();
    let at_home = customer(&mut ledger);
    let head = DocumentHeader {
        kind: "H".into(),
        ..header(OUT, "201", at_home, "2026-02-02")
    };
    let sale = validated(&mut ledger, &head, &[line("1", "50", "707")]);
    let mentions = |ledger: &Ledger| ledger.print_invoice(&company(), sale).unwrap().mentions;
    for (goods, text) in [
        ("", "Regimul marjei - bunuri second-hand"),
        ("art", "Regimul marjei - opere de artă"),
        (
            "antiques",
            "Regimul marjei - obiecte de colecție și antichități",
        ),
    ] {
        let settings = libreconta_core::printing::PrintSettings {
            margin_goods: goods.into(),
            ..ledger.print_settings().unwrap()
        };
        ledger.save_print_settings(&user(), &settings).unwrap();
        assert_eq!(mentions(&ledger), [text]);
    }
}

#[test]
fn statement_reports_and_the_correction_of_unpaid_amounts() {
    let (mut ledger, sale, _) = trade();
    ledger
        .pay(&user(), sale, &payment("2026-02-10", "5121", "21"))
        .unwrap();
    let report = |ledger: &Ledger, kind| {
        let query = ReportQuery {
            kind,
            from: day("2026-02-01"),
            to: day("2026-02-28"),
            partner: None,
            currency: None,
        };
        ledger.partner_report(&company(), OUT, &query).unwrap()
    };
    let unpaid_ = report(&ledger, ReportKind::Unpaid);
    assert_eq!(unpaid_.partners[0].open, lei("100"));
    assert_eq!(unpaid_.partners[0].words, "o sută de lei");
    // Each invoice has what stood open before the period, what was invoiced and paid in it.
    let row = &unpaid_.partners[0].rows[0];
    assert_eq!(
        (row.initial, row.invoiced, row.paid, row.open),
        (lei("0"), lei("121"), lei("21"), lei("100"))
    );
    assert_eq!(
        unpaid_.partners[0].balance,
        Some(lei(&balance(&ledger, "4111.00001")))
    );
    let payments = report(&ledger, ReportKind::Payments);
    let row = &payments.partners[0].rows[0];
    assert_eq!(
        (row.total, row.links[0].number.as_str()),
        (lei("21"), "101")
    );
    let money = |a: &Option<_>| a.as_ref().map(ToString::to_string);
    assert_eq!(money(&row.account).as_deref(), Some("5121"));
    assert_eq!(money(&row.links[0].account).as_deref(), Some("4111.00001"));
    assert_eq!(
        (row.links[0].total, row.links[0].amount),
        (lei("121"), lei("21"))
    );
    let line = ledger
        .entries(day("2026-02-10"), day("2026-02-10"))
        .unwrap()[0]
        .id;
    let paper = ledger.cash_paper(&company(), line).unwrap();
    assert_eq!(paper.words, "douăzeci și unu de lei");
    assert_eq!(paper.partner.unwrap().name, "CLIENT SRL");
    assert!(paper.incoming);

    // The links go and the books stay.
    assert_eq!(ledger.unlink_entry(&user(), line).unwrap(), 1);
    assert_eq!(unpaid(&ledger, sale), "121.00");
    // What is unpaid can be corrected, inside what the invoice is owed.
    assert!(ledger.set_unpaid(&user(), sale, lei("122")).is_err());
    ledger.set_unpaid(&user(), sale, lei("1")).unwrap();
    assert_eq!(unpaid(&ledger, sale), "1.00");
    assert_eq!(balance(&ledger, "4111.00001"), "100.00");
    // A correction moved no money: the statement counts it in what is left to pay today, and
    // not among the collections.
    let totals = ledger
        .statement_totals(OUT, day("2026-02-01"), day("2026-02-28"), None)
        .unwrap();
    assert_eq!((totals[0].paid, totals[0].today), (lei("0"), lei("1")));
    let paid = report(&ledger, ReportKind::Invoices);
    let row = &paid.partners[0].rows[0];
    assert_eq!(
        (row.paid, row.open, row.links.len()),
        (lei("0"), lei("1"), 0)
    );
    ledger.set_unpaid(&user(), sale, lei("50")).unwrap();
    assert_eq!(unpaid(&ledger, sale), "50.00");
    ledger.devalidate_document(&user(), sale, true).unwrap();
    assert!(ledger.payments(sale).unwrap().is_empty());
}

#[test]
fn late_and_cancelled_invoices_go_to_their_places_in_the_returns() {
    let mut ledger = signed_books();
    let to = partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT UNU",
        "RO1243",
        "RO",
    );
    let own = partner(
        &mut ledger,
        PartnerKind::Customer,
        "NOI",
        "RO98765438",
        "RO",
    );
    let from = partner(
        &mut ledger,
        PartnerKind::Supplier,
        "FURNIZOR UNU",
        "RO1235",
        "RO",
    );
    let late = DocumentHeader {
        document_date: Some(day("2026-02-20")),
        ..header(IN, "F9", from, "2026-03-05")
    };
    validated(&mut ledger, &late, &[line("1", "100", "628")]);
    validated(
        &mut ledger,
        &header(OUT, "1", to, "2026-03-06"),
        &[line("1", "200", "704")],
    );
    let late = DocumentHeader {
        document_date: Some(day("2026-02-21")),
        ..header(OUT, "2", to, "2026-03-06")
    };
    validated(&mut ledger, &late, &[line("1", "300", "704")]);
    // Number 3 is never validated, number 4 is a self-invoice.
    draft(
        &mut ledger,
        &header(OUT, "3", to, "2026-03-07"),
        &[line("1", "1", "704")],
    );
    validated(
        &mut ledger,
        &header(OUT, "4", own, "2026-03-08"),
        &[line("1", "50", "704")],
    );
    let cells = ledger
        .vat_return(day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    let row = |name: &str| {
        cells
            .rows
            .iter()
            .find(|r| r.row == name)
            .map(|r| (r.base, r.vat))
    };
    assert_eq!(row("16"), Some((Some(300), Some(63))));
    assert_eq!(row("33"), Some((Some(100), Some(21))));
    assert_eq!(row("9"), Some((Some(250), Some(53))));
    assert_eq!(row("24"), None);

    let receipts = DocumentHeader {
        kind: "B".into(),
        ..header(OUT, "5", to, "2026-03-09")
    };
    let id = draft(&mut ledger, &receipts, &[line("1", "10", "704")]);
    ledger.save_document_extra(&user(), id, 7, None).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    let mut fields = Fields::new();
    fields.insert("registers".into(), "1".into());
    let month = "2026-03".parse().unwrap();
    ledger
        .save_declaration_fields(&user(), "394", "2026-03", &fields)
        .unwrap();
    // A related party is named in the return.
    let mut related = ledger
        .partners(PartnerKind::Customer)
        .unwrap()
        .into_iter()
        .find(|p| p.id == to)
        .unwrap();
    related.status = PartnerStatus::Affiliate;
    ledger
        .save_partner(&user(), PartnerKind::Customer, Some(to), &related)
        .unwrap();
    let file = ledger.declaration_394_xml(&company(), month).unwrap();
    keep("d394-cancelled", &file);
    let xml = file.xml;
    assert!(
        xml.contains("<facturi tip_factura=\"2\" nr=\"3\"/>"),
        "{xml}"
    );
    assert!(xml.contains("<facturi tip_factura=\"3\" nr=\"4\""), "{xml}");
    assert!(xml.contains("nr_BF_i1=\"7\""), "{xml}");
    assert!(xml.contains("prsAfiliat=\"1\""), "{xml}");
    assert!(!xml.contains("denP=\"NOI\""), "{xml}");
}

#[test]
fn an_order_file_becomes_the_opposite_order() {
    let mut buyer = books();
    let from = partner(
        &mut buyer,
        PartnerKind::Supplier,
        "FURNIZOR",
        "RO1235",
        "RO",
    );
    let head = OrderHeader {
        direction: IN,
        number: "7".into(),
        date: day("2026-03-01"),
        delivery: Some(day("2026-03-10")),
        closed: None,
        partner: from,
        currency: String::new(),
        notes: "Urgent".into(),
    };
    let order = buyer.save_order(&user(), None, &head).unwrap();
    let wanted = OrderLineInput {
        name: "Șurub <M6> & piuliță".into(),
        unit: "BUC".into(),
        quantity: "100".parse().unwrap(),
        price: "0.25".parse().unwrap(),
        ..OrderLineInput::default()
    };
    buyer
        .save_order_line(&user(), order, None, &wanted)
        .unwrap();
    let ordering = libreconta_core::company::Company {
        name: "CUMPĂRĂTOR SRL".into(),
        tax_code: "1243".into(),
        ..company()
    };
    let xml = buyer
        .order_xml(&ordering, order, day("2026-03-02"))
        .unwrap();

    let mut seller = books();
    let receiving = libreconta_core::company::Company {
        tax_code: "1235".into(),
        ..company()
    };
    let id = seller
        .import_order_xml(&user(), &receiving, xml.as_bytes())
        .unwrap();
    let view = seller.order(id, day("2026-03-02")).unwrap();
    assert_eq!(view.order.header.direction, OUT);
    assert_eq!(view.order.partner_name, "CUMPĂRĂTOR SRL");
    assert_eq!(view.lines[0].input.name, "Șurub <M6> & piuliță");
    assert_eq!(view.order.value, lei("25"));
    let broken = xml.replace(
        "<Cantitate>100.000</Cantitate>",
        "<Cantitate>-1</Cantitate>",
    );
    assert!(
        seller
            .import_order_xml(&user(), &receiving, broken.as_bytes())
            .is_err()
    );
    assert_eq!(
        seller
            .orders(&Default::default(), day("2026-03-02"))
            .unwrap()
            .len(),
        1,
        "a refused file leaves no half order"
    );
}

#[test]
fn a_location_number_of_a_delivery_address_goes_into_the_e_invoice() {
    let mut ledger = books();
    // 5940000000820 has a correct check digit, 5940000000829 does not.
    for (code, wanted) in [("5940000000820", true), ("5940000000829", false)] {
        let to = Partner {
            name: format!("CLIENT {code}"),
            tax_code: "RO1243".into(),
            country: "RO".into(),
            county: "CJ".into(),
            city: "Cluj-Napoca".into(),
            address: "Str. B 2".into(),
            addresses: vec![DeliveryAddress {
                code: code.into(),
                address: "Depozit, Str. Gării 5".into(),
                ..DeliveryAddress::default()
            }],
            ..Partner::default()
        };
        let to = ledger
            .save_partner(&user(), PartnerKind::Customer, None, &to)
            .unwrap()
            .id;
        let mut goods = line("1", "100", "707");
        goods.unit = "BUC".into();
        let sale = validated(&mut ledger, &header(OUT, "", to, "2026-03-10"), &[goods]);
        let extra: Extra = [
            ("delivery_address", "Depozit, Str. Gării 5"),
            ("delivery_city", "Cluj-Napoca"),
            ("delivery_county", "CJ"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        ledger.save_efactura_extra(&user(), sale, &extra).unwrap();
        let file = ledger.efactura_generate(&user(), &company(), sale).unwrap();
        let (_, xml) = ledger.efactura_file(file.id).unwrap();
        if wanted {
            dump("efactura-gln.xml", xml.as_bytes());
        }
        assert_eq!(
            xml.contains(&format!("<cbc:ID schemeID=\"0088\">{code}</cbc:ID>")),
            wanted,
            "{xml}"
        );
    }
}

#[test]
fn free_lines_are_consumed_whole_and_go_with_the_purchase() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let id = validated(
        &mut ledger,
        &header(IN, "F1", from, "2026-02-05"),
        &[
            line("2", "50", "303"),
            line("1", "30", "3028"),
            line("1", "10", "628"),
        ],
    );
    assert_eq!(ledger.free_consumption(id, false).unwrap().len(), 1);
    let materials = FreeVoucher::default();
    let objects = FreeVoucher {
        use_of_objects: true,
        ..FreeVoucher::default()
    };
    ledger
        .book_free_consumption(&user(), id, &materials)
        .unwrap();
    ledger.book_free_consumption(&user(), id, &objects).unwrap();
    assert!(ledger.book_free_consumption(&user(), id, &objects).is_err());
    let booked = entries(&ledger);
    for wanted in ["6028=3028 30.00", "603=303 100.00", "8035=999 100.00"] {
        assert!(booked.contains(&wanted.to_owned()), "{wanted}: {booked:?}");
    }
    ledger.devalidate_document(&user(), id, false).unwrap();
    assert!(entries(&ledger).is_empty());
}

#[test]
fn the_vat_of_a_tariff_position_replaces_the_computed_one() {
    let mut ledger = books();
    rates(&mut ledger);
    let from = partner(&mut ledger, PartnerKind::Supplier, "CHINA", "", "CN");
    let id = eur_document(&mut ledger, &eur(IN, "", "I1", from, "2026-02-09"), &[]);
    let position = TariffPosition {
        code: "8471".into(),
        vat: lei("25"),
        ..TariffPosition::default()
    };
    ledger
        .save_tariff_position(&user(), id, None, &position)
        .unwrap();
    let tariff = ledger.tariff_positions(id).unwrap()[0].id;
    let mut new = eur_line("10", "2", "371");
    new.line.rate = Some("21".parse().unwrap());
    new.tariff = Some(tariff);
    for _ in 0..2 {
        ledger.save_fx_line(&user(), id, None, &new).unwrap();
    }
    let vat: Vec<String> = ledger
        .lines(id)
        .unwrap()
        .iter()
        .map(|l| l.vat.to_string())
        .collect();
    assert_eq!(vat, ["12.50", "12.50"]);
    // A change of the rate keeps the VAT of the declaration.
    let mut changed = eur(IN, "", "I1", from, "2026-02-09");
    changed.rate = Some("5.5".parse().unwrap());
    ledger
        .save_fx_document(&user(), Some(id), &changed)
        .unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(balance(&ledger, "4426"), "25.00");
}

#[test]
fn an_agent_prints_with_an_identity_card_and_type_y_has_its_own_journal_line() {
    let mut ledger = books();
    let to = partner(&mut ledger, PartnerKind::Customer, "KUNDE", "", "DE");
    let agent = |ledger: &mut Ledger, name: &str, number: &str| {
        let agent = Agent {
            name: name.into(),
            id_series: "CJ".into(),
            id_number: number.into(),
            ..Agent::default()
        };
        ledger.save_agent(&user(), None, &agent).unwrap().id
    };
    let without = agent(&mut ledger, "FĂRĂ CARTE", "");
    let with = agent(&mut ledger, "CU CARTE", "123456");
    let mut printed = |number: &str, agent: i64| {
        let head = DocumentHeader {
            kind: "Y".into(),
            agent: Some(agent),
            ..header(OUT, number, to, "2026-03-10")
        };
        let mut new = line("1", "100", "704");
        new.rate = Some("0".parse().unwrap());
        // Type Y belongs to the documents in currency.
        let id = eur_document_of(&mut ledger, head, new);
        let persons = ledger.print_invoice(&company(), id).unwrap().persons;
        persons.iter().map(|p| p.name.clone()).collect::<Vec<_>>()
    };
    assert!(printed("1", without).is_empty());
    assert_eq!(printed("2", with), ["CU CARTE"]);
    let journal = ledger
        .vat_journal(OUT, day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    assert!(journal.rows.iter().all(|r| r.reference == "12-Y"));
    assert_eq!(journal.rows.len(), 2);
}

/// A validated sale in currency with one line.
fn eur_document_of(ledger: &mut Ledger, head: DocumentHeader, new: NewLine) -> i64 {
    ledger
        .save_exchange_rate(&user(), "EUR", day("2026-03-09"), "5".parse().unwrap())
        .unwrap();
    let head = FxHeader {
        header: head,
        currency: "EUR".into(),
        rate: None,
        reception_rate: None,
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let id = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    let new = NewFxLine {
        line: new,
        ..NewFxLine::default()
    };
    ledger.save_fx_line(&user(), id, None, &new).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    id
}

#[test]
fn the_meter_index_starts_where_the_last_invoice_ended() {
    let mut ledger = books();
    let to = customer(&mut ledger);
    let kind = ContractType {
        id: 0,
        name: "Energie".into(),
        recurrence: Recurrence::Index,
        currency: String::new(),
        unlimited: false,
        penalty: Default::default(),
        penalty_net: false,
        due_days: 0,
        income_account: sym("704"),
        penalty_account: None,
        advance_account: None,
        rate_text: String::new(),
        activity: None,
        unit: "KWH".into(),
        price: "1".parse().unwrap(),
        vat: Some("21".parse().unwrap()),
    };
    let kind = ledger.save_contract_type(&user(), None, &kind).unwrap();
    let contract = Contract {
        id: 0,
        contract_type: kind,
        number: "E1".into(),
        partner: to,
        advance: lei("0"),
        value: lei("0"),
        installments: 2,
        amount: lei("0"),
        start: day("2026-01-05"),
        closed: false,
        notes: String::new(),
        lines: Vec::new(),
    };
    let today = day("2026-02-28");
    ledger
        .save_contract(&user(), None, &contract, today)
        .unwrap();
    let month = "2026-02".parse().unwrap();
    let due = ledger.due_installments(&user(), month, today).unwrap();
    assert_eq!(due[0].previous_index, None);
    let first = Generation {
        installment: due[0].id,
        date: None,
        due: None,
        previous_index: Some("100".parse().unwrap()),
        current_index: Some("150".parse().unwrap()),
        rate: None,
    };
    ledger
        .invoice_installments(&user(), &[first], today)
        .unwrap();
    let due = ledger.due_installments(&user(), month, today).unwrap();
    let next = due.iter().find(|i| i.document.is_none()).unwrap();
    assert_eq!(next.previous_index, Some("150".parse().unwrap()));
}

#[test]
fn a_line_file_names_the_activity_of_its_lines() {
    let mut ledger = books();
    let activity = Group {
        code: "A1".into(),
        name: "Magazin".into(),
        ..Group::default()
    };
    let activity = ledger
        .save_group(&user(), GroupCategory::Activities, None, &activity)
        .unwrap()
        .id;
    let from = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR", "", "RO");
    let head = header(Direction::In, "F1", from, "2026-02-09");
    let id = draft(&mut ledger, &head, &[]);
    let options = DetailOptions {
        account: Some("371".into()),
        ..DetailOptions::default()
    };
    let csv = b"Denumire;Cantitate;Pret;Activitate\nSURUB;10;1;magazin\n";
    ledger
        .import_lines(&user(), id, "a.csv", csv, &options, false)
        .unwrap();
    let line = ledger.lines(id).unwrap()[0].id;
    assert_eq!(ledger.line_activities(id).unwrap()[&line], activity);
    let unknown = b"Denumire;Cantitate;Pret;Activitate\nSURUB;10;1;depozit\n";
    let refused = ledger.import_lines(&user(), id, "a.csv", unknown, &options, false);
    assert!(refused.is_err());
}
