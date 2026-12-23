//! The expression pipeline: notation normalization → AST → validation.
//!
//! Callers that need Maxima code go through this pipeline and then
//! [`super::codegen`]. Raw `math.maxima` input is the only explicit escape
//! hatch and does not use this module.

use super::ast::{DefinitionAst, Expr};
use super::error::MathError;
use super::notation::{dots_ctx, split_idents};
use super::parse::parse_expression;
use super::validate::{MAX_DEF_ARGS, MAX_DEFINITION_BYTES, MAX_MAXIMA_EXPR_BYTES, valid_ident, validate_ast, validate_definition};

/// Normalize, parse and validate input for a math command.
///
/// Notation normalization (`dots_ctx`) resolves the ambiguous school
/// convention: allowlisted functions and the user's defined functions stay
/// calls, while a lone letter or digit-ending name before `(` becomes implicit
/// multiplication. The resulting AST is then validated, so only allowlisted
/// or defined names can remain as calls.
pub(crate) fn parse_checked(source: &str, defined: &[String]) -> Result<Expr, MathError> {
    if source.len() > MAX_MAXIMA_EXPR_BYTES {
        return Err(MathError::limit(format!("The expression is longer than {MAX_MAXIMA_EXPR_BYTES} bytes")));
    }
    let normalized = dots_ctx(source, defined);
    let expr = parse_expression(&normalized)?;
    validate_ast(&expr, defined)?;
    Ok(expr)
}

/// Normalize with the school `split_idents` rule after the ordinary
/// command normalization has passed the pipeline.
pub(crate) fn parse_school_checked(source: &str, defined: &[String]) -> Result<Expr, MathError> {
    let _ = parse_checked(source, defined)?;
    let normalized = split_idents(&dots_ctx(source, defined), defined);
    let expr = parse_expression(&normalized)?;
    validate_ast(&expr, defined)?;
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
    validate_ast(&expr, defined)?;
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
}
