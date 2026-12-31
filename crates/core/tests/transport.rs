//! RO e-Transport: notifications from documents, their checks and files.
#![allow(clippy::unwrap_used)]

mod common;

use chrono::NaiveDate;
use common::fiscal::{company, document, keep, partner, rated, signed_books};
use common::{day, user};
use libreconta_core::catalog::{Item, Warehouse};
use libreconta_core::declaration::{Fields, XmlFile};
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::partner::PartnerKind;
use libreconta_core::spv::{
    Message, NotConnected, PartnerData, SpvClient, TransportMessage, TransportReceipt,
    TransportState, Upload, UploadState,
};
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{NewStockLine, StockHeader};
use libreconta_core::transport::{
    Transport, TransportLine, VehicleChange, operation_rules, transport_points,
};
use libreconta_core::{Error, Result};

fn fields(pairs: &[(&str, &str)]) -> Fields {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// Saves the draft with what the document could not know, and the NC codes.
fn complete(ledger: &mut Ledger, draft: &Transport, more: &[(&str, &str)]) {
    let mut all = draft.fields.clone();
    all.extend(fields(&[
        ("date", "2026-03-11"),
        ("vehicle", "CJ01ABC"),
        ("carrier_country", "RO"),
        ("carrier_code", "1235"),
        ("carrier_name", "TRANSPORTATOR \"RAPID\" & CO"),
    ]));
    all.extend(fields(more));
    let lines: Vec<TransportLine> = draft
        .lines
        .iter()
        .map(|l| TransportLine {
            nc_code: "07019090".into(),
            ..l.clone()
        })
        .collect();
    ledger
        .save_transport(&user(), Some(draft.id), &all, &lines)
        .unwrap();
}

fn goods(value: &str) -> NewLine {
    NewLine {
        name: "Cartofi".into(),
        unit: "KG".into(),
        ..rated(value, "371", "11")
    }
}

#[test]
fn national_acquisition_and_export_notifications() {
    let mut ledger = signed_books();
    let customer = partner(&mut ledger, PartnerKind::Customer, "CLIENT", "RO1243", "RO");
    let german = partner(
        &mut ledger,
        PartnerKind::Supplier,
        "LIEFERANT GMBH",
        "DE136695976",
        "DE",
    );
    let swiss = partner(
        &mut ledger,
        PartnerKind::Customer,
        "KUNDE AG",
        "CH123",
        "CH",
    );

    let sale = document(
        &mut ledger,
        Direction::Out,
        "",
        "1",
        customer,
        "2026-03-10",
        // A service of the invoice does not travel.
        &[goods("100"), rated("10", "704", "21")],
    );
    let draft = ledger
        .transport_from_document(&user(), &company(), sale)
        .unwrap();
    assert_eq!(draft.fields["operation"], "31");
    assert_eq!(
        (draft.lines[0].gross.to_string(), draft.lines.len()),
        ("1.00".into(), 1)
    );
    let error = ledger
        .transport_xml(&user(), &company(), draft.id, day("2026-03-10"))
        .unwrap_err()
        .to_string();
    // The transport starts on the day of the document until changed, as in the reference program.
    assert_eq!(draft.fields["date"], "2026-03-10");
    assert!(!error.contains("data transportului"), "{error}");
    for part in ["înmatriculare", "codul NC"] {
        assert!(error.contains(part), "{part}: {error}");
    }
    // Both ends come from the books: the head office and the customer's address.
    assert!(!error.contains("Locul de"), "{error}");
    let start = [
        ("start_county", "Cluj"),
        ("start_city", "Cluj-Napoca"),
        ("start_street", "Str. Memorandumului"),
    ];
    complete(&mut ledger, &draft, &start);
    let file = ledger
        .transport_xml(&user(), &company(), draft.id, day("2026-03-10"))
        .unwrap();
    keep("etr-national", &file);
    assert!(file.xml.contains("<notificare codTipOperatiune=\"30\">"));
    assert!(file.xml.contains("codJudet=\"12\""));
    assert!(file.xml.contains("&quot;RAPID&quot; &amp; CO"));
    assert_eq!(ledger.transport(draft.id).unwrap().state, "generated");

    // The confirmation needs the UIT of the upload.
    assert!(
        ledger
            .transport_confirmation(&user(), &company(), draft.id, "10", "")
            .is_err()
    );
    for wrong in ["bad", "3V0P0L0P0T3JUW47"] {
        assert!(ledger.set_transport_uit(&user(), draft.id, wrong).is_err());
    }
    // An example of the Schematron of RO e-Transport.
    ledger
        .set_transport_uit(&user(), draft.id, "3V0P0L0P0T3JUW46")
        .unwrap();
    let kept = ledger.transport(draft.id).unwrap();
    assert!(
        ledger
            .save_transport(&user(), Some(draft.id), &kept.fields, &kept.lines)
            .is_err()
    );
    let confirmation = ledger
        .transport_confirmation(&user(), &company(), draft.id, "20", "lipsă 1 KG")
        .unwrap();
    keep("etr-confirmation", &confirmation);

    let bought = document(
        &mut ledger,
        Direction::In,
        "T",
        "EU1",
        german,
        "2026-03-10",
        &[goods("500")],
    );
    let draft = ledger
        .transport_from_document(&user(), &company(), bought)
        .unwrap();
    assert_eq!(draft.fields["operation"], "10");
    assert_eq!(draft.fields["date"], "2026-03-10");
    let point = transport_points("ptf")[0].0;
    complete(
        &mut ledger,
        &draft,
        &[
            ("start_point", point),
            ("end_county", "B"),
            ("end_city", "București"),
            ("end_street", "Bd. Unirii"),
        ],
    );
    let file = ledger
        .transport_xml(&user(), &company(), draft.id, day("2026-03-10"))
        .unwrap();
    keep("etr-acquisition", &file);
    assert!(file.xml.contains("<locStartTraseuRutier codPtf=\"1\"/>"));

    let exported = document(
        &mut ledger,
        Direction::Out,
        "",
        "2",
        swiss,
        "2026-03-10",
        &[NewLine {
            rate: Some("0".parse().unwrap()),
            ..goods("900")
        }],
    );
    let draft = ledger
        .transport_from_document(&user(), &company(), exported)
        .unwrap();
    assert_eq!(draft.lines[0].purpose, "9999");
    let office = transport_points("bvi")[0].0;
    complete(
        &mut ledger,
        &draft,
        &[
            ("start_county", "CJ"),
            ("start_city", "Dej"),
            ("start_street", "Str. A"),
            ("end_customs", office),
        ],
    );
    let file = ledger
        .transport_xml(&user(), &company(), draft.id, day("2026-03-10"))
        .unwrap();
    keep("etr-export", &file);
    assert_eq!(ledger.transports().unwrap().len(), 3);
    ledger.delete_transport(&user(), draft.id).unwrap();
    assert_eq!(
        (transport_points("ptf").len(), transport_points("bvi").len()),
        (38, 90)
    );
}

#[test]
fn a_transfer_becomes_a_national_notification_of_own_goods() {
    let mut ledger = signed_books();
    let warehouse = |ledger: &mut Ledger, name: &str| {
        let new = Warehouse {
            name: name.into(),
            ..Warehouse::default()
        };
        ledger.save_warehouse(&user(), None, &new).unwrap().id
    };
    let (from, to) = (
        warehouse(&mut ledger, "DEPOZIT"),
        warehouse(&mut ledger, "MAGAZIN"),
    );
    let item = Item {
        name: "Piesa".into(),
        unit: "buc".into(),
        item_type: "15".into(),
        weight: "1.500".parse().unwrap(),
        nc_code: "87089997".into(),
        ..Item::default()
    };
    let item = ledger.save_item(&user(), None, &item).unwrap().id;
    let header = StockHeader {
        kind: StockKind::Transfer,
        number: String::new(),
        date: day("2026-03-10"),
        warehouse: Some(from),
        target: Some(to),
        item: None,
        quantity: Default::default(),
        price: Default::default(),
        notes: String::new(),
    };
    let moved = ledger
        .save_stock_document(&user(), None, &header)
        .unwrap()
        .id;
    let line = NewStockLine {
        item,
        quantity: "4".parse().unwrap(),
        ..NewStockLine::default()
    };
    ledger.save_stock_line(&user(), moved, None, &line).unwrap();

    let draft = ledger
        .transport_from_transfer(&user(), &company(), moved)
        .unwrap();
    assert_eq!(draft.fields["operation"], "32");
    assert_eq!(draft.fields["partner_code"], "98765438");
    assert_eq!(draft.lines[0].purpose, "704");
    // The line type comes with the article.
    assert_eq!(draft.lines[0].item_type, "15");
    assert_eq!(draft.lines[0].gross.to_string(), "6.00");
    let mut all = draft.fields.clone();
    all.extend(fields(&[
        ("date", "2026-03-11"),
        ("vehicle", "CJ01ABC"),
        ("carrier_country", "RO"),
        ("carrier_code", "1235"),
        ("carrier_name", "TRANSPORTATOR"),
        ("start_county", "CJ"),
        ("start_city", "Cluj-Napoca"),
        ("start_street", "Str. A"),
        ("end_county", "CJ"),
        ("end_city", "Turda"),
        ("end_street", "Str. B"),
    ]));
    // The cost of the transfer is not computed yet, and a load is not declared without a value.
    let priced: Vec<TransportLine> = draft
        .lines
        .iter()
        .map(|l| TransportLine {
            value: "40".parse().unwrap(),
            ..l.clone()
        })
        .collect();
    ledger
        .save_transport(&user(), Some(draft.id), &all, &priced)
        .unwrap();
    let file = ledger
        .transport_xml(&user(), &company(), draft.id, day("2026-03-10"))
        .unwrap();
    keep("etr-transfer", &file);
    assert!(file.xml.contains("codScopOperatiune=\"704\""));
    // The UIT goes to the note of the transfer, the paper that travels with the goods.
    ledger
        .set_transport_uit(&user(), draft.id, "3V0P0L0P0T3JUW46")
        .unwrap();
    let (note, _) = ledger.stock_document(moved).unwrap();
    assert_eq!(note.header.notes, "UIT: 3V0P0L0P0T3JUW46");
}

/// An example of the Schematron of RO e-Transport, and another with the same check.
const UIT: &str = "3V0P0L0P0T3JUW46";

/// Answers as e-Transport does: an upload gives an index and a UIT code, and each state
/// question takes the next queued answer.
#[derive(Default)]
struct Service {
    sent: Vec<String>,
    answers: Vec<TransportState>,
    silent: bool,
}

impl SpvClient for Service {
    fn upload(&mut self, _: &str, _: &str, _: Upload) -> Result<String> {
        NotConnected.upload("", "", Upload::default())
    }
    fn state(&mut self, _: &str) -> Result<UploadState> {
        NotConnected.state("")
    }
    fn messages(&mut self, _: &str, _: u32) -> Result<Vec<Message>> {
        NotConnected.messages("", 1)
    }
    fn download(&mut self, _: &str) -> Result<Vec<u8>> {
        NotConnected.download("")
    }
    fn validate(&mut self, _: &str, _: bool) -> Result<Vec<String>> {
        NotConnected.validate("", false)
    }
    fn pdf(&mut self, _: &str, _: bool) -> Result<Vec<u8>> {
        NotConnected.pdf("", false)
    }
    fn transport_upload(&mut self, cui: &str, xml: &str) -> Result<TransportReceipt> {
        assert_eq!(cui, "98765438");
        if self.silent {
            self.silent = false;
            return Err(Error::Unanswered("timp depășit".into()));
        }
        self.sent.push(xml.to_owned());
        Ok(TransportReceipt {
            upload_id: self.sent.len().to_string(),
            uit: UIT.to_owned(),
        })
    }
    fn transport_state(&mut self, _: &str) -> Result<TransportState> {
        Ok(self.answers.remove(0))
    }
    fn transport_messages(&mut self, _: &str, _: u32) -> Result<Vec<TransportMessage>> {
        Ok(Vec::new())
    }
    fn lookup(&mut self, _: &str, _: NaiveDate) -> Result<Option<PartnerData>> {
        Ok(None)
    }
}

/// A complete national notification made from a sale.
fn ready(ledger: &mut Ledger) -> (i64, i64) {
    let customer = partner(ledger, PartnerKind::Customer, "CLIENT", "RO1243", "RO");
    let sale = document(
        ledger,
        Direction::Out,
        "",
        "7",
        customer,
        "2026-03-10",
        &[goods("100")],
    );
    let draft = ledger
        .transport_from_document(&user(), &company(), sale)
        .unwrap();
    // The head office is the start of a delivery.
    assert_eq!(draft.fields["start_county"], "Cluj");
    assert_eq!(draft.fields["start_street"], "Str. Memorandumului nr. 1");
    complete(ledger, &draft, &[]);
    (draft.id, sale)
}

#[test]
fn a_notification_goes_through_spv_in_four_steps() {
    let mut ledger = signed_books();
    let (id, sale) = ready(&mut ledger);
    let mut service = Service::default();
    let company = company();
    let notes = |ledger: &Ledger| ledger.document(sale).unwrap().header.notes;
    assert!(
        ledger
            .transport_send(&user(), &company, id, day("2026-03-10"), &mut NotConnected)
            .is_err()
    );

    // No answer: a second try is a question.
    service.silent = true;
    let lost = ledger.transport_send(&user(), &company, id, day("2026-03-10"), &mut service);
    assert!(matches!(lost, Err(Error::Unanswered(_))));
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let again = ledger.transport_send(&careful, &company, id, day("2026-03-10"), &mut service);
    assert!(matches!(again, Err(Error::Confirm(_))));

    // 1/4: the code comes with the upload and goes to the invoice.
    assert_eq!(
        ledger
            .transport_send(&user(), &company, id, day("2026-03-10"), &mut service)
            .unwrap(),
        UIT
    );
    let sent = ledger.transport(id).unwrap();
    assert_eq!(
        (sent.state.as_str(), sent.pending.as_str()),
        ("sent", "notice")
    );
    assert_eq!(notes(&ledger), format!("UIT: {UIT}"));
    assert!(
        ledger
            .save_transport(&user(), Some(id), &sent.fields, &sent.lines)
            .is_err()
    );
    assert!(
        ledger
            .transport_send(&user(), &company, id, day("2026-03-10"), &mut service)
            .is_err()
    );

    // 2/4
    service.answers = vec![TransportState::Processing, TransportState::Accepted];
    let waiting = ledger.transport_check(&user(), id, &mut service).unwrap();
    assert_eq!(waiting.state, "sent");
    let accepted = ledger.transport_check(&user(), id, &mut service).unwrap();
    assert_eq!(
        (accepted.state.as_str(), accepted.pending.as_str()),
        ("accepted", "")
    );

    // A change of vehicle on the road.
    let change = VehicleChange {
        vehicle: "B99XYZ".into(),
        changed: "2026-03-11T14:30".into(),
        notes: "defecțiune".into(),
        ..VehicleChange::default()
    };
    ledger
        .transport_send_vehicle(&user(), &company, id, &change, &mut service)
        .unwrap();
    let xml = service.sent.last().unwrap();
    assert!(
        xml.contains("<modifVehicul uit=\"3V0P0L0P0T3JUW46\" nrVehicul=\"B99XYZ\""),
        "{xml}"
    );
    assert!(xml.contains("dataModificare=\"2026-03-11T14:30:00\""));
    service.answers = vec![TransportState::Accepted];
    let changed = ledger.transport_check(&user(), id, &mut service).unwrap();
    assert_eq!(changed.fields["vehicle"], "B99XYZ");

    // 3/4 and 4/4
    ledger
        .transport_send_confirmation(&user(), &company, id, "20", "1 KG lipsă", &mut service)
        .unwrap();
    assert_eq!(ledger.transport(id).unwrap().state, "confirmation");
    service.answers = vec![TransportState::Accepted];
    let done = ledger.transport_check(&user(), id, &mut service).unwrap();
    assert_eq!(done.state, "confirmed");
    assert!(ledger.delete_transport(&user(), id).is_err());
}

#[test]
fn refusals_corrections_and_deletion() {
    let mut ledger = signed_books();
    let (id, sale) = ready(&mut ledger);
    let mut service = Service::default();
    let company = company();
    ledger
        .transport_send(&user(), &company, id, day("2026-03-10"), &mut service)
        .unwrap();
    service.answers = vec![TransportState::Rejected(vec!["Cod tarifar greșit".into()])];
    let refused = ledger.transport_check(&user(), id, &mut service).unwrap();
    // The code of a refused notification is dropped, also from the invoice.
    assert_eq!(
        (
            refused.state.as_str(),
            refused.uit.as_str(),
            refused.message.as_str()
        ),
        ("rejected", "", "Cod tarifar greșit")
    );
    assert_eq!(ledger.document(sale).unwrap().header.notes, "");
    ledger
        .save_transport(&user(), Some(id), &refused.fields, &refused.lines)
        .unwrap();
    ledger
        .transport_send(&user(), &company, id, day("2026-03-10"), &mut service)
        .unwrap();
    service.answers = vec![TransportState::Accepted];
    ledger.transport_check(&user(), id, &mut service).unwrap();

    // A correction of an accepted notification names its code.
    ledger.correct_transport(&user(), id).unwrap();
    ledger
        .transport_send(&user(), &company, id, day("2026-03-10"), &mut service)
        .unwrap();
    let xml = service.sent.last().unwrap();
    assert!(
        xml.contains("<corectie uit=\"3V0P0L0P0T3JUW46\"/>"),
        "{xml}"
    );
    keep(
        "etr-correction",
        &XmlFile {
            name: String::new(),
            xml: xml.clone(),
        },
    );
    service.answers = vec![TransportState::Rejected(vec!["refuz".into()])];
    let kept = ledger.transport_check(&user(), id, &mut service).unwrap();
    assert_eq!((kept.state.as_str(), kept.uit.as_str()), ("rejected", UIT));

    ledger
        .transport_send_deletion(&user(), &company, id, &mut service)
        .unwrap();
    service.answers = vec![TransportState::Accepted];
    let gone = ledger.transport_check(&user(), id, &mut service).unwrap();
    assert_eq!((gone.state.as_str(), gone.uit.as_str()), ("deleted", ""));
    assert_eq!(ledger.document(sale).unwrap().header.notes, "");
    ledger.delete_transport(&user(), id).unwrap();
}

#[test]
fn files_made_by_hand_for_vehicle_deletion_and_the_further_fields() {
    let mut ledger = signed_books();
    let german = partner(
        &mut ledger,
        PartnerKind::Supplier,
        "LIEFERANT GMBH",
        "DE136695976",
        "DE",
    );
    let bought = document(
        &mut ledger,
        Direction::In,
        "T",
        "EU9",
        german,
        "2026-03-10",
        &[goods("500")],
    );
    let company = company();
    let draft = ledger
        .transport_from_document(&user(), &company, bought)
        .unwrap();
    // The head office is the end of the road of a purchase.
    assert_eq!(draft.fields["end_city"], "Cluj-Napoca");
    complete(
        &mut ledger,
        &draft,
        &[
            ("start_point", "1"),
            ("end_block", "B1"),
            ("end_stair", "A"),
            ("end_floor", "2"),
            ("end_flat", "14"),
            ("end_postal", "400001"),
            ("end_number", "5"),
            ("end_info", "poarta 2"),
            ("post_failure", "da"),
            ("reference", "CMD 77"),
            ("previous_uit", UIT),
            ("previous_notes", "tronsonul anterior"),
            ("document2_type", "10"),
            ("document2_number", "CMR 4"),
            ("document2_date", "2026-03-10"),
        ],
    );
    let file = ledger
        .transport_xml(&user(), &company, draft.id, day("2026-03-10"))
        .unwrap();
    keep("etr-fields", &file);
    for part in [
        "declPostAvarie=\"D\"",
        "bloc=\"B1\" scara=\"A\" etaj=\"2\" apartament=\"14\"",
        "codPostal=\"400001\"",
        "<notificareAnterioara uit=\"3V0P0L0P0T3JUW46\" observatii=\"tronsonul anterior\"/>",
        "<documenteTransport tipDocument=\"10\" numarDocument=\"CMR 4\"",
    ] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
    ledger.set_transport_uit(&user(), draft.id, UIT).unwrap();
    let change = VehicleChange {
        vehicle: "B99XYZ".into(),
        trailer_1: "B88REM".into(),
        changed: "2026-03-11T14:30:05".into(),
        ..VehicleChange::default()
    };
    let bad = VehicleChange {
        vehicle: "b-99".into(),
        ..change.clone()
    };
    assert!(
        ledger
            .transport_vehicle(&user(), &company, draft.id, &bad)
            .is_err()
    );
    let file = ledger
        .transport_vehicle(&user(), &company, draft.id, &change)
        .unwrap();
    keep("etr-vehicle", &file);
    assert!(file.xml.contains("nrRemorca1=\"B88REM\""));
    let file = ledger
        .transport_deletion(&user(), &company, draft.id)
        .unwrap();
    keep("etr-deletion", &file);
    assert!(file.xml.contains("<stergere uit=\"3V0P0L0P0T3JUW46\"/>"));
    let gone = ledger.transport(draft.id).unwrap();
    assert_eq!((gone.state.as_str(), gone.uit.as_str()), ("deleted", ""));

    // An earlier notification belongs only to some operations (BR-025).
    let (id, _) = ready(&mut ledger);
    let mut record = ledger.transport(id).unwrap();
    record.fields.insert("previous_uit".into(), UIT.into());
    ledger
        .save_transport(&user(), Some(id), &record.fields, &record.lines)
        .unwrap();
    let refused = ledger
        .transport_xml(&user(), &company, id, day("2026-03-10"))
        .unwrap_err();
    assert!(refused.to_string().contains("anterioară"), "{refused}");
    assert_eq!(operation_rules().len(), 19);
}

#[test]
fn a_notification_is_sent_again_after_its_code_was_deleted() {
    let mut ledger = signed_books();
    let (id, sale) = ready(&mut ledger);
    let mut service = Service::default();
    let company = company();
    ledger
        .transport_send(&user(), &company, id, day("2026-03-10"), &mut service)
        .unwrap();
    service.answers = vec![TransportState::Accepted];
    ledger.transport_check(&user(), id, &mut service).unwrap();
    ledger
        .transport_send_deletion(&user(), &company, id, &mut service)
        .unwrap();
    service.answers = vec![TransportState::Accepted];
    let gone = ledger.transport_check(&user(), id, &mut service).unwrap();
    assert_eq!((gone.state.as_str(), gone.uit.as_str()), ("deleted", ""));

    // The data can be corrected, and it goes as a new notification.
    ledger
        .save_transport(&user(), Some(id), &gone.fields, &gone.lines)
        .unwrap();
    ledger
        .transport_send(&user(), &company, id, day("2026-03-10"), &mut service)
        .unwrap();
    let again = ledger.transport(id).unwrap();
    assert_eq!(
        (
            again.state.as_str(),
            again.pending.as_str(),
            again.uit.as_str()
        ),
        ("sent", "notice", UIT)
    );
    assert!(!service.sent.last().unwrap().contains("<corectie"));
    assert_eq!(
        ledger.document(sale).unwrap().header.notes,
        format!("UIT: {UIT}")
    );
}

/// What the reference program asks or refuses before it makes the file.
#[test]
fn the_start_date_and_a_small_load_are_checked() {
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let mut ledger = signed_books();
    let (id, _) = ready(&mut ledger);
    let make = |ledger: &mut Ledger, actor: &Actor, today: &str| {
        ledger.transport_xml(actor, &company(), id, day(today))
    };
    // Started on 11.03.2026: the day after, only a declaration after a failure is made.
    let refused = make(&mut ledger, &user(), "2026-03-12").unwrap_err();
    assert!(
        refused.to_string().contains("anterioară datei curente"),
        "{refused}"
    );
    assert_eq!(ledger.transport(id).unwrap().state, "draft");
    let asked = |result: libreconta_core::Result<_>| match result {
        Err(Error::Confirm(question)) => question.to_string(),
        other => panic!("{other:?}"),
    };
    assert!(asked(make(&mut ledger, &careful, "2026-03-10")).contains("500 kg"));
    assert!(asked(make(&mut ledger, &careful, "2026-03-07")).contains("3 zile"));

    // Over one of the limits nothing is asked.
    let Transport {
        mut fields, lines, ..
    } = ledger.transport(id).unwrap();
    let heavy: Vec<TransportLine> = lines
        .iter()
        .map(|l| TransportLine {
            gross: "500".parse().unwrap(),
            ..l.clone()
        })
        .collect();
    ledger
        .save_transport(&user(), Some(id), &fields, &heavy)
        .unwrap();
    make(&mut ledger, &careful, "2026-03-10").unwrap();
    fields.insert("post_failure".into(), "da".into());
    ledger
        .save_transport(&user(), Some(id), &fields, &heavy)
        .unwrap();
    make(&mut ledger, &careful, "2026-03-20").unwrap();

    let free: Vec<TransportLine> = heavy
        .iter()
        .map(|l| TransportLine {
            value: Default::default(),
            ..l.clone()
        })
        .collect();
    ledger
        .save_transport(&user(), Some(id), &fields, &free)
        .unwrap();
    let refused = make(&mut ledger, &user(), "2026-03-10").unwrap_err();
    assert!(refused.to_string().contains("valoarea"), "{refused}");
}

/// The types of the reference program that ANAF does not know go as the operation they are, with the other end
/// of the road; so do the papers.
#[test]
fn the_types_and_papers_of_the_reference_are_declared_with_the_codes_of_anaf() {
    let mut ledger = signed_books();
    let (id, _) = ready(&mut ledger);
    let base = ledger.transport(id).unwrap();
    let german = [
        ("partner_country", "DE"),
        ("partner_code", "DE136695976"),
        ("partner_name", "LIEFERANT GMBH"),
    ];
    let swiss = [
        ("partner_country", "CH"),
        ("partner_code", "CH123"),
        ("partner_name", "KUNDE AG"),
    ];
    let address = |side: &str| {
        [
            (format!("{side}_county"), "CJ".to_owned()),
            (format!("{side}_city"), "Cluj-Napoca".to_owned()),
            (format!("{side}_street"), "Str. A".to_owned()),
        ]
    };
    for (chosen, code, purpose, partner, start, end) in [
        ("11", "10", "101", &german, "locatie", "locatie"),
        ("13", "12", "9999", &german, "locatie", "locatie"),
        ("21", "20", "101", &german, "locatie", "locatie"),
        ("23", "22", "9999", &german, "locatie", "locatie"),
        ("41", "40", "9999", &swiss, "codPtf", "locatie"),
        ("51", "50", "9999", &swiss, "locatie", "codPtf"),
    ] {
        let mut all = base.fields.clone();
        all.insert("operation".into(), chosen.into());
        all.extend(
            partner
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        );
        all.extend(address("start"));
        all.extend(address("end"));
        for side in ["start", "end"] {
            all.insert(format!("{side}_point"), "1".into());
        }
        all.insert("document_type".into(), "90".into());
        all.insert("document_notes".into(), "020-1234".into());
        let lines: Vec<TransportLine> = base
            .lines
            .iter()
            .map(|l| TransportLine {
                purpose: purpose.into(),
                ..l.clone()
            })
            .collect();
        ledger
            .save_transport(&user(), Some(id), &all, &lines)
            .unwrap();
        let file = ledger
            .transport_xml(&user(), &company(), id, day("2026-03-10"))
            .unwrap();
        keep(&format!("etr-type-{chosen}"), &file);
        assert!(
            file.xml.contains(&format!("codTipOperatiune=\"{code}\"")),
            "{chosen}: {}",
            file.xml
        );
        let part = |from: &str, to: &str| {
            let at = file.xml.find(from).unwrap();
            file.xml[at..][..file.xml[at..].find(to).unwrap()].to_owned()
        };
        assert!(part("<locStart", "<locFinal").contains(start), "{chosen}");
        assert!(part("<locFinal", "<documente").contains(end), "{chosen}");
        assert!(file.xml.contains("tipDocument=\"9999\""));
        assert!(file.xml.contains("observatii=\"AWB 020-1234\""));
    }
}
