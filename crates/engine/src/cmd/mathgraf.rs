//! Plot graph (free): plot functions with Maxima as the point sampler,
//! drawn with the `image` crate. No new dependencies and no fonts:
//! axis numbers use a built-in 3x5 bitmap font, and the expression itself
//! lives in the alt text, not the picture.

use serde_json::{Value, json};

use super::mathcraft::{
    Target, ValidatedDefinitions, VarPick, ask_var, base_prelude, batch, def_names, math_input, pick_var, split_top_decimal, unbigfloat,
    validated_defs,
};
use crate::math::error::MathError;
use crate::math::numeric::{self, SolveOptions};

use super::sel_result;
use crate::math::ast::Expr;
use crate::math::codegen::MaximaCommand;
use crate::math::notation::school_consts;
use crate::math::pipeline::{parse_checked, parse_checked_keep_e};
use crate::math::validate::validate_ast;
use crate::{CmdError, CmdResult, CommandSpec, Selection, Session};
use wordcraft_doc::{InlineObject, Pos};

/// Points per curve (one Maxima call each).
const SAMPLES: usize = 240;
/// PNG size.
pub(crate) const IMG_W: u32 = 900;
pub(crate) const IMG_H: u32 = 600;
/// Curve colors: blue, red, green.
pub(crate) const COLORS: [[u8; 3]; 3] = [[37, 99, 235], [220, 38, 38], [22, 163, 74]];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("math.graf", "Plot graph", "Math › Graph", graf)
            .params(r#"{"spec"?: "f(x)=x^2, -5, 5", "functions"?: "x^2; 2*x", "var"?: variable, "from"?: n, "to"?: n, "colors"?: "hex,hex", "width"?: pt}"#),
        CommandSpec::new("math.grafrediger", "Edit graph", "Math › Graph", graf_rediger).params(r#"{}"#),
        CommandSpec::new("math.grafanalyse", "Analyze graph", "Math › Graph", grafanalyse)
            .params(r#"{"functions"?: "x^2; 2*x", "spec"?: "x^2, -5, 5", "var"?: variable, "from"?: n, "to"?: n, "colors"?: "hex,hex", "tangent_at"?: n, "x0"?: n, "area_from"?: n, "area_to"?: n, "area_between"?: bool}"#),
        CommandSpec::new("math.vaerditabel", "Value table", "Math › Graph", vaerditabel)
            .params(r#"{"functions"?: "x^2; 2*x", "spec"?: "x^2, -5, 5", "var"?: variable, "from"?: n, "to"?: n, "colors"?: "hex,hex", "table_from"?: n, "table_to"?: n, "step"?: n}"#),
    ]
}

/// One parsed curve: display text (Danish, original) and Maxima expression.
struct Curve {
    display: String,
    expr: Expr,
}

struct PlotSpec {
    curves: Vec<Curve>,
    var: String,
    from: f64,
    to: f64,
    colors: Vec<[u8; 3]>,
}

/// A graph specification stored inside the picture's alt text. The
/// human-readable prefix stays, and a base64 JSON marker after it carries
/// functions, variable, interval and colors so the graph can be reopened
/// and edited after saving the document.
#[derive(Clone, Debug, PartialEq)]
struct StoredGraph {
    functions: Vec<String>,
    var: String,
    from: f64,
    to: f64,
    colors: Vec<[u8; 3]>,
}

impl StoredGraph {
    fn default_new() -> Self {
        Self { functions: vec!["x^2".to_string()], var: "x".to_string(), from: -10.0, to: 10.0, colors: COLORS.to_vec() }
    }
}

#[derive(Default)]
struct Overlay {
    points: Vec<OverlayPoint>,
    tangent: Option<TangentOverlay>,
    shade: Option<ShadeOverlay>,
}

struct OverlayPoint {
    x: f64,
    y: f64,
    color: [u8; 3],
}

struct TangentOverlay {
    x0: f64,
    y0: f64,
    slope: f64,
    color: [u8; 3],
}

struct ShadeOverlay {
    from: f64,
    to: f64,
    curve_a: usize,
    curve_b: Option<usize>,
}

const ROOT_COLOR: [u8; 3] = [6, 95, 70];
const EXTREMUM_COLOR: [u8; 3] = [234, 88, 12];
const INTERSECTION_COLOR: [u8; 3] = [147, 51, 234];
const TANGENT_COLOR: [u8; 3] = [159, 18, 57];
const SHADE_COLOR: [u8; 3] = [191, 219, 254];
const GRAPH_MARKER: &str = "[quill-graph:";

/// Split on `;` at bracket depth 0 (curve separator).
fn split_curves(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => {
                out.push(s[start..i].to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].to_string());
    out
}

fn parse_number(t: &str) -> Option<f64> {
    let t = t.trim();
    if t.is_empty() {
        return None;
    }
    if t.contains(',') && !t.contains('.') {
        t.replace(',', ".").parse().ok()
    } else if t.contains(',') {
        None
    } else {
        t.parse().ok()
    }
}

fn is_number(t: &str) -> bool {
    parse_number(t).is_some()
}

/// Parse `f(x)=x^2; sin(x), -5, 5`: curves, variable, range.
/// A trailing pair of numbers is the range, but only when a non-number
/// comes before it (bare `2,5` is the decimal number, not a range).
fn parse_spec(raw: &str) -> Result<(Vec<String>, f64, f64), MathError> {
    let t = raw.trim();
    if t.is_empty() {
        return Err(MathError::input("Select e.g. \"x^2, -5, 5\" first"));
    }
    let comma_parts = split_top_decimal(t);
    let mut range = None;
    let mut curve_text = t.to_string();
    if comma_parts.len() >= 3 {
        let n = comma_parts.len();
        let a = comma_parts[n - 2].trim();
        let b = comma_parts[n - 1].trim();
        let head_numeric = comma_parts[..n - 2].iter().all(|p| is_number(p.trim()));
        if !head_numeric && let (Some(from), Some(to)) = (parse_number(a), parse_number(b)) {
            curve_text = comma_parts[..n - 2].join(",");
            range = Some((from, to));
        }
    }
    let curves: Vec<String> = split_curves(&curve_text).into_iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect();
    if curves.is_empty() {
        return Err(MathError::input("Select e.g. \"x^2, -5, 5\" first"));
    }
    if curves.len() > 3 {
        return Err(MathError::limit("At most 3 graphs at a time (separate with ;)"));
    }
    let (from, to) = range.unwrap_or((-10.0, 10.0));
    if !from.is_finite() || !to.is_finite() || from >= to {
        return Err(MathError::input("The range must be two numbers with from < to, e.g. \"x^2, -5, 5\""));
    }
    if to - from < 1e-9 {
        return Err(MathError::input("The range is too small"));
    }
    Ok((curves, from, to))
}

/// Strip a `f(x)=` / `y=` prefix; returns (variable hint, expression).
fn strip_prefix(curve: &str) -> (Option<String>, String) {
    let t = curve.trim();
    // `name(var)=expr`.
    if let Some(k) = t.find('=') {
        let (head, tail) = (t[..k].trim(), t[k + 1..].trim());
        if !tail.is_empty()
            && let Some(p) = head.find('(')
            && head.ends_with(')')
            && p > 0
        {
            let inner = head[p + 1..head.len() - 1].trim();
            let name = head[..p].trim();
            if inner.len() == 1 && inner.chars().all(|c| c.is_ascii_alphabetic()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return (Some(inner.to_string()), tail.to_string());
            }
        }
        // `y=expr`.
        if head.len() == 1 && head.chars().all(|c| c.is_ascii_alphabetic()) && !tail.is_empty() {
            return (Some(head.to_string()), tail.to_string());
        }
        if tail.is_empty() || head.is_empty() {
            return (None, t.to_string());
        }
        // Any other `=`: not a function spec.
        if t.contains('=') {
            return (None, String::new());
        }
    }
    (None, t.to_string())
}

/// Parse a `#RRGGBB` (or `RRGGBB`) color.
fn parse_color_hex(raw: &str) -> Result<[u8; 3], MathError> {
    let t = raw.trim().trim_start_matches('#');
    if t.len() != 6 || !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(MathError::input(format!("\"{raw}\" is not a color; use hex like #2563eb")));
    }
    let byte =
        |i: usize| u8::from_str_radix(&t[i..i + 2], 16).map_err(|_| MathError::input(format!("\"{raw}\" is not a color; use hex like #2563eb")));
    Ok([byte(0)?, byte(2)?, byte(4)?])
}

fn color_hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn parse_colors_text(raw: &str) -> Result<Vec<[u8; 3]>, MathError> {
    let mut out = Vec::new();
    for part in raw.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
        out.push(parse_color_hex(part)?);
    }
    if out.is_empty() {
        return Err(MathError::input("Give at least one color as hex, e.g. #2563eb, #dc2626"));
    }
    if out.len() > 3 {
        return Err(MathError::limit("At most 3 graph colors are used (one per curve)"));
    }
    Ok(out)
}

fn parse_colors_param(v: &Value) -> Result<Option<Vec<[u8; 3]>>, MathError> {
    match v.get("colors") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => parse_colors_text(s).map(Some),
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                let text = item.as_str().ok_or_else(|| MathError::input("colors must be hex strings like #2563eb"))?;
                out.push(parse_color_hex(text)?);
            }
            if out.is_empty() {
                return Err(MathError::input("Give at least one color as hex, e.g. #2563eb, #dc2626"));
            }
            if out.len() > 3 {
                return Err(MathError::limit("At most 3 graph colors are used (one per curve)"));
            }
            Ok(Some(out))
        }
        Some(_) => Err(MathError::input("colors must be a hex string or a list of hex strings")),
    }
}

fn optional_number(v: &Value, key: &str) -> Result<Option<f64>, CmdError> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => {
            n.as_f64().filter(|x| x.is_finite()).map(Some).ok_or_else(|| CmdError::Params(format!("`{key}` must be a finite number")))
        }
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => parse_number(s).map(Some).ok_or_else(|| CmdError::Params(format!("`{key}` must be a number, not \"{s}\""))),
        Some(_) => Err(CmdError::Params(format!("`{key}` must be a number"))),
    }
}

fn optional_bool(v: &Value, key: &str) -> Result<Option<bool>, CmdError> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "ja" | "1" | "on" => Ok(Some(true)),
            "false" | "no" | "nej" | "0" | "off" => Ok(Some(false)),
            _ => Err(CmdError::Params(format!("`{key}` must be yes/no, not \"{s}\""))),
        },
        Some(_) => Err(CmdError::Params(format!("`{key}` must be true or false"))),
    }
}

