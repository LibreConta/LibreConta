//! The income tax withheld from suppliers who are persons: the purchase, its undoing, the
//! declarations 205 and 100, and the shareholder who becomes a supplier. The amounts of the
//! purchases are those of the reference program; the CNP are invented.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, signed_books};
use common::payroll::{hire, popescu};
use common::{books, day, dump, header, lei, line, payment, post, sym, unpaid, user, validated};
use libreconta_core::Error;
use libreconta_core::d100::declaration_100_xml;
use libreconta_core::d205::d205_xml;
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::employee::{Contract, Employee};
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::payroll_setup::Representative;
use libreconta_core::period::Month;
use libreconta_core::shareholder::{NewDividend, Shareholder};

const ION: &str = "1960101410019";
const ANA: &str = "2900202410018";
const DAN: &str = "1800101221144";

fn month(text: &str) -> Month {
    text.parse().unwrap()
}

fn signer() -> Representative {
    Representative {
        name: "POPESCU".into(),
        first_name: "ION".into(),
        function: "Administrator".into(),
    }
}

fn person(ledger: &mut Ledger, name: &str, cnp: &str, kind: &str) -> Partner {
    let person = Partner {
        name: name.into(),
        tax_code: cnp.into(),
        tax_kind: kind.into(),
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &person)
        .unwrap()
}

fn free(price: &str, account: &str) -> NewLine {
    NewLine {
        rate: Some("0".parse().unwrap()),
        ..line("1", price, account)
    }
}

/// A purchase without VAT, validated: its id and the messages.
fn buy(
    ledger: &mut Ledger,
    from: i64,
    number: &str,
    date: &str,
    price: &str,
) -> (i64, Vec<String>) {
    let id = common::draft(
        ledger,
        &header(Direction::In, number, from, date),
        &[free(price, "628")],
    );
    let report = ledger.validate_documents(&user(), &[id]).unwrap();
    (id, report.warnings)
}

fn booked(ledger: &Ledger, id: i64) -> Vec<String> {
    ledger
        .document_entries(id)
        .unwrap()
        .iter()
        .map(|e| format!("{} {} {}", e.credit, e.amount, e.explanation))
        .collect()
}

/// `kind base tax distributed paid` of each row of declaration 205.
fn d205(ledger: &mut Ledger, year: i32) -> Vec<String> {
    let rows = ledger.refresh_d205(&user(), year).unwrap();
    rows.iter()
        .map(|r| {
            format!(
                "{} {} {} {} {}",
                r.kind, r.base, r.tax, r.distributed, r.paid
            )
        })
        .collect()
}

fn d100(ledger: &Ledger, period: &str) -> Vec<(u32, String)> {
    let d = ledger.declaration_100(month(period)).unwrap();
    let taken = d.rows.iter().filter(|r| r.taken);
    taken.map(|r| (r.code, r.due_amount.to_string())).collect()
}

/// 1 000 lei at 10%: 100 tax, 900 unpaid. Declaration 205 has nature 16 with the base
/// 1 000 and the tax 100, declaration 100 the obligation 690.
#[test]
fn a_purchase_from_a_person_withholds_the_tax() {
    let mut ledger = signed_books();
    let ion = person(&mut ledger, "POPESCU ION", ION, "other10");
    let account = ion.account.clone().unwrap();
    let (id, said) = buy(&mut ledger, ion.id, "T1", "2026-03-10", "1000");
    assert_eq!(
        said,
        [
            "T1: POPESCU ION obține venituri din alte surse. S-a reținut impozitul de 10%, 100.00 \
          lei. Rest de plată: 900.00 lei"
        ]
    );
    assert_eq!(unpaid(&ledger, id), "900.00");
    assert_eq!(
        booked(&ledger, id)[1],
        "446.CV 100.00 Impozit 10% POPESCU ION"
    );
    let notes = ledger
        .entries(day("2026-03-10"), day("2026-03-10"))
        .unwrap();
    assert!(notes.iter().any(|e| e.debit == account
        && e.credit == sym("446.CV")
        && e.amount == lei("100")
        && e.document == "T1"));
    assert_eq!(d205(&mut ledger, 2026), ["16 1000.00 100.00 0.00 0.00"]);
    assert_eq!(d100(&ledger, "2026-03"), [(690, "100.00".to_owned())]);

    // Undone and validated again, with the payment of all that is left.
    ledger.devalidate_document(&user(), id, false).unwrap();
    assert!(booked(&ledger, id).is_empty());
    assert!(d205(&mut ledger, 2026).is_empty() && d100(&ledger, "2026-03").is_empty());
    ledger.validate_documents(&user(), &[id]).unwrap();
    ledger
        .pay(&user(), id, &payment("2026-03-11", "5311", "900"))
        .unwrap();
    assert_eq!(unpaid(&ledger, id), "0.00");
    assert_eq!(common::balance(&ledger, account.as_str()), "0.00");
    assert_eq!(d205(&mut ledger, 2026), ["16 1000.00 100.00 0.00 0.00"]);
}

