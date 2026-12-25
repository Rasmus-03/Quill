//! Structured result model for Maxima answers (phase 4 / P4).
//!
//! `pretty_answer` used to be a chain of string rewrites followed by raw
//! display. The model below keeps the meaning of an answer (no solution,
//! solution list, union, matrix, value/expression, assumption question) and
//! centralises Danish school display, canonical editable text and
//! exact/decimal metadata. Parsing is deliberately tolerant: Maxima output
//! that is not recognised falls back to an expression string.

use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MathResult {
    NoSolution,
    AllValues,
    Latex {
        source: String,
    },
    /// Maxima asked an interactive sign question. The solver commands answer
    /// these automatically; other commands quote the question.
    Assumption {
        question: String,
    },
    Solutions {
        entries: Vec<String>,
        variable: Option<String>,
    },
    Union {
        parts: Vec<String>,
    },
    Matrix {
        rows: Vec<Vec<String>>,
    },
    List {
        items: Vec<String>,
    },
    Equation {
        text: String,
    },
    Value {
        text: String,
        exact: Option<String>,
        decimal: Option<String>,
    },
    Expression {
        text: String,
    },
}

impl MathResult {
    /// Parse an answer after the raw Maxima cleanup (`unbigfloat`, log/ln,
    /// exponents, `1⋅`, multiplication dots, ...). The input is still Maxima
    /// syntax with `.` as decimal separator; `display_da` makes it Danish.
    pub(crate) fn parse_normalized(normalized: &str) -> Self {
        let t = normalized.trim();
        if t.is_empty() {
            return Self::Expression { text: String::new() };
        }
        if t.starts_with("$$") {
            return Self::Latex { source: t.to_string() };
        }
        if t == "[]" {
            return Self::NoSolution;
        }
        if matches!(t, "all" | "All" | "true") {
            return Self::AllValues;
        }
        if let Some(rest) = t.strip_prefix("Maxima asked a question:") {
            return Self::Assumption { question: rest.trim().to_string() };
        }
        if let Some(rest) = t.strip_prefix("%union(").and_then(|r| r.strip_suffix(')')) {
            let parts: Vec<String> = split_top(rest, &[',', ';'])
                .into_iter()
                .map(|p| {
                    let p = p.trim();
                    p.strip_prefix('[').and_then(|x| x.strip_suffix(']')).unwrap_or(p).trim().to_string()
                })
                .collect();
            return Self::Union { parts };
        }
        if let Some(rest) = t.strip_prefix("matrix(").and_then(|r| r.strip_suffix(')')) {
            let rows = split_top(rest, &[',', ';'])
                .into_iter()
                .map(|row| {
                    let row = row.trim();
                    let row = row.strip_prefix('[').and_then(|r| r.strip_suffix(']')).unwrap_or(row);
                    split_top(row, &[',', ';']).into_iter().map(|c| c.trim().to_string()).collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            if rows.iter().all(|r| !r.is_empty() && r.iter().all(|c| !c.is_empty())) {
                return Self::Matrix { rows };
            }
            return Self::Expression { text: t.to_string() };
        }
        if let Some(inner) = t.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            let parts: Vec<String> = split_top(inner, &[',', ';']).into_iter().map(|p| p.trim().to_string()).collect();
            let all_equations = !parts.is_empty() && parts.iter().all(|p| equation_sides(p).is_some());
            if all_equations {
                let variable = solution_variable(&parts);
                return Self::Solutions { entries: parts, variable };
            }
            return Self::List { items: parts };
        }
        if has_top_level_relation(t) {
            return Self::Equation { text: t.to_string() };
        }
        if is_number_literal(t) {
            let (exact, decimal) = exact_decimal(t);
            return Self::Value { text: t.to_string(), exact, decimal };
        }
        Self::Expression { text: t.to_string() }
    }

    /// Parse the Danish display (or canonical text) back into the model.
    /// Decimal commas are turned back into dots before parsing, so a computed
    /// answer such as `0,739` can be edited and used again.
    pub(crate) fn from_display(display: &str) -> Self {
        let t = display.trim();
        if t == "ingen reel løsning" {
            return Self::NoSolution;
        }
        if t == "alle reelle tal" {
            return Self::AllValues;
        }
        if let Some(rest) = t.strip_prefix("Antagelse nødvendig:") {
            return Self::Assumption { question: rest.trim().to_string() };
        }
        if t.starts_with("$$") {
            return Self::Latex { source: t.to_string() };
        }
        let canonical = undanish_decimals(t);
        let union_parts: Vec<String> = canonical.split(" eller ").map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
        if union_parts.len() >= 2 {
            return Self::Union { parts: union_parts };
        }
        Self::parse_normalized(&canonical)
    }

    /// Danish school display: decimal comma in numbers, `[x = 1; x = 2]` for
    /// several solutions (semicolon avoids ambiguity with the decimal comma),
    /// and readable unions.
    pub(crate) fn display_da(&self) -> String {
        match self {
            Self::NoSolution => "ingen reel løsning".to_string(),
            Self::AllValues => "alle reelle tal".to_string(),
            Self::Latex { source } => source.clone(),
            Self::Assumption { question } => format!("Antagelse nødvendig: {question}"),
            Self::Solutions { entries, .. } => {
                let parts: Vec<String> = entries.iter().map(|e| danish_decimals(e)).collect();
                format!("[{}]", parts.join("; "))
            }
            Self::Union { parts } => {
                let parts: Vec<String> = parts.iter().map(|p| danish_decimals(p)).collect();
                parts.join(" eller ")
            }
            Self::Matrix { rows } => {
                let rows: Vec<String> = rows
                    .iter()
                    .map(|row| {
                        let cells: Vec<String> = row.iter().map(|c| danish_decimals(c)).collect();
                        format!("[{}]", cells.join(", "))
                    })
                    .collect();
                format!("matrix({})", rows.join(", "))
            }
            Self::List { items } => {
                let items: Vec<String> = items.iter().map(|i| danish_decimals(i)).collect();
                format!("[{}]", items.join(", "))
            }
            Self::Equation { text } | Self::Expression { text } => danish_decimals(text),
            Self::Value { text, .. } => danish_decimals(text),
        }
    }

    /// Canonical text for editing/recalculation: decimal points rather than
    /// commas, so the school parser reads it the same way as Maxima input.
    /// Display uses `; ` between solutions; editable keeps `, `.
    pub(crate) fn editable(&self) -> String {
        match self {
            Self::NoSolution => "[]".to_string(),
            Self::AllValues => "all".to_string(),
            Self::Latex { source } => source.clone(),
            Self::Assumption { question } => question.clone(),
            Self::Solutions { entries, .. } => format!("[{}]", entries.join(", ")),
            Self::Union { parts } => parts.join(" or "),
            Self::Matrix { rows } => {
                let rows: Vec<String> = rows.iter().map(|r| format!("[{}]", r.join(","))).collect();
                format!("matrix({})", rows.join(","))
            }
            Self::List { items } => format!("[{}]", items.join(",")),
            Self::Equation { text } | Self::Expression { text } => text.clone(),
            Self::Value { text, .. } => text.clone(),
        }
    }

    pub(crate) fn exact(&self) -> Option<String> {
        match self {
            Self::Value { exact, .. } => exact.as_ref().map(|s| danish_decimals(s)),
            _ => None,
        }
    }

    pub(crate) fn decimal(&self) -> Option<String> {
        match self {
            Self::Value { decimal, .. } => decimal.as_ref().map(|s| danish_decimals(s)),
            _ => None,
        }
    }

    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::NoSolution => "noSolution",
            Self::AllValues => "allValues",
            Self::Latex { .. } => "latex",
            Self::Assumption { .. } => "assumption",
            Self::Solutions { .. } => "solutions",
            Self::Union { .. } => "union",
            Self::Matrix { .. } => "matrix",
            Self::List { .. } => "list",
            Self::Equation { .. } => "equation",
            Self::Value { .. } => "value",
            Self::Expression { .. } => "expression",
        }
    }

    /// JSON form for command results and tests.
    pub(crate) fn to_json(&self) -> Value {
        let mut out = json!({
            "kind": self.kind(),
            "display": self.display_da(),
            "editable": self.editable(),
        });
        if let Self::Solutions { entries, variable } = self {
            out["solutions"] = json!(entries.iter().map(|e| danish_decimals(e)).collect::<Vec<_>>());
            if let Some(variable) = variable {
                out["variable"] = json!(variable);
            }
        }
        if let Some(exact) = self.exact() {
            out["exact"] = json!(exact);
        }
        if let Some(decimal) = self.decimal() {
            out["decimal"] = json!(decimal);
        }
        out
    }

    /// Build an assumption display from the error text Maxima produced for a
    /// non-solver command that needed a sign assumption.
    pub(crate) fn assumption_from_error(message: &str) -> Option<Self> {
        let question = message.split_once("Maxima asked a question:").map(|(_, q)| q.trim().to_string())?;
        Some(Self::Assumption { question })
    }
}

