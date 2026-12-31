//! Statements known by their column names and the payment files of the banks. Every sample
//! here is made up, with the column names of the published layouts.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use common::fiscal::{company, partner, signed_books};
use common::payroll::{hire, popescu};
use common::*;
use libreconta_core::Error;
use libreconta_core::bank_import::{BankFile, BankTransaction, parse_statement};
use libreconta_core::bank_payments::{
    PaymentBatch, PaymentChoices, PaymentFile, PaymentFormat, payment_file,
};
use libreconta_core::company::Company;
use libreconta_core::credit_transfer::{Transfer, iban};
use libreconta_core::document::Direction;
use libreconta_core::hr::CardAmount;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::sheet::{Cell, write_xlsx};

/// A made-up account with correct check digits.
fn account(bank: &str, number: u64) -> String {
    let national = format!("{bank}{number:016}");
    let mut rest = 0_u32;
    for c in format!("{national}RO00").chars() {
        let value = c.to_digit(36).unwrap();
        rest = (rest * if value > 9 { 100 } else { 10 } + value) % 97;
    }
    let made = format!("RO{:02}{national}", 98 - rest);
    assert_eq!(iban(&made).as_deref(), Some(made.as_str()));
    made
}

fn read(name: &str, content: &[u8]) -> BankFile {
    parse_statement(name, content, &BTreeMap::new()).unwrap()
}

/// `date, signed amount, name, reference, details` of each line.
fn lines(file: &BankFile) -> Vec<(String, String, String, String, String)> {
    file.transactions
        .iter()
        .map(|t: &BankTransaction| {
            let sign = if t.incoming { "+" } else { "-" };
            (
                t.date.to_string(),
                format!("{sign}{}", t.amount),
                t.name.clone(),
                t.reference.clone(),
                t.details.clone(),
            )
        })
        .collect()
}

fn row(date: &str, amount: &str, name: &str, reference: &str, details: &str) -> [String; 5] {
    [date, amount, name, reference, details].map(str::to_owned)
}

fn expect(file: &BankFile, format: &str, rows: &[[String; 5]]) {
    assert_eq!(file.format, format);
    let found: Vec<[String; 5]> = lines(file)
        .into_iter()
        .map(|(a, b, c, d, e)| [a, b, c, d, e])
        .collect();
    assert_eq!(found, rows);
}

#[test]
fn banca_transilvania_in_both_variants() {
    let own = account("BTRL", 1);
    let text = format!(
        "Numar cont:,{own} RON\r\nPerioada:,01.01.2026-31.01.2026\r\nGasit:,2 Tranzactii.\r\n\
         Rezultat cautare\r\n\
         Data tranzactie,Data valuta:,Descriere:,Referinta tranzactiei,Debit,Credit,Sold contabil\r\n\
         2026-01-31,2026-01-31,\"Abonament BT 24\",066X1,\"-1.00\",,\"37.48\"\r\n\
         2026-01-31,2026-01-31,\"Incasare factura 101\",066X2,,\"1,250.00\",\"1,287.48\"\r\n"
    );
    let file = read("extras.csv", text.as_bytes());
    expect(
        &file,
        "Extras Banca Transilvania",
        &[
            row("2026-01-31", "-1.00", "", "066X1", "Abonament BT 24"),
            row(
                "2026-01-31",
                "+1250.00",
                "",
                "066X2",
                "Incasare factura 101",
            ),
        ],
    );
    assert_eq!(
        (file.iban.as_str(), file.currency.as_str()),
        (own.as_str(), "RON")
    );

    // Semicolons, comma decimals, diacritics and capitals.
    let other = account("INGB", 2);
    let text = format!(
        "\"Numar cont:\";{own};;;;;\r\n\"Moneda cont\";RON;;;;;\r\n\
         DATA TRANZACȚIE;Data valută;Referința;Tip tranzacție;Descriere;Debit;Credit\r\n\
         05/02/2026;05/02/2026;R1;Plata OP;Plata factura FF22 {other};-1.234,56;\r\n"
    );
    let file = read("extras.csv", text.as_bytes());
    let details = format!("Plata OP; Plata factura FF22 {other}");
    expect(
        &file,
        "Extras Banca Transilvania (cu tipul tranzacției)",
        &[row("2026-02-05", "-1234.56", "", "R1", &details)],
    );
    // The account of the other side is found in the details.
    assert_eq!(file.transactions[0].iban, other);
}

