use std::{future::Future, io::Read, sync::OnceLock, time::Duration};

use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{
    blocking::{Client, Response},
    header::{HeaderMap, CONTENT_RANGE, RANGE, RETRY_AFTER},
    redirect::Policy,
    StatusCode,
};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use url::Url;

use super::{
    validate_range_response, DropboxAccount, DropboxClient, DropboxEntry, DropboxError,
    DropboxListPage, DropboxPath, DropboxResult, DropboxTemporaryLink, DropboxThumbnail,
    DropboxToken, RemoteRangeReader,
};
use crate::error::IpcError;

const API: &str = "https://api.dropboxapi.com/2";
const CONTENT: &str = "https://content.dropboxapi.com/2";
const TOKEN: &str = "https://api.dropboxapi.com/oauth2/token";
const MAX_JSON: u64 = 32 * 1024 * 1024;

pub struct ReqwestDropboxClient {
    http: Client,
    content: reqwest::Client,
    client_id: Option<String>,
}

impl ReqwestDropboxClient {
    pub fn new(client_id: Option<String>) -> Result<Self, IpcError> {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(30))
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| IpcError::DropboxNetworkError)?;
        let content = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| IpcError::DropboxNetworkError)?;
        Ok(Self {
            http,
            content,
            client_id,
        })
    }

    fn token(&self, params: &[(&str, &str)], exchange: bool) -> DropboxResult<DropboxToken> {
        let client_id = self
            .client_id
            .as_deref()
            .ok_or(IpcError::DropboxAuthFailed)?;
        let mut form = params.to_vec();
        form.push(("client_id", client_id));
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(form)
            .finish();
        let response = self
            .http
            .post(TOKEN)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .map_err(network)?;
        let response = checked(response, exchange)?;
        let wire: WireToken = decode(response, 128 * 1024)?;
        Ok(DropboxToken {
            access_token: wire.access_token,
            refresh_token: wire.refresh_token,
            expires_in: wire.expires_in,
        })
    }

    fn rpc<T: DeserializeOwned>(&self, route: &str, access: &str, args: Value) -> DropboxResult<T> {
        let response = self
            .http
            .post(format!("{API}/{route}"))
            .bearer_auth(access)
            .json(&args)
            .send()
            .map_err(network)?;
        decode(checked(response, false)?, MAX_JSON)
    }
}

impl DropboxClient for ReqwestDropboxClient {
    fn open_range(
        &self,
        link: Url,
        len: u64,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn RemoteRangeReader>, IpcError> {
        if !is_temporary_link(&link) {
            return Err(IpcError::RemoteRangeUnsupported);
        }
        Ok(Box::new(HttpRangeReader {
            http: self.content.clone(),
            link,
            len,
            cancel: cancel.clone(),
        }))
    }
    fn exchange_code(
        &self,
        code: &str,
        verifier: &str,
        redirect: &Url,
    ) -> DropboxResult<DropboxToken> {
        self.token(
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("code_verifier", verifier),
                ("redirect_uri", redirect.as_str()),
            ],
            true,
        )
    }

    fn refresh_token(&self, refresh: &str) -> DropboxResult<DropboxToken> {
        self.token(
            &[("grant_type", "refresh_token"), ("refresh_token", refresh)],
            false,
        )
    }

    fn revoke_token(&self, access: &str) -> DropboxResult<()> {
        checked(
            self.http
                .post(format!("{API}/auth/token/revoke"))
                .bearer_auth(access)
                .send()
                .map_err(network)?,
            false,
        )?;
        Ok(())
    }

    fn get_current_account(&self, access: &str) -> DropboxResult<DropboxAccount> {
        let account: WireAccount = self.rpc("users/get_current_account", access, Value::Null)?;
        Ok(DropboxAccount {
            account_id: account.account_id,
            email: account.email,
        })
    }

    fn list_folder(
        &self,
        access: &str,
        path: &str,
        recursive: bool,
        include_deleted: bool,
        limit: u32,
    ) -> DropboxResult<DropboxListPage> {
        let page: WirePage = self.rpc("files/list_folder", access, json!({"path":path,"recursive":recursive,"include_deleted":include_deleted,"limit":limit}))?;
        page.try_into()
    }

    fn list_folder_continue(&self, access: &str, cursor: &str) -> DropboxResult<DropboxListPage> {
        let page: WirePage = self.rpc(
            "files/list_folder/continue",
            access,
            json!({"cursor":cursor}),
        )?;
        page.try_into()
    }

