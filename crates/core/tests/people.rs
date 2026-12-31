//! Other contracts, the yearly declarations, payment orders, REGES, the employee file,
//! awards and revaluation. The figures are worked out by hand from the rules in the data
//! files; none was observed in the reference program.
//!
//! With OSAGA_XML_DIR set, the XML files are written there to be checked with the ANAF
//! validators and the published schemas.
#![allow(clippy::unwrap_used)]

mod common;

use common::record_event;
use std::cell::RefCell;

use common::payroll::{hire, popescu};
use common::{books, day, dump, header, lei, line, post, sym, user, validated};
use libreconta_core::asset::{Asset, AssetEvent, EventKind};
use libreconta_core::award::Award;
use libreconta_core::company::Company;
use libreconta_core::credit_transfer::{Debtor, pain001, transfers_csv};
use libreconta_core::d101::declaration_101_xml;
use libreconta_core::d205::{D205Row, d205_xml};
use libreconta_core::d710::{Correction, declaration_710_xml};
use libreconta_core::document::Direction;
use libreconta_core::employee::{Contract, Employee, Leave, LeaveKind};
use libreconta_core::hr::{CardAmount, DocumentOptions, EmployeeDetail, NewSalary, Raise, RaiseBy};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::other_income::IncomeRecord;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::payment_order::{OrderSource, Treasury};
use libreconta_core::payroll::{DuePayment, PayrollPayment};
use libreconta_core::payroll_setup::Representative;
use libreconta_core::period::Month;
use libreconta_core::reges::{
    NewOperation, NotConnected, OperationData, RegesRecord, RegesResult, RegesTransport,
};
use libreconta_core::sick::SickLeave;
use libreconta_core::tax::TaxInput;
use libreconta_core::{Error, Result};

const CNP: &str = "1960101410019";
const IBAN: &str = "RO49AAAA1B31007593840000";

fn on(date: &str) -> DocumentOptions {
    DocumentOptions {
        date: day(date),
        from: None,
        to: None,
        purpose: String::new(),
    }
}

fn month(text: &str) -> Month {
    text.parse().unwrap()
}

