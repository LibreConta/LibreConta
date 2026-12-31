//! The e-invoice of CIUS-RO: each kind of sale gives the right file, and the local checks
//! refuse what ANAF would refuse.
//!
//! With `FISCAL_XML_DIR` set, the files are also written there, so that they can be checked
//! against the official Schematron outside the tests.
#![allow(clippy::unwrap_used)]

mod common;

use common::{books, day, draft, header, lei, line, payment, sym, user, validated};
use libreconta_core::Error;
use libreconta_core::catalog::Item;
use libreconta_core::company::Company;
use libreconta_core::contract::{Contract, ContractType, Generation, Recurrence};
use libreconta_core::delivery::Taken;
use libreconta_core::discount::{Discount, DiscountKind};
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::document_extra::Mark;
use libreconta_core::efactura::Extra;
use libreconta_core::efactura_settings::{EfacturaSettings, Place};
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::ledger::{Actor, Ledger, Settings, VatMode};
use libreconta_core::options::CompanyOptions;
use libreconta_core::order::{OrderHeader, OrderLineInput, OrderPick};
use libreconta_core::partner::{Agent, DeliveryAddress, Partner, PartnerKind};
use libreconta_core::print_form::PrintForm;
use libreconta_core::rules::{CustomerCode, ItemExtras};
use libreconta_core::treasury::Allocation;

