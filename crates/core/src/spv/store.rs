//! The access to SPV: the registered application, its tokens and the companies for which
//! the connection is on. One file in the data folder, readable only by its owner and never
//! part of the company books or of their backups.
//!
//! One access serves every company that the certificate has rights for in SPV.
//! The tokens and the secret of the application leave this file only towards ANAF.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use super::anaf::{
    Anaf, Http, Known, Tokens, authorize_url, check_application, exchange_code, refresh_tokens,
    revoke, test_access,
};
use crate::company::Company;
use crate::fiscal::digits;
use crate::ledger::Actor;
use crate::{Error, Result, secret_file};

const FILE: &str = "spv.json";
/// The refresh token lasts a year.
const REFRESH_LASTS: i64 = 365 * 86_400;
/// The access token is renewed this long before it ends.
const RENEW: i64 = 3 * 86_400;
/// How long the address of an authorisation page is good for.
const PENDING: i64 = 600;

/// One change of the file at a time. Never held while ANAF is called, so that turning the
/// connection off does not wait for the network.
static FILE_LOCK: Mutex<()> = Mutex::new(());

fn changing() -> MutexGuard<'static, ()> {
    FILE_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Not `Debug`: it holds secrets.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    client_id: String,
    client_secret: String,
    redirect_uri: String,
    access_token: String,
    refresh_token: String,
    access_expires: i64,
    refresh_expires: i64,
    /// The `state` of the authorisation that was asked for, and when it ends.
    state: String,
    state_expires: i64,
    /// The code and the tax code of each company with the connection on.
    enabled: Vec<(String, String)>,
    /// The user said that the account at ANAF is there: the first step of the assistant.
    account: bool,
}

/// What may be shown about the access.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// The connection is on for this company.
    pub enabled: bool,
    /// The account at ANAF is there.
    pub account: bool,
    pub client_id: String,
    pub redirect_uri: String,
    pub has_secret: bool,
    pub connected: bool,
    /// Seconds since 1970; zero without an access.
    pub access_expires: i64,
    pub refresh_expires: i64,
}

/// An access that this program has forgotten. Not `Debug`: it holds secrets.
pub struct Forgotten {
    client_id: String,
    client_secret: String,
    refresh_token: String,
    access_token: String,
    /// Until then ANAF would still take it, in seconds since 1970.
    pub lasts: i64,
}

impl Forgotten {
    /// Asks ANAF to cancel it. False when ANAF did not say that it did.
    /// Both tokens count: the one for each call lasts months by itself.
    pub fn cancel(&self, http: &dyn Http) -> bool {
        let ask = |kind, token| revoke(http, &self.client_id, &self.client_secret, kind, token);
        let Ok(renewal) = ask("refresh_token", &self.refresh_token) else {
            return false;
        };
        let access = ask("access_token", &self.access_token).unwrap_or(false);
        renewal && access
    }
}

pub struct SpvStore {
    path: PathBuf,
    calls: Mutex<()>,
}

/// What is wrong with the two codes of an application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Checked {
    Good,
    Unknown,
    Secret,
    Swapped,
}

/// A code as it is copied from a page: with spaces and line ends that are not part of it.
fn without_spaces(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\u{200b}' | '\u{feff}'))
        .collect()
}

fn admin(actor: &Actor) -> Result<()> {
    if actor.admin {
        Ok(())
    } else {
        Err(Error::AdminOnly)
    }
}

fn pair(company: &Company) -> (String, String) {
    (company.code.clone(), digits(&company.tax_code))
}

/// Host and port of an address, without the default port.
fn host_of(address: &str) -> String {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.strip_suffix(":443")
        .unwrap_or(host)
        .to_ascii_lowercase()
}

/// Why ANAF has sent the user back without a code, in the words of OAuth.
fn refusal(error: &str) -> Error {
    let known = |c: char| c.is_ascii_lowercase() || c == '_';
    let error: String = error.chars().filter(|c| known(*c)).take(40).collect();
    let why = match error.as_str() {
        "access_denied" => "ANAF cunoaște aplicația, dar nu îi dă accesul",
        "server_error" | "temporarily_unavailable" => "Serviciul ANAF are o problemă acum",
        _ => "Comparați ID client și URL de callback cu cele de la ANAF",
    };
    let error = if error.is_empty() {
        "fără motiv"
    } else {
        &error
    };
    Error::Rule(format!("ANAF a refuzat autorizarea ({error}). {why}"))
}

