//! What every way to start the program shares: the options, the folder of the books, and one
//! program at a time on the same books.

use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::future::Future;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
#[cfg(any(windows, test))]
use std::time::Instant;

use axum::Router;
use libreconta_core::company::Companies;
use tokio::net::TcpListener;
use tokio::sync::Notify;

use crate::api::{self, Window};
use crate::net::doors::{Doors, Peer};
use crate::net::{self, Door, Network};

pub(crate) const USAGE: &str = "Utilizare: libreconta-server [--data DOSAR] [--port PORT] [--window | --open | --parola-noua | --serviciu | --fara-serviciu | --mcp] [--help]
  --data DOSAR    dosarul cu societățile (de obicei: data)
  --port PORT     portul de pe acest calculator (de obicei: 7340)
  --window        ecranele au fereastra lor, făcută de Edge sau Chrome; programul se oprește cu ea
  --open          deschide ecranele în browserul obișnuit
  --parola-noua   cere o parolă nouă pentru ADMIN și se oprește; programul trebuie să fie închis
  --serviciu      pornește de acum odată cu calculatorul (cere un administrator al calculatorului)
  --fara-serviciu nu mai pornește odată cu calculatorul
  --mcp           leagă un asistent AI de programul pornit (vedeți Administrare, Asistenți AI)
Fără opțiuni scrie adresa la care se deschide în browser.";

pub(crate) type Failed = Box<dyn std::error::Error + Send + Sync>;

const PORT: u16 = 7340;

#[derive(Default)]
pub(crate) struct Options {
    pub(crate) data: Option<PathBuf>,
    pub(crate) port: Option<u16>,
    /// Only the usage is asked for.
    pub(crate) help: bool,
    /// Started from an icon: the browser opens by itself, and an error stays on the screen.
    pub(crate) open: bool,
    /// The screens have a window of their own, and the program ends with it.
    pub(crate) window: bool,
    /// Only the password of ADMIN is changed.
    pub(crate) password: bool,
    pub(crate) service: Option<ServiceTask>,
    /// An assistant on this computer started it, and talks over the standard streams.
    pub(crate) mcp: bool,
}

/// What is asked about starting with the computer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ServiceTask {
    Make,
    Remove,
    /// The system itself starts the program like that.
    Run,
}

pub(crate) fn options(args: impl Iterator<Item = OsString>) -> Result<Options, Failed> {
    let mut options = Options::default();
    let mut args = args;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data") => {
                let folder = args.next().ok_or(USAGE)?;
                // An option in the place of the folder would become a folder with that name.
                if folder.to_string_lossy().starts_with("--") {
                    return Err(USAGE.into());
                }
                options.data = Some(folder.into());
            }
            Some("--help" | "-h") => options.help = true,
            Some("--port") => {
                let port = args.next().ok_or(USAGE)?;
                options.port = Some(port.to_str().ok_or(USAGE)?.parse()?);
            }
            Some("--open") => options.open = true,
            Some("--window") => options.window = true,
            Some("--parola-noua") => options.password = true,
            Some("--mcp") => options.mcp = true,
            Some("--serviciu") => options.service = Some(ServiceTask::Make),
            Some("--fara-serviciu") => options.service = Some(ServiceTask::Remove),
            Some("--ca-serviciu") => options.service = Some(ServiceTask::Run),
            _ => return Err(USAGE.into()),
        }
    }
    Ok(options)
}

