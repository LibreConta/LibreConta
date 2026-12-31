//! The two versions of a record that both programs changed, in the words of the screens, so
//! that the user can choose between them.

use serde::Serialize;

use super::rows::{Cell, Row, Unit};
use super::script::{Present, Writer};
use crate::Result;
use crate::firebird::Value;

/// One thing in which the versions differ. Empty is what a side does not have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Version {
    pub what: String,
    pub here: String,
    pub there: String,
}

/// The columns that a person knows, with their names.
const NAMES: [(&str, &str); 63] = [
    ("DENUMIRE", "Denumire"),
    ("COD_FISCAL", "Cod fiscal"),
    ("REG_COM", "Nr. Reg. Com."),
    ("ANALITIC", "Cont analitic"),
    ("ADRESA", "Adresă"),
    ("LOCALITATE", "Localitate"),
    ("JUDET", "Județ"),
    ("TARA", "Țara"),
    ("TEL", "Telefon"),
    ("EMAIL", "Email"),
    ("BANCA", "Banca"),
    ("CONT_BANCA", "Cont bancar"),
    ("AGENT", "Agent"),
    ("GRUPA", "Grupa"),
    ("ZS", "Zile scadență"),
    ("DISCOUNT", "Discount"),
    ("C_LIMIT", "Limită de sold"),
    ("BLOCAT", "Blocat"),
    ("INF_SUPL", "Informații suplimentare"),
    ("INF_SUPLM", "Informații suplimentare"),
    ("TEXT_SUPL", "Informații suplimentare"),
    ("UM", "UM"),
    ("TVA", "TVA"),
    ("PRET_VANZ", "Preț de vânzare"),
    ("PRET_V_TVA", "Preț cu TVA"),
    ("COD_BARE", "Cod bare"),
    ("DEN_TIP", "Tip"),
    ("NR_INTRARE", "Număr"),
    ("NR_IESIRE", "Număr"),
    ("NR", "Număr"),
    ("DATA", "Data"),
    ("SCADENT", "Scadent"),
    ("BAZA_TVA", "Valoare"),
    ("TOTAL", "Total"),
    ("NEACHITAT", "Neachitat"),
    ("VALIDAT", "Validat"),
    ("COD_VALUTA", "Moneda"),
    ("CURS", "Curs"),
    ("CURS_TVA", "Curs factură"),
    ("VAL_VAL", "Valoare în valută"),
    ("TAXA", "Taxă vamală"),
    ("COMISION", "Comision vamal"),
    ("ACCIZE", "Accize"),
    ("EXPLICATIE", "Explicație"),
    ("CONT_INCH", "Cont de închidere"),
    ("DATA_INCH", "Luni blocate până la"),
    ("NR_INT", "Număr"),
    ("PV_VECHI", "Preț vechi"),
    ("PV_NOU", "Preț nou"),
    ("NRINV", "Nr. inv."),
    ("CODCLS", "Cod clasă"),
    ("VAL", "Valoare intrare"),
    ("VALRAM", "Val. rămasă"),
    ("DURATA_N", "Durată (luni)"),
    ("DUR_RAM", "Durată rămasă"),
    ("TIP_AM", "Tip amortizare"),
    ("CONT_AM", "Cont amortizare"),
    ("CONT_CH", "Cont cheltuială"),
    ("NR_DOC", "Număr"),
    ("DATA_SF", "Până la data"),
    ("DURATA", "Durata (luni)"),
    ("VALOARE", "Valoare"),
    ("VAL_RAM", "Valoare rămasă"),
];
/// How many differences are said.
const SAID: usize = 8;

fn number(units: i128, places: usize) -> String {
    let ten = 10_u128.pow(u32::try_from(places).unwrap_or(0));
    let (whole, part) = (units.unsigned_abs() / ten, units.unsigned_abs() % ten);
    let part = format!("{part:0places$}");
    // Two decimals at least when there are any, and no zeros after them.
    let kept = part.trim_end_matches('0').len().max(2).min(places);
    let sign = if units < 0 { "-" } else { "" };
    if places == 0 || part[..kept].bytes().all(|b| b == b'0') && places != 2 {
        return format!("{sign}{whole}");
    }
    format!("{sign}{whole}.{}", &part[..kept])
}

fn of_cell(column: &str, cell: &Cell) -> String {
    match cell {
        Cell::Null | Cell::Of(_) => String::new(),
        Cell::Text(_) if column == "VALIDAT" => "da".to_owned(),
        Cell::Text(text) => text.clone(),
        Cell::Number(n, places) => number(i128::from(*n), usize::from(*places)),
        Cell::Day(day) => day.format("%d.%m.%Y").to_string(),
    }
}

