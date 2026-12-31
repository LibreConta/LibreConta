//! REGES-ONLINE: the data of the register that the payroll does not have, the history of
//! operations and the message files. The format is the schema `reges2025` that Inspecția
//! Muncii publishes for integrators (github.com/reges-ro/integrare, read 27.12.2026).
//! The elements follow the order of the schema, which its examples do not keep.
//!
//! The connection is behind `RegesTransport`; `reges_online` speaks the protocol of the
//! service over an HTTP client that this crate does not have.

use chrono::{NaiveDate, Utc};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::bonus::bonus_types;
use crate::company::has_valid_control_digit;
use crate::decimal::Percent;
use crate::employee::{Contract, Employee, LeaveKind};
use crate::employee_setup::EmployeeSetup;
use crate::hr::occupation;
use crate::ledger::{Actor, Ledger, log};
use crate::localities::siruta_of;
use crate::money::Money;
use crate::reges_online::filled;
use crate::salary::share;
use crate::xml::Writer;
use crate::{Error, Result};

const NAMESPACE: &str = "http://www.inspectiamuncii.ro/reges2025";
const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";
/// The version of COR of `data/cor.tsv`.
const COR_VERSION: &str = "10";
const ROMANIA: &str = "ROMÂNIA";
/// `Spor de mobilitate` of the nomenclature `tipsporpredefinit`.
const MOBILITY_REFERENCE: &str = "ecbe5c04-60d0-7e44-bd39-9f8d00f6f35d";

/// The operations that the program prepares.
pub const OPERATIONS: [(&str, &str); 11] = [
    ("InregistrareSalariat", "Înregistrare salariat"),
    ("ModificareSalariat", "Modificare salariat"),
    ("AdaugareContract", "Adăugare contract"),
    ("ModificareContract", "Modificare contract"),
    ("SuspendareContract", "Suspendare contract"),
    ("IncetareSuspendareContract", "Încetare suspendare"),
    ("IncetareContract", "Încetare contract"),
    ("ReactivareContract", "Reactivare contract"),
    ("RadiereContract", "Radiere contract"),
    ("PropunereMutareContract", "Propunere de transfer"),
    ("PropunereDetasareContract", "Propunere de detașare"),
];

/// The values of the lists of the schema that the screen offers.
pub const CHOICES: [(&str, &[&str]); 16] = [
    (
        "study_level",
        &[
            "NA",
            "G",
            "MG",
            "M",
            "Medii",
            "PL",
            "PLM",
            "Superioare",
            "StudiiDeScurtaDurata",
            "SSiLicenta",
            "MSiLicenta",
            "MSiLicentaSauScoalaProfesionalaSiLicenta",
            "ScoalaProfesioanalaSiLicenta",
            "ScoalaMaistriSiLicenta",
            "MSiCursDeCalificare",
            "MSiCursDeCalificareSiLicenta",
            "AltNivelDeStudii",
        ],
    ),
    (
        "contract_type",
        &[
            "ContractIndividualMunca",
            "ContractUcenicie",
            "ContractMuncaLaDomiciliu",
            "ContractMuncaTemporara",
            "ContractIndividualMuncaTineriDezavantajati",
            "ContractIndividualMuncaClauzaTelemunca",
            "ContractMuncaTemporaraClauzaTelemunca",
        ],
    ),
    ("duration", &["Nedeterminata", "Determinata"]),
    (
        "end_exception",
        &["", "Art83LitA", "Art83LitE", "Art83LitH"],
    ),
    (
        "norm",
        &[
            "NormaIntreaga840",
            "NormaIntreaga630",
            "NormaIntreagaLegiSpeciale",
            "TimpPartial",
            "TimpOUG132",
        ],
    ),
    (
        "work_time",
        &[
            "OreDeZi",
            "OreDeNoapte",
            "Inegal",
            "OreInRepaos",
            "OreZiSiRepaos",
            "OreNoapteSiRepaos",
            "OreZiNoapteSiRepaos",
        ],
    ),
    ("interval", &["OrePeZi", "OrePeSaptamana", "OrePeLuna"]),
    (
        "distribution",
        &[
            "Zilnic",
            "Inegal",
            "Schimburi",
            "Flexibil",
            "Individualizat",
        ],
    ),
    ("shift", &["", "T12_24", "T12_48", "T12_72", "Alta"]),
    ("workplace", &["Fix", "Mobil"]),
    (
        "id_document",
        &[
            "CarteIdentitate",
            "BuletinIdentitate",
            "Pasaport",
            "CarteDeRezidenta",
            "PermisDeSedere",
            "AltActIdentitateRomanesc",
            "AltApatridTolerat",
            "Alt",
        ],
    ),
    (
        "handicap_kind",
        &[
            "",
            "Fara",
            "Fizic",
            "Vizual",
            "Auditiv",
            "Surdocecitate",
            "Somatic",
            "Mintal",
            "Psihic",
            "HIVSIDA",
            "Asociat",
            "BoliRare",
        ],
    ),
    (
        "handicap_degree",
        &["", "Usor", "Mediu", "Accentuat", "Grav"],
    ),
    ("invalidity", &["", "Fara", "Grad1", "Grad2", "Grad3"]),
    (
        "permit_exception",
        &[
            "",
            "Art32LiteraA",
            "Art32LiteraB",
            "Art32LiteraC",
            "Art32LiteraD",
            "Art32LiteraE",
            "Art32LiteraF",
            "Art32LiteraG",
            "Art32LiteraH",
            "Art32LiteraI",
            "Art32LiteraJ",
            "Art32LiteraK",
            "Art32LiteraL",
            "Art32LiteraM",
            "Art32LiteraN",
            "Art32LiteraO",
            "Art32LiteraP",
            "Art32LiteraQ",
            "Art32LiteraR",
        ],
    ),
    (
        "permit_kind",
        &[
            "",
            "LucratoriPermanenti",
            "LucratorInaltCalificat",
            "LucratoriSezonieri",
            "LucratoriStagiari",
            "LucratoriTransfrontalieri",
            "LucratorAuPair",
            "Sportivi",
            "Nominala",
            "Exceptie",
        ],
    ),
];

