//! How the program is reached: from this computer, from the network of the firm, or by a name
//! with a certificate. The settings are a file in the folder of the data, and a change counts
//! at once: the doors are opened and closed while the program works.

pub(crate) mod acme;
pub(crate) mod certificate;
pub(crate) mod doors;
mod keeper;
mod reach;

use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use libreconta_core::{Error, Result, secret_file};
use serde::{Deserialize, Serialize};

pub(crate) use keeper::keep;
pub(crate) use reach::look;

/// The page of this server to which ANAF sends a user back.
pub(crate) const ANAF_RETURN: &str = "/anaf/callback";
/// The same page when the program has no name of its own. It is registered at ANAF as it stands.
const ANAF_HERE: &str = "https://localhost:9002/callback";

/// Who carries the encryption.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Https {
    #[default]
    None,
    /// A free certificate, which the program asks for and renews.
    LetsEncrypt,
    /// The files of a certificate that the firm has.
    Own,
    /// A program in front of this one, on this computer or on another.
    Proxy,
}

/// The cards of the network on which the program answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Bind {
    /// None of them: only this computer.
    #[default]
    Own,
    All,
    #[serde(untagged)]
    One(Ipv4Addr),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) bind: Bind,
    /// The port of the network without encryption. 0: the one of this computer.
    pub(crate) port: u16,
    /// By what names the program is called, the main one first.
    pub(crate) names: Vec<String>,
    pub(crate) https: Https,
    pub(crate) https_port: u16,
    /// Where Let's Encrypt looks for its answer, and where `http://` is sent on to `https://`.
    pub(crate) http_port: u16,
    pub(crate) email: String,
    /// The terms of Let's Encrypt were accepted.
    pub(crate) agreed: bool,
    pub(crate) chain: String,
    pub(crate) key: String,
    pub(crate) proxy_port: u16,
    /// From where the proxy asks. Nobody else is heard on its port.
    pub(crate) proxies: Vec<IpAddr>,
    /// The messages to other programs may also go to this computer and its network. An address
    /// there can be a printer, a router or a service that trusts whoever is near.
    pub(crate) messages_inside: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            bind: Bind::Own,
            port: 0,
            names: Vec::new(),
            https: Https::None,
            https_port: 443,
            http_port: 80,
            email: String::new(),
            agreed: false,
            chain: String::new(),
            key: String::new(),
            proxy_port: 7341,
            proxies: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
            messages_inside: false,
        }
    }
}

fn invalid(text: impl Into<String>) -> Error {
    Error::Invalid(text.into())
}

fn is_name(name: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && p.len() <= 63
            && !p.starts_with('-')
            && !p.ends_with('-')
            && p.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    name.len() <= 253 && name.split('.').all(part)
}

/// Would a public authority give a certificate for it?
fn is_public_name(name: &str) -> bool {
    let last = name.rsplit('.').next().unwrap_or_default();
    name.contains('.')
        && !last.chars().all(|c| c.is_ascii_digit())
        && !matches!(
            last,
            "local"
                | "lan"
                | "localhost"
                | "home"
                | "internal"
                | "intranet"
                | "corp"
                | "test"
                | "example"
                | "invalid"
        )
}

