//! Pure-Rust numeric root finding for `math.solvenum` when SolveReal is not
//! installed. It evaluates the validated school AST directly and combines
//! bisection with guarded Newton-Raphson refinement, so it works without
//! Maxima on the path.
//!
//! Supported inputs are single-variable equations built from the arithmetic
//! operators and common school functions (`sin`, `cos`, `tan`, `exp`, `ln`,
//! `log`, `sqrt`, `abs` and friends). The solver never panics on domain
//! errors or poles: it samples past them and reports a clear error if no
//! root is found or the expression cannot be evaluated.

use super::ast::{BinaryOp, Expr, RelationOp, UnaryOp};
use super::error::MathError;

/// Optional user controls for numeric solving.
#[derive(Clone, Debug, Default)]
pub(crate) struct SolveOptions {
    /// Starting value for Newton-Raphson when no interval is given.
    pub guess: Option<f64>,
    /// Left interval bound; both `from` and `to` must be given together.
    pub from: Option<f64>,
    /// Right interval bound.
    pub to: Option<f64>,
}

/// Default search interval when the user gives neither interval nor guess.
const DEFAULT_FROM: f64 = -10.0;
const DEFAULT_TO: f64 = 10.0;
/// Sampling grid for bracket discovery.
const SAMPLES: usize = 512;
/// More than this many roots in one interval are truncated (sorted).
const MAX_ROOTS: usize = 64;
/// Relative tolerance for accepting a Newton iterate as a root, scaled by the
/// local derivative so tiny/huge equation scales behave alike. A small
/// positive minimum such as `(x - 0.7)^2 + 1e-8` is not accepted as a root.
const ROOT_RESIDUAL_REL: f64 = 1e-10;
/// Smallest x-magnitude in the residual scale, so double roots near zero are
/// still accepted once Newton reaches machine precision.
const X_SCALE_FLOOR: f64 = 1e-6;