fn company() -> Company {
    Company {
        name: "Exemplu SRL".into(),
        tax_code: "1234567897".into(),
        caen: "6201".into(),
        county: "CLUJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. Unu 1".into(),
        iban_1: IBAN.into(),
        bank_1: "Banca".into(),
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

fn worker(contract: Contract, number: &str, salary: &str) -> Employee {
    Employee {
        name: "IONESCU".into(),
        first_name: number.into(),
        hired: Some(day("2026-02-01")),
        contract,
        contract_number: number.into(),
        salary: lei(salary),
        cnp: CNP.into(),
        ..Employee::default()
    }
}

fn record(employee: i64, date: &str, hours: u32, gross: &str) -> IncomeRecord {
    IncomeRecord {
        employee,
        date: Some(day(date)),
        hours,
        gross: lei(gross),
        ..IncomeRecord::default()
    }
}

fn balance(ledger: &Ledger, account: &str) -> String {
    let net: i64 = ledger
        .entries(day("2026-01-01"), day("2026-12-31"))
        .unwrap()
        .iter()
        .map(|e| {
            let debit = if e.debit == sym(account) { 1 } else { 0 };
            let credit = if e.credit == sym(account) { 1 } else { 0 };
            (debit - credit) * e.amount.bani()
        })
        .sum();
    libreconta_core::money::Money::from_bani(net).to_string()
}

#[test]
fn the_register_of_day_labourers_keeps_the_limits_of_law_52() {
    let mut ledger = books();
    let id = hire(&mut ledger, &worker(Contract::DayLabourer, "1", "100"));
    let save = |ledger: &mut Ledger, r: &IncomeRecord| ledger.save_income_record(&user(), None, r);
    // 8 hours at 24.496 lei are 195.97 lei; fewer hours are still paid as 8.
    for (hours, gross) in [(8, "195"), (2, "195"), (13, "900")] {
        let refused = save(&mut ledger, &record(id, "2026-02-09", hours, gross));
        assert!(refused.is_err(), "{hours} {gross}");
    }
    save(&mut ledger, &record(id, "2026-02-09", 8, "200")).unwrap();
    assert!(save(&mut ledger, &record(id, "2026-02-09", 8, "200")).is_err());
    // From July the minimum of an hour is 25.949 lei.
    assert!(save(&mut ledger, &record(id, "2026-07-01", 8, "200")).is_err());

    // 25 days in a row are allowed, the 26th is not.
    for n in 1..=25 {
        save(
            &mut ledger,
            &record(id, &format!("2026-03-{n:02}"), 8, "200"),
        )
        .unwrap();
    }
    let refused = save(&mut ledger, &record(id, "2026-03-26", 8, "200"));
    assert!(refused.unwrap_err().to_string().contains("25 de zile"));

    // Over 90 days a year the program asks.
    for n in 1..=25 {
        save(
            &mut ledger,
            &record(id, &format!("2026-04-{n:02}"), 8, "200"),
        )
        .unwrap();
        save(
            &mut ledger,
            &record(id, &format!("2026-05-{n:02}"), 8, "200"),
        )
        .unwrap();
    }
    for n in 1..=14 {
        save(
            &mut ledger,
            &record(id, &format!("2026-06-{n:02}"), 8, "200"),
        )
        .unwrap();
    }
    let asking = Actor {
        confirmed: false,
        ..user()
    };
    let over = ledger.save_income_record(&asking, None, &record(id, "2026-06-20", 8, "200"));
    assert!(matches!(over, Err(Error::Confirm(_))));
}

#[test]
fn a_statement_of_day_labourers_is_booked_paid_and_declared() {
    let mut ledger = books();
    let id = hire(&mut ledger, &worker(Contract::DayLabourer, "1", "100"));
    for r in [
        record(id, "2026-02-09", 8, "200"),
        record(id, "2026-02-10", 10, "250"),
    ] {
        ledger.save_income_record(&user(), None, &r).unwrap();
    }
    // A day labourer without entries is paid the salary.
    hire(&mut ledger, &worker(Contract::DayLabourer, "2", "300"));
    // A day labourer is not on the salary payroll.
    let salaries = ledger
        .create_payroll(&user(), month("2026-02"), None)
        .unwrap();
    assert!(ledger.payroll_lines(salaries.id).unwrap().is_empty());

    let payroll = ledger
        .create_income_payroll(&user(), month("2026-02"), None)
        .unwrap();
    let lines = ledger.income_lines(payroll.id).unwrap();
    let figures: Vec<String> = lines
        .iter()
        .map(|l| format!("{} {} {} {} {}", l.gross, l.cas, l.base, l.tax, l.net))
        .collect();
    assert_eq!(
        figures,
        [
            "200.00 50.00 150.00 15.00 135.00",
            "250.00 63.00 187.00 19.00 168.00",
            "300.00 75.00 225.00 23.00 202.00",
        ]
    );
    let made = ledger.validate_income_payroll(&user(), payroll.id).unwrap();
    let booked: Vec<String> = made
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect();
    assert_eq!(
        booked,
        // The accounts and the order of the reference program: CAS before the tax.
        ["621=401 750.00", "401=4315 188.00", "401=444 57.00"]
    );
    assert!(ledger.delete_entry(&user(), made[0].id).is_err());
    assert!(
        ledger
            .save_income_record(&user(), None, &record(id, "2026-02-11", 8, "200"))
            .is_err()
    );
    let due = ledger.income_due(payroll.id, None).unwrap();
    let owed: Vec<String> = due
        .lines
        .iter()
        .map(|d| format!("{} {}", d.account, d.total))
        .collect();
    assert_eq!(owed, ["401 505.00", "4315 188.00", "444 57.00"]);
    let pay = |amount: &str| PayrollPayment {
        date: day("2026-02-28"),
        lines: vec![DuePayment {
            account: sym("401"),
            treasury: sym("5311"),
            amount: lei(amount),
        }],
    };
    assert!(ledger.pay_income(&user(), payroll.id, &pay("506")).is_err());
    ledger.pay_income(&user(), payroll.id, &pay("505")).unwrap();
    assert!(
        ledger
            .devalidate_income_payroll(&user(), payroll.id)
            .is_err()
    );
    let obligations: Vec<(&str, String)> = ledger
        .income_obligations(month("2026-02"))
        .unwrap()
        .iter()
        .map(|o| (o.code, o.amount.to_string()))
        .collect();
    assert_eq!(
        obligations,
        [("602", "57.00".to_owned()), ("412", "188.00".to_owned())]
    );
}

#[test]
fn copyright_lease_and_sports_are_taxed_by_their_own_rules() {
    let mut ledger = books();
    let writer = hire(&mut ledger, &worker(Contract::Copyright, "1", "100"));
    let owner = hire(&mut ledger, &worker(Contract::Lease, "2", "100"));
    let player = hire(&mut ledger, &worker(Contract::Sports, "3", "100"));
    let plain = record(writer, "2026-02-05", 0, "1000");
    let with_contributions = IncomeRecord {
        cas_base: lei("600"),
        cass_base: lei("600"),
        ..record(writer, "2026-02-20", 0, "1000")
    };
    for r in [
        plain,
        with_contributions,
        record(owner, "2026-02-10", 0, "5000"),
        record(player, "2026-02-15", 0, "10000"),
    ] {
        ledger.save_income_record(&user(), None, &r).unwrap();
    }
    let lease_cas = IncomeRecord {
        cas_base: lei("100"),
        ..record(owner, "2026-02-11", 0, "5000")
    };
    assert!(
        ledger
            .save_income_record(&user(), None, &lease_cas)
            .is_err()
    );
    let payroll = ledger
        .create_income_payroll(&user(), month("2026-02"), None)
        .unwrap();
    let figures: Vec<String> = ledger
        .income_lines(payroll.id)
        .unwrap()
        .iter()
        .map(|l| {
            format!(
                "{} {} {} {} {} {}",
                l.expense, l.cas, l.cass, l.base, l.tax, l.net
            )
        })
        .collect();
    assert_eq!(
        figures,
        [
            "400.00 0.00 0.00 600.00 60.00 940.00",
            "400.00 150.00 60.00 600.00 60.00 730.00",
            "1000.00 0.00 0.00 4000.00 400.00 4600.00",
            "0.00 0.00 1000.00 9000.00 900.00 8100.00",
        ]
    );
    ledger.validate_income_payroll(&user(), payroll.id).unwrap();
    assert_eq!(balance(&ledger, "621"), "17000.00");
    let codes: Vec<&str> = ledger
        .income_obligations(month("2026-02"))
        .unwrap()
        .iter()
        .map(|o| o.code)
        .collect();
    assert_eq!(codes, ["611", "451", "461", "619", "625", "474"]);
}

#[test]
fn declaration_205_takes_the_purchases_of_persons() {
    let mut ledger = books();
    let person = Partner {
        name: "Popescu Ion".into(),
        tax_code: CNP.into(),
        tax_kind: "29".into(),
        ..Partner::default()
    };
    let supplier = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &person)
        .unwrap();
    let mut rent = line("1", "1000", "612");
    rent.rate = Some("0".parse().unwrap());
    validated(
        &mut ledger,
        &header(Direction::In, "C1", supplier.id, "2026-03-01"),
        &[rent],
    );
    let account = supplier.account.unwrap().to_string();
    post(&mut ledger, "2026-03-05", "I1", &account, "446", "80");
    let rows = ledger.refresh_d205(&user(), 2026).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].base, rows[0].tax), (lei("800"), lei("80")));

    let dividends = D205Row {
        year: 2026,
        kind: "08".into(),
        name: "Ionescu Ana".into(),
        cnp: "1960101410019".into(),
        regime: 2,
        base: lei("10000"),
        tax: lei("1600"),
        distributed: lei("10000"),
        paid: lei("10000"),
        ..D205Row::default()
    };
    let wrong = D205Row {
        cnp: "1960101410018".into(),
        ..dividends.clone()
    };
    let refused = ledger
        .save_d205_row(&user(), None, &wrong)
        .unwrap_err()
        .to_string();
    assert!(!refused.contains("1960101410018"), "no CNP in errors");
    ledger.save_d205_row(&user(), None, &dividends).unwrap();
    let asking = Actor {
        confirmed: false,
        ..user()
    };
    assert!(matches!(
        ledger.refresh_d205(&asking, 2026),
        Err(Error::Confirm(_))
    ));
    let rows = ledger.d205_rows(2026).unwrap();
    let xml = d205_xml(&company(), &signer(), 2026, &rows).unwrap();
    dump("d205.xml", &xml);
    let text = String::from_utf8(xml).unwrap();
    // 2 beneficiaries, bases 10800 and tax 1680.
    assert!(text.contains("totalPlata_A=\"12482\""), "{text}");
    assert!(text.contains("tip_venit1=\"08\""), "{text}");
}

