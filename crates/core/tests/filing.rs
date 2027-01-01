//! "Declarații ANAF": the files of a folder, the pages of ANAF, and the way of a declaration.
#![allow(clippy::unwrap_used)]

use std::io::Write as _;
use std::path::Path;
use std::sync::Mutex;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use libreconta_core::filing::anaf::{
    Cookies, Door, Inside, Page, Sent, Verdict, Visit, Visitor, answer, mailbox, receipt, stand,
    stands,
};
use libreconta_core::filing::read::{About, Shelf, about, inside_pdf, signer};
use libreconta_core::filing::{State, der};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::{Error, Result};

const POPESCU: &[u8] = include_bytes!("data/filing/popescu.der");
/// A signature over a few letters, with the certificate of its maker inside, as Adobe writes it.
const SIGNATURE: &[u8] = include_bytes!("data/filing/semnatura.cms");

fn d300(month: u32, sum: u32) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<declaratie300 xmlns="mfp:anaf:dgti:d300:declaratie:v12" luna="{month}" an="2026" cui="98765438" den="Exemplu SRL" totalPlata_A="{sum}"/>"#
    )
}

fn escaped(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for byte in bytes {
        match byte {
            b'(' | b')' | b'\\' => out.extend([b'\\', *byte]),
            b'\r' => out.extend(b"\\r"),
            _ => out.push(*byte),
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Signed {
    No,
    /// The certificate beside the signature, as DUKIntegrator writes it.
    Beside,
    Inside,
}

fn pdf(name: &str, xml: &str, signed: Signed) -> Vec<u8> {
    let mut packed = ZlibEncoder::new(Vec::new(), Compression::default());
    packed.write_all(xml.as_bytes()).unwrap();
    let packed = packed.finish().unwrap();
    let mut out =
        b"%PDF-1.4\n1 0 obj<</Names 2 0 R>>endobj\n2 0 obj<</EmbeddedFiles 3 0 R>>endobj\n"
            .to_vec();
    out.extend(
        format!("3 0 obj<</Type/Filespec/F({name}.xml)/EF<</F 4 0 R>>>>endobj\n").as_bytes(),
    );
    out.extend(
        format!(
            "4 0 obj<</Filter/FlateDecode/Length {}/Type/EmbeddedFile>>stream\n",
            packed.len()
        )
        .as_bytes(),
    );
    out.extend(packed);
    out.extend(b"\nendstream endobj\n");
    if signed != Signed::No {
        out.extend(b"5 0 obj<</Type/Sig/Filter/Adobe.PPKLite");
        if signed == Signed::Beside {
            out.extend(b"/Cert(");
            // The whole chain in one piece, the signer first.
            out.extend(escaped(&[POPESCU, POPESCU].concat()));
            out.extend(b")/Contents<0482>");
        } else {
            let hex: String = SIGNATURE.iter().map(|b| format!("{b:02x}")).collect();
            out.extend(format!("/Contents <{hex}0000>").as_bytes());
        }
        out.extend(b"/ByteRange[0 1 2 3]>>endobj\n");
    }
    out.extend(b"%%EOF");
    out
}

fn admin() -> Actor {
    Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: false,
    }
}

fn later(path: &Path, seconds: u64) {
    let at = std::time::SystemTime::now() + std::time::Duration::from_secs(seconds);
    std::fs::File::options()
        .append(true)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

#[test]
fn a_declaration_says_itself_what_it_is() {
    let is = |xml: &str| about(xml.as_bytes()).unwrap();
    let said = |kind: &str, period: &str, rectifying| About {
        kind: kind.into(),
        period: period.into(),
        rectifying,
        tax_code: "98765438".into(),
    };
    assert_eq!(is(&d300(3, 1)), said("D300", "2026-03", false));
    // The single declaration has another name in its schema and its employer in a second element.
    let single = r#"<declaratieUnica xmlns="mfp:anaf:dgti:declaratie_unica:declaratie:v8" luna_r="11" an_r="2026" d_rec="1">
        <angajator cif="98765438" den="Exemplu SRL"/></declaratieUnica>"#;
    assert_eq!(is(single), said("D112", "2026-11", true));
    // Yearly ones carry a month too.
    let yearly = r#"<declaratie101 luna="12" an="2026" d_rec="0" cif="98765438" xmlns="mfp:anaf:dgti:d101:declaratie:v9"/>"#;
    assert_eq!(is(yearly), said("D101", "2026", false));
    let saft = r#"<AuditFile xmlns="mfp:anaf:dgti:d406:declaratie:v1"><Header><AuditFileVersion>2.0</AuditFileVersion><Company>
        <RegistrationNumber>0098765438</RegistrationNumber></Company><SelectionCriteria><SelectionStartDate>2026-02-01</SelectionStartDate>"#;
    assert_eq!(is(saft), said("D406", "2026-02", false));
    assert!(about(b"<Invoice/>").is_none() && about(b"").is_none());
}

#[test]
fn a_pdf_says_what_it_holds_and_who_signed_it() {
    let xml = d300(3, 5);
    for signed in [Signed::No, Signed::Beside, Signed::Inside] {
        let pdf = pdf("D300_98765438_2026-03", &xml, signed);
        let (inside, name) = inside_pdf(&pdf).unwrap();
        assert_eq!(inside, xml.as_bytes());
        assert_eq!(name.as_deref(), Some("D300_98765438_2026-03"));
        if signed != Signed::No {
            assert_eq!(signer(&pdf).unwrap(), POPESCU);
        }
        let holder = signer(&pdf).and_then(|c| der::holder(&c));
        assert_eq!(
            holder.map(|h| h.name).as_deref(),
            (signed != Signed::No).then_some("Popescu Ana")
        );
    }
    let holder = der::holder(POPESCU).unwrap();
    assert_eq!(holder.issuer, "CA de proba");
    assert!(
        holder.from.starts_with("2026-12-") && holder.until.starts_with("2028-"),
        "{holder:?}"
    );
    // Cut or foreign bytes are no certificate, and end nothing.
    for end in 0..POPESCU.len() {
        assert!(der::holder(&POPESCU[..end]).is_none());
    }
    assert!(inside_pdf(b"%PDF-1.4 /EmbeddedFile stream").is_none());
}

#[test]
fn the_newest_file_is_the_declaration_and_a_pdf_of_an_older_one_does_not_count() {
    let folder = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::in_memory().unwrap();
    let mut shelf = Shelf::default();
    let name = "D300_98765438_2026-03";
    let put = |place: &str, bytes: &[u8], at| {
        let path = folder.path().join(place);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        later(&path, at);
    };
    let mut look = |ledger: &mut Ledger| {
        ledger.filings_found(&shelf.look(folder.path())).unwrap();
        ledger.filings().unwrap()
    };
    put(&format!("{name}.xml"), d300(3, 5).as_bytes(), 0);
    put("nota.xml", b"<a/>", 0);
    put("poza.pdf", b"%PDF-1.4", 0);
    let rows = look(&mut ledger);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].state, rows[0].xml, rows[0].pdf),
        (State::Xml, true, false)
    );
    assert_eq!(
        (rows[0].kind.as_str(), rows[0].period.as_str()),
        ("D300", "2026-03")
    );

    ledger
        .filing_checked(rows[0].id, &rows[0].digest.clone(), false, "E: luna\nE: an")
        .unwrap();
    let rows = look(&mut ledger);
    assert_eq!(
        (rows[0].state, rows[0].document.as_str()),
        (State::Errors, "E: luna")
    );

    // Signed in the window of DUKIntegrator, in a folder of its own and under any name.
    put(
        "semnare-20260410-101010-1/semnat.pdf",
        &pdf(name, &d300(3, 5), Signed::Beside),
        5,
    );
    let rows = look(&mut ledger);
    // What the validator refused stays refused, whoever signs it.
    assert_eq!(rows[0].state, State::Errors);
    ledger
        .filing_checked(rows[0].id, &rows[0].digest.clone(), true, "")
        .unwrap();
    let rows = look(&mut ledger);
    assert_eq!(
        (rows.len(), rows[0].state, rows[0].signer.as_str()),
        (1, State::Signed, "Popescu Ana")
    );
    assert!(rows[0].xml && rows[0].pdf_path.ends_with("semnat.pdf"));

    // Generated again: neither the check nor the signature belongs to it.
    put(&format!("{name}.xml"), d300(3, 6).as_bytes(), 10);
    let rows = look(&mut ledger);
    assert_eq!(
        (rows[0].state, rows[0].pdf, rows[0].signer.as_str()),
        (State::Xml, false, "")
    );

    std::fs::remove_dir_all(folder.path().join("semnare-20260410-101010-1")).unwrap();
    std::fs::remove_file(folder.path().join(format!("{name}.xml"))).unwrap();
    assert!(
        look(&mut ledger).is_empty(),
        "what was never sent goes with its files"
    );
}

