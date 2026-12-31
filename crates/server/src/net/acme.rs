//! A small client of the protocol by which Let's Encrypt gives certificates (RFC 8555), with
//! the answer on port 80 (http-01) or on the port of HTTPS (tls-alpn-01, RFC 8737).

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use rcgen::{CertificateParams, CustomExtension, KeyPair, PKCS_ECDSA_P256_SHA256};
use ring::digest::{SHA256, digest};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair as _};
use rustls::crypto::ring::sign::any_supported_type;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::sign::CertifiedKey;
use serde_json::{Value, json};
use ureq::http::Response;
use ureq::{Agent, Body};

use super::certificate::Certificates;

pub(crate) const LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";
const JOSE: &str = "application/jose+json";
/// How often and how many times an answer is asked for again.
const PAUSE: Duration = Duration::from_secs(2);
const ROUNDS: u32 = 60;
const LARGEST: u64 = 1024 * 1024;

/// What Let's Encrypt finds on port 80, by the name of the file.
#[derive(Default)]
pub(crate) struct Answers(Mutex<HashMap<String, String>>);

impl Answers {
    pub(crate) fn of(&self, token: &str) -> Option<String> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.get(token).cloned()
    }

    pub(crate) fn put(&self, token: &str, answer: String) {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.insert(token.to_owned(), answer);
    }

    pub(crate) fn drop(&self, token: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(token);
    }
}

/// How Let's Encrypt can reach this computer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Proof {
    Port80,
    PortOfHttps,
}

/// The new certificate: its chain and its key, as they go into the files.
pub(crate) struct Given {
    pub(crate) chain: String,
    pub(crate) key: String,
}

pub(crate) fn base64url(bytes: &[u8]) -> String {
    let text = libreconta_core::base64::encode(bytes);
    text.trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

/// A new key of an account, as it is kept.
pub(crate) fn new_key() -> Result<String, String> {
    KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
        .map(|key| key.serialize_pem())
        .map_err(|_| "nu s-a putut face o cheie nouă".to_owned())
}

struct Account {
    key: EcdsaKeyPair,
    random: SystemRandom,
    /// The address of the account at the authority, once it is known.
    address: Option<String>,
    nonce: Option<String>,
    new_nonce: String,
}

impl Account {
    fn jwk(&self) -> Value {
        // The public key is a point: one byte, then both coordinates.
        let point = self.key.public_key().as_ref();
        json!({ "crv": "P-256", "kty": "EC", "x": base64url(&point[1..33]), "y": base64url(&point[33..65]) })
    }

    /// What proves that the answer comes from this account (RFC 7638).
    fn thumbprint(&self) -> String {
        let jwk = self.jwk();
        let text = format!(
            r#"{{"crv":"P-256","kty":"EC","x":{},"y":{}}}"#,
            jwk["x"], jwk["y"]
        );
        base64url(digest(&SHA256, text.as_bytes()).as_ref())
    }

    fn signed(&self, url: &str, nonce: &str, payload: Option<&Value>) -> Result<Value, String> {
        let mut head = json!({ "alg": "ES256", "nonce": nonce, "url": url });
        match &self.address {
            Some(address) => head["kid"] = json!(address),
            None => head["jwk"] = self.jwk(),
        }
        let head = base64url(head.to_string().as_bytes());
        let payload = payload.map_or_else(String::new, |p| base64url(p.to_string().as_bytes()));
        let signature = self
            .key
            .sign(&self.random, format!("{head}.{payload}").as_bytes())
            .map_err(|_| "cererea nu a putut fi semnată".to_owned())?;
        Ok(
            json!({ "protected": head, "payload": payload, "signature": base64url(signature.as_ref()) }),
        )
    }
}

/// The words for the refusals that happen, and the text of the authority for the rest.
fn refusal(problem: &Value) -> String {
    let detail = problem["detail"].as_str().unwrap_or_default();
    let kind = problem["type"].as_str().unwrap_or_default();
    let kind = kind.rsplit(':').next().unwrap_or_default();
    let said = match kind {
        "connection" => {
            "Let's Encrypt nu a ajuns la acest calculator: portul 80 (sau 443) nu este deschis din internet până aici"
        }
        "dns" => "numele nu are încă o adresă în DNS",
        "unauthorized" | "incorrectResponse" | "tls" => {
            "la acest nume a răspuns alt calculator sau alt program"
        }
        "rateLimited" => "s-au făcut prea multe cereri; mai încercați peste câteva ore",
        "caa" => {
            "domeniul nu dă voie lui Let's Encrypt să facă certificate (înregistrarea CAA din DNS)"
        }
        "rejectedIdentifier" => "Let's Encrypt nu dă certificate pentru acest nume",
        "invalidContact" | "unsupportedContact" => "adresa de e-mail nu este primită",
        _ => return format!("Let's Encrypt a refuzat: {detail}"),
    };
    format!("{said} ({detail})")
}

struct Authority<'a> {
    agent: &'a Agent,
    account: Account,
}