#[test]
fn declaration_101_follows_the_profit_calculation() {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger.validate_opening(&user(), month("2026-12")).unwrap();
    for (debit, credit, amount) in [
        ("4111", "707", "10000"),
        ("607", "371", "4000"),
        ("6581", "5121", "500"),
        ("6231", "5121", "1000"),
        ("6811", "2813", "300"),
    ] {
        post(&mut ledger, "2026-12-10", "D", debit, credit, amount);
    }
    let mut input = TaxInput::default();
    input.excluded.insert("6581".into(), lei("500"));
    ledger.save_tax_input(&user(), &input).unwrap();
    let statement = ledger.tax_statement().unwrap();
    let d = ledger.declaration_101().unwrap();
    for (key, value) in [
        ("P1", "10000"),
        ("P2", "5800"),
        ("P11", "300"),
        ("P22", "3900"),
        ("P25", "500"),
        ("P26", "896"),
        ("P28", "300"),
        ("P35", "5596"),
        ("P40", "5596"),
        ("P411", "895"),
        ("P48", "895"),
        ("P52", "895"),
    ] {
        assert_eq!(d.value(key), lei(value), "{key}");
    }
    assert_eq!(statement.base, lei("5596"));
    assert_eq!(d.due, day("2027-06-25"));
    let xml = declaration_101_xml(&company(), &signer(), &d).unwrap();
    dump("d101.xml", &xml);

    // A row written over is used by the rows that follow it.
    let typed = [("P39".to_owned(), lei("10000"))].into();
    ledger.save_d101(&user(), &typed).unwrap();
    let d = ledger.declaration_101().unwrap();
    // Losses take at most 70% of the profit of the year.
    assert_eq!(
        (d.value("P39a"), d.value("P40")),
        (lei("3917"), lei("1679"))
    );
    assert!(
        ledger
            .save_d101(&user(), &[("P40".to_owned(), lei("1"))].into())
            .is_err()
    );
}

