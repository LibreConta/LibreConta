//! "Memento": the user's own deadlines, the permanent alerts and the due invoices.
//! Also the secondary offices ("Filiale") of the company.

use chrono::{Datelike, Days, Months, NaiveDate, Weekday};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::company::has_valid_control_digit;
use crate::document::{Direction, DocumentFilter};
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::master::{delete_record, required, taken};
use crate::vehicle::PaperKind;
use crate::{Error, Result};

/// How long before a due invoice the alert shows; a vehicle paper has its own time.
const WARNING: i64 = 5;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Reminder {
    pub id: i64,
    pub text: String,
    pub due: NaiveDate,
    /// The alert shows from this many days before the date.
    pub warn_days: u32,
    /// "Pregatit": the work is ready, not yet handed in.
    pub prepared: bool,
    pub done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Term {
    #[default]
    Monthly,
    /// In the month after the quarter.
    Quarterly,
    Yearly,
}

impl Term {
    const fn code(self) -> &'static str {
        match self {
            Term::Monthly => "monthly",
            Term::Quarterly => "quarterly",
            Term::Yearly => "yearly",
        }
    }

    fn from_code(code: &str) -> Self {
        match code {
            "quarterly" => Term::Quarterly,
            "yearly" => Term::Yearly,
            _ => Term::Monthly,
        }
    }
}

