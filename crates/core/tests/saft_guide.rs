//! SAF-T by ANAF's guide of D406 and its list of codes of 16.02.2026: the analytic accounts,
//! the place of the tax codes, a storno, the payments, the representative and the
//! declarations of non-residents. The files go to ANAF's validator with `FISCAL_XML_DIR`.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use common::{books, day, draft, dump, header, lei, line, payment, post, sym, user, validated};
use libreconta_core::asset::{Asset, Method};
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::saft::{Declaration, SaftCompany, SaftData, SaftRequest};

const IN: Direction = Direction::In;
const OUT: Direction = Direction::Out;

fn company() -> SaftCompany {
    SaftCompany {
        name: "FIRMA SRL".into(),
        tax_code: "RO1235".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. Memorandumului 1".into(),
        iban: String::new(),
    }
}

fn request(declaration: Declaration, month: &str) -> SaftRequest {
    SaftRequest {
        declaration,
        month: month.parse().unwrap(),
        test: true,
        vat_status: String::new(),
    }
}

fn contact(ledger: &mut Ledger) {
    let fields: BTreeMap<String, String> = [
        ("last_name", "Popescu"),
        ("first_name", "Ion"),
        ("phone", "0264000000"),
        ("email", "office@exemplu.ro"),
        ("site", "https://exemplu.ro"),
    ]
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .into();
    ledger
        .save_declaration_fields(&user(), "saft", "", &fields)
        .unwrap();
}

fn partner(ledger: &mut Ledger, kind: PartnerKind, name: &str, code: &str) -> i64 {
    let partner = Partner {
        name: name.into(),
        tax_code: code.into(),
        country: "RO".into(),
        city: "Cluj-Napoca".into(),
        county: "CJ".into(),
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), kind, None, &partner)
        .unwrap()
        .id
}

/// A company with a supplier and a customer that have valid codes.
fn trading() -> (Ledger, i64, i64) {
    let mut ledger = books();
    contact(&mut ledger);
    let from = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR SRL", "RO1243");
    let to = partner(&mut ledger, PartnerKind::Customer, "CLIENT SRL", "RO1260");
    (ledger, from, to)
}

fn preview(ledger: &Ledger, declaration: Declaration) -> SaftData {
    ledger
        .saft_preview(&company(), &request(declaration, "2026-03"))
        .unwrap()
}

fn written(ledger: &Ledger, declaration: Declaration, name: &str) -> String {
    let mut bytes = Vec::new();
    ledger
        .saft_file(&company(), &request(declaration, "2026-03"))
        .unwrap()
        .write(&mut bytes)
        .unwrap();
    dump(name, &bytes);
    String::from_utf8(bytes).unwrap()
}

/// The part of a file between the tags of an element, with one space between the parts.
fn section<'a>(xml: &'a str, name: &str) -> &'a str {
    let start = xml.find(&format!("<{name}>")).unwrap();
    let end = xml.find(&format!("</{name}>")).unwrap();
    &xml[start..end]
}

fn values<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name}>");
    xml.split(open.as_str())
        .skip(1)
        .map(|rest| rest.split('<').next().unwrap())
        .collect()
}

/// `Plan de conturi` shows every account with its turnovers, as the reference program; the file has only the
/// used ones, by their analytic number.
#[test]
fn the_chart_lists_every_account_and_the_file_the_used_ones() {
    let (mut ledger, from, _) = trading();
    validated(
        &mut ledger,
        &header(IN, "F1", from, "2026-03-02"),
        &[line("1", "100", "628")],
    );
    post(&mut ledger, "2026-03-03", "N", "5121", "4551", "500");
    // Two entries that cancel each other: the journal has them, so the list does too.
    post(&mut ledger, "2026-03-04", "N", "6588", "4551", "10");
    post(&mut ledger, "2026-03-04", "N", "6588", "4551", "-10");
    let data = preview(&ledger, Declaration::Monthly);
    assert!(data.accounts.len() > 300, "{}", data.accounts.len());
    let expense = data
        .accounts
        .iter()
        .find(|a| a.symbol == sym("628"))
        .unwrap();
    assert_eq!(
        (expense.debit, expense.credit, expense.closing),
        (lei("100"), lei("0"), lei("100"))
    );
    assert_eq!(
        (expense.tax_type, expense.tax_code.as_str()),
        ("000", "000000")
    );
    let supplier = data.partners.iter().find(|p| p.supplier).unwrap();
    assert_eq!(supplier.saft_account, "40100001");

    let xml = written(&ledger, Declaration::Monthly, "d406-guide-chart.xml");
    let listed = values(section(&xml, "GeneralLedgerAccounts"), "AccountID");
    let mut journal = values(section(&xml, "GeneralLedgerEntries"), "AccountID");
    journal.sort_unstable();
    journal.dedup();
    assert!(journal.contains(&"6588"));
    for account in journal {
        assert!(listed.contains(&account), "{account} {listed:?}");
    }
    assert!(!listed.contains(&"707"));
    // No bank account and the representative of the screen.
    assert!(xml.contains("<BankAccountNumber>Fara cont bancar</BankAccountNumber>"));
    assert!(xml.contains("<Email>office@exemplu.ro</Email>"));
    assert!(xml.contains("<LastName>Popescu</LastName>"));
}

