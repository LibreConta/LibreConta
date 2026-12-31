//! Who types wrong passwords from outside keeps nobody else out, and who is in stays in only
//! where he could have come in.

use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

use super::*;
use crate::api::access::Client;

const LONG: Duration = Duration::from_secs(60);

fn at(from: &str) -> Browser {
    Browser {
        from: Box::leak(from.to_owned().into_boxed_str()),
        ..far()
    }
}

impl Program {
    /// A program open to the internet, with a user who is no Admin.
    async fn with_ana() -> Program {
        let program = Program::new(secure()).await;
        let admin = program.enter(&here(), None).await.ok().unwrap();
        let user = json!({ "name": "ANA", "password": PASSWORD, "rights": {} });
        let made = program.ask(&admin, "POST", "/api/users", user).await;
        assert_eq!(made.status, StatusCode::OK, "{}", made.text);
        program
    }

    async fn types(&self, who: &Browser, name: &str, password: &str) -> StatusCode {
        let body = json!({ "name": name, "password": password });
        self.ask(who, "POST", "/api/login", body).await.status
    }

    /// Somebody who tries the name of the user from an address, beside the others.
    fn comes(self: &Arc<Self>, from: &str, password: &'static str) -> JoinHandle<StatusCode> {
        let (program, from) = (self.clone(), at(from));
        tokio::spawn(async move { program.types(&from, "ANA", password).await })
    }
}

#[tokio::test]
async fn a_stranger_does_not_keep_a_user_out_from_another_address() {
    let program = Program::with_ana().await;
    let stranger = at("198.51.100.7");
    for _ in 0..3 {
        let wrong = program.types(&stranger, "ANA", "gresit-gresit").await;
        assert_eq!(wrong, StatusCode::UNAUTHORIZED);
    }
    let waits = program.types(&stranger, "ANA", PASSWORD).await;
    assert_eq!(waits, StatusCode::TOO_MANY_REQUESTS, "the stranger waits");
    for other in [at("203.0.113.5"), here()] {
        let right = program.types(&other, "ANA", PASSWORD).await;
        assert_eq!(right, StatusCode::OK, "{}", other.from);
    }
}

#[tokio::test]
async fn one_address_gets_only_so_many_tries_whatever_names_it_invents() {
    let program = Program::with_ana().await;
    // Of the new addresses a subscriber has a whole network.
    for of in ["198.51.100.7", "2001:db8:1:1::"] {
        let mut refused = 0;
        for n in 1..=100 {
            let from = if of.contains(':') {
                at(&format!("{of}{n:x}"))
            } else {
                at(of)
            };
            let status = program
                .types(&from, &format!("NUME{n}"), "gresit-gresit")
                .await;
            refused += usize::from(status == StatusCode::TOO_MANY_REQUESTS);
        }
        assert!(
            (20..60).contains(&refused),
            "{of}: {refused} of 100 refused"
        );
    }
    let beside = program.types(&at("2001:db8:1:2::1"), "ANA", PASSWORD).await;
    assert_eq!(beside, StatusCode::OK, "another network");
    let right = program.types(&here(), "ANA", PASSWORD).await;
    assert_eq!(right, StatusCode::OK);
}

#[tokio::test]
async fn twenty_people_behind_one_address_do_not_wait_for_each_other() {
    let program = Program::with_ana().await;
    let office = at("198.51.100.7");
    for n in 1..20 {
        for _ in 0..2 {
            let name = format!("COLEG{n}");
            let status = program.types(&office, &name, "gresit-gresit").await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{name}");
        }
    }
    let right = program.types(&office, "ANA", PASSWORD).await;
    assert_eq!(right, StatusCode::OK);
}

