#![allow(clippy::unwrap_used)]

use chrono::NaiveDate;
use libreconta_core::Error;
use libreconta_core::account::{Account, Function, Sides, Symbol};
use libreconta_core::closing::Step;
use libreconta_core::company::{Companies, Company};
use libreconta_core::ledger::{
    Actor, CompoundLine, Interval, Ledger, NewCompound, NewEntry, Opening, Settings, Side, VatMode,
};
use libreconta_core::money::Money;
use libreconta_core::report::{Level, SheetOptions, TrialBalance, TrialBalanceOptions};

fn admin() -> Actor {
    Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    }
}

fn clerk() -> Actor {
    Actor {
        name: "UTIL1".into(),
        admin: false,
        confirmed: true,
    }
}

/// An administrator who has not answered any question yet.
fn asked() -> Actor {
    Actor {
        confirmed: false,
        ..admin()
    }
}

fn sym(text: &str) -> Symbol {
    text.parse().unwrap()
}

fn lei(text: &str) -> Money {
    text.parse().unwrap()
}

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn entry(date: &str, debit: &str, credit: &str, amount: &str) -> NewEntry {
    NewEntry {
        date: day(date),
        document: "1".into(),
        debit: sym(debit),
        credit: sym(credit),
        amount: lei(amount),
        explanation: String::new(),
        kind: String::new(),
    }
}

fn started(month: &str) -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&admin(), month.parse().unwrap())
        .unwrap();
    ledger
}

fn post(ledger: &mut Ledger, lines: &[(&str, &str, &str, &str)]) {
    for (date, debit, credit, amount) in lines {
        ledger
            .post(&admin(), &entry(date, debit, credit, amount))
            .unwrap();
    }
}

fn row(balance: &TrialBalance, account: &str) -> libreconta_core::report::Columns {
    balance
        .rows
        .iter()
        .find(|r| r.account == account)
        .unwrap_or_else(|| panic!("no row for {account}"))
        .columns
        .clone()
}

fn dc(debit: &str, credit: &str) -> Sides {
    Sides::new(lei(debit), lei(credit))
}

fn analytic(ledger: &mut Ledger, symbol: &str, function: Function) {
    let account = Account {
        symbol: sym(symbol),
        name: format!("Analitic {symbol}"),
        function,
        blocked: false,
        closing_account: None,
    };
    ledger.add_account(&admin(), &account).unwrap();
}

#[test]
fn statutory_chart_is_loaded() {
    let ledger = Ledger::in_memory().unwrap();
    let accounts = ledger.accounts().unwrap();
    assert_eq!(accounts.len(), 584);
    for (symbol, function) in [
        ("121", Function::Both),
        ("401", Function::Liability),
        ("4111", Function::Asset),
        ("4417", Function::Liability),
        ("4426", Function::Asset),
        ("4427", Function::Liability),
        ("609", Function::Liability),
        ("709", Function::Asset),
        ("5121", Function::Both),
        ("6651", Function::Asset),
        ("4428.TI", Function::Both),
    ] {
        assert_eq!(
            ledger.account(&sym(symbol)).unwrap().function,
            function,
            "{symbol}"
        );
    }
}

#[test]
fn nothing_can_be_posted_before_the_opening_is_validated() {
    let mut ledger = Ledger::in_memory().unwrap();
    let result = ledger.post(&admin(), &entry("2026-01-05", "5311", "5121", "10"));
    assert!(matches!(result, Err(Error::NotStarted)));
}

