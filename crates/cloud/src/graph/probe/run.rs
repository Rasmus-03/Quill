//! Interactive run flow for the isolated Phase 0 upload probe.
//!
//! The CLI example `m365_upload_probe` supplies a [`RunUi`] for console input/output and the
//! real HTTP clients. Tests supply a scripted [`RunUi`] and loopback mock clients, so the whole
//! flow can run without a real Microsoft 365 tenant or desktop Word. Automatic upload stays
//! locked: the run flow never changes `AUTO_UPLOAD_ALLOWED`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use wordcraft_doc::props::CharProps;
use wordcraft_docx::sync::sha256_hex;
use zeroize::Zeroizing;

use super::super::probe::{CommitStyle, CreatedSession, HttpTrace, ProbeClient, ProbeMode, VerdictInput, assess, utc_timestamp};
use super::super::util::same_etag;
use super::report::{PROTOCOL_NAME, RunReport, SessionRecord, SnapshotMetadata, TestEnvironment, VersionsRecord, write_report};
use crate::Error as CloudError;
use crate::graph::{DriveItem, GraphClient};

/// Console interaction used by the probe run flow.
pub trait RunUi {
    /// Show one line of progress text.
    fn say(&mut self, text: &str);
    /// Ask for one line. `None` means end of input, which is allowed only when `optional`.
    fn ask_line(&mut self, prompt: &str, optional: bool) -> Result<Option<String>, String>;
    /// Wait for Enter. End of input is an error.
    fn prompt_enter(&mut self, prompt: &str) -> Result<(), String> {
        self.ask_line(prompt, false)?;
        Ok(())
    }
}

/// Which file the probe works on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemSelector {
    /// Graph item id.
    Id(String),
    /// Path inside the drive, for example `Documents/Test.docx`.
    Path(String),
}

/// Settings for one probe run.
#[derive(Clone, Debug)]
pub struct RunConfig {
    /// Upload-session mode.
    pub mode: ProbeMode,
    /// Explicit commit style for deferred mode.
    pub commit_style: Option<CommitStyle>,
    /// Graph drive id.
    pub drive_id: String,
    /// Item id or path inside the drive.
    pub item: ItemSelector,
    /// Optional local DOCX used as the tool's uploaded change.
    pub local_file: Option<String>,
    /// Directory for report and DOCX copies.
    pub out_dir: PathBuf,
    /// Word version, when known.
    pub word_version: Option<String>,
    /// Word AutoSave setting, when known.
    pub autosave: Option<String>,
}

/// Result of one probe run. The report files exist on disk whenever this is returned.
#[derive(Clone, Debug)]
pub struct RunOutput {
    /// Report data written to disk.
    pub report: RunReport,
    /// Path of the JSON report.
    pub json_path: PathBuf,
    /// Path of the Markdown protocol.
    pub md_path: PathBuf,
    /// Set when upload-session creation failed and the run stopped before upload and commit.
    pub aborted: Option<String>,
}

