//! Users and rights, maintenance, number ranges, company options and master rules.
#![allow(clippy::unwrap_used)]

mod common;

use common::{balance, books, day, draft, header, lei, line, sym, user, validated};
use libreconta_core::Error;
use libreconta_core::account::Sides;
use libreconta_core::catalog::Item;
use libreconta_core::company::{Companies, Company};
use libreconta_core::delivery::Taken;
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::fx::FxHeader;
use libreconta_core::ledger::Opening;
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::maintenance::check_archive;
use libreconta_core::numbering::{HIGHEST, LAST_ENTERED, NumberKind, NumberRange};
use libreconta_core::partner::{Partner, PartnerKind, PartnerStatus};
use libreconta_core::partner_rules::TradeOptions;
use libreconta_core::recode::Recoded;
use libreconta_core::reminder::{AlertSettings, Reminder, Term};
use libreconta_core::sgr::SgrItem;
use libreconta_core::stock_doc::RecipeLine;
use libreconta_core::users::LogFilter;
use libreconta_core::users::{Operation, Rights, User, Users, hash_password, password_matches};

fn asking() -> Actor {
    Actor {
        confirmed: false,
        ..user()
    }
}

#[test]
fn passwords_are_argon2id_with_their_own_salt() {
    let first = hash_password("parola-mea-1").unwrap();
    let second = hash_password("parola-mea-1").unwrap();
    assert!(
        first.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"),
        "{first}"
    );
    assert_ne!(first, second);
    assert!(password_matches("parola-mea-1", Some(&first)));
    assert!(!password_matches("parola-mea-2", Some(&first)));
    assert!(!password_matches("", None));
    assert!(hash_password("scurtă").is_err());
    assert!(hash_password(&"a".repeat(201)).is_err());
}

#[test]
fn one_check_decides_the_rights() {
    let someone = User {
        rights: Rights {
            add: true,
            ..Rights::default()
        },
        denied_screens: vec!["payroll".into()],
        denied_companies: vec!["0002".into()],
        ..User::default()
    };
    let may = |company, screens: &[&str], operation| {
        someone.check(Some(company), screens, operation).is_ok()
    };
    assert!(may("0001", &["sales"], Operation::Add));
    assert!(!may("0002", &["sales"], Operation::Read));
    assert!(!may("0001", &["payroll"], Operation::Read));
    assert!(may("0001", &["payroll", "employees"], Operation::Read));
    for operation in [
        Operation::Modify,
        Operation::Delete,
        Operation::Validate,
        Operation::Devalidate,
        Operation::Pay,
        Operation::Admin,
    ] {
        assert!(!may("0001", &["sales"], operation), "{operation:?}");
    }
    let admin = User {
        admin: true,
        ..someone.clone()
    };
    assert!(
        admin
            .check(Some("0002"), &["payroll"], Operation::Admin)
            .is_ok()
    );
}

#[test]
fn the_users_file_keeps_no_password() {
    let folder = tempfile::tempdir().unwrap();
    let mut users = Users::open(folder.path()).unwrap();
    let admin = users
        .create_admin(&hash_password("secret-secret").unwrap())
        .unwrap();
    assert!(admin.admin && admin.has_password);
    assert!(users.create_admin("x").is_err());
    assert!(
        users.delete("ADMIN", admin.id).is_err(),
        "the last Admin stays"
    );
    let twin = User {
        name: "admin".into(),
        ..User::default()
    };
    assert!(matches!(
        users.save("ADMIN", None, &twin),
        Err(Error::DuplicateCode(_))
    ));
    drop(users);
    for file in std::fs::read_dir(folder.path()).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("secret-secret"));
    }
}

fn company(companies: &mut Companies) -> Company {
    let company = Company {
        name: "Prima SRL".into(),
        tax_code: "1235".into(),
        ..Company::default()
    };
    companies.create(&user(), &company).unwrap()
}

fn start(ledger: &mut Ledger) {
    ledger
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
}

fn partner(ledger: &mut Ledger, kind: PartnerKind, name: &str) -> Partner {
    let partner = Partner {
        name: name.into(),
        ..Partner::default()
    };
    ledger.save_partner(&user(), kind, None, &partner).unwrap()
}

