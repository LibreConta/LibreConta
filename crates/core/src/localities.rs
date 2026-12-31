//! Counties, their localities with SIRUTA codes and the countries of a nationality, from
//! the nomenclatures that Inspecția Muncii publishes for REGES-ONLINE.

use serde::Serialize;

use crate::fiscal::{counties, county, plain};

const LOCALITIES: &str = include_str!("../data/localities.tsv");
const NATIONALITIES: &str = include_str!("../data/nationalities.tsv");

#[derive(Debug, Clone, Serialize)]
pub struct CountyName {
    pub code: &'static str,
    /// The number that the XML of Intrastat and of e-Transport give the county.
    pub number: u32,
    pub name: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct Locality {
    pub siruta: u32,
    pub name: &'static str,
}

pub fn county_list() -> Vec<CountyName> {
    counties()
        .iter()
        .map(|c| CountyName {
            code: c.code,
            number: c.number,
            name: c.name,
        })
        .collect()
}

/// The localities of a county given by code or name. Nothing for an unknown county.
pub fn localities(county_text: &str) -> Vec<Locality> {
    let Some(county) = county(county_text) else {
        return Vec::new();
    };
    LOCALITIES
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            (fields.next()? == county.code).then_some(())?;
            Some(Locality {
                siruta: fields.next()?.parse().ok()?,
                name: fields.next()?,
            })
        })
        .collect()
}

/// The code of the county and the name of the locality with a SIRUTA code.
pub(crate) fn locality_of(siruta: u32) -> Option<(&'static str, &'static str)> {
    let wanted = siruta.to_string();
    LOCALITIES.lines().find_map(|line| {
        let mut fields = line.split('\t');
        let county = fields.next()?;
        (fields.next()? == wanted).then_some(())?;
        Some((county, fields.next()?))
    })
}

/// The SIRUTA code of a typed locality of a county, when the name is found once.
pub fn siruta_of(county_text: &str, city: &str) -> Option<u32> {
    // The sector of Bucharest is written in its own column.
    let wanted = plain(city);
    if wanted.is_empty() {
        return None;
    }
    let found: Vec<u32> = localities(county_text)
        .into_iter()
        .filter(|l| plain(l.name) == wanted)
        .map(|l| l.siruta)
        .collect();
    match found[..] {
        [one] => Some(one),
        _ => None,
    }
}

/// The countries as REGES names them.
pub fn nationalities() -> Vec<&'static str> {
    NATIONALITIES
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .map(|(_, name)| name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localities_are_found_without_marks() {
        assert_eq!(county_list().len(), 42);
        assert!(localities("CJ").len() > 100);
        assert_eq!(localities("București").len(), 7);
        assert_eq!(siruta_of("Cluj", "Cluj-Napoca"), Some(54984));
        assert_eq!(siruta_of("CJ", "Nicăieri"), None);
        assert!(nationalities().contains(&"România"));
    }
}
