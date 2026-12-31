//! The files of the platforms. All names and numbers are made up.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use libreconta_core::document::{Direction, DocumentFilter};
use libreconta_core::import::{ImportKind, ImportOptions, ImportReport, Outcome};
use libreconta_core::import_file::read;
use libreconta_core::ledger::{Ledger, VatMode};
use libreconta_core::partner::PartnerKind;
use libreconta_core::sheet::{Cell, write_xlsx};

fn import_as(
    ledger: &mut Ledger,
    name: &str,
    bytes: &[u8],
    vat: Option<&str>,
    date: Option<&str>,
) -> ImportReport {
    let options = ImportOptions {
        company_tax_code: "1235".into(),
        platform_vat: vat.map(|v| v.parse().unwrap()),
        platform_date: date.map(day),
        ..ImportOptions::default()
    };
    let data = read(name, bytes).unwrap();
    ledger
        .import(&user(), ImportKind::Invoices, name, &data, &options)
        .unwrap()
}

fn import(ledger: &mut Ledger, text: &str, vat: Option<&str>) -> ImportReport {
    import_as(ledger, "export.csv", text.as_bytes(), vat, None)
}

/// Number, client, value, VAT and total of each sale.
fn sales(ledger: &Ledger) -> Vec<String> {
    let mut found: Vec<_> = ledger
        .documents(Direction::Out, &DocumentFilter::default())
        .unwrap()
        .into_iter()
        .map(|d| {
            format!(
                "{}|{}|{}|{}|{}",
                d.header.number, d.partner_name, d.value, d.vat, d.total
            )
        })
        .collect();
    found.sort();
    found
}

fn outcomes(report: &ImportReport) -> Vec<Outcome> {
    report.rows.iter().map(|r| r.outcome).collect()
}

#[track_caller]
fn says(report: &ImportReport, what: &str) {
    assert!(
        report.notes.iter().any(|n| n.contains(what)),
        "{what}: {:?}",
        report.notes
    );
}

const EXTRANET: &str = "Type,\"Reference number\",Check-in,Checkout,\"Guest name\",\"Reservation status\",Currency,\"Payment status\",Amount,Commission,\"Payments Service Fee\",Net,\"Payout date\",\"Payout ID\"
Reservation,9000001,\"1 Mar 2026\",\"3 Mar 2026\",\"Ana Exemplu\",ok,RON,by_booking,222.00,-33.30,-2.22,186.48,\"5 Mar 2026\",P1
Reservation,9000002,\"2 Mar 2026\",\"4 Mar 2026\",\"Ion Proba\",ok,RON,by_booking,111.00,-16.65,-1.11,93.24,\"5 Mar 2026\",P1
Reservation,9000003,\"2 Mar 2026\",\"4 Mar 2026\",\"Dan Test\",cancelled,RON,by_booking,0.00,0.00,0.00,0.00,\"5 Mar 2026\",P1
Reservation,9000001,\"1 Mar 2026\",\"3 Mar 2026\",\"Ana Exemplu\",ok,RON,by_booking,-22.20,3.33,0.22,-18.65,\"5 Mar 2026\",P1
";

#[test]
fn booking_extranet_asks_for_the_rate_and_reports_the_commission() {
    let mut ledger = books();
    let report = import(&mut ledger, EXTRANET, None);
    assert_eq!(outcomes(&report), [Outcome::Failed; 3]);
    assert!(report.rows[0].message.contains("Cota TVA"));
    assert!(report.rows[0].message.contains("222.00 RON"));
    assert!(sales(&ledger).is_empty());

    let report = import(&mut ledger, EXTRANET, Some("11"));
    assert_eq!(outcomes(&report), [Outcome::Added; 3], "{:?}", report.rows);
    assert_eq!(
        sales(&ledger),
        [
            "BK9000001-S|Ana Exemplu|-20.00|-2.20|-22.20",
            "BK9000001|Ana Exemplu|200.00|22.00|222.00",
            "BK9000002|Ion Proba|100.00|11.00|111.00",
        ]
    );
    says(&report, "plățile din extranetul Booking.com");
    says(&report, "total 310.80 RON (din care stornări -22.20 RON)");
    says(&report, "Comision Booking.com: 46.62 RON");
    says(&report, "serviciul de plată: 3.11 RON");
    assert!(!report.notes.iter().any(|n| n.contains("Diferență")));
    assert!(entries(&ledger).is_empty());

    let again = import(&mut ledger, EXTRANET, Some("11"));
    assert_eq!(outcomes(&again), [Outcome::Skipped; 3]);
}