/// Every type with 1 000 lei, and the declarations of all of them for ANAF's validator.
#[test]
fn every_kind_of_income_reaches_its_declaration() {
    let mut ledger = signed_books();
    for (number, (kind, cnp, left, accounts)) in [
        ("waste_metal", ION, "880.00", "447.PF 446.PF"),
        ("waste", ANA, "980.00", "447.PF"),
        ("lease", ANA, "920.00", "446.ARENDA"),
        ("prize", ION, "960.00", "446.PREMII"),
        ("dividend", ION, "840.00", "446.DIV"),
        ("tips", ION, "900.00", "446.BCS"),
        ("rent", ION, "920.00", "446.CHIRII"),
        ("other10", DAN, "900.00", "446.CV"),
        ("other16", ANA, "840.00", "446.AS"),
    ]
    .into_iter()
    .enumerate()
    {
        let from = person(&mut ledger, &format!("FURNIZOR {kind}"), cnp, kind).id;
        let (id, said) = buy(
            &mut ledger,
            from,
            &format!("T{number}"),
            "2026-03-10",
            "1000",
        );
        assert_eq!(unpaid(&ledger, id), left, "{kind}");
        assert_eq!(said.len(), 1, "{kind}");
        let taxes: Vec<String> = booked(&ledger, id)[1..]
            .iter()
            .map(|e| e.split(' ').next().unwrap().to_owned())
            .collect();
        assert_eq!(taxes.join(" "), accounts, "{kind}");
    }
    // Waste is not taxed (art. 62 f)) and lease is on declaration 112 (art. 132 (2)).
    assert_eq!(
        d205(&mut ledger, 2026),
        [
            "08 1000.00 160.00 1000.00 0.00",
            "12 400.00 40.00 0.00 0.00",
            "16 1000.00 100.00 0.00 0.00",
            "16 1000.00 160.00 0.00 0.00",
            "16 1000.00 100.00 0.00 0.00",
            "28 1000.00 100.00 0.00 0.00",
            "29 800.00 80.00 0.00 0.00",
        ]
        .map(String::from)
    );
    let mut taxes = d100(&ledger, "2026-03");
    taxes.sort();
    // The dividend is not paid, so its tax waits (art. 97 (7)).
    assert_eq!(
        taxes,
        [(608, "40.00"), (628, "80.00"), (690, "460.00")].map(|(c, m)| (c, m.to_owned()))
    );
    let march = ledger.declaration_100(month("2026-03")).unwrap();
    assert!(
        march
            .notices
            .iter()
            .any(|n| n.contains("80.00 lei") && n.contains("D112") && n.contains("132 alin. (2)"))
    );
    assert_eq!(d100(&ledger, "2026-12"), [(604, "160.00".to_owned())]);
    let xml = declaration_100_xml(&company(), &signer(), march.month, &march.obligations());
    dump("d100-withheld.xml", &xml.unwrap());
    let rows = ledger.d205_rows(2026).unwrap();
    let xml = d205_xml(&company(), &signer(), 2026, &rows).unwrap();
    dump("d205-withheld.xml", &xml);
}

/// Whole lei, a prize under 600 lei and a storno.
#[test]
fn the_amounts_are_whole_lei_and_a_storno_gives_them_back() {
    let mut ledger = books();
    let ion = person(&mut ledger, "ION", ION, "other10").id;
    let metal = person(&mut ledger, "ANA", ANA, "waste_metal").id;
    let prize = person(&mut ledger, "DAN", DAN, "prize").id;
    let (id, _) = buy(&mut ledger, ion, "A", "2026-03-10", "1005.55");
    assert_eq!(unpaid(&ledger, id), "904.55");
    let (waste, _) = buy(&mut ledger, metal, "B", "2026-03-10", "1027.55");
    assert_eq!(unpaid(&ledger, waste), "903.55");
    let (small, said) = buy(&mut ledger, prize, "C", "2026-03-10", "500");
    assert_eq!(unpaid(&ledger, small), "500.00");
    assert!(said[0].contains("Nu se datorează impozit"), "{said:?}");
    assert_eq!(booked(&ledger, small).len(), 1);
    assert_eq!(d205(&mut ledger, 2026).len(), 2);

    let back = ledger
        .storno_document(&user(), id, day("2026-04-02"))
        .unwrap()
        .id;
    ledger.validate_documents(&user(), &[back]).unwrap();
    assert_eq!(booked(&ledger, back)[1], "446.CV -101.00 Impozit 10% ION");
    assert_eq!(common::balance(&ledger, "446.CV"), "0.00");
    assert_eq!(d205(&mut ledger, 2026).len(), 1);
    let april = ledger.declaration_100(month("2026-04")).unwrap();
    assert!(april.notices.iter().any(|n| n.contains("710")));
}

