//! The way of a declaration to ANAF, with stand-ins for ANAF, for the certificates and for
//! DUKIntegrator.
#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicUsize, Ordering};

use libreconta_core::company::Companies;
use libreconta_core::filing::anaf::{Cookies, Page, Visit, Visitor};
use libreconta_core::filing::der;

use super::*;
use crate::anaf_kit::Kit;
use crate::anaf_kit::stand_in::{Makers, wait};
use crate::filing_net::Key;

const POPESCU: &[u8] = include_bytes!("../../../core/tests/data/filing/popescu.der");

fn d300(month: u32) -> String {
    format!(
        r#"<declaratie300 xmlns="mfp:anaf:dgti:d300:declaratie:v12" luna="{month}" an="2026" cui="98765438"/>"#
    )
}

/// What ANAF does and has seen, shared with the test.
#[derive(Default)]
struct Noted {
    entered: AtomicUsize,
    sent: Mutex<Vec<String>>,
    /// Answers to the next declarations, before the usual one.
    next: Mutex<Vec<&'static str>>,
}

struct Anaf(Arc<Noted>);

impl Key for Anaf {
    fn enter(&self, _: Door, certificate: &str) -> Result<Cookies> {
        assert_eq!(certificate, "POPESCU");
        let n = self.0.entered.fetch_add(1, Ordering::Relaxed);
        let mut cookies = Cookies::default();
        cookies.take(&format!("MRHSession=intrat{n}"));
        Ok(cookies)
    }
}

impl Visitor for Anaf {
    fn visit(&self, visit: Visit) -> Result<Page> {
        let page = |status, location: &str, body: &str| Page {
            status,
            location: location.to_owned(),
            cookies: Vec::new(),
            body: body.as_bytes().to_vec(),
        };
        let url = visit.url.as_str();
        let good = |body: &str| Ok(page(200, "", body));
        if url.ends_with("ObtineRecipisa?numefisier=1100000001.pdf") {
            return good("%PDF-1.4 recipisa");
        }
        if url.contains("StareD112") {
            return good(
                "Documente depuse <tr><td>1100000001</td><td>D300</td><td>Documentul este valid.</td><td>INTERNT-1100000001-2026</td><td><a href='ObtineRecipisa'>r</a></td></tr>",
            );
        }
        assert!(visit.cookies.contains("MRHSession=intrat"), "{url}");
        if url.contains("listaMesaje?zile=1&") || url.ends_with("listaMesaje?zile=1") {
            return good(r#"{"titlu":"L","eroare":"Nu exista mesaje"}"#);
        }
        if url.contains("listaMesaje") {
            return good(
                r#"{"titlu":"L","mesaje":[{"id":"7","tip":"RECIPISA","detalii":"tip D300","cif":"98765438"},
                {"id":"8","tip":"RECIPISA","detalii":"recipisa tip D112","cif":"98765438"},{"id":"9","cif":"1"}]}"#,
            );
        }
        if url.contains("descarcare") {
            return good("%PDF-1.4 mesaj");
        }
        if url.ends_with("/WAS6DUS/") {
            return good("<form action=\"/WAS6DUS/displayFile.do\">");
        }
        assert!(url.ends_with("displayFile.do"), "{url}");
        let body = String::from_utf8_lossy(&visit.sent.unwrap().1).into_owned();
        self.0.sent.lock().unwrap().push(body);
        match self.0.next.lock().unwrap().pop() {
            Some("rupt") => Err(Error::Unanswered("timp depășit".into())),
            Some("afara") => Ok(page(302, "/my.policy", "")),
            Some(other) => good(other),
            None => good("a fost depus cu succes. Indexul este <b>1100000001</b>"),
        }
    }
}

struct Office {
    data: tempfile::TempDir,
    seen: Arc<Noted>,
    filings: Arc<Filings>,
    tool: AnafTool,
    companies: Shared,
}

/// What a user sees of a row now.
fn seen(desk: &Desk, id: i64) -> Seen {
    let row = desk.ledger.filing(id).unwrap();
    Seen {
        digest: row.digest,
        signed: row.signed,
        signer: row.signer,
        sent: row.sent,
    }
}

/// The yes of a user for that.
fn yes(seen: Seen) -> Sending {
    Sending {
        certificate: "POPESCU".into(),
        agreed: true,
        again: false,
        seen,
    }
}

fn send(desk: &mut Desk, id: i64, certificate: &str) -> Result<Filing> {
    let mut yes = yes(seen(desk, id));
    yes.certificate = certificate.into();
    desk.send(id, &yes)
}

fn send_again(desk: &mut Desk, id: i64) -> Result<Filing> {
    let mut yes = yes(seen(desk, id));
    yes.again = true;
    desk.send(id, &yes)
}

fn certificate() -> Certificate {
    let holder = der::holder(POPESCU).unwrap();
    Certificate {
        id: "POPESCU".into(),
        name: holder.name,
        issuer: holder.issuer,
        until: holder.until,
        valid: true,
        der: POPESCU.to_vec(),
        number: 1,
    }
}

impl Office {
    fn new() -> Office {
        let data = tempfile::tempdir().unwrap();
        let mut companies = Companies::open(data.path()).unwrap();
        let admin = Actor {
            name: "ADMIN".into(),
            admin: true,
            confirmed: true,
        };
        let company = Company {
            name: "Exemplu SRL".into(),
            tax_code: "RO98765438".into(),
            ..Company::default()
        };
        companies.create(&admin, &company).unwrap();
        let (makers, release) = Makers::new();
        let tool = AnafTool::with(data.path(), Kit::with(data.path(), makers, Some(release)));
        tool.prepare(Some("D300".into()));
        assert_eq!(wait(&tool.kit).error, "");
        // Number 1 is Popescu; number 2 signs with something else.
        let chain = [POPESCU, b"\x30\x01\x00"].concat();
        let hex: String = chain.iter().map(|b| format!("{b:02x}")).collect();
        fs::write(tool.kit.dist().join("1.hex"), hex).unwrap();
        fs::write(tool.kit.dist().join("2.hex"), "0482").unwrap();
        let seen = Arc::new(Noted::default());
        let anaf = || Box::new(Anaf(seen.clone()));
        let filings = Arc::new(Filings {
            visits: Visits::new((anaf(), anaf())),
            certificates: Box::new(|| {
                let wrong = Certificate {
                    id: "ALTUL".into(),
                    number: 2,
                    ..certificate()
                };
                let late = Certificate {
                    id: "EXPIRAT".into(),
                    valid: false,
                    ..certificate()
                };
                Ok(vec![certificate(), wrong, late])
            }),
            within_reach: || true,
            shelf: Mutex::default(),
            extra: data.path().join(EXTRA),
            listed: Mutex::default(),
        });
        fs::create_dir_all(data.path().join("0001/declaratii")).unwrap();
        Office {
            data,
            seen,
            filings,
            tool,
            companies: Arc::new(Mutex::new(companies)),
        }
    }

