//! What must hold around ANAF, repair, restore and the page "Avansat", after the second look at
//! the safeguards. Every service is a stand-in inside the test: nothing leaves this computer.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{books, day, header, lei, line, post, sym, user, validated};
use libreconta_core::company::{Companies, Company};
use libreconta_core::document::{Direction, DocumentHeader};
use libreconta_core::import::{ImportKind, ImportOptions};
use libreconta_core::import_file::read;
use libreconta_core::ledger::{Actor, Ledger, NewEntry};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::spv::{Http, OAUTH, Request, Response, SpvStore};
use libreconta_core::users::LogFilter;
use libreconta_core::{Error, Result};

const NOW: i64 = 1_800_000_000;
/// The access token is about to end, so the first request renews it.
const LATE: i64 = NOW + 89 * 86_400;
/// Books with a lock on them are waited for 5 seconds (`Ledger::connect`); a busy disk alone can take
/// more than one.
const LOCKED: Duration = Duration::from_secs(4);

/* Stand-ins */

fn answer(body: impl Into<Vec<u8>>) -> Result<Response> {
    Ok(Response {
        status: 200,
        body: body.into(),
    })
}

/// ANAF that answers every service. The connection goes off while request number `off` is on
/// its way.
struct Anaf {
    requests: AtomicUsize,
    uploads: AtomicUsize,
    off: usize,
    place: PathBuf,
}

impl Anaf {
    fn new() -> Self {
        Anaf {
            requests: AtomicUsize::new(0),
            uploads: AtomicUsize::new(0),
            off: 0,
            place: PathBuf::new(),
        }
    }

    fn off_at(off: usize, place: &Path) -> Self {
        Anaf {
            off,
            place: place.to_owned(),
            ..Anaf::new()
        }
    }