    fn get_temporary_link(&self, access: &str, path: &str) -> DropboxResult<DropboxTemporaryLink> {
        #[derive(Deserialize)]
        struct Metadata {
            rev: String,
            size: u64,
        }
        #[derive(Deserialize)]
        struct Link {
            link: String,
            metadata: Metadata,
        }
        let Link { link, metadata } =
            self.rpc("files/get_temporary_link", access, json!({"path":path}))?;
        let url = Url::parse(&link)
            .ok()
            .filter(is_temporary_link)
            .ok_or(IpcError::RemoteRangeUnsupported)?;
        Ok(DropboxTemporaryLink {
            url,
            revision: metadata.rev,
            size: metadata.size,
        })
    }

    fn get_thumbnail_batch(
        &self,
        access: &str,
        paths: &[String],
    ) -> DropboxResult<Vec<DropboxThumbnail>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        if paths.len() > 25 {
            return Err(IpcError::InvalidPath.into());
        }
        #[derive(Deserialize)]
        struct Batch {
            entries: Vec<Thumbnail>,
        }
        #[derive(Deserialize)]
        #[serde(tag = ".tag", rename_all = "snake_case")]
        enum Thumbnail {
            Success {
                metadata: WirePath,
                thumbnail: String,
            },
            Failure {},
        }
        let args: Vec<_> = paths.iter().map(|path| json!({"path":path,"format":"jpeg","size":"w256h256","mode":"fitone_bestfit"})).collect();
        let response = self
            .http
            .post(format!("{CONTENT}/files/get_thumbnail_batch"))
            .bearer_auth(access)
            .json(&json!({"entries":args}))
            .send()
            .map_err(network)?;
        let batch: Batch = decode(checked(response, false)?, MAX_JSON)?;
        batch
            .entries
            .into_iter()
            .filter_map(|entry| match entry {
                Thumbnail::Success {
                    metadata,
                    thumbnail,
                } => Some(
                    STANDARD
                        .decode(thumbnail)
                        .map(|bytes| DropboxThumbnail {
                            path_normalized: metadata.path_lower,
                            bytes,
                        })
                        .map_err(|_| IpcError::CorruptMeshOrAsset.into()),
                ),
                Thumbnail::Failure {} => None,
            })
            .collect()
    }

    fn download(
        &self,
        access: &str,
        path: &str,
        max_bytes: u64,
        cancel: &CancellationToken,
    ) -> DropboxResult<Vec<u8>> {
        self.download_inner(access, path, max_bytes, cancel, None)
    }

    fn download_with_progress(
        &self,
        access: &str,
        path: &str,
        max_bytes: u64,
        cancel: &CancellationToken,
        on_progress: &(dyn Fn(u64) + Send + Sync),
    ) -> DropboxResult<Vec<u8>> {
        self.download_inner(access, path, max_bytes, cancel, Some(on_progress))
    }
}

impl ReqwestDropboxClient {
    fn download_inner(
        &self,
        access: &str,
        path: &str,
        max_bytes: u64,
        cancel: &CancellationToken,
        on_progress: Option<&(dyn Fn(u64) + Send + Sync)>,
    ) -> DropboxResult<Vec<u8>> {
        if cancel.is_cancelled() {
            return Err(DropboxError::Cancelled);
        }
        // Dropbox requires non-ASCII JSON header characters to be escaped.
        let mut arg = String::new();
        for c in json!({"path":path}).to_string().chars() {
            if c.is_ascii() {
                arg.push(c);
            } else {
                use std::fmt::Write;
                for unit in c.encode_utf16(&mut [0; 2]) {
                    write!(&mut arg, "\\u{unit:04x}").map_err(|_| IpcError::InternalError)?;
                }
            }
        }
        cancellable_content(cancel, async {
            let response = content_step(
                self.content
                    .post(format!("{CONTENT}/files/download"))
                    .bearer_auth(access)
                    .header("Dropbox-API-Arg", arg)
                    .send(),
            )
            .await?;
            let status = response.status();
            match status.as_u16() {
                200..=299 => {
                    read_content(response, max_bytes, on_progress.is_some(), on_progress).await
                }
                429 | 500..=599 => Err(status_error(status, response.headers())),
                _ => {
                    let body = zeroize::Zeroizing::new(
                        read_content(response, 32 * 1024, false, None)
                            .await
                            .unwrap_or_default(),
                    );
                    Err(response_error(
                        status.as_u16(),
                        serde_json::from_slice(&body).unwrap_or_default(),
                        false,
                    ))
                }
            }
        })
    }
}

