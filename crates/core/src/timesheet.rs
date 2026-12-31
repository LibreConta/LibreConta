//! Pontaj, `Foaie colectivă de prezență`: the days of a payroll month for each person. The
//! sheet is kept with the payroll and can be typed over; `Actualizare date` makes it again
//! from the payroll. It changes nothing in the pay.
//!
//! A day holds a mark: the hours worked (`8`), a leave code (`CO`, which stands for the hours
//! of the norm), or both (`5N`: five hours worked and the rest of the norm missed). Every
//! total is counted from the marks, so the sheet cannot contradict itself.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate, Weekday};
use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};

use crate::decimal::Decimal;
use crate::employee::{Employee, LeaveKind};
use crate::ledger::{Actor, Ledger, log};
use crate::master::{required, taken};
use crate::payroll::PayrollLine;
use crate::period::Month;
use crate::sick::SickLeave;
use crate::{Error, Result};

/// Hours with two decimals: a fifth of a day of eight hours is 1.6.
pub type Hours = Decimal<2>;

/// The codes of the time not worked. The first ten are the columns of the reference program; the others get
/// a column when somebody has them.
pub const SHEET_CODES: [(&str, &str); 16] = [
    ("IN", "întreruperi"),
    ("CO", "concediu de odihnă"),
    ("BO", "boală obișnuită"),
    ("BP", "boală profesională"),
    ("AM", "accident de muncă"),
    ("M", "maternitate"),
    ("CFP", "concediu fără plată"),
    ("N", "absențe nemotivate"),
    ("PRM", "program redus, maternitate"),
    ("PRB", "program redus, boală"),
    ("CM", "îngrijirea unui bolnav"),
    ("ST", "șomaj tehnic"),
    ("CCC", "concediu pentru creșterea copilului"),
    ("ZLP", "zile libere pentru părinți"),
    ("RT", "timp de lucru redus"),
    ("S", "contract suspendat"),
];
/// Outside the contract.
const AWAY: &str = "-";
/// Present, for a norm by month: the hours of the day are to be typed.
const PRESENT: &str = "P";
const DAY: i64 = 24 * 100;

/// One person of the sheet, as it is typed and kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SheetRow {
    pub id: i64,
    pub employee: Option<i64>,
    pub code: String,
    pub name: String,
    pub first_name: String,
    pub job: String,
    pub work_point: String,
    pub start_hour: String,
    pub end_hour: String,
    /// The hours of a day.
    pub norm: u32,
    /// One mark for each day of the month.
    pub days: Vec<String>,
    /// Among the hours worked or beside them, as the payroll has them: never added again.
    pub overtime: u32,
    pub night: u32,
    /// Changed by hand since it was made from the payroll.
    pub typed: bool,
}

/// What the marks of one person, or of all, add up to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SheetTotals {
    pub worked: Hours,
    pub overtime: u32,
    pub night: u32,
    pub saturday: Hours,
    pub sunday: Hours,
    pub missed: Hours,
    /// The hours of each code that somebody has.
    pub codes: BTreeMap<&'static str, Hours>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TimesheetRow {
    #[serde(flatten)]
    pub row: SheetRow,
    pub totals: SheetTotals,
}

#[derive(Debug, Clone, Serialize)]
pub struct Timesheet {
    pub month: Month,
    /// False for a sheet that was not kept yet: what `Actualizare date` would make.
    pub stored: bool,
    /// The days of the month on which nobody has to work.
    pub free: Vec<bool>,
    pub rows: Vec<TimesheetRow>,
    pub totals: SheetTotals,
    /// Where the sheet and the payroll do not have the same hours.
    pub notes: Vec<String>,
}

/// One day read from its mark: the hours worked, and the code with the hours missed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mark {
    worked: i64,
    missed: Option<(&'static str, i64)>,
}

fn shown(hours: i64) -> String {
    let text = Hours::from_units(hours).to_string();
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() { "0" } else { text }.to_owned()
}

