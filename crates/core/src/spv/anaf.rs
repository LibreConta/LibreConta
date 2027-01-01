//! The web services of ANAF as the public documents describe them (read 27 Dec 2026):
//!
//! - OAuth: "Procedura de înregistrare a aplicațiilor" (static.anaf.ro).
//! - e-Factura: "Prezentare servicii web RO e-Factura", the swagger pages of the services
//!   and "Limite apeluri API" (mfinante.gov.ro).
//! - e-Transport: "Serviciile eTransport" of 29 July 2024 and its swagger pages.
//! - Register of VAT payers: `doc_WS_V9.txt` (static.anaf.ro).
//!
//! The requests go through [`Http`]. The program has one that uses the network; the tests
//! have one that answers like the services. Every answer is hostile input: its size is
//! limited and its values are checked. No error carries a header or a token.

use std::collections::HashMap;

use chrono::NaiveDate;
use serde::Serialize;
use serde_json::{Value, json};

use super::{
    Message, PartnerData, SpvClient, TransportMessage, TransportReceipt, TransportState, Upload,
    UploadState,
};
use crate::base64;
use crate::xml;
use crate::{Error, Result};

pub const OAUTH: &str = "https://logincert.anaf.ro/anaf-oauth2/v1";
pub const EFACTURA: &str = "https://api.anaf.ro/prod/FCTEL/rest";
pub const ETRANSPORT: &str = "https://api.anaf.ro/prod/ETRANSPORT/ws/v1";
pub const REGISTER: &str = "https://webservicesp.anaf.ro/api/PlatitorTvaRest/v9/tva";

/// The largest file that SPV takes for an invoice.
const INVOICE_LIMIT: usize = 10 * 1024 * 1024;
/// The largest file of the validator, of the PDF service and of e-Transport.
const SMALL_LIMIT: usize = 5 * 1024 * 1024;
/// Answers that are not files.
const TEXT_LIMIT: usize = 4 * 1024 * 1024;
const PAGES: u64 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    /// The online shops; ANAF takes neither.
    Put,
    Patch,
}

pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
    /// The longest answer that is read.
    pub limit: usize,
}

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Sends one request. A failure of the network is [`Error::Unanswered`].
pub trait Http: Send + Sync {
    fn send(&self, request: Request) -> Result<Response>;
}

fn unanswered(why: &str) -> Error {
    Error::Unanswered(why.to_owned())
}

/// A message of ANAF, shortened and without control characters.
fn said(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(500)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn refused(text: &str) -> Error {
    Error::Invalid(format!("ANAF: {}", said(text)))
}

/// The errors of the HTTP layer of the services.
fn status(response: &Response) -> Result<()> {
    let body = || {
        let value: Value = serde_json::from_slice(&response.body).unwrap_or_default();
        ["message", "error_description", "error", "eroare"]
            .iter()
            .find_map(|key| value.get(*key)?.as_str().map(said))
            .unwrap_or_default()
    };
    match response.status {
        200 => Ok(()),
        401 | 403 => Err(Error::Refused(
            "ANAF a refuzat accesul (403). Verificați drepturile certificatului în SPV sau \
             generați din nou codul de acces",
        )),
        429 => Err(Error::Refused(
            "Prea multe apeluri către ANAF (429). Încercați din nou peste un minut",
        )),
        // Neither a yes nor a clear no.
        201..=399 | 500..=599 => Err(unanswered(&format!(
            "eroare tehnică a serverului ({})",
            response.status
        ))),
        other => Err(refused(&format!("cerere respinsă ({other}) {}", body()))),
    }
}

/// The text of a percent encoded query value.
pub(crate) fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

/// The page where the holder of the certificate allows the application.
pub fn authorize_url(client_id: &str, redirect_uri: &str, state: &str) -> String {
    format!(
        "{OAUTH}/authorize?response_type=code&client_id={}&redirect_uri={}&token_content_type=jwt\
         &state={}",
        encoded(client_id),
        encoded(redirect_uri),
        encoded(state)
    )
}

/// The tokens of one authorisation.
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    /// Seconds that the access token still lasts.
    pub lasts: i64,
}

