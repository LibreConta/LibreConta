//! The messages to other programs when something happens in the books (webhooks), signed as
//! the Standard Webhooks describe it, so that the common libraries can check them.

use std::net::{IpAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use libreconta_core::automation::{Automation, Webhook};
use libreconta_core::feed::Place;
use libreconta_core::outbound::is_public;
use libreconta_core::{Error, Result, base64};
use ring::hmac::{HMAC_SHA256, Key, sign};
use serde_json::{Value, json};
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

/// How the messages leave. The tests catch them here.
pub(crate) trait Post: Send + Sync {
    /// The status that came back, or why none did.
    fn post(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: &str,
    ) -> std::result::Result<u16, String>;
}

struct Network(ureq::Agent);

/// The addresses of a name, without those that a message may not go to. It is asked for each
/// connection, so the address that is checked is the one that is connected to.
struct Allowed {
    names: DefaultResolver,
    network: crate::net::Network,
}

impl std::fmt::Debug for Allowed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Allowed")
    }
}

impl Resolver for Allowed {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> std::result::Result<ResolvedSocketAddrs, ureq::Error> {
        let inside = self.network.settings().messages_inside;
        let secure = uri.scheme_str() == Some("https");
        let found = self.names.resolve(uri, config, timeout)?;
        let mut allowed = self.empty();
        for address in found.iter() {
            let fits = if is_public(address.ip()) {
                secure
            } else {
                inside
            };
            if fits {
                allowed.push(*address);
            }
        }
        if allowed.is_empty() {
            return Err(ureq::Error::Io(std::io::ErrorKind::PermissionDenied.into()));
        }
        Ok(allowed)
    }
}

pub(crate) fn way(network: crate::net::Network) -> Arc<dyn Post> {
    let config = ureq::Agent::config_builder()
        // The address was checked; another one behind a redirect was not.
        .max_redirects(0)
        .proxy(None)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(concat!("LibreConta/", env!("CARGO_PKG_VERSION")))
        .build();
    let names = Allowed {
        names: DefaultResolver::default(),
        network,
    };
    let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), names);
    Arc::new(Network(agent))
}

impl Post for Network {
    fn post(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: &str,
    ) -> std::result::Result<u16, String> {
        let mut request = self.0.post(url);
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        match request.send(body) {
            Ok(answer) => Ok(answer.status().as_u16()),
            Err(ureq::Error::Timeout(_)) => Err("nu a răspuns la timp".to_owned()),
            Err(ureq::Error::HostNotFound) => Err("adresa nu există".to_owned()),
            Err(ureq::Error::Io(io)) if io.kind() == std::io::ErrorKind::PermissionDenied => {
                Err("adresa duce în rețeaua firmei sau la acest calculator".to_owned())
            }
            Err(_) => Err("legătura nu a reușit".to_owned()),
        }
    }
}

/// Where a name leads now. One that leads nowhere yet is looked at again with each message.
#[cfg(not(test))]
fn addresses(host: &str) -> Vec<IpAddr> {
    let found = (host, 443).to_socket_addrs();
    found.map_or_else(|_| Vec::new(), |all| all.map(|a| a.ip()).collect())
}

/// The tests ask no server for names.
#[cfg(test)]
fn addresses(host: &str) -> Vec<IpAddr> {
    let known = if host == "intern.example" {
        "10.0.0.5"
    } else {
        host
    };
    let found = (known.parse::<IpAddr>().ok()).and_then(|ip| (ip, 443).to_socket_addrs().ok());
    found.map_or_else(Vec::new, |all| all.map(|a| a.ip()).collect())
}