impl Settings {
    /// As they are kept, or what is wrong with them, in the words of the page.
    pub(crate) fn checked(mut self) -> Result<Settings> {
        let mut names: Vec<String> = Vec::new();
        for typed in &self.names {
            let typed = typed.trim().to_lowercase();
            // Who copies the name from a browser brings the rest of the address too.
            let name = typed
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .split('/')
                .next()
                .unwrap_or_default()
                .trim_end_matches('.');
            let name = name.rsplit_once(':').map_or(name, |(name, _)| name);
            if name.is_empty() || names.iter().any(|n| n == name) {
                continue;
            }
            if !is_name(name) {
                return Err(invalid(format!(
                    "„{name}” nu este un nume bun. Exemplu: conta.firma.ro, fără diacritice și fără spații"
                )));
            }
            names.push(name.to_owned());
        }
        self.names = names;
        if self.names.len() > 20 {
            return Err(invalid("Sunt cel mult 20 de nume"));
        }
        self.email = self.email.trim().to_owned();
        self.chain = self.chain.trim().to_owned();
        self.key = self.key.trim().to_owned();
        if self.https != Https::None {
            if self.names.is_empty() {
                return Err(invalid(
                    "Pentru HTTPS scrieți numele cu care se deschide programul, de exemplu conta.firma.ro",
                ));
            }
            if self.bind == Bind::Own && self.https != Https::Proxy {
                return Err(invalid(
                    "Cu HTTPS programul răspunde și altor calculatoare: alegeți „toată rețeaua” sau o adresă",
                ));
            }
        }
        let ports = match self.https {
            Https::None => vec![],
            Https::LetsEncrypt | Https::Own => vec![self.https_port, self.http_port],
            Https::Proxy => vec![self.proxy_port],
        };
        if ports.contains(&0) || ports.len() == 2 && ports[0] == ports[1] {
            return Err(invalid("Porturile sunt numere diferite, între 1 și 65535"));
        }
        match self.https {
            Https::LetsEncrypt => {
                if let Some(name) = self.names.iter().find(|n| !is_public_name(n)) {
                    return Err(invalid(format!(
                        "Let's Encrypt dă certificate numai pentru nume publice, iar „{name}” nu este unul. Folosiți un nume din domeniul firmei, un certificat propriu sau un proxy"
                    )));
                }
                if !self.agreed {
                    return Err(invalid(
                        "Certificatul gratuit se cere după ce acceptați termenii Let's Encrypt",
                    ));
                }
                if !self.email.is_empty()
                    && (!self.email.contains('@') || self.email.contains(char::is_whitespace))
                {
                    return Err(invalid("Adresa de e-mail nu este corectă"));
                }
            }
            Https::Own if self.chain.is_empty() || self.key.is_empty() => {
                return Err(invalid(
                    "Alegeți fișierul certificatului și fișierul cheii lui",
                ));
            }
            Https::Proxy if self.proxies.is_empty() => {
                return Err(invalid(
                    "Scrieți adresa calculatorului pe care este proxy-ul",
                ));
            }
            _ => {}
        }
        Ok(self)
    }
}

/// A door that could not be opened, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Closed {
    pub(crate) port: u16,
    pub(crate) text: String,
}

/// What the page says about the certificate.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Status {
    /// It is being asked for right now.
    pub(crate) working: bool,
    pub(crate) good: bool,
    /// The last day of the certificate that is in use.
    pub(crate) until: Option<String>,
    pub(crate) problem: Option<String>,
    pub(crate) closed: Vec<Closed>,
}

pub(crate) struct State {
    file: PathBuf,
    /// Before there were settings, this file alone meant "the whole network".
    old: PathBuf,
    folder: PathBuf,
    /// The port of this computer, which the window and the icon use as long as the program runs.
    port: u16,
    settings: RwLock<Settings>,
    status: Mutex<Status>,
    pub(crate) certificates: Arc<certificate::Certificates>,
    pub(crate) answers: acme::Answers,
    doors: OnceLock<doors::Opener>,
    /// Wakes who keeps the certificate: nothing, a look, or a request that does not wait.
    wake: (Mutex<Option<bool>>, std::sync::Condvar),
}

#[derive(Clone)]
pub(crate) struct Network(Arc<State>);

impl std::ops::Deref for Network {
    type Target = State;
    fn deref(&self) -> &State {
        &self.0
    }
}

