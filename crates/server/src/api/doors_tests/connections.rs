//! Real connections to this computer: how long one may be slow, and what becomes of it when its
//! door is closed.

use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use axum::middleware;
use axum::routing::{get, post};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Instant, sleep, timeout};

use super::*;
use crate::net::doors::bind;

const LONG: Duration = Duration::from_secs(30);

/// The doors of a program, with a few pages behind the guard of all of them.
struct Heard {
    network: Network,
    main: u16,
    data: tempfile::TempDir,
}

/// A port that nobody else gets, also while its door is closed for a moment: each is given once,
/// and they lie below those that the system gives to whoever asks for any.
pub(super) async fn free() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let first = 20_000 + u16::try_from(std::process::id() % 100).unwrap() * 100;
    loop {
        let port = first + NEXT.fetch_add(1, Ordering::Relaxed);
        if TcpListener::bind(("127.0.0.1", port)).await.is_ok() {
            return port;
        }
    }
}

impl Heard {
    async fn new() -> Heard {
        let data = tempfile::tempdir().unwrap();
        let place = ([127, 0, 0, 1], free().await).into();
        let listener = bind(place).await.unwrap();
        let main = listener.local_addr().unwrap().port();
        let network = Network::open(data.path(), main).unwrap();
        let doors = network.hear(listener, Door::Own).await.unwrap();
        let app = Router::new()
            .route("/", get(|| async { "pagina" }))
            .route(
                "/long",
                get(|| async {
                    sleep(Duration::from_secs(3)).await;
                    "gata"
                }),
            )
            .route(
                "/longer",
                get(|| async {
                    sleep(Duration::from_secs(16)).await;
                    "gata"
                }),
            )
            .route(
                "/user",
                get(|ConnectInfo(peer): ConnectInfo<Peer>| async move {
                    peer.work.is_of_a_user();
                    "pagina"
                }),
            )
            .route("/file", post(|body: String| async move { body }))
            .layer(middleware::from_fn_with_state(
                network.clone(),
                crate::api::guard,
            ));
        let app = app.into_make_service_with_connect_info::<Peer>();
        tokio::spawn(async move { axum::serve(doors, app).await });
        Heard {
            network,
            main,
            data,
        }
    }

    /// The door for the proxy, open on this computer.
    async fn with_proxy() -> (Heard, u16) {
        let (heard, port) = (Heard::new().await, free().await);
        let settings = Settings {
            https: Https::Proxy,
            proxy_port: port,
            ..secure()
        };
        heard.network.choose(settings).await.unwrap();
        (heard, port)
    }
}

async fn connect(port: u16) -> TcpStream {
    TcpStream::connect(("127.0.0.1", port)).await.unwrap()
}

/// What the proxy writes before the request of a browser.
const THROUGH: &str =
    "host: conta.firma.ro\r\nx-forwarded-proto: https\r\nx-forwarded-for: 192.168.1.20\r\n";

/// Asks and reads one answer. Nothing when the other side has hung up.
async fn asks(stream: &mut TcpStream, first: &str, headers: &str, body: &str) -> Option<String> {
    let length = body.len();
    let text = format!("{first} HTTP/1.1\r\n{headers}content-length: {length}\r\n\r\n{body}");
    stream.write_all(text.as_bytes()).await.ok()?;
    answer(stream).await
}

async fn answer(stream: &mut TcpStream) -> Option<String> {
    let mut said = Vec::new();
    loop {
        let mut some = [0u8; 4096];
        let read = timeout(LONG, stream.read(&mut some))
            .await
            .expect("silence");
        match read {
            Ok(0) | Err(_) => return None,
            Ok(n) => said.extend_from_slice(&some[..n]),
        }
        let text = String::from_utf8_lossy(&said).into_owned();
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let length = head
            .lines()
            .filter_map(|l| l.split_once(": "))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .map_or(0, |(_, n)| n.parse::<usize>().unwrap());
        if body.len() >= length {
            return Some(text);
        }
    }
}

fn is_ok(answer: Option<&String>) -> bool {
    answer.is_some_and(|text| text.starts_with("HTTP/1.1 200"))
}

#[tokio::test]
async fn a_connection_of_a_door_that_was_closed_is_not_served_any_more() {
    let heard = Heard::new().await;
    let port = free().await;
    let here = format!("host: 127.0.0.1:{}\r\n", heard.main);
    let mut own = connect(heard.main).await;
    assert!(is_ok(asks(&mut own, "GET /", &here, "").await.as_ref()));

    let office = Settings {
        bind: Bind::All,
        port,
        ..Settings::default()
    };
    let settings = |https_port| Settings {
        https: Https::Proxy,
        proxy_port: https_port,
        ..secure()
    };
    let beside = format!("host: 127.0.0.1:{port}\r\n");
    for (open, headers) in [(office, beside.as_str()), (settings(port), THROUGH)] {
        heard.network.choose(open).await.unwrap();
        let mut inside = connect(port).await;
        let first = asks(&mut inside, "GET /", headers, "").await;
        assert!(is_ok(first.as_ref()), "{first:?}");
        heard.network.choose(Settings::default()).await.unwrap();
        let after = asks(&mut inside, "GET /", headers, "").await;
        assert!(!is_ok(after.as_ref()), "{after:?}");
        // Not only this request: the browser has to look for the program again.
        let again = asks(&mut inside, "GET /", headers, "").await;
        assert!(again.is_none(), "{again:?}");
    }

    // Who sits at this computer notices nothing, also when one door serves both.
    let whole = Settings {
        bind: Bind::All,
        ..Settings::default()
    };
    for settings in [whole, Settings::default()] {
        heard.network.choose(settings).await.unwrap();
        let mut new = connect(heard.main).await;
        assert!(is_ok(asks(&mut own, "GET /", &here, "").await.as_ref()));
        assert!(is_ok(asks(&mut new, "GET /", &here, "").await.as_ref()));
        own = new;
    }
}

