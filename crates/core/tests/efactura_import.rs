//! Received invoices: from the file of one company's sale into the books of the buyer, and
//! the SPV client with a test double.
#![allow(clippy::unwrap_used)]

mod common;

use std::io::{Cursor, Write};

use chrono::NaiveDate;

use common::{books, day, draft, header, lei, line, supplier, user, validated};
use libreconta_core::catalog::{Group, GroupCategory, Item, Warehouse};
use libreconta_core::company::Company;
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::efactura_import::{ImportChoice, LineChoice};
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::partner_rules::TradeOptions;
use libreconta_core::recode::Recoded;
use libreconta_core::spv::{
    Message, NotConnected, PartnerData, SpvClient, TransportMessage, TransportReceipt,
    TransportState, Upload, UploadState,
};
use libreconta_core::{Error, Result};

fn company(name: &str, tax_code: &str) -> Company {
    Company {
        name: name.into(),
        tax_code: tax_code.into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. A 1".into(),
        iban_1: "RO49AAAA1B31007593840000".into(),
        ..Company::default()
    }
}

fn seller() -> Company {
    company("VÂNZĂTOR SRL", "98765438")
}

fn buyer() -> Company {
    company("CUMPĂRĂTOR SRL", "1243")
}

/// The XML of a sale made by the seller to the buyer.
fn sale_xml(kind: &str, lines: &[NewLine]) -> String {
    let mut ledger = books();
    let to = Partner {
        name: "CUMPĂRĂTOR SRL".into(),
        tax_code: "RO1243".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        ..Partner::default()
    };
    let to = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &to)
        .unwrap()
        .id;
    let head = DocumentHeader {
        kind: kind.into(),
        notes: "Contract: 9".into(),
        ..header(Direction::Out, "", to, "2026-03-10")
    };
    let id = validated(&mut ledger, &head, lines);
    let file = ledger.efactura_generate(&user(), &seller(), id).unwrap();
    ledger.efactura_file(file.id).unwrap().1
}

fn zipped(upload_id: &str, xml: &str) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    let options = zip::write::SimpleFileOptions::default();
    for (name, content) in [
        (format!("{upload_id}.xml"), xml),
        (format!("semnatura_{upload_id}.xml"), "<Signature/>"),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    out.into_inner()
}

fn ordinary() -> String {
    let goods = NewLine {
        name: "Marfă \"A\"".into(),
        unit: "BUC".into(),
        ..line("3", "33.3333", "707")
    };
    let books = NewLine {
        name: "Cărți".into(),
        rate: Some("11".parse().unwrap()),
        ..line("2", "50", "707")
    };
    let discount = NewLine {
        name: "Reducere".into(),
        ..line("-1", "10", "709")
    };
    sale_xml("", &[goods, books, discount])
}

