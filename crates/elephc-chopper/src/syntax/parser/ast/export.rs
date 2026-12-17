//! Purpose:
//! Prints an expression back as PHP source the way php-src's `zend_ast_export()` does, for the
//! message `assert()` receives when it is called with one argument.
//!
//! Called from:
//! - `crate::syntax::parser::expr::prefix_complex::parse_function_call_or_callable`, through
//!   [`assert_message`], while the call is parsed.
//!
//! Key details:
//! - php-src builds the message from the parsed AST before compilation, so it normalizes the
//!   source: parentheses follow operator priority, strings take single quotes unless they hold a
//!   control byte, numbers are printed as values (`0x1F` is `31`, floats use `precision` 14 and
//!   keep a `.0`), and `and`/`or` print as `&&`/`||`. The priorities below are php-src's.
//! - The parser runs before any folding or name resolution, so the tree still has the written
//!   shape. Spellings the lexer replaced by a value (`TRUE`, `PHP_EOL`, `M_PI`) are read back
//!   from the call's tokens by source position.
//! - An interpolated string reaches the parser as a concatenation whose operands all carry the
//!   string's own position; such a chain prints as a double-quoted string again.
//! - Two literals joined by `.` print as one literal, as php-src folds them while parsing.

use std::collections::HashMap;

use crate::syntax::lexer::{SpannedToken, Token};
use crate::syntax::names::{Name, NameKind};
use crate::syntax::span::Span;

use super::{
    ArrayEntry, BinOp, CallableTarget, CastType, Expr, ExprKind, InstanceOfTarget, MagicConstant,
    MemberArguments, RuntimeClassMember, RuntimeClassReceiver, RuntimeExpr, RuntimeWrite,
    StaticReceiver, Stmt, StmtKind, TypeExpr,
};

/// php-src's `precision` default, used to print float literals.
const FLOAT_PRECISION: i32 = 14;

/// Returns the message php-src gives `assert()` for its only argument: `assert(<argument>)`.
///
/// `tokens` are the tokens the argument was parsed from; they supply the written spelling of
/// the constants the lexer turned into values. The result is in the parser's literal encoding
/// (raw bytes above ASCII as private-use characters), ready for a `StringLiteral`.
pub fn assert_message(argument: &Expr, tokens: &[SpannedToken]) -> String {
    let mut printer = Printer::new(tokens);
    printer.out.extend_from_slice(b"assert(");
    printer.expr(argument, 0, 0);
    printer.out.push(b')');
    let mut literal = String::with_capacity(printer.out.len());
    for ch in String::from_utf8_lossy(&printer.out).chars() {
        elephc_builtin_contract::string_literal::push_literal_char(ch, &mut literal);
    }
    if std::str::from_utf8(&printer.out).is_err() {
        // Non-UTF-8 bytes come from string literals; keep them byte for byte.
        literal.clear();
        for byte in &printer.out {
            elephc_builtin_contract::string_literal::push_escaped_byte(*byte, &mut literal);
        }
    }
    literal
}

/// The written word of a token that holds a value or keyword, keyed by source position.
struct Word {
    /// Whether a `\` precedes the word (`\PHP_EOL`).
    rooted: bool,
    text: String,
}

/// Accumulates the exported bytes.
struct Printer {
    out: Vec<u8>,
    words: HashMap<(u32, u32), Word>,
}

/// Operand priorities of one binary operator: its own, then its left and right operands'.
struct Priorities {
    own: i32,
    left: i32,
    right: i32,
}

impl Printer {
    /// Indexes the written words of `tokens` by their start position.
    fn new(tokens: &[SpannedToken]) -> Self {
        let mut words = HashMap::new();
        let mut index = 0;
        while index < tokens.len() {
            let (token, metadata) = &tokens[index];
            let key = (metadata.span.line, metadata.span.col);
            if *token == Token::Backslash {
                if let Some((next, next_metadata)) = tokens.get(index + 1) {
                    if let Some(text) = value_word(next, next_metadata) {
                        words.entry(key).or_insert(Word { rooted: true, text });
                    }
                }
            } else if let Some(text) = value_word(token, metadata) {
                words.entry(key).or_insert(Word { rooted: false, text });
            }
            index += 1;
        }
        Self { out: Vec::new(), words }
    }

    /// Appends text.
    fn push(&mut self, text: &str) {
        self.out.extend_from_slice(text.as_bytes());
    }

    /// Appends `indent` levels of four spaces, as `zend_ast_export_indent()` does.
    fn indent(&mut self, indent: usize) {
        for _ in 0..indent {
            self.push("    ");
        }
    }

    /// Returns the written word at an expression's position, when the lexer replaced it.
    fn written_word(&self, span: Span) -> Option<String> {
        self.words.get(&(span.line, span.col)).map(|word| {
            if word.rooted {
                format!("\\{}", word.text)
            } else {
                word.text.clone()
            }
        })
    }

