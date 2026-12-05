//! Purpose:
//! Defines the complete token vocabulary accepted by the PHP frontend.
//! Represents PHP keywords, literals, operators, punctuation, magic constants, and extensions.
//!
//! Called from:
//! - `crate::syntax::lexer::scan` when emitting tokens and `crate::syntax::parser` when matching syntax.
//!
//! Key details:
//! - Token kinds drive syntax while `TokenMetadata` retains source spelling for
//!   context-dependent names that were lexed as case-insensitive keywords.

use crate::syntax::span::Span;

/// Metadata attached to one lexer token.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenMetadata {
    /// Source extent used by parser and semantic diagnostics.
    pub span: Span,
    source_spelling: Option<Box<str>>,
    /// The last `/** ... */` doc comment immediately before this token.
    doc_comment: Option<Box<str>>,
}

impl TokenMetadata {
    /// Creates metadata for a token that does not need an independently retained spelling.
    pub fn new(span: Span) -> Self {
        Self {
            span,
            source_spelling: None,
            doc_comment: None,
        }
    }

    /// Creates metadata that retains the exact source spelling of a word-like token.
    pub fn with_source_spelling(span: Span, spelling: &str) -> Self {
        Self {
            span,
            source_spelling: Some(spelling.into()),
            doc_comment: None,
        }
    }

    /// Returns the non-canonical source-spelling override retained for a keyword token.
    fn source_spelling_override(&self) -> Option<&str> {
        self.source_spelling.as_deref()
    }

    /// Replaces the source extent while retaining the token's original word spelling.
    pub fn with_span(mut self, span: Span) -> Self {
        self.span = span;
        self
    }

    /// Attaches the last doc comment seen before this token.
    pub(crate) fn with_doc_comment(mut self, doc_comment: Option<String>) -> Self {
        self.doc_comment = doc_comment.map(Into::into);
        self
    }

    /// Returns the raw `/** ... */` comment immediately before this token, if any.
    pub fn doc_comment(&self) -> Option<&str> {
        self.doc_comment.as_deref()
    }
}

/// A syntax token paired with its source metadata.
pub type SpannedToken = (Token, TokenMetadata);

/// Creates a spanned token without separately retained word spelling.
pub fn spanned(token: Token, span: Span) -> SpannedToken {
    (token, TokenMetadata::new(span))
}

#[derive(Debug, Clone, PartialEq)]
/// Lexer token.
pub enum Token {
    // Structural
    OpenTag,        // <?php
    /// A `?>` close tag's inline HTML: the text between the close tag and the next
    /// `<?php`/`<?=` re-entry. The statement position renders it as PHP output.
    InlineHtml(String),
    Semicolon,      // ;
    LParen,         // (
    RParen,         // )
    LBrace,         // {
    DollarBrace,    // ${
    RBrace,         // }

    // Literals
    StringLiteral(String),
    IntLiteral(i64),
    FloatLiteral(f64),

    // Identifiers
    Variable(String),
    Identifier(String),

