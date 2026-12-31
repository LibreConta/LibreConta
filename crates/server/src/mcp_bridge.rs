//! LibreConta for an assistant on the same computer, which starts a program and talks to it line
//! by line (`--mcp`). This one holds nothing: it hands each line to the LibreConta that runs,
//! with the key from the environment. Only messages go to the output; the rest goes to the
//! error stream.

use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

use crate::start::Failed;

const KEY: &str = "LIBRECONTA_KEY";
const PLACE: &str = "LIBRECONTA_URL";
const VERSION: &str = "io.modelcontextprotocol/protocolVersion";

/// Where the program answers: what the environment says, else what the program itself wrote in
/// the folder of the books.
fn place(data: &Path) -> Option<String> {
    let said = std::env::var(PLACE).ok().filter(|p| !p.trim().is_empty());
    said.or_else(|| std::fs::read_to_string(data.join("adresa")).ok())
        .map(|p| p.trim().trim_end_matches('/').to_owned())
}

/// What an assistant reads when nobody answers. For a tool it is an answer that it can show.
fn absent(message: &Value, text: &str) -> Value {
    if message["method"] == "tools/call" {
        let result = json!({ "resultType": "complete", "content": [{ "type": "text", "text": text }], "isError": true });
        return json!({ "jsonrpc": "2.0", "id": message["id"], "result": result });
    }
    json!({ "jsonrpc": "2.0", "id": message["id"], "error": { "code": -32603, "message": text } })
}

/// The headers that repeat the body, for who stands between.
fn headers(message: &Value) -> Vec<(&'static str, String)> {
    let mut all = vec![("accept", "application/json, text/event-stream".to_owned())];
    if let Some(version) = message["params"]["_meta"][VERSION].as_str() {
        all.push(("mcp-protocol-version", version.to_owned()));
        all.push((
            "mcp-method",
            message["method"].as_str().unwrap_or_default().to_owned(),
        ));
        if let Some(name) = message["params"]["name"].as_str() {
            let plain = name.bytes().all(|b| b.is_ascii_graphic());
            all.push((
                "mcp-name",
                if plain {
                    name.to_owned()
                } else {
                    let coded = libreconta_core::base64::encode(name.as_bytes());
                    format!("=?base64?{coded}?=")
                },
            ));
        }
    }
    all
}

fn asked(agent: &ureq::Agent, place: &str, key: &str, message: &Value) -> Option<Value> {
    let mut request = agent
        .post(format!("{place}/mcp"))
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "application/json");
    for (name, value) in headers(message) {
        request = request.header(name, value);
    }
    let answered = request.send(message.to_string()).and_then(|mut a| {
        a.body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_string()
    });
    // Nobody waits for an answer to what is only told.
    if message["id"].is_null() {
        return None;
    }
    let Ok(text) = answered else {
        return Some(absent(
            message,
            "LibreConta nu este pornit. Deschideți programul și încercați din nou. / LibreConta is not running. Open it and try again.",
        ));
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(answer) if answer["jsonrpc"] == "2.0" => Some(answer),
        // A key that is stopped or has ended: the words of the program.
        Ok(answer) if answer["error"].is_string() => Some(absent(
            message,
            answer["error"].as_str().unwrap_or_default(),
        )),
        _ => Some(absent(
            message,
            "LibreConta a răspuns ceva ce nu se poate citi.",
        )),
    }
}

pub(crate) fn run(data: &Path) -> Result<(), Failed> {
    let key = std::env::var(KEY).map_err(|_| {
        format!("lipsește cheia: puneți-o în variabila {KEY}. Rândurile de copiat sunt în program: Administrare, Asistenți AI")
    })?;
    let key: Arc<str> = key.trim().into();
    let place: Arc<str> = place(data)
        .ok_or("LibreConta nu a fost pornit niciodată cu acest dosar")?
        .into();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into();
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let mut work = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(&line) {
            Ok(message) => message,
            Err(_) => json!({ "jsonrpc": "2.0", "id": null, "method": "" }),
        };
        let (agent, place, key, out) = (agent.clone(), place.clone(), key.clone(), out.clone());
        // A long question does not hold the short ones behind it.
        work.push(std::thread::spawn(move || {
            if let Some(answer) = asked(&agent, &place, &key, &message) {
                let mut out = out.lock().unwrap_or_else(PoisonError::into_inner);
                let _ = writeln!(out, "{answer}").and_then(|()| out.flush());
            }
        }));
        work.retain(|w| !w.is_finished());
    }
    for one in work {
        let _ = one.join();
    }
    Ok(())
}
