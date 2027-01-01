//! What the program never does, whatever a service or a file says: send an invoice to ANAF
//! twice by itself, send after it was turned off, stop sending without a word, or let an
//! answer of a shop or a big file stop it. Every service is a stand-in inside the test:
//! nothing leaves this computer.
#![allow(clippy::unwrap_used)]

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use common::{books, damage, day, draft, header, line, user, validated};
use libreconta_core::company::{Companies, Company};
use libreconta_core::document::Direction;
use libreconta_core::import::{ImportKind, ImportOptions, ImportReport};
use libreconta_core::import_file::read;
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::online_store::{Connection, OnlineStore, Service};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::shop::{ShopImport, StockLine, fetch_orders, send_stock};
use libreconta_core::spv::{Anaf as Client, Http, OAUTH, Request, Response, SpvClient, SpvStore};
use libreconta_core::{Error, Result};
use serde_json::{Value, json};

const NOW: i64 = 1_800_000_000;

/* Stand-ins */

/// What the stand-in of ANAF does with an upload. It always keeps the file.
#[derive(Clone, Copy, PartialEq)]
enum Upload {
    Accepted,
    /// The file is taken, but the answer with status 200 is cut on its way.
    CutAnswer,
    /// The file is taken and the program ends before the answer.
    ProgramEnds,
    /// Too many calls: nothing is taken.
    Refused,
}

struct Anaf {
    upload: Mutex<Upload>,
    uploads: AtomicUsize,
    /// `at` runs when a request whose address holds `when` arrives, as something that
    /// happens meanwhile.
    when: &'static str,
    at: Box<dyn Fn() + Send + Sync>,
}

impl Anaf {
    fn new(upload: Upload) -> Self {
        Anaf {
            upload: Mutex::new(upload),
            uploads: AtomicUsize::new(0),
            when: "nothing",
            at: Box::new(|| {}),
        }
    }

    fn count(&self) -> usize {
        self.uploads.load(Ordering::SeqCst)
    }

    fn now_does(&self, upload: Upload) {
        *self.upload.lock().unwrap() = upload;
    }
}

fn answer(body: impl Into<Vec<u8>>) -> Result<Response> {
    Ok(Response {
        status: 200,
        body: body.into(),
    })
}