    fn put(&self, name: &str, xml: &str) {
        let folder = self.data.path().join("0001/declaratii");
        fs::write(folder.join(format!("{name}.xml")), xml).unwrap();
    }

    fn desk(&self, near: bool, denied: &[&str]) -> Desk {
        self.desk_of("0001", near, denied)
    }

    fn desk_of(&self, code: &str, near: bool, denied: &[&str]) -> Desk {
        let user = Account {
            name: "ANA".into(),
            admin: denied.is_empty(),
            denied_screens: denied.iter().map(|s| (*s).to_owned()).collect(),
            ..Account::default()
        };
        let companies = self.companies.lock().unwrap();
        Desk {
            companies: self.companies.clone(),
            filings: self.filings.clone(),
            tool: self.tool.clone(),
            company: companies.get(code).unwrap(),
            ledger: companies.ledger(code).unwrap(),
            folder: self.data.path().join(code).join("declaratii"),
            actor: Actor {
                name: user.name.clone(),
                admin: user.admin,
                confirmed: false,
            },
            user: Arc::new(user),
            near,
        }
    }

    /// A desk with the declarations of these months, and the numbers of their rows.
    fn with(&self, months: &[u32]) -> (Desk, Vec<i64>) {
        for month in months {
            self.put(&format!("D300_98765438_2026-{month:02}"), &d300(*month));
        }
        let mut desk = self.desk(true, &[]);
        desk.scan().unwrap();
        let ids = desk
            .ledger
            .filings()
            .unwrap()
            .iter()
            .map(|f| f.id)
            .collect();
        (desk, ids)
    }

    /// A second company with the same tax code.
    fn copy(&self) {
        let copy = Company {
            name: "Exemplu SRL - copie".into(),
            tax_code: "98765438".into(),
            ..Company::default()
        };
        let admin = Actor {
            name: "ADMIN".into(),
            admin: true,
            confirmed: true,
        };
        let mut companies = self.companies.lock().unwrap();
        companies.create(&admin, &copy).unwrap();
    }

    fn sent(&self) -> usize {
        self.seen.sent.lock().unwrap().len()
    }
}

#[test]
fn a_declaration_goes_the_whole_way_with_one_certificate() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[3, 4]);
    let mut no = yes(seen(&desk, ids[0]));
    no.agreed = false;
    assert!(desk.send(ids[0], &no).is_err());
    assert_eq!(office.sent(), 0);
    let filing = send(&mut desk, ids[0], "POPESCU").unwrap();
    assert_eq!(
        (filing.state, filing.receipt_id.as_str()),
        (Stage::Waiting, "1100000001")
    );
    assert_eq!(
        (filing.signer.as_str(), filing.sent_by.as_str()),
        ("Popescu Ana", "ANA")
    );
    let sent = office.seen.sent.lock().unwrap()[0].clone();
    assert!(
        sent.contains("/ByteRange") && sent.contains("D300_98765438_2026-04.pdf"),
        "{sent}"
    );
    assert!(desk.folder.join("depuse/1100000001.pdf").is_file());

    // A second one does not ask for the PIN again, and the first does not go twice.
    send(&mut desk, ids[1], "POPESCU").unwrap();
    assert_eq!(office.seen.entered.load(Ordering::Relaxed), 1);
    assert!(send(&mut desk, ids[0], "POPESCU").is_err());
    assert_eq!(office.sent(), 2);

    let filing = desk.state(ids[0]).unwrap();
    assert!(
        filing.state == Stage::Accepted && filing.receipt,
        "{filing:?}"
    );
    let (number, pdf) = desk.ledger.filing_receipt(ids[0]).unwrap().unwrap();
    assert_eq!(
        (number.as_str(), &pdf[..]),
        ("1100000001", &b"%PDF-1.4 recipisa"[..])
    );
    // The look into the folder after that changes nothing.
    desk.scan().unwrap();
    assert_eq!(desk.filing(ids[0]).unwrap().state, Stage::Accepted);
    // No yes sends one again that has arrived.
    assert!(send_again(&mut desk, ids[0]).is_err());
    assert_eq!(office.sent(), 2);
}

#[test]
fn what_the_validator_refuses_or_another_certificate_signs_is_not_sent() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[13, 5]);
    let rows = desk.ledger.filings().unwrap();
    let of = |month: &str| rows.iter().find(|f| f.name.ends_with(month)).unwrap().id;
    let refused = send(&mut desk, of("13"), "POPESCU").unwrap();
    assert_eq!(
        (refused.state, refused.document.as_str()),
        (Stage::Errors, "E: luna")
    );
    let error = send(&mut desk, of("05"), "ALTUL").unwrap_err();
    assert!(error.to_string().contains("alt certificat"), "{error}");
    assert!(!desk.folder.join("D300_98765438_2026-05.pdf").exists());
    // What did not work costs nothing of what was there.
    let xml = fs::read_to_string(desk.folder.join("D300_98765438_2026-05.xml")).unwrap();
    assert_eq!(xml, d300(5));
    desk.scan().unwrap();
    assert_eq!(desk.ledger.filings().unwrap().len(), 2);
    for wrong in ["EXPIRAT", "", "NUEXISTA"] {
        assert!(send(&mut desk, ids[0], wrong).is_err(), "{wrong}");
    }
    assert_eq!(
        (office.sent(), office.seen.entered.load(Ordering::Relaxed)),
        (0, 0)
    );
}

#[test]
fn a_cut_connection_leaves_a_declaration_that_only_a_person_sends_again() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[3]);
    office.seen.next.lock().unwrap().push("rupt");
    let filing = send(&mut desk, ids[0], "POPESCU").unwrap();
    assert_eq!(filing.state, Stage::Unsure);
    assert!(
        filing.document.contains("Verificați în SPV"),
        "{}",
        filing.document
    );
    let error = send(&mut desk, ids[0], "POPESCU").unwrap_err();
    assert!(error.to_string().contains("numai dacă lipsește"), "{error}");
    assert_eq!(office.sent(), 1);
    // Only the sending that the user has seen: another one can have come between.
    let mut other = yes(seen(&desk, ids[0]));
    other.again = true;
    other.seen.sent = "2026-01-01 10:00:00".into();
    let stale = desk.send(ids[0], &other);
    assert!(stale.unwrap_err().to_string().contains("Între timp"));
    let filing = send_again(&mut desk, ids[0]).unwrap();
    assert_eq!((filing.state, office.sent()), (Stage::Waiting, 2));
}

