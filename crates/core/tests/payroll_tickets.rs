//! Tickets and benefits in kind. The first test has the figures and the entries seen in a
//! The reference program session of February 2026: the two employees of the recorded medical leave, with
//! 800 lei of meal tickets and 100 lei of benefit in kind for the first one.
//! The reference program leaves the benefit out of CAS and CASS. LibreConta follows art. 139 and 157 of the
//! fiscal code and counts it in both, so the figures with the benefit differ.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, signed_books};
use common::payroll::{hire, popescu};
use common::{books, day, dump, lei, user};
use libreconta_core::employee::Employee;
use libreconta_core::ledger::Ledger;
use libreconta_core::money::Money;
use libreconta_core::payroll_extra::{Occasion, Ticket, TicketKind};
use libreconta_core::sick::SickLeave;

fn ticket(kind: TicketKind, count: u32, unit: &str) -> Ticket {
    Ticket {
        kind,
        note: String::new(),
        count,
        unit: lei(unit),
        ..Ticket::default()
    }
}

/// The payroll of February 2026 with the five days of medical leave of the first employee.
fn session() -> (Ledger, i64, i64) {
    let mut ledger = books();
    let first = hire(&mut ledger, &popescu("4050"));
    let second = Employee {
        name: "IONESCU".into(),
        first_name: "ANA".into(),
        cnp: "2900202410018".into(),
        daily_hours: 4,
        contract_number: "2".into(),
        ..popescu("2025")
    };
    hire(&mut ledger, &second);
    let certificate = SickLeave {
        employee: first,
        series: "A".into(),
        number: "1".into(),
        granted: Some(day("2026-02-16")),
        code: "01".into(),
        diagnosis: "999".into(),
        place: 1,
        from: Some(day("2026-02-16")),
        to: Some(day("2026-02-20")),
        base_days: Some(120),
        base_income: Some(lei("24300")),
        ..SickLeave::default()
    };
    ledger.save_sick_leave(&user(), None, &certificate).unwrap();
    let payroll = ledger
        .create_payroll(&user(), "2026-02".parse().unwrap(), None)
        .unwrap()
        .id;
    (ledger, first, payroll)
}

/// CAS, CASS, deduction, taxable base, tax and pay of the first line.
fn first_line(ledger: &Ledger, payroll: i64) -> [Money; 6] {
    let f = ledger.payroll_lines(payroll).unwrap()[0].figures;
    [f.cas, f.cass, f.deduction, f.base, f.tax, f.net]
}

fn entries(ledger: &mut Ledger, payroll: i64) -> Vec<String> {
    ledger
        .validate_payroll(&user(), payroll)
        .unwrap()
        .iter()
        .map(|e| {
            assert_eq!(e.date, day("2026-02-28"));
            format!("{}={} {} {}", e.debit, e.credit, e.amount, e.explanation)
        })
        .collect()
}

#[test]
fn meal_tickets_owe_health_insurance_and_tax() {
    let (mut ledger, employee, payroll) = session();
    ledger
        .save_tickets(
            &user(),
            payroll,
            employee,
            &[ticket(TicketKind::Meal, 20, "40")],
        )
        .unwrap();
    assert_eq!(
        first_line(&ledger, payroll),
        ["796", "398", "709", "2081", "208", "2082"].map(lei)
    );
    assert_eq!(
        entries(&mut ledger, payroll),
        [
            "641=421 5509.00 Cheltuieli cu salariile",
            "421=444 259.00 Impozit - salarii",
            "421=4315 1302.00 CAS individuală - salariați",
            "421=4316 601.00 CASS individuală - salariați",
            "6422=5328 800.00 Tichete de masă / Vacanță",
            "6458=4315 432.00 Diferență CAS",
            "6458=4316 172.00 Diferență CASS",
            "6461=436 117.00 CAM",
        ]
    );
}

