use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use meshcatalog_core::{db::Database, thumbs::initialize_cache};

const SQLITE_FILES: [&str; 4] = [
    "catalog.db",
    "catalog.db-journal",
    "catalog.db-wal",
    "catalog.db-shm",
];

fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let app = root.join("app");
    let user = root.join("user");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&user).unwrap();
    (temp, app, user)
}

#[test]
fn startup_rejects_hard_links_without_touching_the_target() {
    for name in SQLITE_FILES {
        let (_temp, app, user) = fixture();
        let target = user.join("outside.db");
        fs::write(&target, b"").unwrap();
        let link = app.join(name);
        fs::hard_link(&target, &link).unwrap();

        assert!(Database::open(&app.join("catalog.db")).is_err(), "{name}");
        assert_eq!(fs::read(&target).unwrap(), b"", "{name}");
        assert_eq!(fs::read_dir(&app).unwrap().count(), 1, "{name}");
        fs::write(&target, b"still linked").unwrap();
        assert_eq!(fs::read(&link).unwrap(), b"still linked", "{name}");
    }
}

#[cfg(unix)]
#[test]
fn startup_rejects_symlinks_including_dangling_sidecars() {
    use std::os::unix::fs::symlink;

    for name in SQLITE_FILES {
        for target_exists in [false, true] {
            let (_temp, app, user) = fixture();
            let target = user.join("outside.db");
            if target_exists {
                fs::write(&target, b"").unwrap();
            }
            let link = app.join(name);
            symlink(&target, &link).unwrap();

            assert!(Database::open(&app.join("catalog.db")).is_err(), "{name}");
            assert_eq!(fs::read_link(&link).unwrap(), target, "{name}");
            if target_exists {
                assert_eq!(fs::read(&target).unwrap(), b"", "{name}");
            } else {
                assert!(!target.exists(), "{name}");
            }
            assert_eq!(fs::read_dir(&app).unwrap().count(), 1, "{name}");
        }
    }
}

#[cfg(unix)]
#[test]
fn startup_rejects_a_linked_app_data_ancestor() {
    use std::os::unix::fs::symlink;

    let (_temp, app, user) = fixture();
    let inner = user.join("inner");
    fs::create_dir(&inner).unwrap();
    let alias = app.join("alias");
    symlink(&user, &alias).unwrap();

    assert!(Database::open(&alias.join("inner/catalog.db")).is_err());
    assert_eq!(fs::read_dir(&inner).unwrap().count(), 0);
}

#[test]
fn startup_rejects_nonfile_sidecars_before_creating_the_database() {
    for name in &SQLITE_FILES[1..] {
        let (_temp, app, _user) = fixture();
        fs::create_dir(app.join(name)).unwrap();
        assert!(Database::open(&app.join("catalog.db")).is_err(), "{name}");
        assert_eq!(fs::read_dir(&app).unwrap().count(), 1, "{name}");
    }
}

#[test]
fn app_bootstrap_creates_only_owned_descendants() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let missing_base = root.join("missing-local-data");
    assert!(initialize_cache(&missing_base.join("MeshCatalog")).is_err());
    assert!(!missing_base.exists());

    let app = root.join("MeshCatalog");
    let cache = initialize_cache(&app).unwrap();
    assert_eq!(cache, app.join("cache/thumbs"));
    assert!(cache.is_dir());
    assert_eq!(initialize_cache(&app).unwrap(), cache);
    assert!(Database::open(&app.join("catalog.db")).is_ok());
}

#[test]
fn startup_opens_bare_filename_in_existing_safe_working_directory() {
    const CHILD: &str = "MESHCATALOG_RELATIVE_DB_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        assert!(Database::open(Path::new("catalog.db")).is_ok());
        return;
    }
    let (_temp, app, _user) = fixture();
    let result = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "startup_opens_bare_filename_in_existing_safe_working_directory",
        ])
        .env(CHILD, "1")
        .current_dir(&app)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(app.join("catalog.db").is_file());
}

#[test]
fn startup_reopens_wal_with_existing_regular_sidecars() {
    let (_temp, app, _user) = fixture();
    let path = app.join("catalog.db");
    let first = Database::open(&path).unwrap();
    first
        .with_writer(|writer| {
            writer.execute_batch(
                "CREATE TABLE wal_probe (n INTEGER); INSERT INTO wal_probe VALUES (42);",
            )?;
            Ok(())
        })
        .unwrap();
    assert!(app.join("catalog.db-wal").is_file());
    assert!(app.join("catalog.db-shm").is_file());

    let second = Database::open(&path).unwrap();
    second
        .with_reader(|reader| {
            let journal: String =
                reader.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
            assert_eq!(journal, "wal");
            let value: i64 = reader.query_row("SELECT n FROM wal_probe", [], |row| row.get(0))?;
            assert_eq!(value, 42);
            Ok(())
        })
        .unwrap();
}
