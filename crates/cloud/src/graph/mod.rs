//! Microsoft 365 sign-in and read-only Microsoft Graph access.
//!
//! This module is the connection layer for Phase 2 (OneDrive and SharePoint): OAuth 2.0 device
//! code sign-in, private token storage (`microsoft365.json`, `0600` on Unix), and a Graph client
//! that reads item metadata and downloads file bytes. No upload method exists here:
//! automatic upload stays locked behind the Phase 0 gate in `wordcraft-engine`.

mod auth;
mod client;
mod store;
#[cfg(any(test, feature = "testkit"))]
pub mod testserver;
mod util;

#[cfg(test)]
mod tests;

pub use auth::{DeviceCode, DeviceCodePoll, OAuthClient, OAuthConfig, TokenSet, DEFAULT_SCOPE};
pub use client::{DriveItem, DownloadedFile, FileFacet, FolderFacet, GraphClient, GRAPH_BASE_URL};
pub use store::{MicrosoftTokenStore, TOKEN_FILE_NAME};
