//! Maxima code generation from the internal AST.
//!
//! This module owns the translation from [`Expr`] to Maxima source and the
//! construction of Maxima batch commands. Callers work with AST nodes and
//! typed [`MaximaCommand`] values; they never assemble Maxima code by hand.

use std::fmt::Write;

use super::ast::{BinaryOp, DefinitionAst, Expr, RelationOp, UnaryOp};

fn precedence(expr: &Expr) -> u8 {
    match expr {
        Expr::Relation { .. } => 1,
        Expr::Binary { op: BinaryOp::PlusMinus, .. } => 2,
        Expr::Binary { op: BinaryOp::Add | BinaryOp::Sub, .. } => 3,
        Expr::Binary { op: BinaryOp::Mul | BinaryOp::Div, .. } => 4,
        Expr::Unary { op: UnaryOp::Neg | UnaryOp::Pos, .. } => 5,
        Expr::Binary { op: BinaryOp::Pow, .. } => 6,
        Expr::Unary { op: UnaryOp::Factorial, .. } => 7,
        Expr::Number { .. } | Expr::Symbol { .. } | Expr::Call { .. } | Expr::List { .. } | Expr::Set { .. } | Expr::Index { .. } => 8,
    }
}

fn is_primary(expr: &Expr) -> bool {
    matches!(expr, Expr::Number { .. } | Expr::Symbol { .. } | Expr::Call { .. } | Expr::List { .. } | Expr::Set { .. } | Expr::Index { .. })
}

fn child_needs_parens(expr: &Expr, parent_prec: u8, right_side: bool) -> bool {
    let own = precedence(expr);
    own < parent_prec
        || (right_side
            && own == parent_prec
            && matches!(expr, Expr::Binary { op: BinaryOp::Sub | BinaryOp::Div | BinaryOp::PlusMinus, .. } | Expr::Relation { .. }))
}

enum Task<'a> {
    Expr(&'a Expr),
    Str(&'a str),
}

fn push_child<'a>(stack: &mut Vec<Task<'a>>, expr: &'a Expr, parent_prec: u8, right_side: bool) {
    if child_needs_parens(expr, parent_prec, right_side) {
        stack.push(Task::Str(")"));
        stack.push(Task::Expr(expr));
        stack.push(Task::Str("("));
    } else {
        stack.push(Task::Expr(expr));
    }
}

fn push_wrapped<'a>(stack: &mut Vec<Task<'a>>, expr: &'a Expr, open: &'a str, close: &'a str) {
    stack.push(Task::Str(close));
    stack.push(Task::Expr(expr));
    stack.push(Task::Str(open));
}