#[test]
fn opening_must_balance() {
    let mut ledger = Ledger::in_memory().unwrap();
    analytic(&mut ledger, "5121.1", Function::Asset);
    analytic(&mut ledger, "5121.2", Function::Asset);
    let mut set = |account: &str, debit: &str, credit: &str| {
        let sides = dc(debit, credit);
        let line = Opening {
            account: sym(account),
            initial: sides,
            prior: sides,
        };
        ledger.set_opening(&admin(), &line).unwrap();
    };
    set("5121.1", "100", "0");
    set("5121.2", "50", "0");
    set("1012", "0", "140");
    let january = "2026-01".parse().unwrap();
    assert!(matches!(
        ledger.validate_opening(&admin(), january),
        Err(Error::Unbalanced { .. })
    ));

    let line = |account: &str, initial: Sides, prior: Sides| Opening {
        account: sym(account),
        initial,
        prior,
    };
    let capital = dc("0", "170");
    ledger
        .set_opening(&admin(), &line("1012", capital, Sides::default()))
        .unwrap();
    ledger
        .set_opening(&admin(), &line("5121", dc("20", "0"), dc("30", "0")))
        .unwrap();
    assert!(matches!(
        ledger.validate_opening(&admin(), january),
        Err(Error::PriorInJanuary(s)) if s == "5121"
    ));
    ledger
        .set_opening(&admin(), &line("5121", dc("20", "0"), dc("20", "0")))
        .unwrap();
    ledger.validate_opening(&admin(), january).unwrap();

    let options = TrialBalanceOptions::default();
    let balance = ledger
        .trial_balance(day("2026-01-01"), day("2026-01-31"), &options)
        .unwrap();
    // An amount on the synthetic account adds to those on its analytics.
    assert_eq!(row(&balance, "5121").closing, dc("170", "0"));
    // The prior sums of a January start come from the initial balance.
    assert_eq!(row(&balance, "1012").prior, capital);
    assert!(balance.balanced);
    assert!(matches!(
        ledger.set_opening(&admin(), &line("1012", Sides::default(), Sides::default())),
        Err(Error::AlreadyStarted)
    ));
}

#[test]
fn mid_year_opening_keeps_initial_balance_and_total_sums() {
    let mut ledger = Ledger::in_memory().unwrap();
    for (account, initial, prior) in [
        ("5121", dc("1000", "0"), dc("5000", "3200")),
        ("1012", dc("0", "1000"), dc("0", "1000")),
        ("707", dc("0", "0"), dc("0", "4000")),
        ("607", dc("0", "0"), dc("3200", "0")),
    ] {
        let line = Opening {
            account: sym(account),
            initial,
            prior,
        };
        ledger.set_opening(&admin(), &line).unwrap();
    }
    ledger
        .validate_opening(&admin(), "2026-07".parse().unwrap())
        .unwrap();
    post(&mut ledger, &[("2026-07-10", "5121", "707", "500")]);

    let balance = ledger
        .trial_balance(
            day("2026-07-01"),
            day("2026-07-31"),
            &TrialBalanceOptions::default(),
        )
        .unwrap();
    let bank = row(&balance, "5121");
    assert_eq!(bank.initial, dc("1000", "0"));
    assert_eq!(bank.prior, dc("5000", "3200"));
    assert_eq!(bank.current, dc("500", "0"));
    assert_eq!(bank.total, dc("5500", "3200"));
    assert_eq!(bank.opening, dc("1800", "0"));
    assert_eq!(bank.year, dc("4500", "3200"));
    assert_eq!(bank.closing, dc("2300", "0"));
    assert!(balance.balanced);

    let result = ledger.post(&admin(), &entry("2026-06-30", "5121", "707", "1"));
    assert!(matches!(result, Err(Error::BeforeStart(_))));
}

/// Manual, topic 052: 4426 has 2000 debit and 4427 has 1000 credit. The synthetic
/// balance shows both, the grade 1 balance shows only 442 with 1000 debit.
#[test]
fn grade1_balance_nets_vat_accounts() {
    let mut ledger = started("2026-01");
    post(
        &mut ledger,
        &[
            ("2026-01-10", "4426", "401", "2000"),
            ("2026-01-12", "4111", "4427", "1000"),
        ],
    );
    let run = |level: Level| {
        let options = TrialBalanceOptions {
            level,
            ..Default::default()
        };
        ledger
            .trial_balance(day("2026-01-01"), day("2026-01-31"), &options)
            .unwrap()
    };
    let synthetic = run(Level::Synthetic);
    assert_eq!(row(&synthetic, "4426").closing, dc("2000", "0"));
    assert_eq!(row(&synthetic, "4427").closing, dc("0", "1000"));
    assert_eq!(synthetic.totals.closing, dc("3000", "3000"));

    let grade1 = run(Level::Grade1);
    assert_eq!(row(&grade1, "442").closing, dc("1000", "0"));
    assert_eq!(grade1.totals.closing, dc("2000", "2000"));
    assert_eq!(grade1.totals.current, synthetic.totals.current);
}

