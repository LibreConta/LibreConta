//! The program in a console: it writes its address and answers until it is stopped.

use std::path::{Path, PathBuf};
use std::process::{Child, ExitCode};
use std::time::Instant;

use libreconta_core::users::{Users, hash_password};

use crate::browser_window;
use crate::net::Network;
use crate::start::{
    self, Asked, Failed, Options, Ready, ServiceTask, Start, USAGE, bring_forward, lock, options,
};
use crate::{mcp_bridge, service};

fn open_browser(address: &str) {
    if !start::open_outside(address.as_ref()) {
        println!("Deschideți adresa în browser.");
    }
}

/// The end of the browser that shows the window of the program.
async fn closed(window: Option<Child>, network: Network) {
    if let Some(mut window) = window {
        let started = Instant::now();
        let ended = tokio::task::spawn_blocking(move || window.wait()).await;
        // Other computers can still work in the program; an Admin stops it from its screens.
        if matches!(ended, Ok(Ok(_)))
            && started.elapsed() > browser_window::HANDED_OVER
            && !network.heard_by_others()
        {
            return;
        }
    }
    std::future::pending().await
}

/// The system stops the service.
static ENDED: tokio::sync::Notify = tokio::sync::Notify::const_new();

#[cfg(windows)]
pub(crate) fn end_service() {
    ENDED.notify_one();
}

