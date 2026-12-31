//! The company itself, its accounts, opening balances and journal, and the closed months.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use rusqlite::{Transaction, params};

use super::read::{RATE_PLACES, Record, Source};
use super::{Found, Made, Taking, digits};
use crate::account::Symbol;
use crate::company::Company;
use crate::ledger::put_setting;
use crate::money::Money;
use crate::period::Month;
use crate::{Error, Result};

/// The entry that opens the books in the old program; here the opening balances do it.
const OPENING: &str = "Preluare";

/// The kinds of entries as they are written here.
fn kind(old: &str) -> &str {
    match old {
        "Intrari" => "Intrări",
        "Iesiri" => "Ieșiri",
        "Inchidere" => "Închidere",
        "Casa - valuta" => "Casa - valută",
        "Banca - valuta" => "Banca - valută",
        "Deconturi - valuta" => "Deconturi - valută",
        "TVA - plata" => "TVA - plată",
        "TVA - incasare" => "TVA - încasare",
        other => other,
    }
}

/// Months from 1 to 12 and a year of the closing table.
pub(super) fn month_of(record: &Record, month: &str, year: &str) -> Option<Month> {
    let number = u32::try_from(record.int(month)).ok()?;
    Month::new(i32::try_from(record.int(year)).ok()?, number).ok()
}

/// The fiscal code that the books themselves name.
pub(super) fn tax_code(source: &Source) -> Result<String> {
    let mut code = String::new();
    source.read("SOCIET", |r| {
        code = r.text("CODF_S");
        Ok(())
    })?;
    Ok(code)
}

/// The company as its own settings and the list of the companies describe it.
pub(super) fn company(source: &Source, found: &Found) -> Result<Company> {
    let mut company = Company {
        name: found.name.clone(),
        tax_code: digits(&found.tax_code),
        ..Company::default()
    };
    source.read("SOCIET", |r| {
        if company.tax_code.is_empty() {
            company.tax_code = digits(&r.text("CODF_S"));
        }
        company.caen = r.text("COD_CAEN");
        company.share_capital = r.text("CAP_SOC");
        company.county = r.text("JUDET");
        company.city = r.text("LOCALITATE");
        company.street = r.text("STRADA");
        company.number = r.text("NR");
        company.block = r.text("BL");
        company.staircase = r.text("SC");
        company.floor = r.text("ET");
        company.apartment = r.text("AP");
        company.iban_1 = r.text("C1");
        company.bank_1 = r.text("B1");
        company.branch_1 = r.text("F1");
        company.iban_2 = r.text("C2");
        company.bank_2 = r.text("B2");
        company.branch_2 = r.text("F2");
        Ok(())
    })?;
    if company.name.is_empty() {
        company.name = format!("Societatea {}", found.code);
    }
    Ok(company)
}