    /// Exports one expression at the priority its context requires (`zend_ast_export_ex`).
    fn expr(&mut self, expr: &Expr, priority: i32, indent: usize) {
        match &expr.kind {
            ExprKind::StringLiteral(value) => {
                if let Some(word) = self.written_word(expr.span) {
                    self.push(&word);
                } else {
                    self.quoted_str(&elephc_builtin_contract::string_literal::literal_bytes(value));
                }
            }
            ExprKind::IntLiteral(value) => {
                let text = self.written_word(expr.span).unwrap_or_else(|| value.to_string());
                self.push(&text);
            }
            ExprKind::FloatLiteral(value) => {
                let text = self.written_word(expr.span).unwrap_or_else(|| float_text(*value));
                self.push(&text);
            }
            ExprKind::BoolLiteral(value) => {
                let text = self
                    .written_word(expr.span)
                    .unwrap_or_else(|| if *value { "true" } else { "false" }.to_string());
                self.push(&text);
            }
            ExprKind::Null => {
                let text = self.written_word(expr.span).unwrap_or_else(|| "null".to_string());
                self.push(&text);
            }
            ExprKind::Variable(name) => self.variable(name),
            ExprKind::This => self.push("$this"),
            ExprKind::Reference(inner) | ExprKind::ArrayReference(inner) => {
                self.push("&");
                self.expr(inner, priority, indent);
            }
            ExprKind::BinaryOp { left, op, right } => self.binary(expr, left, op, right, priority, indent),
            ExprKind::InstanceOf { value, target } => {
                self.expr(value, 0, indent);
                self.push(" instanceof ");
                match target {
                    InstanceOfTarget::Name(name) => self.name(name),
                    InstanceOfTarget::Generic(type_expr) => self.type_expr(type_expr),
                    InstanceOfTarget::Expr(target) => self.expr(target, 0, indent),
                }
            }
            ExprKind::Runtime(runtime) => self.runtime(runtime, priority, indent),
            ExprKind::Negate(inner) => self.prefix("-", inner, priority, indent),
            ExprKind::Not(inner) => self.prefix("!", inner, priority, indent),
            ExprKind::BitNot(inner) => self.prefix("~", inner, priority, indent),
            ExprKind::ErrorSuppress(inner) => self.prefix("@", inner, priority, indent),
            ExprKind::Print(inner) => {
                self.prefix_with("print ", inner, Priorities { own: 60, left: 61, right: 0 }, priority, indent)
            }
            ExprKind::Throw(inner) => {
                self.push("throw ");
                self.expr(inner, priority, indent);
            }
            ExprKind::NullCoalesce { value, default } => self.binary_parts(
                value,
                " ?? ",
                default,
                Priorities { own: 110, left: 111, right: 110 },
                priority,
                indent,
            ),
            ExprKind::Pipe { value, callable } => self.binary_parts(
                value,
                " |> ",
                callable,
                Priorities { own: 183, left: 183, right: 184 },
                priority,
                indent,
            ),
            ExprKind::Assignment { target, value, .. } => self.assignment(expr, target, value, priority, indent),
            ExprKind::PreIncrement(name) => self.incdec_prefix("++", name, priority),
            ExprKind::PreDecrement(name) => self.incdec_prefix("--", name, priority),
            ExprKind::PostIncrement(name) => self.incdec_postfix("++", name, priority),
            ExprKind::PostDecrement(name) => self.incdec_postfix("--", name, priority),
            ExprKind::FunctionCall { name, args } => self.function_call(expr, name, args, priority, indent),
            ExprKind::ArrayLiteral(items) => {
                self.push("[");
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        self.push(", ");
                    }
                    self.array_value(item, indent);
                }
                self.push("]");
            }
            ExprKind::ArrayLiteralAssoc(pairs) => {
                self.push("[");
                for (index, (key, value)) in pairs.iter().enumerate() {
                    if index > 0 {
                        self.push(", ");
                    }
                    // The parser numbers an implicit key at its value's own position.
                    if key.span != value.span {
                        self.expr(key, 80, indent);
                        self.push(" => ");
                    }
                    self.array_value(value, indent);
                }
                self.push("]");
            }
            ExprKind::ArrayLiteralMixed(entries) => {
                self.push("[");
                for (index, entry) in entries.iter().enumerate() {
                    if index > 0 {
                        self.push(", ");
                    }
                    match entry {
                        ArrayEntry::Spread(value) => self.array_value(value, indent),
                        ArrayEntry::Keyed(key, value) => {
                            // Items written before a spread arrive here with their implicit keys
                            // numbered at their value's own position, as in the assoc form.
                            if key.span != value.span {
                                self.expr(key, 80, indent);
                                self.push(" => ");
                            }
                            self.array_value(value, indent);
                        }
                        ArrayEntry::Value(value) => self.expr(value, 80, indent),
                        ArrayEntry::Reference(value) => {
                            self.push("&");
                            self.expr(value, 80, indent);
                        }
                        ArrayEntry::KeyReference(key, value) => {
                            self.expr(key, 80, indent);
                            self.push(" => &");
                            self.expr(value, 80, indent);
                        }
                    }
                }
                self.push("]");
            }
            ExprKind::Match { subject, arms, default } => {
                self.push("match (");
                self.expr(subject, 0, indent);
                self.push(") {\n");
                for (conditions, body) in arms {
                    self.indent(indent + 1);
                    for (index, condition) in conditions.iter().enumerate() {
                        if index > 0 {
                            self.push(", ");
                        }
                        self.expr(condition, 0, indent + 1);
                    }
                    self.push(" => ");
                    self.expr(body, 0, 0);
                    self.push(",\n");
                }
                if let Some(default) = default {
                    self.indent(indent + 1);
                    self.push("default => ");
                    self.expr(default, 0, 0);
                    self.push(",\n");
                }
                self.indent(indent);
                self.push("}");
            }
            ExprKind::ArrayAccess { array, index } => {
                self.expr(array, 260, indent);
                self.push("[");
                self.expr(index, 0, indent);
                self.push("]");
            }
            ExprKind::Ternary { condition, then_expr, else_expr } => {
                if priority > 100 {
                    self.push("(");
                }
                self.expr(condition, 100, indent);
                self.push(" ? ");
                self.expr(then_expr, 101, indent);
                self.push(" : ");
                self.expr(else_expr, 101, indent);
                if priority > 100 {
                    self.push(")");
                }
            }
            ExprKind::ShortTernary { value, default } => {
                if priority > 100 {
                    self.push("(");
                }
                self.expr(value, 100, indent);
                self.push(" ?: ");
                self.expr(default, 101, indent);
                if priority > 100 {
                    self.push(")");
                }
            }
            ExprKind::Cast { target, expr: inner } => {
                let cast = match target {
                    CastType::Int => "(int)",
                    CastType::Float => "(float)",
                    CastType::String => "(string)",
                    CastType::Bool => "(bool)",
                    CastType::Array => "(array)",
                    CastType::Object => "(object)",
                };
                self.prefix(cast, inner, priority, indent);
            }
            ExprKind::Closure {
                params,
                variadic,
                variadic_by_ref,
                variadic_type,
                return_type,
                body,
                is_arrow,
                is_static,
                by_ref_return,
                captures,
                capture_refs,
                ..
            } => {
                if *is_static {
                    self.push("static ");
                }
                self.push(if *is_arrow { "fn" } else { "function " });
                if *by_ref_return {
                    self.push("&");
                }
                self.push("(");
                for (index, (name, type_expr, default, by_ref)) in params.iter().enumerate() {
                    if index > 0 {
                        self.push(", ");
                    }
                    self.param(name, type_expr.as_ref(), default.as_ref(), *by_ref, false, indent);
                }
                if let Some(name) = variadic {
                    if !params.is_empty() {
                        self.push(", ");
                    }
                    self.param(name, variadic_type.as_ref(), None, *variadic_by_ref, true, indent);
                }
                self.push(")");
                if !*is_arrow && !captures.is_empty() {
                    self.push(" use(");
                    for (index, name) in captures.iter().enumerate() {
                        if index > 0 {
                            self.push(", ");
                        }
                        if capture_refs.contains(name) {
                            self.push("&");
                        }
                        self.push("$");
                        self.push(name);
                    }
                    self.push(")");
                }
                if let Some(return_type) = return_type {
                    self.push(": ");
                    self.type_expr(return_type);
                }
                if *is_arrow {
                    self.push(" => ");
                    match body.iter().rev().find_map(|stmt| match &stmt.kind {
                        StmtKind::Return(Some(value)) => Some(value),
                        _ => None,
                    }) {
                        Some(value) => self.expr(value, 0, indent),
                        None => self.push("null"),
                    }
                } else {
                    self.push(" {\n");
                    self.stmts(body, indent + 1);
                    self.indent(indent);
                    self.push("}");
                }
            }
            ExprKind::NamedArg { name, value } => {
                self.push(name);
                self.push(": ");
                self.expr(value, priority, indent);
            }
            ExprKind::IncludeValue { path, once, required } => {
                self.push(match (*required, *once) {
                    (false, true) => "include_once",
                    (false, false) => "include",
                    (true, true) => "require_once",
                    (true, false) => "require",
                });
                self.push("(");
                self.expr(path, 0, indent);
                self.push(")");
            }
            ExprKind::Spread(inner) => {
                self.push("...");
                self.expr(inner, priority, indent);
            }
            ExprKind::ClosureCall { var, args } => {
                self.variable(var);
                self.args(args, indent);
            }
            ExprKind::ExprCall { callee, args } => {
                if matches!(callee.kind, ExprKind::Closure { .. }) {
                    self.push("(");
                    self.expr(callee, 0, indent);
                    self.push(")");
                } else {
                    self.expr(callee, 0, indent);
                }
                self.args(args, indent);
            }
            ExprKind::ConstRef(name) => match self.written_word(expr.span) {
                Some(word) => self.push(&word),
                None => self.name_at(name, expr.span),
            },
            ExprKind::NewObject { class_name, args } => {
                self.push("new ");
                if crate::syntax::parser::is_anonymous_class_name(class_name.as_str()) {
                    self.push("class");
                    if !args.is_empty() {
                        self.args(args, indent);
                    }
                    self.push(" {\n");
                    self.indent(indent);
                    self.push("}");
                } else {
                    self.name(class_name);
                    self.args(args, indent);
                }
            }
            ExprKind::NewGeneric { class_type, args } => {
                self.push("new ");
                self.type_expr(class_type);
                self.args(args, indent);
            }
            ExprKind::NewDynamic { name_expr, args } => {
                self.push("new ");
                self.expr(name_expr, 0, indent);
                self.args(args, indent);
            }
            ExprKind::NewDynamicObject { class_name, args, .. } => {
                self.push("new ");
                self.expr(class_name, 0, indent);
                self.args(args, indent);
            }
            ExprKind::Clone(inner) => {
                self.push("\\clone(");
                self.expr(inner, 20, indent);
                self.push(")");
            }
            ExprKind::PropertyAccess { object, property } => {
                self.expr(object, 0, indent);
                self.push("->");
                self.member_name(property);
            }
            ExprKind::DynamicPropertyAccess { object, property } => {
                self.expr(object, 0, indent);
                self.push("->");
                self.member_expr(property, indent);
            }
            ExprKind::NullsafePropertyAccess { object, property } => {
                self.expr(object, 0, indent);
                self.push("?->");
                self.member_name(property);
            }
            ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
                self.expr(object, 0, indent);
                self.push("?->");
                self.member_expr(property, indent);
            }
            ExprKind::StaticPropertyAccess { receiver, property } => {
                self.receiver(receiver, indent);
                self.push("::$");
                self.member_name(property);
            }
            ExprKind::DynamicStaticPropertyAccess { receiver, property } => {
                self.receiver(receiver, indent);
                self.push("::$");
                self.member_expr(property, indent);
            }
            ExprKind::MethodCall { object, method, args } => {
                self.expr(object, 0, indent);
                self.push("->");
                self.member_name(method);
                self.args(args, indent);
            }
            ExprKind::NullsafeMethodCall { object, method, args } => {
                self.expr(object, 0, indent);
                self.push("?->");
                self.member_name(method);
                self.args(args, indent);
            }
            ExprKind::NullsafeDynamicMethodCall { object, method, args } => {
                self.expr(object, 0, indent);
                self.push("?->");
                self.member_expr(method, indent);
                self.args(args, indent);
            }
            ExprKind::StaticMethodCall { receiver, method, args } => {
                self.receiver(receiver, indent);
                self.push("::");
                self.member_name(method);
                self.args(args, indent);
            }
            ExprKind::FirstClassCallable(target) => {
                match target {
                    CallableTarget::Function(name) => self.name_at(name, expr.span),
                    CallableTarget::StaticMethod { receiver, method } => {
                        self.receiver(receiver, indent);
                        self.push("::");
                        self.member_name(method);
                    }
                    CallableTarget::Method { object, method } => {
                        self.expr(object, 0, indent);
                        self.push("->");
                        self.member_name(method);
                    }
                }
                self.push("(...)");
            }
            ExprKind::PtrCast { target_type, expr: inner } => {
                self.push("ptr_cast<");
                self.push(target_type);
                self.push(">(");
                self.expr(inner, 0, indent);
                self.push(")");
            }
            ExprKind::BufferNew { element_type, len } => {
                self.push("buffer_new<");
                self.type_expr(element_type);
                self.push(">(");
                self.expr(len, 0, indent);
                self.push(")");
            }
            ExprKind::ClassConstant { receiver } => {
                self.receiver(receiver, indent);
                self.push("::class");
            }
            ExprKind::ObjectClassName { object } => {
                self.expr(object, 0, indent);
                self.push("::class");
            }
            ExprKind::ScopedConstantAccess { receiver, name } => {
                self.receiver(receiver, indent);
                self.push("::");
                self.push(name);
            }
            ExprKind::DynamicScopedConstantAccess { receiver, name } => {
                self.expr(receiver, 0, indent);
                self.push("::");
                self.push(name);
            }
            ExprKind::NewScopedObject { receiver, args } => {
                self.push("new ");
                self.receiver(receiver, indent);
                self.args(args, indent);
            }
            ExprKind::MagicConstant(constant) => self.push(match constant {
                MagicConstant::Line => "__LINE__",
                MagicConstant::Dir => "__DIR__",
                MagicConstant::File => "__FILE__",
                MagicConstant::Function => "__FUNCTION__",
                MagicConstant::Class => "__CLASS__",
                MagicConstant::Method => "__METHOD__",
                MagicConstant::Namespace => "__NAMESPACE__",
                MagicConstant::Trait => "__TRAIT__",
            }),
            ExprKind::Yield { key, value } => {
                if priority > 70 {
                    self.push("(");
                }
                self.push("yield ");
                if let Some(value) = value {
                    if let Some(key) = key {
                        self.expr(key, 70, indent);
                        self.push(" => ");
                    }
                    self.expr(value, 70, indent);
                }
                if priority > 70 {
                    self.push(")");
                }
            }
            ExprKind::YieldFrom(inner) => self.prefix_with(
                "yield from ",
                inner,
                Priorities { own: 85, left: 86, right: 0 },
                priority,
                indent,
            ),
        }
    }

    /// Exports an array element value, which php-src prints at priority 80; a spread prints its
    /// operand at the list's priority 20.
    fn array_value(&mut self, value: &Expr, indent: usize) {
        match &value.kind {
            ExprKind::Spread(inner) => {
                self.push("...");
                self.expr(inner, 20, indent);
            }
            ExprKind::Reference(inner) => {
                self.push("&");
                self.expr(inner, 80, indent);
            }
            _ => self.expr(value, 80, indent),
        }
    }

    /// Exports a binary operator, recognizing the shapes the parser desugars into one.
    fn binary(&mut self, expr: &Expr, left: &Expr, op: &BinOp, right: &Expr, priority: i32, indent: usize) {
        if *op == BinOp::Concat {
            if let Some(parts) = interpolated_parts(expr) {
                self.push("\"");
                self.encaps(&parts, indent);
                self.push("\"");
                return;
            }
            if let Some(folded) = folded_concat(expr) {
                self.quoted_str(&folded);
                return;
            }
        }
        // `+$x` is parsed as `0 + $x`, the zero carrying the operand's own position.
        if *op == BinOp::Add
            && matches!(left.kind, ExprKind::IntLiteral(0))
            && left.span == right.span
        {
            self.prefix("+", right, priority, indent);
            return;
        }
        let (text, priorities) = binary_operator(op);
        self.binary_parts(left, text, right, priorities, priority, indent);
    }

    /// Exports `left op right` with php-src's parenthesization.
    fn binary_parts(
        &mut self,
        left: &Expr,
        text: &str,
        right: &Expr,
        priorities: Priorities,
        priority: i32,
        indent: usize,
    ) {
        if priority > priorities.own {
            self.push("(");
        }
        self.expr(left, priorities.left, indent);
        self.push(text);
        self.expr(right, priorities.right, indent);
        if priority > priorities.own {
            self.push(")");
        }
    }

    /// Exports a prefix operator of priority 240 (unary signs, `!`, `~`, `@`, casts).
    fn prefix(&mut self, text: &str, inner: &Expr, priority: i32, indent: usize) {
        self.prefix_with(text, inner, Priorities { own: 240, left: 241, right: 0 }, priority, indent);
    }

    /// Exports a prefix operator with explicit priorities.
    fn prefix_with(&mut self, text: &str, inner: &Expr, priorities: Priorities, priority: i32, indent: usize) {
        if priority > priorities.own {
            self.push("(");
        }
        self.push(text);
        self.expr(inner, priorities.left, indent);
        if priority > priorities.own {
            self.push(")");
        }
    }

    /// Exports `++$x` / `--$x`.
    fn incdec_prefix(&mut self, text: &str, name: &str, priority: i32) {
        if priority > 240 {
            self.push("(");
        }
        self.push(text);
        self.variable(name);
        if priority > 240 {
            self.push(")");
        }
    }

    /// Exports `$x++` / `$x--`.
    fn incdec_postfix(&mut self, text: &str, name: &str, priority: i32) {
        if priority > 240 {
            self.push("(");
        }
        self.variable(name);
        self.push(text);
        if priority > 240 {
            self.push(")");
        }
    }

    /// Exports an assignment, restoring the compound operator the parser expanded.
    fn assignment(&mut self, expr: &Expr, target: &Expr, value: &Expr, priority: i32, indent: usize) {
        let compound = value.span.line == expr.span.line && value.span.col == expr.span.col;
        if compound {
            match &value.kind {
                ExprKind::BinaryOp { left, op, right } if left.as_ref() == target => {
                    let text = match op {
                        BinOp::Add => Some(" += "),
                        BinOp::Sub => Some(" -= "),
                        BinOp::Mul => Some(" *= "),
                        BinOp::Div => Some(" /= "),
                        BinOp::Mod => Some(" %= "),
                        BinOp::ShiftLeft => Some(" <<= "),
                        BinOp::ShiftRight => Some(" >>= "),
                        BinOp::Concat => Some(" .= "),
                        BinOp::BitOr => Some(" |= "),
                        BinOp::BitAnd => Some(" &= "),
                        BinOp::BitXor => Some(" ^= "),
                        BinOp::Pow => Some(" **= "),
                        _ => None,
                    };
                    if let Some(text) = text {
                        self.binary_parts(target, text, right, Priorities { own: 90, left: 91, right: 90 }, priority, indent);
                        return;
                    }
                }
                ExprKind::NullCoalesce { value: left, default } if left.as_ref() == target => {
                    self.binary_parts(target, " ??= ", default, Priorities { own: 90, left: 91, right: 90 }, priority, indent);
                    return;
                }
                _ => {}
            }
        }
        self.binary_parts(target, " = ", value, Priorities { own: 90, left: 91, right: 90 }, priority, indent);
    }

    /// Exports a call to a named function, with php-src's forms for the language constructs.
    fn function_call(&mut self, expr: &Expr, name: &Name, args: &[Expr], priority: i32, indent: usize) {
        let construct = (name.kind == NameKind::Unqualified)
            .then(|| name.as_str().to_ascii_lowercase());
        match construct.as_deref() {
            // php-src splits `isset($a, $b)` into `isset($a) && isset($b)`.
            Some("isset") if args.len() > 1 => {
                if priority > 130 {
                    self.push("(");
                }
                for (index, arg) in args.iter().enumerate() {
                    if index > 0 {
                        self.push(" && ");
                    }
                    self.push("isset(");
                    self.expr(arg, 0, indent);
                    self.push(")");
                }
                if priority > 130 {
                    self.push(")");
                }
            }
            // PHP 8.5 compiles the `clone($x)` form as a call to the global `clone()`.
            Some("clone") => {
                self.push("\\clone");
                self.args(args, indent);
            }
            Some(construct @ ("isset" | "empty" | "eval")) => {
                self.push(construct);
                self.push("(");
                if let Some(arg) = args.first() {
                    self.expr(arg, 0, indent);
                }
                self.push(")");
            }
            _ => {
                self.name_at(name, expr.span);
                // php-src prints an inner `assert()` before compiling it, without the
                // description the parser has already given it.
                let written = if crate::syntax::parser::expr::has_generated_assert_message(name, args) {
                    &args[..1]
                } else {
                    args
                };
                self.args(written, indent);
            }
        }
    }

    /// Exports a parenthesized argument list; php-src prints each argument at priority 20.
    fn args(&mut self, args: &[Expr], indent: usize) {
        self.push("(");
        for (index, arg) in args.iter().enumerate() {
            if index > 0 {
                self.push(", ");
            }
            self.expr(arg, 20, indent);
        }
        self.push(")");
    }

    /// Exports a parameter of a closure.
    fn param(
        &mut self,
        name: &str,
        type_expr: Option<&TypeExpr>,
        default: Option<&Expr>,
        by_ref: bool,
        variadic: bool,
        indent: usize,
    ) {
        if let Some(type_expr) = type_expr {
            self.type_expr(type_expr);
            self.push(" ");
        }
        if by_ref {
            self.push("&");
        }
        if variadic {
            self.push("...");
        }
        self.push("$");
        self.push(name);
        if let Some(default) = default {
            self.push(" = ");
            self.expr(default, 0, indent);
        }
    }

    /// Exports a type declaration.
    fn type_expr(&mut self, type_expr: &TypeExpr) {
        match type_expr {
            TypeExpr::Int => self.push("int"),
            TypeExpr::Float => self.push("float"),
            TypeExpr::Bool => self.push("bool"),
            TypeExpr::False => self.push("false"),
            TypeExpr::Str => self.push("string"),
            TypeExpr::Void => self.push("void"),
            TypeExpr::Never => self.push("never"),
            TypeExpr::Iterable => self.push("iterable"),
            TypeExpr::Array(_) | TypeExpr::AssocArray { .. } => self.push("array"),
            TypeExpr::Ptr(_) => self.push("ptr"),
            TypeExpr::Buffer(_) => self.push("buffer"),
            TypeExpr::Named(name) => self.name(name),
            TypeExpr::GenericClass { name, args } => {
                self.name(name);
                self.push("<");
                for (index, arg) in args.iter().enumerate() {
                    if index > 0 {
                        self.push(", ");
                    }
                    self.type_expr(arg);
                }
                self.push(">");
            }
            TypeExpr::CallableSig { .. } => self.push("callable"),
            TypeExpr::Nullable(inner) => {
                self.push("?");
                self.type_expr(inner);
            }
            TypeExpr::Union(members) => {
                for (index, member) in members.iter().enumerate() {
                    if index > 0 {
                        self.push("|");
                    }
                    if *member == TypeExpr::Void {
                        self.push("null");
                    } else {
                        self.type_expr(member);
                    }
                }
            }
            TypeExpr::Intersection(members) => {
                for (index, member) in members.iter().enumerate() {
                    if index > 0 {
                        self.push("&");
                    }
                    self.type_expr(member);
                }
            }
        }
    }

    /// Exports `$name`, or `${name}` for a name that is not a plain identifier, which php-src
    /// prints raw between the braces (`zend_ast_export_var`).
    fn variable(&mut self, name: &str) {
        self.push("$");
        self.member_name(name);
    }

    /// Exports a property or method name written after `->` or `::`, braced when it is not a
    /// plain identifier.
    fn member_name(&mut self, name: &str) {
        if valid_var_name(name.as_bytes()) {
            self.push(name);
        } else {
            self.push("{");
            self.out.extend_from_slice(&elephc_builtin_contract::string_literal::literal_bytes(name));
            self.push("}");
        }
    }

    /// Exports a computed member name (`$o->$name`, `$o->{$expr}`).
    fn member_expr(&mut self, member: &Expr, indent: usize) {
        match &member.kind {
            ExprKind::StringLiteral(name) => self.member_name(name),
            ExprKind::Variable(_) => self.expr(member, 0, indent),
            _ => {
                self.push("{");
                self.expr(member, 0, indent);
                self.push("}");
            }
        }
    }

    /// Exports the class side of a static access.
    fn receiver(&mut self, receiver: &StaticReceiver, indent: usize) {
        match receiver {
            StaticReceiver::Named(name) => self.name(name),
            StaticReceiver::Generic(type_expr) => self.type_expr(type_expr),
            StaticReceiver::Self_ => self.push("self"),
            StaticReceiver::Static => self.push("static"),
            StaticReceiver::Parent => self.push("parent"),
            StaticReceiver::Dynamic(class) => self.expr(class, 0, indent),
        }
    }

    /// Exports a name as written: `\` for a fully qualified one.
    fn name(&mut self, name: &Name) {
        if name.kind == NameKind::FullyQualified {
            self.push("\\");
        }
        self.push(name.as_str());
    }

    /// Exports a name, restoring `namespace\` for a relative name the parser resolved.
    fn name_at(&mut self, name: &Name, span: Span) {
        if self.words.get(&(span.line, span.col)).is_some_and(|word| word.text == "namespace") {
            let namespace = crate::syntax::parser::current_namespace_parts();
            let local = name.parts.get(namespace.len()..).unwrap_or(&name.parts);
            self.push("namespace\\");
            self.push(&local.join("\\"));
            return;
        }
        self.name(name);
    }

    /// Exports the interpolated parts of a double-quoted string (`zend_ast_export_encaps_list`).
    fn encaps(&mut self, parts: &[&Expr], indent: usize) {
        for (index, part) in parts.iter().enumerate() {
            match &part.kind {
                ExprKind::StringLiteral(value) => {
                    self.qstr(b'"', &elephc_builtin_contract::string_literal::literal_bytes(value))
                }
                ExprKind::Variable(name) if valid_var_name(name.as_bytes()) => {
                    let next_needs_braces = parts.get(index + 1).is_some_and(|next| match &next.kind {
                        ExprKind::StringLiteral(value) => {
                            let bytes = elephc_builtin_contract::string_literal::literal_bytes(value);
                            bytes.first().is_some_and(|byte| *byte == b'[' || valid_var_char(*byte))
                        }
                        _ => false,
                    });
                    if next_needs_braces {
                        self.push("{");
                        self.variable(name);
                        self.push("}");
                    } else {
                        self.variable(name);
                    }
                }
                _ => {
                    self.push("{");
                    self.expr(part, 0, indent);
                    self.push("}");
                }
            }
        }
    }

    /// Exports a string literal: single-quoted, or double-quoted when it holds a control byte
    /// (`zend_ast_export_quoted_str`).
    fn quoted_str(&mut self, bytes: &[u8]) {
        if bytes.iter().any(|byte| *byte < b' ') {
            self.push("\"");
            self.qstr(b'"', bytes);
            self.push("\"");
        } else {
            self.push("'");
            for byte in bytes {
                if *byte == b'\'' || *byte == b'\\' {
                    self.out.push(b'\\');
                }
                self.out.push(*byte);
            }
            self.push("'");
        }
    }

    /// Escapes the bytes of a double-quoted string (`zend_ast_export_qstr`).
    fn qstr(&mut self, quote: u8, bytes: &[u8]) {
        for byte in bytes {
            match *byte {
                b'\n' => self.push("\\n"),
                b'\r' => self.push("\\r"),
                b'\t' => self.push("\\t"),
                0x0c => self.push("\\f"),
                0x0b => self.push("\\v"),
                0x1b => self.push("\\e"),
                control if control < b' ' => {
                    self.push("\\0");
                    self.out.push(b'0' + control / 8);
                    self.out.push(b'0' + control % 8);
                }
                other => {
                    if other == quote || other == b'$' || other == b'\\' {
                        self.out.push(b'\\');
                    }
                    self.out.push(other);
                }
            }
        }
    }

    /// Exports one destructuring pattern of a runtime assignment as written.
    fn destructure_pattern(
        &mut self,
        pattern: &[Option<super::RuntimeDestructureSlot>],
        indent: usize,
    ) {
        self.push("[");
        for (index, slot) in pattern.iter().enumerate() {
            if index > 0 {
                self.push(", ");
            }
            let Some(slot) = slot else { continue; };
            if let Some(key) = &slot.key {
                self.expr(key, 80, indent);
                self.push(" => ");
            }
            match &slot.target {
                super::RuntimeDestructureTarget::Lvalue(target) => self.expr(target, 80, indent),
                super::RuntimeDestructureTarget::Nested(nested) => {
                    self.destructure_pattern(nested, indent)
                }
            }
        }
        self.push("]");
    }

    /// Exports the source forms the runtime-fragment parser keeps for the interpreter.
    fn runtime(&mut self, runtime: &RuntimeExpr, priority: i32, indent: usize) {
        match runtime {
            RuntimeExpr::UnaryPlus(inner) => self.prefix("+", inner, priority, indent),
            RuntimeExpr::VariableVariable(inner) => match &inner.kind {
                ExprKind::Variable(name) => {
                    self.push("$");
                    self.variable(name);
                }
                _ => {
                    self.push("${");
                    self.expr(inner, 0, indent);
                    self.push("}");
                }
            },
            RuntimeExpr::AppendSlot(base) => {
                self.expr(base, 260, indent);
                self.push("[]");
            },
            RuntimeExpr::Destructure { pattern, value } => {
                if priority > 90 {
                    self.push("(");
                }
                self.destructure_pattern(pattern, indent);
                self.push(" = ");
                self.expr(value, 90, indent);
                if priority > 90 {
                    self.push(")");
                }
            }
            RuntimeExpr::ObjectMemberCall { object, member, arguments, nullsafe } => {
                self.expr(object, 0, indent);
                self.push(if *nullsafe { "?->" } else { "->" });
                self.member_expr(member, indent);
                self.member_arguments(arguments, indent);
            }
            RuntimeExpr::StaticMember { class, member } => {
                match class {
                    RuntimeClassReceiver::Named(receiver) => self.receiver(receiver, indent),
                    RuntimeClassReceiver::Computed(class) => self.expr(class, 0, indent),
                }
                self.push("::");
                match member {
                    RuntimeClassMember::ClassName => self.push("class"),
                    RuntimeClassMember::Property(name) => {
                        self.push("$");
                        self.member_name(name);
                    }
                    RuntimeClassMember::ComputedProperty(name) => {
                        self.push("$");
                        self.member_expr(name, indent);
                    }
                    RuntimeClassMember::Constant(name) => self.push(name),
                    RuntimeClassMember::ComputedConstant(name) => {
                        self.push("{");
                        self.expr(name, 0, indent);
                        self.push("}");
                    }
                    RuntimeClassMember::Method { name, arguments } => {
                        self.member_expr(name, indent);
                        self.member_arguments(arguments, indent);
                    }
                    RuntimeClassMember::GenericMethod { method, type_args, arguments } => {
                        self.member_name(method);
                        self.type_args(type_args);
                        self.member_arguments(arguments, indent);
                    }
                }
            }
            RuntimeExpr::GenericFunction { name, type_args, arguments } => {
                self.name(name);
                self.type_args(type_args);
                self.member_arguments(arguments, indent);
            }
            RuntimeExpr::GenericObjectMethod { object, method, type_args, arguments, nullsafe } => {
                self.expr(object, 0, indent);
                self.push(if *nullsafe { "?->" } else { "->" });
                self.member_name(method);
                self.type_args(type_args);
                self.member_arguments(arguments, indent);
            }
            RuntimeExpr::Write { target, operation } => match operation {
                RuntimeWrite::Assign { op, value } => {
                    let text = match op {
                        None => " = ",
                        Some(BinOp::NullCoalesce) => " ??= ",
                        Some(op) => compound_operator(op),
                    };
                    self.binary_parts(target, text, value, Priorities { own: 90, left: 91, right: 90 }, priority, indent);
                }
                RuntimeWrite::Append(value) => {
                    if priority > 90 {
                        self.push("(");
                    }
                    self.expr(target, 260, indent);
                    self.push("[] = ");
                    self.expr(value, 90, indent);
                    if priority > 90 {
                        self.push(")");
                    }
                }
                RuntimeWrite::BindReference(source) => {
                    if priority > 90 {
                        self.push("(");
                    }
                    self.expr(target, 91, indent);
                    self.push(" =& ");
                    self.expr(source, 0, indent);
                    if priority > 90 {
                        self.push(")");
                    }
                }
                RuntimeWrite::NullCoalesce(value) => {
                    self.binary_parts(
                        target,
                        " ??= ",
                        value,
                        Priorities { own: 90, left: 91, right: 90 },
                        priority,
                        indent,
                    );
                }
                RuntimeWrite::IncDec { increment, prefix } => {
                    let text = if *increment { "++" } else { "--" };
                    if priority > 240 {
                        self.push("(");
                    }
                    if *prefix {
                        self.push(text);
                        self.expr(target, 241, indent);
                    } else {
                        self.expr(target, 241, indent);
                        self.push(text);
                    }
                    if priority > 240 {
                        self.push(")");
                    }
                }
            },
        }
    }

    /// Exports `(args)` or `(...)` after a member.
    fn member_arguments(&mut self, arguments: &MemberArguments, indent: usize) {
        match arguments {
            MemberArguments::Call(args) => self.args(args, indent),
            MemberArguments::Callable => self.push("(...)"),
        }
    }

    /// Exports `<T, U>` type arguments.
    fn type_args(&mut self, type_args: &[TypeExpr]) {
        self.push("<");
        for (index, arg) in type_args.iter().enumerate() {
            if index > 0 {
                self.push(", ");
            }
            self.type_expr(arg);
        }
        self.push(">");
    }

    /// Exports a statement list, one statement per line (`zend_ast_export_stmt`).
    fn stmts(&mut self, stmts: &[Stmt], indent: usize) {
        for stmt in stmts {
            if let StmtKind::Synthetic(inner) = &stmt.kind {
                self.stmts(inner, indent);
                continue;
            }
            self.indent(indent);
            let block = self.stmt(stmt, indent);
            if !block {
                self.push(";");
            }
            self.push("\n");
        }
    }

    /// Exports one statement; returns whether it ends in a block, which takes no `;`.
    fn stmt(&mut self, stmt: &Stmt, indent: usize) -> bool {
        match &stmt.kind {
            StmtKind::Echo(value) => {
                self.push("echo ");
                self.expr(value, 0, indent);
            }
            StmtKind::Assign { name, value } => {
                self.variable(name);
                self.push(" = ");
                self.expr(value, 90, indent);
            }
            StmtKind::TypedAssign { name, value, .. } => {
                self.variable(name);
                self.push(" = ");
                self.expr(value, 90, indent);
            }
            StmtKind::ArrayAssign { array, index, value } => {
                self.variable(array);
                self.push("[");
                self.expr(index, 0, indent);
                self.push("] = ");
                self.expr(value, 90, indent);
            }
            StmtKind::NestedArrayAssign { target, value } => {
                self.expr(target, 91, indent);
                self.push(" = ");
                self.expr(value, 90, indent);
            }
            StmtKind::ArrayPush { array, value } => {
                self.variable(array);
                self.push("[] = ");
                self.expr(value, 90, indent);
            }
            StmtKind::PropertyAssign { object, property, value } => {
                self.expr(object, 0, indent);
                self.push("->");
                self.member_name(property);
                self.push(" = ");
                self.expr(value, 90, indent);
            }
            StmtKind::StaticPropertyAssign { receiver, property, value } => {
                self.receiver(receiver, indent);
                self.push("::$");
                self.member_name(property);
                self.push(" = ");
                self.expr(value, 90, indent);
            }
            StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
                self.push("if (");
                self.expr(condition, 0, indent);
                self.push(") {\n");
                self.stmts(then_body, indent + 1);
                for (condition, body) in elseif_clauses {
                    self.indent(indent);
                    self.push("} elseif (");
                    self.expr(condition, 0, indent);
                    self.push(") {\n");
                    self.stmts(body, indent + 1);
                }
                if let Some(body) = else_body {
                    self.indent(indent);
                    self.push("} else {\n");
                    self.stmts(body, indent + 1);
                }
                self.indent(indent);
                self.push("}");
                return true;
            }
            StmtKind::While { condition, body } => {
                self.push("while (");
                self.expr(condition, 0, indent);
                self.push(") {\n");
                self.stmts(body, indent + 1);
                self.indent(indent);
                self.push("}");
                return true;
            }
            StmtKind::DoWhile { body, condition } => {
                self.push("do {\n");
                self.stmts(body, indent + 1);
                self.indent(indent);
                self.push("} while (");
                self.expr(condition, 0, indent);
                self.push(")");
            }
            StmtKind::For { init, condition, update, body } => {
                self.push("for (");
                if let Some(init) = init {
                    self.stmt(init, indent);
                }
                self.push(";");
                if let Some(condition) = condition {
                    self.push(" ");
                    self.expr(condition, 0, indent);
                }
                self.push(";");
                if let Some(update) = update {
                    self.push(" ");
                    self.stmt(update, indent);
                }
                self.push(") {\n");
                self.stmts(body, indent + 1);
                self.indent(indent);
                self.push("}");
                return true;
            }
            StmtKind::Foreach { array, key_var, value_var, value_by_ref, body } => {
                self.push("foreach (");
                self.expr(array, 0, indent);
                self.push(" as ");
                if let Some(key) = key_var {
                    self.variable(key);
                    self.push(" => ");
                }
                if *value_by_ref {
                    self.push("&");
                }
                self.variable(value_var);
                self.push(") {\n");
                self.stmts(body, indent + 1);
                self.indent(indent);
                self.push("}");
                return true;
            }
            StmtKind::Throw(value) => {
                self.push("throw ");
                self.expr(value, 0, indent);
            }
            StmtKind::Break(levels) => {
                self.push("break");
                if *levels > 1 {
                    self.push(&format!(" {levels}"));
                }
            }
            StmtKind::Continue(levels) => {
                self.push("continue");
                if *levels > 1 {
                    self.push(&format!(" {levels}"));
                }
            }
            StmtKind::ExprStmt(value) => self.expr(value, 0, indent),
            StmtKind::Return(value) => {
                self.push("return");
                if let Some(value) = value {
                    self.push(" ");
                    self.expr(value, 0, indent);
                }
            }
            StmtKind::Global { vars } => {
                self.push("global ");
                for (index, name) in vars.iter().enumerate() {
                    if index > 0 {
                        self.push(", ");
                    }
                    self.variable(name);
                }
            }
            StmtKind::StaticVar { name, init } => {
                self.push("static ");
                self.variable(name);
                self.push(" = ");
                self.expr(init, 0, indent);
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                self.push("try {\n");
                self.stmts(try_body, indent + 1);
                for catch in catches {
                    self.indent(indent);
                    self.push("} catch (");
                    for (index, name) in catch.exception_types.iter().enumerate() {
                        if index > 0 {
                            self.push("|");
                        }
                        self.name(name);
                    }
                    if let Some(variable) = &catch.variable {
                        self.push(" ");
                        self.variable(variable);
                    }
                    self.push(") {\n");
                    self.stmts(&catch.body, indent + 1);
                }
                if let Some(body) = finally_body {
                    self.indent(indent);
                    self.push("} finally {\n");
                    self.stmts(body, indent + 1);
                }
                self.indent(indent);
                self.push("}");
                return true;
            }
            _ => self.push("/* ... */"),
        }
        false
    }
}

