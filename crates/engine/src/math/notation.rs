//! Normalization of Danish and mathematical notation.
//!
//! This module is the compatibility layer between text written in a document
//! and the expression parser: Unicode math is parsed directly by
//! [`super::parse`], decimal commas become dots, implicit multiplication gets
//! an explicit `*`, and school-style letter runs can be split into
//! single-letter factors. It does not validate security or generate Maxima
//! commands; those live in [`super::validate`] and [`super::codegen`].

use super::validate::is_safe_function;

/// Normalize a document expression for the parser and legacy callers.
///
/// Danish decimal commas become dots here — but only at bracket depth 0.
/// Inside brackets a comma separates arguments (`diff(y,x)`,
/// `limit(f,x,0)`), so it stays. Implicit multiplication (`3x`, `2(x+1)`)
/// gains an explicit `*`, WordMat-style — except inside known function names
/// and `1e3` exponents. Unicode math (`− √ ² π × ÷ ≤ ≥ ≠`) is left for the
/// parser, which accepts the same comma and middle-dot forms directly too;
/// `±` is kept for branch expansion.
pub(crate) fn dots(expr: &str) -> String {
    dots_ctx(expr, &[])
}

/// [`dots`] with user-defined names protected from splitting.
pub(crate) fn dots_ctx(expr: &str, protected: &[String]) -> String {
    let t = expr.replace('\u{22c5}', "*");
    let chars: Vec<char> = t.chars().collect();
    let mut out = String::with_capacity(t.len() + 4);
    let mut stack: Vec<bool> = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        let decimal_here = || {
            let prev = i.checked_sub(1).and_then(|j| chars.get(j)).is_some_and(|ch| ch.is_ascii_digit());
            let next = chars.get(i + 1).is_some_and(|ch| ch.is_ascii_digit());
            prev && next && stack.last().is_none_or(|decimal_ok| *decimal_ok)
        };
        match c {
            '(' => {
                let decimal_ok = match out
                    .chars()
                    .rev()
                    .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect::<String>()
                {
                    name if !name.is_empty() => is_unary_function(&name),
                    _ => true,
                };
                stack.push(decimal_ok);
                out.push(c);
            }
            '[' | '{' => {
                stack.push(false);
                out.push(c);
            }
            ')' | ']' | '}' => {
                stack.pop();
                out.push(c);
            }
            ',' if decimal_here() => out.push('.'),
            _ => out.push(c),
        }
    }
    insert_mult(&out, protected)
}

/// Split on the first `±` into plus/minus variants (WordMat shows both).
#[cfg(test)]
pub(crate) fn expand_pm(input: &str) -> Vec<String> {
    if let Some(k) = input.find('\u{00b1}') {
        let (a, b) = input.split_at(k);
        let b = &b['\u{00b1}'.len_utf8()..];
        vec![format!("{a}+{b}"), format!("{a}-{b}")]
    } else {
        vec![input.to_string()]
    }
}

/// Comma→dot normalization with the same rules as [`dots`].
#[cfg(test)]
pub(crate) fn dots_shallow(expr: &str) -> String {
    dots_ctx(expr, &[])
}

