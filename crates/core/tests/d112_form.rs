//! Declaration 112 in ANAF's own form: every amount of the official XML stands in its field, the
//! form computes the same figures from them, and no field is written that a form does not have.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::fiscal::{company, signed_books};
use common::forms::fields;
use common::payroll::{hire, popescu};
use common::{day, lei, user};
use libreconta_core::bonus::{Assignment, BonusRule};
use libreconta_core::company::Company;
use libreconta_core::declaration::Fields;
use libreconta_core::employee::{Bonus, Contract, Employee};
use libreconta_core::employee_setup::EmployeeSetup;
use libreconta_core::hr::WorkPoint;
use libreconta_core::ledger::Ledger;
use libreconta_core::other_income::IncomeRecord;
use libreconta_core::payroll::LineInput;
use libreconta_core::payroll_extra::Redirect;
use libreconta_core::period::Month;
use libreconta_core::sick::SickLeave;
use quick_xml::events::Event;

const LAYOUT: &str = include_str!("../data/forms/D112.xml");
const FORM_FIELDS: &str = include_str!("data/anaf-d112-fields.tsv");

/// Valid personal codes.
const CNP: [&str; 6] = [
    "1960101410019",
    "2900101410011",
    "2960101410010",
    "2850520120039",
    "1800101221144",
    "2850215221155",
];

/// Attributes of the official XML that no field of the form gets.
const NOT_IN_FORM: [(&str, &str, &str); 6] = [
    ("declaratieUnica", "xmlns", "the namespace of the file"),
    (
        "coAsigurati",
        "tip",
        "the form hides this block and writes it into no XML since 08.2025",
    ),
    ("coAsigurati", "cnp", "as `tip`"),
    ("coAsigurati", "nume", "as `tip`"),
    ("coAsigurati", "prenume", "as `tip`"),
    (
        "asiguratD",
        "D_9b",
        "the form of January to June 2026 has no such field",
    ),
];

/// Attributes that stand in more than one field, and in how many at most.
const COPIED: [(&str, &str, usize, &str); 4] = [
    (
        "asiguratE3",
        "E3_8",
        2,
        "the gross of a contract in section A or B, which the check of the form compares",
    ),
    (
        "asiguratE3",
        "E3_10",
        2,
        "the tickets, which the form leaves out of the ceiling of the tax-free amount",
    ),
    (
        "angajator",
        "adrSoc",
        2,
        "also the fiscal address, as the reference program",
    ),
    (
        "angajator",
        "datCAM",
        2,
        "the field of the first page and the one that the form copies it to",
    ),
];

struct Books {
    name: &'static str,
    ledger: Ledger,
    payroll: i64,
    month: Month,
}

impl Books {
    fn xml(&self) -> String {
        self.ledger
            .declaration_112_xml(&company(), self.payroll)
            .unwrap()
            .xml
    }

    fn data(&self) -> BTreeMap<String, String> {
        let filled = self.ledger.form_112(&company(), self.payroll).unwrap();
        fields(&filled.packet)
    }
}

fn books_from_2025() -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2025-01".parse().unwrap())
        .unwrap();
    let declarant = signed_books().declarant().unwrap();
    ledger.save_declarant(&user(), &declarant).unwrap();
    ledger
}

fn employee(name: &str, number: &str, salary: &str, cnp: &str) -> Employee {
    Employee {
        name: name.into(),
        cnp: cnp.into(),
        contract_number: number.into(),
        hired: Some(day("2024-01-08")),
        health_house: "CJ".into(),
        ..popescu(salary)
    }
}

fn other(name: &str, contract: Contract, number: &str, cnp: &str) -> Employee {
    Employee {
        contract,
        ..employee(name, number, "100", cnp)
    }
}

fn certificate(employee: i64, code: &str, from: &str, to: &str, place: u32) -> SickLeave {
    SickLeave {
        employee,
        series: "CCMAA".into(),
        number: from.replace('-', ""),
        granted: Some(day(from)),
        code: code.into(),
        diagnosis: "999".into(),
        place,
        from: Some(day(from)),
        to: Some(day(to)),
        base_days: Some(121),
        base_income: Some(lei("24300")),
        ..SickLeave::default()
    }
}

fn run(name: &'static str, mut ledger: Ledger, month: &str) -> Books {
    let month: Month = month.parse().unwrap();
    let payroll = ledger.create_payroll(&user(), month, None).unwrap().id;
    ledger.validate_payroll(&user(), payroll).unwrap();
    Books {
        name,
        ledger,
        payroll,
        month,
    }
}

/// A full-time employee at the minimum wage who redirects a part of the tax, and one of 4 hours
/// who is held to the minimum base.
fn two_persons() -> Books {
    let mut ledger = books_from_2025();
    let full = hire(&mut ledger, &employee("POPESCU", "1", "4050", CNP[0]));
    let part = Employee {
        daily_hours: 4,
        ..employee("IONESCU", "2", "2025", CNP[1])
    };
    hire(&mut ledger, &part);
    let redirect = Redirect {
        employee: full,
        name: "Asociația Exemplu".into(),
        tax_code: "1234567897".into(),
        iban: "RO49AAAA1B31007593840000".into(),
        percent: "3.5".parse().unwrap(),
        amount: lei("0"),
        from: day("2026-01-01"),
        to: day("2027-12-31"),
    };
    ledger.save_tax_redirect(&user(), &redirect).unwrap();
    run("two-persons", ledger, "2026-02")
}