/// Books with one signed declaration.
fn with_signed() -> (tempfile::TempDir, Ledger, i64) {
    let folder = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::in_memory().unwrap();
    let path = folder.path().join("a.pdf");
    std::fs::write(
        path,
        pdf("D300_98765438_2026-03", &d300(3, 5), Signed::Beside),
    )
    .unwrap();
    ledger
        .filings_found(&Shelf::default().look(folder.path()))
        .unwrap();
    let id = ledger.filings().unwrap()[0].id;
    (folder, ledger, id)
}

fn goes(ledger: &mut Ledger, id: i64, again: bool) -> Result<i64> {
    let digest = ledger.filing(id)?.digest;
    ledger.filing_goes(&admin(), id, "Popescu Ana", again, &digest)
}

#[test]
fn a_declaration_is_sent_once_and_again_only_when_a_person_says_so() {
    let (folder, mut ledger, id) = with_signed();
    let state = |ledger: &Ledger| ledger.filing(id).unwrap().state;
    let sent = goes(&mut ledger, id, false).unwrap();
    // The program could stop here: nobody knows whether it has arrived.
    assert_eq!(state(&ledger), State::Unsure);
    assert!(goes(&mut ledger, id, false).is_err());
    ledger
        .filing_answered(&admin(), sent, &Sent::Taken("1100000005".into()))
        .unwrap();
    let filing = ledger.filing(id).unwrap();
    assert_eq!(
        (
            filing.state,
            filing.receipt_id.as_str(),
            filing.sent_by.as_str()
        ),
        (State::Waiting, "1100000005", "ADMIN")
    );
    let error = goes(&mut ledger, id, false).unwrap_err();
    assert!(error.to_string().contains("deja depusă"), "{error}");

    let page = states("In prelucrare.", "");
    let sending = ledger.filing(id).unwrap().sending.unwrap();
    ledger.filing_stands(sending, &stands(&page)[0]).unwrap();
    assert_eq!(state(&ledger), State::Waiting);
    let sending = ledger.filing(id).unwrap().sending.unwrap();
    ledger
        .filing_stands(sending, &stands(&states("Documentul este valid.", ""))[0])
        .unwrap();
    ledger
        .filing_keep_receipt(sending, b"%PDF-1.4 recipisa")
        .unwrap();
    let filing = ledger.filing(id).unwrap();
    assert!(filing.state == State::Accepted && filing.receipt && !filing.changed);
    assert!(
        filing.document.contains("INTERNT-1100000005-2026"),
        "{}",
        filing.document
    );
    assert_eq!(ledger.filing_receipt(id).unwrap().unwrap().0, "1100000005");

    // A new variant of the file: it can go too, and gets the new number.
    let path = folder.path().join("b.pdf");
    std::fs::write(
        &path,
        pdf("D300_98765438_2026-03", &d300(3, 9), Signed::Beside),
    )
    .unwrap();
    later(&path, 60);
    ledger
        .filings_found(&Shelf::default().look(folder.path()))
        .unwrap();
    let filing = ledger.filing(id).unwrap();
    assert!(filing.changed && filing.state == State::Signed && filing.receipt_id == "1100000005");
    assert!(goes(&mut ledger, id, false).is_err());
    let sent = goes(&mut ledger, id, true).unwrap();
    ledger
        .filing_answered(
            &admin(),
            sent,
            &Sent::Refused("Documentul nu este semnat".into()),
        )
        .unwrap();
    let filing = ledger.filing(id).unwrap();
    assert_eq!(
        (filing.state, filing.document.as_str(), filing.receipt),
        (State::Invalid, "Documentul nu este semnat", false)
    );
    // One that ANAF refused goes again without a question.
    let sent = goes(&mut ledger, id, false).unwrap();
    ledger
        .filing_answered(&admin(), sent, &Sent::LoggedOut)
        .unwrap();
    assert_eq!(state(&ledger), State::Invalid, "nothing went out");

    drop(folder);
    ledger.filings_found(&[]).unwrap();
    let filing = ledger.filing(id).unwrap();
    assert!(
        !filing.pdf && !filing.xml,
        "what was sent stays without its files"
    );
}

#[test]
fn numbers_typed_by_hand_follow_the_same_way() {
    let (_folder, mut ledger, id) = with_signed();
    assert!(ledger.filing_numbers(&admin(), id, "12x", "").is_err());
    assert!(ledger.filing_numbers(&admin(), id, "", "<b>").is_err());
    ledger
        .filing_numbers(&admin(), id, "1100000007", "")
        .unwrap();
    let filing = ledger.filing(id).unwrap();
    assert_eq!(
        (filing.state, filing.receipt_id.as_str()),
        (State::Waiting, "1100000007")
    );
    ledger
        .filing_numbers(&admin(), id, "1100000008", "")
        .unwrap();
    assert_eq!(ledger.filing(id).unwrap().receipt_id, "1100000008");
    ledger.filing_numbers(&admin(), id, "", "").unwrap();
    let filing = ledger.filing(id).unwrap();
    assert_eq!(
        (filing.state, filing.sent.as_str()),
        (State::Signed, ""),
        "it was a mistake"
    );
    ledger
        .filing_numbers(&admin(), id, "", "12345-2026")
        .unwrap();
    let filing = ledger.filing(id).unwrap();
    assert_eq!(
        (filing.state, filing.counter_id.as_str()),
        (State::Waiting, "12345-2026")
    );
}

fn states(state: &str, more: &str) -> String {
    format!(
        "<html><head><script>if (a < b) document.write('<td>');</script></head><body>Documente depuse pentru cui: 98765438 in perioada 01.10.2026 / 31.12.2026
        <table><thead><th>Index</th><th>Tip document</th></thead>{more}
        <tr><td>1100000005</td><td>D300</td><td>{state}</td><td>INTERNT-1100000005-2026 din 31.12.2026</td>
        <td><a href=\"/StareD112/ObtineRecipisa?numefisier=1100000005.pdf\">recipisa</a></td><td>2026-12-31</td></tr></table>
        <p>Documentul are erori de validare. - corecta&#355;i</p></body></html>"
    )
}