#[test]
fn declaration_710_and_the_payment_orders() {
    let rows = [
        Correction {
            code: 103,
            due_initial: lei("1000"),
            due: lei("1200"),
            ..Correction::default()
        },
        Correction {
            code: 604,
            due_initial: lei("800"),
            due: lei("500"),
            ..Correction::default()
        },
    ];
    let xml = declaration_710_xml(&company(), &signer(), month("2026-03"), &rows).unwrap();
    dump("d710.xml", &xml);
    let same = [Correction {
        code: 103,
        ..Correction::default()
    }];
    assert!(declaration_710_xml(&company(), &signer(), month("2026-03"), &same).is_err());

    let mut ledger = books();
    hire(&mut ledger, &popescu("5000"));
    let payroll = ledger
        .create_payroll(&user(), month("2026-02"), None)
        .unwrap();
    let orders = |l: &Ledger| {
        l.payment_orders(
            &company(),
            OrderSource::Declaration112,
            month("2026-02"),
            day("2026-03-20"),
        )
    };
    assert!(orders(&ledger).is_err(), "not validated");
    ledger.validate_payroll(&user(), payroll.id).unwrap();
    let treasury = Treasury {
        name: "Trezoreria Cluj".into(),
        single_account: IBAN.into(),
        cam_account: IBAN.into(),
        vat_account: String::new(),
    };
    ledger.save_treasury_accounts(&user(), &treasury).unwrap();
    let made = orders(&ledger).unwrap();
    let amounts: Vec<String> = made.iter().map(|o| o.amount.to_string()).collect();
    assert_eq!(amounts, ["2033.00", "113.00"]);
    // What the order and the cash deposit slip write in words.
    assert_eq!(made[1].words, "o sută treisprezece lei");
    assert_eq!(made[0].due, day("2026-03-25"));

    ledger
        .save_employee_detail(
            &user(),
            &EmployeeDetail {
                employee: 1,
                iban: "ro49 aaaa 1b31 0075 9384 0000".into(),
                ..EmployeeDetail::default()
            },
        )
        .unwrap();
    let transfers = ledger
        .salary_transfers(payroll.id, CardAmount::Rest)
        .unwrap();
    assert_eq!(transfers[0].amount, lei("2967"));
    let debtor = Debtor {
        name: "Exemplu SRL",
        iban: IBAN,
    };
    let created = day("2026-03-01").and_hms_opt(10, 0, 0).unwrap();
    let xml = pain001(&debtor, &transfers, "PS1", created, day("2026-03-02"), true).unwrap();
    dump("pain001.xml", &xml);
    let text = String::from_utf8(xml).unwrap();
    assert!(
        text.contains("<InstdAmt Ccy=\"RON\">2967.00</InstdAmt>"),
        "{text}"
    );
    let taxes: Vec<_> = made.iter().map(|o| o.transfer()).collect();
    let xml = pain001(&debtor, &taxes, "OP", created, day("2026-03-20"), false).unwrap();
    dump("pain001_taxes.xml", &xml);
    assert!(transfers_csv(&debtor, &transfers).is_ok());
}

/// A service that takes each message and accepts it.
#[derive(Default)]
struct Double {
    sent: RefCell<Vec<Vec<u8>>>,
    refuse: bool,
}

impl RegesTransport for Double {
    fn send(&self, message: &[u8]) -> Result<String> {
        self.sent.borrow_mut().push(message.to_vec());
        Ok(format!("receipt-{}", self.sent.borrow().len()))
    }

    fn poll(&self) -> Result<Vec<RegesResult>> {
        Ok((1..=self.sent.borrow().len())
            .map(|n| RegesResult {
                receipt: format!("receipt-{n}"),
                success: !self.refuse,
                description: if self.refuse { "CNP duplicat" } else { "OK" }.into(),
                reference: Some("BEEE0A8B-4DCA-41BC-906C-E79627452B1E".into()),
            })
            .collect())
    }
}

fn operation(employee: i64, name: &str, data: OperationData) -> NewOperation {
    NewOperation {
        employee,
        operation: name.into(),
        recorded: day("2026-02-02"),
        data,
    }
}