/// Curves from an edit-form field or a stored graph spec.
fn parse_curves(s: &Session, functions: &[String], var: &str) -> Result<Vec<Curve>, MathError> {
    if functions.is_empty() {
        return Err(MathError::input("Give at least one function, e.g. x^2"));
    }
    if functions.len() > 3 {
        return Err(MathError::limit("At most 3 graphs at a time (separate with ;)"));
    }
    if var.len() != 1 || !var.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(MathError::input("The variable must be a single letter, e.g. x"));
    }
    let protected = def_names(s);
    let mut curves = Vec::new();
    for f in functions {
        let (_, e) = strip_prefix(f);
        if e.trim().is_empty() {
            return Err(MathError::syntax(format!("\"{f}\" is not a function expression")));
        }
        let mut prot = protected.clone();
        prot.push(var.to_string());
        let normalized = school_consts(&e, var);
        let expr = if var == "e" { parse_checked_keep_e(&normalized, &prot)? } else { parse_checked(&normalized, &prot)? };
        curves.push(Curve { display: e.trim().to_string(), expr });
    }
    Ok(curves)
}

fn functions_param(v: &Value) -> Option<Vec<String>> {
    let list: Vec<String> = match v.get("functions")? {
        Value::String(t) => split_curves(t).into_iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect(),
        Value::Array(items) => items.iter().filter_map(Value::as_str).map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect(),
        _ => return None,
    };
    (!list.is_empty()).then_some(list)
}

/// Build a spec from edit-form fields (`functions`, `var`, `from`, `to`,
/// `colors`) without Maxima or a variable picker.
fn build_spec_from_fields(s: &Session, v: &Value) -> Result<PlotSpec, CmdError> {
    let functions = functions_param(v).ok_or_else(|| MathError::input("Give at least one function, e.g. x^2"))?;
    let var = match v.get("var").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        Some(var) => var.to_string(),
        None => {
            // A `f(t)=...` prefix hints the variable; otherwise infer from
            // free AST variables and fall back to x.
            let hinted = functions.first().and_then(|f| {
                let t = f.trim();
                let k = t.find('=')?;
                let head = t[..k].trim();
                let p = head.find('(')?;
                if head.ends_with(')') && p > 0 {
                    let inner = head[p + 1..head.len() - 1].trim();
                    (inner.len() == 1 && inner.chars().all(|c| c.is_ascii_alphabetic())).then(|| inner.to_string())
                } else {
                    None
                }
            });
            let hint = hinted.unwrap_or_else(|| "x".to_string());
            let probe_text = functions.iter().map(|f| strip_prefix(f).1).collect::<Vec<_>>().join("+");
            let normalized = school_consts(&probe_text, &hint);
            let expr = if hint == "e" { parse_checked_keep_e(&normalized, &def_names(s))? } else { parse_checked(&normalized, &def_names(s))? };
            let free = expr.free_variables();
            if free.len() == 1 && free[0] != "e" { free[0].clone() } else { hint }
        }
    };
    let from = optional_number(v, "from")?.unwrap_or(-10.0);
    let to = optional_number(v, "to")?.unwrap_or(10.0);
    if !from.is_finite() || !to.is_finite() || from >= to {
        return Err(MathError::input("The range must be two numbers with from < to, e.g. from = -5 and to = 5").into());
    }
    if to - from < 1e-9 {
        return Err(MathError::input("The range is too small").into());
    }
    let colors = parse_colors_param(v)?.unwrap_or_else(|| COLORS.to_vec());
    let curves = parse_curves(s, &functions, &var)?;
    Ok(PlotSpec { curves, var, from, to, colors })
}

/// Full spec: normalize curves for Maxima, pick the variable.
/// `None` = the variable picker was opened; stop this turn.
fn build_spec(s: &mut Session, v: &Value, raw: &str, from_param: bool) -> Result<Option<PlotSpec>, CmdError> {
    let (curves_raw, from, to) = parse_spec(raw)?;
    let mut displays = Vec::new();
    let mut hint: Option<String> = None;
    for c in &curves_raw {
        let (h, e) = strip_prefix(c);
        if e.is_empty() {
            return Err(MathError::syntax(format!("\"{c}\" is not a function expression; use e.g. \"x^2, -5, 5\"")).into());
        }
        if hint.is_none() {
            hint = h;
        }
        displays.push(e);
    }
    let probe = displays.join("+");
    // Gate every curve before any Maxima process starts. `pick_var` reads
    // free variables from this validated AST (no listofvars call). Apply the
    // same lone-e rule as the curve parsing so `e^x` does not make `e` a
    // second variable; an explicit prefix hint `f(e)=...` keeps `e` as the
    // variable.
    let protected = def_names(s);
    let hint_var = hint.clone().unwrap_or_default();
    let normalized_probe = school_consts(&probe, &hint_var);
    let probe_expr =
        if hint_var == "e" { parse_checked_keep_e(&normalized_probe, &protected)? } else { parse_checked(&normalized_probe, &protected)? };
    let var = match pick_var(s, v, &probe_expr)? {
        VarPick::One(var) => var,
        VarPick::Many(vars) => {
            if let Some(h) = hint.filter(|h| vars.iter().any(|x| x == h)) {
                h
            } else if from_param {
                return Err(MathError::input(format!(
                    "Several variables ({}); pass e.g. {{\"var\": \"{}\"}}",
                    vars.join(", "),
                    vars.first().cloned().unwrap_or_default()
                ))
                .into());
            } else {
                ask_var(s, "math.graf", vars)?;
                return Ok(None);
            }
        }
    };
    let mut curves = Vec::new();
    for d in &displays {
        let mut prot = protected.clone();
        prot.push(var.clone());
        // School spellings: lone `e` is Euler, `ln` is the natural log.
        // Decimal commas, implicit multiplication and spans are handled
        // directly by the parser on the original text.
        let normalized = school_consts(d, &var);
        let expr = if var == "e" { parse_checked_keep_e(&normalized, &prot)? } else { parse_checked(&normalized, &prot)? };
        curves.push(Curve { display: d.clone(), expr });
    }
    let colors = parse_colors_param(v)?.unwrap_or_else(|| COLORS.to_vec());
    Ok(Some(PlotSpec { curves, var, from, to, colors }))
}

/// Sample one curve: `Some((x, y))` per grid point, `None` = gap
/// (pole, complex, undefined — drawn as a break).
fn sample(s: &Session, pre: &[String], d: &[String], var: &str, expr: &Expr, from: f64, to: f64) -> Result<Vec<Option<(f64, f64)>>, MathError> {
    let mut xs = Vec::with_capacity(SAMPLES);
    for i in 0..SAMPLES {
        let x = from + (to - from) * i as f64 / (SAMPLES - 1) as f64;
        xs.push(format!("{x:.6}"));
    }
    let cmd = MaximaCommand::sample(expr.clone(), var, xs);
    let out = batch(s, pre, d, &cmd.to_maxima())?;
    parse_points(&out)
}

/// Parse `[[x1,y1],[],[x2,y2]]` (`[]` = gap). Non-finite becomes a gap.
fn parse_points(s: &str) -> Result<Vec<Option<(f64, f64)>>, MathError> {
    let s = unbigfloat(s.trim());
    let b = s.as_bytes();
    let mut i = 0;
    let skip_ws = |i: &mut usize| {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
    };
    skip_ws(&mut i);
    if b.get(i) != Some(&b'[') {
        return Err(MathError::internal("Could not read points from Maxima"));
    }
    i += 1;
    let mut pts = Vec::new();
    loop {
        skip_ws(&mut i);
        if b.get(i) == Some(&b']') {
            break;
        }
        if b.get(i) != Some(&b'[') {
            return Err(MathError::internal("Could not read points from Maxima"));
        }
        i += 1;
        skip_ws(&mut i);
        // `errcatch` wraps hits once: `[[x,y]]`. A bare `[]` is a gap.
        let nested = if b.get(i) == Some(&b'[') {
            i += 1;
            true
        } else {
            false
        };
        skip_ws(&mut i);
        if b.get(i) == Some(&b']') {
            i += 1;
            if nested {
                skip_ws(&mut i);
                if b.get(i) != Some(&b']') {
                    return Err(MathError::internal("Could not read points from Maxima"));
                }
                i += 1;
            }
            pts.push(None);
        } else {
            let x = parse_num(&s, &mut i)?;
            skip_ws(&mut i);
            if b.get(i) != Some(&b',') {
                return Err(MathError::internal("Could not read points from Maxima"));
            }
            i += 1;
            let y = parse_num(&s, &mut i)?;
            skip_ws(&mut i);
            if b.get(i) != Some(&b']') {
                return Err(MathError::internal("Could not read points from Maxima"));
            }
            i += 1;
            if nested {
                skip_ws(&mut i);
                if b.get(i) != Some(&b']') {
                    return Err(MathError::internal("Could not read points from Maxima"));
                }
                i += 1;
            }
            pts.push(match (x, y) {
                (Some(a), Some(bb)) if a.is_finite() && bb.is_finite() => Some((a, bb)),
                _ => None,
            });
        }
        skip_ws(&mut i);
        if b.get(i) == Some(&b',') {
            i += 1;
        }
    }
    if pts.is_empty() {
        return Err(MathError::solve("No points (is the range valid?)"));
    }
    Ok(pts)
}

/// One number at `*i` (byte index); Maxima words (`inf`, `und`) → None.
fn parse_num(s: &str, i: &mut usize) -> Result<Option<f64>, MathError> {
    let b = s.as_bytes();
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
    let start = *i;
    if *i < b.len() && (b[*i] == b'-' || b[*i] == b'+') {
        *i += 1;
    }
    while *i < b.len() && (b[*i].is_ascii_digit() || b[*i] == b'.') {
        *i += 1;
    }
    if *i < b.len() && (b[*i] == b'e' || b[*i] == b'E') {
        let mut j = *i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        if j < b.len() && b[j].is_ascii_digit() {
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            *i = j;
        }
    }
    if start == *i {
        // A word (`inf`, `und`, …): skip to the delimiter, gap it.
        while *i < b.len() && b[*i] != b',' && b[*i] != b']' {
            *i += 1;
        }
        return Ok(None);
    }
    match s[start..*i].parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(Some(v)),
        _ => Ok(None),
    }
}

/// Nice axis step (1/2/5×10^n) for ~`want` ticks.
pub(crate) fn nice_step(raw: f64) -> f64 {
    if !raw.is_finite() || raw <= 0.0 {
        return 1.0;
    }
    let mag = 10f64.powf(raw.log10().floor());
    let f = raw / mag;
    mag * if f <= 1.0 {
        1.0
    } else if f <= 2.0 {
        2.0
    } else if f <= 5.0 {
        5.0
    } else {
        10.0
    }
}

/// Danish tick label (`2,5`, never `2.5`).
pub(crate) fn fmt_tick(v: f64, step: f64) -> String {
    if v.abs() < 0.5e-9 {
        return "0".to_string();
    }
    let dp = if step >= 1.0 {
        0
    } else {
        let decades = -(step.log10());
        (decades.ceil() as i32).clamp(0, 5) as usize
    };
    let mut s = format!("{:.dp$}", v);
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    s.replace('.', ",")
}