impl Http for Anaf {
    fn send(&self, request: Request) -> Result<Response> {
        if request.url.contains(self.when) {
            (self.at)();
        }
        if request.url == format!("{OAUTH}/token") {
            return answer(r#"{"access_token":"a","refresh_token":"r","expires_in":7776000}"#);
        }
        if request.url.contains("/validare/") {
            return answer(r#"{"stare":"ok"}"#);
        }
        assert!(request.url.contains("/upload"), "{}", request.url);
        let number = 5_001 + self.uploads.fetch_add(1, Ordering::SeqCst);
        let how = *self.upload.lock().unwrap();
        match how {
            Upload::Accepted => answer(format!(
                "<header xmlns=\"mfp:anaf:dgti:spv:respUploadFisier:v1\" \
                 dateResponse=\"202603121140\" ExecutionStatus=\"0\" index_incarcare=\"{number}\"/>"
            )),
            Upload::CutAnswer => answer("<header xmlns=\"mfp:anaf:dgti:spv:respUpl"),
            Upload::ProgramEnds => panic!("the program ends here"),
            Upload::Refused => Ok(Response {
                status: 429,
                body: Vec::new(),
            }),
        }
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

/// The access to SPV of the company, given by an Admin.
fn connected(folder: &Path, company: &Company) -> SpvStore {
    let store = SpvStore::new(folder);
    let anaf = Anaf::new(Upload::Accepted);
    store.switch(&user(), company, true).unwrap();
    store
        .set_application(&user(), "client-1", "secret-1", "https://exemplu.ro/anaf")
        .unwrap();
    store
        .authorization_url(&user(), company, "stare", NOW)
        .unwrap();
    let returned = "https://exemplu.ro/anaf?code=cod&state=stare";
    store
        .connect(&user(), company, returned, &anaf, NOW)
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

/// One run of the job. Says whether it ran.
fn run(ledger: &mut Ledger, store: &SpvStore, anaf: &Anaf, date: &str, now: i64) -> bool {
    ledger
        .efactura_auto_send(&company(), store, anaf, day(date), now)
        .unwrap()
        .is_some()
}

/// A user who is no Admin and who answers no question with yes.
fn clerk() -> Actor {
    Actor {
        name: "CLERK".into(),
        admin: false,
        confirmed: false,
    }
}

/* Sending by itself: an invoice goes to ANAF once */

/// ANAF took the file, but its answer cannot be read. The next day the program must
/// leave the decision to a person, as it does when no answer comes at all.
#[test]
fn an_upload_with_an_unreadable_answer_is_not_repeated_by_itself() {
    let folder = tempfile::tempdir().unwrap();
    let company = company();
    let store = connected(folder.path(), &company);
    let anaf = Anaf::new(Upload::CutAnswer);
    let mut ledger = books();
    let to = buyer(&mut ledger);
    sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    ledger
        .efactura_auto_send(&company, &store, &anaf, day("2026-03-13"), NOW)
        .unwrap();
    assert_eq!(anaf.count(), 1);
    anaf.now_does(Upload::Accepted);
    ledger
        .efactura_auto_send(&company, &store, &anaf, day("2026-03-14"), NOW)
        .unwrap();
    assert_eq!(anaf.count(), 1, "the invoice A1 went to ANAF twice");
}

/// The computer stops while ANAF takes the file: the file is marked as free to be
/// sent again before the upload, so the next day sends it a second time.
#[test]
fn an_upload_that_was_broken_off_is_not_repeated_by_itself() {
    let folder = tempfile::tempdir().unwrap();
    let company = company();
    let store = connected(folder.path(), &company);
    let anaf = Anaf::new(Upload::ProgramEnds);
    let mut ledger = books();
    let to = buyer(&mut ledger);
    sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    let ended = catch_unwind(AssertUnwindSafe(|| {
        ledger.efactura_auto_send(&company, &store, &anaf, day("2026-03-13"), NOW)
    }));
    assert!(ended.is_err());
    anaf.now_does(Upload::Accepted);
    ledger
        .efactura_auto_send(&company, &store, &anaf, day("2026-03-14"), NOW)
        .unwrap();
    assert_eq!(anaf.count(), 1, "the invoice A1 went to ANAF twice");
}

/// Only a clear no of ANAF is a refusal: after anything else it may have the file.
#[test]
fn an_answer_to_an_upload_is_a_clear_no_or_unsure() {
    struct Says(u16, &'static str);
    impl Http for Says {
        fn send(&self, _: Request) -> Result<Response> {
            Ok(Response {
                status: self.0,
                body: self.1.into(),
            })
        }
    }
    let invoice = [
        (
            200,
            "<header ExecutionStatus=\"1\"><Errors/></header>",
            false,
        ),
        (400, "{}", false),
        (429, "", false),
        (200, "", true),
        (200, "<html>Request Rejected</html>", true),
        (200, "<header/>", true),
        (200, "<header ExecutionStatus=\"0\"/>", true),
        // Only the status 1 is a documented no.
        (
            200,
            "<header ExecutionStatus=\"2\" index_incarcare=\"5001\"/>",
            true,
        ),
        (
            200,
            "<header ExecutionStatus=\"00\" index_incarcare=\"5001\"/>",
            true,
        ),
        (302, "", true),
        (502, "", true),
    ];
    let transport = [
        (200, r#"{"ExecutionStatus":1,"Errors":[]}"#, false),
        (200, "<html>", true),
        (200, "{}", true),
        (200, r#"{"ExecutionStatus":0,"UIT":"x y"}"#, true),
        (200, r#"{"ExecutionStatus":2,"Errors":[]}"#, true),
    ];
    for (status, body, unsure) in invoice {
        let http = Says(status, body);
        let said =
            Client::new(&http, "t".into(), NOW).upload("98765438", "<a/>", Default::default());
        assert!(said.is_err(), "{status} {body}");
        let lost = matches!(said, Err(Error::Unanswered(_)));
        assert_eq!(lost, unsure, "{status} {body}: {said:?}");
    }
    for (status, body, unsure) in transport {
        let http = Says(status, body);
        let said = Client::new(&http, "t".into(), NOW).transport_upload("98765438", "<a/>");
        assert!(said.is_err(), "{status} {body}");
        let lost = matches!(said, Err(Error::Unanswered(_)));
        assert_eq!(lost, unsure, "{status} {body}: {said:?}");
    }
}

/// Making the file again does not close an upload without a clear answer.
#[test]
fn an_unsure_upload_stays_unsure_when_its_file_is_made_again() {
    let folder = tempfile::tempdir().unwrap();
    let company = company();
    let store = connected(folder.path(), &company);
    let anaf = Anaf::new(Upload::CutAnswer);
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let id = sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    ledger
        .efactura_auto_send(&company, &store, &anaf, day("2026-03-13"), NOW)
        .unwrap();
    let file = ledger.efactura_generate(&user(), &company, id).unwrap();
    assert!(file.message.starts_with("Transmitere nesigură"), "{file:?}");
    assert_eq!(ledger.efactura_questions(&[id]).unwrap().len(), 1);
}

/// A file that the job could not send and that a user took out may go to ANAF by hand.
#[test]
fn a_file_taken_out_by_hand_is_not_sent_by_the_job() {
    let folder = tempfile::tempdir().unwrap();
    let company = company();
    let store = connected(folder.path(), &company);
    let anaf = Anaf::new(Upload::Refused);
    let mut ledger = books();
    let to = buyer(&mut ledger);
    sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    ledger
        .efactura_auto_send(&company, &store, &anaf, day("2026-03-13"), NOW)
        .unwrap();
    let file = ledger.efactura_files().unwrap()[0].id;
    ledger.efactura_taken(&user(), file).unwrap();
    anaf.now_does(Upload::Accepted);
    ledger
        .efactura_auto_send(&company, &store, &anaf, day("2026-03-14"), NOW)
        .unwrap();
    assert_eq!(anaf.count(), 1, "only the refused upload of the first day");
}

/// The tokens come back from ANAF after the connection was turned off: it stays off.
#[test]
fn a_renewal_of_the_access_does_not_turn_the_connection_on_again() {
    struct Meanwhile(Box<dyn Fn() + Send + Sync>);
    impl Http for Meanwhile {
        fn send(&self, _: Request) -> Result<Response> {
            (self.0)();
            answer(r#"{"access_token":"b","refresh_token":"s","expires_in":7776000}"#)
        }
    }
    let folder = tempfile::tempdir().unwrap();
    let company = company();
    let store = connected(folder.path(), &company);
    let (place, of) = (folder.path().to_owned(), company.clone());
    let anaf = Meanwhile(Box::new(move || {
        SpvStore::new(&place).switch(&user(), &of, false).unwrap();
    }));
    store.client(&company, &anaf, NOW + 89 * 86_400).unwrap();
    assert!(!store.enabled(&company).unwrap());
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

/// The archive was made before the invoices were sent. After the restore the books
/// do not know of the sending, and the switch of the automatic sending comes back with them.
#[test]
fn a_restore_does_not_send_the_invoices_again_by_itself() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let store = connected(folder.path(), &company);
    let anaf = Anaf::new(Upload::Accepted);
    let mut ledger = companies.ledger(&company.code).unwrap();
    let to = buyer(&mut ledger);
    sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    let archive = companies.backup(&company.code, None).unwrap();
    ledger
        .efactura_auto_send(&company, &store, &anaf, day("2026-03-13"), NOW)
        .unwrap();
    assert_eq!(anaf.count(), 1);
    drop(ledger);

    let path = companies
        .archive_path(&company.code, &archive.name)
        .unwrap();
    companies.restore(&user(), &company.code, &path).unwrap();
    let mut ledger = companies.ledger(&company.code).unwrap();
    // The same day, fifteen minutes later, and nobody was asked.
    ledger
        .efactura_auto_send(&company, &store, &anaf, day("2026-03-13"), NOW)
        .unwrap();
    assert_eq!(anaf.count(), 1, "the invoice A1 went to ANAF twice");
}

/// Sending is on in the archive and off in the books. A restore is no decision of the
/// Admin to turn it on.
#[test]
fn a_restore_does_not_turn_the_automatic_sending_on() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let mut ledger = companies.ledger(&company.code).unwrap();
    turn_on(&mut ledger);
    let archive = companies.backup(&company.code, None).unwrap();
    let mut settings = ledger.efactura_settings().unwrap();
    settings.auto_send = false;
    ledger.save_efactura_settings(&user(), &settings).unwrap();
    drop(ledger);
    let path = companies
        .archive_path(&company.code, &archive.name)
        .unwrap();
    companies.restore(&user(), &company.code, &path).unwrap();
    let ledger = companies.ledger(&company.code).unwrap();
    assert!(!ledger.efactura_settings().unwrap().auto_send);
}

/// The Admin turns the connection off while a run is on its way: what has not left
/// yet stays here.
#[test]
fn turning_the_connection_off_stops_a_run_that_has_started() {
    let folder = tempfile::tempdir().unwrap();
    let company = company();
    let store = connected(folder.path(), &company);
    let mut anaf = Anaf::new(Upload::Accepted);
    let (place, of) = (folder.path().to_owned(), company.clone());
    anaf.when = "/upload";
    anaf.at = Box::new(move || {
        SpvStore::new(&place).switch(&user(), &of, false).unwrap();
    });
    let mut ledger = books();
    let to = buyer(&mut ledger);
    for number in ["A1", "A2", "A3"] {
        sale(&mut ledger, to, number, "2026-03-12");
    }
    turn_on(&mut ledger);
    ledger
        .efactura_auto_send(&company, &store, &anaf, day("2026-03-13"), NOW)
        .unwrap();
    assert!(!store.enabled(&company).unwrap());
    assert_eq!(
        anaf.count(),
        1,
        "invoices left after the connection was off"
    );
}

/// The forced repair can lose the list of the files that were sent. The next run must not
/// send the same invoice again by itself.
#[test]
fn a_forced_repair_does_not_send_the_invoices_again_by_itself() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let store = connected(folder.path(), &company);
    let anaf = Anaf::new(Upload::Accepted);
    let mut ledger = companies.ledger(&company.code).unwrap();
    let to = buyer(&mut ledger);
    sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2026-03-13", NOW);
    assert_eq!(anaf.count(), 1);
    drop(ledger);

    damage(folder.path(), &company.code, "efactura_file");
    let report = companies.force_repair(&user(), &company.code).unwrap();
    assert!(report.rebuilt, "{report:?}");
    let mut ledger = companies.ledger(&company.code).unwrap();
    assert!(!ledger.efactura_settings().unwrap().auto_send);
    run(&mut ledger, &store, &anaf, "2026-03-14", NOW);
    assert_eq!(
        anaf.count(),
        1,
        "the invoice A1 went to ANAF twice after {:?}",
        report.lost
    );
}

/// A repair that only rebuilds the indexes turns the sending off too, and says so before.
#[test]
fn a_forced_repair_says_that_it_turns_the_sending_off() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    turn_on(&mut companies.ledger(&company.code).unwrap());
    let Err(Error::Confirm(question)) = companies.force_repair(&clerk(), &company.code) else {
        panic!("the repair did not ask");
    };
    assert!(question.contains("rămâne oprită"), "{question}");
    let report = companies.force_repair(&user(), &company.code).unwrap();
    assert!(!report.rebuilt, "{report:?}");
    let ledger = companies.ledger(&company.code).unwrap();
    assert!(!ledger.efactura_settings().unwrap().auto_send);
}

/// The Admin turns the connection off while the access token is renewed, before the first
/// invoice leaves.
#[test]
fn off_during_the_renewal_of_the_access_keeps_the_invoice_here() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let place = folder.path().to_owned();
    let mut anaf = Anaf::new(Upload::Accepted);
    anaf.when = "/token";
    anaf.at = Box::new(move || {
        SpvStore::new(&place)
            .switch(&user(), &company(), false)
            .unwrap();
    });
    let mut ledger = books();
    let to = buyer(&mut ledger);
    sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2026-03-13", NOW + 89 * 86_400);
    assert!(!store.enabled(&company()).unwrap());
    assert_eq!(
        anaf.count(),
        0,
        "an invoice left after the connection was off"
    );
}

/// The same while ANAF checks the file, which comes before each upload when "validare
/// online" is on.
#[test]
fn off_during_the_online_check_keeps_the_invoice_here() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let place = folder.path().to_owned();
    let mut anaf = Anaf::new(Upload::Accepted);
    anaf.when = "/validare/";
    anaf.at = Box::new(move || {
        SpvStore::new(&place)
            .switch(&user(), &company(), false)
            .unwrap();
    });
    let mut ledger = books();
    let to = buyer(&mut ledger);
    sale(&mut ledger, to, "A1", "2026-03-12");
    let mut settings = ledger.efactura_settings().unwrap();
    settings.online_validation = true;
    ledger.save_efactura_settings(&user(), &settings).unwrap();
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2026-03-13", NOW);
    assert!(!store.enabled(&company()).unwrap());
    assert_eq!(
        anaf.count(),
        0,
        "an invoice left after the connection was off"
    );
}

/// By hand too: a client that was made before the connection was turned off asks nothing
/// more of ANAF.
#[test]
fn off_stops_every_later_request_of_a_client() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new(Upload::Accepted);
    let mut client = store.client(&company(), &anaf, NOW).unwrap();
    store.switch(&user(), &company(), false).unwrap();
    for said in [
        client
            .upload("98765438", "<a/>", Default::default())
            .map(drop),
        client.validate("<a/>", false).map(drop),
        client.messages("98765438", 1).map(drop),
        client.lookup("98765438", day("2026-03-13")).map(drop),
    ] {
        assert!(matches!(said, Err(Error::Refused(_))), "{said:?}");
    }
    assert_eq!(anaf.count(), 0);
}

/// An invoice that ANAF has is devalidated, deleted and typed again under its number. The
/// deletion would take the record of the sending along, so the job would send it again.
#[test]
fn an_invoice_that_was_sent_is_not_sent_again_after_it_is_typed_again() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new(Upload::Accepted);
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let id = sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2026-03-13", NOW);
    assert_eq!(anaf.count(), 1);
    let gone = ledger
        .devalidate_document(&clerk(), id, false)
        .and_then(|()| ledger.delete_document(&clerk(), id));
    if gone.is_err() {
        return; // Refused or asked about: a person decides.
    }
    sale(&mut ledger, to, "A1", "2026-03-12");
    run(&mut ledger, &store, &anaf, "2026-03-14", NOW);
    assert_eq!(anaf.count(), 1, "the invoice A1 went to ANAF twice");
}

/// No answer of an Admin deletes an invoice that ANAF has or may have, also after its file
/// was made again. The message says what to do instead. A refused file can go.
#[test]
fn an_invoice_that_anaf_has_or_may_have_cannot_be_deleted() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    for (upload, state) in [
        (Upload::Accepted, "sent"),
        (Upload::Accepted, "accepted"),
        (Upload::CutAnswer, "generated"),
        (Upload::Accepted, "made again"),
        (Upload::Accepted, "rejected"),
    ] {
        let anaf = Anaf::new(upload);
        let mut ledger = books();
        let to = buyer(&mut ledger);
        let id = sale(&mut ledger, to, "A1", "2026-03-12");
        turn_on(&mut ledger);
        run(&mut ledger, &store, &anaf, "2026-03-13", NOW);
        let file = ledger.efactura_files().unwrap()[0].clone();
        match state {
            "accepted" | "rejected" => ledger
                .efactura_state(&user(), file.id, state, &file.upload_id, "")
                .unwrap(),
            "made again" => {
                ledger.efactura_generate(&user(), &company(), id).unwrap();
            }
            _ => {}
        }
        ledger.devalidate_document(&user(), id, false).unwrap();
        let gone = ledger.delete_document(&user(), id);
        if state == "rejected" {
            gone.unwrap();
            continue;
        }
        let said = gone.unwrap_err().to_string();
        assert!(said.contains("storno"), "{state}: {said}");
        assert_eq!(ledger.efactura_files().unwrap().len(), 1, "{state}");
        // Its partner stays with it.
        assert!(
            ledger
                .delete_partner(&user(), PartnerKind::Customer, to)
                .is_err()
        );
    }
}

/// Merging two customers moves the invoice and keeps the record of its sending.
#[test]
fn recoding_a_customer_keeps_the_record_of_the_sending() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new(Upload::Accepted);
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let other = common::customer(&mut ledger);
    let id = sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2026-03-13", NOW);
    let customers = ledger.partners(PartnerKind::Customer).unwrap();
    let code = |id| {
        let found = customers.iter().find(|p| p.id == id).unwrap();
        found.code.clone()
    };
    ledger
        .recode(
            &user(),
            libreconta_core::recode::Recoded::Customer,
            &code(to),
            &code(other),
        )
        .unwrap();
    run(&mut ledger, &store, &anaf, "2026-03-14", NOW);
    assert_eq!(anaf.count(), 1);
    assert_eq!(ledger.efactura_files().unwrap()[0].document, id);
}

/// A file that was made and perhaps uploaded by hand: deleting its invoice is a question.
#[test]
fn deleting_an_invoice_with_a_file_made_by_hand_is_asked_about() {
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let id = sale(&mut ledger, to, "A1", "2026-03-12");
    ledger.efactura_generate(&user(), &company(), id).unwrap();
    ledger.devalidate_document(&clerk(), id, false).unwrap();
    let asked = ledger.delete_document(&clerk(), id);
    assert!(matches!(asked, Err(Error::Confirm(_))), "{asked:?}");
    ledger.delete_document(&user(), id).unwrap();
}

/// An invoice that another program sent is in SPV already: the job leaves it alone.
#[test]
fn an_invoice_that_has_an_spv_index_is_not_sent_by_the_job() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new(Upload::Accepted);
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let mut head = header(Direction::Out, "A1", to, "2026-03-12");
    head.spv_id = "4001".into();
    validated(&mut ledger, &head, &[line("1", "100", "707")]);
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2026-03-13", NOW);
    assert_eq!(anaf.count(), 0);
}