#[test]
fn the_pages_of_anaf_are_understood() {
    let good = "<h2>Agentia</h2>Succes depunere<p>Fi&#351;ierul dumneavoastr&#259; cu numele <font color=\"blue\">\"d300_98765438.pdf</font>\" a fost depus cu succes.
        Indexul este <b style=\"color: #000000\">1100000005</b>.</p>";
    assert_eq!(answer(good), Sent::Taken("1100000005".into()));
    let bad = "<body>Ne cerem scuze, dar cererea dumneavoastra nu a putut fi indeplinita!<br>Motivul: <span style=\"color: red\">Semn&#259;tura nu este valid&#259;</span><a href=\"x\">aici</a>";
    assert_eq!(
        answer(bad),
        Sent::Refused("Semnătura nu este validă".into())
    );
    assert!(matches!(
        answer("<html>Pagina noua</html>"),
        Sent::Unclear(_)
    ));
    assert!(
        matches!(answer("a fost depus cu succes"), Sent::Unclear(_)),
        "without a number"
    );

    for (text, verdict) in [
        ("In prelucrare.", Verdict::Waiting),
        ("Documentul este valid.", Verdict::Accepted),
        ("Documentul are erori de validare.", Verdict::Faulty),
        (
            "Fi&#351;ierul depus nu este un document valid.",
            Verdict::Invalid,
        ),
    ] {
        let other = "<tr><td>1100000001</td><td>D112</td><td>Documentul este valid.</td><td>x</td><td></td><td></td></tr><tr><td>rest</td></tr>";
        let rows = stands(&states(text, other));
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[1].verdict, rows[1].receipt, rows[1].kind.as_str()),
            (verdict, true, "D300")
        );
        assert!(!rows[0].receipt);
    }
    assert!(stands("Nu a fost identificata nicio declaratie").is_empty());

    let list = r#"{"titlu":"Lista","mesaje":[{"id":"100","detalii":"recipisa pentru CIF 98765438","cif":"98765438","data_creare":"20.12.2026 12:00:00","id_solicitare":null,"tip":"RECIPISA "},
        {"id":"../1","cif":"98765438"}],"cnp":"1","cui":"98765438"}"#;
    let found = mailbox(list).unwrap();
    assert_eq!(
        (found.messages.len(), found.messages[0].kind.as_str()),
        (1, "RECIPISA")
    );
    let none =
        mailbox(r#"{"titlu":"Lista Mesaje","eroare":"Nu exista mesaje in ultimele 5 zile"}"#)
            .unwrap();
    assert!(none.messages.is_empty() && none.note.contains("ultimele 5 zile"));
    let error = mailbox(r#"{"titlu":"Lista","eroare":"Nu aveti dreptul"}"#).unwrap_err();
    assert!(error.to_string().contains("Nu aveti dreptul"));
    assert!(mailbox("<html>").is_err());
}

/// Answers as ANAF would, and remembers what it was asked.
#[derive(Default)]
struct Anaf {
    asked: Mutex<Vec<(String, String, Vec<u8>)>>,
    down: Vec<&'static str>,
    out: bool,
}

impl Visitor for Anaf {
    fn visit(&self, visit: Visit) -> Result<Page> {
        let page = |status, location: &str, body: &str| Page {
            status,
            location: location.to_owned(),
            cookies: vec!["TS01=abc; Path=/; HttpOnly".to_owned()],
            body: body.as_bytes().to_vec(),
        };
        let sent = visit.sent.map(|(_, body)| body).unwrap_or_default();
        let url = visit.url.clone();
        self.asked
            .lock()
            .unwrap()
            .push((url.clone(), visit.cookies.clone(), sent.clone()));
        if self.down.iter().any(|host| url.contains(host)) {
            return Err(Error::Unanswered("conexiunea nu a reușit".into()));
        }
        if url.contains("StareD112/ObtineRecipisa") {
            return Ok(page(
                200,
                "",
                if url.contains("1100000005") {
                    "%PDF-1.4"
                } else {
                    ""
                },
            ));
        }
        if url.contains("StareD112") {
            return Ok(page(200, "", &states("Documentul este valid.", "")));
        }
        if self.out || !visit.cookies.contains("MRHSession=bun") {
            return Ok(page(302, "/my.policy", ""));
        }
        if url.ends_with("/WAS6DUS/") && !visit.cookies.contains("TS01") {
            return Ok(page(302, "/my.policy_nonce?nonce=1", ""));
        }
        Ok(match url.as_str() {
            u if u.contains("nonce") => page(302, "https://decl.anaf.mfinante.gov.ro/WAS6DUS/", ""),
            u if u.ends_with("/WAS6DUS/") => {
                page(200, "", "<form action=\"/WAS6DUS/displayFile.do\">")
            }
            u if u.ends_with("displayFile.do") => page(
                200,
                "",
                "a fost depus cu succes. Indexul este <b>1100000005</b>",
            ),
            u if u.contains("listaMesaje") => page(
                200,
                "",
                r#"{"titlu":"L","mesaje":[{"id":"1","cif":"98765438"},{"id":"2","cif":"98765446"}]}"#,
            ),
            _ => page(200, "", "%PDF-1.4"),
        })
    }
}

fn inside(visitor: &Anaf, door: Door) -> Inside<'_> {
    let mut cookies = Cookies::default();
    cookies.take("MRHSession=bun; path=/; secure");
    Inside {
        visitor,
        door,
        cookies,
    }
}

#[test]
fn who_has_come_in_sends_and_reads_and_the_cookies_go_nowhere_else() {
    let anaf = Anaf::default();
    let mut sending = inside(&anaf, Door::Sending);
    assert!(sending.lasts().unwrap());
    let sent = sending
        .send("D300 98765438\"\r\nx", b"%PDF-1.4 semnat")
        .unwrap();
    assert_eq!(sent, Sent::Taken("1100000005".into()));
    let asked = std::mem::take(&mut *anaf.asked.lock().unwrap());
    let (_, cookies, body) = asked.last().unwrap();
    assert!(cookies.contains("MRHSession=bun") && cookies.contains("TS01=abc"));
    let body = String::from_utf8_lossy(body);
    assert!(
        body.contains("name=\"linkdoc\"; filename=\"D300_98765438___x.pdf\"\r\n"),
        "{body}"
    );
    assert!(body.contains("\r\n\r\n%PDF-1.4 semnat\r\n------LibreConta"));
    assert!(
        format!("{:?}", sending.cookies).find("bun").is_none(),
        "a secret is not written down"
    );

    let mut mailbox = inside(&anaf, Door::Mailbox);
    let list = mailbox.messages(60, "98765438").unwrap().unwrap();
    assert_eq!(list.messages.len(), 1, "only those of this company");
    assert_eq!(mailbox.message("1").unwrap().unwrap(), b"%PDF-1.4");

    let out = Anaf {
        out: true,
        ..Anaf::default()
    };
    assert!(!inside(&out, Door::Sending).lasts().unwrap());
    assert_eq!(
        inside(&out, Door::Sending).send("a", b"%PDF").unwrap(),
        Sent::LoggedOut
    );
    assert!(
        inside(&out, Door::Mailbox)
            .messages(60, "1")
            .unwrap()
            .is_none()
    );

    struct Elsewhere;
    impl Visitor for Elsewhere {
        fn visit(&self, visit: Visit) -> Result<Page> {
            assert!(
                visit.url.starts_with("https://decl.anaf.mfinante.gov.ro/"),
                "{}",
                visit.url
            );
            Ok(Page {
                status: 302,
                location: "https://rau.example/".into(),
                cookies: vec![],
                body: vec![],
            })
        }
    }
    let mut lured = Inside {
        visitor: &Elsewhere,
        door: Door::Sending,
        cookies: sending.cookies,
    };
    assert!(!lured.lasts().unwrap());
}

