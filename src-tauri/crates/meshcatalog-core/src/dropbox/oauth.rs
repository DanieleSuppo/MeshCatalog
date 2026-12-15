use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use url::Url;
use zeroize::Zeroizing;

use super::{retry_request, unix_now, DropboxClient, DropboxSession};
use crate::error::IpcError;

pub const REDIRECT_URI: &str = "http://localhost:53682/callback";
const PORT: u16 = 53682;
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(180);
const POLL: Duration = Duration::from_millis(50);

#[path = "client_id_env.rs"]
mod client_id_env;

pub fn client_id() -> Result<String, IpcError> {
    let build = option_env!("MESHCATALOG_DROPBOX_CLIENT_ID");
    if cfg!(meshcatalog_dropbox_dev) {
        configured_client_id(
            true,
            std::env::var(client_id_env::KEY).ok().as_deref(),
            std::env::current_dir().ok().as_deref(),
            build,
        )
    } else {
        configured_client_id(false, None, None, build)
    }
}

fn configured_client_id(
    dev: bool,
    runtime: Option<&str>,
    cwd: Option<&std::path::Path>,
    build: Option<&str>,
) -> Result<String, IpcError> {
    if !dev {
        return resolve_client_id(None, build);
    }
    if let Ok(id) = resolve_client_id(runtime, None) {
        return Ok(id);
    }
    let local = cwd.and_then(|dir| {
        dir.ancestors()
            .take(2)
            .find_map(|parent| client_id_env::read_key(&parent.join(".env")))
    });
    resolve_client_id(local.as_deref(), build)
}

pub fn resolve_client_id(runtime: Option<&str>, build: Option<&str>) -> Result<String, IpcError> {
    runtime
        .or(build)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .ok_or(IpcError::DropboxAuthFailed)
}

pub fn authorize(
    client: &dyn DropboxClient,
    client_id: &str,
    cancel: &CancellationToken,
    launch: impl FnOnce(&Url) -> Result<(), IpcError>,
) -> Result<DropboxSession, IpcError> {
    if client_id.trim().is_empty() || cancel.is_cancelled() {
        return Err(IpcError::DropboxAuthFailed);
    }
    let listener = bind_callback().map_err(|_| IpcError::DropboxAuthFailed)?;
    listener
        .set_nonblocking(true)
        .map_err(|_| IpcError::DropboxAuthFailed)?;
    let mut random = Zeroizing::new([0u8; 64]);
    getrandom::fill(&mut *random).map_err(|_| IpcError::DropboxAuthFailed)?;
    let verifier = Zeroizing::new(URL_SAFE_NO_PAD.encode(*random));
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut state = [0; 32];
    getrandom::fill(&mut state).map_err(|_| IpcError::DropboxAuthFailed)?;
    let state = Zeroizing::new(URL_SAFE_NO_PAD.encode(state));
    let redirect = Url::parse(REDIRECT_URI).map_err(|_| IpcError::DropboxAuthFailed)?;
    let mut url = Url::parse("https://www.dropbox.com/oauth2/authorize")
        .map_err(|_| IpcError::DropboxAuthFailed)?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", client_id),
        ("redirect_uri", REDIRECT_URI),
        ("response_type", "code"),
        ("token_access_type", "offline"),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge),
        ("state", state.as_str()),
        (
            "scope",
            "account_info.read files.metadata.read files.content.read",
        ),
    ]);
    launch(&url)?;
    let (code, stream) = wait_for_callback(listener, cancel, &state)?;
    let result = (|| {
        // A code is single-use; do not retry an exchange with an ambiguous outcome.
        let token = client
            .exchange_code(&code, &verifier, &redirect)
            .map_err(IpcError::from)?;
        let refresh_token = token
            .refresh_token
            .filter(|s| !s.is_empty())
            .ok_or(IpcError::DropboxAuthFailed)?;
        if token.access_token.is_empty() || token.expires_in == 0 || cancel.is_cancelled() {
            return Err(IpcError::DropboxAuthFailed);
        }
        let account = retry_request(cancel, None, || {
            client.get_current_account(&token.access_token)
        })
        .map_err(|error| {
            if cancel.is_cancelled() {
                IpcError::DropboxAuthFailed
            } else {
                error.into()
            }
        })?;
        if account.account_id.is_empty() || account.email.is_empty() || cancel.is_cancelled() {
            return Err(IpcError::DropboxAuthFailed);
        }
        Ok(DropboxSession {
            account_id: account.account_id,
            account_email: account.email,
            access_token: token.access_token,
            refresh_token,
            expires_at_unix: unix_now().saturating_add(token.expires_in),
        })
    })();
    reply(stream, result.is_ok());
    result
}

