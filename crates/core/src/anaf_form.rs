//! The forms of ANAF that Adobe Reader opens, filled in and still open to changes. The form itself
//! is ANAF's file, untouched; beside it stands a small file with the data, which names it.
//!
//! # Layouts
//!
//! A layout, `data/forms/<kind>.xml`, is the data of one form with rules where its values go. Its
//! elements are written under their names, in their order. An element with elements inside is a
//! group. One without holds a rule, and what the rule gives is its text; no rule, no text.
//!
//! The rules read the official XML of the declaration. The "element in hand" is the element of that
//! XML which they read: at first its root. A rule is a source, then changes, each after ` | `,
//! made from left to right. A value is missing when it is empty.
//!
//! Sources:
//! - `@name`: an attribute of the element in hand; `@/name`: of the root;
//! - `@way/name`, `@/way/name`: of the first element on the way. A step of the way can be narrowed,
//!   as `@op[tip=L n=1]/name`, with the filters of `each`;
//! - `@#other/name`: of the element `other` beside the one in hand, at the same place among its
//!   like (the third for the third);
//! - `company.PART`: of the company. The parts are `address` (street and number in one line),
//!   `street`, `seat_street` (the street, or the whole address where it is not split), `number`,
//!   `block`, `staircase`, `floor`, `apartment`, `city`, `county`, `county_number`, `sector`
//!   (Bucharest only), `trade_register` and `caen`;
//! - `#`: the place of the element in hand among its like, from 1;
//! - `d100.obligation`: the text by which the form of declaration 100 names the obligation in hand;
//! - anything else: that text.
//!
//! Changes:
//! - `else X`: X for a missing value;
//! - `then X`: X for a value that is there, zero too;
//! - `flag`: 1 for a value that is there and is not zero, else 0;
//! - `two`: zeros in front up to two characters, `3` as `03` (a missing value gives `00`);
//! - `slashes`: `/` for each point, as in a date;
//! - `iso`: `31.03.2026` as `2026-03-31`, which a date field takes; other texts stay;
//! - `dmy`: `250627` as `25.06.2027`; a missing value stays missing, another text is an error;
//! - `less X`: what a whole number has above X, never below zero; X is a number or a source;
//! - `as A=1 B=2`: 1 for A, 2 for B, missing for anything else;
//! - `if name A B`: the value only where the attribute `name` of the root is A or B, else missing.
//!
//! Attributes of the elements of a layout, which are not written into the form:
//! - `each="way/name key=value"`: the element stands once for each element `name` at the end of
//!   the way, and that one is in hand inside it. The way starts at the element in hand, or at the
//!   root when it begins with `/`; its steps cannot be narrowed. Every `key=value` and
//!   `key!=value` must hold. A value that begins with `@` is read as the source, with the element
//!   in hand outside: `tip=@tip`;
//! - `always="1"`, with `each`: where there is no such element, it stands once with nothing in hand;
//! - `when="rule"`: left out when the value is missing or zero. `when="rule=value"` keeps it only
//!   for that value, `when="rule!=value"` only for another; the value can begin with `@`, as in
//!   `each`. Such a rule has no changes (to compare what a change gives, use `as`:
//!   `when="@x | as 2024=1"`). With `each`, it is asked of every element found;
//! - `from="2026-07"`: left out of a declaration of an earlier month;
//! - `sum="way/name key=value"`, on an element with a rule: the rule is read with each of the
//!   elements, named as for `each`, and the whole numbers are added; with none it is 0.
//!
//! A change, a part of the company or a filter that is not known is an error, never passed over.
//!
//! A new form needs its layout in `LAYOUTS`, a line for each of its versions in
//! `data/forms/forms.tsv` and a `form_` function.

use std::sync::OnceLock;

use chrono::NaiveDate;

use crate::company::Company;
use crate::d100::{Obligation, declaration_100_draft, declaration_100_xml};
use crate::d101::{declaration_101_draft, declaration_101_xml};
use crate::d398::OssLine;
use crate::d710::{Correction, declaration_710_draft, declaration_710_xml};
use crate::declaration::{Draft, Fields};
use crate::filing::read::kind_of;
use crate::fiscal::{county, digits, sector};
use crate::fiscal_change::FiscalChange;
use crate::ledger::Ledger;
use crate::numbering::NumberKind;
use crate::period::Month;
use crate::rest_tax_forms::{declaration_107_xml, declaration_177_draft, declaration_177_xml};
use crate::statements::EntityType;
use crate::tax_files::Request700;
use crate::xml::{self, Node, Writer};
use crate::{Error, Result};

const FORMS: &str = include_str!("../data/forms/forms.tsv");
/// The texts of the obligations in ANAF's form of declaration 100.
const OBLIGATIONS: &str = include_str!("../data/forms/D100-obligations.tsv");
/// ANAF has one form for the yearly statements of companies, whatever their size.
const STATEMENTS: &str = include_str!("../data/forms/bilant.xml");
const LAYOUTS: [(&str, &str); 17] = [
    ("D100", include_str!("../data/forms/D100.xml")),
    ("D101", include_str!("../data/forms/D101.xml")),
    ("D107", include_str!("../data/forms/D107.xml")),
    ("D112", include_str!("../data/forms/D112.xml")),
    ("D177", include_str!("../data/forms/D177.xml")),
    ("D205", include_str!("../data/forms/D205.xml")),
    ("D300", include_str!("../data/forms/D300.xml")),
    ("D301", include_str!("../data/forms/D301.xml")),
    ("D390", include_str!("../data/forms/D390.xml")),
    ("D392", include_str!("../data/forms/D392.xml")),
    ("D394", include_str!("../data/forms/D394.xml")),
    ("D398", include_str!("../data/forms/D398.xml")),
    ("D700", include_str!("../data/forms/D700.xml")),
    ("D710", include_str!("../data/forms/D710.xml")),
    ("S1002", STATEMENTS),
    ("S1003", STATEMENTS),
    ("S1005", STATEMENTS),
];

/// A form as ANAF publishes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub kind: &'static str,
    first: Month,
    last: Option<Month>,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// What stands in the folder of a declaration, beside the form of ANAF.
#[derive(Debug, Clone)]
pub struct Filled {
    pub form: &'static Form,
    pub month: Month,
    /// The name that the form gets there, as `D300_98765438_2026_02.pdf`.
    pub form_name: String,
    /// The file that Adobe Reader opens, and its text.
    pub packet_name: String,
    pub packet: String,
    /// What has to be filled in or looked at in the form: all for which the official XML is
    /// refused, and where the form is known to go its own way.
    pub open: Vec<String>,
}