#[test]
fn the_state_is_asked_in_another_place_when_one_does_not_answer() {
    let anaf = Anaf {
        down: vec!["stare.anaf.ro"],
        ..Anaf::default()
    };
    let found = stand(&anaf, "1100000005", false, "98765438")
        .unwrap()
        .unwrap();
    assert_eq!((found.verdict, found.receipt), (Verdict::Accepted, true));
    let asked = std::mem::take(&mut *anaf.asked.lock().unwrap());
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1].2, b"ghiseu=N&id=1100000005&cui=98765438");
    assert!(
        asked.iter().all(|(_, cookies, _)| cookies.is_empty()),
        "no certificate is needed"
    );
    assert!(
        stand(&anaf, "1100000099", false, "98765438")
            .unwrap()
            .is_none()
    );
    assert_eq!(receipt(&anaf, "1100000005").unwrap().unwrap(), b"%PDF-1.4");
    assert!(receipt(&anaf, "1100000099").unwrap().is_none());
    let down = Anaf {
        down: vec!["anaf.ro"],
        ..Anaf::default()
    };
    assert!(matches!(
        stand(&down, "1", false, "1"),
        Err(Error::Unanswered(_))
    ));
}

#[test]
fn a_file_of_another_program_keeps_its_name_and_what_was_sent_stays_in_the_list() {
    let (folder, mut ledger, _) = with_signed();
    let other = tempfile::tempdir().unwrap();
    let put = |name: &str, bytes: &[u8]| std::fs::write(other.path().join(name), bytes).unwrap();
    let mut shelf = Shelf::default();
    let mut look = |ledger: &mut Ledger| {
        let mut found = shelf.look(folder.path());
        found.extend(shelf.look(other.path()));
        ledger.filings_found(&found).unwrap();
        ledger.filings().unwrap()
    };
    // DUKIntegrator got it as `Decont_mai__2_`.
    put("Decont mai (2).xml", d300(5, 1).as_bytes());
    put(
        "Decont mai (2).pdf",
        &pdf("Decont_mai__2_", &d300(5, 1), Signed::Beside),
    );
    let rows = look(&mut ledger);
    let row = rows.iter().find(|f| f.name == "Decont mai (2)").unwrap();
    assert!(rows.len() == 2 && row.xml && row.signed, "{rows:?}");
    let id = row.id;
    let sent = goes(&mut ledger, id, false);
    ledger
        .filing_answered(&admin(), sent.unwrap(), &Sent::Taken("77".into()))
        .unwrap();

    // The next month has the same name.
    put("Decont mai (2).xml", d300(6, 1).as_bytes());
    std::fs::remove_file(other.path().join("Decont mai (2).pdf")).unwrap();
    let rows = look(&mut ledger);
    let old = rows.iter().find(|f| f.id == id).unwrap();
    assert_eq!(
        (old.state, old.receipt_id.as_str(), old.period.as_str()),
        (State::Waiting, "77", "2026-05")
    );
    let new = rows.iter().find(|f| f.name == "Decont mai (2)").unwrap();
    assert_eq!(
        (new.state, new.changed, new.period.as_str()),
        (State::Xml, false, "2026-06")
    );
    assert_eq!(look(&mut ledger).len(), 3);
}

#[test]
fn books_from_an_older_archive_learn_again_what_was_sent() {
    let (folder, mut ledger, id) = with_signed();
    let copies = folder.path().join("depuse");
    std::fs::create_dir(&copies).unwrap();
    let copy = |number: &str, sum: u32| {
        let file = pdf("D300_98765438_2026-03", &d300(3, sum), Signed::Beside);
        std::fs::write(copies.join(number), file).unwrap();
    };
    // Neither a receipt nor an unsigned file is a declaration that was sent.
    std::fs::write(copies.join("recipisa_5.pdf"), b"%PDF-1.4 recipisa").unwrap();
    let plain = pdf("D300_98765438_2026-03", &d300(3, 5), Signed::No);
    std::fs::write(copies.join("6.pdf"), plain).unwrap();
    copy("1100000005.pdf", 5);
    let look = |ledger: &mut Ledger| {
        let found = Shelf::default().look(folder.path());
        ledger.filings_found(&found).unwrap();
        ledger.filing(id).unwrap()
    };
    for _ in 0..2 {
        let filing = look(&mut ledger);
        assert_eq!(
            (filing.state, filing.receipt_id.as_str(), filing.changed),
            (State::Waiting, "1100000005", false)
        );
    }
    assert!(goes(&mut ledger, id, false).is_err());
    // What the books know better stays.
    let sending = ledger.filing(id).unwrap().sending.unwrap();
    ledger
        .filing_stands(sending, &stands(&states("Documentul este valid.", ""))[0])
        .unwrap();
    assert_eq!(look(&mut ledger).state, State::Accepted);
}

#[test]
fn a_declaration_that_has_arrived_does_not_go_again_for_any_yes() {
    let (_folder, mut ledger, id) = with_signed();
    assert!(
        ledger
            .filing_goes(&admin(), id, "Popescu Ana", false, "alt fisier")
            .is_err(),
        "the file is not the one that was read"
    );
    let sent = goes(&mut ledger, id, false).unwrap();
    ledger
        .filing_answered(&admin(), sent, &Sent::Taken("1100000005".into()))
        .unwrap();
    for state in ["In prelucrare.", "Documentul este valid."] {
        let sending = ledger.filing(id).unwrap().sending.unwrap();
        ledger
            .filing_stands(sending, &stands(&states(state, ""))[0])
            .unwrap();
        let error = goes(&mut ledger, id, true).unwrap_err();
        assert!(error.to_string().contains("deja depusă"), "{error}");
    }
}

#[test]
fn a_number_typed_later_does_not_cost_the_receipt() {
    let (_folder, mut ledger, id) = with_signed();
    let sent = goes(&mut ledger, id, false).unwrap();
    ledger
        .filing_answered(&admin(), sent, &Sent::Taken("1100000005".into()))
        .unwrap();
    let sending = ledger.filing(id).unwrap().sending.unwrap();
    ledger
        .filing_stands(sending, &stands(&states("Documentul este valid.", ""))[0])
        .unwrap();
    ledger
        .filing_keep_receipt(sending, b"%PDF recipisa")
        .unwrap();
    ledger
        .filing_numbers(&admin(), id, "1100000005", "123-2026")
        .unwrap();
    let filing = ledger.filing(id).unwrap();
    assert_eq!(
        (filing.state, filing.receipt, filing.counter_id.as_str()),
        (State::Accepted, true, "123-2026")
    );
    assert!(ledger.filing_numbers(&admin(), id, "", "").is_err());
    assert!(ledger.filing(id).unwrap().receipt);
    // Another number is another sending: the first one stays with its receipt.
    ledger
        .filing_numbers(&admin(), id, "1100000006", "")
        .unwrap();
    let filing = ledger.filing(id).unwrap();
    assert_eq!(
        (filing.state, filing.receipt, filing.by_hand),
        (State::Waiting, false, true)
    );
    ledger.filing_numbers(&admin(), id, "", "").unwrap();
    let filing = ledger.filing(id).unwrap();
    assert_eq!(
        (filing.state, filing.receipt_id.as_str(), filing.receipt),
        (State::Accepted, "1100000005", true)
    );
}

