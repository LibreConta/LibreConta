//! DUKIntegrator made ready by the program, with a Java for it. Nothing of them is shipped: the
//! files of the tool come from ANAF, by the list that the tool renews itself with, and Java from
//! its makers, held against a fixed sum.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use libreconta_core::tool_list::{Checker, KINDS, LIST_URL, PROGRAM, ToolFile, ToolList};
use libreconta_core::{Error, Result};
use ring::digest::{Context, SHA256};
use serde::Serialize;

use crate::anaf_tool::{JAVA_PLACE, java, quiet, run_java};

/// In the folder of the data.
pub(crate) const FOLDER: &str = "programe/dukintegrator";
const LIST: &str = "versiuni.xml";
/// The versions that are there. The window of the tool shows only the declarations named in it.
const VERSIONS: &str = "config/versiuniCurente.txt";
const SETTINGS: &str = "config/config.properties";
/// How old the list of ANAF may be when a declaration is checked.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// After a try without an answer the next one waits, so that work without network stays quick.
const PAUSE: Duration = Duration::from_secs(10 * 60);
const MEGABYTE: u64 = 1024 * 1024;
const OF_LIST: Limit = Limit {
    patience: Duration::from_secs(20),
    bytes: 2 * MEGABYTE,
    moves: false,
};
/// The server of ANAF can be slow.
const OF_TOOL: Limit = Limit {
    patience: Duration::from_secs(30 * 60),
    bytes: 60 * MEGABYTE,
    moves: false,
};
/// An editable form; its sum is known.
pub(crate) const OF_FORM: Limit = Limit {
    patience: Duration::from_secs(3 * 60),
    bytes: 5 * MEGABYTE,
    moves: false,
};
/// GitHub sends on to its store; the sum of the file is known.
const OF_JAVA: Limit = Limit {
    patience: Duration::from_secs(30 * 60),
    bytes: 200 * MEGABYTE,
    moves: true,
};

/// Where the files come from. The tests have a stand-in.
pub(crate) trait Source: Send + Sync {
    /// Writes what stands at the address, and tells how much of how much is there.
    fn fetch(
        &self,
        url: &str,
        limit: Limit,
        into: &mut dyn Write,
        told: &mut dyn FnMut(u64, u64),
    ) -> Result<()>;
}

/// How long a file may take, how large it may be, and whether its server may send on to another.
#[cfg_attr(test, allow(dead_code))]
#[derive(Clone, Copy)]
pub(crate) struct Limit {
    patience: Duration,
    bytes: u64,
    moves: bool,
}

/// A release of Java 8, the last one with which ANAF's tool signs as its makers meant.
#[derive(Clone, Copy)]
pub(crate) struct Release {
    name: &'static str,
    url: &'static str,
    sum: &'static str,
}

/// Eclipse Temurin, free under GPL 2 with the Classpath exception. For Macs with a processor of
/// Apple there is no Java 8 from these makers.
const JAVA: Option<Release> = if cfg!(all(windows, target_arch = "x86_64")) {
    Some(Release {
        name: "jre-8u514",
        url: "https://github.com/adoptium/temurin8-binaries/releases/download/jdk8u514-b01/OpenJDK8U-jre_x64_windows_hotspot_8u514b01.zip",
        sum: "24c1162da5716dc261a57544a9a97ab302f5b3bd425ebea68769a39a29af3efe",
    })
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some(Release {
        name: "jre-8u514",
        url: "https://github.com/adoptium/temurin8-binaries/releases/download/jdk8u514-b01/OpenJDK8U-jre_x64_linux_hotspot_8u514b01.tar.gz",
        sum: "b3e38dc60261a548fe83d297bf6faf7880f1b84f7d48e5741f3c6f3c3021cd4d",
    })
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    Some(Release {
        name: "jre-8u514",
        url: "https://github.com/adoptium/temurin8-binaries/releases/download/jdk8u514-b01/OpenJDK8U-jre_aarch64_linux_hotspot_8u514b01.tar.gz",
        sum: "5669548cd06075421e2c1f8c9e9430f4f5c25179f1a72ed3bb25358f8070ad74",
    })
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    Some(Release {
        name: "jre-8u514",
        url: "https://github.com/adoptium/temurin8-binaries/releases/download/jdk8u514-b01/OpenJDK8U-jre_x64_mac_hotspot_8u514b01.tar.gz",
        sum: "5690d86985a82616ce20befdf9d8d920460acca63e2eeacd37b5fff0b8b2c734",
    })
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some(Release {
        name: "jre-17.0.21.1",
        url: "https://github.com/adoptium/temurin17-binaries/releases/download/jdk-17.0.21.1%2B2/OpenJDK17U-jre_aarch64_mac_hotspot_17.0.21.1_2.tar.gz",
        sum: "398046289ca1acef2d3800d74c55a31f08b2fee32a17ee7c1c4e4ad7489f8311",
    })
} else {
    None
};

/// How far the work is, for the page.
#[derive(Clone, Default, Serialize)]
pub(crate) struct Progress {
    pub(crate) running: bool,
    /// What comes now, and how many bytes of how many.
    what: String,
    done: u64,
    whole: u64,
    pub(crate) error: String,
    /// The declarations that did not come in this round.
    late: Vec<String>,
}

#[derive(Default)]
struct Versions {
    tool: String,
    /// The validator and the maker of the PDF of each declaration.
    kinds: BTreeMap<String, (String, String)>,
}

impl Versions {
    /// As the window of the tool reads it.
    fn text(&self) -> String {
        let mut text = format!("{}\r\n", self.tool);
        for (kind, (validator, pdf)) in &self.kinds {
            text.push_str(&format!("{kind};{validator};{pdf}\r\n"));
        }
        text
    }
}

#[derive(Clone)]
pub(crate) struct Kit(Arc<Inner>);

