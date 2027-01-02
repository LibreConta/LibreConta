//! The screen of declaration 112: its pages, the values the accountant writes over, and
//! the file made from all of them.
//!
//! The file of `d112.rs` is read back into its elements. A typed value replaces the one of
//! an attribute, found by the person (CNP), the element and its order.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::Serialize;

use crate::company::Company;
use crate::declaration::{Draft, Fields, XmlFile, refuse_if};
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::period::Month;
use crate::xml::{self, Node, Writer};
use crate::{Error, Result};

const LABELS: &str = include_str!("../data/d112-labels.tsv");
const FORM: &str = "112";
/// The obligations of the page `A. Creanțe fiscale`, in the order of the reference program: position of the
/// nomenclature, code and name.
const CLAIMS: [(u8, &str, &str); 20] = [
    (1, "602", "Impozit pe veniturile din salarii"),
    (
        2,
        "412",
        "Contribuția de asigurări sociale reținută de la asigurați",
    ),
    (
        7,
        "432",
        "Contribuția de asigurări sociale de sănătate reținută de la asigurați",
    ),
    (46, "480", "Contribuția asiguratorie pentru muncă"),
    (
        60,
        "458",
        "CAS suportată de angajator / plătitorul de venit (art. 146 alin. (5^6) din CF)",
    ),
    (
        61,
        "459",
        "CASS suportată de angajator / plătitorul de venit (art. 168 alin. (6^1) din CF)",
    ),
    (
        28,
        "611",
        "Impozit pe veniturile din drepturi de proprietate intelectuală",
    ),
    (
        30,
        "451",
        "CAS datorată pentru venituri din drepturi de proprietate intelectuală",
    ),
    (
        31,
        "461",
        "CASS datorată pentru venituri din drepturi de proprietate intelectuală",
    ),
    (
        42,
        "469",
        "CASS datorată pentru venituri din arendarea bunurilor agricole",
    ),
    (
        43,
        "619",
        "Impozit pe veniturile din arendarea bunurilor agricole",
    ),
    (
        44,
        "471",
        "CASS datorată pentru venituri dintr-o asociere cu o persoană juridică, titlul II",
    ),
    (
        45,
        "622",
        "Impozit pe venitul dintr-o asociere cu o persoană juridică, titlul II",
    ),
    (
        0,
        "464",
        "CASS datorată pentru venituri dintr-o asociere cu o microîntreprindere",
    ),
    (
        0,
        "623",
        "Impozit pe venitul dintr-o asociere cu o microîntreprindere",
    ),
    (
        47,
        "481",
        "CAS datorată de angajator pentru condiții deosebite de muncă",
    ),
    (
        48,
        "482",
        "CAS datorată de angajator pentru condiții speciale de muncă",
    ),
    (
        51,
        "473",
        "CAS datorată pentru venituri din contracte de activitate sportivă",
    ),
    (
        52,
        "474",
        "CASS datorată pentru venituri din contracte de activitate sportivă",
    ),
    (
        53,
        "625",
        "Impozit pe veniturile din contracte de activitate sportivă",
    ),
];
/// `tip_rec`: why the return is filed. ANAF's validator takes 2, 4, 8 and 9 only on a
/// rectifying return, 5 only on an initial one and 3 on both. Kind 7 is for state agencies.
const KINDS: [u8; 6] = [2, 3, 4, 5, 8, 9];
/// The attributes that name the person or the element are not typed over.
const FIXED: [&str; 5] = ["xmlns", "cnpAsig", "idAsig", "cif", "A_codOblig"];

