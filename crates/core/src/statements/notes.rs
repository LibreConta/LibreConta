//! The ten explanatory notes of the yearly statements (OMFP 1802/2014, points 465-472), in
//! the order that the reference program has: tables filled from the books, whose cells can be typed over,
//! and texts that the accountant completes. They are kept for each date.

use std::collections::HashMap;
use std::fmt::Write as _;

use chrono::NaiveDate;
use rusqlite::params;
use serde::Serialize;

use super::forms::{Column, Figures, FormCode, Tip, lei};
use super::rules::lei as said;
use super::{
    EntityType, MOVED, Row, Sheet, Sources, Statement, Typed, moved_rows, profit_rows, typed_column,
};
use crate::asset::Method;
use crate::company::Company;
use crate::ledger::{Actor, Ledger, StockMethod, log};
use crate::period::year_start;
use crate::statement_documents::activity;
use crate::{Error, Result};

/// The columns of note 1, after the inventory number and the name.
pub(super) const ASSET_COLUMNS: [&str; 8] = [
    "Valoare: sold inițial",
    "Valoare: creșteri",
    "Valoare: reduceri",
    "Valoare: sold final",
    "Amortizare: sold inițial",
    "Amortizare: creșteri",
    "Amortizare: reduceri",
    "Amortizare: sold final",
];
/// The code of the last row of note 1. An asset has its number in the books as code.
const TOTAL: &str = "total";
/// The rows of note 4 that split the expenses by what they were for.
const FUNCTIONS: [&str; 5] = ["003", "004", "005", "007", "008"];

#[derive(Debug, Clone, Serialize)]
pub struct Note {
    pub number: u8,
    pub title: &'static str,
    /// The table of the note, as `Edit` and `FormulaEdit` name it.
    pub form: Option<FormCode>,
    pub columns: Vec<String>,
    pub rows: Vec<Row>,
    /// The amounts are hundredths: lei with bani, or an indicator with two decimals.
    pub hundredths: bool,
    pub text: String,
    /// The accountant wrote the text; else it is made from the books.
    pub own_text: bool,
    /// What the accountant still has to complete or to settle.
    pub hints: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Notes {
    pub end: NaiveDate,
    pub entity: EntityType,
    pub administrator: String,
    pub prepared_by: String,
    pub notes: Vec<Note>,
}

/// The rows of forms 10 and 20 that the notes read, by the size of the entity.
struct Places {
    fixed: &'static str,
    stocks: &'static str,
    current: &'static str,
    prepaid: &'static str,
    short_debts: &'static str,
    long_debts: &'static str,
    equity: &'static str,
}

const fn places(entity: EntityType) -> Places {
    match entity {
        EntityType::Large => Places {
            fixed: "025",
            stocks: "030",
            current: "041",
            prepaid: "042",
            short_debts: "053",
            long_debts: "064",
            equity: "100",
        },
        _ => Places {
            fixed: "004",
            stocks: "005",
            current: "009",
            prepaid: "010",
            short_debts: "013",
            long_debts: "016",
            equity: "046",
        },
    }
}

/// Two decimals, half away from zero; nothing without a denominator above zero.
fn ratio(part: i64, whole: i64, factor: i64) -> Option<i64> {
    if whole <= 0 {
        return None;
    }
    let (doubled, whole) = (
        i128::from(part) * i128::from(factor) * 200,
        i128::from(whole),
    );
    let rounded = (doubled + doubled.signum() * whole) / (whole * 2);
    i64::try_from(rounded).ok()
}

struct Maker<'a> {
    ledger: &'a Ledger,
    company: &'a Company,
    end: NaiveDate,
    entity: EntityType,
    statement: &'a Statement,
    sources: &'a Sources,
}

