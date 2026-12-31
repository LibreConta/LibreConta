//! Fixed assets with their operations, and the expenses and income in advance, as the rows of
//! SAGA.

use rusqlite::OptionalExtension;

use super::{Cell, HashMap, Maker, ONLY_HERE, Own, Row, Unit, Units, rounded};
use crate::Result;
use crate::asset::{AssetEvent, EventKind, Method};
use crate::deferral::DeferralKind;
use crate::money::Money;
use crate::period::Month;

impl Maker<'_> {
    /// The asset of each entry of depreciation: SAGA writes its number beside the entry.
    pub(super) fn depreciated(&self) -> Result<HashMap<i64, i64>> {
        let mut read = self
            .ledger
            .conn
            .prepare("SELECT entry, asset FROM asset_depreciation")?;
        let rows = read.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(super) fn assets(&self, entries: &[super::Entry]) -> Result<Units> {
        let mut units = Units::new();
        let conn = &self.ledger.conn;
        if !conn.prepare("SELECT 1 FROM asset")?.exists([])? {
            return Ok(units);
        }
        for state in self.ledger.assets()? {
            let asset = &state.asset;
            let own = Own::of("asset", asset.id);
            let account = |a: &Option<crate::account::Symbol>| {
                Cell::text(a.as_ref().map_or("", crate::account::Symbol::as_str))
            };
            let events = self.ledger.asset_events(asset.id)?;
            // SAGA shows the linear share of the first day, also for an accelerated asset. A
            // remaining value typed by hand gives its own.
            let monthly = if state.hand_edited && asset.method == Method::Linear {
                state.monthly.bani()
            } else {
                rounded(asset.value.bani().into(), asset.months.into())
            };
            let monthly = ("AMORTLUNA", Cell::number(monthly, 2));
            // What it is after an operation was not seen.
            let (shown, first) = if events.is_empty() {
                (Some(monthly), None)
            } else {
                (None, Some(monthly))
            };
            units.push(Unit {
                title: format!("Imobilizarea {} {}", asset.number, asset.name),
                rows: vec![Row {
                    first: first
                        .into_iter()
                        .chain([("IS_NOU", Cell::Number(1, 0))])
                        .collect(),
                    ..Row::new(
                        "PVR",
                        vec![
                            ("ID", Cell::Of(own.clone())),
                            ("VAL", Cell::money(asset.value)),
                            ("VAL_ZI", Cell::money(state.inventory)),
                            ("VALRAM", Cell::money(asset.remaining.unwrap_or_default())),
                            ("AMORTPL", Cell::money(state.recorded)),
                            ("DATA", asset.date.map_or(Cell::Null, Cell::Day)),
                            ("NR", Cell::text(asset.document.clone())),
                            ("NRINV", Cell::text(asset.number.clone())),
                            ("DENUMIRE", Cell::text(asset.name.clone())),
                            ("DURATA_N", Cell::number(asset.months.into(), 0)),
                            (
                                "DUR_RAM",
                                Cell::number(asset.remaining_months.unwrap_or(0).into(), 0),
                            ),
                            (
                                "TIP_AM",
                                Cell::text(match asset.method {
                                    Method::Linear => "Liniara",
                                    Method::Accelerated => "Accelerata",
                                }),
                            ),
                            ("NECORP", Cell::flag(state.intangible)),
                            ("CONT", account(&asset.account)),
                            ("CONT_AM", account(&asset.depreciation_account)),
                            ("CONT_CH", account(&asset.expense_account)),
                            ("LOCATIE", self.place(asset.warehouse).0),
                            ("CODCLS", Cell::text(asset.class.clone())),
                        ]
                        .into_iter()
                        .chain(shown)
                        .collect(),
                    )
                }],
                own,
                entries: Vec::new(),
            });
            let validated = self.ledger.validated_asset_events(asset.id)?;
            for event in events {
                units.push(self.asset_event(
                    &event,
                    &asset.name,
                    validated.contains(&event.id),
                    entries,
                )?);
            }
        }
        Ok(units)
    }

    /// SAGA showed no example of an asset after one operation, only after two net revaluations
    /// that it had added up wrongly. An operation stays where it was made; its entries go over.
    fn asset_event(
        &self,
        event: &AssetEvent,
        asset: &str,
        validated: bool,
        entries: &[super::Entry],
    ) -> Result<Unit> {
        let own = Own::of("asset event", event.id);
        let what = match event.kind {
            EventKind::RevaluationNet => "Reevaluarea netă",
            EventKind::RevaluationGross => "Reevaluarea brută",
            EventKind::Modernization => "Modernizarea",
            EventKind::Suspension => "Suspendarea",
            EventKind::Reactivation => "Reactivarea",
            EventKind::Scrapping => "Casarea",
            EventKind::Sale => "Vânzarea",
        };
        let mut rows = vec![Row::new(
            ONLY_HERE,
            vec![
                ("ID", Cell::Of(Own::of("asset", event.asset))),
                ("TIP", Cell::text(what)),
                ("VALOARE", Cell::money(event.amount)),
                ("DATA", Cell::Day(event.date)),
                ("NR", Cell::text(event.document.clone())),
                ("DENUMIRE", Cell::text(event.note.clone())),
                ("VALIDAT", Cell::text(if validated { "V" } else { "" })),
            ],
        )];
        let mut read = self
            .ledger
            .conn
            .prepare_cached("SELECT entry FROM asset_event_entry WHERE event = ?1")?;
        let of = read.query_map([event.id], |r| r.get(0))?;
        let ids: Vec<i64> = of.collect::<rusqlite::Result<_>>()?;
        let noted: Vec<_> = entries.iter().filter(|e| ids.contains(&e.id)).collect();
        let place = super::Place {
            note: own.clone(),
            origin: "A",
            partner: String::new(),
        };
        rows.extend(self.entry_rows(&noted, &own, Some(&place))?);
        Ok(Unit {
            title: format!(
                "{what} {} din {}, imobilizarea {asset}",
                event.document,
                event.date.format("%d.%m.%Y")
            ),
            own,
            rows,
            entries: ids,
        })
    }

    pub(super) fn deferrals(&self) -> Result<Units> {
        let mut units = Units::new();
        for deferral in self.ledger.deferrals()? {
            let conn = &self.ledger.conn;
            let last: Option<(String, Money)> = conn
                .query_row(
                    "SELECT month, amount FROM deferral_posting WHERE deferral = ?1
                     ORDER BY month DESC LIMIT 1",
                    [deferral.id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let activity: Option<String> = conn
                .query_row(
                    "SELECT code FROM grp WHERE id = ?1",
                    [deferral.activity],
                    |r| r.get(0),
                )
                .optional()?;
            let left = deferral.months_left.unwrap_or(0);
            // When nothing is left, what the last month took and its last day stay there.
            let (monthly, ended) = match last {
                Some((month, amount)) if left == 0 => {
                    let month: Month = month.parse()?;
                    (amount, Cell::Day(month.last_day()))
                }
                _ => (deferral.monthly, Cell::Null),
            };
            let (kind, what) = match deferral.kind {
                DeferralKind::Expense => ("Cheltuiala in avans", "Cheltuiala în avans"),
                DeferralKind::Income => ("Venit in avans", "Venitul în avans"),
            };
            let own = Own::of("deferral", deferral.id);
            units.push(Unit {
                title: format!("{what} {} {}", deferral.number, deferral.notes)
                    .trim()
                    .to_owned(),
                rows: vec![Row::new(
                    "CV_AVANS",
                    vec![
                        ("ID", Cell::Of(own.clone())),
                        ("TIP_OP", Cell::text(kind)),
                        ("NR_DOC", Cell::text(deferral.number.clone())),
                        ("DATA", Cell::Day(deferral.start)),
                        ("DATA_SF", deferral.stop.map_or(Cell::Null, Cell::Day)),
                        ("DATA_IES", ended),
                        ("DURATA", Cell::number(deferral.months.into(), 0)),
                        ("DUR_RAM", Cell::number(left.into(), 0)),
                        ("CONT", Cell::text(deferral.account.as_str())),
                        ("CONT_COR", Cell::text(deferral.counterpart.as_str())),
                        ("VALOARE", Cell::money(deferral.value)),
                        (
                            "VAL_RAM",
                            Cell::money(deferral.value_left.unwrap_or_default()),
                        ),
                        ("AMORTPL", Cell::money(deferral.posted)),
                        ("AMORTLUNA", Cell::money(monthly)),
                        ("EXPLICATIE", Cell::text(deferral.notes.clone())),
                        ("CATEGORIE", Cell::text(activity.unwrap_or_default())),
                    ],
                )],
                own,
                entries: Vec::new(),
            });
        }
        Ok(units)
    }
}
