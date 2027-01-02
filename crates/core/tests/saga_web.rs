//! A company begins from SAGA WEB: its lists, its balance and its stock, over a stand-in that
//! answers as the public documentation of the service says, samples included. The balances are
//! also those that SAGA C itself exported (`data/reference-exports`), which has the same columns.
//! Nobody has tried this with the service itself.
#![allow(clippy::unwrap_used)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::path::Path;
use std::time::Duration;

use libreconta_core::Error;
use libreconta_core::Result;
use libreconta_core::account::{Account, Function, Sides};
use libreconta_core::catalog::{Group, GroupCategory, Item, Warehouse, WarehouseKind};
use libreconta_core::company::{Companies, Company};
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::ledger::{Actor, NewEntry, Opening};
use libreconta_core::money::Money;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::period::Month;
use libreconta_core::report::{Level, TrialBalanceOptions};
use libreconta_core::saga::{Answer, Ask, Wanted, Web, WebReading};

const CLIENTS: &str = "/Export/GetClienti";
const SUPPLIERS: &str = "/Export/GetFurnizori";
const ITEMS: &str = "/Export/GetArticole";
const GROUPS: &str = "/Export/GetGrupe";
const WAREHOUSES: &str = "/Export/GetGestiuni";
const BALANCE: &str = "/Situatii/GetBalanta";
const STOCK: &str = "/Situatii/GetSituatieStocuri";
const LISTS: [&str; 5] = [CLIENTS, SUPPLIERS, GROUPS, WAREHOUSES, ITEMS];

/// The stand-in. It knows one key, and answers each question with what it holds for it.
struct Service {
    answers: RefCell<BTreeMap<&'static str, (u16, Vec<u8>)>>,
    asked: RefCell<Vec<String>>,
    rested: RefCell<Vec<u64>>,
    steps: RefCell<Vec<String>>,
    key: RefCell<String>,
    /// A new key with every answer.
    changes: bool,
    /// How many questions about a period are too early, and for how long.
    early: RefCell<(usize, Option<u64>)>,
}

impl Service {
    /// With every list empty, which the service tells as an error.
    fn new() -> Service {
        let service = Service {
            answers: RefCell::default(),
            asked: RefCell::default(),
            rested: RefCell::default(),
            steps: RefCell::default(),
            key: RefCell::new("CHEIE-1".into()),
            changes: false,
            early: RefCell::default(),
        };
        for path in LISTS {
            let name = path.trim_start_matches("/Export/Get");
            // The comma is missing in the documentation too.
            let refusal = format!(
                "{{\n \"success\": false,\n \"error\": \"Nu exista nicio inregistrare in \
                 nomenclatorul {name}.\"\n \"data\": \"\"\n}}"
            );
            service.give(path, 400, refusal.as_bytes());
        }
        service
    }

    fn give(&self, path: &'static str, status: u16, body: &[u8]) {
        let answer = (status, body.to_vec());
        self.answers.borrow_mut().insert(path, answer);
    }

    /// A list, in a ZIP with one file, as the service sends it.
    fn list(&self, path: &'static str, root: &str, rows: &[&str]) {
        let rows: String = rows.iter().map(|r| format!("<Linie>{r}</Linie>")).collect();
        let xml = format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<{root}>{rows}</{root}>");
        self.give(path, 200, &zipped(&[(&format!("{root}.xml"), &xml)]));
    }

    fn paths(&self) -> Vec<String> {
        let asked = self.asked.borrow();
        let short = |path: &String| path.rsplit('/').next().unwrap().to_owned();
        asked.iter().map(short).collect()
    }
}

fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in files {
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(*name, options).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

impl Web for Service {
    fn ask(&self, ask: &Ask<'_>) -> Result<Answer> {
        self.asked.borrow_mut().push(ask.path.to_owned());
        assert_eq!(ask.tax_code, "12345674", "only digits");
        let mut answer = Answer {
            status: 401,
            body: format!("{{\"message\":\"Cheia {} este blocata\"}}", ask.key).into_bytes(),
            new_key: None,
            wait: None,
        };
        if *self.key.borrow() != ask.key {
            return Ok(answer);
        }
        if self.changes {
            let next = format!("CHEIE-{}", self.asked.borrow().len() + 1);
            *self.key.borrow_mut() = next.clone();
            answer.new_key = Some(next);
        }
        let period = ask.path.contains("dataStart");
        if period && self.early.borrow().0 > 0 {
            let mut early = self.early.borrow_mut();
            early.0 -= 1;
            (answer.status, answer.wait) = (429, early.1);
            return Ok(answer);
        }
        let path = ask.path.split('?').next().unwrap();
        let answers = self.answers.borrow();
        let (status, body) = answers.get(path).unwrap_or_else(|| panic!("{path}"));
        (answer.status, answer.body) = (*status, body.clone());
        Ok(answer)
    }

    fn step(&self, what: &str) {
        self.steps.borrow_mut().push(what.to_owned());
    }

    fn rest(&self, time: Duration) -> Result<()> {
        self.rested.borrow_mut().push(time.as_secs());
        Ok(())
    }
}

fn admin() -> Actor {
    Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: false,
    }
}

fn companies() -> (tempfile::TempDir, Companies) {
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let firm = Company {
        name: "Firma din SAGA WEB SRL".into(),
        tax_code: "RO12345674".into(),
        ..Company::default()
    };
    let sure = Actor {
        confirmed: true,
        ..admin()
    };
    assert_eq!(companies.create(&sure, &firm).unwrap().code, "0001");
    (folder, companies)
}

fn wanted(start: &str) -> Wanted {
    Wanted {
        start: start.parse().unwrap(),
        balances: true,
        stock: true,
    }
}