const SUSPENSION_GROUNDS: [&str; 30] = [
    "Art54",
    "Art50LiteraA",
    "Art50LiteraB",
    "Art50LiteraC",
    "Art50LiteraD",
    "Art50LiteraE",
    "Art50LiteraF",
    "Art50LiteraG",
    "Art50LiteraH",
    "Art50LiteraI",
    "Art51Alin1LiteraA",
    "Art51Alin1LiteraB",
    "Art51Alin1LiteraC",
    "Art51Alin1LiteraD",
    "Art51Alin1LiteraE",
    "Art51Alin1LiteraF",
    "Art51Alin1LiteraG",
    "Art51Alin1LiteraH",
    "Art51Alin2",
    "Art52Alin1LiteraA",
    "Art52Alin1LiteraB",
    "Art52Alin1LiteraC",
    "Art52Alin1LiteraC1",
    "Art52Alin1LiteraD",
    "Art52Alin1LiteraE",
    "Art52Alin1LiteraF",
    "Art52Alin3",
    "Art6Alin1",
    "Art11Alin2",
    "Art31Alin1",
];

const TERMINATION_GROUNDS: [&str; 28] = [
    "HJ",
    "Art31Alin3",
    "Art55LitB",
    "Art56Alin1LitA",
    "Art56Alin1LitB",
    "Art56Alin1LitC",
    "Art56Alin1LitD",
    "Art56Alin1LitE",
    "Art56Alin1LitF",
    "Art56Alin1LitG",
    "Art56Alin1LitH",
    "Art56Alin1LitI",
    "Art56Alin1LitJ",
    "Art61LitA",
    "Art61LitB",
    "Art61LitC",
    "Art61LitD",
    "Art65Alin1",
    "Art68",
    "Art81Alin1",
    "Art81Alin7",
    "Art81Alin8",
    "Art50LitH",
    "Art80Alin3",
    "Art95Alin4",
    "L448Art39Alin4",
    "NulitateContract",
    "AltTemei",
];

const DOCUMENT_KINDS: [&str; 5] = [
    "ActAditional",
    "Decizie",
    "Ordin",
    "Nota",
    "HotarareJudecatoreasca",
];

pub fn suspension_grounds() -> &'static [&'static str] {
    &SUSPENSION_GROUNDS
}

pub fn termination_grounds() -> &'static [&'static str] {
    &TERMINATION_GROUNDS
}

/// The fields of the register kept beside the employee. Empty ones are taken from the
/// employee or left out of the message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegesData {
    pub study_level: String,
    pub contract_type: String,
    pub duration: String,
    pub end_date: Option<NaiveDate>,
    pub end_exception: String,
    pub norm: String,
    pub work_time: String,
    pub interval: String,
    pub distribution: String,
    pub shift: String,
    pub distribution_note: String,
    /// `08:30`.
    pub start_hour: String,
    pub end_hour: String,
    pub workplace: String,
    pub county: String,
    pub siruta: Option<u32>,
    pub details: String,
    pub old_number: String,
    pub old_date: Option<NaiveDate>,
    pub id_document: String,
    pub nationality: String,
    pub home_country: String,
    pub home_siruta: Option<u32>,
    pub old_cnp: String,
    pub mentions: String,
    pub handicap_kind: String,
    pub handicap_degree: String,
    /// `gradinvaliditate`.
    pub invalidity: String,
    pub handicap_date: Option<NaiveDate>,
    pub handicap_number: String,
    pub handicap_until: Option<NaiveDate>,
    pub permit_kind: String,
    pub permit_exception: String,
    pub permit_number: String,
    pub permit_from: Option<NaiveDate>,
    pub permit_to: Option<NaiveDate>,
    /// Kept by the program, not typed.
    pub known: RegesKnown,
}

/// What REGES holds of a person and a contract whose identifiers were imported or typed:
/// no line of the history says it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegesKnown {
    /// The lines of the history up to this one are older than what is kept here.
    pub after: i64,
    pub content: Option<ContractContent>,
    /// The person, as `OperationData::person` says it.
    pub person: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegesRecord {
    pub employee: i64,
    #[serde(flatten)]
    pub data: RegesData,
    /// The identifiers that REGES gave to the employee and to the contract.
    pub employee_ref: String,
    pub contract_ref: String,
}

/// The contract as it was when the operation was recorded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContractContent {
    pub number: String,
    pub date: Option<NaiveDate>,
    pub start: Option<NaiveDate>,
    pub salary: Money,
    pub cor_code: String,
    pub daily_hours: u32,
    pub monthly_hours: u32,
    /// The amount of the mobility clause, sent as `Spor de mobilitate`.
    pub mobility: Money,
    /// The permanent bonuses with a predefined type. Those of the employer have an
    /// identifier that only REGES gives, so they are declared in its portal.
    pub bonuses: Vec<ContractBonus>,
}

