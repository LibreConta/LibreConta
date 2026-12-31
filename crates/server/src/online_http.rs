//! The requests to online services other than SPV: shops, payment providers, the courier
//! and the exchange rates. Some of their addresses are typed by a user. So: only HTTPS, no
//! redirect, no proxy, a limit of time and of size, and only public addresses. The check of
//! the address is where the name is resolved, so the address that is checked is the address
//! that is connected to.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use libreconta_core::outbound::is_public;
use libreconta_core::spv::{Http, Method, Request, Response};
use libreconta_core::{Error, Result};
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

/// The least time between two requests. The strictest documented limit of the services is
/// three requests a second (eMAG).
const PAUSE: Duration = Duration::from_millis(350);

/// The network in the program, and nothing at all in its tests.
pub(crate) fn way() -> Arc<dyn Http> {
    #[cfg(not(test))]
    return Arc::new(Network::new());
    #[cfg(test)]
    Arc::new(Offline)
}

#[cfg(test)]
struct Offline;

#[cfg(test)]
impl Http for Offline {
    fn send(&self, _: Request) -> Result<Response> {
        Err(Error::Invalid("testele nu folosesc rețeaua".to_owned()))
    }
}

/// The names of the system, without the addresses that are not public.
#[derive(Debug, Default)]
struct Public(DefaultResolver);

impl Resolver for Public {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> std::result::Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        let mut allowed = self.empty();
        for address in found.iter().filter(|a| is_public(a.ip())) {
            allowed.push(*address);
        }
        if allowed.is_empty() {
            return Err(ureq::Error::Io(std::io::ErrorKind::PermissionDenied.into()));
        }
        Ok(allowed)
    }
}

#[cfg_attr(test, allow(dead_code))]
struct Network {
    agent: ureq::Agent,
    last: Mutex<Option<Instant>>,
}

#[cfg_attr(test, allow(dead_code))]
impl Network {
    fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            // A proxy would resolve the names itself, past the check.
            .proxy(None)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(60)))
            .user_agent("LibreConta")
            .build();
        Network {
            agent: ureq::Agent::with_parts(config, DefaultConnector::default(), Public::default()),
            last: Mutex::new(None),
        }
    }

    fn pause(&self) {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(wait) = last.and_then(|at| PAUSE.checked_sub(at.elapsed())) {
            std::thread::sleep(wait);
        }
        *last = Some(Instant::now());
    }
}

/// Without the request, so that no header, key or address can show.
#[cfg_attr(test, allow(dead_code))]
fn failed(error: &ureq::Error) -> Error {
    let why = match error {
        ureq::Error::Timeout(_) => "timp depășit",
        ureq::Error::HostNotFound => "serverul nu a fost găsit",
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "conexiunea securizată nu a reușit",
        ureq::Error::BodyExceedsLimit(_) => "răspunsul este prea mare",
        ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::PermissionDenied => {
            "adresa este locală sau rezervată"
        }
        _ => "conexiunea nu a reușit",
    };
    Error::Invalid(format!("Serviciul nu a răspuns: {why}"))
}

impl Http for Network {
    fn send(&self, request: Request) -> Result<Response> {
        self.pause();
        let headers = &request.headers;
        let sent = match request.method {
            Method::Get => headers
                .iter()
                .fold(self.agent.get(&request.url), |builder, (name, value)| {
                    builder.header(*name, value)
                })
                .call(),
            method => {
                let builder = match method {
                    Method::Put => self.agent.put(&request.url),
                    Method::Patch => self.agent.patch(&request.url),
                    _ => self.agent.post(&request.url),
                };
                headers
                    .iter()
                    .fold(builder, |builder, (name, value)| {
                        builder.header(*name, value)
                    })
                    .send(&request.body[..])
            }
        };
        let mut response = sent.map_err(|e| failed(&e))?;
        let status = response.status().as_u16();
        let limit = u64::try_from(request.limit).unwrap_or(u64::MAX - 1) + 1;
        let body = response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|e| failed(&e))?;
        Ok(Response { status, body })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use ureq::unversioned::transport::time;

    use super::*;

    /// The resolver is asked with an address as the host, so nothing is looked up.
    #[test]
    fn a_local_address_is_never_connected_to() {
        let ask = |uri: &str| {
            Public::default().resolve(
                &uri.parse().unwrap(),
                &Config::default(),
                NextTimeout {
                    after: time::Duration::NotHappening,
                    reason: ureq::Timeout::Global,
                },
            )
        };
        for local in [
            "https://127.0.0.1/x",
            "https://10.0.0.1:8443/x",
            "https://169.254.169.254/latest",
            "https://[::1]/x",
            // Decimal form of 127.0.0.1.
            "https://2130706433/x",
        ] {
            assert!(ask(local).is_err(), "{local}");
        }
        assert_eq!(ask("https://93.184.216.34/x").unwrap().len(), 1);
    }
}
