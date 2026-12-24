//! Microsoft 365 / OneDrive / SharePoint sync state and conflict handling.
//!
//! The upload gate is a hard constant here: [`AUTO_UPLOAD_ALLOWED`] is `false` until Phase 0
//! proves a documented conditional commit against a real Microsoft 365 tenant and desktop Word.
//! The state machine can merge downloaded Word versions locally and register conflicts, but it
//! never uploads automatically.
//!
//! The five user-visible states are [`SyncStatus`]. Their exact Danish labels are
//! [`SyncStatus::label_da`], and [`SyncStatus::label`] gives the English UI strings.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use wordcraft_docx::sync::{SnapshotStore, SyncMerge, VersionComparison, merge_docx};

use crate::{CmdError, CmdResult, CommandSpec, Session, p};

/// Whether Phase 0 has actually proved the upload guarantee in a real tenant with Windows Word.
/// Keep this `false` until the written gate report exists.
pub const UPLOAD_GUARANTEE_PROVEN: bool = false;
/// Hard gate: automatic upload stays off until Phase 0 proves a documented conditional commit
/// rejects a concurrent Word save with a real Microsoft 365 tenant and desktop Word.
pub const AUTO_UPLOAD_ALLOWED: bool = UPLOAD_GUARANTEE_PROVEN;

/// The five sync states shown directly in Quill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncStatus {
    /// Quill and Word/OneDrive/SharePoint have the same version.
    #[default]
    Synced,
    /// Quill has local changes that are not uploaded yet (or a merged result waits for upload).
    Pending,
    /// Word saved a newer version; Quill has not overwritten or applied it yet.
    RemoteNewer,
    /// Both versions changed and need a user decision; nothing is overwritten.
    Conflict,
    /// The last sync attempt failed; the reason is in [`MicrosoftSync::detail`].
    Failed,
}

impl SyncStatus {
    /// Stable machine key for commands, logs and tests.
    pub fn key(self) -> &'static str {
        match self {
            SyncStatus::Synced => "synced",
            SyncStatus::Pending => "pending",
            SyncStatus::RemoteNewer => "remoteNewer",
            SyncStatus::Conflict => "conflict",
            SyncStatus::Failed => "failed",
        }
    }

    /// English label for the Quill interface.
    pub fn label(self) -> &'static str {
        match self {
            SyncStatus::Synced => "Synced",
            SyncStatus::Pending => "Changes pending",
            SyncStatus::RemoteNewer => "Word saved a newer version",
            SyncStatus::Conflict => "Conflict needs action",
            SyncStatus::Failed => "Sync failed",
        }
    }

    /// The exact Danish labels requested for the status display.
    pub fn label_da(self) -> &'static str {
        match self {
            SyncStatus::Synced => "Synkroniseret",
            SyncStatus::Pending => "Ændringer afventer",
            SyncStatus::RemoteNewer => "Word har gemt en nyere version",
            SyncStatus::Conflict => "Konflikt kræver handling",
            SyncStatus::Failed => "Synkronisering mislykkedes",
        }
    }
}

/// The OneDrive or SharePoint file this session is synced with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MicrosoftLocation {
    pub drive_id: String,
    pub item_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
    /// Last known eTag of the item on the service (for conditional requests).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    /// Last known Graph version id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// One sync/version-compare event in the document's history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncHistoryEntry {
    pub at: String,
    pub event: String,
    pub status: SyncStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comparison: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged_id: Option<String>,
    pub detail: String,
    pub conflict_count: usize,
}

/// A registered conflict, kept until the user chooses which version to keep.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConflictRecord {
    pub id: u64,
    pub at: String,
    pub base_id: String,
    pub local_id: String,
    pub remote_id: String,
    pub conflicts: Vec<wordcraft_doc::sync::MergeConflict>,
    /// `None` while unresolved, then `"local"` or `"remote"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
}

/// Microsoft 365 sync state for the open document.
#[derive(Clone, Debug)]
pub struct MicrosoftSync {
    pub connected: bool,
    pub location: Option<MicrosoftLocation>,
    /// State before local dirty/pending derivation; use [`Self::effective_status`].
    pub status: SyncStatus,
    pub detail: String,
    /// Snapshot id of the last common base version.
    pub baseline_id: Option<String>,
    pub snapshots: SnapshotStore,
    pub history: Vec<SyncHistoryEntry>,
    pub conflicts: Vec<SyncConflictRecord>,
    next_conflict_id: u64,
}

impl Default for MicrosoftSync {
    fn default() -> Self {
        MicrosoftSync {
            connected: false,
            location: None,
            status: SyncStatus::Synced,
            detail: String::new(),
            baseline_id: None,
            snapshots: SnapshotStore::default(),
            history: Vec::new(),
            conflicts: Vec::new(),
            next_conflict_id: 1,
        }
    }
}

impl MicrosoftSync {
    /// Is there a sync relationship or a state that belongs in the status bar?
    pub fn is_active(&self) -> bool {
        self.connected || matches!(self.status, SyncStatus::Pending | SyncStatus::RemoteNewer | SyncStatus::Conflict | SyncStatus::Failed)
    }

