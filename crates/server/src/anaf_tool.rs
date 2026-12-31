//! DUKIntegrator, the free tool of ANAF, when it is installed on this computer. It checks a
//! declaration and puts it in the official PDF, without the network; signing is done by a
//! person in its own window.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use libreconta_core::{Error, Result};
use serde::Serialize;

const PROGRAM: &str = "DUKIntegrator.jar";
const PATIENCE: Duration = Duration::from_secs(10 * 60);
/// The tool asks ANAF for its updates only from its own window.
const OFFLINE: [&str; 6] = [
    "-Dhttp.proxyHost=127.0.0.1",
    "-Dhttp.proxyPort=9",
    "-Dhttps.proxyHost=127.0.0.1",
    "-Dhttps.proxyPort=9",
    "-Djava.awt.headless=true",
    "-jar",
];

#[derive(Clone)]
pub(crate) struct AnafTool {
    /// Holds the folder of the tool; the file is in the folder of the data.
    choice: PathBuf,
    /// One run at a time: each takes much memory.
    running: Arc<Mutex<()>>,
}

/// What is asked of the tool.
#[derive(Clone, Copy)]
pub(crate) enum Wish<'a> {
    Check,
    /// The official PDF, with a ZIP attached or without.
    Pdf(Option<&'a [u8]>),
}

/// What the tool says about a declaration.
#[derive(Debug, Serialize)]
pub(crate) struct Verdict {
    /// Can the file be sent in? It can also have remarks.
    pub(crate) accepted: bool,
    pub(crate) remarks: String,
    #[serde(skip)]
    pub(crate) pdf: Option<PathBuf>,
}

impl AnafTool {
    pub(crate) fn open(data: &Path) -> AnafTool {
        AnafTool {
            choice: data.join("dukintegrator"),
            running: Arc::default(),
        }
    }

    /// The folder of the tool, when one was chosen.
    pub(crate) fn folder(&self) -> Option<PathBuf> {
        let kept = fs::read_to_string(&self.choice).ok()?;
        Some(PathBuf::from(kept.trim())).filter(|f| f.join(PROGRAM).is_file())
    }

    /// Keeps the folder of the tool, or of its kit. An empty one leaves the tool out.
    pub(crate) fn choose(&self, folder: &str) -> Result<()> {
        if folder.trim().is_empty() {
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
        let answers = quiet(Command::new(java(&tool)).arg("-version")).status();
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
            "Alegeți dosarul programului DUKIntegrator în Întreținere BD, pagina General",
        ))?;
        let kind = kind(xml)?;
        let file = keep(folder, name, xml)?;
        let (remarks, made) = (file.with_extension("txt"), file.with_extension("pdf"));
        let zip = file.with_extension("zip");
        for old in [&remarks, &made, &zip] {
            match fs::remove_file(old) {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }

        let _alone = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let mut command = Command::new(java(&tool));
        command.args(OFFLINE).arg(tool.join(PROGRAM));
        command.arg(match wish {
            Wish::Pdf(_) => "-p",
            Wish::Check => "-v",
        });
        // `+` keeps the remarks when the file is accepted.
        let mut said = std::ffi::OsString::from("+");
        said.push(&remarks);
        command.arg(&kind).arg(&file).arg(said).arg("0");
        match wish {
            Wish::Check => {}
            Wish::Pdf(None) => {
                command.arg("0").arg(&made);
            }
            Wish::Pdf(Some(archive)) => {
                if !archive.starts_with(b"PK") {
                    return Err(Error::Refused("Fișierul atașat nu este o arhivă ZIP"));
                }
                fs::write(&zip, archive)?;
                command.arg(&zip).arg(&made);
            }
        }
        let child = quiet(command.current_dir(&tool)).spawn();
        finished(child.map_err(|_| Error::Refused("Java nu pornește"))?)?;

        let Ok(said) = fs::read(&remarks) else {
            return Err(Error::Invalid(format!(
                "DUKIntegrator nu are declarația {kind}. Actualizați-l din fereastra lui."
            )));
        };
        let _ = fs::remove_file(&remarks);
        Ok(verdict(&said, Some(made).filter(|f| f.is_file())))
    }

    /// Opens the window of the tool with the declaration, for its signature.
    pub(crate) fn sign(&self, folder: &Path, name: &str, xml: &str) -> Result<()> {
        let tool = self
            .folder()
            .ok_or(Error::Refused("DUKIntegrator nu este ales"))?;
        kind(xml)?;
        let file = keep(folder, name, xml)?;
        let mut command = Command::new(java(&tool));
        command.arg("-jar").arg(tool.join(PROGRAM)).arg(file);
        let mut window = quiet(command.current_dir(&tool))
            .spawn()
            .map_err(|_| Error::Refused("Java nu pornește"))?;
        // Somebody has to wait for it, or its record stays until this program ends.
        std::thread::spawn(move || window.wait());
        Ok(())
    }
}

