//! A company with a signer, and a month with sales and purchases of several kinds, for the
//! tests of the tax files. With `FISCAL_XML_DIR` set, the files are also written there so
//! that ANAF's own validators can check them outside the tests.

use libreconta_core::company::Company;
use libreconta_core::declaration::XmlFile;
use libreconta_core::document::{Deductibility, Direction, DocumentHeader, NewLine};
use libreconta_core::fiscal::Declarant;
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::{Partner, PartnerKind};

use super::{books, header, line, user, validated};

pub fn company() -> Company {
    Company {
        name: "EXEMPLU & FIII SRL".into(),
        tax_code: "98765438".into(),
        trade_register: "J12/100/2020".into(),
        county: "Cluj".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. Memorandumului nr. 1".into(),
        iban_1: "RO49 AAAA 1B31 0075 9384 0000".into(),
        bank_1: "Banca Exemplu".into(),
        caen: "6201".into(),
        ..Company::default()
    }
}

/// Keeps a copy of a file for the outside check.
pub fn keep(name: &str, file: &XmlFile) {
    if let Ok(folder) = std::env::var("FISCAL_XML_DIR") {
        std::fs::write(format!("{folder}/{name}.xml"), &file.xml).unwrap();
    }
}

pub fn signed_books() -> Ledger {
    let mut ledger = books();
    let declarant = Declarant {
        last_name: "Popescu".into(),
        first_name: "Ion".into(),
        function: "Administrator".into(),
        phone: "0264000000".into(),
        email: "office@exemplu.ro".into(),
    };
    ledger.save_declarant(&user(), &declarant).unwrap();
    ledger
}

pub fn partner(
    ledger: &mut Ledger,
    kind: PartnerKind,
    name: &str,
    tax_code: &str,
    country: &str,
) -> i64 {
    let partner = Partner {
        name: name.into(),
        tax_code: tax_code.into(),
        country: country.into(),
        county: if country == "RO" { "CJ" } else { "" }.into(),
        city: "Cluj-Napoca".into(),
        address: "Str. B 2".into(),
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), kind, None, &partner)
        .unwrap()
        .id
}

pub fn document(
    ledger: &mut Ledger,
    direction: Direction,
    kind: &str,
    number: &str,
    partner: i64,
    date: &str,
    lines: &[NewLine],
) -> i64 {
    let head = DocumentHeader {
        kind: kind.into(),
        ..header(direction, number, partner, date)
    };
    validated(ledger, &head, lines)
}

pub fn rated(value: &str, account: &str, rate: &str) -> NewLine {
    NewLine {
        rate: Some(rate.parse().unwrap()),
        ..line("1", value, account)
    }
}

pub struct Partners {
    pub supplier: i64,
    pub customer: i64,
    pub person: i64,
    pub german_supplier: i64,
    pub french_customer: i64,
    pub small_supplier: i64,
}

/// March 2026: domestic sales and purchases at several rates, a reverse charge, a sale
/// outside VAT rows, cash VAT, and trade with other member states.
pub fn march(ledger: &mut Ledger) -> Partners {
    use Direction::{In, Out};
    let partners = Partners {
        supplier: partner(
            ledger,
            PartnerKind::Supplier,
            "FURNIZOR UNU",
            "RO1235",
            "RO",
        ),
        customer: partner(ledger, PartnerKind::Customer, "CLIENT UNU", "RO1243", "RO"),
        person: partner(ledger, PartnerKind::Customer, "POPESCU ION", "", "RO"),
        german_supplier: partner(
            ledger,
            PartnerKind::Supplier,
            "LIEFERANT GMBH",
            "DE136695976",
            "DE",
        ),
        french_customer: partner(
            ledger,
            PartnerKind::Customer,
            "CLIENT SARL",
            "FR40303265045",
            "FR",
        ),
        small_supplier: partner(
            ledger,
            PartnerKind::Supplier,
            "NEPLATITOR SRL",
            "1243",
            "RO",
        ),
    };
    let p = &partners;
    let half = NewLine {
        deductibility: Deductibility::Half,
        ..rated("200", "6022", "21")
    };
    document(
        ledger,
        In,
        "",
        "M1",
        p.supplier,
        "2026-03-05",
        &[rated("1000", "371", "21"), rated("100", "628", "11"), half],
    );
    document(
        ledger,
        In,
        "T",
        "T1",
        p.supplier,
        "2026-03-06",
        &[rated("300", "371", "21")],
    );
    document(
        ledger,
        In,
        "",
        "OLD",
        p.supplier,
        "2026-03-07",
        &[rated("100", "628", "9")],
    );
    document(
        ledger,
        In,
        "",
        "N1",
        p.small_supplier,
        "2026-03-08",
        &[rated("70", "628", "0")],
    );
    document(
        ledger,
        In,
        "T",
        "EU1",
        p.german_supplier,
        "2026-03-12",
        &[rated("500", "371", "21"), rated("100", "628", "21")],
    );
    document(
        ledger,
        Out,
        "",
        "1",
        p.customer,
        "2026-03-13",
        &[rated("4000", "707", "21"), rated("200", "704", "11")],
    );
    document(
        ledger,
        Out,
        "",
        "2",
        p.person,
        "2026-03-14",
        &[rated("50", "707", "21")],
    );
    document(
        ledger,
        Out,
        "T",
        "3",
        p.customer,
        "2026-03-15",
        &[rated("800", "707", "21")],
    );
    document(
        ledger,
        Out,
        "",
        "4",
        p.french_customer,
        "2026-03-16",
        &[rated("600", "707", "0"), rated("150", "704", "0")],
    );
    document(
        ledger,
        Out,
        "S",
        "5",
        p.customer,
        "2026-03-17",
        &[rated("90", "704", "0")],
    );
    partners
}
