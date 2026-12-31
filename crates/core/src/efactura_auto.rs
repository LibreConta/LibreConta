//! Automatic sending of e-invoices: once a day, the validated invoices of the last ten days
//! that were not sent. Off until an Admin turns it on, and only for a company whose
//! connection to ANAF is on. The daily report is kept here; the server also mails it to the
//! company when it has a mail server (see `crate::mail`).

use chrono::{Days, NaiveDate};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::company::Company;
use crate::ledger::{Actor, Ledger, log};
use crate::spv::{Http, SpvStore, UNSURE};
use crate::{Error, Result};

/// "Invoices of the last ten days, from 00:00 of the next day."
const DAYS_BACK: u64 = 10;
/// Uploads of one run; the rest waits for the next day.
const PER_RUN: usize = 500;
/// The message of a file that this job may try again.
pub(crate) const RETRY: &str = "Netransmisă automat";
const TAKEN: &str = "Descărcată pentru încărcare manuală: programul nu o mai trimite singur";

/// What one run did.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoReport {
    pub day: NaiveDate,
    /// Invoice number and upload index.
    pub sent: Vec<(String, String)>,
    /// Invoice number, or empty for the whole run, and why.
    pub failed: Vec<(String, String)>,
}

fn job() -> Actor {
    Actor {
        name: "AUTOMAT".to_owned(),
        admin: false,
        // Every question is left for a person.
        confirmed: false,
    }
}