/// Run the full Phase 0 probe flow against `probe` and `graph`.
///
/// `now_utc` supplies the start and finish timestamps and therefore the test markers and report
/// file names. The function writes the report on every path that reaches the upload-session
/// creation step, including an aborted session creation.
pub fn run_probe(
    probe: &ProbeClient,
    graph: &GraphClient,
    config: &RunConfig,
    ui: &mut dyn RunUi,
    now_utc: &dyn Fn() -> String,
) -> Result<RunOutput, String> {
    validate_config(config)?;
    let mode = config.mode;
    let commit_style = config.commit_style;
    let drive_id = config.drive_id.clone();

    let started_utc = now_utc();
    let compact_stamp = started_utc.replace([':', '-'], "");
    let word_marker_1 = format!("WORD-PROBE-SAVE-1-{compact_stamp}");
    let word_marker_2 = format!("WORD-PROBE-SAVE-2-{compact_stamp}");
    let tool_marker = format!("TOOL-PROBE-UPLOAD-{compact_stamp}");

    let out_dir = config.out_dir.clone();
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("kunne ikke oprette output-mappen {}: {e}", out_dir.display()))?;

    let environment = TestEnvironment {
        os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        arch: std::env::consts::ARCH.into(),
        word_version: config.word_version.clone(),
        autosave: config.autosave.clone(),
    };

    ui.say(&format!("Tilstand: {}, commit-stil: {:?}", mode.key(), commit_style));
    ui.say("VIGTIGT: Brug kun en testkopi. Testen kan overskrive filen, hvis Graph ikke afviser. Auto-upload er fortsat låst (AUTO_UPLOAD_ALLOWED = false).");

    let mut notes: Vec<String> = Vec::new();
    let (item_id, path_resolution): (String, Option<HttpTrace>) = match &config.item {
        ItemSelector::Id(item_id) => (item_id.clone(), None),
        ItemSelector::Path(path) => {
            let call = probe.get_item_by_path(&drive_id, path).map_err(cloud_error)?;
            let Some(item) = call.value else {
                return Err(format!("kunne ikke finde stien `{path}`: HTTP {:?} {}", call.trace.status, call.trace.error.as_deref().unwrap_or("")));
            };
            if item.folder.is_some() {
                return Err(format!("stien `{path}` peger på en mappe, ikke en DOCX-fil"));
            }
            (item.id, Some(call.trace))
        }
    };

    let baseline = fetch_snapshot(probe, graph, &drive_id, &item_id, "baseline")?;
    if baseline.item.folder.is_some() {
        return Err("item-id peger på en mappe, ikke en DOCX-fil".into());
    }
    let file_name = baseline.item.name.clone();
    if file_name.trim().is_empty() || !file_name.to_ascii_lowercase().ends_with(".docx") {
        return Err(format!("filen `{file_name}` er ikke en DOCX-fil"));
    }
    let baseline_tag = version_tag(&baseline.item)
        .ok_or_else(|| "Graph returnerede hverken eTag eller cTag for filen; testen kan ikke bruge If-Match".to_string())?
        .to_string();
    let web_url = baseline.item.web_url.clone();
    let parent_reference_path = baseline.item.parent_reference.as_ref().and_then(|parent| parent.path.clone());
    let baseline_meta = metadata_from("baseline_before_word_save", &baseline, None);
    write_bytes(&out_dir, "baseline-before-word.docx", &baseline.bytes)?;

    ui.say("\n--- Trin 1: Åbn i Word og gem en ændring ---");
    ui.say(&format!("Fil: {file_name}"));
    if let Some(url) = &web_url {
        ui.say(&format!("Åbn filen i desktop Word via: {url}"));
    }
    ui.say(&format!("Tilføj et nyt afsnit med præcis denne tekst: {word_marker_1}\nGem i Word (Ctrl+S eller AutoSave), og lad Word være åben."));
    ui.say(&format!("Lokal referencekopi: {}", out_dir.join("baseline-before-word.docx").display()));
    let after_word_save = wait_for_word_save(
        probe,
        graph,
        &drive_id,
        &item_id,
        "after_word_save",
        &baseline,
        &baseline_tag,
        ui,
        "Tryk Enter, når Word har gemt: ",
        "Gem filen i den åbne Word og prøv igen.",
    )?;
    let after_word_tag =
        version_tag(&after_word_save.item).ok_or_else(|| "Graph returnerede intet ETag efter Word-gemningen".to_string())?.to_string();
    let word_marker_1_found = marker_present(&after_word_save.bytes, &word_marker_1);
    if word_marker_1_found == Some(false) {
        notes.push(format!(
            "Markøren `{word_marker_1}` blev ikke fundet i den downloadede DOCX efter første Word-gemning; kontrollér at den rigtige fil blev redigeret og gemt."
        ));
    }
    let after_word_meta = metadata_from("after_word_save", &after_word_save, Some(&word_marker_1));
    write_bytes(&out_dir, "after-word-save.docx", &after_word_save.bytes)?;

    let (tool_bytes, tool_marker_used) = prepare_tool_docx(&baseline.bytes, config.local_file.as_deref(), &tool_marker)?;
    let tool_hash = sha256_hex(&tool_bytes);
    if tool_hash == baseline.hash {
        return Err("testværktøjets ændring er byte-identisk med baseline; vælg en anden --local-file eller udelad den".into());
    }
    if tool_hash == after_word_save.hash {
        return Err("testværktøjets ændring er byte-identisk med Words gemte version; vælg en anden ændring".into());
    }
    if tool_marker_used.is_none() {
        notes.push(
            "Der blev brugt en ekstern --local-file til testværktøjets ændring; markøren for værktøjets ændring kan ikke kontrolleres automatisk."
                .into(),
        );
    }
    write_bytes(&out_dir, "tool-upload.docx", &tool_bytes)?;
    if tool_marker_used.is_some() && marker_present(&tool_bytes, &tool_marker) == Some(false) {
        notes.push("Den genererede test-DOCX indeholder ikke den forventede værktøjsmarkør efter round-trip.".into());
    }
    let mut markers = BTreeMap::new();
    markers.insert("word_save_1".into(), word_marker_1.clone());
    markers.insert("word_save_2".into(), word_marker_2.clone());
    if let Some(marker) = &tool_marker_used {
        markers.insert("tool_upload".into(), marker.clone());
    }

    ui.say("\n--- Trin 2: Forsøg at uploade en anden ændring med forældet ETag ---");
    let mut stale_cancel = None;
    let stale_session = match probe.create_upload_session(&drive_id, &item_id, &baseline_tag, mode) {
        Ok(created) => {
            if created.status().is_some_and(|status| (200..300).contains(&status)) {
                notes.push(format!(
                    "Forældet createUploadSession blev uventet accepteret med HTTP {:?}; sessionen blev annulleret, og intet blev uploadet.",
                    created.status()
                ));
            }
            if created.upload_url().is_some() {
                stale_cancel = Some(cancel_trace(probe, &created));
            }
            Some(SessionRecord::from_created(&created))
        }
        Err(e) => Some(SessionRecord {
            status: None,
            expiration_date_time: None,
            trace: synthetic_trace("stale_create_upload_session", "POST", "(createUploadSession)", &e.to_string()),
        }),
    };
    let versions_before = Some(versions_record(probe, &drive_id, &item_id, "list_versions_before"));

    ui.say("\n--- Trin 3: Opret upload-session og gem i Word mellem session og commit ---");
    let (session_create, upload_url) = match probe.create_upload_session(&drive_id, &item_id, after_word_tag.as_str(), mode) {
        Ok(created) => (SessionRecord::from_created(&created), created.upload_url().map(|url| Zeroizing::new(url.to_string()))),
        Err(e) => {
            notes.push(format!("createUploadSession kunne ikke udføres: {e}"));
            let trace = synthetic_trace("create_upload_session", "POST", "(createUploadSession)", &e.to_string());
            (SessionRecord { status: None, expiration_date_time: None, trace }, None)
        }
    };
    let stale_create_status = stale_session.as_ref().and_then(|session| session.status);
    let mut report = RunReport {
        protocol: PROTOCOL_NAME.into(),
        started_utc,
        finished_utc: None,
        mode,
        commit_style,
        drive_id: drive_id.clone(),
        item_id: item_id.clone(),
        file_name: file_name.clone(),
        web_url,
        parent_reference_path: parent_reference_path.clone(),
        environment,
        markers,
        baseline: baseline_meta,
        after_word_save: after_word_meta,
        word_mid_session: None,
        after_attempt: None,
        path_resolution,
        metadata_traces: vec![baseline.trace.clone(), after_word_save.trace.clone()],
        stale_session,
        stale_cancel,
        session_create,
        upload: None,
        commit: None,
        versions_before,
        versions_after: None,
        word_observation: String::new(),
        notes,
        assessment: assess(
            &VerdictInput {
                stale_create_status,
                mid_session_put_status: None,
                commit_status: None,
                after_matches_word_save: None,
                after_matches_tool_upload: None,
            },
            mode,
        ),
    };
    let Some(upload_url) = upload_url else {
        let rejection = report.session_create.trace.error.clone().unwrap_or_else(|| "intet uploadUrl i svaret".into());
        report.notes.push(format!(
            "Upload-sessionen blev ikke oprettet (HTTP {:?}): {rejection}. Testen stoppede før Word-gemning midt i sessionen, upload og commit.",
            report.session_create.status
        ));
        report.finished_utc = Some(now_utc());
        let (json_path, md_path) = write_report(&out_dir, &report)?;
        announce_result(ui, &report, &json_path, &md_path, true);
        let message = format!(
            "upload-session blev ikke oprettet (HTTP {:?}); rapporten er skrevet til {} og {}",
            report.session_create.status,
            json_path.display(),
            md_path.display()
        );
        return Ok(RunOutput { report, json_path, md_path, aborted: Some(message) });
    };
    if report.session_create.status != Some(200) {
        report.notes.push(format!(
            "createUploadSession svarede HTTP {:?} (forventet 200); fortsætter kun fordi en uploadUrl blev returneret.",
            report.session_create.status
        ));
    }
    ui.say(&format!(
        "Upload-session oprettet med If-Match {} (svar HTTP {:?}, udløber {:?}).",
        after_word_tag, report.session_create.status, report.session_create.expiration_date_time
    ));
    ui.say(&format!(
        "I Word: tilføj et nyt afsnit med præcis denne tekst: {word_marker_2}\nGem i Word NU, mens upload-sessionen er åben. Upload af bytes sker først, når du trykker Enter."
    ));
    let word_mid_session = wait_for_word_save(
        probe,
        graph,
        &drive_id,
        &item_id,
        "word_mid_session",
        &after_word_save,
        &after_word_tag,
        ui,
        "Tryk Enter, når Word har gemt igen: ",
        "Gem i Word og prøv igen (upload-sessionen er stadig åben).",
    )?;
    let word_mid_tag = version_tag(&word_mid_session.item)
        .ok_or_else(|| "Graph returnerede intet ETag efter Word-gemningen midt i sessionen".to_string())?
        .to_string();
    let word_marker_2_found = marker_present(&word_mid_session.bytes, &word_marker_2);
    if word_marker_2_found == Some(false) {
        report.notes.push(format!(
            "Markøren `{word_marker_2}` blev ikke fundet i den downloadede DOCX efter anden Word-gemning; kontrollér Word-adfærden manuelt."
        ));
    }
    let word_mid_meta = metadata_from("word_mid_session", &word_mid_session, Some(&word_marker_2));
    write_bytes(&out_dir, "word-mid-session.docx", &word_mid_session.bytes)?;
    let word_mid_hash = word_mid_session.hash.clone();
    report.word_mid_session = Some(word_mid_meta);
    report.metadata_traces.push(word_mid_session.trace.clone());

    ui.say("\n--- Trin 4: Upload bytes og forsøg commit ---");
    ui.say(&format!("Før upload: ETag {} (Word midt i sessionen) mod sessionens If-Match {}.", word_mid_tag, after_word_tag));
    let upload = match probe.put_upload_bytes(upload_url.as_str(), &tool_bytes) {
        Ok(trace) => trace,
        Err(e) => synthetic_trace("put_final_bytes", "PUT", "<redacted preauthenticated uploadUrl>", &e.to_string()),
    };
    ui.say(&format!("Upload af bytes gav HTTP {:?}.", upload.status));
    let mut commit = None;
    if mode == ProbeMode::Deferred {
        if upload.status == Some(202) {
            let trace = match commit_style {
                Some(CommitStyle::BusinessPost) => match probe.commit_business_post(upload_url.as_str()) {
                    Ok(trace) => trace,
                    Err(e) => synthetic_trace("explicit_commit_business_post", "POST", "<redacted preauthenticated uploadUrl>", &e.to_string()),
                },
                Some(CommitStyle::PersonalParentPut) => {
                    let commit_url = match parent_reference_path.as_deref() {
                        Some(parent) => probe.personal_parent_commit_url(&drive_id, parent),
                        None => Err(CloudError::Config("Graph gav ingen parentReference.path; testen kan ikke aflede en commit-URL".into())),
                    };
                    match commit_url {
                        Ok(url) => match probe.commit_source_url(&url, &file_name, after_word_tag.as_str(), upload_url.as_str()) {
                            Ok(trace) => trace,
                            Err(e) => synthetic_trace("explicit_commit_source_url", "PUT", &url, &e.to_string()),
                        },
                        Err(e) => synthetic_trace("explicit_commit_source_url", "PUT", "(no commit URL)", &e.to_string()),
                    }
                }
                None => synthetic_trace("explicit_commit", "PUT", "(no commit style)", "no commit style selected"),
            };
            ui.say(&format!("Eksplicit commit gav HTTP {:?}.", trace.status));
            commit = Some(trace);
        } else {
            report.notes.push(format!(
                "deferCommit-uploaden svarede HTTP {:?} i stedet for 202 Accepted; eksplicit commit blev ikke forsøgt.",
                upload.status
            ));
        }
    }

    ui.say("\n--- Trin 5: Efterkontrol og versionshistorik ---");
    let after_attempt = match fetch_snapshot(probe, graph, &drive_id, &item_id, "after_attempt") {
        Ok(snapshot) => {
            write_bytes(&out_dir, "after-attempt.docx", &snapshot.bytes)?;
            Some(snapshot)
        }
        Err(e) => {
            report.notes.push(format!("Efterkontrol kunne ikke hente filen: {e}"));
            None
        }
    };
    let after_meta = after_attempt.as_ref().map(|snapshot| metadata_from("after_attempt", snapshot, None));
    let (after_matches_word, after_matches_tool) = match &after_attempt {
        Some(snapshot) => (Some(snapshot.hash == word_mid_hash), Some(snapshot.hash == tool_hash)),
        None => (None, None),
    };
    if let Some(snapshot) = &after_attempt {
        if snapshot.hash != word_mid_hash && snapshot.hash != tool_hash {
            report.notes.push(format!(
                "Filen efter forsøget matcher hverken Words gemte version ({}) eller værktøjets uploadede version ({}) – undersøg manuelt.",
                word_mid_hash, tool_hash
            ));
        }
        if snapshot.hash == tool_hash && tool_hash != word_mid_hash {
            report.notes.push(
                "Værktøjets bytes er nu den gældende fil; Words gemning midt i sessionen er overskrevet (kan måske findes i versionshistorikken)."
                    .into(),
            );
        }
        report.metadata_traces.push(snapshot.trace.clone());
    }
    report.after_attempt = after_meta;
    report.versions_after = Some(versions_record(probe, &drive_id, &item_id, "list_versions_after"));

    report.assessment = assess(
        &VerdictInput {
            stale_create_status,
            mid_session_put_status: upload.status,
            commit_status: commit.as_ref().and_then(|trace| trace.status),
            after_matches_word_save: after_matches_word,
            after_matches_tool_upload: after_matches_tool,
        },
        mode,
    );

    ui.say("\n--- Trin 6: Word-adfærd ---");
    report.word_observation = ui
        .ask_line(
            "Beskriv hvad desktop Word viste efter upload/commit (reload, dialog, konflikt, reparation, intet synligt) og ved næste Word-gemning. Tom linje = ikke registreret: ",
            true,
        )?
        .unwrap_or_default();

    report.finished_utc = Some(now_utc());
    report.upload = Some(upload);
    report.commit = commit;
    let (json_path, md_path) = write_report(&out_dir, &report)?;
    announce_result(ui, &report, &json_path, &md_path, false);
    ui.say("AUTO_UPLOAD_ALLOWED er fortsat false. En eventuel Go-beslutning kræver manuel gennemgang af rapporten, Word-adfærd og OOXML/Word-testene i protokollen.");
    Ok(RunOutput { report, json_path, md_path, aborted: None })
}