/// One of the alerts that come back again and again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PermanentAlert {
    pub key: String,
    pub text: String,
    pub term: Term,
    pub day: u32,
    /// Only of a yearly alert.
    pub month: u32,
    pub warn_days: u32,
    pub active: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertSettings {
    pub permanent: Vec<PermanentAlert>,
    pub sales_due: bool,
    pub purchases_due: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Alert {
    /// `reminder`, `declaration`, `sale`, `purchase`, or `anaf` for the yearly certificate.
    pub kind: &'static str,
    pub date: NaiveDate,
    pub text: String,
    /// Negative when the date has passed.
    pub days_left: i64,
    /// The invoice of a `sale` or `purchase` alert, which the user can mark as dealt with.
    pub document: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Branch {
    pub id: i64,
    pub tax_code: String,
    pub address: String,
}

impl Ledger {
    pub fn reminders(&self) -> Result<Vec<Reminder>> {
        let mut statement = self.conn.prepare(
            "SELECT id, text, due, warn_days, done, prepared FROM reminder ORDER BY done, due, id",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(Reminder {
                id: r.get(0)?,
                text: r.get(1)?,
                due: r.get(2)?,
                warn_days: r.get(3)?,
                done: r.get(4)?,
                prepared: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_reminder(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        reminder: &Reminder,
    ) -> Result<Reminder> {
        let mut saved = Reminder {
            text: required(&reminder.text, "Explicație")?,
            ..reminder.clone()
        };
        if saved.text.chars().count() > 500 || saved.warn_days > 3650 {
            return Err(Error::OutOfRange("Memento"));
        }
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO reminder VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (id) DO UPDATE SET (text, due, warn_days, done, prepared)
             = (?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                saved.text,
                saved.due,
                saved.warn_days,
                saved.done,
                saved.prepared
            ],
        )?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(&tx, actor, "memento", &saved.text)?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_reminder(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM reminder WHERE id = ?1",
            id,
            "ștergere memento",
            id.to_string(),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn cleared_alerts(&self) -> Result<Vec<i64>> {
        let kept = self.setting("alert.cleared")?.unwrap_or_default();
        Ok(kept.split(',').filter_map(|id| id.parse().ok()).collect())
    }

    /// The alert of an invoice that the user has dealt with does not come back.
    pub fn clear_alert(&mut self, actor: &Actor, document: i64) -> Result<()> {
        let invoice = self.document(document)?;
        let mut cleared = self.cleared_alerts()?;
        if !cleared.contains(&document) {
            cleared.push(document);
        }
        let text: Vec<String> = cleared.iter().map(i64::to_string).collect();
        let tx = self.write()?;
        put_setting(&tx, "alert.cleared", &text.join(","))?;
        log(&tx, actor, "alertă rezolvată", &invoice.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// Notes the day on which the alerts of due invoices were first switched on.
    pub fn start_invoice_alerts(&mut self, today: NaiveDate) -> Result<()> {
        let settings = self.alert_settings()?;
        if (settings.sales_due || settings.purchases_due) && self.setting("alert.since")?.is_none()
        {
            let tx = self.write()?;
            put_setting(&tx, "alert.since", &today.to_string())?;
            tx.commit()?;
        }
        Ok(())
    }

    pub fn alert_settings(&self) -> Result<AlertSettings> {
        let on = |key: &str| -> Result<bool> { Ok(self.setting(key)?.as_deref() == Some("1")) };
        let mut statement = self.conn.prepare(
            "SELECT key, text, term, day, month, warn_days, active FROM permanent_alert
             ORDER BY position",
        )?;
        let rows = statement.query_map([], |r| {
            let term: String = r.get(2)?;
            Ok(PermanentAlert {
                key: r.get(0)?,
                text: r.get(1)?,
                term: Term::from_code(&term),
                day: r.get(3)?,
                month: r.get(4)?,
                warn_days: r.get(5)?,
                active: r.get(6)?,
            })
        })?;
        Ok(AlertSettings {
            permanent: rows.collect::<rusqlite::Result<_>>()?,
            sales_due: on("alert.sales_due")?,
            purchases_due: on("alert.purchases_due")?,
        })
    }

    /// Changes the permanent alerts that are named; the others stay.
    pub fn save_alert_settings(&mut self, actor: &Actor, settings: &AlertSettings) -> Result<()> {
        let tx = self.write()?;
        for alert in &settings.permanent {
            let text = required(&alert.text, "Text")?;
            let month = match alert.term {
                Term::Yearly if (1..=12).contains(&alert.month) => alert.month,
                Term::Yearly => return Err(Error::OutOfRange("Termen în luna")),
                Term::Monthly | Term::Quarterly => 0,
            };
            if !(1..=31).contains(&alert.day) {
                return Err(Error::OutOfRange("Termen în ziua"));
            }
            if alert.warn_days > 3650 || text.chars().count() > 500 {
                return Err(Error::OutOfRange("Memento"));
            }
            tx.execute(
                "UPDATE permanent_alert SET text = ?2, term = ?3, day = ?4, month = ?5,
                     warn_days = ?6, active = ?7 WHERE key = ?1",
                params![
                    alert.key,
                    text,
                    alert.term.code(),
                    alert.day,
                    month,
                    alert.warn_days,
                    alert.active
                ],
            )?;
        }
        let flag = |on: bool| if on { "1" } else { "0" };
        put_setting(&tx, "alert.sales_due", flag(settings.sales_due))?;
        put_setting(&tx, "alert.purchases_due", flag(settings.purchases_due))?;
        log(&tx, actor, "alerte", "")?;
        tx.commit()?;
        Ok(())
    }

    /// The first day of a permanent alert from `today` on.
    fn next_term(&self, alert: &PermanentAlert, today: NaiveDate) -> Result<Option<NaiveDate>> {
        // From the month before: its day can move into this month.
        let start = today
            .with_day(1)
            .and_then(|d| d.checked_sub_months(Months::new(1)))
            .ok_or(Error::InvalidPeriod)?;
        for ahead in 0..=14 {
            let first = start
                .checked_add_months(Months::new(ahead))
                .ok_or(Error::InvalidPeriod)?;
            let wanted = match alert.term {
                Term::Monthly => true,
                Term::Quarterly => matches!(first.month(), 1 | 4 | 7 | 10),
                Term::Yearly => first.month() == alert.month,
            };
            if !wanted {
                continue;
            }
            let last = first
                .checked_add_months(Months::new(1))
                .and_then(|d| d.pred_opt())
                .ok_or(Error::InvalidPeriod)?;
            let day = first.with_day(alert.day).unwrap_or(last);
            let day = self.working_day_from(day)?;
            if day >= today {
                return Ok(Some(day));
            }
        }
        Ok(None)
    }

    fn working_day_from(&self, mut day: NaiveDate) -> Result<NaiveDate> {
        loop {
            let holidays = self.holidays(day.year())?;
            let free = holidays.iter().find(|h| h.date == day).map_or_else(
                || matches!(day.weekday(), Weekday::Sat | Weekday::Sun),
                |h| h.free,
            );
            if !free {
                return Ok(day);
            }
            day = day.succ_opt().ok_or(Error::InvalidPeriod)?;
        }
    }

    /// What needs attention on a day, the nearest date first.
    pub fn alerts(&self, today: NaiveDate) -> Result<Vec<Alert>> {
        let soon = today
            .checked_add_days(Days::new(WARNING.unsigned_abs()))
            .ok_or(Error::InvalidPeriod)?;
        let alert = |kind, date: NaiveDate, text: String| Alert {
            kind,
            date,
            text,
            days_left: (date - today).num_days(),
            document: None,
        };
        let mut alerts: Vec<Alert> = self
            .reminders()?
            .into_iter()
            .filter(|r| !r.done && (r.due - today).num_days() <= i64::from(r.warn_days))
            .map(|r| alert("reminder", r.due, r.text))
            .collect();
        let settings = self.alert_settings()?;
        for permanent in settings.permanent.iter().filter(|a| a.active) {
            if let Some(day) = self.next_term(permanent, today)?
                && (day - today).num_days() <= i64::from(permanent.warn_days)
            {
                alerts.push(alert("declaration", day, permanent.text.clone()));
            }
        }
        for instrument in self.instrument_alerts(today)? {
            let text = format!(
                "Scadență cec / BO {} {}, {} lei",
                instrument.number, instrument.partner_name, instrument.amount
            );
            alerts.push(alert("instrument", instrument.due, text));
        }
        // A paper of a vehicle raises its alarm as soon as it is entered and expires soon.
        let paper_soon = today
            .checked_add_days(Days::new(crate::vehicle::WARNING_DAYS))
            .ok_or(Error::InvalidPeriod)?;
        let papers: Vec<(String, String, NaiveDate)> = {
            let mut statement = self.conn.prepare(
                "SELECT v.registration, p.kind, max(p.valid_until) FROM vehicle_paper p
                 JOIN vehicle v ON v.id = p.vehicle GROUP BY p.vehicle, p.kind
                 HAVING max(p.valid_until) <= ?1",
            )?;
            let rows =
                statement.query_map([paper_soon], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (registration, kind, date) in papers {
            let kind = PaperKind::from_code(&kind);
            if !matches!(kind, PaperKind::Other | PaperKind::Repair) {
                let text = format!("{registration}: {}", kind.label());
                alerts.push(alert("vehicle", date, text));
            }
        }
        for lot in self.expiring_lots(today)? {
            let state = if lot.expiry < today {
                "a expirat"
            } else {
                "expiră"
            };
            let text = format!(
                "Lotul {} ({}) {state} la {}. Stoc curent {}. {}",
                lot.code,
                lot.item,
                lot.expiry.format("%d.%m.%Y"),
                lot.left,
                lot.notes
            );
            let text = text.trim_end().to_owned();
            alerts.push(alert("lot", lot.expiry, text));
        }
        // What fell due before the alerts were switched on is not listed, as in the reference program.
        let since: Option<NaiveDate> = self
            .setting("alert.since")?
            .and_then(|text| text.parse().ok());
        let cleared = self.cleared_alerts()?;
        for (wanted, direction, kind, what) in [
            (settings.sales_due, Direction::Out, "sale", "De încasat"),
            (
                settings.purchases_due,
                Direction::In,
                "purchase",
                "De plătit",
            ),
        ] {
            if !wanted {
                continue;
            }
            let filter = DocumentFilter {
                validated: Some(true),
                ..DocumentFilter::default()
            };
            for document in self.documents(direction, &filter)? {
                let due = document.header.due.unwrap_or(document.header.date);
                let past = since.is_some_and(|since| due < since);
                if document.unpaid.bani() > 0
                    && due <= soon
                    && !past
                    && !cleared.contains(&document.id)
                {
                    let text = format!(
                        "{what}: {} {}, {} lei",
                        document.partner_name, document.header.number, document.unpaid
                    );
                    alerts.push(Alert {
                        document: Some(document.id),
                        ..alert(kind, due, text)
                    });
                }
            }
        }
        alerts.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.text.cmp(&b.text)));
        Ok(alerts)
    }

    pub fn branches(&self) -> Result<Vec<Branch>> {
        let mut statement = self
            .conn
            .prepare("SELECT id, tax_code, address FROM branch ORDER BY tax_code")?;
        let rows = statement.query_map([], |r| {
            Ok(Branch {
                id: r.get(0)?,
                tax_code: r.get(1)?,
                address: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_branch(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        branch: &Branch,
    ) -> Result<Branch> {
        let tax_code: String = branch
            .tax_code
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        if tax_code.is_empty() {
            return Err(Error::MissingField("Cod fiscal"));
        }
        // A branch is a unit of the company, so its code is a Romanian one; the reference program refuses
        // a wrong one too.
        if !has_valid_control_digit(&tax_code) {
            return Err(Error::Invalid(format!(
                "Cod fiscal incorect: {tax_code} (cifra de control)"
            )));
        }
        let mut saved = Branch {
            tax_code,
            ..branch.clone()
        };
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO branch VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET (tax_code, address) = (?2, ?3)",
            params![id, saved.tax_code, saved.address],
        )
        .map_err(taken(&saved.tax_code))?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(&tx, actor, "filială", &saved.tax_code)?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_branch(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM branch WHERE id = ?1",
            id,
            "ștergere filială",
            "filiala".to_owned(),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The branch of each employee that has one.
    pub fn employee_branches(&self) -> Result<Vec<(i64, i64)>> {
        let mut statement = self
            .conn
            .prepare("SELECT employee, branch FROM employee_branch ORDER BY employee")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Empty for the head office.
    pub fn set_employee_branch(
        &mut self,
        actor: &Actor,
        employee: i64,
        branch: Option<i64>,
    ) -> Result<()> {
        let tx = self.write()?;
        let (code, name) = self.find(
            "SELECT code, name FROM employee WHERE id = ?1",
            [employee],
            "Salariatul",
        )?;
        tx.execute(
            "DELETE FROM employee_branch WHERE employee = ?1",
            [employee],
        )?;
        if let Some(branch) = branch {
            self.find(
                "SELECT tax_code, address FROM branch WHERE id = ?1",
                [branch],
                "Filiala",
            )?;
            tx.execute(
                "INSERT INTO employee_branch VALUES (?1, ?2)",
                [employee, branch],
            )?;
        }
        log(
            &tx,
            actor,
            "filiala salariatului",
            &format!("{code} {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }
}
