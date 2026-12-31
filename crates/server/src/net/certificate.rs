//! The certificate that the secure door shows, and what is read out of its file.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

use chrono::{DateTime, NaiveDateTime, Utc};
use libreconta_core::{Error, Result};
use rustls::ServerConfig;
use rustls::crypto::ring::sign::any_supported_type;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::server::{ClientHello, ParsedCertificate, ResolvesServerCert};
use rustls::sign::CertifiedKey;

use super::Settings;

/// The protocol by which Let's Encrypt looks for its answer on the port of HTTPS.
pub(crate) const ACME_TLS: &[u8] = b"acme-tls/1";

#[derive(Debug, Default)]
pub(crate) struct Certificates {
    current: RwLock<Option<Arc<CertifiedKey>>>,
    /// The answers for Let's Encrypt, by name. They are shown to nobody else.
    asked: RwLock<HashMap<String, Arc<CertifiedKey>>>,
}

impl ResolvesServerCert for Certificates {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        if hello.alpn().is_some_and(|mut a| a.any(|p| p == ACME_TLS)) {
            let asked = self.asked.read().unwrap_or_else(PoisonError::into_inner);
            return asked.get(&hello.server_name()?.to_lowercase()).cloned();
        }
        self.current
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// A certificate with its key, ready to be shown.
#[derive(Debug)]
pub(crate) struct Loaded {
    pub(crate) key: CertifiedKey,
    pub(crate) from: DateTime<Utc>,
    pub(crate) until: DateTime<Utc>,
}

impl Loaded {
    /// Is it good for all these names?
    pub(crate) fn names(&self, names: &[String]) -> std::result::Result<(), String> {
        let first = self.key.cert.first().ok_or_else(String::new)?;
        let parsed = ParsedCertificate::try_from(first).map_err(|_| String::new())?;
        for name in names {
            let server = ServerName::try_from(name.as_str()).map_err(|_| name.clone())?;
            rustls::client::verify_server_name(&parsed, &server).map_err(|_| name.clone())?;
        }
        Ok(())
    }

    /// The moment from which another one is asked for: the last third of its time.
    pub(crate) fn renewal(&self) -> DateTime<Utc> {
        self.until - (self.until - self.from) / 3
    }
}

fn unreadable(what: &str, place: &Path) -> Error {
    Error::Invalid(format!("{what} nu poate fi citit: {}", place.display()))
}

/// Reads the two files, in the PEM form that every authority gives.
pub(crate) fn load(chain: &Path, key: &Path) -> Result<Loaded> {
    let read = |what, place: &Path| fs::read(place).map_err(|_| unreadable(what, place));
    parse(
        &read("Fișierul certificatului", chain)?,
        &read("Fișierul cheii", key)?,
    )
}

pub(crate) fn parse(chain: &[u8], key: &[u8]) -> Result<Loaded> {
    let certificates = CertificateDer::pem_slice_iter(chain)
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap_or_default();
    let Some(first) = certificates.first() else {
        return Err(Error::Refused(
            "Fișierul certificatului nu este în formatul PEM: el începe cu -----BEGIN CERTIFICATE-----",
        ));
    };
    let (from, until) = validity(first).ok_or(Error::Refused(
        "Din certificat nu se poate citi până când este bun",
    ))?;
    let key = PrivateKeyDer::from_pem_slice(key).map_err(|_| {
        Error::Refused(
            "Fișierul cheii nu este o cheie în formatul PEM, fără parolă: el începe cu -----BEGIN PRIVATE KEY-----",
        )
    })?;
    let key = any_supported_type(&key)
        .map_err(|_| Error::Refused("Felul acestei chei nu este cunoscut"))?;
    let key = CertifiedKey::new(certificates, key);
    key.keys_match()
        .map_err(|_| Error::Refused("Cheia nu este a acestui certificat"))?;
    Ok(Loaded { key, from, until })
}

impl Certificates {
    pub(crate) fn show(&self, loaded: Option<CertifiedKey>) {
        *self.current.write().unwrap_or_else(PoisonError::into_inner) = loaded.map(Arc::new);
    }

    pub(crate) fn answer(&self, name: &str, key: Option<CertifiedKey>) {
        let mut asked = self.asked.write().unwrap_or_else(PoisonError::into_inner);
        match key {
            Some(key) => asked.insert(name.to_owned(), Arc::new(key)),
            None => asked.remove(name),
        };
    }

    /// The files of these settings, before they are kept.
    pub(crate) fn check(&self, settings: &Settings) -> Result<Loaded> {
        let loaded = load(Path::new(&settings.chain), Path::new(&settings.key))?;
        if loaded.until < Utc::now() {
            return Err(Error::Refused("Certificatul nu mai este bun: a expirat"));
        }
        loaded
            .names(&settings.names)
            .map_err(|name| Error::Invalid(format!("Certificatul nu este pentru numele {name}")))?;
        Ok(loaded)
    }