#[test]
fn booking_payout_takes_reservations_and_leaves_the_rest() {
    let mut ledger = books();
    let file = "Type/Transaction type,Statement Descriptor,Reference number,Check-in date,Check-out date,Issue date,Reservation status,Rooms,Room nights,Property ID,Property name,Legal ID,Legal name,Country,Payout type,Gross amount,Transaction amount,Transaction currency,Exchange rate,Payable amount,Payout amount,Payout currency,Payout date,Payout frequency,Bank account,Payments service provider
Reservation,S1,8000001,2026-03-10,2026-03-11,2026-03-11,Okay,1,1,10,Pensiunea Exemplu,20,Exemplu SRL,Romania,NET,222.00,188.70,RON,1.000000,188.70,188.70,RON,2026-04-01,Monthly,*1,Booking.com B.V.
Adjustment,S1,8000002,,,2026-03-12,Okay,,,10,Pensiunea Exemplu,20,Exemplu SRL,Romania,NET,0,-10.00,RON,1.000000,-10.00,188.70,RON,2026-04-01,Monthly,*1,Booking.com B.V.
";
    let report = import(&mut ledger, file, Some("11"));
    assert_eq!(outcomes(&report), [Outcome::Added, Outcome::Skipped]);
    assert!(report.rows[1].message.contains("-10.00 RON"));
    assert_eq!(
        sales(&ledger),
        ["BK8000001|Clienți Booking.com|200.00|22.00|222.00"]
    );
    says(&report, "33.30 RON. Nu sunt înregistrate");
}

/// A settlement of Amazon with tabs and decimal commas; `total` is what its first row says.
fn settlement(total: &str) -> String {
    let columns = "settlement-id settlement-start-date settlement-end-date deposit-date \
                   total-amount currency transaction-type order-id merchant-order-id \
                   adjustment-id shipment-id marketplace-name amount-type amount-description \
                   amount fulfillment-id posted-date posted-date-time order-item-code \
                   merchant-order-item-id merchant-adjustment-item-id sku quantity-purchased \
                   promotion-id";
    let names: Vec<&str> = columns.split_whitespace().collect();
    let line = |values: &[(&str, &str)]| {
        let cell = |name: &&str| {
            values
                .iter()
                .find(|v| v.0 == *name)
                .map_or("", |v| v.1)
                .to_owned()
        };
        names.iter().map(cell).collect::<Vec<_>>().join("\t")
    };
    let mut lines = vec![
        names.join("\t"),
        line(&[
            ("settlement-id", "S1"),
            ("total-amount", total),
            ("currency", "RON"),
        ]),
    ];
    for [
        kind,
        order,
        amount_type,
        description,
        amount,
        date,
        quantity,
    ] in [
        ["Order", "A", "ItemPrice", "Principal", "200,00", "05", "2"],
        ["Order", "A", "ItemPrice", "Tax", "42,00", "05", ""],
        ["Order", "A", "ItemPrice", "Shipping", "10,00", "05", ""],
        ["Order", "A", "ItemPrice", "ShippingTax", "2,10", "05", ""],
        ["Order", "A", "Promotion", "Principal", "-20,00", "05", ""],
        ["Order", "A", "Promotion", "TaxDiscount", "-4,20", "05", ""],
        ["Order", "A", "ItemFees", "Commission", "-30,00", "05", ""],
        ["Refund", "A", "ItemPrice", "Principal", "-100,00", "09", ""],
        ["Refund", "A", "ItemPrice", "Tax", "-21,00", "09", ""],
        ["Order", "B", "ItemPrice", "Principal", "121,00", "06", "1"],
        ["Order", "C", "ItemPrice", "Principal", "50,00", "07", "1"],
        ["Order", "C", "ItemPrice", "Tax", "10,50", "07", ""],
        [
            "Order",
            "C",
            "ItemWithheldTax",
            "MarketplaceFacilitatorTax-Principal",
            "-10,50",
            "07",
            "",
        ],
        [
            "ServiceFee",
            "",
            "other-transaction",
            "StorageFee",
            "-32,00",
            "08",
            "",
        ],
    ] {
        let date = format!("{date}.03.2026");
        lines.push(line(&[
            ("settlement-id", "S1"),
            ("transaction-type", kind),
            ("order-id", order),
            ("amount-type", amount_type),
            ("amount-description", description),
            ("amount", amount),
            ("posted-date", &date),
            ("sku", "X1"),
            ("quantity-purchased", quantity),
        ]));
    }
    lines.join("\n")
}

