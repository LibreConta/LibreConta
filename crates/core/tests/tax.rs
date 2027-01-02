//! Profit tax of a first quarter, with the figures of a reference program session, the micro
//! tax of the same books and declaration 100.
#![allow(clippy::unwrap_used)]

mod common;

use common::{balance, books, day, draft, dump, entries, header, lei, line, post, supplier, user};
use libreconta_core::Error;
use libreconta_core::closing::Step;
use libreconta_core::company::Company;
use libreconta_core::d100::declaration_100_xml;
use libreconta_core::d101::declaration_101_xml;
use libreconta_core::document::{Deductibility, Direction, NewLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::payroll_setup::Representative;
use libreconta_core::period::Month;
use libreconta_core::report::TrialBalanceOptions;
use libreconta_core::shareholder::{NewDividend, Shareholder};
use libreconta_core::tax::{ManualRow, Regime, TaxInput, TaxSettings};

/// Ends the current month with its VAT and result steps.
fn close(ledger: &mut Ledger) {
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
}

/// The accounts of the observed quarter. January is closed, so its turnover must count.
fn quarter() -> Ledger {
    let mut ledger = books();
    post(&mut ledger, "2026-01-10", "1", "607", "371", "1160");
    post(&mut ledger, "2026-01-12", "2", "4111", "707", "2255.50");
    close(&mut ledger);

    let partner = supplier(&mut ledger);
    let purchase = header(Direction::In, "F1", partner, "2026-02-03");
    // 200 of fuel with half deductible VAT puts 221 on 6022.
    let fuel = NewLine {
        deductibility: Deductibility::Half,
        ..line("1", "200", "6022")
    };
    let id = draft(&mut ledger, &purchase, &[fuel]);
    ledger.validate_documents(&user(), &[id]).unwrap();
    post(&mut ledger, "2026-02-05", "3", "6028", "401", "100");
    post(&mut ledger, "2026-02-06", "4", "401", "609", "50");
    close(&mut ledger);

    post(&mut ledger, "2026-03-04", "5", "628", "401", "550");
    post(&mut ledger, "2026-03-05", "6", "6651", "5124", "8");
    post(&mut ledger, "2026-03-06", "7", "5124", "7651", "3");
    post(&mut ledger, "2026-03-07", "8", "401", "767", "10");
    ledger
}

#[test]
fn profit_tax_of_the_quarter_equals_the_reference() {
    let mut ledger = quarter();
    let t = ledger.tax_statement().unwrap();
    assert_eq!(t.from, day("2026-01-01"));
    let row = |account: &str| {
        let r = t.rows.iter().find(|r| r.account == account).unwrap();
        (r.turnover.to_string(), r.excluded.to_string())
    };
    for (account, turnover, excluded) in [
        ("6022", "221.00", "110.50"),
        ("6028", "100.00", "0.00"),
        ("607", "1160.00", "0.00"),
        ("609", "-50.00", "0.00"),
        ("628", "550.00", "0.00"),
        ("6651", "8.00", "0.00"),
        ("707", "2255.50", "0.00"),
        ("7651", "3.00", "0.00"),
        ("767", "10.00", "0.00"),
    ] {
        assert_eq!(
            row(account),
            (turnover.into(), excluded.into()),
            "{account}"
        );
    }
    assert_eq!(
        (t.income, t.expenses, t.deductible_expenses),
        (lei("2268.50"), lei("1989"), lei("1878.50"))
    );
    assert_eq!(t.protocol_limit, lei("5.59"));
    assert_eq!(t.sponsorship_limit, lei("12.48"));
    assert_eq!(
        (t.gross_profit, t.base, t.tax),
        (lei("390"), lei("390"), lei("62.40"))
    );
    assert_eq!((t.booked, t.due), (lei("0"), lei("62")));

    let made = ledger.close_tax(&user()).unwrap();
    assert_eq!(made.len(), 1);
    let entry = &made[0];
    assert_eq!(
        (entry.date, entry.document.as_str(), entry.amount),
        (day("2026-03-31"), "", lei("62"))
    );
    assert_eq!(entry.explanation, "Impozit pe profit");
    assert!(entries(&ledger).contains(&"691=4411 62.00".to_owned()));
    // Booking it does not change the calculation, and nothing is left to book.
    let after = ledger.tax_statement().unwrap();
    assert_eq!(
        (after.tax, after.booked, after.due),
        (lei("62.40"), lei("62"), lei("0"))
    );
    assert!(matches!(
        ledger.close_tax(&user()),
        Err(Error::AlreadyValidated(_))
    ));

    let declared = ledger.declaration_100("2026-03".parse().unwrap()).unwrap();
    assert_eq!(declared.due, day("2026-04-25"));
    let taken: Vec<_> = declared
        .rows
        .iter()
        .filter(|r| r.taken)
        .map(|r| (r.code, r.due_amount))
        .collect();
    assert_eq!(taken, [(103, lei("62"))]);

    ledger.undo_step(&user(), Step::Tax).unwrap();
    assert_eq!(balance(&ledger, "4411"), "0.00");
}

/// As in the reference program, the tax page undoes and books the tax while `Închidere conturi` stays
/// validated. The reference program then leaves the difference on 691 (116.00 booked, 62.00 closed).
#[test]
fn the_tax_is_undone_and_booked_again_with_the_accounts_closed() {
    let mut ledger = quarter();
    let earlier = balance(&ledger, "121");
    ledger.close_tax(&user()).unwrap();
    ledger.close_result(&user()).unwrap();
    let closed = |ledger: &Ledger| -> Vec<String> {
        let lines = ledger.step_entries(Step::Result).unwrap();
        let mut lines: Vec<String> = lines
            .iter()
            .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
            .collect();
        lines.sort();
        lines
    };
    let before = closed(&ledger);
    assert!(before.contains(&"121=691 62.00".to_owned()), "{before:?}");
    let profit = balance(&ledger, "121");

    ledger.undo_step(&user(), Step::Tax).unwrap();
    assert_eq!(balance(&ledger, "4411"), "0.00");
    assert_eq!(balance(&ledger, "691"), "0.00");
    let without: Vec<String> = before
        .iter()
        .filter(|l| !l.contains("691"))
        .cloned()
        .collect();
    assert_eq!(closed(&ledger), without);
    // The calculation is that of the open quarter.
    assert_eq!(ledger.tax_statement().unwrap().due, lei("62"));

    ledger.close_tax(&user()).unwrap();
    assert_eq!(closed(&ledger), before);
    assert_eq!(balance(&ledger, "691"), "0.00");
    assert_eq!(balance(&ledger, "121"), profit);
    // The line is back in the compound entry of the expenses.
    let lines = ledger.step_entries(Step::Result).unwrap();
    let compounds: std::collections::BTreeSet<_> = lines
        .iter()
        .filter(|e| e.debit.as_str() == "121")
        .map(|e| e.compound)
        .collect();
    assert_eq!(compounds.len(), 1);
    ledger.undo_step(&user(), Step::Result).unwrap();
    assert_eq!(balance(&ledger, "121"), earlier);
}

#[test]
fn typed_losses_count_up_to_70_percent() {
    let mut ledger = quarter();
    let input = TaxInput {
        losses: lei("1000"),
        ..TaxInput::default()
    };
    ledger.save_tax_input(&user(), &input).unwrap();
    let t = ledger.tax_statement().unwrap();
    assert_eq!(
        (t.losses_used, t.base, t.due),
        (lei("273"), lei("117"), lei("19"))
    );
}

#[test]
fn micro_tax_takes_the_quarter_income_without_exchange_differences() {
    let mut ledger = quarter();
    let micro = TaxSettings {
        regime: Regime::Micro,
        micro_rate: 1,
        since: None,
    };
    ledger.save_tax_settings(&user(), &micro).unwrap();
    let t = ledger.tax_statement().unwrap();
    // 2 255.50 + 10 and the 50 of the discounts received; 765 stays out.
    assert_eq!(
        (t.base, t.tax, t.due),
        (lei("2315.50"), lei("23.16"), lei("23"))
    );
    ledger.close_tax(&user()).unwrap();
    assert!(entries(&ledger).contains(&"698=4418 23.00".to_owned()));
}

#[test]
fn declaration_100_is_written_as_xml() {
    let mut ledger = quarter();
    ledger.close_tax(&user()).unwrap();
    let month = "2026-03".parse().unwrap();
    let rows = ledger.declaration_100(month).unwrap().obligations();
    let company = Company {
        name: "Exemplu & Fiii SRL".into(),
        tax_code: "1235".into(),
        address: "Strada 1".into(),
        city: "Cluj-Napoca".into(),
        county: "CLUJ".into(),
        ..Company::default()
    };
    let signer = Representative {
        name: "POPESCU".into(),
        first_name: "ION".into(),
        function: "Administrator".into(),
    };
    let xml = declaration_100_xml(&company, &signer, month, &rows).unwrap();
    dump("d100.xml", &xml);
    let xml = String::from_utf8(xml).unwrap();
    for wanted in [
        "xmlns=\"mfp:anaf:dgti:d100:declaratie:v2\"",
        "luna=\"3\" an=\"2026\" d_anulare=\"0\"",
        "den=\"Exemplu &amp; Fiii SRL\"",
        "totalPlata_A=\"124\"",
        "cod_oblig=\"103\" cod_bugetar=\"5503XXXXXX\" scadenta=\"25.04.2026\"",
        "nr_evid=\"10103010326250426000036\" suma_dat=\"62\" suma_plata=\"62\"",
    ] {
        assert!(xml.contains(wanted), "{wanted} not in {xml}");
    }
    let nobody = Representative::default();
    assert!(declaration_100_xml(&company, &nobody, month, &rows).is_err());
}

#[test]
fn expenses_are_booked_before_the_tax_that_counts_them() {
    let mut ledger = books();
    common::post(&mut ledger, "2026-01-05", "1", "4111", "704", "10000");
    for _ in 0..2 {
        ledger.close_vat(&user(), false).unwrap();
        ledger.close_result(&user()).unwrap();
        ledger.close_month(&user()).unwrap();
    }
    ledger.close_tax(&user()).unwrap();
    assert!(matches!(
        ledger.close_depreciation(&user()),
        Err(Error::UndoFirst(_))
    ));
    ledger.undo_step(&user(), Step::Tax).unwrap();
    ledger.close_depreciation(&user()).unwrap();
    ledger.close_tax(&user()).unwrap();
    assert!(matches!(
        ledger.undo_step(&user(), Step::Depreciation),
        Err(Error::UndoFirst(_))
    ));
}

/// Closes the months up to December, with the tax step where a quarter ends. `posted`
/// adds the entries of a month before it closes.
fn close_year(ledger: &mut Ledger, from: u32, posted: &[(u32, &str, &str, &str)]) {
    for month in from..=12 {
        for (on, debit, credit, amount) in posted {
            if *on == month {
                post(
                    ledger,
                    &format!("2026-{month:02}-10"),
                    "X",
                    debit,
                    credit,
                    amount,
                );
            }
        }
        if month % 3 == 0 {
            ledger.close_tax(&user()).unwrap();
        }
        close(ledger);
    }
}

fn profit_tax_due(ledger: &Ledger, month: &str) -> String {
    let rows = ledger.declaration_100(month.parse().unwrap()).unwrap().rows;
    let row = rows.iter().find(|r| r.code == 103).unwrap();
    assert_eq!(row.taken, !row.due_amount.is_zero());
    row.due_amount.to_string()
}

#[test]
fn a_later_loss_takes_back_the_profit_tax_of_an_earlier_quarter() {
    let mut ledger = books();
    post(&mut ledger, "2026-01-10", "1", "4111", "704", "10000");
    close_year(&mut ledger, 1, &[(4, "628", "401", "8000")]);
    // 16% of the 2 000 of the whole year.
    assert_eq!(balance(&ledger, "4411"), "-320.00");
    assert_eq!(balance(&ledger, "121"), "-1680.00");
    assert!(entries(&ledger).contains(&"691=4411 -1280.00".to_owned()));
    for (month, due) in [
        ("2026-03", "1600.00"),
        ("2026-06", "0.00"),
        ("2026-09", "0.00"),
    ] {
        assert_eq!(profit_tax_due(&ledger, month), due, "{month}");
    }
}

#[test]
fn a_quarter_declares_only_what_passes_the_tax_already_declared() {
    let mut ledger = books();
    post(&mut ledger, "2026-01-10", "1", "4111", "704", "10000");
    close_year(
        &mut ledger,
        1,
        &[(4, "628", "401", "8000"), (7, "4111", "704", "10500")],
    );
    // The year so far: 1 600, then 320, then 2 000.
    for (month, due) in [
        ("2026-03", "1600.00"),
        ("2026-06", "0.00"),
        ("2026-09", "400.00"),
    ] {
        assert_eq!(profit_tax_due(&ledger, month), due, "{month}");
    }
    assert_eq!(balance(&ledger, "4411"), "-2000.00");
}

#[test]
fn the_dividend_tax_goes_to_declaration_100_of_the_month_of_the_payment() {
    let mut ledger = books();
    for (name, legal, share) in [("ALFA SRL", true, "60"), ("BETA", false, "40")] {
        let owner = Shareholder {
            name: name.into(),
            legal_person: legal,
            share: share.parse().unwrap(),
            ..Shareholder::default()
        };
        ledger.save_shareholder(&user(), None, &owner).unwrap();
    }
    post(&mut ledger, "2026-01-05", "1", "5121", "117", "10000");
    let dividend = NewDividend {
        number: "1".into(),
        date: day("2026-02-10"),
        year: 2025,
        total: lei("1000"),
        exempt: Vec::new(),
    };
    ledger.distribute_dividend(&user(), &dividend).unwrap();
    // 16% of each gross share. Half of BETA's net 336 is paid in February.
    post(&mut ledger, "2026-02-20", "OP", "457.0002", "5121", "168");
    let month = |ledger: &Ledger, month: &str| -> Vec<(u32, String)> {
        ledger
            .declaration_100(month.parse().unwrap())
            .unwrap()
            .rows
            .iter()
            .filter(|r| !r.due_amount.is_zero())
            .map(|r| (r.code, r.due_amount.to_string()))
            .collect()
    };
    assert_eq!(month(&ledger, "2026-02"), [(604, "32.00".to_owned())]);
    // Nothing is paid in April, and the taxes of the quarter do not stand on its return.
    assert_eq!(month(&ledger, "2026-04"), []);
    // What is still unpaid at the end of the year is due by 25 January.
    assert_eq!(
        month(&ledger, "2026-12"),
        [(150, "96.00".to_owned()), (604, "32.00".to_owned())]
    );
    let rows = ledger
        .declaration_100("2026-02".parse().unwrap())
        .unwrap()
        .obligations();
    let company = Company {
        name: "Exemplu SRL".into(),
        tax_code: "1235".into(),
        address: "Strada 1".into(),
        city: "Cluj-Napoca".into(),
        county: "CLUJ".into(),
        ..Company::default()
    };
    let signer = Representative {
        name: "POPESCU".into(),
        first_name: "ION".into(),
        function: "Administrator".into(),
    };
    let xml = declaration_100_xml(&company, &signer, "2026-02".parse().unwrap(), &rows).unwrap();
    dump("d100-dividends.xml", &xml);
}

#[test]
fn rows_added_by_hand_and_the_turnover_of_the_closing_screen() {
    let mut ledger = quarter();
    let before = ledger.tax_statement().unwrap();
    let input = TaxInput {
        manual: vec![libreconta_core::tax::ManualRow {
            name: "Rezerve impozitate la utilizare".into(),
            income: true,
            amount: lei("1000"),
        }],
        ..TaxInput::default()
    };
    ledger.save_tax_input(&user(), &input).unwrap();
    let after = ledger.tax_statement().unwrap();
    assert_eq!(after.income - before.income, lei("1000"));
    assert_eq!(after.tax - before.tax, lei("160"));
    let turnover = ledger.closing_turnover().unwrap();
    assert_eq!(
        (turnover.lei, turnover.euro),
        (lei("2255.50"), Some(lei("442.39"))),
        "at the rate of BNR when none is stored"
    );
    assert_eq!(turnover.rate_date, day("2025-12-31"));
    // The reference program converts the year at one rate: that of 31 December of the year before, or the
    // last one before it. The rates of the year do not count. A stored one comes first.
    for (date, rate) in [("2025-12-30", "5.1000"), ("2026-03-31", "5.0000")] {
        ledger
            .save_exchange_rate(&user(), "EUR", day(date), rate.parse().unwrap())
            .unwrap();
    }
    let turnover = ledger.closing_turnover().unwrap();
    assert_eq!(turnover.euro, Some(lei("442.25")));
}

fn micro() -> TaxSettings {
    TaxSettings {
        regime: Regime::Micro,
        micro_rate: 1,
        since: None,
    }
}

fn month(text: &str) -> Month {
    text.parse().unwrap()
}

fn due_100(ledger: &Ledger, period: &str, code: u32) -> String {
    let rows = ledger.declaration_100(month(period)).unwrap().rows;
    rows.iter()
        .find(|r| r.code == code)
        .unwrap()
        .due_amount
        .to_string()
}

// Micro company, first quarter: sales 10 000.00 on 707 and a discount given after invoicing,
// 1 000.00 on the debit of 709. data/tax-rates.tsv lists 709 in `micro_excluded`, and tax.rs
// (lines 363, 409) takes an excluded account OUT of the income. 709 is a negative income, so
// taking it out ADDS the discount back. The base is
// 9 000.00, the tax 90: Codul fiscal art. 53 (1) subtracts "valoarea reducerilor comerciale
// acordate ulterior facturării, înregistrate în contul 709" from the income.
#[test]
fn micro_base_subtracts_the_discounts_given() {
    let mut ledger = books();
    ledger.save_tax_settings(&user(), &micro()).unwrap();
    post(&mut ledger, "2026-01-10", "1", "4111", "707", "10000");
    post(&mut ledger, "2026-01-20", "2", "709", "4111", "1000");
    close(&mut ledger);
    close(&mut ledger);
    let s = ledger.tax_statement().unwrap();
    println!("base {} tax {} to book {}", s.base, s.tax, s.due);
    assert_eq!((s.base, s.due), (lei("9000"), lei("90")));
}

// A micro company books 698 = 4418 1 000.00 for the first quarter (income 100 000.00) and
// declares it with code 121. In the second quarter it passes to profit tax (regime Profit,
// calculation from 01.04.2026). tax.rs:608 reads the regime of TODAY for every period.
// Program: declaration 100 of March now gives 121 = 0.00, so the return (and a 710 for it)
// can no longer be made, although 4418 still holds the 1 000.00. Right: 1 000.00, what is
// booked for that quarter.
#[test]
fn declaration_100_of_a_micro_quarter_stays_after_the_switch_to_profit() {
    let mut ledger = books();
    ledger.save_tax_settings(&user(), &micro()).unwrap();
    post(&mut ledger, "2026-01-10", "1", "4111", "704", "100000");
    close(&mut ledger);
    close(&mut ledger);
    ledger.close_tax(&user()).unwrap();
    assert_eq!(due_100(&ledger, "2026-03", 121), "1000.00");
    close(&mut ledger);
    let profit = TaxSettings {
        regime: Regime::Profit,
        micro_rate: 1,
        since: Some(day("2026-04-01")),
    };
    ledger.save_tax_settings(&user(), &profit).unwrap();
    assert_eq!(balance(&ledger, "4418"), "-1000.00");
    assert_eq!(due_100(&ledger, "2026-03", 121), "1000.00");
    let rows = ledger
        .declaration_100(month("2026-03"))
        .unwrap()
        .obligations();
    let xml = declaration_100_xml(&filer(), &signer(), month("2026-03"), &rows).unwrap();
    dump("d100-micro-after-switch.xml", &xml);
}

// One year in December: income 2 003.40, expenses 1 000.00. The closing step computes on
// bani: profit 1 003.40, tax 160.54, booked 691 = 4411 161.00 (tax.rs:470). Declaration 101
// rounds every row first: row 40 = 1 003, row 41 = 16% = 160.48 -> 160 (d101.rs:309).
// Program: 4411 holds 161.00, the return declares 160 to pay. Right: both the same amount;
// the yearly tax is the one of declaration 101, so the December step should book what the
// return gives (or the return should take the booked amount).
#[test]
fn declaration_101_gives_the_tax_that_december_books() {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger.validate_opening(&user(), month("2026-12")).unwrap();
    post(&mut ledger, "2026-12-10", "D", "4111", "707", "2003.40");
    post(&mut ledger, "2026-12-10", "D", "607", "371", "1000");
    ledger.close_tax(&user()).unwrap();
    let d = ledger.declaration_101().unwrap();
    let booked = balance(&ledger, "4411");
    println!(
        "row 48 {} row 52 {} booked {booked}",
        d.value("P48"),
        d.value("P52")
    );
    assert_eq!(format!("-{}", d.value("P52")), booked);
}

// The reference program, trade.md: December closes, January 2027 opens, 121 stays open with its balance, the
// turnover starts from 0, and the profit tax of the last quarter is not on declaration 100.
#[test]
fn a_new_year_keeps_121_and_starts_the_turnover_again() {
    let mut ledger = books();
    post(&mut ledger, "2026-01-10", "1", "4111", "704", "1000");
    post(&mut ledger, "2026-01-11", "2", "628", "401", "400");
    for number in 1..=12 {
        if number % 3 == 0 {
            ledger.close_tax(&user()).unwrap();
        }
        close(&mut ledger);
    }
    assert_eq!(ledger.current_month().unwrap(), month("2027-01"));
    let options = TrialBalanceOptions::default();
    let balance_2027 = ledger
        .trial_balance(day("2027-01-01"), day("2027-01-31"), &options)
        .unwrap();
    let result = balance_2027
        .rows
        .iter()
        .find(|r| r.account == "121")
        .unwrap();
    // 600.00 less the tax of 96.
    assert_eq!(result.columns.initial.credit, lei("504"));
    assert_eq!(ledger.closing_turnover().unwrap().lei, lei("0"));
    assert_eq!(due_100(&ledger, "2026-12", 103), "0.00");
    assert_eq!(due_100(&ledger, "2026-03", 103), "96.00");
}

fn year_from_december() -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger.validate_opening(&user(), month("2026-12")).unwrap();
    ledger
}

