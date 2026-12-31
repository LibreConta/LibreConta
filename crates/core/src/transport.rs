//! RO e-Transport: notifications typed by hand or made from a document, and their XML
//! (schema_ETR_v2_20230126, rules of eTransport-validation v2.0.2 of mfinante.gov.ro).
//!
//! The files are uploaded by hand, or sent to SPV when the connection of the company is
//! on. A notification goes: `draft`, `generated`, `sent` (1/4), `accepted` (2/4),
//! `confirmation` (3/4), `confirmed` (4/4). A refused one is `rejected` and can be changed.

use chrono::{Days, NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::company::{Company, has_valid_control_digit};
use crate::decimal::Decimal;
use crate::declaration::{Fields, XmlFile, refuse_if};
use crate::document::Direction;
use crate::efactura::unit_code;
use crate::fiscal::{county, digits};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::partner::PartnerKind;
use crate::spv::{SpvClient, TransportState, UNSURE};
use crate::stock::StockKind;
use crate::vat::Place;
use crate::xml::Writer;
use crate::{Error, Result};

const POINTS: &str = include_str!("../data/etransport.tsv");

/// Quantities and weights of e-Transport have two decimals.
pub type Weight = Decimal<2>;

/// The types of the reference program. ANAF knows eleven of them; the others are the same operation with
/// another end of the road or another partner, see `declared`.
pub const OPERATIONS: [(&str, &str); 19] = [
    ("10", "Achiziție intracomunitară (AIC)"),
    (
        "11",
        "Achiziție intracomunitară (AIC) - transport intermodal",
    ),
    ("12", "Operațiuni în sistem lohn (UE) - intrare (LHI)"),
    (
        "13",
        "Operațiuni în sistem lohn (UE) - intrare (LHI) - adresă",
    ),
    ("14", "Stocuri la dispoziția clientului - intrare (SCI)"),
    ("20", "Livrare intracomunitară (LIC)"),
    ("21", "Livrare intracomunitară (LIC) - transport intermodal"),
    ("22", "Operațiuni în sistem lohn (UE) - ieșire (LHE)"),
    (
        "23",
        "Operațiuni în sistem lohn (UE) - ieșire (LHE) - adresă",
    ),
    ("24", "Stocuri la dispoziția clientului - ieșire (SCE)"),
    ("30", "Transport pe teritoriul național - achiziție (TTN)"),
    ("31", "Transport pe teritoriul național - livrare (TTN)"),
    (
        "32",
        "Transport pe teritoriul național - transfer intern (TTN)",
    ),
    ("40", "Import (IMP)"),
    ("41", "Import (IMP) - punct de trecere a frontierei"),
    ("50", "Export (EXP)"),
    ("51", "Export (EXP) - punct de trecere a frontierei"),
    (
        "60",
        "Tranzacție intracomunitară - intrare pentru depozitare (DIN)",
    ),
    (
        "70",
        "Tranzacție intracomunitară - ieșire după depozitare (DIE)",
    ),
];

/// The code of ANAF (`codTipOperatiune`) for a type of the list.
fn declared(operation: &str) -> &str {
    match operation {
        "11" => "10",
        "13" => "12",
        "21" => "20",
        "23" => "22",
        "31" | "32" => "30",
        "41" => "40",
        "51" => "50",
        other => other,
    }
}

pub const PURPOSES: [(&str, &str); 16] = [
    ("101", "Comercializare"),
    ("201", "Producție"),
    ("301", "Gratuități"),
    ("401", "Echipament comercial"),
    ("501", "Mijloace fixe"),
    ("601", "Consum propriu"),
    ("703", "Livrare cu instalare"),
    ("704", "Transfer între gestiuni"),
    ("705", "Bunuri puse la dispoziția clientului"),
    ("801", "Leasing"),
    ("802", "Bunuri în garanție"),
    ("901", "Operațiuni scutite"),
    ("1001", "Investiție în curs"),
    ("1101", "Donații, ajutoare"),
    ("9901", "Altele"),
    ("9999", "Același cu operațiunea"),
];

/// The papers of the reference program. ANAF has no code for the two in the middle: they go as `9999` with
/// their name in the notes.
pub const DOCUMENT_TYPES: [(&str, &str); 6] = [
    ("10", "CMR"),
    ("20", "Factură"),
    ("30", "Aviz de însoțire"),
    ("90", "AWB"),
    ("91", "File din carnete de comercializare"),
    ("9999", "Altele"),
];

/// ANAF's code of a paper and its notes.
fn declared_paper<'a>(kind: &'a str, notes: &str) -> (&'a str, String) {
    match kind {
        "90" | "91" => {
            let name = DOCUMENT_TYPES
                .iter()
                .find(|d| d.0 == kind)
                .map_or("", |d| d.1);
            ("9999", format!("{name} {notes}").trim().to_owned())
        }
        other => (other, notes.to_owned()),
    }
}

/// The header fields of a notification.
pub const FIELDS: [&str; 46] = [
    "operation",
    "post_failure",
    "partner_country",
    "partner_code",
    "partner_name",
    "date",
    "vehicle",
    "trailer_1",
    "trailer_2",
    "carrier_country",
    "carrier_code",
    "carrier_name",
    "reference",
    "start_county",
    "start_city",
    "start_street",
    "start_number",
    "start_block",
    "start_stair",
    "start_floor",
    "start_flat",
    "start_postal",
    "start_info",
    "start_point",
    "start_customs",
    "end_county",
    "end_city",
    "end_street",
    "end_number",
    "end_block",
    "end_stair",
    "end_floor",
    "end_flat",
    "end_postal",
    "end_info",
    "end_point",
    "end_customs",
    "document_type",
    "document_number",
    "document_date",
    "document_notes",
    "document2_type",
    "document2_number",
    "document2_date",
    "previous_uit",
    "previous_notes",
];

