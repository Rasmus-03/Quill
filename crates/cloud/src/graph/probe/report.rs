//! Report data and Markdown/JSON rendering for the isolated Phase 0 upload probe.
//!
//! This module is compiled only with the `phase0-probe` feature. The normal cloud client stays
//! read-only and automatic upload stays locked in `wordcraft-engine`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::super::probe::{CommitStyle, CreatedSession, DriveVersion, HttpTrace, ProbeAssessment, ProbeMode};

/// Protocol identifier written into every probe report.
pub const PROTOCOL_NAME: &str = "quill-m365-phase0-upload-probe/1";

/// Metadata and content hash for one snapshot of the test file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SnapshotMetadata {
    /// Step name, such as `baseline_before_word_save`.
    pub step: String,
    /// UTC time of the metadata request.
    pub at: String,
    /// HTTP status of the metadata request.
    pub http_status: Option<u16>,
    /// ETag of the file at this step.
    pub etag: Option<String>,
    /// cTag of the file at this step.
    pub ctag: Option<String>,
    /// Graph's `lastModifiedDateTime` at this step.
    pub last_modified_date_time: Option<String>,
    /// Downloaded size in bytes.
    pub size: u64,
    /// SHA-256 of the downloaded bytes.
    pub sha256: String,
    /// Whether the expected marker text was found in the DOCX, when checked.
    pub marker_found: Option<bool>,
}

/// Summary of one upload-session creation request.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionRecord {
    /// HTTP status of the create-session request.
    pub status: Option<u16>,
    /// Graph's `expirationDateTime` when a session was created.
    pub expiration_date_time: Option<String>,
    /// Redacted HTTP trace for the request.
    pub trace: HttpTrace,
}

impl SessionRecord {
    pub(crate) fn from_created(created: &CreatedSession) -> Self {
        Self { status: created.status(), expiration_date_time: created.expiration_date_time.clone(), trace: created.trace.clone() }
    }
}

/// Version history answer from Graph's `/versions` endpoint.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VersionsRecord {
    /// Redacted HTTP trace for the versions request.
    pub trace: HttpTrace,
    /// Version entries Graph returned.
    pub versions: Vec<DriveVersion>,
}

/// Machine and Word settings recorded with a probe run.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TestEnvironment {
    /// Operating system and architecture label.
    pub os: String,
    /// CPU architecture label.
    pub arch: String,
    /// Desktop Word version, when known.
    pub word_version: Option<String>,
    /// Word AutoSave setting, when known.
    pub autosave: Option<String>,
}

/// Full observation report for one probe run.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunReport {
    /// Protocol identifier.
    pub protocol: String,
    /// Start time in UTC.
    pub started_utc: String,
    /// End time in UTC.
    pub finished_utc: Option<String>,
    /// Upload-session mode.
    pub mode: ProbeMode,
    /// Explicit commit style for deferred mode.
    pub commit_style: Option<CommitStyle>,
    /// Graph drive id.
    pub drive_id: String,
    /// Graph item id.
    pub item_id: String,
    /// File name.
    pub file_name: String,
    /// Graph `webUrl`, when returned.
    pub web_url: Option<String>,
    /// Graph `parentReference.path`, when returned.
    pub parent_reference_path: Option<String>,
    /// Machine and Word settings.
    pub environment: TestEnvironment,
    /// Marker texts used in the test.
    pub markers: BTreeMap<String, String>,
    /// Snapshot before the first Word save.
    pub baseline: SnapshotMetadata,
    /// Snapshot after the first Word save.
    pub after_word_save: SnapshotMetadata,
    /// Snapshot after the Word save between session creation and commit.
    pub word_mid_session: Option<SnapshotMetadata>,
    /// Snapshot after the upload/commit attempt.
    pub after_attempt: Option<SnapshotMetadata>,
    /// Trace for resolving the item by path, when a path was used.
    pub path_resolution: Option<HttpTrace>,
    /// Metadata request traces in step order.
    pub metadata_traces: Vec<HttpTrace>,
    /// Stale-session creation attempt made after the first Word save.
    pub stale_session: Option<SessionRecord>,
    /// Cancel request when the stale session was unexpectedly accepted.
    pub stale_cancel: Option<HttpTrace>,
    /// Upload-session creation for the mid-session Word-save test.
    pub session_create: SessionRecord,
    /// Final byte-range upload request.
    pub upload: Option<HttpTrace>,
    /// Explicit commit request in deferred mode.
    pub commit: Option<HttpTrace>,
    /// Version history before the upload attempt.
    pub versions_before: Option<VersionsRecord>,
    /// Version history after the upload attempt.
    pub versions_after: Option<VersionsRecord>,
    /// What the operator saw in desktop Word.
    pub word_observation: String,
    /// Run notes and anomalies.
    pub notes: Vec<String>,
    /// Conservative tool assessment.
    pub assessment: ProbeAssessment,
}

