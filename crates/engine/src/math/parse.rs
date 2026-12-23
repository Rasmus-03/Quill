//! Parser from mathematical notation to [`Expr`].
//!
//! The parser is deliberately independent of Maxima and of the security
//! policy. Unicode mathematical notation (`π`, radicals, superscripts,
//! degrees, comparison signs and operators) is lexed directly into tokens
//! and built into AST nodes. Danish school notation is handled before the
//! parser where it changes token boundaries. Validation checks names and
//! functions, and code generation writes Maxima. Syntax errors use the same
//! user-facing wording for forbidden characters as the rest of the math
//! commands.

use super::ast::{BinaryOp, Expr, RelationOp, UnaryOp};
use super::error::MathError;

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
enum Token {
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

fn illegal_char(c: char) -> MathError {
    MathError::not_allowed(format!("\"{c}\" is not allowed in a calculation (use Maxima command for raw Maxima)"))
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
    let number = Expr::Number(digits.to_string());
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

fn lex(source: &str) -> Result<Vec<Token>, MathError> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut depth = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            return Err(MathError::not_allowed("Comments are not allowed in a calculation (use Maxima command for raw Maxima)"));
        }
        if let Some(first) = superscript_char(c) {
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
            out.push(Token::Superscript(digits));
            continue;
        }
        let unicode = match c {
            '\u{2212}' => Some(Token::Minus),
            '\u{00d7}' | '\u{00b7}' | '\u{22c5}' => Some(Token::Star),
            '\u{00f7}' => Some(Token::Slash),
            '\u{2264}' => Some(Token::Le),
            '\u{2265}' => Some(Token::Ge),
            '\u{2260}' => Some(Token::Ne),
            '\u{221a}' => Some(Token::Radical(Radical::Square)),
            '\u{221b}' => Some(Token::Radical(Radical::Cube)),
            '\u{221c}' => Some(Token::Radical(Radical::Fourth)),
            '\u{00b0}' => Some(Token::Degree),
            '\u{221e}' => Some(Token::Ident("inf".to_string())),
            '\u{03c0}' => Some(Token::Ident("%pi".to_string())),
            _ => None,
        };
        if let Some(token) = unicode {
            out.push(token);
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit())) {
            let mut text = String::new();
            let mut seen_dot = false;
            while i < chars.len() {
                let ch = chars[i];
                if ch.is_ascii_digit() {
                    text.push(ch);
                    i += 1;
                } else if !seen_dot && (ch == '.' || (ch == ',' && depth == 0 && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()))) {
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
            out.push(Token::Number(text));
            continue;
        }
        if c.is_alphabetic() || c == '_' || (c == '%' && chars.get(i + 1).is_some_and(|n| n.is_alphabetic() || *n == '_')) {
            let mut name = String::new();
            if c == '%' {
                name.push('%');
                i += 1;
            }
            let first = chars[i];
            if !(first.is_alphabetic() || first == '_') {
                return Err(illegal_char(c));
            }
            name.push(first);
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') && superscript_char(chars[i]).is_none() && chars[i] != '\u{03c0}'
            {
                name.push(chars[i]);
                i += 1;
            }
            out.push(Token::Ident(name));
            continue;
        }
        let token = match c {
            '+' => Token::Plus,
            '-' => Token::Minus,
            '*' => Token::Star,
            '/' => Token::Slash,
            '^' => Token::Caret,
            '!' if chars.get(i + 1) == Some(&'=') => {
                i += 1;
                Token::Ne
            }
            '!' => Token::Bang,
            '=' => Token::Eq,
            '#' => Token::Ne,
            '<' if chars.get(i + 1) == Some(&'=') => {
                i += 1;
                Token::Le
            }
            '<' => Token::Lt,
            '>' if chars.get(i + 1) == Some(&'=') => {
                i += 1;
                Token::Ge
            }
            '>' => Token::Gt,
            '\u{00b1}' => Token::PlusMinus,
            '(' => {
                depth += 1;
                Token::LParen
            }
            ')' => {
                depth = depth.saturating_sub(1);
                Token::RParen
            }
            '[' => {
                depth += 1;
                Token::LBracket
            }
            ']' => {
                depth = depth.saturating_sub(1);
                Token::RBracket
            }
            '{' => {
                depth += 1;
                Token::LBrace
            }
            '}' => {
                depth = depth.saturating_sub(1);
                Token::RBrace
            }
            ',' => Token::Comma,
            other => return Err(illegal_char(other)),
        };
        out.push(token);
        i += 1;
    }
    out.push(Token::Eof);
    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
}

