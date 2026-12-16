use std::{fs, path::Path, process::Command};

const KEY: &str = "MESHCATALOG_DROPBOX_CLIENT_ID";

#[test]
fn cargo_rebuilds_release_when_the_process_key_changes_or_is_removed() {
    let fixture = tempfile::tempdir().unwrap();
    let cwd = fixture.path().join("src-tauri/crates/meshcatalog-core");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"));
    fs::create_dir_all(cwd.join("src/dropbox")).unwrap();
    for path in ["build.rs", "src/dropbox/client_id_env.rs"] {
        fs::copy(source.join(path), cwd.join(path)).unwrap();
    }
    fs::write(fixture.path().join(".env"), format!("{KEY}=ignored")).unwrap();
    fs::write(
        cwd.join("Cargo.toml"),
        "[package]\nname = 'release-config-probe'\nversion = '0.0.0'\nedition = '2021'\n",
    )
    .unwrap();
    fs::write(
        cwd.join("src/main.rs"),
        format!(
            "fn main() {{ println!(\"{{}}\", option_env!(\"{KEY}\").unwrap_or(\"missing\")); }}"
        ),
    )
    .unwrap();

    for id in [Some("fixture-A"), Some("fixture-B"), None] {
        let mut cargo = Command::new(env!("CARGO"));
        cargo
            .current_dir(&cwd)
            .args(["run", "--release", "--offline", "--quiet", "--target-dir"])
            .arg(fixture.path().join("target"))
            .env_remove(KEY);
        if let Some(id) = id {
            cargo.env(KEY, id);
        }
        let run = cargo.output().unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            String::from_utf8(run.stdout).unwrap().trim(),
            id.unwrap_or("missing")
        );
    }
}

#[test]
fn build_script_only_reads_dotenv_for_the_debug_profile() {
    let fixture = tempfile::tempdir().unwrap();
    let cwd = fixture.path().join("src-tauri/crates/meshcatalog-core");
    fs::create_dir_all(&cwd).unwrap();
    fs::write(fixture.path().join(".env"), format!("{KEY}=fixture-file")).unwrap();
    let binary = fixture
        .path()
        .join(format!("build-script{}", std::env::consts::EXE_SUFFIX));
    let built = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("build.rs"))
        .args(["--edition=2021", "-o"])
        .arg(&binary)
        .output()
        .unwrap();
    assert!(built.status.success(), "{:?}", built.stderr);

    for profile in ["release", "custom", "debug"] {
        let debug = profile == "debug";
        for id in [None, Some("  "), Some("fixture-A"), Some("fixture-B")] {
            let mut command = Command::new(&binary);
            command
                .current_dir(&cwd)
                .env("PROFILE", profile)
                .env_remove(KEY);
            if let Some(id) = id {
                command.env(KEY, id);
            }
            let result = command.output().unwrap();
            assert!(result.status.success());
            let directives = String::from_utf8(result.stdout).unwrap();
            assert_eq!(
                directives.contains("rerun-if-changed=../../../.env"),
                debug,
                "{profile}"
            );
            assert_eq!(
                directives.contains("rustc-cfg=meshcatalog_dropbox_dev"),
                debug,
                "{profile}"
            );
            assert!(directives.contains("rustc-check-cfg=cfg(meshcatalog_dropbox_dev)"));
            assert!(directives.contains(&format!("rerun-if-env-changed={KEY}")));
            assert_eq!(
                directives.contains(&format!("rustc-env={KEY}=fixture-file")),
                debug && id.is_none_or(|value| value.trim().is_empty()),
                "{profile} {id:?}"
            );
            assert!(!directives.contains("fixture-A") && !directives.contains("fixture-B"));
        }
    }
}
