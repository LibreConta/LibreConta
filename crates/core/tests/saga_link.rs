//! The link with the database of SAGA C, tried on copies of databases that SAGA itself made.
//! They are not part of the program: without `SAGA_DB_DIR` there is nothing to try, and
//! without `LIBRECONTA_ISQL` (a command that runs the script of its input on a database)
//! nothing can be written.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::{day, header, lei, payment, sym, user};
use libreconta_core::Result;
use libreconta_core::asset::{Asset, AssetEvent, EventKind};
use libreconta_core::associated::AssociatedInput;
use libreconta_core::catalog::Item;
use libreconta_core::closing::Step;
use libreconta_core::company::Companies;
use libreconta_core::decimal::Quantity;
use libreconta_core::deferral::{Deferral, DeferralKind};
use libreconta_core::document::{Direction, DocumentFilter, NewLine};
use libreconta_core::firebird::{Database, Value};
use libreconta_core::fx::{FxHeader, NewFxLine, TariffPosition};
use libreconta_core::fx_treasury::FxPayment;
use libreconta_core::ledger::{Ledger, NewEntry};
use libreconta_core::money::Money;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::period::Month;
use libreconta_core::saga::{Firebird, Keep, LinkMode, SagaSync};
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{NewStockLine, RecipeLine, StockHeader};
use libreconta_core::treasury::Allocation;

struct Tool(PathBuf);

impl Firebird for Tool {
    fn run(&self, database: &Path, script: &[u8]) -> Result<String> {
        if let Some(copy) = std::env::var_os("SAGA_SCRIPT_COPY") {
            std::fs::write(copy, script).unwrap();
        }
        let mut child = Command::new(&self.0)
            .arg(database)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        // It answers while it still reads: both at once, or both wait for ever.
        let mut input = child.stdin.take().unwrap();
        let done = std::thread::scope(|scope| {
            scope.spawn(move || input.write_all(script));
            child.wait_with_output()
        })?;
        let text = String::from_utf8_lossy(&done.stdout).into_owned();
        Ok(text + &String::from_utf8_lossy(&done.stderr))
    }
}

struct Both {
    folder: tempfile::TempDir,
    companies: Companies,
    code: String,
    file: PathBuf,
}

fn tool() -> Option<Tool> {
    std::env::var_os("LIBRECONTA_ISQL").map(|p| Tool(p.into()))
}

/// The moments of the reference company: name and database.
fn moments() -> Vec<(String, PathBuf)> {
    let Some(folder) = std::env::var_os("SAGA_DB_DIR") else {
        return Vec::new();
    };
    let mut all: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|d| d.unwrap())
        .map(|d| {
            (
                d.file_name().into_string().unwrap(),
                d.path().join("0001.fdb"),
            )
        })
        .filter(|m| m.1.is_file())
        .collect();
    // One of them holds a second company: it pays no VAT and has an asset with operations.
    if let Some(asset) = all.iter().find(|m| m.0 == "asset-2") {
        let second = asset.1.with_file_name("0002.fdb");
        all.push(("asset-2b".into(), second));
    }
    all.sort();
    if let Ok(only) = std::env::var("ONLY") {
        all.retain(|m| m.0.contains(&only));
    }
    all
}

/// A copy of a database in a folder like that of SAGA, taken over and linked.
fn linked(database: &Path, mode: LinkMode, engine: Option<&Tool>) -> Both {
    let folder = tempfile::tempdir().unwrap();
    let saga = folder.path().join("saga").join("0001");
    std::fs::create_dir_all(&saga).unwrap();
    let file = saga.join("cont_baza.fdb");
    std::fs::copy(database, &file).unwrap();
    let mut companies = Companies::open(&folder.path().join("date")).unwrap();
    let mut found = companies.saga_companies(&file).unwrap().remove(0);
    found.name = "Probă SRL".into();
    let report = companies.take_from_saga(&user(), &found, None).unwrap();
    let mut both = Both {
        folder,
        companies,
        code: report.code,
        file,
    };
    let done = both
        .companies
        .link_to_saga(
            &user(),
            &both.code,
            mode,
            Some(&both.file),
            engine.map(|e| e as _),
        )
        .unwrap();
    assert!(done.done, "{done:?}");
    both
}

impl Both {
    fn ledger(&self) -> Ledger {
        self.companies.ledger(&self.code).unwrap()
    }

    fn sync(&mut self, keep: &[(&str, Keep)]) -> SagaSync {
        let keep: HashMap<String, Keep> = keep.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect();
        let tool = tool();
        self.companies
            .sync_with_saga(
                &user(),
                &self.code,
                tool.as_ref().map(|t| t as _),
                &keep,
                false,
            )
            .unwrap_or_else(|e| panic!("{e}"))
    }

    /// The database of SAGA taken over again, as a new company.
    fn there(&self) -> Ledger {
        let folder = self
            .folder
            .path()
            .join(format!("alt-{:?}", std::time::Instant::now()));
        let mut companies = Companies::open(&folder).unwrap();
        let mut found = companies.saga_companies(&self.file).unwrap().remove(0);
        found.name = "Probă SRL".into();
        let report = companies.take_from_saga(&user(), &found, None).unwrap();
        let differs: Vec<_> = report
            .differs
            .iter()
            // The accelerated asset of one of them, and the one with two revaluations.
            .filter(|d| !d.contains(" MASINA") && !d.contains(" LAPTOP"))
            .collect();
        assert!(differs.is_empty(), "{differs:?}");
        companies.ledger(&report.code).unwrap()
    }

    fn assert_equal(&self) {
        let (here, there) = (self.ledger(), self.there());
        assert_eq!(trial(&here), trial(&there));
        for direction in [Direction::In, Direction::Out] {
            assert_eq!(documents(&here, direction), documents(&there, direction));
        }
        assert_eq!(stock(&here), stock(&there));
        assert_eq!(kinds(&here), kinds(&there));
        assert_eq!(here.verify().unwrap(), there.verify().unwrap());
    }

    fn change_saga(&self, sql: &str) {
        let answer = tool().unwrap().run(&self.file, sql.as_bytes()).unwrap();
        assert!(!answer.contains("Statement failed"), "{answer}");
    }
}

fn trial(ledger: &Ledger) -> Vec<String> {
    let mut all: Vec<String> = ledger
        .entries(day("2020-01-01"), day("2030-12-31"))
        .unwrap()
        .iter()
        .map(|e| {
            format!(
                "{} {} {}={} {}",
                e.date, e.document, e.debit, e.credit, e.amount
            )
        })
        .collect();
    all.sort();
    all
}

fn documents(ledger: &Ledger, direction: Direction) -> Vec<String> {
    let mut all: Vec<String> = ledger
        .documents(direction, &DocumentFilter::default())
        .unwrap()
        .iter()
        .map(|d| {
            let lines = ledger.lines(d.id).unwrap().len();
            format!(
                "{} {} {} {} {} {} {lines}",
                d.header.number, d.header.date, d.total, d.vat, d.unpaid, d.validated
            )
        })
        .collect();
    all.sort();
    all
}

fn stock(ledger: &Ledger) -> Vec<String> {
    let mut sums = std::collections::BTreeMap::new();
    for m in ledger.stock_book(None).unwrap().movements {
        let sum = sums.entry((m.item, m.warehouse)).or_insert((0, 0));
        sum.0 += m.quantity.units();
        sum.1 += m.value.cost.bani();
    }
    let items = ledger.items().unwrap();
    let item = |id: i64| items.iter().find(|i| i.id == id).unwrap().code.clone();
    let mut all: Vec<String> = sums
        .into_iter()
        .map(|((i, w), (q, v))| format!("{} {w} {q} {v}", item(i)))
        .collect();
    all.sort();
    all
}

/// Assets, deferrals, recipes, price changes and scrappings.
fn kinds(ledger: &Ledger) -> Vec<String> {
    let mut all = Vec::new();
    for a in ledger.assets().unwrap() {
        let plan = ledger.asset_plan(a.asset.id).unwrap();
        all.push(format!(
            "asset {} {} {} {:?} {:?} {} {} {}",
            a.asset.number,
            plain(&a.asset.name),
            a.asset.value,
            a.asset.remaining,
            a.asset.remaining_months,
            a.inventory,
            a.recorded,
            plan.len(),
        ));
        for e in ledger.asset_events(a.asset.id).unwrap() {
            all.push(format!(
                "event {:?} {} {} {}",
                e.kind, e.date, e.document, e.amount
            ));
        }
    }
    for d in ledger.deferrals().unwrap() {
        all.push(format!(
            "deferral {:?} {} {} {} {:?} {:?} {}",
            d.kind,
            d.number,
            d.start,
            d.value,
            d.value_left,
            d.months_left,
            plain(&d.notes)
        ));
    }
    let items = ledger.items().unwrap();
    let code = |id: i64| items.iter().find(|i| i.id == id).unwrap().code.clone();
    for item in &items {
        for part in ledger.recipe(item.id).unwrap() {
            all.push(format!(
                "recipe {} {} {}",
                item.code,
                code(part.component),
                part.quantity
            ));
        }
    }
    for kind in [StockKind::Price, StockKind::Scrap, StockKind::Use] {
        for d in ledger
            .stock_documents(kind, day("2020-01-01"), day("2030-12-31"))
            .unwrap()
        {
            for l in ledger.stock_document(d.id).unwrap().1 {
                all.push(format!(
                    "{kind:?} {} {} {} {} {} {} {} {:?}",
                    d.header.number,
                    d.header.date,
                    d.validated,
                    l.code,
                    l.quantity,
                    l.price,
                    l.value,
                    l.previous
                ));
            }
        }
    }
    all.sort();
    all
}

/// Without the letters that SAGA does not have.
fn plain(text: &str) -> String {
    let folded = |c| match c {
        'ă' | 'â' => 'a',
        'ș' => 's',
        'ț' => 't',
        c => c,
    };
    text.chars().map(folded).collect()
}

/// The rows of a table of SAGA, by some of their columns.
fn rows_of(file: &Path, table: &str, columns: &[&str]) -> Vec<String> {
    let db = Database::open(file).unwrap();
    let table = db.table(table).unwrap();
    let mut all = Vec::new();
    db.rows(table, &mut |row| {
        let shown = columns.iter().map(|c| {
            let at = table.columns.iter().find(|t| t.0 == *c).unwrap().1;
            match row.values.get(at) {
                None | Some(Value::Null | Value::Number(0, _)) => "-".to_owned(),
                Some(Value::Text(text)) if text.trim().is_empty() => "-".to_owned(),
                Some(value) => format!("{value:?}"),
            }
        });
        all.push(shown.collect::<Vec<_>>().join(" "));
        Ok(())
    })
    .unwrap();
    all.sort();
    all
}

fn entry(
    date: &str,
    document: &str,
    debit: &str,
    credit: &str,
    amount: &str,
    text: &str,
) -> NewEntry {
    NewEntry {
        date: day(date),
        document: document.into(),
        debit: sym(debit),
        credit: sym(credit),
        amount: lei(amount),
        explanation: text.into(),
        kind: String::new(),
    }
}

#[test]
fn reading_follows_saga_and_never_writes() {
    for (name, database) in moments() {
        println!("{name}");
        let mut both = linked(&database, LinkMode::Read, None);
        let bytes = std::fs::read(&both.file).unwrap();
        both.assert_equal();
        let again = both.sync(&[]);
        assert_eq!(
            (again.to_saga_count, again.from_saga_count),
            (0, 0),
            "{again:?}"
        );
        // What is worked here stays here.
        both.ledger()
            .post(
                &user(),
                &entry("2026-12-20", "X1", "628", "5121", "10", "aici"),
            )
            .unwrap();
        let done = both.sync(&[]);
        assert!(done.done);
        assert_eq!(done.notes.len(), 1, "{done:?}");
        assert_eq!(std::fs::read(&both.file).unwrap(), bytes);
    }
}