impl Network {
    pub(crate) fn open(data: &Path, port: u16) -> Result<Network> {
        let (file, old) = (data.join("retea.json"), data.join("retea"));
        let mut settings: Settings = secret_file::read(&file)?;
        if !file.is_file() && old.is_file() {
            settings.bind = Bind::All;
        }
        Ok(Network(Arc::new(State {
            file,
            old,
            folder: data.join("certificat"),
            port,
            settings: RwLock::new(settings),
            status: Mutex::default(),
            certificates: Arc::default(),
            answers: acme::Answers::default(),
            doors: OnceLock::new(),
            wake: Default::default(),
        })))
    }

    pub(crate) fn settings(&self) -> Settings {
        self.settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn report(&self, change: impl FnOnce(&mut Status)) {
        change(&mut self.status.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// Where the program keeps the certificate that it was given.
    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    /// Makes that folder, for the account of the program alone.
    fn private_folder(&self) -> Result<()> {
        fs::create_dir_all(&self.folder)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.folder, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    /// The doors that go with these settings, the one of this computer first.
    fn plan(&self, settings: &Settings) -> Vec<(SocketAddr, Door)> {
        let here = Ipv4Addr::LOCALHOST;
        let place = match settings.bind {
            Bind::Own => here,
            Bind::All => Ipv4Addr::UNSPECIFIED,
            Bind::One(address) => address,
        };
        let own = (SocketAddr::from((here, self.port)), Door::Own);
        let mut plan = Vec::new();
        match settings.https {
            Https::None => {
                let port = if settings.port == 0 {
                    self.port
                } else {
                    settings.port
                };
                // One door serves both when they would stand on the same port.
                if settings.bind != Bind::All || port != self.port {
                    plan.push(own);
                }
                if settings.bind != Bind::Own {
                    plan.push((SocketAddr::from((place, port)), Door::Office));
                }
            }
            Https::LetsEncrypt | Https::Own => {
                plan.push(own);
                plan.push((SocketAddr::from((place, settings.https_port)), Door::Secure));
                plan.push((SocketAddr::from((place, settings.http_port)), Door::Forward));
            }
            Https::Proxy => {
                plan.push(own);
                let near = settings.proxies.iter().all(IpAddr::is_loopback);
                let place = if near { here } else { place };
                let place = if place.is_loopback() && !near {
                    Ipv4Addr::UNSPECIFIED
                } else {
                    place
                };
                plan.push((SocketAddr::from((place, settings.proxy_port)), Door::Proxy));
            }
        }
        plan
    }

    /// By which door a connection to this address of the computer would come today. Nothing when
    /// the one by which it `came` was closed since. The two doors without encryption can take
    /// each other's place, so who sits at this computer notices no change.
    pub(crate) fn door_at(&self, at: SocketAddr, came: Door) -> Option<Door> {
        let ip = at.ip().to_canonical();
        let plan = self.plan(&self.settings());
        let (_, now) = plan.into_iter().find(|(place, _)| {
            place.port() == at.port() && (place.ip().is_unspecified() || place.ip() == ip)
        })?;
        let plain = |door| matches!(door, Door::Own | Door::Office);
        (now == came || plain(now) && plain(came)).then_some(now)
    }

    /// Where a door stands today, for a test that makes its connections up. One door can serve
    /// this computer and the office, so the main one is there for those that are not.
    #[cfg(test)]
    pub(crate) fn place_of(&self, door: Door) -> SocketAddr {
        let plan = self.plan(&self.settings());
        let place = plan.into_iter().find(|(_, d)| *d == door);
        place.map_or_else(|| self.main_door().0, |(place, _)| place)
    }

    /// The first door: without it the program cannot be used at all.
    pub(crate) fn main_door(&self) -> (SocketAddr, Door) {
        self.plan(&self.settings())[0]
    }

    /// What the other computers write in the browser.
    pub(crate) fn address(&self) -> Option<String> {
        let settings = self.settings();
        let name = settings.names.first();
        let with = |scheme: &str, name: &str, port: u16, usual: u16| {
            if port == usual {
                format!("{scheme}://{name}")
            } else {
                format!("{scheme}://{name}:{port}")
            }
        };
        match settings.https {
            Https::None if settings.bind == Bind::Own => None,
            Https::None => {
                let port = if settings.port == 0 {
                    self.port
                } else {
                    settings.port
                };
                let own = match settings.bind {
                    Bind::One(address) => Some(address.to_string()),
                    _ => own_address(),
                };
                let name = name.cloned().or(own);
                let name = name.unwrap_or_else(|| "NUMELE-CALCULATORULUI".to_owned());
                Some(with("http", &name, port, 80))
            }
            Https::LetsEncrypt | Https::Own => {
                name.map(|name| with("https", name, settings.https_port, 443))
            }
            Https::Proxy => name.map(|name| format!("https://{name}")),
        }
    }

    /// Is this a name by which the program is called at this door? A page of another site can
    /// point its own name to our address, never a bare address or a name without a dot.
    pub(crate) fn answers(&self, door: Door, name: &str) -> bool {
        let settings = self.settings();
        let listed = settings.names.iter().any(|n| n.eq_ignore_ascii_case(name));
        match door {
            Door::Own => name == "127.0.0.1",
            Door::Office => {
                name.parse::<Ipv4Addr>().is_ok()
                    || listed
                    || !matches!(name, "" | "localhost")
                        && name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            }
            Door::Secure | Door::Proxy | Door::Forward => listed,
        }
    }

    /// The address to which ANAF sends a user back. It must be registered there letter by letter.
    pub(crate) fn anaf_callback(&self) -> String {
        match self.address() {
            Some(address) if address.starts_with("https://") => format!("{address}{ANAF_RETURN}"),
            _ => ANAF_HERE.to_owned(),
        }
    }

    /// Opens the doors of the new settings, then keeps them. When one of the doors cannot be
    /// opened, or the settings cannot be written, nothing changes.
    pub(crate) async fn choose(&self, new: Settings) -> Result<()> {
        let new = new.checked()?;
        if new.https == Https::Own {
            self.certificates.check(&new)?;
        }
        let closed = match self.doors.get() {
            Some(doors) => doors.change(self.plan(&new)).await?,
            None => Vec::new(),
        };
        if let Err(error) = secret_file::write(&self.file, &new) {
            if let Some(doors) = self.doors.get() {
                doors.change(self.plan(&self.settings())).await?;
            }
            return Err(error);
        }
        // Beside the new file nobody reads it any more.
        let _ = fs::remove_file(&self.old);
        *self
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner) = new;
        self.report(|status| {
            *status = Status {
                working: true,
                closed,
                ..Status::default()
            };
        });
        self.wake(false);
        Ok(())
    }

    /// Looks at the certificate now and not at the next round; `ask` does not wait either
    /// after a refusal.
    pub(crate) fn wake(&self, ask: bool) {
        let mut waked = self.wake.0.lock().unwrap_or_else(PoisonError::into_inner);
        *waked = Some(ask || *waked == Some(true));
        self.wake.1.notify_all();
    }

    /// The addresses of this computer in its networks, as far as it knows them.
    pub(crate) fn own(&self) -> Vec<String> {
        own_address().into_iter().collect()
    }

    /// Keeps the files of a certificate that came through the browser, and says where.
    pub(crate) fn take_files(&self, chain: &str, key: &str) -> Result<(PathBuf, PathBuf)> {
        certificate::parse(chain.as_bytes(), key.as_bytes())?;
        self.private_folder()?;
        let places = [
            self.folder.join("propriu.crt"),
            self.folder.join("propriu.key"),
        ];
        for (place, text) in places.iter().zip([chain, key]) {
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            std::io::Write::write_all(&mut options.open(place)?, text.as_bytes())?;
        }
        let [chain, key] = places;
        Ok((std::path::absolute(chain)?, std::path::absolute(key)?))
    }

    /// Is this the computer of the proxy?
    pub(crate) fn proxies(&self, from: IpAddr) -> bool {
        self.settings().proxies.contains(&from)
    }
}

/// By which door a request came in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Door {
    /// Of this computer alone.
    Own,
    /// Of the network of the firm, without encryption. The internet is refused here.
    Office,
    /// With our certificate.
    Secure,
    /// Only for the proxy, which carries the encryption.
    Proxy,
    /// Sends on to the secure one, and holds what Let's Encrypt looks for.
    Forward,
}

/// Is it an address of a network at home or at work, and not one of the internet?
pub(crate) fn inside(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(a) => {
            // 100.64.0.0/10 is what the private networks over the internet use.
            let shared = a.octets()[0] == 100 && (64..128).contains(&a.octets()[1]);
            a.is_private() || a.is_loopback() || a.is_link_local() || shared
        }
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
    }
}

/// Who stands behind an address: of the new kind a subscriber gets a whole network (/64).
pub(crate) fn subscriber(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(a) if !a.is_loopback() => {
            Ipv6Addr::from_bits(a.to_bits() & (u128::MAX << 64)).into()
        }
        other => other,
    }
}

