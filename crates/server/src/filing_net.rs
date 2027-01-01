//! The way to the pages of ANAF for declarations. The certificate is shown by the `curl` that
//! Windows brings, because only a program of the system can use a key that never leaves its
//! token; it is started for this one step. Everything after it goes over the requests of the
//! program, with the cookies of that visit, which are kept only in memory.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use libreconta_core::filing::anaf::{Cookies, Door, Inside, Page, Visit, Visitor};
use libreconta_core::{Error, Result};

use crate::anaf_tool::quiet;

/// How long a person may take for the PIN, or for a yes on the phone.
const PATIENCE: u32 = 240;
/// The page for sending ends a visit after ten minutes without a request.
const VISIT: Duration = Duration::from_secs(9 * 60);

/// Shows a certificate at a door.
pub(crate) trait Key: Send + Sync {
    fn enter(&self, door: Door, certificate: &str) -> Result<Cookies>;
}

pub(crate) fn way() -> (Box<dyn Visitor>, Box<dyn Key>) {
    #[cfg(not(test))]
    return (Box::new(Network::new()), Box::new(Curl(program())));
    #[cfg(test)]
    (Box::new(Offline), Box::new(Offline))
}

#[cfg(test)]
struct Offline;

#[cfg(test)]
impl Visitor for Offline {
    fn visit(&self, _: Visit) -> Result<Page> {
        Err(Error::Unanswered("testele nu folosesc rețeaua".to_owned()))
    }
}

#[cfg(test)]
impl Key for Offline {
    fn enter(&self, _: Door, _: &str) -> Result<Cookies> {
        Err(Error::Unanswered("testele nu folosesc rețeaua".to_owned()))
    }
}

/// Trials take a stand-in with an authority of its own; the program that is given out does not.
pub(crate) fn trial() -> Option<PathBuf> {
    let folder = std::env::var_os("LIBRECONTA_ANAF_PROBA").filter(|_| cfg!(debug_assertions));
    folder.map(PathBuf::from)
}

/// Does this system give the certificates of its user to programs?
pub(crate) fn knows_certificates() -> bool {
    cfg!(windows) || trial().is_some()
}

#[cfg_attr(test, allow(dead_code))]
struct Network(ureq::Agent);

#[cfg_attr(test, allow(dead_code))]
impl Network {
    fn new() -> Self {
        use ureq::tls::{Certificate, RootCerts, TlsConfig};
        let mut tls = TlsConfig::builder();
        let own = trial().and_then(|folder| std::fs::read(folder.join("ca.crt")).ok());
        if let Some(own) = own.and_then(|pem| Certificate::from_pem(&pem).ok()) {
            tls = tls.root_certs(RootCerts::from(vec![own]));
        }
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            // What is sent goes to ANAF itself, never through a proxy of the environment.
            .proxy(None)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(20)))
            // A large SAF-T file takes its time.
            .timeout_global(Some(Duration::from_secs(600)))
            .user_agent("LibreConta")
            .tls_config(tls.build())
            .build();
        Network(config.new_agent())
    }
}

/// Without the request, so that no cookie can show.
#[cfg_attr(test, allow(dead_code))]
fn failed(error: &ureq::Error) -> Error {
    let why = match error {
        ureq::Error::Timeout(_) => "timp depășit",
        ureq::Error::HostNotFound => "serverul nu a fost găsit",
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "conexiunea securizată nu a reușit",
        ureq::Error::BodyExceedsLimit(_) => "răspunsul este prea mare",
        _ => "conexiunea nu a reușit",
    };
    Error::Unanswered(why.to_owned())
}

