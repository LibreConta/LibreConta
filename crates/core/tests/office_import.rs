//! Import of orders, invoices in currency, spreadsheets and journal entries, and the XML
//! files that the export writes back.
#![allow(clippy::unwrap_used)]

mod common;

use std::io::{Cursor, Write};

use common::{day, user};
use libreconta_core::catalog::{Group, GroupCategory, Item};
use libreconta_core::company::Company;
use libreconta_core::document::{Direction, DocumentFilter};
use libreconta_core::import::{ImportKind, ImportOptions, ImportReport, Outcome};
use libreconta_core::import_file::read;
use libreconta_core::ledger::Ledger;
use libreconta_core::order::OrderFilter;
use libreconta_core::partner::PartnerKind;

fn books() -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
    ledger
}

fn options() -> ImportOptions {
    ImportOptions {
        company_tax_code: "1235".into(),
        ..ImportOptions::default()
    }
}

fn run(
    ledger: &mut Ledger,
    kind: ImportKind,
    name: &str,
    text: &[u8],
    options: &ImportOptions,
) -> ImportReport {
    let data = read(name, text).unwrap();
    ledger.import(&user(), kind, name, &data, options).unwrap()
}

fn outcomes(report: &ImportReport) -> Vec<Outcome> {
    report.rows.iter().map(|r| r.outcome).collect()
}

const ORDERS: &str = "<Comenzi><Comanda><Antet>
  <FurnizorNume>Mea SRL</FurnizorNume><FurnizorCIF>1235</FurnizorCIF>
  <ClientNume>Client XML</ClientNume><ClientCIF>98765438</ClientCIF>
  <ClientLocalitate>Cluj</ClientLocalitate><ClientCapital>200</ClientCapital>
  <ComandaNumar>CV 7</ComandaNumar><ComandaData>03.02.2026</ComandaData>
  <ComandaLivrare>10.02.2026</ComandaLivrare><ComandaGreutate>12,5</ComandaGreutate>
  <ComandaInformatiiSuplimentare>Urgent</ComandaInformatiiSuplimentare>
 </Antet><Detalii><Continut>
  <Linie><LinieNrCrt>2</LinieNrCrt><Descriere>Montaj</Descriere><Cantitate>1</Cantitate>
   <Pret>100</Pret><Valoare>90</Valoare></Linie>
  <Linie><LinieNrCrt>1</LinieNrCrt><Descriere>Cablu</Descriere><UM>M</UM><Cantitate>10</Cantitate>
   <Pret>2.5</Pret><ProcTVA>21</ProcTVA><InformatiiSuplimentare>negru</InformatiiSuplimentare>
   <Gestiune>XX</Gestiune></Linie>
 </Continut></Detalii></Comanda></Comenzi>";

#[test]
fn orders_come_from_xml_and_go_back_to_it() {
    let mut ledger = books();
    let report = run(
        &mut ledger,
        ImportKind::Orders,
        "C_1235_CV7.xml",
        ORDERS.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&report), [Outcome::Added], "{:?}", report.rows);
    let message = &report.rows[0].message;
    assert!(message.contains("diferă"), "{message}");
    assert!(message.contains("Gestiunea „XX” nu există"), "{message}");
    let today = day("2026-02-05");
    let orders = ledger.orders(&OrderFilter::default(), today).unwrap();
    assert_eq!(orders[0].header.direction, Direction::Out);
    assert_eq!(orders[0].header.number, "CV 7");
    assert_eq!(orders[0].header.delivery, Some(day("2026-02-10")));
    let notes = &orders[0].header.notes;
    assert!(notes.starts_with("Urgent; Greutate: 12.5"), "{notes}");
    assert!(
        notes.contains("Linia 1: gestiune XX, informații negru"),
        "{notes}"
    );
    let view = ledger.order(orders[0].id, today).unwrap();
    // The line numbers give the order.
    assert_eq!(view.lines[0].input.name, "Cablu");
    assert_eq!(view.lines[0].value.to_string(), "25.00");
    assert_eq!(view.lines[1].value.to_string(), "100.00");
    let client = &ledger.partners(PartnerKind::Customer).unwrap()[0];
    assert_eq!(client.city, "Cluj");
    assert_eq!(client.notes, "Capital social: 200");

    let again = run(
        &mut ledger,
        ImportKind::Orders,
        "C.xml",
        ORDERS.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&again), [Outcome::Skipped]);

    let company = Company {
        name: "Mea SRL".into(),
        tax_code: "1235".into(),
        ..Company::default()
    };
    let (name, xml) = ledger
        .export_file(
            ImportKind::Orders,
            &company,
            None,
            None,
            Some(orders[0].id),
            today,
        )
        .unwrap();
    assert_eq!(name, "C_1235_CV_7_03-02-2026.xml");
    let mut other = books();
    let back = run(
        &mut other,
        ImportKind::Orders,
        &name,
        xml.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&back), [Outcome::Added], "{:?}", back.rows);
    let copy = other.orders(&OrderFilter::default(), today).unwrap();
    assert_eq!(copy[0].total, orders[0].total);

    ledger.undo_import(&user(), report.batch.unwrap()).unwrap();
    assert!(
        ledger
            .orders(&OrderFilter::default(), today)
            .unwrap()
            .is_empty()
    );
    assert!(ledger.partners(PartnerKind::Customer).unwrap().is_empty());
}

