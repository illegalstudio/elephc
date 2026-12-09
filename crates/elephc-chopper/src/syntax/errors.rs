//! Purpose:
//! Defines the frontend's diagnostic value types without terminal-reporting dependencies.
//!
//! Called from:
//! - Lexer, parser, compiler passes, and the root crate's reporting module.
//!
//! Key details:
//! - The root crate adds `report`/`report_warning` on top of these shared values.
//! - Diagnostics keep optional file data and related errors for include-aware reporting.

use crate::syntax::span::Span;

#[derive(Debug, Clone)]
/// Compile error.
pub struct CompileError {
    pub span: Span,
    pub file: Option<String>,
    /// The class-like or function this error was raised inside, when a pass knew it.
    ///
    /// A `Span` carries only line and column — deliberately, so it stays 16 bytes in every token
    /// and AST node. That is enough while one file is being parsed, and not enough afterwards:
    /// the autoload pass splices hundreds of files into one program, and their line numbers
    /// collide. Naming the enclosing declaration is what lets `pipeline` recover the file, which
    /// it already maps per declaration for `Reflection*::getFileName()`.
    pub declaration: Option<String>,
    pub message: String,
    pub related: Vec<CompileError>,
    pub kind: CompileErrorKind,
    /// The run-time fault php raises for this construct, when the checker could name one.
    ///
    /// php binds a member or a class name when the expression EXECUTES, so a program whose
    /// never-taken branch calls a method nothing declares is loadable, and real vendor code
    /// relies on that (`if (method_exists(X::class, 'm')) { X::m(); }`). The checker still
    /// refuses the body, because a compiled call needs a target; this names what php would
    /// have raised there so `autoload::runtime_faults` can compile the construct into that
    /// fault instead of handing the whole class file to the interpreter. `None` is every error
    /// the compiler cannot vouch for: php's own compile-time refusals, and type gaps of the
    /// checker, where "compile it as a fault" would turn working code into a throw.
    pub runtime_fault: Option<RuntimeFault>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// What php raises when a construct the checker refused actually runs.
///
/// Every variant names the class the checker judged the construct against, so the pipeline can
/// tell a class the compiled world holds in full from one with a subclass or a definition
/// outside it, where php's answer depends on the run-time object and the fault is not certain.
pub enum RuntimeFault {
    /// `$o->m(...)`: no class the checker knows gives the receiver a method `m` (`Error`).
    UndefinedMethod { class: String, method: String },
    /// `$o->p` read: the receiver's class and its known descendants declare no `p` (a Warning
    /// and `null` in php, not an Error).
    UndefinedProperty { class: String, property: String },
    /// `X::m(...)` on a class the compiled world holds, which declares no `m` (`Error`).
    UndefinedStaticMethod { class: String, method: String },
    /// `X::$p` read on a class that declares no static `$p` (`Error`).
    UndefinedStaticProperty { class: String, property: String },
    /// `X::C` on a class that declares no constant `C` (`Error`).
    UndefinedClassConstant { class: String, constant: String },
    /// `new X`, `X::m()`, `X::$p` or `X::C` naming a class nothing declares (`Error`).
    UnknownClass { class: String },
    /// `$o->m(...)` passing fewer arguments than `X::m` requires (`ArgumentCountError`).
    /// `exactly` is php's wording: the method takes no optional or variadic parameter.
    TooFewArguments { class: String, method: String, passed: usize, required: usize, exactly: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
/// The class of a compile error, for consumers that must react to one class specifically.
pub enum CompileErrorKind {
    /// Every diagnostic without a more specific class.
    #[default]
    General,
    /// A builtin argument that AOT compilation needs as a compile-time literal was not one.
    AotLiteralRequired,
    /// A statement or declaration reached a token other than its required semicolon.
    ExpectedSemicolon,
    /// A parameter or closure capture requires a variable name.
    ExpectedVariable,
    /// The runtime profile refuses the construct or declaration form.
    UnsupportedRuntimeConstruct,
    /// A named argument no parameter of the callee declares. php raises
    /// `Error: Unknown named parameter $x` when the call RUNS, so the checker converts this
    /// diagnostic into a deferred throw at the call instead of refusing the program.
    UnknownNamedArgument,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
/// Severity of a compiler diagnostic that does not stop compilation.
pub enum WarningKind {
    /// Ordinary compiler warning.
    #[default]
    Warning,
    /// PHP deprecation notice raised at compile time.
    Deprecation,
}

#[derive(Debug, Clone)]
/// Compile warning.
pub struct CompileWarning {
    pub span: Span,
    pub message: String,
    pub kind: WarningKind,
}

impl CompileError {
    /// Creates a new error with the given span and message, with no file and no related errors.
    pub fn new(span: Span, message: &str) -> Self {
        Self {
            span,
            file: None,
            declaration: None,
            message: message.to_string(),
            related: Vec::new(),
            kind: CompileErrorKind::General,
            runtime_fault: None,
        }
    }

    /// Names the run-time fault php raises for the refused construct; see `runtime_fault`.
    pub fn with_runtime_fault(mut self, fault: RuntimeFault) -> Self {
        self.runtime_fault = Some(fault);
        self
    }

    /// Creates the error for a builtin argument that must be a compile-time literal in AOT mode.
    pub fn aot_literal_required(span: Span, message: &str) -> Self {
        Self {
            kind: CompileErrorKind::AotLiteralRequired,
            ..Self::new(span, message)
        }
    }

    /// Marks a named argument the callee does not declare; see `CompileErrorKind::UnknownNamedArgument`.
    pub fn unknown_named_argument(span: Span, message: &str) -> Self {
        Self { kind: CompileErrorKind::UnknownNamedArgument, ..Self::new(span, message) }
    }

    /// Reports a missing statement terminator at the current token.
    pub fn expected_semicolon(span: Span) -> Self {
        Self {
            kind: CompileErrorKind::ExpectedSemicolon,
            ..Self::new(span, "Expected ';'")
        }
    }

    /// Preserves a runtime refusal independently of the diagnostic text.
    pub fn runtime_unsupported(span: Span, message: &str) -> Self {
        Self { kind: CompileErrorKind::UnsupportedRuntimeConstruct, ..Self::new(span, message) }
    }

    /// Preserves the expected variable category for runtime diagnostics.
    pub fn expected_variable(span: Span, message: &str) -> Self {
        Self { kind: CompileErrorKind::ExpectedVariable, ..Self::new(span, message) }
    }

    /// Sets the file name and returns self for chaining.
    pub fn with_file(mut self, file: impl Into<String>) -> Self {
        self.file = Some(file.into());
        self
    }

    /// Records the class-like or function this error was raised inside, keeping any name already
    /// set: the innermost pass to know wins, and an outer one must not overwrite it.
    pub fn within_declaration(mut self, declaration: impl Into<String>) -> Self {
        if self.declaration.is_none() {
            self.declaration = Some(declaration.into());
        }
        for related in &mut self.related {
            if related.declaration.is_none() {
                related.declaration = self.declaration.clone();
            }
        }
        self
    }

    /// Fills in `file` from a declaration-name-to-path map, for this error and its related ones.
    ///
    /// The map is the one `autoload` already builds for reflection. An error whose declaration is
    /// unknown, or whose declaration has no recorded path, is left alone — the caller's own
    /// fallback (the entry file) still applies.
    pub fn resolve_declaration_files<S: std::hash::BuildHasher>(
        mut self,
        paths: &std::collections::HashMap<String, String, S>,
    ) -> Self {
        if self.file.is_none() {
            if let Some(path) = self
                .declaration
                .as_deref()
                .and_then(|name| lookup_declaration_path(paths, name))
            {
                self.file = Some(path);
            }
        }
        self.related = self
            .related
            .into_iter()
            .map(|related| related.resolve_declaration_files(paths))
            .collect();
        self
    }

    /// Combines a vector of errors into a single error, treating the first as primary and the rest as related.
    ///
    /// # Panics
    /// Panics if `errors` is empty.
    pub fn from_many(mut errors: Vec<CompileError>) -> Self {
        assert!(!errors.is_empty(), "from_many requires at least one error");
        let mut first = errors.remove(0);
        first.related = errors;
        first
    }

    /// Returns all errors including related ones as a flat vector, with the primary error first.
    pub fn flatten(&self) -> Vec<CompileError> {
        let mut first = self.clone();
        first.related.clear();
        let mut all = vec![first];
        for related in &self.related {
            all.extend(related.flatten());
        }
        all
    }
}

/// Looks a declaration name up in the source-path map.
///
/// The map is keyed the way every other symbol table in the compiler is: leading backslash
/// stripped and lowercased, because PHP matches class and function names case-insensitively.
/// A pass that recorded `App\Kernel` must still find the entry written as `app\kernel`.
fn lookup_declaration_path<S: std::hash::BuildHasher>(
    paths: &std::collections::HashMap<String, String, S>,
    name: &str,
) -> Option<String> {
    let key = crate::syntax::names::php_symbol_key(name.trim_start_matches('\\'));
    paths.get(&key).or_else(|| paths.get(name)).cloned()
}

impl CompileWarning {
    /// Creates a new warning with the given span and message.
    pub fn new(span: Span, message: &str) -> Self {
        Self {
            span,
            message: message.to_string(),
            kind: WarningKind::Warning,
        }
    }

    /// Creates a compile-time deprecation diagnostic.
    pub fn deprecation(span: Span, message: &str) -> Self {
        Self {
            span,
            message: message.to_string(),
            kind: WarningKind::Deprecation,
        }
    }
}

impl std::error::Error for CompileError {}

impl std::fmt::Display for CompileError {
    /// Formats this value for display or debug output.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (&self.file, self.span.line > 0) {
            (Some(file), true) => {
                write!(f, "[{}:{}:{}] {}", file, self.span.line, self.span.col, self.message)
            }
            (Some(file), false) => write!(f, "[{}] {}", file, self.message),
            (None, true) => write!(f, "[{}:{}] {}", self.span.line, self.span.col, self.message),
            (None, false) => write!(f, "{}", self.message),
        }
    }
}