/// Medical leave: one ill, one with a sick child, one of 4 hours who is ill, and one who works.
fn leave(name: &'static str, month: &str) -> Books {
    let mut ledger = books_from_2025();
    let ill = hire(&mut ledger, &employee("BOLNAV", "1", "5000", CNP[0]));
    let parent = hire(&mut ledger, &employee("PARINTE", "2", "6000", CNP[1]));
    let part = Employee {
        daily_hours: 4,
        ..employee("PARTIAL", "3", "2200", CNP[2])
    };
    let part = hire(&mut ledger, &part);
    hire(&mut ledger, &employee("SANATOS", "4", "4800", CNP[4]));
    let on = |d: u8| format!("{month}-{d:02}");
    let (from, to) = (on(8), on(19));
    let child = SickLeave {
        child_cnp: "5200101410012".into(),
        ..certificate(parent, "09", &from, &to, 1)
    };
    for leave in [
        certificate(ill, "01", &from, &to, 2),
        child,
        certificate(part, "01", &from, &to, 2),
    ] {
        ledger.save_sick_leave(&user(), None, &leave).unwrap();
    }
    run(name, ledger, month)
}

/// A certificate that goes on into the next month, one of a work accident, and one of a person
/// at the minimum wage.
fn continued() -> Books {
    let mut ledger = books_from_2025();
    let ill = hire(&mut ledger, &employee("BOLNAV", "1", "5000", CNP[0]));
    let hurt = hire(&mut ledger, &employee("ACCIDENT", "2", "5000", CNP[1]));
    let low = hire(&mut ledger, &employee("MINIM", "3", "4325", CNP[2]));
    let first = certificate(ill, "01", "2026-07-27", "2026-07-31", 1);
    let first = ledger.save_sick_leave(&user(), None, &first).unwrap().id;
    let july: Month = "2026-07".parse().unwrap();
    let id = ledger.create_payroll(&user(), july, None).unwrap().id;
    ledger.validate_payroll(&user(), id).unwrap();
    let next = SickLeave {
        initial: Some(first),
        ..certificate(ill, "01", "2026-08-03", "2026-08-14", 2)
    };
    let accident = SickLeave {
        percent: Some(80),
        payer: "FAAMBP".into(),
        ..certificate(hurt, "03", "2026-08-03", "2026-08-14", 2)
    };
    for leave in [
        next,
        accident,
        certificate(low, "01", "2026-08-10", "2026-08-14", 2),
    ] {
        ledger.save_sick_leave(&user(), None, &leave).unwrap();
    }
    run("continued", ledger, "2026-08")
}

/// A day labourer, copyright, lease and sports contracts, and an employee who is also an author.
fn other_incomes() -> Books {
    let mut ledger = books_from_2025();
    hire(&mut ledger, &employee("SALARIAT", "1", "5000", CNP[0]));
    let labourer = hire(
        &mut ledger,
        &other("ZILIER", Contract::DayLabourer, "2", CNP[1]),
    );
    let author = hire(
        &mut ledger,
        &other("AUTOR", Contract::Copyright, "3", CNP[2]),
    );
    let landlord = hire(&mut ledger, &other("ARENDA", Contract::Lease, "4", CNP[3]));
    let player = hire(
        &mut ledger,
        &other("SPORTIV", Contract::Sports, "5", CNP[4]),
    );
    let writer = hire(
        &mut ledger,
        &other("SALARIAT", Contract::Copyright, "6", CNP[0]),
    );
    for (employee, date, hours, gross, cas, cass) in [
        (labourer, "09", 8, "300", "0", "0"),
        (author, "15", 0, "10000", "6000", "6000"),
        (landlord, "15", 0, "3000", "0", "2400"),
        (player, "15", 0, "4000", "0", "0"),
        (writer, "20", 0, "2000", "0", "0"),
    ] {
        let record = IncomeRecord {
            employee,
            date: Some(day(&format!("2026-08-{date}"))),
            hours,
            gross: lei(gross),
            cas_base: lei(cas),
            cass_base: lei(cass),
            ..IncomeRecord::default()
        };
        ledger.save_income_record(&user(), None, &record).unwrap();
    }
    let month = "2026-08".parse().unwrap();
    let statement = ledger
        .create_income_payroll(&user(), month, None)
        .unwrap()
        .id;
    ledger.validate_income_payroll(&user(), statement).unwrap();
    run("other-incomes", ledger, "2026-08")
}

