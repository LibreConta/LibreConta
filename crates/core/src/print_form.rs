//! Named forms of the invoice print ("formulare de tipărire"). The one chosen on the page
//! "Configurare" of e-Facturi gives the data of the XML what its print shows.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::efactura_settings::EfacturaSettings;
use crate::ledger::{Actor, Ledger, log};
use crate::{Error, Result};

const TEXT: usize = 300;
const MOST: i64 = 50;
/// Places of a preprinted form, and the millimetres of the largest paper.
const PLACES: usize = 60;
const PAPER: u16 = 297;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintForm {
    pub name: String,
    /// `ro`, `en` or `both`.
    pub language: String,
    /// "Cod articol/serviciu inclus".
    pub codes: bool,
    /// "Informații suplimentare aferente articolului/serviciului incluse".
    pub notes: bool,
    pub weight: bool,
    pub bank: bool,
    /// "Serie produs inclusă".
    pub serials: bool,
    pub reference_rate: bool,
    pub client_info: bool,
    pub header_info: bool,
    pub extra_info_1: String,
    pub extra_info_2: String,
    pub extra_info_3: String,
    pub client_balance: bool,
    pub collections: bool,
    /// "Emis de".
    pub seller_contact: String,
    /// "Primitor", the delegate of the customer.
    pub buyer_contact: bool,
    /// Further accounts of the company on the invoice.
    pub iban_3: String,
    pub bank_3: String,
    pub iban_4: String,
    pub bank_4: String,
    /// `A4` or `A5`.
    pub paper: String,
    pub copies: u8,
    /// "Chitanța cuprinsă pe aceeași pagină cu factura".
    pub receipt: bool,
    /// The picture of the company stands on the invoice.
    pub logo: bool,
    /// The CNP of a customer who is a natural person.
    pub cnp: bool,
    /// The additional text of the article; without a choice it goes with `notes`.
    pub item_info: Option<bool>,
    pub numeric_barcode: bool,
    /// "Cod NC inclus".
    pub nc: bool,
    /// "Fără tipărirea valorilor", for a delivery note only.
    pub no_values: bool,
    /// The fewest decimals of a quantity and of a unit price. More show when the number has
    /// them, so that no printed product is off.
    pub qty_decimals: u8,
    pub price_decimals: u8,
    /// The Code 128 bar code of the collector, with the code that he gave to the company.
    pub barcode: bool,
    pub company_code: String,
    /// Only the values are printed, each at its place on the paper of the company.
    pub preprinted: bool,
    /// Millimetres from the upper left corner, by the name of the value.
    pub places: BTreeMap<String, (u16, u16)>,
}

impl Default for PrintForm {
    fn default() -> Self {
        PrintForm {
            name: String::new(),
            language: String::new(),
            codes: false,
            notes: true,
            weight: true,
            bank: true,
            serials: false,
            reference_rate: false,
            client_info: false,
            header_info: true,
            extra_info_1: String::new(),
            extra_info_2: String::new(),
            extra_info_3: String::new(),
            client_balance: false,
            collections: false,
            seller_contact: String::new(),
            buyer_contact: true,
            iban_3: String::new(),
            bank_3: String::new(),
            iban_4: String::new(),
            bank_4: String::new(),
            paper: "A5".to_owned(),
            copies: 1,
            receipt: false,
            logo: false,
            cnp: false,
            item_info: None,
            numeric_barcode: false,
            nc: false,
            no_values: false,
            qty_decimals: 3,
            price_decimals: 4,
            barcode: false,
            company_code: String::new(),
            preprinted: false,
            places: BTreeMap::new(),
        }
    }
}