/// Art. 53 (1) h) leaves exchange gains out of the micro base, and (2) b) adds what they
/// exceed the losses with in the last quarter.
#[test]
fn micro_base_adds_the_net_exchange_gain_in_the_last_quarter() {
    let mut ledger = year_from_december();
    ledger.save_tax_settings(&user(), &micro()).unwrap();
    post(&mut ledger, "2026-12-10", "1", "4111", "704", "1000");
    post(&mut ledger, "2026-12-11", "2", "5121", "765", "300");
    post(&mut ledger, "2026-12-12", "3", "665", "5121", "100");
    let statement = ledger.tax_statement().unwrap();
    assert_eq!((statement.base, statement.due), (lei("1200"), lei("12")));
}

/// The profit tax is cumulative, so the next quarter starts with what the last one had.
#[test]
fn losses_and_typed_amounts_are_proposed_in_the_next_quarter() {
    let mut ledger = books();
    post(&mut ledger, "2026-01-10", "1", "4111", "704", "10000");
    post(&mut ledger, "2026-01-11", "2", "628", "401", "1000");
    close(&mut ledger);
    close(&mut ledger);
    let typed = TaxInput {
        losses: lei("500"),
        excluded: [("628".to_owned(), lei("200"))].into(),
        ..TaxInput::default()
    };
    ledger.save_tax_input(&user(), &typed).unwrap();
    ledger.close_tax(&user()).unwrap();
    for _ in 0..3 {
        close(&mut ledger);
    }
    let june = ledger.tax_statement().unwrap();
    assert_eq!(june.input.losses, lei("500"));
    let row = june.rows.iter().find(|r| r.account == "628").unwrap();
    assert_eq!(row.excluded, lei("200"));
    // What is typed for the quarter wins over the proposal.
    ledger
        .save_tax_input(&user(), &TaxInput::default())
        .unwrap();
    assert_eq!(ledger.tax_statement().unwrap().input.losses, lei("0"));
}

