//! Declaration 100 with the whole nomenclature of ANAF: what the books propose, what the
//! user writes over it, and what follows from that.
#![allow(clippy::unwrap_used)]

mod common;

use common::{books, day, dump, lei, post, user};
use libreconta_core::Error;
use libreconta_core::company::Company;
use libreconta_core::d100::{Declaration100, Obligation, declaration_100_xml};
use libreconta_core::d710::{Correction, declaration_710_xml};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::payment_order::{Chosen, OrderSource};
use libreconta_core::payroll_setup::Representative;
use libreconta_core::period::Month;
use libreconta_core::shareholder::{NewDividend, Shareholder};

fn month(text: &str) -> Month {
    text.parse().unwrap()
}

fn company() -> Company {
    Company {
        name: "Exemplu SRL".into(),
        tax_code: "1234567897".into(),
        caen: "6201".into(),
        county: "CLUJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. Unu 1".into(),
        ..Company::default()
    }
}

fn signer() -> Representative {
    Representative {
        name: "POPA".into(),
        first_name: "IOANA".into(),
        function: "Administrator".into(),
    }
}

/// Code, amount and due day of the ticked rows.
fn taken(d: &Declaration100) -> Vec<(u32, String, String)> {
    d.rows
        .iter()
        .filter(|r| r.taken)
        .map(|r| (r.code, r.due_amount.to_string(), r.due.unwrap().to_string()))
        .collect()
}

fn row(code: u32, amount: &str) -> Obligation {
    Obligation {
        code,
        due_amount: lei(amount),
        taken: true,
        ..Obligation::default()
    }
}

/// First quarter with a profit tax of 1 600.
fn first_quarter() -> Ledger {
    let mut ledger = books();
    post(&mut ledger, "2026-01-10", "1", "4111", "704", "10000");
    for _ in 0..2 {
        close(&mut ledger);
    }
    ledger.close_tax(&user()).unwrap();
    ledger
}

fn close(ledger: &mut Ledger) {
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
}

#[test]
fn the_return_lists_every_obligation_of_the_month_with_the_filled_ones_first() {
    let ledger = first_quarter();
    let march = ledger.declaration_100(month("2026-03")).unwrap();
    assert_eq!(march.rows[0].code, 103);
    assert_eq!(
        taken(&march),
        [(103, "1600.00".into(), "2026-04-25".into())]
    );
    assert!(march.rows.len() > 90, "{}", march.rows.len());
    let excise = march.rows.iter().find(|r| r.code == 211).unwrap();
    assert_eq!(excise.budget, "20A140205X");
    assert!(excise.deducts && excise.repeats && excise.any_day);
    // A quarterly tax does not stand on the return of a month inside the quarter.
    let february = ledger.declaration_100(month("2026-02")).unwrap();
    assert!(
        february
            .rows
            .iter()
            .all(|r| ![103, 121, 755].contains(&r.code))
    );
    assert!(taken(&february).is_empty());
}

/// Each obligation with an amount makes a file. They are kept for ANAF's validator.
#[test]
fn every_obligation_makes_a_file() {
    let ledger = books();
    for period in [
        "2026-01", "2026-03", "2026-05", "2026-09", "2026-12", "2025-12",
    ] {
        let d = ledger.declaration_100(month(period)).unwrap();
        for r in &d.rows {
            let rows = [Obligation {
                deductible: if r.deducts { lei("30") } else { lei("0") },
                bonus: if r.reduces { lei("10") } else { lei("0") },
                ..Obligation {
                    due: r.due,
                    ..row(r.code, "100")
                }
            }];
            let xml = declaration_100_xml(&company(), &signer(), d.month, &rows).unwrap();
            dump(&format!("d100-{period}-{}.xml", r.code), &xml);
        }
    }
}