#[test]
fn a_backup_is_checked_before_it_replaces_anything() {
    let folder = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let firm = company(&mut companies);
    let mut ledger = companies.ledger(&firm.code).unwrap();
    start(&mut ledger);
    common::post(&mut ledger, "2026-01-05", "D1", "628", "401", "10");
    drop(ledger);

    let archive = companies.backup(&firm.code, Some(second.path())).unwrap();
    assert_eq!(std::fs::read_dir(second.path()).unwrap().count(), 1);
    let next = companies.backup(&firm.code, None).unwrap();
    assert_ne!(archive.name, next.name, "an archive is never overwritten");
    assert!(
        companies
            .backup(&firm.code, Some("relativ".as_ref()))
            .is_err()
    );
    let path = companies.archive_path(&firm.code, &archive.name).unwrap();
    assert_eq!(check_archive(&path).unwrap().tax_code, "1235");
    for name in ["../societati.db", "/etc/passwd", "altceva.db"] {
        assert!(companies.archive_path(&firm.code, name).is_err(), "{name}");
    }

    let mut ledger = companies.ledger(&firm.code).unwrap();
    common::post(&mut ledger, "2026-01-06", "D2", "628", "401", "20");
    drop(ledger);
    assert!(matches!(
        companies.restore(&asking(), &firm.code, &path),
        Err(Error::Confirm(_))
    ));
    let entries = |companies: &Companies| {
        let ledger = companies.ledger(&firm.code).unwrap();
        ledger
            .entries(day("2026-01-01"), day("2026-12-31"))
            .unwrap()
            .len()
    };
    assert_eq!(entries(&companies), 2);
    let safety = companies.restore(&user(), &firm.code, &path).unwrap();
    assert_eq!(entries(&companies), 1);
    // What was replaced is kept and can come back.
    let kept = companies.archive_path(&firm.code, &safety.name).unwrap();
    companies.restore(&user(), &firm.code, &kept).unwrap();
    assert_eq!(entries(&companies), 2);

    // Not a database, a damaged one, and one with a trigger that was slipped in.
    let bad = folder.path().join("rau.db");
    std::fs::write(&bad, b"nu sunt o baza de date").unwrap();
    assert!(companies.restore(&user(), &firm.code, &bad).is_err());
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.truncate(bytes.len() / 2);
    std::fs::write(&bad, bytes).unwrap();
    assert!(check_archive(&bad).is_err());
    // The archive is a ZIP file with the database inside, which is what gets tampered with.
    assert!(archive.name.ends_with(".zip"), "{}", archive.name);
    let mut packed = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut inside = packed.by_name("registre.db").unwrap();
    std::io::copy(&mut inside, &mut std::fs::File::create(&bad).unwrap()).unwrap();
    assert!(check_archive(&bad).is_ok());
    rusqlite::Connection::open(&bad)
        .unwrap()
        .execute_batch("CREATE TRIGGER trap AFTER INSERT ON entry BEGIN DELETE FROM account; END")
        .unwrap();
    assert!(check_archive(&bad).is_err());
    assert!(companies.restore(&user(), &firm.code, &bad).is_err());
    assert_eq!(entries(&companies), 2);
}

#[test]
fn companies_are_copied_and_removed_without_losing_data() {
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let firm = company(&mut companies);
    start(&mut companies.ledger(&firm.code).unwrap());
    let copy = companies.copy(&user(), &firm.code, "Copie SRL").unwrap();
    assert_eq!(copy.code, "0002");
    let copied = companies.ledger(&copy.code).unwrap();
    assert!(copied.start_month().unwrap().is_some());
    assert!(copied.verify().unwrap().is_empty());
    drop(copied);
    assert!(matches!(
        companies.delete(&asking(), &copy.code),
        Err(Error::Confirm(_))
    ));
    companies.delete(&user(), &copy.code).unwrap();
    assert!(companies.get(&copy.code).is_err());
    assert_eq!(
        std::fs::read_dir(folder.path().join("sterse"))
            .unwrap()
            .count(),
        1
    );
    assert!(
        folder.path().join("salv_bd/0002").is_dir(),
        "its archives stay"
    );
    let again = companies.create(&user(), &copy).unwrap();
    // The archives and the rights of the removed company keep its code.
    assert_eq!(again.code, "0003");
    assert!(companies.backup_due(&firm.code, 10).is_ok_and(|due| !due));
}

#[test]
fn ranges_give_the_numbers() {
    let mut ledger = Ledger::in_memory().unwrap();
    start(&mut ledger);
    let customer = partner(&mut ledger, PartnerKind::Customer, "Client");
    let range = |first: &str, last: &str, user: &str| NumberRange {
        id: 0,
        kind: NumberKind::Sale,
        year: 2026,
        first: first.into(),
        last: last.into(),
        user: user.into(),
        mode: String::new(),
        marked: true,
    };
    let sale = |ledger: &mut Ledger, actor: &Actor| {
        let header = DocumentHeader {
            direction: Direction::Out,
            kind: String::new(),
            number: String::new(),
            partner: customer.id,
            cash_vat: false,
            date: day("2026-02-01"),
            due: None,
            spv_id: String::new(),
            document_date: None,
            notes: String::new(),
            agent: None,
        };
        ledger
            .save_document(actor, None, &header)
            .map(|d| d.header.number)
    };
    assert_eq!(sale(&mut ledger, &user()).unwrap(), "1");
    ledger
        .save_number_range(&user(), None, &range("AA00009", "AA00010", ""))
        .unwrap();
    assert!(
        ledger
            .save_number_range(&user(), None, &range("BB1", "BB9", ""))
            .is_err(),
        "one range for a document, year and user"
    );
    assert!(
        ledger
            .save_number_range(&user(), None, &range("CC5", "CC1", "ION"))
            .is_err()
    );
    ledger
        .save_number_range(&user(), None, &range("ION001", "ION999", "ion"))
        .unwrap();
    let ion = Actor {
        name: "ION".into(),
        ..user()
    };
    assert_eq!(sale(&mut ledger, &user()).unwrap(), "AA00009");
    assert_eq!(sale(&mut ledger, &ion).unwrap(), "ION001");
    assert_eq!(sale(&mut ledger, &user()).unwrap(), "AA00010");
    let full = sale(&mut ledger, &user()).unwrap_err().to_string();
    assert!(full.contains("epuizată"), "{full}");
}