#[derive(Debug, Clone, Serialize)]
pub struct D112Field {
    /// `[CNP]/element#index@attribute`; empty for a value that cannot be typed.
    pub path: String,
    pub name: String,
    pub label: String,
    pub value: String,
    /// Typed by the accountant.
    pub typed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct D112Element {
    pub name: String,
    /// What the form calls the element.
    pub title: String,
    /// The start of the path of its fields.
    pub path: String,
    pub fields: Vec<D112Field>,
}

#[derive(Debug, Clone, Serialize)]
pub struct D112Person {
    pub cnp: String,
    pub name: String,
    pub elements: Vec<D112Element>,
}

/// A row of `A. Creanțe fiscale`. One that the payroll does not have stands with zeros.
#[derive(Debug, Clone, Serialize)]
pub struct D112Claim {
    /// 0 when the nomenclature of the reference program does not have it.
    pub position: u8,
    pub code: String,
    pub name: &'static str,
    pub fields: Vec<D112Field>,
}

/// The pages of the declaration as the reference program names them.
#[derive(Debug, Clone, Serialize)]
pub struct D112Screen {
    pub month: Month,
    pub rectifying: bool,
    /// `tip_rec`, or 0.
    pub kind: u8,
    pub claims: Vec<D112Claim>,
    /// `B + C.1` and `C.2 - C.5`.
    pub employer: Vec<D112Element>,
    pub people: Vec<D112Person>,
    pub typed: usize,
    /// What keeps the declaration from being filed.
    pub problems: Vec<String>,
}

fn label(element: &str, attribute: &str) -> String {
    LABELS
        .lines()
        .filter(|l| !l.starts_with('#'))
        .find_map(|line| {
            let mut fields = line.split('\t');
            let (of, key, text) = (fields.next()?, fields.next()?, fields.next()?);
            (of == element && key == attribute).then(|| text.to_owned())
        })
        .unwrap_or_else(|| attribute.to_owned())
}

fn set(node: &mut Node, attribute: &str, value: String) {
    match node.attributes.iter_mut().find(|a| a.0 == attribute) {
        Some(found) => found.1 = value,
        None => node.attributes.push((attribute.to_owned(), value)),
    }
}

fn number(node: &Node, attribute: &str) -> i64 {
    node.attribute(attribute).parse().unwrap_or(0)
}

/// Whether the return rectifies, and its `tip_rec`. The month decides; without it, `initial`.
fn return_kind(typed: &Fields, initial: bool) -> (bool, Option<u8>) {
    let rectifying = typed.get("rectifying").map_or(initial, |v| v == "1");
    let kind = typed.get("kind").and_then(|v| v.parse().ok());
    match kind.filter(|k| KINDS.contains(k)) {
        Some(5) => (false, Some(5)),
        Some(3) => (rectifying, Some(3)),
        Some(kind) => (true, Some(kind)),
        None => (rectifying, None),
    }
}

/// The path of an obligation, by its code.
fn claim_path(code: &str) -> String {
    format!("/angajatorA+{code}")
}

/// An obligation that the payroll does not have.
fn empty_claim(code: &str) -> Node {
    let budget = if code == "480" {
        "20470300XX"
    } else {
        "5503XXXXXX"
    };
    let mut node = Node {
        name: "angajatorA".to_owned(),
        ..Node::default()
    };
    for (name, value) in [
        ("A_codOblig", code),
        ("A_codBugetar", budget),
        ("A_datorat", "0"),
        ("A_deductibil", "0"),
        ("A_scutit", "0"),
        ("A_plata", "0"),
    ] {
        set(&mut node, name, value.to_owned());
    }
    node
}

/// Adds the obligations that only the accountant typed.
fn add_typed_claims(employer: &mut Node, typed: &Fields) {
    for (_, code, _) in CLAIMS {
        let prefix = format!("x:{}@", claim_path(code));
        let written = typed
            .range(prefix.clone()..)
            .take_while(|(key, _)| key.starts_with(&prefix))
            .any(|(_, value)| value != "0");
        let is_claim = |c: &Node| c.name == "angajatorA";
        let known = |c: &Node| is_claim(c) && c.attribute("A_codOblig") == code;
        if written && !employer.children.iter().any(known) {
            let at = employer
                .children
                .iter()
                .rposition(is_claim)
                .map_or(0, |i| i + 1);
            employer.children.insert(at, empty_claim(code));
        }
    }
}

/// The elements of a person or of the employer with the path of each.
fn paths(owner: &str, parent: &Node) -> Vec<(String, usize)> {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    parent
        .children
        .iter()
        .enumerate()
        .filter(|(_, c)| c.name != "asigurat" && c.name != "angajator")
        .map(|(at, c)| {
            let index = seen.entry(c.name.as_str()).or_default();
            let path = format!("{owner}/{}#{index}", c.name);
            *index += 1;
            (path, at)
        })
        .collect()
}

/// Writes the typed values over the elements. A change of an obligation also changes what
/// is to pay and the control sum.
fn apply(root: &mut Node, typed: &Fields) -> usize {
    let mut used = 0;
    let change = |node: &mut Node, path: &str, used: &mut usize| {
        let prefix = format!("x:{path}@");
        for (key, value) in typed.range(prefix.clone()..) {
            let Some(attribute) = key.strip_prefix(&prefix) else {
                break;
            };
            set(node, attribute, value.clone());
            *used += 1;
        }
    };
    let mut obligations = false;
    if let Some(employer) = root.children.iter_mut().find(|c| c.name == "angajator") {
        add_typed_claims(employer, typed);
        change(employer, "/angajator#0", &mut used);
        for (path, at) in paths("", employer) {
            let node = &mut employer.children[at];
            let before = used;
            change(node, &path, &mut used);
            // Values typed before the obligations had paths by code are read by their place.
            let by_code = claim_path(node.attribute("A_codOblig"));
            if node.name == "angajatorA" {
                change(node, &by_code, &mut used);
            }
            if node.name == "angajatorA" && used > before {
                obligations = true;
                let pay_typed = |path: &str| typed.contains_key(&format!("x:{path}@A_plata"));
                if !pay_typed(&path) && !pay_typed(&by_code) {
                    let pay = number(node, "A_datorat")
                        - number(node, "A_deductibil")
                        - number(node, "A_scutit");
                    set(node, "A_plata", pay.max(0).to_string());
                }
            }
        }
        if obligations {
            let total: i64 = employer
                .children
                .iter()
                .filter(|c| c.name == "angajatorA")
                .map(|c| number(c, "A_plata"))
                .sum();
            set(employer, "totalPlata_A", total.to_string());
        }
    }
    for person in root.children.iter_mut().filter(|c| c.name == "asigurat") {
        let cnp = person.attribute("cnpAsig").to_owned();
        change(person, &format!("{cnp}/asigurat#0"), &mut used);
        for (path, at) in paths(&cnp, person) {
            change(&mut person.children[at], &path, &mut used);
        }
    }
    used
}

fn element(node: &Node, path: &str, typed: &Fields) -> D112Element {
    D112Element {
        name: node.name.clone(),
        title: label(&node.name, "*"),
        path: path.to_owned(),
        fields: node
            .attributes
            .iter()
            .filter(|(name, _)| name != "xmlns")
            .map(|(name, value)| {
                let own = format!("{path}@{name}");
                D112Field {
                    typed: typed.contains_key(&format!("x:{own}")),
                    path: if FIXED.contains(&name.as_str()) {
                        String::new()
                    } else {
                        own
                    },
                    name: name.clone(),
                    label: label(&node.name, name),
                    value: value.clone(),
                }
            })
            .collect(),
    }
}

fn write(w: &mut Writer, node: &Node) {
    if node.children.is_empty() {
        w.empty(&node.name, &node.attributes);
    } else {
        w.open(&node.name, &node.attributes);
        for child in &node.children {
            write(w, child);
        }
        w.close();
    }
}

impl Ledger {
    fn d112_typed(&self, month: Month) -> Result<Fields> {
        self.declaration_fields(FORM, &month.to_string())
    }