/// One bonus of a contract: a percentage, or an amount in lei.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractBonus {
    pub kind: String,
    pub name: String,
    pub percent: Option<Percent>,
    pub amount: Money,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OperationData {
    /// The first day of a suspension, or the day of a termination, reactivation or
    /// transfer.
    pub effective: Option<NaiveDate>,
    /// The planned end of a suspension, or the day it ended.
    pub end: Option<NaiveDate>,
    pub ground: String,
    pub explanation: String,
    pub document_kind: String,
    pub document_number: String,
    pub document_date: Option<NaiveDate>,
    /// The new employer of a transfer.
    pub target_code: String,
    pub target_name: String,
    pub target_country: String,
    pub content: Option<ContractContent>,
    /// What `InregistrareSalariat` said of the person, to notice a change.
    pub person: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RegesOperation {
    pub id: i64,
    pub employee: i64,
    pub operation: String,
    /// `Data consemnării`.
    pub recorded: NaiveDate,
    #[serde(flatten)]
    pub data: OperationData,
    /// `pending`, `sent`, `confirmed` or `error`.
    pub status: String,
    pub message_id: String,
    pub receipt: String,
    pub response: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewOperation {
    pub employee: i64,
    pub operation: String,
    pub recorded: NaiveDate,
    #[serde(default, flatten)]
    pub data: OperationData,
}

/// The answer of the service to one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegesResult {
    pub receipt: String,
    pub success: bool,
    pub description: String,
    /// The identifier of the employee or contract that the operation made.
    pub reference: Option<String>,
}

/// The connection to REGES-ONLINE. The program ships only `NotConnected`.
pub trait RegesTransport {
    /// Sends one message and gives back the receipt.
    fn send(&self, message: &[u8]) -> Result<String>;
    /// The answers that are ready.
    fn poll(&self) -> Result<Vec<RegesResult>>;
    /// Every answer of the queue again, also those already read.
    fn poll_all(&self) -> Result<Vec<RegesResult>> {
        self.poll()
    }
    /// Says that the answers of the last `poll` are kept.
    fn acknowledge(&self, _count: usize) -> Result<()> {
        Ok(())
    }
}

pub struct NotConnected;

const NOT_CONNECTED: &str = "Trimiterea în REGES nu este conectată. Generați fișierul de mesaje \
                             și încărcați datele din portalul REGES";

impl RegesTransport for NotConnected {
    fn send(&self, _: &[u8]) -> Result<String> {
        Err(Error::Refused(NOT_CONNECTED))
    }

    fn poll(&self) -> Result<Vec<RegesResult>> {
        Err(Error::Refused(NOT_CONNECTED))
    }
}

fn is_salariat(operation: &str) -> bool {
    operation.ends_with("Salariat")
}

fn or(value: &str, default: &str) -> String {
    if value.is_empty() { default } else { value }.to_owned()
}

/// `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`.
fn is_guid(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    parts.len() == 5
        && parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts
            .iter()
            .all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn time(day: NaiveDate) -> String {
    format!("{day}T00:00:00")
}

fn is_clock(text: &str) -> bool {
    chrono::NaiveTime::parse_from_str(text, "%H:%M").is_ok()
}

/// The defaults of the empty fields follow from the employee.
fn completed(data: &RegesData, who: &Employee, setup: &EmployeeSetup, county: &str) -> RegesData {
    let norm = or(
        &data.norm,
        match (who.daily_hours, setup.full_time(who)) {
            (8, _) => "NormaIntreaga840",
            (_, true) => "NormaIntreagaLegiSpeciale",
            _ => "TimpPartial",
        },
    );
    RegesData {
        contract_type: or(&data.contract_type, "ContractIndividualMunca"),
        duration: or(&data.duration, "Nedeterminata"),
        norm,
        work_time: or(&data.work_time, "OreDeZi"),
        interval: or(
            &data.interval,
            if who.daily_hours == 0 {
                "OrePeLuna"
            } else {
                "OrePeZi"
            },
        ),
        distribution: or(&data.distribution, "Zilnic"),
        workplace: or(&data.workplace, "Fix"),
        county: or(&data.county, county),
        id_document: or(&data.id_document, "CarteIdentitate"),
        nationality: or(&data.nationality, ROMANIA),
        home_country: or(&data.home_country, ROMANIA),
        // `Localitate` comes from `Salariați`.
        home_siruta: data
            .home_siruta
            .or_else(|| siruta_of(&who.county, &who.city)),
        start_hour: or(&data.start_hour, &who.start_hour),
        end_hour: or(&data.end_hour, &who.end_hour),
        ..data.clone()
    }
}

fn check_choices(data: &RegesData) -> Result<()> {
    let values = [
        ("study_level", &data.study_level),
        ("contract_type", &data.contract_type),
        ("duration", &data.duration),
        ("end_exception", &data.end_exception),
        ("norm", &data.norm),
        ("work_time", &data.work_time),
        ("interval", &data.interval),
        ("distribution", &data.distribution),
        ("shift", &data.shift),
        ("workplace", &data.workplace),
        ("id_document", &data.id_document),
        ("handicap_kind", &data.handicap_kind),
        ("handicap_degree", &data.handicap_degree),
        ("invalidity", &data.invalidity),
        ("permit_exception", &data.permit_exception),
        ("permit_kind", &data.permit_kind),
    ];
    for (name, value) in values {
        let allowed = CHOICES
            .iter()
            .find(|c| c.0 == name)
            .is_some_and(|c| value.is_empty() || c.1.contains(&value.as_str()));
        if !allowed {
            return Err(Error::Report(vec![format!(
                "Valoarea din câmpul {name} nu este în nomenclator"
            )]));
        }
    }
    Ok(())
}

/// What the schema and the register need of the person, named by field, never by value.
fn person_problems(who: &Employee) -> Vec<&'static str> {
    let mut problems = Vec::new();
    if who.name.trim().is_empty() || who.first_name.trim().is_empty() {
        problems.push("numele și prenumele");
    }
    if who.cnp.len() != 13 || !has_valid_control_digit(&who.cnp) {
        problems.push("un CNP valid");
    }
    if address(who).is_empty() {
        problems.push("adresa");
    }
    problems
}

pub(crate) fn address(who: &Employee) -> String {
    let parts = [
        ("", &who.street),
        ("nr. ", &who.street_number),
        ("bl. ", &who.block),
        ("sc. ", &who.staircase),
        ("et. ", &who.floor),
        ("ap. ", &who.apartment),
        ("", &who.city),
        ("sector ", &who.sector),
        ("jud. ", &who.county),
    ];
    parts
        .iter()
        .filter(|(_, value)| !value.trim().is_empty())
        .map(|(label, value)| format!("{label}{}", value.trim()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn contract_problems(content: &ContractContent, data: &RegesData) -> Vec<&'static str> {
    let mut problems = Vec::new();
    if content.number.trim().is_empty() {
        problems.push("numărul contractului");
    }
    if content.date.is_none() {
        problems.push("data contractului");
    }
    if content.start.is_none() {
        problems.push("data de început");
    }
    if occupation(&content.cor_code).is_none() {
        problems.push("un cod COR din nomenclator");
    }
    if content.salary <= Money::ZERO || content.salary.bani() % 100 != 0 {
        problems.push("salariul în lei întregi");
    }
    if data.duration == "Determinata" && data.end_date.is_none() {
        problems.push("data de sfârșit a contractului pe durată determinată");
    }
    if (content.daily_hours == 0) != (data.interval == "OrePeLuna") {
        problems.push("intervalul de timp potrivit normei");
    }
    for hour in [&data.start_hour, &data.end_hour] {
        if !hour.is_empty() && !is_clock(hour) {
            problems.push("ora de program în formatul 08:30");
            break;
        }
    }
    problems
}

fn operation_problems(operation: &str, data: &OperationData) -> Vec<&'static str> {
    let mut problems = Vec::new();
    let mut need = |ok: bool, what| {
        if !ok {
            problems.push(what);
        }
    };
    let ground = data.ground.as_str();
    match operation {
        "SuspendareContract" | "IncetareSuspendareContract" => {
            need(data.effective.is_some(), "data de început a suspendării");
            need(SUSPENSION_GROUNDS.contains(&ground), "temeiul suspendării");
            if operation == "IncetareSuspendareContract" {
                need(data.end.is_some(), "data încetării suspendării");
            }
        }
        "IncetareContract" => {
            need(data.effective.is_some(), "data încetării");
            need(TERMINATION_GROUNDS.contains(&ground), "temeiul încetării");
        }
        "ReactivareContract" => need(data.effective.is_some(), "data reactivării"),
        "RadiereContract" => need(!data.explanation.trim().is_empty(), "motivul radierii"),
        "PropunereDetasareContract" => {
            need(data.effective.is_some(), "data de început a detașării");
            need(data.end.is_some(), "data de sfârșit a detașării");
            need(
                !data.target_code.trim().is_empty(),
                "CUI-ul firmei de detașare",
            );
            need(
                !data.target_name.trim().is_empty(),
                "denumirea firmei de detașare",
            );
        }
        "PropunereMutareContract" => {
            need(data.effective.is_some(), "data transferului");
            need(
                !data.target_code.trim().is_empty(),
                "CUI-ul noului angajator",
            );
            need(
                !data.target_name.trim().is_empty(),
                "denumirea noului angajator",
            );
        }
        _ => {}
    }
    if !data.document_kind.is_empty() {
        need(
            DOCUMENT_KINDS.contains(&data.document_kind.as_str()),
            "tipul documentului justificativ",
        );
        need(
            !data.document_number.trim().is_empty(),
            "numărul documentului justificativ",
        );
        need(
            data.document_date.is_some(),
            "data documentului justificativ",
        );
    }
    if data
        .end
        .zip(data.effective)
        .is_some_and(|(end, from)| end < from)
    {
        need(false, "o dată de sfârșit după cea de început");
    }
    problems
}

/// What the register holds of a person, without the personal code.
pub(crate) fn person_summary(who: &Employee) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        who.name,
        who.first_name,
        address(who),
        who.nationality,
        who.country
    )
}