#[test]
fn bcr_names_the_payer_in_its_details() {
    let own = account("RNCB", 1);
    let from = account("BTRL", 3);
    let header = "Data emitere extras,Ora emitere extras,Data inceput,Data finala,Valuta,Curs BNR,\
                  Contul pentru care s-a generat extrasul,Tip produs,Titular cont,\
                  Sold contabil initial,Data finalizarii tranzactiei,Ora finalizare tranzactie,\
                  Tranzactii finalizate (detalii),Referinta Oper. Document,Debit (suma),\
                  Credit (suma),Total debit (suma),Total credit (suma),Sold contabil final,\
                  Sume blocate,Sold disponibil,Plafon disponibil din linii de credit";
    let text = format!(
        "{header}\r\n28.02.2026,14:38,01.02.2026,28.02.2026,RON,,{own},Cont curent,FIRMA,\
         \"100,486.08\",10.02.2026,11:33,\"Platitor: ALFA TEST SRL; {from}; CODFISC 0\",REF 1,\
         0.00,\"1.048,18\",0.00,0.00,0.00,0.00,0.00,0.00\r\n"
    );
    let file = read("bcr.csv", text.as_bytes());
    let details = format!("Platitor: ALFA TEST SRL; {from}; CODFISC 0");
    expect(
        &file,
        "Extras BCR (e-BCR, George)",
        &[row(
            "2026-02-10",
            "+1048.18",
            "ALFA TEST SRL",
            "REF 1",
            &details,
        )],
    );
    assert_eq!(file.iban, own);
    assert_eq!(file.transactions[0].iban, from);
}

#[test]
fn ing_transactions_take_many_rows() {
    let from = account("BTRL", 4);
    // Eight columns, then the variant whose values stand one cell before their names.
    let eight = format!(
        "Titular cont: PERSOANA,,,,,,,\r\nData,,,Detalii tranzactie,Debit,,Credit,Balanta\r\n\
         24 septembrie 2026,,,Cumparare POS,\"39,52\",,,\"6.745,27\"\r\n\
         ,,,Data finalizarii (decontarii): 24-09-2026,,,,\r\n\
         23 septembrie 2026,,,Incasare,,,\"1.193,00\",\"6.814,29\"\r\n\
         ,,,Ordonator:BETA TEST SRL,,,,\r\n,,,Din contul:{from},,,,\r\n,,,Referinta:778899,,,,\r\n\
         ,,,Sold final,,,\"6.745,27\",\r\n"
    );
    let file = read("ing.csv", eight.as_bytes());
    let details = format!("Incasare; Ordonator:BETA TEST SRL; Din contul:{from}; Referinta:778899");
    expect(
        &file,
        "Extras ING",
        &[
            row(
                "2026-09-24",
                "-39.52",
                "",
                "",
                "Cumparare POS; Data finalizarii (decontarii): 24-09-2026",
            ),
            row(
                "2026-09-23",
                "+1193.00",
                "BETA TEST SRL",
                "778899",
                &details,
            ),
        ],
    );
    assert_eq!(file.transactions[1].iban, from);
    let ten = "Titular cont: DL PERSOANA,,,,,,,,,\r\nCNP: 1000000000000,,,,,,,,,\r\n\
               ,Data,,,Detalii tranzactie,,,Debit,,Credit\r\n\
               01 octombrie 2026,,,Cumparare POS,,,\"33,50\",,,\r\n\
               02 octombrie 2026,,,Incasare,,,,,\"7,00\",\r\n";
    let file = read("ing.csv", ten.as_bytes());
    expect(
        &file,
        "Extras ING",
        &[
            row("2026-10-01", "-33.50", "", "", "Cumparare POS"),
            row("2026-10-02", "+7.00", "", "", "Incasare"),
        ],
    );
    assert_eq!(file.iban, "");
}

fn sheet(rows: &[&[&str]]) -> Vec<u8> {
    let cells: Vec<Vec<Cell>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|c| match c.strip_prefix('#') {
                    Some(number) => Cell::Number(number.to_owned()),
                    None => Cell::Text((*c).to_owned()),
                })
                .collect()
        })
        .collect();
    write_xlsx("Pagina 1", &cells).unwrap()
}

#[test]
fn a_raiffeisen_workbook_with_text_above_the_table() {
    let own = account("RZBR", 1);
    let other = account("BTRL", 5);
    let file = sheet(&[
        &["Data generare extras:", "25/02/26"],
        &[],
        &["Cod IBAN:", &own, "Tip cont:", "curent", "Valuta:", "LEI"],
        &[
            "Sold initial",
            "Rulaj debitor",
            "Rulaj creditor",
            "Sold final",
        ],
        &["#1", "#2", "#3", "#4"],
        &[
            "Data inregistrare",
            "Data tranzactiei",
            "Suma debit",
            "Suma credit",
            "Nr. OP",
            "Cod fiscal beneficiar",
            "Ordonator final",
            "Beneficiar final",
            "Nume/Denumire ordonator/beneficiar",
            "Denumire Banca ordonator/ beneficiar",
            "Nr. cont in/din care se efectueaza tranzactiile",
            "Descrierea tranzactiei",
        ],
        &[],
        &[
            "13/02/2026",
            "13/02/2026",
            "",
            "#254.4",
            "17",
            "",
            "",
            "",
            "GAMA TEST SRL",
            "Banca",
            &other,
            "c/v factura 101",
        ],
        &[
            "14/02/2026",
            "14/02/2026",
            "#6.745",
            "",
            "18",
            "",
            "",
            "",
            "",
            "",
            "",
            "taxa",
        ],
    ]);
    let file = read("extras.xlsx", &file);
    expect(
        &file,
        "Extras Raiffeisen",
        &[
            row(
                "2026-02-13",
                "+254.40",
                "GAMA TEST SRL",
                "17",
                "c/v factura 101",
            ),
            row("2026-02-14", "-6.75", "", "18", "taxa"),
        ],
    );
    assert_eq!(
        (file.iban.as_str(), file.currency.as_str()),
        (own.as_str(), "RON")
    );
}

