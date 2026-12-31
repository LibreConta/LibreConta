//! The daily report file that a fiscal cash register writes (A4203), plain or inside its
//! signature container (`.p7b`, `.p7m`, `.p7s`). Public format, read on 2026-12-27:
//! <https://static.anaf.ro/static/10/Anaf/Declaratii_R/AplicatiiDec/structura_a4203_20180927.pdf>
//!
//! The signature is not checked: the file only fills the form of the Z report, which the
//! user confirms. The file is untrusted.

use chrono::NaiveDate;
use serde::Serialize;

use crate::bank_import::parse_amount;
use crate::decimal::Percent;
use crate::landed::spread;
use crate::money::Money;
use crate::xml;
use crate::{Error, Result};

const FILE: usize = 5 * 1024 * 1024;
const DEPTH: usize = 24;

#[derive(Debug, Clone, Serialize)]
pub struct ZRate {
    pub rate: Percent,
    /// With VAT.
    pub total: Money,
    pub vat: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct ZTender {
    /// The code of the file: 1 card, 3 cash, 4 meal tickets, 6 voucher and others.
    pub code: u32,
    pub name: &'static str,
    pub total: Money,
}

/// One row of the Z report form: the part of a rate that one way of paying collected.
#[derive(Debug, Clone, Serialize)]
pub struct ZRow {
    pub tender: u32,
    pub rate: Percent,
    pub total: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct ZFile {
    pub device: String,
    pub number: String,
    pub date: NaiveDate,
    pub receipts: u64,
    pub total: Money,
    pub rates: Vec<ZRate>,
    pub tenders: Vec<ZTender>,
    pub rows: Vec<ZRow>,
}

fn bad(text: &str) -> Error {
    Error::Invalid(format!("Raportul casei de marcat: {text}"))
}

const fn tender_name(code: u32) -> &'static str {
    match code {
        1 => "Card",
        2 => "Avans în numerar",
        3 => "Numerar",
        4 => "Tichete de masă",
        5 => "Bonuri valorice",
        6 => "Voucher",
        7 => "Credit",
        8 => "Metode moderne de plată",
        _ => "Alte metode",
    }
}

/// One element of a BER encoding.
struct Element<'a> {
    tag: u8,
    content: &'a [u8],
}

/// The element at the start of `bytes` and the bytes after it. Definite and indefinite
/// lengths.
fn element(bytes: &[u8], depth: usize) -> Option<(Element<'_>, &[u8])> {
    if depth > DEPTH {
        return None;
    }
    let (&tag, rest) = bytes.split_first()?;
    // Only one-byte tags occur in this structure.
    if tag & 0x1f == 0x1f {
        return None;
    }
    let (&first, rest) = rest.split_first()?;
    if first == 0x80 {
        // Indefinite: elements until two zero bytes.
        let mut at = rest;
        while !at.starts_with(&[0, 0]) {
            at = element(at, depth + 1)?.1;
        }
        let content = &rest[..rest.len() - at.len()];
        return Some((Element { tag, content }, &at[2..]));
    }
    let (length, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let count = usize::from(first & 0x7f);
        if count > 4 || count > rest.len() {
            return None;
        }
        let length = rest[..count]
            .iter()
            .fold(0_usize, |n, &b| (n << 8) | usize::from(b));
        (length, &rest[count..])
    };
    let content = rest.get(..length)?;
    Some((Element { tag, content }, &rest[length..]))
}

fn children(mut content: &[u8], depth: usize) -> Option<Vec<Element<'_>>> {
    let mut found = Vec::new();
    while !content.is_empty() {
        let (child, rest) = element(content, depth)?;
        found.push(child);
        content = rest;
        if found.len() > 1_000 {
            return None;
        }
    }
    Some(found)
}

/// The bytes of an OCTET STRING, joined when it comes in pieces.
fn octets(element: &Element<'_>, depth: usize, out: &mut Vec<u8>) -> Option<()> {
    match element.tag {
        0x04 => out.extend_from_slice(element.content),
        0x24 => {
            for piece in children(element.content, depth)? {
                octets(&piece, depth + 1, out)?;
            }
        }
        _ => return None,
    }
    (out.len() <= FILE).then_some(())
}

/// The signed content of a CMS `SignedData` (RFC 5652).
fn signed_content(bytes: &[u8]) -> Option<Vec<u8>> {
    let (info, _) = element(bytes, 0)?;
    let parts = children(info.content, 1)?;
    let [kind, wrapped] = parts.as_slice() else {
        return None;
    };
    // 1.2.840.113549.1.7.2, signed data.
    if kind.content != [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02] {
        return None;
    }
    let (signed, _) = element(wrapped.content, 2)?;
    let fields = children(signed.content, 3)?;
    // Version, digest algorithms, then the content with its type.
    let encapsulated = fields.get(2)?;
    let content = children(encapsulated.content, 4)?;
    let explicit = content.get(1)?;
    let (string, _) = element(explicit.content, 5)?;
    let mut out = Vec::new();
    octets(&string, 6, &mut out)?;
    Some(out)
}

