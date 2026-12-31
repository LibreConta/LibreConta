//! A small SMTP server on 127.0.0.1 for the tests, with a certificate of its own CA that
//! only the test client trusts. No test reaches another computer.
#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use libreconta_core::base64;
use libreconta_core::mail::MailAccount;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{RootCertStore, ServerConfig, ServerConnection, StreamOwned};

use crate::mail_smtp::{Network, provider};

pub(crate) const PASSWORD: &str = "Tainic-9 parolă";

/// The client of the tests: it trusts the test CA alone and connects to this computer only.
pub(crate) fn network() -> Network {
    let mut roots = RootCertStore::empty();
    let ca = CertificateDer::from_pem_slice(include_bytes!("mail_test/ca.pem")).unwrap();
    roots.add(ca).unwrap();
    let mut network = Network::new(roots);
    network.local_only = true;
    network
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) enum StartTls {
    #[default]
    Offered,
    Refused,
    Hidden,
    /// More text comes with the answer, before the encryption.
    Injected,
}

#[derive(Clone)]
pub(crate) struct Behaviour {
    /// TLS from the first byte.
    pub implicit: bool,
    pub starttls: StartTls,
    pub auth: &'static str,
    /// The address that is not accepted.
    pub refused: &'static str,
    /// No greeting at all.
    pub silent: bool,
    /// A greeting that never ends.
    pub endless: bool,
    /// A refused login is written back.
    pub echo: bool,
    /// How many logins are accepted before the password counts as wrong.
    pub logins: u32,
    /// How long each message takes.
    pub slow: Duration,
}

impl Default for Behaviour {
    fn default() -> Self {
        Behaviour {
            implicit: false,
            starttls: StartTls::Offered,
            auth: "PLAIN LOGIN",
            refused: "",
            silent: false,
            endless: false,
            echo: false,
            logins: u32::MAX,
            slow: Duration::ZERO,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Received {
    pub from: String,
    pub to: Vec<String>,
    pub data: String,
    pub encrypted: bool,
}

#[derive(Default)]
struct Seen {
    /// Whether the line came encrypted, and the line.
    lines: Vec<(bool, String)>,
    login: Option<(String, String)>,
    /// Every attempt, accepted or not.
    attempts: u32,
    messages: Vec<Received>,
}

pub(crate) struct StandIn {
    pub port: u16,
    seen: Arc<Mutex<Seen>>,
}

fn config() -> Arc<ServerConfig> {
    let certificate =
        CertificateDer::from_pem_slice(include_bytes!("mail_test/server.pem")).unwrap();
    let key = PrivateKeyDer::from_pem_slice(include_bytes!("mail_test/server-key.pem")).unwrap();
    Arc::new(
        ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate], key)
            .unwrap(),
    )
}

impl StandIn {
    pub fn start(behaviour: Behaviour) -> StandIn {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let shared = seen.clone();
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                let (behaviour, seen) = (behaviour.clone(), shared.clone());
                std::thread::spawn(move || serve(socket.unwrap(), &behaviour, &seen));
            }
        });
        StandIn { port, seen }
    }

    /// The settings that reach this server.
    pub fn account(&self) -> MailAccount {
        MailAccount {
            server: "127.0.0.1".into(),
            address: "firma@exemplu.ro".into(),
            password: PASSWORD.into(),
            port: self.port,
            ssl: true,
        }
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap()
    }

    pub fn messages(&self) -> Vec<Received> {
        self.seen().messages.clone()
    }

    /// The user name and the password of the last login that was accepted or refused.
    pub fn login(&self) -> Option<(String, String)> {
        self.seen().login.clone()
    }

    pub fn attempts(&self) -> u32 {
        self.seen().attempts
    }

    pub fn lines(&self, encrypted: bool) -> Vec<String> {
        let seen = self.seen();
        let lines = seen.lines.iter().filter(|(e, _)| *e == encrypted);
        lines.map(|(_, line)| line.clone()).collect()
    }

    pub fn everything(&self) -> String {
        let seen = self.seen();
        let lines: Vec<&str> = seen.lines.iter().map(|(_, l)| l.as_str()).collect();
        lines.join("\n")
    }
}

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

fn read_line(stream: &mut dyn Stream) -> Option<String> {
    let mut line = Vec::new();
    let mut byte = [0];
    while stream.read(&mut byte).ok()? == 1 {
        line.push(byte[0]);
        if byte[0] == b'\n' {
            return Some(
                String::from_utf8_lossy(&line)
                    .trim_end_matches(['\r', '\n'])
                    .into(),
            );
        }
    }
    None
}

fn say(stream: &mut dyn Stream, text: &str) -> Option<()> {
    stream.write_all(format!("{text}\r\n").as_bytes()).ok()?;
    stream.flush().ok()
}

fn encrypt(socket: TcpStream) -> Box<StreamOwned<ServerConnection, TcpStream>> {
    let connection = ServerConnection::new(config()).unwrap();
    Box::new(StreamOwned::new(connection, socket))
}

