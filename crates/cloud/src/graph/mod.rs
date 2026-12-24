//! Microsoft 365 sign-in and read-only Microsoft Graph access for the normal build.
//!
//! This module is the connection layer for Phase 2 (OneDrive and SharePoint): OAuth 2.0 device
//! code sign-in, private token storage (`microsoft365.json`, `0600` on Unix), and a Graph client
//! that reads item metadata and downloads file bytes. The normal build has no upload method:
//! automatic upload stays locked behind the Phase 0 gate in `wordcraft-engine`. The isolated
//! `phase0-probe` feature adds an experimental upload transport for the Phase 0 test only;
//! it never enables automatic upload.

mod auth;
mod client;
#[cfg(feature = "phase0-probe")]
pub mod probe;
mod store;
#[cfg(any(test, feature = "testkit"))]
pub mod testserver;
mod util;

#[cfg(test)]
mod tests;

pub use auth::{DeviceCode, DeviceCodePoll, OAuthClient, OAuthConfig, TokenSet, DEFAULT_SCOPE};
pub use client::{DriveItem, DownloadedFile, FileFacet, FolderFacet, GraphClient, ParentReference, GRAPH_BASE_URL};
pub use store::{MicrosoftTokenStore, TOKEN_FILE_NAME};