pub fn company() -> Company {
    Company {
        name: "EXEMPLU & FIII <SRL>".into(),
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

fn customer(ledger: &mut Ledger, name: &str, tax_code: &str, country: &str) -> i64 {
    let partner = Partner {
        name: name.into(),
        tax_code: tax_code.into(),
        country: country.into(),
        county: if country == "RO" { "B" } else { "" }.into(),
        city: if country == "RO" {
            "București"
        } else {
            "München"
        }
        .into(),
        address: "Bd. Unirii nr. 2, Sector 3".into(),
        trade_register: "J40/1/2019".into(),
        addresses: vec![DeliveryAddress {
            code: "D1".into(),
            address: "Depozit, Str. Gării 5".into(),
            ..DeliveryAddress::default()
        }],
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), PartnerKind::Customer, None, &partner)
        .unwrap()
        .id
}

fn extra(fields: &[(&str, &str)]) -> Extra {
    fields
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn sale(ledger: &mut Ledger, to: i64, kind: &str, lines: &[NewLine]) -> i64 {
    let head = DocumentHeader {
        kind: kind.into(),
        ..header(Direction::Out, "", to, "2026-03-10")
    };
    validated(ledger, &head, lines)
}

fn rated(quantity: &str, price: &str, account: &str, rate: &str) -> NewLine {
    NewLine {
        unit: "BUC".into(),
        rate: Some(rate.parse().unwrap()),
        ..line(quantity, price, account)
    }
}

/// Generates the file, keeps a copy for the outside check and gives the text.
fn generate(ledger: &mut Ledger, name: &str, document: i64) -> String {
    let file = ledger
        .efactura_generate(&user(), &company(), document)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let (_, xml) = ledger.efactura_file(file.id).unwrap();
    if let Ok(folder) = std::env::var("FISCAL_XML_DIR") {
        std::fs::write(format!("{folder}/{name}.xml"), &xml).unwrap();
    }
    xml
}

fn refused(ledger: &mut Ledger, document: i64) -> String {
    ledger
        .efactura_generate(&user(), &company(), document)
        .unwrap_err()
        .to_string()
}

/// The text of every element with this name, in order.
fn all<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    xml.lines()
        .filter_map(|l| l.trim().strip_prefix(&open))
        .filter_map(|rest| rest.strip_suffix(&close))
        .filter_map(|rest| rest.split_once('>').map(|(_, text)| text))
        .collect()
}

fn item(ledger: &mut Ledger) -> i64 {
    let item = Item {
        name: "Consultanță".into(),
        unit: "ORE".into(),
        item_type: "17".into(),
        barcode: "5941234567899".into(),
        nc_code: "49019900".into(),
        cpv_code: "72000000-5".into(),
        ..Item::default()
    };
    ledger.save_item(&user(), None, &item).unwrap().id
}

#[test]
fn a_standard_invoice_with_two_rates_a_discount_and_a_delivery() {
    let mut ledger = books();
    let to = customer(&mut ledger, "CLIENT & CO", "RO1243", "RO");
    let service = NewLine {
        item_type: Some("17".into()),
        item: Some(item(&mut ledger)),
        quantity: "3".parse().unwrap(),
        price: "33.3333".parse().unwrap(),
        account: None,
        notes: "Luna <martie>".into(),
        unit: String::new(),
        ..rated("1", "1", "704", "21")
    };
    let goods = NewLine {
        name: "Marfă".into(),
        ..rated("2", "50", "707", "11")
    };
    let discount = NewLine {
        name: "Reducere".into(),
        ..rated("-1", "10", "709", "21")
    };
    let id = sale(&mut ledger, to, "", &[service, goods, discount]);
    let fields = [
        ("buyer_reference", "REF-7"),
        ("contract", "C 12"),
        ("delivery_date", "2026-03-09"),
        ("delivery_address", "Depozit, Str. Gării 5"),
        ("delivery_city", "Cluj-Napoca"),
        ("delivery_county", "CJ"),
    ];
    ledger
        .save_efactura_extra(&user(), id, &extra(&fields))
        .unwrap();
    let checks = ledger.efactura_checks(&company(), id).unwrap();
    assert!(checks.iter().all(|c| c.ok), "{checks:?}");
    let xml = generate(&mut ledger, "standard", id);
    assert!(xml.contains("<cbc:CustomizationID>urn:cen.eu:en16931:2017#compliant#urn:efactura.mfinante.ro:CIUS-RO:1.0.1</cbc:CustomizationID>"));
    assert!(xml.contains("EXEMPLU &amp; FIII &lt;SRL&gt;"));
    assert_eq!(all(&xml, "cbc:InvoiceTypeCode"), ["380"]);
    assert!(xml.contains("<cbc:CityName>SECTOR3</cbc:CityName>"));
    assert!(xml.contains("<cbc:CountrySubentity>RO-B</cbc:CountrySubentity>"));
    assert!(xml.contains("<cbc:CompanyID>RO98765438</cbc:CompanyID>"));
    assert!(xml.contains("unitCode=\"HUR\""));
    assert!(xml.contains("listID=\"STI\""));
    assert!(xml.contains("schemeID=\"0160\""));
    assert!(xml.contains("<cbc:ID>RO49AAAA1B31007593840000</cbc:ID>"));
    // 100.00 + 100.00 - 10.00; VAT 21% of 90.00 and 11% of 100.00.
    assert_eq!(all(&xml, "cbc:TaxExclusiveAmount"), ["190.00"], "{xml}");
    assert_eq!(all(&xml, "cbc:TaxInclusiveAmount"), ["219.90"]);
    assert_eq!(all(&xml, "cbc:AllowanceTotalAmount"), ["10.00"]);
    assert_eq!(all(&xml, "cbc:TaxableAmount"), ["100.00", "90.00"]);
    assert_eq!(all(&xml, "cbc:PayableAmount"), ["219.90"]);
    let files = ledger.efactura_files().unwrap();
    assert_eq!((files.len(), files[0].state.as_str()), (1, "generated"));
}

#[test]
fn a_storno_refers_to_the_first_invoice_as_invoice_or_credit_note() {
    let mut ledger = books();
    let to = customer(&mut ledger, "CLIENT", "RO1243", "RO");
    let id = sale(&mut ledger, to, "", &[rated("2", "100", "707", "21")]);
    let storno = ledger
        .storno_document(&user(), id, day("2026-03-20"))
        .unwrap();
    ledger.validate_documents(&user(), &[storno.id]).unwrap();
    assert!(refused(&mut ledger, storno.id).contains("BR-55"));
    let allocation = Allocation {
        document: id,
        amount: lei("242"),
    };
    ledger
        .settle_storno(&user(), storno.id, &[allocation])
        .unwrap();
    let xml = generate(&mut ledger, "storno", storno.id);
    assert_eq!(all(&xml, "cbc:InvoiceTypeCode"), ["380"]);
    assert_eq!(all(&xml, "cbc:InvoicedQuantity"), ["-2.000"]);
    assert_eq!(all(&xml, "cbc:PriceAmount"), ["100.0000"]);
    assert_eq!(all(&xml, "cbc:TaxInclusiveAmount"), ["-242.00"]);
    assert!(
        xml.contains("<cbc:ID>1</cbc:ID>\n   <cbc:IssueDate>2026-03-10</cbc:IssueDate>"),
        "{xml}"
    );

    ledger
        .save_efactura_extra(&user(), storno.id, &extra(&[("credit_note", "da")]))
        .unwrap();
    let xml = generate(&mut ledger, "credit-note", storno.id);
    assert!(xml.contains(
        "<CreditNote xmlns=\"urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2\""
    ));
    assert_eq!(all(&xml, "cbc:CreditNoteTypeCode"), ["381"]);
    assert_eq!(all(&xml, "cbc:CreditedQuantity"), ["2.000"]);
    assert_eq!(all(&xml, "cbc:TaxInclusiveAmount"), ["242.00"]);
}

#[test]
fn reverse_charge_exempt_and_cross_border_categories() {
    let mut ledger = books();
    let home = customer(&mut ledger, "CLIENT", "RO1243", "RO");
    let german = customer(&mut ledger, "KUNDE GMBH", "DE123456789", "DE");
    let swiss = customer(&mut ledger, "KUNDE AG", "CH123", "CH");

    let id = sale(&mut ledger, home, "T", &[rated("1", "500", "707", "21")]);
    let xml = generate(&mut ledger, "reverse-charge", id);
    assert!(
        xml.contains("<cbc:ID>AE</cbc:ID>\n    <cbc:Percent>0.00</cbc:Percent>"),
        "{xml}"
    );
    assert!(xml.contains("VATEX-EU-AE"));

    let id = sale(&mut ledger, home, "S", &[rated("1", "10", "704", "0")]);
    let xml = generate(&mut ledger, "exempt", id);
    assert!(xml.contains("Scutit cu drept de deducere"));

    let id = sale(&mut ledger, german, "", &[rated("1", "100", "707", "0")]);
    assert!(refused(&mut ledger, id).contains("alegeți motivul scutirii"));
    ledger
        .save_efactura_extra(&user(), id, &extra(&[("exemption_code", "VATEX-EU-IC")]))
        .unwrap();
    assert!(refused(&mut ledger, id).contains("BR-IC-11"));
    // The buyer has no region, which the delivery address needs.
    ledger
        .save_efactura_extra(
            &user(),
            id,
            &extra(&[
                ("exemption_code", "VATEX-EU-IC"),
                ("delivery_date", "2026-03-10"),
            ]),
        )
        .unwrap();
    assert!(refused(&mut ledger, id).contains("BR-RO-200"));
    let fields = [
        ("exemption_code", "VATEX-EU-IC"),
        ("delivery_date", "2026-03-10"),
        ("delivery_county", "Bayern"),
        ("delivery_address", "Hauptstr. 1"),
        ("delivery_city", "München"),
    ];
    ledger
        .save_efactura_extra(&user(), id, &extra(&fields))
        .unwrap();
    let xml = generate(&mut ledger, "intra-community", id);
    assert!(xml.contains("<cbc:ID>K</cbc:ID>"));
    assert!(xml.contains("<cbc:CompanyID>DE123456789</cbc:CompanyID>"));

    let id = sale(&mut ledger, swiss, "", &[rated("1", "100", "707", "0")]);
    ledger
        .save_efactura_extra(&user(), id, &extra(&[("exemption_code", "VATEX-EU-G")]))
        .unwrap();
    let xml = generate(&mut ledger, "export", id);
    assert!(xml.contains("<cbc:ID>G</cbc:ID>"));

    let id = sale(&mut ledger, home, "", &[rated("1", "40", "707", "0")]);
    let xml = generate(&mut ledger, "zero", id);
    assert!(xml.contains("<cbc:ID>Z</cbc:ID>"));
}

#[test]
fn a_company_outside_vat_writes_category_o() {
    let mut ledger = books();
    let settings = Settings {
        vat: VatMode::None,
        ..Settings::default()
    };
    ledger.save_settings(&user(), &settings).unwrap();
    let to = customer(&mut ledger, "CLIENT", "RO1243", "RO");
    let id = sale(&mut ledger, to, "", &[rated("1", "100", "704", "0")]);
    let xml = generate(&mut ledger, "not-a-vat-payer", id);
    assert!(xml.contains("<cbc:ID>O</cbc:ID>"));
    assert!(!xml.contains("cbc:Percent"));
    assert!(!xml.contains("RO98765438"));
    // BR-O-02: neither side shows a VAT code.
    assert!(!xml.contains("RO1243"));
}

#[test]
fn a_person_a_receipt_invoice_a_margin_and_a_self_billed_invoice() {
    let mut ledger = books();
    let person = customer(&mut ledger, "POPESCU ION", "", "RO");
    let id = sale(&mut ledger, person, "f", &[rated("1", "10", "707", "21")]);
    let xml = generate(&mut ledger, "person-751", id);
    assert_eq!(all(&xml, "cbc:InvoiceTypeCode"), ["751"]);
    assert!(xml.contains("<cbc:CompanyID>0000000000000</cbc:CompanyID>"));

    let company_buyer = customer(&mut ledger, "CLIENT", "1243", "RO");
    let id = sale(
        &mut ledger,
        company_buyer,
        "U",
        &[rated("1", "100", "704", "21")],
    );
    let xml = generate(&mut ledger, "margin", id);
    assert!(xml.contains("VATEX-EU-D"));
    assert_eq!(all(&xml, "cbc:TaxExclusiveAmount"), ["121.00"]);
    assert_eq!(all(&xml, "cbc:TaxAmount"), ["0.00", "0.00"]);

    let supplier = Partner {
        name: "PRODUCĂTOR".into(),
        tax_code: "RO1235".into(),
        county: "Iași".into(),
        city: "Iași".into(),
        address: "Str. A".into(),
        ..Partner::default()
    };
    let supplier = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &supplier)
        .unwrap()
        .id;
    let head = DocumentHeader {
        kind: "L".into(),
        ..header(Direction::In, "AF1", supplier, "2026-03-11")
    };
    let id = validated(&mut ledger, &head, &[rated("10", "2", "371", "21")]);
    let xml = generate(&mut ledger, "self-billed", id);
    assert_eq!(all(&xml, "cbc:InvoiceTypeCode"), ["389"]);
    // The supplier sells and the company buys.
    let names = all(&xml, "cbc:RegistrationName");
    assert_eq!(names, ["PRODUCĂTOR", "EXEMPLU &amp; FIII &lt;SRL&gt;"]);
}

