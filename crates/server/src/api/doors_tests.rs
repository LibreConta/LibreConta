//! What each door lets in: who may ask, by what name, over which way.
#![allow(clippy::unwrap_used)]

mod connections;
mod entering;
mod rules;

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use libreconta_core::company::Companies;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::access::Auth;
use super::second::code_now;
use crate::net::doors::{Peer, Work};
use crate::net::{Bind, Door, Https, Network, Settings};

const PASSWORD: &str = "parola-de-test";
const NAME: &str = "conta.firma.ro";

struct Program {
    app: Router,
    auth: Arc<Auth>,
    network: Network,
    _data: tempfile::TempDir,
}

/// One browser: where it is, by which door it comes, and what it keeps.
#[derive(Clone)]
struct Browser {
    from: &'static str,
    door: Door,
    host: &'static str,
    more: Vec<(&'static str, String)>,
}

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or_default()
    }
}

fn secure() -> Settings {
    Settings {
        bind: Bind::All,
        names: vec![NAME.to_owned()],
        https: Https::LetsEncrypt,
        agreed: true,
        ..Settings::default()
    }
}

impl Program {
    async fn new(settings: Settings) -> Program {
        let data = tempfile::tempdir().unwrap();
        let auth = Auth::open(data.path()).unwrap();
        let code = auth.setup_code().unwrap().to_owned();
        let network = Network::open(data.path(), 7340).unwrap();
        network.choose(settings).await.unwrap();
        let companies = Companies::open(data.path()).unwrap();
        let app = super::app(companies, auth.clone(), network.clone(), Arc::default()).unwrap();
        let program = Program {
            app,
            auth,
            network,
            _data: data,
        };
        let body = json!({ "code": code, "password": PASSWORD });
        let reply = program
            .ask(&far(), "POST", "/api/setup", body.clone())
            .await;
        assert_ne!(
            reply.status,
            StatusCode::OK,
            "the first password is not for the internet"
        );
        let made = program.ask(&here(), "POST", "/api/setup", body).await;
        assert_eq!(made.status, StatusCode::OK, "{}", made.text);
        program
    }

    async fn ask(&self, who: &Browser, method: &str, path: &str, body: Value) -> Reply {
        self.ask_by(&Work::default(), who, method, path, body).await
    }

    /// The same by one connection.
    async fn ask_by(
        &self,
        work: &Work,
        who: &Browser,
        method: &str,
        path: &str,
        body: Value,
    ) -> Reply {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", who.host)
            .header("content-type", "application/json");
        for (name, value) in &who.more {
            request = request.header(*name, value);
        }
        let text = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let mut request = request.body(Body::from(text)).unwrap();
        let from: std::net::IpAddr = who.from.parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(Peer {
            from: SocketAddr::from((from, 50000)),
            door: who.door,
            at: self.network.place_of(who.door),
            work: work.clone(),
        }));
        let reply = self.app.clone().oneshot(request).await.unwrap();
        let (parts, body) = reply.into_parts();
        let bytes = to_bytes(body, 8 << 20).await.unwrap();
        Reply {
            status: parts.status,
            headers: parts.headers,
            text: String::from_utf8_lossy(&bytes).into_owned(),
        }
    }

    /// Signs in and gives the same browser with its session.
    async fn enter(&self, who: &Browser, code: Option<String>) -> Result<Browser, Reply> {
        self.enter_as(who, "ADMIN", code).await
    }

    async fn enter_as(
        &self,
        who: &Browser,
        name: &str,
        code: Option<String>,
    ) -> Result<Browser, Reply> {
        let body = json!({ "name": name, "password": PASSWORD, "code": code });
        let reply = self.ask(who, "POST", "/api/login", body).await;
        let Some(cookie) = reply.headers.get(header::SET_COOKIE) else {
            return Err(reply);
        };
        let cookie = cookie.to_str().unwrap().to_owned();
        assert_eq!(
            cookie.contains("; Secure"),
            who.door != Door::Own && who.door != Door::Office
        );
        let mut inside = who.clone();
        let own = cookie.split(';').next().unwrap().to_owned();
        inside.more.push(("cookie", own));
        let proof = reply.json()["proof"].as_str().unwrap().to_owned();
        inside.more.push(("x-session", proof));
        Ok(inside)
    }
}