/// Returns the written word of a token whose value the lexer substituted, when it has one.
///
/// Only keyword-like constants matter: `true`/`false`/`null` in any case and the constants the
/// lexer folds (`PHP_EOL`, `M_PI`, `PHP_INT_MAX`, ...). `namespace` is kept to recognize a
/// relative name the parser resolved.
fn value_word(token: &Token, metadata: &crate::syntax::lexer::TokenMetadata) -> Option<String> {
    match token {
        Token::Identifier(_)
        | Token::Variable(_)
        | Token::StringLiteral(_)
        | Token::IntLiteral(_)
        | Token::FloatLiteral(_) => None,
        Token::Namespace => Some("namespace".to_string()),
        Token::True | Token::False | Token::Null => token.word_spelling(metadata).map(str::to_string),
        _ => {
            let canonical = token.canonical_word_spelling()?;
            let is_constant = canonical
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_');
            is_constant.then(|| token.word_spelling(metadata).unwrap_or(canonical).to_string())
        }
    }
}

/// Returns php-src's spelling and priorities for a binary operator.
fn binary_operator(op: &BinOp) -> (&'static str, Priorities) {
    let (text, own, left, right) = match op {
        BinOp::Add => (" + ", 200, 200, 201),
        BinOp::Sub => (" - ", 200, 200, 201),
        BinOp::Mul => (" * ", 210, 210, 211),
        BinOp::Div => (" / ", 210, 210, 211),
        BinOp::Mod => (" % ", 210, 210, 211),
        BinOp::ShiftLeft => (" << ", 190, 190, 191),
        BinOp::ShiftRight => (" >> ", 190, 190, 191),
        BinOp::Concat => (" . ", 185, 185, 186),
        BinOp::BitOr => (" | ", 140, 140, 141),
        BinOp::BitAnd => (" & ", 160, 160, 161),
        BinOp::BitXor => (" ^ ", 150, 150, 151),
        BinOp::StrictEq => (" === ", 170, 171, 171),
        BinOp::StrictNotEq => (" !== ", 170, 171, 171),
        BinOp::Eq => (" == ", 170, 171, 171),
        BinOp::NotEq => (" != ", 170, 171, 171),
        BinOp::Lt => (" < ", 180, 181, 181),
        BinOp::LtEq => (" <= ", 180, 181, 181),
        BinOp::Gt => (" > ", 180, 181, 181),
        BinOp::GtEq => (" >= ", 180, 181, 181),
        BinOp::Spaceship => (" <=> ", 180, 181, 181),
        BinOp::Pow => (" ** ", 250, 251, 250),
        BinOp::Xor => (" xor ", 40, 40, 41),
        BinOp::And => (" && ", 130, 130, 131),
        BinOp::Or => (" || ", 120, 120, 121),
        BinOp::NullCoalesce => (" ?? ", 110, 111, 110),
    };
    (text, Priorities { own, left, right })
}

