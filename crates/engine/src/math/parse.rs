//! Parser from mathematical notation to [`Expr`].
//!
//! The parser is deliberately independent of Maxima and of the security
//! policy. Unicode mathematical notation (`π`, radicals, superscripts,
//! degrees, comparison signs and operators), Danish decimal commas and
//! implicit multiplication are lexed/parsed directly. This keeps AST source
//! spans in the user's original bytes instead of a rewritten string.
//! Validation checks names and functions, and code generation writes Maxima.

use super::ast::{BinaryOp, Expr, RelationOp, Span, UnaryOp};
use super::error::MathError;
use super::notation::{is_func, is_unary_function};

/// Bound recursion in the parser so a hostile deeply nested document cannot
/// overflow the engine stack. Long flat sums still work because they are
/// built iteratively.
const MAX_PARSE_DEPTH: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Radical {
    Square,
    Cube,
    Fourth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SuperscriptSign {
    Plus,
    Minus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokenKind {
    Number(String),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Bang,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    PlusMinus,
    Superscript(String),
    Degree,
    Radical(Radical),
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Eof,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Token {
    kind: TokenKind,
    span: Span,
}

#[derive(Debug, Clone, Copy)]
struct ParseMode<'a> {
    /// Raw Maxima syntax: every `name(` is a call (then validation decides).
    raw: bool,
    /// School notation: letter runs such as `ac` split into `a*c` and `pi`
    /// becomes `%pi`, unless a safe/defined function name keeps them whole.
    school: bool,
    /// Checked notation: a lone `e` is Euler's number (`%e`), unless it is
    /// defined or the caller keeps `e` as a variable (a graph axis named `e`).
    euler_e: bool,
    defined: &'a [String],
}

/// Add a line/column and caret marker for `span` to an error message.
pub(crate) fn located_message(source: &str, span: Span, message: impl AsRef<str>) -> String {
    let len = source.len();
    let start = span.start.min(len);
    let end = span.end.min(len).max(start);
    let before = &source[..start];
    let line_no = before.matches('\n').count() + 1;
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let column = source[line_start..start].chars().count() + 1;
    let line_end = source[line_start..].find('\n').map(|i| line_start + i).unwrap_or(len);
    let line = &source[line_start..line_end];
    let caret_len = source[start..end].chars().count().max(1);
    format!("{} (line {}, column {})\n{}\n{}{}", message.as_ref(), line_no, column, line, " ".repeat(column.saturating_sub(1)), "^".repeat(caret_len))
}

pub(crate) fn syntax_at(source: &str, span: Span, message: impl AsRef<str>) -> MathError {
    MathError::syntax(located_message(source, span, message))
}

fn illegal_char(source: &str, span: Span, c: char) -> MathError {
    MathError::not_allowed(located_message(source, span, format!("\"{c}\" is not allowed in a calculation (use Maxima command for raw Maxima)")))
}

fn superscript_char(c: char) -> Option<char> {
    match c {
        '\u{2070}' => Some('0'),
        '\u{00b9}' => Some('1'),
        '\u{00b2}' => Some('2'),
        '\u{00b3}' => Some('3'),
        '\u{2074}' => Some('4'),
        '\u{2075}' => Some('5'),
        '\u{2076}' => Some('6'),
        '\u{2077}' => Some('7'),
        '\u{2078}' => Some('8'),
        '\u{2079}' => Some('9'),
        '\u{207a}' => Some('+'),
        '\u{207b}' => Some('-'),
        _ => None,
    }
}

fn superscript_expr(text: &str) -> Result<Expr, MathError> {
    let (sign, digits) = if let Some(rest) = text.strip_prefix('-') {
        (Some(SuperscriptSign::Minus), rest)
    } else if let Some(rest) = text.strip_prefix('+') {
        (Some(SuperscriptSign::Plus), rest)
    } else {
        (None, text)
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(MathError::syntax("Could not parse the expression: invalid superscript"));
    }
    let number = Expr::number(digits);
    match sign {
        Some(SuperscriptSign::Minus) => Ok(Expr::unary(UnaryOp::Neg, number)),
        Some(SuperscriptSign::Plus) => Ok(Expr::unary(UnaryOp::Pos, number)),
        None => Ok(number),
    }
}

fn radical(kind: Radical, inner: Expr) -> Expr {
    match kind {
        Radical::Square => Expr::call("sqrt", vec![inner]),
        Radical::Cube => Expr::binary(BinaryOp::Pow, inner, Expr::binary(BinaryOp::Div, Expr::number("1"), Expr::number("3"))),
        Radical::Fourth => Expr::binary(BinaryOp::Pow, inner, Expr::binary(BinaryOp::Div, Expr::number("1"), Expr::number("4"))),
    }
}

#[derive(Clone, Copy)]
enum Delim {
    /// Parentheses allow a decimal comma when the call is a known unary
    /// function or the parentheses only group/multiply.
    Paren(bool),
    /// Lists/sets use commas as separators, never decimal commas.
    Bracket,
}

fn lex(source: &str, mode: ParseMode<'_>) -> Result<Vec<Token>, MathError> {
    let chars: Vec<char> = source.chars().collect();
    let mut offsets = Vec::with_capacity(chars.len() + 1);
    let mut byte = 0usize;
    for &c in &chars {
        offsets.push(byte);
        byte += c.len_utf8();
    }
    offsets.push(byte);
    let span = |start: usize, end: usize| Span::new(offsets[start.min(chars.len())], offsets[end.min(chars.len())]);
    let mut out: Vec<Token> = Vec::new();
    let mut i = 0;
    let mut stack: Vec<Delim> = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            return Err(MathError::not_allowed(located_message(
                source,
                span(i, i + 2),
                "Comments are not allowed in a calculation (use Maxima command for raw Maxima)",
            )));
        }
        if let Some(first) = superscript_char(c) {
            let start = i;
            let mut digits = String::new();
            digits.push(first);
            i += 1;
            while i < chars.len() {
                if let Some(digit) = superscript_char(chars[i]) {
                    digits.push(digit);
                    i += 1;
                } else {
                    break;
                }
            }
            out.push(Token { kind: TokenKind::Superscript(digits), span: span(start, i) });
            continue;
        }
        let unicode = match c {
            '\u{2212}' => Some(TokenKind::Minus),
            '\u{00d7}' | '\u{00b7}' | '\u{22c5}' => Some(TokenKind::Star),
            '\u{00f7}' => Some(TokenKind::Slash),
            '\u{2264}' => Some(TokenKind::Le),
            '\u{2265}' => Some(TokenKind::Ge),
            '\u{2260}' => Some(TokenKind::Ne),
            '\u{221a}' => Some(TokenKind::Radical(Radical::Square)),
            '\u{221b}' => Some(TokenKind::Radical(Radical::Cube)),
            '\u{221c}' => Some(TokenKind::Radical(Radical::Fourth)),
            '\u{00b0}' => Some(TokenKind::Degree),
            '\u{221e}' => Some(TokenKind::Ident("inf".to_string())),
            '\u{03c0}' => Some(TokenKind::Ident("%pi".to_string())),
            _ => None,
        };
        if let Some(kind) = unicode {
            out.push(Token { kind, span: span(i, i + 1) });
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit())) {
            let start = i;
            let decimal_comma = match stack.last() {
                None => true,
                Some(Delim::Paren(decimal_ok)) => *decimal_ok,
                Some(Delim::Bracket) => false,
            };
            let mut text = String::new();
            let mut seen_dot = false;
            while i < chars.len() {
                let ch = chars[i];
                if ch.is_ascii_digit() {
                    text.push(ch);
                    i += 1;
                } else if !seen_dot && (ch == '.' || (ch == ',' && decimal_comma && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()))) {
                    seen_dot = true;
                    text.push('.');
                    i += 1;
                } else {
                    break;
                }
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                let mut j = i + 1;
                if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
                    j += 1;
                }
                if j < chars.len() && chars[j].is_ascii_digit() {
                    text.extend(chars[i..j].iter());
                    while j < chars.len() && chars[j].is_ascii_digit() {
                        text.push(chars[j]);
                        j += 1;
                    }
                    i = j;
                }
            }
            out.push(Token { kind: TokenKind::Number(text), span: span(start, i) });
            continue;
        }
        if c.is_alphabetic() || c == '_' || (c == '%' && chars.get(i + 1).is_some_and(|n| n.is_alphabetic() || *n == '_')) {
            let start = i;
            let mut name = String::new();
            if c == '%' {
                name.push('%');
                i += 1;
            }
            let first = chars[i];
            if !(first.is_alphabetic() || first == '_') {
                return Err(illegal_char(source, span(start, i + 1), c));
            }
            name.push(first);
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') && superscript_char(chars[i]).is_none() && chars[i] != '\u{03c0}'
            {
                name.push(chars[i]);
                i += 1;
            }
            let name_span = span(start, i);
            let protected = is_func(&name) || mode.defined.iter().any(|d| d == &name);
            if !mode.raw && mode.euler_e && name == "e" && !protected {
                // A lone `e` is Euler's number in school math.
                out.push(Token { kind: TokenKind::Ident("%e".to_string()), span: name_span });
            } else if mode.school {
                if name == "pi" {
                    out.push(Token { kind: TokenKind::Ident("%pi".to_string()), span: name_span });
                } else if protected || !name.chars().all(|ch| ch.is_ascii_alphabetic()) || name.chars().count() <= 1 {
                    out.push(Token { kind: TokenKind::Ident(name), span: name_span });
                } else {
                    for (offset, ch) in chars[start..i].iter().enumerate() {
                        let at = start + offset;
                        let token = if *ch == 'e' { "%e".to_string() } else { ch.to_string() };
                        out.push(Token { kind: TokenKind::Ident(token), span: span(at, at + 1) });
                    }
                }
            } else {
                out.push(Token { kind: TokenKind::Ident(name), span: name_span });
            }
            continue;
        }
        let start = i;
        let kind = match c {
            '+' => TokenKind::Plus,
            '-' => TokenKind::Minus,
            '*' => TokenKind::Star,
            '/' => TokenKind::Slash,
            '^' => TokenKind::Caret,
            '!' if chars.get(i + 1) == Some(&'=') => {
                i += 1;
                TokenKind::Ne
            }
            '!' => TokenKind::Bang,
            '=' => TokenKind::Eq,
            '#' => TokenKind::Ne,
            '<' if chars.get(i + 1) == Some(&'=') => {
                i += 1;
                TokenKind::Le
            }
            '<' => TokenKind::Lt,
            '>' if chars.get(i + 1) == Some(&'=') => {
                i += 1;
                TokenKind::Ge
            }
            '>' => TokenKind::Gt,
            '\u{00b1}' => TokenKind::PlusMinus,
            '(' => {
                // Raw Maxima calls keep commas as argument separators
                // (`log(8,2)` has two arguments). Checked notation treats a
                // numeric comma in a known unary call as Danish decimal.
                let in_raw_call = mode.raw && matches!(out.last(), Some(Token { kind: TokenKind::Ident(_), .. }));
                let decimal_ok = if in_raw_call {
                    false
                } else {
                    match out.last() {
                        Some(Token { kind: TokenKind::Ident(name), .. }) => is_unary_function(name),
                        _ => true,
                    }
                };
                stack.push(Delim::Paren(decimal_ok));
                TokenKind::LParen
            }
            ')' => {
                if matches!(stack.last(), Some(Delim::Paren(_))) {
                    stack.pop();
                }
                TokenKind::RParen
            }
            '[' => {
                stack.push(Delim::Bracket);
                TokenKind::LBracket
            }
            ']' => {
                if matches!(stack.last(), Some(Delim::Bracket)) {
                    stack.pop();
                }
                TokenKind::RBracket
            }
            '{' => {
                stack.push(Delim::Bracket);
                TokenKind::LBrace
            }
            '}' => {
                if matches!(stack.last(), Some(Delim::Bracket)) {
                    stack.pop();
                }
                TokenKind::RBrace
            }
            ',' => TokenKind::Comma,
            other => return Err(illegal_char(source, span(start, start + 1), other)),
        };
        out.push(Token { kind, span: span(start, i + 1) });
        i += 1;
    }
    out.push(Token { kind: TokenKind::Eof, span: Span::new(source.len(), source.len()) });
    Ok(out)
}