/// Split letter runs into single-letter factors (`ac` → `a*c`),
/// school-math style. Protected words (functions, `pi`, user definitions)
/// stay whole, including names with `_` or digits (`matrix_size`, `f_1`).
#[cfg(test)]
pub(crate) fn split_idents(expr: &str, protected: &[String]) -> String {
    let mut out = String::with_capacity(expr.len() + 4);
    let mut i = 0;
    let c: Vec<char> = expr.chars().collect();
    while i < c.len() {
        if c[i].is_ascii_alphabetic() {
            let mut end = i;
            while end < c.len() && (c[end].is_ascii_alphanumeric() || c[end] == '_') {
                end += 1;
            }
            let ident: String = c[i..end].iter().collect();
            if i > 0 && c[i - 1] == '%' {
                // The `%` was copied already: keep `%pi` as `%pi`, not `%%pi`.
                out.push_str(&ident);
                i = end;
                continue;
            }
            if is_func(&ident) || protected.iter().any(|p| p == &ident) {
                if ident == "pi" {
                    out.push_str("%pi");
                } else {
                    out.push_str(&ident);
                }
                i = end;
                continue;
            }
            let mut j = i;
            while j < c.len() && c[j].is_ascii_alphabetic() {
                j += 1;
            }
            let word: String = c[i..j].iter().collect();
            if word.len() > 1 && !is_func(&word) && !protected.iter().any(|p| p == &word) {
                if word == "pi" {
                    out.push_str("%pi");
                } else {
                    out.push_str(&word.chars().map(|x| x.to_string()).collect::<Vec<_>>().join("*"));
                }
            } else if word == "pi" {
                out.push_str("%pi");
            } else {
                out.push_str(&word);
            }
            i = j;
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}

/// Lone `e` → `%e` (Euler, unless plotting in `e`).
/// School graph notation normalization; runs before parsing. `ln(` is kept
/// as `ln(` so codegen maps it to Maxima's natural log while school `log`
/// stays the base-10 / base-b logarithm.
pub(crate) fn school_consts(expr: &str, var: &str) -> String {
    let mut out = String::with_capacity(expr.len() + 4);
    let mut rest = expr;
    while !rest.is_empty() {
        if rest.starts_with('e') && var != "e" {
            let after = &rest[1..];
            let prev_ok = out.is_empty() || !out.ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '%');
            let next_ok = after.is_empty() || !after.starts_with(|c: char| c.is_alphanumeric() || c == '_');
            if prev_ok && next_ok {
                out.push_str("%e");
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

/// Known Maxima names that must stay whole: allowlisted functions, `pi`,
/// and the legacy names below. Also used by [`insert_mult`].
pub(crate) fn is_func(name: &str) -> bool {
    matches!(name, "ceil" | "nsolve" | "pi") || is_safe_function(name)
}

/// Safe functions that take exactly one argument. A numeric comma inside a
/// call to one of these is a Danish decimal comma (`sin(1,5)` → `sin(1.5)`),
/// while calls like `f(2,5)` and `max(1,5)` keep the comma as an argument
/// separator. School `log` is deliberately not in this list: it takes one or
/// two arguments, so `log(8,2)` is the base-2 log and a decimal inside `log`
/// is written with a dot (`log(1.5)`).
pub(crate) fn is_unary_function(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "abs"
            | "acos"
            | "acosh"
            | "acot"
            | "acoth"
            | "acsc"
            | "acsch"
            | "arg"
            | "asec"
            | "asech"
            | "asin"
            | "asinh"
            | "atan"
            | "atanh"
            | "bfloat"
            | "carg"
            | "ceil"
            | "ceiling"
            | "conjugate"
            | "cos"
            | "cosh"
            | "cot"
            | "coth"
            | "csc"
            | "csch"
            | "denom"
            | "determinant"
            | "eigenvalues"
            | "entier"
            | "erf"
            | "erfc"
            | "erfi"
            | "exp"
            | "factor"
            | "factorial"
            | "first"
            | "fix"
            | "float"
            | "floor"
            | "gamma"
            | "imagpart"
            | "invert"
            | "is"
            | "last"
            | "length"
            | "listp"
            | "ln"
            | "log_gamma"
            | "mat_trace"
            | "matrix_size"
            | "maybe"
            | "not"
            | "num"
            | "numberp"
            | "polarform"
            | "radcan"
            | "rank"
            | "ratsimp"
            | "realpart"
            | "rectform"
            | "reverse"
            | "round"
            | "sec"
            | "sech"
            | "sign"
            | "signum"
            | "sin"
            | "sinh"
            | "sort"
            | "sqrt"
            | "tan"
            | "tanh"
            | "transpose"
            | "trigexpand"
            | "trigrat"
            | "trigreduce"
            | "trigsimp"
            | "truncate"
            | "unique"
    )
}

/// Insert explicit multiplication for school notation (`3x`, `2(x+1)`).
pub(crate) fn insert_mult(expr: &str, protected: &[String]) -> String {
    let c: Vec<char> = expr.chars().collect();
    let mut out = String::with_capacity(expr.len() + 4);
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        out.push(ch);
        if i + 1 < c.len() {
            let nx = c[i + 1];
            let digit_then = ch.is_ascii_digit() || ch == ')';
            let letter_then_paren = ch.is_ascii_alphabetic() && nx == '(';
            if digit_then && (nx.is_ascii_alphabetic() || nx == '(') && nx != 'e' && nx != 'E' {
                let mut j = i;
                while j > 0 && c[j - 1].is_ascii_digit() {
                    j -= 1;
                }
                let head: String = c[j..=i].iter().collect();
                let is_exp = (nx == 'e' || nx == 'E')
                    && c.get(i + 2).is_some_and(|d| d.is_ascii_digit() || *d == '+' || *d == '-')
                    && head.chars().all(|d| d.is_ascii_digit());
                let named_call = nx == '(' && {
                    let mut j = i;
                    while j > 0 && (c[j - 1].is_ascii_alphanumeric() || c[j - 1] == '_') {
                        j -= 1;
                    }
                    let ident: String = c[j..=i].iter().collect();
                    is_func(&ident) || protected.iter().any(|p| p == &ident)
                };
                if !is_exp && !named_call {
                    out.push('*');
                }
            } else if letter_then_paren {
                let mut j = i;
                while j > 0 && (c[j - 1].is_ascii_alphanumeric() || c[j - 1] == '_') {
                    j -= 1;
                }
                let name: String = c[j..=i].iter().collect();
                if name.len() == 1 && !is_func(&name) && !protected.iter().any(|p| p == &name) {
                    out.push('*');
                }
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_school_notation_compatibility() {
        assert_eq!(dots("2(x+1)"), "2*(x+1)");
        assert_eq!(dots("x2(y)"), "x2*(y)");
        assert_eq!(dots_ctx("f(2,5)", &["f".to_string()]), "f(2,5)");
        assert_eq!(dots("2,5*x"), "2.5*x");
        assert_eq!(dots("atan2(1,1)"), "atan2(1,1)");
        assert_eq!(dots("ode2(y,x)"), "ode2(y,x)");
        assert_eq!(dots("bessel_j(0,1)"), "bessel_j(0,1)");
    }

    #[test]
    fn leaves_unicode_for_the_parser() {
        assert_eq!(dots("√(x+1)"), "√(x+1)");
        assert_eq!(dots("2πx"), "2πx");
        assert_eq!(dots("x²³"), "x²³");
        assert_eq!(dots("90°"), "90°");
        assert_eq!(dots("2√9"), "2√9");
        assert_eq!(dots("2,5*π"), "2.5*π");
        assert_eq!(dots("√x(y)"), "√x*(y)");
    }

    #[test]
    fn expands_plus_minus_and_shallow_aliases() {
        assert_eq!(expand_pm("1±2"), vec!["1+2".to_string(), "1-2".to_string()]);
        assert_eq!(expand_pm("x+1"), vec!["x+1".to_string()]);
        assert_eq!(dots_shallow("2,5*x"), "2.5*x");
    }

    #[test]
    fn splits_identifiers_around_protected_names() {
        let protected = vec!["my_func".to_string(), "f_1".to_string(), "x_1".to_string()];
        assert_eq!(split_idents("ac", &[]), "a*c");
        assert_eq!(split_idents("sin(x)+xy", &[]), "sin(x)+x*y");
        assert_eq!(split_idents(&dots("4ac"), &[]), "4*a*c");
        assert_eq!(split_idents("x_1+ac", &protected), "x_1+a*c");
        assert_eq!(split_idents("my_func(f_1(xy))", &protected), "my_func(f_1(x*y))");
        assert_eq!(split_idents("ac+xy+2pi", &[]), "a*c+x*y+2%pi");
    }
}
