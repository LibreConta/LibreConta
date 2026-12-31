//! The books of a company as an archive that SAGA C restores. The program has no empty
//! database of SAGA to give: the user makes an empty company there, and a copy of its database
//! is filled here.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::copy;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::Serialize;
use zip::write::SimpleFileOptions;

use super::link::{self, BEFORE, Firebird, Raw, VERSION, version_name};
use super::read::Source;
use super::rest::{INDEXED, OPTIONS, TEXTS};
use super::rows::rows_books::{idle_accounts, opening_own};
use super::rows::{Cell, Maker, ONLY_HERE, Own, Row, Unit};
use super::script::{self, Books, Numbering, Writer};
use super::stock::METHODS;
use super::{Found, WORK, in_words};
use crate::company::{Companies, LEDGER_FILE};
use crate::ledger::{Actor, Ledger, log};
use crate::period::Month;
use crate::{Error, Result};

/// How many archives for SAGA are kept.
const KEPT: usize = 3;

#[derive(Debug, Clone, Serialize)]
pub struct SagaExport {
    pub file: PathBuf,
    /// The name of the file, the way SAGA names its own.
    pub name: String,
    /// How many records stand in it.
    pub written: usize,
    /// What SAGA has no place for, or what is not written yet.
    pub only_here: Vec<String>,
    pub notes: Vec<String>,
    pub seconds: f64,
}

impl Companies {
    /// Fills a copy of the database of an empty company of SAGA C with the books of a company,
    /// takes it over again and compares it, and packs it as SAGA packs its own backups.
    pub fn export_to_saga(
        &mut self,
        actor: &Actor,
        code: &str,
        empty: &Path,
        engine: &dyn Firebird,
    ) -> Result<SagaExport> {
        if !actor.admin {
            return Err(Error::AdminOnly);
        }
        let company = self.get(code)?;
        if super::archive::is_archive(empty) {
            return Err(Error::Refused(
                "Alegeți dosarul societății goale din SAGA C, nu o arhivă",
            ));
        }
        let mut found = self
            .saga_companies(empty)?
            .into_iter()
            .next()
            .ok_or(Error::Refused("Dosarul nu conține nicio societate"))?;
        found.name.clone_from(&company.name);
        self.remove_unfinished()?;
        let work = self.folder.join(format!("{WORK}export-{code}"));
        fs::create_dir(&work)?;
        let done = self
            .fill_saga(actor, code, &found, engine, &work)
            .map_err(in_words);
        let _ = fs::remove_dir_all(&work);
        done
    }

