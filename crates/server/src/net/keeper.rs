//! Keeps the certificate good: it reads the files again when they change, and asks Let's
//! Encrypt for a new one in the last third of the time of the old one.

use std::fs;
use std::path::PathBuf;
use std::sync::PoisonError;
use std::time::Duration;

use chrono::{DateTime, Utc};
use libreconta_core::{Error, Result, secret_file};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use serde::{Deserialize, Serialize};
use ureq::tls::{Certificate, RootCerts, TlsConfig};

use super::acme::{self, Proof, Showing};
use super::certificate::{Loaded, load, parse};
use super::{Https, Network, Settings, Status};

/// How often it looks by itself.
const ROUND: Duration = Duration::from_secs(60 * 60);
/// After a refusal: an hour, then twice as long each time, up to a day. Let's Encrypt counts
/// the failed requests and shuts out who asks too often.
const FIRST_WAIT: i64 = 60;
const LONGEST_WAIT: i64 = 24 * 60;

/// What Let's Encrypt gave, and how the last requests ended.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    account: String,
    chain: String,
    key: String,
    names: Vec<String>,
    refused: u32,
    /// Not before this moment, unless the Admin asks.
    next: Option<DateTime<Utc>>,
    problem: Option<String>,
}

fn file(network: &Network) -> PathBuf {
    network.folder().join("letsencrypt.json")
}

/// Works beside the program as long as it runs.
pub(crate) fn keep(network: Network) {
    std::thread::spawn(move || {
        let mut now = false;
        loop {
            round(&network, now);
            let (asked, waked) = (&network.wake.0, &network.wake.1);
            let guard = asked.lock().unwrap_or_else(PoisonError::into_inner);
            let (mut guard, _) = waked
                .wait_timeout_while(guard, ROUND, |asked| asked.is_none())
                .unwrap_or_else(PoisonError::into_inner);
            now = guard.take() == Some(true);
        }
    });
}

fn day(moment: DateTime<Utc>) -> String {
    moment.format("%Y-%m-%d").to_string()
}

/// Shows a certificate and says until when it is good.
fn use_it(network: &Network, loaded: Loaded, problem: Option<String>) {
    let until = day(loaded.until);
    let good = loaded.until > Utc::now();
    network.certificates.show(Some(loaded.key));
    network.report(|status| {
        *status = Status {
            good,
            until: Some(until),
            problem,
            closed: std::mem::take(&mut status.closed),
            working: false,
        };
    });
}

fn failed(network: &Network, problem: String) {
    network.report(|status| {
        status.working = false;
        status.problem = Some(problem);
    });
}

/// One look at the certificate. `now` asks for a new one even when the last answer was a no.
pub(crate) fn round(network: &Network, now: bool) {
    let settings = network.settings();
    match settings.https {
        Https::None | Https::Proxy => {
            network.certificates.show(None);
            network.report(|status| status.working = false);
        }
        Https::Own => match load(settings.chain.as_ref(), settings.key.as_ref()) {
            Ok(loaded) => {
                let problem = loaded
                    .names(&settings.names)
                    .err()
                    .map(|name| format!("Certificatul nu este pentru numele {name}"));
                use_it(network, loaded, problem);
            }
            Err(error) => failed(network, error.to_string()),
        },
        Https::LetsEncrypt => {
            if let Err(error) = free(network, &settings, now) {
                failed(network, error.to_string());
            }
        }
    }
}

fn free(network: &Network, settings: &Settings, now: bool) -> Result<()> {
    let mut kept: Kept = secret_file::read(&file(network))?;
    let loaded = parse(kept.chain.as_bytes(), kept.key.as_bytes()).ok();
    let fits = kept.names == settings.names;
    let fresh = loaded
        .as_ref()
        .is_some_and(|l| fits && l.renewal() > Utc::now());
    if let Some(loaded) = loaded {
        use_it(network, loaded, kept.problem.clone().filter(|_| !fresh));
    }
    if fresh {
        return Ok(());
    }
    if !now && fits && kept.next.is_some_and(|next| next > Utc::now()) {
        network.report(|status| status.problem.clone_from(&kept.problem));
        return Ok(());
    }
    network.report(|status| status.working = true);
    let asked = ask(network, settings, &mut kept);
    if !fits {
        kept.names.clone_from(&settings.names);
        kept.refused = 0;
    }
    match asked {
        Ok((given, loaded)) => {
            (kept.chain, kept.key) = (given.chain, given.key);
            (kept.refused, kept.next, kept.problem) = (0, None, None);
            write(network, &kept)?;
            use_it(network, loaded, None);
        }
        Err(problem) => {
            kept.refused = kept.refused.saturating_add(1);
            let wait = (FIRST_WAIT << (kept.refused - 1).min(10)).min(LONGEST_WAIT);
            kept.next = Some(Utc::now() + chrono::Duration::minutes(wait));
            kept.problem = Some(problem.clone());
            write(network, &kept)?;
            failed(network, problem);
        }
    }
    Ok(())
}

fn write(network: &Network, kept: &Kept) -> Result<()> {
    network.private_folder()?;
    secret_file::write(&file(network), kept)
}

fn ask(
    network: &Network,
    settings: &Settings,
    kept: &mut Kept,
) -> std::result::Result<(acme::Given, Loaded), String> {
    if kept.account.is_empty() {
        kept.account = acme::new_key()?;
        // The account outlives a refusal, so that the next request is not a stranger's.
        write(network, kept).map_err(|e| e.to_string())?;
    }
    let closed = network.status().closed;
    let shut = |port: u16| closed.iter().any(|c| c.port == port);
    let proof = if !shut(settings.http_port) {
        Proof::Port80
    } else if !shut(settings.https_port) {
        Proof::PortOfHttps
    } else {
        return Err(closed
            .into_iter()
            .map(|c| c.text)
            .collect::<Vec<_>>()
            .join(". "));
    };
    let (agent, directory) = authority()?;
    let showing = Showing {
        answers: &network.answers,
        certificates: &network.certificates,
        proof,
    };
    let given = acme::obtain(
        &agent,
        &directory,
        &kept.account,
        &settings.email,
        &settings.names,
        &showing,
    )?;
    let loaded = parse(given.chain.as_bytes(), given.key.as_bytes())
        .map_err(|error: Error| error.to_string())?;
    Ok((given, loaded))
}

/// Let's Encrypt, or the stand-in that a test names in the environment, with its own root.
fn authority() -> std::result::Result<(ureq::Agent, String), String> {
    let other = std::env::var("LIBRECONTA_ACME").ok();
    let roots = match std::env::var_os("LIBRECONTA_ACME_ROOT") {
        Some(place) if other.is_some() => {
            let text = fs::read(&place).map_err(|e| e.to_string())?;
            let roots: Vec<Certificate<'static>> = CertificateDer::pem_slice_iter(&text)
                .flatten()
                .map(|c| Certificate::from_der(&c).to_owned())
                .collect();
            RootCerts::new_with_certs(&roots)
        }
        _ => RootCerts::WebPki,
    };
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(60)))
        .user_agent(concat!("LibreConta/", env!("CARGO_PKG_VERSION")))
        .tls_config(TlsConfig::builder().root_certs(roots).build())
        .build();
    Ok((
        agent.into(),
        other.unwrap_or_else(|| acme::LETS_ENCRYPT.to_owned()),
    ))
}
