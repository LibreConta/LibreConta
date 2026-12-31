//! Prime și alte drepturi of one month: the vacation bonus, the quarterly bonuses and the
//! types that the user adds, each with what is due on it. The payroll adds them to the pay.

use rusqlite::{OptionalExtension, Transaction, params, types::Type};
use serde::{Deserialize, Serialize};

use crate::decimal::Percent;
use crate::employee::whole_lei;
use crate::ledger::{Actor, Ledger, log};
use crate::master::{delete_record, required, taken};
use crate::money::Money;
use crate::payroll_extra::require_offered;
use crate::payroll_setup::ItemRule;
use crate::period::Month;
use crate::{Error, Result};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AwardKind {
    pub id: i64,
    pub name: String,
    pub cas: bool,
    pub cass: bool,
    pub tax: bool,
    pub cam: bool,
    /// Of the salary for the time worked: what a payroll line proposes.
    pub percent: Percent,
    /// `Blocat`: not offered on payroll lines any more.
    pub blocked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Award {
    #[serde(default)]
    pub id: i64,
    pub employee: i64,
    pub month: Month,
    pub kind: i64,
    pub amount: Money,
}

/// An own right on one payroll line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineAward {
    pub kind: i64,
    pub amount: Money,
}

/// An award with what is due on it, as the payroll adds it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Awarded {
    pub employee: i64,
    pub kind: i64,
    pub amount: Money,
    pub rule: ItemRule,
}