fn token(http: &dyn Http, id: &str, secret: &str, form: &[(&str, &str)]) -> Result<Tokens> {
    let body: Vec<String> = form
        .iter()
        .map(|(k, v)| format!("{k}={}", encoded(v)))
        .collect();
    let password = base64::encode(format!("{id}:{secret}").as_bytes());
    let response = http.send(Request {
        method: Method::Post,
        url: format!("{OAUTH}/token"),
        headers: vec![
            ("Authorization", format!("Basic {password}")),
            (
                "Content-Type",
                "application/x-www-form-urlencoded".to_owned(),
            ),
        ],
        body: body.join("&").into_bytes(),
        limit: TEXT_LIMIT,
    })?;
    let value: Value = serde_json::from_slice(&response.body).unwrap_or_default();
    let text = |key: &str| value.get(key).and_then(Value::as_str);
    if let Some(error) = text("error") {
        return Err(Error::Invalid(format!(
            "ANAF nu a dat codul de acces ({}). Generați din nou codul de acces",
            said(error)
        )));
    }
    status(&response)?;
    let (Some(access), Some(refresh)) = (text("access_token"), text("refresh_token")) else {
        return Err(refused("răspunsul nu conține codul de acces"));
    };
    let usable =
        |t: &str| !t.is_empty() && t.len() <= 16_000 && t.bytes().all(|b| b.is_ascii_graphic());
    if !usable(access) || !usable(refresh) {
        return Err(refused("codul de acces primit nu este valid"));
    }
    // ANAF: the access token lasts 90 days.
    let lasts = value.get("expires_in").and_then(Value::as_i64);
    Ok(Tokens {
        access: access.to_owned(),
        refresh: refresh.to_owned(),
        lasts: lasts.filter(|l| *l > 0).unwrap_or(90 * 86_400),
    })
}

/// Exchanges the code of the authorisation page for tokens. The code lasts a minute.
pub fn exchange_code(
    http: &dyn Http,
    client_id: &str,
    secret: &str,
    redirect_uri: &str,
    code: &str,
) -> Result<Tokens> {
    token(
        http,
        client_id,
        secret,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("token_content_type", "jwt"),
        ],
    )
}

/// New tokens from the refresh token, without the certificate. Both are replaced.
pub fn refresh_tokens(
    http: &dyn Http,
    client_id: &str,
    secret: &str,
    refresh: &str,
) -> Result<Tokens> {
    token(
        http,
        client_id,
        secret,
        &[("grant_type", "refresh_token"), ("refresh_token", refresh)],
    )
}

/// Asks ANAF to cancel a token. `kind` is `refresh_token` or `access_token`. True only when ANAF
/// says that it did: without a certificate its door can also answer with the page that asks for
/// one, and then the token is still good.
pub fn revoke(
    http: &dyn Http,
    client_id: &str,
    secret: &str,
    kind: &str,
    token: &str,
) -> Result<bool> {
    let password = base64::encode(format!("{client_id}:{secret}").as_bytes());
    let answer = http.send(Request {
        method: Method::Post,
        url: format!("{OAUTH}/revoke"),
        headers: vec![
            ("Authorization", format!("Basic {password}")),
            (
                "Content-Type",
                "application/x-www-form-urlencoded".to_owned(),
            ),
        ],
        body: format!("token={}&token_type_hint={kind}", encoded(token)).into_bytes(),
        limit: TEXT_LIMIT,
    })?;
    let text = String::from_utf8_lossy(&answer.body);
    let complains = |value: &Value| {
        let keys = ["error", "error_description", "eroare", "message"];
        !value.is_object() || keys.iter().any(|key| value.get(*key).is_some())
    };
    let silent = text.trim().is_empty()
        || serde_json::from_str::<Value>(text.trim()).is_ok_and(|value| !complains(&value));
    Ok(answer.status == 200 && silent)
}

/// The service of ANAF that only says hello to a valid token.
const HELLO: &str = "https://api.anaf.ro/TestOauth/jaxrs/hello?name=LibreConta";

pub fn test_access(http: &dyn Http, token: &str) -> Result<()> {
    status(&http.send(Request {
        method: Method::Get,
        url: HELLO.to_owned(),
        headers: vec![("Authorization", format!("Bearer {token}"))],
        body: Vec::new(),
        limit: TEXT_LIMIT,
    })?)
}

/// What ANAF says about an application, asked without a certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Known {
    /// There is no such client.
    Unknown,
    /// The client exists, the secret is another one.
    Secret,
    Good,
}