#[test]
fn the_register_is_checked_written_and_answered() {
    let mut ledger = books();
    let bare = hire(&mut ledger, &popescu("5000"));
    let refused = ledger.add_reges_operation(
        &user(),
        "CLUJ",
        "Cluj-Napoca",
        &operation(bare, "InregistrareSalariat", OperationData::default()),
    );
    let message = refused.unwrap_err().to_string();
    assert!(
        message.contains("un CNP valid") && message.contains("adresa"),
        "{message}"
    );

    let full = Employee {
        cnp: CNP.into(),
        street: "Str. Doi".into(),
        city: "Cluj-Napoca".into(),
        cor_code: "251204".into(),
        job: "Programator".into(),
        contract_date: Some(day("2026-01-28")),
        ..popescu("5000")
    };
    ledger
        .save_employee(&user(), "CLUJ", Some(bare), &full)
        .unwrap();
    let add = |ledger: &mut Ledger, name: &str, data: OperationData| {
        ledger
            .add_reges_operation(&user(), "CLUJ", "Cluj-Napoca", &operation(bare, name, data))
            .unwrap()
            .id
    };
    let person = add(
        &mut ledger,
        "InregistrareSalariat",
        OperationData::default(),
    );
    let contract = add(&mut ledger, "AdaugareContract", OperationData::default());
    // The contract needs the identifier that REGES gives to the employee.
    let early = ledger.reges_file(&user(), "CLUJ", &[contract]);
    assert!(
        early
            .unwrap_err()
            .to_string()
            .contains("ID-ul salariatului")
    );
    let offline = ledger.send_reges(&user(), "CLUJ", &NotConnected, None, &[person]);
    assert!(
        offline
            .unwrap_err()
            .to_string()
            .contains("nu este conectată")
    );

    let service = Double::default();
    dump(
        "reges_salariat.xml",
        &ledger.reges_file(&user(), "CLUJ", &[person]).unwrap(),
    );
    assert_eq!(
        ledger
            .send_reges(&user(), "CLUJ", &service, None, &[person])
            .unwrap(),
        1
    );
    assert_eq!(ledger.poll_reges(&user(), &service).unwrap(), 1);
    assert!(!ledger.reges_record(bare).unwrap().employee_ref.is_empty());
    let history = ledger.reges_operations().unwrap();
    assert_eq!(history[0].status, "confirmed");
    assert!(ledger.delete_reges_operation(&user(), person).is_err());

    dump(
        "reges_contract.xml",
        &ledger.reges_file(&user(), "CLUJ", &[contract]).unwrap(),
    );
    let record = RegesRecord {
        contract_ref: "0C2E8ADF-44DC-4A41-B1E5-3C4013F306AC".into(),
        ..ledger.reges_record(bare).unwrap()
    };
    ledger.save_reges_record(&user(), &record).unwrap();
    let from = |text: &str, ground: &str| OperationData {
        effective: Some(day(text)),
        ground: ground.into(),
        ..OperationData::default()
    };
    let suspended = add(
        &mut ledger,
        "SuspendareContract",
        from("2026-03-02", "Art54"),
    );
    let resumed = add(
        &mut ledger,
        "IncetareSuspendareContract",
        OperationData {
            end: Some(day("2026-03-06")),
            ..from("2026-03-02", "Art54")
        },
    );
    let changed = add(&mut ledger, "ModificareContract", OperationData::default());
    let ended = add(
        &mut ledger,
        "IncetareContract",
        from("2026-04-01", "Art55LitB"),
    );
    let moved = add(
        &mut ledger,
        "PropunereMutareContract",
        OperationData {
            target_code: "1234567897".into(),
            target_name: "Alta SRL".into(),
            ..from("2026-05-01", "")
        },
    );
    let ids = [suspended, resumed, changed, ended, moved];
    dump(
        "reges_batch.xml",
        &ledger.reges_file(&user(), "CLUJ", &ids).unwrap(),
    );
    let changed_person = add(&mut ledger, "ModificareSalariat", OperationData::default());
    dump(
        "reges_salariat_mod.xml",
        &ledger
            .reges_file(&user(), "CLUJ", &[changed_person])
            .unwrap(),
    );

    let refusing = Double {
        refuse: true,
        ..Double::default()
    };
    ledger
        .send_reges(&user(), "CLUJ", &refusing, None, &[suspended])
        .unwrap();
    ledger.poll_reges(&user(), &refusing).unwrap();
    let line = ledger
        .reges_operations()
        .unwrap()
        .into_iter()
        .find(|o| o.id == suspended)
        .unwrap();
    assert_eq!(
        (line.status.as_str(), line.response.as_str()),
        ("error", "CNP duplicat")
    );

    ledger
        .save_leave(
            &user(),
            None,
            &Leave {
                id: 0,
                employee: bare,
                kind: LeaveKind::Unpaid,
                from: day("2026-06-01"),
                to: day("2026-06-05"),
                note: String::new(),
            },
        )
        .unwrap();
    let take = |l: &mut Ledger| l.take_reges_suspensions(&user(), day("2026-06-01"), None);
    assert_eq!(take(&mut ledger).unwrap(), 1);
    assert_eq!(take(&mut ledger).unwrap(), 0);

    let leaving = Employee {
        last_day: Some(day("2026-07-31")),
        ..ledger.employee(bare).unwrap()
    };
    ledger
        .save_employee(&user(), "CLUJ", Some(bare), &leaving)
        .unwrap();
    let end = operation(
        bare,
        "IncetareContract",
        OperationData {
            ground: "Art55LitB".into(),
            ..OperationData::default()
        },
    );
    let added = ledger
        .add_reges_operation(&user(), "CLUJ", "Cluj-Napoca", &end)
        .unwrap();
    assert_eq!(added.data.effective, Some(day("2026-08-01")));
}