/// An exemption, a work point with its own tax code, a mobility clause, tickets, two contracts
/// of one person and a co-insured wife.
fn offices() -> Books {
    let mut ledger = books_from_2025();
    let office = WorkPoint {
        name: "PUNCT BRASOV".into(),
        tax_code: "98765454".into(),
        county: "BV".into(),
        city: "Brasov".into(),
        address: "Str. X 1".into(),
        ..WorkPoint::default()
    };
    ledger.save_work_point(&user(), None, &office).unwrap();
    let away = Employee {
        work_point: "PUNCT BRASOV".into(),
        ..employee("BRASOVEAN", "1", "7000", CNP[0])
    };
    let away = hire(&mut ledger, &away);
    let exempt = hire(&mut ledger, &employee("SCUTIT", "2", "5000", CNP[1]));
    let setup = EmployeeSetup {
        employee: exempt,
        exemption: "disability".into(),
        insured_type: Some(1),
        ..EmployeeSetup::default()
    };
    ledger.save_employee_setup(&user(), &setup).unwrap();
    mobility(&mut ledger, away);
    let first = Employee {
        daily_hours: 4,
        ..employee("DUBLU", "3", "3000", CNP[2])
    };
    let second = Employee {
        daily_hours: 2,
        main_job: false,
        ..employee("DUBLU", "4", "1500", CNP[2])
    };
    hire(&mut ledger, &first);
    hire(&mut ledger, &second);
    let typed: Fields = [(
        format!("coinsured:{exempt}"),
        format!("S;{};SCUTIT;MARIA", CNP[5]),
    )]
    .into();
    ledger
        .save_declaration_fields(&user(), "112", "", &typed)
        .unwrap();
    let month: Month = "2026-07".parse().unwrap();
    let payroll = ledger.create_payroll(&user(), month, None).unwrap().id;
    let vouchers = LineInput {
        vouchers: lei("600"),
        ..LineInput::default()
    };
    ledger
        .save_payroll_line(&user(), payroll, exempt, &vouchers)
        .unwrap();
    ledger.validate_payroll(&user(), payroll).unwrap();
    Books {
        name: "offices",
        ledger,
        payroll,
        month,
    }
}

fn mobility(ledger: &mut Ledger, employee: i64) {
    let bonus = Bonus {
        name: "Clauză de mobilitate".into(),
        percent: "10".parse().unwrap(),
        ..Bonus::default()
    };
    let bonus = ledger.save_bonus(&user(), None, &bonus).unwrap().id;
    let rule = BonusRule {
        bonus,
        mobility: true,
        ..BonusRule::default()
    };
    ledger.save_bonus_rule(&user(), &rule).unwrap();
    let assignment = Assignment {
        employee,
        bonus,
        ..Assignment::default()
    };
    ledger
        .assign_bonuses(&user(), employee, &[assignment])
        .unwrap();
}

fn all_books() -> Vec<Books> {
    vec![
        two_persons(),
        leave("leave-2025-09", "2025-09"),
        leave("leave-march", "2026-03"),
        leave("leave-may", "2026-05"),
        leave("leave-august", "2026-08"),
        continued(),
        other_incomes(),
        offices(),
    ]
}

/// Every element of an XML file with its attributes, in the order of the file.
fn elements(xml: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut found = Vec::new();
    loop {
        match reader.read_event().unwrap() {
            Event::Start(start) | Event::Empty(start) => {
                let attributes = start.attributes().map(|a| {
                    let a = a.unwrap();
                    (
                        String::from_utf8_lossy(a.key.as_ref().as_bytes()).into_owned(),
                        String::from_utf8_lossy(a.value.as_ref().as_bytes()).into_owned(),
                    )
                });
                let name = String::from_utf8_lossy(start.name().as_ref().as_bytes()).into_owned();
                found.push((name, attributes.collect()));
            }
            Event::Eof => return found,
            _ => {}
        }
    }
}

/// A place of the layout that gets a value.
struct Leaf {
    /// The way of the field, without the numbers of repeated groups.
    way: String,
    /// The first month of the forms that have it.
    from: String,
    /// The element and attribute whose value stands there, if it is one as it is.
    takes: Option<(String, String)>,
}

/// The map of the layout: which attribute goes to which field.
fn layout() -> Vec<Leaf> {
    struct Open {
        element: String,
        from: String,
        name: String,
        text: String,
        children: bool,
    }
    let mut reader = quick_xml::Reader::from_str(LAYOUT);
    let mut open: Vec<Open> = Vec::new();
    let mut found = Vec::new();
    loop {
        let event = reader.read_event().unwrap();
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(start) | Event::Empty(start) => {
                let mut said = BTreeMap::new();
                for a in start.attributes() {
                    let a = a.unwrap();
                    said.insert(
                        String::from_utf8_lossy(a.key.as_ref().as_bytes()).into_owned(),
                        String::from_utf8_lossy(a.value.as_ref().as_bytes()).into_owned(),
                    );
                }
                let holder = open.last_mut();
                let (mut element, mut from) = holder.map_or_else(
                    || ("declaratieUnica".to_owned(), String::new()),
                    |h| {
                        h.children = true;
                        (h.element.clone(), h.from.clone())
                    },
                );
                if let Some(each) = said.get("each") {
                    let way = each.split(' ').next().unwrap();
                    element = way.rsplit('/').next().unwrap().to_owned();
                }
                if let Some(own) = said.get("from") {
                    from = from.max(own.clone());
                }
                let name = String::from_utf8_lossy(start.name().as_ref().as_bytes()).into_owned();
                if !empty {
                    open.push(Open {
                        element,
                        from,
                        name,
                        text: String::new(),
                        children: false,
                    });
                }
            }
            Event::Text(text) => {
                if let Some(here) = open.last_mut() {
                    here.text
                        .push_str(String::from_utf8_lossy(text.as_ref().as_bytes()).trim());
                }
            }
            Event::End(_) => {
                let here = open.pop().unwrap();
                if here.children {
                    continue;
                }
                let way = open.iter().skip(1).map(|o| o.name.as_str());
                let way: Vec<&str> = way.chain([here.name.as_str()]).collect();
                let mut parts = here.text.split(" | ");
                let rule = parts.next().unwrap();
                // A value that only says that something is there, or what is left above
                // another amount, is not the attribute itself.
                let derived = parts.any(|c| c.starts_with("then ") || c.starts_with("less "));
                let takes = rule.strip_prefix('@').filter(|_| !derived).map(|path| {
                    let beside = path.strip_prefix('#');
                    let root = path.strip_prefix('/');
                    let path = beside.or(root).unwrap_or(path);
                    match path.rsplit_once('/') {
                        Some((way, name)) => {
                            (way.rsplit('/').next().unwrap().to_owned(), name.to_owned())
                        }
                        None if root.is_some() => ("declaratieUnica".to_owned(), path.to_owned()),
                        None => (here.element.clone(), path.to_owned()),
                    }
                });
                found.push(Leaf {
                    way: way.join("/"),
                    from: here.from,
                    takes,
                });
            }
            Event::Eof => return found,
            _ => {}
        }
    }
}