#[tokio::test]
async fn a_name_that_is_tried_from_everywhere_waits_but_not_at_this_computer() {
    let program = Arc::new(Program::with_ana().await);
    // A browser from which she came in before.
    let own = json!({ "name": "ANA", "password": PASSWORD });
    let known = program
        .ask(&at("203.0.113.5"), "POST", "/api/login", own)
        .await;
    let device = known.json()["device"].clone();
    for n in 1..=30 {
        let from = at(&format!("198.51.100.{n}"));
        let wrong = program.types(&from, "ANA", "gresit-gresit").await;
        assert_eq!(wrong, StatusCode::UNAUTHORIZED, "{n}");
    }
    program.auth.tried_from_everywhere("ANA");
    let mut held = program.comes("203.0.113.9", PASSWORD);
    let soon = timeout(Duration::from_millis(500), &mut held).await;
    assert!(soon.is_err(), "a new browser waits, and is not refused");
    let again = json!({ "name": "ANA", "password": PASSWORD, "device": device });
    let again = program
        .ask(&at("203.0.113.5"), "POST", "/api/login", again)
        .await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.text);
    let near = program.types(&here(), "ANA", PASSWORD).await;
    assert_eq!(near, StatusCode::OK);
    assert!(!held.is_finished(), "they did not wait for it");
    assert_eq!(timeout(LONG, held).await.unwrap().unwrap(), StatusCode::OK);
}

/// The user types once and gets in, however many ask for the name beside her.
#[tokio::test]
async fn a_user_gets_in_while_strangers_try_her_name_without_end() {
    for strangers in [1, 20] {
        let program = Arc::new(Program::with_ana().await);
        program.auth.tried_from_everywhere("ANA");
        let asking: Vec<_> = (1..=strangers)
            .map(|n| {
                let (program, from) = (program.clone(), at(&format!("198.51.100.{n}")));
                tokio::spawn(async move {
                    loop {
                        program.types(&from, "ANA", "gresit-gresit").await;
                        sleep(Duration::from_millis(40)).await;
                    }
                })
            })
            .collect();
        sleep(Duration::from_secs(1)).await;
        let right = timeout(LONG, program.comes("203.0.113.9", PASSWORD)).await;
        assert_eq!(
            right.expect("a minute").unwrap(),
            StatusCode::OK,
            "{strangers} strangers"
        );
        asking.iter().for_each(tokio::task::JoinHandle::abort);
    }
}

#[tokio::test]
async fn in_the_line_of_a_name_each_address_stands_once_and_keeps_its_turn() {
    let program = Arc::new(Program::with_ana().await);
    program.auth.tried_from_everywhere("ANA");
    // Who hangs up leaves the line.
    let gone = program.comes("198.51.100.1", PASSWORD);
    sleep(Duration::from_millis(200)).await;
    assert!(!gone.is_finished());
    gone.abort();
    assert!(gone.await.unwrap_err().is_cancelled());
    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    for n in 1..=30 {
        let (program, tell) = (program.clone(), tell.clone());
        tokio::spawn(async move {
            let password = if n == 20 { PASSWORD } else { "gresit-gresit" };
            let from = at(&format!("198.51.100.{n}"));
            let _ = tell.send((n, program.types(&from, "ANA", password).await));
        });
    }
    sleep(Duration::from_millis(500)).await;
    for (from, why) in [
        ("198.51.100.1", "a second one"),
        ("203.0.113.9", "no place"),
    ] {
        let since = std::time::Instant::now();
        let refused = program.types(&at(from), "ANA", PASSWORD).await;
        assert_eq!(refused, StatusCode::TOO_MANY_REQUESTS, "{why}");
        assert!(since.elapsed() < Duration::from_secs(5), "{why}: at once");
    }
    for n in 1..=30 {
        let wanted = if n == 20 {
            StatusCode::OK
        } else {
            StatusCode::UNAUTHORIZED
        };
        let next = timeout(LONG, told.recv()).await.unwrap().unwrap();
        assert_eq!(next, (n, wanted));
    }
}

/// One stranger with a whole /48 has one place in the line.
#[tokio::test]
async fn the_networks_of_one_stranger_do_not_fill_the_line_of_a_name() {
    let program = Arc::new(Program::with_ana().await);
    program.auth.tried_from_everywhere("ANA");
    let _held: Vec<_> = (1..=60)
        .map(|n| program.comes(&format!("2001:db8:77:{n:x}::1"), "gresit-gresit"))
        .collect();
    sleep(Duration::from_millis(500)).await;
    let right = timeout(LONG, program.comes("203.0.113.9", PASSWORD)).await;
    assert_eq!(right.unwrap().unwrap(), StatusCode::OK);
}