/// Asks for tokens with a refresh token that cannot exist. ANAF looks at the application before
/// it looks at the token, so the kind of refusal tells which of the two codes is wrong.
pub fn check_application(http: &dyn Http, id: &str, secret: &str) -> Result<Known> {
    let password = base64::encode(format!("{id}:{secret}").as_bytes());
    let response = http.send(Request {
        method: Method::Post,
        url: format!("{OAUTH}/token"),
        headers: vec![
            ("Authorization", format!("Basic {password}")),
            (
                "Content-Type",
                "application/x-www-form-urlencoded".to_owned(),
            ),
        ],
        body: b"grant_type=refresh_token&refresh_token=0".to_vec(),
        limit: TEXT_LIMIT,
    })?;
    let value: Value = serde_json::from_slice(&response.body).unwrap_or_default();
    let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    match text("error") {
        "" => Err(unanswered("răspunsul nu poate fi citit")),
        "invalid_client" if text("error_description").contains("client_id") => Ok(Known::Unknown),
        "invalid_client" => Ok(Known::Secret),
        _ => Ok(Known::Good),
    }
}

/// An identifier that ANAF gives: digits only.
fn index(text: &str) -> Result<String> {
    if text.is_empty() || text.len() > 20 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(refused("răspunsul conține un identificator nevalid"));
    }
    Ok(text.to_owned())
}

/// A value that is text in one service and a number in another.
fn text_of(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => said(text),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

fn errors_of(value: &Value) -> Vec<String> {
    let list = value.get("Errors").and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .filter_map(|e| e.get("errorMessage")?.as_str().map(said))
        .take(50)
        .collect()
}

/// An answer 200 to an upload that does not say what happened: ANAF may have the file.
fn unclear() -> Error {
    unanswered("răspunsul nu poate fi citit")
}

fn object(body: &[u8]) -> Result<Value> {
    serde_json::from_slice(body).map_err(|_| refused("răspunsul nu poate fi citit"))
}

/// The services, called with an access token.
pub struct Anaf<'a> {
    http: &'a dyn Http,
    token: String,
    /// Seconds since 1970, for the interval of the paginated list.
    now: i64,
    /// Asked before every request; its refusal keeps the request here.
    allowed: Box<dyn Fn() -> Result<()> + 'a>,
}

impl<'a> Anaf<'a> {
    pub fn new(http: &'a dyn Http, token: String, now: i64) -> Self {
        Anaf {
            http,
            token,
            now,
            allowed: Box::new(|| Ok(())),
        }
    }

    /// The same client, which sends a request only while `allowed` agrees.
    pub(super) fn only_while(mut self, allowed: impl Fn() -> Result<()> + 'a) -> Self {
        self.allowed = Box::new(allowed);
        self
    }

    /// One request with its answer 200, of any size.
    fn answered(
        &self,
        method: Method,
        url: String,
        content: Option<(&str, &[u8])>,
        limit: usize,
    ) -> Result<Response> {
        let mut headers = vec![("Authorization", format!("Bearer {}", self.token))];
        let mut body = Vec::new();
        if let Some((kind, bytes)) = content {
            headers.push(("Content-Type", kind.to_owned()));
            body = bytes.to_vec();
        }
        (self.allowed)()?;
        let response = self.http.send(Request {
            method,
            url,
            headers,
            body,
            limit,
        })?;
        status(&response)?;
        Ok(response)
    }

    fn send(
        &self,
        method: Method,
        url: String,
        content: Option<(&str, &[u8])>,
        limit: usize,
    ) -> Result<Response> {
        let response = self.answered(method, url, content, limit)?;
        if response.body.len() > limit {
            return Err(refused("răspunsul este prea mare"));
        }
        Ok(response)
    }

    /// Sends a file that ANAF keeps. What cannot be read in an answer 200 is
    /// [`Error::Unanswered`], so that the file is not sent a second time by itself.
    fn upload_file(&self, url: String, kind: &str, file: &[u8]) -> Result<Vec<u8>> {
        let content = Some((kind, file));
        let response = self.answered(Method::Post, url, content, TEXT_LIMIT)?;
        if response.body.len() > TEXT_LIMIT {
            return Err(unclear());
        }
        Ok(response.body)
    }

    fn get(&self, url: String) -> Result<Response> {
        self.send(Method::Get, url, None, TEXT_LIMIT)
    }

    /// The messages of one answer of a list, or the error that it names.
    fn page(&self, url: String) -> Result<std::result::Result<Value, String>> {
        let value = object(&self.get(url)?.body)?;
        match value.get("eroare").and_then(Value::as_str) {
            Some(error) => Ok(Err(said(error))),
            None => Ok(Ok(value)),
        }
    }
}