impl Visitor for Network {
    fn visit(&self, visit: Visit) -> Result<Page> {
        let cookies = |name: &'static str| (name, visit.cookies.clone());
        let headers = [cookies("Cookie")];
        let headers = headers.iter().filter(|(_, value)| !value.is_empty());
        let sent = match &visit.sent {
            None => {
                let request = self.0.get(&visit.url);
                headers.fold(request, |r, (k, v)| r.header(*k, v)).call()
            }
            Some((kind, body)) => {
                let request = self.0.post(&visit.url).header("Content-Type", kind);
                headers
                    .fold(request, |r, (k, v)| r.header(*k, v))
                    .send(&body[..])
            }
        };
        let mut response = sent.map_err(|e| failed(&e))?;
        let text = |value: &ureq::http::HeaderValue| value.to_str().unwrap_or_default().to_owned();
        let headers = response.headers();
        let location = headers.get("location").map(text).unwrap_or_default();
        let cookies = headers.get_all("set-cookie").iter().map(text).collect();
        let status = response.status().as_u16();
        let limit = u64::try_from(visit.limit).unwrap_or(u64::MAX - 1) + 1;
        let body = response.body_mut().with_config().limit(limit).read_to_vec();
        Ok(Page {
            status,
            location,
            cookies,
            body: body.map_err(|e| failed(&e))?,
        })
    }
}

/// The `curl` of the system: only that one knows the certificates of Windows.
struct Curl(PathBuf);

/// The cookies while `curl` goes from page to page: a file that only this user can read and
/// that goes away with it.
struct Jar(PathBuf);

impl Jar {
    fn new() -> Result<Jar> {
        let mut any = [0; 12];
        getrandom::fill(&mut any).map_err(|_| Error::Refused("Sistemul nu dă numere aleatoare"))?;
        let any: String = any.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("libreconta-{any}"));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&path)?;
        Ok(Jar(path))
    }

    /// `host FALSE / TRUE 0 name value`, where a cookie that scripts cannot read has a mark
    /// before the host.
    fn cookies(&self) -> Result<Cookies> {
        let mut cookies = Cookies::default();
        for line in std::fs::read_to_string(&self.0)?.lines() {
            let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
            if line.starts_with('#') {
                continue;
            }
            if let [_, _, _, _, _, name, value] = line.split('\t').collect::<Vec<_>>()[..] {
                cookies.take(&format!("{name}={value}"));
            }
        }
        Ok(cookies)
    }
}

impl Drop for Jar {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg_attr(test, allow(dead_code))]
fn program() -> PathBuf {
    match std::env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        Some(root) => PathBuf::from(root).join("System32").join("curl.exe"),
        None => PathBuf::from("/usr/bin/curl"),
    }
}

/// What a step of `curl` has for its certificate.
fn shown(certificate: &str) -> Vec<String> {
    match trial().filter(|_| !cfg!(windows)) {
        Some(folder) => {
            let file = |ending: &str| {
                let path = folder.join(format!("{certificate}.{ending}"));
                path.to_string_lossy().into_owned()
            };
            vec!["--cert".into(), file("crt"), "--key".into(), file("key")]
        }
        None => vec!["--cert".into(), format!("CurrentUser\\MY\\{certificate}")],
    }
}

struct Step {
    body: String,
    code: Option<i32>,
    problem: String,
}

fn step(program: &Path, jar: &Jar, patience: u32, more: &[String]) -> Result<Step> {
    let mut curl = Command::new(program);
    // First of all: no settings of the user.
    curl.arg("--disable")
        .args(["--silent", "--show-error", "--proto", "=https"])
        .args(["--noproxy", "*", "--user-agent", "LibreConta"])
        .args(["--max-filesize", "4194304"])
        .arg("--max-time")
        .arg(patience.to_string())
        .arg("--cookie-jar")
        .arg(&jar.0)
        .arg("--cookie")
        .arg(&jar.0)
        .env("CURL_SSL_BACKEND", "schannel");
    if let Some(folder) = trial() {
        curl.arg("--cacert").arg(folder.join("ca.crt"));
    }
    curl.args(more);
    quiet(&mut curl)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let said = curl.output().map_err(|_| {
        Error::Refused(
            "Programul curl al Windows lipsește. Actualizați Windows sau depuneți din pagina ANAF",
        )
    })?;
    Ok(Step {
        body: String::from_utf8_lossy(&said.stdout).into_owned(),
        code: said.status.code(),
        problem: String::from_utf8_lossy(&said.stderr).into_owned(),
    })
}

