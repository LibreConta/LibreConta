//! Takes over the sample company in `data/saga-sample.zip`: Firebird files of our own with
//! invented data, so a checkout without databases of SAGA C still tests the takeover.
//! `data/saga-sample/README.md` says how they are made. The numbers here are worked out by hand
//! from `company.sql`.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use libreconta_core::Error;
use libreconta_core::company::Companies;
use libreconta_core::document::{Direction, DocumentFilter};
use libreconta_core::firebird::Database;
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::partner::PartnerKind;
use libreconta_core::report::TrialBalanceOptions;
use libreconta_core::saga::{Report, archive};
use libreconta_core::stock::StockKind;

/// The kind of a page that holds records, in the first byte of the page.
const DATA_PAGE: u8 = 5;

fn admin() -> Actor {
    Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    }
}

fn unpacked() -> (tempfile::TempDir, PathBuf) {
    unpacked_from("saga-sample.zip")
}

/// The files of a zip, in a folder laid out as SAGA C keeps its own.
fn unpacked_from(zip: &str) -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let place = folder.path().join("SAGA C.3.0");
    fs::create_dir_all(place.join("0001")).unwrap();
    let zip = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(zip);
    let mut archive = zip::ZipArchive::new(File::open(zip).unwrap()).unwrap();
    for name in ["config.fdb", "0001/cont_baza.fdb"] {
        let mut entry = archive.by_name(name).unwrap();
        io::copy(&mut entry, &mut File::create(place.join(name)).unwrap()).unwrap();
    }
    (folder, place)
}

struct Taken {
    companies: Companies,
    report: Report,
    ledger: Ledger,
    place: PathBuf,
    _folders: [tempfile::TempDir; 2],
}

fn taken() -> Taken {
    taken_from("saga-sample.zip")
}

fn taken_from(zip: &str) -> Taken {
    let (saga, place) = unpacked_from(zip);
    let here = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(here.path()).unwrap();
    let found = companies.saga_companies(&place).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].code, "0001");
    assert_eq!(found[0].name, "EXEMPLU PRELUARE SRL");
    assert_eq!(found[0].tax_code, "RO990000005");
    assert_eq!((&found[0].here, &found[0].problem), (&None, &None));
    let before = fs::read(&found[0].file).unwrap();
    let report = companies.take_from_saga(&admin(), &found[0], None).unwrap();
    assert!(before == fs::read(&found[0].file).unwrap(), "file changed");
    let ledger = companies.ledger(&report.code).unwrap();
    Taken {
        companies,
        report,
        ledger,
        place,
        _folders: [saga, here],
    }
}

#[test]
fn everything_comes_over_and_nothing_differs() {
    let taken = taken();
    let report = &taken.report;
    let none: &[String] = &[];
    assert_eq!(report.differs, none);
    assert_eq!(report.found, none);
    assert_eq!(report.notes, none);
    assert!(report.left.is_empty(), "{:?}", report.left);
    // What the screen says after "Balanța este egală cu cea din SAGA C".
    assert_eq!((report.accounts, report.months), (26, 2));
    assert_eq!(report.debit.to_string(), "40281.00");
    assert_eq!(report.credit.to_string(), "40281.00");
    assert_eq!((report.documents, report.stock, report.entries), (6, 3, 37));
    let counted: BTreeMap<&str, usize> = report
        .taken
        .iter()
        .map(|(what, rows)| (what.as_str(), *rows))
        .collect();
    let expected = BTreeMap::from([
        ("conturi", 30),
        ("solduri inițiale", 6),
        ("articole contabile", 37),
        ("luni închise", 1),
        ("furnizori", 2),
        ("clienți", 2),
        ("gestiuni", 2),
        ("articole", 2),
        ("documente", 6),
        ("linii de documente", 7),
        ("plăți legate de documente", 3),
        ("documente de stoc", 2),
        ("salariați", 1),
        ("state de salarii", 1),
        ("imobilizări", 1),
    ]);
    assert_eq!(counted, expected);
    assert_eq!(taken.ledger.verify().unwrap(), none);

    let company = taken.companies.get(&report.code).unwrap();
    assert_eq!(company.name, "EXEMPLU PRELUARE SRL");
    assert_eq!(company.tax_code, "990000005");
    assert_eq!(company.caen, "4729");
    assert_eq!(company.share_capital, "26900");
    assert_eq!(
        (company.county.as_str(), company.city.as_str()),
        ("CJ", "Cluj-Napoca")
    );
    let month = |text: &str| Some(text.parse().unwrap());
    assert_eq!(taken.ledger.start_month().unwrap(), month("2026-01"));
    assert_eq!(taken.ledger.closed_through().unwrap(), month("2026-01"));
    assert_eq!(
        taken.ledger.current_month().unwrap(),
        "2026-02".parse().unwrap()
    );
}

