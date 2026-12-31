//! Employees from the XML of Revisal. All names, codes and numbers are made up.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use libreconta_core::Error;
use libreconta_core::employee::{Contract, Employee};
use libreconta_core::ledger::{Actor, Ledger};

struct Job<'a> {
    number: &'a str,
    start: &'a str,
    salary: &'a str,
    norm: &'a str,
    hours: Option<(&'a str, &'a str)>,
    duration: &'a str,
    until: &'a str,
    state: &'a str,
    struck: bool,
}

impl Default for Job<'_> {
    fn default() -> Self {
        Job {
            number: "1",
            start: "2020-02-03",
            salary: "4050",
            norm: "NormaIntreaga840",
            hours: None,
            duration: "Nedeterminata",
            until: "",
            state: "<StareCurenta i:type=\"ContractStareActiv\" />",
            struck: false,
        }
    }
}

/// The elements of a contract, in the order of the schema.
fn contract(job: &Job<'_>) -> String {
    let nil = |name: &str, value: &str| {
        if value.is_empty() {
            format!("<{name} i:nil=\"true\" />")
        } else {
            format!("<{name}>{value}</{name}>")
        }
    };
    let until = if job.until.is_empty() {
        String::new()
    } else {
        format!("{}T00:00:00", job.until)
    };
    let (hours, interval) = job.hours.unwrap_or_default();
    format!(
        "<Contract><Cor><Cod>251401</Cod><Versiune>9</Versiune></Cor>\
         <DataConsemnare>2020-01-30T00:00:00</DataConsemnare>\
         <DataContract>2020-01-30T00:00:00</DataContract>\
         <DataInceputContract>{}T00:00:00</DataInceputContract>{}\
         <NumarContract>{}</NumarContract><Radiat>{}</Radiat><Salariu>{}</Salariu>{}\
         <TimpMunca>{}{}<Norma>{}</Norma><Repartizare>OreDeZi</Repartizare></TimpMunca>\
         <TipContract>ContractIndividualMunca</TipContract><TipDurata>{}</TipDurata>\
         <TipNorma>NormaIntreaga</TipNorma></Contract>",
        job.start,
        nil("DataSfarsitContract", &until),
        job.number,
        job.struck,
        job.salary,
        job.state,
        nil("Durata", hours),
        nil("IntervalTimp", interval),
        job.norm,
        job.duration,
    )
}