/// Asking while the name waits is not free.
#[tokio::test]
async fn a_try_that_is_refused_counts_for_its_address() {
    let program = Arc::new(Program::with_ana().await);
    program.auth.tried_from_everywhere("ANA");
    let held = program.comes("198.51.100.7", "gresit-gresit");
    sleep(Duration::from_millis(200)).await;
    let stranger = at("198.51.100.7");
    for _ in 0..80 {
        let refused = program.types(&stranger, "ANA", "gresit-gresit").await;
        assert_eq!(refused, StatusCode::TOO_MANY_REQUESTS);
    }
    let other = program.types(&stranger, "ALTUL", "gresit-gresit").await;
    assert_eq!(other, StatusCode::TOO_MANY_REQUESTS, "no try is left");
    let beside = program
        .types(&at("198.51.100.8"), "ALTUL", "gresit-gresit")
        .await;
    assert_eq!(beside, StatusCode::UNAUTHORIZED);
    held.abort();
}

/// The memory for a password is taken by one person at a time. Strangers stand in a line of
/// their own, and it has an end.
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_full_line_of_strangers_is_refused_and_the_others_go_on() {
    let program = Arc::new(Program::with_ana().await);
    let internet = Client {
        from: "198.51.100.1".parse().unwrap(),
        inside: false,
        secure: true,
        agent: String::new(),
    };
    let held = program.auth.hold(&internet);
    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    for n in 1..=100 {
        let (program, tell) = (program.clone(), tell.clone());
        tokio::spawn(async move {
            let from = at(&format!("198.51.100.{n}"));
            let _ = tell.send(
                program
                    .types(&from, &format!("X{n}"), "gresit-gresit")
                    .await,
            );
        });
    }
    let mut first = timeout(LONG, told.recv())
        .await
        .expect("the line has no end");
    let mut refused = 0;
    let office = Browser {
        from: "192.168.1.20",
        ..far()
    };
    for who in [here(), office] {
        let right = timeout(LONG, program.types(&who, "ANA", PASSWORD)).await;
        assert_eq!(right.expect(who.from), StatusCode::OK, "{}", who.from);
    }
    drop(held);
    for left in (0..100).rev() {
        refused += usize::from(first == Some(StatusCode::TOO_MANY_REQUESTS));
        if left > 0 {
            first = timeout(LONG, told.recv()).await.unwrap();
        }
    }
    assert!(
        (50..100).contains(&refused),
        "{refused} of 100 were refused"
    );
}

/// An Admin who came in at the office without the second step does not go on from the internet.
#[tokio::test]
async fn a_session_of_an_admin_without_the_second_step_works_only_inside() {
    let program = Program::new(secure()).await;
    let office = Browser {
        from: "192.168.1.20",
        ..far()
    };
    let admin = program.enter(&office, None).await.ok().unwrap();
    let list = "/api/companies";
    let from = |place: &'static str, who: &Browser| Browser {
        from: place,
        ..who.clone()
    };
    let there = program
        .ask(&from("93.184.216.34", &admin), "GET", list, Value::Null)
        .await;
    assert_eq!(there.status, StatusCode::UNAUTHORIZED, "{}", there.text);
    let state = program
        .ask(
            &from("93.184.216.34", &admin),
            "GET",
            "/api/session",
            Value::Null,
        )
        .await;
    assert!(state.json()["user"].is_null(), "{}", state.text);
    let back = program.ask(&admin, "GET", list, Value::Null).await;
    assert_eq!(back.status, StatusCode::OK, "at the office it goes on");

    // A user who is no Admin takes the session along, and so does an Admin with the second step.
    let user = json!({ "name": "ANA", "password": PASSWORD, "rights": {} });
    let made = program.ask(&admin, "POST", "/api/users", user).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text);
    let ana = program.enter_as(&office, "ANA", None).await.ok().unwrap();
    let path = "/api/second-step";
    let begun = program.ask(&admin, "POST", path, json!({})).await.json();
    let secret = begun["secret"].as_str().unwrap();
    let known = program
        .ask(&admin, "PUT", path, json!({ "code": code_now(secret) }))
        .await;
    let spare = known.json()["codes"][0].as_str().unwrap().to_owned();
    let whole = program.enter(&office, Some(spare)).await.ok().unwrap();
    for who in [&ana, &whole] {
        let there = from("93.184.216.34", who);
        let there = program.ask(&there, "GET", list, Value::Null).await;
        assert_eq!(there.status, StatusCode::OK, "{}", there.text);
    }
}