fn finite(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

fn eval_scalar(expr: &Expr, var: &str, x: f64) -> Option<f64> {
    match expr {
        Expr::Number { text, .. } => finite(text.parse::<f64>().ok()?),
        Expr::Symbol { name, .. } => match name.as_str() {
            name if name == var => finite(x),
            "%pi" | "pi" => Some(std::f64::consts::PI),
            "%e" | "e" => Some(std::f64::consts::E),
            "inf" => None,
            _ => None,
        },
        Expr::Unary { op, expr, .. } => {
            let v = eval_scalar(expr, var, x)?;
            match op {
                UnaryOp::Neg => finite(-v),
                UnaryOp::Pos => Some(v),
                UnaryOp::Factorial => {
                    if v >= 0.0 && v.fract() == 0.0 && v <= 170.0 {
                        finite(gamma_like(v + 1.0))
                    } else {
                        None
                    }
                }
            }
        }
        Expr::Binary { op, left, right, .. } => {
            let a = eval_scalar(left, var, x)?;
            let b = eval_scalar(right, var, x)?;
            match op {
                BinaryOp::Add => finite(a + b),
                BinaryOp::Sub => finite(a - b),
                BinaryOp::Mul => finite(a * b),
                BinaryOp::Div => {
                    if b == 0.0 {
                        None
                    } else {
                        finite(a / b)
                    }
                }
                BinaryOp::Pow => finite(a.powf(b)),
                BinaryOp::PlusMinus => None,
            }
        }
        Expr::Call { name, args, .. } => {
            let mut values = Vec::with_capacity(args.len());
            for arg in args {
                values.push(eval_scalar(arg, var, x)?);
            }
            match (name.as_str(), values.as_slice()) {
                ("sin", [a]) => finite(a.sin()),
                ("cos", [a]) => finite(a.cos()),
                ("tan", [a]) => finite(a.tan()),
                ("asin", [a]) => finite(a.asin()),
                ("acos", [a]) => finite(a.acos()),
                ("atan", [a]) => finite(a.atan()),
                ("sinh", [a]) => finite(a.sinh()),
                ("cosh", [a]) => finite(a.cosh()),
                ("tanh", [a]) => finite(a.tanh()),
                ("asinh", [a]) => finite(a.asinh()),
                ("acosh", [a]) => finite(a.acosh()),
                ("atanh", [a]) => finite(a.atanh()),
                ("exp", [a]) => finite(a.exp()),
                ("ln", [a]) => finite(a.ln()),
                // School `log`: base 10 with one argument, base b with two.
                ("log", [a]) => finite(a.ln() / 10.0_f64.ln()),
                ("log", [a, b]) => {
                    if *b <= 0.0 || *b == 1.0 || *a <= 0.0 {
                        None
                    } else {
                        finite(a.ln() / b.ln())
                    }
                }
                ("sqrt", [a]) => finite(a.sqrt()),
                ("abs", [a]) => finite(a.abs()),
                ("floor", [a]) => finite(a.floor()),
                ("ceil" | "ceiling", [a]) => finite(a.ceil()),
                ("round", [a]) => finite(a.round()),
                ("sign" | "signum", [a]) => Some(if *a > 0.0 {
                    1.0
                } else if *a < 0.0 {
                    -1.0
                } else {
                    0.0
                }),
                ("min", args) if !args.is_empty() => finite(args.iter().copied().fold(f64::INFINITY, f64::min)),
                ("max", args) if !args.is_empty() => finite(args.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
                _ => None,
            }
        }
        Expr::Relation { op, left, right, .. } if *op == RelationOp::Eq => {
            let a = eval_scalar(left, var, x)?;
            let b = eval_scalar(right, var, x)?;
            finite(a - b)
        }
        Expr::Relation { .. } | Expr::List { .. } | Expr::Set { .. } | Expr::Index { .. } => None,
    }
}

/// Gamma(n) for a positive integer n (factorials up to 170!).
fn gamma_like(n: f64) -> f64 {
    let mut out = 1.0;
    let count = n.round() as u32;
    for i in 2..count {
        out *= i as f64;
    }
    out
}

/// Residual of the equation at `x`: `lhs - rhs` for `lhs = rhs`, or the
/// expression value itself. `None` means the point could not be evaluated
/// (pole, complex value, unknown symbol).
/// Evaluate a constant expression locally (no free variables); `None` when a
/// symbol or unsupported function remains. Used by solution-list round-trips.
pub(crate) fn eval_constant(expr: &Expr) -> Option<f64> {
    eval_scalar(expr, "\u{0}", 0.0)
}

pub(crate) fn residual(expr: &Expr, var: &str, x: f64) -> Option<f64> {
    eval_scalar(expr, var, x)
}

struct Frame<'a, F: FnMut(f64) -> Option<f64>> {
    eval_fn: &'a mut F,
    evaluated_any: bool,
    nonzero_any: bool,
}

impl<F: FnMut(f64) -> Option<f64>> Frame<'_, F> {
    fn eval(&mut self, x: f64) -> Option<f64> {
        let value = (self.eval_fn)(x);
        if let Some(v) = value {
            self.evaluated_any = true;
            if v != 0.0 {
                self.nonzero_any = true;
            }
        }
        value
    }
}

/// Central-difference derivative with a scale-aware step.
fn derivative<F: FnMut(f64) -> Option<f64>>(frame: &mut Frame<'_, F>, x: f64) -> Option<f64> {
    let h = 1e-6 * x.abs().max(1.0);
    let a = frame.eval(x + h)?;
    let b = frame.eval(x - h)?;
    finite((a - b) / (2.0 * h))
}

/// Accept a Newton iterate only when its residual is tiny relative to the
/// local derivative and x scale. A positive local minimum with a small
/// offset (`(x - 0.7)^2 + 1e-8`) therefore stays rejected, while roots of
/// steeply scaled equations (`1e20*x - 7e19`) are accepted.
fn root_confirmed<F: FnMut(f64) -> Option<f64>>(frame: &mut Frame<'_, F>, x: f64, fx: f64) -> bool {
    if fx == 0.0 {
        return true;
    }
    let Some(slope) = derivative(frame, x) else { return false };
    if slope == 0.0 || !slope.is_finite() {
        return false;
    }
    fx.abs() <= ROOT_RESIDUAL_REL * slope.abs() * x.abs().max(X_SCALE_FLOOR)
}