impl Ledger {
    /// The ten notes at a date. Micro entities do not make them (as in the reference program).
    pub fn statement_notes(
        &self,
        company: &Company,
        end: NaiveDate,
        entity: Option<EntityType>,
    ) -> Result<Notes> {
        let statement = self.statement(end, entity)?;
        if statement.entity == EntityType::Micro {
            return Err(Error::Refused(
                "Microentitățile nu întocmesc notele explicative",
            ));
        }
        let sources = self.statement_sources(end, &mut Vec::new())?;
        let general = self.general_data()?;
        let maker = Maker {
            ledger: self,
            company,
            end,
            entity: statement.entity,
            statement: &statement,
            sources: &sources,
        };
        let mut notes = maker.tables()?;
        for (number, title, text) in maker.texts()? {
            notes.push(Note {
                number,
                title,
                form: None,
                columns: Vec::new(),
                rows: Vec::new(),
                hundredths: false,
                text,
                own_text: false,
                hints: Vec::new(),
            });
        }
        notes.sort_by_key(|n| n.number);
        let mut written = self.note_texts(end)?;
        for note in &mut notes {
            if let Some(text) = written.remove(&note.number) {
                note.text = text;
                note.own_text = true;
            }
        }
        Ok(Notes {
            end,
            entity: statement.entity,
            administrator: general.administrator,
            prepared_by: general.prepared_by,
            notes,
        })
    }

