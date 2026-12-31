//! What differs between the interface programs that the reference program names: which registers each one
//! serves, how its files are named, and what it answers. The lines of the receipt are written
//! in `cash_register`.
//!
//! Sources, public, read on 2026-12-28:
//! - DxPrint: <https://www.dxprint.ro/docs/format-bon>, <https://www.dxprint.ro/docs/configurare>
//! - FiscalWire: <https://www.rvx.ro/download/utils/manual_fiscalwire.pdf>
//! - Fisco: <https://fisco.ro/manual-fisco>
//! - SuccesM7DRV: the distributor's manual "SuccesM7_DRV V5.4" and its sample files, as
//!   republished at <https://github.com/FSA123/GraceApp/tree/main/SuccesDrv7_V5.4>
//! - FiscalNet: <https://driverfiscal.ro/wp-content/uploads/2024/04/Documentatie.pdf>
//!
//! For FprWin, KFprint, ServerTremol and QFiscal no line syntax was found published, so no
//! file is written for them.
//!
//! None of these programs gets an X or Z report from here: there is no screen that asks the
//! register for one.

use serde::Serialize;

use crate::cash_register::{FiscalProtocol, FiscalSettings, ReceiptCustomer, printable};
use crate::receipt_send::ReceiptAnswer;
use crate::{Error, Result};

impl FiscalProtocol {
    /// The value of the setting.
    pub(crate) const fn id(self) -> &'static str {
        match self {
            FiscalProtocol::Fiscalnet => "fiscalnet",
            FiscalProtocol::Fprint => "fprint",
            FiscalProtocol::Dxprint => "dxprint",
            FiscalProtocol::Succesm7 => "succesm7",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<FiscalProtocol> {
        [
            FiscalProtocol::Fiscalnet,
            FiscalProtocol::Fprint,
            FiscalProtocol::Dxprint,
            FiscalProtocol::Succesm7,
        ]
        .into_iter()
        .find(|p| p.id() == id)
    }

    const fn title(self) -> &'static str {
        match self {
            FiscalProtocol::Fiscalnet => "FiscalNet",
            FiscalProtocol::Fprint => "FiscalWire sau Fisco",
            FiscalProtocol::Dxprint => "DxPrint",
            FiscalProtocol::Succesm7 => "SuccesM7DRV",
        }
    }

    /// The name of a command file. `mark` tells it from every other file.
    pub fn file_name(self, mark: &str) -> String {
        match self {
            FiscalProtocol::Fiscalnet => format!("bon-{mark}.txt"),
            FiscalProtocol::Fprint | FiscalProtocol::Dxprint => format!("bon-{mark}.inp"),
            // SuccesM7DRV takes `ONLINE*.TXT`, as its settings file is delivered.
            FiscalProtocol::Succesm7 => format!("ONLINE_{mark}.TXT"),
        }
    }

    /// The files in which the program can answer a command file, the telling one first.
    pub(crate) fn answer_names(self, command: &str) -> Vec<String> {
        let stem = command.split_once('.').map_or(command, |(stem, _)| stem);
        match self {
            FiscalProtocol::Fiscalnet => vec![command.to_owned()],
            // `.nrb` has the numbers of a printed receipt; else the copy with the statuses,
            // under the same name or as `.txt`.
            FiscalProtocol::Fprint | FiscalProtocol::Dxprint => vec![
                format!("{stem}.nrb"),
                command.to_owned(),
                format!("{stem}.txt"),
            ],
            // `ONLINE_x.TXT` is answered in `ERROR_x.TXT`, also when all went well.
            FiscalProtocol::Succesm7 => vec![command.replacen("ONLINE", "ERROR", 1)],
        }
    }
}

/// A cash register of the reference program's list and the programs whose file is written here.
#[derive(Debug, Serialize)]
pub struct RegisterPrograms {
    pub register: &'static str,
    pub programs: &'static [FiscalProtocol],
    /// For the user: what to use in place of a program of the reference program that is not served.
    pub note: &'static str,
}

const fn register(
    register: &'static str,
    programs: &'static [FiscalProtocol],
    note: &'static str,
) -> RegisterPrograms {
    RegisterPrograms {
        register,
        programs,
        note,
    }
}

const NET: &[FiscalProtocol] = &[FiscalProtocol::Fiscalnet];
const UNSERVED: &str = "Niciun program din listă nu scrie că servește această casă.";