const EURO: &str = "<Facturi><Factura><Antet>
  <FurnizorNume>Lieferant</FurnizorNume><FurnizorCIF>DE123456789</FurnizorCIF>
  <FurnizorTara>DE</FurnizorTara><ClientCIF>1235</ClientCIF>
  <FacturaNumar>R1</FacturaNumar><FacturaData>05.02.2026</FacturaData>
  <FacturaMoneda>EUR</FacturaMoneda><FacturaGreutate>40</FacturaGreutate>
  <FacturaIndexDescarcareSPV>998</FacturaIndexDescarcareSPV>
 </Antet><Detalii><Continut>
  <Linie><Descriere>Service</Descriere><Cantitate>2</Cantitate><Pret>50</Pret><Cont>628</Cont>
  </Linie></Continut></Detalii></Factura></Facturi>";

#[test]
fn an_invoice_in_currency_takes_the_rate_of_its_date_and_is_paid_in_it() {
    let mut ledger = books();
    let data = read("F.xml", EURO.as_bytes()).unwrap();
    let without = ledger
        .import(&user(), ImportKind::Invoices, "F.xml", &data, &options())
        .unwrap();
    assert_eq!(outcomes(&without), [Outcome::Failed]);
    assert!(without.rows[0].message.contains("Nu există cursul EUR"));
    assert!(ledger.partners(PartnerKind::Supplier).unwrap().is_empty());

    for (date, rate) in [("2026-02-04", "5.00"), ("2026-02-19", "5.10")] {
        ledger
            .save_exchange_rate(&user(), "EUR", day(date), rate.parse().unwrap())
            .unwrap();
    }
    // A user without the screen of documents in currency gets none.
    let closed = ImportOptions {
        closed_screens: vec!["purchasesFx"],
        ..options()
    };
    let refused = ledger
        .import(&user(), ImportKind::Invoices, "F.xml", &data, &closed)
        .unwrap();
    assert_eq!(outcomes(&refused), [Outcome::Failed]);

    let report = run(
        &mut ledger,
        ImportKind::Invoices,
        "F.xml",
        EURO.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&report), [Outcome::Added], "{:?}", report.rows);
    let document = ledger
        .documents(Direction::In, &DocumentFilter::default())
        .unwrap()
        .remove(0);
    assert_eq!(ledger.currency_of(document.id).unwrap().unwrap(), "EUR");
    assert_eq!(document.header.notes, "Greutate: 40; ID recipisă SPV: 998");
    ledger
        .validate_import(&user(), report.batch.unwrap())
        .unwrap();
    let owed = ledger.unpaid_fx(document.id).unwrap();

    let payment = format!(
        "<Plati><Linie><Data>20.02.2026</Data><Numar>V1</Numar><Suma>{owed}</Suma>
         <Cont>5124</Cont><FacturaNumar>R1</FacturaNumar><CodFiscal>123456789</CodFiscal>
         <Moneda>EUR</Moneda></Linie></Plati>"
    );
    let preview = ledger
        .preview_import(
            &user(),
            ImportKind::Payments,
            "P.xml",
            &read("P.xml", payment.as_bytes()).unwrap(),
            &options(),
        )
        .unwrap();
    assert_eq!(preview.rows[0].candidates.len(), 1, "{:?}", preview.rows);
    assert!(preview.rows[0].candidates[0].chosen);
    // The user may break the link.
    let mut free = options();
    free.links.insert(1, 0);
    let loose = run(
        &mut ledger,
        ImportKind::Payments,
        "P.xml",
        payment.as_bytes(),
        &free,
    );
    assert_eq!(outcomes(&loose), [Outcome::Added], "{:?}", loose.rows);
    assert_eq!(ledger.unpaid_fx(document.id).unwrap(), owed);
    ledger.undo_import(&user(), loose.batch.unwrap()).unwrap();

    let paid = run(
        &mut ledger,
        ImportKind::Payments,
        "P.xml",
        payment.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&paid), [Outcome::Added], "{:?}", paid.rows);
    assert!(ledger.unpaid_fx(document.id).unwrap().is_zero());
}