fn escape_cell(text: &str) -> String {
    text.replace('|', "\\|").replace('`', "'")
}

fn markdown_trace(out: &mut String, trace: &HttpTrace) {
    let _ = writeln!(out, "### {} (`{}`, {})", trace.step, trace.method, trace.at);
    let _ = writeln!(out, "- URL: `{}`", escape_cell(&trace.url));
    let _ = writeln!(out, "- HTTP-status: {}", trace.status.map_or_else(|| "(ingen respons)".into(), |s| s.to_string()));
    if let Some(etag) = &trace.response_etag {
        let _ = writeln!(out, "- Response ETag: `{}`", escape_cell(etag));
    }
    if let Some(version) = &trace.response_version_id {
        let _ = writeln!(out, "- Response versions-id: `{}`", escape_cell(version));
    }
    let request_headers: Vec<String> =
        trace.request_headers.iter().map(|h| format!("`{}: {}`", escape_cell(&h.name), escape_cell(&h.value))).collect();
    let _ = writeln!(out, "- Request-headere: {}", if request_headers.is_empty() { "(ingen)".into() } else { request_headers.join(", ") });
    if let Some(body) = &trace.request_body {
        let _ = writeln!(out, "- Request-body: `{}`", escape_cell(body));
    }
    if !trace.response_headers.is_empty() {
        let response_headers: Vec<String> =
            trace.response_headers.iter().map(|h| format!("`{}: {}`", escape_cell(&h.name), escape_cell(&h.value))).collect();
        let _ = writeln!(out, "- Response-headere: {}", response_headers.join(", "));
    }
    if !trace.response_body.is_empty() {
        let body = escape_cell(&trace.response_body);
        let short: String = body.chars().take(700).collect();
        let suffix = if body.chars().count() > 700 { " …" } else { "" };
        let _ = writeln!(out, "- Response-body (saneret): `{short}{suffix}`");
    }
    if let Some(error) = &trace.error {
        let _ = writeln!(out, "- Fejl: {}", escape_cell(error));
    }
    let _ = writeln!(out);
}

fn markdown_versions(out: &mut String, title: &str, record: &VersionsRecord) {
    let _ = writeln!(out, "### {title}");
    let _ = writeln!(out, "- HTTP-status: {:?}", record.trace.status);
    if let Some(error) = &record.trace.error {
        let _ = writeln!(out, "- Fejl: {}", escape_cell(error));
    }
    if record.versions.is_empty() {
        let _ = writeln!(out, "- Versioner: (ingen liste modtaget)");
    } else {
        let _ = writeln!(out, "\n| Versions-id | Størrelse | Ændret |");
        let _ = writeln!(out, "|---|---:|---|");
        for version in &record.versions {
            let _ = writeln!(
                out,
                "| `{}` | {} | {} |",
                escape_cell(&version.id),
                version.size.map_or_else(|| "?".into(), |s| s.to_string()),
                escape_cell(version.last_modified_date_time.as_deref().unwrap_or("?"))
            );
        }
    }
    let _ = writeln!(out);
}

