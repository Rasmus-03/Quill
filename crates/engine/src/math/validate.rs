//! Security validation for ASTs, variable names and stored definitions.
//!
//! Validation is separate from parsing and from Maxima code generation. The
//! only document-derived expressions that may reach Maxima are ASTs that pass
//! this policy: forbidden names are refused, function calls are restricted to
//! an allowlist (plus the user's own definitions), and literals are checked
//! to contain only numeric characters.

use super::ast::{DefinitionAst, Expr, Span};
use super::error::MathError;
use super::parse::located_message;

pub(crate) const MAX_MAXIMA_EXPR_BYTES: usize = 64 * 1024;
pub(crate) const MAX_DEFINITION_BYTES: usize = 64 * 1024;
pub(crate) const MAX_VAR_CHARS: usize = 64;
pub(crate) const MAX_DEF_ARGS: usize = 32;

/// Names that must never appear in document-derived Maxima, even as bare
/// symbols. Function calls are additionally restricted by
/// [`SAFE_MAXIMA_FUNCTIONS`], so a new dangerous function cannot slip through
/// merely because it is missing here.
const DENIED_MAXIMA_NAMES: &[&str] = &[
    "alias",
    "appendfile",
    "apply",
    "apply1",
    "apply2",
    "applyb1",
    "applyb2",
    "ascii",
    "assume",
    "atvalue",
    "batch",
    "batchload",
    "buildq",
    "catch",
    "charlist",
    "close",
    "compfile",
    "concat",
    "declare",
    "defrule",
    "demo",
    "describe",
    "directory",
    "display",
    "eval",
    "eval_string",
    "example",
    "exit",
    "file_length",
    "file_name",
    "file_search",
    "file_search_lisp",
    "file_search_maxima",
    "filename_merge",
    "forget",
    "functions",
    "fundef",
    "funmake",
    "get",
    "getenv",
    "grind",
    "infix",
    "intchar",
    "kill",
    "lambda",
    "let",
    "letsimp",
    "lisp",
    "lispdisp",
    "listfiles",
    "load",
    "loadfile",
    "local",
    "lreduce",
    "macroexpand",
    "map",
    "maplist",
    "matchdeclare",
    "mfuncall",
    "nary",
    "nofix",
    "opena",
    "openr",
    "openw",
    "outermap",
    "parse_string",
    "pathname",
    "postfix",
    "prefix",
    "print",
    "printf",
    "printfile",
    "props",
    "put",
    "quit",
    "read",
    "readline",
    "rem",
    "remarray",
    "remfunction",
    "remvalue",
    "reset",
    "return",
    "rreduce",
    "run_testsuite",
    "save",
    "scanmap",
    "sconcat",
    "setup_autoload",
    "simplode",
    "string",
    "stringout",
    "system",
    "tellsimp",
    "tellsimpafter",
    "to_lisp",
    "transcompile",
    "translate",
    "tree_reduce",
    "values",
    "verbify",
    "with_stdout",
    "writefile",
    "xreduce",
];