#[test]
fn codes_move_with_their_records() {
    let mut ledger = Ledger::in_memory().unwrap();
    start(&mut ledger);
    let kept = partner(&mut ledger, PartnerKind::Supplier, "Furnizor");
    let twin = partner(&mut ledger, PartnerKind::Supplier, "Furnizor dublat");
    common::post(&mut ledger, "2026-01-05", "F1", "628", "401.00002", "10");
    assert!(matches!(
        ledger.recode(&asking(), Recoded::Supplier, &twin.code, &kept.code),
        Err(Error::Confirm(_))
    ));
    ledger
        .recode(&user(), Recoded::Supplier, &twin.code, &kept.code)
        .unwrap();
    assert_eq!(ledger.partners(PartnerKind::Supplier).unwrap().len(), 1);
    let entries = ledger
        .entries(day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert_eq!(entries[0].credit, sym("401.00001"));
    assert!(ledger.account(&sym("401.00002")).is_err());

    ledger
        .recode(&user(), Recoded::Supplier, "00001", "00077")
        .unwrap();
    let renamed = ledger.partners(PartnerKind::Supplier).unwrap().remove(0);
    assert_eq!(renamed.account, Some(sym("401.00077")));
    // An entry between the two accounts would end up with one account on both sides.
    common::post(&mut ledger, "2026-01-06", "F2", "628", "401.00077", "5");
    assert!(
        ledger
            .recode(&user(), Recoded::Account, "628", "401.00077")
            .is_err()
    );
    ledger
        .recode(&user(), Recoded::Account, "628", "605")
        .unwrap();
    assert!(ledger.verify().unwrap().is_empty());
}

#[test]
fn settings_change_what_the_documents_do() {
    let mut ledger = Ledger::in_memory().unwrap();
    start(&mut ledger);
    let mut options = ledger.options().unwrap();
    assert!(options.partner_in_explanation && options.stock_entries_on_operation_date);
    options.due_working_days = true;
    options.partner_in_explanation_out = false;
    options.item_in_explanation_out = true;
    options.prices_from_gross = true;
    options.branch_index = "B".into();
    ledger.save_options(&user(), &options).unwrap();
    assert_eq!(ledger.options().unwrap(), options);

    let mut customer = Partner {
        name: "Client".into(),
        due_days: 3,
        ..Partner::default()
    };
    customer = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &customer)
        .unwrap();
    assert_eq!(customer.code, "00001B");
    assert_eq!(customer.account, Some(sym("4111.00001B")));
    assert_eq!(
        ledger
            .next_code(libreconta_core::master::List::Customers)
            .unwrap(),
        "00002B"
    );

    // Thursday 30 April 2026 and three days without weekends: the holiday of 1 May counts.
    let header = DocumentHeader {
        direction: Direction::Out,
        kind: String::new(),
        number: String::new(),
        partner: customer.id,
        cash_vat: false,
        date: day("2026-04-30"),
        due: None,
        spv_id: String::new(),
        document_date: None,
        notes: String::new(),
        agent: None,
    };
    let sale = ledger.save_document(&user(), None, &header).unwrap();
    assert_eq!(sale.header.due, Some(day("2026-05-05")));
    // 3 pieces at 0.8264: with VAT 1.00 each, so 3.00 and not 3.00 minus a ban.
    let line = NewLine {
        name: "Serviciu".into(),
        account: Some(sym("704")),
        quantity: "3".parse().unwrap(),
        price: "0.8264".parse().unwrap(),
        ..NewLine::default()
    };
    let saved = ledger.save_line(&user(), sale.id, None, &line).unwrap();
    assert_eq!(saved.total.to_string(), "3.00");
    assert_eq!(saved.value.to_string(), "2.48");
    ledger.validate_documents(&user(), &[sale.id]).unwrap();
    let entries = ledger.document_entries(sale.id).unwrap();
    assert_eq!(entries[0].explanation, "Ieșire: Serviciu");
    assert_eq!(entries[1].explanation, "TVA 21");
}

#[test]
fn blocked_and_warned_partners() {
    let mut ledger = Ledger::in_memory().unwrap();
    start(&mut ledger);
    let mut supplier = partner(&mut ledger, PartnerKind::Supplier, "Furnizor");
    let header = |number: &str| DocumentHeader {
        direction: Direction::In,
        kind: String::new(),
        number: number.into(),
        partner: supplier.id,
        cash_vat: false,
        date: day("2026-01-10"),
        due: None,
        spv_id: String::new(),
        document_date: None,
        notes: String::new(),
        agent: None,
    };
    let first = header("F1");
    let second = header("F2");
    supplier.status = PartnerStatus::Warning;
    let save = |ledger: &mut Ledger, supplier: &Partner| {
        ledger
            .save_partner(&user(), PartnerKind::Supplier, Some(supplier.id), supplier)
            .unwrap();
    };
    save(&mut ledger, &supplier);
    assert!(matches!(
        ledger.save_document(&asking(), None, &first),
        Err(Error::Confirm(_))
    ));
    let made = ledger.save_document(&user(), None, &first).unwrap();
    supplier.status = PartnerStatus::Blocked;
    save(&mut ledger, &supplier);
    assert!(ledger.save_document(&user(), None, &second).is_err());
    let refused = ledger.validate_documents(&user(), &[made.id]).unwrap_err();
    assert!(refused.to_string().contains("blocat"), "{refused}");
}