#[test]
fn packaging_green_tax_and_a_typed_value() {
    let mut ledger = books();
    let to = customer(&mut ledger, "CLIENT", "RO1243", "RO");
    let typed = NewLine {
        value: Some(lei("10.01")),
        ..rated("1000", "0.01", "707", "21")
    };
    let green = NewLine {
        name: "Taxă verde".into(),
        item_type: Some("TV".into()),
        item: Some(
            ledger
                .save_item(
                    &user(),
                    None,
                    &Item {
                        name: "Taxă verde".into(),
                        item_type: "TV".into(),
                        ..Item::default()
                    },
                )
                .unwrap()
                .id,
        ),
        account: None,
        ..rated("1", "5", "447", "21")
    };
    let id = sale(&mut ledger, to, "", &[typed, green]);
    let xml = generate(&mut ledger, "green-tax", id);
    assert!(
        xml.contains("<cbc:ChargeIndicator>true</cbc:ChargeIndicator>"),
        "{xml}"
    );
    assert_eq!(all(&xml, "cbc:ChargeTotalAmount"), ["5.00"]);
    // BT-149 is not sent: the price has as many decimals as the typed value needs.
    assert_eq!(all(&xml, "cbc:PriceAmount"), ["0.01001"]);
    assert!(!xml.contains("cbc:BaseQuantity"), "{xml}");
}