/// DxPrint serves Daisy registers too, as its documentation says; the reference program lists only FiscalNet.
pub const REGISTERS: [RegisterPrograms; 15] = [
    register(
        "DATECS",
        &[
            FiscalProtocol::Fiscalnet,
            FiscalProtocol::Fprint,
            FiscalProtocol::Dxprint,
        ],
        "În loc de KFprint folosiți unul dintre programele din listă.",
    ),
    register(
        "ACTIVA",
        NET,
        "În loc de FprWin, KFprint sau ServerTremol folosiți FiscalNet.",
    ),
    register("PARTNER", NET, ""),
    register("INCOTEX SUCCES M7", &[FiscalProtocol::Succesm7], ""),
    register("CUSTOM", NET, ""),
    register(
        "DAISY",
        &[FiscalProtocol::Fiscalnet, FiscalProtocol::Dxprint],
        "",
    ),
    register("OLIVETTI", NET, ""),
    register(
        "SAMSUNG",
        &[],
        "Formatul fișierului pentru QFiscal nu este publicat. Niciun alt program din listă nu \
         servește această casă.",
    ),
    register("EUROPRINTER", &[], UNSERVED),
    register("ELTRADE", &[], UNSERVED),
    register("OPTIMUS", &[], UNSERVED),
    register("CHD", &[], UNSERVED),
    register("ELKA", &[], UNSERVED),
    register("XKUBE", &[], UNSERVED),
    register("ACLAS", &[], UNSERVED),
];

/// Refuses a program that does not serve the register of the company.
pub(crate) fn check_register(register: &str, protocol: FiscalProtocol) -> Result<()> {
    let Some(known) = REGISTERS.iter().find(|r| r.register == register) else {
        return Ok(());
    };
    if known.programs.contains(&protocol) {
        return Ok(());
    }
    if known.programs.is_empty() {
        return Err(Error::Invalid(format!(
            "Pentru casa de marcat {register} formatul fișierului nu este publicat. Programul \
             nu îl poate genera"
        )));
    }
    let titles: Vec<&str> = known.programs.iter().map(|p| p.title()).collect();
    Err(Error::Invalid(format!(
        "Casa de marcat {register} nu se folosește cu {}. Alegeți în Setări comerciale: {}",
        protocol.title(),
        titles.join(", ")
    )))
}

/// The lines of SuccesM7DRV before the articles: the customer, when the receipt has one, and
/// the opening of the receipt.
pub(crate) fn succes_opening(settings: &FiscalSettings, customer: &ReceiptCustomer) -> Vec<String> {
    let open = format!("0;{};{};1", settings.operator, settings.password);
    let code = printable(&customer.tax_code, 21).replace(' ', "");
    if code.is_empty() {
        return vec![open];
    }
    vec![
        format!(
            "40;{};{code};{}",
            printable(&customer.name, 32),
            printable(&customer.address, 28)
        ),
        // `I`: the receipt shows the customer of the line before.
        format!("{open};I"),
    ]
}

/// The code of a unit that SuccesM7 knows; any other unit is printed as written.
pub(crate) fn succes_unit(unit: &str) -> String {
    let code = match unit {
        "buc" => "2",
        "kg" => "3",
        "m" => "4",
        "l" => "5",
        "mp" => "6",
        "bax" => "7",
        "mc" => "8",
        _ => return format!("{unit:.6}"),
    };
    code.to_owned()
}

fn printed(number: &str, z: &str) -> ReceiptAnswer {
    ReceiptAnswer {
        found: true,
        ok: true,
        number: number.trim().to_owned(),
        z: z.trim().to_owned(),
        error: String::new(),
    }
}

fn refused(error: impl Into<String>) -> ReceiptAnswer {
    ReceiptAnswer {
        found: true,
        error: error.into(),
        ..ReceiptAnswer::default()
    }
}

/// What a file of the program says about a receipt; none while it says nothing yet, as a
/// command file that was not run or one that is still being written.
pub fn read_answer(protocol: FiscalProtocol, text: &str) -> Option<ReceiptAnswer> {
    let lines: Vec<&str> = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let first = *lines.first()?;
    let mut answer = match protocol {
        FiscalProtocol::Fiscalnet => fiscalnet_answer(first, &lines)?,
        FiscalProtocol::Fprint | FiscalProtocol::Dxprint => fprint_answer(first, &lines)?,
        FiscalProtocol::Succesm7 => succes_answer(first, &lines)?,
    };
    for (field, most) in [
        (&mut answer.error, 500),
        (&mut answer.number, 100),
        (&mut answer.z, 100),
    ] {
        *field = field.chars().take(most).collect();
    }
    Some(answer)
}

/// `BONOK=1` or `BONOK=0`, then the number of the receipt or the error.
fn fiscalnet_answer(first: &str, lines: &[&str]) -> Option<ReceiptAnswer> {
    if !first.starts_with("BONOK=") {
        return None;
    }
    if first == "BONOK=1" {
        let number = lines.get(1).copied().unwrap_or_default();
        return Some(printed(number.strip_prefix("NRBON=").unwrap_or(number), ""));
    }
    Some(refused(lines[1..].join(" ")))
}

