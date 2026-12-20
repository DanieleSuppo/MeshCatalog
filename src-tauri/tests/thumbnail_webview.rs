#![cfg(all(windows, target_env = "msvc"))]

#[path = "../src/thumbnail_protocol.rs"]
mod thumbnail_protocol;

use std::sync::{Arc, Mutex};

use meshcatalog_core::{
    db::Database,
    thumbs::{initialize_cache, thumbnail_relative_path, ThumbnailId},
};
use tauri::{http, Manager, WebviewUrl, WebviewWindowBuilder};
use thumbnail_protocol::{register, ThumbnailCache};

#[test]
fn registered_protocol_loads_a_webp_in_webview2_and_rejects_a_query() {
    const PAGE: &str = r#"<!doctype html><script>
      const load = (src) => new Promise((resolve) => {
        const img = new Image();
        img.onload = () => resolve(img.naturalWidth === 256 && img.naturalHeight === 256);
        img.onerror = () => resolve(false);
        img.src = src;
      });
      (async () => {
        const url = window.__TAURI_INTERNALS__.convertFileSrc('1', 'mcthumb');
        const good = await load(url);
        const bad = await load(url + '?bad=1');
        const missing = await load(window.__TAURI_INTERNALS__.convertFileSrc('2', 'mcthumb'));
        location.href = '/result/' + (good && !bad && !missing ? 'pass' : 'fail');
      })().catch(() => { location.href = '/result/fail'; });
    </script>"#;
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().canonicalize().unwrap();
    let root = initialize_cache(&data).unwrap();
    let db = Arc::new(Database::open(&data.join("catalog.db")).unwrap());
    let webp = b"RIFF$\x00\x00\x00WEBPVP8L\x18\x00\x00\x00/\xff\xc0?\x00\x07P\xa3\xde\x94\xac\xff\x01\x00E\xfa\xff\x9f\x22\xfa\x9f\xfa\xdf\x7f";
    let relative = thumbnail_relative_path(webp);
    let leaf = root.join(&relative);
    std::fs::create_dir(leaf.parent().unwrap()).unwrap();
    std::fs::write(leaf, webp).unwrap();
    db.with_writer(|conn| {
        conn.execute(
            "INSERT INTO thumbnails(cache_key,rel_webp_path,origin,width,height,created_at) VALUES
            ('test',?1,'creator_image',256,256,0),('missing',?2,'creator_image',256,256,0)",
            [&relative, &thumbnail_relative_path(b"missing")],
        )?;
        Ok(())
    })
    .unwrap();

    let mut context = tauri::generate_context!();
    let csp = context
        .config()
        .app
        .security
        .csp
        .as_ref()
        .unwrap()
        .to_string();
    context.config_mut().app.windows.clear();
    let faults = Arc::new(Mutex::new(Vec::<ThumbnailId>::new()));
    let app = register(tauri::Builder::default().any_thread(), |app, id| {
        app.state::<Arc<Mutex<Vec<ThumbnailId>>>>()
            .lock()
            .unwrap()
            .push(id);
    })
    .manage(faults.clone())
    .manage(ThumbnailCache::new(db, root))
    .register_uri_scheme_protocol("mctest", move |_, _| {
        http::Response::builder()
            .header(http::header::CONTENT_TYPE, "text/html")
            .header(http::header::CONTENT_SECURITY_POLICY, &csp)
            .body(PAGE.as_bytes())
            .unwrap()
    })
    .setup(move |app| {
        let handle = app.handle().clone();
        WebviewWindowBuilder::new(
            app,
            "protocol-test",
            WebviewUrl::External("http://mctest.localhost/".parse().unwrap()),
        )
        .visible(false)
        .data_directory(data.join("webview"))
        .on_navigation(move |uri| match uri.path() {
            "/result/pass" => {
                handle.exit(0);
                false
            }
            "/result/fail" => {
                handle.exit(1);
                false
            }
            _ => true,
        })
        .build()?;
        let handle = app.handle().clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(20));
            handle.exit(2);
        });
        Ok(())
    })
    .build(context)
    .unwrap();
    assert_eq!(
        app.run_return(|_, _| {}),
        0,
        "WebView2 thumbnail probe failed or timed out"
    );
    assert_eq!(
        *faults.lock().unwrap(),
        ["2".parse::<ThumbnailId>().unwrap()]
    );
}
