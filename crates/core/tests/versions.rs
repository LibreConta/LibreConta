//! Books that an earlier version of the program made. `societate-versiunea-25.zip` is an
//! archive that the first program wrote; every later program must open it.
#![allow(clippy::unwrap_used)]

mod common;

use std::path::Path;

use common::{balance, day, lei, sym, user};
use libreconta_core::company::{Companies, Company};
use libreconta_core::ledger::NewEntry;
use libreconta_core::maintenance::check_archive;

const FIRST: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/societate-versiunea-25.zip"
);

#[test]
fn an_archive_of_the_first_version_comes_back_whole() {
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let firm = Company {
        name: "Societatea 25 SRL".into(),
        tax_code: "1235".into(),
        ..Company::default()
    };
    let company = companies.create(&user(), &firm).unwrap();
    assert_eq!(
        check_archive(Path::new(FIRST)).unwrap().name,
        "Societatea 25 SRL"
    );
    companies
        .restore(&user(), &company.code, Path::new(FIRST))
        .unwrap();
    let mut ledger = companies.ledger(&company.code).unwrap();
    assert_eq!(balance(&ledger, "5121"), "1400.50");
    assert_eq!(balance(&ledger, "401.00001"), "-242.00");
    assert_eq!(ledger.verify().unwrap(), Vec::<String>::new());

    // The rule that the second version left out: one account on both sides.
    let same = NewEntry {
        date: day("2026-01-20"),
        document: "S1".into(),
        debit: sym("5121"),
        credit: sym("5121"),
        amount: lei("5"),
        explanation: "Mutare".into(),
        kind: "Diverse".into(),
    };
    ledger.post(&user(), &same).unwrap();
    assert_eq!(balance(&ledger, "5121"), "1400.50");
    assert_eq!(ledger.verify().unwrap(), Vec::<String>::new());
}

/// The file stands in the folder as the first program left it, and is simply opened.
#[test]
fn books_of_the_first_version_open_and_leave_an_archive() {
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let firm = Company {
        name: "Societatea 25 SRL".into(),
        tax_code: "1235".into(),
        ..Company::default()
    };
    let company = companies.create(&user(), &firm).unwrap();
    let books = folder.path().join(&company.code).join("registre.db");
    for part in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(books.with_file_name(format!("registre.db{part}")));
    }
    let mut zip = zip::ZipArchive::new(std::fs::File::open(FIRST).unwrap()).unwrap();
    let mut old = std::fs::File::create(&books).unwrap();
    std::io::copy(&mut zip.by_name("registre.db").unwrap(), &mut old).unwrap();
    drop(old);
    // Another program can hold the companies open meanwhile, so a new one starts.
    let companies = Companies::open(folder.path()).unwrap();

    assert_eq!(
        balance(&companies.ledger(&company.code).unwrap(), "5121"),
        "1400.50"
    );
    let archives = companies.archives(&company.code).unwrap();
    assert_eq!(archives.len(), 1);
    let name = &archives[0].name;
    assert!(
        name.starts_with("inainte-de-actualizare-versiunea-25-"),
        "{name}"
    );
    // The archive is of the old version, and comes back too.
    let kept = companies.archive_path(&company.code, name).unwrap();
    companies.restore(&user(), &company.code, &kept).unwrap();
    assert_eq!(
        balance(&companies.ledger(&company.code).unwrap(), "5121"),
        "1400.50"
    );
}