struct Message<'a> {
    operation: &'a RegesOperation,
    who: &'a Employee,
    record: &'a RegesRecord,
    /// The record with its defaults.
    data: RegesData,
    user: &'a str,
    message_id: &'a str,
    session_id: &'a str,
}

fn leaf(xml: &mut Writer, name: &str, value: &str) {
    if value.is_empty() {
    } else {
        xml.leaf(name, value);
    }
}

fn reference(xml: &mut Writer, name: &str, id: &str) {
    xml.start(name);
    xml.leaf("Id", id);
    xml.close();
}

fn wrapped(xml: &mut Writer, name: &str, child: &str, value: &str) {
    xml.start(name);
    xml.leaf(child, value);
    xml.close();
}

fn person_info(xml: &mut Writer, m: &Message<'_>) {
    let (who, data) = (m.who, &m.data);
    xml.start("Info");
    xml.leaf("Adresa", &address(who));
    xml.leaf("Cnp", &who.cnp);
    leaf(xml, "CnpVechi", &data.old_cnp);
    if !data.permit_kind.is_empty() {
        xml.start("DetaliiSalariatStrain");
        if let Some(day) = data.permit_from {
            xml.leaf("DataInceputAutorizatie", &time(day));
        }
        if let Some(day) = data.permit_to {
            xml.leaf("DataSfarsitAutorizatie", &time(day));
        }
        xml.leaf("TipAutorizatie", &data.permit_kind);
        leaf(xml, "TipAutorizatieExceptie", &data.permit_exception);
        leaf(xml, "NumarAutorizatie", &data.permit_number);
        xml.close();
    }
    if let Some(code) = data.home_siruta {
        wrapped(xml, "Localitate", "CodSiruta", &code.to_string());
    }
    leaf(xml, "Mentiuni", &data.mentions);
    wrapped(xml, "Nationalitate", "Nume", &data.nationality);
    xml.leaf("Nume", &who.name);
    xml.leaf("Prenume", &who.first_name);
    wrapped(xml, "TaraDomiciliu", "Nume", &data.home_country);
    xml.leaf("TipActIdentitate", &data.id_document);
    handicap(xml, data);
    xml.close();
}

fn handicap(xml: &mut Writer, data: &RegesData) {
    if data.handicap_kind.is_empty() {
        return;
    }
    xml.leaf("TipHandicap", &data.handicap_kind);
    leaf(xml, "GradHandicap", &data.handicap_degree);
    leaf(xml, "GradInvaliditate", &data.invalidity);
    if let Some(day) = data.handicap_date {
        xml.leaf("DataCertificatHandicap", &time(day));
    }
    leaf(xml, "NumarCertificatHandicap", &data.handicap_number);
    if let Some(day) = data.handicap_until {
        xml.leaf("DataValabilitateCertificatHandicap", &time(day));
    }
}