/// Work of every kind that goes over.
fn work(ledger: &mut Ledger, month: &str) -> i64 {
    let on = |day: &str| format!("{month}-{day}");
    let partner = |ledger: &mut Ledger, kind, name: &str| {
        let new = Partner {
            name: name.into(),
            tax_code: "RO98765438".into(),
            city: "Iași".into(),
            ..Partner::default()
        };
        ledger.save_partner(&user(), kind, None, &new).unwrap().id
    };
    let supplier = partner(ledger, PartnerKind::Supplier, "Țesături O'Neil & Știință");
    let customer = partner(ledger, PartnerKind::Customer, "Client Nou; DROP TABLE");
    ledger
        .post(
            &user(),
            &entry(
                &on("05"),
                "NC9",
                "628",
                "5121",
                "123.45",
                "Servicii bancă „X”",
            ),
        )
        .unwrap();
    let mut free = common::line("2", "50.5", "628");
    free.name = "Consultanță".into();
    let purchase = common::validated(
        ledger,
        &header(Direction::In, "FN-77", supplier, &on("03")),
        &[free.clone()],
    );
    ledger
        .pay(&user(), purchase, &payment(&on("06"), "5121", "50"))
        .unwrap();
    // Goods that are there already.
    let item = ledger
        .stock_book(None)
        .unwrap()
        .movements
        .first()
        .map(|m| (m.item, m.warehouse));
    if let Some((item, warehouse)) = item {
        let known = ledger
            .items()
            .unwrap()
            .into_iter()
            .find(|i| i.id == item)
            .unwrap();
        let line = NewLine {
            item_type: Some(known.item_type.clone()),
            warehouse: Some(warehouse),
            item: Some(item),
            quantity: "10".parse().unwrap(),
            price: "12.5".parse().unwrap(),
            ..NewLine::default()
        };
        common::validated(
            ledger,
            &header(Direction::In, "FN-78", supplier, &on("04")),
            std::slice::from_ref(&line),
        );
        let sale = common::validated(
            ledger,
            &header(Direction::Out, "", customer, &on("10")),
            &[NewLine {
                quantity: "3".parse().unwrap(),
                price: "30".parse().unwrap(),
                ..line
            }],
        );
        ledger
            .pay(&user(), sale, &payment(&on("11"), "5311", "20"))
            .unwrap();
        // It counts only in the warehouses at sale price.
        let new = stock_header(StockKind::Price, &on("12"), None);
        if let Ok(change) = ledger.save_stock_document(&user(), None, &new) {
            let line = NewStockLine {
                item,
                price: "48.4".parse().unwrap(),
                ..NewStockLine::default()
            };
            ledger
                .save_stock_line(&user(), change.id, None, &line)
                .unwrap();
            ledger.validate_stock_document(&user(), change.id).unwrap();
        }
    }
    let asset = Asset {
        name: "Strung de bancă".into(),
        class: "2.2.9.".into(),
        date: Some(day(&on("07"))),
        value: lei("6000"),
        months: 36,
        ..Asset::default()
    };
    ledger.save_asset(&user(), None, &asset).unwrap();
    ledger
        .save_deferral(&user(), None, &deferral("AV9", &on("01"), "1200"))
        .unwrap();
    let mut article = |name: &str, kind: &str| {
        let new = Item {
            name: name.into(),
            unit: "BUC".into(),
            item_type: kind.into(),
            ..Item::default()
        };
        ledger.save_item(&user(), None, &new).unwrap().id
    };
    let (product, part) = (article("Plăcintă", "04"), article("Aluat", "02"));
    let part = RecipeLine {
        component: part,
        quantity: "0.25".parse().unwrap(),
    };
    ledger.save_recipe(&user(), product, &[part]).unwrap();
    purchase
}

fn stock_header(kind: StockKind, date: &str, warehouse: Option<i64>) -> StockHeader {
    StockHeader {
        kind,
        number: String::new(),
        date: day(date),
        warehouse,
        target: None,
        item: None,
        quantity: Quantity::default(),
        price: Default::default(),
        notes: String::new(),
    }
}

fn deferral(number: &str, start: &str, value: &str) -> Deferral {
    Deferral {
        id: 0,
        kind: DeferralKind::Expense,
        number: number.into(),
        start: day(start),
        stop: None,
        months: 12,
        account: sym("471"),
        counterpart: sym("613"),
        value: lei(value),
        months_left: None,
        value_left: None,
        notes: "Asigurare clădire".into(),
        activity: None,
        monthly: lei("0"),
        posted: lei("0"),
    }
}

/// Changes the assets, deferrals, recipes and price changes of `work`, or takes them away.
fn rework(ledger: &mut Ledger, gone: bool) {
    let asset = ledger.assets().unwrap().pop().unwrap().asset;
    let schedule = ledger.deferrals().unwrap();
    let schedule = schedule.iter().find(|d| d.number == "AV9").unwrap().clone();
    let items = ledger.items().unwrap();
    let named = |name: &str| items.iter().find(|i| i.name == name).unwrap().id;
    let price = ledger
        .stock_documents(StockKind::Price, day("2026-12-01"), day("2027-01-31"))
        .unwrap()
        .pop();
    if gone {
        ledger.delete_asset(&user(), asset.id).unwrap();
        ledger.delete_deferral(&user(), schedule.id).unwrap();
        ledger.save_recipe(&user(), named("Plăcintă"), &[]).unwrap();
        if let Some(price) = price {
            ledger.devalidate_stock_document(&user(), price.id).unwrap();
            ledger.delete_stock_document(&user(), price.id).unwrap();
        }
        return;
    }
    let changed = Asset {
        name: "Strung mare".into(),
        value: lei("7200"),
        remaining: None,
        remaining_months: None,
        ..asset
    };
    ledger
        .save_asset(&user(), Some(changed.id), &changed)
        .unwrap();
    let changed = Deferral {
        value: lei("2400"),
        value_left: None,
        months_left: None,
        ..schedule
    };
    ledger
        .save_deferral(&user(), Some(changed.id), &changed)
        .unwrap();
    let part = RecipeLine {
        component: named("Aluat"),
        quantity: "0.5".parse().unwrap(),
    };
    ledger
        .save_recipe(&user(), named("Plăcintă"), &[part])
        .unwrap();
    if let Some(price) = price {
        ledger.devalidate_stock_document(&user(), price.id).unwrap();
        let line = ledger.stock_document(price.id).unwrap().1.remove(0);
        let new = NewStockLine {
            item: line.item,
            price: "54.45".parse().unwrap(),
            ..NewStockLine::default()
        };
        ledger
            .save_stock_line(&user(), price.id, Some(line.id), &new)
            .unwrap();
        ledger.validate_stock_document(&user(), price.id).unwrap();
    }
}

#[test]
fn what_is_worked_here_stands_in_saga() {
    let Some(tool) = tool() else { return };
    for (name, database) in moments() {
        println!("{name}");
        // One of the moments has its last month closed.
        let month = if name == "year-1" {
            "2027-01"
        } else {
            "2026-12"
        };
        let mut both = linked(&database, LinkMode::Write, Some(&tool));
        let nothing = both.sync(&[]);
        assert_eq!(
            (nothing.to_saga_count, nothing.from_saga_count),
            (0, 0),
            "{nothing:?}"
        );
        let purchase = work(&mut both.ledger(), month);
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        assert!(done.to_saga_count >= 5, "{done:?}");
        both.assert_equal();
        let again = both.sync(&[]);
        assert_eq!(
            (again.to_saga_count, again.from_saga_count),
            (0, 0),
            "{again:?}"
        );
        // For a look at it in SAGA itself.
        if let Some(folder) = std::env::var_os("SAGA_KEEP") {
            std::fs::copy(&both.file, Path::new(&folder).join(format!("{name}.fdb"))).unwrap();
        }
        // A change and a removal.
        {
            let mut ledger = both.ledger();
            ledger.devalidate_document(&user(), purchase, true).unwrap();
            ledger
                .save_line(&user(), purchase, None, &common::line("1", "7", "628"))
                .unwrap();
            ledger.validate_documents(&user(), &[purchase]).unwrap();
            rework(&mut ledger, false);
        }
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        both.assert_equal();
        rework(&mut both.ledger(), true);
        // A sale that SAGA has validated loses a line and gets another; a purchase goes away.
        let sale = {
            let mut ledger = both.ledger();
            let all = ledger
                .documents(Direction::Out, &DocumentFilter::default())
                .unwrap();
            let Some(sale) = all
                .iter()
                .find(|d| d.partner_name.starts_with("Client Nou"))
            else {
                continue;
            };
            let sale = sale.id;
            ledger.devalidate_document(&user(), sale, true).unwrap();
            let line = ledger.lines(sale).unwrap()[0].id;
            ledger
                .save_line(&user(), sale, None, &common::line("1", "9", "704"))
                .unwrap();
            ledger.delete_line(&user(), sale, line).unwrap();
            ledger.validate_documents(&user(), &[sale]).unwrap();
            ledger.devalidate_document(&user(), purchase, true).unwrap();
            ledger.delete_document(&user(), purchase).unwrap();
            sale
        };
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        assert!(done.to_saga.iter().any(|m| m.how == "șters"), "{done:?}");
        both.assert_equal();
        assert_eq!(both.ledger().lines(sale).unwrap().len(), 1);
    }
}

#[test]
fn both_sides_work_and_nothing_is_lost() {
    let Some(tool) = tool() else { return };
    for (name, database) in moments() {
        println!("{name}");
        // One of the moments has its last month closed.
        let month = if name == "year-1" {
            "2027-01"
        } else {
            "2026-12"
        };
        let on = |day: &str| format!("{month}-{day}");
        let mut both = linked(&database, LinkMode::Write, Some(&tool));
        // The notes of a document of ours: they are nowhere in SAGA.
        let purchase = work(&mut both.ledger(), month);
        both.change_saga(&format!(
            "INSERT INTO REGISTRU (ID_NOTA, SUMA, EXPLICATIE, DATA, NDP, CONT_D, CONT_C, ID_CONT_D, ID_CONT_C, VALIDAT)
             VALUES (GEN_ID(GEN_DB, 1), 77.70, 'Scris in SAGA', DATE '{month}-15', 'S1', '628', '5121', '628', '5121', 'l');
             UPDATE FURNIZORI SET DENUMIRE = 'FURNIZOR SCHIMBAT' WHERE COD = '00001'; COMMIT;",
        ));
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        assert_eq!(done.from_saga_count, 2, "{done:?}");
        both.assert_equal();
        let ledger = both.ledger();
        // The documents here keep their numbers and the marks of their letters.
        assert_eq!(
            ledger.document(purchase).unwrap().partner_name,
            "Țesături O'Neil & Știință"
        );
        assert_eq!(ledger.lines(purchase).unwrap()[0].name, "Consultanță");
        assert!(trial(&ledger).iter().any(|e| e.contains("77.70")));
        drop(ledger);

        // The same entry changed on both sides: nothing goes over until the user says which.
        let id = {
            let mut ledger = both.ledger();
            let of = ledger.entries(day(&on("15")), day(&on("15"))).unwrap();
            let id = of.iter().find(|e| e.document == "S1").unwrap().id;
            let new = entry(&on("15"), "S1", "628", "5121", "80", "schimbat aici");
            ledger.update_entry(&user(), id, &new).unwrap();
            id
        };
        both.change_saga("UPDATE REGISTRU SET SUMA = 90 WHERE NDP = 'S1' AND EXPLICATIE = 'Scris in SAGA'; COMMIT;");
        let bytes = std::fs::read(&both.file).unwrap();
        let asked = both.sync(&[]);
        assert!(!asked.done);
        assert_eq!(asked.conflicts.len(), 1, "{asked:?}");
        assert_eq!(std::fs::read(&both.file).unwrap(), bytes);
        let versions = &asked.conflicts[0].versions;
        assert_eq!(versions.len(), 1, "{versions:?}");
        assert!(versions[0].here.contains("80.00") && versions[0].there.contains("90.00"));
        let key = asked.conflicts[0].key.clone();
        let done = both.sync(&[(
            &key,
            if name.as_str() < "m" {
                Keep::Here
            } else {
                Keep::Saga
            },
        )]);
        assert!(done.done, "{done:?}");
        both.assert_equal();
        let kept = both
            .ledger()
            .entries(day(&on("15")), day(&on("15")))
            .unwrap();
        let kept = kept.iter().find(|e| e.document == "S1").unwrap();
        assert_eq!(
            kept.amount,
            lei(if name.as_str() < "m" { "80" } else { "90" })
        );
        assert_eq!(kept.id, id);
    }
}

/// Closes the current month. The steps that it has already, or does not need, refuse; those
/// after the deferrals are taken back first.
fn close(ledger: &mut Ledger) {
    for step in [Step::Result, Step::Tax, Step::Depreciation] {
        let _ = ledger.undo_step(&user(), step);
    }
    let _ = ledger.close_stock(&user());
    let _ = ledger.close_discharge(&user());
    let _ = ledger.close_vat(&user(), true);
    if ledger
        .deferral_due(ledger.current_month().unwrap())
        .unwrap()
    {
        ledger.close_deferrals(&user()).unwrap();
    }
    ledger.close_depreciation(&user()).unwrap();
    let _ = ledger.close_tax(&user());
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
}

