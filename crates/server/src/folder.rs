//! Shows a folder of the program's data in the file manager of this computer, when the user
//! who asks sits in front of it.

use std::path::Path;

use libreconta_core::{Error, Result};

/// Does the request come from the computer that runs the program?
#[derive(Clone, Copy)]
pub(crate) struct Near(pub(crate) bool);

pub(crate) fn show(folder: &Path, Near(near): Near) -> Result<()> {
    // A service has no screen on which the folder could open.
    let near = near && !crate::service::runs();
    // An absolute path never reads as an option of the file manager.
    let folder = std::path::absolute(folder)?;
    if near {
        open(&folder)
    } else {
        Err(Error::Invalid(format!(
            "Dosarul este pe calculatorul care rulează programul: {}",
            folder.display()
        )))
    }
}

/// Opens a file with the program that this computer has for its kind.
pub(crate) fn open_file(file: &Path, Near(near): Near) -> Result<()> {
    if !near || crate::service::runs() {
        return Err(Error::Refused(
            "Formularul se deschide singur numai pe calculatorul programului",
        ));
    }
    let file = std::path::absolute(file)?;
    open(&file).map_err(|_| {
        Error::Invalid(format!(
            "Formularul nu s-a putut deschide singur. Deschideți cu Adobe Reader fișierul {}",
            file.display()
        ))
    })
}

#[cfg(not(test))]
fn open(folder: &Path) -> Result<()> {
    use std::process::{Command, Stdio};
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program)
        .arg(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Error::Invalid(format!("Dosarul este {}", folder.display())))?;
    Ok(())
}

/// The tests open nothing.
#[cfg(test)]
fn open(folder: &Path) -> Result<()> {
    if folder.exists() {
        Ok(())
    } else {
        Err(Error::Invalid("dosarul lipsește".to_owned()))
    }
}
