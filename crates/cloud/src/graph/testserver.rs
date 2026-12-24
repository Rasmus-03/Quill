//! A small Microsoft identity platform and Graph server for mock tests.
//!
//! It answers device code requests, token polling and refresh, Graph metadata and content.
//! Graph content answers with a `302` to a preauthenticated download URL, as Microsoft Graph
//! currently does. It is test tooling: it panics loudly when it cannot start.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

/// The file bytes the mock Graph server hands out.
pub const GRAPH_FILE_BYTES: &[u8] = b"PK\x03\x04mock-docx-bytes";
/// The default entity tag the mock Graph server reports.
pub const GRAPH_ETAG: &str = "\"etag-1\"";

/// How the mock token endpoint answers device code polls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenMode {
    /// The first poll says `authorization_pending`; the second returns tokens.
    PendingThenAuthorized,
    /// The first poll says `slow_down`; the second returns tokens.
    SlowDownThenAuthorized,
    /// The user declined the request.
    Declined,
    /// The device code expired.
    Expired,
}

struct MockState {
    mode: TokenMode,
    port: u16,
    device_polls: AtomicU64,
    metadata_calls: AtomicU64,
}

/// A running mock identity and Graph server.
pub struct MockGraph {
    /// The port it listens on.
    pub port: u16,
    /// Every request it answered, in order.
    pub requests: Arc<Mutex<Vec<String>>>,
    state: Arc<MockState>,
}

impl MockGraph {
    /// Start a server whose first token poll is pending and second returns tokens.
    pub fn start() -> Self {
        Self::start_with(TokenMode::PendingThenAuthorized)
    }

    /// Start a server with a chosen device code poll behaviour.
    pub fn start_with(mode: TokenMode) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().expect("the port").port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        let state = Arc::new(MockState {
            mode,
            port,
            device_polls: AtomicU64::new(0),
            metadata_calls: AtomicU64::new(0),
        });
        let shared = Arc::clone(&state);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let seen = Arc::clone(&seen);
                let state = Arc::clone(&shared);
                std::thread::spawn(move || handle(stream, &seen, &state));
            }
        });
        Self { port, requests, state }
    }

    /// The sign-in service base address.
    pub fn address(&self) -> String {
        format!("http://127.0.0.1:{}", self.state.port)
    }

    /// The Graph base address (with `/v1.0`).
    pub fn base_url(&self) -> String {
        format!("{}/v1.0", self.address())
    }

    /// The requests the server saw, as strings.
    pub fn seen(&self) -> Vec<String> {
        self.requests.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

type Reply = (u16, &'static str, Vec<(&'static str, String)>, Vec<u8>);

fn handle(mut stream: TcpStream, seen: &Arc<Mutex<Vec<String>>>, state: &Arc<MockState>) {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(0) => return,
            Ok(_) => head.push(byte[0]),
            Err(_) => return,
        }
    }
    let head = String::from_utf8_lossy(&head).to_string();
    let mut lines = head.lines();
    let request = lines.next().unwrap_or_default().to_string();
    let mut length = 0usize;
    for line in lines {
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0u8; length];
    if length > 0 && stream.read_exact(&mut body).is_err() {
        return;
    }
    let body = String::from_utf8_lossy(&body).to_string();
    if let Ok(mut seen) = seen.lock() {
        seen.push(format!("{request}\n{head}\n{body}"));
    }

    let (status, reason, headers, payload) = answer(&request, &body, state);
    let mut response = format!("HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n", payload.len());
    for (name, value) in headers {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str("\r\n");
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.write_all(&payload);
    let _ = stream.flush();
}

fn answer(request: &str, body: &str, state: &MockState) -> Reply {
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    let path = target.split('?').next().unwrap_or_default();
    match method {
        "POST" if path.ends_with("/oauth2/v2.0/devicecode") => device_code(),
        "POST" if path.ends_with("/oauth2/v2.0/token") => token_answer(body, state),
        "GET" if path.starts_with("/download/") => download_answer(path),
        "GET" if path == "/v1.0" || path.starts_with("/v1.0/") => graph_answer(path, state),
        _ => missing(),
    }
}

fn json_reply(status: u16, reason: &'static str, value: Value) -> Reply {
    (status, reason, vec![("Content-Type", "application/json; charset=utf-8".to_string())], value.to_string().into_bytes())
}

fn download_reply(bytes: &[u8]) -> Reply {
    (
        200,
        "OK",
        vec![("Content-Type", "application/octet-stream".to_string())],
        bytes.to_vec(),
    )
}

fn missing() -> Reply {
    json_reply(404, "Not Found", json!({"error": {"code": "itemNotFound", "message": "The resource could not be found."}}))
}

