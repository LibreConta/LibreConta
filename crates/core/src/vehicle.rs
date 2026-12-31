//! Company vehicles: their insurance, inspections and vignettes, and the trip sheets.

use chrono::{Days, NaiveDate, NaiveDateTime};
use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};

use crate::decimal::Decimal;
use crate::ledger::{Actor, Ledger, log};
use crate::master::{delete_record, required, taken};
use crate::money::Money;
use crate::{Error, Result};

/// A document is marked this many days before it expires, as in the reference program.
pub const WARNING_DAYS: u64 = 10;

pub type Litres = Decimal<2>;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Vehicle {
    pub id: i64,
    pub registration: String,
    pub model: String,
    pub category: String,
    pub fuel: String,
    pub driver: String,
    /// Litres per 100 km.
    pub consumption: Litres,
    pub notes: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaperKind {
    /// Third party liability (RCA).
    #[default]
    Insurance,
    Casco,
    /// Periodic technical inspection (ITP).
    Inspection,
    /// Road vignette.
    Vignette,
    Service,
    Other,
    /// Any insurance besides liability and Casco.
    OtherInsurance,
    /// The transport licence.
    Licence,
    Tachograph,
    Tax,
    /// A repair or service visit, besides the scheduled overhaul.
    Repair,
}

impl PaperKind {
    const ALL: [(PaperKind, &'static str, &'static str); 11] = [
        (PaperKind::Insurance, "insurance", "Asigurare obligatorie"),
        (PaperKind::Casco, "casco", "CASCO"),
        (PaperKind::Inspection, "inspection", "ITP"),
        (PaperKind::Vignette, "vignette", "Rovinietă"),
        (PaperKind::Service, "service", "Revizie"),
        (PaperKind::Other, "other", "Altele"),
        (
            PaperKind::OtherInsurance,
            "other_insurance",
            "Alte asigurări",
        ),
        (PaperKind::Licence, "licence", "Licență transport"),
        (PaperKind::Tachograph, "tachograph", "Verificare tahograf"),
        (PaperKind::Tax, "tax", "Impozit"),
        (PaperKind::Repair, "repair", "Service"),
    ];

    fn code(self) -> &'static str {
        Self::ALL[self as usize].1
    }

    pub fn label(self) -> &'static str {
        Self::ALL[self as usize].2
    }

    pub(crate) fn from_code(code: &str) -> PaperKind {
        Self::ALL
            .iter()
            .find(|(_, c, _)| *c == code)
            .map_or(PaperKind::Other, |(kind, _, _)| *kind)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Paper {
    pub id: i64,
    pub vehicle: i64,
    pub kind: PaperKind,
    pub number: String,
    pub supplier: String,
    /// The date of the document; its cost belongs to that day.
    pub document_date: Option<NaiveDate>,
    pub valid_from: Option<NaiveDate>,
    pub valid_until: Option<NaiveDate>,
    pub cost: Money,
    pub notes: String,
}

/// A vehicle with the date until which each kind of document is valid.
#[derive(Debug, Clone, Serialize)]
pub struct VehicleState {
    #[serde(flatten)]
    pub vehicle: Vehicle,
    pub insurance: Option<NaiveDate>,
    pub inspection: Option<NaiveDate>,
    pub vignette: Option<NaiveDate>,
    pub service: Option<NaiveDate>,
    pub casco: Option<NaiveDate>,
    pub other_insurance: Option<NaiveDate>,
    pub licence: Option<NaiveDate>,
    pub tachograph: Option<NaiveDate>,
    pub tax: Option<NaiveDate>,
    /// Documents that expire soon or have expired, as messages.
    pub alerts: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Leg {
    pub origin: String,
    pub target: String,
    pub km: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Trip {
    pub id: i64,
    pub vehicle: i64,
    pub number: String,
    pub date: Option<NaiveDate>,
    pub driver: String,
    pub purpose: String,
    pub odometer_start: u32,
    /// The start plus the kilometres of the route when zero.
    pub odometer_end: u32,
    /// Fuel bought on the way.
    pub fuel: Litres,
    pub legs: Vec<Leg>,
    /// The day and hour of leaving and of arriving, as "2026-03-01T08:00", or empty.
    pub departure: String,
    pub arrival: String,
    /// What the trip is worth, as typed.
    pub value: Money,
    /// Litres per 100 km of this trip; that of the vehicle when empty.
    pub norm: Option<Litres>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TripSheet {
    #[serde(flatten)]
    pub trip: Trip,
    pub km: u32,
    /// What the standard consumption allows for those kilometres.
    pub normal_fuel: Litres,
    /// The litres per 100 km that it was computed with.
    pub consumption: Litres,
}

impl Ledger {
    pub fn vehicles(&self, today: NaiveDate) -> Result<Vec<VehicleState>> {
        let mut statement = self
            .conn
            .prepare("SELECT * FROM vehicle ORDER BY registration")?;
        let vehicles = statement
            .query_map([], vehicle_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let warn = today
            .checked_add_days(Days::new(WARNING_DAYS))
            .ok_or(Error::InvalidPeriod)?;
        let mut states = Vec::new();
        for vehicle in vehicles {
            let mut until = [None; PaperKind::ALL.len()];
            let mut latest = self.conn.prepare_cached(
                "SELECT kind, max(valid_until) FROM vehicle_paper WHERE vehicle = ?1 GROUP BY kind",
            )?;
            let rows = latest.query_map([vehicle.id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, NaiveDate>(1)?))
            })?;
            let mut alerts = Vec::new();
            for row in rows {
                let (kind, date) = row?;
                let kind = PaperKind::from_code(&kind);
                until[kind as usize] = Some(date);
                if date <= warn && !matches!(kind, PaperKind::Other | PaperKind::Repair) {
                    let verb = if date < today { "a expirat" } else { "expiră" };
                    alerts.push(format!(
                        "{} {} {verb} la {}",
                        vehicle.registration,
                        kind.label(),
                        date.format("%d.%m.%Y")
                    ));
                }
            }
            states.push(VehicleState {
                insurance: until[PaperKind::Insurance as usize],
                inspection: until[PaperKind::Inspection as usize],
                vignette: until[PaperKind::Vignette as usize],
                service: until[PaperKind::Service as usize],
                casco: until[PaperKind::Casco as usize],
                other_insurance: until[PaperKind::OtherInsurance as usize],
                licence: until[PaperKind::Licence as usize],
                tachograph: until[PaperKind::Tachograph as usize],
                tax: until[PaperKind::Tax as usize],
                vehicle,
                alerts,
            });
        }
        Ok(states)
    }

    fn vehicle(&self, id: i64) -> Result<Vehicle> {
        let mut statement = self.conn.prepare("SELECT * FROM vehicle WHERE id = ?1")?;
        let mut rows = statement.query_map([id], vehicle_from_row)?;
        rows.next()
            .transpose()?
            .ok_or(Error::UnknownRecord("Mașina"))
    }

    pub fn save_vehicle(&mut self, actor: &Actor, id: Option<i64>, data: &Vehicle) -> Result<i64> {
        let registration = required(&data.registration, "Număr de înmatriculare")?.to_uppercase();
        if data.consumption.is_negative() || data.consumption.units() > 100_000 {
            return Err(Error::OutOfRange("Consum la 100 km"));
        }
        if let Some(id) = id {
            self.vehicle(id)?;
        }
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO vehicle VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (id) DO UPDATE SET registration = ?2, model = ?3, category = ?4,
                 fuel = ?5, driver = ?6, consumption = ?7, notes = ?8",
            params![
                id,
                registration,
                data.model.trim(),
                data.category.trim(),
                data.fuel.trim(),
                data.driver.trim(),
                data.consumption,
                data.notes.trim()
            ],
        )
        .map_err(taken(&registration))?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(&tx, actor, "salvare mașină", &registration)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn delete_vehicle(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let vehicle = self.vehicle(id)?;
        actor.confirm(format!(
            "Ștergeți mașina {} cu documentele și foile de parcurs?",
            vehicle.registration
        ))?;
        let tx = self.write()?;
        let sql = "DELETE FROM vehicle WHERE id = ?1";
        delete_record(&tx, actor, sql, id, "ștergere mașină", vehicle.registration)?;
        tx.commit()?;
        Ok(())
    }

    pub fn vehicle_papers(&self, vehicle: i64) -> Result<Vec<Paper>> {
        let mut statement = self.conn.prepare(
            "SELECT * FROM vehicle_paper WHERE vehicle = ?1 ORDER BY valid_until DESC, id DESC",
        )?;
        let rows = statement.query_map([vehicle], paper_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The documents of one vehicle or of all, dated within the interval (without a date,
    /// those whose validity starts in it), as the reference program counts the costs.
    pub fn paper_report(
        &self,
        vehicle: Option<i64>,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<(String, Paper)>> {
        let mut statement = self.conn.prepare(
            "SELECT p.*, v.registration FROM vehicle_paper p JOIN vehicle v ON v.id = p.vehicle
             WHERE (?1 IS NULL OR p.vehicle = ?1)
                 AND coalesce(p.document_date, p.valid_from) BETWEEN ?2 AND ?3
             ORDER BY v.registration, p.kind, coalesce(p.document_date, p.valid_from), p.id",
        )?;
        let rows = statement.query_map(params![vehicle, from, to], |r| {
            Ok((r.get("registration")?, paper_from_row(r)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_vehicle_paper(&mut self, actor: &Actor, paper: &Paper) -> Result<()> {
        let vehicle = self.vehicle(paper.vehicle)?;
        let (Some(from), Some(until)) = (paper.valid_from, paper.valid_until) else {
            return Err(Error::MissingField("Valabil de la / până la"));
        };
        if until < from {
            return Err(Error::InvalidPeriod);
        }
        let tx = self.write()?;
        let values = params![
            paper.vehicle,
            paper.kind.code(),
            paper.number.trim(),
            paper.supplier.trim(),
            from,
            until,
            paper.cost,
            paper.notes.trim(),
            paper.document_date,
            (paper.id != 0).then_some(paper.id)
        ];
        let changed = tx.execute(
            "INSERT INTO vehicle_paper (vehicle, kind, number, supplier, valid_from, valid_until,
                 cost, notes, document_date, id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT (id) DO UPDATE SET kind = ?2, number = ?3, supplier = ?4,
                 valid_from = ?5, valid_until = ?6, cost = ?7, notes = ?8, document_date = ?9
             WHERE vehicle = ?1",
            values,
        )?;
        if changed == 0 {
            return Err(Error::UnknownRecord("Documentul"));
        }
        let detail = format!("{} {}", vehicle.registration, paper.kind.label());
        log(&tx, actor, "document mașină", &detail)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_vehicle_paper(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        if tx.execute("DELETE FROM vehicle_paper WHERE id = ?1", [id])? == 0 {
            return Err(Error::UnknownRecord("Documentul mașinii"));
        }
        log(&tx, actor, "ștergere document mașină", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    pub fn trips(&self, vehicle: i64, from: NaiveDate, to: NaiveDate) -> Result<Vec<TripSheet>> {
        let consumption = self.vehicle(vehicle)?.consumption;
        let mut statement = self.conn.prepare(
            "SELECT * FROM trip WHERE vehicle = ?1 AND date BETWEEN ?2 AND ?3 ORDER BY date, id",
        )?;
        let trips = statement
            .query_map(params![vehicle, from, to], |r| {
                Ok(Trip {
                    id: r.get("id")?,
                    vehicle: r.get("vehicle")?,
                    number: r.get("number")?,
                    date: r.get("date")?,
                    driver: r.get("driver")?,
                    purpose: r.get("purpose")?,
                    odometer_start: r.get("odometer_start")?,
                    odometer_end: r.get("odometer_end")?,
                    fuel: r.get("fuel")?,
                    legs: Vec::new(),
                    departure: r.get("departure")?,
                    arrival: r.get("arrival")?,
                    value: r.get("value")?,
                    norm: r.get("norm")?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut legs = self
            .conn
            .prepare("SELECT origin, target, km FROM trip_leg WHERE trip = ?1 ORDER BY position")?;
        trips
            .into_iter()
            .map(|mut trip| {
                trip.legs = legs
                    .query_map([trip.id], |r| {
                        Ok(Leg {
                            origin: r.get(0)?,
                            target: r.get(1)?,
                            km: r.get(2)?,
                        })
                    })?
                    .collect::<rusqlite::Result<_>>()?;
                let km: u32 = trip.legs.iter().map(|l| l.km).sum();
                let consumption = trip.norm.unwrap_or(consumption);
                let normal_fuel = consumption.scaled(i64::from(km), 100)?;
                Ok(TripSheet {
                    trip,
                    km,
                    normal_fuel,
                    consumption,
                })
            })
            .collect()
    }

    pub fn save_trip(&mut self, actor: &Actor, trip: &Trip) -> Result<()> {
        let vehicle = self.vehicle(trip.vehicle)?;
        let moment = |text: &str| {
            (!text.is_empty())
                .then(|| NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M"))
                .transpose()
                .map_err(|_| Error::InvalidPeriod)
        };
        let (departure, arrival) = (moment(&trip.departure)?, moment(&trip.arrival)?);
        if let (Some(departure), Some(arrival)) = (departure, arrival)
            && arrival < departure
        {
            return Err(Error::InvalidPeriod);
        }
        if trip.value.is_negative()
            || trip
                .norm
                .is_some_and(|n| n.is_negative() || n.units() > 100_000)
        {
            return Err(Error::OutOfRange("Foaie de parcurs"));
        }
        let date = trip
            .date
            .or_else(|| departure.map(|d| d.date()))
            .ok_or(Error::MissingField("Data"))?;
        if trip.legs.is_empty() || trip.legs.len() > 50 {
            return Err(Error::MissingField("Traseu"));
        }
        if trip.fuel.is_negative() || trip.legs.iter().any(|l| l.km > 100_000) {
            return Err(Error::OutOfRange("Traseu"));
        }
        let km: u32 = trip.legs.iter().map(|l| l.km).sum();
        let end = match trip.odometer_end {
            0 => trip.odometer_start.checked_add(km).ok_or(Error::TooLarge)?,
            end => end,
        };
        if end < trip.odometer_start {
            return Err(Error::Rule(
                "Kilometrajul la sosire este mai mic decât la plecare".to_owned(),
            ));
        }
        if end - trip.odometer_start != km {
            actor.confirm(format!(
                "Kilometrajul arată {} km, iar traseul {km} km. Continuați?",
                end - trip.odometer_start
            ))?;
        }
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO trip (vehicle, number, date, driver, purpose, odometer_start,
                 odometer_end, fuel, departure, arrival, value, norm)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                trip.vehicle,
                trip.number.trim(),
                date,
                trip.driver.trim(),
                trip.purpose.trim(),
                trip.odometer_start,
                end,
                trip.fuel,
                trip.departure,
                trip.arrival,
                trip.value,
                trip.norm
            ],
        )?;
        let id = tx.last_insert_rowid();
        for (position, leg) in trip.legs.iter().enumerate() {
            tx.execute(
                "INSERT INTO trip_leg VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    id,
                    position as i64,
                    leg.origin.trim(),
                    leg.target.trim(),
                    leg.km
                ],
            )?;
        }
        let detail = format!("{} {date}", vehicle.registration);
        log(&tx, actor, "foaie de parcurs", &detail)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_trip(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        if tx.execute("DELETE FROM trip WHERE id = ?1", [id])? == 0 {
            return Err(Error::UnknownRecord("Foaia de parcurs"));
        }
        log(&tx, actor, "ștergere foaie de parcurs", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }
}

fn vehicle_from_row(r: &Row<'_>) -> rusqlite::Result<Vehicle> {
    Ok(Vehicle {
        id: r.get("id")?,
        registration: r.get("registration")?,
        model: r.get("model")?,
        category: r.get("category")?,
        fuel: r.get("fuel")?,
        driver: r.get("driver")?,
        consumption: r.get("consumption")?,
        notes: r.get("notes")?,
    })
}

fn paper_from_row(r: &Row<'_>) -> rusqlite::Result<Paper> {
    let kind: String = r.get("kind")?;
    Ok(Paper {
        id: r.get("id")?,
        vehicle: r.get("vehicle")?,
        kind: PaperKind::from_code(&kind),
        number: r.get("number")?,
        supplier: r.get("supplier")?,
        document_date: r.get("document_date")?,
        valid_from: r.get("valid_from")?,
        valid_until: r.get("valid_until")?,
        cost: r.get("cost")?,
        notes: r.get("notes")?,
    })
}

/// What a travel order shows from "Deconturi": the money given to the employee and what was
/// accounted for, on the settlement account of the trip, within its days.
#[derive(Debug, Clone, Serialize)]
pub struct TravelAmounts {
    pub advance: Money,
    pub spent: Money,
    /// What the travel order says about the delegate.
    pub job: String,
    pub id_card: String,
}

impl Ledger {
    pub fn travel_amounts(&self, per_diem: i64) -> Result<TravelAmounts> {
        let trip = self.per_diem(per_diem)?;
        let day = |moment: &str| moment.get(..10).unwrap_or_default().to_owned();
        let treasury = self.settings()?.treasury;
        let accounts = self.auto_accounts()?;
        let money = |symbol: &str| {
            symbol.parse().is_ok_and(|s: crate::account::Symbol| {
                treasury.iter().any(|t| s.belongs_to(t.as_str()))
                    && accounts.register_of(&s) != "advances"
            })
        };
        let mut statement = self.conn.prepare(
            "SELECT debit, credit, amount FROM entry
             WHERE ?1 IN (debit, credit) AND date BETWEEN ?2 AND ?3",
        )?;
        let account = trip.account.as_str();
        let mut rows = statement.query(rusqlite::params![
            account,
            day(&trip.departure),
            day(&trip.arrival)
        ])?;
        let employee = self.employee(trip.employee)?;
        let mut amounts = TravelAmounts {
            advance: Money::ZERO,
            spent: Money::ZERO,
            job: employee.job,
            id_card: [
                employee.id_card.clone(),
                Some(employee.id_card_by.trim())
                    .filter(|by| !by.is_empty())
                    .map(|by| format!("eliberat de {by}"))
                    .unwrap_or_default(),
                employee
                    .id_card_date
                    .map(|on| format!("la {}", on.format("%d.%m.%Y")))
                    .unwrap_or_default(),
            ]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        };
        while let Some(row) = rows.next()? {
            let (debit, credit): (String, String) = (row.get(0)?, row.get(1)?);
            let amount: Money = row.get(2)?;
            if debit == account && money(&credit) {
                amounts.advance += amount;
            } else if credit == account && !money(&debit) {
                amounts.spent += amount;
            }
        }
        Ok(amounts)
    }
}