/// Maxima functions that may appear in document-derived expressions. This is
/// deliberately an allowlist, not a blocklist: a function not listed here is
/// rejected even if nobody has discovered yet that it can execute code.
const SAFE_MAXIMA_FUNCTIONS: &[&str] = &[
    "abs",
    "acos",
    "acosh",
    "acot",
    "acoth",
    "acsc",
    "acsch",
    "addrow",
    "adjoin",
    "airy_ai",
    "airy_bi",
    "append",
    "arg",
    "asec",
    "asech",
    "asin",
    "asinh",
    "assoc_legendre_p",
    "atan",
    "atan2",
    "atanh",
    "augcoefmatrix",
    "bessel_i",
    "bessel_j",
    "bessel_k",
    "bessel_y",
    "beta",
    "beta_incomplete",
    "beta_incomplete_regularized",
    "bfloat",
    "binomial",
    "cardinality",
    "carg",
    "ceiling",
    "charpoly",
    "chebyshev_t",
    "chebyshev_u",
    "coeff",
    "coefmatrix",
    "col",
    "conjugate",
    "cons",
    "cos",
    "cosh",
    "cot",
    "coth",
    "csc",
    "csch",
    "delete",
    "denom",
    "desolve",
    "determinant",
    "diagmatrix",
    "diff",
    "disjoin",
    "doublefactorial",
    "eigenvalues",
    "eigenvectors",
    "elementp",
    "eliminate",
    "elliptic_e",
    "elliptic_f",
    "elliptic_k",
    "elliptic_pi",
    "endcons",
    "entier",
    "equal",
    "erf",
    "erfc",
    "erfi",
    "exp",
    "expand",
    "expandlog",
    "expandwrt",
    "expintegral_chi",
    "expintegral_ci",
    "expintegral_e",
    "expintegral_e1",
    "expintegral_ei",
    "expintegral_li",
    "expintegral_shi",
    "expintegral_si",
    "exponentialize",
    "expt",
    "factor",
    "factorial",
    "find_root",
    "first",
    "fix",
    "flatten",
    "float",
    "floor",
    "freeof",
    "gamma",
    "gamma_incomplete",
    "gamma_incomplete_regularized",
    "gcd",
    "gen_laguerre",
    "hankel_1",
    "hankel_2",
    "hermite",
    "hipow",
    "ic1",
    "ic2",
    "ident",
    "identity",
    "ilt",
    "imagpart",
    "integrate",
    "intersection",
    "invert",
    "is",
    "jacobi_cn",
    "jacobi_dn",
    "jacobi_p",
    "jacobi_sn",
    "laguerre",
    "laplace",
    "last",
    "lcm",
    "legendre_p",
    "legendre_q",
    "length",
    "limit",
    "linsolve",
    "listp",
    "ln",
    "log",
    "log_gamma",
    "logcontract",
    "makelist",
    "mat_trace",
    "matrix",
    "matrix_size",
    "max",
    "maybe",
    "min",
    "minor",
    "mod",
    "multinomial_coeff",
    "multthru",
    "next_prime",
    "not",
    "num",
    "numberp",
    "ode2",
    "op",
    "part",
    "partfrac",
    "polarform",
    "polylog",
    "powerset",
    "prev_prime",
    "primep",
    "product",
    "quad_qag",
    "quad_qagi",
    "quad_qagp",
    "quad_qags",
    "quad_qawc",
    "quad_qawo",
    "quad_qaws",
    "quotient",
    "radcan",
    "rank",
    "ratexpand",
    "rationalize",
    "ratsimp",
    "realpart",
    "rectform",
    "remainder",
    "rest",
    "reverse",
    "rhs",
    "round",
    "row",
    "rowop",
    "rowswap",
    "sec",
    "sech",
    "setdifference",
    "sign",
    "signum",
    "sin",
    "sinh",
    "solve",
    "solvereal",
    "sort",
    "spherical_bessel_j",
    "spherical_bessel_y",
    "spherical_hankel_1",
    "spherical_hankel_2",
    "sqrt",
    "struve_h",
    "struve_l",
    "submatrix",
    "subset",
    "subst",
    "substinpart",
    "substpart",
    "sum",
    "tan",
    "tanh",
    "taylor",
    "to_poly_solve",
    "transpose",
    "trigexpand",
    "trigfactorize",
    "trigrat",
    "trigreduce",
    "trigsimp",
    "truncate",
    "union",
    "unique",
    "zeromatrix",
    "zeta",
];

fn safe_function_lower(lower: &str) -> bool {
    SAFE_MAXIMA_FUNCTIONS.binary_search(&lower).is_ok()
}

fn denied_lower(lower: &str) -> bool {
    DENIED_MAXIMA_NAMES.binary_search(&lower).is_ok()
}

pub(crate) fn is_safe_function(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    safe_function_lower(&lower)
}

fn name_denied(name: &str) -> bool {
    let base = name.trim_start_matches('%');
    if base.bytes().any(|b| b.is_ascii_uppercase()) { denied_lower(&base.to_ascii_lowercase()) } else { denied_lower(base) }
}

fn maxima_call_allowed(name: &str, defined: &[String]) -> bool {
    let base = name.trim_start_matches('%');
    if base.bytes().any(|b| b.is_ascii_uppercase()) {
        let lower = base.to_ascii_lowercase();
        !denied_lower(&lower) && maxima_function_allowed(&lower, name, defined)
    } else {
        !denied_lower(base) && maxima_function_allowed(base, name, defined)
    }
}

/// A plain variable/function name: a letter or `_`, then letters, digits or `_`.
pub(crate) fn valid_ident(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_VAR_CHARS {
        return None;
    }
    let mut chars = name.chars();
    let first = chars.next()?;
    if !(first.is_alphabetic() || first == '_') {
        return None;
    }
    if !chars.all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    Some(name.to_string())
}

