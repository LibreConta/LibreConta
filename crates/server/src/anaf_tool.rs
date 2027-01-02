//! DUKIntegrator, the free tool of ANAF: the one that the program has made ready, or one that is
//! installed on this computer. It checks a declaration and puts it in the official PDF, without
//! the network; signing is done by a person in its own window.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use libreconta_core::filing::der::holder;
use libreconta_core::filing::read::{inside_pdf, kind_of, may_hold_signature, plain_name, signer};
use libreconta_core::filing::{SENT, SIGNING};
use libreconta_core::tool_list::PROGRAM;
use libreconta_core::{Error, Result};
use serde::Serialize;

use crate::anaf_kit::{FOLDER, Kit, plain};
use crate::certificate::Certificate;

/// Beside the tool: which Java runs it.
pub(crate) const JAVA_PLACE: &str = "java.txt";
const PATIENCE: Duration = Duration::from_secs(10 * 60);
/// The tool asks ANAF for its updates only from its own window.
const OFFLINE: [&str; 5] = [
    "-Dhttp.proxyHost=127.0.0.1",
    "-Dhttp.proxyPort=9",
    "-Dhttps.proxyHost=127.0.0.1",
    "-Dhttps.proxyPort=9",
    "-Djava.awt.headless=true",
];

#[derive(Clone)]
pub(crate) struct AnafTool {
    data: PathBuf,
    /// Holds the folder of the tool; the file is in the folder of the data.
    choice: PathBuf,
    pub(crate) kit: Kit,
    windows: Arc<Windows>,
}

/// The windows of the tool that this program has opened.
#[derive(Default)]
struct Windows {
    open: AtomicUsize,
    last: Mutex<Option<Instant>>,
}

/// More of them only take memory.
const MOST_WINDOWS: usize = 5;
/// In this time the tool has read its settings, which name the declaration.
const READING: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 3 });
const KEPT_UNSIGNED: Duration = Duration::from_secs(2 * 24 * 60 * 60);

