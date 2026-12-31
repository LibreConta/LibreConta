//! A user is saved with the password and the rights together, or not at all, also when the last
//! write of it fails, as on a full disk.
#![allow(clippy::unwrap_used)]

use libreconta_core::users::{Rights, User, Users};
use rusqlite::Connection;

fn colleague(name: &str, all: bool) -> User {
    User {
        name: name.into(),
        rights: Rights {
            add: true,
            modify: all,
            delete: all,
            ..Rights::default()
        },
        ..User::default()
    }
}

#[test]
fn a_user_whose_last_write_fails_is_not_changed() {
    let folder = tempfile::tempdir().unwrap();
    let mut users = Users::open(folder.path()).unwrap();
    users.create_admin("parola-admin").unwrap();
    let made = users
        .save_whole("ADMIN", None, &colleague("COLEG", false), Some("veche"))
        .unwrap();
    let all = |users: &Users| {
        let hashes = ["COLEG", "ALTUL"].map(|n| users.credentials(n).unwrap().and_then(|c| c.1));
        (format!("{:?}", users.list().unwrap()), hashes)
    };
    let before = all(&users);
    assert_eq!(before.1, [Some("veche".to_owned()), None]);
    let file = Connection::open(folder.path().join("utilizatori.db")).unwrap();
    // Each write in its turn: the user, its rights, the password, the note about them.
    for (table, event, when) in [
        ("user", "UPDATE OF password", ""),
        ("user", "UPDATE OF can_add", ""),
        ("user", "INSERT", ""),
        (
            "access_log",
            "INSERT",
            "WHEN NEW.action = 'salvare utilizator'",
        ),
        (
            "access_log",
            "INSERT",
            "WHEN NEW.action = 'schimbare parolă'",
        ),
    ] {
        file.execute_batch(&format!(
            "CREATE TRIGGER full_disk BEFORE {event} ON {table} {when}
             BEGIN SELECT RAISE(ABORT, 'plin'); END;"
        ))
        .unwrap();
        let mut failed = 0;
        let changed = colleague("COLEG", true);
        failed += usize::from(
            users
                .save_whole("ADMIN", Some(made.id), &changed, Some("nouă"))
                .is_err(),
        );
        let fresh = colleague("ALTUL", true);
        failed += usize::from(
            users
                .save_whole("ADMIN", None, &fresh, Some("nouă"))
                .is_err(),
        );
        file.execute_batch("DROP TRIGGER full_disk").unwrap();
        assert!(failed > 0, "{event} {when}");
        if failed == 2 {
            assert_eq!(all(&users), before, "{event} on {table} {when}");
        } else {
            // One of the two does not use this write; it is whole then, and is put back.
            let (_, [own, other]) = all(&users);
            let rights = users
                .list()
                .unwrap()
                .iter()
                .find(|u| u.name == "COLEG")
                .unwrap()
                .rights;
            assert_eq!(
                own.as_deref() == Some("nouă"),
                rights.delete,
                "{event} on {table}"
            );
            assert_eq!(
                other.is_some(),
                users.list().unwrap().iter().any(|u| u.name == "ALTUL")
            );
            for user in users.list().unwrap().iter().filter(|u| u.name == "ALTUL") {
                users.delete("ADMIN", user.id).unwrap();
            }
            users
                .save_whole(
                    "ADMIN",
                    Some(made.id),
                    &colleague("COLEG", false),
                    Some("veche"),
                )
                .unwrap();
            assert_eq!(all(&users), before);
        }
    }
    let saved = users
        .save_whole(
            "ADMIN",
            Some(made.id),
            &colleague("COLEG", true),
            Some("nouă"),
        )
        .unwrap();
    assert!(saved.rights.delete);
    assert_eq!(all(&users).1[0].as_deref(), Some("nouă"));
}