/// The months that are closed here change the assets and deferrals of SAGA, and a scrapping
/// waits for the stock step that books it.
#[test]
fn closed_months_and_scrapping_go_over() {
    let Some(tool) = tool() else { return };
    for (name, database) in moments() {
        // The last month of this one is closed.
        if name == "year-1" {
            continue;
        }
        println!("{name}");
        let mut both = linked(&database, LinkMode::Write, Some(&tool));
        let month = {
            let mut ledger = both.ledger();
            let first = ledger.current_month().unwrap().first_day().to_string();
            ledger
                .save_deferral(&user(), None, &deferral("AV7", &first, "1200"))
                .unwrap();
            close(&mut ledger);
            ledger.current_month().unwrap().to_string()
        };
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        both.assert_equal();
        assert_eq!(both.sync(&[]).to_saga_count, 0);
        let on = |day: &str| format!("{month}-{day}");
        // The accounts behind the profit tax are those of the tax that was booked last.
        let booked = rows_of(&both.file, "INCH_CV", &["LUNA", "CONT", "SUMA", "NEDED"]);
        if month == "2026-04" && !booked.is_empty() {
            let statement = both
                .ledger()
                .tax_statement_of("2026-03".parse().unwrap())
                .unwrap();
            let sum = |m: libreconta_core::money::Money| match m.bani() {
                0 => "-".to_owned(),
                bani => format!("Number({bani}, -2)"),
            };
            let mut expected: Vec<String> = statement
                .rows
                .iter()
                .map(|r| {
                    format!(
                        "Number(3, 0) Text({:?}) {} {}",
                        r.account,
                        sum(r.turnover),
                        sum(r.excluded)
                    )
                })
                .collect();
            expected.sort();
            assert_eq!(booked, expected);
        }

        // Two objects are bought and put in use, and one of them is scrapped.
        let scrap = {
            let mut ledger = both.ledger();
            let supplier = common::supplier(&mut ledger);
            let place = ledger
                .warehouses()
                .unwrap()
                .iter()
                .find(|w| !w.at_sale_price)
                .map(|w| w.id);
            let Some(place) = place else { continue };
            let object = Item {
                name: "Ciocan mare".into(),
                unit: "BUC".into(),
                item_type: "09".into(),
                ..Item::default()
            };
            let types = ledger.item_types().unwrap();
            let kind = types
                .iter()
                .find(|t| t.account == Some(sym("303")))
                .unwrap();
            let object = Item {
                item_type: kind.code.clone(),
                ..object
            };
            let object = ledger.save_item(&user(), None, &object).unwrap().id;
            let line = NewLine {
                item_type: Some(kind.code.clone()),
                warehouse: Some(place),
                item: Some(object),
                quantity: "2".parse().unwrap(),
                price: "35".parse().unwrap(),
                ..NewLine::default()
            };
            common::validated(
                &mut ledger,
                &header(Direction::In, "OB1", supplier, &on("02")),
                &[line],
            );
            let mut made = Vec::new();
            for (kind, date, quantity) in [
                (StockKind::Use, on("03"), "2"),
                (StockKind::Scrap, on("20"), "1"),
            ] {
                let id = ledger
                    .save_stock_document(&user(), None, &stock_header(kind, &date, Some(place)))
                    .unwrap()
                    .id;
                let line = NewStockLine {
                    item: object,
                    quantity: quantity.parse().unwrap(),
                    ..NewStockLine::default()
                };
                ledger.save_stock_line(&user(), id, None, &line).unwrap();
                ledger.validate_stock_document(&user(), id).unwrap();
                made.push(id);
            }
            made[1]
        };
        let scrapped = |file: &Path| rows_of(file, "CASARE", &["ID", "NR", "VALOARE"]).len();
        let before = scrapped(&both.file);
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        assert!(
            done.only_here.iter().any(|t| t.starts_with("casări")),
            "{done:?}"
        );
        assert_eq!(scrapped(&both.file), before);

        both.ledger().close_stock(&user()).unwrap();
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        both.assert_equal();
        assert_eq!(scrapped(&both.file), before + 1);
        // The entry stands under the document, marked as SAGA marks it.
        let note = rows_of(&both.file, "CASARE", &["ID"]);
        let entries = rows_of(
            &both.file,
            "REGISTRU",
            &["ID_NOTA", "TIP", "FEL_D", "CONT_D", "CONT_C"],
        );
        let made = |id: &String| {
            entries.iter().any(|e| {
                *e == format!("{id} Text(\"A\") Text(\"Diverse\") Text(\"999\") Text(\"8035\")")
            })
        };
        assert!(note.iter().all(made), "{note:?} {entries:?}");
        let again = both.sync(&[]);
        assert_eq!(
            (again.to_saga_count, again.from_saga_count),
            (0, 0),
            "{again:?}"
        );

        // The step is taken back, and the scrapping with it.
        {
            let mut ledger = both.ledger();
            ledger.undo_step(&user(), Step::Stock).unwrap();
            ledger.devalidate_stock_document(&user(), scrap).unwrap();
            ledger.delete_stock_document(&user(), scrap).unwrap();
        }
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        both.assert_equal();
        assert_eq!(scrapped(&both.file), before);
    }
}

/// SAGA books a scrapping at its validation, LibreConta with the stock step: never both.
#[test]
fn a_scrapping_of_saga_is_booked_once() {
    let Some((_, database)) = moments().into_iter().find(|m| m.0 == "tools-1") else {
        return;
    };
    let both = linked(&database, LinkMode::Read, None);
    let mut ledger = both.ledger();
    let before = trial(&ledger);
    let scrapped = |all: &[String]| all.iter().filter(|e| e.contains("999=8035")).count();
    assert_eq!(scrapped(&before), 1);
    ledger.undo_step(&user(), Step::Tax).unwrap();
    ledger.undo_step(&user(), Step::Stock).unwrap();
    ledger.close_stock(&user()).unwrap();
    assert_eq!(scrapped(&trial(&ledger)), 1);
}

/// What SAGA changes in an asset, a deferral or a recipe comes here, and only that.
#[test]
fn assets_deferrals_and_recipes_follow_saga() {
    let Some(tool) = tool() else { return };
    for (name, database) in moments() {
        println!("{name}");
        let month = if name == "year-1" {
            "2027-01"
        } else {
            "2026-12"
        };
        let mut both = linked(&database, LinkMode::Write, Some(&tool));
        work(&mut both.ledger(), month);
        assert!(both.sync(&[]).done);
        let (asset, schedule) = {
            let ledger = both.ledger();
            let asset = ledger.assets().unwrap().pop().unwrap().asset;
            let schedule = ledger.deferrals().unwrap();
            (
                asset,
                schedule.iter().find(|d| d.number == "AV9").unwrap().id,
            )
        };
        // A name here that SAGA cannot write stays when SAGA changes something else.
        both.change_saga(&format!(
            "UPDATE PVR SET CODCLS = '2.2.8.' WHERE NRINV = '{}';
             UPDATE CV_AVANS SET EXPLICATIE = 'SCHIMBAT ACOLO' WHERE NR_DOC = 'AV9';
             UPDATE ART_ANTE SET CANTITATE = 0.750 WHERE DENUMIRE = 'Aluat';
             COMMIT;",
            asset.number
        ));
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        assert_eq!(
            (done.to_saga_count, done.from_saga_count),
            (0, 3),
            "{done:?}"
        );
        both.assert_equal();
        let changed = both.ledger().assets().unwrap().pop().unwrap().asset;
        assert_eq!(changed.id, asset.id);
        assert_eq!(changed.name, "Strung de bancă");
        assert_eq!(changed.class, "2.2.8.");
        let notes = both.ledger().deferrals().unwrap();
        let notes = notes.iter().find(|d| d.id == schedule).unwrap();
        assert_eq!(notes.notes, "SCHIMBAT ACOLO");

        // An operation of an asset is not written: the user hears it, and nothing changes.
        let event = {
            let mut ledger = both.ledger();
            let event = AssetEvent {
                id: 0,
                asset: asset.id,
                kind: EventKind::Suspension,
                date: day(&format!("{month}-28")),
                document: "S1".into(),
                amount: lei("0"),
                months: 0,
                note: String::new(),
            };
            let id = ledger.add_asset_event(&user(), &event).unwrap();
            ledger.validate_asset_event(&user(), asset.id, id).unwrap();
            id
        };
        let bytes = std::fs::read(&both.file).unwrap();
        let asked = both.sync(&[]);
        assert!(!asked.done);
        assert_eq!(asked.blocked.len(), 1, "{asked:?}");
        assert_eq!(std::fs::read(&both.file).unwrap(), bytes);
        let mut ledger = both.ledger();
        ledger
            .devalidate_asset_event(&user(), asset.id, event)
            .unwrap();
        drop(ledger);
        assert!(both.sync(&[]).done);
        both.ledger()
            .delete_asset_event(&user(), asset.id, event)
            .unwrap();
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        both.assert_equal();
    }
}

/// An empty company of SAGA, made here by emptying a copy: nobody has one at hand in a test.
fn emptied(database: &Path, folder: &Path, tool: &Tool) -> PathBuf {
    let place = folder.join("gol").join("0002");
    std::fs::create_dir_all(&place).unwrap();
    let file = place.join("cont_baza.fdb");
    std::fs::copy(database, &file).unwrap();
    let mut script = String::from("SET BAIL ON;\n");
    for table in [
        "INTRARI",
        "IESIRI",
        "TRANSFERURI",
        "BONURI",
        "PRED_DET",
        "INVENTAR",
        "CASARE",
        "PV_PV",
        "PVR_DET",
    ] {
        script.push_str(&format!("UPDATE {table} SET VALIDAT = NULL;\n"));
    }
    for table in [
        "REGISTRU",
        "NOTE_FACTURI",
        "FACT_AVIZ",
        "MISCARI",
        "INTR_DET",
        "INTRARI",
        "IES_DET",
        "IESIRI",
        "TRAN_DET",
        "TRANSFERURI",
        "BON_DET",
        "BONURI",
        "PRED_DET",
        "INV_DET",
        "INVENTAR",
        "ARTICOLE",
        "FURNIZORI",
        "CLIENTI",
        "GESTIUNI",
        "GESTIUNI_GV",
        "INCHIDERI",
        "SALARIATI",
        "PVR",
        "PVR_DET",
        "INTRD",
        "EXPORT",
        "INTRARI_ASOC",
        "CEC",
        "NOTE_CECURI",
        "CV_AVANS",
        "STATE",
        "CALCULE",
        "CONTRACTE",
        "CONTRACTE_DET",
        "COM_M",
        "COMENZI",
        "SPECIAL",
        "REGLARI",
        "PV_PV",
        "DC",
        "DC_DET",
        "CASARE_DET",
        "CASARE",
        "ART_ANTE",
        "INCH_CV",
        "HISTDOWN",
    ] {
        script.push_str(&format!("DELETE FROM {table};\n"));
    }
    script.push_str("DELETE FROM CONTURI WHERE CONT CONTAINING '.';\nUPDATE CONTURI SET DEB_INIT = 0, CRED_INIT = 0, DEB_PREC = 0, CRED_PREC = 0;\nUPDATE SOCIET SET DATA_INCH = NULL, PRELUAT = 0, DATA_PREL = NULL, TIP_DESC = 2, TIP_SCAD = 2, IS_TVAI = 1, NCAS_DATA = 0, NCAS_TRAN = 0, T_INCH = 2, IS_GV_CUM = 0;\nCOMMIT;\n");
    let answer = tool.run(&file, script.as_bytes()).unwrap();
    assert!(!answer.contains("Statement failed"), "{answer}");
    file
}

/// Tables of an archive with the columns that must be those of SAGA.
const ARCHIVED: [(&str, &[&str]); 11] = [
    (
        "REGISTRU",
        &[
            "ID_NOTA",
            "SUMA",
            "EXPLICATIE",
            "DATA",
            "NDP",
            "CONT_D",
            "CONT_C",
            "ID_CONT_D",
            "ID_CONT_C",
            "FEL_D",
            "TIP",
            "VALIDAT",
            "COD",
        ],
    ),
    (
        "SOCIET",
        &[
            "TIP_DESC",
            "TIP_SCAD",
            "IS_TVAI",
            "IS_PTVA",
            "IS_FILIALE",
            "IS_LOTURI",
            "NCAS_DATA",
            "NCAS_TRAN",
            "INDICE_ART",
            "INDICE_FUR",
            "INDICE_CLI",
            "INDICE_GEST",
            "T_INCH",
            "PLATA_TVA",
            "IS_GV_CUM",
            "DATA_PREL",
            "PRELUAT",
            "DATA_INCH",
            "SECT",
            "COD_POST",
            "TELEFON",
            "EMAIL",
            "INDICE",
            "JUDET",
            "LOCALITATE",
            "STRADA",
            "NR",
        ],
    ),
    ("CONTURI", &["CONT"]),
    (
        "INCH_CV",
        &[
            "LUNA",
            "an",
            "CONT",
            "DENUMIRE",
            "SUMA",
            "NEDED",
            "IMPOZITAT",
            "INDICE",
        ],
    ),
    (
        "ART_ANTE",
        &[
            "COD_ART",
            "OPERATIE",
            "CANTITATE",
            "DENUMIRE",
            "DEN_TIP",
            "GESTIUNE",
            "DEN_GEST",
            "UM",
        ],
    ),
    (
        "PV_PV",
        &[
            "STOC",
            "PV_VECHI",
            "PV_NOU",
            "DIFERENTE",
            "DATA",
            "NR_INT",
            "COD",
            "DENUMIRE",
            "VALIDAT",
        ],
    ),
    (
        "CASARE",
        &[
            "VALOARE",
            "NR",
            "DATA",
            "GESTIUNE",
            "DEN_GEST",
            "EXPLICATIE",
            "VALIDAT",
        ],
    ),
    (
        "CASARE_DET",
        &["CANTITATE", "PRET", "VALOARE", "COD", "DENUMIRE", "UM"],
    ),
    (
        "PVR",
        &[
            "VAL",
            "VAL_ZI",
            "VALRAM",
            "AMORTLUNA",
            "DATA",
            "TIP_AM",
            "NRINV",
            "DENUMIRE",
            "DURATA_N",
            "DUR_RAM",
            "CONT",
            "CONT_AM",
            "CONT_CH",
            "IS_NOU",
            "CODCLS",
        ],
    ),
    (
        "CV_AVANS",
        &[
            "VALOARE",
            "VAL_RAM",
            "AMORTPL",
            "AMORTLUNA",
            "DATA",
            "DATA_SF",
            "DATA_IES",
            "NR_DOC",
            "TIP_OP",
            "CONT",
            "CONT_COR",
            "DURATA",
            "DUR_RAM",
            "EXPLICATIE",
        ],
    ),
    (
        "INCHIDERI",
        &[
            "LUNA_I",
            "AN_I",
            "INCH_GEST",
            "INCH_TVA",
            "INCH_MF",
            "INCH_IMP",
            "INCH_CV",
        ],
    ),
];

