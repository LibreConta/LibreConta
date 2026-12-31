//! The requests to ANAF on the network. Only HTTPS, no redirect, a limit of time and of
//! size. It is used only for a company whose connection an Admin has turned on.

use std::sync::Arc;
use std::time::Duration;

use libreconta_core::spv::{Http, Method, Request, Response};
use libreconta_core::{Error, Result};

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
    fn send(&self, request: Request) -> Result<Response> {
        if request.url == libreconta_core::spv::REGISTER {
            return Ok(register(&request.body));
        }
        Err(Error::Unanswered("testele nu folosesc rețeaua".to_owned()))
    }
}

/// A stand-in of the public register of ANAF: it knows the code 1243 and no other.
#[cfg(test)]
fn register(asked: &[u8]) -> Response {
    let asked: Vec<serde_json::Value> = serde_json::from_slice(asked).unwrap_or_default();
    let found = if asked.iter().any(|a| a["cui"] == 1243) {
        r#"{"date_generale":{"cui":1243,"denumire":"CLIENT SRL","nrRegCom":"J12/5/2020"},
            "inregistrare_scop_Tva":{"scpTVA":true}}"#
    } else {
        ""
    };
    Response {
        status: 200,
        body: format!(r#"{{"found":[{found}],"notFound":[]}}"#).into_bytes(),
    }
}

#[cfg_attr(test, allow(dead_code))]
struct Network {
    agent: ureq::Agent,
}

#[cfg_attr(test, allow(dead_code))]
impl Network {
    fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            // The token goes to the service itself, never through a proxy of the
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

/// Without the request, so that no header or token can show.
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

impl Http for Network {
    fn send(&self, request: Request) -> Result<Response> {
        let sent = match request.method {
            Method::Get => request
                .headers
                .iter()
                .fold(self.agent.get(&request.url), |builder, (name, value)| {
                    builder.header(*name, value)
                })
                .call(),
            Method::Post => request
                .headers
                .iter()
                .fold(self.agent.post(&request.url), |builder, (name, value)| {
                    builder.header(*name, value)
                })
                .send(&request.body[..]),
            Method::Put | Method::Patch => {
                return Err(Error::Refused("ANAF nu primește această metodă"));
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
