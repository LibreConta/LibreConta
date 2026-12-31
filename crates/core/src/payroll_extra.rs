//! What the payroll holds beside its lines: the overtime types of the user, the window of
//! tickets and benefits in kind, the redirection of income tax and the parts of each line.

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::credit_transfer::iban;
use crate::decimal::Percent;
use crate::employee::{text_enum, whole_lei};
use crate::ledger::{Actor, Ledger, log};
use crate::master::{delete_record, required, taken};
use crate::money::Money;
use crate::payroll_setup::rule_amount;
use crate::period::Month;
use crate::{Error, Result};

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};

/// Art. 123^1 (1) Cod fiscal: at most 3.5% of the tax, in hundredths of a percent.
pub(crate) const REDIRECT_LIMIT: i64 = 350;

// The order of the window of the reference program. `Other` is only for what older books hold.
text_enum!(TicketKind {
    Meal = "meal",
    Gift = "gift",
    Holiday = "holiday",
    Nursery = "nursery",
    Cultural = "cultural",
    Benefit = "benefit",
    Mobility = "mobility",
    Sport = "sport",
    Tourism = "tourism",
    Food = "food",
    Lodging = "lodging",
    Others = "others",
    Education = "education",
    Present = "present",
    Aid = "aid",
    Transport = "transport",
    Other = "other"
});
// The holidays of art. 76 (4) a) Cod fiscal: Easter, Christmas and those like them of other
// faiths, 8 March for women, 1 June for the children under age.
text_enum!(Occasion {
    None = "",
    Easter = "easter",
    Christmas = "christmas",
    Faith = "faith",
    Women = "march8",
    Children = "june1"
});

impl TicketKind {
    /// Tickets: they are given as such and not paid in money.
    pub(crate) fn is_voucher(self) -> bool {
        matches!(
            self,
            Self::Meal | Self::Gift | Self::Holiday | Self::Nursery | Self::Cultural | Self::Other
        )
    }

    /// Art. 76 (4^1) Cod fiscal: not taxed, together, up to 33% of the base salary.
    pub(crate) fn within_limit(self) -> bool {
        matches!(
            self,
            Self::Mobility
                | Self::Sport
                | Self::Tourism
                | Self::Food
                | Self::Lodging
                | Self::Others
                | Self::Education
        )
    }

    /// As the reference program, these are only declared: their purchase or payment books them.
    pub(crate) fn is_booked(self) -> bool {
        !matches!(
            self,
            Self::Others | Self::Education | Self::Present | Self::Aid | Self::Transport
        )
    }
}

/// What early education costs above the monthly limit of each child (art. 76 (4^1) i)) is a
/// benefit like any other.
pub(crate) fn education_over(tickets: &[Ticket], month: Month) -> Result<Money> {
    let limit = rule_amount("education_limit", month)?;
    let rows = tickets.iter().filter(|t| t.kind == TicketKind::Education);
    Ok(rows
        .map(|t| Money::from_bani((t.unit - limit).max(Money::ZERO).bani() * i64::from(t.count)))
        .sum())
}