#[test]
fn history_raises_certificates_and_a_log_without_personal_data() {
    let mut ledger = books();
    let employee = Employee {
        cnp: CNP.into(),
        street: "Strada Ascunsă".into(),
        ..popescu("5000")
    };
    let id = hire(&mut ledger, &employee);
    let proposed = ledger
        .raise_proposal(RaiseBy::Percent, lei("10"), day("2026-03-01"))
        .unwrap();
    assert_eq!(proposed[0].new_salary, lei("5500"));
    let raise = Raise {
        lines: vec![NewSalary {
            employee: id,
            salary: proposed[0].new_salary,
        }],
        since: day("2026-03-01"),
        document: "AA 1".into(),
    };
    // As the reference program, not before the payroll of the month before the raise.
    let early = ledger.raise_salaries(&user(), &raise).unwrap_err();
    assert!(early.to_string().contains("luna anterioară"), "{early}");
    ledger
        .create_payroll(&user(), month("2026-02"), None)
        .unwrap();
    assert_eq!(ledger.raise_salaries(&user(), &raise).unwrap(), 1);
    let history: Vec<String> = ledger
        .salary_history(id)
        .unwrap()
        .iter()
        .map(|c| format!("{} {} {}", c.since, c.salary, c.document))
        .collect();
    assert_eq!(history, ["2026-02-01 5000.00 ", "2026-03-01 5500.00 AA 1"]);
    let text = ledger
        .document_text(&company(), id, "employment", &on("2026-04-01"), true)
        .unwrap();
    assert!(
        text.body.contains(CNP) && text.body.contains("5500.00 lei"),
        "{}",
        text.body
    );
    assert!(!text.body.contains("{{"), "{}", text.body);
    ledger
        .save_template(&user(), "employment", "Text {{nume}}")
        .unwrap();
    let own = ledger
        .document_text(&company(), id, "employment", &on("2026-04-01"), true)
        .unwrap();
    assert_eq!(own.body, "Text POPESCU");
    let seniority = ledger.seniority(day("2026-04-30")).unwrap();
    assert_eq!(seniority[0].here.months, 3);

    for line in ledger.operation_log(100).unwrap() {
        for secret in [CNP, "5000", "5500", "Ascunsă"] {
            assert!(
                !line.detail.contains(secret),
                "{}: {}",
                line.action,
                line.detail
            );
        }
    }
}

#[test]
fn awards_go_into_the_pay_with_their_own_taxes() {
    let mut ledger = books();
    let id = hire(&mut ledger, &popescu("5000"));
    let kinds = ledger.award_kinds().unwrap();
    assert_eq!(kinds[0].name, "Primă de vacanță");
    let award = Award {
        id: 0,
        employee: id,
        month: month("2026-02"),
        kind: kinds[0].id,
        amount: lei("1000"),
    };
    let payroll = ledger
        .create_payroll(&user(), month("2026-02"), None)
        .unwrap();
    // The payroll that is already open takes the award at once.
    ledger.save_award(&user(), None, &award).unwrap();
    let f = ledger.payroll_lines(payroll.id).unwrap()[0].figures;
    assert_eq!(
        (f.gross, f.cas, f.cass, f.deduction, f.tax),
        (lei("6000"), lei("1500"), lei("600"), lei("20"), lei("388"))
    );
    ledger.validate_payroll(&user(), payroll.id).unwrap();
    assert!(ledger.save_award(&user(), None, &award).is_err());
}

#[test]
fn the_payer_of_a_certificate_can_be_chosen() {
    let mut ledger = books();
    let id = hire(&mut ledger, &popescu("5000"));
    let certificate = SickLeave {
        employee: id,
        series: "AB".into(),
        number: "1".into(),
        granted: Some(day("2026-02-16")),
        code: "03".into(),
        diagnosis: "100".into(),
        place: 1,
        from: Some(day("2026-02-16")),
        to: Some(day("2026-02-20")),
        percent: Some(80),
        base_days: Some(120),
        base_income: Some(lei("24000")),
        payer: "FS".into(),
        ..SickLeave::default()
    };
    let saved = ledger.save_sick_leave(&user(), None, &certificate).unwrap();
    let payroll = ledger
        .create_payroll(&user(), month("2026-02"), None)
        .unwrap();
    let by_employer = ledger.payroll_lines(payroll.id).unwrap()[0].figures;
    assert!(by_employer.sick_employer > lei("0") && by_employer.sick_fund == lei("0"));
    let by_fund = SickLeave {
        payer: "FAAMBP".into(),
        ..saved.clone()
    };
    ledger
        .save_sick_leave(&user(), Some(saved.id), &by_fund)
        .unwrap();
    ledger.refresh_payroll(&user(), payroll.id).unwrap();
    let f = ledger.payroll_lines(payroll.id).unwrap()[0].figures;
    // Four of the five days before, one cut. A confirmed accident has all five: three from the
    // employer (Law 346/2002 art. 34).
    assert_eq!(by_employer.sick_employer, lei("640"));
    assert_eq!((f.sick_employer, f.sick_fund), (lei("480"), lei("320")));
    let flu = SickLeave {
        code: "01".into(),
        percent: None,
        ..by_fund
    };
    assert!(
        ledger
            .save_sick_leave(&user(), Some(saved.id), &flu)
            .is_err()
    );
}

