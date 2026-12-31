//! A file of secrets in the data folder: JSON that only its owner reads, never part of the
//! books of a company, of their copies or of their archives.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::{Error, Result};

/// The content, or the default when there is no file yet.
pub fn read<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            Error::Invalid(format!("Fișierul {name} este deteriorat"))
        }),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error.into()),
    }
}

/// Writes a new file beside the old one and puts it in its place.
pub fn write(path: &Path, data: &impl Serialize) -> Result<()> {
    let text = serde_json::to_vec_pretty(data)
        .map_err(|_| Error::Refused("Datele de conectare nu pot fi salvate"))?;
    let fresh = path.with_extension("tmp");
    match fs::remove_file(&fresh) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&fresh)?;
    file.write_all(&text)?;
    file.sync_all()?;
    fs::rename(&fresh, path)?;
    Ok(())
}
