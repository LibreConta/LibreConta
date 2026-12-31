//! The access rules of the doors, one test each.

use axum::serve::Listener;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

/// What the program says to everybody, also before the sign-in.
const OPEN: [&str; 6] = [
    "/",
    "/app.js",
    "/api/session",
    "/api/v1",
    "/api/v1/openapi.json",
    "/mcp",
];

#[tokio::test]
async fn a_name_that_the_settings_do_not_know_is_not_answered_at_any_door() {
    let office = Settings {
        bind: Bind::All,
        names: vec![NAME.to_owned()],
        ..Settings::default()
    };
    let proxy = Settings {
        https: Https::Proxy,
        ..secure()
    };
    let by_proxy = vec![
        ("x-forwarded-proto", "https".to_owned()),
        ("x-forwarded-for", "192.168.1.20".to_owned()),
    ];
    for (settings, door, more) in [
        (secure(), Door::Own, Vec::new()),
        (office, Door::Office, Vec::new()),
        (secure(), Door::Secure, Vec::new()),
        (proxy, Door::Proxy, by_proxy),
        (secure(), Door::Forward, Vec::new()),
    ] {
        let program = Program::new(settings).await;
        let mut hosts = vec![
            "rau.example",
            "conta.firma.ro.rau.example",
            "rau.example:7340",
            "conta.firma.ro.",
            "[::1]:7340",
            "",
        ];
        if door != Door::Own && door != Door::Office {
            // There they are the names of this computer, not of the program.
            hosts.extend(["localhost", "127.0.0.1", "192.168.1.10", "contabil"]);
        }
        for host in hosts {
            let who = Browser {
                from: "127.0.0.1",
                door,
                host,
                more: more.clone(),
            };
            for path in OPEN {
                let reply = program.ask(&who, "GET", path, Value::Null).await;
                assert!(
                    matches!(reply.status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
                    "{door:?} {host} {path}: {}",
                    reply.status
                );
                assert!(!reply.text.contains("LibreConta\""), "{}", reply.text);
            }
        }
    }
}

#[tokio::test]
async fn what_a_browser_says_of_its_origin_counts_only_through_the_proxy() {
    let lies = [
        ("x-forwarded-for", "127.0.0.1".to_owned()),
        ("x-forwarded-proto", "https".to_owned()),
        ("forwarded", "for=127.0.0.1;proto=https".to_owned()),
        ("x-real-ip", "127.0.0.1".to_owned()),
    ];
    // At the secure door an Admin from the internet stays one from the internet.
    let program = Program::new(secure()).await;
    let mut liar = far();
    liar.more.extend(lies.clone());
    let refused = program.enter(&liar, None).await.err().unwrap();
    assert!(refused.text.contains("pasul al doilea"), "{}", refused.text);
    let admin = program.enter(&here(), None).await.ok().unwrap();
    let log = program
        .ask(&admin, "GET", "/api/access-log", Value::Null)
        .await;
    assert!(log.text.contains("din internet"), "{}", log.text);

    // At the door of the office the internet stays outside.
    let office = Program::new(Settings {
        bind: Bind::All,
        names: vec![NAME.to_owned()],
        ..Settings::default()
    })
    .await;
    let mut liar = Browser {
        door: Door::Office,
        ..far()
    };
    liar.more.extend(lies);
    let reply = office.ask(&liar, "GET", "/", Value::Null).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);

    // At the door of the proxy nobody else is believed, also on a connection from before.
    let program = Program::new(Settings {
        https: Https::Proxy,
        proxies: vec!["192.168.1.7".parse().unwrap()],
        ..secure()
    })
    .await;
    for (from, status) in [
        ("192.168.1.7", StatusCode::OK),
        ("192.168.1.8", StatusCode::FORBIDDEN),
        ("127.0.0.1", StatusCode::FORBIDDEN),
    ] {
        let who = Browser {
            from,
            door: Door::Proxy,
            host: NAME,
            more: vec![
                ("x-forwarded-proto", "https".to_owned()),
                ("x-forwarded-for", "192.168.1.20".to_owned()),
            ],
        };
        let reply = program.ask(&who, "GET", "/", Value::Null).await;
        assert_eq!(reply.status, status, "{from}");
    }
}

/// With real connections to this computer: the door itself lets in only the named proxy.
#[tokio::test]
async fn the_door_of_the_proxy_hangs_up_on_everybody_else() {
    for (named, heard) in [("127.0.0.1", true), ("192.0.2.1", false)] {
        let data = tempfile::tempdir().unwrap();
        let free = || async {
            let there = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            there.local_addr().unwrap().port()
        };
        let main = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let network = Network::open(data.path(), main.local_addr().unwrap().port()).unwrap();
        let mut doors = network.hear(main, Door::Own).await.unwrap();
        let port = free().await;
        let settings = Settings {
            https: Https::Proxy,
            proxies: vec![named.parse().unwrap()],
            proxy_port: port,
            ..secure()
        };
        network.choose(settings).await.unwrap();
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        if heard {
            let next = tokio::time::timeout(std::time::Duration::from_secs(20), doors.accept());
            let (_, peer) = next.await.unwrap();
            assert_eq!(peer.door, Door::Proxy);
        } else {
            let _ = stream.write_all(b"GET / HTTP/1.1\r\n\r\n").await;
            let mut said = Vec::new();
            let end = stream.read_to_end(&mut said);
            let end = tokio::time::timeout(std::time::Duration::from_secs(20), end).await;
            assert!(end.is_ok() && said.is_empty(), "it was let in");
        }
    }
}

