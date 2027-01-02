//! Puts what was read from SAGA WEB into the books of a company: the lists, then the balance as
//! the opening one, then the stock. Everything is done on a copy of the books, which takes their
//! place only when its balance and its stock are those of SAGA WEB.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use chrono::{Local, NaiveDate};
use rusqlite::Connection;
use serde::Serialize;

use super::link::progress;
use super::web::{Part, Wanted, WebReading, figure, get, shown};
use super::{digits, stopped};
use crate::account::{Account, Function, Sides, Symbol};
use crate::catalog::{Group, GroupCategory, ItemType, Warehouse, WarehouseKind};
use crate::company::Companies;
use crate::decimal::{Price, Quantity};
use crate::import::{ImportKind, ImportOptions, Outcome};
use crate::import_file::{Fields, FileData, Record, cut};
use crate::ledger::{Actor, Ledger, Opening};
use crate::maintenance::replace_books;
use crate::money::Money;
use crate::report::{Level, TrialBalanceOptions};
use crate::stock::unit_price;
use crate::stock_import::{Incoming, OpeningOptions, plain};
use crate::{Error, Result, question};

/// How many lines a report gives of one kind.
const LISTED: usize = 200;
const NAMED: usize = 10;

/// What came of one list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WebList {
    pub what: &'static str,
    pub read: usize,
    pub added: usize,
    /// They are here with the same code, and stay as they are.
    pub known: usize,
    pub refused: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct WebReport {
    /// The first month that is worked here, and the day before it.
    pub start: String,
    pub end: NaiveDate,
    pub lists: Vec<WebList>,
    /// Rows that cannot come over, each with its reason.
    pub refused: Vec<String>,
    /// The accounts whose sums were compared, and the total of the debit balances.
    pub accounts: usize,
    pub debit: Money,
    /// The articles by warehouse that came with their stock, and those that stayed there.
    pub stock: usize,
    pub stock_left: usize,
    /// The stock came on top of movements that are here already.
    pub stock_on_top: bool,
    pub stock_value: Money,
    /// What the user must see to.
    pub differs: Vec<String>,
    pub notes: Vec<String>,
    /// The archive of the books of before.
    pub archive: Option<String>,
}

/// An account of the balance of SAGA WEB.
struct Line {
    name: String,
    /// Nothing when it is not told.
    function: Option<Function>,
    initial: Sides,
    /// Total sums, with the initial balance in them.
    prior: Sides,
    closing: Sides,
    /// Another row breaks this one down.
    parent: bool,
}

/// At most [`LISTED`] lines, and how many more there are.
fn limited(lines: &mut Vec<String>) {
    if lines.len() > LISTED {
        let more = lines.len() - LISTED;
        lines.truncate(LISTED);
        lines.push(format!("… și încă {more}"));
    }
}

/// One record of a list, in the messages about it.
fn one_of(list: &str) -> &str {
    match list {
        "Clienți" => "Clientul",
        "Furnizori" => "Furnizorul",
        "Articole" => "Articolul",
        "Gestiuni" => "Gestiunea",
        "Grupe de articole" => "Grupa",
        other => other,
    }
}

/// A question of the program as something to know.
fn unasked(question: &str) -> &str {
    question.trim_end_matches("Continuați?").trim_end()
}

fn named<'a>(names: impl ExactSizeIterator<Item = &'a str>) -> String {
    let more = if names.len() > NAMED { "…" } else { "" };
    let names: Vec<&str> = names.take(NAMED).collect();
    format!("{}{more}", names.join(", "))
}

impl Companies {
    /// Whether the books can take what is wanted, before anything is asked elsewhere. Gives the
    /// fiscal code that SAGA WEB knows the company by.
    pub fn ready_for_web(&self, actor: &Actor, code: &str, wanted: Wanted) -> Result<String> {
        if !actor.admin {
            return Err(Error::AdminOnly);
        }
        let company = self.get(code)?;
        let tax_code = digits(&company.tax_code);
        if tax_code.is_empty() {
            return Err(Error::Refused(
                "Societatea nu are cod fiscal. Completați-l în „Configurare societăți”: după el o \
                 găsește SAGA WEB",
            ));
        }
        self.ledger(code)?.ready_for_web(wanted)?;
        Ok(tax_code)
    }

    /// What would come over, without changing anything.
    pub fn look_at_web(&self, actor: &Actor, code: &str, data: &WebReading) -> Result<WebReport> {
        Ok(self.filled(actor, code, data)?.1)
    }

