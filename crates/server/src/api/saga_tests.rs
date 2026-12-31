//! The link with SAGA C through its addresses. Its databases are not part of the program: without
//! `SAGA_DB_DIR` the last three have nothing to try, and without `LIBRECONTA_ISQL` nothing can
//! be written in them.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use axum::body::to_bytes;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use libreconta_core::saga::Firebird;
use serde_json::{Value, json};

use super::security_tests::{Reply, Server};
use crate::firebird_tool::Finder;

const LINK: &str = "/api/saga/link/0001";

async fn yes(server: &Server, path: &str, admin: &str, body: Value) -> Reply {
    let answered = [("confirmed", "1")];
    server
        .send("POST", path, admin, &body.to_string(), &answered)
        .await
}

fn error(reply: &Reply) -> &str {
    reply.body["error"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn a_link_needs_a_company_a_database_and_for_writing_the_tool() {
    let (server, admin) = Server::started().await;
    let server = server.with_tool(Finder(|| None));
    let state = server.get(LINK, &admin).await;
    assert_eq!(state.status, StatusCode::OK, "{}", state.body);
    let nothing = json!({ "link": null, "tool": false, "tool_place": null });
    assert_eq!(state.body, nothing);

    let elsewhere = "/api/saga/link/0099";
    assert_eq!(
        server.get(elsewhere, &admin).await.status,
        StatusCode::NOT_FOUND
    );
    for (path, body) in [
        ("", json!({ "mode": "off" })),
        ("", json!({ "mode": "read", "file": "/" })),
        ("/sync", json!({ "look": true })),
        ("/export", json!({ "empty": "/" })),
    ] {
        let reply = yes(&server, &format!("{elsewhere}{path}"), &admin, body).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
    }
    let path = format!("{elsewhere}/export/x.zip");
    let reply = server.get(&path, &admin).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);

    let folder = tempfile::tempdir().unwrap();
    let place = |name: &str| folder.path().join(name).display().to_string();
    fs::write(place("altceva.txt"), "x").unwrap();
    fs::create_dir_all(place("0001")).unwrap();
    fs::write(place("0001/cont_baza.fdb"), "nu este o bază de date").unwrap();
    for (mode, file, said) in [
        ("write", String::new(), "motorul Firebird"),
        ("read", String::new(), "Baza de date SAGA C"),
        ("read", place("lipsă"), "nu există"),
        ("read", place("altceva.txt"), "cont_baza.fdb"),
        ("read", place("0001"), ""),
    ] {
        let body = json!({ "mode": mode, "file": file });
        let reply = yes(&server, LINK, &admin, body).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{mode} {file}: {}",
            reply.body
        );
        assert!(error(&reply).contains(said), "{file}: {}", reply.body);
    }
    let reply = yes(&server, LINK, &admin, json!({ "mode": "altfel" })).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let sync = format!("{LINK}/sync");
    let reply = yes(&server, &sync, &admin, json!({})).await;
    assert!(error(&reply).contains("nu are legătură"), "{}", reply.body);
    let export = format!("{LINK}/export");
    let reply = yes(&server, &export, &admin, json!({ "empty": place("0001") })).await;
    assert!(error(&reply).contains("motorul Firebird"), "{}", reply.body);
    assert_eq!(server.get(LINK, &admin).await.body, nothing);
}

/// The copy of a database is often the first thing that a full disk stops.
#[tokio::test]
async fn a_full_disk_is_said_in_plain_words() {
    let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
    let reply = super::Failure(full.into()).into_response();
    assert_eq!(reply.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = to_bytes(reply.into_body(), usize::MAX).await.unwrap();
    let body = String::from_utf8(body.to_vec()).unwrap();
    assert!(body.contains("Nu mai este loc pe disc"), "{body}");
}

#[tokio::test]
async fn only_the_archives_for_saga_can_be_fetched_by_name() {
    let (server, admin) = Server::started().await;
    let folder = server.folder().join("0001/punte");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("una.zip"), "PK").unwrap();
    fs::write(folder.join("cont_baza-2026-12-30.fdb"), "x").unwrap();
    let fetched = |name: &str| format!("{LINK}/export/{name}");
    let status = server.get(&fetched("una.zip"), &admin).await.status;
    assert_eq!(status, StatusCode::OK);
    for name in [
        "alta.zip",
        "cont_baza-2026-12-30.fdb",
        "..%2Fregistre.db",
        "..%2Fpunte%2Funa.zip",
    ] {
        let status = server.get(&fetched(name), &admin).await.status;
        assert_eq!(status, StatusCode::NOT_FOUND, "{name}");
    }
}

