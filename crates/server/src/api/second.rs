//! The second step at sign-in: a code of six figures that an application on the phone shows
//! for half a minute (RFC 6238), and the spare codes for a lost phone.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{delete, get};
use axum::{Extension, Router};
use libreconta_core::Error;
use qrcodegen::{QrCode, QrCodeEcc};
use ring::hmac::{HMAC_SHA1_FOR_LEGACY_USE_ONLY, Key, sign};
use serde::Deserialize;
use serde_json::json;

use super::access::{Auth, Identity, hashed, secret};
use super::{Input, Shared, blocking, ok};

const SECONDS: i64 = 30;
const SPARE: usize = 8;
const LETTERS: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn code(secret: &[u8], step: i64) -> String {
    let key = Key::new(HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret);
    let mac = sign(&key, &step.to_be_bytes());
    let mac = mac.as_ref();
    let at = usize::from(mac[mac.len() - 1] & 0x0f);
    let cut = u32::from_be_bytes([mac[at] & 0x7f, mac[at + 1], mac[at + 2], mac[at + 3]]);
    format!("{:06}", cut % 1_000_000)
}

fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |s| i64::try_from(s.as_secs()).unwrap_or_default()) / SECONDS
}

/// The moment of this code, when it is of now or of the half minute before or after.
fn step_of(secret: &[u8], typed: &str) -> Option<i64> {
    let now = now();
    [now, now - 1, now + 1]
        .into_iter()
        .find(|step| code(secret, *step) == typed)
}

fn base32(bytes: &[u8]) -> String {
    let mut text = String::new();
    for five in bytes.chunks(5) {
        let mut whole = [0u8; 8];
        whole[3..3 + five.len()].copy_from_slice(five);
        let bits = u64::from_be_bytes(whole);
        for at in 0..(five.len() * 8).div_ceil(5) {
            let index = bits >> (35 - 5 * at) & 31;
            text.push(char::from(
                LETTERS[usize::try_from(index).unwrap_or_default()],
            ));
        }
    }
    text
}

/// The typed text without what people put between the figures.
fn plain(typed: &str) -> String {
    typed
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_uppercase()
}

impl Auth {
    /// Is this the code of the phone, or one of the spare ones? Each counts once.
    pub(super) fn proves(&self, user: i64, typed: &str) -> Result<bool, Error> {
        let typed = plain(typed);
        let users = self.users();
        let Some(secret) = users.second_step(user)? else {
            return Ok(false);
        };
        match step_of(&secret, &typed) {
            Some(step) => users.use_step(user, step),
            None => users.use_spare_code(user, &hashed(&typed)),
        }
    }
}

async fn state(
    State(auth): State<Arc<Auth>>,
    Extension(Identity(who)): Extension<Identity>,
) -> Response {
    blocking(move || {
        let users = auth.users();
        let on = users.second_step(who.id)?.is_some();
        ok(json!({ "on": on, "spare": users.spare_codes(who.id)? }))
    })
    .await
}

#[derive(Deserialize)]
struct Nothing {}

/// A new secret, which counts only after the phone has shown that it has it.
async fn begin(
    State(auth): State<Arc<Auth>>,
    Extension(Identity(who)): Extension<Identity>,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    blocking(move || {
        let mut bytes = vec![0u8; 20];
        getrandom::fill(&mut bytes)
            .map_err(|_| Error::Refused("Sistemul nu poate genera numere aleatoare"))?;
        let text = base32(&bytes);
        let place = format!(
            "otpauth://totp/LibreConta:{}?secret={text}&issuer=LibreConta",
            who.name.replace(|c: char| !c.is_ascii_alphanumeric(), "_")
        );
        let drawn = QrCode::encode_text(&place, QrCodeEcc::Medium)
            .map_err(|_| Error::Refused("Codul pentru telefon nu a putut fi desenat"))?;
        let picture: Vec<String> = (0..drawn.size())
            .map(|y| {
                (0..drawn.size())
                    .map(|x| if drawn.get_module(x, y) { '1' } else { '0' })
                    .collect()
            })
            .collect();
        auth.waits_for_phone(who.id, bytes);
        ok(json!({ "secret": text, "picture": picture }))
    })
    .await
}

#[derive(Deserialize)]
struct Shown {
    code: String,
}