const REVOLUT: &str = "Date started (UTC),Date completed (UTC),ID,Type,State,Description,Reference,\
     Payer,Orig currency,Orig amount,Payment currency,Amount,Total amount,Exchange rate,Fee,\
     Fee currency,Balance\n\
     2026-03-03,2026-03-03,a1,TRANSFER,COMPLETED,Plata client,INV-5,DELTA TEST,EUR,1500.00,EUR,\
     1500.00,1500.00,,0.00,EUR,2485.00\n\
     2026-03-04,30/03/2026,a2,TRANSFER,COMPLETED,To Furnizor,F 9,,RON,-100,RON,-100.00,-101.50,,\
     1.50,RON,10.00\n\
     2026-03-05,2026-03-05,a3,CARD,DECLINED,To Altcineva,,,RON,-5,RON,-5.00,-5.00,,0.00,RON,10.00\n";

#[test]
fn revolut_and_wise() {
    let file = read("revolut.csv", REVOLUT.replace("EUR", "RON").as_bytes());
    expect(
        &file,
        "Extras Revolut Business",
        &[
            row(
                "2026-03-03",
                "+1500.00",
                "DELTA TEST",
                "a1",
                "Plata client; INV-5",
            ),
            row(
                "2026-03-30",
                "-100.00",
                "To Furnizor",
                "a2",
                "To Furnizor; F 9",
            ),
            row(
                "2026-03-30",
                "-1.50",
                "",
                "a2",
                "Comision Revolut, tranzacția a2",
            ),
        ],
    );
    assert!(
        file.notes[0].contains("1 rânduri nefinalizate"),
        "{:?}",
        file.notes
    );
    // Two currencies in one file: the account takes its own.
    let mixed = read("revolut.csv", REVOLUT.as_bytes());
    assert_eq!(
        (mixed.currency.as_str(), mixed.transactions.len()),
        ("RON", 2)
    );
    assert!(mixed.notes[0].contains("alte monede"), "{:?}", mixed.notes);
    let ledger = books();
    let found = ledger
        .preview_statement(&sym("5124"), "r.csv", REVOLUT.as_bytes(), &BTreeMap::new())
        .unwrap();
    assert_eq!(
        (found.file.currency.as_str(), found.proposals.len()),
        ("EUR", 1)
    );

    let wise = "\"TransferWise ID\",Date,\"Date Time\",Amount,Currency,Description,\
        \"Payment Reference\",\"Running Balance\",\"Exchange From\",\"Exchange To\",\
        \"Exchange Rate\",\"Payer Name\",\"Payee Name\",\"Payee Account Number\",Merchant,\
        \"Total fees\"\n\
        TRANSFER-1,15-10-2026,\"15-10-2026 09:12:03.877\",-650.00,GBP,\"Sent money\",\
        \"Rent\",778.32,,,,,\"Oak Test Ltd\",00000000,,0.41\n";
    let file = read("wise.csv", wise.as_bytes());
    expect(
        &file,
        "Extras Wise",
        &[row(
            "2026-10-15",
            "-650.00",
            "Oak Test Ltd",
            "TRANSFER-1",
            "Sent money; Rent",
        )],
    );
    assert_eq!(file.currency, "GBP");
}