#[test]
fn missing_data_is_named_before_the_file_is_written() {
    let mut ledger = books();
    let partner = Partner {
        name: "FĂRĂ ADRESĂ".into(),
        tax_code: "RO1244".into(),
        ..Partner::default()
    };
    let to = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &partner)
        .unwrap()
        .id;
    let new = NewLine {
        unit: "BALOT".into(),
        ..rated("1", "10", "707", "21")
    };
    let id = sale(&mut ledger, to, "", &[new]);
    let message = refused(&mut ledger, id);
    for rule in ["BR-RO-111", "BR-CL-23", "ANAF", "Fișierul nu s-a generat"] {
        assert!(message.contains(rule), "{rule}: {message}");
    }
    let note = sale(&mut ledger, to, "n", &[rated("1", "1", "707", "0")]);
    assert!(refused(&mut ledger, note).contains("Ieșiri"));
    let draft = common::draft(
        &mut ledger,
        &header(Direction::Out, "", to, "2026-03-10"),
        &[],
    );
    assert!(refused(&mut ledger, draft).contains("nu este validat"));
}

fn settings(ledger: &mut Ledger, change: impl FnOnce(&mut EfacturaSettings)) {
    let mut settings = ledger.efactura_settings().unwrap();
    change(&mut settings);
    ledger.save_efactura_settings(&user(), &settings).unwrap();
}

#[test]
fn a_currency_invoice_sends_the_currency_and_the_vat_in_lei() {
    let mut ledger = books();
    let to = customer(&mut ledger, "CLIENT", "RO1243", "RO");
    let swiss = customer(&mut ledger, "KUNDE AG", "CH123", "CH");
    settings(&mut ledger, |s| s.reference_rate = true);
    let currency = |ledger: &mut Ledger, to: i64, kind: &str, rate: &str| {
        let new = FxHeader {
            header: DocumentHeader {
                kind: kind.into(),
                ..header(Direction::Out, "", to, "2026-03-10")
            },
            currency: "EUR".into(),
            rate: Some("5".parse().unwrap()),
            reception_rate: None,
            duty_account: None,
            commission_account: None,
            excise_account: None,
            vat_account: None,
        };
        let document = ledger.save_fx_document(&user(), None, &new).unwrap().id;
        let line = NewFxLine {
            line: rated("2", "10", "707", rate),
            ..NewFxLine::default()
        };
        ledger.save_fx_line(&user(), document, None, &line).unwrap();
        ledger.validate_documents(&user(), &[document]).unwrap();
        document
    };
    let id = currency(&mut ledger, to, "", "21");
    let xml = generate(&mut ledger, "currency", id);
    assert_eq!(all(&xml, "cbc:DocumentCurrencyCode"), ["EUR"]);
    assert_eq!(all(&xml, "cbc:TaxCurrencyCode"), ["RON"]);
    assert_eq!(all(&xml, "cbc:TaxExclusiveAmount"), ["20.00"]);
    assert_eq!(all(&xml, "cbc:TaxInclusiveAmount"), ["24.20"]);
    // BT-110 in the currency, then BT-111 in lei.
    assert_eq!(all(&xml, "cbc:TaxAmount"), ["4.20", "4.20", "21.00"]);
    assert!(
        xml.contains("<cbc:TaxAmount currencyID=\"RON\">21.00</cbc:TaxAmount>"),
        "{xml}"
    );
    assert!(
        xml.contains("Curs de referință: 1 EUR = 5.0000 RON"),
        "{xml}"
    );
    assert!(!xml.contains("currencyID=\"RON\">20.00"));

    // Without VAT a foreign customer is not offered, until the option says so.
    let id = currency(&mut ledger, swiss, "", "0");
    let offered = |ledger: &Ledger| {
        ledger
            .efactura_candidates(day("2026-03-01"), day("2026-03-31"), false)
            .unwrap()
            .iter()
            .any(|c| c.document == id)
    };
    assert!(!offered(&ledger));
    settings(&mut ledger, |s| s.currency_without_vat = true);
    assert!(offered(&ledger));
    ledger
        .save_efactura_extra(&user(), id, &extra(&[("exemption_code", "VATEX-EU-G")]))
        .unwrap();
    let xml = generate(&mut ledger, "currency-export", id);
    assert_eq!(all(&xml, "cbc:TaxAmount"), ["0.00", "0.00", "0.00"]);
}

