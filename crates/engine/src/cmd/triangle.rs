//! Interactive triangle solver (phase 4): SSS, SAS, ASA/AAS and SSA.
//!
//! Pure Rust with Danish decimal input/output. Angles are in degrees.
//! SSA can be ambiguous (two valid triangles); the solver returns both and
//! labels the ambiguity instead of silently picking one.

use serde_json::{Value, json};

use crate::{CmdError, CmdResult, CommandSpec, Session};

const KEYS: [&str; 6] = ["a", "b", "c", "A", "B", "C"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TriangleSolution {
    /// Sides a, b, c and angles A, B, C (degrees).
    pub sides: [f64; 3],
    pub angles: [f64; 3],
    pub area: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TriangleOutcome {
    pub kind: &'static str,
    pub ambiguous: bool,
    pub solutions: Vec<TriangleSolution>,
}

fn fmt_da(x: f64) -> String {
    super::statistics::fmt_da(x)
}

fn fmt_deg(x: f64) -> String {
    format!("{}°", fmt_da(x))
}

fn angle_from_sides(a: f64, b: f64, c: f64) -> f64 {
    let cos = ((b * b + c * c - a * a) / (2.0 * b * c)).clamp(-1.0, 1.0);
    cos.acos().to_degrees()
}

fn area_of(sides: [f64; 3], angles: [f64; 3]) -> f64 {
    // 0.5 * b * c * sin(A) is stable for all supported shapes.
    0.5 * sides[1] * sides[2] * angles[0].to_radians().sin()
}

fn solution(sides: [f64; 3], angles: [f64; 3]) -> TriangleSolution {
    TriangleSolution { sides, angles, area: area_of(sides, angles).abs() }
}

fn matches_input(input: &[Option<f64>; 6], sol: &TriangleSolution) -> bool {
    for (i, side) in input.iter().take(3).enumerate() {
        if let Some(s) = side {
            let scale = s.abs().max(sol.sides[i].abs()).max(1.0);
            if (sol.sides[i] - s).abs() > 1e-5 * scale {
                return false;
            }
        }
    }
    for (i, angle) in input[3..6].iter().enumerate() {
        if let Some(a) = angle
            && (sol.angles[i] - a).abs() > 1e-4
        {
            return false;
        }
    }
    true
}

fn verify_all(input: &[Option<f64>; 6], sol: &TriangleSolution) -> Result<(), String> {
    if matches_input(input, sol) {
        Ok(())
    } else {
        Err("De givne oplysninger er modstridende".to_string())
    }
}

/// Solve a triangle from up to six knowns. `input` indexes sides a,b,c then
/// angles A,B,C in degrees. Missing/blank values are `None`.
pub fn solve_triangle(input: &[Option<f64>; 6]) -> Result<TriangleOutcome, String> {
    for (i, value) in input.iter().enumerate() {
        let Some(v) = value else { continue };
        if !v.is_finite() {
            return Err(format!("{} skal være et endeligt tal", KEYS[i]));
        }
        if i < 3 && *v <= 0.0 {
            return Err(format!("Side {} skal være positiv", KEYS[i]));
        }
        if i >= 3 && !(0.0 < *v && *v < 180.0) {
            return Err(format!("Vinkel {} skal ligge mellem 0° og 180°", KEYS[i]));
        }
    }
    let known_sides = input[0..3].iter().filter(|v| v.is_some()).count();
    let known_angles = input[3..6].iter().filter(|v| v.is_some()).count();
    if known_sides + known_angles < 3 {
        return Err("Angiv mindst tre kendte størrelser (mindst én side)".to_string());
    }
    if known_sides == 0 {
        return Err("Mindst én side skal være kendt (skalaen kan ellers ikke bestemmes)".to_string());
    }

    // Two or three known angles: find the third angle and scale from a known side.
    if known_angles >= 2 {
        let mut angles = [0.0f64; 3];
        let mut sum = 0.0;
        let mut unknown = None;
        for i in 0..3 {
            if let Some(a) = input[3 + i] {
                angles[i] = a;
                sum += a;
            } else {
                unknown = Some(i);
            }
        }
        if let Some(i) = unknown {
            angles[i] = 180.0 - sum;
            if !(0.0 < angles[i] && angles[i] < 180.0) {
                return Err("Vinklerne kan ikke danne en trekant (summen skal være under 180°)".to_string());
            }
        } else if (sum - 180.0).abs() > 1e-4 {
            return Err("Vinklerne kan ikke danne en trekant (summen skal være 180°)".to_string());
        }
        let Some((side_idx, side_val)) = (0..3).find_map(|i| input[i].map(|v| (i, v))) else {
            return Err("Mindst én side skal være kendt (skalaen kan ellers ikke bestemmes)".to_string());
        };
        let sin_ref = angles[side_idx].to_radians().sin();
        if sin_ref.abs() < 1e-12 {
            return Err("Vinklen ved den kendte side er ugyldig".to_string());
        }
        let scale = side_val / sin_ref;
        let sides = [
            scale * angles[0].to_radians().sin(),
            scale * angles[1].to_radians().sin(),
            scale * angles[2].to_radians().sin(),
        ];
        let sol = solution(sides, angles);
        verify_all(input, &sol)?;
        return Ok(TriangleOutcome { kind: "ASA/AAS", ambiguous: false, solutions: vec![sol] });
    }

    // Three known sides: SSS.
    if known_sides == 3 {
        let sides = [input[0].unwrap_or(0.0), input[1].unwrap_or(0.0), input[2].unwrap_or(0.0)];
        let eps = 1e-9 * sides[0].abs().max(sides[1].abs()).max(sides[2].abs()).max(1.0);
        if sides[0] + sides[1] <= sides[2] + eps || sides[0] + sides[2] <= sides[1] + eps || sides[1] + sides[2] <= sides[0] + eps {
            return Err("Siderne opfylder ikke trekantsuligheden".to_string());
        }
        let angles = [
            angle_from_sides(sides[0], sides[1], sides[2]),
            angle_from_sides(sides[1], sides[0], sides[2]),
            angle_from_sides(sides[2], sides[0], sides[1]),
        ];
        let sol = solution(sides, angles);
        verify_all(input, &sol)?;
        return Ok(TriangleOutcome { kind: "SSS", ambiguous: false, solutions: vec![sol] });
    }

    // Two sides and one angle: SAS when the angle lies between the two sides,
    // otherwise SSA (angle opposite one known side), which may be ambiguous.
    if known_sides == 2 && known_angles == 1 {
        let ai = (0..3).find(|&i| input[3 + i].is_some()).unwrap_or(0);
        let angle = input[3 + ai].unwrap_or(0.0);
        let adj = [(ai + 1) % 3, (ai + 2) % 3];
        if input[adj[0]].is_some() && input[adj[1]].is_some() {
            let s1 = input[adj[0]].unwrap_or(0.0);
            let s2 = input[adj[1]].unwrap_or(0.0);
            let mut sides = [0.0f64; 3];
            sides[adj[0]] = s1;
            sides[adj[1]] = s2;
            sides[ai] = (s1 * s1 + s2 * s2 - 2.0 * s1 * s2 * angle.to_radians().cos()).max(0.0).sqrt();
            if sides[ai] <= 0.0 {
                return Err("SAS-oplysningerne giver ingen gyldig trekant".to_string());
            }
            let angles = [
                angle_from_sides(sides[0], sides[1], sides[2]),
                angle_from_sides(sides[1], sides[0], sides[2]),
                angle_from_sides(sides[2], sides[0], sides[1]),
            ];
            let sol = solution(sides, angles);
            verify_all(input, &sol)?;
            return Ok(TriangleOutcome { kind: "SAS", ambiguous: false, solutions: vec![sol] });
        }
        // SSA: `ai` is the known angle, side `ai` is opposite it.
        if input[ai].is_none() {
            return Err("Oplysningerne er ikke tilstrækkelige: angiv f.eks. SSS, SAS, ASA eller AAS".to_string());
        }
        let s_opp = input[ai].unwrap_or(0.0);
        let other = (0..3).find(|&i| i != ai && input[i].is_some()).unwrap_or((ai + 1) % 3);
        let s_other = input[other].unwrap_or(0.0);
        let ratio = s_other * angle.to_radians().sin() / s_opp;
        if ratio > 1.0 + 1e-9 {
            return Err("Ingen trekant opfylder de givne data (SSA)".to_string());
        }
        let ratio = ratio.clamp(-1.0, 1.0);
        let b1 = ratio.asin().to_degrees();
        let mut candidates = vec![b1];
        let b2 = 180.0 - b1;
        if (b2 - b1).abs() > 1e-7 {
            candidates.push(b2);
        }
        let mut sols = Vec::new();
        for other_angle in candidates {
            if angle + other_angle >= 180.0 - 1e-9 {
                continue;
            }
            let mut angles = [0.0f64; 3];
            angles[ai] = angle;
            angles[other] = other_angle;
            let third = (0..3).find(|&i| i != ai && i != other).unwrap_or(0);
            angles[third] = 180.0 - angle - other_angle;
            if angles.iter().any(|a| *a <= 0.0 || *a >= 180.0) {
                continue;
            }
            let sin_ref = angle.to_radians().sin();
            if sin_ref.abs() < 1e-12 {
                continue;
            }
            let scale = s_opp / sin_ref;
            let sides = [
                scale * angles[0].to_radians().sin(),
                scale * angles[1].to_radians().sin(),
                scale * angles[2].to_radians().sin(),
            ];
            if sides.iter().any(|s| *s <= 0.0 || !s.is_finite()) {
                continue;
            }
            let sol = solution(sides, angles);
            if matches_input(input, &sol) && !sols.iter().any(|existing: &TriangleSolution| {
                (existing.sides[0] - sol.sides[0]).abs() < 1e-6 && (existing.angles[1] - sol.angles[1]).abs() < 1e-6
            }) {
                sols.push(sol);
            }
        }
        if sols.is_empty() {
            return Err("Ingen trekant opfylder de givne data (SSA)".to_string());
        }
        let ambiguous = sols.len() > 1;
        return Ok(TriangleOutcome { kind: if ambiguous { "SSA (tvetydig)" } else { "SSA" }, ambiguous, solutions: sols });
    }

    Err("Oplysningerne er ikke tilstrækkelige: angiv f.eks. SSS, SAS, ASA eller AAS".to_string())
}

fn optional_number(raw: Option<&Value>, key: &str) -> Result<Option<f64>, CmdError> {
    let Some(raw) = raw else { return Ok(None) };
    match raw {
        Value::Null => Ok(None),
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite()).map(Some).ok_or_else(|| CmdError::Params(format!("{key} must be a number"))),
        Value::String(text) => {
            let t = text.trim();
            if t.is_empty() {
                return Ok(None);
            }
            let normalized = t.replace(',', ".");
            let value = normalized.parse::<f64>().map_err(|_| CmdError::Params(format!("{key}: `{text}` er ikke et tal")))?;
            if !value.is_finite() {
                return Err(CmdError::Params(format!("{key} must be a finite number")));
            }
            Ok(Some(value))
        }
        _ => Err(CmdError::Params(format!("{key} must be a number"))),
    }
}

fn form_request(s: &mut Session) -> CmdResult {
    let fields = vec![
        json!({"key": "a", "label": "Side a", "default": "", "multiline": false}),
        json!({"key": "b", "label": "Side b", "default": "", "multiline": false}),
        json!({"key": "c", "label": "Side c", "default": "", "multiline": false}),
        json!({"key": "A", "label": "Vinkel A (°)", "default": "", "multiline": false}),
        json!({"key": "B", "label": "Vinkel B (°)", "default": "", "multiline": false}),
        json!({"key": "C", "label": "Vinkel C (°)", "default": "", "multiline": false}),
    ];
    s.ui_requests.push(json!({"open": "mathForm", "command": "math.trekant", "title": "Trekantsløser", "fields": fields}));
    super::sel_result(s)
}

fn trekant(s: &mut Session, v: &Value) -> CmdResult {
    // A form submission sends the key set even when every field is blank;
    // only a bare button call (`{}`) should open the form.
    let submitted = KEYS.iter().any(|k| v.get(k).is_some());
    if !submitted {
        return form_request(s);
    }
    let mut input = [None; 6];
    for (i, key) in KEYS.iter().enumerate() {
        input[i] = optional_number(v.get(*key), key)?;
    }
    let outcome = solve_triangle(&input).map_err(|e| CmdError::Math(crate::math::error::MathError::input(e)))?;
    let mut lines = Vec::new();
    if outcome.ambiguous {
        lines.push("Trekant (SSA): to mulige løsninger".to_string());
    } else {
        lines.push(format!("Trekant ({})", outcome.kind));
    }
    for (i, sol) in outcome.solutions.iter().enumerate() {
        if outcome.solutions.len() > 1 {
            lines.push(format!("Løsning {}:", i + 1));
        }
        lines.push(format!(
            "a = {}, b = {}, c = {}",
            fmt_da(sol.sides[0]),
            fmt_da(sol.sides[1]),
            fmt_da(sol.sides[2])
        ));
        lines.push(format!(
            "A = {}, B = {}, C = {}",
            fmt_deg(sol.angles[0]),
            fmt_deg(sol.angles[1]),
            fmt_deg(sol.angles[2])
        ));
        lines.push(format!("Areal = {}", fmt_da(sol.area)));
    }
    super::statistics::insert_lines(s, &lines)?;
    s.status = "Trekant løst".to_string();
    let sols: Vec<Value> = outcome
        .solutions
        .iter()
        .map(|sol| {
            json!({
                "a": sol.sides[0], "b": sol.sides[1], "c": sol.sides[2],
                "A": sol.angles[0], "B": sol.angles[1], "C": sol.angles[2],
                "area": sol.area,
            })
        })
        .collect();
    Ok(json!({
        "kind": outcome.kind,
        "ambiguous": outcome.ambiguous,
        "solutions": sols,
        "display": lines.join("\n"),
    }))
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("math.trekant", "Triangle solver", "Math › Geometry", trekant)
            .params(r#"{"a"?, "b"?, "c"?, "A"?, "B"?, "C"? : known sides/angles (degrees); empty opens the form}"#),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use wordcraft_doc::{Document, StoryRef};

    fn known(a: Option<f64>, b: Option<f64>, c: Option<f64>, aa: Option<f64>, bb: Option<f64>, cc: Option<f64>) -> [Option<f64>; 6] {
        [a, b, c, aa, bb, cc]
    }

    fn approx(x: f64, y: f64, eps: f64) {
        assert!((x - y).abs() < eps, "expected {y}, got {x}");
    }

    #[test]
    fn sss_3_4_5_is_right_angled() {
        let out = solve_triangle(&known(Some(3.0), Some(4.0), Some(5.0), None, None, None)).expect("SSS");
        assert_eq!(out.kind, "SSS");
        assert!(!out.ambiguous);
        let sol = out.solutions[0];
        approx(sol.angles[2], 90.0, 1e-6);
        approx(sol.angles[0], 36.8698976, 1e-5);
        approx(sol.angles[1], 53.1301024, 1e-5);
        approx(sol.area, 6.0, 1e-6);
    }

    #[test]
    fn sas_two_sides_and_included_angle() {
        let out = solve_triangle(&known(Some(5.0), Some(7.0), None, None, None, Some(60.0))).expect("SAS");
        assert_eq!(out.kind, "SAS");
        let sol = out.solutions[0];
        approx(sol.sides[2], 39.0f64.sqrt(), 1e-6);
        approx(sol.angles[0] + sol.angles[1] + sol.angles[2], 180.0, 1e-6);
    }

    #[test]
    fn asa_and_aas_scale_from_known_side() {
        // A = 30, B = 60, c = 10 (opposite C = 90).
        let out = solve_triangle(&known(None, None, Some(10.0), Some(30.0), Some(60.0), None)).expect("AAS");
        assert_eq!(out.kind, "ASA/AAS");
        let sol = out.solutions[0];
        approx(sol.angles[2], 90.0, 1e-6);
        approx(sol.sides[0], 5.0, 1e-5);
        approx(sol.sides[1], 10.0 * 3.0f64.sqrt() / 2.0, 1e-5);
        // ASA: A = 50, C = 60, side b = 8 (between A and C).
        let out = solve_triangle(&known(None, Some(8.0), None, Some(50.0), None, Some(60.0))).expect("ASA");
        approx(out.solutions[0].angles[1], 70.0, 1e-6);
    }

    #[test]
    fn ssa_reports_two_solutions_and_no_solution() {
        let out = solve_triangle(&known(Some(5.0), Some(7.0), None, Some(30.0), None, None)).expect("SSA ambiguous");
        assert!(out.ambiguous);
        assert_eq!(out.solutions.len(), 2);
        assert!(out.kind.contains("tvetydig"));
        let out = solve_triangle(&known(Some(2.0), Some(5.0), None, Some(30.0), None, None)).expect_err("SSA impossible");
        assert!(out.contains("SSA"), "{out}");
        let out = solve_triangle(&known(Some(5.0), Some(2.0), None, Some(30.0), None, None)).expect("SSA one solution");
        assert_eq!(out.solutions.len(), 1);
    }

    #[test]
    fn invalid_triangles_and_inconsistent_values_are_rejected() {
        assert!(solve_triangle(&known(Some(1.0), Some(2.0), Some(5.0), None, None, None)).is_err());
        assert!(solve_triangle(&known(None, None, None, Some(50.0), Some(60.0), Some(70.0))).is_err());
        assert!(solve_triangle(&known(Some(-3.0), Some(4.0), Some(5.0), None, None, None)).is_err());
        assert!(solve_triangle(&known(Some(3.0), Some(4.0), Some(5.0), Some(30.0), None, None)).is_err());
        assert!(solve_triangle(&known(Some(3.0), Some(4.0), None, Some(30.0), Some(40.0), Some(50.0))).is_err());
    }

    #[test]
    fn command_form_and_danish_document_output() {
        let mut s = Session::new(Document::new());
        s.run("math.trekant", &json!({})).expect("form request");
        let req = s.ui_requests.last().expect("ui request");
        assert_eq!(req["open"], "mathForm");
        assert_eq!(req["command"], "math.trekant");
        assert_eq!(req["fields"].as_array().map(Vec::len), Some(6));

        let out = s.run("math.trekant", &json!({"a": "3", "b": "4", "c": "5"})).expect("solve");
        assert_eq!(out["kind"], "SSS");
        assert_eq!(out["ambiguous"], false);
        let text = s.doc.plain_text(StoryRef::Body);
        assert!(text.contains("Trekant (SSS)"), "{text}");
        assert!(text.contains("a = 3, b = 4, c = 5"), "{text}");
        assert!(text.contains("C = 90°"), "{text}");
        assert!(text.contains("Areal = 6"), "{text}");

        let out = s.run("math.trekant", &json!({"a": 5, "b": 7, "A": "30"})).expect("SSA");
        assert_eq!(out["ambiguous"], true);
        assert_eq!(out["solutions"].as_array().map(Vec::len), Some(2));
        assert!(out["display"].as_str().is_some_and(|t| t.contains("to mulige løsninger")));
        let err = s.run("math.trekant", &json!({"a": 1, "A": 30})).unwrap_err();
        assert!(err.to_string().contains("mindst tre"), "{err}");

        // A blank form submission is a clear error instead of silently reopening the form.
        let err = s
            .run("math.trekant", &json!({"a": "", "b": "", "c": "", "A": "", "B": "", "C": ""}))
            .unwrap_err();
        assert!(err.to_string().contains("mindst tre"), "{err}");
    }
}
