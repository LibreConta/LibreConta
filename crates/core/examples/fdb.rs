//! `fdb FILE` lists the tables of a Firebird 3 file with their rows, `fdb FILE TABLE [LIMIT]`
//! prints the rows of one.
use libreconta_core::firebird::{Database, Value};
use std::path::Path;

fn shown(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        Value::Text(t) => format!("{t:?}"),
        Value::Number(n, 0) => n.to_string(),
        Value::Number(n, s) => format!("{n}e{s}"),
        Value::Real(r) => r.to_string(),
        Value::Date(d) => d.to_string(),
        Value::Time(t) => t.to_string(),
        Value::Moment(m) => m.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Blob(_) => "<blob>".into(),
    }
}

fn main() -> libreconta_core::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let db = Database::open(Path::new(&args[0]))?;
    match args.get(1) {
        None => {
            for table in db.tables() {
                let mut n = 0;
                let done = db.rows(table, &mut |_| {
                    n += 1;
                    Ok(())
                });
                let names: Vec<&str> = table.columns.iter().map(|c| c.0.as_str()).collect();
                println!(
                    "{}\t{n}\t{}\t{}",
                    table.name,
                    done.map_or_else(|e| e.to_string(), |()| String::new()),
                    names.join(" ")
                );
            }
        }
        Some(name) => {
            let limit = args.get(2).and_then(|l| l.parse().ok()).unwrap_or(20);
            let table = db.table(name).expect("a table");
            let mut n = 0;
            db.rows(table, &mut |row| {
                n += 1;
                if n <= limit {
                    let cells: Vec<String> = table
                        .columns
                        .iter()
                        .map(|(c, at)| (c, row.values.get(*at).map_or_else(|| "?".into(), shown)))
                        .filter(|(_, v)| {
                            v != "-" && v != "\"\"" && v != "0" && !v.starts_with("0e")
                        })
                        .map(|(c, v)| format!("{c}={v}"))
                        .collect();
                    println!("{}", cells.join(" "));
                }
                Ok(())
            })?;
        }
    }
    Ok(())
}