    /// The status Quill should show, taking unsaved local edits into account.
    pub fn effective_status(&self, local_dirty: bool) -> SyncStatus {
        match self.status {
            SyncStatus::Conflict | SyncStatus::RemoteNewer | SyncStatus::Failed | SyncStatus::Pending => self.status,
            SyncStatus::Synced if local_dirty => SyncStatus::Pending,
            SyncStatus::Synced => SyncStatus::Synced,
        }
    }

    /// Latest unresolved conflict, if any.
    pub fn latest_unresolved_conflict(&self) -> Option<&SyncConflictRecord> {
        self.conflicts.iter().rev().find(|conflict| conflict.resolved.is_none())
    }

    /// Bind the session to a OneDrive/SharePoint file and remember the downloaded base bytes.
    pub fn connect(&mut self, location: MicrosoftLocation, base_bytes: &[u8]) {
        self.connected = true;
        self.location = Some(location.clone());
        self.snapshots = SnapshotStore::default();
        let baseline = self.snapshots.push(base_bytes.to_vec(), location.etag.clone(), location.version.clone(), "base");
        self.snapshots.pin(&baseline.id);
        self.baseline_id = Some(baseline.id.clone());
        self.status = SyncStatus::Synced;
        self.detail = "Connected. Automatic upload is disabled until the Phase 0 upload guarantee is proven.".into();
        self.conflicts.clear();
        self.add_history(
            "connected",
            SyncStatus::Synced,
            None,
            Some(&baseline.id),
            Some(&baseline.id),
            Some(&baseline.id),
            None,
            "Connected; automatic upload is locked until Phase 0 proves the upload guarantee",
            0,
        );
    }

    /// Forget the connection and local sync snapshots. History is kept for inspection.
    pub fn disconnect(&mut self) {
        self.connected = false;
        self.location = None;
        self.baseline_id = None;
        self.snapshots = SnapshotStore::default();
        self.conflicts.clear();
        self.status = SyncStatus::Synced;
        self.detail = "Disconnected.".into();
    }

    /// Hard gate: automatic upload is never allowed until Phase 0 proves it and this constant
    /// is deliberately changed in a reviewed change set.
    pub fn auto_upload_allowed(&self) -> bool {
        AUTO_UPLOAD_ALLOWED
    }

    pub fn mark_failed(&mut self, detail: impl Into<String>, base_id: Option<&str>, local_id: Option<&str>, remote_id: Option<&str>) {
        let detail = detail.into();
        self.status = SyncStatus::Failed;
        self.detail = detail.clone();
        self.add_history("failed", SyncStatus::Failed, None, base_id, local_id, remote_id, None, &detail, 0);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_history(
        &mut self,
        event: &str,
        status: SyncStatus,
        comparison: Option<&str>,
        base_id: Option<&str>,
        local_id: Option<&str>,
        remote_id: Option<&str>,
        merged_id: Option<&str>,
        detail: &str,
        conflict_count: usize,
    ) {
        self.history.push(SyncHistoryEntry {
            at: crate::cmd::now_iso(),
            event: event.into(),
            status,
            comparison: comparison.map(str::to_string),
            base_id: base_id.map(str::to_string),
            local_id: local_id.map(str::to_string),
            remote_id: remote_id.map(str::to_string),
            merged_id: merged_id.map(str::to_string),
            detail: detail.into(),
            conflict_count,
        });
    }

    fn record_conflict(&mut self, report: &SyncMerge) {
        let detail = format!("{} conflict(s) need action; nothing was uploaded or overwritten.", report.conflicts.len());
        self.status = SyncStatus::Conflict;
        self.detail = detail.clone();
        let id = self.next_conflict_id;
        self.next_conflict_id = self.next_conflict_id.saturating_add(1);
        self.snapshots.pin(&report.base_id);
        self.snapshots.pin(&report.local_id);
        self.snapshots.pin(&report.remote_id);
        self.conflicts.push(SyncConflictRecord {
            id,
            at: crate::cmd::now_iso(),
            base_id: report.base_id.clone(),
            local_id: report.local_id.clone(),
            remote_id: report.remote_id.clone(),
            conflicts: report.conflicts.clone(),
            resolved: None,
        });
        self.add_history(
            "conflict",
            SyncStatus::Conflict,
            Some(report.comparison.as_str()),
            Some(&report.base_id),
            Some(&report.local_id),
            Some(&report.remote_id),
            None,
            &detail,
            report.conflicts.len(),
        );
    }
}

impl Session {
    /// Start Microsoft 365 sync for the open document from a downloaded baseline DOCX.
    /// The raw downloaded bytes stay the baseline. Paragraph ids are aligned at merge time; a
    /// file without `w14:paraId` is never mutated just by connecting.
    pub fn microsoft_connect(&mut self, location: MicrosoftLocation, base_bytes: &[u8]) -> Result<(), String> {
        wordcraft_docx::read(base_bytes).map_err(|e| format!("invalid baseline DOCX: {e}"))?;
        self.microsoft.connect(location, base_bytes);
        Ok(())
    }

