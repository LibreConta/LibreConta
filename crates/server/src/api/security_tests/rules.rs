//! The access rules of the sign-in, and of the screens.

use super::*;

const PHONE: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

fn login(password: &str, code: &str) -> Value {
    json!({ "name": "ADMIN", "password": password, "code": code })
}

#[tokio::test]
async fn a_code_counts_once_and_wrong_codes_wait_like_wrong_passwords() {
    let (server, _) = Server::started().await;
    let spare = ["ABCDE12345", "ABCDE67890"].map(crate::api::access::hashed);
    {
        let mut users = server.auth.users();
        let admin = users.get(1).unwrap().unwrap();
        let secret = b"12345678901234567890";
        users.set_second_step(&admin, secret, 0, &spare).unwrap();
    }
    let enter = |password: &'static str, code: String| {
        let server = &server;
        async move { server.post("/api/login", "", login(password, &code)).await }
    };
    let code = crate::api::second::code_now(PHONE);
    let first = enter(PASSWORD, code.clone()).await;
    assert!(!first.cookie.is_empty(), "{}", first.body);
    let again = enter(PASSWORD, code).await;
    assert_eq!(again.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(again.cookie.is_empty(), "the code of the phone counts once");
    let first = enter(PASSWORD, "abcde-12345".to_owned()).await;
    assert!(!first.cookie.is_empty(), "{}", first.body);
    let again = enter(PASSWORD, "abcde-12345".to_owned()).await;
    assert!(again.cookie.is_empty(), "a spare code counts once");

    // A wrong password says nothing of the second step.
    let wrong = enter("gresit-gresit", "ABCDE67890".to_owned()).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.body["error"], "Utilizator sau parolă greșită");
    let third = enter(PASSWORD, "000000x".to_owned()).await;
    assert_eq!(third.status, StatusCode::UNPROCESSABLE_ENTITY);
    let right = enter(PASSWORD, "ABCDE67890".to_owned()).await;
    assert_eq!(
        right.status,
        StatusCode::TOO_MANY_REQUESTS,
        "after three wrong ones the right one waits too"
    );
}

#[tokio::test]
async fn sessions_get_a_new_number_and_end_with_the_password_or_the_user() {
    let (server, admin) = Server::started().await;
    let user = json!({ "name": "UTIL", "rights": all_rights() });
    let (id, first) = server.user(&admin, user.clone()).await;
    let open = |cookie: String| {
        let server = &server;
        async move {
            let path = "/api/companies/0001/accounts";
            server.get(path, &cookie).await.status
        }
    };
    // A number that somebody put into the browser before the sign-in is worth nothing after it.
    let enter = json!({ "name": "UTIL", "password": PASSWORD });
    let second = server.post("/api/login", &first, enter.clone()).await;
    let second = second.cookie;
    assert_ne!(second, first);
    assert_eq!(open(second.clone()).await, StatusCode::OK);
    assert_eq!(open(first).await, StatusCode::UNAUTHORIZED);
    let planted = format!("libreconta_7340={}", "a".repeat(64));
    let third = server.post("/api/login", &planted, enter).await.cookie;
    assert!(!third.contains(&"a".repeat(64)));
    assert_eq!(open(planted).await, StatusCode::UNAUTHORIZED);

    // Every company closed, as „Blochez tot” does it: the open session gets nothing more.
    let path = format!("/api/users/{id}");
    let mut blocked = user.clone();
    blocked["denied_companies"] = json!(["0001", "0002"]);
    let saved = server.put(&path, &admin, blocked).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(open(third.clone()).await, StatusCode::FORBIDDEN);
    let mut free = user;
    free["denied_before"] = json!(["0001", "0002"]);
    let saved = server.put(&path, &admin, free.clone()).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(open(third.clone()).await, StatusCode::OK);

    // A password that an Admin gives, by either way, ends all of them.
    let password = json!({ "password": "parola-noua-1" });
    let given = server
        .put(&format!("{path}/password"), &admin, password)
        .await;
    assert_eq!(given.status, StatusCode::OK);
    for old in [second, third] {
        assert_eq!(open(old).await, StatusCode::UNAUTHORIZED);
    }
    let enter = json!({ "name": "UTIL", "password": "parola-noua-1" });
    let fourth = server.post("/api/login", "", enter).await.cookie;
    assert_eq!(open(fourth.clone()).await, StatusCode::OK);
    free["denied_before"] = json!([]);
    free["password"] = json!("parola-noua-2");
    let saved = server.put(&path, &admin, free).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(open(fourth).await, StatusCode::UNAUTHORIZED);
}

