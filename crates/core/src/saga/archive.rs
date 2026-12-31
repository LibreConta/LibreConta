//! The backups of SAGA C: each is a ZIP with the whole database of one company in it, with a name
//! such as `30-12-2026_11-38-49_CFB3.zip`, or `21-09-2020_1.ZIP` in earlier versions. The archive
//! does not know the name of the company.

use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use chrono::{DateTime, Local, NaiveDateTime};
use serde::Serialize;

use super::BOOKS;
use crate::{Error, Result};

/// The start of the names of the folders that hold an unpacked archive.
const UNPACKED: &str = "arhiva-saga-";
/// The largest database that an archive may unpack to.
const LIMIT: u64 = 16 * 1024 * 1024 * 1024;
/// How many archives are listed from one folder.
const LISTED: usize = 2000;

/// An archive that was found in a folder. It is not opened yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Listed {
    /// The folder of the archive, which SAGA C names after the number of the company.
    pub company: String,
    pub name: String,
    pub file: PathBuf,
    pub size: u64,
    /// `2026-12-30 11:38`: from the name of the file, or else from the file itself.
    pub made: String,
}

fn named_zip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

/// The place of the database in an archive. A ZIP with anything else in it is not one of these.
fn database_in(zip: &mut zip::ZipArchive<File>) -> Option<usize> {
    let mut found = (0..zip.len()).filter(|&at| {
        zip.by_index_raw(at).is_ok_and(|entry| {
            let name = entry.name().unwrap_or_default();
            let file = name.rsplit(['/', '\\']).next().unwrap_or_default();
            file.eq_ignore_ascii_case(BOOKS)
        })
    });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

pub fn is_archive(path: &Path) -> bool {
    let open = || {
        let mut zip = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
        database_in(&mut zip)
    };
    open().is_some()
}

/// `DD-MM-YYYY_HH-MM-SS…` or `DD-MM-YYYY_N`; a file with another name says when it was written.
fn made(path: &Path, meta: &fs::Metadata) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let shown = |at: NaiveDateTime| at.format("%Y-%m-%d %H:%M").to_string();
    let day = stem.get(..10);
    if let Some(at) = stem
        .get(..19)
        .and_then(|text| NaiveDateTime::parse_from_str(text, "%d-%m-%Y_%H-%M-%S").ok())
    {
        return shown(at);
    }
    let written = meta
        .modified()
        .map(|at| DateTime::<Local>::from(at).naive_local())
        .unwrap_or_default();
    match day.and_then(|text| chrono::NaiveDate::parse_from_str(text, "%d-%m-%Y").ok()) {
        // The number after the day only counts the archives of that day.
        Some(day) if written.date() != day => day.format("%Y-%m-%d").to_string(),
        _ => shown(written),
    }
}

/// The archives of a folder and of the folders in it, as `salv_bd` has them; the newest first.
pub fn list(folder: &Path) -> Vec<Listed> {
    let mut found = Vec::new();
    look(folder, 1, &mut found);
    found.sort_by(|a, b| (&b.made, &b.name).cmp(&(&a.made, &a.name)));
    found
}

fn look(folder: &Path, deep: u8, found: &mut Vec<Listed>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if found.len() >= LISTED {
            return;
        }
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() && deep > 0 {
            look(&path, deep - 1, found);
        } else if meta.is_file() && named_zip(&path) && is_archive(&path) {
            let text = |part: Option<&std::ffi::OsStr>| {
                part.unwrap_or_default().to_string_lossy().into_owned()
            };
            found.push(Listed {
                company: text(folder.file_name()),
                name: text(path.file_name()),
                size: meta.len(),
                made: made(&path, &meta),
                file: path,
            });
        }
    }
}

/// Unpacks the database of an archive into a folder of its own inside `within`, where it stays
/// until the next archive is opened. The same archive is not unpacked twice.
pub(super) fn unpack(within: &Path, archive: &Path) -> Result<PathBuf> {
    let damaged = || {
        Error::Refused(
            "Fișierul nu este o arhivă de date din SAGA C, sau este deteriorat. Alegeți altă arhivă",
        )
    };
    let meta = fs::metadata(archive)?;
    let mut key = DefaultHasher::new();
    let written = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    (archive, meta.len(), written).hash(&mut key);
    let folder = within.join(format!("{UNPACKED}{:016x}", key.finish()));
    // The takeover reads the number of the company from the name of the folder.
    let code = archive
        .parent()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| n.len() == 4 && n.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or_else(|| "0001".to_owned());
    let file = folder.join(&code).join(BOOKS);
    if file.is_file() {
        return Ok(file);
    }
    let mut zip = zip::ZipArchive::new(File::open(archive)?).map_err(|_| damaged())?;
    let at = database_in(&mut zip).ok_or_else(damaged)?;
    clear(within)?;
    let entry = zip.by_index(at).map_err(|_| damaged())?;
    if entry.size() > LIMIT {
        return Err(damaged());
    }
    fs::create_dir_all(folder.join(&code))?;
    // Under another name until it is whole, so that a cut one is never taken for the database.
    let work = folder.join("in-lucru");
    let written = (|| {
        let mut target = File::create(&work)?;
        // The declared size is not trusted.
        let copied = std::io::copy(&mut entry.take(LIMIT + 1), &mut target)?;
        if copied > LIMIT {
            return Err(damaged());
        }
        target.sync_all()?;
        fs::rename(&work, &file)?;
        Ok(())
    })();
    if let Err(error) = written {
        let _ = fs::remove_dir_all(&folder);
        // A ZIP that is cut or changed fails while it is unpacked.
        return Err(match error {
            Error::Io(io) if io.kind() == std::io::ErrorKind::StorageFull => Error::Io(io),
            Error::Io(_) => damaged(),
            other => other,
        });
    }
    Ok(file)
}

/// Removes what earlier archives were unpacked to.
pub(super) fn clear(within: &Path) -> Result<()> {
    for entry in fs::read_dir(within)?.flatten() {
        if entry.file_name().to_string_lossy().starts_with(UNPACKED) {
            fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}
