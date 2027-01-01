//! Purpose:
//! Defines EvalIR expressions, calls, arrays, constants, operators, and match/switch values.
//!
//! Called from:
//! - Expression parser, statement nodes, optimizer-free eval execution, and default metadata.
//!
//! Key details:
//! - Expression nodes describe syntax and evaluation order without owning runtime cells.

use super::*;

/// Dynamic eval expressions evaluated by the interpreter against runtime cells.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum EvalExpr {
    /// Evaluates `value` with diagnostics reported at `line`, a different line from the
    /// enclosing expression's. `keep` leaves the line there afterwards, as PHP does for an
    /// operand: the operator that consumes it reports the line of its last operand.
    AtLine {
        line: i64,
        keep: bool,
        value: Box<EvalExpr>,
    },
    /// Native default metadata raises an Error lazily, without crossing a compiled callback.
    DeferredDefaultError(String),
    /// `yield`, inside a generator body: hands a pair to the generator and takes what it is sent.
    Yield {
        key: Option<Box<EvalExpr>>,
        value: Option<Box<EvalExpr>>,
    },
    /// `yield from`: delegates to an array or a Traversable.
    YieldFrom(Box<EvalExpr>),
    Array(Vec<EvalArrayElement>),
    ArrayGet {
        array: Box<EvalExpr>,
        index: Box<EvalExpr>,
    },
    Call {
        /// Resolved source spelling, normalized only when looking up the function.
        name: String,
        args: Vec<EvalCallArg>,
    },
    Cast {
        target: EvalCastType,
        expr: Box<EvalExpr>,
    },
    Const(EvalConst),
    ConstFetch(String),
    Closure {
        function: EvalFunction,
        captures: Vec<EvalClosureCapture>,
        is_static: bool,
    },
    FunctionCallable {
        /// Resolved source spelling, retained for undefined-function diagnostics.
        name: String,
        /// Unqualified source spelling for PHP's global namespace fallback.
        fallback_name: Option<String>,
    },
    InvokableCallable {
        object: Box<EvalExpr>,
    },
    MethodCallable {
        object: Box<EvalExpr>,
        method: Box<EvalExpr>,
    },
    StaticMethodCallable {
        class_name: String,
        method: Box<EvalExpr>,
    },
    DynamicStaticMethodCallable {
        class_name: Box<EvalExpr>,
        method: Box<EvalExpr>,
    },
    DynamicCall {
        callee: Box<EvalExpr>,
        args: Vec<EvalCallArg>,
    },
    DynamicMethodCall {
        object: Box<EvalExpr>,
        method: Box<EvalExpr>,
        args: Vec<EvalCallArg>,
    },
    DynamicNewObject {
        class_name: Box<EvalExpr>,
        args: Vec<EvalCallArg>,
    },
    DynamicPropertyGet {
        object: Box<EvalExpr>,
        property: Box<EvalExpr>,
    },
    DynamicStaticMethodCall {
        class_name: Box<EvalExpr>,
        method: Box<EvalExpr>,
        args: Vec<EvalCallArg>,
    },
    DynamicStaticPropertyGet {
        class_name: Box<EvalExpr>,
        property: String,
    },
    DynamicStaticPropertyNameGet {
        class_name: Box<EvalExpr>,
        property: Box<EvalExpr>,
    },
    DynamicClassConstantFetch {
        class_name: Box<EvalExpr>,
        constant: String,
    },
    DynamicClassConstantNameFetch {
        class_name: Box<EvalExpr>,
        constant: Box<EvalExpr>,
    },
    DynamicClassNameFetch {
        class_name: Box<EvalExpr>,
    },
    Include {
        path: Box<EvalExpr>,
        required: bool,
        once: bool,
    },
    InstanceOf {
        value: Box<EvalExpr>,
        target: EvalInstanceOfTarget,
    },
    LoadVar(String),
    /// `$name = value` in expression position, yielding the assigned value.
    ///
    /// The parser builds this for a simple variable target. Mutating statements keep their
    /// dedicated `EvalStmt` forms; this variant only exists so an assignment can appear inside
    /// a call argument, condition, or return value.
    Assign {
        name: String,
        value: Box<EvalExpr>,
    },
    /// A property read-modify-write yields its computed value without replaying the receiver.
    /// `$GLOBALS[name]`.
    Global(Box<EvalExpr>),
    /// A bare `$GLOBALS`: a copy of the global symbol table.
    GlobalsArray,
    /// The reference cell shared by a variable or array element, for `&` bindings.
    ReferenceOf(Box<EvalExpr>),
    /// The cell a hidden local holds, taken as it is so that a reference stays one.
    ReferenceCell(String),
    /// A write spelled as an expression: statements over hidden locals, then the value
    /// yielded, after which the hidden locals named by `temps` are released.
    Sequence {
        body: Vec<EvalStmt>,
        result: Box<EvalExpr>,
        temps: Vec<String>,
    },
    /// The test guarding an element update through a property. When only `__get()` provides
    /// the property, its value is read into the hidden local `local` and this yields true.
    /// What an assignment to a property yields: the stored value when the property's declared
    /// type converted it, and `value` otherwise.
    AssignedValue {
        target: Box<EvalExpr>,
        value: Box<EvalExpr>,
    },
    OverloadedContainer {
        object: Box<EvalExpr>,
        property: Box<EvalExpr>,
        local: String,
    },
    /// One element fetched by destructuring: a missing array key warns, an `ArrayAccess`
    /// object is asked, and any other source yields null.
    ListElement {
        source: Box<EvalExpr>,
        key: Box<EvalExpr>,
    },
    PropertyCompoundAssign {
        object: Box<EvalExpr>,
        property: Box<EvalExpr>,
        dynamic: bool,
        op: EvalBinOp,
        value: Box<EvalExpr>,
    },
    /// A property increment yields the new value for prefix and the old value for postfix.
    PropertyIncDec {
        object: Box<EvalExpr>,
        property: Box<EvalExpr>,
        dynamic: bool,
        increment: bool,
        prefix: bool,
    },
    Match {
        subject: Box<EvalExpr>,
        arms: Vec<EvalMatchArm>,
        default: Option<Box<EvalExpr>>,
    },
    Clone(Box<EvalExpr>),
    NamespacedCall {
        /// Qualified source spelling, retained if namespace and global lookup both fail.
        name: String,
        fallback_name: String,
        args: Vec<EvalCallArg>,
    },
    NamespacedConstFetch {
        name: String,
        fallback_name: String,
    },
    MethodCall {
        object: Box<EvalExpr>,
        method: String,
        args: Vec<EvalCallArg>,
    },
    NullsafeMethodCall {
        object: Box<EvalExpr>,
        method: String,
        args: Vec<EvalCallArg>,
    },
    NullsafeDynamicMethodCall {
        object: Box<EvalExpr>,
        method: Box<EvalExpr>,
        args: Vec<EvalCallArg>,
    },
    Magic(EvalMagicConst),
    NewObject {
        class_name: String,
        args: Vec<EvalCallArg>,
    },
    NewAnonymousClass {
        class: EvalClass,
        args: Vec<EvalCallArg>,
    },
    StaticMethodCall {
        class_name: String,
        method: String,
        args: Vec<EvalCallArg>,
    },
    StaticPropertyGet {
        class_name: String,
        property: String,
    },
    ClassConstantFetch {
        class_name: String,
        constant: String,
    },
    ClassNameFetch {
        class_name: String,
    },
    NullCoalesce {
        value: Box<EvalExpr>,
        default: Box<EvalExpr>,
    },
    NullsafePropertyGet {
        object: Box<EvalExpr>,
        property: String,
    },
    NullsafeDynamicPropertyGet {
        object: Box<EvalExpr>,
        property: Box<EvalExpr>,
    },
    PropertyGet {
        object: Box<EvalExpr>,
        property: String,
    },
    Print(Box<EvalExpr>),
    Ternary {
        condition: Box<EvalExpr>,
        then_branch: Option<Box<EvalExpr>>,
        else_branch: Box<EvalExpr>,
    },
    Unary {
        op: EvalUnaryOp,
        expr: Box<EvalExpr>,
    },
    Binary {
        op: EvalBinOp,
        left: Box<EvalExpr>,
        right: Box<EvalExpr>,
    },
    /// PHP's `@` operator: the operand runs with only fatal error levels reported.
    ErrorSuppress(Box<EvalExpr>),
    /// `throw` in expression position. It raises its operand and never yields a value.
    Throw(Box<EvalExpr>),
    /// The receiver of a property fetch inside a `const` initializer. PHP evaluates the fetch
    /// only on an enum case, or on `null` behind `?->` when `nullsafe` is set.
    ConstantPropertyReceiver {
        object: Box<EvalExpr>,
        nullsafe: bool,
    },
}