fn contract_content(xml: &mut Writer, m: &Message<'_>) -> Result<()> {
    let data = &m.data;
    let content = m
        .operation
        .data
        .content
        .as_ref()
        .ok_or(Error::MissingField("Conținutul contractului"))?;
    xml.start("Continut");
    reference(xml, "ReferintaSalariat", &m.record.employee_ref);
    xml.start("Cor");
    xml.leaf("Cod", &content.cor_code);
    xml.leaf("Versiune", COR_VERSION);
    xml.close();
    xml.leaf("DataConsemnare", &time(m.operation.recorded));
    let (Some(date), Some(start)) = (content.date, content.start) else {
        return Err(Error::MissingField("Data contractului"));
    };
    xml.leaf("DataContract", &time(date));
    xml.leaf("DataInceputContract", &time(start));
    if let Some(day) = data.end_date.filter(|_| data.duration == "Determinata") {
        xml.leaf("DataSfarsitContract", &time(day));
    }
    if let Some(day) = data.old_date {
        xml.leaf("DateContractVechi", &day.to_string());
    }
    leaf(xml, "Detalii", &data.details);
    leaf(xml, "ExceptieDataSfarsit", &data.end_exception);
    xml.leaf("NumarContract", &content.number);
    leaf(xml, "NumereContractVechi", &data.old_number);
    xml.leaf("Radiat", "false");
    xml.leaf("Salariu", &(content.salary.bani() / 100).to_string());
    if !content.mobility.is_zero() || !content.bonuses.is_empty() {
        xml.start("SporuriSalariu");
        let mut bonus = |kind: &str, name: &str, percent: bool, value: &str| {
            xml.start("Spor");
            xml.leaf("IsProcent", if percent { "true" } else { "false" });
            xml.open("Tip", &[("xsi:type", "TipSpor")]);
            reference(xml, "Referinta", kind);
            xml.leaf("Nume", name);
            xml.close();
            xml.leaf("Valoare", value);
            xml.close();
        };
        if !content.mobility.is_zero() {
            // The mobility clause, under the predefined type of the nomenclature.
            let value = (content.mobility.bani() / 100).to_string();
            bonus(MOBILITY_REFERENCE, "Spor de mobilitate", false, &value);
        }
        for b in &content.bonuses {
            match b.percent {
                Some(percent) => bonus(&b.kind, &b.name, true, &percent.to_string()),
                None => bonus(
                    &b.kind,
                    &b.name,
                    false,
                    &(b.amount.bani() / 100).to_string(),
                ),
            }
        }
        xml.close();
    }
    xml.empty("StareCurenta", &[("xsi:type", "ActiuneActiv")]);
    xml.start("TimpMunca");
    let duration = match data.interval.as_str() {
        "OrePeSaptamana" => content.daily_hours * 5,
        "OrePeLuna" => content.monthly_hours,
        _ => content.daily_hours,
    };
    xml.leaf("Durata", &duration.to_string());
    xml.leaf("IntervalTimp", &data.interval);
    xml.leaf("Norma", &data.norm);
    xml.leaf("Repartizare", &data.work_time);
    if data.distribution == "Schimburi" {
        leaf(xml, "TipTura", &data.shift);
    }
    xml.leaf("RepartizareMunca", &data.distribution);
    leaf(xml, "NotaRepartizareMunca", &data.distribution_note);
    for (name, hour) in [
        ("InceputInterval", &data.start_hour),
        ("SfarsitInterval", &data.end_hour),
    ] {
        if !hour.is_empty() {
            xml.leaf(name, &format!("{start}T{hour}:00"));
        }
    }
    xml.close();
    xml.leaf("TipContract", &data.contract_type);
    xml.leaf("TipDurata", &data.duration);
    let kind = match data.norm.as_str() {
        "TimpPartial" => "TimpPartial",
        "TimpOUG132" => "NormaOUG132",
        _ => "NormaIntreaga",
    };
    xml.leaf("TipNorma", kind);
    xml.leaf("TipLocMunca", &data.workplace);
    leaf(xml, "JudetLocMunca", &data.county);
    if let Some(code) = data.siruta {
        wrapped(xml, "LocalitateLocMunca", "CodSiruta", &code.to_string());
    }
    leaf(xml, "NivelStudii", &data.study_level);
    handicap(xml, data);
    xml.close();
    Ok(())
}

fn action(xml: &mut Writer, m: &Message<'_>) -> Result<()> {
    let d = &m.operation.data;
    let effective = d.effective.ok_or(Error::MissingField("Data"))?;
    let kind = match m.operation.operation.as_str() {
        "SuspendareContract" | "IncetareSuspendareContract" => "ActiuneSuspendare",
        "IncetareContract" => "ActiuneIncetare",
        _ => "ActiuneReactivare",
    };
    xml.open("Actiune", &[("xsi:type", kind)]);
    match m.operation.operation.as_str() {
        "SuspendareContract" => {
            xml.leaf("DataInceput", &time(effective));
            if let Some(end) = d.end {
                xml.leaf("DataSfarsit", &time(end));
            }
            leaf(xml, "Explicatie", &d.explanation);
            xml.leaf("TemeiLegal", &d.ground);
        }
        "IncetareSuspendareContract" => {
            let end = d.end.ok_or(Error::MissingField("Data încetării"))?;
            xml.leaf("DataIncetareSuspendare", &time(end));
            xml.leaf("DataInceput", &time(effective));
            leaf(xml, "Explicatie", &d.explanation);
            xml.leaf("TemeiLegal", &d.ground);
        }
        "IncetareContract" => {
            xml.leaf("DataIncetare", &time(effective));
            leaf(xml, "Explicatie", &d.explanation);
            xml.leaf("TemeiLegal", &d.ground);
        }
        _ => {
            xml.leaf("DataReactivare", &time(effective));
            leaf(xml, "Explicatie", &d.explanation);
            xml.leaf("TemeiLegal", "Reintegrare");
        }
    }
    xml.close();
    Ok(())
}

fn message(xml: &mut Writer, m: &Message<'_>, root: bool) -> Result<()> {
    let operation = m.operation.operation.as_str();
    let kind = match operation {
        "InregistrareSalariat" | "ModificareSalariat" => "Salariat",
        "PropunereMutareContract" => "PropunereMutareContract",
        "PropunereDetasareContract" => "PropunereDetasareContract",
        _ => "Contract",
    };
    let mut attributes = Vec::new();
    if root {
        attributes.extend([("xmlns", NAMESPACE), ("xmlns:xsi", XSI)]);
    }
    attributes.push(("xsi:type", kind));
    xml.open("Message", &attributes);
    xml.start("Header");
    xml.leaf("MessageId", m.message_id);
    xml.leaf("ClientApplication", "LibreConta");
    xml.leaf("Version", env!("CARGO_PKG_VERSION"));
    xml.leaf("Operation", operation);
    xml.leaf("SessionId", m.session_id);
    xml.leaf("User", m.user);
    xml.leaf(
        "Timestamp",
        &Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    );
    xml.close();
    let d = &m.operation.data;
    match operation {
        "InregistrareSalariat" => person_info(xml, m),
        "ModificareSalariat" => {
            reference(xml, "ReferintaSalariat", &m.record.employee_ref);
            person_info(xml, m);
        }
        "PropunereDetasareContract" => {
            reference(xml, "ReferintaContract", &m.record.contract_ref);
            xml.leaf("TemeiDetasare", "CodulMuncii");
            xml.leaf("CUIAngajatorDestinatie", &d.target_code);
            xml.leaf("NumeAngajatorDestinatie", &d.target_name);
            wrapped(
                xml,
                "NationalitateAngajatorDestinatie",
                "Nume",
                &or(&d.target_country, ROMANIA),
            );
            xml.leaf("DataPropunere", &time(m.operation.recorded));
            leaf(xml, "NumarPropunere", &d.document_number);
            leaf(xml, "NoteSursa", &d.explanation);
            if let (Some(from), Some(to)) = (d.effective, d.end) {
                xml.leaf("DataInceput", &time(from));
                xml.leaf("DataSfarsit", &time(to));
            }
        }
        "PropunereMutareContract" => {
            reference(xml, "ReferintaContract", &m.record.contract_ref);
            xml.leaf("TipMutare", "Transfer");
            xml.leaf("TipTransfer", "TransferIndividual");
            xml.leaf("CUIAngajatorDestinatie", &d.target_code);
            xml.leaf("NumeAngajatorDestinatie", &d.target_name);
            xml.leaf("DataPropunere", &time(m.operation.recorded));
            leaf(xml, "NoteSursa", &d.explanation);
            if let Some(day) = d.effective {
                xml.leaf("DataInceput", &time(day));
            }
        }
        _ => {
            if matches!(
                operation,
                "SuspendareContract"
                    | "IncetareSuspendareContract"
                    | "IncetareContract"
                    | "ReactivareContract"
            ) {
                action(xml, m)?;
            }
            if operation != "AdaugareContract" {
                reference(xml, "ReferintaContract", &m.record.contract_ref);
            }
            if matches!(operation, "AdaugareContract" | "ModificareContract") {
                contract_content(xml, m)?;
            }
            if !d.document_kind.is_empty() {
                xml.start("DocumentJustificativ");
                xml.leaf("TipDocumentJustificativ", &d.document_kind);
                xml.leaf("NumarDocumentJustificativ", &d.document_number);
                if let Some(day) = d.document_date {
                    xml.leaf("DataDocumentJustificativ", &time(day));
                }
                xml.close();
            }
            if operation == "RadiereContract" {
                xml.leaf("MotivRadiere", &d.explanation);
            }
        }
    }
    xml.close();
    Ok(())
}