/// `account type initial total`: debit and credit of both, with the final balance worked out.
fn balance_row(row: &str) -> String {
    let cells: Vec<&str> = row.split_whitespace().collect();
    let [account, kind, di, ci, td, tc] = cells[..] else {
        panic!("{row}")
    };
    let number = |text: &str| text.parse::<f64>().unwrap();
    let net = number(td) - number(tc);
    let (fd, fc) = match kind {
        "A" => (net, 0.0),
        "P" => (0.0, -net),
        _ => (net.max(0.0), (-net).max(0.0)),
    };
    format!(
        "<LinieBalantaXML><CONT>{account}</CONT><DENUMIRE>NUME {account} &amp; CO</DENUMIRE>\
         <TIP>{kind}</TIP><DEB_INIT>{di}</DEB_INIT><CRED_INIT>{ci}</CRED_INIT><CRED_PREC>{ci}\
         </CRED_PREC><DEB_PREC>{di}</DEB_PREC><RULAJ_D>0</RULAJ_D><RULAJ_C>0</RULAJ_C><TOTAL_DEB>\
         {td}</TOTAL_DEB><TOTAL_CRED>{tc}</TOTAL_CRED><FIN_D>{fd}</FIN_D><FIN_C>{fc}</FIN_C>\
         </LinieBalantaXML>"
    )
}

fn balance(rows: &[&str]) -> String {
    let rows: String = rows.iter().map(|row| balance_row(row)).collect();
    format!("<Balanta>{rows}</Balanta>")
}

/// A row of the stock with the fields of the documentation that count here.
fn stock_row(
    place: &str,
    item: &str,
    group: &str,
    account: &str,
    left: &str,
    value: &str,
) -> String {
    format!(
        "<LinieSituatieXML><GESTIUNE>{place}</GESTIUNE><DEN_GEST>Magazie</DEN_GEST><DENUMIRE>Surub \
         M8</DENUMIRE><COD_ART>{item}</COD_ART><COD_BARE /><GRUPA>{group}</GRUPA><UM>BUC</UM>\
         <TIP>01</TIP><TVA>21</TVA><CONT>{account}</CONT><CANT_INIT>0</CANT_INIT><CANT_FIN>{left}\
         </CANT_FIN><PRET_MEDIU>40.6675</PRET_MEDIU><VALOARE>{value}</VALOARE></LinieSituatieXML>"
    )
}

/// The samples of the documentation, with a few rows of ours, and sums that add up.
fn documented() -> Service {
    let service = Service::new();
    service.list(
        CLIENTS,
        "Clienti",
        &[
            "<Cod>00001</Cod><Denumire>CLIENT EXEMPLU SRL</Denumire><Cod_fiscal>RO12345678</Cod_fiscal>\
             <Reg_com>J40/1234/2020</Reg_com><Tara>RO</Tara><Judet>B</Judet><Localitate>SECTOR1\
             </Localitate><Adresa>Str. Exemplu nr. 1</Adresa><Cont_banca /><Banca /><Tel /><Email />\
             <Discount>0.00</Discount><Informatii /><Guid_cod />",
            // The same fiscal code: another office, with an account of its own.
            "<Cod>00002</Cod><Denumire>CLIENT EXEMPLU SRL PUNCT CLUJ</Denumire><Cod_fiscal>RO12345678\
             </Cod_fiscal><Tara>RO</Tara><Judet>CJ</Judet><Discount>5.00</Discount>",
        ],
    );
    service.list(
        SUPPLIERS,
        "Furnizori",
        &[
            "<Cod>00001</Cod><Denumire>FURNIZOR EXEMPLU SRL</Denumire><Cod_fiscal>RO87654321\
           </Cod_fiscal><Tara>RO</Tara><Localitate>Cluj-Napoca</Localitate><Judet>CJ</Judet>\
           <Reg_com>J12/5678/2018</Reg_com><Adresa>Str. Exemplu nr. 2</Adresa><Cont_banca />",
        ],
    );
    service.list(
        ITEMS,
        "Articole",
        &[
            "<Cod>00001</Cod><Denumire>Surub M8</Denumire><Cod_NC /><Cod_CPV /><UM>BUC</UM><Tip>01\
             </Tip><TVA>21.00</TVA><Pret>2.50</Pret><Pret_TVA>3.03</Pret_TVA><Cod_bare /><Informatii />\
             <Guid_cod /><Greutate>0.010</Greutate><Greutate_B>0.012</Greutate_B>",
            "<Cod>00002</Cod><Denumire>Piulita M8</Denumire><UM>BUC</UM><Tip>01</Tip><TVA>21.00</TVA>\
             <Pret>1.23456789</Pret>",
            "<Cod>00003</Cod><Denumire>De alt tip</Denumire><UM>BUC</UM><Tip>77</Tip><TVA>21.00</TVA>",
            "<Cod>00004</Cod><Denumire>Fără stoc</Denumire><UM>BUC</UM><Tip>78</Tip><TVA>21.00</TVA>",
            "<Cod>00005</Cod><Denumire /><UM>BUC</UM><Tip>01</Tip>",
        ],
    );
    service.list(
        GROUPS,
        "Grupe",
        &[
            "<Cod>01.02</Cod><Denumire>Suruburi</Denumire>",
            "<Cod>01</Cod><Denumire>Materiale de constructii</Denumire>",
        ],
    );
    service.list(
        WAREHOUSES,
        "Gestiuni",
        &["<Cod>0001</Cod><Denumire>Magazie centrala</Denumire><Gestionar>Popescu Ion</Gestionar>"],
    );
    service.give(
        BALANCE,
        200,
        balance(&[
            "1012 P 0 200 0 400",
            "371 A 50 0 1550 0",
            "371.00001 A 50 0 1550 0",
            "401 P 0 50 100 1400",
            // Of the 1400, 150 were written on the account itself.
            "401.00001 P 0 50 100 1250",
            "4111 A 200 0 900 850",
            "4111.00001 A 120 0 820 800",
            "4111.00002 A 80 0 80 50",
            "461 B 0 0 30 30",
            "461.01 B 0 0 30 0",
            "461.02 B 0 0 0 30",
            "5121 A 0 0 1000 900",
            "5121.9 A 0 0 1000 900",
            "8035 B 7 0 7 0",
            "999 B 0 7 0 7",
            "5.1 X 0 0 0 0",
        ])
        .replace("<CONT>5.1<", "<CONT>5<")
        .as_bytes(),
    );
    let rows = [
        stock_row("0001", "00001", "01.02", "371.00001", "136", "1500.00"),
        // A figure with more decimals than are kept, and a second row of the same article.
        stock_row(
            "0001",
            "00002",
            "Suruburi",
            "371.00001",
            "10.1234",
            "49.999",
        ),
        stock_row("0001", "00002", "", "371.00001", "0", "0"),
        stock_row("0001", "00001", "", "371.00001", "-2", "-10"),
    ];
    let other = stock_row("0001", "00003", "", "381", "1", "0.01").replace(
        "<TIP>01</TIP>",
        "<TIP>77</TIP><DEN_TIP>Ambalaje speciale</DEN_TIP>",
    );
    let rows = rows.concat() + &other;
    service.give(
        STOCK,
        200,
        format!("<Situatie>{rows}</Situatie>").as_bytes(),
    );
    service
}

