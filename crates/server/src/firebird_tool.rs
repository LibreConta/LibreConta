//! `isql`, the tool of Firebird that SAGA C installs with itself. It runs the scripts of the
//! link on copies of a database. The engine opens the file by itself, without the service of
//! Firebird, so no password is asked for or known here.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use libreconta_core::saga::Firebird;
use libreconta_core::{Error, Result};

/// Names a program that takes the database as its one argument and the script as its input.
const OWN: &str = "LIBRECONTA_ISQL";
const PATIENCE: Duration = Duration::from_secs(10 * 60);
/// What is kept of each of the two outputs: together 1 MB.
const KEPT: usize = 512 * 1024;
/// The start of the names of the folders where the tool finds a database under a plain path.
const PLAIN: &str = "libreconta-firebird-";

#[derive(Debug, Clone)]
pub(crate) struct Tool {
    program: PathBuf,
    /// The program reads the script from its input, and needs no other argument.
    plain: bool,
    /// It takes paths in the code page of Windows, which has no ș and no ț.
    narrow: bool,
    patience: Duration,
}

/// The tool, when it is on this computer.
pub(crate) fn find() -> Option<Tool> {
    let own = std::env::var_os(OWN).map(PathBuf::from);
    if let Some(program) = own.filter(|p| p.is_file()) {
        return Some(Tool::new(program, true));
    }
    let known = usual_places().into_iter().find(|p| p.is_file())?;
    Some(Tool::new(known, false))
}