fn verdict(said: &[u8], pdf: Option<PathBuf>) -> Verdict {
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
        pdf: pdf.filter(|_| accepted),
    }
}

/// The Java of the kit, or that of the computer.
fn java(tool: &Path) -> PathBuf {
    let name = if cfg!(windows) { "java.exe" } else { "java" };
    fs::read_dir(tool)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("jre"))
        .map(|entry| entry.path().join("bin").join(name))
        .find(|java| java.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

fn quiet(command: &mut Command) -> &mut Command {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}

fn finished(mut child: Child) -> Result<()> {
    let start = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            return Ok(());
        }
        if start.elapsed() > PATIENCE {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Refused("DUKIntegrator nu a răspuns în zece minute"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The kind that the tool knows, as D300, from the name of the schema in the file.
fn kind(xml: &str) -> Result<String> {
    // The files of the program have no such part, and one could name files of this computer.
    if xml.contains("<!") {
        return Err(Error::Refused("Fișierul nu este o declarație"));
    }
    let schema = xml.split("mfp:anaf:dgti:").nth(1).unwrap_or_default();
    let kind = schema.split(':').next().unwrap_or_default();
    if (2..=8).contains(&kind.len()) && kind.chars().all(|c| c.is_ascii_alphanumeric()) {
        Ok(kind.to_ascii_uppercase())
    } else {
        Err(Error::Refused("Fișierul nu este o declarație"))
    }
}

fn keep(folder: &Path, name: &str, xml: &str) -> Result<PathBuf> {
    let stem = name.strip_suffix(".xml").unwrap_or(name);
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    if stem.is_empty() || stem.len() > 100 || !stem.chars().all(plain) {
        return Err(Error::Refused("Numele fișierului nu este bun"));
    }
    fs::create_dir_all(folder)?;
    // An absolute path never reads as an option of the tool.
    let file = std::path::absolute(folder)?.join(format!("{stem}.xml"));
    fs::write(&file, xml)?;
    Ok(file)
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
        let remarks = verdict(b"A: asigurat (1)\n mod de calcul\nok", Some("x.pdf".into()));
        assert!(remarks.accepted && remarks.pdf.is_some());
        assert_eq!(remarks.remarks, "A: asigurat (1)\n mod de calcul");
        for refused in [
            "E: suma de control eronata",
            "F: structura",
            "A: unu\nE: doi",
            "",
        ] {
            let refused = verdict(refused.as_bytes(), Some("x.pdf".into()));
            assert!(!refused.accepted && refused.pdf.is_none(), "{refused:?}");
        }
    }

    #[test]
    fn only_declarations_with_plain_names_reach_the_tool() {
        assert_eq!(kind(XML).unwrap(), "D300");
        assert_eq!(kind(&XML.replace("d300", "d406t")).unwrap(), "D406T");
        let named = format!(r#"<!DOCTYPE a [<!ENTITY x SYSTEM "file:///etc/passwd">]>{XML}"#);
        for wrong in ["", "<Invoice/>", named.as_str(), "mfp:anaf:dgti:-c x:"] {
            assert!(kind(wrong).is_err(), "{wrong}");
        }
        let folder = tempfile::tempdir().unwrap();
        for wrong in ["../d300.xml", "a/b.xml", ".xml", "d300.pdf.xml", "-v x.xml"] {
            assert!(keep(folder.path(), wrong, XML).is_err(), "{wrong}");
        }
        assert!(
            keep(folder.path(), "d300-2026-03.xml", XML)
                .unwrap()
                .is_file()
        );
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
        assert!(tool.check(&work, "d300.xml", XML, Wish::Check).is_err());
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

        let checked = tool.check(&work, "d300.xml", XML, Wish::Check).unwrap();
        assert!(checked.accepted && checked.pdf.is_none());
        assert_eq!(checked.remarks, "A: atentie");
        let made = tool.check(&work, "d300.xml", XML, Wish::Pdf(None)).unwrap();
        assert_eq!(made.pdf.unwrap(), work.join("d300.pdf"));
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
        let unknown = tool.check(&work, "d107.xml", &XML.replace("d300", "d107"), Wish::Check);
        assert!(unknown.unwrap_err().to_string().contains("D107"));

        tool.choose("").unwrap();
        assert!(tool.folder().is_none());
    }
}
