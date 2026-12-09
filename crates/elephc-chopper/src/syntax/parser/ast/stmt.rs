//! Purpose:
//! Defines statement AST nodes for PHP programs and elefc statement-level extensions.
//! Carries declarations, control flow, includes, namespace/use statements, and source spans.
//!
//! Called from:
//! - `crate::syntax::parser::stmt`, `crate::syntax::parser::control`, and all statement-walking compiler passes.
//!
//! Key details:
//! - Statement variants form the main pass contract for resolver discovery, type checking, and codegen.

use crate::syntax::names::Name;
use crate::syntax::span::Span;
use std::path::PathBuf;

use super::{
    AttributeGroup, CType, ClassConst, ClassMethod, ClassProperty, EnumCaseDecl, Expr, ExprKind,
    ExternField, ExternParam, PackedField, StaticReceiver, TraitUse, TypeExpr, TypeParam,
};

// --- Statements ---

#[derive(Debug, Clone)]
/// Statement AST node.
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
    /// Physical source profile retained after includes and autoloaded statements are merged.
    pub source_mode: crate::syntax::source::SourceMode,
    /// Whether the physical file this statement was parsed from opened with
    /// `declare(strict_types=1)`. Retained alongside `source_mode` because the directive is
    /// per-file and the type checker only ever sees the merged program.
    pub strict_types: bool,
    /// PHP attributes attached to this statement. Only populated for
    /// declaration kinds (`ClassDecl`, `FunctionDecl`, etc.); the parser
    /// rejects attributes on non-declaration statements.
    pub attributes: Vec<AttributeGroup>,
}

impl Stmt {
    /// Creates a `Stmt` with the given kind and source span, with an empty attribute list.
    pub fn new(kind: StmtKind, span: Span) -> Self {
        Stmt {
            kind,
            span,
            source_mode: crate::syntax::source::current_parse_mode(),
            strict_types: crate::syntax::source::current_strict_types(),
            attributes: Vec::new(),
        }
    }

    /// Creates the `break` an included file's `return` becomes, marked so the checker lets it
    /// leave a `finally` (see `INCLUDE_RETURN_BREAK_ATTRIBUTE`).
    pub fn include_return_break(levels: usize, span: Span) -> Self {
        let mut stmt = Self::new(StmtKind::Break(levels), span);
        stmt.attributes.push(AttributeGroup {
            attributes: vec![super::Attribute {
                name: crate::syntax::names::Name::unqualified(super::INCLUDE_RETURN_BREAK_ATTRIBUTE),
                args: Vec::new(),
                span,
            }],
            span,
        });
        stmt
    }

    /// Whether this is a `break` minted by `include_return_break`.
    pub fn is_include_return_break(&self) -> bool {
        matches!(self.kind, StmtKind::Break(_))
            && self.attributes.iter().any(|group| {
                group
                    .attributes
                    .iter()
                    .any(|attr| attr.name.as_str() == super::INCLUDE_RETURN_BREAK_ATTRIBUTE)
            })
    }

    /// Creates a `Stmt` with the given kind, source span, and PHP attribute list.
    pub fn with_attributes(
        kind: StmtKind,
        span: Span,
        attributes: Vec<AttributeGroup>,
    ) -> Self {
        Stmt {
            kind,
            span,
            source_mode: crate::syntax::source::current_parse_mode(),
            strict_types: crate::syntax::source::current_strict_types(),
            attributes,
        }
    }