fn read(service: &Service, wanted: Wanted) -> WebReading {
    let mut reading = WebReading::new("12345674", wanted).unwrap();
    let (done, _) = reading.read(service, " Bearer CHEIE-1 ");
    done.unwrap();
    reading
}

#[test]
fn a_company_begins_from_its_lists_its_balance_and_its_stock() {
    let (_folder, companies) = companies();
    let service = documented();
    let may = wanted("2026-05");
    assert_eq!(
        companies.ready_for_web(&admin(), "0001", may).unwrap(),
        "12345674"
    );
    let reading = read(&service, may);
    assert_eq!(
        service.paths(),
        [
            "GetClienti",
            "GetFurnizori",
            "GetGrupe",
            "GetGestiuni",
            "GetArticole",
            "GetBalanta?dataStart=01.04.2026&dataEnd=30.04.2026&tipBalanta=1",
            "GetSituatieStocuri?dataStart=01.04.2026&dataEnd=30.04.2026",
        ]
    );
    assert_eq!(service.steps.borrow()[5], "balanța");

    // The look says all of it, and nothing is written.
    let look = companies.look_at_web(&admin(), "0001", &reading).unwrap();
    let books = companies.ledger("0001").unwrap();
    assert_eq!(books.start_month().unwrap(), None);
    assert!(books.partners(PartnerKind::Customer).unwrap().is_empty());
    assert!(look.archive.is_none() && companies.archives("0001").unwrap().is_empty());

    let lists: Vec<_> = look
        .lists
        .iter()
        .map(|l| (l.what, l.read, l.added, l.known, l.refused))
        .collect();
    let accounts = look.lists[0].known;
    assert_eq!(
        lists,
        [
            ("Conturi", 15, 15 - accounts, accounts, 0),
            ("Grupe de articole", 2, 2, 0, 0),
            ("Clienți", 2, 2, 0, 0),
            ("Furnizori", 1, 1, 0, 0),
            ("Gestiuni", 1, 1, 0, 0),
            ("Articole", 5, 4, 0, 1),
        ]
    );
    assert_eq!(
        look.refused,
        ["Articolul 00005: Câmpul „Denumire” este obligatoriu"]
    );
    // A warning of a typed partner is no question here.
    assert!(look.notes.iter().any(|n| n
        == "Clientul CLIENT EXEMPLU SRL: Cifra de control a codului fiscal RO12345678 nu este corectă."));
    let differs = |part: &str| look.differs.iter().any(|d| d.contains(part));
    assert!(differs(
        "„Ambalaje speciale”, cu conturile tipului „Ambalaje”"
    ));
    assert!(differs(
        "„Tipul 78 din SAGA WEB”, cu conturile tipului „Mărfuri”"
    ));
    assert!(
        look.differs
            .iter()
            .any(|d| d.contains("00001: cantitate -2.000"))
    );
    assert_eq!((look.accounts, look.stock), (15, 3));
    assert_eq!(look.stock_value.to_string(), "1550.01");
    assert_eq!(look.debit.to_string(), "1700.00");
    assert!(
        look.start.to_lowercase().starts_with("mai 2026"),
        "{}",
        look.start
    );

    let taken = companies.take_from_web(&admin(), "0001", &reading).unwrap();
    assert_eq!((&taken.lists, &taken.differs), (&look.lists, &look.differs));
    let archive = taken.archive.unwrap();
    assert!(
        archive.starts_with("inainte-de-preluarea-web-"),
        "{archive}"
    );
    assert_eq!(companies.archives("0001").unwrap().len(), 1);

    let books = companies.ledger("0001").unwrap();
    assert_eq!(books.start_month().unwrap(), Some(may.start));
    let customers = books.partners(PartnerKind::Customer).unwrap();
    assert_eq!(customers[0].name, "CLIENT EXEMPLU SRL");
    assert_eq!(customers[0].trade_register, "J40/1234/2020");
    assert_eq!(
        customers[1].account.as_ref().unwrap().as_str(),
        "4111.00002"
    );
    assert_eq!(customers[1].discount.to_string(), "5.00");
    let supplier = &books.partners(PartnerKind::Supplier).unwrap()[0];
    assert_eq!((&*supplier.county, &*supplier.city), ("CJ", "Cluj-Napoca"));

    let accounts = books.accounts().unwrap();
    let account = |symbol: &str| accounts.iter().find(|a| a.symbol.as_str() == symbol);
    // The name of the balance, not that of the partner or of the warehouse.
    assert_eq!(account("371.00001").unwrap().name, "NUME 371.00001 & CO");
    assert_eq!(account("5121.9").unwrap().name, "NUME 5121.9 & CO");

    let groups = books.groups(GroupCategory::Items).unwrap();
    assert_eq!(groups[1].name, "Suruburi");
    let items = books.items().unwrap();
    assert_eq!(items[0].group, Some(groups[1].id), "by the code");
    assert_eq!(items[1].group, Some(groups[1].id), "by the name");
    assert_eq!(items[1].price.unwrap().to_string(), "1.2346");
    let place = &books.warehouses().unwrap()[0];
    assert_eq!(
        (&*place.name, &*place.keeper),
        ("Magazie centrala", "Popescu Ion")
    );
    assert_eq!(place.analytic_371.as_ref().unwrap().as_str(), "371.00001");

    let opening: BTreeMap<String, Opening> = books
        .opening()
        .unwrap()
        .into_iter()
        .map(|o| (o.account.to_string(), o))
        .collect();
    let sums = |symbol: &str| {
        let o = &opening[symbol];
        let show = |s: Sides| format!("{} {}", s.debit, s.credit);
        (show(o.initial), show(o.prior))
    };
    assert_eq!(
        sums("401.00001"),
        ("0.00 50.00".into(), "100.00 1250.00".into())
    );
    assert_eq!(sums("401"), ("0.00 0.00".into(), "0.00 150.00".into()));
    assert_eq!(sums("461.02").1, "0.00 30.00");
    for silent in ["461", "371", "4111", "5121"] {
        assert!(
            !opening.contains_key(silent),
            "{silent} is the sum of its analytics"
        );
    }

    let stock = books.opening_stock().unwrap();
    assert!(stock.lines.iter().all(|l| l.validated));
    let lines: Vec<_> = stock
        .lines
        .iter()
        .map(|l| format!("{} {} {}", l.code, l.quantity, l.value))
        .collect();
    assert_eq!(
        lines,
        [
            "00001 136.000 1500.00",
            "00002 10.123 50.00",
            "00003 1.000 0.01"
        ]
    );
    let types = books.item_types().unwrap();
    let own = types.iter().find(|t| t.code == items[2].item_type).unwrap();
    assert_eq!(
        (&*own.name, own.account.as_ref().unwrap().as_str()),
        ("Ambalaje speciale", "381")
    );
    assert!(books.verify().unwrap().is_empty());
    let log = books.operation_log(5).unwrap();
    assert!(
        log.iter()
            .any(|l| l.action == "preluare din SAGA WEB" && l.detail == "30.04.2026")
    );

    // A second time the balance is there, so only the lists can be asked for again.
    let again = companies.take_from_web(&admin(), "0001", &reading);
    assert!(again.unwrap_err().to_string().contains("deja validată"));
    let lists = Wanted {
        balances: false,
        stock: false,
        ..may
    };
    let report = companies
        .take_from_web(&admin(), "0001", &read(&service, lists))
        .unwrap();
    let known: Vec<_> = report.lists.iter().map(|l| (l.added, l.known)).collect();
    assert_eq!(known, [(0, 2), (0, 2), (0, 1), (0, 1), (0, 4)]);
}