#[test]
fn a_received_zip_becomes_a_purchase_and_keeps_its_file() {
    let mut ledger = books();
    let archive = zipped("5001234567", &ordinary());
    let received = ledger
        .efactura_receive(&user(), &buyer(), "3007.zip", &archive, None)
        .unwrap();
    assert_eq!(received.upload_id, "5001234567");
    assert_eq!((received.state, received.total), ("new", lei("219.90")));
    let again = ledger.efactura_receive(&user(), &buyer(), "x.zip", &archive, None);
    assert!(again.unwrap_err().to_string().contains("deja preluată"));

    let detail = ledger.efactura_detail(received.id).unwrap();
    assert_eq!(detail.partner, None);
    assert_eq!(detail.supplier.tax_code, "RO98765438");
    assert_eq!(detail.supplier.county, "CJ");
    let lines: Vec<(String, String, String, String)> = detail
        .lines
        .iter()
        .map(|l| {
            (
                l.name.clone(),
                l.value.to_string(),
                l.vat.to_string(),
                l.account.to_string(),
            )
        })
        .collect();
    let row = |a: &str, b: &str, c: &str, d: &str| (a.into(), b.into(), c.into(), d.into());
    assert_eq!(
        lines,
        [
            row("Marfă \"A\"", "100.00", "21.00", "628"),
            row("Cărți", "100.00", "11.00", "628"),
            row("reducere comercială", "-10.00", "-2.10", "609"),
        ]
    );

    let choice = ImportChoice {
        partner: None,
        accounts: vec![Some("371".parse().unwrap()), None, None],
        ..ImportChoice::default()
    };
    let document = ledger
        .efactura_import(&user(), received.id, &choice)
        .unwrap();
    let saved = ledger.document(document).unwrap();
    assert!(!saved.validated);
    assert_eq!(
        (saved.total, saved.header.spv_id.as_str()),
        (lei("219.90"), "5001234567")
    );
    assert_eq!(saved.partner_name, "VÂNZĂTOR SRL");
    assert_eq!(ledger.lines(document).unwrap()[0].account.as_str(), "371");
    ledger.validate_documents(&user(), &[document]).unwrap();
    let kept = ledger.efactura_original(received.id).unwrap();
    assert_eq!(kept, ("3007.zip".to_owned(), archive));
    assert_eq!(ledger.efactura_received().unwrap()[0].state, "imported");
    assert!(
        ledger
            .efactura_import(&user(), received.id, &choice)
            .is_err()
    );

    // A deleted purchase frees the invoice, and the supplier is found by its tax code.
    ledger
        .devalidate_document(&user(), document, false)
        .unwrap();
    ledger.delete_document(&user(), document).unwrap();
    assert_eq!(ledger.efactura_received().unwrap()[0].state, "new");
    let detail = ledger.efactura_detail(received.id).unwrap();
    assert!(detail.partner.is_some());
    assert_eq!(ledger.partners(PartnerKind::Supplier).unwrap().len(), 1);
}

#[test]
fn the_account_of_the_supplier_is_proposed_again() {
    let mut ledger = books();
    let known = Partner {
        name: "Alt nume".into(),
        tax_code: "98765438".into(),
        ..Partner::default()
    };
    let known = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &known)
        .unwrap()
        .id;
    let head = header(Direction::In, "OLD", known, "2026-02-01");
    let new = NewLine {
        name: "carti".into(),
        ..line("1", "5", "3028")
    };
    validated(&mut ledger, &head, &[new]);
    let received = ledger
        .efactura_receive(&user(), &buyer(), "77.xml", ordinary().as_bytes(), None)
        .unwrap();
    let detail = ledger.efactura_detail(received.id).unwrap();
    assert_eq!(detail.partner, Some(known));
    assert!(
        detail
            .lines
            .iter()
            .take(2)
            .all(|l| l.account.as_str() == "3028")
    );
}

#[test]
fn reverse_charge_is_imported_with_the_buyers_rate() {
    let mut ledger = books();
    let xml = sale_xml("T", &[line("1", "500", "707")]);
    let received = ledger
        .efactura_receive(&user(), &buyer(), "f.xml", xml.as_bytes(), Some("88"))
        .unwrap();
    let detail = ledger.efactura_detail(received.id).unwrap();
    assert!(detail.reverse_charge);
    assert_eq!(detail.lines[0].vat, lei("105"));
    let id = ledger
        .efactura_import(&user(), received.id, &ImportChoice::default())
        .unwrap();
    let saved = ledger.document(id).unwrap();
    assert_eq!(saved.header.kind, "T");
    ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(ledger.document(id).unwrap().unpaid, lei("500"));
}

fn receive(ledger: &mut Ledger, actor: &Actor, content: &[u8]) -> Result<i64> {
    ledger
        .efactura_receive(actor, &buyer(), "1.xml", content, None)
        .map(|r| r.id)
}