#[tokio::test]
async fn strangers_are_not_told_the_version() {
    let program = Program::new(secure()).await;
    let office = Browser {
        from: "192.168.1.20",
        ..far()
    };
    let version = env!("CARGO_PKG_VERSION");
    for path in ["/api/session", "/api/v1", "/api/v1/openapi.json"] {
        let told = program.ask(&far(), "GET", path, Value::Null).await;
        assert_eq!(told.status, StatusCode::OK, "{path}");
        assert!(!told.text.contains(version), "{path}: {}", told.text);
        for word in ["commit", "built", "functions\""] {
            assert!(
                !told.text.contains(word) || path.ends_with("json"),
                "{path}"
            );
        }
    }
    let session = program
        .ask(&far(), "GET", "/api/session", Value::Null)
        .await;
    assert_eq!(session.json(), json!({ "setup": false, "user": null }));
    for who in [&here(), &office] {
        for path in ["/api/session", "/api/v1"] {
            let told = program.ask(who, "GET", path, Value::Null).await.json();
            assert_eq!(told["version"], version, "{path}");
        }
    }

    // Who is signed in, or has a key, is no stranger.
    let admin = program.enter(&here(), None).await.ok().unwrap();
    let user = json!({ "name": "ANA", "password": PASSWORD, "rights": {} });
    program.ask(&admin, "POST", "/api/users", user).await;
    let ana = program.enter_as(&far(), "ANA", None).await.ok().unwrap();
    let told = program.ask(&ana, "GET", "/api/session", Value::Null).await;
    assert_eq!(told.json()["version"], version);
    let key = json!({ "name": "magazin", "user": 1, "per_minute": 60, "rights": {} });
    let key = program
        .ask(&admin, "POST", "/api/automation/keys", key)
        .await;
    for (key, known) in [
        (key.json()["secret"].as_str().unwrap(), true),
        ("lc_x", false),
    ] {
        let mut shop = far();
        shop.more.push(("authorization", format!("Bearer {key}")));
        let told = program.ask(&shop, "GET", "/api/v1", Value::Null).await;
        assert_eq!(told.json()["version"] == version, known, "{}", told.text);
    }
}

/// A proxy that sends to the port of this computer makes every stranger look as if he sat here.
#[tokio::test]
async fn a_proxy_is_not_taken_for_somebody_at_this_computer() {
    let office = Settings {
        bind: Bind::All,
        ..Settings::default()
    };
    for (settings, door) in [(Settings::default(), Door::Own), (office, Door::Office)] {
        let program = Program::new(settings).await;
        let near = Browser { door, ..here() };
        for (name, value) in [
            ("x-forwarded-for", "93.184.216.34"),
            ("x-forwarded-proto", "https"),
            ("x-forwarded-host", "conta.firma.ro"),
            ("forwarded", "for=93.184.216.34"),
        ] {
            let mut through = near.clone();
            through.more.push((name, value.to_owned()));
            let reply = program.ask(&through, "GET", "/", Value::Null).await;
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{door:?} {name}");
            assert!(reply.text.contains("portul ales pentru el"), "{name}");
        }
        // A filter against viruses, or a proxy of the user himself, writes only these.
        for (name, value) in [("via", "1.1 antivirus"), ("x-real-ip", "127.0.0.1")] {
            let mut own = near.clone();
            own.more.push((name, value.to_owned()));
            let reply = program.ask(&own, "GET", "/", Value::Null).await;
            assert_eq!(reply.status, StatusCode::OK, "{door:?} {name}");
        }
        let own = program.ask(&near, "GET", "/", Value::Null).await;
        assert_eq!(own.status, StatusCode::OK);
    }
    // One that says nothing about itself is known by the name that it passes on.
    let program = Program::new(Settings::default()).await;
    let through = Browser {
        host: NAME,
        ..here()
    };
    let reply = program.ask(&through, "GET", "/", Value::Null).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert!(
        reply.text.contains("portul ales pentru el"),
        "{}",
        reply.text
    );
    // A colleague whose browser goes through a proxy of the office is still a colleague.
    let program = Program::new(Settings {
        bind: Bind::All,
        ..Settings::default()
    })
    .await;
    let colleague = Browser {
        from: "192.168.1.20",
        door: Door::Office,
        host: "192.168.1.10:7340",
        more: vec![("via", "1.1 birou".to_owned())],
    };
    let reply = program.ask(&colleague, "GET", "/", Value::Null).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
}
