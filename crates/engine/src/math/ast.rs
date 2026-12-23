//! Abstract syntax tree for document-derived mathematics.
//!
//! The AST is the boundary between user notation, security policy and Maxima
//! code. It contains no Maxima strings, no source characters and no policy
//! decisions: the parser builds it, [`super::validate`] checks it and
//! [`super::codegen`] turns it into Maxima code.

use super::error::MathError;

/// A byte range in the user's original mathematical input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub(crate) fn new(start: usize, end: usize) -> Self {
        Self { start, end: end.max(start) }
    }

    pub(crate) fn join(self, other: Self) -> Self {
        if self.start == 0 && self.end == 0 {
            other
        } else if other.start == 0 && other.end == 0 {
            self
        } else {
            Self { start: self.start.min(other.start), end: self.end.max(other.end) }
        }
    }
}

/// A mathematical expression with the source span it came from.
#[derive(Debug)]
pub(crate) enum Expr {
    /// A numeric literal, kept as written (for example `2.5` or `1e-3`).
    Number { text: String, span: Span },
    /// A bare name: a variable, a constant (`%pi`, `inf`) or a symbolic atom.
    Symbol { name: String, span: Span },
    /// Prefix negation, unary plus or postfix factorial.
    Unary { op: UnaryOp, expr: Box<Expr>, span: Span },
    /// Infix arithmetic.
    Binary { op: BinaryOp, left: Box<Expr>, right: Box<Expr>, span: Span },
    /// A comparison or equation (`x^2 = 4`, `x < 2`).
    Relation { op: RelationOp, left: Box<Expr>, right: Box<Expr>, span: Span },
    /// A function call (`solve(x = 1, x)`).
    Call { name: String, args: Vec<Expr>, span: Span },
    /// A Maxima list (`[1, 2, 3]`).
    List { items: Vec<Expr>, span: Span },
    /// A Maxima set (`{1, 2}`).
    Set { items: Vec<Expr>, span: Span },
    /// A list/matrix index (`m[1, 2]`).
    Index { target: Box<Expr>, indices: Vec<Expr>, span: Span },
}

impl PartialEq for Expr {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Number { text: a, .. }, Self::Number { text: b, .. }) => a == b,
            (Self::Symbol { name: a, .. }, Self::Symbol { name: b, .. }) => a == b,
            (Self::Unary { op: a, expr: x, .. }, Self::Unary { op: b, expr: y, .. }) => a == b && x == y,
            (Self::Binary { op: a, left: x, right: y, .. }, Self::Binary { op: b, left: z, right: w, .. }) => a == b && x == z && y == w,
            (Self::Relation { op: a, left: x, right: y, .. }, Self::Relation { op: b, left: z, right: w, .. }) => a == b && x == z && y == w,
            (Self::Call { name: a, args: x, .. }, Self::Call { name: b, args: y, .. }) => a == b && x == y,
            (Self::List { items: a, .. }, Self::List { items: b, .. }) | (Self::Set { items: a, .. }, Self::Set { items: b, .. }) => a == b,
            (Self::Index { target: a, indices: x, .. }, Self::Index { target: b, indices: y, .. }) => a == b && x == y,
            _ => false,
        }
    }
}