#[test]
fn hostile_and_wrong_files_are_refused() {
    let mut ledger = books();
    let good = ordinary();
    for (content, why) in [
        (
            "<!DOCTYPE x [<!ENTITY a SYSTEM \"file:///etc/passwd\">]><Invoice>&a;</Invoice>".into(),
            "DOCTYPE",
        ),
        ("<Order/>".into(), "nu este o factură"),
        (good.replace(">RON<", ">EUR<"), "valută"),
        (
            good.replace(
                "<cbc:TaxInclusiveAmount currencyID=\"RON\">219.90",
                "<cbc:TaxInclusiveAmount currencyID=\"RON\">9219.90",
            ),
            "Totalurile",
        ),
        (good.replace("2026-03-10", "10.03.2026"), "Dată greșită"),
        (good.replace(">3.000<", ">3e9<"), "Număr greșit"),
    ] {
        let content: String = content;
        let error = receive(&mut ledger, &user(), content.as_bytes()).unwrap_err();
        assert!(error.to_string().contains(why), "{why}: {error}");
    }
    let no_index = ledger.efactura_receive(&user(), &buyer(), "a.xml", good.as_bytes(), None);
    assert!(no_index.unwrap_err().to_string().contains("ID"));
    let mismatch = ledger.efactura_receive(&user(), &buyer(), "5.xml", good.as_bytes(), Some("6"));
    assert!(mismatch.is_err());
    // An invoice for someone else is a question.
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let other = company("ALTA", "1235");
    let asked = ledger.efactura_receive(&careful, &other, "9.xml", good.as_bytes(), None);
    assert!(matches!(asked, Err(Error::Confirm(_))));
    assert!(ledger.efactura_received().unwrap().is_empty());
}

/// Accepts every upload and has one invoice waiting.
struct Double {
    sent: Vec<(String, Upload)>,
    archive: Vec<u8>,
}

impl SpvClient for Double {
    fn upload(&mut self, cui: &str, xml: &str, upload: Upload) -> Result<String> {
        assert!(xml.contains("<Invoice "));
        self.sent.push((cui.to_owned(), upload));
        Ok("4444".to_owned())
    }

    fn state(&mut self, upload_id: &str) -> Result<UploadState> {
        assert_eq!(upload_id, "4444");
        Ok(UploadState::Rejected {
            download_id: "e1".to_owned(),
        })
    }

    fn messages(&mut self, _: &str, days: u32) -> Result<Vec<Message>> {
        assert_eq!(days, 30);
        Ok(vec![Message {
            id: "91".to_owned(),
            upload_id: "5555".to_owned(),
            kind: "FACTURA PRIMITA".to_owned(),
            created: "202603101200".to_owned(),
            details: String::new(),
        }])
    }

    fn download(&mut self, id: &str) -> Result<Vec<u8>> {
        Ok(match id {
            "e1" => zipped(
                "4444",
                "<header><Error errorMessage=\"BR-RO-010\"/></header>",
            ),
            _ => self.archive.clone(),
        })
    }

    fn validate(&mut self, _: &str, _: bool) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn pdf(&mut self, _: &str, _: bool) -> Result<Vec<u8>> {
        NotConnected.pdf("", false)
    }

    fn transport_upload(&mut self, _: &str, _: &str) -> Result<TransportReceipt> {
        NotConnected.transport_upload("", "")
    }

    fn transport_state(&mut self, _: &str) -> Result<TransportState> {
        NotConnected.transport_state("")
    }

    fn transport_messages(&mut self, _: &str, _: u32) -> Result<Vec<TransportMessage>> {
        NotConnected.transport_messages("", 1)
    }

    fn lookup(&mut self, _: &str, _: NaiveDate) -> Result<Option<PartnerData>> {
        Ok(None)
    }
}

