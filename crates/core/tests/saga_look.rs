//! Tools for a look at the link in SAGA itself: they write databases for it, show what the
//! program here makes of one, and take back what was worked there. Each needs its variable
//! and does nothing without it. The databases are not part of the program: without `SAGA_DB_DIR` there is nothing to try, and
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
use libreconta_core::company::Companies;
use libreconta_core::document::{Direction, DocumentFilter, NewLine};
use libreconta_core::ledger::{Ledger, NewEntry};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::saga::{Firebird, Keep, LinkMode, SagaSync};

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
        child.stdin.take().unwrap().write_all(script)?;
        let done = child.wait_with_output()?;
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
            .filter(|d| !d.starts_with("Imobilizarea"))
            .collect();
        if !differs.is_empty() {
            println!("DIFFERS {differs:?}");
        }
        companies.ledger(&report.code).unwrap()
    }

    fn assert_equal(&self) {
        let (here, there) = (self.ledger(), self.there());
        assert_eq!(trial(&here), trial(&there));
        for direction in [Direction::In, Direction::Out] {
            assert_eq!(documents(&here, direction), documents(&there, direction));
        }
        assert_eq!(stock(&here), stock(&there));
        assert_eq!(here.verify().unwrap(), there.verify().unwrap());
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

/// Work of every kind that goes over.
fn work(ledger: &mut Ledger) -> i64 {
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
                "2026-12-05",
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
        &header(Direction::In, "FN-77", supplier, "2026-12-03"),
        &[free.clone()],
    );
    ledger
        .pay(&user(), purchase, &payment("2026-12-06", "5121", "50"))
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
            &header(Direction::In, "FN-78", supplier, "2026-12-04"),
            std::slice::from_ref(&line),
        );
        let sale = common::validated(
            ledger,
            &header(Direction::Out, "", customer, "2026-12-10"),
            &[NewLine {
                quantity: "3".parse().unwrap(),
                price: "30".parse().unwrap(),
                ..line
            }],
        );
        ledger
            .pay(&user(), sale, &payment("2026-12-11", "5311", "20"))
            .unwrap();
    }
    purchase
}

fn show(ledger: &Ledger) {
    use libreconta_core::report::{Level, TrialBalanceOptions};
    let month = std::env::var("MONTH").unwrap_or("2026-12".into());
    let from = day(&format!("{month}-01"));
    let to = from + chrono::Months::new(1) - chrono::Days::new(1);
    println!("## balance {from} {to}");
    let options = TrialBalanceOptions {
        level: Level::Analytic,
        off_balance: true,
        ..Default::default()
    };
    let b = ledger.trial_balance(from, to, &options).unwrap();
    for r in &b.rows {
        let c = &r.columns;
        println!(
            "B|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            r.account,
            r.name,
            c.initial.debit,
            c.initial.credit,
            c.prior.debit,
            c.prior.credit,
            c.current.debit,
            c.current.credit,
            c.total.debit,
            c.total.credit,
            c.closing.debit,
            c.closing.credit
        );
    }
    println!("## entries");
    for e in ledger.entries(from, to).unwrap() {
        println!(
            "E|{}|{}|{}|{}|{}|{}|{}",
            e.date, e.document, e.debit, e.credit, e.amount, e.explanation, e.kind
        );
    }
    println!("## documents: number date partner total vat unpaid validated lines");
    for d in [Direction::In, Direction::Out] {
        for x in documents(ledger, d) {
            println!("{d:?}|{x}");
        }
        for x in ledger.documents(d, &DocumentFilter::default()).unwrap() {
            for p in ledger.payments(x.id).unwrap() {
                println!(
                    "P|{d:?}|{}|{}|{}|{:?}|{}|{}",
                    x.header.number, p.date, p.number, p.account, p.amount, p.explanation
                );
            }
        }
    }
    println!("## stock: article warehouse quantity value");
    for x in stock(ledger) {
        println!("S|{x}");
    }
    println!("## movements");
    let items = ledger.items().unwrap();
    for m in ledger.stock_book(None).unwrap().movements {
        let code = &items.iter().find(|i| i.id == m.item).unwrap().code;
        println!(
            "M|{}|{:?}|{}|{}|{}|{}|{}",
            m.date, m.source, m.number, code, m.warehouse, m.quantity, m.value.cost
        );
    }
    println!("## verify {:?}", ledger.verify().unwrap());
}