/// A workbook of one sheet with shared and inline texts, a date and a formula.
fn xlsx(sheet: &str) -> Vec<u8> {
    let parts = [
        (
            "xl/workbook.xml",
            r#"<workbook xmlns:r="r"><sheets><sheet name="A" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
        ),
        (
            "xl/styles.xml",
            r#"<styleSheet><cellXfs><xf numFmtId="0"/><xf numFmtId="14"/></cellXfs></styleSheet>"#,
        ),
        (
            "xl/sharedStrings.xml",
            "<sst><si><t>denumire</t></si><si><r><t>Bru</t></r><r><t>tărie</t></r></si></sst>",
        ),
        ("xl/worksheets/sheet1.xml", sheet),
    ];
    let mut out = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    let stored = zip::write::SimpleFileOptions::default();
    for (name, text) in parts {
        zip.start_file(name, stored).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    out.into_inner()
}

#[test]
fn a_spreadsheet_is_read_without_running_it() {
    let sheet = r#"<worksheet><sheetData>
      <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="inlineStr"><is><t>cod_fiscal</t></is></c>
        <c r="C1" t="inlineStr"><is><t>data</t></is></c></row>
      <row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2"><f>1000+235</f><v>1235.0000000000002</v></c>
        <c r="C2" s="1"><v>46062</v></c></row>
      <row r="3"/>
    </sheetData></worksheet>"#;
    let data = read("FUR.xlsx", &xlsx(sheet)).unwrap();
    assert_eq!(data.columns, ["denumire", "cod_fiscal", "data"]);
    assert_eq!(data.records.len(), 1);
    let fields = &data.records[0].fields;
    assert_eq!(fields["denumire"], "Brutărie");
    assert_eq!(
        fields["codfiscal"], "1235",
        "the stored result, not the formula"
    );
    assert_eq!(fields["data"], "2026-02-09");
    let mut ledger = books();
    let report = run(
        &mut ledger,
        ImportKind::Suppliers,
        "FUR.xlsx",
        &xlsx(sheet),
        &ImportOptions::default(),
    );
    assert_eq!(outcomes(&report), [Outcome::Added]);

    // Hostile files.
    assert!(read("a.xlsx", b"PK\x03\x04junk").is_err());
    let dtd = r#"<!DOCTYPE x [<!ENTITY a "b">]><worksheet><sheetData/></worksheet>"#;
    assert!(read("a.xlsx", &xlsx(dtd)).is_err());
    let wide =
        r#"<worksheet><sheetData><row><c r="ZZZ1"><v>1</v></c></row></sheetData></worksheet>"#;
    assert!(read("a.xlsx", &xlsx(wide)).is_err());
    let huge = format!("<worksheet>{}</worksheet>", " ".repeat(11 * 1024 * 1024));
    assert!(read("a.xlsx", &xlsx(&huge)).is_err());
    assert!(read("a.xls", b"\xd0\xcf\x11\xe0").is_err());
}

#[test]
fn journal_entries_link_the_payment_to_the_named_document() {
    let mut ledger = books();
    let invoice = "<Facturi><Factura><Antet><FurnizorNume>F</FurnizorNume><FurnizorCIF>1243</FurnizorCIF>
        <ClientCIF>1235</ClientCIF><FacturaNumar>77</FacturaNumar><FacturaData>05.02.2026</FacturaData>
        </Antet><Detalii><Continut><Linie><Descriere>x</Descriere><Cantitate>1</Cantitate>
        <Pret>100</Pret><ProcTVA>0</ProcTVA></Linie></Continut></Detalii></Factura></Facturi>";
    let made = run(
        &mut ledger,
        ImportKind::Invoices,
        "F.xml",
        invoice.as_bytes(),
        &options(),
    );
    ledger
        .validate_import(&user(), made.batch.unwrap())
        .unwrap();
    let account = ledger.partners(PartnerKind::Supplier).unwrap()[0]
        .account
        .clone()
        .unwrap();
    let csv = format!(
        "data;numar;debit;credit;suma;nr. doc;explicatie\n\
         10.02.2026;OP1;{account};5121;40;77;partial\n\
         11.02.2026;OP2;{account};5121;500;77;prea mult\n\
         12.02.2026;NC1;628;{account};5;;altceva\n"
    );
    let report = run(
        &mut ledger,
        ImportKind::Entries,
        "note.csv",
        csv.as_bytes(),
        &options(),
    );
    assert_eq!(
        outcomes(&report),
        [Outcome::Added, Outcome::Added, Outcome::Added],
        "{:?}",
        report.rows
    );
    assert!(report.rows[0].message.contains("Stinge documentul 77"));
    assert!(report.rows[1].message.contains("fără legătură"));
    let document = &ledger
        .documents(Direction::In, &DocumentFilter::default())
        .unwrap()[0];
    assert_eq!(document.unpaid.to_string(), "60.00");
    let again = run(
        &mut ledger,
        ImportKind::Entries,
        "note.csv",
        csv.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&again), [Outcome::Skipped; 3]);
    ledger.undo_import(&user(), report.batch.unwrap()).unwrap();
    let left = ledger
        .entries(day("2026-02-10"), day("2026-02-28"))
        .unwrap();
    assert!(left.is_empty());
}

