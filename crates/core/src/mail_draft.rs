//! Mail drafts as `.eml` files (RFC 5322, RFC 2047), for a company without a mail server:
//! the user opens a draft in the mail client, which shows it as unsent (`X-Unsent`), and
//! sends it from there. With a server see [`crate::mail`].

use std::io::{Cursor, Write};

use serde::Deserialize;
use zip::write::SimpleFileOptions;

use crate::{Error, Result};

const MAX_DRAFTS: usize = 2_000;
const MAX_BODY: usize = 512 * 1024;

#[derive(Debug, Clone, Deserialize)]
pub struct Draft {
    /// The file name without extension.
    pub name: String,
    #[serde(default)]
    pub from: String,
    pub to: String,
    pub subject: String,
    /// The body as an HTML fragment.
    pub html: String,
}

fn base64(bytes: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let mut group = [0_u8; 3];
        group[..chunk.len()].copy_from_slice(chunk);
        let bits = u32::from_be_bytes([0, group[0], group[1], group[2]]);
        for at in 0..4 {
            out.push(if at <= chunk.len() {
                SET[(bits >> (18 - 6 * at) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// Lines of 76 characters.
pub(crate) fn wrapped(text: &str) -> String {
    text.as_bytes()
        .chunks(76)
        .map(|line| String::from_utf8_lossy(line).into_owned())
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// The encoded words of RFC 2047, each within its 75 characters. No line break can come
/// through.
pub(crate) fn words(text: &str) -> String {
    let mut parts = vec![String::new()];
    for c in text.chars().filter(|c| !c.is_control()).take(200) {
        if parts.last().is_some_and(|p| p.len() + c.len_utf8() > 45) {
            parts.push(String::new());
        }
        if let Some(part) = parts.last_mut() {
            part.push(c);
        }
    }
    parts
        .iter()
        .map(|part| format!("=?UTF-8?B?{}?=", base64(part.as_bytes())))
        .collect::<Vec<_>>()
        .join("\r\n ")
}

/// A header value: as it is when it is plain, else in encoded words.
pub(crate) fn encoded(text: &str) -> String {
    let clean: String = text.chars().filter(|c| !c.is_control()).take(200).collect();
    if clean.is_ascii() && !clean.contains("=?") {
        clean
    } else {
        words(&clean)
    }
}

/// A mail address that cannot add headers or recipients.
pub(crate) fn address(text: &str) -> Option<&str> {
    let text = text.trim();
    let plain = |c: char| c.is_ascii_graphic() && !matches!(c, '<' | '>' | ',' | ';' | '"' | '\\');
    let (user, domain) = text.split_once('@')?;
    let good = !user.is_empty()
        && domain.contains('.')
        && !domain.contains('@')
        && text.chars().all(plain);
    good.then_some(text)
}

fn message(draft: &Draft) -> Result<String> {
    if draft.html.len() > MAX_BODY {
        return Err(Error::TooLarge);
    }
    let to = address(&draft.to)
        .ok_or_else(|| Error::Invalid(format!("Adresa de e-mail „{}” nu este validă", draft.to)))?;
    let from = address(&draft.from).map_or_else(String::new, |a| format!("From: {a}\r\n"));
    let body = format!(
        "<!doctype html><html lang=\"ro\"><head><meta charset=\"utf-8\"><style>\
         table{{border-collapse:collapse}}td,th{{border:1px solid #888;padding:2px 6px}}\
         </style></head><body>{}</body></html>",
        draft.html
    );
    Ok(format!(
        "{from}To: {to}\r\nSubject: {}\r\nX-Unsent: 1\r\nMIME-Version: 1.0\r\n\
         Content-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        encoded(&draft.subject),
        wrapped(&base64(body.as_bytes()))
    ))
}

/// One ZIP archive with a draft for each message.
pub fn mail_drafts(drafts: &[Draft]) -> Result<Vec<u8>> {
    if drafts.is_empty() {
        return Err(Error::Refused(
            "Niciun terț cu sold nu are adresă de e-mail",
        ));
    }
    if drafts.len() > MAX_DRAFTS {
        return Err(Error::TooLarge);
    }
    let failed = |_| Error::Refused("Arhiva cu mesaje nu a putut fi scrisă");
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (at, draft) in drafts.iter().enumerate() {
        let name: String = draft
            .name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' '))
            .take(60)
            .collect();
        archive
            .start_file(
                format!("{:04}-{name}.eml", at + 1),
                SimpleFileOptions::default(),
            )
            .map_err(failed)?;
        archive.write_all(message(draft)?.as_bytes())?;
    }
    Ok(archive.finish().map_err(failed)?.into_inner())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_cannot_add_headers() {
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
        let draft = Draft {
            name: "../x".into(),
            from: "eu@firma.ro\r\nBcc: x@y.ro".into(),
            to: "client@exemplu.ro".into(),
            subject: "Situație\r\nBcc: x@y.ro".into(),
            html: "<p>Sold</p>".into(),
        };
        let text = message(&draft).unwrap();
        assert!(
            !text.contains("\r\nBcc:") && !text.contains("From:"),
            "{text}"
        );
        assert!(text.contains("X-Unsent: 1"));
        for to in [
            "",
            "a@b",
            "a@b.ro,c@d.ro",
            "a b@c.ro",
            "a@b.ro\r\nCc: x@y.ro",
        ] {
            let bad = Draft {
                to: to.into(),
                ..draft.clone()
            };
            assert!(message(&bad).is_err(), "{to:?}");
        }
    }
}