/// Returns the compound assignment spelling of a binary operator.
fn compound_operator(op: &BinOp) -> &'static str {
    match op {
        BinOp::Add => " += ",
        BinOp::Sub => " -= ",
        BinOp::Mul => " *= ",
        BinOp::Div => " /= ",
        BinOp::Mod => " %= ",
        BinOp::ShiftLeft => " <<= ",
        BinOp::ShiftRight => " >>= ",
        BinOp::Concat => " .= ",
        BinOp::BitOr => " |= ",
        BinOp::BitAnd => " &= ",
        BinOp::BitXor => " ^= ",
        BinOp::Pow => " **= ",
        _ => " = ",
    }
}

/// Returns the parts of a concatenation the lexer built from an interpolated string.
///
/// Every token of such a string carries the string's position, so every operand of the chain
/// does too; two operands written in source never share one. The leading empty literal the lexer
/// inserts is dropped.
fn interpolated_parts(expr: &Expr) -> Option<Vec<&Expr>> {
    let mut parts = Vec::new();
    collect_concat(expr, &mut parts);
    if parts.len() < 2 || parts.iter().any(|part| part.span != expr.span) {
        return None;
    }
    if matches!(&parts[0].kind, ExprKind::StringLiteral(value) if value.is_empty()) {
        parts.remove(0);
    }
    Some(parts)
}