#[test]
fn records_are_matched_by_the_chosen_field() {
    let mut ledger = books();
    let first = "<Furnizori><Linie><Cod>1</Cod><Denumire>Unu</Denumire><Cod_fiscal>1243</Cod_fiscal></Linie></Furnizori>";
    run(
        &mut ledger,
        ImportKind::Suppliers,
        "FUR.xml",
        first.as_bytes(),
        &options(),
    );
    // The same code for another partner is a warning, not a silent match.
    let second = "<Furnizori><Linie><Cod>1</Cod><Denumire>Doi</Denumire><Cod_fiscal>98765438</Cod_fiscal></Linie></Furnizori>";
    let report = run(
        &mut ledger,
        ImportKind::Suppliers,
        "FUR.xml",
        second.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&report), [Outcome::Skipped]);
    assert!(report.rows[0].message.contains("există pentru „Unu”"));
    let by_tax = ImportOptions {
        sync: "tax_code".into(),
        ..options()
    };
    let data = read(
        "f.csv",
        "denumire;codfiscal\nAlt nume;1243\nNou;98765438\n".as_bytes(),
    )
    .unwrap();
    let report = ledger
        .preview_import(&user(), ImportKind::Suppliers, "f.csv", &data, &by_tax)
        .unwrap();
    assert_eq!(outcomes(&report), [Outcome::Skipped, Outcome::Added]);
    let wrong = ImportOptions {
        sync: "altfel".into(),
        ..options()
    };
    assert!(
        ledger
            .import(&user(), ImportKind::Suppliers, "f.csv", &data, &wrong)
            .is_err()
    );
}

#[test]
fn every_header_and_line_tag_reaches_its_field() {
    let mut ledger = books();
    let activity = Group {
        code: "A1".into(),
        name: "Montaj".into(),
        ..Group::default()
    };
    let activity = ledger
        .save_group(&user(), GroupCategory::Activities, None, &activity)
        .unwrap();
    // A supplier with every partner tag of the header, and lines out of order.
    let header = "<FurnizorNume>Complet SRL</FurnizorNume><FurnizorCIF>RO1243</FurnizorCIF>
        <FurnizorNrRegCom>J12/1/2020</FurnizorNrRegCom><FurnizorCapital>300</FurnizorCapital>
        <FurnizorTara>RO</FurnizorTara><FurnizorLocalitate>Cluj-Napoca</FurnizorLocalitate>
        <FurnizorJudet>CJ</FurnizorJudet><FurnizorAdresa>Str. A 1</FurnizorAdresa>
        <FurnizorTelefon>0740</FurnizorTelefon><FurnizorMail>a@b.ro</FurnizorMail>
        <FurnizorBanca>Banca X</FurnizorBanca><FurnizorIBAN>RO49AAAA1B31007593840000</FurnizorIBAN>
        <FurnizorInformatiiSuplimentare>program scurt</FurnizorInformatiiSuplimentare>
        <ClientCIF>1235</ClientCIF>";
    let invoice = format!(
        "<Facturi><Factura><Antet>{header}<FacturaNumar>C1</FacturaNumar>
         <FacturaData>05.02.2026</FacturaData><FacturaAccize>12.50</FacturaAccize>
         </Antet><Detalii><Continut>
         <Linie><LinieNrCrt>2</LinieNrCrt><Descriere>Al doilea</Descriere><Cantitate>1</Cantitate>
          <Pret>2</Pret></Linie>
         <Linie><LinieNrCrt>1</LinieNrCrt><Descriere>Primul</Descriere><Cantitate>1</Cantitate>
          <Pret>1</Pret><Activitate>Montaj</Activitate></Linie>
         </Continut></Detalii></Factura></Facturi>"
    );
    let report = run(
        &mut ledger,
        ImportKind::Invoices,
        "F.xml",
        invoice.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&report), [Outcome::Added], "{:?}", report.rows);
    let supplier = ledger.partners(PartnerKind::Supplier).unwrap().remove(0);
    let fields = [
        &supplier.name,
        &supplier.tax_code,
        &supplier.trade_register,
        &supplier.country,
        &supplier.city,
        &supplier.county,
        &supplier.address,
        &supplier.phone,
        &supplier.email,
        &supplier.bank,
        &supplier.iban,
        &supplier.notes,
    ];
    let expected = [
        "Complet SRL",
        "RO1243",
        "J12/1/2020",
        "RO",
        "Cluj-Napoca",
        "CJ",
        "Str. A 1",
        "0740",
        "a@b.ro",
        "Banca X",
        "RO49AAAA1B31007593840000",
        "Capital social: 300; program scurt",
    ];
    assert_eq!(fields.map(String::as_str), expected);
    let document = ledger
        .documents(Direction::In, &DocumentFilter::default())
        .unwrap()
        .remove(0);
    assert_eq!(document.header.notes, "Accize: 12.50");
    let lines = ledger.lines(document.id).unwrap();
    let names: Vec<&str> = lines.iter().map(|l| l.name.as_str()).collect();
    // The order of the file, as the reference program keeps it; the line numbers do not move a line.
    assert_eq!(names, ["Al doilea", "Primul"]);
    let history = ledger.operations(&Default::default(), 100).unwrap();
    assert!(
        history.iter().any(|l| l.action.contains("activitate")),
        "the activity {} was set on a line",
        activity.id
    );
}