#[test]
fn an_amazon_settlement_adds_up_to_its_total() {
    let mut ledger = books();
    let file = settlement("217,90");
    let report = import_as(&mut ledger, "1.txt", file.as_bytes(), Some("21"), None);
    assert_eq!(
        sales(&ledger),
        [
            "AMA-S|Clienți Amazon|-100.00|-21.00|-121.00",
            "AMA|Clienți Amazon|190.00|39.90|229.90",
            "AMB|Clienți Amazon|100.00|21.00|121.00",
        ],
        "{:?}",
        report.rows
    );
    assert_eq!(report.rows.len(), 4);
    let refused = &report.rows[3];
    assert_eq!(refused.outcome, Outcome::Failed);
    assert!(refused.message.contains("Amazon a reținut taxa"));
    says(&report, "Comisioane și taxe Amazon: 62.00 RON");
    says(&report, "Taxă reținută de Amazon: -10.50 RON");
    assert!(!report.notes.iter().any(|n| n.starts_with("Atenție")));

    let order = ledger
        .documents(Direction::Out, &DocumentFilter::default())
        .unwrap()
        .into_iter()
        .find(|d| d.header.number == "AMA")
        .unwrap();
    let lines: Vec<_> = ledger
        .lines(order.id)
        .unwrap()
        .into_iter()
        .map(|l| format!("{} {} {}", l.name, l.quantity, l.value))
        .collect();
    assert_eq!(
        lines,
        ["Produse Amazon X1 2.000 180.00", "Transport 1.000 10.00"]
    );

    let mut ledger = books();
    let file = settlement("300,00");
    let report = import_as(&mut ledger, "1.txt", file.as_bytes(), Some("21"), None);
    says(&report, "Atenție: rândurile decontării fac 217.90 RON");
}

#[test]
fn an_amazon_date_range_report_goes_to_the_currency_documents() {
    let mut ledger = books();
    let rate = "5".parse().unwrap();
    ledger
        .save_exchange_rate(&user(), "EUR", day("2026-03-04"), rate)
        .unwrap();
    let file = "\"Includes Amazon Marketplace transactions\"
\"All amounts in EUR, unless specified\"

\"date/time\",\"settlement id\",\"type\",\"order id\",\"sku\",\"description\",\"quantity\",\"marketplace\",\"product sales\",\"product sales tax\",\"selling fees\",\"fba fees\",\"other\",\"total\"
\"5 Mar 2026 10:00:00 UTC\",\"1\",\"Order\",\"O-1\",\"X1\",\"Cana\",\"2\",\"amazon.de\",\"100.00\",\"19.00\",\"-15.00\",\"-3.00\",\"0\",\"101.00\"
\"5 Mar 2026 11:00:00 UTC\",\"1\",\"Order\",\"O-2\",\"X1\",\"Cana\",\"1\",\"amazon.example\",\"10.00\",\"0\",\"0\",\"0\",\"0\",\"10.00\"
\"6 Mar 2026 10:00:00 UTC\",\"1\",\"Transfer\",\"\",\"\",\"To account\",\"\",\"\",\"0\",\"0\",\"0\",\"0\",\"0\",\"-101.00\"
";
    let report = import(&mut ledger, file, None);
    assert_eq!(
        outcomes(&report),
        [Outcome::Added, Outcome::Failed],
        "{:?}",
        report.rows
    );
    assert!(report.rows[1].message.contains("marketplace"));
    assert_eq!(sales(&ledger), ["AMO-1|Clienți Amazon|500.00|95.00|595.00"]);
    says(&report, "total 119.00 EUR");
    says(&report, "Comisioane și taxe Amazon: 18.00 EUR");
    assert!(!report.notes.iter().any(|n| n.contains("Alte sume")));

    let german = "Datum/Uhrzeit,Abrechnungsnummer,Typ,Bestellnummer,SKU,Beschreibung,Menge,Marketplace,Umsätze,Produktumsatzsteuer,Verkaufsgebühren,Gesamt
05.03.2026 10:00:00 UTC,1,Bestellung,O-3,X1,Tasse,1,amazon.de,\"1.000,00\",\"190,00\",\"-10,00\",\"1.180,00\"
";
    let report = import(&mut ledger, german, None);
    assert_eq!(outcomes(&report), [Outcome::Added], "{:?}", report.rows);
    assert_eq!(
        sales(&ledger)[1],
        "AMO-3|Clienți Amazon|5000.00|950.00|5950.00"
    );
}