#[test]
fn alerts_show_what_is_near() {
    let mut ledger = Ledger::in_memory().unwrap();
    start(&mut ledger);
    let reminder = Reminder {
        text: "Revizia".into(),
        due: day("2026-02-20"),
        warn_days: 7,
        prepared: true,
        ..Reminder::default()
    };
    ledger.save_reminder(&user(), None, &reminder).unwrap();
    assert!(ledger.reminders().unwrap()[0].prepared);
    // The 13 permanent alerts of the reference program, all off in a new company.
    let mut settings = ledger.alert_settings().unwrap();
    let terms: Vec<(&str, Term, u32, u32, u32, bool)> = settings
        .permanent
        .iter()
        .map(|a| {
            (
                a.key.as_str(),
                a.term,
                a.day,
                a.month,
                a.warn_days,
                a.active,
            )
        })
        .collect();
    use Term::{Monthly, Quarterly, Yearly};
    assert_eq!(
        terms,
        [
            ("d100", Quarterly, 25, 0, 5, false),
            ("d300", Monthly, 25, 0, 5, false),
            ("d390", Quarterly, 25, 0, 5, false),
            ("d394", Monthly, 25, 0, 5, false),
            ("budget", Monthly, 25, 0, 5, false),
            ("insurance", Monthly, 25, 0, 5, false),
            ("d112", Monthly, 25, 0, 5, false),
            ("payroll", Monthly, 25, 0, 5, false),
            ("statements", Yearly, 30, 4, 10, false),
            ("semiannual", Yearly, 15, 8, 10, false),
            ("d094", Yearly, 25, 1, 10, false),
            ("d392", Yearly, 25, 1, 10, false),
            ("d398", Quarterly, 25, 0, 5, false),
        ]
    );
    for alert in &mut settings.permanent {
        alert.active = matches!(alert.key.as_str(), "d112" | "d394");
        if alert.key == "d394" {
            alert.day = 30;
        }
    }
    settings.sales_due = true;
    ledger.save_alert_settings(&user(), &settings).unwrap();
    assert_eq!(
        ledger.alert_settings().unwrap().permanent,
        settings.permanent
    );
    let dates = |ledger: &Ledger, today: &str| -> Vec<(&str, String)> {
        ledger
            .alerts(day(today))
            .unwrap()
            .into_iter()
            .map(|a| (a.kind, a.date.to_string()))
            .collect()
    };
    assert_eq!(dates(&ledger, "2026-02-01"), []);
    assert_eq!(
        dates(&ledger, "2026-02-13"),
        [("reminder", "2026-02-20".to_owned())]
    );
    // 25 January 2026 is a Sunday, so the date is Monday the 26th.
    assert_eq!(
        dates(&ledger, "2026-01-21"),
        [("declaration", "2026-01-26".to_owned())]
    );
    // February has no 30th: the last day, a Saturday, moves to 2 March.
    assert_eq!(
        dates(&ledger, "2026-02-27"),
        [
            ("reminder", "2026-02-20".to_owned()),
            ("declaration", "2026-03-02".to_owned())
        ]
    );
}

#[test]
fn quarterly_and_yearly_alerts_follow_their_terms() {
    let mut ledger = Ledger::in_memory().unwrap();
    start(&mut ledger);
    let mut settings = ledger.alert_settings().unwrap();
    for alert in &mut settings.permanent {
        alert.active = matches!(alert.key.as_str(), "d100" | "statements");
    }
    ledger.save_alert_settings(&user(), &settings).unwrap();
    let dates = |today: &str| -> Vec<String> {
        ledger
            .alerts(day(today))
            .unwrap()
            .into_iter()
            .map(|a| a.date.to_string())
            .collect()
    };
    // Ten days before 30 April only the yearly one shows.
    assert_eq!(dates("2026-04-20"), ["2026-04-30"]);
    // The quarter of March: 25 April 2026 is a Saturday.
    assert_eq!(dates("2026-04-22"), ["2026-04-27", "2026-04-30"]);
    assert_eq!(dates("2026-05-21"), Vec::<String>::new());
}