impl Authority<'_> {
    fn nonce(&mut self) -> Result<String, String> {
        if let Some(nonce) = self.account.nonce.take() {
            return Ok(nonce);
        }
        let answer = self
            .agent
            .head(&self.account.new_nonce)
            .call()
            .map_err(|e| unanswered(&e))?;
        header(&answer, "replay-nonce").ok_or_else(|| "răspuns fără număr de ordine".to_owned())
    }

    /// Nothing as `payload` only reads.
    fn ask(
        &mut self,
        url: &str,
        payload: Option<&Value>,
    ) -> Result<(Response<Body>, String), String> {
        let mut again = 0;
        loop {
            let nonce = self.nonce()?;
            let body = self.account.signed(url, &nonce, payload)?.to_string();
            let mut answer = self
                .agent
                .post(url)
                .header("content-type", JOSE)
                .send(body)
                .map_err(|e| unanswered(&e))?;
            self.account.nonce = header(&answer, "replay-nonce");
            let text = answer
                .body_mut()
                .with_config()
                .limit(LARGEST)
                .read_to_string()
                .map_err(|e| unanswered(&e))?;
            if answer.status().is_success() {
                return Ok((answer, text));
            }
            let problem: Value = serde_json::from_str(&text).unwrap_or_default();
            // The number was used already or is too old; the answer brought a new one.
            if problem["type"]
                .as_str()
                .is_some_and(|t| t.ends_with(":badNonce"))
                && again < 5
            {
                again += 1;
                continue;
            }
            return Err(refusal(&problem));
        }
    }

    fn read(&mut self, url: &str) -> Result<Value, String> {
        let (_, text) = self.ask(url, None)?;
        serde_json::from_str(&text).map_err(|_| "răspuns care nu poate fi citit".to_owned())
    }

    /// Asks until the state is no longer one of these.
    fn after(&mut self, url: &str, waiting: &[&str]) -> Result<Value, String> {
        for _ in 0..ROUNDS {
            let read = self.read(url)?;
            if !waiting.contains(&read["status"].as_str().unwrap_or_default()) {
                return Ok(read);
            }
            std::thread::sleep(PAUSE);
        }
        Err("Let's Encrypt nu a terminat verificarea la timp".to_owned())
    }
}

fn header(answer: &Response<Body>, name: &str) -> Option<String> {
    Some(answer.headers().get(name)?.to_str().ok()?.to_owned())
}

fn unanswered(error: &ureq::Error) -> String {
    let why = match error {
        ureq::Error::Timeout(_) => "timp depășit",
        ureq::Error::HostNotFound => "serverul nu a fost găsit; verificați legătura la internet",
        _ => "conexiunea nu a reușit; verificați legătura la internet",
    };
    format!("Let's Encrypt nu a răspuns: {why}")
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value[key]
        .as_str()
        .ok_or_else(|| "răspuns care nu poate fi citit".to_owned())
}

/// The certificate that says "yes, this name is mine" in the greeting of TLS.
fn alpn_answer(name: &str, authorization: &str) -> Result<CertifiedKey, String> {
    let failed = |_| "răspunsul pentru portul HTTPS nu a putut fi făcut".to_owned();
    let mut params = CertificateParams::new(vec![name.to_owned()]).map_err(failed)?;
    params.custom_extensions = vec![CustomExtension::new_acme_identifier(
        digest(&SHA256, authorization.as_bytes()).as_ref(),
    )];
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(failed)?;
    let made = params.self_signed(&key).map_err(failed)?;
    let secret = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key.serialize_der()));
    let signer = any_supported_type(&secret).map_err(|_| "cheie nefolosibilă".to_owned())?;
    Ok(CertifiedKey::new(vec![made.der().clone()], signer))
}

/// Where the answers are put while the authority looks for them.
pub(crate) struct Showing<'a> {
    pub(crate) answers: &'a Answers,
    pub(crate) certificates: &'a Certificates,
    pub(crate) proof: Proof,
}