fn usual_places() -> Vec<PathBuf> {
    if cfg!(windows) {
        ["ProgramFiles", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(|top| Path::new(&top).join("Firebird\\Firebird30_Saga\\isql.exe"))
            .collect()
    } else {
        // Plain `isql` in these folders is often the tool of another database.
        [
            "/usr/bin/isql-fb",
            "/usr/local/bin/isql-fb",
            "/bin/isql-fb",
            "/opt/firebird/bin/isql",
        ]
        .map(PathBuf::from)
        .into()
    }
}

/// The script beside the copy of the database. It holds data of the company, so it goes away
/// whatever happens.
struct Script(PathBuf);

impl Script {
    fn write(database: &Path, script: &[u8]) -> Result<Script> {
        let mut name = database.file_name().unwrap_or_default().to_owned();
        name.push(".sql");
        let path = std::path::absolute(database)?.with_file_name(name);
        match fs::remove_file(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&path)?;
        // From here on the file is there, also when it cannot be written to its end.
        let made = Script(path);
        file.write_all(script)?;
        Ok(made)
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Another place for the database and its script, for a tool that cannot open the path they
/// have. It goes away whatever happens.
struct Detour {
    folder: PathBuf,
    /// The two files under their other names, and whether each is only a copy.
    files: [(PathBuf, bool); 2],
}

fn is_plain(path: &Path) -> bool {
    path.to_str().is_some_and(str::is_ascii)
}

/// Folders where every user of this computer may work, the private one first.
fn plain_places() -> impl Iterator<Item = PathBuf> {
    let shared = ["ProgramData", "PUBLIC"].into_iter();
    std::iter::once(std::env::temp_dir())
        .chain(shared.filter_map(std::env::var_os).map(PathBuf::from))
        .filter(|place| is_plain(place) && place.is_dir())
}

impl Detour {
    fn make(database: &Path, script: &Path) -> Result<Detour> {
        let moment = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let name = format!("{PLAIN}{}-{moment}", std::process::id());
        let mut refused = None;
        for place in plain_places() {
            forget_old(&place);
            let folder = place.join(&name);
            if let Err(error) = fs::create_dir(&folder) {
                refused = Some(error);
                continue;
            }
            let names = ["baza.fdb", "baza.sql"].map(|name| (folder.join(name), false));
            let mut made = Detour {
                folder,
                files: names,
            };
            for (from, (to, copied)) in [database, script].into_iter().zip(&mut made.files) {
                // A second name of the same file keeps its rights and takes no room. It needs
                // the same drive.
                if fs::hard_link(from, &*to).is_err() {
                    *copied = true;
                    fs::copy(from, to)?;
                }
            }
            return Ok(made);
        }
        Err(Error::Rule(format!(
            "Motorul Firebird nu poate deschide dosarul {}, pentru că numele lui are litere cu \
             semne, iar programul nu are alt loc de lucru{}",
            database.parent().unwrap_or(database).display(),
            refused.map_or_else(String::new, |error| format!(": {error}"))
        )))
    }

    /// What the tool wrote in a copy goes to the database itself.
    fn bring_back(&self, database: &Path) -> Result<()> {
        let (file, copied) = &self.files[0];
        if *copied {
            fs::copy(file, database)?;
        }
        Ok(())
    }
}

impl Drop for Detour {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// Removes what a computer that lost its power left there: it holds data of a company.
fn forget_old(place: &Path) {
    for entry in fs::read_dir(place).into_iter().flatten().flatten() {
        let old = || entry.metadata().ok()?.modified().ok()?.elapsed().ok();
        if entry.file_name().to_string_lossy().starts_with(PLAIN)
            && old().is_some_and(|age| age > 6 * PATIENCE)
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

impl Tool {
    fn new(program: PathBuf, plain: bool) -> Tool {
        Tool {
            program,
            plain,
            narrow: cfg!(windows) && !plain,
            patience: PATIENCE,
        }
    }

    #[cfg(test)]
    pub(crate) fn stand_in(program: &Path) -> Tool {
        Tool::new(program.to_owned(), true)
    }

    /// Where it is, for the screen.
    pub(crate) fn place(&self) -> String {
        self.program.display().to_string()
    }

    fn command(&self, database: &Path, script: &Path) -> Result<Command> {
        let mut command = Command::new(&self.program);
        if self.plain {
            command.arg(database).stdin(File::open(script)?);
        } else {
            command
                .args(["-q", "-b", "-ch", "WIN1252", "-user", "SYSDBA", "-i"])
                .args([script.as_os_str(), database.as_os_str()])
                .stdin(Stdio::null());
        }
        for name in ["ISC_USER", "ISC_PASSWORD"] {
            command.env_remove(name);
        }
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            /// No black window for a moment.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
        }
        Ok(command)
    }

    /// Waits for the end of the program, but not longer than its time.
    fn finished(&self, child: &mut Child, started: Instant) -> Result<ExitStatus> {
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status),
                Ok(None) if started.elapsed() < self.patience => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                waited => {
                    let _ = child.kill();
                    let _ = child.wait();
                    waited?;
                    return Err(self.too_long());
                }
            }
        }
    }

    fn too_long(&self) -> Error {
        Error::Rule(format!(
            "Motorul Firebird nu a terminat în {} minute și a fost oprit. Baza de date SAGA C a \
             rămas cum era. Reluați",
            self.patience.as_secs().div_ceil(60)
        ))
    }
}

/// Reads an output while the program runs, so that a full pipe does not stop it. The end is
/// what is kept: there stand the answer and the error at which the tool stops.
fn follow(mut output: impl Read + Send + 'static) -> Receiver<Vec<u8>> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut part = vec![0; 16 * 1024];
        loop {
            match output.read(&mut part) {
                Ok(0) => break,
                Ok(count) => {
                    kept.extend_from_slice(&part[..count]);
                    if kept.len() > 2 * KEPT {
                        kept.drain(..kept.len() - KEPT);
                    }
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        kept.drain(..kept.len().saturating_sub(KEPT));
        let _ = sender.send(kept);
    });
    receiver
}

impl Firebird for Tool {
    fn run(&self, database: &Path, script: &[u8]) -> Result<String> {
        let database = std::path::absolute(database)?;
        let script = Script::write(&database, script)?;
        let detour = (self.narrow && !is_plain(&database))
            .then(|| Detour::make(&database, &script.0))
            .transpose()?;
        let (there, asked) = match &detour {
            Some(detour) => (&detour.files[0].0, &detour.files[1].0),
            None => (&database, &script.0),
        };
        let started = Instant::now();
        let mut child = self.command(there, asked)?.spawn().map_err(|error| {
            Error::Rule(format!(
                "Motorul Firebird nu pornește ({}): {error}",
                self.place()
            ))
        })?;
        let said = child.stdout.take().map(follow);
        let faults = child.stderr.take().map(follow);
        let status = self.finished(&mut child, started)?;
        let mut text = String::new();
        for output in [said, faults].into_iter().flatten() {
            let left = self.patience.saturating_sub(started.elapsed());
            let bytes = output.recv_timeout(left).map_err(|_| self.too_long())?;
            text.push_str(&String::from_utf8_lossy(&bytes));
        }
        if status.success() {
            if let Some(detour) = &detour {
                detour.bring_back(&database)?;
            }
            return Ok(text);
        }
        let reason: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let last = &reason[reason.len().saturating_sub(4)..];
        let last: String = last.join(" ").chars().take(600).collect();
        Err(Error::Rule(format!(
            "Motorul Firebird s-a oprit cu o eroare, deci baza de date SAGA C a rămas cum era: {}",
            if last.is_empty() {
                "fără explicații"
            } else {
                &last
            }
        )))
    }
}

/// How the rest of the server gets the tool. The tests put another one here.
#[derive(Clone, Copy)]
pub(crate) struct Finder(pub(crate) fn() -> Option<Tool>);

impl Default for Finder {
    fn default() -> Self {
        Finder(find)
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A program in the place of `isql`, and a database for it.
    fn stand_in(script: &str, plain: bool) -> (tempfile::TempDir, Tool, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("isql");
        fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let work = folder.path().join("lucru cu spații");
        fs::create_dir(&work).unwrap();
        let database = work.join("cont_baza.fdb");
        fs::write(&database, "baza").unwrap();
        (folder, Tool::new(program, plain), database)
    }

    fn left_beside(database: &Path) -> usize {
        fs::read_dir(database.parent().unwrap()).unwrap().count() - 1
    }

    #[test]
    fn the_script_reaches_the_tool_and_its_two_outputs_come_back() {
        let check = r#"[ "$1 $2 $3 $4 $5 $6 $7" = "-q -b -ch WIN1252 -user SYSDBA -i" ] || exit 9
[ "$#" = 9 ] && [ -z "$ISC_USER$ISC_PASSWORD" ] || exit 8
stat -c %a "$8"; cat "$8" "$9"; echo greseli >&2"#;
        let (_folder, tool, database) = stand_in(check, false);
        let said = tool.run(&database, b"SELECT 1;\n").unwrap();
        assert_eq!(said, "600\nSELECT 1;\nbazagreseli\n");
        assert_eq!(left_beside(&database), 0);

        let (_folder, tool, database) = stand_in(r#"[ "$#" = 1 ] && cat - "$1""#, true);
        let said = tool.run(&database, b"SELECT 2;\n").unwrap();
        assert_eq!(said, "SELECT 2;\nbaza");
        assert_eq!(left_beside(&database), 0);
        assert!(tool.place().ends_with("/isql"));
    }

    /// The database under a path with ș, for a tool that stops at such a letter and writes.
    fn narrow(top: Option<&Path>) -> (Vec<tempfile::TempDir>, Tool, PathBuf) {
        let writes = r#"case "$8$9" in *[!\ -~]*) echo 'Unable to open' >&2; exit 1;; esac
cat "$8" >> "$9"; dirname "$9""#;
        let (folder, mut tool, database) = stand_in(writes, false);
        let user = top
            .map_or_else(tempfile::tempdir, tempfile::tempdir_in)
            .unwrap();
        let work = user.path().join("Ștefan ș");
        fs::create_dir(&work).unwrap();
        let moved = work.join("cont_baza.fdb");
        fs::copy(database, &moved).unwrap();
        let error = tool.run(&moved, b"x").unwrap_err().to_string();
        assert!(error.contains("Unable to open"), "{error}");
        tool.narrow = true;
        (vec![folder, user], tool, moved)
    }

    #[test]
    fn a_path_that_the_tool_cannot_open_gets_a_plain_name() {
        let mut tops = vec![None];
        // Another drive, where the file cannot have a second name.
        if cfg!(target_os = "linux") && Path::new("/dev/shm").is_dir() {
            tops.push(Some(Path::new("/dev/shm")));
        }
        for top in tops {
            let (_folders, tool, database) = narrow(top);
            let said = tool.run(&database, b" si scriptul").unwrap();
            assert_eq!(fs::read_to_string(&database).unwrap(), "baza si scriptul");
            assert!(said.contains(PLAIN), "{said}");
            assert!(!Path::new(said.trim()).exists(), "nothing stays there");
            assert_eq!(left_beside(&database), 0);
        }
    }

    #[test]
    fn a_tool_that_fails_says_why_and_leaves_no_script() {
        let fails = "echo 'Statement failed, SQLSTATE = 42000' >&2; exit 1";
        let (_folder, tool, database) = stand_in(fails, false);
        let error = tool.run(&database, b"GRESIT;").unwrap_err().to_string();
        assert!(error.contains("SQLSTATE = 42000"), "{error}");
        assert_eq!(left_beside(&database), 0);

        let (folder, tool, database) = stand_in("", false);
        fs::remove_file(folder.path().join("isql")).unwrap();
        let error = tool.run(&database, b"").unwrap_err().to_string();
        assert!(error.contains("nu pornește"), "{error}");
        assert_eq!(left_beside(&database), 0);
    }

    #[test]
    fn a_tool_that_does_not_end_is_stopped() {
        let (folder, mut tool, database) = stand_in(r#"echo $$ > "$0.pid"; exec sleep 60"#, false);
        tool.patience = Duration::from_millis(500);
        let started = Instant::now();
        let error = tool.run(&database, b"").unwrap_err().to_string();
        assert!(error.contains("nu a terminat"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(20));
        assert_eq!(left_beside(&database), 0);
        let number = fs::read_to_string(folder.path().join("isql.pid")).unwrap();
        assert!(!Path::new("/proc").join(number.trim()).exists() || !cfg!(target_os = "linux"));
    }

    #[test]
    fn a_long_answer_neither_stops_the_tool_nor_fills_the_memory() {
        let long =
            "head -c 5000000 /dev/zero | tr '\\0' x; head -c 3000000 /dev/zero >&2; echo GATA";
        let (_folder, tool, database) = stand_in(long, false);
        let said = tool.run(&database, b"").unwrap();
        assert_eq!(said.len(), 2 * KEPT);
        assert!(said.contains("GATA"), "the end is what is kept");
    }
}
