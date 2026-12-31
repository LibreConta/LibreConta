//! Starting with the computer, before anybody signs in: a service of Windows, or a unit of
//! systemd. Both need an administrator of the computer once, when they are made.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(any(windows, test))]
use libreconta_core::users::Users;
use serde::Serialize;

use crate::start::Failed;

static RUNS: AtomicBool = AtomicBool::new(false);

/// Was this program started by the system? Nobody sits in front of it then: a window that it
/// opens is seen by no one.
pub(crate) fn runs() -> bool {
    RUNS.load(Ordering::Relaxed)
}

pub(crate) fn started_by_system() {
    RUNS.store(true, Ordering::Relaxed);
}

/// What the page says about it.
#[derive(Debug, Serialize)]
pub(crate) struct Service {
    /// `windows`, `systemd` or nothing, when this system has none that the program knows.
    kind: Option<&'static str>,
    installed: bool,
    runs: bool,
    /// What an administrator writes in a console to make it, and to remove it.
    pub(crate) make: String,
    pub(crate) remove: String,
}

fn quoted(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

/// The console program, which stands beside the one with a window.
pub(crate) fn program() -> std::io::Result<PathBuf> {
    let own = std::env::current_exe()?;
    let name = if cfg!(windows) {
        "libreconta-server.exe"
    } else {
        "libreconta-server"
    };
    let beside = own.with_file_name(name);
    Ok(if beside.is_file() { beside } else { own })
}

/// The whole path, without a separator at its end: before a quote, a `\\` of Windows would take
/// the quote with it.
fn whole(folder: &Path) -> std::io::Result<PathBuf> {
    Ok(std::path::absolute(folder)?.components().collect())
}

pub(crate) fn state(data: &Path) -> Service {
    let program = program().map(|p| quoted(&p)).unwrap_or_default();
    let data = whole(data).unwrap_or_else(|_| data.to_owned());
    let sudo = if cfg!(windows) { "" } else { "sudo " };
    Service {
        kind: system::KIND,
        installed: system::installed(),
        runs: runs(),
        make: format!("{sudo}{program} --serviciu --data {}", quoted(&data)),
        remove: format!("{sudo}{program} --fara-serviciu"),
    }
}

/// The arguments with which the system starts the program.
#[cfg_attr(not(any(windows, target_os = "linux", test)), allow(dead_code))]
fn arguments(data: &Path, port: Option<u16>) -> Vec<OsString> {
    let mut all: Vec<OsString> = vec!["--ca-serviciu".into(), "--data".into(), data.into()];
    if let Some(port) = port {
        all.extend(["--port".into(), port.to_string().into()]);
    }
    all
}

/// Has nobody chosen the password of ADMIN yet? The code for that is written where the program
/// starts, and what a service of Windows writes is seen by no one.
#[cfg(any(windows, test))]
fn without_admin(data: &Path) -> Result<bool, Failed> {
    Ok(!data.join("utilizatori.db").is_file() || Users::open(data)?.is_empty()?)
}

/// Makes the service and starts it. A program that has the books now must be closed; the service
/// waits for that (see `start::prepare_in_turn`).
pub(crate) fn make(data: &Path, port: Option<u16>) -> Result<(), Failed> {
    let data = whole(data)?;
    if !data.is_dir() {
        return Err(format!("dosarul {} nu există", data.display()).into());
    }
    system::make(&program()?, &data, port)
}

pub(crate) use system::{remove, run};

/// What PowerShell does to run the same command as an administrator. Who says no to the question
/// of Windows leaves `$p` empty, and `exit` with nothing would mean that all went well.
#[cfg(any(windows, test))]
fn question(program: &Path, data: Option<&Path>) -> String {
    // Inside single quotes PowerShell changes only the quote itself.
    let single = |text: String| format!("'{}'", text.replace('\'', "''"));
    let arguments = match data {
        Some(data) => format!("--serviciu --data {}", quoted(data)),
        None => "--fara-serviciu".to_owned(),
    };
    format!(
        "try {{ $p = Start-Process -FilePath {} -ArgumentList {} -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ErrorAction Stop }} catch {{ exit 1 }}; exit $p.ExitCode",
        single(program.display().to_string()),
        single(arguments)
    )
}

/// Asks the administrator of Windows, in the window of the system, and runs the same command.
#[cfg(windows)]
pub(crate) fn ask_the_system(data: Option<&Path>) -> std::io::Result<bool> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let data = data.map(whole).transpose()?;
    let command = question(&program()?, data.as_deref());
    let ended = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &command])
        .creation_flags(NO_WINDOW)
        .status()?;
    Ok(ended.success())
}