    /// The file with what was typed, and whether it rectifies. Nothing is kept: this is
    /// all that a user who may not change the payroll gets.
    pub fn declaration_112_copy(
        &self,
        company: &Company,
        payroll: i64,
    ) -> Result<(XmlFile, Month, bool)> {
        let file = self.declaration_112_xml(company, payroll)?;
        let month = self.payroll(payroll)?.month;
        let (file, rectifying) = self.typed_over(file, month)?;
        Ok((file, month, rectifying))
    }

    /// What the editable form of ANAF takes: the declaration with what was typed over it,
    /// also while something is still missing in it.
    pub(crate) fn declaration_112_form_data(
        &self,
        company: &Company,
        payroll: i64,
    ) -> Result<XmlFile> {
        let (draft, none) = self.declaration_112_draft(company, payroll)?;
        refuse_if(none)?;
        let month = self.payroll(payroll)?.month;
        Ok(self.typed_over(draft.file, month)?.0)
    }

    /// The file with what was typed over it, and whether it rectifies.
    fn typed_over(&self, file: XmlFile, month: Month) -> Result<(XmlFile, bool)> {
        let XmlFile { name, xml } = file;
        let mut root = xml::parse(xml.as_bytes())?;
        let typed = self.d112_typed(month)?;
        apply(&mut root, &typed);
        let (rectifying, kind) = return_kind(&typed, root.attribute("d_rec") == "1");
        set(&mut root, "d_rec", u8::from(rectifying).to_string());
        if let Some(kind) = kind {
            set(&mut root, "tip_rec", kind.to_string());
        }
        let mut w = Writer::new();
        write(&mut w, &root);
        let file = XmlFile {
            name,
            xml: w.finish(),
        };
        Ok((file, rectifying))
    }