/// Decimal point to Danish comma, but only between digits so function names,
/// list separators and property paths are never changed.
pub(crate) fn danish_decimals(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        if c == '.' && i > 0 && i + 1 < chars.len() && chars[i - 1].is_ascii_digit() && chars[i + 1].is_ascii_digit() {
            out.push(',');
        } else {
            out.push(c);
        }
    }
    out
}

/// Normalize display-style solution lists for parsing: `[x = 0,739; x = -2]`
/// (semicolon separator plus Danish decimal commas) becomes the canonical
/// `[x = 0.739, x = -2]`. Other input is returned unchanged.
pub(crate) fn normalize_solution_list_input(source: &str) -> String {
    let t = source.trim();
    let Some(inner) = t.strip_prefix('[').and_then(|r| r.strip_suffix(']')) else {
        return source.to_string();
    };
    if !has_top_level_semicolon(inner) {
        return source.to_string();
    }
    let parts: Vec<String> = split_top(inner, &[';']).into_iter().map(|p| undanish_decimals(p.trim())).collect();
    format!("[{}]", parts.join(", "))
}

fn has_top_level_semicolon(s: &str) -> bool {
    let mut depth = 0usize;
    for c in s.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// Inverse of `danish_decimals` for values edited in the document.
fn undanish_decimals(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        if c == ',' && i > 0 && i + 1 < chars.len() && chars[i - 1].is_ascii_digit() && chars[i + 1].is_ascii_digit() {
            out.push('.');
        } else {
            out.push(c);
        }
    }
    out
}