#[cfg(target_os = "linux")]
mod system {
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;

    use super::{Failed, Path, arguments};

    pub(super) const KIND: Option<&str> = Some("systemd");
    const UNIT: &str = "/etc/systemd/system/libreconta.service";

    pub(super) fn installed() -> bool {
        Path::new(UNIT).is_file()
    }

    /// A word of a line of systemd: `%` and `$` mean something there.
    fn word(text: &str) -> String {
        let text = text
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
            .replace('$', "$$");
        format!("\"{text}\"")
    }

    pub(super) fn unit(program: &Path, data: &Path, port: Option<u16>, user: &str) -> String {
        let line: Vec<String> = std::iter::once(program.as_os_str().to_owned())
            .chain(arguments(data, port))
            .map(|part| word(&part.to_string_lossy()))
            .collect();
        format!(
            "[Unit]
Description=LibreConta, program de contabilitate
After=network-online.target
Wants=network-online.target
StartLimitIntervalSec=0

[Service]
ExecStart={}
User={user}
# The ports 80 and 443, and nothing else of what an administrator may do.
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
NoNewPrivileges=yes
# Each connection is an open file, and 1024 are few for a server on the internet.
LimitNOFILE=65536
ProtectSystem=full
PrivateTmp=yes
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
",
            line.join(" ")
        )
    }

    fn systemctl(arguments: &[&str]) -> Result<(), Failed> {
        let ended = Command::new("systemctl").args(arguments).status()?;
        if ended.success() {
            return Ok(());
        }
        Err(format!("systemctl {} nu a reușit", arguments.join(" ")).into())
    }

    pub(super) fn make(program: &Path, data: &Path, port: Option<u16>) -> Result<(), Failed> {
        // The books keep their owner, and the service works as him.
        let owner = fs::metadata(data)?.uid();
        let named = Command::new("id")
            .args(["-nu", &owner.to_string()])
            .output()?;
        let user = String::from_utf8_lossy(&named.stdout).trim().to_owned();
        if !named.status.success() || user.is_empty() {
            return Err(format!("dosarul {} nu are un proprietar cunoscut", data.display()).into());
        }
        fs::write(UNIT, unit(program, data, port, &user)).map_err(|error| {
            format!("{UNIT} nu poate fi scris ({error}). Porniți comanda cu sudo")
        })?;
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", "--now", "libreconta.service"])?;
        println!("LibreConta pornește acum odată cu calculatorul, ca utilizatorul {user}.");
        println!("Ce scrie programul se vede cu: journalctl -u libreconta");
        Ok(())
    }

    pub(crate) fn remove() -> Result<(), Failed> {
        if !installed() {
            println!("LibreConta nu pornește odată cu calculatorul.");
            return Ok(());
        }
        systemctl(&["disable", "--now", "libreconta.service"])?;
        fs::remove_file(UNIT)?;
        systemctl(&["daemon-reload"])?;
        println!("LibreConta nu mai pornește odată cu calculatorul. Datele au rămas la locul lor.");
        Ok(())
    }