#[test]
fn the_client_moves_the_states_and_fetches_once() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let head = DocumentHeader {
        kind: "L".into(),
        ..header(Direction::In, "AF1", from, "2026-03-10")
    };
    let id = validated(&mut ledger, &head, &[line("1", "1", "628")]);
    let mut company = buyer();
    company.tax_code = "1243".into();
    let partner = Partner {
        id: from,
        name: "FURNIZOR".into(),
        tax_code: "RO1235".into(),
        county: "CJ".into(),
        city: "Dej".into(),
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), PartnerKind::Supplier, Some(from), &partner)
        .unwrap();
    let file = ledger.efactura_generate(&user(), &company, id).unwrap();

    let refused = ledger.efactura_send(&user(), &company, file.id, &mut NotConnected);
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("nu este conectat")
    );
    let mut double = Double {
        sent: Vec::new(),
        archive: zipped("5555", &ordinary()),
    };
    ledger
        .efactura_send(&user(), &company, file.id, &mut double)
        .unwrap();
    assert!(double.sent[0].1.self_billed && !double.sent[0].1.credit_note);
    assert!(
        ledger
            .efactura_send(&user(), &company, file.id, &mut double)
            .is_err()
    );
    assert_eq!(ledger.document(id).unwrap().header.spv_id, "4444");
    assert_eq!(ledger.efactura_refresh(&user(), &mut double).unwrap(), 1);
    let kept = &ledger.efactura_files().unwrap()[0];
    assert_eq!(
        (kept.state.as_str(), kept.message.as_str()),
        ("rejected", "BR-RO-010")
    );
    for added in [1, 0] {
        let got = ledger
            .efactura_fetch(&user(), &buyer(), &mut double)
            .unwrap();
        assert_eq!(got, added);
    }
}

#[test]
fn cash_vat_follows_the_invoice_or_the_supplier() {
    let cash_vat_entries = |ledger: &mut Ledger, document: i64| {
        ledger.validate_documents(&user(), &[document]).unwrap();
        let entries = ledger.document_entries(document).unwrap();
        entries.iter().any(|e| e.debit.as_str().starts_with("4428"))
    };
    let import = |ledger: &mut Ledger, index: &str, xml: &str| {
        let received = ledger
            .efactura_receive(
                &user(),
                &buyer(),
                &format!("{index}.xml"),
                xml.as_bytes(),
                None,
            )
            .unwrap();
        ledger
            .efactura_import(&user(), received.id, &ImportChoice::default())
            .unwrap()
    };
    let xml = sale_xml("", &[line("1", "1000", "707")]);
    let known = Partner {
        name: "VÂNZĂTOR SRL".into(),
        tax_code: "RO98765438".into(),
        ..Partner::default()
    };

    // A supplier that the user ticked for cash VAT in "Setări comerciale".
    let mut ledger = books();
    let supplier = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &known)
        .unwrap()
        .id;
    let options = TradeOptions {
        cash_vat: false,
        cash_vat_suppliers: vec![supplier],
    };
    ledger.save_trade_options(&user(), &options).unwrap();
    let document = import(&mut ledger, "1", &xml);
    assert!(ledger.document(document).unwrap().header.cash_vat);
    assert!(cash_vat_entries(&mut ledger, document), "VAT waits in 4428");

    // Any other supplier, until the invoice itself says so.
    let mut ledger = books();
    ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &known)
        .unwrap();
    let document = import(&mut ledger, "2", &xml);
    assert!(!ledger.document(document).unwrap().header.cash_vat);
    assert!(!cash_vat_entries(&mut ledger, document));
    let said = xml.replace(
        "<cbc:DocumentCurrencyCode>",
        "<cbc:Note>TVA la încasare</cbc:Note>\n <cbc:DocumentCurrencyCode>",
    );
    let mut ledger = books();
    let document = import(&mut ledger, "3", &said);
    assert!(ledger.document(document).unwrap().header.cash_vat);
    assert!(cash_vat_entries(&mut ledger, document));
    let denied = said.replace("TVA la încasare", "Nu aplicăm TVA la încasare");
    let mut ledger = books();
    let document = import(&mut ledger, "4", &denied);
    assert!(!ledger.document(document).unwrap().header.cash_vat);
}