/// A folder like that of SAGA C, with one company.
fn saga(moment: &str) -> Option<(tempfile::TempDir, PathBuf)> {
    let from = PathBuf::from(std::env::var_os("SAGA_DB_DIR")?).join(moment);
    let folder = tempfile::tempdir().unwrap();
    fs::copy(from.join("config.fdb"), folder.path().join("config.fdb")).unwrap();
    fs::create_dir(folder.path().join("0001")).unwrap();
    let file = folder.path().join("0001/cont_baza.fdb");
    fs::copy(from.join("0001.fdb"), &file).unwrap();
    Some((folder, file))
}

/// Takes the company over and links it; gives its code.
async fn linked(server: &Server, admin: &str, place: &Path) -> String {
    let body = json!({ "place": place, "code": "0001" });
    let taken = yes(server, "/api/saga", admin, body).await;
    assert_eq!(taken.status, StatusCode::OK, "{}", taken.body);
    let code = taken.body["code"].as_str().unwrap().to_owned();
    let path = format!("/api/saga/link/{code}");
    let body = json!({ "mode": "write", "file": place });
    let asked = server.post(&path, admin, body.clone()).await;
    assert_eq!(asked.status, StatusCode::CONFLICT, "{}", asked.body);
    let done = yes(server, &path, admin, body).await;
    assert_eq!(done.body["done"], true, "{}", done.body);
    code
}

fn entry(document: &str) -> Value {
    json!({ "date": "2026-12-20", "document": document, "debit": "628", "credit": "5121",
        "amount": "10.00", "explanation": "de aici" })
}

#[tokio::test]
async fn an_entry_goes_into_the_database_and_comes_back() {
    if std::env::var_os("LIBRECONTA_ISQL").is_none() {
        return;
    }
    let Some((folder, _file)) = saga("tools-1") else {
        return;
    };
    let (server, admin) = Server::started().await;
    let code = linked(&server, &admin, folder.path()).await;
    let entries = format!("/api/companies/{code}/entries");
    let made = yes(&server, &entries, &admin, entry("PUNTE 1")).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    let sync = format!("/api/saga/link/{code}/sync");
    let seen = server.post(&sync, &admin, json!({ "look": true })).await;
    assert_eq!(seen.body["to_saga_count"], 1, "{}", seen.body);
    assert_eq!(seen.body["done"], false);
    let done = server.post(&sync, &admin, json!({})).await;
    assert_eq!(done.body["done"], true, "{}", done.body);
    let state = server
        .get(&format!("/api/saga/link/{code}"), &admin)
        .await
        .body;
    assert_eq!(state["link"]["mode"], "write");
    assert!(!state["link"]["last"].as_str().unwrap().is_empty());

    let body = json!({ "place": folder.path(), "code": "0001" });
    let again = yes(&server, "/api/saga", &admin, body).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.body);
    let other = again.body["code"].as_str().unwrap();
    assert_ne!(other, code);
    let path = format!("/api/companies/{other}/entries?from=2026-12-20&to=2026-12-20");
    let there = server.get(&path, &admin).await.body;
    let there = there.as_array().unwrap();
    let found = there.iter().find(|e| e["document"] == "PUNTE 1").unwrap();
    assert_eq!(found["amount"], "10.00");
}

/// What SAGA C itself has no command for: a company as it is when it has just been made.
fn emptied(file: &Path) {
    const VALIDATED: [&str; 8] = [
        "INTRARI",
        "IESIRI",
        "TRANSFERURI",
        "BONURI",
        "PRED_DET",
        "INVENTAR",
        "CASARE",
        "PV_PV",
    ];
    const TABLES: [&str; 45] = [
        "REGISTRU",
        "NOTE_FACTURI",
        "FACT_AVIZ",
        "MISCARI",
        "INTR_DET",
        "INTRARI",
        "IES_DET",
        "IESIRI",
        "TRAN_DET",
        "TRANSFERURI",
        "BON_DET",
        "BONURI",
        "PRED_DET",
        "INV_DET",
        "INVENTAR",
        "ARTICOLE",
        "FURNIZORI",
        "CLIENTI",
        "GESTIUNI",
        "GESTIUNI_GV",
        "INCHIDERI",
        "SALARIATI",
        "PVR",
        "PVR_DET",
        "INTRD",
        "EXPORT",
        "INTRARI_ASOC",
        "CEC",
        "NOTE_CECURI",
        "CV_AVANS",
        "STATE",
        "CALCULE",
        "CONTRACTE",
        "CONTRACTE_DET",
        "COM_M",
        "COMENZI",
        "SPECIAL",
        "REGLARI",
        "PV_PV",
        "DC",
        "DC_DET",
        "CASARE_DET",
        "CASARE",
        "ART_ANTE",
        "INCH_CV",
    ];
    let mut script = String::from("SET BAIL ON;\n");
    for table in VALIDATED {
        script.push_str(&format!("UPDATE {table} SET VALIDAT = NULL;\n"));
    }
    for table in TABLES {
        script.push_str(&format!("DELETE FROM {table};\n"));
    }
    script.push_str(
        "DELETE FROM CONTURI WHERE CONT CONTAINING '.';
         UPDATE CONTURI SET DEB_INIT = 0, CRED_INIT = 0, DEB_PREC = 0, CRED_PREC = 0;
         UPDATE SOCIET SET DATA_INCH = NULL, PRELUAT = 0, DATA_PREL = NULL;
         COMMIT;\n",
    );
    let tool = crate::firebird_tool::find().unwrap();
    tool.run(file, script.as_bytes()).unwrap();
}