pub fn read_z_file(bytes: &[u8]) -> Result<ZFile> {
    if bytes.len() > FILE {
        return Err(bad("fișierul depășește 5 MB"));
    }
    let start = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let content = if start.trim_ascii_start().starts_with(b"<") {
        start.to_vec()
    } else {
        signed_content(start).ok_or_else(|| {
            bad("nu este un fișier XML și nici un fișier semnat (PKCS#7) care poate fi citit")
        })?
    };
    let root = xml::parse(&content)?;
    let report = root
        .child("rB")
        .ok_or_else(|| bad("nu conține un raport Z zilnic (elementul rB)"))?;
    // Ten characters of the device, fourteen of date and time, four of the report number.
    let id = report.attribute("idR");
    let day = id
        .get(10..18)
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y%m%d").ok())
        .ok_or_else(|| bad("numărul de identificare al raportului nu are data"))?;
    let number = id
        .get(24..28)
        .and_then(|n| n.parse::<u32>().ok())
        .ok_or_else(|| bad("numărul de identificare al raportului nu are numărul Z"))?;
    let amount = |text: &str| {
        parse_amount(text)
            .filter(|a| !a.is_negative())
            .ok_or_else(|| bad("o sumă nu este corectă"))
    };
    let total = amount(report.attribute("totB"))?;
    let mut rates = Vec::new();
    for rate in report.all("coteZ").take(16) {
        let percent: Percent = rate
            .attribute("cota")
            .parse()
            .map_err(|_| bad("o cotă de TVA nu este corectă"))?;
        rates.push(ZRate {
            rate: percent,
            total: amount(rate.attribute("valOp"))?,
            vat: amount(rate.attribute("tva"))?,
        });
    }
    // `valOp` is read with VAT; a file that gives it without is recognised by its total.
    let listed: Money = rates.iter().map(|r| r.total).sum();
    let vat: Money = rates.iter().map(|r| r.vat).sum();
    if listed != total && listed + vat == total {
        for rate in &mut rates {
            rate.total += rate.vat;
        }
    }
    rates.retain(|r| !r.total.is_zero());
    let mut tenders = Vec::new();
    for payment in report.all("pl").take(16) {
        let code = payment
            .attribute("tipP")
            .parse()
            .map_err(|_| bad("un tip de plată nu este corect"))?;
        tenders.push(ZTender {
            code,
            name: tender_name(code),
            total: amount(payment.attribute("valPl"))?,
        });
    }
    tenders.retain(|t| !t.total.is_zero());
    // Each way of paying takes its share of every rate; the last takes what is left.
    let mut rows = Vec::new();
    let weights: Vec<Money> = tenders.iter().map(|t| t.total).collect();
    for rate in &rates {
        if tenders.is_empty() {
            rows.push(ZRow {
                tender: 3,
                rate: rate.rate,
                total: rate.total,
            });
            continue;
        }
        for (tender, share) in tenders.iter().zip(spread(rate.total, &weights)?) {
            if !share.is_zero() {
                rows.push(ZRow {
                    tender: tender.code,
                    rate: rate.rate,
                    total: share,
                });
            }
        }
    }
    Ok(ZFile {
        device: id.get(..10).unwrap_or_default().to_owned(),
        number: number.to_string(),
        date: day,
        receipts: report.attribute("nrB").parse().unwrap_or_default(),
        total,
        rates,
        tenders,
        rows,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<msj xmlns="mfp:anaf:dgti:a4203:declaratie:v1" idM="800000000120260228200000">
 <rB idR="8000000001202602282000000007" nrAv="0" nrB="3" totB="1000.00">
  <pl tipP="3" valPl="600.00" monPl="RON"/>
  <pl tipP="1" valPl="400.00" monPl="RON"/>
  <coteZ cota="21" valOp="778.00" tva="135.02"/>
  <coteZ cota="11" valOp="222.00" tva="22.00"/>
 </rB>
</msj>"#;

    fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        let length = content.len();
        if length < 0x80 {
            out.push(length as u8);
        } else {
            out.extend([0x82, (length >> 8) as u8, length as u8]);
        }
        out.extend_from_slice(content);
        out
    }

    #[test]
    fn reads_the_report_plain_and_signed() {
        let plain = read_z_file(XML.as_bytes()).unwrap();
        assert_eq!(
            (plain.number.as_str(), plain.date.to_string()),
            ("7", "2026-02-28".to_owned())
        );
        let rows: Vec<String> = plain
            .rows
            .iter()
            .map(|r| format!("{} {} {}", r.tender, r.rate, r.total))
            .collect();
        assert_eq!(
            rows,
            [
                "3 21.00 466.80",
                "1 21.00 311.20",
                "3 11.00 133.20",
                "1 11.00 88.80"
            ]
        );

        // A SignedData whose content comes in two pieces with an indefinite length.
        let (one, two) = XML.as_bytes().split_at(100);
        let mut string = vec![0x24, 0x80];
        string.extend(tlv(0x04, one));
        string.extend(tlv(0x04, two));
        string.extend([0, 0]);
        let data_oid = tlv(
            0x06,
            &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x01],
        );
        let encapsulated = tlv(0x30, &[data_oid, tlv(0xa0, &string)].concat());
        let signed = tlv(
            0x30,
            &[tlv(0x02, &[1]), tlv(0x31, &[]), encapsulated].concat(),
        );
        let oid = tlv(
            0x06,
            &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02],
        );
        let file = tlv(0x30, &[oid, tlv(0xa0, &signed)].concat());
        assert_eq!(read_z_file(&file).unwrap().total.to_string(), "1000.00");
        // Cut or foreign bytes are refused, not read.
        assert!(read_z_file(&file[..file.len() / 2]).is_err());
        assert!(read_z_file(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff]).is_err());
    }
}