/// What is asked of the tool.
#[derive(Clone, Copy)]
pub(crate) enum Wish<'a> {
    /// With the ZIP that belongs to it, which only stays beside it.
    Check(Option<&'a [u8]>),
    /// The official PDF, with a ZIP attached or without.
    Pdf(Option<&'a [u8]>),
    /// The same, signed with a certificate of Windows. The tool asks for no PIN: Windows or the
    /// program of the token does.
    Signed(Option<&'a [u8]>, &'a Certificate),
}

/// The settings with which the tool signs from the store of Windows. It wants a library to be
/// named, and does not open it.
const CARD: &str = "libreconta";
const CARD_SETTINGS: &str =
    "name=Windows\r\nlibrary=C:\\WINDOWS\\system32\\crypt32.dll\r\nalgorithm=mscapi\r\n";

/// What the tool says about a declaration.
#[derive(Debug, Serialize)]
pub(crate) struct Verdict {
    /// Can the file be sent in? It can also have remarks.
    pub(crate) accepted: bool,
    pub(crate) remarks: String,
    /// Which validator of ANAF looked at it, as `J12.0.1`, when the tool says it.
    pub(crate) validator: String,
    /// A newer one that ANAF has and that could not be fetched.
    pub(crate) newer: Option<String>,
    #[serde(skip)]
    pub(crate) pdf: Option<Vec<u8>>,
}

impl AnafTool {
    pub(crate) fn open(data: &Path) -> AnafTool {
        AnafTool::with(data, Kit::open(data))
    }

    pub(crate) fn with(data: &Path, kit: Kit) -> AnafTool {
        AnafTool {
            data: data.to_owned(),
            choice: data.join("dukintegrator"),
            kit,
            windows: Arc::default(),
        }
    }

    /// The folder of the tool, when one was chosen.
    pub(crate) fn folder(&self) -> Option<PathBuf> {
        let kept = fs::read_to_string(&self.choice).ok()?;
        // That of the program is named from the folder of the data, which can move.
        Some(self.data.join(kept.trim())).filter(|f| f.join(PROGRAM).is_file())
    }

    /// Is it the one that the program has made ready?
    pub(crate) fn own(&self) -> bool {
        self.folder()
            .is_some_and(|folder| folder == self.kit.dist())
    }

    /// Gets the tool from ANAF, with a Java for it, and chooses it as soon as it can be used.
    /// `first` is the declaration that somebody waits for.
    pub(crate) fn prepare(&self, first: Option<String>) {
        let choice = self.choice.clone();
        self.kit.prepare(first, move || {
            fs::write(choice, format!("{FOLDER}/dist"))?;
            Ok(())
        });
    }

    /// How a file is named for the tool. Java loses letters that the system does not have in its
    /// old code page, as ș, so such a file is named from the folder in which the tool runs.
    fn named(&self, file: &Path) -> PathBuf {
        if !self.own() {
            return file.to_owned();
        }
        let data = std::path::absolute(&self.data).unwrap_or_default();
        match file.strip_prefix(data) {
            Ok(rest) if !plain(file) && plain(rest) => {
                let up = FOLDER.split('/').map(|_| "..").collect::<PathBuf>();
                up.join(rest)
            }
            _ => file.to_owned(),
        }
    }

    /// A run of the tool, up to its own arguments.
    fn command(&self, tool: &Path, options: &[&str]) -> Result<Command> {
        let program = std::path::absolute(tool.join(PROGRAM))?;
        let mut command = run_java(&java(tool));
        command.args(options).arg("-jar").arg(self.named(&program));
        // It leaves a log where it runs, and one of the user may look there for its settings.
        command.current_dir(if self.own() { self.kit.folder() } else { tool });
        Ok(command)
    }

    /// Keeps the folder of the tool, or of its kit. An empty one leaves the tool out.
    pub(crate) fn choose(&self, folder: &str) -> Result<()> {
        if folder.trim().is_empty() {
            self.kit.remove()?;
            return match fs::remove_file(&self.choice) {
                Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            };
        }
        let folder = std::path::absolute(folder.trim())?;
        let tool = [folder.clone(), folder.join("dist")]
            .into_iter()
            .find(|f| f.join(PROGRAM).is_file())
            .ok_or(Error::Refused("Dosarul nu conține DUKIntegrator.jar"))?;
        let answers = quiet(run_java(&java(&tool)).arg("-version")).status();
        if !answers.is_ok_and(|status| status.success()) {
            return Err(Error::Refused(
                "DUKIntegrator are nevoie de Java, care nu este instalat",
            ));
        }
        fs::write(&self.choice, tool.to_string_lossy().as_bytes())?;
        Ok(())
    }

    /// Writes the declaration in `folder`, checks it and, when asked, makes the PDF there.
    pub(crate) fn check(
        &self,
        folder: &Path,
        name: &str,
        xml: &str,
        wish: Wish,
    ) -> Result<Verdict> {
        let tool = self.folder().ok_or(Error::Refused(
            "Un Admin pregătește întâi DUKIntegrator: Administrare, Întreținere BD, pagina General",
        ))?;
        let kind = kind(xml)?;
        if self.own() {
            self.kit.ensure(&kind)?;
        }
        let stem = stem(name)?;
        fs::create_dir_all(folder)?;
        let folder = std::path::absolute(folder)?;
        let _alone = self.kit.turn();
        let signs = matches!(wish, Wish::Signed(..));
        // A check does not cost the signature of the same declaration.
        let keeps = !signs && {
            let kept = folder.join(format!("{stem}.pdf"));
            signed_pdf(&kept) && holds(&kept, xml)
        };
        let mut endings = vec!["xml", "zip"];
        if !keeps {
            endings.push("pdf");
        }
        // Some readers hold the file that they show, and then no new one can take its place.
        for ending in &endings {
            let kept = folder.join(format!("{stem}.{ending}"));
            match fs::OpenOptions::new().append(true).open(kept) {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    return Err(in_the_way(stem, ending));
                }
                _ => {}
            }
        }
        // Two users can send the same name: each run has a folder of its own. What stands in the
        // folder can be the only copy of a declaration, so it stays until there is an answer.
        let work = Work::new(&folder)?;
        let before = |ending: &str| fs::read(folder.join(format!("{stem}.{ending}"))).ok();
        let first = ["xml", "zip"].map(before);
        let file = work.0.join(format!("{}.xml", plain_name(stem)));
        fs::write(&file, xml)?;
        let (Wish::Check(archive) | Wish::Pdf(archive) | Wish::Signed(archive, _)) = wish;
        if let Some(archive) = archive {
            if !archive.starts_with(b"PK") {
                return Err(Error::Refused("Fișierul atașat nu este o arhivă ZIP"));
            }
            fs::write(file.with_extension("zip"), archive)?;
        }
        let verdict = self.run(&tool, &kind, &file, wish)?;
        // Somebody can make the declaration anew while a PIN is waited for: that one stays.
        for (ending, first) in ["xml", "zip"].into_iter().zip(first) {
            let new = file.with_extension(ending);
            let kept = folder.join(format!("{stem}.{ending}"));
            if before(ending) != first || fs::read(&new).ok() == first {
                continue;
            }
            if new.is_file() {
                // In one step: there is no moment without a file.
                fs::rename(&new, &kept).map_err(|_| in_the_way(stem, ending))?;
            } else {
                let _ = fs::remove_file(&kept);
            }
        }
        if !keeps {
            let kept = folder.join(format!("{stem}.pdf"));
            let new = file.with_extension("pdf");
            // Only the holder of the token can make a signature again: it goes aside, where the
            // list still finds it.
            let good = signs && verdict.accepted && holds(&new, xml);
            let lost = signed_pdf(&kept) && !(good && holds(&kept, xml));
            if lost && !was_sent(&folder, &kept) {
                let aside = signing_folder(&folder)?.join(format!("{stem}.pdf"));
                fs::rename(&kept, aside).map_err(|_| in_the_way(stem, "pdf"))?;
            }
            if verdict.accepted && new.is_file() {
                fs::rename(&new, &kept).map_err(|_| in_the_way(stem, "pdf"))?;
            } else {
                // No old PDF may stand beside the new answer.
                let _ = fs::remove_file(&kept);
            }
        }
        Ok(verdict)
    }

    /// One run of the tool over a file.
    fn run(&self, tool: &Path, kind: &str, file: &Path, wish: Wish) -> Result<Verdict> {
        let (remarks, made) = (file.with_extension("txt"), file.with_extension("pdf"));
        let mut command = self.command(tool, &OFFLINE)?;
        if let Wish::Signed(..) = wish {
            if !self.own() {
                return Err(Error::Refused(
                    "Semnarea din program are nevoie de DUKIntegrator pregătit de program: Administrare, Întreținere BD, pagina General",
                ));
            }
            let settings = std::path::absolute(tool.join("config"))?;
            fs::write(settings.join(format!("{CARD}.cfg")), CARD_SETTINGS)?;
            command.arg("-c").arg(self.named(&settings));
        }
        command.arg(match wish {
            Wish::Signed(..) => "-s",
            Wish::Pdf(_) => "-p",
            Wish::Check(_) => "-v",
        });
        // `+` keeps the remarks when the file is accepted.
        let mut said = std::ffi::OsString::from("+");
        said.push(self.named(&remarks));
        command.arg(kind).arg(self.named(file)).arg(said).arg("0");
        match wish {
            Wish::Check(_) => {}
            Wish::Pdf(None) | Wish::Signed(None, _) => {
                command.arg("0").arg(self.named(&made));
            }
            Wish::Pdf(Some(_)) | Wish::Signed(Some(_), _) => {
                command
                    .arg(self.named(&file.with_extension("zip")))
                    .arg(self.named(&made));
            }
        }
        if let Wish::Signed(_, certificate) = wish {
            // Where a PIN would stand.
            command
                .arg("0")
                .arg(CARD)
                .arg(certificate.number.to_string());
        }
        let child = quiet(&mut command).spawn();
        // It ends well also when it refuses a declaration.
        if !finished(child.map_err(|_| Error::Halts("Java nu pornește".into()))?)? {
            return Err(Error::Refused(
                "DUKIntegrator s-a oprit înainte de a termina verificarea. Reluați",
            ));
        }
        let Ok(said) = fs::read(&remarks) else {
            if !self.own() && !plain(file) {
                return Err(Error::Refused(
                    "DUKIntegrator nu a dat niciun răspuns, poate din cauza diacriticelor din numele dosarului cu date. Folosiți-l pe cel pregătit de program: Administrare, Întreținere BD, pagina General",
                ));
            }
            return Err(Error::Invalid(format!(
                "DUKIntegrator nu are declarația {kind}. Actualizați-l din fereastra lui."
            )));
        };
        let made = fs::read(&made).ok();
        if let Wish::Signed(_, certificate) = wish {
            signed(&said, made.as_deref(), certificate)?;
        }
        Ok(Verdict {
            validator: validator(tool, kind),
            newer: self.own().then(|| self.kit.newer(kind)).flatten(),
            ..verdict(&said, made)
        })
    }

    /// Opens the window of the tool with the declaration, for its signature.
    pub(crate) fn sign(
        &self,
        folder: &Path,
        name: &str,
        xml: &str,
        archive: Option<&[u8]>,
    ) -> Result<PathBuf> {
        let tool = self
            .folder()
            .ok_or(Error::Refused("DUKIntegrator nu este pregătit"))?;
        let kind = kind(xml)?;
        let stem = stem(name)?;
        if self.windows.open.load(Ordering::Relaxed) >= MOST_WINDOWS {
            return Err(Error::Refused(
                "Sunt deja deschise cinci ferestre DUKIntegrator. Închideți-le și reluați",
            ));
        }
        // What is signed is what was shown: no later file with this name takes its place.
        let place = signing_folder(&std::path::absolute(folder)?)?;
        let file = place.join(format!("{}.xml", plain_name(stem)));
        fs::write(&file, xml)?;
        if let Some(archive) = archive.filter(|a| a.starts_with(b"PK")) {
            // Where the window looks for it.
            fs::write(file.with_extension("zip"), archive)?;
        }
        let mut command = self.command(&tool, &[])?;
        let last = self.windows.last.lock();
        let mut last = last.unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = *last {
            std::thread::sleep(READING.saturating_sub(at.elapsed()));
        }
        if self.own() {
            self.kit.choose_kind(&kind)?;
            let settings = std::path::absolute(tool.join("config"))?;
            // `-d`: the window does not look for new versions, the program does.
            command.arg("-c").arg(self.named(&settings)).arg("-d");
        }
        command.arg(self.named(&file));
        let mut window = quiet(&mut command)
            .spawn()
            .map_err(|_| Error::Refused("Java nu pornește"))?;
        *last = Some(Instant::now());
        self.windows.open.fetch_add(1, Ordering::Relaxed);
        let windows = self.windows.clone();
        // Somebody has to wait for it, or its record stays until this program ends.
        std::thread::spawn(move || {
            let _ = window.wait();
            windows.open.fetch_sub(1, Ordering::Relaxed);
        });
        Ok(place)
    }
}