#[test]
fn a_visit_that_is_over_asks_for_the_certificate_once_more() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[3, 4]);
    let next = |answer| office.seen.next.lock().unwrap().push(answer);
    // Turned away right after coming in: nothing went out, so nothing is written down.
    next("afara");
    assert!(send(&mut desk, ids[0], "POPESCU").is_err());
    assert_eq!(desk.filing(ids[0]).unwrap().state, Stage::Signed);
    send(&mut desk, ids[0], "POPESCU").unwrap();
    assert_eq!(office.seen.entered.load(Ordering::Relaxed), 2);
    next("afara");
    let filing = send(&mut desk, ids[1], "POPESCU").unwrap();
    assert_eq!(filing.state, Stage::Waiting);
    assert_eq!(office.seen.entered.load(Ordering::Relaxed), 3);
    // A page that nobody knows is no success.
    let (mut desk, all) = office.with(&[5]);
    let new = *all.iter().find(|id| !ids.contains(id)).unwrap();
    next("<html>Pagina noua</html>");
    let filing = send(&mut desk, new, "POPESCU").unwrap();
    assert_eq!(
        (filing.state, filing.receipt_id.as_str()),
        (Stage::Unsure, "")
    );
}

#[test]
fn a_check_does_not_cost_the_signature_of_the_same_declaration() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[3]);
    let filing = desk.filing(ids[0]).unwrap();
    desk.checked(&filing, Some(&certificate())).unwrap();
    assert_eq!(desk.filing(ids[0]).unwrap().state, Stage::Signed);
    let (folder, name) = (desk.folder.clone(), filing.name.clone());
    // Neither does it cost the attachment of a yearly statement.
    let zip = folder.join(format!("{name}.zip"));
    fs::write(&zip, b"PK\x03\x04 note").unwrap();
    desk.scan().unwrap();
    let signed = desk.filing(ids[0]).unwrap();
    desk.checked(&signed, None).unwrap();
    assert_eq!(fs::read(&zip).unwrap(), b"PK\x03\x04 note");
    let again = |xml: &str| {
        desk.tool
            .check(&folder, &name, xml, Wish::Pdf(None))
            .unwrap()
    };
    assert!(again(&d300(3)).accepted);
    assert!(is_signed(
        &fs::read(folder.join(format!("{name}.pdf"))).unwrap()
    ));
    // Another content is another declaration.
    again(&d300(3).replace("luna=\"3\"", "luna=\"3\" x=\"1\""));
    assert!(!is_signed(
        &fs::read(folder.join(format!("{name}.pdf"))).unwrap()
    ));
}

#[test]
fn salaries_and_certificates_are_not_for_everybody() {
    let office = Office::new();
    office.put(
        "D112_98765438_2026-03",
        r#"<a xmlns="mfp:anaf:dgti:declaratie_unica:v8" luna_r="3" an_r="2026"><b cif="98765438"/></a>"#,
    );
    // The declaration of a company that is not here.
    office.put(
        "D300_98765446_2026-03",
        &d300(3).replace("98765438", "98765446"),
    );
    let (_, ids) = office.with(&[3]);
    assert_eq!(ids.len(), 2);
    let mut desk = office.desk(true, &["payroll"]);
    let rows = desk.listing().unwrap()["rows"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "D300");
    let hidden = desk.ledger.filings().unwrap();
    let hidden = hidden.iter().find(|f| f.kind == "D112").unwrap().id;
    assert!(desk.filing(hidden).is_err() && send(&mut desk, hidden, "POPESCU").is_err());
    let list = desk.messages("POPESCU", 60).unwrap();
    assert_eq!(
        list.messages.len(),
        1,
        "neither the receipt of D112 nor another company"
    );
    assert_eq!(desk.message("POPESCU", "7").unwrap(), b"%PDF-1.4 mesaj");
    for other in ["8", "9"] {
        assert!(desk.message("POPESCU", other).is_err());
    }

    // From another computer the token of this one is out of reach, and its folders unseen.
    let mut far = office.desk(false, &["payroll"]);
    let listing = far.listing().unwrap();
    assert_eq!(
        (
            listing["certificates"].as_bool(),
            listing["folder"].as_str()
        ),
        (Some(false), Some(""))
    );
    let own = far
        .ledger
        .filings()
        .unwrap()
        .iter()
        .find(|f| f.kind == "D300")
        .unwrap()
        .id;
    assert!(send(&mut far, own, "POPESCU").is_err() && far.messages("POPESCU", 60).is_err());
    assert_eq!(office.sent(), 0);
}

#[test]
fn another_folder_gives_only_the_declarations_of_the_company() {
    let office = Office::new();
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("d300 martie.xml"), d300(3)).unwrap();
    fs::write(
        other.path().join("strain.xml"),
        d300(4).replace("98765438", "1"),
    )
    .unwrap();
    assert!(office.filings.choose_extra("dosar").is_err());
    office
        .filings
        .choose_extra(&other.path().to_string_lossy())
        .unwrap();
    let (desk, ids) = office.with(&[]);
    assert_eq!(ids.len(), 1);
    assert_eq!(desk.filing(ids[0]).unwrap().name, "d300 martie");
    office.filings.choose_extra("").unwrap();
    assert_eq!(office.with(&[]).1.len(), 0);
}

#[test]
fn the_same_declaration_does_not_go_from_a_second_folder_or_a_copy_of_the_company() {
    let office = Office::new();
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("d300 martie.xml"), d300(3)).unwrap();
    let extra = other.path().to_string_lossy().into_owned();
    office.filings.choose_extra(&extra).unwrap();
    office.copy();
    let (mut desk, ids) = office.with(&[3]);
    // The two files are one declaration, and so one row.
    assert_eq!(ids.len(), 1, "{ids:?}");
    let mut copy = office.desk_of("0002", true, &[]);
    copy.scan().unwrap();
    let row = copy.ledger.filings().unwrap()[0].id;
    send(&mut desk, ids[0], "POPESCU").unwrap();
    for error in [
        send(&mut desk, ids[0], "POPESCU").unwrap_err(),
        send(&mut copy, row, "POPESCU").unwrap_err(),
    ] {
        assert!(error.to_string().contains("deja depusă"), "{error}");
    }
    assert_eq!(office.sent(), 1);
    // Also when the first one was made anew since then.
    let first = desk.filing(ids[0]).unwrap().name;
    let other_variant = d300(3).replace("luna=\"3\"", "luna=\"3\" x=\"1\"");
    let own = desk.folder.join(format!("{first}.xml"));
    let own = if own.is_file() {
        own
    } else {
        other.path().join(format!("{first}.xml"))
    };
    fs::write(own, other_variant).unwrap();
    let _ = fs::remove_file(desk.folder.join(format!("{first}.pdf")));
    desk.scan().unwrap();
    let error = send(&mut desk, ids[0], "POPESCU").unwrap_err();
    assert!(error.to_string().contains("deja depusă"), "{error}");
    assert_eq!(office.sent(), 1);
    // Another declaration of the copy goes.
    fs::write(other.path().join("d300 aprilie.xml"), d300(4)).unwrap();
    copy.scan().unwrap();
    let rows = copy.ledger.filings().unwrap();
    let new = rows.iter().find(|f| f.name == "d300 aprilie").unwrap().id;
    send(&mut copy, new, "POPESCU").unwrap();
    assert_eq!(office.sent(), 2);
}

