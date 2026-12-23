//! Abstract syntax tree for document-derived mathematics.
//!
//! The AST is the boundary between user notation, security policy and Maxima
//! code. It contains no Maxima strings, no source characters and no policy
//! decisions: the parser builds it, [`super::validate`] checks it and
//! [`super::codegen`] turns it into Maxima code.

use super::error::MathError;

/// A mathematical expression.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Expr {
    /// A numeric literal, kept as written (for example `2.5` or `1e-3`).
    Number(String),
    /// A bare name: a variable, a constant (`%pi`, `inf`) or a symbolic atom.
    Symbol(String),
    /// Prefix negation, unary plus or postfix factorial.
    Unary { op: UnaryOp, expr: Box<Expr> },
    /// Infix arithmetic.
    Binary { op: BinaryOp, left: Box<Expr>, right: Box<Expr> },
    /// A comparison or equation (`x^2 = 4`, `x < 2`).
    Relation { op: RelationOp, left: Box<Expr>, right: Box<Expr> },
    /// A function call (`solve(x = 1, x)`).
    Call { name: String, args: Vec<Expr> },
    /// A Maxima list (`[1, 2, 3]`).
    List(Vec<Expr>),
    /// A Maxima set (`{1, 2}`).
    Set(Vec<Expr>),
    /// A list/matrix index (`m[1, 2]`).
    Index { target: Box<Expr>, indices: Vec<Expr> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnaryOp {
    Neg,
    Pos,
    Factorial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    /// The `±` branch marker, expanded before execution.
    PlusMinus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelationOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Expr {
    pub(crate) fn number(text: impl Into<String>) -> Self {
        Self::Number(text.into())
    }

    pub(crate) fn symbol(name: impl Into<String>) -> Self {
        Self::Symbol(name.into())
    }

    pub(crate) fn unary(op: UnaryOp, expr: Expr) -> Self {
        Self::Unary { op, expr: Box::new(expr) }
    }

    pub(crate) fn binary(op: BinaryOp, left: Expr, right: Expr) -> Self {
        Self::Binary { op, left: Box::new(left), right: Box::new(right) }
    }

    pub(crate) fn relation(op: RelationOp, left: Expr, right: Expr) -> Self {
        Self::Relation { op, left: Box::new(left), right: Box::new(right) }
    }

    pub(crate) fn call(name: impl Into<String>, args: Vec<Expr>) -> Self {
        Self::Call { name: name.into(), args }
    }

    /// True for a relation that is an inequality, including `#`.
    pub(crate) fn is_inequality(&self) -> bool {
        let mut work = vec![self];
        while let Some(expr) = work.pop() {
            match expr {
                Self::Relation { op: RelationOp::Ne | RelationOp::Lt | RelationOp::Le | RelationOp::Gt | RelationOp::Ge, .. } => return true,
                Self::Relation { left, right, .. } | Self::Binary { left, right, .. } => {
                    work.push(left);
                    work.push(right);
                }
                Self::Unary { expr, .. } => work.push(expr),
                Self::Call { args, .. } | Self::List(args) | Self::Set(args) => work.extend(args.iter()),
                Self::Index { target, indices } => {
                    work.push(target);
                    work.extend(indices.iter());
                }
                Self::Number(_) | Self::Symbol(_) => {}
            }
        }
        false
    }

    /// True when the expression is an equation (`lhs = rhs`).
    pub(crate) fn is_equation(&self) -> bool {
        matches!(self, Self::Relation { op: RelationOp::Eq, .. })
    }

    /// Turn a bare expression into `expr = 0`; keep relations unchanged.
    pub(crate) fn into_equation(self) -> Self {
        if matches!(self, Self::Relation { .. }) { self } else { Self::relation(RelationOp::Eq, self, Self::number("0")) }
    }

    /// Expand every `±` into the two `+`/`-` branches, like WordMat shows both.
    ///
    /// The walk is iterative and bounded: deep sums cannot overflow the stack,
    /// and a hostile document cannot turn many `±` marks into an exponential
    /// number of Maxima batches.
    pub(crate) fn expand_plus_minus(&self) -> Result<Vec<Self>, MathError> {
        let mut has_pm = false;
        let mut nodes = 0usize;
        let mut work = vec![self];
        while let Some(expr) = work.pop() {
            nodes += 1;
            match expr {
                Self::Binary { op: BinaryOp::PlusMinus, left, right } => {
                    has_pm = true;
                    work.push(left);
                    work.push(right);
                }
                Self::Unary { expr, .. } => work.push(expr),
                Self::Binary { left, right, .. } | Self::Relation { left, right, .. } => {
                    work.push(left);
                    work.push(right);
                }
                Self::Call { args, .. } | Self::List(args) | Self::Set(args) => work.extend(args.iter()),
                Self::Index { target, indices } => {
                    work.push(target);
                    work.extend(indices.iter());
                }
                Self::Number(_) | Self::Symbol(_) => {}
            }
        }
        if !has_pm {
            return Ok(vec![self.clone()]);
        }
        if nodes > MAX_PLUS_MINUS_NODES {
            return Err(MathError::limit("The expression is too large to expand ±"));
        }
        let mut tasks = vec![ExpandTask::Visit(self)];
        let mut results: Vec<Vec<Self>> = Vec::new();
        while let Some(task) = tasks.pop() {
            match task {
                ExpandTask::Visit(expr) => match expr {
                    Self::Number(_) | Self::Symbol(_) => results.push(vec![expr.clone()]),
                    Self::Unary { op, expr } => {
                        tasks.push(ExpandTask::Unary(*op));
                        tasks.push(ExpandTask::Visit(expr));
                    }
                    Self::Binary { op, left, right } => {
                        tasks.push(ExpandTask::Binary(*op));
                        tasks.push(ExpandTask::Visit(right));
                        tasks.push(ExpandTask::Visit(left));
                    }
                    Self::Relation { op, left, right } => {
                        tasks.push(ExpandTask::Relation(*op));
                        tasks.push(ExpandTask::Visit(right));
                        tasks.push(ExpandTask::Visit(left));
                    }
                    Self::Call { name, args } => {
                        tasks.push(ExpandTask::Call(name, args.len()));
                        for arg in args.iter().rev() {
                            tasks.push(ExpandTask::Visit(arg));
                        }
                    }
                    Self::List(items) => {
                        tasks.push(ExpandTask::List(items.len()));
                        for item in items.iter().rev() {
                            tasks.push(ExpandTask::Visit(item));
                        }
                    }
                    Self::Set(items) => {
                        tasks.push(ExpandTask::Set(items.len()));
                        for item in items.iter().rev() {
                            tasks.push(ExpandTask::Visit(item));
                        }
                    }
                    Self::Index { target, indices } => {
                        tasks.push(ExpandTask::Index(indices.len()));
                        for index in indices.iter().rev() {
                            tasks.push(ExpandTask::Visit(index));
                        }
                        tasks.push(ExpandTask::Visit(target));
                    }
                },
                ExpandTask::Unary(op) => {
                    let child = pop_variants(&mut results);
                    let mut out = Vec::new();
                    for item in child {
                        push_variant(&mut out, Self::Unary { op, expr: Box::new(item) })?;
                    }
                    results.push(out);
                }
                ExpandTask::Binary(op) => {
                    let right = pop_variants(&mut results);
                    let left = pop_variants(&mut results);
                    let mut out = Vec::new();
                    for l in &left {
                        for r in &right {
                            if op == BinaryOp::PlusMinus {
                                push_variant(&mut out, Self::Binary { op: BinaryOp::Add, left: Box::new(l.clone()), right: Box::new(r.clone()) })?;
                                push_variant(&mut out, Self::Binary { op: BinaryOp::Sub, left: Box::new(l.clone()), right: Box::new(r.clone()) })?;
                            } else {
                                push_variant(&mut out, Self::Binary { op, left: Box::new(l.clone()), right: Box::new(r.clone()) })?;
                            }
                        }
                    }
                    results.push(out);
                }
                ExpandTask::Relation(op) => {
                    let right = pop_variants(&mut results);
                    let left = pop_variants(&mut results);
                    let mut out = Vec::new();
                    for l in &left {
                        for r in &right {
                            push_variant(&mut out, Self::Relation { op, left: Box::new(l.clone()), right: Box::new(r.clone()) })?;
                        }
                    }
                    results.push(out);
                }
                ExpandTask::Call(name, count) => {
                    let groups = take_groups(&mut results, count);
                    let combos = cartesian(&groups)?;
                    let mut out = Vec::new();
                    for args in combos {
                        push_variant(&mut out, Self::Call { name: name.to_string(), args })?;
                    }
                    results.push(out);
                }
                ExpandTask::List(count) => {
                    let groups = take_groups(&mut results, count);
                    let combos = cartesian(&groups)?;
                    let mut out = Vec::new();
                    for items in combos {
                        push_variant(&mut out, Self::List(items))?;
                    }
                    results.push(out);
                }
                ExpandTask::Set(count) => {
                    let groups = take_groups(&mut results, count);
                    let combos = cartesian(&groups)?;
                    let mut out = Vec::new();
                    for items in combos {
                        push_variant(&mut out, Self::Set(items))?;
                    }
                    results.push(out);
                }
                ExpandTask::Index(count) => {
                    let groups = take_groups(&mut results, count + 1);
                    let mut iter = groups.into_iter();
                    let targets = iter.next().unwrap_or_else(|| vec![Self::Symbol(String::new())]);
                    let index_groups: Vec<Vec<Self>> = iter.collect();
                    let index_combos = cartesian(&index_groups)?;
                    let mut out = Vec::new();
                    for target in &targets {
                        for indices in &index_combos {
                            push_variant(&mut out, Self::Index { target: Box::new(target.clone()), indices: indices.clone() })?;
                        }
                    }
                    results.push(out);
                }
            }
        }
        if let Some(mut out) = results.pop()
            && !out.is_empty()
        {
            return Ok(std::mem::take(&mut out));
        }
        Err(MathError::internal("Could not expand ±"))
    }

    /// True when a call to `name` occurs anywhere in the expression.
    pub(crate) fn contains_call(&self, name: &str) -> bool {
        let mut work = vec![self];
        while let Some(expr) = work.pop() {
            match expr {
                Self::Call { name: called, args } => {
                    if called.eq_ignore_ascii_case(name) {
                        return true;
                    }
                    work.extend(args.iter());
                }
                Self::Unary { expr, .. } => work.push(expr),
                Self::Binary { left, right, .. } | Self::Relation { left, right, .. } => {
                    work.push(left);
                    work.push(right);
                }
                Self::List(items) | Self::Set(items) => work.extend(items.iter()),
                Self::Index { target, indices } => {
                    work.push(target);
                    work.extend(indices.iter());
                }
                Self::Number(_) | Self::Symbol(_) => {}
            }
        }
        false
    }
}

/// Maximum branches produced by expanding `±`. School equations have one,
/// rarely two; the cap keeps hostile input from multiplying Maxima batches.
const MAX_PLUS_MINUS_BRANCHES: usize = 32;
/// Maximum expression nodes for which `±` expansion runs. Long flat sums in
/// definitions still work; they do not use this path.
const MAX_PLUS_MINUS_NODES: usize = 4096;

enum ExpandTask<'a> {
    Visit(&'a Expr),
    Unary(UnaryOp),
    Binary(BinaryOp),
    Relation(RelationOp),
    Call(&'a str, usize),
    List(usize),
    Set(usize),
    Index(usize),
}

fn push_variant(out: &mut Vec<Expr>, expr: Expr) -> Result<(), MathError> {
    if out.len() >= MAX_PLUS_MINUS_BRANCHES {
        return Err(MathError::limit("The expression has too many ± branches"));
    }
    out.push(expr);
    Ok(())
}

fn pop_variants(results: &mut Vec<Vec<Expr>>) -> Vec<Expr> {
    results.pop().unwrap_or_else(|| vec![Expr::Symbol(String::new())])
}

fn take_groups(results: &mut Vec<Vec<Expr>>, count: usize) -> Vec<Vec<Expr>> {
    let mut groups = Vec::with_capacity(count);
    for _ in 0..count {
        groups.push(pop_variants(results));
    }
    groups.reverse();
    groups
}

fn cartesian(groups: &[Vec<Expr>]) -> Result<Vec<Vec<Expr>>, MathError> {
    let mut combos: Vec<Vec<Expr>> = vec![Vec::new()];
    for choices in groups {
        let mut next = Vec::new();
        for combo in &combos {
            for choice in choices {
                let mut item = combo.clone();
                item.push(choice.clone());
                if next.len() >= MAX_PLUS_MINUS_BRANCHES {
                    return Err(MathError::limit("The expression has too many ± branches"));
                }
                next.push(item);
            }
        }
        combos = next;
    }
    Ok(combos)
}

enum CloneTask<'a> {
    Visit(&'a Expr),
    Unary(UnaryOp),
    Binary(BinaryOp),
    Relation(RelationOp),
    Call(&'a str, usize),
    List(usize),
    Set(usize),
    Index(usize),
}

/// Iterative clone so deep left-deep sums do not overflow the stack.
impl Clone for Expr {
    fn clone(&self) -> Self {
        let mut tasks = vec![CloneTask::Visit(self)];
        let mut results: Vec<Expr> = Vec::new();
        while let Some(task) = tasks.pop() {
            match task {
                CloneTask::Visit(expr) => match expr {
                    Expr::Number(text) => results.push(Expr::Number(text.clone())),
                    Expr::Symbol(text) => results.push(Expr::Symbol(text.clone())),
                    Expr::Unary { op, expr } => {
                        tasks.push(CloneTask::Unary(*op));
                        tasks.push(CloneTask::Visit(expr));
                    }
                    Expr::Binary { op, left, right } => {
                        tasks.push(CloneTask::Binary(*op));
                        tasks.push(CloneTask::Visit(right));
                        tasks.push(CloneTask::Visit(left));
                    }
                    Expr::Relation { op, left, right } => {
                        tasks.push(CloneTask::Relation(*op));
                        tasks.push(CloneTask::Visit(right));
                        tasks.push(CloneTask::Visit(left));
                    }
                    Expr::Call { name, args } => {
                        tasks.push(CloneTask::Call(name, args.len()));
                        for arg in args.iter().rev() {
                            tasks.push(CloneTask::Visit(arg));
                        }
                    }
                    Expr::List(items) => {
                        tasks.push(CloneTask::List(items.len()));
                        for item in items.iter().rev() {
                            tasks.push(CloneTask::Visit(item));
                        }
                    }
                    Expr::Set(items) => {
                        tasks.push(CloneTask::Set(items.len()));
                        for item in items.iter().rev() {
                            tasks.push(CloneTask::Visit(item));
                        }
                    }
                    Expr::Index { target, indices } => {
                        tasks.push(CloneTask::Index(indices.len()));
                        for index in indices.iter().rev() {
                            tasks.push(CloneTask::Visit(index));
                        }
                        tasks.push(CloneTask::Visit(target));
                    }
                },
                CloneTask::Unary(op) => {
                    let child = pop_cloned(&mut results);
                    results.push(Expr::Unary { op, expr: Box::new(child) });
                }
                CloneTask::Binary(op) => {
                    let right = pop_cloned(&mut results);
                    let left = pop_cloned(&mut results);
                    results.push(Expr::Binary { op, left: Box::new(left), right: Box::new(right) });
                }
                CloneTask::Relation(op) => {
                    let right = pop_cloned(&mut results);
                    let left = pop_cloned(&mut results);
                    results.push(Expr::Relation { op, left: Box::new(left), right: Box::new(right) });
                }
                CloneTask::Call(name, count) => {
                    let mut args = take_cloned(&mut results, count);
                    args.reverse();
                    results.push(Expr::Call { name: name.to_string(), args });
                }
                CloneTask::List(count) => {
                    let mut items = take_cloned(&mut results, count);
                    items.reverse();
                    results.push(Expr::List(items));
                }
                CloneTask::Set(count) => {
                    let mut items = take_cloned(&mut results, count);
                    items.reverse();
                    results.push(Expr::Set(items));
                }
                CloneTask::Index(count) => {
                    let mut items = take_cloned(&mut results, count + 1);
                    items.reverse();
                    let mut iter = items.into_iter();
                    let target = iter.next().unwrap_or_else(|| Expr::Symbol(String::new()));
                    results.push(Expr::Index { target: Box::new(target), indices: iter.collect() });
                }
            }
        }
        pop_cloned(&mut results)
    }
}

fn pop_cloned(results: &mut Vec<Expr>) -> Expr {
    results.pop().unwrap_or_else(|| Expr::Symbol(String::new()))
}

fn take_cloned(results: &mut Vec<Expr>, count: usize) -> Vec<Expr> {
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        items.push(pop_cloned(results));
    }
    items
}

fn take_children(expr: &mut Expr, work: &mut Vec<Expr>) {
    let dummy = || Expr::Symbol(String::new());
    match expr {
        Expr::Unary { expr: child, .. } => work.push(std::mem::replace(child.as_mut(), dummy())),
        Expr::Binary { left, right, .. } | Expr::Relation { left, right, .. } => {
            work.push(std::mem::replace(left.as_mut(), dummy()));
            work.push(std::mem::replace(right.as_mut(), dummy()));
        }
        Expr::Call { args, .. } | Expr::List(args) | Expr::Set(args) => work.append(args),
        Expr::Index { target, indices } => {
            work.push(std::mem::replace(target.as_mut(), dummy()));
            work.append(indices);
        }
        Expr::Number(_) | Expr::Symbol(_) => {}
    }
}

impl Drop for Expr {
    fn drop(&mut self) {
        let mut work = Vec::new();
        take_children(self, &mut work);
        while let Some(mut expr) = work.pop() {
            take_children(&mut expr, &mut work);
        }
    }
}

/// Parsed form of a stored definition (`f(x) := ...` or `g : 9.82`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DefinitionAst {
    pub name: String,
    pub params: Vec<String>,
    pub body: Expr,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::parse::parse_expression;

    fn parsed(source: &str) -> Expr {
        parse_expression(source).expect("parse")
    }

    #[test]
    fn expands_nested_plus_minus_in_every_branch() {
        let branches = parsed("2*(1±3)").expand_plus_minus().expect("expand");
        assert_eq!(branches.len(), 2);
        assert_eq!(crate::math::codegen::to_maxima(&branches[0]), "2*(1 + 3)");
        assert_eq!(crate::math::codegen::to_maxima(&branches[1]), "2*(1 - 3)");
        let relation = parsed("x = 1±2").expand_plus_minus().expect("expand");
        assert_eq!(relation.len(), 2);
        assert_eq!(crate::math::codegen::to_maxima(&relation[0]), "x = 1 + 2");
        assert_eq!(crate::math::codegen::to_maxima(&relation[1]), "x = 1 - 2");
    }

    #[test]
    fn bounds_plus_minus_branches() {
        let source = format!("x{}", " ± 1".repeat(7));
        assert!(parsed(&source).expand_plus_minus().is_err());
    }

    #[test]
    fn deep_sum_without_plus_minus_clones_iteratively() {
        let body = format!("x{}", " + 1".repeat(16_380));
        let expr = parsed(&body);
        let copy = expr.clone();
        assert_eq!(crate::math::codegen::to_maxima(&copy), body);
        assert_eq!(expr.expand_plus_minus().expect("no expansion").len(), 1);
    }
}