/// Is there a copy of this file among those that were sent?
fn was_sent(folder: &Path, pdf: &Path) -> bool {
    let size = |path: &Path| fs::metadata(path).map(|data| data.len()).ok();
    let copies = fs::read_dir(folder.join(SENT)).into_iter().flatten();
    let mut copies = copies.flatten().map(|entry| entry.path());
    copies.any(|copy| {
        size(&copy) == size(pdf)
            && fs::read(copy).is_ok_and(|copy| fs::read(pdf).ok() == Some(copy))
    })
}

/// Is there a signature in it, of this content or of an older one? Neither is thrown away.
fn signed_pdf(pdf: &Path) -> bool {
    fs::read(pdf).is_ok_and(|pdf| may_hold_signature(&pdf))
}

/// Has this PDF exactly this declaration inside?
fn holds(pdf: &Path, xml: &str) -> bool {
    let inside = fs::read(pdf).ok().and_then(|pdf| inside_pdf(&pdf));
    inside.is_some_and(|(inside, _)| inside == xml.as_bytes())
}

/// Whether the tool has signed with this certificate. One that it refused is no fault of the
/// signature and comes back as a verdict.
fn signed(said: &[u8], pdf: Option<&[u8]>, certificate: &Certificate) -> Result<()> {
    let said = String::from_utf8_lossy(said);
    if let Some((_, why)) = said.split_once("Eroare semnare PDF!") {
        let why = why.trim().lines().next().unwrap_or_default().trim();
        return Err(Error::Halts(format!(
            "Declarația este bună, dar nu a putut fi semnată ({why}). Introduceți tokenul și reluați, sau semnați în fereastra DUKIntegrator"
        )));
    }
    let Some(pdf) = pdf else {
        return Ok(());
    };
    match signer(pdf) {
        Some(der) if der == certificate.der => Ok(()),
        // Never sent in the name of somebody else.
        other => {
            let who = other.and_then(|der| holder(&der)).map(|h| h.name);
            Err(Error::Halts(format!(
                "DUKIntegrator a semnat cu alt certificat ({}). Fișierul nu a fost păstrat; semnați în fereastra DUKIntegrator",
                who.as_deref().unwrap_or("necunoscut")
            )))
        }
    }
}