/// Two programs on the same data could book the same thing twice. The system frees the
/// lock when the program ends, whatever the reason. Nothing when another one has it.
pub(crate) fn lock(data: &Path) -> Result<Option<File>, Failed> {
    let file = File::create(data.join("blocat"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

/// Shows an address or a file with the program that this computer uses for it.
pub(crate) fn open_outside(what: &std::ffi::OsStr) -> bool {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("rundll32.exe");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    command.arg(what).spawn().is_ok()
}

/// The folder where the programs of this user of Windows keep their data.
#[cfg(windows)]
pub(crate) fn user_folder() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

/// The books of the time when the program was called TheOSAGA get the new name of their folder.
/// Nothing is copied and nothing is deleted: the folder is renamed as a whole or stays as it is.
/// False when it stays although it has companies, because something stands under the new name.
#[cfg(any(windows, test))]
fn take_old_name(old: &Path, new: &Path) -> Result<bool, Failed> {
    if !old.is_dir() {
        return Ok(true);
    }
    // The installer makes the new folder; only an empty one can go.
    if new.exists() && fs::remove_dir(new).is_err() {
        return Ok(!old.join("societati.db").is_file());
    }
    // Windows renames no folder with an open file in it, so the lock is only tried.
    if lock(old)?.is_none() {
        return Err("TheOSAGA, versiunea veche a programului, este pornită. Închideți-o din Fișiere, Ieșire, apoi porniți din nou LibreConta.".into());
    }
    fs::rename(old, new).map_err(|error| {
        format!(
            "datele din {} nu s-au putut muta în {} ({error}). Nu s-a pierdut nimic: închideți programele care folosesc dosarul și porniți din nou LibreConta.",
            old.display(),
            new.display()
        )
    })?;
    Ok(true)
}

/// The folder of the books that the program works with.
#[derive(Debug)]
pub(crate) struct Books {
    pub(crate) folder: PathBuf,
    /// Companies of TheOSAGA that stay in their own folder. The user must hear of them.
    pub(crate) left: Option<PathBuf>,
}

impl Books {
    /// What to say about companies that are not here.
    pub(crate) fn note(&self) -> Option<String> {
        let left = self.left.as_ref()?;
        Some(format!(
            "Pe acest calculator mai sunt societăți ale versiunii vechi, TheOSAGA, în dosarul:\n{}\n\nLibreConta lucrează acum cu alt dosar, care nu este gol:\n{}\n\nCele vechi nu s-au pierdut și nu s-au schimbat. Ca să lucrați cu ele: închideți LibreConta, dați dosarului nou alt nume și porniți din nou LibreConta.",
            left.display(),
            self.folder.display()
        ))
    }
}

/// The usual folder of the books of this user, for the program with a window.
#[cfg(any(windows, test))]
pub(crate) fn own_books(user: &Path) -> Result<Books, Failed> {
    let (old, folder) = (user.join("TheOSAGA"), user.join("LibreConta"));
    let all = take_old_name(&old, &folder)?;
    let left = (!all).then_some(old);
    Ok(Books { folder, left })
}

/// The folder that was asked for. When it is the usual one of this user, it can still have its
/// old name.
pub(crate) fn books(asked: PathBuf) -> Result<Books, Failed> {
    #[cfg(windows)]
    if let Some(user) = user_folder().filter(|user| asked == user.join("LibreConta")) {
        return own_books(&user);
    }
    Ok(Books {
        folder: asked,
        left: None,
    })
}

/// Where the program that has the books answers, for a second start.
const ADDRESS: &str = "adresa";
/// Any free port of this computer.
const ANY: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

/// Such an address, when it is one of this computer.
pub(crate) fn place_of(address: &str) -> Option<SocketAddr> {
    let place: SocketAddr = address.trim().strip_prefix("http://")?.parse().ok()?;
    place.ip().is_loopback().then_some(place)
}

/// The program ready to answer.
pub(crate) struct Ready {
    /// Where its screens are.
    pub(crate) address: String,
    /// What the first visitor opens: the address, with the code of the first start.
    pub(crate) first: String,
    /// Where the other computers find it, once an Admin allowed the network of the firm.
    pub(crate) shared: Option<String>,
    /// How it is reached as it runs: what is open can change after the start.
    pub(crate) network: Network,
    /// Ends the program from its screens.
    pub(crate) stop: Arc<Notify>,
    doors: Doors,
    router: Router,
    _lock: File,
}

pub(crate) enum Start {
    Ready(Box<Ready>),
    /// Another program has these books; its address, when it wrote one.
    Taken(Option<String>),
}

pub(crate) async fn prepare(
    data: &Path,
    port: Option<u16>,
    window: Option<Arc<Window>>,
) -> Result<Start, Failed> {
    let companies = Companies::open(data)?;
    let Some(lock) = lock(data)? else {
        return Ok(Start::Taken(fs::read_to_string(data.join(ADDRESS)).ok()));
    };
    let wanted = port.unwrap_or(PORT);
    let network = Network::open(data, wanted)?;
    let (place, door) = network.main_door();
    let listener = match TcpListener::bind(place).await {
        Ok(listener) => listener,
        // Nobody types the address of a window, so another free port is as good; the one of the
        // last time first, because the page keeps its choices by address. Other computers do
        // type it.
        Err(_) if window.is_some() && port.is_none() && door == Door::Own => {
            let last = place_of(&fs::read_to_string(data.join(ADDRESS)).unwrap_or_default());
            match TcpListener::bind(last.unwrap_or(ANY)).await {
                Ok(listener) => listener,
                Err(_) => TcpListener::bind(ANY).await?,
            }
        }
        Err(error) => {
            return Err(format!("portul {wanted} nu poate fi folosit ({error})").into());
        }
    };
    let here = SocketAddr::from((Ipv4Addr::LOCALHOST, listener.local_addr()?.port()));
    let network = Network::open(data, here.port())?;
    let shared = network.address();
    let doors = network.hear(listener, door).await?;
    net::keep(network.clone());
    let stop = Arc::new(Notify::new());
    let (router, setup) = api::router(companies, network.clone(), stop.clone(), window)?;
    let address = format!("http://{here}");
    // Without it a second start only cannot bring the window forward.
    let _ = fs::write(data.join(ADDRESS), &address);
    let first = match setup {
        Some(code) => format!("{address}/#cod={code}"),
        None => address.clone(),
    };
    Ok(Start::Ready(Box::new(Ready {
        address,
        first,
        shared,
        network,
        stop,
        doors,
        router,
        _lock: lock,
    })))
}

/// The same for a service. It is made while another program has the books, and nobody starts it
/// again when that one closes: it looks for itself until they are free.
pub(crate) async fn prepare_in_turn(data: &Path, port: Option<u16>) -> Result<Ready, Failed> {
    loop {
        if let Start::Ready(ready) = prepare(data, port, None).await? {
            return Ok(*ready);
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

impl Ready {
    /// Answers until `ended`, then finishes what was asked before.
    pub(crate) async fn serve(
        self,
        ended: impl Future<Output = ()> + Send + 'static,
    ) -> Result<(), Failed> {
        let router = self.router.into_make_service_with_connect_info::<Peer>();
        axum::serve(self.doors, router)
            .with_graceful_shutdown(ended)
            .await?;
        Ok(())
    }
}

/// What the program that has the books did when it was asked for its window.
#[derive(Debug, PartialEq)]
pub(crate) enum Asked {
    Shown,
    /// It works for the browser.
    NoWindow,
    /// Nobody is there, or not yet.
    Silent,
}

/// Asks the program that has the books to bring its window forward.
pub(crate) fn bring_forward(address: &str) -> Asked {
    let ask = |place: SocketAddr| -> std::io::Result<Asked> {
        let mut stream = TcpStream::connect_timeout(&place, Duration::from_millis(500))?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        write!(
            stream,
            "POST /api/window HTTP/1.1\r\nHost: {place}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )?;
        let mut head = [0; 12];
        stream.read_exact(&mut head)?;
        Ok(match &head[9..] {
            b"204" => Asked::Shown,
            _ => Asked::NoWindow,
        })
    };
    place_of(address)
        .and_then(|place| ask(place).ok())
        .unwrap_or(Asked::Silent)
}

/// The same for a program that may be starting just now: it has the books before it answers.
#[cfg(any(windows, test))]
pub(crate) fn bring_forward_soon(data: &Path) -> (Asked, String) {
    let started = Instant::now();
    loop {
        let address = fs::read_to_string(data.join(ADDRESS)).unwrap_or_default();
        let asked = bring_forward(&address);
        if asked != Asked::Silent || started.elapsed() > Duration::from_secs(6) {
            return (asked, address);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Options, Failed> {
        options(line.split_whitespace().map(OsString::from))
    }

    #[test]
    fn the_options_are_read_and_no_option_becomes_a_folder() {
        let read_all = read("--data carti --port 7000 --open").unwrap();
        assert_eq!(read_all.data.unwrap(), Path::new("carti"));
        assert!(read_all.port == Some(7000) && read_all.open && !read_all.help);
        assert!(read("--window").unwrap().window);
        assert!(read("--help").unwrap().help);
        assert!(read("--parola-noua --data carti").unwrap().password);
        let service = read("--ca-serviciu --data carti").unwrap().service;
        assert_eq!(service, Some(ServiceTask::Run));
        for wrong in ["--data --help", "--data", "--port x", "carti"] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_books_of_the_old_name_move_over_whole_and_only_once() {
        let user = tempfile::tempdir().unwrap();
        let (old, new) = (user.path().join("TheOSAGA"), user.path().join("LibreConta"));
        assert_eq!(own_books(user.path()).unwrap().folder, new);
        assert!(!new.exists(), "nothing to move, nothing made");

        fs::create_dir_all(old.join("0001")).unwrap();
        fs::write(old.join("0001").join("registre.db"), "books").unwrap();
        // The installer has made the new folder already.
        fs::create_dir(&new).unwrap();
        assert!(own_books(user.path()).unwrap().left.is_none());
        assert!(!old.exists());
        let kept = fs::read_to_string(new.join("0001").join("registre.db")).unwrap();
        assert_eq!(kept, "books");

        // Whoever goes back to the old program and comes again finds both, untouched.
        // The user hears of them only when there are companies.
        fs::create_dir_all(old.join("0002")).unwrap();
        assert!(own_books(user.path()).unwrap().note().is_none());
        fs::write(old.join("societati.db"), "").unwrap();
        let note = own_books(user.path()).unwrap().note().unwrap();
        assert!(note.contains("TheOSAGA") && note.contains("nu s-au pierdut"));
        assert!(old.join("0002").is_dir() && !new.join("0002").exists());
    }

    #[test]
    fn books_in_use_by_the_old_program_stay_where_they_are() {
        let user = tempfile::tempdir().unwrap();
        let old = user.path().join("TheOSAGA");
        fs::create_dir(&old).unwrap();
        let held = lock(&old).unwrap().unwrap();
        let refused = own_books(user.path()).unwrap_err().to_string();
        assert!(refused.contains("Închideți-o"), "{refused}");
        assert!(old.is_dir() && !user.path().join("LibreConta").exists());
        drop(held);
        own_books(user.path()).unwrap();
        assert!(!old.exists());
    }

    /// Starts the program on a port of its own and answers with its address.
    async fn started(data: &Path, window: Option<Arc<Window>>) -> String {
        let Start::Ready(ready) = prepare(data, Some(0), window).await.unwrap() else {
            panic!("the books are free");
        };
        let address = ready.address.clone();
        tokio::spawn(ready.serve(std::future::pending()));
        address
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_start_brings_the_window_of_the_first_one_forward() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let data = tempfile::tempdir().unwrap();
        let shown = Arc::new(AtomicU32::new(0));
        let counted = shown.clone();
        let front = move || {
            counted.fetch_add(1, Ordering::SeqCst);
        };
        let window = Window::new(Box::new(front), PathBuf::new());
        let address = started(data.path(), Some(window)).await;
        let Start::Taken(Some(found)) = prepare(data.path(), None, None).await.unwrap() else {
            panic!("the books are in use");
        };
        assert_eq!(found, address);
        let folder = data.path().to_owned();
        let asked = tokio::task::spawn_blocking(move || bring_forward_soon(&folder));
        assert_eq!(asked.await.unwrap(), (Asked::Shown, address));
        assert_eq!(shown.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_service_waits_until_the_books_are_free() {
        let data = tempfile::tempdir().unwrap();
        let Start::Ready(open) = prepare(data.path(), Some(0), None).await.unwrap() else {
            panic!("the books are free");
        };
        let folder = data.path().to_owned();
        let service = tokio::spawn(async move {
            let ready = prepare_in_turn(&folder, Some(0)).await;
            ready.map(|ready| ready.address)
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!service.is_finished());
        let before = open.address.clone();
        drop(open);
        assert_ne!(service.await.unwrap().unwrap(), before);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_program_without_a_window_says_so_to_a_second_start() {
        let data = tempfile::tempdir().unwrap();
        let address = started(data.path(), None).await;
        let asked = tokio::task::spawn_blocking(move || bring_forward(&address));
        assert_eq!(asked.await.unwrap(), Asked::NoWindow);
        for silent in ["http://127.0.0.1:1", "altceva", "http://8.8.8.8:80", ""] {
            assert_eq!(bring_forward(silent), Asked::Silent, "{silent}");
        }
    }

    #[tokio::test]
    async fn a_window_takes_another_port_when_its_own_is_in_use() {
        let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)).await;
        let data = tempfile::tempdir().unwrap();
        let window = Window::new(Box::new(|| {}), PathBuf::new());
        let Start::Ready(ready) = prepare(data.path(), None, Some(window)).await.unwrap() else {
            panic!("the books are free");
        };
        let first = ready.address.clone();
        assert_ne!(first, format!("http://127.0.0.1:{PORT}"));
        // The next start finds the same place, where the page has kept its choices.
        drop(ready);
        // The task that stood at the door lets it go when it hears of the end.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let window = Window::new(Box::new(|| {}), PathBuf::new());
        let Start::Ready(ready) = prepare(data.path(), None, Some(window)).await.unwrap() else {
            panic!("the books are free");
        };
        assert_eq!(ready.address, first);
        drop(taken);
    }
}