/// The rows of a balance that SAGA C exported, as the service gives them.
fn exported(text: &str) -> String {
    let mut out = String::from("<Balanta>");
    for row in text.lines().skip(1) {
        let cells: Vec<&str> = row.split('\t').collect();
        let name = cells[1].replace('&', "&amp;").replace('<', "&lt;");
        write!(
            out,
            "<LinieBalantaXML><CONT>{}</CONT><DENUMIRE>{name}</DENUMIRE><TIP>{}</TIP>",
            cells[0], cells[2]
        )
        .unwrap();
        for (at, field) in [
            "DEB_INIT",
            "CRED_INIT",
            "DEB_PREC",
            "CRED_PREC",
            "RULAJ_D",
            "RULAJ_C",
            "TOTAL_DEB",
            "TOTAL_CRED",
            "FIN_D",
            "FIN_C",
        ]
        .iter()
        .enumerate()
        {
            write!(out, "<{field}>{}</{field}>", cells[at + 3]).unwrap();
        }
        out.push_str("</LinieBalantaXML>");
    }
    out + "</Balanta>"
}

#[test]
fn every_balance_that_saga_c_exported_begins_a_company_with_the_same_sums() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/reference-exports");
    let mut tried = (0, 0);
    for file in std::fs::read_dir(folder).unwrap().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(file.path()).unwrap();
        let month: Month = name[name.len() - 11..name.len() - 4].parse().unwrap();
        let start = month.next();
        let service = Service::new();
        service.give(BALANCE, 200, exported(&text).as_bytes());
        let (_folder, companies) = companies();
        let only = Wanted {
            start,
            balances: true,
            stock: false,
        };
        // The service that the reading is checked against knows no future.
        let Ok(mut reading) = WebReading::new("12345674", only) else {
            continue;
        };
        reading.read(&service, "CHEIE-1").0.unwrap();
        let report = companies.take_from_web(&admin(), "0001", &reading);
        let report = report.unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(report.refused.is_empty(), "{name}");
        // The total that stands under their balance.
        let debit: i64 = text
            .lines()
            .skip(1)
            .map(|row| row.split('\t').collect::<Vec<_>>())
            .filter(|cells| !cells[0].contains('.') && !cells[0].starts_with(['8', '9']))
            .map(|cells| cells[11].parse::<Money>().unwrap().bani())
            .sum();
        assert_eq!(report.debit.bani(), debit, "{name}");

        // What is compared here is read from the books in another way than by the takeover.
        let books = companies.ledger("0001").unwrap();
        let options = TrialBalanceOptions {
            level: Level::Analytic,
            off_balance: true,
            ..TrialBalanceOptions::default()
        };
        let here = books
            .trial_balance(start.first_day(), start.last_day(), &options)
            .unwrap();
        assert!(here.balanced, "{name}");
        for row in text.lines().skip(1) {
            let cells: Vec<&str> = row.split('\t').collect();
            let found = here.rows.iter().find(|r| r.account == cells[0]);
            let shown = |s: Sides| [s.debit.to_string(), s.credit.to_string()];
            let Some(found) = found else {
                // What came and went before the start leaves nothing to begin with.
                let begins = [&cells[3..5], &cells[9..13]].concat();
                let begins = if start.is_january() {
                    &begins[4..]
                } else {
                    &begins[..]
                };
                assert!(begins.iter().all(|c| *c == "0.00"), "{name} {row}");
                continue;
            };
            assert_eq!(shown(found.columns.opening), cells[11..13], "{name} {row}");
            if start.is_january() {
                assert_eq!(shown(found.columns.initial), cells[11..13], "{name} {row}");
            } else {
                assert_eq!(shown(found.columns.initial), cells[3..5], "{name} {row}");
                assert_eq!(shown(found.columns.prior), cells[9..11], "{name} {row}");
            }
            tried.1 += 1;
        }
        tried.0 += 1;
    }
    assert!(tried.0 >= 15 && tried.1 > 350, "{tried:?}");
}

#[test]
fn empty_lists_are_no_failure_and_a_company_may_have_nothing_but_a_balance() {
    let (_folder, companies) = companies();
    let service = Service::new();
    service.give(
        BALANCE,
        200,
        balance(&["1012 P 0 200 0 200", "5121 A 200 0 200 0"]).as_bytes(),
    );
    service.give(STOCK, 200, b"<Situatie></Situatie>");
    let reading = read(&service, wanted("2026-01"));
    let report = companies.take_from_web(&admin(), "0001", &reading).unwrap();
    assert_eq!((report.accounts, report.stock), (2, 0));
    assert!(
        report
            .notes
            .iter()
            .any(|n| n.contains("nu are stocuri la 31.12.2025"))
    );
    let books = companies.ledger("0001").unwrap();
    let opening = books.opening().unwrap();
    assert!(opening.iter().all(|o| o.initial == o.prior) && opening.len() == 2);
}