/// Takes the triggers of the history away and gives the commands that bring them back.
pub(super) fn pause_history(tx: &Transaction<'_>) -> Result<Vec<String>> {
    let triggers: Vec<(String, String)> = tx
        .prepare(
            "SELECT name, sql FROM sqlite_schema WHERE type = 'trigger' AND name LIKE 'history_%'",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (name, _) in &triggers {
        tx.execute_batch(&format!("DROP TRIGGER \"{name}\""))?;
    }
    Ok(triggers.into_iter().map(|t| t.1).collect())
}

/// One row of the old journal.
struct Line {
    note: i64,
    position: i64,
    date: NaiveDate,
    document: String,
    debit: String,
    credit: String,
    amount: Money,
    explanation: String,
    kind: String,
    origin: String,
    currency: String,
    foreign: i64,
    rate: i64,
}

impl Taking<'_> {
    pub(super) fn books(&mut self) -> Result<()> {
        self.settings()?;
        self.accounts()?;
        self.journal()?;
        self.closings()
    }

    fn settings(&mut self) -> Result<()> {
        let tx = self.tx;
        self.source.read("SOCIET", |r| {
            if let Some(day) = r.date("DATA_PREL").filter(|_| r.flag("PRELUAT")) {
                put_setting(tx, "start_month", &Month::of(day).next().to_string())?;
            }
            let vat = match r.int("PLATA_TVA") {
                2 => "quarterly",
                3 => "none",
                _ => "monthly",
            };
            put_setting(tx, "vat", vat)?;
            let closing = if r.int("T_INCH") == 2 {
                "quarterly"
            } else {
                "monthly"
            };
            put_setting(tx, "result_closing", closing)?;
            let cumulated = if r.flag("IS_GV_CUM") { "1" } else { "0" };
            put_setting(tx, "cumulated_markup", cumulated)
        })?;
        Ok(())
    }

    /// The symbol of an account, which exists here from now on.
    pub(super) fn account(&mut self, symbol: &str) -> Result<Symbol> {
        let parsed: Symbol = symbol.parse()?;
        if self.accounts.insert(symbol.to_owned()) {
            let known = self
                .tx
                .prepare_cached("SELECT 1 FROM account WHERE symbol = ?1")?
                .exists([symbol])?;
            if !known {
                let function = match symbol.as_bytes()[0] {
                    b'2' | b'3' | b'6' => "A",
                    b'1' | b'7' => "P",
                    _ => "B",
                };
                self.tx
                    .prepare_cached(
                        "INSERT INTO account (symbol, name, function) VALUES (?1, ?1, ?2)",
                    )?
                    .execute([symbol, function])?;
                self.note(format!(
                    "Contul {symbol} este folosit, dar lipsea din planul de conturi. A fost adăugat"
                ));
            }
        }
        Ok(parsed)
    }

    fn accounts(&mut self) -> Result<()> {
        let tx = self.tx;
        let mut closing = Vec::new();
        let mut wrong = Vec::new();
        let mut names = Vec::new();
        let mut opened = 0;
        let rows = self.source.read("CONTURI", |r| {
            let symbol = r.text("CONT");
            if symbol.is_empty() {
                return Ok(());
            }
            let sides = [
                r.money("DEB_INIT")?,
                r.money("CRED_INIT")?,
                r.money("DEB_PREC")?,
                r.money("CRED_PREC")?,
            ];
            let used = sides.iter().any(|m| !m.is_zero());
            if symbol.parse::<Symbol>().is_err() {
                // Titles of groups, such as class 1, hold nothing.
                if used {
                    wrong.push(symbol);
                }
                return Ok(());
            }
            let function = match r.text("TIP").as_str() {
                "A" => "A",
                "P" => "P",
                _ => "B",
            };
            tx.prepare_cached(
                "INSERT INTO account (symbol, name, function, blocked) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (symbol) DO UPDATE SET name = ?2, function = ?3, blocked = ?4",
            )?
            .execute(params![
                symbol,
                r.text("DENUMIRE"),
                function,
                r.flag("BLOCAT")
            ])?;
            let into = r.text("CONT_INCH");
            if !into.is_empty() {
                closing.push((symbol.clone(), into));
            }
            if used {
                opened += 1;
                tx.prepare_cached("INSERT INTO opening VALUES (?1, ?2, ?3, ?4, ?5)")?
                    .execute(params![symbol, sides[0], sides[1], sides[2], sides[3]])?;
            }
            names.push(symbol);
            Ok(())
        })?;
        if !wrong.is_empty() {
            return Err(super::stopped(vec![format!(
                "Conturi cu sold al căror simbol nu poate fi folosit: {}",
                wrong.join(", ")
            )]));
        }
        self.accounts.extend(names);
        for (account, into) in closing {
            if into.parse::<Symbol>().is_ok() && self.accounts.contains(&into) {
                tx.prepare_cached("UPDATE account SET closing_account = ?2 WHERE symbol = ?1")?
                    .execute([account, into])?;
            }
        }
        self.count("conturi", rows);
        self.count("solduri inițiale", opened);
        Ok(())
    }

    fn journal(&mut self) -> Result<()> {
        let mut lines = Vec::new();
        self.source.read("REGISTRU", |r| {
            if r.text("FEL_D") == OPENING && r.int("ID_NOTA") < 0 {
                return Ok(());
            }
            let date = r.date("DATA").ok_or(Error::MissingField("DATA"))?;
            lines.push(Line {
                note: r.int("ID_NOTA"),
                position: r.int("PK"),
                date,
                document: r.text("NDP"),
                debit: r.text("CONT_D"),
                credit: r.text("CONT_C"),
                amount: r.money("SUMA")?,
                explanation: r.text("EXPLICATIE"),
                kind: r.text("FEL_D"),
                origin: r.text("TIP"),
                currency: r.text("COD_VALUTA"),
                foreign: r.scaled("SUMA_VAL", 2)?,
                rate: r.scaled("CURS", RATE_PLACES)?,
            });
            Ok(())
        })?;
        lines.sort_by_key(|l| (l.date, l.note, l.position));
        let mut count = 0;
        let mut at = 0;
        while at < lines.len() {
            // A row with `%` is the head of the rows after it, whose other side is empty.
            let head = &lines[at];
            at += 1;
            let shared = match (head.debit.as_str(), head.credit.as_str()) {
                ("%", account) => Some(("C", account)),
                (account, "%") => Some(("D", account)),
                _ => None,
            };
            let Some((side, account)) = shared else {
                self.entry(head, &head.debit, &head.credit, None)?;
                count += 1;
                continue;
            };
            let mut first = None;
            while let Some(line) = lines.get(at) {
                let open = if side == "C" {
                    &line.credit
                } else {
                    &line.debit
                };
                let own = if side == "C" {
                    &line.debit
                } else {
                    &line.credit
                };
                if line.note != head.note || !open.is_empty() || own == "%" {
                    break;
                }
                let (debit, credit) = if side == "C" {
                    (own.as_str(), account)
                } else {
                    (account, own.as_str())
                };
                let made = self.entry(line, debit, credit, Some((first, side, head)))?;
                first.get_or_insert(made);
                count += 1;
                at += 1;
            }
        }
        self.report.entries = count;
        self.count("articole contabile", count);
        Ok(())
    }

    fn entry(
        &mut self,
        line: &Line,
        debit: &str,
        credit: &str,
        compound: Option<(Option<i64>, &str, &Line)>,
    ) -> Result<i64> {
        if debit.is_empty() || credit.is_empty() {
            return Err(Error::Invalid(format!(
                "articolul nr. {} din {} nu are ambele conturi",
                line.document,
                line.date.format("%d.%m.%Y")
            )));
        }
        let (debit, credit) = (self.account(debit)?, self.account(credit)?);
        let tx = self.tx;
        tx.prepare_cached(
            "INSERT INTO entry (compound, header_side, header_explanation, date, document, debit,
                 credit, amount, explanation, kind)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?
        .execute(params![
            compound.map(|c| c.0.unwrap_or(0)),
            compound.map(|c| c.1),
            compound.map(|c| &c.2.explanation),
            line.date,
            line.document,
            debit,
            credit,
            line.amount,
            line.explanation,
            kind(&line.kind),
        ])?;
        let id = tx.last_insert_rowid();
        if compound.is_some_and(|c| c.0.is_none()) {
            tx.prepare_cached("UPDATE entry SET compound = id WHERE id = ?1")?
                .execute([id])?;
        }
        self.currency_side(line, id, &debit, &credit)?;
        self.journal.insert(line.position, id);
        self.notes.entry(line.note).or_default().push(Made {
            id,
            date: line.date,
            debit,
            credit,
            amount: line.amount,
            origin: line.origin.clone(),
            document: line.document.clone(),
            text: line.explanation.clone(),
            kind: kind(&line.kind).to_owned(),
        });
        Ok(id)
    }

    /// The amount in currency belongs to each side that is kept in one: money accounts in
    /// currency, and partners.
    fn currency_side(&self, line: &Line, id: i64, debit: &Symbol, credit: &Symbol) -> Result<()> {
        if line.currency.is_empty() || line.foreign == 0 || line.rate <= 0 {
            return Ok(());
        }
        const KEPT: [&str; 12] = [
            "5124", "5314", "542", "401", "404", "408", "409", "411", "418", "419", "461", "462",
        ];
        for (account, amount) in [(debit, line.foreign), (credit, -line.foreign)] {
            if KEPT.iter().any(|k| account.as_str().starts_with(k)) {
                self.tx
                    .prepare_cached("INSERT OR IGNORE INTO entry_fx VALUES (?1, ?2, ?3, ?4, ?5)")?
                    .execute(params![id, account, line.currency, amount, line.rate])?;
            }
        }
        Ok(())
    }

    /// The closing steps of each month with their entries, and the months that are closed.
    fn closings(&mut self) -> Result<()> {
        let tx = self.tx;
        let mut steps: Vec<(Month, &str, i64)> = Vec::new();
        let mut months: BTreeMap<Month, ()> = BTreeMap::new();
        self.source.read("INCHIDERI", |r| {
            let Some(month) = month_of(r, "LUNA_I", "AN_I") else {
                return Ok(());
            };
            months.insert(month, ());
            for (done, note, step) in [
                ("INCH_GEST", "ID_GEST", "stock"),
                ("INCH_371", "ID_371", "discharge"),
                ("INCH_TVA", "ID_TVA", "vat"),
                ("INCH_MF", "ID_MF", "depreciation"),
                ("INCH_IMP", "ID_IMP", "tax"),
                ("INCH_CV", "ID_CV", "result"),
                ("INCH_AVANS", "ID_AVANS", "deferral"),
            ] {
                if r.flag(done) {
                    steps.push((month, step, r.int(note)));
                }
            }
            Ok(())
        })?;
        for (month, step, note) in &steps {
            // The stock entries stand under the numbers of their documents.
            let entries: Vec<i64> = if *step == "stock" {
                let of_month = |m: &&Made| m.origin == "S" && Month::of(m.date) == *month;
                let all = self.notes.values().flatten().filter(of_month);
                all.map(|m| m.id).collect()
            } else {
                let of_note = self.notes.get(note).into_iter().flatten();
                of_note.map(|m| m.id).collect()
            };
            if *step == "deferral" {
                self.deferral_notes.push((*month, *note));
                tx.execute(
                    "INSERT OR IGNORE INTO trade_step (month, step) VALUES (?1, 'deferral')",
                    [month.to_string()],
                )?;
                for entry in entries {
                    tx.execute(
                        "INSERT INTO trade_step_entry VALUES (?1, 'deferral', ?2)",
                        params![month.to_string(), entry],
                    )?;
                }
                continue;
            }
            tx.execute(
                "INSERT INTO closing_step (month, step) VALUES (?1, ?2)",
                [&month.to_string(), *step],
            )?;
            let id = tx.last_insert_rowid();
            for entry in entries {
                tx.execute("INSERT INTO closing_entry VALUES (?1, ?2)", [id, entry])?;
            }
        }
        let mut closed_until = None;
        self.source.read("SOCIET", |r| {
            closed_until = r.date("DATA_INCH");
            Ok(())
        })?;
        let mut closed = 0;
        for month in months.keys() {
            if closed_until.is_some_and(|until| month.last_day() <= until) {
                tx.execute(
                    "INSERT INTO closing_step (month, step) VALUES (?1, 'month')",
                    [month.to_string()],
                )?;
                closed += 1;
            }
        }
        self.count("luni închise", closed);
        Ok(())
    }
}

/// The name of a month for the messages.
pub(super) fn shown(month: &str) -> String {
    month
        .parse::<Month>()
        .map(|m| format!("{:02}.{}", m.first_day().month(), m.year()))
        .unwrap_or_else(|_| month.to_owned())
}