fn split_top<'a>(s: &'a str, separators: &[char]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 && separators.contains(&c) => {
                out.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out.into_iter().filter(|p| !p.trim().is_empty()).collect()
}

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
                return Some((part[..i].trim(), part[i + 1..].trim()));
            }
            _ => {}
        }
    }
    None
}

fn solution_variable(entries: &[String]) -> Option<String> {
    let mut found: Option<&str> = None;
    for entry in entries {
        let (lhs, _) = equation_sides(entry)?;
        let simple = !lhs.is_empty() && lhs.chars().all(|c| c.is_alphanumeric() || c == '_');
        if !simple {
            return None;
        }
        if let Some(prev) = found {
            if prev != lhs {
                return None;
            }
        } else {
            found = Some(lhs);
        }
    }
    found.map(str::to_string)
}

fn has_top_level_relation(t: &str) -> bool {
    let b = t.as_bytes();
    let mut depth = 0usize;
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'=' | b'<' | b'>' if depth == 0 => {
                if i > 0 && matches!(b[i - 1], b'<' | b'>' | b'=' | b'!') {
                    continue;
                }
                return true;
            }
            _ => {}
        }
    }
    false
}

fn is_number_literal(t: &str) -> bool {
    if t.is_empty() {
        return false;
    }
    if let Some((num, den)) = t.split_once('/') {
        return is_plain_integer(num) && is_plain_integer(den) && den.parse::<i128>().is_ok_and(|d| d != 0);
    }
    if is_plain_integer(t) {
        return true;
    }
    // Decimal or scientific notation: digits with one dot plus optional exponent.
    let lower = t.to_ascii_lowercase();
    let (mantissa, exponent) = match lower.split_once('e') {
        Some((m, e)) => (m, Some(e)),
        None => (lower.as_str(), None),
    };
    if let Some(e) = exponent {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        if e.is_empty() || !e.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
    }
    let mantissa = mantissa.strip_prefix(['+', '-']).unwrap_or(mantissa);
    let mut parts = mantissa.split('.');
    let (Some(a), Some(b), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !a.is_empty() && !b.is_empty() && a.chars().all(|c| c.is_ascii_digit()) && b.chars().all(|c| c.is_ascii_digit())
}

fn is_plain_integer(t: &str) -> bool {
    let t = t.strip_prefix(['+', '-']).unwrap_or(t);
    !t.is_empty() && t.chars().all(|c| c.is_ascii_digit())
}

fn exact_decimal(t: &str) -> (Option<String>, Option<String>) {
    if let Some((num, den)) = t.split_once('/')
        && let Ok(d) = den.parse::<i128>()
        && let Ok(n) = num.parse::<i128>()
        && d != 0
    {
        let value = n as f64 / d as f64;
        return (Some(t.to_string()), Some(format_trimmed(value)));
    }
    if is_plain_integer(t) {
        return (Some(t.to_string()), Some(t.to_string()));
    }
    (None, Some(t.to_string()))
}

fn format_trimmed(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let mut s = format!("{value:.10}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_solution_list_and_renders_danish_decimals() {
        let result = MathResult::parse_normalized("[x = 0.739085,x = -2]");
        assert_eq!(result.kind(), "solutions");
        assert_eq!(result.display_da(), "[x = 0,739085; x = -2]");
        assert_eq!(result.editable(), "[x = 0.739085, x = -2]");
        match &result {
            MathResult::Solutions { variable, entries } => {
                assert_eq!(variable.as_deref(), Some("x"));
                assert_eq!(entries.len(), 2);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn exact_fraction_exposes_exact_and_decimal() {
        let result = MathResult::parse_normalized("3/2");
        assert_eq!(result.kind(), "value");
        assert_eq!(result.display_da(), "3/2");
        assert_eq!(result.exact().as_deref(), Some("3/2"));
        assert_eq!(result.decimal().as_deref(), Some("1,5"));
        let json = result.to_json();
        assert_eq!(json["exact"], "3/2");
        assert_eq!(json["decimal"], "1,5");
        assert_eq!(json["editable"], "3/2");
    }

    #[test]
    fn decimal_value_round_trips_display_edit_recalculate() {
        let result = MathResult::parse_normalized("0.7390851332");
        assert_eq!(result.display_da(), "0,7390851332");
        assert_eq!(result.decimal().as_deref(), Some("0,7390851332"));
        assert_eq!(result.exact(), None);
        let edited = MathResult::from_display(&result.display_da());
        assert_eq!(edited, result);
        assert_eq!(edited.editable(), "0.7390851332");
        // The editable form is valid school input after editing.
        let parsed = crate::math::pipeline::parse_school_checked(&edited.editable(), &[]).expect("editable value parses");
        assert!(format!("{parsed:?}").contains("0.7390851332"));
    }

    #[test]
    fn solutions_round_trip_through_danish_display() {
        let result = MathResult::parse_normalized("[x = 0.7390851332,x = -2]");
        let display = result.display_da();
        let round = MathResult::from_display(&display);
        assert_eq!(round.display_da(), display);
        assert_eq!(round.editable(), "[x = 0.7390851332, x = -2]");
    }

    #[test]
    fn union_matrix_and_no_solution_are_structured() {
        let union = MathResult::parse_normalized("%union([2*x > 4],[x < -2])");
        assert_eq!(union.kind(), "union");
        assert_eq!(union.display_da(), "2*x > 4 eller x < -2");

        let matrix = MathResult::parse_normalized("matrix([1,2.5],[3,4])");
        assert_eq!(matrix.kind(), "matrix");
        assert_eq!(matrix.display_da(), "matrix([1, 2,5], [3, 4])");

        assert_eq!(MathResult::parse_normalized("[]").display_da(), "ingen reel løsning");
        assert_eq!(MathResult::parse_normalized("all").kind(), "allValues");

        // Integer matrix round-trips through Danish display; multi-part unions do too.
        assert_eq!(MathResult::from_display(&matrix.display_da()).display_da(), matrix.display_da());
        let three = MathResult::parse_normalized("%union([x < -2],[x > -1],[x > 2])");
        assert_eq!(three.display_da(), "x < -2 eller x > -1 eller x > 2");
        assert_eq!(MathResult::from_display(&three.display_da()), three);
    }

    #[test]
    fn display_solution_lists_normalize_for_parsing() {
        // Danish decimal comma inside a semicolon-separated solution list.
        assert_eq!(normalize_solution_list_input("[x = 0,739; x = -2]"), "[x = 0.739, x = -2]");
        assert_eq!(normalize_solution_list_input("[1,2; 3,5; 4]"), "[1.2, 3.5, 4]");
        // Ordinary input is untouched.
        assert_eq!(normalize_solution_list_input("[1, 2, 3]"), "[1, 2, 3]");
        assert_eq!(normalize_solution_list_input("x = 2"), "x = 2");
    }

    #[test]
    fn assumption_question_has_clean_danish_display() {
        let error = "Maxima asked a question: Is x positive, negative or zero?";
        let assumption = MathResult::assumption_from_error(error).expect("question is recognised");
        assert_eq!(assumption.display_da(), "Antagelse nødvendig: Is x positive, negative or zero?");
        assert_eq!(MathResult::from_display(&assumption.display_da()), assumption);
        assert_eq!(MathResult::parse_normalized("Maxima asked a question: Is a positive?").kind(), "assumption");
    }

    #[test]
    fn latex_is_left_untouched() {
        let raw = "$$\\frac{1}{2}$$";
        let result = MathResult::parse_normalized(raw);
        assert_eq!(result.kind(), "latex");
        assert_eq!(result.display_da(), raw);
        assert_eq!(result.editable(), raw);
    }
}