#[test]
fn paypal_payu_netopia_and_euplatesc() {
    // The month first, as an American account writes it; a memo and a pending row.
    let paypal = "\"Date\",\"Time\",\"TimeZone\",\"Name\",\"Type\",\"Status\",\"Currency\",\
        \"Gross\",\"Fee\",\"Net\",\"Transaction ID\",\"Invoice Number\",\"Balance Impact\"\n\
        \"2/13/2026\",\"10:00:00\",\"CET\",\"Ana Test\",\"Payment\",\"Completed\",\"EUR\",\
        \"1,234.50\",\"-35.10\",\"1,199.40\",\"TX1\",\"WC-5521\",\"Credit\"\n\
        \"2/14/2026\",\"10:00:00\",\"CET\",\"Ana Test\",\"Authorization\",\"Pending\",\"EUR\",\
        \"5.00\",\"0.00\",\"5.00\",\"TX2\",\"\",\"Memo\"\n";
    let file = read("Download.CSV", paypal.as_bytes());
    expect(
        &file,
        "Activitate PayPal",
        &[
            row(
                "2026-02-13",
                "+1234.50",
                "Ana Test",
                "TX1",
                "Comanda WC-5521",
            ),
            row(
                "2026-02-13",
                "-35.10",
                "",
                "TX1",
                "Comision PayPal, tranzacția TX1",
            ),
        ],
    );
    assert_eq!(file.currency, "EUR");
    // The tab file of the same report.
    let tab = paypal.replace("\",\"", "\"\t\"");
    assert_eq!(read("Download.TAB", tab.as_bytes()).transactions.len(), 2);

    let payu = "\u{feff}Type of operation;Date;Time;Trans ID;Amount;Account balance;\
        Change account balance;Order ID;Description;Commission;Commission currency;Currency\n\
        t;23.03.2026;05:03:08;900;33.82;3744.44;true;1234;Comanda magazin;-1.28;RON;RON\n\
        w;2026-03-24;05:03:08;901;-30.00;3714.44;true;;Retragere;;;RON\n\
        nt;24.03.2026;05:03:08;902;5.00;3714.44;false;;Fara miscare;;;RON\n";
    let file = read("payu.csv", payu.as_bytes());
    expect(
        &file,
        "Raport PayU",
        &[
            row(
                "2026-03-23",
                "+33.82",
                "",
                "900",
                "Comanda 1234; Comanda magazin",
            ),
            row(
                "2026-03-23",
                "-1.28",
                "",
                "900",
                "Comision PayU, tranzacția 900",
            ),
            row("2026-03-24", "-30.00", "", "901", "Retragere"),
        ],
    );

    let netopia = sheet(&[
        &[
            "ID Trx",
            "Magazin",
            "Id Comanda",
            "Data platii",
            "Data operatiei",
            "Procesat",
            "Creditat",
            "Comision",
            "export_trbVatValue",
            "Moneda",
            "Prenume",
            "Nume",
            "Descriere",
        ],
        &[
            "#73",
            "Test",
            "c0mand4",
            "2026-09-10 0:00:00",
            "2026-09-06",
            "#101.2",
            "#10",
            "#2",
            "#0",
            "RON",
            "Vasile",
            "Test",
            "Plata online",
        ],
    ]);
    let details = "Comanda c0mand4; Plata online";
    expect(
        &read("netopia.xlsx", &netopia),
        "Decont Netopia",
        &[
            row("2026-09-10", "+101.20", "Vasile Test", "c0mand4", details),
            row(
                "2026-09-10",
                "-10.00",
                "Vasile Test",
                "c0mand4",
                &format!("Rambursare Netopia; {details}"),
            ),
            row(
                "2026-09-10",
                "-2.00",
                "",
                "c0mand4",
                "Comision Netopia, tranzacția c0mand4",
            ),
        ],
    );

    let euplatesc = "MerchantID;InvoiceId;Descriere;Nume client;;Suma;Moneda;Data Aprobarii;\
        Ora aprobarii;Data incasarii;Suma refund;RRN;Minim1RON;Diff1RON;Rate\n\
        1;1239;statie de incarcare 6;Ion Test;;649;RON;2/12/2026;05:04:50;7/12/2026;0;337;6,74;0;\n";
    expect(
        &read("ep.csv", euplatesc.as_bytes()),
        "Decont euPlatesc",
        &[
            row(
                "2026-12-07",
                "+649.00",
                "Ion Test",
                "337",
                "Comanda 1239; statie de incarcare 6",
            ),
            row(
                "2026-12-07",
                "-6.74",
                "",
                "337",
                "Comision euPlatesc, tranzacția 337",
            ),
        ],
    );
}