fn receive_as(ledger: &mut Ledger, index: u32, xml: &str) -> i64 {
    ledger
        .efactura_receive(
            &user(),
            &buyer(),
            &format!("{index}.xml"),
            xml.as_bytes(),
            None,
        )
        .unwrap()
        .id
}

/// A sale in euro of the seller to the buyer.
fn currency_xml() -> String {
    let mut ledger = books();
    let to = Partner {
        name: "CUMPĂRĂTOR SRL".into(),
        tax_code: "RO1243".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        ..Partner::default()
    };
    let to = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &to)
        .unwrap()
        .id;
    let new = FxHeader {
        header: header(Direction::Out, "EU-7", to, "2026-03-10"),
        currency: "EUR".into(),
        rate: Some("5".parse().unwrap()),
        reception_rate: None,
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let id = ledger.save_fx_document(&user(), None, &new).unwrap().id;
    let goods = NewFxLine {
        line: line("2", "10", "707"),
        ..NewFxLine::default()
    };
    ledger.save_fx_line(&user(), id, None, &goods).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    let file = ledger.efactura_generate(&user(), &seller(), id).unwrap();
    ledger.efactura_file(file.id).unwrap().1
}

#[test]
fn an_invoice_in_currency_becomes_a_purchase_in_currency() {
    let mut ledger = books();
    let id = receive_as(&mut ledger, 1, &currency_xml());
    let detail = ledger.efactura_detail(id).unwrap();
    assert_eq!(detail.currency, "EUR");
    // No stored rate: the VAT in lei and in euro show it.
    assert_eq!(detail.rate.unwrap().to_string(), "5.000000");
    assert_eq!(
        (detail.total, detail.lines[0].value),
        (lei("24.20"), lei("20"))
    );
    let choice = ImportChoice {
        rate: Some("4.9".parse().unwrap()),
        ..ImportChoice::default()
    };
    let document = ledger.efactura_import(&user(), id, &choice).unwrap();
    let (saved, lines) = ledger.fx_document(document).unwrap();
    assert_eq!(saved.currency, "EUR");
    assert_eq!(
        (saved.total_fx, saved.document.total),
        (lei("24.20"), lei("118.58"))
    );
    assert_eq!(lines[0].fx.value, lei("20"));
    ledger.validate_documents(&user(), &[document]).unwrap();
    assert_eq!(ledger.document(document).unwrap().total, lei("118.58"));
}