/// Ctrl+C, or the window of the program is closed. Windows then leaves a few seconds.
async fn stopped() {
    #[cfg(unix)]
    if let Ok(mut told) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = told.recv() => {}
        }
        return;
    }
    #[cfg(windows)]
    if let Ok(mut closed) = tokio::signal::windows::ctrl_close() {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = closed.recv() => {}
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// For a forgotten password. Who can start this can read the files as well.
fn new_password(data: &Path) -> Result<(), Failed> {
    if !data.join("utilizatori.db").is_file() {
        return Err(format!("în dosarul {} nu sunt date LibreConta", data.display()).into());
    }
    let Some(_lock) = lock(data)? else {
        return Err("programul este pornit: închideți-l întâi".into());
    };
    println!("Parola nouă pentru ADMIN (se vede cât o scrieți):");
    let mut typed = String::new();
    std::io::stdin().read_line(&mut typed)?;
    let hash = hash_password(typed.trim_end_matches(['\r', '\n']))?;
    let name = Users::open(data)?.reset_admin(&hash)?;
    println!("Parola utilizatorului {name} a fost schimbată.");
    Ok(())
}

/// The icon of the program on a system where it has no window of its own.
#[cfg(not(windows))]
pub(crate) fn in_a_window() -> ExitCode {
    let window = browser_window::browser().is_some();
    started(options(std::env::args_os().skip(1)).map(|read| Options {
        window,
        open: !window,
        ..read
    }))
}

#[must_use]
pub fn main() -> ExitCode {
    started(options(std::env::args_os().skip(1)))
}

fn started(read: Result<Options, Failed>) -> ExitCode {
    let ended = match read {
        Ok(options) if options.help => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(options) => {
            let open = options.open;
            let asked = options.data.clone();
            if options.service == Some(ServiceTask::Remove) {
                return end(service::remove().map_err(|error| (error, open)));
            }
            start::books(asked.unwrap_or_else(|| PathBuf::from("data")))
                .and_then(|books| {
                    // Nothing but messages may stand on the output of this one.
                    if options.mcp {
                        return mcp_bridge::run(&books.folder);
                    }
                    if let Some(note) = books.note() {
                        println!("{note}\n");
                    }
                    let folder = books.folder;
                    match options.service {
                        _ if options.password => new_password(&folder),
                        Some(ServiceTask::Make) => service::make(&folder, options.port),
                        Some(ServiceTask::Remove) => Ok(()),
                        Some(ServiceTask::Run) => {
                            service::started_by_system();
                            service::run(move || run(&folder, options))
                        }
                        None => run(&folder, options),
                    }
                })
                .map_err(|error| (error, open))
        }
        Err(error) => Err((error, false)),
    };
    end(ended)
}

fn end(ended: Result<(), (Failed, bool)>) -> ExitCode {
    let Err((error, wait)) = ended else {
        return ExitCode::SUCCESS;
    };
    eprintln!("Eroare: {error}");
    if wait {
        eprintln!("Apăsați Enter pentru a închide fereastra.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    ExitCode::FAILURE
}

#[tokio::main]
async fn run(data: &Path, options: Options) -> Result<(), Failed> {
    if service::runs() {
        let ready = tokio::select! {
            ready = start::prepare_in_turn(data, options.port) => ready?,
            () = ENDED.notified() => return Ok(()),
        };
        return serve(ready, data, &options).await;
    }
    let ready = match start::prepare(data, options.port, None).await? {
        Start::Ready(ready) => ready,
        Start::Taken(address) => {
            if let Some(address) = address {
                let shown = options.window
                    && (tokio::task::block_in_place(|| bring_forward(&address) == Asked::Shown)
                        || browser_window::show(&address).is_some());
                if shown {
                    return Ok(());
                }
                if options.open {
                    open_browser(&address);
                    return Ok(());
                }
            }
            return Err(format!("LibreConta folosește deja dosarul {}", data.display()).into());
        }
    };
    serve(*ready, data, &options).await
}

async fn serve(ready: Ready, data: &Path, options: &Options) -> Result<(), Failed> {
    println!("LibreConta: {}", ready.address);
    println!("Date: {}", std::path::absolute(data)?.display());
    if let Some(address) = &ready.shared {
        println!("Pe celelalte calculatoare din rețea: {address}");
    }
    let first = ready.first.clone();
    if first != ready.address {
        println!("Prima pornire. Deschideți {first} și alegeți parola ADMIN.");
    }
    if options.open {
        println!("Lăsați fereastra deschisă cât lucrați. Închiderea ei oprește programul.");
        open_browser(&first);
    }
    let window = options
        .window
        .then(|| browser_window::show(&first))
        .flatten();
    let network = ready.network.clone();
    let stop = ready.stop.clone();
    ready
        .serve(async move {
            tokio::select! {
                () = stopped() => {}
                () = ENDED.notified() => {}
                () = stop.notified() => {}
                () = closed(window, network) => {}
            }
        })
        .await
}

/// A window here is a `sleep` that outlasts a hand-over, so these run where there is one.
#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::net::TcpListener;
    use std::process::Command;
    use std::time::Duration;

    use super::*;
    use crate::net::{Bind, Settings};

    fn office() -> Settings {
        Settings {
            bind: Bind::All,
            ..Settings::default()
        }
    }

    async fn started(data: &Path) -> Box<Ready> {
        let Start::Ready(ready) = start::prepare(data, Some(0), None).await.unwrap() else {
            panic!("the books are free");
        };
        ready
    }

    /// Does the program end, when its settings change while the window is open?
    async fn ends_after(before: Settings, meanwhile: Settings) -> bool {
        let data = tempfile::tempdir().unwrap();
        let ready = started(data.path()).await;
        ready.network.choose(before).await.unwrap();
        let window = Command::new("sleep").arg("6").spawn().unwrap();
        let over = tokio::spawn(closed(Some(window), ready.network.clone()));
        ready.network.choose(meanwhile).await.unwrap();
        tokio::time::timeout(Duration::from_secs(9), over)
            .await
            .is_ok()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_network_at_the_moment_of_closing_decides_whether_the_program_goes_on() {
        let (opened, shut) = tokio::join!(
            ends_after(Settings::default(), office()),
            ends_after(office(), Settings::default()),
        );
        assert!(!opened, "opened meanwhile: the colleagues go on");
        assert!(shut, "shut meanwhile: it ends as on a single computer");
    }

    #[tokio::test]
    async fn a_door_of_the_settings_that_did_not_open_keeps_nothing_running() {
        let data = tempfile::tempdir().unwrap();
        let taken = TcpListener::bind("0.0.0.0:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        let settings = format!(r#"{{ "bind": "all", "port": {port} }}"#);
        std::fs::write(data.path().join("retea.json"), settings).unwrap();
        let ready = started(data.path()).await;
        assert!(ready.shared.is_some(), "the settings ask for the network");
        assert!(!ready.network.heard_by_others(), "nobody can come");
    }
}