/// LOOK=FILE: what the program here makes of a database.
#[test]
fn look() {
    let Some(file) = std::env::var_os("LOOK") else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let saga = folder.path().join("saga").join("0001");
    std::fs::create_dir_all(&saga).unwrap();
    let copy = saga.join("cont_baza.fdb");
    std::fs::copy(file, &copy).unwrap();
    let mut companies = Companies::open(&folder.path().join("date")).unwrap();
    let mut found = companies.saga_companies(&copy).unwrap().remove(0);
    found.name = "Probă SRL".into();
    let r = companies.take_from_saga(&user(), &found, None).unwrap();
    println!(
        "differs {:?}\nfound {:?}\nnotes {:?}\nleft {:?}",
        r.differs,
        r.found,
        r.notes,
        r.left
            .iter()
            .map(|l| format!("{} {}", l.table, l.rows))
            .collect::<Vec<_>>()
    );
    show(&companies.ledger(&r.code).unwrap());
}

/// BACK=FILE ONLY=MOMENT: the books that wrote the file synchronize with what SAGA made of it.
#[test]
fn back() {
    let (Some(file), Some(tool)) = (std::env::var_os("BACK"), tool()) else {
        return;
    };
    let (name, database) = moments()
        .into_iter()
        .find(|m| Ok(&m.0) == std::env::var("ONLY").as_ref())
        .unwrap();
    println!("{name}");
    let mut both = linked(&database, LinkMode::Write, Some(&tool));
    both.sync(&[]);
    work(&mut both.ledger());
    if std::env::var_os("EXTRA").is_some() {
        more(&mut both.ledger());
    }
    assert!(both.sync(&[]).done);
    std::fs::copy(file, &both.file).unwrap();
    let done = both.sync(&[]);
    println!("SYNC {done:#?}");
    show(&both.ledger());
    both.assert_equal();
    println!("EQUAL");
    let again = both.sync(&[]);
    println!(
        "AGAIN to {} from {}",
        again.to_saga_count, again.from_saga_count
    );
}

/// A transfer, a consumption and a stocktaking, all from the first warehouse.
fn more(ledger: &mut Ledger) {
    use libreconta_core::decimal::Quantity;
    use libreconta_core::stock::StockKind;
    use libreconta_core::stock_doc::{NewStockLine, StockHeader};
    let places = ledger.warehouses().unwrap();
    let place = |code: &str| places.iter().find(|w| w.code == code).unwrap().id;
    let items = ledger.items().unwrap();
    let item = |code: &str| items.iter().find(|i| i.code == code).map(|i| i.id);
    let goods = item("00000001").unwrap();
    let used = item("00000002").unwrap_or(goods);
    let head = |kind, date: &str, target| StockHeader {
        kind,
        number: String::new(),
        date: day(date),
        warehouse: Some(place("0001")),
        target,
        item: None,
        quantity: Quantity::default(),
        price: Default::default(),
        notes: String::new(),
    };
    for (kind, date, target, moved, quantity) in [
        (
            StockKind::Transfer,
            "2026-12-16",
            Some(place("0002")),
            goods,
            "4",
        ),
        (StockKind::Consumption, "2026-12-17", None, used, "2"),
    ] {
        if kind == StockKind::Consumption && used == goods {
            continue; // value-1 has nothing that can be consumed.
        }
        let id = ledger
            .save_stock_document(&user(), None, &head(kind, date, target))
            .unwrap()
            .id;
        let line = NewStockLine {
            item: moved,
            quantity: quantity.parse().unwrap(),
            ..NewStockLine::default()
        };
        ledger.save_stock_line(&user(), id, None, &line).unwrap();
        ledger.validate_stock_document(&user(), id).unwrap();
    }
    let id = ledger
        .save_stock_document(&user(), None, &head(StockKind::Count, "2026-12-20", None))
        .unwrap()
        .id;
    for l in ledger.stock_document(id).unwrap().1 {
        println!("COUNT {} {} book {:?}", l.code, l.quantity, l.book);
        // Goods: 2 pieces more; the others: one less.
        let change = if l.item == goods { 2000 } else { -1000 };
        let line = NewStockLine {
            item: l.item,
            quantity: Quantity::from_units(l.quantity.units() + change),
            price: l.price,
            ..NewStockLine::default()
        };
        ledger
            .save_stock_line(&user(), id, Some(l.id), &line)
            .unwrap();
    }
    ledger.validate_stock_document(&user(), id).unwrap();
}