#[test]
fn an_older_variant_that_is_signed_later_does_not_take_the_place_of_the_new_one() {
    let folder = tempfile::tempdir().unwrap();
    let window = folder.path().join("semnare-20261231-120000-1");
    std::fs::create_dir(&window).unwrap();
    let mut ledger = Ledger::in_memory().unwrap();
    let mut clock = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let mut put = |path: std::path::PathBuf, bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        clock += std::time::Duration::from_secs(60);
        let file = std::fs::File::options().append(true).open(path).unwrap();
        file.set_modified(clock).unwrap();
    };
    let look = |ledger: &mut Ledger| {
        let found = Shelf::default().look(folder.path());
        ledger.filings_found(&found).unwrap();
        let rows = ledger.filings().unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows[0].clone()
    };
    // The window is open on the first variant while the second one is made.
    put(window.join("Decont_5.xml"), d300(5, 1).as_bytes());
    put(folder.path().join("Decont 5.xml"), d300(5, 2).as_bytes());
    let old = pdf("Decont_5", &d300(5, 1), Signed::Beside);
    put(window.join("Decont_5-semnat.pdf"), &old);
    let filing = look(&mut ledger);
    assert!(
        filing.conflict && !filing.signed && filing.xml,
        "{filing:?}"
    );
    assert!(filing.document.contains("alt conținut"));
    assert!(filing.may_go(true).is_err());
    // The new one is signed too.
    let new = pdf("Decont_5", &d300(5, 2), Signed::Beside);
    put(folder.path().join("Decont 5.pdf"), &new);
    let filing = look(&mut ledger);
    assert!(filing.signed && !filing.conflict, "{filing:?}");
    let sent = goes(&mut ledger, filing.id, false).unwrap();
    ledger
        .filing_answered(&admin(), sent, &Sent::Taken("5".into()))
        .unwrap();
    // A copy of what was sent is no newer variant of the declaration.
    std::fs::create_dir(folder.path().join("depuse")).unwrap();
    put(folder.path().join("Decont 5.xml"), d300(5, 3).as_bytes());
    put(folder.path().join("depuse/5.pdf"), &new);
    let filing = look(&mut ledger);
    assert!(
        filing.changed && !filing.conflict && !filing.signed,
        "{filing:?}"
    );
}

#[test]
fn only_the_wall_of_anaf_says_that_nothing_went_out() {
    struct Moved(&'static str);
    impl Visitor for Moved {
        fn visit(&self, _: Visit) -> Result<Page> {
            Ok(Page {
                status: 302,
                location: self.0.into(),
                cookies: vec![],
                body: vec![],
            })
        }
    }
    let send = |place| {
        let moved = Moved(place);
        Inside {
            visitor: &moved,
            door: Door::Sending,
            cookies: Cookies::default(),
        }
        .send("a", b"%PDF")
        .unwrap()
    };
    for wall in [
        "/my.policy",
        "https://decl.anaf.mfinante.gov.ro/my.policy",
        "/vdesk/hangup.php3",
    ] {
        assert_eq!(send(wall), Sent::LoggedOut, "{wall}");
    }
    for other in ["/WAS6DUS/rezultat.do", "", "https://www.anaf.ro/"] {
        assert!(matches!(send(other), Sent::Unclear(_)), "{other}");
    }
}

#[test]
fn a_file_with_a_new_name_keeps_what_became_of_it() {
    let (folder, mut ledger, id) = with_signed();
    goes(&mut ledger, id, false).unwrap();
    std::fs::remove_file(folder.path().join("a.pdf")).unwrap();
    let xml = folder.path().join("martie.xml");
    std::fs::write(&xml, d300(3, 5)).unwrap();
    ledger
        .filings_found(&Shelf::default().look(folder.path()))
        .unwrap();
    let rows = ledger.filings().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        (rows[0].name.as_str(), rows[0].state),
        ("martie", State::Unsure)
    );
    // Nothing else holds it back: a person can send it again.
    let digest = &rows[0].digest;
    assert!(
        ledger
            .filing_elsewhere(Some(rows[0].id), digest)
            .unwrap()
            .is_empty()
    );
    // A file that only is not there now keeps its row.
    std::fs::remove_file(xml).unwrap();
    ledger.filings_found(&[]).unwrap();
    assert_eq!(ledger.filings().unwrap()[0].state, State::Unsure);
}

#[test]
fn the_copy_in_the_folder_of_the_window_does_not_take_the_place_of_the_file() {
    let company = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let window = company.path().join("semnare-20261231-120000-1");
    std::fs::create_dir(&window).unwrap();
    std::fs::write(other.path().join("Decont mai (2).xml"), d300(5, 1)).unwrap();
    let copy = window.join("Decont_mai__2_.xml");
    std::fs::write(&copy, d300(5, 1)).unwrap();
    later(&copy, 60);
    let mut shelf = Shelf::default();
    let mut found = shelf.look(company.path());
    found.extend(shelf.look(other.path()));
    let mut ledger = Ledger::in_memory().unwrap();
    ledger.filings_found(&found).unwrap();
    let rows = ledger.filings().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].xml_path(), other.path().join("Decont mai (2).xml"));
}

#[test]
fn a_sent_declaration_does_not_double_when_its_xml_goes() {
    let folder = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::in_memory().unwrap();
    let signed = pdf("Decont_5", &d300(5, 1), Signed::Beside);
    std::fs::write(folder.path().join("Decont 5.xml"), d300(5, 1)).unwrap();
    std::fs::write(folder.path().join("Decont 5.pdf"), &signed).unwrap();
    let look = |ledger: &mut Ledger| {
        let found = Shelf::default().look(folder.path());
        ledger.filings_found(&found).unwrap();
        let rows = ledger.filings().unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows[0].clone()
    };
    let id = look(&mut ledger).id;
    let sent = goes(&mut ledger, id, false).unwrap();
    ledger
        .filing_answered(&admin(), sent, &Sent::Taken("1100000077".into()))
        .unwrap();
    std::fs::create_dir(folder.path().join("depuse")).unwrap();
    std::fs::write(folder.path().join("depuse/1100000077.pdf"), &signed).unwrap();
    for gone in ["Decont 5.xml", "Decont 5.pdf"] {
        look(&mut ledger);
        std::fs::remove_file(folder.path().join(gone)).unwrap();
    }
    let filing = look(&mut ledger);
    assert_eq!(
        (filing.id, filing.name.as_str(), filing.state),
        (id, "Decont 5", State::Waiting)
    );
}

#[test]
fn a_typed_number_says_only_what_it_can() {
    let (folder, mut ledger, id) = with_signed();
    let sent = goes(&mut ledger, id, false).unwrap();
    // Found in SPV after a broken connection: a person can write a wrong one.
    ledger
        .filing_numbers(&admin(), id, "1100000007", "")
        .unwrap();
    let filing = ledger.filing(id).unwrap();
    assert!(filing.state == State::Waiting && filing.by_hand);
    ledger.filing_numbers(&admin(), id, "", "").unwrap();
    let filing = ledger.filing(id).unwrap();
    assert!(filing.state == State::Unsure && !filing.by_hand && filing.sending == Some(sent));
    ledger
        .filing_answered(&admin(), sent, &Sent::Taken("1100000005".into()))
        .unwrap();
    // The form holds the old number, and the file is a new variant: that one never went.
    let path = folder.path().join("b.pdf");
    let new = pdf("D300_98765438_2026-03", &d300(3, 9), Signed::Beside);
    std::fs::write(&path, new).unwrap();
    later(&path, 60);
    let found = Shelf::default().look(folder.path());
    ledger.filings_found(&found).unwrap();
    ledger
        .filing_numbers(&admin(), id, "1100000005", "123-2026")
        .unwrap();
    let filing = ledger.filing(id).unwrap();
    assert!(
        filing.changed && filing.state == State::Signed,
        "{filing:?}"
    );
    assert!(filing.may_go(true).is_ok());
}

