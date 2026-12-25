//! The expression pipeline: notation normalization → AST → validation.
//!
//! Callers that need Maxima code go through this pipeline and then
//! [`super::codegen`]. Raw `math.maxima` input is the only explicit escape
//! hatch and does not use this module.

use super::ast::{DefinitionAst, Expr};
use super::error::MathError;
use super::parse::{parse_expression, parse_notation, parse_notation_keep_e};
use super::validate::{MAX_DEF_ARGS, MAX_DEFINITION_BYTES, MAX_MAXIMA_EXPR_BYTES, valid_ident, validate_ast_located, validate_definition};

/// Parse and validate input for a math command.
///
/// The parser itself resolves Danish decimal commas, implicit multiplication
/// and function-vs-multiplication (`sin(x)` stays a call, `x(x+1)` and
/// `x2(y)` multiply) while keeping source spans in the original input. The
/// resulting AST is validated, so only allowlisted or defined names can
/// remain as calls. A lone `e` is Euler's number.
pub(crate) fn parse_checked(source: &str, defined: &[String]) -> Result<Expr, MathError> {
    if source.len() > MAX_MAXIMA_EXPR_BYTES {
        return Err(MathError::limit(format!("The expression is longer than {MAX_MAXIMA_EXPR_BYTES} bytes")));
    }
    let expr = parse_notation(source, defined, false)?;
    validate_ast_located(&expr, defined, source)?;
    Ok(expr)
}

/// [`parse_checked`] with a lone `e` kept as a variable instead of Euler's
/// number; used when a graph plots with `e` as the axis variable.
pub(crate) fn parse_checked_keep_e(source: &str, defined: &[String]) -> Result<Expr, MathError> {
    if source.len() > MAX_MAXIMA_EXPR_BYTES {
        return Err(MathError::limit(format!("The expression is longer than {MAX_MAXIMA_EXPR_BYTES} bytes")));
    }
    let expr = parse_notation_keep_e(source, defined, false)?;
    validate_ast_located(&expr, defined, source)?;
    Ok(expr)
}

/// Same pipeline with WordMat-style school letter splitting (`ac` → `a*c`).
/// It parses once: the ordinary pass is not repeated before splitting.
pub(crate) fn parse_school_checked(source: &str, defined: &[String]) -> Result<Expr, MathError> {
    if source.len() > MAX_MAXIMA_EXPR_BYTES {
        return Err(MathError::limit(format!("The expression is longer than {MAX_MAXIMA_EXPR_BYTES} bytes")));
    }
    // Display-style solution lists use `;` between entries and Danish decimal
    // commas inside them; normalize before the school parser sees it.
    let normalized = super::result::normalize_solution_list_input(source);
    let source = normalized.as_str();
    let expr = parse_notation(source, defined, true)?;
    validate_ast_located(&expr, defined, source)?;
    Ok(expr)
}

/// Parse a document selection that must stay raw Maxima syntax: no
/// Danish/letter splitting is applied, but Unicode math is understood by the
/// parser directly. The AST is still validated and rendered by code
/// generation.
pub(crate) fn parse_raw_checked(source: &str, defined: &[String]) -> Result<Expr, MathError> {
    if source.len() > MAX_MAXIMA_EXPR_BYTES {
        return Err(MathError::limit(format!("The expression is longer than {MAX_MAXIMA_EXPR_BYTES} bytes")));
    }
    let expr = parse_expression(source)?;
    validate_ast_located(&expr, defined, source)?;
    Ok(expr)
}

/// Split on top-level commas (ignoring those inside parens/brackets).
pub(crate) fn split_top(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let part = s[start..i].trim();
                if !part.is_empty() {
                    out.push(part.to_string());
                }
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    let part = s[start..].trim();
    if !part.is_empty() {
        out.push(part.to_string());
    }
    out
}

/// Split on top-level commas while keeping Danish decimal commas together.
///
/// A comma directly between two ASCII digits is a decimal comma (`0,5`), not
/// an argument separator. Put whitespace after a separator that follows a
/// number when both numbers are separate arguments, for example
/// `x^2, -2,5, 2,5`.
pub(crate) fn split_top_decimal(s: &str) -> Vec<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let prev_digit = i > 0 && bytes[i - 1].is_ascii_digit();
                let next_digit = bytes.get(i + 1).is_some_and(|b| b.is_ascii_digit());
                if prev_digit && next_digit {
                    continue;
                }
                let part = s[start..i].trim();
                if !part.is_empty() {
                    out.push(part.to_string());
                }
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    let part = s[start..].trim();
    if !part.is_empty() {
        out.push(part.to_string());
    }
    out
}