pub(crate) fn ticket_sum(tickets: &[Ticket], wanted: impl Fn(TicketKind) -> bool) -> Money {
    tickets
        .iter()
        .filter(|t| wanted(t.kind))
        .map(|t| Money::from_bani(t.unit.bani().saturating_mul(t.count.into())))
        .sum()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HourKind {
    pub id: i64,
    pub name: String,
    /// Of the value of one hour. Without it only an amount is typed.
    pub percent: Option<Percent>,
    /// `Aplicat la`: the salary with its permanent bonuses, the salary alone, or with no
    /// answer what the company set.
    pub on_bonuses: Option<bool>,
    /// `De noapte`: counted with the night hours and not with the overtime.
    pub at_night: bool,
    /// `Blocat`: not offered on payroll lines any more.
    pub blocked: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LineHour {
    pub kind: i64,
    pub hours: u32,
    /// Replaces the percentage of the type on this line.
    pub percent: Option<Percent>,
    pub amount: Money,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ticket {
    pub kind: TicketKind,
    pub note: String,
    /// For a present: how many people got one, the employee and the children under age.
    pub count: u32,
    pub unit: Money,
    /// The holiday of a present. Without one it is taxed whole.
    pub occasion: Occasion,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Redirect {
    pub employee: i64,
    /// The entity or the scholarship that receives the money.
    pub name: String,
    pub tax_code: String,
    pub iban: String,
    pub percent: Percent,
    /// A fixed amount, still within 3.5% of the tax.
    pub amount: Money,
    pub from: NaiveDate,
    pub to: NaiveDate,
}

/// A ticket and whose it is.
#[derive(Debug, Clone, Serialize)]
pub struct PersonTicket {
    pub employee: i64,
    #[serde(flatten)]
    pub ticket: Ticket,
}

/// One bonus, overtime type, parental allowance or redirection of a payroll line.
#[derive(Debug, Clone, Serialize)]
pub struct Part {
    pub employee: i64,
    pub kind: String,
    pub name: String,
    pub percent: Option<Percent>,
    pub amount: Money,
    /// What the percentage of a permanent bonus was taken of. Payrolls computed before it was
    /// kept do not have it, nor does a fixed amount.
    pub base: Option<Money>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Withheld {
    pub employee: i64,
    pub name: String,
    pub account: String,
    pub from_pay: Money,
    pub from_base: Money,
}

/// A type that is locked stays where it was used, and nowhere else.
pub(crate) fn require_offered(name: &str, blocked: bool) -> Result<()> {
    if blocked {
        return Err(Error::Rule(format!(
            "Tipul „{name}” este blocat în Configurare salarii"
        )));
    }
    Ok(())
}

impl Ledger {
    pub fn hour_kinds(&self) -> Result<Vec<HourKind>> {
        let mut statement = self.conn.prepare(
            "SELECT k.id, k.name, k.percent, b.on_bonuses, k.at_night, k.blocked
                 FROM hour_kind k LEFT JOIN rest_hour_base b ON b.kind = k.id ORDER BY k.id",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(HourKind {
                id: r.get(0)?,
                name: r.get(1)?,
                percent: r.get(2)?,
                on_bonuses: r.get(3)?,
                at_night: r.get(4)?,
                blocked: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_hour_kind(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        kind: &HourKind,
    ) -> Result<HourKind> {
        let tx = self.write()?;
        if let Some(id) = id {
            self.hour_kind_name(id)?;
        }
        if kind
            .percent
            .is_some_and(|p| !(0..=100_000).contains(&p.units()))
        {
            return Err(Error::OutOfRange("Procent"));
        }
        let mut saved = HourKind {
            name: required(&kind.name, "Denumire")?,
            ..kind.clone()
        };
        tx.execute(
            "INSERT INTO hour_kind (id, name, percent, at_night, blocked)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET name = ?2, percent = ?3, at_night = ?4, blocked = ?5",
            params![id, saved.name, saved.percent, saved.at_night, saved.blocked],
        )
        .map_err(taken(&saved.name))?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        tx.execute("DELETE FROM rest_hour_base WHERE kind = ?1", [saved.id])?;
        if let Some(on) = saved.on_bonuses {
            tx.execute(
                "INSERT INTO rest_hour_base VALUES (?1, ?2)",
                params![saved.id, on],
            )?;
        }
        log(&tx, actor, "salvare tip de ore", &saved.name)?;
        tx.commit()?;
        Ok(saved)
    }

    /// A type that a payroll used stays.
    pub fn delete_hour_kind(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (name, _) = self.hour_kind_name(id)?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM hour_kind WHERE id = ?1",
            id,
            "ștergere tip de ore",
            format!("tipul {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn hour_kind_name(&self, id: i64) -> Result<(String, String)> {
        let sql = "SELECT name, name FROM hour_kind WHERE id = ?1";
        self.find(sql, [id], "Tipul de ore")
    }

    pub fn line_hours(&self, payroll: i64, employee: i64) -> Result<Vec<LineHour>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT kind, hours, percent, amount FROM payroll_hour
             WHERE payroll = ?1 AND employee = ?2 ORDER BY kind",
        )?;
        let rows = statement.query_map([payroll, employee], |r| {
            Ok(LineHour {
                kind: r.get(0)?,
                hours: r.get(1)?,
                percent: r.get(2)?,
                amount: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_line_hours(
        &mut self,
        actor: &Actor,
        payroll: i64,
        employee: i64,
        hours: &[LineHour],
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.open_payroll(actor, payroll)?;
        let who = self.employee(employee)?;
        let kinds = self.hour_kinds()?;
        let before = self.line_hours(payroll, employee)?;
        tx.execute(
            "DELETE FROM payroll_hour WHERE payroll = ?1 AND employee = ?2",
            [payroll, employee],
        )?;
        for line in hours {
            if line.hours == 0 && line.amount.is_zero() {
                continue;
            }
            let kind = kinds
                .iter()
                .find(|k| k.id == line.kind)
                .ok_or(Error::UnknownRecord("Tipul de ore"))?;
            if line.hours > 744 {
                return Err(Error::OutOfRange("Ore"));
            }
            if !before.iter().any(|h| h.kind == kind.id) {
                require_offered(&kind.name, kind.blocked)?;
            }
            if line
                .percent
                .is_some_and(|p| !(0..=100_000).contains(&p.units()))
            {
                return Err(Error::OutOfRange("Procent"));
            }
            whole_lei(line.amount, "Suma")?;
            if line.percent.is_some() && kind.percent.is_none() {
                return Err(Error::Invalid(format!(
                    "Tipul de ore {} nu are procent. Ștergeți procentul și scrieți suma",
                    kind.name
                )));
            }
            // A type with a percentage computes its amount from the hours.
            let computed = kind.percent.is_some();
            tx.execute(
                "INSERT INTO payroll_hour VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    payroll,
                    employee,
                    line.kind,
                    line.hours,
                    line.percent,
                    if computed { Money::ZERO } else { line.amount }
                ],
            )?;
        }
        self.recompute_line(&tx, payroll, header.month, &who)?;
        log(&tx, actor, "ore suplimentare", &who.code)?;
        tx.commit()?;
        Ok(())
    }

    pub fn tickets(&self, payroll: i64, employee: i64) -> Result<Vec<Ticket>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT kind, note, count, unit, occasion FROM payroll_ticket
             WHERE payroll = ?1 AND employee = ?2 ORDER BY id",
        )?;
        let rows = statement.query_map([payroll, employee], |r| {
            Ok(Ticket {
                kind: r.get(0)?,
                note: r.get(1)?,
                count: r.get(2)?,
                unit: r.get(3)?,
                occasion: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The tickets of every line, for the list and the print of the payroll.
    pub fn payroll_tickets(&self, payroll: i64) -> Result<Vec<PersonTicket>> {
        let mut all = Vec::new();
        for line in self.payroll_lines(payroll)? {
            let employee = line.employee;
            let mine = self.tickets(payroll, employee)?.into_iter();
            all.extend(mine.map(|ticket| PersonTicket { employee, ticket }));
        }
        Ok(all)
    }

    /// Art. 76 (4) a) Cod fiscal: what the presents of a line leave untaxed. The limit is of
    /// each person and holiday, so what an earlier payroll of the year gave for the same
    /// holiday uses it too.
    pub(crate) fn presents_free(
        &self,
        employee: i64,
        month: Month,
        tickets: &[Ticket],
    ) -> Result<Money> {
        let limit = rule_amount("present_limit", month)?;
        let mut statement = self.conn.prepare_cached(
            "SELECT t.count, t.unit FROM payroll_ticket t JOIN payroll p ON p.id = t.payroll
             WHERE t.employee = ?1 AND t.kind = 'present' AND t.occasion = ?2
                 AND p.month < ?3 AND p.month >= ?4",
        )?;
        let year = format!("{:04}-01", month.year());
        let free = |given: &[(u32, Money)]| -> Money {
            let people = given.iter().map(|g| g.0).max().unwrap_or(0);
            let value = given
                .iter()
                .map(|(count, unit)| Money::from_bani(unit.bani() * i64::from(*count)))
                .sum::<Money>();
            value.min(Money::from_bani(limit.bani() * i64::from(people)))
        };
        let mut total = Money::ZERO;
        for occasion in [
            Occasion::Easter,
            Occasion::Christmas,
            Occasion::Faith,
            Occasion::Women,
            Occasion::Children,
        ] {
            let now: Vec<(u32, Money)> = tickets
                .iter()
                .filter(|t| t.kind == TicketKind::Present && t.occasion == occasion)
                .map(|t| (t.count, t.unit))
                .collect();
            if now.is_empty() {
                continue;
            }
            let before: Vec<(u32, Money)> = statement
                .query_map(params![employee, occasion, month.to_string(), year], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            let all = [before.as_slice(), now.as_slice()].concat();
            total += (free(&all) - free(&before)).max(Money::ZERO);
        }
        Ok(total)
    }

    fn put_tickets(
        &self,
        tx: &rusqlite::Transaction<'_>,
        payroll: i64,
        employee: i64,
        tickets: &[Ticket],
    ) -> Result<()> {
        tx.execute(
            "DELETE FROM payroll_ticket WHERE payroll = ?1 AND employee = ?2",
            [payroll, employee],
        )?;
        for t in tickets {
            if !(1..=1000).contains(&t.count) {
                return Err(Error::OutOfRange("Număr"));
            }
            if t.unit <= Money::ZERO || t.unit.bani() > 100_000_000 {
                return Err(Error::OutOfRange("Valoare unitară"));
            }
            if t.kind != TicketKind::Present && t.occasion != Occasion::None {
                return Err(Error::OutOfRange("Ocazia"));
            }
            tx.execute(
                "INSERT INTO payroll_ticket (payroll, employee, kind, note, count, unit, occasion)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    payroll,
                    employee,
                    t.kind,
                    t.note.trim(),
                    t.count,
                    t.unit,
                    t.occasion
                ],
            )?;
        }
        Ok(())
    }

    pub fn save_tickets(
        &mut self,
        actor: &Actor,
        payroll: i64,
        employee: i64,
        tickets: &[Ticket],
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.open_payroll(actor, payroll)?;
        let who = self.employee(employee)?;
        // An odd first digit of the personal code is a man's.
        let first = who.cnp.bytes().next();
        let man = first.is_some_and(|b| b.is_ascii_digit() && b % 2 == 1);
        if man && tickets.iter().any(|t| t.occasion == Occasion::Women) {
            return Err(Error::Refused(
                "Cadourile de 8 martie sunt neimpozabile numai pentru angajate (art. 76 alin. (4) \
                 lit. a) Cod fiscal). Alegeți altă ocazie sau niciuna",
            ));
        }
        self.put_tickets(&tx, payroll, employee, tickets)?;
        self.recompute_line(&tx, payroll, header.month, &who)?;
        log(&tx, actor, "tichete și avantaje", &who.code)?;
        tx.commit()?;
        Ok(())
    }

    /// Copies the meal tickets of the previous payroll. HG 1045/2018 gives a ticket for a
    /// day worked, so each employee gets one for each day worked in this month.
    pub fn copy_meal_tickets(&mut self, actor: &Actor, payroll: i64) -> Result<usize> {
        let tx = self.write()?;
        let header = self.open_payroll(actor, payroll)?;
        let previous: i64 = tx
            .query_row(
                "SELECT id FROM payroll WHERE month < ?1 ORDER BY month DESC LIMIT 1",
                [header.month.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::Refused("Nu există un stat precedent"))?;
        let mut copied = 0;
        for line in self.payroll_lines(payroll)? {
            let Some(before) = self
                .tickets(previous, line.employee)?
                .into_iter()
                .find(|t| t.kind == TicketKind::Meal)
            else {
                continue;
            };
            let who = self.employee(line.employee)?;
            // For norm 0 the worked days are the hours by 8.
            let days = match who.daily_hours {
                0 => (line.figures.hours + 4) / 8,
                daily => line.figures.hours / daily,
            };
            let mut mine: Vec<Ticket> = self
                .tickets(payroll, line.employee)?
                .into_iter()
                .filter(|t| t.kind != TicketKind::Meal)
                .collect();
            if days > 0 {
                mine.push(Ticket {
                    count: days,
                    ..before
                });
                copied += 1;
            }
            self.put_tickets(&tx, payroll, line.employee, &mine)?;
            self.recompute_line(&tx, payroll, header.month, &who)?;
        }
        log(&tx, actor, "preluare tichete", &header.month.to_string())?;
        tx.commit()?;
        Ok(copied)
    }

    pub fn tax_redirects(&self) -> Result<Vec<Redirect>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT employee, name, tax_code, iban, percent, amount, start, stop
             FROM tax_redirect ORDER BY employee",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(Redirect {
                employee: r.get(0)?,
                name: r.get(1)?,
                tax_code: r.get(2)?,
                iban: r.get(3)?,
                percent: r.get(4)?,
                amount: r.get(5)?,
                from: r.get(6)?,
                to: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// An empty name takes the redirection of the employee away.
    pub fn save_tax_redirect(&mut self, actor: &Actor, redirect: &Redirect) -> Result<()> {
        let tx = self.write()?;
        let who = self.employee(redirect.employee)?;
        tx.execute("DELETE FROM tax_redirect WHERE employee = ?1", [who.id])?;
        if !redirect.name.trim().is_empty() {
            let name = required(&redirect.name, "Beneficiar")?;
            let tax_code = required(&redirect.tax_code, "Cod fiscal")?;
            let account =
                iban(&redirect.iban).ok_or(Error::Refused("Contul IBAN nu este corect"))?;
            if !(0..=REDIRECT_LIMIT).contains(&redirect.percent.units()) {
                return Err(Error::Refused(
                    "Se poate redirecționa cel mult 3,5% din impozit",
                ));
            }
            whole_lei(redirect.amount, "Suma")?;
            if redirect.percent.units() == 0 && redirect.amount.is_zero() {
                return Err(Error::MissingField("Procent sau sumă"));
            }
            // Art. 123^1 (7): valid for at most two fiscal years.
            use chrono::Datelike;
            if redirect.to < redirect.from || redirect.to.year() - redirect.from.year() > 1 {
                return Err(Error::Refused(
                    "Opțiunea este valabilă cel mult doi ani fiscali consecutivi",
                ));
            }
            tx.execute(
                "INSERT INTO tax_redirect VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    who.id,
                    name,
                    tax_code,
                    account,
                    redirect.percent,
                    redirect.amount,
                    redirect.from,
                    redirect.to
                ],
            )?;
        }
        log(&tx, actor, "redirecționare impozit", &who.code)?;
        tx.commit()?;
        Ok(())
    }

    pub fn payroll_parts(&self, payroll: i64) -> Result<Vec<Part>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT p.employee, p.kind, p.name, p.percent, p.amount, p.base FROM payroll_part p
             JOIN employee e ON e.id = p.employee WHERE p.payroll = ?1
             ORDER BY e.code, p.kind, p.name",
        )?;
        let rows = statement.query_map([payroll], |r| {
            Ok(Part {
                employee: r.get(0)?,
                kind: r.get(1)?,
                name: r.get(2)?,
                percent: r.get(3)?,
                amount: r.get(4)?,
                base: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn payroll_withheld(&self, payroll: i64) -> Result<Vec<Withheld>> {
        let mut statement = self.conn.prepare_cached(
            // What is taken off the gross pay is listed like what lowers a base.
            "SELECT r.employee, r.name, r.account, r.from_pay, r.from_base + r.from_gross
             FROM payroll_retention r
             JOIN employee e ON e.id = r.employee WHERE r.payroll = ?1 ORDER BY e.code, r.name",
        )?;
        let rows = statement.query_map([payroll], |r| {
            Ok(Withheld {
                employee: r.get(0)?,
                name: r.get(1)?,
                account: r.get(2)?,
                from_pay: r.get(3)?,
                from_base: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
