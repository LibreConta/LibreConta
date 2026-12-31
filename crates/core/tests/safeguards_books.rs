//! What keeps the computer, the books and the cash register safe: the page "Avansat" only
//! reads and ends, the forced repair loses nothing that was written, and a receipt is marked
//! only by its own answer. Every device is a folder inside the test.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::{books, customer, damage, day, header, lei, line, post, sym, user, validated};
use libreconta_core::Error;
use libreconta_core::cash_register::{FiscalSettings, Tender};
use libreconta_core::company::{Companies, Company};
use libreconta_core::document::Direction;
use libreconta_core::guard::{Restriction, restricted};
use libreconta_core::ledger::{Actor, Entry, Ledger, NewEntry};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::users::LogFilter;

fn company() -> Company {
    Company {
        code: "0001".into(),
        name: "VÂNZĂTOR SRL".into(),
        tax_code: "98765438".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. A 1".into(),
        ..Company::default()
    }
}

/// Books on the disk, as an installation has them.
fn installation(folder: &Path) -> (Companies, Company) {
    let mut companies = Companies::open(folder).unwrap();
    let company = companies.create(&user(), &company()).unwrap();
    let mut ledger = companies.ledger(&company.code).unwrap();
    ledger
        .validate_opening(&user(), "2026-03".parse().unwrap())
        .unwrap();
    (companies, company)
}

fn buyer(ledger: &mut Ledger) -> i64 {
    let partner = Partner {
        name: "CUMPĂRĂTOR SRL".into(),
        tax_code: "RO1243".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), PartnerKind::Customer, None, &partner)
        .unwrap()
        .id
}

fn sale(ledger: &mut Ledger, to: i64, number: &str, date: &str) -> i64 {
    let head = header(Direction::Out, number, to, date);
    validated(ledger, &head, &[line("1", "100", "707")])
}

/* The page "Avansat" */

fn peak_memory() -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM")).unwrap();
    let kilobytes: String = line.chars().filter(char::is_ascii_digit).collect();
    kilobytes.parse::<u64>().unwrap() * 1024
}

/// R4-6. One row may hold any number of values of up to a gigabyte each. Four of 150 MB
/// stand for the two thousand columns that SQLite allows.
#[test]
fn a_query_cannot_take_the_memory_of_the_computer() {
    let mut ledger = books();
    let before = peak_memory();
    let sql = "SELECT randomblob(150000000), randomblob(150000000), randomblob(150000000), \
               randomblob(150000000)";
    let _ = ledger.advanced_query(&user(), sql);
    let taken = peak_memory().saturating_sub(before) / 1024 / 1024;
    assert!(taken < 200, "one row of one query took {taken} MB");
}

/// R4-6. The limit of ten seconds is an interrupt, which one long function never looks at.
/// These sizes take about half a minute; ten times more takes an hour.
#[test]
fn a_query_ends_after_ten_seconds() {
    let mut ledger = books();
    let started = Instant::now();
    let sql = "SELECT instr(zeroblob(1600000), zeroblob(800000) || x'01')";
    let _ = ledger.advanced_query(&user(), sql);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(13), "the query ran {took:?}");
}

/// R4-7. The operation log keeps the text of the query, and with it the CNP that was looked
/// for. The log goes into every backup and outlives the employee.
#[test]
fn the_log_keeps_no_personal_number_of_a_query() {
    let mut ledger = books();
    let sql = "SELECT name FROM employee WHERE cnp = '1960101410019'";
    ledger.advanced_query(&user(), sql).unwrap();
    let log = ledger.operations(&LogFilter::default(), 10).unwrap();
    assert!(
        !log.iter().any(|l| l.detail.contains("1960101410019")),
        "{log:?}"
    );
}