    pub(crate) fn tls(self: &Arc<Self>) -> Result<Arc<ServerConfig>> {
        let mut config = ServerConfig::builder_with_provider(crate::mail_smtp::provider())
            .with_safe_default_protocol_versions()
            .map_err(|_| Error::Refused("HTTPS nu poate fi pornit"))?
            .with_no_client_auth()
            .with_cert_resolver(self.clone());
        config.alpn_protocols = vec![b"http/1.1".to_vec(), ACME_TLS.to_vec()];
        Ok(Arc::new(config))
    }
}

/// One element of DER: its tag, its content and what follows it.
fn element(der: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = der.split_first()?;
    let (&short, rest) = rest.split_first()?;
    let (length, rest) = if short < 0x80 {
        (usize::from(short), rest)
    } else {
        let count = usize::from(short & 0x7f);
        if !(1..=4).contains(&count) || rest.len() < count {
            return None;
        }
        let (bytes, rest) = rest.split_at(count);
        let length = bytes.iter().fold(0, |n, b| n << 8 | usize::from(*b));
        (length, rest)
    };
    (rest.len() >= length).then(|| (tag, &rest[..length], &rest[length..]))
}

/// The two dates of a certificate (RFC 5280, 4.1.2.5).
fn validity(certificate: &[u8]) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let (_, whole, _) = element(certificate)?;
    let (_, mut signed, _) = element(whole)?;
    // The version is there only when it is not the first one.
    if element(signed)?.0 == 0xa0 {
        signed = element(signed)?.2;
    }
    // The serial number, the way it is signed, the issuer.
    for _ in 0..3 {
        signed = element(signed)?.2;
    }
    let (_, dates, _) = element(signed)?;
    let (from_tag, from, rest) = element(dates)?;
    let (until_tag, until, _) = element(rest)?;
    Some((moment(from_tag, from)?, moment(until_tag, until)?))
}

fn moment(tag: u8, text: &[u8]) -> Option<DateTime<Utc>> {
    let text = std::str::from_utf8(text).ok()?;
    let full = match tag {
        // Two digits of the year: those from 50 on are of the century before.
        0x17 => {
            let century = if text.get(..2)? < "50" { "20" } else { "19" };
            format!("{century}{text}")
        }
        0x18 => text.to_owned(),
        _ => return None,
    };
    let read = NaiveDateTime::parse_from_str(&full, "%Y%m%d%H%M%SZ").ok()?;
    Some(read.and_utc())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests {
    use super::*;

    /// A certificate that nobody signed, for these names: the chain and the key, as files.
    pub(crate) fn made(names: &[&str]) -> (String, String) {
        let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
        let made = rcgen::generate_simple_self_signed(names).unwrap();
        (made.cert.pem(), made.signing_key.serialize_pem())
    }

    #[test]
    fn the_files_of_a_firm_are_read_and_every_mistake_has_its_words() {
        let (chain, key) = made(&["conta.firma.ro"]);
        let loaded = parse(chain.as_bytes(), key.as_bytes()).unwrap();
        assert!(loaded.from < loaded.until && loaded.until > Utc::now());
        assert!(loaded.renewal() > loaded.from && loaded.renewal() < loaded.until);
        loaded.names(&["conta.firma.ro".to_owned()]).unwrap();
        let wrong = loaded.names(&["alta.firma.ro".to_owned()]).unwrap_err();
        assert_eq!(wrong, "alta.firma.ro");

        let said = |c: &str, k: &str| parse(c.as_bytes(), k.as_bytes()).unwrap_err().to_string();
        assert!(said("nimic", &key).contains("BEGIN CERTIFICATE"));
        assert!(said(&chain, "nimic").contains("BEGIN PRIVATE KEY"));
        let (_, other) = made(&["conta.firma.ro"]);
        assert!(said(&chain, &other).contains("nu este a acestui certificat"));
    }

    #[test]
    fn the_dates_are_read_in_both_forms() {
        let day = |tag, text: &str| moment(tag, text.as_bytes()).map(|d| d.to_rfc3339());
        assert_eq!(
            day(0x17, "261230120000Z").unwrap(),
            "2026-12-30T12:00:00+00:00"
        );
        assert_eq!(
            day(0x17, "991230120000Z").unwrap(),
            "1999-12-30T12:00:00+00:00"
        );
        assert_eq!(
            day(0x18, "20511230120000Z").unwrap(),
            "2051-12-30T12:00:00+00:00"
        );
        assert_eq!(day(0x18, "ceva"), None);
        assert!(validity(&[0x30, 0x84, 0xff]).is_none() && validity(&[]).is_none());
    }
}
