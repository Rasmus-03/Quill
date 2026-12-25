//! Equation tab backend: isolate variables and convert units on the
//! selected text, using Maxima (the same CAS engine WordMat drives).
//!
//! Original implementation (MIT). No third-party add-in code is used or
//! derived from: only Maxima's own documented batch interface, run through
//! the session-owned [`crate::maxima::MaximaService`], plus the
//! user's own optional runtime packages under ~/.local/share/mathcraft.

use serde_json::{Value, json};

use crate::math::ast::{Expr, RelationOp};
use crate::math::codegen::{MaximaCommand, render_definition, to_maxima, to_maxima_raw};
use crate::math::error::MathError;
pub(crate) use crate::math::notation::dots;
#[cfg(test)]
pub(crate) use crate::math::notation::dots_ctx;
#[cfg(test)]
pub(crate) use crate::math::notation::split_idents;
use crate::math::pipeline::{parse_checked, parse_definition, parse_raw_checked, parse_school_checked};
pub(crate) use crate::math::pipeline::{split_top, split_top_decimal};
use crate::math::validate::check_history_text;
#[cfg(test)]
pub(crate) use crate::math::validate::check_maxima_safe_with;
use crate::math::validate::validate_ast;
#[cfg(test)]
pub(crate) use crate::math::validate::{check_definition, check_maxima_safe};
pub(crate) use crate::math::validate::{check_var_name, definition_name};
use crate::maxima::{MaximaError, SignQuestions};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaximaInstallation {
    pub executable: Option<String>,
    pub version: Option<String>,
    pub detail: String,
}

impl MaximaInstallation {
    pub fn available(&self) -> bool {
        self.executable.is_some()
    }
}

pub fn maxima_installation() -> MaximaInstallation {
    #[cfg(target_arch = "wasm32")]
    {
        return MaximaInstallation { executable: None, version: None, detail: "Maxima is unavailable in the web app".to_string() };
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(executable) = maxima_path() else {
            return MaximaInstallation { executable: None, version: None, detail: "Maxima was not found on PATH".to_string() };
        };
        match std::process::Command::new(&executable).arg("--version").output() {
            Ok(output) if output.status.success() => {
                let text = String::from_utf8_lossy(&output.stdout);
                let version = maxima_version(&text).or_else(|| maxima_version(&String::from_utf8_lossy(&output.stderr)));
                let detail = version.as_ref().map_or_else(|| "Maxima is installed".to_string(), |v| format!("Maxima {v} is installed"));
                MaximaInstallation { executable: Some(executable), version, detail }
            }
            Ok(output) => MaximaInstallation {
                executable: Some(executable),
                version: None,
                detail: format!("Maxima was found but did not report its version (exit {})", output.status.code().unwrap_or(-1)),
            },
            Err(error) => MaximaInstallation {
                executable: Some(executable),
                version: None,
                detail: format!("Maxima was found but could not be started: {error}"),
            },
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn maxima_path() -> Option<String> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).find_map(|dir| {
        ["maxima", "maxima.exe"].iter().map(|name| dir.join(name)).find(|path| path.is_file()).map(|path| path.to_string_lossy().into_owned())
    })
}

fn maxima_version(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let lower = line.to_ascii_lowercase();
        let start = lower.find("maxima")?;
        let rest = &line[start + "maxima".len()..];
        let start = rest.find(|c: char| c.is_ascii_digit())?;
        let version: String = rest[start..].chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+')).collect();
        (!version.is_empty()).then_some(version)
    })
}

use super::equation::{equation_at_caret, math_del_anchor, nodes_of, with_eq};
use super::{delete_selection, sel_result};
use crate::doc::Pos;
use crate::doc::math::{MNode, parse_linear};
use crate::doc::para::{InlineObject, OBJ};
use crate::doc::props::{CharProps, Rgb};
use crate::{CmdError, CmdResult, CommandSpec, Selection, Session};

/// True when Maxima is available for desktop calculations.
pub fn maxima_available() -> bool {
    maxima_installation().available()
}

/// Optional SolveReal package path from the environment (no filesystem
/// access: engine commands must not touch fs directly). Set e.g.
/// `MATHCRAFT_SOLVEREAL=$HOME/.local/share/mathcraft/packages/solvereal.mac`.
/// When set, `math.isoler` loads it for real-domain solving, else plain solve().
fn solvereal_path() -> Option<String> {
    let raw = std::env::var("MATHCRAFT_SOLVEREAL").ok()?;
    if raw.trim().is_empty() {
        return None;
    }
    // The path is interpolated into `load("…")` (see base_prelude). A quote
    // or a newline would end/escape the Maxima string and could turn a local
    // configuration value into arbitrary Maxima. Backslashes are path
    // separators on Windows; Maxima accepts forward slashes there too.
    let path = raw.trim().replace('\\', "/");
    if path.len() > 4096 || path.chars().any(|c| c == '"' || c.is_control()) {
        log::warn!("ignoring MATHCRAFT_SOLVEREAL: the path contains a quote or control character");
        return None;
    }
    Some(path)
}

/// Status of the optional SolveReal package (phase 4): configured through
/// `MATHCRAFT_SOLVEREAL`, found on disk, and whether the prelude loads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SolveRealInstallation {
    pub configured: bool,
    pub found: bool,
    /// True when `MATHCRAFT_SOLVEREAL` is set, so math batches load the package.
    pub active: bool,
    pub path: Option<String>,
    pub detail: String,
}