/// Why nobody came in, in words that help.
fn refusal(last: &Step) -> Error {
    let has = |sign: &str| last.problem.contains(sign);
    let why = if last.body.contains("nu a fost prezentat") || last.body.contains("hangup") {
        "ANAF nu a primit certificatul. Verificați că tokenul este introdus și că certificatul este \
         înregistrat în SPV, apoi reluați"
    } else if last.code == Some(28) {
        "PIN-ul nu a fost confirmat la timp. Reluați"
    } else if has("SEC_E_CONTEXT_EXPIRED") {
        "Versiunea de curl din Windows are o greșeală cunoscută (8.13 până la 8.15). Actualizați \
         Windows sau depuneți din pagina ANAF"
    } else if last.code == Some(58) || has("UNKNOWN_CREDENTIALS") || has("cert store") {
        "Windows nu poate folosi certificatul. Introduceți tokenul, verificați driverul lui, apoi \
         reluați"
    } else {
        return Error::Unanswered("intrarea cu certificatul nu a reușit".to_owned());
    };
    Error::Refused(why)
}

impl Key for Curl {
    fn enter(&self, door: Door, certificate: &str) -> Result<Cookies> {
        if certificate.is_empty() || !certificate.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(Error::Refused("Alegeți certificatul"));
        }
        let jar = Jar::new()?;
        let to = |path: &str| format!("{}{path}", door.host());
        let follow = "--location".to_owned();
        let certificate = shown(certificate);
        let mut last_page = to(door.inside());
        if door.has_button() {
            // The page with the button, then the button. Its answer is not followed: `curl` would
            // send the form again.
            let form = ["--data", "vhost=standard"].map(str::to_owned);
            for more in [
                vec![follow.clone(), last_page.clone()],
                [&form[..], &[to("/my.policy")]].concat(),
            ] {
                let done = step(&self.0, &jar, 60, &more)?;
                if done.code != Some(0) {
                    return Err(refusal(&done));
                }
            }
            last_page = to("/my.policy");
        }
        let more = [&[follow], &certificate[..], &[last_page]].concat();
        let last = step(&self.0, &jar, PATIENCE, &more)?;
        // The page tells, not `curl`: ANAF ends the connection without a goodbye, which looks
        // like an error.
        if door.came_in(&last.body) {
            jar.cookies()
        } else {
            Err(refusal(&last))
        }
    }
}

type Who = (String, String, Door);