#[test]
fn the_service_says_when_to_ask_again_and_what_came_is_not_asked_twice() {
    let service = documented();
    *service.early.borrow_mut() = (1, Some(540));
    read(&service, wanted("2026-05"));
    assert_eq!(*service.rested.borrow(), [540]);

    // Three times too early ends it. What is here stays.
    let service = documented();
    *service.early.borrow_mut() = (4, None);
    let mut reading = WebReading::new("12345674", wanted("2026-05")).unwrap();
    let error = reading.read(&service, "CHEIE-1").0.unwrap_err().to_string();
    assert!(error.contains("peste zece minute"), "{error}");
    assert_eq!(*service.rested.borrow(), [60, 60]);
    assert_eq!(service.asked.borrow().len(), 5 + 3);
    service.asked.borrow_mut().clear();
    reading.read(&service, "CHEIE-1").0.unwrap();
    let asked = service.paths();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert!(asked.iter().all(|p| p.contains("dataStart")));
}

#[test]
fn a_new_key_is_used_at_once_and_given_back_also_after_a_failure() {
    let service = Service {
        changes: true,
        ..documented()
    };
    let mut reading = WebReading::new("12345674", wanted("2026-05")).unwrap();
    let (done, key) = reading.read(&service, "CHEIE-1");
    done.unwrap();
    assert_eq!(key.as_deref(), Some("CHEIE-8"));

    let service = Service {
        changes: true,
        ..documented()
    };
    service.give(ITEMS, 500, b"");
    let mut reading = WebReading::new("12345674", wanted("2026-05")).unwrap();
    let (done, key) = reading.read(&service, "CHEIE-1");
    assert!(done.unwrap_err().to_string().contains("(500)"));
    assert_eq!(key.as_deref(), Some("CHEIE-6"));
    // The one of before is refused, and the refusal does not repeat it.
    let (done, key) = reading.read(&service, "CHEIE-1");
    let error = done.unwrap_err().to_string();
    assert!(
        error.contains("nu a primit cheia (Cheia … este blocata)"),
        "{error}"
    );
    assert!(!error.contains("CHEIE-1") && key.is_none());

    // A service that repeats all the keys it was asked with.
    let service = Service {
        changes: true,
        ..documented()
    };
    service.give(CLIENTS, 200, b"<Clienti/>");
    service.give(
        SUPPLIERS,
        400,
        b"{\"error\":\"CHEIE-1 a fost CHEIE-2 si acum CHEIE-3\"}",
    );
    let (done, _) = WebReading::new("12345674", wanted("2026-05"))
        .unwrap()
        .read(&service, "CHEIE-1");
    let error = done.unwrap_err().to_string();
    assert!(error.ends_with("… a fost … si acum …"), "{error}");

    // And one that writes it in another way.
    let service = documented();
    *service.key.borrow_mut() = "ab+c/d==".into();
    service.give(
        CLIENTS,
        400,
        b"{\"error\":\"Cheia ab\\u002Bc\\/d== nu are drepturi\"}",
    );
    let (done, _) = WebReading::new("12345674", wanted("2026-05"))
        .unwrap()
        .read(&service, "ab+c/d==");
    let error = done.unwrap_err().to_string();
    assert!(error.ends_with("Cheia … nu are drepturi"), "{error}");

    for wrong in ["", "  ", "Bearer ", "două chei", "a\nb"] {
        let (done, _) = reading.read(&service, wrong);
        assert!(done.is_err(), "{wrong:?}");
    }
}

#[test]
fn a_balance_that_does_not_add_up_leaves_the_books_as_they_were() {
    let good = ["1012 P 0 200 0 200", "5121 A 200 0 200 0"];
    for (said, body) in [
        (
            "nu sunt egale: debit 250.00",
            balance(&["1012 P 0 200 0 200", "5121 A 250 0 250 0"]),
        ),
        (
            "5121 (total sume",
            balance(&good).replace("<FIN_D>200<", "<FIN_D>20<"),
        ),
        (
            "5121 (apare de două ori)",
            balance(&[good[0], good[1], "5121 A 0 0 0 0"]),
        ),
        (
            "12x (nu se poate citi)",
            balance(&good).replace("<CONT>1012<", "<CONT>12x<"),
        ),
        (
            "1012 (nu se poate citi)",
            balance(&good).replace("<CRED_INIT>200<", "<CRED_INIT>zece<"),
        ),
        ("nicio sumă", "<Balanta></Balanta>".into()),
    ] {
        let (_folder, companies) = companies();
        let service = documented();
        service.give(BALANCE, 200, body.as_bytes());
        let reading = read(&service, wanted("2026-05"));
        for taken in [
            companies.look_at_web(&admin(), "0001", &reading),
            companies.take_from_web(&admin(), "0001", &reading),
        ] {
            let error = taken.unwrap_err().to_string();
            assert!(error.contains(said), "{said}: {error}");
            assert!(error.ends_with("Nu s-a preluat nimic."), "{error}");
        }
        let books = companies.ledger("0001").unwrap();
        assert!(books.items().unwrap().is_empty() && books.opening().unwrap().is_empty());
        assert!(companies.archives("0001").unwrap().is_empty());
    }
}

#[test]
fn a_row_that_says_little_changes_no_account_and_one_without_sums_is_no_loss() {
    let (_folder, companies) = companies();
    let of = |companies: &Companies, symbol: &str| {
        let books = companies.ledger("0001").unwrap();
        books.account(&symbol.parse().unwrap()).unwrap().function
    };
    let before = of(&companies, "5121");
    let service = Service::new();
    let rows = balance(&[
        "1012 P 0 200 0 200",
        "5121 A 200 0 200 0",
        "4111 B 0 0 0 0",
        "4111.X-1 A 0 0 0 0",
        "6999.1 A 0 0 0 0",
    ]);
    let rows = rows.replace("<TIP>A</TIP><DEB_INIT>200<", "<TIP></TIP><DEB_INIT>200<");
    service.give(BALANCE, 200, rows.as_bytes());
    service.give(STOCK, 200, b"<Situatie/>");
    let reading = read(&service, wanted("2026-05"));
    let report = companies.take_from_web(&admin(), "0001", &reading).unwrap();
    assert_eq!(report.lists[0].read, 4);
    assert_eq!(of(&companies, "5121"), before);
    assert_eq!(of(&companies, "4111"), Function::Both, "as it is there");
    let books = companies.ledger("0001").unwrap();
    let made = books.account(&"6999".parse().unwrap()).unwrap();
    assert_eq!(
        made.name, "NUME 6999.1 & CO",
        "the account above is made too"
    );
}

