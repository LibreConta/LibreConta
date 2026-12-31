//! The drafts that go with the yearly statements.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::company;
use common::{closed_january, day, user};
use libreconta_core::shareholder::Shareholder;
use libreconta_core::statement_documents::Paper;
use libreconta_core::statements::{EntityType, GeneralData};

#[test]
fn the_papers_carry_the_figures_and_the_beneficial_owners_at_the_year_end() {
    let mut ledger = closed_january();
    let owner = Shareholder {
        name: "ASOCIAT".into(),
        first_name: "UNIC".into(),
        tax_code: "1800101221144".into(),
        share: "100".parse().unwrap(),
        shares: 20,
        ..Shareholder::default()
    };
    ledger.save_shareholder(&user(), None, &owner).unwrap();
    let data = GeneralData {
        administrator: "Popescu Ion".into(),
        average_employees: Some(2),
        ..GeneralData::default()
    };
    ledger.save_general_data(&user(), &data).unwrap();
    let paper = |paper, end, entity| {
        ledger
            .statement_paper(&company(), paper, day(end), Some(entity))
            .map(|d| d.body)
    };
    for kind in [
        Paper::Responsibility,
        Paper::Inactivity,
        Paper::Administrator,
        Paper::Meeting,
        Paper::Distribution,
        Paper::Owners,
    ] {
        let body = paper(kind, "2026-12-31", EntityType::Small).unwrap();
        assert!(body.contains("EXEMPLU"), "{kind:?}");
        assert!(body.contains("Popescu Ion"), "{kind:?}: {body}");
    }
    // January made 500.
    let meeting = paper(Paper::Meeting, "2026-12-31", EntityType::Small).unwrap();
    assert!(meeting.contains("profit de 500.00 lei"), "{meeting}");
    assert!(meeting.contains("Beneficiarii reali"));
    assert!(
        meeting.contains("ASOCIAT UNIC, 100.00%, semnătura"),
        "{meeting}"
    );
    assert!(!meeting.contains("Capital social"), "{meeting}");
    let mut firm = company();
    firm.share_capital = "200".into();
    let named = ledger
        .statement_paper(
            &firm,
            Paper::Meeting,
            day("2026-12-31"),
            Some(EntityType::Small),
        )
        .unwrap();
    assert!(
        named.body.contains("Capital social: 200 lei"),
        "{}",
        named.body
    );
    let interim = paper(Paper::Meeting, "2026-06-30", EntityType::Small).unwrap();
    assert!(!interim.contains("Beneficiarii reali"));
    // The legal reserve is 5% of the profit while the capital allows.
    let proposal = paper(Paper::Distribution, "2026-12-31", EntityType::Small).unwrap();
    assert!(
        proposal.contains("limita a 20% din capital: 25.00 lei"),
        "{proposal}"
    );
}