impl Filled {
    /// The official XML of the same declaration says what is still open in it.
    fn against<T>(mut self, official: Result<T>) -> Filled {
        match official {
            Ok(_) => {}
            Err(Error::Checks(list) | Error::Report(list)) => self.open.extend(list),
            Err(error) => self.open.push(error.to_string()),
        }
        self
    }

    fn look(mut self, at: &str) -> Filled {
        self.open.push(at.to_owned());
        self
    }
}

pub fn forms() -> &'static [Form] {
    static TABLE: OnceLock<Vec<Form>> = OnceLock::new();
    TABLE.get_or_init(|| {
        FORMS
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let mut fields = line.split('\t');
                Some(Form {
                    kind: fields.next()?,
                    first: fields.next()?.parse().ok()?,
                    last: match fields.next()? {
                        "" => None,
                        month => Some(month.parse().ok()?),
                    },
                    url: fields.next()?,
                    bytes: fields.next()?.parse().ok()?,
                    sha256: fields.next()?,
                })
            })
            .collect()
    })
}

/// The company as the forms take it: only the digits of its tax code.
fn bare(company: &Company) -> Company {
    Company {
        tax_code: digits(&company.tax_code),
        ..company.clone()
    }
}

impl Ledger {
    /// The rows are those of the screen, as for the official XML.
    pub fn form_100(&self, company: &Company, month: Month, rows: &[Obligation]) -> Result<Filled> {
        let company = &bare(company);
        let signer = self.payroll_settings()?.representative;
        let xml = declaration_100_draft(company, &signer, month, rows)?;
        let official = declaration_100_xml(company, &signer, month, rows);
        Ok(filled(&xml, company)?.against(official))
    }

    /// The return of a year that is over, or of the working one in December.
    pub fn form_101(
        &self,
        company: &Company,
        year: Option<i32>,
        rectifying: bool,
    ) -> Result<Filled> {
        let company = &bare(company);
        let signer = self.payroll_settings()?.representative;
        let mut declaration = self.declaration_101_of(year)?;
        declaration.rectifying = rectifying;
        let xml = declaration_101_draft(company, &signer, &declaration);
        let official = declaration_101_xml(company, &signer, &declaration);
        Ok(filled(&xml, company)?.against(official))
    }

    /// The sponsorships of the year.
    pub fn form_107(&self, company: &Company, year: Option<i32>) -> Result<Filled> {
        let company = &bare(company);
        let signer = self.payroll_settings()?.representative;
        let xml = self.declaration_107_for_form(company, &signer, year)?;
        let official = declaration_107_xml(company, &signer, &self.declaration_107(year)?);
        Ok(filled(&xml, company)?.against(official))
    }

    /// The form takes the declaration as it stands, with what was typed over it on its screen.
    pub fn form_112(&self, company: &Company, payroll: i64) -> Result<Filled> {
        let xml = self.declaration_112_form_data(company, payroll)?.xml;
        let filled = filled(&xml, company)?.against(self.declaration_112_copy(company, payroll));
        // Two boxes that the form computes in its own way. The validator of ANAF accepts both as
        // the official XML has them (DUKIntegrator, 2 January 2027).
        let root = xml::parse(xml.as_bytes())?;
        let parts = || root.children.iter().flat_map(|person| &person.children);
        let medical = parts().any(|p| !matches!(p.attribute("B3_7C"), "" | "0"));
        let lease = parts().any(|p| p.name == "asiguratE3" && p.attribute("E3_2") == LEASE);
        let mut filled = filled;
        if medical {
            filled = filled.look(
                "Concedii medicale: formularul calculează altfel rubrica B3_7C, suma indemnizațiilor. Comparați-o cu statul de salarii",
            );
        }
        if lease {
            filled = filled.look(
                "Arendă: formularul nu adună impozitul ei în totalul pe an al persoanei (secțiunea E)",
            );
        }
        Ok(filled)
    }

    /// The request to redirect the tax of a year.
    pub fn form_177(&self, company: &Company, year: Option<i32>) -> Result<Filled> {
        let company = &bare(company);
        let data = self.declaration_177(year)?;
        let signer = self.payroll_settings()?.representative;
        let official = declaration_177_xml(company, &signer, &data);
        Ok(filled(&declaration_177_draft(company, &data)?, company)?.against(official))
    }

    /// A rectifying return holds only the positions in `chosen`, when there is such a list.
    pub fn form_205(
        &self,
        company: &Company,
        year: i32,
        rectifying: bool,
        chosen: Option<&[i64]>,
    ) -> Result<Filled> {
        let (xml, official) = self.d205_for_form(company, year, rectifying, chosen)?;
        Ok(filled(&xml, company)?.against(official))
    }

    /// Only the names of who signs must be there: the form does not go without them.
    pub fn form_300(&self, company: &Company, month: Month) -> Result<Filled> {
        let declarant = self.declarant()?;
        if declarant.last_name.is_empty() || declarant.first_name.is_empty() {
            return Err(Error::Refused(
                "Completați datele declarantului în pagina „Alte informații”",
            ));
        }
        let draft = self.return_300_draft(company, month)?;
        let mut filled = filled(&draft.file.xml, company)?.against(draft.finished());
        if old_caen(&self.declaration_fields("300", &month.to_string())?) {
            to_old_caen(&mut filled);
        }
        Ok(filled)
    }

    /// It refuses only a VAT payer and a purchase that it cannot place; the names of who signs
    /// may be missing.
    pub fn form_301(&self, company: &Company, month: Month) -> Result<Filled> {
        let draft = self.declaration_301_draft(company, month)?;
        let mut filled = filled(&draft.file.xml, company)?.against(draft.finished());
        // The official file has no place for these two.
        let declarant = self.declarant()?;
        put(&mut filled, "text_telefon", &declarant.phone);
        put(&mut filled, "text_email", &declarant.email);
        Ok(filled)
    }

    pub fn form_390(&self, company: &Company, month: Month) -> Result<Filled> {
        let draft = self.declaration_390_draft(company, month)?;
        Ok(filled(&draft.file.xml, company)?.against(draft.finished()))
    }