/// The way of a field without the numbers of the repeated groups.
fn bare(way: &str) -> String {
    let parts = way.split('/').map(|p| p.split('[').next().unwrap());
    parts.collect::<Vec<_>>().join("/")
}

#[test]
fn no_field_is_written_that_a_form_of_its_months_does_not_have() {
    let known: BTreeMap<&str, &str> = FORM_FIELDS
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split_once('\t').unwrap())
        .collect();
    let layout = layout();
    assert!(layout.len() > 300, "{}", layout.len());
    // The first month of each form of forms.tsv.
    for month in ["2025-08", "2026-01", "2026-07"] {
        let missing: Vec<&str> = layout
            .iter()
            .filter(|leaf| leaf.from.as_str() <= month)
            .filter(|leaf| {
                !known
                    .get(leaf.way.as_str())
                    .is_some_and(|f| f.contains(month))
            })
            .map(|leaf| leaf.way.as_str())
            .collect();
        assert_eq!(missing, Vec::<&str>::new(), "form of {month}");
    }
}

#[test]
fn every_attribute_of_the_official_xml_has_its_field() {
    let layout = layout();
    let mut places: BTreeMap<(&str, &str), Vec<(&str, &str)>> = BTreeMap::new();
    for leaf in &layout {
        if let Some((element, name)) = &leaf.takes {
            let place = places.entry((element, name)).or_default();
            place.push((leaf.way.as_str(), leaf.from.as_str()));
        }
    }
    for ((element, name), ways) in &places {
        // The year and the month stand at the head and again with each person.
        if *element == "declaratieUnica" && ["an_r", "luna_r"].contains(name) {
            continue;
        }
        let most = COPIED
            .iter()
            .find(|c| (c.0, c.1) == (*element, *name))
            .map_or(1, |c| c.2);
        // VB_A and VB_B are two fields for one copy: a person is in one of the two sections.
        let extra = usize::from((*element, *name) == ("asiguratE3", "E3_8"));
        let tickets = usize::from((*element, *name) == ("asiguratE3", "E3_10"));
        assert!(
            ways.len() <= most + extra + tickets,
            "{element}@{name} stands in {ways:?}"
        );
    }
    let mut seen = BTreeSet::new();
    for books in all_books() {
        let month = books.month.to_string();
        for (element, attributes) in elements(&books.xml()) {
            for (name, value) in attributes {
                let placed = places
                    .get(&(element.as_str(), name.as_str()))
                    .is_some_and(|ways| ways.iter().any(|w| w.1 <= month.as_str()));
                let listed = NOT_IN_FORM
                    .iter()
                    .any(|e| (e.0, e.1) == (element.as_str(), name.as_str()));
                assert!(
                    placed || listed,
                    "{}: {element}@{name}={value:?} has no field",
                    books.name
                );
                seen.insert((element.clone(), name));
            }
        }
    }
    // The books reach every section, and the list holds nothing that they do not write.
    let reached: BTreeSet<&str> = seen.iter().map(|(element, _)| element.as_str()).collect();
    for element in [
        "angajatorA",
        "angajatorB",
        "angajatorC1",
        "angajatorC2",
        "angajatorC3",
        "angajatorC4",
        "angajatorD",
        "angajatorE1",
        "angajatorF1",
        "angajatorF2",
        "asigurat",
        "coAsigurati",
        "asiguratA",
        "asiguratB1",
        "asiguratB2",
        "asiguratB3",
        "asiguratB4",
        "asiguratC",
        "asiguratD",
        "asiguratE1",
        "asiguratE2",
        "asiguratE3",
        "asiguratE4",
    ] {
        assert!(reached.contains(element), "{element}");
    }
    for (element, name, _) in NOT_IN_FORM {
        assert!(
            seen.contains(&(element.to_owned(), name.to_owned())),
            "{element}@{name}"
        );
    }
}