#[test]
fn a_benefit_in_kind_is_booked_beside_the_tickets_and_owes_all_contributions() {
    let (mut ledger, employee, payroll) = session();
    ledger
        .save_tickets(
            &user(),
            payroll,
            employee,
            &[
                ticket(TicketKind::Meal, 20, "40"),
                ticket(TicketKind::Benefit, 1, "100"),
            ],
        )
        .unwrap();
    // The deduction is the recorded 668; CAS, CASS and tax include the benefit.
    assert_eq!(
        first_line(&ledger, payroll),
        ["821", "408", "668", "2187", "219", "2036"].map(lei)
    );
    assert_eq!(
        entries(&mut ledger, payroll),
        [
            "641=421 5509.00 Cheltuieli cu salariile",
            "421=444 270.00 Impozit - salarii",
            "421=4315 1327.00 CAS individuală - salariați",
            "421=4316 611.00 CASS individuală - salariați",
            "6422=5328 800.00 Tichete de masă / Vacanță",
            "6421=421 100.00 Avantaje în natură",
            "421=4282 100.00 Avantaje în natură acordate",
            "6458=4315 432.00 Diferență CAS",
            "6458=4316 172.00 Diferență CASS",
            "6461=436 119.00 CAM",
        ]
    );
    ledger.devalidate_payroll(&user(), payroll).unwrap();
    assert!(ledger.payroll_entries(payroll).unwrap().is_empty());
}

fn value<'a>(xml: &'a str, attribute: &str) -> &'a str {
    let start = xml
        .find(&format!(" {attribute}=\""))
        .unwrap_or_else(|| panic!("{attribute} is missing in {xml}"))
        + attribute.len()
        + 3;
    xml[start..].split('"').next().unwrap()
}

/// Art. 76 (3) h) and (4^1), 139 (1), 142, 157 and 220^4 of the fiscal code.
#[test]
fn every_kind_of_the_window_has_its_own_bases_and_rows() {
    let mut ledger = signed_books();
    hire(
        &mut ledger,
        &Employee {
            cnp: "1960101410019".into(),
            health_house: "CJ".into(),
            ..popescu("7000")
        },
    );
    let payroll = ledger
        .create_payroll(&user(), "2026-02".parse().unwrap(), None)
        .unwrap()
        .id;
    let employee = ledger.payroll_lines(payroll).unwrap()[0].employee;
    let plain = ledger.payroll_lines(payroll).unwrap()[0].figures;
    let with = |ledger: &mut Ledger, tickets: &[Ticket]| {
        ledger
            .save_tickets(&user(), payroll, employee, tickets)
            .unwrap();
        ledger.payroll_lines(payroll).unwrap()[0].figures
    };

    // Gift tickets: CAS, CASS, CAM and tax.
    let f = with(&mut ledger, &[ticket(TicketKind::Gift, 1, "400")]);
    assert_eq!(f.cas - plain.cas, lei("100"));
    assert_eq!(f.cass - plain.cass, lei("40"));
    assert_eq!(f.cam_base - plain.cam_base, lei("400"));
    assert_eq!(f.gross, plain.gross);

    // Crèche and cultural tickets: the tax only.
    let f = with(
        &mut ledger,
        &[
            ticket(TicketKind::Nursery, 1, "300"),
            ticket(TicketKind::Cultural, 1, "100"),
        ],
    );
    assert_eq!(
        (f.cas, f.cass, f.cam_base),
        (plain.cas, plain.cass, plain.cam_base)
    );
    assert_eq!(f.tax - plain.tax, lei("40"));

    // The supplements are free up to 33% of the salary, 2 310 lei; the rest is a benefit.
    let f = with(&mut ledger, &[ticket(TicketKind::Sport, 1, "500")]);
    assert_eq!(f, plain);
    let f = with(
        &mut ledger,
        &[
            ticket(TicketKind::Mobility, 1, "1810"),
            ticket(TicketKind::Lodging, 1, "800"),
        ],
    );
    assert_eq!((f.benefit, f.gross - plain.gross), (lei("300"), lei("300")));
    assert_eq!(f.cas - plain.cas, lei("75"));

    let f = with(
        &mut ledger,
        &[
            ticket(TicketKind::Meal, 20, "40"),
            ticket(TicketKind::Holiday, 1, "600"),
            ticket(TicketKind::Gift, 1, "400"),
            ticket(TicketKind::Nursery, 1, "300"),
            ticket(TicketKind::Cultural, 1, "100"),
            ticket(TicketKind::Benefit, 1, "100"),
            ticket(TicketKind::Mobility, 1, "500"),
            ticket(TicketKind::Sport, 1, "40"),
            ticket(TicketKind::Tourism, 1, "200"),
            ticket(TicketKind::Food, 1, "300"),
            ticket(TicketKind::Lodging, 1, "600"),
        ],
    );
    assert_eq!(f.benefit, lei("100"));
    let booked = entries(&mut ledger, payroll);
    assert!(booked.contains(&"6422=5328 1400.00 Tichete de masă / Vacanță".to_owned()));
    assert!(booked.contains(&"6421=5328 800.00 Alte tichete".to_owned()));
    // OMFP 1802/2014: a benefit in kind is pay, given already.
    assert!(booked.contains(&"6421=421 1740.00 Avantaje în natură".to_owned()));
    assert!(booked.contains(&"421=4282 1740.00 Avantaje în natură acordate".to_owned()));

    let file = ledger.declaration_112_xml(&company(), payroll).unwrap();
    dump(
        &file.name.replace("D112", "D112_tickets"),
        file.xml.as_bytes(),
    );
    for (row, amount) in [
        ("E3_10", "800"),
        ("E3_72", "300"),
        ("E3_73", "400"),
        ("E3_74", "100"),
        ("E3_75", "600"),
        ("E3_44", "100"),
        ("E3_60", "2300"),
        ("E3_91", "500"),
        ("E3_79", "40"),
        ("E3_68", "200"),
        ("E3_77", "300"),
        ("E3_78", "600"),
        ("E3_90", "1640"),
        // 7 000 and the benefit, the tickets, and what is free of tax.
        ("E3_8", "10940"),
        ("E1_1", "10940"),
    ] {
        assert_eq!(value(&file.xml, row), amount, "{row}");
    }
}