    // Keywords
    Echo,
    If,
    IfDef,
    Else,
    ElseIf,
    While,
    For,
    Break,
    Continue,
    Function,
    Return,
    True,
    False,
    Null,
    Do,
    Foreach,
    As,
    Try,
    Catch,
    Finally,
    Throw,
    Extends,
    Implements,
    Interface,
    Abstract,
    Final,
    Inf,
    Nan,
    PhpIntMax,
    PhpIntMin,
    PhpFloatMax,
    MPi,
    ME,
    MSqrt2,
    MPi2,
    MPi4,
    MLog2e,
    MLog10e,
    PhpFloatMin,
    PhpFloatEpsilon,
    Print,
    Switch,
    Case,
    Default,
    Match,
    Include,
    IncludeOnce,
    Require,
    RequireOnce,
    Stdin,
    Stdout,
    Stderr,
    Fn,             // fn (arrow functions)
    Use,            // use (closure captures — reserved for future)
    Namespace,      // namespace
    Const,          // const
    Global,         // global
    Declare,        // declare (strict_types/ticks/encoding directive)
    EndDeclare,     // enddeclare (alternative declare block terminator)
    EndIf,          // endif (alternative if block terminator)
    EndWhile,       // endwhile (alternative while block terminator)
    EndFor,         // endfor (alternative for block terminator)
    EndForeach,     // endforeach (alternative foreach block terminator)
    EndSwitch,      // endswitch (alternative switch block terminator)
    Goto,           // goto (unconditional jump to a labeled statement)
    Static,         // static
    Self_,          // self
    Trait,          // trait
    Parent,         // parent
    InsteadOf,      // insteadof
    InstanceOf,     // instanceof
    PhpEol,
    PhpOs,
    DirectorySeparator,
    DunderDir,
    DunderFile,
    DunderLine,
    DunderFunction,
    DunderClass,
    DunderMethod,
    DunderNamespace,
    DunderTrait,
    Class,          // class
    Enum,           // enum
    New,            // new
    Clone,          // clone
    Public,         // public
    Protected,      // protected
    Private,        // private
    ReadOnly,       // readonly
    This,           // $this
    Extern,         // extern
    Packed,         // packed
    Yield,          // yield (also: `yield from`; `from` parsed contextually)
    AttrOpen,       // #[ (start of attribute group)

    // Operators
    Assign,         // =
    DoubleArrow,    // =>
    Plus,           // +
    Minus,          // -
    Star,           // *
    StarStar,       // **
    Slash,          // /
    Percent,        // %
    Dot,            // .
    Comma,          // ,
    Backslash,      // \
    LBracket,       // [
    RBracket,       // ]
    Question,       // ?
    Colon,          // :

    // Compound assignment
    PlusAssign,     // +=
    MinusAssign,    // -=
    StarAssign,     // *=
    StarStarAssign, // **=
    SlashAssign,    // /=
    DotAssign,      // .=
    PercentAssign,  // %=
    AmpAssign,      // &=
    PipeAssign,     // |=
    CaretAssign,    // ^=
    LessLessAssign, // <<=
    GreaterGreaterAssign, // >>=

    // Increment/Decrement
    PlusPlus,       // ++
    MinusMinus,     // --

    // Logical
    AndAnd,         // &&
    OrOr,           // ||
    And,            // and
    Or,             // or
    Xor,            // xor
    Bang,           // !

    // Comparison
    EqualEqual,     // ==
    EqualEqualEqual, // ===
    NotEqual,       // !=
    LessGreater,    // <> (PHP alias for !=)
    NotEqualEqual,  // !==
    Less,           // <
    Greater,        // >
    LessEqual,      // <=
    GreaterEqual,   // >=
    Spaceship,      // <=>

    // Bitwise
    Ampersand,      // &
    Pipe,           // |
    Caret,          // ^
    Tilde,          // ~
    At,             // @
    LessLess,       // <<
    GreaterGreater, // >>

    // Object access
    Arrow,          // ->
    QuestionArrow,  // ?->
    DoubleColon,    // ::

    // Null coalescing
    QuestionQuestion,       // ??
    QuestionQuestionAssign, // ??=

    // PHP 8.5 pipe operator
    PipeArrow,      // |>

    // Variadic / spread
    Ellipsis,         // ...