/// A variable name that is safe to interpolate into generated Maxima code.
/// Unlike [`valid_ident`], this also refuses known process/file/Lisp names and
/// the internal output variables.
pub(crate) fn check_var_name(name: &str) -> Result<String, MathError> {
    let name = valid_ident(name).ok_or_else(|| MathError::input("Bad variable name: use letters, digits and _ (e.g. x or x_1)"))?;
    let lower = name.to_ascii_lowercase();
    if denied_lower(&lower) || matches!(lower.as_str(), "linel" | "display2d" | "mc_res") {
        return Err(MathError::not_allowed(format!("\"{name}\" is not allowed as a variable name")));
    }
    Ok(name)
}

fn maxima_function_allowed(lower: &str, original: &str, defined: &[String]) -> bool {
    safe_function_lower(lower) || defined.iter().any(|d| d == original)
}

fn validate_number(text: &str) -> Result<(), MathError> {
    if text.is_empty() || !text.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-')) {
        return Err(MathError::not_allowed("An invalid number is not allowed in a calculation"));
    }
    if text.starts_with('+') || text.starts_with('-') {
        return Err(MathError::not_allowed("An invalid number is not allowed in a calculation"));
    }
    Ok(())
}

/// Validate an AST against the expression policy.
pub(crate) fn validate_ast(expr: &Expr, defined: &[String]) -> Result<(), MathError> {
    validate_ast_inner(expr, defined, None)
}

/// Same as [`validate_ast`], but appends line/column and a caret for the
/// offending node using its source span.
pub(crate) fn validate_ast_located(expr: &Expr, defined: &[String], source: &str) -> Result<(), MathError> {
    validate_ast_inner(expr, defined, Some(source))
}

fn locate(error: MathError, source: Option<&str>, span: Span) -> MathError {
    let Some(source) = source else { return error };
    let wrap = |message: String| located_message(source, span, message);
    match error {
        MathError::Syntax(m) => MathError::Syntax(wrap(m)),
        MathError::Limit(m) => MathError::Limit(wrap(m)),
        MathError::NotAllowed(m) => MathError::NotAllowed(wrap(m)),
        MathError::Input(m) => MathError::Input(wrap(m)),
        MathError::Unit(m) => MathError::Unit(wrap(m)),
        MathError::Solve(m) => MathError::Solve(wrap(m)),
        MathError::Internal(m) => MathError::Internal(wrap(m)),
        MathError::Maxima(e) => MathError::Maxima(e),
    }
}

fn validate_ast_inner(expr: &Expr, defined: &[String], source: Option<&str>) -> Result<(), MathError> {
    let mut work = vec![expr];
    while let Some(expr) = work.pop() {
        match expr {
            Expr::Number { text, .. } => validate_number(text).map_err(|e| locate(e, source, expr.span()))?,
            Expr::Symbol { name, .. } => {
                if name_denied(name) {
                    return Err(locate(
                        MathError::not_allowed(format!("\"{name}\" is not allowed here (use Maxima command for raw Maxima)")),
                        source,
                        expr.span(),
                    ));
                }
            }
            Expr::Unary { expr, .. } => work.push(expr),
            Expr::Binary { left, right, .. } | Expr::Relation { left, right, .. } => {
                work.push(left);
                work.push(right);
            }
            Expr::Call { name, args, .. } => {
                if !maxima_call_allowed(name, defined) {
                    return Err(locate(
                        MathError::not_allowed(format!("\"{name}\" is not allowed here (use Maxima command for raw Maxima)")),
                        source,
                        expr.span(),
                    ));
                }
                work.extend(args.iter());
            }
            Expr::List { items, .. } | Expr::Set { items, .. } => work.extend(items.iter()),
            Expr::Index { target, indices, .. } => {
                work.push(target);
                work.extend(indices.iter());
            }
        }
    }
    Ok(())
}

/// Validate a parsed definition and return its name. The left side is checked
/// separately by the definition splitter; the right side is validated as an
/// expression through the same AST policy as document input.
pub(crate) fn validate_definition(def: &DefinitionAst, defined: &[String]) -> Result<(), MathError> {
    let lower = def.name.to_ascii_lowercase();
    if denied_lower(&lower) || safe_function_lower(&lower) || matches!(lower.as_str(), "linel" | "display2d" | "mc_res") {
        return Err(MathError::not_allowed(format!("\"{}\" is reserved and cannot be redefined", def.name)));
    }
    let mut allowed = defined.to_vec();
    if !allowed.iter().any(|n| n == &def.name) {
        allowed.push(def.name.clone());
    }
    for param in &def.params {
        let _ = check_var_name(param)?;
    }
    validate_ast(&def.body, &allowed)
}

