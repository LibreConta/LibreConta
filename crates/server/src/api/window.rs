//! What the window of the program asks for on the computer where it stands: to come forward at
//! a second start, and to keep the files that the screens make among the downloads of the user.

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path as FilePath, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Extension, Router};
use libreconta_core::Error;
use serde::Deserialize;
use serde_json::json;

use super::{Answer, Shared, einvoice, ok};
use crate::folder::Near;

/// The largest file: a whole archive of a company.
const LARGEST: usize = 512 * 1024 * 1024;

/// The window of the program, seen by the part that answers its page.
pub(crate) struct Window {
    /// Brings it before the others.
    pub(crate) front: Box<dyn Fn() + Send + Sync>,
    /// The folder of the user for downloads.
    pub(crate) downloads: PathBuf,
    saved: Mutex<Vec<PathBuf>>,
}

// Only Windows has a window of its own; the others know it from the tests.
#[cfg_attr(not(windows), allow(dead_code))]
impl Window {
    pub(crate) fn new(front: Box<dyn Fn() + Send + Sync>, downloads: PathBuf) -> Arc<Window> {
        Arc::new(Window {
            front,
            downloads,
            saved: Mutex::default(),
        })
    }

    /// A file that was saved since the start. The page knows only its number, so it cannot
    /// have anything else opened.
    pub(crate) fn saved(&self, number: usize) -> Option<PathBuf> {
        let saved = self.saved.lock().unwrap_or_else(PoisonError::into_inner);
        saved.get(number).cloned()
    }

    fn keep(&self, name: &str, content: &[u8]) -> Result<(usize, String), Error> {
        let path = write_new(&self.downloads, &safe_name(name), content).map_err(|error| {
            Error::Invalid(format!(
                "Fișierul nu s-a putut salva în {} ({error})",
                self.downloads.display()
            ))
        })?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name = name.into_owned();
        let mut saved = self.saved.lock().unwrap_or_else(PoisonError::into_inner);
        saved.push(path);
        Ok((saved.len() - 1, name))
    }
}

/// A name that Windows takes and that stays in its folder.
fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let clean = clean.trim_matches([' ', '.']);
    let (stem, end) = clean.rsplit_once('.').unwrap_or((clean, ""));
    let stem: String = stem.chars().take(120).collect();
    let first = stem.split('.').next().unwrap_or_default().trim();
    let first = first.to_ascii_uppercase();
    let device = matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || first.len() == 4
            && (first.starts_with("COM") || first.starts_with("LPT"))
            && first.ends_with(|c: char| c.is_ascii_digit());
    let stem = match (stem.is_empty(), device) {
        (true, _) => "fisier".to_owned(),
        (_, true) => format!("_{stem}"),
        _ => stem,
    };
    let end: String = end.chars().take(12).collect();
    if end.is_empty() {
        stem
    } else {
        format!("{stem}.{end}")
    }
}

/// Never over a file that is there: "D300.xml" is followed by "D300 (1).xml".
fn write_new(folder: &FilePath, name: &str, content: &[u8]) -> std::io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let (stem, end) = match name.rsplit_once('.') {
        Some((stem, end)) => (stem, format!(".{end}")),
        None => (name, String::new()),
    };
    for number in 0..10_000 {
        let path = folder.join(match number {
            0 => name.to_owned(),
            n => format!("{stem} ({n}){end}"),
        });
        match File::create_new(&path) {
            Ok(mut file) => {
                return match file.write_all(content).and_then(|()| file.sync_all()) {
                    Ok(()) => Ok(path),
                    Err(error) => {
                        drop(file);
                        // Half a file would look like a whole one.
                        let _ = fs::remove_file(&path);
                        Err(error)
                    }
                };
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// A second start of the program on this computer asks for the window that is open already. It
/// tells nothing and changes nothing, so it needs no login.
async fn to_front(
    Extension(Near(near)): Extension<Near>,
    window: Option<Extension<Arc<Window>>>,
) -> StatusCode {
    match window {
        Some(Extension(window)) if near => {
            (window.front)();
            StatusCode::NO_CONTENT
        }
        _ => StatusCode::NOT_FOUND,
    }
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

async fn keep_file(
    Extension(Near(near)): Extension<Near>,
    window: Option<Extension<Arc<Window>>>,
    Query(named): Query<Named>,
    headers: HeaderMap,
    content: Bytes,
) -> Answer {
    let Some(Extension(window)) = window else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let window = match window {
        window if near && einvoice::octets(&headers) => window,
        _ => return Err(Error::Refused("Fișierele se salvează din browser").into()),
    };
    let saved = tokio::task::spawn_blocking(move || window.keep(&named.name, &content));
    let (number, name) = saved
        .await
        .map_err(|_| Error::Invalid("Fișierul nu s-a putut salva".to_owned()))??;
    ok(json!({ "number": number, "name": name }))
}

pub(super) fn routes() -> Router<Shared> {
    Router::new().route("/api/window", post(to_front)).route(
        "/api/window/file",
        post(keep_file).layer(DefaultBodyLimit::max(LARGEST)),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stays_in_its_folder_and_windows_takes_it() {
        for (given, kept) in [
            ("D300 ianuarie.xml", "D300 ianuarie.xml"),
            ("Situația: clienți?.xlsx", "Situația_ clienți_.xlsx"),
            ("..\\..\\Windows\\win.ini", "win.ini"),
            ("/etc/passwd", "passwd"),
            ("..", "fisier"),
            ("con.xml", "_con.xml"),
            ("COM1", "_COM1"),
            ("raport. ", "raport"),
            ("", "fisier"),
        ] {
            assert_eq!(safe_name(given), kept, "{given}");
        }
        let long = safe_name(&format!("{}.xml", "ă".repeat(400)));
        assert!(long.ends_with(".xml") && long.chars().count() == 124);
    }

    #[test]
    fn a_file_is_kept_whole_and_never_over_another_one() {
        let folder = tempfile::tempdir().unwrap();
        let downloads = folder.path().join("Descărcări");
        let window = Window::new(Box::new(|| {}), downloads.clone());
        let first = window.keep("D300.xml", b"unu").unwrap();
        let second = window.keep("D300.xml", b"doi").unwrap();
        assert_eq!(first, (0, "D300.xml".to_owned()));
        assert_eq!(second, (1, "D300 (1).xml".to_owned()));
        assert_eq!(fs::read(downloads.join("D300.xml")).unwrap(), b"unu");
        assert_eq!(fs::read(window.saved(1).unwrap()).unwrap(), b"doi");
        assert!(window.saved(2).is_none());
        // A folder that cannot be written is said, with its name.
        let file = folder.path().join("fisier");
        fs::write(&file, "").unwrap();
        let refused = Window::new(Box::new(|| {}), file).keep("a.xml", b"");
        assert!(refused.unwrap_err().to_string().contains("fisier"));
    }
}