struct Inner {
    folder: PathBuf,
    source: Arc<dyn Source>,
    java: Option<Release>,
    progress: Mutex<Progress>,
    /// One declaration at a time changes. Those that somebody waits for go before the others.
    work: Mutex<()>,
    waiting: AtomicUsize,
    /// The tool runs, one at a time for its memory. Its files do not change meanwhile.
    running: Mutex<()>,
    /// The last time when ANAF gave no answer, and when a renewal did not come.
    silent: Mutex<Option<Instant>>,
    failed: Mutex<Option<Instant>>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Kit {
    pub(crate) fn open(data: &Path) -> Kit {
        Kit::with(data, network(), JAVA)
    }

    pub(crate) fn with(data: &Path, source: Arc<dyn Source>, java: Option<Release>) -> Kit {
        Kit(Arc::new(Inner {
            folder: data.join(FOLDER),
            source,
            java,
            progress: Mutex::default(),
            work: Mutex::default(),
            waiting: AtomicUsize::new(0),
            running: Mutex::default(),
            silent: Mutex::default(),
            failed: Mutex::default(),
        }))
    }

    /// The program runs the tool from here, and names the files of the data from here.
    pub(crate) fn folder(&self) -> &Path {
        &self.0.folder
    }

    pub(crate) fn dist(&self) -> PathBuf {
        self.0.folder.join("dist")
    }

    pub(crate) fn progress(&self) -> Progress {
        lock(&self.0.progress).clone()
    }

    /// Held while the tool looks at a declaration.
    pub(crate) fn turn(&self) -> MutexGuard<'_, ()> {
        lock(&self.0.running)
    }

    /// Takes the work, unless somebody has it.
    fn begin(&self) -> bool {
        let mut progress = lock(&self.0.progress);
        if progress.running {
            return false;
        }
        *progress = Progress {
            running: true,
            ..Progress::default()
        };
        true
    }

    fn says(&self, what: &str, done: u64, whole: u64) {
        let mut progress = lock(&self.0.progress);
        if progress.running {
            what.clone_into(&mut progress.what);
            (progress.done, progress.whole) = (done, whole);
        }
    }

    /// Starts the work and does not wait for it. `ready` is called as soon as the tool can be
    /// used; the other declarations come after `first`.
    pub(crate) fn prepare(
        &self,
        first: Option<String>,
        ready: impl FnOnce() -> Result<()> + Send + 'static,
    ) {
        if !self.begin() {
            return;
        }
        let kit = self.clone();
        std::thread::spawn(move || {
            let end = Ending(&kit);
            if let Err(error) = kit.install(first.as_deref(), ready) {
                lock(&kit.0.progress).error = error.to_string();
            }
            drop(end);
        });
    }

    fn install(&self, first: Option<&str>, ready: impl FnOnce() -> Result<()>) -> Result<()> {
        fs::create_dir_all(self.dist().join("lib"))?;
        fs::create_dir_all(self.dist().join("config"))?;
        self.says("lista fișierelor de la ANAF", 0, 0);
        let before = self.list().ok().map(|list| list.version);
        let list = self.look()?;
        {
            let _one = lock(&self.0.work);
            if self.versions().tool.is_empty() && before.is_some_and(|b| b != list.version) {
                // What an earlier try has left belongs to another version.
                fs::remove_dir_all(self.dist().join("lib"))?;
                fs::create_dir_all(self.dist().join("lib"))?;
                let _ = fs::remove_file(self.dist().join(PROGRAM));
            }
            self.base(&list)?;
        }
        self.java()?;
        let mut order: Vec<&str> = KINDS.to_vec();
        order.sort_by_key(|kind| Some(*kind) != first);
        let mut ready = Some(ready);
        let mut why = None;
        for kind in order {
            let Some(checker) = list.kinds.get(kind) else {
                continue;
            };
            let came = {
                while self.0.waiting.load(Ordering::Relaxed) > 0 {
                    std::thread::sleep(Duration::from_millis(20));
                }
                let _one = lock(&self.0.work);
                self.checker(kind, checker)
            };
            match came {
                Err(error) => {
                    lock(&self.0.progress).late.push(kind.to_owned());
                    why.get_or_insert(error);
                }
                Ok(()) => {
                    if let Some(ready) = ready.take() {
                        ready()?;
                    }
                }
            }
        }
        match (why, ready) {
            (None, _) => Ok(()),
            // Not one has come.
            (Some(error), Some(_)) => Err(error),
            (Some(error), None) => Err(Error::Invalid(format!(
                "Nu au venit încă de la ANAF: {}. Vin singure la prima folosire. {error}",
                self.progress().late.join(", ")
            ))),
        }
    }

    /// Before a declaration is checked: its files, and once a day those that ANAF has renewed.
    /// Without an answer from ANAF the files that are there stay in use.
    pub(crate) fn ensure(&self, kind: &str) -> Result<()> {
        let there = self.versions().kinds.contains_key(kind);
        let asked = lock(&self.0.silent).is_some_and(|at| at.elapsed() < PAUSE);
        let list = if self.age().is_some_and(|age| age < DAY) || there && asked {
            self.list()
        } else {
            self.look().or_else(|_| self.list())
        };
        let list = match list {
            Ok(list) => list,
            Err(_) if there => return Ok(()),
            Err(error) => return Err(error),
        };
        let is = self.versions();
        let wanted = list.kinds.get(kind).map(|c| (&c.validator, &c.pdf));
        let had = is.kinds.get(kind).map(|(validator, pdf)| (validator, pdf));
        if is.tool == list.version && wanted.is_some() && wanted == had {
            // The files of other declarations can still be on their way.
            return Ok(());
        }
        let tried = lock(&self.0.failed).is_some_and(|at| at.elapsed() < PAUSE);
        if there && tried {
            return Ok(());
        }
        self.0.waiting.fetch_add(1, Ordering::Relaxed);
        let _one = lock(&self.0.work);
        self.0.waiting.fetch_sub(1, Ordering::Relaxed);
        let base = self.base(&list);
        let came = match list.kinds.get(kind) {
            Some(checker) => self.checker(kind, checker),
            None => Err(Error::Invalid(format!(
                "ANAF nu are declarația {kind} în lista fișierelor DUKIntegrator"
            ))),
        };
        let whole = base.and(came);
        *lock(&self.0.failed) = whole.is_err().then(Instant::now);
        // What is there still works when the new one does not come. On Windows, for example, a
        // file of an open window of the tool cannot be replaced.
        if there { Ok(()) } else { whole }
    }

