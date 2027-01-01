//! The few facts of a certificate that a person reads: whose it is, who gave it, until when.
//! Everything else about a certificate is the matter of ANAF and of the system.

const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
const ORGANISATION: &[u8] = &[0x55, 0x04, 0x0a];
const SEQUENCE: u8 = 0x30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    pub name: String,
    pub issuer: String,
    /// The first and the last day, as 2028-01-31.
    pub from: String,
    pub until: String,
}

/// The first value in `data`: its tag, what it holds, and what comes after it.
fn value(data: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = data.split_first()?;
    let (&first, mut rest) = rest.split_first()?;
    let mut length = usize::from(first);
    if first >= 0x80 {
        let (size, after) = rest.split_at_checked(usize::from(first & 0x7f))?;
        if size.is_empty() || size.len() > 4 {
            return None;
        }
        length = size.iter().fold(0, |sum, b| sum << 8 | usize::from(*b));
        rest = after;
    }
    let (inside, after) = rest.split_at_checked(length)?;
    Some((tag, inside, after))
}

/// The same, only when it has this tag.
fn tagged(data: &[u8], wanted: u8) -> Option<(&[u8], &[u8])> {
    value(data).and_then(|(tag, inside, after)| (tag == wanted).then_some((inside, after)))
}

fn text(tag: u8, data: &[u8]) -> String {
    match tag {
        // Two bytes for each letter.
        0x1e => {
            let units = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_be_bytes(*b));
            char::decode_utf16(units).filter_map(Result::ok).collect()
        }
        _ => String::from_utf8_lossy(data).into_owned(),
    }
}

/// One part of a name, as the common name.
fn part(mut name: &[u8], wanted: &[u8]) -> Option<String> {
    let mut found = None;
    while let Some((_, set, after)) = value(name) {
        let pair = tagged(set, SEQUENCE).map(|(pair, _)| pair);
        if let Some((oid, held)) = pair.and_then(|pair| tagged(pair, 0x06))
            && oid == wanted
            && let Some((tag, inside, _)) = value(held)
        {
            found = Some(text(tag, inside).trim().to_owned());
        }
        name = after;
    }
    found.filter(|name| !name.is_empty())
}

/// `280131120000Z`, or with a year of four digits.
fn day(data: &[u8]) -> Option<(String, &[u8])> {
    let (tag, inside, after) = value(data)?;
    let said = std::str::from_utf8(inside).ok()?;
    let (year, rest) = match tag {
        0x17 => {
            let short: u32 = said.get(..2)?.parse().ok()?;
            let century = if short < 50 { 2000 } else { 1900 };
            (century + short, said.get(2..6)?)
        }
        _ => (said.get(..4)?.parse().ok()?, said.get(4..8)?),
    };
    Some((format!("{year:04}-{}-{}", &rest[..2], &rest[2..]), after))
}

/// The holder of an X.509 certificate, from its bytes.
pub fn holder(certificate: &[u8]) -> Option<Holder> {
    let (inside, _) = tagged(certificate, SEQUENCE)?;
    let (mut rest, _) = tagged(inside, SEQUENCE)?;
    // The version, which the oldest certificates do not have.
    if let Some((_, after)) = tagged(rest, 0xa0) {
        rest = after;
    }
    let (_, rest) = tagged(rest, 0x02)?;
    let (_, rest) = tagged(rest, SEQUENCE)?;
    let (issuer, rest) = tagged(rest, SEQUENCE)?;
    let (times, rest) = tagged(rest, SEQUENCE)?;
    let (subject, _) = tagged(rest, SEQUENCE)?;
    let (from, times) = day(times)?;
    let (until, _) = day(times)?;
    let named = |name| part(name, COMMON_NAME).or_else(|| part(name, ORGANISATION));
    Some(Holder {
        name: named(subject)?,
        issuer: named(issuer).unwrap_or_default(),
        from,
        until,
    })
}

/// The first certificate of a chain that is written as one piece: the signer's own.
pub(super) fn first(chain: &[u8]) -> Option<&[u8]> {
    let (_, after) = tagged(chain, SEQUENCE)?;
    Some(&chain[..chain.len() - after.len()])
}

/// The certificate of the signer inside a CMS signature: the one that signed none of the others.
pub(super) fn of_signature(cms: &[u8]) -> Option<Vec<u8>> {
    let (content, _) = tagged(cms, SEQUENCE)?;
    let (_, rest) = tagged(content, 0x06)?;
    let (signed, _) = tagged(rest, 0xa0)?;
    let (mut rest, _) = tagged(signed, SEQUENCE)?;
    let mut all = loop {
        let (tag, inside, after) = value(rest)?;
        if tag == 0xa0 {
            break inside;
        }
        rest = after;
    };
    let mut found: Vec<(&[u8], Holder)> = Vec::new();
    while let Some((_, _, after)) = value(all) {
        let one = &all[..all.len() - after.len()];
        found.extend(holder(one).map(|holder| (one, holder)));
        all = after;
    }
    let signs = |name: &str| {
        found
            .iter()
            .any(|(_, h)| h.issuer == name && h.name != name)
    };
    let own = found.iter().find(|(_, holder)| !signs(&holder.name));
    own.map(|(one, _)| one.to_vec())
}