fn render_with(expr: &Expr, school_logs: bool) -> String {
    let mut out = String::new();
    let mut tasks = vec![Task::Expr(expr)];
    while let Some(task) = tasks.pop() {
        match task {
            Task::Str(text) => out.push_str(text),
            Task::Expr(expr) => match expr {
                Expr::Number { text, .. } => out.push_str(text),
                Expr::Symbol { name, .. } => out.push_str(name),
                Expr::Unary { op, expr, .. } => match op {
                    UnaryOp::Neg => {
                        let wrapped = !(is_primary(expr)
                            || matches!(&**expr, Expr::Binary { op: BinaryOp::Pow, .. } | Expr::Unary { op: UnaryOp::Neg | UnaryOp::Pos, .. }));
                        if wrapped {
                            push_wrapped(&mut tasks, expr, "(", ")");
                        } else {
                            tasks.push(Task::Expr(expr));
                        }
                        tasks.push(Task::Str("-"));
                    }
                    UnaryOp::Pos => {
                        if is_primary(expr) {
                            tasks.push(Task::Expr(expr));
                        } else {
                            push_wrapped(&mut tasks, expr, "(", ")");
                        }
                        tasks.push(Task::Str("+"));
                    }
                    UnaryOp::Factorial => {
                        tasks.push(Task::Str("!"));
                        if is_primary(expr) || matches!(&**expr, Expr::Binary { op: BinaryOp::Pow, .. } | Expr::Unary { op: UnaryOp::Factorial, .. })
                        {
                            tasks.push(Task::Expr(expr));
                        } else {
                            push_wrapped(&mut tasks, expr, "(", ")");
                        }
                    }
                },
                Expr::Binary { op, left, right, .. } => {
                    let p = precedence(expr);
                    match op {
                        BinaryOp::Pow => {
                            if is_primary(right) || matches!(&**right, Expr::Binary { op: BinaryOp::Pow, .. }) {
                                tasks.push(Task::Expr(right));
                            } else {
                                push_wrapped(&mut tasks, right, "(", ")");
                            }
                            tasks.push(Task::Str("^"));
                            if is_primary(left) {
                                tasks.push(Task::Expr(left));
                            } else {
                                push_wrapped(&mut tasks, left, "(", ")");
                            }
                        }
                        BinaryOp::Div => {
                            if is_primary(right) || matches!(&**right, Expr::Binary { op: BinaryOp::Pow, .. }) {
                                tasks.push(Task::Expr(right));
                            } else {
                                push_wrapped(&mut tasks, right, "(", ")");
                            }
                            tasks.push(Task::Str("/"));
                            push_child(&mut tasks, left, p, false);
                        }
                        BinaryOp::Mul => {
                            push_child(&mut tasks, right, p, false);
                            tasks.push(Task::Str("*"));
                            push_child(&mut tasks, left, p, false);
                        }
                        BinaryOp::Add => {
                            push_child(&mut tasks, right, p, false);
                            tasks.push(Task::Str(" + "));
                            push_child(&mut tasks, left, p, false);
                        }
                        BinaryOp::Sub => {
                            if precedence(right) <= p || matches!(&**right, Expr::Unary { op: UnaryOp::Neg | UnaryOp::Pos, .. }) {
                                push_wrapped(&mut tasks, right, "(", ")");
                            } else {
                                tasks.push(Task::Expr(right));
                            }
                            tasks.push(Task::Str(" - "));
                            push_child(&mut tasks, left, p, false);
                        }
                        BinaryOp::PlusMinus => {
                            push_child(&mut tasks, right, p, false);
                            tasks.push(Task::Str(" ± "));
                            push_child(&mut tasks, left, p, false);
                        }
                    }
                }
                Expr::Relation { op, left, right, .. } => {
                    push_child(&mut tasks, right, 2, false);
                    tasks.push(Task::Str(match op {
                        RelationOp::Eq => " = ",
                        RelationOp::Ne => " # ",
                        RelationOp::Lt => " < ",
                        RelationOp::Le => " <= ",
                        RelationOp::Gt => " > ",
                        RelationOp::Ge => " >= ",
                    }));
                    push_child(&mut tasks, left, 2, false);
                }
                Expr::Call { name, args, .. } => match (school_logs, name.as_str(), args.as_slice()) {
                    (true, "log", [arg]) => {
                        // School `log(x)` is base-10: Maxima's `log` is natural.
                        tasks.push(Task::Str(")/log(10))"));
                        tasks.push(Task::Expr(arg));
                        tasks.push(Task::Str("(log("));
                    }
                    (true, "log", [a, b]) => {
                        // School `log(a,b)` is base-b.
                        tasks.push(Task::Str("))"));
                        tasks.push(Task::Expr(b));
                        tasks.push(Task::Str(")/log("));
                        tasks.push(Task::Expr(a));
                        tasks.push(Task::Str("(log("));
                    }
                    _ => {
                        tasks.push(Task::Str(")"));
                        for (i, arg) in args.iter().enumerate().rev() {
                            tasks.push(Task::Expr(arg));
                            if i > 0 {
                                tasks.push(Task::Str(","));
                            }
                        }
                        tasks.push(Task::Str("("));
                        // School `ln` is Maxima's natural-log function `log`.
                        tasks.push(Task::Str(if name == "ln" { "log" } else { name.as_str() }));
                    }
                },
                Expr::List { items, .. } => {
                    tasks.push(Task::Str("]"));
                    for (i, item) in items.iter().enumerate().rev() {
                        tasks.push(Task::Expr(item));
                        if i > 0 {
                            tasks.push(Task::Str(","));
                        }
                    }
                    tasks.push(Task::Str("["));
                }
                Expr::Set { items, .. } => {
                    tasks.push(Task::Str("}"));
                    for (i, item) in items.iter().enumerate().rev() {
                        tasks.push(Task::Expr(item));
                        if i > 0 {
                            tasks.push(Task::Str(","));
                        }
                    }
                    tasks.push(Task::Str("{"));
                }
                Expr::Index { target, indices, .. } => {
                    tasks.push(Task::Str("]"));
                    for (i, index) in indices.iter().enumerate().rev() {
                        tasks.push(Task::Expr(index));
                        if i > 0 {
                            tasks.push(Task::Str(","));
                        }
                    }
                    tasks.push(Task::Str("["));
                    if is_primary(target) {
                        tasks.push(Task::Expr(target));
                    } else {
                        push_wrapped(&mut tasks, target, "(", ")");
                    }
                }
            },
        }
    }
    out
}