    fn uploads(&self) -> usize {
        self.uploads.load(Ordering::SeqCst)
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

impl Http for Anaf {
    fn send(&self, request: Request) -> Result<Response> {
        if self.requests.fetch_add(1, Ordering::SeqCst) + 1 == self.off {
            SpvStore::new(&self.place)
                .switch(&user(), &company(), false)
                .unwrap();
        }
        let url = request.url.as_str();
        if url == format!("{OAUTH}/token") {
            return answer(r#"{"access_token":"a","refresh_token":"r","expires_in":7776000}"#);
        }
        if url.contains("/validare/") {
            return answer(r#"{"stare":"ok"}"#);
        }
        if url.contains("/stareMesaj") {
            return answer(r#"<header stare="nok" id_descarcare="77"/>"#);
        }
        if url.contains("/listaMesaje") {
            let message = |id: u32| {
                format!(
                    r#"{{"id":"{id}","id_solicitare":"9{id}","tip":"FACTURA PRIMITA",
                        "data_creare":"202603130000","detalii":""}}"#
                )
            };
            return answer(format!(r#"{{"mesaje":[{},{}]}}"#, message(1), message(2)));
        }
        if url.contains("/descarcare") {
            return answer(r#"{"eroare":"nu există"}"#);
        }
        assert!(url.contains("/upload"), "{url}");
        let number = 5_001 + self.uploads.fetch_add(1, Ordering::SeqCst);
        answer(format!(
            "<header ExecutionStatus=\"0\" index_incarcare=\"{number}\"/>"
        ))
    }
}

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

fn connected(folder: &Path, company: &Company) -> SpvStore {
    let store = SpvStore::new(folder);
    store.switch(&user(), company, true).unwrap();
    store
        .set_application(&user(), "client-1", "secret-1", "https://exemplu.ro/anaf")
        .unwrap();
    store
        .authorization_url(&user(), company, "stare", NOW)
        .unwrap();
    let returned = "https://exemplu.ro/anaf?code=cod&state=stare";
    store
        .connect(&user(), company, returned, &Anaf::new(), NOW)
        .unwrap();
    store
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

fn turn_on(ledger: &mut Ledger) {
    let mut settings = ledger.efactura_settings().unwrap();
    settings.auto_send = true;
    ledger.save_efactura_settings(&user(), &settings).unwrap();
}

fn run(ledger: &mut Ledger, store: &SpvStore, anaf: &Anaf, date: &str) {
    ledger
        .efactura_auto_send(&company(), store, anaf, day(date), NOW)
        .unwrap()
        .expect("the run of the day");
}

/// Somebody with all rights who has answered no question.
fn clerk() -> Actor {
    Actor {
        name: "CLERK".into(),
        admin: false,
        confirmed: false,
    }
}

fn clerk_without_admin() -> Actor {
    Actor {
        admin: false,
        ..user()
    }
}

/// The question or the refusal names ANAF, so that the person knows what is at stake.
fn names_anaf(error: &Error) -> bool {
    error.to_string().contains("ANAF") || error.to_string().contains("SPV")
}

fn installation(folder: &Path) -> (Companies, Company) {
    let mut companies = Companies::open(folder).unwrap();
    let company = companies.create(&user(), &company()).unwrap();
    let mut ledger = companies.ledger(&company.code).unwrap();
    ledger
        .validate_opening(&user(), "2026-03".parse().unwrap())
        .unwrap();
    (companies, company)
}

/// Overwrites the first page of a table, as a bad sector does.
fn damage(folder: &Path, code: &str, table: &str) {
    let path = folder.join(code).join("registre.db");
    let (page, size): (usize, usize) = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        let page: i64 = conn
            .query_row(
                "SELECT rootpage FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        let size: i64 = conn
            .query_row("PRAGMA page_size", [], |r| r.get(0))
            .unwrap();
        (page.try_into().unwrap(), size.try_into().unwrap())
    };
    let mut bytes = fs::read(&path).unwrap();
    bytes[(page - 1) * size..page * size].fill(0x5a);
    fs::write(&path, &bytes).unwrap();
}

/* An invoice that ANAF has and that has no file here */

/// A sale of the books that another program has sent: it has the index of SPV and no file.
fn sent_elsewhere(ledger: &mut Ledger, to: i64) -> i64 {
    let head = DocumentHeader {
        spv_id: "4999".into(),
        ..header(Direction::Out, "A1", to, "2026-03-12")
    };
    validated(ledger, &head, &[line("1", "100", "707")])
}

/// The deletion looks only at the file. The index of the document says as well that ANAF
/// has the invoice; typed again, it goes a second time by itself.
#[test]
fn a_sale_with_an_index_is_not_deleted_without_a_word() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new();
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let id = sent_elsewhere(&mut ledger, to);
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2026-03-13");
    assert_eq!(anaf.uploads(), 0, "the job sent an invoice with an index");
    let sure = Actor {
        confirmed: true,
        ..clerk()
    };
    ledger.devalidate_document(&sure, id, false).unwrap();
    if let Err(error) = ledger.delete_document(&clerk(), id) {
        assert!(names_anaf(&error), "{error}");
        return;
    }
    sale(&mut ledger, to, "A1", "2026-03-12");
    run(&mut ledger, &store, &anaf, "2026-03-14");
    assert_eq!(anaf.uploads(), 0, "A1, which ANAF has, was sent again");
}

/// The list of e-Facturi shows such a sale as not sent. "Accept" sends it.
#[test]
fn a_person_is_asked_before_a_sale_with_an_index_goes_again() {
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let id = sent_elsewhere(&mut ledger, to);
    let questions = ledger.efactura_questions(&[id]).unwrap();
    assert!(!questions.is_empty(), "nothing is asked");
    let made = ledger.efactura_generate(&clerk(), &company(), id);
    assert!(matches!(made, Err(Error::Confirm(_))), "{made:?}");
}

/// The same after a forced repair that lost the list of the files.
#[test]
fn a_person_is_asked_after_a_repair_that_lost_the_files() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let store = connected(folder.path(), &company);
    let anaf = Anaf::new();
    let mut ledger = companies.ledger(&company.code).unwrap();
    let to = buyer(&mut ledger);
    let id = sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2026-03-13");
    assert_eq!(anaf.uploads(), 1);
    drop(ledger);
    damage(folder.path(), &company.code, "efactura_file");
    companies.force_repair(&user(), &company.code).unwrap();
    let ledger = companies.ledger(&company.code).unwrap();
    assert!(ledger.efactura_files().unwrap().is_empty());
    assert_eq!(ledger.document(id).unwrap().header.spv_id, "5001");
    let questions = ledger.efactura_questions(&[id]).unwrap();
    assert!(
        !questions.is_empty(),
        "A1 goes to ANAF twice without a word"
    );
}

/* The number of an invoice that ANAF has */

/// The number A1 is sent, then `change` alters that invoice, then somebody types A1 again.
fn number_goes_once(change: impl Fn(&mut DocumentHeader)) {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new();
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let id = sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2026-03-13");
    assert_eq!(anaf.uploads(), 1);
    // `user` answers every question with yes.
    ledger.devalidate_document(&user(), id, false).unwrap();
    let mut head = ledger.document(id).unwrap().header;
    change(&mut head);
    // A refusal is fine as well: then A1 stays the number of this one.
    if ledger.save_document(&user(), Some(id), &head).is_err() {
        ledger.validate_documents(&user(), &[id]).unwrap();
    }
    sale(&mut ledger, to, "A1", "2026-03-12");
    run(&mut ledger, &store, &anaf, "2026-03-14");
    let again = ledger.efactura_auto_reports().unwrap().remove(0);
    assert_eq!(anaf.uploads(), 1, "A1 went to ANAF twice");
    // Not in silence: the report names it.
    assert!(again.failed.iter().any(|(n, _)| n == "A1"), "{again:?}");
}

#[test]
fn the_number_of_a_renumbered_invoice_is_not_sent_again() {
    number_goes_once(|head| head.number = "A2".into());
}

/// Another type has its own series, so the question about a used number does not come.
#[test]
fn the_number_of_an_invoice_with_another_type_is_not_sent_again() {
    number_goes_once(|head| head.kind = "B".into());
}

/// Another year.
#[test]
fn the_number_of_an_invoice_of_another_date_is_not_sent_again() {
    number_goes_once(|head| head.date = day("2026-01-12"));
}

/// The question about a used number does not say that ANAF has that invoice.
#[test]
fn one_yes_to_a_used_number_does_not_send_it_again() {
    number_goes_once(|_| {});
}

/// The person who devalidates learns that ANAF keeps the invoice.
#[test]
fn the_devalidation_of_a_sent_invoice_says_that_anaf_has_it() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let id = sale(&mut ledger, to, "A1", "2026-03-12");
    let other = sale(&mut ledger, to, "A2", "2026-02-12");
    turn_on(&mut ledger);
    run(&mut ledger, &store, &Anaf::new(), "2026-03-13");
    // One that was never sent needs no question.
    ledger.devalidate_document(&clerk(), other, false).unwrap();
    let asked = ledger.devalidate_document(&clerk(), id, false);
    assert!(
        matches!(&asked, Err(error @ Error::Confirm(_)) if names_anaf(error)),
        "{asked:?}"
    );
    ledger.devalidate_document(&user(), id, false).unwrap();
}

/// What ANAF has rejected is not there: after a new file it can still be corrected, and
/// deleted when a person says so.
#[test]
fn a_rejected_invoice_can_be_corrected_and_deleted() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let id = sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    run(&mut ledger, &store, &Anaf::new(), "2026-03-13");
    let mut head = ledger.document(id).unwrap().header;
    head.date = day("2026-03-11");
    let file = ledger.efactura_files().unwrap()[0].id;
    let change = |ledger: &mut Ledger| {
        ledger.devalidate_document(&user(), id, false).unwrap();
        let changed = ledger.save_document(&user(), Some(id), &head).is_ok();
        let deleted = ledger.delete_document(&user(), id).is_ok();
        (changed, deleted)
    };
    // Sent, and sent with a file that was made again: ANAF has it.
    assert_eq!(change(&mut ledger), (false, false));
    ledger.validate_documents(&user(), &[id]).unwrap();
    ledger.efactura_generate(&user(), &company(), id).unwrap();
    assert_eq!(change(&mut ledger), (false, false));
    ledger.validate_documents(&user(), &[id]).unwrap();
    // Rejected, and then with a new file.
    ledger
        .efactura_state(&user(), file, "rejected", "5001", "BR-01")
        .unwrap();
    ledger.efactura_generate(&user(), &company(), id).unwrap();
    assert_eq!(change(&mut ledger), (true, true));
}

/* The sales of another program */

const IMPORTED: &str = "<Facturi><Factura><Antet>
  <FurnizorNume>VÂNZĂTOR SRL</FurnizorNume><FurnizorCIF>98765438</FurnizorCIF>
  <ClientNume>CUMPĂRĂTOR SRL</ClientNume><ClientCIF>RO1243</ClientCIF>
  <ClientJudet>CJ</ClientJudet><ClientLocalitate>Cluj-Napoca</ClientLocalitate>
  <ClientAdresa>Str. B 2</ClientAdresa>
  <FacturaNumar>EXT1</FacturaNumar><FacturaData>12.03.2026</FacturaData>
 </Antet><Detalii><Continut>
  <Linie><LinieNrCrt>1</LinieNrCrt><Descriere>Montaj</Descriere><UM>BUC</UM>
   <Cantitate>1</Cantitate><Pret>100</Pret><Valoare>100</Valoare><ProcTVA>21</ProcTVA>
   <TVA>21</TVA><Cont>704</Cont></Linie>
 </Continut></Detalii></Factura></Facturi>";

/// A sale that another program has issued, and may have sent, comes by "Import date"
/// without an index. Nobody has decided that this program sends it.
#[test]
fn a_sale_imported_from_another_program_waits_for_a_person() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new();
    let mut ledger = books();
    turn_on(&mut ledger);
    let data = read("f.xml", IMPORTED.as_bytes()).unwrap();
    let options = ImportOptions {
        company_tax_code: "98765438".into(),
        ..ImportOptions::default()
    };
    let report = ledger
        .import(&user(), ImportKind::Invoices, "f.xml", &data, &options)
        .unwrap();
    ledger
        .validate_import(&user(), report.batch.expect("the invoice is taken"))
        .unwrap();
    run(&mut ledger, &store, &anaf, "2026-03-13");
    let day = ledger.efactura_auto_reports().unwrap().remove(0);
    assert_eq!(anaf.uploads(), 0, "EXT1 went out by itself: {day:?}");
    assert!(
        day.failed.iter().any(|(number, _)| number == "EXT1"),
        "{day:?}"
    );

    // An Admin can decide that they go too.
    let mut settings = ledger.efactura_settings().unwrap();
    settings.auto_imported = true;
    assert!(matches!(
        ledger.save_efactura_settings(&clerk_without_admin(), &settings),
        Err(Error::AdminOnly)
    ));
    ledger.save_efactura_settings(&user(), &settings).unwrap();
    run(&mut ledger, &store, &anaf, "2026-03-14");
    assert_eq!(anaf.uploads(), 1);
}

/* An archive while somebody writes */

/// Books with some entries, and what `work` does while another connection writes in them, for
/// `most` at the longest. Gives the numbers of the entries that were confirmed meanwhile.
fn while_somebody_writes<T>(
    companies: &Companies,
    code: &str,
    most: Duration,
    work: impl FnOnce() -> T,
) -> (Vec<String>, T) {
    let mut open = companies.ledger(code).unwrap();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let started = Instant::now();
            let mut written = Vec::new();
            for n in 0.. {
                if stop.load(Ordering::SeqCst) || started.elapsed() > most {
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
        let done = work();
        stop.store(true, Ordering::SeqCst);
        (writer.join().unwrap(), done)
    })
}

/// The archive is made in steps, and each write of another connection makes it start
/// again. An import of many invoices writes once for each. The server holds the list of the
/// companies while it makes an archive, so everybody waits.
#[test]
fn a_backup_ends_while_somebody_writes() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let most = Duration::from_secs(20);
    let (written, took) = while_somebody_writes(&companies, &company.code, most, || {
        let started = Instant::now();
        companies.backup(&company.code, None).unwrap();
        started.elapsed()
    });
    assert!(
        took < Duration::from_secs(8),
        "the backup took {took:?}, as long as the {} writes beside it",
        written.len()
    );
}

/// What was confirmed to a user is in the
/// books, or in the safety copy of what they were before.
#[test]
fn a_restore_loses_nothing_that_is_written_meanwhile() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let archive = companies.backup(&company.code, None).unwrap();
    let path = |name: &str| companies.archive_path(&company.code, name).unwrap();
    let kept = || -> Vec<String> {
        let ledger = companies.ledger(&company.code).unwrap();
        let entries = ledger.entries(day("2026-03-11"), day("2026-03-11"));
        entries.unwrap().into_iter().map(|e| e.document).collect()
    };
    let most = Duration::from_secs(20);
    let (written, safety) = while_somebody_writes(&companies, &company.code, most, || {
        companies.restore(&user(), &company.code, &path(&archive.name))
    });
    // A restore that is refused while others write loses nothing either.
    let mut found = kept();
    if let Ok(safety) = safety {
        let copy = path(&safety.name);
        companies.restore(&user(), &company.code, &copy).unwrap();
        found.extend(kept());
    }
    let lost = written.iter().filter(|w| !found.contains(w)).count();
    assert_eq!(
        lost,
        0,
        "{lost} of {} confirmed entries are gone",
        written.len()
    );
}