pub fn solvereal_installation() -> SolveRealInstallation {
    #[cfg(target_arch = "wasm32")]
    {
        return SolveRealInstallation {
            configured: false,
            found: false,
            active: false,
            path: None,
            detail: "SolveReal is unavailable in the web app".to_string(),
        };
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let checked = |path: String, active: bool| {
            let found = std::path::Path::new(&path).is_file();
            let detail = if found && active {
                format!("SolveReal found at {path} and loaded by MATHCRAFT_SOLVEREAL")
            } else if found {
                format!("SolveReal found at {path} but not activated; set MATHCRAFT_SOLVEREAL={path}")
            } else if active {
                format!("MATHCRAFT_SOLVEREAL is set to {path}, but the file was not found")
            } else {
                "SolveReal was not found".to_string()
            };
            SolveRealInstallation { configured: active, found, active, path: Some(path), detail }
        };
        if let Some(path) = solvereal_path() {
            return checked(path, true);
        }
        // A standard Linux location: report it as found but not active rather
        // than silently changing what math commands load.
        if let Some(home) = std::env::var_os("HOME") {
            let candidate = std::path::PathBuf::from(home).join(".local/share/mathcraft/packages/solvereal.mac");
            if candidate.is_file() {
                return checked(candidate.to_string_lossy().into_owned(), false);
            }
        }
        SolveRealInstallation {
            configured: false,
            found: false,
            active: false,
            path: None,
            detail: "SolveReal was not found; set MATHCRAFT_SOLVEREAL=/path/to/solvereal.mac".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathRuntimeStatus {
    pub maxima: MaximaInstallation,
    pub solvereal: SolveRealInstallation,
}

/// Fresh status for the WordMat status strip and `math.status`.
pub fn math_runtime_status() -> MathRuntimeStatus {
    MathRuntimeStatus { maxima: maxima_installation(), solvereal: solvereal_installation() }
}

/// Convert a failed unit conversion: Maxima rejecting the units is a unit
/// error for the UI, while service failures keep their Maxima kind.
fn unit_error(error: MaximaError) -> MathError {
    if error.kind() == crate::maxima::MaximaErrorKind::Evaluation {
        MathError::Unit(format!("Could not convert units: {}", error.message()))
    } else {
        MathError::Maxima(error.with_context("Could not convert units"))
    }
}

/// Turn the last failed branch of a multi-command calculation into a
/// structured error, preserving the Maxima kind under the command context.
fn last_maxima_error(last_err: Option<MaximaError>, context: &str) -> CmdError {
    match last_err {
        Some(error) => MathError::Maxima(error.with_context(context)).into(),
        None => MathError::internal(context).into(),
    }
}

/// Run one Maxima batch through the session's persistent service.
pub(crate) fn batch(s: &Session, prelude: &[String], defs: &[String], cmd: &str) -> Result<String, MaximaError> {
    s.maxima.batch(prelude, defs, cmd)
}

pub(crate) fn base_prelude() -> Vec<String> {
    let mut pre = vec!["display2d:false".to_string(), "ratprint:false".to_string()];
    if let Some(p) = solvereal_path() {
        pre.push(format!("load(\"{p}\")"));
        // SolveReal sets keepfloat:true when it loads; exact school answers
        // (`0,5` → `1/2`, `7/4`) must stay exact like they do without it.
        pre.push("keepfloat:false".to_string());
    }
    pre
}

fn unit_prelude() -> Vec<String> {
    vec![
        "display2d:false".to_string(),
        "ratprint:false".to_string(),
        "load(ezunits)".to_string(),
        "declare_unit_conversion (h = hour, min = minute)".to_string(),
    ]
}

/// Plain prelude without SolveReal: its real-domain shadowing breaks
/// ode2, so differential equations run clean.
fn plain_prelude() -> Vec<String> {
    vec!["display2d:false".to_string(), "ratprint:false".to_string()]
}

/// Prelude for statistics (descriptive package: mean, median, std...).
fn stats_prelude() -> Vec<String> {
    vec!["display2d:false".to_string(), "ratprint:false".to_string(), "load(descriptive)".to_string()]
}

/// Integral floats print as `8`; other decimals untouched.
fn trim_float_zeros(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if (c.is_ascii_digit() || c == '.') && (i == 0 || !b[i - 1].is_ascii_alphabetic()) {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
                j += 1;
            }
            let tok = &s[i..j];
            let next_ok = j >= b.len() || !(b[j].is_ascii_digit() || b[j] == b'.');
            if next_ok
                && tok.contains('.')
                && tok.chars().all(|c| c.is_ascii_digit() || c == '.')
                && let Some(int) = tok.strip_suffix(".0")
            {
                out.push_str(int);
                i = j;
                continue;
            }
            out.push_str(tok);
            i = j;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn replace_selection(s: &mut Session, text: &str) -> CmdResult {
    delete_selection(s)?;
    s.run("text.insert", &json!({"text": text, "raw": true}))?;
    sel_result(s)
}

/// Session definitions (Definér) plus MATHCRAFT_DEFS env seed
/// (`;`-separated Maxima statements), prepended to every batch.
///
/// Definitions are validated again here, because `math_defs` is persisted in
/// preferences and `MATHCRAFT_DEFS` comes from the environment: a stale or
/// hand-edited value must not become raw Maxima in every later calculation.
/// Invalid entries are skipped with a log line rather than executed.
/// Validated definitions for one command: rendered Maxima statements plus
/// the base function names protected from identifier splitting.
pub(crate) struct ValidatedDefinitions {
    pub(crate) defs: Vec<String>,
    pub(crate) names: Vec<String>,
}

pub(crate) fn validated_defs(s: &Session) -> ValidatedDefinitions {
    let seed = std::env::var("MATHCRAFT_DEFS").unwrap_or_default();
    let mut pending: Vec<(usize, String)> = seed
        .split(';')
        .chain(s.math_defs.iter().map(String::as_str))
        .enumerate()
        .filter_map(|(i, d)| {
            let d = d.trim().trim_end_matches(';').trim();
            (!d.is_empty()).then(|| (i, d.to_string()))
        })
        .collect();
    let mut names: Vec<String> = Vec::new();
    let mut accepted: Vec<(usize, String)> = Vec::new();
    // Retry in rounds: a definition may call a function declared later in
    // the same list. Only names from definitions that fully validated are
    // ever added to `names`, so a skipped hostile definition cannot bless
    // its own (or a built-in) name for another definition.
    while !pending.is_empty() {
        let mut next = Vec::new();
        let mut progressed = false;
        for (i, d) in pending {
            match parse_definition(&d, &names) {
                Ok(def) => {
                    let name = def.name.clone();
                    let rendered = render_definition(&def);
                    if !names.iter().any(|n| n == &name) {
                        names.push(name);
                    }
                    accepted.push((i, rendered));
                    progressed = true;
                }
                Err(e) => next.push((i, d, e)),
            }
        }
        if !progressed {
            for (_, _, e) in next {
                log::warn!("ignoring unsafe math definition: {e}");
            }
            break;
        }
        pending = next.into_iter().map(|(i, d, _)| (i, d)).collect();
    }
    accepted.sort_by_key(|(i, _)| *i);
    let defs: Vec<String> = accepted.into_iter().map(|(_, d)| d).collect();
    let names = defs.iter().filter_map(|d| definition_name(d)).collect();
    ValidatedDefinitions { defs, names }
}

#[cfg(test)]
pub(crate) fn defs(s: &Session) -> Vec<String> {
    validated_defs(s).defs
}

/// WordMat-style variable choice: explicit {"var"} wins; else the single
/// detected variable (like their variable dialog usually resolves); else
/// the UI is asked to show the variable picker.
pub(crate) enum VarPick {
    One(String),
    Many(Vec<String>),
}

pub(crate) fn pick_var(s: &Session, v: &Value, expr: &Expr) -> Result<VarPick, CmdError> {
    if let Some(var) = v.get("var").and_then(Value::as_str) {
        let var = var.trim();
        if !var.is_empty() {
            return Ok(VarPick::One(check_var_name(var)?));
        }
    }
    // Nothing unvalidated is inspected. Callers normally validate first; on
    // failure fall through to the default so the caller's own validation can
    // report the proper user-facing error. Free variables come straight from
    // the AST, so no Maxima round trip is needed just to open the picker.
    let ValidatedDefinitions { defs: d, names: defined } = validated_defs(s);
    if validate_ast(expr, &defined).is_err() {
        return Ok(VarPick::One("x".to_string()));
    }
    let constants = defined_constants(&d);
    let vars: Vec<String> =
        expr.free_variables().into_iter().filter(|v| check_var_name(v).is_ok()).filter(|v| !constants.contains(&v.as_str())).collect();
    if let [one] = vars.as_slice() {
        return Ok(VarPick::One(one.clone()));
    }
    if vars.len() > 1 {
        return Ok(VarPick::Many(vars));
    }
    Ok(VarPick::One("x".to_string()))
}

/// Ask the UI variable picker (no-op headless), then stop this turn.
pub(crate) fn ask_var(s: &mut Session, command: &str, vars: Vec<String>) -> CmdResult {
    s.ui_requests.push(json!({"open": "mathVarPicker", "command": command, "vars": vars}));
    s.status = "Pick a variable in the dialog…".to_string();
    sel_result(s)
}
/// Input the WordMat way: selected text, else the equation object at the
/// caret (works inside an equation with no selection, like `beregn` reads
/// Selection.OMaths). Returns the text plus an optional object range that
/// the result should replace.
/// Where a math result goes: document selection/range, or an
/// in-equation selection (replaced in place, still editing).
pub(crate) enum Target {
    Doc(Option<(Pos, Pos)>),
    Math,
}

/// In-equation highlight text (Shift+arrows inside an equation),
/// same-argument ranges only.
fn math_anchor_text(s: &Session) -> Option<String> {
    let m = s.math.as_ref()?;
    let anchor = m.anchor.as_ref()?;
    let nodes = nodes_of(s, &m.at)?;
    let span = wordcraft_doc::math_edit::selection_span(&nodes, anchor, &m.pos)?;
    wordcraft_doc::math_edit::span_text(&nodes, &span)
}

/// Strip a previous green answer (+ its " = ") from the end of the
/// equation at `at`, so re-running recomputes instead of stacking answers.
/// Returns true when something was removed.
fn strip_answer_in_eq(s: &mut Session, at: &crate::doc::Pos) -> bool {
    let mut stripped = false;
    let _ = with_eq(s, at, |math, _| {
        while math.nodes.last().is_some_and(is_green_node) {
            math.nodes.pop();
            stripped = true;
        }
        if stripped
            && let Some(MNode::Run(r)) = math.nodes.last()
            && r.text.trim() == "="
            && r.color.is_none()
        {
            math.nodes.pop();
        }
    });
    stripped
}

pub(crate) fn math_input(s: &mut Session) -> Result<(String, Target), CmdError> {
    // In-equation highlight beats everything: it names the exact part.
    if let Some(t) = math_anchor_text(s)
        && !t.trim().is_empty()
    {
        return Ok((t, Target::Math));
    }
    let sel = s.selected_text();
    if !sel.trim().is_empty() {
        // A selection holding exactly one equation object (and nothing
        // else) operates on the equation, so it survives as OMML.
        if let Some((at, end)) = sole_equation(s) {
            strip_answer_in_eq(s, &at);
            let para = s.doc.para_at(&at).ok_or_else(|| MathError::input("Place the cursor in an equation or select text first"))?;
            let text = para.object_at(at.off).map(|o| o.plain_text().to_string()).unwrap_or_default();
            if !text.trim().is_empty() {
                return Ok((strip_trailing_eq(&text), Target::Doc(Some((at, end)))));
            }
        }
        if let Some(stripped) = strip_green_suffix(s)
            && !stripped.trim().is_empty()
        {
            return Ok((strip_trailing_eq(&stripped), Target::Doc(None)));
        }
        // New text typed after a stale green answer: keep only the new
        // text so the answer neither stacks nor glues onto the input.
        if let Some(stripped) = strip_green_prefix(s)
            && !stripped.trim().is_empty()
        {
            return Ok((strip_trailing_eq(stripped.trim()), Target::Doc(None)));
        }
        if let Some(before) = strip_trailing_object(s) {
            return Ok((strip_trailing_eq(&before), Target::Doc(None)));
        }
        return Ok((strip_trailing_eq(&sel), Target::Doc(None)));
    }
    if s.math.is_some() {
        s.run("equation.exit", &json!({"before": true}))?;
    }
    let at = equation_at_caret(s).ok_or_else(|| MathError::input("Place the cursor in an equation or select text first"))?;
    // Update semantics: drop a previous green answer (plus its " = ")
    // so re-running recomputes instead of stacking answers.
    strip_answer_in_eq(s, &at);
    let para = s.doc.para_at(&at).ok_or_else(|| MathError::input("Place the cursor in an equation or select text first"))?;
    match para.object_at(at.off) {
        Some(InlineObject::Equation { .. }) => {
            let text = para.object_at(at.off).map(|o| o.plain_text().to_string()).unwrap_or_default();
            if text.trim().is_empty() {
                return Err(MathError::input("The equation is empty").into());
            }
            let end = Pos { off: at.off + OBJ.len_utf8(), ..at.clone() };
            Ok((strip_trailing_eq(&text), Target::Doc(Some((at, end)))))
        }
        _ => Err(MathError::input("Place the cursor in an equation or select text first").into()),
    }
}

/// If the selection covers exactly one inline object (an equation) and
/// nothing else but whitespace, return its range. Byte offsets throughout.
fn sole_equation(s: &Session) -> Option<(Pos, Pos)> {
    let (a, b) = s.sel.ordered();
    if a == b || a.path != b.path {
        return None;
    }
    let para = s.doc.para_at(&a)?;
    let mut objs = Vec::new();
    for (i, c) in para.text.char_indices() {
        if i >= b.off {
            break;
        }
        if c == OBJ && i >= a.off {
            objs.push(i);
        }
    }
    if objs.len() != 1 {
        return None;
    }
    // Everything else selected must be whitespace.
    let o = objs[0];
    let before = para.text.get(a.off..o).unwrap_or("");
    let after_end = o + OBJ.len_utf8();
    let after = para.text.get(after_end..b.off).unwrap_or("");
    if !before.trim().is_empty() || !after.trim().is_empty() {
        return None;
    }
    if !matches!(para.object_at(o), Some(InlineObject::Equation { .. })) {
        return None;
    }
    let end = Pos { off: after_end, ..a.clone() };
    Some((Pos { off: o, ..a.clone() }, end))
}

/// If the selection ends with an equation object (a previous answer),
/// return the text before it so it recomputes instead of stacking.
/// The full selection (object included) is still what gets replaced.
fn strip_trailing_object(s: &Session) -> Option<String> {
    let (a, b) = s.sel.ordered();
    if a == b || a.path != b.path {
        return None;
    }
    let para = s.doc.para_at(&a)?;
    let o = OBJ.len_utf8();
    if b.off < o {
        return None;
    }
    let start = b.off - o;
    if start < a.off || para.text.get(start..b.off) != Some("\u{FFFC}") {
        return None;
    }
    if !matches!(para.object_at(start), Some(InlineObject::Equation { .. })) {
        return None;
    }
    let before = para.text.get(a.off..start).unwrap_or("").trim_end();
    let before = before.strip_suffix('=').unwrap_or(before).trim_end();
    if before.is_empty() {
        return None;
    }
    Some(before.to_string())
}

/// WordMat parity: a trailing lone `=` means "compute this" (`2+2 =`).
fn strip_trailing_eq(input: &str) -> String {
    let t = input.trim_end().to_string();
    match t.strip_suffix('=') {
        Some(rest) if !rest.ends_with('=') && !rest.ends_with('<') && !rest.ends_with('>') && !rest.ends_with('!') => rest.trim_end().to_string(),
        _ => t,
    }
}

/// If the selection contains a green answer span FOLLOWED BY new
/// non-green text (the user typed after a previous answer without
/// selecting it fully), return only the trailing new text: the stale
/// `{expr} = {ans}` prefix is dropped so answers never stack or glue.
fn strip_green_prefix(s: &Session) -> Option<String> {
    use crate::doc::props::TextColor;
    let (a, b) = s.sel.ordered();
    if a == b || a.path != b.path {
        return None;
    }
    let para = s.doc.para_at(&a)?;
    let text = &para.text;
    // Byte spans of runs partitioning the paragraph text.
    let mut spans: Vec<(usize, usize, bool)> = Vec::new();
    let mut off = 0usize;
    for r in para.runs.iter() {
        let end = off + r.len;
        spans.push((off, end, r.props.color == Some(TextColor::Rgb(ANSWER_GREEN))));
        off = end;
    }
    // First green span that starts inside the selection but not at its start.
    for (start, end, green) in spans.iter().map(|(s, e, g)| (*s, *e, *g)) {
        if !green || end <= a.off || start >= b.off {
            continue;
        }
        if start <= a.off {
            break;
        }
        let cut = end.min(b.off);
        return Some(text.get(cut..b.off)?.to_string());
    }
    None
}

/// If the selection ends with our green appended answer, return the input
/// without it (update semantics: the caller replaces the whole selection,
/// so the old answer is overwritten, never stacked).
fn strip_green_suffix(s: &Session) -> Option<String> {
    use crate::doc::props::TextColor;
    let (a, b) = s.sel.ordered();
    if a == b || a.path != b.path {
        return None;
    }
    let para = s.doc.para_at(&a)?;
    let text = &para.text;
    // Byte spans of runs partitioning the paragraph text.
    let mut spans: Vec<(usize, usize, bool)> = Vec::new();
    let mut off = 0usize;
    for r in para.runs.iter() {
        let end = off + r.len;
        spans.push((off, end, r.props.color == Some(TextColor::Rgb(ANSWER_GREEN))));
        off = end;
    }
    // Trailing green span overlapped by the selection.
    let mut green = 0usize;
    for (start, end, g) in spans.iter().rev().map(|(s, e, g)| (*s, *e, *g)) {
        if end <= a.off || start >= b.off {
            continue;
        }
        if g && start >= a.off {
            green += end.min(b.off) - start.max(a.off);
        } else {
            break;
        }
    }
    if green == 0 || green >= b.off - a.off {
        return None;
    }
    let cut = b.off - green;
    Some(text.get(a.off..cut)?.to_string())
}

/// Replace the selection, or the equation range from `math_input`.
/// The original is kept: `{input} = {result}`, WordMat-style.
/// WordMat green for computed answers, also inside equations.
const ANSWER_GREEN: Rgb = Rgb(0, 176, 80);
const ANSWER_GREEN_STR: &str = "00B050";

/// True when every run inside this node carries our answer green.
fn is_green_node(n: &MNode) -> bool {
    match n {
        MNode::Run(r) => r.color == Some(ANSWER_GREEN) && !r.text.is_empty(),
        MNode::Frac { num, den, .. } => !num.is_empty() && !den.is_empty() && num.iter().all(is_green_node) && den.iter().all(is_green_node),
        MNode::Script { base, sub, sup, .. } => [base, sub, sup].iter().all(|a| a.is_empty() || a.iter().all(is_green_node)),
        MNode::Rad { deg, e, .. } => [deg, e].iter().all(|a| a.is_empty() || a.iter().all(is_green_node)),
        MNode::Nary { sub, sup, e, .. } => [sub, sup, e].iter().all(|a| a.is_empty() || a.iter().all(is_green_node)),
        MNode::Delim { elems, .. } => !elems.is_empty() && elems.iter().all(|a| a.iter().all(is_green_node)),
        MNode::Func { name, e } => [name, e].iter().all(|a| a.is_empty() || a.iter().all(is_green_node)),
        MNode::Lim { e, lim, .. } => [e, lim].iter().all(|a| a.is_empty() || a.iter().all(is_green_node)),
        MNode::Acc { e, .. }
        | MNode::Bar { e, .. }
        | MNode::BorderBox { e, .. }
        | MNode::Boxed { e, .. }
        | MNode::GroupChr { e, .. }
        | MNode::Phant { e, .. } => !e.is_empty() && e.iter().all(is_green_node),
        MNode::EqArr { rows, .. } => !rows.is_empty() && rows.iter().all(|a| a.iter().all(is_green_node)),
        MNode::Matrix { rows, .. } => !rows.is_empty() && rows.iter().all(|r| r.iter().all(|a| a.iter().all(is_green_node))),
    }
}

/// WordMat-style multiplication dot. Applied to computed answers
/// (never to LaTeX code, where `*` must stay literal). Also removes the
/// redundant `1⋅` factor that `float(...)` adds, and the parentheses around
/// an atom after a lone minus (`-(sqrt(a))` → `-sqrt(a)`); sums, products
/// and powers keep theirs.
fn answer_dots(result: &str) -> String {
    if result.starts_with("$$") {
        return result.to_string();
    }
    let dotted = result.replace('*', "\u{22c5}");
    unwrap_negated_atoms(&drop_one_factors(&dotted))
}

/// Drop the pointless `1⋅` factor from a computed answer: `1⋅x^2` → `x^2`,
/// `-1⋅b⋅x` → `-b⋅x`. A `1⋅` glued to a name, digit, decimal point or `^`
/// belongs to a larger token (`a1⋅x`, `x^1⋅y`) and stays.
fn drop_one_factors(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find("1\u{22c5}") {
        let before = &rest[..pos];
        out.push_str(before);
        let keep = before.chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '^');
        if keep {
            out.push_str("1\u{22c5}");
        }
        rest = &rest[pos + "1\u{22c5}".len()..];
    }
    out.push_str(rest);
    out
}

/// `-(sqrt(a))` → `-sqrt(a)`: a lone atom (a name, a number or a function
/// call) needs no parentheses after a minus. Sums, products and powers keep
/// theirs: `-(a+b)`, `-(a⋅b)` and `-(a^2)` stay as they are. Nested forms
/// unwrap too: `-(sqrt(-(a)))` → `-sqrt(-a)`.
fn unwrap_negated_atoms(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find("-(") {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos + 2..];
        let mut depth = 1usize;
        let mut close = None;
        for (i, ch) in tail.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = close else {
            out.push_str(&rest[pos..]);
            return out;
        };
        let inner = unwrap_negated_atoms(&tail[..end]);
        if is_lone_atom(&inner) {
            out.push('-');
            out.push_str(&inner);
        } else {
            out.push_str("-(");
            out.push_str(&inner);
            out.push(')');
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

/// True for one name, number or function call with no top-level operator
/// and no top-level space: `x`, `2`, `sqrt(a)`, `sqrt(x+1)`.
fn is_lone_atom(inner: &str) -> bool {
    if inner.is_empty() || inner.starts_with(' ') || inner.ends_with(' ') {
        return false;
    }
    let mut depth = 0usize;
    for ch in inner.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => {
                if matches!(ch, '+' | '-' | '*' | '/' | '^' | '\u{22c5}' | '=' | '<' | '>' | ',' | ' ' | '\t') {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

/// Display pipeline for computed answers (school notation, Danish):
/// bigfloat (`1.9b0` → `1.9`), `%union` intervals (`… eller …`),
/// Maxima `log(...)` → `ln(...)`, `%pi`/`%e`/`%i` constants, empty real
/// solutions, `⋅` for `*`.
fn normalized_math_result(result: &str) -> crate::math::result::MathResult {
    if result.starts_with("$$") {
        return crate::math::result::MathResult::Latex { source: result.to_string() };
    }
    // Compute a structured result (P4) from the cleaned Maxima output. The
    // model centralises Danish decimal commas, solution lists, unions,
    // matrices and exact/decimal metadata. Non-solver sign questions come
    // back as an Assumption variant with a clean display.
    let mut s = result.trim().to_string();
    s = unbigfloat(&s);
    s = replace_log_with_ln(&s);
    s = expand_small_exponents(&s);
    // ezunits puts a unit marker between value and unit: `25/18 ` m/s`.
    s = s.replace(" ` ", " ");
    // Trim before `%pi`/`%e` become Unicode: trim_float_zeros walks bytes.
    s = trim_float_zeros(&s);
    s = unpercent_consts(&s);
    let dotted = answer_dots(&s);
    crate::math::result::MathResult::parse_normalized(&dotted)
}

fn pretty_answer(result: &str) -> String {
    normalized_math_result(result).display_da()
}

/// Maxima prints the natural logarithm as `log(...)`; school notation is
/// `ln(...)`. Only the whole function name is renamed (`catalog(` and
/// `log_gamma(` stay as they are).
fn replace_log_with_ln(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let left_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || matches!(bytes[i - 1], b'_' | b'%' | b'\\'));
        if left_ok && s[i..].starts_with("log(") {
            out.push_str("ln(");
            i += 4;
            continue;
        }
        let ch = s[i..].chars().next().unwrap_or_default();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Maxima bigfloat (`1.895494b0`, `2.5b+3`) → plain/e-notation.
pub(crate) fn unbigfloat(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'b' && i > 0 && (b[i - 1].is_ascii_digit() || b[i - 1] == b'.') && i + 1 < b.len() {
            let mut start = i;
            while start > 0 && (b[start - 1].is_ascii_digit() || b[start - 1] == b'.') {
                start -= 1;
            }
            let boundary = start == 0 || !(b[start - 1].is_ascii_alphanumeric() || matches!(b[start - 1], b'_' | b'%'));
            let mut j = i + 1;
            if b[j] == b'+' || b[j] == b'-' {
                j += 1;
            }
            let k = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if boundary && j > k {
                // Exponent zero (b0, b+0, b-00): drop the suffix.
                if s[k..j].trim_start_matches(['+', '-']).trim_start_matches('0').is_empty() {
                    i = j;
                    continue;
                }
                out.push('e');
                out.push_str(&s[i + 1..j]);
                i = j;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap_or_default();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// `7.390851e-1` → `0.7390851`: small negative exponents become plain
/// decimals for school display (`1.0e-9` keeps the exponent form).
fn expand_small_exponents(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if (bytes[i] == b'e' || bytes[i] == b'E') && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            let mut start = i;
            while start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.') {
                start -= 1;
            }
            let boundary = start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_' || bytes[start - 1] == b'.');
            let mantissa = &s[start..i];
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if boundary
                && mantissa.bytes().any(|b| b.is_ascii_digit())
                && j > i + 2
                && let Ok(exp) = s[i + 2..j].parse::<usize>()
                && exp <= 6
            {
                let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
                let int_len = mantissa.split('.').next().map_or(0, str::len) as isize;
                let shifted = int_len - exp as isize;
                let mut plain = String::new();
                if shifted > 0 {
                    let at = shifted as usize;
                    if at < digits.len() {
                        plain.push_str(&digits[..at]);
                        plain.push('.');
                        plain.push_str(&digits[at..]);
                    } else {
                        plain.push_str(&digits);
                    }
                } else {
                    plain.push_str("0.");
                    for _ in 0..(-shifted) {
                        plain.push('0');
                    }
                    plain.push_str(&digits);
                }
                while plain.ends_with('0') && plain.contains('.') {
                    plain.pop();
                }
                if plain.ends_with('.') {
                    plain.pop();
                }
                // The mantissa was already copied to `out`; replace it.
                out.truncate(out.len() - mantissa.len());
                out.push_str(&plain);
                i = j;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap_or_default();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// `%pi` → `π`, `%e` → `e`, `%i` → `i`, `%c` → `C` (whole tokens only).
fn unpercent_consts(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while !rest.is_empty() {
        let pos = s.len() - rest.len();
        let left_ok = pos == 0 || !s[..pos].chars().next_back().is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '%' | '\\'));
        let hit = if !left_ok {
            None
        } else if rest.starts_with("%pi") {
            Some(("%pi", "π"))
        } else if rest.starts_with("%e") {
            Some(("%e", "e"))
        } else if rest.starts_with("%i") {
            Some(("%i", "i"))
        } else if rest.starts_with("%c") {
            Some(("%c", "C"))
        } else {
            None
        };
        if let Some((tok, rep)) = hit {
            let after = &rest[tok.len()..];
            let boundary = after.is_empty() || !after.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_');
            if boundary {
                out.push_str(rep);
                rest = after;
                continue;
            }
        }
        let mut chars = rest.chars();
        out.push(chars.next().unwrap_or_default());
        rest = chars.as_str();
    }
    out
}

/// Paint every run in these nodes green (recursive, keeps structure).
fn paint_green(nodes: &mut [MNode]) {
    for n in nodes.iter_mut() {
        match n {
            MNode::Run(r) => r.color = Some(ANSWER_GREEN),
            MNode::Frac { num, den, .. } => {
                paint_green(num);
                paint_green(den);
            }
            MNode::Script { base, sub, sup, .. } => {
                paint_green(base);
                paint_green(sub);
                paint_green(sup);
            }
            MNode::Rad { deg, e, .. } => {
                paint_green(deg);
                paint_green(e);
            }
            MNode::Nary { sub, sup, e, .. } => {
                paint_green(sub);
                paint_green(sup);
                paint_green(e);
            }
            MNode::Delim { elems, .. } => {
                for a in elems.iter_mut() {
                    paint_green(a);
                }
            }
            MNode::Func { name, e } => {
                paint_green(name);
                paint_green(e);
            }
            MNode::Lim { e, lim, .. } => {
                paint_green(e);
                paint_green(lim);
            }
            MNode::Acc { e, .. } | MNode::Bar { e, .. } | MNode::BorderBox { e, .. } | MNode::Boxed { e, .. } | MNode::GroupChr { e, .. } => {
                paint_green(e)
            }
            MNode::EqArr { rows, .. } => {
                for r in rows.iter_mut() {
                    paint_green(r);
                }
            }
            MNode::Matrix { rows, .. } => {
                for r in rows.iter_mut() {
                    for c in r.iter_mut() {
                        paint_green(c);
                    }
                }
            }
            MNode::Phant { e, .. } => paint_green(e),
        }
    }
}

pub(crate) fn apply_result(s: &mut Session, target: Target, input: &str, result: &str) -> CmdResult {
    match target {
        Target::Math => {
            // Replace the highlighted part inside the equation, still
            // editing; the green result lands where the highlight was.
            if !math_del_anchor(s) {
                return Err(MathError::input("Lost the selection; select again").into());
            }
            let m = s.math.clone().ok_or_else(|| MathError::input("Left the equation"))?;
            let show = pretty_answer(result);
            let mut ans = parse_linear(&show);
            paint_green(&mut ans);
            let add = wordcraft_doc::math_edit::units(&ans);
            let base = m.pos.clone();
            with_eq(s, &m.at, |math, _| {
                if let Some(arg) = wordcraft_doc::math_edit::arg_at_mut(&mut math.nodes, &base.path) {
                    wordcraft_doc::math_edit::splice_at(arg, base.off, ans);
                }
            })?;
            if let Some(mm) = s.math.as_mut() {
                mm.pos = wordcraft_doc::math_edit::MathPos::new(base.path.clone(), base.off + add);
            }
            s.math_last = Some(show.clone());
            push_math_history(s, &show);
            s.pending = Some(CharProps::default());
            sel_result(s)
        }
        Target::Doc(range) => {
            if let Some((a, _b)) = range {
                // Equation object: append "= result" inside it, painted green,
                // WordMat-style. The original equation stays untouched.
                let show = pretty_answer(result);
                let mut ans = parse_linear(&show);
                paint_green(&mut ans);
                with_eq(s, &a, |math, _| {
                    use crate::doc::math::MRun;
                    math.nodes.push(MNode::Run(MRun::new(" = ")));
                    math.nodes.extend(ans);
                })?;
                s.sel = Selection::caret(Pos { off: a.off + OBJ.len_utf8(), ..a.clone() });
                // Fresh typing after our answer starts default, not green.
                s.pending = Some(CharProps::default());
                s.math_last = Some(show.clone());
                push_math_history(s, &show);
                return sel_result(s);
            }
            let show = pretty_answer(result);
            replace_selection(s, &format!("{input} = {show}"))?;
            // Remember the answer (Forrige resultat), then paint and park caret.
            s.math_last = Some(show.clone());
            push_math_history(s, &show);
            // Paint " = result" WordMat green, then park the caret at the end.
            // (A failed paint never fails the command: the text is already in.)
            let end = s.sel.focus.clone();
            let start = Pos { off: end.off.saturating_sub(" = ".len() + show.len()), ..end.clone() };
            s.sel = Selection { anchor: start, focus: end.clone() };
            let _ = s.run("format.set", &json!({"props": {"color": ANSWER_GREEN_STR}}));
            s.sel = Selection::caret(end);
            // Fresh typing after our answer starts default, not green.
            s.pending = Some(CharProps::default());
            sel_result(s)
        }
    }
}
/// True when the expression is an inequality (`<`, `>`, `#`),
/// not an equation — WordMat solves those separately.
/// Split "2,5 km/h" into ("2.5 km/h", "m/s")-style (qty, target); Danish decimal comma accepted.
fn split_qty(input: &str) -> Result<(String, String), MathError> {
    let t = input.trim().replace(',', ".");
    let b = t.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let mut digits = false;
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.' || b[i] == b' ') {
        digits |= b[i].is_ascii_digit();
        i += 1;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        if j < b.len() && b[j].is_ascii_digit() {
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            i = j;
            digits = true;
        }
    }
    if !digits {
        return Err(MathError::unit("no number found; select e.g. \"5 km/h to m/s\""));
    }
    let num: String = t[..i].chars().filter(|c| *c != ' ').collect();
    let rest = t[i..].trim();
    // "5 km/h to m/s", "5 km/h → m/s", "5 km/h > m/s"
    for sep in [" to ", " \u{2192} ", " > "] {
        if let Some(k) = rest.find(sep) {
            let unit = rest[..k].trim();
            let target = rest[k + sep.len()..].trim();
            if !unit.is_empty() && !target.is_empty() {
                return Ok((format!("{num} {unit}"), target.to_string()));
            }
        }
    }
    Err(MathError::unit("no unit found; select e.g. \"5 km/h to m/s\""))
}

/// Convert units: `5 km/h to m/s` → `25/18 ` m/s`.
fn enhed(s: &mut Session, v: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let expr = input.trim();
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let (qty, unit_to) = split_qty(expr)?;
    let (n, u) = match qty.split_once(' ') {
        Some((n, u)) => (n, u),
        None => return Err(MathError::unit("no unit found").into()),
    };
    let number = parse_checked(n, &allowed)?;
    let unit = parse_checked(u, &allowed)?;
    let target_unit = parse_checked(&unit_to, &allowed)?;
    let float = v.get("float").and_then(Value::as_bool).unwrap_or(false);
    let cmd = MaximaCommand::unit_convert(number, unit, target_unit, float);
    match batch(s, &unit_prelude(), &d, &cmd.to_maxima()) {
        Ok(r) => apply_result(s, target, input.trim(), &r),
        Err(e) => Err(unit_error(e).into()),
    }
}

fn unary(s: &mut Session, maxima_fn: &str, what: &str) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_checked(input.trim(), &allowed)?;
    let cmd = MaximaCommand::call(maxima_fn, vec![expr]);
    match batch(s, &base_prelude(), &d, &cmd.to_maxima()) {
        Ok(r) => apply_result(s, target, input.trim(), &r),
        Err(e) => Err(MathError::Maxima(e.with_context(format!("Could not {what}"))).into()),
    }
}

/// WordMat-style simplify: run several methods, keep the shortest answer.
fn simplify_best(s: &mut Session, _: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_checked(input.trim(), &allowed)?;
    let pre = base_prelude();
    let mut best: Option<String> = None;
    let mut last_err: Option<MaximaError> = None;
    for f in ["ratsimp", "trigsimp", "radcan", "factor"] {
        let cmd = MaximaCommand::call(f, vec![expr.clone()]);
        match batch(s, &pre, &d, &cmd.to_maxima()) {
            Ok(r) => {
                if best.as_ref().is_none_or(|b: &String| r.len() < b.len()) {
                    best = Some(r);
                }
            }
            Err(e) => last_err = Some(e),
        }
    }
    match best {
        Some(r) => apply_result(s, target, input.trim(), &r),
        None => Err(match last_err {
            Some(error) => MathError::Maxima(error.with_context("Could not simplify")).into(),
            None => MathError::solve("Could not simplify").into(),
        }),
    }
}

/// Parse `order`/`n` for higher derivatives: a whole number 1..=10.
fn order_param(v: &Value) -> Result<usize, CmdError> {
    let raw = ["order", "n"].into_iter().find_map(|key| v.get(key).filter(|raw| !raw.is_null()));
    let Some(raw) = raw else { return Ok(1) };
    let order = match raw {
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(f64::NAN);
            if !f.is_finite() || f.fract() != 0.0 {
                return Err(CmdError::Params("The derivative order must be a whole number between 1 and 10".to_string()));
            }
            f as i64
        }
        Value::String(text) => {
            let text = text.trim();
            if text.is_empty() {
                return Ok(1);
            }
            text.parse::<i64>()
                .map_err(|_| CmdError::Params("The derivative order must be a whole number between 1 and 10".to_string()))?
        }
        _ => return Err(CmdError::Params("The derivative order must be a whole number between 1 and 10".to_string())),
    };
    if !(1..=10).contains(&order) {
        return Err(CmdError::Params("The derivative order must be a whole number between 1 and 10".to_string()));
    }
    Ok(order as usize)
}

fn diff_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let order = order_param(v)?;
    let (input, target) = math_input(s)?;
    let var = check_var_name(v.get("var").and_then(Value::as_str).unwrap_or("x"))?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_checked(input.trim(), &allowed)?;
    let args = if order == 1 { vec![expr, Expr::symbol(var)] } else { vec![expr, Expr::symbol(var), Expr::number(order.to_string())] };
    let cmd = MaximaCommand::call("diff", args);
    match batch(s, &base_prelude(), &d, &cmd.to_maxima()) {
        Ok(r) => apply_result(s, target, input.trim(), &r),
        Err(e) => Err(MathError::Maxima(e.with_context("Could not differentiere")).into()),
    }
}

fn nonempty_text_param(v: &Value, keys: &[&str]) -> Result<Option<String>, CmdError> {
    for key in keys {
        let Some(raw) = v.get(*key).filter(|raw| !raw.is_null()) else { continue };
        let text = match raw {
            Value::String(t) => t.trim().to_string(),
            Value::Number(n) => n.to_string(),
            _ => return Err(CmdError::Params(format!("`{key}` must be a number or expression"))),
        };
        if !text.is_empty() {
            return Ok(Some(text));
        }
    }
    Ok(None)
}

fn parse_bound(raw: &str, allowed: &[String], what: &str) -> Result<Expr, CmdError> {
    parse_school_checked(raw, allowed).map_err(|e| CmdError::Math(MathError::input(format!("{what}: {e}"))))
}

fn integrate_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let from = nonempty_text_param(v, &["from", "a"])?;
    let to = nonempty_text_param(v, &["to", "b"])?;
    let bounds = match (from, to) {
        (None, None) => None,
        (Some(lo), Some(hi)) => Some((lo, hi)),
        _ => return Err(MathError::input("Give both from and to for a definite integral").into()),
    };
    let (input, target) = math_input(s)?;
    let var = check_var_name(v.get("var").and_then(Value::as_str).unwrap_or("x"))?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_checked(input.trim(), &allowed)?;
    let args = match bounds {
        Some((lo_raw, hi_raw)) => {
            let lo = parse_bound(&lo_raw, &allowed, "Lower limit")?;
            let hi = parse_bound(&hi_raw, &allowed, "Upper limit")?;
            vec![expr, Expr::symbol(var), lo, hi]
        }
        None => vec![expr, Expr::symbol(var)],
    };
    let cmd = MaximaCommand::call("integrate", args);
    match batch(s, &base_prelude(), &d, &cmd.to_maxima()) {
        Ok(r) => apply_result(s, target, input.trim(), &r),
        Err(e) => Err(MathError::Maxima(e.with_context("Could not integrere")).into()),
    }
}

/// Open the generic math form (statistics/mathcraft UI contract).
fn open_math_form(s: &mut Session, command: &str, title: &str, fields: Vec<Value>) -> CmdResult {
    s.ui_requests.push(json!({"open": "mathForm", "command": command, "title": title, "fields": fields}));
    sel_result(s)
}

/// Dedicated definite-integral button/form: inserts a formatted line with the
/// exact/decimal result instead of overwriting the user's selected expression.
fn definite_integral_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let submitted = ["function", "expr", "var", "from", "to"].iter().any(|k| v.get(*k).is_some());
    let function = nonempty_text_param(v, &["function", "expr"])?;
    let Some(function) = function else {
        if submitted {
            return Err(CmdError::Params("Angiv en funktion f(x)".to_string()));
        }
        let selected = s.selected_text();
        let selected = selected.trim();
        let default_function = if selected.is_empty() { "x^2" } else { selected };
        let default_var = v.get("var").and_then(Value::as_str).filter(|x| !x.trim().is_empty()).unwrap_or("x");
        return open_math_form(
            s,
            "math.bestemtintegral",
            "Bestemt integral",
            vec![
                json!({"key": "function", "label": "Funktion f(x)", "default": default_function, "multiline": false}),
                json!({"key": "var", "label": "Variabel", "default": default_var, "multiline": false}),
                json!({"key": "from", "label": "Fra (a)", "default": "0", "multiline": false}),
                json!({"key": "to", "label": "Til (b)", "default": "1", "multiline": false}),
            ],
        );
    };
    let var = check_var_name(v.get("var").and_then(Value::as_str).unwrap_or("x"))?;
    let from = nonempty_text_param(v, &["from", "a"])?.ok_or_else(|| CmdError::Params("Angiv den nedre grænse (from)".to_string()))?;
    let to = nonempty_text_param(v, &["to", "b"])?.ok_or_else(|| CmdError::Params("Angiv den øvre grænse (to)".to_string()))?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_school_checked(&function, &allowed)?;
    let lo = parse_bound(&from, &allowed, "Lower limit")?;
    let hi = parse_bound(&to, &allowed, "Upper limit")?;
    let cmd = MaximaCommand::call("integrate", vec![expr, Expr::symbol(var.clone()), lo, hi]);
    let raw = batch(s, &base_prelude(), &d, &cmd.to_maxima())
        .map_err(|e| MathError::Maxima(e.with_context("Could not calculate the definite integral")))?;
    let result = normalized_math_result(&raw);
    let display = result.display_da();
    let line = format!(
        "∫_{{{}}}^{{{}}} {} d{var} = {display}",
        crate::math::result::danish_decimals(&from),
        crate::math::result::danish_decimals(&to),
        crate::math::result::danish_decimals(&function)
    );
    super::statistics::insert_lines(s, std::slice::from_ref(&line))?;
    s.status = "Definite integral inserted".to_string();
    Ok(json!({"integral": display, "line": line, "result": result.to_json()}))
}

/// Dedicated higher-order derivative button/form.
fn higher_diff_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let submitted = ["function", "expr", "var", "order", "n"].iter().any(|k| v.get(*k).is_some());
    let function = nonempty_text_param(v, &["function", "expr"])?;
    let Some(function) = function else {
        if submitted {
            return Err(CmdError::Params("Angiv en funktion f(x)".to_string()));
        }
        let selected = s.selected_text();
        let selected = selected.trim();
        let default_function = if selected.is_empty() { "x^3" } else { selected };
        let default_var = v.get("var").and_then(Value::as_str).filter(|x| !x.trim().is_empty()).unwrap_or("x");
        return open_math_form(
            s,
            "math.diffn",
            "Højereordens differentialkvotient",
            vec![
                json!({"key": "function", "label": "Funktion f(x)", "default": default_function, "multiline": false}),
                json!({"key": "var", "label": "Variabel", "default": default_var, "multiline": false}),
                json!({"key": "order", "label": "Orden (1–10)", "default": "2", "multiline": false}),
            ],
        );
    };
    let var = check_var_name(v.get("var").and_then(Value::as_str).unwrap_or("x"))?;
    let order = ["order", "n"]
        .iter()
        .find_map(|key| v.get(*key).filter(|raw| !raw.is_null() && !raw.as_str().is_some_and(|t| t.trim().is_empty())))
        .map(|raw| order_param(&json!({"order": raw})))
        .transpose()?
        .unwrap_or(2);
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_school_checked(&function, &allowed)?;
    let cmd = MaximaCommand::call("diff", vec![expr, Expr::symbol(var.clone()), Expr::number(order.to_string())]);
    let raw = batch(s, &base_prelude(), &d, &cmd.to_maxima())
        .map_err(|e| MathError::Maxima(e.with_context("Could not calculate the derivative")))?;
    let result = normalized_math_result(&raw);
    let display = result.display_da();
    let function_label = crate::math::result::danish_decimals(&function);
    let line = format!("d^{order}/d{var}^{order} ({function_label}) = {display}");
    super::statistics::insert_lines(s, std::slice::from_ref(&line))?;
    s.status = "Higher derivative inserted".to_string();
    Ok(json!({"derivative": display, "order": order, "line": line, "result": result.to_json()}))
}

/// Maxima / SolveReal status inserted into the document and returned as JSON.
fn status_cmd(s: &mut Session, _: &Value) -> CmdResult {
    let status = math_runtime_status();
    let maxima = &status.maxima;
    let sr = &status.solvereal;
    let maxima_line = if maxima.available() {
        match &maxima.version {
            Some(v) => format!("Maxima: fundet (version {v})"),
            None => "Maxima: fundet (ukendt version)".to_string(),
        }
    } else {
        format!("Maxima: ikke fundet ({})", maxima.detail)
    };
    let sr_line = if sr.found && sr.active {
        "SolveReal: fundet og aktiveret".to_string()
    } else if sr.found {
        "SolveReal: fundet, men ikke aktiveret (sæt MATHCRAFT_SOLVEREAL)".to_string()
    } else if sr.active {
        "SolveReal: konfigureret, men filen blev ikke fundet".to_string()
    } else {
        "SolveReal: ikke fundet".to_string()
    };
    let mut lines = vec![maxima_line.clone(), format!("Maxima-sti: {}", maxima.executable.as_deref().unwrap_or("–")), sr_line.clone()];
    if let Some(path) = &sr.path {
        lines.push(format!("SolveReal-sti: {path}"));
    }
    super::statistics::insert_lines(s, &lines)?;
    let summary = format!(
        "Maxima: {} · SolveReal: {}",
        if maxima.available() { "fundet" } else { "ikke fundet" },
        if sr.found && sr.active { "fundet og aktiveret" } else if sr.found { "fundet (ikke aktiveret)" } else { "ikke fundet" }
    );
    s.status = summary.clone();
    Ok(json!({
        "maxima": {
            "found": maxima.available(),
            "version": maxima.version.clone(),
            "path": maxima.executable.clone(),
            "detail": maxima.detail.clone(),
        },
        "solvereal": {
            "configured": sr.configured,
            "found": sr.found,
            "active": sr.active,
            "path": sr.path.clone(),
            "detail": sr.detail.clone(),
        },
        "summary": summary,
    }))
}

/// Detect a display-style solution list (`[x = -2; x = 2]`): all entries
/// are equations with the same simple variable on the left. Returns the
/// variable and the right-hand sides so recalculating can refresh values
/// without losing the solution-list shape.
fn solution_list_rhs(expr: &Expr) -> Option<(String, Vec<Expr>)> {
    let Expr::List { items, .. } = expr else { return None };
    if items.is_empty() {
        return None;
    }
    let mut var: Option<String> = None;
    let mut rhs = Vec::with_capacity(items.len());
    for item in items {
        let Expr::Relation { op: crate::math::ast::RelationOp::Eq, left, right, .. } = item else {
            return None;
        };
        let Expr::Symbol { name, .. } = left.as_ref() else { return None };
        if let Some(seen) = &var {
            if seen != name {
                return None;
            }
        } else {
            var = Some(name.clone());
        }
        rhs.push((**right).clone());
    }
    Some((var.unwrap_or_default(), rhs))
}

fn recalc_solution_list(s: &mut Session, target: Target, var: &str, rhs: &[Expr], defs: &[String]) -> CmdResult {
    let mut entries = Vec::with_capacity(rhs.len());
    for expr in rhs {
        let literal = match expr {
            Expr::Number { text, .. } => Some(text.clone()),
            Expr::Unary { op: crate::math::ast::UnaryOp::Neg, expr: inner, .. } => match inner.as_ref() {
                Expr::Number { text, .. } => Some(format!("-{text}")),
                _ => None,
            },
            _ => None,
        };
        let value = if let Some(value) = literal {
            value
        } else {
            let local = crate::math::numeric::eval_constant(expr);
            if let Some(value) = local.filter(|v| s.math_decimal || v.fract() == 0.0) {
                crate::math::numeric::format_number(value)
            } else {
                let cmd = if s.math_decimal { MaximaCommand::float(expr.clone()) } else { MaximaCommand::eval(expr.clone()) };
                let raw = batch(s, &base_prelude(), defs, &cmd.to_maxima())
                    .map_err(|e| MathError::Maxima(e.with_context("Could not calculate the solution list")))?;
                normalized_math_result(&raw).display_da()
            }
        };
        entries.push(format!("{var} = {value}"));
    }
    let display = crate::math::result::MathResult::Solutions { entries, variable: Some(var.to_string()) }.display_da();
    match target {
        Target::Doc(_) => {
            replace_selection(s, &display)?;
        }
        Target::Math => {
            return Err(MathError::input("Solution lists cannot be recalculated inside an equation").into());
        }
    }
    s.math_last = Some(display.clone());
    push_math_history(s, &display);
    s.status = "Solution list recalculated".to_string();
    Ok(json!({
        "result": display,
        "resultModel": crate::math::result::MathResult::from_display(&display).to_json(),
    }))
}

/// Beregn: numeric value. `2+2` → `4`; `x^2=4` → floated solutions.
fn beregn(s: &mut Session, v: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_school_checked(input.trim(), &allowed)?;
    if let Some((var, rhs)) = solution_list_rhs(&expr) {
        return recalc_solution_list(s, target, &var, &rhs, &d);
    }
    let exact = !s.math_decimal;
    let use_solvereal = solvereal_path().is_some();
    let mut cmds = Vec::new();
    for branch in expr.expand_plus_minus()? {
        let entry = if branch.is_inequality() {
            let var = match pick_var(s, v, &branch)? {
                VarPick::One(var) => var,
                VarPick::Many(vars) => return ask_var(s, "math.beregn", vars),
            };
            let cmd = MaximaCommand::poly_solve(branch, var.clone());
            (cmd, Some(var))
        } else if branch.is_equation() {
            let var = match pick_var(s, v, &branch)? {
                VarPick::One(var) => var,
                VarPick::Many(vars) => return ask_var(s, "math.beregn", vars),
            };
            let cmd = MaximaCommand::real_solve(branch, var.clone(), use_solvereal, !exact);
            (cmd, Some(var))
        } else if exact {
            (MaximaCommand::eval(branch), None)
        } else {
            (MaximaCommand::float(branch), None)
        };
        cmds.push(entry);
    }
    let pre = base_prelude();
    let mut out = Vec::new();
    let mut last_err: Option<MaximaError> = None;
    let mut restated: Option<String> = None;
    for (c, var) in &cmds {
        let result = run_prepared(s, &pre, &d, c);
        collect_solution(&mut out, &mut restated, &mut last_err, var.as_deref(), result);
    }
    if out.is_empty() {
        return Err(no_solution_error("Could not calculate", restated, last_err));
    }
    apply_result(s, target, input.trim(), &trim_float_zeros(&out.join(" eller ")))
}

/// Trinvis løsning: school steps (Danish) down to the verified answer.
/// Linear and quadratic equations only — anything else is an error
/// pointing at Solvér. Every number the steps print IS a Maxima value
/// (exact rationals), and the final line is always the answer of the
/// already-verified [`real_solve`]: if the steps disagree with it, error
/// — never wrong steps.
use crate::math::history::push_math_history;

/// Negate an exact Maxima coefficient string (`3/4` → `-3/4`).
fn neg_coeff(c: &str) -> String {
    match c.trim() {
        "0" => "0".to_string(),
        t if t.starts_with('-') => t[1..].to_string(),
        t => format!("-{t}"),
    }
}

/// Parenthesize a substitution that we splice into a written formula when
/// it is negative (a bare minus must not glue into a product).
fn paren_neg(c: &str) -> String {
    let t = c.trim();
    if t.starts_with('-') { format!("({t})") } else { t.to_string() }
}

/// The steps text for `a⋅{var} + b = 0` (school form). `answer` is the
/// verified display value; the final line is the one painted green.
/// Returns (full text, final line) for the green painter.
fn linear_steps_text(input: &str, var: &str, m: &str, k: &str, answer: &str) -> (String, String) {
    let mut out = format!("{input}\n   Flyt medlemer: {m}⋅{var} = {k}");
    if m.trim() != "1" {
        out.push_str(&format!("\n   Isolér {var}: {var} = {k}/{m}"));
    }
    let last = format!("   {var} = {answer}");
    out.push_str(&format!("\n{last}"));
    (out, last)
}

/// The steps text for the quadratic form `x² + p⋅x + q = 0` (school form:
/// divide by a, discriminant, solution formula). Same returned pair.
/// `roots` are the verified display values; their count must match the
/// discriminant's sign, checked by the caller.
fn quad_steps_text(input: &str, var: &str, a: &str, p: &str, q: &str, d2: &str, roots: &[String]) -> String {
    let pp = paren_neg(p);
    let qq = paren_neg(q);
    let is_zero = |x: &str| x.trim() == "0";
    let lhs = match (is_zero(p), is_zero(q)) {
        (false, false) => format!("{var}^2 + {pp}⋅{var} + {qq} = 0"),
        (true, false) => format!("{var}^2 + {qq} = 0"),
        (false, true) => format!("{var}^2 + {pp}⋅{var} = 0"),
        (true, true) => format!("{var}^2 = 0"),
    };
    let sign = if d2.trim().starts_with('-') {
        "<"
    } else if is_zero(d2) {
        "="
    } else {
        ">"
    };
    let mut out = format!("{input}\n   Divider med {a}: {lhs}\n   Diskriminant: d = ({pp})^2 − 4⋅({qq}) = {d2}");
    match sign {
        "<" => out.push_str("\n   d < 0: ingen reelle løsninger"),
        "=" => {
            out.push_str(&format!("\n   Dobbeltrod: {var} = −({pp})/2"));
            if let Some(x) = roots.first() {
                out.push_str(&format!("\n   {var} = {x}"));
            }
        }
        _ => {
            out.push_str(&format!("\n   Løsningsformlen: {var} = (−({pp}) ± √({d2}))/2"));
            if roots.len() == 2 {
                out.push_str(&format!("\n   {var} = {} eller {var} = {}", roots[0], roots[1]));
            }
        }
    }
    out
}

/// Show steps: coefficients (and the divided quadratic form) from ONE
/// Maxima batch, the final answer from the verified [`real_solve`].
fn trin(s: &mut Session, v: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let raw = input.trim();
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr_ast = parse_school_checked(raw, &allowed)?;
    if matches!(target, Target::Math) {
        return Err(MathError::input("Show steps works on the equation in the document; leave the equation editor first").into());
    }
    let expr = to_maxima(&expr_ast);
    // Pure numbers: school-math steps entirely in Rust, no Maxima involved
    // (exact rationals, BODMAS order, common-denominator steps).
    if !expr.chars().any(|c| c.is_ascii_alphabetic() || c == '%') {
        match crate::cmd::arith_steps::arithmetic_steps(raw, &expr) {
            Ok(Some((steps, answer))) => return apply_steps(s, &steps, &answer),
            Ok(None) => {} // not stepable arithmetic: the equation diagnostics take over
            Err(e) => return Err(e),
        }
    }
    if expr_ast.is_inequality() || !expr_ast.is_equation() {
        return Err(MathError::input("Show steps takes one equation; use Calculate for expressions (and solve linear/quadratic equations)").into());
    }
    let Expr::Relation { op: RelationOp::Eq, left, right, .. } = &expr_ast else {
        return Err(MathError::input("Show steps takes one equation").into());
    };
    let var = match pick_var(s, v, &expr_ast)? {
        VarPick::One(v) => v,
        VarPick::Many(vars) => return ask_var(s, "math.trin", vars),
    };
    // One batch: a (raw), p,q (the divided school form), d = p²−4q — plus
    // the uncooked a/b/c for the linear branch. NONE = not solvable here.
    let coef_cmd = MaximaCommand::coefficient_block((**left).clone(), (**right).clone(), var.clone()).to_maxima();
    let val = batch(s, &base_prelude(), &d, &coef_cmd).map_err(|e| MathError::Maxima(e.with_context("Could not show steps")))?;
    let inner = val.trim().strip_prefix('[').ok_or_else(|| MathError::internal("unexpected coefficient form"))?;
    let inner = inner.strip_suffix(']').ok_or_else(|| MathError::internal("unexpected coefficient form"))?;
    let parts = split_top(inner);
    if parts.len() != 4 || parts[0].trim() == "NONE" {
        return Err(MathError::solve("No linear or quadratic form in this variable; use Isolate").into());
    }
    let (a, p, q, d2) =
        (trim_float_zeros(parts[0].trim()), trim_float_zeros(parts[1].trim()), trim_float_zeros(parts[2].trim()), trim_float_zeros(parts[3].trim()));
    // The verified answer — steps must agree with it or not show.
    let ans_cmd = MaximaCommand::real_solve(expr_ast.clone(), var.clone(), solvereal_path().is_some(), false);
    let ans_raw = run_prepared(s, &base_prelude(), &d, &ans_cmd).map_err(|e| MathError::Maxima(e.with_context("Could not solve")))?;
    if a == "0" {
        let m = p.as_str();
        let k = neg_coeff(&q);
        let roots = answer_roots(&var, &ans_raw);
        let Some([root]) = roots.as_deref().map(AsRef::as_ref) else {
            return Err(MathError::solve("Real solve disagrees with the linear form; use Isolate").into());
        };
        let answer = pretty_answer(root);
        let (steps, _last) = linear_steps_text(raw, &var, m, &k, &answer);
        apply_steps(s, &steps, &answer)
    } else {
        let d_pos = !d2.starts_with('-');
        let d_zero = d2 == "0";
        let roots = answer_roots(&var, &ans_raw).ok_or_else(|| MathError::internal("unexpected solve form"))?;
        let expected = if d_zero {
            1
        } else if d_pos {
            2
        } else {
            0
        };
        if roots.len() != expected {
            return Err(MathError::solve("Real solve disagrees with the discriminant; use Isolate").into());
        }
        let shown: Vec<String> = roots.iter().map(|r| pretty_answer(r)).collect();
        let answer = if shown.is_empty() { "ingen reel løsning".to_string() } else { shown.join(" eller ") };
        let steps = quad_steps_text(raw, &var, &a, &p, &q, &d2, &shown);
        apply_steps(s, &steps, &answer)
    }
}

/// Split `[x = 1,x = -2]`-style solver output into right-hand sides.
fn answer_roots(var: &str, ans: &str) -> Option<Vec<String>> {
    if ans.trim() == "[]" {
        return Some(Vec::new());
    }
    let inner = ans.trim().strip_prefix('[')?.strip_suffix(']')?;
    let mut out = Vec::new();
    for part in split_top(inner) {
        let (lhs, r) = equation_sides(&part)?;
        if lhs.trim() != var {
            return None;
        }
        out.push(r.trim().to_string());
    }
    Some(out)
}

/// Split `lhs = rhs` at a top-level `=`, ignoring relational operators
/// such as `<=` and `>=`.
fn equation_sides(part: &str) -> Option<(&str, &str)> {
    let b = part.as_bytes();
    let mut depth = 0usize;
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'=' if depth == 0 => {
                let prev = if i > 0 { b[i - 1] } else { 0 };
                let next = b.get(i + 1).copied().unwrap_or(0);
                if matches!(prev, b'<' | b'>' | b'!' | b'#') || next == b'=' {
                    return None;
                }
                return Some((&part[..i], &part[i + 1..]));
            }
            _ => {}
        }
    }
    None
}

/// One Maxima answer list with echoed equations handled.
enum FilteredAnswer {
    /// The answer to show, with echoed entries removed if there were any.
    Kept(String),
    /// Every entry was the equation echoed back: no solution was found.
    Restated,
}

/// True when one entry of a solver answer list is the equation echoed
/// back: `x = cos(x)` (the solved variable on the right) or
/// `sqrt(x) = -1` (the solved variable inside an unresolved left side).
fn part_is_echoed(var: &str, part: &str) -> bool {
    let Some((lhs, rhs)) = equation_sides(part) else {
        return false;
    };
    if lhs.trim() == var { mentions_name(rhs, var) } else { mentions_name(part, var) }
}

fn is_bracketed(ans: &str) -> bool {
    let t = ans.trim();
    t.strip_prefix('[').and_then(|s| s.strip_suffix(']')).is_some()
}

/// Keep only the entries of a bracketed answer list that `keep` accepts.
/// An empty list (`[]`) stays as it is; a list where nothing is kept is a
/// restated equation, not an answer.
fn filter_list(ans: &str, keep: impl Fn(&str) -> bool) -> FilteredAnswer {
    let t = ans.trim();
    let Some(inner) = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return FilteredAnswer::Kept(ans.to_string());
    };
    let parts = split_top(inner);
    if parts.is_empty() || parts.iter().all(|part| keep(part)) {
        return FilteredAnswer::Kept(ans.to_string());
    }
    let kept: Vec<&str> = parts.iter().filter(|part| keep(part)).map(String::as_str).collect();
    if kept.is_empty() { FilteredAnswer::Restated } else { FilteredAnswer::Kept(format!("[{}]", kept.join(","))) }
}