/// Whose connections and places in a line are counted together: one subscriber can have many networks of
/// the new kind, so all of a /48 count as one.
pub(crate) fn provider(address: IpAddr) -> IpAddr {
    match subscriber(address) {
        IpAddr::V6(a) => Ipv6Addr::from_bits(a.to_bits() & (u128::MAX << 80)).into(),
        other @ IpAddr::V4(_) => other,
    }
}

/// The address of this computer in its network. Choosing the way sends nothing.
fn own_address() -> Option<String> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(own) if !own.is_loopback() && !own.is_unspecified() => Some(own.to_string()),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn named(names: &[&str]) -> Settings {
        Settings {
            bind: Bind::All,
            names: names.iter().map(|n| (*n).to_owned()).collect(),
            ..Settings::default()
        }
    }

    #[tokio::test]
    async fn only_an_allowed_network_is_answered() {
        let data = tempfile::tempdir().unwrap();
        let network = Network::open(data.path(), 7340).unwrap();
        assert_eq!(network.main_door().1, Door::Own);
        assert_eq!(network.address(), None);
        for name in ["192.168.1.10", "contabil", "localhost", "rau.example", ""] {
            assert!(!network.answers(Door::Own, name), "{name}");
        }

        network.choose(named(&[])).await.unwrap();
        assert_eq!(network.main_door().1, Door::Office);
        assert!(network.main_door().0.ip().is_unspecified());
        assert!(network.address().unwrap().ends_with(":7340"));
        for name in ["127.0.0.1", "192.168.1.10", "contabil", "PC-01"] {
            assert!(network.answers(Door::Office, name), "{name}");
        }
        for name in [
            "rau.example",
            "10.0.0.1.rau.example",
            "[::1]",
            "a b",
            "localhost",
            "",
        ] {
            assert!(!network.answers(Door::Office, name), "{name}");
        }
        network.choose(named(&["Conta.Firma.RO"])).await.unwrap();
        assert!(network.answers(Door::Office, "conta.firma.ro"));
        assert_eq!(
            network.address().unwrap(),
            "http://conta.firma.ro:7340",
            "kept in small letters"
        );
        assert_eq!(network.anaf_callback(), ANAF_HERE, "no encryption, no name");

        network.choose(Settings::default()).await.unwrap();
        let again = Network::open(data.path(), 7340).unwrap();
        assert_eq!(again.settings(), Settings::default());
    }

    #[test]
    fn the_tick_of_the_versions_before_still_opens_the_network() {
        let data = tempfile::tempdir().unwrap();
        fs::write(data.path().join("retea"), "Programul raspunde").unwrap();
        let network = Network::open(data.path(), 7340).unwrap();
        assert_eq!(network.settings().bind, Bind::All);
    }

    #[test]
    fn a_name_with_a_certificate_changes_the_doors_the_address_and_what_anaf_must_know() {
        let data = tempfile::tempdir().unwrap();
        let network = Network::open(data.path(), 7340).unwrap();
        let public = Settings {
            https: Https::LetsEncrypt,
            agreed: true,
            ..named(&["conta.firma.ro", "www.firma.ro"])
        };
        let doors: Vec<Door> = network.plan(&public).iter().map(|(_, d)| *d).collect();
        assert_eq!(doors, [Door::Own, Door::Secure, Door::Forward]);
        *network.settings.write().unwrap() = public.clone();
        assert_eq!(network.address().unwrap(), "https://conta.firma.ro");
        assert_eq!(
            network.anaf_callback(),
            "https://conta.firma.ro/anaf/callback"
        );
        assert!(network.answers(Door::Secure, "www.firma.ro"));
        for name in ["127.0.0.1", "192.168.1.10", "contabil", "alt.firma.ro"] {
            assert!(!network.answers(Door::Secure, name), "{name}");
        }
        *network.settings.write().unwrap() = Settings {
            https_port: 8443,
            ..public
        };
        assert_eq!(network.address().unwrap(), "https://conta.firma.ro:8443");
    }

    #[test]
    fn the_proxy_has_a_door_of_its_own() {
        let data = tempfile::tempdir().unwrap();
        let network = Network::open(data.path(), 7340).unwrap();
        let near = Settings {
            https: Https::Proxy,
            ..named(&["conta.firma.ro"])
        };
        let plan = network.plan(&near);
        assert_eq!(plan[1], ("127.0.0.1:7341".parse().unwrap(), Door::Proxy));
        let far = Settings {
            proxies: vec!["10.0.0.7".parse().unwrap()],
            ..near
        };
        assert_eq!(network.plan(&far)[1].0, "0.0.0.0:7341".parse().unwrap());
    }

    #[test]
    fn what_cannot_work_is_said_before_it_is_kept() {
        let refused = |settings: Settings| settings.checked().unwrap_err().to_string();
        assert!(refused(named(&["contă firma"])).contains("fără diacritice"));
        let free = |names: &[&str]| Settings {
            https: Https::LetsEncrypt,
            agreed: true,
            ..named(names)
        };
        assert!(refused(free(&[])).contains("scrieți numele"));
        assert!(refused(free(&["conta.local"])).contains("nume publice"));
        assert!(refused(free(&["contabil"])).contains("nume publice"));
        assert!(refused(free(&["10.0.0.1"])).contains("nume publice"));
        let unread = Settings {
            agreed: false,
            ..free(&["conta.firma.ro"])
        };
        assert!(refused(unread).contains("termenii"));
        let own = Settings {
            https: Https::Own,
            ..named(&["conta.firma.ro"])
        };
        assert!(refused(own).contains("fișierul"));
        let same = Settings {
            http_port: 443,
            ..free(&["conta.firma.ro"])
        };
        assert!(refused(same).contains("Porturile"));
        let alone = Settings {
            bind: Bind::Own,
            ..free(&["conta.firma.ro"])
        };
        assert!(refused(alone).contains("altor calculatoare"));
        let pasted = named(&["https://Conta.firma.ro:7340/x", " ", "conta.firma.ro"]);
        assert_eq!(pasted.checked().unwrap().names, ["conta.firma.ro"]);
    }

    #[test]
    fn the_internet_is_told_from_the_office() {
        for near in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.9",
            "172.16.0.1",
            "169.254.1.1",
            "100.100.1.1",
            "::1",
            "fd12::1",
            "fe80::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(inside(near.parse().unwrap()), "{near}");
        }
        for far in [
            "8.8.8.8",
            "172.32.0.1",
            "100.128.0.1",
            "2a00::1",
            "::ffff:8.8.8.8",
        ] {
            assert!(!inside(far.parse().unwrap()), "{far}");
        }
    }
}