#[test]
fn order_lines_find_their_article_by_barcode_or_code() {
    let mut ledger = books();
    let item = |name: &str, barcode: &str| Item {
        name: name.into(),
        item_type: "01".into(),
        unit: "BUC".into(),
        barcode: barcode.into(),
        ..Item::default()
    };
    let [barcoded, coded, _named] = [
        item("Cu cod de bare", "4006381333931"),
        item("Cu cod", ""),
        item("Cu nume", ""),
    ]
    .map(|i| ledger.save_item(&user(), None, &i).unwrap());
    let orders = format!(
        "<Comenzi><Comanda><Antet><FurnizorNume>Depozit</FurnizorNume><FurnizorCIF>1243</FurnizorCIF>
         <ClientCIF>1235</ClientCIF><ComandaData>03.02.2026</ComandaData></Antet><Detalii><Continut>
         <Linie><Descriere>x</Descriere><CodBare>4006381333931</CodBare><Cantitate>1</Cantitate></Linie>
         <Linie><Descriere>y</Descriere><CodArticolFurnizor>{}</CodArticolFurnizor><UM>KG</UM>
          <Cantitate>1</Cantitate></Linie>
         <Linie><Descriere>cu nume</Descriere><Cantitate>1</Cantitate></Linie>
         <Linie><Descriere>Necunoscut</Descriere><Cantitate>1</Cantitate></Linie>
         </Continut></Detalii></Comanda></Comenzi>",
        coded.code
    );
    let report = run(
        &mut ledger,
        ImportKind::Orders,
        "C.xml",
        orders.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&report), [Outcome::Added], "{:?}", report.rows);
    let message = &report.rows[0].message;
    assert!(message.contains("UM din fișier (KG)"), "{message}");
    assert!(message.contains("2 linii fără articol"), "{message}");
    let today = day("2026-02-05");
    let order = ledger.orders(&OrderFilter::default(), today).unwrap()[0].clone();
    // The company is the client, so this is an order to a supplier.
    assert_eq!(order.header.direction, Direction::In);
    assert_eq!(
        order.header.number, "1",
        "a number is given when the file has none"
    );
    let found: Vec<Option<i64>> = ledger
        .order(order.id, today)
        .unwrap()
        .lines
        .iter()
        .map(|l| l.input.item)
        .collect();
    assert_eq!(
        found,
        // The name alone says nothing, as in the reference program.
        [Some(barcoded.id), Some(coded.id), None, None]
    );
    // Either tag may carry our code, on either side.
    let swapped = format!(
        "<Comenzi><Comanda><Antet><FurnizorNume>Depozit</FurnizorNume><FurnizorCIF>1243</FurnizorCIF>
         <ClientCIF>1235</ClientCIF><ComandaData>07.02.2026</ComandaData></Antet><Detalii><Continut>
         <Linie><Descriere>w</Descriere><CodArticolClient>{}</CodArticolClient>
          <CodArticolFurnizor>AL-LOR</CodArticolFurnizor><Cantitate>1</Cantitate></Linie>
         </Continut></Detalii></Comanda></Comenzi>",
        coded.code
    );
    let report = run(
        &mut ledger,
        ImportKind::Orders,
        "C.xml",
        swapped.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&report), [Outcome::Added], "{:?}", report.rows);
    assert!(
        !report.rows[0].message.contains("fără articol"),
        "{}",
        report.rows[0].message
    );
    // An order from a customer reads the customer's code of the article.
    let from_customer = format!(
        "<Comenzi><Comanda><Antet><FurnizorCIF>1235</FurnizorCIF><ClientNume>Cumpărător</ClientNume>
         <ComandaData>04.02.2026</ComandaData></Antet><Detalii><Continut>
         <Linie><Descriere>z</Descriere><CodArticolClient>{}</CodArticolClient>
          <Cantitate>1</Cantitate></Linie></Continut></Detalii></Comanda></Comenzi>",
        coded.code
    );
    let report = run(
        &mut ledger,
        ImportKind::Orders,
        "C.xml",
        from_customer.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&report), [Outcome::Added], "{:?}", report.rows);
    let sale = ledger
        .orders(&OrderFilter::default(), today)
        .unwrap()
        .into_iter()
        .find(|o| o.header.direction == Direction::Out)
        .unwrap();
    let line = &ledger.order(sale.id, today).unwrap().lines[0];
    assert_eq!(line.input.item, Some(coded.id));

    // The partner code of the header wins over the name, and the order keeps its currency.
    let supplier = ledger.partners(PartnerKind::Supplier).unwrap().remove(0);
    let coded_header = format!(
        "<Comenzi><Comanda><Antet><FurnizorNume>Alt nume</FurnizorNume><ClientCIF>1235</ClientCIF>
         <Cod>{}</Cod><ComandaNumar>E1</ComandaNumar><ComandaData>04.02.2026</ComandaData>
         <ComandaMoneda>EUR</ComandaMoneda></Antet><Detalii><Continut>
         <Linie><Descriere>x</Descriere><Cantitate>1</Cantitate></Linie>
         </Continut></Detalii></Comanda></Comenzi>",
        supplier.code
    );
    run(
        &mut ledger,
        ImportKind::Orders,
        "C.xml",
        coded_header.as_bytes(),
        &options(),
    );
    assert_eq!(ledger.partners(PartnerKind::Supplier).unwrap().len(), 1);
    let orders = ledger.orders(&OrderFilter::default(), today).unwrap();
    let euro = orders.iter().find(|o| o.header.number == "E1").unwrap();
    assert_eq!(euro.header.currency, "EUR");
    assert_eq!(euro.header.partner, supplier.id);
    // An invoice line finds its article by the supplier's code.
    let invoice = format!(
        "<Facturi><Factura><Antet><FurnizorNume>Depozit</FurnizorNume><FurnizorCIF>1243</FurnizorCIF>
         <ClientCIF>1235</ClientCIF><FacturaNumar>S1</FacturaNumar><FacturaData>05.02.2026</FacturaData>
         </Antet><Detalii><Continut><Linie><Descriere>w</Descriere>
         <CodArticolFurnizor>{}</CodArticolFurnizor><Cantitate>1</Cantitate><Pret>3</Pret></Linie>
         </Continut></Detalii></Factura></Facturi>",
        coded.code
    );
    let report = run(
        &mut ledger,
        ImportKind::Invoices,
        "F.xml",
        invoice.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&report), [Outcome::Added], "{:?}", report.rows);
    let document = ledger
        .documents(Direction::In, &DocumentFilter::default())
        .unwrap()
        .remove(0);
    assert_eq!(ledger.lines(document.id).unwrap()[0].item, Some(coded.id));
}

