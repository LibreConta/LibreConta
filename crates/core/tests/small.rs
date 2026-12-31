//! Setup, opening data, the journal, self-invoices, maintenance and the prints of the third
//! round.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::fs;

use common::fiscal::{company, document, keep, partner, rated, signed_books};
use common::shop::{buy, item, line as goods_line, sell, stock_header, warehouse};
use common::{
    books, customer, day, dump, entries, header, lei, line, post, supplier, sym, user, validated,
};
use libreconta_core::Error;
use libreconta_core::account::{Account, Function, Sides};
use libreconta_core::beneficial::{DeclarationInput, FormData};
use libreconta_core::cash_register::{FiscalSettings, Tender};
use libreconta_core::catalog::{Item, Warehouse, WarehouseKind};
use libreconta_core::checks::DataCheck;
use libreconta_core::company::{Companies, Company};
use libreconta_core::document::{Direction, DocumentFilter};
use libreconta_core::ledger::{Actor, Ledger, NewEntry, Opening};
use libreconta_core::money::Money;
use libreconta_core::opening_currency::OpeningCurrency;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::pos::{NewReceipt, PosLine, ReceiptChange};
use libreconta_core::print_form::PrintForm;
use libreconta_core::report::{Level, TrialBalanceOptions};
use libreconta_core::saft::{Declaration, SaftCompany, SaftRequest};
use libreconta_core::shareholder::Shareholder;
use libreconta_core::statements::GeneralData;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::NewStockLine;

fn unsure() -> Actor {
    Actor {
        confirmed: false,
        ..user()
    }
}

fn question<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Confirm(question)) => question,
        other => panic!("a question was expected, not {other:?}"),
    }
}

fn set_type(ledger: &mut Ledger, kind: &str) {
    let mut options = ledger.options().unwrap();
    options.accounting_type = kind.into();
    ledger.save_options(&user(), &options).unwrap();
}

fn change_of(entry: &libreconta_core::ledger::Entry) -> NewEntry {
    NewEntry {
        date: entry.date,
        document: entry.document.clone(),
        debit: entry.debit.clone(),
        credit: entry.credit.clone(),
        amount: entry.amount,
        explanation: entry.explanation.clone(),
        kind: entry.kind.clone(),
    }
}

#[test]
fn the_chart_follows_the_accounting_type_and_keeps_what_is_used() {
    let mut ledger = books();
    // 1012 is only in the chart of companies and gets an entry.
    post(&mut ledger, "2026-01-10", "C1", "5121", "1012", "200");
    let mut renamed = ledger.account(&sym("628")).unwrap();
    renamed.name = "Servicii ale mele".into();
    ledger.update_account(&user(), &renamed).unwrap();

    set_type(&mut ledger, "nonprofit");
    // A "no" leaves the chart as it was.
    assert!(question(ledger.update_chart(&unsure())).contains("nu se șterg"));
    assert!(ledger.account(&sym("7311")).is_err());

    let change = ledger.update_chart(&user()).unwrap();
    assert!(change.added.iter().any(|a| a.symbol == "7311"));
    assert!(change.removed.iter().any(|a| a.symbol == "456"));
    assert!(change.removed.iter().any(|a| a.symbol == "6651"));
    let kept: Vec<&str> = change.kept.iter().map(|k| k.symbol.as_str()).collect();
    assert!(kept.contains(&"1012"), "{kept:?}");
    assert!(kept.contains(&"457"), "{kept:?}");
    // The names of the order; a name that the user typed stays.
    assert_eq!(
        ledger.account(&sym("121")).unwrap().name,
        "Excedent/profit sau deficit/pierdere"
    );
    assert_eq!(
        ledger.account(&sym("628")).unwrap().name,
        "Servicii ale mele"
    );
    let closing = |ledger: &Ledger, symbol: &str| {
        ledger
            .account(&sym(symbol))
            .unwrap()
            .closing_account
            .map(|s| s.to_string())
    };
    assert_eq!(closing(&ledger, "7311").as_deref(), Some("1211"));
    assert_eq!(closing(&ledger, "707").as_deref(), Some("1213"));
    assert_eq!(ledger.settings().unwrap().result_account, sym("1211"));
    assert_eq!(ledger.auto_accounts().unwrap().exchange_loss, "665");
    // Income of the activity without profit closes on its own result account.
    post(&mut ledger, "2026-01-20", "C2", "5121", "7311", "100");
    ledger.close_result(&user()).unwrap();
    assert!(entries(&ledger).contains(&"7311=1211 100.00".to_owned()));
    ledger
        .undo_step(&user(), libreconta_core::closing::Step::Result)
        .unwrap();

    set_type(&mut ledger, "commercial");
    let back = ledger.update_chart(&user()).unwrap();
    assert!(
        back.kept.iter().any(|k| k.symbol == "7311"),
        "it has entries"
    );
    assert!(back.removed.iter().any(|a| a.symbol == "7312"));
    assert_eq!(
        ledger.account(&sym("121")).unwrap().name,
        "Profit sau pierdere"
    );
    assert_eq!(ledger.settings().unwrap().result_account, sym("121"));
    assert_eq!(ledger.auto_accounts().unwrap().exchange_loss, "6651");
    assert_eq!(closing(&ledger, "707"), None);
    let again = ledger.update_chart(&unsure()).unwrap();
    assert!(again.added.is_empty() && again.removed.is_empty() && again.renamed.is_empty());
}