#[test]
fn an_archive_for_saga_holds_the_same_books() {
    let Some(tool) = tool() else { return };
    for (name, database) in moments() {
        println!("{name}");
        let folder = tempfile::tempdir().unwrap();
        let saga = folder.path().join("saga").join("0001");
        std::fs::create_dir_all(&saga).unwrap();
        let file = saga.join("cont_baza.fdb");
        std::fs::copy(&database, &file).unwrap();
        let mut companies = Companies::open(&folder.path().join("date")).unwrap();
        let mut found = companies.saga_companies(&file).unwrap().remove(0);
        found.name = "Probă SRL".into();
        let code = companies
            .take_from_saga(&user(), &found, None)
            .unwrap()
            .code;
        // A company that is not empty is refused.
        assert!(
            companies
                .export_to_saga(&user(), &code, &file, &tool)
                .is_err()
        );
        let empty = emptied(&database, folder.path(), &tool);
        let before = std::fs::read(&empty).unwrap();
        let done = companies
            .export_to_saga(&user(), &code, &empty, &tool)
            .unwrap_or_else(|e| panic!("{e}"));
        println!(
            "  {} written, only here: {:?}, notes {:?}",
            done.written, done.only_here, done.notes
        );
        assert_eq!(std::fs::read(&empty).unwrap(), before);
        let mut again = companies.saga_companies(&done.file).unwrap().remove(0);
        again.name = "Din arhivă SRL".into();
        let back = companies
            .take_from_saga(&user(), &again, None)
            .unwrap()
            .code;
        let (here, there) = (
            companies.ledger(&code).unwrap(),
            companies.ledger(&back).unwrap(),
        );
        assert_eq!(trial(&here), trial(&there));
        assert_eq!(here.settings().unwrap(), there.settings().unwrap());
        assert_eq!(here.options().unwrap(), there.options().unwrap());
        // The takeover has thrown the unpacked file away.
        let packed = companies.saga_companies(&done.file).unwrap().remove(0).file;
        // Row for row what SAGA had, without the numbers.
        for (table, columns) in ARCHIVED {
            let (was, is) = (
                rows_of(&database, table, columns),
                rows_of(&packed, table, columns),
            );
            match table {
                "REGISTRU" => {
                    let opening = |rows: Vec<String>| -> Vec<String> {
                        rows.into_iter()
                            .filter(|r| r.starts_with("Number(-1,"))
                            .collect()
                    };
                    assert_eq!(opening(was), opening(is));
                }
                // The sums of March were booked before the last entries of the month.
                "INCH_CV" => {
                    let later = |rows: Vec<String>| -> Vec<String> {
                        rows.into_iter()
                            .filter(|r| !r.starts_with("Number(3,"))
                            .collect()
                    };
                    assert_eq!(was.is_empty(), is.is_empty());
                    assert_eq!(later(was), later(is));
                }
                // SAGA itself does not have the title of the class.
                "CONTURI" => assert!(is.iter().all(|r| was.contains(r)), "{is:?}"),
                // Two revaluations stay here with their asset.
                "PVR" if name == "asset-2b" => assert!(is.is_empty()),
                // SAGA has a row for a month in which nothing is closed yet.
                "INCHIDERI" => {
                    let done = |rows: Vec<String>| -> Vec<String> {
                        rows.into_iter()
                            .filter(|r| !r.ends_with("- - - - -"))
                            .collect()
                    };
                    assert_eq!(done(was), done(is));
                }
                _ => assert_eq!(was, is, "{table}"),
            }
        }
        if let Some(keep) = std::env::var_os("SAGA_KEEP") {
            std::fs::copy(&done.file, Path::new(&keep).join(format!("{name}.zip"))).unwrap();
        }
    }
}

/// How long a year of a busy company takes. Run it with `--release` and `--ignored`.
#[test]
#[ignore = "takes minutes"]
fn a_large_company_goes_over_in_good_time() {
    let Some(tool) = tool() else { return };
    let Some((_, database)) = moments().into_iter().find(|m| m.0 == "sales-1") else {
        return;
    };
    let count: usize = std::env::var("DOCUMENTS").map_or(3000, |n| n.parse().unwrap());
    let mut both = linked(&database, LinkMode::Write, Some(&tool));
    {
        let mut ledger = both.ledger();
        let supplier = common::supplier(&mut ledger);
        let customer = common::customer(&mut ledger);
        let started = std::time::Instant::now();
        for n in 0..count {
            let date = format!("2026-{:02}-{:02}", 4 + n % 9, 1 + n % 28);
            let (direction, partner, account) = if n % 3 == 0 {
                (Direction::In, supplier, "628")
            } else {
                (Direction::Out, customer, "704")
            };
            let head = header(direction, &format!("M{n}"), partner, &date);
            let lines = vec![common::line("2", "50.5", account); 3];
            let id = common::validated(&mut ledger, &head, &lines);
            if n % 2 == 0 {
                ledger
                    .pay(&user(), id, &payment(&date, "5121", "50"))
                    .unwrap();
            }
        }
        println!("{count} documents made in {:?}", started.elapsed());
    }
    let done = both.sync(&[]);
    println!("sent {} in {:.1} s", done.to_saga_count, done.seconds);
    let nothing = both.sync(&[]);
    println!("nothing to send: {:.1} s", nothing.seconds);
    both.ledger()
        .post(
            &user(),
            &entry("2026-12-20", "X1", "628", "5121", "10", "una"),
        )
        .unwrap();
    let one = both.sync(&[]);
    println!("one entry: {:.1} s", one.seconds);
    assert_eq!(one.to_saga_count, 1);
    both.assert_equal();
}

/// What was made in currency and with a transport invoice.
struct Abroad {
    bought: i64,
    import: i64,
    sold: i64,
    carried: i64,
    carrier: i64,
}

fn abroad(ledger: &mut Ledger, month: &str) -> Option<Abroad> {
    let on = |day: &str| format!("{month}-{day}");
    let (item, warehouse) = ledger
        .stock_book(None)
        .unwrap()
        .movements
        .first()
        .map(|m| (m.item, m.warehouse))?;
    let known = ledger.items().unwrap();
    let known = known.iter().find(|i| i.id == item).unwrap();
    let goods = |quantity: &str, price: &str| NewLine {
        item_type: Some(known.item_type.clone()),
        warehouse: Some(warehouse),
        item: Some(item),
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        rate: Some("21".parse().unwrap()),
        ..NewLine::default()
    };
    let mut partner = |kind, name: &str, country: &str, tax_code: &str| {
        let new = Partner {
            name: name.into(),
            country: country.into(),
            tax_code: tax_code.into(),
            ..Partner::default()
        };
        ledger.save_partner(&user(), kind, None, &new).unwrap().id
    };
    let near = partner(PartnerKind::Supplier, "Größe GmbH", "DE", "DE811128135");
    let far = partner(PartnerKind::Supplier, "Alpen AG", "CH", "CHE116281710");
    let carrier = partner(PartnerKind::Supplier, "Cărăuș SRL", "RO", "RO98765438");
    let customer = partner(
        PartnerKind::Customer,
        "Client în valută",
        "RO",
        "RO98765438",
    );
    let head = |header, currency: &str, rate: &str, reception: &str| FxHeader {
        header,
        currency: currency.into(),
        rate: Some(rate.parse().unwrap()),
        reception_rate: Some(reception.parse().unwrap()),
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let plain = |line| NewFxLine {
        line,
        ..NewFxLine::default()
    };
    let made = |ledger: &mut Ledger, head: &FxHeader, lines: &[NewFxLine]| {
        let id = ledger.save_fx_document(&user(), None, head).unwrap().id;
        for line in lines {
            ledger.save_fx_line(&user(), id, None, line).unwrap();
        }
        ledger.validate_documents(&user(), &[id]).unwrap();
        id
    };
    let bought = made(
        ledger,
        &head(
            header(Direction::In, "EU-7", near, &on("03")),
            "EUR",
            "5.0123",
            "5.05",
        ),
        &[
            plain(goods("10", "4.35")),
            plain(common::line("3", "7.77", "628")),
        ],
    );
    // One that is taken back in part.
    let returned = made(
        ledger,
        &head(
            header(Direction::In, "EU-8", near, &on("04")),
            "EUR",
            "5",
            "5",
        ),
        &[plain(common::line("4", "25", "628"))],
    );
    let storno = ledger
        .storno_document(&user(), returned, day(&on("09")))
        .unwrap()
        .id;
    let back = Allocation {
        document: returned,
        amount: lei("60"),
    };
    ledger.link_storno(&user(), storno, &[back]).unwrap();
    ledger.validate_documents(&user(), &[storno]).unwrap();
    // The same in lei.
    let returned = common::validated(
        ledger,
        &header(Direction::In, "SR-7", carrier, &on("04")),
        &[common::line("3", "10", "628")],
    );
    let storno = ledger
        .storno_document(&user(), returned, day(&on("09")))
        .unwrap()
        .id;
    let back = Allocation {
        document: returned,
        amount: lei("20"),
    };
    ledger.link_storno(&user(), storno, &[back]).unwrap();
    ledger.validate_documents(&user(), &[storno]).unwrap();
    let import = made(
        ledger,
        &head(
            header(Direction::In, "CH-7", far, &on("04")),
            "CHF",
            "5.4",
            "5.4",
        ),
        &[NewFxLine {
            duty: Some(lei("20.11")),
            commission: Some(lei("5")),
            excise: Some(lei("3.03")),
            ..plain(goods("5", "6.2"))
        }],
    );
    let carried = common::draft(
        ledger,
        &header(Direction::In, "TR-7", carrier, &on("05")),
        &[goods("10", "12.5"), goods("3", "21")],
    );
    let transport = AssociatedInput {
        number: "T-7".into(),
        partner: carrier,
        kind: String::new(),
        cash_vat: false,
        date: day(&on("05")),
        due: Some(day(&on("20"))),
        value: lei("37.77"),
        rate: None,
        vat: None,
        currency: String::new(),
        exchange: None,
    };
    let carrier = ledger
        .save_associated(&user(), carried, None, &transport)
        .unwrap();
    ledger.validate_documents(&user(), &[carried]).unwrap();
    // After every purchase: the cost of a sale is the one of the day when it is validated.
    let sold = made(
        ledger,
        &head(
            header(Direction::Out, "", customer, &on("10")),
            "EUR",
            "5.0777",
            "5.0777",
        ),
        &[plain(goods("2", "12.4"))],
    );
    let pay = |ledger: &mut Ledger, id, day: &str, amount: &str, rate: &str| {
        let new = FxPayment {
            date: common::day(&on(day)),
            account: sym("5124"),
            amount: lei(amount),
            currency: Some("EUR".into()),
            rate: Some(rate.parse().unwrap()),
            settled: None,
            number: "OPV7".into(),
            differences: true,
            difference_account: None,
        };
        ledger.pay_fx(&user(), id, &new).unwrap();
    };
    pay(ledger, bought, "06", "20", "5.1");
    pay(ledger, bought, "07", "11.11", "4.99");
    pay(ledger, sold, "12", "15.5", "5.2");
    ledger
        .pay(&user(), carrier, &payment(&on("08"), "5121", "10"))
        .unwrap();
    Some(Abroad {
        bought,
        import,
        sold,
        carried,
        carrier,
    })
}

#[test]
fn documents_in_currency_and_transport_invoices_stand_in_saga() {
    let Some(tool) = tool() else { return };
    for (name, database) in moments() {
        println!("{name}");
        let month = if name == "year-1" {
            "2027-01"
        } else {
            "2026-12"
        };
        let mut both = linked(&database, LinkMode::Write, Some(&tool));
        let Some(made) = abroad(&mut both.ledger(), month) else {
            continue;
        };
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        assert!(
            !done
                .only_here
                .iter()
                .any(|l| l.contains("valută") || l.contains("asociate")),
            "{done:?}"
        );
        both.assert_equal();
        assert_eq!(foreign(&both.ledger()), foreign(&both.there()));
        let again = both.sync(&[]);
        assert_eq!(
            (again.to_saga_count, again.from_saga_count),
            (0, 0),
            "{again:?}"
        );
        if let Some(folder) = std::env::var_os("SAGA_KEEP") {
            std::fs::copy(
                &both.file,
                Path::new(&folder).join(format!("{name}-fx.fdb")),
            )
            .unwrap();
        }
        // SAGA changes the text of each: they keep their numbers here.
        both.change_saga(
            "UPDATE INTRD SET INF_SUPLM = 'din SAGA' WHERE NR_INTRARE = 'EU-7';
             UPDATE INTRARI_ASOC SET SCADENT = DATE '2027-02-01' WHERE NR_INTRARE = 'T-7'; COMMIT;",
        );
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        assert_eq!(done.from_saga_count, 2, "{done:?}");
        both.assert_equal();
        assert_eq!(foreign(&both.ledger()), foreign(&both.there()));
        let ledger = both.ledger();
        let bought = ledger.document(made.bought).unwrap();
        assert_eq!(bought.header.notes, "din SAGA");
        assert_eq!(bought.partner_name, "Größe GmbH");
        assert_eq!(
            ledger.document(made.carrier).unwrap().header.due,
            Some(day("2027-02-01"))
        );
        drop(ledger);
        // Both sides change the sale: the user sees in what, and chooses.
        {
            let mut ledger = both.ledger();
            ledger
                .devalidate_document(&user(), made.sold, true)
                .unwrap();
            let line = NewFxLine {
                line: common::line("1", "1.25", "704"),
                ..NewFxLine::default()
            };
            ledger
                .save_fx_line(&user(), made.sold, None, &line)
                .unwrap();
            ledger.validate_documents(&user(), &[made.sold]).unwrap();
        }
        both.change_saga(
            "UPDATE EXPORT SET INF_SUPLM = 'din SAGA' WHERE DENUMIRE STARTING 'Client'; COMMIT;",
        );
        let asked = both.sync(&[]);
        assert!(!asked.done);
        assert_eq!(asked.conflicts.len(), 1, "{asked:?}");
        let versions = &asked.conflicts[0].versions;
        assert!(
            versions.iter().any(|v| v.what == "Valoare în valută"),
            "{versions:?}"
        );
        assert!(
            versions.iter().any(|v| v.there == "din SAGA"),
            "{versions:?}"
        );
        let key = asked.conflicts[0].key.clone();
        let done = both.sync(&[(&key, Keep::Here)]);
        assert!(done.done, "{done:?}");
        both.assert_equal();
        // Every one of them is changed.
        {
            let mut ledger = both.ledger();
            for id in [made.bought, made.import, made.sold] {
                ledger.devalidate_document(&user(), id, true).unwrap();
                let line = NewFxLine {
                    line: common::line("1", "2.5", "628"),
                    ..NewFxLine::default()
                };
                ledger.save_fx_line(&user(), id, None, &line).unwrap();
            }
            ledger
                .devalidate_document(&user(), made.carried, true)
                .unwrap();
            ledger
                .save_line(&user(), made.carried, None, &common::line("1", "7", "371"))
                .unwrap();
            ledger
                .validate_documents(
                    &user(),
                    &[made.bought, made.import, made.sold, made.carried],
                )
                .unwrap();
        }
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        both.assert_equal();
        assert_eq!(foreign(&both.ledger()), foreign(&both.there()));
        // And taken away, the transport invoice first by itself.
        {
            let mut ledger = both.ledger();
            ledger
                .devalidate_document(&user(), made.carried, true)
                .unwrap();
            let paid = ledger
                .entries(day("2026-01-01"), day("2027-12-31"))
                .unwrap();
            let paid = paid.iter().find(|e| e.explanation.ends_with("nr.: T-7"));
            ledger.delete_cash_line(&user(), paid.unwrap().id).unwrap();
            ledger
                .delete_associated(&user(), made.carried, made.carrier)
                .unwrap();
            ledger.validate_documents(&user(), &[made.carried]).unwrap();
            for id in [made.sold, made.import] {
                ledger.devalidate_document(&user(), id, true).unwrap();
                ledger.delete_document(&user(), id).unwrap();
            }
        }
        let done = both.sync(&[]);
        assert!(done.done, "{done:?}");
        both.assert_equal();
        assert_eq!(foreign(&both.ledger()), foreign(&both.there()));
    }
}

/// No row of SAGA shows how these would stand there: only their notes go over, and it is said.
#[test]
fn what_has_no_example_in_saga_goes_over_as_a_note() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let before = both.sync(&[]);
    assert!(before.done);
    {
        let mut ledger = both.ledger();
        let new = |name: &str, country: &str, tax_code: &str| Partner {
            name: name.into(),
            country: country.into(),
            tax_code: tax_code.into(),
            ..Partner::default()
        };
        let mut supplier = |partner: &Partner| {
            let kind = PartnerKind::Supplier;
            ledger
                .save_partner(&user(), kind, None, partner)
                .unwrap()
                .id
        };
        let far = supplier(&new("Alpen AG", "CH", "CHE116281710"));
        let carrier = supplier(&new("Spedition GmbH", "DE", "DE811128135"));
        // An import with a tariff position.
        let head = FxHeader {
            header: header(Direction::In, "CH-9", far, "2026-12-04"),
            currency: "CHF".into(),
            rate: Some("5.4".parse().unwrap()),
            reception_rate: None,
            duty_account: None,
            commission_account: None,
            excise_account: None,
            vat_account: None,
        };
        let import = ledger.save_fx_document(&user(), None, &head).unwrap().id;
        let position = TariffPosition {
            code: "84713000".into(),
            duty: lei("12"),
            ..TariffPosition::default()
        };
        ledger
            .save_tariff_position(&user(), import, None, &position)
            .unwrap();
        let position = ledger.tariff_positions(import).unwrap()[0].id;
        let line = NewFxLine {
            line: common::line("2", "30", "371"),
            tariff: Some(position),
            ..NewFxLine::default()
        };
        ledger.save_fx_line(&user(), import, None, &line).unwrap();
        // A purchase in lei whose transport is in euro.
        let goods = common::draft(
            &mut ledger,
            &header(Direction::In, "TR-9", far, "2026-12-05"),
            &[common::line("4", "25", "371")],
        );
        let transport = AssociatedInput {
            number: "T-9".into(),
            partner: carrier,
            kind: String::new(),
            cash_vat: false,
            date: day("2026-12-05"),
            due: None,
            value: lei("10"),
            rate: None,
            vat: None,
            currency: "EUR".into(),
            exchange: Some("5".parse().unwrap()),
        };
        ledger
            .save_associated(&user(), goods, None, &transport)
            .unwrap();
        ledger
            .validate_documents(&user(), &[import, goods])
            .unwrap();
        let mut paid = FxPayment {
            date: day("2026-12-06"),
            account: sym("5124"),
            amount: lei("20"),
            currency: Some("CHF".into()),
            rate: Some("5.5".parse().unwrap()),
            settled: None,
            number: "OPV9".into(),
            differences: true,
            difference_account: None,
        };
        if ledger.pay_fx(&user(), import, &paid).is_err() {
            // The bank account keeps euro.
            paid.account = sym("5121");
            paid.currency = None;
            ledger.pay_fx(&user(), import, &paid).unwrap();
        }
    }
    let done = both.sync(&[]);
    assert!(done.done, "{done:?}");
    for text in ["documente în valută", "cheltuieli asociate"] {
        assert!(done.only_here.iter().any(|l| l.contains(text)), "{done:?}");
    }
    assert_eq!(trial(&both.ledger()), trial(&both.there()));
    let again = both.sync(&[]);
    assert_eq!(
        (again.to_saga_count, again.from_saga_count),
        (0, 0),
        "{again:?}"
    );
}