/// Art. 31: 2 000 lost in 2026 beside 500 of before are 2 500 for 2027.
#[test]
fn a_year_with_a_loss_leaves_it_to_the_next_one() {
    let mut ledger = year_from_december();
    post(&mut ledger, "2026-12-10", "1", "628", "401", "2000");
    let typed = TaxInput {
        losses: lei("500"),
        ..TaxInput::default()
    };
    ledger.save_tax_input(&user(), &typed).unwrap();
    ledger.close_tax(&user()).unwrap();
    close(&mut ledger);
    post(&mut ledger, "2027-01-10", "2", "4111", "704", "1000");
    for _ in 0..2 {
        close(&mut ledger);
    }
    let march = ledger.tax_statement().unwrap();
    assert_eq!(march.input.losses, lei("2500"));
    assert_eq!((march.losses_used, march.base), (lei("700"), lei("300")));
}

/// Row 50 of declaration 101 is what declaration 100 declared: the last day of a quarter.
#[test]
fn declaration_101_row_50_is_what_declaration_100_declared() {
    let mut ledger = books();
    post(&mut ledger, "2026-01-10", "1", "4111", "704", "10000");
    close(&mut ledger);
    close(&mut ledger);
    post(&mut ledger, "2026-03-05", "X", "691", "4411", "77");
    ledger.close_tax(&user()).unwrap();
    for _ in 3..=11 {
        close(&mut ledger);
    }
    let declared: i64 = ["2026-03", "2026-06", "2026-09"]
        .iter()
        .map(|quarter| {
            let due = due_100(&ledger, quarter, 103);
            due.parse::<libreconta_core::money::Money>().unwrap().bani()
        })
        .sum();
    ledger.close_tax(&user()).unwrap();
    let annual = ledger.declaration_101().unwrap();
    assert_eq!(annual.value("P50").bani(), declared);
    assert_eq!(declared, (lei("1600") - lei("77")).bani());
}