/// Account, turnover debit and credit, final balance debit and credit.
const JANUARY: &str = "
    1012            0       0       0   26900
    121          9505    2500    7005       0
    2131            0       0    6000       0
    2813            0     100       0     700
    371          1500     800    1200       0
    401          1815    2299       0     484
    401.00001    1815    1815       0       0
    401.00002       0     484       0     484
    4111         3025    1000    2025       0
    4111.00001   1815    1000     815       0
    4111.00002   1210       0    1210       0
    421          3320    8000       0    4680
    4315            0    2000       0    2000
    4316            0     800       0     800
    436             0     180       0     180
    4423            0     126       0     126
    4426          399     399       0       0
    4427          525     525       0       0
    444             0     520       0     520
    5121            0    2040   17960       0
    5311         1200       0    2200       0
    581           200     200       0       0
    607           800     800       0       0
    627            25      25       0       0
    628           400     400       0       0
    641          8000    8000       0       0
    6461          180     180       0       0
    6811          100     100       0       0
    704          1000    1000       0       0
    707          1500    1500       0       0
";

const FEBRUARY: &str = "
    1012            0       0       0   26900
    121             0       0    7005       0
    2131            0       0    6000       0
    2813            0       0       0     700
    371             0       0    1200       0
    401             0     242       0     726
    401.00001       0     242       0     242
    401.00002       0       0       0     484
    4111          605    1210    1420       0
    4111.00001    605       0    1420       0
    4111.00002      0    1210       0       0
    421          4680       0       0       0
    4315            0       0       0    2000
    4316            0       0       0     800
    436             0       0       0     180
    4423            0       0       0     126
    4426           42       0      42       0
    4427            0     105       0     105
    444             0       0       0     520
    5121         1210    4680   14490       0
    5311            0      50    2150       0
    581             0       0       0       0
    607             0       0       0       0
    627             0       0       0       0
    628           250       0     250       0
    641             0       0       0       0
    6461            0       0       0       0
    6811            0       0       0       0
    704             0     500       0     500
    707             0       0       0       0
";

#[test]
fn trial_balance_of_each_month() {
    let taken = taken();
    let options = TrialBalanceOptions {
        with_analytics: vec!["401".to_owned(), "4111".to_owned()],
        ..TrialBalanceOptions::default()
    };
    for (from, to, expected, turnover, balances) in [
        ("2026-01-01", "2026-01-31", JANUARY, "33494.00", "36390.00"),
        ("2026-02-01", "2026-02-28", FEBRUARY, "6787.00", "32557.00"),
    ] {
        let balance = taken
            .ledger
            .trial_balance(from.parse().unwrap(), to.parse().unwrap(), &options)
            .unwrap();
        let rows: Vec<String> = balance
            .rows
            .iter()
            .map(|row| {
                let (current, closing) = (row.columns.current, row.columns.closing);
                let sums = [current.debit, current.credit, closing.debit, closing.credit];
                format!("{} {}", row.account, sums.map(|m| m.to_string()).join(" "))
            })
            .collect();
        let expected: Vec<String> = expected
            .trim()
            .lines()
            .map(|line| {
                let mut fields = line.split_whitespace();
                let account = fields.next().unwrap();
                let sums: Vec<String> = fields.map(|lei| format!("{lei}.00")).collect();
                format!("{account} {}", sums.join(" "))
            })
            .collect();
        assert_eq!(rows, expected, "{from}");
        assert!(balance.balanced, "{from}");
        assert_eq!(balance.totals.current.debit.to_string(), turnover);
        assert_eq!(balance.totals.closing.debit.to_string(), balances);
    }
}