async fn confirm(
    State(auth): State<Arc<Auth>>,
    Extension(Identity(who)): Extension<Identity>,
    Input(shown): Input<Shown>,
) -> Response {
    blocking(move || {
        let waiting = auth.waiting(who.id).ok_or(Error::Refused(
            "Începeți din nou: codul pentru telefon nu mai este valabil",
        ))?;
        let step = step_of(&waiting, &plain(&shown.code)).ok_or(Error::Refused(
            "Codul nu este cel de pe telefon. Verificați și ceasul telefonului și al calculatorului",
        ))?;
        let mut codes = Vec::new();
        for _ in 0..SPARE {
            let text = secret()?.to_uppercase();
            codes.push(format!("{}-{}", &text[..5], &text[5..10]));
        }
        let hashes: Vec<[u8; 32]> = codes.iter().map(|c| hashed(&plain(c))).collect();
        auth.users()
            .set_second_step(&who, &waiting, step, &hashes)?;
        auth.phone_is_known(who.id);
        ok(json!({ "codes": codes }))
    })
    .await
}

#[derive(Deserialize)]
struct Own {
    password: String,
}

/// The own second step ends only with the own password.
async fn end(
    State(auth): State<Arc<Auth>>,
    Extension(Identity(who)): Extension<Identity>,
    headers: axum::http::HeaderMap,
    Input(own): Input<Own>,
) -> Response {
    blocking(move || {
        auth.own_password(&headers, &who, &own.password)?;
        auth.users().drop_second_step(&who.name, who.id)?;
        ok(())
    })
    .await
}

/// An Admin helps a user who has lost the phone and the spare codes.
async fn end_of_another(
    State(auth): State<Arc<Auth>>,
    Extension(Identity(who)): Extension<Identity>,
    Path(id): Path<i64>,
) -> Response {
    blocking(move || {
        if id == who.id {
            return Err(Error::Refused(
                "Pasul al doilea al dumneavoastră se oprește cu parola, din „Contul meu”",
            )
            .into());
        }
        if !auth.users().drop_second_step(&who.name, id)? {
            return Err(Error::Refused("Utilizatorul nu are pasul al doilea pornit").into());
        }
        ok(())
    })
    .await
}

async fn sessions(State(auth): State<Arc<Auth>>, headers: axum::http::HeaderMap) -> Response {
    blocking(move || ok(auth.open_sessions(&headers)?)).await
}

async fn close(
    State(auth): State<Arc<Auth>>,
    Extension(Identity(who)): Extension<Identity>,
    Path(number): Path<u64>,
) -> Response {
    blocking(move || {
        let of = auth.close_session(number)?;
        auth.record(&who.name, "sesiune închisă", &of);
        ok(())
    })
    .await
}

pub(super) fn routes(auth: Arc<Auth>) -> Router<Shared> {
    Router::new()
        .route(
            "/api/second-step",
            get(state).post(begin).put(confirm).delete(end),
        )
        .route("/api/users/{id}/second-step", delete(end_of_another))
        .route("/api/sessions", get(sessions))
        .route("/api/sessions/{number}", delete(close))
        .with_state(auth)
}

#[cfg(test)]
pub(super) fn code_now(secret_text: &str) -> String {
    let mut bits = 0u64;
    let mut count = 0;
    let mut bytes = Vec::new();
    for letter in secret_text.bytes() {
        let at = LETTERS
            .iter()
            .position(|l| *l == letter)
            .unwrap_or_default();
        bits = bits << 5 | at as u64;
        count += 5;
        if count >= 8 {
            count -= 8;
            bytes.push(u8::try_from(bits >> count & 0xff).unwrap_or_default());
        }
    }
    code(&bytes, now())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples of RFC 6238, appendix B, cut to six figures.
    #[test]
    fn the_codes_are_those_of_the_standard() {
        let secret = b"12345678901234567890";
        for (seconds, wanted) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(code(secret, seconds / SECONDS), wanted, "{seconds}");
        }
    }

    /// RFC 4648, chapter 10, without the signs at the end.
    #[test]
    fn the_secret_is_written_as_the_phone_reads_it() {
        for (bytes, text) in [
            ("", ""),
            ("f", "MY"),
            ("fo", "MZXQ"),
            ("foo", "MZXW6"),
            ("foob", "MZXW6YQ"),
            ("fooba", "MZXW6YTB"),
            ("foobar", "MZXW6YTBOI"),
        ] {
            assert_eq!(base32(bytes.as_bytes()), text);
        }
        assert_eq!(
            code_now(&base32(b"12345678901234567890")),
            code(b"12345678901234567890", now())
        );
    }
}