    /// The declaration as a file. A rectifying one on the day of the initial one is
    /// asked about, because ANAF does not take both on one day.
    pub fn declaration_112_file(
        &mut self,
        actor: &Actor,
        company: &Company,
        payroll: i64,
        today: NaiveDate,
    ) -> Result<XmlFile> {
        let (file, month, rectifying) = self.declaration_112_copy(company, payroll)?;
        let key = format!("d112.initial.{month}");
        if rectifying && self.setting(&key)? == Some(today.to_string()) {
            actor.confirm(
                "Declarația inițială a lunii a fost generată azi. ANAF nu primește în aceeași zi \
                 o declarație inițială și una rectificativă. Generați totuși rectificativa?"
                    .to_owned(),
            )?;
        }
        let tx = self.write()?;
        if !rectifying {
            put_setting(&tx, &key, &today.to_string())?;
        }
        log(&tx, actor, "declarația 112", &month.to_string())?;
        tx.commit()?;
        Ok(file)
    }

    pub fn declaration_112_screen(&self, company: &Company, payroll: i64) -> Result<D112Screen> {
        let (Draft { file, problems }, _) = self.declaration_112_draft(company, payroll)?;
        let month = self.payroll(payroll)?.month;
        let mut root = xml::parse(file.xml.as_bytes())?;
        let typed = self.d112_typed(month)?;
        let count = apply(&mut root, &typed);
        let (rectifying, kind) = return_kind(&typed, root.attribute("d_rec") == "1");
        let mut found: BTreeMap<String, Vec<D112Field>> = BTreeMap::new();
        let mut employer = Vec::new();
        let mut people = Vec::new();
        for child in &root.children {
            if child.name == "angajator" {
                employer.push(element(child, "/angajator#0", &typed));
                for (path, at) in paths("", child) {
                    let node = &child.children[at];
                    if node.name == "angajatorA" {
                        let code = node.attribute("A_codOblig").to_owned();
                        let fields = element(node, &claim_path(&code), &typed).fields;
                        found.insert(code, fields);
                    } else {
                        employer.push(element(node, &path, &typed));
                    }
                }
            } else if child.name == "asigurat" {
                let cnp = child.attribute("cnpAsig").to_owned();
                let mut elements = vec![element(child, &format!("{cnp}/asigurat#0"), &typed)];
                for (path, at) in paths(&cnp, child) {
                    elements.push(element(&child.children[at], &path, &typed));
                }
                people.push(D112Person {
                    name: format!(
                        "{} {}",
                        child.attribute("numeAsig"),
                        child.attribute("prenAsig")
                    ),
                    cnp,
                    elements,
                });
            }
        }
        // As the reference program, every obligation stands on the page; those of the month come first.
        let mut claims: Vec<D112Claim> = CLAIMS
            .iter()
            .map(|&(position, code, name)| D112Claim {
                position,
                code: code.to_owned(),
                name,
                fields: found.remove(code).unwrap_or_else(|| {
                    element(&empty_claim(code), &claim_path(code), &typed).fields
                }),
            })
            .collect();
        claims.sort_by_key(|c| {
            let due = c.fields.iter().find(|f| f.name == "A_datorat");
            due.is_none_or(|f| f.value == "0")
        });
        Ok(D112Screen {
            month,
            rectifying,
            kind: kind.unwrap_or(0),
            claims,
            employer,
            people,
            typed: count,
            problems,
        })
    }

    /// Writes values over the declaration of a payroll. An empty value gives the computed
    /// one back.
    pub fn save_declaration_112(
        &mut self,
        actor: &Actor,
        payroll: i64,
        changes: &BTreeMap<String, String>,
    ) -> Result<()> {
        let month = self.payroll(payroll)?.month;
        let mut fields = Fields::new();
        for (path, value) in changes {
            if path == "rectifying" {
                fields.insert(path.clone(), value.clone());
                continue;
            }
            if path == "kind" {
                if !value.is_empty() && !KINDS.iter().any(|k| k.to_string() == *value) {
                    return Err(Error::OutOfRange("Felul declarației"));
                }
                fields.insert(path.clone(), value.clone());
                continue;
            }
            let attribute = path.rsplit_once('@').map(|p| p.1).unwrap_or_default();
            let known = !attribute.is_empty()
                && !FIXED.contains(&attribute)
                && attribute
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !known || !path.contains('/') {
                return Err(Error::OutOfRange("Câmp D112"));
            }
            fields.insert(format!("x:{path}"), value.clone());
        }
        self.save_declaration_fields(actor, FORM, &month.to_string(), &fields)
    }

    /// `Actualizare date`: drops what was typed over the declaration.
    pub fn reset_declaration_112(&mut self, actor: &Actor, payroll: i64) -> Result<()> {
        let month = self.payroll(payroll)?.month;
        let cleared = self
            .d112_typed(month)?
            .into_keys()
            .filter(|k| k.starts_with("x:"))
            .map(|k| (k, String::new()))
            .collect();
        self.save_declaration_fields(actor, FORM, &month.to_string(), &cleared)
    }
}