/// Only then it keeps its place while strangers fill the door.
#[tokio::test]
async fn a_connection_is_of_a_user_once_one_was_answered_by_it() {
    let program = Program::new(secure()).await;
    let admin = program.enter(&here(), None).await.ok().unwrap();
    let user = json!({ "name": "ANA", "password": PASSWORD, "rights": {} });
    program.ask(&admin, "POST", "/api/users", user).await;
    let ana = program.enter_as(&far(), "ANA", None).await.ok().unwrap();
    let key = json!({ "name": "magazin", "user": 1, "per_minute": 60, "rights": {} });
    let key = program.ask(&admin, "POST", "/api/automation/keys", key);
    let key = key.await.json()["secret"].as_str().unwrap().to_owned();
    let with = |key: &str| {
        let mut shop = far();
        shop.more.push(("authorization", format!("Bearer {key}")));
        shop
    };
    let mut old = ana.clone();
    old.more[1].1 = "alta".to_owned();
    let login = |password| json!({ "name": "ANA", "password": password });
    for (who, method, path, body, known) in [
        (&far(), "GET", "/", Value::Null, false),
        (&far(), "GET", "/api/session", Value::Null, false),
        (&far(), "GET", "/api/companies", Value::Null, false),
        (&far(), "POST", "/api/login", login("gresit-gresit"), false),
        (&old, "GET", "/api/companies", Value::Null, false),
        (&with("lc_x"), "GET", "/api/v1", Value::Null, false),
        (
            &with("lc_x"),
            "GET",
            "/api/v1/companies",
            Value::Null,
            false,
        ),
        (&far(), "POST", "/api/login", login(PASSWORD), true),
        (&ana, "GET", "/api/session", Value::Null, true),
        (&ana, "GET", "/api/companies", Value::Null, true),
        (&with(&key), "GET", "/api/v1/companies", Value::Null, true),
    ] {
        let work = Work::default();
        let reply = program.ask_by(&work, who, method, path, body).await;
        assert_eq!(work.known(), known, "{method} {path}: {}", reply.text);
    }
}

#[tokio::test]
async fn the_door_that_sends_on_says_nothing_else() {
    let program = Program::new(secure()).await;
    let plain = Browser {
        door: Door::Forward,
        ..far()
    };
    let inside = program.enter(&here(), None).await.ok().unwrap();
    // Also with a session that is good at another door.
    let known = Browser {
        more: inside.more,
        ..plain.clone()
    };
    for who in [&plain, &known] {
        for path in OPEN.into_iter().chain(["/style.css", "/api/companies"]) {
            for method in ["GET", "POST", "PUT", "DELETE", "HEAD", "OPTIONS"] {
                let reply = program.ask(who, method, path, json!({})).await;
                let place = &reply.headers[header::LOCATION];
                assert_eq!(reply.status, StatusCode::PERMANENT_REDIRECT);
                assert_eq!(place, &format!("https://{NAME}{path}"), "{method}");
                assert!(reply.text.is_empty() && !reply.headers.contains_key("set-cookie"));
            }
        }
        for path in [
            "/.well-known/acme-challenge/",
            "/.well-known/acme-challenge/necunoscut",
            "/.well-known/acme-challenge/../../api/companies",
        ] {
            let reply = program.ask(who, "GET", path, Value::Null).await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
            assert!(reply.text.is_empty());
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn keys_and_settings_are_read_by_the_account_of_the_program_alone() {
    use std::os::unix::fs::PermissionsExt;
    let program = Program::new(secure()).await;
    let made = rcgen::generate_simple_self_signed(vec![NAME.to_owned()]).unwrap();
    let (chain, key) = (made.cert.pem(), made.signing_key.serialize_pem());
    program.network.take_files(&chain, &key).unwrap();
    let data = program._data.path();
    let mode = |path: &std::path::Path| {
        let found = std::fs::metadata(path).unwrap();
        found.permissions().mode() & 0o777
    };
    assert_eq!(mode(data), 0o700, "nobody else goes into the folder");
    assert_eq!(mode(&data.join("certificat")), 0o700);
    for name in [
        "retea.json",
        "certificat/propriu.key",
        "certificat/propriu.crt",
        "automatizari.db",
        "utilizatori.db",
    ] {
        assert_eq!(mode(&data.join(name)), 0o600, "{name}");
    }
}

/// Without `unsafe-inline` a text of the books that became HTML would still start nothing.
#[tokio::test]
async fn the_pages_allow_no_script_that_is_written_into_them() {
    let program = Program::new(secure()).await;
    for path in ["/", "/api/v1/docs", "/anaf/callback", "/api/session", "/x"] {
        let page = program.ask(&here(), "GET", path, Value::Null).await;
        let policy = page.headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        let rules: Vec<&str> = policy.split(';').map(str::trim).collect();
        assert!(rules.contains(&"default-src 'self'"), "{path}: {policy}");
        assert!(rules.contains(&"object-src 'none'") && rules.contains(&"base-uri 'none'"));
        assert!(!policy.contains("script-src") && !policy.contains("unsafe"));
        assert_eq!(page.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    }
}