#[test]
fn stripe_charges_refunds_and_fees() {
    let mut ledger = books();
    let file = "balance_transaction_id,created_utc,currency,gross,fee,net,reporting_category,description,customer_name,invoice_number,customer_email
txn_1,2026-03-05 10:00:00,ron,121.00,3.00,118.00,charge,Abonament,Maria Proba,INV-1,maria@example.ro
txn_2,2026-03-06 10:00:00,ron,-60.50,0.00,-60.50,refund,Retur,,,ion@example.ro
txn_3,2026-03-07 10:00:00,ron,-5.00,0.00,-5.00,fee,Billing,,,
txn_4,2026-03-08 10:00:00,ron,-52.50,0.00,-52.50,payout,STRIPE PAYOUT,,,
txn_5,2026-03-09 10:00:00,ron,-10.00,0.00,-10.00,dispute,Dispute,,,
";
    let report = import(&mut ledger, file, Some("21"));
    assert_eq!(
        sales(&ledger),
        [
            "INV-1|Maria Proba|100.00|21.00|121.00",
            "STtxn_2-S|Clienți Stripe|-50.00|-10.50|-60.50",
        ]
    );
    assert!(report.rows[2].message.contains("dispute"));
    says(&report, "Comisioane Stripe: 8.00 RON");
    says(
        &report,
        "Transferuri către bancă (nu sunt vânzări): -52.50 RON",
    );
    let mails: Vec<_> = ledger
        .partners(PartnerKind::Customer)
        .unwrap()
        .into_iter()
        .map(|p| (p.name, p.email))
        .collect();
    assert!(mails.contains(&("Maria Proba".into(), "maria@example.ro".into())));
    assert!(mails.contains(&("Clienți Stripe".into(), String::new())));
}

fn xlsx(rows: &[&[&str]]) -> Vec<u8> {
    let rows: Vec<Vec<Cell>> = rows
        .iter()
        .map(|r| r.iter().map(|c| Cell::Text((*c).to_owned())).collect())
        .collect();
    write_xlsx("Foaie", &rows).unwrap()
}

fn emag_settlement() -> Vec<u8> {
    let head = [
        "DP ID",
        "ID comandă",
        "Tip fracție",
        "Nume client",
        "Data comandă",
        "Data finalizare comandă",
        "Mod plată",
        "Valoare fracție",
    ];
    let row = |order: &'static str, kind: &'static str, client: &'static str, value| {
        [
            "1",
            order,
            kind,
            client,
            "2026-03-01 18:12:00",
            "2026-03-05 13:00:50",
            "Ramburs",
            value,
        ]
    };
    xlsx(&[
        &head,
        &row("100", "Incasare COD", "-", "121"),
        &row("101", "Incasare card", "Vlad Exemplu", "242"),
        &row("101", "Retur", "Vlad Exemplu", "-121"),
        &row("101", "Comision", "-", "-30"),
        &row("102", "Altceva", "-", "5"),
    ])
}

#[test]
fn an_emag_settlement_from_a_workbook() {
    let mut ledger = books();
    let report = import_as(
        &mut ledger,
        "borderou.xlsx",
        &emag_settlement(),
        Some("21"),
        None,
    );
    assert_eq!(
        sales(&ledger),
        [
            "EM100|Clienți eMAG|100.00|21.00|121.00",
            "EM101-S|Vlad Exemplu|-100.00|-21.00|-121.00",
            "EM101|Vlad Exemplu|200.00|42.00|242.00",
        ],
        "{:?}",
        report.rows
    );
    assert!(report.rows[3].message.contains("Altceva"));
    says(&report, "Comision eMAG: 30.00 RON");
    says(&report, "nu importați borderoul");

    // A company that does not charge VAT has nothing to choose.
    let mut ledger = books();
    let mut settings = ledger.settings().unwrap();
    settings.vat = VatMode::None;
    ledger.save_settings(&user(), &settings).unwrap();
    import_as(&mut ledger, "b.xlsx", &emag_settlement(), None, None);
    assert_eq!(sales(&ledger)[0], "EM100|Clienți eMAG|121.00|0.00|121.00");
}

