//! OAuth 2.0 device code sign-in for Microsoft 365.
//!
//! The desktop app shows the short user code and verification address, then polls the token
//! endpoint at the interval the service asks for. Tokens are kept in [`TokenSet`], which hides
//! them from `Debug` output and wipes them when dropped. No client secret is used: the public
//! client flow is meant for installed applications.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use super::util::{clean_base, clean_text, encode_form_value, is_ok};
use crate::Error;
use crate::http::{Http, Reply};

/// Microsoft's public sign-in address.
pub const DEFAULT_AUTHORITY: &str = "https://login.microsoftonline.com";
/// The default read-only scope. Write scope is not requested while upload is locked.
pub const DEFAULT_SCOPE: &str = "Files.Read offline_access";
const DEVICE_CODE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const MAX_AUTH_BYTES: u64 = 128 * 1024;

/// How to reach the Microsoft identity platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthConfig {
    /// The application (client) id from the Entra app registration.
    pub client_id: String,
    /// The tenant id, tenant domain, or `common`.
    pub tenant: String,
    /// The permissions to ask for.
    pub scope: String,
    /// The sign-in service base address, without a trailing slash.
    pub authority: String,
}

impl OAuthConfig {
    /// A configuration for `client_id` in `tenant`, with the default read-only scope.
    pub fn new(client_id: &str, tenant: &str) -> Result<Self, Error> {
        let client_id = client_id.trim();
        if client_id.is_empty() {
            return Err(Error::Config("the Microsoft client id is empty".into()));
        }
        if client_id.len() > 256 || client_id.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(Error::Config("the Microsoft client id is not valid".into()));
        }
        let tenant = tenant.trim();
        if tenant.is_empty() || tenant == "." || tenant == ".." {
            return Err(Error::Config("the Microsoft tenant is empty".into()));
        }
        if tenant.len() > 256
            || tenant
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '\\' | '?' | '#' | '@'))
        {
            return Err(Error::Config("the Microsoft tenant is not valid".into()));
        }
        Ok(Self {
            client_id: client_id.to_string(),
            tenant: tenant.to_string(),
            scope: DEFAULT_SCOPE.to_string(),
            authority: DEFAULT_AUTHORITY.to_string(),
        })
    }

    /// Ask for these permissions instead of the default read-only scope.
    pub fn with_scope(mut self, scope: &str) -> Result<Self, Error> {
        let scope = scope.trim();
        if scope.is_empty() || scope.len() > 1024 || scope.chars().any(|c| c.is_control() || c == '\r' || c == '\n') {
            return Err(Error::Config("the Microsoft scope is not valid".into()));
        }
        self.scope = scope.to_string();
        Ok(self)
    }

    /// Use another sign-in service address. Only HTTPS is accepted in normal builds.
    pub fn with_authority(mut self, authority: &str) -> Result<Self, Error> {
        self.authority = clean_base(authority, "the Microsoft sign-in address")?;
        Ok(self)
    }

    /// The device code endpoint.
    fn device_code_url(&self) -> String {
        format!("{}/{}/oauth2/v2.0/devicecode", self.authority, self.tenant)
    }

    /// The token endpoint.
    fn token_url(&self) -> String {
        format!("{}/{}/oauth2/v2.0/token", self.authority, self.tenant)
    }
}

/// The short instructions the user gets when device code sign-in starts.
///
/// The device code itself is kept private and is not shown in `Debug` output.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceCode {
    /// The short code the user types at `verification_uri`.
    pub user_code: String,
    /// The address where the user signs in.
    pub verification_uri: String,
    /// How long the code is valid, in seconds.
    pub expires_in: u64,
    /// How long to wait between polls, in seconds.
    pub interval: u64,
    /// A ready-to-show instruction from Microsoft.
    pub message: String,
    /// The private code Quill sends while polling. Never log this.
    pub(crate) device_code: String,
}

impl fmt::Debug for DeviceCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCode")
            .field("device_code", &"<redacted>")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .field("message", &self.message)
            .finish()
    }
}

impl Drop for DeviceCode {
    fn drop(&mut self) {
        self.device_code.zeroize();
    }
}

/// The result of one poll of the token endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceCodePoll {
    /// The user has not finished signing in yet. Poll again after `interval` seconds.
    Pending {
        /// Seconds to wait before the next poll (Microsoft may ask for a longer delay).
        interval: u64,
    },
    /// Sign-in worked and the tokens are ready.
    Authorized(TokenSet),
    /// The user declined the request.
    Declined,
    /// The device code expired before the user finished.
    Expired,
}

/// Access and refresh tokens from Microsoft 365.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenSet {
    /// The access token sent to Microsoft Graph.
    pub access_token: String,
    /// The refresh token used to get a new access token. May be empty if the tenant does not issue one.
    pub refresh_token: String,
    /// The token type, normally `Bearer`.
    pub token_type: String,
    /// The scopes Microsoft granted.
    pub scope: String,
    /// The Unix time when the access token expires.
    pub expires_at: u64,
}