/// Section 3 of the guide: the amount of the tax stands once, on the line of its base.
#[test]
fn the_tax_stands_on_its_base_and_only_there() {
    let (mut ledger, from, to) = trading();
    validated(
        &mut ledger,
        &header(IN, "F1", from, "2026-03-02"),
        // One entry of 628 with two rates.
        &[
            line("1", "100", "628"),
            NewLine {
                rate: Some("11".parse().unwrap()),
                ..line("1", "200", "628")
            },
        ],
    );
    validated(
        &mut ledger,
        &header(OUT, "V1", to, "2026-03-05"),
        &[line("1", "1000", "704")],
    );
    let data = preview(&ledger, Declaration::Monthly);
    let rows: Vec<String> = data
        .entries
        .iter()
        .map(|e| {
            format!(
                "{}={} {}|{} {} {}",
                e.debit.synthetic(),
                e.credit.synthetic(),
                e.debit_code,
                e.credit_code,
                e.tax_base,
                e.tax_amount
            )
        })
        .collect();
    for expected in [
        "628=401 301104 301105| 300.00 43.00",
        "4426=401 | 0.00 0.00",
        "4111=704 |310344 1000.00 210.00",
        "4111=4427 | 0.00 0.00",
    ] {
        assert!(rows.iter().any(|r| r == expected), "{expected} {rows:#?}");
    }
    assert!(data.problems.iter().all(|p| !p.blocking));
    written(&ledger, Declaration::Monthly, "d406-guide-taxes.xml");
}

/// Answers 151 and 152 of ANAF: a storno has positive amounts on the other side.
#[test]
fn a_storno_is_positive_on_the_other_side() {
    let (mut ledger, from, _) = trading();
    let id = validated(
        &mut ledger,
        &header(IN, "F1", from, "2026-03-02"),
        &[line("1", "100", "628")],
    );
    let back = ledger
        .storno_document(&user(), id, day("2026-03-10"))
        .unwrap()
        .id;
    ledger.validate_documents(&user(), &[back]).unwrap();
    let xml = written(&ledger, Declaration::Monthly, "d406-guide-storno.xml");
    let purchases = section(&xml, "PurchaseInvoices");
    assert_eq!(values(purchases, "DebitCreditIndicator"), ["D", "C"]);
    assert_eq!(values(purchases, "InvoiceType"), ["380", "381"]);
    assert_eq!(values(purchases, "TotalDebit"), ["100.00"]);
    assert_eq!(values(purchases, "TotalCredit"), ["100.00"]);
    assert_eq!(values(purchases, "GrossTotal"), ["121.00", "121.00"]);
    assert!(!purchases.contains(">-"), "{purchases}");
}

