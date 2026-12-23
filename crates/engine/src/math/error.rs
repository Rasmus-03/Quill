//! Structured errors from the math engine.
//!
//! Commands surface these through [`crate::CmdError::Math`] so callers and the
//! UI can tell a syntax mistake from a policy refusal, an invalid unit, a
//! solver failure or a Maxima service problem without parsing messages.

use std::fmt;

use crate::maxima::{MaximaError, MaximaErrorKind};

/// A math-engine failure with a stable category and a user-facing message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MathError {
    /// The expression could not be parsed.
    Syntax(String),
    /// Input hit a size, nesting or branch limit.
    Limit(String),
    /// Policy refused a character, name or function.
    NotAllowed(String),
    /// Required input was missing or had the wrong shape.
    Input(String),
    /// Unit conversion input was invalid.
    Unit(String),
    /// A solver could not produce or verify a result.
    Solve(String),
    /// Maxima could not evaluate the request.
    Maxima(MaximaError),
    /// An unexpected internal or Maxima response shape.
    Internal(String),
}

/// Flat category for UI decisions; Maxima failures keep their service kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MathErrorKind {
    Syntax,
    Limit,
    NotAllowed,
    Input,
    Unit,
    Solve,
    Internal,
    Maxima(MaximaErrorKind),
}

impl MathError {
    pub(crate) fn syntax(message: impl Into<String>) -> Self {
        Self::Syntax(message.into())
    }

    pub(crate) fn limit(message: impl Into<String>) -> Self {
        Self::Limit(message.into())
    }

    pub(crate) fn not_allowed(message: impl Into<String>) -> Self {
        Self::NotAllowed(message.into())
    }

    pub(crate) fn input(message: impl Into<String>) -> Self {
        Self::Input(message.into())
    }

    pub(crate) fn unit(message: impl Into<String>) -> Self {
        Self::Unit(message.into())
    }

    pub(crate) fn solve(message: impl Into<String>) -> Self {
        Self::Solve(message.into())
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::Internal(message.into())
    }

    /// Category for callers that do not need the variant payload.
    pub fn kind(&self) -> MathErrorKind {
        match self {
            Self::Syntax(_) => MathErrorKind::Syntax,
            Self::Limit(_) => MathErrorKind::Limit,
            Self::NotAllowed(_) => MathErrorKind::NotAllowed,
            Self::Input(_) => MathErrorKind::Input,
            Self::Unit(_) => MathErrorKind::Unit,
            Self::Solve(_) => MathErrorKind::Solve,
            Self::Internal(_) => MathErrorKind::Internal,
            Self::Maxima(error) => MathErrorKind::Maxima(error.kind()),
        }
    }

    /// Add a command-level context prefix without changing the category.
    pub(crate) fn with_context(self, context: impl fmt::Display) -> Self {
        match self {
            Self::Syntax(message) => Self::Syntax(format!("{context}: {message}")),
            Self::Limit(message) => Self::Limit(format!("{context}: {message}")),
            Self::NotAllowed(message) => Self::NotAllowed(format!("{context}: {message}")),
            Self::Input(message) => Self::Input(format!("{context}: {message}")),
            Self::Unit(message) => Self::Unit(format!("{context}: {message}")),
            Self::Solve(message) => Self::Solve(format!("{context}: {message}")),
            Self::Internal(message) => Self::Internal(format!("{context}: {message}")),
            Self::Maxima(error) => Self::Maxima(error.with_context(context)),
        }
    }

    /// User-facing text without parsing the variant.
    pub fn message(&self) -> &str {
        match self {
            Self::Syntax(message)
            | Self::Limit(message)
            | Self::NotAllowed(message)
            | Self::Input(message)
            | Self::Unit(message)
            | Self::Solve(message)
            | Self::Internal(message) => message,
            Self::Maxima(error) => error.message(),
        }
    }
}

impl fmt::Display for MathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for MathError {}

impl From<MaximaError> for MathError {
    fn from(error: MaximaError) -> Self {
        Self::Maxima(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_cover_every_category() {
        assert_eq!(MathError::syntax("x").kind(), MathErrorKind::Syntax);
        assert_eq!(MathError::limit("x").kind(), MathErrorKind::Limit);
        assert_eq!(MathError::not_allowed("x").kind(), MathErrorKind::NotAllowed);
        assert_eq!(MathError::input("x").kind(), MathErrorKind::Input);
        assert_eq!(MathError::unit("x").kind(), MathErrorKind::Unit);
        assert_eq!(MathError::solve("x").kind(), MathErrorKind::Solve);
        assert_eq!(MathError::internal("x").kind(), MathErrorKind::Internal);
        let maxima = MaximaError::timeout("slow");
        assert_eq!(MathError::from(maxima.clone()).kind(), MathErrorKind::Maxima(MaximaErrorKind::Timeout));
        assert_eq!(MathError::Maxima(maxima).message(), "slow");
    }

    #[test]
    fn context_preserves_kind_and_prefixes_once_per_layer() {
        let error = MathError::not_allowed("bad name").with_context("Could not define");
        assert_eq!(error.kind(), MathErrorKind::NotAllowed);
        assert_eq!(error.to_string(), "Could not define: bad name");

        let maxima = MathError::Maxima(MaximaError::process("died").with_context("Could not solve"));
        assert_eq!(maxima.kind(), MathErrorKind::Maxima(MaximaErrorKind::Process));
        assert_eq!(maxima.to_string(), "Could not solve: died");

        let cmd = crate::CmdError::from(maxima);
        assert_eq!(cmd.math_kind(), Some(MathErrorKind::Maxima(MaximaErrorKind::Process)));
        assert!(cmd.to_string().contains("Could not solve"));
        assert_eq!(crate::CmdError::Failed("plain".to_string()).math_kind(), None);
    }
}