#[test]
fn what_the_user_must_see_to_is_said_before_anything_is_written() {
    let (_folder, companies) = companies();
    let service = documented();
    service.give(
        BALANCE,
        200,
        balance(&[
            "1012 P 0 200 0 200",
            "371 A 200 0 1800 0",
            "378 P 0 0 0 100",
            "607 A 0 0 40 0",
            "707 P 0 0 0 1590",
            "5121.9 A 0 0 50 0",
        ])
        .as_bytes(),
    );
    let reading = read(&service, wanted("2026-05"));
    let look = companies.look_at_web(&admin(), "0001", &reading).unwrap();
    let said = |part: &str| look.differs.iter().any(|d| d.contains(part));
    assert!(said("607, 707") && said("378"), "{:?}", look.differs);
    // The stock stands on an analytic that this balance does not have, so nothing is compared.
    assert!(
        !look.notes.iter().any(|n| n.contains("371")),
        "{:?}",
        look.notes
    );

    // The warehouse was made here first, as the one of values that it is.
    let mut books = companies.ledger("0001").unwrap();
    let own = Warehouse {
        code: "0001".into(),
        name: "Magazin".into(),
        kind: WarehouseKind::GlobalValue,
        ..Warehouse::default()
    };
    books.save_warehouse(&admin(), None, &own).unwrap();
    let bank = Account {
        symbol: "5121.9".parse().unwrap(),
        name: "BANCA UNU".into(),
        function: Function::Asset,
        blocked: false,
        closing_account: None,
    };
    books.add_account(&admin(), &bank).unwrap();
    // Balances that were typed here are asked about.
    let typed = Opening {
        account: "5311".parse().unwrap(),
        initial: Sides::debit("5".parse().unwrap()),
        prior: Sides::debit("5".parse().unwrap()),
    };
    books.set_opening(&admin(), &typed).unwrap();
    drop(books);
    let look = companies.look_at_web(&admin(), "0001", &reading).unwrap();
    let said = |part: &str| look.differs.iter().any(|d| d.contains(part));
    assert!(said("este global-valorică"));
    assert!(said("Contul 5121.9 este aici „BANCA UNU”"));
    assert_eq!(look.stock, 0);
    let asked = companies.take_from_web(&admin(), "0001", &reading);
    assert!(matches!(asked, Err(Error::Confirm(question)) if question.contains("1 conturi")));
    let sure = Actor {
        confirmed: true,
        ..admin()
    };
    companies.take_from_web(&sure, "0001", &reading).unwrap();
    let books = companies.ledger("0001").unwrap();
    assert!(
        books
            .opening()
            .unwrap()
            .iter()
            .all(|o| o.account.as_str() != "5311")
    );
    assert_eq!(books.warehouses().unwrap()[0].name, "Magazin");
}

#[test]
fn what_cannot_be_taken_is_refused_before_the_service_is_asked() {
    let (_folder, companies) = companies();
    let may = wanted("2026-05");
    let user = Actor {
        admin: false,
        ..admin()
    };
    let refused = |companies: &Companies, actor: &Actor, wanted: Wanted| {
        let error = companies.ready_for_web(actor, "0001", wanted).unwrap_err();
        error.to_string()
    };
    assert!(refused(&companies, &user, may).contains("Admin"));
    let only_stock = Wanted {
        balances: false,
        ..may
    };
    assert!(refused(&companies, &admin(), only_stock).contains("numai odată cu soldurile"));
    assert!(
        WebReading::new("1", wanted("2999-01")).is_err(),
        "no future"
    );

    let mut books = companies.ledger("0001").unwrap();
    books
        .validate_opening(&admin(), "2026-03".parse().unwrap())
        .unwrap();
    assert!(refused(&companies, &admin(), may).contains("deja validată"));
    assert!(
        companies
            .ready_for_web(&admin(), "0001", only_stock)
            .is_ok()
    );
    let early = Wanted {
        start: "2026-02".parse().unwrap(),
        ..only_stock
    };
    assert!(refused(&companies, &admin(), early).contains("nu pot începe mai devreme"));

    // The stock alone, into books that work already.
    books
        .post(
            &admin(),
            &NewEntry {
                date: "2026-03-10".parse().unwrap(),
                document: "1".into(),
                debit: "5121".parse().unwrap(),
                credit: "1012".parse().unwrap(),
                amount: "200".parse().unwrap(),
                explanation: "Capital".into(),
                kind: String::new(),
            },
        )
        .unwrap();
    drop(books);
    let service = documented();
    let reading = read(&service, only_stock);
    assert!(!service.paths().iter().any(|p| p.contains("Balanta")));
    let report = companies.take_from_web(&admin(), "0001", &reading).unwrap();
    assert_eq!((report.accounts, report.stock), (0, 3));
    assert_eq!(
        companies
            .ledger("0001")
            .unwrap()
            .opening_stock()
            .unwrap()
            .lines
            .len(),
        3
    );
    assert!(refused(&companies, &admin(), only_stock).contains("deja stocuri inițiale"));
}