/// A laptop of 6000 lei over 24 months, depreciated in February, revalued in March.
fn revalued(kind: EventKind, fair: &str) -> (Ledger, i64) {
    let mut ledger = books();
    let asset = Asset {
        name: "LAPTOP".into(),
        class: "2.2.9.".into(),
        date: Some(day("2026-01-10")),
        value: lei("6000"),
        months: 24,
        ..Asset::default()
    };
    let id = ledger.save_asset(&user(), None, &asset).unwrap().id;
    let event = AssetEvent {
        id: 0,
        asset: id,
        kind,
        date: day("2026-03-15"),
        document: "PV1".into(),
        amount: lei(fair),
        months: 0,
        note: String::new(),
    };
    let early = record_event(&mut ledger, &event);
    assert!(early.unwrap_err().to_string().contains("amortizarea"));
    for _ in ["ian", "feb"] {
        ledger.close_depreciation(&user()).unwrap();
        ledger.close_vat(&user(), false).ok();
        ledger.close_result(&user()).unwrap();
        ledger.close_month(&user()).unwrap();
    }
    record_event(&mut ledger, &event).unwrap();
    (ledger, id)
}

fn revaluation_entries(ledger: &Ledger) -> Vec<String> {
    ledger
        .entries(day("2026-03-15"), day("2026-03-15"))
        .unwrap()
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect()
}

fn next_month(ledger: &mut Ledger) -> String {
    let made = ledger.close_depreciation(&user()).unwrap();
    ledger.close_vat(&user(), false).ok();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
    made[0].amount.to_string()
}

#[test]
fn a_gross_revaluation_restates_the_value_and_the_depreciation() {
    let (mut ledger, id) = revalued(EventKind::RevaluationGross, "7200");
    // The typed value is the new gross value: 6000 and 500 both grow by a fifth.
    assert_eq!(
        revaluation_entries(&ledger),
        ["2132=105 1200.00", "105=2813 100.00"]
    );
    assert_eq!(next_month(&mut ledger), "250.00");
    assert_eq!(next_month(&mut ledger), "300.00");
    let state = ledger.assets().unwrap().remove(0);
    assert_eq!(state.inventory, lei("7200"));
    assert_eq!(state.recorded, lei("900"));
    let changed = Asset {
        value: lei("6500"),
        ..state.asset.clone()
    };
    assert!(ledger.save_asset(&user(), Some(id), &changed).is_err());
    let scrapped = AssetEvent {
        id: 0,
        asset: id,
        kind: EventKind::Scrapping,
        date: day("2026-05-20"),
        document: "PV2".into(),
        amount: lei("0"),
        months: 0,
        note: String::new(),
    };
    let event = record_event(&mut ledger, &scrapped).unwrap();
    let made: Vec<String> = ledger
        .book_disposal(&user(), id, event)
        .unwrap()
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect();
    // 900 recorded and 300 of May, then the reserve of 1100.
    assert_eq!(
        made,
        ["2813=2132 1200.00", "6583=2132 6000.00", "105=1175 1100.00"]
    );
}

#[test]
fn a_net_revaluation_below_the_value_is_an_expense() {
    let (mut ledger, id) = revalued(EventKind::RevaluationNet, "5000");
    assert_eq!(
        revaluation_entries(&ledger),
        ["2813=2132 500.00", "655=2132 500.00"]
    );
    assert_eq!(next_month(&mut ledger), "250.00");
    // The restatement took off the depreciation up to March, so 5000 over the 22 months
    // that are left.
    assert_eq!(next_month(&mut ledger), "227.27");
    let state = ledger.assets().unwrap().remove(0);
    assert_eq!((state.asset.id, state.inventory), (id, lei("5000")));
    assert_eq!(state.asset.remaining, Some(lei("4772.73")));
}