fn validate_config(config: &RunConfig) -> Result<(), String> {
    if config.drive_id.trim().is_empty() {
        return Err("drive-id må ikke være tom".into());
    }
    match (config.mode, config.commit_style) {
        (ProbeMode::Simple, Some(_)) => Err("commit-stil bruges kun sammen med deferred-tilstand".into()),
        (ProbeMode::Deferred, None) => Err("deferred-tilstand kræver en commit-stil".into()),
        _ => Ok(()),
    }
}

fn announce_result(ui: &mut dyn RunUi, report: &RunReport, json_path: &Path, md_path: &Path, aborted: bool) {
    if aborted {
        ui.say("\n--- Resultat (afbrudt før upload) ---");
    } else {
        ui.say("\n--- Resultat ---");
    }
    ui.say(&format!("Vurdering: {}", report.assessment.verdict_da));
    ui.say("autoUploadAllowed: false (låst i wordcraft-engine)");
    ui.say(&format!("JSON-rapport: {}", json_path.display()));
    ui.say(&format!("Markdown-protokol: {}", md_path.display()));
}

fn wait_for_word_save(
    probe: &ProbeClient,
    graph: &GraphClient,
    drive_id: &str,
    item_id: &str,
    step: &str,
    previous: &Snapshot,
    previous_tag: &str,
    ui: &mut dyn RunUi,
    prompt: &str,
    retry_hint: &str,
) -> Result<Snapshot, String> {
    loop {
        ui.prompt_enter(prompt)?;
        let candidate = match fetch_snapshot(probe, graph, drive_id, item_id, step) {
            Ok(snapshot) => snapshot,
            Err(e) => {
                ui.say(&format!("Kunne ikke hente filen efter Word-gemningen: {e}. {retry_hint}"));
                continue;
            }
        };
        let candidate_tag = version_tag(&candidate.item).map(str::to_string);
        if candidate.hash != previous.hash && candidate_tag.is_some() && !same_tag(Some(previous_tag), candidate_tag.as_deref()) {
            return Ok(candidate);
        }
        ui.say(&format!(
            "Ingen ny Word-gemning registreret (ETag {:?}, bytes ændret: {}). {retry_hint}",
            candidate_tag,
            candidate.hash != previous.hash
        ));
    }
}