/// Every attempt to write, to attach or to load through the page "Avansat".
#[test]
fn the_advanced_page_changes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let out = folder.path().join("scris.db");
    let mut ledger = books();
    post(&mut ledger, "2026-01-10", "C1", "628", "401", "10");
    let place = out.display();
    for sql in [
        "WITH x(a) AS (SELECT 1) INSERT INTO setting SELECT 'x', 'y' FROM x".to_owned(),
        "WITH x(a) AS (SELECT 1) UPDATE entry SET amount = 1 RETURNING id".to_owned(),
        "WITH x(a) AS (SELECT 1) DELETE FROM entry RETURNING id".to_owned(),
        "WITH x(a) AS (SELECT 1) REPLACE INTO setting SELECT 'x', 'y' FROM x".to_owned(),
        format!("SELECT 1; ATTACH '{place}' AS x"),
        format!("SELECT 1;\nVACUUM INTO '{place}'"),
        format!("SELECT writefile('{place}', 'x')"),
        "SELECT readfile('/etc/passwd')".to_owned(),
        "SELECT load_extension('/tmp/x.so')".to_owned(),
        "SELECT * FROM pragma_query_only(0)".to_owned(),
        "SELECT * FROM pragma_journal_mode('delete')".to_owned(),
        "SELECT * FROM pragma_writable_schema(1)".to_owned(),
        "SELECT * FROM pragma_user_version(7)".to_owned(),
        "SELECT * FROM pragma_wal_checkpoint".to_owned(),
        "SELECT fts3_tokenizer('simple', x'4141414141414141')".to_owned(),
        "SELECT\u{a0}1".to_owned(),
    ] {
        let said = ledger.advanced_query(&user(), &sql);
        assert!(said.is_err(), "{sql}: {said:?}");
    }
    // Only what stands before the zero is a command.
    let _ = ledger.advanced_query(&user(), "SELECT 1\0; DELETE FROM entry");
    assert!(!out.exists());
    assert_eq!(common::entries(&ledger).len(), 1);
    // An endless query ends, and the books work again.
    let endless = "WITH RECURSIVE x(a) AS (SELECT 1 UNION ALL SELECT a + 1 FROM x) \
                   SELECT count(*) FROM x";
    let started = Instant::now();
    assert!(ledger.advanced_query(&user(), endless).is_err());
    assert!(started.elapsed() < Duration::from_secs(12));
    post(&mut ledger, "2026-01-11", "C2", "628", "401", "10");
}

/* Receipts */

/// R4-8. Two companies of one cash register use the same folders. The number of the file is
/// only the number of the document and of the try, so the answer to the receipt of the first
/// company marks the sale of the second one as printed.
#[test]
fn an_answer_to_another_company_does_not_mark_a_receipt() {
    let folder = tempfile::tempdir().unwrap();
    let (commands, answers) = (folder.path().join("bonuri"), folder.path().join("raspuns"));
    fs::create_dir_all(&commands).unwrap();
    fs::create_dir_all(&answers).unwrap();
    let settings = FiscalSettings {
        command_folder: commands.display().to_string(),
        answer_folder: answers.display().to_string(),
        ..FiscalSettings::default()
    };
    let shop = |amount: &str| {
        let mut ledger = books();
        let to = customer(&mut ledger);
        let head = header(Direction::Out, "", to, "2026-01-10");
        let id = validated(&mut ledger, &head, &[line("1", amount, "707")]);
        ledger.save_fiscal_settings(&user(), &settings).unwrap();
        (ledger, id)
    };
    let (mut first, id) = shop("10");
    let sent = first.send_receipt(&user(), id, Tender::Cash).unwrap();
    // The interface program takes the command away and answers.
    fs::remove_file(commands.join(&sent.name)).unwrap();
    fs::write(answers.join(&sent.name), "BONOK=1\r\n17\r\n").unwrap();
    assert!(first.receipt_answer(&user(), id).unwrap().ok);

    let (mut second, id) = shop("999");
    second.send_receipt(&user(), id, Tender::Cash).unwrap();
    // Nothing was printed yet: the register is out of paper.
    let answer = second.receipt_answer(&user(), id).unwrap();
    assert!(
        !answer.found && !second.document_extra(id).unwrap().receipt_made,
        "the sale of 999 lei counts as printed: {answer:?}"
    );
}

/// R4-9. A link in the folder of the answers shows the content of a file of the program.
#[cfg(unix)]
#[test]
fn an_answer_is_not_read_through_a_link() {
    let folder = tempfile::tempdir().unwrap();
    let place = folder.path().display().to_string();
    let secret = folder.path().join("spv.json");
    fs::write(&secret, "{\n\"refresh_token\":\"un-secret\"}").unwrap();
    let mut ledger = books();
    let to = customer(&mut ledger);
    let head = header(Direction::Out, "", to, "2026-01-10");
    let id = validated(&mut ledger, &head, &[line("1", "10", "707")]);
    let answers = folder.path().join("raspuns");
    fs::create_dir_all(&answers).unwrap();
    let settings = FiscalSettings {
        command_folder: place,
        answer_folder: answers.display().to_string(),
        ..FiscalSettings::default()
    };
    ledger.save_fiscal_settings(&user(), &settings).unwrap();
    let sent = ledger.send_receipt(&user(), id, Tender::Cash).unwrap();
    std::os::unix::fs::symlink(&secret, answers.join(&sent.name)).unwrap();
    let shown = ledger
        .receipt_answer(&user(), id)
        .map_or_else(|e| e.to_string(), |a| a.error);
    assert!(!shown.contains("un-secret"), "{shown}");
}

