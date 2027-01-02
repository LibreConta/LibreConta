//! The file of the annual statements for ANAF: S1002, S1003 or S1005, by the size of the
//! entity. Structure: structura_SC_1225_270126.pdf, schemas s1002, s1003 and s1005 of 2026.

use chrono::{Datelike, NaiveDate};

use super::{EntityType, FormCode, ORDER, ORDER_YEAR, Statement};
use crate::company::Company;
use crate::declaration::{Draft, XmlFile};
use crate::fiscal::{county, digits};
use crate::ledger::Ledger;
use crate::xml::Writer;
use crate::{Error, Result};

/// The fields that only this file needs are kept under this form and the year.
pub const FIELDS: &str = "statements";

/// The forms of ownership of the structure document.
const OWNERSHIP: [&str; 27] = [
    "11", "12", "13", "14", "15", "16", "21", "22", "23", "24", "25", "26", "27", "28", "29", "31",
    "32", "33", "34", "35", "36", "37", "41", "42", "43", "44", "50",
];
const CAPACITIES: [&str; 5] = ["11", "12", "13", "21", "22"];

impl Ledger {
    pub fn statement_xml(
        &self,
        company: &Company,
        end: NaiveDate,
        entity: Option<EntityType>,
    ) -> Result<XmlFile> {
        self.statement_draft(company, end, entity)?.finished()
    }

    pub(crate) fn statement_draft(
        &self,
        company: &Company,
        end: NaiveDate,
        entity: Option<EntityType>,
    ) -> Result<Draft> {
        if end != NaiveDate::from_ymd_opt(ORDER_YEAR, 12, 31).ok_or(Error::InvalidPeriod)? {
            return Err(Error::Rule(format!(
                "Fișierul pentru ANAF se face numai pentru 31.12.{ORDER_YEAR}, după {ORDER}. \
                 Schema altui an apare odată cu ordinul lui."
            )));
        }
        let statement = self.statement(end, entity)?;
        let general = self.general_data()?;
        let fields = self.declaration_fields(FIELDS, &end.year().to_string())?;
        let field = |name: &str| fields.get(name).map_or("", |v| v.trim());
        let ticked = |name: &str| if field(name) == "1" { "1" } else { "0" };
        let mut problems: Vec<String> = Vec::new();
        let mut need = |ok: bool, message: &str| {
            if !ok {
                problems.push(message.to_owned());
            }
        };

        let cui = digits(&company.tax_code);
        need(
            (2..=10).contains(&cui.len()),
            "Codul fiscal al societății nu este un CUI",
        );
        let place = county(&company.county);
        need(place.is_some(), "Alegeți județul societății");
        let seat = place.map_or(0, |c| c.number).to_string();
        need(
            !company.trade_register.trim().is_empty(),
            "Completați numărul din registrul comerțului",
        );
        let caen = company.caen.trim();
        let effective = match general.caen_effective.trim() {
            "" => caen,
            own => own,
        };
        for code in [caen, effective] {
            need(
                code.len() == 4 && code.chars().all(|c| c.is_ascii_digit()),
                "Codul CAEN trebuie să aibă patru cifre",
            );
        }
        let ownership = general.ownership.trim();
        need(
            OWNERSHIP.contains(&ownership),
            "Alegeți forma de proprietate în Informații generale",
        );
        need(
            !general.administrator.trim().is_empty(),
            "Completați numele administratorului",
        );
        need(
            !general.prepared_by.trim().is_empty(),
            "Completați numele celui care a întocmit",
        );
        let capacity = general.capacity.trim();
        need(
            CAPACITIES.contains(&capacity),
            "Alegeți calitatea celui care a întocmit",
        );
        let outside = matches!(capacity, "21" | "22");
        let author = digits(field("author_code"));
        need(
            !outside || !author.is_empty(),
            "Completați codul fiscal al celui care a întocmit (membru CECCAR)",
        );
        need(
            field("approved") == "1",
            "Bifați că situațiile financiare au fost aprobate potrivit legii",
        );
        let audit = field("audit");
        need(
            !matches!(audit, "1" | "2") || !field("auditor").is_empty(),
            "Completați numele auditorului",
        );
        let lei_code = field("lei_code");
        need(
            lei_code.is_empty() || lei_code.len() == 20,
            "Codul LEI are 20 de caractere",
        );
        problems.dedup();

        let short = statement.entity != EntityType::Large;
        let (code, kind) = match statement.entity {
            EntityType::Large => ("1002", "BL"),
            EntityType::Small => ("1003", "BS"),
            EntityType::Micro => ("1005", "UU"),
        };
        let balance = |row: &str| statement.form(FormCode::F10).value(row, 1);
        let (capital, subscribed, own) = if short {
            (
                balance("029"),
                balance("030") + balance("031"),
                balance("046"),
            )
        } else {
            (
                balance("085"),
                balance("080") + balance("081"),
                balance("100"),
            )
        };
        let large_office = ticked("large_taxpayer");
        let text = |value: &str, most: usize| value.trim().chars().take(most).collect::<String>();
        let mut head: Vec<(&str, String)> = vec![
            ("xmlns", format!("mfp:anaf:dgti:s{code}:declaratie:v15")),
            ("luna", "12".to_owned()),
            ("an", end.year().to_string()),
            ("cui", cui.clone()),
            ("den", text(&company.name, 50)),
            ("adresa", text(&address(company), 200)),
            ("telefon", text(&general.phone, 15)),
            ("regCom", text(&company.trade_register, 18)),
            ("caen", caen.to_owned()),
            ("caenE", effective.to_owned()),
            ("bifa_aprob", "1".to_owned()),
            (
                "AN_CAEN",
                if field("caen_year") == "2024" {
                    "2024"
                } else {
                    "2025"
                }
                .to_owned(),
            ),
            ("bifaMC", large_office.to_owned()),
            ("bifaDD", ticked("branch").to_owned()),
            ("bifaGG", ticked("interest_group").to_owned()),
            (
                "bifaAA",
                if own * 2 < subscribed { "1" } else { "0" }.to_owned(),
            ),
            ("bifa_art27", "0".to_owned()),
            ("tipBIL", kind.to_owned()),
            (
                "interes_public",
                if statement.entity == EntityType::Micro {
                    "0"
                } else {
                    ticked("public_interest")
                }
                .to_owned(),
            ),
            ("codTT", seat.clone()),
            (
                "codJJ",
                if large_office == "1" {
                    "41".to_owned()
                } else {
                    seat
                },
            ),
            ("codPP", ownership.to_owned()),
            ("codLEI", lei_code.to_owned()),
            ("nume_admin", text(&general.administrator, 75)),
            ("nume_intocmit", text(&general.prepared_by, 75)),
            ("calit_intocmit", capacity.to_owned()),
            ("nri_intocmit", text(&general.professional_number, 15)),
            ("cif_intocmit", if outside { author } else { String::new() }),
            (
                "d_audit",
                if matches!(audit, "1" | "2" | "3") {
                    audit
                } else {
                    ""
                }
                .to_owned(),
            ),
            (
                "d_audit_intern",
                if audit == "1" && field("internal_audit") == "1" {
                    "1"
                } else {
                    ""
                }
                .to_owned(),
            ),
            ("totalPlata_A", capital.to_string()),
        ];
        if matches!(audit, "1" | "2") {
            head.push(("den_audi", text(field("auditor"), 75)));
            head.push(("nr_audi", text(field("auditor_number"), 50)));
            head.push(("cif_audi", digits(field("auditor_code"))));
        }
        head.retain(|(_, value)| !value.is_empty());

        let mut xml = Writer::new();
        let root = format!("Bilant{code}");
        xml.open(&root, &head);
        for form in FormCode::ALL {
            let cells = cells(&statement, form);
            // Forms 10 and 30 must be there, also when nothing was booked.
            if !cells.is_empty() || matches!(form, FormCode::F10 | FormCode::F30) {
                xml.empty(form.code(), &cells);
            }
        }
        xml.close();
        let file = XmlFile {
            name: format!("S{code}_{cui}_{}-12.xml", end.year()),
            xml: xml.finish(),
        };
        Ok(Draft { file, problems })
    }
}

