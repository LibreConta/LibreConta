//! The data of a form of ANAF, as the packet or the file of the reference program holds it.

use std::collections::BTreeMap;

/// Every field of the data with its way, as `date/livrari/r9/c2`; its like get a number.
pub fn fields(xml: &str) -> BTreeMap<String, String> {
    let (mut found, mut way, mut seen) = (BTreeMap::new(), Vec::<String>::new(), BTreeMap::new());
    // The data stands in one root element: in the packet inside `xfa:data`, in the file of the
    // reference program after the declaration of XML.
    let mut rest = xml.split_once("<xfa:data>").map_or(xml, |(_, rest)| rest);
    let root = loop {
        let (tag, after) = rest.split_once('<').unwrap().1.split_once('>').unwrap();
        rest = after;
        if !tag.starts_with('?') {
            break format!("/{}", tag.split_whitespace().next().unwrap());
        }
    };
    while let Some((text, after)) = rest.split_once('<') {
        let (tag, next) = after.split_once('>').unwrap();
        if tag == root {
            break;
        }
        if tag.starts_with('/') {
            let place = way.join("/");
            if !text.trim().is_empty() {
                found.insert(place, text.trim().to_owned());
            }
            way.pop();
        } else {
            let name = tag.trim_end_matches('/').trim().to_owned();
            let place = format!("{}/{name}", way.join("/"));
            let count = seen.entry(place).and_modify(|n| *n += 1).or_insert(1);
            if !tag.ends_with('/') {
                way.push(if *count > 1 {
                    format!("{name}[{count}]")
                } else {
                    name
                });
            }
        }
        rest = next;
    }
    found
}