fn bisection_and_newton<F: FnMut(f64) -> Option<f64>>(frame: &mut Frame<'_, F>, mut lo: f64, mut hi: f64, mut flo: f64) -> Option<f64> {
    let fhi = frame.eval(hi)?;
    if flo == 0.0 {
        return Some(lo);
    }
    if fhi == 0.0 {
        return Some(hi);
    }
    if (flo < 0.0) == (fhi < 0.0) {
        return None;
    }
    let mut x = 0.5 * (lo + hi);
    for _ in 0..160 {
        if x == lo || x == hi {
            return Some(x);
        }
        let fx = frame.eval(x)?;
        if fx == 0.0 {
            return Some(x);
        }
        if (flo < 0.0) == (fx < 0.0) {
            lo = x;
            flo = fx;
        } else {
            hi = x;
        }
        let next = derivative(frame, x)
            .filter(|d| *d != 0.0)
            .map(|d| x - fx / d)
            .filter(|nx| nx.is_finite() && *nx > lo && *nx < hi)
            .unwrap_or(0.5 * (lo + hi));
        if next == x || next == lo || next == hi {
            return Some(next);
        }
        x = next;
    }
    let fx = frame.eval(x)?;
    (root_confirmed(frame, x, fx) || (hi - lo).abs() <= 1e-9 * x.abs().max(1e-12)).then_some(x)
}

fn newton_from<F: FnMut(f64) -> Option<f64>>(frame: &mut Frame<'_, F>, mut x: f64) -> Option<f64> {
    for _ in 0..120 {
        let fx = frame.eval(x)?;
        if fx == 0.0 {
            return Some(x);
        }
        let slope = derivative(frame, x)?;
        if slope == 0.0 || !slope.is_finite() {
            return None;
        }
        let next = x - fx / slope;
        if !next.is_finite() || next.abs() > 1e100 {
            return None;
        }
        let fnext = frame.eval(next)?;
        if root_confirmed(frame, next, fnext) {
            return Some(next);
        }
        if next == x || (next - x).abs() <= 4.0 * f64::EPSILON * x.abs().max(f64::MIN_POSITIVE) {
            return None;
        }
        x = next;
    }
    let fx = frame.eval(x)?;
    root_confirmed(frame, x, fx).then_some(x)
}

fn add_root(roots: &mut Vec<f64>, root: f64) {
    if !root.is_finite() {
        return;
    }
    let tol = 1e-9 * root.abs().max(1.0);
    if roots.iter().any(|r| (r - root).abs() <= tol) {
        return;
    }
    roots.push(root);
}

fn roots_in_interval<F: FnMut(f64) -> Option<f64>>(frame: &mut Frame<'_, F>, from: f64, to: f64) -> Vec<f64> {
    let mut points: Vec<Option<f64>> = Vec::with_capacity(SAMPLES + 1);
    for i in 0..=SAMPLES {
        let x = from + (to - from) * i as f64 / SAMPLES as f64;
        points.push(frame.eval(x));
    }
    let mut roots = Vec::new();
    // Sign changes and exact grid roots.
    for i in 0..SAMPLES {
        let Some(a) = points[i] else { continue };
        let Some(b) = points[i + 1] else { continue };
        let xa = from + (to - from) * i as f64 / SAMPLES as f64;
        let xb = from + (to - from) * (i + 1) as f64 / SAMPLES as f64;
        if a == 0.0 {
            add_root(&mut roots, xa);
        }
        if b == 0.0 {
            add_root(&mut roots, xb);
        }
        if (a < 0.0) != (b < 0.0)
            && let Some(r) = bisection_and_newton(frame, xa, xb, a)
        {
            add_root(&mut roots, r);
        }
    }
    // Tangential roots (even multiplicity) have no sign change: polish local
    // minima of |f| with Newton. The acceptance check rejects small positive
    // minima such as `(x - 0.7)^2 + 1e-8`.
    for i in 1..SAMPLES {
        let (Some(left), Some(mid), Some(right)) = (points[i - 1], points[i], points[i + 1]) else { continue };
        if mid.abs() <= left.abs() && mid.abs() <= right.abs() {
            let x = from + (to - from) * i as f64 / SAMPLES as f64;
            if let Some(r) = newton_from(frame, x)
                && r >= from - 1e-9
                && r <= to + 1e-9
            {
                add_root(&mut roots, r);
            }
        }
    }
    roots.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    roots
}