#[test]
fn discounts_of_single_lines_and_of_the_invoice() {
    let mut ledger = books();
    let to = customer(&mut ledger, "CLIENT", "RO1243", "RO");
    let lines = [
        rated("3", "10", "707", "21"),
        rated("1", "100", "704", "21"),
    ];
    let unvalidated = |ledger: &mut Ledger, kind: DiscountKind, per_article: bool| {
        let head = header(Direction::Out, "", to, "2026-03-10");
        let id = draft(ledger, &head, &lines);
        let discount = Discount {
            kind,
            percent: Some("10".parse().unwrap()),
            per_article,
            ..Discount::default()
        };
        ledger.apply_discount(&user(), id, &discount).unwrap();
        ledger.validate_documents(&user(), &[id]).unwrap();
        id
    };
    // A position of its own for each article: the deduction of its line.
    let id = unvalidated(&mut ledger, DiscountKind::Commercial, true);
    let xml = generate(&mut ledger, "line-allowances", id);
    assert_eq!(all(&xml, "cbc:MultiplierFactorNumeric"), ["10.00", "10.00"]);
    assert_eq!(all(&xml, "cbc:BaseAmount"), ["30.00", "100.00"]);
    assert_eq!(
        all(&xml, "cbc:AllowanceChargeReason"),
        ["reducere comercială", "reducere comercială"]
    );
    assert_eq!(all(&xml, "cbc:AllowanceChargeReasonCode"), ["95", "95"]);
    assert_eq!(
        all(&xml, "cbc:LineExtensionAmount"),
        ["117.00", "27.00", "90.00"]
    );
    assert!(!xml.contains("AllowanceTotalAmount"));
    assert_eq!(all(&xml, "cbc:PayableAmount"), ["141.57"]);

    // The value of each line goes down: the price has its gross price and discount.
    let id = unvalidated(&mut ledger, DiscountKind::Lines, false);
    let xml = generate(&mut ledger, "price-discount", id);
    assert_eq!(all(&xml, "cbc:PriceAmount"), ["9.0000", "90.0000"]);
    assert_eq!(all(&xml, "cbc:BaseAmount"), ["10.0000", "100.0000"]);
    assert_eq!(all(&xml, "cbc:Amount"), ["1.0000", "10.0000"]);

    // A second discount on the same lines: both come off the same gross price.
    let head = header(Direction::Out, "", to, "2026-03-11");
    let id = draft(&mut ledger, &head, &lines);
    for _ in 0..2 {
        let discount = Discount {
            kind: DiscountKind::Lines,
            percent: Some("10".parse().unwrap()),
            ..Discount::default()
        };
        ledger.apply_discount(&user(), id, &discount).unwrap();
    }
    ledger.validate_documents(&user(), &[id]).unwrap();
    let xml = generate(&mut ledger, "two-price-discounts", id);
    assert_eq!(all(&xml, "cbc:PriceAmount"), ["8.1000", "81.0000"]);
    assert_eq!(all(&xml, "cbc:BaseAmount"), ["10.0000", "100.0000"]);
    assert_eq!(all(&xml, "cbc:Amount"), ["1.9000", "19.0000"]);

    // One position for each rate: a deduction of the whole invoice.
    let id = unvalidated(&mut ledger, DiscountKind::Financial, false);
    let xml = generate(&mut ledger, "document-allowance", id);
    assert_eq!(all(&xml, "cbc:AllowanceChargeReason"), ["scont"]);
    assert_eq!(all(&xml, "cbc:AllowanceTotalAmount"), ["13.00"]);
    assert_eq!(
        all(&xml, "cbc:LineExtensionAmount"),
        ["130.00", "30.00", "100.00"]
    );
}

#[test]
fn references_delivery_payee_contacts_and_notes() {
    let mut ledger = books();
    let mut partner = Partner {
        name: "CLIENT".into(),
        tax_code: "RO1243".into(),
        county: "CJ".into(),
        city: "Turda".into(),
        address: "Str. Lungă 1".into(),
        notes: "Client din 2020".into(),
        delegate: "Ana Primitor".into(),
        ..Partner::default()
    };
    partner.id = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &partner)
        .unwrap()
        .id;
    let to = partner.id;
    let agent = ledger
        .save_agent(
            &user(),
            None,
            &Agent {
                name: "Ion Agentul".into(),
                ..Agent::default()
            },
        )
        .unwrap()
        .id;
    let order = ledger
        .save_order(
            &user(),
            None,
            &OrderHeader {
                direction: Direction::Out,
                number: "CMD-9".into(),
                date: day("2026-03-01"),
                delivery: Some(day("2026-03-08")),
                partner: to,
                closed: None,
                currency: String::new(),
                notes: String::new(),
            },
        )
        .unwrap();
    let wanted = OrderLineInput {
        name: "Marfă comandată".into(),
        unit: "BUC".into(),
        rate: Some("21".parse().unwrap()),
        quantity: "2".parse().unwrap(),
        price: "50".parse().unwrap(),
        ..OrderLineInput::default()
    };
    ledger
        .save_order_line(&user(), order, None, &wanted)
        .unwrap();
    let mut note = header(Direction::Out, "AV-7", to, "2026-03-09");
    note.kind = "A".into();
    validated(&mut ledger, &note, &[rated("1", "20", "707", "21")]);
    let head = DocumentHeader {
        agent: Some(agent),
        ..header(Direction::Out, "F-10", to, "2026-03-10")
    };
    let id = draft(&mut ledger, &head, &[]);
    let open = ledger.open_order_lines(id).unwrap();
    let pick = OrderPick {
        order_line: open[0].1.id,
        quantity: "2".parse().unwrap(),
        warehouse: None,
    };
    ledger.take_from_orders(&user(), id, &[pick]).unwrap();
    let taken: Vec<Taken> = ledger
        .open_note_lines(id, false)
        .unwrap()
        .iter()
        .map(|o| Taken {
            note_line: o.line.id,
            quantity: "1".parse().unwrap(),
        })
        .collect();
    ledger.take_from_notes(&user(), id, &taken).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();

    let place = Place {
        partner: Some(to),
        code: "5941234567899".into(),
        name: "Depozit Nord".into(),
        street: "Str. Gării 5".into(),
        city: "Dej".into(),
        county: "Cluj".into(),
        postal_code: "405200".into(),
        ..Place::default()
    };
    ledger.save_place(&user(), &place).unwrap();
    ledger
        .save_buyer_identifier(&user(), to, "5941234567899")
        .unwrap();
    settings(&mut ledger, |s| {
        s.seller_identifier = "4006381333931".into();
        s.seller_contact = "Maria Emitent".into();
        s.client_info = true;
        s.client_balance = true;
        s.extra_info_1 = "Marfa circulă pe riscul cumpărătorului".into();
        s.iban_3 = "RO09 BTRL 0000 0012 3456 7890".into();
    });
    let fields = [
        ("delivery_code", "5941234567899"),
        ("payee_name", "Executor Exemplu"),
        ("payee_id", "1235"),
        ("payee_legal_id", "J12/1/2001"),
        ("enforcement", "da"),
        ("receipt_advice", "REC-1"),
        ("project", "P-1"),
        ("accounting_reference", "CC-4"),
        ("no_due", "da"),
    ];
    ledger
        .save_efactura_extra(&user(), id, &extra(&fields))
        .unwrap();
    let xml = generate(&mut ledger, "references", id);
    let block = |name: &str| {
        let start = xml
            .find(&format!("<cac:{name}>"))
            .unwrap_or_else(|| panic!("{name} in {xml}"));
        let end = xml[start..].find(&format!("</cac:{name}>")).unwrap();
        &xml[start..start + end]
    };
    assert!(block("OrderReference").contains("CMD-9"));
    assert!(block("DespatchDocumentReference").contains("AV-7"));
    assert!(block("ReceiptDocumentReference").contains("REC-1"));
    assert!(block("ProjectReference").contains("P-1"));
    assert!(xml.contains("<cbc:ActualDeliveryDate>2026-03-08</cbc:ActualDeliveryDate>"));
    let location = block("DeliveryLocation");
    assert!(
        location.contains("<cbc:ID schemeID=\"0088\">5941234567899</cbc:ID>"),
        "{location}"
    );
    assert!(location.contains("<cbc:PostalZone>405200</cbc:PostalZone>"));
    assert!(block("DeliveryParty").contains("Depozit Nord"));
    assert!(block("PayeeParty").contains("J12/1/2001"));
    // BT-29 and BT-46 are global location numbers.
    assert!(xml.contains("<cbc:ID schemeID=\"0088\">4006381333931</cbc:ID>"));
    assert!(block("AccountingCustomerParty").contains("schemeID=\"0088\">5941234567899"));
    assert!(block("AccountingSupplierParty").contains("Maria Emitent"));
    assert!(block("AccountingCustomerParty").contains("Ana Primitor"));
    assert!(!xml.contains("cbc:DueDate"));
    assert!(block("PaymentTerms").contains("Fără scadență la plată"));
    assert!(xml.contains("<cbc:Note>Client din 2020</cbc:Note>"));
    assert!(xml.contains("Sold client la 10.03.2026: "));
    assert!(xml.contains("Marfa circulă pe riscul cumpărătorului"));
    assert!(
        xml.contains(
            "<cbc:ID>RO09BTRL0000001234567890</cbc:ID>\n   <cbc:Name>Banca Transilvania</cbc:Name>"
        ),
        "{xml}"
    );

    // Without the typed name the sales agent is the contact of the seller.
    settings(&mut ledger, |s| {
        s.seller_contact.clear();
        s.buyer_contact = false;
    });
    let xml = generate(&mut ledger, "agent", id);
    assert!(xml.contains("<cbc:Name>Ion Agentul</cbc:Name>"), "{xml}");
    assert!(!xml.contains("Ana Primitor"));
}

