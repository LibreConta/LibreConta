//! `take DATA FOLDER`: takes all companies of a folder of SAGA C over into a data folder.
use libreconta_core::company::Companies;
use libreconta_core::ledger::Actor;
use std::path::Path;

fn main() -> libreconta_core::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut companies = Companies::open(Path::new(&args[0]))?;
    let actor = Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    };
    for found in companies.saga_companies(Path::new(&args[1]))? {
        println!(
            "== {} {} ({}) {:?}",
            found.code, found.name, found.tax_code, found.problem
        );
        match companies.take_from_saga(&actor, &found, None) {
            Ok(r) => println!(
                "{} {} entries {} accounts {} months {} D {} C {} in {:.2} s\n taken {:?}\n left {:?}\n notes {:?}\n differs {:?}\n found {:?} documents {} stock {}",
                r.code,
                r.name,
                r.entries,
                r.accounts,
                r.months,
                r.debit,
                r.credit,
                r.seconds,
                r.taken,
                r.left
                    .iter()
                    .map(|l| format!("{} {}", l.table, l.rows))
                    .collect::<Vec<_>>(),
                r.notes,
                r.differs,
                r.found,
                r.documents,
                r.stock
            ),
            Err(e) => println!("ERROR {e}"),
        }
    }
    Ok(())
}