fn messages_of(value: &Value) -> Result<Vec<Message>> {
    let list = value.get("mesaje").and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .take(10_000)
        .map(|m| {
            Ok(Message {
                id: index(&text_of(m, "id"))?,
                upload_id: index(&text_of(m, "id_solicitare"))?,
                kind: text_of(m, "tip"),
                created: text_of(m, "data_creare"),
                details: text_of(m, "detalii"),
            })
        })
        .collect()
}

/// `header` answers of the upload and of the message state: its attributes and errors.
fn header(body: &[u8]) -> Result<xml::Node> {
    let root = xml::parse(body)?;
    if root.name != "header" {
        return Err(refused("răspunsul nu poate fi citit"));
    }
    Ok(root)
}

fn header_errors(root: &xml::Node) -> String {
    let errors: Vec<String> = root
        .all("Errors")
        .map(|e| said(e.attribute("errorMessage")))
        .take(20)
        .collect();
    errors.join("; ")
}

/// `FACT1` for an invoice, `FCN` for a credit note.
fn standard(credit_note: bool) -> &'static str {
    if credit_note { "FCN" } else { "FACT1" }
}

/// The messages of the validator and of the PDF service.
fn validator_messages(value: &Value) -> Vec<String> {
    let list = value.get("Messages").and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .filter_map(|m| m.get("message")?.as_str().map(said))
        .take(100)
        .collect()
}

