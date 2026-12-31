//! The window of the program. Edge or Chrome shows the screens without its own bars and tabs,
//! with a profile of its own, so that the end of that browser is the end of the work.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// A browser that ends sooner has only told one that runs already to open the window.
pub(crate) const HANDED_OVER: Duration = Duration::from_secs(5);

/// Where the browsers are that can open a window of an application.
fn places() -> Vec<PathBuf> {
    if let Some(own) = std::env::var_os("LIBRECONTA_BROWSER") {
        return vec![own.into()];
    }
    if cfg!(windows) {
        let folders = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
            .map(|name| std::env::var_os(name).map(PathBuf::from));
        [
            "Microsoft\\Edge\\Application\\msedge.exe",
            "Google\\Chrome\\Application\\chrome.exe",
            "BraveSoftware\\Brave-Browser\\Application\\brave.exe",
            "Chromium\\Application\\chrome.exe",
        ]
        .iter()
        .flat_map(|program| folders.iter().flatten().map(move |f| f.join(program)))
        .collect()
    } else if cfg!(target_os = "macos") {
        [
            "Google Chrome.app/Contents/MacOS/Google Chrome",
            "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ]
        .map(|program| Path::new("/Applications").join(program))
        .into()
    } else {
        let folders = std::env::var_os("PATH").unwrap_or_default();
        [
            "google-chrome",
            "chromium",
            "chromium-browser",
            "microsoft-edge",
        ]
        .iter()
        .flat_map(|name| std::env::split_paths(&folders).map(move |f| f.join(name)))
        .collect()
    }
}

pub(crate) fn browser() -> Option<PathBuf> {
    places().into_iter().find(|program| program.is_file())
}

/// The profile stands beside the data and not in them: an archive of the folder does not need
/// it, and it can be deleted.
fn profile() -> Option<PathBuf> {
    let folder = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".cache")))
    }?;
    Some(folder.join("LibreConta-fereastra"))
}

fn arguments(address: &str, profile: &Path) -> Vec<OsString> {
    let mut folder = OsString::from("--user-data-dir=");
    folder.push(profile);
    let mut all: Vec<OsString> = [
        &format!("--app={address}"),
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-mode",
        "--disable-features=Translate,msEdgeSidebarV2,msHubApps",
    ]
    .map(OsString::from)
    .into();
    all.push(folder);
    // Later the browser keeps the size that the user gave the window.
    if !profile.is_dir() {
        all.push("--window-size=1280,860".into());
    }
    all
}

/// Opens the window. Nothing when this computer has no such browser.
pub(crate) fn show(address: &str) -> Option<Child> {
    Command::new(browser()?)
        .args(arguments(address, &profile()?))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_window_has_its_own_profile_and_a_size_only_at_first() {
        let folder = tempfile::tempdir().unwrap();
        let profile = folder.path().join("fereastra");
        let first = arguments("http://127.0.0.1:7340", &profile);
        assert_eq!(first[0], "--app=http://127.0.0.1:7340");
        assert!(first.contains(&"--window-size=1280,860".into()));
        let mut own = OsString::from("--user-data-dir=");
        own.push(&profile);
        assert!(first.contains(&own));
        std::fs::create_dir(&profile).unwrap();
        let later = arguments("http://127.0.0.1:7340", &profile);
        assert_eq!(later.len(), first.len() - 1);
    }
}