impl Eq for Expr {}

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
        Self::Number { text: text.into(), span: Span::default() }
    }

    pub(crate) fn symbol(name: impl Into<String>) -> Self {
        Self::Symbol { name: name.into(), span: Span::default() }
    }

    pub(crate) fn unary(op: UnaryOp, expr: Expr) -> Self {
        Self::Unary { op, expr: Box::new(expr), span: Span::default() }
    }

    pub(crate) fn binary(op: BinaryOp, left: Expr, right: Expr) -> Self {
        Self::Binary { op, left: Box::new(left), right: Box::new(right), span: Span::default() }
    }

    pub(crate) fn relation(op: RelationOp, left: Expr, right: Expr) -> Self {
        Self::Relation { op, left: Box::new(left), right: Box::new(right), span: Span::default() }
    }

    pub(crate) fn call(name: impl Into<String>, args: Vec<Expr>) -> Self {
        Self::Call { name: name.into(), args, span: Span::default() }
    }

    #[cfg(test)]
    pub(crate) fn list(items: Vec<Expr>) -> Self {
        Self::List { items, span: Span::default() }
    }

    #[cfg(test)]
    pub(crate) fn set(items: Vec<Expr>) -> Self {
        Self::Set { items, span: Span::default() }
    }

    /// Source span in the user's input (empty for synthesized nodes).
    pub(crate) fn span(&self) -> Span {
        match self {
            Self::Number { span, .. }
            | Self::Symbol { span, .. }
            | Self::Unary { span, .. }
            | Self::Binary { span, .. }
            | Self::Relation { span, .. }
            | Self::Call { span, .. }
            | Self::List { span, .. }
            | Self::Set { span, .. }
            | Self::Index { span, .. } => *span,
        }
    }

    /// Attach a source span to this node.
    pub(crate) fn with_span(mut self, new_span: Span) -> Self {
        match &mut self {
            Self::Number { span, .. }
            | Self::Symbol { span, .. }
            | Self::Unary { span, .. }
            | Self::Binary { span, .. }
            | Self::Relation { span, .. }
            | Self::Call { span, .. }
            | Self::List { span, .. }
            | Self::Set { span, .. }
            | Self::Index { span, .. } => *span = new_span,
        }
        self
    }

    /// Free mathematical variables in appearance order, without constants.
    /// Function names are not variables; `sum`/`product` bind their index.
    pub(crate) fn free_variables(&self) -> Vec<String> {
        fn is_constant_symbol(name: &str) -> bool {
            name.starts_with('%') || matches!(name, "inf" | "minf" | "und" | "ind" | "true" | "false" | "pi")
        }
        let mut seen = Vec::new();
        // Work stack (LIFO) with pushed children in reverse so variables keep
        // their left-to-right appearance order. Iterative so a flat 64 KB sum
        // cannot overflow the worker stack.
        let mut work: Vec<(&Expr, Vec<String>)> = vec![(self, Vec::new())];
        while let Some((expr, bound)) = work.pop() {
            match expr {
                Expr::Number { .. } => {}
                Expr::Symbol { name, .. } => {
                    if !bound.iter().any(|b| b == name) && !is_constant_symbol(name) && !seen.iter().any(|v| v == name) {
                        seen.push(name.clone());
                    }
                }
                Expr::Unary { expr, .. } => work.push((expr, bound)),
                Expr::Binary { left, right, .. } | Expr::Relation { left, right, .. } => {
                    work.push((right, bound.clone()));
                    work.push((left, bound));
                }
                Expr::Call { name, args, .. } => {
                    let binds_index = matches!(name.as_str(), "sum" | "product") && args.len() >= 2;
                    if binds_index && let Expr::Symbol { name: index, .. } = &args[1] {
                        let mut nested = bound.clone();
                        nested.push(index.clone());
                        for arg in args[2..].iter().rev() {
                            work.push((arg, bound.clone()));
                        }
                        work.push((&args[0], nested));
                    } else {
                        for arg in args.iter().rev() {
                            work.push((arg, bound.clone()));
                        }
                    }
                }
                Expr::List { items, .. } | Expr::Set { items, .. } => {
                    for item in items.iter().rev() {
                        work.push((item, bound.clone()));
                    }
                }
                Expr::Index { target, indices, .. } => {
                    for index in indices.iter().rev() {
                        work.push((index, bound.clone()));
                    }
                    work.push((target, bound));
                }
            }
        }
        seen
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
                Self::Call { args, .. } | Self::List { items: args, .. } | Self::Set { items: args, .. } => work.extend(args.iter()),
                Self::Index { target, indices, .. } => {
                    work.push(target);
                    work.extend(indices.iter());
                }
                Self::Number { .. } | Self::Symbol { .. } => {}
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
        if matches!(self, Self::Relation { .. }) {
            self
        } else {
            let span = self.span();
            Self::relation(RelationOp::Eq, self, Self::number("0")).with_span(span)
        }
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
                Self::Binary { op: BinaryOp::PlusMinus, left, right, .. } => {
                    has_pm = true;
                    work.push(left);
                    work.push(right);
                }
                Self::Unary { expr, .. } => work.push(expr),
                Self::Binary { left, right, .. } | Self::Relation { left, right, .. } => {
                    work.push(left);
                    work.push(right);
                }
                Self::Call { args, .. } | Self::List { items: args, .. } | Self::Set { items: args, .. } => work.extend(args.iter()),
                Self::Index { target, indices, .. } => {
                    work.push(target);
                    work.extend(indices.iter());
                }
                Self::Number { .. } | Self::Symbol { .. } => {}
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
                    Self::Number { .. } | Self::Symbol { .. } => results.push(vec![expr.clone()]),
                    Self::Unary { op, expr, span } => {
                        tasks.push(ExpandTask::Unary(*op, *span));
                        tasks.push(ExpandTask::Visit(expr));
                    }
                    Self::Binary { op, left, right, span } => {
                        tasks.push(ExpandTask::Binary(*op, *span));
                        tasks.push(ExpandTask::Visit(right));
                        tasks.push(ExpandTask::Visit(left));
                    }
                    Self::Relation { op, left, right, span } => {
                        tasks.push(ExpandTask::Relation(*op, *span));
                        tasks.push(ExpandTask::Visit(right));
                        tasks.push(ExpandTask::Visit(left));
                    }
                    Self::Call { name, args, span } => {
                        tasks.push(ExpandTask::Call(name, args.len(), *span));
                        for arg in args.iter().rev() {
                            tasks.push(ExpandTask::Visit(arg));
                        }
                    }
                    Self::List { items, span } => {
                        tasks.push(ExpandTask::List(items.len(), *span));
                        for item in items.iter().rev() {
                            tasks.push(ExpandTask::Visit(item));
                        }
                    }
                    Self::Set { items, span } => {
                        tasks.push(ExpandTask::Set(items.len(), *span));
                        for item in items.iter().rev() {
                            tasks.push(ExpandTask::Visit(item));
                        }
                    }
                    Self::Index { target, indices, span } => {
                        tasks.push(ExpandTask::Index(indices.len(), *span));
                        for index in indices.iter().rev() {
                            tasks.push(ExpandTask::Visit(index));
                        }
                        tasks.push(ExpandTask::Visit(target));
                    }
                },
                ExpandTask::Unary(op, span) => {
                    let child = pop_variants(&mut results);
                    let mut out = Vec::new();
                    for item in child {
                        push_variant(&mut out, Self::Unary { op, expr: Box::new(item), span })?;
                    }
                    results.push(out);
                }
                ExpandTask::Binary(op, span) => {
                    let right = pop_variants(&mut results);
                    let left = pop_variants(&mut results);
                    let mut out = Vec::new();
                    for l in &left {
                        for r in &right {
                            if op == BinaryOp::PlusMinus {
                                push_variant(
                                    &mut out,
                                    Self::Binary { op: BinaryOp::Add, left: Box::new(l.clone()), right: Box::new(r.clone()), span },
                                )?;
                                push_variant(
                                    &mut out,
                                    Self::Binary { op: BinaryOp::Sub, left: Box::new(l.clone()), right: Box::new(r.clone()), span },
                                )?;
                            } else {
                                push_variant(&mut out, Self::Binary { op, left: Box::new(l.clone()), right: Box::new(r.clone()), span })?;
                            }
                        }
                    }
                    results.push(out);
                }
                ExpandTask::Relation(op, span) => {
                    let right = pop_variants(&mut results);
                    let left = pop_variants(&mut results);
                    let mut out = Vec::new();
                    for l in &left {
                        for r in &right {
                            push_variant(&mut out, Self::Relation { op, left: Box::new(l.clone()), right: Box::new(r.clone()), span })?;
                        }
                    }
                    results.push(out);
                }
                ExpandTask::Call(name, count, span) => {
                    let groups = take_groups(&mut results, count);
                    let combos = cartesian(&groups)?;
                    let mut out = Vec::new();
                    for args in combos {
                        push_variant(&mut out, Self::Call { name: name.to_string(), args, span })?;
                    }
                    results.push(out);
                }
                ExpandTask::List(count, span) => {
                    let groups = take_groups(&mut results, count);
                    let combos = cartesian(&groups)?;
                    let mut out = Vec::new();
                    for items in combos {
                        push_variant(&mut out, Self::List { items, span })?;
                    }
                    results.push(out);
                }
                ExpandTask::Set(count, span) => {
                    let groups = take_groups(&mut results, count);
                    let combos = cartesian(&groups)?;
                    let mut out = Vec::new();
                    for items in combos {
                        push_variant(&mut out, Self::Set { items, span })?;
                    }
                    results.push(out);
                }
                ExpandTask::Index(count, span) => {
                    let groups = take_groups(&mut results, count + 1);
                    let mut iter = groups.into_iter();
                    let targets = iter.next().unwrap_or_else(|| vec![Self::symbol(String::new())]);
                    let index_groups: Vec<Vec<Self>> = iter.collect();
                    let index_combos = cartesian(&index_groups)?;
                    let mut out = Vec::new();
                    for target in &targets {
                        for indices in &index_combos {
                            push_variant(&mut out, Self::Index { target: Box::new(target.clone()), indices: indices.clone(), span })?;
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
                Self::Call { name: called, args, .. } => {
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
                Self::List { items, .. } | Self::Set { items, .. } => work.extend(items.iter()),
                Self::Index { target, indices, .. } => {
                    work.push(target);
                    work.extend(indices.iter());
                }
                Self::Number { .. } | Self::Symbol { .. } => {}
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
    Unary(UnaryOp, Span),
    Binary(BinaryOp, Span),
    Relation(RelationOp, Span),
    Call(&'a str, usize, Span),
    List(usize, Span),
    Set(usize, Span),
    Index(usize, Span),
}

fn push_variant(out: &mut Vec<Expr>, expr: Expr) -> Result<(), MathError> {
    if out.len() >= MAX_PLUS_MINUS_BRANCHES {
        return Err(MathError::limit("The expression has too many ± branches"));
    }
    out.push(expr);
    Ok(())
}

fn pop_variants(results: &mut Vec<Vec<Expr>>) -> Vec<Expr> {
    results.pop().unwrap_or_else(|| vec![Expr::symbol(String::new())])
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
    Unary(UnaryOp, Span),
    Binary(BinaryOp, Span),
    Relation(RelationOp, Span),
    Call(&'a str, usize, Span),
    List(usize, Span),
    Set(usize, Span),
    Index(usize, Span),
}

/// Iterative clone so deep left-deep sums do not overflow the stack.
impl Clone for Expr {
    fn clone(&self) -> Self {
        let mut tasks = vec![CloneTask::Visit(self)];
        let mut results: Vec<Expr> = Vec::new();
        while let Some(task) = tasks.pop() {
            match task {
                CloneTask::Visit(expr) => match expr {
                    Expr::Number { text, span } => results.push(Expr::Number { text: text.clone(), span: *span }),
                    Expr::Symbol { name, span } => results.push(Expr::Symbol { name: name.clone(), span: *span }),
                    Expr::Unary { op, expr, span } => {
                        tasks.push(CloneTask::Unary(*op, *span));
                        tasks.push(CloneTask::Visit(expr));
                    }
                    Expr::Binary { op, left, right, span } => {
                        tasks.push(CloneTask::Binary(*op, *span));
                        tasks.push(CloneTask::Visit(right));
                        tasks.push(CloneTask::Visit(left));
                    }
                    Expr::Relation { op, left, right, span } => {
                        tasks.push(CloneTask::Relation(*op, *span));
                        tasks.push(CloneTask::Visit(right));
                        tasks.push(CloneTask::Visit(left));
                    }
                    Expr::Call { name, args, span } => {
                        tasks.push(CloneTask::Call(name, args.len(), *span));
                        for arg in args.iter().rev() {
                            tasks.push(CloneTask::Visit(arg));
                        }
                    }
                    Expr::List { items, span } => {
                        tasks.push(CloneTask::List(items.len(), *span));
                        for item in items.iter().rev() {
                            tasks.push(CloneTask::Visit(item));
                        }
                    }
                    Expr::Set { items, span } => {
                        tasks.push(CloneTask::Set(items.len(), *span));
                        for item in items.iter().rev() {
                            tasks.push(CloneTask::Visit(item));
                        }
                    }
                    Expr::Index { target, indices, span } => {
                        tasks.push(CloneTask::Index(indices.len(), *span));
                        for index in indices.iter().rev() {
                            tasks.push(CloneTask::Visit(index));
                        }
                        tasks.push(CloneTask::Visit(target));
                    }
                },
                CloneTask::Unary(op, span) => {
                    let child = pop_cloned(&mut results);
                    results.push(Expr::Unary { op, expr: Box::new(child), span });
                }
                CloneTask::Binary(op, span) => {
                    let right = pop_cloned(&mut results);
                    let left = pop_cloned(&mut results);
                    results.push(Expr::Binary { op, left: Box::new(left), right: Box::new(right), span });
                }
                CloneTask::Relation(op, span) => {
                    let right = pop_cloned(&mut results);
                    let left = pop_cloned(&mut results);
                    results.push(Expr::Relation { op, left: Box::new(left), right: Box::new(right), span });
                }
                CloneTask::Call(name, count, span) => {
                    let mut args = take_cloned(&mut results, count);
                    args.reverse();
                    results.push(Expr::Call { name: name.to_string(), args, span });
                }
                CloneTask::List(count, span) => {
                    let mut items = take_cloned(&mut results, count);
                    items.reverse();
                    results.push(Expr::List { items, span });
                }
                CloneTask::Set(count, span) => {
                    let mut items = take_cloned(&mut results, count);
                    items.reverse();
                    results.push(Expr::Set { items, span });
                }
                CloneTask::Index(count, span) => {
                    let mut items = take_cloned(&mut results, count + 1);
                    items.reverse();
                    let mut iter = items.into_iter();
                    let target = iter.next().unwrap_or_else(|| Expr::symbol(String::new()));
                    results.push(Expr::Index { target: Box::new(target), indices: iter.collect(), span });
                }
            }
        }
        results.pop().unwrap_or_else(|| Expr::symbol(String::new()))
    }
}

fn pop_cloned(results: &mut Vec<Expr>) -> Expr {
    results.pop().unwrap_or_else(|| Expr::symbol(String::new()))
}

fn take_cloned(results: &mut Vec<Expr>, count: usize) -> Vec<Expr> {
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        items.push(pop_cloned(results));
    }
    items
}

fn take_children(expr: &mut Expr, work: &mut Vec<Expr>) {
    let dummy = || Expr::symbol(String::new());
    match expr {
        Expr::Unary { expr: child, .. } => work.push(std::mem::replace(child.as_mut(), dummy())),
        Expr::Binary { left, right, .. } | Expr::Relation { left, right, .. } => {
            work.push(std::mem::replace(left.as_mut(), dummy()));
            work.push(std::mem::replace(right.as_mut(), dummy()));
        }
        Expr::Call { args, .. } => work.append(args),
        Expr::List { items, .. } | Expr::Set { items, .. } => work.append(items),
        Expr::Index { target, indices, .. } => {
            work.push(std::mem::replace(target.as_mut(), dummy()));
            work.append(indices);
        }
        Expr::Number { .. } | Expr::Symbol { .. } => {}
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
        assert_eq!(copy.free_variables(), vec!["x"]);
        assert_eq!(expr.expand_plus_minus().expect("no expansion").len(), 1);
    }

    #[test]
    fn free_variables_come_from_the_ast() {
        let parse = |source: &str| crate::math::parse::parse_expression(source).expect("parse");
        assert_eq!(parse("3x + 2(x+1)").free_variables(), vec!["x"]);
        assert_eq!(parse("sin(x) + y^2 - %pi").free_variables(), vec!["x", "y"]);
        assert_eq!(parse("sum(i^2, i, 1, n)").free_variables(), vec!["n"]);
        assert_eq!(parse("f(t) + g(u)").free_variables(), vec!["t", "u"]);
        assert_eq!(parse("2*pi*x").free_variables(), vec!["x"]);
    }

    #[test]
    fn cloned_and_expanded_nodes_keep_source_spans() {
        let source = "x = 1 ± 2";
        let expr = crate::math::parse::parse_expression(source).expect("parse");
        let cloned = expr.clone();
        assert_eq!(cloned.span(), expr.span());
        let branches = expr.expand_plus_minus().expect("branches");
        assert_eq!(branches[0].span(), expr.span());
        assert_eq!(branches[1].span(), expr.span());
    }
}