    /// The validator of a declaration, as `J12.0.1`.
    pub(crate) fn kinds(&self) -> BTreeMap<String, String> {
        let kinds = self.versions().kinds;
        kinds.into_iter().map(|(kind, (j, _))| (kind, j)).collect()
    }

    /// A newer validator that ANAF has and that did not come.
    pub(crate) fn newer(&self, kind: &str) -> Option<String> {
        let wanted = self.list().ok()?.kinds.remove(kind)?.validator;
        (self.kinds().get(kind) != Some(&wanted)).then_some(wanted)
    }

    /// When the list of ANAF was last read.
    pub(crate) fn looked(&self) -> Option<String> {
        let at = fs::metadata(self.0.folder.join(LIST))
            .ok()?
            .modified()
            .ok()?;
        let at: chrono::DateTime<chrono::Local> = at.into();
        Some(at.format("%d.%m.%Y").to_string())
    }

    fn age(&self) -> Option<Duration> {
        let at = fs::metadata(self.0.folder.join(LIST))
            .ok()?
            .modified()
            .ok()?;
        at.elapsed().ok()
    }

    fn list(&self) -> Result<ToolList> {
        ToolList::read(&fs::read(self.0.folder.join(LIST))?)
    }

    /// Asks ANAF for its list, and keeps a good one.
    fn look(&self) -> Result<ToolList> {
        let mut said = Vec::new();
        let asked = self
            .0
            .source
            .fetch(LIST_URL, OF_LIST, &mut said, &mut |_, _| {})
            .and_then(|()| ToolList::read(&said));
        *lock(&self.0.silent) = asked.is_err().then(Instant::now);
        let list = asked?;
        fs::create_dir_all(&self.0.folder)?;
        fs::write(self.0.folder.join(LIST), said)?;
        Ok(list)
    }

    fn versions(&self) -> Versions {
        let place = self.dist().join(VERSIONS);
        // The one of before, while the new one takes its place.
        let kept = fs::read_to_string(&place)
            .or_else(|_| fs::read_to_string(beside(&place, OLD)))
            .unwrap_or_default();
        let mut lines = kept.lines().map(str::trim);
        let mut versions = Versions {
            tool: lines.next().unwrap_or_default().to_owned(),
            ..Versions::default()
        };
        for line in lines {
            if let [kind, validator, pdf] = line.split(';').collect::<Vec<_>>()[..] {
                let parts = (validator.to_owned(), pdf.to_owned());
                versions.kinds.insert(kind.to_owned(), parts);
            }
        }
        versions
    }

    fn base(&self, list: &ToolList) -> Result<()> {
        let mut versions = self.versions();
        let first = versions.tool.is_empty();
        let renewed = versions.tool != list.version;
        versions.tool.clone_from(&list.version);
        let versions = renewed.then_some(&versions);
        let is_there = |file: &&ToolFile| self.dist().join(&file.place).is_file();
        if first {
            // Nothing works yet, so what has come stays for the next try.
            for file in list.base.iter().filter(|file| !is_there(file)) {
                self.bring(&[file], None)?;
            }
            return self.bring(&[], versions);
        }
        // Somebody may have changed the settings for his token.
        let old = |file: &&ToolFile| file.place.starts_with("config/") || !renewed;
        let wanted = |file: &&ToolFile| !(old(file) && is_there(file));
        self.bring(
            &list.base.iter().filter(wanted).collect::<Vec<_>>(),
            versions,
        )
    }

    fn checker(&self, kind: &str, checker: &Checker) -> Result<()> {
        let mut versions = self.versions();
        let wanted = (checker.validator.clone(), checker.pdf.clone());
        let whole = checker
            .files
            .iter()
            .all(|f| self.dist().join(&f.place).is_file());
        if whole && versions.kinds.get(kind) == Some(&wanted) {
            return Ok(());
        }
        versions.kinds.insert(kind.to_owned(), wanted);
        self.bring(&checker.files.iter().collect::<Vec<_>>(), Some(&versions))
    }

    /// Files that belong together, with the note of their versions: all of them take their
    /// places, or none.
    fn bring(&self, files: &[&ToolFile], versions: Option<&Versions>) -> Result<()> {
        let note = versions.map(|_| VERSIONS);
        let names = files.iter().map(|f| f.place.as_str()).chain(note);
        let places: Vec<PathBuf> = names.map(|name| self.dist().join(name)).collect();
        let came = files.iter().zip(&places).try_for_each(|(file, place)| {
            let name = file.place.rsplit('/').next().unwrap_or_default();
            let what = format!("{name}, de la ANAF");
            self.download(&file.url, &beside(place, NEW), &what, OF_TOOL, None)
        });
        let done = came.and_then(|()| {
            if let Some(versions) = versions {
                let note = self.dist().join(VERSIONS);
                fs::write(beside(&note, NEW), versions.text())?;
            }
            // Not in the middle of a check.
            let _still = self.turn();
            swap(&places)
        });
        if done.is_err() {
            for place in &places {
                let _ = fs::remove_file(beside(place, NEW));
            }
        }
        done
    }