/// The clock of the computer was wrong for one start. The job must not do nothing until
/// that day comes.
#[test]
fn one_run_with_a_wrong_clock_does_not_end_the_sending_in_silence() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new(Upload::Accepted);
    let mut ledger = books();
    let to = buyer(&mut ledger);
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2036-01-01", NOW);
    sale(&mut ledger, to, "A1", "2026-03-12");
    let ran = run(&mut ledger, &store, &anaf, "2026-03-13", NOW);
    assert!(
        ran && anaf.count() == 1,
        "no run and no report until 2036, and A1 stays here"
    );
}

/// Somebody made the XML of an invoice and did not upload it. The job leaves it out, and
/// the report of the day names it, so that somebody knows that it was never sent.
#[test]
fn the_report_names_the_invoices_that_the_job_leaves_out() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new(Upload::Accepted);
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let id = sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    ledger.efactura_generate(&user(), &company(), id).unwrap();
    let report = ledger
        .efactura_auto_send(&company(), &store, &anaf, day("2026-03-13"), NOW)
        .unwrap()
        .unwrap();
    assert_eq!(anaf.count(), 0);
    assert!(
        report.failed.iter().any(|(number, _)| number == "A1"),
        "{report:?}"
    );
}

/// The clock goes back a day, then forward again.
#[test]
fn a_clock_that_goes_back_sends_nothing_twice() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new(Upload::Accepted);
    let mut ledger = books();
    let to = buyer(&mut ledger);
    sale(&mut ledger, to, "A1", "2026-03-10");
    turn_on(&mut ledger);
    for date in ["2026-03-13", "2026-03-12", "2026-03-13", "2026-03-14"] {
        run(&mut ledger, &store, &anaf, date, NOW);
    }
    assert_eq!(anaf.count(), 1);
}