/// SAGA_KEEP=FOLDER: the databases with the extended work, one for each moment.
#[test]
fn keep() {
    let (Some(folder), Some(tool)) = (std::env::var_os("SAGA_KEEP"), tool()) else {
        return;
    };
    for (name, database) in moments() {
        let mut both = linked(&database, LinkMode::Write, Some(&tool));
        both.sync(&[]);
        work(&mut both.ledger());
        let extra = std::env::var_os("EXTRA").is_some();
        if extra {
            more(&mut both.ledger());
        }
        let done = both.sync(&[]);
        println!(
            "{name} {} {:?} {:?} {:?}",
            done.to_saga_count, done.notes, done.blocked, done.only_here
        );
        assert!(done.done);
        std::fs::copy(
            &both.file,
            Path::new(&folder).join(format!("{name}{}.fdb", if extra { "-x" } else { "" })),
        )
        .unwrap();
        both.assert_equal();
    }
}

/// UNDO=FILE ONLY=MOMENT SAGA_KEEP=FOLDER: after SAGA worked in the file, its own sale with goods is
/// changed here (one piece less), and goes over again.
#[test]
fn undo() {
    let (Some(file), Some(tool)) = (std::env::var_os("UNDO"), tool()) else {
        return;
    };
    let (name, database) = moments()
        .into_iter()
        .find(|m| Ok(&m.0) == std::env::var("ONLY").as_ref())
        .unwrap();
    let mut both = linked(&database, LinkMode::Write, Some(&tool));
    both.sync(&[]);
    work(&mut both.ledger());
    assert!(both.sync(&[]).done);
    std::fs::copy(file, &both.file).unwrap();
    assert!(both.sync(&[]).done);
    {
        let mut ledger = both.ledger();
        let all = ledger
            .documents(Direction::Out, &DocumentFilter::default())
            .unwrap();
        let sale = all
            .iter()
            .find(|d| d.header.date == day("2026-12-15"))
            .unwrap()
            .id;
        ledger.devalidate_document(&user(), sale, true).unwrap();
        let old = ledger.lines(sale).unwrap().remove(0);
        let line = NewLine {
            item_type: Some(
                ledger
                    .items()
                    .unwrap()
                    .iter()
                    .find(|i| Some(i.id) == old.item)
                    .unwrap()
                    .item_type
                    .clone(),
            ),
            warehouse: old.warehouse,
            item: old.item,
            quantity: "3".parse().unwrap(),
            price: old.price,
            ..NewLine::default()
        };
        ledger
            .save_line(&user(), sale, Some(old.id), &line)
            .unwrap();
        ledger.validate_documents(&user(), &[sale]).unwrap();
    }
    let done = both.sync(&[]);
    println!("SYNC {done:?}");
    std::fs::copy(
        &both.file,
        Path::new(&std::env::var_os("SAGA_KEEP").unwrap()).join(format!("{name}-undo.fdb")),
    )
    .unwrap();
    both.assert_equal();
    println!("EQUAL");
}

/// EMPTY=FILE ONLY=MOMENT SAGA_KEEP=FOLDER: the books with their work as an archive, on an empty
/// company that SAGA made.
#[test]
fn export() {
    let (Some(empty), Some(tool)) = (std::env::var_os("EMPTY"), tool()) else {
        return;
    };
    let (_, database) = moments()
        .into_iter()
        .find(|m| Ok(&m.0) == std::env::var("ONLY").as_ref())
        .unwrap();
    let mut both = linked(&database, LinkMode::Read, None);
    work(&mut both.ledger());
    let place = both.folder.path().join("gol").join("0002");
    std::fs::create_dir_all(&place).unwrap();
    let file = place.join("cont_baza.fdb");
    std::fs::copy(empty, &file).unwrap();
    let done = both
        .companies
        .export_to_saga(&user(), &both.code, &file, &tool)
        .unwrap_or_else(|e| panic!("{e}"));
    println!(
        "{} {} written {} only here {:?} notes {:?}",
        done.name,
        done.file.display(),
        done.written,
        done.only_here,
        done.notes
    );
    std::fs::copy(
        &done.file,
        Path::new(&std::env::var_os("SAGA_KEEP").unwrap()).join(&done.name),
    )
    .unwrap();
    show(&both.ledger());
}