impl TokenSet {
    /// Does the access token expire at or before `now + skew_secs`?
    pub fn needs_refresh(&self, now: u64, skew_secs: u64) -> bool {
        self.expires_at == 0 || now.saturating_add(skew_secs) >= self.expires_at
    }

    /// Is the access token expired at `now`?
    pub fn is_expired(&self, now: u64) -> bool {
        self.needs_refresh(now, 0)
    }
}

impl fmt::Debug for TokenSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenSet")
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("token_type", &self.token_type)
            .field("scope", &self.scope)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

impl Drop for TokenSet {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
    }
}

/// Talks to the Microsoft sign-in service.
pub struct OAuthClient {
    config: OAuthConfig,
    http: Http,
}

impl OAuthClient {
    /// Check the configuration and create a client.
    pub fn new(config: OAuthConfig) -> Result<Self, Error> {
        let http = Http::no_redirects(String::new(), false, None)?;
        Ok(Self { config, http })
    }

    /// The configuration this client uses.
    pub fn config(&self) -> &OAuthConfig {
        &self.config
    }

    /// Start device code sign-in. Show [`DeviceCode::message`] to the user, then poll with
    /// [`OAuthClient::poll_device_code`] at the returned interval.
    pub fn start_device_code(&self) -> Result<DeviceCode, Error> {
        let body = form(&[("client_id", &self.config.client_id), ("scope", &self.config.scope)])?;
        let headers = [("Accept", "application/json"), ("Content-Type", "application/x-www-form-urlencoded")];
        let reply = self.http.request("POST", &self.config.device_code_url(), &headers, Some(body.as_bytes()), MAX_AUTH_BYTES)?;
        if !is_ok(reply.status) {
            let error = read_oauth_error(&reply);
            return Err(sign_in_error(&reply, &error));
        }
        let raw: DeviceCodeResponse = parse_json(&reply)?;
        let device_code = raw.device_code.trim().to_string();
        let user_code = raw.user_code.trim().to_string();
        let verification_uri = raw.verification_uri.trim().to_string();
        if device_code.is_empty() || user_code.is_empty() || verification_uri.is_empty() {
            return Err(Error::Protocol("the Microsoft sign-in answer is missing a code or address".into()));
        }
        if device_code.chars().any(|c| c.is_control() || c.is_whitespace()) || user_code.chars().any(|c| c.is_control()) {
            return Err(Error::Protocol("the Microsoft sign-in answer holds an invalid code".into()));
        }
        if !verification_uri.starts_with("https://") || verification_uri.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(Error::Protocol("the Microsoft sign-in answer holds an invalid sign-in address".into()));
        }
        if raw.expires_in == 0 {
            return Err(Error::Protocol("the Microsoft sign-in answer has no lifetime".into()));
        }
        let interval = if raw.interval == 0 { 5 } else { raw.interval.min(60) };
        let message = raw
            .message
            .map(|m| clean_text(&m, 400))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| format!("Open {verification_uri} and enter the code {user_code}."));
        Ok(DeviceCode { user_code, verification_uri, expires_in: raw.expires_in, interval, message, device_code })
    }

    /// Ask the token endpoint once whether the user has finished signing in.
    pub fn poll_device_code(&self, code: &DeviceCode) -> Result<DeviceCodePoll, Error> {
        let body = form(&[("grant_type", DEVICE_CODE_GRANT), ("client_id", &self.config.client_id), ("device_code", &code.device_code)])?;
        let headers = [("Accept", "application/json"), ("Content-Type", "application/x-www-form-urlencoded")];
        let reply = self.http.request("POST", &self.config.token_url(), &headers, Some(body.as_bytes()), MAX_AUTH_BYTES)?;
        if is_ok(reply.status) {
            return Ok(DeviceCodePoll::Authorized(parse_token_response(&reply.body, None, now_unix())?));
        }
        let error = read_oauth_error(&reply);
        if reply.status == 400 {
            match error.code.as_deref() {
                Some("authorization_pending") => return Ok(DeviceCodePoll::Pending { interval: code.interval }),
                Some("slow_down") => return Ok(DeviceCodePoll::Pending { interval: code.interval.saturating_add(5) }),
                Some("expired_token") => return Ok(DeviceCodePoll::Expired),
                Some("authorization_declined") | Some("access_denied") => return Ok(DeviceCodePoll::Declined),
                _ => {}
            }
        }
        Err(sign_in_error(&reply, &error))
    }

    /// Get a new token set with the refresh token. If Microsoft does not send a new refresh
    /// token, the old one is kept.
    pub fn refresh(&self, refresh_token: &str) -> Result<TokenSet, Error> {
        let refresh = refresh_token.trim();
        if refresh.is_empty() || refresh.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(Error::Config("the Microsoft refresh token is not valid".into()));
        }
        let body = form(&[
            ("grant_type", "refresh_token"),
            ("client_id", &self.config.client_id),
            ("refresh_token", refresh),
            ("scope", &self.config.scope),
        ])?;
        let headers = [("Accept", "application/json"), ("Content-Type", "application/x-www-form-urlencoded")];
        let reply = self.http.request("POST", &self.config.token_url(), &headers, Some(body.as_bytes()), MAX_AUTH_BYTES)?;
        if !is_ok(reply.status) {
            let error = read_oauth_error(&reply);
            return Err(sign_in_error(&reply, &error));
        }
        parse_token_response(&reply.body, Some(refresh), now_unix())
    }
}