/// Render an AST expression as Maxima source for school commands: school
/// `log(x)` and `log(a,b)` become base-10/base-b ratios.
pub(crate) fn to_maxima(expr: &Expr) -> String {
    render_with(expr, true)
}

/// Render an AST expression as raw Maxima source: `log(...)` keeps Maxima's
/// natural-log meaning (used by the raw Maxima document command).
pub(crate) fn to_maxima_raw(expr: &Expr) -> String {
    render_with(expr, false)
}

/// A Maxima batch command built from typed AST inputs.
#[derive(Debug, Clone)]
pub(crate) enum MaximaCommand {
    Eval(Expr),
    Float(Expr),
    Call { name: String, args: Vec<Expr> },
    Solve { equation: Expr, variable: String },
    SolveNumeric { equation: Expr, variable: String },
    RealSolve { equation: Expr, variable: String, use_solvereal: bool, float: bool },
    PolySolve { equation: Expr, variable: String },
    Limit { expr: Expr, variable: String, point: Expr },
    Taylor { expr: Expr, variable: String, point: Expr, order: usize },
    Ode { equation: Expr, dependent: String, independent: String },
    Tex(Expr),
    Sample { expr: Expr, variable: String, xs: Vec<String> },
    UnitConvert { number: Expr, unit: Expr, target: Expr, float: bool },
    LinearSolve { equations: Vec<Expr>, variables: Vec<String> },
    CoefficientBlock { lhs: Expr, rhs: Expr, variable: String },
    VectorDot { u: Expr, v: Expr },
    VectorCross { u: Expr, v: Expr },
    VectorNorm(Expr),
    Rotate3d { vector: Expr, axis: RotationAxis, degrees: f64 },
}

/// Axis for a 3D rotation matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RotationAxis {
    X,
    Y,
    Z,
}

impl MaximaCommand {
    pub(crate) fn eval(expr: Expr) -> Self {
        Self::Eval(expr)
    }

    pub(crate) fn float(expr: Expr) -> Self {
        Self::Float(expr)
    }

    pub(crate) fn call(name: impl Into<String>, args: Vec<Expr>) -> Self {
        Self::Call { name: name.into(), args }
    }

    pub(crate) fn solve(equation: Expr, variable: impl Into<String>) -> Self {
        Self::Solve { equation, variable: variable.into() }
    }

    pub(crate) fn solve_numeric(equation: Expr, variable: impl Into<String>) -> Self {
        Self::SolveNumeric { equation, variable: variable.into() }
    }

    pub(crate) fn real_solve(equation: Expr, variable: impl Into<String>, use_solvereal: bool, float: bool) -> Self {
        Self::RealSolve { equation, variable: variable.into(), use_solvereal, float }
    }

    pub(crate) fn poly_solve(equation: Expr, variable: impl Into<String>) -> Self {
        Self::PolySolve { equation, variable: variable.into() }
    }

    pub(crate) fn limit(expr: Expr, variable: impl Into<String>, point: Expr) -> Self {
        Self::Limit { expr, variable: variable.into(), point }
    }

    pub(crate) fn taylor(expr: Expr, variable: impl Into<String>, point: Expr, order: usize) -> Self {
        Self::Taylor { expr, variable: variable.into(), point, order }
    }

    pub(crate) fn ode(equation: Expr, dependent: impl Into<String>, independent: impl Into<String>) -> Self {
        Self::Ode { equation, dependent: dependent.into(), independent: independent.into() }
    }

    pub(crate) fn tex(expr: Expr) -> Self {
        Self::Tex(expr)
    }