/// 3x5 bitmap glyphs (digits, `-` `,` `.` `e` `+`), drawn ×3.
fn glyph(ch: char) -> [u8; 5] {
    match ch {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
        '.' | ',' => [0b000, 0b000, 0b000, 0b000, 0b010],
        'e' => [0b111, 0b100, 0b111, 0b100, 0b111],
        '+' => [0b000, 0b010, 0b111, 0b010, 0b000],
        _ => [0; 5],
    }
}

pub(crate) struct Canvas {
    pub(crate) img: image::RgbImage,
}

impl Canvas {
    pub(crate) fn new() -> Self {
        Self { img: image::RgbImage::from_pixel(IMG_W, IMG_H, image::Rgb([255, 255, 255])) }
    }
    pub(crate) fn px(&mut self, x: i32, y: i32, c: [u8; 3]) {
        if x >= 0 && y >= 0 && (x as u32) < IMG_W && (y as u32) < IMG_H {
            self.img.put_pixel(x as u32, y as u32, image::Rgb(c));
        }
    }
    pub(crate) fn hline(&mut self, x0: i32, x1: i32, y: i32, c: [u8; 3]) {
        for x in x0.min(x1)..=x0.max(x1) {
            self.px(x, y, c);
        }
    }
    pub(crate) fn vline(&mut self, x: i32, y0: i32, y1: i32, c: [u8; 3]) {
        for y in y0.min(y1)..=y0.max(y1) {
            self.px(x, y, c);
        }
    }
    pub(crate) fn fill_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 3]) {
        for y in y0.min(y1)..=y0.max(y1) {
            self.hline(x0, x1, y, c);
        }
    }
    pub(crate) fn line(&mut self, mut x0: i32, mut y0: i32, x1: i32, y1: i32, c: [u8; 3], wide: bool) {
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut e = dx + dy;
        loop {
            self.px(x0, y0, c);
            if wide {
                self.px(x0 + 1, y0, c);
            }
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * e;
            if e2 >= dy {
                e += dy;
                x0 += sx;
            }
            if e2 <= dx {
                e += dx;
                y0 += sy;
            }
        }
    }
    pub(crate) fn text(&mut self, mut x: i32, y: i32, s: &str, c: [u8; 3]) {
        const S: i32 = 3;
        for ch in s.chars() {
            for (row, bits) in glyph(ch).iter().enumerate() {
                for col in 0..3 {
                    if bits & (1 << (2 - col)) != 0 {
                        for dy in 0..S {
                            for dx in 0..S {
                                self.px(x + col * S + dx, y + row as i32 * S + dy, c);
                            }
                        }
                    }
                }
            }
            x += 4 * S;
        }
    }
    pub(crate) fn text_w(s: &str) -> i32 {
        s.chars().count() as i32 * 12
    }
    /// A small square marker with a white center, visible on curves and grid.
    fn marker(&mut self, x: i32, y: i32, c: [u8; 3]) {
        self.fill_rect(x - 3, y - 3, x + 3, y + 3, c);
        self.fill_rect(x - 1, y - 1, x + 1, y + 1, [255, 255, 255]);
    }
}

fn interp_curve(curve: &[Option<(f64, f64)>], x: f64) -> Option<f64> {
    let mut prev: Option<(f64, f64)> = None;
    for p in curve {
        match p {
            Some((px, py)) => {
                let cur = (*px, *py);
                if let Some((ax, ay)) = prev {
                    if x == *px {
                        return Some(*py);
                    }
                    if x > ax && x < *px {
                        if (*px - ax).abs() < 1e-15 {
                            return Some(*py);
                        }
                        let t = (x - ax) / (px - ax);
                        return Some(ay + (py - ay) * t);
                    }
                }
                if (x - *px).abs() < 1e-12 {
                    return Some(*py);
                }
                prev = Some(cur);
            }
            None => prev = None,
        }
    }
    None
}

/// Render curves to a PNG without overlays (used by existing tests).
#[cfg(test)]
fn render(from: f64, to: f64, curves: &[Vec<Option<(f64, f64)>>]) -> image::RgbImage {
    render_with(from, to, curves, &COLORS, &Overlay::default())
}

/// Render curves plus optional analysis overlay (area shading, tangent,
/// and colored markers for roots, extrema and intersections).
fn render_with(from: f64, to: f64, curves: &[Vec<Option<(f64, f64)>>], colors: &[[u8; 3]], overlay: &Overlay) -> image::RgbImage {
    const WHITE: [u8; 3] = [255, 255, 255];
    const GRID: [u8; 3] = [226, 226, 226];
    const AXIS: [u8; 3] = [110, 110, 110];
    const INK: [u8; 3] = [40, 40, 40];
    const L: i32 = 76;
    const R: i32 = 20;
    const T: i32 = 24;
    const B: i32 = 52;
    let pw = IMG_W as i32 - L - R;
    let ph = IMG_H as i32 - T - B;
    let mut cv = Canvas { img: image::RgbImage::from_pixel(IMG_W, IMG_H, image::Rgb(WHITE)) };
    // Y range from the 2nd/98th percentiles (poles don't flatten the plot).
    let mut ys: Vec<f64> = curves.iter().flatten().filter_map(|p| p.map(|(_, y)| y)).filter(|y| y.is_finite()).collect();
    ys.extend(overlay.points.iter().map(|p| p.y).filter(|y| y.is_finite()));
    let (mut y0, mut y1) = if ys.is_empty() {
        (-1.0, 1.0)
    } else {
        ys.sort_by(|a, b| a.total_cmp(b));
        let lo = ys[ys.len() * 2 / 100];
        let hi = ys[ys.len() * 98 / 100];
        if hi <= lo { (lo - lo.abs() - 1.0, hi + hi.abs() + 1.0) } else { (lo, hi) }
    };
    let pad = (y1 - y0) * 0.06;
    y0 -= pad;
    y1 += pad;
    let xstep = nice_step((to - from) / 7.0);
    let ystep = nice_step((y1 - y0) / 6.0);
    let mx = |x: f64| L + ((x - from) / (to - from) * pw as f64).round() as i32;
    let my = |y: f64| T + ((y1 - y) / (y1 - y0) * ph as f64).round() as i32;
    // Shaded area under/between curves (under the grid and curves).
    if let Some(shade) = &overlay.shade {
        let sx0 = mx(shade.from).clamp(L, L + pw);
        let sx1 = mx(shade.to).clamp(L, L + pw);
        if sx0 <= sx1 {
            let a = curves.get(shade.curve_a);
            let b = shade.curve_b.and_then(|i| curves.get(i));
            for px in sx0..=sx1 {
                let x = from + (px - L) as f64 / pw as f64 * (to - from);
                let Some(ya) = a.and_then(|c| interp_curve(c, x)) else { continue };
                let yb = match b {
                    Some(bc) => match interp_curve(bc, x) {
                        Some(v) => v,
                        None => continue,
                    },
                    None => 0.0,
                };
                if !ya.is_finite() || !yb.is_finite() {
                    continue;
                }
                let p1 = my(ya).clamp(T, T + ph);
                let p2 = my(yb).clamp(T, T + ph);
                cv.vline(px, p1, p2, SHADE_COLOR);
            }
        }
    }
    // Grid + tick labels.
    let mut xt = (from / xstep).ceil() * xstep;
    let mut nx = 0;
    while xt <= to + xstep * 1e-9 && nx < 12 {
        let x = mx(xt);
        cv.vline(x, T, T + ph, GRID);
        let lab = fmt_tick(xt, xstep);
        cv.text(x - Canvas::text_w(&lab) / 2, T + ph + 10, &lab, INK);
        xt += xstep;
        nx += 1;
    }
    let mut yt = (y0 / ystep).ceil() * ystep;
    let mut ny = 0;
    while yt <= y1 + ystep * 1e-9 && ny < 12 {
        let y = my(yt);
        cv.hline(L, L + pw, y, GRID);
        let lab = fmt_tick(yt, ystep);
        cv.text(L - 10 - Canvas::text_w(&lab), y - 7, &lab, INK);
        yt += ystep;
        ny += 1;
    }
    // Axes (through 0 when visible, else the plot edge).
    let (zx, zy) = (mx(0.0).clamp(L, L + pw), my(0.0).clamp(T, T + ph));
    cv.vline(zx, T, T + ph, AXIS);
    cv.hline(L, L + pw, zy, AXIS);
    // Curves (segments crossing the edge are clamped; both-outside skipped).
    // A segment jumping further than the whole y-range is a pole artifact,
    // not a steep curve: fixed sampling connects across it otherwise.
    let jump_max = y1 - y0;
    for (ci, curve) in curves.iter().enumerate() {
        let c = colors.get(ci).copied().unwrap_or(COLORS[ci % COLORS.len()]);
        let mut prev: Option<(f64, f64, i32, i32)> = None;
        for p in curve {
            let cur = p.map(|(x, y)| (x, y, mx(x), my(y)));
            match (prev, cur) {
                (Some((_, ay, _, _)), Some((_, by, _, _))) if (by - ay).abs() > jump_max => {
                    prev = cur;
                }
                (Some((_, _, ax, ay)), Some((_, _, bx, by))) => {
                    let inside = |x: i32, y: i32| x >= L && x <= L + pw && y >= T && y <= T + ph;
                    if inside(ax, ay) || inside(bx, by) {
                        let (ax, ay) = (ax.clamp(L, L + pw), ay.clamp(T, T + ph));
                        let (bx, by) = (bx.clamp(L, L + pw), by.clamp(T, T + ph));
                        cv.line(ax, ay, bx, by, c, true);
                    }
                    prev = cur;
                }
                _ => prev = cur,
            }
        }
    }
    // Tangent line across the visible x interval, clipped per pixel.
    if let Some(t) = &overlay.tangent {
        let mut prev: Option<(i32, i32)> = None;
        for px in L..=L + pw {
            let x = from + (px - L) as f64 / pw as f64 * (to - from);
            let y = t.y0 + t.slope * (x - t.x0);
            if !y.is_finite() {
                prev = None;
                continue;
            }
            let py = my(y);
            if py >= T && py <= T + ph {
                if let Some((qx, qy)) = prev {
                    cv.line(qx, qy, px, py, t.color, true);
                }
                prev = Some((px, py));
            } else {
                prev = None;
            }
        }
    }
    // Frame.
    cv.hline(L, L + pw, T, AXIS);
    cv.hline(L, L + pw, T + ph, AXIS);
    cv.vline(L, T, T + ph, AXIS);
    cv.vline(L + pw, T, T + ph, AXIS);
    // Markers last, on top of everything.
    for p in &overlay.points {
        if !p.x.is_finite() || !p.y.is_finite() || p.x < from - 1e-9 || p.x > to + 1e-9 {
            continue;
        }
        let px = mx(p.x);
        let py = my(p.y);
        if px >= L && px <= L + pw && py >= T && py <= T + ph {
            cv.marker(px, py, p.color);
        }
    }
    cv.img
}