/// Render a run report as the Markdown test protocol.
pub fn markdown_report(report: &RunReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# Fase 0 upload-probe – Microsoft Graph ({})", report.mode.key());
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "> Genereret af det isolerede testværktøj `m365_upload_probe` (protocol `{}`).  \n> **`AUTO_UPLOAD_ALLOWED` er fortsat `false`.** Denne rapport er observationsgrundlag, ikke en automatisk Go-beslutning.",
        report.protocol
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "## Testbetingelser");
    let _ = writeln!(out, "- Start (UTC): {}", report.started_utc);
    let _ = writeln!(out, "- Slut (UTC): {}", report.finished_utc.as_deref().unwrap_or("?"));
    let _ = writeln!(out, "- OS/arkitektur: {} ({})", report.environment.os, report.environment.arch);
    let _ = writeln!(out, "- Word-version: {}", report.environment.word_version.as_deref().unwrap_or("ikke angivet"));
    let _ = writeln!(out, "- Word AutoSave: {}", report.environment.autosave.as_deref().unwrap_or("ikke angivet"));
    let _ = writeln!(out, "- Drive-id: `{}`", escape_cell(&report.drive_id));
    let _ = writeln!(out, "- Item-id: `{}`", escape_cell(&report.item_id));
    let _ = writeln!(out, "- Filnavn: `{}`", escape_cell(&report.file_name));
    if let Some(url) = &report.web_url {
        let _ = writeln!(out, "- webUrl: {}", escape_cell(url));
    }
    if let Some(parent) = &report.parent_reference_path {
        let _ = writeln!(out, "- parentReference.path: `{}`", escape_cell(parent));
    }
    let _ = writeln!(out, "- Upload-tilstand: `{}`", report.mode.key());
    let _ = writeln!(out, "- Commit-stil: {}", report.commit_style.map_or_else(|| "(ikke relevant for simple)".into(), |s| format!("`{}`", s.key())));
    if !report.markers.is_empty() {
        let _ = writeln!(out, "- Testmarkører:");
        for (key, value) in &report.markers {
            let _ = writeln!(out, "  - `{key}`: `{}`", escape_cell(value));
        }
    }
    let _ = writeln!(out, "- Testfilen skal være en disposabel kopi i en testtenant; testen kan overskrive den, hvis Graph ikke afviser.");
    let _ = writeln!(out);

    let _ = writeln!(out, "## Metadata, ETag og hashes");
    let _ = writeln!(out, "| Trin | HTTP | Tid (UTC) | ETag | cTag | Sidst ændret | Størrelse | SHA-256 | Markør fundet |");
    let _ = writeln!(out, "|---|---|---|---|---|---|---:|---|---|");
    let mut rows: Vec<&SnapshotMetadata> = vec![&report.baseline, &report.after_word_save];
    if let Some(mid) = &report.word_mid_session {
        rows.push(mid);
    }
    if let Some(after) = &report.after_attempt {
        rows.push(after);
    }
    for row in rows {
        let marker = match row.marker_found {
            Some(true) => "ja",
            Some(false) => "nej",
            None => "?",
        };
        let _ = writeln!(
            out,
            "| {} | {} | {} | `{}` | `{}` | {} | {} | `{}` | {} |",
            escape_cell(&row.step),
            row.http_status.map_or_else(|| "?".into(), |s| s.to_string()),
            row.at,
            escape_cell(row.etag.as_deref().unwrap_or("(ingen)")),
            escape_cell(row.ctag.as_deref().unwrap_or("(ingen)")),
            escape_cell(row.last_modified_date_time.as_deref().unwrap_or("?")),
            row.size,
            row.sha256,
            marker
        );
    }
    let _ = writeln!(out);

    let _ = writeln!(out, "## Graph-request og response");
    if let Some(trace) = &report.path_resolution {
        markdown_trace(&mut out, trace);
    }
    for trace in &report.metadata_traces {
        markdown_trace(&mut out, trace);
    }
    if let Some(session) = &report.stale_session {
        markdown_trace(&mut out, &session.trace);
        if let Some(cancel) = &report.stale_cancel {
            markdown_trace(&mut out, cancel);
        }
    }
    markdown_trace(&mut out, &report.session_create.trace);
    if let Some(upload) = &report.upload {
        markdown_trace(&mut out, upload);
    }
    if let Some(commit) = &report.commit {
        markdown_trace(&mut out, commit);
    }
    if let Some(versions) = &report.versions_before {
        markdown_versions(&mut out, "Versionshistorik før upload", versions);
    }
    if let Some(versions) = &report.versions_after {
        markdown_versions(&mut out, "Versionshistorik efter upload", versions);
    }

    let _ = writeln!(out, "## Word-adfærd");
    if report.word_observation.trim().is_empty() {
        let _ =
            writeln!(out, "Word-adfærd blev ikke registreret i kørslen. Udfyld manuelt ud fra Word (reload/dialog/konflikt/reparation/næste gem).");
    } else {
        let _ = writeln!(out, "{}", report.word_observation);
    }
    let _ = writeln!(
        out,
        "\nKontroller manuelt: AutoSave-status, om Word indlæste den eksterne version, om en dialog/reparation blev vist, og om næste Word-gemning overskrev Quills upload."
    );
    let _ = writeln!(out);

    let _ = writeln!(out, "## Kan en samtidig Word-gemning blive overskrevet?");
    let overwritten = report.assessment.overwrite_observed;
    let preserved = report.assessment.word_save_preserved;
    let _ = writeln!(
        out,
        "- Observation: {}",
        if overwritten {
            "**JA – værktøjets bytes blev den gældende fil, og Word-gemningen midt i sessionen blev erstattet.**"
        } else if preserved == Some(true) {
            "Nej – Words gemte version var stadig den gældende fil efter forsøget."
        } else {
            "Kan ikke afgøres fra efterkontrollen; behandles som risiko/No-Go."
        }
    );
    let _ = writeln!(
        out,
        "- Forældet session ved Word-gemning: HTTP {:?} (412-krav: {})",
        report.stale_session.as_ref().and_then(|s| s.status),
        report.assessment.stale_create_rejected_412
    );
    let _ = writeln!(out, "- Upload af bytes (mid-session): HTTP {:?}", report.upload.as_ref().and_then(|t| t.status));
    let _ = writeln!(out, "- Eksplicit commit: HTTP {:?}", report.commit.as_ref().and_then(|t| t.status));
    let _ = writeln!(out, "- Vurdering fra værktøjet: **{}** (`{}`)", report.assessment.verdict_da, report.assessment.verdict);
    let _ = writeln!(out, "- `autoUploadAllowed`: {}", report.assessment.auto_upload_allowed);
    let _ = writeln!(out, "- Manuel gennemgang påkrævet: {}", report.assessment.manual_review_required);
    let _ = writeln!(out);

    let _ = writeln!(out, "## Go/No-Go-beslutning");
    let _ = writeln!(out, "**Aktuel beslutning: AFVENTER MANUEL GENNEMGANG – automatisk upload er ikke tilladt.**");
    let _ = writeln!(out);
    let _ = writeln!(out, "Go kan først overvejes, når **alle** disse er dokumenteret:");
    let _ = writeln!(out, "1. Forældet `createUploadSession` efter en Word-gemning afvises med `412`.");
    let _ = writeln!(
        out,
        "2. En Word-gemning mellem session-oprettelse og commit afvises med `412` (eller tilsvarende dokumenteret garanti), og Words version er stadig gældende efter efterkontrollen."
    );
    let _ = writeln!(
        out,
        "3. Den valgte Graph-mekanisme har en dokumenteret garanti mod overskrivning ved samtidig ændring – ikke kun en enkelt vellykket test."
    );
    let _ = writeln!(
        out,
        "4. Versionshistorikken og Word-adfærden er kontrolleret, og OOXML/OMML-, kommentar-, tracked-changes- og Word-roundtrip-testene i `docs/microsoft-365-phase0-upload-protocol.md` er bestået."
    );
    let _ = writeln!(
        out,
        "5. En menneskelig reviewer har underskrevet gate-rapporten, og `AUTO_UPLOAD_ALLOWED` ændres kun i et separat, gennemgået ændringssæt."
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Ved overskrivning, manglende/uklar afvisning, Word-reparation eller tab af Word-ændringer er beslutningen **No-Go**, og automatisk upload forbliver deaktiveret."
    );
    if !report.notes.is_empty() {
        let _ = writeln!(out, "\n## Noter fra kørslen");
        for note in &report.notes {
            let _ = writeln!(out, "- {}", escape_cell(note));
        }
    }
    out
}

/// Write the JSON report and the Markdown protocol into `dir`.
pub fn write_report(dir: &Path, report: &RunReport) -> Result<(PathBuf, PathBuf), String> {
    let stamp = report.started_utc.replace([':', '-'], "");
    let base_name = format!("m365-upload-probe-{}-{stamp}", report.mode.key());
    let json_path = dir.join(format!("{base_name}.json"));
    let md_path = dir.join(format!("{base_name}.md"));
    let json = serde_json::to_string_pretty(report).map_err(|e| format!("kunne ikke skrive JSON-rapporten: {e}"))?;
    std::fs::write(&json_path, json).map_err(|e| format!("kunne ikke skrive {}: {e}", json_path.display()))?;
    std::fs::write(&md_path, markdown_report(report)).map_err(|e| format!("kunne ikke skrive {}: {e}", md_path.display()))?;
    Ok((json_path, md_path))
}