struct Snapshot {
    item: DriveItem,
    bytes: Vec<u8>,
    hash: String,
    trace: HttpTrace,
}

fn same_tag(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(left), Some(right)) => same_etag(left, right),
        (None, None) => true,
        _ => false,
    }
}

fn version_tag(item: &DriveItem) -> Option<&str> {
    item.etag().or(item.c_tag.as_deref())
}

fn cloud_error(error: CloudError) -> String {
    error.to_string()
}

fn fetch_snapshot(probe: &ProbeClient, graph: &GraphClient, drive_id: &str, item_id: &str, step: &str) -> Result<Snapshot, String> {
    let mut last_note = String::new();
    for _ in 0..2 {
        let meta_call = probe.get_item(drive_id, item_id).map_err(cloud_error)?;
        let Some(meta) = meta_call.value.clone() else {
            return Err(format!(
                "GET metadata fejlede for {step}: HTTP {:?} {}",
                meta_call.trace.status,
                meta_call.trace.error.as_deref().unwrap_or("")
            ));
        };
        let downloaded = graph.download_item(drive_id, item_id).map_err(cloud_error)?;
        let matches_meta =
            downloaded.item.id == meta.id && same_tag(meta.etag(), downloaded.item.etag()) && downloaded.bytes.len() as u64 == meta.size;
        if matches_meta {
            let hash = sha256_hex(&downloaded.bytes);
            let mut trace = meta_call.trace;
            trace.step = step.into();
            return Ok(Snapshot { item: downloaded.item, bytes: downloaded.bytes, hash, trace });
        }
        last_note = format!(
            "metadata og download var ikke samme version for {step} (metadata ETag {:?}, download ETag {:?}, metadata størrelse {}, download størrelse {})",
            meta.etag(),
            downloaded.item.etag(),
            meta.size,
            downloaded.bytes.len()
        );
    }
    Err(format!("kunne ikke hente en konsistent version for {step}: {last_note}"))
}