impl Parser {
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
        self.tokens.get(self.pos).unwrap_or(&Token::Eof)
    }

    fn advance(&mut self) -> Token {
        let token = self.peek().clone();
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
        token
    }

    fn take(&mut self, expected: &Token, what: &str) -> Result<(), MathError> {
        if self.peek() == expected {
            self.advance();
            Ok(())
        } else {
            Err(MathError::syntax(format!("Could not parse the expression: expected {what}")))
        }
    }

    fn parse_all(&mut self) -> Result<Expr, MathError> {
        if matches!(self.peek(), Token::Eof) {
            return Err(MathError::input("The expression is empty"));
        }
        let expr = self.parse_relation()?;
        if !matches!(self.peek(), Token::Eof) {
            return Err(MathError::syntax("Could not parse the expression: unexpected trailing input"));
        }
        Ok(expr)
    }

    fn parse_relation(&mut self) -> Result<Expr, MathError> {
        let left = self.parse_pm()?;
        let op = match self.peek() {
            Token::Eq => Some(RelationOp::Eq),
            Token::Ne => Some(RelationOp::Ne),
            Token::Lt => Some(RelationOp::Lt),
            Token::Le => Some(RelationOp::Le),
            Token::Gt => Some(RelationOp::Gt),
            Token::Ge => Some(RelationOp::Ge),
            _ => None,
        };
        if let Some(op) = op {
            self.advance();
            let right = self.parse_pm()?;
            return Ok(Expr::relation(op, left, right));
        }
        Ok(left)
    }

    fn parse_pm(&mut self) -> Result<Expr, MathError> {
        let mut left = self.parse_add()?;
        while matches!(self.peek(), Token::PlusMinus) {
            self.advance();
            let right = self.parse_add()?;
            left = Expr::binary(BinaryOp::PlusMinus, left, right);
        }
        Ok(left)
    }

    fn parse_add(&mut self) -> Result<Expr, MathError> {
        let mut left = self.parse_mul()?;
        loop {
            let op = match self.peek() {
                Token::Plus => BinaryOp::Add,
                Token::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.advance();
            let right = self.parse_mul()?;
            left = Expr::binary(op, left, right);
        }
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<Expr, MathError> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                Token::Star => {
                    self.advance();
                    BinaryOp::Mul
                }
                Token::Slash => {
                    self.advance();
                    BinaryOp::Div
                }
                Token::Ident(_) | Token::LParen | Token::LBracket | Token::LBrace | Token::Radical(_) => BinaryOp::Mul,
                _ => break,
            };
            let right = self.parse_unary()?;
            left = Expr::binary(op, left, right);
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, MathError> {
        match self.peek() {
            Token::Minus => {
                self.advance();
                let expr = self.nested(Self::parse_unary)?;
                Ok(Expr::unary(UnaryOp::Neg, expr))
            }
            Token::Plus => {
                self.advance();
                let expr = self.nested(Self::parse_unary)?;
                Ok(Expr::unary(UnaryOp::Pos, expr))
            }
            _ => self.parse_power(),
        }
    }

    fn parse_power(&mut self) -> Result<Expr, MathError> {
        let base = self.parse_postfix()?;
        match self.peek() {
            Token::Caret => {
                self.advance();
                let exponent = self.nested(Self::parse_unary)?;
                Ok(Expr::binary(BinaryOp::Pow, base, exponent))
            }
            Token::Superscript(_) => {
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
            match self.peek() {
                Token::Caret => {
                    self.advance();
                    let right = self.nested(Self::parse_unary)?;
                    exponent = Expr::binary(BinaryOp::Pow, exponent, right);
                    break;
                }
                Token::Superscript(_) => {
                    let right = self.parse_superscript_tail()?;
                    exponent = Expr::binary(BinaryOp::Pow, exponent, right);
                }
                _ => break,
            }
        }
        Ok(Expr::binary(BinaryOp::Pow, base, exponent))
    }

    fn parse_superscript_tail(&mut self) -> Result<Expr, MathError> {
        let text = match self.advance() {
            Token::Superscript(text) => text,
            _ => return Err(MathError::internal("Could not parse the expression: expected a superscript")),
        };
        let exponent = superscript_expr(&text)?;
        self.parse_postfix_tail(exponent)
    }

    fn parse_postfix(&mut self) -> Result<Expr, MathError> {
        let expr = self.parse_primary()?;
        self.parse_postfix_tail(expr)
    }

    fn parse_postfix_tail(&mut self, mut expr: Expr) -> Result<Expr, MathError> {
        loop {
            match self.peek() {
                Token::Bang => {
                    self.advance();
                    expr = Expr::unary(UnaryOp::Factorial, expr);
                }
                Token::LBracket => {
                    self.advance();
                    let indices = self.nested(|p| p.parse_items(Token::RBracket, "a closing ]"))?;
                    expr = Expr::Index { target: Box::new(expr), indices };
                }
                Token::Degree => {
                    self.advance();
                    let scaled = Expr::binary(BinaryOp::Mul, expr, Expr::symbol("%pi"));
                    expr = Expr::binary(BinaryOp::Div, scaled, Expr::number("180"));
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    fn parse_items(&mut self, closing: Token, what: &str) -> Result<Vec<Expr>, MathError> {
        let mut items = Vec::new();
        if self.peek() == &closing {
            self.advance();
            return Ok(items);
        }
        loop {
            items.push(self.parse_relation()?);
            if self.peek() == &Token::Comma {
                self.advance();
                continue;
            }
            self.take(&closing, what)?;
            return Ok(items);
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, MathError> {
        match self.advance() {
            Token::Number(text) => Ok(Expr::Number(text)),
            Token::Ident(name) => {
                if name != "%pi" && matches!(self.peek(), Token::LParen) {
                    self.advance();
                    let args = self.nested(|p| p.parse_items(Token::RParen, "a closing )"))?;
                    Ok(Expr::call(name, args))
                } else {
                    Ok(Expr::Symbol(name))
                }
            }
            Token::Radical(kind) => self.nested(|p| {
                let inner = p.parse_primary()?;
                Ok(radical(kind, inner))
            }),
            Token::LParen => self.nested(|p| {
                let expr = p.parse_relation()?;
                p.take(&Token::RParen, "a closing )")?;
                Ok(expr)
            }),
            Token::LBracket => self.nested(|p| {
                let items = p.parse_items(Token::RBracket, "a closing ]")?;
                Ok(Expr::List(items))
            }),
            Token::LBrace => self.nested(|p| {
                let items = p.parse_items(Token::RBrace, "a closing }")?;
                Ok(Expr::Set(items))
            }),
            _ => Err(MathError::syntax("Could not parse the expression: expected a number, name or opening bracket")),
        }
    }
}

/// Parse a mathematical expression into an AST.
pub(crate) fn parse_expression(source: &str) -> Result<Expr, MathError> {
    let tokens = lex(source)?;
    let mut parser = Parser { tokens, pos: 0, depth: 0 };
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
                vec![Expr::List(vec![Expr::number("1"), Expr::number("2")]), Expr::List(vec![Expr::number("3"), Expr::number("4")])]
            )
        );
        assert_eq!(parse("m[1,2]"), Expr::Index { target: Box::new(Expr::symbol("m")), indices: vec![Expr::number("1"), Expr::number("2")] });
        assert_eq!(parse("{1,2}"), Expr::Set(vec![Expr::number("1"), Expr::number("2")]));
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
}