/* The page "Avansat" */

/// An interrupt is looked at only between the rows and at the jumps of a query. One row
/// with many of the longest calls has none. A third of what fits in a command is enough here;
/// all of it takes a minute and a half, and with `LIKE` more than four.
#[test]
fn a_row_of_many_long_functions_ends_after_ten_seconds() {
    let mut ledger = books();
    let calls = vec!["instr(a,b)"; 300].join("+");
    let sql = format!(
        "WITH t(a) AS MATERIALIZED (SELECT zeroblob(99900)), \
         u(b) AS MATERIALIZED (SELECT zeroblob(50000)||x'01') SELECT {calls} FROM t,u"
    );
    let started = Instant::now();
    let _ = ledger.advanced_query(&user(), &sql);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(13), "the query ran {took:?}");
}

/* Attacks that were withstood */

/// At whatever request the connection goes off, that request is the last one: the
/// renewal of the access, the check, the upload, the states, the list, the downloads.
#[test]
fn off_at_any_request_is_the_last_request() {
    let sending = |off: usize| {
        let folder = tempfile::tempdir().unwrap();
        let store = connected(folder.path(), &company());
        let anaf = Anaf::off_at(off, folder.path());
        let mut ledger = books();
        let to = buyer(&mut ledger);
        for number in ["A1", "A2", "A3"] {
            sale(&mut ledger, to, number, "2026-03-12");
        }
        let mut settings = ledger.efactura_settings().unwrap();
        settings.online_validation = true;
        ledger.save_efactura_settings(&user(), &settings).unwrap();
        turn_on(&mut ledger);
        ledger
            .efactura_auto_send(&company(), &store, &anaf, day("2026-03-13"), LATE)
            .unwrap();
        // What did not leave can still go when a person turns the connection on again.
        let unsure = ledger
            .efactura_files()
            .unwrap()
            .iter()
            .filter(|f| f.state == "generated" && f.message.contains("nesigură"))
            .count();
        assert_eq!(unsure, 0, "off at {off}");
        anaf.requests()
    };
    let fetching = |off: usize| {
        let folder = tempfile::tempdir().unwrap();
        let store = connected(folder.path(), &company());
        let mut ledger = books();
        let to = buyer(&mut ledger);
        for number in ["A1", "A2"] {
            sale(&mut ledger, to, number, "2026-03-12");
        }
        turn_on(&mut ledger);
        run(&mut ledger, &store, &Anaf::new(), "2026-03-13");
        let anaf = Anaf::off_at(off, folder.path());
        if let Ok(mut client) = store.client(&company(), &anaf, LATE) {
            let _ = ledger.spv_sync(&user(), &company(), &mut client);
        }
        anaf.requests()
    };
    for (what, whole) in [("sending", sending(0)), ("fetching", fetching(0))] {
        assert!(whole >= 7, "{what}: {whole}");
        for off in 1..=whole {
            let made = if what == "sending" {
                sending(off)
            } else {
                fetching(off)
            };
            assert_eq!(made, off, "{what}, off at {off} of {whole}");
        }
    }
}