#[test]
fn typed_rows_stay_until_the_books_are_asked_for_again() {
    let mut ledger = first_quarter();
    let march = month("2026-03");
    let mut rows = ledger.declaration_100(march).unwrap().obligations();
    rows.iter_mut().find(|r| r.code == 103).unwrap().due_amount = lei("1500");
    let beer = rows.iter_mut().find(|r| r.code == 211).unwrap();
    (beer.due_amount, beer.deductible, beer.taken) = (lei("500"), lei("700"), true);
    // The same excise is paid a second time inside the month.
    rows.push(Obligation {
        due: Some(day("2026-03-12")),
        ..row(211, "80")
    });
    ledger.save_declaration_100(&user(), march, &rows).unwrap();

    let saved = ledger.declaration_100(march).unwrap();
    assert_eq!(
        taken(&saved),
        [
            (103, "1500.00".into(), "2026-04-25".into()),
            (211, "500.00".into(), "2026-04-25".into()),
            (211, "80.00".into(), "2026-03-12".into()),
        ]
    );
    assert_eq!(saved.rows.iter().filter(|r| r.typed).count(), 3);
    let xml = declaration_100_xml(&company(), &signer(), march, &saved.obligations()).unwrap();
    dump("d100-typed.xml", &xml);
    let text = String::from_utf8(xml).unwrap();
    // 1500 + 1500, 500 + 700 + 200 to give back, 80 + 80.
    assert!(text.contains("totalPlata_A=\"4560\""), "{text}");
    assert!(text.contains("suma_rest=\"200\""), "{text}");

    // The books again: with a question, because something was typed.
    let asking = Actor {
        confirmed: false,
        ..user()
    };
    assert!(matches!(
        ledger.refresh_declaration_100(&asking, march),
        Err(Error::Confirm(_))
    ));
    ledger.refresh_declaration_100(&user(), march).unwrap();
    assert_eq!(
        taken(&ledger.declaration_100(march).unwrap()),
        [(103, "1600.00".into(), "2026-04-25".into())]
    );
}

#[test]
fn a_proposal_that_is_deleted_stays_out() {
    let mut ledger = first_quarter();
    let march = month("2026-03");
    ledger.save_declaration_100(&user(), march, &[]).unwrap();
    let d = ledger.declaration_100(march).unwrap();
    assert!(taken(&d).is_empty());
    assert!(declaration_100_xml(&company(), &signer(), march, &d.obligations()).is_err());
}

#[test]
fn wrong_rows_are_refused() {
    let mut ledger = books();
    let march = month("2026-03");
    let on = |code, due: &str| Obligation {
        due: Some(day(due)),
        ..row(code, "10")
    };
    for (rows, what) in [
        (vec![row(999, "10")], "unknown code"),
        (vec![row(704, "10")], "not declared yet in March"),
        (vec![row(150, "10.50")], "not whole lei"),
        (vec![row(150, "-10")], "negative"),
        (vec![on(150, "2026-05-25")], "wrong day"),
        (vec![on(211, "2026-05-10")], "an excise outside the month"),
        (vec![row(150, "10"), row(150, "20")], "twice"),
        (
            vec![on(211, "2026-03-10"), on(211, "2026-03-10")],
            "an excise twice on one day",
        ),
        (
            vec![Obligation {
                deductible: lei("5"),
                ..row(150, "10")
            }],
            "nothing to deduct there",
        ),
        (
            vec![Obligation {
                bonus: lei("1"),
                ..row(121, "10")
            }],
            "no reduction after 2025",
        ),
        (
            vec![Obligation {
                deductible: lei("20"),
                ..row(504, "10")
            }],
            "more deductible than due",
        ),
    ] {
        assert!(
            ledger.save_declaration_100(&user(), march, &rows).is_err(),
            "{what}"
        );
        assert!(
            declaration_100_xml(&company(), &signer(), march, &rows).is_err(),
            "{what}"
        );
    }
}

/// Art. 132 (1): the tax withheld from rent, interest and prizes is declared for its month.
#[test]
fn the_tax_withheld_from_suppliers_is_proposed_by_kind_of_income() {
    let mut ledger = books();
    let mut account = |name: &str, kind: &str| {
        let person = Partner {
            name: name.into(),
            // An invented CNP with a right control digit.
            tax_code: "1960101410019".into(),
            tax_kind: kind.into(),
            ..Partner::default()
        };
        let saved = ledger
            .save_partner(&user(), PartnerKind::Supplier, None, &person)
            .unwrap();
        saved.account.unwrap().to_string()
    };
    let (rent, interest, prize) = (
        account("PROPRIETAR", "29"),
        account("CREDITOR", "09"),
        account("CASTIGATOR", "12"),
    );
    for (date, account, tax) in [
        ("2026-01-20", &rent, "80.40"),
        ("2026-01-25", &rent, "80.40"),
        ("2026-01-25", &interest, "16"),
        ("2026-02-10", &prize, "100"),
    ] {
        post(&mut ledger, date, "R", account, "446", tax);
    }
    assert_eq!(
        taken(&ledger.declaration_100(month("2026-01")).unwrap()),
        [
            (605, "16.00".into(), "2026-02-25".into()),
            (628, "161.00".into(), "2026-02-25".into()),
        ]
    );
    assert_eq!(
        taken(&ledger.declaration_100(month("2026-02")).unwrap()),
        [(608, "100.00".into(), "2026-03-25".into())]
    );
}