#[test]
fn partner_balances_come_from_the_old_invoices() {
    let mut ledger = Ledger::in_memory().unwrap();
    let synthetic = |account: &str, sides: Sides| Opening {
        account: sym(account),
        initial: sides,
        prior: sides,
    };
    ledger
        .set_opening(&user(), &synthetic("401", Sides::credit(lei("2000"))))
        .unwrap();
    ledger
        .set_opening(&user(), &synthetic("1012", Sides::debit(lei("2000"))))
        .unwrap();
    let month = "2026-01".parse().unwrap();
    ledger.validate_opening(&user(), month).unwrap();
    let first = partner(&mut ledger, PartnerKind::Supplier, "Unu");
    let second = partner(&mut ledger, PartnerKind::Supplier, "Doi");
    for (supplier, number, amount) in [
        (&first, "10000", "1000"),
        (&first, "10001", "800"),
        (&second, "20000", "200"),
    ] {
        let header = DocumentHeader {
            direction: Direction::In,
            kind: String::new(),
            number: number.into(),
            partner: supplier.id,
            cash_vat: false,
            date: day("2025-12-20"),
            due: None,
            spv_id: String::new(),
            document_date: None,
            notes: String::new(),
            agent: None,
        };
        let made = ledger.save_document(&user(), None, &header).unwrap();
        let line = NewLine {
            name: "Sold".into(),
            account: Some(sym("628")),
            quantity: "1".parse().unwrap(),
            price: amount.parse().unwrap(),
            rate: Some(Default::default()),
            ..NewLine::default()
        };
        let off_balance = NewLine {
            account: Some(sym("8035")),
            ..line.clone()
        };
        assert!(
            ledger
                .save_line(&user(), made.id, None, &off_balance)
                .is_err()
        );
        ledger.save_line(&user(), made.id, None, &line).unwrap();
        assert!(matches!(
            ledger.validate_documents(&asking(), &[made.id]),
            Err(Error::Confirm(_))
        ));
        ledger.validate_documents(&user(), &[made.id]).unwrap();
        assert!(ledger.document_entries(made.id).unwrap().is_empty());
    }
    assert!(
        ledger.take_partner_balances(&user(), month).is_err(),
        "still validated"
    );
    ledger.reopen_opening(&user()).unwrap();
    for _ in 0..2 {
        assert_eq!(ledger.take_partner_balances(&asking(), month).unwrap(), 2);
        let lines: Vec<(String, String)> = ledger
            .opening()
            .unwrap()
            .into_iter()
            .map(|l| (l.account.to_string(), l.prior.credit.to_string()))
            .collect();
        let expected = [
            ("1012", "0.00"),
            ("401.00001", "1800.00"),
            ("401.00002", "200.00"),
        ];
        assert_eq!(lines, expected.map(|(a, b)| (a.to_owned(), b.to_owned())));
    }
    ledger.validate_opening(&user(), month).unwrap();
}

#[test]
fn another_company_hands_over_its_balances() {
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let old = company(&mut companies);
    let new = company(&mut companies);
    let mut ledger = companies.ledger(&old.code).unwrap();
    start(&mut ledger);
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "Furnizor");
    let header = DocumentHeader {
        direction: Direction::In,
        kind: String::new(),
        number: "F1".into(),
        partner: supplier.id,
        cash_vat: false,
        date: day("2026-03-01"),
        due: None,
        spv_id: String::new(),
        document_date: None,
        notes: String::new(),
        agent: None,
    };
    let made = ledger.save_document(&user(), None, &header).unwrap();
    let line = NewLine {
        name: "Marfa".into(),
        account: Some(sym("371")),
        quantity: "1".parse().unwrap(),
        price: "100".parse().unwrap(),
        ..NewLine::default()
    };
    ledger.save_line(&user(), made.id, None, &line).unwrap();
    ledger.validate_documents(&user(), &[made.id]).unwrap();
    drop(ledger);
    let january = "2027-01".parse().unwrap();
    assert!(
        companies
            .take_over(&asking(), &new.code, &old.code, january)
            .is_err()
    );
    companies
        .take_over(&user(), &new.code, &old.code, january)
        .unwrap();
    let taken = companies.ledger(&new.code).unwrap();
    assert_eq!(taken.start_month().unwrap(), Some(january));
    let open = taken.open_documents(Direction::In, 1).unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].unpaid, lei("121"));
    assert_eq!(open[0].account, Some(sym("401.00001")));
    assert!(
        taken
            .entries(day("2026-01-01"), day("2027-12-31"))
            .unwrap()
            .is_empty()
    );
    assert!(
        companies
            .take_over(&user(), &new.code, &old.code, january)
            .is_err()
    );
}

#[cfg(unix)]
#[test]
fn only_the_owner_reads_the_data_folder_and_the_archives() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().unwrap();
    let data = folder.path().join("data");
    std::fs::create_dir(&data).unwrap();
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut companies = Companies::open(&data).unwrap();
    let company = Company {
        name: "Exemplu SRL".into(),
        tax_code: "1235".into(),
        ..Company::default()
    };
    let code = companies.create(&user(), &company).unwrap().code;
    let mode =
        |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&data), 0o700);
    let second = folder.path().join("alt-loc");
    std::fs::create_dir(&second).unwrap();
    companies.backup(&code, Some(&second)).unwrap();
    let copies: Vec<_> = std::fs::read_dir(&second).unwrap().collect();
    assert_eq!(copies.len(), 1);
    assert_eq!(mode(&copies[0].as_ref().unwrap().path()), 0o600);
}