#[test]
fn a_hostile_or_strange_answer_is_refused_in_words() {
    let bomb = format!("<Clienti>{}</Clienti>", "<Linie></Linie>".repeat(100_001));
    let deep = "<a>".repeat(200_000);
    for (said, status, body) in [
        (
            "DOCTYPE",
            200,
            b"<!DOCTYPE a [<!ENTITY b \"c\">]><Clienti></Clienti>".to_vec(),
        ),
        (
            "entități",
            200,
            b"<Clienti><Linie><Cod>&b;</Cod></Linie></Clienti>".to_vec(),
        ),
        (
            "altceva: „furnizori”",
            200,
            b"<Furnizori></Furnizori>".to_vec(),
        ),
        ("altceva: „html”", 200, b"<html></html>".to_vec()),
        ("nu este corect format", 200, b"<Clienti><Linie>".to_vec()),
        ("nu este corect format", 200, deep.into_bytes()),
        ("nu este corect format", 200, Vec::new()),
        ("prea multe", 200, bomb.into_bytes()),
        ("deteriorată", 200, b"PK\x03\x04gunoi".to_vec()),
        (
            "deteriorată",
            200,
            zipped(&[("a.xml", "<Clienti/>"), ("b.xml", "<Clienti/>")]),
        ),
        (
            "Nu aveți voie",
            200,
            "{\"success\":false,\"message\":\"Nu aveți voie\"}".into(),
        ),
        ("fără un motiv", 400, b"{\"success\":false}".to_vec()),
        ("nu este corectă", 400, b"<html>x</html>".to_vec()),
        ("nu a primit cheia.", 403, Vec::new()),
        ("nu mai are această adresă", 404, Vec::new()),
        ("problemă tehnică (302)", 302, Vec::new()),
        ("problemă tehnică (503)", 503, b"<html>".to_vec()),
    ] {
        let service = documented();
        service.give(CLIENTS, status, &body);
        let mut reading = WebReading::new("12345674", wanted("2026-05")).unwrap();
        let error = reading.read(&service, "CHEIE-1").0.unwrap_err().to_string();
        assert!(error.contains(said), "{said}: {error}");
        assert_eq!(
            service.asked.borrow().len(),
            1,
            "nothing else is asked after it"
        );
    }
}