    /// 392 A or B, by whether the company is registered for VAT.
    pub fn form_392(&self, company: &Company, year: Option<i32>) -> Result<Filled> {
        let contact = self.declarant()?;
        let more = [
            ("telefon1", contact.phone.as_str()),
            ("email1", contact.email.as_str()),
        ];
        let draft = self.declaration_392_draft(company, year, &more)?;
        Ok(filled(&draft.file.xml, company)?.against(draft.finished()))
    }

    /// Like the reference program, it asks for the signer, the telephone, the number ranges of
    /// sales and the representative, who is the declarant unless another is typed. A reverse
    /// charge without a product code is let through.
    pub fn form_394(&self, company: &Company, month: Month) -> Result<Filled> {
        let declarant = self.declarant()?;
        if declarant.last_name.is_empty() || declarant.first_name.is_empty() {
            return Err(Error::Refused(
                "Completați datele declarantului în pagina „Alte informații”",
            ));
        }
        if declarant.phone.is_empty() {
            return Err(Error::Refused(
                "Completați telefonul declarantului în pagina „Alte informații”",
            ));
        }
        let data = self.declaration_394(month)?;
        let typed = |name: &str| data.fields.get(name).is_some_and(|value| !value.is_empty());
        let allocated = typed("series_from") && typed("series_to")
            || self
                .number_ranges()?
                .iter()
                .any(|range| range.kind == NumberKind::Sale && range.year == month.year());
        if !allocated {
            return Err(Error::Refused(
                "Completați plaja de numere a facturilor emise în „Numere și serii”",
            ));
        }
        if declarant.function.is_empty() && !typed("rep_quality") {
            return Err(Error::Refused(
                "Completați calitatea reprezentantului sau funcția declarantului în pagina „Alte informații”",
            ));
        }
        // The file does not take them yet, and a form without them would be silently short.
        let mut taken = data.partners.iter().filter(|partner| partner.included);
        if taken.any(|p| p.documents.iter().any(|d| d.included && d.kind == "M")) {
            return Err(Error::Refused(
                "Facturile simplificate nu se pot declara încă în D394. Debifați-le",
            ));
        }
        let draft = self.declaration_394_draft(company, month)?;
        let mut filled = filled(&draft.file.xml, company)?.against(draft.finished());
        if old_caen(&data.fields) {
            to_old_caen(&mut filled);
        }
        Ok(filled)
    }

    /// The sales of the One Stop Shop. A sale in a currency without its ECB rate is refused,
    /// because the form would leave it out without a word.
    pub fn form_398(&self, company: &Company, month: Month) -> Result<Filled> {
        let lines = self.declaration_398(month)?.lines;
        let lacking = |l: &OssLine| l.included && (l.base_eur.is_none() || l.vat_eur.is_none());
        if lines.iter().any(lacking) {
            return Err(Error::Refused(
                "Completați cursul BCE al vânzărilor în valută în pagina declarației 398",
            ));
        }
        let draft = self.declaration_398_draft(company, month)?;
        let values = oss_values(&draft.file.xml, company)?;
        Ok(filled(&values, company)?
            .against(draft.finished())
            .look("Formularul calculează din nou TVA-ul fiecărui rând. Comparați totalul cu cel din ecranul declarației"))
    }

    /// Declaration 700 for a recorded change of the tax period, registration or regime.
    pub fn form_700(&self, company: &Company, request: &Request700) -> Result<Filled> {
        form_of_700(self.declaration_700_draft(company, request, true)?, company)
    }

    /// Declaration 700 from the page of the yearly turnover: the VAT period stays the quarter.
    pub fn form_700_of_year(
        &self,
        company: &Company,
        year: Option<i32>,
        today: NaiveDate,
    ) -> Result<Filled> {
        let data = self.year_values(year)?;
        let turnover = data.fields.iter().find(|field| field.key == "turnover");
        let next = Month::new(data.year + 1, 1)?.first_day();
        let change = FiscalChange {
            id: 0,
            kind: "vat".to_owned(),
            value: "quarterly".to_owned(),
            effective: next,
            note: String::new(),
        };
        let request = Request700 {
            change: 0,
            reason: "quarter".to_owned(),
            date: Some(today.max(next)),
            turnover: turnover.and_then(|field| field.value.trim().parse().ok()),
            turnover_now: None,
            from: None,
            to: None,
            event: None,
            profit_period: String::new(),
        };
        form_of_700(self.draft_700(company, &change, &request, true)?, company)
    }

    /// The correction of declaration 100 fills the same form, with the amounts declared before
    /// beside the right ones.
    pub fn form_710(&self, company: &Company, month: Month, rows: &[Correction]) -> Result<Filled> {
        let company = &bare(company);
        let signer = self.payroll_settings()?.representative;
        let xml = declaration_710_draft(company, &signer, month, rows)?;
        let official = declaration_710_xml(company, &signer, month, rows);
        Ok(filled(&xml, company)?.against(official))
    }

    /// The yearly statements. As the reference program, the form needs the county and the name of
    /// who prepared them; what else is missing or does not add up can be settled in it.
    pub fn form_statements(
        &self,
        company: &Company,
        end: NaiveDate,
        entity: Option<EntityType>,
    ) -> Result<Filled> {
        if county(&company.county).is_none() {
            return Err(Error::Refused("Alegeți județul societății"));
        }
        if self.general_data()?.prepared_by.trim().is_empty() {
            return Err(Error::Refused(
                "Completați numele celui care a întocmit în „Informații generale”",
            ));
        }
        let draft = self.statement_draft(company, end, entity)?;
        Ok(filled(&draft.file.xml, company)?.against(draft.finished()))
    }
}

/// The member states as the list of the supplies in form 398 saves them.
const STATES: [(&str, &str); 28] = [
    ("AT", "040"),
    ("BE", "056"),
    ("BG", "100"),
    ("CY", "196"),
    ("CZ", "203"),
    ("DE", "276"),
    ("DK", "208"),
    ("EE", "233"),
    ("EL", "300"),
    ("ES", "724"),
    ("FI", "246"),
    ("FR", "250"),
    ("HR", "191"),
    ("HU", "348"),
    ("IE", "372"),
    ("IT", "380"),
    ("LT", "440"),
    ("LU", "442"),
    ("LV", "428"),
    ("MT", "470"),
    ("NL", "528"),
    ("PL", "616"),
    ("PT", "620"),
    ("RO", "642"),
    ("SE", "752"),
    ("SI", "705"),
    ("SK", "703"),
    ("XI", "753"),
];