/// The cases seen in the reference program: what tells a record apart and what an update may change.
#[test]
fn partners_and_items_are_matched_and_updated_as_in_saga() {
    let mut ledger = books();
    let import = |ledger: &mut Ledger, kind, name: &str, text: &str, sync: &str, update| {
        let options = ImportOptions {
            sync: sync.into(),
            update_existing: update,
            ..options()
        };
        run(ledger, kind, name, text.as_bytes(), &options)
    };
    let suppliers = "denumire;cod;codfiscal;localitate\n\
        Lieferant GmbH;1;DE123456789;Berlin\nPersoana;;;\nZero;;0000000000000;\n";
    import(
        &mut ledger,
        ImportKind::Suppliers,
        "f.csv",
        suppliers,
        "",
        true,
    );
    // The same foreign code is the same partner; another one under the same name is not.
    // Without a fiscal code, or with one of zeros, only the name is left.
    let second = "denumire;codfiscal\nAlt nume;DE123456789\nLieferant GmbH;DE999999999\n\
        Persoana;\nAltcineva;0000000000000\n";
    let report = import(
        &mut ledger,
        ImportKind::Suppliers,
        "f.csv",
        second,
        "",
        false,
    );
    assert_eq!(
        outcomes(&report),
        [
            Outcome::Skipped,
            Outcome::Added,
            Outcome::Skipped,
            Outcome::Added
        ],
        "{:?}",
        report.rows
    );
    // A code that exists says the partner. It takes what the row has, never the name.
    let third = "denumire;cod;codfiscal;localitate\nAlt nume;1;RO98765438;Iasi\n";
    let report = import(&mut ledger, ImportKind::Suppliers, "f.csv", third, "", true);
    assert_eq!(outcomes(&report), [Outcome::Updated]);
    assert!(
        report.rows[0]
            .message
            .contains("există pentru „Lieferant GmbH”")
    );
    let all = ledger.partners(PartnerKind::Supplier).unwrap();
    let first = all.iter().find(|p| p.code == "1").unwrap();
    assert_eq!(
        (
            first.name.as_str(),
            first.tax_code.as_str(),
            first.city.as_str()
        ),
        ("Lieferant GmbH", "RO98765438", "Iasi")
    );
    let report = import(
        &mut ledger,
        ImportKind::Suppliers,
        "f.csv",
        third,
        "none",
        false,
    );
    assert_eq!(outcomes(&report), [Outcome::Failed], "the code is taken");

    // Wrong codes are left out, not the article. The price without VAT wins.
    let items = "<Articole><Linie><Denumire>Gama</Denumire><Tip>01</Tip><TVA>21</TVA>\
        <Pret>10.00</Pret><Pret_TVA>15.00</Pret_TVA><Cod_CPV>abc</Cod_CPV>\
        <Cod_bare>5940000000011</Cod_bare></Linie></Articole>";
    let report = import(&mut ledger, ImportKind::Items, "ART.xml", items, "", false);
    assert_eq!(outcomes(&report), [Outcome::Added], "{:?}", report.rows);
    assert!(report.rows[0].message.contains("codul CPV „abc”"));
    let item = ledger.items().unwrap().remove(0);
    assert_eq!(item.cpv_code, "");
    assert_eq!(item.price.unwrap().to_string(), "10.0000");
    // By name the barcode says nothing; by barcode the name says nothing and stays.
    let renamed = "denumire;tip;um;codbare\nAlta;01;SET;5940000000011\n";
    let report = import(
        &mut ledger,
        ImportKind::Items,
        "a.csv",
        renamed,
        "barcode",
        true,
    );
    assert_eq!(outcomes(&report), [Outcome::Updated], "{:?}", report.rows);
    let item = ledger.items().unwrap().remove(0);
    assert_eq!((item.name.as_str(), item.unit.as_str()), ("Gama", "SET"));
    let report = import(&mut ledger, ImportKind::Items, "a.csv", renamed, "", false);
    assert_eq!(outcomes(&report), [Outcome::Added]);
    let report = import(
        &mut ledger,
        ImportKind::Items,
        "a.csv",
        renamed,
        "none",
        false,
    );
    assert_eq!(outcomes(&report), [Outcome::Added], "all rows come in");
    assert_eq!(ledger.items().unwrap().len(), 3);
}