/// Drop echoed equations from a solver answer list: `x = 8,x^(1/3) = -2`
/// keeps `[x = 8]`; `[sqrt(x) = -1]` and `[x = cos(x)]` are restated.
/// Other output (unions, bare values) is left to the caller.
fn filter_resolved(var: &str, ans: &str) -> FilteredAnswer {
    // An identity equation comes back as `all` (or `[all]`): it did not
    // isolate or solve anything, so it is not an answer.
    let t = ans.trim();
    if t == "all" || t == "[all]" {
        return FilteredAnswer::Restated;
    }
    if !is_bracketed(ans) {
        return FilteredAnswer::Kept(ans.to_string());
    }
    filter_list(ans, |part| !part_is_echoed(var, part))
}

/// True when a solver answer is only the equation echoed back, like
/// `[x = cos(x)]` from `solve(cos(x)=x,x)` or `[sqrt(x) = -1]` from
/// `solve(sqrt(x)=-1,x)`.
fn answer_restates_var(var: &str, ans: &str) -> bool {
    matches!(filter_resolved(var, ans), FilteredAnswer::Restated)
}

/// True when `name` occurs in `s` as a whole identifier (`x` in `cos(x)`,
/// but not in `x1`, `max` or Maxima's `%e`).
fn mentions_name(s: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let is_name_char = |c: char| c.is_alphanumeric() || c == '_' || c == '%';
    let mut from = 0;
    while let Some(pos) = s[from..].find(name) {
        let start = from + pos;
        let end = start + name.len();
        let before_ok = s[..start].chars().next_back().is_none_or(|c| !is_name_char(c));
        let after_ok = s[end..].chars().next().is_none_or(|c| !is_name_char(c));
        if before_ok && after_ok {
            return true;
        }
        from = end;
    }
    false
}

/// Insert the steps as text paragraphs in place of the selection; the
/// final line is painted compact green and joins Forrige + history.
fn apply_steps(s: &mut Session, steps: &str, answer: &str) -> CmdResult {
    replace_selection(s, steps)?;
    // Paint the final line ("   x = …"): the caret parks at its end.
    let seg = format!(" = {answer}");
    let end = s.sel.focus.clone();
    let start = Pos { off: end.off.saturating_sub(seg.len()), ..end.clone() };
    s.sel = Selection { anchor: start, focus: end.clone() };
    let _ = s.run("format.set", &json!({"props": {"color": ANSWER_GREEN_STR}}));
    s.sel = Selection::caret(end);
    s.math_last = Some(answer.to_string());
    push_math_history(s, answer);
    // Fresh typing after our answer starts default, not green.
    s.pending = Some(CharProps::default());
    s.status = "Steps shown".to_string();
    sel_result(s)
}

/// Historik: ask the UI to show the session's past answers (newest first).
fn historik(s: &mut Session, _: &Value) -> CmdResult {
    if s.math_history.is_empty() {
        return Err(MathError::input("No previous result; Calculate something first").into());
    }
    let items: Vec<Value> = s.math_history.iter().take(12).map(|r| json!({ "text": r })).collect();
    s.ui_requests.push(json!({ "open": "mathHistoryPicker", "items": items }));
    s.status = "Pick a previous result…".to_string();
    sel_result(s)
}

/// Insert a chosen history item (the UI passes its text) at the caret
/// and make it the Forrige (math_last) result.
fn historik_insat(s: &mut Session, v: &Value) -> CmdResult {
    let t = v.get("text").and_then(Value::as_str).unwrap_or("").trim();
    if t.is_empty() {
        return Err(MathError::input("No history item chosen").into());
    }
    check_history_text(t, &def_names(s))?;
    // Round-trip the stored Danish display through the result model so a
    // history item stays canonical when edited and recalculated.
    let normalized = crate::math::result::MathResult::from_display(t).display_da();
    replace_selection(s, &normalized)?;
    s.math_last = Some(normalized);
    s.status = "Inserted result".to_string();
    sel_result(s)
}

/// Maxima-kommando: run raw Maxima on the selection (or {"cmd"}).
/// Security model, in two tiers:
/// • A DOCUMENT selection is gated: check_maxima_safe rejects anything
///   reaching outside the calculation (files, processes) — a hostile
///   received .docx must never be executable by clicking a Math button.
/// • The {"cmd"} variant is the DELIBERATE escape hatch: the user types
///   raw Maxima themselves, exactly like a Maxima shell, so it runs
///   unchecked. This asymmetry is intentional and documented here and in
///   the command list below; revisit only with an explicit opt-in UI.
fn maxima_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    if let Some(c) = v.get("cmd").and_then(Value::as_str) {
        let cmd = c.trim();
        if cmd.is_empty() {
            return Err(MathError::input("Empty Maxima command").into());
        }
        let result = batch(s, &base_prelude(), &d, cmd);
        // Raw Maxima is an expert escape hatch and may redefine or clear
        // names; do not let it invalidate the service's cached prelude/defs.
        s.maxima.reset();
        return match result {
            Ok(r) => {
                let r = r.trim().to_string();
                replace_selection(s, &r)?;
                s.math_last = Some(r);
                sel_result(s)
            }
            Err(e) => Err(MathError::Maxima(e.with_context("Maxima error")).into()),
        };
    }
    let (input, target) = math_input(s)?;
    // Document selection: parsed as raw Maxima syntax, validated, and
    // rendered from the AST. It is not Danish/comma/mult rewritten, but it
    // is never sent as unchecked text: a received .docx can hide hostiles
    // in an equation. (The {"cmd"} variant above is the explicit unchecked
    // escape hatch.)
    let expr = parse_raw_checked(input.trim(), &allowed)?;
    match batch(s, &base_prelude(), &d, &to_maxima_raw(&expr)) {
        Ok(r) => apply_result(s, target, input.trim(), r.trim()),
        Err(e) => Err(MathError::Maxima(e.with_context("Maxima error")).into()),
    }
}