    /// Compare the current Quill document with a downloaded Word version and merge when safe.
    ///
    /// This method never uploads. On a split edit it applies the merged document locally and
    /// leaves the status as `Pending` because automatic upload is gated. On a conflict it
    /// records the conflict and returns it without changing the document.
    pub fn microsoft_sync_remote(
        &mut self,
        remote_bytes: Vec<u8>,
        etag: Option<String>,
        version: Option<String>,
    ) -> Result<SyncMerge, String> {
        if !self.microsoft.connected {
            return Err("Microsoft 365 is not connected".into());
        }
        let Some(baseline_id) = self.microsoft.baseline_id.clone() else {
            return Err("Microsoft 365 has no baseline version; reconnect the document".into());
        };
        let Some(base_bytes) = self.microsoft.snapshots.get(&baseline_id).map(|s| s.bytes.as_ref().clone()) else {
            return Err("the baseline snapshot is missing; reconnect the document".into());
        };
        // An untouched document is its own baseline. Avoid re-serializing it and comparing zip
        // bytes that differ only because Quill wrote the package again.
        let local_bytes = if self.dirty {
            match wordcraft_docx::write(&self.doc) {
                Ok(bytes) => bytes,
                Err(e) => {
                    let detail = format!("could not serialize the Quill document: {e}");
                    self.microsoft.mark_failed(detail.clone(), Some(&baseline_id), None, None);
                    return Err(detail);
                }
            }
        } else {
            base_bytes.clone()
        };
        let remote_is_base = remote_bytes == base_bytes;
        let local_snap = self.microsoft.snapshots.push(local_bytes.clone(), None, None, "local");
        let remote_snap = self.microsoft.snapshots.push(remote_bytes.clone(), etag.clone(), version.clone(), "remote");
        let report = match merge_docx(&base_bytes, &local_bytes, &remote_bytes) {
            Ok(report) => report,
            Err(e) => {
                let detail = format!("could not compare DOCX versions: {e}");
                self.microsoft.mark_failed(detail.clone(), Some(&baseline_id), Some(&local_snap.id), Some(&remote_snap.id));
                return Err(detail);
            }
        };

        if let Some(location) = &mut self.microsoft.location {
            // A newer remote version without metadata must not keep the old baseline ETag or
            // version around as if it described the new content. When the remote bytes still
            // equal the baseline, the old metadata is still the right description.
            if etag.is_some() || !remote_is_base {
                location.etag = etag.clone();
            }
            if version.is_some() || !remote_is_base {
                location.version = version.clone();
            }
        }

        let comparison = report.comparison.as_str();
        if report.is_conflict() {
            self.microsoft.record_conflict(&report);
            return Ok(report);
        }

        match report.comparison {
            VersionComparison::Equal => {
                if let Some(bytes) = &report.merged_bytes {
                    self.microsoft.snapshots.push(bytes.clone(), etag, version, "merged");
                }
                if let Some(merged_id) = &report.merged_id {
                    self.microsoft.snapshots.pin(merged_id);
                }
                if baseline_id != report.merged_id.as_deref().unwrap_or("") {
                    self.microsoft.snapshots.unpin(&baseline_id);
                }
                self.microsoft.baseline_id = report.merged_id.clone();
                self.microsoft.status = SyncStatus::Synced;
                self.microsoft.detail = "Document is in sync.".into();
                // Local and remote now hold the same bytes, so there is no pending local change.
                self.dirty = false;
                self.microsoft.add_history(
                    "synced",
                    SyncStatus::Synced,
                    Some(comparison),
                    Some(&report.base_id),
                    Some(&report.local_id),
                    Some(&report.remote_id),
                    report.merged_id.as_deref(),
                    "Local and Word versions are equal",
                    0,
                );
            }
            VersionComparison::RemoteAhead => {
                self.microsoft.snapshots.pin(&remote_snap.id);
                self.microsoft.status = SyncStatus::RemoteNewer;
                self.microsoft.detail = "Word saved a newer version. Quill did not overwrite or apply it yet.".into();
                self.microsoft.add_history(
                    "remoteNewer",
                    SyncStatus::RemoteNewer,
                    Some(comparison),
                    Some(&report.base_id),
                    Some(&report.local_id),
                    Some(&report.remote_id),
                    None,
                    "Word saved a newer version; waiting for the user to load it",
                    0,
                );
            }
            VersionComparison::LocalAhead => {
                self.microsoft.status = SyncStatus::Pending;
                self.microsoft.detail = "Changes in Quill are waiting. Automatic upload is disabled until the Phase 0 upload guarantee is proven.".into();
                self.microsoft.add_history(
                    "localAhead",
                    SyncStatus::Pending,
                    Some(comparison),
                    Some(&report.base_id),
                    Some(&report.local_id),
                    Some(&report.remote_id),
                    report.merged_id.as_deref(),
                    "Only Quill changed; automatic upload is disabled",
                    0,
                );
            }
            VersionComparison::Diverged => {
                if let Some(bytes) = &report.merged_bytes {
                    self.microsoft.snapshots.push(bytes.clone(), None, None, "merged");
                }
                let applied = if let Some(doc) = report.merged.clone() {
                    self.set_document(doc);
                    self.dirty = true;
                    true
                } else {
                    false
                };
                // The server still holds the remote version; that is the base for the next compare.
                self.microsoft.snapshots.pin(&report.remote_id);
                if baseline_id != report.remote_id {
                    self.microsoft.snapshots.unpin(&baseline_id);
                }
                self.microsoft.baseline_id = Some(report.remote_id.clone());
                self.microsoft.status = SyncStatus::Pending;
                self.microsoft.detail = if applied {
                    "Merged Quill and Word changes locally. Automatic upload is disabled until the Phase 0 upload guarantee is proven.".into()
                } else {
                    "Merge succeeded but no document was applied; automatic upload is disabled.".into()
                };
                self.microsoft.add_history(
                    "merged",
                    SyncStatus::Pending,
                    Some(comparison),
                    Some(&report.base_id),
                    Some(&report.local_id),
                    Some(&report.remote_id),
                    report.merged_id.as_deref(),
                    if applied { "Merged locally; upload waits for the Phase 0 gate" } else { "Merged; not applied" },
                    0,
                );
            }
        }
        Ok(report)
    }