impl SpvClient for Anaf<'_> {
    fn upload(&mut self, cui: &str, xml: &str, upload: Upload) -> Result<String> {
        if xml.len() > INVOICE_LIMIT {
            return Err(Error::Refused("SPV primește fișiere de cel mult 10 MB"));
        }
        let service = if upload.consumer {
            "uploadb2c"
        } else {
            "upload"
        };
        let standard = match () {
            _ if upload.message => "RASP",
            _ if upload.credit_note => "CN",
            _ => "UBL",
        };
        let mut url = format!(
            "{EFACTURA}/{service}?standard={standard}&cif={}",
            encoded(cui)
        );
        for (on, name) in [
            (upload.external, "extern"),
            (upload.self_billed, "autofactura"),
            (upload.enforcement, "executare"),
        ] {
            if on {
                url.push_str(&format!("&{name}=DA"));
            }
        }
        let body = self.upload_file(url, "text/plain", xml.as_bytes())?;
        let root = header(&body).map_err(|_| unclear())?;
        match root.attribute("ExecutionStatus") {
            "0" => index(root.attribute("index_incarcare")).map_err(|_| unclear()),
            // The one documented no.
            "1" => Err(refused(&header_errors(&root))),
            _ => Err(unclear()),
        }
    }

    fn state(&mut self, upload_id: &str) -> Result<UploadState> {
        let url = format!("{EFACTURA}/stareMesaj?id_incarcare={}", index(upload_id)?);
        let root = header(&self.get(url)?.body)?;
        let download = || index(root.attribute("id_descarcare"));
        match root.attribute("stare") {
            "ok" => Ok(UploadState::Accepted {
                download_id: download()?,
            }),
            "nok" => Ok(UploadState::Rejected {
                download_id: download()?,
            }),
            "in prelucrare" => Ok(UploadState::Processing),
            "XML cu erori nepreluat de sistem" => Ok(UploadState::Refused),
            _ => Err(refused(&header_errors(&root))),
        }
    }

    fn messages(&mut self, cui: &str, days: u32) -> Result<Vec<Message>> {
        let days = days.clamp(1, 60);
        let cui = encoded(cui);
        let url = format!("{EFACTURA}/listaMesajeFactura?zile={days}&cif={cui}");
        let error = match self.page(url)? {
            Ok(value) => return messages_of(&value),
            Err(error) => error,
        };
        if error.starts_with("Nu exista mesaje") {
            return Ok(Vec::new());
        }
        // More than 500 messages come only page by page.
        if !error.contains("500") {
            return Err(refused(&error));
        }
        // The start is never older than 60 days, and the end never in the future.
        let start = (self.now - i64::from(days) * 86_400 + 60) * 1_000;
        let end = (self.now - 1) * 1_000;
        let mut all = Vec::new();
        for page in 1..=PAGES {
            let url = format!(
                "{EFACTURA}/listaMesajePaginatieFactura?startTime={start}&endTime={end}\
                 &cif={cui}&pagina={page}"
            );
            let value = self.page(url)?.map_err(|e| refused(&e))?;
            all.extend(messages_of(&value)?);
            let pages = value.get("numar_total_pagini").and_then(Value::as_u64);
            if page >= pages.unwrap_or(1) {
                break;
            }
        }
        Ok(all)
    }

    fn download(&mut self, id: &str) -> Result<Vec<u8>> {
        let url = format!("{EFACTURA}/descarcare?id={}", index(id)?);
        let body = self.send(Method::Get, url, None, xml::ZIP_LIMIT)?.body;
        if xml::is_zip(&body) {
            return Ok(body);
        }
        // Errors come as JSON, also with status 200.
        let value = object(&body)?;
        Err(refused(&text_of(&value, "eroare")))
    }

    fn validate(&mut self, xml: &str, credit_note: bool) -> Result<Vec<String>> {
        if xml.len() > SMALL_LIMIT {
            return Err(Error::Refused("Validatorul ANAF primește cel mult 5 MB"));
        }
        let url = format!("{EFACTURA}/validare/{}", standard(credit_note));
        let content = Some(("text/plain", xml.as_bytes()));
        let value = object(&self.send(Method::Post, url, content, TEXT_LIMIT)?.body)?;
        match value.get("stare").and_then(Value::as_str) {
            Some("ok") => Ok(Vec::new()),
            Some("nok") => Ok(validator_messages(&value)),
            _ => Err(refused("răspunsul validatorului nu poate fi citit")),
        }
    }

    fn pdf(&mut self, xml: &str, credit_note: bool) -> Result<Vec<u8>> {
        if xml.len() > SMALL_LIMIT {
            return Err(Error::Refused(
                "Serviciul PDF al ANAF primește cel mult 5 MB",
            ));
        }
        let url = format!("{EFACTURA}/transformare/{}", standard(credit_note));
        let content = Some(("text/plain", xml.as_bytes()));
        let body = self.send(Method::Post, url, content, xml::ZIP_LIMIT)?.body;
        if body.starts_with(b"%PDF-") {
            return Ok(body);
        }
        let messages = validator_messages(&object(&body)?);
        Err(refused(&messages.join("; ")))
    }

    fn transport_upload(&mut self, cui: &str, xml: &str) -> Result<TransportReceipt> {
        if xml.len() > SMALL_LIMIT {
            return Err(Error::Refused(
                "e-Transport primește fișiere de cel mult 5 MB",
            ));
        }
        let url = format!("{ETRANSPORT}/upload/ETRANSP/{}/2", encoded(cui));
        let body = self.upload_file(url, "application/xml", xml.as_bytes())?;
        let value = object(&body).map_err(|_| unclear())?;
        match value.get("ExecutionStatus").and_then(Value::as_i64) {
            Some(0) => {}
            Some(1) => return Err(refused(&errors_of(&value).join("; "))),
            _ => return Err(unclear()),
        }
        let uit = text_of(&value, "UIT");
        if uit.len() > 20 || !uit.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(unclear());
        }
        Ok(TransportReceipt {
            upload_id: index(&text_of(&value, "index_incarcare")).map_err(|_| unclear())?,
            uit,
        })
    }

    fn transport_state(&mut self, upload_id: &str) -> Result<TransportState> {
        let url = format!("{ETRANSPORT}/stareMesaj/{}", index(upload_id)?);
        let value = object(&self.get(url)?.body)?;
        match value.get("stare").and_then(Value::as_str) {
            Some("ok") => Ok(TransportState::Accepted),
            Some("in prelucrare") => Ok(TransportState::Processing),
            Some("nok") => Ok(TransportState::Rejected(errors_of(&value))),
            Some("XML cu erori nepreluat de sistem") => Ok(TransportState::Rejected(vec![
                "XML cu erori nepreluat de sistem".to_owned(),
            ])),
            _ => Err(refused(&errors_of(&value).join("; "))),
        }
    }

    fn transport_messages(&mut self, cui: &str, days: u32) -> Result<Vec<TransportMessage>> {
        let url = format!("{ETRANSPORT}/lista/{}/{}", days.clamp(1, 60), encoded(cui));
        let value = object(&self.get(url)?.body)?;
        let errors = errors_of(&value).join("; ");
        if !errors.is_empty() {
            if errors.starts_with("Nu exista mesaje") {
                return Ok(Vec::new());
            }
            return Err(refused(&errors));
        }
        let list = value.get("mesaje").and_then(Value::as_array);
        Ok(list
            .into_iter()
            .flatten()
            .take(10_000)
            .map(|m| {
                let inner = m.get("mesaje").and_then(Value::as_array);
                let notes: Vec<String> = inner
                    .into_iter()
                    .flatten()
                    .map(|n| format!("{}: {}", text_of(n, "tip"), text_of(n, "mesaj")))
                    .take(20)
                    .collect();
                TransportMessage {
                    uit: text_of(m, "uit"),
                    upload_id: text_of(m, "id_incarcare"),
                    created: text_of(m, "data_creare"),
                    operation: text_of(m, "tip_op"),
                    partner: text_of(m, "pc_den"),
                    vehicle: text_of(m, "nr_veh"),
                    notes: notes.join("; "),
                }
            })
            .collect())
    }

    /// The public register. It needs no access code; at most one call a second.
    fn lookup(&mut self, cui: &str, date: NaiveDate) -> Result<Option<PartnerData>> {
        (self.allowed)()?;
        register(self.http, cui, date)
    }
}

