//! The requests to the public service of SAGA WEB. They go to one address only, over HTTPS, with
//! no redirect and no proxy, so the key of the user cannot reach anyone else.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use libreconta_core::saga::{Answer, Ask, WEB_ANSWER, WEB_SERVICE};
use libreconta_core::{Error, Result};
use ureq::http::HeaderValue;

/// A balance with many accounts takes its time there.
const PATIENCE: Duration = Duration::from_secs(5 * 60);

type Asked = dyn Fn(&Ask<'_>) -> Result<Answer> + Send + Sync;

/// Who answers the questions: the network in the program, and nobody in its tests.
#[derive(Clone)]
pub(crate) struct Way(pub Arc<Asked>);

impl Default for Way {
    fn default() -> Self {
        #[cfg(not(test))]
        return Way(Arc::new(|ask| ask_at(trial(), ask)));
        #[cfg(test)]
        Way(Arc::new(|_| {
            Err(Error::Refused("testele nu folosesc rețeaua"))
        }))
    }
}

/// Trials take a stand-in on this computer; the program that is given out does not.
pub(crate) fn trial() -> Option<&'static str> {
    static PLACE: OnceLock<Option<String>> = OnceLock::new();
    let place = PLACE.get_or_init(|| {
        let place = std::env::var("LIBRECONTA_SAGA_WEB_PROBA").ok()?;
        (cfg!(debug_assertions) && is_here(&place)).then_some(place)
    });
    place.as_deref()
}

fn is_here(place: &str) -> bool {
    let port = place.strip_prefix("http://127.0.0.1:");
    port.is_some_and(|port| port.parse::<u16>().is_ok())
}

/// Asks the service, or a stand-in at `trial`.
fn ask_at(trial: Option<&str>, ask: &Ask<'_>) -> Result<Answer> {
    let config = ureq::Agent::config_builder()
        .https_only(trial.is_none())
        .max_redirects(0)
        .proxy(None)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(PATIENCE))
        .user_agent("LibreConta")
        .build();
    let agent: ureq::Agent = config.new_agent();
    let request = agent
        .get(format!("{}{}", trial.unwrap_or(WEB_SERVICE), ask.path))
        .header("Authorization", format!("Bearer {}", ask.key))
        .header("X-Saga-Cod-Fiscal", ask.tax_code);
    let mut response = request.call().map_err(|e| failed(&e))?;
    let headers = response.headers();
    let text = |name: &str| {
        let value = headers.get(name).map(HeaderValue::to_str);
        let value = value.and_then(|v| v.ok()).map(str::trim);
        // An empty one says nothing, as in the samples of the documentation.
        value.filter(|v| !v.is_empty()).map(str::to_owned)
    };
    // One sample of the documentation takes the new key from the other header.
    let new_key = text("X-Saga-Refresh-Token").or_else(|| text("Authorization"));
    let wait = text("Retry-After").and_then(|seconds| seconds.parse().ok());
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(WEB_ANSWER as u64)
        .read_to_vec();
    let body = match body {
        Ok(body) => body,
        // The key of an answer that broke off counts all the same.
        Err(_) if new_key.is_some() => {
            return Ok(Answer {
                status: 503,
                body: Vec::new(),
                new_key,
                wait,
            });
        }
        Err(error) => return Err(failed(&error)),
    };
    Ok(Answer {
        status,
        body,
        new_key,
        wait,
    })
}

/// Without the request, so that no key can show.
fn failed(error: &ureq::Error) -> Error {
    let why = match error {
        ureq::Error::Timeout(_) => "timp depășit",
        ureq::Error::HostNotFound => "serverul nu a fost găsit",
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "conexiunea securizată nu a reușit",
        ureq::Error::BodyExceedsLimit(_) => "răspunsul este prea mare",
        _ => "conexiunea nu a reușit",
    };
    Error::Rule(format!(
        "SAGA WEB nu a răspuns: {why}. Verificați internetul și reluați"
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;

    /// Answers one request with these bytes, and gives back what was asked.
    fn once(answer: &'static str) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        let place = format!("http://{}", door.local_addr().unwrap());
        let asked = std::thread::spawn(move || {
            let (mut caller, _) = door.accept().unwrap();
            let lines = BufReader::new(caller.try_clone().unwrap()).lines();
            let asked = lines
                .map(|line| line.unwrap())
                .take_while(|line| !line.is_empty())
                .collect();
            caller.write_all(answer.as_bytes()).unwrap();
            asked
        });
        (place, asked)
    }

    fn question() -> Ask<'static> {
        Ask {
            path: "/Export/GetClienti",
            key: "CHEIA-MEA",
            tax_code: "1234",
        }
    }

    #[test]
    fn a_question_carries_the_key_and_the_fiscal_code_and_brings_the_new_key() {
        let (place, asked) = once(
            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 540\r\nX-Saga-Refresh-Token: NOUA\r\n\
             Content-Length: 4\r\nConnection: close\r\n\r\ntext",
        );
        let answer = ask_at(Some(&place), &question()).unwrap();
        assert_eq!((answer.status, answer.wait), (429, Some(540)));
        assert_eq!(answer.new_key.as_deref(), Some("NOUA"));
        assert_eq!(answer.body, b"text");
        let asked = asked.join().unwrap();
        assert_eq!(asked[0], "GET /Export/GetClienti HTTP/1.1");
        let has = |line: &str| asked.iter().any(|a| a.eq_ignore_ascii_case(line));
        assert!(has("Authorization: Bearer CHEIA-MEA") && has("X-Saga-Cod-Fiscal: 1234"));
    }

    #[test]
    fn a_redirect_is_not_followed_and_a_cut_answer_keeps_its_new_key() {
        let (place, asked) = once(
            "HTTP/1.1 302 Found\r\nX-Saga-Refresh-Token: \r\nLocation: http://127.0.0.1:1/altundeva\r\nContent-Length: 0\r\n\
             Connection: close\r\n\r\n",
        );
        let answer = ask_at(Some(&place), &question()).unwrap();
        assert_eq!((answer.status, answer.new_key), (302, None));
        asked.join().unwrap();

        let (place, asked) =
            once("HTTP/1.1 200 OK\r\nX-Saga-Refresh-Token: NOUA\r\nContent-Length: 400\r\n\r\n<Cl");
        let answer = ask_at(Some(&place), &question()).unwrap();
        assert_eq!(
            (answer.status, answer.new_key.as_deref()),
            (503, Some("NOUA"))
        );
        asked.join().unwrap();
    }

    #[test]
    fn the_service_itself_is_asked_only_over_https() {
        assert!(WEB_SERVICE.starts_with("https://web.sagasoft.ro/"));
        assert!(is_here("http://127.0.0.1:9500"));
        for place in [
            "http://127.0.0.1:9500@altundeva.ro",
            "http://127.0.0.1:9500/x",
            "http://127.0.0.1.altundeva.ro",
            "https://altundeva.ro",
        ] {
            assert!(!is_here(place), "{place}");
        }
        let refused = ask_at(Some("http://127.0.0.1:1"), &question());
        let error = refused.err().unwrap().to_string();
        assert!(error.contains("nu a răspuns") && !error.contains("CHEIA-MEA"));
    }
}