fn rows(ledger: &Ledger, document: i64) -> Vec<String> {
    ledger
        .document_entries(document)
        .unwrap()
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect()
}

fn all_open(ledger: &Ledger, invoice: i64) -> Vec<Taken> {
    ledger
        .open_note_lines(invoice, false)
        .unwrap()
        .iter()
        .map(|o| Taken {
            note_line: o.line.id,
            quantity: o.line.quantity,
        })
        .collect()
}

// "Modificare coduri" exists to join two records of the same partner. When both suppliers
// are ticked as applying cash VAT (Configurare: cash_vat_partner, primary key = partner),
// recode.rs:45 repoints the row of the old one onto the kept one and SQLite refuses.
// Program: Err(Database(UNIQUE constraint failed: cash_vat_partner.partner)), nothing is
// merged. Right: the merge succeeds and the kept supplier stays marked once.
#[test]
fn two_suppliers_marked_for_cash_vat_are_merged() {
    let mut ledger = books();
    let kept = common::partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR UNU", 0);
    let twin = common::partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR UNU BIS", 0);
    let options = TradeOptions {
        cash_vat: false,
        cash_vat_suppliers: vec![kept, twin],
    };
    ledger.save_trade_options(&user(), &options).unwrap();
    let merged = ledger.recode(&user(), Recoded::Supplier, "00002", "00001");
    println!("{merged:?}");
    assert!(merged.is_ok());
    assert_eq!(ledger.trade_options().unwrap().cash_vat_suppliers, [kept]);
}

// CHECKED AND RIGHT. Merging supplier 00002 into 00001: the invoice made afterwards from the
// note of 00002 reverses 408.00002, the account that the note booked, so both are empty.
#[test]
fn an_invoice_from_the_note_of_a_merged_supplier_reverses_the_note_account() {
    let mut ledger = books();
    let kept = common::partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR UNU", 0);
    let old = common::partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR DOI", 0);
    let mut note = header(Direction::In, "AV1", old, "2026-02-12");
    note.kind = "A".into();
    validated(&mut ledger, &note, &[line("1", "100", "371")]);
    assert_eq!(balance(&ledger, "408.00002"), "-121.00");
    ledger
        .recode(&user(), Recoded::Supplier, "00002", "00001")
        .unwrap();
    let invoice = draft(
        &mut ledger,
        &header(Direction::In, "FA1", kept, "2026-03-10"),
        &[],
    );
    let lines = all_open(&ledger, invoice);
    assert_eq!(lines.len(), 1, "the note follows the partner");
    ledger.take_from_notes(&user(), invoice, &lines).unwrap();
    ledger.validate_documents(&user(), &[invoice]).unwrap();
    println!("{:?}", rows(&ledger, invoice));
    let open: Vec<String> = ["408.00001", "408.00002"]
        .iter()
        .map(|a| {
            ledger
                .account(&sym(a))
                .map(|_| balance(&ledger, a))
                .unwrap_or_else(|_| "0.00".into())
        })
        .collect();
    assert_eq!(
        open,
        ["0.00", "0.00"],
        "balances of 408.00001 and 408.00002"
    );
}

/// Two items and two suppliers joined into one: every table with one row for each record
/// keeps that of the kept one, and the files and the history of the other move.
#[test]
fn merged_records_hand_over_their_keyed_rows_files_and_history() {
    let mut ledger = books();
    let article = |ledger: &mut Ledger, name: &str, item_type: &str| {
        let new = Item {
            name: name.into(),
            unit: "buc".into(),
            item_type: item_type.into(),
            ..Item::default()
        };
        ledger.save_item(&user(), None, &new).unwrap()
    };
    let kept = article(&mut ledger, "Sticla", "GR");
    let twin = article(&mut ledger, "Sticla dublata", "GR");
    let part = article(&mut ledger, "Dop", "02");
    let drink = article(&mut ledger, "Suc", "01");
    let packaging = |item: i64, volume: u32| SgrItem {
        item,
        volume: Some(volume),
        material: "glass".into(),
        ..SgrItem::default()
    };
    ledger
        .save_sgr_item(&user(), &packaging(kept.id, 500))
        .unwrap();
    ledger
        .save_sgr_item(&user(), &packaging(twin.id, 750))
        .unwrap();
    let linked = SgrItem {
        item: drink.id,
        packaging: Some(twin.id),
        ..SgrItem::default()
    };
    ledger.save_sgr_item(&user(), &linked).unwrap();
    for item in [kept.id, twin.id] {
        let line = RecipeLine {
            component: part.id,
            quantity: "1".parse().unwrap(),
        };
        ledger.save_recipe(&user(), item, &[line]).unwrap();
    }
    ledger
        .attach(&user(), "item", twin.id, "fisa.txt", b"date")
        .unwrap();

    ledger
        .recode(&user(), Recoded::Item, &twin.code, &kept.code)
        .unwrap();
    assert_eq!(ledger.attachments("item", kept.id).unwrap().len(), 1);
    let history = ledger.record_history("item", kept.id).unwrap();
    let old = format!("cod {}", twin.code);
    assert!(history.iter().any(|c| c.part == old && c.change == "add"));
    assert!(
        history
            .iter()
            .any(|c| c.part == old && c.change == "delete")
    );
    let drinks = ledger.sgr_items().unwrap();
    let drink = drinks.iter().find(|i| i.item == drink.id).unwrap();
    assert_eq!(drink.packaging, Some(kept.id));
    let bottle = drinks.iter().find(|i| i.item == kept.id).unwrap();
    assert_eq!(bottle.volume, Some(500));

    let kept = common::partner(&mut ledger, PartnerKind::Supplier, "UNU", 0);
    let twin = common::partner(&mut ledger, PartnerKind::Supplier, "DOI", 0);
    ledger
        .attach(&user(), "partner", twin, "contract.txt", b"date")
        .unwrap();
    ledger
        .recode(&user(), Recoded::Supplier, "00002", "00001")
        .unwrap();
    assert_eq!(ledger.attachments("partner", kept).unwrap().len(), 1);
    let history = ledger.record_history("partner", kept).unwrap();
    assert!(history.iter().any(|c| c.part == "cod 00002"));
    assert!(ledger.verify().unwrap().is_empty());
}