/// Restore and copy leave the automatic sending off, also from an archive in which it was
/// on, and the job leaves both alone.
#[test]
fn a_restored_and_a_copied_company_send_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let (mut companies, company) = installation(folder.path());
    let store = connected(folder.path(), &company);
    let anaf = Anaf::new(Upload::Accepted);
    let mut ledger = companies.ledger(&company.code).unwrap();
    let to = buyer(&mut ledger);
    sale(&mut ledger, to, "A1", "2026-03-12");
    turn_on(&mut ledger);
    let archive = companies.backup(&company.code, None).unwrap();
    drop(ledger);
    let path = companies
        .archive_path(&company.code, &archive.name)
        .unwrap();
    companies.restore(&user(), &company.code, &path).unwrap();
    let copy = companies.copy(&user(), &company.code, "COPIE SRL").unwrap();
    for company in [&company, &copy] {
        let mut ledger = companies.ledger(&company.code).unwrap();
        for date in ["2026-03-13", "2026-03-14"] {
            let ran = ledger
                .efactura_auto_send(company, &store, &anaf, day(date), NOW)
                .unwrap();
            assert!(ran.is_none());
        }
    }
    assert!(!store.enabled(&copy).unwrap());
    assert_eq!(anaf.count(), 0);
}

/// What an Admin changes while the tokens are renewed stays: another company that is turned
/// on, and an access that is deleted.
#[test]
fn a_renewal_of_the_access_keeps_what_changed_meanwhile() {
    let other = Company {
        code: "0002".into(),
        tax_code: "1243".into(),
        ..company()
    };
    let late = NOW + 89 * 86_400;
    let renewing = |place: &Path, change: fn(&SpvStore, &Company), other: &Company| {
        let (place, other) = (place.to_owned(), other.clone());
        let mut anaf = Anaf::new(Upload::Accepted);
        anaf.when = "/token";
        anaf.at = Box::new(move || change(&SpvStore::new(&place), &other));
        anaf
    };
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let on = |s: &SpvStore, c: &Company| s.switch(&user(), c, true).unwrap();
    let anaf = renewing(folder.path(), on, &other);
    store.client(&company(), &anaf, late).unwrap();
    assert!(store.enabled(&other).unwrap() && store.enabled(&company()).unwrap());
    assert!(store.status(&company()).unwrap().access_expires > late + 80 * 86_400);

    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let gone = |s: &SpvStore, _: &Company| drop(s.reset(&user()).unwrap());
    let anaf = renewing(folder.path(), gone, &other);
    let _ = store.client(&company(), &anaf, late);
    assert!(!store.status(&company()).unwrap().connected);
}