/// The code in the address that the authorisation page returned to. The address must be the
/// one of the application and carry the `state` of the request that this program made, so
/// that the code of somebody else's request is not taken.
fn code_of(typed: &str, data: &Data, now: i64) -> Result<String> {
    let other = Error::Refused(
        "Adresa nu aparține cererii de autorizare a programului. Lipiți adresa întreagă de la \
         ultima deschidere a paginii ANAF",
    );
    let typed = typed.trim().split('#').next().unwrap_or_default();
    let Some((address, query)) = typed.split_once('?') else {
        return Err(other);
    };
    let value = |name: &str| {
        query
            .split('&')
            .filter_map(|part| part.split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
    };
    let expired = Error::Refused("Cererea de autorizare a expirat. Deschideți din nou pagina ANAF");
    if data.state.is_empty() {
        return Err(expired);
    }
    if host_of(address) != host_of(&data.redirect_uri) || value("state") != Some(&data.state) {
        return Err(other);
    }
    // It gives nothing, so it may also come late.
    if let Some(error) = value("error") {
        return Err(refusal(error));
    }
    if now >= data.state_expires {
        return Err(expired);
    }
    let found = value("code").ok_or(Error::Refused("Adresa nu conține codul de autorizare"))?;
    let usable = !found.is_empty()
        && found.len() <= 4_000
        && found
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b));
    if !usable {
        return Err(Error::Refused("Codul de autorizare nu este valid"));
    }
    Ok(found.to_owned())
}

impl SpvStore {
    pub fn new(folder: &Path) -> Self {
        SpvStore {
            path: folder.join(FILE),
            calls: Mutex::new(()),
        }
    }

