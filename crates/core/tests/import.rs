//! Import and export: hostile files, the three formats, preview, errors and undo.
#![allow(clippy::unwrap_used)]

mod common;

use common::{day, user};
use libreconta_core::Error;
use libreconta_core::catalog::{Group, GroupCategory};
use libreconta_core::company::Company;
use libreconta_core::import::{ImportKind, ImportOptions, ImportReport, Outcome};
use libreconta_core::import_file::{FILE_LIMIT, read};
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::PartnerKind;

fn books() -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
    ledger
}

fn run(ledger: &mut Ledger, kind: ImportKind, name: &str, text: &[u8]) -> ImportReport {
    let data = read(name, text).unwrap();
    let options = ImportOptions {
        company_tax_code: "1235".into(),
        ..ImportOptions::default()
    };
    ledger.import(&user(), kind, name, &data, &options).unwrap()
}

fn outcomes(report: &ImportReport) -> Vec<Outcome> {
    report.rows.iter().map(|r| r.outcome).collect()
}

#[test]
fn hostile_files_are_refused() {
    let doctype = br#"<?xml version="1.0"?>
        <!DOCTYPE x [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;">]>
        <Furnizori><Linie><Denumire>&b;</Denumire></Linie></Furnizori>"#;
    assert!(read("f.xml", doctype).is_err());
    let external = br#"<!DOCTYPE x [<!ENTITY e SYSTEM "file:///etc/passwd">]><Furnizori/>"#;
    assert!(read("f.xml", external).is_err());
    let unknown = b"<Furnizori><Linie><Denumire>&acasa;</Denumire></Linie></Furnizori>";
    assert!(read("f.xml", unknown).is_err());
    let deep = format!(
        "<Furnizori>{}{}</Furnizori>",
        "<a>".repeat(50),
        "</a>".repeat(50)
    );
    assert!(read("f.xml", deep.as_bytes()).is_err());
    assert!(read("f.xml", &vec![b' '; FILE_LIMIT + 1]).is_err());
    assert!(read("f.xml", b"<Furnizori><Linie>").is_err());
    assert!(read("f.exe", b"MZ").is_err());
    // A DBF header that promises more records than the file has.
    let mut lies = vec![3u8; 64];
    lies[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(read("f.dbf", &lies).is_err());
    // Columns without width would cost memory and nothing in the file.
    let mut empty = vec![0u8; 32];
    empty[0] = 3;
    empty[4..8].copy_from_slice(&20_000u32.to_le_bytes());
    empty[8..10].copy_from_slice(&(32 + 255 * 32 + 1u16).to_le_bytes());
    empty[10] = 1;
    for _ in 0..255 {
        let mut field = [0u8; 32];
        field[0] = b'A';
        field[11] = b'C';
        empty.extend(field);
    }
    empty.push(0x0D);
    empty.extend(vec![b' '; 20_000]);
    assert!(read("f.dbf", &empty).is_err());
    let cells = ";".repeat(200).repeat(6_000).into_bytes();
    let rows: Vec<u8> = cells
        .chunks(200)
        .flat_map(|r| [r, b"\n"].concat())
        .collect();
    assert!(read("f.csv", &rows).is_err());
    let data = read(
        "f.xml",
        b"<Furnizori><Linie><Denumire>A &amp; B &#x21;</Denumire></Linie></Furnizori>",
    )
    .unwrap();
    assert_eq!(data.records[0].fields["denumire"], "A & B !");
}

/// A dBase III table with the columns `DENUMIRE` and `COD_FISCAL`.
fn table(rows: &[(&str, &str, bool)]) -> Vec<u8> {
    let mut file = vec![0u8; 32];
    file[0] = 3;
    file[4..8].copy_from_slice(&(rows.len() as u32).to_le_bytes());
    file[8..10].copy_from_slice(&(32u16 + 2 * 32 + 1).to_le_bytes());
    file[10..12].copy_from_slice(&(1u16 + 30 + 13).to_le_bytes());
    for (name, size) in [("DENUMIRE", 30u8), ("COD_FISCAL", 13)] {
        let mut field = [0u8; 32];
        field[..name.len()].copy_from_slice(name.as_bytes());
        field[11] = b'C';
        field[16] = size;
        file.extend(field);
    }
    file.push(0x0D);
    for (name, code, deleted) in rows {
        file.push(if *deleted { b'*' } else { b' ' });
        // The old programs write the Windows code page: `ă` is 0xE3.
        let name: Vec<u8> = name
            .chars()
            .map(|c| if c == 'ă' { 0xE3 } else { c as u8 })
            .collect();
        file.extend(&name);
        file.extend(std::iter::repeat_n(b' ', 30 - name.len()));
        file.extend(format!("{code:<13}").bytes());
    }
    file.push(0x1A);
    file
}

#[test]
fn partners_from_dbf_and_csv_with_preview_and_undo() {
    let mut ledger = books();
    let dbf = table(&[("Brutăria SRL", "1235", false), ("Sters", "1", true)]);
    let data = read("FUR.DBF", &dbf).unwrap();
    assert_eq!(data.columns, ["DENUMIRE", "COD_FISCAL"]);
    assert_eq!(data.records.len(), 1);
    let options = ImportOptions::default();
    let preview = ledger
        .preview_import(&user(), ImportKind::Suppliers, "FUR.DBF", &data, &options)
        .unwrap();
    assert_eq!(outcomes(&preview), [Outcome::Added]);
    assert!(preview.batch.is_none());
    assert!(ledger.partners(PartnerKind::Supplier).unwrap().is_empty());
    assert!(ledger.import_batches().unwrap().is_empty());

    let made = run(&mut ledger, ImportKind::Suppliers, "FUR.DBF", &dbf);
    assert_eq!(outcomes(&made), [Outcome::Added]);
    assert_eq!(
        ledger.partners(PartnerKind::Supplier).unwrap()[0].name,
        "Brutăria SRL"
    );

    // The second file: the same partner, a new one and a row without a name.
    let csv = "denumire;cod_fiscal;localitate\nAltceva;1235;Cluj\n\"Nou; SRL\";RO1243;Iași\n;1;\n";
    let again = run(
        &mut ledger,
        ImportKind::Suppliers,
        "c:\\temp\\f.csv",
        csv.as_bytes(),
    );
    assert_eq!(
        outcomes(&again),
        [Outcome::Skipped, Outcome::Added, Outcome::Failed]
    );
    assert!(again.rows[2].message.contains("Denumire"));
    let batches = ledger.import_batches().unwrap();
    assert_eq!(batches[0].file, "f.csv", "no path is kept");

    // An update keeps the earlier state, and undo brings it back.
    let update = ImportOptions {
        update_existing: true,
        ..ImportOptions::default()
    };
    let data = read(
        "u.csv",
        "denumire;cod_fiscal;localitate\nBrutăria Nouă;1235;Turda\n".as_bytes(),
    )
    .unwrap();
    let report = ledger
        .import(&user(), ImportKind::Suppliers, "u.csv", &data, &update)
        .unwrap();
    assert_eq!(outcomes(&report), [Outcome::Updated]);
    ledger.undo_import(&user(), report.batch.unwrap()).unwrap();
    let names: Vec<String> = ledger
        .partners(PartnerKind::Supplier)
        .unwrap()
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(names, ["Brutăria SRL", "Nou; SRL"]);
    for batch in ledger.import_batches().unwrap() {
        ledger.undo_import(&user(), batch.id).unwrap();
    }
    assert!(ledger.partners(PartnerKind::Supplier).unwrap().is_empty());
}

const INVOICES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Facturi>
 <Factura>
  <Antet>
   <FurnizorNume>Furnizor XML</FurnizorNume><FurnizorCIF>RO1243</FurnizorCIF>
   <ClientCIF>1235</ClientCIF><FacturaNumar>F 7</FacturaNumar>
   <FacturaData>05.02.2026</FacturaData><FacturaScadenta>07.03.2026</FacturaScadenta>
  </Antet>
  <Detalii><Continut>
   <Linie><LinieNrCrt>1</LinieNrCrt><Descriere>Transport</Descriere><UM>BUC</UM>
    <Cantitate>2</Cantitate><Pret>50</Pret><Valoare>100.00</Valoare><ProcTVA>21</ProcTVA>
    <TVA>21.00</TVA><Cont>624</Cont></Linie>
  </Continut></Detalii>
  <FacturaID>ext-7</FacturaID>
 </Factura>
 <Factura>
  <Antet><FurnizorCIF>1235</FurnizorCIF><ClientNume>Client XML</ClientNume><ClientCIF>98765438</ClientCIF>
   <FacturaNumar>A10</FacturaNumar><FacturaData>2026-02-06</FacturaData></Antet>
  <Detalii><Continut>
   <Linie><Descriere>Consultanta</Descriere><Cantitate>1</Cantitate><Pret>10</Pret><Cont>999.zz</Cont></Linie>
  </Continut></Detalii>
 </Factura>
</Facturi>"#;

#[test]
fn invoices_then_their_payments() {
    let mut ledger = books();
    let report = run(
        &mut ledger,
        ImportKind::Invoices,
        "F_1235_7.xml",
        INVOICES.as_bytes(),
    );
    assert_eq!(outcomes(&report), [Outcome::Added, Outcome::Failed]);
    assert!(
        report.rows[1].message.starts_with("Linia 1:"),
        "{}",
        report.rows[1].message
    );
    // The failed invoice leaves nothing behind, not even its new customer.
    assert!(ledger.partners(PartnerKind::Customer).unwrap().is_empty());
    let batch = report.batch.unwrap();
    let again = run(
        &mut ledger,
        ImportKind::Invoices,
        "F.xml",
        INVOICES.as_bytes(),
    );
    assert_eq!(again.rows[0].outcome, Outcome::Skipped);

    assert_eq!(ledger.validate_import(&user(), batch).unwrap(), 1);
    let payment = r#"<Plati><Linie><Data>10.02.2026</Data><Numar>OP1</Numar><Suma>100</Suma>
        <Cont>5121</Cont><FacturaID>ext-7</FacturaID></Linie>
        <Linie><Data>11.02.2026</Data><Numar>OP2</Numar><Suma>500</Suma><Cont>5121</Cont>
        <CodFiscal>1243</CodFiscal></Linie></Plati>"#;
    let paid = run(
        &mut ledger,
        ImportKind::Payments,
        "P_1.xml",
        payment.as_bytes(),
    );
    assert_eq!(outcomes(&paid), [Outcome::Added, Outcome::Added]);
    assert!(paid.rows[0].message.contains("F 7"));
    let document = &ledger
        .documents(
            libreconta_core::document::Direction::In,
            &Default::default(),
        )
        .unwrap()[0];
    assert_eq!(document.unpaid.to_string(), "21.00");

    assert!(
        ledger.undo_import(&user(), batch).is_err(),
        "validated documents stay"
    );
    ledger.undo_import(&user(), paid.batch.unwrap()).unwrap();
    assert_eq!(
        ledger
            .entries(day("2026-02-10"), day("2026-02-28"))
            .unwrap()
            .len(),
        0
    );
    ledger
        .devalidate_document(&user(), document.id, false)
        .unwrap();
    ledger.undo_import(&user(), batch).unwrap();
    assert!(ledger.partners(PartnerKind::Supplier).unwrap().is_empty());

    let wrong = read("x.xml", b"<Clienti/>").unwrap();
    let refused = ledger.import(
        &user(),
        ImportKind::Items,
        "x.xml",
        &wrong,
        &ImportOptions::default(),
    );
    assert!(matches!(refused, Err(Error::Invalid(_))));
}

#[test]
fn what_is_exported_can_be_imported() {
    let mut ledger = books();
    run(
        &mut ledger,
        ImportKind::Invoices,
        "F.xml",
        INVOICES.as_bytes(),
    );
    let company = Company {
        name: "Mea <SRL> & Fiii".into(),
        tax_code: "1235".into(),
        ..Company::default()
    };
    let suppliers = ledger
        .export_xml(ImportKind::Suppliers, &company, None, None)
        .unwrap();
    let mut other = books();
    let report = run(
        &mut other,
        ImportKind::Suppliers,
        "FUR.xml",
        suppliers.as_bytes(),
    );
    assert_eq!(outcomes(&report), [Outcome::Added]);
    let invoices = ledger
        .export_xml(ImportKind::Invoices, &company, None, None)
        .unwrap();
    assert!(read("F.xml", invoices.as_bytes()).is_ok());
}

#[test]
fn articles_from_a_table_with_the_column_names_of_saga() {
    let mut ledger = books();
    let group = Group {
        code: "01".into(),
        name: "Băuturi".into(),
        ..Group::default()
    };
    let group = ledger
        .save_group(&user(), GroupCategory::Items, None, &group)
        .unwrap();
    let head = "COD;DENUMIRE;TIP;UM;P_TVA;PRET;PRET_CUTVA;GREUTATE;GRUPA;PRET2;PRET2CUTVA;TEXT_SUPL;GREUTATE_B";
    let first = format!("{head}\n00000001;Apă;01;BUC;11;10;;0.5;Băuturi;;13.32;la bax;0.52\n");
    let report = run(&mut ledger, ImportKind::Items, "ART.csv", first.as_bytes());
    assert_eq!(
        outcomes(&report),
        [Outcome::Added],
        "{}",
        report.rows[0].message
    );
    let item = ledger.items().unwrap().remove(0);
    assert_eq!(item.price_with_vat.unwrap().to_string(), "11.1000");
    assert_eq!(item.weight.to_string(), "0.500");
    assert_eq!(item.gross_weight.to_string(), "0.520");
    assert_eq!(item.group, Some(group.id));
    assert_eq!(item.notes, "la bax");
    let second = |ledger: &Ledger| ledger.item_extras(item.id).unwrap().prices[0].price;
    assert_eq!(second(&ledger).to_string(), "12.0000");

    // An unknown group fails the row before anything is saved.
    let lost = format!("{head}\n00000002;Suc;01;BUC;11;10;;;Alta;;;;\n");
    let report = run(&mut ledger, ImportKind::Items, "ART.csv", lost.as_bytes());
    assert_eq!(outcomes(&report), [Outcome::Failed]);
    assert_eq!(ledger.items().unwrap().len(), 1);

    // An update is taken back with the second price it replaced.
    let data = read(
        "ART.csv",
        format!("{head}\n00000001;Apă;01;BUC;11;20;;;;15;;;\n").as_bytes(),
    )
    .unwrap();
    let options = ImportOptions {
        update_existing: true,
        ..ImportOptions::default()
    };
    let report = ledger
        .import(&user(), ImportKind::Items, "ART.csv", &data, &options)
        .unwrap();
    assert_eq!(outcomes(&report), [Outcome::Updated]);
    assert_eq!(second(&ledger).to_string(), "15.0000");
    ledger.undo_import(&user(), report.batch.unwrap()).unwrap();
    assert_eq!(second(&ledger).to_string(), "12.0000");
    assert_eq!(
        ledger.items().unwrap()[0].price.unwrap().to_string(),
        "10.0000"
    );
}

#[test]
fn a_new_article_of_a_table_without_a_type_is_goods() {
    let mut ledger = books();
    let report = run(
        &mut ledger,
        ImportKind::Items,
        "ART.csv",
        "COD;DENUMIRE;UM\n00000001;Apă;BUC\n".as_bytes(),
    );
    assert_eq!(
        outcomes(&report),
        [Outcome::Added],
        "{}",
        report.rows[0].message
    );
    assert_eq!(ledger.items().unwrap()[0].item_type, "01");
}

#[test]
fn a_table_is_read_with_the_separator_and_the_first_line_that_the_user_names() {
    use libreconta_core::import_file::{Layout, read_laid};

    let text = b"SURUB|10|buc\nPIULITA|3|buc\n";
    let layout = Layout {
        separator: Some('|'),
        unnamed: true,
    };
    let data = read_laid("articole.txt", text, layout).unwrap();
    assert_eq!(data.columns, ["Coloana 1", "Coloana 2", "Coloana 3"]);
    assert_eq!(data.records.len(), 2);
    // As found by the program, the first line names the columns.
    let found = read_laid(
        "articole.csv",
        b"denumire;um\nSURUB;buc\n",
        Layout::default(),
    );
    assert_eq!(found.unwrap().records.len(), 1);
}