impl PrintForm {
    fn check(&self) -> Result<()> {
        let texts = [
            &self.name,
            &self.language,
            &self.extra_info_1,
            &self.extra_info_2,
            &self.extra_info_3,
            &self.seller_contact,
            &self.iban_3,
            &self.bank_3,
            &self.iban_4,
            &self.bank_4,
        ];
        let out = Error::OutOfRange;
        if texts.iter().any(|t| t.chars().count() > TEXT) {
            return Err(out("Formular de tipărire"));
        }
        if !matches!(self.paper.as_str(), "A4" | "A5") {
            return Err(out("Formatul hârtiei"));
        }
        if !(1..=99).contains(&self.copies) {
            return Err(out("Numărul de copii"));
        }
        if self.qty_decimals > 3 || self.price_decimals > 4 {
            return Err(out("Numărul de zecimale"));
        }
        // Code 128 takes these; the collector's codes are short.
        if self.company_code.len() > 10
            || !self.company_code.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return Err(out("Codul de identificare al companiei"));
        }
        if self.places.len() > PLACES
            || self
                .places
                .iter()
                .any(|(name, (x, y))| name.len() > 30 || *x > PAPER || *y > PAPER)
        {
            return Err(out("Pozițiile formularului pretipărit"));
        }
        Ok(())
    }
}

impl Ledger {
    pub fn print_forms(&self) -> Result<Vec<PrintForm>> {
        let mut statement = self
            .conn
            .prepare("SELECT options FROM print_form ORDER BY name")?;
        let rows = statement.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|text| {
            serde_json::from_str(&text?)
                .map_err(|_| Error::Refused("Formularul de tipărire nu poate fi citit"))
        })
        .collect()
    }

    fn print_form(&self, name: &str) -> Result<Option<PrintForm>> {
        let text: Option<String> = self
            .conn
            .query_row(
                "SELECT options FROM print_form WHERE name = ?1",
                [name],
                |r| r.get(0),
            )
            .optional()?;
        text.map(|t| {
            serde_json::from_str(&t)
                .map_err(|_| Error::Refused("Formularul de tipărire nu poate fi citit"))
        })
        .transpose()
    }

    pub fn save_print_form(&mut self, actor: &Actor, form: &PrintForm) -> Result<()> {
        let mut form = form.clone();
        form.name = form.name.trim().to_owned();
        if form.name.is_empty() {
            return Err(Error::MissingField("Denumirea formularului"));
        }
        form.check()?;
        let text = serde_json::to_string(&form)
            .map_err(|_| Error::Refused("Formularul nu poate fi salvat"))?;
        let tx = self.write()?;
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM print_form WHERE name <> ?1",
            [&form.name],
            |r| r.get(0),
        )?;
        if count >= MOST {
            return Err(Error::OutOfRange("Numărul de formulare"));
        }
        tx.execute(
            "INSERT OR REPLACE INTO print_form VALUES (?1, ?2)",
            params![form.name, text],
        )?;
        log(&tx, actor, "formular de tipărire", &form.name)?;
        tx.commit()?;
        Ok(())
    }

    /// The options of the XML: those of the settings, with what the chosen print form says.
    pub(crate) fn efactura_settings_in_use(&self) -> Result<EfacturaSettings> {
        let mut settings = self.efactura_settings()?;
        if settings.print_form.is_empty() {
            return Ok(settings);
        }
        let Some(form) = self.print_form(&settings.print_form)? else {
            return Ok(settings);
        };
        settings.item_code = form.codes;
        settings.line_info = form.notes;
        settings.item_info = form.item_info.unwrap_or(form.notes);
        settings.serials = form.serials;
        settings.reference_rate = form.reference_rate;
        settings.client_info = form.client_info;
        settings.header_info = form.header_info;
        settings.extra_info_1 = form.extra_info_1;
        settings.extra_info_2 = form.extra_info_2;
        settings.extra_info_3 = form.extra_info_3;
        settings.client_balance = form.client_balance;
        settings.collections = form.collections;
        settings.seller_contact = form.seller_contact;
        settings.buyer_contact = form.buyer_contact;
        settings.iban_3 = form.iban_3;
        settings.bank_3 = form.bank_3;
        settings.iban_4 = form.iban_4;
        settings.bank_4 = form.bank_4;
        settings.cnp = form.cnp;
        Ok(settings)
    }
}