/// Types its own number over every value of the screen and looks for each number in the form.
#[test]
fn each_typed_value_goes_to_one_field_of_the_form() {
    for mut books in all_books() {
        let screen = books
            .ledger
            .declaration_112_screen(&company(), books.payroll)
            .unwrap();
        let claims = screen.claims.iter().filter(|c| {
            let due = c.fields.iter().find(|f| f.name == "A_datorat");
            due.is_some_and(|f| f.value != "0")
        });
        let typeable = claims
            .flat_map(|c| &c.fields)
            .chain(screen.employer.iter().flat_map(|e| &e.fields))
            .chain(
                screen
                    .people
                    .iter()
                    .flat_map(|p| &p.elements)
                    .flat_map(|e| &e.fields),
            )
            // The month chooses the form; the sum of the claims and the kind of the return
            // are written over by what was typed elsewhere.
            .filter(|f| !f.path.is_empty())
            .filter(|f| !["an_r", "luna_r", "totalPlata_A", "d_rec"].contains(&f.name.as_str()));
        let mut typed = BTreeMap::new();
        let mut marked = Vec::new();
        for (number, field) in (7_000_001_u32..).zip(typeable) {
            typed.insert(field.path.clone(), number.to_string());
            let element = field.path.split('@').next().unwrap();
            let element = element.rsplit('/').next().unwrap();
            let element = element.split(['#', '+']).next().unwrap();
            marked.push((element.to_owned(), field.name.clone(), number.to_string()));
        }
        books
            .ledger
            .save_declaration_112(&user(), books.payroll, &typed)
            .unwrap();
        let data = books.data();
        let mut times: BTreeMap<&str, usize> = BTreeMap::new();
        for value in data.values() {
            *times.entry(value.as_str()).or_default() += 1;
        }
        for (element, name, number) in &marked {
            let element = element.as_str();
            let key = (element, name.as_str());
            let none = NOT_IN_FORM.iter().any(|e| (e.0, e.1) == key)
                // A field of July is not in the form of an earlier month.
                && (name != "D_9b" || books.month < "2026-07".parse().unwrap());
            let found = times.get(number.as_str()).copied().unwrap_or(0);
            let copies = COPIED.iter().find(|c| (c.0, c.1) == key);
            let good = match (none, copies) {
                (true, _) => found == 0,
                (false, Some(copy)) => (1..=copy.2).contains(&found),
                (false, None) => found == 1,
            };
            assert!(
                good,
                "{}: {element}@{name} stands {found} times",
                books.name
            );
        }
        assert!(marked.len() > 100, "{}: {}", books.name, marked.len());
    }
}