/// Reads a mark and gives it as it is kept.
fn read_mark(text: &str, norm: u32) -> Result<(String, Mark)> {
    let wrong = || {
        Error::Rule(format!(
            "Ziua „{text}”: scrieți orele lucrate (8), un cod (CO) sau amândouă (5N)"
        ))
    };
    let text = text.trim().to_uppercase().replace(',', ".");
    let nothing = Mark {
        worked: 0,
        missed: None,
    };
    if text.is_empty() || text == AWAY || text == PRESENT {
        return Ok((text, nothing));
    }
    let split = text
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(text.len());
    let (hours, code) = text.split_at(split);
    let worked = match hours {
        "" => 0,
        hours => hours.parse::<Hours>().map_err(|_| wrong())?.units(),
    };
    if !(0..=DAY).contains(&worked) {
        return Err(Error::OutOfRange("Ore pe zi"));
    }
    let code = code.trim();
    if code.is_empty() {
        // An empty day and a day with no hours are the same.
        let kept = if worked == 0 {
            String::new()
        } else {
            shown(worked)
        };
        return Ok((
            kept,
            Mark {
                worked,
                missed: None,
            },
        ));
    }
    let known = SHEET_CODES.iter().find(|c| c.0 == code).ok_or_else(wrong)?;
    let whole = i64::from(norm) * 100;
    if worked > 0 && worked >= whole {
        return Err(Error::Rule(format!(
            "Ziua „{text}”: orele lucrate acoperă norma de {norm} ore, deci nu mai rămân ore pentru cod"
        )));
    }
    let kept = match worked {
        0 => known.0.to_owned(),
        worked => format!("{}{}", shown(worked), known.0),
    };
    let missed = Some((known.0, whole - worked));
    Ok((kept, Mark { worked, missed }))
}

/// The mark of a day of another program, or nothing when it means nothing here.
pub(crate) fn known_mark(text: &str, norm: u32) -> Option<String> {
    read_mark(text, norm).ok().map(|(kept, _)| kept)
}

fn calendar(month: Month) -> Vec<NaiveDate> {
    month
        .first_day()
        .iter_days()
        .take_while(|d| *d <= month.last_day())
        .collect()
}

fn totals(row: &SheetRow, month: Month) -> Result<SheetTotals> {
    let mut sums = [0; 4];
    let mut codes: BTreeMap<&'static str, i64> = BTreeMap::new();
    for (day, mark) in calendar(month).into_iter().zip(&row.days) {
        let (_, mark) = read_mark(mark, row.norm)?;
        sums[0] += mark.worked;
        match day.weekday() {
            Weekday::Sat => sums[1] += mark.worked,
            Weekday::Sun => sums[2] += mark.worked,
            _ => {}
        }
        if let Some((code, hours)) = mark.missed {
            sums[3] += hours;
            *codes.entry(code).or_default() += hours;
        }
    }
    let [worked, saturday, sunday, missed] = sums.map(Hours::from_units);
    Ok(SheetTotals {
        worked,
        overtime: row.overtime,
        night: row.night,
        saturday,
        sunday,
        missed,
        codes: codes
            .into_iter()
            .map(|(code, hours)| (code, Hours::from_units(hours)))
            .collect(),
    })
}

fn sum(rows: &[TimesheetRow]) -> SheetTotals {
    let add = |pick: fn(&SheetTotals) -> Hours| {
        Hours::from_units(rows.iter().map(|r| pick(&r.totals).units()).sum())
    };
    let mut codes: BTreeMap<&'static str, Hours> = BTreeMap::new();
    for (code, hours) in rows.iter().flat_map(|r| &r.totals.codes) {
        let all = codes.entry(code).or_insert(Hours::ZERO);
        *all = Hours::from_units(all.units() + hours.units());
    }
    SheetTotals {
        worked: add(|t| t.worked),
        overtime: rows.iter().map(|r| r.totals.overtime).sum(),
        night: rows.iter().map(|r| r.totals.night).sum(),
        saturday: add(|t| t.saturday),
        sunday: add(|t| t.sunday),
        missed: add(|t| t.missed),
        codes,
    }
}