    /// systemd needs nothing more than a program that runs.
    pub(crate) fn run(work: impl FnOnce() -> Result<(), Failed>) -> Result<(), Failed> {
        work()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_folder_with_spaces_and_signs_stays_one_word() {
            let text = unit(
                Path::new("/opt/Libre Conta/libreconta-server"),
                Path::new("/srv/50% \"carti\" $x"),
                Some(7340),
                "ana",
            );
            assert!(text.contains(
                r#"ExecStart="/opt/Libre Conta/libreconta-server" "--ca-serviciu" "--data" "/srv/50%% \"carti\" $$x" "--port" "7340""#
            ), "{text}");
            assert!(text.contains("\nUser=ana\n"));
        }
    }
}

#[cfg(windows)]
mod system {
    use std::ffi::OsString;
    use std::process::Command;
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Duration;

    use windows_service::service::{
        Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceControl,
        ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceFailureActions,
        ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus,
        ServiceType,
    };
    use windows_service::service_control_handler::{
        self, ServiceControlHandlerResult, ServiceStatusHandle,
    };
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    use windows_service::{Error, define_windows_service, service_dispatcher};

    use super::{Failed, Path, arguments, without_admin};
    use crate::start::lock;

    pub(super) const KIND: Option<&str> = Some("windows");
    const NAME: &str = "LibreConta";
    /// An account that Windows makes for this service alone. It may touch only what it is given.
    const ACCOUNT: &str = "NT SERVICE\\LibreConta";

    fn manager(access: ServiceManagerAccess) -> windows_service::Result<ServiceManager> {
        ServiceManager::local_computer(None::<&str>, access)
    }

    pub(super) fn installed() -> bool {
        manager(ServiceManagerAccess::CONNECT)
            .and_then(|m| m.open_service(NAME, ServiceAccess::QUERY_STATUS))
            .is_ok()
    }

    /// Numbers of Windows: there is no such service, it does not run, and it goes away as soon as
    /// the last one who looks at it has closed it.
    const NONE: i32 = 1060;
    const IDLE: i32 = 1062;
    const LEAVING: i32 = 1072;

    fn number(error: &Error) -> Option<i32> {
        match error {
            Error::Winapi(why) => why.raw_os_error(),
            _ => None,
        }
    }

    /// The crate says only that a call failed. Windows says why, in the language of the user.
    fn not(done: &'static str) -> impl Fn(Error) -> Failed {
        move |error| {
            match &error {
            _ if number(&error) == Some(LEAVING) => "serviciul de dinainte nu a plecat încă. Închideți fereastra Servicii din Windows sau reporniți calculatorul, apoi încercați din nou".into(),
            Error::Winapi(why) => format!("serviciul nu a putut fi {done}: {why}").into(),
            _ => format!("serviciul nu a putut fi {done}: {error}").into(),
        }
        }
    }