/// What ANAF's form computes when it opens, over the data that it is given. Adobe puts its own
/// figure in place of ours, so ours must be the same; what differs is returned.
fn recomputed(data: &BTreeMap<String, String>) -> Vec<String> {
    let number = |way: String| data.get(&way).map_or(0, |v| v.parse::<i64>().unwrap());
    // The groups of one name, as they are numbered in the data.
    let groups = |holder: &str, name: &str| -> Vec<String> {
        let prefix = format!("{holder}{name}");
        let mut found: BTreeSet<String> = BTreeSet::new();
        for way in data.keys().filter(|w| w.starts_with(&prefix)) {
            let group = way[holder.len()..].split('/').next().unwrap();
            if group.split('[').next().unwrap() == name {
                found.insert(format!("{holder}{group}/"));
            }
        }
        found.into_iter().collect()
    };
    let mut differ = Vec::new();
    let mut check = |way: String, computed: i64| {
        if number(way.clone()) != computed {
            differ.push(format!("{way}: {} / {computed}", number(way.clone())));
        }
    };

    let mut to_pay = 0;
    for claim in groups("sbfrmPage1Ang/", "sfmSectAVal") {
        let of = |name: &str| number(format!("{claim}{name}"));
        let pay = (of("a_datorat") - of("a_deductibil") - of("a_scutit")).max(0);
        check(format!("{claim}a_plata"), pay);
        to_pay += of("a_plata");
    }
    check(
        "sbfrmPage1Ang/sfmSectATotal/totalPlata_A".to_owned(),
        to_pay,
    );

    for person in groups("", "sbfrmPage1Asig") {
        let e = format!("{person}sbfrmSectiuneaE/");
        let rows = groups(&e, "sbfrmSectiuneaE3");
        let text = |way: String| data.get(&way).map_or("", String::as_str);
        let sum = |rows: &[&String], name: &str| -> i64 {
            rows.iter().map(|r| number(format!("{r}{name}"))).sum()
        };
        let of_job = |which: &str| -> Vec<&String> {
            let rows = rows.iter();
            rows.filter(|r| text(format!("{r}E3_3")) == which).collect()
        };
        let (main, side) = (of_job("1"), of_job("2"));
        for (summary, row) in [
            ("E1_1", "E3_8"),
            ("E1_2", "E3_9"),
            ("E1_41", "E3_121"),
            ("E1_421", "E3_1221"),
            ("E1_422", "E3_1222"),
            ("E1_5", "E3_13"),
            ("E1_6", "E3_14"),
            ("E1_7", "E3_15"),
        ] {
            check(format!("{e}{summary}"), sum(&main, row));
        }
        let dependants = main.iter().map(|r| number(format!("{r}E3_11"))).max();
        check(format!("{e}E1_3"), dependants.unwrap_or(0));
        let pupils = number(format!("{e}E1_421")) + number(format!("{e}E1_422"));
        check(format!("{e}E1_42"), pupils);
        check(format!("{e}E1_4"), number(format!("{e}E1_41")) + pupils);
        for (summary, row) in [
            ("E2_1", "E3_8"),
            ("E2_2", "E3_9"),
            ("E2_3", "E3_14"),
            ("E2_4", "E3_15"),
        ] {
            check(format!("{e}{summary}"), sum(&side, row));
        }
        for row in &rows {
            let of = |name: &str| number(format!("{row}{name}"));
            check(format!("{row}E3_122"), of("E3_1221") + of("E3_1222"));
            check(format!("{row}E3_12"), of("E3_121") + of("E3_122"));
        }
        let taxed: Vec<&String> = rows
            .iter()
            .filter(|r| {
                let section = text(format!("{r}E3_1"));
                let kind = text(format!("{r}E3_2"));
                section != "C" || kind == "17" || kind == "30"
            })
            .collect();
        check(format!("{e}sbfrmSectiuneaE4_c/Timp"), sum(&taxed, "E3_15"));

        let a = format!("{person}sbfrmSectiuneaA/");
        let of = |name: &str| number(format!("{a}{name}"));
        let whole = if of("A_13S") > 0 {
            of("A_13") + of("A_13S")
        } else {
            0
        };
        check(format!("{a}A_13C"), whole);
        for (added, floor, paid) in [("A_14D", "A_14P", "A_14"), ("A_12D", "A_12P", "A_12")] {
            if of(floor) > 0 {
                check(format!("{a}{added}"), (of(floor) - of(paid)).max(0));
            }
        }

        let certificates = groups(&format!("{person}sbfrmSectiuneaD/"), "sbfrmSectiuneaDrep");
        let certificates: Vec<&String> = certificates.iter().collect();
        for row in &certificates {
            let of = |name: &str| number(format!("{row}{name}"));
            check(format!("{row}D_16"), of("D_14") + of("D_15"));
        }
        let b = format!("{person}sbfrmSectiuneaB/");
        if !groups(&b, "sbfrmSectiuneaB1rep").is_empty() {
            let b2 = |name: &str| number(format!("{b}SbfrmSectiuneaB2/{name}"));
            let b3 = |name: &str| number(format!("{b}sbfrmSectiuneaB3/{name}"));
            let b4 = |name: &str| number(format!("{b}sbfrmSectiuneaB4/{name}"));
            let days = b2("B2_2") + b2("B2_3") + b2("B2_4");
            check(format!("{b}sbfrmSectiuneaB4/B4_1"), days);
            // B4_2 and B4_3 add up the contracts; the form does not even read B4_3 from the data.
            let contracts = groups(&b, "sbfrmSectiuneaB1rep");
            let contracts: Vec<&String> = contracts.iter().collect();
            for (total, row) in [("B4_2", "B1_9"), ("B4_3", "B1_10")] {
                let added = sum(&contracts, &format!("sbfrmSectiuneaB1/{row}"));
                check(format!("{b}sbfrmSectiuneaB4/{total}"), added);
            }
            let indemnified = sum(&certificates, "D_16");
            check(format!("{b}sbfrmSectiuneaB3/B3_6"), indemnified);
            let (employer, fund) = (sum(&certificates, "D_20"), sum(&certificates, "D_21"));
            check(format!("{b}sbfrmSectiuneaB3/B3_12"), employer);
            check(format!("{b}sbfrmSectiuneaB3/B3_13"), fund);
            let health = if indemnified == 0 { 0 } else { employer + fund };
            check(format!("{b}sbfrmSectiuneaB3/B3_7"), health);
            let accident = if b3("B3_8") == 0 {
                0
            } else {
                b3("B3_9") + b3("B3_10")
            };
            check(format!("{b}sbfrmSectiuneaB3/B3_11"), accident);
            let free = b3("B3_7S");
            let with_free = if free > 0 { b3("B3_7") + free } else { 0 };
            check(format!("{b}sbfrmSectiuneaB3/B3_7C"), with_free);
            for (added, floor, paid) in [("B4_8D", "B4_8P", "B4_8"), ("B4_6D", "B4_6P", "B4_6")] {
                if b4(floor) > 0 {
                    let more = (b4(floor) - b4(paid)).max(0);
                    check(format!("{b}sbfrmSectiuneaB4/{added}"), more);
                }
            }
        }
        for row in groups(&format!("{person}sbfrmSectiuneaC/"), "SectiuneaC") {
            let of = |name: &str| number(format!("{row}{name}"));
            check(format!("{row}C_9"), (of("C_8") * 10 + 50) / 100);
            check(format!("{row}C_11"), (of("C_10") * 25 + 50) / 100);
        }
    }
    differ
}

#[test]
fn the_figures_that_the_form_computes_are_those_of_the_official_xml() {
    let mut differ = Vec::new();
    for books in all_books() {
        differ.extend(
            recomputed(&books.data())
                .into_iter()
                .map(|line| format!("{}: {line}", books.name)),
        );
    }
    // Two figures where the official XML and the calculation of the form do not agree. The
    // layout writes what the XML holds; Adobe then shows the figure of the form.
    assert_eq!(
        differ,
        [
            // The XML gives B3_7C, the indemnities with their tax-free part, but never B3_7S,
            // that part alone. The form takes B3_7C from B3_7S.
            "continued: sbfrmPage1Asig[3]/sbfrmSectiuneaB/sbfrmSectiuneaB3/B3_7C: 552 / 0",
            // The XML counts the tax of a lease into Timp_E3; the form counts of section C only
            // copyright and sports.
            "other-incomes: sbfrmPage1Asig[4]/sbfrmSectiuneaE/sbfrmSectiuneaE4_c/Timp: 240 / 0",
        ]
    );
}