/// Solve `equation` for `var`. Returns one or more real roots in the chosen
/// interval (or closest to the chosen guess).
pub(crate) fn solve_equation(equation: &Expr, var: &str, options: &SolveOptions) -> Result<Vec<f64>, MathError> {
    let mut f = |x| residual(equation, var, x);
    solve_with(&mut f, options)
}

/// Solve an arbitrary numeric function `f(x) = 0` using the same
/// bisection + Newton search as `solve_equation`. Used by graph analysis
/// for derivatives and curve intersections.
pub(crate) fn solve_function<F: FnMut(f64) -> Option<f64>>(mut f: F, options: &SolveOptions) -> Result<Vec<f64>, MathError> {
    solve_with(&mut f, options)
}

fn solve_with<F: FnMut(f64) -> Option<f64>>(eval_fn: &mut F, options: &SolveOptions) -> Result<Vec<f64>, MathError> {
    let mut frame = Frame { eval_fn, evaluated_any: false, nonzero_any: false };
    if options.guess.is_some() && (options.from.is_some() || options.to.is_some()) {
        return Err(MathError::input("Give either a starting value or an interval, not both"));
    }
    let (from, to) = match (options.from, options.to) {
        (Some(a), Some(b)) => (a, b),
        (Some(_), None) | (None, Some(_)) => {
            return Err(MathError::input("Give both \"from\" and \"to\" for a numeric interval"));
        }
        (None, None) => (DEFAULT_FROM, DEFAULT_TO),
    };
    if !from.is_finite() || !to.is_finite() || from >= to {
        return Err(MathError::input("The numeric interval must have finite bounds with from < to"));
    }
    if let Some(guess) = options.guess
        && !guess.is_finite()
    {
        return Err(MathError::input("The numeric starting value must be finite"));
    }

    let roots = if let Some(guess) = options.guess {
        let mut found = newton_from(&mut frame, guess).into_iter().collect::<Vec<_>>();
        if found.is_empty() {
            // Newton failed (flat derivative, pole or far start): look for
            // the closest bracketed root in growing windows around the guess.
            let mut best: Option<f64> = None;
            for radius in [0.5, 1.0, 2.0, 5.0, 10.0, 25.0, 100.0] {
                let mut local = roots_in_interval(&mut frame, guess - radius, guess + radius);
                local.sort_by(|a, b| (a - guess).abs().partial_cmp(&(b - guess).abs()).unwrap_or(std::cmp::Ordering::Equal));
                if let Some(root) = local.into_iter().next() {
                    best = Some(root);
                    break;
                }
            }
            best.into_iter().collect()
        } else {
            found.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            found
        }
    } else {
        let mut roots = roots_in_interval(&mut frame, from, to);
        roots.truncate(MAX_ROOTS);
        roots
    };

    if roots.is_empty() {
        if !frame.evaluated_any {
            return Err(MathError::solve(
                "Could not evaluate the equation numerically; only expressions with plain numbers and supported functions can use the numeric fallback",
            ));
        }
        return Err(MathError::solve(if options.guess.is_some() {
            "Found no real root near the starting value".to_string()
        } else {
            format!("Found no real root in the interval [{from}, {to}]")
        }));
    }
    if !frame.nonzero_any {
        return Err(MathError::solve("The equation is true for all real values on the interval; it has infinitely many solutions"));
    }
    Ok(roots)
}

/// Format roots as the Maxima-style answer list used by `math.solvenum`:
/// `[x = 0.739085133215,x = -2]`.
pub(crate) fn roots_answer(var: &str, roots: &[f64]) -> String {
    let parts: Vec<String> = roots.iter().map(|r| format!("{var} = {}", format_number(*r))).collect();
    format!("[{}]", parts.join(","))
}