fn here() -> Browser {
    Browser {
        from: "127.0.0.1",
        door: Door::Own,
        host: "127.0.0.1:7340",
        more: Vec::new(),
    }
}

/// A computer of the internet, through the door with the certificate.
fn far() -> Browser {
    Browser {
        from: "93.184.216.34",
        door: Door::Secure,
        host: NAME,
        more: Vec::new(),
    }
}

#[tokio::test]
async fn the_internet_gets_in_only_with_https_and_by_a_name_of_ours() {
    let program = Program::new(secure()).await;
    let page = program.ask(&far(), "GET", "/", Value::Null).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.headers.contains_key(header::STRICT_TRANSPORT_SECURITY));
    let own = program.ask(&here(), "GET", "/", Value::Null).await;
    assert!(!own.headers.contains_key(header::STRICT_TRANSPORT_SECURITY));
    for host in ["93.184.216.99", "alt.firma.ro", "127.0.0.1", ""] {
        let other = Browser { host, ..far() };
        let reply = program.ask(&other, "GET", "/", Value::Null).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{host}");
    }
    // The page of another site, or the same name without encryption, is another origin.
    for origin in ["http://conta.firma.ro", "https://rau.example"] {
        let mut other = far();
        other.more.push(("origin", origin.to_owned()));
        let reply = program.ask(&other, "POST", "/api/login", json!({})).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{origin}");
    }

    let office = Program::new(Settings {
        bind: Bind::All,
        names: vec![NAME.to_owned()],
        ..Settings::default()
    })
    .await;
    let near = Browser {
        from: "192.168.1.20",
        door: Door::Office,
        host: "conta.firma.ro:7340",
        more: Vec::new(),
    };
    assert_eq!(
        office.ask(&near, "GET", "/", Value::Null).await.status,
        StatusCode::OK
    );
    let guest = Browser {
        from: "93.184.216.34",
        ..near.clone()
    };
    let reply = office.ask(&guest, "GET", "/", Value::Null).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert!(reply.text.contains("fără HTTPS"), "{}", reply.text);
    let unknown = Browser {
        host: "alt.firma.ro:7340",
        ..near
    };
    let reply = office.ask(&unknown, "GET", "/", Value::Null).await;
    assert!(reply.text.contains("sub acest nume"), "{}", reply.text);
}