/// The promise of 580336c, for a declaration that the program itself has sent: it leaves a copy
/// in `depuse`, which keeps the old name alive.
#[test]
fn a_sent_file_with_a_new_name_is_one_row_also_with_its_copy() {
    let folder = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::in_memory().unwrap();
    let name = "D300_98765438_2026-05";
    let signed = pdf(name, &d300(5, 1), Signed::Beside);
    std::fs::write(folder.path().join(format!("{name}.xml")), d300(5, 1)).unwrap();
    std::fs::write(folder.path().join(format!("{name}.pdf")), &signed).unwrap();
    let look = |ledger: &mut Ledger| {
        let found = Shelf::default().look(folder.path());
        ledger.filings_found(&found).unwrap();
        ledger.filings().unwrap()
    };
    let id = look(&mut ledger)[0].id;
    let sent = goes(&mut ledger, id, false).unwrap();
    ledger
        .filing_answered(&admin(), sent, &Sent::Taken("1100000077".into()))
        .unwrap();
    std::fs::create_dir(folder.path().join("depuse")).unwrap();
    std::fs::write(folder.path().join("depuse/1100000077.pdf"), &signed).unwrap();
    assert_eq!(look(&mut ledger).len(), 1);
    for ending in ["xml", "pdf"] {
        std::fs::rename(
            folder.path().join(format!("{name}.{ending}")),
            folder.path().join(format!("martie.{ending}")),
        )
        .unwrap();
    }
    let rows = look(&mut ledger);
    let said: Vec<_> = rows.iter().map(|r| (r.name.clone(), r.state)).collect();
    assert_eq!(rows.len(), 1, "{said:?}");
}

/// A file with an older date that is put in the folder after the window was opened.
#[test]
fn the_copy_of_the_window_does_not_hide_a_file_with_an_older_date() {
    let folder = tempfile::tempdir().unwrap();
    let name = "D300_98765438_2026-05";
    let window = folder.path().join("semnare-20261231-120000-1");
    std::fs::create_dir(&window).unwrap();
    let own = folder.path().join(format!("{name}.xml"));
    std::fs::write(&own, d300(5, 2)).unwrap();
    let copy = window.join(format!("{name}.xml"));
    std::fs::write(&copy, d300(5, 1)).unwrap();
    later(&copy, 60);
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .filings_found(&Shelf::default().look(folder.path()))
        .unwrap();
    let rows = ledger.filings().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].xml_path(), own, "conflict: {}", rows[0].conflict);
}

/// A number typed by mistake on one that ANAF refused, and taken away again.
#[test]
fn a_refused_one_stays_refused_after_a_number_typed_by_mistake() {
    let (_folder, mut ledger, id) = with_signed();
    let sent = goes(&mut ledger, id, false).unwrap();
    ledger
        .filing_answered(
            &admin(),
            sent,
            &Sent::Refused("Semnătura nu este validă".into()),
        )
        .unwrap();
    assert_eq!(ledger.filing(id).unwrap().state, State::Invalid);
    ledger
        .filing_numbers(&admin(), id, "1100000007", "")
        .unwrap();
    ledger.filing_numbers(&admin(), id, "", "").unwrap();
    let filing = ledger.filing(id).unwrap();
    assert_eq!(filing.state, State::Invalid, "{}", filing.document);
}

/// The same without any stand-in: the XML, a PDF signed later with other content (set aside by
/// the check), and the unsigned PDF that the check has made of the XML.
#[test]
fn the_removed_xml_gives_the_signed_pdf_also_after_a_check() {
    let folder = tempfile::tempdir().unwrap();
    let name = "D300_98765438_2026-03";
    let put = |place: &str, bytes: &[u8], at| {
        let path = folder.path().join(place);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        later(&path, at);
    };
    let look = |ledger: &mut Ledger| {
        let found = Shelf::default().look(folder.path());
        ledger.filings_found(&found).unwrap();
        let rows = ledger.filings().unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows[0].clone()
    };
    let mut ledger = Ledger::in_memory().unwrap();
    put(&format!("{name}.xml"), d300(3, 6).as_bytes(), 0);
    let aside = format!("semnare-20261231-120000-1/{name}.pdf");
    put(&aside, &pdf(name, &d300(3, 5), Signed::Beside), 60);
    put(
        &format!("{name}.pdf"),
        &pdf(name, &d300(3, 6), Signed::No),
        120,
    );
    assert!(look(&mut ledger).conflict);
    // "dacă PDF-ul este cel bun, ștergeți XML-ul din dosar"
    std::fs::remove_file(folder.path().join(format!("{name}.xml"))).unwrap();
    let row = look(&mut ledger);
    assert!(
        row.signed && row.pdf_path.ends_with(&aside),
        "state {:?}, signed {}, conflict {}, PDF {:?}",
        row.state,
        row.signed,
        row.conflict,
        row.pdf_path
    );
}