/// Plain decimal text without trailing zeros (`2.0` → `2`); values outside
/// `1e-4 .. 1e12` use compact scientific notation so a tiny root such as
/// `1e-13` is never rounded to `0`.
pub(crate) fn format_number(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return "0".to_string();
    }
    let abs = x.abs();
    if (1e-4..1e12).contains(&abs) {
        let s = format!("{x:.12}");
        let s = s.trim_end_matches('0').trim_end_matches('.');
        if s == "-0" { "0".to_string() } else { s.to_string() }
    } else {
        let s = format!("{x:.12e}");
        let Some((mantissa, exponent)) = s.split_once('e') else { return s };
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        format!("{mantissa}e{exponent}")
    }
}

/// True when `expr` mentions one of the session's validated definitions as a
/// symbol or function name. The numeric evaluator does not resolve user
/// definitions, so such equations stay on the Maxima path.
pub(crate) fn uses_defined_names(expr: &Expr, names: &[String]) -> bool {
    if names.is_empty() {
        return false;
    }
    let mut work = vec![expr];
    while let Some(current) = work.pop() {
        match current {
            Expr::Symbol { name, .. } => {
                if names.iter().any(|n| n == name) {
                    return true;
                }
            }
            Expr::Call { name, args, .. } => {
                if names.iter().any(|n| n == name) {
                    return true;
                }
                work.extend(args);
            }
            Expr::Unary { expr, .. } => work.push(expr),
            Expr::Binary { left, right, .. } | Expr::Relation { left, right, .. } => {
                work.push(left);
                work.push(right);
            }
            Expr::List { items, .. } | Expr::Set { items, .. } => work.extend(items),
            Expr::Index { target, indices, .. } => {
                work.push(target);
                work.extend(indices);
            }
            Expr::Number { .. } => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::pipeline::parse_school_checked;

    fn equation(source: &str) -> Expr {
        parse_school_checked(source, &[]).expect(source)
    }

    fn solve(source: &str, options: SolveOptions) -> Vec<f64> {
        solve_equation(&equation(source), "x", &options).expect(source)
    }

    #[test]
    fn fixed_point_of_cosine_is_found_without_parameters() {
        let roots = solve("cos(x)=x", SolveOptions::default());
        assert_eq!(roots.len(), 1, "{roots:?}");
        assert!((roots[0] - 0.739085133215).abs() < 1e-6, "{roots:?}");
    }

    #[test]
    fn polynomial_roots_are_found_in_order() {
        let roots = solve("x^2-5*x+6=0", SolveOptions::default());
        assert_eq!(roots.len(), 2, "{roots:?}");
        assert!((roots[0] - 2.0).abs() < 1e-6 && (roots[1] - 3.0).abs() < 1e-6, "{roots:?}");

        let cubic = solve("x^3-x=0", SolveOptions::default());
        assert_eq!(cubic.len(), 3, "{cubic:?}");
        for (root, want) in cubic.iter().zip([-1.0, 0.0, 1.0]) {
            assert!((root - want).abs() < 1e-6, "{cubic:?}");
        }
    }

    #[test]
    fn multiple_roots_in_an_interval_are_found() {
        let roots = solve("sin(x)=0", SolveOptions { from: Some(0.0), to: Some(10.0), ..Default::default() });
        assert_eq!(roots.len(), 4, "{roots:?}");
        for (root, n) in roots.iter().zip(0..4) {
            assert!((root - n as f64 * std::f64::consts::PI).abs() < 1e-6, "{roots:?}");
        }
    }

    #[test]
    fn tangential_root_is_found_by_newton_polish() {
        let roots = solve("(x-0.7)^2=0", SolveOptions { from: Some(0.0), to: Some(1.0), ..Default::default() });
        assert_eq!(roots.len(), 1, "{roots:?}");
        assert!((roots[0] - 0.7).abs() < 1e-5, "{roots:?}");
    }

    #[test]
    fn guess_selects_a_single_root_and_falls_back_to_bracketing() {
        let one = solve("x^2=4", SolveOptions { guess: Some(-3.0), ..Default::default() });
        assert_eq!(one.len(), 1, "{one:?}");
        assert!((one[0] + 2.0).abs() < 1e-6, "{one:?}");

        let positive = solve("x^2=4", SolveOptions { guess: Some(1.0), ..Default::default() });
        assert!((positive[0] - 2.0).abs() < 1e-6, "{positive:?}");
    }

    #[test]
    fn no_root_and_bad_input_give_clear_errors() {
        let err = solve_equation(&equation("x^2+1=0"), "x", &SolveOptions { from: Some(-2.0), to: Some(2.0), ..Default::default() }).unwrap_err();
        assert!(err.message().contains("Found no real root"), "{err}");
        assert_eq!(err.kind(), crate::MathErrorKind::Solve);

        let err = solve_equation(&equation("cos(x)=a"), "x", &SolveOptions::default()).unwrap_err();
        assert!(err.message().contains("Could not evaluate"), "{err}");
        assert_eq!(err.kind(), crate::MathErrorKind::Solve);

        let err = solve_equation(&equation("x=1"), "x", &SolveOptions { from: Some(2.0), to: Some(1.0), ..Default::default() }).unwrap_err();
        assert_eq!(err.kind(), crate::MathErrorKind::Input);

        let err = solve_equation(&equation("cos(x)=x"), "x", &SolveOptions { guess: Some(0.0), from: Some(2.0), to: Some(3.0) }).unwrap_err();
        assert_eq!(err.kind(), crate::MathErrorKind::Input);
        assert!(err.message().contains("not both"), "{err}");
    }

    #[test]
    fn small_positive_minimum_is_not_a_root() {
        let options = SolveOptions { from: Some(0.0), to: Some(1.0), ..Default::default() };
        let err = solve_equation(&equation("(x-0.7)^2+1e-8=0"), "x", &options).unwrap_err();
        assert!(err.message().contains("Found no real root"), "{err}");
        let err = solve_equation(&equation("(x-0.7)^2+1e-8=0"), "x", &SolveOptions { guess: Some(0.7), ..Default::default() }).unwrap_err();
        assert!(err.message().contains("Found no real root"), "{err}");
    }

    #[test]
    fn tiny_and_large_scaled_roots_are_preserved() {
        let tiny = solve("1e13*x-1=0", SolveOptions { from: Some(0.0), to: Some(1.0), ..Default::default() });
        assert_eq!(tiny.len(), 1, "{tiny:?}");
        assert!((tiny[0] - 1e-13).abs() < 1e-25, "{tiny:?}");
        assert_eq!(format_number(tiny[0]), "1e-13");

        let large = solve("1e20*x-7e19=0", SolveOptions { from: Some(0.0), to: Some(1.0), ..Default::default() });
        assert_eq!(large.len(), 1, "{large:?}");
        assert!((large[0] - 0.7).abs() < 1e-9, "{large:?}");

        assert_eq!(format_number(1.5e-13), "1.5e-13");
        assert_eq!(format_number(-0.00005), "-5e-5");
        assert_eq!(format_number(1234567890123.0), "1.234567890123e12");
    }

    #[test]
    fn defined_names_are_detected_for_delegation() {
        let names = vec!["k".to_string(), "f".to_string()];
        assert!(uses_defined_names(&equation("k*x=1"), &names));
        assert!(uses_defined_names(&equation("f(x)=0"), &names));
        assert!(!uses_defined_names(&equation("cos(x)=x"), &names));
        assert!(!uses_defined_names(&equation("cos(x)=x"), &[]));
    }

    #[test]
    fn school_log_and_ln_are_evaluated_correctly() {
        assert_eq!(residual(&equation("log(10)"), "x", 0.0).map(|v| v.round()), Some(1.0));
        assert_eq!(residual(&equation("log(8,2)"), "x", 0.0).map(|v| v.round()), Some(3.0));
        assert!((residual(&equation("ln(e)"), "x", 0.0).unwrap() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn roots_answer_formats_plain_decimals() {
        assert_eq!(roots_answer("x", &[0.739085133215, -2.0]), "[x = 0.739085133215,x = -2]");
    }
}