    // End of file
    Eof,
}
impl Token {
    /// Returns the bare variant name used by parser diagnostics.
    ///
    /// Keeping this separate from `Debug` lets a lexer-only or validator build drop the
    /// derived formatter and its float-formatting machinery.
    pub fn variant_name(&self) -> &'static str {
        match self {
            Token::OpenTag => "OpenTag",
            Token::Semicolon => "Semicolon",
            Token::LParen => "LParen",
            Token::RParen => "RParen",
            Token::LBrace => "LBrace",
            Token::DollarBrace => "DollarBrace",
            Token::RBrace => "RBrace",
            Token::StringLiteral(..) => "StringLiteral",
            Token::IntLiteral(..) => "IntLiteral",
            Token::FloatLiteral(..) => "FloatLiteral",
            Token::Variable(..) => "Variable",
            Token::Identifier(..) => "Identifier",
            Token::Echo => "Echo",
            Token::InlineHtml(..) => "InlineHtml",
            Token::If => "If",
            Token::IfDef => "IfDef",
            Token::Else => "Else",
            Token::ElseIf => "ElseIf",
            Token::While => "While",
            Token::For => "For",
            Token::Break => "Break",
            Token::Continue => "Continue",
            Token::Function => "Function",
            Token::Return => "Return",
            Token::True => "True",
            Token::False => "False",
            Token::Null => "Null",
            Token::Do => "Do",
            Token::Foreach => "Foreach",
            Token::As => "As",
            Token::Try => "Try",
            Token::Catch => "Catch",
            Token::Finally => "Finally",
            Token::Throw => "Throw",
            Token::Extends => "Extends",
            Token::Implements => "Implements",
            Token::Interface => "Interface",
            Token::Abstract => "Abstract",
            Token::Final => "Final",
            Token::Inf => "Inf",
            Token::Nan => "Nan",
            Token::PhpIntMax => "PhpIntMax",
            Token::PhpIntMin => "PhpIntMin",
            Token::PhpFloatMax => "PhpFloatMax",
            Token::MPi => "MPi",
            Token::ME => "ME",
            Token::MSqrt2 => "MSqrt2",
            Token::MPi2 => "MPi2",
            Token::MPi4 => "MPi4",
            Token::MLog2e => "MLog2e",
            Token::MLog10e => "MLog10e",
            Token::PhpFloatMin => "PhpFloatMin",
            Token::PhpFloatEpsilon => "PhpFloatEpsilon",
            Token::Print => "Print",
            Token::Switch => "Switch",
            Token::Case => "Case",
            Token::Default => "Default",
            Token::Match => "Match",
            Token::Include => "Include",
            Token::IncludeOnce => "IncludeOnce",
            Token::Require => "Require",
            Token::RequireOnce => "RequireOnce",
            Token::Stdin => "Stdin",
            Token::Stdout => "Stdout",
            Token::Stderr => "Stderr",
            Token::Fn => "Fn",
            Token::Use => "Use",
            Token::Namespace => "Namespace",
            Token::Const => "Const",
            Token::Global => "Global",
            Token::Declare => "Declare",
            Token::EndDeclare => "EndDeclare",
            Token::EndIf => "EndIf",
            Token::EndWhile => "EndWhile",
            Token::EndFor => "EndFor",
            Token::EndForeach => "EndForeach",
            Token::EndSwitch => "EndSwitch",
            Token::Goto => "Goto",
            Token::Static => "Static",
            Token::Self_ => "Self_",
            Token::Trait => "Trait",
            Token::Parent => "Parent",
            Token::InsteadOf => "InsteadOf",
            Token::InstanceOf => "InstanceOf",
            Token::PhpEol => "PhpEol",
            Token::PhpOs => "PhpOs",
            Token::DirectorySeparator => "DirectorySeparator",
            Token::DunderDir => "DunderDir",
            Token::DunderFile => "DunderFile",
            Token::DunderLine => "DunderLine",
            Token::DunderFunction => "DunderFunction",
            Token::DunderClass => "DunderClass",
            Token::DunderMethod => "DunderMethod",
            Token::DunderNamespace => "DunderNamespace",
            Token::DunderTrait => "DunderTrait",
            Token::Class => "Class",
            Token::Enum => "Enum",
            Token::New => "New",
            Token::Clone => "Clone",
            Token::Public => "Public",
            Token::Protected => "Protected",
            Token::Private => "Private",
            Token::ReadOnly => "ReadOnly",
            Token::This => "This",
            Token::Extern => "Extern",
            Token::Packed => "Packed",
            Token::Yield => "Yield",
            Token::AttrOpen => "AttrOpen",
            Token::Assign => "Assign",
            Token::DoubleArrow => "DoubleArrow",
            Token::Plus => "Plus",
            Token::Minus => "Minus",
            Token::Star => "Star",
            Token::StarStar => "StarStar",
            Token::Slash => "Slash",
            Token::Percent => "Percent",
            Token::Dot => "Dot",
            Token::Comma => "Comma",
            Token::Backslash => "Backslash",
            Token::LBracket => "LBracket",
            Token::RBracket => "RBracket",
            Token::Question => "Question",
            Token::Colon => "Colon",
            Token::PlusAssign => "PlusAssign",
            Token::MinusAssign => "MinusAssign",
            Token::StarAssign => "StarAssign",
            Token::StarStarAssign => "StarStarAssign",
            Token::SlashAssign => "SlashAssign",
            Token::DotAssign => "DotAssign",
            Token::PercentAssign => "PercentAssign",
            Token::AmpAssign => "AmpAssign",
            Token::PipeAssign => "PipeAssign",
            Token::CaretAssign => "CaretAssign",
            Token::LessLessAssign => "LessLessAssign",
            Token::GreaterGreaterAssign => "GreaterGreaterAssign",
            Token::PlusPlus => "PlusPlus",
            Token::MinusMinus => "MinusMinus",
            Token::AndAnd => "AndAnd",
            Token::OrOr => "OrOr",
            Token::And => "And",
            Token::Or => "Or",
            Token::Xor => "Xor",
            Token::Bang => "Bang",
            Token::EqualEqual => "EqualEqual",
            Token::EqualEqualEqual => "EqualEqualEqual",
            Token::NotEqual => "NotEqual",
            Token::LessGreater => "LessGreater",
            Token::NotEqualEqual => "NotEqualEqual",
            Token::Less => "Less",
            Token::Greater => "Greater",
            Token::LessEqual => "LessEqual",
            Token::GreaterEqual => "GreaterEqual",
            Token::Spaceship => "Spaceship",
            Token::Ampersand => "Ampersand",
            Token::Pipe => "Pipe",
            Token::Caret => "Caret",
            Token::Tilde => "Tilde",
            Token::At => "At",
            Token::LessLess => "LessLess",
            Token::GreaterGreater => "GreaterGreater",
            Token::Arrow => "Arrow",
            Token::QuestionArrow => "QuestionArrow",
            Token::DoubleColon => "DoubleColon",
            Token::QuestionQuestion => "QuestionQuestion",
            Token::QuestionQuestionAssign => "QuestionQuestionAssign",
            Token::PipeArrow => "PipeArrow",
            Token::Ellipsis => "Ellipsis",
            Token::Eof => "Eof",
        }
    }
}