/// Encode the editable graph spec into the alt text (human prefix + marker).
fn encode_graph_alt(spec: &PlotSpec) -> String {
    let names: Vec<&str> = spec.curves.iter().map(|c| c.display.as_str()).collect();
    let functions: Vec<&str> = names.clone();
    let colors: Vec<String> = spec.colors.iter().map(|c| color_hex(*c)).collect();
    let payload = json!({
        "v": 1,
        "functions": functions,
        "var": spec.var,
        "from": spec.from,
        "to": spec.to,
        "colors": colors,
    });
    let encoded = super::insert::base64_encode(payload.to_string().as_bytes());
    format!("Graph: {} ({} from {} to {}) {GRAPH_MARKER}{encoded}]", names.join(", "), spec.var, spec.from, spec.to)
}

/// Decode the editable spec from a graph picture's alt text.
fn decode_graph_alt(alt: &str) -> Option<StoredGraph> {
    let start = alt.find(GRAPH_MARKER)? + GRAPH_MARKER.len();
    let end = start + alt[start..].find(']')?;
    let bytes = super::insert::base64_decode(&alt[start..end])?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let functions: Vec<String> = v.get("functions")?.as_array()?.iter().map(|x| x.as_str().map(str::to_string)).collect::<Option<Vec<_>>>()?;
    if functions.is_empty() || functions.len() > 3 {
        return None;
    }
    let var = v.get("var")?.as_str()?.to_string();
    let from = v.get("from")?.as_f64()?;
    let to = v.get("to")?.as_f64()?;
    if !from.is_finite() || !to.is_finite() || from >= to {
        return None;
    }
    let mut colors = Vec::new();
    if let Some(items) = v.get("colors").and_then(Value::as_array) {
        for item in items {
            if let Some(c) = item.as_str().and_then(|s| parse_color_hex(s).ok()) {
                colors.push(c);
            }
        }
    }
    if colors.is_empty() {
        colors = COLORS.to_vec();
    }
    Some(StoredGraph { functions, var, from, to, colors })
}

fn stored_to_spec(s: &Session, stored: &StoredGraph) -> Result<PlotSpec, CmdError> {
    let curves = parse_curves(s, &stored.functions, &stored.var)?;
    Ok(PlotSpec { curves, var: stored.var.clone(), from: stored.from, to: stored.to, colors: stored.colors.clone() })
}

/// The selected picture and its stored graph spec, if exactly one graph
/// picture is selected. A multi-object selection (for example Select All)
/// must not be treated as a graph target: replacing it would delete the
/// rest of the selection.
fn selected_graph(s: &Session) -> Option<(Pos, StoredGraph)> {
    let (pos, obj) = super::objects::object_selection(s)?;
    let InlineObject::Image { alt, .. } = obj else { return None };
    let stored = decode_graph_alt(alt)?;
    Some((pos, stored))
}

fn fmt_da(x: f64) -> String {
    super::statistics::fmt_da(x)
}

fn fmt_spec_range(spec: &PlotSpec) -> String {
    format!("{} ∈ [{}, {}]", spec.var, fmt_da(spec.from), fmt_da(spec.to))
}

fn default_analysis_fields(stored: &StoredGraph, between_default: bool) -> Vec<Value> {
    vec![
        json!({"key": "tangent_at", "label": "Tangent i x = (valgfri)", "default": "", "multiline": false}),
        json!({"key": "area_from", "label": "Areal fra x = (valgfri)", "default": "", "multiline": false}),
        json!({"key": "area_to", "label": "Areal til x = (valgfri)", "default": "", "multiline": false}),
        json!({"key": "area_between", "label": "Areal mellem kurver (ja/nej)", "default": if between_default && stored.functions.len() >= 2 { "ja" } else { "nej" }, "multiline": false}),
    ]
}

fn request_graph_form(s: &mut Session, command: &str, title: &str, stored: &StoredGraph, extra: Vec<Value>) {
    let colors = stored.colors.iter().map(|c| color_hex(*c)).collect::<Vec<_>>().join(", ");
    let mut fields = vec![
        json!({"key": "functions", "label": "Funktioner (adskil med ;)", "default": stored.functions.join("; "), "multiline": true}),
        json!({"key": "var", "label": "Variabel", "default": stored.var, "multiline": false}),
        json!({"key": "from", "label": "Fra x =", "default": fmt_da(stored.from), "multiline": false}),
        json!({"key": "to", "label": "Til x =", "default": fmt_da(stored.to), "multiline": false}),
        json!({"key": "colors", "label": "Farver (hex, adskilt med komma)", "default": colors, "multiline": false}),
    ];
    fields.extend(extra);
    s.ui_requests.push(json!({"open": "mathForm", "command": command, "title": title, "fields": fields}));
}

/// Sample one curve locally with the Rust AST evaluator, falling back to
/// Maxima for user-defined functions or expressions the local evaluator
/// does not support (e.g. exotic functions).
fn sample_curve(
    s: &Session,
    pre: &[String],
    d: &[String],
    allowed: &[String],
    var: &str,
    expr: &Expr,
    from: f64,
    to: f64,
) -> Result<Vec<Option<(f64, f64)>>, MathError> {
    if !numeric::uses_defined_names(expr, allowed) {
        let mut local = Vec::with_capacity(SAMPLES);
        for i in 0..SAMPLES {
            let x = from + (to - from) * i as f64 / (SAMPLES - 1) as f64;
            local.push(numeric::residual(expr, var, x).map(|y| (x, y)));
        }
        if local.iter().any(Option::is_some) {
            return Ok(local);
        }
    }
    sample(s, pre, d, var, expr, from, to)
}

fn sample_spec(s: &mut Session, spec: &PlotSpec) -> Result<Vec<Vec<Option<(f64, f64)>>>, CmdError> {
    let pre = base_prelude();
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let mut series = Vec::new();
    for c in &spec.curves {
        validate_ast(&c.expr, &allowed)?;
        match sample_curve(s, &pre, &d, &allowed, &spec.var, &c.expr, spec.from, spec.to) {
            Ok(pts) if pts.iter().any(|p| p.is_some()) => series.push(pts),
            Ok(_) => return Err(MathError::solve(format!("\"{}\" gav ingen punkter i intervallet", c.display)).into()),
            Err(e) => return Err(e.with_context(format!("Could not sample \"{}\"", c.display)).into()),
        }
    }
    Ok(series)
}

fn ensure_numeric_graph(s: &Session, spec: &PlotSpec) -> Result<(), CmdError> {
    let names = def_names(s);
    for c in &spec.curves {
        if numeric::uses_defined_names(&c.expr, &names) {
            return Err(CmdError::Failed("Graph analysis and value tables cannot yet evaluate user-defined functions numerically".into()));
        }
        let mut evaluable = false;
        for i in 0..=64 {
            let x = spec.from + (spec.to - spec.from) * i as f64 / 64.0;
            if eval(&c.expr, &spec.var, x).is_some() {
                evaluable = true;
                break;
            }
        }
        if !evaluable {
            return Err(CmdError::Failed(format!(
                "Kan ikke evaluere \"{}\" numerisk i grafanalyse/værditabel: den lokale evaluator understøtter ikke udtrykket (f.eks. erf eller sec); brug et almindeligt skoleudtryk.",
                c.display
            )));
        }
    }
    Ok(())
}

fn eval(expr: &Expr, var: &str, x: f64) -> Option<f64> {
    numeric::residual(expr, var, x)
}

/// Central-difference derivative with a scale-aware step, used for extrema
/// and tangents in the local graph workflow.
fn derivative_at(expr: &Expr, var: &str, x: f64) -> Option<f64> {
    let h = 1e-6 * x.abs().max(1.0);
    let a = eval(expr, var, x + h)?;
    let b = eval(expr, var, x - h)?;
    let d = (a - b) / (2.0 * h);
    d.is_finite().then_some(d)
}

fn solve_ok_or_empty(result: Result<Vec<f64>, MathError>, what: &str) -> Result<Vec<f64>, CmdError> {
    match result {
        Ok(r) => Ok(r),
        Err(e) if e.kind() == crate::MathErrorKind::Solve => Ok(Vec::new()),
        Err(e) => Err(e.with_context(what.to_string()).into()),
    }
}

fn simpson(mut f: impl FnMut(f64) -> Option<f64>, a: f64, b: f64, n: usize) -> Option<f64> {
    if n == 0 || !n.is_multiple_of(2) || !a.is_finite() || !b.is_finite() || a == b {
        return None;
    }
    let h = (b - a) / n as f64;
    let mut sum = f(a)? + f(b)?;
    for i in 1..n {
        let x = a + h * i as f64;
        let v = f(x)?;
        sum += if i % 2 == 0 { 2.0 * v } else { 4.0 * v };
    }
    let out = sum * h / 3.0;
    out.is_finite().then_some(out)
}

fn fmt_linear(m: f64, b: f64, var: &str) -> String {
    if m.abs() < 1e-12 {
        return fmt_da(b);
    }
    let mpart = if (m - 1.0).abs() < 1e-12 {
        var.to_string()
    } else if (m + 1.0).abs() < 1e-12 {
        format!("-{var}")
    } else {
        format!("{}{var}", fmt_da(m))
    };
    if b.abs() < 1e-12 {
        mpart
    } else if b > 0.0 {
        format!("{mpart} + {}", fmt_da(b))
    } else {
        format!("{mpart} - {}", fmt_da(-b))
    }
}

/// Classify a stationary point by the sign change of the derivative, not by
/// the size of function values: large offsets (`10000 + sin(x)`) and tiny
/// amplitudes (`0.0001*sin(x)`) both work.
fn classify_extremum(expr: &Expr, var: &str, x: f64, from: f64, to: f64) -> Option<&'static str> {
    let span = (to - from).abs();
    let h = (span * 1e-3).clamp(1e-5, 0.1).min(span / 4.0);
    let left = derivative_at(expr, var, x - h)?;
    let right = derivative_at(expr, var, x + h)?;
    let scale = left.abs().max(right.abs());
    if scale < 1e-12 {
        return None;
    }
    let eps = 1e-7 * scale;
    if left > eps && right < -eps {
        Some("maksimum")
    } else if left < -eps && right > eps {
        Some("minimum")
    } else {
        None
    }
}