/// Outside the network of the firm only HTTPS, because the messages speak of the books. Inside
/// it only when an Admin has allowed that.
pub(crate) fn allowed(url: &str, inside: bool) -> Result<()> {
    let bad = || Error::Refused("Scrieți o adresă întreagă, de exemplu https://magazin.ro/mesaje");
    let parsed: Uri = url.trim().parse().map_err(|_| bad())?;
    let secure = match parsed.scheme_str() {
        Some("https") => true,
        Some("http") => false,
        _ => return Err(bad()),
    };
    let host = parsed.host().ok_or_else(bad)?.trim_matches(['[', ']']);
    let near = match host.parse::<IpAddr>() {
        Ok(address) => !is_public(address),
        Err(_) => {
            !host.contains('.')
                || host.ends_with(".local")
                || host.ends_with(".lan")
                || !addresses(host).into_iter().all(is_public)
        }
    };
    if near && !inside {
        return Err(Error::Refused(
            "Adresa duce în rețeaua firmei sau la acest calculator. Dacă acolo este programul, un Admin permite întâi mesajele în rețea: Administrare, Întreținere BD, Client-Server",
        ));
    }
    if !near && !secure {
        return Err(Error::Refused(
            "În afara rețelei firmei mesajele pleacă numai prin https://",
        ));
    }
    Ok(())
}

/// The body of a message.
pub(crate) fn message(kind: &str, company: &str, data: &Value) -> String {
    let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    json!({ "type": kind, "timestamp": now, "company": company, "data": data }).to_string()
}

/// `v1,` and the signature of the number, the moment and the body.
pub(crate) fn signature(secret: &[u8], id: &str, moment: i64, body: &str) -> String {
    let key = Key::new(HMAC_SHA256, secret);
    let signed = sign(&key, format!("{id}.{moment}.{body}").as_bytes());
    format!("v1,{}", base64::encode(signed.as_ref()))
}

/// Reads what is new in the books of one company and puts it in line for who wants it.
fn read(
    company: &str,
    hooks: &[&Webhook],
    store: &mut Automation,
    ledger: &libreconta_core::ledger::Ledger,
) -> Result<()> {
    let place = store
        .place(company)?
        .and_then(|text| serde_json::from_str::<Place>(&text).ok());
    let Some(place) = place else {
        let now = ledger.place()?;
        return store.queue(company, &json!(now).to_string(), &[]);
    };
    let (events, now) = ledger.events(&place)?;
    if now == place {
        return Ok(());
    }
    let mut messages = Vec::new();
    for event in &events {
        let body = message(event.kind, company, &event.data);
        for hook in hooks {
            if hook.events.iter().any(|e| e == event.kind) {
                messages.push((hook.id, event.kind.to_owned(), body.clone()));
            }
        }
    }
    store.queue(company, &json!(now).to_string(), &messages)
}

/// Work on the store. It is held only as long as the work takes.
type Task<'a> = &'a mut dyn FnMut(&mut Automation) -> Result<()>;