/// The right-hand side accepted by PHP's `instanceof` operator.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum EvalInstanceOfTarget {
    ClassName(String),
    Expr(Box<EvalExpr>),
}

/// One source-order function or method call argument parsed from eval code.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub struct EvalCallArg {
    name: Option<String>,
    spread: bool,
    value: EvalExpr,
    /// Source line of the argument when it is not the call's own line, else 0.
    line: i64,
}

impl EvalCallArg {
    /// Creates a positional call argument from a value expression.
    pub fn positional(value: EvalExpr) -> Self {
        Self {
            name: None,
            spread: false,
            value,
            line: 0,
        }
    }

    /// Creates a named call argument from a parameter name and value expression.
    pub fn named(name: impl Into<String>, value: EvalExpr) -> Self {
        Self {
            name: Some(name.into()),
            spread: false,
            value,
            line: 0,
        }
    }

    /// Creates an unpacking call argument from an array expression.
    pub fn spread(value: EvalExpr) -> Self {
        Self {
            name: None,
            spread: true,
            value,
            line: 0,
        }
    }

    /// Returns this argument reporting diagnostics at `line`.
    pub(crate) const fn at_line(mut self, line: i64) -> Self {
        self.line = line;
        self
    }

    /// Returns the argument's own source line when it differs from the call's.
    pub(crate) const fn line(&self) -> Option<i64> {
        if self.line > 0 { Some(self.line) } else { None }
    }