/// Who gets such a form hears of it before it opens; the others do not.
#[test]
fn where_the_form_computes_otherwise_it_is_said() {
    for books in all_books() {
        let filled = books.ledger.form_112(&company(), books.payroll).unwrap();
        let said = |what: &str| filled.open.iter().any(|line| line.contains(what));
        assert_eq!(said("B3_7C"), books.name == "continued", "{}", books.name);
        assert_eq!(
            said("Arendă"),
            books.name == "other-incomes",
            "{}",
            books.name
        );
    }
}

#[test]
fn two_persons_stand_with_their_amounts() {
    let books = two_persons();
    let data = books.data();
    let of = |way: &str| data.get(way).map_or("", String::as_str);
    let xml = books.xml();
    let claims: Vec<(String, String)> = elements(&xml)
        .into_iter()
        .filter(|(name, _)| name == "angajatorA")
        .map(|(_, a)| (a[0].1.clone(), a[5].1.clone()))
        .collect();
    assert!(claims.len() >= 6, "{claims:?}");
    for (at, (code, pay)) in claims.iter().enumerate() {
        let claim = match at {
            0 => "sbfrmPage1Ang/sfmSectAVal".to_owned(),
            at => format!("sbfrmPage1Ang/sfmSectAVal[{}]", at + 1),
        };
        assert_eq!(of(&format!("{claim}/A_codOblig")), code);
        assert_eq!(of(&format!("{claim}/a_plata")), pay);
        assert_eq!(of(&format!("{claim}/nrcrt")), (at + 1).to_string());
    }
    let payer = elements(&xml);
    let payer = &payer.iter().find(|e| e.0 == "angajator").unwrap().1;
    let total = &payer.iter().find(|a| a.0 == "totalPlata_A").unwrap().1;
    assert_eq!(of("sbfrmPage1Ang/sfmSectATotal/totalPlata_A"), total);

    let one = "sbfrmPage1Asig";
    let two = "sbfrmPage1Asig[2]";
    for (way, value) in [
        ("sfmDateIdentif/Nume_asig", "POPESCU"),
        ("sfmDateIdentif/Data_ang", "2024-01-08"),
        ("sfmDateIdentif/luna_r", "02"),
        ("sfmButoane/rbl2/rbA", "1"),
        ("sfmButoane/rbl2/rbB", "0"),
        ("sbfrmSectiuneaA/A_1", "51"),
        ("sbfrmSectiuneaA/calc_aut", "0"),
        ("sbfrmSectiuneaA/VB_A", "4050"),
        ("sbfrmSectiuneaA/tichete1_A", "300"),
        ("sbfrmSectiuneaA/A_13S", "300"),
        ("sbfrmSectiuneaE/sbfrmSectiuneaE4_ab/cui", "1234567897"),
        ("sbfrmSectiuneaE/sbfrmSectiuneaE4_c/Tcota", "3.50"),
    ] {
        assert_eq!(of(&format!("{one}/{way}")), value, "{way}");
    }
    // The part-time contract, held to the minimum wage less its tax-free part.
    for (way, value) in [
        ("sfmDateIdentif/Nume_asig", "IONESCU"),
        ("sbfrmSectiuneaA/A_3", "P4"),
        ("sbfrmSectiuneaA/A_13", "2025"),
        ("sbfrmSectiuneaA/A_13P", "3750"),
        ("sbfrmSectiuneaA/A_14D", "432"),
        ("sbfrmSectiuneaA/A_13S", ""),
        ("sbfrmSectiuneaB/sbfrmSectiuneaB4/B4_7P", ""),
    ] {
        assert_eq!(of(&format!("{two}/{way}")), value, "{way}");
    }
    assert_eq!(of("sbfrmPage1Ang/sfmSectB/B_sal"), "2");
    assert_eq!(of("sbfrmPage1Ang/sbfrmFooter/nume_declar"), "Popescu");
}

#[test]
fn each_certificate_and_each_contract_has_its_own_group() {
    let books = leave("leave-may", "2026-05");
    let data = books.data();
    let of = |way: &str| data.get(way).map_or("", String::as_str);
    // BOLNAV: section B with one contract, one certificate in section D.
    for (way, value) in [
        ("sfmButoane/rbl2/rbB", "2"),
        (
            "sbfrmSectiuneaB/sbfrmSectiuneaB1rep/sbfrmSectiuneaB1/B1_1",
            "1",
        ),
        ("sbfrmSectiuneaD/sbfrmSectiuneaDrep/D_9", "01"),
        ("sbfrmSectiuneaD/sbfrmSectiuneaDrep/D_6", "2026-05-08"),
    ] {
        assert_eq!(of(&format!("sbfrmPage1Asig/{way}")), value, "{way}");
    }
    // PARINTE with the code of the child, PARTIAL with its minimum base.
    let child = "sbfrmPage1Asig[2]/sbfrmSectiuneaD/sbfrmSectiuneaDrep/D_8";
    assert_eq!(of(child), "5200101410012");
    let floor = "sbfrmPage1Asig[3]/sbfrmSectiuneaB/sbfrmSectiuneaB4/B4_7P";
    assert!(of(floor).parse::<u32>().unwrap() > 0);
    // SANATOS stays in section A.
    assert_eq!(of("sbfrmPage1Asig[4]/sfmButoane/rbl2/rbA"), "1");
    // The first day is not paid here, but the form of these months has no tick for it.
    assert!(books.xml().contains("D_9b=\"1\""));
    assert!(!data.keys().any(|way| way.ends_with("/D_9b")));
    // The form of July has the tick and the days with the unpaid one.
    let data = leave("leave-august", "2026-08").data();
    let d = "sbfrmPage1Asig/sbfrmSectiuneaD/sbfrmSectiuneaDrep";
    assert!(data.contains_key(&format!("{d}/D_14a")));

    // Two contracts of one person are two rows of B1, each with the gross of its own contract.
    let data = offices().data();
    let b1 = "sbfrmPage1Asig[3]/sbfrmSectiuneaB/sbfrmSectiuneaB1rep";
    let of = |way: String| data.get(&way).map_or("", String::as_str);
    assert_eq!(of(format!("{b1}/sbfrmSectiuneaB1/VB_B")), "3000");
    assert_eq!(of(format!("{b1}[2]/sbfrmSectiuneaB1/VB_B")), "1500");
}