/// Parse and validate a stored definition (`f(x) := x^2`, `g : 9.82`).
pub(crate) fn parse_definition(stmt: &str, defined: &[String]) -> Result<DefinitionAst, MathError> {
    let stmt = stmt.trim().trim_end_matches(';').trim();
    if stmt.is_empty() {
        return Err(MathError::input("Empty definition"));
    }
    if stmt.len() > MAX_DEFINITION_BYTES {
        return Err(MathError::limit(format!("The definition is longer than {MAX_DEFINITION_BYTES} bytes")));
    }
    let (lhs, rhs) = if let Some(k) = stmt.find(":=") {
        (&stmt[..k], &stmt[k + 2..])
    } else if let Some(k) = stmt.find(':') {
        (&stmt[..k], &stmt[k + 1..])
    } else {
        return Err(MathError::syntax("A definition needs := or :"));
    };
    let lhs = lhs.trim();
    let (name, params) = if let Some(open) = lhs.find('(') {
        if !lhs.ends_with(')') || lhs[open + 1..lhs.len() - 1].contains(['(', ')']) {
            return Err(MathError::syntax("Bad definition name"));
        }
        let name = valid_ident(&lhs[..open]).ok_or_else(|| MathError::syntax("Bad definition name"))?;
        let args = lhs[open + 1..lhs.len() - 1].trim();
        let mut params = Vec::new();
        if !args.is_empty() {
            let parts = split_top(args);
            if parts.len() > MAX_DEF_ARGS {
                return Err(MathError::limit(format!("A definition may take at most {MAX_DEF_ARGS} arguments")));
            }
            for a in parts {
                let a = valid_ident(&a).ok_or_else(|| MathError::syntax("Bad argument name in definition"))?;
                if params.contains(&a) {
                    return Err(MathError::syntax(format!("Duplicate argument \"{a}\" in definition")));
                }
                params.push(a);
            }
        }
        (name, params)
    } else {
        (valid_ident(lhs).ok_or_else(|| MathError::syntax("Bad definition name"))?, Vec::new())
    };
    if rhs.trim().is_empty() {
        return Err(MathError::input("The definition has no right-hand side"));
    }
    let mut allowed = defined.to_vec();
    if !allowed.iter().any(|n| n == &name) {
        allowed.push(name.clone());
    }
    let body = parse_raw_checked(rhs.trim(), &allowed)?;
    let def = DefinitionAst { name, params, body };
    validate_definition(&def, defined)?;
    Ok(def)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_top_keeps_nested_commas_and_drops_empty_parts() {
        assert_eq!(split_top(" a, (b,c), , d "), vec!["a", "(b,c)", "d"]);
        assert_eq!(split_top(""), Vec::<String>::new());
    }

    #[test]
    fn split_top_decimal_keeps_decimal_commas_together() {
        assert_eq!(split_top_decimal("sin(x)/x, x, 0,5"), vec!["sin(x)/x", "x", "0,5"]);
        assert_eq!(split_top_decimal("x+y=3, x-y=0,5"), vec!["x+y=3", "x-y=0,5"]);
        assert_eq!(split_top_decimal("x^2, -2,5, 2,5"), vec!["x^2", "-2,5", "2,5"]);
        assert_eq!(split_top_decimal("sin(x), x, 0,5, 2"), vec!["sin(x)", "x", "0,5", "2"]);
        assert_eq!(split_top_decimal("a, (b,c), [1,5]"), vec!["a", "(b,c)", "[1,5]"]);
    }

    #[test]
    fn parses_and_validates_through_the_pipeline() {
        assert!(parse_checked("2,5*x + sqrt(9) + %pi + x^2", &[]).is_ok());
        assert!(parse_checked("2(x+1)", &[]).is_ok());
        assert!(parse_checked("f(x)", &["f".to_string()]).is_ok());
        assert!(parse_checked("foo(x)", &[]).is_err());
        assert!(parse_raw_checked("foo(x)", &[]).is_err());
        assert!(parse_raw_checked("f(x)", &[]).is_err());
        assert!(parse_raw_checked("x(x+1)", &[]).is_err());
        assert!(parse_checked("√(x+1) + π²", &[]).is_ok());
        assert!(parse_checked("2√(x+1) + x² + 90° + 2π", &[]).is_ok());
        assert!(parse_raw_checked("2,5*x + √9 + π + x²", &[]).is_ok());
        assert!(parse_raw_checked("90°", &[]).is_ok());
        let rendered = super::super::codegen::to_maxima(&parse_checked("√9 + x² + 90°", &[]).expect("unicode pipeline"));
        assert_eq!(rendered, "sqrt(9) + x^2 + 90*%pi/180");
        assert!(parse_checked("√(system(\"id\"))", &[]).is_err());
        assert!(parse_raw_checked("√(system(\"id\"))", &[]).is_err());
        // Command normalization treats a lone letter before `(` as implicit
        // multiplication unless it is a known or defined function.
        assert!(parse_checked("x(x+1)", &[]).is_ok());
        assert!(parse_checked("f(x)", &["f".to_string()]).is_ok());
        let def = parse_definition("f(x) := x^2", &[]).expect("definition");
        assert_eq!(def.name, "f");
        assert_eq!(def.params, vec!["x".to_string()]);
        assert!(parse_definition("linel : 80", &[]).is_err());
    }

    #[test]
    fn direct_parser_handles_school_notation_and_user_names() {
        let maxima = |expr: Expr| super::super::codegen::to_maxima(&expr);
        assert_eq!(maxima(parse_checked("3x + 2(x+1)", &[]).expect("implicit multiplication")), "3*x + 2*(x + 1)");
        assert_eq!(maxima(parse_checked("2sin(x)", &[]).expect("implicit multiplication")), "2*sin(x)");
        assert_eq!(maxima(parse_checked("sin(1,5) + 2,5*x", &[]).expect("decimal comma")), "sin(1.5) + 2.5*x");
        assert_eq!(maxima(parse_checked("x2(y)", &[]).expect("digit-ending factor")), "x2*y");
        assert_eq!(maxima(parse_checked("hastighed*2", &["hastighed".to_string()]).expect("multi-letter variable")), "hastighed*2");
        assert_eq!(maxima(parse_checked("f(2) + x", &["f".to_string()]).expect("user function")), "f(2) + x");
        assert_eq!(maxima(parse_school_checked("3x + 2(x+1) + ac", &[]).expect("school notation")), "3*x + 2*(x + 1) + a*c");
        assert_eq!(maxima(parse_school_checked("sin(1,5)+2pi", &[]).expect("school decimal and pi")), "sin(1.5) + 2*%pi");
        assert_eq!(maxima(parse_school_checked("my_fn(2)+xy", &["my_fn".to_string()]).expect("protected function")), "my_fn(2) + x*y");
        // School constants: a lone `e` is Euler's number and `ln` is the natural log.
        assert_eq!(maxima(parse_checked("ln(e)", &[]).expect("ln(e)")), "log(%e)");
        assert_eq!(maxima(parse_checked("log(8,2)", &[]).expect("log base")), "(log(8)/log(2))");
        assert_eq!(maxima(parse_checked("log(1.5)", &[]).expect("log decimal")), "(log(1.5)/log(10))");
        assert_eq!(maxima(parse_checked("log(10)", &[]).expect("log base 10")), "(log(10)/log(10))");
        assert_eq!(maxima(parse_checked("e^x = 2", &[]).expect("Euler equation")), "%e^x = 2");
        assert_eq!(maxima(parse_checked("e^x", &[]).expect("Euler e")), "%e^x");
        assert_eq!(maxima(parse_school_checked("e^x + ae", &[]).expect("school Euler e")), "%e^x + a*%e");
        assert_eq!(maxima(parse_checked("e + 1", &["e".to_string()]).expect("defined e")), "e + 1");
        assert_eq!(maxima(parse_checked_keep_e("e^2", &[]).expect("kept e")), "e^2");
        assert!(parse_checked("foo(x)", &[]).is_err());
        assert!(parse_checked("system(\"id\")", &[]).is_err());
    }

    #[test]
    fn spans_point_into_the_original_input_and_errors_are_located() {
        let source = "3x + 2(x+1)";
        let expr = parse_checked(source, &[]).expect("parse");
        assert_eq!(expr.span().start, 0);
        assert_eq!(expr.span().end, source.len());
        let err = parse_checked("2 + foo(x)", &[]).unwrap_err();
        let message = err.to_string();
        assert_eq!(err.kind(), crate::MathErrorKind::NotAllowed);
        assert!(message.contains("line 1, column 5"), "{message}");
        assert!(message.contains("foo"), "{message}");
        assert!(message.contains("^^^"), "{message}");
    }
}