    /// Returns the source argument name without `$`, if the argument was named.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Returns true when this argument came from `...expr` unpacking syntax.
    pub const fn is_spread(&self) -> bool {
        self.spread
    }

    /// Returns the expression that computes this argument's runtime value.
    pub const fn value(&self) -> &EvalExpr {
        &self.value
    }
}

/// One element in a PHP array literal parsed from an eval fragment.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum EvalArrayElement {
    Value(EvalExpr),
    Reference(EvalExpr),
    KeyValue { key: EvalExpr, value: EvalExpr },
    KeyReference { key: EvalExpr, value: EvalExpr },
}

/// One ordered arm in a PHP `match` expression parsed from an eval fragment.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub struct EvalMatchArm {
    pub patterns: Vec<EvalExpr>,
    pub value: EvalExpr,
}

/// One ordered case arm in a PHP switch parsed from an eval fragment.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub struct EvalSwitchCase {
    pub condition: Option<EvalExpr>,
    pub body: Vec<EvalStmt>,
}

/// Literal syntax supported by the initial EvalIR parser.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum EvalConst {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    /// A literal containing bytes that cannot be stored in a Rust UTF-8 string.
    Bytes(Vec<u8>),
}

/// PHP magic constants supported by runtime eval fragments.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum EvalMagicConst {
    File,
    Dir,
    Line(i64),
    Function,
    Class,
    Method,
    Namespace,
    Trait,
}

/// Binary operations supported by the initial EvalIR parser.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalBinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    BitAnd,
    BitOr,
    BitXor,
    ShiftLeft,
    ShiftRight,
    Concat,
    LogicalAnd,
    LogicalOr,
    LogicalXor,
    LooseEq,
    LooseNotEq,
    StrictEq,
    StrictNotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Spaceship,
}

/// PHP cast targets supported by runtime eval expressions.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalCastType {
    Array,
    Int,
    Float,
    String,
    Bool,
    Object,
}

/// Unary operations supported by the initial EvalIR parser.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalUnaryOp {
    Plus,
    Negate,
    LogicalNot,
    BitNot,
}