/// Art. 223 (1) a): the dividend of an owner from abroad has its own obligation. One who also
/// stands among the suppliers with a dividend is counted there, as on declaration 205.
#[test]
fn dividends_abroad_and_dividends_through_a_supplier() {
    const CNP: &str = "1960101410019";
    let mut ledger = books();
    for (name, country, code) in [("GAMMA", "DE", ""), ("POPESCU", "", CNP)] {
        let owner = Shareholder {
            name: name.into(),
            country: country.into(),
            tax_code: code.into(),
            share: "50".parse().unwrap(),
            ..Shareholder::default()
        };
        ledger.save_shareholder(&user(), None, &owner).unwrap();
    }
    post(&mut ledger, "2026-01-05", "1", "5121", "117", "10000");
    let dividend = NewDividend {
        number: "1".into(),
        date: day("2026-01-10"),
        year: 2025,
        total: lei("1000"),
        exempt: Vec::new(),
    };
    ledger.distribute_dividend(&user(), &dividend).unwrap();
    // 420 is the net of each one, after 16%.
    for account in ["457.0001", "457.0002"] {
        post(&mut ledger, "2026-01-20", "OP", account, "5121", "420");
    }
    let january = month("2026-01");
    let codes = |ledger: &Ledger| -> Vec<(u32, String)> {
        let d = ledger.declaration_100(january).unwrap();
        taken(&d).into_iter().map(|t| (t.0, t.1)).collect()
    };
    assert_eq!(
        codes(&ledger),
        [(604, "80.00".into()), (631, "80.00".into())]
    );
    let person = Partner {
        name: "POPESCU".into(),
        tax_code: CNP.into(),
        tax_kind: "08".into(),
        ..Partner::default()
    };
    let supplier = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &person)
        .unwrap();
    let account = supplier.account.unwrap().to_string();
    post(&mut ledger, "2026-01-21", "D", &account, "446", "80");
    assert_eq!(
        codes(&ledger),
        [(604, "80.00".into()), (631, "80.00".into())]
    );
}

/// Row 50 of declaration 101 follows declaration 100, also where its amount was typed, and
/// so does the next quarter (art. 41 (1)).
#[test]
fn a_typed_profit_tax_counts_in_the_next_quarter() {
    let mut ledger = first_quarter();
    let march = month("2026-03");
    ledger
        .save_declaration_100(&user(), march, &[row(103, "1000")])
        .unwrap();
    for number in 3..=6 {
        if number == 6 {
            ledger.close_tax(&user()).unwrap();
        } else {
            close(&mut ledger);
        }
    }
    assert_eq!(
        taken(&ledger.declaration_100(month("2026-06")).unwrap()),
        [(103, "600.00".into(), "2026-07-25".into())]
    );
}

/// Only `5503` goes to the single account. Every other budget account needs an order.
#[test]
fn each_budget_account_has_its_own_payment_order() {
    let ledger = first_quarter();
    let chosen = |code: &str, amount: &str| Chosen {
        code: code.into(),
        amount: Some(lei(amount)),
        due: None,
    };
    let orders = ledger
        .payment_orders_chosen(
            &company(),
            OrderSource::Declaration100,
            month("2026-03"),
            day("2026-04-20"),
            &[
                chosen("103", "1600"),
                chosen("150", "40"),
                chosen("211", "80"),
                chosen("755", "7"),
            ],
        )
        .unwrap();
    let amounts: Vec<String> = orders.iter().map(|o| o.amount.to_string()).collect();
    assert_eq!(amounts, ["1640.00", "80.00", "7.00"]);
    assert_eq!(orders[1].lines[0].budget, "20A140205X");
}

#[test]
fn declaration_710_takes_any_obligation() {
    let rows = [
        Correction {
            code: 628,
            due_initial: lei("100"),
            due: lei("120"),
            ..Correction::default()
        },
        Correction {
            code: 211,
            due_initial: lei("500"),
            due: lei("500"),
            deductible: lei("700"),
            ..Correction::default()
        },
    ];
    let xml = declaration_710_xml(&company(), &signer(), month("2026-03"), &rows).unwrap();
    dump("d710-any.xml", &xml);
    let text = String::from_utf8(xml).unwrap();
    assert!(text.contains("suma_rest_C=\"200\""), "{text}");
}