/// The books are restored while a run is on its way: the rest of the run stays here.
#[test]
fn a_restore_ends_a_run_that_has_started() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let store = connected(folder.path(), &company);
    let mut ledger = companies.ledger(&company.code).unwrap();
    let to = buyer(&mut ledger);
    for number in ["A1", "A2", "A3"] {
        sale(&mut ledger, to, number, "2026-03-12");
    }
    turn_on(&mut ledger);
    let archive = companies.backup(&company.code, None).unwrap();
    let path = companies
        .archive_path(&company.code, &archive.name)
        .unwrap();
    let (place, code) = (folder.path().to_owned(), company.code.clone());
    let mut anaf = Anaf::new(Upload::Accepted);
    anaf.when = "/upload";
    anaf.at = Box::new(move || {
        let companies = Companies::open(&place).unwrap();
        companies.restore(&user(), &code, &path).unwrap();
    });
    let _ = ledger.efactura_auto_send(&company, &store, &anaf, day("2026-03-13"), NOW);
    assert_eq!(anaf.count(), 1);
}

/// A draft is never sent, whoever asks.
#[test]
fn a_draft_is_not_sent_by_the_job() {
    let folder = tempfile::tempdir().unwrap();
    let store = connected(folder.path(), &company());
    let anaf = Anaf::new(Upload::Accepted);
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let head = header(Direction::Out, "A1", to, "2026-03-12");
    draft(&mut ledger, &head, &[line("1", "100", "707")]);
    turn_on(&mut ledger);
    run(&mut ledger, &store, &anaf, "2026-03-13", NOW);
    assert_eq!(anaf.count(), 0);
}