    fn fill_saga(
        &mut self,
        actor: &Actor,
        code: &str,
        found: &Found,
        engine: &dyn Firebird,
        work: &Path,
    ) -> Result<SagaExport> {
        let started = Instant::now();
        let source = Source::open(&found.file)?;
        let raw = Raw::read(&source)?;
        if raw.version != VERSION {
            return Err(Error::Rule(format!(
                "Societatea goală este făcută cu versiunea {} a programului SAGA C, iar arhiva se \
                 poate face numai pentru versiunea 3.0.607",
                version_name(raw.version)
            )));
        }
        for table in [
            "REGISTRU",
            "INTRARI",
            "IESIRI",
            "FURNIZORI",
            "CLIENTI",
            "ARTICOLE",
            "MISCARI",
            "PVR",
            "CV_AVANS",
        ] {
            if source.read(table, |_| Ok(()))? > 0 {
                return Err(Error::Refused(
                    "Societatea aleasă din SAGA C nu este goală. Faceți în SAGA C o societate \
                     nouă, fără date, și alegeți dosarul ei",
                ));
            }
        }
        let ledger = self.ledger(code)?;
        let mut maker = Maker::new(&ledger)?;
        let mut units = maker.units()?;
        let mut stays = maker.lists_left()?;
        stays.append(&mut maker.left);
        let mut only_here: Vec<String> = stays
            .iter()
            .map(|(what, n)| format!("{what}: {n}"))
            .collect();
        let mut chart = HashSet::new();
        source.read("CONTURI", |r| {
            chart.insert(r.text("CONT"));
            Ok(())
        })?;
        let idle = idle_accounts(&ledger, &units, |symbol| chart.contains(symbol))?;
        units.retain(|u| !idle.contains(&u.own));
        let mut notes = Vec::new();
        if units
            .iter()
            .any(|u| u.own == opening_own() && u.rows.iter().any(|r| r.table == ONLY_HERE))
        {
            notes.push(
                "Societatea a început în cursul anului: după restaurare, devalidați și validați din \
                 nou „Preluare date contabile” în SAGA C, ca soldurile să intre în balanțele ei"
                    .to_owned(),
            );
        }
        without_operations(&mut units);
        units.insert(0, self.settings_unit(&ledger, code)?);

        let copied = work.join("cont_baza.fdb");
        fs::copy(&found.file, &copied)?;
        link::unlock(&copied)?;
        let last = raw.last.max(link::last_number(engine, &copied)?);
        let mut numbers = Numbering::new(HashMap::new(), last);
        let mut books = Books::new(&source);
        let mut writer = Writer::new(&mut books, &mut numbers);
        writer.claim(&units);
        let mut left: HashSet<Own> = HashSet::new();
        let mut written = 0;
        for unit in &units {
            if unit.rows.iter().any(|r| r.table == ONLY_HERE) {
                only_here.push(unit.title.clone());
                left.insert(unit.own.clone());
                continue;
            }
            writer.write(unit)?;
            written += 1;
        }
        let commands = writer.finish();
        if books.cut > 0 {
            notes.push(format!(
                "{} texte sunt mai lungi decât încap în SAGA C și au fost scurtate",
                books.cut
            ));
        }
        link::run_script(engine, &copied, &script::script(&commands, numbers.last()))?;

        let merged = Source::open(&copied)?;
        let taken = work.join("t");
        fs::create_dir(&taken)?;
        let (_, report, their_numbers) = self.fill(actor, &merged, found, &taken)?;
        let raw = Raw::read(&merged)?;
        let theirs = Ledger::open(&taken.join(LEDGER_FILE))?;
        let their_units = Maker::new(&theirs)?.units()?;
        let their_numbers = link::numbers_of(&their_units, &their_numbers, &raw);
        link::compare(
            &units,
            &numbers.known,
            &their_units,
            &their_numbers,
            &left,
            BTreeSet::new(),
        )?;
        notes.extend(report.differs);
        drop(merged);

        let folder = self.folder.join(&self.get(code)?.code).join(BEFORE);
        fs::create_dir_all(&folder)?;
        // `30-12-2026_11-38-49_CFB3.zip`
        let name = chrono::Local::now()
            .format("%d-%m-%Y_%H-%M-%S_CFB3.zip")
            .to_string();
        let file = folder.join(&name);
        pack(&copied, &file)?;
        forget_old(&folder)?;
        let tx = ledger.write()?;
        log(&tx, actor, "arhivă pentru SAGA C", &name)?;
        tx.commit()?;
        Ok(SagaExport {
            file,
            name,
            written,
            only_here,
            notes,
            seconds: started.elapsed().as_secs_f64(),
        })
    }

