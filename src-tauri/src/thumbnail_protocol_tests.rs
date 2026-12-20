use super::*;

#[test]
fn request_must_be_a_plain_get_for_one_canonical_id() {
    let request = |method: &str, uri: &str, body: Vec<u8>| {
        http::Request::builder()
            .method(method)
            .uri(uri)
            .body(body)
            .unwrap()
    };
    assert!(request_id(&request("GET", "mcthumb://localhost/1", vec![])).is_some());
    for uri in [
        "/1",
        "mcthumb://elsewhere/1",
        "mcthumb://localhost:80/1",
        "mcthumb://localhost/",
        "mcthumb://localhost/01",
        "mcthumb://localhost/%31",
        "mcthumb://localhost/1?",
        "mcthumb://localhost/1?x=2",
        "mcthumb://localhost/1/2",
        "mcthumb://localhost//1",
        "mcthumb://localhost/a/../1",
        "mcthumb://localhost/9007199254740992",
    ] {
        assert!(request_id(&request("GET", uri, vec![])).is_none(), "{uri}");
    }
    assert!(request_id(&request("POST", "mcthumb://localhost/1", vec![])).is_none());
    assert!(request_id(&request("GET", "mcthumb://localhost/1", vec![0])).is_none());
}

#[test]
fn cache_faults_are_candidates_for_confirmation_but_bad_requests_are_not() {
    for err in [
        IpcError::FileNotFound,
        IpcError::CloudPlaceholderBlocked,
        IpcError::CorruptMeshOrAsset,
        IpcError::SourceUnavailable,
    ] {
        assert!(should_confirm(&err));
    }
    for err in [IpcError::InvalidPath, IpcError::InternalError] {
        assert!(!should_confirm(&err));
    }
}

#[test]
fn only_success_is_immutable_and_errors_have_no_sensitive_body() {
    let ok = response(Ok(vec![1, 2]));
    assert_eq!(ok.status(), http::StatusCode::OK);
    assert_eq!(ok.headers()[http::header::CONTENT_TYPE], "image/webp");
    assert_eq!(
        ok.headers()[http::header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    assert_eq!(ok.body(), &[1, 2]);
    for err in [
        IpcError::FileNotFound,
        IpcError::InvalidPath,
        IpcError::CloudPlaceholderBlocked,
        IpcError::CorruptMeshOrAsset,
        IpcError::InternalError,
    ] {
        let failure = response(Err(err));
        assert!(!failure.status().is_success());
        assert_eq!(failure.headers()[http::header::CACHE_CONTROL], "no-store");
        assert!(failure.body().is_empty());
    }
}
