//! Isolated Phase 0 Microsoft Graph upload probe.
//!
//! Run with the opt-in feature so neither the app nor normal tests compile this tool:
//!
//! ```text
//! cargo run -p wordcraft-cloud --features phase0-probe --example m365_upload_probe -- --help
//! ```
//!
//! The tool performs an interactive test against a disposable DOCX in a real Microsoft 365
//! tenant while desktop Word is open. It never enables automatic upload: `AUTO_UPLOAD_ALLOWED`
//! stays `false` in `wordcraft-engine`, and the tool's report always says
//! `"autoUploadAllowed": false`. The run flow and report rendering live in
//! `wordcraft_cloud::graph::probe::{run, report}` so mock tests can exercise them.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use wordcraft_cloud::Error as CloudError;
use wordcraft_cloud::graph::probe::run::{ItemSelector, RunConfig, RunUi, run_probe};
use wordcraft_cloud::graph::probe::{CommitStyle, PROBE_SCOPE, ProbeClient, ProbeMode, scope_grants_file_write, utc_timestamp};
use wordcraft_cloud::graph::{DeviceCodePoll, GraphClient, MicrosoftTokenStore, OAuthClient, OAuthConfig};
use zeroize::Zeroizing;

const DEFAULT_STATE_DIR: &str = "quill-m365-upload-probe";
const DEFAULT_OUT_DIR: &str = "m365-probe-output";

const HELP: &str = "\
Quill – isoleret Fase 0 Microsoft Graph upload-probe