#[test]
fn a_company_and_its_copy_at_the_same_time_send_a_declaration_once() {
    for _ in 0..3 {
        let office = Office::new();
        let other = tempfile::tempdir().unwrap();
        fs::write(other.path().join("d300 martie.xml"), d300(3)).unwrap();
        let extra = other.path().to_string_lossy().into_owned();
        office.filings.choose_extra(&extra).unwrap();
        office.copy();
        let mut desks = ["0001", "0002"].map(|code| office.desk_of(code, true, &[]));
        for desk in &mut desks {
            desk.scan().unwrap();
        }
        let sent = std::thread::scope(|threads| {
            let runs = desks.each_mut().map(|desk| {
                threads.spawn(move || {
                    let id = desk.ledger.filings().unwrap()[0].id;
                    send(desk, id, "POPESCU").is_ok()
                })
            });
            runs.map(|run| run.join().unwrap())
        });
        assert_eq!(
            (sent.iter().filter(|ok| **ok).count(), office.sent()),
            (1, 1)
        );
    }
}

#[test]
fn the_number_of_another_declaration_is_not_taken() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[3]);
    let xml = d300(3).replace("d300", "d394").replace("300", "394");
    office.put("D394_98765438_2026-03", &xml);
    desk.scan().unwrap();
    let rows = desk.ledger.filings().unwrap();
    let d394 = rows.iter().find(|f| f.kind == "D394").unwrap().id;
    let actor = desk.actor.clone();
    for id in [d394, ids[0]] {
        desk.ledger
            .filing_numbers(&actor, id, "1100000001", "")
            .unwrap();
    }
    let error = desk.state(d394).unwrap_err();
    assert!(error.to_string().contains("D300, nu D394"), "{error}");
    let filing = desk.filing(d394).unwrap();
    assert!(filing.state == Stage::Waiting && !filing.receipt);
    assert_eq!(desk.state(ids[0]).unwrap().state, Stage::Accepted);
}

#[test]
fn what_stops_every_declaration_says_so() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[3]);
    for error in [
        send(&mut desk, ids[0], "NUEXISTA").unwrap_err(),
        send(&mut desk, ids[0], "ALTUL").unwrap_err(),
    ] {
        assert!(matches!(error, Error::Halts(_)), "{error:?}");
    }
}

/// The files of a company beside its books, as somebody copies a folder.
fn copied(from: &FilePath, to: &FilePath) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        if entry.path().is_file() {
            fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
}

#[test]
fn a_copy_of_the_company_does_not_close_the_way_of_an_unsure_declaration() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[3]);
    office.seen.next.lock().unwrap().push("rupt");
    let filing = send(&mut desk, ids[0], "POPESCU").unwrap();
    assert_eq!(filing.state, Stage::Unsure);
    let admin = Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    };
    let companies = office.companies.clone();
    companies
        .lock()
        .unwrap()
        .copy(&admin, "0001", "Exemplu SRL - copie")
        .unwrap();
    copied(&desk.folder, &office.data.path().join("0002/declaratii"));
    let mut copy = office.desk_of("0002", true, &[]);
    copy.scan().unwrap();
    let row = copy.ledger.filings().unwrap()[0].clone();
    assert_eq!(row.state, Stage::Unsure);
    // Both hold the same sending. The person has looked in SPV: it is not there. Sendings are told
    // apart by their second, and a fast computer would do the next one in the same.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let filing = send_again(&mut desk, ids[0]).unwrap();
    assert_eq!((filing.state, office.sent()), (Stage::Waiting, 2));
    // That one is new for the copy, and it has arrived.
    let error = send_again(&mut copy, row.id).unwrap_err();
    assert!(error.to_string().contains("deja depusă din"), "{error}");
    assert_eq!(office.sent(), 2);
}

#[test]
fn an_unsure_sending_from_another_place_is_a_question() {
    let office = Office::new();
    office.copy();
    let (mut desk, ids) = office.with(&[3]);
    copied(&desk.folder, &office.data.path().join("0002/declaratii"));
    office.seen.next.lock().unwrap().push("rupt");
    send(&mut desk, ids[0], "POPESCU").unwrap();
    let mut copy = office.desk_of("0002", true, &[]);
    copy.scan().unwrap();
    let row = copy.ledger.filings().unwrap()[0].id;
    let error = send(&mut copy, row, "POPESCU").unwrap_err();
    assert!(
        matches!(&error, Error::Confirm(question) if question.contains("nesigură din societatea 0001")),
        "{error:?}"
    );
    assert_eq!(office.sent(), 1);
    copy.actor.confirmed = true;
    send(&mut copy, row, "POPESCU").unwrap();
    assert_eq!(office.sent(), 2);
}

#[test]
fn a_check_does_not_cost_a_pdf_that_somebody_signed() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[3]);
    let filing = desk.filing(ids[0]).unwrap();
    desk.checked(&filing, Some(&certificate())).unwrap();
    // The XML is made anew, and the PDF that was signed comes back after it.
    let xml = desk.folder.join(format!("{}.xml", filing.name));
    fs::write(&xml, d300(3).replace("luna=\"3\"", "luna=\"3\" x=\"1\"")).unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let file = fs::File::options().append(true).open(&xml).unwrap();
    file.set_modified(old).unwrap();
    desk.scan().unwrap();
    let row = desk.filing(ids[0]).unwrap();
    assert!(row.conflict && !row.signed, "{row:?}");
    desk.checked(&row, None).unwrap();
    let signed = |desk: &Desk| {
        let folders = fs::read_dir(&desk.folder).unwrap().flatten();
        let places = folders.map(|e| e.path().join(format!("{}.pdf", filing.name)));
        places
            .filter(|p| fs::read(p).is_ok_and(|pdf| is_signed(&pdf)))
            .count()
    };
    assert_eq!(signed(&desk), 1, "it stands in a folder of its own");
    let row = desk.filing(ids[0]).unwrap();
    assert!(row.conflict, "a person still has to choose");
    assert!(send(&mut desk, ids[0], "POPESCU").is_err());
    // The signature of the new one is the choice.
    desk.checked(&row, Some(&certificate())).unwrap();
    let row = desk.filing(ids[0]).unwrap();
    assert!(row.signed && !row.conflict, "{row:?}");
    assert_eq!(signed(&desk), 1);
}

