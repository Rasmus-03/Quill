//! Version comparison, snapshots and three-way DOCX merge.
//!
//! [`merge_docx`] compares the raw bytes first, so an unchanged side is returned byte-for-byte
//! without a round trip through the writer. Only when both sides changed differently does it
//! parse the three packages, run the conservative model merge in `wordcraft_doc::sync`, and
//! write the merged package. A conflict never produces merged bytes.

use std::collections::BTreeSet;
use std::sync::Arc;

use sha2::{Digest, Sha256};
use wordcraft_doc::sync::{self, MergeConflict};
use wordcraft_doc::Document;

use crate::{DocxError, read, write};

/// Default number of snapshots kept per document in memory.
pub const DEFAULT_SNAPSHOT_LIMIT: usize = 64;

/// How the local (Quill) and remote (Word/OneDrive/SharePoint) versions relate to the base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VersionComparison {
    /// Local and remote have the same bytes (including both unchanged).
    Equal,
    /// Only Quill changed: remote equals base, local does not.
    LocalAhead,
    /// Only Word/OneDrive changed: local equals base, remote does not.
    RemoteAhead,
    /// Both sides changed differently.
    Diverged,
}

impl VersionComparison {
    pub fn as_str(self) -> &'static str {
        match self {
            VersionComparison::Equal => "equal",
            VersionComparison::LocalAhead => "localAhead",
            VersionComparison::RemoteAhead => "remoteAhead",
            VersionComparison::Diverged => "diverged",
        }
    }
}

/// Compare versions `base`, `local` and `remote` without parsing them.
pub fn compare_versions(base: &[u8], local: &[u8], remote: &[u8]) -> VersionComparison {
    if local == remote {
        VersionComparison::Equal
    } else if local == base {
        VersionComparison::RemoteAhead
    } else if remote == base {
        VersionComparison::LocalAhead
    } else {
        VersionComparison::Diverged
    }
}

/// SHA-256 of a version, lower-case hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// One saved version of a document, kept for comparison and conflict resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// SHA-256 of `bytes`; also the snapshot id.
    pub id: String,
    pub bytes: Arc<Vec<u8>>,
    /// OneDrive/SharePoint eTag at download time, when known.
    pub etag: Option<String>,
    /// Graph `version.id` or other service version label, when known.
    pub version: Option<String>,
    /// Short label such as `base`, `local`, `remote` or `merged`.
    pub label: String,
    /// Monotonic sequence number within the store.
    pub seq: u64,
}

/// Bounded in-memory snapshot history. Identical bytes are deduplicated and moved to the
/// newest position, so `latest()` always returns the most recently pushed version.
#[derive(Clone, Debug)]
pub struct SnapshotStore {
    limit: usize,
    next_seq: u64,
    entries: Vec<Snapshot>,
    pinned: BTreeSet<String>,
}

impl Default for SnapshotStore {
    fn default() -> Self {
        Self::new(DEFAULT_SNAPSHOT_LIMIT)
    }
}

impl SnapshotStore {
    pub fn new(limit: usize) -> Self {
        SnapshotStore { limit: limit.max(1), next_seq: 1, entries: Vec::new(), pinned: BTreeSet::new() }
    }

    /// Prevent a snapshot referenced as the baseline or by an unresolved conflict from being
    /// evicted when the history reaches its limit.
    pub fn pin(&mut self, id: &str) {
        if self.entries.iter().any(|entry| entry.id == id) {
            self.pinned.insert(id.to_string());
        }
    }

    /// Allow an old snapshot to be evicted again.
    pub fn unpin(&mut self, id: &str) {
        self.pinned.remove(id);
    }