    pub(crate) fn sample(expr: Expr, variable: impl Into<String>, xs: Vec<String>) -> Self {
        Self::Sample { expr, variable: variable.into(), xs }
    }

    pub(crate) fn unit_convert(number: Expr, unit: Expr, target: Expr, float: bool) -> Self {
        Self::UnitConvert { number, unit, target, float }
    }

    pub(crate) fn linear_solve(equations: Vec<Expr>, variables: Vec<String>) -> Self {
        Self::LinearSolve { equations, variables }
    }

    pub(crate) fn coefficient_block(lhs: Expr, rhs: Expr, variable: impl Into<String>) -> Self {
        Self::CoefficientBlock { lhs, rhs, variable: variable.into() }
    }

    pub(crate) fn vector_dot(u: Expr, v: Expr) -> Self {
        Self::VectorDot { u, v }
    }

    pub(crate) fn vector_cross(u: Expr, v: Expr) -> Self {
        Self::VectorCross { u, v }
    }

    pub(crate) fn vector_norm(vector: Expr) -> Self {
        Self::VectorNorm(vector)
    }

    pub(crate) fn rotate_3d(vector: Expr, axis: RotationAxis, degrees: f64) -> Self {
        Self::Rotate3d { vector, axis, degrees }
    }

    /// Render this command as one Maxima batch statement.
    pub(crate) fn to_maxima(&self) -> String {
        match self {
            Self::Eval(expr) => to_maxima(expr),
            Self::Float(expr) => format!("float({})", to_maxima(expr)),
            Self::Call { name, args } => {
                let mut out = String::new();
                out.push_str(name);
                out.push('(');
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&to_maxima(arg));
                }
                out.push(')');
                out
            }
            Self::Solve { equation, variable } => simplified_solve(&to_maxima(equation), variable),
            Self::SolveNumeric { equation, variable } => format!("nsolve({},{variable})", to_maxima(equation)),
            Self::RealSolve { equation, variable, use_solvereal, float } => {
                let inner = if *use_solvereal && !*float {
                    // SolveReal keeps decimal literals as floats; exact mode
                    // sends them as fractions so `0,5` gives `3/2`, not `1.5`.
                    real_solve_code(&to_maxima(&rationalize_decimals(equation)), variable, true)
                } else {
                    real_solve_code(&to_maxima(equation), variable, *use_solvereal)
                };
                if *float { format!("float({inner})") } else { inner }
            }
            Self::PolySolve { equation, variable } => {
                format!("to_poly_solve([{}],[{}])", to_maxima(equation), variable)
            }
            Self::Limit { expr, variable, point } => format!("limit({},{variable},{})", to_maxima(expr), to_maxima(point)),
            Self::Taylor { expr, variable, point, order } => format!("taylor({},{variable},{},{})", to_maxima(expr), to_maxima(point), order),
            Self::Ode { equation, dependent, independent } => {
                let rendered = to_maxima(equation);
                let quoted = rendered.replacen("diff(", "'diff(", 1);
                format!("ode2({quoted},{dependent},{independent})")
            }
            Self::Tex(expr) => format!("tex({})", to_maxima(expr)),
            Self::Sample { expr, variable, xs } => {
                format!("makelist(errcatch([X, float(ev({},{} = X))]), X, [{}])", to_maxima(expr), variable, xs.join(","))
            }
            Self::UnitConvert { number, unit, target, float } => {
                let base = format!("(({} ` ({})) `` ({}))", to_maxima(number), to_maxima(unit), to_maxima(target));
                if *float { format!("float({base})") } else { base }
            }
            Self::LinearSolve { equations, variables } => {
                let eqs: Vec<String> = equations.iter().map(to_maxima).collect();
                let vars: Vec<String> = variables.to_vec();
                format!("linsolve([{}],[{}])", eqs.join(","), vars.join(","))
            }
            Self::CoefficientBlock { lhs, rhs, variable } => {
                let mut out = String::new();
                let _ = write!(
                    out,
                    "block([e: expand(({}) - ({})), A, B, C], A: coeff(e, {variable}, 2), B: coeff(e, {variable}, 1), C: coeff(e, {variable}, 0), if A=0 and B=0 then NONE else if A=0 then [0, B, C, NONE] else [A, B/A, C/A, (B/A)^2-4*(C/A)])",
                    to_maxima(lhs),
                    to_maxima(rhs)
                );
                out
            }
            Self::VectorDot { u, v } => {
                let u = to_maxima(u);
                let v = to_maxima(v);
                format!("sum({u}[i]*{v}[i],i,1,length({u}))")
            }
            Self::VectorCross { u, v } => format!("express({} ~ {})", to_maxima(u), to_maxima(v)),
            Self::VectorNorm(vector) => {
                let v = to_maxima(vector);
                format!("sqrt(sum({v}[i]^2,i,1,length({v})))")
            }
            Self::Rotate3d { vector, axis, degrees } => {
                let angle = degrees;
                let radians = format!("({angle}*%pi/180)");
                let c = format!("cos({radians})");
                let sn = format!("sin({radians})");
                let rotation = match axis {
                    RotationAxis::X => format!("matrix([1,0,0],[0,{c},-{sn}],[0,{sn},{c}])"),
                    RotationAxis::Y => format!("matrix([{c},0,{sn}],[0,1,0],[-{sn},0,{c}])"),
                    RotationAxis::Z => format!("matrix([{c},-{sn},0],[{sn},{c},0],[0,0,1])"),
                };
                let elements = match vector {
                    Expr::List { items, .. } => items.iter().map(to_maxima).collect::<Vec<_>>().join(","),
                    other => to_maxima(other),
                };
                format!("{rotation}.transpose(matrix([{elements}]))")
            }
        }
    }
}