#[test]
fn item_codes_serials_notes_and_attached_files() {
    let mut ledger = books();
    let to = customer(&mut ledger, "CLIENT", "RO1243", "RO");
    let item = Item {
        name: "Telefon".into(),
        unit: "BUC".into(),
        item_type: "17".into(),
        barcode: "5941234567899".into(),
        nc_code: "85171300".into(),
        cpv_code: "32250000-0".into(),
        notes: "Garanție 24 de luni".into(),
        ..Item::default()
    };
    let item = ledger.save_item(&user(), None, &item).unwrap();
    let codes = ItemExtras {
        codes: vec![CustomerCode {
            partner: to,
            code: "CL-77".into(),
        }],
        ..ItemExtras::default()
    };
    ledger.save_item_extras(&user(), item.id, &codes).unwrap();
    let sold = NewLine {
        item_type: Some("17".into()),
        item: Some(item.id),
        account: None,
        notes: "culoare neagră".into(),
        ..rated("2", "500", "704", "21")
    };
    let long = NewLine {
        name: "Serviciu de instalare și configurare la sediul clientului, cu deplasare inclusă"
            .into(),
        ..rated("1", "10", "704", "21")
    };
    let head = header(Direction::Out, "", to, "2026-03-10");
    let id = draft(&mut ledger, &head, &[sold, long]);
    let line = ledger.lines(id).unwrap()[0].id;
    let serials = ["IMEI-1", "IMEI-2"].map(Into::into);
    ledger.save_serials(&user(), id, line, &serials).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    assert!(
        ledger
            .add_efactura_attachment(&user(), id, "x.pdf", b"<script>")
            .is_err()
    );
    ledger
        .add_efactura_attachment(&user(), id, "../anexa 1.pdf", b"%PDF-1.4 test")
        .unwrap();
    settings(&mut ledger, |s| {
        s.item_info = true;
        s.serials = true;
    });
    let xml = generate(&mut ledger, "items", id);
    assert!(xml.contains("<cbc:Note>Garanție 24 de luni</cbc:Note>"));
    assert!(
        xml.contains("<cac:BuyersItemIdentification>\n    <cbc:ID>CL-77</cbc:ID>"),
        "{xml}"
    );
    assert!(xml.contains("listID=\"EN\">5941234567899<"));
    assert!(xml.contains("listID=\"SN\">IMEI-2<"));
    assert!(
        xml.contains("<cbc:Name>Serie produs</cbc:Name>\n    <cbc:Value>IMEI-1</cbc:Value>"),
        "{xml}"
    );
    assert!(xml.contains("<cbc:Description>culoare neagră</cbc:Description>"));
    // BT-153 has 60 characters; the whole name goes to the description.
    assert!(
        xml.contains(
            "<cbc:Name>Serviciu de instalare și configurare la sediul clientului, c</cbc:Name>"
        ),
        "{xml}"
    );
    assert!(xml.contains("<cbc:Description>Serviciu de instalare și configurare la sediul clientului, cu deplasare inclusă"));
    assert!(
        xml.contains("mimeCode=\"application/pdf\" filename=\"anexa 1.pdf\">JVBERi0xLjQgdGVzdA==<"),
        "{xml}"
    );

    settings(&mut ledger, |s| {
        s.item_info = false;
        s.serials = false;
        s.item_code = false;
        s.line_info = false;
    });
    let xml = generate(&mut ledger, "items-bare", id);
    for absent in [
        "CL-77",
        "IMEI-1",
        "Garanție",
        "culoare neagră",
        "SellersItemIdentification",
    ] {
        assert!(!xml.contains(absent), "{absent}");
    }
}