#[test]
fn employees_and_assets_are_read_from_a_file() {
    let mut ledger = books();
    hire(&mut ledger, &popescu("5000"));
    let text = "nume;prenume;data_angajarii;nr_contract;salariu;cnp\n\
                POPESCU;ION;01.02.2026;1;5000;\n\
                STAN;DAN;02.03.2026;2;4325;1960101410019\n";
    let done = ledger.import_employees(&user(), "CLUJ", text).unwrap();
    assert_eq!((done.added, done.skipped), (1, 1));
    let bad = "nume;prenume;data_angajarii;nr_contract\nA;B;ieri;9\n";
    let refused = ledger.import_employees(&user(), "CLUJ", bad).unwrap_err();
    assert!(refused.to_string().contains("Rândul 2"));
    assert!(
        ledger
            .import_employees(&user(), "CLUJ", "nume\nA\n")
            .is_err()
    );

    // A row that only the books refuse takes the earlier rows back with it.
    let half = "denumire;cod_clasa;data;valoare;cont\n\
                A;2.2.9.;2026-01-05;100;\n\
                B;2.2.9.;2026-01-05;100;9999\n";
    assert!(ledger.import_assets(&user(), half).is_err());
    assert!(ledger.assets().unwrap().is_empty());

    let text = "denumire,cod_clasa,data,valoare,val_ramasa,durata_ramasa\n\
                \"Server, rack\",2.2.9.,2025-12-01,12000,6000,12\n";
    assert_eq!(ledger.import_assets(&user(), text).unwrap().added, 1);
    assert_eq!(ledger.import_assets(&user(), text).unwrap().skipped, 1);
    assert_eq!(
        ledger.assets().unwrap()[0].asset.remaining,
        Some(lei("6000"))
    );
}

#[test]
fn the_entries_of_a_revaluation_change_only_with_it() {
    let (mut ledger, _) = revalued(EventKind::RevaluationNet, "15000");
    let made: Vec<i64> = ledger
        .entries(day("2026-01-01"), day("2027-12-31"))
        .unwrap()
        .iter()
        .filter(|e| e.explanation.starts_with("Reevaluare"))
        .map(|e| e.id)
        .collect();
    assert!(!made.is_empty());
    for id in made {
        assert!(ledger.delete_entry(&user(), id).is_err());
    }
}

/// The reference program, 28.12.2026: 8 hours at 25 lei are `Brut 200` and `Net 135`; under 24.50 an hour is
/// refused. The place of work is not mandatory.
#[test]
fn an_entry_of_a_day_labourer_has_its_pay_by_the_hour_net_and_place() {
    let mut ledger = books();
    let id = hire(&mut ledger, &worker(Contract::DayLabourer, "1", "100"));
    let entry = |date: &str, hours, hourly: &str, gross: &str| IncomeRecord {
        hourly: Some(lei(hourly)),
        ..record(id, date, hours, gross)
    };
    let mut save = |r: &IncomeRecord| ledger.save_income_record(&user(), None, r);
    let first = IncomeRecord {
        place: " Ferma Apahida ".into(),
        ..entry("2026-02-09", 8, "25", "0")
    };
    assert_eq!(save(&first).unwrap().gross, lei("200"));
    let low = save(&entry("2026-02-10", 8, "24.49", "0")).unwrap_err();
    assert!(low.to_string().contains("24.50"), "{low}");
    save(&entry("2026-02-10", 8, "24.50", "196")).unwrap();
    // The three numbers must agree, and four hours are paid like eight.
    assert!(save(&entry("2026-02-11", 8, "25", "210")).is_err());
    assert!(save(&entry("2026-02-11", 4, "25", "0")).is_err());
    // An amount of its own, as before.
    save(&record(id, "2026-02-12", 4, "200")).unwrap();
    let rows = ledger.income_register(Some(id)).unwrap();
    let net: Vec<_> = rows.iter().map(|r| r.net.unwrap()).collect();
    assert_eq!(net, ["135", "132", "135"].map(lei));
    assert_eq!(rows[0].record.place, "Ferma Apahida");
    assert_eq!(rows[2].record.hourly, None);
    // The statement of the month pays the same.
    let month = "2026-02".parse().unwrap();
    let statement = ledger.create_income_payroll(&user(), month, None).unwrap();
    assert_eq!(statement.net, lei("402"));
}

#[test]
fn the_register_of_a_person_shows_only_their_entries() {
    let mut ledger = books();
    let author = hire(&mut ledger, &worker(Contract::Copyright, "1", "1000"));
    let other = Employee {
        cnp: "2900202410018".into(),
        ..worker(Contract::Lease, "2", "1000")
    };
    let lease = hire(&mut ledger, &other);
    for id in [author, lease] {
        ledger
            .save_income_record(&user(), None, &record(id, "2026-02-28", 0, "1000"))
            .unwrap();
    }
    let mine = ledger.income_register(Some(author)).unwrap();
    assert_eq!((mine.len(), mine[0].net), (1, Some(lei("940"))));
    assert_eq!(ledger.income_register(None).unwrap().len(), 2);
    // Pay by the hour and a place belong to day labourers.
    let hourly = IncomeRecord {
        hourly: Some(lei("25")),
        ..record(author, "2026-02-27", 0, "1000")
    };
    assert!(ledger.save_income_record(&user(), None, &hourly).is_err());
}