#[test]
fn the_yes_for_one_content_does_not_send_another() {
    let office = Office::new();
    office.put("Decont", &d300(5));
    let mut desk = office.desk(true, &[]);
    desk.scan().unwrap();
    let id = desk.ledger.filings().unwrap()[0].id;
    let shown = yes(seen(&desk, id));
    // Another program writes the next month under the same name.
    office.put("Decont", &d300(6));
    let error = desk.send(id, &shown).unwrap_err();
    assert!(error.to_string().contains("s-a schimbat"), "{error}");
    // The dialog said that it would be signed now, and somebody has signed it meanwhile.
    let shown = yes(seen(&desk, id));
    let filing = desk.filing(id).unwrap();
    desk.checked(&filing, Some(&certificate())).unwrap();
    assert!(desk.send(id, &shown).is_err());
    assert_eq!(office.sent(), 0);
    send(&mut desk, id, "POPESCU").unwrap();
    assert_eq!(office.sent(), 1);
}

/// The advice of the conflict: "dacă PDF-ul este cel bun, ștergeți XML-ul din dosar", followed
/// after a "Validez" on the row.
#[test]
fn the_signed_pdf_is_the_choice_when_the_xml_is_removed_after_a_check() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[3]);
    let filing = desk.filing(ids[0]).unwrap();
    desk.checked(&filing, Some(&certificate())).unwrap();
    let first = desk.filing(ids[0]).unwrap().digest;
    let xml = desk.folder.join(format!("{}.xml", filing.name));
    fs::write(&xml, d300(3).replace("luna=\"3\"", "luna=\"3\" x=\"1\"")).unwrap();
    let at = |path: &FilePath, time: std::time::SystemTime| {
        let file = fs::File::options().append(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    };
    let now = std::time::SystemTime::now();
    at(&xml, now - std::time::Duration::from_secs(3600));
    desk.scan().unwrap();
    let row = desk.filing(ids[0]).unwrap();
    assert!(row.conflict && !row.signed, "{row:?}");
    desk.checked(&row, None).unwrap();
    // The check is a minute after the signature. The stand-in for the tool only copies the XML
    // for `-p`; the real one makes the official PDF with the XML inside, as here.
    let made = desk.folder.join(format!("{}.pdf", filing.name));
    assert!(made.is_file(), "the check has made its PDF");
    let inside = fs::read_to_string(&xml).unwrap();
    let unsigned = format!(
        "%PDF-1.4\n3 0 obj<</F({}.xml)>>endobj\n4 0 obj<</Type/EmbeddedFile>>stream\n{inside}\nendstream endobj\n",
        filing.name
    );
    fs::write(&made, unsigned).unwrap();
    at(&made, now + std::time::Duration::from_secs(60));
    desk.scan().unwrap();
    assert!(desk.filing(ids[0]).unwrap().conflict);
    fs::remove_file(&xml).unwrap();
    desk.scan().unwrap();
    let row = desk.filing(ids[0]).unwrap();
    // "Depun la ANAF" on the row as it stands now.
    let went = send(&mut desk, ids[0], "POPESCU").map(|filing| filing.state);
    let other = office
        .seen
        .sent
        .lock()
        .unwrap()
        .iter()
        .any(|body| body.contains("x=\"1\""));
    assert!(
        row.signed && row.digest == first,
        "the row: signed {}, conflict {}, state {:?}, the content of the signed PDF {}, its PDF {:?}; \
         then sent: {went:?}, the removed content went to ANAF: {other}",
        row.signed,
        row.conflict,
        row.state,
        row.digest == first,
        row.pdf_path
    );
}

/// A number typed for one that was handed in elsewhere; ANAF found errors, and the validator
/// of this computer refuses the file too.
#[test]
fn a_faulty_one_that_the_validator_refuses_does_not_look_sent() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[13]);
    let actor = desk.actor.clone();
    desk.ledger
        .filing_numbers(&actor, ids[0], "1100000001", "")
        .unwrap();
    let sending = desk.ledger.filing(ids[0]).unwrap().sending.unwrap();
    let stand = anaf::Stand {
        receipt_id: "1100000001".into(),
        kind: "D300".into(),
        verdict: anaf::Verdict::Faulty,
        said: "Documentul are erori de validare.".into(),
        registered: String::new(),
        receipt: false,
    };
    desk.ledger.filing_stands(sending, &stand).unwrap();
    assert_eq!(desk.filing(ids[0]).unwrap().state, Stage::Faulty);
    let answer = send_again(&mut desk, ids[0]);
    assert_eq!(office.sent(), 0);
    // filings.js:433 takes every answer with the state "faulty" for "a fost depusă."
    assert!(
        !matches!(&answer, Ok(row) if row.state == Stage::Faulty),
        "the answer is the row as it was: {:?}",
        answer.map(|row| (row.state, row.document, row.sent))
    );
}

/// The copy of the company holds the same unsure sending, and there somebody wrote its number.
#[test]
fn what_the_copy_learned_about_the_same_sending_counts() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[3]);
    office.seen.next.lock().unwrap().push("rupt");
    let filing = send(&mut desk, ids[0], "POPESCU").unwrap();
    assert_eq!(filing.state, Stage::Unsure);
    let admin = Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    };
    let companies = office.companies.clone();
    companies
        .lock()
        .unwrap()
        .copy(&admin, "0001", "Exemplu SRL - copie")
        .unwrap();
    copied(&desk.folder, &office.data.path().join("0002/declaratii"));
    let mut copy = office.desk_of("0002", true, &[]);
    copy.scan().unwrap();
    let row = copy.ledger.filings().unwrap()[0].clone();
    assert_eq!(row.state, Stage::Unsure);
    let actor = copy.actor.clone();
    copy.ledger
        .filing_numbers(&actor, row.id, "1100000001", "")
        .unwrap();
    assert_eq!(copy.state(row.id).unwrap().state, Stage::Accepted);
    let again = send_again(&mut desk, ids[0]);
    assert_eq!(
        (again.is_err(), office.sent()),
        (true, 1),
        "the same sending is known to have arrived"
    );
}

fn aside(desk: &Desk) -> Vec<PathBuf> {
    let folders = fs::read_dir(&desk.folder).unwrap().flatten();
    let ours = folders.filter(|e| e.file_name().to_string_lossy().starts_with("semnare-"));
    let files = ours.flat_map(|e| fs::read_dir(e.path()).unwrap().flatten());
    let pdfs = files.map(|e| e.path());
    pdfs.filter(|p| p.extension().is_some_and(|e| e == "pdf"))
        .collect()
}