fn person(name: &str, cnp: &str, jobs: &[Job<'_>]) -> String {
    let jobs: String = jobs.iter().map(contract).collect();
    format!(
        "<Salariat><Adresa>STR. EXEMPLULUI NR. 1</Adresa><Cnp>{cnp}</Cnp><CnpVechi i:nil=\"true\" />\
         <Contracte>{jobs}</Contracte><Localitate><CodSiruta>1160</CodSiruta></Localitate>\
         <Nationalitate><Nume>România</Nume></Nationalitate><Nume>{name}</Nume>\
         <Prenume>TEST</Prenume><TaraDomiciliu><Nume>România</Nume></TaraDomiciliu>\
         <TipActIdentitate>CarteIdentitate</TipActIdentitate></Salariat>"
    )
}

fn register(people: &[String]) -> String {
    format!(
        "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <XmlReport xmlns:i=\"http://www.w3.org/2001/XMLSchema-instance\" \
         xmlns=\"http://schemas.datacontract.org/2004/07/Revisal.Entities\">\
         <Header><ClientApplication>Revisal</ClientApplication><XmlVersion>2</XmlVersion></Header>\
         <Salariati>{}</Salariati></XmlReport>",
        people.concat()
    )
}

fn named(ledger: &Ledger, name: &str) -> Employee {
    ledger
        .employees()
        .unwrap()
        .into_iter()
        .find(|e| e.name == name)
        .unwrap()
}

const CNPS: [&str; 5] = [
    "1960101410019",
    "1900202400027",
    "2950303400034",
    "1880404400045",
    "2990505400056",
];

#[test]
fn employees_come_with_their_current_contract() {
    let mut ledger = books();
    let over = "<StareCurenta i:type=\"ContractStareIncetare\"><DataIncetare>2025-06-01T00:00:00</DataIncetare></StareCurenta>";
    let file = register(&[
        person(
            "UNU",
            CNPS[0],
            &[
                Job {
                    number: "7",
                    start: "2018-01-03",
                    state: over,
                    ..Job::default()
                },
                Job {
                    number: "12",
                    duration: "Determinata",
                    until: "2027-02-02",
                    ..Job::default()
                },
            ],
        ),
        person(
            "DOI",
            CNPS[1],
            &[Job {
                number: "13",
                salary: "2025",
                norm: "TimpPartial",
                hours: Some(("4", "OrePeZi")),
                state: over,
                ..Job::default()
            }],
        ),
        person(
            "TREI",
            CNPS[2],
            &[Job {
                number: "14",
                norm: "TimpPartial",
                hours: Some(("20", "OrePeSaptamana")),
                ..Job::default()
            }],
        ),
        // Only a struck contract.
        person(
            "PATRU",
            CNPS[3],
            &[Job {
                number: "15",
                struck: true,
                ..Job::default()
            }],
        ),
        // The number of a contract of another person.
        person(
            "CINCI",
            CNPS[4],
            &[Job {
                number: "12",
                ..Job::default()
            }],
        ),
    ]);
    let done = ledger.import_employees(&user(), "CLUJ", &file).unwrap();
    assert_eq!((done.added, done.skipped), (3, 0), "{:?}", done.notes);
    assert_eq!(
        done.notes,
        [
            "Poziția în fișier 4: nu are niciun contract neradiat.",
            "Poziția în fișier 5: numărul contractului este deja al altui salariat.",
            "Alte contracte ale acelorași salariați, nepreluate: 1.",
        ]
    );

    let first = named(&ledger, "UNU");
    assert_eq!(first.first_name, "TEST");
    assert_eq!(first.cnp, CNPS[0]);
    assert_eq!(first.contract, Contract::Permanent);
    assert_eq!(first.contract_number, "12");
    assert_eq!(first.contract_date, Some(day("2020-01-30")));
    assert_eq!(first.hired, Some(day("2020-02-03")));
    assert_eq!(first.last_day, None);
    assert_eq!(first.salary, lei("4050"));
    assert_eq!(first.daily_hours, 8);
    assert_eq!(first.cor_code, "251401");
    assert_eq!(first.street, "STR. EXEMPLULUI NR. 1");
    assert_eq!(
        (first.county.as_str(), first.city.as_str()),
        ("Alba", "ABRUD")
    );
    let kept = ledger.reges_record(first.id).unwrap().data;
    assert_eq!(kept.contract_type, "ContractIndividualMunca");
    assert_eq!(kept.duration, "Determinata");
    assert_eq!(kept.end_date, Some(day("2027-02-02")));

    let second = named(&ledger, "DOI");
    assert_eq!(second.daily_hours, 4);
    // The contract ends on the day after the last day of work.
    assert_eq!(second.last_day, Some(day("2025-05-31")));
    assert_eq!(named(&ledger, "TREI").daily_hours, 4);

    let again = ledger.import_employees(&user(), "CLUJ", &file).unwrap();
    assert_eq!((again.added, again.skipped), (0, 3), "{:?}", again.notes);
    assert_eq!(ledger.employees().unwrap().len(), 3);
}

#[test]
fn a_wrong_cnp_is_asked_about_and_never_written_out() {
    let mut ledger = books();
    let wrong = "1960101410018";
    let file = register(&[
        person("UNU", wrong, &[Job::default()]),
        person(
            "DOI",
            CNPS[1],
            &[Job {
                number: "2",
                salary: "12,50",
                ..Job::default()
            }],
        ),
    ]);
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let asked = ledger
        .import_employees(&careful, "CLUJ", &file)
        .unwrap_err();
    assert!(matches!(asked, Error::Confirm(_)));
    assert!(!asked.to_string().contains(wrong));
    assert!(ledger.employees().unwrap().is_empty());

    let done = ledger.import_employees(&user(), "CLUJ", &file).unwrap();
    assert_eq!(done.added, 1);
    assert_eq!(
        done.notes,
        ["Poziția în fișier 2: salariul nu este un număr de lei întregi."]
    );
    assert!(!format!("{:?}", done.notes).contains(CNPS[1]));
}

#[test]
fn what_is_not_taken_over_is_said() {
    let mut ledger = books();
    let suspended = "<SporuriSalariu><Spor><IsProcent>false</IsProcent><Valoare>150</Valoare></Spor></SporuriSalariu>\
                     <StareCurenta i:type=\"ContractStareSuspendare\" />";
    let file = register(&[person(
        "UNU",
        CNPS[0],
        &[Job {
            state: suspended,
            ..Job::default()
        }],
    )]);
    let done = ledger.import_employees(&user(), "CLUJ", &file).unwrap();
    assert_eq!(done.added, 1);
    assert_eq!(
        done.notes,
        [
            "Poziția în fișier 1: contract suspendat în Revisal: introduceți suspendarea în program.",
            "Poziția în fișier 1: sporurile din Revisal nu sunt preluate: introduceți-le în program.",
        ]
    );
}

#[test]
fn the_archive_of_revisal_and_other_files_are_refused_plainly() {
    let mut ledger = books();
    for archive in ["PK\u{3}\u{4}xyz", "abc\0def"] {
        let refused = ledger
            .import_employees(&user(), "CLUJ", archive)
            .unwrap_err();
        assert!(refused.to_string().contains("XML"), "{refused}");
    }
    let empty = register(&[]);
    let refused = ledger
        .import_employees(&user(), "CLUJ", &empty)
        .unwrap_err();
    assert!(refused.to_string().contains("nu are salariați"));
    let hostile = "<!DOCTYPE XmlReport [<!ENTITY a \"b\">]><XmlReport>&a;</XmlReport>";
    assert!(ledger.import_employees(&user(), "CLUJ", hostile).is_err());
    assert!(ledger.employees().unwrap().is_empty());
}