/// A row added by hand is a similar income of declaration 101 (row 8), so December books
/// the tax that the return shows.
#[test]
fn a_row_added_by_hand_reaches_declaration_101() {
    let mut ledger = year_from_december();
    post(&mut ledger, "2026-12-10", "1", "4111", "707", "1000");
    let typed = TaxInput {
        manual: vec![ManualRow {
            name: "Elemente similare veniturilor".into(),
            income: true,
            amount: lei("500"),
        }],
        ..TaxInput::default()
    };
    ledger.save_tax_input(&user(), &typed).unwrap();
    ledger.close_tax(&user()).unwrap();
    let annual = ledger.declaration_101().unwrap();
    assert_eq!(annual.value("P8"), lei("500"));
    assert_eq!(annual.value("P48"), lei("240"));
    assert_eq!(balance(&ledger, "4411"), "-240.00");
    let xml = declaration_101_xml(&filer(), &signer(), &annual).unwrap();
    dump("d101-manual.xml", &xml);
}

/// The formulas give what the rows always had; a changed one is used, also by the tax that
/// December books, and the standard one comes back.
#[test]
fn a_row_of_declaration_101_follows_its_formula() {
    let mut ledger = year_from_december();
    for (debit, credit, amount) in [
        ("4111", "707", "10000"),
        ("5121", "766", "200"),
        ("607", "371", "4000"),
        ("665", "5121", "50"),
        ("6581", "5121", "500"),
        ("6231", "5121", "1000"),
        ("6582", "5121", "100"),
        ("6811", "2813", "300"),
        ("6814", "397", "70"),
        ("628", "401", "80"),
    ] {
        post(&mut ledger, "2026-12-10", "D", debit, credit, amount);
    }
    let typed = TaxInput {
        excluded: [
            ("6581".to_owned(), lei("500")),
            ("6814".to_owned(), lei("70")),
            ("628".to_owned(), lei("40")),
            ("6811".to_owned(), lei("30")),
        ]
        .into(),
        ..TaxInput::default()
    };
    ledger.save_tax_input(&user(), &typed).unwrap();
    let rows = |ledger: &Ledger, keys: &[&str]| -> Vec<String> {
        let d = ledger.declaration_101().unwrap();
        keys.iter().map(|k| d.value(k).to_string()).collect()
    };
    let keys = [
        "P1", "P2", "P4", "P5", "P11", "P25", "P26", "P27", "P28", "P29", "P33",
    ];
    // Protocol: 1 000 less 2% of the 4 100 of accounting profit with the protocol itself.
    let standard = [
        "10000.00", "6050.00", "200.00", "50.00", "270.00", "500.00", "898.00", "100.00", "300.00",
        "70.00", "40.00",
    ];
    assert_eq!(rows(&ledger, &keys), standard);

    ledger
        .save_d101_formula(&user(), "P15", "(628, d) + rd.13 - 10 + (401, c)")
        .unwrap();
    let d = ledger.declaration_101().unwrap();
    let row = d.rows.iter().find(|r| r.key == "P15").unwrap();
    // 80, no reserve, less 10, and the credit balance of the suppliers.
    assert_eq!((row.value, row.changed), (lei("150"), true));
    assert_eq!(rows(&ledger, &keys), standard);

    for (key, wrong) in [
        ("P15", "(628, x)"),
        ("P15", "(628, d"),
        ("P15", "(628, d) (607, d)"),
        ("P15", "(999, d)"),
        ("P15", "(6999, d)"),
        ("P15", "rd.99"),
        ("P15", "rd.16"),
        ("P15", "rd.15"),
        ("P15", "[altceva]"),
        ("P16", "(628, d)"),
        ("P13", "rd.15"),
    ] {
        let refused = ledger.save_d101_formula(&user(), key, wrong);
        assert!(refused.is_err(), "{key} = {wrong}");
    }
    ledger.close_tax(&user()).unwrap();
    let d = ledger.declaration_101().unwrap();
    assert_eq!(
        format!("-{}", d.value("P48")),
        balance(&ledger, "4411"),
        "December books the tax of the return"
    );
    ledger.reset_d101_formulas(&user()).unwrap();
    assert_eq!(rows(&ledger, &["P15"]), ["0.00"]);
}