/// The parts of an address that the file takes when they are filled.
const ADDRESS_PARTS: [(&str, &str, usize); 7] = [
    ("number", "numar", 20),
    ("block", "bloc", 30),
    ("stair", "scara", 20),
    ("floor", "etaj", 20),
    ("flat", "apartament", 20),
    ("info", "alteInfo", 200),
    ("postal", "codPostal", 20),
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TransportLine {
    pub name: String,
    pub purpose: String,
    pub nc_code: String,
    pub unit: String,
    pub quantity: Weight,
    /// Net weight in kg.
    pub net: Weight,
    pub gross: Weight,
    /// In lei, without VAT.
    pub value: Money,
    pub notes: String,
    /// "Tip": the type of the article, empty when not known.
    pub item_type: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Transport {
    pub id: i64,
    pub state: String,
    pub uit: String,
    pub document: Option<i64>,
    pub stock_doc: Option<i64>,
    /// What went to SPV and waits for its answer, empty when nothing does.
    pub pending: String,
    pub upload_id: String,
    /// The errors of SPV.
    pub message: String,
    pub fields: Fields,
    pub lines: Vec<TransportLine>,
}

/// What one operation takes: how each end of the road is named, the purposes of its
/// goods and whether it can refer to an earlier notification.
#[derive(Debug, Clone, Serialize)]
pub struct OperationRule {
    pub code: &'static str,
    /// `address`, `border` or `customs`.
    pub start: &'static str,
    pub end: &'static str,
    pub purposes: Vec<&'static str>,
    pub previous: bool,
}

/// The purposes that the rules BR-068, BR-069, BR-070 and BR-205 allow.
fn purposes_of(operation: &str) -> &'static [&'static str] {
    match declared(operation) {
        "10" => &[
            "101", "201", "301", "401", "501", "601", "703", "801", "802", "901", "1001", "1101",
            "9901",
        ],
        "20" => &["101", "301", "703", "801", "802", "9901"],
        "30" => &["101", "704", "705", "9901"],
        _ => &["9999"],
    }
}

/// An earlier notification goes only with these (BR-025).
fn takes_previous(operation: &str) -> bool {
    matches!(declared(operation), "10" | "12" | "14" | "20" | "22" | "24")
}

pub fn operation_rules() -> Vec<OperationRule> {
    let name = |end| match end {
        End::Address => "address",
        End::Border => "border",
        End::Customs => "customs",
    };
    OPERATIONS
        .iter()
        .map(|(code, _)| {
            let (start, end) = ends(code);
            OperationRule {
                code,
                start: name(start),
                end: name(end),
                purposes: purposes_of(code).to_vec(),
                previous: takes_previous(code),
            }
        })
        .collect()
}

/// The border points (`ptf`) or customs offices (`bvi`) with their codes.
pub fn transport_points(kind: &str) -> Vec<(&'static str, &'static str)> {
    POINTS
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            (fields.next()? == kind).then_some(())?;
            Some((fields.next()?, fields.next()?))
        })
        .collect()
}