#[test]
fn the_cash_on_delivery_of_five_couriers() {
    let fan = "OrasDestinatar;Data AWB;SumaDeIncasat;Nr AWB;Expeditor;Destinatar;Continut;PersD;\
        Centru_cost\nZalau;01.09.2026;24;'5244700000003;Noi;Omega Test SRL;textile;;\n";
    expect(
        &read("fan.csv", fan.as_bytes()),
        "Borderou ramburs FAN Courier",
        &[row(
            "2026-09-01",
            "+24.00",
            "Omega Test SRL",
            "5244700000003",
            "Ramburs FAN, AWB 5244700000003; textile",
        )],
    );

    // Two rows of names, and a total at the end.
    let cargus = sheet(&[
        &[
            "Expeditie tur",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "Chitanta ramburs",
        ],
        &[
            "Awb",
            "Serie client",
            "Data tur",
            "Livrata",
            "Destinatar",
            "Oras",
            "Judet",
            "Observatii",
            "Data",
            "Numar",
            "Suma",
            "Data OP",
            "Numar OP",
            "Beneficiar plata",
            "RefExp1",
            "RefExp2",
            "RefFact",
        ],
        &[
            "ZNWR1U",
            "",
            "2026-10-05",
            "2026-10-08 14:47",
            "Maria Test",
            "Sibiu",
            "Sibiu",
            "",
            "2026-10-09",
            "SR1",
            "#189",
            "2026-10-10",
            "955",
            "Noi",
            "2429",
            "",
            "101",
        ],
        &["", "", "", "", "", "", "", "", "", "#1", "#189"],
    ]);
    expect(
        &read("cargus.xlsx", &cargus),
        "Borderou ramburs Cargus",
        &[row(
            "2026-10-10",
            "+189.00",
            "Maria Test",
            "ZNWR1U",
            "Ramburs Cargus, AWB ZNWR1U; Ref. 2429; Factura 101",
        )],
    );

    let sameday = "AWB,Nume destinatar,Judet destinatar,Oras destinatar,Adresa destinatar,\
        Adresa ridicare,Referinta client,Suma ramburs,Data,Data colectare ramburs,\
        Numar colete livrate\n1emg1,Ion Test,Cluj,Cluj,x,,16953759,254.4,5/10/2026,5/21/2026,1\n";
    expect(
        &read("sameday.csv", sameday.as_bytes()),
        "Borderou ramburs Sameday",
        &[row(
            "2026-05-21",
            "+254.40",
            "Ion Test",
            "1emg1",
            "Ramburs Sameday, AWB 1emg1; Comanda 16953759",
        )],
    );

    let dpd = "Line,Waybill,Pickup date,Delivery date,Sender,Recipient,Note(Client),Reference 1,\
        Reference 2,OrderID,Amount,Currency\n\
        1,\"80,009,251,583\",02.10.2026,05.10.2026,Noi,IONESCU TEST (s. VALEA),,ff 14920,,,131.75,RON\n";
    let file = read("dpd.csv", dpd.as_bytes());
    expect(
        &file,
        "Borderou ramburs DPD",
        &[row(
            "2026-10-05",
            "+131.75",
            "IONESCU TEST",
            "80009251583",
            "Ramburs DPD, AWB 80009251583; ff 14920",
        )],
    );
    assert_eq!(file.currency, "RON");

    // The day of the transfer stands above the table; the currency has no name.
    let gls = sheet(&[
        &["GLS General Logistics Systems Romania SRL"],
        &["Data tranferarii banilor: 06.09.2026"],
        &[
            "Număr referinta",
            "Număr colet",
            "Referire la ramb.",
            "Livrat la data",
            "Sumă ramburs",
            "",
            "PostalAddr",
        ],
        &[
            "4179715",
            "27057897",
            "Plata comanda nr: 52",
            "31.08.2026",
            "#338",
            "RON",
            "Maria Test     RO-500004 Timisoara",
        ],
    ]);
    let file = read("gls.xlsx", &gls);
    expect(
        &file,
        "Borderou ramburs GLS",
        &[row(
            "2026-09-06",
            "+338.00",
            "Maria Test",
            "27057897",
            "Ramburs GLS, AWB 27057897; Plata comanda nr: 52; Ref. 4179715",
        )],
    );
    assert_eq!(file.currency, "RON");
}

#[test]
fn other_tables_keep_the_chosen_columns() {
    // A title above the table of an unknown layout is not guessed at.
    let file = read("x.csv", b"data;suma;nume\n01.02.2026;5,00;Ion\n");
    assert_eq!((file.format, file.transactions.len()), ("CSV", 1));
    // A workbook takes its first row with a cell for the names.
    let workbook = sheet(&[&[], &["Cand", "Cat"], &["01.02.2026", "#5"]]);
    let asked = read("x.xlsx", &workbook);
    assert_eq!(
        (asked.format, asked.columns.join(",")),
        ("CSV", "Cand,Cat".to_owned())
    );
    // The user may also read a known file another way.
    let chosen = BTreeMap::from([
        ("date".to_owned(), "Date completed (UTC)".to_owned()),
        ("amount".to_owned(), "Balance".to_owned()),
    ]);
    let file = parse_statement("r.csv", REVOLUT.as_bytes(), &chosen).unwrap();
    assert_eq!(file.format, "CSV");
    assert_eq!(file.transactions[0].amount, lei("2485"));
    // An amount that cannot be read refuses the file; it is not left out silently.
    let odd =
        "AWB,Nume destinatar,Suma ramburs,Data colectare ramburs\nA1,Ion,1.2.3.4567,01.02.2026\n";
    let refused = parse_statement("s.csv", odd.as_bytes(), &BTreeMap::new());
    assert!(matches!(refused, Err(Error::Invalid(_))), "{refused:?}");
    for garbage in [
        &b""[..],
        b"Data,Detalii tranzactie,Debit,Credit",
        b"\"unclosed",
        b"a\tb",
    ] {
        let _ = parse_statement("g.csv", garbage, &BTreeMap::new());
    }
}

#[test]
fn a_time_in_a_known_table_is_not_taken_for_mt940() {
    let csv = "Date,Gross,Fee,Net,Transaction ID,Currency,Name,Subject\n\
               13.02.2026,5.00,0.00,5.00,T1,RON,Ion,la 08:20:15 ref:60\n";
    assert_eq!(read("p.csv", csv.as_bytes()).format, "Activitate PayPal");
}

#[test]
fn an_order_number_of_a_courier_settles_the_invoice() {
    let mut ledger = books();
    let to = partner(
        &mut ledger,
        PartnerKind::Customer,
        "OMEGA TEST SRL",
        "",
        "RO",
    );
    validated(
        &mut ledger,
        &header(Direction::Out, "101", to, "2026-02-02"),
        &[line("1", "100", "704")],
    );
    let csv = "SumaDeIncasat;Nr AWB;Data AWB;Destinatar;Continut\n\
               121,00;5244700000009;12.02.2026;Omega Test SRL;factura 101\n";
    let found = ledger
        .preview_statement(&sym("5121"), "fan.csv", csv.as_bytes(), &BTreeMap::new())
        .unwrap();
    let proposal = &found.proposals[0];
    assert_eq!(proposal.partner.as_ref().unwrap().id, to);
    assert_eq!(proposal.documents[0].number, "101");
}

