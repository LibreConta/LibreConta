//! Trade, treasury and stock functions of the third round.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use common::*;
use libreconta_core::account::{Account, Function, Sides};
use libreconta_core::catalog::{Group, GroupCategory, Item, Warehouse};
use libreconta_core::company::Company;
use libreconta_core::currency::Rate;
use libreconta_core::document::{Direction, DocumentFilter, NewLine};
use libreconta_core::excise::SaleExcise;
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::fx_treasury::{CurrencyRegister, FxCashLine};
use libreconta_core::import::{ImportKind, ImportOptions};
use libreconta_core::instrument::{InstrumentShare, NewInstrument, NewSettlement};
use libreconta_core::ledger::{Ledger, Opening};
use libreconta_core::lots::{Chosen, ItemFlags};
use libreconta_core::order::{OrderFilter, OrderLineTag, OrderPick};
use libreconta_core::partner::{Agent, Partner, PartnerKind};
use libreconta_core::rules::{CustomerCode, ItemExtras};
use libreconta_core::spv::{Http, Request, Response};
use libreconta_core::stock_report::Report;
use libreconta_core::treasury::{Allocation, CashLine};

fn analytic(ledger: &mut Ledger, symbol: &str) {
    let account = Account {
        symbol: sym(symbol),
        name: symbol.to_owned(),
        function: Function::Asset,
        blocked: false,
        closing_account: None,
    };
    ledger.add_account(&user(), &account).unwrap();
}

fn fx_line(
    account: &str,
    date: &str,
    debit: &str,
    credit: &str,
    amount: &str,
    rate: &str,
) -> FxCashLine {
    FxCashLine {
        account: sym(account),
        date: day(date),
        number: "D1".into(),
        currency: "EUR".into(),
        rate: Some(rate.parse::<Rate>().unwrap()),
        debit: sym(debit),
        credit: sym(credit),
        amount: lei(amount),
        explanation: String::new(),
        partner: None,
        settle: Vec::new(),
        project: None,
    }
}

fn lei_line(account: &str, date: &str, debit: &str, credit: &str, amount: &str) -> CashLine {
    CashLine {
        account: sym(account),
        date: day(date),
        number: "L1".into(),
        debit: sym(debit),
        credit: sym(credit),
        amount: lei(amount),
        explanation: String::new(),
        partner: None,
        settle: Vec::new(),
        project: None,
    }
}

/// `date opening/receipts/payments/closing currency | lei` of each day.
fn days(register: &CurrencyRegister) -> Vec<String> {
    register
        .days
        .iter()
        .map(|d| {
            let fx: Vec<String> = d
                .currencies
                .iter()
                .map(|c| {
                    format!(
                        "{}/{}/{}/{} {}",
                        c.opening, c.receipts, c.payments, c.closing, c.currency
                    )
                })
                .collect();
            let l = &d.lei;
            format!(
                "{} {} | {}/{}/{}/{}",
                d.lei.date,
                fx.join(" "),
                l.opening,
                l.receipts,
                l.payments,
                l.closing
            )
        })
        .collect()
}