#[test]
fn contrary_balances_stay_on_the_function_side_with_a_minus() {
    let mut ledger = started("2026-01");
    post(&mut ledger, &[("2026-01-10", "401", "5311", "70")]);
    let balance = ledger
        .trial_balance(
            day("2026-01-01"),
            day("2026-01-31"),
            &TrialBalanceOptions::default(),
        )
        .unwrap();
    assert_eq!(row(&balance, "5311").closing, dc("-70", "0"));
    assert_eq!(row(&balance, "401").closing, dc("0", "-70"));
    assert!(balance.balanced);

    // A bank account is bifunctional, so an overdraft shows on credit.
    post(&mut ledger, &[("2026-01-11", "5311", "5121", "70")]);
    let balance = ledger
        .trial_balance(
            day("2026-01-01"),
            day("2026-01-31"),
            &TrialBalanceOptions::default(),
        )
        .unwrap();
    assert_eq!(row(&balance, "5121").closing, dc("0", "70"));
}

#[test]
fn analytic_and_detailed_balances() {
    let mut ledger = started("2026-01");
    analytic(&mut ledger, "401.00001", Function::Liability);
    analytic(&mut ledger, "401.00002", Function::Liability);
    post(
        &mut ledger,
        &[
            ("2026-01-10", "371", "401.00001", "100"),
            ("2026-01-11", "371", "401.00002", "40"),
            ("2026-01-12", "401.00001", "5311", "30"),
        ],
    );
    let period = (day("2026-01-01"), day("2026-01-31"));
    let options = TrialBalanceOptions {
        with_analytics: vec!["401".into()],
        ..Default::default()
    };
    let detailed = ledger.trial_balance(period.0, period.1, &options).unwrap();
    assert_eq!(row(&detailed, "401").closing, dc("0", "110"));
    assert_eq!(row(&detailed, "401.00001").closing, dc("0", "70"));
    assert_eq!(detailed.totals.closing, dc("110", "110"));

    // The analytic balance lists the synthetic account with its whole total, direct
    // postings included, then its analytics. Only synthetic accounts are added up.
    let listed = |ledger: &Ledger, with: &[&str], without: &[&str]| {
        let list = |l: &[&str]| l.iter().map(|p| (*p).to_owned()).collect();
        let options = TrialBalanceOptions {
            level: Level::Analytic,
            with_analytics: list(with),
            without_analytics: list(without),
            ..Default::default()
        };
        ledger.trial_balance(period.0, period.1, &options).unwrap()
    };
    let rows = |balance: &TrialBalance| -> Vec<(String, bool)> {
        balance
            .rows
            .iter()
            .map(|r| (r.account.clone(), r.detail))
            .collect()
    };
    let named = |list: &[(&str, bool)]| -> Vec<(String, bool)> {
        list.iter().map(|(a, d)| ((*a).to_owned(), *d)).collect()
    };
    let analytic = listed(&ledger, &[], &[]);
    assert_eq!(
        rows(&analytic),
        named(&[
            ("371", false),
            ("401", false),
            ("401.00001", true),
            ("401.00002", true),
            ("5311", false),
        ])
    );
    assert_eq!(analytic.totals, detailed.totals);
    let without = listed(&ledger, &[], &["4"]);
    assert_eq!(
        rows(&without),
        named(&[("371", false), ("401", false), ("5311", false)])
    );
    assert_eq!(listed(&ledger, &["3"], &[]).rows.len(), 3);

    post(&mut ledger, &[("2026-01-13", "371", "401", "5")]);
    let direct = listed(&ledger, &[], &[]);
    assert_eq!(row(&direct, "401").closing, dc("0", "115"));
    assert_eq!(row(&direct, "401.00001").closing, dc("0", "70"));
    assert_eq!(direct.totals.closing, dc("115", "115"));
}

