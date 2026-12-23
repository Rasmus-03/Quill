//! A read-only Microsoft Graph client for OneDrive and SharePoint files.
//!
//! The client reads item metadata, looks up an item by path, and downloads bytes. It has no
//! upload or delete method: automatic upload stays locked behind the Phase 0 gate.
//! Redirects are not followed, so a bearer token is only ever sent to the configured Graph base.

use serde::{Deserialize, Serialize};

use super::util::{clean_base, clean_download_url, clean_relative_path, clean_text, encode_component, is_ok};
use crate::Error;
use crate::MAX_DOWNLOAD_BYTES;
use crate::http::{Http, Reply};

/// Microsoft Graph's public base address.
pub const GRAPH_BASE_URL: &str = "https://graph.microsoft.com/v1.0";
const MAX_METADATA_BYTES: u64 = 1024 * 1024;
const SELECT_FIELDS: &str = "id,name,size,eTag,cTag,webUrl,lastModifiedDateTime,createdDateTime,file,folder,parentReference";

/// A file or folder as Microsoft Graph describes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveItem {
    /// The item id inside the drive.
    #[serde(default)]
    pub id: String,
    /// The file or folder name.
    #[serde(default)]
    pub name: String,
    /// The size in bytes.
    #[serde(default)]
    pub size: u64,
    /// The entity tag for this version. Send it back on conditional requests.
    #[serde(default, rename = "eTag")]
    pub e_tag: Option<String>,
    /// The content tag, which changes when file content changes.
    #[serde(default, rename = "cTag")]
    pub c_tag: Option<String>,
    /// The browser address of the item.
    #[serde(default, rename = "webUrl")]
    pub web_url: Option<String>,
    /// When the item last changed, as Graph reports it.
    #[serde(default, rename = "lastModifiedDateTime")]
    pub last_modified_date_time: Option<String>,
    /// When the item was created, as Graph reports it.
    #[serde(default, rename = "createdDateTime")]
    pub created_date_time: Option<String>,
    /// Present on files.
    #[serde(default)]
    pub file: Option<FileFacet>,
    /// Present on folders.
    #[serde(default)]
    pub folder: Option<FolderFacet>,
}

impl DriveItem {
    /// Is this a folder?
    pub fn is_folder(&self) -> bool {
        self.folder.is_some()
    }

    /// Is this a Word document that Quill can open?
    pub fn is_docx(&self) -> bool {
        if self.is_folder() {
            return false;
        }
        let mime = self.file.as_ref().map(|f| f.mime_type.as_str()).unwrap_or_default();
        mime.eq_ignore_ascii_case("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
            || self.name.to_ascii_lowercase().ends_with(".docx")
    }

    /// The entity tag for this version, if Graph sent one.
    pub fn etag(&self) -> Option<&str> {
        self.e_tag.as_deref()
    }
}

/// The file facet of a drive item.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileFacet {
    /// The MIME type Graph reports.
    #[serde(default, rename = "mimeType")]
    pub mime_type: String,
}

/// The folder facet of a drive item.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderFacet {
    /// How many items the folder holds.
    #[serde(default, rename = "childCount")]
    pub child_count: u32,
}

/// A downloaded file: its metadata and its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadedFile {
    /// The metadata that belongs to the downloaded bytes.
    pub item: DriveItem,
    /// The file content.
    pub bytes: Vec<u8>,
}

/// Reads metadata and downloads files from OneDrive or SharePoint.
pub struct GraphClient {
    base: String,
    http: Http,
    /// An unauthenticated client for preauthenticated download URLs from a `302` redirect.
    downloads: Http,
}

impl GraphClient {
    /// A client for Microsoft Graph's public endpoint.
    pub fn new(access_token: &str) -> Result<Self, Error> {
        Self::with_base(GRAPH_BASE_URL, access_token)
    }