/// Every way in which the repair ends: only the indexes, or new books; and the stand of
/// another company stays.
#[test]
fn every_repair_turns_the_sending_off_for_its_company_alone() {
    for table in ["", "efactura_event", "setting", "efactura_auto_run"] {
        let folder = tempfile::tempdir().unwrap();
        let (mut companies, company) = installation(folder.path());
        let other = companies
            .create(
                &user(),
                &Company {
                    tax_code: "1243".into(),
                    ..self::company()
                },
            )
            .unwrap();
        let store = connected(folder.path(), &company);
        store.switch(&user(), &other, true).unwrap();
        let mut ledger = companies.ledger(&company.code).unwrap();
        let to = buyer(&mut ledger);
        sale(&mut ledger, to, "A1", "2026-03-12");
        turn_on(&mut ledger);
        drop(ledger);
        turn_on(&mut companies.ledger(&other.code).unwrap());
        if !table.is_empty() {
            damage(folder.path(), &company.code, table);
        }
        let report = companies.force_repair(&user(), &company.code).unwrap();
        assert_eq!(report.rebuilt, !table.is_empty(), "{table}: {report:?}");
        // A restart of the program opens everything again.
        drop(companies);
        let companies = Companies::open(folder.path()).unwrap();
        let store = SpvStore::new(folder.path());
        let anaf = Anaf::new();
        for date in ["2026-03-13", "2026-03-14"] {
            let mut ledger = companies.ledger(&company.code).unwrap();
            let ran = ledger
                .efactura_auto_send(&company, &store, &anaf, day(date), NOW)
                .unwrap();
            assert!(ran.is_none(), "{table}: {ran:?}");
        }
        assert_eq!(anaf.requests(), 0);
        let others = companies.ledger(&other.code).unwrap();
        assert!(others.efactura_settings().unwrap().auto_send);
    }
}

