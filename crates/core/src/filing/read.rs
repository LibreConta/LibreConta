//! What stands in a folder with declarations: the XML files, and the PDF files that hold one,
//! made here, by DUKIntegrator, or by another program. A file that is no declaration is passed by.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use blake2::{Blake2s256, Digest};
use chrono::{DateTime, Local};
use quick_xml::events::Event;
use quick_xml::reader::Reader;

use super::der;
use crate::fiscal::digits;

/// A SAF-T file can be large.
const FILE_LIMIT: u64 = 256 * 1024 * 1024;
const FILES: usize = 5_000;
/// What a declaration is stands at its start.
const HEAD: usize = 64 * 1024;
const ELEMENTS: usize = 60;
const SCHEMA: &str = "mfp:anaf:dgti:";
/// Folders of our own, in which the signed files appear.
const INSIDE: [&str; 2] = [super::SIGNING, super::SENT];

/// A file with a declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The XML without its ending, also for a PDF that holds it.
    pub name: String,
    pub kind: String,
    /// 2026-03, or 2026 for a yearly one.
    pub period: String,
    pub rectifying: bool,
    pub tax_code: String,
    pub digest: String,
    pub made: String,
    pub path: PathBuf,
    pub pdf: bool,
    pub signed: bool,
    /// The name in the certificate, when it can be read.
    pub signer: String,
}

/// What a declaration says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    pub kind: String,
    pub period: String,
    pub rectifying: bool,
    pub tax_code: String,
}

/// For the whole year, whatever month stands in the file.
fn yearly(kind: &str) -> bool {
    kind.starts_with('S') || matches!(kind, "D101" | "D107" | "D177" | "D205" | "D392")
}

/// The kind by the name of its schema, which is not always the number.
pub fn kind_of(xml: &str) -> Option<String> {
    let schema = xml.split(SCHEMA).nth(1)?;
    let kind = match schema.split(':').next()? {
        "declaratie_unica" => "D112",
        kind => kind,
    };
    let good = (2..=8).contains(&kind.len()) && kind.chars().all(|c| c.is_ascii_alphanumeric());
    good.then(|| kind.to_ascii_uppercase())
}

