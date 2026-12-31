//! The "Configurare" page of e-Facturi, and the data that only e-invoices and e-Transport
//! need: delivery places, the identifier of a buyer and attached files.

use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::fiscal::county;
use crate::ledger::{Actor, Ledger, log};
use crate::partner::DeliveryAddress;
use crate::{Error, Result};

/// Files of one e-invoice. With Base64 the XML stays under the 5 MB of ANAF's validator.
const ATTACHMENTS_LIMIT: usize = 3 * 1024 * 1024;
const BANKS: &str = include_str!("../data/banks.tsv");

/// The options that stand where the reference program reads a print form, and those of the import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EfacturaSettings {
    /// How many days of SPV messages are asked for, 1 to 60.
    pub days: String,
    /// ANAF's validator is asked before an upload.
    pub online_validation: bool,
    /// Sales without VAT to foreign customers are offered for sending too.
    pub currency_without_vat: bool,
    /// BT-29. The tax code when empty.
    pub seller_identifier: String,
    /// BT-41, "Emis de".
    pub seller_contact: String,
    /// BT-56 from the delegate of the customer, "Primitor".
    pub buyer_contact: bool,
    /// BT-155 and BT-156.
    pub item_code: bool,
    /// BT-154 from the additional information of the line.
    pub line_info: bool,
    /// BT-127 from the additional information of the item.
    pub item_info: bool,
    /// BT-158, BT-160 and BT-161.
    pub serials: bool,
    pub serial_label: String,
    pub reference_rate: bool,
    pub client_info: bool,
    pub header_info: bool,
    pub extra_info_1: String,
    pub extra_info_2: String,
    pub extra_info_3: String,
    pub client_balance: bool,
    pub collections: bool,
    /// The personal code of a person goes into the file. Else thirteen zeros.
    pub cnp: bool,
    pub iban_3: String,
    pub bank_3: String,
    pub iban_4: String,
    pub bank_4: String,
    /// The account of an imported purchase line when nothing else says one.
    pub account: String,
    pub item_type: String,
    pub warehouse: String,
    pub group: String,
    pub account_from_history: bool,
    pub item_type_from_history: bool,
    pub warehouse_from_history: bool,
    pub group_from_history: bool,
    /// Turns on the page "Import e-Facturi emise".
    pub import_issued: bool,
    /// Invoices go to SPV by themselves, once a day. Only an Admin turns it on.
    pub auto_send: bool,
    /// The sales that came from the file of another program go with them.
    pub auto_imported: bool,
    /// The account of an imported sale line.
    pub sale_account: String,
    /// The print form whose options the XML follows. Empty: the options above.
    pub print_form: String,
}

impl Default for EfacturaSettings {
    fn default() -> Self {
        let text = str::to_owned;
        EfacturaSettings {
            days: text("30"),
            online_validation: false,
            currency_without_vat: false,
            seller_identifier: String::new(),
            seller_contact: String::new(),
            buyer_contact: true,
            item_code: true,
            line_info: true,
            item_info: false,
            serials: false,
            serial_label: text("Serie produs"),
            reference_rate: false,
            client_info: false,
            header_info: true,
            extra_info_1: String::new(),
            extra_info_2: String::new(),
            extra_info_3: String::new(),
            client_balance: false,
            collections: false,
            cnp: true,
            iban_3: String::new(),
            bank_3: String::new(),
            iban_4: String::new(),
            bank_4: String::new(),
            account: text("628"),
            item_type: String::new(),
            warehouse: String::new(),
            group: String::new(),
            account_from_history: true,
            item_type_from_history: true,
            warehouse_from_history: true,
            group_from_history: true,
            import_issued: false,
            auto_send: false,
            auto_imported: false,
            sale_account: text("707"),
            print_form: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub id: i64,
    /// Empty for an address of the company.
    pub partner: Option<i64>,
    /// A GLN goes to BT-71 as it is.
    pub code: String,
    pub name: String,
    pub street: String,
    pub city: String,
    pub county: String,
    pub postal_code: String,
    pub phone: String,
    pub email: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Attachment {
    pub id: i64,
    pub name: String,
    pub mime: String,
    pub size: i64,
}

/// The kind of a file by its first bytes, among those that BR-CL-24 allows.
pub(crate) fn mime_of(name: &str, content: &[u8]) -> Option<&'static str> {
    let lower = name.to_lowercase();
    let zipped = content.starts_with(b"PK\x03\x04");
    Some(match () {
        _ if content.starts_with(b"%PDF-") => "application/pdf",
        _ if content.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
        _ if content.starts_with(&[0xff, 0xd8, 0xff]) => "image/jpeg",
        _ if lower.ends_with(".xlsx") && zipped => {
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        }
        _ if lower.ends_with(".ods") && zipped => "application/vnd.oasis.opendocument.spreadsheet",
        _ if lower.ends_with(".csv") && std::str::from_utf8(content).is_ok() => "text/csv",
        _ => return None,
    })
}

/// A file name that is safe to show and to offer for saving.
pub(crate) fn file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .filter(|c| !c.is_control() && !"<>:\"|?*".contains(*c))
        .collect();
    let clean = clean.trim().trim_start_matches('.');
    if clean.is_empty() {
        "atasament".to_owned()
    } else {
        clean.chars().take(100).collect()
    }
}

/// The bank of a Romanian IBAN, empty when the code is not known.
pub(crate) fn bank_of(iban: &str) -> &'static str {
    let code = iban.get(4..8).filter(|_| iban.starts_with("RO"));
    code.and_then(|code| {
        BANKS
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .find(|(c, _)| *c == code)
    })
    .map_or("", |(_, name)| name)
}