    /// Leaves nothing behind when the file is not the right one.
    fn download(
        &self,
        url: &str,
        place: &Path,
        what: &str,
        limit: Limit,
        sum: Option<&str>,
    ) -> Result<()> {
        let done = (|| {
            self.says(what, 0, 0);
            let mut file = Summed {
                file: File::create(place)?,
                sum: Context::new(&SHA256),
                head: Vec::new(),
            };
            let told = &mut |done, whole| self.says(what, done, whole);
            self.0.source.fetch(url, limit, &mut file, told)?;
            file.file.sync_all()?;
            let is: String = file
                .sum
                .finish()
                .as_ref()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            let good = match sum {
                Some(sum) => sum == is,
                None if url.ends_with(".jar") => file.head.starts_with(b"PK"),
                // The settings are plain text; a page with an error is not.
                None => file.head.first().is_some_and(|c| *c != b'<'),
            };
            good.then_some(()).ok_or_else(|| {
                Error::Invalid(format!("Fișierul descărcat nu este cel așteptat: {what}"))
            })
        })();
        if done.is_err() {
            let _ = fs::remove_file(place);
        }
        done
    }

    /// Unpacks Java for the tool alone; that of the computer stays as it is.
    fn java(&self) -> Result<()> {
        let of_computer = || match runs(&java(&self.dist())) {
            true => Ok(()),
            false => Err(Error::Refused(
                "Java nu pornește pe acest calculator. Instalați Java 8 și reluați",
            )),
        };
        let Some(release) = self.0.java else {
            return of_computer();
        };
        let kept = fs::read_to_string(self.dist().join(JAVA_PLACE)).unwrap_or_default();
        if kept.contains(release.name) && runs(&java(&self.dist())) {
            return Ok(());
        }
        let archive = self.0.folder.join("java.arhiva");
        let what = "Java, de la Eclipse Temurin";
        self.download(release.url, &archive, what, OF_JAVA, Some(release.sum))?;
        self.says("se dezarhivează Java", 0, 0);
        let _still = self.turn();
        let before = self.java_folder();
        let unpacked = java_home(&self.dist(), release.name, &archive);
        let _ = fs::remove_file(&archive);
        let place = unpacked?;
        let program = java_in(&place, 5).ok_or(Error::Refused("Arhiva Java nu este bună"))?;
        if let Some(before) = before.filter(|folder| *folder != place) {
            let _ = fs::remove_dir_all(before);
        }
        // Named from the tool, so that the folder of the data can move.
        let dist = std::path::absolute(self.dist())?;
        let named = program.strip_prefix(dist).unwrap_or(&program);
        write_whole(
            &self.dist().join(JAVA_PLACE),
            named.to_string_lossy().as_bytes(),
        )?;
        if !runs(&program) {
            // A system without the usual C library may have a Java of its own.
            self.forget_java();
            return of_computer();
        }
        Ok(())
    }

    /// The folder of the Java that the program has unpacked.
    fn java_folder(&self) -> Option<PathBuf> {
        let kept = fs::read_to_string(self.dist().join(JAVA_PLACE)).ok()?;
        let program = std::path::absolute(self.dist().join(kept.trim())).ok()?;
        let of_ours = |folder: &&Path| {
            let name = folder.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with(OWN) || name.starts_with(COMMON)
        };
        program.ancestors().find(of_ours).map(Path::to_owned)
    }

    fn forget_java(&self) {
        if let Some(folder) = self.java_folder() {
            let _ = fs::remove_dir_all(folder);
        }
        let _ = fs::remove_file(self.dist().join(JAVA_PLACE));
    }

    /// Takes the tool away from the disk.
    pub(crate) fn remove(&self) -> Result<()> {
        if !self.begin() {
            return Err(Error::Refused("DUKIntegrator se pregătește chiar acum"));
        }
        let _end = Ending(self);
        let _one = lock(&self.0.work);
        let _still = self.turn();
        self.forget_java();
        match fs::remove_dir_all(&self.0.folder) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// The window of the tool opens with this declaration chosen. The rest of the settings stay
    /// as they are, to the byte: a path to the driver of a token can have any letters.
    pub(crate) fn choose_kind(&self, kind: &str) -> Result<()> {
        const NAME: &[u8] = b"tipDeclaratie=";
        let place = self.dist().join(SETTINGS);
        let old = fs::read(&place)?;
        let mut text = Vec::with_capacity(old.len() + 32);
        for line in old.split_inclusive(|byte| *byte == b'\n') {
            if !line.starts_with(NAME) {
                text.extend(line);
            }
        }
        if !text.ends_with(b"\n") && !text.is_empty() {
            text.extend(b"\r\n");
        }
        text.extend(NAME);
        text.extend(kind.bytes());
        text.extend(b"\r\n");
        write_whole(&place, &text)
    }
}

/// The work is over also when it ended badly.
struct Ending<'a>(&'a Kit);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        lock(&self.0.0.progress).running = false;
    }
}

struct Summed {
    file: File,
    sum: Context,
    head: Vec<u8>,
}