/// Reject Maxima that reaches outside the calculation (files, processes,
/// strings, Lisp, assignment and statements). This is the check for
/// document-derived expressions; `math.maxima` remains the explicit raw
/// escape hatch for experts.
#[cfg(test)]
pub(crate) fn check_maxima_safe(part: &str) -> Result<(), MathError> {
    check_maxima_safe_with(part, &[])
}

/// [`check_maxima_safe`] with the names of the user's defined functions, so a
/// document may use `f(x)` after the user defined `f(x) := …`.
pub(crate) fn check_maxima_safe_with(part: &str, defined: &[String]) -> Result<(), MathError> {
    if part.len() > MAX_MAXIMA_EXPR_BYTES {
        return Err(MathError::limit(format!("The expression is longer than {MAX_MAXIMA_EXPR_BYTES} bytes")));
    }
    super::pipeline::parse_raw_checked(part, defined).map(|_| ())
}

/// Gate text inserted from the math history. Saved answers can contain
/// disjunctions (`"x = 2 eller x = 3"`, older `"x = 2 or x = 3"`) and words
/// such as `"ingen reel løsning"`, so each branch is checked with the strict
/// expression parser instead of treating the whole display string as one
/// expression.
pub(crate) fn check_history_text(text: &str, defined: &[String]) -> Result<(), MathError> {
    if text.len() > MAX_MAXIMA_EXPR_BYTES {
        return Err(MathError::limit(format!("The expression is longer than {MAX_MAXIMA_EXPR_BYTES} bytes")));
    }
    // Display-style solution lists (`[x = 0,739; x = -2]`) become canonical
    // lists before the strict parser checks them.
    let normalized = super::result::normalize_solution_list_input(text);
    let text = normalized.as_str();
    let mut any = false;
    for chunk in text.split(" or ") {
        for part in chunk.split(" eller ") {
            let part = part.trim();
            if part.is_empty() {
                return Err(MathError::input("The expression is empty"));
            }
            check_maxima_safe_with(part, defined)?;
            any = true;
        }
    }
    if !any {
        return Err(MathError::input("The expression is empty"));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn check_definition(stmt: &str, defined: &[String]) -> Result<String, MathError> {
    let parsed = super::pipeline::parse_definition(stmt, defined)?;
    Ok(parsed.name)
}

/// The name on the left of a stored definition (`f` in `f(x) := …`).
pub(crate) fn definition_name(stmt: &str) -> Option<String> {
    let stmt = stmt.trim();
    let left = stmt.split_once(":=").map(|(l, _)| l).or_else(|| stmt.split_once(':').map(|(l, _)| l))?;
    let name = left.split('(').next().unwrap_or("").trim();
    valid_ident(name)
}

#[cfg(test)]
mod tests {
    use crate::math::pipeline::parse_checked;

    #[test]
    fn mixed_case_names_stay_gated() {
        assert!(parse_checked("SYSTEM(1)", &[]).is_err());
        assert!(parse_checked("%SYSTEM", &[]).is_err());
        assert!(parse_checked("SIN(x)", &[]).is_ok());
        assert!(parse_checked("x", &[]).is_ok());
    }

    #[test]
    fn refuses_missing_allowed_names_and_calls() {
        assert!(parse_checked("system(1)", &[]).is_err());
        assert!(parse_checked("%system", &[]).is_err());
        assert!(parse_checked("f(x)", &["f".to_string()]).is_ok());
        assert!(parse_checked("foo(x)", &[]).is_err());
        assert!(parse_checked("x^2+sin(x)", &[]).is_ok());
    }

    #[test]
    fn history_text_allows_disjunctions_but_not_hostile_input() {
        assert!(super::check_history_text("2 or 3", &[]).is_ok());
        assert!(super::check_history_text("x = 2 eller x = 3", &[]).is_ok());
        assert!(super::check_history_text("2 < x or x < -2", &[]).is_ok());
        assert!(super::check_history_text("ingen reel løsning", &[]).is_ok());
        assert!(super::check_history_text("2 or system(\"id\")", &[]).is_err());
        assert!(super::check_history_text("x; system(\"id\")", &[]).is_err());
    }
}