#[test]
fn a_report_of_activity_counts_the_operations_of_each_day() {
    let mut ledger = Ledger::in_memory().unwrap();
    let customer = Partner {
        name: "Client".into(),
        ..Partner::default()
    };
    let saved = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &customer)
        .unwrap();
    ledger
        .save_partner(&user(), PartnerKind::Customer, Some(saved.id), &saved)
        .unwrap();
    ledger
        .delete_partner(&user(), PartnerKind::Customer, saved.id)
        .unwrap();
    let own = LogFilter {
        user: Some(user().name),
        ..LogFilter::default()
    };
    let days = ledger.activity_days(&own).unwrap();
    let day = days.last().unwrap();
    assert!(
        day.added >= 1 && day.modified >= 1 && day.deleted == 1,
        "{day:?}"
    );
    assert!(day.first <= day.last && day.breaks == 0, "{day:?}");
    let removed = LogFilter {
        kind: Some("ștergere".into()),
        ..own
    };
    assert_eq!(ledger.operations(&removed, 100).unwrap().len(), 1);
    assert!(ledger.activity_days(&LogFilter::default()).is_err());
}

/// Seen in the reference program: what fell due before the alerts were switched on is not listed, and an
/// alert that was dealt with does not come back.
#[test]
fn an_invoice_alert_can_be_cleared_and_leaves_old_history_out() {
    let mut ledger = books();
    let client = Partner {
        name: "Client".into(),
        ..Partner::default()
    };
    let client = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &client)
        .unwrap()
        .id;
    let mut sale = |number: &str, date: &str| {
        let head = header(Direction::Out, number, client, date);
        validated(&mut ledger, &head, &[line("1", "100", "707")])
    };
    sale("1", "2026-01-10");
    let late = sale("2", "2026-02-10");
    let settings = AlertSettings {
        sales_due: true,
        ..AlertSettings::default()
    };
    ledger.save_alert_settings(&user(), &settings).unwrap();
    let listed = |ledger: &Ledger| {
        let alerts = ledger.alerts(day("2026-03-01")).unwrap();
        alerts.into_iter().filter_map(|a| a.document).count()
    };
    assert_eq!(listed(&ledger), 2);
    ledger.start_invoice_alerts(day("2026-02-01")).unwrap();
    assert_eq!(listed(&ledger), 1);
    // The day stays when the settings are saved again.
    ledger.start_invoice_alerts(day("2026-03-01")).unwrap();
    assert_eq!(listed(&ledger), 1);
    ledger.clear_alert(&user(), late).unwrap();
    assert_eq!(listed(&ledger), 0);
}

