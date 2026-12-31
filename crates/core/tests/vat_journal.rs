//! What the VAT journals show beside their columns.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{march, rated, signed_books};
use common::{day, header, lei, user, validated};
use libreconta_core::document::{Direction, DocumentHeader};

#[test]
fn cash_vat_shows_what_is_not_paid_yet_and_rows_name_their_partner() {
    let mut ledger = signed_books();
    let partners = march(&mut ledger);
    let cash = DocumentHeader {
        cash_vat: true,
        ..header(Direction::In, "CASH", partners.supplier, "2026-03-21")
    };
    let id = validated(&mut ledger, &cash, &[rated("100", "628", "21")]);
    ledger
        .pay(&user(), id, &common::payment("2026-03-22", "5121", "60.50"))
        .unwrap();
    ledger
        .pay(&user(), id, &common::payment("2026-04-02", "5121", "24.20"))
        .unwrap();
    let journal = |ledger: &libreconta_core::ledger::Ledger, from, to| {
        ledger
            .vat_journal(Direction::In, day(from), day(to))
            .unwrap()
            .rows
            .into_iter()
            .find(|r| r.number == "CASH")
            .unwrap()
    };
    let march = journal(&ledger, "2026-03-01", "2026-03-31");
    let unpaid = march.unpaid.unwrap();
    assert_eq!(
        (unpaid.total, unpaid.base, unpaid.vat),
        (lei("60.50"), lei("50"), lei("10.50"))
    );
    assert_eq!(march.tax_code, "RO1235");
    // The next month keeps the document while a part is unpaid.
    let april = journal(&ledger, "2026-04-01", "2026-04-30");
    assert_eq!(april.unpaid.unwrap().total, lei("36.30"));
    assert_eq!(april.paid.unwrap().vat, lei("4.20"));
}

/// Return 300 after the VAT closing: what the books say and what the return says.
fn closed_return(ledger: &mut libreconta_core::ledger::Ledger, month: &str) -> (i64, i64, i64) {
    ledger.close_vat(&user(), false).unwrap();
    let data = ledger.return_300(month.parse().unwrap()).unwrap();
    let vat = |row: &str| {
        data.rows
            .iter()
            .find(|r| r.row == row)
            .and_then(|r| r.vat)
            .unwrap_or(0)
    };
    (vat("30"), vat("36"), vat("37"))
}

#[test]
fn a_reverse_charge_by_hand_is_neutral() {
    let mut ledger = common::books();
    common::post(&mut ledger, "2026-01-10", "1", "4426", "4427", "100");
    // Deducted and collected 100, nothing to pay or to ask back.
    assert_eq!(closed_return(&mut ledger, "2026-01"), (100, 0, 0));
    for account in ["4426", "4427", "4423", "4424"] {
        assert_eq!(common::balance(&ledger, account), "0.00", "{account}");
    }
}

#[test]
fn vat_taken_back_by_hand_lowers_what_is_deducted() {
    let mut ledger = common::books();
    common::post(&mut ledger, "2026-01-05", "1", "371", "401", "1000");
    common::post(&mut ledger, "2026-01-05", "1", "4426", "401", "210");
    common::post(&mut ledger, "2026-01-06", "2", "4111", "707", "2000");
    common::post(&mut ledger, "2026-01-06", "2", "4111", "4427", "420");
    common::post(&mut ledger, "2026-01-07", "3", "635", "4426", "50");
    // 160 deducted, 260 to pay, as account 4423 says.
    assert_eq!(closed_return(&mut ledger, "2026-01"), (160, 0, 260));
    assert_eq!(common::balance(&ledger, "4423"), "-260.00");
    for account in ["4426", "4427", "4424"] {
        assert_eq!(common::balance(&ledger, account), "0.00", "{account}");
    }
}