// Keep a shared reactor for the sync trait. Cancelling drops the in-flight response,
// including when no further bytes arrive; a blocking Read cannot observe the token.
fn cancellable_content<T>(
    cancel: &CancellationToken,
    future: impl Future<Output = DropboxResult<T>>,
) -> DropboxResult<T> {
    static RUNTIME: OnceLock<Result<tokio::runtime::Runtime, std::io::Error>> = OnceLock::new();
    let runtime = RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
        })
        .as_ref()
        .map_err(|_| IpcError::InternalError)?;
    runtime
        .block_on(cancel.run_until_cancelled(future))
        .unwrap_or(Err(DropboxError::Cancelled))
}

pub struct HttpRangeReader {
    http: reqwest::Client,
    link: Url,
    len: u64,
    cancel: CancellationToken,
}

impl RemoteRangeReader for HttpRangeReader {
    fn content_len(&self) -> u64 {
        self.len
    }

    fn read_range(&self, start: u64, end: u64) -> Result<Vec<u8>, IpcError> {
        if start > end || end >= self.len {
            return Err(IpcError::RemoteRangeUnsupported);
        }
        // Never retry a Range after a response may have consumed part of the archive budget.
        cancellable_content(&self.cancel, async {
            let response = content_step(
                self.http
                    .get(self.link.clone())
                    .header(RANGE, format!("bytes={start}-{end}"))
                    .send(),
            )
            .await?;
            let status = response.status();
            if matches!(status.as_u16(), 429 | 500..=599) {
                return Err(status_error(status, response.headers()));
            }
            if status != StatusCode::PARTIAL_CONTENT {
                return Err(IpcError::RemoteRangeUnsupported.into());
            }
            let length = validate_range_response(
                self.len,
                start,
                end,
                status.as_u16(),
                response
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok()),
            )?;
            if response.content_length().is_some_and(|got| got != length) {
                return Err(IpcError::RemoteRangeUnsupported.into());
            }
            let bytes = read_content(response, length, true, None)
                .await
                .map_err(|error| {
                    if matches!(error, DropboxError::Ipc(IpcError::CorruptMeshOrAsset)) {
                        IpcError::RemoteRangeUnsupported.into()
                    } else {
                        error
                    }
                })?;
            Ok(bytes)
        })
        .map_err(Into::into)
    }
}

fn is_temporary_link(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.host_str().is_some_and(|host| {
            host == "dropboxusercontent.com" || host.ends_with(".dropboxusercontent.com")
        })
}

fn network(_: reqwest::Error) -> DropboxError {
    DropboxError::Unavailable(None)
}

fn status_error(status: StatusCode, headers: &HeaderMap) -> DropboxError {
    let delay = headers
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_secs);
    if status == StatusCode::TOO_MANY_REQUESTS {
        DropboxError::RateLimited(delay)
    } else {
        DropboxError::Unavailable(delay)
    }
}

fn checked(response: Response, exchange: bool) -> DropboxResult<Response> {
    let status = response.status().as_u16();
    match status {
        200..=299 => return Ok(response),
        429 | 500..=599 => return Err(status_error(response.status(), response.headers())),
        _ => (),
    }
    Err(response_error(
        status,
        decode(response, 32 * 1024).unwrap_or_default(),
        exchange,
    ))
}

fn response_error(status: u16, body: Value, exchange: bool) -> DropboxError {
    let tag = body.pointer("/error/.tag").and_then(Value::as_str);
    match (status, tag, body.get("error").and_then(Value::as_str)) {
        (400, _, Some("invalid_grant")) if !exchange => DropboxError::InvalidGrant,
        (409, Some("reset"), _) => DropboxError::CursorReset,
        (409, Some("not_found"), _) => IpcError::FileNotFound.into(),
        (409, Some("path"), _)
            if body.pointer("/error/path/.tag").and_then(Value::as_str) == Some("not_found") =>
        {
            IpcError::FileNotFound.into()
        }
        (401, Some("expired_access_token"), _) if !exchange => DropboxError::ExpiredAccessToken,
        (401, _, _) if !exchange => IpcError::DropboxAuthRequired.into(),
        _ if exchange => IpcError::DropboxAuthFailed.into(),
        _ => IpcError::DropboxNetworkError.into(),
    }
}

// Bound each wait, not the total lifetime of a progressing download.
async fn content_step<T>(step: impl Future<Output = reqwest::Result<T>>) -> DropboxResult<T> {
    tokio::time::timeout(Duration::from_secs(30), step)
        .await
        .map_err(|_| DropboxError::Unavailable(None))?
        .map_err(network)
}