/// Two runs at once in one program: one of them has the turn, and each invoice goes once.
#[test]
fn two_runs_at_once_send_each_invoice_once() {
    let folder = tempfile::tempdir().unwrap();
    let (companies, company) = installation(folder.path());
    let store = connected(folder.path(), &company);
    let mut ledger = companies.ledger(&company.code).unwrap();
    let to = buyer(&mut ledger);
    for n in 0..20 {
        sale(&mut ledger, to, &format!("A{n}"), "2026-03-12");
    }
    turn_on(&mut ledger);
    drop(ledger);
    let seen = Mutex::new(Vec::new());
    let anaf = Anaf::new(Upload::Accepted);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let companies = Companies::open(folder.path()).unwrap();
                let mut ledger = companies.ledger(&company.code).unwrap();
                let report =
                    ledger.efactura_auto_send(&company, &store, &anaf, day("2026-03-13"), NOW);
                seen.lock().unwrap().push(report.is_ok());
            });
        }
    });
    assert_eq!(anaf.count(), 20, "{:?}", seen.lock().unwrap());
}

/* Answers of a shop */

struct Shop(Value);

impl Http for Shop {
    fn send(&self, _: Request) -> Result<Response> {
        answer(self.0.to_string())
    }
}

fn connection() -> Connection {
    Connection {
        address: "https://magazin.example".into(),
        user: "u".into(),
        secret: "s".into(),
    }
}

fn orders_of(service: Service, said: Value) -> std::thread::Result<Result<usize>> {
    catch_unwind(AssertUnwindSafe(|| {
        let (from, to) = (day("2026-03-01"), day("2026-03-31"));
        fetch_orders(service, &connection(), &Shop(said), from, to).map(|orders| orders.len())
    }))
}

/// An order with a delivery VAT of -100 % divides by zero.
#[test]
fn a_delivery_rate_of_minus_a_hundred_percent_is_refused() {
    let order = json!({ "data": [{ "id": 1, "date_created": "2026-03-10", "currency": "RON",
        "shipping_amount": "10.00", "shipping_tax_percent": "-100", "line_items": [] }] });
    let read = orders_of(Service::Merchantpro, order);
    assert!(read.is_ok(), "the answer of the shop stopped the program");
}