/// A receipt whose file could not be written did not reach the register: the next try is
/// the first one again.
#[test]
fn a_receipt_that_could_not_be_written_is_not_kept_as_sent() {
    let folder = tempfile::tempdir().unwrap();
    let mut ledger = books();
    let to = customer(&mut ledger);
    let head = header(Direction::Out, "", to, "2026-01-10");
    let id = validated(&mut ledger, &head, &[line("1", "10", "707")]);
    let commands = folder.path().join("bonuri");
    fs::create_dir_all(&commands).unwrap();
    let settings = FiscalSettings {
        command_folder: commands.display().to_string(),
        ..FiscalSettings::default()
    };
    ledger.save_fiscal_settings(&user(), &settings).unwrap();
    // The folder is gone, as a share of the network can be.
    fs::remove_dir(&commands).unwrap();
    assert!(ledger.send_receipt(&user(), id, Tender::Cash).is_err());
    fs::create_dir_all(&commands).unwrap();
    let clerk = Actor {
        name: "CLERK".into(),
        admin: false,
        confirmed: false,
    };
    let sent = ledger.send_receipt(&clerk, id, Tender::Cash).unwrap();
    assert!(commands.join(&sent.name).is_file());
    let again = ledger.send_receipt(&clerk, id, Tender::Cash);
    assert!(matches!(again, Err(Error::Confirm(_))), "{again:?}");
}

/* Forced repair */

/// R4-10. The repair holds the list of the companies, but a request or a job that has its
/// books open already goes on writing. What it writes between the copy and the replacement
/// is gone, and the report does not say so.
#[test]
fn a_repair_loses_nothing_that_is_written_meanwhile() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let mut ledger = companies.ledger(&company.code).unwrap();
    for n in 0..3_000 {
        post(
            &mut ledger,
            "2026-03-10",
            &n.to_string(),
            "628",
            "401",
            "10",
        );
    }
    drop(ledger);
    damage(folder.path(), &company.code, "efactura_event");
    // Opened before, as by a request that runs.
    let mut open = companies.ledger(&company.code).unwrap();
    let stop = AtomicBool::new(false);
    let (written, report) = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut written = Vec::new();
            for n in 0.. {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let entry = NewEntry {
                    date: day("2026-03-11"),
                    document: format!("NOU{n}"),
                    debit: sym("628"),
                    credit: sym("401"),
                    amount: lei("1"),
                    explanation: String::new(),
                    kind: String::new(),
                };
                if open.post(&user(), &entry).is_ok() {
                    written.push(entry.document);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            written
        });
        std::thread::sleep(Duration::from_millis(50));
        let report = companies.force_repair(&user(), &company.code);
        stop.store(true, Ordering::SeqCst);
        (writer.join().unwrap(), report)
    });
    // A repair that is refused while others write loses nothing either.
    let kept: Vec<String> = companies
        .ledger(&company.code)
        .unwrap()
        .entries(day("2026-03-11"), day("2026-03-11"))
        .unwrap()
        .into_iter()
        .map(|e| e.document)
        .collect();
    let lost = written.iter().filter(|w| !kept.contains(w)).count();
    assert_eq!(
        lost,
        0,
        "{lost} of {} entries that were confirmed are gone; reported: {:?}",
        written.len(),
        report.map(|r| r.lost)
    );
}

/// The safety copy of a repair is for the owner alone, and lies in the folder of the archives.
#[cfg(unix)]
#[test]
fn the_copy_of_a_repair_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().unwrap();
    let data = folder.path().join("date");
    let (companies, company) = installation(&data);
    let report = companies.force_repair(&user(), &company.code).unwrap();
    let copy = data.join("salv_bd").join(&company.code).join(report.safety);
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&copy), 0o600);
    assert_eq!(mode(&data), 0o700);
    assert!(!data.join(&company.code).join("reparare.db").exists());
}