/// `F10_0252` is row 025, column 2.
fn cells(statement: &Statement, form: FormCode) -> Vec<(String, String)> {
    statement
        .form(form)
        .rows
        .iter()
        .flat_map(|row| {
            let values = row.values.iter().zip(&row.open).enumerate();
            values.filter_map(move |(at, (value, open))| {
                let value = value.filter(|&v| *open && v != 0)?;
                // Depreciation and impairment have no column of scrapping in the file.
                let shifted = form == FormCode::F40 && at == 4 && row.code.as_str() > "020";
                let column = if shifted { 4 } else { at + 1 };
                let name = format!("{}_{}{column}", form.code(), row.code);
                Some((name, value.to_string()))
            })
        })
        .collect()
}

/// The parts that the form of ANAF reads back into its own fields.
fn address(company: &Company) -> String {
    let street = if company.street.trim().is_empty() {
        &company.address
    } else {
        &company.street
    };
    let parts = [
        ("Judet", &company.county),
        ("Localitate", &company.city),
        ("Strada", street),
        ("Nr.", &company.number),
        ("Bloc", &company.block),
        ("Scara", &company.staircase),
        ("Ap.", &company.apartment),
    ];
    parts
        .iter()
        .filter(|(_, value)| !value.trim().is_empty())
        .map(|(name, value)| format!("{name}:{},", value.trim().replace([',', ':'], " ")))
        .collect()
}
