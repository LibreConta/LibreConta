//! The column `Auto` of the journal register: X for what a document or a step made, I for
//! the closing of VAT and of income and expenses, nothing for what was typed.
#![allow(clippy::unwrap_used)]

mod common;

use common::{books, day, draft, header, line, post, supplier, user};
use libreconta_core::document::Direction;

#[test]
fn every_entry_says_what_made_it() {
    let mut ledger = books();
    post(&mut ledger, "2026-01-10", "1", "4111", "707", "100");
    let partner = supplier(&mut ledger);
    let purchase = header(Direction::In, "F1", partner, "2026-01-12");
    let id = draft(&mut ledger, &purchase, &[line("1", "200", "628")]);
    ledger.validate_documents(&user(), &[id]).unwrap();
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_result(&user()).unwrap();

    let journal = ledger
        .journal_register(day("2026-01-01"), day("2026-01-31"), None, false)
        .unwrap();
    let marks = |debit: &str, credit: &str| {
        let found = journal.iter().find(|l| {
            l.entry.debit.as_str().starts_with(debit) && l.entry.credit.as_str().starts_with(credit)
        });
        found.unwrap().auto.clone()
    };
    assert_eq!(marks("4111", "707"), "");
    assert_eq!(marks("628", "401"), "A");
    assert_eq!(marks("4426", "401"), "A");
    assert_eq!(marks("121", "628"), "I");
    assert!(
        journal
            .iter()
            .filter(|l| l.entry.credit.as_str() == "4426")
            .all(|l| l.auto == "I")
    );
}