fn operation_from_row(row: &Row<'_>) -> rusqlite::Result<RegesOperation> {
    let data: String = row.get("data")?;
    Ok(RegesOperation {
        id: row.get("id")?,
        employee: row.get("employee")?,
        operation: row.get("operation")?,
        recorded: row.get("recorded")?,
        data: serde_json::from_str(&data).unwrap_or_default(),
        status: row.get("status")?,
        message_id: row.get("message_id")?,
        receipt: row.get("receipt")?,
        response: row.get("response")?,
    })
}

impl Ledger {
    /// Only employment contracts go into the register.
    pub(crate) fn register_employee(&self, id: i64) -> Result<Employee> {
        let who = self.employee(id)?;
        if who.contract != Contract::Permanent {
            return Err(Error::Refused(
                "În REGES se înregistrează numai contractele individuale de muncă",
            ));
        }
        Ok(who)
    }

    pub fn reges_record(&self, employee: i64) -> Result<RegesRecord> {
        let found: Option<(String, String, String)> = self
            .conn
            .query_row(
                "SELECT data, employee_ref, contract_ref FROM reges_record WHERE employee = ?1",
                [employee],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(match found {
            Some((data, employee_ref, contract_ref)) => RegesRecord {
                employee,
                data: serde_json::from_str(&data).unwrap_or_default(),
                employee_ref,
                contract_ref,
            },
            None => RegesRecord {
                employee,
                ..RegesRecord::default()
            },
        })
    }

    pub(crate) fn put_reges_record(&self, record: &RegesRecord) -> Result<()> {
        let data = serde_json::to_string(&record.data).map_err(|_| Error::TooLarge)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO reges_record VALUES (?1, ?2, ?3, ?4)",
            params![
                record.employee,
                data,
                record.employee_ref,
                record.contract_ref
            ],
        )?;
        Ok(())
    }