    fn note_texts(&self, end: NaiveDate) -> Result<HashMap<u8, String>> {
        let mut statement = self
            .conn
            .prepare("SELECT note, body FROM statement_note WHERE end_date = ?1")?;
        let rows = statement.query_map([end], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keeps the text of a note for a date, or with `None` goes back to the one of the program.
    pub fn save_statement_note(
        &mut self,
        actor: &Actor,
        end: NaiveDate,
        number: u8,
        text: Option<&str>,
    ) -> Result<()> {
        if !(1..=10).contains(&number) {
            return Err(Error::UnknownRecord("Nota"));
        }
        if text.is_some_and(|t| t.len() > 100_000) {
            return Err(Error::TooLarge);
        }
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM statement_note WHERE end_date = ?1 AND note = ?2",
            params![end, number],
        )?;
        if let Some(text) = text {
            tx.execute(
                "INSERT INTO statement_note VALUES (?1, ?2, ?3)",
                params![end, number, text.trim_end()],
            )?;
        }
        log(
            &tx,
            actor,
            "notă explicativă",
            &format!("{end} nota {number}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// What account 129 gave in the year to the accounts that start with one of the prefixes.
    fn distributed(&self, end: NaiveDate, prefixes: &[&str]) -> Result<i64> {
        let mut statement = self.conn.prepare(
            "SELECT credit, sum(amount) FROM entry
             WHERE substr(debit, 1, 3) = '129' AND date BETWEEN ?1 AND ?2 GROUP BY credit",
        )?;
        let rows = statement.query_map([year_start(end), end], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut sum = 0;
        for row in rows {
            let (account, amount) = row?;
            if prefixes.iter().any(|p| account.starts_with(p)) {
                sum += amount;
            }
        }
        Ok(sum)
    }
}

impl Maker<'_> {
    fn value(&self, form: FormCode, code: &str, column: usize) -> i64 {
        self.statement.form(form).value(code, column)
    }

    /// The operating result of form 20: the profit, or the loss below zero.
    fn operating(&self, column: usize) -> i64 {
        self.value(FormCode::F20, "043", column) - self.value(FormCode::F20, "044", column)
    }

    fn sheet(&self, form: FormCode) -> Result<(Sheet, Typed)> {
        Ok((
            self.ledger.sheet(form, self.entity)?,
            self.ledger.typed_values(self.end, self.entity, form)?,
        ))
    }

    fn note(form: FormCode, columns: &[&str], rows: Vec<Row>, hints: Vec<String>) -> Note {
        let number = match form {
            FormCode::N1 => 1,
            FormCode::N2 => 2,
            FormCode::N3 => 3,
            FormCode::N4 => 4,
            FormCode::N5 => 5,
            _ => 9,
        };
        Note {
            number,
            title: form.title(),
            form: Some(form),
            columns: columns.iter().map(|&c| c.to_owned()).collect(),
            rows,
            hundredths: matches!(form, FormCode::N1 | FormCode::N9),
            text: String::new(),
            own_text: false,
            hints,
        }
    }

    fn tables(&self) -> Result<Vec<Note>> {
        let analysis = self.operating_result()?;
        let indicators = self.indicators(&analysis)?;
        Ok(vec![
            self.assets()?,
            self.provisions()?,
            self.distribution()?,
            analysis,
            self.claims_and_debts()?,
            indicators,
        ])
    }

    /// Note 1: each asset of the register, with what the year did to it (point 471 a).
    fn assets(&self) -> Result<Note> {
        let typed = self
            .ledger
            .typed_values(self.end, self.entity, FormCode::N1)?;
        let mut rows = Vec::new();
        let mut total = [0i64; ASSET_COLUMNS.len()];
        for asset in self
            .ledger
            .asset_movements(year_start(self.end), self.end)?
        {
            let code = asset.id.to_string();
            let typed = |at: usize| typed.get(&(code.clone(), at)).copied();
            let mut values = [0i64; ASSET_COLUMNS.len()];
            let computed = asset.value.iter().chain(&asset.depreciation);
            for (at, amount) in computed.enumerate() {
                let sum = |at: usize| values[at - 3] + values[at - 2] - values[at - 1];
                // The balance at the end follows what was typed in front of it.
                let amount = if at % 4 == 3 { sum(at) } else { amount.bani() };
                values[at] = typed(at).unwrap_or(amount);
                total[at] += values[at];
            }
            rows.push(Row {
                number: asset.number.clone(),
                label: asset.name,
                values: values.into_iter().map(Some).collect(),
                typed: (0..values.len()).map(|at| typed(at).is_some()).collect(),
                open: vec![true; values.len()],
                code: code.clone(),
                ..Row::default()
            });
        }
        let mut hints = Vec::new();
        // The register and the accounts must say the same (rows 20 and 35 of form 40).
        for (what, first, row, last) in [("Valoarea", 0, "020", 4), ("Amortizarea", 4, "035", 4)] {
            for (when, at, column) in [("la început", 0, 0), ("la sfârșit", 3, last)] {
                let register = lei(total[first + at]);
                let mut books = self.value(FormCode::F40, row, column);
                if row == "020" {
                    // Financial assets are not in the register.
                    books -= self.value(FormCode::F40, "019", column);
                }
                if (register - books).abs() > 1 {
                    hints.push(format!(
                        "{what} {when} este de {} lei în registrul imobilizărilor și de {} lei \
                         în conturi (formularul 40, fără imobilizările financiare).",
                        said(register),
                        said(books)
                    ));
                }
            }
        }
        if !rows.is_empty() {
            rows.push(Row {
                code: TOTAL.to_owned(),
                label: "TOTAL".to_owned(),
                total: true,
                values: total.into_iter().map(Some).collect(),
                typed: vec![false; total.len()],
                open: vec![false; total.len()],
                ..Row::default()
            });
        }
        Ok(Self::note(FormCode::N1, &ASSET_COLUMNS, rows, hints))
    }

    /// Note 2: provisions and adjustments, as form 40 shows the assets.
    fn provisions(&self) -> Result<Note> {
        let (sheet, typed) = self.sheet(FormCode::N2)?;
        let rows = moved_rows(&sheet, &typed, self.sources)?;
        Ok(Self::note(FormCode::N2, &MOVED, rows, sheet.faults))
    }

    /// The amounts of a table whose rows have one formula, for the amounts that only the
    /// program knows, the columns and what the program says about them.
    fn filled(
        &self,
        form: FormCode,
        figures: &[Option<&Figures>],
        given: &Typed,
    ) -> Result<(Sheet, Vec<Row>)> {
        let (sheet, typed) = self.sheet(form)?;
        let mut columns: Vec<Column<'_>> = figures
            .iter()
            .enumerate()
            .map(|(at, figures)| {
                let mut known = typed_column(&sheet.rows, given, at);
                known.extend(typed_column(&sheet.rows, &typed, at));
                Column::new(sheet.column(0), *figures, known)
            })
            .collect();
        let mut rows = Vec::new();
        for row in &sheet.rows {
            let values = columns
                .iter_mut()
                .map(|c| c.value(&row.code))
                .collect::<Result<Vec<_>>>()?;
            rows.push(sheet.row(row, &typed, values));
        }
        drop(columns);
        Ok((sheet, rows))
    }

    /// Note 3: where the profit of the year went (point 471 o). What was booked by the end of
    /// the year is known; the rest is what the general meeting decides.
    fn distribution(&self) -> Result<Note> {
        let (gain, loss) = profit_rows(self.entity);
        let profit = self.value(FormCode::F20, gain, 1);
        let loss = self.value(FormCode::F20, loss, 1);
        let ledger = self.ledger;
        let interim = self.sources.closing.amount("463", Tip::Debit);
        let parts = [
            ("001", profit),
            ("002", lei(ledger.distributed(self.end, &["1061"])?)),
            ("003", lei(ledger.distributed(self.end, &["117"])?)),
            ("004", lei(interim)),
            ("005", lei(ledger.distributed(self.end, &["1063", "1068"])?)),
        ];
        let given: Typed = parts
            .iter()
            .map(|&(code, amount)| ((code.to_owned(), 0), amount))
            .collect();
        let (sheet, mut rows) =
            self.filled(FormCode::N3, &[Some(&self.sources.closing)], &given)?;
        for row in &mut rows {
            row.detail = match row.code.as_str() {
                "001" => "Profitul din formularul 20",
                "004" => "Soldul contului 463: dividende interimare",
                "002" | "003" | "005" => "Articolele anului cu debit 129",
                _ => "",
            }
            .to_owned();
        }
        let mut hints = sheet.faults;
        if loss > 0 {
            hints.push(format!(
                "Exercițiul s-a încheiat cu o pierdere de {} lei. Scrieți în text cum se acoperă.",
                said(loss)
            ));
        }
        let kept = lei(self.sources.closing.amount("129", Tip::Debit));
        let booked = parts[1].1 + parts[2].1 + parts[4].1;
        if (kept - booked).abs() > 1 {
            hints.push(format!(
                "Contul 129 are soldul de {} lei, iar articolele lui din acest an dau {} lei. \
                 Completați diferența.",
                said(kept),
                said(booked)
            ));
        }
        Ok(Self::note(FormCode::N3, &["Suma"], rows, hints))
    }

    /// Note 4: the operating result by what the expenses were for. The books keep expenses by
    /// nature, so nothing is made up: the accountant splits them, by hand or by formula.
    fn operating_result(&self) -> Result<Note> {
        let mut given = Typed::new();
        let known = |column: usize| column == 1 || self.sources.previous.is_some();
        for column in (0..2).filter(|&c| known(c)) {
            let of = |code: &str| self.value(FormCode::F20, code, column);
            given.insert(("001".to_owned(), column), of("001"));
            let other = ["009", "010", "011", "012", "013"].map(of).iter().sum();
            given.insert(("009".to_owned(), column), other);
        }
        let figures = [self.sources.previous.as_ref(), Some(&self.sources.closing)];
        let (sheet, mut rows) = self.filled(FormCode::N4, &figures, &given)?;
        let mut hints = sheet.faults;
        for (column, year) in [(0, "anul precedent"), (1, "anul curent")] {
            let of = |code: &str| rows.iter().find(|r| r.code == code);
            let split = FUNCTIONS
                .iter()
                .any(|code| of(code).is_some_and(|r| r.values[column].is_some()));
            if !split {
                // Without the expenses these would show the whole turnover as a result.
                for row in rows.iter_mut().filter(|r| r.total && !r.typed[column]) {
                    row.values[column] = None;
                }
            }
            if !known(column) {
                continue;
            }
            // The change of the stock of products is a part of the cost, not an income.
            let expenses = self.value(FormCode::F20, "042", column)
                - self.value(FormCode::F20, "007", column)
                + self.value(FormCode::F20, "008", column);
            let done: i64 = rows
                .iter()
                .filter(|r| FUNCTIONS.contains(&r.code.as_str()))
                .filter_map(|r| r.values[column])
                .sum();
            if done != expenses {
                hints.push(format!(
                    "Rd. 3, 4, 5, 7 și 8, {year}: cheltuielile de exploatare de împărțit sunt de \
                     {} lei, din care împărțite {} lei.",
                    said(expenses),
                    said(done)
                ));
            } else if split {
                let shown = rows.iter().find(|r| r.code == "010");
                let shown = shown.and_then(|r| r.values[column]).unwrap_or(0);
                if shown != self.operating(column) {
                    hints.push(format!(
                        "Rezultatul din exploatare, {year}: {} lei aici și {} lei în \
                         formularul 20.",
                        said(shown),
                        said(self.operating(column))
                    ));
                }
            }
        }
        for row in &mut rows {
            row.detail = match row.code.as_str() {
                "001" => "Formularul 20, rd. 1",
                "009" => "Formularul 20, rd. 9 la 13",
                _ => "",
            }
            .to_owned();
        }
        let columns = ["Exercițiul precedent", "Exercițiul curent"];
        Ok(Self::note(FormCode::N4, &columns, rows, hints))
    }

    /// Note 5: claims and debts by when they are due (point 468 g).
    fn claims_and_debts(&self) -> Result<Note> {
        let (sheet, typed) = self.sheet(FormCode::N5)?;
        let of = |at: usize| typed_column(&sheet.rows, &typed, at);
        let figures = Some(&self.sources.closing);
        let mut balances = Column::new(sheet.column(0), figures, of(0));
        let mut hints = sheet.faults.clone();
        let mut terms = [of(1), of(2), of(3)];
        for row in &sheet.rows {
            let Some(balance) = balances.value(&row.code)? else {
                continue;
            };
            let code = row.code.as_str();
            let kind = row.formula.chars().next();
            if kind == Some('T') {
                continue;
            }
            let later: i64 = terms[1..].iter().filter_map(|t| t.get(code)).sum();
            if kind == Some('S') {
                // What is not said to be due later is due within a year, as in form 10.
                terms[0].entry(code).or_insert(balance - later);
            }
            let split: i64 = terms.iter().filter_map(|t| t.get(code)).sum();
            if split != balance {
                hints.push(format!(
                    "Rd. {} „{}”: soldul este de {} lei, iar termenele dau {} lei. \
                     Împărțiți soldul după scadență.",
                    row.number,
                    row.label.split(" (").next().unwrap_or(&row.label),
                    said(balance),
                    said(split)
                ));
            }
        }
        let totals = || {
            let all = sheet.column(0).into_iter();
            all.filter(|(_, f)| f.is_total()).collect()
        };
        let mut columns = vec![balances];
        columns.extend(terms.map(|known| Column::new(totals(), None, known)));
        let mut rows = Vec::new();
        for row in &sheet.rows {
            let values = columns
                .iter_mut()
                .map(|c| c.value(&row.code))
                .collect::<Result<Vec<_>>>()?;
            rows.push(sheet.row(row, &typed, values));
        }
        let columns = ["Sold", "Sub 1 an", "Între 1 și 5 ani", "Peste 5 ani"];
        Ok(Self::note(FormCode::N5, &columns, rows, hints))
    }

    /// Note 9: twelve indicators. Each says what it was computed from; one whose base is
    /// missing stays empty.
    fn indicators(&self, analysis: &Note) -> Result<Note> {
        let (sheet, typed) = self.sheet(FormCode::N9)?;
        let at = places(self.entity);
        let sheet10 = |code: &str| self.value(FormCode::F10, code, 1);
        let average = |code: &str| {
            let start = self.value(FormCode::F10, code, 0);
            start.midpoint(self.value(FormCode::F10, code, 1))
        };
        let accounts = |accounts: &[&str], tip: Tip| {
            let of = |f: &Figures| accounts.iter().map(|a| f.amount(a, tip)).sum::<i64>();
            lei(of(&self.sources.opening)).midpoint(lei(of(&self.sources.closing)))
        };
        let fixed = sheet10(at.fixed);
        let assets = fixed + sheet10(at.current) + sheet10(at.prepaid);
        let (current, short) = (sheet10(at.current), sheet10(at.short_debts));
        let (loans, own) = (sheet10(at.long_debts), sheet10(at.equity));
        let sales = self.value(FormCode::F20, "001", 1);
        let interest = self.value(FormCode::F20, "056", 1);
        let gross = self.value(FormCode::F20, "064", 1) - self.value(FormCode::F20, "065", 1);
        let stock = average(at.stocks);
        let clients = accounts(&["411", "413", "418"], Tip::Debit);
        let suppliers = accounts(&["401", "403", "404", "405", "408"], Tip::Credit);
        let part = |code: &str| {
            let row = analysis.rows.iter().find(|r| r.code == code);
            row.and_then(|r| r.values[1])
        };
        let (cost, margin) = (part("002"), part("006"));
        let days = (self.end - year_start(self.end)).num_days() + 1;
        // A year counts as 365 days, also a leap one.
        let days = if days >= 365 { 365 } else { days };
        let from =
            |what: &str, a: i64, by: &str, b: i64| format!("{what} {} / {by} {}", said(a), said(b));
        let missing = "Completați costul bunurilor vândute în nota 4";
        let computed: [(&str, Option<i64>, String); 12] = [
            (
                "001",
                ratio(current, short, 1),
                from("active circulante", current, "datorii sub un an", short),
            ),
            (
                "002",
                ratio(current - sheet10(at.stocks), short, 1),
                from(
                    "active circulante fără stocuri",
                    current - sheet10(at.stocks),
                    "datorii sub un an",
                    short,
                ),
            ),
            (
                "003",
                ratio(loans, own, 100),
                from("datorii peste un an", loans, "capitaluri proprii", own) + " x 100",
            ),
            (
                "004",
                ratio(gross + interest, interest, 1),
                if interest > 0 {
                    from(
                        "rezultat brut înainte de dobânzi",
                        gross + interest,
                        "dobânzi",
                        interest,
                    )
                } else {
                    "Nu sunt cheltuieli cu dobânzile".to_owned()
                },
            ),
            (
                "005",
                cost.and_then(|cost| ratio(cost, stock, 1)),
                cost.map_or(missing.to_owned(), |cost| {
                    from("costul vânzărilor", cost, "stoc mediu", stock)
                }),
            ),
            (
                "006",
                cost.and_then(|cost| ratio(stock, cost, days)),
                cost.map_or(missing.to_owned(), |cost| {
                    from("stoc mediu", stock, "costul vânzărilor", cost) + &format!(" x {days}")
                }),
            ),
            (
                "007",
                ratio(clients, sales, days),
                from("sold mediu clienți", clients, "cifra de afaceri", sales)
                    + &format!(" x {days}"),
            ),
            (
                "008",
                ratio(suppliers, sales, days),
                from("sold mediu furnizori", suppliers, "cifra de afaceri", sales)
                    + &format!(" x {days}"),
            ),
            (
                "009",
                ratio(sales, fixed, 1),
                from("cifra de afaceri", sales, "active imobilizate", fixed),
            ),
            (
                "010",
                ratio(sales, assets, 1),
                from("cifra de afaceri", sales, "total active", assets),
            ),
            (
                "011",
                ratio(gross + interest, own + loans, 100),
                from(
                    "rezultat brut înainte de dobânzi",
                    gross + interest,
                    "capital angajat",
                    own + loans,
                ) + " x 100",
            ),
            (
                "012",
                margin.and_then(|margin| ratio(margin, sales, 100)),
                margin.map_or(missing.to_owned(), |margin| {
                    from(
                        "rezultat brut din vânzări",
                        margin,
                        "cifra de afaceri",
                        sales,
                    ) + " x 100"
                }),
            ),
        ];
        let mut rows = Vec::new();
        for (row, (code, value, detail)) in sheet.rows.iter().zip(computed) {
            debug_assert_eq!(row.code, code);
            let own = typed.get(&(row.code.clone(), 0)).copied();
            let mut shown = sheet.row(row, &typed, vec![own.or(value)]);
            // The program computes these; there is no formula of accounts to change.
            shown.formulas.clear();
            shown.standard.clear();
            shown.detail = detail;
            rows.push(shown);
        }
        Ok(Self::note(FormCode::N9, &["Valoare"], rows, Vec::new()))
    }

    /// Notes 6, 7, 8 and 10. What the books know is filled in, the rest is asked with dots.
    fn texts(&self) -> Result<Vec<(u8, &'static str, String)>> {
        Ok(vec![
            (
                6,
                "Nota 6. Principii, politici și metode contabile",
                self.policies()?,
            ),
            (
                7,
                "Nota 7. Participații și surse de finanțare",
                self.financing()?,
            ),
            (8, "Nota 8. Informații privind salariații", self.staff()?),
            (10, "Nota 10. Alte informații", self.others()?),
        ])
    }

    fn policies(&self) -> Result<String> {
        let mut methods: Vec<&str> = Vec::new();
        for state in self.ledger.assets()? {
            let method = match state.asset.method {
                Method::Linear => "liniară",
                Method::Accelerated => "accelerată",
            };
            if !methods.contains(&method) {
                methods.push(method);
            }
        }
        let depreciation = if methods.is_empty() {
            "........................".to_owned()
        } else {
            methods.join(" și ")
        };
        let stock = match self.ledger.settings()?.stock_method {
            StockMethod::Fifo => "primul intrat, primul ieșit (FIFO)",
            StockMethod::Lifo => "ultimul intrat, primul ieșit (LIFO)",
            StockMethod::Average => "costul mediu ponderat (CMP)",
            StockMethod::Manual => "identificarea specifică a loturilor",
            StockMethod::Intermittent => "inventarul intermitent",
        };
        let reserve = |f: &Figures| lei(f.amount("105", Tip::Credit));
        Ok(format!(
            "a) Situațiile financiare sunt ale entității, nu ale unui grup. Sunt întocmite în lei, \
             potrivit Legii contabilității nr. 82/1991 și reglementărilor contabile aprobate prin \
             OMFP nr. 1802/2014.\n\
             b) Au fost respectate principiile continuității activității, permanenței metodelor, \
             prudenței și contabilității de angajamente. Abateri de la ele și motivele lor: \
             ........................\n\
             c) Imobilizările sunt înregistrate la costul de achiziție sau de producție. Metoda de \
             amortizare: {depreciation}.\n\
             d) Stocurile ieșite se evaluează prin metoda: {stock}.\n\
             e) Creanțele și datoriile în valută se evaluează la cursul Băncii Naționale a României \
             de la încheierea fiecărei luni.\n\
             f) Rezerva din reevaluare (cont 105): {start} lei la începutul exercițiului și {end} \
             lei la sfârșitul lui. Tratamentul ei fiscal: ........................\n\
             g) Modificări semnificative ale politicilor contabile: ........................\n\
             h) Valori care nu se pot compara cu cele ale exercițiului precedent: \
             ........................",
            start = said(reserve(&self.sources.opening)),
            end = said(reserve(&self.sources.closing)),
        ))
    }

    fn financing(&self) -> Result<String> {
        let closing = |account: &str| said(lei(self.sources.closing.amount(account, Tip::Credit)));
        let mut text = format!(
            "a) Capital subscris vărsat (cont 1012): {} lei. Capital subscris nevărsat (cont \
             1011): {} lei.\nb) Asociați sau acționari:\n",
            closing("1012"),
            closing("1011"),
        );
        let owners = self.ledger.shareholders()?;
        if owners.is_empty() {
            text.push_str("........................\n");
        }
        for owner in owners {
            let name = format!("{} {}", owner.name, owner.first_name);
            let _ = writeln!(
                text,
                "- {}: {} părți sociale sau acțiuni, {}%",
                name.trim(),
                owner.shares,
                owner.share
            );
        }
        let _ = write!(
            text,
            "c) Obligațiuni emise (cont 161): {} lei. Credite bancare pe termen lung (cont 162): \
             {} lei. Credite bancare pe termen scurt (cont 519): {} lei. Sume datorate asociaților \
             (cont 455): {} lei.\n\
             d) Datorii acoperite cu garanții reale și natura garanțiilor: \
             ........................\n\
             e) Entități în care societatea deține participații, cu sediul și cota de capital: \
             ........................\n\
             f) Certificate de participare, obligațiuni convertibile sau drepturi similare: \
             ........................",
            closing("161"),
            closing("162"),
            closing("519"),
            closing("455"),
        );
        Ok(text)
    }

    fn staff(&self) -> Result<String> {
        let data = self.statement.form(FormCode::F30);
        let count = |code: &str| {
            let row = data.rows.iter().find(|r| r.code == code);
            row.and_then(|r| r.values[1])
                .map_or_else(|| "....".to_owned(), |n| n.to_string())
        };
        let expense = |accounts: &[&str]| {
            let of = |a: &&str| self.sources.closing.amount(a, Tip::Expense);
            said(lei(accounts.iter().map(of).sum()))
        };
        Ok(format!(
            "a) Numărul mediu de salariați în cursul exercițiului: {average}. Salariați la {end}: \
             {now}. Pe categorii: ........................\n\
             b) Salarii și indemnizații (conturile 641 - 644): {wages} lei. Asigurări și protecție \
             socială (conturile 645, 646): {social} lei. Colaboratori (cont 621): {others} lei.\n\
             c) Indemnizații acordate membrilor organelor de administrație, conducere și \
             supraveghere: ........................\n\
             d) Avansuri și credite acordate acestora, cu rata dobânzii, condițiile principale și \
             sumele restituite: ........................\n\
             e) Garanții și alte angajamente asumate în numele acestora, inclusiv pentru pensii: \
             ........................",
            average = count("019"),
            now = count("020"),
            end = self.end.format("%d.%m.%Y"),
            wages = expense(&["641", "642", "643", "644"]),
            social = expense(&["645", "646"]),
            others = expense(&["621"]),
        ))
    }

    fn others(&self) -> Result<String> {
        let c = self.company;
        let profit_tax = &self.ledger.auto_accounts()?.profit_tax;
        let expense = |account: &str| said(lei(self.sources.closing.amount(account, Tip::Expense)));
        let due = said(lei(self.sources.closing.amount("441", Tip::Credit)));
        let register = match c.trade_register.trim() {
            "" => String::new(),
            number => format!(", nr. registrul comerțului {number}"),
        };
        let place: Vec<&str> = [&c.address, &c.city, &c.county]
            .into_iter()
            .map(|part| part.trim())
            .filter(|part| !part.is_empty())
            .collect();
        let caen = match c.caen.trim() {
            "" => "........................".to_owned(),
            code => activity(code),
        };
        Ok(format!(
            "a) Entitatea: {name}, cod fiscal {code}{register}. Sediul: {place}. Activitatea \
             principală: {caen}.\n\
             b) Situațiile financiare se referă la perioada {start} - {end}. Sumele sunt în lei.\n\
             c) Relații cu filiale, entități asociate și alte părți legate, cu suma tranzacțiilor: \
             ........................\n\
             d) Impozitul pe profit al exercițiului: {tax} lei; impozitul pe venit: {micro} lei; \
             datorat la data bilanțului (cont 441): {due} lei.\n\
             e) Cifra de afaceri netă: {sales} lei. Pe activități și piețe geografice: \
             ........................\n\
             f) Venituri și cheltuieli cu o mărime sau o incidență excepțională: din calamități și \
             evenimente similare (cont 6587) {extra} lei; altele: ........................\n\
             g) Evenimente semnificative după data bilanțului și efectul lor: \
             ........................\n\
             h) Angajamente, garanții acordate, active și datorii contingente neincluse în bilanț: \
             ........................\n\
             i) Onorarii pentru audit și pentru alte servicii ale auditorului: \
             ........................",
            name = c.name,
            code = c.tax_code,
            place = place.join(", "),
            tax = expense(profit_tax),
            micro = expense("698"),
            extra = expense("6587"),
            start = year_start(self.end).format("%d.%m.%Y"),
            end = self.end.format("%d.%m.%Y"),
            sales = said(self.value(FormCode::F20, "001", 1)),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::ratio;

    #[test]
    fn an_indicator_has_two_decimals_and_needs_its_base() {
        assert_eq!(ratio(3316, 1420, 1), Some(234));
        assert_eq!(ratio(1, 200, 1), Some(1));
        assert_eq!(ratio(-1, 200, 1), Some(-1));
        assert_eq!(ratio(50, 1000, 100), Some(500));
        assert_eq!([ratio(5, 0, 1), ratio(5, -3, 1)], [None, None]);
    }
}