/// ANAF's form takes a return without the address and the names of who signs, which are typed
/// there. Each obligation has a row of its own, with what the official file holds.
#[test]
fn the_form_has_a_row_for_each_obligation() {
    let ledger = books();
    let mut lacking = company();
    lacking.address.clear();
    lacking.city.clear();
    lacking.county.clear();
    lacking.tax_code = "RO 1234567897".into();
    let rows = [
        row(604, "250"),
        row(620, "100"),
        Obligation {
            deductible: lei("30"),
            ..row(121, "100")
        },
    ];
    let march = month("2026-03");
    let refused = declaration_100_xml(&lacking, &Representative::default(), march, &rows);
    assert!(refused.is_err());

    let filled = ledger.form_100(&lacking, march, &rows).unwrap();
    dump("d100.xdp", filled.packet.as_bytes());
    assert_eq!(filled.form_name, "D100_1234567897_2026_03.pdf");
    assert_eq!(filled.packet_name, "D100.xdp");
    let packet = &filled.packet;
    assert!(packet.contains("<cif>1234567897</cif>"), "{packet}");
    assert!(packet.contains("<ADRESA></ADRESA>"), "{packet}");
    assert_eq!(packet.matches("<subB>").count(), 3);
    for amounts in [
        "persoanelor fizice</COD_IMP><SUMA01I>250</SUMA01I><SUMA02I>0</SUMA02I><SUMA03I>250</SUMA03I><SUMA04I></SUMA04I>",
        "patrimoniul personal</COD_IMP><SUMA01I>100</SUMA01I><SUMA02I>0</SUMA02I><SUMA03I>100</SUMA03I>",
        "cota 1% </COD_IMP><SUMA01I>100</SUMA01I><SUMA02I>30</SUMA02I><SUMA03I>70</SUMA03I>",
    ] {
        assert!(packet.contains(amounts), "{amounts}\n{packet}");
    }
    // The single account takes 604 and 121; the transfer of property has one of its own.
    assert!(
        packet.contains("<SUMA1>320</SUMA1><SUMA2>100</SUMA2>"),
        "{packet}"
    );

    let xml = declaration_100_xml(&company(), &signer(), march, &rows).unwrap();
    let xml = String::from_utf8(xml).unwrap();
    let references: Vec<&str> = xml
        .split("nr_evid=\"")
        .skip(1)
        .map(|rest| &rest[..23])
        .collect();
    assert_eq!(references.len(), 3);
    for reference in references {
        let field = format!("<NR_JUSTIFICATIV>{reference}</NR_JUSTIFICATIV>");
        assert!(packet.contains(&field), "{field}\n{packet}");
    }

    let nothing = ledger.form_100(&lacking, march, &[]).unwrap_err();
    assert!(nothing.to_string().contains("obligație"), "{nothing}");
    let early = ledger
        .form_100(&lacking, month("2025-03"), &rows)
        .unwrap_err();
    assert!(early.to_string().contains("formular"), "{early}");
}

/// The correction fills the form of declaration 100: what was declared beside what is right.
#[test]
fn the_form_of_a_correction_has_the_old_and_the_new_amounts() {
    let ledger = books();
    let correction = |code: u32, before: &str, after: &str| Correction {
        code,
        due_initial: lei(before),
        due: lei(after),
        ..Correction::default()
    };
    let rows = [
        correction(604, "1000", "1200"),
        correction(620, "300", "100"),
    ];
    let lacking = Company {
        address: String::new(),
        city: String::new(),
        county: String::new(),
        ..company()
    };
    let march = month("2026-03");
    assert!(declaration_710_xml(&lacking, &Representative::default(), march, &rows).is_err());

    let filled = ledger.form_710(&lacking, march, &rows).unwrap();
    dump("d710.xdp", filled.packet.as_bytes());
    assert_eq!(filled.form_name, "D100_1234567897_2026_03.pdf");
    assert_eq!(filled.packet_name, "D100.xdp");
    assert!(filled.form.url.contains("/D100_710_XML_"));
    let packet = &filled.packet;
    assert!(packet.contains("<tipD>2</tipD>"), "{packet}");
    assert_eq!(packet.matches("<subB>").count(), 2);
    for amounts in [
        "distribuite persoanelor fizice</COD_IMP><SUMA01I>1000</SUMA01I><SUMA02I>0</SUMA02I><SUMA03I>1000</SUMA03I><SUMA01C>1200</SUMA01C><SUMA02C>0</SUMA02C><SUMA03C>1200</SUMA03C>",
        "patrimoniul personal</COD_IMP><SUMA01I>300</SUMA01I><SUMA02I>0</SUMA02I><SUMA03I>300</SUMA03I><SUMA01C>100</SUMA01C><SUMA02C>0</SUMA02C><SUMA03C>100</SUMA03C>",
    ] {
        assert!(packet.contains(amounts), "{amounts}\n{packet}");
    }
    // The totals are those of the right amounts.
    assert!(
        packet.contains("<SUMA1>1200</SUMA1><SUMA2>100</SUMA2>"),
        "{packet}"
    );

    let nothing = ledger.form_710(&lacking, march, &[]).unwrap_err();
    assert!(nothing.to_string().contains("corecție"), "{nothing}");
}