/// SAGA_BACK=FILE ONLY=MOMENT: the books that made the work in currency take over what SAGA
/// itself went on to do with it.
#[test]
fn what_saga_did_with_the_currency_comes_back() {
    let (Some(file), Some(tool)) = (std::env::var_os("SAGA_BACK"), tool()) else {
        return;
    };
    let (_, database) = moments().remove(0);
    let mut both = linked(&database, LinkMode::Write, Some(&tool));
    abroad(&mut both.ledger(), "2026-12").unwrap();
    assert!(both.sync(&[]).done);
    std::fs::copy(file, &both.file).unwrap();
    let done = both.sync(&[]);
    println!("{done:#?}");
    assert!(done.done);
    both.assert_equal();
    assert_eq!(foreign(&both.ledger()), foreign(&both.there()));
    let again = both.sync(&[]);
    assert_eq!(
        (again.to_saga_count, again.from_saga_count),
        (0, 0),
        "{again:?}"
    );
}

/// What the documents in currency say in it, and the transport invoices of each purchase.
fn foreign(ledger: &Ledger) -> Vec<String> {
    let mut all = Vec::new();
    for direction in [Direction::In, Direction::Out] {
        for found in ledger
            .fx_documents(direction, &DocumentFilter::default())
            .unwrap()
        {
            let (_, lines) = ledger.fx_document(found.document.id).unwrap();
            let lines: Vec<String> = lines
                .iter()
                .map(|l| {
                    let mut fx = l.fx;
                    if direction == Direction::In {
                        // SAGA has no place for the VAT of a reverse charge in the currency.
                        fx.vat = libreconta_core::money::Money::ZERO;
                    }
                    format!("{} {fx:?}", l.line.value)
                })
                .collect();
            all.push(format!(
                "{} {} {:?} {:?} {} {} {} {lines:?}",
                found.document.header.number,
                found.currency,
                found.rate,
                found.reception_rate,
                found.value_fx,
                found.document.vat,
                found.unpaid_fx
            ));
        }
        for document in ledger
            .documents(direction, &DocumentFilter::default())
            .unwrap()
        {
            for typed in ledger.associated_invoices(document.id).unwrap() {
                all.push(format!(
                    "{} in {}: {} {:?} {}",
                    typed.document.header.number,
                    document.header.number,
                    typed.document.total,
                    typed.document.header.due,
                    typed.document.unpaid
                ));
            }
        }
    }
    all.sort();
    all
}

/// One moment, in which every case below can happen.
fn one(mode: LinkMode) -> Option<(Both, Option<Tool>)> {
    let database = moments().into_iter().find(|m| m.0 == "sales-1")?.1;
    let tool = tool();
    if mode == LinkMode::Write && tool.is_none() {
        return None;
    }
    Some((linked(&database, mode, tool.as_ref()), tool))
}

fn supplier(both: &Both, code: &str) -> Partner {
    let all = both.ledger().partners(PartnerKind::Supplier).unwrap();
    all.into_iter().find(|p| p.code == code).unwrap()
}

fn answers(both: &Both, sql: &str) -> String {
    let said = tool()
        .unwrap()
        .run(&both.file, format!("SET HEADING OFF;\n{sql}\n").as_bytes());
    let said = said.unwrap();
    let lines: Vec<&str> = said
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    lines.join(" ")
}

#[test]
fn a_partner_that_saga_deleted_stays_while_documents_here_use_it() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    both.change_saga(
        "INSERT INTO FURNIZORI (COD, DENUMIRE, ANALITIC, TARA)
         SELECT 'ZZ9', 'FURNIZOR DE STERS', ANALITIC, TARA FROM FURNIZORI WHERE COD = '00001'; COMMIT;",
    );
    assert!(both.sync(&[]).done);
    let partner = supplier(&both, "ZZ9");
    let draft = common::draft(
        &mut both.ledger(),
        &header(Direction::In, "SCHITA", partner.id, "2026-12-20"),
        &[common::line("1", "100", "628")],
    );
    both.change_saga("DELETE FROM FURNIZORI WHERE COD = 'ZZ9'; COMMIT;");
    let done = both.sync(&[]);
    assert!(done.done, "{done:?}");
    assert!(done.notes.iter().any(|n| n.contains("rămâne")), "{done:?}");
    let ledger = both.ledger();
    assert_eq!(
        ledger.document(draft).unwrap().partner_name,
        "FURNIZOR DE STERS"
    );
    assert_eq!(ledger.lines(draft).unwrap().len(), 1);
    drop(ledger);
    both.assert_equal();
    assert_eq!(supplier(&both, "ZZ9").name, "FURNIZOR DE STERS");
}

#[test]
fn a_document_that_saga_deleted_and_that_is_paid_here_is_asked_about() {
    for keep in [Keep::Here, Keep::Saga] {
        let Some((mut both, Some(_))) = one(LinkMode::Write) else {
            return;
        };
        let id = {
            let mut ledger = both.ledger();
            let partner = common::supplier(&mut ledger);
            let head = header(Direction::In, "PLATIT", partner, "2026-12-03");
            common::validated(&mut ledger, &head, &[common::line("1", "100", "628")])
        };
        assert!(both.sync(&[]).done);
        both.ledger()
            .pay(&user(), id, &payment("2026-12-06", "5121", "50"))
            .unwrap();
        both.change_saga(
            "UPDATE INTRARI SET VALIDAT = NULL WHERE NR_INTRARE = 'PLATIT';
             DELETE FROM INTR_DET WHERE ID_INTRARE = (SELECT ID_INTRARE FROM INTRARI WHERE NR_INTRARE = 'PLATIT');
             DELETE FROM REGISTRU WHERE NDP = 'PLATIT';
             DELETE FROM INTRARI WHERE NR_INTRARE = 'PLATIT'; COMMIT;",
        );
        let asked = both.sync(&[]);
        assert!(!asked.done, "{asked:?}");
        assert_eq!(asked.conflicts.len(), 1, "{asked:?}");
        assert_eq!(asked.conflicts[0].here, "plătit");
        let done = both.sync(&[(&asked.conflicts[0].key, keep)]);
        assert!(done.done, "{done:?}");
        both.assert_equal();
        assert_eq!(both.ledger().document(id).is_ok(), keep == Keep::Here);
    }
}

#[test]
fn what_saga_empties_or_shortens_is_empty_and_short_here() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let long = "SC EXEMPLU CONSTRUCT INDUSTRIAL SRL IN INSOLVENTA";
    both.change_saga(&format!(
        "UPDATE FURNIZORI SET EMAIL = ''; UPDATE CLIENTI SET EMAIL = '';
         UPDATE FURNIZORI SET EMAIL = 'a@b.ro', DENUMIRE = '{long}' WHERE COD = '00001'; COMMIT;"
    ));
    assert!(both.sync(&[]).done);
    let partner = supplier(&both, "00001");
    assert_eq!(
        (partner.email.as_str(), partner.name.as_str()),
        ("a@b.ro", long)
    );
    both.change_saga(
        "UPDATE FURNIZORI SET EMAIL = '', DENUMIRE = 'SC EXEMPLU CONSTRUCT INDUSTRIAL SRL' WHERE COD = '00001'; COMMIT;",
    );
    assert!(both.sync(&[]).done);
    let partner = supplier(&both, "00001");
    assert_eq!(
        (partner.email.as_str(), partner.name.as_str()),
        ("", "SC EXEMPLU CONSTRUCT INDUSTRIAL SRL")
    );
    // A later change here does not bring the old texts back.
    let changed = Partner {
        phone: "0700000000".into(),
        ..partner.clone()
    };
    both.ledger()
        .save_partner(&user(), PartnerKind::Supplier, Some(partner.id), &changed)
        .unwrap();
    assert!(both.sync(&[]).done);
    let there = answers(
        &both,
        "SELECT 'E=' || COALESCE(EMAIL, '') || ';T=' || TEL || ';N=' || DENUMIRE FROM FURNIZORI WHERE COD = '00001';",
    );
    assert!(
        there.contains("E=;T=0700000000;N=SC EXEMPLU CONSTRUCT INDUSTRIAL SRL"),
        "{there}"
    );
    assert!(!there.contains("INSOLVENTA"), "{there}");
}