fn firm() -> Company {
    Company {
        name: "Țesătoria Exemplu SRL".into(),
        tax_code: "12345678".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. Morii 1".into(),
        iban_1: account("BTRL", 1),
        iban_2: account("RNCB", 2),
        ..Company::default()
    }
}

const EVIDENCE: &str = "10103010126250400000131";

fn supplier_payment() -> Transfer {
    Transfer {
        name: "Ștefan & Kovács Industries Very Long Name For Cutting SRL".into(),
        iban: account("INGB", 7),
        amount: lei("1234.56"),
        details: "Factura 12 din 01.02.2026; vopsea".into(),
        ..Transfer::default()
    }
}

fn treasury_payment() -> Transfer {
    Transfer {
        name: "Trezoreria Cluj".into(),
        iban: account("TREZ", 8),
        amount: lei("2033"),
        details: format!("CUI 12345678 oblig. 103 luna 2026-01, nr. evid. {EVIDENCE}"),
        evidence: EVIDENCE.into(),
        ..Transfer::default()
    }
}

fn salary() -> Transfer {
    Transfer {
        name: "Popescu Ion".into(),
        iban: account("BTRL", 9),
        amount: lei("2967"),
        details: "Salariu 02/2026".into(),
        cnp: "1800101123456".into(),
        ..Transfer::default()
    }
}

fn batch_file(
    company: &Company,
    from: &str,
    transfers: &[Transfer],
    format: PaymentFormat,
    salary: bool,
) -> libreconta_core::Result<PaymentFile> {
    let batch = PaymentBatch {
        company,
        from,
        transfers,
        stem: "OP_2026-02",
        message: "OP-2026-02",
        date: day("2026-03-05"),
        now: day("2026-03-02").and_hms_opt(9, 41, 7).unwrap(),
        salary,
    };
    let choices = PaymentChoices {
        format,
        convention: "OPM".into(),
        ..PaymentChoices::default()
    };
    payment_file(&batch, &choices)
}

fn made(
    from: &str,
    transfers: &[Transfer],
    format: PaymentFormat,
    salary: bool,
) -> (String, String) {
    let file = batch_file(&firm(), from, transfers, format, salary).unwrap();
    let text = String::from_utf8(file.content).unwrap();
    // Only the XML may hold more than ASCII, and each line of a text file ends with CRLF.
    if !matches!(format, PaymentFormat::Xml | PaymentFormat::Arb) {
        assert!(text.is_ascii(), "{text}");
        assert!(text.ends_with("\r\n") && !text.replace("\r\n", "").contains(['\r', '\n']));
    }
    (file.name, text)
}

#[test]
fn bt_ultra_and_brd() {
    let company = firm();
    let both = [supplier_payment(), treasury_payment()];
    let (supplier, treasury) = (&both[0].iban, &both[1].iban);
    let (name, text) = made(&company.iban_2, &both, PaymentFormat::Bt, false);
    assert_eq!(name, "OP_2026-02.CV1");
    // The file is paid from the account at BT, whatever account was chosen.
    let from = &company.iban_1;
    assert_eq!(
        text,
        format!(
            "1;0;{from};1234,56;RON;;Stefan Kovacs Industries Very Long;;;;;RO;{supplier};\
             INGBROBU;1;;Factura 12 din 01.02.2026 vopsea\r\n\
             1;0;{from};2033,00;RON;;Trezoreria Cluj;;;21;12345678;RO;{treasury};TREZROBU;2;TAXS;\
             CUI 12345678 oblig. 103 luna 2026-01, nr. evid. {EVIDENCE}\r\n"
        )
    );

    let brd = account("BRDE", 3);
    let (_, text) = made(&brd, &both, PaymentFormat::Brd, false);
    let rows: Vec<&str> = text.split("\r\n").collect();
    assert_eq!(
        rows[0],
        "Banca platitor;IBAN Platitor;Nume platitor;Cod fiscal platitor;Banca beneficiar;\
         IBAN Beneficiar;Nume Beneficiar;Cod fiscal beneficiar;Numar OP;Data;Valuta (RON);Suma;\
         Detalii 1;Detalii 2;Detalii 3;Detalii 4;Urgent;Plata buget"
    );
    assert_eq!(
        rows[1],
        format!(
            "BRDE;{brd};Tesatoria Exemplu SRL;12345678;INGB;{supplier};\
             Stefan Kovacs Industries Very Long;;1;;RON;1234,56;Factura 12 din 01.02.2026 vopsea;;;;;"
        )
    );
    assert!(rows[2].contains(";TREZ;") && rows[2].contains(";Trezoreria Cluj;12345678;2;"));
    assert!(rows[2].ends_with(";;Yes"), "{}", rows[2]);
    assert_eq!(rows[2].split(';').count(), 18);
}