/// A letter now and then does not hold a place for ever: the whole head of a request has its
/// time, the first one of a connection and the later ones.
#[tokio::test]
async fn the_head_of_a_request_has_to_come_in_its_time() {
    let (_heard, port) = Heard::with_proxy().await;
    for asked_before in [false, true] {
        let mut slow = connect(port).await;
        if asked_before {
            assert!(is_ok(asks(&mut slow, "GET /", THROUGH, "").await.as_ref()));
        }
        slow.write_all(b"GET / HTTP/1.1\r\nx: ").await.unwrap();
        let since = Instant::now();
        let mut some = [0u8; 100];
        loop {
            let _ = slow.write_all(b"a").await;
            match timeout(Duration::from_millis(100), slow.read(&mut some)).await {
                Err(_) => assert!(since.elapsed() < LONG, "still there: {asked_before}"),
                Ok(_) => break,
            }
        }
    }
}

/// The time of the head is not the time of the work: a long answer, a slow file and a pause
/// between two requests are as before.
#[tokio::test]
async fn a_long_work_and_a_slow_file_keep_their_connection() {
    let (_heard, port) = Heard::with_proxy().await;
    let mut stream = connect(port).await;
    let long = asks(&mut stream, "GET /long", THROUGH, "").await;
    assert!(long.is_some_and(|text| text.ends_with("gata")));
    sleep(Duration::from_secs(3)).await;
    let head = format!("POST /file HTTP/1.1\r\n{THROUGH}content-length: 6\r\n\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    for letter in ["f", "i", "s", "i", "e", "r"] {
        sleep(Duration::from_millis(600)).await;
        stream.write_all(letter.as_bytes()).await.unwrap();
    }
    let sent = answer(&mut stream).await;
    assert!(sent.is_some_and(|text| text.ends_with("fisier")));
}

/// The patience is with who asks, not with the program that works.
#[tokio::test]
async fn work_longer_than_the_patience_keeps_its_connection() {
    let (_heard, port) = Heard::with_proxy().await;
    let mut stream = connect(port).await;
    let long = asks(&mut stream, "GET /longer", THROUGH, "").await;
    assert!(long.is_some_and(|text| text.ends_with("gata")));
    assert!(is_ok(
        asks(&mut stream, "GET /", THROUGH, "").await.as_ref()
    ));

    // A file of which nothing more comes is no work.
    let head = format!("POST /file HTTP/1.1\r\n{THROUGH}content-length: 6\r\n\r\nf");
    stream.write_all(head.as_bytes()).await.unwrap();
    let refused = answer(&mut stream).await;
    assert!(!is_ok(refused.as_ref()), "{refused:?}");
    assert!(refused.is_none() || answer(&mut stream).await.is_none());
}

/// Who only looked at the first page gives his place back soon, a user does not.
#[tokio::test]
async fn a_connection_without_a_session_is_not_kept_for_long() {
    let (_heard, port) = Heard::with_proxy().await;
    let (mut user, mut stranger) = (connect(port).await, connect(port).await);
    assert!(is_ok(
        asks(&mut stranger, "GET /", THROUGH, "").await.as_ref()
    ));
    assert!(is_ok(
        asks(&mut user, "GET /user", THROUGH, "").await.as_ref()
    ));
    assert!(answer(&mut stranger).await.is_none());
    assert!(is_ok(asks(&mut user, "GET /", THROUGH, "").await.as_ref()));
}

/// Settings that cannot be kept do not count until the next start only.
#[tokio::test]
async fn doors_whose_settings_cannot_be_kept_are_put_back() {
    let heard = Heard::new().await;
    let (first, second) = (free().await, free().await);
    let proxy = |port| Settings {
        https: Https::Proxy,
        proxy_port: port,
        ..secure()
    };
    heard.network.choose(proxy(first)).await.unwrap();
    // A folder in the place of the file: nothing can be written there.
    let file = heard.data.path().join("retea.json");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    std::fs::write(file.join("x"), "").unwrap();
    heard.network.choose(proxy(second)).await.unwrap_err();
    assert_eq!(heard.network.settings(), proxy(first));
    let mut stream = connect(first).await;
    assert!(is_ok(
        asks(&mut stream, "GET /", THROUGH, "").await.as_ref()
    ));
    let closed = TcpStream::connect(("127.0.0.1", second)).await;
    assert!(closed.is_err(), "the new door stands open");
}
