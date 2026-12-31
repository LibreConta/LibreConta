//! February of the recorded session of the reference program, up to the end of its trade part.

use libreconta_core::document::{Deductibility, Direction, DocumentHeader, NewLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::treasury::NewPayment;

use super::{closed_january, day, header, lei, sym, user, validated};

fn partner(ledger: &mut Ledger, kind: PartnerKind, name: &str, tax_code: &str, days: u32) -> i64 {
    let partner = Partner {
        name: name.into(),
        tax_code: tax_code.into(),
        due_days: days,
        ..Partner::default()
    };
    let saved = ledger.save_partner(&user(), kind, None, &partner).unwrap();
    assert_eq!(saved.code, "00001");
    saved.id
}

fn line(name: &str, unit: &str, quantity: &str, price: &str, account: &str) -> NewLine {
    NewLine {
        name: name.into(),
        unit: unit.into(),
        rate: Some("21".parse().unwrap()),
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        account: Some(sym(account)),
        ..NewLine::default()
    }
}

fn payment(date: &str, amount: &str, number: &str) -> NewPayment {
    NewPayment {
        date: day(date),
        account: sym("5121"),
        amount: lei(amount),
        number: number.into(),
    }
}

/// The session in the order in which it was recorded.
pub fn february() -> Ledger {
    let mut ledger = closed_january();
    let supplier = partner(
        &mut ledger,
        PartnerKind::Supplier,
        "FURNIZOR UNU",
        "RO1235",
        30,
    );
    let customer = partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT UNU",
        "RO1243",
        0,
    );

    let fuel = NewLine {
        deductibility: Deductibility::Half,
        ..line("MOTORINA", "LITRI", "1", "200", "6022")
    };
    let guard = line("SERVICII PAZA", "BUC", "3", "33.3333", "628");
    let header_ff10 = header(Direction::In, "FF10", supplier, "2026-02-05");
    let ff10 = validated(&mut ledger, &header_ff10, &[guard, fuel]);
    let saved = ledger.document(ff10).unwrap();
    assert_eq!(saved.internal, Some(1));
    assert_eq!(saved.header.due, Some(day("2026-03-07")));
    ledger
        .pay(&user(), ff10, &payment("2026-02-10", "100.00", "OP1"))
        .unwrap();
    ledger.devalidate_document(&user(), ff10, false).unwrap();
    ledger.validate_documents(&user(), &[ff10]).unwrap();

    let header_sale = header(Direction::Out, "", customer, "2026-02-12");
    let goods = line("MARFA X", "BUC", "10", "25.55", "707");
    let sale = validated(&mut ledger, &header_sale, &[goods]);
    let saved = ledger.document(sale).unwrap();
    assert_eq!(saved.header.number, "1");
    assert_eq!(saved.header.due, Some(day("2026-02-12")));
    let receipt = ledger.payment_defaults(sale, day("2026-03-03")).unwrap();
    assert_eq!(
        (
            receipt.account.as_str(),
            receipt.amount,
            receipt.number.as_str()
        ),
        ("5311", lei("309.16"), "1")
    );
    assert_eq!(receipt.date, day("2026-02-12"), "the date of the sale");
    ledger.pay(&user(), sale, &receipt).unwrap();

    for (number, kind, date, account) in [
        ("FT1", "T", "2026-02-11", "371"),
        ("AV1", "A", "2026-02-12", "371"),
        ("BC1", "B", "2026-02-13", "6028"),
        ("NI1", "I", "2026-02-14", "628"),
        ("NP1", "P", "2026-02-15", "628"),
        ("TI1", "", "2026-02-16", "628"),
    ] {
        let header = DocumentHeader {
            kind: kind.into(),
            cash_vat: number == "TI1",
            ..header(Direction::In, number, supplier, date)
        };
        let one = line("ARTICOL", "BUC", "1", "100", account);
        let id = validated(&mut ledger, &header, &[one]);
        if number == "TI1" {
            ledger
                .pay(&user(), id, &payment("2026-02-20", "60.50", "TI1"))
                .unwrap();
        }
    }
    ledger
}