/// A code of declaration 205, chosen before the list had types, keeps its meaning: the tax
/// is booked by hand. A text that is not in the list asks for a choice.
#[test]
fn an_old_code_is_not_withheld_and_an_unknown_one_is_named() {
    let mut ledger = books();
    let old = person(&mut ledger, "ION", ION, "29");
    let (id, said) = buy(&mut ledger, old.id, "A", "2026-03-10", "1000");
    assert!(said.is_empty(), "{said:?}");
    assert_eq!(unpaid(&ledger, id), "1000.00");
    let account = old.account.unwrap().to_string();
    post(&mut ledger, "2026-03-10", "I", &account, "446", "80");
    assert_eq!(d205(&mut ledger, 2026), ["29 800.00 80.00 0.00 0.00"]);
    assert_eq!(d100(&ledger, "2026-03"), [(628, "80.00".to_owned())]);

    // The type chosen in the middle of the year: both purchases on one row.
    let typed = Partner {
        tax_kind: "rent".into(),
        ..ledger.partners(PartnerKind::Supplier).unwrap().remove(0)
    };
    ledger
        .save_partner(&user(), PartnerKind::Supplier, Some(typed.id), &typed)
        .unwrap();
    buy(&mut ledger, typed.id, "B", "2026-04-10", "1000");
    assert_eq!(d205(&mut ledger, 2026), ["29 1600.00 160.00 0.00 0.00"]);
    assert_eq!(d100(&ledger, "2026-04"), [(628, "80.00".to_owned())]);

    let odd = person(&mut ledger, "ANA", ANA, "7").id;
    let (id, said) = buy(&mut ledger, odd, "C", "2026-03-10", "1000");
    assert!(said[0].contains("alegeți din listă"), "{said:?}");
    assert_eq!(unpaid(&ledger, id), "1000.00");
}

/// The lease of a person with a contract is taxed by the screen of leases.
#[test]
fn a_lease_contract_is_not_taxed_twice() {
    let mut ledger = books();
    let worker = Employee {
        contract: Contract::Lease,
        cnp: ION.into(),
        ..popescu("1000")
    };
    hire(&mut ledger, &worker);
    let ion = person(&mut ledger, "ION", ION, "lease").id;
    let (id, said) = buy(&mut ledger, ion, "A", "2026-03-10", "1000");
    assert!(said[0].contains("contract de arendă"), "{said:?}");
    assert_eq!(unpaid(&ledger, id), "1000.00");
    let march = ledger.declaration_100(month("2026-03")).unwrap();
    assert!(march.notices.is_empty(), "{:?}", march.notices);
}

fn owner(ledger: &mut Ledger, name: &str, cnp: &str, legal: bool) -> Shareholder {
    let owner = Shareholder {
        name: name.into(),
        first_name: if legal { "" } else { "UNIC" }.into(),
        tax_code: cnp.into(),
        share: "50".parse().unwrap(),
        legal_person: legal,
        ..Shareholder::default()
    };
    ledger.save_shareholder(&user(), None, &owner).unwrap()
}

