//! The mail server on the network: TLS from the first byte on port 465, else STARTTLS, the
//! certificate always verified, AUTH PLAIN or LOGIN over TLS only. Every connection has a
//! limit of time, and every answer a limit of size. It is used only for a company whose
//! settings an Admin has saved, or is trying.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libreconta_core::base64;
use libreconta_core::mail::{MailAccount, NotSent, Outgoing, Smtp};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

/// Implicit TLS (RFC 8314).
const SUBMISSIONS: u16 = 465;
const LINE: usize = 2048;
const LINES: usize = 128;

/// The network in the program. In the tests only this computer, with the test certificate.
pub(crate) fn way() -> Arc<dyn Smtp> {
    #[cfg(not(test))]
    return Arc::new(Network::new(public_roots()));
    #[cfg(test)]
    Arc::new(crate::mail_stand_in::network())
}

/// The provider that ureq uses. rustls marks it as without post-quantum algorithms; the
/// other one would bring a second cryptography library into the program.
pub(crate) fn provider() -> Arc<CryptoProvider> {
    #[allow(deprecated)]
    Arc::new(rustls::crypto::ring::default_provider())
}

pub(crate) fn public_roots() -> RootCertStore {
    RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    }
}

pub(crate) struct Network {
    tls: Arc<ClientConfig>,
    /// The port that speaks TLS from the first byte.
    pub(crate) implicit: u16,
    /// Nothing but this computer, as the tests want it.
    pub(crate) local_only: bool,
    /// The longest wait for one read or write.
    pub(crate) step: Duration,
    /// The longest session with one message.
    pub(crate) total: Duration,
}

impl Network {
    pub(crate) fn new(roots: RootCertStore) -> Self {
        let config = ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .expect("ring offers TLS 1.2 and 1.3")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Network {
            tls: Arc::new(config),
            implicit: SUBMISSIONS,
            local_only: false,
            step: Duration::from_secs(20),
            total: Duration::from_secs(90),
        }
    }
}

/// A socket that gives up at the deadline, however slowly the other side drips.
struct Timed {
    socket: TcpStream,
    until: Instant,
    step: Duration,
}

impl Timed {
    fn limit(&self) -> io::Result<Duration> {
        self.until
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .map(|left| left.min(self.step))
            .ok_or_else(|| ErrorKind::TimedOut.into())
    }
}

impl Read for Timed {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.socket.set_read_timeout(Some(self.limit()?))?;
        self.socket.read(buffer)
    }
}

impl Write for Timed {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.socket.set_write_timeout(Some(self.limit()?))?;
        self.socket.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

/// The whole session or the next message would fail the same way.
fn stop(why: impl Into<String>) -> NotSent {
    NotSent {
        why: why.into(),
        stop: true,
    }
}

fn broken(error: io::Error) -> NotSent {
    let tls = error
        .get_ref()
        .and_then(|e| e.downcast_ref::<rustls::Error>());
    stop(match (error.kind(), tls) {
        (_, Some(rustls::Error::InvalidCertificate(_))) => {
            "Certificatul serverului de mail nu este de încredere sau nu este al acestui server"
        }
        (_, Some(_)) => "Conexiunea securizată nu a reușit",
        (ErrorKind::TimedOut | ErrorKind::WouldBlock, _) => "Serverul de mail nu a răspuns la timp",
        _ => "Conexiunea cu serverul de mail s-a întrerupt",
    })
}

struct Reply {
    code: u16,
    lines: Vec<String>,
}

/// The codes of a refusal, never the words of the server: it could write the password back.
fn codes(reply: &Reply) -> String {
    let enhanced = reply
        .lines
        .first()
        .and_then(|line| line.split(' ').next())
        .filter(|word| {
            word.len() <= 9
                && word.split('.').count() == 3
                && word
                    .split('.')
                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        });
    match enhanced {
        Some(enhanced) => format!("cod {} {enhanced}", reply.code),
        None => format!("cod {}", reply.code),
    }
}

struct Session<S> {
    stream: S,
    buffer: Vec<u8>,
}

impl<S: Read + Write> Session<S> {
    fn new(stream: S) -> Self {
        Session {
            stream,
            buffer: Vec::new(),
        }
    }