    /// Returns the physical-file profile this statement was parsed under.
    ///
    /// Statement-rewriting passes install it with `crate::syntax::source::scoped_parse_mode` before
    /// rebuilding a statement, so the replacement inherits the original file's language mode
    /// *and* its `strict_types` state instead of the compiler-internal defaults.
    pub fn profile(&self) -> crate::syntax::source::SourceProfile {
        crate::syntax::source::SourceProfile {
            mode: self.source_mode,
            strict_types: self.strict_types,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
/// Catch clause. Holds exception type names, optional variable name,
/// and the statements in the catch body.
pub struct CatchClause {
    pub exception_types: Vec<Name>,
    /// Type arguments written on each caught class, aligned index by index with
    /// `exception_types`, and EMPTY when no caught class carried any.
    ///
    /// `catch` is the fifth place PHP names a class, and the only one where the name is not
    /// reached through a type node. Aligned rather than mapped for the reason `implements`
    /// keeps its own: `catch (Repository<User> | RuntimeException $e)` has to keep the
    /// arguments on the class they were written on.
    ///
    /// The empty collapse is not an optimization. Every synthetic catch the compiler builds
    /// itself — the preludes, the printer's round trip — writes no arguments, so an
    /// aligned-always list would make `catch (Exception $e)` a DIFFERENT AST depending on
    /// whether a parser or a builder produced it. Consumers pad before zipping.
    pub exception_type_args: Vec<Vec<TypeExpr>>,
    pub variable: Option<String>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Kind of a use statement: class, function, or const.
pub enum UseKind {
    Class,
    Function,
    Const,
}

/// The kind of a compiler-generated declaration activation event.
///
/// This is deliberately separate from declaration metadata: discovery may make a declaration
/// known without activating it. The source path and enclosing statement span together preserve
/// the physical declaration identity until the typed source registry is wired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClassLikeKind {
    Class,
    Interface,
    Trait,
    Enum,
    /// A function declaration: not a class-like, but it has the same request-local activation
    /// cell (php declares a function only when its file is included).
    Function,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Use item. Represents a single imported name with optional alias.
pub struct UseItem {
    pub kind: UseKind,
    pub name: Name,
    pub alias: String,
}

#[derive(Debug, Clone, PartialEq)]
/// Statement kind enumerates all PHP and elefc statement forms.
pub enum StmtKind {
    Echo(Expr),
    Assign {
        name: String,
        value: Expr,
    },
    RefAssign {
        target: String,
        /// The reference source lvalue: a plain `Variable`, a `PropertyAccess`
        /// (`$obj->prop`), an `ArrayAccess` (`$arr[$k]`), or a call to a
        /// by-reference-returning callee (`f()`, `$o->m()`, `($c)()`).
        source: Expr,
    },
    If {
        condition: Expr,
        then_body: Vec<Stmt>,
        elseif_clauses: Vec<(Expr, Vec<Stmt>)>,
        else_body: Option<Vec<Stmt>>,
    },
    IfDef {
        symbol: String,
        then_body: Vec<Stmt>,
        else_body: Option<Vec<Stmt>>,
    },
    While {
        condition: Expr,
        body: Vec<Stmt>,
    },
    DoWhile {
        body: Vec<Stmt>,
        condition: Expr,
    },
    For {
        init: Option<Box<Stmt>>,
        condition: Option<Expr>,
        update: Option<Box<Stmt>>,
        body: Vec<Stmt>,
    },
    ArrayAssign {
        array: String,
        index: Expr,
        value: Expr,
    },
    NestedArrayAssign {
        target: Expr,
        value: Expr,
    },
    ArrayPush {
        array: String,
        value: Expr,
    },
    TypedAssign {
        type_expr: TypeExpr,
        name: String,
        value: Expr,
    },
    Foreach {
        array: Expr,
        key_var: Option<String>,
        value_var: String,
        value_by_ref: bool,
        body: Vec<Stmt>,
    },
    Switch {
        subject: Expr,
        cases: Vec<(Vec<Expr>, Vec<Stmt>)>,
        default: Option<Vec<Stmt>>,
    },
    Include {
        path: Expr,
        once: bool,
        required: bool,
    },
    /// Marks an include as loaded (`source_path` names its flag). A path made by
    /// [`class_binding_mark_label`] instead marks where an included file binds a class or trait
    /// whose declaration was hoisted out of it.
    IncludeOnceMark {
        source_path: std::path::PathBuf,
    },
    IncludeOnceGuard {
        source_path: std::path::PathBuf,
        /// `require_once` when true, `include_once` when false (spelled in trace frames).
        required: bool,
        body: Vec<Stmt>,
    },
    Throw(Expr),
    Synthetic(Vec<Stmt>),
    Try {
        try_body: Vec<Stmt>,
        catches: Vec<CatchClause>,
        finally_body: Option<Vec<Stmt>>,
    },
    Break(usize),
    Continue(usize),
    /// `goto name;`: an unconditional jump to the label `name` of the same function or file.
    ///
    /// Exists only between the parser and `crate::goto_lowering`, which validates the jump and
    /// rewrites it into structured control flow. No later pass may see one.
    Goto(String),
    /// `name:` at statement position: the target of a `goto`.
    ///
    /// `crate::goto_lowering` validates and removes every label. One that reaches a later
    /// pass, in a tree built without that lowering, is a statement that does nothing.
    GotoLabel(String),
    ExprStmt(Expr),
    NamespaceDecl {
        name: Option<Name>,
    },
    NamespaceBlock {
        name: Option<Name>,
        body: Vec<Stmt>,
    },
    UseDecl {
        imports: Vec<UseItem>,
    },
    FunctionDecl {
        name: String,
        /// Declared type parameters (`function f<T>(...)`), empty for an ordinary function.
        ///
        /// A generic declaration is a TEMPLATE: it is never lowered as written. Each call site
        /// infers concrete type arguments and instantiates a monomorphic copy under a synthetic
        /// name, so the type parameters only ever live on the template's own node.
        type_params: Vec<TypeParam>,
        params: Vec<(String, Option<TypeExpr>, Option<Expr>, bool)>,
        /// PHP 8 attribute groups attached to each function parameter, aligned with `params`
        /// plus the variadic parameter when present.
        param_attributes: Vec<Vec<AttributeGroup>>,
        variadic: Option<String>,
        /// Whether the variadic parameter was declared by reference (`&...$args`).
        variadic_by_ref: bool,
        /// Declared element type hint on the variadic parameter (`int ...$xs`), if any. Each
        /// argument collected into the variadic is checked against this type.
        variadic_type: Option<TypeExpr>,
        return_type: Option<TypeExpr>,
        /// `true` when declared with `function &f()` — calls return a reference (alias)
        /// to the returned lvalue rather than a copy.
        by_ref_return: bool,
        body: Vec<Stmt>,
    },
    FunctionVariantGroup {
        name: String,
        variants: Vec<String>,
    },
    FunctionVariantMark {
        name: String,
        variant: String,
    },
    Return(Option<Expr>),
    ConstDecl {
        name: String,
        value: Expr,
    },
    ListUnpack {
        vars: Vec<String>,
        value: Expr,
    },
    Global {
        vars: Vec<String>,
    },
    StaticVar {
        name: String,
        init: Expr,
    },
    ClassDecl {
        name: String,
        /// Type parameters and inherited type arguments, `None` for an ordinary class.
        ///
        /// A class carrying `type_params` is a TEMPLATE and is stripped before type checking —
        /// see [`crate::syntax::parser::ast::GenericDecl`]. A class with no type parameters can still
        /// carry this (`class UserRepo implements Repository<User>`): it is an ordinary class
        /// that instantiates someone else's template.
        generics: Option<Box<crate::syntax::parser::ast::GenericDecl>>,
        /// Verbatim PHP doc comment attached to this class declaration.
        doc_comment: Option<String>,
        extends: Option<Name>,
        implements: Vec<Name>,
        is_abstract: bool,
        is_final: bool,
        is_readonly_class: bool,
        trait_uses: Vec<TraitUse>,
        properties: Vec<ClassProperty>,
        methods: Vec<ClassMethod>,
        constants: Vec<ClassConst>,
    },
    EnumDecl {
        name: String,
        /// Type arguments written on the interfaces this enum implements
        /// (`enum Suit implements Labelled<string>`), `None` for an ordinary enum.
        ///
        /// An enum never declares type parameters of its OWN — there is no `enum Suit<T>` — so
        /// `type_params` and `extends_args` are always empty here and only `interface_args`
        /// carries anything. The field is the same `GenericDecl` a class uses so that
        /// `crate::syntax::generics::classes` instantiates the mention through one path.
        generics: Option<Box<crate::syntax::parser::ast::GenericDecl>>,
        backing_type: Option<TypeExpr>,
        cases: Vec<EnumCaseDecl>,
        /// Interfaces the enum implements (`enum E implements Foo, Bar`).
        implements: Vec<Name>,
        /// Trait-use declarations flattened into enum method metadata by the checker.
        trait_uses: Vec<TraitUse>,
        /// User-declared enum methods (instance and static). Enums dispatch instance methods on
        /// the case singleton, like a class.
        methods: Vec<ClassMethod>,
        /// User-declared enum constants.
        constants: Vec<ClassConst>,
    },
    PackedClassDecl {
        name: String,
        fields: Vec<PackedField>,
    },
    InterfaceDecl {
        name: String,
        /// Type parameters and inherited type arguments, `None` for an ordinary interface.
        /// See [`StmtKind::ClassDecl`]'s field of the same name.
        generics: Option<Box<crate::syntax::parser::ast::GenericDecl>>,
        extends: Vec<Name>,
        properties: Vec<ClassProperty>,
        methods: Vec<ClassMethod>,
        constants: Vec<ClassConst>,
    },
    TraitDecl {
        name: String,
        /// Type parameters, `None` for an ordinary trait. A trait carrying them is a TEMPLATE,
        /// instantiated per `use Holder<int>` and stripped before type checking exactly like a
        /// generic class. A trait has no parent and implements nothing, so `extends_args` and
        /// `interface_args` are always empty.
        generics: Option<Box<crate::syntax::parser::ast::GenericDecl>>,
        trait_uses: Vec<TraitUse>,
        properties: Vec<ClassProperty>,
        methods: Vec<ClassMethod>,
        constants: Vec<ClassConst>,
    },
    /// Compiler-generated activation event for a class-like declaration.
    /// This variant is never produced by the PHP parser.
    ClassLikeActivate {
        name: String,
        kind: ClassLikeKind,
        source_path: PathBuf,
        /// `true` for a declaration the compiler carries but php would declare only when an
        /// include or the autoloader reaches its file: the event registers the activation cell
        /// and leaves it clear (nothing raises it until that include runs).
        starts_inactive: bool,
    },
    PropertyAssign {
        object: Box<Expr>,
        property: String,
        value: Expr,
    },
    /// Binds a declared instance property to the reference cell owned by another property.
    PropertyRefAssign {
        object: Box<Expr>,
        property: String,
        source: Expr,
    },
    StaticPropertyAssign {
        receiver: StaticReceiver,
        property: String,
        value: Expr,
    },
    StaticPropertyArrayPush {
        receiver: StaticReceiver,
        property: String,
        value: Expr,
    },
    StaticPropertyArrayAssign {
        receiver: StaticReceiver,
        property: String,
        index: Expr,
        value: Expr,
    },
    /// Binds one static-property array element by reference to another element.
    StaticPropertyElementRefAssign {
        receiver: StaticReceiver,
        property: String,
        index: Expr,
        source: Expr,
    },
    /// Writes a direct value, indexed element, or appended element through a computed static-property name.
    DynamicStaticPropertyWrite {
        receiver: StaticReceiver,
        property: Box<Expr>,
        index: Option<Expr>,
        append: bool,
        value: Expr,
    },
    PropertyArrayPush {
        object: Box<Expr>,
        property: String,
        value: Expr,
    },
    PropertyArrayAssign {
        object: Box<Expr>,
        property: String,
        index: Expr,
        value: Expr,
    },
    ExternFunctionDecl {
        name: String,
        params: Vec<ExternParam>,
        return_type: CType,
        library: Option<String>,
    },
    ExternClassDecl {
        name: String,
        fields: Vec<ExternField>,
    },
    ExternGlobalDecl {
        name: String,
        c_type: CType,
    },
}

impl PartialEq for Stmt {
    /// Compares this value with another value for equality.
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
    }
}

#[allow(dead_code)] // Constructors used by test crate
impl Stmt {
    /// Creates an `Echo` statement with the given expression.
    pub fn echo(expr: Expr) -> Self {
        Self::new(StmtKind::Echo(expr), Span::dummy())
    }

    /// Creates an `Assign` statement for the given variable name and value expression.
    pub fn assign(name: impl Into<String>, value: Expr) -> Self {
        Self::new(
            StmtKind::Assign {
                name: name.into(),
                value,
            },
            Span::dummy(),
        )
    }

    /// Creates a `RefAssign` statement for `$target =& $source` aliasing a plain variable.
    pub fn ref_assign(target: impl Into<String>, source: impl Into<String>) -> Self {
        Self::new(
            StmtKind::RefAssign {
                target: target.into(),
                source: Expr::new(ExprKind::Variable(source.into()), Span::dummy()),
            },
            Span::dummy(),
        )
    }
}

/// Type alias for a program as a vector of statements.
pub type Program = Vec<Stmt>;

/// Prefix of an [`StmtKind::IncludeOnceMark`] label that marks a class binding point instead of
/// an include flag. It cannot start a flag label (`_include_once_...`).
const CLASS_BINDING_MARK_PREFIX: &str = "\u{0}class-binding:";

/// Returns the label of the mark that stands where an included file binds class or trait
/// `name` (fully qualified): php-src binds it while compiling that file, or at its statement,
/// both of which happen when the include runs, not when the hoisted declaration is lowered.
pub fn class_binding_mark_label(name: &str) -> String {
    format!("{CLASS_BINDING_MARK_PREFIX}{}", name.trim_start_matches('\\'))
}

/// Returns the class or trait a class-binding mark label names, or `None` for an include flag.
pub fn class_binding_mark_class(label: &str) -> Option<&str> {
    label.strip_prefix(CLASS_BINDING_MARK_PREFIX)
}