fn is_plate(text: &str) -> bool {
    (2..=20).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// 14 characters of a fixed alphabet, then the last two digits of the sum of their ASCII
/// codes (rules BR-003 and BR-019).
fn is_uit(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 16 {
        return false;
    }
    let (body, check) = bytes.split_at(14);
    let sum: u32 = body.iter().map(|b| u32::from(*b)).sum();
    body.iter()
        .all(|b| b"0123456789ACDEFHJKLMNPQRTUVWXY".contains(b))
        && check == format!("{:02}", sum % 100).as_bytes()
}

fn check_fields(fields: &Fields) -> Result<()> {
    for (field, value) in fields {
        if !FIELDS.contains(&field.as_str()) {
            return Err(Error::Invalid(format!("Câmpul „{field}” nu există")));
        }
        if value.chars().count() > 200 {
            return Err(Error::Invalid(format!("Câmpul „{field}” este prea lung")));
        }
    }
    Ok(())
}

impl Ledger {
    pub fn transports(&self) -> Result<Vec<Transport>> {
        let mut statement = self.conn.prepare("SELECT id FROM transport ORDER BY id")?;
        let ids: Vec<i64> = statement
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        ids.into_iter().map(|id| self.transport(id)).collect()
    }

    pub fn transport(&self, id: i64) -> Result<Transport> {
        let mut transport = self
            .conn
            .query_row(
                "SELECT state, uit, document, stock_doc, pending, upload_id, message
                 FROM transport WHERE id = ?1",
                [id],
                |r| {
                    Ok(Transport {
                        id,
                        state: r.get(0)?,
                        uit: r.get(1)?,
                        document: r.get(2)?,
                        stock_doc: r.get(3)?,
                        pending: r.get(4)?,
                        upload_id: r.get(5)?,
                        message: r.get(6)?,
                        ..Transport::default()
                    })
                },
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Notificarea"))?;
        let mut statement = self
            .conn
            .prepare("SELECT field, value FROM transport_field WHERE transport = ?1")?;
        transport.fields = statement
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut statement = self.conn.prepare(
            "SELECT name, purpose, nc_code, unit, quantity, net, gross, value, notes, item_type
             FROM transport_line WHERE transport = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map([id], |r| {
            Ok(TransportLine {
                name: r.get(0)?,
                purpose: r.get(1)?,
                nc_code: r.get(2)?,
                unit: r.get(3)?,
                quantity: r.get(4)?,
                net: r.get(5)?,
                gross: r.get(6)?,
                value: r.get(7)?,
                notes: r.get(8)?,
                item_type: r.get(9)?,
            })
        })?;
        transport.lines = rows.collect::<rusqlite::Result<_>>()?;
        Ok(transport)
    }

    fn put_transport(
        &self,
        actor: &Actor,
        id: Option<i64>,
        document: Option<i64>,
        fields: &Fields,
        lines: &[TransportLine],
    ) -> Result<i64> {
        check_fields(fields)?;
        if lines.len() > 500 {
            return Err(Error::TooLarge);
        }
        for line in lines {
            let negative = [line.quantity, line.net, line.gross]
                .iter()
                .any(|w| w.is_negative())
                || line.value.is_negative();
            if negative {
                return Err(Error::Refused(
                    "Cantitatea, greutatea și valoarea nu sunt negative",
                ));
            }
        }
        let tx = self.write()?;
        let id = match id {
            Some(id) => {
                let old = self.transport(id)?;
                if !editable(&old) {
                    return Err(Error::Refused(
                        "Notificarea transmisă nu se mai modifică. Pentru una cu cod UIT \
                         folosiți „Corectez”",
                    ));
                }
                tx.execute("UPDATE transport SET state = 'draft' WHERE id = ?1", [id])?;
                id
            }
            None => {
                tx.execute(
                    "INSERT INTO transport (state, uit, document) VALUES ('draft', '', ?1)",
                    [document],
                )?;
                tx.last_insert_rowid()
            }
        };
        tx.execute("DELETE FROM transport_field WHERE transport = ?1", [id])?;
        tx.execute("DELETE FROM transport_line WHERE transport = ?1", [id])?;
        for (field, value) in fields {
            if !value.trim().is_empty() {
                tx.execute(
                    "INSERT INTO transport_field VALUES (?1, ?2, ?3)",
                    params![id, field, value.trim()],
                )?;
            }
        }
        for line in lines {
            tx.execute(
                "INSERT INTO transport_line
                     (transport, name, purpose, nc_code, unit, quantity, net, gross, value, notes,
                      item_type)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    id,
                    line.name.trim(),
                    line.purpose,
                    line.nc_code.trim(),
                    line.unit.trim(),
                    line.quantity,
                    line.net,
                    line.gross,
                    line.value,
                    line.notes.trim(),
                    line.item_type
                ],
            )?;
        }
        log(&tx, actor, "notificare e-Transport", &id.to_string())?;
        tx.commit()?;
        Ok(id)
    }

    /// Adds a notification when `id` is empty, or else changes that one.
    pub fn save_transport(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        fields: &Fields,
        lines: &[TransportLine],
    ) -> Result<Transport> {
        let id = self.put_transport(actor, id, None, fields, lines)?;
        self.transport(id)
    }

    /// The weight of a quantity of an item, or one kilogram when the item has none.
    fn weight_of(&self, item: Option<i64>, quantity: i64) -> Result<(Weight, String)> {
        let article = match item {
            Some(id) => self.items()?.into_iter().find(|i| i.id == id),
            None => None,
        };
        let weight = article.as_ref().map_or(0, |a| a.weight.units());
        // Weights and quantities have three decimals, the file two.
        let total = i128::from(weight) * i128::from(quantity.abs()) / 10_000;
        let total = i64::try_from(total).map_err(|_| Error::TooLarge)?;
        let nc = article.map(|a| digits(&a.nc_code)).unwrap_or_default();
        Ok((Weight::from_units(if total == 0 { 100 } else { total }), nc))
    }

    /// A draft from a purchase or a sale. Vehicle and carrier are completed by hand; the
    /// end of the road on the side of the company is its head office.
    pub fn transport_from_document(
        &mut self,
        actor: &Actor,
        company: &Company,
        document: i64,
    ) -> Result<Transport> {
        let source = self.document(document)?;
        let header = &source.header;
        let kind = match header.direction {
            Direction::In => PartnerKind::Supplier,
            Direction::Out => PartnerKind::Customer,
        };
        let partner = self
            .partners(kind)?
            .into_iter()
            .find(|p| p.id == header.partner)
            .ok_or(Error::UnknownRecord("Partenerul"))?;
        let operation = match (header.direction, Place::of(&partner.country)) {
            (Direction::In, Place::Home) => "30",
            (Direction::Out, Place::Home) => "31",
            (Direction::In, Place::Union) => "10",
            (Direction::In, Place::Abroad) => "40",
            (Direction::Out, Place::Union) => "20",
            (Direction::Out, Place::Abroad) => "50",
        };
        let purpose = match operation {
            "10" | "20" | "30" | "31" => "101",
            _ => "9999",
        };
        let country = match partner.country.as_str() {
            "GR" => "EL",
            other => other,
        };
        let code = match digits(&partner.tax_code) {
            code if code.is_empty() => "PF".to_owned(),
            code if country == "RO" => code,
            _ => partner.tax_code.replace(' ', ""),
        };
        let mut fields: Fields = [
            ("operation", operation.to_owned()),
            ("partner_country", country.to_owned()),
            ("partner_code", code),
            ("partner_name", partner.name.clone()),
            (
                "document_type",
                if header.kind == "A" { "30" } else { "20" }.to_owned(),
            ),
            ("document_number", header.number.clone()),
            ("document_date", header.date.to_string()),
            // As the reference program, the transport starts on the day of the document until changed.
            ("date", header.date.to_string()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        // The partner's address is where the goods come from or go to.
        let (side, own) = if header.direction == Direction::Out {
            ("end", "start")
        } else {
            ("start", "end")
        };
        head_office(&mut fields, own, company);
        if partner.country == "RO" {
            for (name, value) in [
                ("county", &partner.county),
                ("city", &partner.city),
                ("street", &partner.address),
            ] {
                fields.insert(format!("{side}_{name}"), value.clone());
            }
        }
        let mut lines = Vec::new();
        for line in self.lines(document)? {
            // Only goods travel: a service of the document is not declared, as in the reference program.
            if crate::vat::goods(&line.account, header.direction) == Some(false) {
                continue;
            }
            if line.quantity.is_negative() {
                return Err(Error::Refused(
                    "Documentele de stornare nu se declară în e-Transport",
                ));
            }
            let (weight, nc_code) = self.weight_of(line.item, line.quantity.units())?;
            lines.push(TransportLine {
                name: line.name.chars().take(200).collect(),
                purpose: purpose.to_owned(),
                nc_code,
                unit: line.unit.clone(),
                quantity: Weight::from_units(line.quantity.units() / 10),
                net: weight,
                gross: weight,
                value: line.value,
                notes: String::new(),
                item_type: line.item_type.unwrap_or_default(),
            });
        }
        let id = self.put_transport(actor, None, Some(document), &fields, &lines)?;
        self.transport(id)
    }

    /// A draft from a transfer between warehouses: a national transport of the company's
    /// own goods.
    pub fn transport_from_transfer(
        &mut self,
        actor: &Actor,
        company: &Company,
        document: i64,
    ) -> Result<Transport> {
        let (source, rows) = self.stock_document(document)?;
        if source.header.kind != StockKind::Transfer {
            return Err(Error::Refused("Documentul nu este un transfer"));
        }
        let mut fields: Fields = [
            ("operation", "32".to_owned()),
            ("partner_country", "RO".to_owned()),
            ("partner_code", digits(&company.tax_code)),
            ("partner_name", company.name.clone()),
            ("document_type", "30".to_owned()),
            ("document_number", source.header.number.clone()),
            ("document_date", source.header.date.to_string()),
            ("date", source.header.date.to_string()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        head_office(&mut fields, "start", company);
        let items = self.items()?;
        let mut lines = Vec::new();
        for line in rows {
            let (weight, nc_code) = self.weight_of(Some(line.item), line.quantity.units())?;
            lines.push(TransportLine {
                name: line.name.chars().take(200).collect(),
                purpose: "704".to_owned(),
                nc_code,
                unit: line.unit.clone(),
                quantity: Weight::from_units(line.quantity.units().abs() / 10),
                net: weight,
                gross: weight,
                value: line.value.abs(),
                notes: String::new(),
                item_type: items
                    .iter()
                    .find(|i| i.id == line.item)
                    .map(|i| i.item_type.clone())
                    .unwrap_or_default(),
            });
        }
        let id = self.put_transport(actor, None, None, &fields, &lines)?;
        self.conn.execute(
            "UPDATE transport SET stock_doc = ?2 WHERE id = ?1",
            [id, document],
        )?;
        self.transport(id)
    }

    /// The notification file. Refused while a rule is broken. With a UIT code it is the
    /// correction of that notification.
    pub fn transport_xml(
        &mut self,
        actor: &Actor,
        company: &Company,
        id: i64,
        today: NaiveDate,
    ) -> Result<XmlFile> {
        let tx = self.write()?;
        let transport = self.transport(id)?;
        if !editable(&transport) {
            return Err(Error::Refused(
                "Fișierul notificării se face doar cât timp ea nu este transmisă",
            ));
        }
        let file = write(company, &transport)?;
        confirm_start(actor, &transport, today)?;
        if matches!(transport.state.as_str(), "draft" | "deleted") {
            tx.execute(
                "UPDATE transport SET state = 'generated' WHERE id = ?1",
                [id],
            )?;
        }
        log(&tx, actor, "fișier e-Transport", &id.to_string())?;
        tx.commit()?;
        Ok(file)
    }

    /// The UIT code goes to the notes of the document or of the transfer, so that the
    /// paper that travels with the goods has it.
    fn note_uit(&self, tx: &Transaction<'_>, transport: &Transport, uit: &str) -> Result<()> {
        for (table, id) in [
            ("document", transport.document),
            ("stock_doc", transport.stock_doc),
        ] {
            let Some(id) = id else {
                continue;
            };
            let notes: String = tx.query_row(
                &format!("SELECT notes FROM {table} WHERE id = ?1"),
                [id],
                |r| r.get(0),
            )?;
            let old = format!("UIT: {}", transport.uit);
            let mut lines: Vec<&str> = notes
                .lines()
                .filter(|l| transport.uit.is_empty() || *l != old)
                .collect();
            let new = format!("UIT: {uit}");
            if !uit.is_empty() && !lines.contains(&new.as_str()) {
                lines.push(&new);
            }
            tx.execute(
                &format!("UPDATE {table} SET notes = ?2 WHERE id = ?1"),
                params![id, lines.join("\n")],
            )?;
        }
        Ok(())
    }

    /// Records the UIT code that SPV gave for the uploaded notification.
    pub fn set_transport_uit(&mut self, actor: &Actor, id: i64, uit: &str) -> Result<()> {
        let tx = self.write()?;
        let transport = self.transport(id)?;
        let uit = uit.trim().to_uppercase();
        if !uit.is_empty() && !is_uit(&uit) {
            return Err(Error::Refused(
                "Codul UIT nu este corect: 14 litere sau cifre și 2 cifre de control",
            ));
        }
        if !transport.pending.is_empty() {
            return Err(Error::Refused("Notificarea așteaptă răspunsul din SPV"));
        }
        let state = if uit.is_empty() { "generated" } else { "sent" };
        tx.execute(
            "UPDATE transport SET uit = ?2, state = ?3 WHERE id = ?1",
            params![id, uit, state],
        )?;
        self.note_uit(&tx, &transport, &uit)?;
        log(&tx, actor, "cod UIT", &uit)?;
        tx.commit()?;
        Ok(())
    }

    /// Opens a sent notification for correction: its next file keeps the UIT code.
    pub fn correct_transport(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let transport = self.transport(id)?;
        if transport.uit.is_empty()
            || !transport.pending.is_empty()
            || !matches!(transport.state.as_str(), "sent" | "accepted")
        {
            return Err(Error::Refused(
                "Se corectează o notificare cu cod UIT, fără răspuns în așteptare",
            ));
        }
        actor.confirm(format!(
            "Corectați notificarea cu codul UIT {}? Datele noi se transmit ca o corecție.",
            transport.uit
        ))?;
        tx.execute("UPDATE transport SET state = 'draft' WHERE id = ?1", [id])?;
        log(&tx, actor, "corectare e-Transport", &transport.uit)?;
        tx.commit()?;
        Ok(())
    }

    fn with_uit(&self, id: i64) -> Result<Transport> {
        let transport = self.transport(id)?;
        if transport.uit.is_empty() {
            return Err(Error::Refused("Notificarea nu are cod UIT"));
        }
        if !transport.pending.is_empty() {
            return Err(Error::Refused("Notificarea așteaptă răspunsul din SPV"));
        }
        Ok(transport)
    }

    /// The confirmation at the end of the transport: `10` confirmed, `20` in part, `30`
    /// refused.
    pub fn transport_confirmation(
        &mut self,
        actor: &Actor,
        company: &Company,
        id: i64,
        kind: &str,
        notes: &str,
    ) -> Result<XmlFile> {
        let tx = self.write()?;
        let transport = self.with_uit(id)?;
        let file = confirmation(company, &transport, kind, notes)?;
        tx.execute(
            "UPDATE transport SET state = 'confirmed' WHERE id = ?1",
            [id],
        )?;
        log(&tx, actor, "confirmare e-Transport", &transport.uit)?;
        tx.commit()?;
        Ok(file)
    }

    /// The file that deletes a notification with its UIT code.
    pub fn transport_deletion(
        &mut self,
        actor: &Actor,
        company: &Company,
        id: i64,
    ) -> Result<XmlFile> {
        let tx = self.write()?;
        let transport = self.with_uit(id)?;
        actor.confirm(format!("Ștergeți codul UIT {}?", transport.uit))?;
        let file = deletion(company, &transport);
        tx.execute(
            "UPDATE transport SET state = 'deleted', uit = '' WHERE id = ?1",
            [id],
        )?;
        self.note_uit(&tx, &transport, "")?;
        log(&tx, actor, "ștergere cod UIT", &transport.uit)?;
        tx.commit()?;
        Ok(file)
    }

    fn keep_vehicle(&self, tx: &Transaction<'_>, id: i64, change: &VehicleChange) -> Result<()> {
        for (field, value) in [
            ("vehicle", &change.vehicle),
            ("trailer_1", &change.trailer_1),
            ("trailer_2", &change.trailer_2),
        ] {
            tx.execute(
                "DELETE FROM transport_field WHERE transport = ?1 AND field = ?2",
                params![id, field],
            )?;
            if !value.is_empty() {
                tx.execute(
                    "INSERT INTO transport_field VALUES (?1, ?2, ?3)",
                    params![id, field, value],
                )?;
            }
        }
        Ok(())
    }

    /// The file of a change of vehicle during the transport.
    pub fn transport_vehicle(
        &mut self,
        actor: &Actor,
        company: &Company,
        id: i64,
        change: &VehicleChange,
    ) -> Result<XmlFile> {
        let tx = self.write()?;
        let transport = self.with_uit(id)?;
        let file = vehicle_change(company, &transport, change)?;
        self.keep_vehicle(&tx, id, change)?;
        log(&tx, actor, "modificare vehicul", &transport.uit)?;
        tx.commit()?;
        Ok(file)
    }

    /// Uploads one file of e-Transport and records that its answer is awaited. ANAF may
    /// have a file that got no answer, so a second try is a question.
    fn upload_transport(
        &mut self,
        actor: &Actor,
        company: &Company,
        transport: &Transport,
        xml: &str,
        client: &mut dyn SpvClient,
    ) -> Result<(String, String)> {
        if transport.message.starts_with(UNSURE) {
            actor.confirm(
                "La ultima transmitere ANAF nu a răspuns. Verificați lista de mesaje \
                 e-Transport. Transmiteți din nou?"
                    .to_owned(),
            )?;
        }
        // Marked before it leaves, as an e-invoice.
        let started = format!("{UNSURE}: a pornit și răspunsul ANAF nu a fost primit");
        self.transport_mark(transport.id, &started)?;
        match client.transport_upload(&digits(&company.tax_code), xml) {
            Ok(receipt) => Ok((receipt.upload_id, receipt.uit)),
            Err(Error::Unanswered(why)) => {
                let message = format!("{UNSURE}: fără un răspuns clar de la ANAF ({why})");
                self.transport_mark(transport.id, &message)?;
                Err(Error::Unanswered(why))
            }
            Err(error) => {
                self.transport_mark(transport.id, &transport.message)?;
                Err(error)
            }
        }
    }

    fn transport_mark(&mut self, id: i64, message: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE transport SET message = ?2 WHERE id = ?1",
            params![id, message],
        )?;
        Ok(())
    }

    fn awaits(
        &mut self,
        actor: &Actor,
        transport: &Transport,
        pending: &str,
        state: &str,
        upload_id: &str,
        uit: &str,
    ) -> Result<()> {
        let tx = self.write()?;
        tx.execute(
            "UPDATE transport SET pending = ?2, state = ?3, upload_id = ?4, uit = ?5,
                 message = '' WHERE id = ?1",
            params![transport.id, pending, state, upload_id, uit],
        )?;
        self.note_uit(&tx, transport, uit)?;
        log(
            &tx,
            actor,
            "transmitere e-Transport",
            &format!("{} {pending} {upload_id}", transport.id),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Step 1: sends the notification, or its correction, and keeps the UIT code.
    pub fn transport_send(
        &mut self,
        actor: &Actor,
        company: &Company,
        id: i64,
        today: NaiveDate,
        client: &mut dyn SpvClient,
    ) -> Result<String> {
        let transport = self.transport(id)?;
        if !editable(&transport) {
            return Err(Error::Refused("Notificarea a fost deja transmisă"));
        }
        let file = write(company, &transport)?;
        confirm_start(actor, &transport, today)?;
        let (upload_id, given) =
            self.upload_transport(actor, company, &transport, &file.xml, client)?;
        let (pending, uit) = if transport.uit.is_empty() {
            ("notice", given)
        } else {
            ("correction", transport.uit.clone())
        };
        self.awaits(actor, &transport, pending, "sent", &upload_id, &uit)?;
        Ok(uit)
    }

    /// Step 3: sends the confirmation at the end of the transport.
    pub fn transport_send_confirmation(
        &mut self,
        actor: &Actor,
        company: &Company,
        id: i64,
        kind: &str,
        notes: &str,
        client: &mut dyn SpvClient,
    ) -> Result<()> {
        let transport = self.with_uit(id)?;
        if transport.state != "accepted" {
            return Err(Error::Refused("Se confirmă o notificare acceptată în SPV"));
        }
        let file = confirmation(company, &transport, kind, notes)?;
        let (upload_id, _) =
            self.upload_transport(actor, company, &transport, &file.xml, client)?;
        let uit = transport.uit.clone();
        self.awaits(
            actor,
            &transport,
            "confirmation",
            "confirmation",
            &upload_id,
            &uit,
        )
    }

    pub fn transport_send_deletion(
        &mut self,
        actor: &Actor,
        company: &Company,
        id: i64,
        client: &mut dyn SpvClient,
    ) -> Result<()> {
        let transport = self.with_uit(id)?;
        actor.confirm(format!("Ștergeți din SPV codul UIT {}?", transport.uit))?;
        let file = deletion(company, &transport);
        let (upload_id, _) =
            self.upload_transport(actor, company, &transport, &file.xml, client)?;
        let (state, uit) = (transport.state.clone(), transport.uit.clone());
        self.awaits(actor, &transport, "deletion", &state, &upload_id, &uit)
    }

    pub fn transport_send_vehicle(
        &mut self,
        actor: &Actor,
        company: &Company,
        id: i64,
        change: &VehicleChange,
        client: &mut dyn SpvClient,
    ) -> Result<()> {
        let transport = self.with_uit(id)?;
        let file = vehicle_change(company, &transport, change)?;
        let (upload_id, _) =
            self.upload_transport(actor, company, &transport, &file.xml, client)?;
        let (state, uit) = (transport.state.clone(), transport.uit.clone());
        self.awaits(actor, &transport, "vehicle", &state, &upload_id, &uit)?;
        let tx = self.write()?;
        self.keep_vehicle(&tx, id, change)?;
        tx.commit()?;
        Ok(())
    }

    /// Steps 2 and 4: asks what became of the last upload.
    pub fn transport_check(
        &mut self,
        actor: &Actor,
        id: i64,
        client: &mut dyn SpvClient,
    ) -> Result<Transport> {
        let transport = self.transport(id)?;
        if transport.pending.is_empty() {
            return Err(Error::Refused("Notificarea nu așteaptă un răspuns din SPV"));
        }
        let answer = client.transport_state(&transport.upload_id)?;
        let pending = transport.pending.as_str();
        let (state, uit, message) = match answer {
            TransportState::Processing => return Ok(transport),
            TransportState::Accepted => match pending {
                "confirmation" => ("confirmed", transport.uit.clone(), String::new()),
                "deletion" => ("deleted", String::new(), String::new()),
                _ => ("accepted", transport.uit.clone(), String::new()),
            },
            TransportState::Rejected(errors) => {
                let message: String = errors.join("; ").chars().take(2000).collect();
                match pending {
                    // The code of a refused notification is not valid.
                    "notice" => ("rejected", String::new(), message),
                    "correction" => ("rejected", transport.uit.clone(), message),
                    _ => ("accepted", transport.uit.clone(), message),
                }
            }
        };
        let tx = self.write()?;
        tx.execute(
            "UPDATE transport SET state = ?2, uit = ?3, message = ?4, pending = ''
             WHERE id = ?1",
            params![id, state, uit, message],
        )?;
        self.note_uit(&tx, &transport, &uit)?;
        log(&tx, actor, "răspuns e-Transport", &format!("{id} {state}"))?;
        tx.commit()?;
        self.transport(id)
    }

    pub fn delete_transport(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let old = self.transport(id)?;
        let unsent = editable(&old);
        if !unsent || !old.uit.is_empty() {
            return Err(Error::Refused("Notificarea transmisă nu se șterge"));
        }
        tx.execute("DELETE FROM transport WHERE id = ?1", [id])?;
        log(&tx, actor, "ștergere e-Transport", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }
}

/// Not yet sent, refused, or with its UIT code deleted.
fn editable(transport: &Transport) -> bool {
    transport.pending.is_empty()
        && (matches!(transport.state.as_str(), "draft" | "generated" | "rejected")
            || transport.state == "deleted" && transport.uit.is_empty())
}

/// The head office as one end of the road ("SEDIU").
fn head_office(fields: &mut Fields, side: &str, company: &Company) {
    for (name, value) in [
        ("county", &company.county),
        ("city", &company.city),
        ("street", &company.address),
    ] {
        fields.insert(format!("{side}_{name}"), value.clone());
    }
}

fn open_file(company: &Company) -> (Writer, String) {
    let cui = digits(&company.tax_code);
    let mut w = Writer::new();
    w.open(
        "eTransport",
        &[
            ("xmlns", "mfp:anaf:dgti:eTransport:declaratie:v2"),
            ("codDeclarant", cui.as_str()),
        ],
    );
    (w, cui)
}

fn confirmation(
    company: &Company,
    transport: &Transport,
    kind: &str,
    notes: &str,
) -> Result<XmlFile> {
    if !matches!(kind, "10" | "20" | "30") {
        return Err(Error::OutOfRange("Tip confirmare"));
    }
    if kind == "20" && notes.trim().is_empty() {
        return Err(Error::MissingField("Observații confirmare"));
    }
    let (mut w, cui) = open_file(company);
    let notes: String = notes.trim().chars().take(200).collect();
    let mut attributes = vec![("uit", transport.uit.as_str()), ("tipConfirmare", kind)];
    if !notes.is_empty() {
        attributes.push(("observatii", &notes));
    }
    w.empty("confirmare", &attributes);
    Ok(XmlFile {
        name: format!("eTransport_{cui}_{}_confirmare.xml", transport.uit),
        xml: w.finish(),
    })
}

fn deletion(company: &Company, transport: &Transport) -> XmlFile {
    let (mut w, cui) = open_file(company);
    w.empty("stergere", &[("uit", transport.uit.as_str())]);
    XmlFile {
        name: format!("eTransport_{cui}_{}_stergere.xml", transport.uit),
        xml: w.finish(),
    }
}

/// The new vehicle of a transport on its way.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct VehicleChange {
    pub vehicle: String,
    pub trailer_1: String,
    pub trailer_2: String,
    /// `YYYY-MM-DDTHH:MM`, seconds optional.
    pub changed: String,
    pub notes: String,
}

fn vehicle_change(
    company: &Company,
    transport: &Transport,
    change: &VehicleChange,
) -> Result<XmlFile> {
    let trailers = [&change.trailer_1, &change.trailer_2];
    if !is_plate(&change.vehicle) || trailers.iter().any(|t| !t.is_empty() && !is_plate(t)) {
        return Err(Error::Refused(
            "Numerele de înmatriculare au doar litere mari și cifre (2–20)",
        ));
    }
    let when = ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(&change.changed, format).ok())
        .ok_or(Error::MissingField("Data modificării vehiculului"))?
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string();
    let (mut w, cui) = open_file(company);
    let notes: String = change.notes.trim().chars().take(200).collect();
    let mut attributes = vec![
        ("uit", transport.uit.as_str()),
        ("nrVehicul", change.vehicle.as_str()),
    ];
    for (name, value) in [("nrRemorca1", trailers[0]), ("nrRemorca2", trailers[1])] {
        if !value.is_empty() {
            attributes.push((name, value.as_str()));
        }
    }
    attributes.push(("dataModificare", when.as_str()));
    if !notes.is_empty() {
        attributes.push(("observatii", notes.as_str()));
    }
    w.empty("modifVehicul", &attributes);
    Ok(XmlFile {
        name: format!("eTransport_{cui}_{}_vehicul.xml", transport.uit),
        xml: w.finish(),
    })
}

/// Which way of naming a place an operation takes at one end of the road.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Address,
    Border,
    Customs,
}

fn ends(operation: &str) -> (End, End) {
    match operation {
        "10" | "12" | "14" | "60" | "41" => (End::Border, End::Address),
        "20" | "22" | "24" | "70" | "51" => (End::Address, End::Border),
        "40" => (End::Customs, End::Address),
        "50" => (End::Address, End::Customs),
        // Intermodal: the road starts or ends at the terminal.
        _ => (End::Address, End::Address),
    }
}

/// From these a load must be declared (Order ANAF-AVR 1337/1268/2024 art. 1 (4)): more than
/// 500 kg, or goods of more than 10 000 lei.
const LEAST_WEIGHT: Weight = Weight::from_units(50_000);
const LEAST_VALUE: Money = Money::from_bani(1_000_000);

/// What is asked about a new notification that is complete. One with a UIT code only corrects
/// what is on the road already.
fn confirm_start(actor: &Actor, transport: &Transport, today: NaiveDate) -> Result<()> {
    if !transport.uit.is_empty() {
        return Ok(());
    }
    let start = transport
        .fields
        .get("date")
        .and_then(|d| d.parse::<NaiveDate>().ok())
        .ok_or(Error::MissingField("Data începerii transportului"))?;
    // After a failure of the system the transport is declared when it is over (art. 8 (1^3) of
    // OUG 41/2022).
    let late = transport
        .fields
        .get("post_failure")
        .is_some_and(|v| v == "da");
    if start < today && !late {
        return Err(Error::Invalid(format!(
            "Data de început a transportului ({}) este anterioară datei curente. Notificarea nu a \
             fost generată",
            start.format("%d.%m.%Y")
        )));
    }
    if start > today + Days::new(3) {
        actor.confirm(format!(
            "Transportul începe pe {}. ANAF primește notificarea cu cel mult 3 zile calendaristice \
             înainte. Continuați?",
            start.format("%d.%m.%Y")
        ))?;
    }
    let gross: i64 = transport.lines.iter().map(|l| l.gross.units()).sum();
    let value: Money = transport.lines.iter().map(|l| l.value).sum();
    if gross < LEAST_WEIGHT.units() && value < LEAST_VALUE {
        actor.confirm(
            "Masa totală brută este mai mică de 500 kg și valoarea bunurilor este mai mică de \
             10 000 lei. Continuați?"
                .to_owned(),
        )?;
    }
    Ok(())
}

/// Builds the file, or lists everything that stops it.
fn write(company: &Company, transport: &Transport) -> Result<XmlFile> {
    let get = |name: &str| transport.fields.get(name).map_or("", String::as_str);
    let mut problems: Vec<String> = Vec::new();
    let mut require = |ok: bool, message: &str| {
        if !ok {
            problems.push(message.to_owned());
        }
    };
    let cui = digits(&company.tax_code);
    require(
        has_valid_control_digit(&cui),
        "Codul fiscal al societății nu este valid",
    );
    let chosen = get("operation");
    require(
        OPERATIONS.iter().any(|o| o.0 == chosen),
        "Alegeți tipul operațiunii",
    );
    let operation = declared(chosen);
    let country = get("partner_country");
    let place = Place::of(country);
    require(country.len() == 2, "Completați țara partenerului");
    match operation {
        "30" => require(
            country == "RO",
            "La transportul național partenerul este din România",
        ),
        "40" | "50" => require(
            place == Place::Abroad,
            "La import și export partenerul este din afara UE",
        ),
        _ => require(
            place == Place::Union,
            "Partenerul este dintr-un alt stat membru",
        ),
    }
    require(
        !get("partner_name").is_empty(),
        "Completați denumirea partenerului",
    );
    let code = get("partner_code");
    if operation == "30" {
        require(
            code == "PF" || has_valid_control_digit(code),
            "Codul partenerului este un CUI, un CNP sau PF",
        );
    }
    require(
        code.len() <= 30,
        "Codul partenerului are cel mult 30 de caractere",
    );
    for (name, needed) in [
        ("vehicle", true),
        ("trailer_1", false),
        ("trailer_2", false),
    ] {
        let plate = get(name);
        require(
            is_plate(plate) || !needed && plate.is_empty(),
            "Numerele de înmatriculare au doar litere mari și cifre (2–20)",
        );
    }
    let carrier = get("carrier_country");
    require(carrier.len() == 2, "Completați țara transportatorului");
    require(
        !get("carrier_name").is_empty(),
        "Completați denumirea transportatorului",
    );
    if carrier == "RO" {
        let code = get("carrier_code");
        require(
            operation == "30" && code == "PF" || has_valid_control_digit(code),
            "Codul transportatorului român este un CUI sau CNP valid",
        );
    }
    let date = |name: &str| get(name).parse::<NaiveDate>().is_ok();
    require(date("date"), "Completați data transportului");

    let kinds = ends(chosen);
    let mut side = |prefix: &str, end: End, title: &str| {
        let value = |name: &str| get(&format!("{prefix}_{name}"));
        match end {
            End::Border => {
                let point = value("point");
                if transport_points("ptf").iter().all(|p| p.0 != point) {
                    problems.push(format!("{title}: alegeți punctul de trecere a frontierei"));
                }
            }
            End::Customs => {
                let office = value("customs");
                if transport_points("bvi").iter().all(|p| p.0 != office) {
                    problems.push(format!("{title}: alegeți biroul vamal"));
                }
            }
            End::Address => {
                if county(value("county")).is_none() {
                    // The address of the company comes from its own data.
                    let unset = value("county").is_empty() && company.county.trim().is_empty();
                    problems.push(if unset {
                        format!("{title}: județ necompletat în ecranul Configurare societăți")
                    } else {
                        format!("{title}: completați județul")
                    });
                }
                for (name, label) in [("city", "localitatea"), ("street", "strada")] {
                    if !(2..=100).contains(&value(name).chars().count()) {
                        problems.push(format!("{title}: completați {label}"));
                    }
                }
            }
        }
    };
    side("start", kinds.0, "Locul de încărcare");
    side("end", kinds.1, "Locul de descărcare");

    let kind = get("document_type");
    if DOCUMENT_TYPES.iter().all(|d| d.0 != kind) {
        problems.push("Alegeți tipul documentului însoțitor".to_owned());
    }
    if !date("document_date") {
        problems.push("Completați data documentului însoțitor".to_owned());
    }
    if kind == "9999" && get("document_notes").is_empty() {
        problems.push("La „Altele” completați observațiile documentului".to_owned());
    }
    let second = get("document2_type");
    if !second.is_empty() {
        if DOCUMENT_TYPES.iter().all(|d| d.0 != second) {
            problems.push("Alegeți tipul celui de-al doilea document".to_owned());
        }
        if !date("document2_date") {
            problems.push("Completați data celui de-al doilea document".to_owned());
        }
    }
    let previous = get("previous_uit");
    if !previous.is_empty() {
        if !takes_previous(operation) {
            problems.push("Operațiunea nu are notificare anterioară".to_owned());
        }
        if !is_uit(previous) {
            problems.push("Codul UIT al notificării anterioare nu este corect".to_owned());
        }
    }
    if transport.lines.is_empty() {
        problems.push("Notificarea nu are bunuri".to_owned());
    }
    // For goods stored on the way only the name, quantity and gross weight are needed.
    let stored = matches!(operation, "60" | "70");
    for (index, line) in transport.lines.iter().enumerate() {
        let who = format!("Linia {}", index + 1);
        let mut require = |ok: bool, message: &str| {
            if !ok {
                problems.push(format!("{who}: {message}"));
            }
        };
        require(!line.name.is_empty(), "completați denumirea");
        let purpose = line.purpose.as_str();
        let allowed = purposes_of(operation).contains(&purpose);
        require(allowed, "scopul nu se potrivește cu tipul operațiunii");
        let nc = &line.nc_code;
        require(
            (stored && nc.is_empty())
                || matches!(nc.len(), 4 | 6 | 8) && nc.bytes().all(|b| b.is_ascii_digit()),
            "codul NC are 4, 6 sau 8 cifre",
        );
        require(
            line.quantity.units() > 0,
            "cantitatea este mai mare ca zero",
        );
        require(
            line.gross.units() > 0,
            "greutatea brută este mai mare ca zero",
        );
        require(
            stored || line.net.units() > 0,
            "greutatea netă este mai mare ca zero",
        );
        require(
            line.gross >= line.net,
            "greutatea brută nu este sub cea netă",
        );
        require(
            stored || line.value > Money::ZERO,
            "completați valoarea: e-Transportul nu se declară fără valoare",
        );
        require(
            unit_code(&line.unit).is_some(),
            "unitatea de măsură nu are un cod UN/ECE cunoscut",
        );
    }
    refuse_if(problems)?;

    let cut = |text: &str, limit: usize| text.chars().take(limit).collect::<String>();
    let mut w = Writer::new();
    let mut root = vec![
        ("xmlns", "mfp:anaf:dgti:eTransport:declaratie:v2".to_owned()),
        ("codDeclarant", cui.clone()),
    ];
    if !get("reference").is_empty() {
        root.push(("refDeclarant", cut(get("reference"), 50)));
    }
    // Declared after the system was unreachable (art. 8 (1^3) of OUG 41/2022).
    if get("post_failure") == "da" {
        root.push(("declPostAvarie", "D".to_owned()));
    }
    w.open("eTransport", &root);
    w.open("notificare", &[("codTipOperatiune", operation)]);
    if !transport.uit.is_empty() {
        w.empty("corectie", &[("uit", transport.uit.as_str())]);
    }
    for line in &transport.lines {
        let mut goods = vec![("codScopOperatiune", line.purpose.clone())];
        if !line.nc_code.is_empty() {
            goods.push(("codTarifar", line.nc_code.clone()));
        }
        goods.push(("denumireMarfa", cut(&line.name, 200)));
        goods.push(("cantitate", line.quantity.to_string()));
        goods.push((
            "codUnitateMasura",
            unit_code(&line.unit).unwrap_or("C62").to_owned(),
        ));
        if line.net.units() > 0 {
            goods.push(("greutateNeta", line.net.to_string()));
        }
        goods.push(("greutateBruta", line.gross.to_string()));
        if !stored || !line.value.is_zero() {
            goods.push(("valoareLeiFaraTva", line.value.to_string()));
        }
        w.empty("bunuriTransportate", &goods);
    }
    let mut partner = vec![("codTara", country.to_owned())];
    partner.push((
        "cod",
        if code.is_empty() {
            "PF".to_owned()
        } else {
            code.to_owned()
        },
    ));
    partner.push(("denumire", cut(get("partner_name"), 200)));
    w.empty("partenerComercial", &partner);
    let mut carried = vec![("nrVehicul", get("vehicle").to_owned())];
    for (name, attribute) in [("trailer_1", "nrRemorca1"), ("trailer_2", "nrRemorca2")] {
        if !get(name).is_empty() {
            carried.push((attribute, get(name).to_owned()));
        }
    }
    carried.push(("codTaraOrgTransport", carrier.to_owned()));
    if !get("carrier_code").is_empty() {
        carried.push(("codOrgTransport", cut(get("carrier_code"), 30)));
    }
    carried.push(("denumireOrgTransport", cut(get("carrier_name"), 200)));
    carried.push(("dataTransport", get("date").to_owned()));
    w.empty("dateTransport", &carried);
    for (prefix, end, element) in [
        ("start", kinds.0, "locStartTraseuRutier"),
        ("end", kinds.1, "locFinalTraseuRutier"),
    ] {
        let value = |name: &str| get(&format!("{prefix}_{name}")).to_owned();
        match end {
            End::Border => w.empty(element, &[("codPtf", value("point"))]),
            End::Customs => w.empty(element, &[("codBirouVamal", value("customs"))]),
            End::Address => {
                w.start(element);
                let number = county(&value("county")).map_or(0, |c| c.number);
                let mut address = vec![
                    ("codJudet", number.to_string()),
                    ("denumireLocalitate", cut(&value("city"), 100)),
                    ("denumireStrada", cut(&value("street"), 100)),
                ];
                for (name, attribute, limit) in ADDRESS_PARTS {
                    if !value(name).is_empty() {
                        address.push((attribute, cut(&value(name), limit)));
                    }
                }
                w.empty("locatie", &address);
                w.close();
            }
        }
    }
    let (code, notes) = declared_paper(kind, get("document_notes"));
    let mut paper = vec![("tipDocument", code.to_owned())];
    if !get("document_number").is_empty() {
        paper.push(("numarDocument", cut(get("document_number"), 50)));
    }
    paper.push(("dataDocument", get("document_date").to_owned()));
    if !notes.is_empty() {
        paper.push(("observatii", cut(&notes, 200)));
    }
    w.empty("documenteTransport", &paper);
    if !second.is_empty() {
        let (code, notes) = declared_paper(second, "");
        let mut paper = vec![("tipDocument", code.to_owned())];
        if !get("document2_number").is_empty() {
            paper.push(("numarDocument", cut(get("document2_number"), 50)));
        }
        paper.push(("dataDocument", get("document2_date").to_owned()));
        if !notes.is_empty() {
            paper.push(("observatii", notes));
        }
        w.empty("documenteTransport", &paper);
    }
    if !previous.is_empty() {
        let mut before = vec![("uit", previous.to_owned())];
        if !get("previous_notes").is_empty() {
            before.push(("observatii", cut(get("previous_notes"), 200)));
        }
        w.empty("notificareAnterioara", &before);
    }
    Ok(XmlFile {
        name: format!("eTransport_{cui}_{}.xml", transport.id),
        xml: w.finish(),
    })
}