    /// Resolve the latest open conflict: `"local"` keeps the Quill version, `"remote"` loads
    /// the Word version into the session. Nothing is uploaded automatically.
    pub fn microsoft_resolve(&mut self, choice: &str) -> Result<(), String> {
        let conflict = self
            .microsoft
            .latest_unresolved_conflict()
            .cloned()
            .ok_or_else(|| "there is no unresolved sync conflict".to_string())?;
        match choice {
            "local" => {
                if let Some(record) = self.microsoft.conflicts.iter_mut().find(|record| record.id == conflict.id) {
                    record.resolved = Some("local".into());
                }
                self.microsoft.snapshots.unpin(&conflict.base_id);
                self.microsoft.snapshots.unpin(&conflict.local_id);
                self.microsoft.snapshots.pin(&conflict.remote_id);
                // Future compares use the Word version currently on the server as the base.
                self.microsoft.baseline_id = Some(conflict.remote_id.clone());
                self.microsoft.status = SyncStatus::Pending;
                self.microsoft.detail = "Kept the Quill version. Automatic upload is disabled until the Phase 0 upload guarantee is proven.".into();
                self.dirty = true;
                self.microsoft.add_history(
                    "resolvedLocal",
                    SyncStatus::Pending,
                    Some("diverged"),
                    Some(&conflict.base_id),
                    Some(&conflict.local_id),
                    Some(&conflict.remote_id),
                    Some(&conflict.local_id),
                    "User kept the Quill version; upload is disabled",
                    conflict.conflicts.len(),
                );
                Ok(())
            }
            "remote" => {
                let Some(snapshot) = self.microsoft.snapshots.get(&conflict.remote_id).cloned() else {
                    let detail = "the Word snapshot for this conflict is missing".to_string();
                    self.microsoft.mark_failed(detail.clone(), Some(&conflict.base_id), Some(&conflict.local_id), Some(&conflict.remote_id));
                    return Err(detail);
                };
                let doc = match wordcraft_docx::read(&snapshot.bytes[..]) {
                    Ok(doc) => doc,
                    Err(e) => {
                        let detail = format!("could not read the Word version: {e}");
                        self.microsoft.mark_failed(detail.clone(), Some(&conflict.base_id), Some(&conflict.local_id), Some(&conflict.remote_id));
                        return Err(detail);
                    }
                };
                self.set_document(doc);
                if let Some(location) = &mut self.microsoft.location {
                    location.etag = snapshot.etag.clone();
                    location.version = snapshot.version.clone();
                }
                if let Some(record) = self.microsoft.conflicts.iter_mut().find(|record| record.id == conflict.id) {
                    record.resolved = Some("remote".into());
                }
                self.microsoft.snapshots.unpin(&conflict.base_id);
                self.microsoft.snapshots.unpin(&conflict.local_id);
                self.microsoft.snapshots.pin(&conflict.remote_id);
                self.microsoft.baseline_id = Some(conflict.remote_id.clone());
                self.microsoft.status = SyncStatus::Synced;
                self.microsoft.detail = "Loaded the Word version; document is in sync.".into();
                self.dirty = false;
                self.microsoft.add_history(
                    "resolvedRemote",
                    SyncStatus::Synced,
                    Some("diverged"),
                    Some(&conflict.base_id),
                    Some(&conflict.local_id),
                    Some(&conflict.remote_id),
                    Some(&conflict.remote_id),
                    "User loaded the Word version",
                    conflict.conflicts.len(),
                );
                Ok(())
            }
            _ => Err("choice must be \"local\" or \"remote\"".into()),
        }
    }

