//! The requests to REGES-ONLINE. Only HTTPS, no redirect, a limit of time and of size,
//! nothing logged. It is used only while an Admin has sending on; the tests use no network
//! at all.

use std::sync::Arc;
use std::time::Duration;

use libreconta_core::reges_online::{ANSWER_LIMIT, API_URL, RegesHttp, TOKEN_URL};
use libreconta_core::{Error, Result};

/// The network in the program, and nothing at all in its tests.
pub(crate) fn reges() -> Arc<dyn RegesHttp + Send + Sync> {
    #[cfg(not(test))]
    return Arc::new(Network::new());
    #[cfg(test)]
    Arc::new(Offline)
}

#[cfg(test)]
struct Offline;

#[cfg(test)]
impl RegesHttp for Offline {
    fn post(&self, _: &str, _: Option<&str>, _: &str, _: &[u8]) -> Result<(u16, Vec<u8>)> {
        Err(Error::Unanswered("testele nu folosesc rețeaua".to_owned()))
    }
}

#[cfg_attr(test, allow(dead_code))]
struct Network {
    agent: ureq::Agent,
}

/// Without the request, so that no header, token or password can show.
#[cfg_attr(test, allow(dead_code))]
fn failed(error: &ureq::Error) -> Error {
    let why = match error {
        ureq::Error::Timeout(_) => "timp depășit",
        ureq::Error::HostNotFound => "serverul nu a fost găsit",
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "conexiunea securizată nu a reușit",
        ureq::Error::BodyExceedsLimit(_) => "răspunsul este prea mare",
        _ => "conexiunea nu a reușit",
    };
    Error::Unanswered(why.to_owned())
}

/// Only the sign-on and the API of REGES get the password or the token.
#[cfg_attr(test, allow(dead_code))]
fn of_reges(url: &str) -> bool {
    url == TOKEN_URL
        || url
            .strip_prefix(API_URL)
            .is_some_and(|rest| rest.starts_with("/api/"))
}

#[cfg_attr(test, allow(dead_code))]
impl Network {
    fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            // The password goes to the service itself, never through a proxy of the
            // environment.
            .proxy(None)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(60)))
            .user_agent("LibreConta")
            .build();
        Network {
            agent: config.into(),
        }
    }
}

impl RegesHttp for Network {
    fn post(
        &self,
        url: &str,
        bearer: Option<&str>,
        content_type: &str,
        body: &[u8],
    ) -> Result<(u16, Vec<u8>)> {
        if !of_reges(url) {
            return Err(Error::Refused("Adresa nu este a serviciului REGES"));
        }
        let mut request = self.agent.post(url).header("Content-Type", content_type);
        if let Some(token) = bearer {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let mut response = request.send(body).map_err(|e| failed(&e))?;
        let status = response.status().as_u16();
        let limit = u64::try_from(ANSWER_LIMIT).unwrap_or(u64::MAX - 1) + 1;
        let answer = response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|e| failed(&e))?;
        Ok((status, answer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_goes_only_to_reges() {
        assert!(of_reges(TOKEN_URL));
        assert!(of_reges(&format!("{API_URL}/api/Contract")));
        for other in [
            "https://api.inspectiamuncii.ro.example.com/api/x",
            "http://api.inspectiamuncii.ro/api/x",
            "https://sso.inspectiamuncii.ro/other",
        ] {
            assert!(!of_reges(other), "{other}");
        }
    }

    #[test]
    fn tests_have_no_network() {
        let answer = reges().post(TOKEN_URL, None, "text/plain", b"x");
        assert!(matches!(answer, Err(Error::Unanswered(_))));
    }
}
