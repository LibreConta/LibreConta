//! The entries of a scrapped or sold asset and the deductibility limit of passenger cars.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::params;

use crate::asset::EventKind;
use crate::ledger::{Actor, Entry, Ledger, NewEntry, insert_entry, log};
use crate::money::Money;
use crate::period::Month;
use crate::{Error, Result};

/// The net value of a disposed asset.
const DISPOSED: &str = "6583";
/// Cod fiscal art. 28 (14): the depreciation of a passenger car is deductible up to this
/// amount a month. Class 2.3.2.1.1. without the taxis of 2.3.2.1.1.1.
const CAR_LIMIT: Money = Money::from_bani(150_000);
const CARS: &str = "2.3.2.1.1.";
const TAXIS: &str = "2.3.2.1.1.1.";

impl Ledger {
    /// Takes a scrapped or sold asset out of the books: the accumulated depreciation
    /// against the asset account, and the rest on 6583. The invoice of a sale is booked
    /// with the sales.
    pub fn book_disposal(&mut self, actor: &Actor, asset: i64, event: i64) -> Result<Vec<Entry>> {
        let tx = self.write()?;
        let found = self
            .asset_events(asset)?
            .into_iter()
            .find(|e| e.id == event)
            .ok_or(Error::UnknownRecord("Operația"))?;
        if !self.validated_asset_events(asset)?.contains(&event) {
            return Err(Error::Refused("Validați mai întâi operația"));
        }
        if !matches!(found.kind, EventKind::Scrapping | EventKind::Sale) {
            return Err(Error::Refused("Nota se face pentru casare sau vânzare"));
        }
        self.check_date(actor, found.date)?;
        if tx
            .prepare("SELECT 1 FROM asset_event_entry WHERE event = ?1")?
            .exists([event])?
        {
            return Err(Error::Refused("Nota acestei operații există deja"));
        }
        let (held, depreciation, account, name, value) =
            self.asset_position(asset, Month::of(found.date))?;
        // OMFP 1802/2014: the reserve still on 105 is realised with the disposal.
        let reserve = self.revaluation_reserve(asset)?;
        let lines = [
            (depreciation, account.clone(), held),
            (DISPOSED.parse()?, account, value - held),
            ("105".parse()?, "1175".parse()?, reserve),
        ];
        let what = if found.kind == EventKind::Sale {
            "Vânzare"
        } else {
            "Casare"
        };
        let mut made = Vec::new();
        for (debit, credit, amount) in lines {
            if amount <= Money::ZERO {
                continue;
            }
            self.check_pair(&debit, &credit)?;
            let id = insert_entry(
                &tx,
                &NewEntry {
                    date: found.date,
                    document: found.document.clone(),
                    debit,
                    credit,
                    amount,
                    explanation: format!("{what} imob. {name}"),
                    kind: "Diverse".to_owned(),
                },
                None,
            )?;
            tx.execute("INSERT INTO asset_event_entry VALUES (?1, ?2)", [event, id])?;
            made.push(id);
        }
        log(
            &tx,
            actor,
            "scoatere din evidență imobilizare",
            &asset.to_string(),
        )?;
        tx.commit()?;
        made.into_iter().map(|id| self.entry(id)).collect()
    }

    /// What the depreciation recorded in a period is over the limit of passenger cars.
    pub fn car_depreciation_over_limit(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<BTreeMap<String, Money>> {
        let mut statement = self.conn.prepare(
            "SELECT e.debit, e.amount FROM asset_depreciation d
             JOIN entry e ON e.id = d.entry JOIN asset a ON a.id = d.asset
             WHERE e.date BETWEEN ?1 AND ?2 AND a.class LIKE ?3 || '%'
                 AND a.class NOT LIKE ?4 || '%'",
        )?;
        let mut over: BTreeMap<String, Money> = BTreeMap::new();
        let mut rows = statement.query(params![from, to, CARS, TAXIS])?;
        while let Some(row) = rows.next()? {
            let amount: Money = row.get(1)?;
            if amount > CAR_LIMIT {
                *over.entry(row.get(0)?).or_default() += amount - CAR_LIMIT;
            }
        }
        Ok(over)
    }
}