#[test]
fn the_automatic_accounts_name_the_exchange_and_the_cheque_accounts() {
    let mut ledger = books();
    let mut accounts = ledger.auto_accounts().unwrap();
    assert_eq!(accounts.advances_currency_1, "542");
    assert_eq!(accounts.exchange_gain, "7651");
    let own = Account {
        symbol: sym("4038"),
        name: "Efecte proprii".into(),
        function: Function::Liability,
        blocked: false,
        closing_account: None,
    };
    ledger.add_account(&user(), &own).unwrap();
    accounts.notes_payable = "4038".into();
    accounts.bank_currency_2 = "5125".into();
    ledger.save_auto_accounts(&user(), &accounts).unwrap();
    assert_eq!(
        ledger.instrument_direction(&sym("4038")).unwrap(),
        Direction::In
    );
    assert!(ledger.settings().unwrap().treasury.contains(&sym("5125")));
    accounts.exchange_loss = String::new();
    assert!(matches!(
        ledger.save_auto_accounts(&user(), &accounts),
        Err(Error::MissingField(_))
    ));
}

#[test]
fn a_sale_to_the_own_tax_code_is_a_self_invoice() {
    let mut ledger = signed_books();
    ledger.set_own_tax_code("98765438");
    let own = partner(
        &mut ledger,
        PartnerKind::Customer,
        "EXEMPLU & FIII SRL",
        "RO98765438",
        "RO",
    );
    let mut cash = libreconta_core::document::DocumentHeader {
        cash_vat: true,
        ..header(Direction::Out, "9", own, "2026-03-09")
    };
    let draft = common::draft(&mut ledger, &cash, &[rated("10", "707", "21")]);
    let refused = ledger.validate_documents(&user(), &[draft]).unwrap_err();
    assert!(refused.to_string().contains("TVA la încasare"), "{refused}");
    cash.cash_vat = false;
    ledger.delete_document(&user(), draft).unwrap();

    let id = document(
        &mut ledger,
        Direction::Out,
        "",
        "10",
        own,
        "2026-03-10",
        &[rated("100", "707", "21")],
    );
    // No income and nothing to collect: only the VAT, as an expense.
    assert_eq!(entries(&ledger), ["635=4427 21.00"]);
    assert_eq!(ledger.document(id).unwrap().unpaid, Money::ZERO);
    assert!(ledger.is_self_invoice(id).unwrap());
    assert!(ledger.data_check(DataCheck::Sales).unwrap().is_empty());
    assert!(ledger.verify().unwrap().is_empty(), "{:?}", ledger.verify());

    let journal = ledger
        .vat_journal(Direction::Out, day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    assert_eq!(journal.rows.len(), 1);
    assert_eq!(journal.rows[0].amounts.base, lei("100"));
    assert_eq!(journal.rows[0].amounts.vat, lei("21"));

    let file = ledger
        .declaration_394_xml(&company(), "2026-03".parse().unwrap())
        .unwrap();
    assert!(file.xml.contains("tip_factura=\"3\""), "{}", file.xml);
    assert!(!file.xml.contains("<op1 "), "{}", file.xml);
    keep("d394-self-invoice", &file);

    let contact = GeneralData {
        contact_first_name: "Ion".into(),
        contact_last_name: "Popescu".into(),
        phone: "0264000000".into(),
        ..GeneralData::default()
    };
    ledger.save_general_data(&user(), &contact).unwrap();
    let located = Partner {
        city: "Cluj-Napoca".into(),
        county: "CJ".into(),
        ..ledger.partners(PartnerKind::Customer).unwrap().remove(0)
    };
    ledger
        .save_partner(&user(), PartnerKind::Customer, Some(own), &located)
        .unwrap();
    let own_data = company();
    let seller = SaftCompany {
        name: own_data.name,
        tax_code: own_data.tax_code,
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. Memorandumului 1".into(),
        iban: "RO49AAAA1B31007593840000".into(),
    };
    let mut bytes = Vec::new();
    let request = SaftRequest {
        declaration: Declaration::Monthly,
        month: "2026-03".parse().unwrap(),
        test: true,
        vat_status: String::new(),
    };
    ledger
        .saft_file(&seller, &request)
        .unwrap()
        .write(&mut bytes)
        .unwrap();
    dump("d406-self-invoice.xml", &bytes);
    let saft = String::from_utf8(bytes).unwrap();
    for part in [
        "<InvoiceType>389</InvoiceType>",
        "<SelfBillingIndicator>389</SelfBillingIndicator>",
        // Nothing was bought or paid in the month.
        "<PurchaseInvoices/>",
        "<Payments/>",
    ] {
        assert!(saft.contains(part), "{part}: {saft}");
    }
    assert!(!saft.contains(">707<"), "{saft}");

    let invoice = ledger.efactura_generate(&user(), &company(), id).unwrap();
    let (_, xml) = ledger.efactura_file(invoice.id).unwrap();
    assert!(xml.contains("<cbc:InvoiceTypeCode>389</cbc:InvoiceTypeCode>"));
    // The company is the seller and the buyer.
    assert_eq!(
        xml.matches(">RO98765438</cbc:CompanyID>").count(),
        2,
        "{xml}"
    );
    if let Ok(folder) = std::env::var("FISCAL_XML_DIR") {
        fs::write(format!("{folder}/self-invoice.xml"), &xml).unwrap();
    }
    let printed = ledger.print_invoice(&company(), id).unwrap();
    assert!(printed.mentions.iter().any(|m| m == "Autofactură"));

    ledger.devalidate_document(&user(), id, false).unwrap();
    assert!(entries(&ledger).is_empty());
    assert!(!ledger.is_self_invoice(id).unwrap());
}

#[test]
fn a_generated_entry_changes_where_nothing_contradicts_its_source() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let id = validated(
        &mut ledger,
        &header(Direction::In, "F1", from, "2026-01-10"),
        &[line("1", "100", "628")],
    );
    let note = ledger.document_entries(id).unwrap();
    let (expense, vat) = (&note[0], &note[1]);
    let change = NewEntry {
        debit: sym("623"),
        date: day("2026-01-12"),
        ..change_of(expense)
    };
    let asked = question(ledger.update_entry(&unsure(), expense.id, &change));
    assert!(asked.contains("la devalidare"), "{asked}");
    ledger.update_entry(&user(), expense.id, &change).unwrap();
    // The new day puts it after the VAT.
    assert_eq!(
        entries(&ledger),
        ["4426=401.00001 21.00", "623=401.00001 100.00"]
    );

    // What the supplier is owed, the VAT and the month stay those of the document.
    for refused in [
        NewEntry {
            amount: lei("90"),
            ..change.clone()
        },
        NewEntry {
            credit: sym("462"),
            ..change.clone()
        },
        NewEntry {
            debit: sym("4426"),
            ..change.clone()
        },
        NewEntry {
            date: day("2026-02-01"),
            ..change.clone()
        },
    ] {
        assert!(matches!(
            ledger.update_entry(&user(), expense.id, &refused),
            Err(Error::DocumentEntry(n)) if n == "F1"
        ));
    }
    let moved = NewEntry {
        debit: sym("623"),
        ..change_of(vat)
    };
    assert!(ledger.update_entry(&user(), vat.id, &moved).is_err());
    assert!(matches!(
        ledger.delete_entry(&user(), expense.id),
        Err(Error::DocumentEntry(_))
    ));
    let marks = ledger
        .entry_marks(day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert_eq!(marks.edited, [expense.id]);
    assert_eq!(marks.generated, [expense.id, vat.id]);
    let journal = ledger
        .vat_journal(Direction::In, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert_eq!(journal.rows[0].amounts.vat, lei("21"));

    let asked = question(ledger.devalidate_document(&unsure(), id, false));
    assert!(asked.contains("modificate de mână"), "{asked}");
    ledger.devalidate_document(&user(), id, false).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(
        entries(&ledger),
        ["628=401.00001 100.00", "4426=401.00001 21.00"]
    );
}

#[test]
fn a_cash_line_changes_only_its_texts() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let id = validated(
        &mut ledger,
        &header(Direction::In, "F1", from, "2026-01-10"),
        &[line("1", "100", "628")],
    );
    ledger
        .pay(&user(), id, &common::payment("2026-01-11", "5121", "121"))
        .unwrap();
    let paid = ledger
        .entries(day("2026-01-11"), day("2026-01-11"))
        .unwrap()
        .remove(0);
    let text = NewEntry {
        explanation: "Alt text".into(),
        ..change_of(&paid)
    };
    ledger.update_entry(&user(), paid.id, &text).unwrap();
    assert_eq!(ledger.entry(paid.id).unwrap().explanation, "Alt text");
    let less = NewEntry {
        amount: lei("100"),
        ..text
    };
    assert!(ledger.update_entry(&user(), paid.id, &less).is_err());
}

#[test]
fn the_opening_takes_sums_in_a_currency_in_the_same_columns() {
    let mut ledger = Ledger::in_memory().unwrap();
    let analytic = Account {
        symbol: sym("5124.1"),
        name: "Banca în euro".into(),
        function: Function::Asset,
        blocked: false,
        closing_account: None,
    };
    ledger.add_account(&user(), &analytic).unwrap();
    for (account, side) in [
        ("5124.1", Sides::debit(lei("500"))),
        ("1012", Sides::credit(lei("500"))),
    ] {
        let lei_line = Opening {
            account: sym(account),
            initial: side,
            prior: side,
        };
        ledger.set_opening(&user(), &lei_line).unwrap();
    }
    let in_euro = |account: &str, side: Sides| OpeningCurrency {
        account: sym(account),
        currency: "eur".into(),
        initial: side,
        prior: Sides::default(),
    };
    let bank = OpeningCurrency {
        prior: Sides::debit(lei("100")),
        ..in_euro("5124.1", Sides::debit(lei("100")))
    };
    ledger.set_opening_currency(&user(), &bank).unwrap();
    // A claim in euro with no lei is asked about.
    ledger
        .set_opening_currency(&user(), &in_euro("4111", Sides::debit(lei("7"))))
        .unwrap();
    let other = OpeningCurrency {
        currency: "USD".into(),
        ..bank.clone()
    };
    assert!(ledger.set_opening_currency(&user(), &other).is_err());
    assert_eq!(ledger.opening_currencies().unwrap()[0], "EUR");
    let january = "2026-01".parse().unwrap();
    let asked = question(ledger.validate_opening(&unsure(), january));
    assert!(asked.contains("4111 7.00 EUR"), "{asked}");
    ledger.validate_opening(&user(), january).unwrap();
    // A January start copies the sums into the previous ones.
    let lines = ledger.opening_in_currency("EUR").unwrap();
    assert_eq!(lines[0].prior, Sides::debit(lei("7")));
    let held = ledger
        .currency_balance(&sym("5124.1"), day("2026-01-31"))
        .unwrap();
    assert_eq!(held, [("EUR".to_owned(), lei("100"))]);
    let options = TrialBalanceOptions {
        level: Level::Analytic,
        currency: Some("EUR".into()),
        ..TrialBalanceOptions::default()
    };
    let balance = ledger
        .trial_balance(day("2026-01-01"), day("2026-01-31"), &options)
        .unwrap();
    let opening: Vec<(String, Sides)> = balance
        .rows
        .iter()
        .map(|r| (r.account.clone(), r.columns.initial))
        .collect();
    assert_eq!(
        opening,
        [
            ("4111".to_owned(), Sides::debit(lei("7"))),
            ("5124".to_owned(), Sides::debit(lei("100"))),
            ("5124.1".to_owned(), Sides::debit(lei("100")))
        ]
    );
    // The month-end revaluation books on the exchange account of "Conturi automate".
    let mut accounts = ledger.auto_accounts().unwrap();
    accounts.exchange_loss = "665".into();
    ledger.save_auto_accounts(&user(), &accounts).unwrap();
    let rates = BTreeMap::from([("EUR".to_owned(), "4.8".parse().unwrap())]);
    ledger
        .close_revaluation(&user(), &rates, &[sym("5124.1")])
        .unwrap();
    assert!(
        entries(&ledger).contains(&"665=5124.1 20.00".to_owned()),
        "{:?}",
        entries(&ledger)
    );
}

#[test]
fn a_company_takes_over_the_currency_balances_of_another() {
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let new = |name: &str| Company {
        name: name.into(),
        tax_code: "98765438".into(),
        ..Company::default()
    };
    let source = companies.create(&user(), &new("Sursa SRL")).unwrap();
    let mut ledger = companies.ledger(&source.code).unwrap();
    let side = Sides::debit(lei("500"));
    for (account, lei_side) in [("5124", side), ("1012", Sides::credit(lei("500")))] {
        let line = Opening {
            account: sym(account),
            initial: lei_side,
            prior: lei_side,
        };
        ledger.set_opening(&user(), &line).unwrap();
    }
    let euro = OpeningCurrency {
        account: sym("5124"),
        currency: "EUR".into(),
        initial: Sides::debit(lei("100")),
        prior: Sides::debit(lei("100")),
    };
    ledger.set_opening_currency(&user(), &euro).unwrap();
    ledger
        .validate_opening(&user(), "2025-01".parse().unwrap())
        .unwrap();
    drop(ledger);
    let target = companies.create(&user(), &new("Noua SRL")).unwrap();
    companies
        .take_over(
            &user(),
            &target.code,
            &source.code,
            "2026-01".parse().unwrap(),
        )
        .unwrap();
    let taken = companies.ledger(&target.code).unwrap();
    let lines = taken.opening_in_currency("EUR").unwrap();
    assert_eq!(lines[0].prior, Sides::debit(lei("100")));
    assert_eq!(taken.opening_fx().unwrap().len(), 1);
    // A company with data is never written over.
    let again = companies.take_over(
        &user(),
        &target.code,
        &source.code,
        "2026-01".parse().unwrap(),
    );
    assert!(matches!(again, Err(Error::Refused(_))), "{again:?}");
}

#[test]
fn the_checks_compare_the_entries_with_the_stock() {
    let mut ledger = books();
    let store = warehouse(&mut ledger, "DEPOZIT", false);
    let goods = item(&mut ledger, "MARFĂ", "01", "12.1");
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let bought = buy(
        &mut ledger,
        from,
        "F1",
        "2026-01-05",
        goods_line(goods, "01", store, "10", "5"),
    );
    sell(
        &mut ledger,
        to,
        "2026-01-10",
        goods_line(goods, "01", store, "4", "10"),
    );
    ledger.close_stock(&user()).unwrap();
    for check in [
        DataCheck::Purchases,
        DataCheck::Sales,
        DataCheck::Entries,
        DataCheck::Chart,
        DataCheck::Assets,
        DataCheck::Stock,
        DataCheck::Identifiers,
    ] {
        let found = ledger.data_check(check).unwrap();
        assert!(found.is_empty(), "{check:?}: {found:?}");
    }
    // 4428 has analytics of the program only, so an entry on it is not a fault.
    let deferred = NewEntry {
        date: day("2026-01-10"),
        document: "A1".to_owned(),
        debit: sym("4428"),
        credit: sym("401"),
        amount: lei("1"),
        explanation: String::new(),
        kind: "Diverse".to_owned(),
    };
    let added = ledger.post(&user(), &deferred).unwrap();
    let found = ledger.data_check(DataCheck::Entries).unwrap();
    assert!(!found.iter().any(|f| f.contains("pe 4428")), "{found:?}");
    ledger.delete_entry(&user(), added).unwrap();
    // The goods moved to materials in the journal, not in the stock.
    let entry = ledger.document_entries(bought).unwrap().remove(0);
    let change = NewEntry {
        debit: sym("301"),
        ..change_of(&entry)
    };
    ledger.update_entry(&user(), entry.id, &change).unwrap();
    let found = ledger.data_check(DataCheck::Purchases).unwrap();
    assert!(found[0].contains("contul 371: 0.00 lei"), "{found:?}");
    let found = ledger.data_check(DataCheck::Stock).unwrap();
    assert!(found.iter().any(|f| f.contains("Contul 371")), "{found:?}");
    // A change of the cost entry of the month closing is found too.
    let cost = ledger
        .entries(day("2026-01-10"), day("2026-01-10"))
        .unwrap()
        .into_iter()
        .find(|e| e.debit == sym("607"))
        .unwrap();
    let change = NewEntry {
        amount: lei("1"),
        ..change_of(&cost)
    };
    ledger.update_entry(&user(), cost.id, &change).unwrap();
    let found = ledger.data_check(DataCheck::Sales).unwrap();
    assert!(found.iter().any(|f| f.contains("607=371")), "{found:?}");
    assert!(
        question(ledger.undo_step(&unsure(), libreconta_core::closing::Step::Stock))
            .contains("modificate de mână")
    );
}

#[test]
fn a_damaged_database_is_repaired_and_the_loss_is_named() {
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let new = Company {
        name: "Stricată SRL".into(),
        tax_code: "98765438".into(),
        ..Company::default()
    };
    let code = companies.create(&user(), &new).unwrap().code;
    let mut ledger = companies.ledger(&code).unwrap();
    ledger
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
    for n in 0..5 {
        post(
            &mut ledger,
            "2026-01-10",
            &n.to_string(),
            "628",
            "401",
            "10",
        );
    }
    drop(ledger);
    let report = companies.force_repair(&user(), &code).unwrap();
    assert!(!report.rebuilt && report.lost.is_empty(), "{report:?}");

    let path = folder.path().join(&code).join("registre.db");
    let (page, size): (i64, i64) = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        (
            conn.query_row(
                "SELECT rootpage FROM sqlite_schema WHERE name = 'entry'",
                [],
                |r| r.get(0),
            )
            .unwrap(),
            conn.query_row("PRAGMA page_size", [], |r| r.get(0))
                .unwrap(),
        )
    };
    let (page, size) = (
        usize::try_from(page).unwrap(),
        usize::try_from(size).unwrap(),
    );
    let mut bytes = fs::read(&path).unwrap();
    for byte in &mut bytes[(page - 1) * size..page * size] {
        *byte = 0x5a;
    }
    fs::write(&path, &bytes).unwrap();

    assert!(question(companies.force_repair(&unsure(), &code)).contains("poate pierde"));
    let report = companies.force_repair(&user(), &code).unwrap();
    assert!(report.rebuilt, "{report:?}");
    assert!(
        report.lost.iter().any(|l| l.starts_with("entry:")),
        "{report:?}"
    );
    // The books open again, with what could be read, and a copy of the damaged file stays.
    let ledger = companies.ledger(&code).unwrap();
    assert_eq!(ledger.account(&sym("628")).unwrap().symbol, sym("628"));
    let safety = folder
        .path()
        .join("salv_bd")
        .join(&code)
        .join(&report.safety);
    assert_eq!(fs::read(safety).unwrap(), bytes);
}