fn of_value(column: &str, value: Option<&Value>) -> String {
    match value {
        Some(Value::Text(text)) if column == "VALIDAT" && !text.trim().is_empty() => {
            "da".to_owned()
        }
        Some(Value::Text(text)) => text.trim().to_owned(),
        Some(Value::Number(0, _)) => String::new(),
        Some(Value::Number(n, scale)) => number(i128::from(*n), usize::from(scale.unsigned_abs())),
        Some(Value::Real(r)) => format!("{r:.2}"),
        Some(Value::Date(day)) => day.format("%d.%m.%Y").to_string(),
        Some(Value::Moment(moment)) => moment.format("%d.%m.%Y").to_string(),
        _ => String::new(),
    }
}

/// A line or an entry in one text.
fn line(table: &str, text: impl Fn(&str) -> String) -> Option<(&'static str, String)> {
    let side = |column: &str| match text(column) {
        empty if empty.is_empty() => "%".to_owned(),
        account => account,
    };
    Some(match table {
        "REGISTRU" => (
            "Articol contabil",
            format!(
                "{} {} = {} {} {}",
                text("DATA"),
                side("CONT_D"),
                side("CONT_C"),
                text("SUMA"),
                text("EXPLICATIE")
            ),
        ),
        "INTR_DET" | "IES_DET" => (
            "Linie",
            format!(
                "{}: {} x {} = {}",
                text("DENUMIRE"),
                text("CANTITATE"),
                text("PRET_UNITAR"),
                text("TOTAL")
            ),
        ),
        "ART_ANTE" => (
            "Componentă",
            format!("{}: {}", text("DENUMIRE"), text("CANTITATE")),
        ),
        "INTRD_DET" | "EXPORT_DET" => (
            "Linie",
            format!(
                "{}: {} x {} = {}",
                text("DENUMIRE"),
                text("CANTITATE"),
                text("PU_VAL"),
                text("VAL_VAL")
            ),
        ),
        "INTRARI_ASOC" => (
            "Factură asociată",
            format!(
                "{} {}: {}",
                text("NR_INTRARE"),
                text("DENUMIRE"),
                text("TOTAL")
            ),
        ),
        "TRAN_DET" | "BON_DET" | "INV_DET" | "CASARE_DET" => (
            "Linie",
            format!("{}: {}", text("DENUMIRE"), text("CANTITATE")),
        ),
        _ => return None,
    })
}

/// What differs between a record here and the rows of SAGA.
pub(super) fn versions(writer: &mut Writer<'_, '_>, unit: &Unit) -> Result<Vec<Version>> {
    let mut found = Vec::new();
    let mut here: Vec<(&str, String)> = Vec::new();
    let mut there: Vec<(&str, String)> = Vec::new();
    for (rows, present) in writer.side_by_side(unit)? {
        let table = rows
            .first()
            .map(|r| r.table)
            .or(present.first().map(|p| p.0));
        let Some(table) = table else { continue };
        if line(table, |_| String::new()).is_some() {
            here.extend(
                rows.iter()
                    .filter_map(|r| line(table, |c| of_cell(c, r.cell(c)))),
            );
            there.extend(
                present
                    .iter()
                    .filter_map(|p| line(table, |c| of_value(c, p.1.get(c)))),
            );
        } else if let [row] = rows.as_slice() {
            let other = present.first().map(|p| &p.1);
            fields(row, other, &mut found);
        }
    }
    // The same lines on both sides say nothing.
    let mut only_there = there;
    let mut only_here = Vec::new();
    for one in here {
        match only_there.iter().position(|o| same(&o.1, &one.1)) {
            Some(at) => {
                only_there.remove(at);
            }
            None => only_here.push(one),
        }
    }
    let count = only_here.len().max(only_there.len());
    for at in 0..count {
        let (a, b) = (only_here.get(at), only_there.get(at));
        found.push(Version {
            what: a.or(b).map_or("", |v| v.0).to_owned(),
            here: a.map_or_else(String::new, |v| v.1.clone()),
            there: b.map_or_else(String::new, |v| v.1.clone()),
        });
    }
    let more = found.len().saturating_sub(SAID);
    found.truncate(SAID);
    if more > 0 {
        found.push(Version {
            what: format!("și încă {more}"),
            here: String::new(),
            there: String::new(),
        });
    }
    Ok(found)
}

fn same(a: &str, b: &str) -> bool {
    super::script::letters(a).to_lowercase() == super::script::letters(b).to_lowercase()
}

fn fields(row: &Row, other: Option<&Present>, found: &mut Vec<Version>) {
    for (column, cell) in &row.cells {
        let Some((_, name)) = NAMES.iter().find(|n| n.0 == *column) else {
            continue;
        };
        let here = of_cell(column, cell);
        let there = of_value(column, other.and_then(|o| o.get(*column)));
        if !same(&here, &there) {
            found.push(Version {
                what: (*name).to_owned(),
                here,
                there,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::number;

    #[test]
    fn numbers_are_read_like_on_the_screens() {
        assert_eq!(number(8_000, 2), "80.00");
        assert_eq!(number(-50, 2), "-0.50");
        assert_eq!(number(3_000, 3), "3");
        assert_eq!(number(12_505, 4), "1.2505");
        assert_eq!(number(505_000, 4), "50.50");
        assert_eq!(number(21, 0), "21");
    }
}