/// Section 4.3: a payment is `C` and a receipt is `D`. One that is not `Preluat` stays out.
#[test]
fn payments_have_the_side_of_the_guide_and_can_be_left_out() {
    let (mut ledger, from, to) = trading();
    let bought = validated(
        &mut ledger,
        &header(IN, "F1", from, "2026-03-02"),
        &[line("1", "100", "628")],
    );
    let sold = validated(
        &mut ledger,
        &header(OUT, "V1", to, "2026-03-02"),
        &[line("1", "200", "704")],
    );
    for (id, amount) in [(bought, "121"), (sold, "242")] {
        ledger
            .pay(&user(), id, &payment("2026-03-05", "5121", amount))
            .unwrap();
    }
    let data = preview(&ledger, Declaration::Monthly);
    let sides: Vec<_> = data
        .payments
        .iter()
        .map(|p| (p.supplier, p.side, p.taken))
        .collect();
    assert!(sides.contains(&(true, "C", true)) && sides.contains(&(false, "D", true)));

    let paid = data.payments.iter().find(|p| p.supplier).unwrap().entry;
    // The withheld tax of a payment stays with it when it is taken out and in again.
    ledger
        .save_saft_payment(
            &user(),
            paid,
            "690010",
            lei("100"),
            "10".parse().unwrap(),
            "",
        )
        .unwrap();
    ledger.take_saft_payment(&user(), paid, false).unwrap();
    let xml = written(&ledger, Declaration::Monthly, "d406-guide-payments.xml");
    let payments = section(&xml, "Payments");
    assert_eq!(values(payments, "DebitCreditIndicator"), ["D"]);
    assert_eq!(values(payments, "TotalDebit"), ["242.00"]);
    ledger.take_saft_payment(&user(), paid, true).unwrap();
    let data = preview(&ledger, Declaration::Monthly);
    let again = data.payments.iter().find(|p| p.entry == paid).unwrap();
    assert_eq!((again.taken, again.tax_code.as_str()), (true, "690010"));
}

/// `Cod taxă prestabilit` fills what has no tax of its own and never replaces one that has.
#[test]
fn a_preset_code_goes_only_where_no_tax_is_known() {
    let (mut ledger, from, _) = trading();
    validated(
        &mut ledger,
        &header(IN, "F1", from, "2026-03-02"),
        &[line("1", "100", "628")],
    );
    post(&mut ledger, "2026-03-04", "N", "628", "462", "50");
    ledger
        .save_saft_account_code(&user(), &sym("628"), "308302")
        .unwrap();
    let data = preview(&ledger, Declaration::Monthly);
    let codes: Vec<&str> = data
        .entries
        .iter()
        .filter(|e| e.debit == sym("628"))
        .map(|e| e.debit_code.as_str())
        .collect();
    assert_eq!(codes, ["301104", "308302"]);
    let account = data
        .accounts
        .iter()
        .find(|a| a.symbol == sym("628"))
        .unwrap();
    assert_eq!(
        (account.tax_type, account.tax_code.as_str()),
        ("300", "308302")
    );
    ledger
        .save_saft_account_code(&user(), &sym("628"), "000000")
        .unwrap();
    let data = preview(&ledger, Declaration::Monthly);
    assert!(data.accounts.iter().all(|a| a.tax_code == "000000"));
    assert!(
        ledger
            .save_saft_account_code(&user(), &sym("628"), "123456")
            .is_err()
    );
}

/// A code chosen for an entry keeps the base and the amount that the entry had.
#[test]
fn a_chosen_code_keeps_the_amounts() {
    let (mut ledger, _, to) = trading();
    validated(
        &mut ledger,
        &header(OUT, "V1", to, "2026-03-05"),
        &[line("1", "1000", "704")],
    );
    let data = preview(&ledger, Declaration::Monthly);
    let sale = data
        .entries
        .iter()
        .find(|e| e.credit == sym("704"))
        .unwrap();
    ledger
        .save_saft_entry_code(&user(), sale.id, "310350")
        .unwrap();
    let data = preview(&ledger, Declaration::Monthly);
    let sale = data
        .entries
        .iter()
        .find(|e| e.credit == sym("704"))
        .unwrap();
    assert_eq!(
        (sale.debit_code.as_str(), sale.credit_code.as_str()),
        ("", "310350")
    );
    assert_eq!((sale.tax_base, sale.tax_amount), (lei("1000"), lei("210")));
}