    /// Waits for the turn to call ANAF: one call at a time, because a refresh token is good
    /// once. Held by whoever uses a client of this store.
    pub fn turn(&self) -> MutexGuard<'_, ()> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(&self) -> Result<Data> {
        secret_file::read(&self.path)
    }

    fn write(&self, data: &Data) -> Result<()> {
        secret_file::write(&self.path, data)
    }

    pub fn status(&self, company: &Company) -> Result<Status> {
        let data = self.read()?;
        Ok(Status {
            enabled: data.enabled.contains(&pair(company)),
            account: data.account || !data.client_id.is_empty(),
            connected: !data.refresh_token.is_empty(),
            has_secret: !data.client_secret.is_empty(),
            client_id: data.client_id,
            redirect_uri: data.redirect_uri,
            access_expires: data.access_expires,
            refresh_expires: data.refresh_expires,
        })
    }

    pub fn enabled(&self, company: &Company) -> Result<bool> {
        Ok(self.read()?.enabled.contains(&pair(company)))
    }

    /// Refuses every call to ANAF for a company without the connection.
    pub fn require(&self, company: &Company) -> Result<()> {
        if self.enabled(company)? {
            Ok(())
        } else {
            Err(Error::Refused(
                "Conexiunea cu ANAF este oprită pentru această societate. Un utilizator Admin \
                 o poate porni din e-Facturi, pagina Configurare",
            ))
        }
    }

    /// Turns the connection of one company on or off. Only an Admin, and on only after a
    /// clear warning.
    pub fn switch(&self, actor: &Actor, company: &Company, on: bool) -> Result<()> {
        admin(actor)?;
        let _one = changing();
        let mut data = self.read()?;
        let wanted = pair(company);
        let was = data.enabled.contains(&wanted);
        if on && !was {
            actor.confirm(format!(
                "Porniți conexiunea cu ANAF pentru {}? Din acel moment programul trimite date \
                 ale societății către ANAF: facturi, notificări e-Transport și coduri fiscale.",
                company.name
            ))?;
        }
        data.enabled.retain(|(code, _)| *code != company.code);
        if on {
            data.enabled.push(wanted);
        }
        self.write(&data)
    }

    /// Which of these companies have the connection on.
    pub fn connected_companies(&self, all: &[Company]) -> Result<Vec<String>> {
        let data = self.read()?;
        let on = all.iter().filter(|c| data.enabled.contains(&pair(c)));
        Ok(on.map(|c| c.code.clone()).collect())
    }

    /// Turns the connection on for exactly the named companies, after one warning.
    pub fn connect_companies(
        &self,
        actor: &Actor,
        all: &[Company],
        codes: &[String],
    ) -> Result<()> {
        admin(actor)?;
        let _one = changing();
        let mut data = self.read()?;
        let wanted: Vec<&Company> = all.iter().filter(|c| codes.contains(&c.code)).collect();
        let new: Vec<&str> = wanted
            .iter()
            .filter(|c| !data.enabled.contains(&pair(c)))
            .map(|c| c.name.as_str())
            .collect();
        if !new.is_empty() {
            actor.confirm(format!(
                "Porniți conexiunea cu ANAF pentru {}? Din acel moment programul trimite date \
                 ale lor către ANAF: facturi, notificări e-Transport și coduri fiscale.",
                new.join(", ")
            ))?;
        }
        data.enabled = wanted.into_iter().map(pair).collect();
        self.write(&data)
    }

    /// The account at ANAF is there, or not yet.
    pub fn set_account(&self, actor: &Actor, there: bool) -> Result<()> {
        admin(actor)?;
        let _one = changing();
        let mut data = self.read()?;
        data.account = there;
        self.write(&data)
    }

    /// The day after which the certificate is needed again, in seconds since 1970, when it comes
    /// within `within` seconds.
    pub fn certificate_due(&self, company: &Company, now: i64, within: i64) -> Result<Option<i64>> {
        let data = self.read()?;
        let near = data.enabled.contains(&pair(company))
            && !data.refresh_token.is_empty()
            && data.refresh_expires - now <= within;
        Ok(near.then_some(data.refresh_expires))
    }

    /// Checks the two codes at ANAF and tells what is wrong with them, before they are kept.
    /// An empty secret means the kept one. The answer says when the two stand in each other's place.
    pub fn check(
        &self,
        actor: &Actor,
        client_id: &str,
        secret: &str,
        http: &dyn Http,
    ) -> Result<Checked> {
        admin(actor)?;
        let kept = self.read()?;
        let id = without_spaces(client_id);
        let secret = match without_spaces(secret) {
            typed if typed.is_empty() && id == kept.client_id => kept.client_secret,
            typed => typed,
        };
        if id.is_empty() || secret.is_empty() {
            return Err(Error::Refused("Lipiți amândouă codurile"));
        }
        if id == secret {
            return Err(Error::Refused(
                "Ați lipit de două ori același cod. La ANAF sunt două: ID client și Secret client",
            ));
        }
        for code in [&id, &secret] {
            if code.len() > 500 || !code.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(Error::Refused(
                    "Un cod nu este cel de la ANAF. Copiați-l cu butonul de copiere de lângă el",
                ));
            }
        }
        match check_application(http, &id, &secret)? {
            Known::Good => Ok(Checked::Good),
            Known::Secret => Ok(Checked::Secret),
            Known::Unknown => match check_application(http, &secret, &id)? {
                Known::Unknown => Ok(Checked::Unknown),
                Known::Good | Known::Secret => Ok(Checked::Swapped),
            },
        }
    }

    /// A deleted company has no connection. The access itself belongs to all companies.
    pub fn forget(&self, code: &str) -> Result<()> {
        let _one = changing();
        let mut data = self.read()?;
        let before = data.enabled.len();
        data.enabled.retain(|(own, _)| own != code);
        if data.enabled.len() == before {
            return Ok(());
        }
        self.write(&data)
    }

    /// The application registered by the user on the site of ANAF. An empty secret keeps
    /// the one that is stored.
    pub fn set_application(
        &self,
        actor: &Actor,
        client_id: &str,
        secret: &str,
        redirect_uri: &str,
    ) -> Result<()> {
        admin(actor)?;
        let clean = |text: &str, limit: usize| {
            let text = without_spaces(text);
            if text.len() > limit || !text.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(Error::Refused(
                    "Datele aplicației nu au spații și nu sunt atât de lungi",
                ));
            }
            Ok(text)
        };
        let _one = changing();
        let mut data = self.read()?;
        let client_id = clean(client_id, 200)?;
        // The tokens belong to the application that got them.
        if client_id != data.client_id {
            data.access_token.clear();
            data.refresh_token.clear();
            data.client_secret.clear();
            data.state.clear();
            (data.access_expires, data.refresh_expires) = (0, 0);
        }
        data.client_id = client_id;
        data.account = true;
        data.redirect_uri = clean(redirect_uri, 500)?;
        if !without_spaces(secret).is_empty() {
            data.client_secret = clean(secret, 500)?;
        }
        self.write(&data)
    }

    fn application(data: &Data) -> Result<()> {
        if data.client_id.is_empty()
            || data.client_secret.is_empty()
            || data.redirect_uri.is_empty()
        {
            return Err(Error::Refused(
                "Completați întâi datele aplicației înregistrate la ANAF (ID client, Secret \
                 client, URL de callback)",
            ));
        }
        Ok(())
    }

    /// The page of ANAF to open in the browser that holds the certificate. `state` is a new
    /// random value: the address that ANAF returns to must carry it, for ten minutes.
    pub fn authorization_url(
        &self,
        actor: &Actor,
        company: &Company,
        state: &str,
        now: i64,
    ) -> Result<String> {
        admin(actor)?;
        self.require(company)?;
        let _one = changing();
        let mut data = self.read()?;
        Self::application(&data)?;
        data.state = state.to_owned();
        data.state_expires = now.saturating_add(PENDING);
        self.write(&data)?;
        Ok(authorize_url(&data.client_id, &data.redirect_uri, state))
    }

    /// Keeps the tokens that ANAF gave for what `asked` held. The file is read again: what
    /// changed while ANAF was asked stays, and tokens for an access that was reset or
    /// replaced meanwhile are dropped.
    fn keep(&self, asked: &Data, tokens: Tokens, now: i64, by_code: bool) -> Result<()> {
        let _one = changing();
        let mut data = self.read()?;
        if data.client_id != asked.client_id || data.refresh_token != asked.refresh_token {
            return Ok(());
        }
        // One request for an authorisation gives one access.
        if by_code {
            data.state.clear();
        }
        data.access_token = tokens.access;
        data.refresh_token = tokens.refresh;
        data.access_expires = now.saturating_add(tokens.lasts);
        data.refresh_expires = now.saturating_add(REFRESH_LASTS);
        self.write(&data)
    }

    /// "Generează cod acces": exchanges the code of the authorisation page for the tokens.
    pub fn connect(
        &self,
        actor: &Actor,
        company: &Company,
        typed: &str,
        http: &dyn Http,
        now: i64,
    ) -> Result<()> {
        admin(actor)?;
        self.require(company)?;
        let data = self.read()?;
        Self::application(&data)?;
        let tokens = exchange_code(
            http,
            &data.client_id,
            &data.client_secret,
            &data.redirect_uri,
            &code_of(typed, &data, now)?,
        )?;
        self.keep(&data, tokens, now, true)
    }

    /// Asks the test service of ANAF whether the access works. It sees no data of a company.
    pub fn test(&self, http: &dyn Http) -> Result<()> {
        test_access(http, &self.read()?.access_token)
    }

    /// Forgets the tokens and gives back what ANAF can be asked to cancel, if there was an
    /// access. The application stays registered.
    pub fn reset(&self, actor: &Actor) -> Result<Option<Forgotten>> {
        admin(actor)?;
        let _one = changing();
        let mut data = self.read()?;
        let forgotten = Forgotten {
            client_id: data.client_id.clone(),
            client_secret: data.client_secret.clone(),
            refresh_token: std::mem::take(&mut data.refresh_token),
            access_token: std::mem::take(&mut data.access_token),
            lasts: data.refresh_expires,
        };
        data.state.clear();
        (data.access_expires, data.refresh_expires) = (0, 0);
        self.write(&data)?;
        Ok(Some(forgotten).filter(|access| !access.refresh_token.is_empty()))
    }

    /// The client for the calls of this company. The token stays inside it. Before every
    /// request it looks again whether the connection is on, so that "off" also holds after a
    /// renewal of the access or a check of a file.
    pub fn client<'a>(&self, company: &Company, http: &'a dyn Http, now: i64) -> Result<Anaf<'a>> {
        let token = self.token(company, http, now)?;
        let store = SpvStore {
            path: self.path.clone(),
            calls: Mutex::new(()),
        };
        let company = company.clone();
        Ok(Anaf::new(http, token, now).only_while(move || store.require(&company)))
    }

    /// The access token for a call of this company, renewed when it is about to end.
    fn token(&self, company: &Company, http: &dyn Http, now: i64) -> Result<String> {
        self.require(company)?;
        let data = self.read()?;
        if data.refresh_token.is_empty() {
            return Err(Error::Refused(
                "Nu există cod de acces SPV. Generați-l din e-Facturi, pagina Configurare",
            ));
        }
        if data.access_expires - now > RENEW {
            return Ok(data.access_token);
        }
        if now >= data.refresh_expires {
            return Err(Error::Refused(
                "Codul de acces SPV a expirat. Generați unul nou cu certificatul digital",
            ));
        }
        let renewed = refresh_tokens(
            http,
            &data.client_id,
            &data.client_secret,
            &data.refresh_token,
        );
        match renewed {
            Ok(tokens) => {
                let access = tokens.access.clone();
                self.keep(&data, tokens, now, false)?;
                Ok(access)
            }
            // The old one still works while ANAF cannot be asked for a new one.
            Err(Error::Unanswered(_)) if now < data.access_expires => Ok(data.access_token),
            Err(error) => Err(error),
        }
    }
}