/// The file of 398 with its values as the lists of the form save them: a member state as its
/// number, a rate without zeros at its end, the kind of rate as a letter. The supplies stand
/// beside each other, each with its state.
fn oss_values(declaration: &str, company: &Company) -> Result<String> {
    let root = xml::parse(declaration.as_bytes())?;
    // A state that the list does not have stays to be chosen in the form.
    let number = |state: &str| {
        let found = STATES.iter().find(|(code, _)| *code == state);
        found.map_or("", |(_, number)| number)
    };
    // The list of the corrections saves Northern Ireland otherwise, and has Great Britain.
    let corrected = |state: &str| match state {
        "XI" => "827",
        "GB" => "826",
        _ => number(state),
    };
    let short = |rate: &str| match rate.split_once('.') {
        Some(_) => rate.trim_end_matches('0').trim_end_matches('.').to_owned(),
        None => rate.to_owned(),
    };
    let mut head = root.attributes.clone();
    let nil = root.attribute("nil_vat_return") == "1";
    head.extend([
        ("cui".to_owned(), digits(&company.tax_code)),
        ("code".to_owned(), digits(root.attribute("vat_id_no"))),
        ("operations".to_owned(), u8::from(!nil).to_string()),
    ]);
    let mut w = Writer::new();
    w.open("d398", &head);
    for state in root.all("MS") {
        for supply in state.all("SUPPLY") {
            let standard = supply.attribute("vat_rate_type") == "1";
            w.empty(
                "SUPPLY",
                &[
                    ("state", number(state.attribute("mscon_state")).to_owned()),
                    ("supply_type", supply.attribute("supply_type").to_owned()),
                    ("rate_type", if standard { "S" } else { "R" }.to_owned()),
                    ("rate", short(supply.attribute("vat_rate"))),
                    ("amount", supply.attribute("taxable_amount").to_owned()),
                    ("vat", supply.attribute("vat_amount").to_owned()),
                ],
            );
        }
    }
    for correction in root.all("CORRECTION") {
        let state = correction.attribute("mscon_state_correction");
        let of = |name: &str| correction.attribute(name).to_owned();
        w.empty(
            "CORRECTION",
            &[
                ("state", corrected(state).to_owned()),
                ("month", of("vat_return_correction_period")),
                ("year", of("year")),
                ("vat", of("vat_amount_correction")),
            ],
        );
    }
    Ok(w.finish())
}

/// The kind of a person who gets a rent for land, in section E of declaration 112.
const LEASE: &str = "26";

/// The program does not know whether a firm outside keeps the books, which the form asks.
fn form_of_700(draft: Draft, company: &Company) -> Result<Filled> {
    Ok(filled(&draft.file.xml, company)?
        .against(draft.finished())
        .look("Punctul IV.1: este bifat că nu aveți contract de servicii contabile. Dacă aveți, bifați „DA”"))
}

fn old_caen(fields: &Fields) -> bool {
    fields.get("caen_old").is_some_and(|value| value == "1")
}

/// `CAEN vechi` has a list of its own in the form, with the classes of Rev.2.
fn to_old_caen(filled: &mut Filled) {
    filled.packet = filled
        .packet
        .replace("<caen1>", "<caen>")
        .replace("</caen1>", "</caen>");
}

/// Writes a value into an element that the layout leaves empty.
fn put(filled: &mut Filled, element: &str, value: &str) {
    let empty = format!("<{element}></{element}>");
    let value = quick_xml::escape::escape(value);
    let full = format!("<{element}>{value}</{element}>");
    filled.packet = filled.packet.replacen(&empty, &full, 1);
}

/// The form for a declaration, filled from its official XML.
fn filled(declaration: &str, company: &Company) -> Result<Filled> {
    let kind = kind_of(declaration).ok_or_else(|| wrong("declarația nu este cunoscută"))?;
    let root = xml::parse(declaration.as_bytes())?;
    let month = month_of(&root)?;
    let form = forms()
        .iter()
        .find(|f| f.kind == kind && f.first <= month && f.last.is_none_or(|last| month <= last))
        .ok_or_else(|| {
            Error::NoForm(format!(
                "Programul nu are formularul ANAF al declarației {} pentru {}",
                kind.trim_start_matches(['D', 'S']),
                month.first_day().format("%m.%Y")
            ))
        })?;
    let layout = LAYOUTS.iter().find(|(name, _)| *name == kind);
    let (_, layout) = layout.ok_or_else(|| wrong(&kind))?;
    // Declaration 112 names its payer in an element of its own.
    let payer = root.child("angajator").map_or("", |p| p.attribute("cif"));
    let code = [root.attribute("cui"), root.attribute("cif"), payer];
    let code = code.into_iter().find(|c| !c.is_empty()).unwrap_or_default();
    if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(wrong("codul fiscal"));
    }
    // The form of the correction is that of declaration 100, and goes by its name.
    let shown = if kind == "D710" { "D100" } else { &kind };
    let form_name = format!("{shown}_{code}_{}.pdf", month.first_day().format("%Y_%m"));
    let data = fill(layout, declaration, company)?;
    Ok(Filled {
        form,
        month,
        packet_name: format!("{shown}.xdp"),
        packet: packet(&data, &form_name),
        form_name,
        open: Vec::new(),
    })
}

fn month_of(root: &Node) -> Result<Month> {
    let number = |names: [&str; 2]| {
        let found = names.map(|name| root.attribute(name));
        found.into_iter().find_map(|text| text.parse::<u32>().ok())
    };
    let year = number(["an", "an_r"]).and_then(|y| i32::try_from(y).ok());
    let (Some(year), Some(month)) = (year, number(["luna", "luna_r"])) else {
        return Err(wrong("perioada"));
    };
    Month::new(year, month)
}

/// What the values of a layout come from.
struct Source<'a> {
    root: &'a Node,
    company: &'a Company,
}

/// The element of the declaration in hand, its place among its like, and the element that
/// holds them.
#[derive(Clone, Copy)]
struct Hand<'a> {
    node: &'a Node,
    place: usize,
    holder: &'a Node,
}

fn wrong(what: &str) -> Error {
    Error::Invalid(format!("Formularul ANAF nu poate fi completat: {what}"))
}