    pub fn push(
        &mut self,
        bytes: Vec<u8>,
        etag: Option<String>,
        version: Option<String>,
        label: impl Into<String>,
    ) -> Snapshot {
        let id = sha256_hex(&bytes);
        if let Some(pos) = self.entries.iter().position(|entry| entry.id == id) {
            self.entries.remove(pos);
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        let snapshot = Snapshot { id, bytes: Arc::new(bytes), etag, version, label: label.into(), seq };
        self.entries.push(snapshot.clone());
        while self.entries.len() > self.limit {
            let Some(pos) = self.entries.iter().position(|entry| !self.pinned.contains(&entry.id)) else { break };
            self.entries.remove(pos);
        }
        snapshot
    }

    pub fn get(&self, id: &str) -> Option<&Snapshot> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    pub fn latest(&self) -> Option<&Snapshot> {
        self.entries.last()
    }

    pub fn snapshots(&self) -> &[Snapshot] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Result of a three-way DOCX sync attempt.
#[derive(Clone, Debug)]
pub struct SyncMerge {
    pub comparison: VersionComparison,
    pub base_id: String,
    pub local_id: String,
    pub remote_id: String,
    /// The merged model when the merge succeeded.
    pub merged: Option<Document>,
    /// The merged DOCX bytes when the merge succeeded; never present on conflict.
    pub merged_bytes: Option<Vec<u8>>,
    /// SHA-256 of `merged_bytes`.
    pub merged_id: Option<String>,
    /// Registered conflicts. Non-empty means nothing may be uploaded automatically.
    pub conflicts: Vec<MergeConflict>,
}

impl SyncMerge {
    pub fn is_conflict(&self) -> bool {
        !self.conflicts.is_empty()
    }

    pub fn is_merged(&self) -> bool {
        self.merged.is_some() && self.conflicts.is_empty() && self.merged_bytes.is_some()
    }
}

/// Three-way merge of three DOCX packages.
///
/// - If only one side changed, the changed package is returned byte-for-byte.
/// - If both sides changed differently, the documents are merged with
///   [`wordcraft_doc::sync::merge`]. Conflicts are returned in [`SyncMerge::conflicts`] and no
///   merged bytes are produced.
/// - OMML equations, comments and tracked changes are kept from the version that changed them;
///   concurrent edits to a paragraph containing inline objects become a conflict.
pub fn merge_docx(base: &[u8], local: &[u8], remote: &[u8]) -> Result<SyncMerge, DocxError> {
    let comparison = compare_versions(base, local, remote);
    let base_id = sha256_hex(base);
    let local_id = sha256_hex(local);
    let remote_id = sha256_hex(remote);

    let (doc, bytes) = if local == remote {
        (read(local)?, local.to_vec())
    } else if local == base {
        (read(remote)?, remote.to_vec())
    } else if remote == base {
        (read(local)?, local.to_vec())
    } else {
        let base_doc = read(base)?;
        let local_doc = read(local)?;
        let remote_doc = read(remote)?;
        let outcome = sync::merge(&base_doc, &local_doc, &remote_doc);
        if !outcome.conflicts.is_empty() {
            return Ok(SyncMerge {
                comparison,
                base_id,
                local_id,
                remote_id,
                merged: None,
                merged_bytes: None,
                merged_id: None,
                conflicts: outcome.conflicts,
            });
        }
        let Some(merged_doc) = outcome.merged else {
            return Ok(SyncMerge {
                comparison,
                base_id,
                local_id,
                remote_id,
                merged: None,
                merged_bytes: None,
                merged_id: None,
                conflicts: vec![MergeConflict {
                    kind: sync::ConflictKind::Block,
                    key: "merge".into(),
                    detail: "merge produced neither a document nor a conflict".into(),
                }],
            });
        };
        let merged_bytes = write(&merged_doc)?;
        let merged_id = sha256_hex(&merged_bytes);
        return Ok(SyncMerge {
            comparison,
            base_id,
            local_id,
            remote_id,
            merged: Some(merged_doc),
            merged_bytes: Some(merged_bytes),
            merged_id: Some(merged_id),
            conflicts: Vec::new(),
        });
    };

    let merged_id = sha256_hex(&bytes);
    Ok(SyncMerge {
        comparison,
        base_id,
        local_id,
        remote_id,
        merged: Some(doc),
        merged_bytes: Some(bytes),
        merged_id: Some(merged_id),
        conflicts: Vec::new(),
    })
}
