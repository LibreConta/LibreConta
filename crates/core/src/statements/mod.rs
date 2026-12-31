//! Annual and interim financial statements: forms 10, 20, 30 and 40 from the books,
//! their correlations, typed values, saved versions and the general data.

mod forms;
mod notes;
mod rules;
mod xml;

use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, Months, NaiveDate};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use forms::{Column, Definition, Figures, Formula, MOST, Numbers, Operand, RETAIL_VAT, Tip, lei};
pub use forms::{EntityType, FormCode, Heading, ORDER, ORDER_YEAR};
pub use notes::{Note, Notes};
pub use rules::Check;

use crate::ledger::{Actor, Ledger, log};
use crate::period::year_start;
use crate::{Error, Result};

const LIMITS: &str = include_str!("../../data/statements/limits.tsv");

/// The general data of the statements. The SAF-T file takes its representative from here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralData {
    pub entity: Option<EntityType>,
    /// The code of the ownership form, for example 35 for a limited company.
    pub ownership: String,
    pub administrator: String,
    pub prepared_by: String,
    /// The capacity of who prepared the statements.
    pub capacity: String,
    pub professional_number: String,
    pub caen_effective: String,
    pub average_employees: Option<u32>,
    pub phone: String,
    pub contact_first_name: String,
    pub contact_last_name: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Row {
    pub code: String,
    pub number: String,
    pub label: String,
    /// The titles that stand above the row.
    pub above: Vec<Heading>,
    /// The page of the form that has the row.
    pub page: usize,
    /// The row adds up other rows.
    pub total: bool,
    /// The formulas as the user reads and writes them: none, one, or in form 40 those of the
    /// balance at the start, the increases, the decreases and the balance at the end.
    pub formulas: Vec<String>,
    /// The same as the program has them.
    pub standard: Vec<String>,
    pub values: Vec<Option<i64>>,
    /// The columns that hold a typed value.
    pub typed: Vec<bool>,
    /// The columns that the row has.
    pub open: Vec<bool>,
    /// How the program got the amount, where no formula says it.
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Form {
    pub code: FormCode,
    pub title: &'static str,
    pub columns: Vec<String>,
    /// The pages with the titles of their columns; none when the form is one table.
    pub pages: Vec<Heading>,
    pub rows: Vec<Row>,
}

impl Form {
    pub fn value(&self, code: &str, column: usize) -> i64 {
        self.rows
            .iter()
            .find(|r| r.code == code)
            .and_then(|r| r.values.get(column).copied().flatten())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Statement {
    pub end: NaiveDate,
    pub interim: bool,
    pub entity: EntityType,
    /// What the figures of the company point to.
    pub suggested: EntityType,
    pub order: &'static str,
    pub forms: Vec<Form>,
    pub checks: Vec<Check>,
    /// Balances that no row takes, and other things that the accountant must settle.
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

impl Statement {
    pub fn form(&self, code: FormCode) -> &Form {
        &self.forms[code as usize]
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Edit {
    pub end: NaiveDate,
    pub entity: EntityType,
    pub form: FormCode,
    pub code: String,
    pub column: usize,
    /// Empty to go back to the computed value.
    pub value: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FormulaEdit {
    pub entity: EntityType,
    pub form: FormCode,
    pub code: String,
    /// The place of the formula in `Row::formulas`.
    #[serde(default)]
    pub column: usize,
    /// Empty to go back to the standard formula.
    pub formula: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Version {
    pub id: i64,
    pub end: NaiveDate,
    pub entity: EntityType,
    pub source: String,
    pub saved_at: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VersionValue {
    pub form: String,
    pub code: String,
    pub column: usize,
    pub value: i64,
    pub typed: bool,
}

/// The figures behind the columns of the forms.
struct Sources {
    opening: Figures,
    closing: Figures,
    /// Empty when the books do not cover the year before.
    previous: Option<Figures>,
    /// The turnover of the year: its credit as income and its debit as expense.
    moved: Figures,
}

/// The rows of a form with their formulas: those of the program, or of the user.
struct Sheet {
    pages: Vec<Heading>,
    rows: Vec<Definition>,
    numbers: Numbers,
    /// By row; one formula, or one for each of four columns.
    formulas: HashMap<String, Vec<Formula>>,
    standard: HashMap<String, Vec<Formula>>,
    /// Formulas of the user that cannot be read any more.
    faults: Vec<String>,
}

impl Sheet {
    /// The formulas of one column, by row.
    fn column(&self, at: usize) -> HashMap<&str, &Formula> {
        let formulas = self.formulas.iter();
        formulas
            .filter_map(|(code, list)| Some((code.as_str(), list.get(at)?)))
            .collect()
    }

    /// Whether the user may see and change the formulas of a row.
    fn editable(row: &Definition) -> bool {
        // Overdue payments are typed for each activity, so an account would say nothing.
        row.columns != "123"
    }

    fn row(&self, definition: &Definition, typed: &Typed, values: Vec<Option<i64>>) -> Row {
        let shown = |formulas: &HashMap<String, Vec<Formula>>| {
            let list = formulas
                .get(&definition.code)
                .map_or(&[][..], Vec::as_slice);
            list.iter()
                .filter(|_| Self::editable(definition))
                .map(|f| f.show(&self.numbers))
                .collect()
        };
        let standard = self.standard.get(&definition.code);
        Row {
            code: definition.code.clone(),
            number: definition.number.clone(),
            label: definition.label.clone(),
            above: definition.above.clone(),
            page: definition.page,
            total: standard.is_some_and(|f| f.first().is_some_and(Formula::is_total)),
            formulas: shown(&self.formulas),
            standard: shown(&self.standard),
            typed: (0..values.len())
                .map(|c| typed.contains_key(&(definition.code.clone(), c)))
                .collect(),
            open: (0..values.len()).map(|c| definition.has(c)).collect(),
            values,
            detail: String::new(),
        }
    }
}

/// The typed values of a form, by row and column.
type Typed = HashMap<(String, usize), i64>;

impl Ledger {
    pub fn general_data(&self) -> Result<GeneralData> {
        let text = |key: &str| Ok::<_, Error>(self.info(key)?.unwrap_or_default());
        Ok(GeneralData {
            entity: self.info("entity")?.and_then(|c| EntityType::from_code(&c)),
            ownership: text("ownership")?,
            administrator: text("administrator")?,
            prepared_by: text("prepared_by")?,
            capacity: text("capacity")?,
            professional_number: text("professional_number")?,
            caen_effective: text("caen_effective")?,
            average_employees: self.info("average_employees")?.and_then(|v| v.parse().ok()),
            phone: text("phone")?,
            contact_first_name: text("contact_first_name")?,
            contact_last_name: text("contact_last_name")?,
        })
    }

    fn info(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM statement_info WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn save_general_data(&mut self, actor: &Actor, data: &GeneralData) -> Result<()> {
        let employees = data.average_employees.map(|n| n.to_string());
        let fields = [
            (
                "entity",
                data.entity.map(EntityType::code).unwrap_or_default(),
            ),
            ("ownership", data.ownership.trim()),
            ("administrator", data.administrator.trim()),
            ("prepared_by", data.prepared_by.trim()),
            ("capacity", data.capacity.trim()),
            ("professional_number", data.professional_number.trim()),
            ("caen_effective", data.caen_effective.trim()),
            (
                "average_employees",
                employees.as_deref().unwrap_or_default(),
            ),
            ("phone", data.phone.trim()),
            ("contact_first_name", data.contact_first_name.trim()),
            ("contact_last_name", data.contact_last_name.trim()),
        ];
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM statement_info", [])?;
        for (key, value) in fields {
            if !value.is_empty() {
                tx.execute("INSERT INTO statement_info VALUES (?1, ?2)", [key, value])?;
            }
        }
        log(&tx, actor, "date generale bilanț", "")?;
        tx.commit()?;
        Ok(())
    }

    /// The forms from 1 January of the year of `end` to `end`. An empty entity type takes
    /// the one of the general data, or else the one the figures point to.
    pub fn statement(&self, end: NaiveDate, entity: Option<EntityType>) -> Result<Statement> {
        if end.year() < ORDER_YEAR {
            return Err(Error::Rule(format!(
                "Formularele pentru anul {} nu sunt în program. Primul an este {ORDER_YEAR}.",
                end.year()
            )));
        }
        if end.succ_opt().is_none_or(|next| next.day() != 1) {
            return Err(Error::Rule(
                "Data situațiilor trebuie să fie ultima zi a unei luni".to_owned(),
            ));
        }
        let general = self.general_data()?;
        let mut warnings = Vec::new();
        let sources = self.statement_sources(end, &mut warnings)?;
        let suggested = self.suggest_entity(end, &sources, &general)?;
        let entity = entity.or(general.entity).unwrap_or(suggested);
        if entity != suggested {
            warnings.push(format!(
                "Indicatorii acestui exercițiu corespund categoriei „{}”. Ați ales „{}”. \
                 Verificați și indicatorii exercițiului precedent.",
                suggested.label(),
                entity.label()
            ));
        }
        if end.year() > ORDER_YEAR {
            warnings.insert(
                0,
                format!(
                    "Programul nu are ordinul pentru exercițiul {}. Formularele și formulele \
                     sunt cele din {ORDER}. Verificați-le cu ordinul în vigoare înainte de depunere.",
                    end.year()
                ),
            );
        }
        let interim = (end.month(), end.day()) != (12, 31);

        let mut forms = Vec::new();
        let mut profit = [0, 0];
        for code in [FormCode::F10, FormCode::F20] {
            forms.push(self.form(code, entity, end, &sources, profit)?);
        }
        let (gain, loss) = profit_rows(entity);
        profit = [0, 1].map(|c| forms[1].value(gain, c) - forms[1].value(loss, c));
        for code in [FormCode::F30, FormCode::F40] {
            forms.push(self.form(code, entity, end, &sources, profit)?);
        }
        let mut problems = unallocated(
            &self.sheet(FormCode::F10, entity)?,
            &self.sheet(FormCode::F20, entity)?,
            &sources,
        );
        for form in FormCode::ALL {
            problems.append(&mut self.sheet(form, entity)?.faults);
        }
        if sources
            .closing
            .net
            .iter()
            .any(|(s, &v)| s.starts_with(['6', '7']) && v != 0)
        {
            problems.insert(
                0,
                "Conturile de venituri și cheltuieli au sold. Faceți închiderea lunilor, \
                 altfel contul 121 este incomplet."
                    .to_owned(),
            );
        }
        for (account, what) in [
            ("267", "trecută integral la imobilizări financiare"),
            ("471", "trecută la „până la un an”"),
            ("472", "trecută la „până la un an”"),
            ("475", "trecută la „până la un an”"),
            ("161", "trecută la datorii peste un an"),
            ("162", "trecută la datorii peste un an"),
            ("167", "trecută la datorii peste un an"),
        ] {
            let net = |f: &Figures| f.amount(account, Tip::Debit) + f.amount(account, Tip::Credit);
            if net(&sources.closing) != 0 {
                warnings.push(format!(
                    "Suma din contul {account} a fost {what}. Repartizați-o după scadență."
                ));
            }
        }
        let owed = |accounts: &[&str]| {
            let sum: i64 = accounts
                .iter()
                .map(|a| sources.closing.amount(a, Tip::Credit))
                .sum();
            sum != 0
        };
        let adjusted = sources.closing.amount("6818", Tip::Expense)
            + sources.closing.amount("7818", Tip::Income);
        if adjusted != 0 {
            warnings.push(
                "Sumele din 6818 și 7818 au fost trecute la imobilizări. Mutați partea care \
                 privește avansurile pentru stocuri."
                    .to_owned(),
            );
        }
        if owed(&["519", "162", "166", "168"]) {
            warnings.push(
                "F30: împrumuturile au fost trecute la „în lei”. Mutați partea în valută."
                    .to_owned(),
            );
        }
        if owed(&["1012"]) {
            warnings.push(
                "F30: capitalul vărsat a fost trecut la persoane fizice. Repartizați-l după asociați."
                    .to_owned(),
            );
        }
        if sources.previous.is_none() {
            warnings.push(format!(
                "Registrele nu conțin anul {}. Completați manual coloana exercițiului precedent.",
                end.year() - 1
            ));
        }
        let checks = rules::check(entity, &forms)?;
        Ok(Statement {
            end,
            interim,
            entity,
            suggested,
            order: ORDER,
            forms,
            checks,
            problems,
            warnings,
        })
    }

    fn statement_sources(&self, end: NaiveDate, warnings: &mut Vec<String>) -> Result<Sources> {
        let start = self.require_start()?;
        let retail = self.retail_vat_accounts(warnings)?;
        let mut opening = Figures::default();
        let mut closing = Figures::default();
        let mut moved = Figures::default();
        for (symbol, sum) in self.sums(year_start(end), end)? {
            if symbol.is_off_balance() {
                continue;
            }
            let key = if retail.contains(&symbol.to_string()) {
                RETAIL_VAT.to_owned()
            } else if symbol.synthetic() == "4428" {
                // Deferred VAT on purchases and on sales are an asset and a debt.
                symbol.to_string()
            } else {
                symbol.synthetic().to_owned()
            };
            let total = sum.prior + sum.current;
            let (before, after) = (sum.initial.net().bani(), total.net().bani());
            *opening.net.entry(key.clone()).or_default() += before;
            *closing.net.entry(key).or_default() += after;
            let debit = (total.debit - sum.initial.debit).bani();
            let credit = (total.credit - sum.initial.credit).bani();
            let synthetic = symbol.synthetic().to_owned();
            *moved.expense.entry(synthetic.clone()).or_default() += debit;
            *moved.income.entry(synthetic).or_default() += credit;
            let symbol = symbol.to_string();
            opening.booked.entry(symbol.clone()).or_default()[0] = before;
            closing.booked.entry(symbol.clone()).or_default()[0] = after;
            moved.booked.insert(symbol, [0, credit, debit]);
        }
        self.profit_and_loss(end, &mut closing)?;
        let before = end
            .checked_sub_months(Months::new(12))
            .ok_or(Error::InvalidPeriod)?;
        // February ends on the 29th in a leap year.
        let before = crate::period::Month::of(before).last_day();
        let previous = if start.year() < end.year() && before >= start.first_day() {
            let mut figures = Figures::default();
            self.profit_and_loss(before, &mut figures)?;
            Some(figures)
        } else {
            None
        };
        Ok(Sources {
            opening,
            closing,
            previous,
            moved,
        })
    }

    /// Income and expenses from 1 January to `end`, without the entries that close them.
    fn profit_and_loss(&self, end: NaiveDate, figures: &mut Figures) -> Result<()> {
        let start = self.require_start()?;
        let mut debit: HashMap<String, i64> = HashMap::new();
        let mut credit: HashMap<String, i64> = HashMap::new();
        for (own, other, sums) in [
            ("debit", "credit", &mut debit),
            ("credit", "debit", &mut credit),
        ] {
            let mut statement = self.conn.prepare(&format!(
                "SELECT {own}, sum(amount) FROM entry WHERE date BETWEEN ?1 AND ?2
                 AND substr({own}, 1, 1) IN ('6', '7') AND substr({other}, 1, 3) <> '121'
                 GROUP BY {own}"
            ))?;
            let rows = statement.query_map([year_start(end), end], |r| {
                Ok((r.get::<_, crate::account::Symbol>(0)?, r.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (symbol, amount) = row?;
                *sums.entry(symbol.to_string()).or_default() += amount;
            }
        }
        // Sums taken over from another program hold its closing too, so only the side on
        // which the account normally moves counts.
        if start.year() == end.year() {
            for line in self.opening()? {
                let synthetic = line.account.synthetic();
                if synthetic.starts_with(['6', '7']) {
                    let natural_debit =
                        synthetic == "709" || synthetic.starts_with('6') && synthetic != "609";
                    let symbol = line.account.to_string();
                    if natural_debit {
                        *debit.entry(symbol).or_default() += line.prior.debit.bani();
                    } else {
                        *credit.entry(symbol).or_default() += line.prior.credit.bani();
                    }
                }
            }
        }
        for (symbol, amount) in credit {
            *debit.entry(symbol).or_default() -= amount;
        }
        for (symbol, net) in debit {
            let synthetic = symbol.split('.').next().unwrap_or_default().to_owned();
            *figures.expense.entry(synthetic.clone()).or_default() += net;
            *figures.income.entry(synthetic).or_default() -= net;
            let booked = figures.booked.entry(symbol).or_default();
            (booked[1], booked[2]) = (-net, net);
        }
        Ok(())
    }

    fn retail_vat_accounts(&self, warnings: &mut Vec<String>) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare(
            "SELECT name, analytic_4428 FROM warehouse WHERE at_sale_price = 1 OR kind = 'value'",
        )?;
        let rows = statement.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        let mut accounts = Vec::new();
        for row in rows {
            match row? {
                (_, Some(account)) => accounts.push(account),
                (name, None) => warnings.push(format!(
                    "Gestiunea {name} nu are analitic 4428. TVA neexigibilă din mărfuri nu se \
                     poate scădea din stocuri."
                )),
            }
        }
        Ok(accounts)
    }

    fn suggest_entity(
        &self,
        end: NaiveDate,
        sources: &Sources,
        general: &GeneralData,
    ) -> Result<EntityType> {
        // Depreciation and impairment lower classes 2 and 3; in classes 4 and 5 only the
        // debit balances are assets.
        let assets: i64 = sources
            .closing
            .net
            .iter()
            .filter(|(s, _)| s.starts_with(['2', '3', '4', '5']))
            .map(|(s, &v)| {
                if s.starts_with(['2', '3']) {
                    v
                } else {
                    v.max(0)
                }
            })
            .sum();
        let turnover = ["701", "702", "703", "704", "705", "706", "707", "708"]
            .iter()
            .map(|a| sources.closing.amount(a, Tip::Income))
            .sum::<i64>();
        let employees = match general.average_employees {
            Some(n) => i64::from(n),
            None => self.employees_on(end)?,
        };
        let exceeds = |code: &str| {
            LIMITS
                .lines()
                .filter(|l| !l.starts_with('#'))
                .map(|l| l.split('\t').collect::<Vec<_>>())
                .find(|f| f[1] == code)
                .is_some_and(|f| {
                    let limit = |at: usize| f[at].parse::<i64>().unwrap_or(i64::MAX);
                    let over = [
                        lei(assets) > limit(2),
                        lei(turnover) > limit(3),
                        employees > limit(4),
                    ];
                    over.into_iter().filter(|&o| o).count() >= 2
                })
        };
        Ok(if exceeds("small") {
            EntityType::Large
        } else if exceeds("micro") {
            EntityType::Small
        } else {
            EntityType::Micro
        })
    }

    fn typed_values(&self, end: NaiveDate, entity: EntityType, form: FormCode) -> Result<Typed> {
        let mut statement = self.conn.prepare_cached(
            "SELECT code, col, value FROM statement_edit
             WHERE end_date = ?1 AND entity = ?2 AND form = ?3",
        )?;
        let rows = statement.query_map(params![end, entity.code(), form.code()], |r| {
            Ok(((r.get(0)?, r.get::<_, i64>(1)? as usize), r.get(2)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn user_formulas(
        &self,
        entity: EntityType,
        form: FormCode,
    ) -> Result<HashMap<(String, usize), String>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT code, col, formula FROM statement_formula WHERE entity = ?1 AND form = ?2",
        )?;
        let rows = statement.query_map([entity.code(), form.code()], |r| {
            Ok(((r.get(0)?, r.get::<_, i64>(1)? as usize), r.get(2)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The rows of a form, with the formulas that the accountant changed.
    fn sheet(&self, form: FormCode, entity: EntityType) -> Result<Sheet> {
        let (pages, rows) = forms::layout(form, entity);
        let numbers = Numbers::of(&rows);
        let user = self.user_formulas(entity, form)?;
        let (mut formulas, mut standard) = (HashMap::new(), HashMap::new());
        let mut faults = Vec::new();
        for row in &rows {
            let (mut own, mut given) = (Vec::new(), Vec::new());
            for (at, (text, reading)) in forms::standard(form, row).into_iter().enumerate() {
                let formula = Formula::parse(&text, &numbers, reading)?;
                let changed = user.get(&(row.code.clone(), at));
                let changed = changed.map(|t| Formula::parse(t, &numbers, reading));
                own.push(match changed {
                    Some(Ok(changed)) => changed,
                    Some(Err(error)) => {
                        faults.push(format!(
                            "{} rd. {}: {error} S-a folosit formula standard.",
                            form.title(),
                            row.number
                        ));
                        formula.clone()
                    }
                    None => formula.clone(),
                });
                given.push(formula);
            }
            formulas.insert(row.code.clone(), own);
            standard.insert(row.code.clone(), given);
        }
        Ok(Sheet {
            pages,
            rows,
            numbers,
            formulas,
            standard,
            faults,
        })
    }

    fn form(
        &self,
        code: FormCode,
        entity: EntityType,
        end: NaiveDate,
        sources: &Sources,
        profit: [i64; 2],
    ) -> Result<Form> {
        let sheet = self.sheet(code, entity)?;
        let typed = self.typed_values(end, entity, code)?;
        let rows = match code {
            FormCode::F10 => simple_rows(
                &sheet,
                &typed,
                [Some(&sources.opening), Some(&sources.closing)],
            )?,
            FormCode::F20 => simple_rows(
                &sheet,
                &typed,
                [sources.previous.as_ref(), Some(&sources.closing)],
            )?,
            FormCode::F30 => {
                let mut rows = informative_rows(&sheet, &typed, sources, profit)?;
                self.count_employees(end, &mut rows)?;
                rows
            }
            _ => moved_rows(&sheet, &typed, sources)?,
        };
        let date = |d: NaiveDate| d.format("%d.%m.%Y").to_string();
        let start = date(year_start(end));
        let columns = match code {
            FormCode::F10 => vec![format!("Sold la {start}"), format!("Sold la {}", date(end))],
            FormCode::F20 => vec![
                format!("Exercițiul {}", end.year() - 1),
                format!("{start} - {}", date(end)),
            ],
            FormCode::F30 => (1..=4).map(|c| format!("Coloana {c}")).collect(),
            _ => MOVED.map(str::to_owned).to_vec(),
        };
        // The titles of the pages name the end of the year before and the end of this period.
        let before = format!("31.12.{}", end.year() - 1);
        let dated = |mut heading: Heading| {
            for title in &mut heading.columns {
                *title = title
                    .replace("{înainte}", &before)
                    .replace("{sfârșit}", &date(end));
            }
            heading
        };
        let rows = rows.into_iter().map(|mut row| {
            row.above = row.above.into_iter().map(dated).collect();
            row
        });
        Ok(Form {
            code,
            title: code.title(),
            columns,
            rows: rows.collect(),
            pages: sheet.pages.into_iter().map(dated).collect(),
        })
    }

    /// Rows 19 and 20 of form 30: the average of the general data, and the employees at the
    /// end of the period when the program has their contracts.
    fn count_employees(&self, end: NaiveDate, rows: &mut [Row]) -> Result<()> {
        let average = self.general_data()?.average_employees.map(i64::from);
        let known: bool =
            self.conn
                .query_row("SELECT EXISTS (SELECT 1 FROM employee)", [], |r| r.get(0))?;
        let now = known.then(|| self.employees_on(end)).transpose()?;
        for (code, count) in [("019", average), ("020", now)] {
            let row = rows.iter_mut().find(|r| r.code == code);
            if let Some(row) = row.filter(|r| !r.typed[1]) {
                row.values[1] = count;
            }
        }
        Ok(())
    }

    fn employees_on(&self, day: NaiveDate) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM employee WHERE hired <= ?1
             AND (last_day IS NULL OR last_day >= ?1)",
            [day],
            |r| r.get(0),
        )?)
    }

    /// Keeps a typed value over the computed one, or removes it.
    pub fn save_statement_value(&mut self, actor: &Actor, edit: &Edit) -> Result<()> {
        let open = if edit.form == FormCode::N1 {
            // The rows are the assets of the register, and all their columns can be typed.
            let assets = self.assets()?;
            let known = assets.iter().any(|a| a.asset.id.to_string() == edit.code);
            known.then_some(edit.column < notes::ASSET_COLUMNS.len())
        } else {
            let rows = forms::layout(edit.form, edit.entity).1;
            let row = rows.iter().find(|r| r.code == edit.code);
            row.map(|r| edit.column < 9 && r.has(edit.column))
        };
        if !open.ok_or(Error::UnknownRecord("Rândul"))? {
            return Err(Error::Rule("Rândul nu are această coloană".to_owned()));
        }
        if edit.value.is_some_and(|v| v.abs() > MOST) {
            return Err(Error::TooLarge);
        }
        let tx = self.conn.transaction()?;
        let key = params![
            edit.end,
            edit.entity.code(),
            edit.form.code(),
            edit.code,
            edit.column as i64
        ];
        tx.execute(
            "DELETE FROM statement_edit WHERE end_date = ?1 AND entity = ?2 AND form = ?3
             AND code = ?4 AND col = ?5",
            key,
        )?;
        if let Some(value) = edit.value {
            tx.execute(
                "INSERT INTO statement_edit VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    edit.end,
                    edit.entity.code(),
                    edit.form.code(),
                    edit.code,
                    edit.column as i64,
                    value
                ],
            )?;
        }
        let detail = format!(
            "{} {} rd. {} col. {} {:?}",
            edit.end,
            edit.form.code(),
            edit.code,
            edit.column + 1,
            edit.value
        );
        log(&tx, actor, "valoare bilanț", &detail)?;
        tx.commit()?;
        Ok(())
    }

    /// Drops the typed values of the forms and of the notes, so the books speak again.
    pub fn clear_statement_values(
        &mut self,
        actor: &Actor,
        end: NaiveDate,
        entity: EntityType,
    ) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let cleared = tx.execute(
            "DELETE FROM statement_edit WHERE end_date = ?1 AND entity = ?2",
            params![end, entity.code()],
        )?;
        if cleared > 0 {
            log(
                &tx,
                actor,
                "sume tastate șterse din bilanț",
                &format!("{end}: {cleared}"),
            )?;
        }
        tx.commit()?;
        Ok(cleared)
    }

    /// `Actualizare formule`: goes back to the standard formulas and, as the reference program does, drops
    /// the typed values of the date. Gives how many formulas and how many values went.
    pub fn restore_statement_formulas(
        &mut self,
        actor: &Actor,
        entity: EntityType,
        end: NaiveDate,
    ) -> Result<(usize, usize)> {
        let tx = self.conn.transaction()?;
        let formulas = tx.execute(
            "DELETE FROM statement_formula WHERE entity = ?1",
            [entity.code()],
        )?;
        let values = tx.execute(
            "DELETE FROM statement_edit WHERE end_date = ?1 AND entity = ?2",
            params![end, entity.code()],
        )?;
        if formulas + values > 0 {
            let detail = format!(
                "{}, {end}: {formulas} formule, {values} sume",
                entity.label()
            );
            log(&tx, actor, "formule bilanț refăcute", &detail)?;
        }
        tx.commit()?;
        Ok((formulas, values))
    }

    pub fn save_statement_formula(&mut self, actor: &Actor, edit: &FormulaEdit) -> Result<()> {
        let mut sheet = self.sheet(edit.form, edit.entity)?;
        let row = sheet.rows.iter().find(|r| r.code == edit.code);
        let row = row.ok_or(Error::UnknownRecord("Rândul"))?.clone();
        let standard = forms::standard(edit.form, &row);
        let reading = standard.get(edit.column).map(|(_, reading)| *reading);
        let Some(reading) = reading.filter(|_| Sheet::editable(&row)) else {
            return Err(Error::Rule(format!(
                "Rândul {} nu are formulă. Tastați suma.",
                row.number
            )));
        };
        let formula = Formula::parse(&edit.formula, &sheet.numbers, reading)?;
        let given = &sheet.standard[&row.code][edit.column];
        // Without a formula, or with the one of the program, there is nothing to keep.
        let own = !formula.terms.is_empty() && formula != *given;
        if own {
            self.confirm_formula(actor, &formula, given)?;
            // Every row is followed once, so a row that needs itself is found.
            if let Some(list) = sheet.formulas.get_mut(&row.code) {
                list[edit.column].clone_from(&formula);
            }
            let mut column = Column::new(sheet.column(edit.column), None, HashMap::new());
            for row in &sheet.rows {
                column.value(&row.code)?;
            }
        }
        let tx = self.conn.transaction()?;
        let key = params![
            edit.entity.code(),
            edit.form.code(),
            edit.code,
            edit.column as i64
        ];
        tx.execute(
            "DELETE FROM statement_formula
             WHERE entity = ?1 AND form = ?2 AND code = ?3 AND col = ?4",
            key,
        )?;
        if own {
            tx.execute(
                "INSERT INTO statement_formula (entity, form, code, col, formula)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    edit.entity.code(),
                    edit.form.code(),
                    edit.code,
                    edit.column as i64,
                    formula.kept()
                ],
            )?;
        }
        let said = if own {
            formula.show(&sheet.numbers)
        } else {
            "standard".to_owned()
        };
        log(
            &tx,
            actor,
            "formulă bilanț",
            &format!("{} rd. {} {said}", edit.form.code(), row.number),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Asks about what is easily typed wrong: an account that the chart does not have, and
    /// an account without its letter, which reads as an amount.
    fn confirm_formula(&self, actor: &Actor, formula: &Formula, given: &Formula) -> Result<()> {
        let chart = self.accounts()?;
        let known = |account: &str| chart.iter().any(|a| a.symbol.as_str().starts_with(account));
        for (_, operand) in &formula.terms {
            match operand {
                Operand::Account(account, _) if !account.ends_with('g') => {
                    let standard = given.terms.iter().any(|(_, o)| o == operand);
                    if !standard && !known(account) {
                        actor.confirm(format!(
                            "Contul {account} nu este în planul de conturi. Salvați totuși formula?"
                        ))?;
                    }
                }
                Operand::Number(number) if *number >= 100 && known(&number.to_string()) => {
                    actor.confirm(format!(
                        "Formula adună suma de {number} lei. Pentru contul {number} se scrie \
                         ({number}, d) sau ({number}, c). Păstrați suma?"
                    ))?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Keeps every value of the forms as they are now.
    pub fn save_statement_version(
        &mut self,
        actor: &Actor,
        end: NaiveDate,
        entity: EntityType,
        note: &str,
    ) -> Result<i64> {
        let statement = self.statement(end, Some(entity))?;
        if end.year() > ORDER_YEAR {
            actor.confirm(format!(
                "Formularele sunt cele din {ORDER}, pentru exercițiul {ORDER_YEAR}. Salvați \
                 totuși situațiile pentru {}?",
                end.year()
            ))?;
        }
        let failed = statement.checks.iter().filter(|c| !c.ok).count();
        if failed > 0 || !statement.problems.is_empty() {
            actor.confirm(format!(
                "Situațiile au {failed} corelații neîndeplinite și {} probleme. Salvați totuși?",
                statement.problems.len()
            ))?;
        }
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO statement_version (end_date, entity, source, note)
             VALUES (?1, ?2, ?3, ?4)",
            params![end, entity.code(), ORDER, note.trim()],
        )?;
        let id = tx.last_insert_rowid();
        {
            let mut insert =
                tx.prepare("INSERT INTO statement_value VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
            for form in &statement.forms {
                for row in &form.rows {
                    for (column, value) in row.values.iter().enumerate() {
                        if let Some(value) = value {
                            insert.execute(params![
                                id,
                                form.code.code(),
                                row.code,
                                column as i64,
                                value,
                                row.typed[column]
                            ])?;
                        }
                    }
                }
            }
        }
        log(&tx, actor, "salvare bilanț", &format!("#{id} {end}"))?;
        tx.commit()?;
        Ok(id)
    }

    pub fn statement_versions(&self) -> Result<Vec<Version>> {
        let mut statement = self.conn.prepare(
            "SELECT id, end_date, entity, source, saved_at, note FROM statement_version
             ORDER BY id DESC",
        )?;
        let rows = statement.query_map([], |r| {
            let entity: String = r.get(2)?;
            Ok(Version {
                id: r.get(0)?,
                end: r.get(1)?,
                entity: EntityType::from_code(&entity).unwrap_or(EntityType::Micro),
                source: r.get(3)?,
                saved_at: r.get(4)?,
                note: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn statement_version_values(&self, id: i64) -> Result<Vec<VersionValue>> {
        let mut statement = self.conn.prepare(
            "SELECT form, code, col, value, typed FROM statement_value WHERE version = ?1
             ORDER BY form, code, col",
        )?;
        let rows = statement.query_map([id], |r| {
            Ok(VersionValue {
                form: r.get(0)?,
                code: r.get(1)?,
                column: r.get::<_, i64>(2)? as usize,
                value: r.get(3)?,
                typed: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_statement_version(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        if tx.execute("DELETE FROM statement_version WHERE id = ?1", [id])? == 0 {
            return Err(Error::UnknownRecord("Versiunea"));
        }
        log(&tx, actor, "ștergere versiune bilanț", &format!("#{id}"))?;
        tx.commit()?;
        Ok(())
    }
}

/// The rows of profit and of loss in form 20.
const fn profit_rows(entity: EntityType) -> (&'static str, &'static str) {
    match entity {
        EntityType::Micro => ("008", "009"),
        _ => ("069", "070"),
    }
}

fn typed_column<'a>(rows: &'a [Definition], typed: &Typed, column: usize) -> HashMap<&'a str, i64> {
    rows.iter()
        .filter_map(|d| {
            let value = typed.get(&(d.code.clone(), column))?;
            Some((d.code.as_str(), *value))
        })
        .collect()
}

/// Forms 10 and 20: the same formula in each column, on other figures.
fn simple_rows(sheet: &Sheet, typed: &Typed, figures: [Option<&Figures>; 2]) -> Result<Vec<Row>> {
    let mut columns: Vec<Column<'_>> = figures
        .iter()
        .enumerate()
        .map(|(at, f)| Column::new(sheet.column(0), *f, typed_column(&sheet.rows, typed, at)))
        .collect();
    sheet
        .rows
        .iter()
        .map(|d| {
            let values = columns
                .iter_mut()
                .map(|c| c.value(&d.code))
                .collect::<Result<Vec<_>>>()?;
            Ok(sheet.row(d, typed, values))
        })
        .collect()
}

/// Form 30. A row has up to four columns. Balances compare 1 January with the end, income
/// and expenses compare the year before with this one. A total adds what its rows show in
/// the same column, typed values too.
fn informative_rows(
    sheet: &Sheet,
    typed: &Typed,
    sources: &Sources,
    profit: [i64; 2],
) -> Result<Vec<Row>> {
    let mut cells = Informative {
        rows: sheet.rows.iter().map(|d| (d.code.as_str(), d)).collect(),
        formulas: sheet.column(0),
        typed,
        sources,
        profit: profit[1],
        values: HashMap::new(),
        under_way: Vec::new(),
    };
    sheet
        .rows
        .iter()
        .map(|d| {
            let values = (0..4)
                .map(|column| cells.value(&d.code, column))
                .collect::<Result<Vec<_>>>()?;
            Ok(sheet.row(d, typed, values))
        })
        .collect()
}

struct Informative<'a> {
    rows: HashMap<&'a str, &'a Definition>,
    formulas: HashMap<&'a str, &'a Formula>,
    typed: &'a Typed,
    sources: &'a Sources,
    /// The profit, or the loss below zero, of the period.
    profit: i64,
    values: HashMap<(String, usize), Option<i64>>,
    under_way: Vec<(String, usize)>,
}

impl Informative<'_> {
    fn value(&mut self, code: &str, column: usize) -> Result<Option<i64>> {
        let key = (code.to_owned(), column);
        let Some(&row) = self.rows.get(code) else {
            return Err(Error::Rule(format!("Rândul {code} nu există")));
        };
        if !row.has(column) {
            return Ok(None);
        }
        if let Some(&value) = self.typed.get(&key) {
            return Ok(Some(value));
        }
        if let Some(&value) = self.values.get(&key) {
            return Ok(value);
        }
        if self.under_way.contains(&key) {
            return Err(forms::needs_itself(code));
        }
        self.under_way.push(key.clone());
        let value = self.computed(row, column)?;
        self.under_way.pop();
        self.values.insert(key, value);
        Ok(value)
    }

    fn computed(&mut self, row: &Definition, column: usize) -> Result<Option<i64>> {
        let applies = match row.formula.as_str() {
            "@profit" => Some(self.profit > 0),
            "@loss" => Some(self.profit < 0),
            "@zero" => Some(self.profit == 0),
            _ => None,
        };
        if let Some(applies) = applies {
            // The first column counts the entity, the second has the amount.
            let value = if column == 0 { 1 } else { self.profit.abs() };
            return Ok(applies.then_some(value));
        }
        if row.columns == "123" && column == 0 {
            // Overdue payments: the total is current activity plus investments.
            let parts = [self.value(&row.code, 1)?, self.value(&row.code, 2)?];
            return Ok(parts.into_iter().flatten().reduce(|a, b| a + b));
        }
        if row.columns == "1234" && column % 2 == 1 {
            return self.share_of_capital(&row.code, column - 1);
        }
        let Some(&formula) = self.formulas.get(row.code.as_str()) else {
            return Ok(None);
        };
        let flows = formula
            .terms
            .iter()
            .any(|(_, o)| matches!(o, Operand::Account(_, Tip::Income | Tip::Expense)));
        let sources = self.sources;
        let [earlier, later] = if flows {
            [sources.previous.as_ref(), Some(&sources.closing)]
        } else {
            [Some(&sources.opening), Some(&sources.closing)]
        };
        let figures = match (row.columns.as_str(), column) {
            ("123", _) => None,
            ("1", _) | ("13" | "1234", 2) => later,
            ("23", 1) => earlier,
            (_, 0) => earlier,
            _ => later,
        };
        formula.evaluate(figures, |code| self.value(code, column))
    }

    /// A part of the paid-in capital, as a percentage of the whole.
    fn share_of_capital(&mut self, code: &str, column: usize) -> Result<Option<i64>> {
        let whole = self.rows.values().find(|r| r.columns == "13");
        let Some(whole) = whole.map(|r| r.code.clone()) else {
            return Ok(None);
        };
        let (part, whole) = (self.value(code, column)?, self.value(&whole, column)?);
        Ok(part.zip(whole.filter(|w| *w > 0)).map(|(part, whole)| {
            // Half away from zero; a part is never below zero.
            (part * 200 + whole) / (whole * 2)
        }))
    }
}

/// The columns of form 40 and of the provisions.
const MOVED: [&str; 5] = [
    "Sold inițial",
    "Creșteri",
    "Reduceri",
    "Casări",
    "Sold final",
];

/// Form 40, and the provisions of the notes: balances with what moved them in the year.
fn moved_rows(sheet: &Sheet, typed: &Typed, sources: &Sources) -> Result<Vec<Row>> {
    let of = |at: usize| typed_column(&sheet.rows, typed, at);
    let moved = Some(&sources.moved);
    // Scrapping is typed, and only its totals add up.
    let totals = sheet.column(0).into_iter().filter(|(_, f)| f.is_total());
    let mut columns = [
        Column::new(sheet.column(0), Some(&sources.opening), of(0)),
        Column::new(sheet.column(1), moved, of(1)),
        Column::new(sheet.column(2), moved, of(2)),
        Column::new(totals.collect(), None, of(3)),
    ];
    let mut rows = Vec::new();
    // The form asks for the balance at the start and the movements added up.
    let mut ends = of(4);
    let by_hand = sheet.column(3);
    for row in &sheet.rows {
        let values = columns
            .iter_mut()
            .map(|c| c.value(&row.code))
            .collect::<Result<Vec<_>>>()?;
        if by_hand
            .get(row.code.as_str())
            .is_none_or(|f| f.terms.is_empty())
        {
            let amount = |at: usize| values[at].unwrap_or(0);
            let end = amount(0) + amount(1) - amount(2);
            ends.entry(&row.code).or_insert(end);
        }
        rows.push(values);
    }
    let mut end = Column::new(by_hand, Some(&sources.closing), ends);
    sheet
        .rows
        .iter()
        .zip(rows)
        .map(|(row, mut values)| {
            if !row.has(3) {
                values[3] = None;
            }
            values.push(end.value(&row.code)?);
            Ok(sheet.row(row, typed, values))
        })
        .collect()
}

/// Balances and turnover that no row of form 10 or 20 takes.
fn unallocated(sheet: &Sheet, profit_and_loss: &Sheet, sources: &Sources) -> Vec<String> {
    let terms = |sheet: &Sheet| -> Vec<(String, Tip)> {
        let operands = sheet.formulas.values().flatten().flat_map(|f| &f.terms);
        operands
            .filter_map(|(_, operand)| match operand {
                Operand::Account(account, tip) => Some((account.clone(), *tip)),
                _ => None,
            })
            .collect()
    };
    let balance_sheet = terms(sheet);
    let mut problems = Vec::new();
    let mut accounts: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
    for figures in [&sources.opening, &sources.closing] {
        for (symbol, &net) in &figures.net {
            if net != 0 && !symbol.starts_with(['6', '7', '8', '9', '!']) {
                accounts.entry(symbol).or_default().push(net);
            }
        }
    }
    for (symbol, nets) in accounts {
        for net in nets {
            let taken = balance_sheet.iter().any(|(account, tip)| {
                symbol.starts_with(account.as_str())
                    && match tip {
                        Tip::Debit => net > 0,
                        Tip::Credit => net < 0,
                        _ => true,
                    }
            });
            if !taken {
                let side = if net > 0 { "debitor" } else { "creditor" };
                let amount = crate::money::Money::from_bani(net.abs());
                problems.push(format!(
                    "Contul {symbol} are sold {side} {amount} care nu intră în niciun rând din \
                     bilanț. Repartizați suma după natura ei."
                ));
                break;
            }
        }
    }
    let profit = terms(profit_and_loss);
    for (symbol, &amount) in &sources.closing.expense {
        let taken = profit
            .iter()
            .any(|(account, _)| symbol.starts_with(account.as_str()));
        if amount != 0 && !taken {
            problems.push(format!(
                "Contul {symbol} are rulaj care nu intră în niciun rând din contul de profit și \
                 pierdere."
            ));
        }
    }
    problems
}
