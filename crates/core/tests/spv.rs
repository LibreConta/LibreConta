//! The client of SPV against a double that answers like the documented services, with
//! their errors and limits. Nothing leaves this computer.
//!
//! The texts of the answers are those of the swagger pages and documents of ANAF and MF
//! (read 27 Dec 2026).
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::sync::Mutex;

use common::{books, day, header, line, user, validated};
use libreconta_core::company::Company;
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::spv::{
    Anaf, Checked, EFACTURA, ETRANSPORT, Http, Method, OAUTH, REGISTER, Request, Response,
    SpvClient, SpvStore, TransportState, Upload, UploadState,
};
use libreconta_core::{Error, Result};

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;
const CODE: &str = "cod-de-autorizare";
/// `Basic base64("client-1:secret-1")`.
const BASIC: &str = "Basic Y2xpZW50LTE6c2VjcmV0LTE=";

#[derive(Default)]
struct State {
    /// The refresh token that ANAF still accepts, and how many access tokens it gave.
    refresh: String,
    issued: u32,
    /// Every request as `METHOD url`.
    calls: Vec<String>,
    uploads: Vec<(String, String)>,
    /// What `stareMesaj` answers for each upload index.
    states: HashMap<String, (&'static str, String)>,
    /// `id, id_solicitare, tip`.
    messages: Vec<(String, String, &'static str)>,
    archives: HashMap<String, Vec<u8>>,
    state_queries: HashMap<String, u32>,
    downloads: HashMap<String, u32>,
    /// Forces the next answer of the API.
    next: Option<Forced>,
}

#[derive(Clone, Copy)]
enum Forced {
    Status(u16),
    Silence,
}

#[derive(Default)]
struct Double {
    state: Mutex<State>,
}

fn answer(status: u16, body: impl Into<Vec<u8>>) -> Result<Response> {
    Ok(Response {
        status,
        body: body.into(),
    })
}

fn xml(body: &str) -> Result<Response> {
    answer(
        200,
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{body}"),
    )
}

fn upload_error(message: &str) -> Result<Response> {
    xml(&format!(
        "<header xmlns=\"mfp:anaf:dgti:spv:respUploadFisier:v1\" dateResponse=\"202108051144\" \
         ExecutionStatus=\"1\"><Errors errorMessage=\"{message}\"/></header>"
    ))
}

fn state_header(rest: &str) -> Result<Response> {
    xml(&format!(
        "<header xmlns=\"mfp:anaf:dgti:efactura:stareMesajFactura:v1\"{rest}"
    ))
}

fn query<'a>(url: &'a str, name: &str) -> &'a str {
    url.split(['?', '&'])
        .find_map(|p| p.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_default()
}

impl Double {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn token(&self, request: &Request) -> Result<Response> {
        let mut state = self.lock();
        let form = String::from_utf8(request.body.clone()).unwrap();
        let basic = request
            .headers
            .iter()
            .any(|(k, v)| *k == "Authorization" && v == BASIC);
        if !basic {
            // As ANAF answered on 30.12.2026 to an application that does not exist.
            let known = request
                .headers
                .iter()
                .any(|(k, v)| *k == "Authorization" && v.starts_with("Basic Y2xpZW50LTE6"));
            return match known {
                true => answer(400, r#"{"error":"invalid_client"}"#),
                false => answer(
                    400,
                    r#"{"error":"invalid_client","error_description":"Invalid client_id x"}"#,
                ),
            };
        }
        let grant = query(&format!("?{form}"), "grant_type").to_owned();
        let granted = match grant.as_str() {
            "authorization_code" => {
                form.contains(&format!("code={CODE}&"))
                    && form.contains("redirect_uri=https%3A%2F%2Fexemplu.ro%2Fanaf")
                    && form.contains("token_content_type=jwt")
            }
            "refresh_token" => {
                form == format!("grant_type=refresh_token&refresh_token={}", state.refresh)
            }
            _ => false,
        };
        if !granted {
            return answer(400, r#"{"error":"invalid_grant"}"#);
        }
        state.issued += 1;
        state.refresh = format!("refresh-{}", state.issued);
        answer(
            200,
            format!(
                r#"{{"access_token":"access-{}","refresh_token":"{}","expires_in":{},"token_type":"Bearer"}}"#,
                state.issued,
                state.refresh,
                90 * DAY
            ),
        )
    }

    fn api(&self, request: &Request) -> Result<Response> {
        let url = request.url.as_str();
        let mut state = self.lock();
        let bearer = format!("Bearer access-{}", state.issued);
        if !request
            .headers
            .iter()
            .any(|(k, v)| *k == "Authorization" && *v == bearer)
        {
            return answer(403, "Forbidden");
        }
        match state.next.take() {
            Some(Forced::Status(status)) => return answer(status, "{}"),
            Some(Forced::Silence) => return Err(Error::Unanswered("timp depășit".into())),
            None => {}
        }
        if let Some(path) = url.strip_prefix(ETRANSPORT) {
            return etransport(&mut state, path, &request.body);
        }
        if url.starts_with("https://api.anaf.ro/TestOauth/") {
            return answer(200, "Hello");
        }
        let path = url.strip_prefix(EFACTURA).unwrap_or(url);
        match path.split('?').next().unwrap() {
            "/upload" | "/uploadb2c" => {
                if query(url, "cif") != "98765438" {
                    return upload_error("Nu aveti drept in SPV pentru CIF=1243");
                }
                if request.body.len() > 10 * 1024 * 1024 {
                    return upload_error("Marime fisier transmis mai mare de 10 MB.");
                }
                let body = String::from_utf8(request.body.clone()).unwrap();
                state.uploads.push((path.to_owned(), body));
                xml(&format!(
                    "<header xmlns=\"mfp:anaf:dgti:spv:respUploadFisier:v1\" \
                     dateResponse=\"202108051140\" ExecutionStatus=\"0\" index_incarcare=\"{}\"/>",
                    5000 + state.uploads.len()
                ))
            }
            "/stareMesaj" => {
                let id = query(url, "id_incarcare").to_owned();
                let count = state.state_queries.entry(id.clone()).or_default();
                *count += 1;
                // At most 100 questions a day about one message.
                if *count > 100 {
                    return state_header(
                        "><Errors errorMessage=\"S-au facut deja 100 de verificari\"/></header>",
                    );
                }
                match state.states.get(&id) {
                    None => state_header(&format!(
                        "><Errors errorMessage=\"Nu exista factura cu id_incarcare= {id}\"/></header>"
                    )),
                    Some(("in prelucrare", _)) => state_header(" stare=\"in prelucrare\"/>"),
                    Some((stare, download)) => state_header(&format!(
                        " stare=\"{stare}\" id_descarcare=\"{download}\"/>"
                    )),
                }
            }
            "/listaMesajeFactura" => {
                let days: u32 = query(url, "zile").parse().unwrap();
                assert!((1..=60).contains(&days));
                if state.messages.is_empty() {
                    return answer(
                        200,
                        format!(
                            r#"{{"eroare":"Nu exista mesaje in ultimele {days} zile","titlu":"Lista Mesaje"}}"#
                        ),
                    );
                }
                if state.messages.len() > 500 {
                    return answer(
                        200,
                        r#"{"eroare":"Lista de mesaje este mai mare decat numarul de 500 elemente permise in pagina. Folositi endpoint-ul cu paginatie","titlu":"Lista Mesaje"}"#,
                    );
                }
                answer(200, list(&state.messages, None))
            }
            "/listaMesajePaginatieFactura" => {
                let start: i64 = query(url, "startTime").parse().unwrap();
                let end: i64 = query(url, "endTime").parse().unwrap();
                assert!(start > (NOW - 60 * DAY) * 1000 && end < NOW * 1000);
                let page: usize = query(url, "pagina").parse().unwrap();
                let pages = state.messages.len().div_ceil(500);
                let part: Vec<_> = state.messages.chunks(500).nth(page - 1).unwrap().to_vec();
                answer(200, list(&part, Some(pages)))
            }
            "/descarcare" => {
                let id = query(url, "id").to_owned();
                let count = state.downloads.entry(id.clone()).or_default();
                *count += 1;
                // At most 10 downloads a day of one message.
                if *count > 10 {
                    return answer(
                        200,
                        r#"{"eroare":"S-au facut deja 10 descarcari de mesaj in cursul zilei","titlu":"Descarcare mesaj"}"#,
                    );
                }
                match state.archives.get(&id) {
                    Some(archive) => answer(200, archive.clone()),
                    None => answer(
                        200,
                        format!(
                            r#"{{"eroare":"Pentru id={id} nu exista inregistrata nici o factura","titlu":"Descarcare mesaj"}}"#
                        ),
                    ),
                }
            }
            "/validare/FACT1" => {
                if String::from_utf8_lossy(&request.body).contains("<cbc:ID>REFUZ-1</cbc:ID>") {
                    answer(
                        200,
                        r#"{"stare":"nok","Messages":[{"message":"E: validari globale SCHEMATRON eroare: [BR-CO-09]"}],"trace_id":"x"}"#,
                    )
                } else {
                    answer(200, r#"{"stare":"ok","trace_id":"x"}"#)
                }
            }
            "/transformare/FACT1" => answer(200, &b"%PDF-1.7 ..."[..]),
            other => panic!("unexpected {other}"),
        }
    }
}

/// The answers of e-Transport, which are JSON.
fn etransport(state: &mut State, path: &str, body: &[u8]) -> Result<Response> {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match parts.as_slice() {
        ["upload", "ETRANSP", cif, "2"] => {
            if *cif != "98765438" {
                return answer(
                    200,
                    r#"{"Errors":[{"errorMessage":"Nu aveti drept in SPV pentru CIF=1243"}],"ExecutionStatus":1}"#,
                );
            }
            state
                .uploads
                .push((path.to_owned(), String::from_utf8(body.to_vec()).unwrap()));
            answer(
                200,
                r#"{"dateResponse":"202212231132","ExecutionStatus":0,"index_incarcare":7001,"UIT":"3V0P0L0P0T3JUW46","trace_id":"x","atentie":"Codul UIT este valabil din momentul in care apare ca valid dupa apelul de stare"}"#,
            )
        }
        ["stareMesaj", "7001"] => answer(200, r#"{"stare":"ok","ExecutionStatus":0}"#),
        ["stareMesaj", "7002"] => answer(
            200,
            r#"{"Errors":[{"errorMessage":"UIT-ul nu poate fi identificat."}],"stare":"nok","ExecutionStatus":1}"#,
        ),
        ["stareMesaj", "7003"] => answer(200, r#"{"stare":"in prelucrare","ExecutionStatus":0}"#),
        ["stareMesaj", _] => answer(
            200,
            r#"{"Errors":[{"errorMessage":"S-au facut deja 100 de verificari, pentru id-incarcare solicitat, in cursul zilei"}],"ExecutionStatus":1}"#,
        ),
        ["lista", "60", "98765438"] => answer(
            200,
            r#"{"mesaje":[{"uit":"3V0P0L0P0T3JUW46","id_incarcare":"7001","data_creare":"20221010144008","tip_op":"30","pc_den":"SC TEST SRL","nr_veh":"B00AAA"},{"id_incarcare":"7002","mesaje":[{"tip":"ERR","mesaj":"Nu a fost identificat UIT-ul"}]}],"ExecutionStatus":0}"#,
        ),
        ["lista", _, _] => answer(
            200,
            r#"{"Errors":[{"errorMessage":"Nu exista mesaje in ultimele 5 zile"}],"ExecutionStatus":1}"#,
        ),
        other => panic!("unexpected {other:?}"),
    }
}

fn list(messages: &[(String, String, &str)], pages: Option<usize>) -> String {
    let entries: Vec<String> = messages
        .iter()
        .map(|(id, upload, kind)| {
            format!(
                r#"{{"data_creare":"202610311452","cif":"98765438","id_solicitare":"{upload}","detalii":"Factura cu id_incarcare={upload}","tip":"{kind}","id":"{id}"}}"#
            )
        })
        .collect();
    let pages = pages.map_or_else(String::new, |p| format!(r#","numar_total_pagini":{p}"#));
    format!(
        r#"{{"mesaje":[{}],"serial":"1234AA456","cui":"98765438","titlu":"Lista Mesaje"{pages}}}"#,
        entries.join(",")
    )
}

impl Http for Double {
    fn send(&self, request: Request) -> Result<Response> {
        let method = if request.method == Method::Get {
            "GET"
        } else {
            "POST"
        };
        self.lock().calls.push(format!("{method} {}", request.url));
        if request.url == format!("{OAUTH}/token") {
            return self.token(&request);
        }
        if request.url == REGISTER {
            let body = String::from_utf8(request.body).unwrap();
            assert!(body.contains(r#""cui":1243"#), "{body}");
            return answer(
                200,
                r#"{"cod":200,"message":"SUCCESS","found":[{"date_generale":{"cui":1243,"denumire":"CLIENT SRL","nrRegCom":"J12/5/2020","statusRO_e_Factura":true},"inregistrare_scop_Tva":{"scpTVA":true},"inregistrare_RTVAI":{"statusTvaIncasare":false},"stare_inactiv":{"statusInactivi":false},"adresa_sediu_social":{"sdenumire_Strada":"Str. Lungă","snumar_Strada":"7","sdenumire_Localitate":"Cluj-Napoca","scod_JudetAuto":"CJ","scod_Postal":"400000"}}],"notFound":[]}"#,
            );
        }
        self.api(&request)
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

fn unsure() -> Actor {
    Actor {
        confirmed: false,
        ..user()
    }
}

fn not_admin() -> Actor {
    Actor {
        admin: false,
        ..user()
    }
}

const STATE: &str = "cerere-1";

/// The address that ANAF returns to after the authorisation.
fn returned(code: &str) -> String {
    format!("https://exemplu.ro/anaf?code={code}&state={STATE}")
}

/// Asks for the authorisation page, which a code is then accepted for.
fn open_page(store: &SpvStore, company: &Company) -> String {
    store
        .authorization_url(&user(), company, STATE, NOW)
        .unwrap()
}

/// A store with the connection on and an access code.
fn connected(double: &Double) -> (tempfile::TempDir, SpvStore) {
    let folder = tempfile::tempdir().unwrap();
    let store = SpvStore::new(folder.path());
    store.switch(&user(), &company(), true).unwrap();
    store
        .set_application(&user(), "client-1", "secret-1", "https://exemplu.ro/anaf")
        .unwrap();
    open_page(&store, &company());
    store
        .connect(&user(), &company(), &returned(CODE), double, NOW)
        .unwrap();
    (folder, store)
}

#[test]
fn the_connection_is_off_until_an_admin_turns_it_on() {
    let double = Double::default();
    let folder = tempfile::tempdir().unwrap();
    let store = SpvStore::new(folder.path());
    let company = company();
    assert!(!store.status(&company).unwrap().enabled);
    assert!(store.client(&company, &double, NOW).is_err());
    assert!(matches!(
        store.switch(&not_admin(), &company, true),
        Err(Error::AdminOnly)
    ));
    let asked = store.switch(&unsure(), &company, true);
    assert!(
        matches!(&asked, Err(Error::Confirm(q)) if q.contains("către ANAF")),
        "{asked:?}"
    );
    assert!(!store.enabled(&company).unwrap());

    store
        .set_application(&user(), "client-1", "secret-1", "https://exemplu.ro/anaf")
        .unwrap();
    // Without the connection not even the code is exchanged.
    assert!(
        store
            .connect(&user(), &company, CODE, &double, NOW)
            .is_err()
    );
    assert!(double.lock().calls.is_empty());

    store.switch(&user(), &company, true).unwrap();
    // The switch belongs to this company and its tax code.
    let other = Company {
        tax_code: "1243".into(),
        ..company.clone()
    };
    assert!(!store.enabled(&other).unwrap());
    let url = open_page(&store, &company);
    assert_eq!(
        url,
        format!(
            "{OAUTH}/authorize?response_type=code&client_id=client-1\
             &redirect_uri=https%3A%2F%2Fexemplu.ro%2Fanaf&token_content_type=jwt&state={STATE}"
        )
    );
    let pasted = returned(CODE);
    assert!(
        store
            .connect(&not_admin(), &company, &pasted, &double, NOW)
            .is_err()
    );
    let wrong = store.connect(&user(), &company, &returned("altceva"), &double, NOW);
    assert!(wrong.unwrap_err().to_string().contains("invalid_grant"));
    // A code alone, another site, another request and a late answer are not taken.
    let calls = double.lock().calls.len();
    for foreign in [
        CODE.to_owned(),
        format!("https://alt-site.ro/anaf?code={CODE}&state={STATE}"),
        format!("https://exemplu.ro@alt-site.ro/anaf?code={CODE}&state={STATE}"),
        format!("https://exemplu.ro/anaf?code={CODE}&state=alta-cerere"),
        format!("https://exemplu.ro/anaf?code={CODE}"),
    ] {
        let taken = store.connect(&user(), &company, &foreign, &double, NOW);
        assert!(taken.is_err(), "{foreign}");
    }
    let late = store.connect(&user(), &company, &pasted, &double, NOW + 600);
    assert!(late.is_err());
    assert_eq!(double.lock().calls.len(), calls);
    // The browser shows the address without the default port.
    let pasted = format!("https://Exemplu.ro:443/anaf?state={STATE}&code={CODE}#x");
    store
        .connect(&user(), &company, &pasted, &double, NOW)
        .unwrap();
    // The request is used up.
    assert!(
        store
            .connect(&user(), &company, &pasted, &double, NOW)
            .is_err()
    );

    let status = store.status(&company).unwrap();
    assert!(status.connected && status.has_secret);
    assert_eq!(status.access_expires, NOW + 90 * DAY);
    assert_eq!(status.refresh_expires, NOW + 365 * DAY);
    let shown = serde_json::to_string(&status).unwrap();
    for secret in ["access-1", "refresh-1", "secret-1"] {
        assert!(!shown.contains(secret), "{shown}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = folder.path().join("spv.json");
        let mode = std::fs::metadata(file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    store.forget(&company.code).unwrap();
    let status = store.status(&company).unwrap();
    assert!(status.connected && !status.enabled);
    assert!(store.reset(&user()).unwrap().is_some());
    assert!(!store.status(&company).unwrap().connected);
    assert!(store.client(&company, &double, NOW).is_err());
    assert!(store.reset(&user()).unwrap().is_none(), "nothing is left");
}

#[test]
fn the_reason_of_anaf_is_told_when_it_gives_no_code() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    open_page(&store, &company());
    let calls = double.lock().calls.len();
    let said = |rest: &str, at: i64| {
        let address = format!("https://exemplu.ro/anaf?{rest}");
        let answer = store.connect(&user(), &company(), &address, &double, at);
        answer.unwrap_err().to_string()
    };
    let denied = said(&format!("error=access_denied&state={STATE}"), NOW + 3_600);
    assert!(
        denied.starts_with("ANAF a refuzat autorizarea (access_denied)"),
        "{denied}"
    );
    let other = said(&format!("state={STATE}&error=invalid_request"), NOW);
    assert!(other.contains("ID client"), "{other}");
    // What stands in the address is not repeated as it is.
    let odd = said(&format!("error=<b>%0ARău&state={STATE}"), NOW);
    assert!(odd.contains("(bu)") && !odd.contains('<'), "{odd}");
    // The answer to the request of somebody else says nothing here.
    let foreign = said("error=access_denied&state=alta", NOW);
    assert!(!foreign.contains("refuzat"), "{foreign}");
    assert_eq!(double.lock().calls.len(), calls, "ANAF is not asked");
    assert!(store.status(&company()).unwrap().connected);
}

#[test]
fn an_access_counts_as_cancelled_only_when_anaf_says_so() {
    /// The status and the text for the one token and for the other.
    struct Door((u16, &'static str), (u16, &'static str));
    impl Http for Door {
        fn send(&self, request: Request) -> Result<Response> {
            assert_eq!(request.url, format!("{OAUTH}/revoke"));
            assert!(request.headers.contains(&("Authorization", BASIC.into())));
            let body = String::from_utf8(request.body).unwrap();
            let (status, text) = match body.as_str() {
                "token=refresh-1&token_type_hint=refresh_token" => self.0,
                "token=access-1&token_type_hint=access_token" => self.1,
                other => panic!("{other}"),
            };
            match status {
                0 => Err(Error::Unanswered("timp depășit".into())),
                status => answer(status, text),
            }
        }
    }
    let good = (200, "");
    for (door, cancelled) in [
        (Door(good, good), true),
        (Door((200, "{}"), good), true),
        // The page that asks for the certificate, with and without a move to it.
        (Door((302, ""), good), false),
        (Door((200, "<html>Autentificare</html>"), good), false),
        (Door((200, r#"{"error":"invalid_client"}"#), good), false),
        (Door((200, r#"{"eroare":"Nu aveti drept"}"#), good), false),
        (Door((200, "[]"), good), false),
        (
            Door((400, r#"{"error":"unsupported_token_type"}"#), good),
            false,
        ),
        (Door((0, ""), good), false),
        // The other token would still open the door for months.
        (Door(good, (302, "")), false),
        (Door(good, (0, "")), false),
    ] {
        let (_folder, store) = connected(&Double::default());
        let forgotten = store.reset(&user()).unwrap().unwrap();
        assert_eq!(forgotten.lasts, NOW + 365 * DAY);
        let (one, other) = (door.0, door.1);
        assert_eq!(forgotten.cancel(&door), cancelled, "{one:?} {other:?}");
        assert!(!store.status(&company()).unwrap().connected);
    }
}

#[test]
fn the_two_codes_are_checked_at_anaf_before_they_are_kept() {
    let double = Double::default();
    let folder = tempfile::tempdir().unwrap();
    let store = SpvStore::new(folder.path());
    let check = |id: &str, secret: &str| store.check(&user(), id, secret, &double);
    assert_eq!(check("client-1", "secret-1").unwrap(), Checked::Good);
    // Copied with the spaces and the line end around them.
    assert_eq!(check(" client-1\n", "\tsecret-1 ").unwrap(), Checked::Good);
    assert_eq!(check("client-2", "secret-1").unwrap(), Checked::Unknown);
    assert_eq!(check("client-1", "altul").unwrap(), Checked::Secret);
    assert_eq!(check("secret-1", "client-1").unwrap(), Checked::Swapped);
    for (id, secret) in [("", "secret-1"), ("client-1", ""), ("x", "x"), ("ș", "y")] {
        assert!(check(id, secret).is_err(), "{id} {secret}");
    }
    assert!(
        store
            .check(&not_admin(), "client-1", "secret-1", &double)
            .is_err()
    );
    assert!(
        !store.status(&company()).unwrap().has_secret,
        "nothing is kept"
    );
    // Once kept, the secret need not be pasted again.
    store
        .set_application(
            &user(),
            " client-1 ",
            "secret-1\n",
            "https://exemplu.ro/anaf",
        )
        .unwrap();
    assert_eq!(check("client-1", "").unwrap(), Checked::Good);
}

#[test]
fn one_access_serves_the_companies_that_the_admin_ticks() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    let first = company();
    let second = Company {
        code: "0002".into(),
        name: "A doua SRL".into(),
        tax_code: "1243".into(),
        ..company()
    };
    let all = [first.clone(), second.clone()];
    let codes = |list: &[&str]| list.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>();
    let on = store.connected_companies(&all).unwrap();
    assert_eq!(on, std::slice::from_ref(&first.code));
    assert!(
        store
            .connect_companies(&not_admin(), &all, &codes(&["0002"]))
            .is_err()
    );
    // A company that is added is asked about, by name; one that is left out only stops.
    let question = store.connect_companies(&unsure(), &all, &codes(&[&first.code, "0002"]));
    assert!(question.unwrap_err().to_string().contains("A doua SRL"));
    assert!(!store.enabled(&second).unwrap());
    store
        .connect_companies(&user(), &all, &codes(&["0002"]))
        .unwrap();
    assert!(store.enabled(&second).unwrap() && !store.enabled(&first).unwrap());
    store.test(&double).unwrap();
    // The certificate is asked for only near the end, and only for a company that uses it.
    let month = 30 * DAY;
    assert_eq!(store.certificate_due(&second, NOW, month).unwrap(), None);
    let near = NOW + 340 * DAY;
    assert!(
        store
            .certificate_due(&second, near, month)
            .unwrap()
            .is_some()
    );
    assert_eq!(store.certificate_due(&first, near, month).unwrap(), None);
}

#[test]
fn the_access_is_renewed_before_it_ends() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    let calls = |double: &Double| {
        double
            .lock()
            .calls
            .iter()
            .filter(|c| c.ends_with("/token"))
            .count()
    };
    store.client(&company(), &double, NOW + 80 * DAY).unwrap();
    assert_eq!(calls(&double), 1);
    let mut client = store.client(&company(), &double, NOW + 88 * DAY).unwrap();
    assert_eq!(calls(&double), 2);
    // The new token is used, and the refresh token was replaced.
    assert!(client.messages("98765438", 30).unwrap().is_empty());
    assert_eq!(
        store.status(&company()).unwrap().refresh_expires,
        NOW + 88 * DAY + 365 * DAY
    );
    // A year without use: only the certificate helps.
    let late = store.client(&company(), &double, NOW + 500 * DAY);
    assert!(late.err().unwrap().to_string().contains("expirat"));
    // ANAF refuses the refresh token (revoked).
    double.lock().refresh = "altul".into();
    let refused = store.client(&company(), &double, NOW + 177 * DAY);
    assert!(refused.err().unwrap().to_string().contains("invalid_grant"));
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

fn sale_file(ledger: &mut Ledger, to: i64, number: &str) -> i64 {
    let head = header(Direction::Out, number, to, "2026-03-10");
    let id = validated(ledger, &head, &[line("1", "100", "707")]);
    ledger
        .efactura_generate(&user(), &company(), id)
        .unwrap()
        .id
}

fn zipped(name: &str, content: &str) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    let options = zip::write::SimpleFileOptions::default();
    for (name, content) in [
        (format!("{name}.xml"), content),
        (format!("semnatura_{name}.xml"), "<Signature/>"),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    out.into_inner()
}

/// An invoice of another company to ours, as the sender would upload it.
fn incoming() -> String {
    let mut ledger = books();
    let partner = Partner {
        name: "VÂNZĂTOR SRL".into(),
        tax_code: "RO98765438".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        ..Partner::default()
    };
    let to = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &partner)
        .unwrap()
        .id;
    let supplier = Company {
        name: "FURNIZOR SRL".into(),
        tax_code: "1235".into(),
        ..company()
    };
    let head = header(Direction::Out, "FF-9", to, "2026-03-11");
    let goods = NewLine {
        name: "Hârtie".into(),
        ..line("5", "20", "707")
    };
    let id = validated(&mut ledger, &head, &[goods]);
    let file = ledger.efactura_generate(&user(), &supplier, id).unwrap();
    ledger.efactura_file(file.id).unwrap().1
}

#[test]
fn an_invoice_is_sent_and_its_answers_are_read() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    let company = company();
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let first = sale_file(&mut ledger, to, "A1");
    let second = sale_file(&mut ledger, to, "A2");
    let mut client = store.client(&company, &double, NOW).unwrap();

    // Refusals of the service: access, limit, an error of the upload, no answer.
    double.lock().next = Some(Forced::Status(429));
    let throttled = ledger.efactura_send(&user(), &company, first, &mut client);
    assert!(throttled.unwrap_err().to_string().contains("429"));
    let elsewhere = Company {
        tax_code: "1243".into(),
        ..company.clone()
    };
    let refused = ledger.efactura_send(&user(), &elsewhere, first, &mut client);
    assert!(refused.unwrap_err().to_string().contains("Nu aveti drept"));
    double.lock().next = Some(Forced::Silence);
    let lost = ledger.efactura_send(&user(), &company, first, &mut client);
    assert!(matches!(lost, Err(Error::Unanswered(_))));
    // ANAF may have it: a second try is a question.
    let again = ledger.efactura_send(&unsure(), &company, first, &mut client);
    assert!(matches!(again, Err(Error::Confirm(_))), "{again:?}");

    assert_eq!(
        ledger
            .efactura_send(&user(), &company, first, &mut client)
            .unwrap(),
        "5001"
    );
    ledger
        .efactura_send(&user(), &company, second, &mut client)
        .unwrap();
    assert!(
        double
            .lock()
            .calls
            .iter()
            .any(|c| c.ends_with("/upload?standard=UBL&cif=98765438"))
    );

    double
        .lock()
        .states
        .insert("5001".into(), ("in prelucrare", String::new()));
    double
        .lock()
        .states
        .insert("5002".into(), ("nok", "902".into()));
    double.lock().archives.insert(
        "902".into(),
        zipped(
            "5002",
            "<header xmlns=\"mfp:anaf:dgti:efactura:mesajEroriFactuta:v1\">\
             <Error errorMessage=\"[BR-CO-09]-prefix\"/></header>",
        ),
    );
    assert_eq!(ledger.efactura_refresh(&user(), &mut client).unwrap(), 1);
    let files = ledger.efactura_files().unwrap();
    assert_eq!(files[0].state, "sent");
    assert_eq!(
        (files[1].state.as_str(), files[1].message.as_str()),
        ("rejected", "[BR-CO-09]-prefix")
    );
    double
        .lock()
        .states
        .insert("5001".into(), ("ok", "901".into()));
    assert_eq!(ledger.efactura_refresh(&user(), &mut client).unwrap(), 1);
    assert_eq!(ledger.efactura_files().unwrap()[0].state, "accepted");
    let history = ledger
        .efactura_history(ledger.efactura_files().unwrap()[0].document)
        .unwrap();
    let said: Vec<&str> = history.iter().map(|e| e.text.as_str()).collect();
    assert!(
        said.iter().any(|t| t.starts_with("Netransmisă")),
        "{said:?}"
    );
    assert!(said.iter().any(|t| t.starts_with("Acceptată")), "{said:?}");
}

#[test]
fn a_reading_of_spv_brings_invoices_errors_and_messages() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    let company = company();
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let file = sale_file(&mut ledger, to, "A1");
    let mut client = store.client(&company, &double, NOW).unwrap();
    ledger
        .efactura_send(&user(), &company, file, &mut client)
        .unwrap();
    {
        let mut state = double.lock();
        state
            .states
            .insert("5001".into(), ("in prelucrare", String::new()));
        state.messages = vec![
            ("71".into(), "5001".into(), "FACTURA TRIMISA"),
            ("72".into(), "8800".into(), "FACTURA PRIMITA"),
            ("73".into(), "5001".into(), "MESAJ CUMPARATOR PRIMIT"),
            ("74".into(), "8801".into(), "FACTURA PRIMITA"),
        ];
        state
            .archives
            .insert("72".into(), zipped("8800", &incoming()));
        state.archives.insert(
            "73".into(),
            zipped(
                "5001",
                "<header xmlns=\"mfp:anaf:dgti:spv:reqMesaj:v1\" index_incarcare=\"5001\" \
                 message=\"Lipsește o cutie\"/>",
            ),
        );
    }
    let synced = ledger.spv_sync(&user(), &company, &mut client).unwrap();
    // The fourth has no archive: it is reported and asked for again later.
    assert_eq!(
        (synced.received, synced.messages, synced.answered),
        (1, 3, 1)
    );
    assert!(
        synced.warnings[0].contains("nu exista"),
        "{:?}",
        synced.warnings
    );
    assert_eq!(ledger.efactura_files().unwrap()[0].state, "accepted");
    let received = ledger.efactura_received().unwrap();
    assert_eq!(
        (received[0].upload_id.as_str(), received[0].number.as_str()),
        ("8800", "FF-9")
    );
    let messages = ledger.spv_messages(false).unwrap();
    let said = messages
        .iter()
        .find(|m| m.kind == "MESAJ CUMPARATOR PRIMIT")
        .unwrap();
    assert_eq!(
        (said.text.as_str(), said.number.as_deref()),
        ("Lipsește o cutie", Some("A1"))
    );
    assert!(ledger.spv_message_file("73").is_ok());
    ledger.spv_message_read(&user(), "73", true).unwrap();

    // The accepted answer and what was read leave the main view; the history has all.
    double.lock().messages.pop();
    let synced = ledger.spv_sync(&user(), &company, &mut client).unwrap();
    assert_eq!((synced.received, synced.messages), (0, 0));
    let shown: Vec<String> = ledger
        .spv_messages(false)
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(shown, ["72"]);
    assert_eq!(ledger.spv_messages(true).unwrap().len(), 3);
    assert_eq!(double.lock().downloads["72"], 1, "downloaded once");

    // A message to the issuer of the received invoice.
    let sent = ledger
        .efactura_message_issuer(
            &user(),
            &company,
            received[0].id,
            "Marfa a fost refuzată <1>",
            &mut client,
        )
        .unwrap();
    assert_eq!(sent, "5002");
    let (path, body) = double.lock().uploads.last().unwrap().clone();
    assert!(path.contains("standard=RASP"), "{path}");
    assert!(
        body.contains("index_incarcare=\"8800\" message=\"Marfa a fost refuzată &lt;1&gt;\""),
        "{body}"
    );
    let long = "x".repeat(501);
    assert!(
        ledger
            .efactura_message_issuer(&user(), &company, received[0].id, &long, &mut client)
            .is_err()
    );
}

#[test]
fn issued_invoices_of_other_programs_come_when_the_option_is_on() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    let company = company();
    let mut ledger = books();
    let other = {
        let mut elsewhere = books();
        let to = buyer(&mut elsewhere);
        let file = sale_file(&mut elsewhere, to, "EXT-3");
        elsewhere.efactura_file(file).unwrap().1
    };
    {
        let mut state = double.lock();
        state.messages = vec![("81".into(), "9900".into(), "FACTURA TRIMISA")];
        state.archives.insert("81".into(), zipped("9900", &other));
    }
    let mut client = store.client(&company, &double, NOW).unwrap();
    let synced = ledger.spv_sync(&user(), &company, &mut client).unwrap();
    assert_eq!(synced.issued, 0);
    assert!(double.lock().downloads.is_empty());

    let mut settings = ledger.efactura_settings().unwrap();
    settings.import_issued = true;
    ledger.save_efactura_settings(&user(), &settings).unwrap();
    let mut fresh = books();
    fresh.save_efactura_settings(&user(), &settings).unwrap();
    let synced = fresh.spv_sync(&user(), &company, &mut client).unwrap();
    assert_eq!(synced.issued, 1);
    let issued = fresh.efactura_issued().unwrap();
    assert_eq!(issued[0].number, "EXT-3");
    let document = fresh
        .efactura_import(&user(), issued[0].id, &Default::default())
        .unwrap();
    let saved = fresh.document(document).unwrap();
    assert_eq!(saved.header.direction, Direction::Out);
    assert_eq!(saved.partner_name, "CUMPĂRĂTOR SRL");
    assert_eq!(saved.total, common::lei("121"));
    assert_eq!(fresh.lines(document).unwrap()[0].account.as_str(), "707");
}

#[test]
fn long_lists_are_paged_and_daily_limits_are_reported() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    let mut client = store.client(&company(), &double, NOW).unwrap();
    double.lock().messages = (0..1_201)
        .map(|n| (format!("{}", 10_000 + n), format!("{n}"), "ERORI FACTURA"))
        .collect();
    assert_eq!(client.messages("98765438", 60).unwrap().len(), 1_201);
    let pages = double
        .lock()
        .calls
        .iter()
        .filter(|c| c.contains("listaMesajePaginatieFactura"))
        .count();
    assert_eq!(pages, 3);

    double
        .lock()
        .states
        .insert("1".into(), ("in prelucrare", String::new()));
    for _ in 0..100 {
        assert_eq!(client.state("1").unwrap(), UploadState::Processing);
    }
    assert!(client.state("1").unwrap_err().to_string().contains("100"));
    double
        .lock()
        .archives
        .insert("5".into(), zipped("5", "<a/>"));
    for _ in 0..10 {
        client.download("5").unwrap();
    }
    assert!(
        client
            .download("5")
            .unwrap_err()
            .to_string()
            .contains("10 descarcari")
    );
    assert!(client.state("abc").is_err());
    assert!(client.download("1&cif=2").is_err());
    let large = "x".repeat(10 * 1024 * 1024 + 1);
    assert!(
        client
            .upload("98765438", &large, Upload::default())
            .is_err()
    );
    double.lock().next = Some(Forced::Status(403));
    assert!(
        client
            .download("5")
            .unwrap_err()
            .to_string()
            .contains("403")
    );
}

#[test]
fn the_options_of_an_upload_the_validator_and_the_pdf() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    let company = company();
    let mut client = store.client(&company, &double, NOW).unwrap();
    let upload = Upload {
        consumer: true,
        external: true,
        self_billed: true,
        enforcement: true,
        ..Upload::default()
    };
    client.upload("98765438", "<Invoice/>", upload).unwrap();
    assert!(
        double.lock().calls.last().unwrap().ends_with(
            "/uploadb2c?standard=UBL&cif=98765438&extern=DA&autofactura=DA&executare=DA"
        )
    );
    assert_eq!(client.pdf("<Invoice/>", false).unwrap()[..5], *b"%PDF-");

    let mut ledger = books();
    let to = buyer(&mut ledger);
    let bad = sale_file(&mut ledger, to, "REFUZ-1");
    let mut settings = ledger.efactura_settings().unwrap();
    settings.online_validation = true;
    ledger.save_efactura_settings(&user(), &settings).unwrap();
    let refused = ledger.efactura_send(&user(), &company, bad, &mut client);
    assert!(refused.unwrap_err().to_string().contains("BR-CO-09"));
    assert_eq!(ledger.efactura_files().unwrap()[0].state, "rejected");
    // The validator does not answer: the local rules count, and the file goes.
    let good = sale_file(&mut ledger, to, "B-2");
    double.lock().next = Some(Forced::Status(500));
    ledger
        .efactura_send(&user(), &company, good, &mut client)
        .unwrap();
}

#[test]
fn the_register_fills_in_the_partner() {
    let double = Double::default();
    let mut ledger = books();
    let partner = Partner {
        name: "Client".into(),
        tax_code: "1243".into(),
        ..Partner::default()
    };
    let id = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &partner)
        .unwrap()
        .id;
    let mut client = Anaf::new(&double, String::new(), NOW);
    let found = client.lookup("1243", day("2026-03-10")).unwrap().unwrap();
    assert!(found.efactura && found.vat);
    let saved = ledger
        .apply_register(&user(), PartnerKind::Customer, id, &found)
        .unwrap();
    assert_eq!(
        (
            saved.tax_code.as_str(),
            saved.county.as_str(),
            saved.address.as_str()
        ),
        ("RO1243", "CJ", "Str. Lungă nr. 7")
    );
    assert_eq!(saved.trade_register, "J12/5/2020");
    assert!(client.lookup("RO1243", day("2026-03-10")).is_err());
}

#[test]
fn e_transport_is_uploaded_asked_and_listed() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    let mut client = store.client(&company(), &double, NOW).unwrap();
    let receipt = client
        .transport_upload("98765438", "<eTransport/>")
        .unwrap();
    assert_eq!(
        (receipt.upload_id.as_str(), receipt.uit.as_str()),
        ("7001", "3V0P0L0P0T3JUW46")
    );
    assert!(
        double
            .lock()
            .calls
            .last()
            .unwrap()
            .ends_with("/upload/ETRANSP/98765438/2")
    );
    let refused = client.transport_upload("1243", "<eTransport/>");
    assert!(refused.unwrap_err().to_string().contains("Nu aveti drept"));
    let large = "x".repeat(5 * 1024 * 1024 + 1);
    assert!(client.transport_upload("98765438", &large).is_err());

    assert_eq!(
        client.transport_state("7001").unwrap(),
        TransportState::Accepted
    );
    assert_eq!(
        client.transport_state("7002").unwrap(),
        TransportState::Rejected(vec!["UIT-ul nu poate fi identificat.".to_owned()])
    );
    assert_eq!(
        client.transport_state("7003").unwrap(),
        TransportState::Processing
    );
    assert!(
        client
            .transport_state("9")
            .unwrap_err()
            .to_string()
            .contains("100")
    );

    let messages = client.transport_messages("98765438", 90).unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].vehicle, "B00AAA");
    assert_eq!(messages[1].notes, "ERR: Nu a fost identificat UIT-ul");
    assert!(client.transport_messages("98765438", 5).unwrap().is_empty());
}

#[test]
fn a_sending_asks_everything_first_and_one_bad_index_does_not_stop_the_reading() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    let company = company();
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let first = sale_file(&mut ledger, to, "A1");
    let second = sale_file(&mut ledger, to, "A2");
    let mut client = store.client(&company, &double, NOW).unwrap();
    let documents: Vec<i64> = ledger
        .efactura_files()
        .unwrap()
        .iter()
        .map(|f| f.document)
        .collect();
    assert!(ledger.efactura_questions(&documents).unwrap().is_empty());
    ledger
        .efactura_send(&user(), &company, first, &mut client)
        .unwrap();
    let asked = ledger.efactura_questions(&documents).unwrap();
    assert_eq!(asked, ["Factura A1 a fost deja transmisă"]);

    // An index typed by hand that ANAF does not know, beside a good one.
    ledger
        .efactura_state(&user(), second, "sent", "999", "")
        .unwrap();
    double
        .lock()
        .states
        .insert("5001".into(), ("ok", "901".into()));
    assert_eq!(ledger.efactura_refresh(&user(), &mut client).unwrap(), 1);
    let files = ledger.efactura_files().unwrap();
    assert_eq!(
        (files[0].state.as_str(), files[1].state.as_str()),
        ("accepted", "sent")
    );

    // One access serves every company that is switched on.
    let other = Company {
        code: "0002".into(),
        tax_code: "1243".into(),
        ..company.clone()
    };
    assert!(store.client(&other, &double, NOW).is_err());
    store.switch(&user(), &other, true).unwrap();
    store.client(&other, &double, NOW).unwrap();

    // The invoice of an enforcement office says so at the upload.
    let third = sale_file(&mut ledger, to, "A3");
    let document = ledger.efactura_files().unwrap().last().unwrap().document;
    let extra = [("enforcement".to_owned(), "da".to_owned())].into();
    ledger
        .save_efactura_extra(&user(), document, &extra)
        .unwrap();
    ledger
        .efactura_send(&user(), &company, third, &mut client)
        .unwrap();
    assert!(
        double
            .lock()
            .calls
            .last()
            .unwrap()
            .ends_with("&executare=DA")
    );
}

#[test]
fn invoices_are_sent_by_themselves_only_when_an_admin_turned_it_on() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    let company = company();
    let mut ledger = books();
    let to = buyer(&mut ledger);
    for (number, date) in [
        ("A0", "2026-03-05"),
        ("A1", "2026-03-12"),
        ("A2", "2026-03-19"),
        ("A3", "2026-03-20"),
        ("H9", "2026-03-15"),
    ] {
        let head = header(Direction::Out, number, to, date);
        let id = validated(&mut ledger, &head, &[line("1", "100", "707")]);
        // A file made by hand may have been uploaded by hand: it stays.
        if number == "H9" {
            ledger.efactura_generate(&user(), &company, id).unwrap();
        }
    }
    let run = |ledger: &mut Ledger, today: &str| {
        ledger
            .efactura_auto_send(&company, &store, &double, common::day(today), NOW)
            .unwrap()
    };

    // Off until an Admin turns it on, after a question.
    assert!(run(&mut ledger, "2026-03-20").is_none());
    let mut settings = ledger.efactura_settings().unwrap();
    assert!(!settings.auto_send);
    settings.auto_send = true;
    let refused = ledger.save_efactura_settings(&not_admin(), &settings);
    assert!(matches!(refused, Err(Error::AdminOnly)));
    let asked = ledger.save_efactura_settings(&unsure(), &settings);
    assert!(matches!(asked, Err(Error::Confirm(_))), "{asked:?}");
    ledger.save_efactura_settings(&user(), &settings).unwrap();

    // Nothing without the connection of the company.
    store.switch(&user(), &company, false).unwrap();
    assert!(run(&mut ledger, "2026-03-20").is_none());
    assert!(double.lock().uploads.is_empty());
    store.switch(&user(), &company, true).unwrap();

    // The ten days before today; today's invoice waits for the next day.
    let report = run(&mut ledger, "2026-03-20").unwrap();
    let numbers: Vec<&str> = report.sent.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(numbers, ["A1", "A2"], "{:?}", report.failed);
    assert!(run(&mut ledger, "2026-03-20").is_none(), "once a day");
    assert_eq!(double.lock().uploads.len(), 2);

    // A limit of ANAF ends the run; the invoice goes the next day.
    double.lock().next = Some(Forced::Status(429));
    let report = run(&mut ledger, "2026-03-21").unwrap();
    assert!(report.sent.is_empty());
    assert!(report.failed[0].1.contains("429"), "{:?}", report.failed);
    let report = run(&mut ledger, "2026-03-22").unwrap();
    assert_eq!(report.sent[0].0, "A3", "{:?}", report.failed);

    // Without an answer ANAF may have the file: it is not sent again by itself.
    let head = header(Direction::Out, "A4", to, "2026-03-22");
    validated(&mut ledger, &head, &[line("1", "100", "707")]);
    double.lock().next = Some(Forced::Silence);
    assert!(run(&mut ledger, "2026-03-23").unwrap().sent.is_empty());
    let report = run(&mut ledger, "2026-03-24").unwrap();
    // The report names what waits for a person.
    let waiting: Vec<&str> = report.failed.iter().map(|(n, _)| n.as_str()).collect();
    assert!(report.sent.is_empty(), "{report:?}");
    assert_eq!(waiting, ["H9", "A4"], "{report:?}");
    assert_eq!(ledger.efactura_auto_reports().unwrap().len(), 5);
}

#[test]
fn the_upload_id_is_kept_on_a_sale_in_lei_and_in_currency() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    let company = company();
    let mut ledger = books();
    let to = buyer(&mut ledger);
    let lei_sale = validated(
        &mut ledger,
        &header(Direction::Out, "L1", to, "2026-03-10"),
        &[line("1", "100", "707")],
    );
    let currency_sale = {
        let new = FxHeader {
            header: header(Direction::Out, "V1", to, "2026-03-10"),
            currency: "EUR".into(),
            rate: Some("5".parse().unwrap()),
            reception_rate: None,
            duty_account: None,
            commission_account: None,
            excise_account: None,
            vat_account: None,
        };
        let id = ledger.save_fx_document(&user(), None, &new).unwrap().id;
        let goods = NewFxLine {
            line: NewLine {
                unit: "BUC".into(),
                ..line("2", "10", "707")
            },
            ..NewFxLine::default()
        };
        ledger.save_fx_line(&user(), id, None, &goods).unwrap();
        ledger.validate_documents(&user(), &[id]).unwrap();
        id
    };
    let mut client = store.client(&company, &double, NOW).unwrap();
    for (document, upload) in [(lei_sale, "5001"), (currency_sale, "5002")] {
        assert_eq!(ledger.document(document).unwrap().header.spv_id, "");
        let file = ledger
            .efactura_generate(&user(), &company, document)
            .unwrap();
        ledger
            .efactura_send(&user(), &company, file.id, &mut client)
            .unwrap();
        assert_eq!(ledger.document(document).unwrap().header.spv_id, upload);
    }
}

#[test]
fn an_issued_invoice_noted_while_its_import_was_off_comes_later() {
    let double = Double::default();
    let (_folder, store) = connected(&double);
    let company = company();
    let mut ledger = books();
    let other = {
        let mut elsewhere = books();
        let to = buyer(&mut elsewhere);
        let file = sale_file(&mut elsewhere, to, "EXT-4");
        elsewhere.efactura_file(file).unwrap().1
    };
    {
        let mut state = double.lock();
        state.messages = vec![("91".into(), "9910".into(), "FACTURA TRIMISA")];
        state.archives.insert("91".into(), zipped("9910", &other));
    }
    let mut client = store.client(&company, &double, NOW).unwrap();
    let synced = ledger.spv_sync(&user(), &company, &mut client).unwrap();
    assert_eq!((synced.messages, synced.issued), (1, 0));
    assert!(ledger.efactura_issued().unwrap().is_empty());

    let mut settings = ledger.efactura_settings().unwrap();
    settings.import_issued = true;
    ledger.save_efactura_settings(&user(), &settings).unwrap();
    let synced = ledger.spv_sync(&user(), &company, &mut client).unwrap();
    assert_eq!(synced.issued, 1);
    assert_eq!(ledger.efactura_issued().unwrap()[0].number, "EXT-4");
    // Once fetched it is not downloaded again.
    let synced = ledger.spv_sync(&user(), &company, &mut client).unwrap();
    assert_eq!(synced.issued, 0);
    assert_eq!(double.lock().downloads["91"], 1);
}