fn short(text: &str, limit: usize) -> Result<String> {
    let text = text.trim();
    if text.chars().count() > limit {
        return Err(Error::Invalid(format!("Textul „{text}” este prea lung")));
    }
    Ok(text.to_owned())
}

impl Ledger {
    pub fn efactura_settings(&self) -> Result<EfacturaSettings> {
        self.stored("efactura.")
    }

    pub fn save_efactura_settings(
        &mut self,
        actor: &Actor,
        settings: &EfacturaSettings,
    ) -> Result<()> {
        if !settings
            .days
            .parse()
            .is_ok_and(|d: u32| (1..=60).contains(&d))
        {
            return Err(Error::Invalid(
                "Intervalul de preluare din SPV este între 1 și 60 de zile".to_owned(),
            ));
        }
        let was = self.efactura_settings()?;
        if (settings.auto_send, settings.auto_imported) != (was.auto_send, was.auto_imported) {
            if !actor.admin {
                return Err(Error::AdminOnly);
            }
            if settings.auto_send && !was.auto_send {
                actor.confirm(
                    "Porniți transmiterea automată? Zilnic, facturile validate din ultimele 10 \
                     zile, netrimise, pleacă în SPV fără altă întrebare. Atenție: facturile din \
                     aceste zile trimise deja pe altă cale, sau înainte de o restaurare ori o \
                     copiere a societății, pot pleca a doua oară. Verificați în SPV ce a ajuns."
                        .to_owned(),
                )?;
            }
        }
        for account in [&settings.account, &settings.sale_account] {
            self.account(&account.trim().parse::<Symbol>()?)?;
        }
        let texts = [
            &settings.seller_identifier,
            &settings.seller_contact,
            &settings.serial_label,
            &settings.iban_3,
            &settings.bank_3,
            &settings.iban_4,
            &settings.bank_4,
        ];
        for text in texts {
            short(text, 50)?;
        }
        for text in [
            &settings.extra_info_1,
            &settings.extra_info_2,
            &settings.extra_info_3,
        ] {
            short(text, 300)?;
        }
        if !settings.item_type.is_empty()
            && !self
                .item_types()?
                .iter()
                .any(|t| t.code == settings.item_type)
        {
            return Err(Error::UnknownRecord("Tipul de articol"));
        }
        if !settings.warehouse.is_empty()
            && !self
                .warehouses()?
                .iter()
                .any(|w| w.id.to_string() == settings.warehouse)
        {
            return Err(Error::UnknownRecord("Gestiunea"));
        }
        if !settings.group.is_empty() && settings.group.parse::<i64>().is_err() {
            return Err(Error::UnknownRecord("Grupa"));
        }
        self.store(actor, "efactura.", settings, "setări e-Factura", &[])
    }