fn analyze_spec(
    spec: &PlotSpec,
    tangent_at: Option<f64>,
    area_from: Option<f64>,
    area_to: Option<f64>,
    area_between_flag: bool,
) -> Result<(Vec<String>, Overlay, Value), CmdError> {
    let opts = SolveOptions { guess: None, from: Some(spec.from), to: Some(spec.to) };
    let mut lines = Vec::new();
    let mut overlay = Overlay::default();
    lines.push(format!(
        "Grafanalyse for {} ({})",
        spec.curves.iter().map(|c| c.display.as_str()).collect::<Vec<_>>().join(" ; "),
        fmt_spec_range(spec)
    ));
    let mut roots_json = Vec::new();
    let mut extrema_json = Vec::new();
    // Roots and extrema for every curve.
    for (ci, curve) in spec.curves.iter().enumerate() {
        let roots = solve_ok_or_empty(numeric::solve_equation(&curve.expr, &spec.var, &opts), &format!("nulpunkter for {}", curve.display))?;
        let mut root_vals = Vec::new();
        for r in &roots {
            if let Some(y) = eval(&curve.expr, &spec.var, *r) {
                overlay.points.push(OverlayPoint { x: *r, y, color: ROOT_COLOR });
                root_vals.push(json!({"x": r, "y": y}));
            }
        }
        if roots.is_empty() {
            lines.push(format!("Nulpunkter for f{} = {}: ingen i intervallet", ci + 1, curve.display));
        } else {
            let text: Vec<String> = roots.iter().map(|r| format!("{} = {}", spec.var, fmt_da(*r))).collect();
            lines.push(format!("Nulpunkter for f{} = {}: {}", ci + 1, curve.display, text.join(", ")));
        }
        roots_json.push(json!({"curve": ci + 1, "expression": curve.display, "roots": root_vals}));

        let mut extrema_vals = Vec::new();
        let deriv_roots = solve_ok_or_empty(
            numeric::solve_function(|x| derivative_at(&curve.expr, &spec.var, x), &opts),
            &format!("ekstrema for {}", curve.display),
        )?;
        let mut ext_texts = Vec::new();
        let mut seen_extrema: Vec<f64> = Vec::new();
        for x in deriv_roots {
            // The numeric solver can return the same stationary point twice
            // with tiny differences; report it once.
            if seen_extrema.iter().any(|s| (s - x).abs() <= 1e-5 * x.abs().max(1.0)) {
                continue;
            }
            let Some(y) = eval(&curve.expr, &spec.var, x) else { continue };
            let Some(kind) = classify_extremum(&curve.expr, &spec.var, x, spec.from, spec.to) else { continue };
            seen_extrema.push(x);
            overlay.points.push(OverlayPoint { x, y, color: EXTREMUM_COLOR });
            ext_texts.push(format!("{kind} (x, y) = ({}, {})", fmt_da(x), fmt_da(y)));
            extrema_vals.push(json!({"type": kind, "x": x, "y": y}));
        }
        if ext_texts.is_empty() {
            lines.push(format!("Ekstrema for f{} = {}: ingen i intervallet", ci + 1, curve.display));
        } else {
            lines.push(format!("Ekstrema for f{} = {}: {}", ci + 1, curve.display, ext_texts.join(", ")));
        }
        extrema_json.push(json!({"curve": ci + 1, "expression": curve.display, "extrema": extrema_vals}));
    }
    // Intersections between every pair of curves.
    let mut intersections_json = Vec::new();
    for i in 0..spec.curves.len() {
        for j in (i + 1)..spec.curves.len() {
            let a = &spec.curves[i];
            let b = &spec.curves[j];
            let roots = solve_ok_or_empty(
                numeric::solve_function(|x| Some(eval(&a.expr, &spec.var, x)? - eval(&b.expr, &spec.var, x)?), &opts),
                &format!("skæringspunkter mellem {} og {}", a.display, b.display),
            )?;
            let mut points = Vec::new();
            let mut seen: Vec<f64> = Vec::new();
            for r in roots {
                if seen.iter().any(|s| (s - r).abs() <= 1e-7 * r.abs().max(1.0)) {
                    continue;
                }
                let (Some(ya), Some(yb)) = (eval(&a.expr, &spec.var, r), eval(&b.expr, &spec.var, r)) else { continue };
                if (ya - yb).abs() > 1e-4 * ya.abs().max(yb.abs()).max(1.0) {
                    continue;
                }
                let y = (ya + yb) / 2.0;
                seen.push(r);
                overlay.points.push(OverlayPoint { x: r, y, color: INTERSECTION_COLOR });
                points.push(json!({"x": r, "y": y}));
            }
            if points.is_empty() {
                lines.push(format!("Skæringspunkter mellem f{} = {} og f{} = {}: ingen i intervallet", i + 1, a.display, j + 1, b.display));
            } else {
                let texts: Vec<String> = points
                    .iter()
                    .map(|p| format!("({}, {})", fmt_da(p["x"].as_f64().unwrap_or(0.0)), fmt_da(p["y"].as_f64().unwrap_or(0.0))))
                    .collect();
                lines.push(format!("Skæringspunkter mellem f{} = {} og f{} = {}: {}", i + 1, a.display, j + 1, b.display, texts.join(", ")));
            }
            intersections_json.push(json!({"curves": [i + 1, j + 1], "points": points}));
        }
    }
    // Tangent at a chosen point of the first curve.
    let mut tangent_json = Value::Null;
    if let Some(x0) = tangent_at {
        if !x0.is_finite() || x0 < spec.from || x0 > spec.to {
            return Err(MathError::input("tangent_at must lie inside the graph interval").into());
        }
        let c = &spec.curves[0];
        let y0 = eval(&c.expr, &spec.var, x0).ok_or_else(|| MathError::input(format!("{} is not defined at x = {}", c.display, fmt_da(x0))))?;
        let slope = derivative_at(&c.expr, &spec.var, x0)
            .ok_or_else(|| MathError::input(format!("the derivative of {} is not defined at x = {}", c.display, fmt_da(x0))))?;
        let b = y0 - slope * x0;
        overlay.tangent = Some(TangentOverlay { x0, y0, slope, color: TANGENT_COLOR });
        overlay.points.push(OverlayPoint { x: x0, y: y0, color: TANGENT_COLOR });
        lines.push(format!("Tangent til f1 = {} i x = {}: y = {}", c.display, fmt_da(x0), fmt_linear(slope, b, &spec.var)));
        tangent_json = json!({"curve": 1, "x": x0, "y": y0, "slope": slope, "intercept": b});
    }
    // Area under the first curve or between the first two curves.
    if area_from.is_some() != area_to.is_some() {
        return Err(MathError::input("Give both area_from and area_to for an area").into());
    }
    let mut area_json = Value::Null;
    if let (Some(a), Some(b)) = (area_from, area_to) {
        if !a.is_finite() || !b.is_finite() || a >= b {
            return Err(MathError::input("The area interval must have finite bounds with area_from < area_to").into());
        }
        if a < spec.from || b > spec.to {
            return Err(MathError::input(format!(
                "The area interval must lie inside the graph interval [{}, {}]",
                fmt_da(spec.from),
                fmt_da(spec.to)
            ))
            .into());
        }
        let between = area_between_flag;
        if between && spec.curves.len() < 2 {
            return Err(MathError::input("Area between curves needs at least two functions").into());
        }
        let c0 = &spec.curves[0];
        let c1 = spec.curves.get(1);
        let val = if between {
            let Some(c1) = c1 else {
                return Err(MathError::input("Area between curves needs at least two functions").into());
            };
            simpson(|x| Some((eval(&c0.expr, &spec.var, x)? - eval(&c1.expr, &spec.var, x)?).abs()), a, b, 2000)
        } else {
            simpson(|x| eval(&c0.expr, &spec.var, x), a, b, 2000)
        }
        .ok_or_else(|| MathError::solve("Could not calculate the area (a function is undefined in the interval)"))?;
        overlay.shade = Some(ShadeOverlay { from: a, to: b, curve_a: 0, curve_b: if between { Some(1) } else { None } });
        if between {
            let c1 = spec.curves.get(1);
            lines.push(format!(
                "Areal mellem f1 = {} og f2 = {} fra x = {} til x = {}: {}",
                c0.display,
                c1.map(|c| c.display.as_str()).unwrap_or(""),
                fmt_da(a),
                fmt_da(b),
                fmt_da(val)
            ));
        } else {
            lines.push(format!("Areal under f1 = {} fra x = {} til x = {}: {}", c0.display, fmt_da(a), fmt_da(b), fmt_da(val)));
        }
        area_json = json!({"from": a, "to": b, "value": val, "between": between});
    }
    if !overlay.points.is_empty() || overlay.tangent.is_some() || overlay.shade.is_some() {
        lines.push(
            "Markeringer: mørkegrøn = nulpunkter, orange = ekstrema, lilla = skæringspunkter, mørkerød = tangent, blå flade = areal.".to_string(),
        );
    }
    let result = json!({
        "roots": roots_json,
        "extrema": extrema_json,
        "intersections": intersections_json,
        "tangent": tangent_json,
        "area": area_json,
    });
    Ok((lines, overlay, result))
}

fn build_value_table(spec: &PlotSpec, table_from: Option<f64>, table_to: Option<f64>, step: Option<f64>) -> Result<Vec<Vec<String>>, CmdError> {
    let from = table_from.unwrap_or(spec.from);
    let to = table_to.unwrap_or(spec.to);
    if !from.is_finite() || !to.is_finite() || from >= to {
        return Err(MathError::input("The table interval must have finite bounds with from < to").into());
    }
    if from < spec.from - 1e-12 || to > spec.to + 1e-12 {
        return Err(
            MathError::input(format!("The table interval must lie inside the graph interval [{}, {}]", fmt_da(spec.from), fmt_da(spec.to))).into()
        );
    }
    let step = step.unwrap_or_else(|| nice_step((to - from) / 10.0));
    if !step.is_finite() || step <= 0.0 {
        return Err(MathError::input("step must be a positive number").into());
    }
    let count = ((to - from) / step).floor() as usize + 1;
    if count > 200 {
        return Err(MathError::limit("The value table would have more than 200 rows; choose a larger step").into());
    }
    let mut rows = Vec::new();
    let mut header = vec![spec.var.clone()];
    header.extend(spec.curves.iter().map(|c| c.display.clone()));
    rows.push(header);
    let mut any_value = false;
    let mut x = from;
    let mut last = from;
    for _ in 0..count {
        if x > to + step * 1e-9 {
            break;
        }
        let mut row = vec![fmt_da(x)];
        for c in &spec.curves {
            match eval(&c.expr, &spec.var, x) {
                Some(y) if y.is_finite() => {
                    any_value = true;
                    row.push(fmt_da(y));
                }
                _ => row.push("–".to_string()),
            }
        }
        rows.push(row);
        last = x;
        x += step;
    }
    if last < to - step * 1e-6 {
        let mut row = vec![fmt_da(to)];
        for c in &spec.curves {
            match eval(&c.expr, &spec.var, to) {
                Some(y) if y.is_finite() => {
                    any_value = true;
                    row.push(fmt_da(y));
                }
                _ => row.push("–".to_string()),
            }
        }
        rows.push(row);
    }
    if !any_value {
        return Err(MathError::solve("No function values could be calculated in the table interval").into());
    }
    Ok(rows)
}