    /// The settings of the company that a takeover reads from there.
    fn settings_unit(&self, ledger: &Ledger, code: &str) -> Result<Unit> {
        let settings = link::settings_of(&ledger.conn)?;
        let is = |key: &str, value: &str| settings.get(key).is_some_and(|v| v == value);
        let mut cells = vec![
            (
                "PLATA_TVA",
                Cell::Number(
                    match settings.get("vat").map(String::as_str) {
                        Some("quarterly") => 2,
                        Some("none") => 3,
                        _ => 1,
                    },
                    0,
                ),
            ),
            (
                "T_INCH",
                Cell::Number(
                    if is("result_closing", "quarterly") {
                        2
                    } else {
                        1
                    },
                    0,
                ),
            ),
            (
                "IS_GV_CUM",
                Cell::Number(i64::from(is("cumulated_markup", "1")), 0),
            ),
        ];
        if let Some(start) = settings
            .get("start_month")
            .and_then(|m| m.parse::<Month>().ok())
            && let Some(before) = start.first_day().pred_opt()
        {
            cells.push(("DATA_PREL", Cell::Day(before)));
            cells.push(("PRELUAT", Cell::Number(1, 0)));
        }
        // SAGA keeps only how goods leave the stock now, not since when.
        let method = ledger.settings()?.stock_method.code();
        if let Some(at) = METHODS.iter().position(|m| *m == method) {
            cells.push((
                "TIP_DESC",
                Cell::Number(i64::try_from(at).unwrap_or(0) + 1, 0),
            ));
        }
        let options = serde_json::to_value(ledger.options()?)
            .map_err(|_| Error::Refused("Setările societății nu pot fi citite"))?;
        let on = |key: &str| options[key].as_bool().unwrap_or(false);
        for (column, key) in OPTIONS.iter().chain(&INDEXED) {
            cells.push((column, Cell::Number(i64::from(on(key)), 0)));
        }
        let working = if on("due_working_days") { 2 } else { 1 };
        cells.push(("TIP_SCAD", Cell::Number(working, 0)));
        let company = self.get(code)?;
        let mut texts = vec![
            ("COD_CAEN", company.caen),
            ("CAP_SOC", company.share_capital),
            ("JUDET", company.county),
            ("LOCALITATE", company.city),
            ("STRADA", company.street),
            ("NR", company.number),
            ("BL", company.block),
            ("SC", company.staircase),
            ("ET", company.floor),
            ("AP", company.apartment),
            ("C1", company.iban_1),
            ("B1", company.bank_1),
            ("F1", company.branch_1),
            ("C2", company.iban_2),
            ("B2", company.bank_2),
            ("F2", company.branch_2),
        ];
        for (column, key) in TEXTS {
            texts.push((column, options[key].as_str().unwrap_or_default().to_owned()));
        }
        // What is not filled in here stays as the user typed it in the empty company.
        texts.retain(|(_, text)| !text.trim().is_empty());
        cells.extend(texts.into_iter().map(|(c, text)| (c, Cell::Text(text))));
        Ok(Unit {
            own: Own("setting", String::new()),
            title: "Setările societății".to_owned(),
            rows: vec![Row {
                table: "SOCIET",
                cells,
                first: Vec::new(),
            }],
            entries: Vec::new(),
        })
    }
}

/// An asset with operations stays here whole: its value in SAGA would not follow from its rows.
/// The entries of the operations still go over.
fn without_operations(units: &mut Vec<Unit>) {
    let mut worked: Vec<Cell> = Vec::new();
    for unit in units.iter_mut().filter(|u| u.own.0 == "asset event") {
        worked.extend(unit.rows.first().map(|r| r.cell("ID").clone()));
        unit.rows.retain(|r| r.table != ONLY_HERE);
    }
    units.retain(|u| !u.rows.is_empty());
    for unit in units.iter_mut().filter(|u| u.own.0 == "asset") {
        if worked.contains(&Cell::Of(unit.own.clone())) {
            for row in &mut unit.rows {
                row.table = ONLY_HERE;
            }
        }
    }
}

fn pack(database: &Path, archive: &Path) -> Result<()> {
    let failed = |_| Error::Refused("Arhiva nu poate fi scrisă");
    let part = archive.with_extension("lucru");
    let mut zip = zip::ZipWriter::new(File::create(&part)?);
    let options = SimpleFileOptions::default().large_file(false);
    zip.start_file("CONT_BAZA.FDB", options).map_err(failed)?;
    copy(&mut File::open(database)?, &mut zip)?;
    zip.finish().map_err(failed)?.sync_all()?;
    fs::rename(&part, archive)?;
    Ok(())
}

/// The archives hold the whole books: only the last ones are kept.
fn forget_old(folder: &Path) -> Result<()> {
    let mut all: Vec<_> = fs::read_dir(folder)?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|e| e == "zip"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    all.sort();
    while all.len() > KEPT {
        fs::remove_file(all.remove(0).1)?;
    }
    Ok(())
}