    fn line(&mut self) -> Result<String, NotSent> {
        loop {
            if let Some(end) = self.buffer.iter().position(|b| *b == b'\n')
                && end <= LINE
            {
                let line: Vec<u8> = self.buffer.drain(..=end).collect();
                return Ok(String::from_utf8_lossy(&line).trim_end().to_owned());
            }
            if self.buffer.len() > LINE {
                return Err(stop("Răspunsul serverului de mail este prea mare"));
            }
            let mut chunk = [0; 512];
            let read = self.stream.read(&mut chunk).map_err(broken)?;
            if read == 0 {
                return Err(stop("Serverul de mail a închis conexiunea"));
            }
            self.buffer.extend_from_slice(&chunk[..read]);
        }
    }

    fn reply(&mut self) -> Result<Reply, NotSent> {
        let mut lines = Vec::new();
        while lines.len() < LINES {
            let line = self.line()?;
            let code = line
                .get(..3)
                .filter(|c| c.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|c| c.parse().ok())
                .ok_or_else(|| stop("Serverul nu răspunde ca un server de mail (SMTP)"))?;
            lines.push(line.get(4..).unwrap_or_default().to_owned());
            if line.as_bytes().get(3) != Some(&b'-') {
                return Ok(Reply { code, lines });
            }
        }
        Err(stop("Răspunsul serverului de mail este prea mare"))
    }

    fn put(&mut self, bytes: &[u8]) -> Result<(), NotSent> {
        self.stream
            .write_all(bytes)
            .and_then(|()| self.stream.flush())
            .map_err(broken)
    }

    /// One command and its answer. `what` and `ends` say what a refusal means.
    fn command(
        &mut self,
        command: &str,
        expected: &[u16],
        what: &str,
        ends: bool,
    ) -> Result<Reply, NotSent> {
        // Addresses are checked before; nothing may make two commands of one.
        if command.contains(['\r', '\n', '\0']) {
            return Err(stop("Comandă de mail nevalidă"));
        }
        self.put(format!("{command}\r\n").as_bytes())?;
        let reply = self.reply()?;
        if expected.contains(&reply.code) {
            return Ok(reply);
        }
        Err(NotSent {
            why: format!("{what} ({})", codes(&reply)),
            // 421: the server closes the connection.
            stop: ends || reply.code == 421,
        })
    }

    fn greeting(&mut self) -> Result<(), NotSent> {
        let reply = self.reply()?;
        if reply.code == 220 {
            Ok(())
        } else {
            Err(stop(format!(
                "Serverul de mail nu primește conexiuni ({})",
                codes(&reply)
            )))
        }
    }

    /// The extensions of the server, in capitals.
    fn hello(&mut self) -> Result<Vec<String>, NotSent> {
        let what = "Serverul de mail a refuzat salutul";
        // An address literal: the name of this computer is nobody's business.
        let reply = self.command("EHLO [127.0.0.1]", &[250], what, true)?;
        Ok(reply
            .lines
            .iter()
            .skip(1)
            .map(|l| l.to_ascii_uppercase())
            .collect())
    }

    fn login(&mut self, extensions: &[String], account: &MailAccount) -> Result<(), NotSent> {
        let methods: Vec<&str> = extensions
            .iter()
            .filter_map(|l| l.strip_prefix("AUTH ").or_else(|| l.strip_prefix("AUTH=")))
            .flat_map(str::split_whitespace)
            .collect();
        let refused = "Serverul a refuzat adresa de mail sau parola";
        let encoded = |text: &str| base64::encode(text.as_bytes());
        if methods.contains(&"PLAIN") {
            let secret = encoded(&format!("\0{}\0{}", account.address, account.password));
            self.command(&format!("AUTH PLAIN {secret}"), &[235], refused, true)?;
        } else if methods.contains(&"LOGIN") {
            self.command("AUTH LOGIN", &[334], refused, true)?;
            self.command(&encoded(&account.address), &[334], refused, true)?;
            self.command(&encoded(&account.password), &[235], refused, true)?;
        } else {
            return Err(stop(
                "Serverul nu oferă autentificare cu parolă (AUTH PLAIN sau LOGIN)",
            ));
        }
        Ok(())
    }