    /// The addresses of a customer, or of the company when `partner` is empty.
    pub fn places(&self, partner: Option<i64>) -> Result<Vec<Place>> {
        let mut statement = self.conn.prepare(
            "SELECT id, partner, code, name, street, city, county, postal_code, phone, email
             FROM delivery_place WHERE partner IS ?1 ORDER BY code, id",
        )?;
        let rows = statement.query_map([partner], place_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds a place when `id` is zero, or else changes that one.
    pub fn save_place(&mut self, actor: &Actor, place: &Place) -> Result<Place> {
        let tx = self.write()?;
        let clean = clean_address(&DeliveryAddress {
            code: place.code.clone(),
            name: place.name.clone(),
            address: place.street.clone(),
            city: place.city.clone(),
            county: place.county.clone(),
            postal_code: place.postal_code.clone(),
            phone: place.phone.clone(),
            email: place.email.clone(),
        })?;
        let saved = Place {
            id: place.id,
            partner: place.partner,
            code: clean.code,
            name: clean.name,
            street: clean.address,
            city: clean.city,
            county: clean.county,
            postal_code: clean.postal_code,
            phone: clean.phone,
            email: clean.email,
        };
        if saved.code.is_empty() {
            return Err(Error::MissingField("Cod adresă"));
        }
        if let Some(partner) = saved.partner
            && !tx
                .prepare("SELECT 1 FROM partner WHERE id = ?1")?
                .exists([partner])?
        {
            return Err(Error::UnknownRecord("Terțul"));
        }
        let taken: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM delivery_place
             WHERE partner IS ?1 AND code = ?2 AND id <> ?3)",
            params![saved.partner, saved.code, saved.id],
            |r| r.get(0),
        )?;
        if taken {
            return Err(Error::DuplicateCode(saved.code));
        }
        let values = params![
            saved.partner,
            saved.code,
            saved.name,
            saved.street,
            saved.city,
            saved.county,
            saved.postal_code,
            (saved.id != 0).then_some(saved.id),
            saved.phone,
            saved.email,
        ];
        let changed = if saved.id == 0 {
            tx.execute(
                "INSERT INTO delivery_place
                     (partner, code, name, street, city, county, postal_code, id, phone, email)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                values,
            )?
        } else {
            tx.execute(
                "UPDATE delivery_place SET partner = ?1, code = ?2, name = ?3, street = ?4,
                     city = ?5, county = ?6, postal_code = ?7, phone = ?9, email = ?10 WHERE id = ?8",
                values,
            )?
        };
        if changed == 0 {
            return Err(Error::UnknownRecord("Adresa"));
        }
        let id = if saved.id == 0 {
            tx.last_insert_rowid()
        } else {
            saved.id
        };
        log(&tx, actor, "adresă de livrare", &saved.code)?;
        tx.commit()?;
        Ok(Place { id, ..saved })
    }