/// Formelsamling: standard formulas grouped by topic (original
/// selection; the math itself is standard curriculum content).
use crate::math::formulas::formulas;

/// Formelsamling: ask the UI to show the formula picker.
fn formler(s: &mut Session, _: &Value) -> CmdResult {
    let mut groups: Vec<Value> = Vec::new();
    if !s.prefs.saved_equations.is_empty() {
        groups.push(json!({
            "name": "Mine",
            "items": s.prefs.saved_equations.iter().map(|e| json!({"label": e.name, "template": e.linear})).collect::<Vec<_>>(),
        }));
    }
    for (g, items) in formulas() {
        groups.push(json!({
            "name": g,
            "items": items.iter().map(|(l, t)| json!({"label": l, "template": t})).collect::<Vec<_>>(),
        }));
    }
    s.ui_requests.push(json!({"open": "mathFormulaPicker", "groups": groups}));
    s.status = "Pick a formula in the dialog…".to_string();
    sel_result(s)
}

/// Indsæt formel: insert the picked template as a new equation.
fn formel(s: &mut Session, v: &Value) -> CmdResult {
    let t = v.get("template").and_then(Value::as_str).unwrap_or("").trim();
    if t.is_empty() {
        return Err(MathError::input("Empty formula template").into());
    }
    s.run("insert.equation", &json!({"linear": t}))
}
/// Linear text of the equation being edited, if any.
fn current_equation_linear(s: &Session) -> Option<String> {
    let m = s.math.as_ref()?;
    let nodes = nodes_of(s, &m.at)?;
    Some(wordcraft_doc::math::to_linear(&nodes))
}

/// Linear text of the equation object at the caret, if any.
fn equation_at_caret_linear(s: &Session) -> Option<String> {
    let at = equation_at_caret(s)?;
    let para = s.doc.para_at(&at)?;
    match para.object_at(at.off) {
        Some(InlineObject::Equation { .. }) => para.object_at(at.off).map(|o| o.plain_text().to_string()),
        _ => None,
    }
}

/// Gem ligning: save the current equation (editing, at caret, or the
/// selected equation object) into the personal collection shown under
/// "Mine" in the formula picker. Saving twice toggles it back off.
fn gem(s: &mut Session, v: &Value) -> CmdResult {
    let found = if s.math.is_some() {
        current_equation_linear(s)
    } else {
        equation_at_caret_linear(s).or_else(|| {
            let sel = s.selected_text();
            if sel.trim().is_empty() { None } else { Some(sel.trim().to_string()) }
        })
    };
    let (name, linear) = match (v.get("name").and_then(Value::as_str), found) {
        (Some(n), Some(l)) if !n.trim().is_empty() => (n.trim().to_string(), l),
        (Some(n), None) if !n.trim().is_empty() => {
            return Err(MathError::input("No equation to save").into());
        }
        (_, Some(l)) => {
            let name: String = l.chars().take(28).collect();
            (name, l)
        }
        _ => return Err(MathError::input("No equation to save").into()),
    };
    let linear = linear.trim().to_string();
    if linear.is_empty() {
        return Err(MathError::input("No equation to save").into());
    }
    if let Some(i) = s.prefs.saved_equations.iter().position(|e| e.linear == linear) {
        s.prefs.saved_equations.remove(i);
        s.status = format!("Removed {name}");
    } else {
        s.status = format!("Saved {name}");
        s.prefs.saved_equations.push(crate::session::SavedEquation { name, linear });
    }
    sel_result(s)
}
fn forrige(s: &mut Session, _: &Value) -> CmdResult {
    let last = s.math_last.clone().unwrap_or_default();
    if last.trim().is_empty() {
        return Err(MathError::input("No previous result yet").into());
    }
    // Round-trip through the structured result (display → model → display)
    // so a Danish decimal answer remains stable when reused.
    let last = crate::math::result::MathResult::from_display(&last).display_da();
    replace_selection(s, &last)?;
    let end = s.sel.focus.clone();
    let start = Pos { off: end.off.saturating_sub(last.len()), ..end.clone() };
    s.sel = Selection { anchor: start, focus: end.clone() };
    let _ = s.run("format.set", &json!({"props": {"color": ANSWER_GREEN_STR}}));
    s.sel = Selection::caret(end);
    s.pending = Some(CharProps::default());
    sel_result(s)
}

/// Eksakt (exact results, WordMat Exact, the default).
fn exakt(s: &mut Session, _: &Value) -> CmdResult {
    s.math_decimal = false;
    s.status = "Exact results".to_string();
    sel_result(s)
}

/// Decimaltal (WordMat Num): beregn answers come back decimal.
fn decimal(s: &mut Session, _: &Value) -> CmdResult {
    s.math_decimal = true;
    s.status = "Decimal results".to_string();
    sel_result(s)
}

/// Isolate a variable: `2*x+3=7` → `[x = 2]`.
/// Uses SolveReal over the reals when installed, else Maxima solve().
/// Explicit {"var"} wins; a lone detected variable is used directly;
/// several variables open the variable picker (WordMat-style dialog).
fn isoler(s: &mut Session, v: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_school_checked(input.trim(), &allowed)?;
    let use_solvereal = solvereal_path().is_some();
    let mut cmds = Vec::new();
    let mut varname = String::new();
    for branch in expr.expand_plus_minus()? {
        let eq = branch.into_equation();
        let var = match pick_var(s, v, &eq)? {
            VarPick::One(var) => var,
            VarPick::Many(vars) => return ask_var(s, "math.isoler", vars),
        };
        varname = var.clone();
        let inequality = eq.is_inequality();
        let cmd =
            if inequality { MaximaCommand::poly_solve(eq, var.clone()) } else { MaximaCommand::real_solve(eq, var.clone(), use_solvereal, false) };
        cmds.push((cmd, var, inequality));
    }
    let pre = base_prelude();
    let mut out = Vec::new();
    let mut last_err: Option<MaximaError> = None;
    let mut restated: Option<String> = None;
    for (c, var, inequality) in &cmds {
        let result = run_prepared(s, &pre, &d, c);
        let solved = if *inequality { None } else { Some(var.as_str()) };
        collect_solution(&mut out, &mut restated, &mut last_err, solved, result);
    }
    let context = format!("Could not isolate {varname}");
    if out.is_empty() {
        return Err(no_solution_error(&context, restated, last_err));
    }
    match apply_result(s, target, input.trim(), &out.join(" eller ")) {
        Ok(r) => Ok(r),
        Err(e) => Err(match e {
            CmdError::Math(math) => CmdError::Math(math.with_context(&context)),
            other => MathError::internal(format!("{context}: {other}")).into(),
        }),
    }
}

/// Add a result unless the ± branches already gave the same answer.
fn push_unique(out: &mut Vec<String>, result: String) {
    if !out.contains(&result) {
        out.push(result);
    }
}

/// Collect one branch result. A restated equation (`[x = cos(x)]`) is not a
/// solution: it is kept aside so the caller can report an error if no branch
/// produced a real answer.
fn collect_solution(
    out: &mut Vec<String>,
    restated: &mut Option<String>,
    last_err: &mut Option<MaximaError>,
    solved: Option<&str>,
    result: Result<String, MaximaError>,
) {
    match result {
        Ok(r) => {
            let filtered = match solved {
                Some(v) => filter_resolved(v, &r),
                None => FilteredAnswer::Kept(r.clone()),
            };
            match filtered {
                FilteredAnswer::Restated => *restated = Some(r),
                FilteredAnswer::Kept(kept) => push_unique(out, kept),
            }
        }
        Err(e) => *last_err = Some(e),
    }
}

/// Error for a command where every branch failed; a restated equation gets
/// its own message instead of being shown as an answer.
fn no_solution_error(context: &str, restated: Option<String>, last_err: Option<MaximaError>) -> CmdError {
    match restated {
        Some(r) => MathError::solve(format!("{context}: Maxima only restated the equation as {r}")).into(),
        None => last_maxima_error(last_err, context),
    }
}

/// Run one typed command. Inequalities need the `to_poly_solve` package;
/// all other commands use the caller's prelude unchanged.
fn run_prepared(s: &Session, pre: &[String], defs: &[String], cmd: &MaximaCommand) -> Result<String, MaximaError> {
    // A solver asks Maxima's sign question when the variable sits under a
    // root (e.g. isolating c in the quadratic formula); answer it so the
    // call does not wait for the timeout. Everything else refuses and stops
    // at once if Maxima wants an answer it cannot know.
    let questions = if matches!(cmd, MaximaCommand::Solve { .. } | MaximaCommand::SolveNumeric { .. } | MaximaCommand::RealSolve { .. }) {
        SignQuestions::AnswerSigns
    } else {
        SignQuestions::Refuse
    };
    if matches!(cmd, MaximaCommand::PolySolve { .. }) {
        let mut p = pre.to_vec();
        p.push("load(to_poly_solve)".to_string());
        batch(s, &p, defs, &cmd.to_maxima())
    } else {
        s.maxima.batch_with_questions(pre, defs, &cmd.to_maxima(), questions)
    }
}

/// Solve equation: plain Maxima solve (exact, complex domain).
fn solve_plain(s: &mut Session, v: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_school_checked(input.trim(), &allowed)?;
    let mut cmds = Vec::new();
    for branch in expr.expand_plus_minus()? {
        let eq = branch.into_equation();
        let var = match pick_var(s, v, &eq)? {
            VarPick::One(var) => var,
            VarPick::Many(vars) => return ask_var(s, "math.solve", vars),
        };
        let cmd = if eq.is_inequality() { MaximaCommand::poly_solve(eq, var.clone()) } else { MaximaCommand::solve(eq, var.clone()) };
        cmds.push((cmd, var));
    }
    let pre = base_prelude();
    let mut out = Vec::new();
    let mut last_err: Option<MaximaError> = None;
    let mut restated: Option<String> = None;
    for (c, var) in &cmds {
        let result = run_prepared(s, &pre, &d, c);
        collect_solution(&mut out, &mut restated, &mut last_err, Some(var), result);
    }
    if out.is_empty() {
        return Err(no_solution_error("Could not solve", restated, last_err));
    }
    apply_result(s, target, input.trim(), &out.join(" eller "))
}

/// Optional numeric solver controls from the command params (`guess`/`start`
/// or both `from` and `to`). Numeric values may be JSON numbers or Danish
/// decimal strings.
fn numeric_solver_options(v: &Value) -> Result<crate::math::numeric::SolveOptions, MathError> {
    fn number(v: &Value, key: &str) -> Result<Option<f64>, MathError> {
        let Some(raw) = v.get(key) else { return Ok(None) };
        let n = if let Some(x) = raw.as_f64() {
            x
        } else if let Some(s) = raw.as_str() {
            s.trim().replace(',', ".").parse::<f64>().map_err(|_| MathError::input(format!("{key} must be a number")))?
        } else {
            return Err(MathError::input(format!("{key} must be a number")));
        };
        if !n.is_finite() {
            return Err(MathError::input(format!("{key} must be a finite number")));
        }
        Ok(Some(n))
    }
    let guess = match number(v, "guess")? {
        Some(g) => Some(g),
        None => number(v, "start")?,
    };
    let from = number(v, "from")?;
    let to = number(v, "to")?;
    if from.is_some() != to.is_some() {
        return Err(MathError::input("Give both \"from\" and \"to\" for a numeric interval"));
    }
    if guess.is_some() && from.is_some() {
        return Err(MathError::input("Give either a starting value or an interval, not both"));
    }
    if let (Some(a), Some(b)) = (from, to)
        && a >= b
    {
        return Err(MathError::input("\"from\" must be less than \"to\""));
    }
    Ok(crate::math::numeric::SolveOptions { guess, from, to })
}

/// Solve numeric. With SolveReal installed, a one-variable equation uses
/// Maxima's `nsolve`; equations with other symbols use a floated real solve,
/// because `nsolve` refuses them and returns the equation unchanged. Every
/// `nsolve` answer is checked to be `var = …` before it is used; anything
/// else falls back to the verified real solve. Without SolveReal, an echoed
/// equation (`[x = cos(x)]` for `cos(x) = x`) goes to the pure-Rust
/// bisection + Newton solver instead of becoming an error.
fn solvenum(s: &mut Session, v: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_school_checked(input.trim(), &allowed)?;
    let use_solvereal = solvereal_path().is_some();
    let constants = defined_constants(&d);
    let numeric_options = numeric_solver_options(v)?;
    let pre = base_prelude();
    let mut out = Vec::new();
    let mut last_err: Option<MaximaError> = None;
    let mut restated: Option<String> = None;
    for branch in expr.expand_plus_minus()? {
        let eq = branch.into_equation();
        let var = match pick_var(s, v, &eq)? {
            VarPick::One(var) => var,
            VarPick::Many(vars) => return ask_var(s, "math.solvenum", vars),
        };
        let solved = var.clone();
        let one_unknown = eq.free_variables().into_iter().all(|name| name == var || constants.contains(&name.as_str()));
        // The Rust evaluator does not resolve session definitions; those
        // equations stay on the Maxima path instead of failing numerically.
        let plain_expression = !crate::math::numeric::uses_defined_names(&eq, &allowed);
        // An explicit start value or interval selects the pure-Rust numeric
        // search, also when SolveReal is installed, so the bounds are honored.
        if !eq.is_inequality() && one_unknown && plain_expression && (numeric_options.from.is_some() || numeric_options.guess.is_some()) {
            let roots = crate::math::numeric::solve_equation(&eq, &var, &numeric_options)?;
            push_unique(&mut out, crate::math::numeric::roots_answer(&var, &roots));
            continue;
        }
        let result = if eq.is_inequality() {
            run_prepared(s, &pre, &d, &MaximaCommand::poly_solve(eq.clone(), var.clone()))
        } else if use_solvereal && one_unknown {
            let numeric = run_prepared(s, &pre, &d, &MaximaCommand::solve_numeric(eq.clone(), var.clone()));
            let usable = matches!(&numeric, Ok(r) if answer_roots(&var, r).is_some() && !answer_restates_var(&var, r));
            if usable {
                numeric
            } else {
                let retry = match &numeric {
                    Ok(_) => true,
                    Err(e) => e.kind() == crate::maxima::MaximaErrorKind::Evaluation,
                };
                if retry { run_prepared(s, &pre, &d, &MaximaCommand::real_solve(eq.clone(), var.clone(), true, true)) } else { numeric }
            }
        } else {
            run_prepared(s, &pre, &d, &MaximaCommand::real_solve(eq.clone(), var.clone(), use_solvereal, true))
        };
        if !use_solvereal && !eq.is_inequality() && one_unknown && plain_expression && matches!(&result, Ok(r) if answer_restates_var(&var, r)) {
            let roots = crate::math::numeric::solve_equation(&eq, &var, &numeric_options)?;
            push_unique(&mut out, crate::math::numeric::roots_answer(&var, &roots));
            continue;
        }
        collect_solution(&mut out, &mut restated, &mut last_err, Some(&solved), result);
    }
    if out.is_empty() {
        return Err(no_solution_error("Could not solve numerically", restated, last_err));
    }
    apply_result(s, target, input.trim(), &trim_float_zeros(&out.join(" eller ")))
}

/// Solve equation system: `x+y=3, 2x-y=0` → alle variable på én gang.
/// Split first (commas separate equations), then Danish-rewrite per part.
fn ligningssystem(s: &mut Session, _: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let raw = input.trim();
    if raw.is_empty() {
        return Err(MathError::input("Select equations like \"x+y=3, 2x-y=0\" first").into());
    }
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let mut eqs = Vec::new();
    for part in split_top_decimal(raw) {
        let parsed = parse_checked(&part, &allowed)?;
        eqs.push(parsed.into_equation());
    }
    if eqs.is_empty() {
        return Err(MathError::input("Select equations like \"x+y=3, 2x-y=0\" first").into());
    }
    // All variables across the system come from the AST. Only plain names are
    // accepted: the list is interpolated into `linsolve`. Defined constants
    // (e.g. `g := 9.82`) supply values and are not unknowns.
    let constants = defined_constants(&d);
    let mut vars: Vec<String> = Vec::new();
    for e in &eqs {
        for raw_var in e.free_variables() {
            let Ok(w) = check_var_name(&raw_var) else { continue };
            if !constants.contains(&w.as_str()) && !vars.iter().any(|v| v == &w) {
                vars.push(w);
            }
        }
    }
    if vars.is_empty() {
        return Err(MathError::input("No variables found").into());
    }
    let cmd = MaximaCommand::linear_solve(eqs, vars);
    match batch(s, &base_prelude(), &d, &cmd.to_maxima()) {
        Ok(r) => apply_result(s, target, raw, &r),
        Err(e) => Err(MathError::Maxima(e.with_context("Could not solve system")).into()),
    }
}

/// Grænseværdi: `sin(x)/x, x, 0` (defaults x, 0).
fn graense(s: &mut Session, _: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let raw = input.trim();
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let p: Vec<String> = split_top_decimal(raw);
    let e_raw = p.first().cloned().unwrap_or_default();
    if e_raw.trim().is_empty() {
        return Err(MathError::input("Select e.g. \"sin(x)/x, x, 0\" first").into());
    }
    let e = parse_checked(&e_raw, &allowed)?;
    let v = check_var_name(&dots(&p.get(1).cloned().unwrap_or_else(|| "x".to_string())))?;
    let pt_raw = p.get(2).cloned().unwrap_or_else(|| "0".to_string());
    if pt_raw.trim().is_empty() {
        return Err(MathError::input("The limit point is empty; select e.g. \"sin(x)/x, x, 0\"").into());
    }
    let pt = parse_checked(&pt_raw, &allowed)?;
    let cmd = MaximaCommand::limit(e, v, pt);
    match batch(s, &base_prelude(), &d, &cmd.to_maxima()) {
        Ok(r) => apply_result(s, target, raw, &r),
        Err(e) => Err(MathError::Maxima(e.with_context("Could not take limit")).into()),
    }
}

/// Taylorrække: `exp(x), x, 0, 3` (defaults x, 0, 6).
fn taylor(s: &mut Session, _: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let raw = input.trim();
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let p: Vec<String> = split_top_decimal(raw);
    let e_raw = p.first().cloned().unwrap_or_default();
    if e_raw.trim().is_empty() {
        return Err(MathError::input("Select e.g. \"exp(x), x, 0, 3\" first").into());
    }
    let e = parse_checked(&e_raw, &allowed)?;
    let v = check_var_name(&dots(&p.get(1).cloned().unwrap_or_else(|| "x".to_string())))?;
    let pt_raw = p.get(2).cloned().unwrap_or_else(|| "0".to_string());
    if pt_raw.trim().is_empty() {
        return Err(MathError::input("The expansion point is empty; select e.g. \"exp(x), x, 0, 3\"").into());
    }
    let pt = parse_checked(&pt_raw, &allowed)?;
    // The order is a plain non-negative integer; Maxima's taylor() would
    // otherwise accept arbitrary code in this argument.
    let n = p.get(3).cloned().unwrap_or_else(|| "6".to_string());
    let order: usize = n.trim().parse().map_err(|_| MathError::input("Taylor order must be a whole number"))?;
    if order > 1000 {
        return Err(MathError::limit("Taylor order must be at most 1000").into());
    }
    let cmd = MaximaCommand::taylor(e, v, pt, order);
    match batch(s, &base_prelude(), &d, &cmd.to_maxima()) {
        Ok(r) => apply_result(s, target, raw, &r),
        Err(e) => Err(MathError::Maxima(e.with_context("Could not expand")).into()),
    }
}

/// Plain numeric list `[1, 2, 3]` → values; symbolic entries return None
/// so Maxima handles them.
fn plain_number_list(expr: &Expr) -> Option<Vec<f64>> {
    let Expr::List { items, .. } = expr else { return None };
    if items.is_empty() {
        return None;
    }
    let mut values = Vec::new();
    for item in items {
        let text = number_text(item)?;
        let value = text.parse::<f64>().ok()?;
        if !value.is_finite() {
            return None;
        }
        values.push(value);
    }
    Some(values)
}

fn number_text(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Number { text, .. } => Some(text.clone()),
        Expr::Unary { op: crate::math::ast::UnaryOp::Neg, expr, .. } => number_text(expr).map(|t| format!("-{t}")),
        _ => None,
    }
}

fn format_stat_value(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    value.to_string()
}

/// Middel/spredning: plain numeric lists use the local statistics module
/// (no Maxima); symbolic input falls back to Maxima's descriptive package.
fn stats_op(s: &mut Session, maxima_fn: &str, what: &str) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_checked(input.trim(), &allowed)?;
    if let Some(values) = plain_number_list(&expr) {
        let stats = crate::cmd::statistics::descriptive(&values).map_err(|e| match e {
            CmdError::Math(math) => math.with_context(format!("Could not compute {what}")),
            other => MathError::solve(format!("Could not compute {what}: {other}")),
        })?;
        let answer = match maxima_fn {
            "mean" => Some(stats.mean),
            "std" => Some(stats.std),
            _ => None,
        };
        if let Some(answer) = answer {
            return apply_result(s, target, input.trim(), &format_stat_value(answer));
        }
    }
    let cmd = MaximaCommand::call(maxima_fn, vec![expr]);
    match batch(s, &stats_prelude(), &d, &cmd.to_maxima()) {
        Ok(r) => apply_result(s, target, input.trim(), &trim_float_zeros(&r)),
        Err(e) => Err(MathError::Maxima(e.with_context(format!("Could not compute {what}"))).into()),
    }
}

/// Solve ODE via ode2: `diff(y,x)=y` → solution.
fn solvede(s: &mut Session, v: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_checked(input.trim(), &allowed)?;
    if !expr.contains_call("diff") {
        return Err(MathError::input("Not a differential equation; markér f.eks. diff(y,x)=y").into());
    }
    let dep = check_var_name(v.get("dep").and_then(Value::as_str).unwrap_or("y"))?;
    let indep = check_var_name(v.get("indep").and_then(Value::as_str).unwrap_or("x"))?;
    let cmd = MaximaCommand::ode(expr, dep, indep);
    match batch(s, &plain_prelude(), &d, &cmd.to_maxima()) {
        Ok(r) => apply_result(s, target, input.trim(), &r),
        Err(e) => Err(MathError::Maxima(e.with_context("Could not solve ODE")).into()),
    }
}

/// Ny ligning (Alt+M): insert an equation at the caret, like WordMat.
fn nyligning(s: &mut Session, _: &Value) -> CmdResult {
    s.run("insert.equation", &json!({"edit": true}))
}

/// Base names of session definitions (`f(x)` → `f`), protected from
/// identifier splitting. Uses the same validation as [`defs`], so a stale or
/// hand-edited definition cannot bless a dangerous name.
pub(crate) fn def_names(s: &Session) -> Vec<String> {
    validated_defs(s).names
}
/// Plain constant names from validated definitions (`g : 9.82`); function
/// definitions (`f(x) := …`) are not constants.
fn defined_constants(defs: &[String]) -> Vec<&str> {
    defs.iter().map(|def| def_lhs(def)).filter(|lhs| !lhs.contains('(')).collect()
}

/// Left-hand side of a stored definition, whatever the assignment shape.
fn def_lhs(d: &str) -> &str {
    let d = d.trim();
    if let Some(k) = d.find(":=") {
        return d[..k].trim();
    }
    if let Some(k) = d.find(':') {
        return d[..k].trim();
    }
    d.split('=').next().unwrap_or("").trim()
}
/// From selection (`f(x) := x^2` or `f(x) = x^2`) or {"name","value"} params.
/// Functions keep `:=`; plain constants use `:` so they evaluate as values.
fn define(s: &mut Session, v: &Value) -> CmdResult {
    let (name, stmt) = if let (Some(n), Some(val)) = (v.get("name").and_then(Value::as_str), v.get("value").and_then(Value::as_str)) {
        (n.trim().to_string(), format!("{} := {}", n.trim(), val.trim()))
    } else {
        let sel = s.selected_text();
        let sel = sel.trim();
        if sel.is_empty() {
            return Err(MathError::input("Select e.g. \"f(x) := x^2\" first").into());
        }
        let stmt = if sel.contains(":=") {
            sel.to_string()
        } else if let Some(k) = sel.find('=') {
            format!("{} := {}", sel[..k].trim(), sel[k + 1..].trim())
        } else {
            return Err(MathError::input("Select e.g. \"f(x) := x^2\" first").into());
        };
        let name = stmt.split(":=").next().unwrap_or("").trim().to_string();
        (name, stmt)
    };
    // Constants (`g`) assign with `:` so uses evaluate; functions keep `:=`.
    let stmt = if !name.contains('(') {
        if let Some(k) = stmt.find(":=") { format!("{} : {}", stmt[..k].trim(), stmt[k + 2..].trim()) } else { stmt }
    } else {
        stmt
    };
    // Validate before removing an existing definition: a rejected redefinition
    // must leave the old one in place. Store the code generated from the
    // validated AST, never the raw input text.
    let parsed = parse_definition(&stmt, &def_names(s))?;
    let checked = parsed.name.clone();
    let canonical = render_definition(&parsed);
    s.math_defs.retain(|d| definition_name(d).as_deref() != Some(checked.as_str()));
    s.math_defs.push(canonical);
    if crate::math::persist::sync_math_state(s) {
        s.touch();
    }
    s.status = format!("Defined {name}");
    sel_result(s)
}