/// The difference of two amounts that fit does not fit.
#[test]
fn amounts_of_a_shop_that_do_not_fit_are_refused() {
    let order = json!({ "orders": [{ "id": "1", "date_add": "2026-03-10 10:00:00",
        "associations": { "order_rows": [{ "product_quantity": "100000",
            "unit_price_tax_excl": "-900000000000", "unit_price_tax_incl": "900000000000",
            "product_reference": "A", "product_name": "A" }] } }] });
    let read = orders_of(Service::Prestashop, order);
    assert!(read.is_ok(), "the answer of the shop stopped the program");
}

/// The program says that a kept secret goes to no other address. The port counts too:
/// another port is another server.
#[test]
fn a_kept_secret_of_a_shop_stays_with_its_port() {
    let folder = tempfile::tempdir().unwrap();
    let store = OnlineStore::new(folder.path());
    let company = company();
    let typed = |address: &str, secret: &str| Connection {
        address: address.into(),
        user: "u".into(),
        secret: secret.into(),
    };
    let service = Service::Woocommerce;
    let first = typed("https://magazin.example/", "secret-1");
    store.set(&user(), &company, service, &first).unwrap();
    // The same address keeps it.
    let same = typed("https://magazin.example:443/magazin", "");
    store.set(&user(), &company, service, &same).unwrap();
    let other = typed("https://magazin.example:8443/", "");
    let saved = store.set(&user(), &company, service, &other);
    let kept = store.connection(&company, service).unwrap();
    assert!(
        saved.is_err() || kept.secret.is_empty(),
        "the old secret goes to {}",
        kept.address
    );
}

/// Orders of shops with every kind of wrong value: refused or read, never a stop.
#[test]
fn no_answer_of_a_shop_stops_the_program() {
    let wild = [
        json!("0"),
        json!("-0"),
        json!("-100"),
        json!("-1"),
        json!("0.0000001"),
        json!("-900000000000"),
        json!("900000000000"),
        json!("92233720368547758.07"),
        json!("-92233720368547758.08"),
        json!("99999999999999999999999999999999"),
        json!("1e400"),
        json!("NaN"),
        json!(-1),
        json!(1e300),
        json!(null),
        json!([]),
        json!(""),
    ];
    let connection = Connection {
        address: "https://magazin.example".into(),
        user: "u".into(),
        secret: "s".into(),
    };
    let row = |a: &Value, b: &Value, c: &Value| {
        json!({ "id": 1, "sku": "A", "name": "A", "quantity": a, "total": b, "total_tax": c,
            "subtotal": b, "price": b, "product_quantity": a, "unit_price_tax_excl": b,
            "unit_price_tax_incl": c, "product_reference": "A", "product_name": "A",
            "sale_price": b, "vat_rate": c, "vat": c, "part_number": "A", "tax_percent": c,
            "unit_price_net": b, "unit_price_gross": c, "line_subtotal_net": b,
            "line_tax_amount": c, "product_tax_percent": a, "product_sku": "A",
            "currency": "RON" })
    };
    let mut stopped = Vec::new();
    let mut readable = std::collections::BTreeMap::new();
    for a in &wild {
        for b in &wild {
            for c in &wild {
                let lines = vec![row(a, b, c), row(b, c, a)];
                let order = json!({ "id": 7, "reference": "7", "date_created": "2026-03-10T10:00:00",
                    "date_add": "2026-03-10 10:00:00", "date": "2026-03-10 10:00:00",
                    "currency": "RON", "conversion_rate": a, "status": 4,
                    "billing": { "first_name": "Ana", "last_name": "Pop", "country": "RO" },
                    "customer": { "name": "Ana" }, "shipping_total": b, "shipping_tax": c,
                    "shipping_amount": b, "shipping_tax_percent": c, "shipping_net": b,
                    "total_shipping_tax_excl": b, "total_shipping_tax_incl": c,
                    "discount_total": a, "discount_tax": b, "total_discounts_tax_excl": a,
                    "total_discounts_tax_incl": b, "total_wrapping_tax_excl": c,
                    "total_wrapping_tax_incl": a, "total_paid_tax_incl": b, "total_amount": b,
                    "total": b, "id_address_invoice": 1, "id_currency": 1,
                    "vouchers": [{ "sale_price": a, "sale_price_vat": b, "vat": c }],
                    "shipping_lines": [{ "method_title": "x", "total": b, "total_tax": c }],
                    "fee_lines": [{ "name": "x", "total": b, "total_tax": c }],
                    "line_items": lines, "products": lines,
                    "associations": { "order_rows": lines } });
                for (service, said) in [
                    (Service::Woocommerce, json!([order])),
                    (
                        Service::Prestashop,
                        json!({ "orders": [order], "country": { "iso_code": "RO" },
                            "address": { "id_country": 1, "lastname": "Pop", "city": "Cluj" },
                            "currency": { "iso_code": "RON" } }),
                    ),
                    (
                        Service::Emag,
                        json!({ "isError": false, "results": [order] }),
                    ),
                    (Service::Merchantpro, json!({ "data": [order] })),
                ] {
                    let read = catch_unwind(AssertUnwindSafe(|| {
                        let shop = Shop(said.clone());
                        let (from, to) = (day("2026-03-01"), day("2026-03-31"));
                        fetch_orders(service, &connection, &shop, from, to)
                    }));
                    let Ok(read) = read else {
                        stopped.push(format!("{service:?} {a} {b} {c}"));
                        continue;
                    };
                    let Ok(orders) = read else { continue };
                    *readable.entry(service.title()).or_insert(0) += orders.len();
                    if a != b {
                        continue; // The import is slower: a part of the cases is enough.
                    }
                    let mut ledger = books();
                    let wanted = ShopImport::default();
                    let import = catch_unwind(AssertUnwindSafe(|| {
                        ledger
                            .import_shop_orders(&user(), &company(), service, &orders, &wanted)
                            .map(|_| ())
                    }));
                    if import.is_err() {
                        stopped.push(format!("import {service:?} {a} {b} {c}"));
                    }
                }
            }
        }
    }
    println!("orders read: {readable:?}");
    assert_eq!(readable.len(), 4, "{readable:?}");
    assert!(
        stopped.is_empty(),
        "{} {:?}",
        stopped.len(),
        stopped.first()
    );
}