    /// Writes what was read into the books, after an archive of them. Nobody waits for it: who
    /// worked in the books meanwhile stops it.
    pub fn take_from_web(&self, actor: &Actor, code: &str, data: &WebReading) -> Result<WebReport> {
        self.ready_for_web(actor, code, data.wanted)?;
        let typed = self.ledger(code)?.opening()?.len();
        if data.wanted.balances && typed > 0 {
            actor.confirm(format!(
                "Soldurile inițiale scrise deja aici ({typed} conturi) se înlocuiesc cu cele din \
                 SAGA WEB. Continuați?"
            ))?;
        }
        let (filled, mut report, reached) = self.filled(actor, code, data)?;
        let company = self.get(code)?;
        let stem = Local::now()
            .format("inainte-de-preluarea-web-%d-%m-%Y")
            .to_string();
        self.idle.forget(&self.books_path(code));
        let mut live = Connection::open(self.books_path(code))?;
        live.busy_timeout(Duration::from_secs(10))?;
        let (_, archive) = replace_books(&filled.conn, &mut live, || {
            if progress(&self.ledger(code)?.conn)? != reached {
                return Err(Error::Refused(
                    "S-a lucrat în societate în timpul preluării. Nu s-a scris nimic. Reluați",
                ));
            }
            self.write_archive(&company, &stem)
        })?;
        let _ = live.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()));
        report.archive = Some(archive);
        Ok(report)
    }

    /// A copy of the books with everything in it, what was done, and how far the books were.
    fn filled(
        &self,
        actor: &Actor,
        code: &str,
        data: &WebReading,
    ) -> Result<(Ledger, WebReport, (i64, i64))> {
        self.ready_for_web(actor, code, data.wanted)?;
        let books = self.ledger(code)?;
        let reached = progress(&books.conn)?;
        let sure = Actor {
            confirmed: true,
            ..actor.clone()
        };
        let mut filling = Filling {
            books: books.scratch()?,
            actor: &sure,
            data,
            clashing: BTreeSet::new(),
            report: WebReport {
                start: data.wanted.start.title(),
                end: data.end(),
                ..WebReport::default()
            },
        };
        // The yes of the user was for the question of this work, not for those of its parts.
        question::agreed(None, || filling.all())?;
        let Filling {
            books: mut filled,
            mut report,
            ..
        } = filling;
        let day = report.end.format("%d.%m.%Y").to_string();
        filled.note(&sure, "preluare din SAGA WEB", &day)?;
        for lines in [&mut report.refused, &mut report.differs, &mut report.notes] {
            limited(lines);
        }
        Ok((filled, report, reached))
    }
}

impl Ledger {
    fn ready_for_web(&self, wanted: Wanted) -> Result<()> {
        let started = self.start_month()?;
        if wanted.balances && started.is_some() {
            return Err(Error::Refused(
                "Preluarea datelor contabile este deja validată. Devalidați-o întâi în „Preluare \
                 date contabile”, sau debifați soldurile",
            ));
        }
        if !wanted.stock {
            return Ok(());
        }
        if !wanted.balances {
            if started.is_none() {
                return Err(Error::Refused(
                    "Stocurile se pot prelua numai odată cu soldurile, sau după ce preluarea datelor \
                     contabile este validată",
                ));
            }
            self.opening_day(wanted.start)?;
        }
        if !self.stock_documents_of_opening()? {
            return Ok(());
        }
        Err(Error::Refused(
            "Societatea are deja stocuri inițiale. Ștergeți-le întâi în „Preluare stocuri inițiale”, \
             sau debifați stocurile",
        ))
    }

    fn stock_documents_of_opening(&self) -> Result<bool> {
        let sql = "SELECT 1 FROM stock_doc WHERE kind = 'opening'";
        Ok(self.conn.prepare(sql)?.exists([])?)
    }
}

struct Filling<'a> {
    books: Ledger,
    actor: &'a Actor,
    data: &'a WebReading,
    report: WebReport,
    /// Codes that are here those of other articles.
    clashing: BTreeSet<String>,
}