#[test]
fn a_new_agent_of_saga_comes_with_the_partner() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    both.change_saga(
        "UPDATE FURNIZORI SET AGENT = 'A9', DEN_AGENT = 'AGENT NOU' WHERE COD = '00001'; COMMIT;",
    );
    let done = both.sync(&[]);
    assert!(done.done, "{done:?}");
    let partner = supplier(&both, "00001");
    let agents = both.ledger().agents().unwrap();
    let agent = agents
        .iter()
        .find(|a| Some(a.id) == partner.agent)
        .expect("the agent");
    assert_eq!(
        (agent.code.as_str(), agent.name.as_str()),
        ("A9", "AGENT NOU")
    );
    let changed = Partner {
        phone: "0700000000".into(),
        ..partner.clone()
    };
    both.ledger()
        .save_partner(&user(), PartnerKind::Supplier, Some(partner.id), &changed)
        .unwrap();
    assert!(both.sync(&[]).done);
    assert!(
        answers(
            &both,
            "SELECT 'A=' || AGENT FROM FURNIZORI WHERE COD = '00001';"
        )
        .contains("A=A9")
    );
}

#[test]
fn the_same_new_partner_with_other_facts_is_asked_about() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let new = Partner {
        name: "DUBLU SRL".into(),
        tax_code: "RO111".into(),
        ..Partner::default()
    };
    let made = both
        .ledger()
        .save_partner(&user(), PartnerKind::Supplier, None, &new)
        .unwrap();
    both.change_saga(&format!(
        "INSERT INTO FURNIZORI (COD, DENUMIRE, COD_FISCAL, ANALITIC) VALUES ('{}', 'DUBLU SRL', 'RO222', '401'); COMMIT;",
        made.code
    ));
    let asked = both.sync(&[]);
    assert!(!asked.done);
    assert_eq!(asked.conflicts.len(), 1, "{asked:?}");
    let done = both.sync(&[(&asked.conflicts[0].key, Keep::Here)]);
    assert!(done.done, "{done:?}");
    let sql = format!(
        "SELECT 'F=' || COD_FISCAL FROM FURNIZORI WHERE COD = '{}';",
        made.code
    );
    assert!(answers(&both, &sql).contains("F=RO111"));
    assert_eq!(supplier(&both, &made.code).tax_code, "RO111");
}

#[test]
fn a_stock_step_never_takes_away_what_saga_wrote_in_the_same_month() {
    use libreconta_core::closing::Step;
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let month = both.ledger().current_month().unwrap();
    both.change_saga(&format!(
        "INSERT INTO REGISTRU (ID_NOTA, SUMA, EXPLICATIE, DATA, NDP, CONT_D, CONT_C, ID_CONT_D, ID_CONT_C, VALIDAT, TIP)
         SELECT FIRST 1 GEN_ID(GEN_DB, 1), 55.55, 'Descarcare facuta in SAGA', DATE '{}-20', 'BC9', CONT_D, CONT_C, ID_CONT_D, ID_CONT_C, 'l', 'S'
         FROM REGISTRU WHERE TIP = 'S'; COMMIT;",
        month.first_day().format("%Y-%m")
    ));
    let steps = [
        Step::Result,
        Step::Tax,
        Step::Vat,
        Step::Depreciation,
        Step::Discharge,
        Step::Stock,
    ];
    for step in steps {
        let _ = both.ledger().undo_step(&user(), step);
    }
    let count = "SELECT 'N=' || COUNT(*) || ';' FROM REGISTRU WHERE SUMA = 55.55 AND TIP = 'S';";
    let asked = both.sync(&[]);
    assert!(!asked.done, "{asked:?}");
    assert!(
        asked.conflicts.iter().any(|c| c.key.ends_with(" stock")),
        "{asked:?}"
    );
    assert!(answers(&both, count).contains("N=1;"));
}

#[test]
fn a_setting_changed_on_both_sides_is_asked_about() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let mut settings = both.ledger().settings().unwrap();
    settings.vat = libreconta_core::ledger::VatMode::Quarterly;
    both.ledger().save_settings(&user(), &settings).unwrap();
    both.change_saga("UPDATE SOCIET SET PLATA_TVA = 3; COMMIT;");
    let asked = both.sync(&[]);
    assert!(!asked.done, "{asked:?}");
    assert_eq!(asked.conflicts[0].key, "setare vat", "{asked:?}");
    assert!(both.sync(&[("setare vat", Keep::Saga)]).done);
    assert_eq!(
        both.ledger().settings().unwrap().vat,
        libreconta_core::ledger::VatMode::None
    );
}

/// An invoice that stands in both programs.
fn invoice(both: &mut Both, number: &str) -> i64 {
    let id = {
        let mut ledger = both.ledger();
        let partner = common::supplier(&mut ledger);
        let head = header(Direction::In, number, partner, "2026-12-03");
        common::validated(&mut ledger, &head, &[common::line("1", "100", "628")])
    };
    assert!(both.sync(&[]).done);
    id
}

#[test]
fn a_payment_here_counts_also_when_saga_changed_the_invoice() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let id = invoice(&mut both, "PLATIT");
    both.ledger()
        .pay(&user(), id, &payment("2026-12-06", "5121", "50"))
        .unwrap();
    both.change_saga(
        "UPDATE INTRARI SET INF_SUPLM = 'verificat' WHERE NR_INTRARE = 'PLATIT'; COMMIT;",
    );
    assert!(both.sync(&[]).done);
    assert_eq!(common::unpaid(&both.ledger(), id), "71.00");
    let there = "SELECT 'N=' || NEACHITAT || ';' FROM INTRARI WHERE NR_INTRARE = 'PLATIT';";
    assert!(answers(&both, there).contains("N=71.00;"));
    both.assert_equal();
    let again = both.sync(&[]);
    assert_eq!((again.to_saga_count, again.from_saga_count), (0, 0));
}

#[test]
fn a_payment_in_saga_counts_also_when_the_invoice_changed_here() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let id = invoice(&mut both, "PLATIT");
    both.change_saga(
        "SET TERM ^ ;
         EXECUTE BLOCK AS DECLARE N BIGINT; DECLARE F BIGINT; BEGIN
           N = GEN_ID(GEN_DB, 1);
           SELECT ID_INTRARE FROM INTRARI WHERE NR_INTRARE = 'PLATIT' INTO :F;
           INSERT INTO REGISTRU (ID_NOTA, SUMA, EXPLICATIE, DATA, NDP, CONT_D, CONT_C, ID_CONT_D, ID_CONT_C, FEL_D, VALIDAT, TIP)
             SELECT :N, 50, 'Achit.', DATE '2026-12-07', 'OP7', CONT_FUR, '5121', CONT_FUR, '5121', 'Banca', 'l', 'A' FROM INTRARI WHERE ID_INTRARE = :F;
           INSERT INTO NOTE_FACTURI (ID_NOTA, ID_FACTURA, SUMA, DATA) VALUES (:N, :F, 50, DATE '2026-12-07');
           UPDATE INTRARI SET NEACHITAT = 71 WHERE ID_INTRARE = :F;
         END^ SET TERM ; ^ COMMIT;",
    );
    {
        let mut ledger = both.ledger();
        ledger.devalidate_document(&user(), id, true).unwrap();
        ledger
            .save_line(&user(), id, None, &common::line("1", "7", "628"))
            .unwrap();
        ledger.validate_documents(&user(), &[id]).unwrap();
    }
    let done = both.sync(&[]);
    assert!(done.done, "{done:?}");
    assert_eq!(common::unpaid(&both.ledger(), id), "79.47");
    both.assert_equal();
}

#[test]
fn the_same_invoice_typed_in_both_programs_is_one() {
    for keep in [Keep::Here, Keep::Saga] {
        let Some((mut both, Some(_))) = one(LinkMode::Write) else {
            return;
        };
        let partner = supplier(&both, "00001");
        let id = common::validated(
            &mut both.ledger(),
            &header(Direction::In, "FN-500", partner.id, "2026-12-03"),
            &[common::line("1", "100", "628")],
        );
        both.ledger()
            .pay(&user(), id, &payment("2026-12-06", "5121", "50"))
            .unwrap();
        both.change_saga(
            "SET TERM ^ ;
         EXECUTE BLOCK AS DECLARE N BIGINT; BEGIN
               N = GEN_ID(GEN_DB, 1);
               INSERT INTO INTRARI (ID_INTRARE, NR_INTRARE, BAZA_TVA, TVA, TOTAL, NEACHITAT, DATA, SCADENT, COD, DENUMIRE, CONT_FUR, NR_NIR, TIP_O)
                 SELECT :N, 'FN-500', 200, 42, 242, NULL, DATE '2026-12-03', DATE '2026-12-03', COD, DENUMIRE, ANALITIC, '99', '001' FROM FURNIZORI WHERE COD = '00001';
               INSERT INTO INTR_DET (ID_U, ID_INTRARE, CANTITATE, PRET_UNITAR, VALOARE, TVA_DED, TOTAL, DENUMIRE, DEN_TIP, TVA_ART, CONT)
                 VALUES (GEN_ID(GEN_DB, 1), :N, 1, 200, 200, 42, 242, 'Scris in SAGA', 'Nedefinit', 21, '628');
             END^ SET TERM ; ^ COMMIT;",
        );
        let asked = both.sync(&[]);
        assert!(!asked.done, "{asked:?}");
        assert_eq!(asked.conflicts.len(), 1, "{asked:?}");
        assert!(asked.notes.iter().any(|n| n.contains("una singură")));
        let key = asked.conflicts[0].key.clone();
        let answer = both.companies.sync_with_saga(
            &user(),
            &both.code,
            tool().as_ref().map(|t| t as _),
            &HashMap::from([(key, keep)]),
            false,
        );
        let there = "SELECT 'N=' || COUNT(*) || ';' FROM INTRARI WHERE NR_INTRARE = 'FN-500';";
        assert!(answers(&both, there).contains("N=1;"));
        let count = documents(&both.ledger(), Direction::In)
            .iter()
            .filter(|d| d.starts_with("FN-500 "))
            .count();
        assert_eq!(count, 1);
        assert!(answer.unwrap().done);
        both.assert_equal();
        let total = if keep == Keep::Here {
            "121.00"
        } else {
            "242.00"
        };
        let there = "SELECT 'T=' || TOTAL || ';' FROM INTRARI WHERE NR_INTRARE = 'FN-500';";
        assert!(answers(&both, there).contains(&format!("T={total};")));
        let again = both.sync(&[]);
        assert_eq!((again.to_saga_count, again.from_saga_count), (0, 0));
    }
}

/// What SAGA C corrected to something shorter is no text that was cut: it comes, and the next
/// change here does not put the old one back.
#[test]
fn a_shorter_number_account_or_tax_code_of_saga_comes() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let id = invoice(&mut both, "12345");
    assert!(both.sync(&[]).done);
    let account = both.ledger().document(id).unwrap().account.unwrap();
    assert!(account.as_str().starts_with("401."), "{account:?}");
    both.change_saga("UPDATE FURNIZORI SET COD_FISCAL = '98765438' WHERE COD = '00001'; COMMIT;");
    assert!(both.sync(&[]).done);
    both.change_saga(
        "SET TERM ^ ;
         EXECUTE BLOCK AS DECLARE F BIGINT; BEGIN
           SELECT ID_INTRARE FROM INTRARI WHERE NR_INTRARE = '12345' INTO :F;
           UPDATE REGISTRU SET CONT_C = '401', ID_CONT_C = '401' WHERE ID_NOTA = :F AND CONT_C STARTING WITH '401.';
           UPDATE REGISTRU SET NDP = '1234' WHERE ID_NOTA = :F;
           UPDATE INTRARI SET NR_INTRARE = '1234', CONT_FUR = '401' WHERE ID_INTRARE = :F;
           UPDATE FURNIZORI SET COD_FISCAL = '9876543' WHERE COD = '00001';
         END^ SET TERM ; ^ COMMIT;",
    );
    let done = both.sync(&[]);
    assert!(done.done, "{done:?}");
    let found = both.ledger().document(id).unwrap();
    assert_eq!(found.header.number, "1234");
    assert_eq!(found.account.unwrap().as_str(), "401");
    assert_eq!(supplier(&both, "00001").tax_code, "9876543");
    // Work here goes on from what SAGA has.
    both.ledger()
        .pay(&user(), id, &payment("2026-12-06", "5121", "50"))
        .unwrap();
    let mut partner = supplier(&both, "00001");
    partner.phone = "0212345678".to_owned();
    both.ledger()
        .save_partner(&user(), PartnerKind::Supplier, Some(partner.id), &partner)
        .unwrap();
    assert!(both.sync(&[]).done);
    both.assert_equal();
    let there = "SELECT 'D=' || NR_INTRARE || '/' || CONT_FUR || '/' || NEACHITAT || ';' FROM INTRARI WHERE NR_INTRARE STARTING WITH '1234';
         SELECT 'F=' || COD_FISCAL || '/' || TEL || ';' FROM FURNIZORI WHERE COD = '00001';";
    let there = answers(&both, there);
    assert!(there.contains("D=1234/401/71.00;"), "{there}");
    assert!(there.contains("F=9876543/0212345678;"), "{there}");
}

