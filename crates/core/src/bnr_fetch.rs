//! The rates of the National Bank, of the last ten banking days or of a whole year, on
//! request of the user. Nothing but the request leaves the computer.

use crate::ledger::{Actor, Ledger};
use crate::spv::{Http, Method, Request};
use crate::{Error, Result};

const BANK: &str = "https://curs.bnr.ro/";
/// The file of a year has about 340 kB.
const LIMIT: usize = 2 * 1024 * 1024;

/// The XML of the rates. The books are not needed, so nobody waits for the network.
pub fn bnr_rates(http: &dyn Http, year: Option<i32>) -> Result<String> {
    let path = match year {
        Some(year) if (2005..=2100).contains(&year) => {
            format!("files/xml/years/nbrfxrates{year}.xml")
        }
        Some(_) => return Err(Error::OutOfRange("Anul")),
        None => "nbrfxrates10days.xml".to_owned(),
    };
    let answer = http.send(Request {
        method: Method::Get,
        url: format!("{BANK}{path}"),
        headers: Vec::new(),
        body: Vec::new(),
        limit: LIMIT,
    })?;
    let unusable = || Error::Refused("Răspunsul BNR nu poate fi citit");
    if answer.status != 200 || answer.body.len() > LIMIT {
        return Err(unusable());
    }
    String::from_utf8(answer.body).map_err(|_| unusable())
}

impl Ledger {
    pub fn fetch_bnr_rates(&mut self, actor: &Actor, http: &dyn Http) -> Result<usize> {
        self.import_bnr_rates(actor, &bnr_rates(http, None)?)
    }
}