#[test]
fn emag_sales_keep_their_numbers_and_rates() {
    let mut ledger = books();
    let file = "Numar comanda;Serie factura;Numar factura;Data;Cumparator (Denumire forma juridica);CNP / CUI;Part number;Denumire produs;Cantitate;Valoare fara TVA;Cota TVA%;Valoare cu TVA
1;EX;10;05.03.2026;Firma Exemplu SRL;-;P1;Cana;2;100,00;21%;121,00
1;EX;10;05.03.2026;Firma Exemplu SRL;-;P2;Paine;1;100,00;11;111,00
2;EX;11;05.03.2026;Ion Unu;0000000000000;P1;Cana;1;10,00;21;12,10
3;EX;12;05.03.2026;Dana Doi;0000000000000;P1;Cana;1;10,00;21;12,10
4;EX;13;05.03.2026;Dana Doi;-;P1;Cana;1;10,00;21;15,00
";
    let report = import(&mut ledger, file, None);
    assert_eq!(
        sales(&ledger),
        [
            "EX10|Firma Exemplu SRL|200.00|32.00|232.00",
            "EX11|Ion Unu|10.00|2.10|12.10",
            "EX12|Dana Doi|10.00|2.10|12.10",
        ],
        "{:?}",
        report.rows
    );
    assert!(report.rows[3].message.contains("nu corespunde"));
    assert_eq!(ledger.partners(PartnerKind::Customer).unwrap().len(), 3);
}

#[test]
fn uber_fares_become_sales_and_the_fee_is_reported() {
    let mut ledger = books();
    let file = "transaction UUID,Driver UUID,Driver first name,Driver surname,Trip UUID,Description,vs reporting,Paid to you,Paid to you : Your earnings,Paid to you : Your earnings : Fare,Paid to you:Your earnings:Fare:Fare,Paid to you:Your earnings:Service fee,Paid to you:Your earnings:Tip
t1,d1,Ion,Exemplu,trip-1,trip completed order,2026-03-05 10:00:00,80,90.00,121.00,121.00,-36.00,5.00
t2,d1,Ion,Exemplu,trip-1,trip fare adjust order,2026-03-05 11:00:00,-12.10,-12.10,-12.10,-12.10,0,0
t3,d1,Ion,Exemplu,TRIP_UNKNOWN,so.attribution,2026-03-05 12:00:00,0,0,0,0,0,0
";
    let report = import(&mut ledger, file, Some("21"));
    assert_eq!(sales(&ledger), ["UBtrip-1|Clienți Uber|90.00|18.90|108.90"]);
    says(&report, "Taxe de serviciu Uber: 36.00 RON");
    says(&report, "Bacșiș Uber: 5.00 RON");
    assert!(!report.notes.iter().any(|n| n.contains("Alte sume")));
}

#[test]
fn long_column_names_of_uber_are_read() {
    let mut ledger = books();
    let long = "Paid to you:Your earnings:Other earnings:Some very long name of a fee:Platform fee";
    assert!(long.len() > 64);
    let file = format!(
        "transaction UUID,Trip UUID,vs reporting,Paid to you : Your earnings,Paid to you : Your earnings : Fare,{long}\n\
         t1,trip-1,2026-03-05 10:00:00,100.00,121.00,-21.00\n"
    );
    let report = import(&mut ledger, &file, Some("21"));
    assert_eq!(outcomes(&report), [Outcome::Added], "{:?}", report.rows);
    says(&report, "Taxe de serviciu Uber: 21.00 RON");
}