#[tokio::test]
async fn an_admin_comes_from_the_internet_only_with_the_second_step() {
    let program = Program::new(secure()).await;
    let refused = program.enter(&far(), None).await.err().unwrap();
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(refused.text.contains("pasul al doilea"), "{}", refused.text);

    // The phone is made known from inside.
    let admin = program.enter(&here(), None).await.ok().unwrap();
    let path = "/api/second-step";
    assert_eq!(
        program.ask(&admin, "GET", path, Value::Null).await.json()["on"],
        false
    );
    let begun = program.ask(&admin, "POST", path, json!({})).await.json();
    let secret = begun["secret"].as_str().unwrap().to_owned();
    let picture = begun["picture"].as_array().unwrap();
    assert!(picture.len() >= 21 && picture[0].as_str().unwrap().len() == picture.len());
    let wrong = program
        .ask(&admin, "PUT", path, json!({ "code": "000000x" }))
        .await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        program.ask(&admin, "GET", path, Value::Null).await.json()["on"],
        false,
        "a secret that no phone has shown does not count"
    );
    let known = program
        .ask(&admin, "PUT", path, json!({ "code": code_now(&secret) }))
        .await;
    assert_eq!(known.status, StatusCode::OK, "{}", known.text);
    let spare = known.json()["codes"].as_array().unwrap().clone();
    assert_eq!(spare.len(), 8);

    // The password alone only asks for the code.
    let asked = program.enter(&far(), None).await.err().unwrap();
    assert_eq!(asked.json(), json!({ "second": true }));
    // The code that made the phone known was used by that.
    let used = program
        .enter(&far(), Some(code_now(&secret)))
        .await
        .err()
        .unwrap();
    assert!(used.text.contains("o singură dată"), "{}", used.text);
    let first = spare[0].as_str().unwrap().to_lowercase();
    let inside = program
        .enter(&far(), Some(first.clone()))
        .await
        .ok()
        .unwrap();
    assert!(
        program.enter(&far(), Some(first)).await.is_err(),
        "a spare code counts once"
    );

    // Everybody who is inside is in the list, and can be shown out.
    let list = program
        .ask(&admin, "GET", "/api/sessions", Value::Null)
        .await
        .json();
    let list = list.as_array().unwrap();
    let guest = list.iter().find(|s| s["from"] == "93.184.216.34").unwrap();
    assert!(guest["inside"] == false && guest["user"] == "ADMIN" && guest["own"] == false);
    assert_eq!(list.iter().filter(|s| s["own"] == true).count(), 1);
    let path = format!("/api/sessions/{}", guest["number"]);
    assert_eq!(
        program
            .ask(&admin, "DELETE", &path, Value::Null)
            .await
            .status,
        StatusCode::OK
    );
    let out = program
        .ask(&inside, "GET", "/api/companies", Value::Null)
        .await;
    assert_eq!(out.status, StatusCode::UNAUTHORIZED);

    // It ends only with the password.
    let path = "/api/second-step";
    let wrong = program
        .ask(&admin, "DELETE", path, json!({ "password": "alta-parola" }))
        .await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    let ended = program
        .ask(&admin, "DELETE", path, json!({ "password": PASSWORD }))
        .await;
    assert_eq!(ended.status, StatusCode::OK);
    assert!(
        program.enter(&far(), None).await.is_err(),
        "and the internet is closed again"
    );
}

#[tokio::test]
async fn who_comes_through_the_proxy_does_not_sit_at_this_computer() {
    let program = Program::new(Settings {
        https: Https::Proxy,
        ..secure()
    })
    .await;
    let mut through = Browser {
        from: "127.0.0.1",
        door: Door::Proxy,
        host: NAME,
        more: Vec::new(),
    };
    let bare = program.ask(&through, "GET", "/", Value::Null).await;
    assert_eq!(bare.status, StatusCode::FORBIDDEN);
    assert!(bare.text.contains("X-Forwarded-Proto"), "{}", bare.text);
    through.more.push(("x-forwarded-proto", "https".to_owned()));
    // What the browser wrote itself stands before what the proxy added.
    through
        .more
        .push(("x-forwarded-for", "127.0.0.1, 93.184.216.34".to_owned()));
    assert_eq!(
        program.ask(&through, "GET", "/", Value::Null).await.status,
        StatusCode::OK
    );
    let refused = program.enter(&through, None).await.err().unwrap();
    assert!(refused.text.contains("pasul al doilea"), "{}", refused.text);

    let mut office = through.clone();
    office.more[1].1 = "192.168.1.20".to_owned();
    let admin = program.enter(&office, None).await.ok().unwrap();
    let stop = program
        .ask(&admin, "POST", "/api/maintenance/stop", json!({}))
        .await;
    assert!(
        stop.text.contains("numai de la calculatorul"),
        "{}",
        stop.text
    );

    // A proxy that asks at the door of this computer would make everybody look as if near.
    let mut wrong = here();
    wrong
        .more
        .push(("x-forwarded-for", "93.184.216.34".to_owned()));
    let reply = program.ask(&wrong, "GET", "/", Value::Null).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert!(
        reply.text.contains("portul ales pentru el"),
        "{}",
        reply.text
    );
}

