#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::graph::GraphClient;
use crate::graph::probe::report::{PROTOCOL_NAME, RunReport};
use crate::graph::probe::run::{ItemSelector, RunConfig, RunUi, run_probe};

#[derive(Clone)]
struct DocState {
    etag: String,
    content: Vec<u8>,
    name: String,
}

#[derive(Clone)]
struct SessionState {
    url: String,
    defer_commit: bool,
    uploaded: Option<Vec<u8>>,
}

struct MockInner {
    doc: DocState,
    sessions: Vec<SessionState>,
    versions: Vec<(String, u64)>,
    next_session: u64,
    next_version: u64,
    create_session_failure: Option<(u16, &'static str, &'static str, &'static str)>,
    invalid_upload_url: bool,
}

struct MockProbe {
    port: u16,
    inner: Arc<Mutex<MockInner>>,
    requests: Arc<Mutex<Vec<String>>>,
}

impl MockProbe {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().expect("the port").port();
        let inner = Arc::new(Mutex::new(MockInner {
            doc: DocState { etag: "\"etag-1\"".into(), content: b"baseline-word-docx-bytes".to_vec(), name: "Thesis.docx".into() },
            sessions: Vec::new(),
            versions: vec![("v1".into(), 25)],
            next_session: 1,
            next_version: 2,
            create_session_failure: None,
            invalid_upload_url: false,
        }));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::clone(&inner);
        let seen = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let inner = Arc::clone(&shared);
                let seen = Arc::clone(&seen);
                std::thread::spawn(move || handle(stream, &inner, &seen));
            }
        });
        Self { port, inner, requests }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1.0", self.port)
    }

    fn set_doc(&self, etag: &str, content: &[u8]) {
        let mut inner = self.inner.lock().unwrap();
        inner.doc.etag = etag.to_string();
        inner.doc.content = content.to_vec();
        let id = format!("v{}", inner.next_version);
        inner.next_version += 1;
        inner.versions.push((id, content.len() as u64));
    }

    fn doc(&self) -> (String, Vec<u8>) {
        let inner = self.inner.lock().unwrap();
        (inner.doc.etag.clone(), inner.doc.content.clone())
    }

    fn set_initial_doc(&self, etag: &str, content: &[u8]) {
        let mut inner = self.inner.lock().unwrap();
        inner.doc.etag = etag.to_string();
        inner.doc.content = content.to_vec();
        inner.versions = vec![("v1".into(), content.len() as u64)];
        inner.next_version = 2;
        inner.next_session = 1;
        inner.sessions.clear();
    }

    fn fail_create_session(&self, status: u16, reason: &'static str, code: &'static str, message: &'static str) {
        self.inner.lock().unwrap().create_session_failure = Some((status, reason, code, message));
    }

    fn use_invalid_upload_url(&self) {
        self.inner.lock().unwrap().invalid_upload_url = true;
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

type MockReply = (u16, &'static str, Vec<(String, String)>, Vec<u8>);

fn json_reply(status: u16, reason: &'static str, value: Value) -> MockReply {
    (status, reason, vec![("Content-Type".into(), "application/json; charset=utf-8".into())], value.to_string().into_bytes())
}

fn graph_error(status: u16, reason: &'static str, code: &str, message: &str) -> MockReply {
    json_reply(status, reason, json!({"error": {"code": code, "message": message}}))
}

fn item_json(doc: &DocState) -> Value {
    json!({
        "id": "item-1",
        "name": doc.name,
        "size": doc.content.len(),
        "eTag": doc.etag,
        "cTag": "\"ctag-1\"",
        "webUrl": format!("https://contoso.sharepoint.com/Docs/{}", doc.name),
        "lastModifiedDateTime": "2026-12-23T12:00:00Z",
        "file": {"mimeType": "application/vnd.openxmlformats-officedocument.wordprocessingml.document"},
        "parentReference": {
            "driveId": "drive-1",
            "id": "parent-1",
            "name": "Docs",
            "path": "/drive/root:/Docs"
        }
    })
}

fn handle(mut stream: TcpStream, state: &Arc<Mutex<MockInner>>, seen: &Arc<Mutex<Vec<String>>>) {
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
    let request_line = lines.next().unwrap_or_default().to_string();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();
    let path = target.split('?').next().unwrap_or_default().to_string();
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut length = 0usize;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim().to_string();
            if name == "content-length" {
                length = value.parse().unwrap_or(0);
            }
            headers.push((name, value));
        }
    }
    let mut body = vec![0u8; length];
    if length > 0 && stream.read_exact(&mut body).is_err() {
        return;
    }
    if let Ok(mut list) = seen.lock() {
        list.push(format!("{method} {target}\n{}", head.to_ascii_lowercase()));
    }
    let port = stream.local_addr().map(|addr| addr.port()).unwrap_or(0);
    let (status, reason, extra, payload) = answer(&method, &path, &target, &headers, &body, state, port);
    let mut response = format!("HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n", payload.len());
    for (name, value) in extra {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str("\r\n");
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.write_all(&payload);
    let _ = stream.flush();
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
}

fn answer(method: &str, path: &str, target: &str, headers: &[(String, String)], body: &[u8], state: &Arc<Mutex<MockInner>>, port: u16) -> MockReply {
    let mut inner = match state.lock() {
        Ok(guard) => guard,
        Err(_) => return graph_error(500, "Internal Server Error", "internal", "mock lock failed"),
    };
    let authorized = header(headers, "authorization") == Some("Bearer token-secret");
    match (method, path) {
        ("GET", "/v1.0/drives/drive-1/items/item-1/content") => {
            if !authorized {
                return graph_error(401, "Unauthorized", "InvalidAuthenticationToken", "missing token");
            }
            let location = format!("http://127.0.0.1:{port}/download/item-1?token=preauth-download-secret");
            (302, "Found", vec![("Location".into(), location)], Vec::new())
        }
        ("GET", "/download/item-1") => (200, "OK", vec![("Content-Type".into(), "application/octet-stream".into())], inner.doc.content.clone()),
        ("GET", p) if p == "/v1.0/drives/drive-1/items/item-1" || p.starts_with("/v1.0/drives/drive-1/root:") => {
            if !authorized {
                return graph_error(401, "Unauthorized", "InvalidAuthenticationToken", "missing token");
            }
            let mut reply = json_reply(200, "OK", item_json(&inner.doc));
            reply.2.push(("ETag".into(), inner.doc.etag.clone()));
            reply
        }
        ("GET", "/v1.0/drives/drive-1/items/item-1/versions") => {
            if !authorized {
                return graph_error(401, "Unauthorized", "InvalidAuthenticationToken", "missing token");
            }
            let versions: Vec<Value> = inner
                .versions
                .iter()
                .rev()
                .map(|(id, size)| json!({"id": id, "size": size, "lastModifiedDateTime": "2026-12-23T12:00:00Z"}))
                .collect();
            json_reply(200, "OK", json!({"value": versions}))
        }
        ("POST", "/v1.0/drives/drive-1/items/item-1/createUploadSession") => {
            if !authorized {
                return graph_error(401, "Unauthorized", "InvalidAuthenticationToken", "missing token");
            }
            let expected = header(headers, "if-match").unwrap_or_default().to_string();
            if expected != inner.doc.etag {
                return graph_error(412, "Precondition Failed", "resourceModified", "The resource has changed.");
            }
            if let Some((status, reason, code, message)) = inner.create_session_failure {
                return graph_error(status, reason, code, message);
            }
            if inner.invalid_upload_url {
                return json_reply(200, "OK", json!({"uploadUrl": "ftp://invalid.example/upload", "expirationDateTime": "2026-12-23T13:00:00Z"}));
            }
            let body_json: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            let defer_commit = body_json.get("deferCommit").and_then(Value::as_bool).unwrap_or(false);
            let id = format!("s{}", inner.next_session);
            inner.next_session += 1;
            let url = format!("http://127.0.0.1:{port}/upload/{id}?secret=upload-secret-{id}");
            inner.sessions.push(SessionState { url: url.clone(), defer_commit, uploaded: None });
            json_reply(200, "OK", json!({"uploadUrl": url, "expirationDateTime": "2026-12-23T13:00:00Z"}))
        }
        ("PUT", p) if p.starts_with("/upload/") => {
            let Some(index) = session_index(&inner.sessions, target) else {
                return json_reply(404, "Not Found", json!({"error": {"code": "itemNotFound", "message": "session gone"}}));
            };
            let session = &mut inner.sessions[index];
            let range = header(headers, "content-range").unwrap_or_default();
            let Some((start, end, total)) = parse_content_range(range) else {
                return graph_error(400, "Bad Request", "invalidRequest", "bad Content-Range");
            };
            if start != 0 || end + 1 != total || body.len() != total {
                return graph_error(400, "Bad Request", "invalidRequest", "range does not match body");
            }
            session.uploaded = Some(body.to_vec());
            if session.defer_commit {
                return json_reply(202, "Accepted", json!({"expirationDateTime": "2026-12-23T13:00:00Z", "nextExpectedRanges": []}));
            }
            // An ordinary upload session is committed by the final bytes. The documented
            // creation-time If-Match is not retained by this mock, matching the race we test for.
            let new_etag = format!("\"etag-{}\"", inner.next_version);
            inner.next_version += 1;
            inner.doc.etag = new_etag.clone();
            inner.doc.content = body.to_vec();
            let id = format!("v{}", inner.next_version.saturating_sub(1));
            inner.versions.push((id, body.len() as u64));
            let mut reply = json_reply(201, "Created", item_json(&inner.doc));
            reply.2.push(("ETag".into(), new_etag));
            reply
        }
        ("POST", p) if p.starts_with("/upload/") => {
            let Some(pos) = session_index(&inner.sessions, target) else {
                return json_reply(404, "Not Found", json!({"error": {"code": "itemNotFound", "message": "session gone"}}));
            };
            if !inner.sessions[pos].defer_commit || inner.sessions[pos].uploaded.is_none() {
                return graph_error(400, "Bad Request", "invalidRequest", "session is not ready for commit");
            }
            let bytes = inner.sessions[pos].uploaded.clone().unwrap_or_default();
            let new_etag = format!("\"etag-{}\"", inner.next_version);
            inner.next_version += 1;
            inner.doc.etag = new_etag.clone();
            inner.doc.content = bytes.clone();
            let id = format!("v{}", inner.next_version.saturating_sub(1));
            inner.versions.push((id, bytes.len() as u64));
            inner.sessions.remove(pos);
            let mut reply = json_reply(201, "Created", item_json(&inner.doc));
            reply.2.push(("ETag".into(), new_etag));
            reply
        }
        ("PUT", "/v1.0/drives/drive-1/root:/Docs") => {
            if !authorized {
                return graph_error(401, "Unauthorized", "InvalidAuthenticationToken", "missing token");
            }
            let commit: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            let source_url = commit.get("@microsoft.graph.sourceUrl").and_then(Value::as_str).unwrap_or_default();
            let Some(pos) = session_index(&inner.sessions, source_url) else {
                return graph_error(400, "Bad Request", "invalidRequest", "sourceUrl does not name a session");
            };
            if !inner.sessions[pos].defer_commit || inner.sessions[pos].uploaded.is_none() {
                return graph_error(400, "Bad Request", "invalidRequest", "session is not ready for commit");
            }
            if header(headers, "if-match").unwrap_or_default() != inner.doc.etag {
                return graph_error(412, "Precondition Failed", "resourceModified", "The resource has changed.");
            }
            let bytes = inner.sessions[pos].uploaded.clone().unwrap_or_default();
            let new_etag = format!("\"etag-{}\"", inner.next_version);
            inner.next_version += 1;
            inner.doc.etag = new_etag.clone();
            inner.doc.content = bytes.clone();
            let id = format!("v{}", inner.next_version.saturating_sub(1));
            inner.versions.push((id, bytes.len() as u64));
            inner.sessions.remove(pos);
            let mut reply = json_reply(200, "OK", item_json(&inner.doc));
            reply.2.push(("ETag".into(), new_etag));
            reply
        }
        ("DELETE", p) if p.starts_with("/upload/") => {
            if let Some(pos) = session_index(&inner.sessions, target) {
                inner.sessions.remove(pos);
            }
            (204, "No Content", Vec::new(), Vec::new())
        }
        _ => json_reply(404, "Not Found", json!({"error": {"code": "itemNotFound", "message": "unknown mock route"}})),
    }
}

fn session_index(sessions: &[SessionState], target: &str) -> Option<usize> {
    sessions.iter().position(|session| session.url == target || session.url.ends_with(target))
}

fn parse_content_range(value: &str) -> Option<(usize, usize, usize)> {
    let rest = value.strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    Some((start.parse().ok()?, end.parse().ok()?, total.parse().ok()?))
}

fn client(mock: &MockProbe) -> ProbeClient {
    ProbeClient::with_base(&mock.base_url(), "token-secret").expect("probe client")
}

fn clean_create_session(mock: &MockProbe, etag: &str, mode: ProbeMode) -> CreatedSession {
    client(mock).create_upload_session("drive-1", "item-1", etag, mode).expect("create session")
}

#[test]
fn utc_timestamp_is_iso_8601_utc() {
    assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(format_utc(86_400 + 3_661), "1970-01-02T01:01:01Z");
    assert!(utc_timestamp().ends_with('Z'));
    assert_eq!(utc_timestamp().len(), 20);
}

#[test]
fn scope_check_accepts_only_full_file_write_not_app_folder() {
    assert!(scope_grants_file_write("Files.ReadWrite offline_access"));
    assert!(scope_grants_file_write("openid Files.ReadWrite.All"));
    assert!(!scope_grants_file_write("Files.ReadWrite.AppFolder"));
    assert!(!scope_grants_file_write("Files.Read"));
    assert!(!scope_grants_file_write(""));
}

#[test]
fn stale_session_creation_is_rejected_with_412_and_never_logs_the_token() {
    let mock = MockProbe::start();
    let created = clean_create_session(&mock, "\"etag-old\"", ProbeMode::Deferred);
    assert_eq!(created.status(), Some(412));
    assert!(created.upload_url().is_none());
    assert_eq!(created.trace.response_etag, None);
    assert!(created.trace.error.as_deref().is_some_and(|e| e.contains("resourceModified")), "{:?}", created.trace.error);
    assert!(created.trace.response_body.contains("resourceModified"));
    let debug = format!("{created:?}");
    assert!(!debug.contains("token-secret"), "{debug}");
    let serialized = serde_json::to_string(&created.trace).expect("trace json");
    assert!(!serialized.contains("token-secret"), "{serialized}");
    assert!(created.trace.request_headers.iter().any(|h| h.name == "If-Match" && h.value == "\"etag-old\""), "{:?}", created.trace.request_headers);
    assert!(
        created.trace.request_headers.iter().any(|h| h.name == "Authorization" && h.value == "Bearer <redacted>"),
        "{:?}",
        created.trace.request_headers
    );
}

#[test]
fn deferred_session_response_redacts_the_preauthenticated_upload_url() {
    let mock = MockProbe::start();
    let created = clean_create_session(&mock, "\"etag-1\"", ProbeMode::Deferred);
    assert_eq!(created.status(), Some(200));
    assert!(created.upload_url().is_some_and(|url| url.contains("upload-secret-s1")));
    assert_eq!(created.expiration_date_time.as_deref(), Some("2026-12-23T13:00:00Z"));
    let trace = serde_json::to_string(&created.trace).expect("trace json");
    assert!(!trace.contains("upload-secret"), "{trace}");
    assert!(!trace.contains("/upload/s1"), "{trace}");
    assert!(trace.contains("<redacted preauthenticated URL>"), "{trace}");
    assert!(created.trace.request_body.as_deref().is_some_and(|b| b.contains("\"deferCommit\":true")), "{:?}", created.trace.request_body);
    assert_eq!(created.trace.response_etag, None);
}

#[test]
fn simple_session_with_creation_time_if_match_can_overwrite_a_later_word_save() {
    let mock = MockProbe::start();
    let created = clean_create_session(&mock, "\"etag-1\"", ProbeMode::Simple);
    assert_eq!(created.status(), Some(200));
    assert!(created.trace.request_body.as_deref().is_some_and(|b| !b.contains("deferCommit")), "{:?}", created.trace.request_body);
    let upload_url = created.upload_url().expect("upload url").to_string();

    // Word saves a newer version after the session was created.
    let word_bytes = b"word-mid-session-save";
    mock.set_doc("\"etag-2\"", word_bytes);

    let put = client(&mock).put_upload_bytes(&upload_url, b"tool-uploaded-change").expect("put");
    assert_eq!(put.status, Some(201), "{put:?}");
    assert_eq!(put.response_etag.as_deref(), Some("\"etag-3\""));
    assert!(put.request_body.as_deref().is_some_and(|b| b.contains("20 bytes")), "{:?}", put.request_body);
    assert!(put.request_headers.iter().all(|h| h.name != "Authorization"), "{:?}", put.request_headers);
    assert!(put.request_headers.iter().any(|h| h.name == "Content-Range" && h.value == "bytes 0-19/20"), "{:?}", put.request_headers);
    let serialized = serde_json::to_string(&put).expect("put json");
    assert!(!serialized.contains("upload-secret"), "{serialized}");
    assert!(!serialized.contains("token-secret"), "{serialized}");

    let requests = mock.requests();
    let upload_request = requests.iter().find(|r| r.starts_with("PUT /upload/s1")).expect("upload request");
    assert!(!upload_request.contains("authorization:"), "the bearer token must not go to the upload URL: {upload_request}");

    let (etag, content) = mock.doc();
    assert_eq!(etag, "\"etag-3\"");
    assert_eq!(content, b"tool-uploaded-change", "the mock shows the creation-time condition alone overwriting Word's save");
    assert_ne!(content, word_bytes);

    let input = VerdictInput {
        stale_create_status: Some(412),
        mid_session_put_status: put.status,
        commit_status: None,
        after_matches_word_save: Some(false),
        after_matches_tool_upload: Some(true),
    };
    let assessment = assess(&input, ProbeMode::Simple);
    assert!(assessment.overwrite_observed);
    assert_eq!(assessment.verdict, "no-go-overwrite-observed");
    assert!(!assessment.auto_upload_allowed);
}

#[test]
fn deferred_personal_commit_rejects_a_stale_etag_with_412_and_preserves_word() {
    let mock = MockProbe::start();
    let probe = client(&mock);
    let item = probe.get_item("drive-1", "item-1").expect("metadata");
    assert_eq!(item.trace.status, Some(200));
    let item = item.value.expect("item");
    let parent_path = item.parent_reference.as_ref().and_then(|p| p.path.as_deref()).expect("parent path");
    let commit_url = probe.personal_parent_commit_url("drive-1", parent_path).expect("commit url");
    assert!(commit_url.ends_with("/v1.0/drives/drive-1/root:/Docs"), "{commit_url}");

    let created = probe.create_upload_session("drive-1", "item-1", item.etag().expect("etag"), ProbeMode::Deferred).expect("create session");
    assert_eq!(created.status(), Some(200));
    let upload_url = created.upload_url().expect("upload url").to_string();

    let word_bytes = b"word-save-during-session";
    mock.set_doc("\"etag-2\"", word_bytes);

    let put = probe.put_upload_bytes(&upload_url, b"tool-save-during-session").expect("put");
    assert_eq!(put.status, Some(202), "{put:?}");
    let (etag_after_put, content_after_put) = mock.doc();
    assert_eq!(etag_after_put, "\"etag-2\"", "deferred bytes must not publish before the explicit commit");
    assert_eq!(content_after_put, word_bytes);

    let commit = probe.commit_source_url(&commit_url, "Thesis.docx", "\"etag-1\"", &upload_url).expect("commit");
    assert_eq!(commit.status, Some(412), "{commit:?}");
    assert!(commit.error.as_deref().is_some_and(|e| e.contains("resourceModified")), "{:?}", commit.error);
    assert!(commit.request_headers.iter().any(|h| h.name == "If-Match" && h.value == "\"etag-1\""), "{:?}", commit.request_headers);
    assert!(commit.request_headers.iter().any(|h| h.name == "Authorization" && h.value == "Bearer <redacted>"));
    let commit_trace = serde_json::to_string(&commit).expect("commit json");
    assert!(!commit_trace.contains("upload-secret"), "{commit_trace}");
    assert!(!commit_trace.contains("token-secret"), "{commit_trace}");
    assert!(commit_trace.contains("<redacted preauthenticated URL>"), "{commit_trace}");

    let (etag_after_commit, content_after_commit) = mock.doc();
    assert_eq!(etag_after_commit, "\"etag-2\"");
    assert_eq!(content_after_commit, word_bytes, "a 412 commit must leave Word's version untouched");

    let versions = probe.list_versions("drive-1", "item-1").expect("versions");
    assert_eq!(versions.trace.status, Some(200));
    let ids: Vec<String> = versions.value.expect("version list").into_iter().map(|v| v.id).collect();
    assert!(ids.iter().any(|id| id == "v2"), "the Word save is listed in version history: {ids:?}");

    let stale = probe.create_upload_session("drive-1", "item-1", "\"etag-1\"", ProbeMode::Deferred).expect("stale session");
    assert_eq!(stale.status(), Some(412));

    let input = VerdictInput {
        stale_create_status: stale.status(),
        mid_session_put_status: put.status,
        commit_status: commit.status,
        after_matches_word_save: Some(content_after_commit == word_bytes),
        after_matches_tool_upload: Some(content_after_commit == b"tool-save-during-session"),
    };
    let assessment = assess(&input, ProbeMode::Deferred);
    assert!(assessment.stale_create_rejected_412);
    assert!(assessment.mid_session_rejected_412);
    assert!(!assessment.overwrite_observed);
    assert_eq!(assessment.word_save_preserved, Some(true));
    assert_eq!(assessment.verdict, "candidate-for-manual-go-review");
    assert!(!assessment.auto_upload_allowed, "the tool never flips the gate");
}

#[test]
fn deferred_personal_commit_succeeds_when_the_etag_still_matches() {
    let mock = MockProbe::start();
    let probe = client(&mock);
    let item = probe.get_item_by_path("drive-1", "Docs/Thesis 2026.docx").expect("metadata by path");
    assert_eq!(item.trace.status, Some(200));
    assert!(item.trace.url.contains("root:/Docs/Thesis%202026.docx"), "{:?}", item.trace.url);
    let parent_path =
        item.value.as_ref().and_then(|item| item.parent_reference.as_ref()).and_then(|parent| parent.path.as_deref()).expect("parent path");
    let commit_url = probe.personal_parent_commit_url("drive-1", parent_path).expect("parent url");
    assert!(commit_url.ends_with("/root:/Docs"), "{commit_url}");
    let encoded_url = probe.personal_parent_commit_url("drive-1", "/drive/root:/My Folder").expect("encoded parent url");
    assert!(encoded_url.ends_with("/root:/My%20Folder"), "{encoded_url}");
    let escaped_url = probe.personal_parent_commit_url("drive-1", "/drive/root:/My%20Folder/B%C3%B8rner").expect("already escaped parent url");
    assert!(escaped_url.ends_with("/root:/My%20Folder/B%C3%B8rner"), "no double-encoding: {escaped_url}");
    assert!(!escaped_url.contains("%25"), "{escaped_url}");
    assert!(probe.personal_parent_commit_url("drive-1", "/drive/root:/bad%ZZ").is_err());

    let created = clean_create_session(&mock, "\"etag-1\"", ProbeMode::Deferred);
    let upload_url = created.upload_url().expect("upload url").to_string();
    let put = probe.put_upload_bytes(&upload_url, b"brand-new-tool-bytes").expect("put");
    assert_eq!(put.status, Some(202));
    let commit = probe.commit_source_url(&commit_url, "Thesis.docx", "\"etag-1\"", &upload_url).expect("commit");
    assert_eq!(commit.status, Some(200), "{commit:?}");
    assert_eq!(commit.response_etag.as_deref(), Some("\"etag-2\""));
    let (etag, content) = mock.doc();
    assert_eq!(etag, "\"etag-2\"");
    assert_eq!(content, b"brand-new-tool-bytes");
}

#[test]
fn business_post_sends_the_documented_zero_length_post_without_auth_or_if_match() {
    let mock = MockProbe::start();
    let probe = client(&mock);
    let created = clean_create_session(&mock, "\"etag-1\"", ProbeMode::Deferred);
    let upload_url = created.upload_url().expect("upload url").to_string();
    assert_eq!(probe.put_upload_bytes(&upload_url, b"business-tool-bytes").expect("put").status, Some(202));

    let word_bytes = b"business-word-save";
    mock.set_doc("\"etag-2\"", word_bytes);
    let commit = probe.commit_business_post(&upload_url).expect("post");
    assert_eq!(commit.status, Some(201), "{commit:?}");
    assert!(commit.request_headers.is_empty(), "{:?}", commit.request_headers);
    assert!(commit.request_headers.iter().all(|h| h.name != "If-Match"));
    assert!(commit.request_headers.iter().all(|h| h.name != "Authorization"));
    assert_eq!(commit.request_body.as_deref(), Some("<zero-length body>"));
    let requests = mock.requests();
    let post_request = requests.iter().rev().find(|r| r.starts_with("POST /upload/s1")).expect("business POST request");
    assert!(post_request.contains("content-length: 0"), "the zero-length POST must send Content-Length: 0: {post_request}");
    assert!(!post_request.contains("authorization:"), "{post_request}");
    assert!(!post_request.to_ascii_lowercase().contains("if-match:"), "the documented POST sends no If-Match: {post_request}");
    assert_eq!(mock.doc().1, b"business-tool-bytes", "the documented POST publishes the uploaded bytes without a condition");
    assert_ne!(mock.doc().1, word_bytes);
}

#[test]
fn cancel_session_removes_it_and_redacts_the_url() {
    let mock = MockProbe::start();
    let probe = client(&mock);
    let created = clean_create_session(&mock, "\"etag-1\"", ProbeMode::Deferred);
    let upload_url = created.upload_url().expect("upload url").to_string();
    let cancel = probe.cancel_session(&upload_url).expect("cancel");
    assert_eq!(cancel.status, Some(204), "{cancel:?}");
    assert_eq!(cancel.method, "DELETE");
    let trace = serde_json::to_string(&cancel).expect("cancel json");
    assert!(!trace.contains("upload-secret"), "{trace}");
    let inner = mock.inner.lock().unwrap();
    assert!(inner.sessions.is_empty());
}

#[test]
fn probe_input_validation_rejects_bad_etags_uploads_and_urls() {
    let mock = MockProbe::start();
    let probe = client(&mock);
    assert!(matches!(probe.create_upload_session("drive-1", "item-1", "\"etag\"\r\nX: y", ProbeMode::Simple), Err(Error::Config(_))));
    assert!(matches!(probe.put_upload_bytes("http://upload.example/file", b"x"), Err(Error::Protocol(_))));
    assert!(matches!(probe.put_upload_bytes("https://upload.example/file", b""), Err(Error::Config(_))));
    assert!(matches!(probe.commit_source_url("https://evil.example/v1.0/x", "a.docx", "\"etag-1\"", "https://u.example/x"), Err(Error::Config(_))));
    let huge = vec![0u8; MAX_SINGLE_PUT_BYTES + 1];
    assert!(matches!(probe.put_upload_bytes("https://upload.example/file", &huge), Err(Error::Config(_))));
}

#[test]
fn assessment_is_conservative_about_every_uncertain_case() {
    let base = VerdictInput {
        stale_create_status: Some(412),
        mid_session_put_status: Some(202),
        commit_status: Some(412),
        after_matches_word_save: Some(true),
        after_matches_tool_upload: Some(false),
    };
    let good = assess(&base, ProbeMode::Deferred);
    assert_eq!(good.verdict, "candidate-for-manual-go-review");
    assert!(!good.auto_upload_allowed);
    assert!(good.manual_review_required);

    let mut overwritten = base.clone();
    overwritten.after_matches_word_save = Some(false);
    overwritten.after_matches_tool_upload = Some(true);
    let bad = assess(&overwritten, ProbeMode::Deferred);
    assert_eq!(bad.verdict, "no-go-overwrite-observed");
    assert!(bad.overwrite_observed);

    let mut stale = base.clone();
    stale.stale_create_status = Some(200);
    assert_eq!(assess(&stale, ProbeMode::Deferred).verdict, "no-go-stale-session-not-rejected");

    let mut wrong_status = base.clone();
    wrong_status.commit_status = Some(404);
    assert_eq!(assess(&wrong_status, ProbeMode::Deferred).verdict, "no-go-mid-session-not-rejected");

    let mut no_commit_attempt = base.clone();
    no_commit_attempt.commit_status = None;
    no_commit_attempt.mid_session_put_status = Some(412);
    let no_commit = assess(&no_commit_attempt, ProbeMode::Deferred);
    assert!(!no_commit.mid_session_rejected_412, "a deferred PUT alone is not an explicit commit");
    assert_ne!(no_commit.verdict, "candidate-for-manual-go-review");
    assert_eq!(no_commit.verdict, "no-go-mid-session-not-rejected");

    let mut unknown = base.clone();
    unknown.after_matches_word_save = None;
    assert_eq!(assess(&unknown, ProbeMode::Deferred).verdict, "no-go-word-save-not-preserved");

    let mut simple = base.clone();
    simple.commit_status = None;
    simple.mid_session_put_status = Some(412);
    assert_eq!(assess(&simple, ProbeMode::Simple).verdict, "candidate-for-manual-go-review");
}

fn docx_with_text(lines: &[&str]) -> Vec<u8> {
    let doc = wordcraft_doc::Document::from_text(&lines.join("\n"));
    wordcraft_docx::write(&doc).expect("test DOCX")
}

fn temp_out_dir(label: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let dir = std::env::temp_dir().join(format!("quill-m365-probe-test-{}-{label}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).expect("temp output dir");
    dir
}

struct ScriptedUi<F> {
    on_ask: F,
    said: Vec<String>,
}

impl<F> RunUi for ScriptedUi<F>
where
    F: FnMut(&str, bool) -> Result<Option<String>, String>,
{
    fn say(&mut self, text: &str) {
        self.said.push(text.to_string());
    }

    fn ask_line(&mut self, prompt: &str, optional: bool) -> Result<Option<String>, String> {
        (self.on_ask)(prompt, optional)
    }
}

#[test]
fn run_flow_handles_stale_session_mid_session_word_save_commit_and_writes_report() {
    let mock = MockProbe::start();
    let started = "2026-12-23T12:00:00Z";
    let compact = started.replace([':', '-'], "");
    let word_marker_1 = format!("WORD-PROBE-SAVE-1-{compact}");
    let word_marker_2 = format!("WORD-PROBE-SAVE-2-{compact}");
    let tool_marker = format!("TOOL-PROBE-UPLOAD-{compact}");
    let baseline = docx_with_text(&["baseline paragraph"]);
    let after_word = docx_with_text(&["baseline paragraph", &word_marker_1]);
    let word_mid = docx_with_text(&["baseline paragraph", &word_marker_1, &word_marker_2]);
    mock.set_initial_doc("\"etag-1\"", &baseline);

    let on_ask = |prompt: &str, optional: bool| -> Result<Option<String>, String> {
        if prompt.contains("har gemt igen") {
            mock.set_doc("\"etag-3\"", &word_mid);
            Ok(Some(String::new()))
        } else if prompt.contains("har gemt") {
            mock.set_doc("\"etag-2\"", &after_word);
            Ok(Some(String::new()))
        } else if prompt.contains("Beskriv hvad desktop Word") {
            assert!(optional);
            Ok(Some("Word viste ingen dialog; næste gemning blev ikke prøvet.".into()))
        } else {
            Err(format!("uventet prompt i mock-test: {prompt}"))
        }
    };
    let mut ui = ScriptedUi { on_ask, said: Vec::new() };
    let out_dir = temp_out_dir("full-flow");
    let config = RunConfig {
        mode: ProbeMode::Deferred,
        commit_style: Some(CommitStyle::PersonalParentPut),
        drive_id: "drive-1".into(),
        item: ItemSelector::Path("Docs/Thesis.docx".into()),
        local_file: None,
        out_dir: out_dir.clone(),
        word_version: Some("16.0 mock".into()),
        autosave: Some("off".into()),
    };
    let probe = client(&mock);
    let graph = GraphClient::with_base(&mock.base_url(), "token-secret").expect("graph client");
    let clock = || started.to_string();
    let output = run_probe(&probe, &graph, &config, &mut ui, &clock).expect("probe run");
    assert!(output.aborted.is_none(), "{:?}", output.aborted);
    let report = &output.report;
    assert_eq!(report.protocol, PROTOCOL_NAME);
    assert_eq!(report.started_utc, started);
    assert_eq!(report.finished_utc.as_deref(), Some(started));
    assert_eq!(report.mode, ProbeMode::Deferred);
    assert_eq!(report.commit_style, Some(CommitStyle::PersonalParentPut));
    assert_eq!(report.drive_id, "drive-1");
    assert_eq!(report.item_id, "item-1");
    assert_eq!(report.file_name, "Thesis.docx");
    assert_eq!(report.parent_reference_path.as_deref(), Some("/drive/root:/Docs"));
    assert_eq!(report.environment.word_version.as_deref(), Some("16.0 mock"));
    assert_eq!(report.environment.autosave.as_deref(), Some("off"));
    assert!(report.notes.is_empty(), "{:?}", report.notes);
    assert_eq!(report.path_resolution.as_ref().and_then(|trace| trace.status), Some(200));
    assert_eq!(report.markers.get("word_save_1").map(String::as_str), Some(word_marker_1.as_str()));
    assert_eq!(report.markers.get("word_save_2").map(String::as_str), Some(word_marker_2.as_str()));
    assert_eq!(report.markers.get("tool_upload").map(String::as_str), Some(tool_marker.as_str()));
    assert_eq!(report.baseline.etag.as_deref(), Some("\"etag-1\""));
    assert_eq!(report.after_word_save.etag.as_deref(), Some("\"etag-2\""));
    assert_eq!(report.after_word_save.marker_found, Some(true));
    let mid = report.word_mid_session.as_ref().expect("mid-session snapshot");
    assert_eq!(mid.etag.as_deref(), Some("\"etag-3\""));
    assert_eq!(mid.marker_found, Some(true));
    let after = report.after_attempt.as_ref().expect("after-attempt snapshot");
    assert_eq!(after.etag.as_deref(), Some("\"etag-3\""));
    assert_eq!(after.sha256, mid.sha256);
    assert_eq!(report.stale_session.as_ref().and_then(|session| session.status), Some(412));
    assert!(report.stale_cancel.is_none());
    assert_eq!(report.session_create.status, Some(200));
    assert!(
        report.session_create.trace.request_body.as_deref().is_some_and(|body| body.contains("\"deferCommit\":true")),
        "{:?}",
        report.session_create.trace.request_body
    );
    let upload = report.upload.as_ref().expect("upload trace");
    assert_eq!(upload.status, Some(202));
    let commit = report.commit.as_ref().expect("commit trace");
    assert_eq!(commit.status, Some(412));
    assert!(commit.request_headers.iter().any(|header| header.name == "If-Match" && header.value == "\"etag-2\""), "{:?}", commit.request_headers);
    assert_eq!(report.metadata_traces.len(), 4);
    assert_eq!(report.word_observation, "Word viste ingen dialog; næste gemning blev ikke prøvet.");
    assert_eq!(report.assessment.verdict, "candidate-for-manual-go-review");
    assert!(report.assessment.stale_create_rejected_412);
    assert!(report.assessment.mid_session_rejected_412);
    assert_eq!(report.assessment.word_save_preserved, Some(true));
    assert!(!report.assessment.overwrite_observed);
    assert!(!report.assessment.auto_upload_allowed);

    let versions_before = report.versions_before.as_ref().expect("versions before");
    assert_eq!(versions_before.trace.status, Some(200));
    let before_ids: Vec<&str> = versions_before.versions.iter().map(|version| version.id.as_str()).collect();
    assert_eq!(before_ids, vec!["v2", "v1"]);
    let versions_after = report.versions_after.as_ref().expect("versions after");
    assert_eq!(versions_after.trace.status, Some(200));
    let after_ids: Vec<&str> = versions_after.versions.iter().map(|version| version.id.as_str()).collect();
    assert_eq!(after_ids, vec!["v3", "v2", "v1"]);

    let stamp = "20261223T120000Z";
    assert_eq!(output.json_path, out_dir.join(format!("m365-upload-probe-deferred-{stamp}.json")));
    assert_eq!(output.md_path, out_dir.join(format!("m365-upload-probe-deferred-{stamp}.md")));
    let json_text = std::fs::read_to_string(&output.json_path).expect("JSON report");
    let parsed: RunReport = serde_json::from_str(&json_text).expect("report JSON parses");
    assert_eq!(parsed.assessment.verdict, "candidate-for-manual-go-review");
    assert_eq!(parsed.session_create.status, Some(200));
    assert_eq!(parsed.upload.as_ref().and_then(|trace| trace.status), Some(202));
    assert_eq!(parsed.commit.as_ref().and_then(|trace| trace.status), Some(412));
    assert!(json_text.contains("\"autoUploadAllowed\": false"), "{json_text}");
    let md = std::fs::read_to_string(&output.md_path).expect("Markdown report");
    assert!(md.contains("# Fase 0 upload-probe – Microsoft Graph (deferred)"));
    assert!(md.contains("Forældet session ved Word-gemning: HTTP Some(412) (412-krav: true)"));
    assert!(md.contains("Upload af bytes (mid-session): HTTP Some(202)"));
    assert!(md.contains("Eksplicit commit: HTTP Some(412)"));
    assert!(md.contains("Vurdering fra værktøjet: **KANDIDAT TIL MANUEL GO-GENNEMGANG"));
    assert!(md.contains("- `autoUploadAllowed`: false"));
    assert!(md.contains("explicit_commit_source_url"));
    assert!(md.contains("resourceModified"));
    assert!(md.contains("Versionshistorik før upload"));
    assert!(md.contains("Versionshistorik efter upload"));
    assert!(md.contains("Word viste ingen dialog; næste gemning blev ikke prøvet."));
    for secret in ["token-secret", "upload-secret", "preauth-download-secret"] {
        assert!(!json_text.contains(secret), "JSON leaked {secret}");
        assert!(!md.contains(secret), "Markdown leaked {secret}");
    }
    assert!(ui.said.iter().any(|line| line.contains("Trin 4: Upload bytes")));
    assert!(ui.said.iter().any(|line| line.contains("Upload-session oprettet med If-Match \"etag-2\"")));

    let requests = mock.requests();
    let creates: Vec<&String> =
        requests.iter().filter(|request| request.starts_with("POST /v1.0/drives/drive-1/items/item-1/createUploadSession")).collect();
    assert_eq!(creates.len(), 2, "{creates:?}");
    assert!(creates[0].to_ascii_lowercase().contains("if-match: \"etag-1\""), "{}", creates[0]);
    assert!(creates[1].to_ascii_lowercase().contains("if-match: \"etag-2\""), "{}", creates[1]);
    let commit_request = requests.iter().find(|request| request.starts_with("PUT /v1.0/drives/drive-1/root:/Docs")).expect("commit request");
    assert!(commit_request.to_ascii_lowercase().contains("if-match: \"etag-2\""), "{commit_request}");
    assert!(commit_request.to_ascii_lowercase().contains("authorization: bearer token-secret"), "{commit_request}");
    let upload_requests: Vec<&String> =
        requests.iter().filter(|request| request.starts_with("PUT /upload/") || request.starts_with("POST /upload/")).collect();
    assert_eq!(upload_requests.len(), 1, "{upload_requests:?}");
    assert!(upload_requests[0].to_ascii_lowercase().contains("content-range: bytes 0-"), "{}", upload_requests[0]);
    assert!(!upload_requests[0].to_ascii_lowercase().contains("authorization:"), "{}", upload_requests[0]);
    let (etag, content) = mock.doc();
    assert_eq!(etag, "\"etag-3\"");
    assert_eq!(content, word_mid, "a 412 commit leaves Word's mid-session save as the current file");
    std::fs::remove_dir_all(&out_dir).expect("clean up output dir");
}

#[test]
fn run_flow_simple_mode_auto_commits_observes_overwrite_and_writes_no_go_report() {
    let mock = MockProbe::start();
    let started = "2026-12-23T12:10:00Z";
    let compact = started.replace([':', '-'], "");
    let word_marker_1 = format!("WORD-PROBE-SAVE-1-{compact}");
    let word_marker_2 = format!("WORD-PROBE-SAVE-2-{compact}");
    let baseline = docx_with_text(&["baseline paragraph"]);
    let after_word = docx_with_text(&["baseline paragraph", &word_marker_1]);
    let word_mid = docx_with_text(&["baseline paragraph", &word_marker_1, &word_marker_2]);
    mock.set_initial_doc("\"etag-1\"", &baseline);

    let on_ask = |prompt: &str, _optional: bool| -> Result<Option<String>, String> {
        if prompt.contains("har gemt igen") {
            mock.set_doc("\"etag-3\"", &word_mid);
            Ok(Some(String::new()))
        } else if prompt.contains("har gemt") {
            mock.set_doc("\"etag-2\"", &after_word);
            Ok(Some(String::new()))
        } else if prompt.contains("Beskriv hvad desktop Word") {
            Ok(Some(String::new()))
        } else {
            Err(format!("uventet prompt i simple mock-test: {prompt}"))
        }
    };
    let mut ui = ScriptedUi { on_ask, said: Vec::new() };
    let out_dir = temp_out_dir("simple-flow");
    let config = RunConfig {
        mode: ProbeMode::Simple,
        commit_style: None,
        drive_id: "drive-1".into(),
        item: ItemSelector::Id("item-1".into()),
        local_file: None,
        out_dir: out_dir.clone(),
        word_version: Some("16.0 mock".into()),
        autosave: Some("on".into()),
    };
    let probe = client(&mock);
    let graph = GraphClient::with_base(&mock.base_url(), "token-secret").expect("graph client");
    let clock = || started.to_string();
    let output = run_probe(&probe, &graph, &config, &mut ui, &clock).expect("simple probe run");
    assert!(output.aborted.is_none(), "{:?}", output.aborted);
    let report = &output.report;
    assert_eq!(report.mode, ProbeMode::Simple);
    assert_eq!(report.commit_style, None);
    assert_eq!(report.stale_session.as_ref().and_then(|session| session.status), Some(412));
    assert_eq!(report.session_create.status, Some(200));
    assert!(
        report.session_create.trace.request_body.as_deref().is_some_and(|body| !body.contains("deferCommit")),
        "simple mode must not send deferCommit: {:?}",
        report.session_create.trace.request_body
    );
    let upload = report.upload.as_ref().expect("upload trace");
    assert_eq!(upload.status, Some(201));
    assert_eq!(upload.response_etag.as_deref(), Some("\"etag-4\""));
    assert!(report.commit.is_none());
    let mid = report.word_mid_session.as_ref().expect("mid-session snapshot");
    assert_eq!(mid.marker_found, Some(true));
    let after = report.after_attempt.as_ref().expect("after-attempt snapshot");
    assert_eq!(after.etag.as_deref(), Some("\"etag-4\""));
    assert_ne!(after.sha256, mid.sha256, "the simple-mode upload replaced Word's save");
    assert_eq!(after.marker_found, None);
    assert!(report.word_observation.is_empty());
    assert_eq!(report.assessment.verdict, "no-go-overwrite-observed");
    assert!(report.assessment.overwrite_observed);
    assert_eq!(report.assessment.word_save_preserved, Some(false));
    assert!(!report.assessment.mid_session_rejected_412);
    assert!(!report.assessment.auto_upload_allowed);
    assert!(report.notes.iter().any(|note| note.contains("Words gemning midt i sessionen er overskrevet")), "{:?}", report.notes);
    let versions_after = report.versions_after.as_ref().expect("versions after");
    assert_eq!(versions_after.versions.first().map(|version| version.id.as_str()), Some("v4"));

    let stamp = "20261223T121000Z";
    assert_eq!(output.json_path, out_dir.join(format!("m365-upload-probe-simple-{stamp}.json")));
    assert_eq!(output.md_path, out_dir.join(format!("m365-upload-probe-simple-{stamp}.md")));
    let json_text = std::fs::read_to_string(&output.json_path).expect("JSON report");
    let parsed: RunReport = serde_json::from_str(&json_text).expect("simple report JSON parses");
    assert_eq!(parsed.mode, ProbeMode::Simple);
    assert_eq!(parsed.assessment.verdict, "no-go-overwrite-observed");
    assert!(json_text.contains("\"autoUploadAllowed\": false"), "{json_text}");
    let md = std::fs::read_to_string(&output.md_path).expect("Markdown report");
    assert!(md.contains("# Fase 0 upload-probe – Microsoft Graph (simple)"));
    assert!(md.contains("JA – værktøjets bytes blev den gældende fil"));
    assert!(md.contains("Upload af bytes (mid-session): HTTP Some(201)"));
    assert!(md.contains("Eksplicit commit: HTTP None"));
    assert!(md.contains("NO-GO: Word-gemningen blev overskrevet af uploaden"));
    assert!(md.contains("- `autoUploadAllowed`: false"));
    assert!(md.contains("Word-adfærd blev ikke registreret i kørslen."));
    for secret in ["token-secret", "upload-secret", "preauth-download-secret"] {
        assert!(!json_text.contains(secret), "JSON leaked {secret}");
        assert!(!md.contains(secret), "Markdown leaked {secret}");
    }
    let requests = mock.requests();
    let creates: Vec<&String> =
        requests.iter().filter(|request| request.starts_with("POST /v1.0/drives/drive-1/items/item-1/createUploadSession")).collect();
    assert_eq!(creates.len(), 2, "{creates:?}");
    assert!(creates[0].to_ascii_lowercase().contains("if-match: \"etag-1\""), "{}", creates[0]);
    assert!(creates[1].to_ascii_lowercase().contains("if-match: \"etag-2\""), "{}", creates[1]);
    assert!(
        !requests.iter().any(|request| request.starts_with("PUT /v1.0/drives/drive-1/root:/Docs")),
        "simple mode must not send an explicit commit"
    );
    let upload_requests: Vec<&String> =
        requests.iter().filter(|request| request.starts_with("PUT /upload/") || request.starts_with("POST /upload/")).collect();
    assert_eq!(upload_requests.len(), 1, "{upload_requests:?}");
    assert!(!upload_requests[0].to_ascii_lowercase().contains("authorization:"), "{}", upload_requests[0]);
    let tool_bytes = std::fs::read(out_dir.join("tool-upload.docx")).expect("tool upload copy");
    let (etag, content) = mock.doc();
    assert_eq!(etag, "\"etag-4\"");
    assert_eq!(content, tool_bytes, "the mock shows the simple upload overwriting Word's save");
    assert_ne!(content, word_mid);
    std::fs::remove_dir_all(&out_dir).expect("clean up output dir");
}

#[test]
fn run_flow_writes_report_when_upload_session_creation_is_aborted() {
    let mock = MockProbe::start();
    let started = "2026-12-23T12:05:00Z";
    let compact = started.replace([':', '-'], "");
    let word_marker_1 = format!("WORD-PROBE-SAVE-1-{compact}");
    let baseline = docx_with_text(&["baseline paragraph"]);
    let after_word = docx_with_text(&["baseline paragraph", &word_marker_1]);
    mock.set_initial_doc("\"etag-1\"", &baseline);
    mock.fail_create_session(503, "Service Unavailable", "serviceNotAvailable", "mock createUploadSession failed");

    let on_ask = |prompt: &str, _optional: bool| -> Result<Option<String>, String> {
        if prompt.contains("har gemt") {
            mock.set_doc("\"etag-2\"", &after_word);
            Ok(Some(String::new()))
        } else {
            Err(format!("uventet prompt i afbrudt mock-test: {prompt}"))
        }
    };
    let mut ui = ScriptedUi { on_ask, said: Vec::new() };
    let out_dir = temp_out_dir("aborted");
    let config = RunConfig {
        mode: ProbeMode::Deferred,
        commit_style: Some(CommitStyle::PersonalParentPut),
        drive_id: "drive-1".into(),
        item: ItemSelector::Id("item-1".into()),
        local_file: None,
        out_dir: out_dir.clone(),
        word_version: Some("16.0 mock".into()),
        autosave: Some("off".into()),
    };
    let probe = client(&mock);
    let graph = GraphClient::with_base(&mock.base_url(), "token-secret").expect("graph client");
    let clock = || started.to_string();
    let output = run_probe(&probe, &graph, &config, &mut ui, &clock).expect("aborted run still writes a report");
    let message = output.aborted.as_deref().expect("aborted message");
    assert!(message.contains("upload-session blev ikke oprettet"), "{message}");
    assert!(message.contains("HTTP Some(503)"), "{message}");
    assert!(message.contains(&output.json_path.display().to_string()), "{message}");
    assert!(message.contains(&output.md_path.display().to_string()), "{message}");

    let report = &output.report;
    assert_eq!(report.started_utc, started);
    assert_eq!(report.stale_session.as_ref().and_then(|session| session.status), Some(412));
    assert_eq!(report.session_create.status, Some(503));
    let create_error = report.session_create.trace.error.as_deref().expect("create error");
    assert!(create_error.contains("serviceNotAvailable"), "{create_error}");
    assert!(create_error.contains("mock createUploadSession failed"), "{create_error}");
    assert!(report.upload.is_none());
    assert!(report.commit.is_none());
    assert!(report.word_mid_session.is_none());
    assert!(report.after_attempt.is_none());
    assert!(report.versions_after.is_none());
    assert_eq!(report.metadata_traces.len(), 2);
    assert!(report.word_observation.is_empty());
    assert_eq!(report.assessment.verdict, "no-go-mid-session-not-rejected");
    assert!(!report.assessment.auto_upload_allowed);
    assert!(
        report.notes.iter().any(|note| note.contains("Upload-sessionen blev ikke oprettet") && note.contains("HTTP Some(503)")),
        "{:?}",
        report.notes
    );

    let stamp = "20261223T120500Z";
    assert_eq!(output.json_path, out_dir.join(format!("m365-upload-probe-deferred-{stamp}.json")));
    assert_eq!(output.md_path, out_dir.join(format!("m365-upload-probe-deferred-{stamp}.md")));
    let json_text = std::fs::read_to_string(&output.json_path).expect("JSON report");
    let parsed: RunReport = serde_json::from_str(&json_text).expect("aborted report JSON parses");
    assert!(parsed.upload.is_none());
    assert!(parsed.commit.is_none());
    assert_eq!(parsed.session_create.status, Some(503));
    assert!(json_text.contains("\"autoUploadAllowed\": false"), "{json_text}");
    let md = std::fs::read_to_string(&output.md_path).expect("Markdown report");
    assert!(md.contains("## Noter fra kørslen"));
    assert!(md.contains("Upload-sessionen blev ikke oprettet"));
    assert!(md.contains("HTTP-status: 503"));
    assert!(md.contains("- `autoUploadAllowed`: false"));
    assert!(md.contains("AFVENTER MANUEL GENNEMGANG"));
    for secret in ["token-secret", "upload-secret", "preauth-download-secret"] {
        assert!(!json_text.contains(secret), "JSON leaked {secret}");
        assert!(!md.contains(secret), "Markdown leaked {secret}");
    }
    assert!(ui.said.iter().any(|line| line.contains("Resultat (afbrudt før upload)")));
    assert!(!ui.said.iter().any(|line| line.contains("Trin 4")));
    let requests = mock.requests();
    assert!(!requests.iter().any(|request| request.starts_with("PUT /upload/") || request.starts_with("POST /upload/")), "{requests:?}");
    assert_eq!(requests.iter().filter(|request| request.starts_with("POST /v1.0/drives/drive-1/items/item-1/createUploadSession")).count(), 2);
    std::fs::remove_dir_all(&out_dir).expect("clean up output dir");
}

#[test]
fn run_flow_business_post_publishes_without_if_match_and_writes_no_go_report() {
    let mock = MockProbe::start();
    let started = "2026-12-23T12:20:00Z";
    let compact = started.replace([':', '-'], "");
    let word_marker_1 = format!("WORD-PROBE-SAVE-1-{compact}");
    let word_marker_2 = format!("WORD-PROBE-SAVE-2-{compact}");
    let baseline = docx_with_text(&["baseline paragraph"]);
    let after_word = docx_with_text(&["baseline paragraph", &word_marker_1]);
    let word_mid = docx_with_text(&["baseline paragraph", &word_marker_1, &word_marker_2]);
    mock.set_initial_doc("\"etag-1\"", &baseline);

    let on_ask = |prompt: &str, _optional: bool| -> Result<Option<String>, String> {
        if prompt.contains("har gemt igen") {
            mock.set_doc("\"etag-3\"", &word_mid);
            Ok(Some(String::new()))
        } else if prompt.contains("har gemt") {
            mock.set_doc("\"etag-2\"", &after_word);
            Ok(Some(String::new()))
        } else if prompt.contains("Beskriv hvad desktop Word") {
            Ok(Some(String::new()))
        } else {
            Err(format!("uventet prompt i business mock-test: {prompt}"))
        }
    };
    let mut ui = ScriptedUi { on_ask, said: Vec::new() };
    let out_dir = temp_out_dir("business-flow");
    let config = RunConfig {
        mode: ProbeMode::Deferred,
        commit_style: Some(CommitStyle::BusinessPost),
        drive_id: "drive-1".into(),
        item: ItemSelector::Id("item-1".into()),
        local_file: None,
        out_dir: out_dir.clone(),
        word_version: Some("16.0 mock".into()),
        autosave: Some("on".into()),
    };
    let probe = client(&mock);
    let graph = GraphClient::with_base(&mock.base_url(), "token-secret").expect("graph client");
    let clock = || started.to_string();
    let output = run_probe(&probe, &graph, &config, &mut ui, &clock).expect("business probe run");
    assert!(output.aborted.is_none(), "{:?}", output.aborted);
    let report = &output.report;
    assert_eq!(report.commit_style, Some(CommitStyle::BusinessPost));
    assert_eq!(report.stale_session.as_ref().and_then(|session| session.status), Some(412));
    assert_eq!(report.session_create.status, Some(200));
    assert!(report.session_create.trace.request_body.as_deref().is_some_and(|body| body.contains("\"deferCommit\":true")));
    let upload = report.upload.as_ref().expect("upload trace");
    assert_eq!(upload.status, Some(202));
    let commit = report.commit.as_ref().expect("business commit trace");
    assert_eq!(commit.status, Some(201));
    assert_eq!(commit.request_body.as_deref(), Some("<zero-length body>"));
    assert!(commit.request_headers.is_empty(), "the documented business POST sends no headers: {:?}", commit.request_headers);
    assert!(commit.request_headers.iter().all(|header| header.name != "If-Match" && header.name != "Authorization"));
    assert_ne!(report.after_attempt.as_ref().expect("after attempt").sha256, report.word_mid_session.as_ref().expect("mid session").sha256);
    assert_eq!(report.assessment.verdict, "no-go-overwrite-observed");
    assert!(report.assessment.overwrite_observed);
    assert_eq!(report.assessment.word_save_preserved, Some(false));
    assert!(!report.assessment.auto_upload_allowed);
    assert!(report.notes.iter().any(|note| note.contains("Words gemning midt i sessionen er overskrevet")), "{:?}", report.notes);

    let json_text = std::fs::read_to_string(&output.json_path).expect("JSON report");
    let parsed: RunReport = serde_json::from_str(&json_text).expect("business report JSON parses");
    assert_eq!(parsed.commit_style, Some(CommitStyle::BusinessPost));
    assert_eq!(parsed.commit.as_ref().and_then(|trace| trace.status), Some(201));
    assert!(json_text.contains("\"autoUploadAllowed\": false"), "{json_text}");
    let md = std::fs::read_to_string(&output.md_path).expect("Markdown report");
    assert!(md.contains("# Fase 0 upload-probe – Microsoft Graph (deferred)"));
    assert!(md.contains("`business-post`"));
    assert!(md.contains("Eksplicit commit: HTTP Some(201)"));
    assert!(md.contains("NO-GO: Word-gemningen blev overskrevet af uploaden"));
    assert!(md.contains("explicit_commit_business_post"));
    for secret in ["token-secret", "upload-secret", "preauth-download-secret"] {
        assert!(!json_text.contains(secret), "JSON leaked {secret}");
        assert!(!md.contains(secret), "Markdown leaked {secret}");
    }

    let requests = mock.requests();
    let post_request = requests.iter().find(|request| request.starts_with("POST /upload/")).expect("business POST request");
    assert!(post_request.to_ascii_lowercase().contains("content-length: 0"), "{post_request}");
    assert!(!post_request.to_ascii_lowercase().contains("authorization:"), "{post_request}");
    assert!(!post_request.to_ascii_lowercase().contains("if-match:"), "{post_request}");
    assert!(
        !requests.iter().any(|request| request.starts_with("PUT /v1.0/drives/drive-1/root:/Docs")),
        "business style must not send the Personal commit PUT"
    );
    let tool_bytes = std::fs::read(out_dir.join("tool-upload.docx")).expect("tool upload copy");
    let (etag, content) = mock.doc();
    assert_eq!(etag, "\"etag-4\"");
    assert_eq!(content, tool_bytes);
    assert_ne!(content, word_mid);
    std::fs::remove_dir_all(&out_dir).expect("clean up output dir");
}

#[test]
fn run_flow_writes_aborted_report_when_create_session_returns_a_rejected_upload_url() {
    let mock = MockProbe::start();
    let started = "2026-12-23T12:25:00Z";
    let compact = started.replace([':', '-'], "");
    let word_marker_1 = format!("WORD-PROBE-SAVE-1-{compact}");
    let baseline = docx_with_text(&["baseline paragraph"]);
    let after_word = docx_with_text(&["baseline paragraph", &word_marker_1]);
    mock.set_initial_doc("\"etag-1\"", &baseline);
    mock.use_invalid_upload_url();

    let on_ask = |prompt: &str, _optional: bool| -> Result<Option<String>, String> {
        if prompt.contains("har gemt") {
            mock.set_doc("\"etag-2\"", &after_word);
            Ok(Some(String::new()))
        } else {
            Err(format!("uventet prompt i ugyldig uploadUrl-test: {prompt}"))
        }
    };
    let mut ui = ScriptedUi { on_ask, said: Vec::new() };
    let out_dir = temp_out_dir("invalid-upload-url");
    let config = RunConfig {
        mode: ProbeMode::Deferred,
        commit_style: Some(CommitStyle::PersonalParentPut),
        drive_id: "drive-1".into(),
        item: ItemSelector::Id("item-1".into()),
        local_file: None,
        out_dir: out_dir.clone(),
        word_version: None,
        autosave: None,
    };
    let probe = client(&mock);
    let graph = GraphClient::with_base(&mock.base_url(), "token-secret").expect("graph client");
    let clock = || started.to_string();
    let output = run_probe(&probe, &graph, &config, &mut ui, &clock).expect("aborted run still writes a report");
    let message = output.aborted.as_deref().expect("aborted message");
    assert!(message.contains("upload-session blev ikke oprettet"), "{message}");
    let report = &output.report;
    assert_eq!(report.session_create.status, None);
    let create_error = report.session_create.trace.error.as_deref().expect("create error");
    assert!(create_error.contains("upload URL must use https"), "{create_error}");
    assert!(report.upload.is_none());
    assert!(report.commit.is_none());
    assert_eq!(report.metadata_traces.len(), 2);
    assert_eq!(report.assessment.verdict, "no-go-mid-session-not-rejected");
    assert!(!report.assessment.auto_upload_allowed);
    assert!(report.notes.iter().any(|note| note.contains("createUploadSession kunne ikke udføres")), "{:?}", report.notes);
    assert!(std::fs::read_to_string(&output.json_path).expect("JSON report").contains("\"autoUploadAllowed\": false"));
    assert!(ui.said.iter().any(|line| line.contains("Resultat (afbrudt før upload)")));
    let requests = mock.requests();
    assert!(!requests.iter().any(|request| request.starts_with("PUT /upload/") || request.starts_with("POST /upload/")));
    std::fs::remove_dir_all(&out_dir).expect("clean up output dir");
}

#[test]
fn run_probe_rejects_inconsistent_mode_and_commit_style_before_any_write() {
    let mock = MockProbe::start();
    let probe = client(&mock);
    let graph = GraphClient::with_base(&mock.base_url(), "token-secret").expect("graph client");
    let out_dir = temp_out_dir("invalid-config");
    std::fs::remove_dir_all(&out_dir).expect("remove pre-created temp dir");
    let base = RunConfig {
        mode: ProbeMode::Simple,
        commit_style: Some(CommitStyle::PersonalParentPut),
        drive_id: "drive-1".into(),
        item: ItemSelector::Id("item-1".into()),
        local_file: None,
        out_dir: out_dir.clone(),
        word_version: None,
        autosave: None,
    };
    let on_ask = |prompt: &str, _optional: bool| -> Result<Option<String>, String> { Err(format!("uventet prompt: {prompt}")) };
    let mut ui = ScriptedUi { on_ask, said: Vec::new() };
    let started = "2026-12-23T12:30:00Z";
    let clock = || started.to_string();
    let err = run_probe(&probe, &graph, &base, &mut ui, &clock).expect_err("simple with commit style");
    assert!(err.contains("commit-stil"), "{err}");
    let deferred_without_style = RunConfig { mode: ProbeMode::Deferred, commit_style: None, ..base.clone() };
    let err = run_probe(&probe, &graph, &deferred_without_style, &mut ui, &clock).expect_err("deferred without commit style");
    assert!(err.contains("commit-stil"), "{err}");
    assert!(mock.requests().is_empty(), "validation must stop before Graph calls: {:?}", mock.requests());
    assert!(!out_dir.exists(), "validation must stop before creating the output directory");
}