/// The data of a form, from the official XML of the declaration.
pub(crate) fn fill(layout: &str, declaration: &str, company: &Company) -> Result<String> {
    let layout = xml::parse(layout.as_bytes())?;
    let root = xml::parse(declaration.as_bytes())?;
    let source = Source {
        root: &root,
        company,
    };
    let hand = Hand {
        node: &root,
        place: 1,
        holder: &root,
    };
    let mut out = String::new();
    source.element(&layout, hand, &mut out)?;
    Ok(out)
}

impl Source<'_> {
    fn element(&self, layout: &Node, hand: Hand<'_>, out: &mut String) -> Result<()> {
        let from = layout.attribute("from");
        if !from.is_empty() && month_of(self.root)? < from.parse()? {
            return Ok(());
        }
        if self.left_out(layout.attribute("when"), hand)? {
            return Ok(());
        }
        let name = &layout.name;
        out.push_str(&format!("<{name}>"));
        if layout.children.is_empty() {
            let of = layout.attribute("sum");
            let value = if of.is_empty() {
                self.value(layout.text.trim(), hand)?
            } else {
                self.sum(layout.text.trim(), of, hand)?
            };
            out.push_str(&quick_xml::escape::escape(value.as_str()));
        }
        for child in &layout.children {
            let each = child.attribute("each");
            if each.is_empty() {
                self.element(child, hand, out)?;
                continue;
            }
            let (holder, found) = self.matching(hand.node, hand.node, each)?;
            if found.is_empty() && !child.attribute("always").is_empty() {
                let none = Node::default();
                let hand = Hand {
                    node: &none,
                    place: 1,
                    holder,
                };
                self.element(child, hand, out)?;
            }
            for (at, node) in found.into_iter().enumerate() {
                let hand = Hand {
                    node,
                    place: at + 1,
                    holder,
                };
                self.element(child, hand, out)?;
            }
        }
        out.push_str(&format!("</{name}>"));
        Ok(())
    }

    /// `when="rule"` leaves out what is missing or zero, `when="rule=08"` what is not that value.
    /// An `=` that belongs to a change or to a filter on the way is not a comparison.
    fn left_out(&self, when: &str, hand: Hand<'_>) -> Result<bool> {
        let compared =
            comparison(when).filter(|(rule, side, _)| !rule.contains('|') && !side.contains(']'));
        Ok(match compared {
            Some((rule, side, same)) => {
                (self.value(rule, hand)? == self.wanted(side, hand.node)?) != same
            }
            None => !when.is_empty() && matches!(self.value(when, hand)?.as_str(), "" | "0"),
        })
    }

    /// A value in whole lei, added over the elements that `sum` names.
    fn sum(&self, rule: &str, of: &str, hand: Hand<'_>) -> Result<String> {
        let mut total = 0_i64;
        let (holder, found) = self.matching(hand.node, hand.node, of)?;
        for (at, node) in found.into_iter().enumerate() {
            let hand = Hand {
                node,
                place: at + 1,
                holder,
            };
            let value = self.value(rule, hand)?;
            if !value.is_empty() {
                total = value
                    .parse()
                    .ok()
                    .and_then(|v| total.checked_add(v))
                    .ok_or_else(|| wrong(of))?;
            }
        }
        Ok(total.to_string())
    }

    fn value(&self, rule: &str, hand: Hand<'_>) -> Result<String> {
        let mut parts = rule.split(" | ");
        let from = parts.next().unwrap_or_default();
        let mut value = if let Some(path) = from.strip_prefix("@#") {
            let (name, attribute) = path.split_once('/').ok_or_else(|| wrong(path))?;
            let mut like = hand.holder.children.iter().filter(|c| c.name == name);
            let beside = like.nth(hand.place - 1);
            beside
                .map_or("", |node| node.attribute(attribute))
                .to_owned()
        } else if let Some(path) = from.strip_prefix('@') {
            self.attribute(path, hand.node)?.to_owned()
        } else if let Some(part) = from.strip_prefix("company.") {
            self.of_company(part)?
        } else if from == "#" {
            hand.place.to_string()
        } else if from == "d100.obligation" {
            let of = |name| hand.node.attribute(name);
            obligation_text(of("cod_oblig"), of("scadenta")).to_owned()
        } else {
            from.to_owned()
        };
        for change in parts {
            value = match change.split_once(' ').unwrap_or((change, "")) {
                ("else", other) if value.is_empty() => other.to_owned(),
                ("else", _) => value,
                ("then", other) if !value.is_empty() => other.to_owned(),
                ("then", _) => value,
                ("less", other) => above(&value, &self.value(other, hand)?),
                ("two", "") => format!("{value:0>2}"),
                ("slashes", "") => value.replace('.', "/"),
                ("iso", "") => iso(&value),
                ("dmy", "") if value.is_empty() => value,
                ("dmy", "") => NaiveDate::parse_from_str(&value, "%d%m%y")
                    .map_err(|_| wrong(&value))?
                    .format("%d.%m.%Y")
                    .to_string(),
                ("flag", "") if matches!(value.as_str(), "" | "0") => "0".to_owned(),
                ("flag", "") => "1".to_owned(),
                ("as", table) => {
                    let mut said = String::new();
                    for pair in table.split_whitespace() {
                        let (from, to) = pair.split_once('=').ok_or_else(|| wrong(change))?;
                        if from == value {
                            to.clone_into(&mut said);
                        }
                    }
                    said
                }
                ("if", condition) => {
                    let mut words = condition.split_whitespace();
                    let name = words.next().ok_or_else(|| wrong(change))?;
                    if words.any(|word| self.root.attribute(name) == word) {
                        value
                    } else {
                        String::new()
                    }
                }
                _ => return Err(wrong(change)),
            };
        }
        Ok(value)
    }

    fn attribute<'n>(&'n self, path: &str, hand: &'n Node) -> Result<&'n str> {
        let (mut node, mut path) = match path.strip_prefix('/') {
            Some(rest) => (self.root, rest),
            None => (hand, path),
        };
        while let Some((step, rest)) = path.split_once('/') {
            let found = match step.split_once('[') {
                Some((name, only)) => {
                    let only = only.strip_suffix(']').ok_or_else(|| wrong(step))?;
                    self.matching(node, hand, &format!("{name} {only}"))?
                }
                None => self.matching(node, hand, step)?,
            };
            match found.1.first() {
                Some(first) => node = first,
                None => return Ok(""),
            }
            path = rest;
        }
        if path.contains('[') {
            return Err(wrong(path));
        }
        Ok(node.attribute(path))
    }

    /// The right side of a comparison: a text, or an attribute as the source `@name` reads it.
    fn wanted<'n>(&'n self, side: &'n str, hand: &'n Node) -> Result<&'n str> {
        match side.strip_prefix('@') {
            Some(path) => self.attribute(path, hand),
            None => Ok(side),
        }
    }

    /// The elements that `each` names, as `way/name key=value`, and the element that holds them. The
    /// way starts at `at`, or at the root when it begins with `/`.
    fn matching<'n>(
        &'n self,
        at: &'n Node,
        hand: &Node,
        each: &str,
    ) -> Result<(&'n Node, Vec<&'n Node>)> {
        if each.contains('[') {
            return Err(wrong(each));
        }
        let mut words = each.split_whitespace();
        let name = words.next().ok_or_else(|| wrong("each"))?;
        // The attribute, its value, and whether it must be that value or any other.
        let only: Vec<(&str, &str, bool)> = words
            .map(|word| {
                let (key, side, same) = comparison(word).ok_or_else(|| wrong(word))?;
                Ok((key, self.wanted(side, hand)?, same))
            })
            .collect::<Result<_>>()?;
        let (start, name) = match name.strip_prefix('/') {
            Some(rest) => (self.root, rest),
            None => (at, name),
        };
        let (way, name) = name.rsplit_once('/').unwrap_or(("", name));
        let from = if way.is_empty() {
            Some(start)
        } else {
            start.at(way)
        };
        let found = from
            .into_iter()
            .flat_map(|node| node.children.iter().filter(|child| child.name == name))
            .filter(|child| {
                only.iter()
                    .all(|(key, value, same)| (child.attribute(key) == *value) == *same)
            })
            .collect();
        Ok((from.unwrap_or(at), found))
    }

    fn of_company(&self, part: &str) -> Result<String> {
        let company = self.company;
        Ok(match part {
            // The street and what follows it, in one line.
            "address" => company.address.trim().to_owned(),
            "city" => company.city.trim().to_owned(),
            "street" => company.street.trim().to_owned(),
            "number" => company.number.trim().to_owned(),
            "block" => company.block.trim().to_owned(),
            "staircase" => company.staircase.trim().to_owned(),
            "floor" => company.floor.trim().to_owned(),
            "apartment" => company.apartment.trim().to_owned(),
            "trade_register" => company.trade_register.trim().to_owned(),
            "caen" => company.caen.trim().to_owned(),
            "county" => company.county.trim().to_owned(),
            // The lists of the forms have the numbers that stand in a personal code.
            "county_number" => county(&company.county)
                .map(|county| county.number.to_string())
                .unwrap_or_default(),
            // The street, or the whole address where it is not split into its parts.
            "seat_street" => match company.street.trim() {
                "" => company.address.trim().to_owned(),
                street => street.to_owned(),
            },
            // Only Bucharest has sectors.
            "sector" => county(&company.county)
                .filter(|county| county.code == "B")
                .and_then(|_| sector(&[&company.city, &company.street, &company.address]))
                .map(|sector| sector.to_string())
                .unwrap_or_default(),
            _ => return Err(wrong(part)),
        })
    }
}