#[test]
fn advances_exemptions_of_type_d_and_invoices_issued_by_the_customer() {
    let mut ledger = books();
    let to = customer(&mut ledger, "CLIENT", "RO1243", "RO");
    let advance = NewLine {
        name: "Stornare avans din factura 1".into(),
        ..rated("-1", "40", "419", "21")
    };
    let id = sale(
        &mut ledger,
        to,
        "",
        &[rated("1", "100", "707", "21"), advance],
    );
    let xml = generate(&mut ledger, "advance", id);
    assert_eq!(all(&xml, "cbc:InvoicedQuantity"), ["1.000", "-1.000"]);
    assert_eq!(all(&xml, "cbc:TaxInclusiveAmount"), ["72.60"]);

    let id = sale(&mut ledger, to, "D", &[rated("1", "10", "704", "0")]);
    let xml = generate(&mut ledger, "exempt-d", id);
    assert!(xml.contains("<cbc:ID>E</cbc:ID>"));
    assert!(xml.contains("lit. a) și b)"));

    // Typed as issued by the customer: the program asks before it writes the file.
    let id = sale(&mut ledger, to, "L", &[rated("1", "10", "707", "21")]);
    let unsure = Actor {
        confirmed: false,
        ..user()
    };
    let asked = ledger.efactura_generate(&unsure, &company(), id);
    assert!(matches!(asked, Err(Error::Confirm(_))), "{asked:?}");
    let xml = generate(&mut ledger, "issued-by-customer", id);
    assert_eq!(all(&xml, "cbc:InvoiceTypeCode"), ["389"]);
}

#[test]
fn contracts_excise_the_two_rates_collections_and_contacts() {
    let mut ledger = books();
    let to = customer(&mut ledger, "CLIENT", "RO1243", "RO");
    let kind = ContractType {
        id: 0,
        name: "Abonament".into(),
        recurrence: Recurrence::Monthly,
        currency: String::new(),
        unlimited: true,
        penalty: Default::default(),
        penalty_net: false,
        due_days: 15,
        income_account: sym("706"),
        penalty_account: None,
        advance_account: None,
        rate_text: "lunar".into(),
        activity: None,
        unit: "LUNI".into(),
        price: Default::default(),
        vat: Some("21".parse().unwrap()),
    };
    let kind = ledger.save_contract_type(&user(), None, &kind).unwrap();
    let contract = Contract {
        id: 0,
        contract_type: kind,
        number: "AB-12".into(),
        partner: to,
        advance: lei("0"),
        value: lei("0"),
        installments: 0,
        amount: lei("100"),
        start: day("2026-03-05"),
        closed: false,
        notes: String::new(),
        lines: Vec::new(),
    };
    let today = day("2026-03-20");
    ledger
        .save_contract(&user(), None, &contract, today)
        .unwrap();
    let month = "2026-03".parse().unwrap();
    let due = ledger.due_installments(&user(), month, today).unwrap();
    let chosen = [Generation {
        installment: due[0].id,
        date: None,
        due: None,
        previous_index: None,
        current_index: None,
        rate: None,
    }];
    let id = ledger
        .invoice_installments(&user(), &chosen, today)
        .unwrap()
        .documents[0];
    ledger
        .pay(&user(), id, &payment("2026-03-05", "5311", "20"))
        .unwrap();
    let options = CompanyOptions {
        phone: "0264111222".into(),
        email: "facturi@exemplu.ro".into(),
        ..ledger.options().unwrap()
    };
    ledger.save_options(&user(), &options).unwrap();
    settings(&mut ledger, |s| s.collections = true);
    ledger
        .save_efactura_extra(&user(), id, &extra(&[("buyer_contact", "Dan Primește")]))
        .unwrap();
    let xml = generate(&mut ledger, "contract", id);
    assert!(
        xml.contains("<cac:ContractDocumentReference>\n  <cbc:ID>AB-12</cbc:ID>"),
        "{xml}"
    );
    assert!(xml.contains("<cbc:Telephone>0264111222</cbc:Telephone>"));
    assert!(xml.contains("<cbc:ElectronicMail>facturi@exemplu.ro</cbc:ElectronicMail>"));
    assert!(xml.contains("<cbc:Name>Dan Primește</cbc:Name>"));
    assert!(xml.contains("Încasat 20.00 lei la 05.03.2026"), "{xml}");
    assert_eq!(all(&xml, "cbc:PrepaidAmount"), ["20.00"]);

    // A person: the personal code goes only while the option is ticked. A discount on
    // another account is named "discount", and a delivery place without a GLN goes by
    // its name.
    let person = customer(&mut ledger, "POPESCU ION", "1960101410019", "RO");
    let rebate = NewLine {
        name: "Discount de fidelitate".into(),
        ..rated("-1", "5", "707", "21")
    };
    let id = sale(
        &mut ledger,
        person,
        "",
        &[rated("1", "100", "707", "21"), rebate],
    );
    let place = Place {
        partner: Some(person),
        code: "D2".into(),
        name: "Casa de vacanță".into(),
        street: "Str. Pădurii 2".into(),
        city: "Turda".into(),
        county: "CJ".into(),
        ..Place::default()
    };
    ledger.save_place(&user(), &place).unwrap();
    ledger
        .save_efactura_extra(&user(), id, &extra(&[("delivery_code", "D2")]))
        .unwrap();
    let xml = generate(&mut ledger, "person", id);
    assert!(xml.contains("1960101410019"));
    assert!(
        xml.contains("<cbc:AllowanceChargeReason>discount</cbc:AllowanceChargeReason>"),
        "{xml}"
    );
    assert!(
        xml.contains("<cac:DeliveryLocation>\n   <cbc:ID>Casa de vacanță</cbc:ID>"),
        "{xml}"
    );
    settings(&mut ledger, |s| s.cnp = false);
    let xml = generate(&mut ledger, "person-hidden", id);
    assert!(!xml.contains("1960101410019") && xml.contains("0000000000000"));
    // With a print form chosen, its own option decides.
    let form = PrintForm {
        name: "Persoane fizice".into(),
        cnp: true,
        ..PrintForm::default()
    };
    ledger.save_print_form(&user(), &form).unwrap();
    settings(&mut ledger, |s| s.print_form = form.name.clone());
    let xml = generate(&mut ledger, "person-form", id);
    assert!(xml.contains("1960101410019"));
    settings(&mut ledger, |s| s.print_form = String::new());

    // Excise and the two rates of a self-billed import go to the notes.
    let supplier = Partner {
        name: "PRODUCĂTOR".into(),
        tax_code: "RO1235".into(),
        county: "Iași".into(),
        city: "Iași".into(),
        address: "Str. A".into(),
        ..Partner::default()
    };
    let supplier = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &supplier)
        .unwrap()
        .id;
    let new = FxHeader {
        header: DocumentHeader {
            kind: "L".into(),
            ..header(Direction::In, "AF-9", supplier, "2026-03-11")
        },
        currency: "EUR".into(),
        rate: Some("5.1".parse().unwrap()),
        reception_rate: Some("5".parse().unwrap()),
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let id = ledger.save_fx_document(&user(), None, &new).unwrap().id;
    let goods = NewFxLine {
        line: rated("1", "100", "371", "21"),
        excise: Some(lei("12.50")),
        ..NewFxLine::default()
    };
    ledger.save_fx_line(&user(), id, None, &goods).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    let xml = generate(&mut ledger, "self-billed-currency", id);
    assert!(xml.contains("Cursul facturii: 1 EUR = 5.1000 RON"), "{xml}");
    assert!(
        xml.contains("Accize, cu titlu informativ: 12.50 lei"),
        "{xml}"
    );
}