/// Render a validated definition as a Maxima assignment.
pub(crate) fn render_definition(def: &DefinitionAst) -> String {
    if def.params.is_empty() {
        format!("{} : {}", def.name, to_maxima(&def.body))
    } else {
        format!("{}({}) := {}", def.name, def.params.join(","), to_maxima(&def.body))
    }
}

/// Parse a decimal or exponent number literal into an exact fraction
/// (`0.5` → `1/2`, `1.5e-2` → `3/200`). Plain integers, digit strings and
/// exponents that overflow `u128` return `None` and stay as written.
fn exact_fraction(text: &str) -> Option<(u128, u128)> {
    if !text.contains(['.', 'e', 'E']) {
        return None;
    }
    let (mantissa, exp) = match text.find(['e', 'E']) {
        Some(i) => (&text[..i], text[i + 1..].parse::<i32>().ok()?),
        None => (text, 0),
    };
    let (int_part, frac_part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{int_part}{frac_part}");
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut num: u128 = digits.parse().ok()?;
    let mut den: u128 = 10u128.checked_pow(frac_part.len() as u32)?;
    if exp > 0 {
        num = num.checked_mul(10u128.checked_pow(u32::try_from(exp).ok()?)?)?;
    } else if exp < 0 {
        den = den.checked_mul(10u128.checked_pow(exp.unsigned_abs())?)?;
    }
    let g = gcd(num, den);
    Some((num / g, den / g))
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Rewrite decimal number literals as exact fractions so exact-mode solving
/// with SolveReal does not turn `0,5` or `2.0` into floats.
fn rationalize_decimals(expr: &Expr) -> Expr {
    match expr {
        Expr::Number { text, span } => match exact_fraction(text) {
            Some((num, 1)) => Expr::Number { text: num.to_string(), span: *span },
            Some((num, den)) => Expr::Binary {
                op: BinaryOp::Div,
                left: Box::new(Expr::Number { text: num.to_string(), span: *span }),
                right: Box::new(Expr::Number { text: den.to_string(), span: *span }),
                span: *span,
            },
            None => expr.clone(),
        },
        Expr::Unary { op, expr: inner, span } => Expr::Unary { op: *op, expr: Box::new(rationalize_decimals(inner)), span: *span },
        Expr::Binary { op, left, right, span } => {
            Expr::Binary { op: *op, left: Box::new(rationalize_decimals(left)), right: Box::new(rationalize_decimals(right)), span: *span }
        }
        Expr::Relation { op, left, right, span } => {
            Expr::Relation { op: *op, left: Box::new(rationalize_decimals(left)), right: Box::new(rationalize_decimals(right)), span: *span }
        }
        Expr::Call { name, args, span } => Expr::Call { name: name.clone(), args: args.iter().map(rationalize_decimals).collect(), span: *span },
        Expr::List { items, span } => Expr::List { items: items.iter().map(rationalize_decimals).collect(), span: *span },
        Expr::Set { items, span } => Expr::Set { items: items.iter().map(rationalize_decimals).collect(), span: *span },
        Expr::Index { target, indices, span } => {
            Expr::Index { target: Box::new(rationalize_decimals(target)), indices: indices.iter().map(rationalize_decimals).collect(), span: *span }
        }
        Expr::Symbol { .. } => expr.clone(),
    }
}

/// `solve` with simplified answers: `radcan` cancels `log(8)/log(2)` to `3`,
/// and `logcontract` keeps a logarithm that does not simplify combined
/// (`log(10)/log(2)`). If simplification fails, the raw solution is kept.
fn simplified_solve(equation: &str, variable: &str) -> String {
    format!(
        "block([_q: solve({equation},{variable})], if _q=[] then [] else block([_r: errcatch(logcontract(radcan(_q)))], if _r=[] then _q else first(_r)))"
    )
}

fn real_solve_code(equation: &str, variable: &str, use_solvereal: bool) -> String {
    if use_solvereal {
        return format!("solvereal({equation},{variable})");
    }
    let solved = simplified_solve(equation, variable);
    format!(
        "block([_s: {solved}], _s: if listp(_s) and _s # [] then sublist(_s, lambda([_e], freeof(%i, rhs(_e)))) else _s, if listp(_s) then sublist(_s, lambda([_e2], block([_r: errcatch(is(equal(ev(lhs({equation}),{variable}=rhs(_e2)), ev(rhs({equation}),{variable}=rhs(_e2)))))], _r # [] and is(first(_r) # false)))) else _s)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_precedence_without_changing_meaning() {
        let expr = Expr::binary(
            BinaryOp::Sub,
            Expr::binary(BinaryOp::Mul, Expr::number("2"), Expr::symbol("x")),
            Expr::binary(BinaryOp::Add, Expr::number("1"), Expr::number("3")),
        );
        assert_eq!(to_maxima(&expr), "2*x - (1 + 3)");
        assert_eq!(
            to_maxima(&Expr::binary(BinaryOp::Pow, Expr::binary(BinaryOp::Add, Expr::symbol("x"), Expr::number("1")), Expr::number("2"))),
            "(x + 1)^2"
        );
        assert_eq!(to_maxima(&Expr::unary(UnaryOp::Neg, Expr::binary(BinaryOp::Pow, Expr::number("2"), Expr::number("2")))), "-2^2");
    }

    #[test]
    fn renders_deep_add_chain_iteratively() {
        let body = format!("x{}", " + 1".repeat(16_380));
        let expr = crate::math::pipeline::parse_raw_checked(&body, &[]).expect("parse");
        let rendered = to_maxima(&expr);
        assert_eq!(rendered, body);
    }

    #[test]
    fn builds_typed_commands() {
        let eq = Expr::relation(RelationOp::Eq, Expr::binary(BinaryOp::Pow, Expr::symbol("x"), Expr::number("2")), Expr::number("4"));
        let solved = MaximaCommand::solve(eq.clone(), "x").to_maxima();
        assert!(solved.starts_with("block([_q: solve(x^2 = 4,x)], if _q=[] then [] else block([_r: errcatch(logcontract(radcan(_q)))],"), "{solved}");
        let real = MaximaCommand::real_solve(eq.clone(), "x", false, false).to_maxima();
        assert!(real.starts_with("block([_s: block([_q: solve(x^2 = 4,x)]"), "{real}");
        assert!(real.contains("block([_r: errcatch(is(equal(ev(lhs(x^2 = 4),x=rhs(_e2)), ev(rhs(x^2 = 4),x=rhs(_e2)))))]"), "{real}");
        assert!(real.contains("_r # [] and is(first(_r) # false)"), "{real}");
        assert!(MaximaCommand::real_solve(eq.clone(), "x", false, true).to_maxima().starts_with("float(block("));
        let decimal = Expr::relation(RelationOp::Eq, Expr::binary(BinaryOp::Mul, Expr::number("0.5"), Expr::symbol("x")), Expr::number("2.0"));
        assert_eq!(MaximaCommand::real_solve(decimal.clone(), "x", true, false).to_maxima(), "solvereal(1/2*x = 2,x)");
        assert_eq!(MaximaCommand::real_solve(decimal, "x", true, true).to_maxima(), "float(solvereal(0.5*x = 2.0,x))");
        assert_eq!(exact_fraction("0.333"), Some((333, 1000)));
        assert_eq!(exact_fraction("1.5e-2"), Some((3, 200)));
        assert_eq!(exact_fraction("0.0"), Some((0, 1)));
        assert_eq!(exact_fraction("5."), Some((5, 1)));
        assert_eq!(exact_fraction(".5"), Some((1, 2)));
        assert_eq!(exact_fraction("1e3"), Some((1000, 1)));
        assert_eq!(exact_fraction("1e40"), None);
        assert_eq!(exact_fraction("1e-40"), None);
        assert_eq!(exact_fraction("12"), None);
        assert_eq!(to_maxima(&Expr::call("ln", vec![Expr::symbol("x")])), "log(x)");
        let school = |source: &str| to_maxima(&crate::math::pipeline::parse_school_checked(source, &[]).expect(source));
        assert_eq!(school("ln(e)"), "log(%e)");
        assert_eq!(school("log(10)"), "(log(10)/log(10))");
        assert_eq!(school("log(8,2)"), "(log(8)/log(2))");
        assert_eq!(school("log(1.5)"), "(log(1.5)/log(10))");
        assert_eq!(school("e^x = 2"), "%e^x = 2");
        let raw = crate::math::pipeline::parse_raw_checked("log(%e)", &[]).expect("raw log");
        assert_eq!(to_maxima_raw(&raw), "log(%e)");
        assert_eq!(to_maxima(&raw), "(log(%e)/log(10))");
        assert_eq!(
            MaximaCommand::poly_solve(Expr::relation(RelationOp::Gt, Expr::symbol("x"), Expr::number("0")), "x").to_maxima(),
            "to_poly_solve([x > 0],[x])"
        );
        assert_eq!(MaximaCommand::taylor(Expr::call("sin", vec![Expr::symbol("x")]), "x", Expr::number("0"), 3).to_maxima(), "taylor(sin(x),x,0,3)");
        let u = Expr::list(vec![Expr::number("1"), Expr::number("2")]);
        let v = Expr::list(vec![Expr::number("3"), Expr::number("4")]);
        assert_eq!(MaximaCommand::vector_dot(u.clone(), v.clone()).to_maxima(), "sum([1,2][i]*[3,4][i],i,1,length([1,2]))");
        let a = Expr::list(vec![Expr::number("1"), Expr::number("2"), Expr::number("3")]);
        let b = Expr::list(vec![Expr::number("4"), Expr::number("5"), Expr::number("6")]);
        assert_eq!(MaximaCommand::vector_cross(a, b).to_maxima(), "express([1,2,3] ~ [4,5,6])");
        assert_eq!(
            MaximaCommand::coefficient_block(Expr::binary(BinaryOp::Pow, Expr::symbol("x"), Expr::number("2")), Expr::number("4"), "x").to_maxima(),
            "block([e: expand((x^2) - (4)), A, B, C], A: coeff(e, x, 2), B: coeff(e, x, 1), C: coeff(e, x, 0), if A=0 and B=0 then NONE else if A=0 then [0, B, C, NONE] else [A, B/A, C/A, (B/A)^2-4*(C/A)])"
        );
        let rotation =
            MaximaCommand::rotate_3d(Expr::list(vec![Expr::symbol("x"), Expr::symbol("y"), Expr::symbol("z")]), RotationAxis::Z, 90.0).to_maxima();
        assert_eq!(
            rotation,
            "matrix([cos((90*%pi/180)),-sin((90*%pi/180)),0],[sin((90*%pi/180)),cos((90*%pi/180)),0],[0,0,1]).transpose(matrix([x,y,z]))"
        );
        assert_eq!(MaximaCommand::unit_convert(Expr::number("5"), Expr::symbol("km"), Expr::symbol("m"), false).to_maxima(), "((5 ` (km)) `` (m))");
    }
}