impl Ledger {
    pub fn award_kinds(&self) -> Result<Vec<AwardKind>> {
        let mut statement = self.conn.prepare(
            "SELECT id, name, cas, cass, tax, cam, percent, blocked FROM award_kind ORDER BY id",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(AwardKind {
                id: r.get(0)?,
                name: r.get(1)?,
                cas: r.get(2)?,
                cass: r.get(3)?,
                tax: r.get(4)?,
                cam: r.get(5)?,
                percent: r.get(6)?,
                blocked: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_award_kind(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        kind: &AwardKind,
    ) -> Result<AwardKind> {
        let tx = self.write()?;
        if let Some(id) = id {
            self.award_kind_name(id)?;
        }
        if !(0..=100_000).contains(&kind.percent.units()) {
            return Err(Error::OutOfRange("Procent"));
        }
        let mut saved = AwardKind {
            name: required(&kind.name, "Denumire")?,
            ..kind.clone()
        };
        tx.execute(
            "INSERT INTO award_kind (id, name, cas, cass, tax, cam, percent, blocked)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (id) DO UPDATE SET name = ?2, cas = ?3, cass = ?4, tax = ?5, cam = ?6,
                 percent = ?7, blocked = ?8",
            params![
                id,
                saved.name,
                saved.cas,
                saved.cass,
                saved.tax,
                saved.cam,
                saved.percent,
                saved.blocked
            ],
        )
        .map_err(taken(&saved.name))?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(&tx, actor, "salvare tip de drept", &saved.name)?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_award_kind(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (name, _) = self.award_kind_name(id)?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM award_kind WHERE id = ?1",
            id,
            "ștergere tip de drept",
            format!("tipul {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn award_kind_name(&self, id: i64) -> Result<(String, String)> {
        let sql = "SELECT name, name FROM award_kind WHERE id = ?1";
        self.find(sql, [id], "Tipul de drept")
    }

    pub fn awards(&self) -> Result<Vec<Award>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, employee, month, kind, amount FROM award ORDER BY month, employee, kind",
        )?;
        let rows = statement.query_map([], |r| {
            let month: String = r.get(2)?;
            Ok(Award {
                id: r.get(0)?,
                employee: r.get(1)?,
                month: month.parse().map_err(|e: Error| {
                    rusqlite::Error::FromSqlConversionFailure(2, Type::Text, Box::new(e))
                })?,
                kind: r.get(3)?,
                amount: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The month of a validated payroll keeps its awards.
    fn require_unpaid_month(&self, actor: &Actor, month: Month) -> Result<()> {
        self.check_date(actor, month.last_day())?;
        if self
            .conn
            .prepare("SELECT 1 FROM payroll WHERE month = ?1 AND validated")?
            .exists([month.to_string()])?
        {
            return Err(Error::Refused(
                "Statul lunii este validat. Devalidați-l mai întâi",
            ));
        }
        Ok(())
    }

    /// Computes the open payroll of a month again, so it is never validated without a
    /// change of its awards.
    fn refresh_month(&self, tx: &Transaction<'_>, month: Month) -> Result<()> {
        let open: Option<i64> = tx
            .query_row(
                "SELECT id FROM payroll WHERE month = ?1 AND NOT validated",
                [month.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        match open {
            Some(id) => self.load_payroll(tx, id, month),
            None => Ok(()),
        }
    }

    pub fn save_award(&mut self, actor: &Actor, id: Option<i64>, award: &Award) -> Result<Award> {
        let tx = self.write()?;
        let (code, contract): (String, crate::employee::Contract) = self
            .conn
            .query_row(
                "SELECT code, contract FROM employee WHERE id = ?1",
                [award.employee],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|_| Error::UnknownRecord("Salariatul"))?;
        if !contract.is_salary() {
            return Err(Error::Refused("Primele se acordă pe statul de salarii"));
        }
        let kinds = self.award_kinds()?;
        let kind = kinds
            .iter()
            .find(|k| k.id == award.kind)
            .ok_or(Error::UnknownRecord("Tipul de drept"))?;
        let mut moved_from = None;
        let mut same_kind = false;
        if let Some(id) = id {
            let old = self
                .awards()?
                .into_iter()
                .find(|a| a.id == id)
                .ok_or(Error::UnknownRecord("Prima"))?;
            self.require_unpaid_month(actor, old.month)?;
            moved_from = Some(old.month);
            same_kind = old.kind == award.kind;
        }
        if !same_kind {
            require_offered(&kind.name, kind.blocked)?;
        }
        self.require_unpaid_month(actor, award.month)?;
        whole_lei(award.amount, "Suma")?;
        if award.amount.is_zero() {
            return Err(Error::MissingField("Suma"));
        }
        tx.execute(
            "INSERT INTO award VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET employee = ?2, month = ?3, kind = ?4, amount = ?5",
            params![
                id,
                award.employee,
                award.month.to_string(),
                award.kind,
                award.amount
            ],
        )
        .map_err(taken(&code))?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        self.refresh_month(&tx, award.month)?;
        if let Some(month) = moved_from.filter(|&m| m != award.month) {
            self.refresh_month(&tx, month)?;
        }
        log(
            &tx,
            actor,
            "salvare primă",
            &format!("{code} {}", award.month),
        )?;
        tx.commit()?;
        Ok(Award {
            id,
            ..award.clone()
        })
    }

    pub fn delete_award(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let old = self
            .awards()?
            .into_iter()
            .find(|a| a.id == id)
            .ok_or(Error::UnknownRecord("Prima"))?;
        self.require_unpaid_month(actor, old.month)?;
        tx.execute("DELETE FROM award WHERE id = ?1", [id])?;
        self.refresh_month(&tx, old.month)?;
        log(&tx, actor, "ștergere primă", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// The own rights of one payroll line, as its window shows them.
    pub fn line_awards(&self, payroll: i64, employee: i64) -> Result<Vec<LineAward>> {
        let month = self.payroll(payroll)?.month;
        let all = self.awards_of(month)?.into_iter();
        Ok(all
            .filter(|a| a.employee == employee)
            .map(|a| LineAward {
                kind: a.kind,
                amount: a.amount,
            })
            .collect())
    }

    /// Replaces the own rights of one payroll line and computes the line again.
    pub fn save_line_awards(
        &mut self,
        actor: &Actor,
        payroll: i64,
        employee: i64,
        awards: &[LineAward],
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.open_payroll(actor, payroll)?;
        let who = self.employee(employee)?;
        let kinds = self.award_kinds()?;
        let before = self.line_awards(payroll, employee)?;
        let month = header.month.to_string();
        tx.execute(
            "DELETE FROM award WHERE employee = ?1 AND month = ?2",
            params![employee, month],
        )?;
        for award in awards.iter().filter(|a| !a.amount.is_zero()) {
            let kind = kinds
                .iter()
                .find(|k| k.id == award.kind)
                .ok_or(Error::UnknownRecord("Tipul de drept"))?;
            whole_lei(award.amount, "Suma")?;
            if !before.iter().any(|b| b.kind == award.kind) {
                require_offered(&kind.name, kind.blocked)?;
            }
            tx.execute(
                "INSERT INTO award (employee, month, kind, amount) VALUES (?1, ?2, ?3, ?4)",
                params![employee, month, award.kind, award.amount],
            )
            .map_err(taken(&kind.name))?;
        }
        self.recompute_line(&tx, payroll, header.month, &who)?;
        log(&tx, actor, "prime și alte drepturi", &who.code)?;
        tx.commit()?;
        Ok(())
    }

    /// The awards of a month, each with its flags, by employee.
    pub(crate) fn awards_of(&self, month: Month) -> Result<Vec<Awarded>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT a.employee, a.amount, k.cas, k.cass, k.tax, k.cam, a.kind
             FROM award a JOIN award_kind k ON k.id = a.kind WHERE a.month = ?1",
        )?;
        let rows = statement.query_map([month.to_string()], |r| {
            let rule = ItemRule {
                cas: r.get(2)?,
                cass: r.get(3)?,
                tax: r.get(4)?,
                cam: r.get(5)?,
            };
            Ok(Awarded {
                employee: r.get(0)?,
                amount: r.get(1)?,
                kind: r.get(6)?,
                rule,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
