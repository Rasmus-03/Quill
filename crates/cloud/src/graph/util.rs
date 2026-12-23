//! Small checks and encoders shared by the Microsoft 365 connection modules.

use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};

use crate::Error;
use crate::MAX_PATH_CHARS;
use crate::url::ServerUrl;

/// Characters that are written as `%XX` inside a URL path segment or form value.
const COMPONENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'!')
    .add(b'"')
    .add(b'#')
    .add(b'$')
    .add(b'%')
    .add(b'&')
    .add(b'\'')
    .add(b'(')
    .add(b')')
    .add(b'*')
    .add(b'+')
    .add(b',')
    .add(b'/')
    .add(b':')
    .add(b';')
    .add(b'<')
    .add(b'=')
    .add(b'>')
    .add(b'?')
    .add(b'@')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// Longest OAuth form value (device codes and refresh tokens can exceed 1000 characters).
const MAX_FORM_CHARS: usize = 64 * 1024;
/// Longest preauthenticated download address accepted from a Graph redirect.
const MAX_DOWNLOAD_URL_CHARS: usize = 16 * 1024;

/// Encode one value for a URL path segment, with a small bound for Graph ids.
pub(super) fn encode_component(value: &str, what: &str) -> Result<String, Error> {
    if value.is_empty() {
        return Err(Error::Config(format!("the {what} is empty")));
    }
    if value.len() > 512 {
        return Err(Error::Config(format!("the {what} is too long")));
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(Error::Config(format!("the {what} holds a control character")));
    }
    Ok(utf8_percent_encode(value, COMPONENT).to_string())
}

/// Encode one value for an `application/x-www-form-urlencoded` field.
///
/// This has a much larger limit than [`encode_component`], because OAuth device codes and
/// refresh tokens are long opaque strings.
pub(super) fn encode_form_value(value: &str, what: &str) -> Result<String, Error> {
    if value.is_empty() {
        return Err(Error::Config(format!("the {what} is empty")));
    }
    if value.len() > MAX_FORM_CHARS {
        return Err(Error::Config(format!("the {what} is too long")));
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(Error::Config(format!("the {what} holds a control character")));
    }
    Ok(utf8_percent_encode(value, COMPONENT).to_string())
}

/// Check and normalise a relative OneDrive/SharePoint path, and encode each segment.
///
/// An empty path is the drive root. `.`/`..`, empty segments, backslashes and colons are refused
/// before any request is made. Leading and trailing spaces in a file name are kept.
pub(super) fn clean_relative_path(path: &str) -> Result<String, Error> {
    let path = path.trim_matches('/');
    if path.is_empty() {
        return Ok(String::new());
    }
    if path.len() > MAX_PATH_CHARS {
        return Err(Error::Config("the file path is too long".into()));
    }
    if path.chars().any(|c| c.is_control() || c == '\\') {
        return Err(Error::Config("the file path holds an invalid character".into()));
    }
    let mut segments = Vec::new();
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(Error::Config("the file path holds an invalid segment".into()));
        }
        if segment.contains(':') {
            return Err(Error::Config("the file path holds a colon".into()));
        }
        segments.push(encode_component(segment, "path segment")?);
    }
    Ok(segments.join("/"))
}

/// Check and normalise a service address. Plain HTTP is accepted only for loopback mock servers
/// in tests and `testkit` builds; every other address must use HTTPS.
pub(super) fn clean_base(input: &str, what: &str) -> Result<String, Error> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err(Error::Config(format!("{what} is empty")));
    }
    if raw.len() > 1024 {
        return Err(Error::Config(format!("{what} is too long")));
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Error::Config(format!("{what} holds an invalid character")));
    }
    if raw.contains('?') || raw.contains('#') {
        return Err(Error::Config(format!("{what} holds a query or fragment")));
    }
    let url = ServerUrl::parse(raw)?;
    if !(url.secure() || cfg!(any(test, feature = "testkit")) && is_loopback(url.base())) {
        return Err(Error::Config(format!("{what} must use https")));
    }
    Ok(url.base().trim_end_matches('/').to_string())
}

/// Check a preauthenticated download address from a Graph `302` response.
///
/// The bearer token is never sent to this address. HTTPS is required in normal builds; plain
/// HTTP loopback is accepted only for mock tests.
pub(super) fn clean_download_url(raw: &str) -> Result<String, Error> {
    let url = raw.trim();
    if url.is_empty() || url.len() > MAX_DOWNLOAD_URL_CHARS || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Error::Protocol("the Microsoft Graph download redirect has an invalid address".into()));
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err(Error::Protocol("the Microsoft Graph download redirect has an invalid address".into()));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err(Error::Protocol("the Microsoft Graph download redirect has an invalid address".into()));
    }
    match scheme.to_ascii_lowercase().as_str() {
        "https" => {}
        "http" if cfg!(any(test, feature = "testkit")) && is_loopback_authority(authority) => {}
        _ => return Err(Error::Protocol("the Microsoft Graph download redirect must use https".into())),
    }
    Ok(url.to_string())
}

/// Is this plain HTTP base address a local mock server?
fn is_loopback(base: &str) -> bool {
    let Some(rest) = base.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    is_loopback_authority(authority)
}

fn is_loopback_authority(authority: &str) -> bool {
    let host = authority.split(':').next().unwrap_or_default();
    matches!(host, "127.0.0.1" | "localhost")
}

pub(super) fn is_ok(status: u16) -> bool {
    (200..300).contains(&status)
}

/// Keep one short, printable line from an answer or error message.
pub(super) fn clean_text(text: &str, max: usize) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}