#[test]
fn an_advance_in_currency_is_kept_on_its_own_analytic() {
    let mut ledger = books();
    analytic(&mut ledger, "542.1");
    analytic(&mut ledger, "542.2");
    let admin = user();
    ledger
        .add_fx_line(
            &admin,
            &fx_line("5314", "2026-01-05", "5314", "581", "1000", "5"),
        )
        .unwrap();
    // Given out of the currency cash: the advance takes the currency too.
    ledger
        .add_fx_line(
            &admin,
            &fx_line("5314", "2026-01-06", "542.2", "5314", "500", "5"),
        )
        .unwrap();
    // A lei advance of another person.
    ledger
        .add_cash_line(
            &admin,
            &lei_line("542.1", "2026-01-06", "542.1", "5311", "300"),
        )
        .unwrap();
    ledger
        .add_fx_line(
            &admin,
            &fx_line("542.2", "2026-01-09", "625", "542.2", "120", "5.1"),
        )
        .unwrap();

    let advances: Vec<String> = ledger
        .currency_advance_accounts()
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(advances, ["542.2"]);

    let register = ledger
        .currency_register(&sym("542.2"), day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert_eq!(
        days(&register),
        [
            "2026-01-06 0.00/500.00/0.00/500.00 EUR | 0.00/2500.00/0.00/2500.00",
            "2026-01-09 500.00/0.00/120.00/380.00 EUR | 2500.00/0.00/612.00/1888.00",
        ]
    );
    let spent = register.lines[1].fx.as_ref().unwrap();
    assert_eq!(spent.amount, lei("120"));
    // Later in the period the balance comes as the opening of the day.
    let later = ledger
        .currency_register(&sym("542.2"), day("2026-01-08"), day("2026-01-31"))
        .unwrap();
    assert_eq!(
        days(&later),
        ["2026-01-09 500.00/0.00/120.00/380.00 EUR | 2500.00/0.00/612.00/1888.00"]
    );

    // Lei and currency do not share an account.
    let refused = ledger.add_cash_line(
        &admin,
        &lei_line("542.2", "2026-01-10", "625", "542.2", "10"),
    );
    assert!(refused.unwrap_err().to_string().contains("valută"));
    let refused = ledger.add_fx_line(
        &admin,
        &fx_line("542.1", "2026-01-10", "625", "542.1", "10", "5"),
    );
    assert!(refused.unwrap_err().to_string().contains("sume în lei"));
    let refused = ledger.add_fx_line(
        &admin,
        &fx_line("5314", "2026-01-10", "542.1", "5314", "10", "5"),
    );
    assert!(refused.unwrap_err().to_string().contains("sume în lei"));

    // Month end: the advance in currency is revalued, the one in lei is not.
    let rates = BTreeMap::from([("EUR".to_owned(), "5.2".parse::<Rate>().unwrap())]);
    let rows = ledger.revaluation(&rates).unwrap();
    let found: Vec<String> = rows
        .iter()
        .map(|r| {
            format!(
                "{} {} {} {} {}",
                r.account, r.balance_fx, r.balance_lei, r.recomputed, r.difference
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            "5314 500.00 2500.00 2600.00 -100.00",
            "542.2 380.00 1888.00 1976.00 -88.00",
        ]
    );
    ledger
        .close_revaluation(&admin, &rates, &[sym("5314"), sym("542.2")])
        .unwrap();
    assert_eq!(balance(&ledger, "542.2"), "1976.00");
    // The difference is a line of the register, without a currency.
    let register = ledger
        .currency_register(&sym("542.2"), day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert!(register.lines.last().unwrap().fx.is_none());
    assert_eq!(
        days(&register).last().unwrap(),
        "2026-01-31 380.00/0.00/0.00/380.00 EUR | 1888.00/88.00/0.00/1976.00"
    );
}

#[test]
fn lei_typed_into_an_advance_in_currency_stop_the_revaluation() {
    let mut ledger = books();
    analytic(&mut ledger, "542.2");
    ledger
        .add_fx_line(
            &user(),
            &fx_line("542.2", "2026-01-05", "542.2", "581", "100", "5"),
        )
        .unwrap();
    post(&mut ledger, "2026-01-07", "J1", "625", "542.2", "50");
    let rates = BTreeMap::from([("EUR".to_owned(), "5.2".parse::<Rate>().unwrap())]);
    let refused = ledger.revaluation(&rates).unwrap_err().to_string();
    assert!(refused.contains("lei și în valută"), "{refused}");
}

#[test]
fn a_currency_register_has_one_row_a_day_with_the_brought_balance() {
    let mut ledger = books();
    let admin = user();
    // The opening balance in lei and in currency.
    ledger
        .add_fx_line(
            &admin,
            &fx_line("5124", "2026-01-05", "5124", "581", "100", "5"),
        )
        .unwrap();
    ledger
        .add_fx_line(
            &admin,
            &fx_line("5124", "2026-01-05", "581", "5124", "40", "5.05"),
        )
        .unwrap();
    ledger
        .set_opening_fx(&admin, &sym("5124"), "EUR", lei("10"))
        .unwrap();
    let register = ledger
        .currency_register(&sym("5124"), day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert_eq!(
        days(&register),
        [
            "2025-12-31 0.00/10.00/0.00/10.00 EUR | 0.00/0.00/0.00/0.00",
            "2026-01-05 10.00/100.00/40.00/70.00 EUR | 0.00/500.00/202.00/298.00",
        ]
    );
}

fn note(account: &str, partner: i64, amount: &str, settle: &[(i64, &str)]) -> NewInstrument {
    NewInstrument {
        account: sym(account),
        partner,
        number: "BO1".into(),
        date: day("2026-01-10"),
        due: day("2026-02-10"),
        amount: lei(amount),
        alert: false,
        notes: String::new(),
        settle: settle
            .iter()
            .map(|(document, amount)| Allocation {
                document: *document,
                amount: lei(amount),
            })
            .collect(),
    }
}

fn pay_note(instrument: i64, date: &str, amount: &str) -> NewSettlement {
    NewSettlement {
        entry: None,
        date: Some(day(date)),
        number: "OP1".into(),
        bank: Some(sym("5121")),
        shares: vec![InstrumentShare {
            instrument,
            amount: lei(amount),
        }],
    }
}

/// `number:base:vat` of the payments in the purchase journal of a month.
fn journal(ledger: &Ledger, from: &str, to: &str) -> Vec<String> {
    ledger
        .vat_journal(Direction::In, day(from), day(to))
        .unwrap()
        .rows
        .iter()
        .map(|r| {
            let paid = r.paid.unwrap_or_default();
            let unpaid = r.unpaid.unwrap_or_default();
            format!("{}:{}+{}:{}", r.number, paid.base, paid.vat, unpaid.total)
        })
        .collect()
}

#[test]
fn cash_vat_of_a_note_becomes_due_when_the_bank_pays_it() {
    let mut ledger = books();
    let supplier = supplier(&mut ledger);
    let mut head = header(Direction::In, "TI1", supplier, "2026-01-05");
    head.cash_vat = true;
    let invoice = validated(&mut ledger, &head, &[line("1", "100", "628")]);
    let admin = user();

    // The whole amount of the note must be assigned, and no more than it.
    let short = note("403", supplier, "121", &[(invoice, "100")]);
    let refused = ledger
        .add_instrument(&admin, &short)
        .unwrap_err()
        .to_string();
    assert!(refused.contains("Suma rămasă nu este nulă"), "{refused}");
    let over = note("403", supplier, "100", &[(invoice, "121")]);
    assert!(ledger.add_instrument(&admin, &over).is_err());

    let id = ledger
        .add_instrument(&admin, &note("403", supplier, "121", &[(invoice, "121")]))
        .unwrap();
    assert_eq!(unpaid(&ledger, invoice), "0.00");
    // The note moves the debt, not the tax.
    assert_eq!(balance(&ledger, "4428.TP"), "21.00");
    assert_eq!(
        journal(&ledger, "2026-01-01", "2026-01-31"),
        ["TI1:0.00+0.00:121.00"]
    );

    ledger
        .settle_instruments(&admin, &pay_note(id, "2026-02-10", "60.50"))
        .unwrap();
    assert!(entries(&ledger).contains(&"4426=4428.TP 10.50".to_owned()));
    assert_eq!(unpaid(&ledger, invoice), "0.00");
    assert_eq!(
        journal(&ledger, "2026-02-01", "2026-02-28"),
        ["TI1:50.00+10.50:60.50"]
    );
    let register = ledger
        .cash_register(&sym("5121"), day("2026-02-01"), day("2026-02-28"))
        .unwrap();
    assert_eq!(register.days.last().unwrap().vat_out, lei("10.50"));
    assert!(ledger.broken_links(Direction::In).unwrap().is_empty());

    ledger
        .settle_instruments(&admin, &pay_note(id, "2026-03-02", "60.50"))
        .unwrap();
    assert_eq!(balance(&ledger, "4428.TP"), "0.00");
    assert_eq!(balance(&ledger, "4426"), "21.00");
    assert_eq!(
        journal(&ledger, "2026-04-01", "2026-04-30"),
        Vec::<String>::new()
    );

    // Without the bank entry, the tax waits again. It cannot go from the journal.
    let bank = ledger
        .entries(day("2026-03-02"), day("2026-03-02"))
        .unwrap()
        .into_iter()
        .find(|e| e.debit == sym("403"))
        .unwrap();
    assert!(ledger.delete_entry(&admin, bank.id).is_err());
    ledger.delete_cash_line(&admin, bank.id).unwrap();
    assert_eq!(balance(&ledger, "4428.TP"), "10.50");
    assert_eq!(unpaid(&ledger, invoice), "0.00");

    // Devalidating and validating again keeps the recorded payments.
    let journal_before = journal(&ledger, "2026-02-01", "2026-02-28");
    ledger.devalidate_document(&admin, invoice, false).unwrap();
    ledger.validate_documents(&admin, &[invoice]).unwrap();
    assert_eq!(journal(&ledger, "2026-02-01", "2026-02-28"), journal_before);
    assert_eq!(balance(&ledger, "4428.TP"), "10.50");
}

#[test]
fn the_invoice_carries_the_customers_item_codes_and_the_total_weight() {
    let mut ledger = books();
    let customer = customer(&mut ledger);
    let item = Item {
        name: "CUTIE".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        weight: "0.250".parse().unwrap(),
        ..Item::default()
    };
    let item = ledger.save_item(&user(), None, &item).unwrap().id;
    let extras = ItemExtras {
        codes: vec![CustomerCode {
            partner: customer,
            code: "X-77".into(),
        }],
        ..ItemExtras::default()
    };
    ledger.save_item_extras(&user(), item, &extras).unwrap();
    let warehouse = Warehouse {
        name: "DEPOZIT".into(),
        ..Warehouse::default()
    };
    let warehouse = ledger.save_warehouse(&user(), None, &warehouse).unwrap().id;
    let goods = NewLine {
        item_type: Some("01".into()),
        warehouse: Some(warehouse),
        item: Some(item),
        quantity: "3".parse().unwrap(),
        price: "10".parse().unwrap(),
        ..NewLine::default()
    };
    let head = header(Direction::Out, "1", customer, "2026-01-05");
    let sale = validated(&mut ledger, &head, &[goods, line("1", "5", "704")]);
    let printed = ledger.print_invoice(&Company::default(), sale).unwrap();
    assert_eq!(printed.lines[0].client_code, "X-77");
    assert_eq!(printed.lines[1].client_code, "");
    assert_eq!(printed.weight.to_string(), "0.750");
}

/// A BIFF8 workbook of one sheet of texts, in a compound file of 512-byte sectors.
fn xls(rows: &[&[&str]]) -> Vec<u8> {
    fn record(out: &mut Vec<u8>, kind: u16, content: &[u8]) {
        out.extend(kind.to_le_bytes());
        out.extend(u16::try_from(content.len()).unwrap().to_le_bytes());
        out.extend(content);
    }
    const END: u32 = 0xFFFF_FFFE;
    let bof = [0x00, 0x06, 0x05, 0x00, 0, 0, 0, 0];
    let mut stream = Vec::new();
    record(&mut stream, 0x0809, &bof);
    // The only sheet starts after this record and the end of the workbook part.
    let start = u32::try_from(stream.len() + 4 + 8 + 4).unwrap();
    let mut bound = start.to_le_bytes().to_vec();
    bound.extend([0, 0, 0, 0]);
    record(&mut stream, 0x0085, &bound);
    record(&mut stream, 0x000A, &[]);
    record(&mut stream, 0x0809, &bof);
    for (row, cells) in rows.iter().enumerate() {
        for (column, text) in cells.iter().enumerate() {
            let mut content = Vec::new();
            content.extend(u16::try_from(row).unwrap().to_le_bytes());
            content.extend(u16::try_from(column).unwrap().to_le_bytes());
            content.extend(0_u16.to_le_bytes());
            content.extend(u16::try_from(text.len()).unwrap().to_le_bytes());
            content.push(0);
            content.extend(text.as_bytes());
            record(&mut stream, 0x0204, &content);
        }
    }
    record(&mut stream, 0x000A, &[]);
    // A stream this long stays out of the small-stream area.
    let length = stream.len().max(4096);
    stream.resize(length, 0);
    let sectors = stream.len().div_ceil(512);
    let mut fat = vec![0xFFFF_FFFD_u32, END];
    for at in 0..sectors {
        let next = u32::try_from(at + 3).unwrap();
        fat.push(if at + 1 == sectors { END } else { next });
    }
    fat.resize(128, 0xFFFF_FFFF);
    let entry = |name: &str, kind: u8, first: u32, size: usize| {
        let mut out: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let named = u16::try_from(out.len() + 2).unwrap();
        out.resize(64, 0);
        out.extend(named.to_le_bytes());
        out.push(kind);
        out.resize(116, 0);
        out.extend(first.to_le_bytes());
        out.extend(u32::try_from(size).unwrap().to_le_bytes());
        out.resize(128, 0);
        out
    };
    let mut directory = entry("Root Entry", 5, END, 0);
    directory.extend(entry("Workbook", 2, 2, stream.len()));
    directory.resize(512, 0);
    let mut file = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    file.resize(30, 0);
    file.extend(9_u16.to_le_bytes());
    file.resize(48, 0);
    file.extend(1_u32.to_le_bytes());
    file.resize(56, 0);
    file.extend(4096_u32.to_le_bytes());
    file.extend(END.to_le_bytes());
    file.extend(0_u32.to_le_bytes());
    file.extend(END.to_le_bytes());
    file.resize(76, 0);
    file.extend(0_u32.to_le_bytes());
    file.resize(512, 0xFF);
    file.extend(fat.iter().flat_map(|n| n.to_le_bytes()));
    file.extend(directory);
    stream.resize(sectors * 512, 0);
    file.extend(stream);
    file
}

#[test]
fn fixed_assets_come_from_an_old_workbook() {
    let mut ledger = books();
    let file = xls(&[
        &[
            "denumire",
            "cod_clasa",
            "data",
            "valoare",
            "durata_luni",
            "cont",
            "cont_amortizare",
            "cont_cheltuiala",
        ],
        &[
            "LAPTOP \"A\"; 15",
            "2.2.9.",
            "2026-01-10",
            "6000",
            "24",
            "2132",
            "2813",
            "6811",
        ],
    ]);
    let imported = ledger.import_assets_xls(&user(), &file).unwrap();
    assert_eq!(imported.added, 1);
    let assets = ledger.assets().unwrap();
    assert_eq!(assets[0].asset.name, "LAPTOP \"A\"; 15");
    assert_eq!(assets[0].asset.value, lei("6000"));
    // A second reading adds nothing.
    assert_eq!(ledger.import_assets_xls(&user(), &file).unwrap().skipped, 1);
    assert!(
        ledger
            .import_assets_xls(&user(), b"not a workbook")
            .is_err()
    );
}

#[test]
fn a_bank_statement_comes_from_an_old_workbook() {
    let ledger = books();
    let file = xls(&[
        &["Data", "Debit", "Credit", "Beneficiar", "Detalii"],
        &["05.03.2026", "", "121.00", "CLIENT UNU", "factura 1"],
        &["06.03.2026", "50.00", "", "FURNIZOR", "comision"],
    ]);
    let found = ledger
        .preview_statement(&sym("5121"), "extras.xls", &file, &BTreeMap::new())
        .unwrap();
    assert_eq!(found.file.format, "CSV");
    let read: Vec<_> = found
        .proposals
        .iter()
        .map(|p| (p.transaction.incoming, p.transaction.amount))
        .collect();
    assert_eq!(read, [(true, lei("121")), (false, lei("50"))]);
}

#[test]
fn invoices_come_from_a_table_of_lines() {
    let mut ledger = books();
    let text = "FurnizorNume;FurnizorCIF;ClientNume;ClientCIF;FacturaNumar;FacturaData;Descriere;UM;Cantitate;Pret;ProcTVA;Cont\n\
        HARTIE SRL;RO1243;;98765438;H1;10.01.2026;Hartie A4;top;10;20,5;21;6028\n\
        HARTIE SRL;RO1243;;98765438;H1;10.01.2026;Toner;buc;1;1.000,00;21;6028\n\
        HARTIE SRL;RO1243;;98765438;H2;11.01.2026;Dosare;buc;4;2;21;6028\n\
        HARTIE SRL;RO1243;;98765438;;11.01.2026;Fara numar;buc;1;1;21;6028\n\
        VANZATOR SRL;98765438;CUMPARATOR SRL;RO1235;V1;12.01.2026;Servicii;ora;2;100;21;704\n";
    let data = libreconta_core::import_file::read("facturi.csv", text.as_bytes()).unwrap();
    let options = ImportOptions {
        company_tax_code: "98765438".into(),
        ..ImportOptions::default()
    };
    let report = ledger
        .import(
            &user(),
            ImportKind::Invoices,
            "facturi.csv",
            &data,
            &options,
        )
        .unwrap();
    let outcomes: Vec<String> = report
        .rows
        .iter()
        .map(|r| format!("{} {:?}", r.label, r.outcome))
        .collect();
    assert_eq!(outcomes, ["H1 Added", "H2 Added", "? Failed", "V1 Added"]);
    let filter = DocumentFilter::default();
    let purchases = ledger.documents(Direction::In, &filter).unwrap();
    let found: Vec<String> = purchases
        .iter()
        .map(|d| format!("{} {} {}", d.header.number, d.partner_name, d.total))
        .collect();
    assert_eq!(found, ["H1 HARTIE SRL 1458.05", "H2 HARTIE SRL 9.68"]);
    let sales = ledger.documents(Direction::Out, &filter).unwrap();
    assert_eq!(sales[0].total, lei("242"));
    assert!(!sales[0].validated);
    // The same file a second time adds nothing.
    let again = ledger
        .import(
            &user(),
            ImportKind::Invoices,
            "facturi.csv",
            &data,
            &options,
        )
        .unwrap();
    assert!(
        again
            .rows
            .iter()
            .all(|r| format!("{:?}", r.outcome) != "Added")
    );
}

#[test]
fn lei_typed_on_a_line_in_currency_hold_while_the_rate_stays() {
    let mut ledger = books();
    let supplier = supplier(&mut ledger);
    let mut head = FxHeader {
        header: header(Direction::In, "E1", supplier, "2026-01-05"),
        currency: "EUR".into(),
        rate: Some("5".parse().unwrap()),
        reception_rate: Some("5".parse().unwrap()),
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let document = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    let new = NewFxLine {
        line: line("10", "10", "628"),
        ..NewFxLine::default()
    };
    let id = ledger.save_fx_line(&user(), document, None, &new).unwrap();
    let lei_of = |ledger: &Ledger| {
        let d = ledger.document(document).unwrap();
        (d.value.to_string(), d.vat.to_string(), d.total.to_string())
    };
    let text = |v: &str, t: &str, s: &str| (v.to_owned(), t.to_owned(), s.to_owned());
    assert_eq!(lei_of(&ledger), text("500.00", "105.00", "605.00"));
    ledger
        .set_fx_line_lei(
            &user(),
            document,
            id,
            Some(lei("500.10")),
            Some(lei("105.02")),
        )
        .unwrap();
    assert_eq!(lei_of(&ledger), text("500.10", "105.02", "605.12"));
    ledger
        .save_fx_document(&user(), Some(document), &head)
        .unwrap();
    assert_eq!(lei_of(&ledger), text("500.10", "105.02", "605.12"));
    // Another rate computes the line again.
    head.rate = Some("5.1".parse().unwrap());
    head.reception_rate = Some("5.1".parse().unwrap());
    ledger
        .save_fx_document(&user(), Some(document), &head)
        .unwrap();
    assert_eq!(lei_of(&ledger), text("510.00", "107.10", "617.10"));
    let negative = ledger.set_fx_line_lei(&user(), document, id, Some(lei("-1")), None);
    assert!(negative.is_err());
}

#[test]
fn the_excise_of_a_sale_is_booked_apart_and_adds_nothing_to_it() {
    let mut ledger = books();
    let customer = customer(&mut ledger);
    let head = header(Direction::Out, "1", customer, "2026-01-05");
    let sale = draft(&mut ledger, &head, &[line("1", "1000", "707")]);
    let excise = SaleExcise {
        debit: "635".into(),
        credit: "446".into(),
        amount: lei("120"),
    };
    ledger.save_sale_excise(&user(), sale, &excise).unwrap();
    ledger.validate_documents(&user(), &[sale]).unwrap();
    assert_eq!(
        entries(&ledger),
        [
            "4111.00001=707 1000.00",
            "4111.00001=4427 210.00",
            "635=446 120.00"
        ]
    );
    assert_eq!(unpaid(&ledger, sale), "1210.00");
    let printed = ledger.print_invoice(&Company::default(), sale).unwrap();
    assert!(
        printed
            .mentions
            .contains(&"Din care accize: 120.00 lei".to_owned())
    );
    assert!(ledger.save_sale_excise(&user(), sale, &excise).is_err());
    ledger.devalidate_document(&user(), sale, false).unwrap();
    assert!(entries(&ledger).is_empty());
}

#[test]
fn the_e_invoice_names_the_lot_that_was_sold() {
    let mut ledger = books();
    let item = Item {
        name: "MEDICAMENT".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        ..Item::default()
    };
    let item = ledger.save_item(&user(), None, &item).unwrap().id;
    let flags = ItemFlags {
        item,
        lots: true,
        d394_code: String::new(),
    };
    ledger.save_item_flags(&user(), &flags).unwrap();
    let mut options = ledger.options().unwrap();
    options.lot_tracking = true;
    ledger.save_options(&user(), &options).unwrap();
    let warehouse = Warehouse {
        name: "DEPOZIT".into(),
        ..Warehouse::default()
    };
    let warehouse = ledger.save_warehouse(&user(), None, &warehouse).unwrap().id;
    let supplier = supplier(&mut ledger);
    let buyer = Partner {
        name: "CUMPĂRĂTOR SRL".into(),
        tax_code: "RO1243".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. B 2".into(),
        ..Partner::default()
    };
    let buyer = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &buyer)
        .unwrap()
        .id;
    let goods = NewLine {
        item_type: Some("01".into()),
        warehouse: Some(warehouse),
        item: Some(item),
        quantity: "1".parse().unwrap(),
        price: "10".parse().unwrap(),
        ..NewLine::default()
    };
    let chosen = |expiry: Option<&str>| Chosen {
        lot: "L-17".into(),
        expiry: expiry.map(day),
        ..Chosen::default()
    };
    let head = header(Direction::In, "F1", supplier, "2026-01-05");
    let purchase = draft(&mut ledger, &head, std::slice::from_ref(&goods));
    let line = ledger.lines(purchase).unwrap()[0].id;
    ledger
        .choose_line(&user(), purchase, line, &chosen(Some("2027-01-31")))
        .unwrap();
    ledger.validate_documents(&user(), &[purchase]).unwrap();
    let head = header(Direction::Out, "1", buyer, "2026-01-10");
    let sale = draft(&mut ledger, &head, &[goods]);
    let line = ledger.lines(sale).unwrap()[0].id;
    ledger
        .choose_line(&user(), sale, line, &chosen(None))
        .unwrap();
    ledger.validate_documents(&user(), &[sale]).unwrap();
    let company = Company {
        code: "0001".into(),
        name: "VÂNZĂTOR SRL".into(),
        tax_code: "98765438".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. A 1".into(),
        ..Company::default()
    };
    let file = ledger.efactura_generate(&user(), &company, sale).unwrap();
    let xml = ledger.efactura_file(file.id).unwrap().1;
    assert!(
        xml.contains("listID=\"NB\">L-17 / 2027-01-31</cbc:ItemClassificationCode>"),
        "{xml}"
    );
    if let Some(folder) = std::env::var_os("FISCAL_XML_DIR") {
        std::fs::write(std::path::Path::new(&folder).join("efactura-lot.xml"), xml).unwrap();
    }
}

struct Bank(u16, &'static str);

impl Http for Bank {
    fn send(&self, request: Request) -> libreconta_core::Result<Response> {
        assert_eq!(request.url, "https://curs.bnr.ro/nbrfxrates10days.xml");
        assert!(request.headers.is_empty() && request.body.is_empty());
        Ok(Response {
            status: self.0,
            body: self.1.as_bytes().to_vec(),
        })
    }
}

#[test]
fn the_rates_come_from_the_national_bank_when_asked() {
    let mut ledger = books();
    let xml = "<?xml version=\"1.0\"?><DataSet xmlns=\"http://www.bnr.ro/xsd\"><Body><OrigCurrency>RON</OrigCurrency>\
        <Cube date=\"2026-01-07\"><Rate currency=\"EUR\">5.0900</Rate></Cube>\
        <Cube date=\"2026-01-08\"><Rate currency=\"EUR\">5.0800</Rate></Cube></Body></DataSet>";
    assert_eq!(ledger.fetch_bnr_rates(&user(), &Bank(200, xml)).unwrap(), 2);
    // The rate of an operation is that of the banking day before it.
    let rate = ledger.rate_for("EUR", day("2026-01-09")).unwrap().unwrap();
    assert_eq!(rate.date, day("2026-01-08"));
    assert!(ledger.fetch_bnr_rates(&user(), &Bank(503, "")).is_err());
}

#[test]
fn a_start_after_january_shows_the_entries_of_the_turnover_taken_over() {
    let mut ledger = Ledger::in_memory().unwrap();
    let amount = |text: &str| Sides::debit(lei(text));
    for (account, initial, prior) in [
        ("5121", amount("100"), amount("250")),
        ("1012", Sides::credit(lei("100")), Sides::credit(lei("250"))),
    ] {
        let line = Opening {
            account: sym(account),
            initial,
            prior,
        };
        ledger.set_opening(&user(), &line).unwrap();
    }
    ledger
        .validate_opening(&user(), "2026-03".parse().unwrap())
        .unwrap();
    let text: Vec<String> = ledger
        .turnover_entries()
        .unwrap()
        .iter()
        .map(|e| format!("{} {}={} {}", e.date, e.debit, e.credit, e.amount))
        .collect();
    assert_eq!(
        text,
        ["2026-02-28 891=1012 150.00", "2026-02-28 5121=891 150.00"]
    );
}

#[test]
fn a_supplier_on_a_cash_account_is_paid_when_the_invoice_is_validated() {
    let mut ledger = books();
    let cash = Partner {
        name: "NUMERAR".into(),
        account: Some(sym("5311")),
        ..Partner::default()
    };
    let cash = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &cash)
        .unwrap()
        .id;
    let head = header(Direction::In, "B1", cash, "2026-01-05");
    let id = validated(&mut ledger, &head, &[line("1", "100", "628")]);
    assert_eq!(unpaid(&ledger, id), "0.00");
    assert!(
        ledger
            .pay(&user(), id, &payment("2026-01-06", "5311", "1"))
            .is_err()
    );
}

#[test]
fn a_payment_file_of_entries_settles_the_invoice_it_names() {
    let mut ledger = books();
    let customer = customer(&mut ledger);
    let head = header(Direction::Out, "77", customer, "2026-01-05");
    let sale = validated(&mut ledger, &head, &[line("1", "100", "707")]);
    let text = "data;numar;debit;credit;suma;NR. DOC\n06.01.2026;C1;5311;4111.00001;121;77\n";
    let data = libreconta_core::import_file::read("note.csv", text.as_bytes()).unwrap();
    ledger
        .import(
            &user(),
            ImportKind::Entries,
            "note.csv",
            &data,
            &ImportOptions::default(),
        )
        .unwrap();
    assert_eq!(unpaid(&ledger, sale), "0.00");
}

#[test]
fn an_automatic_account_may_be_an_analytic() {
    let mut ledger = books();
    analytic(&mut ledger, "5311.1");
    let mut accounts = ledger.auto_accounts().unwrap();
    accounts.cash = "5311.1".into();
    ledger.save_auto_accounts(&user(), &accounts).unwrap();
    assert_eq!(ledger.auto_accounts().unwrap().cash, "5311.1");
    accounts.cash = "9999".into();
    assert!(ledger.save_auto_accounts(&user(), &accounts).is_err());
}

#[test]
fn the_sales_situation_names_the_agent_of_each_invoice() {
    let mut ledger = books();
    let customer = customer(&mut ledger);
    let agent = Agent {
        name: "DOBRE".into(),
        ..Agent::default()
    };
    let agent = ledger.save_agent(&user(), None, &agent).unwrap().id;
    let mut head = header(Direction::Out, "1", customer, "2026-01-05");
    head.agent = Some(agent);
    validated(&mut ledger, &head, &[line("1", "100", "704")]);
    let other = header(Direction::Out, "2", customer, "2026-01-06");
    validated(&mut ledger, &other, &[line("1", "50", "704")]);

    let rows = ledger
        .commercial_report(Report::Sales, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    let named: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| (r.number.as_str(), r.agent.as_str()))
        .collect();
    assert_eq!(named, [("1", "DOBRE"), ("2", "")]);
}

#[test]
fn the_tags_of_an_order_line_go_to_its_invoice() {
    let mut ledger = books();
    let warehouse = Warehouse {
        name: "DEPOZIT".into(),
        ..Warehouse::default()
    };
    let warehouse = ledger.save_warehouse(&user(), None, &warehouse).unwrap();
    let item = Item {
        name: "CUTIE".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        ..Item::default()
    };
    ledger.save_item(&user(), None, &item).unwrap();
    let activity = Group {
        code: "A1".into(),
        name: "Magazin".into(),
        ..Group::default()
    };
    let activity = ledger
        .save_group(&user(), GroupCategory::Activities, None, &activity)
        .unwrap()
        .id;
    // The company is the client, so this is an order to a supplier.
    let file = format!(
        "<Comenzi><Comanda><Antet><FurnizorNume>Depozit</FurnizorNume><FurnizorCIF>1243</FurnizorCIF>
         <ClientCIF>1235</ClientCIF><ComandaData>03.02.2026</ComandaData></Antet><Detalii><Continut>
         <Linie><Descriere>CUTIE</Descriere><CodArticolFurnizor>00000001</CodArticolFurnizor>
          <Cantitate>2</Cantitate><Pret>10</Pret>
          <Gestiune>{}</Gestiune><Activitate>magazin</Activitate><PretVanzare>15</PretVanzare>
          <InformatiiSuplimentare>raft 3</InformatiiSuplimentare></Linie>
         </Continut></Detalii></Comanda></Comenzi>",
        warehouse.code
    );
    let data = libreconta_core::import_file::read("C.xml", file.as_bytes()).unwrap();
    let options = ImportOptions {
        company_tax_code: "1235".into(),
        ..ImportOptions::default()
    };
    ledger
        .import(&user(), ImportKind::Orders, "C.xml", &data, &options)
        .unwrap();
    let today = day("2026-02-05");
    let order = ledger.orders(&OrderFilter::default(), today).unwrap()[0].clone();
    let line = &ledger.order(order.id, today).unwrap().lines[0];
    let tag = OrderLineTag {
        warehouse: Some(warehouse.id),
        activity: Some(activity),
        notes: "raft 3".into(),
        sale_price: Some("15".parse().unwrap()),
    };
    assert_eq!(line.tag, tag);

    let head = header(Direction::In, "F1", order.header.partner, "2026-02-05");
    let purchase = draft(&mut ledger, &head, &[]);
    let pick = OrderPick {
        order_line: line.id,
        quantity: "2".parse().unwrap(),
        warehouse: None,
    };
    ledger.take_from_orders(&user(), purchase, &[pick]).unwrap();
    let made = &ledger.lines(purchase).unwrap()[0];
    assert_eq!(made.warehouse, Some(warehouse.id));
    assert_eq!(made.notes, "raft 3");
    assert_eq!(made.sale_price, Some("15".parse().unwrap()));
    assert_eq!(
        ledger.line_activities(purchase).unwrap()[&made.id],
        activity
    );
}

#[test]
fn the_journal_knows_the_project_of_the_lines_of_an_entry() {
    let mut ledger = books();
    let project = Group {
        code: "P1".into(),
        name: "Hală".into(),
        ..Group::default()
    };
    let project = ledger
        .save_group(&user(), GroupCategory::Projects, None, &project)
        .unwrap()
        .id;
    let from = supplier(&mut ledger);
    let head = header(Direction::In, "F1", from, "2026-02-05");
    let new = [line("1", "100", "628"), line("1", "50", "605")];
    let purchase = draft(&mut ledger, &head, &new);
    let first = ledger.lines(purchase).unwrap()[0].id;
    ledger
        .set_line_project(&user(), purchase, false, first, Some(project))
        .unwrap();
    ledger.validate_documents(&user(), &[purchase]).unwrap();
    let entries = ledger
        .entries(day("2026-02-01"), day("2026-02-28"))
        .unwrap();
    let marked: Vec<i64> = ledger
        .entry_projects(&entries)
        .unwrap()
        .iter()
        .map(|(id, _)| *id)
        .collect();
    let of_project: Vec<String> = entries
        .iter()
        .filter(|e| marked.contains(&e.id))
        .map(|e| e.debit.to_string())
        .collect();
    // The line on 628 has the project; the other line and the VAT of both do not.
    assert_eq!(of_project, ["628"]);

    // A line of the cash register has the project that was chosen for it.
    let typed = |project| CashLine {
        project,
        ..lei_line("5311", "2026-02-07", "628", "5311", "10")
    };
    assert!(ledger.add_cash_line(&user(), &typed(Some(999))).is_err());
    let paid = ledger
        .add_cash_line(&user(), &typed(Some(project)))
        .unwrap();
    let of = |ledger: &Ledger, id| {
        let entry = ledger.entry(id).unwrap();
        ledger.entry_projects(&[entry]).unwrap()
    };
    assert_eq!(of(&ledger, paid), [(paid, project)]);
    let changed = ledger
        .change_cash_line(&user(), paid, &typed(None))
        .unwrap();
    assert!(of(&ledger, changed).is_empty());
}