#[test]
fn choices_are_remembered_and_lines_merge_and_link() {
    let mut ledger = books();
    let shop = ledger
        .save_warehouse(
            &user(),
            None,
            &Warehouse {
                name: "DEPOZIT".into(),
                ..Warehouse::default()
            },
        )
        .unwrap()
        .id;
    let item = ledger
        .save_item(
            &user(),
            None,
            &Item {
                name: "Hârtie A4".into(),
                unit: "BUC".into(),
                item_type: "01".into(),
                barcode: "5941234567899".into(),
                ..Item::default()
            },
        )
        .unwrap();
    let goods = NewLine {
        name: "Top de hârtie".into(),
        unit: "BUC".into(),
        ..line("3", "10", "707")
    };
    let more = NewLine {
        name: "Plicuri".into(),
        ..line("1", "5", "707")
    };
    let pens = NewLine {
        name: "Pixuri".into(),
        ..line("1", "7", "707")
    };
    let xml = sale_xml("", &[goods, more, pens]);
    // The supplier's code of the article is the key of the memory.
    let coded = xml.replacen(
        "<cbc:Name>Top de hârtie</cbc:Name>",
        "<cbc:Name>Top de hârtie</cbc:Name><cac:SellersItemIdentification><cbc:ID>TOP-80</cbc:ID></cac:SellersItemIdentification>",
        1,
    );
    let first = receive_as(&mut ledger, 1, &coded);
    let detail = ledger.efactura_detail(first).unwrap();
    assert_eq!(detail.lines[0].item, None);
    assert_eq!(detail.lines[0].code, "TOP-80");

    // A quantity warehouse needs an article on each line.
    let stored = LineChoice {
        warehouse: Some(shop),
        ..LineChoice::default()
    };
    let choice = ImportChoice {
        lines: vec![stored.clone()],
        ..ImportChoice::default()
    };
    let refused = ledger.efactura_import(&user(), first, &choice);
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("alegeți articolul")
    );
    assert!(ledger.partners(PartnerKind::Supplier).unwrap().is_empty());

    // Two lines of the same rate and account become one.
    let choice = ImportChoice {
        lines: vec![LineChoice {
            item: Some(item.id),
            account: Some("371".parse().unwrap()),
            ..stored
        }],
        merge: vec![vec![1, 2]],
        ..ImportChoice::default()
    };
    let document = ledger.efactura_import(&user(), first, &choice).unwrap();
    let lines = ledger.lines(document).unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        (lines[0].name.as_str(), lines[0].item, lines[0].warehouse),
        ("Hârtie A4", Some(item.id), Some(shop))
    );
    assert_eq!((lines[1].value, lines[1].vat), (lei("12"), lei("2.52")));
    let links = ledger.efactura_item_links().unwrap();
    assert!(
        links
            .iter()
            .any(|l| l.key == "c:TOP-80" && l.item == Some(item.id))
    );

    // The next invoice of the supplier with the same code gets the same answers.
    let second = receive_as(
        &mut ledger,
        2,
        &coded.replace("Top de hârtie", "Hârtie, top"),
    );
    let detail = ledger.efactura_detail(second).unwrap();
    let line0 = &detail.lines[0];
    assert_eq!(
        (
            line0.item,
            line0.warehouse,
            line0.account.as_str(),
            line0.item_type.as_deref()
        ),
        (Some(item.id), Some(shop), "371", Some("01"))
    );
    let partner = detail.partner.unwrap();
    ledger
        .delete_efactura_item_link(&user(), partner, "c:TOP-80")
        .unwrap();
    // Without the link the article is not known by that code and name any more.
    assert_eq!(ledger.efactura_detail(second).unwrap().lines[0].item, None);

    // The same number is already in the books: "Accept" leaves it, and it can be linked.
    let existing = ledger.efactura_received().unwrap()[1].existing;
    assert_eq!(existing, None, "the imported document has its own invoice");
    let typed = draft(
        &mut ledger,
        &header(Direction::In, "1", partner, "2026-03-10"),
        &[line("1", "1", "628")],
    );
    let outcomes = ledger.efactura_accept(&user(), &[second]).unwrap();
    assert_eq!(outcomes[0].document, None);
    assert!(
        outcomes[0].message.contains("deja"),
        "{}",
        outcomes[0].message
    );
    let unsure = Actor {
        confirmed: false,
        ..user()
    };
    let asked = ledger.efactura_link(&unsure, second, typed);
    assert!(matches!(asked, Err(Error::Confirm(_))), "{asked:?}");
    ledger.efactura_link(&user(), second, typed).unwrap();
    assert_eq!(ledger.document(typed).unwrap().header.spv_id, "2");
    assert!(ledger.efactura_link(&user(), second, typed).is_err());
}

