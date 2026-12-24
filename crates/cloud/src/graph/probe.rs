//! Isolated Phase 0 upload probe for Microsoft Graph.
//!
//! This module is compiled only with the `phase0-probe` feature, and the example
//! `m365_upload_probe` is its only consumer. The normal cloud client stays read-only and the
//! automatic upload gate in `wordcraft-engine` stays `false`.
//!
//! The probe records raw HTTP status, ETag and version information for the comparison between:
//!
//! * `deferCommit: true` with an explicit conditional commit, and
//! * an ordinary upload session with `If-Match` at session creation.
//!
//! Preauthenticated upload URLs and OAuth tokens are never written to a trace. Every call keeps
//! the upload URL in memory only for the next request and replaces it in recorded output.

pub mod report;
pub mod run;

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use super::client::{DriveItem, GRAPH_BASE_URL};
use super::util::{
    GRAPH_METADATA_LIMIT, clean_access_token, clean_base, clean_preauthenticated_url, clean_relative_path, clean_text, drive_prefix,
    encode_component, is_ok, item_metadata_url, path_metadata_url,
};
use crate::Error;
use crate::http::{Http, Reply};

/// Delegated scope the probe needs. Write access is deliberately not the normal app scope.
pub const PROBE_SCOPE: &str = "Files.ReadWrite offline_access";

/// Does a granted scope string include `Files.ReadWrite` or `Files.ReadWrite.All`? The narrower
/// `Files.ReadWrite.AppFolder` token is not enough for `createUploadSession` on an existing file.
pub fn scope_grants_file_write(scope: &str) -> bool {
    scope.split_whitespace().any(|token| token.eq_ignore_ascii_case("Files.ReadWrite") || token.eq_ignore_ascii_case("Files.ReadWrite.All"))
}

const MAX_UPLOAD_RESPONSE_BYTES: u64 = 1024 * 1024;
const MAX_VERSIONS_BYTES: u64 = 4 * 1024 * 1024;
/// Microsoft Graph rejects a single upload PUT of 60 MiB or larger.
pub const MAX_SINGLE_PUT_BYTES: usize = 60 * 1024 * 1024 - 1;
const MAX_TRACE_BODY_CHARS: usize = 4096;
const MAX_PREAUTH_URL_CHARS: usize = 16 * 1024;

/// The two upload-session modes compared in Phase 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProbeMode {
    /// `deferCommit: true`; the final bytes do not publish until an explicit commit request.
    Deferred,
    /// The ordinary upload session; the final byte range commits automatically.
    Simple,
}

impl ProbeMode {
    /// Stable key for reports and command lines.
    pub fn key(self) -> &'static str {
        match self {
            ProbeMode::Deferred => "deferred",
            ProbeMode::Simple => "simple",
        }
    }
}

/// How an explicit commit is attempted after a `deferCommit` upload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CommitStyle {
    /// The documented OneDrive Personal form: `PUT` to the parent path with
    /// `@microsoft.graph.sourceUrl` and `If-Match`.
    PersonalParentPut,
    /// The documented OneDrive for Business/SharePoint form: a zero-length `POST` to the upload
    /// URL. Microsoft documents no conditional header for this call, so the probe sends none.
    BusinessPost,
}

impl CommitStyle {
    /// Stable key for reports and command lines.
    pub fn key(self) -> &'static str {
        match self {
            CommitStyle::PersonalParentPut => "personal-parent-put",
            CommitStyle::BusinessPost => "business-post",
        }
    }
}

/// One HTTP header recorded in a trace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub name: String,
    pub value: String,
}

/// What one request and answer looked like, with secrets removed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpTrace {
    /// UTC timestamp when the request was sent.
    pub at: String,
    /// Short name of the test step.
    pub step: String,
    pub method: String,
    /// Request URL; preauthenticated upload URLs are replaced with a placeholder.
    pub url: String,
    pub request_headers: Vec<Header>,
    /// JSON request body with upload URLs redacted, or a short binary summary.
    pub request_body: Option<String>,
    /// HTTP status, when a response arrived.
    pub status: Option<u16>,
    /// ETag from the response header or the returned driveItem.
    pub response_etag: Option<String>,
    /// Version id when Graph returned one in the body.
    pub response_version_id: Option<String>,
    /// Selected response headers only (no cookies or preauthenticated URLs).
    pub response_headers: Vec<Header>,
    /// Truncated, sanitised response body.
    pub response_body: String,
    /// Parsed Graph error or a short transport error, with secrets removed.
    pub error: Option<String>,
}

