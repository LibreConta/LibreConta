//! Invoices from a table (XLSX, XLS, CSV, TXT or DBF). Each row is one line of an invoice,
//! and its columns are named like the tags of the XML file: FurnizorNume, FurnizorCIF,
//! ClientNume, ClientCIF, FacturaNumar, FacturaData, Descriere, Cantitate, Pret and the
//! others, or are matched to them by hand. The rows of one supplier, customer, number and
//! date make one invoice.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::Result;
use crate::import::{ImportKind, ImportOptions, number};
use crate::import_file::{Fields, FileData, Record, field_name};

/// The tags of an invoice header; every other column belongs to the line.
const HEADER: [&str; 4] = ["furnizor", "client", "factura", "guidfactura"];
/// The line tags with numbers, which a table may write as `1.234,5`.
const NUMBERS: [&str; 7] = [
    "cantitate",
    "pret",
    "valoare",
    "tva",
    "total",
    "proctva",
    "pretvanzare",
];
const DATES: [&str; 2] = ["facturadata", "facturascadenta"];

fn of_header(column: &str) -> bool {
    // `CodArticolFurnizor` and `CodArticolClient` are tags of a line.
    HEADER.iter().any(|h| column.starts_with(h))
}

/// The day of a text such as `05.01.2026 14:30`, as the exports of platforms write it.
fn day(value: &str) -> &str {
    match value.split_once([' ', 'T']) {
        Some((day, time)) if time.contains(':') => day,
        _ => value,
    }
}

/// The tag of a column named as the reference program names it in its own import window. `selling` is a
/// table of the company's invoices, whose tax code and article code are the client's side.
fn usual(column: &str, selling: bool) -> Option<&'static str> {
    Some(match column {
        "nriesire" | "nrintrare" => "facturanumar",
        "data" => "facturadata",
        "client" => "clientnume",
        "furnizor" => "furnizornume",
        "codfiscal" if selling => "clientcif",
        "codfiscal" => "furnizorcif",
        "denumire" => "descriere",
        "cod" if selling => "codarticolfurnizor",
        "cod" => "codarticolclient",
        "ptva" => "proctva",
        "tip" => "facturatip",
        "infsuplm" => "facturainformatiisuplimentare",
        "textsupl" => "informatiisuplimentare",
        _ => return None,
    })
}

/// The table as the records of an XML file of invoices, in the order of their first rows.
/// A table without columns of a supplier holds sales of the company, and one without a
/// quantity sells one of each.
pub(crate) fn grouped(data: &FileData, options: &ImportOptions) -> Result<FileData> {
    let allowed = ImportKind::Invoices.fields();
    let chosen: HashSet<&str> = options
        .mapping
        .values()
        .map(String::as_str)
        .filter(|tag| allowed.contains(tag))
        .collect();
    // What each column of the file is, by its name in the records. A column that was not
    // matched keeps its own name or takes the tag of the reference program's name, unless that is one of
    // the choices.
    let own_names: HashSet<String> = data.columns.iter().map(|c| field_name(c)).collect();
    let selling = ["client", "clientnume", "nriesire"]
        .iter()
        .any(|name| own_names.contains(*name));
    let names: BTreeMap<String, String> = data
        .columns
        .iter()
        .filter_map(|column| {
            let own = field_name(column);
            let picked = options.mapping.get(column);
            let tag = match picked.filter(|tag| chosen.contains(tag.as_str())) {
                Some(tag) => tag.clone(),
                None if !chosen.is_empty()
                    && (allowed.contains(&own.as_str()) || chosen.contains(own.as_str())) =>
                {
                    return None;
                }
                None => usual(&own, selling)
                    .filter(|tag| !own_names.contains(*tag) && !chosen.contains(tag))
                    .map_or_else(|| own.clone(), str::to_owned),
            };
            Some((own, tag))
        })
        .collect();
    let has = |tag: &str| names.values().any(|n| n == tag);
    let own_sales = !has("furnizornume") && !has("furnizorcif") && has("clientnume");
    let one_each = !has("cantitate");
    let mut records: Vec<Record> = Vec::new();
    let mut found: HashMap<[String; 4], usize> = HashMap::new();
    for row in &data.records {
        let (mut head, mut line) = (Fields::new(), Fields::new());
        for (column, value) in &row.fields {
            let Some(column) = names.get(column) else {
                continue;
            };
            let value = value.trim();
            if DATES.contains(&column.as_str()) {
                head.insert(column.clone(), day(value).to_owned());
            } else if of_header(column) {
                head.insert(column.clone(), value.to_owned());
            } else if NUMBERS.contains(&column.as_str()) && !value.is_empty() {
                line.insert(column.clone(), number(value));
            } else {
                line.insert(column.clone(), value.to_owned());
            }
        }
        if own_sales {
            head.insert("furnizorcif".to_owned(), options.company_tax_code.clone());
        }
        if one_each {
            line.insert("cantitate".to_owned(), "1".to_owned());
        }
        let get = |name: &str| head.get(name).cloned().unwrap_or_default();
        let either = |first: &str, second: &str| {
            let code = get(first);
            if code.is_empty() { get(second) } else { code }
        };
        let key = [
            either("furnizorcif", "furnizornume"),
            either("clientcif", "clientnume"),
            get("facturanumar"),
            get("facturadata"),
        ];
        // A row without a number stays alone, so that it is refused by itself.
        let known = (!key[2].is_empty())
            .then(|| found.get(&key).copied())
            .flatten();
        match known {
            Some(at) => records[at].lines.push(line),
            None => {
                found.insert(key, records.len());
                records.push(Record {
                    fields: head,
                    lines: vec![line],
                });
            }
        }
    }
    Ok(FileData {
        root: "facturi".to_owned(),
        columns: data.columns.clone(),
        records,
    })
}