/// Definér: store `name := value` for this session (WordMat Definitioner).
/// Slet definitioner: remove one by {"name"} / selection, or all.
fn undefine(s: &mut Session, v: &Value) -> CmdResult {
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| s.selected_text().split(":=").next().unwrap_or("").trim().to_string());
    if name.is_empty() {
        s.math_defs.clear();
        s.status = "Cleared all definitions".to_string();
    } else {
        let before = s.math_defs.len();
        s.math_defs.retain(|d| def_lhs(d) != name);
        s.status = if s.math_defs.len() < before { format!("Removed definition {name}") } else { format!("No definition named {name}") };
    }
    if crate::math::persist::sync_math_state(s) {
        s.touch();
    }
    sel_result(s)
}

/// The WordMat tab layout (also the migration source for old prefs).
const LAYOUT_WORDMAT: &[(&str, &[&str])] = &[
    ("Calculate", &["math.beregn", "math.trin", "math.simplify", "math.factor", "math.expand", "math.diff", "math.integrate"]),
    ("Solve", &["math.solve", "math.solvenum", "math.isoler", "math.solvede", "math.nyligning"]),
    ("Define", &["math.define", "math.undefine"]),
    ("Units", &["math.enhed", "math.numeric"]),
    ("LaTeX", &["math.latex"]),
    ("Matrix", &["math.determinant", "math.invers", "math.egenvaerdier", "math.ligningssystem"]),
    (
        "Statistics",
        &[
            "math.deskriptiv",
            "math.middel",
            "math.spredning",
            "math.binomial",
            "math.normalfordeling",
            "math.normalkvantil",
            "math.konfidens",
            "math.ttest",
            "math.chikvadrat",
            "math.regression",
            "math.histogram",
            "math.boksplot",
        ],
    ),
    ("Calculus", &["math.diff", "math.integrate", "math.bestemtintegral", "math.diffn", "math.graense", "math.taylor"]),
    ("Formulas", &["math.formler", "math.gem"]),
    ("Graph", &["math.graf", "math.grafrediger", "math.grafanalyse", "math.vaerditabel"]),
    ("Geometry", &["math.trekant"]),
    ("More", &["math.maxima", "math.status", "math.forrige", "math.exakt", "math.decimal", "equation.number"]),
];

/// First-run setup: create the Math tab with all math groups when
/// missing (e.g. fresh prefs). Idempotent; never touches existing tabs.
/// A leftover Danish "WordMat" tab is rebuilt once as "Math".
///
/// The built-in layout's version ([`MATH_LAYOUT_VERSION`]) is stored in the
/// saved ribbon (see [`crate::RibbonLayout::math_layout_version`]); a saved
/// layout that lags gets missing math commands appended **once** — picking
/// up new features on old prefs — and then the "deliberately removed never
/// returns" rule holds again until we bump the version for a layout change.
const MATH_LAYOUT_VERSION: u32 = 5;