/// The parts of a row, the payer and the minimum tax, in a file for the validator of ANAF.
#[test]
fn declaration_101_takes_the_parts_and_the_type_of_payer() {
    let mut ledger = year_from_december();
    post(&mut ledger, "2026-12-10", "1", "4111", "707", "100000");
    let typed = [
        ("P081", "100"),
        ("P082", "200"),
        ("P083", "300"),
        ("P084", "400"),
        ("P091", "50"),
        ("P111", "10"),
        ("P112", "20"),
        ("P113", "30"),
        ("P121", "40"),
        ("P122", "50"),
        ("P151", "70"),
        ("P4221", "80"),
        ("P4222", "90"),
        ("P4231", "15"),
    ]
    .map(|(key, value)| (key.to_owned(), lei(value)));
    ledger.save_d101(&user(), &typed.into()).unwrap();
    for payer in [102, 103, 104, 105] {
        ledger.save_profit_payer(&user(), payer).unwrap();
        let d = ledger.declaration_101().unwrap();
        // A row is at least the sum of its parts.
        for (key, value) in [
            ("P8", "1000"),
            ("P9", "50"),
            ("P11", "60"),
            ("P12", "90"),
            ("P15", "70"),
            ("P422", "170"),
            ("P423", "15"),
            // 100 000 + 1 000 - 50 - 220 = 100 730, 16% of it, less 185.
            ("P48", "15932"),
        ] {
            assert_eq!(d.value(key), lei(value), "{key}");
        }
        let xml = declaration_101_xml(&filer(), &signer(), &d).unwrap();
        dump(&format!("d101-{payer}.xml"), &xml);
        let text = String::from_utf8(xml).unwrap();
        assert!(text.contains(&format!("cod_obligatie=\"{payer}\"")));
    }
    assert!(ledger.save_profit_payer(&user(), 121).is_err());
    assert_eq!(ledger.declaration_101().unwrap().warnings.len(), 1);
    // A row that is typed below its parts is named.
    let below = [("P8", "10"), ("P081", "100")].map(|(k, v)| (k.to_owned(), lei(v)));
    ledger.save_d101(&user(), &below.into()).unwrap();
    let warnings = ledger.declaration_101().unwrap().warnings;
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings[1].contains("Rândul 8 "), "{warnings:?}");

    // A turnover tax above the profit tax: art. 18^1 (5) and (9).
    ledger.save_profit_payer(&user(), 103).unwrap();
    let minimum = [("P47".to_owned(), lei("20000"))].into();
    ledger.save_d101(&user(), &minimum).unwrap();
    let d = ledger.declaration_101().unwrap();
    let values = ["P46", "P481", "P482", "P48"].map(|k| d.value(k).to_string());
    assert_eq!(values, ["16000.00", "0.00", "20000.00", "20000.00"]);
    dump(
        "d101-minimum.xml",
        &declaration_101_xml(&filer(), &signer(), &d).unwrap(),
    );
    let below = [("P47".to_owned(), lei("9000"))].into();
    ledger.save_d101(&user(), &below).unwrap();
    let d = ledger.declaration_101().unwrap();
    assert_eq!(d.value("P48"), lei("16000"));
    dump(
        "d101-below-minimum.xml",
        &declaration_101_xml(&filer(), &signer(), &d).unwrap(),
    );
}