/// The mark of a day of medical leave. With code 10 the person works three quarters of the
/// day, with code 11 the whole day at another place (OUG 158/2005 art. 18 and 19).
fn sick_mark(leave: &SickLeave, norm: u32) -> String {
    match leave.code.as_str() {
        "02" | "03" => "AM".to_owned(),
        "04" => "BP".to_owned(),
        "08" | "15" => "M".to_owned(),
        "09" | "17" | "91" | "92" => "CM".to_owned(),
        "10" => part_of_day(norm, 75, "PRB"),
        "11" => full_day(norm),
        _ => "BO".to_owned(),
    }
}

fn leave_mark(kind: LeaveKind, norm: u32) -> String {
    match kind {
        LeaveKind::Annual => "CO".to_owned(),
        LeaveKind::Unpaid => "CFP".to_owned(),
        LeaveKind::Suspension => "S".to_owned(),
        LeaveKind::Technical | LeaveKind::TechnicalOug30 => "ST".to_owned(),
        LeaveKind::ChildCare => "CCC".to_owned(),
        LeaveKind::Parental => "ZLP".to_owned(),
        LeaveKind::Reduced50 => part_of_day(norm, 50, "RT"),
        LeaveKind::Reduced80 => part_of_day(norm, 20, "RT"),
    }
}

/// `percent` of the day is worked and the code has the rest.
fn part_of_day(norm: u32, percent: i64, code: &str) -> String {
    match i64::from(norm) * percent {
        0 => code.to_owned(),
        worked => format!("{}{code}", shown(worked)),
    }
}

fn full_day(norm: u32) -> String {
    match norm {
        0 => PRESENT.to_owned(),
        norm => norm.to_string(),
    }
}

/// Own hours, or those of the settings.
fn or_default(own: &str, common: &str) -> String {
    if own.is_empty() { common } else { own }.to_owned()
}