impl Token {
    /// Returns the exact source word for identifiers, keywords, and keyword-like constants.
    ///
    /// Canonically spelled keywords need no allocation: their token kind supplies the word.
    /// A spelling override in `metadata` is used only when case-insensitive lexing would
    /// otherwise erase source casing.
    pub fn word_spelling<'a>(&'a self, metadata: &'a TokenMetadata) -> Option<&'a str> {
        match self {
            Token::Identifier(name) => Some(name),
            _ => metadata
                .source_spelling_override()
                .or_else(|| self.canonical_word_spelling()),
        }
    }

    /// Returns the canonical spelling for a token that PHP permits as a bareword name.
    pub fn canonical_word_spelling(&self) -> Option<&'static str> {
        match self {
            Token::Echo => Some("echo"),
            Token::If => Some("if"),
            Token::IfDef => Some("ifdef"),
            Token::Else => Some("else"),
            Token::ElseIf => Some("elseif"),
            Token::While => Some("while"),
            Token::For => Some("for"),
            Token::Break => Some("break"),
            Token::Continue => Some("continue"),
            Token::Function => Some("function"),
            Token::Return => Some("return"),
            Token::True => Some("true"),
            Token::False => Some("false"),
            Token::Null => Some("null"),
            Token::Do => Some("do"),
            Token::Foreach => Some("foreach"),
            Token::As => Some("as"),
            Token::Try => Some("try"),
            Token::Catch => Some("catch"),
            Token::Finally => Some("finally"),
            Token::Throw => Some("throw"),
            Token::Extends => Some("extends"),
            Token::Implements => Some("implements"),
            Token::Interface => Some("interface"),
            Token::Abstract => Some("abstract"),
            Token::Final => Some("final"),
            Token::Print => Some("print"),
            Token::Switch => Some("switch"),
            Token::Case => Some("case"),
            Token::Default => Some("default"),
            Token::Match => Some("match"),
            Token::Include => Some("include"),
            Token::IncludeOnce => Some("include_once"),
            Token::Require => Some("require"),
            Token::RequireOnce => Some("require_once"),
            Token::Fn => Some("fn"),
            Token::Use => Some("use"),
            Token::Namespace => Some("namespace"),
            Token::Const => Some("const"),
            Token::Global => Some("global"),
            Token::Declare => Some("declare"),
            Token::EndDeclare => Some("enddeclare"),
            Token::EndIf => Some("endif"),
            Token::EndWhile => Some("endwhile"),
            Token::EndFor => Some("endfor"),
            Token::EndForeach => Some("endforeach"),
            Token::EndSwitch => Some("endswitch"),
            Token::Goto => Some("goto"),
            Token::Static => Some("static"),
            Token::Self_ => Some("self"),
            Token::Trait => Some("trait"),
            Token::Parent => Some("parent"),
            Token::InsteadOf => Some("insteadof"),
            Token::Class => Some("class"),
            Token::Enum => Some("enum"),
            Token::New => Some("new"),
            Token::Clone => Some("clone"),
            Token::Public => Some("public"),
            Token::Protected => Some("protected"),
            Token::Private => Some("private"),
            Token::ReadOnly => Some("readonly"),
            Token::Extern => Some("extern"),
            Token::Packed => Some("packed"),
            Token::Yield => Some("yield"),
            Token::And => Some("and"),
            Token::Or => Some("or"),
            Token::Xor => Some("xor"),
            Token::InstanceOf => Some("instanceof"),
            Token::Inf => Some("INF"),
            Token::Nan => Some("NAN"),
            Token::PhpIntMax => Some("PHP_INT_MAX"),
            Token::PhpIntMin => Some("PHP_INT_MIN"),
            Token::PhpFloatMax => Some("PHP_FLOAT_MAX"),
            Token::MPi => Some("M_PI"),
            Token::ME => Some("M_E"),
            Token::MSqrt2 => Some("M_SQRT2"),
            Token::MPi2 => Some("M_PI_2"),
            Token::MPi4 => Some("M_PI_4"),
            Token::MLog2e => Some("M_LOG2E"),
            Token::MLog10e => Some("M_LOG10E"),
            Token::PhpFloatMin => Some("PHP_FLOAT_MIN"),
            Token::PhpFloatEpsilon => Some("PHP_FLOAT_EPSILON"),
            Token::Stdin => Some("STDIN"),
            Token::Stdout => Some("STDOUT"),
            Token::Stderr => Some("STDERR"),
            Token::PhpEol => Some("PHP_EOL"),
            Token::PhpOs => Some("PHP_OS"),
            Token::DirectorySeparator => Some("DIRECTORY_SEPARATOR"),
            Token::DunderDir => Some("__DIR__"),
            Token::DunderFile => Some("__FILE__"),
            Token::DunderLine => Some("__LINE__"),
            Token::DunderFunction => Some("__FUNCTION__"),
            Token::DunderClass => Some("__CLASS__"),
            Token::DunderMethod => Some("__METHOD__"),
            Token::DunderNamespace => Some("__NAMESPACE__"),
            Token::DunderTrait => Some("__TRAIT__"),
            _ => None,
        }
    }
}