/// Declaration 101 is filed in June, when the books are months further.
#[test]
fn declaration_101_of_a_year_that_is_over() {
    let mut ledger = year_from_december();
    post(&mut ledger, "2026-12-10", "1", "4111", "704", "1000");
    ledger.close_tax(&user()).unwrap();
    close(&mut ledger);
    let december = ledger.declaration_101().unwrap();
    assert_eq!((december.year, december.value("P48")), (2026, lei("160")));
    assert!(ledger.declaration_101_of(Some(2025)).is_err());
    assert!(ledger.declaration_101_of(Some(2027)).is_err());
    // The company passes to the micro tax in the new year; the old one stays as it was.
    ledger.save_tax_settings(&user(), &micro()).unwrap();
    let after = ledger.declaration_101().unwrap();
    assert_eq!(after.value("P48"), lei("160"));
}

/// The two printed reports of the reference program on the same books, December 2026: accounts with
/// turnover, what cannot be deducted, totals and the tax. The books start in December here,
/// so the quarter of the micro tax is what the reference program sums over the year.
#[test]
fn the_printed_calculations_equal_the_reference() {
    let mut ledger = year_from_december();
    let partner = supplier(&mut ledger);
    let purchase = header(Direction::In, "F1", partner, "2026-12-03");
    let fuel = NewLine {
        deductibility: Deductibility::Half,
        ..line("1", "200", "6022")
    };
    let id = draft(&mut ledger, &purchase, &[fuel]);
    ledger.validate_documents(&user(), &[id]).unwrap();
    for (debit, credit, amount) in [
        ("6028", "401", "100"),
        ("607", "371", "1275"),
        ("401", "609", "50"),
        ("613", "401", "833.32"),
        ("628", "401", "550"),
        ("6651", "5124", "8"),
        ("4111", "704", "100"),
        ("4111", "707", "2255.50"),
        ("5124", "7651", "3"),
        ("401", "767", "10"),
        // The tax of a quarter that a later loss took back stands in the table with 0 in
        // The reference program; here a booked tax stands with what is left of it.
        ("691", "4411", "62"),
    ] {
        post(&mut ledger, "2026-12-10", "D", debit, credit, amount);
    }
    let report = ledger.tax_report(month("2026-12")).unwrap();
    let rows = |at: usize| -> Vec<String> {
        report.blocks[at]
            .rows
            .iter()
            .map(|r| {
                let (n, a) = (r.number, &r.account);
                format!("{n} {a} {} {} {}", r.turnover, r.excluded, r.taxable)
            })
            .collect()
    };
    assert_eq!(
        rows(0),
        [
            "1 6022 221.00 110.50 110.50",
            "2 6028 100.00 0.00 100.00",
            "3 607 1275.00 0.00 1275.00",
            "4 609 -50.00 0.00 -50.00",
            "5 613 833.32 0.00 833.32",
            "6 628 550.00 0.00 550.00",
            "7 6651 8.00 0.00 8.00",
            "8 691 62.00 62.00 0.00",
        ]
    );
    assert_eq!(
        rows(1),
        [
            "9 704 100.00 0.00 100.00",
            "10 707 2255.50 0.00 2255.50",
            "11 7651 3.00 0.00 3.00",
            "12 767 10.00 0.00 10.00",
        ]
    );
    let totals = |at: usize| {
        let b = &report.blocks[at];
        format!("{} {} {}", b.turnover, b.excluded, b.taxable)
    };
    // 2 937.32 and 110.50 in the reference program, with the 62 of the booked tax here.
    assert_eq!(totals(0), "2999.32 172.50 2826.82");
    assert_eq!(totals(1), "2368.50 0.00 2368.50");
    let figure = |text: &str| {
        let found = report.figures.iter().find(|f| f.0 == text);
        found.unwrap().1.to_string()
    };
    assert_eq!(figure("Profit brut"), "-458.32");
    assert_eq!(figure("Profit impozabil"), "-458.32");
    assert_eq!(figure("Impozit pe profit"), "-73.33");
    assert_eq!(figure("Impozit pe profit contabilizat"), "62.00");
    assert_eq!(figure("Impozit pe profit de înregistrat"), "-62.00");

    ledger.save_tax_settings(&user(), &micro()).unwrap();
    let report = ledger.tax_report(month("2026-12")).unwrap();
    let blocks: Vec<String> = report
        .blocks
        .iter()
        .map(|b| format!("{} {} {} {}", b.title, b.turnover, b.excluded, b.taxable))
        .collect();
    assert_eq!(
        blocks,
        [
            "Cheltuieli 50.00 0.00 50.00",
            "Venituri 2368.50 3.00 2365.50"
        ]
    );
    let figure = |text: &str| {
        let found = report.figures.iter().find(|f| f.0 == text);
        found.unwrap().1.to_string()
    };
    assert_eq!(figure("Impozit pe venit"), "24.16");
    assert_eq!(figure("Impozit pe venit de înregistrat"), "24.00");
}