/// A call that can return a non-2xx answer without losing the HTTP trace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call<T> {
    pub value: Option<T>,
    pub trace: HttpTrace,
}

/// One version entry from Graph's `/versions` endpoint.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveVersion {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub last_modified_date_time: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
}

/// A created upload session. The upload URL is kept private and never serialised by this type.
#[derive(Clone)]
pub struct CreatedSession {
    upload_url: Option<Zeroizing<String>>,
    pub expiration_date_time: Option<String>,
    pub trace: HttpTrace,
}

impl CreatedSession {
    /// The preauthenticated upload URL, for the next request only. Do not log it.
    pub fn upload_url(&self) -> Option<&str> {
        self.upload_url.as_deref().map(String::as_str)
    }

    /// The HTTP status of the create-session request.
    pub fn status(&self) -> Option<u16> {
        self.trace.status
    }
}

impl fmt::Debug for CreatedSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatedSession")
            .field("upload_url", &self.upload_url.as_ref().map(|_| "<redacted>"))
            .field("expiration_date_time", &self.expiration_date_time)
            .field("trace", &self.trace)
            .finish()
    }
}

/// Inputs to the Go/No-Go assessment. The tool never sets the gate itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerdictInput {
    /// HTTP status when an upload session was created with the baseline ETag after Word saved.
    pub stale_create_status: Option<u16>,
    /// HTTP status of the final byte-range PUT in the mid-session Word-save test.
    pub mid_session_put_status: Option<u16>,
    /// HTTP status of the explicit commit (deferred mode only).
    pub commit_status: Option<u16>,
    /// Does the downloaded file after the attempt still match the Word mid-session save?
    pub after_matches_word_save: Option<bool>,
    /// Does the downloaded file after the attempt match the probe's uploaded change?
    pub after_matches_tool_upload: Option<bool>,
}

/// The tool's factual assessment. Even a candidate is not a Go decision: a human-reviewed gate
/// report and a separate code change are required before `AUTO_UPLOAD_ALLOWED` can change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeAssessment {
    pub stale_create_rejected_412: bool,
    pub mid_session_rejected_412: bool,
    pub overwrite_observed: bool,
    pub word_save_preserved: Option<bool>,
    pub verdict: String,
    pub verdict_da: String,
    pub manual_review_required: bool,
    pub auto_upload_allowed: bool,
}

/// Assess the observed statuses and post-check hashes. This is deliberately conservative:
/// any overwrite, any non-412 rejection, or any uncertainty is No-Go.
pub fn assess(input: &VerdictInput, mode: ProbeMode) -> ProbeAssessment {
    let stale_rejected = input.stale_create_status == Some(412);
    // In deferred mode the final byte PUT (usually 202) is not the conditional commit; only an
    // explicit commit attempt can satisfy the mid-session Word-save check.
    let rejection_status = match mode {
        ProbeMode::Deferred => input.commit_status,
        ProbeMode::Simple => input.mid_session_put_status,
    };
    let mid_rejected = rejection_status == Some(412);
    let overwrite_observed = input.after_matches_tool_upload == Some(true) && input.after_matches_word_save == Some(false);
    let word_save_preserved = input.after_matches_word_save;
    let (verdict, verdict_da) = if overwrite_observed {
        ("no-go-overwrite-observed", "NO-GO: Word-gemningen blev overskrevet af uploaden")
    } else if !stale_rejected {
        ("no-go-stale-session-not-rejected", "NO-GO: forældet session efter Word-gemning blev ikke afvist med 412")
    } else if !mid_rejected {
        ("no-go-mid-session-not-rejected", "NO-GO: Word-gemning mellem session og commit blev ikke afvist med 412")
    } else if word_save_preserved != Some(true) {
        ("no-go-word-save-not-preserved", "NO-GO: efterkontrol kunne ikke bekræfte, at Words gemte version stadig er gældende")
    } else {
        ("candidate-for-manual-go-review", "KANDIDAT TIL MANUEL GO-GENNEMGANG – automatisk upload er stadig låst")
    };
    ProbeAssessment {
        stale_create_rejected_412: stale_rejected,
        mid_session_rejected_412: mid_rejected,
        overwrite_observed,
        word_save_preserved,
        verdict: verdict.into(),
        verdict_da: verdict_da.into(),
        manual_review_required: true,
        auto_upload_allowed: false,
    }
}