/// What an amount has above another one, never below zero. A missing amount stays missing.
fn above(amount: &str, other: &str) -> String {
    let other = other.parse::<i64>().unwrap_or(0);
    amount.parse::<i64>().map_or_else(
        |_| String::new(),
        |amount| amount.saturating_sub(other).max(0).to_string(),
    )
}

/// `31.01.2026` of a declaration as a date field of a form keeps it. Anything else stays.
fn iso(date: &str) -> String {
    NaiveDate::parse_from_str(date, "%d.%m.%Y").map_or_else(
        |_| date.to_owned(),
        |day| day.format("%Y-%m-%d").to_string(),
    )
}

/// The text of an obligation due on a day written as `25.02.2027`; empty when the list of the
/// form splits the code in two and the books do not say which is meant.
fn obligation_text(code: &str, due: &str) -> &'static str {
    let mut lines = OBLIGATIONS.lines().filter(|line| !line.starts_with('#'));
    lines
        .find_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let (of, day, text) = (fields.next()?, fields.next()?, fields.next()?);
            (of == code && due.starts_with(day)).then_some(text)
        })
        .unwrap_or_default()
}

/// The two sides of `left=right` or `left!=right`, and whether they must be equal.
fn comparison(word: &str) -> Option<(&str, &str, bool)> {
    let (left, right) = word.rsplit_once('=')?;
    Some(match left.strip_suffix('!') {
        Some(left) => (left, right, false),
        None => (left, right, true),
    })
}