#[test]
fn partners_articles_documents_stock_and_payments() {
    let taken = taken();
    let ledger = &taken.ledger;

    let partners = |kind| -> Vec<String> {
        let mut found: Vec<String> = ledger
            .partners(kind)
            .unwrap()
            .into_iter()
            .map(|p| {
                let account = p.account.unwrap();
                format!("{}|{}|{}|{account}|{}", p.code, p.name, p.tax_code, p.city)
            })
            .collect();
        found.sort();
        found
    };
    // The letters are stored in the Windows set of Central Europe.
    assert_eq!(
        partners(PartnerKind::Supplier),
        [
            "00001|Prăjitoria Exemplu SRL|990000013|401.00001|Braşov",
            "00002|Servicii Înşiruite Exemplu SRL|990000021|401.00002|Iaşi",
        ]
    );
    assert_eq!(
        partners(PartnerKind::Customer),
        [
            "00001|Cafenea Exemplu SRL|990000030|4111.00001|Cluj-Napoca",
            "00002|Băcănia Ţinta Exemplu SRL|990000048|4111.00002|Timişoara",
        ]
    );

    let items = ledger.items().unwrap();
    let mut names: Vec<(&str, &str)> = items
        .iter()
        .map(|i| (i.code.as_str(), i.name.as_str()))
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            ("00000001", "Cafea boabe 1 kg"),
            ("00000002", "Filtre de hârtie, cutie")
        ]
    );
    let item_code = |id: i64| items.iter().find(|i| i.id == id).unwrap().code.clone();
    let warehouses = ledger.warehouses().unwrap();
    let mut places: Vec<(&str, &str)> = warehouses
        .iter()
        .map(|w| (w.code.as_str(), w.name.as_str()))
        .collect();
    places.sort_unstable();
    assert_eq!(places, [("0001", "Depozit central"), ("0002", "Magazin")]);
    let place_code = |id: i64| {
        let found = warehouses.iter().find(|w| w.id == id).unwrap();
        found.code.clone()
    };

    let mut documents = Vec::new();
    let mut lines = Vec::new();
    let mut payments = Vec::new();
    for direction in [Direction::In, Direction::Out] {
        for document in ledger
            .documents(direction, &DocumentFilter::default())
            .unwrap()
        {
            let number = document.header.number;
            assert!(document.validated, "{number}");
            documents.push(format!(
                "{number} {} {} {} {}",
                document.header.date, document.partner_code, document.total, document.unpaid
            ));
            for line in ledger.lines(document.id).unwrap() {
                let goods = line.item.map(|item| {
                    let place = place_code(line.warehouse.unwrap());
                    format!("{}@{place} x{}", item_code(item), line.quantity.units())
                });
                lines.push(format!(
                    "{number} {} {} {} {}",
                    goods.unwrap_or_else(|| line.name.clone()),
                    line.account,
                    line.value,
                    line.vat
                ));
            }
            for payment in ledger.payments(document.id).unwrap() {
                let account = payment.account.unwrap();
                payments.push(format!(
                    "{number} {} {} {account} {}",
                    payment.number, payment.date, payment.amount
                ));
            }
        }
    }
    assert_eq!(
        documents,
        [
            "F100 2026-01-08 00001 1815.00 0.00",
            "S22 2026-01-12 00002 484.00 484.00",
            "F200 2026-02-05 00001 242.00 242.00",
            "EX1 2026-01-20 00001 1815.00 815.00",
            "EX2 2026-01-25 00002 1210.00 0.00",
            "EX3 2026-02-16 00001 605.00 605.00",
        ]
    );
    assert_eq!(
        lines,
        [
            "F100 00000001@0001 x20000 371 1200.00 252.00",
            "F100 00000002@0001 x10000 371 300.00 63.00",
            "S22 Întreţinere aparat 628 400.00 84.00",
            "F200 Transport 628 200.00 42.00",
            "EX1 00000001@0001 x15000 707 1500.00 315.00",
            "EX2 Degustare de cafea 704 1000.00 210.00",
            "EX3 Instruire barista 704 500.00 105.00",
        ]
    );
    assert_eq!(
        payments,
        [
            "F100 OP2 2026-01-28 5121 1815.00",
            "EX1 CH2 2026-01-22 5311 1000.00",
            "EX2 OP3 2026-02-10 5121 1210.00",
        ]
    );

    let mut stock: Vec<String> = ledger
        .current_stock()
        .unwrap()
        .into_iter()
        .map(|level| {
            format!(
                "{}@{} x{} {}",
                item_code(level.item),
                place_code(level.warehouse),
                level.quantity.units(),
                level.value
            )
        })
        .collect();
    stock.sort();
    assert_eq!(
        stock,
        [
            "00000001@0001 x15000 900.00",
            "00000002@0001 x6000 180.00",
            "00000002@0002 x4000 120.00",
        ]
    );
}