/// Asks for a certificate for these names. `account` is the key that is kept between requests.
pub(crate) fn obtain(
    agent: &Agent,
    directory: &str,
    account: &str,
    email: &str,
    names: &[String],
    showing: &Showing<'_>,
) -> Result<Given, String> {
    let key =
        KeyPair::from_pem(account).map_err(|_| "cheia contului este deteriorată".to_owned())?;
    let random = SystemRandom::new();
    let key = EcdsaKeyPair::from_pkcs8(
        &ECDSA_P256_SHA256_FIXED_SIGNING,
        &key.serialize_der(),
        &random,
    )
    .map_err(|_| "cheia contului este deteriorată".to_owned())?;
    let places = agent
        .get(directory)
        .call()
        .map_err(|e| unanswered(&e))?
        .body_mut()
        .with_config()
        .limit(LARGEST)
        .read_to_string()
        .map_err(|e| unanswered(&e))?;
    let places: Value = serde_json::from_str(&places).unwrap_or_default();
    let mut authority = Authority {
        agent,
        account: Account {
            key,
            random,
            address: None,
            nonce: None,
            new_nonce: text(&places, "newNonce")?.to_owned(),
        },
    };
    // The same key gets the same account.
    let mut who = json!({ "termsOfServiceAgreed": true });
    if !email.is_empty() {
        who["contact"] = json!([format!("mailto:{email}")]);
    }
    let (answer, _) = authority.ask(text(&places, "newAccount")?, Some(&who))?;
    authority.account.address = header(&answer, "location");
    if authority.account.address.is_none() {
        return Err("Let's Encrypt nu a dat adresa contului".to_owned());
    }

    let wanted: Vec<Value> = names
        .iter()
        .map(|name| json!({ "type": "dns", "value": name }))
        .collect();
    let (answer, order) = authority.ask(
        text(&places, "newOrder")?,
        Some(&json!({ "identifiers": wanted })),
    )?;
    let place = header(&answer, "location").ok_or("Let's Encrypt nu a dat adresa cererii")?;
    let order: Value = serde_json::from_str(&order).unwrap_or_default();
    for one in order["authorizations"].as_array().into_iter().flatten() {
        prove(&mut authority, one.as_str().unwrap_or_default(), showing)?;
    }
    authority.after(&place, &["pending"])?;

    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(|e| e.to_string())?;
    let request = CertificateParams::new(names.to_vec())
        .and_then(|params| params.serialize_request(&key))
        .map_err(|_| "cererea de certificat nu a putut fi făcută".to_owned())?;
    let request = json!({ "csr": base64url(request.der()) });
    authority.ask(text(&order, "finalize")?, Some(&request))?;
    let order = authority.after(&place, &["pending", "ready", "processing"])?;
    if order["status"] != "valid" {
        return Err(refusal(&order["error"]));
    }
    let (_, chain) = authority.ask(text(&order, "certificate")?, None)?;
    Ok(Given {
        chain,
        key: key.serialize_pem(),
    })
}

/// Proves one name, unless the authority remembers it from a short time ago.
fn prove(authority: &mut Authority<'_>, place: &str, showing: &Showing<'_>) -> Result<(), String> {
    let asked = authority.read(place)?;
    if asked["status"] == "valid" {
        return Ok(());
    }
    let name = asked["identifier"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let kind = match showing.proof {
        Proof::Port80 => "http-01",
        Proof::PortOfHttps => "tls-alpn-01",
    };
    let challenge = asked["challenges"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["type"] == kind)
        .ok_or_else(|| format!("{name}: Let's Encrypt nu acceptă felul acesta de verificare"))?;
    let token = text(challenge, "token")?.to_owned();
    let authorization = format!("{token}.{}", authority.account.thumbprint());
    match showing.proof {
        Proof::Port80 => showing.answers.put(&token, authorization),
        Proof::PortOfHttps => {
            let answer = alpn_answer(&name, &authorization)?;
            showing.certificates.answer(&name, Some(answer));
        }
    }
    let proved = authority
        .ask(text(challenge, "url")?, Some(&json!({})))
        .and_then(|_| authority.after(place, &["pending", "processing"]));
    showing.answers.drop(&token);
    showing.certificates.answer(&name, None);
    let proved = proved.map_err(|error| format!("{name}: {error}"))?;
    if proved["status"] == "valid" {
        return Ok(());
    }
    let why = proved["challenges"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["error"].is_object())
        .map_or_else(|| refusal(&Value::Null), |c| refusal(&c["error"]));
    Err(format!("{name}: {why}"))
}