/// The pages and the scripts, with their names.
fn screens() -> Vec<(&'static str, &'static str)> {
    let pages = [
        ("index.html", include_str!("../../../ui/index.html")),
        ("api-docs.html", include_str!("../../../ui/api-docs.html")),
        (
            "anaf-return.html",
            include_str!("../../../ui/anaf-return.html"),
        ),
    ];
    let scripts = crate::api::SCRIPTS.iter().map(|(n, s)| (*n, *s));
    pages.into_iter().chain(scripts).collect()
}

/// The screens put every text into the page as text. What makes HTML out of a text has no place
/// in them; `innerHTML` and `outerHTML` are only read, for the letters.
#[test]
fn no_screen_makes_html_out_of_a_text() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    for file in std::fs::read_dir(folder).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        let shown = name.ends_with(".js") || name.ends_with(".html");
        let known = screens().iter().any(|(n, _)| *n == name);
        assert!(!shown || known, "{name} is not looked at");
    }
    let never = [
        "insertAdjacentHTML",
        "document.write",
        "createContextualFragment",
        "setHTML",
        "srcdoc",
        "text/html\")",
        "eval(",
        "new Function",
        "javascript:",
    ];
    let mut wrong = Vec::new();
    for (name, text) in screens() {
        for (at, line) in text.lines().enumerate() {
            let place = format!("{name}:{}: {}", at + 1, line.trim());
            if never.iter().any(|n| line.contains(n)) {
                wrong.push(place.clone());
            }
            for word in ["innerHTML", "outerHTML"] {
                for after in line.split(word).skip(1) {
                    let after = after.trim_start();
                    let read = after.starts_with("==") || !after.starts_with(['=', '+', ':', '"']);
                    if !read {
                        wrong.push(place.clone());
                    }
                }
            }
            // A script or an answer to an event that is written into the page itself.
            if name.ends_with(".html")
                && (line.contains("<script>") || line.contains(" on") && line.contains("=\"on"))
            {
                wrong.push(place);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Where a link takes its address from. A new one that is no fixed text needs a line here, and
/// a check of `https:` when it comes from the books.
#[test]
fn no_link_takes_its_address_from_the_books() {
    let known = [
        // Fixed addresses of ANAF, Let's Encrypt and the page of ANAF for the sign-in, which
        // the program itself makes (`spv::anaf::OAUTH`).
        ("anaf.js", "href: url, target: \"_blank\""),
        ("server.js", "href: url, target: \"_blank\""),
        ("anaf.js", "tab.location = url"),
        ("anaf.js", "window.open(\"about:blank\""),
        // Files that the page has made.
        ("saving.js", "href: URL.createObjectURL(blob)"),
    ];
    let mut wrong = Vec::new();
    for (name, text) in screens() {
        if name.ends_with(".html") {
            continue;
        }
        for (at, line) in text.lines().enumerate() {
            for word in [
                "href: ",
                ".href = ",
                ".location = ",
                "window.open(",
                "action: ",
            ] {
                for (start, _) in line.match_indices(word) {
                    let after = &line[start + word.len()..];
                    let fixed = after.starts_with("\"/") || after.starts_with("\"https://");
                    let listed = known.iter().any(|(file, what)| {
                        *file == name
                            && line
                                .match_indices(what)
                                .any(|(from, _)| from <= start && start < from + what.len())
                    });
                    if !(fixed || listed) {
                        wrong.push(format!("{name}:{}: {}", at + 1, line.trim()));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