/// A folder for one run, which goes away with it.
struct Work(PathBuf);

const WORK: &str = ".lucru-";

impl Work {
    /// Only one run is at work, so the folders of others come from a program that was stopped.
    fn new(folder: &Path) -> Result<Work> {
        for entry in fs::read_dir(folder)?.flatten() {
            if entry.file_name().to_string_lossy().starts_with(WORK) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        let mut any = [0; 8];
        getrandom::fill(&mut any).map_err(|_| Error::Refused("Sistemul nu dă numere aleatoare"))?;
        let any: String = any.iter().map(|b| format!("{b:02x}")).collect();
        let work = folder.join(format!("{WORK}{any}"));
        fs::create_dir(&work)?;
        Ok(Work(work))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A new folder, in which the tool leaves the signed PDF beside the declaration. Those of days
/// ago in which nothing was signed go away.
fn signing_folder(folder: &Path) -> Result<PathBuf> {
    fs::create_dir_all(folder)?;
    for entry in fs::read_dir(folder)?.flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with(SIGNING);
        let changed = entry.metadata().and_then(|m| m.modified()).ok();
        let old = changed.and_then(|at| at.elapsed().ok());
        let inside = fs::read_dir(entry.path()).into_iter().flatten().flatten();
        let mut names = inside.map(|e| e.file_name().to_string_lossy().to_ascii_lowercase());
        if ours && old.is_some_and(|age| age > KEPT_UNSIGNED) && !names.any(|n| n.ends_with(".pdf"))
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    let now = chrono::Local::now().format("%Y%m%d-%H%M%S");
    for at in 1..100 {
        let place = folder.join(format!("{SIGNING}{now}-{at}"));
        match fs::create_dir(&place) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
            Ok(()) => return Ok(place),
        }
    }
    Err(Error::Refused("Dosarul pentru semnare nu a putut fi făcut"))
}

/// Could somebody at this computer see a window that the program opens?
pub(crate) fn has_screen() -> bool {
    let desk = || {
        ["DISPLAY", "WAYLAND_DISPLAY"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
    };
    !crate::service::runs() && (cfg!(any(windows, target_os = "macos")) || desk())
}

/// The version that the tool keeps beside its settings.
fn validator(tool: &Path, kind: &str) -> String {
    let kept = fs::read_to_string(tool.join("config/versiuniCurente.txt")).unwrap_or_default();
    let mut lines = kept.lines().map(|line| line.trim().split(';'));
    let version = lines.find_map(|mut line| (line.next() == Some(kind)).then(|| line.next())?);
    version.unwrap_or_default().to_owned()
}

fn verdict(said: &[u8], pdf: Option<Vec<u8>>) -> Verdict {
    let said = String::from_utf8_lossy(said).replace('\0', "");
    let said = said.trim();
    let remarks = said.strip_suffix("ok").map(str::trim_end);
    // Only remarks, without a mark at the end, come from a check that made no PDF.
    let refused = said
        .lines()
        .any(|l| l.starts_with("E:") || l.starts_with("F:"));
    let accepted = !refused && (remarks.is_some() || said.starts_with("A:"));
    Verdict {
        accepted,
        remarks: remarks.unwrap_or(said).to_owned(),
        validator: String::new(),
        newer: None,
        pdf: pdf.filter(|_| accepted),
    }
}

/// The Java of the kit, or that of the computer.
pub(crate) fn java(tool: &Path) -> PathBuf {
    let name = if cfg!(windows) { "java.exe" } else { "java" };
    if let Ok(kept) = fs::read_to_string(tool.join(JAVA_PLACE)) {
        let named = tool.join(kept.trim());
        if let Some(java) = std::path::absolute(named)
            .ok()
            .filter(|java| java.is_file())
        {
            return java;
        }
    }
    fs::read_dir(tool)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("jre"))
        .map(|entry| entry.path().join("bin").join(name))
        .find(|java| java.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Java on Linux reads the names of files in the letters of the system. A service has only the
/// plain ones, and there a folder with ș in its name would not even let Java start.
pub(crate) fn run_java(program: &Path) -> Command {
    let mut command = Command::new(program);
    if cfg!(target_os = "linux") && !utf8(|name| std::env::var(name).ok()) {
        command.env("LC_ALL", "C.UTF-8");
    }
    command
}

/// Which letters a program of Linux takes: the first of these that says something.
fn utf8(value: impl Fn(&str) -> Option<String>) -> bool {
    let mut said = ["LC_ALL", "LC_CTYPE", "LANG"].into_iter().filter_map(value);
    let said = said.find(|v| !v.is_empty()).unwrap_or_default();
    let said = said.to_ascii_lowercase();
    said.contains("utf-8") || said.contains("utf8")
}

pub(crate) fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        /// No black window for a moment.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(command, CREATE_NO_WINDOW);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}

/// Whether it ended well.
fn finished(mut child: Child) -> Result<bool> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if start.elapsed() > PATIENCE {
            let _ = child.kill();
            let _ = child.wait();
            let said = "DUKIntegrator nu a răspuns în zece minute";
            return Err(Error::Halts(said.into()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The kind that the tool knows, as D300, from the name of the schema in the file.
fn kind(xml: &str) -> Result<String> {
    // A definition could name files of this computer. Remarks are allowed.
    let defines = |part: &str| !part.starts_with("--") && !part.starts_with("[CDATA[");
    if xml.split("<!").skip(1).any(defines) {
        return Err(Error::Refused(
            "Fișierul are o definiție DOCTYPE, pe care o declarație nu o poate avea",
        ));
    }
    kind_of(xml).ok_or(Error::Refused("Fișierul nu este o declarație"))
}

/// Some readers hold the file that they show.
fn in_the_way(stem: &str, ending: &str) -> Error {
    Error::Invalid(format!(
        "Fișierul {stem}.{ending} din dosarul declarațiilor este deschis în alt program. Închideți-l și reluați"
    ))
}

/// The name of a declaration without its ending: a file of one folder, and no option of the tool.
fn stem(name: &str) -> Result<&str> {
    let stem = name.strip_suffix(".xml").unwrap_or(name);
    let inside = |c: char| !c.is_control() && !r#"<>:"/\|?*"#.contains(c);
    let ends = stem.starts_with(['.', '-', ' ']) || stem.ends_with(['.', ' ']);
    if stem.is_empty() || stem.len() > 200 || ends || !stem.chars().all(inside) {
        return Err(Error::Refused("Numele fișierului nu este bun"));
    }
    Ok(stem)
}

/// Folders where the kit usually lies.
pub(crate) fn usual_places() -> Vec<PathBuf> {
    let mut tops: Vec<PathBuf> = if cfg!(windows) {
        [
            "C:\\",
            "D:\\",
            "C:\\Program Files (x86)",
            "C:\\Program Files",
        ]
        .map(PathBuf::from)
        .into()
    } else {
        vec![PathBuf::from("/opt")]
    };
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    if let Some(home) = home.map(PathBuf::from) {
        tops.extend(["Desktop", "Downloads", "Documents"].map(|f| home.join(f)));
        tops.push(home);
    }
    let inside = |folder: &Path| -> Vec<PathBuf> {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        entries.map(|entry| entry.path()).take(500).collect()
    };
    let named = |folder: &PathBuf| {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        let name = name.to_ascii_lowercase();
        name.contains("duk") || name.contains("dist") || name.contains("declara")
    };
    let first: Vec<PathBuf> = tops
        .iter()
        .flat_map(|top| inside(top))
        .filter(named)
        .collect();
    let mut found: Vec<PathBuf> = Vec::new();
    for folder in first {
        let deeper = inside(&folder).into_iter().filter(named);
        found.extend(deeper.chain([folder]).filter(|f| f.join(PROGRAM).is_file()));
    }
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const XML: &str = r#"<declaratie300 xmlns="mfp:anaf:dgti:d300:declaratie:v12" luna="3"/>"#;

    #[test]
    fn the_answers_of_the_tool_are_understood() {
        let clean = verdict(b"ok", None);
        assert!(clean.accepted && clean.remarks.is_empty());
        let remarks = verdict(
            b"A: asigurat (1)\n mod de calcul\nok",
            Some(b"%PDF".to_vec()),
        );
        assert!(remarks.accepted && remarks.pdf.is_some());
        assert_eq!(remarks.remarks, "A: asigurat (1)\n mod de calcul");
        for refused in [
            "E: suma de control eronata",
            "F: structura",
            "A: unu\nE: doi",
            "",
        ] {
            let refused = verdict(refused.as_bytes(), Some(b"%PDF".to_vec()));
            assert!(!refused.accepted && refused.pdf.is_none(), "{refused:?}");
        }
    }

    #[test]
    fn java_gets_all_letters_where_the_system_has_only_the_plain_ones() {
        let of = |all: &str, lang: &str| {
            let (all, lang) = (all.to_owned(), lang.to_owned());
            utf8(move |name| match name {
                "LC_ALL" => Some(all.clone()),
                "LANG" => Some(lang.clone()),
                _ => None,
            })
        };
        assert!(of("", "ro_RO.UTF-8") && of("en_US.utf8", "C"));
        assert!(!of("", "") && !of("", "C") && !of("C", "ro_RO.UTF-8"));
        assert!(!utf8(|_| None));
    }

    #[test]
    fn only_declarations_with_plain_names_reach_the_tool() {
        assert_eq!(kind(XML).unwrap(), "D300");
        assert_eq!(kind(&XML.replace("d300", "d406t")).unwrap(), "D406T");
        let single = XML.replace("d300", "declaratie_unica");
        assert_eq!(kind(&single).unwrap(), "D112");
        let remarked = format!("<!-- facut de alt program --><![CDATA[x]]>{XML}");
        assert_eq!(kind(&remarked).unwrap(), "D300");
        let named = format!(r#"<!DOCTYPE a [<!ENTITY x SYSTEM "file:///etc/passwd">]>{XML}"#);
        for wrong in ["", "<Invoice/>", named.as_str(), "mfp:anaf:dgti:-c x:"] {
            assert!(kind(wrong).is_err(), "{wrong}");
        }
        for wrong in [
            "../d300.xml",
            "a/b.xml",
            "a\\b.xml",
            "C:d300.xml",
            ".xml",
            "...xml",
            "-v x.xml",
            "d300 .xml",
        ] {
            assert!(stem(wrong).is_err(), "{wrong}");
        }
        assert_eq!(stem("Decont martie (2).xml").unwrap(), "Decont martie (2)");
        assert_eq!(stem("d300-2026-03.xml").unwrap(), "d300-2026-03");
    }

    /// A stand-in for Java writes what the tool would.
    #[cfg(unix)]
    #[test]
    fn a_declaration_is_checked_and_becomes_a_pdf() {
        use std::os::unix::fs::PermissionsExt;
        let data = tempfile::tempdir().unwrap();
        let tool = AnafTool::open(data.path());
        let work = data.path().join("0001/declaratii");
        assert!(tool.folder().is_none());
        assert!(
            tool.check(&work, "d300.xml", XML, Wish::Check(None))
                .is_err()
        );
        assert!(tool.choose(&data.path().to_string_lossy()).is_err());

        let dist = data.path().join("kit/dist");
        fs::create_dir_all(dist.join("jre8/bin")).unwrap();
        fs::write(dist.join(PROGRAM), "").unwrap();
        let java = dist.join("jre8/bin/java");
        let script = r#"#!/bin/sh
[ "$1" = "-version" ] && exit 0
while [ "$1" != "-jar" ]; do shift; done
shift 2
[ "$2" = "D300" ] || exit 0
said="${4#+}"
if grep -q 'luna="13"' "$3"; then printf 'E: luna' > "$said"; exit 0; fi
[ "$1" = "-p" ] && cp "$3" "$7"
printf 'A: atentie\nok' > "$said"
"#;
        fs::write(&java, script).unwrap();
        fs::set_permissions(&java, fs::Permissions::from_mode(0o755)).unwrap();
        tool.choose(&data.path().join("kit").to_string_lossy())
            .unwrap();
        assert_eq!(tool.folder().unwrap(), dist);

        let checked = tool
            .check(&work, "d300.xml", XML, Wish::Check(None))
            .unwrap();
        assert!(checked.accepted && checked.pdf.is_none());
        assert_eq!(checked.remarks, "A: atentie");
        let made = tool.check(&work, "d300.xml", XML, Wish::Pdf(None)).unwrap();
        assert_eq!(made.pdf.unwrap(), XML.as_bytes());
        assert!(work.join("d300.pdf").is_file(), "a copy is kept");
        let wish = Wish::Pdf(Some(b"PK\x03\x04"));
        let made = tool.check(&work, "d300.xml", XML, wish).unwrap();
        assert!(made.pdf.is_some() && work.join("d300.zip").is_file());
        let wish = Wish::Pdf(Some(b"nu"));
        assert!(tool.check(&work, "d300.xml", XML, wish).is_err());
        let wrong = XML.replace(r#"luna="3""#, r#"luna="13""#);
        let refused = tool
            .check(&work, "d300.xml", &wrong, Wish::Pdf(None))
            .unwrap();
        assert!(!refused.accepted && refused.pdf.is_none());
        assert!(!work.join("d300.pdf").exists(), "the PDF of before is gone");
        // As when a reader on Windows holds it.
        fs::create_dir(work.join("d300.pdf")).unwrap();
        let held = tool.check(&work, "d300.xml", XML, Wish::Check(None));
        assert!(held.unwrap_err().to_string().contains("d300.pdf"));
        fs::remove_dir(work.join("d300.pdf")).unwrap();
        let unknown = tool.check(
            &work,
            "d107.xml",
            &XML.replace("d300", "d107"),
            Wish::Check(None),
        );
        assert!(unknown.unwrap_err().to_string().contains("D107"));

        tool.choose("").unwrap();
        assert!(tool.folder().is_none());
    }

    /// The way of a declaration with the tool that the program has made ready, in a folder with a
    /// name that Java does not read everywhere.
    #[cfg(unix)]
    #[test]
    fn the_tool_of_the_program_checks_and_opens_with_the_declaration_chosen() {
        use crate::anaf_kit::stand_in::{Makers, wait};
        let top = tempfile::tempdir().unwrap();
        let data = top.path().join("Ștefan Țone");
        fs::create_dir(&data).unwrap();
        let (makers, release) = Makers::new();
        let tool = AnafTool::with(&data, Kit::with(&data, makers, Some(release)));
        assert!(tool.folder().is_none() && !tool.own());
        tool.prepare(Some("D112".to_owned()));
        assert_eq!(wait(&tool.kit).error, "");
        assert!(tool.own());

        let work = data.join("0001/declaratii");
        let single = XML.replace("d300", "declaratie_unica");
        let made = tool
            .check(&work, "d112.xml", &single, Wish::Pdf(None))
            .unwrap();
        assert!(made.accepted && made.pdf.is_some());
        assert_eq!(made.validator, "J1");
        let wrong = XML.replace(r#"luna="3""#, r#"luna="13""#);
        let refused = tool
            .check(&work, "d300.xml", &wrong, Wish::Check(None))
            .unwrap();
        assert!(!refused.accepted && refused.remarks == "E: luna");

        let zip = Some(b"PK\x03\x04".as_slice());
        let place = tool.sign(&work, "d300.xml", XML, zip).unwrap();
        let place = place.file_name().unwrap().to_str().unwrap().to_owned();
        assert!(place.starts_with(SIGNING));
        let log = tool.kit.dist().join("window.log");
        let said = (0..250).find_map(|_| {
            std::thread::sleep(Duration::from_millis(20));
            fs::read_to_string(&log)
                .ok()
                .filter(|t| t.contains("tipDeclaratie"))
        });
        let said = said.unwrap();
        let lines: Vec<&str> = said.lines().map(str::trim).collect();
        assert!(lines[0].ends_with("Ștefan Țone/programe/dukintegrator"));
        assert_eq!(
            lines[1..],
            [
                "-c",
                "../../programe/dukintegrator/dist/config",
                "-d",
                &format!("../../0001/declaratii/{place}/d300.xml"),
                "tipDeclaratie=D300"
            ]
        );
        assert!(work.join(&place).join("d300.zip").is_file());

        // The folder of the data can move.
        let moved = top.path().join("mutat");
        fs::rename(&data, &moved).unwrap();
        let tool = AnafTool::open(&moved);
        assert!(tool.own());
        tool.choose("").unwrap();
        assert!(tool.folder().is_none() && !moved.join("programe/dukintegrator").exists());
    }

    /// A Java that follows a script, beside a kit of the user.
    #[cfg(unix)]
    fn with_script(data: &Path, script: &str) -> AnafTool {
        use std::os::unix::fs::PermissionsExt;
        let bin = data.join("kit/jre8/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(data.join("kit").join(PROGRAM), "").unwrap();
        fs::write(bin.join("java"), script).unwrap();
        fs::set_permissions(bin.join("java"), fs::Permissions::from_mode(0o755)).unwrap();
        let tool = AnafTool::open(data);
        tool.choose(&data.join("kit").to_string_lossy()).unwrap();
        tool
    }

    #[cfg(unix)]
    #[test]
    fn two_users_with_the_same_name_get_each_their_own_answer() {
        let data = tempfile::tempdir().unwrap();
        let script = r#"#!/bin/sh
[ "$1" = "-version" ] && exit 0
while [ "$1" != "-jar" ]; do shift; done
shift 2
sleep 0.3
if grep -q 'luna="13"' "$3"; then printf 'E: luna' > "${4#+}"; exit 0; fi
cp "$3" "$7"
printf 'ok' > "${4#+}"
"#;
        let tool = with_script(data.path(), script);
        let work = data.path().join("0001/declaratii");
        // The program was stopped in the middle of a check.
        fs::create_dir_all(work.join(".lucru-vechi")).unwrap();
        fs::write(work.join(".lucru-vechi/d112.xml"), XML).unwrap();
        let ask = |xml: String| {
            let (tool, work) = (tool.clone(), work.clone());
            std::thread::spawn(move || tool.check(&work, "d300.xml", &xml, Wish::Pdf(None)))
        };
        let first = ask(XML.to_owned());
        std::thread::sleep(Duration::from_millis(100));
        let wrong = ask(XML.replace(r#"luna="3""#, r#"luna="13""#));
        std::thread::sleep(Duration::from_millis(50));
        let good = ask(XML.replace(r#"luna="3""#, r#"luna="4""#));
        assert!(first.join().unwrap().unwrap().accepted);
        let wrong = wrong.join().unwrap().unwrap();
        assert!(!wrong.accepted && wrong.pdf.is_none(), "{}", wrong.remarks);
        let good = String::from_utf8(good.join().unwrap().unwrap().pdf.unwrap()).unwrap();
        assert!(good.contains(r#"luna="4""#));
        let left = fs::read_dir(&work).unwrap().flatten();
        let left: Vec<_> = left.map(|e| e.file_name()).collect();
        assert!(!left.iter().any(|n| n.to_string_lossy().starts_with('.')));
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_that_breaks_down_accepts_nothing() {
        let data = tempfile::tempdir().unwrap();
        let script = r#"#!/bin/sh
[ "$1" = "-version" ] && exit 0
while [ "$1" != "-jar" ]; do shift; done
shift 2
printf 'A: atentie' > "${4#+}"
exit 1
"#;
        let tool = with_script(data.path(), script);
        let work = data.path().join("0001/declaratii");
        let error = tool
            .check(&work, "d300.xml", XML, Wish::Check(None))
            .unwrap_err();
        assert!(error.to_string().contains("s-a oprit"), "{error}");
    }

    #[test]
    fn folders_in_which_nothing_was_signed_go_away_after_days() {
        let data = tempfile::tempdir().unwrap();
        let (signed, unsigned) = (
            data.path().join("semnare-20260101-101010-1"),
            data.path().join("semnare-20260101-101011-1"),
        );
        let old = std::time::SystemTime::now() - 2 * KEPT_UNSIGNED;
        for (folder, file) in [(&signed, "d300-semnat.PDF"), (&unsigned, "d300.xml")] {
            fs::create_dir(folder).unwrap();
            fs::write(folder.join(file), "").unwrap();
        }
        #[cfg(unix)]
        for folder in [&signed, &unsigned] {
            fs::File::open(folder).unwrap().set_modified(old).unwrap();
        }
        let new = signing_folder(data.path()).unwrap();
        let next = signing_folder(data.path()).unwrap();
        assert!(new != next && new.is_dir() && signed.is_dir());
        #[cfg(unix)]
        assert!(!unsigned.exists());
        let _ = old;
    }
}