#[test]
fn salary_files_of_bcr_and_ing() {
    let company = firm();
    let salaries = [salary()];
    let to = &salaries[0].iban;
    let (name, text) = made(&company.iban_1, &salaries, PaymentFormat::Bcr, true);
    assert_eq!(name, "2603020941.csv");
    let from = &company.iban_2;
    assert_eq!(
        text,
        format!(
            "OPM|2967.00|{from}|RON|20260305|20260305|20260305\r\n\
             2967.00||||{to}|1|Popescu Ion|Salariu 02/2026||1800101123456|||N|6\r\n"
        )
    );

    let ing = account("INGB", 4);
    let (_, text) = made(&ing, &salaries, PaymentFormat::IngCnp, true);
    assert_eq!(
        text,
        format!(
            "Cont sursa\tCont destinatie\tBeneficiar\tSuma\tDetalii 1\tDetalii 2\tDetalii 3\tCNP\r\n\
             {ing}\t{to}\tPopescu Ion\t2967.00\tSalariu 02/2026\t\t\t1800101123456\r\n"
        )
    );

    let both = [supplier_payment(), treasury_payment()];
    let (_, text) = made(&company.iban_1, &both, PaymentFormat::Ing, false);
    assert_eq!(
        text,
        format!(
            "Stefan Kovacs Industries Very Long\t{}\t1234.56\tFactura 12 din 01.02.2026 vopsea\t\r\n\
             Trezoreria Cluj\t{}\t2033.00\tCUI 12345678 oblig. 103 luna 2026-01, nr. evid. \
             {EVIDENCE}\t12345678\r\n",
            both[0].iban, both[1].iban
        )
    );
}

#[test]
fn unicredit_multicash() {
    let from = account("BACX", 5);
    let both = [supplier_payment(), treasury_payment()];
    let (name, text) = made(&from, &both, PaymentFormat::Unicredit, false);
    assert_eq!(name, "RO020941.TXT");
    let payer = "Tesatoria Exemplu SRL\r\n12345678\r\nStr. Morii 1\r\nCluj-Napoca";
    let header = format!(
        "\r\n:01:03020941\r\n:02:3267,56\r\n:03:2\r\n:04:BACX\r\n:05:{payer}\r\n:06:\
         \r\n:07:RO020941.TXT\r\n"
    );
    let first = format!(
        ":20:1\r\n:32A:260305RON1234,56\r\n:50:{payer}\r\n:52A:/D/{from}\r\nBACX\r\n:57A:INGB\
         \r\n:57D:ING BANK INGBROBU\r\n:59:/{}\r\nStefan Kovacs Industries Very Long\r\n\
         Name For Cutting SRL\r\n:70:Factura 12 din 01.02.2026 vopsea\r\n",
        both[0].iban
    );
    assert!(
        text.starts_with(&format!("{header}{first}:20:2\r\n")),
        "{text}"
    );
    // The fiscal code keeps its line when the second name is empty.
    let budget = format!(
        ":59:/{}\r\nTrezoreria Cluj\r\n\r\n12345678\r\n:70:CUI 12345678",
        both[1].iban
    );
    assert!(text.contains(&budget), "{text}");
    assert!(text.ends_with(":72:BUDGET\r\n"), "{text}");
}

#[test]
fn pain001_of_the_banking_association() {
    let company = firm();
    let both = [supplier_payment(), treasury_payment()];
    let (name, text) = made(&company.iban_1, &both, PaymentFormat::Arb, false);
    assert_eq!(name, "OP_2026-02.xml");
    for wanted in [
        "urn:iso:std:iso:20022:tech:xsd:pain.001.001.03",
        "<MsgId>OP-2026-02-260302094107</MsgId>",
        "<PmtMtd>TRF</PmtMtd>",
        "<InstrPrty>NORM</InstrPrty>",
        "<ReqdExctnDt>2026-03-05</ReqdExctnDt>",
        "<BIC>BTRLRO22</BIC>",
        "<EndToEndId>1</EndToEndId>",
        "<EndToEndId>2</EndToEndId>",
        "<Nm>Stefan Kovacs Industries Very Long</Nm>",
        "<Ustrd>Factura 12 din 01.02.2026 vopsea</Ustrd>",
        "<CtrlSum>3267.56</CtrlSum>",
    ] {
        assert!(text.contains(wanted), "{wanted}\n{text}");
    }
    let structured =
        format!("<Ustrd>/ROC/{EVIDENCE}/RFB/CUI 12345678 oblig. 103 luna 2026-01</Ustrd>");
    assert!(text.contains(&structured), "{text}");
    // Only the payment to the Treasury names the payer's code.
    assert_eq!(text.matches("<OrgId>").count(), 1);
    assert!(!text.contains("SALA"));
    let (_, text) = made(&company.iban_1, &[salary()], PaymentFormat::Arb, true);
    assert!(text.contains("<Cd>SALA</Cd>") && !text.contains("1800101123456"));
}