/// The visits that last, for each user and certificate.
pub(crate) struct Visits {
    visitor: Box<dyn Visitor>,
    key: Box<dyn Key>,
    open: Mutex<HashMap<Who, (Cookies, Instant)>>,
    /// One at a time: two windows for a PIN would be a riddle.
    turn: Mutex<()>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Visits {
    pub(crate) fn new((visitor, key): (Box<dyn Visitor>, Box<dyn Key>)) -> Visits {
        Visits {
            visitor,
            key,
            open: Mutex::default(),
            turn: Mutex::default(),
        }
    }

    pub(crate) fn visitor(&self) -> &dyn Visitor {
        &*self.visitor
    }

    /// Works behind a door, and shows the certificate only when the last visit is over. `work`
    /// says nothing when ANAF asks for the certificate again; it is then tried once more.
    pub(crate) fn inside<T>(
        &self,
        user: &str,
        certificate: &str,
        door: Door,
        mut work: impl FnMut(&mut Inside<'_>) -> Result<Option<T>>,
    ) -> Result<T> {
        let _one = lock(&self.turn);
        let who = (user.to_owned(), certificate.to_owned(), door);
        let kept = lock(&self.open).remove(&who);
        let kept = kept.filter(|(_, at)| at.elapsed() < VISIT);
        let mut inside = Inside {
            visitor: self.visitor(),
            door,
            cookies: kept.map(|(cookies, _)| cookies).unwrap_or_default(),
        };
        let mut done = None;
        if inside.lasts().map_err(Error::halting)? {
            done = work(&mut inside)?;
        }
        if done.is_none() {
            inside.cookies = self.key.enter(door, certificate).map_err(Error::halting)?;
            done = work(&mut inside)?;
        }
        let done = done.ok_or(Error::Halts(
            "ANAF cere din nou certificatul. Reluați peste câteva minute".into(),
        ))?;
        lock(&self.open).insert(who, (inside.cookies, Instant::now()));
        Ok(done)
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// Writes down how it was called, puts a cookie into the jar, and says the page of its step.
    const SCRIPT: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/calls"
while [ $# -gt 1 ]; do [ "$1" = "--cookie-jar" ] && jar="$2"; shift; done
n=$(wc -l < "$here/calls")
grep -q MRHSession "$jar" && echo "$n" >> "$here/came-with-cookies"
printf '# Netscape HTTP Cookie File\n#HttpOnly_decl.anaf.mfinante.gov.ro\tFALSE\t/\tTRUE\t0\tMRHSession\tpas%s\n' "$n" > "$jar"
cat "$here/page-$n" 2>/dev/null
exit "$(cat "$here/code-$n" 2>/dev/null || echo 0)"
"#;

    fn curl(pages: &[(&str, &str)]) -> (tempfile::TempDir, Curl) {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("curl");
        std::fs::write(&program, SCRIPT).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        for (name, text) in pages {
            std::fs::write(folder.path().join(name), text).unwrap();
        }
        (folder, Curl(program))
    }

    #[test]
    fn the_certificate_is_shown_in_the_last_step_and_no_secret_stands_in_a_command() {
        // The end without a goodbye looks like an error, and is none.
        let form = "<form action=\"/WAS6DUS/displayFile.do\">";
        let (folder, curl) = curl(&[("page-3", form), ("code-3", "56")]);
        let cookies = curl.enter(Door::Sending, "A1B2").unwrap();
        assert_eq!(cookies.0["MRHSession"], "pas3");
        let calls = std::fs::read_to_string(folder.path().join("calls")).unwrap();
        let calls: Vec<&str> = calls.lines().collect();
        assert_eq!(calls.len(), 3);
        assert!(
            calls
                .iter()
                .all(|c| c.starts_with("--disable ") && c.contains("--proto =https"))
        );
        assert!(
            !calls.join(" ").contains("pas"),
            "cookies do not stand in a command"
        );
        let host = "https://decl.anaf.mfinante.gov.ro";
        assert!(calls[0].ends_with(&format!("--location {host}/WAS6DUS/")));
        assert!(calls[1].ends_with(&format!("--data vhost=standard {host}/my.policy")));
        assert!(!calls[1].contains("--location") && !calls[1].contains("--cert"));
        let shown = format!("--location --cert CurrentUser\\MY\\A1B2 {host}/my.policy");
        assert!(calls[2].ends_with(&shown), "{}", calls[2]);
        let with = std::fs::read_to_string(folder.path().join("came-with-cookies")).unwrap();
        assert_eq!(with.lines().collect::<Vec<_>>(), ["2", "3"]);
        let jar = calls[0].split("--cookie-jar ").nth(1).unwrap();
        assert!(
            !Path::new(jar.split(' ').next().unwrap()).exists(),
            "the jar goes away"
        );
    }

    #[test]
    fn who_does_not_come_in_hears_why() {
        let why = |pages: &[(&str, &str)], door| {
            let (folder, curl) = curl(pages);
            let error = curl.enter(door, "A1").unwrap_err().to_string();
            let calls = std::fs::read_to_string(folder.path().join("calls")).unwrap();
            (error, calls.lines().count())
        };
        // Nobody is asked for a PIN when ANAF does not answer.
        assert_eq!(why(&[("code-1", "7")], Door::Sending).1, 1);
        let page = "<body>Certificatul nu a fost prezentat</body>";
        let (error, calls) = why(&[("page-1", page)], Door::Mailbox);
        assert!(
            error.contains("nu a primit certificatul") && calls == 1,
            "{error}"
        );
        let (error, _) = why(&[("code-1", "28")], Door::Mailbox);
        assert!(error.contains("PIN-ul"), "{error}");
        let (_folder, curl) = curl(&[]);
        for wrong in ["", "A1 --output x", "..\\x"] {
            assert!(curl.enter(Door::Mailbox, wrong).is_err());
        }
    }
}