#[tokio::test]
async fn an_archive_for_saga_is_made_and_fetched() {
    if std::env::var_os("LIBRECONTA_ISQL").is_none() {
        return;
    }
    let (Some((folder, _file)), Some((empty, database))) = (saga("tools-1"), saga("tools-1"))
    else {
        return;
    };
    let (server, admin) = Server::started().await;
    let body = json!({ "place": folder.path(), "code": "0001" });
    let taken = yes(&server, "/api/saga", &admin, body).await;
    let code = taken.body["code"].as_str().unwrap();
    let export = format!("/api/saga/link/{code}/export");
    let full = json!({ "empty": empty.path().join("0001") });
    let refused = server.post(&export, &admin, full.clone()).await;
    assert!(
        error(&refused).contains("nu este goală"),
        "{}",
        refused.body
    );
    emptied(&database);
    let bytes = fs::read(&database).unwrap();
    let made = server.post(&export, &admin, full).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    assert!(made.body["written"].as_u64().unwrap() > 20);
    assert_eq!(fs::read(&database).unwrap(), bytes);
    let name = made.body["name"].as_str().unwrap();
    let kept = server.folder().join(code).join("punte").join(name);
    assert!(fs::read(kept).unwrap().starts_with(b"PK"));
    let fetched = server.get(&format!("{export}/{name}"), &admin).await;
    assert_eq!(fetched.status, StatusCode::OK);
}

/// The tool of this test says that it has started and waits for a sign.
#[cfg(unix)]
#[tokio::test]
async fn a_second_synchronization_is_refused_and_nobody_else_waits() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::OnceLock;
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    let Some((folder, file)) = saga("tools-1") else {
        return;
    };
    let program = folder.path().join("isql");
    let script = "#!/bin/sh
touch \"$0.started\"
for _ in $(seq 200); do [ -f \"$0.go\" ] && exit; sleep 0.05; done
";
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    PROGRAM.set(program.clone()).unwrap();
    let stand_in = || {
        PROGRAM
            .get()
            .map(|p| crate::firebird_tool::Tool::stand_in(p))
    };

    let (server, admin) = Server::started().await;
    let server = server.with_tool(Finder(stand_in));
    let code = linked(&server, &admin, folder.path()).await;
    let entries = format!("/api/companies/{code}/entries");
    let made = yes(&server, &entries, &admin, entry("PUNTE 2")).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    let bytes = fs::read(&file).unwrap();
    let link = format!("/api/saga/link/{code}");
    let sync = format!("{link}/sync");

    let beside = async {
        while !program.with_extension("started").exists() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let second = server.post(&sync, &admin, json!({})).await;
        assert_eq!(second.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(error(&second).contains("lucrează acum"), "{}", second.body);
        // The books of this and of the other companies go on.
        let more = yes(&server, &entries, &admin, entry("PUNTE 3")).await;
        assert_eq!(more.status, StatusCode::OK, "{}", more.body);
        assert_eq!(server.get(&link, &admin).await.status, StatusCode::OK);
        fs::write(program.with_extension("go"), "").unwrap();
    };
    // A takeover waits for its turn, and holds up nobody meanwhile.
    let body = json!({ "place": folder.path(), "code": "0001" });
    let (first, taken, ()) = tokio::join!(
        server.post(&sync, &admin, json!({})),
        async {
            while !program.with_extension("started").exists() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            yes(&server, "/api/saga", &admin, body).await
        },
        beside
    );
    assert_eq!(first.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(error(&first).contains("nu a răspuns"), "{}", first.body);
    assert_eq!(taken.status, StatusCode::OK, "{}", taken.body);
    assert_eq!(fs::read(&file).unwrap(), bytes);
    // The turn is free again.
    let looked = server.post(&sync, &admin, json!({ "look": true })).await;
    assert_eq!(looked.body["to_saga_count"], 2, "{}", looked.body);
}