/// The booked tax stands in the table and in its total, and changes nothing else: neither
/// the limit of protocol (art. 25 (3) a) adds the tax back) nor the tax.
#[test]
fn the_booked_tax_is_a_row_that_does_not_count() {
    let mut ledger = year_from_december();
    post(&mut ledger, "2026-12-10", "1", "4111", "704", "10000");
    post(&mut ledger, "2026-12-10", "2", "6231", "5121", "500");
    let before = ledger.tax_statement().unwrap();
    assert_eq!(
        (before.protocol, before.protocol_limit, before.protocol_over),
        (lei("500"), lei("200"), lei("300"))
    );
    ledger.close_tax(&user()).unwrap();
    let after = ledger.tax_statement().unwrap();
    let row = after.rows.iter().find(|r| r.account == "691").unwrap();
    assert!(row.tax && row.excluded == row.turnover && row.turnover == after.booked);
    assert_eq!(after.expenses - before.expenses, after.booked);
    assert_eq!(
        (after.tax, after.gross_profit, after.protocol_limit),
        (before.tax, before.gross_profit, before.protocol_limit)
    );
    assert_eq!(after.due, lei("0"));
    // Row 23 of declaration 101 has the tax once.
    let d = ledger.declaration_101().unwrap();
    assert_eq!(d.value("P23"), after.booked);
    assert_eq!(d.value("P33"), lei("0"));
}