#[test]
fn what_a_bank_would_refuse() {
    let company = firm();
    let from = &company.iban_1;
    let refuse = |transfers: &[Transfer], format, salary| {
        batch_file(&company, from, transfers, format, salary)
            .unwrap_err()
            .to_string()
    };
    let wrong = |change: fn(&mut Transfer)| {
        let mut transfer = salary();
        change(&mut transfer);
        [transfer]
    };
    for format in [PaymentFormat::Bt, PaymentFormat::Ing, PaymentFormat::Arb] {
        refuse(&wrong(|t| t.amount = lei("0")), format, false);
        let error = refuse(&wrong(|t| t.iban.clear()), format, false);
        assert!(error.contains("Popescu Ion"), "{error}");
        refuse(&[], format, false);
    }
    // A foreign account does not take a domestic file.
    let abroad = wrong(|t| t.iban = "DE89370400440532013000".into());
    let error = refuse(&abroad, PaymentFormat::Bt, false);
    assert!(
        error.contains("românesc") && !error.contains("DE89"),
        "{error}"
    );
    assert!(refuse(&[salary()], PaymentFormat::Brd, false).contains("BRD"));
    assert!(refuse(&[salary()], PaymentFormat::Unicredit, false).contains("UniCredit"));
    assert!(refuse(&[salary()], PaymentFormat::Bcr, false).contains("salarii"));
    assert!(refuse(&[salary()], PaymentFormat::IngCnp, false).contains("salarii"));
    let ing = account("INGB", 4);
    let error = batch_file(
        &company,
        &ing,
        &wrong(|t| t.cnp = "123".into()),
        PaymentFormat::IngCnp,
        true,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("CNP") && !error.contains("123"), "{error}");
    let batch = PaymentBatch {
        company: &company,
        from,
        transfers: &[salary()],
        stem: "x",
        message: "x",
        date: day("2026-03-01"),
        now: day("2026-03-02").and_hms_opt(9, 0, 0).unwrap(),
        salary: true,
    };
    let mut choices = PaymentChoices {
        format: PaymentFormat::Bcr,
        ..PaymentChoices::default()
    };
    assert!(
        payment_file(&batch, &choices)
            .unwrap_err()
            .to_string()
            .contains("convenției")
    );
    choices.convention = "OPM".into();
    assert!(
        payment_file(&batch, &choices)
            .unwrap_err()
            .to_string()
            .contains("viitor")
    );
    choices.format = PaymentFormat::Bt;
    choices.number = "OP-7".into();
    assert!(payment_file(&batch, &choices).is_err());
    choices.number = "41".into();
    choices.urgent = true;
    let file = payment_file(&batch, &choices).unwrap();
    let text = String::from_utf8(file.content).unwrap();
    assert!(
        text.starts_with("1;1;") && text.contains(";41;;Salariu"),
        "{text}"
    );
}

#[test]
fn salaries_and_register_lines_become_payments() {
    let mut ledger = signed_books();
    let mut employee = popescu("5000");
    employee.cnp = "1800101221144".into();
    let id = hire(&mut ledger, &employee);
    let detail = libreconta_core::hr::EmployeeDetail {
        employee: id,
        iban: account("BTRL", 9),
        ..Default::default()
    };
    ledger.save_employee_detail(&user(), &detail).unwrap();
    let payroll = ledger
        .create_payroll(&user(), "2026-02".parse().unwrap(), None)
        .unwrap()
        .id;
    ledger.validate_payroll(&user(), payroll).unwrap();
    let transfers = ledger.salary_transfers(payroll, CardAmount::Rest).unwrap();
    assert_eq!(transfers[0].cnp, employee.cnp);

    let supplier = Partner {
        name: "FURNIZOR TEST SRL".into(),
        iban: account("INGB", 11),
        ..Partner::default()
    };
    let supplier = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &supplier)
        .unwrap()
        .id;
    let purchase = validated(
        &mut ledger,
        &header(Direction::In, "FF9", supplier, "2026-02-03"),
        &[line("1", "100", "628")],
    );
    ledger
        .pay(&user(), purchase, &payment("2026-02-05", "5121", "121"))
        .unwrap();
    let paid = ledger
        .entries(day("2026-02-05"), day("2026-02-05"))
        .unwrap()[0]
        .id;
    let (transfer, date) = ledger.line_transfer(&company(), paid, "", "").unwrap();
    assert_eq!(
        (transfer.name.as_str(), transfer.amount, date),
        ("FURNIZOR TEST SRL", lei("121"), day("2026-02-05"))
    );
    assert_eq!(transfer.details, "Factura FF9 din 03.02.2026");
    let (numbered, _) = ledger
        .line_transfer(&company(), paid, "Avans comanda 7", EVIDENCE)
        .unwrap();
    assert!(numbered.details.starts_with("Avans comanda 7, nr. evid. "));
    assert!(numbered.details.ends_with(EVIDENCE) && numbered.evidence == EVIDENCE);
    // A line that is no payment from a bank is refused.
    let other = ledger
        .entries(day("2026-02-03"), day("2026-02-03"))
        .unwrap()[0]
        .id;
    assert!(ledger.line_transfer(&company(), other, "", "").is_err());
}