/// One row with a value of another type does not stop the repair: only that row is lost.
#[test]
fn a_row_with_a_wrong_type_does_not_stop_the_repair() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let mut ledger = companies.ledger(&company.code).unwrap();
    for n in ["C1", "C2", "C3"] {
        post(&mut ledger, "2026-03-10", n, "628", "401", "10");
    }
    drop(ledger);
    {
        let path = folder.path().join(&company.code).join("registre.db");
        let conn = rusqlite::Connection::open(path).unwrap();
        // As a damaged page can leave it: a text where a number must be.
        conn.execute_batch(
            "PRAGMA writable_schema = ON;
             UPDATE sqlite_schema SET sql = replace(sql, ') STRICT', ')')
                 WHERE type = 'table' AND name = 'entry';
             PRAGMA writable_schema = RESET;
             UPDATE entry SET amount = 'stricat' WHERE document = 'C2';",
        )
        .unwrap();
        conn.execute_batch(
            "PRAGMA writable_schema = ON;
             UPDATE sqlite_schema SET sql = sql || ' STRICT'
                 WHERE type = 'table' AND name = 'entry';
             PRAGMA writable_schema = RESET;",
        )
        .unwrap();
    }
    let report = companies.force_repair(&user(), &company.code).unwrap();
    assert!(report.rebuilt, "{report:?}");
    assert!(
        report.lost.iter().any(|l| l.starts_with("entry:")),
        "{report:?}"
    );
    let kept = common::entries(&companies.ledger(&company.code).unwrap());
    assert_eq!(kept.len(), 2, "{kept:?}");
}

/// The copy that a repair saves first holds also what is still in the journal beside the
/// books.
#[test]
fn the_copy_of_a_repair_holds_the_newest_data() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let mut ledger = companies.ledger(&company.code).unwrap();
    post(&mut ledger, "2026-03-10", "C1", "628", "401", "10");
    // Open books keep the newest writes in the journal: the repair waits for them.
    let refused = companies.force_repair(&user(), &company.code);
    assert!(matches!(refused, Err(Error::Refused(_))), "{refused:?}");
    drop(ledger);
    let report = companies.force_repair(&user(), &company.code).unwrap();
    let copy = folder
        .path()
        .join("salv_bd")
        .join(&company.code)
        .join(report.safety);
    let conn = rusqlite::Connection::open(copy).unwrap();
    let entries: i64 = conn
        .query_row("SELECT count(*) FROM entry", [], |r| r.get(0))
        .unwrap();
    assert_eq!(entries, 1);
}

/* What a user is kept from */