#[test]
fn barcodes_base_quantities_credit_notes_and_attached_files() {
    let mut ledger = books();
    let item = ledger
        .save_item(
            &user(),
            None,
            &Item {
                name: "Alt nume".into(),
                item_type: "01".into(),
                barcode: "5941234567899".into(),
                ..Item::default()
            },
        )
        .unwrap();
    let xml = sale_xml("", &[line("2", "50", "707")]);
    let changed = xml
        .replace(
            "<cac:ClassifiedTaxCategory>",
            "<cac:StandardItemIdentification><cbc:ID>5941234567899</cbc:ID></cac:StandardItemIdentification><cac:ClassifiedTaxCategory>",
        )
        // A price for a hundred pieces (BT-149).
        .replace(
            "<cbc:PriceAmount currencyID=\"RON\">50.0000</cbc:PriceAmount>",
            "<cbc:PriceAmount currencyID=\"RON\">5000.0000</cbc:PriceAmount><cbc:BaseQuantity>100</cbc:BaseQuantity>",
        )
        .replace(
            "<cac:AccountingSupplierParty>",
            "<cac:AdditionalDocumentReference><cbc:ID>1</cbc:ID><cac:Attachment>\
             <cbc:EmbeddedDocumentBinaryObject mimeCode=\"text/html\" filename=\"../../x.html\">PHNjcmlwdD4=</cbc:EmbeddedDocumentBinaryObject>\
             </cac:Attachment></cac:AdditionalDocumentReference><cac:AccountingSupplierParty>",
        );
    let mut archive = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut archive);
    let options = zip::write::SimpleFileOptions::default();
    for (name, content) in [("7.xml", changed.as_bytes()), ("7.pdf", b"%PDF-1.4")] {
        zip.start_file(name, options).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap();
    let id = ledger
        .efactura_receive(&user(), &buyer(), "7.zip", &archive.into_inner(), None)
        .unwrap()
        .id;
    let detail = ledger.efactura_detail(id).unwrap();
    assert_eq!(detail.lines[0].item, Some(item.id), "found by the barcode");
    assert_eq!(detail.lines[0].price.to_string(), "50.0000");
    let files: Vec<(&str, &str)> = detail
        .attachments
        .iter()
        .map(|a| (a.name.as_str(), a.mime.as_str()))
        .collect();
    // The name loses its folders, and the declared type is not believed.
    assert_eq!(
        files,
        [
            ("x.html", "application/octet-stream"),
            ("7.pdf", "application/pdf")
        ]
    );
    assert_eq!(ledger.efactura_attachment(id, 1).unwrap().1, b"%PDF-1.4");
    assert!(ledger.efactura_attachment(id, 2).is_err());

    // A credit note turns the quantities and amounts.
    let mut other = books();
    let to = customer_of_buyer(&mut other);
    let head = header(Direction::Out, "5", to, "2026-03-12");
    let sale = validated(&mut other, &head, &[line("1", "100", "707")]);
    let storno = other
        .storno_document(&user(), sale, day("2026-03-20"))
        .unwrap();
    other.validate_documents(&user(), &[storno.id]).unwrap();
    let extra = [
        ("credit_note".to_owned(), "da".to_owned()),
        ("original_number".to_owned(), "5".to_owned()),
    ]
    .into();
    other
        .save_efactura_extra(&user(), storno.id, &extra)
        .unwrap();
    let file = other
        .efactura_generate(&user(), &seller(), storno.id)
        .unwrap();
    let note = other.efactura_file(file.id).unwrap().1;
    let id = receive_as(&mut ledger, 8, &note);
    let detail = ledger.efactura_detail(id).unwrap();
    assert_eq!(detail.total, lei("-121"));
    assert_eq!(detail.references, ["5"]);
    let document = ledger
        .efactura_import(&user(), id, &ImportChoice::default())
        .unwrap();
    assert_eq!(
        ledger.lines(document).unwrap()[0].quantity.to_string(),
        "-1.000"
    );
}

fn customer_of_buyer(ledger: &mut Ledger) -> i64 {
    let partner = Partner {
        name: "CUMPĂRĂTOR SRL".into(),
        tax_code: "RO1243".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), PartnerKind::Customer, None, &partner)
        .unwrap()
        .id
}

