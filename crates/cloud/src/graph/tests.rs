//! Tests of the Microsoft 365 connection against the mock sign-in and Graph server.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use super::testserver::{GRAPH_FILE_BYTES, MockGraph, TokenMode};
use super::*;
use crate::Error;

fn oauth(mock: &MockGraph) -> OAuthClient {
    let config = OAuthConfig::new("quill-test-client", "common").unwrap().with_authority(&mock.address()).unwrap();
    OAuthClient::new(config).unwrap()
}

fn graph(mock: &MockGraph) -> GraphClient {
    GraphClient::with_base(&mock.base_url(), "access-token-1").unwrap()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "quill-graph-tokens-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sample_tokens() -> TokenSet {
    TokenSet {
        access_token: "access-secret".into(),
        refresh_token: "refresh-secret".into(),
        token_type: "Bearer".into(),
        scope: DEFAULT_SCOPE.into(),
        expires_at: 2_000_000_000,
    }
}

#[test]
fn device_code_start_returns_instructions_and_sends_no_bearer() {
    let mock = MockGraph::start();
    let client = oauth(&mock);
    let code = client.start_device_code().expect("device code");
    assert_eq!(code.user_code, "ABCD-EFGH");
    assert_eq!(code.verification_uri, "https://microsoft.com/devicelogin");
    assert_eq!(code.expires_in, 900);
    assert_eq!(code.interval, 5);
    assert!(code.message.contains("ABCD-EFGH"), "{}", code.message);
    assert_eq!(code.device_code, "device-code-1");
    assert!(!format!("{code:?}").contains("device-code-1"));

    let seen = mock.seen();
    let request = seen.iter().find(|r| r.starts_with("POST /common/oauth2/v2.0/devicecode")).expect("device code request");
    assert!(request.contains("client_id=quill-test-client"), "{request}");
    assert!(request.contains("scope=Files.Read%20offline_access"), "{request}");
    assert!(!request.to_ascii_lowercase().contains("authorization:"), "{request}");
}