Brug (kræver featuren phase0-probe; auto-upload forbliver låst):
  cargo run -p wordcraft-cloud --features phase0-probe --example m365_upload_probe -- login \\
      --client-id <ENTRA_CLIENT_ID> --tenant <TENANT_OR_common> [--authority URL] [--state-dir DIR]

  cargo run -p wordcraft-cloud --features phase0-probe --example m365_upload_probe -- run \\
      --drive-id me --path \"Documents/Test.docx\" --mode deferred \\
      --commit-style personal-parent-put --out m365-probe-output \\
      --client-id <ENTRA_CLIENT_ID> --tenant <TENANT_OR_common> \\
      [--word-version \"...\"] [--autosave on|off] [--local-file endret.docx]

Kommandoer:
  login    Device code-login med scope \"Files.ReadWrite offline_access\" i et separat state-dir.
  run      Interaktiv Word-test: baseline, Word-gemning, forældet session, ny session, Word-gemning
           mellem session og commit, upload/commit, efterkontrol, versionshistorik og rapport.
  help     Vis denne tekst.

Run-tilstande:
  deferred  Upload-session med deferCommit: true og eksplicit commit.
  simple    Almindelig upload-session med If-Match ved oprettelsen; sidste byte-range auto-committer.

Commit-stile (kun deferred):
  personal-parent-put  Dokumenteret OneDrive Personal-form: PUT til forældrestien med
                       @microsoft.graph.sourceUrl og If-Match (standard).
  business-post        Dokumenteret OneDrive for Business/SharePoint-form: zero-length POST til
                       uploadUrl uden If-Match (Microsoft dokumenterer ingen betinget header).

Sikkerhed:
  * Brug kun en kopi/testfil i en testtenant. Testen kan overskrive filen, hvis Graph ikke afviser.
  * Upload-URL og tokens skrives aldrig i rapporten; state-dir holdes adskilt fra Quills egne tokens.
  * Værktøjet anbefaler aldrig Go automatisk. AUTO_UPLOAD_ALLOWED er fortsat false.
";

struct ConsoleUi;

impl RunUi for ConsoleUi {
    fn say(&mut self, text: &str) {
        println!("{text}");
    }

    fn ask_line(&mut self, prompt: &str, optional: bool) -> Result<Option<String>, String> {
        print!("{prompt}");
        io::stdout().flush().map_err(|e| format!("kunne ikke skrive til stdout: {e}"))?;
        let mut line = String::new();
        let read = io::stdin().read_line(&mut line).map_err(|e| format!("kunne ikke læse stdin: {e}"))?;
        if read == 0 {
            if optional {
                return Ok(None);
            }
            return Err("stdin sluttede, før testen kunne fortsætte".into());
        }
        Ok(Some(line.trim().to_string()))
    }
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("login") => cmd_login(&args[1..]),
        Some("run") => cmd_run(&args[1..]),
        Some("help" | "-h" | "--help") | None => {
            print!("{HELP}");
            Ok(())
        }
        Some(other) => Err(format!("ukendt kommando `{other}`\n\n{HELP}")),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fejl: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn parse_options(args: &[String], value_options: &[&str], flag_options: &[&str]) -> Result<(BTreeMap<String, String>, BTreeSet<String>), String> {
    let mut values = BTreeMap::new();
    let mut flags = BTreeSet::new();
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        if flag_options.contains(&arg.as_str()) {
            if !flags.insert(arg.clone()) {
                return Err(format!("optionen {arg} er givet mere end én gang"));
            }
            i += 1;
        } else if value_options.contains(&arg.as_str()) {
            if values.contains_key(arg) {
                return Err(format!("optionen {arg} er givet mere end én gang"));
            }
            let Some(value) = args.get(i + 1) else {
                return Err(format!("optionen {arg} mangler en værdi"));
            };
            if value.starts_with("--") {
                return Err(format!("optionen {arg} mangler en værdi"));
            }
            values.insert(arg.clone(), value.clone());
            i += 2;
        } else {
            return Err(format!("ukendt argument `{arg}` (brug `help` for hjælp)"));
        }
    }
    Ok((values, flags))
}

fn state_dir(values: &BTreeMap<String, String>) -> PathBuf {
    match values.get("--state-dir") {
        Some(path) => PathBuf::from(path),
        None => std::env::temp_dir().join(DEFAULT_STATE_DIR),
    }
}

fn authority_config(values: &BTreeMap<String, String>, required: bool) -> Result<Option<OAuthConfig>, String> {
    let client_id = values.get("--client-id").cloned();
    let tenant = values.get("--tenant").cloned();
    match (client_id, tenant) {
        (Some(client_id), Some(tenant)) => {
            let mut config = OAuthConfig::new(&client_id, &tenant).map_err(cloud_error)?;
            config = config.with_scope(PROBE_SCOPE).map_err(cloud_error)?;
            if let Some(authority) = values.get("--authority") {
                config = config.with_authority(authority).map_err(cloud_error)?;
            }
            Ok(Some(config))
        }
        (None, None) if !required => Ok(None),
        _ => Err("både --client-id og --tenant skal angives for login/fornyelse".into()),
    }
}

fn cloud_error(error: CloudError) -> String {
    error.to_string()
}

fn cmd_login(args: &[String]) -> Result<(), String> {
    let (values, flags) = parse_options(args, &["--client-id", "--tenant", "--authority", "--state-dir"], &["--help"])?;
    if flags.contains("--help") {
        print!("{HELP}");
        return Ok(());
    }
    let config = authority_config(&values, true)?.ok_or_else(|| "mangler OAuth-konfiguration".to_string())?;
    let directory = state_dir(&values);
    let store = MicrosoftTokenStore::new(&directory);
    let client = OAuthClient::new(config).map_err(cloud_error)?;
    let code = client.start_device_code().map_err(cloud_error)?;
    println!("{}", code.message);
    println!("Åbn {} og indtast koden {}. Koden udløber om {} sekunder.", code.verification_uri, code.user_code, code.expires_in);
    println!("Tokenfil (privat): {}", store.path().display());
    let started = Instant::now();
    let mut interval = code.interval.max(1);
    loop {
        if started.elapsed() >= Duration::from_secs(code.expires_in) {
            return Err("device-koden udløb, før login blev fuldført; start login igen".into());
        }
        std::thread::sleep(Duration::from_secs(interval.min(60)));
        match client.poll_device_code(&code).map_err(cloud_error)? {
            DeviceCodePoll::Pending { interval: next } => {
                interval = next.clamp(1, 60);
            }
            DeviceCodePoll::Authorized(tokens) => {
                store.save(&tokens).map_err(cloud_error)?;
                let scope = if tokens.scope.trim().is_empty() { "(ikke oplyst)" } else { tokens.scope.trim() };
                println!("Logget ind. Scope: {scope}");
                if !scope_grants_file_write(&tokens.scope) {
                    eprintln!(
                        "advarsel: det tildelte scope indeholder hverken Files.ReadWrite eller Files.ReadWrite.All; upload vil sandsynligvis få 403/401"
                    );
                }
                return Ok(());
            }
            DeviceCodePoll::Declined => return Err("login blev afvist i Microsoft".into()),
            DeviceCodePoll::Expired => return Err("device-koden udløb; start login igen".into()),
        }
    }
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn load_access_token(values: &BTreeMap<String, String>, directory: &Path) -> Result<(Zeroizing<String>, PathBuf), String> {
    let store = MicrosoftTokenStore::new(directory);
    let tokens = store.load().map_err(cloud_error)?.ok_or_else(|| format!("ingen gemte tokens i {}; kør `login` først", store.path().display()))?;
    if !tokens.scope.trim().is_empty() && !scope_grants_file_write(&tokens.scope) {
        return Err("de gemte tokens har hverken Files.ReadWrite eller Files.ReadWrite.All; kør `login` igen med probe-scopet".into());
    }
    let tokens = if tokens.needs_refresh(now_unix(), 60) {
        if tokens.refresh_token.trim().is_empty() {
            return Err("access-token er udløbet, og der findes ingen refresh-token; kør `login` igen".into());
        }
        let config = authority_config(values, true)?.ok_or_else(|| "access-token skal fornyes; angiv --client-id og --tenant".to_string())?;
        let client = OAuthClient::new(config).map_err(cloud_error)?;
        let fresh = client.refresh(&tokens.refresh_token).map_err(cloud_error)?;
        store.save(&fresh).map_err(cloud_error)?;
        fresh
    } else {
        tokens
    };
    if tokens.access_token.trim().is_empty() {
        return Err("den gemte access-token er tom; kør `login` igen".into());
    }
    Ok((Zeroizing::new(tokens.access_token.clone()), store.path().to_path_buf()))
}

fn cmd_run(args: &[String]) -> Result<(), String> {
    let (values, flags) = parse_options(
        args,
        &[
            "--client-id",
            "--tenant",
            "--authority",
            "--state-dir",
            "--drive-id",
            "--item-id",
            "--path",
            "--local-file",
            "--mode",
            "--commit-style",
            "--out",
            "--word-version",
            "--autosave",
        ],
        &["--help"],
    )?;
    if flags.contains("--help") {
        print!("{HELP}");
        return Ok(());
    }
    let mode = match values.get("--mode").map(String::as_str) {
        Some("deferred") => ProbeMode::Deferred,
        Some("simple") => ProbeMode::Simple,
        Some(other) => return Err(format!("--mode skal være `deferred` eller `simple`, ikke `{other}`")),
        None => return Err("--mode er påkrævet (`deferred` eller `simple`)".into()),
    };
    let commit_style = match mode {
        ProbeMode::Deferred => match values.get("--commit-style").map(String::as_str) {
            Some("personal-parent-put") | None => Some(CommitStyle::PersonalParentPut),
            Some("business-post") => Some(CommitStyle::BusinessPost),
            Some(other) => {
                return Err(format!("--commit-style skal være `personal-parent-put` eller `business-post`, ikke `{other}`"));
            }
        },
        ProbeMode::Simple => {
            if values.contains_key("--commit-style") {
                return Err("--commit-style bruges kun sammen med --mode deferred".into());
            }
            None
        }
    };
    let item_id_opt = values.get("--item-id").cloned();
    let path_opt = values.get("--path").cloned();
    if item_id_opt.is_some() == path_opt.is_some() {
        return Err("angiv præcis én af --item-id og --path".into());
    }
    let drive_id = values.get("--drive-id").cloned().unwrap_or_else(|| "me".into());
    if drive_id.trim().is_empty() {
        return Err("--drive-id må ikke være tom".into());
    }

    let directory = state_dir(&values);
    let (access_token, token_path) = load_access_token(&values, &directory)?;
    let probe = ProbeClient::new(access_token.as_str()).map_err(cloud_error)?;
    let graph = GraphClient::new(access_token.as_str()).map_err(cloud_error)?;

    let mut ui = ConsoleUi;
    let word_version = match values.get("--word-version").cloned() {
        Some(value) => Some(value).filter(|v| !v.trim().is_empty()),
        None => ui.ask_line("Word-version (Hjælp > Om; tom hvis ukendt): ", true)?.filter(|v| !v.is_empty()),
    };
    let autosave = match values.get("--autosave").cloned() {
        Some(value) => Some(value).filter(|v| !v.trim().is_empty()),
        None => ui.ask_line("AutoSave i Word (on/off; tom hvis ukendt): ", true)?.filter(|v| !v.is_empty()),
    };
    let item = if let Some(item_id) = item_id_opt { ItemSelector::Id(item_id) } else { ItemSelector::Path(path_opt.unwrap_or_default()) };
    let config = RunConfig {
        mode,
        commit_style,
        drive_id,
        item,
        local_file: values.get("--local-file").cloned(),
        out_dir: PathBuf::from(values.get("--out").cloned().unwrap_or_else(|| DEFAULT_OUT_DIR.into())),
        word_version,
        autosave,
    };
    println!("Logger ind med token fra {}", token_path.display());
    let clock = || utc_timestamp();
    let output = run_probe(&probe, &graph, &config, &mut ui, &clock)?;
    if let Some(message) = output.aborted {
        return Err(message);
    }
    Ok(())
}
