//! The digital certificates that Windows holds for this user: those of tokens, which their
//! drivers put there, and those of the providers in the cloud. The keys stay where they are.
//! A PIN is asked by Windows or by the program of the token, never by this one.

use libreconta_core::Result;
use libreconta_core::filing::der;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Certificate {
    /// The print by which Windows finds it.
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) issuer: String,
    pub(crate) until: String,
    pub(crate) valid: bool,
    #[serde(skip)]
    pub(crate) der: Vec<u8>,
    /// Which one it is for DUKIntegrator.
    #[serde(skip)]
    pub(crate) number: usize,
}

/// One entry of the store, in its order.
struct Stored {
    der: Vec<u8>,
    id: String,
    /// The name that somebody gave it in Windows.
    called: Option<String>,
    key: bool,
}

/// The certificates with a key, numbered as DUKIntegrator does: Java names each entry of the
/// store, a second one of a name with a number behind it, and the tool sorts the names of those
/// that have a key.
fn numbered(stored: Vec<Stored>, today: &str) -> Vec<Certificate> {
    let mut names: Vec<String> = Vec::new();
    let mut found = Vec::new();
    for entry in stored {
        let Some(holder) = der::holder(&entry.der) else {
            continue;
        };
        let plain = entry.called.unwrap_or_else(|| holder.name.clone());
        let more = (1..).map(|n| format!("{plain} ({n})"));
        let name = std::iter::once(plain.clone())
            .chain(more)
            .find(|name| !names.contains(name))
            .unwrap_or_default();
        names.push(name.clone());
        if !entry.key {
            continue;
        }
        let certificate = Certificate {
            id: entry.id,
            valid: *holder.from <= *today && *today <= *holder.until,
            name: holder.name,
            issuer: holder.issuer,
            until: holder.until,
            der: entry.der,
            number: 0,
        };
        found.push((name, certificate));
    }
    // Java compares letters by their value.
    found.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
    let numbered = found.into_iter().enumerate();
    numbered
        .map(|(number, (_, certificate))| Certificate {
            number,
            ..certificate
        })
        .collect()
}

/// The certificates of the user who runs the program.
pub(crate) fn all() -> Result<Vec<Certificate>> {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    Ok(numbered(store()?, &today))
}

#[cfg(windows)]
fn store() -> Result<Vec<Stored>> {
    use schannel::cert_context::HashAlgorithm;
    use schannel::cert_store::CertStore;

    /// The key is there, and wants to ask something first.
    const NTE_SILENT_CONTEXT: i32 = 0x8009_0022_u32.cast_signed();
    let mut stored = Vec::new();
    for certificate in CertStore::open_current_user("My")?.certs() {
        let key = match certificate.private_key().silent(true).acquire() {
            Ok(_) => true,
            Err(error) => error.raw_os_error() == Some(NTE_SILENT_CONTEXT),
        };
        let print = certificate.fingerprint(HashAlgorithm::sha1())?;
        stored.push(Stored {
            der: certificate.to_der().to_vec(),
            id: print.iter().map(|b| format!("{b:02X}")).collect(),
            called: certificate
                .friendly_name()
                .ok()
                .filter(|name| !name.is_empty()),
            key,
        });
    }
    Ok(stored)
}

/// Only Windows has one place for the certificates of all tokens. A trial brings its own.
#[cfg(not(windows))]
fn store() -> Result<Vec<Stored>> {
    let mut stored = Vec::new();
    let Some(folder) = crate::filing_net::trial() else {
        return Ok(stored);
    };
    for entry in std::fs::read_dir(folder)?.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "der") {
            let id = path.file_stem().unwrap_or_default().to_string_lossy();
            stored.push(Stored {
                der: std::fs::read(&path)?,
                id: id.into_owned(),
                called: None,
                key: path.with_extension("key").is_file(),
            });
        }
    }
    Ok(stored)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const POPESCU: &[u8] = include_bytes!("../../core/tests/data/filing/popescu.der");

    #[test]
    fn certificates_have_the_numbers_of_the_tool() {
        let stored = |id: &str, called: Option<&str>, key| Stored {
            der: POPESCU.to_vec(),
            id: id.to_owned(),
            called: called.map(str::to_owned),
            key,
        };
        let of = |all: &[Certificate]| -> Vec<(String, usize)> {
            all.iter().map(|c| (c.id.clone(), c.number)).collect()
        };
        // Tried with the tool: by name, whatever the order of the store, and without those that
        // have no key.
        let found = numbered(
            vec![
                stored("Z", Some("Zamfir Eva"), true),
                stored("CA", Some("Autoritate"), false),
                stored("P", None, true),
                stored("A", Some("Albu Vasile"), true),
                // Renewed, with the same name.
                stored("P2", None, true),
            ],
            "2027-01-01",
        );
        let numbers = [("A", 0), ("P", 1), ("P2", 2), ("Z", 3)];
        assert_eq!(of(&found), numbers.map(|(id, n)| (id.to_owned(), n)));
        assert!(
            found[1].valid && found[1].name == "Popescu Ana" && found[1].issuer == "CA de proba"
        );
        let late = numbered(vec![stored("P", None, true)], "2039-01-01");
        assert!(!late[0].valid);
        assert!(numbered(vec![stored("P", None, false)], "2027-01-01").is_empty());
    }
}