    pub(super) fn make(program: &Path, data: &Path, port: Option<u16>) -> Result<(), Failed> {
        let manager = manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)
            .map_err(|_| "serviciul poate fi făcut numai de un administrator al calculatorului")?;
        if without_admin(data)? {
            return Err(format!(
                "în dosarul {} nu este aleasă încă parola ADMIN. Porniți întâi programul cu acest dosar și alegeți parola, apoi faceți serviciul",
                data.display()
            )
            .into());
        }
        let info = ServiceInfo {
            name: NAME.into(),
            display_name: "LibreConta, program de contabilitate".into(),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: program.to_owned(),
            launch_arguments: arguments(data, port),
            dependencies: vec![],
            account_name: Some(ACCOUNT.into()),
            account_password: None,
        };
        let access = ServiceAccess::ALL_ACCESS;
        match manager.open_service(NAME, access) {
            Ok(there) => {
                there.change_config(&info).map_err(not("schimbat"))?;
                set_up(&there, program, data)
            }
            Err(error) if number(&error) == Some(NONE) => {
                let new = manager
                    .create_service(&info, access)
                    .map_err(not("făcut"))?;
                let done = set_up(&new, program, data);
                if done.is_err() {
                    // Half a service would fail at every start of the computer.
                    let _ = new.delete();
                }
                done
            }
            Err(error) => Err(not("schimbat")(error)),
        }
    }

    /// What a service has beside its command: a text, new tries, and access to the books. Then
    /// it starts; one that ran with other settings starts again.
    fn set_up(service: &Service, program: &Path, data: &Path) -> Result<(), Failed> {
        service
            .set_description("Ține pornită contabilitatea pentru calculatoarele firmei.")
            .map_err(not("făcut"))?;
        // After a failure, for example a port that another program has, it tries again. Windows
        // follows the second of these two only from its next start on.
        let again = ServiceAction {
            action_type: ServiceActionType::Restart,
            delay: Duration::from_secs(10),
        };
        service
            .update_failure_actions(ServiceFailureActions {
                reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 60 * 60)),
                reboot_msg: None,
                command: None,
                actions: Some(vec![again; 3]),
            })
            .map_err(not("făcut"))?;
        if service
            .set_failure_actions_on_non_crash_failures(true)
            .is_err()
        {
            // Wine does not know it. All the rest works without it.
            println!("Dacă nu reușește să pornească, serviciul nu mai încearcă singur.");
        }
        for (place, right) in [
            (data, "(OI)(CI)M"),
            (program.parent().unwrap_or(program), "(OI)(CI)RX"),
        ] {
            let given = Command::new("icacls.exe")
                .arg(place)
                .args(["/grant", &format!("{ACCOUNT}:{right}"), "/T", "/C", "/Q"])
                .output()?;
            if !given.status.success() {
                return Err(format!("serviciul nu a primit acces la {}", place.display()).into());
            }
        }
        stop(service)?;
        let free = lock(data)?.is_some();
        service.start::<OsString>(&[]).map_err(not("pornit"))?;
        println!(
            "LibreConta pornește acum odată cu calculatorul, cu datele din {}.",
            data.display()
        );
        if !free {
            println!(
                "Programul este deschis acum cu aceleași date. Închideți-l: serviciul pornește în câteva secunde."
            );
        }
        Ok(())
    }

    /// Stops it and waits, because its files and its books are free only then.
    fn stop(service: &Service) -> Result<(), Failed> {
        let state = || service.query_status().map(|status| status.current_state);
        match state().map_err(not("oprit"))? {
            ServiceState::Stopped => return Ok(()),
            // It was told already.
            ServiceState::StopPending => {}
            _ => {
                if let Err(error) = service.stop()
                    && number(&error) != Some(IDLE)
                {
                    return Err(not("oprit")(error));
                }
            }
        }
        for _ in 0..60 {
            if state().map_err(not("oprit"))? == ServiceState::Stopped {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Err("serviciul nu s-a oprit în 30 de secunde. Încercați din nou".into())
    }

    pub(crate) fn remove() -> Result<(), Failed> {
        let manager = manager(ServiceManagerAccess::CONNECT).map_err(not("scos"))?;
        let service = match manager.open_service(NAME, ServiceAccess::ALL_ACCESS) {
            Ok(service) => service,
            Err(error) if number(&error) == Some(NONE) => {
                println!("LibreConta nu pornește odată cu calculatorul.");
                return Ok(());
            }
            Err(_) => {
                return Err(
                    "serviciul poate fi scos numai de un administrator al calculatorului".into(),
                );
            }
        };
        stop(&service)?;
        service.delete().map_err(not("scos"))?;
        println!("LibreConta nu mai pornește odată cu calculatorul. Datele au rămas la locul lor.");
        Ok(())
    }

    type Work = Box<dyn FnOnce() -> Result<(), Failed> + Send>;
    /// What the service does. Windows calls a function without arguments of ours.
    static WORK: Mutex<Option<Work>> = Mutex::new(None);

    define_windows_service!(entry, serve);

    /// Hands this process to Windows, which then calls `serve` in a thread of its own.
    pub(crate) fn run(
        work: impl FnOnce() -> Result<(), Failed> + Send + 'static,
    ) -> Result<(), Failed> {
        if let Ok(mut place) = WORK.lock() {
            *place = Some(Box::new(work));
        }
        service_dispatcher::start(NAME, entry).map_err(|_| {
            "--ca-serviciu este numai pentru Windows. Folosiți --serviciu, ca administrator".into()
        })
    }

    fn serve(_: Vec<OsString>) {
        let work = WORK.lock().ok().and_then(|mut place| place.take());
        let state = |current_state, exit_code| ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state,
            controls_accepted: if current_state == ServiceState::Running {
                ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
            } else {
                ServiceControlAccept::empty()
            },
            exit_code,
            checkpoint: 0,
            // What was asked before is finished first.
            wait_hint: if current_state == ServiceState::StopPending {
                Duration::from_secs(30)
            } else {
                Duration::default()
            },
            process_id: None,
        };
        let place: Arc<OnceLock<ServiceStatusHandle>> = Arc::default();
        let known = place.clone();
        let handler = move |control| match control {
            ServiceControl::Stop | ServiceControl::Shutdown | ServiceControl::Preshutdown => {
                if let Some(told) = known.get() {
                    let _ = told.set_service_status(state(
                        ServiceState::StopPending,
                        ServiceExitCode::Win32(0),
                    ));
                }
                crate::console::end_service();
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        };
        let Ok(told) = service_control_handler::register(NAME, handler) else {
            return;
        };
        let _ = place.set(told);
        let _ = told.set_service_status(state(ServiceState::Running, ServiceExitCode::Win32(0)));
        let ended = work.map_or(Ok(()), |work| work());
        let code = match ended {
            Ok(()) => ServiceExitCode::Win32(0),
            Err(error) => {
                eprintln!("Eroare: {error}");
                // Windows starts it again (see `make`).
                ServiceExitCode::ServiceSpecific(1)
            }
        };
        let _ = told.set_service_status(state(ServiceState::Stopped, code));
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod system {
    use super::{Failed, Path};

    pub(super) const KIND: Option<&str> = None;

    pub(super) fn installed() -> bool {
        false
    }

    pub(super) fn make(_: &Path, _: &Path, _: Option<u16>) -> Result<(), Failed> {
        Err("pe acest sistem programul nu știe să pornească singur".into())
    }

    pub(crate) fn remove() -> Result<(), Failed> {
        Ok(())
    }

    pub(crate) fn run(work: impl FnOnce() -> Result<(), Failed>) -> Result<(), Failed> {
        work()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_no_to_the_question_of_windows_is_a_failure() {
        let program = Path::new("C:\\Users\\Ana d'Arc\\libreconta-server.exe");
        let asked = question(program, Some(Path::new("C:\\Date firmă")));
        assert_eq!(
            asked,
            "try { $p = Start-Process -FilePath 'C:\\Users\\Ana d''Arc\\libreconta-server.exe' -ArgumentList '--serviciu --data \"C:\\Date firmă\"' -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ErrorAction Stop } catch { exit 1 }; exit $p.ExitCode"
        );
        assert!(question(program, None).contains("-ArgumentList '--fara-serviciu' "));
    }

    #[test]
    fn books_without_the_password_of_admin_wait_for_it() {
        let data = tempfile::tempdir().unwrap();
        assert!(without_admin(data.path()).unwrap());
        assert_eq!(std::fs::read_dir(data.path()).unwrap().count(), 0);
        let mut users = Users::open(data.path()).unwrap();
        assert!(without_admin(data.path()).unwrap());
        let hash = libreconta_core::users::hash_password("parola-de-test").unwrap();
        users.create_admin(&hash).unwrap();
        assert!(!without_admin(data.path()).unwrap());
    }

    #[test]
    fn the_folder_in_the_command_has_no_separator_at_its_end() {
        let data = tempfile::tempdir().unwrap();
        let typed = data.path().join("");
        assert!(
            typed
                .display()
                .to_string()
                .ends_with(std::path::MAIN_SEPARATOR)
        );
        assert_eq!(whole(&typed).unwrap().as_os_str(), data.path().as_os_str());
        let command = state(&typed).make;
        assert!(
            command.ends_with(&format!("--data {}", quoted(data.path()))),
            "{command}"
        );
    }
}