/// Flattens a left-leaning concatenation into its operands, in order.
fn collect_concat<'a>(expr: &'a Expr, parts: &mut Vec<&'a Expr>) {
    match &expr.kind {
        ExprKind::BinaryOp { left, op: BinOp::Concat, right } if left.span == expr.span => {
            collect_concat(left, parts);
            parts.push(right);
        }
        _ => parts.push(expr),
    }
}

/// Folds `literal . literal` the way php-src's parser does (`zend_ast_create_concat_op`),
/// returning the joined bytes when both operands are literal values.
fn folded_concat(expr: &Expr) -> Option<Vec<u8>> {
    let ExprKind::BinaryOp { left, op: BinOp::Concat, right } = &expr.kind else {
        return literal_value_bytes(expr);
    };
    if interpolated_parts(expr).is_some() {
        return None;
    }
    let mut bytes = folded_concat(left)?;
    bytes.extend(literal_value_bytes(right)?);
    Some(bytes)
}

/// Returns the string form of a literal value the parser folds into a concatenation.
fn literal_value_bytes(expr: &Expr) -> Option<Vec<u8>> {
    match &expr.kind {
        ExprKind::StringLiteral(value) => Some(elephc_builtin_contract::string_literal::literal_bytes(value)),
        ExprKind::IntLiteral(value) => Some(value.to_string().into_bytes()),
        ExprKind::FloatLiteral(value) => Some(php_gcvt(*value).into_bytes()),
        _ => None,
    }
}