fn marker_present(bytes: &[u8], marker: &str) -> Option<bool> {
    match wordcraft_docx::read(bytes) {
        Ok(doc) => Some(doc.body.iter().any(|block| match &**block {
            wordcraft_doc::Block::Para(p) => p.text.contains(marker),
            wordcraft_doc::Block::Table(table) => table.rows.iter().any(|row| {
                row.cells.iter().any(|cell| {
                    cell.blocks.iter().any(|block| match &**block {
                        wordcraft_doc::Block::Para(p) => p.text.contains(marker),
                        wordcraft_doc::Block::Table(_) => false,
                    })
                })
            }),
        })),
        Err(_) => None,
    }
}

fn metadata_from(step: &str, snapshot: &Snapshot, marker: Option<&str>) -> SnapshotMetadata {
    SnapshotMetadata {
        step: step.into(),
        at: snapshot.trace.at.clone(),
        http_status: snapshot.trace.status,
        etag: snapshot.item.etag().map(str::to_string),
        ctag: snapshot.item.c_tag.clone(),
        last_modified_date_time: snapshot.item.last_modified_date_time.clone(),
        size: snapshot.bytes.len() as u64,
        sha256: snapshot.hash.clone(),
        marker_found: marker.and_then(|m| marker_present(&snapshot.bytes, m)),
    }
}