/// Raw Microsoft Graph client for the Phase 0 probe. Only compiled with `phase0-probe`.
pub struct ProbeClient {
    base: String,
    http: Http,
    uploads: Http,
}

impl ProbeClient {
    /// A probe client for Microsoft Graph's public endpoint.
    pub fn new(access_token: &str) -> Result<Self, Error> {
        Self::with_base(GRAPH_BASE_URL, access_token)
    }

    /// A probe client for another Graph-compatible base address. HTTPS is required except for
    /// loopback mock servers in tests and `testkit` builds.
    pub fn with_base(base_url: &str, access_token: &str) -> Result<Self, Error> {
        let base = clean_base(base_url, "the Microsoft Graph address")?;
        let token = clean_access_token(access_token)?;
        let http = Http::no_redirects(format!("Bearer {token}"), false, None)?;
        let uploads = Http::no_redirects(String::new(), false, None)?;
        Ok(Self { base, http, uploads })
    }

    /// Read item metadata, including `parentReference`, and record the HTTP answer.
    pub fn get_item(&self, drive_id: &str, item_id: &str) -> Result<Call<DriveItem>, Error> {
        let url = item_metadata_url(&self.base, drive_id, item_id)?;
        self.get_item_url("get_item", &url)
    }

    /// Read metadata for a file by its path inside a drive, e.g. `Docs/Thesis.docx`.
    pub fn get_item_by_path(&self, drive_id: &str, path: &str) -> Result<Call<DriveItem>, Error> {
        let url = path_metadata_url(&self.base, drive_id, path)?;
        self.get_item_url("get_item_by_path", &url)
    }

    fn get_item_url(&self, step: &str, url: &str) -> Result<Call<DriveItem>, Error> {
        let headers = [("Accept", "application/json")];
        let reply = self.http.request("GET", url, &headers, None, GRAPH_METADATA_LIMIT)?;
        let parsed: Option<DriveItem> =
            if is_ok(reply.status) { serde_json::from_slice::<DriveItem>(&reply.body).ok().filter(|item| !item.id.trim().is_empty()) } else { None };
        let mut trace = trace_from_reply(step, "GET", url, authenticated_headers(&headers), None, &reply, None);
        if is_ok(reply.status) && parsed.is_none() {
            trace.error = Some("the Microsoft Graph metadata answer could not be read".into());
        }
        Ok(Call { value: parsed, trace })
    }

    /// Create an upload session for an existing item. `expected_etag` is sent as `If-Match`.
    pub fn create_upload_session(&self, drive_id: &str, item_id: &str, expected_etag: &str, mode: ProbeMode) -> Result<CreatedSession, Error> {
        let etag = clean_etag(expected_etag)?;
        let drive = drive_prefix(drive_id)?;
        let item = encode_component(item_id.trim(), "item id")?;
        let url = format!("{}{drive}/items/{item}/createUploadSession", self.base);
        let mut body = Map::new();
        let mut item_props = Map::new();
        item_props.insert("@microsoft.graph.conflictBehavior".into(), json!("replace"));
        body.insert("item".into(), Value::Object(item_props));
        if mode == ProbeMode::Deferred {
            body.insert("deferCommit".into(), json!(true));
        }
        let body_value = Value::Object(body);
        let body_bytes =
            serde_json::to_vec(&body_value).map_err(|e| Error::Protocol(format!("the upload session request could not be written: {e}")))?;
        let logged_body = body_value.to_string();
        let headers = [("Accept", "application/json"), ("Content-Type", "application/json"), ("If-Match", etag.as_str())];
        let reply = self.http.request("POST", &url, &headers, Some(&body_bytes), MAX_UPLOAD_RESPONSE_BYTES)?;
        let parsed = serde_json::from_slice::<Value>(&reply.body).ok();
        let mut upload_url = None;
        let mut expiration = None;
        if is_ok(reply.status)
            && let Some(value) = &parsed
        {
            upload_url = value.get("uploadUrl").and_then(Value::as_str).map(clean_upload_url).transpose()?;
            expiration = value.get("expirationDateTime").and_then(Value::as_str).map(|s| clean_text(s, 80));
        }
        let mut trace = trace_from_reply("create_upload_session", "POST", &url, authenticated_headers(&headers), Some(logged_body), &reply, None);
        if is_ok(reply.status) && upload_url.is_none() {
            trace.error = Some("the upload session answer has no valid uploadUrl".into());
        }
        Ok(CreatedSession { upload_url: upload_url.map(Zeroizing::new), expiration_date_time: expiration, trace })
    }