#[test]
fn labels_receipts_and_the_data_of_the_parties() {
    let mut ledger = books();
    let to = customer(&mut ledger, "CLIENT", "RO1243", "RO");
    settings(&mut ledger, |s| s.header_info = true);
    // The references typed as lines of the additional information of the invoice.
    let head = DocumentHeader {
        notes: "Contract: 123\nComanda: 45\nAviz: 67".into(),
        ..header(Direction::Out, "", to, "2026-03-10")
    };
    let id = validated(&mut ledger, &head, &[rated("1", "10", "707", "21")]);
    let xml = generate(&mut ledger, "labels", id);
    for part in [
        "<cac:ContractDocumentReference>\n  <cbc:ID>123</cbc:ID>",
        "<cac:OrderReference>\n  <cbc:ID>45</cbc:ID>",
        "<cac:DespatchDocumentReference>\n  <cbc:ID>67</cbc:ID>",
        "Comanda: 45",
        // BT-29 without a configured identifier is the tax code.
        "<cac:PartyIdentification>\n    <cbc:ID>98765438</cbc:ID>",
    ] {
        assert!(xml.contains(part), "{part}: {xml}");
    }
    assert_eq!(all(&xml, "cbc:InvoiceTypeCode"), ["380"]);
    // There is a due date, so the text for none is not sent.
    assert!(!xml.contains("Fără scadență"));
    // The program prints the fiscal receipt of the sale.
    ledger.mark_document(&user(), id, Mark::Receipt).unwrap();
    ledger.mark_document(&user(), id, Mark::Receipt).unwrap();
    let xml = generate(&mut ledger, "receipt-751", id);
    assert_eq!(all(&xml, "cbc:InvoiceTypeCode"), ["751"]);

    // A self-billed invoice gives the telephone and the address of the supplier.
    let supplier = Partner {
        name: "PRODUCĂTOR".into(),
        tax_code: "RO1235".into(),
        county: "Iași".into(),
        city: "Iași".into(),
        address: "Str. A".into(),
        phone: "0232000111".into(),
        email: "vanzari@producator.ro".into(),
        ..Partner::default()
    };
    let supplier = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &supplier)
        .unwrap()
        .id;
    let head = DocumentHeader {
        kind: "L".into(),
        ..header(Direction::In, "AF-2", supplier, "2026-03-11")
    };
    let id = validated(&mut ledger, &head, &[rated("1", "10", "371", "21")]);
    let xml = generate(&mut ledger, "self-billed-contact", id);
    assert!(
        xml.contains("<cbc:Telephone>0232000111</cbc:Telephone>"),
        "{xml}"
    );
    assert!(xml.contains("<cbc:ElectronicMail>vanzari@producator.ro</cbc:ElectronicMail>"));
}