#[test]
fn the_asset_and_the_payroll() {
    let taken = taken();
    let ledger = &taken.ledger;

    let assets = ledger.assets().unwrap();
    assert_eq!(assets.len(), 1);
    let asset = &assets[0];
    assert_eq!(asset.asset.number, "1");
    assert_eq!(asset.asset.name, "Râşniţă profesională de cafea");
    assert_eq!(asset.asset.value.to_string(), "6000.00");
    assert_eq!(asset.asset.months, 60);
    assert_eq!(asset.asset.remaining.unwrap().to_string(), "5300.00");
    assert_eq!(asset.asset.remaining_months, Some(53));
    assert_eq!(asset.recorded.to_string(), "700.00");
    assert_eq!(asset.monthly.to_string(), "100.00");

    let employees = ledger.employees().unwrap();
    assert_eq!(employees.len(), 1);
    let employee = &employees[0];
    assert_eq!(
        (employee.name.as_str(), employee.first_name.as_str()),
        ("Exemplu", "Angajat")
    );
    assert_eq!(employee.salary.to_string(), "8000.00");
    assert_eq!(employee.cnp, "");

    let payrolls = ledger.payrolls().unwrap();
    assert_eq!(payrolls.len(), 1);
    let payroll = &payrolls[0];
    assert_eq!(payroll.month, "2026-01".parse().unwrap());
    assert_eq!(payroll.payment_date, "2026-02-10".parse().unwrap());
    assert!(payroll.validated);
    assert_eq!(payroll.hours, 144);
    let sums = [
        payroll.gross,
        payroll.cas,
        payroll.cass,
        payroll.tax,
        payroll.cam,
    ];
    assert_eq!(
        sums.map(|m| m.to_string()),
        ["8000.00", "2000.00", "800.00", "520.00", "180.00"]
    );
    let lines = ledger.payroll_lines(payroll.id).unwrap();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].figures.hours, 144);
    assert_eq!(lines[0].figures.rest.to_string(), "4680.00");
}

#[test]
fn a_second_takeover_asks_first() {
    let mut taken = taken();
    let companies = &mut taken.companies;
    let found = companies.saga_companies(&taken.place).unwrap();
    assert_eq!(found[0].here.as_deref(), Some("0001"));
    assert!(found[0].taken.is_some());

    let careful = Actor {
        confirmed: false,
        ..admin()
    };
    for (instead, question) in [
        (None, "există deja (0001)"),
        (Some("0001"), "vor fi înlocuite"),
    ] {
        let said = companies.take_from_saga(&careful, &found[0], instead);
        match said {
            Err(Error::Confirm(asked)) => assert!(asked.contains(question), "{asked}"),
            other => panic!("not asked: {:?}", other.map(|r| r.code)),
        }
    }
    let clerk = Actor {
        admin: false,
        ..admin()
    };
    let refused = companies.take_from_saga(&clerk, &found[0], None);
    assert!(matches!(refused, Err(Error::AdminOnly)));
    assert_eq!(companies.list().unwrap().len(), 1);

    let second = companies.take_from_saga(&admin(), &found[0], None).unwrap();
    assert_eq!(second.code, "0002");
    assert_eq!(second.debit, taken.report.debit);
    assert_eq!(companies.list().unwrap().len(), 2);
}

/// The list of the companies is a file of its own. Without it the name is not known, but the
/// books name their fiscal code, so the company that is here already is found.
#[test]
fn without_the_list_of_the_companies_only_the_name_is_missing() {
    let taken = taken();
    let kept = taken.companies.takeover_report("0001").unwrap().unwrap();
    assert_eq!(kept["code"], "0001");
    assert_eq!(kept["accounts"], taken.report.accounts);
    assert!(taken.companies.takeover_report("0002").unwrap().is_none());

    let list = taken.place.join("config.fdb");
    let whole = fs::read(&list).unwrap();
    for cut in [None, Some(whole.len() / 3)] {
        match cut {
            Some(cut) => fs::write(&list, &whole[..cut]).unwrap(),
            None => fs::remove_file(&list).unwrap(),
        }
        let found = &taken.companies.saga_companies(&taken.place).unwrap()[0];
        assert!(found.nameless && found.name.is_empty() && found.problem.is_none());
        assert_eq!(found.here.as_deref(), Some("0001"));
    }
}