#[test]
fn the_advanced_page_only_reads() {
    let mut ledger = books();
    post(&mut ledger, "2026-01-10", "C1", "628", "401", "10");
    let found = ledger
        .advanced_query(&user(), "SELECT debit, amount FROM entry;")
        .unwrap();
    assert_eq!(found.columns, ["debit", "amount"]);
    assert_eq!(found.rows, [["628".to_owned(), "1000".to_owned()]]);
    for refused in [
        "DELETE FROM entry",
        "WITH x AS (SELECT 1) DELETE FROM entry",
        "SELECT 1; DELETE FROM entry",
        "ATTACH 'x.db' AS x",
        "PRAGMA query_only = 0",
    ] {
        assert!(
            ledger.advanced_query(&user(), refused).is_err(),
            "{refused}"
        );
    }
    // The books take changes again.
    post(&mut ledger, "2026-01-11", "C2", "628", "401", "10");
    assert_eq!(entries(&ledger).len(), 2);
}

#[test]
fn diacritics_leave_the_names_when_asked() {
    let mut ledger = books();
    let partner = Partner {
        name: "ȘTEFAN în Țară".into(),
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &partner)
        .unwrap();
    question(ledger.remove_diacritics(&unsure()));
    assert!(ledger.remove_diacritics(&user()).unwrap() > 0);
    let after = ledger.partners(PartnerKind::Supplier).unwrap().remove(0);
    assert_eq!(after.name, "STEFAN in Tara");
    assert_eq!(ledger.remove_diacritics(&unsure()).unwrap(), 0);
}