/// One round: what is new goes in line, and what is due goes out.
pub(crate) fn round(
    lock: &dyn Fn(Task) -> Result<()>,
    ledger: &dyn Fn(&str) -> Result<libreconta_core::ledger::Ledger>,
    way: &dyn Post,
) -> Result<()> {
    let mut active = Vec::new();
    lock(&mut |store| {
        active = store.webhooks()?;
        active.retain(|w| !w.stopped);
        Ok(())
    })?;
    let mut companies: Vec<&str> = active.iter().map(|w| w.company.as_str()).collect();
    companies.sort_unstable();
    companies.dedup();
    let mut faults = Ok(());
    for company in companies {
        let of: Vec<&Webhook> = active.iter().filter(|w| w.company == company).collect();
        // A company that was deleted or is in repair does not stop the others.
        let Ok(books) = ledger(company) else { continue };
        // Nor does one whose books are damaged. It is told at the end.
        let told = lock(&mut |store| read(company, &of, store, &books));
        faults = faults.and(told);
    }
    let mut due = Vec::new();
    lock(&mut |store| {
        for (delivery, hook) in store.due(50)? {
            let secret = store.webhook_secret(hook.id)?;
            due.push((delivery, hook, secret));
        }
        Ok(())
    })?;
    for (delivery, hook, secret) in due {
        let id = format!("msg_{}", delivery.id);
        let moment = chrono::Utc::now().timestamp();
        let headers = [
            ("content-type", "application/json".to_owned()),
            ("webhook-id", id.clone()),
            ("webhook-timestamp", moment.to_string()),
            (
                "webhook-signature",
                signature(&secret, &id, moment, &delivery.body),
            ),
        ];
        // Nobody waits for the store while the other side thinks.
        let answered = way.post(&hook.url, &headers, &delivery.body);
        let (good, text) = match answered {
            Ok(status) => ((200..300).contains(&status), status.to_string()),
            Err(why) => (false, why),
        };
        lock(&mut |store| store.answered(delivery.id, good, &text))?;
    }
    faults
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The example of the Standard Webhooks specification.
    #[test]
    fn the_signature_is_that_of_the_standard() {
        let secret = base64::decode("MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw").unwrap();
        let body = r#"{"test": 2432232314}"#;
        let made = signature(&secret, "msg_p5jXN8AQM9LWM0D4loKWxJek", 1_614_265_330, body);
        assert_eq!(made, "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=");
    }

    const INNER: [&str; 21] = [
        "http://127.0.0.1:8080/x",
        "https://127.9.9.9/x",
        "https://10.1.2.3/x",
        "https://172.16.0.1/x",
        "https://172.31.255.1/x",
        "http://192.168.1.5/x",
        "https://169.254.169.254/latest",
        "https://0.0.0.0/x",
        "https://[::1]/x",
        "https://[::]/x",
        "https://[fc00::1]/x",
        "https://[fd12::1]/x",
        "https://[fe80::1]/x",
        "https://[::ffff:127.0.0.1]/x",
        "https://[::ffff:10.0.0.1]/x",
        "https://[64:ff9b::7f00:1]/x",
        "https://[2002:7f00:1::]/x",
        "https://user@127.0.0.1/x",
        "http://nas/x",
        "https://localhost/x",
        "https://intern.example/x",
    ];

    #[test]
    fn messages_go_inside_the_firm_only_when_that_is_allowed_and_outside_only_encrypted() {
        for near in INNER {
            assert!(allowed(near, false).is_err(), "{near}");
            allowed(near, true).unwrap();
        }
        for good in ["https://magazin.ro/x", "https://93.184.216.34/x"] {
            allowed(good, false).unwrap();
        }
        for bad in [
            "http://magazin.ro/x",
            "ftp://magazin.ro",
            "magazin.ro",
            "",
            "file:///etc/passwd",
            "http://8.8.8.8/",
        ] {
            assert!(allowed(bad, true).is_err(), "{bad}");
        }
    }

    /// Answers every request with a redirect to itself, and counts them.
    fn listening() -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = door.local_addr().unwrap().port();
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let heard = count.clone();
        std::thread::spawn(move || {
            for stream in door.incoming() {
                let mut stream = stream.unwrap();
                heard.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = stream.read(&mut [0; 4096]);
                let _ = write!(
                    stream,
                    "HTTP/1.1 307 X\r\nLocation: http://127.0.0.1:{port}/alt\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
        });
        (port, count)
    }

    #[tokio::test]
    async fn the_address_is_looked_at_again_when_a_message_leaves_and_no_redirect_is_followed() {
        use std::sync::atomic::Ordering::SeqCst;
        let data = tempfile::tempdir().unwrap();
        let network = crate::net::Network::open(data.path(), 7340).unwrap();
        let (port, count) = listening();
        let send = |host: &str| {
            let url = format!("http://{host}:{port}/x");
            way(network.clone()).post(&url, &[], "{}")
        };
        // An address, a name that leads here, and the forms in which only the system knows it.
        for host in ["127.0.0.1", "localhost", "[::ffff:127.0.0.1]", "2130706433"] {
            let why = send(host).unwrap_err();
            assert!(why.contains("rețeaua firmei"), "{host}: {why}");
        }
        assert_eq!(count.load(SeqCst), 0, "nobody was asked");
        let on = crate::net::Settings {
            messages_inside: true,
            ..Default::default()
        };
        network.choose(on).await.unwrap();
        assert_eq!(send("127.0.0.1").unwrap(), 307);
        assert_eq!(count.load(SeqCst), 1, "the redirect was not followed");
    }
}
