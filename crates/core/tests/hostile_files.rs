//! Files that are built to cost memory or time, and addresses that are not from the request
//! of the program. Each test states a limit that stays.
#![allow(clippy::unwrap_used, clippy::format_collect)]

mod common;

use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::time::Instant;

use common::{day, sym, user};
use libreconta_core::catalog::{Item, Warehouse};
use libreconta_core::detail_import::{DetailOptions, read_table};
use libreconta_core::document::{Direction, DocumentHeader};
use libreconta_core::import::{ImportKind, ImportOptions};
use libreconta_core::import_file::read;
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::sheet::{Cell, write_xlsx};

fn archive(parts: &[(&str, String)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, content) in parts {
        zip.start_file(*name, options).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A workbook whose first sheet has these rows, with shared texts.
fn workbook(shared: &str, rows: &str) -> Vec<u8> {
    archive(&[
        (
            "xl/workbook.xml",
            "<workbook><sheets><sheet r:id=\"a\"/></sheets></workbook>".to_owned(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            "<Relationships><Relationship Id=\"a\" Target=\"worksheets/sheet1.xml\"/>\
             </Relationships>"
                .to_owned(),
        ),
        ("xl/sharedStrings.xml", format!("<sst>{shared}</sst>")),
        (
            "xl/worksheets/sheet1.xml",
            format!("<worksheet><sheetData>{rows}</sheetData></worksheet>"),
        ),
    ])
}

/// What the records of a file keep, names and values.
fn held(name: &str, file: &[u8]) -> Option<usize> {
    let data = read(name, file).ok()?;
    Some(
        data.records
            .iter()
            .flat_map(|r| r.fields.iter())
            .map(|(name, value)| name.len() + value.len())
            .sum(),
    )
}

const ACCEPTED: usize = 20 * 1024 * 1024;

/// One text of 1 MB that many cells point to.
#[test]
fn a_shared_text_is_not_multiplied_by_the_cells() {
    let shared = format!(
        "<si><t>Denumire</t></si><si><t>{}</t></si>",
        "A".repeat(1_000_000)
    );
    let file = |rows: usize| {
        let header = "<row><c t=\"s\"><v>0</v></c></row>";
        let body = "<row><c t=\"s\"><v>1</v></c></row>".repeat(rows);
        workbook(&shared, &format!("{header}{body}"))
    };
    // 400 cells are read, each cut to 4 000 bytes.
    let few = file(400);
    let table = read_table("linii.xlsx", &few).unwrap();
    assert_eq!(table.rows.len(), 400);
    assert!(table.rows.iter().all(|row| row[0].len() == 4_000));
    let kept = held("articole.xlsx", &few).unwrap();
    assert!(kept <= ACCEPTED, "{kept} bytes");
    // 19 000 of them are over the total, so the file is refused.
    let many = file(19_000);
    assert!(read("articole.xlsx", &many).is_err());
    assert!(read_table("linii.xlsx", &many).is_err());
}

/// 255 columns with names of 3 993 letters. Every record has its own copy of the names.
#[test]
fn long_column_names_are_not_multiplied_by_the_rows() {
    let names: String = (0..255)
        .map(|n| {
            let name = "A".repeat(3990);
            format!("<c t=\"inlineStr\"><is><t>{n:03}{name}</t></is></c>")
        })
        .collect();
    let rows = "<row><c><v>1</v></c></row>".repeat(60);
    let file = workbook("", &format!("<row>{names}</row>{rows}"));
    let error = read("articole.xlsx", &file).unwrap_err().to_string();
    assert!(error.contains("64"), "{error}");
    assert!(read_table("linii.xlsx", &file).is_err());
    let long = "n".repeat(65);
    let csv = format!("Denumire;{long}\nx;y\n");
    assert!(read("a.csv", csv.as_bytes()).is_err());
    assert!(read_table("a.csv", csv.as_bytes()).is_err());
    let csv = format!("Denumire;{}\nx;y\n", "n".repeat(64));
    assert!(read("a.csv", csv.as_bytes()).is_ok());
}

/// Records times columns is what a file makes in memory, also when the cells are empty.
#[test]
fn the_records_of_a_file_have_a_limit_of_cells() {
    let names: Vec<String> = (0..200).map(|n| format!("c{n}")).collect();
    let csv = format!("{}\n{}", names.join(";"), "x\n".repeat(5_001));
    assert!(read("a.csv", csv.as_bytes()).is_err());
    let shared: String = (0..200).map(|n| format!("<si><t>c{n}</t></si>")).collect();
    let header: String = (0..200)
        .map(|n| format!("<c t=\"s\"><v>{n}</v></c>"))
        .collect();
    let rows = "<row><c><v>1</v></c></row>".repeat(5_001);
    let file = workbook(&shared, &format!("<row>{header}</row>{rows}"));
    assert!(read("a.xlsx", &file).is_err());
}

#[test]
fn a_cell_has_at_most_4_000_bytes_and_a_file_20_mb_of_them() {
    let cell = "ș".repeat(2_001);
    let csv = format!("Denumire\n{cell}\n");
    assert!(read("a.csv", csv.as_bytes()).is_err());
    let csv = format!("Denumire\n\"{}\"\n", "\"\"".repeat(4_001));
    assert!(read("a.csv", csv.as_bytes()).is_err());
    // A spreadsheet cuts the cell, between two letters.
    let shared = format!("<si><t>Denumire</t></si><si><t>{cell}</t></si>");
    let file = workbook(
        &shared,
        "<row><c t=\"s\"><v>0</v></c></row><row><c t=\"s\"><v>1</v></c></row>",
    );
    let data = read("a.xlsx", &file).unwrap();
    assert_eq!(data.records[0].fields["denumire"], "ș".repeat(2_000));
    // Columns of one name in the lines of a document share the value of one of them.
    let csv = format!(
        "{}\n{}",
        ["a"; 200].join(";"),
        format!("{};{}\n", "x;".repeat(198), "y".repeat(4_000)).repeat(4_000)
    );
    assert!(read_table("a.csv", csv.as_bytes()).is_err());
}

/// A price list as a shop has it: 20 000 articles in 12 columns.
#[test]
fn a_real_price_list_still_imports() {
    let titles = [
        "Cod",
        "Denumire",
        "UM",
        "Tip",
        "TVA",
        "Pret",
        "Cod_bare",
        "Informatii",
        "Cod_NC",
        "Cod_CPV",
        "Producator",
        "Garantie",
    ];
    let mut rows = vec![
        titles
            .iter()
            .map(|t| Cell::Text((*t).to_owned()))
            .collect::<Vec<_>>(),
    ];
    let mut csv = titles.join(";") + "\n";
    for n in 0..20_000 {
        let values = [
            format!("{n:08}"),
            format!("Șurub autofiletant cu cap înecat, zincat, model {n}, cutie de 200 de bucăți"),
            "BUC".to_owned(),
            "01".to_owned(),
            "21".to_owned(),
            "12.50".to_owned(),
            String::new(),
            "Se păstrează în loc uscat, ferit de umezeală și de soare".to_owned(),
            String::new(),
            String::new(),
            "Fabrica de șuruburi din Cluj-Napoca".to_owned(),
            "24 luni".to_owned(),
        ];
        csv.push_str(
            &values
                .join(";")
                .replace("înecat, zincat,", "\"înecat, zincat\""),
        );
        csv.push('\n');
        rows.push(values.into_iter().map(Cell::Text).collect());
    }
    let xlsx = write_xlsx("Articole", &rows).unwrap();
    for (name, file) in [("a.xlsx", xlsx), ("a.csv", csv.into_bytes())] {
        let data = read(name, &file).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(data.records.len(), 20_000, "{name}");
        assert_eq!(data.records[19_999].fields["garantie"], "24 luni");
    }
}

fn books() -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
    ledger
}

/// The articles of an import of 2 000 rows really arrive.
#[test]
fn a_price_list_becomes_articles() {
    let mut ledger = books();
    let mut csv = "Denumire;UM;Tip;Pret\n".to_owned();
    for n in 0..2_000 {
        csv.push_str(&format!("Articol {n};BUC;01;12,50\n"));
    }
    let data = read("a.csv", csv.as_bytes()).unwrap();
    ledger
        .import(
            &user(),
            ImportKind::Items,
            "a.csv",
            &data,
            &ImportOptions::default(),
        )
        .unwrap();
    assert_eq!(ledger.items().unwrap().len(), 2_000);
}

#[test]
#[ignore = "a measurement"]
fn time_of_a_line_import() {
    let mut ledger = books();
    let partner = Partner {
        name: "Furnizor".into(),
        ..Partner::default()
    };
    let partner = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &partner)
        .unwrap()
        .id;
    for n in 0..3_000 {
        let item = Item {
            name: format!("Articol {n}"),
            item_type: "01".into(),
            unit: "BUC".into(),
            ..Item::default()
        };
        ledger.save_item(&user(), None, &item).unwrap();
    }
    let warehouse = Warehouse {
        name: "D".into(),
        ..Warehouse::default()
    };
    ledger.save_warehouse(&user(), None, &warehouse).unwrap();
    let header = DocumentHeader {
        direction: Direction::In,
        kind: String::new(),
        number: "F1".into(),
        partner,
        cash_vat: false,
        date: day("2026-01-05"),
        due: None,
        spv_id: String::new(),
        document_date: None,
        notes: String::new(),
        agent: None,
    };
    let id = ledger.save_document(&user(), None, &header).unwrap().id;
    let mut csv = "Denumire;Cantitate;Pret\n".to_owned();
    for n in 0..3_000 {
        csv.push_str(&format!("Articol {n};1;1\n"));
    }
    let options = DetailOptions {
        warehouse: Some(1),
        ..DetailOptions::default()
    };
    let start = Instant::now();
    let report = ledger.import_lines(&user(), id, "a.csv", csv.as_bytes(), &options, false);
    println!("3 000 lines, 3 000 articles: {:?}", start.elapsed());
    assert_eq!(report.unwrap().matched, 3_000);
}

#[test]
#[ignore = "a measurement"]
fn time_of_a_statement_preview() {
    let mut ledger = books();
    for n in 0..2_000 {
        let partner = Partner {
            name: format!("Partenerul numarul {n} Comert"),
            ..Partner::default()
        };
        ledger
            .save_partner(&user(), PartnerKind::Customer, None, &partner)
            .unwrap();
    }
    let mut csv = "Data;Suma;Nume;Detalii\n".to_owned();
    for n in 0..500 {
        csv.push_str(&format!(
            "05.01.2026;{n},50;Altcineva;{}\n",
            "a.b ".repeat(120)
        ));
    }
    let start = Instant::now();
    let statement =
        ledger.preview_statement(&sym("5121"), "a.csv", csv.as_bytes(), &BTreeMap::new());
    println!("500 transactions, 2 000 partners: {:?}", start.elapsed());
    assert_eq!(statement.unwrap().proposals.len(), 500);
}

/// A thousand transactions of 99 999 999 999 999.99 in one entry: their sum does not fit.
#[test]
fn a_batch_of_huge_amounts_is_refused_without_a_panic() {
    let one = "<TxDtls><Amt>99999999999999.99</Amt></TxDtls>".repeat(1_000);
    let file = format!(
        "<Document><BkToCstmrStmt><Stmt><Ntry><Amt>1.00</Amt><CdtDbtInd>CRDT</CdtDbtInd>\
         <BookgDt><Dt>2026-01-05</Dt></BookgDt><NtryDtls>{one}</NtryDtls></Ntry></Stmt>\
         </BkToCstmrStmt></Document>"
    );
    let none = BTreeMap::new();
    let read = libreconta_core::bank_import::parse_statement("x.xml", file.as_bytes(), &none);
    // The amounts of the transactions do not count, so the entry is taken as a whole.
    let read = read.unwrap();
    assert_eq!(read.transactions.len(), 1);
    assert_eq!(read.transactions[0].amount.to_string(), "1.00");
    let huge = file.replace("<Amt>1.00</Amt>", "<Amt>99999999999999.99</Amt>");
    assert!(
        libreconta_core::bank_import::parse_statement("x.xml", huge.as_bytes(), &none).is_err()
    );
}

#[test]
fn odd_archives_are_refused() {
    // An end of the directory that promises 2^60 files.
    let mut zip64 = b"PK\x03\x04".to_vec();
    zip64.extend(b"PK\x06\x06");
    zip64.extend(44u64.to_le_bytes());
    zip64.extend([45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    zip64.extend((1u64 << 60).to_le_bytes());
    zip64.extend((1u64 << 60).to_le_bytes());
    zip64.extend(0u64.to_le_bytes());
    zip64.extend(0u64.to_le_bytes());
    zip64.extend(b"PK\x06\x07");
    zip64.extend(0u32.to_le_bytes());
    zip64.extend(4u64.to_le_bytes());
    zip64.extend(1u32.to_le_bytes());
    zip64.extend(b"PK\x05\x06\0\0\0\0\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\0\0");
    assert!(read("a.xlsx", &zip64).is_err());
    assert!(read_table("a.xlsx", &zip64).is_err());
    // Many styles against many formats.
    let formats: String = (0..95_000)
        .map(|n| format!("<numFmt numFmtId=\"{}\" formatCode=\"d\"/>", 1_000 + n))
        .collect();
    let styles = "<xf numFmtId=\"999\"/>".repeat(95_000);
    let file = archive(&[
        (
            "xl/workbook.xml",
            "<workbook><sheets><sheet r:id=\"a\"/></sheets></workbook>".to_owned(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            "<Relationships><Relationship Id=\"a\" Target=\"s.xml\"/></Relationships>".to_owned(),
        ),
        (
            "xl/styles.xml",
            format!(
                "<styleSheet><numFmts>{formats}</numFmts><cellXfs>{styles}</cellXfs></styleSheet>"
            ),
        ),
        (
            "xl/s.xml",
            "<worksheet><sheetData><row><c><v>1</v></c></row></sheetData></worksheet>".to_owned(),
        ),
    ]);
    let _ = read("a.xlsx", &file);
    // Nested BER of the cash register.
    let mut ber = Vec::new();
    for _ in 0..2_000_000 {
        ber.extend([0x30, 0x80]);
    }
    assert!(libreconta_core::z_file::read_z_file(&ber).is_err());
    let flat: Vec<u8> = [0x30u8, 0x80]
        .into_iter()
        .chain([0x04u8, 0x00].repeat(2_400_000))
        .collect();
    assert!(libreconta_core::z_file::read_z_file(&flat).is_err());
    // MT940 with odd characters around the fixed positions.
    let none = BTreeMap::new();
    for line in [
        ":61:260105C1,",
        ":61:260105Cș1,5NTRFx",
        ":61:26ș105C1,5",
        ":61:2601050105CR1,5N",
        ":61:260105RDș",
        ":60F:Cș60105RON1,",
        ":60F:C260105ROș1,",
        ":61:260105C1,5șșș",
        ":86:?2ș",
        ":86:?2",
        ":25:ROșșșșșșșșșșșșșșșșșșșșșșșșș",
    ] {
        let text = format!(":20:x\n:60F:C260101RON1,00\n{line}\n:86:?20a?3\n");
        // It is enough that the reader comes back.
        let _ = libreconta_core::bank_import::parse_statement("x.sta", text.as_bytes(), &none);
    }
    for file in [
        "Data;Suma\n05.01.2026;-",
        "Data;Suma\n05.01.2026;--5",
        "Data;Suma\n05.01.2026;99999999999999,99",
        "Data;Suma\n31.02.2026;5",
    ] {
        let _ = libreconta_core::bank_import::parse_statement("x.csv", file.as_bytes(), &none);
    }
}

/// ANAF as far as this test needs it: it gives tokens for any code.
struct AnyCode;

impl libreconta_core::spv::Http for AnyCode {
    fn send(
        &self,
        _: libreconta_core::spv::Request,
    ) -> libreconta_core::Result<libreconta_core::spv::Response> {
        let body = br#"{"access_token":"a","refresh_token":"r","expires_in":100}"#.to_vec();
        Ok(libreconta_core::spv::Response { status: 200, body })
    }
}

/// An address that answers no request of this program, from a site that is not the callback.
#[test]
fn the_code_of_another_authorisation_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let store = libreconta_core::spv::SpvStore::new(folder.path());
    let company = libreconta_core::company::Company {
        code: "0001".into(),
        name: "Prima SRL".into(),
        tax_code: "1235".into(),
        ..Default::default()
    };
    store.switch(&user(), &company, true).unwrap();
    store
        .set_application(&user(), "id", "secret", "https://firma.example/callback")
        .unwrap();
    let url = store
        .authorization_url(&user(), &company, "cererea-mea", 1_000)
        .unwrap();
    let foreign = "https://alt-site.example/?code=COD-STRAIN&state=alta-cerere";
    let connected = store.connect(&user(), &company, foreign, &AnyCode, 1_000);
    assert!(
        url.contains("&state=cererea-mea") && connected.is_err(),
        "no state in {url}, connected with a foreign code: {}",
        connected.is_ok()
    );
}