#[test]
fn the_declaration_of_beneficial_owners_names_what_is_missing() {
    let mut ledger = books();
    let owner = Shareholder {
        name: "POPESCU".into(),
        first_name: "ION".into(),
        share: "100".parse().unwrap(),
        tax_code: "1960101410019".into(),
        administrator: true,
        ..Shareholder::default()
    };
    let id = ledger.save_shareholder(&user(), None, &owner).unwrap().id;
    let data = ledger.beneficial_declaration(&company()).unwrap();
    // The CNP gives the day of birth; the place is asked.
    assert_eq!(data.owners[0].details.birth_date, Some(day("1996-01-01")));
    assert_eq!(data.owners[0].details.control, ["a1"]);
    assert!(data.missing.iter().any(|m| m.contains("locul nașterii")));
    let mut details = data.owners[0].details.clone();
    details.birth_city = "Cluj-Napoca".into();
    let form = FormData {
        court: "Cluj".into(),
        euid: "ROONRC.J12/100/2020".into(),
        ..FormData::default()
    };
    let input = DeclarationInput {
        form,
        owners: vec![details],
    };
    ledger.save_beneficial_declaration(&user(), &input).unwrap();
    let data = ledger.beneficial_declaration(&company()).unwrap();
    assert_eq!(data.form.court, "Cluj");
    assert_eq!(data.owners[0].details.birth_city, "Cluj-Napoca");
    assert!(!data.missing.iter().any(|m| m.contains("locul nașterii")));
    // Below a quarter nobody is an owner: the administrator is declared for his position.
    let smaller = Shareholder {
        share: "10".parse().unwrap(),
        ..owner
    };
    ledger
        .save_shareholder(&user(), Some(id), &smaller)
        .unwrap();
    let data = ledger.beneficial_declaration(&company()).unwrap();
    assert_eq!(data.owners.len(), 1);
    assert_eq!(data.owners[0].details.control, ["a1"]);
}