/// `Acționari` and the supplier made from it share the account 457: one dividend decided
/// there and one bought are one row of declaration 205, and the tax is declared once.
#[test]
fn a_shareholder_becomes_a_supplier_without_a_second_tax() {
    let mut ledger = signed_books();
    let person = owner(&mut ledger, "ASOCIAT", ION, false);
    let firm = owner(&mut ledger, "ALFA SRL", "98765438", true);
    assert!(ledger.lacks_supplier(person.id).unwrap());
    assert!(!ledger.lacks_supplier(firm.id).unwrap());
    let supplier = ledger.add_shareholder_supplier(&user(), person.id).unwrap();
    assert_eq!(
        (
            supplier.name.as_str(),
            supplier.tax_code.as_str(),
            supplier.tax_kind.as_str()
        ),
        ("ASOCIAT UNIC", ION, "dividend")
    );
    assert_eq!(supplier.account, person.dividend_account);
    assert!(!ledger.lacks_supplier(person.id).unwrap());
    assert!(matches!(
        ledger.add_shareholder_supplier(&user(), person.id),
        Err(Error::Refused(_))
    ));

    post(&mut ledger, "2026-01-05", "1", "5121", "117", "10000");
    let dividend = NewDividend {
        number: "1".into(),
        date: day("2026-02-10"),
        year: 2025,
        total: lei("2000"),
        exempt: Vec::new(),
    };
    ledger.distribute_dividend(&user(), &dividend).unwrap();
    assert_eq!(d205(&mut ledger, 2026), ["08 1000.00 160.00 1000.00 0.00"]);
    let account = supplier.account.unwrap().to_string();
    post(&mut ledger, "2026-03-02", "OP", &account, "5121", "840");
    assert_eq!(d100(&ledger, "2026-02"), []);
    assert_eq!(d100(&ledger, "2026-03"), [(604, "160.00".to_owned())]);

    // One more through a purchase: a question first, because this year has one.
    let id = common::draft(
        &mut ledger,
        &header(Direction::In, "D2", supplier.id, "2026-04-10"),
        &[free("500", "117")],
    );
    let asking = Actor {
        confirmed: false,
        ..user()
    };
    assert!(matches!(
        ledger.validate_documents(&asking, &[id]),
        Err(Error::Confirm(_))
    ));
    ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(unpaid(&ledger, id), "420.00");
    assert_eq!(
        d205(&mut ledger, 2026),
        ["08 1500.00 240.00 1500.00 1000.00"]
    );
    assert_eq!(d100(&ledger, "2026-04"), []);
    ledger
        .pay(&user(), id, &payment("2026-05-04", "5121", "420"))
        .unwrap();
    assert_eq!(d100(&ledger, "2026-05"), [(604, "80.00".to_owned())]);
    // The company owes the rest of its own dividend, with the obligation 150.
    assert_eq!(d100(&ledger, "2026-12"), [(150, "160.00".to_owned())]);

    // A second decision, after the taxes have their own accounts, goes to the same one.
    let next = NewDividend {
        number: "2".into(),
        date: day("2026-06-10"),
        ..dividend
    };
    ledger.distribute_dividend(&user(), &next).unwrap();
    assert_eq!(common::balance(&ledger, "446.DIV"), "-400.00");
    let rows = ledger.refresh_d205(&user(), 2026).unwrap();
    let xml = d205_xml(&company(), &signer(), 2026, &rows).unwrap();
    dump("d205-shareholder-supplier.xml", &xml);
}

/// Interim dividends are written by hand (463 = 457) and the supplier declares them.
#[test]
fn a_dividend_written_by_hand_is_declared_through_the_supplier() {
    let mut ledger = books();
    let person = owner(&mut ledger, "ASOCIAT", ION, false);
    let supplier = ledger.add_shareholder_supplier(&user(), person.id).unwrap();
    let account = supplier.account.unwrap().to_string();
    post(&mut ledger, "2026-06-10", "H", "463", &account, "1000");
    post(&mut ledger, "2026-06-10", "H", &account, "446", "160");
    post(&mut ledger, "2026-06-20", "OP", &account, "5121", "420");
    assert_eq!(
        d205(&mut ledger, 2026),
        ["08 1000.00 160.00 1000.00 500.00"]
    );
    assert_eq!(d100(&ledger, "2026-06"), [(604, "160.00".to_owned())]);
}

/// A supplier with a tax code of a company has no tax type.
#[test]
fn a_company_supplier_is_never_withheld() {
    let mut ledger = books();
    let firm = person(&mut ledger, "ALFA SRL", "98765438", "other10");
    assert_eq!(firm.tax_kind, "");
    let id = validated(
        &mut ledger,
        &header(Direction::In, "A", firm.id, "2026-03-10"),
        &[free("1000", "628")],
    );
    assert_eq!(unpaid(&ledger, id), "1000.00");
}

/// The tax of a purchase in a currency is left to the user, who is told.
#[test]
fn a_purchase_in_a_currency_says_that_nothing_is_withheld() {
    let mut ledger = books();
    let rate = "5.0000".parse().unwrap();
    ledger
        .save_exchange_rate(&user(), "EUR", day("2026-03-09"), rate)
        .unwrap();
    let ion = person(&mut ledger, "ION", ION, "other10").id;
    let head = FxHeader {
        header: header(Direction::In, "A", ion, "2026-03-10"),
        currency: "EUR".into(),
        rate: None,
        reception_rate: None,
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let id = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    let new = NewFxLine {
        line: free("100", "628"),
        ..NewFxLine::default()
    };
    ledger.save_fx_line(&user(), id, None, &new).unwrap();
    let said = ledger.validate_documents(&user(), &[id]).unwrap().warnings;
    assert!(said.iter().any(|w| w.contains("în valută")), "{said:?}");
    assert_eq!(unpaid(&ledger, id), "500.00");
    assert!(d100(&ledger, "2026-03").is_empty());
}