/// The head of the closing of expenses, 9505.00, is made 9505.01 in the file itself, so that
/// its lines no longer make it up.
#[test]
fn one_ban_more_is_refused_and_leaves_nothing() {
    let (_saga, place) = unpacked();
    let file = place.join("0001/cont_baza.fdb");
    let mut bytes = fs::read(&file).unwrap();
    let journal = Database::open(&file).unwrap().table("REGISTRU").unwrap().id;
    let page = usize::from(u16::from_le_bytes([bytes[16], bytes[17]]));
    // The low bytes of 950500 bani; the zeros above them are packed away.
    let amount = &950_500_i64.to_le_bytes()[..3];
    let places: Vec<usize> = bytes
        .chunks_exact(page)
        .enumerate()
        .filter(|(_, own)| own[0] == DATA_PAGE && u16::from_le_bytes([own[20], own[21]]) == journal)
        .flat_map(|(number, own)| {
            let found = own.windows(3).enumerate().filter(|(_, w)| *w == amount);
            found.map(move |(at, _)| number * page + at)
        })
        .collect();
    assert_eq!(
        places.len(),
        1,
        "the amount is not in one place: {places:?}"
    );
    bytes[places[0]] += 1;
    fs::write(&file, &bytes).unwrap();

    let here = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(here.path()).unwrap();
    let found = companies.saga_companies(&place).unwrap();
    assert_eq!(found[0].problem, None);
    let said = companies.take_from_saga(&admin(), &found[0], None);
    assert_eq!(
        said.map(|r| r.code).unwrap_err().to_string(),
        "Preluarea s-a oprit: rulajele nu sunt egale cu cele din SAGA C\n\
         Contul 121 în 01.2026: în SAGA C debit 9505.01 credit 2500.00, \
         aici debit 9505.00 credit 2500.00\n\
         Nu s-a preluat nimic."
    );
    assert!(companies.list().unwrap().is_empty());
    let left: Vec<PathBuf> = fs::read_dir(here.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// `lots.sql`: the old program shared a sale among two lots, and that is what it cost.
#[test]
fn the_lots_that_a_sale_took_from_come_over() {
    let taken = taken_from("saga-lots.zip");
    let none: &[String] = &[];
    assert_eq!(taken.report.differs, none);
    assert_eq!(taken.report.notes, none);
    let ledger = &taken.ledger;
    let day = |text: &str| text.parse().unwrap();
    let filter = libreconta_core::stock_report::StockFilter {
        from: day("2026-01-01"),
        to: day("2026-01-31"),
        by_lot: true,
        ..Default::default()
    };
    let lots: Vec<String> = ledger
        .stock_report(&filter)
        .unwrap()
        .iter()
        .filter(|r| r.code == "00000001")
        .map(|r| format!("{} {} {} {}", r.lot, r.issued, r.left, r.left_value))
        .collect();
    assert_eq!(
        lots,
        ["NOU 12.000 8.000 480.00", "VECHI 3.000 7.000 350.00"]
    );
    let markups = ledger.sale_markups().unwrap();
    let total: Vec<String> = markups
        .documents
        .values()
        .map(ToString::to_string)
        .collect();
    // 1500 less 3 x 50 and 12 x 60.
    assert_eq!(total, ["630.00"]);

    // What the old program knows of a lot and the number of the article on the scales.
    let item = &ledger.items().unwrap()[0];
    assert_eq!(item.plu, 17);
    let lots = ledger.lots(item.id).unwrap();
    let old = lots.iter().find(|l| l.code == "VECHI").unwrap();
    assert_eq!(
        (
            old.expiry,
            old.details.made,
            old.details.alert_days,
            old.details.notes.as_str()
        ),
        (
            Some(day("2026-06-30")),
            Some(day("2025-06-30")),
            30,
            "Prăjire medie"
        )
    );
}

/// `orders.sql`: two production orders with their notes, wherever the old program kept them,
/// serial numbers with explanations, and inventory numbers that are text.
#[test]
fn production_orders_serial_numbers_and_inventory_numbers_come_over() {
    let taken = taken_from("saga-orders.zip");
    let ledger = &taken.ledger;
    let differs = &taken.report.differs;
    assert_eq!(
        differs,
        &["Imobilizarea Vitrină frigorifică: nr. inv. 15 lipsește sau este al alteia; a primit 16"]
    );
    let day = |text: &str| text.parse().unwrap();
    let orders = ledger
        .production_orders(day("2026-01-01"), day("2026-12-31"))
        .unwrap();
    let shown: Vec<String> = orders
        .iter()
        .map(|o| {
            format!(
                "{} {} {} {} {} | {} {} {} | {}",
                o.order.number,
                o.order.date,
                o.order.quantity,
                o.order.price,
                o.value,
                o.handed,
                o.handed_value,
                o.consumed,
                o.documents.len()
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            // The consumption of the note that is not validated yet counts all the same.
            "C-7 2026-02-01 100.000 2.0000 200.00 | 30.000 60.00 75.00 | 2",
            "C-8 2026-02-03 50.000 2.5000 125.00 | 0.000 0.00 0.00 | 1",
        ]
    );
    assert_eq!(orders[0].order.notes, "pentru târg");
    assert!(ledger.options().unwrap().variable_production);
    // An order that stood among the notes is not one of them; the note without an order is.
    let notes = ledger
        .stock_documents(StockKind::Production, day("2026-01-01"), day("2026-12-31"))
        .unwrap();
    let numbers: Vec<&str> = notes.iter().map(|n| n.header.number.as_str()).collect();
    assert_eq!(numbers, ["1", "2", "3", "4"]);
    let lost: Vec<&String> = taken
        .report
        .notes
        .iter()
        .filter(|n| n.contains("comenzi nu s-au găsit"))
        .collect();
    assert!(lost[0].contains("baza veche: 1."), "{lost:?}");
    let info = ledger.production_info(orders[0].documents[1]).unwrap();
    let days: Vec<(String, bool)> = info
        .days
        .values()
        .map(|(date, done)| (date.to_string(), *done))
        .collect();
    assert_eq!(
        (info.long, days),
        (true, vec![("2026-02-20".to_owned(), true)])
    );

    let made = ledger.product_serials(orders[0].documents[0]).unwrap();
    assert_eq!(
        (made[0].serial.as_str(), made[0].explanation.as_str()),
        ("PK-1", "ambalaj nou")
    );
    let uses: Vec<String> = ledger
        .find_serial("BG-9")
        .unwrap()
        .iter()
        .map(|u| format!("{} {} {}", u.operation, u.number, u.explanation))
        .collect();
    assert_eq!(
        uses,
        ["Intrare F100 sac desfăcut", "Ieșire EX1 sac desfăcut"]
    );
    assert!(
        taken
            .report
            .notes
            .iter()
            .any(|n| n.contains("nepreluate: 1"))
    );

    let numbers: Vec<String> = ledger
        .assets()
        .unwrap()
        .into_iter()
        .map(|a| format!("{} {}", a.asset.number, a.asset.name))
        .collect();
    assert_eq!(
        numbers,
        [
            "15 Cântar",
            "16 Vitrină frigorifică",
            "RM-26/A Râşniţă profesională de cafea"
        ]
    );
    assert_eq!(ledger.next_asset_number(&admin(), None).unwrap(), "17");
}

/// `payroll.sql`: what the old program keeps beside the pay itself.
#[test]
fn timesheets_types_of_pay_and_the_register_of_day_labourers_come_over() {
    let taken = taken_from("saga-payroll.zip");
    let ledger = &taken.ledger;
    assert!(taken.report.left.is_empty(), "{:?}", taken.report.left);
    let unread = "1 zile din pontaje";
    assert!(
        taken.report.notes.iter().any(|n| n.starts_with(unread)),
        "{:?}",
        taken.report.notes
    );

    let monthly = "amortizare lunară";
    let differs = &taken.report.differs;
    assert!(
        differs
            .iter()
            .any(|d| d.starts_with("Imobilizarea 1 ") && d.contains(monthly)),
        "{differs:?}"
    );

    // An unchanged name stays that of this program.
    let settings = ledger.payroll_settings().unwrap();
    let kinds = settings.kinds.unwrap();
    assert_eq!(kinds.hours[0].name, "Ore suplimentare 1");
    assert_eq!(kinds.hours[1].name, "Ore de sâmbăta");
    assert!(kinds.hours[1].blocked && !kinds.hours[0].blocked);
    assert_eq!(settings.overtime_2.to_string(), "210.00");
    assert_eq!(settings.bases, Some([true, false, false]));
    assert_eq!(kinds.items[4].name, "Depășiri de plan");
    assert_eq!(kinds.items[4].percent.to_string(), "5.00");
    let own = ledger.hour_kinds().unwrap();
    let guard = own.iter().find(|k| k.name == "Gardă de noapte").unwrap();
    assert!(guard.at_night);
    let payroll = ledger.payrolls().unwrap()[0].id;
    let staff = ledger.employees().unwrap();
    let hours = ledger.line_hours(payroll, staff[0].id).unwrap();
    assert_eq!(
        (hours.len(), hours[0].kind, hours[0].hours),
        (1, guard.id, 4)
    );

    let bonuses = ledger.bonuses().unwrap();
    let seniority = bonuses.iter().find(|b| b.name == "Vechime").unwrap();
    let types = libreconta_core::bonus::bonus_types();
    let name = types
        .iter()
        .find(|(id, _)| *id == seniority.kind)
        .unwrap()
        .1;
    assert_eq!(name, "Spor de vechime in munca");
    let rules = ledger.bonus_rules().unwrap();
    let rule = rules.iter().find(|r| r.bonus == seniority.id).unwrap();
    assert_eq!((rule.on_worked, rule.on_salary), (true, false));

    let sheet = ledger.timesheet(payroll).unwrap();
    assert!(sheet.stored);
    let row = &sheet.rows[0].row;
    assert_eq!(row.days[3..9], ["", "5N", "", "", "8", "CO"]);
    assert_eq!((row.days.len(), row.overtime, row.night), (31, 3, 4));
    assert_eq!(
        (row.start_hour.as_str(), row.end_hour.as_str()),
        ("08:00", "")
    );
    assert!(row.typed);

    assert_eq!(staff[0].id_card, "XX 123456");
    assert_eq!(staff[0].id_card_by, "SPCLEP Exemplu");
    assert_eq!(staff[0].id_card_date, Some("2024-05-06".parse().unwrap()));

    let days = ledger.income_records().unwrap();
    assert_eq!(days[0].place, "Livada Exemplu");
    assert_eq!(days[0].hourly.unwrap().to_string(), "25.00");
    assert_eq!(days[0].note, "");

    let leave = &ledger.sick_leaves().unwrap()[0];
    assert_eq!(leave.initial, None);
    assert_eq!(
        (leave.initial_series.as_str(), leave.initial_number.as_str()),
        ("EX", "100")
    );
}

/// A backup as SAGA C makes it: a ZIP with the database of one company and nothing else.
fn backup(place: &Path, file: &Path) {
    let mut zip = zip::ZipWriter::new(File::create(file).unwrap());
    zip.start_file("CONT_BAZA.FDB", zip::write::SimpleFileOptions::default())
        .unwrap();
    io::copy(
        &mut File::open(place.join("0001/cont_baza.fdb")).unwrap(),
        &mut zip,
    )
    .unwrap();
    zip.finish().unwrap();
}

#[test]
fn a_backup_of_saga_c_comes_over_like_its_folder() {
    let live = taken();
    let folder = tempfile::tempdir().unwrap();
    let saved = folder.path().join("salv_bd/0001");
    fs::create_dir_all(&saved).unwrap();
    let new = saved.join("30-12-2026_11-38-49_CFB3.zip");
    backup(&live.place, &new);
    backup(&live.place, &saved.join("21-09-2020_1.ZIP"));
    fs::write(saved.join("altceva.zip"), "nu este o arhiva").unwrap();

    // The folder of the backups is a list by date, and what is no backup is not in it.
    let listed = archive::list(&folder.path().join("salv_bd"));
    let shown: Vec<_> = listed.iter().map(|a| (&*a.company, &*a.made)).collect();
    assert_eq!(
        shown,
        [("0001", "2026-12-30 11:38"), ("0001", "2020-09-21")]
    );

    let here = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(here.path()).unwrap();
    let whole = fs::read(&new).unwrap();
    let mut found = companies.saga_companies(&new).unwrap();
    assert_eq!(
        (found.len(), found[0].nameless),
        (1, true),
        "no name inside"
    );
    assert_eq!(found[0].tax_code, "990000005");
    found[0].name = "Numele scris de om SRL".to_owned();
    let report = companies.take_from_saga(&admin(), &found[0], None).unwrap();
    assert_eq!(report.differs, live.report.differs);
    assert_eq!(
        (report.accounts, report.months, report.debit),
        (live.report.accounts, live.report.months, live.report.debit)
    );
    assert!(whole == fs::read(&new).unwrap(), "the archive is only read");
    let left = || {
        let names = fs::read_dir(here.path()).unwrap().flatten();
        names
            .filter(|e| e.file_name().to_string_lossy().starts_with("arhiva-saga"))
            .count()
    };
    assert_eq!(left(), 0, "nothing unpacked stays behind");
    // The same archive finds its company again, with its name.
    let again = companies.saga_companies(&new).unwrap();
    assert_eq!(again[0].here.as_deref(), Some(&*report.code));
    assert!(again[0].taken.is_some());
    assert_eq!(again[0].name, "Numele scris de om SRL");

    // Restored over the company, it asks first and keeps what was there as an archive.
    let unsure = Actor {
        confirmed: false,
        ..admin()
    };
    assert!(
        companies
            .restore_from_saga(&unsure, &report.code, &new)
            .is_err()
    );
    let restored = companies
        .restore_from_saga(&admin(), &report.code, &new)
        .unwrap();
    assert_eq!((restored.code, restored.debit), (report.code, report.debit));
    assert_eq!(companies.list().unwrap().len(), 1);
}

#[test]
fn a_cut_backup_is_refused_and_leaves_nothing() {
    let live = taken();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("30-12-2026_11-38-49_CFB3.zip");
    backup(&live.place, &file);
    let mut bytes = fs::read(&file).unwrap();
    // A changed byte in the middle: the sum of the ZIP no longer fits.
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x55;
    fs::write(&file, &bytes).unwrap();
    let here = tempfile::tempdir().unwrap();
    let companies = Companies::open(here.path()).unwrap();
    assert!(companies.saga_companies(&file).is_err());
    fs::write(&file, &bytes[..bytes.len() / 2]).unwrap();
    assert!(companies.saga_companies(&file).is_err());
    let left = fs::read_dir(here.path()).unwrap().flatten();
    assert!(
        left.map(|e| e.file_name().to_string_lossy().into_owned())
            .all(|name| !name.starts_with("arhiva-saga"))
    );
}

/// SAGA WEB makes archives too. How its database is called in them is not known here.
#[test]
fn an_archive_is_known_by_its_one_database_whatever_its_name() {
    let (_saga, place) = unpacked();
    let folder = tempfile::tempdir().unwrap();
    let books = fs::read(place.join("0001/cont_baza.fdb")).unwrap();
    let make = |name: &str, files: &[(&str, &[u8])]| {
        let path = folder.path().join(name);
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        for (name, bytes) in files {
            let plain = zip::write::SimpleFileOptions::default();
            zip.start_file(*name, plain).unwrap();
            io::Write::write_all(&mut zip, bytes).unwrap();
        }
        zip.finish().unwrap();
        path
    };
    let here = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(here.path()).unwrap();
    let read_me: (&str, &[u8]) = ("citeste.txt", b"arhiva");
    for (name, files) in [
        ("web-1.zip", vec![("data/990000005.FDB", &*books), read_me]),
        (
            "web-2.zip",
            vec![("Cont_Baza.fdb", &*books), ("vechi.fdb", b"x")],
        ),
        (
            "web-3.zip",
            vec![("societate.fdb", &*books), ("CONFIG.FDB", b"x")],
        ),
    ] {
        let path = make(name, &files);
        assert!(archive::is_archive(&path), "{name}");
        let found = companies.saga_companies(&path).unwrap();
        assert_eq!(found[0].problem, None, "{name}");
        assert_eq!(found[0].tax_code, "990000005", "{name}");
    }
    let two: [(&str, &[u8]); 3] = [("a.fdb", &books), ("b.fdb", &books), read_me];
    for (name, files, said) in [
        ("doua.zip", &two[..], "a.fdb, b.fdb, citeste.txt"),
        ("fara.zip", &two[2..], "citeste.txt"),
    ] {
        let path = make(name, files);
        let error = companies.saga_companies(&path).unwrap_err().to_string();
        assert!(error.ends_with(said), "{error}");
    }
    let broken = folder.path().join("stricata.ZIP");
    fs::write(&broken, "PK nu este").unwrap();
    let error = companies.saga_companies(&broken).unwrap_err().to_string();
    assert!(error.contains("deteriorat"), "{error}");

    // The database itself, as it was downloaded.
    let own = folder.path().join("990000005 (1).fdb");
    fs::write(&own, &books).unwrap();
    let mut found = companies.saga_companies(&own).unwrap();
    assert_eq!((found.len(), &found[0].file), (1, &own));
    found[0].name = "Din SAGA WEB SRL".to_owned();
    let report = companies.take_from_saga(&admin(), &found[0], None).unwrap();
    assert!(report.accounts > 0 && books == fs::read(&own).unwrap());
}