impl Filling<'_> {
    fn all(&mut self) -> Result<()> {
        let balance = if self.data.wanted.balances {
            let balance = self.balance()?;
            // First of all: the partners and the warehouses find their accounts with the names
            // that they have there.
            self.accounts(&balance)?;
            balance
        } else {
            BTreeMap::new()
        };
        self.groups()?;
        for (what, kind, root, part) in [
            ("Clienți", ImportKind::Customers, "clienti", Part::Customers),
            (
                "Furnizori",
                ImportKind::Suppliers,
                "furnizori",
                Part::Suppliers,
            ),
        ] {
            self.import(what, kind, root, self.data.rows(part).to_vec())?;
        }
        self.warehouses()?;
        let types = self.types()?;
        let items = self.items(&types)?;
        self.import("Articole", ImportKind::Items, "articole", items)?;
        if self.data.wanted.balances {
            self.open(&balance)?;
        }
        if self.data.wanted.stock {
            self.stock(&balance)?;
        }
        Ok(())
    }

    /// Work that the program has questions about. Nobody is asked here: each question becomes
    /// something that the user must see to. `work` changes nothing before its last question.
    fn questioned<T>(
        &mut self,
        mut work: impl FnMut(&mut Ledger, &Actor) -> Result<T>,
    ) -> Result<T> {
        let mut told: Vec<String> = Vec::new();
        loop {
            let keys = told.iter().map(|asked| question::key(asked)).collect();
            let done = question::agreed(Some(keys), || work(&mut self.books, self.actor));
            match done {
                Err(Error::Confirm(asked)) if !told.contains(&asked) => told.push(asked),
                done => {
                    let told = told.iter().map(|asked| unasked(asked).to_owned());
                    self.report.differs.extend(told);
                    return done;
                }
            }
        }
    }

    fn refuse(&mut self, what: &str, name: &str, why: &str) {
        let (one, name) = (one_of(what), shown(name));
        self.report.refused.push(format!("{one} {name}: {why}"));
    }

    fn groups(&mut self) -> Result<()> {
        let known: BTreeSet<String> = self
            .books
            .groups(GroupCategory::Items)?
            .into_iter()
            .map(|g| g.code)
            .collect();
        // By their codes, so a group comes before those in it.
        let rows = self.data.rows(Part::Groups).iter();
        let rows: BTreeMap<&str, &Fields> = rows.map(|row| (get(row, "Cod"), row)).collect();
        let mut list = WebList::of("Grupe de articole", rows.len());
        for (code, row) in rows {
            if known.contains(code) {
                list.known += 1;
                continue;
            }
            let name = match get(row, "Denumire") {
                "" => code,
                name => name,
            };
            let group = Group {
                code: code.to_owned(),
                name: name.to_owned(),
                ..Group::default()
            };
            let saved = self
                .books
                .save_group(self.actor, GroupCategory::Items, None, &group);
            self.count(&mut list, code, saved.map(|_| ()))?;
        }
        self.report.lists.push(list);
        Ok(())
    }

    fn warehouses(&mut self) -> Result<()> {
        let known: HashMap<String, String> = self
            .books
            .warehouses()?
            .into_iter()
            .map(|w| (w.code, w.name))
            .collect();
        // The stock says on which analytic of 371 the goods of a warehouse are.
        let mut accounts: HashMap<&str, BTreeSet<Symbol>> = HashMap::new();
        for row in self.data.rows(Part::Stock) {
            if let Ok(account) = get(row, "CONT").parse::<Symbol>()
                && account.synthetic() == "371"
            {
                let of = accounts.entry(get(row, "GESTIUNE")).or_default();
                of.insert(account);
            }
        }
        let mut list = WebList::of("Gestiuni", self.data.rows(Part::Warehouses).len());
        for row in self.data.rows(Part::Warehouses) {
            let code = get(row, "Cod");
            if let Some(here) = known.get(code) {
                list.known += 1;
                let there = get(row, "Denumire");
                if plain(here) != plain(there) {
                    self.report.differs.push(format!(
                        "Gestiunea {code} este aici „{here}”, iar în SAGA WEB „{}”",
                        shown(there)
                    ));
                }
                continue;
            }
            let own = accounts.get(code).filter(|all| all.len() == 1);
            let warehouse = Warehouse {
                code: code.to_owned(),
                name: get(row, "Denumire").to_owned(),
                keeper: get(row, "Gestionar").to_owned(),
                analytic_371: own
                    .and_then(|all| all.first().cloned())
                    .filter(Symbol::is_analytic),
                ..Warehouse::default()
            };
            let saved = self.books.save_warehouse(self.actor, None, &warehouse);
            self.count(&mut list, code, saved.map(|_| ()))?;
        }
        if list.added > 0 {
            self.report.notes.push(
                "Gestiunile noi sunt cantitativ-valorice, la cost: SAGA WEB nu spune felul lor. Dacă \
                 una este global-valorică sau la preț de vânzare, faceți-o întâi aici, cu același \
                 cod, apoi citiți din nou"
                    .to_owned(),
            );
        }
        self.report.lists.push(list);
        Ok(())
    }

    /// A record of a list was saved, or broke a rule.
    fn count(&mut self, list: &mut WebList, name: &str, saved: Result<()>) -> Result<()> {
        match saved {
            Ok(()) => list.added += 1,
            Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error),
            Err(error) => {
                list.refused += 1;
                self.refuse(list.what, name, &error.to_string());
            }
        }
        Ok(())
    }

    /// The types of the articles that are not here, by their codes there, with the codes that they
    /// get here. Only the stock tells the name and the account of a type.
    fn types(&mut self) -> Result<HashMap<String, String>> {
        let known = self.books.item_types()?;
        let mut told: HashMap<&str, (&str, Option<Symbol>)> = HashMap::new();
        for row in self.data.rows(Part::Stock) {
            let account = get(row, "CONT").parse::<Symbol>().ok();
            let account = account.and_then(|a| a.synthetic().parse().ok());
            told.entry(get(row, "TIP"))
                .or_insert((get(row, "DEN_TIP"), account));
        }
        let wanted = self.data.rows(Part::Items).iter();
        let wanted: BTreeSet<&str> = wanted.map(|row| get(row, "Tip")).collect();
        let mut made = HashMap::new();
        for code in wanted {
            if code.is_empty() {
                continue;
            }
            let (name, account) = told.get(code).cloned().unwrap_or_default();
            // The code of a type is given by each program, so the name says more. One that an
            // earlier reading made without a name has a name of its own.
            let nameless = format!("Tipul {} din SAGA WEB", shown(code));
            let named = |text: &str| {
                let named = known.iter().find(|t| plain(&t.name) == plain(text));
                named.filter(|_| !text.is_empty()).map(|t| t.code.clone())
            };
            if let Some(same) = named(name).or_else(|| named(&nameless)) {
                made.insert(code.to_owned(), same);
                continue;
            }
            let here = known.iter().find(|t| t.code == code);
            if let Some(here) = here.filter(|t| account.is_none() || t.account == account) {
                if !name.is_empty() {
                    self.report.notes.push(format!(
                        "Tipul de articol {code} se numește în SAGA WEB „{}”, iar aici „{}”",
                        shown(name),
                        here.name
                    ));
                }
                continue;
            }
            let like = known
                .iter()
                .find(|t| account.is_some() && t.account == account)
                .or_else(|| known.first())
                .ok_or(Error::UnknownRecord("Tipul de articol"))?;
            let new = ItemType {
                name: match shown(name) {
                    name if name.is_empty() => nameless,
                    name => name,
                },
                ..like.clone()
            };
            let saved = self.books.save_item_type(self.actor, None, &new)?;
            self.report.differs.push(format!(
                "S-a făcut tipul de articol {} „{}”, cu conturile tipului „{}”. Verificați-le în \
                 „Tipuri de articole”",
                saved.code, saved.name, like.name
            ));
            made.insert(code.to_owned(), saved.code);
        }
        Ok(made)
    }

    /// The articles, with their group, which only the stock tells, with the types as they are here,
    /// and with as many decimals as are kept here.
    fn items(&mut self, types: &HashMap<String, String>) -> Result<Vec<Fields>> {
        let here: HashMap<String, String> = self
            .books
            .items()?
            .into_iter()
            .map(|item| (item.code, item.name))
            .collect();
        let groups = self.books.groups(GroupCategory::Items)?;
        let mut of: HashMap<&str, &str> = HashMap::new();
        for row in self.data.rows(Part::Stock) {
            let named = get(row, "GRUPA");
            let group = groups
                .iter()
                .find(|g| g.code == named || plain(&g.name) == plain(named));
            if let Some(group) = group.filter(|_| !named.is_empty()) {
                of.insert(get(row, "COD_ART"), &group.code);
            }
        }
        let mut items = self.data.rows(Part::Items).to_vec();
        for item in &mut items {
            for (field, places) in [
                ("pret", 4),
                ("prettva", 4),
                ("greutate", 3),
                ("greutateb", 3),
            ] {
                // An empty price leaves the other one to count.
                if get(item, field).is_empty() {
                    continue;
                }
                let Some(units) = figure(item, field, places) else {
                    continue;
                };
                let text = match places {
                    4 => Price::from_units(units).to_string(),
                    _ => Quantity::from_units(units).to_string(),
                };
                item.insert(field.to_owned(), text);
            }
            let (code, name) = (get(item, "cod"), get(item, "denumire"));
            if let Some(own) = here.get(code).filter(|own| plain(own) != plain(name)) {
                self.report.differs.push(format!(
                    "Codul de articol {code} este aici „{own}”, iar în SAGA WEB „{}”. Stocul lui nu \
                     vine. Schimbați aici denumirea, apoi verificați din nou",
                    shown(name)
                ));
                self.clashing.insert(code.to_owned());
            }
            let kind = match get(item, "tip") {
                "" => "01".to_owned(),
                kind => types.get(kind).cloned().unwrap_or_else(|| kind.to_owned()),
            };
            item.insert("tip".to_owned(), kind);
            if let Some(group) = of.get(get(item, "cod")) {
                item.insert("grupa".to_owned(), (*group).to_owned());
            }
        }
        Ok(items)
    }

    /// A list through "Import date", by the codes: an account of a partner carries its code.
    fn import(
        &mut self,
        what: &'static str,
        kind: ImportKind,
        root: &str,
        rows: Vec<Fields>,
    ) -> Result<()> {
        let mut list = WebList::of(what, rows.len());
        let records = rows.into_iter().map(|fields| Record {
            fields,
            lines: Vec::new(),
        });
        let data = FileData {
            root: root.to_owned(),
            columns: Vec::new(),
            records: records.collect(),
        };
        let options = ImportOptions {
            sync: "code".to_owned(),
            ..ImportOptions::default()
        };
        let done = self
            .books
            .import(self.actor, kind, "SAGA WEB", &data, &options)?;
        for row in done.rows {
            match row.outcome {
                Outcome::Added | Outcome::Updated => list.added += 1,
                Outcome::Skipped => list.known += 1,
                Outcome::Failed => list.refused += 1,
            }
            if row.outcome == Outcome::Failed {
                self.refuse(what, &row.label, &row.message);
            } else if let Some((_, warning)) = row.message.split_once("Atenție: ") {
                let (one, name) = (one_of(what), shown(&row.label));
                let warning = shown(warning);
                let told = format!("{one} {name}: {}", unasked(&warning));
                // What is here with the same code is perhaps another one.
                if row.outcome == Outcome::Skipped {
                    self.report.differs.push(told);
                } else {
                    self.report.notes.push(told);
                }
            }
        }
        self.report.lists.push(list);
        Ok(())
    }

    /// The balance by account. In January the balances at the end of the year before are all there
    /// is; later in the year the initial ones and the total sums are needed too.
    fn balance(&self) -> Result<BTreeMap<Symbol, Line>> {
        let january = self.data.wanted.start.is_january();
        let mut lines: BTreeMap<Symbol, Line> = BTreeMap::new();
        let mut wrong = Vec::new();
        for row in self.data.rows(Part::Balance) {
            let text = get(row, "CONT");
            // The sums of a class or of the whole balance, when it has such rows.
            let title = text.len() < 3 || plain(text).starts_with("total");
            if title {
                continue;
            }
            let amount = |field| figure(row, field, 2).map(Money::from_bani);
            let sides = |debit, credit| Some(Sides::new(amount(debit)?, amount(credit)?));
            let symbol = text.parse::<Symbol>();
            let sums = (
                sides("DEB_INIT", "CRED_INIT"),
                sides("TOTAL_DEB", "TOTAL_CRED"),
                sides("FIN_D", "FIN_C"),
            );
            // A symbol that cannot be used here is no loss while nothing stands on it.
            let nothing = [sums.0, sums.1, sums.2] == [Some(Sides::default()); 3];
            if symbol.is_err() && nothing {
                continue;
            }
            let (Ok(symbol), (Some(initial), Some(total), Some(closing))) = (symbol, sums) else {
                wrong.push(format!("{} (nu se poate citi)", shown(text)));
                continue;
            };
            if total.net() != closing.net() {
                wrong.push(format!(
                    "{symbol} (total sume {}, sold final {})",
                    total.net(),
                    closing.net()
                ));
            }
            let (initial, prior) = if january {
                (closing, closing)
            } else {
                (initial, total)
            };
            let line = Line {
                name: cut(get(row, "DENUMIRE"), 100).trim().to_owned(),
                function: Function::from_code(get(row, "TIP")),
                initial,
                prior,
                closing,
                parent: false,
            };
            if lines.contains_key(&symbol) {
                wrong.push(format!("{symbol} (apare de două ori)"));
            }
            lines.insert(symbol, line);
        }
        if !wrong.is_empty() {
            return Err(stopped(vec![format!(
                "Balanța din SAGA WEB nu se leagă la conturile: {}.",
                named(wrong.iter().map(String::as_str))
            )]));
        }
        if lines.is_empty() {
            return Err(stopped(vec![format!(
                "SAGA WEB nu are nicio sumă în balanța de la {}. Alegeți altă lună de începere, sau \
                 debifați soldurile.",
                self.report.end.format("%d.%m.%Y")
            )]));
        }
        let parents: BTreeSet<Symbol> = lines
            .keys()
            .filter_map(|symbol| above(symbol, &lines))
            .collect();
        for parent in parents {
            if let Some(line) = lines.get_mut(&parent) {
                line.parent = true;
            }
        }
        Ok(lines)
    }

    fn accounts(&mut self, balance: &BTreeMap<Symbol, Line>) -> Result<()> {
        let known: BTreeMap<Symbol, Account> = self
            .books
            .accounts()?
            .into_iter()
            .map(|account| (account.symbol.clone(), account))
            .collect();
        let mut list = WebList::of("Conturi", balance.len());
        for (symbol, line) in balance {
            if let Some(account) = known.get(symbol) {
                list.known += 1;
                let other = !line.name.is_empty() && plain(&account.name) != plain(&line.name);
                if symbol.is_analytic() && other {
                    self.report.differs.push(format!(
                        "Contul {symbol} este aici „{}”, iar în SAGA WEB „{}”. Soldul lui vine pe el",
                        account.name,
                        shown(&line.name)
                    ));
                }
                if let Some(function) = line.function.filter(|own| *own != account.function) {
                    self.report.notes.push(format!(
                        "Contul {symbol} era aici de tip {}, iar în SAGA WEB este de tip {}. S-a luat \
                         tipul de acolo",
                        account.function.code(),
                        function.code()
                    ));
                    let account = Account {
                        function,
                        ..account.clone()
                    };
                    self.books.update_account(self.actor, &account)?;
                }
                continue;
            }
            let account = |symbol: Symbol| Account {
                name: if line.name.is_empty() {
                    format!("CONT {symbol}")
                } else {
                    line.name.clone()
                },
                symbol,
                function: line.function.unwrap_or(Function::Both),
                blocked: false,
                closing_account: None,
            };
            // An analytic balance can leave the account above out.
            let synthetic: Symbol = symbol.synthetic().parse()?;
            if !known.contains_key(&synthetic) && !balance.contains_key(&synthetic) {
                match self.books.account(&synthetic) {
                    Err(Error::UnknownAccount(_)) => {
                        self.books.add_account(self.actor, &account(synthetic))?;
                    }
                    other => drop(other?),
                }
            }
            self.books
                .add_account(self.actor, &account(symbol.clone()))?;
            list.added += 1;
        }
        self.report.lists.push(list);
        Ok(())
    }

    /// Writes the opening balances, validates them, and compares what the books say then.
    fn open(&mut self, balance: &BTreeMap<Symbol, Line>) -> Result<()> {
        for line in self.books.opening()? {
            let empty = Opening {
                initial: Sides::default(),
                prior: Sides::default(),
                ..line
            };
            self.books.set_opening(self.actor, &empty)?;
        }
        for (account, initial, prior) in own_sums(balance, self.data.wanted.start.is_january()) {
            let line = Opening {
                account,
                initial,
                prior,
            };
            self.books.set_opening(self.actor, &line)?;
        }
        let start = self.data.wanted.start;
        match self.questioned(|books, actor| books.validate_opening(actor, start)) {
            Err(Error::Unbalanced { debit, credit }) => {
                return Err(stopped(vec![format!(
                    "Totalurile balanței din SAGA WEB nu sunt egale: debit {debit}, credit {credit}."
                )]));
            }
            done => done?,
        }
        self.compare_balance(balance)?;

        let open = |class: [char; 2]| {
            let held = balance.iter().filter(move |(symbol, line)| {
                !symbol.is_analytic()
                    && symbol.as_str().starts_with(class)
                    && !line.closing.net().is_zero()
            });
            held.map(|(symbol, _)| symbol.as_str()).collect::<Vec<_>>()
        };
        let results = open(['6', '7']);
        if !results.is_empty() {
            self.report.differs.push(format!(
                "Conturi de cheltuieli și venituri cu sold la {}: {}. Luna nu este închisă în SAGA \
                 WEB. Închideți-o acolo, apoi citiți din nou",
                self.report.end.format("%d.%m.%Y"),
                named(results.into_iter())
            ));
        }
        let markup = balance.iter().any(|(symbol, line)| {
            !symbol.is_analytic() && symbol.as_str() == "378" && !line.closing.net().is_zero()
        });
        if markup && self.data.wanted.stock {
            self.report.differs.push(
                "Contul 378 are sold, deci o gestiune este la preț de vânzare. Stocul ei vine la \
                 cost. Faceți întâi aici gestiunea, cu același cod și cu evidența la preț de vânzare, \
                 apoi citiți din nou"
                    .to_owned(),
            );
        }
        Ok(())
    }

    fn compare_balance(&mut self, balance: &BTreeMap<Symbol, Line>) -> Result<()> {
        let start = self.data.wanted.start;
        let options = TrialBalanceOptions {
            level: Level::Analytic,
            off_balance: true,
            ..TrialBalanceOptions::default()
        };
        let here = self
            .books
            .trial_balance(start.first_day(), start.last_day(), &options)?;
        let here: HashMap<&str, _> = here
            .rows
            .iter()
            .map(|row| (row.account.as_str(), &row.columns))
            .collect();
        let mut wrong = Vec::new();
        for (symbol, line) in balance {
            // An account between two others has no row of its own here.
            if line.parent && symbol.is_analytic() {
                continue;
            }
            let row = here.get(symbol.as_str());
            let (initial, prior) = row.map(|r| (r.initial, r.prior)).unwrap_or_default();
            let equal = initial.net() == line.initial.net()
                && if start.is_january() {
                    prior.net() == line.prior.net()
                } else {
                    prior == line.prior
                };
            if !equal {
                wrong.push(symbol.as_str());
            }
            self.report.accounts += 1;
            // As the last line of their balance says it: each account once.
            if !symbol.is_off_balance() && above(symbol, balance).is_none() {
                self.report.debit += line.closing.debit;
            }
        }
        if wrong.is_empty() {
            return Ok(());
        }
        Err(stopped(vec![format!(
            "Soldurile de aici nu ies la fel cu cele din SAGA WEB la conturile: {}.",
            named(wrong.into_iter())
        )]))
    }

    fn stock(&mut self, balance: &BTreeMap<Symbol, Line>) -> Result<()> {
        let catalog = self.books.catalog()?;
        let items: HashMap<&str, i64> = catalog
            .items
            .values()
            .map(|item| (item.code.as_str(), item.id))
            .collect();
        let groups: BTreeSet<String> = self
            .books
            .groups(GroupCategory::Items)?
            .into_iter()
            .flat_map(|g| [plain(&g.name), plain(&g.code)])
            .collect();
        let mut rows = Vec::new();
        let mut wanted: BTreeMap<(String, String), (i64, Money)> = BTreeMap::new();
        let mut on_account: BTreeMap<Symbol, Money> = BTreeMap::new();
        let mut left = Vec::new();
        for (at, row) in self.data.rows(Part::Stock).iter().enumerate() {
            let text = |field| get(row, field).to_owned();
            let (code, place) = (text("COD_ART"), text("GESTIUNE"));
            let (Some(quantity), Some(value)) = (
                figure(row, "CANT_FIN", 3),
                figure(row, "VALOARE", 2).map(Money::from_bani),
            ) else {
                left.push((code, "cantitatea sau valoarea nu este un număr".to_owned()));
                continue;
            };
            if quantity == 0 && value.is_zero() {
                continue;
            }
            let item = items.get(code.as_str()).copied();
            let no_stock = match item {
                Some(id) => catalog.item_type(id)?.unstocked,
                None => false,
            };
            let kind = catalog.warehouses.values().find(|w| w.code == place);
            let why = if quantity <= 0 || value.is_negative() {
                format!(
                    "cantitate {}, valoare {value} în gestiunea {}",
                    Quantity::from_units(quantity),
                    shown(&place)
                )
            } else if item.is_none() {
                "nu este în lista de articole".to_owned()
            } else if self.clashing.contains(&code) {
                "codul este aici al altui articol".to_owned()
            } else if no_stock {
                "tipul lui nu ține stoc".to_owned()
            } else if kind.is_some_and(|w| w.kind != WarehouseKind::QuantityValue) {
                format!("gestiunea {} este global-valorică", shown(&place))
            } else {
                String::new()
            };
            if !why.is_empty() {
                left.push((code, why));
                continue;
            }
            let group = text("GRUPA");
            let quantity = Quantity::from_units(quantity);
            let sum = wanted.entry((place.clone(), code.clone())).or_default();
            sum.0 += quantity.units();
            sum.1 += value;
            if let Ok(account) = get(row, "CONT").parse::<Symbol>() {
                *on_account.entry(account).or_default() += value;
            }
            rows.push(Incoming {
                row: at + 1,
                code,
                name: text("DENUMIRE"),
                unit: text("UM"),
                barcode: text("COD_BARE"),
                quantity,
                price: unit_price(value, quantity),
                value: Some(value),
                item_type: text("TIP"),
                warehouse_code: place,
                warehouse_name: text("DEN_GEST"),
                group: if groups.contains(&plain(&group)) {
                    group
                } else {
                    String::new()
                },
                ..Incoming::default()
            });
        }
        self.report.stock_left = left.len();
        for (code, why) in left {
            self.report
                .differs
                .push(format!("Stocul articolului {}: {why}", shown(&code)));
        }
        if rows.is_empty() {
            if self.report.stock_left > 0 {
                return Ok(());
            }
            let day = self.report.end.format("%d.%m.%Y");
            let none = format!("SAGA WEB nu are stocuri la {day}");
            self.report.notes.push(none);
            return Ok(());
        }
        let options = OpeningOptions {
            month: Some(self.data.wanted.start),
            ..OpeningOptions::default()
        };
        let refused = |error| match error {
            Error::Report(lines) => stopped(lines),
            other => other,
        };
        let added = self
            .books
            .add_opening(self.actor, &rows, &options)
            .map_err(refused)?;
        let before = self.report.differs.len();
        let validated = self
            .questioned(|books, actor| books.validate_opening_stock(actor))
            .map_err(refused)?;
        // The one question that it has.
        self.report.stock_on_top = self.report.differs.len() > before;
        let warnings = added.warnings.into_iter().chain(validated.warnings);
        self.report.differs.extend(warnings);
        self.compare_stock(wanted)?;
        // What stands on the accounts of the stock is there to be compared with the stock itself.
        for (account, value) in on_account {
            let Some(line) = balance.get(&account) else {
                continue;
            };
            if line.closing.net() != value {
                self.report.notes.push(format!(
                    "Pe contul {account} este soldul {}, iar stocurile lui au valoarea {value}",
                    line.closing.net()
                ));
            }
        }
        Ok(())
    }

    fn compare_stock(&mut self, wanted: BTreeMap<(String, String), (i64, Money)>) -> Result<()> {
        let codes: HashMap<i64, String> = self
            .books
            .warehouses()?
            .into_iter()
            .map(|w| (w.id, w.code))
            .collect();
        let mut here: BTreeMap<(String, String), (i64, Money)> = BTreeMap::new();
        for line in self.books.opening_stock()?.lines {
            let place = codes.get(&line.warehouse).cloned().unwrap_or_default();
            let sum = here.entry((place, line.code)).or_default();
            sum.0 += line.quantity.units();
            sum.1 += line.value;
        }
        if here != wanted {
            return Err(stopped(vec![
                "Stocurile de aici nu ies la fel cu cele din SAGA WEB.".to_owned(),
            ]));
        }
        self.report.stock = wanted.len();
        self.report.stock_value = wanted.values().map(|(_, value)| *value).sum();
        Ok(())
    }
}