    /// Upload the whole file as one final byte range to the preauthenticated upload URL.
    ///
    /// No Authorization header is sent. For `deferCommit: true` the answer is normally `202
    /// Accepted`; for an ordinary session the final PUT auto-commits and normally answers
    /// `200 OK` or `201 Created`.
    pub fn put_upload_bytes(&self, upload_url: &str, bytes: &[u8]) -> Result<HttpTrace, Error> {
        if bytes.is_empty() {
            return Err(Error::Config("the probe file is empty".into()));
        }
        if bytes.len() > MAX_SINGLE_PUT_BYTES {
            return Err(Error::Config(format!(
                "the probe file is {} bytes; a single PUT must be below 60 MiB ({} bytes)",
                bytes.len(),
                MAX_SINGLE_PUT_BYTES
            )));
        }
        let upload_url = clean_upload_url(upload_url)?;
        let range = format!("bytes 0-{}/{}", bytes.len() - 1, bytes.len());
        let headers = [("Content-Type", "application/octet-stream"), ("Content-Range", range.as_str())];
        let reply = self
            .uploads
            .request("PUT", &upload_url, &headers, Some(bytes), MAX_UPLOAD_RESPONSE_BYTES)
            .map_err(|e| sanitized_error(e, &upload_url))?;
        let logged = format!("<binary {} bytes>", bytes.len());
        Ok(trace_from_reply(
            "put_final_bytes",
            "PUT",
            "<redacted preauthenticated uploadUrl>",
            plain_headers(&headers),
            Some(logged),
            &reply,
            Some(&upload_url),
        ))
    }

    /// Attempt the documented OneDrive Personal explicit commit with `If-Match` and
    /// `@microsoft.graph.sourceUrl`. `commit_url` must stay under this client's Graph base.
    pub fn commit_source_url(&self, commit_url: &str, file_name: &str, expected_etag: &str, upload_url: &str) -> Result<HttpTrace, Error> {
        let commit_url = self.clean_commit_url(commit_url)?;
        let etag = clean_etag(expected_etag)?;
        let file_name = clean_file_name(file_name)?;
        let upload_url = clean_upload_url(upload_url)?;
        let body = json!({
            "name": file_name,
            "@microsoft.graph.conflictBehavior": "replace",
            "@microsoft.graph.sourceUrl": upload_url,
        });
        let body_bytes = serde_json::to_vec(&body).map_err(|e| Error::Protocol(format!("the commit request could not be written: {e}")))?;
        let logged_body = redacted_json_preview(&body, Some(&upload_url));
        let headers = [("Accept", "application/json"), ("Content-Type", "application/json"), ("If-Match", etag.as_str())];
        let reply = self
            .http
            .request("PUT", &commit_url, &headers, Some(&body_bytes), MAX_UPLOAD_RESPONSE_BYTES)
            .map_err(|e| sanitized_error(e, &upload_url))?;
        Ok(trace_from_reply(
            "explicit_commit_source_url",
            "PUT",
            &commit_url,
            authenticated_headers(&headers),
            Some(logged_body),
            &reply,
            Some(&upload_url),
        ))
    }

    /// Attempt the documented OneDrive for Business/SharePoint explicit completion: a
    /// zero-length `POST` to the upload URL. The published example documents no conditional
    /// header for this call, so the probe sends none.
    pub fn commit_business_post(&self, upload_url: &str) -> Result<HttpTrace, Error> {
        let upload_url = clean_upload_url(upload_url)?;
        let reply = self.uploads.request("POST", &upload_url, &[], None, MAX_UPLOAD_RESPONSE_BYTES).map_err(|e| sanitized_error(e, &upload_url))?;
        Ok(trace_from_reply(
            "explicit_commit_business_post",
            "POST",
            "<redacted preauthenticated uploadUrl>",
            Vec::new(),
            Some("<zero-length body>".into()),
            &reply,
            Some(&upload_url),
        ))
    }

    /// Build the documented parent-path commit URL for OneDrive Personal from Graph's
    /// `parentReference.path` (for example `/drive/root:/Documents`).
    ///
    /// Graph may return the parent path already percent-escaped; existing escapes are decoded
    /// once and then re-encoded segment by segment, so names with spaces or non-ASCII letters
    /// are not double-encoded. The run flow requires `parentReference.path` for this style and
    /// records No-Go when Graph does not return it.
    pub fn personal_parent_commit_url(&self, drive_id: &str, parent_reference_path: &str) -> Result<String, Error> {
        let drive = drive_prefix(drive_id)?;
        let suffix = parent_reference_path.split_once("root:").map(|(_, rest)| rest).unwrap_or(parent_reference_path).trim_end_matches('/');
        let suffix = decode_parent_path(suffix)?;
        let suffix = clean_relative_path(&suffix)?;
        if suffix.is_empty() { Ok(format!("{}{drive}/root", self.base)) } else { Ok(format!("{}{drive}/root:/{suffix}", self.base)) }
    }