    /// The login and one message, on a connection that has said hello.
    fn deliver(
        &mut self,
        extensions: &[String],
        encrypted: bool,
        account: &MailAccount,
        message: &Outgoing,
    ) -> Result<(), NotSent> {
        if !account.password.is_empty() {
            if !encrypted {
                return Err(stop("Parola nu se trimite pe o conexiune necriptată"));
            }
            self.login(extensions, account)?;
        }
        let sender = "Serverul a refuzat adresa expeditorului";
        self.command(
            &format!("MAIL FROM:<{}>", message.from),
            &[250],
            sender,
            true,
        )?;
        for to in &message.to {
            let refused = format!("Serverul a refuzat destinatarul {to}");
            self.command(&format!("RCPT TO:<{to}>"), &[250, 251], &refused, false)?;
        }
        let refused = "Serverul a refuzat mesajul";
        self.command("DATA", &[354], refused, false)?;
        self.put(&stuffed(&message.data))?;
        let reply = self.reply().map_err(|e| {
            stop(format!(
                "{}. Nu a venit confirmarea: mesajul poate să fi ajuns",
                e.why
            ))
        })?;
        if reply.code != 250 {
            return Err(NotSent {
                why: format!("{refused} ({})", codes(&reply)),
                stop: reply.code == 421,
            });
        }
        // The message is accepted; a broken goodbye changes nothing.
        let _ = self.put(b"QUIT\r\n");
        Ok(())
    }
}

/// The body of `DATA`: a dot at the start of a line is doubled, and a lone dot ends it.
fn stuffed(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 8);
    for line in data.split_inclusive(|b| *b == b'\n') {
        if line.starts_with(b".") {
            out.push(b'.');
        }
        out.extend_from_slice(line);
    }
    if !out.ends_with(b"\r\n") {
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b".\r\n");
    out
}

impl Network {
    fn connect(&self, account: &MailAccount) -> Result<Timed, NotSent> {
        let addresses: Vec<SocketAddr> = (account.server.as_str(), account.port)
            .to_socket_addrs()
            .map_err(|_| stop("Serverul de mail nu a fost găsit"))?
            .collect();
        // Without encryption only a relay of this computer, whatever the name resolves to.
        if (self.local_only || !account.ssl) && !addresses.iter().all(|a| a.ip().is_loopback()) {
            return Err(stop(
                "Fără SSL se folosește numai un server de pe acest calculator",
            ));
        }
        let until = Instant::now() + self.total;
        let wait = self.step.min(Duration::from_secs(10));
        addresses
            .iter()
            .take(4)
            .find_map(|a| TcpStream::connect_timeout(a, wait).ok())
            .map(|socket| Timed {
                socket,
                until,
                step: self.step,
            })
            .ok_or_else(|| stop("Nu s-a putut face conexiunea cu serverul de mail"))
    }

    /// The TLS handshake, which verifies the certificate against the name of the server.
    fn encrypt(
        &self,
        socket: Timed,
        server: &str,
    ) -> Result<StreamOwned<ClientConnection, Timed>, NotSent> {
        let name = ServerName::try_from(server.to_owned())
            .map_err(|_| stop("Numele serverului de mail nu este valid"))?;
        let connection = ClientConnection::new(self.tls.clone(), name)
            .map_err(|_| stop("Conexiunea securizată nu a reușit"))?;
        let mut stream = StreamOwned::new(connection, socket);
        while stream.conn.is_handshaking() {
            stream.conn.complete_io(&mut stream.sock).map_err(broken)?;
        }
        Ok(stream)
    }
}