async fn read_content(
    mut response: reqwest::Response,
    max: u64,
    exact: bool,
    on_progress: Option<&(dyn Fn(u64) + Send + Sync)>,
) -> DropboxResult<Vec<u8>> {
    let invalid_length = if exact {
        IpcError::CorruptMeshOrAsset
    } else {
        IpcError::MeshTooLargeBlocked
    };
    let advertised = response.content_length();
    if advertised.is_some_and(|length| length > max || (exact && length != max)) {
        return Err(invalid_length.into());
    }
    if exact && max > isize::MAX as u64 {
        return Err(IpcError::MeshTooLargeBlocked.into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = content_step(response.chunk()).await? {
        if chunk.len() as u64 > max - bytes.len() as u64 {
            return Err(invalid_length.into());
        }
        bytes
            .try_reserve(chunk.len())
            .map_err(|_| IpcError::MeshTooLargeBlocked)?;
        bytes.extend_from_slice(&chunk);
        if let Some(cb) = on_progress {
            cb(bytes.len() as u64);
        }
        // A Content-Length delimits the HTTP body. Chunked bodies must reach their terminator.
        if exact && advertised == Some(bytes.len() as u64) {
            break;
        }
    }
    if exact && bytes.len() as u64 != max {
        return Err(invalid_length.into());
    }
    Ok(bytes)
}

fn read_body(mut response: Response, max: u64) -> DropboxResult<Vec<u8>> {
    if response.content_length().is_some_and(|length| length > max) {
        return Err(IpcError::MeshTooLargeBlocked.into());
    }
    let mut bytes = Vec::new();
    let mut chunk = [0; 64 * 1024];
    loop {
        let limit = (max.saturating_sub(bytes.len() as u64).saturating_add(1))
            .min(chunk.len() as u64) as usize;
        let n = response
            .read(&mut chunk[..limit])
            .map_err(|_| DropboxError::Unavailable(None))?;
        if n == 0 {
            return Ok(bytes);
        }
        if n as u64 > max - bytes.len() as u64 {
            return Err(IpcError::MeshTooLargeBlocked.into());
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
}

fn decode<T: DeserializeOwned>(response: Response, max: u64) -> DropboxResult<T> {
    let body = zeroize::Zeroizing::new(read_body(response, max)?);
    serde_json::from_slice(&body).map_err(|_| IpcError::DropboxNetworkError.into())
}

#[derive(Deserialize)]
struct WireToken {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
}
#[derive(Deserialize)]
struct WireAccount {
    account_id: String,
    email: String,
}
#[derive(Deserialize)]
struct WirePage {
    entries: Vec<WireEntry>,
    cursor: String,
    has_more: bool,
}
#[derive(Deserialize)]
struct WirePath {
    name: String,
    path_display: String,
    path_lower: String,
}
#[derive(Deserialize)]
#[serde(tag = ".tag", rename_all = "snake_case")]
enum WireEntry {
    Folder {
        #[serde(flatten)]
        path: WirePath,
    },
    File {
        #[serde(flatten)]
        path: WirePath,
        size: u64,
        content_hash: Option<String>,
        rev: String,
        server_modified: String,
    },
    Deleted {
        #[serde(flatten)]
        path: WirePath,
    },
}

impl From<WirePath> for DropboxPath {
    fn from(path: WirePath) -> Self {
        Self {
            name: path.name,
            path_display: path.path_display,
            path_normalized: path.path_lower,
        }
    }
}

impl TryFrom<WirePage> for DropboxListPage {
    type Error = DropboxError;
    fn try_from(page: WirePage) -> DropboxResult<Self> {
        if page.cursor.is_empty() {
            return Err(IpcError::DropboxNetworkError.into());
        }
        let entries = page
            .entries
            .into_iter()
            .map(|entry| match entry {
                WireEntry::Folder { path } => DropboxEntry::Folder(path.into()),
                WireEntry::Deleted { path } => DropboxEntry::Deleted(path.into()),
                WireEntry::File {
                    path,
                    size,
                    content_hash,
                    rev,
                    server_modified,
                } => DropboxEntry::File {
                    path: path.into(),
                    size_bytes: size,
                    content_hash,
                    rev,
                    modified_at_unix: time::OffsetDateTime::parse(
                        &server_modified,
                        &time::format_description::well_known::Rfc3339,
                    )
                    .ok()
                    .map(|v| v.unix_timestamp()),
                },
            })
            .collect();
        Ok(Self {
            entries,
            cursor: page.cursor,
            has_more: page.has_more,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    #[test]
    fn conflict_not_found_is_terminal_without_retry() {
        let cancel = CancellationToken::new();
        for error in [
            json!({".tag": "path", "path": {".tag": "not_found"}}),
            json!({".tag": "not_found"}),
        ] {
            let mut attempts = 0;
            let result = crate::dropbox::retry_request::<()>(&cancel, None, || {
                attempts += 1;
                Err(response_error(409, json!({"error": error}), false))
            });
            assert_eq!(attempts, 1);
            assert!(matches!(
                result,
                Err(DropboxError::Ipc(IpcError::FileNotFound))
            ));
        }
        assert!(matches!(
            response_error(409, json!({"error": {".tag": "reset"}}), false),
            DropboxError::CursorReset
        ));
    }

    // Real time, real HTTP transport: keep this out of the fast suite.
    #[test]
    #[ignore = "takes longer than the 30 s idle deadline"]
    fn active_range_outlives_the_idle_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let range = HttpRangeReader {
            http: ReqwestDropboxClient::new(None).unwrap().content,
            link: Url::parse(&format!(
                "http://{}/content",
                listener.local_addr().unwrap()
            ))
            .unwrap(),
            len: 3,
            cancel: CancellationToken::new(),
        };
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let (mut peer, _) = listener.accept().unwrap();
                peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                for line in BufReader::new(&mut peer).lines() {
                    if line.unwrap().is_empty() { break; }
                }
                peer.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-2/3\r\nContent-Length: 3\r\n\r\na").unwrap();
                for byte in b"bc" {
                    std::thread::sleep(Duration::from_secs(16));
                    peer.write_all(&[*byte]).unwrap();
                }
            });
            assert_eq!(range.read_range(0, 2).unwrap(), b"abc");
            server.join().unwrap();
        });
    }

    #[test]
    fn cancelling_range_closes_stalled_body_without_waiting_for_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let link = Url::parse(&format!(
            "http://{}/content",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let cancel = CancellationToken::new();
        let range = HttpRangeReader {
            http: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
            link,
            len: 10,
            cancel: cancel.clone(),
        };
        let (body_started, ready) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let (mut peer, _) = listener.accept().unwrap();
                peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let _ = BufReader::new(&mut peer).lines().map(Result::unwrap).take_while(|line| !line.is_empty()).count();
                peer.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 2-5/10\r\nContent-Length: 4\r\n\r\nc").unwrap();
                body_started.send(()).unwrap();
                assert_eq!(peer.read(&mut [0]).expect("cancel should close the stalled connection"), 0);
            });
            let worker = scope.spawn(|| range.read_range(2, 5));
            ready.recv_timeout(Duration::from_secs(3)).unwrap();
            // Let the reader enter its next body read after consuming the first byte.
            std::thread::sleep(Duration::from_millis(100));
            cancel.cancel();
            assert!(matches!(
                worker.join().unwrap(),
                Err(IpcError::InternalError)
            ));
            server.join().unwrap();
        });
    }

    #[test]
    fn range_transport_rejects_full_response_and_reads_exact_partial_payload() {
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        for (response, expected) in [
            ("HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n", None),
            ("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 2-5/10\r\nContent-Length: 4\r\nConnection: close\r\n\r\ncdef", Some(&b"cdef"[..])),
            ("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 2-5/10\r\nTransfer-Encoding: chunked\r\n\r\n4\r\ncdef\r\n0\r\n\r\n", Some(&b"cdef"[..])),
            ("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 2-5/10\r\nTransfer-Encoding: chunked\r\n\r\n3\r\ncde\r\n0\r\n\r\n", None),
            ("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 2-5/10\r\nTransfer-Encoding: chunked\r\n\r\n4\r\ncdef\r\n1\r\nx\r\n0\r\n\r\n", None),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let link = Url::parse(&format!("http://{}/content", listener.local_addr().unwrap())).unwrap();
            let range = HttpRangeReader { http: http.clone(), link, len: 10, cancel: CancellationToken::new() };
            std::thread::scope(|scope| {
                let worker = scope.spawn(|| {
                    let (mut peer, _) = listener.accept().unwrap();
                    peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                    let request = BufReader::new(&mut peer).lines().map(Result::unwrap).take_while(|line| !line.is_empty()).collect::<Vec<_>>();
                    assert!(request.iter().any(|line| line.eq_ignore_ascii_case("Range: bytes=2-5")));
                    peer.write_all(response.as_bytes()).unwrap();
                    let mut byte = [0];
                    // For a full response keep the socket open without a body: the client must drop it.
                    if response.starts_with("HTTP/1.1 200") {
                        assert_eq!(peer.read(&mut byte).unwrap(), 0);
                    }
                });
                let result = range.read_range(2, 5);
                match expected {
                    Some(bytes) => assert_eq!(result.unwrap(), bytes),
                    None => assert!(matches!(result, Err(IpcError::RemoteRangeUnsupported))),
                }
                worker.join().unwrap();
            });
        }
    }
}