fn present(occasion: Occasion, count: u32, unit: &str) -> Ticket {
    Ticket {
        occasion,
        ..ticket(TicketKind::Present, count, unit)
    }
}

/// One full-time employee of 6 000 lei with the payrolls of the given months.
fn one(cnp: &str, months: &[&str]) -> (Ledger, i64, Vec<i64>) {
    let mut ledger = signed_books();
    let who = Employee {
        cnp: cnp.into(),
        hired: Some(day("2026-01-05")),
        health_house: "CJ".into(),
        ..popescu("6000")
    };
    let employee = hire(&mut ledger, &who);
    let payrolls = months.iter().map(|month| {
        let month = month.parse().unwrap();
        ledger.create_payroll(&user(), month, None).unwrap().id
    });
    let payrolls = payrolls.collect();
    (ledger, employee, payrolls)
}

/// Aid, the way to work and presents within 300 lei a person and holiday change nothing in
/// the pay (art. 76 (4) a) Cod fiscal), as the reference program shows them. Nothing is booked.
#[test]
fn aid_and_presents_within_the_limit_are_only_declared() {
    let (mut ledger, employee, payrolls) = one("2960101410010", &["2026-07"]);
    let id = payrolls[0];
    let before = ledger.payroll_lines(id).unwrap()[0].figures;
    let tickets = [
        present(Occasion::Christmas, 2, "300"),
        ticket(TicketKind::Aid, 1, "2500"),
        ticket(TicketKind::Transport, 1, "150"),
    ];
    ledger
        .save_tickets(&user(), id, employee, &tickets)
        .unwrap();
    assert_eq!(ledger.payroll_lines(id).unwrap()[0].figures, before);
    let entries = ledger.validate_payroll(&user(), id).unwrap();
    assert!(entries.iter().all(|e| e.credit.as_str() != "5328"));
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    common::fiscal::keep("d112-presents", &file);
    for part in [
        "E3_69=\"3250\"",
        "E3_86=\"600\"",
        "E3_87=\"2500\"",
        "A_sal2=\"6000\"",
        "E3_8=\"9250\"",
    ] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
}