/// The others go on working while a large list is taken over. Who works in these very books stops
/// it, and keeps what was typed.
#[test]
fn work_in_the_books_meanwhile_stops_the_takeover_and_stays() {
    let (_folder, companies) = companies();
    let service = documented();
    let rows: Vec<String> = (1..=2500)
        .map(|n| format!("<Cod>{n:05}</Cod><Denumire>Articol {n}</Denumire><Tip>01</Tip>"))
        .collect();
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    service.list(ITEMS, "Articole", &rows);
    let reading = read(&service, wanted("2026-05"));
    let other = companies.beside().unwrap();
    let taking = std::thread::spawn(move || other.take_from_web(&admin(), "0001", &reading));
    let mut books = companies.ledger("0001").unwrap();
    // Typed again and again: nobody knows when the takeover makes its copy of the books.
    let (mut typed, mut meanwhile) = (0, 0);
    while !taking.is_finished() {
        let group = Group {
            code: format!("T{typed}"),
            name: format!("Scrisă între timp {typed}"),
            ..Group::default()
        };
        books
            .save_group(&admin(), GroupCategory::Items, None, &group)
            .unwrap();
        typed += 1;
        meanwhile += usize::from(!taking.is_finished());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(meanwhile > 1, "the books were free while it worked");
    let error = taking.join().unwrap().unwrap_err().to_string();
    assert!(error.contains("S-a lucrat în societate"), "{error}");
    assert_eq!(books.groups(GroupCategory::Items).unwrap().len(), typed);
    assert!(books.items().unwrap().is_empty() && books.start_month().unwrap().is_none());
    assert!(companies.archives("0001").unwrap().is_empty());
}

/// The balance, one article and its stock, with these fields of the article.
fn one_article(item: &str, stock: &str) -> Service {
    let service = Service::new();
    let rows = balance(&["1012 P 0 1500 0 1500", "371 A 1500 0 1500 0"]);
    service.give(BALANCE, 200, rows.as_bytes());
    service.list(ITEMS, "Articole", &[item]);
    let place = "<Cod>0001</Cod><Denumire>Magazie</Denumire>";
    service.list(WAREHOUSES, "Gestiuni", &[place]);
    service.give(
        STOCK,
        200,
        format!("<Situatie>{stock}</Situatie>").as_bytes(),
    );
    service
}

const ARTICLE: &str = "<Cod>00001</Cod><Denumire>Surub M8</Denumire><UM>BUC</UM><Tip>01</Tip>";

#[test]
fn the_stock_of_an_article_that_is_another_one_here_stays_there() {
    let (_folder, companies) = companies();
    let stock = stock_row("0001", "00001", "", "371", "600", "1500");
    let service = one_article(ARTICLE, &stock);
    let mut books = companies.ledger("0001").unwrap();
    let cement = Item {
        code: "00001".into(),
        name: "Ciment".into(),
        item_type: "01".into(),
        ..Item::default()
    };
    let cement = books.save_item(&admin(), None, &cement).unwrap();
    let place = Warehouse {
        code: "0001".into(),
        name: "Depozit vechi".into(),
        ..Warehouse::default()
    };
    books.save_warehouse(&admin(), None, &place).unwrap();
    drop(books);
    let reading = read(&service, wanted("2026-05"));
    let look = companies.look_at_web(&admin(), "0001", &reading).unwrap();
    assert_eq!((look.stock, look.stock_left), (0, 1));
    let said = |part: &str| look.differs.iter().any(|d| d.contains(part));
    assert!(said("este aici „Ciment”, iar în SAGA WEB „Surub M8”"));
    assert!(said("codul este aici al altui articol"));
    assert!(!look.notes.iter().any(|n| n.contains("nu are stocuri")));

    // With the name put right here, the same reading brings the stock.
    let mut books = companies.ledger("0001").unwrap();
    let right = Item {
        name: "Șurub M8".into(),
        ..cement.clone()
    };
    books.save_item(&admin(), Some(cement.id), &right).unwrap();
    drop(books);
    let taken = companies.take_from_web(&admin(), "0001", &reading).unwrap();
    assert_eq!((taken.stock, taken.stock_left), (1, 0));
    assert!(
        taken
            .differs
            .iter()
            .any(|d| d.contains("Gestiunea 0001 este aici „Depozit vechi”"))
    );
}

#[test]
fn stock_that_comes_on_top_of_earlier_stock_is_told() {
    let (_folder, companies) = companies();
    let stock = stock_row("0001", "00001", "", "371", "600", "1500");
    let service = one_article(ARTICLE, &stock);
    let lists = Wanted {
        balances: true,
        stock: false,
        ..wanted("2026-01")
    };
    companies
        .take_from_web(&admin(), "0001", &read(&service, lists))
        .unwrap();
    // Something came in by hand in February.
    let mut books = companies.ledger("0001").unwrap();
    let sure = Actor {
        confirmed: true,
        ..admin()
    };
    let place = books.warehouses().unwrap()[0].id;
    let item = books.items().unwrap()[0].id;
    let supplier = Partner {
        name: "Furnizor".into(),
        ..Partner::default()
    };
    let supplier = books
        .save_partner(&sure, PartnerKind::Supplier, None, &supplier)
        .unwrap();
    let header = DocumentHeader {
        direction: Direction::In,
        number: "F1".into(),
        partner: supplier.id,
        date: "2026-02-10".parse().unwrap(),
        kind: String::new(),
        cash_vat: false,
        due: None,
        spv_id: String::new(),
        document_date: None,
        notes: String::new(),
        agent: None,
    };
    let document = books.save_document(&sure, None, &header).unwrap().id;
    let line = NewLine {
        item_type: Some("01".into()),
        item: Some(item),
        warehouse: Some(place),
        name: "Surub M8".into(),
        quantity: "5".parse().unwrap(),
        price: "2".parse().unwrap(),
        rate: Some("21".parse().unwrap()),
        ..NewLine::default()
    };
    books.save_line(&sure, document, None, &line).unwrap();
    books.validate_documents(&sure, &[document]).unwrap();
    drop(books);

    let only_stock = Wanted {
        balances: false,
        ..wanted("2026-03")
    };
    let reading = read(&service, only_stock);
    let look = companies.look_at_web(&admin(), "0001", &reading).unwrap();
    let told = look
        .differs
        .iter()
        .find(|d| d.contains("mișcări de stoc înainte"));
    assert!(
        told.is_some_and(|d| d.contains("Surub M8") && !d.contains("Continuați")),
        "{:?}",
        look.differs
    );
    assert!(look.stock == 1 && look.stock_on_top);
}

#[test]
fn a_type_that_was_made_once_is_found_again_by_its_name() {
    let (_folder, companies) = companies();
    let of = |code: &str, tip: &str| {
        format!("<Cod>{code}</Cod><Denumire>A{code}</Denumire><UM>BUC</UM><Tip>{tip}</Tip>")
    };
    let typed = |code: &str, tip: &str, name: &str| {
        stock_row("0001", code, "", "381", "1", "5").replace(
            "<TIP>01</TIP>",
            &format!("<TIP>{tip}</TIP><DEN_TIP>{name}</DEN_TIP>"),
        )
    };
    let service = one_article(ARTICLE, "");
    let items = [of("1", "21"), of("2", "22"), of("3", "23")];
    let give = |items: &[String], stock: &str| {
        let items: Vec<&str> = items.iter().map(String::as_str).collect();
        service.list(ITEMS, "Articole", &items);
        service.give(
            STOCK,
            200,
            format!("<Situatie>{stock}</Situatie>").as_bytes(),
        );
    };
    let stock = typed("1", "21", "Cutii") + &typed("2", "22", "Saci");
    give(&items, &stock);
    let reading = read(&service, wanted("2026-05"));
    companies.take_from_web(&admin(), "0001", &reading).unwrap();
    let types = || {
        let books = companies.ledger("0001").unwrap();
        let types = books.item_types().unwrap();
        let names: Vec<(String, String)> = types.into_iter().map(|t| (t.code, t.name)).collect();
        let items = books.items().unwrap();
        let of = |item: &Item| {
            names
                .iter()
                .find(|t| t.0 == item.item_type)
                .unwrap()
                .1
                .clone()
        };
        let of: Vec<String> = items.iter().map(of).collect();
        (names.len(), of)
    };
    let (count, names) = types();
    assert_eq!(names, ["Cutii", "Saci", "Tipul 23 din SAGA WEB"]);

    // Here they have the codes 20, 21 and 22: their type 21 is not the one with that code here.
    let more = [of("4", "21"), of("5", "22"), of("6", "23")];
    give(&[&items[..], &more[..]].concat(), &stock);
    let mut reading = WebReading::new("12345674", wanted("2026-05")).unwrap();
    reading.read(&service, "CHEIE-1").0.unwrap();
    let mut books = companies.ledger("0001").unwrap();
    let sure = Actor {
        confirmed: true,
        ..admin()
    };
    books.devalidate_opening_stock(&sure).unwrap();
    for line in books.opening_stock().unwrap().lines {
        books.delete_opening_line(&sure, line.id).unwrap();
    }
    books.reopen_opening(&sure).unwrap();
    drop(books);
    companies.take_from_web(&sure, "0001", &reading).unwrap();
    let (again, names) = types();
    assert_eq!(again, count, "no type is made twice");
    assert_eq!(names[3..], ["Cutii", "Saci", "Tipul 23 din SAGA WEB"]);
}

#[test]
fn a_field_that_is_empty_is_zero_and_one_that_is_missing_is_not() {
    // Only the price with VAT is there.
    let item = format!("{ARTICLE}<TVA>21.00</TVA><Pret /><Pret_TVA>3.03</Pret_TVA>");
    let (_folder, companies) = companies();
    let reading = read(&one_article(&item, ""), wanted("2026-05"));
    companies.take_from_web(&admin(), "0001", &reading).unwrap();
    let books = companies.ledger("0001").unwrap();
    assert_eq!(
        books.items().unwrap()[0]
            .price_with_vat
            .unwrap()
            .to_string(),
        "3.0300"
    );
    drop(books);

    let (_folder, companies) = self::companies();
    let service = one_article(
        &item,
        "<L><GESTIUNE>0001</GESTIUNE><COD_ART>00001</COD_ART><VALOARE>5</VALOARE></L>",
    );
    let look = companies
        .look_at_web(&admin(), "0001", &read(&service, wanted("2026-05")))
        .unwrap();
    assert_eq!((look.stock, look.stock_left), (0, 1), "no CANT_FIN");
    let rows = balance(&["1012 P 0 1500 0 1500", "371 A 1500 0 1500 0"]);
    service.give(
        BALANCE,
        200,
        rows.replace("DEB_INIT", "DEBIT_INITIAL").as_bytes(),
    );
    let look = companies.look_at_web(&admin(), "0001", &read(&service, wanted("2026-05")));
    let error = look.unwrap_err().to_string();
    assert!(
        error.contains("1012 (nu se poate citi), 371 (nu se poate citi)"),
        "{error}"
    );
}