/// The file that Adobe Reader opens: the data, and the name of the form beside it.
pub(crate) fn packet(data: &str, form: &str) -> String {
    let form = quick_xml::escape::escape(form);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <?xfa generator=\"XFA2_4\" APIVersion=\"3.3.10270.0\"?>\
         <xdp:xdp xmlns:xdp=\"http://ns.adobe.com/xdp/\">\
         <xfa:datasets xmlns:xfa=\"http://www.xfa.org/schema/xfa-data/1.0/\"><xfa:data>\n\
         {data}\n\
         </xfa:data></xfa:datasets>\
         <pdf href=\"{form}\" xmlns=\"http://ns.adobe.com/xdp/pdf/\"/></xdp:xdp>"
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const DECLARATION: &str = r#"<d luna="3" den="A &amp; B SRL" zi="12.03.2026"><rezumat baza="0"/>
        <op tip="L" suma="5"/><op tip="A" suma="7"/><op tip="L" suma="9"/></d>"#;

    fn company() -> Company {
        Company {
            street: " Exemplului ".to_owned(),
            county: "Cluj".to_owned(),
            ..Company::default()
        }
    }

    fn filled(layout: &str) -> String {
        fill(layout, DECLARATION, &company()).unwrap()
    }

    #[test]
    fn each_field_gets_its_value() {
        assert_eq!(
            filled(
                "<f><m>@luna | two</m><n>@den</n><z>@zi | slashes</z><t>RO</t><x>@nu</x><y>@nu | else 0</y></f>"
            ),
            "<f><m>03</m><n>A &amp; B SRL</n><z>12/03/2026</z><t>RO</t><x></x><y>0</y></f>"
        );
        assert_eq!(
            filled("<f><i>@zi | iso</i><j>@nu | iso</j></f>"),
            "<f><i>2026-03-12</i><j></j></f>"
        );
        assert_eq!(
            filled("<f><s>company.street</s><j>company.county_number</j><b>@rezumat/baza</b></f>"),
            "<f><s>Exemplului</s><j>12</j><b>0</b></f>"
        );
    }

    #[test]
    fn a_short_date_gets_points_and_a_flag_says_whether_there_is_a_value() {
        let packet = fill(
            "<f><d>@s | dmy</d><n>@x | dmy</n><a>@s | flag</a><b>@x | flag</b><c>@z | flag</c></f>",
            r#"<d s="250627" z="0"/>"#,
            &company(),
        )
        .unwrap();
        assert_eq!(
            packet,
            "<f><d>25.06.2027</d><n></n><a>1</a><b>0</b><c>0</c></f>"
        );
        assert!(fill("<f>@s | dmy</f>", r#"<d s="2506"/>"#, &company()).is_err());
    }

    #[test]
    fn an_element_stands_once_for_each_of_its_like() {
        assert_eq!(
            filled(r##"<f><o each="op tip=L"><i>#</i><s>@suma</s><m>@/luna</m></o></f>"##),
            "<f><o><i>1</i><s>5</s><m>3</m></o><o><i>2</i><s>9</s><m>3</m></o></f>"
        );
        assert_eq!(
            filled(r#"<f><a when="@rezumat/baza">1</a><b when="@luna">1</b></f>"#),
            "<f><b>1</b></f>"
        );
    }

    #[test]
    fn a_sum_is_over_the_elements_that_it_names() {
        assert_eq!(
            filled(
                r#"<f><l sum="op tip=L">@suma</l><o sum="op tip!=L">@suma</o><n sum="op tip!=L tip!=A">@suma</n></f>"#
            ),
            "<f><l>14</l><o>7</o><n>0</n></f>"
        );
        assert!(fill(r#"<f><l sum="op">@tip</l></f>"#, DECLARATION, &company()).is_err());
    }

    /// The form reads the code of an obligation from the characters 6 - 8 of its text, so every
    /// obligation of the program that can be declared in 2026 needs one with its code there.
    #[test]
    fn every_obligation_of_2026_has_its_text_in_the_form() {
        // The list splits the cost-volume contracts in two, and the books do not say which.
        const CHOSEN_IN_THE_FORM: [&str; 1] = ["455"];
        let list = include_str!("../data/d100-obligations.tsv");
        let mut seen = 0;
        for line in list.lines().filter(|l| !l.starts_with('#')) {
            let fields: Vec<&str> = line.split('\t').collect();
            let (code, since, until) = (fields[0], fields[3], fields[4]);
            if (!since.is_empty() && since > "2026-12") || (!until.is_empty() && until < "2026-01")
            {
                continue;
            }
            seen += 1;
            // The two days that tell the halves of a split code apart, and any other one.
            for due in ["25.04.2026", "30.06.2026", "31.03.2027"] {
                let text = obligation_text(code, due);
                if CHOSEN_IN_THE_FORM.contains(&code) {
                    assert_eq!(text, "", "{code}");
                } else if code != "701" || due == "30.06.2026" {
                    assert_eq!(text.get(5..8), Some(code), "{code} {due}");
                }
            }
        }
        assert!(seen > 100, "{seen}");
        // The micro tax of 2026 has the rate of 1%, which the form reads from its text.
        assert_eq!(obligation_text("121", "25.01.2027").get(54..55), Some("1"));
        assert!(obligation_text("754", "31.03.2026").starts_with("075.(7542)"));
        assert!(obligation_text("754", "25.03.2026").starts_with("075.(7541)"));
    }

    #[test]
    fn the_lines_of_a_group_are_found_in_the_root() {
        let declaration = r#"<d><kind k="8"/><kind k="9"/><line k="9" n="a"/><line k="8" n="b"/><line k="9" n="c"/></d>"#;
        let layout = r##"<f><g each="kind"><t when="@k=8">eight</t><t when="@k=9">nine</t><l each="/line k=@k"><i>#</i><n>@n</n></l></g></f>"##;
        assert_eq!(
            fill(layout, declaration, &company()).unwrap(),
            "<f><g><t>eight</t><l><i>1</i><n>b</n></l></g>\
             <g><t>nine</t><l><i>1</i><n>a</n></l><l><i>2</i><n>c</n></l></g></f>"
        );
    }

    #[test]
    fn a_way_can_ask_for_an_attribute_on_its_way() {
        assert_eq!(
            filled(
                "<f><a>@op[tip=A]/suma</a><b>@op[tip=L]/suma</b><c>@op[tip=Z]/suma | else 0</c></f>"
            ),
            "<f><a>7</a><b>5</b><c>0</c></f>"
        );
    }

    #[test]
    fn a_value_that_is_there_can_stand_for_another() {
        assert_eq!(
            filled(
                "<f><a>@luna | then 2 | else 0</a><b>@nu | then 2 | else 0</b><c>@nu | then 2</c></f>"
            ),
            "<f><a>2</a><b>0</b><c></c></f>"
        );
    }

    #[test]
    fn a_date_can_stand_as_the_form_keeps_it() {
        assert_eq!(
            filled("<f><d>@zi | iso</d><t>@den | iso</t><n>@nu | iso</n></f>"),
            "<f><d>2026-03-12</d><t>A &amp; B SRL</t><n></n></f>"
        );
    }

    #[test]
    fn what_is_left_above_another_amount_is_never_below_zero() {
        assert_eq!(
            filled(
                "<f><a>@luna | less @rezumat/baza</a><b>@luna | less 5</b><c>@nu | less @luna</c></f>"
            ),
            "<f><a>3</a><b>0</b><c></c></f>"
        );
    }

    #[test]
    fn a_value_can_come_from_the_element_at_the_same_place_beside() {
        let two = r#"<d><p><b n="1"/><e v="5"/><b n="2"/><e v="7"/></p></d>"#;
        let layout = r##"<f><p each="p"><b each="b"><n>@n</n><v>@#e/v</v></b></p></f>"##;
        assert_eq!(
            fill(layout, two, &company()).unwrap(),
            "<f><p><b><n>1</n><v>5</v></b><b><n>2</n><v>7</v></b></p></f>"
        );
    }

    #[test]
    fn an_element_can_stand_once_when_there_is_none_of_its_like() {
        assert_eq!(
            filled(
                r#"<f><o each="op tip=P" always="1"><s>@suma | else 0</s></o><q each="op tip=P">1</q></f>"#
            ),
            "<f><o><s>0</s></o></f>"
        );
        assert_eq!(
            filled(r#"<f><o each="op tip=A" always="1"><s>@suma | else 0</s></o></f>"#),
            "<f><o><s>7</s></o></f>"
        );
    }

    #[test]
    fn an_element_of_a_later_form_waits_for_its_month() {
        let of = |month: &str| {
            let declaration = format!(r#"<d luna="{month}" an="2026"/>"#);
            let layout = r#"<f><a from="2026-07">1</a><b>2</b></f>"#;
            fill(layout, &declaration, &company()).unwrap()
        };
        assert_eq!(of("6"), "<f><b>2</b></f>");
        assert_eq!(of("7"), "<f><a>1</a><b>2</b></f>");
    }

    #[test]
    fn a_value_is_translated_and_kept_for_some_kinds_only() {
        assert_eq!(
            filled(
                "<f><a>@luna | as 3=III 4=IV</a><b>@luna | as 4=IV | else N</b>\
                 <c>@luna | if zi 12.03.2026 13.03.2026</c><d>@luna | if zi 13.03.2026</d></f>"
            ),
            "<f><a>III</a><b>N</b><c>3</c><d></d></f>"
        );
    }

    #[test]
    fn the_street_of_an_address_and_the_sector_of_bucharest() {
        let seat = |company: Company| {
            let layout = "<f><s>company.seat_street</s><n>company.sector</n></f>";
            fill(layout, DECLARATION, &company).unwrap()
        };
        let bucharest = Company {
            county: "București".to_owned(),
            address: "Str. Exemplu nr. 1, sector 3".to_owned(),
            ..Company::default()
        };
        assert_eq!(
            seat(bucharest.clone()),
            "<f><s>Str. Exemplu nr. 1, sector 3</s><n>3</n></f>"
        );
        let elsewhere = Company {
            county: "Cluj".to_owned(),
            street: "Exemplului".to_owned(),
            ..bucharest
        };
        assert_eq!(seat(elsewhere), "<f><s>Exemplului</s><n></n></f>");
    }

    #[test]
    fn a_condition_compares_and_leaves_the_equals_signs_of_changes_and_filters_alone() {
        assert_eq!(
            filled(
                "<f><a when='@luna=3'>a</a><b when='@luna!=3'>b</b><c when='@luna!=4'>c</c>\
                 <d when='@luna | as 3=1'>d</d><e when='@luna | as 4=1'>e</e>\
                 <g when='@op[tip=A]/suma'>g</g><h when='@op[tip=Z]/suma'>h</h>\
                 <i when='@op[tip=A]/suma=7'>i</i><j when='@op[tip!=L]/suma!=7'>j</j>\
                 <m when='@luna=@/luna'>m</m><k each='op tip=@/op/tip'>#</k>\
                 <l each='op' when='@tip=L'>#</l></f>"
            ),
            "<f><a>a</a><c>c</c><d>d</d><g>g</g><i>i</i><m>m</m><k>1</k><k>2</k><l>1</l><l>3</l></f>"
        );
    }

    #[test]
    fn a_rule_that_is_not_known_is_not_passed_over() {
        for layout in [
            "<f>@luna | as 3</f>",
            "<f>@luna | if</f>",
            "<f>@luna | tot</f>",
            "<f>company.telefon</f>",
            r#"<f><o each="op tip"/></f>"#,
            "<f><a>@op[tip]/suma</a></f>",
            "<f><a>@op[tip=L/suma</a></f>",
            "<f><a>@op[tip=L]</a></f>",
            r#"<f><o each="op[tip=L]/x"/></f>"#,
            r#"<f><o sum="op[tip=L]/x">@suma</o></f>"#,
            "<f>@#op</f>",
            r#"<f><a from="iulie">1</a></f>"#,
        ] {
            assert!(fill(layout, DECLARATION, &company()).is_err(), "{layout}");
        }
    }

    #[test]
    fn every_line_of_the_table_is_a_form_with_a_layout() {
        let lines = FORMS.lines().filter(|l| !l.starts_with('#')).count();
        assert_eq!(forms().len(), lines);
        for form in forms() {
            assert!(
                form.url
                    .starts_with("https://static.anaf.ro/static/10/Anaf/")
            );
            assert_eq!(form.sha256.len(), 64, "{}", form.url);
            assert!(LAYOUTS.iter().any(|(kind, _)| *kind == form.kind));
        }
    }

    /// ANAF changes a form in the middle of a year, and the month of the declaration decides.
    #[test]
    fn a_month_has_the_form_that_was_made_for_it() {
        let named = |kind: &str, month: &str| {
            let month: Month = month.parse().unwrap();
            let of = |f: &&Form| {
                f.kind == kind && f.first <= month && f.last.is_none_or(|last| month <= last)
            };
            let found: Vec<&str> = forms().iter().filter(of).map(|f| f.url).collect();
            assert!(found.len() < 2, "{kind} {month}: {found:?}");
            found.first().map(|url| url.rsplit('/').next().unwrap())
        };
        for (month, form) in [
            ("2025-07", None),
            ("2025-08", Some("D112_XML_2025_0825_191125.pdf")),
            ("2025-12", Some("D112_XML_2025_0825_191125.pdf")),
            ("2026-01", Some("D112_XML_2026_0126_250526.pdf")),
            ("2026-06", Some("D112_XML_2026_0126_250526.pdf")),
            ("2026-07", Some("D112_XML_2026_0726_070926.pdf")),
            ("2026-12", Some("D112_XML_2026_0726_070926.pdf")),
            ("2027-01", None),
        ] {
            assert_eq!(named("D112", month), form, "{month}");
        }
        assert_eq!(named("D300", "2025-12"), None);
        assert!(named("D300", "2026-01").is_some());
    }

    #[test]
    fn the_packet_names_the_form_beside_it() {
        let packet = packet("<form1><a>1</a></form1>", "D300_1_2026_02.pdf");
        let read = xml::parse(packet.as_bytes()).unwrap();
        assert_eq!(read.value("datasets/data/form1/a"), "1");
        let form = read.child("pdf").unwrap();
        assert_eq!(form.attribute("href"), "D300_1_2026_02.pdf");
    }
}
