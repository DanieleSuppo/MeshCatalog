use std::fs;

use meshcatalog_core::config::{ConfigStore, IndexerSettings};

#[test]
fn config_requires_explicit_true_and_round_trips_updates() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().canonicalize().unwrap();
    let store = ConfigStore::new(&directory);
    let path = directory.join("config.json");
    assert!(!store.load().render_cloud_stl_in_ram);
    assert!(!path.exists());
    for invalid in ["{}", "{", r#"{"renderCloudStlInRam":"true"}"#] {
        fs::write(&path, invalid).unwrap();
        assert!(!store.load().render_cloud_stl_in_ram, "{invalid}");
    }
    for enabled in [true, false] {
        store
            .save(IndexerSettings {
                render_cloud_stl_in_ram: enabled,
            })
            .unwrap();
        assert_eq!(store.load().render_cloud_stl_in_ram, enabled);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&fs::read(&path).unwrap()).unwrap(),
            serde_json::json!({"renderCloudStlInRam": enabled})
        );
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
    }
}

#[test]
fn config_rejects_hardlinks_without_reading_or_overwriting_the_target() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().canonicalize().unwrap();
    let target = directory.join("other.json");
    let original = r#"{"renderCloudStlInRam":true}"#;
    fs::write(&target, original).unwrap();
    fs::hard_link(&target, directory.join("config.json")).unwrap();
    let store = ConfigStore::new(&directory);
    assert!(!store.load().render_cloud_stl_in_ram);
    assert!(store.save(IndexerSettings::default()).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), original);
    assert_eq!(
        fs::read_to_string(directory.join("config.json")).unwrap(),
        original
    );
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
}

#[cfg(unix)]
#[test]
fn config_rejects_symlinked_app_data_directory() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().canonicalize().unwrap();
    let target = directory.join("user");
    fs::create_dir(&target).unwrap();
    let alias = directory.join("app");
    std::os::unix::fs::symlink(&target, &alias).unwrap();
    let store = ConfigStore::new(&alias);
    assert!(store.save(IndexerSettings::default()).is_err());
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
}