#[test]
fn modes_currency_ranges_and_ranges_made_from_the_documents() {
    let mut ledger = Ledger::in_memory().unwrap();
    start(&mut ledger);
    let customer = partner(&mut ledger, PartnerKind::Customer, "Client").id;
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "Furnizor").id;
    let header = |direction, partner, number: &str| DocumentHeader {
        direction,
        kind: String::new(),
        number: number.into(),
        partner,
        cash_vat: false,
        date: day("2026-02-01"),
        due: None,
        spv_id: String::new(),
        document_date: None,
        notes: String::new(),
        agent: None,
    };
    let foreign = |header| FxHeader {
        header,
        currency: "EUR".into(),
        rate: Some("5".parse().unwrap()),
        reception_rate: Some("5".parse().unwrap()),
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let range = |kind, first: &str, last: &str, mode: &str| NumberRange {
        id: 0,
        kind,
        year: 2026,
        first: first.into(),
        last: last.into(),
        user: "Toti".into(),
        mode: mode.into(),
        marked: true,
    };
    let propose = |ledger: &Ledger| {
        ledger
            .proposed_sale_number(&user(), "", day("2026-03-01"))
            .unwrap()
    };
    for number in ["9", "3"] {
        let sale = header(Direction::Out, customer, number);
        ledger.save_document(&user(), None, &sale).unwrap();
    }

    let last = range(NumberKind::Sale, "1", "99", LAST_ENTERED);
    let saved = ledger.save_number_range(&user(), None, &last).unwrap();
    assert_eq!(
        saved.user, "",
        "The reference program's \"Toti\" is every user"
    );
    assert_eq!(propose(&ledger), "4");
    let highest = range(NumberKind::Sale, "1", "99", HIGHEST);
    ledger
        .save_number_range(&user(), Some(saved.id), &highest)
        .unwrap();
    assert_eq!(propose(&ledger), "10");
    // After the last entered, but never a number twice.
    ledger
        .save_number_range(&user(), Some(saved.id), &last)
        .unwrap();
    let eight = header(Direction::Out, customer, "8");
    ledger.save_document(&user(), None, &eight).unwrap();
    assert_eq!(propose(&ledger), "10");

    // Documents in currency have ranges of their own.
    for own in [
        range(NumberKind::SaleCurrency, "V1", "V9", ""),
        range(NumberKind::PurchaseCurrency, "500", "599", ""),
    ] {
        ledger.save_number_range(&user(), None, &own).unwrap();
    }
    let sale = foreign(header(Direction::Out, customer, ""));
    let sold = ledger.save_fx_document(&user(), None, &sale).unwrap();
    assert_eq!(sold.header.number, "V1");
    let purchase = foreign(header(Direction::In, supplier, "F1"));
    let bought = ledger.save_fx_document(&user(), None, &purchase).unwrap();
    assert_eq!(bought.internal, Some(500));
    let in_lei = header(Direction::In, supplier, "F2");
    let bought = ledger.save_document(&user(), None, &in_lei).unwrap();
    assert_eq!(bought.internal, Some(1));

    for made in ledger.number_ranges().unwrap() {
        ledger.delete_number_range(&user(), made.id).unwrap();
    }
    assert_eq!(ledger.generate_number_ranges(&user(), 2025).unwrap(), 0);
    assert_eq!(ledger.generate_number_ranges(&user(), 2026).unwrap(), 4);
    let made: Vec<_> = ledger
        .number_ranges()
        .unwrap()
        .into_iter()
        .map(|r| (r.kind, r.first, r.mode))
        .collect();
    let row = |kind, first: &str, mode: &str| (kind, first.to_owned(), mode.to_owned());
    assert_eq!(
        made,
        [
            row(NumberKind::Purchase, "1", HIGHEST),
            row(NumberKind::PurchaseCurrency, "500", HIGHEST),
            row(NumberKind::Sale, "3", LAST_ENTERED),
            row(NumberKind::SaleCurrency, "V00001", LAST_ENTERED),
        ]
    );
}

#[test]
fn cleaning_removes_only_what_nothing_refers_to() {
    let mut ledger = Ledger::in_memory().unwrap();
    start(&mut ledger);
    let used = partner(&mut ledger, PartnerKind::Supplier, "Folosit");
    let idle = partner(&mut ledger, PartnerKind::Supplier, "Nefolosit");
    let head = header(Direction::In, "F1", used.id, "2026-01-10");
    validated(&mut ledger, &head, &[line("1", "100", "628")]);

    let removed = ledger.delete_unused(&user(), Recoded::Supplier).unwrap();
    assert_eq!(removed, 1);
    let left = ledger.partners(PartnerKind::Supplier).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, used.id);

    // The analytic of the partner that went is unused now; the chart of the law stays.
    let symbols = |ledger: &Ledger| -> Vec<String> {
        let accounts = ledger.accounts().unwrap();
        accounts.iter().map(|a| a.symbol.to_string()).collect()
    };
    let own = |partner: &Partner| partner.account.clone().unwrap().to_string();
    let before = symbols(&ledger);
    assert!(before.contains(&own(&idle)));
    ledger.delete_unused(&user(), Recoded::Account).unwrap();
    let after = symbols(&ledger);
    assert!(!after.contains(&own(&idle)));
    assert!(after.contains(&own(&used)));
    assert!(
        after.contains(&"691".to_owned()),
        "a synthetic account stays"
    );
    assert!(ledger.delete_unused(&user(), Recoded::Warehouse).is_err());
}

/// A code counts once. One that was used while the clock was a day ahead does not close the door
/// until that day.
#[test]
fn a_clock_that_was_ahead_does_not_block_the_codes_of_the_phone() {
    let folder = tempfile::tempdir().unwrap();
    let mut users = Users::open(folder.path()).unwrap();
    let admin = users.create_admin("hash").unwrap();
    let (now, day) = (59_000_000, 2880);
    users
        .set_second_step(&admin, b"secret", now - 10, &[])
        .unwrap();
    assert!(users.use_step(admin.id, now).unwrap());
    for used in [now, now - 1, now - 2] {
        assert!(!users.use_step(admin.id, used).unwrap(), "{used}");
    }
    assert!(users.use_step(admin.id, now + day).unwrap());
    assert!(
        users.use_step(admin.id, now + 1).unwrap(),
        "the clock is right again"
    );
    for used in [now + 1, now] {
        assert!(!users.use_step(admin.id, used).unwrap(), "{used}");
    }
}