/// Build an `application/x-www-form-urlencoded` body from already-checked values.
fn form(pairs: &[(&str, &str)]) -> Result<String, Error> {
    let mut out = String::new();
    for (key, value) in pairs {
        if !out.is_empty() {
            out.push('&');
        }
        out.push_str(&encode_form_value(key, "form field")?);
        out.push('=');
        out.push_str(&encode_form_value(value, "form value")?);
    }
    Ok(out)
}

#[derive(Deserialize, Default)]
struct DeviceCodeResponse {
    #[serde(default)]
    device_code: String,
    #[serde(default)]
    user_code: String,
    #[serde(default)]
    verification_uri: String,
    #[serde(default)]
    expires_in: u64,
    #[serde(default)]
    interval: u64,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize, Default)]
struct TokenResponse {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

impl Drop for TokenResponse {
    fn drop(&mut self) {
        for field in [&mut self.access_token, &mut self.refresh_token, &mut self.token_type, &mut self.scope] {
            if let Some(value) = field.as_mut() {
                value.zeroize();
            }
        }
    }
}

#[derive(Deserialize, Default)]
struct OAuthErrorBody {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

struct OAuthError {
    code: Option<String>,
    message: String,
}

fn parse_json<T: serde::de::DeserializeOwned>(reply: &Reply) -> Result<T, Error> {
    serde_json::from_slice(&reply.body).map_err(|e| Error::Protocol(format!("the Microsoft sign-in answer could not be read: {e}")))
}

fn parse_token_response(body: &[u8], previous_refresh: Option<&str>, now: u64) -> Result<TokenSet, Error> {
    let mut raw: TokenResponse =
        serde_json::from_slice(body).map_err(|e| Error::Protocol(format!("the Microsoft sign-in answer could not be read: {e}")))?;
    let mut access_token = raw.access_token.take().unwrap_or_default().trim().to_string();
    if access_token.is_empty() || access_token.chars().any(|c| c.is_control() || c.is_whitespace()) {
        access_token.zeroize();
        return Err(Error::Protocol("the Microsoft sign-in answer did not hold a valid access token".into()));
    }
    let mut refresh_token = raw
        .refresh_token
        .take()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| previous_refresh.map(str::to_string))
        .unwrap_or_default();
    if refresh_token.chars().any(|c| c.is_control() || c.is_whitespace()) {
        access_token.zeroize();
        refresh_token.zeroize();
        return Err(Error::Protocol("the Microsoft sign-in answer did not hold a valid refresh token".into()));
    }
    let expires_in = raw.expires_in.unwrap_or(0);
    if expires_in == 0 {
        access_token.zeroize();
        refresh_token.zeroize();
        return Err(Error::Protocol("the Microsoft sign-in answer has no token lifetime".into()));
    }
    let token_type = raw.token_type.take().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).unwrap_or_else(|| "Bearer".to_string());
    let scope = raw.scope.take().map(|s| clean_text(&s, 512)).unwrap_or_default();
    Ok(TokenSet {
        access_token,
        refresh_token,
        token_type,
        scope,
        expires_at: now.saturating_add(expires_in),
    })
}

fn read_oauth_error(reply: &Reply) -> OAuthError {
    let parsed: Option<OAuthErrorBody> = serde_json::from_slice(&reply.body).ok();
    let code = parsed
        .as_ref()
        .and_then(|p| p.error.as_deref())
        .map(|s| clean_text(s, 80))
        .filter(|s| !s.is_empty());
    let description = parsed
        .as_ref()
        .and_then(|p| p.error_description.as_deref())
        .map(|s| clean_text(s, 300))
        .filter(|s| !s.is_empty());
    let message = match (code.as_deref(), description) {
        (Some(code), Some(description)) => format!("{code}: {description}"),
        (Some(code), None) => code.to_string(),
        (None, Some(description)) => description,
        (None, None) => format!("the Microsoft sign-in server answered {}", reply.status),
    };
    OAuthError { code, message }
}

fn sign_in_error(reply: &Reply, error: &OAuthError) -> Error {
    let message = match reply.status {
        400 => error.message.clone(),
        401 => "Microsoft sign-in failed: the app registration was not accepted".into(),
        403 => "Microsoft sign-in failed: the app has no permission for this sign-in".into(),
        _ => format!("Microsoft sign-in failed ({}): {}", reply.status, error.message),
    };
    Error::Status { status: reply.status, message }
}

/// The current Unix time in seconds. The browser build has no network client anyway.
fn now_unix() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        return 0;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
    }
}