struct Parser<'a> {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
    source: &'a str,
    mode: ParseMode<'a>,
    eof: Token,
}

impl<'a> Parser<'a> {
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, MathError>) -> Result<T, MathError> {
        if self.depth >= MAX_PARSE_DEPTH {
            return Err(MathError::limit("The expression is nested too deeply"));
        }
        self.depth += 1;
        let result = f(self);
        self.depth -= 1;
        result
    }

    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or(&self.eof)
    }

    fn peek_kind(&self) -> TokenKind {
        self.peek().kind.clone()
    }

    fn current_span(&self) -> Span {
        self.peek().span
    }

    fn advance(&mut self) -> Token {
        let token = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        token
    }

    fn syntax_here(&self, message: impl AsRef<str>) -> MathError {
        syntax_at(self.source, self.current_span(), message)
    }

    fn take(&mut self, expected: TokenKind, what: &str) -> Result<Token, MathError> {
        if self.peek_kind() == expected {
            Ok(self.advance())
        } else {
            Err(self.syntax_here(format!("Could not parse the expression: expected {what}")))
        }
    }

    fn ident_is_call(&self, name: &str) -> bool {
        if self.mode.raw || is_func(name) || self.mode.defined.iter().any(|d| d == name) {
            return true;
        }
        // Match the old school normalization: a lone letter (`x(x+1)`) or a
        // digit-ending name (`x2(y)`) before `(` is implicit multiplication;
        // any other unknown multi-letter name stays a call and validation
        // rejects it (`foo(x)`).
        !(name.chars().count() == 1 || name.ends_with(|c: char| c.is_ascii_digit()))
    }

    fn parse_all(&mut self) -> Result<Expr, MathError> {
        if matches!(self.peek_kind(), TokenKind::Eof) {
            return Err(MathError::input("The expression is empty"));
        }
        let expr = self.parse_relation()?;
        if !matches!(self.peek_kind(), TokenKind::Eof) {
            return Err(self.syntax_here("Could not parse the expression: unexpected trailing input"));
        }
        Ok(expr)
    }

    fn parse_relation(&mut self) -> Result<Expr, MathError> {
        let left = self.parse_pm()?;
        let op = match self.peek_kind() {
            TokenKind::Eq => Some(RelationOp::Eq),
            TokenKind::Ne => Some(RelationOp::Ne),
            TokenKind::Lt => Some(RelationOp::Lt),
            TokenKind::Le => Some(RelationOp::Le),
            TokenKind::Gt => Some(RelationOp::Gt),
            TokenKind::Ge => Some(RelationOp::Ge),
            _ => None,
        };
        if let Some(op) = op {
            self.advance();
            let right = self.parse_pm()?;
            let span = left.span().join(right.span());
            return Ok(Expr::relation(op, left, right).with_span(span));
        }
        Ok(left)
    }

    fn parse_pm(&mut self) -> Result<Expr, MathError> {
        let mut left = self.parse_add()?;
        while matches!(self.peek_kind(), TokenKind::PlusMinus) {
            self.advance();
            let right = self.parse_add()?;
            let span = left.span().join(right.span());
            left = Expr::binary(BinaryOp::PlusMinus, left, right).with_span(span);
        }
        Ok(left)
    }

    fn parse_add(&mut self) -> Result<Expr, MathError> {
        let mut left = self.parse_mul()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.advance();
            let right = self.parse_mul()?;
            let span = left.span().join(right.span());
            left = Expr::binary(op, left, right).with_span(span);
        }
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<Expr, MathError> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Star => {
                    self.advance();
                    BinaryOp::Mul
                }
                TokenKind::Slash => {
                    self.advance();
                    BinaryOp::Div
                }
                TokenKind::Ident(_) | TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace | TokenKind::Radical(_) => BinaryOp::Mul,
                _ => break,
            };
            let right = self.parse_unary()?;
            let span = left.span().join(right.span());
            left = Expr::binary(op, left, right).with_span(span);
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, MathError> {
        match self.peek_kind() {
            TokenKind::Minus => {
                let op = self.advance();
                let expr = self.nested(Self::parse_unary)?;
                let span = op.span.join(expr.span());
                Ok(Expr::unary(UnaryOp::Neg, expr).with_span(span))
            }
            TokenKind::Plus => {
                let op = self.advance();
                let expr = self.nested(Self::parse_unary)?;
                let span = op.span.join(expr.span());
                Ok(Expr::unary(UnaryOp::Pos, expr).with_span(span))
            }
            _ => self.parse_power(),
        }
    }

    fn parse_power(&mut self) -> Result<Expr, MathError> {
        let base = self.parse_postfix()?;
        match self.peek_kind() {
            TokenKind::Caret => {
                self.advance();
                let exponent = self.nested(Self::parse_unary)?;
                let span = base.span().join(exponent.span());
                Ok(Expr::binary(BinaryOp::Pow, base, exponent).with_span(span))
            }
            TokenKind::Superscript(_) => {
                let exponent = self.parse_superscript_tail()?;
                self.parse_power_chain(base, exponent)
            }
            _ => Ok(base),
        }
    }

    /// Superscript digits act like `^digits`, so `2²^3` and `2^3²` are both
    /// right-associative and agree with the ASCII caret form.
    fn parse_power_chain(&mut self, base: Expr, mut exponent: Expr) -> Result<Expr, MathError> {
        loop {
            match self.peek_kind() {
                TokenKind::Caret => {
                    self.advance();
                    let right = self.nested(Self::parse_unary)?;
                    let span = exponent.span().join(right.span());
                    exponent = Expr::binary(BinaryOp::Pow, exponent, right).with_span(span);
                    break;
                }
                TokenKind::Superscript(_) => {
                    let right = self.parse_superscript_tail()?;
                    let span = exponent.span().join(right.span());
                    exponent = Expr::binary(BinaryOp::Pow, exponent, right).with_span(span);
                }
                _ => break,
            }
        }
        let span = base.span().join(exponent.span());
        Ok(Expr::binary(BinaryOp::Pow, base, exponent).with_span(span))
    }

    fn parse_superscript_tail(&mut self) -> Result<Expr, MathError> {
        let token = self.advance();
        let text = match token.kind {
            TokenKind::Superscript(text) => text,
            _ => return Err(MathError::internal("Could not parse the expression: expected a superscript")),
        };
        let exponent = superscript_expr(&text)?.with_span(token.span);
        self.parse_postfix_tail(exponent)
    }

    fn parse_postfix(&mut self) -> Result<Expr, MathError> {
        let expr = self.parse_primary()?;
        self.parse_postfix_tail(expr)
    }

    fn parse_postfix_tail(&mut self, mut expr: Expr) -> Result<Expr, MathError> {
        loop {
            match self.peek_kind() {
                TokenKind::Bang => {
                    let token = self.advance();
                    let span = expr.span().join(token.span);
                    expr = Expr::unary(UnaryOp::Factorial, expr).with_span(span);
                }
                TokenKind::LBracket => {
                    let open = self.advance();
                    let (indices, close_span) = self.nested(|p| p.parse_items(TokenKind::RBracket, "a closing ]"))?;
                    let span = expr.span().join(close_span);
                    // Keep the opening bracket in the span when the target
                    // itself has no span (synthesized node).
                    let span = if span.start == expr.span().start { open.span.join(span) } else { span };
                    expr = Expr::Index { target: Box::new(expr), indices, span };
                }
                TokenKind::Degree => {
                    let token = self.advance();
                    let span = expr.span().join(token.span);
                    let scaled = Expr::binary(BinaryOp::Mul, expr, Expr::symbol("%pi")).with_span(span);
                    expr = Expr::binary(BinaryOp::Div, scaled, Expr::number("180")).with_span(span);
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    fn parse_items(&mut self, closing: TokenKind, what: &str) -> Result<(Vec<Expr>, Span), MathError> {
        let mut items = Vec::new();
        if self.peek_kind() == closing {
            let close = self.advance();
            return Ok((items, close.span));
        }
        loop {
            items.push(self.parse_relation()?);
            if matches!(self.peek_kind(), TokenKind::Comma) {
                self.advance();
                continue;
            }
            let close = self.take(closing.clone(), what)?;
            return Ok((items, close.span));
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, MathError> {
        let token = self.advance();
        match token.kind {
            TokenKind::Number(text) => Ok(Expr::Number { text, span: token.span }),
            TokenKind::Ident(name) => {
                if name != "%pi" && matches!(self.peek_kind(), TokenKind::LParen) && self.ident_is_call(&name) {
                    let _open = self.advance();
                    let (args, close_span) = self.nested(|p| p.parse_items(TokenKind::RParen, "a closing )"))?;
                    Ok(Expr::Call { name, args, span: token.span.join(close_span) })
                } else {
                    Ok(Expr::Symbol { name, span: token.span })
                }
            }
            TokenKind::Radical(kind) => {
                let inner = self.nested(Self::parse_primary)?;
                let span = token.span.join(inner.span());
                Ok(radical(kind, inner).with_span(span))
            }
            TokenKind::LParen => {
                let (expr, close_span) = self.nested(|p| {
                    let expr = p.parse_relation()?;
                    let close = p.take(TokenKind::RParen, "a closing )")?;
                    Ok((expr, close.span))
                })?;
                Ok(expr.with_span(token.span.join(close_span)))
            }
            TokenKind::LBracket => {
                let (items, close_span) = self.nested(|p| p.parse_items(TokenKind::RBracket, "a closing ]"))?;
                Ok(Expr::List { items, span: token.span.join(close_span) })
            }
            TokenKind::LBrace => {
                let (items, close_span) = self.nested(|p| p.parse_items(TokenKind::RBrace, "a closing }"))?;
                Ok(Expr::Set { items, span: token.span.join(close_span) })
            }
            _ => Err(syntax_at(self.source, token.span, "Could not parse the expression: expected a number, name or opening bracket")),
        }
    }
}

/// Parse a mathematical expression in raw Maxima syntax into an AST.
pub(crate) fn parse_expression(source: &str) -> Result<Expr, MathError> {
    parse_with_mode(source, ParseMode { raw: true, school: false, euler_e: false, defined: &[] })
}

/// Parse checked notation directly from the user's input, preserving source
/// spans. `school` enables WordMat-style letter splitting (`ac` → `a*c`).
/// A lone `e` is Euler's number.
pub(crate) fn parse_notation(source: &str, defined: &[String], school: bool) -> Result<Expr, MathError> {
    parse_with_mode(source, ParseMode { raw: false, school, euler_e: true, defined })
}

/// Like [`parse_notation`], but a lone `e` stays a variable (a graph axis
/// named `e`).
pub(crate) fn parse_notation_keep_e(source: &str, defined: &[String], school: bool) -> Result<Expr, MathError> {
    parse_with_mode(source, ParseMode { raw: false, school, euler_e: false, defined })
}

fn parse_with_mode(source: &str, mode: ParseMode<'_>) -> Result<Expr, MathError> {
    let tokens = lex(source, mode)?;
    let eof = Token { kind: TokenKind::Eof, span: Span::new(source.len(), source.len()) };
    let mut parser = Parser { tokens, pos: 0, depth: 0, source, mode, eof };
    parser.parse_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str) -> Expr {
        parse_expression(source).expect("expression should parse")
    }

    #[test]
    fn parses_precedence_and_implicit_multiplication() {
        assert_eq!(parse("2+3*4"), Expr::binary(BinaryOp::Add, Expr::number("2"), Expr::binary(BinaryOp::Mul, Expr::number("3"), Expr::number("4"))));
        assert_eq!(parse("-2^2"), Expr::unary(UnaryOp::Neg, Expr::binary(BinaryOp::Pow, Expr::number("2"), Expr::number("2"))));
        assert_eq!(
            parse("2(x+1)"),
            Expr::binary(BinaryOp::Mul, Expr::number("2"), Expr::binary(BinaryOp::Add, Expr::symbol("x"), Expr::number("1")))
        );
        assert_eq!(parse("3x"), Expr::binary(BinaryOp::Mul, Expr::number("3"), Expr::symbol("x")));
    }

    #[test]
    fn parses_calls_lists_sets_and_indices() {
        assert_eq!(parse("sin(x)"), Expr::call("sin", vec![Expr::symbol("x")]));
        assert_eq!(
            parse("matrix([1,2],[3,4])"),
            Expr::call(
                "matrix",
                vec![Expr::list(vec![Expr::number("1"), Expr::number("2")]), Expr::list(vec![Expr::number("3"), Expr::number("4")])]
            )
        );
        assert_eq!(
            parse("m[1,2]"),
            Expr::Index { target: Box::new(Expr::symbol("m")), indices: vec![Expr::number("1"), Expr::number("2")], span: Span::default() }
        );
        assert_eq!(parse("{1,2}"), Expr::set(vec![Expr::number("1"), Expr::number("2")]));
    }

    #[test]
    fn parses_relations_and_decimal_comma() {
        assert_eq!(
            parse("x^2=4"),
            Expr::relation(RelationOp::Eq, Expr::binary(BinaryOp::Pow, Expr::symbol("x"), Expr::number("2")), Expr::number("4"))
        );
        assert_eq!(parse("2,5*x"), Expr::binary(BinaryOp::Mul, Expr::number("2.5"), Expr::symbol("x")));
        assert_eq!(parse("f(2,5)"), Expr::call("f", vec![Expr::number("2"), Expr::number("5")]));
        assert_eq!(parse("x<2"), Expr::relation(RelationOp::Lt, Expr::symbol("x"), Expr::number("2")));
    }

    #[test]
    fn rejects_deep_nesting_instead_of_overflowing() {
        let deep = format!("{}x{}", "(".repeat(MAX_PARSE_DEPTH + 2), ")".repeat(MAX_PARSE_DEPTH + 2));
        assert!(parse_expression(&deep).is_err());
        let powers = format!("x{}", "^x".repeat(MAX_PARSE_DEPTH + 2));
        assert!(parse_expression(&powers).is_err());
        let calls = format!("{}x{}", "f(".repeat(MAX_PARSE_DEPTH + 2), ")".repeat(MAX_PARSE_DEPTH + 2));
        assert!(parse_expression(&calls).is_err());
        let radicals = format!("{}9", "√".repeat(MAX_PARSE_DEPTH + 2));
        assert!(parse_expression(&radicals).is_err());
    }

    #[test]
    fn parses_unicode_math_directly() {
        let maxima = |source: &str| crate::math::codegen::to_maxima(&parse(source));
        assert_eq!(maxima("−x"), "-x");
        assert_eq!(maxima("a×b÷c"), "a*b/c");
        assert_eq!(maxima("πx"), "%pi*x");
        assert_eq!(maxima("xπ"), "x*%pi");
        assert_eq!(maxima("x2π"), "x2*%pi");
        assert_eq!(maxima("π²"), "%pi^2");
        assert_eq!(maxima("x⁻¹"), "x^(-1)");
        assert_eq!(maxima("x⁺²"), "x^(+2)");
        assert_eq!(maxima("√xy"), "sqrt(xy)");
        assert_eq!(maxima("√x*y"), "sqrt(x)*y");
        assert_eq!(parse("2²^3"), parse("2^2^3"));
        assert_eq!(parse("2^3²"), parse("2^3^2"));
        assert_eq!(parse("x⁻¹"), Expr::binary(BinaryOp::Pow, Expr::symbol("x"), Expr::unary(UnaryOp::Neg, Expr::number("1"))));
        assert_eq!(maxima("a≤b"), "a <= b");
        assert_eq!(maxima("a≥b"), "a >= b");
        assert_eq!(maxima("a≠b"), "a # b");
        assert_eq!(maxima("√9"), "sqrt(9)");
        assert_eq!(maxima("√(x+1)"), "sqrt(x + 1)");
        assert_eq!(maxima("√2.5"), "sqrt(2.5)");
        assert_eq!(maxima("∛8"), "8^(1/3)");
        assert_eq!(maxima("∛2.5"), "2.5^(1/3)");
        assert_eq!(maxima("∜(x+1)"), "(x + 1)^(1/4)");
        assert_eq!(maxima("2√9"), "2*sqrt(9)");
        assert_eq!(maxima("x²"), "x^2");
        assert_eq!(maxima("x²³"), "x^23");
        assert_eq!(maxima("(x+1)²"), "(x + 1)^2");
        assert_eq!(maxima("90°"), "90*%pi/180");
        assert_eq!(maxima("90 °"), "90*%pi/180");
        assert_eq!(maxima("∞"), "inf");
        assert_eq!(maxima("2+2"), "2 + 2");
        assert_eq!(parse("x²³"), Expr::binary(BinaryOp::Pow, Expr::symbol("x"), Expr::number("23")));
        assert_eq!(
            parse("90°"),
            Expr::binary(BinaryOp::Div, Expr::binary(BinaryOp::Mul, Expr::number("90"), Expr::symbol("%pi")), Expr::number("180"))
        );
    }

    #[test]
    fn rejects_forbidden_characters_and_comments() {
        for bad in ["x; 1", "x : 1", "x$", "\"id\"", "x\\y", "x /* note */ + 1"] {
            assert!(parse_expression(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn tracks_source_spans_for_each_node() {
        let source = "3x + 2(x+1)";
        let expr = parse(source);
        assert_eq!(expr.span(), Span::new(0, source.len()));
        let Expr::Binary { op: BinaryOp::Add, left, right, span } = &expr else { panic!("expected sum") };
        assert_eq!(*span, Span::new(0, source.len()));
        assert_eq!(left.span(), Span::new(0, 2));
        assert_eq!(right.span(), Span::new(5, 11));
        assert_eq!(&source[left.span().start..left.span().end], "3x");
        assert_eq!(&source[right.span().start..right.span().end], "2(x+1)");
    }

    #[test]
    fn parses_danish_decimal_commas_in_unary_calls_and_groups() {
        let maxima = |source: &str| crate::math::codegen::to_maxima(&parse_notation(source, &[], false).expect(source));
        assert_eq!(maxima("sin(1,5)"), "sin(1.5)");
        assert_eq!(maxima("sqrt(2,5) + cos(0,5)"), "sqrt(2.5) + cos(0.5)");
        assert_eq!(maxima("(1,5)*x"), "1.5*x");
        assert_eq!(maxima("expand((x+y)^5,2,3)"), "expand((x + y)^5,2,3)");
        assert_eq!(maxima("charpoly(M,2,5)"), "charpoly(M,2,5)");
        // Raw Maxima calls keep commas as argument separators.
        assert_eq!(parse("f(2,5)"), Expr::call("f", vec![Expr::number("2"), Expr::number("5")]));
        assert_eq!(parse("log(8,2)"), Expr::call("log", vec![Expr::number("8"), Expr::number("2")]));
        // Lists and sets always use commas as separators.
        assert_eq!(parse_notation("[1,5]", &[], false).expect("list"), Expr::list(vec![Expr::number("1"), Expr::number("5")]));
        assert_eq!(
            parse_notation("f(2,5)", &["f".to_string()], false).expect("user call"),
            Expr::call("f", vec![Expr::number("2"), Expr::number("5")])
        );
    }

    #[test]
    fn syntax_errors_show_line_column_and_caret() {
        let err = parse_expression("2 + * 3").unwrap_err();
        let message = err.to_string();
        assert!(message.contains("line 1, column 5"), "{message}");
        assert!(message.contains("2 + * 3"), "{message}");
        assert!(message.contains('^'), "{message}");
        let err = parse_expression("2 +\n* 3").unwrap_err();
        let message = err.to_string();
        assert!(message.contains("line 2, column 1"), "{message}");
        assert_eq!(err.kind(), crate::MathErrorKind::Syntax);
    }

    use proptest::prelude::*;

    proptest! {
        #[test]
        fn generated_school_expressions_preserve_spans_and_round_trip(a in 0u16..50, b in 0u16..50, c in 0u16..50) {
            let source = format!("{a},5x + {b}(x+1) + sin({c},5)");
            let expr = parse_notation(&source, &[], true).expect("parse generated expression");
            assert_eq!(expr.span(), Span::new(0, source.len()));
            assert_eq!(expr.free_variables(), vec!["x".to_string()]);
            let rendered = crate::math::codegen::to_maxima(&expr);
            let reparsed = parse_expression(&rendered).expect("round trip through Maxima syntax");
            assert_eq!(reparsed, expr);
            assert_eq!(reparsed.span(), Span::new(0, rendered.len()));
        }
    }
}