/// A clerk with the right to change entries, on every kind of generated entry: partners, VAT
/// and money stay, as do closed months and closed accounts.
#[test]
fn a_generated_entry_keeps_its_partner_vat_and_money() {
    let clerk = Actor {
        name: "CLERK".into(),
        admin: false,
        confirmed: true,
    };
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let id = sale(&mut ledger, to, "A1", "2026-03-12");
    ledger
        .pay(&user(), id, &common::payment("2026-03-13", "5311", "50"))
        .unwrap();
    let all = ledger
        .entries(day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    assert_eq!(all.len(), 3, "{all:?}");
    let as_new = |e: &Entry| NewEntry {
        date: e.date,
        document: e.document.clone(),
        debit: e.debit.clone(),
        credit: e.credit.clone(),
        amount: e.amount,
        explanation: e.explanation.clone(),
        kind: e.kind.clone(),
    };
    for entry in &all {
        for other in [
            "4111", "401", "4426", "4427", "4428", "4423", "5311", "5121", "5124", "542", "581",
            "419", "409",
        ] {
            for debit in [true, false] {
                let mut new = as_new(entry);
                let side = if debit {
                    &mut new.debit
                } else {
                    &mut new.credit
                };
                if side.as_str() == other {
                    continue;
                }
                *side = sym(other);
                if new.debit == new.credit {
                    continue;
                }
                assert!(
                    ledger.update_entry(&clerk, entry.id, &new).is_err(),
                    "{entry:?} became {new:?}"
                );
            }
        }
        let mut more = as_new(entry);
        more.amount = lei("1");
        assert!(ledger.update_entry(&clerk, entry.id, &more).is_err());
        let mut later = as_new(entry);
        later.date = day("2026-04-01");
        assert!(ledger.update_entry(&clerk, entry.id, &later).is_err());
    }
    // The text of a line on an account that is closed to the user.
    let money = all.iter().find(|e| e.debit == sym("5311")).unwrap();
    let mut text = as_new(money);
    text.explanation = "altceva".into();
    let closed = Restriction {
        user: "CLERK".into(),
        accounts: vec!["5311".into()],
        ..Restriction::default()
    };
    ledger.restrict(&closed).unwrap();
    assert!(matches!(
        ledger.update_entry(&clerk, money.id, &text),
        Err(Error::Forbidden(_))
    ));
}

/// A closed month takes no change of a generated entry from who is not an Admin.
#[test]
fn a_generated_entry_of_a_closed_month_stays() {
    let clerk = Actor {
        name: "CLERK".into(),
        admin: false,
        confirmed: true,
    };
    let mut ledger = books();
    let to = buyer(&mut ledger);
    sale(&mut ledger, to, "A1", "2026-01-12");
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
    for entry in ledger
        .entries(day("2026-01-01"), day("2026-01-31"))
        .unwrap()
    {
        let new = NewEntry {
            date: entry.date,
            document: entry.document.clone(),
            debit: entry.debit.clone(),
            credit: entry.credit.clone(),
            amount: entry.amount,
            explanation: "altceva".into(),
            kind: entry.kind.clone(),
        };
        assert!(
            ledger.update_entry(&clerk, entry.id, &new).is_err(),
            "{entry:?}"
        );
    }
}

/// What the restriction of a user keeps closed is also closed to the opening in a currency.
#[test]
fn a_closed_account_gets_no_opening_in_currency() {
    use libreconta_core::account::Sides;
    use libreconta_core::opening_currency::OpeningCurrency;
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let company = companies.create(&user(), &company()).unwrap();
    let line = OpeningCurrency {
        account: sym("5124"),
        currency: "EUR".into(),
        initial: Sides::debit(lei("5")),
        prior: Sides::debit(lei("5")),
    };
    let closed = Restriction {
        user: "CLERK".into(),
        accounts: vec!["5124".into()],
        ..Restriction::default()
    };
    let refused = restricted(Some(closed), || {
        companies
            .ledger(&company.code)
            .unwrap()
            .set_opening_currency(&user(), &line)
    });
    assert!(matches!(refused, Err(Error::Forbidden(_))), "{refused:?}");
}

/// An assistant writes drafts. The tables themselves refuse what counts at once, so that a new
/// way to book something is closed to it too.
#[test]
fn who_writes_only_drafts_books_nothing() {
    use libreconta_core::treasury::NewPayment;
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let sold = sale(&mut ledger, to, "A1", "2026-01-12");
    post(&mut ledger, "2026-01-12", "NC1", "628", "401", "5");
    let all = |ledger: &Ledger| {
        ledger
            .entries(day("2026-01-01"), day("2026-12-31"))
            .unwrap()
    };
    let before = all(&ledger);
    let only = Restriction {
        user: "CLAUDE".into(),
        drafts_only: true,
        ..Restriction::default()
    };
    ledger.restrict(&only).unwrap();
    // A draft with its line, and a new partner.
    let supplier = Partner {
        name: "Partener Nou SRL".into(),
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &supplier)
        .unwrap();
    let head = header(Direction::Out, "A2", to, "2026-01-13");
    let draft = ledger.save_document(&user(), None, &head).unwrap().id;
    ledger
        .save_line(&user(), draft, None, &line("1", "100", "704"))
        .unwrap();

    let id = before.iter().find(|e| e.document == "NC1").unwrap().id;
    let mut entry = NewEntry {
        date: day("2026-01-12"),
        document: "NC1".into(),
        debit: sym("628"),
        credit: sym("401"),
        amount: lei("5"),
        explanation: String::new(),
        kind: String::new(),
    };
    let money: NewPayment = common::payment("2026-01-14", "5121", "10");
    let refused = [
        ("post", ledger.post(&user(), &entry).map(drop)),
        (
            "delete an entry",
            ledger.delete_entry(&user(), id).map(drop),
        ),
        ("pay", ledger.pay(&user(), sold, &money).map(drop)),
        (
            "validate",
            ledger.validate_documents(&user(), &[draft]).map(drop),
        ),
        (
            "devalidate",
            ledger.devalidate_document(&user(), sold, true).map(drop),
        ),
        (
            "opening",
            ledger
                .set_opening_fx(&user(), &sym("5124"), "EUR", lei("5"))
                .map(drop),
        ),
        ("change an entry", {
            entry.amount = lei("6");
            ledger.update_entry(&user(), id, &entry).map(drop)
        }),
    ];
    for (what, answer) in refused {
        let said = answer.unwrap_err().to_string();
        assert!(
            said.contains("fără aprobarea unei persoane"),
            "{what}: {said}"
        );
    }
    assert_eq!(all(&ledger), before);
    assert!(!ledger.document(draft).unwrap().validated);
    assert!(ledger.document(sold).unwrap().validated);
}