impl Smtp for Network {
    fn send(&self, account: &MailAccount, message: &Outgoing) -> Result<(), NotSent> {
        let socket = self.connect(account)?;
        if account.ssl && account.port == self.implicit {
            let mut session = Session::new(self.encrypt(socket, &account.server)?);
            session.greeting()?;
            let extensions = session.hello()?;
            return session.deliver(&extensions, true, account, message);
        }
        let mut session = Session::new(socket);
        session.greeting()?;
        let extensions = session.hello()?;
        if !account.ssl {
            return session.deliver(&extensions, false, account, message);
        }
        let refused = "Serverul de mail nu oferă STARTTLS; parola și mesajul nu au fost trimise";
        if !extensions.iter().any(|e| e == "STARTTLS") {
            return Err(stop(refused));
        }
        session.command("STARTTLS", &[220], refused, true)?;
        // Anything that came with the answer came unencrypted and would be read as if it
        // had not.
        if !session.buffer.is_empty() {
            return Err(stop(
                "Serverul de mail a trimis date neașteptate după STARTTLS",
            ));
        }
        let mut session = Session::new(self.encrypt(session.stream, &account.server)?);
        let extensions = session.hello()?;
        session.deliver(&extensions, true, account, message)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::mail_stand_in::{Behaviour, PASSWORD, StandIn, StartTls, network};
    use libreconta_core::mail::{Letter, MailFile};

    fn message() -> Outgoing {
        let letter = Letter {
            to: vec!["client@exemplu.ro".into()],
            subject: "Situație".into(),
            text: "Bună ziua".into(),
            files: vec![MailFile::page("sold", "Sold", "<p>Țară</p>")],
        };
        let sender = MailAccount {
            address: "firma@exemplu.ro".into(),
            ..MailAccount::default()
        };
        letter.outgoing(&sender, "Firmă SRL").unwrap()
    }

    #[test]
    fn starttls_then_login_then_the_message() {
        for auth in ["PLAIN LOGIN", "LOGIN XOAUTH2"] {
            let server = StandIn::start(Behaviour {
                auth,
                ..Behaviour::default()
            });
            network()
                .send(&server.account(), &message())
                .unwrap_or_else(|e| panic!("{auth}: {}", e.why));
            let received = server.messages();
            assert_eq!(received.len(), 1);
            assert!(received[0].encrypted);
            assert_eq!(received[0].from, "firma@exemplu.ro");
            assert_eq!(received[0].to, ["client@exemplu.ro"]);
            let data = &received[0].data;
            assert!(
                data.starts_with("Date: ") && data.ends_with("--\r\n"),
                "{data}"
            );
            assert_eq!(
                server.login(),
                Some(("firma@exemplu.ro".into(), PASSWORD.into()))
            );
            // Nothing of the login crossed before the encryption.
            let open: Vec<String> = server.lines(false);
            assert_eq!(open, ["EHLO [127.0.0.1]", "STARTTLS"]);
        }
    }

    #[test]
    fn tls_from_the_first_byte_on_the_port_for_it() {
        let server = StandIn::start(Behaviour {
            implicit: true,
            ..Behaviour::default()
        });
        let account = server.account();
        let way = Network {
            implicit: account.port,
            ..network()
        };
        way.send(&account, &message()).unwrap();
        assert!(server.lines(false).is_empty());
        assert!(server.messages()[0].encrypted);
    }

    /// The server takes no STARTTLS: no password leaves this program.
    #[test]
    fn without_starttls_no_password_is_sent() {
        for starttls in [StartTls::Refused, StartTls::Hidden, StartTls::Injected] {
            let server = StandIn::start(Behaviour {
                starttls,
                ..Behaviour::default()
            });
            let error = network().send(&server.account(), &message()).unwrap_err();
            assert!(error.stop, "{starttls:?}");
            assert!(error.why.contains("STARTTLS"), "{}", error.why);
            assert!(server.messages().is_empty());
            assert_eq!(server.login(), None);
            let all = server.everything();
            assert!(
                !all.contains("AUTH") && !all.contains(&base64::encode(PASSWORD.as_bytes())),
                "{all}"
            );
        }
    }

    #[test]
    fn the_certificate_must_be_trusted_and_the_name_right() {
        for implicit in [false, true] {
            let server = StandIn::start(Behaviour {
                implicit,
                ..Behaviour::default()
            });
            let account = server.account();
            // The public roots do not know the test certificate.
            let strict = Network {
                implicit: if implicit { account.port } else { SUBMISSIONS },
                local_only: true,
                ..Network::new(public_roots())
            };
            let error = strict.send(&account, &message()).unwrap_err();
            assert!(error.why.contains("Certificatul"), "{}", error.why);
            assert_eq!(server.login(), None);
            assert!(server.messages().is_empty());
        }
    }

    #[test]
    fn a_password_never_goes_in_the_open() {
        let server = StandIn::start(Behaviour::default());
        let account = MailAccount {
            ssl: false,
            ..server.account()
        };
        assert!(network().send(&account, &message()).is_err());
        assert!(!server.everything().contains("AUTH"));
        // A relay of this computer without a password needs no encryption.
        let relay = MailAccount {
            password: String::new(),
            ..account
        };
        network().send(&relay, &message()).unwrap();
        assert!(!server.messages()[0].encrypted);
    }

    #[test]
    fn a_refusal_gives_codes_and_never_the_words_of_the_server() {
        let server = StandIn::start(Behaviour {
            echo: true,
            ..Behaviour::default()
        });
        let account = MailAccount {
            password: "alta-parola-gresita".into(),
            ..server.account()
        };
        let error = network().send(&account, &message()).unwrap_err();
        assert!(error.stop);
        assert!(error.why.ends_with("(cod 535 5.7.8)"), "{}", error.why);
        let secret = base64::encode(b"\0firma@exemplu.ro\0alta-parola-gresita");
        assert!(!error.why.contains("parola-gresita") && !error.why.contains(&secret));

        let server = StandIn::start(Behaviour {
            refused: "client@exemplu.ro",
            ..Behaviour::default()
        });
        let error = network().send(&server.account(), &message()).unwrap_err();
        assert!(!error.stop, "one bad address must not stop the others");
        assert!(
            error.why.contains("client@exemplu.ro (cod 550 5.1.1)"),
            "{}",
            error.why
        );
    }

    #[test]
    fn a_silent_or_endless_server_is_given_up() {
        for (silent, endless) in [(true, false), (false, true)] {
            let server = StandIn::start(Behaviour {
                silent,
                endless,
                ..Behaviour::default()
            });
            let way = Network {
                step: Duration::from_millis(300),
                total: Duration::from_secs(2),
                ..network()
            };
            let started = Instant::now();
            let error = way.send(&server.account(), &message()).unwrap_err();
            assert!(started.elapsed() < Duration::from_secs(5));
            let expected = if silent { "la timp" } else { "prea mare" };
            assert!(error.why.contains(expected), "{}", error.why);
        }
    }

    #[test]
    fn only_this_computer_without_encryption() {
        let account = MailAccount {
            server: "192.0.2.1".into(),
            address: "firma@exemplu.ro".into(),
            port: 25,
            ssl: false,
            ..MailAccount::default()
        };
        // 192.0.2.1 is reserved for documentation: nothing is contacted.
        let error = Network::new(public_roots())
            .send(&account, &message())
            .unwrap_err();
        assert!(error.why.contains("acest calculator"), "{}", error.why);
    }

    #[test]
    fn the_largest_attachment_arrives_whole() {
        let content: Vec<u8> = (0..4_000_000u32).map(|n| n.to_le_bytes()[0]).collect();
        let letter = Letter {
            to: vec!["client@exemplu.ro".into()],
            subject: "Mare".into(),
            text: String::new(),
            files: vec![MailFile::new("tabel.xlsx", content.clone()).unwrap()],
        };
        let server = StandIn::start(Behaviour::default());
        let message = letter.outgoing(&server.account(), "Firma").unwrap();
        network().send(&server.account(), &message).unwrap();
        let data = &server.messages()[0].data;
        let block = data.split("\r\n\r\n").last().unwrap();
        let block = block.split("\r\n--").next().unwrap();
        assert_eq!(base64::decode(block), Some(content));
    }

    #[test]
    fn dots_are_doubled_and_the_end_is_marked() {
        assert_eq!(stuffed(b".a\r\n..\r\nb"), b"..a\r\n...\r\nb\r\n.\r\n");
    }
}
