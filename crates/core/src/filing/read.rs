//! What stands in a folder with declarations: the XML files, and the PDF files that hold one,
//! made here, by DUKIntegrator, by a person in a form of ANAF, or by another program. A file that
//! is no declaration is passed by. What a PDF holds is what its current revision says: `pdf.rs`.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use blake2::{Blake2s256, Digest};
use chrono::{DateTime, Local};
use quick_xml::events::Event;
use quick_xml::reader::Reader;

pub use super::pdf::Unreadable;
use super::pdf::{Attachment, Document, Signature};
use super::{FORMS, MOVED_ASIDE, der};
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
/// As the program names the folders of the forms: `formulare/D101/Decembrie2026`.
const MONTHS: [&str; 12] = [
    "Ianuarie",
    "Februarie",
    "Martie",
    "Aprilie",
    "Mai",
    "Iunie",
    "Iulie",
    "August",
    "Septembrie",
    "Octombrie",
    "Noiembrie",
    "Decembrie",
];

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
    /// A form of ANAF in the folder where the program lays it out, which a person fills.
    pub form: bool,
    /// What makes two of one kind and period two declarations: the ticked sections of 700, the
    /// type of SAF-T. Empty for all others.
    pub variant: String,
}

/// A PDF of which nothing can be trusted about its declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    /// As `D300`: of a form by its folder, else by the name of the file.
    pub kind: String,
    /// Of a form, by its folder, as its declaration would say it; else empty.
    pub period: String,
    pub path: PathBuf,
    pub made: String,
    pub form: bool,
    /// None: a form that somebody has saved and that holds no declaration, so it is not validated.
    pub why: Option<Unreadable>,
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

/// 2026-03, or 2026 for a yearly one and for a month that is none.
fn period(kind: &str, year: i32, month: u32) -> String {
    if yearly(kind) || !(1..=12).contains(&month) {
        year.to_string()
    } else {
        format!("{year}-{month:02}")
    }
}

/// `D101` and `2026` of a form in `formulare/D101/Decembrie2026`. The file itself can be the form
/// of another kind, as that of 100 for a correction, or have a name that somebody gave it.
fn of_form_folder(path: &Path) -> Option<(String, String)> {
    let month = path.parent()?;
    let kind = month.parent()?.file_name()?.to_str()?.to_ascii_uppercase();
    let month = month.file_name()?.to_str()?;
    let (number, year) = (1..)
        .zip(MONTHS)
        .find_map(|(number, name)| Some((number, month.strip_prefix(name)?)))?;
    let period = period(&kind, year.parse().ok()?, number);
    Some((kind, period))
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
        about.period = period(&about.kind, year, month);
    }
    Some(about)
}

fn variant(kind: &str, xml: &[u8]) -> String {
    let head = String::from_utf8_lossy(&xml[..xml.len().min(HEAD)]);
    let head = head.strip_prefix('\u{feff}').unwrap_or(&head);
    if kind.starts_with("D406") {
        let said = head.split("HeaderComment>").nth(1).unwrap_or_default();
        return said.split('<').next().unwrap_or_default().trim().to_owned();
    }
    if kind != "D700" {
        return String::new();
    }
    let mut reader = Reader::from_str(head);
    loop {
        let start = match reader.read_event() {
            Ok(Event::Start(start) | Event::Empty(start)) => start,
            Ok(Event::Eof) | Err(_) => return String::new(),
            Ok(_) => continue,
        };
        // `Bifa_B` is a section and `Bifa_B1` a part of it; the other boxes are their details.
        let mut ticked: Vec<String> = start
            .attributes()
            .flatten()
            .filter(|attribute| attribute.value.trim() == "1")
            .filter_map(|attribute| {
                let part = attribute.key.as_ref().strip_prefix("Bifa_")?.as_bytes();
                let section = matches!(part.first(), Some(b'A'..=b'G'))
                    && part.get(1..).is_some_and(|n| n.len() <= 1)
                    && part.iter().skip(1).all(u8::is_ascii_digit);
                section.then(|| String::from_utf8_lossy(part).into_owned())
            })
            .collect();
        ticked.sort();
        return ticked.join(" ");
    }
}