fn png_bytes(img: image::RgbImage) -> Result<Vec<u8>, CmdError> {
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| MathError::internal(format!("Kunne ikke lave billede: {e}")))?;
    Ok(png)
}

fn build_spec_any(s: &mut Session, v: &Value) -> Result<Option<PlotSpec>, CmdError> {
    if functions_param(v).is_some() {
        return build_spec_from_fields(s, v).map(Some);
    }
    if let Some(raw) = v.get("spec").and_then(Value::as_str).filter(|x| !x.trim().is_empty()) {
        return build_spec(s, v, raw, true);
    }
    Ok(None)
}

/// Plot graph: `x^2, -5, 5` → sampled curves as a picture replacing the spec.
/// With no parameters on a selected graph picture, opens the edit form; the
/// edit form submits `functions`, `var`, `from`, `to`, `colors` back here and
/// replaces the selected picture in place.
fn graf(s: &mut Session, v: &Value) -> CmdResult {
    let from_fields = functions_param(v).is_some();
    let from_spec = v.get("spec").and_then(Value::as_str).is_some_and(|x| !x.trim().is_empty());
    if !from_fields
        && !from_spec
        && let Some((_, stored)) = selected_graph(s)
    {
        request_graph_form(s, "math.graf", "Rediger graf", &stored, Vec::new());
        s.status = "Graph editor opened".to_string();
        return sel_result(s);
    }
    let mut replace_range = None;
    let spec = if from_fields {
        build_spec_from_fields(s, v)?
    } else if from_spec {
        let raw = v.get("spec").and_then(Value::as_str).unwrap_or("").to_string();
        match build_spec(s, v, &raw, true)? {
            Some(sp) => sp,
            None => return sel_result(s),
        }
    } else {
        let (raw, range) = match math_input(s)? {
            (t, Target::Doc(range)) => (t, range),
            (t, Target::Math) => {
                // Highlight inside an equation: the graph goes after it.
                s.run("equation.exit", &json!({"before": false}))?;
                (t, None)
            }
        };
        replace_range = range;
        match build_spec(s, v, &raw, false)? {
            Some(sp) => sp,
            None => return sel_result(s),
        }
    };
    let series = sample_spec(s, &spec)?;
    let img = render_with(spec.from, spec.to, &series, &spec.colors, &Overlay::default());
    let png = png_bytes(img)?;
    let alt = encode_graph_alt(&spec);
    let width = optional_number(v, "width")?.unwrap_or(450.0) as f32;
    let data = super::insert::base64_encode(&png);
    // A selected spec, graph picture or equation at the caret is replaced
    // by the new picture. Form-field insertion only replaces a single
    // selected graph picture; any broader selection is collapsed so text
    // and other objects are never deleted by an edit submission.
    if from_fields && selected_graph(s).is_none() {
        s.sel = Selection::caret(s.sel.ordered().1);
    }
    if let Some((a, b)) = replace_range {
        s.sel = Selection { anchor: a, focus: b };
    }
    s.run("insert.picture", &json!({"data": data, "width": width, "alt": alt}))?;
    s.status = "Graph inserted".to_string();
    sel_result(s)
}

/// Edit graph button: open a prefilled graph form for the selected editable
/// graph, or a new-graph form when no graph is selected.
fn graf_rediger(s: &mut Session, _: &Value) -> CmdResult {
    let stored = selected_graph(s).map(|(_, st)| st).unwrap_or_else(StoredGraph::default_new);
    request_graph_form(s, "math.graf", "Rediger graf", &stored, Vec::new());
    s.status = "Graph editor opened".to_string();
    sel_result(s)
}

/// Analyze graph: roots, extrema, intersections, optional tangent and area.
/// On a selected graph without parameters, opens a prefilled analysis form;
/// the form submits back into this command with `functions`, interval,
/// colors and optional tangent/area fields.
fn grafanalyse(s: &mut Session, v: &Value) -> CmdResult {
    let from_params = functions_param(v).is_some() || v.get("spec").and_then(Value::as_str).is_some_and(|x| !x.trim().is_empty());
    let mut replace_range = None;
    let spec = if from_params {
        match build_spec_any(s, v)? {
            Some(sp) => sp,
            None => return sel_result(s),
        }
    } else if let Some((_, stored)) = selected_graph(s) {
        let extra = default_analysis_fields(&stored, stored.functions.len() >= 2);
        request_graph_form(s, "math.grafanalyse", "Analysér graf", &stored, extra);
        s.status = "Graph analysis".to_string();
        return sel_result(s);
    } else {
        match math_input(s) {
            Ok((t, Target::Doc(range))) => {
                replace_range = range;
                match build_spec(s, v, &t, false)? {
                    Some(sp) => sp,
                    None => return sel_result(s),
                }
            }
            Ok((t, Target::Math)) => {
                s.run("equation.exit", &json!({"before": false}))?;
                match build_spec(s, v, &t, false)? {
                    Some(sp) => sp,
                    None => return sel_result(s),
                }
            }
            Err(_) => {
                let stored = StoredGraph::default_new();
                let extra = default_analysis_fields(&stored, false);
                request_graph_form(s, "math.grafanalyse", "Analysér graf", &stored, extra);
                s.status = "Graph analysis".to_string();
                return sel_result(s);
            }
        }
    };
    if let Some((a, b)) = replace_range {
        s.sel = Selection { anchor: a, focus: b };
    }
    ensure_numeric_graph(s, &spec)?;
    let tangent_at = match optional_number(v, "tangent_at")? {
        Some(x) => Some(x),
        None => optional_number(v, "x0")?,
    };
    let area_from = optional_number(v, "area_from")?;
    let area_to = optional_number(v, "area_to")?;
    let area_between = optional_bool(v, "area_between")?.unwrap_or(spec.curves.len() >= 2);
    let (lines, overlay, result) = analyze_spec(&spec, tangent_at, area_from, area_to, area_between)?;
    let series = sample_spec(s, &spec)?;
    let img = render_with(spec.from, spec.to, &series, &spec.colors, &overlay);
    let png = png_bytes(img)?;
    let alt = encode_graph_alt(&spec);
    let data = super::insert::base64_encode(&png);
    // Replaces a single selected graph or an explicit selected spec/equation;
    // otherwise collapse a broad selection so text is not deleted.
    if from_params && selected_graph(s).is_none() {
        s.sel = Selection::caret(s.sel.ordered().1);
    }
    s.run("insert.picture", &json!({"data": data, "width": 450.0, "alt": alt}))?;
    super::statistics::insert_lines(s, &lines)?;
    s.status = "Graph analyzed".to_string();
    let mut out = result;
    if let Value::Object(ref mut map) = out {
        map.insert("text".into(), json!(lines.join("\n")));
    }
    Ok(out)
}

fn value_table_fields(stored: &StoredGraph) -> Vec<Value> {
    let step = nice_step((stored.to - stored.from) / 10.0);
    vec![
        json!({"key": "table_from", "label": "Tabel fra x =", "default": fmt_da(stored.from), "multiline": false}),
        json!({"key": "table_to", "label": "Tabel til x =", "default": fmt_da(stored.to), "multiline": false}),
        json!({"key": "step", "label": "Trin", "default": fmt_da(step), "multiline": false}),
    ]
}