#[test]
fn merged_suppliers_keep_one_memory() {
    let mut ledger = books();
    let xml = sale_xml("", &[line("1", "10", "707")]);
    let first = receive_as(&mut ledger, 1, &xml);
    ledger
        .efactura_import(&user(), first, &ImportChoice::default())
        .unwrap();
    // The same article entered again for a second record of the supplier.
    let twin = Partner {
        name: "VÂNZĂTOR BIS".into(),
        tax_code: "98765438".into(),
        ..Partner::default()
    };
    let twin = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &twin)
        .unwrap();
    let second = receive_as(&mut ledger, 2, &xml.replace(">1</cbc:ID>", ">2</cbc:ID>"));
    let choice = ImportChoice {
        partner: Some(twin.id),
        accounts: vec![Some("3028".parse().unwrap())],
        ..ImportChoice::default()
    };
    ledger.efactura_import(&user(), second, &choice).unwrap();
    assert_eq!(ledger.efactura_item_links().unwrap().len(), 2);
    ledger
        .save_buyer_identifier(&user(), twin.id, "X1")
        .unwrap();
    let kept = ledger.partners(PartnerKind::Supplier).unwrap()[0].clone();
    ledger
        .save_buyer_identifier(&user(), kept.id, "X0")
        .unwrap();
    ledger
        .recode(&user(), Recoded::Supplier, &twin.code, &kept.code)
        .unwrap();
    let links = ledger.efactura_item_links().unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(
        (links[0].partner, links[0].account.as_str()),
        (kept.id, "628")
    );
    assert_eq!(ledger.buyer_identifier(kept.id).unwrap(), "X0");
}

#[test]
fn the_import_takes_its_defaults_from_the_settings_or_from_earlier_records() {
    let mut ledger = books();
    let mut warehouse = |name: &str| {
        let new = Warehouse {
            name: name.into(),
            ..Warehouse::default()
        };
        ledger.save_warehouse(&user(), None, &new).unwrap().id
    };
    let usual = warehouse("DEPOZIT");
    let group = Group {
        code: "1".into(),
        name: "Diverse".into(),
        ..Group::default()
    };
    let group = ledger
        .save_group(&user(), GroupCategory::Items, None, &group)
        .unwrap()
        .id;
    let mut settings = ledger.efactura_settings().unwrap();
    settings.account = "3028".into();
    settings.item_type = "01".into();
    settings.warehouse = usual.to_string();
    settings.group = group.to_string();
    settings.account_from_history = false;
    settings.item_type_from_history = false;
    settings.warehouse_from_history = false;
    settings.group_from_history = false;
    ledger.save_efactura_settings(&user(), &settings).unwrap();
    let vendor = Partner {
        name: "VÂNZĂTOR SRL".into(),
        tax_code: "98765438".into(),
        ..Partner::default()
    };
    let vendor = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &vendor)
        .unwrap()
        .id;
    // An earlier purchase of the same article name, on another account.
    let before = NewLine {
        name: "Cărți".into(),
        ..line("1", "10", "604")
    };
    let head = header(Direction::In, "OLD-1", vendor, "2026-02-01");
    validated(&mut ledger, &head, &[before]);
    let goods = NewLine {
        name: "Cărți".into(),
        ..line("2", "50", "707")
    };
    let id = receive_as(&mut ledger, 1, &sale_xml("", &[goods]));
    let proposed = ledger.efactura_detail(id).unwrap().lines.remove(0);
    assert_eq!(proposed.account.as_str(), "3028");
    assert_eq!(proposed.item_type.as_deref(), Some("01"));
    assert_eq!(
        (proposed.warehouse, proposed.group),
        (Some(usual), Some(group))
    );

    settings.account_from_history = true;
    settings.warehouse_from_history = true;
    ledger.save_efactura_settings(&user(), &settings).unwrap();
    let proposed = ledger.efactura_detail(id).unwrap().lines.remove(0);
    assert_eq!(proposed.account.as_str(), "604");
    // The earlier line has no warehouse, so the configured one stays.
    assert_eq!(proposed.warehouse, Some(usual));
}