/// The codes `NL` and `NT`: invoices, products, units and taxes, and nothing else.
#[test]
fn a_non_resident_reports_only_its_invoices() {
    let (mut ledger, from, to) = trading();
    let bought = validated(
        &mut ledger,
        &header(IN, "F1", from, "2026-03-02"),
        &[line("1", "100", "628")],
    );
    ledger
        .pay(&user(), bought, &payment("2026-03-05", "5121", "121"))
        .unwrap();
    validated(
        &mut ledger,
        &header(OUT, "V1", to, "2026-02-02"),
        &[line("1", "200", "704")],
    );
    let month = written(
        &ledger,
        Declaration::NonResidentMonthly,
        "d406-guide-nl.xml",
    );
    let quarter = written(
        &ledger,
        Declaration::NonResidentQuarterly,
        "d406-guide-nt.xml",
    );
    for (xml, kind, sales) in [(&month, "NL", 0), (&quarter, "NT", 1)] {
        assert_eq!(values(xml, "HeaderComment"), [kind]);
        assert_eq!(values(xml, "TaxAccountingBasis"), ["I"]);
        assert_eq!(values(xml, "InvoiceNo").len(), 1 + sales);
        for nothing in [
            "<Account>",
            "<Customer>",
            "<Supplier>",
            "<Journal>",
            "<Payment>",
        ] {
            assert!(!xml.contains(nothing), "{kind} {nothing}");
        }
        assert!(xml.contains("<TaxCode>301104</TaxCode>"));
    }
}

/// The asset names the supplier of its purchase; the transactions have what they changed.
#[test]
fn an_asset_has_its_supplier_and_the_value_of_each_transaction() {
    let (mut ledger, from, _) = trading();
    validated(
        &mut ledger,
        &header(IN, "F9", from, "2026-01-10"),
        &[line("1", "3600", "2131")],
    );
    let asset = Asset {
        name: "UTILAJ".into(),
        document: "F9".into(),
        class: "2.1.16.3.1.".into(),
        date: Some(day("2026-01-10")),
        value: lei("3600"),
        months: 36,
        method: Method::Linear,
        account: Some(sym("2131")),
        depreciation_account: Some(sym("2813")),
        expense_account: Some(sym("6811")),
        ..Asset::default()
    };
    ledger.save_asset(&user(), None, &asset).unwrap();
    let data = preview(&ledger, Declaration::Assets);
    let supplier = data.assets[0].supplier.as_ref().unwrap();
    assert_eq!(
        (supplier.registration.as_str(), supplier.name.as_str()),
        ("001243", "FURNIZOR SRL")
    );
    let xml = written(&ledger, Declaration::Assets, "d406-guide-assets.xml");
    assert_eq!(values(&xml, "SupplierName").len(), 2);
    assert_eq!(values(&xml, "BookValueOnTransaction"), ["3600.00"]);
}

/// What the file cannot be without is named, and nothing else stops it.
#[test]
fn the_missing_general_data_are_named_at_once() {
    let mut ledger = books();
    let empty = SaftCompany {
        city: String::new(),
        ..company()
    };
    let month = request(Declaration::Monthly, "2026-03");
    let named = |ledger: &Ledger| -> Vec<String> {
        let data = ledger.saft_preview(&empty, &month).unwrap();
        let blocking = data.problems.into_iter().filter(|p| p.blocking);
        blocking
            .map(|p| p.message)
            .filter(|m| m.contains("Informații generale"))
            .collect()
    };
    assert_eq!(named(&ledger).len(), 4);
    contact(&mut ledger);
    assert_eq!(named(&ledger).len(), 1);
    assert!(named(&ledger)[0].contains("localitatea"));
}

/// Cash VAT: the invoice waits, the payment deducts. Only the code of the payment has a row on
/// return 300.
#[test]
fn cash_vat_is_deducted_by_the_payment() {
    let (mut ledger, from, _) = trading();
    let cash = DocumentHeader {
        cash_vat: true,
        ..header(IN, "T1", from, "2026-03-02")
    };
    let id = draft(&mut ledger, &cash, &[line("1", "100", "628")]);
    ledger.validate_documents(&user(), &[id]).unwrap();
    ledger
        .pay(&user(), id, &payment("2026-03-05", "5121", "121"))
        .unwrap();
    let data = preview(&ledger, Declaration::Monthly);
    let of = |debit: &str| {
        let entry = data
            .entries
            .iter()
            .find(|e| e.debit.synthetic() == debit)
            .unwrap();
        (
            entry.debit_code.clone(),
            entry.credit_code.clone(),
            entry.tax_amount.to_string(),
        )
    };
    assert_eq!(of("628"), ("301305".into(), String::new(), "21.00".into()));
    assert_eq!(
        of("4426"),
        ("301104".into(), "301305".into(), "21.00".into())
    );
}