/// Value table: insert a document table with x and function values. On a
/// selected graph it uses the stored spec directly; without input it opens
/// a prefilled form.
fn vaerditabel(s: &mut Session, v: &Value) -> CmdResult {
    let from_params = functions_param(v).is_some() || v.get("spec").and_then(Value::as_str).is_some_and(|x| !x.trim().is_empty());
    let spec = if from_params {
        match build_spec_any(s, v)? {
            Some(sp) => sp,
            None => return sel_result(s),
        }
    } else if let Some((_, stored)) = selected_graph(s) {
        stored_to_spec(s, &stored)?
    } else {
        match math_input(s) {
            Ok((t, Target::Doc(_))) => match build_spec(s, v, &t, false)? {
                Some(sp) => sp,
                None => return sel_result(s),
            },
            Ok((t, Target::Math)) => {
                s.run("equation.exit", &json!({"before": false}))?;
                match build_spec(s, v, &t, false)? {
                    Some(sp) => sp,
                    None => return sel_result(s),
                }
            }
            Err(_) => {
                let stored = StoredGraph::default_new();
                let extra = value_table_fields(&stored);
                request_graph_form(s, "math.vaerditabel", "Værditabel", &stored, extra);
                s.status = "Value table".to_string();
                return sel_result(s);
            }
        }
    };
    ensure_numeric_graph(s, &spec)?;
    let table_from = optional_number(v, "table_from")?;
    let table_to = optional_number(v, "table_to")?;
    let step = optional_number(v, "step")?;
    let rows = build_value_table(&spec, table_from, table_to, step)?;
    let title =
        format!("Værditabel for {} ({})", spec.curves.iter().map(|c| c.display.as_str()).collect::<Vec<_>>().join(" ; "), fmt_spec_range(&spec));
    super::statistics::insert_lines(s, &[title])?;
    super::statistics::insert_table(s, &rows, true)?;
    s.status = "Value table inserted".to_string();
    Ok(json!({
        "columns": rows.first().cloned().unwrap_or_default(),
        "rows": rows.iter().skip(1).collect::<Vec<_>>(),
        "rowCount": rows.len().saturating_sub(1),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wordcraft_doc::{Block, Document};

    #[test]
    fn spec_parses_ranges_and_prefixes() {
        let (c, from, to) = parse_spec("x^2, -5, 5").unwrap();
        assert_eq!((c, from, to), (vec!["x^2".to_string()], -5.0, 5.0));
        let (c, from, to) = parse_spec("f(x)=x^2; sin(x), 0, 6").unwrap();
        assert_eq!((c.len(), from, to), (2, 0.0, 6.0));
        let (c, from, to) = parse_spec("2,5*x").unwrap();
        assert_eq!((c, from, to), (vec!["2,5*x".to_string()], -10.0, 10.0));
        let (c, from, to) = parse_spec("x^2, -2,5, 2,5").unwrap();
        assert_eq!((c, from, to), (vec!["x^2".to_string()], -2.5, 2.5));
        let (c, from, to) = parse_spec("x^2; 2*x, -1,5, 1,5").unwrap();
        assert_eq!((c, from, to), (vec!["x^2".to_string(), "2*x".to_string()], -1.5, 1.5));
        assert!(parse_spec("").is_err());
        assert!(parse_spec("x^2, 5, -5").is_err());
        assert!(parse_spec("a; b; c; d").is_err());
    }

    #[test]
    fn prefix_strips_names() {
        assert_eq!(strip_prefix("f(x)=x^2"), (Some("x".to_string()), "x^2".to_string()));
        assert_eq!(strip_prefix("y=x^2"), (Some("y".to_string()), "x^2".to_string()));
        assert_eq!(strip_prefix("x^2"), (None, "x^2".to_string()));
        assert_eq!(strip_prefix("x=2"), (Some("x".to_string()), "2".to_string()));
        assert_eq!(strip_prefix("xy=2").1, String::new());
    }

    #[test]
    fn points_parse_gaps_and_words() {
        let pts = parse_points("[[[0.0,0.0]],[],[[1.0,1.895494b0]],[[2.0,inf]]]").unwrap();
        assert_eq!(pts.len(), 4);
        assert_eq!(pts[0], Some((0.0, 0.0)));
        assert_eq!(pts[1], None);
        assert_eq!(pts[2], Some((1.0, 1.895494)));
        assert_eq!(pts[3], None);
        assert_eq!(parse_points("nonsense").unwrap_err().kind(), crate::MathErrorKind::Internal);
        assert_eq!(parse_points("[]").unwrap_err().kind(), crate::MathErrorKind::Solve);
    }

    #[test]
    fn ticks_are_danish_and_nice() {
        assert_eq!(fmt_tick(2.5, 0.5), "2,5");
        assert_eq!(fmt_tick(0.0, 0.5), "0");
        assert!((nice_step(3.3) - 5.0).abs() < 1e-9);
        assert!((nice_step(0.7) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn pole_jump_is_not_drawn() {
        // 1/x over [-1,1]: the middle segment leaps the whole range.
        let curve: Vec<Option<(f64, f64)>> = [-1.0, -0.5, -0.01, 0.01, 0.5, 1.0].iter().map(|x| Some((*x, 1.0 / x))).collect();
        let img = render(-1.0, 1.0, &[curve]);
        // Middle column around x=0 must stay background white, not a blue streak.
        let px = img.get_pixel(450, 300);
        assert_eq!(px.0, [255, 255, 255]);
    }

    #[test]
    fn render_is_a_real_png() {
        let curve: Vec<Option<(f64, f64)>> = (-120..=120).map(|i| Some((i as f64 / 12.0, (i as f64 / 12.0).powi(2)))).collect();
        let img = render(-10.0, 10.0, &[curve]);
        assert_eq!((img.width(), img.height()), (IMG_W, IMG_H));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        assert_eq!(&png[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        assert!(png.len() > 4000);
        let back = image::load_from_memory(&png).unwrap();
        assert_eq!((back.width(), back.height()), (IMG_W, IMG_H));
    }

    #[test]
    #[ignore]
    fn sampling_hits_maxima() {
        let s = Session::new(Document::new());
        let expr = parse_checked("x^2", &[]).unwrap();
        let pts = sample(&s, &base_prelude(), &[], "x", &expr, -2.0, 2.0).unwrap();
        assert_eq!(pts.len(), SAMPLES);
        let n = pts.iter().flatten().count();
        assert!(n > SAMPLES - 4, "got {n}");
        let mid = pts[SAMPLES / 2].unwrap();
        assert!(mid.1.abs() < 0.01, "got {mid:?}");
    }

    #[test]
    #[ignore]
    fn graf_replaces_selection_with_picture() {
        use serde_json::json;
        let mut s = Session::new(Document::new());
        s.run("text.insert", &json!({"text": "x^2, -3, 3", "raw": true})).unwrap();
        s.run("select.all", &json!({})).unwrap();
        let before = s.doc.media.len();
        s.run("math.graf", &json!({})).unwrap();
        assert!(s.doc.media.len() > before);
        assert!(s.status.contains("Graph"));
    }

    fn select_graph(s: &mut Session, which: usize) -> Pos {
        let story = wordcraft_doc::StoryRef::Body;
        let mut seen = 0usize;
        for path in s.doc.para_paths(story) {
            let Some(p) = s.doc.para(story, &path) else { continue };
            for off in p.object_offsets() {
                if let Some(InlineObject::Image { alt, .. }) = p.object_at(off)
                    && alt.contains(GRAPH_MARKER)
                {
                    if seen == which {
                        let pos = Pos { story, path: path.clone(), off };
                        s.sel = Selection { anchor: pos.clone(), focus: Pos { story, path, off: off + wordcraft_doc::para::OBJ.len_utf8() } };
                        return pos;
                    }
                    seen += 1;
                }
            }
        }
        panic!("graph image {which} not found");
    }

    fn graph_alts(s: &Session) -> Vec<String> {
        let mut out = Vec::new();
        s.doc.objects_in_reading_order(&mut |o| {
            if let InlineObject::Image { alt, .. } = o
                && alt.contains(GRAPH_MARKER)
            {
                out.push(alt.clone());
            }
        });
        out
    }

    fn document_text(s: &Session) -> String {
        s.doc.plain_text(wordcraft_doc::StoryRef::Body)
    }

    fn image_has_color(img: &image::RgbImage, c: [u8; 3]) -> bool {
        img.pixels().any(|p| p.0 == c)
    }

    fn graph_media_bytes(s: &Session) -> Vec<u8> {
        let story = wordcraft_doc::StoryRef::Body;
        for path in s.doc.para_paths(story) {
            let Some(p) = s.doc.para(story, &path) else { continue };
            for off in p.object_offsets() {
                if let Some(InlineObject::Image { media, alt, .. }) = p.object_at(off)
                    && alt.contains(GRAPH_MARKER)
                {
                    return s.doc.media[media].as_ref().clone();
                }
            }
        }
        panic!("no graph image");
    }

    #[test]
    fn graph_spec_survives_docx_and_reopens_for_edit() {
        use serde_json::json;
        let mut s = Session::new(Document::new());
        s.run("math.graf", &json!({"functions": "x^2; 2*x", "var": "x", "from": "-5", "to": "5", "colors": "#ff0000, #00ff00"})).unwrap();
        let (_, stored) = selected_graph(&s).expect("new graph is stored and selected");
        assert_eq!(stored.functions, vec!["x^2".to_string(), "2*x".to_string()]);
        assert_eq!(stored.var, "x");
        assert_eq!((stored.from, stored.to), (-5.0, 5.0));
        assert_eq!(stored.colors, vec![[255, 0, 0], [0, 255, 0]]);
        let human = &graph_alts(&s)[0];
        assert!(human.starts_with("Graph: x^2, 2*x"), "human alt prefix lost: {human}");

        let bytes = wordcraft_docx::write(&s.doc).expect("docx write");
        let back = wordcraft_docx::read(&bytes).expect("docx read");
        let mut reopened = Session::new(back);
        select_graph(&mut reopened, 0);
        reopened.run("math.graf", &json!({})).unwrap();
        let req = reopened.ui_requests.last().expect("edit form request");
        assert_eq!(req["open"], "mathForm");
        assert_eq!(req["command"], "math.graf");
        assert_eq!(req["title"], "Rediger graf");
        let fields = req["fields"].as_array().expect("fields");
        let default = |key: &str| fields.iter().find(|f| f["key"] == key).and_then(|f| f["default"].as_str()).unwrap_or("").to_string();
        assert_eq!(default("functions"), "x^2; 2*x");
        assert_eq!(default("var"), "x");
        assert_eq!(default("from"), "-5");
        assert_eq!(default("to"), "5");
        assert_eq!(default("colors"), "#ff0000, #00ff00");
        assert_eq!(graph_alts(&reopened).len(), 1);

        reopened.run("math.graf", &json!({"functions": "x^3", "var": "x", "from": "-2", "to": "2", "colors": "#123456"})).unwrap();
        let alts = graph_alts(&reopened);
        assert_eq!(alts.len(), 1, "old graph should be replaced, not duplicated");
        let (_, edited) = selected_graph(&reopened).expect("edited graph selected");
        assert_eq!(edited.functions, vec!["x^3".to_string()]);
        assert_eq!((edited.from, edited.to), (-2.0, 2.0));
        assert_eq!(edited.colors, vec![[0x12, 0x34, 0x56]]);

        // The edit button also opens a form on a selected graph or defaults.
        let mut fresh = Session::new(Document::new());
        fresh.run("math.grafrediger", &json!({})).unwrap();
        let req = fresh.ui_requests.last().expect("new graph form");
        assert_eq!(req["command"], "math.graf");
        let fields = req["fields"].as_array().unwrap();
        assert!(fields.iter().any(|f| f["key"] == "functions" && f["default"] == "x^2"));
    }

    #[test]
    fn graph_analysis_computes_and_marks_roots_extrema_intersections_tangent_area() {
        use serde_json::json;
        let mut s = Session::new(Document::new());
        let r = s
            .run(
                "math.grafanalyse",
                &json!({
                    "functions": "x^2-4; 2*x",
                    "var": "x",
                    "from": "-5",
                    "to": "5",
                    "colors": "#000000, #0000ff",
                    "tangent_at": "1",
                    "area_from": "0",
                    "area_to": "2",
                    "area_between": "ja",
                }),
            )
            .unwrap();
        let roots = r["roots"].as_array().unwrap();
        let r1: Vec<f64> = roots[0]["roots"].as_array().unwrap().iter().map(|p| p["x"].as_f64().unwrap()).collect();
        assert_eq!(r1.len(), 2, "{r}");
        assert!((r1[0] + 2.0).abs() < 1e-6 && (r1[1] - 2.0).abs() < 1e-6, "{r}");
        let r2: Vec<f64> = roots[1]["roots"].as_array().unwrap().iter().map(|p| p["x"].as_f64().unwrap()).collect();
        assert_eq!(r2.len(), 1, "{r}");
        assert!(r2[0].abs() < 1e-6, "{r}");

        let ext = &r["extrema"][0]["extrema"].as_array().unwrap()[0];
        assert_eq!(ext["type"], "minimum");
        assert!(ext["x"].as_f64().unwrap().abs() < 1e-5, "{r}");
        assert!((ext["y"].as_f64().unwrap() + 4.0).abs() < 1e-5, "{r}");

        let pts = r["intersections"][0]["points"].as_array().unwrap();
        assert_eq!(pts.len(), 2, "{r}");
        let xs: Vec<f64> = pts.iter().map(|p| p["x"].as_f64().unwrap()).collect();
        assert!((xs[0] - (1.0 - 5f64.sqrt())).abs() < 1e-5, "{r}");
        assert!((xs[1] - (1.0 + 5f64.sqrt())).abs() < 1e-5, "{r}");
        assert!((pts[0]["y"].as_f64().unwrap() - 2.0 * xs[0]).abs() < 1e-5, "{r}");

        let tan = &r["tangent"];
        assert!((tan["x"].as_f64().unwrap() - 1.0).abs() < 1e-6, "{r}");
        assert!((tan["y"].as_f64().unwrap() + 3.0).abs() < 1e-5, "{r}");
        assert!((tan["slope"].as_f64().unwrap() - 2.0).abs() < 1e-5, "{r}");
        assert!((tan["intercept"].as_f64().unwrap() + 5.0).abs() < 1e-5, "{r}");

        let area = &r["area"];
        assert_eq!(area["between"], true);
        assert!((area["value"].as_f64().unwrap() - 28.0 / 3.0).abs() < 2e-3, "{r}");

        let text = document_text(&s);
        for needle in ["Grafanalyse", "Nulpunkter", "minimum", "Skæringspunkter", "Tangent til f1", "y = 2x - 5", "Areal mellem f1", "Markeringer"] {
            assert!(text.contains(needle), "missing {needle:?} in {text}");
        }
        assert_eq!(graph_alts(&s).len(), 1, "annotated graph should be present");
        select_graph(&mut s, 0);
        let (_, stored) = selected_graph(&s).expect("annotated graph keeps editable spec");
        assert_eq!(stored.functions, vec!["x^2-4".to_string(), "2*x".to_string()]);
        let bytes = graph_media_bytes(&s);
        let img = image::load_from_memory(&bytes).expect("png").to_rgb8();
        for color in [SHADE_COLOR, ROOT_COLOR, EXTREMUM_COLOR, INTERSECTION_COLOR, TANGENT_COLOR] {
            assert!(image_has_color(&img, color), "analysis overlay color {color:?} not drawn");
        }

        let mut under = Session::new(Document::new());
        let r = under
            .run(
                "math.grafanalyse",
                &json!({"functions": "x^2-4", "var": "x", "from": "-5", "to": "5", "area_from": "0", "area_to": "2", "area_between": "nej"}),
            )
            .unwrap();
        assert_eq!(r["area"]["between"], false);
        assert!((r["area"]["value"].as_f64().unwrap() + 16.0 / 3.0).abs() < 2e-3, "{r}");
        assert!(document_text(&under).contains("Areal under f1"));

        // The Analyze button on a selected graph opens a prefilled form.
        let mut g = Session::new(Document::new());
        g.run("math.graf", &json!({"functions": "x^2", "var": "x", "from": "-2", "to": "2"})).unwrap();
        g.run("math.grafanalyse", &json!({})).unwrap();
        let req = g.ui_requests.last().expect("analysis form");
        assert_eq!(req["command"], "math.grafanalyse");
        let fields = req["fields"].as_array().unwrap();
        assert!(fields.iter().any(|f| f["key"] == "functions" && f["default"] == "x^2"));
        assert!(fields.iter().any(|f| f["key"] == "tangent_at"));
        assert_eq!(graph_alts(&g).len(), 1, "opening analysis form must not change the graph");
    }

    #[test]
    fn value_table_inserts_document_table_and_works_from_selected_graph() {
        use serde_json::json;
        let mut s = Session::new(Document::new());
        let r = s.run("math.vaerditabel", &json!({"functions": "x^2; 2*x", "var": "x", "from": "-2", "to": "2", "step": "1"})).unwrap();
        assert_eq!(r["columns"], json!(["x", "x^2", "2*x"]));
        assert_eq!(r["rowCount"], 5);
        assert_eq!(r["rows"][0], json!(["-2", "4", "-4"]));
        assert_eq!(r["rows"][2], json!(["0", "0", "0"]));
        assert_eq!(r["rows"][4], json!(["2", "4", "4"]));
        assert!(s.doc.body.iter().any(|b| matches!(&**b, Block::Table(_))), "value table missing");
        let mut cell_text = String::new();
        for b in s.doc.body.iter() {
            if let Block::Table(t) = &**b {
                for row in &t.rows {
                    for cell in &row.cells {
                        for cb in &cell.blocks {
                            if let Some(p) = cb.as_para() {
                                cell_text.push_str(&p.plain_text());
                                cell_text.push('|');
                            }
                        }
                    }
                }
            }
        }
        assert!(cell_text.contains("x^2|"), "{cell_text}");
        assert!(cell_text.contains("-2|4|-4|"), "{cell_text}");

        let mut g = Session::new(Document::new());
        g.run("math.graf", &json!({"functions": "x^2", "var": "x", "from": "-2", "to": "2"})).unwrap();
        assert!(selected_graph(&g).is_some());
        let r = g.run("math.vaerditabel", &json!({})).unwrap();
        assert_eq!(r["columns"], json!(["x", "x^2"]));
        assert_eq!(r["rowCount"], 9, "default step for -2..2 is 0,5, giving 9 rows with endpoint");
        assert!(r["rows"].as_array().unwrap().iter().any(|row| row[0] == "0,5" && row[1] == "0,25"), "{r}");
        assert_eq!(graph_alts(&g).len(), 1, "value table must not remove the graph");
        assert!(document_text(&g).contains("Værditabel for x^2"));

        let mut fresh = Session::new(Document::new());
        fresh.run("math.vaerditabel", &json!({})).unwrap();
        let req = fresh.ui_requests.last().expect("value table form");
        assert_eq!(req["command"], "math.vaerditabel");
        assert!(req["fields"].as_array().unwrap().iter().any(|f| f["key"] == "step"));
    }

    #[test]
    fn select_all_and_broad_selections_are_never_deleted_by_graph_forms() {
        use serde_json::json;
        let mut s = Session::new(Document::new());
        s.run("text.insert", &json!({"text": "Hello world ", "raw": true})).unwrap();
        s.run("math.graf", &json!({"functions": "x^2", "var": "x", "from": "-2", "to": "2"})).unwrap();
        s.run("select.all", &json!({})).unwrap();
        // Select All is not a single graph object: the graph command must not
        // open the edit form as if only the picture were selected, and a
        // failure must leave the document untouched.
        let _ = s.run("math.graf", &json!({}));
        let text = document_text(&s);
        assert!(text.contains("Hello world"), "Select All edit deleted text: {text:?}");
        assert_eq!(graph_alts(&s).len(), 1);

        // Submitting form-style fields while everything is selected inserts
        // at the end instead of deleting the whole document.
        s.run("select.all", &json!({})).unwrap();
        s.run("math.graf", &json!({"functions": "x^3", "var": "x", "from": "-2", "to": "2"})).unwrap();
        let text = document_text(&s);
        assert!(text.contains("Hello world"), "form submit deleted text: {text:?}");
        assert_eq!(graph_alts(&s).len(), 2, "new graph should be inserted, old graph kept");

        s.run("select.all", &json!({})).unwrap();
        s.run("math.grafanalyse", &json!({"functions": "x^2", "var": "x", "from": "-1", "to": "1"})).unwrap();
        let text = document_text(&s);
        assert!(text.contains("Hello world"), "analysis deleted text: {text:?}");
        assert!(text.contains("Grafanalyse"), "analysis text missing");
        assert_eq!(graph_alts(&s).len(), 3);
    }

    fn extrema_list(functions: &str, from: f64, to: f64) -> Vec<(String, f64)> {
        use serde_json::json;
        let mut s = Session::new(Document::new());
        let r = s.run("math.grafanalyse", &json!({"functions": functions, "var": "x", "from": from, "to": to, "area_between": "nej"})).unwrap();
        r["extrema"][0]["extrema"].as_array().unwrap().iter().map(|e| (e["type"].as_str().unwrap().to_string(), e["x"].as_f64().unwrap())).collect()
    }

    #[test]
    fn extrema_handle_large_offsets_small_amplitudes_and_are_not_duplicated() {
        let shifted = extrema_list("10000+sin(x)", -5.0, 5.0);
        assert_eq!(shifted.len(), 4, "shifted sin extrema: {shifted:?}");
        assert_eq!(shifted.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), vec!["maksimum", "minimum", "maksimum", "minimum"]);
        assert!((shifted[0].1 + 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-4, "{shifted:?}");
        assert!((shifted[1].1 + std::f64::consts::FRAC_PI_2).abs() < 1e-4, "{shifted:?}");
        assert!((shifted[2].1 - std::f64::consts::FRAC_PI_2).abs() < 1e-4, "{shifted:?}");
        assert!((shifted[3].1 - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-4, "{shifted:?}");

        let tilted = extrema_list("x^2+10000", -5.0, 5.0);
        assert_eq!(tilted.len(), 1, "offset parabola extrema: {tilted:?}");
        assert_eq!(tilted[0].0, "minimum");
        assert!(tilted[0].1.abs() < 1e-5, "{tilted:?}");

        let tiny = extrema_list("0.0001*sin(x)", -5.0, 5.0);
        assert_eq!(tiny.len(), 4, "tiny amplitude extrema: {tiny:?}");
    }

    #[test]
    fn analysis_rejects_unsupported_functions_and_accepts_x0_tangent_alias() {
        use serde_json::json;
        let mut s = Session::new(Document::new());
        let err = s.run("math.grafanalyse", &json!({"functions": "erf(x)", "var": "x", "from": "-2", "to": "2", "area_between": "nej"})).unwrap_err();
        assert!(err.to_string().contains("Kan ikke evaluere"), "unexpected error: {err}");
        let err = s.run("math.vaerditabel", &json!({"functions": "sec(x)", "var": "x", "from": "-2", "to": "2"})).unwrap_err();
        assert!(err.to_string().contains("Kan ikke evaluere"), "unexpected error: {err}");

        let r =
            s.run("math.grafanalyse", &json!({"functions": "x^2", "var": "x", "from": "-2", "to": "2", "x0": "1", "area_between": "nej"})).unwrap();
        assert!((r["tangent"]["x"].as_f64().unwrap() - 1.0).abs() < 1e-6, "{r}");
        assert!((r["tangent"]["slope"].as_f64().unwrap() - 2.0).abs() < 1e-5, "{r}");
        assert!((r["tangent"]["y"].as_f64().unwrap() - 1.0).abs() < 1e-5, "{r}");
    }

    #[test]
    fn e_curve_uses_x_without_a_maxima_probe() {
        let mut s = Session::new(Document::new());
        let spec = build_spec(&mut s, &json!({}), "e^x, -1, 1", true).expect("spec").expect("one variable");
        assert_eq!(spec.var, "x");
        assert_eq!(spec.curves.len(), 1);
        assert_eq!(crate::math::codegen::to_maxima(&spec.curves[0].expr), "%e^x");
        let mut s = Session::new(Document::new());
        let spec = build_spec(&mut s, &json!({}), "f(e)=2*e, -1, 1", true).expect("spec").expect("hinted variable");
        assert_eq!(spec.var, "e");
        assert_eq!(crate::math::codegen::to_maxima(&spec.curves[0].expr), "2*e");
    }
}