/* Files */

/// What an import says when a document has too many lines, for the whole file or for its row.
fn too_many(report: &Result<ImportReport>) -> bool {
    match report {
        Err(Error::Invalid(why)) => why.contains("prea multe"),
        Err(Error::TooLarge) => true,
        Err(_) => false,
        Ok(report) => report.rows.iter().all(|r| r.message.contains("prea multe")),
    }
}

/// An XML file has at most 5 000 lines in a document; a table with the same invoice
/// must have the same limit. Every line reads all the lines before it again: 19 990 lines
/// took 80 seconds in a release build.
#[test]
fn a_table_has_the_same_limit_of_lines_as_an_xml_file() {
    let mut text = String::from(
        "FurnizorNume;FurnizorCIF;ClientNume;ClientCIF;FacturaNumar;FacturaData;Descriere;\
         Cantitate;Pret\n",
    );
    for at in 0..6_000 {
        text.push_str(&format!(
            "Furnizor;1243;Firma;98765438;F1;12.03.2026;Rand {at};1;1\n"
        ));
    }
    let data = read("facturi.csv", text.as_bytes()).unwrap();
    let options = ImportOptions {
        company_tax_code: "98765438".into(),
        ..ImportOptions::default()
    };
    let started = Instant::now();
    let report = books().import(
        &user(),
        ImportKind::Invoices,
        "facturi.csv",
        &data,
        &options,
    );
    assert!(
        too_many(&report),
        "6 000 lines were taken, in {:?}",
        started.elapsed()
    );
}

/// The same through an order of a shop, which has no limit either.
#[test]
fn an_order_of_a_shop_has_the_same_limit_of_lines() {
    let lines: Vec<Value> = (0..6_000)
        .map(|at| {
            json!({ "sku": "", "name": format!("Rand {at}"), "quantity": 1, "total": "1.00",
                "total_tax": "0.21" })
        })
        .collect();
    let said = json!([{ "id": 7, "date_created": "2026-03-10T10:00:00", "currency": "RON",
        "billing": { "first_name": "Ana", "last_name": "Pop", "country": "RO" },
        "line_items": lines }]);
    let connection = connection();
    let (from, to) = (day("2026-03-01"), day("2026-03-31"));
    let service = Service::Woocommerce;
    let Ok(orders) = fetch_orders(service, &connection, &Shop(said), from, to) else {
        return; // Refused already when it was read.
    };
    let started = Instant::now();
    let wanted = ShopImport::default();
    let report = books().import_shop_orders(&user(), &company(), service, &orders, &wanted);
    assert!(
        too_many(&report),
        "6 000 lines were taken, in {:?}",
        started.elapsed()
    );
}

/// A shop whose every page is full and holds four megabytes of nothing.
struct Endless(AtomicUsize);

/// The most that one run may read from a shop.
const ONE_RUN: usize = 100 * 1024 * 1024;

impl Http for Endless {
    fn send(&self, _: Request) -> Result<Response> {
        if self.0.load(Ordering::SeqCst) > ONE_RUN {
            return answer(r#"{"products":[],"stock_availables":[]}"#);
        }
        let junk = "x".repeat(40 * 1024);
        let row = json!({ "id": 1, "reference": "A", "junk": junk });
        let body = json!({ "products": vec![row; 100] }).to_string();
        self.0.fetch_add(body.len(), Ordering::SeqCst);
        answer(body)
    }
}

/// Each answer has a limit of 8 MB, a run of 200 pages has none, and the rows of all
/// the pages stay in the memory together: 1.6 GB of text.
#[test]
fn a_shop_cannot_fill_the_memory_page_by_page() {
    let shop = Endless(AtomicUsize::new(0));
    let line = StockLine {
        code: "A".into(),
        name: "A".into(),
        unit: "BUC".into(),
        barcode: String::new(),
        quantity: "1".parse().unwrap(),
        price: "1".parse().unwrap(),
        vat: None,
    };
    let _ = send_stock(Service::Prestashop, &connection(), &shop, &[line]);
    let taken = shop.0.load(Ordering::SeqCst);
    assert!(taken <= ONE_RUN, "one run kept {taken} bytes");
}