/// The answers of DxPrint, FiscalWire and Fisco to an FPrint file.
fn fprint_answer(first: &str, lines: &[&str]) -> Option<ReceiptAnswer> {
    // The `.nrb` file: `OK;Z=38|NR=503|...`, or a receipt given up at the bank terminal.
    if let Some(rest) = first.strip_prefix("OK;") {
        let value = |key| {
            rest.split('|')
                .find_map(|f| f.trim().strip_prefix(key))
                .unwrap_or_default()
        };
        return Some(printed(value("NR="), value("Z=")));
    }
    if first.starts_with("CANCELED;") {
        return Some(refused("Bonul a fost anulat"));
    }
    // Fisco answers a printed receipt with its numbers only.
    if first.starts_with("[Answer]") {
        let value = |key| {
            lines
                .iter()
                .flat_map(|l| l.split_whitespace())
                .find_map(|w| w.strip_prefix(key))
                .unwrap_or_default()
        };
        return Some(printed(value("SlipNumber="), value("nZrep=")));
    }
    // The copy of the command file, with a status in the service field of each line.
    let (mut done, mut waiting, mut faults) = (false, false, Vec::new());
    for line in lines {
        match status(line) {
            Some("Ok") => done = true,
            // The register has no such command; not an error.
            Some("No") => {}
            Some(s) if s == "Sd" || s.starts_with("Er") => faults.push(reason(line)),
            Some(_) => waiting = true,
            // A line that is no command is a message, as for missing paper.
            None => faults.push(line),
        }
    }
    if !faults.is_empty() {
        Some(refused(faults.join(" ")))
    } else if done && !waiting {
        Some(printed("", ""))
    } else {
        None
    }
}

/// The third part of the service field of a command line, `S,1,serial,line,Ok;...`; none for
/// a line that is not a command.
fn status(line: &str) -> Option<&str> {
    let mut start = line.chars();
    if !(start.next()?.is_ascii_uppercase() && matches!(start.next(), Some(',') | None)) {
        return None;
    }
    let head = line.split(';').next().unwrap_or(line);
    Some(head.split(',').nth(4).unwrap_or("__"))
}

/// The reason that the program writes after the last field of a refused line; the whole line
/// when it gives none.
fn reason(line: &str) -> &str {
    let end = line.rsplit(';').next().unwrap_or_default();
    let end = end.trim_end_matches(',').trim();
    if end.chars().any(char::is_alphabetic) {
        end
    } else {
        line
    }
}

/// `0 OK` or `1 ERROR`, then `# document, receipt`, rates of VAT and messages. An error that
/// came after the payment leaves `0 OK`: the register ends the receipt by itself.
fn succes_answer(first: &str, lines: &[&str]) -> Option<ReceiptAnswer> {
    let mut words = first.split_whitespace();
    let failed = match (words.next()?, words.next()?) {
        ("0", word) if word.eq_ignore_ascii_case("OK") => false,
        ("1", word) if word.eq_ignore_ascii_case("ERROR") => true,
        _ => return None,
    };
    // A line of VAT rates has numbers and dashes only.
    let messages: Vec<&str> = lines[1..]
        .iter()
        .filter(|l| !l.starts_with('#') && l.chars().any(char::is_alphabetic))
        .copied()
        .collect();
    let messages = messages.join(" ");
    if failed {
        return Some(refused(if messages.is_empty() {
            lines[1..].join(" ")
        } else {
            messages
        }));
    }
    let number = lines[1..]
        .iter()
        .find_map(|l| l.strip_prefix('#'))
        .and_then(|l| l.split(',').nth(1))
        .unwrap_or_default();
    Some(ReceiptAnswer {
        error: messages,
        ..printed(number, "")
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_documented_answers() {
        let read = |protocol, text| read_answer(protocol, text).unwrap();
        let net = FiscalProtocol::Fiscalnet;
        let good = read(net, "BONOK=1\r\n0042\r\n");
        assert!(good.ok);
        assert_eq!(good.number, "0042");
        // As the documentation names the lines.
        let named = read(net, "BONOK=1\r\nNRBON=17\r\nERRINFO=\r\n");
        assert_eq!(named.number, "17");
        let bad = read(net, "BONOK=0\n105\nHartie terminata\n");
        assert!(!bad.ok);
        assert_eq!(bad.error, "105 Hartie terminata");
        assert_eq!(read_answer(net, "S^X^100^1000^buc^1^1\r\n"), None);
        let wire = "S,1,DB4700018836,1,Ok;X;0.10;1.000;9;3;1;0;0;buc;\n\
                    T,1,DB4700018836,3,Ok;1;\n";
        assert!(read(FiscalProtocol::Fprint, wire).ok);
        let failed = wire.replace("1,Ok;X", "1,Er;X");
        let failed = read(FiscalProtocol::Fprint, &failed);
        assert!(!failed.ok);
        assert!(failed.error.starts_with("S,1,DB4700018836,1,Er;"));
    }

    #[test]
    fn refuses_registers_that_the_program_does_not_serve() {
        assert!(check_register("SAMSUNG", FiscalProtocol::Fiscalnet).is_err());
        assert!(check_register("DAISY", FiscalProtocol::Fprint).is_err());
        assert!(check_register("DATECS", FiscalProtocol::Fprint).is_ok());
        assert!(check_register("", FiscalProtocol::Fiscalnet).is_ok());
    }
}