/// In front of the proxy another one can stand, whose own address is a private one.
#[tokio::test]
async fn behind_two_proxies_a_stranger_stays_a_stranger() {
    let program = Program::new(Settings {
        https: Https::Proxy,
        ..secure()
    })
    .await;
    let admin = program.enter(&here(), None).await.ok().unwrap();
    let user = json!({ "name": "ANA", "password": PASSWORD, "rights": {} });
    let made = program.ask(&admin, "POST", "/api/users", user).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text);
    // Each text is a header of its own.
    for (named, from, inside) in [
        (vec!["192.168.1.20"], "192.168.1.20", true),
        (vec!["192.168.1.20, 10.0.0.2"], "10.0.0.2", true),
        (vec!["93.184.216.34, 10.0.0.2"], "93.184.216.34", false),
        (vec!["93.184.216.34", "10.0.0.2"], "93.184.216.34", false),
        (
            vec!["198.51.100.1, 93.184.216.34, 10.0.0.2, fd00::2"],
            "93.184.216.34",
            false,
        ),
        (vec!["127.0.0.1, 2001:db8::7"], "2001:db8::7", false),
        (vec!["necunoscut, 10.0.0.2"], "10.0.0.2", false),
        (vec!["10.0.0.2, "], "10.0.0.2", false),
        (vec!["93.184.216.34, necunoscut"], "93.184.216.34", false),
    ] {
        let mut more = vec![("x-forwarded-proto", "https".to_owned())];
        more.extend(named.iter().map(|n| ("x-forwarded-for", (*n).to_owned())));
        let who = Browser {
            from: "127.0.0.1",
            door: Door::Proxy,
            host: NAME,
            more,
        };
        let ana = program.enter_as(&who, "ANA", None).await;
        let ana = ana.unwrap_or_else(|reply| panic!("{named:?}: {}", reply.text));
        let list = program.ask(&admin, "GET", "/api/sessions", Value::Null);
        let last = list.await.json()[0].clone();
        assert_eq!(last["from"], from, "{named:?}");
        assert_eq!(last["inside"], inside, "{named:?}");
        let end = program.ask(&ana, "POST", "/api/logout", json!({})).await;
        assert_eq!(end.status, StatusCode::OK);
    }
}

#[tokio::test]
async fn the_port_without_encryption_only_sends_on_and_answers_lets_encrypt() {
    let program = Program::new(secure()).await;
    let plain = Browser {
        door: Door::Forward,
        ..far()
    };
    let sent = program
        .ask(&plain, "GET", "/api/session?a=1", Value::Null)
        .await;
    assert_eq!(sent.status, StatusCode::PERMANENT_REDIRECT);
    let place = &sent.headers[header::LOCATION];
    assert_eq!(place, "https://conta.firma.ro/api/session?a=1");
    let path = "/.well-known/acme-challenge/abc";
    assert_eq!(
        program.ask(&plain, "GET", path, Value::Null).await.status,
        StatusCode::NOT_FOUND
    );
    program.network.answers.put("abc", "abc.dovada".to_owned());
    assert_eq!(
        program.ask(&plain, "GET", path, Value::Null).await.text,
        "abc.dovada"
    );
    let other = Browser {
        host: "rau.example",
        ..plain
    };
    assert_eq!(
        program.ask(&other, "GET", "/", Value::Null).await.status,
        StatusCode::NOT_FOUND
    );
}

