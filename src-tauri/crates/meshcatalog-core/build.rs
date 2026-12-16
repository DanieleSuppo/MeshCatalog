#[path = "src/dropbox/client_id_env.rs"]
mod client_id_env;

use client_id_env::{read_key, KEY};
use std::path::Path;

fn main() {
    const DOTENV: &str = "../../../.env";
    println!("cargo:rustc-check-cfg=cfg(meshcatalog_dropbox_dev)");
    println!("cargo:rerun-if-env-changed={KEY}");
    // Cargo already fingerprints the build script by profile.
    if std::env::var("PROFILE").as_deref() != Ok("debug") {
        return;
    }
    println!("cargo:rustc-cfg=meshcatalog_dropbox_dev");
    println!("cargo:rerun-if-changed={DOTENV}");
    if std::env::var(KEY).map_or(true, |v| v.trim().is_empty()) {
        if let Some(key) = read_key(Path::new(DOTENV)) {
            println!("cargo:rustc-env={KEY}={key}");
        }
    }
}