fn prepare_tool_docx(baseline_bytes: &[u8], local_file: Option<&str>, marker: &str) -> Result<(Vec<u8>, Option<String>), String> {
    if let Some(path) = local_file {
        let bytes = std::fs::read(path).map_err(|e| format!("kunne ikke læse --local-file {path}: {e}"))?;
        wordcraft_docx::read(&bytes).map_err(|e| format!("--local-file er ikke en gyldig DOCX: {e}"))?;
        return Ok((bytes, None));
    }
    let mut doc =
        wordcraft_docx::read(baseline_bytes).map_err(|e| format!("Quill kunne ikke læse baseline-DOCX til generering af testændring: {e}"))?;
    doc.body.push(wordcraft_doc::para_block(wordcraft_doc::Paragraph::with_text(marker, CharProps::default())));
    let bytes = wordcraft_docx::write(&doc).map_err(|e| format!("kunne ikke skrive testændringen som DOCX: {e}"))?;
    Ok((bytes, Some(marker.to_string())))
}

fn synthetic_trace(step: &str, method: &str, url: &str, error: &str) -> HttpTrace {
    HttpTrace {
        at: utc_timestamp(),
        step: step.into(),
        method: method.into(),
        url: url.into(),
        request_headers: Vec::new(),
        request_body: None,
        status: None,
        response_etag: None,
        response_version_id: None,
        response_headers: Vec::new(),
        response_body: String::new(),
        error: Some(error.to_string()),
    }
}

fn versions_record(probe: &ProbeClient, drive_id: &str, item_id: &str, step: &str) -> VersionsRecord {
    match probe.list_versions(drive_id, item_id) {
        Ok(call) => VersionsRecord { trace: HttpTrace { step: step.into(), ..call.trace }, versions: call.value.unwrap_or_default() },
        Err(e) => VersionsRecord { trace: synthetic_trace(step, "GET", "(versions)", &e.to_string()), versions: Vec::new() },
    }
}

fn cancel_trace(probe: &ProbeClient, created: &CreatedSession) -> HttpTrace {
    match created.upload_url() {
        Some(url) => match probe.cancel_session(url) {
            Ok(trace) => trace,
            Err(e) => synthetic_trace("cancel_upload_session", "DELETE", "<redacted preauthenticated uploadUrl>", &e.to_string()),
        },
        None => synthetic_trace("cancel_upload_session", "DELETE", "<no upload URL>", "no upload URL to cancel"),
    }
}

fn write_bytes(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let path = dir.join(name);
    std::fs::write(&path, bytes).map_err(|e| format!("kunne ikke skrive {}: {e}", path.display()))?;
    Ok(path)
}
