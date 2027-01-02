//! The editable forms of ANAF: fetched once from ANAF, held against their sum, and laid out for
//! Adobe Reader beside the file with the data of a declaration.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use chrono::Datelike;
use libreconta_core::anaf_form::{Filled, Form};
use libreconta_core::filing::{FORMS as PLACE, MOVED_ASIDE};
use libreconta_core::{Error, Result};
use ring::digest::{SHA256, digest};

use crate::anaf_kit::{OF_FORM, Source, network};

/// In the folder of the data, for all companies.
const SHELF: &str = "programe/formulare";
const MONTHS: [&str; 12] = [
    "Ianuarie",
    "Februarie",
    "Martie",
    "Aprilie",
    "Mai",
    "Iunie",
    "Iulie",
    "August",
    "Septembrie",
    "Octombrie",
    "Noiembrie",
    "Decembrie",
];

#[derive(Clone)]
pub(crate) struct Shelf {
    folder: PathBuf,
    source: Arc<dyn Source>,
    /// Two users who want the same form wait for one download, and two who fill one do not
    /// write into the same files at once.
    fetching: Arc<Mutex<()>>,
    writing: Arc<Mutex<()>>,
}

/// Where a filled form stands.
pub(crate) struct LaidOut {
    /// As `D300/Februarie2026`.
    pub(crate) place: String,
    pub(crate) folder: PathBuf,
    /// The file that Adobe Reader opens.
    pub(crate) packet: PathBuf,
    pub(crate) form: PathBuf,
}

fn sum(bytes: &[u8]) -> String {
    let sum = digest(&SHA256, bytes);
    sum.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

impl Shelf {
    pub(crate) fn open(data: &Path) -> Shelf {
        Shelf::with(data, network())
    }

    pub(crate) fn with(data: &Path, source: Arc<dyn Source>) -> Shelf {
        Shelf {
            folder: data.join(SHELF),
            source,
            fetching: Arc::default(),
            writing: Arc::default(),
        }
    }

    /// The form as ANAF publishes it. One that is damaged on the disk is fetched again.
    fn form(&self, form: &Form) -> Result<Vec<u8>> {
        let _one = self.fetching.lock().unwrap_or_else(PoisonError::into_inner);
        let name = form.url.rsplit('/').next().unwrap_or_default();
        let place = self.folder.join(name);
        if let Ok(kept) = fs::read(&place)
            && sum(&kept) == form.sha256
        {
            return Ok(kept);
        }
        let mut came = Vec::new();
        self.source
            .fetch(form.url, OF_FORM, &mut came, &mut |_, _| {})
            .map_err(|error| {
                Error::NoForm(format!("Formularul nu a putut fi luat de la ANAF. {error}"))
            })?;
        if !came.starts_with(b"%PDF") {
            return Err(Error::NoForm(
                "De la ANAF nu a venit formularul, ci altceva. Verificați conexiunea la internet"
                    .to_owned(),
            ));
        }
        if sum(&came) != form.sha256 {
            return Err(Error::NoForm(
                "ANAF a schimbat formularul acestei declarații, iar programul nu îl cunoaște pe cel nou"
                    .to_owned(),
            ));
        }
        fs::create_dir_all(&self.folder)?;
        whole(&place, &came)?;
        Ok(came)
    }

    /// Puts the form and its data in `declarations/formulare/D300/Februarie2026`.
    pub(crate) fn lay_out(&self, declarations: &Path, filled: &Filled) -> Result<LaidOut> {
        let blank = self.form(filled.form)?;
        let _alone = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let at = usize::try_from(filled.month.first_day().month0()).unwrap_or(0);
        let period = format!("{}{}", MONTHS[at], filled.month.year());
        let place = format!("{}/{period}", filled.form.kind);
        let folder = declarations.join(PLACE).join(&place);
        fs::create_dir_all(&folder)?;
        let folder = std::path::absolute(folder)?;
        let form = folder.join(&filled.form_name);
        // What somebody typed and saved in it is nowhere else.
        match fs::read(&form) {
            Ok(before) if before == blank => {}
            Ok(_) => {
                let aside = free_name(&form)?;
                fs::rename(&form, aside).map_err(|error| in_use(&filled.form_name, error))?;
                whole(&form, &blank).map_err(|error| in_use(&filled.form_name, error))?;
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                whole(&form, &blank).map_err(|error| in_use(&filled.form_name, error))?;
            }
            Err(error) => return Err(in_use(&filled.form_name, error)),
        }
        let packet = folder.join(&filled.packet_name);
        whole(&packet, filled.packet.as_bytes())
            .map_err(|error| in_use(&filled.packet_name, error))?;
        Ok(LaidOut {
            place,
            folder,
            packet,
            form,
        })
    }
}

/// The file to open for a place that `lay_out` gave.
pub(crate) fn packet_of(declarations: &Path, kind: &str, period: &str) -> Result<PathBuf> {
    let missing = || Error::Refused("Formularul nu mai este în dosar. Generați-l din nou");
    let plain = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric());
    if !plain(kind) || !plain(period) {
        return Err(missing());
    }
    // Its name is that of the form, which two declarations can share.
    let folder = declarations.join(PLACE).join(kind).join(period);
    let files = fs::read_dir(folder).map_err(|_| missing())?;
    files
        .flatten()
        .map(|file| file.path())
        .find(|file| file.extension().is_some_and(|ending| ending == "xdp"))
        .ok_or_else(missing)
}