/// Prints a float literal as php-src does: `precision` 14, `.0` on an integral value.
fn float_text(value: f64) -> String {
    let mut text = php_gcvt(value);
    if value.is_finite() && !text.contains(['.', 'e', 'E']) {
        text.push_str(".0");
    }
    text
}

/// `zend_gcvt()` with php-src's default `precision` of 14 significant digits.
fn php_gcvt(value: f64) -> String {
    if value.is_nan() {
        return "NAN".to_string();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-INF" } else { "INF" }.to_string();
    }
    let (digits, decpt) = if value == 0.0 {
        ("0".to_string(), 1)
    } else {
        let text = format!("{:.*e}", (FLOAT_PRECISION - 1) as usize, value.abs());
        let (mantissa, exponent) = text.split_once('e').expect("exponent form");
        let exponent: i32 = exponent.parse().expect("exponent");
        let mut digits: String = mantissa.chars().filter(|c| *c != '.').collect();
        while digits.len() > 1 && digits.ends_with('0') {
            digits.pop();
        }
        (digits, exponent + 1)
    };
    let mut out = String::new();
    if value.is_sign_negative() {
        out.push('-');
    }
    let digits = digits.as_bytes();
    if if decpt < 0 { decpt < -3 } else { decpt > FLOAT_PRECISION } {
        let exponent = decpt - 1;
        out.push(digits[0] as char);
        out.push('.');
        if digits.len() == 1 {
            out.push('0');
        } else {
            out.push_str(std::str::from_utf8(&digits[1..]).expect("ascii digits"));
        }
        out.push('E');
        out.push(if exponent < 0 { '-' } else { '+' });
        out.push_str(&exponent.abs().to_string());
    } else if decpt <= 0 {
        out.push_str("0.");
        for _ in decpt..0 {
            out.push('0');
        }
        out.push_str(std::str::from_utf8(digits).expect("ascii digits"));
    } else {
        let decpt = decpt as usize;
        for index in 0..decpt {
            out.push(digits.get(index).map_or('0', |digit| *digit as char));
        }
        if digits.len() > decpt {
            out.push('.');
            out.push_str(std::str::from_utf8(&digits[decpt..]).expect("ascii digits"));
        }
    }
    out
}

/// `zend_ast_valid_var_char()`: a byte that can continue a variable name.
fn valid_var_char(byte: u8) -> bool {
    byte == b'_' || byte >= 127 || byte.is_ascii_alphanumeric()
}

/// `zend_ast_valid_var_name()`: a name that prints without braces.
fn valid_var_name(name: &[u8]) -> bool {
    match name.split_first() {
        Some((first, rest)) => {
            (*first == b'_' || *first >= 127 || first.is_ascii_alphabetic())
                && rest.iter().all(|byte| valid_var_char(*byte))
        }
        None => false,
    }
}

#[cfg(test)]
mod tests;