    /// A client for another Graph-compatible base address. Only HTTPS is accepted in normal
    /// builds; plain HTTP loopback is allowed for mock tests.
    pub fn with_base(base_url: &str, access_token: &str) -> Result<Self, Error> {
        let base = clean_base(base_url, "the Microsoft Graph address")?;
        let token = access_token.trim();
        if token.is_empty() {
            return Err(Error::Config("the Microsoft 365 access token is empty".into()));
        }
        if token.len() > 16 * 1024 || token.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(Error::Config("the Microsoft 365 access token is not valid".into()));
        }
        let http = Http::no_redirects(format!("Bearer {token}"), false, None)?;
        let downloads = Http::no_redirects(String::new(), false, None)?;
        Ok(Self { base, http, downloads })
    }

    /// Read metadata for one item in a drive. Use `me` as the drive id for the signed-in user's
    /// OneDrive, or a SharePoint drive id.
    pub fn get_item(&self, drive_id: &str, item_id: &str) -> Result<DriveItem, Error> {
        let drive = drive_prefix(drive_id)?;
        let item = encode_component(item_id.trim(), "item id")?;
        let url = format!("{}{drive}/items/{item}?$select={SELECT_FIELDS}", self.base);
        self.get_item_url(&url)
    }

    /// Read metadata for a file or folder by its path inside a drive, e.g.
    /// `Docs/Thesis.docx`.
    pub fn get_item_by_path(&self, drive_id: &str, path: &str) -> Result<DriveItem, Error> {
        let drive = drive_prefix(drive_id)?;
        let path = clean_relative_path(path)?;
        let url = if path.is_empty() {
            format!("{}{drive}/root?$select={SELECT_FIELDS}", self.base)
        } else {
            format!("{}{drive}/root:/{path}?$select={SELECT_FIELDS}", self.base)
        };
        self.get_item_url(&url)
    }

    /// Download a file's bytes without its metadata.
    pub fn download_content(&self, drive_id: &str, item_id: &str) -> Result<Vec<u8>, Error> {
        self.fetch_content(drive_id, item_id).map(|reply| reply.body)
    }

    /// Read metadata and download the file's bytes.
    ///
    /// Metadata is read before and after the content. If the item version changed during the
    /// download, or the byte count does not match the metadata, the download is tried once more
    /// and then refused instead of returning bytes that do not belong to the metadata.
    pub fn download_item(&self, drive_id: &str, item_id: &str) -> Result<DownloadedFile, Error> {
        for _ in 0..2 {
            let before = self.get_item(drive_id, item_id)?;
            let reply = self.fetch_content(drive_id, item_id)?;
            let after = self.get_item(drive_id, item_id)?;
            if !same_version(&before, &after) || reply.body.len() as u64 != before.size {
                continue;
            }
            let mut item = before;
            if item.e_tag.is_none() {
                item.e_tag = after.e_tag;
            }
            return Ok(DownloadedFile { item, bytes: reply.body });
        }
        Err(Error::Protocol("the file changed on OneDrive or SharePoint while it was downloaded; try again".into()))
    }

    fn get_item_url(&self, url: &str) -> Result<DriveItem, Error> {
        let reply = self.http.request("GET", url, &[("Accept", "application/json")], None, MAX_METADATA_BYTES)?;
        if !is_ok(reply.status) {
            return Err(graph_error(&reply));
        }
        let item: DriveItem =
            serde_json::from_slice(&reply.body).map_err(|e| Error::Protocol(format!("the Microsoft Graph answer could not be read: {e}")))?;
        if item.id.trim().is_empty() {
            return Err(Error::Protocol("the Microsoft Graph answer has no item id".into()));
        }
        Ok(item)
    }

    fn fetch_content(&self, drive_id: &str, item_id: &str) -> Result<Reply, Error> {
        let drive = drive_prefix(drive_id)?;
        let item = encode_component(item_id.trim(), "item id")?;
        let url = format!("{}{drive}/items/{item}/content", self.base);
        let reply = self.http.request("GET", &url, &[], None, MAX_DOWNLOAD_BYTES)?;
        // Microsoft Graph answers a content request with a short-lived preauthenticated URL.
        // Follow it once with the unauthenticated client, so the bearer token is never sent there.
        if reply.status == 302 {
            let location = reply
                .header("Location")
                .ok_or_else(|| Error::Protocol("Microsoft Graph sent a download redirect without an address".into()))?;
            let target = clean_download_url(location)?;
            let answer = self.downloads.request("GET", &target, &[], None, MAX_DOWNLOAD_BYTES)?;
            if !is_ok(answer.status) {
                return Err(Error::Status {
                    status: answer.status,
                    message: format!("the OneDrive or SharePoint download answered {}", answer.status),
                });
            }
            return Ok(answer);
        }
        if !is_ok(reply.status) {
            return Err(graph_error(&reply));
        }
        Ok(reply)
    }
}

#[derive(Deserialize, Default)]
struct GraphErrorEnvelope {
    #[serde(default)]
    error: Option<GraphErrorBody>,
}

#[derive(Deserialize, Default)]
struct GraphErrorBody {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

fn drive_prefix(drive_id: &str) -> Result<String, Error> {
    let id = drive_id.trim();
    if id.is_empty() {
        return Err(Error::Config("the Microsoft drive id is empty".into()));
    }
    if id.eq_ignore_ascii_case("me") {
        return Ok("/me/drive".to_string());
    }
    Ok(format!("/drives/{}", encode_component(id, "drive id")?))
}

fn graph_error(reply: &Reply) -> Error {
    let status = reply.status;
    let parsed: Option<GraphErrorEnvelope> = serde_json::from_slice(&reply.body).ok();
    let body = parsed.and_then(|p| p.error);
    let code = body.as_ref().and_then(|e| e.code.as_deref()).map(|s| clean_text(s, 80)).filter(|s| !s.is_empty());
    let detail = body.as_ref().and_then(|e| e.message.as_deref()).map(|s| clean_text(s, 300)).filter(|s| !s.is_empty());
    let message = match status {
        401 => "the Microsoft 365 sign-in is missing or has expired".to_string(),
        403 => "the Microsoft account may not open this file".to_string(),
        404 => "there is no such file in OneDrive or SharePoint".to_string(),
        429 => "Microsoft Graph is busy; try again later".to_string(),
        _ => match (code, detail) {
            (Some(code), Some(detail)) => format!("{code}: {detail}"),
            (Some(code), None) => code,
            (None, Some(detail)) => detail,
            (None, None) => format!("Microsoft Graph answered {status}"),
        },
    };
    Error::Status { status, message }
}

/// Do two metadata answers describe the same item version?
fn same_version(a: &DriveItem, b: &DriveItem) -> bool {
    match (a.etag(), b.etag()) {
        (Some(left), Some(right)) => same_etag(left, right),
        (None, None) => a.size == b.size && a.c_tag == b.c_tag && a.last_modified_date_time == b.last_modified_date_time,
        _ => false,
    }
}

/// Compare ETags without caring about weak markers or surrounding quotes.
fn same_etag(a: &str, b: &str) -> bool {
    fn normalise(value: &str) -> String {
        value.trim().trim_start_matches("W/").trim_matches('"').to_string()
    }
    let a = normalise(a);
    !a.is_empty() && a == normalise(b)
}