/// A copy and a storno are invoices of their own: they have no index, no file and
/// another number, and are not sent as the first one.
#[test]
fn a_copy_and_a_storno_have_their_own_number() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new();
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let id = sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2026-03-13");
    let today = day("2026-03-13");
    for made in [
        ledger.duplicate_document(&user(), id, today).unwrap(),
        ledger.storno_document(&user(), id, today).unwrap(),
    ] {
        assert_ne!(made.header.number, "A1");
        assert_eq!(made.header.spv_id, "");
        assert!(!made.validated);
    }
    run(&mut ledger, &store, &anaf, "2026-03-14");
    assert_eq!(anaf.uploads(), 1, "drafts stay here");
}

/// A sent invoice that is devalidated, changed and validated again under its number does
/// not go again by itself, and it is still not deleted.
#[test]
fn a_changed_invoice_is_not_sent_again_by_itself() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new();
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let id = sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2026-03-13");
    ledger.devalidate_document(&user(), id, false).unwrap();
    assert!(ledger.delete_document(&user(), id).is_err());
    let mut more = line("1", "50", "707");
    more.name = "Altceva".into();
    ledger.save_line(&user(), id, None, &more).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    run(&mut ledger, &store, &anaf, "2026-03-14");
    assert_eq!(anaf.uploads(), 1);
}