/// Every order of XML, window XML, unsigned PDF, signed PDF and copy that the screen, the tool
/// and a user with a file manager can bring about, for one name.
#[test]
fn any_order_of_files_leaves_one_row_that_says_what_is_there() {
    use libreconta_core::filing::read::{digest, is_signed};
    let name = "D300_98765438_2026-03";
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let rounds: u64 = std::env::var("FILING_ROUNDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(12);
    for round in 0..rounds {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().to_owned();
        let mut ledger = Ledger::in_memory().unwrap();
        let mut clock = std::time::SystemTime::now() - std::time::Duration::from_secs(864_000);
        let stamp = |path: &Path, at: std::time::SystemTime| {
            let file = std::fs::File::options().append(true).open(path).unwrap();
            file.set_modified(at).unwrap();
        };
        let w = root.join(format!("{name}.xml"));
        let p = root.join(format!("{name}.pdf"));
        let sent_folder = root.join("depuse");
        let mut windows = 0_u32;
        let mut sends: Vec<(String, String)> = Vec::new();
        let mut said: Vec<String> = Vec::new();
        let inside = |path: &Path| {
            let bytes = std::fs::read(path).unwrap();
            let (xml, _) = inside_pdf(&bytes).unwrap();
            String::from_utf8(xml).unwrap()
        };
        for _ in 0..14 {
            clock += std::time::Duration::from_secs(60);
            let row = ledger.filings().unwrap().first().cloned();
            // The tool sets a signed PDF with other content aside, unless it was sent.
            let aside = |windows: &mut u32, content: &str| {
                let Ok(bytes) = std::fs::read(&p) else {
                    return;
                };
                if !is_signed(&bytes) || inside(&p) == content {
                    return;
                }
                let copies = std::fs::read_dir(&sent_folder)
                    .into_iter()
                    .flatten()
                    .flatten();
                if copies
                    .into_iter()
                    .any(|c| std::fs::read(c.path()).unwrap() == bytes)
                {
                    return;
                }
                *windows += 1;
                let place = root.join(format!("semnare-20261231-1200{windows:02}-1"));
                std::fs::create_dir(&place).unwrap();
                std::fs::rename(&p, place.join(format!("{name}.pdf"))).unwrap();
            };
            match next(10) {
                0 | 1 => {
                    let sum = 1 + next(3) as u32;
                    std::fs::write(&w, d300(3, sum)).unwrap();
                    stamp(&w, clock);
                    said.push(format!("xml {sum}"));
                }
                2 => {
                    if std::fs::remove_file(&w).is_ok() {
                        said.push("xml gone".into());
                    }
                }
                3 => {
                    let Some(row) = row.filter(|r| r.xml || r.pdf) else {
                        continue;
                    };
                    let content = if row.xml {
                        std::fs::read_to_string(row.xml_path()).unwrap()
                    } else {
                        inside(&row.pdf_path)
                    };
                    windows += 1;
                    let place = root.join(format!("semnare-20261231-1200{windows:02}-1"));
                    std::fs::create_dir(&place).unwrap();
                    let copy = place.join(format!("{name}.xml"));
                    std::fs::write(&copy, &content).unwrap();
                    stamp(&copy, clock);
                    said.push(format!("window {windows}"));
                }
                4 => {
                    if windows == 0 {
                        continue;
                    }
                    let which = 1 + next(u64::from(windows)) as u32;
                    let place = root.join(format!("semnare-20261231-1200{which:02}-1"));
                    let Ok(content) = std::fs::read_to_string(place.join(format!("{name}.xml")))
                    else {
                        continue;
                    };
                    let made = place.join(format!("{name}.pdf"));
                    std::fs::write(&made, pdf(name, &content, Signed::Beside)).unwrap();
                    stamp(&made, clock);
                    said.push(format!("signed in window {which}"));
                }
                kind @ (5 | 6) => {
                    let Ok(content) = std::fs::read_to_string(&w) else {
                        continue;
                    };
                    let signs = kind == 6;
                    // A check does not cost the signature of the same declaration.
                    let keeps = !signs
                        && std::fs::read(&p).is_ok_and(|b| is_signed(&b))
                        && inside(&p) == content;
                    if keeps {
                        continue;
                    }
                    aside(&mut windows, &content);
                    let how = if signs { Signed::Beside } else { Signed::No };
                    std::fs::write(&p, pdf(name, &content, how)).unwrap();
                    stamp(&p, clock);
                    said.push(if signs { "signed" } else { "checked" }.into());
                }
                7 | 8 => {
                    let Some(row) = row.filter(|r| r.signed) else {
                        continue;
                    };
                    let Ok(sent) = goes(&mut ledger, row.id, true) else {
                        continue;
                    };
                    let number = format!("11000000{:02}", sends.len() + 1);
                    ledger
                        .filing_answered(&admin(), sent, &Sent::Taken(number.clone()))
                        .unwrap();
                    std::fs::create_dir_all(&sent_folder).unwrap();
                    let copy = sent_folder.join(format!("{number}.pdf"));
                    std::fs::write(&copy, std::fs::read(&row.pdf_path).unwrap()).unwrap();
                    stamp(&copy, clock);
                    sends.push((row.digest.clone(), number.clone()));
                    said.push(format!("sent as {number}"));
                }
                _ => {
                    if std::fs::remove_file(&p).is_ok() {
                        said.push("pdf gone".into());
                    }
                }
            }
            let found = Shelf::default().look(&root);
            ledger
                .filings_found(&found)
                .unwrap_or_else(|e| panic!("round {round}: {e} after {said:?}"));
            let rows = ledger.filings().unwrap();
            let state = || {
                let rows: Vec<_> = rows
                    .iter()
                    .map(|r| {
                        (
                            &r.name,
                            r.state,
                            r.signed,
                            r.conflict,
                            r.changed,
                            &r.receipt_id,
                            &r.pdf_path,
                        )
                    })
                    .collect();
                format!("round {round}: {said:?} gives {rows:?}")
            };
            let anything = !found.is_empty() || !sends.is_empty();
            assert_eq!(rows.len(), usize::from(anything), "{}", state());
            let Some(row) = rows.first() else {
                continue;
            };
            let own_signed: Vec<_> = found
                .iter()
                .filter(|f| f.signed && !f.path.starts_with(&sent_folder))
                .collect();
            if let Ok(xml) = std::fs::read(&w) {
                assert_eq!(
                    row.digest,
                    digest(&xml),
                    "the XML is the declaration: {}",
                    state()
                );
                assert_eq!(row.xml_path(), w, "{}", state());
                let has = own_signed.iter().any(|f| f.digest == row.digest);
                assert!(!has || row.signed, "its signed PDF is found: {}", state());
            } else {
                assert!(!row.conflict, "{}", state());
                if let Some(newest) = own_signed.iter().max_by_key(|f| &f.made) {
                    assert!(
                        row.signed && row.digest == newest.digest,
                        "without the XML, the newest signed PDF: {}",
                        state()
                    );
                }
            }
            if row.signed {
                let bytes = std::fs::read(&row.pdf_path).unwrap();
                let (xml, _) = inside_pdf(&bytes).unwrap();
                assert!(
                    is_signed(&bytes) && digest(&xml) == row.digest,
                    "what is sent is what the row says: {}",
                    state()
                );
            }
            if let Some((content, number)) = sends.last() {
                assert_eq!(&row.receipt_id, number, "{}", state());
                assert_eq!(row.changed, *content != row.digest, "{}", state());
                if !row.changed {
                    assert_eq!(row.state, State::Waiting, "{}", state());
                }
            }
            // No sending is lost, and none is learned twice.
            for (content, _) in &sends {
                let known = ledger.filing_elsewhere(None, content).unwrap();
                let times = sends.iter().filter(|(c, _)| c == content).count();
                assert_eq!(known.len(), times, "{}", state());
            }
        }
    }
}

/// Without an XML: a PDF that somebody signed, and a newer unsigned one with other content,
/// which the accountant has sent after a correction.
#[test]
fn a_newer_unsigned_pdf_with_other_content_is_named() {
    let folder = tempfile::tempdir().unwrap();
    let name = "D300_98765438_2026-03";
    let old = folder.path().join("semnat.pdf");
    std::fs::write(&old, pdf(name, &d300(3, 5), Signed::Beside)).unwrap();
    let new = folder.path().join(format!("{name}.pdf"));
    std::fs::write(&new, pdf(name, &d300(3, 6), Signed::No)).unwrap();
    later(&new, 3600);
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .filings_found(&Shelf::default().look(folder.path()))
        .unwrap();
    let rows = ledger.filings().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert!(row.newer && row.signed && !row.conflict, "{row:?}");
}

/// A connection breaks while A goes; the declaration is made anew (B); the number that SPV shows
/// for A is typed.
#[test]
fn the_number_of_an_unsure_sending_is_not_that_of_a_newer_variant() {
    let (folder, mut ledger, id) = with_signed();
    goes(&mut ledger, id, false).unwrap();
    let first = ledger.filing(id).unwrap().digest;
    let path = folder.path().join("b.pdf");
    let new = pdf("D300_98765438_2026-03", &d300(3, 9), Signed::Beside);
    std::fs::write(&path, new).unwrap();
    later(&path, 60);
    let found = Shelf::default().look(folder.path());
    ledger.filings_found(&found).unwrap();
    let row = ledger.filing(id).unwrap();
    assert!(row.changed && row.digest != first);
    ledger
        .filing_numbers(&admin(), id, "1100000007", "")
        .unwrap();
    let row = ledger.filing(id).unwrap();
    let arrived = ledger.filing_elsewhere(None, &first).unwrap();
    assert!(
        row.changed && arrived.iter().any(|sent| !sent.unsure),
        "the row says {:?} for the new variant (changed: {}); the one that went is known as: {arrived:?}",
        row.state,
        row.changed
    );
}

/// A number typed on the wrong row, whose files are gone: the copy of the other declaration is
/// taken for it.
#[test]
fn a_number_typed_on_the_wrong_row_does_not_rename_it_at_every_look() {
    let folder = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::in_memory().unwrap();
    let may = "D300_98765438_2026-05";
    let june = "D300_98765438_2026-06";
    let signed = pdf(may, &d300(5, 1), Signed::Beside);
    std::fs::write(folder.path().join(format!("{may}.xml")), d300(5, 1)).unwrap();
    std::fs::write(folder.path().join(format!("{may}.pdf")), &signed).unwrap();
    std::fs::write(folder.path().join(format!("{june}.xml")), d300(6, 1)).unwrap();
    let look = |ledger: &mut Ledger| {
        let found = Shelf::default().look(folder.path());
        ledger.filings_found(&found).unwrap();
        ledger.filings().unwrap()
    };
    let rows = look(&mut ledger);
    let id = |name: &str| rows.iter().find(|r| r.name == name).unwrap().id;
    let sent = goes(&mut ledger, id(may), false).unwrap();
    ledger
        .filing_answered(&admin(), sent, &Sent::Taken("1100000077".into()))
        .unwrap();
    std::fs::create_dir(folder.path().join("depuse")).unwrap();
    std::fs::write(folder.path().join("depuse/1100000077.pdf"), &signed).unwrap();
    ledger
        .filing_numbers(&admin(), id(june), "1100000077", "")
        .unwrap();
    std::fs::remove_file(folder.path().join(format!("{june}.xml"))).unwrap();
    let mut names = Vec::new();
    for _ in 0..3 {
        let rows = look(&mut ledger);
        names = rows
            .iter()
            .map(|r| (r.name.clone(), r.period.clone(), r.state))
            .collect();
    }
    assert!(
        names.iter().all(|(name, ..)| name.len() <= june.len() + 30),
        "{names:?}"
    );
}

/// Another program writes every month under one name; each month is signed, sent and copied.
#[test]
fn one_name_for_each_month_with_the_copies_of_what_was_sent() {
    let folder = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::in_memory().unwrap();
    let mut clock = std::time::SystemTime::now() - std::time::Duration::from_secs(864_000);
    let mut put = |place: &str, bytes: &[u8]| {
        let path = folder.path().join(place);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        clock += std::time::Duration::from_secs(600);
        let file = std::fs::File::options().append(true).open(path).unwrap();
        file.set_modified(clock).unwrap();
    };
    let look = |ledger: &mut Ledger| {
        let mut rows = Vec::new();
        for _ in 0..2 {
            let found = Shelf::default().look(folder.path());
            ledger.filings_found(&found).unwrap();
            rows = ledger.filings().unwrap();
        }
        rows
    };
    let mut numbers = Vec::new();
    for month in 5..=7_u32 {
        put("Decont TVA.xml", d300(month, 1).as_bytes());
        let rows = look(&mut ledger);
        let said: Vec<_> = rows
            .iter()
            .map(|r| (r.name.clone(), r.period.clone(), r.state, r.conflict))
            .collect();
        let row = rows.iter().find(|r| r.name == "Decont TVA").unwrap();
        assert_eq!(
            (
                row.period.clone(),
                row.state,
                row.changed,
                row.conflict,
                row.signed
            ),
            (format!("2026-{month:02}"), State::Xml, false, false, false),
            "{said:?}"
        );
        assert_eq!(rows.len(), (month - 4) as usize, "{said:?}");
        // Signed in the program: the PDF of the month before went to ANAF, so it is replaced.
        let signed = pdf("Decont_TVA", &d300(month, 1), Signed::Beside);
        put("Decont TVA.pdf", &signed);
        let rows = look(&mut ledger);
        let row = rows.iter().find(|r| r.name == "Decont TVA").unwrap();
        assert!(row.signed && row.state == State::Signed, "{row:?}");
        let sent = goes(&mut ledger, row.id, false).unwrap();
        let number = format!("11000000{month:02}");
        ledger
            .filing_answered(&admin(), sent, &Sent::Taken(number.clone()))
            .unwrap();
        put(&format!("depuse/{number}.pdf"), &signed);
        numbers.push((format!("2026-{month:02}"), number));
        let rows = look(&mut ledger);
        let said: Vec<_> = rows
            .iter()
            .map(|r| {
                (
                    r.name.clone(),
                    r.period.clone(),
                    r.state,
                    r.receipt_id.clone(),
                )
            })
            .collect();
        assert_eq!(rows.len(), (month - 4) as usize, "{said:?}");
        for (period, number) in &numbers {
            let row = rows.iter().find(|r| r.period == *period);
            let row = row.unwrap_or_else(|| panic!("{period} is gone: {said:?}"));
            assert_eq!(
                (
                    row.state,
                    row.receipt_id.as_str(),
                    row.changed,
                    row.conflict
                ),
                (State::Waiting, number.as_str(), false, false),
                "{said:?}"
            );
        }
    }
}

/// The window was opened on the first variant and left; the second variant was signed, sent and
/// taken by ANAF; then the folder is tidied, and the copy in `depuse` is what is left.
#[test]
fn a_forgotten_copy_of_the_window_does_not_make_a_sent_declaration_look_unsent() {
    let folder = tempfile::tempdir().unwrap();
    let name = "D300_98765438_2026-03";
    let put = |place: &str, bytes: &[u8], at| {
        let path = folder.path().join(place);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        later(&path, at);
    };
    let look = |ledger: &mut Ledger| {
        let found = Shelf::default().look(folder.path());
        ledger.filings_found(&found).unwrap();
        let rows = ledger.filings().unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows[0].clone()
    };
    let mut ledger = Ledger::in_memory().unwrap();
    put(
        &format!("semnare-20261231-120000-1/{name}.xml"),
        d300(3, 1).as_bytes(),
        0,
    );
    put(&format!("{name}.xml"), d300(3, 2).as_bytes(), 60);
    let signed = pdf(name, &d300(3, 2), Signed::Beside);
    put(&format!("{name}.pdf"), &signed, 120);
    let id = look(&mut ledger).id;
    let sent = goes(&mut ledger, id, false).unwrap();
    ledger
        .filing_answered(&admin(), sent, &Sent::Taken("1100000077".into()))
        .unwrap();
    put("depuse/1100000077.pdf", &signed, 180);
    assert_eq!(look(&mut ledger).state, State::Waiting);
    for gone in ["xml", "pdf"] {
        std::fs::remove_file(folder.path().join(format!("{name}.{gone}"))).unwrap();
    }
    let row = look(&mut ledger);
    assert!(
        row.state == State::Waiting && !row.changed,
        "the row: {:?}, changed {}, its XML {:?}",
        row.state,
        row.changed,
        row.xml_path()
    );
}

/// The same for a declaration that came as a PDF and was signed in the program: the check has
/// written its XML into the folder, and the corrected PDF comes after that.
#[test]
fn a_newer_unsigned_pdf_is_not_passed_by_after_the_check_wrote_the_xml() {
    let folder = tempfile::tempdir().unwrap();
    let name = "D300_98765438_2026-03";
    let put = |place: &str, bytes: &[u8], at| {
        let path = folder.path().join(place);
        std::fs::write(&path, bytes).unwrap();
        later(&path, at);
    };
    put(&format!("{name}.xml"), d300(3, 5).as_bytes(), 0);
    put(
        &format!("{name}.pdf"),
        &pdf(name, &d300(3, 5), Signed::Beside),
        0,
    );
    put("decont.pdf", &pdf(name, &d300(3, 6), Signed::No), 3600);
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .filings_found(&Shelf::default().look(folder.path()))
        .unwrap();
    let rows = ledger.filings().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert!(row.newer && row.signed && !row.conflict, "{row:?}");
}