#[cfg(not(windows))]
fn bind_callback() -> io::Result<TcpListener> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, PORT))
}

#[cfg(windows)]
fn bind_callback() -> io::Result<TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};
    use std::{net::SocketAddr, os::windows::io::AsRawSocket};
    use windows_sys::Win32::Networking::WinSock::{
        setsockopt, WSAGetLastError, SOL_SOCKET, SO_EXCLUSIVEADDRUSE,
    };

    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    let enabled: i32 = 1;
    // Windows SO_REUSEADDR can otherwise let a second process hijack the callback port.
    let result = unsafe {
        setsockopt(
            socket.as_raw_socket() as usize,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            (&enabled as *const i32).cast(),
            size_of::<i32>() as i32,
        )
    };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
    }
    socket.bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, PORT)).into())?;
    socket.listen(16)?;
    Ok(socket.into())
}

fn wait_for_callback(
    listener: TcpListener,
    cancel: &CancellationToken,
    state: &str,
) -> Result<(Zeroizing<String>, TcpStream), IpcError> {
    let deadline = Instant::now() + CALLBACK_TIMEOUT;
    while !cancel.is_cancelled() && Instant::now() < deadline {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream
                    .set_nonblocking(false)
                    .map_err(|_| IpcError::DropboxAuthFailed)?;
                stream
                    .set_read_timeout(Some(POLL))
                    .map_err(|_| IpcError::DropboxAuthFailed)?;
                let peer_deadline = deadline.min(Instant::now() + Duration::from_secs(2));
                match read_callback(&mut stream, peer_deadline, cancel, state) {
                    Callback::Code(code) => return Ok((Zeroizing::new(code), stream)),
                    Callback::Denied => {
                        reply(stream, false);
                        return Err(IpcError::DropboxAuthFailed);
                    }
                    Callback::Invalid => reply(stream, false),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(POLL),
            Err(_) => break,
        }
    }
    Err(IpcError::DropboxAuthFailed)
}

enum Callback {
    Code(String),
    Denied,
    Invalid,
}

fn read_callback(
    stream: &mut TcpStream,
    deadline: Instant,
    cancel: &CancellationToken,
    state: &str,
) -> Callback {
    let mut request = Zeroizing::new(Vec::new());
    let mut chunk = Zeroizing::new([0u8; 1024]);
    while !cancel.is_cancelled() && Instant::now() < deadline && request.len() < 8192 {
        match stream.read(&mut *chunk) {
            Ok(0) => break,
            Ok(n) => {
                request.extend_from_slice(&chunk[..n]);
                if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    if let Ok(headers) = std::str::from_utf8(&request[..end]) {
                        return parse_callback(headers, state);
                    }
                    break;
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                continue
            }
            Err(_) => break,
        }
    }
    Callback::Invalid
}

fn parse_callback(headers: &str, state: &str) -> Callback {
    let mut lines = headers.split("\r\n");
    let Some(line) = lines.next() else {
        return Callback::Invalid;
    };
    let mut parts = line.split(' ');
    let target = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some("GET"), Some(target), Some("HTTP/1.1" | "HTTP/1.0"), None) => target,
        _ => return Callback::Invalid,
    };
    let mut hosts = lines
        .filter_map(|line| line.split_once(':'))
        .filter(|(k, _)| k.eq_ignore_ascii_case("host"));
    if hosts.next().map(|(_, v)| v.trim()) != Some("localhost:53682") || hosts.next().is_some() {
        return Callback::Invalid;
    }
    let Some(("/callback", query)) = target.split_once('?') else {
        return Callback::Invalid;
    };
    let (mut code, mut received_state, mut denied) = (None, None, false);
    for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match name.as_ref() {
            "code" if code.is_none() => code = Some(value),
            "state" if received_state.is_none() => received_state = Some(value),
            "error" if !denied => denied = true,
            "code" | "state" | "error" => return Callback::Invalid,
            _ => (),
        }
    }
    if !received_state
        .is_some_and(|got| constant_time_eq::constant_time_eq(state.as_bytes(), got.as_bytes()))
    {
        return Callback::Invalid;
    }
    match (code, denied) {
        (Some(code), false) if !code.is_empty() => Callback::Code(code.into_owned()),
        (None, true) => Callback::Denied,
        _ => Callback::Invalid,
    }
}