/// Reads what a declaration is from its first elements.
pub fn about(xml: &[u8]) -> Option<About> {
    let head = String::from_utf8_lossy(&xml[..xml.len().min(HEAD)]);
    let mut about = About {
        kind: kind_of(&head)?,
        ..About::default()
    };
    let (mut year, mut month) = (0_i32, 0_u32);
    let mut reader = Reader::from_str(head.strip_prefix('\u{feff}').unwrap_or(&head));
    let mut open = String::new();
    for _ in 0..ELEMENTS * 3 {
        // The head ends in the middle of the file, so an error is only its end.
        let Ok(event) = reader.read_event() else {
            break;
        };
        let start = match event {
            Event::Start(start) | Event::Empty(start) => start,
            // SAF-T says it in elements.
            Event::Text(said) => {
                let said = String::from_utf8_lossy(said.as_ref().as_bytes())
                    .trim()
                    .to_owned();
                match open.as_str() {
                    "SelectionStartDate" => {
                        year = said.get(..4).and_then(|y| y.parse().ok()).unwrap_or(0);
                        month = said.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(0);
                    }
                    "RegistrationNumber" | "TaxRegistrationNumber" if about.tax_code.is_empty() => {
                        about.tax_code = digits(&said).trim_start_matches('0').to_owned();
                    }
                    _ => {}
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        start.local_name().as_ref().clone_into(&mut open);
        for attribute in start.attributes().flatten() {
            let value = attribute.value.trim().to_owned();
            match attribute.key.as_ref() {
                "an" | "an_r" if year == 0 => year = value.parse().unwrap_or(0),
                "luna" | "luna_r" if month == 0 => month = value.parse().unwrap_or(0),
                "cui" | "cif" if about.tax_code.is_empty() => about.tax_code = digits(&value),
                "d_rec" => about.rectifying |= value == "1",
                _ => {}
            }
        }
        if year != 0 && !about.tax_code.is_empty() {
            break;
        }
    }
    if (2000..2200).contains(&year) {
        about.period = if yearly(&about.kind) || !(1..=12).contains(&month) {
            year.to_string()
        } else {
            format!("{year}-{month:02}")
        };
    }
    Some(about)
}

pub fn digest(xml: &[u8]) -> String {
    let digest = Blake2s256::digest(xml);
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn position(data: &[u8], wanted: &[u8]) -> Option<usize> {
    data.windows(wanted.len()).position(|part| part == wanted)
}

/// The XML that a PDF of ANAF holds, and the name that it has there.
pub fn inside_pdf(pdf: &[u8]) -> Option<(Vec<u8>, Option<String>)> {
    const MARK: &[u8] = b"/EmbeddedFile";
    let mut at = 0;
    // For the whole file: one with many packed parts would stop the program for all.
    let (mut parts, mut room) = (20, FILE_LIMIT);
    while let Some(found) = position(&pdf[at..], MARK) {
        at += found + MARK.len();
        // `/EmbeddedFiles` is the list of them.
        if pdf.get(at) == Some(&b's') {
            continue;
        }
        let Some(start) = position(&pdf[at..], b"stream").filter(|_| parts > 0) else {
            break;
        };
        parts -= 1;
        // The dictionary stands around the mark.
        let from = pdf[..at].windows(3).rposition(|w| w == b"obj").unwrap_or(0);
        let packed = position(&pdf[from..at + start], b"/FlateDecode").is_some();
        let mut data = &pdf[at + start + b"stream".len()..];
        data = data.strip_prefix(b"\r").unwrap_or(data);
        data = data.strip_prefix(b"\n").unwrap_or(data);
        let mut xml = Vec::new();
        if packed {
            let unpacked = flate2::read::ZlibDecoder::new(data);
            let whole = unpacked.take(room).read_to_end(&mut xml);
            room = room.saturating_sub(xml.len() as u64);
            if whole.is_err() {
                continue;
            }
        } else {
            let end = position(data, b"endstream").unwrap_or(data.len());
            let own = data[..end].strip_suffix(b"\n").unwrap_or(&data[..end]);
            xml.extend_from_slice(own.strip_suffix(b"\r").unwrap_or(own));
        }
        // A ZIP can stand beside the declaration.
        if position(&xml[..xml.len().min(HEAD)], SCHEMA.as_bytes()).is_some() {
            return Some((xml, attached_name(pdf)));
        }
    }
    None
}

/// The name under which DUKIntegrator gets a file: letters without accents, digits, `-` and `_`.
pub fn plain_name(name: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    let name = name.chars().map(|c| if plain(c) { c } else { '_' });
    name.collect()
}

/// `(D300_98765438_2026-03.xml)`, only when it is a plain name.
fn attached_name(pdf: &[u8]) -> Option<String> {
    let end = position(pdf, b".xml)")?;
    let start = pdf[..end].iter().rposition(|b| *b == b'(')? + 1;
    let name = std::str::from_utf8(&pdf[start..end]).ok()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ');
    (!name.is_empty() && name.len() <= 100 && name.chars().all(plain)).then(|| name.to_owned())
}

/// Text in brackets, with its escapes, from after the first bracket.
fn literal(data: &[u8]) -> Option<Vec<u8>> {
    let (mut out, mut depth, mut at) = (Vec::new(), 1, 0);
    loop {
        let byte = *data.get(at)?;
        at += 1;
        match byte {
            b'\\' => {
                let next = *data.get(at)?;
                at += 1;
                match next {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'0'..=b'7' => {
                        let more = data.iter().skip(at).take(2);
                        let more = more.take_while(|b| (b'0'..=b'7').contains(b)).count();
                        let octal = &data[at - 1..at + more];
                        let sum = octal.iter().fold(0_u32, |n, b| n * 8 + u32::from(b - b'0'));
                        out.push(u8::try_from(sum & 0xff).ok()?);
                        at += more;
                    }
                    b'\r' | b'\n' => {}
                    other => out.push(other),
                }
            }
            b'(' => {
                depth += 1;
                out.push(byte);
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(out);
                }
                out.push(byte);
            }
            _ => out.push(byte),
        }
    }
}

fn hexadecimal(data: &[u8]) -> Option<Vec<u8>> {
    let end = data.iter().position(|b| *b == b'>')?;
    let digits: Vec<u8> = data[..end]
        .iter()
        .filter_map(|b| char::from(*b).to_digit(16)?.try_into().ok())
        .collect();
    Some(
        digits
            .chunks(2)
            .map(|p| p[0] << 4 | p.get(1).unwrap_or(&0))
            .collect(),
    )
}

fn bytes_after(pdf: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    let mut at = pdf.windows(key.len()).rposition(|part| part == key)? + key.len();
    while matches!(pdf.get(at), Some(b' ' | b'\r' | b'\n' | b'[')) {
        at += 1;
    }
    match pdf.get(at)? {
        b'(' => literal(&pdf[at + 1..]),
        b'<' => hexadecimal(&pdf[at + 1..]),
        _ => None,
    }
}

pub fn is_signed(pdf: &[u8]) -> bool {
    position(pdf, b"/ByteRange").is_some()
}

/// The certificate of the last signature: beside it, as DUKIntegrator writes it, or inside it.
pub fn signer(pdf: &[u8]) -> Option<Vec<u8>> {
    let signature = pdf.windows(10).rposition(|part| part == b"/ByteRange")?;
    // The dictionary of the signature, with the bytes of the signature themselves.
    let from = pdf[..signature]
        .windows(4)
        .rposition(|w| w == b" obj")
        .unwrap_or(0);
    let end = position(&pdf[signature..], b"endobj").map_or(pdf.len(), |n| signature + n);
    let own = &pdf[from..end];
    let beside = bytes_after(own, b"/Cert");
    let beside = beside.as_deref().and_then(der::first);
    let beside = beside.filter(|der| der::holder(der).is_some());
    beside
        .map(<[u8]>::to_vec)
        .or_else(|| der::of_signature(&bytes_after(own, b"/Contents")?))
}

fn read(path: &Path, made: SystemTime) -> Option<Found> {
    let ending = path.extension()?.to_string_lossy().to_ascii_lowercase();
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let bytes = match ending.as_str() {
        "xml" | "pdf" => fs::read(path).ok()?,
        _ => return None,
    };
    let pdf = ending == "pdf";
    let signed = pdf && is_signed(&bytes);
    let certificate = signed.then(|| signer(&bytes)).flatten();
    let (xml, name) = if pdf {
        let (xml, attached) = inside_pdf(&bytes)?;
        // DUKIntegrator got it under its plain name.
        let own = attached.filter(|name| *name != plain_name(&stem));
        (xml, own.unwrap_or(stem))
    } else {
        (bytes, stem)
    };
    let about = about(&xml)?;
    let holder = certificate.as_deref().and_then(der::holder);
    let made: DateTime<Local> = made.into();
    Some(Found {
        name,
        kind: about.kind,
        period: about.period,
        rectifying: about.rectifying,
        tax_code: about.tax_code,
        digest: digest(&xml),
        made: made.format("%Y-%m-%d %H:%M:%S").to_string(),
        path: path.to_owned(),
        pdf,
        signed,
        signer: holder.map(|h| h.name).unwrap_or_default(),
    })
}

/// Remembers the files that it has read: a folder can hold those of many years.
#[derive(Default)]
pub struct Shelf {
    seen: HashMap<PathBuf, (u64, SystemTime, Option<Found>)>,
}

impl Shelf {
    /// The declarations of a folder and of our own folders inside it.
    pub fn look(&mut self, folder: &Path) -> Vec<Found> {
        let mut folders = vec![folder.to_owned()];
        let mut found = Vec::new();
        let mut files = 0;
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let Ok(data) = entry.metadata() else {
                    continue;
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                if data.is_dir() {
                    if folders.len() < FILES && INSIDE.iter().any(|own| name.starts_with(own)) {
                        folders.push(entry.path());
                    }
                    continue;
                }
                files += 1;
                if files > FILES || data.len() > FILE_LIMIT {
                    continue;
                }
                let made = data.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                let path = entry.path();
                let known = self
                    .seen
                    .get(&path)
                    .filter(|(size, at, _)| *size == data.len() && *at == made);
                let known = match known {
                    Some((_, _, known)) => known.clone(),
                    None => {
                        let new = read(&path, made);
                        self.seen.insert(path, (data.len(), made, new.clone()));
                        new
                    }
                };
                found.extend(known);
            }
        }
        found
    }
}