/// Windows refuses with these two what another program holds open.
const HELD: [i32; 2] = [32, 33];

fn in_use(name: &str, error: std::io::Error) -> Error {
    let held = cfg!(windows)
        && error
            .raw_os_error()
            .is_some_and(|code| HELD.contains(&code));
    if held || error.kind() == ErrorKind::PermissionDenied {
        Error::Invalid(format!(
            "{name} este deschis în alt program. Închideți-l și reluați"
        ))
    } else {
        error.into()
    }
}

/// In one step: there is no moment with half a file.
fn whole(place: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut part = place.as_os_str().to_owned();
    part.push(".nou");
    let part = PathBuf::from(part);
    let done = fs::File::create(&part)
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()))
        .and_then(|()| fs::rename(&part, place));
    if done.is_err() {
        let _ = fs::remove_file(&part);
    }
    done
}

/// `D300_1_2026_02-modificat-1.pdf`, the first that is not taken.
fn free_name(place: &Path) -> Result<PathBuf> {
    let stem = place.file_stem().unwrap_or_default().to_string_lossy();
    (1..1000)
        .map(|n| place.with_file_name(format!("{stem}{MOVED_ASIDE}{n}.pdf")))
        .find(|name| {
            fs::symlink_metadata(name).is_err_and(|error| error.kind() == ErrorKind::NotFound)
        })
        .ok_or(Error::Refused(
            "Dosarul are prea multe formulare modificate. Mutați-le în alt loc",
        ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use libreconta_core::period::Month;

    use crate::anaf_kit::Limit;

    use super::*;

    struct Anaf {
        bytes: Mutex<Vec<u8>>,
        asked: AtomicUsize,
    }

    impl Source for Anaf {
        fn fetch(
            &self,
            url: &str,
            _: Limit,
            into: &mut dyn Write,
            _: &mut dyn FnMut(u64, u64),
        ) -> Result<()> {
            assert!(url.starts_with("https://static.anaf.ro/"));
            self.asked.fetch_add(1, Ordering::Relaxed);
            into.write_all(&self.bytes.lock().unwrap())?;
            Ok(())
        }
    }

    const BLANK: &[u8] = b"%PDF-1.7 formular gol";

    fn filled(packet: &str) -> Filled {
        let known = libreconta_core::anaf_form::forms();
        let mut form = known.iter().find(|f| f.kind == "D300").unwrap().clone();
        form.sha256 = Box::leak(sum(BLANK).into_boxed_str());
        Filled {
            form: Box::leak(Box::new(form)),
            month: Month::new(2026, 2).unwrap(),
            form_name: "D300_1_2026_02.pdf".to_owned(),
            packet_name: "D300.xdp".to_owned(),
            packet: packet.to_owned(),
            open: Vec::new(),
        }
    }

    fn shelf(data: &Path) -> (Shelf, Arc<Anaf>) {
        let anaf = Arc::new(Anaf {
            bytes: Mutex::new(BLANK.to_vec()),
            asked: AtomicUsize::new(0),
        });
        (Shelf::with(data, anaf.clone()), anaf)
    }

    #[test]
    fn a_form_comes_once_and_stands_beside_its_data() {
        let data = tempfile::tempdir().unwrap();
        let (shelf, anaf) = shelf(data.path());
        let declarations = data.path().join("0001/declaratii");
        let laid = shelf.lay_out(&declarations, &filled("<a/>")).unwrap();
        assert!(laid.folder.ends_with("formulare/D300/Februarie2026"));
        let opened = packet_of(&declarations, "D300", "Februarie2026").unwrap();
        assert_eq!(laid.place, "D300/Februarie2026");
        assert_eq!(std::path::absolute(opened).unwrap(), laid.packet);
        for (kind, period) in [
            ("D300", "../.."),
            ("..", "Februarie2026"),
            ("D390", "Februarie2026"),
            ("D300", ""),
            ("D300", "/etc"),
        ] {
            assert!(packet_of(&declarations, kind, period).is_err(), "{period}");
        }
        assert_eq!(fs::read(&laid.form).unwrap(), BLANK);
        assert_eq!(fs::read_to_string(&laid.packet).unwrap(), "<a/>");
        shelf.lay_out(&declarations, &filled("<b/>")).unwrap();
        assert_eq!(fs::read_to_string(&laid.packet).unwrap(), "<b/>");
        assert_eq!(anaf.asked.load(Ordering::Relaxed), 1);
        assert_eq!(fs::read_dir(&laid.folder).unwrap().count(), 2);

        // A damaged one on the disk is not handed out.
        let kept = fs::read_dir(data.path().join(SHELF)).unwrap().next();
        fs::write(kept.unwrap().unwrap().path(), "%PDF stricat").unwrap();
        shelf.lay_out(&declarations, &filled("<b/>")).unwrap();
        assert_eq!(anaf.asked.load(Ordering::Relaxed), 2);
        assert_eq!(fs::read(&laid.form).unwrap(), BLANK);
    }

    #[test]
    fn what_was_typed_in_a_form_is_kept() {
        let data = tempfile::tempdir().unwrap();
        let (shelf, _) = shelf(data.path());
        let again = || shelf.lay_out(data.path(), &filled("<a/>")).unwrap();
        let laid = again();
        for typed in ["prima", "a doua"] {
            fs::write(&laid.form, typed).unwrap();
            again();
            assert_eq!(fs::read(&laid.form).unwrap(), BLANK);
        }
        let kept = |n| {
            laid.folder
                .join(format!("D300_1_2026_02-modificat-{n}.pdf"))
        };
        assert_eq!(fs::read_to_string(kept(1)).unwrap(), "prima");
        assert_eq!(fs::read_to_string(kept(2)).unwrap(), "a doua");
    }

    #[test]
    fn a_form_that_anaf_has_changed_is_not_filled() {
        let data = tempfile::tempdir().unwrap();
        let (shelf, anaf) = shelf(data.path());
        for (bytes, said) in [
            (&b"%PDF-1.7 alt formular"[..], "a schimbat formularul"),
            (b"<html>autentificare</html>", "ci altceva"),
        ] {
            *anaf.bytes.lock().unwrap() = bytes.to_vec();
            let error = shelf.lay_out(data.path(), &filled("<a/>")).err().unwrap();
            assert!(matches!(error, Error::NoForm(_)));
            assert!(error.to_string().contains(said), "{error}");
        }
        assert!(!data.path().join(PLACE).exists());
        assert!(!data.path().join(SHELF).exists());
    }
}