/// What exceeds the limit, and a present for no holiday of the law, is salary income in kind:
/// it owes every contribution and the tax, and no money is paid for it.
#[test]
fn a_present_over_the_limit_is_taxed_like_a_benefit() {
    let (mut ledger, employee, payrolls) = one("2960101410010", &["2026-07"]);
    let id = payrolls[0];
    let taxed_as = |ledger: &mut Ledger, tickets: &[Ticket]| {
        ledger.save_tickets(&user(), id, employee, tickets).unwrap();
        ledger.payroll_lines(id).unwrap()[0].figures
    };
    let benefit = taxed_as(&mut ledger, &[ticket(TicketKind::Benefit, 1, "200")]);
    assert_eq!(benefit.gross, lei("6200"));
    assert_eq!(
        taxed_as(&mut ledger, &[present(Occasion::Easter, 1, "500")]),
        benefit
    );
    assert_eq!(
        taxed_as(&mut ledger, &[present(Occasion::None, 1, "200")]),
        benefit
    );
    // Two presents for one holiday share the limit of the person.
    let twice = [
        present(Occasion::Women, 1, "300"),
        present(Occasion::Women, 1, "200"),
    ];
    assert_eq!(taxed_as(&mut ledger, &twice), benefit);
    let entries = ledger.validate_payroll(&user(), id).unwrap();
    assert_eq!(entries[0].amount, lei("6000"));
    assert!(entries.iter().all(|e| e.credit.as_str() != "5328"));
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    common::fiscal::keep("d112-presents-over", &file);
    for part in ["E3_86=\"300\"", "E3_44=\"200\"", "E3_60=\"200\""] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
}

/// The limit is of the holiday, not of the month: a second payroll does not give it again.
#[test]
fn the_limit_of_a_holiday_is_used_once_a_year() {
    let (mut ledger, employee, payrolls) = one("2960101410010", &["2026-03", "2026-04"]);
    let mut free = |payroll: usize, tickets: &[Ticket]| {
        let id = payrolls[payroll];
        ledger.save_tickets(&user(), id, employee, tickets).unwrap();
        ledger.payroll_lines(id).unwrap()[0].figures.benefit
    };
    assert_eq!(free(0, &[present(Occasion::Easter, 1, "200")]), Money::ZERO);
    assert_eq!(free(1, &[present(Occasion::Easter, 1, "200")]), lei("100"));
    assert_eq!(free(1, &[present(Occasion::Women, 1, "200")]), Money::ZERO);
}

#[test]
fn a_present_for_8_march_is_untaxed_for_women_only() {
    let (mut ledger, employee, payrolls) = one("1960101410019", &["2026-03"]);
    let refused = ledger
        .save_tickets(
            &user(),
            payrolls[0],
            employee,
            &[present(Occasion::Women, 1, "100")],
        )
        .unwrap_err();
    assert!(refused.to_string().contains("8 martie"), "{refused}");
    let wrong = Ticket {
        occasion: Occasion::Easter,
        ..ticket(TicketKind::Meal, 1, "40")
    };
    assert!(
        ledger
            .save_tickets(&user(), payrolls[0], employee, &[wrong])
            .is_err()
    );
}

/// `Alte avantaje` and early education share the 33% of the base salary with the others of
/// art. 76 (4^1); education has 1 500 lei for each child besides. The reference program taxes neither.
#[test]
fn other_benefits_and_education_are_untaxed_within_a_third_of_the_salary() {
    let (mut ledger, employee, payrolls) = one("2960101410010", &["2026-07"]);
    let id = payrolls[0];
    // 33% of 6 000 is 1 980.
    let within = [
        ticket(TicketKind::Others, 1, "480"),
        ticket(TicketKind::Education, 1, "1500"),
    ];
    ledger.save_tickets(&user(), id, employee, &within).unwrap();
    let f = ledger.payroll_lines(id).unwrap()[0].figures;
    assert_eq!(f.benefit, Money::ZERO);
    let over = [
        ticket(TicketKind::Others, 1, "680"),
        ticket(TicketKind::Education, 1, "1600"),
    ];
    ledger.save_tickets(&user(), id, employee, &over).unwrap();
    // 100 over the limit of the child and 200 over a third of the salary.
    let f = ledger.payroll_lines(id).unwrap()[0].figures;
    assert_eq!(f.benefit, lei("300"));
    ledger.validate_payroll(&user(), id).unwrap();
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    common::fiscal::keep("d112-education", &file);
    for part in ["E3_90=\"1980\"", "E3_94=\"1300\"", "E3_44=\"300\""] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
}