#[test]
fn polling_reports_pending_then_tokens_and_hides_secrets_in_debug() {
    let mock = MockGraph::start();
    let client = oauth(&mock);
    let code = client.start_device_code().expect("device code");

    assert_eq!(client.poll_device_code(&code).unwrap(), DeviceCodePoll::Pending { interval: 5 });
    let DeviceCodePoll::Authorized(tokens) = client.poll_device_code(&code).expect("second poll") else {
        panic!("the second poll must return tokens");
    };
    assert_eq!(tokens.access_token, "access-token-1");
    assert_eq!(tokens.refresh_token, "refresh-token-1");
    assert_eq!(tokens.token_type, "Bearer");
    assert_eq!(tokens.scope, "Files.Read offline_access");
    assert!(tokens.expires_at > 1_700_000_000);
    assert!(!tokens.is_expired(1_700_000_000));
    assert!(tokens.needs_refresh(tokens.expires_at, 0));
    let debug = format!("{tokens:?}");
    assert!(!debug.contains("access-token-1"), "{debug}");
    assert!(!debug.contains("refresh-token-1"), "{debug}");

    let seen = mock.seen();
    let poll = seen.iter().find(|r| r.starts_with("POST /common/oauth2/v2.0/token")).expect("token request");
    assert!(poll.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"), "{poll}");
    assert!(poll.contains("client_id=quill-test-client"), "{poll}");
    assert!(poll.contains("device_code=device-code-1"), "{poll}");
    assert!(!poll.to_ascii_lowercase().contains("authorization:"), "{poll}");
}

#[test]
fn slow_down_asks_for_a_longer_poll_interval() {
    let mock = MockGraph::start_with(TokenMode::SlowDownThenAuthorized);
    let client = oauth(&mock);
    let code = client.start_device_code().expect("device code");
    assert_eq!(client.poll_device_code(&code).unwrap(), DeviceCodePoll::Pending { interval: 10 });
    assert!(matches!(client.poll_device_code(&code).unwrap(), DeviceCodePoll::Authorized(_)));
}

#[test]
fn declined_and_expired_sign_in_are_reported_separately() {
    for (mode, expected) in [(TokenMode::Declined, DeviceCodePoll::Declined), (TokenMode::Expired, DeviceCodePoll::Expired)] {
        let mock = MockGraph::start_with(mode);
        let client = oauth(&mock);
        let code = client.start_device_code().expect("device code");
        assert_eq!(client.poll_device_code(&code).unwrap(), expected);
    }
}

#[test]
fn refresh_rotates_tokens_and_reports_an_expired_refresh_token() {
    let mock = MockGraph::start();
    let client = oauth(&mock);
    let fresh = client.refresh("refresh-token-1").expect("refresh");
    assert_eq!(fresh.access_token, "access-token-2");
    assert_eq!(fresh.refresh_token, "refresh-token-2");

    let error = client.refresh("stale").expect_err("stale refresh token");
    assert!(matches!(error, Error::Status { status: 400, .. }), "{error:?}");
    assert!(error.to_string().contains("invalid_grant"), "{error}");

    let seen = mock.seen();
    let request = seen.iter().find(|r| r.starts_with("POST /common/oauth2/v2.0/token")).expect("refresh request");
    assert!(request.contains("grant_type=refresh_token"), "{request}");
    assert!(request.contains("refresh_token=refresh-token-1"), "{request}");
    assert!(request.contains("scope=Files.Read%20offline_access"), "{request}");
    assert!(!request.to_ascii_lowercase().contains("authorization:"), "{request}");
}

#[test]
fn long_device_codes_and_refresh_tokens_are_accepted() {
    let mock = MockGraph::start();
    let client = oauth(&mock);
    let long_code = DeviceCode {
        user_code: "ABCD-EFGH".into(),
        verification_uri: "https://microsoft.com/devicelogin".into(),
        expires_in: 900,
        interval: 5,
        message: "Sign in".into(),
        device_code: "d".repeat(1500),
    };
    assert_eq!(client.poll_device_code(&long_code).unwrap(), DeviceCodePoll::Pending { interval: 5 });
    assert!(matches!(client.poll_device_code(&long_code).unwrap(), DeviceCodePoll::Authorized(_)));

    let long_refresh = "r".repeat(1500);
    let fresh = client.refresh(&long_refresh).expect("long refresh token");
    assert_eq!(fresh.access_token, "access-token-2");
    let seen = mock.seen();
    let token_request = seen.iter().find(|r| r.starts_with("POST /common/oauth2/v2.0/token")).expect("token request");
    assert!(token_request.contains(&format!("device_code={}", "d".repeat(1500))), "the full long device code must be sent");
    let refresh_request = seen.iter().rfind(|r| r.starts_with("POST /common/oauth2/v2.0/token")).expect("refresh request");
    assert!(refresh_request.contains(&format!("refresh_token={long_refresh}")), "the full long refresh token must be sent");
}

#[test]
fn sign_in_configuration_rejects_bad_values_and_plain_remote_http() {
    assert!(OAuthConfig::new("", "common").is_err());
    assert!(OAuthConfig::new("client id", "common").is_err());
    assert!(OAuthConfig::new("client", "").is_err());
    assert!(OAuthConfig::new("client", "../tenant").is_err());
    assert!(OAuthConfig::new("client", "tenant/name").is_err());
    let config = OAuthConfig::new("client", "common").unwrap();
    assert_eq!(config.scope, DEFAULT_SCOPE);
    assert_eq!(config.authority, "https://login.microsoftonline.com");
    assert!(config.clone().with_scope("").is_err());
    assert!(config.clone().with_scope("Files.Read\nUser.Read").is_err());
    assert!(config.clone().with_authority("http://login.microsoftonline.com").is_err());
    assert_eq!(config.with_authority("https://login.microsoftonline.com/").unwrap().authority, "https://login.microsoftonline.com");
}

#[test]
fn tokens_are_saved_privately_and_removed() {
    let dir = Scratch::new();
    let store = MicrosoftTokenStore::new(&dir.0);
    assert_eq!(store.load().unwrap(), None);
    assert_eq!(store.path().file_name().unwrap(), std::ffi::OsStr::new(TOKEN_FILE_NAME));

    let temp = dir.0.join(format!("{TOKEN_FILE_NAME}.new"));
    let tokens = sample_tokens();
    store.save(&tokens).unwrap();
    assert_eq!(store.load().unwrap(), Some(tokens.clone()));
    assert!(!temp.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(store.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "the token file is readable by others: {mode:o}");
    }
    // A stale temporary file from a crashed save is removed on load and on clear.
    std::fs::write(&temp, b"stale tokens").unwrap();
    assert_eq!(store.load().unwrap(), Some(tokens.clone()));
    assert!(!temp.exists());
    std::fs::write(&temp, b"stale tokens").unwrap();
    store.clear().unwrap();
    assert_eq!(store.load().unwrap(), None);
    assert!(!temp.exists());
    store.clear().unwrap();
}

#[test]
fn a_broken_token_file_is_reported_not_ignored() {
    let dir = Scratch::new();
    let store = MicrosoftTokenStore::new(&dir.0);
    std::fs::write(store.path(), b"not json").unwrap();
    let error = store.load().unwrap_err();
    assert!(matches!(error, Error::Io(_)), "{error:?}");
}

#[test]
fn metadata_and_download_send_the_bearer_token_to_graph() {
    let mock = MockGraph::start();
    let client = graph(&mock);
    let item = client.get_item("drive-1", "item-1").expect("metadata");
    assert_eq!(item.id, "item-1");
    assert_eq!(item.name, "Thesis.docx");
    assert_eq!(item.size, GRAPH_FILE_BYTES.len() as u64);
    assert_eq!(item.etag(), Some("\"etag-1\""));
    assert!(item.is_docx());
    assert!(!item.is_folder());
    assert_eq!(item.web_url.as_deref(), Some("https://contoso.sharepoint.com/sites/Docs/Shared%20Documents/Thesis.docx"));
    assert_eq!(item.last_modified_date_time.as_deref(), Some("2026-12-23T10:00:00Z"));
    let parent = item.parent_reference.as_ref().expect("parent reference");
    assert_eq!(parent.drive_id.as_deref(), Some("drive-1"));
    assert_eq!(parent.id.as_deref(), Some("parent-1"));
    assert_eq!(parent.path.as_deref(), Some("/drive/root:/Docs"));
    assert_eq!(parent.name.as_deref(), Some("Docs"));

    let downloaded = client.download_item("drive-1", "item-1").expect("download");
    assert_eq!(downloaded.bytes, GRAPH_FILE_BYTES);
    assert_eq!(downloaded.item.etag(), Some("\"etag-1\""));
    assert_eq!(client.download_content("drive-1", "item-1").expect("content"), GRAPH_FILE_BYTES);

    let seen = mock.seen();
    let meta_requests: Vec<_> = seen.iter().filter(|r| r.starts_with("GET /v1.0/drives/drive-1/items/item-1?")).collect();
    assert!(meta_requests.len() >= 2, "metadata is read before and after the content: {seen:?}");
    for meta in &meta_requests {
        assert!(meta.contains("$select="), "{meta}");
        assert!(meta.to_ascii_lowercase().contains("authorization: bearer access-token-1"), "{meta}");
    }
    let content = seen
        .iter()
        .find(|r| r.starts_with("GET /v1.0/drives/drive-1/items/item-1/content "))
        .expect("content request");
    assert!(content.to_ascii_lowercase().contains("authorization: bearer access-token-1"), "{content}");
    let preauthenticated = seen
        .iter()
        .find(|r| r.starts_with("GET /download/item-1?token=preauth-secret "))
        .expect("preauthenticated download");
    assert!(
        !preauthenticated.to_ascii_lowercase().contains("authorization:"),
        "the bearer token must not go to the download URL: {preauthenticated}"
    );
    assert!(!preauthenticated.contains("access-token-1"), "{preauthenticated}");
}

#[test]
fn metadata_by_path_encodes_spaces_and_rejects_traversal() {
    let mock = MockGraph::start();
    let client = graph(&mock);
    let item = client.get_item_by_path("drive-1", "Docs/Thesis 2026.docx").expect("metadata by path");
    assert_eq!(item.id, "item-path");
    assert_eq!(item.name, "Thesis 2026.docx");
    let spaced = client.get_item_by_path("drive-1", "Docs/ Notes 2026.docx").expect("metadata for a name with a leading space");
    assert_eq!(spaced.id, "item-path");

    let before = mock.seen().len();
    assert!(matches!(client.get_item_by_path("drive-1", "../secret.docx"), Err(Error::Config(_))));
    assert!(matches!(client.get_item_by_path("drive-1", "Docs//Thesis.docx"), Err(Error::Config(_))));
    assert!(matches!(client.get_item_by_path("drive-1", "Docs\\Thesis.docx"), Err(Error::Config(_))));
    assert_eq!(mock.seen().len(), before, "a refused path must not reach the server");

    let seen = mock.seen();
    assert!(
        seen.iter().any(|r| r.starts_with("GET /v1.0/drives/drive-1/root:/Docs/Thesis%202026.docx?$select=")),
        "{seen:?}"
    );
    assert!(
        seen.iter().any(|r| r.starts_with("GET /v1.0/drives/drive-1/root:/Docs/%20Notes%202026.docx?$select=")),
        "a leading space in a file name must be encoded, not trimmed: {seen:?}"
    );
}

#[test]
fn one_drive_me_and_share_point_drive_ids_are_sent_correctly() {
    let mock = MockGraph::start();
    let client = graph(&mock);
    assert_eq!(client.get_item("me", "item-1").unwrap().id, "item-1");
    assert_eq!(client.get_item("b!sharepoint-drive", "item-1").unwrap().id, "item-1");
    let seen = mock.seen();
    assert!(seen.iter().any(|r| r.starts_with("GET /v1.0/me/drive/items/item-1?")), "{seen:?}");
    assert!(seen.iter().any(|r| r.starts_with("GET /v1.0/drives/b%21sharepoint-drive/items/item-1?")), "{seen:?}");
}

#[test]
fn download_that_changes_during_fetch_is_refused_after_one_retry() {
    let mock = MockGraph::start();
    let client = graph(&mock);
    let error = client.download_item("drive-1", "item-changing").expect_err("changing item");
    assert!(matches!(error, Error::Protocol(_)), "{error:?}");
    assert!(error.to_string().contains("changed"), "{error}");
    let seen = mock.seen();
    let content_gets = seen
        .iter()
        .filter(|r| r.starts_with("GET /v1.0/drives/drive-1/items/item-changing/content "))
        .count();
    assert_eq!(content_gets, 2);
    let metadata_gets = seen.iter().filter(|r| r.starts_with("GET /v1.0/drives/drive-1/items/item-changing?")).count();
    assert_eq!(metadata_gets, 4, "metadata is read before and after each attempt: {seen:?}");
}

#[test]
fn download_with_wrong_size_and_no_etag_is_refused() {
    let mock = MockGraph::start();
    let client = graph(&mock);
    let error = client.download_item("drive-1", "item-size").expect_err("wrong size");
    assert!(matches!(error, Error::Protocol(_)), "{error:?}");
    assert!(error.to_string().contains("changed"), "{error}");
    let content_gets = mock
        .seen()
        .iter()
        .filter(|r| r.starts_with("GET /v1.0/drives/drive-1/items/item-size/content "))
        .count();
    assert_eq!(content_gets, 2);
}

#[test]
fn a_download_redirect_to_plain_remote_http_is_refused() {
    let mock = MockGraph::start();
    let client = graph(&mock);
    let error = client.download_content("drive-1", "item-bad-redirect").expect_err("unsafe redirect");
    assert!(matches!(error, Error::Protocol(_)), "{error:?}");
    assert!(error.to_string().contains("https"), "{error}");
    assert!(!mock.seen().iter().any(|r| r.starts_with("GET /download/")), "the redirect target must not be requested");
}

#[test]
fn a_missing_file_is_reported_without_leaking_the_token() {
    let mock = MockGraph::start();
    let client = graph(&mock);
    let error = client.get_item("drive-1", "missing").expect_err("missing item");
    assert!(matches!(error, Error::Status { status: 404, .. }), "{error:?}");
    assert!(error.to_string().contains("no such file"), "{error}");
    assert!(!error.to_string().contains("access-token-1"), "{error}");
    assert!(matches!(client.download_content("drive-1", "missing"), Err(Error::Status { status: 404, .. })));
}

#[test]
fn graph_configuration_requires_a_token_and_https() {
    let mock = MockGraph::start();
    assert!(GraphClient::with_base(&mock.base_url(), "").is_err());
    assert!(GraphClient::with_base(&mock.base_url(), "bad\ntoken").is_err());
    assert!(GraphClient::with_base("http://graph.microsoft.com/v1.0", "token").is_err());
    assert!(GraphClient::with_base("https://graph.microsoft.com/v1.0", "token").is_ok());
    assert!(GraphClient::new("token").is_ok());
}