/// An archive from before the sending: nothing goes by itself, and the Admin who turns
/// the sending on again is told what can happen.
#[test]
fn an_archive_from_before_the_sending_sends_nothing_by_itself() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let store = connected(folder.path(), &company);
    let anaf = Anaf::new();
    let mut ledger = companies.ledger(&company.code).unwrap();
    let to = buyer(&mut ledger);
    sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    let archive = companies.backup(&company.code, None).unwrap();
    run(&mut ledger, &store, &anaf, "2026-03-13");
    drop(ledger);
    let path = companies
        .archive_path(&company.code, &archive.name)
        .unwrap();
    companies.restore(&user(), &company.code, &path).unwrap();
    let mut ledger = companies.ledger(&company.code).unwrap();
    let ran = ledger
        .efactura_auto_send(&company, &store, &anaf, day("2026-03-14"), NOW)
        .unwrap();
    assert!(ran.is_none());
    assert_eq!(anaf.uploads(), 1);
    let mut settings = ledger.efactura_settings().unwrap();
    settings.auto_send = true;
    let admin = Actor {
        admin: true,
        ..clerk()
    };
    let asked = ledger.save_efactura_settings(&admin, &settings);
    assert!(
        matches!(&asked, Err(Error::Confirm(q)) if q.contains("a doua oară")),
        "{asked:?}"
    );
}