pub fn ensure_wordmat_tab(session: &mut Session) {
    if session.ribbon.tabs.iter().any(|t| t.name == "WordMat") {
        let _ = session.ribbon.remove("WordMat", None, None);
    }
    if session.ribbon.tabs.iter().any(|t| t.name == "Math") {
        // Existing tab (old prefs): add whole missing groups (new features).
        // Commands inside existing groups are left alone, so a
        // deliberately removed button never comes back.
        let reg = super::registry();
        for (group, cmds) in LAYOUT_WORDMAT {
            let has = session.ribbon.tabs.iter().find(|t| t.name == "Math").is_some_and(|t| t.groups.iter().any(|g| g.name == *group));
            if !has && session.ribbon.new_group("Math", Some(group)).is_ok() {
                for cmd in *cmds {
                    let _ = session.ribbon.add(&reg, "Math", group, cmd, None);
                }
            }
        }
        // Saved from an older Quill: pick up new math buttons once (then
        // removals of the user's own stick again). Never resurrects with a
        // current version — see the doc comment.
        if session.ribbon.math_layout_version < MATH_LAYOUT_VERSION {
            for (group, cmds) in LAYOUT_WORDMAT {
                let Some(tab) = session.ribbon.tabs.iter_mut().find(|t| t.name == "Math") else { break };
                let Some(g) = tab.groups.iter_mut().find(|g| g.name == *group) else { continue };
                for cmd in *cmds {
                    if !g.commands.iter().any(|c| c == cmd) {
                        g.commands.push(cmd.to_string());
                    }
                }
            }
            session.ribbon.math_layout_version = MATH_LAYOUT_VERSION;
        }
        return;
    }
    let reg = super::registry();
    if session.ribbon.new_tab(Some("Math"), Some("View")).is_err() {
        return;
    }
    let _ = session.ribbon.remove("Math", Some("New Group"), None);
    for (group, cmds) in LAYOUT_WORDMAT {
        if session.ribbon.new_group("Math", Some(*group)).is_err() {
            continue;
        }
        for cmd in *cmds {
            let _ = session.ribbon.add(&reg, "Math", group, cmd, None);
        }
    }
    session.ribbon.math_layout_version = MATH_LAYOUT_VERSION;
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("math.nyligning", "New equation", "Math › Solve", nyligning).key("Alt+M").params("{}"),
        CommandSpec::new("math.beregn", "Calculate", "Math › Calculate", beregn).key("Alt+B").params("{}"),
        CommandSpec::new("math.trin", "Show steps", "Math › Calculate", trin).params("{}"),
        CommandSpec::new("math.solve", "Solve equation", "Math › Solve", solve_plain).params(r#"{"var"?: variable, default "x"}"#),
        CommandSpec::new("math.solvenum", "Solve numeric", "Math › Solve", solvenum)
            .params(r#"{"var"?: variable, default "x", "guess"?: start value, "from"?: interval start, "to"?: interval end}"#),
        CommandSpec::new("math.isoler", "Isolate", "Math › Solve", isoler).key("Alt+L").params(r#"{"var"?: variable to isolate, default "x"}"#),
        CommandSpec::new("math.solvede", "Solve ODE", "Math › Solve", solvede).params(r#"{"dep"?: default "y", "indep"?: default "x"}"#),
        CommandSpec::new("math.define", "Define", "Math › Define", define).params(r#"{"name"?, "value"?}"#),
        CommandSpec::new("math.undefine", "Delete definitions", "Math › Define", undefine).params(r#"{"name"?: empty clears all}"#),
        CommandSpec::new("math.enhed", "Units", "Math › Units", enhed).params(r#"{"float"?: true for decimals}"#),
        CommandSpec::new("math.numeric", "Decimal", "Math › Units", |s, _| unary(s, "float", "evaluere")).params("{}"),
        CommandSpec::new("math.simplify", "Simplify", "Math › Rewrite", simplify_best).params("{}"),
        CommandSpec::new("math.diff", "Differentiate", "Math › Calculate", diff_cmd)
            .params(r#"{"var"?: variable, default "x", "order"?: derivative order 1..10, "n"?: alias for order}"#),
        CommandSpec::new("math.integrate", "Antiderivative", "Math › Calculate", integrate_cmd)
            .params(r#"{"var"?: variable, default "x", "from"?: lower limit, "to"?: upper limit (both make a definite integral)}"#),
        CommandSpec::new("math.bestemtintegral", "Definite integral", "Math › Calculus", definite_integral_cmd)
            .params(r#"{"function"?, "var"?: default "x", "from"?, "to"?: empty opens the form}"#),
        CommandSpec::new("math.diffn", "Higher derivative", "Math › Calculus", higher_diff_cmd)
            .params(r#"{"function"?, "var"?: default "x", "order"?: 1..10; empty opens the form}"#),
        CommandSpec::new("math.status", "Maxima / SolveReal status", "Math › More", status_cmd).params("{}"),
        CommandSpec::new("math.expand", "Expand", "Math › Rewrite", |s, _| unary(s, "expand", "udvide")).params("{}"),
        CommandSpec::new("math.factor", "Factor", "Math › Rewrite", |s, _| unary(s, "factor", "faktorisere")).params("{}"),
        CommandSpec::new("math.latex", "To LaTeX", "Math › LaTeX", |s, _| unary_tex(s, &Value::Null)).params("{}"),
        CommandSpec::new("math.determinant", "Determinant", "Math › Matrix", |s, _| unary(s, "determinant", "beregne determinant")).params("{}"),
        CommandSpec::new("math.invers", "Inverse", "Math › Matrix", |s, _| unary(s, "invert", "invertere")).params("{}"),
        CommandSpec::new("math.egenvaerdier", "Eigenvalues", "Math › Matrix", |s, _| unary(s, "eigenvalues", "eigenvalues")).params("{}"),
        CommandSpec::new("math.ligningssystem", "Solve system", "Math › Matrix", ligningssystem).params("{}"),
        CommandSpec::new("math.graense", "Limit", "Math › Calculus", graense).params("{}"),
        CommandSpec::new("math.taylor", "Taylor series", "Math › Calculus", taylor).params("{}"),
        CommandSpec::new("math.middel", "Mean", "Math › Statistics", |s, _| stats_op(s, "mean", "mean")).params("{}"),
        CommandSpec::new("math.spredning", "Standard deviation", "Math › Statistics", |s, _| stats_op(s, "std", "spredning")).params("{}"),
        CommandSpec::new("math.maxima", "Maxima command", "Math › More", maxima_cmd)
            .params(r#"{"cmd"?: raw Maxima code; runs directly with the user's local privileges and is NOT sandboxed — never pass untrusted text}"#),
        CommandSpec::new("math.forrige", "Previous result", "Math › More", forrige).params("{}"),
        CommandSpec::new("math.historik", "History", "Math › More", historik).params("{}"),
        CommandSpec::new("math.inserthistorik", "Insert history item", "Math › More", historik_insat).params(r#"{"text": chosen previous answer}"#),
        CommandSpec::new("math.formler", "Formula collection", "Math › Formulas", formler).params("{}"),
        CommandSpec::new("math.formel", "Insert formula", "Math › Formulas", formel).params(r#"{"template": formula linear text}"#),
        CommandSpec::new("math.gem", "Save equation", "Math › Formulas", gem).params(r#"{"name"?: label}"#),
        CommandSpec::new("math.exakt", "Exact", "Math › More", exakt).params("{}"),
        CommandSpec::new("math.decimal", "Decimal", "Math › More", decimal).params("{}"),
    ]
}

fn unary_tex(s: &mut Session, _: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_checked(input.trim(), &allowed)?;
    // tex() prints $$..$$ directly instead of returning it.
    let cmd = MaximaCommand::tex(expr);
    let stdout =
        s.maxima.script(&base_prelude(), &d, &cmd.to_maxima()).map_err(|e| MathError::Maxima(e.with_context("Could not convert to LaTeX")))?;
    let tex: Vec<&str> = stdout.lines().map(str::trim).filter(|l| l.starts_with("$$")).collect();
    if tex.is_empty() {
        return Err(MathError::internal("Could not convert to LaTeX").into());
    }
    apply_result(s, target, input.trim(), &tex.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::history::MATH_HISTORY_CAP;
    #[cfg(unix)]
    use crate::maxima::test_support::FakeMaxima;
    use serde_json::json;
    use wordcraft_doc::{Document, StoryRef};

    fn s() -> Session {
        Session::new(Document::new())
    }

    fn run(s: &mut Session, id: &str, v: Value) -> Value {
        s.run(id, &v).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    fn text(s: &Session) -> String {
        s.doc.plain_text(StoryRef::Body)
    }

    fn select_all(s: &mut Session, t: &str) {
        run(s, "text.insert", json!({"text": t, "raw": true}));
        run(s, "select.all", json!({}));
    }

    #[cfg(unix)]
    fn fake_session(fake: &FakeMaxima, timeout: std::time::Duration) -> Session {
        let mut session = s();
        session.maxima = fake.service(timeout);
        session
    }

    // Needs Maxima in PATH; slow (spawns Maxima), so ignored by default.
    #[test]
    #[ignore]
    fn math_enhed_converts_units() {
        let mut exact = s();
        select_all(&mut exact, "5 km/h to m/s");
        run(&mut exact, "math.enhed", json!({}));
        assert_eq!(text(&exact), "5 km/h to m/s = 25/18 m/s");
        let mut float = s();
        select_all(&mut float, "2,5 km to m");
        run(&mut float, "math.enhed", json!({"float": true}));
        assert_eq!(text(&float), "2,5 km to m = 2500 m");
    }

    #[test]
    #[ignore]
    fn math_factor_replaces_selection() {
        let mut s = s();
        select_all(&mut s, "x^2-1");
        run(&mut s, "math.factor", json!({}));
        assert_eq!(text(&s), "x^2-1 = (x-1)⋅(x+1)");
    }

    #[test]
    fn math_without_selection_is_disabled() {
        let mut s = s();
        run(&mut s, "text.insert", json!({"text": "x", "raw": true}));
        let err = s.run("math.isoler", &json!({})).unwrap_err();
        assert!(err.to_string().contains("Place the cursor in an equation"));
    }

    #[test]
    fn middel_plain_numbers_need_no_maxima() {
        let mut s = s();
        select_all(&mut s, "[1, 2, 3, 4]");
        run(&mut s, "math.middel", json!({}));
        assert!(text(&s).contains("2,5"), "got {}", text(&s));
    }

    #[test]
    fn middel_keeps_small_values() {
        let mut s = s();
        select_all(&mut s, "[0.00000000001, 0.00000000003]");
        run(&mut s, "math.middel", json!({}));
        let out = text(&s);
        assert!(out.contains("0,00000000002") || out.contains("2e-11"), "got {out}");
    }

    #[test]
    fn deskriptiv_runs_without_maxima() {
        let mut s = s();
        let r = run(&mut s, "math.deskriptiv", json!({"values": [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]}));
        assert_eq!(r["n"], 6);
        assert!((r["mean"].as_f64().unwrap() - 3.5).abs() < 1e-9);
        assert!((r["std"].as_f64().unwrap() - 3.5_f64.sqrt()).abs() < 1e-9);
        // Empty input is refused, not a crash.
        let err = s.run("math.deskriptiv", &json!({"values": []})).unwrap_err();
        assert!(err.to_string().contains("empty"));
    }

    #[test]
    fn split_qty_parses_danish() {
        assert_eq!(split_qty("2,5 km/h to m/s").unwrap(), ("2.5 km/h".to_string(), "m/s".to_string()));
        assert!(split_qty("km/h").is_err());
    }

    #[test]
    fn trim_float_zeros_trims_integers() {
        assert_eq!(trim_float_zeros("[x = 2.0]"), "[x = 2]");
        assert_eq!(trim_float_zeros("62.137 ` mile"), "62.137 ` mile");
        assert_eq!(trim_float_zeros("8.0"), "8");
    }

    #[test]
    fn split_idents_splits_products() {
        let p: Vec<String> = vec![];
        assert_eq!(split_idents("ac", &p), "a*c");
        assert_eq!(split_idents("sin(x)+xy", &p), "sin(x)+x*y");
        // Full pipeline (dots zuerst): digit-letter via insert_mult.
        assert_eq!(split_idents(&dots("4ac"), &p), "4*a*c");
    }

    #[test]
    fn split_idents_keeps_allowlisted_function_names_whole() {
        let p: Vec<String> = vec![];
        // Regression: both names used to split into single letters, turning
        // a refused matrix expression into a silently wrong product.
        assert_eq!(split_idents("submatrix(matrix([1,2],[3,4]),1,1)", &p), "submatrix(matrix([1,2],[3,4]),1,1)");
        // Underscored allowlist names are identifiers, not letter runs.
        assert_eq!(split_idents("matrix_size(matrix([1,2]))", &p), "matrix_size(matrix([1,2]))");
        assert_eq!(split_idents("to_poly_solve(x=1,x)", &p), "to_poly_solve(x=1,x)");
        // Existing `x_1` variables stay intact via the letter-run fallback.
        assert_eq!(split_idents("x_1+ac", &p), "x_1+a*c");
        assert_eq!(
            split_idents("addrow(rowswap(rowop(matrix([1,2]),1,1,1),1,1),[3,4])", &p),
            "addrow(rowswap(rowop(matrix([1,2]),1,1,1),1,1),[3,4])"
        );
        // User definitions may contain `_`/digits too.
        let defs = vec!["my_func".to_string(), "f_1".to_string()];
        assert_eq!(split_idents("my_func(f_1(xy))", &defs), "my_func(f_1(x*y))");
        // Ordinary products still split, and `pi` still becomes `%pi`.
        assert_eq!(split_idents("ac+xy+2pi", &p), "a*c+x*y+2%pi");
    }
    #[test]
    fn dots_keeps_digit_ending_function_names_whole() {
        // `atan2`/`ode2` are allowlisted, `f1` is user-defined: none may gain
        // a `*` between the final digit and its argument list.
        assert_eq!(dots("atan2(1,1)"), "atan2(1,1)");
        assert_eq!(dots("ode2(y,x)"), "ode2(y,x)");
        assert_eq!(dots_ctx("f1(2)", &["f1".to_string()]), "f1(2)");
        // Names ending in `_` + letter are one identifier too.
        assert_eq!(dots("bessel_j(0,1)"), "bessel_j(0,1)");
        // Ordinary implicit multiplication is unchanged.
        assert_eq!(dots("2(x+1)"), "2*(x+1)");
        assert_eq!(dots("x2(y)"), "x2*(y)");
    }
    #[test]
    fn dots_keeps_argument_commas() {
        assert_eq!(dots_ctx("diff(y,x)=y", &[]), "diff(y,x)=y");
        assert_eq!(dots("2,5*x"), "2.5*x");
        assert_eq!(dots_ctx("f(2,5)", &["f".to_string()]), "f(2,5)");
        assert_eq!(dots_ctx("sin(x)+diff(y,x)", &[]), "sin(x)+diff(y,x)");
    }

    #[test]
    fn pretty_answer_schools_the_output() {
        assert_eq!(pretty_answer("[]"), "ingen reel løsning");
        assert_eq!(pretty_answer("[x = 1.895494b0]"), "[x = 1,895494]");
        assert_eq!(pretty_answer("1.9b+3"), "1,9e+3");
        assert_eq!(pretty_answer("%union([2 < x],[x < -2])"), "2 < x eller x < -2");
        assert_eq!(pretty_answer("log(2)"), "ln(2)");
        assert_eq!(pretty_answer("log(10)/log(2)"), "ln(10)/ln(2)");
        assert_eq!(pretty_answer("log_gamma(x)"), "log_gamma(x)");
        assert_eq!(pretty_answer("catalog(x)"), "catalog(x)");
        assert_eq!(pretty_answer("[x = %e^2]"), "[x = e^2]");
        assert_eq!(pretty_answer(&"y = %e^x⋅%c".replace('⋅', "*")), "y = e^x⋅C");
        assert_eq!(pretty_answer("%pi"), "π");
        assert_eq!(pretty_answer("a*b"), "a⋅b");
        assert_eq!(pretty_answer(&trim_float_zeros("[x = -(1.0*sqrt(a)),x = sqrt(a)]")), "[x = -sqrt(a); x = sqrt(a)]");
        assert_eq!(pretty_answer(&trim_float_zeros("[y = 1.0-1.0*x^2]")), "[y = 1-x^2]");
        assert_eq!(pretty_answer("[x = 7.390851e-1]"), "[x = 0,7390851]");
        assert_eq!(pretty_answer("[x = 5.0e-1]"), "[x = 0,5]");
        assert_eq!(pretty_answer("[x = 1.0e-9]"), "[x = 1e-9]");
        assert_eq!(pretty_answer("2500.0 ` m"), "2500 m");
        assert_eq!(pretty_answer("25/18 ` m/s"), "25/18 m/s");
    }

    #[test]
    fn helper_display_rewrites_respect_word_boundaries() {
        assert_eq!(unbigfloat("1.9b0"), "1.9");
        assert_eq!(unbigfloat("x1b0"), "x1b0");
        assert_eq!(expand_small_exponents("1.0E-2"), "0.01");
        assert_eq!(expand_small_exponents("x1e-2"), "x1e-2");
        assert_eq!(unpercent_consts("%pi"), "π");
        assert_eq!(unpercent_consts("x%pi"), "x%pi");
        assert_eq!(unpercent_consts("2%pi"), "2%pi");
    }

    #[test]
    #[ignore]
    fn pole_solution_is_rejected() {
        // (x^2-1)/(x-1)=2 holds nowhere (x=1 is 0/0): no solution, not x=1.
        let mut s = s();
        select_all(&mut s, "(x^2-1)/(x-1)=2");
        run(&mut s, "math.isoler", json!({"var": "x"}));
        assert!(text(&s).contains("ingen reel løsning"), "got {}", text(&s));
    }

    #[test]
    #[ignore]
    fn solvede_solves_first_order() {
        let mut s = s();
        select_all(&mut s, "diff(y,x)=y");
        run(&mut s, "math.solvede", json!({}));
        assert!(text(&s).contains("%") || text(&s).contains('e'), "got {}", text(&s));
    }

    #[test]
    fn unsafe_maxima_is_rejected() {
        assert!(check_maxima_safe("x^2+sin(x)").is_ok());
        assert!(check_maxima_safe("diff(y,x)=y").is_ok());
        assert!(check_maxima_safe("2,5*x + √9 + π + x²").is_ok());
        assert!(check_maxima_safe("loadfile(\"/tmp/x.mac\")").is_err());
        assert!(check_maxima_safe("system(\"id\")").is_err());
        assert!(check_maxima_safe("sconcat(\"sy\",\"stem\")").is_err());
        assert!(check_maxima_safe("stringout(\"f\", x)").is_err());
        // Case-insensitive, %-prefixed too (`%system` is the same name to
        // Maxima's tokenizer after the `%` prefix).
        assert!(check_maxima_safe("SYSTEM(\"id\")").is_err());
        assert!(check_maxima_safe("%system(\"id\")").is_err());
        // A backslash escapes a name in Maxima (`sy\stem` spells `system`).
        assert!(check_maxima_safe("sy\\stem(\"id\")").is_err());
        // Confirmed blocklist bypasses: apply + concat / ev + concat.
        assert!(check_maxima_safe("apply(concat(\"sy\",\"stem\"),[\"touch /tmp/opencode/pwned\"])").is_err());
        assert!(check_maxima_safe("ev(concat(\"s\",\"ystem\")(\"touch /tmp/opencode/pwned\"))").is_err());
        assert!(check_maxima_safe("xreduce(system,[\"touch /tmp/opencode/pwned\"])").is_err());
        // Maxima strips block comments before tokenising.
        assert!(check_maxima_safe("system/**/(\"touch /tmp/opencode/pwned\")").is_err());
        // Statement, assignment, Lisp and string escapes.
        for evil in ["x; system(\"id\")", "x : 1", "x$", "?system(\"id\")", "\"id\"", "'diff(x,x)"] {
            assert!(check_maxima_safe(evil).is_err(), "{evil}");
        }
        // A function the user explicitly defined is allowed; anything else is not.
        let defined = vec!["f".to_string()];
        assert!(check_maxima_safe_with("f(x)+sin(x)", &defined).is_ok());
        assert!(check_maxima_safe_with("g(x)", &defined).is_err());
        // School matrix algebra and calculus helpers (once over-rejected):
        // all are pure functions of their arguments.
        for ok in [
            "submatrix(matrix([1,2],[3,4]), 1, 1)",
            "row(matrix([1,2],[3,4]), 1)",
            "col(matrix([1,2],[3,4]), 2)",
            "matrix_size(matrix([1,2],[3,4]))",
            "minor(matrix([1,2],[3,4]), 1, 2)",
            "charpoly(matrix([1,2],[3,4]), x)",
            "expt(2, 10)",
            "equal(x, 2)",
            "addrow(matrix([1,2]), [3,4])",
            "rowswap(matrix([1,2],[3,4]), 1, 2)",
            "rowop(matrix([1,2],[3,4]), 1, 2, 2)",
            "coefmatrix([a*x+b*y, a*x-b*y], [x,y])",
            "augcoefmatrix([a*x+b*y-c, a*x-b*y-d], [x,y])",
            "mat_trace(matrix([1,2],[3,4]))",
        ] {
            assert!(check_maxima_safe(ok).is_ok(), "{ok} must be allowed");
        }
    }

    #[test]
    fn definitions_are_validated() {
        assert_eq!(check_definition("f(x) := x^2", &[]).unwrap(), "f");
        assert_eq!(check_definition("g : 9.82", &[]).unwrap(), "g");
        assert_eq!(check_definition("f(x,y) := x+y", &[]).unwrap(), "f");
        assert!(check_definition("f(x) := system(\"id\")", &[]).is_err());
        assert!(check_definition("f(x) := apply(concat(\"sy\",\"stem\"),[\"id\"])", &[]).is_err());
        assert!(check_definition("f(x) := x^2; system(\"id\")", &[]).is_err());
        assert!(check_definition("f(x) := \"id\"", &[]).is_err());
        assert!(check_definition("f(x) := g(x)", &[]).is_err());
        assert!(check_definition("f(x) := g(x)", &["g".to_string()]).is_ok());
        assert!(check_definition("linel : 80", &[]).is_err());
        assert!(check_definition("sin(x) := x", &[]).is_err());
        assert!(check_definition("f(x,x) := x", &[]).is_err());
        assert!(check_definition("f(x) := ", &[]).is_err());
        assert!(check_definition("f(x) := x^2", &[]).is_ok());
    }

    #[test]
    fn variable_names_cannot_inject_code() {
        assert!(check_var_name("x").is_ok());
        assert!(check_var_name("x_1").is_ok());
        for evil in ["x), system(\"id\")", "x;system(\"id\")", "x y", "x^2", "system", "", "x,y"] {
            assert!(check_var_name(evil).is_err(), "{evil}");
        }
    }

    #[test]
    fn hostile_document_math_never_reaches_maxima() {
        let pwned = std::env::temp_dir().join(format!("wordcraft-maxima-regression-{}", std::process::id()));
        let path = pwned.to_string_lossy();
        let mut s = s();
        for evil in [
            format!("apply(concat(\"sy\",\"stem\"),[\"touch {path}\"])"),
            format!("ev(concat(\"s\",\"ystem\")(\"touch {path}\"))"),
            format!("system/**/(\"touch {path}\")"),
        ] {
            for command in ["math.beregn", "math.graf", "math.maxima"] {
                select_all(&mut s, &evil);
                let err = s.run(command, &json!({})).unwrap_err();
                assert!(err.to_string().contains("not allowed"), "{command} on {evil}: {err}");
            }
        }
        assert!(!pwned.exists(), "a document expression executed a shell command");
    }

    #[test]
    fn definitions_resolve_dependencies_regardless_of_order() {
        let mut s = s();
        s.math_defs = vec!["zz_order_a(x) := zz_order_b(x)+1".to_string(), "zz_order_b(x) := x^2".to_string()];
        let d = defs(&s);
        assert!(d.iter().any(|x| x.contains("zz_order_a")), "got {d:?}");
        assert!(d.iter().any(|x| x.contains("zz_order_b")), "got {d:?}");
    }

    #[test]
    fn a_skipped_definition_cannot_bless_its_name() {
        let mut s = s();
        s.math_defs = vec!["zz_hostile_test_fn(x) := system(\"id\")".to_string(), "zz_hostile_test_use(x) := zz_hostile_test_fn(x)".to_string()];
        let d = defs(&s);
        assert!(!d.iter().any(|x| x.contains("zz_hostile_test")), "a skipped definition blessed its name: {d:?}");
    }

    #[test]
    fn hostile_definition_keeps_the_old_one() {
        let mut s = s();
        run(&mut s, "math.define", json!({"name": "f(x)", "value": "x^2"}));
        assert_eq!(s.math_defs.len(), 1);
        let err = s.run("math.define", &json!({"name": "f(x)", "value": "system(\"id\")"})).unwrap_err();
        assert!(err.to_string().contains("not allowed"), "{err}");
        assert_eq!(s.math_defs, vec!["f(x) := x^2".to_string()]);
    }

    #[test]
    fn pick_var_uses_ast_free_variables_without_maxima() {
        let session = s();
        let expr = parse_checked("2*x + y", &[]).expect("parse");
        match pick_var(&session, &json!({}), &expr).unwrap() {
            VarPick::Many(vars) => assert_eq!(vars, vec!["x".to_string(), "y".to_string()]),
            VarPick::One(var) => panic!("expected both variables, got {var}"),
        }
        match pick_var(&session, &json!({"var": "y"}), &expr).unwrap() {
            VarPick::One(var) => assert_eq!(var, "y"),
            VarPick::Many(vars) => panic!("explicit var won: {vars:?}"),
        }
        let mut defined = s();
        run(&mut defined, "math.define", json!({"name": "a", "value": "5"}));
        let expr = parse_checked("a*x + 2", &["a".to_string()]).expect("parse");
        match pick_var(&defined, &json!({}), &expr).unwrap() {
            VarPick::One(var) => assert_eq!(var, "x", "defined constants are not variables"),
            VarPick::Many(vars) => panic!("expected only x, got {vars:?}"),
        }
    }

    #[test]
    fn pick_var_gates_the_probe_before_maxima() {
        // pick_var reads free variables directly from the AST and never
        // sends raw text to Maxima. A hostile call node must therefore have
        // no shell side effect.
        let pwned = std::env::temp_dir().join(format!("wordcraft-maxima-pickvar-regression-{}", std::process::id()));
        let path = pwned.to_string_lossy();
        let s = s();
        let eq = Expr::call("system", vec![Expr::symbol(format!("touch {path}"))]);
        match pick_var(&s, &json!({}), &eq).unwrap() {
            VarPick::One(v) => assert_eq!(v, "x", "a hostile probe must fall back to the default"),
            VarPick::Many(v) => panic!("a hostile probe must not yield variables: {v:?}"),
        }
        assert!(!pwned.exists(), "pick_var executed a shell command");
    }

    #[test]
    fn hostile_graph_variable_is_rejected_without_maxima() {
        let mut s = s();
        let err = s.run("math.graf", &json!({"spec": "x^2, -5, 5", "var": "x), system(\"touch /tmp/opencode/pwned\")"})).unwrap_err();
        assert!(err.to_string().contains("variable"), "{err}");
        // The spec is parsed and validated before any Maxima call, with no
        // shell side effect, in both the {"spec"} and the marked-selection
        // path.
        let pwned = std::env::temp_dir().join(format!("wordcraft-maxima-graph-regression-{}", std::process::id()));
        let path = pwned.to_string_lossy();
        let spec = format!("x),system(\"touch {path}\"),(x");
        let err = s.run("math.graf", &json!({"spec": spec})).unwrap_err();
        assert!(err.to_string().contains("not allowed"), "{err}");
        select_all(&mut s, &spec);
        let err = s.run("math.graf", &json!({})).unwrap_err();
        assert!(err.to_string().contains("not allowed"), "{err}");
        assert!(!pwned.exists(), "the graph spec executed a shell command");
    }

    #[test]
    fn hostile_limit_and_taylor_arguments_are_rejected_without_maxima() {
        let mut s = s();
        select_all(&mut s, "sin(x)/x, x), system(\"id\"), 0");
        let err = s.run("math.graense", &json!({})).unwrap_err();
        assert!(err.to_string().contains("not allowed") || err.to_string().contains("variable"), "{err}");
        assert!(matches!(err.math_kind(), Some(crate::MathErrorKind::NotAllowed | crate::MathErrorKind::Input)), "{err}");
        select_all(&mut s, "exp(x), x, 0, 1+1");
        let err = s.run("math.taylor", &json!({})).unwrap_err();
        assert!(err.to_string().contains("whole number"), "{err}");
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Input), "{err}");
        select_all(&mut s, "exp(x), x, 0, 1001");
        let err = s.run("math.taylor", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Limit), "{err}");
    }

    #[test]
    fn hostile_equation_is_rejected_without_maxima() {
        let mut s = s();
        select_all(&mut s, "system(\"id\")");
        let err = s.run("math.beregn", &json!({})).unwrap_err();
        assert!(err.to_string().contains("not allowed"));
        select_all(&mut s, "loadfile(\"/tmp/x.mac\")");
        let err = s.run("math.isoler", &json!({"var": "x"})).unwrap_err();
        assert!(err.to_string().contains("not allowed"));
        // The raw Maxima command on a DOCUMENT selection is also gated:
        // a received .docx must not smuggle code past it.
        select_all(&mut s, "system(\"id\")");
        let err = s.run("math.maxima", &json!({})).unwrap_err();
        assert!(err.to_string().contains("not allowed"));
        // Bypass attempts through the real command paths: suppressed-case
        // and token-splitting tricks must fail like their plain forms.
        select_all(&mut s, "SYSTEM(\"id\")");
        let err = s.run("math.maxima", &json!({})).unwrap_err();
        assert!(err.to_string().contains("not allowed"));
        select_all(&mut s, "sconcat(\"sy\",\"stem\")(\"id\")");
        let err = s.run("math.beregn", &json!({})).unwrap_err();
        assert!(err.to_string().contains("not allowed"));
        select_all(&mut s, "writefile(\"/tmp/x\")");
        let err = s.run("math.maxima", &json!({})).unwrap_err();
        assert!(err.to_string().contains("not allowed"));
        select_all(&mut s, "LOAD(\"/tmp/x.mac\")");
        let err = s.run("math.beregn", &json!({})).unwrap_err();
        assert!(err.to_string().contains("not allowed"));
    }

    #[test]
    #[ignore]
    fn unary_minus_binds_tighter_than_nothing() {
        // -2^2 is -(2^2), not (-2)^2: standard precedence end to end.
        let mut s = s();
        select_all(&mut s, "-2^2");
        run(&mut s, "math.beregn", json!({}));
        assert_eq!(text(&s), "-2^2 = -4");
        select_all(&mut s, "(-2)^2");
        run(&mut s, "math.beregn", json!({}));
        assert_eq!(text(&s), "(-2)^2 = 4");
    }

    #[test]
    #[ignore]
    fn division_by_zero_is_a_clean_error() {
        let mut s = s();
        select_all(&mut s, "1/0");
        let err = s.run("math.beregn", &json!({})).unwrap_err();
        assert!(err.to_string().contains("Maxima"), "got {err}");
    }

    #[test]
    fn batch_over_the_hard_limit_is_a_clear_error() {
        // Checked before any process starts, so this needs no Maxima.
        let cmd = "1".repeat(crate::maxima::MAX_MAXIMA_BATCH_BYTES);
        let err = crate::maxima::MaximaService::new().batch(&[], &[], &cmd).unwrap_err();
        assert_eq!(err.kind(), crate::MaximaErrorKind::InputTooLarge);
        assert!(err.message().contains("longer than"), "{err}");
    }

    #[test]
    fn math_errors_expose_structured_kinds() {
        let mut s = s();
        let err = s.run("math.beregn", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Input), "{err}");
        assert!(err.to_string().contains("Place the cursor"), "{err}");

        select_all(&mut s, "2+");
        let err = s.run("math.beregn", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Syntax), "{err}");
        assert!(err.to_string().contains("Could not parse"), "{err}");

        select_all(&mut s, "system(\"id\")");
        let err = s.run("math.beregn", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::NotAllowed), "{err}");
        assert!(err.to_string().contains("not allowed"), "{err}");

        select_all(&mut s, "exp(x), x, 0, 1001");
        let err = s.run("math.taylor", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Limit), "{err}");
        assert!(err.to_string().contains("at most 1000"), "{err}");

        select_all(&mut s, "5");
        let err = s.run("math.enhed", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Unit), "{err}");
        assert!(err.to_string().contains("no unit found"), "{err}");
    }

    #[test]
    fn trin_step_limit_error_has_solve_kind() {
        // Pure arithmetic steps run in Rust; an exponent too large to fold
        // exactly is a Solve failure through the command, not a panic or a
        // generic parse error.
        let mut s = s();
        select_all(&mut s, "2^41");
        let err = s.run("math.trin", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Solve), "{err}");
        assert!(err.to_string().contains("step this calculation exactly"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn malformed_coefficient_reply_has_internal_kind() {
        let fake = FakeMaxima::new("cmd-internal");
        let mut s = fake_session(&fake, std::time::Duration::from_secs(2));
        select_all(&mut s, "x=1");
        let err = s.run("math.trin", &json!({"var": "x"})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Internal), "{err}");
        assert!(err.to_string().contains("unexpected coefficient form"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn math_command_timeout_has_maxima_timeout_kind() {
        let fake = FakeMaxima::hanging("cmd-timeout");
        let mut s = fake_session(&fake, std::time::Duration::from_millis(600));
        select_all(&mut s, "2+2");
        let err = s.run("math.beregn", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Maxima(crate::MaximaErrorKind::Timeout)), "{err}");
        assert!(err.to_string().contains("did not answer"), "{err}");
        assert!(err.to_string().contains("Could not calculate"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn math_command_cancellation_has_maxima_cancelled_kind() {
        let fake = FakeMaxima::hanging("cmd-cancel");
        let service = fake.service(std::time::Duration::from_secs(5));
        let canceller = service.clone();
        let mut s = s();
        s.maxima = service;
        select_all(&mut s, "2+2");
        let handle = std::thread::spawn(move || s.run("math.beregn", &json!({})));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !fake.started_path().exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(fake.started_path().exists(), "the fake Maxima did not reach the blocking request");
        canceller.cancel();
        let err = handle.join().expect("worker thread").unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Maxima(crate::MaximaErrorKind::Cancelled)), "{err}");
        assert!(err.to_string().contains("cancelled"), "{err}");
        assert!(err.to_string().contains("Could not calculate"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn math_command_output_flood_has_maxima_output_kind() {
        let fake = FakeMaxima::flooding("cmd-flood");
        let mut s = fake_session(&fake, std::time::Duration::from_secs(5));
        select_all(&mut s, "2+2");
        let err = s.run("math.beregn", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Maxima(crate::MaximaErrorKind::OutputTooLarge)), "{err}");
        assert!(err.to_string().contains("too much output"), "{err}");
        assert!(err.to_string().contains("Could not calculate"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn math_command_evaluation_failure_has_maxima_evaluation_kind() {
        let fake = FakeMaxima::failing("cmd-eval");
        let mut s = fake_session(&fake, std::time::Duration::from_secs(2));
        select_all(&mut s, "2+2");
        let err = s.run("math.beregn", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Maxima(crate::MaximaErrorKind::Evaluation)), "{err}");
        assert!(err.to_string().contains("Maxima gave no result"), "{err}");
        assert!(err.to_string().contains("Could not calculate"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn math_command_process_failure_has_maxima_process_kind() {
        let fake = FakeMaxima::crashing("cmd-process");
        let mut s = fake_session(&fake, std::time::Duration::from_secs(2));
        select_all(&mut s, "2+2");
        let err = s.run("math.beregn", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Maxima(crate::MaximaErrorKind::Process)), "{err}");
        assert!(err.to_string().contains("fake Maxima crashed"), "{err}");
        assert!(err.to_string().contains("Could not calculate"), "{err}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn math_command_missing_maxima_has_not_available_kind() {
        let mut s = s();
        s.maxima = crate::maxima::MaximaService::with_executable("/nonexistent/wordcraft-math-command-test");
        select_all(&mut s, "2+2");
        let err = s.run("math.beregn", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Maxima(crate::MaximaErrorKind::NotAvailable)), "{err}");
        assert!(err.to_string().contains("cannot start Maxima"), "{err}");
        assert!(err.to_string().contains("Could not calculate"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn unit_conversion_evaluation_failure_has_unit_kind() {
        let fake = FakeMaxima::failing("cmd-unit");
        let mut s = fake_session(&fake, std::time::Duration::from_secs(2));
        select_all(&mut s, "5 km to m");
        let err = s.run("math.enhed", &json!({})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Unit), "{err}");
        assert!(err.to_string().contains("Could not convert units"), "{err}");
        assert!(err.to_string().contains("Maxima gave no result"), "{err}");
    }

    #[test]
    fn unit_conversion_errors_map_to_unit_kind() {
        let evaluation = unit_error(MaximaError::evaluation("Maxima error: bad unit"));
        assert_eq!(evaluation.kind(), crate::MathErrorKind::Unit);
        assert!(evaluation.to_string().contains("Could not convert units: Maxima error: bad unit"));

        let timeout = unit_error(MaximaError::timeout("slow"));
        assert_eq!(timeout.kind(), crate::MathErrorKind::Maxima(crate::MaximaErrorKind::Timeout));
        assert!(timeout.to_string().contains("Could not convert units: slow"));
    }

    #[test]
    fn maxima_wrapper_keeps_the_service_error_kind() {
        // The size gate runs before any process starts, so this needs no Maxima.
        let cmd = "1".repeat(crate::maxima::MAX_MAXIMA_BATCH_BYTES);
        let mut s = s();
        let err = s.run("math.maxima", &json!({"cmd": cmd})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Maxima(crate::MaximaErrorKind::InputTooLarge)), "{err}");
        assert!(err.to_string().contains("Maxima error"), "{err}");
        assert!(err.to_string().contains("longer than"), "{err}");
    }

    #[test]
    #[ignore]
    fn huge_batch_over_the_arg_limit_runs() {
        // Two near-limit definitions push the batch past Linux's 128 KiB
        // MAX_ARG_STRLEN (and far past the Windows command line limit):
        // the transport must hand it to Maxima via stdin instead of
        // failing with E2BIG, which used to read as "Maxima is missing".
        let body = format!("x{}", " + 1".repeat(16_380));
        let mut s = s();
        s.math_defs = vec![format!("zz_big_a(x) := {body}"), format!("zz_big_b(x) := {body}")];
        let d = defs(&s);
        assert_eq!(d.len(), 2, "definitions must still validate");
        let total: usize = d.iter().map(|x| x.len() + 1).sum();
        assert!(total > 128 * 1024 - 200, "the test batch must cross the argv limit: {total} bytes");
        let r = s.maxima.batch(&base_prelude(), &d, "zz_big_a(1)+zz_big_b(1)").unwrap();
        assert_eq!(r.trim(), "32762");
    }

    #[test]
    #[cfg(unix)]
    #[ignore]
    fn memory_hungry_expression_fails_fast() {
        // ulimit -v must turn `2^2^40` into a quick, contained failure
        // instead of an OOM kill (or a 30 s hang) of the test machine.
        // Skip where the shell cannot cap the address space.
        let limit = crate::maxima::MAXIMA_MEMORY_LIMIT_KIB;
        let capped = std::process::Command::new("sh").args(["-c", &format!("ulimit -v {limit}")]).status().is_ok_and(|s| s.success());
        if !capped {
            eprintln!("skipping: this shell has no working `ulimit -v`");
            return;
        }
        let started = std::time::Instant::now();
        let err = crate::maxima::MaximaService::new().batch(&base_prelude(), &[], "2^2^40").unwrap_err();
        let took = started.elapsed();
        // The 30 s timeout is only the fallback: a capped Maxima gives up
        // much earlier. ECL prints the memory error on stdout, so it can
        // surface as "Maxima gave no result" rather than an error line.
        assert!(took < std::time::Duration::from_secs(29), "took {took:?}: {err}");
        assert!(
            err.message().to_lowercase().contains("memory") || err.message().contains("Maxima error") || err.message().contains("gave no result"),
            "{err}"
        );
    }

    #[test]
    fn maxima_version_reads_common_output() {
        assert_eq!(maxima_version("Maxima version: 5.47.0\n"), Some("5.47.0".to_string()));
        assert_eq!(maxima_version("Maxima 5.49.0 https://maxima.sourceforge.io\n"), Some("5.49.0".to_string()));
        assert_eq!(maxima_version("not maxima"), None);
    }

    #[test]
    fn maxima_installation_reports_path_state() {
        let installation = maxima_installation();
        if maxima_available() {
            assert!(installation.executable.is_some());
            assert!(!installation.detail.is_empty());
        } else {
            assert!(installation.executable.is_none());
            assert!(installation.detail.contains("not found") || installation.detail.contains("unavailable"));
        }
    }

    #[test]
    fn calc_chars_parse_directly_from_unicode() {
        let maxima = |source: &str| to_maxima(&parse_raw_checked(source, &[]).expect(source));
        assert_eq!(maxima("a−b"), "a - b");
        assert_eq!(maxima("a×b÷c"), "a*b/c");
        assert_eq!(maxima("π"), "%pi");
        assert_eq!(maxima("a≤b"), "a <= b");
        assert_eq!(maxima("a≥b"), "a >= b");
        assert_eq!(maxima("a≠b"), "a # b");
        assert_eq!(maxima("√9"), "sqrt(9)");
        assert_eq!(maxima("√(x+1)"), "sqrt(x + 1)");
        assert_eq!(maxima("∛8"), "8^(1/3)");
        assert_eq!(maxima("∜(x+1)"), "(x + 1)^(1/4)");
        assert_eq!(maxima("x²"), "x^2");
        assert_eq!(maxima("90°"), "90*%pi/180");
        assert_eq!(maxima("90 °"), "90*%pi/180");
        assert_eq!(maxima("x²³"), "x^23");
        assert_eq!(maxima("√2.5"), "sqrt(2.5)");
        assert_eq!(maxima("∛2.5"), "2.5^(1/3)");
        assert_eq!(maxima("∞"), "inf");
        assert_eq!(maxima("2+2"), "2 + 2");
    }

    #[test]
    #[ignore]
    fn roots_and_degrees_compute() {
        let mut s = s();
        select_all(&mut s, "√9");
        run(&mut s, "math.beregn", json!({}));
        assert_eq!(text(&s), "√9 = 3");
        select_all(&mut s, "∛8");
        run(&mut s, "math.beregn", json!({}));
        assert!(text(&s).contains('='));
    }

    #[test]
    fn answer_dots_replaces_star() {
        assert_eq!(answer_dots("(x-1)*(x+1)"), "(x-1)⋅(x+1)");
        assert_eq!(answer_dots("$${x}$$"), "$${x}$$");
    }

    #[test]
    fn answer_dots_drops_one_factors_and_lone_minus_parentheses() {
        assert_eq!(answer_dots("-(1*sqrt(a))"), "-sqrt(a)");
        assert_eq!(answer_dots("1*x^2"), "x^2");
        assert_eq!(answer_dots("-(a*x^2)-1*b*x"), "-(a⋅x^2)-b⋅x");
        // Names, digits, powers and products keep their factors and parentheses.
        assert_eq!(answer_dots("a1*x"), "a1⋅x");
        assert_eq!(answer_dots("11*x"), "11⋅x");
        assert_eq!(answer_dots("x^1*y"), "x^1⋅y");
        assert_eq!(answer_dots("-(a+b)"), "-(a+b)");
        assert_eq!(answer_dots("-(a*b)"), "-(a⋅b)");
        assert_eq!(answer_dots("-(x^2)"), "-(x^2)");
        // A function call is one atom, even with a sum inside its own parentheses.
        assert_eq!(answer_dots("-(sqrt(x+1))"), "-sqrt(x+1)");
        assert_eq!(answer_dots("-(1*(x+1))"), "-(x+1)");
        // Nested lone atoms unwrap too: float(solve(...)) gives -(sqrt(-(a))).
        assert_eq!(answer_dots("-(sqrt(-(a)))"), "-sqrt(-a)");
        assert_eq!(answer_dots("sqrt(-(a))"), "sqrt(-a)");
        assert_eq!(answer_dots("-(a-(b))"), "-(a-b)");
    }

    #[test]
    fn exact_decimal_toggle_flips_flag() {
        let mut s = s();
        assert!(!s.math_decimal);
        run(&mut s, "math.decimal", json!({}));
        assert!(s.math_decimal);
        run(&mut s, "math.exakt", json!({}));
        assert!(!s.math_decimal);
    }

    #[test]
    fn forrige_errors_without_result() {
        let mut s = s();
        let err = s.run("math.forrige", &json!({})).unwrap_err();
        assert!(err.to_string().contains("No previous result"));
    }

    #[test]
    fn define_stores_constant_with_colon() {
        let mut s = s();
        select_all(&mut s, "g := 9.82");
        run(&mut s, "math.define", json!({}));
        assert_eq!(s.math_defs, vec!["g : 9.82".to_string()]);
        select_all(&mut s, "f(x) := x^2");
        run(&mut s, "math.define", json!({}));
        assert_eq!(s.math_defs.len(), 2);
        run(&mut s, "math.undefine", json!({"name": "g"}));
        assert_eq!(s.math_defs.len(), 1);
    }

    #[test]
    fn old_green_answer_is_stripped_on_rerun() {
        let mut s = s();
        run(&mut s, "text.insert", json!({"text": "2+2*3 = 8", "raw": true}));
        // Paint " = 8" green like apply_result does.
        run(&mut s, "caret.set", json!({"pos": {"block": 0, "off": 5}}));
        run(&mut s, "caret.set", json!({"pos": {"block": 0, "off": 9}, "extend": true}));
        run(&mut s, "format.set", json!({"props": {"color": "00B050"}}));
        run(&mut s, "select.all", json!({}));
        let (input, target) = math_input(&mut s).unwrap();
        assert_eq!(input, "2+2*3");
        assert!(matches!(target, Target::Doc(None)));
        // Selection untouched: the whole range (incl. old answer) is replaced.
        assert_eq!(s.sel.focus.off, 9);
    }

    #[test]
    fn math_input_reads_in_equation_highlight() {
        let mut s = s();
        run(&mut s, "insert.equation", json!({}));
        run(&mut s, "equation.type", json!({"text": "2+2"}));
        run(&mut s, "equation.move", json!({"dir": "left", "extend": true}));
        run(&mut s, "equation.move", json!({"dir": "left", "extend": true}));
        let (input, target) = math_input(&mut s).unwrap();
        assert_eq!(input, "+2");
        assert!(matches!(target, Target::Math));
    }

    #[test]
    #[ignore]
    fn multi_var_opens_picker_not_x() {
        // AST free-variable analysis finds x and y before any Maxima solve.
        let mut s = s();
        select_all(&mut s, "x+y=3");
        run(&mut s, "math.isoler", json!({}));
        assert_eq!(s.ui_requests.len(), 1);
        assert!(s.ui_requests[0].get("open").and_then(Value::as_str) == Some("mathVarPicker"));
    }

    #[test]
    #[ignore]
    fn unicode_quadratic_solves_both_branches() {
        let mut s = s();
        select_all(&mut s, "x^2-4=0");
        run(&mut s, "math.isoler", json!({}));
        assert!(text(&s).contains("[x = -2,x = 2]") || text(&s).contains("[x=-2,x=2]"));
    }

    #[test]
    #[ignore]
    fn implicit_mult_solves() {
        let mut s = s();
        select_all(&mut s, "3x+5=7");
        run(&mut s, "math.isoler", json!({}));
        assert!(text(&s).contains("x =") || text(&s).contains("x="));
    }

    #[test]
    #[ignore]
    fn four_vars_pushes_dialog() {
        let mut s = s();
        select_all(&mut s, "x=(-b+sqrt(b^2-4*a*c))/2*a");
        run(&mut s, "math.isoler", json!({}));
        assert_eq!(s.ui_requests.len(), 1);
        // simulate dialog choice y... here x
        run(&mut s, "math.isoler", json!({"var": "x"}));
        assert!(text(&s).contains("[x ="));
    }

    #[test]
    #[ignore]
    fn isolate_quadratic_formula_for_c_answers_sign_question() {
        // c sits under the root, so Maxima asks whether 2*a*x+b is positive,
        // negative or zero; without an answer the app waited for the timeout.
        let mut session = s();
        select_all(&mut session, "x = (-b ± sqrt(b^2-4ac))/(2a)");
        let started = std::time::Instant::now();
        run(&mut session, "math.isoler", json!({"var": "c"}));
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "isolate took {:?}", started.elapsed());
        let out = text(&session);
        assert!(out.contains("c = -") && out.contains("x^2"), "got {out}");
        assert!(!out.contains(" eller "), "the two ± branches give the same answer once: {out}");
        // Solve asks the same sign question and also shows the shared answer once.
        let mut solve = s();
        select_all(&mut solve, "x = (-b ± sqrt(b^2-4ac))/(2a)");
        let started = std::time::Instant::now();
        run(&mut solve, "math.solve", json!({"var": "c"}));
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "solve took {:?}", started.elapsed());
        let out = text(&solve);
        assert_eq!(out.matches("c =").count(), 1, "got {out}");
    }

    #[test]
    #[ignore]
    fn non_solver_question_stops_at_once() {
        // Outside solve, a question from Maxima used to wait for the timeout.
        let mut limit = s();
        let long = "a".repeat(80);
        select_all(&mut limit, &format!("x^{long}, x, 0"));
        let started = std::time::Instant::now();
        let err = limit.run("math.graense", &json!({})).unwrap_err();
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "limit took {:?}", started.elapsed());
        let msg = err.to_string();
        assert!(msg.contains("Antagelse nødvendig: Is ") && msg.contains("positive, negative or zero?"), "{msg}");
        let mut integrate = s();
        select_all(&mut integrate, "x^n");
        let started = std::time::Instant::now();
        let err = integrate.run("math.integrate", &json!({"var": "x"})).unwrap_err();
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "integrate took {:?}", started.elapsed());
        assert!(err.to_string().contains("Is n equal to -1?"), "{err}");
    }

    #[test]
    #[ignore]
    fn solvenum_answers_symbolic_and_numeric_equations() {
        // With SolveReal installed, nsolve refused equations with another
        // symbol and returned the equation unchanged; the answer is now a
        // floated real solve. Redundant 1⋅ factors from float are gone too.
        let mut symbolic = s();
        select_all(&mut symbolic, "x^2 = a");
        run(&mut symbolic, "math.solvenum", json!({"var": "x"}));
        let out = text(&symbolic);
        let ans = out.strip_prefix("x^2 = a = ").unwrap_or("");
        assert!(ans.contains("x = -sqrt(a)") && ans.contains("x = sqrt(a)"), "got {out}");
        assert!(!out.contains("1⋅"), "redundant one factor: {out}");

        let mut two_vars = s();
        select_all(&mut two_vars, "x^2 + y = 1");
        run(&mut two_vars, "math.solvenum", json!({"var": "y"}));
        let out = text(&two_vars);
        let ans = out.strip_prefix("x^2 + y = 1 = ").unwrap_or("");
        assert!(ans.contains("y = 1") && ans.contains("x^2"), "got {out}");
        assert!(!ans.contains("x^2 + y = 1"), "the equation was echoed: {out}");

        let mut quadratic = s();
        select_all(&mut quadratic, "x^2 = 4");
        run(&mut quadratic, "math.solvenum", json!({}));
        let out = text(&quadratic);
        assert!(out.contains("x = -2") && out.contains("x = 2"), "got {out}");

        let mut none = s();
        select_all(&mut none, "x^2 = -1");
        run(&mut none, "math.solvenum", json!({}));
        assert!(text(&none).contains("ingen reel løsning"), "got {}", text(&none));

        // Without SolveReal the pure-Rust fallback solves cos(x) = x;
        // with SolveReal nsolve does. Both must give the same fixed point.
        let mut cosine = s();
        select_all(&mut cosine, "cos(x) = x");
        run(&mut cosine, "math.solvenum", json!({"var": "x"}));
        let out = text(&cosine);
        assert!(out.contains("0,739"), "got {out}");
    }

    #[test]
    #[ignore]
    fn solvenum_rust_fallback_finds_multiple_roots_and_uses_bounds() {
        if solvereal_path().is_some() {
            return;
        }
        // Polynomial with three roots: the fallback searches [-10, 10].
        let mut cubic = s();
        select_all(&mut cubic, "x^3-x=0");
        run(&mut cubic, "math.solvenum", json!({"var": "x"}));
        let out = text(&cubic);
        for r in ["x = -1", "x = 0", "x = 1"] {
            assert!(out.contains(r), "{r} missing: {out}");
        }
        // Interval restricts the search: sin(x) = 0 on [1, 7] has pi and 2pi.
        let mut interval = s();
        select_all(&mut interval, "sin(x)=0");
        run(&mut interval, "math.solvenum", json!({"var": "x", "from": 1, "to": 7}));
        let out = text(&interval);
        assert!(out.contains("x = 3,141") && out.contains("x = 6,283"), "got {out}");
        // Guess picks the root nearest to the start value.
        let mut guess = s();
        select_all(&mut guess, "x^2=4");
        run(&mut guess, "math.solvenum", json!({"var": "x", "guess": -3}));
        let out = text(&guess);
        assert!(out.contains("x = -2") && !out.contains("x = 2"), "got {out}");
        // Clear error when the fallback finds no root in the interval.
        let mut missing = s();
        select_all(&mut missing, "cos(x)=x");
        let err = missing.run("math.solvenum", &json!({"var": "x", "from": 2, "to": 3})).unwrap_err();
        assert!(err.to_string().contains("Found no real root"), "{err}");
    }

    #[test]
    #[ignore]
    fn printed_question_is_not_a_maxima_prompt() {
        // Raw output that starts with "Is " and ends with "?" has no blank
        // line after it and must not be taken for an interactive prompt.
        let mut session = s();
        let result = session.run("math.maxima", &json!({"cmd": "print(\"Is 2+2 = 4?\")"}));
        assert!(result.is_ok(), "printed Is-text was taken for a prompt: {result:?}");
    }

    #[test]
    #[ignore]
    fn solvers_answer_two_way_sign_question() {
        // 1/sqrt(x) = a asks "Is a positive or negative?"; zero does not
        // answer that form, pos does.
        for cmd in ["math.isoler", "math.solve", "math.solvenum"] {
            let mut s = s();
            select_all(&mut s, "1/sqrt(x)=a");
            let started = std::time::Instant::now();
            run(&mut s, cmd, json!({"var": "x"}));
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "{cmd} took {:?}", started.elapsed());
            let out = text(&s);
            assert!(out.contains("x = 1/a^2"), "{cmd}: {out}");
        }
    }

    #[test]
    #[ignore]
    fn school_euler_e_and_ln_work_in_commands() {
        let mut calc = s();
        select_all(&mut calc, "ln(e)");
        run(&mut calc, "math.beregn", json!({}));
        assert_eq!(text(&calc), "ln(e) = 1");

        let mut diff = s();
        select_all(&mut diff, "ln(x)");
        run(&mut diff, "math.diff", json!({}));
        assert_eq!(text(&diff), "ln(x) = 1/x");

        let mut log10 = s();
        select_all(&mut log10, "log(10)");
        run(&mut log10, "math.beregn", json!({}));
        assert_eq!(text(&log10), "log(10) = 1");

        let mut log2 = s();
        select_all(&mut log2, "log(8,2)");
        run(&mut log2, "math.beregn", json!({}));
        let out = text(&log2);
        let answer = out.split_once(" = ").map(|(_, a)| a).unwrap_or("");
        assert!(answer.contains("ln(8)/ln(2)") && !answer.contains("log("), "got {out}");

        let mut solve = s();
        select_all(&mut solve, "e^x=2");
        run(&mut solve, "math.solve", json!({}));
        let out = text(&solve);
        assert!(out.contains("x = ln(2)") && !out.contains("log("), "got {out}");

        let mut num = s();
        select_all(&mut num, "e^x=2");
        run(&mut num, "math.solvenum", json!({}));
        let out = text(&num);
        assert!(out.contains("0,693147"), "got {out}");
        assert!(!out.contains("log(e)"), "Euler e leaked as a symbol: {out}");
    }

    #[test]
    #[ignore]
    fn raw_maxima_selection_keeps_natural_log() {
        // `math.maxima` on a document selection is raw Maxima syntax, so
        // `log(%e)` stays the natural log and does not become base-10.
        let mut selection = s();
        select_all(&mut selection, "log(%e)");
        run(&mut selection, "math.maxima", json!({}));
        assert!(text(&selection).ends_with("= 1"), "got {}", text(&selection));
    }

    #[test]
    #[ignore]
    fn solve_simplifies_logarithm_answers() {
        // Exponential equations come back simplified: 2^x=8 → x = 3 instead
        // of ln(8)/ln(2).
        for cmd in ["math.solve", "math.isoler", "math.beregn", "math.solvenum"] {
            let mut session = s();
            select_all(&mut session, "2^x=8");
            run(&mut session, cmd, json!({}));
            let out = text(&session);
            assert!(out.ends_with("[x = 3]"), "{cmd}: {out}");
            assert!(!out.contains("log("), "{cmd}: {out}");
        }
        // An answer that does not simplify keeps the readable log form.
        let mut ten = s();
        select_all(&mut ten, "2^x=10");
        run(&mut ten, "math.solve", json!({}));
        assert!(text(&ten).contains("x = ln(10)/ln(2)"), "got {}", text(&ten));

        let mut shifted = s();
        select_all(&mut shifted, "2^(x+1)=8");
        run(&mut shifted, "math.solve", json!({}));
        assert!(text(&shifted).contains("x = 2"), "got {}", text(&shifted));

        let mut quad = s();
        select_all(&mut quad, "x^2=9");
        run(&mut quad, "math.solve", json!({}));
        let out = text(&quad);
        assert!(out.contains("x = -3") && out.contains("x = 3"), "got {out}");

        // A restated equation is still an error.
        let mut restated = s();
        select_all(&mut restated, "cos(x)=x");
        let err = restated.run("math.solve", &json!({"var": "x"})).unwrap_err();
        assert!(err.to_string().contains("only restated the equation"), "got {err}");
    }

    #[test]
    #[ignore]
    fn non_isolated_equations_are_not_shown_as_answers() {
        // Maxima echoes sqrt(x) = -1 as [sqrt(x) = -1] and 1/sqrt(x) = -2
        // as [sqrt(x) = -(1/2)]; the solved variable is not isolated, so
        // neither is a solution.
        for eq in ["sqrt(x)=-1", "1/sqrt(x)=-2"] {
            let mut solve = s();
            select_all(&mut solve, eq);
            let err = solve.run("math.solve", &json!({"var": "x"})).unwrap_err();
            assert!(err.to_string().contains("only restated the equation"), "{eq}: {err}");
        }
        // A mixed list keeps the resolved root and drops the echoed part:
        // x^(2/3) = 4 comes back as x = 8 plus an unresolved x^(1/3) = -2.
        let mut mixed = s();
        select_all(&mut mixed, "x^(2/3)=4");
        run(&mut mixed, "math.solve", json!({"var": "x"}));
        let out = text(&mixed);
        assert!(out.contains("x = 8") && !out.contains("x^(1/3)"), "got {out}");
        let mut mixed_iso = s();
        select_all(&mut mixed_iso, "x^(2/3)=4");
        run(&mut mixed_iso, "math.isoler", json!({"var": "x"}));
        let out = text(&mixed_iso);
        assert!(out.contains("x = 8") && !out.contains("x^(1/3)"), "got {out}");
        // An identity equation isolates nothing; a bare `all` must not leak
        // into the document as an answer in either mode.
        for ident in ["0=0", "x^0=1"] {
            let mut identity = s();
            select_all(&mut identity, ident);
            let err = identity.run("math.isoler", &json!({"var": "x"})).unwrap_err();
            assert!(err.to_string().contains("only restated"), "{ident}: {err}");
        }

        // Without SolveReal, real_solve verifies each root: the echoed
        // sqrt(x) = -1 fails the check and is filtered out, so every command
        // reports no real solution instead of a false answer.
        let mut isolate = s();
        select_all(&mut isolate, "sqrt(x)=-1");
        run(&mut isolate, "math.isoler", json!({"var": "x"}));
        assert!(text(&isolate).contains("ingen reel løsning"), "isolate: {}", text(&isolate));

        for cmd in ["math.beregn", "math.solvenum"] {
            let mut session = s();
            select_all(&mut session, "sqrt(x)=-1");
            run(&mut session, cmd, json!({"var": "x"}));
            assert!(text(&session).contains("ingen reel løsning"), "{cmd}: {}", text(&session));
        }

        let mut cosine = s();
        select_all(&mut cosine, "cos(x)=x");
        if solvereal_path().is_none() {
            // Without SolveReal, max solve returns x = cos(x); isolate reports
            // the echoed equation instead of showing it as a false answer.
            let err = cosine.run("math.isoler", &json!({"var": "x"})).unwrap_err();
            assert!(err.to_string().contains("only restated the equation"), "isolate: {err}");
        } else {
            run(&mut cosine, "math.isoler", json!({"var": "x"}));
            assert!(text(&cosine).contains("0,739"), "got {}", text(&cosine));
        }
    }

    #[test]
    #[ignore]
    fn exact_answers_keep_decimal_input_exact() {
        for cmd in ["math.beregn", "math.isoler"] {
            let mut linear = s();
            select_all(&mut linear, "0,5*x+0,25=1");
            run(&mut linear, cmd, json!({}));
            let out = text(&linear);
            assert!(out.contains("x = 3/2"), "{cmd}: {out}");

            let mut root = s();
            select_all(&mut root, "x^2=2.0");
            run(&mut root, cmd, json!({}));
            let out = text(&root);
            assert!(out.contains("sqrt(2)") && !out.contains("1.4142"), "{cmd}: {out}");
        }
    }

    #[test]
    #[ignore]
    fn restated_equation_is_an_error_for_solve_and_calculate() {
        let mut solve = s();
        select_all(&mut solve, "cos(x) = x");
        let err = solve.run("math.solve", &json!({"var": "x"})).unwrap_err();
        assert!(err.to_string().contains("only restated the equation"), "solve: {err}");

        let mut calc = s();
        select_all(&mut calc, "cos(x) = x");
        if solvereal_path().is_some() {
            run(&mut calc, "math.beregn", json!({"var": "x"}));
            assert!(text(&calc).contains("0,739"), "got {}", text(&calc));
        } else {
            let err = calc.run("math.beregn", &json!({"var": "x"})).unwrap_err();
            assert!(err.to_string().contains("only restated the equation"), "beregn: {err}");
        }
    }

    #[test]
    #[ignore]
    fn inequality_solves_intervals() {
        let mut s = s();
        select_all(&mut s, "x^2-4>0");
        run(&mut s, "math.isoler", json!({}));
        assert!(text(&s).contains("union") || text(&s).contains("x"));
    }

    #[test]
    #[ignore]
    fn units_in_equation_solve() {
        // Needs Maxima (SolveReal + unit packages).
        let mut s = s();
        select_all(&mut s, "s=v*t");
        run(&mut s, "math.isoler", json!({}));
        assert!(text(&s).contains("s =") || text(&s).contains("s="));
    }

    #[test]
    fn formler_queues_picker_with_groups() {
        let mut s = s();
        run(&mut s, "math.formler", json!({}));
        assert_eq!(s.ui_requests.len(), 1);
        let req = &s.ui_requests[0];
        assert!(req.get("open").and_then(Value::as_str) == Some("mathFormulaPicker"));
        let groups = req.get("groups").and_then(Value::as_array).unwrap();
        assert!(groups.len() >= 3);
    }

    #[test]
    #[ignore]
    fn system_with_commas_solves() {
        let mut s = s();
        select_all(&mut s, "x+y=3, 2*x-y=0");
        run(&mut s, "math.ligningssystem", json!({}));
        assert!(text(&s).contains("x = 1") || text(&s).contains("x=1"));
    }

    #[test]
    #[ignore]
    fn limit_with_commas_works() {
        let mut s = s();
        select_all(&mut s, "sin(x)/x, x, 0");
        run(&mut s, "math.graense", json!({}));
        assert!(text(&s).contains('='));
    }

    #[test]
    #[ignore]
    fn commands_split_decimal_commas_correctly() {
        let mut limit = s();
        select_all(&mut limit, "sin(x)/x, x, 0,5");
        run(&mut limit, "math.graense", json!({}));
        let out = text(&limit);
        assert!(out.contains("0,9588"), "limit at 0.5, got {out}");

        let mut system = s();
        select_all(&mut system, "x+y=3, x-y=0,5");
        run(&mut system, "math.ligningssystem", json!({}));
        let out = text(&system);
        assert!(out.contains("7/4") && out.contains("5/4"), "system with 0.5, got {out}");

        let mut taylor = s();
        select_all(&mut taylor, "sin(x), x, 0,5, 2");
        run(&mut taylor, "math.taylor", json!({}));
        let out = text(&taylor);
        assert!(out.contains("sin(1/2)") && out.contains("cos(1/2)") && out.contains("(x-0,5)"), "taylor at 0.5, got {out}");
    }

    #[test]
    #[ignore]
    fn determinant_works() {
        let mut s = s();
        select_all(&mut s, "matrix([1,2],[3,4])");
        run(&mut s, "math.determinant", json!({}));
        assert!(text(&s).contains("-2"));
    }

    #[test]
    #[ignore]
    fn allowlisted_matrix_functions_compute_through_beregn() {
        // End-to-end regression for split_idents: these used to be split into
        // single-letter products (e.g. `s*u*b*m*a*t*r*i*x(...)`).
        let cases = [
            // Maxima's submatrix(rows..., M, cols...) removes rows/columns.
            // The exact expression from the report keeps `submatrix` and
            // `matrix` whole; in Maxima 5.50.0 its argument order removes
            // both, hence the empty result. The documented order followed by
            // indexing gives the requested element value 1.
            ("submatrix(matrix([1,2],[3,4]),1,1)", "matrix([],[])"),
            ("submatrix(2,matrix([1,2],[3,4]),2)[1,1]", "1"),
            ("submatrix(1,matrix([1,2],[3,4]),1)", "matrix([4])"),
            ("addrow(matrix([1,2]),[3,4])", "matrix([1,2],[3,4])"),
            ("rowswap(matrix([1,2],[3,4]),1,2)", "matrix([3,4],[1,2])"),
            ("rowop(matrix([1,2],[3,4]),1,2,2)", "matrix([-5,-6],[3,4])"),
            ("coefmatrix([a*x+b*y,a*x-b*y],[x,y])", "matrix([a,b],[a,-b])"),
            ("augcoefmatrix([a*x+b*y-c,a*x-b*y-d],[x,y])", "matrix([a,b,-c],[a,-b,-d])"),
            ("mat_trace(matrix([1,2],[3,4]))", "5"),
        ];
        for (input, result) in cases {
            let mut s = s();
            select_all(&mut s, input);
            run(&mut s, "math.beregn", json!({}));
            assert_eq!(text(&s), format!("{input} = {result}"));
        }
    }

    #[test]
    #[ignore]
    fn digit_ending_allowlisted_function_computes_through_beregn() {
        // Regression for insert_mult: `atan2` ends in a digit but is a name,
        // not a number followed by a parenthesised factor.
        let mut s = s();
        select_all(&mut s, "atan2(1,1)");
        run(&mut s, "math.beregn", json!({}));
        assert_eq!(text(&s), "atan2(1,1) = π/4");
    }

    #[test]
    fn ask_var_queues_picker_request() {
        let mut s = s();
        let _ = ask_var(&mut s, "math.isoler", vec!["x".to_string(), "y".to_string()]);
        assert_eq!(s.ui_requests.len(), 1);
        assert!(s.ui_requests[0].get("open").and_then(Value::as_str) == Some("mathVarPicker"));
        assert!(s.status.contains("Pick a variable"));
    }

    #[test]
    fn equation_object_selection_stays_equation() {
        let mut s = s();
        run(&mut s, "insert.equation", json!({"linear": "2+2*3"}));
        // Select exactly the equation object (3 bytes).
        run(&mut s, "caret.set", json!({"pos": {"block": 0, "off": 0}}));
        run(&mut s, "caret.set", json!({"pos": {"block": 0, "off": 3}, "extend": true}));
        let (input, target) = math_input(&mut s).unwrap();
        assert_eq!(input, "2+2*3");
        assert!(matches!(target, Target::Doc(Some(_))));
    }

    #[test]
    #[ignore]
    fn rerun_after_real_beregn_updates() {
        let mut s = s();
        select_all(&mut s, "2+2*3");
        run(&mut s, "math.beregn", json!({}));
        assert_eq!(text(&s), "2+2*3 = 8");
        run(&mut s, "select.all", json!({}));
        let (input, _) = math_input(&mut s).unwrap();
        assert_eq!(input, "2+2*3");
        run(&mut s, "math.beregn", json!({}));
        assert_eq!(text(&s), "2+2*3 = 8");
    }

    // User edits the equation after an answer, then re-runs: the old
    // green answer is replaced, never stacked. Needs Maxima (ignored).
    #[test]
    fn steps_text_is_deterministic() {
        // Numbers come verbatim from Maxima; sign folding is Rust-only.
        let (steps, last) = linear_steps_text("2x+1=5", "x", "2", "-4", "2");
        assert_eq!(steps, "2x+1=5\n   Flyt medlemer: 2⋅x = -4\n   Isolér x: x = -4/2\n   x = 2");
        assert_eq!(last, "   x = 2");
        // m = 1: the redundant isolate line is dropped.
        let (steps, _) = linear_steps_text("x-3=0", "x", "1", "3", "3");
        assert_eq!(steps, "x-3=0\n   Flyt medlemer: 1⋅x = 3\n   x = 3");
    }

    #[test]
    fn quad_steps_text_covers_all_discriminant_signs() {
        let two = quad_steps_text("x^2-5x+6=0", "x", "1", "-5", "6", "1", &["2".into(), "3".into()]);
        assert!(two.contains("x^2 + (-5)⋅x + 6 = 0"), "{two}");
        assert!(two.contains("d = ((-5))^2 − 4⋅(6) = 1"), "{two}");
        assert!(two.contains("(−((-5)) ± √(1))/2"), "{two}");
        assert!(two.contains("x = 2 eller x = 3"), "{two}");
        let one = quad_steps_text("x^2+4x+4=0", "x", "1", "4", "4", "0", &["-2".into()]);
        assert!(one.contains("Dobbeltrod: x = −(4)/2"), "{one}");
        assert!(one.contains("x = -2"), "{one}");
        let none = quad_steps_text("x^2+1=0", "x", "1", "0", "1", "-4", &[]);
        assert!(none.contains("d < 0: ingen reelle løsninger"), "{none}");
        let bare = quad_steps_text("x^2-9=0", "x", "1", "0", "-9", "36", &["3".into(), "-3".into()]);
        assert!(bare.contains("x^2 + (-9) = 0"), "{bare}");
    }

    #[test]
    fn answer_roots_splits_solver_output() {
        assert_eq!(answer_roots("x", "[x = 2]"), Some(vec!["2".to_string()]));
        assert_eq!(answer_roots("x", "[x = 2,x = -3]"), Some(vec!["2".to_string(), "-3".to_string()]));
        assert_eq!(answer_roots("x", "[]"), Some(Vec::new()));
        // A foreign-free variable in the answer (or a malformed form) is not ours.
        assert_eq!(answer_roots("x", "[y = 2]"), None);
        assert_eq!(answer_roots("x", "garbage"), None);
    }

    #[test]
    fn answer_restates_var_flags_an_equation_echoed_as_answer() {
        assert!(answer_restates_var("x", "[x = cos(x)]"));
        assert!(answer_restates_var("y", "[y = y^2 - 1]"));
        assert!(!answer_restates_var("x", "[]"));
        assert!(!answer_restates_var("x", "[x = 2,x = -3]"));
        assert!(!answer_restates_var("x", "[x = 1/a^2]"));
        assert!(!answer_restates_var("x", "[x = x1 + 2]"));
        assert!(!answer_restates_var("e", "[e = %e]"));
        assert!(answer_restates_var("x", "[x = %e^x]"));
        assert!(answer_restates_var("x", "[sqrt(x) = -1]"));
        assert!(answer_restates_var("x", "[sqrt(x) = -(1/2)]"));
        assert!(answer_restates_var("x", "[x^2 = 4]"));
        assert!(!answer_restates_var("x", "[x <= -2,x >= 2]"));
        assert!(!answer_restates_var("x", "garbage"));
        assert!(!answer_restates_var("x", "[x = 8,x^(1/3) = -2]"));
    }

    #[test]
    fn filtered_answers_keep_resolved_roots_and_drop_echoes() {
        let kept = |f: FilteredAnswer| match f {
            FilteredAnswer::Kept(s) => s,
            FilteredAnswer::Restated => panic!("answer was treated as restated"),
        };
        assert_eq!(kept(filter_resolved("x", "[x = 8,x^(1/3) = -2]")), "[x = 8]");
        assert!(matches!(filter_resolved("x", "[sqrt(x) = -1]"), FilteredAnswer::Restated));
        assert_eq!(kept(filter_resolved("x", "[]")), "[]");
        assert_eq!(kept(filter_resolved("x", "%union([x < -2],[x > 2])")), "%union([x < -2],[x > 2])");
        assert!(matches!(filter_resolved("x", "all"), FilteredAnswer::Restated));
        assert!(matches!(filter_resolved("x", "[all]"), FilteredAnswer::Restated));
    }

    #[test]
    fn history_push_dedupes_and_caps() {
        let mut s = s();
        push_math_history(&mut s, "8");
        push_math_history(&mut s, "8");
        assert_eq!(s.math_history, vec!["8".to_string()]);
        for i in 0..(MATH_HISTORY_CAP as i32 + 10) {
            push_math_history(&mut s, &i.to_string());
        }
        assert_eq!(s.math_history.len(), MATH_HISTORY_CAP);
        assert_eq!(s.math_history.first().map(String::as_str), Some("59"));
    }

    #[test]
    fn historik_errors_without_result() {
        let mut s = s();
        let err = s.run("math.historik", &json!({})).unwrap_err();
        assert!(err.to_string().contains("No previous result"));
    }

    #[test]
    fn historik_queues_picker_request() {
        let mut s = s();
        push_math_history(&mut s, "8");
        push_math_history(&mut s, "10");
        let _ = s.run("math.historik", &json!({}));
        assert_eq!(s.ui_requests.len(), 1);
        let req = &s.ui_requests[0];
        assert!(req.get("open").and_then(Value::as_str) == Some("mathHistoryPicker"));
        let items = req.get("items").and_then(Value::as_array).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].get("text").and_then(Value::as_str), Some("10"));
    }

    #[test]
    fn inserthistorik_puts_the_result_in_the_doc() {
        let mut s = s();
        run(&mut s, "text.insert", json!({"text": "5*1 ", "raw": true}));
        run(&mut s, "caret.set", json!({"pos": {"block": 0, "off": 5}}));
        let _ = s.run("math.inserthistorik", &json!({"text": "8"}));
        assert_eq!(text(&s), "5*1 8");
        assert_eq!(s.math_last.as_deref(), Some("8"));
        let err = s.run("math.inserthistorik", &json!({"text": ""})).unwrap_err();
        assert!(err.to_string().contains("No history item"));
    }

    #[test]
    #[ignore]
    fn trin_shows_linear_steps() {
        let mut s = s();
        select_all(&mut s, "2x+1=5");
        run(&mut s, "math.trin", json!({}));
        let t = text(&s);
        assert!(t.contains("x = 2"), "got {t}");
        assert!(t.contains("Flyt medlemer"), "got {t}");
    }

    #[test]
    #[ignore]
    fn trin_shows_quadratic_steps_and_both_roots() {
        let mut s = s();
        select_all(&mut s, "x^2-5x+6=0");
        run(&mut s, "math.trin", json!({}));
        let t = text(&s);
        assert!(t.contains("d = "), "got {t}");
        // Root order is the CAS's; both must appear on the final line.
        assert!(t.contains("x = 2"), "got {t}");
        assert!(t.contains("x = 3"), "got {t}");
    }

    #[test]
    #[ignore]
    fn trin_reports_no_real_solution_on_negative_discriminant() {
        let mut s = s();
        select_all(&mut s, "x^2+1=0");
        run(&mut s, "math.trin", json!({}));
        let t = text(&s);
        assert!(t.contains("ingen reelle løsninger"), "got {t}");
    }

    #[test]
    fn old_math_tab_picks_up_new_commands_exactly_once() {
        use wordcraft_doc::Document;
        let mut s = Session::new(Document::new());
        // An old saved layout: a Math tab with only the old Calculate
        // group, tagged with version 1 (pre-trin).
        let reg = crate::cmd::registry();
        assert!(s.ribbon.new_tab(Some("Math"), Some("View")).is_ok());
        let _ = s.ribbon.new_group("Math", Some("Calculate"));
        let _ = s.ribbon.add(&reg, "Math", "Calculate", "math.beregn", None);
        s.ribbon.math_layout_version = 1;

        ensure_wordmat_tab(&mut s);
        let calc = |s: &Session| {
            s.ribbon.tabs.iter().find(|t| t.name == "Math").unwrap().groups.iter().find(|g| g.name == "Calculate").unwrap().commands.clone()
        };
        let cmds = calc(&s);
        assert!(cmds.contains(&"math.beregn".to_string()), "kept old: {cmds:?}");
        assert!(cmds.contains(&"math.trin".to_string()), "picked up: {cmds:?}");
        // Missing groups (History under More) materialize as themselves.
        assert!(s.ribbon.tabs.iter().find(|t| t.name == "Math").unwrap().groups.iter().any(|g| g.name == "More"));
        assert_eq!(s.ribbon.math_layout_version, MATH_LAYOUT_VERSION);

        // After the upgrade: a deliberate removal never comes back.
        let _ = s.ribbon.remove("Math", Some("Calculate"), Some("math.trin"));
        ensure_wordmat_tab(&mut s);
        assert!(!calc(&s).contains(&"math.trin".to_string()));
        // Idempotence: no duplicates on repeated runs.
        ensure_wordmat_tab(&mut s);
        assert_eq!(calc(&s).iter().filter(|c| *c == "math.beregn").count(), 1);
    }

    #[test]
    fn arithmetic_steps_the_user_case() {
        // Ren regning: skole-trin, eksakte brøker, helt uden Maxima.
        let (steps, answer) = crate::cmd::arith_steps::arithmetic_steps("3+5⋅7/23 = 104/23", "3+5*7/23 = 104/23").unwrap().unwrap();
        assert_eq!(answer, "104/23");
        assert!(steps.starts_with("3+5⋅7/23 = 104/23\n"), "{steps}");
        assert!(steps.contains("= 3+35/23"), "{steps}");
        assert!(steps.contains("= 69/23+35/23"), "{steps}");
        assert!(steps.ends_with("= 104/23"), "{steps}");
    }

    #[test]
    fn arithmetic_steps_brackets_powers_decimals() {
        let (_, a) = crate::cmd::arith_steps::arithmetic_steps("(1+2)*(3+4) = 21", "(1+2)*(3+4) = 21").unwrap().unwrap();
        assert_eq!(a, "21");
        let (steps, _) = crate::cmd::arith_steps::arithmetic_steps("2^3+1", "2^3+1").unwrap().unwrap();
        assert!(steps.ends_with("= 9"), "{steps}");
        let (steps, a) = crate::cmd::arith_steps::arithmetic_steps("2,5+1/2", "2.5+1/2").unwrap().unwrap();
        assert_eq!(a, "3");
        // Same denominator already: no conversion step needed.
        assert_eq!(steps, "2,5+1/2\n   = 3");
        // Different denominators: the common-denominator step shows.
        let (steps, a) = crate::cmd::arith_steps::arithmetic_steps("2,5+1/3", "2.5+1/3").unwrap().unwrap();
        assert_eq!(a, "17/6");
        assert!(steps.contains("= 15/6+2/6"), "{steps}");
        assert!(steps.ends_with("= 17/6"), "{steps}");
    }

    #[test]
    fn arithmetic_steps_reject_wrong_trailing_answer() {
        let err = crate::cmd::arith_steps::arithmetic_steps("3+5*7/23 = 999", "3+5*7/23 = 999").unwrap_err();
        assert!(err.to_string().contains("doesn't match"), "got {err}");
    }

    #[test]
    fn steps_every_line_parses_back_to_the_value() {
        // Every line of the steps must re-read to the value it claims: a
        // printed line that means something else is a wrong answer, even
        // when the final value is right.
        for raw in [
            "3+5*7/23 = 104/23",
            "1/-2 = -1/2",
            "-1/2 = -1/2",
            "1/2-1/3 = 1/6",
            "-2*-3 = 6",
            "(-2)*3 = -6",
            "2^3+1 = 9",
            "(1+2)*(3+4) = 21",
            "100/25/2 = 2",
            "5-(2-3) = 6",
            "2,5+1/2 = 3",
            "1/3+1/6 = 1/2",
            "-1/2-1/3 = -5/6",
            "2/-4 = -1/2",
            "-2/4 = -1/2",
            "1/-2*-3 = 3/2",
        ] {
            // A Danish comma is a decimal separator there, a dot here.
            let check = raw.replace(',', ".");
            let (steps, answer) = match crate::cmd::arith_steps::arithmetic_steps(raw, &check) {
                Ok(Some(v)) => v,
                Ok(None) => panic!("{raw:?} should be stepped arithmetic"),
                Err(e) => panic!("{raw:?}: {e}"),
            };
            let mut seen: Vec<&str> = vec![raw];
            seen.extend(steps.lines().skip(1).filter(|l| l.starts_with("   = ")).map(|l| l.trim_start_matches("   = ")));
            for line in &seen {
                let plain = line.replace(',', ".");
                let back = match crate::cmd::arith_steps::arithmetic_steps(&plain, &plain) {
                    Ok(Some(v)) => v.1,
                    other => panic!("{line:?} (a line of {raw:?}) did not re-read to a value: {other:?}"),
                };
                assert_eq!(back, answer, "line {line:?} of {raw:?} re-reads as {back:?}, expected {answer:?}");
            }
            let last = steps.trim_end().rsplit("= ").next().unwrap_or("").trim();
            assert_eq!(answer, last, "last line of {raw:?}");
        }
    }

    #[test]
    fn steps_keep_the_sign_on_the_number_not_the_operator() {
        // A sign that is not part of a number must be parenthesized on the
        // right: `5-(2-3)` and `5+-2` keep their grouping instead of printing
        // `5-2-3` / `5+-2` and reading back differently. The sign stays on the
        // number in `1/-2` (never `-(1/2)`).
        let (steps, answer) = crate::cmd::arith_steps::arithmetic_steps("1/-2", "1/-2").unwrap().unwrap();
        assert_eq!(answer, "-1/2");
        assert!(steps.contains("1/-2"), "{steps}");
        assert!(!steps.contains("-(1/2)"), "{steps}");
        let (steps, _) = crate::cmd::arith_steps::arithmetic_steps("5-(2-3)", "5-(2-3)").unwrap().unwrap();
        assert!(steps.contains("(2-3)"), "{steps}");
        let (steps, _) = crate::cmd::arith_steps::arithmetic_steps("5+-2", "5+-2").unwrap().unwrap();
        assert!(steps.contains("+-2") || steps.contains("(-2)"), "{steps}");
        // A leading minus is the unambiguous spelling and steps too.
        let (_, answer) = crate::cmd::arith_steps::arithmetic_steps("(-1)/2", "(-1)/2").unwrap().unwrap();
        assert_eq!(answer, "-1/2");
        let (steps, answer) = crate::cmd::arith_steps::arithmetic_steps("-1/2", "-1/2").unwrap().unwrap();
        assert_eq!(answer, "-1/2");
        assert!(steps.contains("-1/2"), "{steps}");
        // A negative product keeps its order: `(-2)*3` is not printed as
        // `-2*3` with a leading minus that changes the grouping.
        let (steps, answer) = crate::cmd::arith_steps::arithmetic_steps("(-2)*3", "(-2)*3").unwrap().unwrap();
        assert_eq!(answer, "-6");
        assert!(steps.contains("(-2)*3") || steps.contains("-6"), "{steps}");
    }

    #[test]
    fn arithmetic_steps_none_for_letters() {
        assert!(crate::cmd::arith_steps::arithmetic_steps("x+1", "x+1").unwrap().is_none());
    }

    #[test]
    fn trin_steps_pure_arithmetic_without_maxima() {
        let mut s = s();
        select_all(&mut s, "3+5⋅7/23 = 104/23");
        run(&mut s, "math.trin", json!({}));
        let t = text(&s);
        assert!(t.contains("= 3+35/23"), "got {t}");
        assert!(t.contains("= 69/23+35/23"), "got {t}");
        assert!(t.contains("= 104/23"), "got {t}");
    }

    #[test]
    fn trin_flags_a_wrong_trailing_answer() {
        let mut s = s();
        select_all(&mut s, "3+5*7/23 = 999");
        let err = s.run("math.trin", &json!({})).unwrap_err();
        assert!(err.to_string().contains("doesn't match"), "got {err}");
    }

    #[test]
    #[ignore]
    fn edit_then_rerun_replaces_old_answer() {
        let mut s = s();
        select_all(&mut s, "2+2*3");
        run(&mut s, "math.beregn", json!({}));
        assert_eq!(text(&s), "2+2*3 = 8");
        // Change 3 -> 4 like a user edit (old green answer untouched).
        run(&mut s, "caret.set", json!({"pos": {"block": 0, "off": 4}}));
        run(&mut s, "caret.set", json!({"pos": {"block": 0, "off": 5}, "extend": true}));
        run(&mut s, "text.insert", json!({"text": "4", "raw": true}));
        assert_eq!(text(&s), "2+2*4 = 8");
        run(&mut s, "select.all", json!({}));
        run(&mut s, "math.beregn", json!({}));
        assert_eq!(text(&s), "2+2*4 = 10");
    }

    #[test]
    fn phase4_calculus_validation_and_forms() {
        let mut base = s();
        select_all(&mut base, "x^2");
        let err = base.run("math.integrate", &json!({"var": "x", "from": "0"})).unwrap_err();
        assert!(err.to_string().contains("both from and to"), "{err}");

        let mut d = s();
        select_all(&mut d, "x^3");
        for bad in [json!({"order": 0}), json!({"order": 11}), json!({"order": "1.5"}), json!({"n": "x"})] {
            let err = d.run("math.diff", &bad).unwrap_err();
            assert!(err.to_string().contains("between 1 and 10"), "{bad}: {err}");
        }

        // The two dedicated calculus buttons open forms without deleting the
        // selected expression, and prefill it as the function.
        let mut form = s();
        select_all(&mut form, "x^2");
        run(&mut form, "math.bestemtintegral", json!({}));
        let req = form.ui_requests.last().expect("integral form request");
        assert_eq!(req["open"], "mathForm");
        assert_eq!(req["command"], "math.bestemtintegral");
        assert_eq!(req["fields"].as_array().map(Vec::len), Some(4));
        assert_eq!(req["fields"][0]["default"], "x^2");
        assert_eq!(text(&form), "x^2");
        run(&mut form, "math.diffn", json!({}));
        let req = form.ui_requests.last().expect("diff form request");
        assert_eq!(req["command"], "math.diffn");
        assert_eq!(req["fields"].as_array().map(Vec::len), Some(3));
        assert_eq!(req["fields"][2]["default"], "2");
        assert_eq!(text(&form), "x^2");

        // Status command works without requiring Maxima on the test machine.
        let mut st = s();
        let out = run(&mut st, "math.status", json!({}));
        assert_eq!(out["maxima"]["found"].as_bool(), Some(maxima_available()));
        assert!(out["solvereal"].as_object().is_some());
        let t = text(&st);
        assert!(t.contains("Maxima:"), "{t}");
        assert!(t.contains("SolveReal:"), "{t}");
        assert!(!st.status.is_empty());

        // Blank form submissions are errors, not silent success/form reopen.
        let mut blank = s();
        let err = blank.run("math.bestemtintegral", &json!({"function": "", "var": "x", "from": "0", "to": "1"})).unwrap_err();
        assert!(err.to_string().contains("funktion"), "{err}");
        let err = blank.run("math.diffn", &json!({"function": "", "var": "x", "order": "2"})).unwrap_err();
        assert!(err.to_string().contains("funktion"), "{err}");
        let requests = blank.ui_requests.len();
        assert_eq!(requests, 0, "blank submissions must not reopen the form");
    }

    #[test]
    fn solution_list_forrige_history_and_recalculation_roundtrip() {
        // Previous solution list inserted by Forrige survives Select all -> Beregn.
        let mut first = s();
        first.math_last = Some("[x = -2; x = 2]".to_string());
        select_all(&mut first, "x^2 = 4");
        run(&mut first, "math.forrige", json!({}));
        assert_eq!(text(&first), "[x = -2; x = 2]");
        run(&mut first, "select.all", json!({}));
        let out = run(&mut first, "math.beregn", json!({}));
        assert_eq!(out["result"], "[x = -2; x = 2]");
        assert_eq!(text(&first), "[x = -2; x = 2]");

        // Danish decimal comma plus semicolon list from history is accepted,
        // inserted unchanged, and can be recalculated without Maxima.
        let mut h = s();
        select_all(&mut h, "placeholder");
        run(&mut h, "math.inserthistorik", json!({"text": "[x = 0,739; x = -2]"}));
        assert_eq!(text(&h), "[x = 0,739; x = -2]");
        run(&mut h, "select.all", json!({}));
        let out = run(&mut h, "math.beregn", json!({}));
        assert_eq!(out["result"], "[x = 0,739; x = -2]");
        assert_eq!(text(&h), "[x = 0,739; x = -2]");
    }

    #[test]
    #[ignore]
    fn definite_integral_higher_derivative_and_forms_with_maxima() {
        let mut sel = s();
        select_all(&mut sel, "x^2");
        run(&mut sel, "math.integrate", json!({"var": "x", "from": "0", "to": "1"}));
        assert_eq!(text(&sel), "x^2 = 1/3");

        let mut hi = s();
        select_all(&mut hi, "x^3");
        run(&mut hi, "math.diff", json!({"var": "x", "order": 2}));
        assert_eq!(text(&hi), "x^3 = 6⋅x");

        let mut form = s();
        select_all(&mut form, "x^2");
        let out = run(&mut form, "math.bestemtintegral", json!({"function": "x^2", "var": "x", "from": "0", "to": "1"}));
        assert_eq!(out["integral"], "1/3");
        assert!(text(&form).contains("∫_{0}^{1} x^2 dx = 1/3"), "{}", text(&form));

        // Danish decimal comma in the bounds is accepted too.
        let mut half = s();
        let out = run(&mut half, "math.bestemtintegral", json!({"function": "x", "var": "x", "from": "0", "to": "0,5"}));
        assert_eq!(out["integral"], "1/8");
        assert!(text(&half).contains("∫_{0}^{0,5} x dx = 1/8"), "{}", text(&half));

        let mut deg = s();
        select_all(&mut deg, "x^2");
        let out = run(&mut deg, "math.diffn", json!({"function": "x^3", "var": "x", "order": 2}));
        assert_eq!(out["derivative"], "6⋅x");
        assert!(text(&deg).contains("d^2/dx^2 (x^3) = 6⋅x"), "{}", text(&deg));

        // Numeric JSON bounds and function text use Danish decimal comma in the inserted line.
        let mut dots = s();
        let out = run(&mut dots, "math.bestemtintegral", json!({"function": "x", "var": "x", "from": "0", "to": 0.5}));
        assert_eq!(out["integral"], "1/8");
        assert!(text(&dots).contains("∫_{0}^{0,5} x dx = 1/8"), "{}", text(&dots));
        let mut dot_diff = s();
        run(&mut dot_diff, "math.diffn", json!({"function": "0.5*x^2", "var": "x", "order": 1}));
        assert!(text(&dot_diff).contains("d^1/dx^1 (0,5*x^2) = x"), "{}", text(&dot_diff));

        // Explicit JSON null order falls back to the documented default 2.
        let mut null_order = s();
        let out = run(&mut null_order, "math.diffn", json!({"function": "x^4", "var": "x", "order": null}));
        assert_eq!(out["order"], 2);
        assert_eq!(out["derivative"], "12⋅x^2");
        assert!(text(&null_order).contains("d^2/dx^2 (x^4) = 12⋅x^2"), "{}", text(&null_order));
    }
}