impl Ledger {
    /// The kept sheet of a payroll, or what it would start with.
    pub fn timesheet(&self, payroll: i64) -> Result<Timesheet> {
        let month = self.payroll(payroll)?.month;
        let mut statement = self
            .conn
            .prepare_cached("SELECT * FROM timesheet_row WHERE payroll = ?1 ORDER BY code, id")?;
        let kept: Vec<SheetRow> = statement
            .query_map([payroll], |r| {
                Ok(SheetRow {
                    id: r.get("id")?,
                    employee: r.get("employee")?,
                    code: r.get("code")?,
                    name: r.get("name")?,
                    first_name: r.get("first_name")?,
                    job: r.get("job")?,
                    work_point: r.get("work_point")?,
                    start_hour: r.get("start_hour")?,
                    end_hour: r.get("end_hour")?,
                    norm: r.get("norm")?,
                    days: r
                        .get::<_, String>("days")?
                        .split('|')
                        .map(str::to_owned)
                        .collect(),
                    overtime: r.get("overtime")?,
                    night: r.get("night")?,
                    typed: r.get("typed")?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let lines = self.payroll_lines(payroll)?;
        let stored = !kept.is_empty();
        let kept = if stored {
            kept
        } else {
            self.sheet_of_payroll(payroll, month, &lines)?
        };
        let rows = kept
            .into_iter()
            .map(|row| {
                let totals = totals(&row, month)?;
                Ok(TimesheetRow { row, totals })
            })
            .collect::<Result<Vec<_>>>()?;
        let working = self.working_days(month)?;
        Ok(Timesheet {
            month,
            stored,
            free: calendar(month)
                .iter()
                .map(|d| !working.contains(d))
                .collect(),
            notes: compare(&rows, &lines),
            totals: sum(&rows),
            rows,
        })
    }

    /// The rows that the payroll, the leaves and the calendar give.
    fn sheet_of_payroll(
        &self,
        payroll: i64,
        month: Month,
        lines: &[PayrollLine],
    ) -> Result<Vec<SheetRow>> {
        let working = self.working_days(month)?;
        let leaves = self.leaves()?;
        let sick = self.sick_leaves()?;
        let options = self.payroll_options()?;
        let kinds = self.hour_kinds()?;
        let mut rows = Vec::new();
        for line in lines {
            let who = self.employee(line.employee)?;
            let norm = line.figures.norm;
            let mark = |day: NaiveDate| -> String {
                let employed =
                    who.hired.is_some_and(|h| h <= day) && who.last_day.is_none_or(|l| day <= l);
                if !employed {
                    return AWAY.to_owned();
                }
                if !working.contains(&day) {
                    return String::new();
                }
                let ill = sick.iter().find(|s| {
                    s.employee == who.id
                        && s.from.is_some_and(|f| f <= day)
                        && s.to.is_some_and(|t| day <= t)
                });
                if let Some(leave) = ill {
                    return sick_mark(leave, norm);
                }
                let away = leaves
                    .iter()
                    .find(|l| l.employee == who.id && (l.from..=l.to).contains(&day));
                away.map_or_else(|| full_day(norm), |l| leave_mark(l.kind, norm))
            };
            let days = calendar(month).into_iter().map(mark).collect();
            let typed = self.line_hours(payroll, who.id)?;
            let own = |at_night: bool| -> u32 {
                let of_kind = |id: i64| {
                    let mut all = kinds.iter();
                    all.any(|k| k.id == id && k.at_night == at_night)
                };
                let hours = typed.iter().filter(|h| of_kind(h.kind));
                hours.map(|h| h.hours).sum()
            };
            let input = &line.input;
            rows.push(SheetRow {
                id: 0,
                employee: Some(who.id),
                start_hour: or_default(&who.start_hour, &options.start_hour),
                end_hour: or_default(&who.end_hour, &options.end_hour),
                code: who.code,
                name: who.name,
                first_name: who.first_name,
                job: who.job,
                work_point: who.work_point,
                norm,
                days,
                overtime: (input.overtime_1 + input.overtime_2 + own(false)).min(744),
                night: (input.night_hours + own(true)).min(744),
                typed: false,
            });
        }
        Ok(rows)
    }

    /// `Actualizare date`: makes the sheet again from the payroll, over what was typed.
    pub fn refresh_timesheet(&mut self, actor: &Actor, payroll: i64) -> Result<Timesheet> {
        let tx = self.write()?;
        let month = self.payroll(payroll)?.month;
        let rows = self.sheet_of_payroll(payroll, month, &self.payroll_lines(payroll)?)?;
        tx.execute("DELETE FROM timesheet_row WHERE payroll = ?1", [payroll])?;
        for row in &rows {
            put_row(&tx, payroll, None, row)?;
        }
        log(&tx, actor, "actualizare pontaj", &month.to_string())?;
        tx.commit()?;
        self.timesheet(payroll)
    }

    /// Adds a person to the sheet, or changes a row of it. The sheet does not touch the pay,
    /// so that of a validated payroll can be changed too.
    pub fn save_timesheet_row(
        &mut self,
        actor: &Actor,
        payroll: i64,
        id: Option<i64>,
        row: &SheetRow,
    ) -> Result<SheetRow> {
        let tx = self.write()?;
        let month = self.payroll(payroll)?.month;
        if let Some(id) = id {
            self.require_sheet_row(payroll, id)?;
        }
        let mut saved = SheetRow {
            typed: true,
            ..row.clone()
        };
        if let Some(employee) = saved.employee {
            let who: Employee = self.employee(employee)?;
            (saved.code, saved.name, saved.first_name) = (who.code, who.name, who.first_name);
        }
        saved.name = required(&saved.name, "Nume")?;
        if saved.norm > 24 {
            return Err(Error::OutOfRange("Norma pe zi"));
        }
        if saved.overtime > 744 || saved.night > 744 {
            return Err(Error::OutOfRange("Ore"));
        }
        for hour in [&saved.start_hour, &saved.end_hour] {
            if !hour.is_empty() && chrono::NaiveTime::parse_from_str(hour, "%H:%M").is_err() {
                return Err(Error::Refused("Ora se scrie în forma 08:30"));
            }
        }
        if saved.days.len() != calendar(month).len() {
            return Err(Error::OutOfRange("Zilele lunii"));
        }
        for day in &mut saved.days {
            *day = read_mark(day, saved.norm)?.0;
        }
        put_row(&tx, payroll, id, &saved).map_err(|error| match error {
            Error::Database(error) => taken(&saved.name)(error),
            other => other,
        })?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(
            &tx,
            actor,
            "modificare pontaj",
            &format!("{month} {}", saved.code),
        )?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_timesheet_row(&mut self, actor: &Actor, payroll: i64, id: i64) -> Result<()> {
        let tx = self.write()?;
        let month = self.payroll(payroll)?.month;
        let code = self.require_sheet_row(payroll, id)?;
        tx.execute("DELETE FROM timesheet_row WHERE id = ?1", [id])?;
        log(
            &tx,
            actor,
            "ștergere din pontaj",
            &format!("{month} {code}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The code of the person on a row of this payroll.
    fn require_sheet_row(&self, payroll: i64, id: i64) -> Result<String> {
        let sql = "SELECT code, name FROM timesheet_row WHERE id = ?1 AND payroll = ?2";
        Ok(self.find(sql, [id, payroll], "Linia din pontaj")?.0)
    }
}

pub(crate) fn put_row(
    tx: &Transaction<'_>,
    payroll: i64,
    id: Option<i64>,
    row: &SheetRow,
) -> Result<()> {
    tx.execute(
        "INSERT INTO timesheet_row VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12,
             ?13, ?14, ?15)
         ON CONFLICT (id) DO UPDATE SET (employee, code, name, first_name, job, work_point,
             start_hour, end_hour, norm, days, overtime, night, typed)
         = (?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            id,
            payroll,
            row.employee,
            row.code.trim(),
            row.name.trim(),
            row.first_name.trim(),
            row.job.trim(),
            row.work_point.trim(),
            row.start_hour.trim(),
            row.end_hour.trim(),
            row.norm,
            row.days.join("|"),
            row.overtime,
            row.night,
            row.typed
        ],
    )?;
    Ok(())
}

/// Hours of the payroll that no day of the sheet shows, such as unpaid leave that was typed
/// on the line without its days.
fn compare(rows: &[TimesheetRow], lines: &[PayrollLine]) -> Vec<String> {
    let mut notes = Vec::new();
    for sheet in rows {
        let row = &sheet.row;
        let Some(line) = lines.iter().find(|l| Some(l.employee) == row.employee) else {
            continue;
        };
        let (paid, here) = (i64::from(line.figures.hours) * 100, sheet.totals.worked);
        // A shorter day is rounded to whole hours in the payroll.
        if (paid - here.units()).abs() < 100 {
            continue;
        }
        let who = format!("{} {}", row.name, row.first_name);
        // What was typed over is left as it is.
        let end = match (row.typed, row.norm) {
            (true, _) => "",
            (false, 0) => ". Norma este pe lună: scrieți orele pe zile",
            (false, _) => ". Scrieți pe zile ce lipsește (de exemplu CFP sau N)",
        };
        notes.push(format!(
            "{who}: {} ore lucrate în stat și {} pe foaie{end}",
            line.figures.hours,
            shown(here.units())
        ));
    }
    notes
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_holds_hours_a_code_or_both() {
        let read = |text: &str| {
            let (kept, mark) = read_mark(text, 8).unwrap();
            (kept, mark.worked, mark.missed)
        };
        assert_eq!(read(" 8 "), ("8".into(), 800, None));
        assert_eq!(read("7,50"), ("7.5".into(), 750, None));
        assert_eq!(read("0"), (String::new(), 0, None));
        assert_eq!(read("10"), ("10".into(), 1_000, None));
        assert_eq!(read("co"), ("CO".into(), 0, Some(("CO", 800))));
        assert_eq!(read("5 n"), ("5N".into(), 500, Some(("N", 300))));
        assert_eq!(read("1.6rt"), ("1.6RT".into(), 160, Some(("RT", 640))));
        assert_eq!(read("-"), ("-".into(), 0, None));
        for wrong in ["25", "8CO", "XY", "5.5.5", "N5", "|"] {
            assert!(read_mark(wrong, 8).is_err(), "{wrong}");
        }
    }
}