fn oauth_error(code: &str, description: &str) -> Reply {
    json_reply(400, "Bad Request", json!({"error": code, "error_description": description}))
}

fn device_code() -> Reply {
    json_reply(
        200,
        "OK",
        json!({
            "device_code": "device-code-1",
            "user_code": "ABCD-EFGH",
            "verification_uri": "https://microsoft.com/devicelogin",
            "expires_in": 900,
            "interval": 5,
            "message": "To sign in, open https://microsoft.com/devicelogin and enter ABCD-EFGH."
        }),
    )
}

fn tokens(access: &str, refresh: &str) -> Reply {
    json_reply(
        200,
        "OK",
        json!({
            "token_type": "Bearer",
            "scope": "Files.Read offline_access",
            "expires_in": 3600,
            "access_token": access,
            "refresh_token": refresh
        }),
    )
}

fn token_answer(body: &str, state: &MockState) -> Reply {
    if body.contains("grant_type=refresh_token") {
        if body.contains("refresh_token=stale") {
            return oauth_error("invalid_grant", "the refresh token is not valid");
        }
        return tokens("access-token-2", "refresh-token-2");
    }
    if body.contains("device_code") {
        if body.contains("device_code=bad") {
            return oauth_error("bad_verification_code", "the device code is not valid");
        }
        return match state.mode {
            TokenMode::Declined => oauth_error("authorization_declined", "The user declined the sign-in request."),
            TokenMode::Expired => oauth_error("expired_token", "The device code has expired."),
            TokenMode::PendingThenAuthorized | TokenMode::SlowDownThenAuthorized => {
                let poll = state.device_polls.fetch_add(1, Ordering::SeqCst);
                if poll == 0 {
                    if state.mode == TokenMode::PendingThenAuthorized {
                        oauth_error("authorization_pending", "The user has not completed sign-in yet.")
                    } else {
                        oauth_error("slow_down", "Poll less often.")
                    }
                } else {
                    tokens("access-token-1", "refresh-token-1")
                }
            }
        };
    }
    oauth_error("invalid_request", "the token request is not valid")
}

fn metadata(item_id: &str, name: &str, etag: &str) -> Reply {
    json_reply(
        200,
        "OK",
        json!({
            "id": item_id,
            "name": name,
            "size": GRAPH_FILE_BYTES.len(),
            "eTag": etag,
            "cTag": "\"ctag-1\"",
            "webUrl": "https://contoso.sharepoint.com/sites/Docs/Shared%20Documents/Thesis.docx",
            "lastModifiedDateTime": "2026-12-23T10:00:00Z",
            "createdDateTime": "2026-12-20T09:00:00Z",
            "file": {"mimeType": "application/vnd.openxmlformats-officedocument.wordprocessingml.document"},
            "parentReference": {
                "driveId": "drive-1",
                "id": "parent-1",
                "name": "Docs",
                "path": "/drive/root:/Docs"
            }
        }),
    )
}

fn download_answer(path: &str) -> Reply {
    if path.contains("/download/item-size") {
        return download_reply(&GRAPH_FILE_BYTES[..4]);
    }
    download_reply(GRAPH_FILE_BYTES)
}

fn graph_answer(path: &str, state: &MockState) -> Reply {
    let graph = path.strip_prefix("/v1.0").unwrap_or(path);
    if graph.ends_with("/content") {
        if graph.contains("/items/missing/") {
            return missing();
        }
        if graph.contains("/items/item-size/") {
            // A direct 200 answer with a truncated body and no ETag.
            return download_reply(&GRAPH_FILE_BYTES[..4]);
        }
        if graph.contains("/items/item-bad-redirect/") {
            return (302, "Found", vec![("Location", "http://evil.example/file".to_string())], Vec::new());
        }
        let item_id = graph.rsplit("/items/").next().unwrap_or_default().split('/').next().unwrap_or_default();
        let location = format!("http://127.0.0.1:{}/download/{item_id}?token=preauth-secret", state.port);
        return (302, "Found", vec![("Location", location)], Vec::new());
    }
    if let Some((_, after)) = graph.rsplit_once("/items/") {
        let item_id = after.split('/').next().unwrap_or_default();
        return match item_id {
            "missing" | "item-404" => missing(),
            "item-changing" => {
                let call = state.metadata_calls.fetch_add(1, Ordering::SeqCst) + 1;
                metadata("item-changing", "Thesis.docx", &format!("\"etag-{call}\""))
            }
            _ => metadata(item_id, "Thesis.docx", GRAPH_ETAG),
        };
    }
    if graph.contains("/root:") {
        return metadata("item-path", "Thesis 2026.docx", GRAPH_ETAG);
    }
    if graph.ends_with("/root") {
        return metadata("root-id", "Documents", GRAPH_ETAG);
    }
    missing()
}