/// What the reference program does with the files of invoices that are not complete.
#[test]
fn an_incomplete_invoice_is_filled_as_in_saga() {
    let mut ledger = books();
    let supplier = "<Furnizori><Linie><Denumire>Unu</Denumire><Cod_fiscal>98765438</Cod_fiscal>\
        </Linie></Furnizori>";
    run(
        &mut ledger,
        ImportKind::Suppliers,
        "FUR.xml",
        supplier.as_bytes(),
        &options(),
    );
    // No name for a known fiscal code, no due date, a warehouse that does not exist, a line
    // without an account after one with it, and a VAT that no rate gives.
    let invoice = "<Facturi><Factura><Antet><FurnizorCIF>98765438</FurnizorCIF>\
        <ClientCIF>1235</ClientCIF><FacturaNumar>N1</FacturaNumar>\
        <FacturaData>05.02.2026</FacturaData></Antet><Detalii><Continut>\
        <Linie><Descriere>Combustibil</Descriere><Cantitate>1</Cantitate><Pret>100</Pret>\
          <Valoare>100.00</Valoare><ProcTVA>21</ProcTVA><TVA>11.00</TVA><Cont>6022</Cont>\
          <Gestiune>9999</Gestiune></Linie>\
        <Linie><Descriere>Alt combustibil</Descriere><Cantitate>1</Cantitate><Pret>10</Pret>\
          <ProcTVA>21</ProcTVA></Linie>\
        </Continut></Detalii></Factura></Facturi>";
    let report = run(
        &mut ledger,
        ImportKind::Invoices,
        "F.xml",
        invoice.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&report), [Outcome::Added], "{:?}", report.rows);
    let message = &report.rows[0].message;
    assert!(message.contains("gestiunea „9999” nu există"), "{message}");
    assert!(message.contains("TVA din fișier (11.00)"), "{message}");
    let document = ledger
        .documents(Direction::In, &DocumentFilter::default())
        .unwrap()
        .remove(0);
    assert_eq!(document.header.due, Some(day("2026-02-05")));
    let lines = ledger.lines(document.id).unwrap();
    assert_eq!(lines[1].account.as_str(), "6022");
}

/// Seen in the reference program: the header of an invoice changes a known partner when the box is ticked,
/// and a place that it cannot read does not stop the invoice.
#[test]
fn an_invoice_updates_the_partner_when_asked() {
    let mut ledger = books();
    let invoice = |number: &str, extra: &str| {
        format!(
            "<Facturi><Factura><Antet><FurnizorNume>Alt nume</FurnizorNume>\
             <FurnizorCIF>98765438</FurnizorCIF><ClientCIF>1235</ClientCIF>{extra}\
             <FacturaNumar>{number}</FacturaNumar><FacturaData>05.02.2026</FacturaData></Antet>\
             <Detalii><Continut><Linie><Descriere>x</Descriere><Cantitate>1</Cantitate>\
             <Pret>1</Pret></Linie></Continut></Detalii></Factura></Facturi>"
        )
    };
    let import = |ledger: &mut Ledger, text: String, update| {
        let options = ImportOptions {
            update_existing: update,
            ..options()
        };
        run(
            ledger,
            ImportKind::Invoices,
            "F.xml",
            text.as_bytes(),
            &options,
        )
    };
    let first =
        "<FurnizorTara>Franta</FurnizorTara><FurnizorNrRegCom>J32/1/2026</FurnizorNrRegCom>";
    let report = import(&mut ledger, invoice("1", first), false);
    let message = &report.rows[0].message;
    assert!(
        message.contains("„Franta” nu este un cod de țară"),
        "{message}"
    );
    let second =
        "<FurnizorJudet>Sibiu</FurnizorJudet><FurnizorNrRegCom>J32/88/2026</FurnizorNrRegCom>";
    let partner = |ledger: &Ledger| ledger.partners(PartnerKind::Supplier).unwrap().remove(0);
    import(&mut ledger, invoice("2", second), false);
    assert_eq!(partner(&ledger).trade_register, "J32/1/2026");
    import(&mut ledger, invoice("3", second), true);
    let updated = partner(&ledger);
    assert_eq!(
        (updated.trade_register.as_str(), updated.county.as_str()),
        ("J32/88/2026", "SB")
    );
    assert_eq!(updated.name, "Alt nume");
}