impl Write for Summed {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let count = self.file.write(bytes)?;
        self.sum.update(&bytes[..count]);
        let missing = 4_usize.saturating_sub(self.head.len()).min(count);
        self.head.extend(&bytes[..missing]);
        Ok(count)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

const NEW: &str = "nou";
const OLD: &str = "vechi";

/// `D300Pdf.jar.nou` beside `D300Pdf.jar`.
fn beside(place: &Path, what: &str) -> PathBuf {
    let mut name = place.file_name().unwrap_or_default().to_owned();
    name.push(".");
    name.push(what);
    place.with_file_name(name)
}

fn write_whole(place: &Path, bytes: &[u8]) -> Result<()> {
    let part = beside(place, NEW);
    fs::write(&part, bytes)?;
    fs::rename(&part, place)?;
    Ok(())
}

/// Puts the new files in their places. When one of them cannot take its place, the old ones are
/// all back.
fn swap(places: &[PathBuf]) -> Result<()> {
    let one = |place: &PathBuf| -> std::io::Result<()> {
        let old = beside(place, OLD);
        if place.exists() {
            fs::rename(place, &old)?;
        }
        fs::rename(beside(place, NEW), place).inspect_err(|_| {
            let _ = fs::rename(&old, place);
        })
    };
    for (at, place) in places.iter().enumerate() {
        if let Err(error) = one(place) {
            for done in &places[..at] {
                let _ = fs::remove_file(done);
                let _ = fs::rename(beside(done, OLD), done);
            }
            return Err(error.into());
        }
    }
    for place in places {
        let _ = fs::remove_file(beside(place, OLD));
    }
    Ok(())
}

fn runs(java: &Path) -> bool {
    let answer = quiet(run_java(java).arg("-version")).status();
    answer.is_ok_and(|status| status.success())
}

const OWN: &str = "jre-";
const COMMON: &str = "LibreConta-jre-";

/// Unpacks Java and gives its folder. On Windows Java does not start from a folder whose name has
/// letters that the old code page of the system lacks, as ș: then it stands beside the folders of
/// other programs, where only its owner can change it.
fn java_home(dist: &Path, name: &str, archive: &Path) -> Result<PathBuf> {
    let own = std::path::absolute(dist.join(name))?;
    let common = std::env::var_os("ProgramData").filter(|_| cfg!(windows) && !plain(&own));
    let Some(common) = common.map(PathBuf::from) else {
        let _ = fs::remove_dir_all(&own);
        fs::create_dir_all(&own)?;
        unpack(archive, &own)?;
        return Ok(own);
    };
    let mut any = [0; 8];
    getrandom::fill(&mut any).map_err(|_| Error::Refused("Sistemul nu dă numere aleatoare"))?;
    let any: String = any.iter().map(|b| format!("{b:02x}")).collect();
    let version = name.strip_prefix(OWN).unwrap_or(name);
    // It is filled where only this user can write, and moves with its rights when it is whole:
    // everybody may write in a new folder of the common place, or make a link of it, and the
    // folder for temporary files can be one of all users.
    let private = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let private = private.unwrap_or_else(std::env::temp_dir);
    fs::create_dir_all(&private)?;
    let made = private.join(format!("{COMMON}{version}-{any}"));
    let place = common.join(format!("{COMMON}{version}-{any}"));
    let done = (|| {
        fs::create_dir(&made)?;
        protect(&made)?;
        unpack(archive, &made)?;
        fs::rename(&made, &place).map_err(|_| {
            Error::Refused(
                "Java nu a putut fi pus în ProgramData. Mutați datele într-un dosar cu numele fără diacritice și reluați",
            )
        })?;
        Ok(place)
    })();
    if done.is_err() {
        let _ = fs::remove_dir_all(&made);
    }
    done
}

/// The administrators, the system and the owner may change it; the others only read.
fn protect(folder: &Path) -> Result<()> {
    let system = std::env::var_os("SystemRoot").map(PathBuf::from);
    let tool = system.ok_or(Error::Refused("Windows nu spune unde este"))?;
    let mut rights = Command::new(tool.join("System32").join("icacls.exe"));
    rights.arg(folder).args(["/inheritance:r", "/grant:r"]);
    rights.args([
        "*S-1-5-32-544:(OI)(CI)F",
        "*S-1-5-18:(OI)(CI)F",
        "*S-1-3-4:(OI)(CI)F",
        "*S-1-5-32-545:(OI)(CI)RX",
    ]);
    if quiet(&mut rights).status()?.success() {
        Ok(())
    } else {
        Err(Error::Refused("Dosarul pentru Java nu a putut fi protejat"))
    }
}

/// Can Java read this name, whatever the language of the system?
pub(crate) fn plain(path: &Path) -> bool {
    path.to_str().is_some_and(str::is_ascii)
}

/// The archive was held against its sum. On Linux and macOS its links and rights matter, and
/// `tar` is always there.
fn unpack(archive: &Path, into: &Path) -> Result<()> {
    let bad = || Error::Refused("Arhiva Java nu a putut fi dezarhivată");
    let mut head = [0; 2];
    File::open(archive)?.read_exact(&mut head)?;
    if &head != b"PK" {
        let mut tar = Command::new("tar");
        tar.arg("-xzf").arg(archive).arg("-C").arg(into);
        let done = quiet(&mut tar).status().is_ok_and(|s| s.success());
        return done.then_some(()).ok_or_else(bad);
    }
    let mut zip = zip::ZipArchive::new(File::open(archive)?).map_err(|_| bad())?;
    for at in 0..zip.len() {
        let mut entry = zip.by_index(at).map_err(|_| bad())?;
        let place = into.join(entry.enclosed_name().ok_or_else(bad)?);
        if entry.is_dir() {
            fs::create_dir_all(&place)?;
            continue;
        }
        if let Some(folder) = place.parent() {
            fs::create_dir_all(folder)?;
        }
        std::io::copy(&mut entry, &mut File::create(&place)?)?;
    }
    Ok(())
}

/// The program `java` in an unpacked archive; that of a Mac lies deeper.
fn java_in(folder: &Path, depth: u8) -> Option<PathBuf> {
    let name = if cfg!(windows) { "java.exe" } else { "java" };
    let here = folder.join("bin").join(name);
    if here.is_file() {
        return Some(here);
    }
    let deeper = depth.checked_sub(1)?;
    fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .find_map(|path| java_in(&path, deeper))
}

/// The network in the program, and nothing at all in its tests.
pub(crate) fn network() -> Arc<dyn Source> {
    #[cfg(not(test))]
    return Arc::new(Network::new());
    #[cfg(test)]
    Arc::new(Offline)
}

#[cfg(test)]
struct Offline;

#[cfg(test)]
impl Source for Offline {
    fn fetch(
        &self,
        _: &str,
        _: Limit,
        _: &mut dyn Write,
        _: &mut dyn FnMut(u64, u64),
    ) -> Result<()> {
        Err(Error::Invalid("testele nu folosesc rețeaua".to_owned()))
    }
}

#[cfg_attr(test, allow(dead_code))]
struct Network(ureq::Agent);

#[cfg_attr(test, allow(dead_code))]
impl Network {
    fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .user_agent("LibreConta")
            .build();
        Network(config.into())
    }
}