fn serve(mut socket: TcpStream, behaviour: &Behaviour, seen: &Mutex<Seen>) {
    if behaviour.silent {
        let _ = socket.read(&mut [0; 1]);
        return;
    }
    if behaviour.endless {
        while say(&mut socket, &format!("220-{}", "x".repeat(200))).is_some() {}
        return;
    }
    if behaviour.implicit {
        let mut stream = encrypt(socket);
        if say(&mut *stream, "220 test").is_some() {
            talk(&mut *stream, true, behaviour, seen);
        }
        return;
    }
    if say(&mut socket, "220 test").is_some() && talk(&mut socket, false, behaviour, seen) {
        talk(&mut *encrypt(socket), true, behaviour, seen);
    }
}

fn decoded(text: &str) -> String {
    String::from_utf8_lossy(&base64::decode(text).unwrap_or_default()).into_owned()
}

/// The commands of one connection. `true` asks for the encryption of STARTTLS.
fn talk(
    stream: &mut dyn Stream,
    encrypted: bool,
    behaviour: &Behaviour,
    seen: &Mutex<Seen>,
) -> bool {
    let mut message = Received {
        encrypted,
        ..Received::default()
    };
    while let Some(line) = read_line(stream) {
        seen.lock().unwrap().lines.push((encrypted, line.clone()));
        let upper = line.to_ascii_uppercase();
        let address = || {
            line.split_once('<')
                .and_then(|(_, rest)| rest.split_once('>'))
                .map(|(a, _)| a.to_owned())
                .unwrap_or_default()
        };
        let answered = if upper.starts_with("EHLO") {
            let starttls = match behaviour.starttls {
                StartTls::Hidden => "",
                _ if encrypted => "",
                _ => "250-STARTTLS\r\n",
            };
            say(
                stream,
                &format!(
                    "250-test\r\n{starttls}250-AUTH {}\r\n250 8BITMIME",
                    behaviour.auth
                ),
            )
        } else if upper == "STARTTLS" {
            match behaviour.starttls {
                StartTls::Refused | StartTls::Hidden => say(stream, "454 4.7.0 nu acum"),
                StartTls::Injected => say(stream, "220 gata\r\n250 AUTH PLAIN"),
                StartTls::Offered => {
                    if say(stream, "220 gata").is_some() {
                        return true;
                    }
                    None
                }
            }
        } else if let Some(secret) = line.strip_prefix("AUTH PLAIN ") {
            let plain = decoded(secret);
            let mut fields = plain.split('\0').skip(1);
            let user = fields.next().unwrap_or_default().to_owned();
            let password = fields.next().unwrap_or_default().to_owned();
            judge(stream, behaviour, seen, (user, password), &line)
        } else if upper == "AUTH LOGIN" {
            let _ = say(stream, "334 VXNlcm5hbWU6");
            let user = read_line(stream).unwrap_or_default();
            let _ = say(stream, "334 UGFzc3dvcmQ6");
            let password = read_line(stream).unwrap_or_default();
            seen.lock().unwrap().lines.push((encrypted, user.clone()));
            seen.lock()
                .unwrap()
                .lines
                .push((encrypted, password.clone()));
            let login = (decoded(&user), decoded(&password));
            judge(stream, behaviour, seen, login, &password)
        } else if upper.starts_with("MAIL FROM:") {
            message.from = address();
            say(stream, "250 2.1.0 bine")
        } else if upper.starts_with("RCPT TO:") {
            if address() == behaviour.refused {
                say(stream, "550 5.1.1 nu exista")
            } else {
                message.to.push(address());
                say(stream, "250 2.1.5 bine")
            }
        } else if upper == "DATA" {
            std::thread::sleep(behaviour.slow);
            let _ = say(stream, "354 scrie");
            while let Some(line) = read_line(stream) {
                if line == "." {
                    break;
                }
                message
                    .data
                    .push_str(line.strip_prefix('.').unwrap_or(&line));
                message.data.push_str("\r\n");
            }
            seen.lock().unwrap().messages.push(message.clone());
            say(stream, "250 2.0.0 primit")
        } else if upper == "QUIT" {
            let _ = say(stream, "221 pa");
            return false;
        } else {
            say(stream, "502 5.5.2 ce")
        };
        if answered.is_none() {
            break;
        }
    }
    false
}

fn judge(
    stream: &mut dyn Stream,
    behaviour: &Behaviour,
    seen: &Mutex<Seen>,
    login: (String, String),
    line: &str,
) -> Option<()> {
    let right = {
        let mut seen = seen.lock().unwrap();
        seen.login = Some(login.clone());
        seen.attempts += 1;
        login.1 == PASSWORD && seen.attempts <= behaviour.logins
    };
    if right {
        say(stream, "235 2.7.0 bine")
    } else if behaviour.echo {
        say(stream, &format!("535 5.7.8 nu: {line} {}", login.1))
    } else {
        say(stream, "535 5.7.8 nu")
    }
}
