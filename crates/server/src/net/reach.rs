//! What stands between a name and this computer, in the words of the page: does the name lead
//! somewhere, does it lead here, and what is missing.

use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use libreconta_core::Result;
use serde::Serialize;

use super::{Https, Network, inside, own_address};

const PATIENCE: Duration = Duration::from_secs(5);

/// One thing that was tried.
#[derive(Debug, Serialize)]
pub(crate) struct Tried {
    pub(crate) good: bool,
    /// Something can be wrong here, but the program cannot know it from this computer.
    pub(crate) unsure: bool,
    pub(crate) text: String,
}

fn good(text: String) -> Tried {
    Tried {
        good: true,
        unsure: false,
        text,
    }
}
fn bad(text: String) -> Tried {
    Tried {
        good: false,
        unsure: false,
        text,
    }
}
fn unsure(text: String) -> Tried {
    Tried {
        good: false,
        unsure: true,
        text,
    }
}

fn addresses(name: &str) -> Vec<IpAddr> {
    let mut found: Vec<IpAddr> = (name, 80)
        .to_socket_addrs()
        .map(|all| all.map(|a| a.ip()).collect())
        .unwrap_or_default();
    found.sort();
    found.dedup();
    found
}

/// Asks our own door for a word that nobody else can know.
fn answers(name: &str, address: IpAddr, port: u16, network: &Network) -> Option<bool> {
    use std::io::{Read, Write};
    let word = super::acme::new_key().ok()?;
    let word = super::acme::base64url(word.as_bytes())[60..100].to_owned();
    let token = format!("proba-{}", &word[..20]);
    network.answers.put(&token, word.clone());
    let heard = (|| {
        let place = SocketAddr::new(address, port);
        let mut stream = TcpStream::connect_timeout(&place, PATIENCE).ok()?;
        stream.set_read_timeout(Some(PATIENCE)).ok()?;
        write!(
            stream,
            "GET /.well-known/acme-challenge/{token} HTTP/1.1\r\nHost: {name}\r\nConnection: close\r\n\r\n"
        )
        .ok()?;
        let mut text = Vec::new();
        let _ = stream.take(4096).read_to_end(&mut text);
        Some(String::from_utf8_lossy(&text).contains(&word))
    })();
    network.answers.drop(&token);
    heard
}

/// Looks from this computer. It sends nothing to anybody but the names of the settings.
pub(crate) fn look(network: &Network) -> Result<Vec<Tried>> {
    let settings = network.settings();
    let status = network.status();
    let free = settings.https == Https::LetsEncrypt || settings.https == Https::Own;
    let mut tried: Vec<Tried> = (status.closed.iter())
        .map(|c| match c.port {
            // Without it nothing is sent on from `http://`, and that is all.
            port if free && port == settings.http_port => unsure(format!(
                "{}. Fără acest port, adresa se scrie întreagă, cu https://",
                c.text
            )),
            _ => bad(c.text.clone()),
        })
        .collect();
    let own = own_address();
    let here = own.as_deref().unwrap_or("necunoscută");
    let open = own.as_ref().and_then(|a| a.parse::<IpAddr>().ok());
    if settings.bind != super::Bind::Own
        && settings.https == Https::None
        && open.is_some_and(|a| !inside(a))
    {
        tried.push(unsure(format!(
            "Acest calculator stă direct în internet ({here}). Fără HTTPS programul răspunde numai adreselor dintr-o rețea a firmei, deci cine vine din internet este refuzat"
        )));
    }
    if settings.names.is_empty() {
        tried.push(match network.address() {
            Some(address) => good(format!(
                "Celelalte calculatoare din rețea deschid {address}. Dacă nu merge, firewall-ul acestui calculator oprește portul"
            )),
            None => good("Programul răspunde numai acestui calculator".to_owned()),
        });
        return Ok(tried);
    }
    let mut public = false;
    for name in &settings.names {
        let found = addresses(name);
        let list = found
            .iter()
            .map(IpAddr::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        if found.is_empty() {
            tried.push(bad(format!(
                "{name} nu are încă o adresă. La firma de la care aveți domeniul, adăugați în DNS o înregistrare A pentru {name}, cu adresa publică a acestui loc"
            )));
            continue;
        }
        let far = found.iter().any(|a| !inside(*a));
        public |= far;
        if settings.https == Https::Proxy {
            tried.push(good(format!("{name} arată spre {list}")));
            continue;
        }
        let port = match settings.https {
            Https::None => settings.port,
            _ => settings.http_port,
        };
        if port == 0 || settings.https == Https::None {
            tried.push(good(format!(
                "{name} arată spre {list}; acest calculator are în rețea adresa {here}"
            )));
            continue;
        }
        // From outside it is always port 80, whatever the router does with it.
        match found.iter().map(|a| answers(name, *a, 80, network)).max() {
            Some(Some(true)) => tried.push(good(format!(
                "{name} arată spre {list} și acolo răspunde acest program"
            ))),
            Some(Some(false)) => tried.push(bad(format!(
                "{name} arată spre {list}, dar pe portul 80 răspunde alt program sau alt calculator. Adresa din DNS trebuie să fie a acestui loc, iar routerul trebuie să trimită portul 80 la {here}"
            ))),
            _ if far => tried.push(unsure(format!(
                "{name} arată spre {list}. De pe acest calculator nu se poate ajunge acolo prin portul 80: ori routerul nu îl trimite la {here}, ori nu lasă calculatoarele din rețea să iasă și să intre la loc. Verificați în router: porturile 80 și 443 spre {here}"
            ))),
            _ => tried.push(bad(format!(
                "{name} arată spre {list}, dar portul 80 de acolo nu răspunde. Acest calculator are adresa {here}"
            ))),
        }
    }
    if settings.https == Https::LetsEncrypt && !public && !status.good {
        tried.push(bad(
            "Numele au numai adrese din rețeaua firmei, iar Let's Encrypt verifică din internet. Pentru un server numai de birou folosiți un certificat propriu sau un proxy".to_owned(),
        ));
    }
    if settings.https != Https::None && settings.https != Https::Proxy {
        tried.push(match (status.good, &status.until, &status.problem) {
            (true, Some(until), None) => {
                let day: Vec<&str> = until.split('-').rev().collect();
                good(format!("Certificatul este bun până la {}", day.join(".")))
            }
            (_, _, Some(problem)) => bad(problem.clone()),
            _ if status.working => unsure("Certificatul este cerut chiar acum".to_owned()),
            _ => bad("Nu este încă un certificat".to_owned()),
        });
    }
    Ok(tried)
}