/// The same name leads to the program from the office and from home, and a browser keeps its
/// session on the way.
#[tokio::test]
async fn a_session_that_began_inside_does_not_follow_an_admin_into_the_internet() {
    let program = Program::new(secure()).await;
    let near = Browser {
        from: "192.168.1.20",
        ..far()
    };
    let inside = program.enter(&near, None).await.ok().unwrap();
    let at = |from: &'static str, who: &Browser| Browser {
        from,
        ..who.clone()
    };
    let home = at("93.184.216.34", &inside);
    let status = |who: Browser, path: &'static str| {
        let program = &program;
        async move { program.ask(&who, "GET", path, Value::Null).await.status }
    };
    assert_eq!(status(inside.clone(), "/api/users").await, StatusCode::OK);
    for path in [
        "/api/users",
        "/api/companies",
        "/api/second-step",
        "/api/sessions",
    ] {
        assert_eq!(
            status(home.clone(), path).await,
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
    }
    let known = program.ask(&home, "GET", "/api/session", Value::Null).await;
    assert_eq!(known.json()["user"], Value::Null, "{}", known.text);
    assert_eq!(
        status(inside.clone(), "/api/users").await,
        StatusCode::OK,
        "back at the office"
    );

    // Who is no Admin may go home with it, until he becomes one.
    let clerk = json!({ "name": "ANA", "password": PASSWORD, "rights": {} });
    let made = program.ask(&inside, "POST", "/api/users", clerk).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text);
    let login = json!({ "name": "ANA", "password": PASSWORD });
    let reply = program.ask(&far(), "POST", "/api/login", login).await;
    let mut ana = far();
    let cookie = reply.headers[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .to_owned();
    ana.more
        .push(("cookie", cookie.split(';').next().unwrap().to_owned()));
    ana.more.push((
        "x-session",
        reply.json()["proof"].as_str().unwrap().to_owned(),
    ));
    assert_eq!(status(ana.clone(), "/api/companies").await, StatusCode::OK);
    let mut raised = made.json();
    raised["admin"] = json!(true);
    raised.as_object_mut().unwrap().remove("has_password");
    let path = format!("/api/users/{}", raised["id"]);
    let saved = program.ask(&inside, "PUT", &path, raised).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
    assert_eq!(
        status(ana, "/api/companies").await,
        StatusCode::UNAUTHORIZED
    );

    // With the second step he stays in, for as long as he has it.
    let path = "/api/second-step";
    let begun = program.ask(&inside, "POST", path, json!({})).await.json();
    let secret = begun["secret"].as_str().unwrap().to_owned();
    let code = json!({ "code": code_now(&secret) });
    let spare = program.ask(&inside, "PUT", path, code).await.json()["codes"].clone();
    let spare = spare[0].as_str().unwrap().to_owned();
    assert_eq!(
        status(home.clone(), "/api/users").await,
        StatusCode::UNAUTHORIZED
    );
    let proven = program.enter(&far(), Some(spare)).await.ok().unwrap();
    assert_eq!(status(proven.clone(), "/api/users").await, StatusCode::OK);
    let own = json!({ "password": PASSWORD });
    let ended = program.ask(&inside, "DELETE", path, own).await;
    assert_eq!(ended.status, StatusCode::OK, "{}", ended.text);
    assert_eq!(status(proven, "/api/users").await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn no_address_answers_the_internet_without_encryption() {
    let program = Program::new(Settings {
        bind: Bind::All,
        names: vec![NAME.to_owned()],
        ..Settings::default()
    })
    .await;
    let asked = [
        ("GET", "/"),
        ("GET", "/api/session"),
        ("POST", "/api/login"),
        ("POST", "/api/setup"),
        ("GET", "/api/companies"),
        ("GET", "/api/v1"),
        ("GET", "/api/v1/docs"),
        ("GET", "/api/v1/openapi.json"),
        ("GET", "/api/v1/companies"),
        ("POST", "/mcp"),
        ("GET", "/nu/exista"),
    ];
    let guest = |from, host| Browser {
        from,
        door: Door::Office,
        host,
        more: Vec::new(),
    };
    for from in [
        "93.184.216.34",
        "172.32.0.1",
        "192.169.0.1",
        "11.0.0.1",
        "100.128.0.1",
        "2001:db8::1",
        "::ffff:93.184.216.34",
    ] {
        for host in ["conta.firma.ro:7340", "192.168.1.10:7340", "127.0.0.1:7340"] {
            for (method, path) in asked {
                let reply = program
                    .ask(&guest(from, host), method, path, json!({}))
                    .await;
                assert_eq!(
                    reply.status,
                    StatusCode::FORBIDDEN,
                    "{from} {host} {method} {path}"
                );
            }
        }
    }
    for from in [
        "10.1.2.3",
        "172.16.0.1",
        "192.168.1.20",
        "fd00::1",
        "::ffff:192.168.1.20",
    ] {
        let reply = program
            .ask(&guest(from, "conta.firma.ro:7340"), "GET", "/", Value::Null)
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{from}");
    }
}