/// Whatever stops the repair, the books work at once afterwards: they are in use, the
/// file cannot be read, or its version is another one.
#[test]
fn no_lock_stays_after_a_repair_that_failed() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let books = folder.path().join(&company.code).join("registre.db");
    let mut open = companies.ledger(&company.code).unwrap();
    let refused = companies.force_repair(&user(), &company.code);
    assert!(refused.is_err(), "{refused:?}");
    let works = |ledger: &mut Ledger, number: &str| {
        let started = Instant::now();
        post(ledger, "2026-03-10", number, "628", "401", "1");
        assert!(started.elapsed() < LOCKED, "a lock stayed");
    };
    works(&mut open, "A");
    works(&mut companies.ledger(&company.code).unwrap(), "B");
    drop(open);

    // Damaged, and of another version: the repair gives up in the middle.
    damage(folder.path(), &company.code, "efactura_event");
    let whole = fs::read(&books).unwrap();
    let mut other = whole.clone();
    other[60..64].copy_from_slice(&7u32.to_be_bytes());
    fs::write(&books, &other).unwrap();
    assert!(companies.force_repair(&user(), &company.code).is_err());
    let mut broken = whole.clone();
    broken[..100].fill(0);
    fs::write(&books, &broken).unwrap();
    assert!(companies.force_repair(&user(), &company.code).is_err());
    fs::write(&books, &whole).unwrap();
    let report = companies.force_repair(&user(), &company.code).unwrap();
    assert!(report.rebuilt);
    let mut ledger = companies.ledger(&company.code).unwrap();
    works(&mut ledger, "C");
    assert_eq!(common::entries(&ledger).len(), 3);
}

/// Not a test by itself: the program that is killed during its repair.
#[test]
fn child_that_repairs() {
    let Ok(folder) = std::env::var("ROUND5_REPAIR") else {
        return;
    };
    let companies = Companies::open(Path::new(&folder)).unwrap();
    companies.force_repair(&user(), "0001").unwrap();
}

/// The program is killed at some moment of the repair. The next start finds all entries,
/// no lock, and a repair that works.
#[test]
fn a_killed_repair_loses_nothing_and_leaves_no_lock() {
    const ENTRIES: usize = 1_000;
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let mut ledger = companies.ledger(&company.code).unwrap();
    for n in 0..ENTRIES {
        let number = n.to_string();
        post(&mut ledger, "2026-03-10", &number, "628", "401", "10");
    }
    turn_on(&mut ledger);
    drop(ledger);
    drop(companies);
    damage(folder.path(), &company.code, "efactura_event");
    let books = folder.path().join(&company.code).join("registre.db");
    let whole = fs::read(&books).unwrap();
    let start = || {
        for suffix in ["", "-wal", "-shm"] {
            let mut path = books.clone().into_os_string();
            path.push(suffix);
            let _ = fs::remove_file(path);
        }
        fs::write(&books, &whole).unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "child_that_repairs"])
            .env("ROUND5_REPAIR", folder.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        (child, Instant::now())
    };
    let (mut child, started) = start();
    assert!(child.wait().unwrap().success());
    let longest = started.elapsed();
    let (mut before, mut after) = (0, 0);
    for step in 1..=40 {
        let (mut child, _) = start();
        // Some come after the end, also when the computer is busier than at first.
        std::thread::sleep(longest * step / 25);
        child.kill().unwrap();
        child.wait().unwrap();
        let companies = Companies::open(folder.path()).unwrap();
        let mut ledger = companies.ledger(&company.code).unwrap();
        assert_eq!(common::entries(&ledger).len(), ENTRIES, "step {step}");
        // New books, once they are there, are the ones that send nothing.
        if ledger.efactura_settings().unwrap().auto_send {
            before += 1;
        } else {
            after += 1;
            assert_eq!(ledger.efactura_history(1).unwrap().len(), 0, "step {step}");
        }
        let started = Instant::now();
        post(&mut ledger, "2026-03-10", "NOU", "628", "401", "1");
        assert!(started.elapsed() < LOCKED, "a lock stayed");
    }
    // The next repair takes away what the killed one left behind, also when the books are sound.
    fs::write(books.with_file_name("reparare.db"), b"left").unwrap();
    let companies = Companies::open(folder.path()).unwrap();
    companies.force_repair(&user(), &company.code).unwrap();
    assert!(!books.with_file_name("reparare.db").exists());
    let ledger = companies.ledger(&company.code).unwrap();
    assert_eq!(common::entries(&ledger).len(), ENTRIES + 1);
    println!("killed before the new books {before} times, after them {after} times");
    assert!(before > 0 && after > 0, "{before} {after}: {longest:?}");
}