/// A month that is over shows its steps with their entries, its turnover and its tax as they
/// were, also when the company pays another tax since. The working month is not one of them.
#[test]
fn a_closed_month_keeps_its_steps_and_its_tax() {
    let mut ledger = books();
    post(&mut ledger, "2026-01-10", "1", "4111", "704", "10000");
    close(&mut ledger);
    close(&mut ledger);
    let open = ledger.tax_statement().unwrap();
    ledger.close_tax(&user()).unwrap();
    close(&mut ledger);
    post(&mut ledger, "2026-04-10", "2", "4111", "704", "500");
    ledger.save_tax_settings(&user(), &micro()).unwrap();

    let january = ledger.closed_month(month("2026-01")).unwrap();
    assert_eq!(january.turnover.lei, lei("10000"));
    let made = |closed: &libreconta_core::closing::ClosedMonth, label: &str| {
        let step = closed.steps.iter().find(|s| s.label == label);
        step.map(|s| (s.done, s.entries.len()))
    };
    let tax = "Impozit pe profit / venit";
    let result = "Închidere conturi de cheltuieli și venituri";
    assert_eq!(made(&january, tax), None);
    assert_eq!(made(&january, result), Some((true, 1)));
    let march = ledger.closed_month(month("2026-03")).unwrap();
    assert_eq!(made(&march, tax), Some((true, 1)));
    assert_eq!(
        made(&march, "Înregistrare amortizare imobilizări"),
        Some((false, 0))
    );
    for refused in ["2025-12", "2026-04", "2026-05"] {
        assert!(ledger.closed_month(month(refused)).is_err(), "{refused}");
    }

    let after = ledger.tax_statement_of(month("2026-03")).unwrap();
    assert_eq!(after.regime, Regime::Profit);
    assert_eq!((after.tax, after.booked), (open.tax, open.due));
    assert!(after.validated && after.due.is_zero());
    assert!(ledger.tax_statement_of(month("2026-06")).is_err());
}

fn filer() -> Company {
    Company {
        name: "Exemplu SRL".into(),
        tax_code: "1234567897".into(),
        caen: "6201".into(),
        county: "CLUJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. Unu 1".into(),
        ..Company::default()
    }
}

fn signer() -> Representative {
    Representative {
        name: "POPA".into(),
        first_name: "IOANA".into(),
        function: "Administrator".into(),
    }
}

/// ANAF's form takes the return also without the CAEN code, the address and the names of who
/// signs, which are typed there. Each amount stands in the field of its row.
#[test]
fn the_form_of_declaration_101_has_each_amount_in_its_row() {
    let mut ledger = year_from_december();
    for (debit, credit, amount) in [
        ("4111", "707", "10000"),
        ("5121", "766", "200"),
        ("607", "371", "4000"),
        ("665", "5121", "50"),
        ("6581", "5121", "500"),
        ("6231", "5121", "1000"),
        ("6582", "5121", "100"),
        ("6811", "2813", "300"),
    ] {
        post(&mut ledger, "2026-12-10", "D", debit, credit, amount);
    }
    let lacking = Company {
        caen: String::new(),
        address: String::new(),
        city: String::new(),
        county: String::new(),
        ..filer()
    };
    let annual = ledger.declaration_101().unwrap();
    assert!(declaration_101_xml(&lacking, &Representative::default(), &annual).is_err());

    let filled = ledger.form_101(&lacking, None, false).unwrap();
    dump("d101.xdp", filled.packet.as_bytes());
    assert_eq!(filled.form_name, "D101_1234567897_2026_12.pdf");
    let packet = &filled.packet;
    let mut amounts = 0;
    for row in annual.rows.iter().filter(|r| !r.value.is_zero()) {
        let number = &row.key[1..];
        let zero = if number.len() == 1 { "0" } else { "" };
        let value = row.value.bani() / 100;
        let field = format!("<R{zero}{number}><C1>{value}</C1></R{zero}{number}>");
        assert!(packet.contains(&field), "{field}\n{packet}");
        amounts += 1;
    }
    assert!(amounts >= 20, "{amounts}");
    for field in [
        "<R01><C1>10000</C1></R01>",
        "<R04><C1>200</C1></R04>",
        // Without a loss the three rows of the loss hold a zero, and other rows nothing.
        "<R38><C1>0</C1></R38><R38a>",
        "<oblig1>103</oblig1>",
        "<scadenta>25.06.2027</scadenta>",
        "<luna_i>1</luna_i>",
        "<d_micro>0</d_micro><d_trim></d_trim>",
        "<Data_I>01.01.2026</Data_I>",
        "<CAEN></CAEN>",
    ] {
        assert!(packet.contains(field), "{field}\n{packet}");
    }
    assert!(!packet.contains("<R08>"), "{packet}");

    ledger.save_tax_settings(&user(), &micro()).unwrap();
    let micro = ledger.form_101(&lacking, None, false).unwrap_err();
    assert!(micro.to_string().contains("impozit pe profit"), "{micro}");
}

/// A company that passes to the profit tax inside the year has a tax year from that day.
#[test]
fn the_form_of_declaration_101_says_from_when_the_tax_year_is() {
    let mut ledger = year_from_december();
    let mut profit = TaxSettings {
        regime: Regime::Profit,
        micro_rate: 1,
        since: Some(day("2026-10-01")),
    };
    ledger.save_tax_settings(&user(), &profit).unwrap();
    let filled = ledger.form_101(&filer(), None, true).unwrap();
    for field in [
        "<d_rec>1</d_rec>",
        "<luna_i>10</luna_i>",
        "<d_micro>1</d_micro><d_trim>4</d_trim>",
        "<Data_S>31.12.2026</Data_S><Data_I>01.10.2026</Data_I>",
    ] {
        assert!(filled.packet.contains(field), "{field}\n{}", filled.packet);
    }

    // The official file does not take a start inside a quarter; the form shows it.
    profit.since = Some(day("2026-11-15"));
    ledger.save_tax_settings(&user(), &profit).unwrap();
    let annual = ledger.declaration_101().unwrap();
    assert!(declaration_101_xml(&filer(), &signer(), &annual).is_err());
    let filled = ledger.form_101(&filer(), None, false).unwrap();
    assert!(filled.packet.contains("<Data_I>15.11.2026</Data_I>"));
    assert!(
        filled
            .packet
            .contains("<d_micro>0</d_micro><d_trim></d_trim>")
    );
}