    /// List the item's versions so the report can show what Graph kept.
    pub fn list_versions(&self, drive_id: &str, item_id: &str) -> Result<Call<Vec<DriveVersion>>, Error> {
        let drive = drive_prefix(drive_id)?;
        let item = encode_component(item_id.trim(), "item id")?;
        let url = format!("{}{drive}/items/{item}/versions", self.base);
        let headers = [("Accept", "application/json")];
        let reply = self.http.request("GET", &url, &headers, None, MAX_VERSIONS_BYTES)?;
        let mut value = None;
        let mut parse_error = None;
        if is_ok(reply.status) {
            match serde_json::from_slice::<Value>(&reply.body) {
                Ok(body) => {
                    let versions = body.get("value").cloned().unwrap_or_else(|| json!([]));
                    match serde_json::from_value::<Vec<DriveVersion>>(versions) {
                        Ok(list) => value = Some(list),
                        Err(e) => parse_error = Some(format!("the versions answer could not be read: {e}")),
                    }
                }
                Err(e) => parse_error = Some(format!("the versions answer could not be read: {e}")),
            }
        }
        let mut trace = trace_from_reply("list_versions", "GET", &url, authenticated_headers(&headers), None, &reply, None);
        if let Some(error) = parse_error {
            trace.error = Some(error);
        }
        Ok(Call { value, trace })
    }

    /// Cancel an unused upload session (best effort) so abandoned bytes are not kept.
    pub fn cancel_session(&self, upload_url: &str) -> Result<HttpTrace, Error> {
        let upload_url = clean_upload_url(upload_url)?;
        let reply = self.uploads.request("DELETE", &upload_url, &[], None, MAX_UPLOAD_RESPONSE_BYTES).map_err(|e| sanitized_error(e, &upload_url))?;
        Ok(trace_from_reply("cancel_upload_session", "DELETE", "<redacted preauthenticated uploadUrl>", Vec::new(), None, &reply, Some(&upload_url)))
    }

    fn clean_commit_url(&self, raw: &str) -> Result<String, Error> {
        let url = raw.trim();
        if url.is_empty()
            || url.len() > 4096
            || url.chars().any(|c| c.is_control() || c.is_whitespace())
            || !url.starts_with(&format!("{}/", self.base))
        {
            return Err(Error::Config("the commit URL must be a Microsoft Graph URL under the configured base".into()));
        }
        Ok(url.to_string())
    }
}

fn clean_etag(raw: &str) -> Result<String, Error> {
    let etag = raw.trim();
    if etag.is_empty() {
        return Err(Error::Config("the expected ETag is empty".into()));
    }
    if etag.len() > 1024 || etag.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Error::Config("the expected ETag is not valid".into()));
    }
    Ok(etag.to_string())
}

fn clean_file_name(raw: &str) -> Result<String, Error> {
    let name = raw.trim();
    if name.is_empty() || name.len() > 255 || name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\')) {
        return Err(Error::Config("the file name is not valid".into()));
    }
    Ok(name.to_string())
}

/// Decode existing percent escapes in Graph's `parentReference.path` once, so folder names with
/// spaces or non-ASCII letters are not double-encoded when the commit URL is built.
fn decode_parent_path(raw: &str) -> Result<String, Error> {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let high = bytes.get(i + 1).and_then(|byte| hex_value(*byte));
            let low = bytes.get(i + 2).and_then(|byte| hex_value(*byte));
            let (Some(high), Some(low)) = (high, low) else {
                return Err(Error::Config("the parent path holds an invalid percent escape".into()));
            };
            decoded.push(high * 16 + low);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| Error::Config("the parent path is not valid UTF-8".into()))
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn clean_upload_url(raw: &str) -> Result<String, Error> {
    clean_preauthenticated_url(raw, "the Microsoft Graph upload URL", MAX_PREAUTH_URL_CHARS)
}

fn sanitized_error(error: Error, secret: &str) -> Error {
    match error {
        Error::Network(message) => Error::Network(redact_secret(&message, secret)),
        Error::Protocol(message) => Error::Protocol(redact_secret(&message, secret)),
        other => other,
    }
}