/// Point 8: the PDF that went to ANAF is not set aside by a check of the next variant.
#[test]
fn a_sent_pdf_is_not_set_aside_by_the_check_of_the_next_variant() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[3]);
    let filing = send(&mut desk, ids[0], "POPESCU").unwrap();
    assert_eq!(filing.state, Stage::Waiting);
    let xml = desk.folder.join(format!("{}.xml", filing.name));
    let second = d300(3).replace("luna=\"3\"", "luna=\"3\" x=\"1\"");
    fs::write(&xml, &second).unwrap();
    desk.scan().unwrap();
    let row = desk.filing(ids[0]).unwrap();
    assert!(row.changed && !row.signed && !row.conflict, "{row:?}");
    desk.checked(&row, None).unwrap();
    assert_eq!(aside(&desk), Vec::<PathBuf>::new());
    let row = desk.filing(ids[0]).unwrap();
    assert!(
        row.changed && !row.conflict && !row.signed && row.state == Stage::Valid,
        "{row:?}"
    );
    // The second variant goes with its own signature, and the row is one.
    office
        .seen
        .next
        .lock()
        .unwrap()
        .push("a fost depus cu succes. Indexul este <b>1100000002</b>");
    let row = send_again(&mut desk, ids[0]).unwrap();
    assert_eq!(
        (row.state, row.receipt_id.as_str(), row.changed),
        (Stage::Waiting, "1100000002", false)
    );
    assert!(office.seen.sent.lock().unwrap()[1].contains("x=\"1\""));
    desk.scan().unwrap();
    let rows = desk.ledger.filings().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(aside(&desk), Vec::<PathBuf>::new());
    // The first variant comes back: its signed copy is the one in `depuse`.
    fs::write(&xml, d300(3)).unwrap();
    desk.scan().unwrap();
    let row = desk.filing(ids[0]).unwrap();
    assert!(
        row.changed
            && row.signed
            && !row.conflict
            && row.pdf_path.ends_with("depuse/1100000001.pdf"),
        "{row:?}"
    );
}