/// In SAGA C a note can be set against an invoice also when it books another account. It takes
/// off what is unpaid on both sides, once.
#[test]
fn a_note_on_another_account_settles_an_invoice_once() {
    const PAID: &str = "SET TERM ^ ;
         EXECUTE BLOCK AS DECLARE N BIGINT; DECLARE F BIGINT; BEGIN
           N = GEN_ID(GEN_DB, 1);
           SELECT ID_INTRARE FROM INTRARI WHERE NR_INTRARE = 'PLATIT' INTO :F;
           INSERT INTO REGISTRU (ID_NOTA, SUMA, EXPLICATIE, DATA, NDP, CONT_D, CONT_C, ID_CONT_D, ID_CONT_C, FEL_D, VALIDAT, TIP)
             VALUES (:N, 20, 'Achit.', DATE '2026-12-07', 'OP8', '401', '5121', '401', '5121', 'Banca', 'l', 'A');
           INSERT INTO NOTE_FACTURI (ID_NOTA, ID_FACTURA, SUMA, DATA) VALUES (:N, :F, 20, DATE '2026-12-07');
           UPDATE INTRARI SET NEACHITAT = NEACHITAT - 20 WHERE ID_INTRARE = :F;
         END^ SET TERM ; ^ COMMIT;";
    const LEFT: &str = "SELECT 'N=' || NEACHITAT || ';' FROM INTRARI WHERE NR_INTRARE = 'PLATIT';";
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let id = invoice(&mut both, "PLATIT");
    assert!(both.sync(&[]).done);
    both.change_saga(PAID);
    assert!(both.sync(&[]).done);
    assert_eq!(common::unpaid(&both.ledger(), id), "101.00");
    both.assert_equal();
    // A payment here, now that the note is on both sides.
    both.ledger()
        .pay(&user(), id, &payment("2026-12-08", "5121", "10"))
        .unwrap();
    assert!(both.sync(&[]).done);
    assert_eq!(common::unpaid(&both.ledger(), id), "91.00");
    assert!(answers(&both, LEFT).contains("N=91.00;"));
    both.assert_equal();
    // Both at once.
    both.ledger()
        .pay(&user(), id, &payment("2026-12-09", "5121", "11"))
        .unwrap();
    both.change_saga(&PAID.replace("OP8", "OP9"));
    assert!(both.sync(&[]).done);
    assert_eq!(common::unpaid(&both.ledger(), id), "60.00");
    assert!(answers(&both, LEFT).contains("N=60.00;"));
    both.assert_equal();
    // SAGA takes one of them back.
    both.change_saga(
        "SET TERM ^ ;
         EXECUTE BLOCK AS DECLARE N BIGINT; BEGIN
           SELECT ID_NOTA FROM REGISTRU WHERE NDP = 'OP9' INTO :N;
           DELETE FROM NOTE_FACTURI WHERE ID_NOTA = :N;
           DELETE FROM REGISTRU WHERE ID_NOTA = :N;
           UPDATE INTRARI SET NEACHITAT = NEACHITAT + 20 WHERE NR_INTRARE = 'PLATIT';
         END^ SET TERM ; ^ COMMIT;",
    );
    assert!(both.sync(&[]).done);
    assert_eq!(common::unpaid(&both.ledger(), id), "80.00");
    both.assert_equal();
    let again = both.sync(&[]);
    assert_eq!((again.to_saga_count, again.from_saga_count), (0, 0));
}

/// The same when the note was there before the link: a payment here is all that changes.
#[test]
fn a_note_on_another_account_from_before_the_link_is_counted_once() {
    let (Some(tool), Some((_, database))) =
        (tool(), moments().into_iter().find(|m| m.0 == "sales-1"))
    else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let before = folder.path().join("inainte.fdb");
    std::fs::copy(&database, &before).unwrap();
    let said = tool.run(
        &before,
        b"SET TERM ^ ;
         EXECUTE BLOCK AS DECLARE N BIGINT; DECLARE F BIGINT; BEGIN
           SELECT FIRST 1 ID_INTRARE FROM INTRARI WHERE VALIDAT = 'V' AND NEACHITAT > 40 ORDER BY ID_INTRARE INTO :F;
           N = GEN_ID(GEN_DB, 1);
           INSERT INTO REGISTRU (ID_NOTA, SUMA, EXPLICATIE, DATA, NDP, CONT_D, CONT_C, ID_CONT_D, ID_CONT_C, FEL_D, VALIDAT, TIP)
             VALUES (:N, 20, 'Achit.', DATE '2026-12-07', 'OP8', '401', '5121', '401', '5121', 'Banca', 'l', 'A');
           INSERT INTO NOTE_FACTURI (ID_NOTA, ID_FACTURA, SUMA, DATA) VALUES (:N, :F, 20, DATE '2026-12-07');
           UPDATE INTRARI SET NEACHITAT = NEACHITAT - 20 WHERE ID_INTRARE = :F;
         END^ SET TERM ; ^ COMMIT;",
    );
    assert!(!said.unwrap().contains("Statement failed"));
    let mut both = linked(&before, LinkMode::Write, Some(&tool));
    let books = both.folder.path().join("date").join(&both.code);
    let id: i64 = rusqlite::Connection::open(books.join("registre.db"))
        .unwrap()
        .query_row(
            "SELECT document FROM payment
             WHERE entry IS NULL AND other = document AND amount = 2000",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let left = common::unpaid(&both.ledger(), id);
    both.ledger()
        .pay(&user(), id, &payment("2026-12-08", "5121", "10"))
        .unwrap();
    assert!(both.sync(&[]).done);
    assert_ne!(common::unpaid(&both.ledger(), id), left);
    both.assert_equal();
}

/// Links a payment of SAGA on another account to an invoice, 20 lei each time.
fn paid_elsewhere(both: &Both, number: &str, paper: &str) {
    both.change_saga(&format!(
        "SET TERM ^ ;
         EXECUTE BLOCK AS DECLARE N BIGINT; DECLARE F BIGINT; BEGIN
           N = GEN_ID(GEN_DB, 1);
           SELECT ID_INTRARE FROM INTRARI WHERE NR_INTRARE = '{number}' INTO :F;
           INSERT INTO REGISTRU (ID_NOTA, SUMA, EXPLICATIE, DATA, NDP, CONT_D, CONT_C, ID_CONT_D, ID_CONT_C, FEL_D, VALIDAT, TIP)
             VALUES (:N, 20, 'Achit.', DATE '2026-12-07', '{paper}', '401', '5121', '401', '5121', 'Banca', 'l', 'A');
           INSERT INTO NOTE_FACTURI (ID_NOTA, ID_FACTURA, SUMA, DATA) VALUES (:N, :F, 20, DATE '2026-12-07');
           UPDATE INTRARI SET NEACHITAT = NEACHITAT - 20 WHERE ID_INTRARE = :F;
         END^ SET TERM ; ^ COMMIT;"
    ));
}

fn left_there(both: &Both, number: &str) -> String {
    let said = answers(
        both,
        &format!("SELECT 'N=' || NEACHITAT || ';' FROM INTRARI WHERE NR_INTRARE = '{number}';"),
    );
    said.trim_start_matches("N=")
        .trim_end_matches(';')
        .to_owned()
}

/// A correction by hand here and such a payment of SAGA meet on one invoice.
#[test]
fn a_correction_by_hand_and_a_payment_of_saga_both_count() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let id = invoice(&mut both, "REGLAT");
    let unpaid = |both: &Both| common::unpaid(&both.ledger(), id);
    let set = |both: &Both, sum: &str| {
        let sum = sum.parse().unwrap();
        both.ledger().set_unpaid(&user(), id, sum).unwrap();
    };
    set(&both, "91");
    paid_elsewhere(&both, "REGLAT", "OP8");
    assert!(both.sync(&[]).done);
    assert_eq!(
        (unpaid(&both), left_there(&both, "REGLAT")),
        ("71.00".into(), "71.00".into())
    );
    both.assert_equal();
    // The other way round: the payment is here, then the correction, then SAGA takes it back.
    set(&both, "50");
    assert!(both.sync(&[]).done);
    assert_eq!(left_there(&both, "REGLAT"), "50.00");
    both.change_saga(
        "SET TERM ^ ;
         EXECUTE BLOCK AS DECLARE N BIGINT; BEGIN
           SELECT ID_NOTA FROM REGISTRU WHERE NDP = 'OP8' INTO :N;
           DELETE FROM NOTE_FACTURI WHERE ID_NOTA = :N;
           DELETE FROM REGISTRU WHERE ID_NOTA = :N;
           UPDATE INTRARI SET NEACHITAT = NEACHITAT + 20 WHERE NR_INTRARE = 'REGLAT';
         END^ SET TERM ; ^ COMMIT;",
    );
    assert!(both.sync(&[]).done);
    assert_eq!(unpaid(&both), "70.00");
    both.assert_equal();
    let again = both.sync(&[]);
    assert_eq!((again.to_saga_count, again.from_saga_count), (0, 0));
}

/// With "Numai citire" a correction here stays; what SAGA has comes once it is taken back.
#[test]
fn a_payment_of_saga_comes_after_the_correction_here_is_taken_back() {
    let Some((mut both, Some(_))) = one(LinkMode::Read) else {
        return;
    };
    let answer = answers(
        &both,
        "SELECT FIRST 1 NR_INTRARE || ';' FROM INTRARI WHERE VALIDAT = 'V' AND NEACHITAT > 40 AND NEACHITAT = TOTAL ORDER BY ID_INTRARE;",
    );
    let number = answer.trim_end_matches(';').trim().to_owned();
    let (id, whole) = {
        let ledger = both.ledger();
        let all = ledger
            .documents(Direction::In, &DocumentFilter::default())
            .unwrap();
        let found = all.iter().find(|d| d.header.number == number);
        let found = found.unwrap_or_else(|| panic!("{number:?}"));
        (found.id, found.unpaid)
    };
    let ten: Money = "10".parse().unwrap();
    let twenty: Money = "20".parse().unwrap();
    both.ledger().set_unpaid(&user(), id, whole - ten).unwrap();
    assert!(both.sync(&[]).done);
    paid_elsewhere(&both, &number, "OP8");
    assert!(both.sync(&[]).done);
    both.ledger().set_unpaid(&user(), id, whole).unwrap();
    assert!(both.sync(&[]).done);
    assert_eq!(both.ledger().document(id).unwrap().unpaid, whole - twenty);
    both.assert_equal();
}

/// What is unpaid can be corrected by hand in SAGA too: the correction comes, and one on each
/// side is a question.
#[test]
fn a_correction_by_hand_in_saga_comes_or_is_asked_about() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let id = invoice(&mut both, "REGLAT");
    both.change_saga("UPDATE INTRARI SET NEACHITAT = 100 WHERE NR_INTRARE = 'REGLAT'; COMMIT;");
    assert!(both.sync(&[]).done);
    assert_eq!(common::unpaid(&both.ledger(), id), "100.00");
    both.assert_equal();
    both.change_saga("UPDATE INTRARI SET NEACHITAT = 90 WHERE NR_INTRARE = 'REGLAT'; COMMIT;");
    both.ledger()
        .set_unpaid(&user(), id, "80".parse().unwrap())
        .unwrap();
    let asked = both.sync(&[]);
    assert!(!asked.done && asked.conflicts.len() == 1, "{asked:?}");
    let key = asked.conflicts[0].key.clone();
    assert!(both.sync(&[(&key, Keep::Here)]).done);
    assert_eq!(common::unpaid(&both.ledger(), id), "80.00");
    assert_eq!(left_there(&both, "REGLAT"), "80.00");
    both.assert_equal();
}

/// A document that was validated again here has lost what SAGA took off it: that comes back.
#[test]
fn a_document_validated_again_keeps_the_payment_of_saga() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let id = invoice(&mut both, "REGLAT");
    paid_elsewhere(&both, "REGLAT", "OP8");
    assert!(both.sync(&[]).done);
    {
        let mut ledger = both.ledger();
        ledger.devalidate_document(&user(), id, true).unwrap();
        ledger
            .save_line(&user(), id, None, &common::line("1", "7", "628"))
            .unwrap();
        ledger.validate_documents(&user(), &[id]).unwrap();
    }
    assert!(both.sync(&[]).done);
    assert_eq!(common::unpaid(&both.ledger(), id), "109.47");
    assert_eq!(left_there(&both, "REGLAT"), "109.47");
    both.assert_equal();
    let again = both.sync(&[]);
    assert_eq!((again.to_saga_count, again.from_saga_count), (0, 0));
}

/// The same with "Numai citire": validated again without a change, it is no work of here.
#[test]
fn a_document_validated_again_follows_saga_when_the_link_only_reads() {
    let Some((mut both, Some(_))) = one(LinkMode::Read) else {
        return;
    };
    let whole = {
        let all = both
            .ledger()
            .documents(Direction::In, &DocumentFilter::default());
        let all = all.unwrap();
        let found = all.iter().find(|d| d.header.number == "BC1").unwrap();
        (found.id, found.unpaid)
    };
    let twenty: Money = "20".parse().unwrap();
    paid_elsewhere(&both, "BC1", "OP8");
    assert!(both.sync(&[]).done);
    {
        let mut ledger = both.ledger();
        ledger.devalidate_document(&user(), whole.0, true).unwrap();
        ledger.validate_documents(&user(), &[whole.0]).unwrap();
    }
    assert!(both.sync(&[]).done);
    let unpaid = |both: &Both| both.ledger().document(whole.0).unwrap().unpaid;
    assert_eq!(unpaid(&both), whole.1 - twenty);
    paid_elsewhere(&both, "BC1", "OP9");
    assert!(both.sync(&[]).done);
    assert_eq!(unpaid(&both), whole.1 - twenty - twenty);
    both.assert_equal();
}