#[test]
fn off_balance_accounts_are_optional_and_mixed_entries_are_reported() {
    let mut ledger = started("2026-01");
    post(&mut ledger, &[("2026-01-10", "8031", "999", "500")]);
    let run = |ledger: &Ledger, off_balance: bool| {
        let options = TrialBalanceOptions {
            off_balance,
            ..Default::default()
        };
        ledger
            .trial_balance(day("2026-01-01"), day("2026-01-31"), &options)
            .unwrap()
    };
    assert!(run(&ledger, false).rows.is_empty());
    assert_eq!(run(&ledger, true).totals.closing, dc("500", "500"));

    post(&mut ledger, &[("2026-01-11", "8031", "401", "20")]);
    let partial = run(&ledger, false);
    assert!(!partial.balanced);
    assert_eq!(partial.mixed_entries, 1);
    assert!(run(&ledger, true).balanced);
}

#[test]
fn compound_entries() {
    let mut ledger = started("2026-01");
    let line = |account: &str, amount: &str| CompoundLine {
        account: sym(account),
        amount: lei(amount),
        explanation: String::new(),
    };
    let mut compound = NewCompound {
        date: day("2026-01-15"),
        document: "F 12".into(),
        side: Side::Credit,
        account: sym("401"),
        total: lei("121"),
        explanation: "Factura 12".into(),
        kind: "Intrări".into(),
        lines: vec![line("371", "100"), line("4426", "20")],
    };
    assert!(matches!(
        ledger.post_compound(&admin(), &compound),
        Err(Error::CompoundTotal { .. })
    ));
    compound.lines[1].amount = lei("21");
    let id = ledger.post_compound(&admin(), &compound).unwrap();
    let entries = ledger
        .entries(day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .all(|e| e.compound == Some(id) && e.credit == sym("401"))
    );
    assert_eq!(entries[0].header_explanation.as_deref(), Some("Factura 12"));

    compound.lines[0] = line("5311", "100");
    assert!(matches!(
        ledger.post_compound(&admin(), &compound),
        Err(Error::TreasuryInCompound(s)) if s == "5311"
    ));

    ledger.delete_entry(&admin(), entries[1].id).unwrap();
    assert!(
        ledger
            .entries(day("2026-01-01"), day("2026-01-31"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn account_rules() {
    let mut ledger = started("2026-01");
    let account = |symbol: &str| Account {
        symbol: sym(symbol),
        name: "Test".into(),
        function: Function::Both,
        blocked: false,
        closing_account: None,
    };
    ledger.add_account(&admin(), &account("442.1")).unwrap();
    assert!(matches!(
        ledger.add_account(&admin(), &account("998.1")),
        Err(Error::UnknownAccount(_))
    ));
    ledger.add_account(&admin(), &account("121.2026")).unwrap();
    assert!(matches!(
        ledger.add_account(&admin(), &account("121.2026")),
        Err(Error::DuplicateAccount(_))
    ));
    assert!(matches!(
        ledger.delete_account(&admin(), &sym("121")),
        Err(Error::HasAnalytics(_))
    ));
    assert!(matches!(
        ledger.delete_account(&admin(), &sym("442")),
        Err(Error::HasAnalytics(_))
    ));
    post(&mut ledger, &[("2026-01-02", "121.2026", "1171", "5")]);
    assert!(matches!(
        ledger.delete_account(&admin(), &sym("121.2026")),
        Err(Error::AccountInUse(_))
    ));
    ledger.delete_account(&admin(), &sym("8031")).unwrap();
}

#[test]
fn account_sheet_has_a_running_balance_and_flags_direct_postings() {
    let mut ledger = started("2026-01");
    analytic(&mut ledger, "401.1", Function::Liability);
    post(
        &mut ledger,
        &[
            ("2026-01-10", "371", "401.1", "100"),
            ("2026-02-05", "401.1", "5121", "60"),
            ("2026-02-05", "401.1", "5121", "10"),
            ("2026-02-20", "628", "401", "25"),
        ],
    );
    let sheet = |options: &SheetOptions| {
        ledger
            .account_sheet(&sym("401"), day("2026-02-01"), day("2026-02-28"), options)
            .unwrap()
    };
    let all = sheet(&SheetOptions::default());
    assert_eq!(all.opening, dc("0", "100"));
    let balances: Vec<_> = all.lines.iter().map(|l| l.balance).collect();
    assert_eq!(balances, [dc("0", "40"), dc("0", "30"), dc("0", "55")]);
    assert_eq!(all.closing, dc("0", "55"));
    let direct: Vec<_> = all.lines.iter().map(|l| l.on_synthetic).collect();
    assert_eq!(direct, [false, false, true]);

    let merged = sheet(&SheetOptions {
        per_document: true,
        ..Default::default()
    });
    assert_eq!(merged.lines.len(), 2);
    assert_eq!(merged.lines[0].amount, dc("70", "0"));

    let filtered = sheet(&SheetOptions {
        counterpart: Some(sym("628")),
        ..Default::default()
    });
    assert_eq!(filtered.lines.len(), 1);
}

#[test]
fn month_closing_from_start_to_finish() {
    let mut ledger = started("2026-01");
    post(
        &mut ledger,
        &[
            ("2026-01-05", "607", "401", "1000"),
            ("2026-01-05", "4426", "401", "210"),
            ("2026-01-20", "4111", "707", "1500"),
            ("2026-01-20", "4111", "4427", "315"),
            ("2026-01-25", "401", "609", "50"),
        ],
    );
    assert!(matches!(
        ledger.close_month(&admin()),
        Err(Error::StepMissing("Închidere TVA"))
    ));
    let vat = ledger.close_vat(&admin(), false).unwrap();
    let vat: Vec<_> = vat
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect();
    assert_eq!(vat, ["4427=4426 210.00", "4427=4423 105.00"]);
    assert!(matches!(
        ledger.close_vat(&admin(), false),
        Err(Error::AlreadyValidated(_))
    ));

    let result = ledger.close_result(&admin()).unwrap();
    let result: Vec<_> = result
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect();
    assert_eq!(
        result,
        ["121=607 1000.00", "609=121 50.00", "707=121 1500.00"]
    );
    assert_eq!(ledger.close_month(&admin()).unwrap().to_string(), "2026-01");
    assert_eq!(ledger.current_month().unwrap().to_string(), "2026-02");

    let balance = ledger
        .trial_balance(
            day("2026-01-01"),
            day("2026-01-31"),
            &TrialBalanceOptions::default(),
        )
        .unwrap();
    assert_eq!(row(&balance, "121").closing, dc("0", "550"));
    assert_eq!(row(&balance, "707").closing, dc("0", "0"));
    assert_eq!(row(&balance, "4423").closing, dc("0", "105"));
    assert!(balance.balanced);

    let late = entry("2026-01-31", "628", "401", "1");
    assert!(matches!(
        ledger.post(&clerk(), &late),
        Err(Error::MonthClosed(_))
    ));
    assert!(ledger.post(&admin(), &late).is_ok());

    assert!(matches!(
        ledger.undo_step(&clerk(), Step::Month),
        Err(Error::AdminOnly)
    ));
    // The steps of a closed month stay locked until the month is reopened.
    assert!(matches!(
        ledger.undo_step(&admin(), Step::Vat),
        Err(Error::NothingToUndo)
    ));
    ledger.close_vat(&admin(), false).unwrap();
    assert!(matches!(
        ledger.undo_step(&admin(), Step::Month),
        Err(Error::LaterSteps(_))
    ));
    ledger.undo_step(&admin(), Step::Vat).unwrap();
    ledger.undo_step(&admin(), Step::Month).unwrap();
    assert_eq!(ledger.step_entries(Step::Vat).unwrap().len(), 2);
    ledger.undo_step(&admin(), Step::Vat).unwrap();
    ledger.undo_step(&admin(), Step::Result).unwrap();
    assert!(matches!(
        ledger.undo_step(&admin(), Step::Result),
        Err(Error::NothingToUndo)
    ));
    let left = ledger
        .entries(day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert_eq!(left.len(), 6);
}

#[test]
fn open_balances_after_a_late_entry_raise_a_question() {
    let mut ledger = started("2026-01");
    post(&mut ledger, &[("2026-01-05", "607", "401", "10")]);
    ledger.close_vat(&asked(), false).unwrap();
    assert!(matches!(
        ledger.close_month(&admin()),
        Err(Error::StepMissing(_))
    ));
    ledger.close_result(&asked()).unwrap();
    post(&mut ledger, &[("2026-01-06", "628", "401", "3")]);
    assert!(matches!(
        ledger.close_month(&asked()),
        Err(Error::Confirm(q)) if q.contains("628")
    ));
    ledger.close_month(&admin()).unwrap();
}

#[test]
fn direct_entries_on_vat_accounts_raise_a_question() {
    let mut ledger = started("2026-01");
    let vat = entry("2026-01-05", "4426", "401", "21");
    assert!(matches!(
        ledger.post(&asked(), &vat),
        Err(Error::Confirm(_))
    ));
    assert!(ledger.entries(vat.date, vat.date).unwrap().is_empty());
    let id = ledger.post(&admin(), &vat).unwrap();
    assert!(matches!(
        ledger.update_entry(&asked(), id, &vat),
        Err(Error::Confirm(_))
    ));
    for amount in ["0", "-10"] {
        ledger
            .post(&asked(), &entry("2026-01-05", "607", "401", amount))
            .unwrap();
    }
}

#[test]
fn recoverable_vat_is_carried_and_offset_on_request() {
    let mut ledger = started("2026-01");
    post(&mut ledger, &[("2026-01-05", "4426", "401", "300")]);
    let entries = ledger.close_vat(&admin(), true).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        (entries[0].debit.as_str(), entries[0].credit.as_str()),
        ("4424", "4426")
    );
    ledger.close_result(&admin()).unwrap();
    ledger.close_month(&admin()).unwrap();

    post(&mut ledger, &[("2026-02-05", "4111", "4427", "500")]);
    assert_eq!(ledger.closing_state().unwrap().vat_offset, lei("300"));
    let entries = ledger.close_vat(&admin(), true).unwrap();
    let last = entries.last().unwrap();
    assert_eq!(
        (last.debit.as_str(), last.credit.as_str()),
        ("4423", "4424")
    );
    assert_eq!(last.amount, lei("300"));
    assert_eq!(last.explanation, "Compensare TVA Februarie 2026");
    for other in &entries[..entries.len() - 1] {
        assert_eq!(other.explanation, "Închidere TVA luna Februarie 2026");
    }
    assert!(entries.len() > 1);
}

#[test]
fn vat_with_storno_documents_still_settles_to_zero() {
    let mut ledger = started("2026-01");
    post(
        &mut ledger,
        &[
            ("2026-01-05", "4111", "4427", "-100"),
            ("2026-01-06", "4426", "401", "40"),
        ],
    );
    ledger.close_vat(&admin(), false).unwrap();
    let balance = ledger
        .trial_balance(
            day("2026-01-01"),
            day("2026-01-31"),
            &TrialBalanceOptions::default(),
        )
        .unwrap();
    for account in ["4423", "4426", "4427"] {
        assert!(row(&balance, account).closing.is_zero(), "{account}");
    }
    assert_eq!(row(&balance, "4424").closing, dc("140", "0"));
}

#[test]
fn quarterly_settings_only_close_at_quarter_end() {
    let mut ledger = started("2026-01");
    let settings = Settings {
        result_closing: Interval::Quarterly,
        vat: VatMode::Quarterly,
        ..Default::default()
    };
    ledger.save_settings(&admin(), &settings).unwrap();
    assert_eq!(ledger.settings().unwrap(), settings);
    post(
        &mut ledger,
        &[
            ("2026-01-05", "607", "401", "10"),
            ("2026-01-05", "4426", "401", "2"),
        ],
    );
    assert!(matches!(
        ledger.close_result(&admin()),
        Err(Error::QuarterEndOnly)
    ));
    assert!(matches!(
        ledger.close_vat(&admin(), false),
        Err(Error::QuarterEndOnly)
    ));
    ledger.close_month(&admin()).unwrap();
    ledger.close_month(&admin()).unwrap();
    assert!(matches!(
        ledger.close_month(&admin()),
        Err(Error::StepMissing(_))
    ));
    ledger.close_vat(&admin(), false).unwrap();
    ledger.close_result(&admin()).unwrap();
    ledger.close_month(&admin()).unwrap();
}

#[test]
fn accounts_can_close_into_their_own_result_analytic() {
    let mut ledger = started("2026-01");
    analytic(&mut ledger, "121.1", Function::Both);
    let mut account = ledger.account(&sym("704")).unwrap();
    account.closing_account = Some(sym("121.1"));
    ledger.update_account(&admin(), &account).unwrap();
    post(
        &mut ledger,
        &[
            ("2026-01-05", "4111", "704", "80"),
            ("2026-01-05", "4111", "707", "20"),
        ],
    );
    let entries = ledger.close_result(&admin()).unwrap();
    let result_of = |income: &str| {
        let entry = entries.iter().find(|e| e.debit == sym(income)).unwrap();
        entry.credit.clone()
    };
    assert_eq!(result_of("704"), sym("121.1"));
    assert_eq!(result_of("707"), sym("121"));
}

#[test]
fn balances_carry_into_the_next_year() {
    let mut ledger = started("2026-12");
    post(
        &mut ledger,
        &[
            ("2026-12-10", "5121", "1012", "200"),
            ("2027-01-10", "5311", "5121", "50"),
        ],
    );
    let balance = ledger
        .trial_balance(
            day("2027-01-01"),
            day("2027-01-31"),
            &TrialBalanceOptions::default(),
        )
        .unwrap();
    let bank = row(&balance, "5121");
    assert_eq!(bank.initial, dc("200", "0"));
    assert_eq!(bank.prior, dc("200", "0"));
    assert_eq!(bank.total, dc("200", "50"));
    assert_eq!(bank.closing, dc("150", "0"));
    assert!(matches!(
        ledger.trial_balance(
            day("2026-12-01"),
            day("2027-01-31"),
            &TrialBalanceOptions::default()
        ),
        Err(Error::InvalidPeriod)
    ));
}

#[test]
fn general_ledger_and_inventory_agree_with_the_trial_balance() {
    let mut ledger = started("2026-01");
    analytic(&mut ledger, "5121.1", Function::Asset);
    post(
        &mut ledger,
        &[
            ("2026-01-10", "5121.1", "1012", "200"),
            ("2026-02-10", "5311", "5121.1", "50"),
            ("2026-03-10", "5121.1", "5311", "20"),
        ],
    );
    let ledger_rows = ledger
        .general_ledger(None, day("2026-01-01"), day("2026-03-31"), true)
        .unwrap();
    let bank = ledger_rows.iter().find(|a| a.account == "5121").unwrap();
    assert_eq!(bank.months.len(), 3);
    assert_eq!(bank.months[1].credit["5311"], lei("50"));
    assert_eq!(bank.closing, dc("170", "0"));

    let inventory = ledger.inventory_register(2026).unwrap();
    for item in &inventory {
        let from_ledger = ledger_rows
            .iter()
            .find(|a| a.account == item.account)
            .unwrap();
        let closing = from_ledger.closing.debit + from_ledger.closing.credit;
        assert_eq!(closing, item.book, "{}", item.account);
        assert_eq!((item.counted, item.difference), (item.book, Money::ZERO));
    }
    assert_eq!(inventory.len(), 3);

    let cash = sym("5311");
    let mut count = |amount: &str, reason: &str| {
        ledger
            .save_inventory_count(&admin(), 2026, &cash, lei(amount), reason)
            .unwrap();
        let rows = ledger.inventory_register(2026).unwrap();
        let row = rows.into_iter().find(|r| r.account == "5311").unwrap();
        (row.difference.to_string(), row.reason)
    };
    assert_eq!(count("28", "lipsă"), ("-2.00".into(), "lipsă".into()));
    assert_eq!(count("30", ""), ("0.00".into(), String::new()));
    let foreign = ledger.save_inventory_count(&admin(), 2026, &sym("401"), lei("1"), "");
    assert!(matches!(foreign, Err(Error::UnknownAccount(_))));
}

/// The reference program lists accounts without a balance too, but not income and expenses.
#[test]
fn the_inventory_register_lists_every_balance_sheet_account_used() {
    let mut ledger = started("2026-01");
    post(
        &mut ledger,
        &[
            ("2026-01-10", "628", "401", "50"),
            ("2026-01-11", "401", "5311", "50"),
        ],
    );
    let accounts: Vec<String> = ledger
        .inventory_register(2026)
        .unwrap()
        .into_iter()
        .map(|r| format!("{} {}", r.account, r.book))
        .collect();
    assert_eq!(accounts, ["401 0.00", "5311 -50.00"]);
}

#[test]
fn opening_balances_show_as_entries_against_891() {
    let mut ledger = Ledger::in_memory().unwrap();
    for (account, sides) in [("5121", dc("70", "0")), ("1012", dc("0", "70"))] {
        let line = Opening {
            account: sym(account),
            initial: sides,
            prior: sides,
        };
        ledger.set_opening(&admin(), &line).unwrap();
    }
    ledger
        .validate_opening(&admin(), "2026-01".parse().unwrap())
        .unwrap();
    let entries: Vec<String> = ledger
        .opening_entries()
        .unwrap()
        .iter()
        .map(|e| format!("{} {}={} {}", e.date, e.debit, e.credit, e.amount))
        .collect();
    assert_eq!(
        entries,
        ["2025-12-31 891=1012 70.00", "2025-12-31 5121=891 70.00"]
    );
}

#[test]
fn companies_get_sequential_codes_and_separate_books() {
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let company = |name: &str, tax_code: &str| Company {
        name: name.into(),
        tax_code: tax_code.into(),
        ..Default::default()
    };
    assert!(matches!(
        companies.create(&asked(), &company("X SRL", "RO")),
        Err(Error::MissingField(_))
    ));
    assert!(matches!(
        companies.create(&asked(), &company("X SRL", "1234")),
        Err(Error::Confirm(_))
    ));
    let first = companies
        .create(&asked(), &company("X SRL", "RO 1235"))
        .unwrap();
    assert_eq!(first.tax_code, "1235");
    let second = companies
        .create(&admin(), &company("Y SRL", "5678"))
        .unwrap();
    assert_eq!(
        (first.code.as_str(), second.code.as_str()),
        ("0001", "0002")
    );
    assert!(folder.path().join("0001").is_dir());

    let mut ledger = companies.ledger("0001").unwrap();
    ledger
        .validate_opening(&admin(), "2026-01".parse().unwrap())
        .unwrap();
    drop(ledger);
    assert!(
        companies
            .ledger("0001")
            .unwrap()
            .start_month()
            .unwrap()
            .is_some()
    );
    assert!(
        companies
            .ledger("0002")
            .unwrap()
            .start_month()
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        companies.ledger("0003"),
        Err(Error::UnknownCompany(_))
    ));
}

#[test]
fn every_change_is_logged_with_its_user() {
    let mut ledger = started("2026-01");
    let id = ledger
        .post(&clerk(), &entry("2026-01-05", "607", "401", "10"))
        .unwrap();
    ledger.delete_entry(&clerk(), id).unwrap();
    let log = ledger.operation_log(10).unwrap();
    assert_eq!(log[0].action, "ștergere articol");
    assert_eq!(log[1].action, "adăugare articol");
    assert_eq!(log[0].user, "UTIL1");
}