    pub fn delete_place(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        if tx.execute("DELETE FROM delivery_place WHERE id = ?1", [id])? == 0 {
            return Err(Error::UnknownRecord("Adresa"));
        }
        log(&tx, actor, "ștergere adresă de livrare", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// BT-46 of a customer, empty when the tax code is used.
    pub fn buyer_identifier(&self, partner: i64) -> Result<String> {
        Ok(self
            .conn
            .query_row(
                "SELECT identifier FROM efactura_partner WHERE partner = ?1",
                [partner],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default())
    }

    pub fn save_buyer_identifier(
        &mut self,
        actor: &Actor,
        partner: i64,
        identifier: &str,
    ) -> Result<()> {
        let tx = self.write()?;
        let identifier = short(identifier, 50)?;
        let sql = "SELECT code, name FROM partner WHERE id = ?1";
        let (_, name) = self.find(sql, [partner], "Partenerul")?;
        tx.execute(
            "INSERT INTO efactura_partner (partner, identifier) VALUES (?1, ?2)
             ON CONFLICT (partner) DO UPDATE SET identifier = excluded.identifier",
            params![partner, identifier],
        )?;
        log(&tx, actor, "identificator cumpărător", &name)?;
        tx.commit()?;
        Ok(())
    }

    pub fn efactura_attachments(&self, document: i64) -> Result<Vec<Attachment>> {
        let mut statement = self.conn.prepare(
            "SELECT id, name, mime, length(content) FROM efactura_attachment
             WHERE document = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map([document], |r| {
            Ok(Attachment {
                id: r.get(0)?,
                name: r.get(1)?,
                mime: r.get(2)?,
                size: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn attachment_contents(
        &self,
        document: i64,
    ) -> Result<Vec<(String, String, Vec<u8>)>> {
        let mut statement = self.conn.prepare(
            "SELECT name, mime, content FROM efactura_attachment WHERE document = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map([document], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_efactura_attachment(
        &mut self,
        actor: &Actor,
        document: i64,
        name: &str,
        content: &[u8],
    ) -> Result<i64> {
        let tx = self.write()?;
        let number = self.document(document)?.header.number;
        let name = file_name(name);
        let mime = mime_of(&name, content).ok_or(Error::Refused(
            "Se pot atașa doar fișiere PDF, PNG, JPEG, CSV, XLSX sau ODS",
        ))?;
        let held: i64 = tx.query_row(
            "SELECT coalesce(sum(length(content)), 0) FROM efactura_attachment
             WHERE document = ?1",
            [document],
            |r| r.get(0),
        )?;
        if content.len() + usize::try_from(held).unwrap_or(0) > ATTACHMENTS_LIMIT {
            return Err(Error::Refused(
                "Fișierele atașate unei facturi au cel mult 3 MB",
            ));
        }
        tx.execute(
            "INSERT INTO efactura_attachment (document, name, mime, content)
             VALUES (?1, ?2, ?3, ?4)",
            params![document, name, mime, content],
        )?;
        let id = tx.last_insert_rowid();
        log(
            &tx,
            actor,
            "atașament e-Factura",
            &format!("{number} {name}"),
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn delete_efactura_attachment(
        &mut self,
        actor: &Actor,
        document: i64,
        id: i64,
    ) -> Result<()> {
        let tx = self.write()?;
        let removed = tx.execute(
            "DELETE FROM efactura_attachment WHERE id = ?1 AND document = ?2",
            [id, document],
        )?;
        if removed == 0 {
            return Err(Error::UnknownRecord("Atașamentul"));
        }
        log(&tx, actor, "ștergere atașament e-Factura", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }
}

/// The address within the lengths of the e-invoice, with the code of its county.
pub(crate) fn clean_address(address: &DeliveryAddress) -> Result<DeliveryAddress> {
    let county_text = short(&address.county, 50)?;
    Ok(DeliveryAddress {
        code: short(&address.code, 35)?,
        name: short(&address.name, 200)?,
        address: short(&address.address, 150)?,
        city: short(&address.city, 50)?,
        county: county(&county_text).map_or(county_text, |c| c.code.to_owned()),
        postal_code: short(&address.postal_code, 20)?,
        phone: short(&address.phone, 50)?,
        email: short(&address.email, 200)?,
    })
}

fn place_from_row(row: &Row<'_>) -> rusqlite::Result<Place> {
    Ok(Place {
        id: row.get(0)?,
        partner: row.get(1)?,
        code: row.get(2)?,
        name: row.get(3)?,
        street: row.get(4)?,
        city: row.get(5)?,
        county: row.get(6)?,
        postal_code: row.get(7)?,
        phone: row.get(8)?,
        email: row.get(9)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_kinds_and_banks_of_files() {
        assert_eq!(file_name("../../etc/passwd"), "passwd");
        assert_eq!(file_name("a\\b\\..\u{0}x?.pdf"), "x.pdf");
        assert_eq!(file_name("..."), "atasament");
        assert_eq!(mime_of("x.pdf", b"%PDF-1.7"), Some("application/pdf"));
        assert_eq!(mime_of("x.pdf", b"<html>"), None);
        assert_eq!(mime_of("x.html", b"<html>"), None);
        assert_eq!(
            bank_of("RO49RNCB0075938400000000"),
            "Banca Comercială Română"
        );
        assert_eq!(bank_of("DE89370400440532013000"), "");
        assert_eq!(bank_of("RO49"), "");
    }
}