pub fn digest(xml: &[u8]) -> String {
    let digest = Blake2s256::digest(xml);
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn position(data: &[u8], wanted: &[u8]) -> Option<usize> {
    data.windows(wanted.len()).position(|part| part == wanted)
}

/// The XML that a PDF of ANAF holds, and the name that it has there.
pub type Declaration = (Vec<u8>, Option<String>);

fn is_declaration(data: &[u8]) -> bool {
    position(&data[..data.len().min(HEAD)], SCHEMA.as_bytes()).is_some()
}

/// The one file of a kind. Several with the same content are one.
fn only(
    files: Vec<Attachment>,
    wanted: fn(&[u8]) -> bool,
) -> Result<Option<Attachment>, Unreadable> {
    let mut wanted = files.into_iter().filter(|f| wanted(&f.data));
    let first = wanted.next();
    if wanted.any(|other| first.as_ref().is_none_or(|f| f.data != other.data)) {
        return Err(Unreadable::Several);
    }
    Ok(first)
}

/// `D300_98765438_2026-03` of `D300_98765438_2026-03.xml`, only when it is a plain name.
fn attached_name(file: &str) -> Option<String> {
    let name = file.strip_suffix(".xml")?;
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ');
    (!name.is_empty() && name.len() <= 100 && name.chars().all(plain)).then(|| name.to_owned())
}

fn declared(document: &mut Document) -> Result<Option<Declaration>, Unreadable> {
    let file = only(document.attachments()?, is_declaration)?;
    Ok(file.map(|file| {
        let name = attached_name(&file.name);
        (file.data, name)
    }))
}

/// A file that was never given a cross-reference: no reader of PDF can follow it, and no
/// program can have saved over it. Only the stand-ins of DUKIntegrator write such files. Real
/// programs put a line of binary bytes under the first one, so one of their files that was cut
/// off before its cross-reference is not taken for such a file.
fn bare(pdf: &[u8]) -> bool {
    let has = |mark: &[u8]| position(pdf, mark).is_some();
    let ends = pdf.trim_ascii_end();
    let mut lines = pdf
        .split(|b| matches!(b, b'\r' | b'\n'))
        .filter(|l| !l.is_empty());
    pdf.len() <= BARE_LIMIT
        && lines.next().is_some_and(|l| l.starts_with(b"%PDF-"))
        && lines.next().is_some_and(|l| l[0].is_ascii_digit())
        && ![&b"xref"[..], b"/XRef", b"trailer", b"/ObjStm"]
            .into_iter()
            .any(has)
        && pdf.windows(5).filter(|w| w == b"%%EOF").count() <= 1
        && (ends.ends_with(b"endobj") || ends.ends_with(b"%%EOF"))
}

/// A file without a cross-reference that is longer, or has more streams, is not looked through.
const BARE_LIMIT: usize = 4 * 1024 * 1024;
const BARE_STREAMS: usize = 20;

/// The declaration of a file without a cross-reference: nothing says which of two is the current
/// one, so there must be one and no more, in the streams and in the bytes.
fn declared_bare(pdf: &[u8]) -> Result<Option<Declaration>, Unreadable> {
    let (mut at, mut streams, mut room) = (0, 0, FILE_LIMIT);
    // The XML and where its bytes stand in the file.
    let mut found: Option<(Vec<u8>, usize, usize)> = None;
    while let Some(next) = position(&pdf[at..], b"stream") {
        let word = at + next;
        at = word + b"stream".len();
        // A stream follows its dictionary.
        if !pdf[..word].trim_ascii_end().ends_with(b">>") {
            continue;
        }
        streams += 1;
        if streams > BARE_STREAMS {
            return Err(Unreadable::TooBig);
        }
        let from = pdf[..word].windows(3).rposition(|w| w == b"obj");
        let packed = position(&pdf[from.unwrap_or(0)..word], b"/FlateDecode").is_some();
        let mut data = &pdf[at..];
        data = data.strip_prefix(b"\r").unwrap_or(data);
        data = data.strip_prefix(b"\n").unwrap_or(data);
        let begins = pdf.len() - data.len();
        let mut xml = Vec::new();
        let taken = if packed {
            let mut unpacked = flate2::read::ZlibDecoder::new(data).take(room);
            unpacked
                .read_to_end(&mut xml)
                .map_err(|_| Unreadable::Broken)?;
            usize::try_from(unpacked.get_ref().total_in()).map_err(|_| Unreadable::Broken)?
        } else {
            let end = position(data, b"endstream").ok_or(Unreadable::Broken)?;
            let own = data[..end].strip_suffix(b"\n").unwrap_or(&data[..end]);
            xml.extend_from_slice(own.strip_suffix(b"\r").unwrap_or(own));
            end
        };
        room = room.saturating_sub(xml.len() as u64);
        let ends = position(&data[taken..], b"endstream").ok_or(Unreadable::Broken)?;
        at = begins + taken + ends + b"endstream".len();
        // A ZIP can stand beside the declaration.
        if is_declaration(&xml) && found.replace((xml, begins, begins + taken)).is_some() {
            return Err(Unreadable::Several);
        }
    }
    // Without one, such a file says nothing at all.
    let (xml, begins, ends) = found.ok_or(Unreadable::Broken)?;
    let mark = SCHEMA.as_bytes();
    let elsewhere = [&pdf[..begins], &pdf[ends..]];
    if elsewhere.iter().any(|rest| position(rest, mark).is_some()) {
        return Err(Unreadable::Several);
    }
    Ok(Some((xml, attached_name_bare(pdf))))
}

/// `(D300_98765438_2026-03.xml)`, only when it is a plain name.
fn attached_name_bare(pdf: &[u8]) -> Option<String> {
    let end = position(pdf, b".xml)")?;
    let start = pdf[..end].iter().rposition(|b| *b == b'(')? + 1;
    attached_name(std::str::from_utf8(&pdf[start..end + 4]).ok()?)
}

/// The declaration that the current revision of a PDF names. Older bytes of one that stay in the
/// file do not count.
pub fn declaration_in(pdf: &[u8]) -> Result<Option<Declaration>, Unreadable> {
    if bare(pdf) {
        return declared_bare(pdf);
    }
    declared(&mut Document::open(pdf, FILE_LIMIT)?)
}

/// The same, for who has nothing to say about a file that cannot be read.
pub fn inside_pdf(pdf: &[u8]) -> Option<Declaration> {
    declaration_in(pdf).ok().flatten()
}

/// The ZIP that a PDF holds beside its declaration.
pub fn archive_in(pdf: &[u8]) -> Result<Option<Vec<u8>>, Unreadable> {
    if bare(pdf) {
        return Ok(None);
    }
    let files = Document::open(pdf, FILE_LIMIT)?.attachments()?;
    let file = only(files, |data| data.starts_with(b"PK"))?;
    Ok(file.map(|file| file.data))
}

/// The name under which DUKIntegrator gets a file: letters without accents, digits, `-` and `_`.
pub fn plain_name(name: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    let name = name.chars().map(|c| if plain(c) { c } else { '_' });
    name.collect()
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

/// The certificate in a file without a cross-reference.
fn signer_bare(pdf: &[u8]) -> Option<Vec<u8>> {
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

/// The certificate of a signature: beside it, as DUKIntegrator writes it, or inside it.
fn certificate_of(document: &mut Document, signature: &Signature) -> Option<Vec<u8>> {
    let beside = document.first_text(&signature.dict, "Cert").ok().flatten();
    let beside = beside.as_deref().and_then(der::first);
    let beside = beside.filter(|der| der::holder(der).is_some());
    if let Some(certificate) = beside {
        return Some(certificate.to_vec());
    }
    let contents = document.first_text(&signature.dict, "Contents").ok()??;
    der::of_signature(&contents)
}

/// The signature that stands for what the file says now: it reaches the end of the file, or
/// what it covers names the same declaration as what was appended after it.
fn current_signature(
    document: &mut Document,
    pdf: &[u8],
    now: Option<&Declaration>,
) -> Result<Option<Signature>, Unreadable> {
    let Some(signature) = document.signature()? else {
        return Ok(None);
    };
    let covered = &pdf[..signature.end];
    if pdf[signature.end..].trim_ascii().is_empty() {
        return Ok(Some(signature));
    }
    let before = Document::open(covered, FILE_LIMIT).and_then(|mut before| declared(&mut before));
    let same = before.is_ok_and(|before| before.map(|d| d.0).as_ref() == now.map(|d| &d.0));
    Ok(same.then_some(signature))
}

/// What the current revision of a PDF says.
struct Inside {
    declaration: Option<Declaration>,
    signed: bool,
    certificate: Option<Vec<u8>>,
    /// More than one once somebody has saved over it.
    sections: usize,
}

fn look_into(pdf: &[u8]) -> Result<Inside, Unreadable> {
    if bare(pdf) {
        let signed = may_hold_signature(pdf);
        return Ok(Inside {
            declaration: declared_bare(pdf)?,
            signed,
            certificate: signed.then(|| signer_bare(pdf)).flatten(),
            sections: 1,
        });
    }
    let mut document = Document::open(pdf, FILE_LIMIT)?;
    let declaration = declared(&mut document)?;
    let signature = current_signature(&mut document, pdf, declaration.as_ref())?;
    let certificate = signature
        .as_ref()
        .and_then(|signature| certificate_of(&mut document, signature));
    Ok(Inside {
        declaration,
        signed: signature.is_some(),
        certificate,
        sections: document.sections,
    })
}

/// Has a person signed what the file says now?
pub fn is_signed(pdf: &[u8]) -> bool {
    look_into(pdf).is_ok_and(|inside| inside.signed)
}

/// Is there any signature in its bytes? For what must not be lost: only who holds the token
/// can make one again.
pub fn may_hold_signature(pdf: &[u8]) -> bool {
    position(pdf, b"/ByteRange").is_some()
}

/// The certificate of the signature that [`is_signed`] speaks of.
pub fn signer(pdf: &[u8]) -> Option<Vec<u8>> {
    look_into(pdf).ok()?.certificate
}

/// What a file of the folder is.
#[derive(Clone)]
enum Seen {
    Declaration(Box<Found>),
    Unread(Box<Unread>),
    Nothing,
}

fn stamp(made: SystemTime) -> String {
    let made: DateTime<Local> = made.into();
    made.format("%Y-%m-%d %H:%M:%S").to_string()
}

/// `form`: it stands where the program lays out the forms of ANAF.
fn read(path: &Path, made: SystemTime, form: bool) -> Seen {
    let Some(ending) = path.extension() else {
        return Seen::Nothing;
    };
    let ending = ending.to_string_lossy().to_ascii_lowercase();
    let stem = path.file_stem().unwrap_or_default();
    let stem = stem.to_string_lossy().into_owned();
    if ending != "xml" && ending != "pdf" {
        return Seen::Nothing;
    }
    let Ok(bytes) = fs::read(path) else {
        return Seen::Nothing;
    };
    let pdf = ending == "pdf";
    let (mut signed, mut certificate) = (false, None);
    let (xml, attached) = if pdf {
        let unread = |why| {
            let folder = form.then(|| of_form_folder(path)).flatten();
            let (kind, period) = folder.unwrap_or_else(|| {
                let kind = stem.split(['_', '-']).next().unwrap_or_default();
                (kind.to_ascii_uppercase(), String::new())
            });
            Seen::Unread(Box::new(Unread {
                kind,
                period,
                path: path.to_owned(),
                made: stamp(made),
                form,
                why,
            }))
        };
        let inside = match look_into(&bytes) {
            Ok(inside) => inside,
            // A PDF of something else that cannot be read is nobody's business.
            Err(why) if form || position(&bytes, b"/EmbeddedFile").is_some() => {
                return unread(Some(why));
            }
            Err(_) => return Seen::Nothing,
        };
        (signed, certificate) = (inside.signed, inside.certificate);
        match inside.declaration {
            Some(declaration) => declaration,
            // As ANAF publishes a form, it has one section.
            None if form && inside.sections > 1 => return unread(None),
            None => return Seen::Nothing,
        }
    } else {
        (bytes, None)
    };
    let Some(about) = about(&xml) else {
        return Seen::Nothing;
    };
    // A form of ANAF gives its XML the name of the kind, the same every month.
    let generic = attached
        .as_deref()
        .is_some_and(|name| name.eq_ignore_ascii_case(&about.kind));
    let name = if (form || generic) && !about.period.is_empty() && !about.tax_code.is_empty() {
        format!("{}_{}_{}", about.kind, about.tax_code, about.period)
    } else {
        // DUKIntegrator got it under its plain name.
        let own = attached.filter(|name| !generic && *name != plain_name(&stem));
        own.unwrap_or(stem)
    };
    let holder = certificate.as_deref().and_then(der::holder);
    let variant = variant(&about.kind, &xml);
    Seen::Declaration(Box::new(Found {
        variant,
        name,
        kind: about.kind,
        period: about.period,
        rectifying: about.rectifying,
        tax_code: about.tax_code,
        digest: digest(&xml),
        made: stamp(made),
        path: path.to_owned(),
        pdf,
        signed,
        signer: holder.map(|h| h.name).unwrap_or_default(),
        form,
    }))
}

/// Remembers the files that it has read: a folder can hold those of many years.
#[derive(Default)]
pub struct Shelf {
    seen: HashMap<PathBuf, (u64, SystemTime, Seen)>,
}

/// Which folder is looked at.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// That of the declarations.
    Top,
    /// One of our own inside it.
    Own,
    /// That of the forms, of a kind in it, or of a month, which holds the files: how far that is.
    Forms(u8),
}

/// `D300_98765438_2026_02-modificat-1`, a form that the program has put out of the way.
fn moved_aside(stem: &str) -> bool {
    stem.rsplit_once(MOVED_ASIDE)
        .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

impl Shelf {
    /// The declarations of a folder, of our own folders inside it, and of the forms of ANAF.
    pub fn look(&mut self, folder: &Path) -> Vec<Found> {
        let mut folders = vec![(folder.to_owned(), Place::Top)];
        let mut found = Vec::new();
        let mut files = 0;
        while let Some((folder, place)) = folders.pop() {
            for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let Ok(data) = entry.metadata() else {
                    continue;
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                if data.is_dir() {
                    let inside = match place {
                        Place::Top if name == FORMS => Some(Place::Forms(2)),
                        Place::Top | Place::Own => INSIDE
                            .iter()
                            .any(|own| name.starts_with(own))
                            .then_some(Place::Own),
                        Place::Forms(0) => None,
                        Place::Forms(far) => Some(Place::Forms(far - 1)),
                    };
                    if let Some(inside) = inside.filter(|_| folders.len() < FILES) {
                        folders.push((entry.path(), inside));
                    }
                    continue;
                }
                let path = entry.path();
                let form = match place {
                    Place::Top | Place::Own => false,
                    Place::Forms(0) => {
                        let pdf = path.extension();
                        let pdf = pdf.is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
                        let stem = path.file_stem().and_then(|s| s.to_str());
                        if !pdf || stem.is_some_and(moved_aside) {
                            continue;
                        }
                        true
                    }
                    Place::Forms(_) => continue,
                };
                files += 1;
                if files > FILES || data.len() > FILE_LIMIT {
                    continue;
                }
                let made = data.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                let known = self
                    .seen
                    .get(&path)
                    .filter(|(size, at, _)| *size == data.len() && *at == made);
                let known = match known {
                    Some((_, _, known)) => known.clone(),
                    None => {
                        let new = read(&path, made, form);
                        self.seen.insert(path, (data.len(), made, new.clone()));
                        new
                    }
                };
                if let Seen::Declaration(declaration) = known {
                    found.push(*declaration);
                }
            }
        }
        found
    }

    /// The PDF files of a folder that [`Shelf::look`] could not take at their word, as far as
    /// they are still as it saw them.
    pub fn unread(&self, folder: &Path) -> Vec<Unread> {
        let mut unread: Vec<Unread> = self
            .seen
            .iter()
            .filter(|(path, _)| path.starts_with(folder))
            .filter_map(|(path, (size, at, seen))| {
                let Seen::Unread(unread) = seen else {
                    return None;
                };
                let now = fs::metadata(path).ok()?;
                let same = now.len() == *size && now.modified().ok() == Some(*at);
                same.then(|| (**unread).clone())
            })
            .collect();
        unread.sort_by(|a, b| a.path.cmp(&b.path));
        unread
    }
}