    /// Load the latest untouched Word version after `RemoteNewer`. Quill's local edits are
    /// replaced by the Word version in the session; the local snapshot stays in history.
    pub fn microsoft_apply_remote(&mut self) -> Result<(), String> {
        if self.microsoft.status != SyncStatus::RemoteNewer {
            return Err("there is no newer Word version waiting to be loaded".into());
        }
        if self.dirty {
            return Err("Quill has unsaved local changes; compare with Word before loading the Word version".into());
        }
        let old_base = self.microsoft.baseline_id.clone();
        let Some(snapshot) = self
            .microsoft
            .snapshots
            .snapshots()
            .iter()
            .rev()
            .find(|snapshot| snapshot.label == "remote")
            .cloned()
        else {
            let detail = "no downloaded Word snapshot is available".to_string();
            self.microsoft.mark_failed(detail.clone(), old_base.as_deref(), None, None);
            return Err(detail);
        };
        let doc = match wordcraft_docx::read(&snapshot.bytes[..]) {
            Ok(doc) => doc,
            Err(e) => {
                let detail = format!("could not read the Word version: {e}");
                self.microsoft.mark_failed(detail.clone(), old_base.as_deref(), Some(&snapshot.id), Some(&snapshot.id));
                return Err(detail);
            }
        };
        self.set_document(doc);
        if let Some(location) = &mut self.microsoft.location {
            location.etag = snapshot.etag.clone();
            location.version = snapshot.version.clone();
        }
        self.microsoft.snapshots.pin(&snapshot.id);
        if let Some(old) = old_base.as_deref().filter(|old| *old != snapshot.id) {
            self.microsoft.snapshots.unpin(old);
        }
        self.microsoft.baseline_id = Some(snapshot.id.clone());
        self.microsoft.status = SyncStatus::Synced;
        self.microsoft.detail = "Loaded the Word version; document is in sync.".into();
        self.dirty = false;
        self.microsoft.add_history(
            "remoteApplied",
            SyncStatus::Synced,
            Some("remoteAhead"),
            old_base.as_deref(),
            old_base.as_deref(),
            Some(&snapshot.id),
            Some(&snapshot.id),
            "Loaded the newer Word version",
            0,
        );
        Ok(())
    }