fn redact_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find(secret) {
        out.push_str(&rest[..pos]);
        out.push_str("<redacted>");
        rest = &rest[pos + secret.len()..];
    }
    out.push_str(rest);
    out
}

fn authenticated_headers(headers: &[(&str, &str)]) -> Vec<Header> {
    let mut out = vec![Header { name: "Authorization".into(), value: "Bearer <redacted>".into() }];
    out.extend(plain_headers(headers));
    out
}

fn plain_headers(headers: &[(&str, &str)]) -> Vec<Header> {
    headers.iter().map(|(name, value)| Header { name: (*name).to_string(), value: clean_text(value, 512) }).collect()
}

fn trace_from_reply(
    step: &str,
    method: &str,
    url: &str,
    request_headers: Vec<Header>,
    request_body: Option<String>,
    reply: &Reply,
    redact_upload: Option<&str>,
) -> HttpTrace {
    let parsed: Option<Value> = serde_json::from_slice(&reply.body).ok();
    let mut response_etag = reply.header("ETag").map(|v| clean_text(v, 256));
    let mut response_version_id = None;
    if let Some(value) = &parsed {
        if response_etag.is_none() {
            response_etag = value.get("eTag").and_then(Value::as_str).map(|v| clean_text(v, 256));
        }
        response_version_id =
            value.get("versionId").or_else(|| value.get("@microsoft.graph.versionId")).and_then(Value::as_str).map(|v| clean_text(v, 256));
    }
    let response_body = if let Some(mut value) = parsed.clone() {
        redact_value(&mut value);
        clean_text(&value.to_string(), MAX_TRACE_BODY_CHARS)
    } else {
        clean_text(&String::from_utf8_lossy(&reply.body), MAX_TRACE_BODY_CHARS)
    };
    let response_body = match redact_upload {
        Some(secret) => redact_secret(&response_body, secret),
        None => response_body,
    };
    let response_headers = reply
        .headers
        .iter()
        .filter(|(name, _)| {
            ["etag", "request-id", "client-request-id", "retry-after", "content-range", "content-type"]
                .iter()
                .any(|allowed| name.eq_ignore_ascii_case(allowed))
        })
        .map(|(name, value)| Header { name: name.clone(), value: clean_text(value, 512) })
        .collect();
    let error = if is_ok(reply.status) {
        None
    } else {
        let detail = parsed
            .as_ref()
            .and_then(|value| value.get("error"))
            .and_then(|error| {
                let code = error.get("code").and_then(Value::as_str);
                let message = error.get("message").and_then(Value::as_str);
                match (code, message) {
                    (Some(code), Some(message)) => Some(format!("{}: {}", clean_text(code, 80), clean_text(message, 300))),
                    (Some(code), None) => Some(clean_text(code, 80)),
                    (None, Some(message)) => Some(clean_text(message, 300)),
                    (None, None) => None,
                }
            })
            .unwrap_or_else(|| format!("Microsoft Graph answered HTTP {}", reply.status));
        Some(match redact_upload {
            Some(secret) => redact_secret(&detail, secret),
            None => detail,
        })
    };
    HttpTrace {
        at: utc_timestamp(),
        step: step.into(),
        method: method.into(),
        url: url.into(),
        request_headers,
        request_body,
        status: Some(reply.status),
        response_etag,
        response_version_id,
        response_headers,
        response_body,
        error,
    }
}

fn redact_value(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                let lower = key.to_ascii_lowercase();
                if lower.contains("uploadurl") || lower.contains("sourceurl") {
                    *child = Value::String("<redacted preauthenticated URL>".into());
                } else {
                    redact_value(child);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_value(item);
            }
        }
        _ => {}
    }
}

fn redacted_json_preview(value: &Value, upload_url: Option<&str>) -> String {
    let mut copy = value.clone();
    redact_value(&mut copy);
    let mut text = copy.to_string();
    if let Some(secret) = upload_url {
        text = redact_secret(&text, secret);
    }
    clean_text(&text, MAX_TRACE_BODY_CHARS)
}

/// The current UTC time in ISO 8601 form, e.g. `2026-12-23T14:05:09Z`.
pub fn utc_timestamp() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format_utc(secs)
}

fn format_utc(secs: u64) -> String {
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rem / 3_600, (rem % 3_600) / 60, rem % 60)
}

#[cfg(test)]
#[path = "probe_tests.rs"]
mod tests;