/// The window is open on the first variant, the XML is made anew, the first one is signed in
/// the window; the user takes the advice and removes the XML; then "Depun la ANAF".
#[test]
fn the_pdf_signed_in_the_window_goes_when_the_xml_is_removed() {
    let office = Office::new();
    let (mut desk, ids) = office.with(&[3]);
    let filing = desk.filing(ids[0]).unwrap();
    let at = |path: &FilePath, seconds: i64| {
        let now = std::time::SystemTime::now();
        let time = if seconds < 0 {
            now - std::time::Duration::from_secs(seconds.unsigned_abs())
        } else {
            now + std::time::Duration::from_secs(seconds.unsigned_abs())
        };
        let file = fs::File::options().append(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    };
    let window = desk.folder.join("semnare-20261231-120000-1");
    fs::create_dir(&window).unwrap();
    let copy = window.join(format!("{}.xml", filing.name));
    fs::write(&copy, d300(3)).unwrap();
    at(&copy, -3000);
    let xml = desk.folder.join(format!("{}.xml", filing.name));
    let second = d300(3).replace("luna=\"3\"", "luna=\"3\" x=\"1\"");
    fs::write(&xml, &second).unwrap();
    at(&xml, -2000);
    let hex: String = POPESCU.iter().map(|b| format!("{b:02x}")).collect();
    let signed = format!(
        "%PDF-1.4\n3 0 obj<</F({}.xml)>>endobj\n4 0 obj<</Type/EmbeddedFile>>stream\n{}\nendstream endobj\n5 0 obj<</Type/Sig/Cert<{hex}>/ByteRange[0 1 2 3]>>endobj",
        filing.name,
        d300(3)
    );
    let made = window.join(format!("{}.pdf", filing.name));
    fs::write(&made, signed).unwrap();
    at(&made, -1000);
    desk.scan().unwrap();
    let row = desk.filing(ids[0]).unwrap();
    assert!(row.conflict && !row.signed, "{row:?}");
    assert!(send(&mut desk, ids[0], "POPESCU").is_err());
    // "Validez" on the row, then the advice.
    desk.checked(&row, None).unwrap();
    assert!(desk.filing(ids[0]).unwrap().conflict);
    fs::remove_file(&xml).unwrap();
    desk.scan().unwrap();
    let row = desk.filing(ids[0]).unwrap();
    assert!(
        row.signed && !row.conflict && row.pdf_path == made,
        "{row:?}"
    );
    let went = send(&mut desk, ids[0], "POPESCU").unwrap();
    assert_eq!(went.state, Stage::Waiting);
    let sent = office.seen.sent.lock().unwrap().clone();
    assert!(sent.len() == 1 && !sent[0].contains("x=\"1\""), "{sent:?}");
    desk.scan().unwrap();
    let rows = desk.ledger.filings().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(
        rows[0].state == Stage::Waiting && !rows[0].changed && !rows[0].conflict,
        "{:?}",
        rows[0]
    );
}

/// A form of ANAF as Reader saves it after "Validare": a cross-reference, and the attached files.
fn form(attached: &[(&str, &str)]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut places = Vec::new();
    let mut put = |out: &mut Vec<u8>, body: String| {
        places.push(out.len());
        out.extend(format!("{} 0 obj\n{body}\nendobj\n", places.len()).bytes());
    };
    put(&mut out, "<</Type/Catalog/Names 2 0 R>>".into());
    put(&mut out, "<</EmbeddedFiles 3 0 R>>".into());
    let names: Vec<String> = (0..attached.len())
        .map(|at| format!("({at}) {} 0 R", 4 + 2 * at))
        .collect();
    put(&mut out, format!("<</Names[{}]>>", names.join(" ")));
    for (at, (name, content)) in attached.iter().enumerate() {
        let stream = 5 + 2 * at;
        put(&mut out, format!("<</F({name})/EF<</F {stream} 0 R>>>>"));
        let length = content.len();
        put(
            &mut out,
            format!("<</Length {length}>>stream\n{content}\nendstream"),
        );
    }
    let start = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", places.len() + 1).bytes());
    for place in &places {
        out.extend(format!("{place:010} 00000 n \n").bytes());
    }
    let size = places.len() + 1;
    out.extend(
        format!("trailer\n<</Size {size}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n").bytes(),
    );
    out
}

impl Office {
    /// Where "Generare PDF" lays out the form of a month, here with this content, written some
    /// seconds from now.
    fn form(&self, bytes: &[u8], seconds: u64) -> PathBuf {
        let folder = self
            .data
            .path()
            .join("0001/declaratii/formulare/D300/Martie2026");
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("D300_98765438_2026_03.pdf");
        fs::write(&path, bytes).unwrap();
        let at = std::time::SystemTime::now() + std::time::Duration::from_secs(seconds);
        let file = fs::File::options().append(true).open(&path).unwrap();
        file.set_modified(at).unwrap();
        path
    }
}

#[test]
fn a_form_is_signed_from_its_attachment_and_stays_as_it_is() {
    let office = Office::new();
    let typed = d300(3).replace("luna=\"3\"", "luna=\"3\" x=\"form\"");
    let bytes = form(&[("D300.xml", &typed), ("acte.zip", "PK\u{3}\u{4} acte")]);
    let path = office.form(&bytes, 0);
    let mut desk = office.desk(true, &[]);
    desk.scan().unwrap();
    let row = desk.ledger.filings().unwrap().remove(0);
    assert_eq!(
        (row.name.as_str(), row.state, row.signed),
        ("D300_98765438_2026-03", Stage::Valid, false)
    );
    desk.checked(&row, Some(&certificate())).unwrap();
    // The result stands where that of any declaration does.
    let made = desk.folder.join("D300_98765438_2026-03.pdf");
    let signed = fs::read(&made).unwrap();
    assert!(is_signed(&signed) && String::from_utf8_lossy(&signed).contains("x=\"form\""));
    let zip = fs::read(made.with_extension("zip")).unwrap();
    assert_eq!(zip, b"PK\x03\x04 acte");
    assert_eq!(fs::read(&path).unwrap(), bytes, "the form is not touched");
    let rows = desk.ledger.filings().unwrap();
    assert!(
        rows.len() == 1 && rows[0].signed && rows[0].pdf_path == made,
        "{rows:?}"
    );
    let went = send(&mut desk, row.id, "POPESCU").unwrap();
    assert_eq!(went.state, Stage::Waiting);
    assert!(office.seen.sent.lock().unwrap()[0].contains("x=\"form\""));
}

#[test]
fn the_amounts_that_go_are_those_of_the_form_as_it_is_now() {
    let office = Office::new();
    let of = |sum: &str| d300(3).replace("luna=\"3\"", &format!("luna=\"3\" x=\"{sum}\""));
    office.form(&form(&[("D300.xml", &of("vechi"))]), 0);
    let mut desk = office.desk(true, &[]);
    desk.scan().unwrap();
    let row = desk.ledger.filings().unwrap().remove(0);
    desk.checked(&row, Some(&certificate())).unwrap();
    // Unlocked in Reader, changed and validated again, after it was signed here.
    office.form(&form(&[("D300.xml", &of("nou"))]), 60);
    desk.scan().unwrap();
    let row = desk.filing(row.id).unwrap();
    assert!(!row.signed && !row.conflict, "{row:?}");
    let went = send(&mut desk, row.id, "POPESCU").unwrap();
    assert_eq!(went.state, Stage::Waiting);
    let sent = office.seen.sent.lock().unwrap().clone();
    assert!(
        sent.len() == 1 && sent[0].contains("x=\"nou\"") && !sent[0].contains("vechi"),
        "{sent:?}"
    );
}

#[test]
fn a_form_that_somebody_works_on_or_that_cannot_be_read_holds_back_the_older_copy() {
    let office = Office::new();
    office.form(&form(&[("D300.xml", &d300(3))]), 0);
    let mut desk = office.desk(true, &[]);
    desk.scan().unwrap();
    let id = desk.ledger.filings().unwrap()[0].id;
    let row = desk.filing(id).unwrap();
    desk.checked(&row, Some(&certificate())).unwrap();

    // Saved over, with nothing attached any more.
    office.form(&unlocked(), 60);
    let error = send(&mut desk, id, "POPESCU").unwrap_err().to_string();
    assert!(error.contains("nu este validat"), "{error}");
    let row = desk.filing(id).unwrap();
    assert!(desk.checked(&row, None).is_err());
    assert!(
        desk.listing().unwrap()["unread"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Cut off while it was saved.
    let whole = form(&[("D300.xml", &d300(3))]);
    office.form(&whole[..whole.len() - 30], 120);
    let error = send(&mut desk, id, "POPESCU").unwrap_err().to_string();
    assert!(error.contains("nu poate fi citit"), "{error}");
    let unread = desk.listing().unwrap()["unread"].clone();
    assert_eq!(unread[0]["file"], "D300_98765438_2026_03.pdf", "{unread}");
    assert_eq!(office.sent(), 0);

    // Taken out of the folder, what was signed goes.
    fs::remove_dir_all(desk.folder.join("formulare")).unwrap();
    let went = send(&mut desk, id, "POPESCU").unwrap();
    assert_eq!((went.state, office.sent()), (Stage::Waiting, 1));
}

/// A form that somebody has unlocked and saved: one more revision, and nothing attached.
fn unlocked() -> Vec<u8> {
    let mut out = form(&[]);
    let previous = out.windows(5).position(|w| w == b"xref\n").unwrap();
    let start = out.len();
    let trailer = format!("<</Size 4/Root 1 0 R/Prev {previous}>>");
    out.extend(format!("xref\n0 0\ntrailer\n{trailer}\nstartxref\n{start}\n%%EOF\n").bytes());
    out
}

/// The yearly ones and the correction of 100: their rows and their forms are not named by the
/// month of a file.
#[test]
fn an_unlocked_form_holds_back_the_older_copy_of_every_kind() {
    let office = Office::new();
    let cases = [
        ("D101", "2026", "D101_2026", "Decembrie", 12),
        ("D107", "2026", "D107_2026", "Decembrie", 12),
        ("D177", "2026", "D177_2026", "Decembrie", 12),
        ("D205", "2026", "D205_2026", "Decembrie", 12),
        ("D392", "2026", "D392_98765438_2026-12", "Decembrie", 12),
        ("S1005", "2026", "S1005_98765438_2026-12", "Decembrie", 12),
        ("D710", "2026-03", "D710_2026-03", "Martie", 3),
    ];
    let xml = |kind: &str, month: u32| {
        let schema = kind.to_ascii_lowercase();
        format!(
            r#"<a xmlns="mfp:anaf:dgti:{schema}:declaratie:v1" luna="{month}" an="2026" cui="98765438"/>"#
        )
    };
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    for (kind, _, name, month, number) in cases {
        office.put(name, &xml(kind, number));
        let folder = format!("0001/declaratii/formulare/{kind}/{month}2026");
        let folder = office.data.path().join(folder);
        fs::create_dir_all(&folder).unwrap();
        // The correction fills the form of 100, and goes by its name.
        let shown = if kind == "D710" { "D100" } else { kind };
        let path = folder.join(format!("{shown}_98765438_2026_{number:02}.pdf"));
        fs::write(&path, unlocked()).unwrap();
        let file = fs::File::options().append(true).open(&path).unwrap();
        file.set_modified(later).unwrap();
    }
    office.put("D100_2026-03", &xml("D100", 3));
    let mut desk = office.desk(true, &[]);
    desk.scan().unwrap();
    let rows = desk.ledger.filings().unwrap();
    assert_eq!(rows.len(), cases.len() + 1, "{rows:?}");
    for (kind, period, ..) in cases {
        let row = rows.iter().find(|f| f.kind == kind).unwrap();
        assert_eq!(row.period, period, "{kind}");
        let error = send(&mut desk, row.id, "POPESCU").unwrap_err().to_string();
        assert!(error.contains("nu este validat"), "{kind}: {error}");
    }
    // The form of the correction is not that of the declaration which it corrects.
    let corrected = rows.iter().find(|f| f.kind == "D100").unwrap();
    assert!(desk.form_in_the_way(corrected).is_ok());
    assert_eq!(office.sent(), 0);
}

/// The form, signed in Reader: one more revision, with a signature of all before it.
fn signed_in_reader(form: &[u8]) -> Vec<u8> {
    let previous = form.windows(5).position(|w| w == b"xref\n").unwrap();
    let hex: String = POPESCU.iter().map(|b| format!("{b:02x}")).collect();
    let empty = "0000000000";
    let mut out = form.to_vec();
    let mut places = Vec::new();
    for (number, body) in [
        (
            20,
            format!("<</Type/Sig/Cert<{hex}>/Contents<00>/ByteRange[0 {empty} {empty} {empty}]>>"),
        ),
        (21, "<</FT/Sig/T(s)/V 20 0 R>>".to_owned()),
        (
            1,
            "<</Type/Catalog/Names 2 0 R/AcroForm<</Fields[21 0 R]>>>>".to_owned(),
        ),
    ] {
        places.push((number, out.len()));
        out.extend(format!("{number} 0 obj\n{body}\nendobj\n").bytes());
    }
    let start = out.len();
    out.extend(b"xref\n");
    for (number, place) in places {
        out.extend(format!("{number} 1\n{place:010} 00000 n \n").bytes());
    }
    out.extend(
        format!("trailer\n<</Size 22/Root 1 0 R/Prev {previous}>>\nstartxref\n{start}\n%%EOF\n")
            .bytes(),
    );
    let find = |out: &[u8], what: &[u8]| out.windows(what.len()).position(|w| w == what).unwrap();
    let gap = find(&out, b"/Contents<00>") + "/Contents".len();
    let after = gap + "<00>".len();
    let range = find(&out, b"/ByteRange[0 ") + "/ByteRange[0 ".len();
    let filled = format!("{gap:010} {after:010} {:010}", out.len() - after);
    out[range..range + filled.len()].copy_from_slice(filled.as_bytes());
    out
}

#[test]
fn a_form_signed_in_reader_goes_as_it_is() {
    let office = Office::new();
    let bytes = signed_in_reader(&form(&[("D300.xml", &d300(3))]));
    let path = office.form(&bytes, 0);
    let mut desk = office.desk(true, &[]);
    desk.scan().unwrap();
    let row = desk.ledger.filings().unwrap().remove(0);
    assert_eq!(
        (row.state, row.signer.as_str()),
        (Stage::Signed, "Popescu Ana")
    );
    let went = send(&mut desk, row.id, "POPESCU").unwrap();
    assert_eq!(went.state, Stage::Waiting);
    let sent = office.seen.sent.lock().unwrap()[0].clone();
    assert!(sent.contains("/Fields[21 0 R]") && sent.contains("D300_98765438_2026-03.pdf"));
    assert_eq!(fs::read(&path).unwrap(), bytes, "the form is not touched");
    assert_eq!(
        fs::read(desk.folder.join("depuse/1100000001.pdf")).unwrap(),
        bytes
    );
    desk.scan().unwrap();
    assert_eq!(desk.ledger.filings().unwrap().len(), 1);
}

#[test]
fn the_form_of_a_month_that_went_as_xml_does_not_go_as_a_second_declaration() {
    let office = Office::new();
    office.put("d300 martie", &d300(3));
    let mut desk = office.desk(true, &[]);
    desk.scan().unwrap();
    let id = desk.ledger.filings().unwrap()[0].id;
    send(&mut desk, id, "POPESCU").unwrap();
    let typed = d300(3).replace("luna=\"3\"", "luna=\"3\" x=\"form\"");
    office.form(&form(&[("D300.xml", &typed)]), 60);
    desk.scan().unwrap();
    let rows = desk.listing().unwrap()["rows"].clone();
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        (
            rows[0]["id"].as_i64(),
            rows[0]["changed"].as_bool(),
            rows[0]["receipt_id"].as_str(),
            rows[0]["twin"].as_str(),
        ),
        (Some(id), Some(true), Some("1100000001"), Some(""))
    );
    let error = send(&mut desk, id, "POPESCU").unwrap_err().to_string();
    assert!(error.contains("altă variantă"), "{error}");
    assert_eq!(office.sent(), 1);
}

#[test]
fn a_second_declaration_of_a_month_goes_only_with_again() {
    let office = Office::new();
    // Two declarations 700 of one month, which change different things.
    let of = |boxes: &str| {
        format!(
            r#"<D700 xmlns="mfp:anaf:dgti:d700:declaratie:v4" an="2026" luna="3" cif="98765438" {boxes}/>"#
        )
    };
    office.put("D700_98765438_2026-03-02", &of(r#"Bifa_B="1" Bifa_B1="1""#));
    office.put("D700_98765438_2026-03-09", &of(r#"Bifa_B="1" Bifa_B4="1""#));
    let mut desk = office.desk(true, &[]);
    desk.scan().unwrap();
    let rows = desk.listing().unwrap()["rows"].clone();
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
    // The screen knows before it asks.
    assert_eq!(rows[0]["twin"], rows[1]["name"]);
    assert_eq!(rows[1]["twin"], rows[0]["name"]);
    let id = rows[0]["id"].as_i64().unwrap();
    let error = send(&mut desk, id, "POPESCU").unwrap_err().to_string();
    assert!(error.contains("mai este o declarație"), "{error}");
    // With `again` it passes this wall, and comes to the tool, which here has no 700.
    let error = send_again(&mut desk, id).unwrap_err().to_string();
    assert!(!error.contains("mai este o declarație"), "{error}");
    assert_eq!(office.sent(), 0);
}

#[test]
fn another_content_of_the_same_month_from_a_copy_of_the_company_is_a_question() {
    let office = Office::new();
    office.copy();
    let (mut desk, ids) = office.with(&[3]);
    send(&mut desk, ids[0], "POPESCU").unwrap();
    let folder = office.data.path().join("0002/declaratii");
    fs::create_dir_all(&folder).unwrap();
    let other = d300(3).replace("luna=\"3\"", "luna=\"3\" x=\"copie\"");
    fs::write(folder.join("D300_98765438_2026-03.xml"), other).unwrap();
    let mut copy = office.desk_of("0002", true, &[]);
    copy.scan().unwrap();
    let row = copy.ledger.filings().unwrap()[0].id;
    let error = send(&mut copy, row, "POPESCU").unwrap_err();
    assert!(
        matches!(&error, Error::Confirm(question) if question.contains("cu alt conținut")),
        "{error:?}"
    );
    assert_eq!(office.sent(), 1);
    copy.actor.confirmed = true;
    send(&mut copy, row, "POPESCU").unwrap();
    assert_eq!(office.sent(), 2);
}