/// Law 129/2019 art. 4 (2) a): more than 25%, or 25% and one share; else who leads, all of them.
#[test]
fn a_quarter_of_the_company_alone_is_not_enough() {
    let mut ledger = books();
    let mut ids = Vec::new();
    for (name, administrator) in [("A", true), ("B", true), ("C", false), ("D", false)] {
        let one = Shareholder {
            name: name.into(),
            share: "25".parse().unwrap(),
            administrator,
            ..Shareholder::default()
        };
        ids.push(ledger.save_shareholder(&user(), None, &one).unwrap().id);
    }
    let named = |ledger: &Ledger| {
        let data = ledger.beneficial_declaration(&company()).unwrap();
        let of = |o: &libreconta_core::beneficial::Owner| {
            (o.person.name.clone(), o.details.control.concat())
        };
        data.owners.iter().map(of).collect::<Vec<_>>()
    };
    let list = |all: &[(&str, &str)]| -> Vec<(String, String)> {
        all.iter()
            .map(|(a, b)| ((*a).into(), (*b).into()))
            .collect()
    };
    assert!(ledger.beneficial_owners().unwrap().is_empty());
    assert_eq!(named(&ledger), list(&[("A", "a2"), ("B", "a2")]));

    // Who controls the company in another way is marked.
    let form = FormData {
        others: ids[2].to_string(),
        ..FormData::default()
    };
    let owners = Vec::new();
    let input = DeclarationInput { form, owners };
    ledger.save_beneficial_declaration(&user(), &input).unwrap();
    assert_eq!(named(&ledger), list(&[("C", "a1")]));

    // 251 of 1001 shares are 25.07%, 250 are 24.98%; both can be typed as 25%.
    for (at, shares) in [251, 250, 250, 250].into_iter().enumerate() {
        let mut one = ledger.shareholders().unwrap()[at].clone();
        one.shares = shares;
        ledger
            .save_shareholder(&user(), Some(one.id), &one)
            .unwrap();
    }
    assert_eq!(named(&ledger), list(&[("A", "a1"), ("C", "a1")]));
}