impl Ledger {
    /// The reports of the runs, the newest first.
    pub fn efactura_auto_reports(&self) -> Result<Vec<AutoReport>> {
        let mut statement = self
            .conn
            .prepare("SELECT report FROM efactura_auto_run ORDER BY day DESC LIMIT 60")?;
        let rows = statement.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|row| {
            serde_json::from_str(&row?).map_err(|_| Error::Refused("Raportul nu poate fi citit"))
        })
        .collect()
    }

    fn keep_auto_report(&mut self, report: &AutoReport) -> Result<()> {
        let text = serde_json::to_string(report)
            .map_err(|_| Error::Refused("Raportul nu poate fi salvat"))?;
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO efactura_auto_run (day, report) VALUES (?1, ?2)
             ON CONFLICT (day) DO UPDATE SET report = ?2",
            params![report.day, text],
        )?;
        let detail = format!(
            "trimise {}, netrimise {}",
            report.sent.len(),
            report.failed.len()
        );
        log(&tx, &job(), "transmitere automată e-Factura", &detail)?;
        tx.commit()?;
        Ok(())
    }

    /// Writes into the report of a day why its run ended, when the run could not say it.
    pub fn efactura_auto_failed(&mut self, today: NaiveDate, why: &str) -> Result<AutoReport> {
        let kept = self.efactura_auto_reports()?;
        let mut report = kept
            .into_iter()
            .find(|r| r.day == today)
            .unwrap_or(AutoReport {
                day: today,
                ..AutoReport::default()
            });
        report.failed.push((String::new(), why.to_owned()));
        self.keep_auto_report(&report)?;
        Ok(report)
    }

    /// The daily run. Does nothing, and gives `None`, while the option is off, the company
    /// has no connection or access to SPV, or the run of the day is done.
    pub fn efactura_auto_send(
        &mut self,
        company: &Company,
        store: &SpvStore,
        http: &dyn Http,
        today: NaiveDate,
        now: i64,
    ) -> Result<Option<AutoReport>> {
        if company.blocked || !self.efactura_settings()?.auto_send {
            return Ok(None);
        }
        let status = store.status(company)?;
        if !(status.enabled && status.connected) {
            return Ok(None);
        }
        // Only the run of today counts: a run under a wrong clock must not stop the ones
        // before its day. What was sent is kept with each file, not with the run.
        let done = "SELECT 1 FROM efactura_auto_run WHERE day = ?1";
        if self.conn.prepare(done)?.exists([today])? {
            return Ok(None);
        }
        let mut report = AutoReport {
            day: today,
            ..AutoReport::default()
        };
        // Recorded first: a run that breaks off is not started again the same day.
        self.keep_auto_report(&report)?;
        if let Err(error) = self.auto_run(company, store, http, today, now, &mut report) {
            report.failed.push((String::new(), error.to_string()));
        }
        self.keep_auto_report(&report)?;
        Ok(Some(report))
    }

    fn auto_run(
        &mut self,
        company: &Company,
        store: &SpvStore,
        http: &dyn Http,
        today: NaiveDate,
        now: i64,
        report: &mut AutoReport,
    ) -> Result<()> {
        let day = |back| {
            today
                .checked_sub_days(Days::new(back))
                .ok_or(Error::InvalidPeriod)
        };
        let candidates = self.efactura_candidates(day(DAYS_BACK)?, day(1)?, false)?;
        let actor = job();
        let mut left = PER_RUN;
        // Named after what failed now: they wait for a person since before.
        let mut left_out = Vec::new();
        for candidate in candidates {
            if left == 0 {
                break;
            }
            // One invoice at a time, so that a user never waits for the whole run.
            let _turn = store.turn();
            // Off counts at once, and so does what a user did with a file meanwhile.
            if !(self.efactura_settings()?.auto_send && store.enabled(company)?) {
                break;
            }
            let number = candidate.number;
            match self.left_out(candidate.document)? {
                None => {}
                Some(why) => {
                    if !why.is_empty() {
                        left_out.push((number, why.to_owned()));
                    }
                    continue;
                }
            }
            left -= 1;
            let mut client = store.client(company, http, now)?;
            let file = match self.efactura_generate(&actor, company, candidate.document) {
                Ok(file) => file,
                Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error),
                Err(error) => {
                    report.failed.push((number, error.to_string()));
                    continue;
                }
            };
            self.efactura_state(&actor, file.id, "generated", "", RETRY)?;
            // A clear refusal leaves this mark, so the file is tried again; without a clear
            // answer the mark of an unsure upload stays.
            match self.efactura_send(&actor, company, file.id, &mut client) {
                Ok(upload) => report.sent.push((number, upload)),
                // No access or too many calls: the rest would fail too.
                Err(error @ (Error::Refused(_) | Error::Database(_) | Error::Io(_))) => {
                    report.failed.push((number, error.to_string()));
                    break;
                }
                Err(error @ Error::Unanswered(_)) => {
                    let why = format!(
                        "{error}. ANAF poate să fi primit factura: nu se mai trimite singură. \
                         Verificați în SPV și hotărâți din e-Facturi"
                    );
                    report.failed.push((number, why));
                    break;
                }
                Err(error) => report.failed.push((number, error.to_string())),
            }
        }
        report.failed.append(&mut left_out);
        Ok(())
    }

    /// Why the job leaves the invoice of a document, or nothing when it may send it: it has
    /// no file, or one that the job could not send. A file made by hand may have been uploaded
    /// by hand. An invoice with an index of SPV is there already, and the report is silent.
    fn left_out(&self, document: i64) -> Result<Option<&'static str>> {
        let (file, indexed, imported): (Option<(String, String)>, bool, bool) =
            self.conn.query_row(
                "SELECT f.state, f.message, d.spv_id <> '',
                     EXISTS (SELECT 1 FROM import_item WHERE what = 'document' AND record = d.id)
                     AND NOT EXISTS (SELECT 1 FROM shop_order WHERE document = d.id)
                 FROM document d
                 LEFT JOIN efactura_file f ON f.document = d.id WHERE d.id = ?1",
                [document],
                |r| {
                    let state: Option<String> = r.get(0)?;
                    let message: Option<String> = r.get(1)?;
                    Ok((state.zip(message), r.get(2)?, r.get(3)?))
                },
            )?;
        let Some((state, message)) = file else {
            return Ok(if indexed {
                Some("")
            } else if imported && !self.efactura_settings()?.auto_imported {
                Some(
                    "A venit din fișierul altui program, care poate a trimis-o: transmiteți-o din \
                     e-Facturi sau bifați transmiterea facturilor importate",
                )
            } else {
                None
            });
        };
        if state == "generated" && message.starts_with(RETRY) {
            return Ok(None);
        }
        Ok(Some(if message.starts_with(UNSURE) {
            "O transmitere de dinainte nu are un răspuns clar de la ANAF: verificați în SPV și \
             hotărâți din e-Facturi"
        } else if state == "rejected" {
            "A fost respinsă: corectați-o și transmiteți-o din e-Facturi"
        } else {
            "Are un fișier făcut manual, poate încărcat în SPV: programul nu o trimite singur. \
             Verificați în SPV și transmiteți-o din e-Facturi"
        }))
    }

    /// A file that a user takes out may be uploaded by hand: the job leaves it from now on.
    pub fn efactura_taken(&mut self, actor: &Actor, file: i64) -> Result<()> {
        let tx = self.write()?;
        let changed = tx.execute(
            "UPDATE efactura_file SET message = ?3
             WHERE id = ?1 AND state = 'generated' AND message = ?2",
            params![file, RETRY, TAKEN],
        )?;
        if changed > 0 {
            log(
                &tx,
                actor,
                "fișier e-Factura luat manual",
                &file.to_string(),
            )?;
            tx.commit()?;
        }
        Ok(())
    }
}