    pub fn save_reges_record(&mut self, actor: &Actor, record: &RegesRecord) -> Result<()> {
        let tx = self.write()?;
        let who = self.register_employee(record.employee)?;
        check_choices(&record.data)?;
        let old = self.reges_record(record.employee)?;
        let mut saved = RegesRecord {
            employee_ref: record.employee_ref.trim().to_owned(),
            contract_ref: record.contract_ref.trim().to_owned(),
            ..record.clone()
        };
        // A typed identifier says that REGES holds what `Salariați` has now.
        saved.data.known = old.data.known;
        if saved.employee_ref != old.employee_ref {
            saved.data.known.person = if saved.employee_ref.is_empty() {
                String::new()
            } else {
                person_summary(&who)
            };
        }
        if saved.contract_ref != old.contract_ref {
            saved.data.known.content = (!saved.contract_ref.is_empty())
                .then(|| self.content_of(&who))
                .transpose()?;
            if saved.contract_ref.is_empty() {
                saved.data.known.after = 0;
            }
        }
        for id in [&saved.employee_ref, &saved.contract_ref] {
            if !id.is_empty() && !is_guid(id) {
                return Err(Error::Refused(
                    "Identificatorul REGES nu are forma unui GUID",
                ));
            }
        }
        self.put_reges_record(&saved)?;
        log(&tx, actor, "date REGES", &who.code)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn content_of(&self, who: &Employee) -> Result<ContractContent> {
        let (rules, listed, types) = (self.bonus_rules()?, self.bonuses()?, bonus_types());
        let today = chrono::Local::now().date_naive();
        let mut mobility = Money::ZERO;
        let mut bonuses = Vec::new();
        for a in self.bonus_assignments()? {
            if a.employee != who.id {
                continue;
            }
            let rule = rules.iter().find(|r| r.bonus == a.bonus);
            let bonus = listed.iter().find(|b| b.id == a.bonus);
            let fixed = a.amount.or(rule.map(|r| r.amount)).filter(|m| !m.is_zero());
            let percent = a.percent.or(bonus.map(|b| b.percent)).unwrap_or_default();
            if rule.is_some_and(|r| r.mobility) {
                mobility += match fixed {
                    Some(amount) => amount,
                    None => share(who.salary, percent.units(), 10_000)?,
                };
            } else if let Some(&(kind, name)) = types
                .iter()
                .find(|t| bonus.is_some_and(|b| b.kind == t.0))
                .filter(|_| a.to.is_none_or(|to| to >= today))
            {
                bonuses.push(ContractBonus {
                    kind: kind.to_owned(),
                    name: name.to_owned(),
                    percent: fixed.is_none().then_some(percent),
                    amount: fixed.unwrap_or_default(),
                });
            }
        }
        Ok(ContractContent {
            mobility,
            bonuses,
            number: who.contract_number.clone(),
            date: who.contract_date,
            start: who.hired,
            salary: who.salary,
            cor_code: who.cor_code.clone(),
            daily_hours: who.daily_hours,
            monthly_hours: who.monthly_hours,
        })
    }

    pub fn reges_operations(&self) -> Result<Vec<RegesOperation>> {
        let mut statement = self
            .conn
            .prepare("SELECT * FROM reges_operation ORDER BY employee, recorded, id")?;
        let rows = statement.query_map([], operation_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn reges_operation(&self, id: i64) -> Result<RegesOperation> {
        self.conn
            .query_row(
                "SELECT * FROM reges_operation WHERE id = ?1",
                [id],
                operation_from_row,
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Operația REGES"))
    }

    /// Adds a line to the history after checking the fields that are mandatory for it.
    pub fn add_reges_operation(
        &mut self,
        actor: &Actor,
        county: &str,
        city: &str,
        new: &NewOperation,
    ) -> Result<RegesOperation> {
        let tx = self.write()?;
        let record = self.reges_record(new.employee)?;
        self.put_reges_record(&filled(record, county, city))?;
        let id = self.put_reges_operation(&tx, actor, county, new)?;
        tx.commit()?;
        self.reges_operation(id)
    }

    /// `add_reges_operation` inside a transaction of the caller.
    pub(crate) fn put_reges_operation(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        county: &str,
        new: &NewOperation,
    ) -> Result<i64> {
        let who = self.register_employee(new.employee)?;
        if !OPERATIONS.iter().any(|o| o.0 == new.operation) {
            return Err(Error::OutOfRange("Tip operație"));
        }
        let record = self.reges_record(who.id)?;
        let data = completed(&record.data, &who, &self.employee_setup(who.id)?, county);
        let mut details = new.data.clone();
        let adds_content = matches!(
            new.operation.as_str(),
            "AdaugareContract" | "ModificareContract"
        );
        details.content = adds_content.then(|| self.content_of(&who)).transpose()?;
        details.person = if is_salariat(&new.operation) {
            person_summary(&who)
        } else {
            String::new()
        };
        // A contract ends on the day after the last day of work.
        if new.operation == "IncetareContract" && details.effective.is_none() {
            details.effective = who.last_day.and_then(|d| d.succ_opt());
        }
        let mut problems = operation_problems(&new.operation, &details);
        if is_salariat(&new.operation) {
            problems.extend(person_problems(&who));
        }
        if let Some(content) = &details.content {
            problems.extend(contract_problems(content, &data));
        }
        if !problems.is_empty() {
            return Err(Error::Report(vec![format!(
                "{}: completați {}",
                who.code,
                problems.join(", ")
            )]));
        }
        let text = serde_json::to_string(&details).map_err(|_| Error::TooLarge)?;
        tx.execute(
            "INSERT INTO reges_operation (employee, operation, recorded, data, status,
                 message_id, receipt, response) VALUES (?1, ?2, ?3, ?4, 'pending', '', '', '')",
            params![who.id, new.operation, new.recorded, text],
        )?;
        let id = tx.last_insert_rowid();
        log(
            tx,
            actor,
            "operație REGES",
            &format!("{} {}", who.code, new.operation),
        )?;
        Ok(id)
    }

    /// A line that the service has not taken can go.
    pub fn delete_reges_operation(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let old = self.reges_operation(id)?;
        if matches!(old.status.as_str(), "sent" | "confirmed") {
            return Err(Error::Refused(
                "Operația a fost transmisă și rămâne în istoric",
            ));
        }
        tx.execute("DELETE FROM reges_operation WHERE id = ?1", [id])?;
        log(&tx, actor, "ștergere operație REGES", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Records the suspensions that the leave of the payroll shows and the history lacks,
    /// except those before `since`, the date from which the program sends.
    pub fn take_reges_suspensions(
        &mut self,
        actor: &Actor,
        on: NaiveDate,
        since: Option<NaiveDate>,
    ) -> Result<usize> {
        let tx = self.write()?;
        let have = self.reges_operations()?;
        let known = |employee: i64, from: NaiveDate| {
            have.iter().any(|o| {
                o.employee == employee
                    && o.operation == "SuspendareContract"
                    && o.data.effective == Some(from)
            })
        };
        let mut found: Vec<(i64, NaiveDate, NaiveDate, &str)> = Vec::new();
        for leave in self.leaves()? {
            let ground = match leave.kind {
                // Paid days off and a reduced time do not suspend the contract.
                LeaveKind::Annual
                | LeaveKind::Parental
                | LeaveKind::Reduced50
                | LeaveKind::Reduced80 => continue,
                LeaveKind::Unpaid | LeaveKind::Suspension => "Art54",
                LeaveKind::Technical | LeaveKind::TechnicalOug30 => "Art52Alin1LiteraC",
                LeaveKind::ChildCare => "Art51Alin1LiteraA",
            };
            found.push((leave.employee, leave.from, leave.to, ground));
        }
        for leave in self.sick_leaves()? {
            // Codes 10 and 11: the employee still works.
            let ground = match leave.code.as_str() {
                "10" | "11" => continue,
                "08" => "Art50LiteraA",
                "07" | "51" => "Art50LiteraC",
                "09" | "91" | "92" => "Art51Alin1LiteraB",
                _ => "Art50LiteraB",
            };
            if let (Some(from), Some(to)) = (leave.from, leave.to) {
                found.push((leave.employee, from, to, ground));
            }
        }
        let mut added = 0;
        for (employee, from, to, ground) in found {
            // `Data`: what happened before it was sent from the portal.
            if since.is_some_and(|s| from < s) {
                continue;
            }
            let who = self.employee(employee)?;
            if who.contract != Contract::Permanent || known(employee, from) {
                continue;
            }
            let data = OperationData {
                effective: Some(from),
                end: Some(to),
                ground: ground.to_owned(),
                ..OperationData::default()
            };
            let text = serde_json::to_string(&data).map_err(|_| Error::TooLarge)?;
            tx.execute(
                "INSERT INTO reges_operation (employee, operation, recorded, data, status,
                     message_id, receipt, response)
                 VALUES (?1, 'SuspendareContract', ?2, ?3, 'pending', '', '', '')",
                params![employee, on, text],
            )?;
            added += 1;
        }
        // The screen asks each time it opens: only a change is written in the log.
        if added > 0 {
            log(&tx, actor, "preluare suspendări REGES", &added.to_string())?;
        }
        tx.commit()?;
        Ok(added)
    }

    fn guid(&self) -> Result<String> {
        let hex: String = self
            .conn
            .query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let part = |from: usize, to: usize| hex.get(from..to).unwrap_or_default();
        Ok(format!(
            "{}-{}-4{}-a{}-{}",
            part(0, 8),
            part(8, 12),
            part(13, 16),
            part(17, 20),
            part(20, 32)
        ))
    }

    /// One `Message`, or a `Batch` of them, for the chosen lines.
    fn reges_messages(&self, actor: &Actor, county: &str, ids: &[i64]) -> Result<Vec<u8>> {
        if ids.is_empty() {
            return Err(Error::Refused("Bifați liniile de transmis"));
        }
        let session = self.guid()?;
        let batch = ids.len() > 1;
        let mut xml = Writer::new();
        if batch {
            xml.open("Batch", &[("xmlns", NAMESPACE), ("xmlns:xsi", XSI)]);
        }
        for &id in ids {
            let operation = self.reges_operation(id)?;
            let who = self.register_employee(operation.employee)?;
            let record = self.reges_record(who.id)?;
            let name = operation.operation.as_str();
            let mut problems = Vec::new();
            if matches!(name, "ModificareSalariat" | "AdaugareContract")
                && record.employee_ref.is_empty()
            {
                problems.push("ID-ul salariatului din REGES");
            }
            if !is_salariat(name) && name != "AdaugareContract" && record.contract_ref.is_empty() {
                problems.push("ID-ul contractului din REGES");
            }
            let data = completed(&record.data, &who, &self.employee_setup(who.id)?, county);
            if is_salariat(name) {
                problems.extend(person_problems(&who));
            }
            if let Some(content) = &operation.data.content {
                problems.extend(contract_problems(content, &data));
            }
            if !problems.is_empty() {
                return Err(Error::Report(vec![format!(
                    "{} {name}: completați {}",
                    who.code,
                    problems.join(", ")
                )]));
            }
            let message_id = match operation.message_id.as_str() {
                "" => {
                    let new = self.guid()?;
                    self.conn.execute(
                        "UPDATE reges_operation SET message_id = ?2 WHERE id = ?1",
                        params![id, new],
                    )?;
                    new
                }
                old => old.to_owned(),
            };
            message(
                &mut xml,
                &Message {
                    operation: &operation,
                    who: &who,
                    record: &record,
                    data,
                    user: &actor.name,
                    message_id: &message_id,
                    session_id: &session,
                },
                !batch,
            )?;
        }
        Ok(xml.finish().into_bytes())
    }

    /// The message file of the chosen lines. Nothing is sent.
    pub fn reges_file(&mut self, actor: &Actor, county: &str, ids: &[i64]) -> Result<Vec<u8>> {
        let tx = self.write()?;
        let file = self.reges_messages(actor, county, ids)?;
        log(&tx, actor, "fișier mesaje REGES", &ids.len().to_string())?;
        tx.commit()?;
        Ok(file)
    }

    /// Sends each chosen line and keeps its receipt. It stops at the first line that the
    /// transport does not take; the earlier ones stay sent.
    pub fn send_reges(
        &mut self,
        actor: &Actor,
        county: &str,
        transport: &dyn RegesTransport,
        since: Option<NaiveDate>,
        ids: &[i64],
    ) -> Result<usize> {
        if ids.is_empty() {
            return Err(Error::Refused("Bifați liniile de transmis"));
        }
        for &id in ids {
            let recorded = self.reges_operation(id)?.recorded;
            if let Some(since) = since.filter(|s| recorded < *s) {
                return Err(Error::Rule(format!(
                    "O linie bifată este consemnată înaintea datei de la care se transmite din \
                     program ({})",
                    since.format("%d.%m.%Y")
                )));
            }
        }
        let mut sent = 0;
        for &id in ids {
            if matches!(
                self.reges_operation(id)?.status.as_str(),
                "sent" | "confirmed"
            ) {
                return Err(Error::Refused("O linie bifată este deja transmisă"));
            }
            let message = self.reges_messages(actor, county, &[id])?;
            let receipt = transport.send(&message)?;
            self.conn.execute(
                "UPDATE reges_operation SET status = 'sent', receipt = ?2, response = ''
                 WHERE id = ?1",
                params![id, receipt],
            )?;
            sent += 1;
        }
        let tx = self.write()?;
        log(&tx, actor, "transmitere REGES", &sent.to_string())?;
        tx.commit()?;
        Ok(sent)
    }

    /// Takes the answers that are ready: the status of each line and the identifiers.
    pub fn poll_reges(&mut self, actor: &Actor, transport: &dyn RegesTransport) -> Result<usize> {
        self.take_reges_results(actor, transport, false)
    }

    /// `again` reads the whole queue of the service once more.
    pub fn take_reges_results(
        &mut self,
        actor: &Actor,
        transport: &dyn RegesTransport,
        again: bool,
    ) -> Result<usize> {
        let results = if again {
            transport.poll_all()?
        } else {
            transport.poll()?
        };
        let count = results.len();
        let tx = self.write()?;
        let operations = self.reges_operations()?;
        let mut taken = 0;
        for result in results {
            // The line that waits for this receipt, or else one that had it before.
            let line = operations
                .iter()
                .find(|o| o.status == "sent" && o.receipt == result.receipt)
                .or_else(|| operations.iter().find(|o| o.receipt == result.receipt));
            tx.execute(
                "INSERT OR IGNORE INTO reges_message (operation, received, receipt, success,
                     description, reference) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    line.map(|o| o.id),
                    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
                    result.receipt,
                    result.success,
                    result.description,
                    result.reference.clone().unwrap_or_default()
                ],
            )?;
            let Some(operation) = line.filter(|o| o.status == "sent") else {
                continue;
            };
            let status = if result.success { "confirmed" } else { "error" };
            tx.execute(
                "UPDATE reges_operation SET status = ?2, response = ?3 WHERE id = ?1",
                params![operation.id, status, result.description],
            )?;
            if result.success
                && let Some(reference) = result.reference.filter(|r| is_guid(r))
            {
                let mut record = self.reges_record(operation.employee)?;
                match operation.operation.as_str() {
                    "InregistrareSalariat" => record.employee_ref = reference,
                    "AdaugareContract" => record.contract_ref = reference,
                    _ => {}
                }
                self.put_reges_record(&record)?;
            }
            taken += 1;
        }
        log(&tx, actor, "mesaje REGES", &taken.to_string())?;
        tx.commit()?;
        if !again {
            transport.acknowledge(count)?;
        }
        Ok(taken)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guids_and_lists() {
        assert!(is_guid("BEEE0A8B-4DCA-41BC-906C-E79627452B1E"));
        for wrong in ["", "BEEE0A8B4DCA41BC906CE79627452B1E", "x-1-2-3-4"] {
            assert!(!is_guid(wrong), "{wrong}");
        }
        assert!(check_choices(&RegesData::default()).is_ok());
        let wrong = RegesData {
            norm: "Alta".into(),
            ..RegesData::default()
        };
        assert!(check_choices(&wrong).is_err());
    }
}