/// OMFP 3103/2017 pct. 334: with an economic activity, an expense that has no result account of
/// its own is asked about.
#[test]
fn a_non_profit_person_is_asked_which_activity_an_expense_is_of() {
    let mut ledger = books();
    set_type(&mut ledger, "nonprofit");
    ledger.update_chart(&user()).unwrap();
    post(&mut ledger, "2026-01-10", "C1", "5121", "7311", "500");
    post(&mut ledger, "2026-01-11", "F1", "612", "401", "100");
    ledger.close_vat(&user(), false).ok();
    ledger.close_result(&unsure()).unwrap();
    ledger
        .undo_step(&user(), libreconta_core::closing::Step::Result)
        .unwrap();

    post(&mut ledger, "2026-01-12", "C2", "5121", "704", "300");
    let asked = question(ledger.close_result(&unsure()));
    assert!(asked.contains("612") && asked.contains("1211"), "{asked}");
    let mut rent = ledger.account(&sym("612")).unwrap();
    rent.closing_account = Some(sym("1213"));
    ledger.update_account(&user(), &rent).unwrap();
    let made = ledger.close_result(&unsure()).unwrap();
    assert!(
        made.iter()
            .any(|e| e.debit == sym("1213") && e.credit == sym("612"))
    );
}

#[test]
fn the_report_of_a_shop_shows_a_price_changed_without_minutes() {
    let mut ledger = books();
    let shop = warehouse(&mut ledger, "MAGAZIN", true);
    let goods = item(&mut ledger, "MARFĂ", "01", "12.1");
    let from = supplier(&mut ledger);
    buy(
        &mut ledger,
        from,
        "F1",
        "2026-01-05",
        goods_line(goods, "01", shop, "10", "5"),
    );
    let report = |ledger: &Ledger| {
        ledger
            .management_report(shop, day("2026-02-01"), day("2026-02-28"))
            .unwrap()
    };
    assert!(report(&ledger).warnings.is_empty());
    // A price change with its minutes moves the balance and the price together.
    let head = stock_header(StockKind::Price, "2026-02-10", shop);
    let change = ledger.save_stock_document(&user(), None, &head).unwrap();
    let new = NewStockLine {
        item: goods,
        price: "14".parse().unwrap(),
        ..NewStockLine::default()
    };
    ledger
        .save_stock_line(&user(), change.id, None, &new)
        .unwrap();
    ledger.validate_stock_document(&user(), change.id).unwrap();
    assert!(
        report(&ledger).warnings.is_empty(),
        "{:?}",
        report(&ledger).warnings
    );
    // The price typed over in Articole leaves the balance behind.
    let mut typed = ledger.items().unwrap().remove(0);
    typed.price = None;
    typed.price_with_vat = Some("20".parse().unwrap());
    ledger.save_item(&user(), Some(typed.id), &typed).unwrap();
    let march = ledger
        .management_report(shop, day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    assert!(
        march.warnings[0].contains("Sold precedent 140.00"),
        "{:?}",
        march.warnings
    );
    assert_eq!(march.opening, lei("140"));
}

#[test]
fn a_receipt_goes_to_the_folder_of_the_register_and_its_answer_marks_it() {
    let folder = tempfile::tempdir().unwrap();
    let (commands, answers) = (folder.path().join("bonuri"), folder.path().join("raspuns"));
    fs::create_dir_all(&commands).unwrap();
    fs::create_dir_all(&answers).unwrap();
    let mut ledger = books();
    let to = customer(&mut ledger);
    let id = validated(
        &mut ledger,
        &header(Direction::Out, "", to, "2026-01-10"),
        &[line("1", "10", "707")],
    );
    let settings = FiscalSettings {
        command_folder: commands.display().to_string(),
        answer_folder: answers.display().to_string(),
        ..FiscalSettings::default()
    };
    let plain = Actor {
        admin: false,
        ..user()
    };
    assert!(matches!(
        ledger.save_fiscal_settings(&plain, &settings),
        Err(Error::AdminOnly)
    ));
    ledger.save_fiscal_settings(&user(), &settings).unwrap();
    let sent = ledger.send_receipt(&user(), id, Tender::Cash).unwrap();
    assert!(sent.written);
    // The first try of this document, with a mark that no other file has.
    assert!(
        sent.name.starts_with(&format!("bon-{id}-1-")) && sent.name.ends_with(".txt"),
        "{}",
        sent.name
    );
    assert_eq!(
        fs::read_to_string(commands.join(&sent.name)).unwrap(),
        sent.text
    );
    assert!(!ledger.receipt_answer(&user(), id).unwrap().found);
    fs::write(answers.join(&sent.name), "BONOK=1\r\n17\r\n").unwrap();
    let answer = ledger.receipt_answer(&user(), id).unwrap();
    assert!(answer.ok && answer.number == "17", "{answer:?}");
    assert!(ledger.document_extra(id).unwrap().receipt_made);
    let asked = question(ledger.send_receipt(&unsure(), id, Tender::Cash));
    assert!(asked.contains("a doua vânzare"), "{asked}");
    // A receipt that waits is printed before it is a sale, paid as it says, and only once.
    let warehouse = Warehouse {
        name: "RAFT".into(),
        kind: WarehouseKind::QuantityValue,
        ..Warehouse::default()
    };
    let warehouse = ledger.save_warehouse(&user(), None, &warehouse).unwrap().id;
    let types = ledger.item_types().unwrap();
    let goods = types.iter().find(|t| t.name == "Mărfuri").unwrap();
    let bread = Item {
        name: "PAINE".into(),
        unit: "BUC".into(),
        item_type: goods.code.clone(),
        price_with_vat: Some("5".parse().unwrap()),
        ..Item::default()
    };
    let item = ledger.save_item(&user(), None, &bread).unwrap().id;
    let waiting = NewReceipt {
        date: day("2026-01-12"),
        partner: ledger.document(id).unwrap().header.partner,
        warehouse,
        lines: vec![PosLine {
            item,
            quantity: "2".parse().unwrap(),
            price: None,
        }],
        accumulate: true,
    };
    let receipt = ledger
        .record_receipt(&user(), &waiting)
        .unwrap()
        .receipt
        .unwrap();
    let paid = ReceiptChange {
        tickets: lei("0"),
        card: lei("4"),
        ok: true,
    };
    ledger.change_receipt(&user(), receipt, &paid).unwrap();
    let sales = |ledger: &Ledger| {
        let all = DocumentFilter::default();
        ledger.documents(Direction::Out, &all).unwrap().len()
    };
    let before = sales(&ledger);
    let sent = ledger.send_pending_receipt(&user(), receipt).unwrap();
    assert!(sent.written && commands.join(&sent.name).is_file());
    assert!(
        sent.text.contains("PAINE^500^2000^BUC") && sent.text.contains("P^2^400\r\nP^1^600"),
        "{}",
        sent.text
    );
    assert_eq!(sales(&ledger), before, "the sale is not kept");
    let pending = ledger.pending_receipts().unwrap();
    assert_eq!((pending.len(), pending[0].printed), (1, true));
    let asked = question(ledger.send_pending_receipt(&unsure(), receipt));
    assert!(asked.contains("a doua vânzare"), "{asked}");
    // A register without a published format gets no file.
    let mut options = ledger.options().unwrap();
    options.cash_register = "SAMSUNG".into();
    ledger.save_options(&user(), &options).unwrap();
    assert!(ledger.send_receipt(&user(), id, Tender::Cash).is_err());
}

#[test]
fn the_chosen_print_form_feeds_the_e_invoice() {
    let mut ledger = books();
    let to = partner(&mut ledger, PartnerKind::Customer, "CLIENT", "RO1243", "RO");
    let id = document(
        &mut ledger,
        Direction::Out,
        "",
        "7",
        to,
        "2026-01-10",
        &[rated("10", "707", "21")],
    );
    let form = PrintForm {
        name: "Cu mențiuni".into(),
        extra_info_1: "Nota din formular".into(),
        seller_contact: "Ana Pop".into(),
        ..PrintForm::default()
    };
    ledger.save_print_form(&user(), &form).unwrap();
    assert_eq!(ledger.print_forms().unwrap()[0].name, "Cu mențiuni");
    let xml = |ledger: &mut Ledger| {
        let file = ledger.efactura_generate(&user(), &company(), id).unwrap();
        ledger.efactura_file(file.id).unwrap().1
    };
    assert!(!xml(&mut ledger).contains("Nota din formular"));
    let mut settings = ledger.efactura_settings().unwrap();
    settings.print_form = "Cu mențiuni".into();
    ledger.save_efactura_settings(&user(), &settings).unwrap();
    let made = xml(&mut ledger);
    assert!(made.contains("Nota din formular"), "{made}");
    assert!(made.contains("Ana Pop"), "{made}");
}

#[test]
fn a_purchase_on_a_stock_account_without_an_article_is_reported() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let head = header(Direction::In, "F1", from, "2026-01-10");
    validated(&mut ledger, &head, &[line("1", "500", "371")]);
    let found = ledger.data_check(DataCheck::Purchases).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("Fără stoc: F1 din 10.01.2026")
            && found[0].ends_with("contul 371: 500.00 lei în contabilitate"),
        "{found:?}"
    );
}