fn reply(mut stream: TcpStream, success: bool) {
    let _ = stream.set_write_timeout(Some(POLL));
    let (status, message) = if success {
        (
            "200 OK",
            "Autorizzazione completata. Puoi chiudere questa scheda e tornare a MeshCatalog.",
        )
    } else {
        ("400 Bad Request", "Autorizzazione Dropbox non riuscita.")
    };
    let body = format!("<!doctype html><html lang=\"it\"><meta charset=\"utf-8\"><title>MeshCatalog</title><p>{message}</p></html>");
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\n{body}", body.len());
}

#[cfg(test)]
mod client_id_tests {
    use super::*;
    use std::fs;

    #[test]
    fn release_only_accepts_the_nonblank_embedded_key() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("child");
        fs::create_dir(&cwd).unwrap();
        for path in [root.path(), &cwd] {
            fs::write(path.join(".env"), "MESHCATALOG_DROPBOX_CLIENT_ID=ignore-me").unwrap();
        }
        for embedded in [Some(" fixture-A "), Some("fixture-B"), None, Some(" \t")] {
            for runtime in [None, Some("ignore-runtime")] {
                let resolved = configured_client_id(false, runtime, Some(&cwd), embedded);
                match embedded.map(str::trim).filter(|key| !key.is_empty()) {
                    Some(key) => assert_eq!(resolved.unwrap(), key),
                    None => assert!(matches!(resolved, Err(IpcError::DropboxAuthFailed))),
                }
            }
        }
    }

    #[test]
    fn debug_dotenv_matches_release_quotes_comments_and_multiline_values() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(".env");
        for (value, expected) in [
            ("bare # comment", "bare"),
            ("'single' # comment", "single"),
            (r#""fixture#literal" # comment"#, "fixture#literal"),
        ] {
            fs::write(&path, format!(
                "OTHER=\"line one\nMESHCATALOG_DROPBOX_CLIENT_ID=ignore\nend\"\nexport MESHCATALOG_DROPBOX_CLIENT_ID={value}\n"
            )).unwrap();
            assert_eq!(client_id_env::read_key(&path).as_deref(), Some(expected));
        }
        fs::write(
            &path,
            "MESHCATALOG_DROPBOX_CLIENT_ID=''\nMESHCATALOG_DROPBOX_CLIENT_ID=ambiguous",
        )
        .unwrap();
        assert_eq!(client_id_env::read_key(&path), None);
    }

    #[test]
    fn runtime_then_nearest_dotenv_then_embedded_key() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("src-tauri");
        fs::create_dir(&cwd).unwrap();
        fs::write(root.path().join(".env"), "\r\n # comment\r\nOTHER=ignored\r\n export MESHCATALOG_DROPBOX_CLIENT_ID = \"root-key\" \r\n").unwrap();
        let resolve = |runtime| configured_client_id(true, runtime, Some(&cwd), Some("embedded"));
        assert_eq!(resolve(Some(" runtime ")).unwrap(), "runtime");
        assert_eq!(resolve(Some(" \t")).unwrap(), "root-key");
        fs::write(
            cwd.join(".env"),
            "MESHCATALOG_DROPBOX_CLIENT_ID='local-key'",
        )
        .unwrap();
        assert_eq!(resolve(None).unwrap(), "local-key");
        fs::remove_file(root.path().join(".env")).unwrap();
        fs::write(cwd.join(".env"), "MESHCATALOG_DROPBOX_CLIENT_ID = '  '").unwrap();
        assert_eq!(resolve(None).unwrap(), "embedded");
        assert!(matches!(
            configured_client_id(true, Some(" "), Some(&cwd), Some(" ")),
            Err(IpcError::DropboxAuthFailed)
        ));
    }
}
