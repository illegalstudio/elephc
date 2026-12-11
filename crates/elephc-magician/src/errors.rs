//! Purpose:
//! Defines stable integer status codes returned by the eval bridge ABI.
//! Keeps Rust error shapes internal while exposing C-compatible outcomes.
//!
//! Called from:
//! - `crate::__elephc_eval_execute()`
//!
//! Key details:
//! - Numeric values are part of the ABI contract and must remain stable.

/// Stable eval bridge status codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalStatus {
    Ok,
    ParseError,
    RuntimeFatal,
    UncaughtThrowable,
    UnsupportedConstruct,
    AbiMismatch,
    EscapingPcntlCallable,
    UserFatal,
    /// `exit()`/`die()` ran in a host whose requests end on exit (a `--web` handler): the host
    /// unwinds the request instead of the interpreter ending the process.
    Exit,
}

impl EvalStatus {
    /// Returns the C ABI integer code for this status.
    pub const fn code(self) -> i32 {
        match self {
            Self::Ok => 0,
            Self::ParseError => 1,
            Self::RuntimeFatal => 2,
            Self::UncaughtThrowable => 3,
            Self::UnsupportedConstruct => 4,
            Self::AbiMismatch => 5,
            Self::EscapingPcntlCallable => 6,
            Self::UserFatal => 7,
            Self::Exit => 8,
        }
    }
}

/// Parse failures detected before lowering a runtime eval fragment.
///
/// Serializable because a STORED parse failure is part of a cached script: the segment
/// that failed to parse is replayed from the file cache exactly as it would be from memory,
/// raising at its own position rather than at load time.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum EvalParseError {
    PhpOpenTag,
    InvalidUtf8,
    UnsupportedConstruct,
    UnexpectedToken,
    UnexpectedEof,
    InvalidNumber,
    UnterminatedString,
    UnterminatedComment,
    ExpectedVariable,
    ExpectedSemicolon,
    /// Checked integer spelling cannot fit a signed 64-bit value.
    IntegerLiteralOverflow,
    /// Loose equality syntax is forbidden by the selected semantic profile.
    StrictComparisonSyntax,
    /// A `goto` PHP refuses when it compiles the fragment: an undefined or duplicate label, a
    /// jump into a loop or a `switch`, or a jump into or out of a `finally` block.
    InvalidJump,
}

impl EvalParseError {
    /// Returns the ABI status that should be reported for this parse failure.
    pub const fn status(self) -> EvalStatus {
        match self {
            Self::UnsupportedConstruct => EvalStatus::UnsupportedConstruct,
            Self::PhpOpenTag
            | Self::InvalidUtf8
            | Self::UnexpectedToken
            | Self::UnexpectedEof
            | Self::InvalidNumber
            | Self::IntegerLiteralOverflow
            | Self::StrictComparisonSyntax
            | Self::UnterminatedString
            | Self::UnterminatedComment
            | Self::ExpectedVariable
            | Self::ExpectedSemicolon
            | Self::InvalidJump => EvalStatus::ParseError,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies only known unsupported syntax maps to the unsupported ABI status.
    #[test]
    fn parse_error_status_distinguishes_unsupported_constructs() {
        assert_eq!(
            EvalParseError::UnsupportedConstruct.status(),
            EvalStatus::UnsupportedConstruct
        );
        assert_eq!(
            EvalParseError::UnexpectedToken.status(),
            EvalStatus::ParseError
        );
    }

    /// Pins the ABI code used for the dedicated eval-to-AOT PCNTL escape diagnostic.
    #[test]
    fn escaping_pcntl_callable_status_code_is_stable() {
        assert_eq!(EvalStatus::EscapingPcntlCallable.code(), 6);
    }

    /// The request-ending exit status keeps its own code, distinct from every other status.
    #[test]
    fn exit_status_code_is_stable_and_distinct() {
        assert_eq!(EvalStatus::Exit.code(), 8);
        assert_ne!(EvalStatus::Exit.code(), EvalStatus::UserFatal.code());
    }

    /// User errors must not collide with the previously published PCNTL escape status.
    #[test]
    fn user_fatal_status_is_distinct_from_pcntl_escape() {
        assert_eq!(EvalStatus::UserFatal.code(), 7);
        assert_ne!(EvalStatus::UserFatal.code(), EvalStatus::EscapingPcntlCallable.code());
    }
}