    /// Forget the Microsoft 365 connection.
    pub fn microsoft_disconnect(&mut self) {
        self.microsoft.disconnect();
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("microsoft.status", "Microsoft 365 Sync Status", "File › Microsoft 365", status).params("{}").pure(),
        CommandSpec::new("microsoft.history", "Microsoft 365 Sync History", "File › Microsoft 365", history).params("{}").pure(),
        CommandSpec::new("microsoft.resolve", "Resolve Microsoft 365 Conflict", "File › Microsoft 365", resolve)
            .params(r#"{"choice": "local" (keep the Quill version) | "remote" (load the Word version)}"#)
            .pure(),
        CommandSpec::new("microsoft.applyRemote", "Load Newer Word Version", "File › Microsoft 365", apply_remote).params("{}").pure(),
        CommandSpec::new("microsoft.disconnect", "Disconnect Microsoft 365", "File › Microsoft 365", disconnect).params("{}").pure(),
    ]
}

fn status(s: &mut Session, _: &Value) -> CmdResult {
    let effective = s.microsoft.effective_status(s.dirty);
    Ok(json!({
        "connected": s.microsoft.connected,
        "status": effective.key(),
        "label": effective.label(),
        "labelDa": effective.label_da(),
        "detail": s.microsoft.detail,
        "autoUploadAllowed": AUTO_UPLOAD_ALLOWED,
        "uploadGuaranteeProven": UPLOAD_GUARANTEE_PROVEN,
        "location": s.microsoft.location,
        "baselineId": s.microsoft.baseline_id,
        "snapshots": s.microsoft.snapshots.len(),
        "history": s.microsoft.history,
        "conflicts": s.microsoft.conflicts,
    }))
}

fn history(s: &mut Session, _: &Value) -> CmdResult {
    Ok(json!({"entries": s.microsoft.history, "conflicts": s.microsoft.conflicts}))
}

fn resolve(s: &mut Session, v: &Value) -> CmdResult {
    let choice = p::req_str(v, "choice")?;
    s.microsoft_resolve(choice).map_err(CmdError::Failed)?;
    let effective = s.microsoft.effective_status(s.dirty);
    Ok(json!({"resolved": choice, "status": effective.key(), "labelDa": effective.label_da(), "autoUploadAllowed": AUTO_UPLOAD_ALLOWED}))
}

fn apply_remote(s: &mut Session, _: &Value) -> CmdResult {
    s.microsoft_apply_remote().map_err(CmdError::Failed)?;
    let effective = s.microsoft.effective_status(s.dirty);
    Ok(json!({"status": effective.key(), "labelDa": effective.label_da()}))
}

fn disconnect(s: &mut Session, _: &Value) -> CmdResult {
    s.microsoft_disconnect();
    Ok(json!({"connected": false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wordcraft_doc::props::CharProps;
    use wordcraft_doc::{Block, Document, Paragraph};
    use wordcraft_docx::sync::merge_docx as _merge_docx;

    fn block(text: &str, id: &str) -> std::sync::Arc<Block> {
        let mut p = Paragraph::with_text(text, CharProps::default());
        p.sync_id = Some(id.into());
        std::sync::Arc::new(Block::Para(p))
    }

    fn base_doc() -> Document {
        let mut d = Document::new();
        d.body = vec![block("One", "10000001"), block("Two", "10000002")];
        d
    }

    fn with_text(mut d: Document, index: usize, text: &str) -> Document {
        let old = d.body[index].as_para().expect("para").clone();
        let mut p = Paragraph::with_text(text, old.mark.clone());
        p.sync_id = old.sync_id.clone();
        *std::sync::Arc::make_mut(&mut d.body[index]) = Block::Para(p);
        d
    }

    fn location() -> MicrosoftLocation {
        MicrosoftLocation { drive_id: "drive".into(), item_id: "item".into(), name: "report.docx".into(), ..Default::default() }
    }

    #[test]
    fn status_labels_match_the_five_required_states() {
        assert_eq!(SyncStatus::Synced.label_da(), "Synkroniseret");
        assert_eq!(SyncStatus::Pending.label_da(), "Ændringer afventer");
        assert_eq!(SyncStatus::RemoteNewer.label_da(), "Word har gemt en nyere version");
        assert_eq!(SyncStatus::Conflict.label_da(), "Konflikt kræver handling");
        assert_eq!(SyncStatus::Failed.label_da(), "Synkronisering mislykkedes");
        const {
            assert!(!AUTO_UPLOAD_ALLOWED);
        }
    }

    #[test]
    fn merges_different_local_and_word_edits_locally_and_never_uploads() {
        let base = base_doc();
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let mut session = Session::new(base.clone());
        session.microsoft_connect(location(), &base_bytes).expect("connect");

        // Local edits paragraph 1.
        let local_doc = with_text(base.clone(), 0, "One local");
        session.doc = local_doc;
        session.dirty = true;

        // Word edits paragraph 2.
        let remote_bytes = wordcraft_docx::write(&with_text(base.clone(), 1, "Two Word")).expect("write remote");
        let report = session.microsoft_sync_remote(remote_bytes, Some("etag-2".into()), Some("2".into())).expect("sync");
        assert_eq!(report.comparison, VersionComparison::Diverged);
        assert!(report.is_merged(), "{:?}", report.conflicts);
        assert_eq!(session.microsoft.status, SyncStatus::Pending);
        assert!(!session.microsoft.auto_upload_allowed());
        let texts: Vec<String> = session
            .doc
            .body
            .iter()
            .map(|b| b.as_para().expect("para").text.clone())
            .collect();
        assert_eq!(texts, ["One local", "Two Word"]);
        assert!(session.dirty, "merged local result is not uploaded");
        let last = session.microsoft.history.last().expect("history");
        assert_eq!(last.event, "merged");
        assert_eq!(last.comparison.as_deref(), Some("diverged"));
    }

    #[test]
    fn word_newer_version_is_reported_and_can_be_loaded() {
        let base = base_doc();
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let mut session = Session::new(base.clone());
        session.microsoft_connect(location(), &base_bytes).expect("connect");

        let remote_bytes = wordcraft_docx::write(&with_text(base.clone(), 1, "Two Word")).expect("write remote");
        let report = session.microsoft_sync_remote(remote_bytes, Some("etag-2".into()), Some("2".into())).expect("sync");
        assert_eq!(report.comparison, VersionComparison::RemoteAhead);
        assert_eq!(session.microsoft.status, SyncStatus::RemoteNewer);
        assert_eq!(session.microsoft.effective_status(false), SyncStatus::RemoteNewer);
        assert_eq!(session.doc.body[1].as_para().expect("para").text, "Two", "Word version is not applied until chosen");

        session.microsoft_apply_remote().expect("apply remote");
        assert_eq!(session.microsoft.status, SyncStatus::Synced);
        assert_eq!(session.doc.body[1].as_para().expect("para").text, "Two Word");
        assert!(!session.dirty);
        let base_id = wordcraft_docx::sync::sha256_hex(&base_bytes);
        let last = session.microsoft.history.last().expect("history");
        assert_eq!(last.event, "remoteApplied");
        assert_eq!(last.local_id.as_deref(), Some(base_id.as_str()), "the local history id must name the local snapshot, not the Word snapshot");
        assert_eq!(last.remote_id.as_deref(), Some(session.microsoft.baseline_id.as_deref().unwrap_or("")));
    }

    #[test]
    fn applying_a_newer_word_version_does_not_discard_unsaved_quill_edits() {
        let base = base_doc();
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let mut session = Session::new(base.clone());
        session.microsoft_connect(location(), &base_bytes).expect("connect");

        let remote_bytes = wordcraft_docx::write(&with_text(base.clone(), 1, "Two Word")).expect("write remote");
        session.microsoft_sync_remote(remote_bytes, Some("etag-2".into()), Some("2".into())).expect("sync");
        assert_eq!(session.microsoft.status, SyncStatus::RemoteNewer);

        session.doc = with_text(base.clone(), 0, "One local after Word saved");
        session.dirty = true;
        let error = session.microsoft_apply_remote().expect_err("local edits must block loading the Word version");
        assert!(error.contains("unsaved local changes"), "{error}");
        assert_eq!(session.microsoft.status, SyncStatus::RemoteNewer);
        assert_eq!(session.doc.body[0].as_para().expect("para").text, "One local after Word saved");
        assert!(session.dirty);
    }

    #[test]
    fn equal_local_and_remote_bytes_clear_dirty_and_show_synced() {
        let base = base_doc();
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let mut session = Session::new(base.clone());
        session.microsoft_connect(location(), &base_bytes).expect("connect");

        let changed = with_text(base.clone(), 0, "One same on both sides");
        let changed_bytes = wordcraft_docx::write(&changed).expect("write changed");
        session.doc = changed;
        session.dirty = true;
        let report = session.microsoft_sync_remote(changed_bytes, Some("etag-2".into()), Some("2".into())).expect("sync");
        assert_eq!(report.comparison, VersionComparison::Equal);
        assert_eq!(session.microsoft.status, SyncStatus::Synced);
        assert_eq!(session.microsoft.effective_status(session.dirty), SyncStatus::Synced);
        assert!(!session.dirty, "equal bytes mean there is no pending local change");
    }

    #[test]
    fn a_newer_word_version_without_etag_clears_stale_metadata_but_an_unchanged_remote_keeps_it() {
        let base = base_doc();
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let mut loc = location();
        loc.etag = Some("\"etag-1\"".into());
        loc.version = Some("1".into());
        let mut session = Session::new(base.clone());
        session.microsoft_connect(loc, &base_bytes).expect("connect");

        // Local-only changes leave the remote version untouched; the known ETag is still valid.
        session.doc = with_text(base.clone(), 0, "One local");
        session.dirty = true;
        let report = session.microsoft_sync_remote(base_bytes.clone(), None, None).expect("sync local ahead");
        assert_eq!(report.comparison, VersionComparison::LocalAhead);
        let location = session.microsoft.location.as_ref().expect("location");
        assert_eq!(location.etag.as_deref(), Some("\"etag-1\""));
        assert_eq!(location.version.as_deref(), Some("1"));

        // A new Word version without metadata must not keep the old baseline metadata.
        session.dirty = false;
        let remote_bytes = wordcraft_docx::write(&with_text(base.clone(), 1, "Two Word")).expect("write remote");
        let report = session.microsoft_sync_remote(remote_bytes, None, None).expect("sync remote ahead");
        assert_eq!(report.comparison, VersionComparison::RemoteAhead);
        let location = session.microsoft.location.as_ref().expect("location");
        assert_eq!(location.etag, None);
        assert_eq!(location.version, None);
    }

    #[test]
    fn conflict_is_registered_and_resolved_without_overwriting() {
        let base = base_doc();
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let mut session = Session::new(base.clone());
        session.microsoft_connect(location(), &base_bytes).expect("connect");

        session.doc = with_text(base.clone(), 0, "One local");
        session.dirty = true;
        let remote_bytes = wordcraft_docx::write(&with_text(base.clone(), 0, "One Word")).expect("write remote");

        let report = session.microsoft_sync_remote(remote_bytes, Some("etag-2".into()), Some("2".into())).expect("sync");
        assert!(report.is_conflict());
        assert!(report.merged_bytes.is_none());
        assert_eq!(session.microsoft.status, SyncStatus::Conflict);
        assert_eq!(session.microsoft.conflicts.len(), 1);
        assert_eq!(session.doc.body[0].as_para().expect("para").text, "One local", "local document is untouched");

        session.microsoft_resolve("remote").expect("resolve remote");
        assert_eq!(session.microsoft.status, SyncStatus::Synced);
        assert_eq!(session.doc.body[0].as_para().expect("para").text, "One Word");
        assert_eq!(session.microsoft.conflicts[0].resolved.as_deref(), Some("remote"));
        assert!(!session.dirty);
    }

    #[test]
    fn keeping_local_conflict_marks_pending_and_keeps_the_document() {
        let base = base_doc();
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let mut session = Session::new(base.clone());
        session.microsoft_connect(location(), &base_bytes).expect("connect");
        session.doc = with_text(base.clone(), 0, "One local");
        session.dirty = true;
        let remote_bytes = wordcraft_docx::write(&with_text(base.clone(), 0, "One Word")).expect("write remote");
        session.microsoft_sync_remote(remote_bytes, None, None).expect("sync");
        session.microsoft_resolve("local").expect("resolve local");
        assert_eq!(session.microsoft.status, SyncStatus::Pending);
        assert_eq!(session.doc.body[0].as_para().expect("para").text, "One local");
        assert_eq!(session.microsoft.conflicts[0].resolved.as_deref(), Some("local"));
    }

    #[test]
    fn status_command_exposes_five_states_and_history() {
        let base = base_doc();
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let mut session = Session::new(base);
        session.microsoft_connect(location(), &base_bytes).expect("connect");
        let out = session.run("microsoft.status", &json!({})).expect("status");
        assert_eq!(out["status"], "synced");
        assert_eq!(out["labelDa"], "Synkroniseret");
        assert_eq!(out["autoUploadAllowed"], false);
        assert_eq!(out["connected"], true);
        let hist = session.run("microsoft.history", &json!({})).expect("history");
        assert!(hist["entries"].as_array().is_some_and(|a| !a.is_empty()));
    }

    #[test]
    fn local_dirty_turns_synced_into_pending() {
        let base = base_doc();
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let mut session = Session::new(base);
        session.microsoft_connect(location(), &base_bytes).expect("connect");
        assert_eq!(session.microsoft.effective_status(false), SyncStatus::Synced);
        assert_eq!(session.microsoft.effective_status(true), SyncStatus::Pending);
        assert_eq!(session.microsoft.effective_status(true).label_da(), "Ændringer afventer");
    }

    #[test]
    fn merge_docx_import_is_used() {
        let base = base_doc();
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let remote = wordcraft_docx::write(&with_text(base.clone(), 1, "Two Word")).expect("write remote");
        let r = _merge_docx(&base_bytes, &base_bytes, &remote).expect("merge");
        assert_eq!(r.comparison, VersionComparison::RemoteAhead);
    }

    #[test]
    fn baseline_without_paragraph_ids_stays_synced_and_merges_disjoint_edits() {
        let mut base = Document::new();
        base.body = vec![
            std::sync::Arc::new(Block::Para(Paragraph::with_text("One", CharProps::default()))),
            std::sync::Arc::new(Block::Para(Paragraph::with_text("Two", CharProps::default()))),
        ];
        assert!(base.body.iter().all(|b| b.as_para().expect("para").sync_id.is_none()));
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let mut session = Session::new(base.clone());
        session.microsoft_connect(location(), &base_bytes).expect("connect");

        // An unchanged document compares equal to the raw baseline even though writing it again
        // could produce different zip bytes.
        let report = session.microsoft_sync_remote(base_bytes.clone(), None, None).expect("sync unchanged");
        assert_eq!(report.comparison, VersionComparison::Equal);
        assert_eq!(session.microsoft.status, SyncStatus::Synced);
        assert!(session.microsoft.conflicts.is_empty());

        // Both sides edit different paragraphs in a file that has no w14:paraId at all.
        session.doc = with_text(base.clone(), 0, "One local");
        session.dirty = true;
        let remote_bytes = wordcraft_docx::write(&with_text(base.clone(), 1, "Two Word")).expect("write remote");
        let report = session.microsoft_sync_remote(remote_bytes, None, None).expect("sync merged");
        assert_eq!(report.comparison, VersionComparison::Diverged);
        assert!(report.is_merged(), "{:?}", report.conflicts);
        let texts: Vec<String> = session.doc.body.iter().map(|b| b.as_para().expect("para").text.clone()).collect();
        assert_eq!(texts, ["One local", "Two Word"]);
    }

    #[test]
    fn divergent_regenerated_paragraph_ids_do_not_duplicate_content() {
        let base = base_doc();
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let mut session = Session::new(base.clone());
        session.microsoft_connect(location(), &base_bytes).expect("connect");

        let mut local = base.clone();
        let mut one = Paragraph::with_text("One local", CharProps::default());
        one.sync_id = Some("AAAA0001".into());
        *std::sync::Arc::make_mut(&mut local.body[0]) = Block::Para(one);
        let mut two = Paragraph::with_text("Two", CharProps::default());
        two.sync_id = Some("BBBB0002".into());
        *std::sync::Arc::make_mut(&mut local.body[1]) = Block::Para(two);
        session.doc = local;
        session.dirty = true;

        let remote_bytes = wordcraft_docx::write(&with_text(base.clone(), 1, "Two Word")).expect("write remote");
        let report = session.microsoft_sync_remote(remote_bytes, None, None).expect("sync");
        assert!(report.is_merged(), "{:?}", report.conflicts);
        let texts: Vec<String> = session.doc.body.iter().map(|b| b.as_para().expect("para").text.clone()).collect();
        assert_eq!(texts, ["One local", "Two Word"]);
        assert_eq!(session.doc.body.len(), 2);
    }

    #[test]
    fn normal_simultaneous_saves_with_new_core_timestamps_merge() {
        let base = base_doc();
        let base_bytes = wordcraft_docx::write(&base).expect("write base");
        let mut session = Session::new(base.clone());
        session.microsoft_connect(location(), &base_bytes).expect("connect");

        let mut local = with_text(base.clone(), 0, "One local");
        local.core.modified = "2026-12-23T11:00:00Z".into();
        local.core.last_modified_by = "Quill".into();
        local.core.revision = base.core.revision + 1;
        session.doc = local;
        session.dirty = true;

        let mut remote = with_text(base.clone(), 1, "Two Word");
        remote.core.modified = "2026-12-23T12:00:00Z".into();
        remote.core.last_modified_by = "Word".into();
        remote.core.revision = base.core.revision + 1;
        let remote_bytes = wordcraft_docx::write(&remote).expect("write remote");
        let report = session.microsoft_sync_remote(remote_bytes, None, None).expect("sync");
        assert!(report.is_merged(), "{:?}", report.conflicts);
        let texts: Vec<String> = session.doc.body.iter().map(|b| b.as_para().expect("para").text.clone()).collect();
        assert_eq!(texts, ["One local", "Two Word"]);
        assert_eq!(session.doc.core.modified, "2026-12-23T12:00:00Z");
        assert_eq!(session.doc.core.revision, base.core.revision + 1);
    }
}