/// Seen in the reference program: a line of the register with a number and a day that are there already is
/// left out whatever its sum, and its journal files name the accounts `cont_d` and `cont_c`.
#[test]
fn money_and_journal_files_are_told_apart_as_in_saga() {
    let mut ledger = books();
    let line = |number: &str, sum: &str| {
        format!(
            "<Linie><Data>05.02.2026</Data><Numar>{number}</Numar><Suma>{sum}</Suma>\
             <Cont>5311</Cont></Linie>"
        )
    };
    let collect = |ledger: &mut Ledger, lines: String| {
        let text = format!("<Incasari>{lines}</Incasari>");
        let report = run(
            ledger,
            ImportKind::Receipts,
            "I.xml",
            text.as_bytes(),
            &options(),
        );
        outcomes(&report)
    };
    // Two lines of one file can share a number: each pays for something else.
    let twice = line("7", "10") + &line("7", "20");
    assert_eq!(collect(&mut ledger, twice), [Outcome::Added; 2]);
    assert_eq!(collect(&mut ledger, line("7", "30")), [Outcome::Skipped]);

    let csv = "data;ndp;cont_d;cont_c;suma;explicatie;NR. DOC\n05.02.2026;N1;628;5121;12;Taxa;\n";
    let report = run(
        &mut ledger,
        ImportKind::Entries,
        "note.csv",
        csv.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&report), [Outcome::Added], "{:?}", report.rows);
    let entries = ledger
        .entries(day("2026-02-05"), day("2026-02-05"))
        .unwrap();
    let entry = entries.iter().find(|e| e.document == "N1").unwrap();
    assert_eq!(
        (entry.debit.as_str(), entry.credit.as_str()),
        ("628", "5121")
    );
}

/// The number of an article on scales: column PLU of a spreadsheet, and back in the XML file.
#[test]
fn the_plu_number_of_an_article_is_imported_and_exported() {
    let mut ledger = books();
    let table = "DENUMIRE;TIP;PLU\nMere;01;77\nPere;01;78.00\nNuci;01;\nProst;01;7a\n";
    let report = run(
        &mut ledger,
        ImportKind::Items,
        "art.csv",
        table.as_bytes(),
        &options(),
    );
    use Outcome::{Added, Failed};
    assert_eq!(outcomes(&report), [Added, Added, Added, Failed]);
    let numbers =
        |ledger: &Ledger| -> Vec<u32> { ledger.items().unwrap().iter().map(|i| i.plu).collect() };
    assert_eq!(numbers(&ledger), [77, 78, 0]);
    // A file that says nothing about it leaves the number alone.
    let update = ImportOptions {
        update_existing: true,
        ..options()
    };
    let units = "COD;DENUMIRE;UM\n00000001;Mere;KG\n";
    run(
        &mut ledger,
        ImportKind::Items,
        "um.csv",
        units.as_bytes(),
        &update,
    );
    assert_eq!(numbers(&ledger), [77, 78, 0]);

    let company = Company::default();
    let xml = ledger
        .export_xml(ImportKind::Items, &company, None, None)
        .unwrap();
    let mut copy = books();
    run(
        &mut copy,
        ImportKind::Items,
        "art.xml",
        xml.as_bytes(),
        &options(),
    );
    assert_eq!(numbers(&copy), [77, 78, 0]);

    // Two articles with one number are a question.
    let asking = libreconta_core::ledger::Actor {
        confirmed: false,
        ..user()
    };
    let pears = ledger.items().unwrap().remove(1);
    let same = Item { plu: 77, ..pears };
    let question = ledger.confirm_item(&asking, Some(same.id), &same);
    assert!(question.unwrap_err().to_string().contains("Codul PLU 77"));
}

#[test]
fn a_table_with_the_column_names_of_the_reference_makes_a_sale() {
    let mut ledger = books();
    let csv = "NR_IESIRE;DATA;CLIENT;DENUMIRE;CANTITATE;PRET;P_TVA;CONT\n\
               T1;05.02.2026;CLIENT TABEL;Montaj;2;50;21;704\n";
    let made = run(
        &mut ledger,
        ImportKind::Invoices,
        "vanzari.csv",
        csv.as_bytes(),
        &options(),
    );
    assert_eq!(outcomes(&made), [Outcome::Added], "{:?}", made.rows);
    let sale = &ledger
        .documents(Direction::Out, &DocumentFilter::default())
        .unwrap()[0];
    assert_eq!(
        (sale.header.number.as_str(), sale.partner_name.as_str()),
        ("T1", "CLIENT TABEL")
    );
    let line = &ledger.lines(sale.id).unwrap()[0];
    assert_eq!(
        (line.account.to_string(), sale.total.to_string()),
        ("704".to_owned(), "121.00".to_owned())
    );
}