#[test]
fn uber_eats_has_two_lines_of_headings() {
    let mut ledger = books();
    let file = "The store name for this order in the list of stores of the merchant,The store id,The order id,The status,The date,The sales (excl. tax),The tax,The sales (incl. tax),The fee,The percent,The tax of the fee,The other payments,The other,The total,The day
Store Name,Store ID,Order ID,Order Status,Order Date,Sales (excl. tax),Tax on Sales,Sales (incl. tax),Marketplace Fee,Marketplace fee %,Tax on Marketplace Fee,Other payments description,Other payments,Total payout,Payout Date
Local Exemplu,L1,ORD-1,COMPLETED,03/15/2026,100.0,11.0,111.0,-30.0,30.0,0.0,,0.0,81.0,03/22/2026
Local Exemplu,L1,ORD-0,COMPLETED,03/02/2026,-50.0,-5.5,-55.5,15.0,30.0,0.0,,0.0,-40.5,03/22/2026
Local Exemplu,L1,,,03/15/2026,0.0,0.0,0.0,0.0,0.0,0.0,Ad spend,-75.0,-75.0,03/22/2026
";
    let report = import(&mut ledger, file, None);
    assert_eq!(
        sales(&ledger),
        [
            "UEORD-0-S|Clienți Uber Eats|-50.00|-5.50|-55.50",
            "UEORD-1|Clienți Uber Eats|100.00|11.00|111.00",
        ],
        "{:?}",
        report.rows
    );
    says(&report, "Comisioane Uber Eats: 15.00 RON");
    says(&report, "(reclame, ajustări): -75.00 RON");
}

#[test]
fn bolt_earnings_need_a_date() {
    let mut ledger = books();
    let file = "Șofer;Identificatorul șoferului;Câștiguri brute (total)|LEI;Comisioane|LEI;Câștiguri nete|LEI;Bacșiș|LEI
Ion Exemplu;d1;121,00;-24,20;96,80;5,00
Dan Proba;d2;121,00;-24,20;96,80;0,00
";
    let report = import(&mut ledger, file, Some("21"));
    assert_eq!(outcomes(&report), [Outcome::Failed]);
    assert!(report.rows[0].message.contains("Data documentelor"));

    let report = import_as(
        &mut ledger,
        "bolt.csv",
        file.as_bytes(),
        Some("21"),
        Some("2026-03-08"),
    );
    assert_eq!(
        sales(&ledger),
        ["BO20260308|Clienți Bolt|200.00|42.00|242.00"],
        "{:?}",
        report.rows
    );
    says(&report, "Comision Bolt: 48.40 RON");
    says(&report, "bacșiș: 5.00 RON");
}

#[test]
fn bolt_ride_invoices() {
    let mut ledger = books();
    let file = "Factura numărul,Data,Nume șofer,Loc de preluare,Data cursei,Beneficiar,TVA,Preț cursă fără TVA,Preț cursă,Moneda,Nume companie,Adresa companiei,Cod unic de înregistrare,Cod TVA companie
BF-1,05.03.2026,Ion,Strada Exemplu,05.03.2026,Ana Exemplu,4.20,20.00,24.20,RON,,,,
BF-2,05.03.2026,Ion,Strada Exemplu,05.03.2026,Dan Proba,2.10,10.00,12.10,RON,Firma Proba SRL,Strada Probei 1,,
BF-3,05.03.2026,Ion,Strada Exemplu,05.03.2026,Ana Exemplu,4.20,20.00,30.00,RON,,,,
";
    let report = import(&mut ledger, file, None);
    assert_eq!(
        sales(&ledger),
        [
            "BF-1|Ana Exemplu|20.00|4.20|24.20",
            "BF-2|Firma Proba SRL|10.00|2.10|12.10",
        ],
        "{:?}",
        report.rows
    );
    assert!(report.rows[2].message.contains("nu se potrivește"));
}

#[test]
fn a_bad_amount_is_reported_by_its_row() {
    let mut ledger = books();
    let file = "balance_transaction_id,created_utc,currency,gross,fee,net,reporting_category
txn_1,2026-03-05,ron,99999999999999999999,0,0,charge
txn_2,never,ron,1.00,0,1.00,charge
";
    let report = import(&mut ledger, file, Some("21"));
    assert_eq!(outcomes(&report), [Outcome::Failed; 2]);
    assert_eq!(report.rows[0].label, "Rândul 2");
    assert!(sales(&ledger).is_empty());
    assert!(report.batch.is_none());
}