/// The other ways to make a value, a row or a result too big, or a query endless.
#[test]
fn the_limits_of_the_advanced_page() {
    let mut ledger = books();
    for n in 0..50 {
        let number = n.to_string();
        post(&mut ledger, "2026-01-10", &number, "628", "401", "10");
    }
    let endless = "WITH RECURSIVE x(a) AS (SELECT 1 UNION ALL SELECT a + 1 FROM x)";
    for sql in [
        "SELECT zeroblob(2000000000)".to_owned(),
        "SELECT hex(zeroblob(90000))".to_owned(),
        "SELECT replace(hex(zeroblob(40000)), '0', '0123456789')".to_owned(),
        "SELECT printf('%1000000d', 1)".to_owned(),
        format!("{endless} SELECT group_concat(a) FROM x"),
        format!("{endless} SELECT json_group_array(a) FROM x"),
        format!("{endless} SELECT group_concat(a) OVER (ORDER BY a) FROM x LIMIT 100000"),
        format!("SELECT {}", vec!["1"; 201].join(",")),
        format!("SELECT 'a' LIKE '{}'", "%_".repeat(600)),
    ] {
        let started = Instant::now();
        let said = ledger.advanced_query(&user(), &sql);
        let took = started.elapsed();
        assert!(took < Duration::from_secs(12), "{took:?}: {sql:.80}");
        // No memory, no time and no size: whatever the reason, it is a refusal.
        assert!(said.is_err(), "{sql:.80}");
    }
    let wide = format!(
        "{endless} SELECT {} FROM x",
        vec!["hex(zeroblob(400))"; 200].join(",")
    );
    let result = ledger.advanced_query(&user(), &wide).unwrap();
    let size: usize = result.rows.iter().flatten().map(String::len).sum();
    assert!(result.cut && size < 4_200_000, "{size}");
    // The limits are gone afterwards: the books take their long texts again.
    ledger.note(&user(), "probă", &"x".repeat(300_000)).unwrap();
}

/// What was looked for is not in the log, in whatever form the query writes it.
#[test]
fn the_log_has_no_words_of_a_query() {
    let mut ledger = books();
    for sql in [
        "SELECT name FROM employee WHERE cnp = '1960101410019'",
        "SELECT 1 AS \"1960101410019\" FROM employee",
        "SELECT /* 1960101410019 */ 1 FROM employee -- POPESCU",
        "SELECT 'POPESCU', x'31393630313031343130303139' FROM employee",
        "SELECT * FROM employee WHERE name LIKE '%POPESCU%' AND nimic = '1960101410019'",
    ] {
        let _ = ledger.advanced_query(&user(), sql);
    }
    let log = ledger.operations(&LogFilter::default(), 100).unwrap();
    let queries: Vec<&str> = log
        .iter()
        .filter(|l| l.action.contains("Avansat"))
        .map(|l| l.detail.as_str())
        .collect();
    assert_eq!(queries, ["0 rânduri; tabele: employee"; 4]);
}