impl WebList {
    fn of(what: &'static str, read: usize) -> WebList {
        WebList {
            what,
            read,
            added: 0,
            known: 0,
            refused: 0,
        }
    }
}

/// The next account above that the balance has too.
fn above(symbol: &Symbol, balance: &BTreeMap<Symbol, Line>) -> Option<Symbol> {
    let mut text = symbol.as_str();
    while let Some((upper, _)) = text.rsplit_once('.') {
        let upper_symbol: Symbol = upper.parse().ok()?;
        if balance.contains_key(&upper_symbol) {
            return Some(upper_symbol);
        }
        text = upper;
    }
    None
}

/// The sums that stand on each account itself: those of an account with analytics hold the ones
/// of its analytics too, and what is left was written on the account directly.
fn own_sums(balance: &BTreeMap<Symbol, Line>, january: bool) -> Vec<(Symbol, Sides, Sides)> {
    let mut own: BTreeMap<&Symbol, (Sides, Sides)> = balance
        .iter()
        .map(|(symbol, line)| (symbol, (line.initial, line.prior)))
        .collect();
    let less = |from: &mut Sides, what: Sides| {
        from.debit -= what.debit;
        from.credit -= what.credit;
    };
    for (symbol, line) in balance {
        if let Some(upper) = above(symbol, balance)
            && let Some(sums) = own.get_mut(&upper)
        {
            less(&mut sums.0, line.initial);
            less(&mut sums.1, line.prior);
        }
    }
    let sums = own.into_iter().map(|(symbol, (initial, prior))| {
        let line = &balance[symbol];
        // A balance of an account stands on one side, also when its analytics have both.
        let one_side = |sides: Sides| {
            if line.parent {
                line.function.unwrap_or(Function::Both).split(sides.net())
            } else {
                sides
            }
        };
        let prior = if january { one_side(prior) } else { prior };
        (symbol.clone(), one_side(initial), prior)
    });
    sums.filter(|(_, initial, prior)| !(initial.is_zero() && prior.is_zero()))
        .collect()
}