#[test]
fn authors_and_day_labourers_stand_in_their_sections() {
    let books = other_incomes();
    let data = books.data();
    let values: Vec<&str> = data
        .iter()
        .filter(|(way, _)| bare(way).ends_with("sbfrmSectiuneaC/SectiuneaC/C_1"))
        .map(|(_, value)| value.as_str())
        .collect();
    // Four contracts of section C, and a row of zeros for the day labourer, as the reference
    // program writes it for who has none.
    assert_eq!(
        values.iter().filter(|v| **v != "0").count(),
        4,
        "{values:?}"
    );
    let labourer = data
        .iter()
        .find(|(way, value)| way.ends_with("/Casa_sn") && *value == "_N")
        .map(|(way, _)| way.split('/').next().unwrap().to_owned())
        .unwrap();
    assert_eq!(data[&format!("{labourer}/sbfrmSectiuneaA/A_1")], "3");
}

#[test]
fn only_what_leaves_no_declaration_is_refused() {
    let mut ledger = books_from_2025();
    // No code of the person, no CAEN code, no county: gaps that the form lets through.
    hire(&mut ledger, &employee("FARACNP", "1", "5000", ""));
    let company = Company {
        caen: String::new(),
        county: String::new(),
        ..company()
    };
    let month: Month = "2026-02".parse().unwrap();
    let id = ledger.create_payroll(&user(), month, None).unwrap().id;
    let refused = ledger.form_112(&company, id).unwrap_err().to_string();
    // Only the refusal that means no declaration, none of the gaps.
    assert!(refused.contains("Validați întâi statul"), "{refused}");
    assert!(!refused.contains("CNP"), "{refused}");
    assert!(!refused.contains("CAEN"), "{refused}");
    ledger.validate_payroll(&user(), id).unwrap();
    assert!(ledger.declaration_112_xml(&company, id).is_err());
    let filled = ledger.form_112(&company, id).unwrap();
    assert_eq!(filled.form_name, "D112_98765438_2026_02.pdf");
    assert_eq!(filled.packet_name, "D112.xdp");
    let data = fields(&filled.packet);
    assert_eq!(data["sbfrmPage1Asig/sfmDateIdentif/Nume_asig"], "FARACNP");
    assert!(!data.contains_key("sbfrmPage1Asig/sfmDateIdentif/cnp_asig"));

    // What is typed on the screen goes along.
    let typed = [(
        "/asigurat#0@prenAsig".to_owned(),
        "SCRIS DE MÂNĂ".to_owned(),
    )];
    ledger
        .save_declaration_112(&user(), id, &typed.into())
        .unwrap();
    let data = fields(&ledger.form_112(&company, id).unwrap().packet);
    assert_eq!(
        data["sbfrmPage1Asig/sfmDateIdentif/Pren_asig"],
        "SCRIS DE MÂNĂ"
    );
    // Nobody signs yet: the reference program goes on with empty names.
    let mut unsigned = Ledger::in_memory().unwrap();
    unsigned
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
    hire(&mut unsigned, &employee("POPESCU", "1", "5000", CNP[0]));
    let unsigned = run("unsigned", unsigned, "2026-02");
    let data = unsigned.data();
    assert!(!data.contains_key("sbfrmPage1Ang/sbfrmFooter/nume_declar"));

    // A month whose schema is not built.
    let mut late = books_from_2025();
    hire(&mut late, &employee("POPESCU", "1", "5000", CNP[0]));
    let late = run("late", late, "2027-01");
    let refused = late.ledger.form_112(&company, late.payroll).unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("D112 se generează pentru lunile"),
        "{refused}"
    );

    // A month without a form of ANAF here, and a payroll without employees.
    let mut early = books_from_2025();
    hire(&mut early, &employee("POPESCU", "1", "5000", CNP[0]));
    let early = run("early", early, "2025-03");
    let refused = early
        .ledger
        .form_112(&company, early.payroll)
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("nu are formularul ANAF al declarației"),
        "{refused}"
    );
    let mut empty = books_from_2025();
    let id = empty.create_payroll(&user(), month, None).unwrap().id;
    let refused = empty.form_112(&company, id).unwrap_err().to_string();
    assert!(refused.contains("Statul nu are salariați"), "{refused}");
}