/// The rows of the saved returns 300 here, by month.
fn returns(both: &Both) -> Vec<String> {
    let books = both.folder.path().join("date").join(&both.code);
    let conn = rusqlite::Connection::open(books.join("registre.db")).unwrap();
    let mut read = conn
        .prepare(
            "SELECT period || ' ' || row || ' ' || base || ' ' || vat FROM d300_row ORDER BY 1",
        )
        .unwrap();
    let rows = read.query_map([], |r| r.get(0)).unwrap();
    rows.map(|r| r.unwrap()).collect()
}

/// Each month of the returns goes by itself: one that is saved here stays, one of SAGA comes,
/// and only the same month with other sums is a question, asked once.
#[test]
fn a_saved_return_is_lost_on_no_side() {
    let database = moments().into_iter().find(|m| m.0 == "sales-1");
    let (Some((_, database)), Some(tool)) = (database, tool()) else {
        return;
    };
    let month = |text: &str| text.parse::<Month>().unwrap();
    let mut both = linked(&database, LinkMode::Write, Some(&tool));
    let of = |both: &Both, month: &str| -> Vec<String> {
        let all = returns(both).into_iter();
        all.filter(|r| r.starts_with(month)).collect()
    };
    let february = of(&both, "2026-02");
    assert!(!february.is_empty());
    let save =
        |both: &Both, text: &str| both.ledger().save_return_300(&user(), month(text)).unwrap();
    invoice(&mut both, "DECONT");
    save(&both, "2026-12");
    let own = of(&both, "2026-12");
    assert!(!own.is_empty());
    // The link is made again: what only stands here stays.
    let again = both
        .companies
        .link_to_saga(&user(), &both.code, LinkMode::Off, None, None);
    again.unwrap();
    std::fs::remove_file(
        both.folder
            .path()
            .join("date")
            .join(&both.code)
            .join("punte.db"),
    )
    .ok();
    let made = both.companies.link_to_saga(
        &user(),
        &both.code,
        LinkMode::Write,
        Some(&both.file),
        Some(&tool),
    );
    assert!(made.unwrap().done);
    assert_eq!(of(&both, "2026-12"), own);
    both.change_saga(
        "INSERT INTO D300 (PK, RAND, VALOARE, TVA, LUNA, \"an\") VALUES (900001, '9', 700, 147, 10, 2026); COMMIT;",
    );
    assert!(both.sync(&[]).done);
    assert_eq!(of(&both, "2026-10"), ["2026-10 9 700 147"]);
    assert_eq!(
        (of(&both, "2026-12"), of(&both, "2026-02")),
        (own.clone(), february)
    );
    // The same month on both sides.
    both.change_saga(
        "INSERT INTO D300 (PK, RAND, VALOARE, TVA, LUNA, \"an\") VALUES (900002, '9', 1, 0, 12, 2026); COMMIT;",
    );
    let asked = both.sync(&[]);
    assert!(!asked.done && asked.conflicts.len() == 1, "{asked:?}");
    assert!(!asked.conflicts[0].versions.is_empty(), "{asked:?}");
    let key = asked.conflicts[0].key.clone();
    assert!(both.sync(&[(&key, Keep::Here)]).done);
    assert_eq!(of(&both, "2026-12"), own);
    let again = both.sync(&[]);
    assert!(again.done && again.conflicts.is_empty(), "{again:?}");
    // The answer holds for that return of SAGA, not for its next one.
    both.change_saga("UPDATE D300 SET VALOARE = 2 WHERE PK = 900002; COMMIT;");
    let asked = both.sync(&[]);
    assert!(!asked.done && asked.conflicts.len() == 1, "{asked:?}");
    let key = asked.conflicts[0].key.clone();
    assert!(both.sync(&[(&key, Keep::Saga)]).done);
    assert_eq!(of(&both, "2026-12"), ["2026-12 9 2 0"]);
    // Saved here again, and other work goes over in between.
    save(&both, "2026-12");
    invoice(&mut both, "INTRE");
    both.change_saga("UPDATE D300 SET VALOARE = 3 WHERE PK = 900002; COMMIT;");
    let asked = both.sync(&[]);
    assert!(!asked.done && asked.conflicts.len() == 1, "{asked:?}");
}

/// The VAT that a payment makes due comes with it.
#[test]
fn the_vat_of_a_payment_of_saga_comes_with_it() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let partner = supplier(&both, "00001");
    let mut head = header(Direction::In, "INCASARE", partner.id, "2026-12-03");
    head.cash_vat = true;
    common::validated(
        &mut both.ledger(),
        &head,
        &[common::line("1", "100", "628")],
    );
    assert!(both.sync(&[]).done);
    both.change_saga(
        "SET TERM ^ ;
         EXECUTE BLOCK AS DECLARE N BIGINT; DECLARE F BIGINT; BEGIN
           N = GEN_ID(GEN_DB, 1);
           SELECT ID_INTRARE FROM INTRARI WHERE NR_INTRARE = 'INCASARE' INTO :F;
           INSERT INTO REGISTRU (ID_NOTA, SUMA, EXPLICATIE, DATA, NDP, CONT_D, CONT_C, ID_CONT_D, ID_CONT_C, FEL_D, VALIDAT, TIP)
             SELECT :N, 60.50, 'Achit.', DATE '2026-12-07', 'OP7', CONT_FUR, '5121', CONT_FUR, '5121', 'Banca', 'l', 'A' FROM INTRARI WHERE ID_INTRARE = :F;
           INSERT INTO REGISTRU (ID_NOTA, SUMA, EXPLICATIE, DATA, NDP, CONT_D, CONT_C, ID_CONT_D, ID_CONT_C, FEL_D, VALIDAT, TIP)
             VALUES (:N, 10.50, 'TVA', DATE '2026-12-07', 'OP7', '4426', '4428', '4426', '4428', 'TVA - plată', 'l', 'A');
           INSERT INTO NOTE_FACTURI (ID_NOTA, ID_FACTURA, SUMA, DATA, TVAINC, TVA_P) VALUES (:N, :F, 60.50, DATE '2026-12-07', 10.50, 21);
           UPDATE INTRARI SET NEACHITAT = NEACHITAT - 60.50 WHERE ID_INTRARE = :F;
         END^ SET TERM ; ^ COMMIT;",
    );
    assert!(both.sync(&[]).done);
    let books = both.folder.path().join("date").join(&both.code);
    let due: i64 = rusqlite::Connection::open(books.join("registre.db"))
        .unwrap()
        .query_row(
            "SELECT coalesce(sum(v.vat), 0) FROM payment_vat v JOIN payment p ON p.id = v.payment
             JOIN document d ON d.id = p.document WHERE d.number = 'INCASARE'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(due, 1050);
    both.assert_equal();
}

/// The same when nothing is written in SAGA C.
#[test]
fn a_note_on_another_account_is_counted_when_the_link_only_reads() {
    let Some((mut both, Some(_))) = one(LinkMode::Read) else {
        return;
    };
    both.change_saga(
        "SET TERM ^ ;
         EXECUTE BLOCK AS DECLARE N BIGINT; DECLARE F BIGINT; BEGIN
           SELECT FIRST 1 ID_INTRARE FROM INTRARI WHERE VALIDAT = 'V' AND NEACHITAT > 30 ORDER BY ID_INTRARE INTO :F;
           N = GEN_ID(GEN_DB, 1);
           INSERT INTO REGISTRU (ID_NOTA, SUMA, EXPLICATIE, DATA, NDP, CONT_D, CONT_C, ID_CONT_D, ID_CONT_C, FEL_D, VALIDAT, TIP)
             VALUES (:N, 20, 'Achit.', DATE '2026-12-07', 'OP8', '401', '5121', '401', '5121', 'Banca', 'l', 'A');
           INSERT INTO NOTE_FACTURI (ID_NOTA, ID_FACTURA, SUMA, DATA) VALUES (:N, :F, 20, DATE '2026-12-07');
           UPDATE INTRARI SET NEACHITAT = NEACHITAT - 20 WHERE ID_INTRARE = :F;
         END^ SET TERM ; ^ COMMIT;",
    );
    let done = both.sync(&[]);
    assert!(done.done, "{done:?}");
    both.assert_equal();
}

#[test]
fn the_same_entry_typed_in_both_programs_is_one() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    both.ledger()
        .post(
            &user(),
            &entry("2026-12-15", "OP9", "628", "5121", "77.70", "scris aici"),
        )
        .unwrap();
    both.change_saga(
        "INSERT INTO REGISTRU (ID_NOTA, SUMA, EXPLICATIE, DATA, NDP, CONT_D, CONT_C, ID_CONT_D, ID_CONT_C, VALIDAT)
         VALUES (GEN_ID(GEN_DB, 1), 77.70, 'Scris in SAGA', DATE '2026-12-15', 'OP9', '628', '5121', '628', '5121', 'l'); COMMIT;",
    );
    let asked = both.sync(&[]);
    assert!(!asked.done, "{asked:?}");
    assert_eq!(asked.conflicts.len(), 1, "{asked:?}");
    assert!(both.sync(&[(&asked.conflicts[0].key, Keep::Saga)]).done);
    both.assert_equal();
    let count = trial(&both.ledger())
        .iter()
        .filter(|e| e.contains(" OP9 "))
        .count();
    assert_eq!(count, 1);
}

#[test]
fn a_storno_made_here_never_goes_with_the_invoice_that_saga_deleted() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let id = invoice(&mut both, "PLATIT");
    let storno = {
        let mut ledger = both.ledger();
        let partner = ledger.document(id).unwrap().header.partner;
        let head = header(Direction::In, "STORNO", partner, "2026-12-08");
        let storno = common::validated(&mut ledger, &head, &[common::line("-1", "30", "628")]);
        let amount = Money::ZERO - ledger.document(storno).unwrap().unpaid;
        ledger
            .settle_storno(
                &user(),
                storno,
                &[libreconta_core::treasury::Allocation {
                    document: id,
                    amount,
                }],
            )
            .unwrap();
        storno
    };
    both.change_saga(
        "UPDATE INTRARI SET VALIDAT = NULL WHERE NR_INTRARE = 'PLATIT';
         DELETE FROM INTR_DET WHERE ID_INTRARE = (SELECT ID_INTRARE FROM INTRARI WHERE NR_INTRARE = 'PLATIT');
         DELETE FROM REGISTRU WHERE NDP = 'PLATIT';
         DELETE FROM INTRARI WHERE NR_INTRARE = 'PLATIT'; COMMIT;",
    );
    let asked = both.sync(&[]);
    assert!(!asked.done, "{asked:?}");
    assert!(
        asked.conflicts[0].versions[0].here.contains("STORNO"),
        "{asked:?}"
    );
    let refused = both.sync(&[(&asked.conflicts[0].key, Keep::Saga)]);
    assert!(!refused.done);
    assert!(refused.blocked[0].contains("STORNO"), "{refused:?}");
    assert!(both.ledger().document(storno).is_ok());
}

#[test]
fn a_long_text_stays_whole_here_when_saga_changes_something_else() {
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let long = "o notă lungă despre această factură ".repeat(10);
    let id = {
        let mut ledger = both.ledger();
        let partner = common::supplier(&mut ledger);
        let head = libreconta_core::document::DocumentHeader {
            notes: long.trim().into(),
            ..header(Direction::In, "LUNG", partner, "2026-12-03")
        };
        common::validated(&mut ledger, &head, &[common::line("1", "100", "628")])
    };
    assert!(both.sync(&[]).done);
    both.change_saga(
        "UPDATE INTRARI SET SCADENT = DATE '2026-12-30' WHERE NR_INTRARE = 'LUNG'; COMMIT;",
    );
    assert!(both.sync(&[]).done);
    let ledger = both.ledger();
    let head = ledger.document(id).unwrap().header;
    assert_eq!(head.due, Some(day("2026-12-30")));
    assert_eq!(head.notes, long.trim());
}

#[test]
fn a_month_that_is_opened_here_is_open_in_saga() {
    use libreconta_core::closing::Step;
    let Some((mut both, Some(_))) = one(LinkMode::Write) else {
        return;
    };
    let month = both.ledger().current_month().unwrap().first_day();
    let steps = [
        Step::Result,
        Step::Tax,
        Step::Vat,
        Step::Depreciation,
        Step::Discharge,
        Step::Stock,
    ];
    for step in steps {
        let _ = both.ledger().undo_step(&user(), step);
    }
    let done = both.sync(&[]);
    assert!(done.done, "{done:?}");
    let sql = format!(
        "SELECT 'M=' || (COALESCE(INCH_GEST, 0) + COALESCE(INCH_TVA, 0) + COALESCE(INCH_CV, 0)) || ';'
         FROM INCHIDERI WHERE AN_I = {} AND LUNA_I = {};",
        month.format("%Y"),
        month.format("%-m")
    );
    assert!(answers(&both, &sql).contains("M=0;"));
    both.assert_equal();
    let again = both.sync(&[]);
    assert_eq!(
        (again.to_saga_count, again.from_saga_count),
        (0, 0),
        "{again:?}"
    );
}