impl Source for Network {
    fn fetch(
        &self,
        url: &str,
        limit: Limit,
        into: &mut dyn Write,
        told: &mut dyn FnMut(u64, u64),
    ) -> Result<()> {
        let host = url.split('/').nth(2).unwrap_or_default();
        let failed = |why: &str| Error::Invalid(format!("Descărcarea de la {host}: {why}"));
        let request = self.0.get(url).config();
        let request = request
            .timeout_global(Some(limit.patience))
            .max_redirects(if limit.moves { 3 } else { 0 });
        let mut answer = request.build().call().map_err(|error| {
            failed(match error {
                ureq::Error::Timeout(_) => "timp depășit",
                ureq::Error::HostNotFound => "serverul nu a fost găsit",
                ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "conexiunea securizată nu a reușit",
                _ => "conexiunea nu a reușit",
            })
        })?;
        if answer.status().as_u16() != 200 {
            return Err(failed(&format!("răspuns {}", answer.status().as_u16())));
        }
        let whole = answer.body().content_length().unwrap_or(0);
        let mut body = answer.body_mut().with_config().limit(limit.bytes).reader();
        let (mut part, mut done) = (vec![0; 64 * 1024], 0);
        loop {
            let count = body
                .read(&mut part)
                .map_err(|_| failed("s-a întrerupt. Reluați"))?;
            if count == 0 {
                break;
            }
            into.write_all(&part[..count])?;
            done += u64::try_from(count).unwrap_or(0);
            told(done, whole);
        }
        if whole != 0 && done != whole {
            return Err(failed("s-a întrerupt. Reluați"));
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
pub(crate) mod stand_in {
    //! ANAF and the makers of Java, on this computer. The Java is a script that does what the
    //! tool would.

    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::AtomicBool;

    use super::*;

    const JAVA_URL: &str = "https://java.example/jre.tar.gz";
    const SCRIPT: &str = r#"#!/bin/sh
[ "$1" = "-version" ] && exit 0
while [ "$1" != "-jar" ]; do shift; done
tool=$(dirname "$2")
shift 2
card=
if [ "$1$3" = "-c-s" ]; then card="$2"; shift 2; fi
if [ "$1" = "-c" ]; then printf '%s\n' "$(pwd)" "$@" "$(grep tipDeclaratie "$2/config.properties")" > "$tool/window.log"; exit 0; fi
[ -f "$tool/lib/$2Validator.jar" ] || exit 0
said="${4#+}"
if grep -q 'luna="13"' "$3"; then printf 'E: luna' > "$said"; exit 0; fi
inside() {
  printf '%%PDF-1.4\n3 0 obj<</F(%s)>>endobj\n4 0 obj<</Type/EmbeddedFile>>stream\n' "$(basename "$1")"; cat "$1"; printf '\nendstream endobj\n'
}
[ "$1" = "-p" ] && inside "$3" > "$7"
if [ "$1" = "-s" ]; then
  [ -f "$card/$9.cfg" ] && [ -f "$tool/${10}.hex" ] || { printf 'Eroare semnare PDF!\n   java.util.NoSuchElementException' > "$said"; exit 0; }
  { inside "$3"; printf '5 0 obj<</Type/Sig/Cert<%s>/ByteRange[0 1 2 3]>>endobj' "$(cat "$tool/${10}.hex")"; } > "$7"
fi
printf 'ok' > "$said"
"#;

    #[derive(Default)]
    pub(crate) struct Makers {
        pub(crate) silent: AtomicBool,
        pub(crate) renewed: AtomicBool,
        pub(crate) broken: AtomicBool,
        /// The files of this one do not end while it is named here.
        pub(crate) slow: Mutex<String>,
        /// A file with this name does not come.
        pub(crate) missing: Mutex<String>,
        pub(crate) asked: Mutex<Vec<String>>,
        archive: Mutex<Vec<u8>>,
    }

    impl Makers {
        /// The files, with the Java that belongs to them.
        pub(crate) fn new() -> (Arc<Makers>, Release) {
            let work = tempfile::tempdir().unwrap();
            let bin = work.path().join("jdk8/bin");
            fs::create_dir_all(&bin).unwrap();
            fs::write(bin.join("java"), SCRIPT).unwrap();
            fs::set_permissions(bin.join("java"), fs::Permissions::from_mode(0o755)).unwrap();
            let archive = work.path().join("a.tar.gz");
            let mut tar = Command::new("tar");
            tar.arg("-czf").arg(&archive).arg("-C").arg(work.path());
            assert!(tar.arg("jdk8").status().unwrap().success());
            let bytes = fs::read(archive).unwrap();
            let sum = ring::digest::digest(&SHA256, &bytes);
            let sum: String = sum.as_ref().iter().map(|b| format!("{b:02x}")).collect();
            let makers = Makers {
                archive: Mutex::new(bytes),
                ..Makers::default()
            };
            let release = Release {
                name: "jre-proba",
                url: JAVA_URL,
                sum: Box::leak(sum.into_boxed_str()),
            };
            (Arc::new(makers), release)
        }

        fn list(&self) -> String {
            let place = "http://static.anaf.ro/static/10/Anaf/update5";
            let renewed = self.renewed.load(Ordering::Relaxed);
            let of = |kind: &str| {
                let version = if renewed && kind == "D300" {
                    "J2"
                } else {
                    "J1"
                };
                format!(
                    "<{kind}><versiuneJ>{version}</versiuneJ><versiuneP>P1</versiuneP>
                     <JURL>{place}/{kind}/{kind}Validator.jar</JURL>
                     <PURL>{place}/{kind}/{kind}Pdf.jar</PURL></{kind}>"
                )
            };
            format!(
                "<versiuni><integrator><versiune>1.4</versiune>
                 <sJars><jarURL>{place}/s/Validator.jar</jarURL></sJars>
                 <zJars><jarURL>{place}/z/DUKIntegrator.jar</jarURL></zJars>
                 <cFisiere><fisierURL>{place}/c/config.properties</fisierURL></cFisiere>
                 </integrator><declaratii>{}{}{}</declaratii></versiuni>",
                of("D112"),
                of("D300"),
                of("D390")
            )
        }
    }

    impl Source for Makers {
        fn fetch(
            &self,
            url: &str,
            _: Limit,
            into: &mut dyn Write,
            told: &mut dyn FnMut(u64, u64),
        ) -> Result<()> {
            lock(&self.asked).push(url.rsplit('/').next().unwrap().to_owned());
            while Some(&**lock(&self.slow)) == url.split('/').nth_back(1) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let missing = lock(&self.missing).clone();
            if self.silent.load(Ordering::Relaxed) || !missing.is_empty() && url.ends_with(&missing)
            {
                return Err(Error::Invalid("fără rețea".to_owned()));
            }
            let bytes = match url {
                LIST_URL => self.list().into_bytes(),
                JAVA_URL => lock(&self.archive).clone(),
                url if url.ends_with(".properties") => {
                    b"defSmartCard=*autoDetect\r\ntipDeclaratie=D112\r\n".to_vec()
                }
                _ if self.broken.load(Ordering::Relaxed) => b"<html>Eroare</html>".to_vec(),
                _ if self.renewed.load(Ordering::Relaxed) => b"PK\x03\x04nou".to_vec(),
                _ => b"PK\x03\x04".to_vec(),
            };
            into.write_all(&bytes)?;
            told(4, 4);
            Ok(())
        }
    }

    /// Waits for the end of the work.
    pub(crate) fn wait(kit: &Kit) -> Progress {
        for _ in 0..500 {
            let progress = kit.progress();
            if !progress.running {
                return progress;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("it does not end");
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::stand_in::{Makers, wait};
    use super::*;

    fn made(data: &Path) -> (Kit, Arc<Makers>) {
        let (makers, release) = Makers::new();
        let kit = Kit::with(data, makers.clone(), Some(release));
        (kit, makers)
    }

    #[test]
    fn the_tool_comes_from_its_makers_with_a_java_of_its_own() {
        let data = tempfile::tempdir().unwrap();
        let (kit, makers) = made(data.path());
        let ready = data.path().join("gata");
        let note = ready.clone();
        let seen = kit.clone();
        kit.prepare(Some("D390".to_owned()), move || {
            fs::write(note, seen.kinds().into_keys().collect::<Vec<_>>().join(" "))?;
            Ok(())
        });
        assert_eq!(wait(&kit).error, "");
        // Whoever waits for one declaration does not wait for all.
        assert_eq!(fs::read_to_string(ready).unwrap(), "D390");
        assert_eq!(kit.kinds().len(), 3);
        for file in [
            "DUKIntegrator.jar",
            "lib/D112Pdf.jar",
            "lib/D300Validator.jar",
        ] {
            assert!(kit.dist().join(file).is_file(), "{file}");
        }
        let kept = fs::read_to_string(kit.dist().join(VERSIONS)).unwrap();
        assert!(kept.starts_with("1.4\r\nD112;J1;P1\r\n"), "{kept:?}");
        let java = java(&kit.dist());
        assert!(java.starts_with(std::path::absolute(kit.dist().join("jre-proba")).unwrap()));
        assert!(runs(&java));
        let left = fs::read_dir(kit.folder()).unwrap().flatten();
        let left: Vec<_> = left.map(|e| e.file_name()).collect();
        assert!(!left.iter().any(|n| n.to_string_lossy().contains("arhiva")));

        // Again: only the list is asked for.
        lock(&makers.asked).clear();
        kit.prepare(None, || Ok(()));
        assert_eq!(wait(&kit).error, "");
        assert_eq!(*lock(&makers.asked), ["versiuni.xml"]);
        kit.remove().unwrap();
        assert!(!kit.folder().exists());
    }

    /// Without a wish of the user the folder of the data is named from where the program starts.
    #[test]
    fn java_moves_with_a_folder_that_is_named_from_here() {
        let top = tempfile::tempdir().unwrap();
        let here = std::env::current_dir().unwrap();
        let up: PathBuf = here.components().skip(1).map(|_| "..").collect();
        let from_here = up.join(top.path().strip_prefix("/").unwrap());
        let (kit, _) = made(&from_here.join("date"));
        kit.prepare(None, || Ok(()));
        assert_eq!(wait(&kit).error, "");
        fs::rename(top.path().join("date"), top.path().join("mutat")).unwrap();
        let dist = top.path().join("mutat").join(FOLDER).join("dist");
        assert!(java(&dist).starts_with(&dist) && runs(&java(&dist)));
    }

    #[test]
    fn a_declaration_that_is_ready_does_not_wait_for_the_others() {
        let data = tempfile::tempdir().unwrap();
        let (kit, makers) = made(data.path());
        "D112".clone_into(&mut lock(&makers.slow));
        kit.prepare(Some("D390".to_owned()), || Ok(()));
        while !kit.kinds().contains_key("D390")
            || lock(&makers.asked).last().unwrap() != "D112Validator.jar"
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        kit.ensure("D390").unwrap();
        assert!(kit.progress().running && !kit.kinds().contains_key("D112"));
        // One that is not there yet goes before those that nobody waits for.
        let waits = {
            let kit = kit.clone();
            std::thread::spawn(move || kit.ensure("D300"))
        };
        while kit.0.waiting.load(Ordering::Relaxed) == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        lock(&makers.slow).clear();
        waits.join().unwrap().unwrap();
        assert_eq!(wait(&kit).error, "");
        assert_eq!(kit.kinds().len(), 3);
    }

    #[test]
    fn a_declaration_that_does_not_come_holds_up_no_other() {
        let data = tempfile::tempdir().unwrap();
        let (kit, makers) = made(data.path());
        "D112Validator.jar".clone_into(&mut lock(&makers.missing));
        let ready = data.path().join("gata");
        let note = ready.clone();
        kit.prepare(Some("D112".to_owned()), move || Ok(fs::write(note, "")?));
        let progress = wait(&kit);
        assert!(ready.exists(), "the tool is there for the others");
        assert_eq!(progress.late, ["D112"]);
        assert!(progress.error.contains("D112"), "{}", progress.error);
        let kinds = kit.kinds();
        assert_eq!(kinds.keys().collect::<Vec<_>>(), ["D300", "D390"]);
    }

    #[test]
    fn files_that_belong_together_change_together() {
        let folder = tempfile::tempdir().unwrap();
        let places = ["a.jar", "b.jar"].map(|name| folder.path().join(name));
        for place in &places {
            fs::write(place, "vechi").unwrap();
        }
        fs::write(beside(&places[0], NEW), "nou").unwrap();
        // The second new one is not there, as when Windows keeps the old one open.
        assert!(swap(&places).is_err());
        for place in &places {
            assert_eq!(fs::read_to_string(place).unwrap(), "vechi");
        }
        for place in &places {
            fs::write(beside(place, NEW), "nou").unwrap();
        }
        swap(&places).unwrap();
        for place in &places {
            assert_eq!(fs::read_to_string(place).unwrap(), "nou");
        }
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
    }

    #[test]
    fn the_settings_of_the_user_stay_to_the_byte() {
        let data = tempfile::tempdir().unwrap();
        let (kit, _) = made(data.path());
        fs::create_dir_all(kit.dist().join("config")).unwrap();
        let place = kit.dist().join(SETTINGS);
        fs::write(
            &place,
            b"library=C:\\Br\xE2ndu\r\ntipDeclaratie=D112\r\nx=1",
        )
        .unwrap();
        kit.choose_kind("D300").unwrap();
        kit.choose_kind("D390").unwrap();
        assert_eq!(
            fs::read(&place).unwrap(),
            b"library=C:\\Br\xE2ndu\r\nx=1\r\ntipDeclaratie=D390\r\n"
        );
    }

    #[test]
    fn a_file_that_is_not_the_right_one_is_not_taken() {
        let data = tempfile::tempdir().unwrap();
        let (makers, release) = Makers::new();
        let other = Release {
            sum: "00",
            ..release
        };
        let kit = Kit::with(data.path(), makers.clone(), Some(other));
        let ready = data.path().join("gata");
        let note = ready.clone();
        kit.prepare(None, move || Ok(fs::write(note, "")?));
        assert!(wait(&kit).error.contains("Java"));
        assert!(!ready.exists() && !kit.dist().join(JAVA_PLACE).exists());

        let kit = Kit::with(data.path(), makers.clone(), Some(release));
        makers.broken.store(true, Ordering::Relaxed);
        kit.prepare(None, || Ok(()));
        assert!(wait(&kit).error.contains("nu este cel așteptat"));
        assert!(!kit.dist().join("lib/D300Pdf.jar").exists());
        makers.broken.store(false, Ordering::Relaxed);
        kit.prepare(None, || Ok(()));
        assert_eq!(wait(&kit).error, "");
    }

    #[test]
    fn once_a_day_the_files_of_a_declaration_are_renewed_and_without_network_they_stay() {
        let data = tempfile::tempdir().unwrap();
        let (kit, makers) = made(data.path());
        kit.prepare(None, || Ok(()));
        assert_eq!(wait(&kit).error, "");
        makers.renewed.store(true, Ordering::Relaxed);
        lock(&makers.asked).clear();
        kit.ensure("D300").unwrap();
        assert!(lock(&makers.asked).is_empty(), "the list is of today");

        let yesterday = std::time::SystemTime::now() - 2 * DAY;
        let list = File::options().write(true).open(kit.folder().join(LIST));
        list.unwrap().set_modified(yesterday).unwrap();
        makers.silent.store(true, Ordering::Relaxed);
        kit.ensure("D300").unwrap();
        kit.ensure("D300").unwrap();
        assert_eq!(lock(&makers.asked).len(), 1, "not at each declaration");
        assert_eq!(kit.kinds()["D300"], "J1");
        assert!(kit.ensure("D999").is_err());

        makers.silent.store(false, Ordering::Relaxed);
        *lock(&kit.0.silent) = None;
        let validator = kit.dist().join("lib/D300Validator.jar");
        let old = fs::read(&validator).unwrap();
        // Both come and their versions cannot be written: the old ones stay, with their name.
        let note = beside(&kit.dist().join(VERSIONS), NEW);
        fs::create_dir(&note).unwrap();
        kit.ensure("D300").unwrap();
        assert_eq!(fs::read(&validator).unwrap(), old);
        assert_eq!(kit.kinds()["D300"], "J1");
        fs::remove_dir(&note).unwrap();
        *lock(&kit.0.failed) = None;
        // The validator comes and the maker of the PDF does not: neither is used.
        "D300Pdf.jar".clone_into(&mut lock(&makers.missing));
        kit.ensure("D300").unwrap();
        assert_eq!(fs::read(&validator).unwrap(), old);
        assert_eq!(kit.kinds()["D300"], "J1", "the old one stays in use");
        assert_eq!(kit.newer("D300").unwrap(), "J2", "and it is said");
        assert_eq!(kit.newer("D390"), None);
        let left = fs::read_dir(kit.dist().join("lib")).unwrap().flatten();
        let mut left = left.map(|e| e.file_name().to_string_lossy().into_owned());
        assert!(left.all(|name| name.ends_with(".jar")));
        lock(&makers.missing).clear();
        lock(&makers.asked).clear();
        kit.ensure("D300").unwrap();
        assert!(
            lock(&makers.asked).is_empty(),
            "not again at each declaration"
        );

        *lock(&kit.0.failed) = None;
        let list = File::options().write(true).open(kit.folder().join(LIST));
        list.unwrap().set_modified(yesterday).unwrap();
        kit.ensure("D300").unwrap();
        assert_eq!(kit.newer("D300"), None);
        assert_ne!(fs::read(&validator).unwrap(), old);
        assert_eq!(kit.kinds()["D300"], "J2");
        assert_eq!(
            *lock(&makers.asked),
            ["versiuni.xml", "D300Validator.jar", "D300Pdf.jar"]
        );
        assert!(
            kit.ensure("D406T")
                .unwrap_err()
                .to_string()
                .contains("D406T")
        );
    }
}