/// The most tax codes of one request to the register.
pub const REGISTER_BATCH: usize = 100;

/// What the register of VAT payers says about a tax code.
pub fn register(http: &dyn Http, cui: &str, date: NaiveDate) -> Result<Option<PartnerData>> {
    let cui: u64 = cui
        .parse()
        .map_err(|_| Error::Refused("Codul fiscal are doar cifre"))?;
    Ok(register_many(http, &[cui], date)?.remove(&cui))
}

/// What the register says about the tax codes that it knows. Only the codes and the date
/// are sent. The documents allow 100 codes in a request and one request a second; the
/// caller keeps the pause.
pub fn register_many(
    http: &dyn Http,
    cuis: &[u64],
    date: NaiveDate,
) -> Result<HashMap<u64, PartnerData>> {
    if cuis.len() > REGISTER_BATCH {
        return Err(Error::OutOfRange("Coduri fiscale într-o cerere"));
    }
    let date = date.to_string();
    let body: Vec<Value> = cuis
        .iter()
        .map(|cui| json!({ "cui": cui, "data": date }))
        .collect();
    let response = http.send(Request {
        method: Method::Post,
        url: REGISTER.to_owned(),
        headers: vec![("Content-Type", "application/json".to_owned())],
        body: Value::Array(body).to_string().into_bytes(),
        limit: TEXT_LIMIT,
    })?;
    status(&response)?;
    let value = object(&response.body)?;
    let Some(found) = value.get("found").and_then(Value::as_array) else {
        return Err(refused("răspunsul registrului nu poate fi citit"));
    };
    let mut answers = HashMap::new();
    for found in found.iter().take(cuis.len()) {
        let cui = found
            .get("date_generale")
            .map_or_else(String::new, |g| text_of(g, "cui"));
        // Only a code that was asked for is taken.
        match cui.parse() {
            Ok(cui) if cuis.contains(&cui) => {
                answers.insert(cui, partner_data(found));
            }
            _ => return Err(refused("răspunsul registrului nu poate fi citit")),
        }
    }
    Ok(answers)
}

fn partner_data(found: &Value) -> PartnerData {
    let empty = Value::Null;
    let group = |name: &str| found.get(name).unwrap_or(&empty);
    let general = group("date_generale");
    let office = group("adresa_sediu_social");
    let yes = |value: &Value, key: &str| value.get(key).and_then(Value::as_bool) == Some(true);
    let number = text_of(office, "snumar_Strada");
    let mut address = text_of(office, "sdenumire_Strada");
    if !number.is_empty() {
        address = format!("{address} nr. {number}");
    }
    let details = text_of(office, "sdetalii_Adresa");
    if !details.is_empty() {
        address = format!("{address}, {details}");
    }
    let or = |first: String, second: String| if first.is_empty() { second } else { first };
    PartnerData {
        name: text_of(general, "denumire"),
        trade_register: text_of(general, "nrRegCom"),
        county: text_of(office, "scod_JudetAuto"),
        city: text_of(office, "sdenumire_Localitate"),
        address: or(address.trim().to_owned(), text_of(general, "adresa")),
        postal_code: or(
            text_of(office, "scod_Postal"),
            text_of(general, "codPostal"),
        ),
        vat: yes(group("inregistrare_scop_Tva"), "scpTVA"),
        cash_vat: yes(group("inregistrare_RTVAI"), "statusTvaIncasare"),
        efactura: yes(general, "statusRO_e_Factura"),
        inactive: yes(group("stare_inactiv"), "statusInactivi"),
    }
}
