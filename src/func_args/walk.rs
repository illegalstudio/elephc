//! Purpose:
//! Walks the whole AST in place, rewriting `func_num_args()`, `func_get_args()` and
//! `func_get_arg()` inside every function scope that supports them and adding that scope's
//! hidden `mixed ...$__elephc_func_args` parameter when the source has no variadic tail.
//!
//! Called from:
//! - `crate::func_args::desugar()`.
//!
//! Key details:
//! - Function scopes nest: a closure declared inside a function has its own argument frame,
//!   so `Rewriter::scope` is saved and restored around every function-like node instead of
//!   being inherited.
//! - A source variadic is copied into an internal positional-only snapshot before user code.
//!   String-keyed named variadic entries are excluded because PHP omits them from `func_*`.
//! - Children are rewritten before their parent node, so `func_get_arg(func_num_args() - 1)`
//!   lowers the inner call first and the outer call sees a plain expression.
//! - The statement and expression matches are exhaustive (no wildcard arm). A new AST node
//!   must be handled here explicitly; a missed one would silently leave an introspection
//!   call unrewritten, and the checker would then report it as an undefined function.
//! - Parameter defaults, class constant initialisers, property defaults and enum case
//!   values are PHP constant expressions and cannot contain a function call, so they carry
//!   no introspection call to rewrite and are not walked.
//! - The same walk also answers `program_uses_backtrace()`, the gate that decides whether
//!   every frame keeps its hidden argument snapshot. That gate must never under-approximate:
//!   `crate::codegen::frame::module_uses_backtrace()` independently enables backtraces for
//!   any program carrying the eval bridge, and a frame lowered without the snapshot would
//!   then report missing or stale arguments. It therefore also fires on `eval()`, on a
//!   first-class callable naming a backtrace builtin, and on any string literal spelling one,
//!   which conservatively covers literal `call_user_func*` and string-variable callables.
//!   A surviving dynamic `include`/`require` is deliberately not a trigger: it lowers to a
//!   runtime stub that cannot execute PHP source, so it can reach no new frame.

use std::collections::HashSet;

use crate::fast_hash::{FastMap as HashMap, FastSet as FastHashSet};

use crate::errors::CompileError;
use crate::names::{php_symbol_key, Name, NameKind};
use crate::parser::ast::{
    AttributeGroup, CallableTarget, ClassMethod, Expr, ExprKind, InstanceOfTarget, Stmt, StmtKind,
    TypeExpr,
};

use super::{
    build, IntrospectionCall, HIDDEN_ARGC_PARAM, HIDDEN_ARGS_PARAM, SNAPSHOT_KEY_LOCAL,
    SNAPSHOT_VALUE_LOCAL,
};

/// The argument frame of the function-like scope currently being walked.
struct Scope {
    /// Declared regular parameters, in declaration order, without the leading `$`.
    param_names: Vec<String>,
    /// The first declared parameter that carries a default value, if any.
    optional_param: Option<String>,
    /// The variadic parameter the source function declares itself, if any. Its original
    /// tail can reconstruct surplus arguments without adding a second ABI parameter.
    source_variadic: Option<String>,
    /// Set once an introspection call was rewritten in this scope, which is what makes the
    /// hidden variadic parameter necessary.
    used: bool,
}

/// In-place AST rewriter for the three argument-introspection constructs.
pub(super) struct Rewriter {
    scope: Option<Scope>,
    errors: Vec<CompileError>,
    capture_all_frames: bool,
    rewrite_introspection: bool,
    saw_backtrace: bool,
    /// Virtual methods, per owner, that whole-program frame capture must leave on their source
    /// signature because their family holds a source-variadic member.
    capture_opt_outs: HashMap<String, FastHashSet<(String, bool)>>,
    /// Set by `walk_methods` for the one method scope it is about to enter.
    next_scope_opts_out_of_capture: bool,
    /// Set for the one scope about to be walked when its ABI may carry the count-only argc.
    next_scope_count_only: bool,
    /// Local names of functions that belong to a conditional variant group: one call convention
    /// serves every variant, so none of them may take the count-only argc.
    variant_function_names: HashSet<String>,
    /// True for the backtrace detector, which must not walk compiler-injected prelude bodies.
    detect_only: bool,
    /// True inside a class-like member body, where `forward_static_call()` has a class scope:
    /// a method, or a closure created in one. A function declared in a method body has none.
    class_scope: bool,
    /// Keys of the user functions named `forward_static_call*` the program declares in a
    /// namespace, which a call spelled like the builtin resolves to.
    declared_forwarders: HashSet<String>,
}

impl Rewriter {
    /// Creates a rewriter positioned at top level with the requested frame-capture mode.
    pub(super) fn new(capture_all_frames: bool, rewrite_introspection: bool) -> Self {
        Self {
            scope: None,
            errors: Vec::new(),
            capture_all_frames,
            rewrite_introspection,
            saw_backtrace: false,
            capture_opt_outs: HashMap::default(),
            next_scope_opts_out_of_capture: false,
            next_scope_count_only: false,
            variant_function_names: HashSet::default(),
            detect_only: false,
            class_scope: false,
            declared_forwarders: HashSet::new(),
        }
    }

    /// Records the user functions named `forward_static_call*` the program declares.
    pub(super) fn with_declared_forwarders(mut self, declared_forwarders: HashSet<String>) -> Self {
        self.declared_forwarders = declared_forwarders;
        self
    }

    /// Creates the read-only backtrace detector used before the rewrite pass.
    pub(super) fn new_detector() -> Self {
        Self {
            detect_only: true,
            ..Self::new(false, false)
        }
    }

    /// Installs the method families that frame capture must skip (see `method_families`).
    pub(super) fn set_capture_opt_outs(&mut self, opt_outs: HashMap<String, FastHashSet<(String, bool)>>) {
        self.capture_opt_outs = opt_outs;
    }

    /// Records the local names of every function that belongs to a variant group, so the walk
    /// leaves their shared call convention without the count-only argc (a narrower variant
    /// called through the widest variant's convention would read a surplus argument as its count).
    ///
    /// Two sources: the include-loaded groups the resolver already built, and a name declared
    /// more than once in the program (each conditional declaration is a variant the later
    /// conditional-binding pass groups).
    pub(super) fn set_variant_function_names(&mut self, program: &[Stmt]) {
        fn collect(
            stmts: &[Stmt],
            seen: &mut HashSet<String>,
            variants: &mut HashSet<String>,
        ) {
            for stmt in stmts {
                match &stmt.kind {
                    StmtKind::FunctionVariantGroup { variants: names, .. } => {
                        for variant in names {
                            let local = variant.rsplit('\\').next().unwrap_or(variant);
                            variants.insert(local.to_string());
                        }
                    }
                    StmtKind::FunctionDecl { name, .. } => {
                        if !seen.insert(name.clone()) {
                            variants.insert(name.clone());
                        }
                    }
                    kind => {
                        for (body, _) in crate::conditional_functions::child_bodies(kind, false) {
                            collect(body, seen, variants);
                        }
                    }
                }
            }
        }
        let mut seen = HashSet::default();
        let mut variants = HashSet::default();
        collect(program, &mut seen, &mut variants);
        self.variant_function_names = variants;
    }

    /// Consumes the rewriter and returns every diagnostic collected during the walk.
    pub(super) fn into_errors(self) -> Vec<CompileError> {
        self.errors
    }

    /// Rewrites every statement in a body.
    pub(super) fn walk_stmts(&mut self, stmts: &mut [Stmt]) {
        for stmt in stmts.iter_mut() {
            self.walk_stmt(stmt);
        }
    }

    /// Rewrites one statement, recursing into every nested statement and expression.
    fn walk_stmt(&mut self, stmt: &mut Stmt) {
        if self.detect_only
            && stmt.source_mode == crate::source::SourceMode::Internal
            && matches!(
                stmt.kind,
                StmtKind::FunctionDecl { .. }
                    | StmtKind::ClassDecl { .. }
                    | StmtKind::EnumDecl { .. }
                    | StmtKind::TraitDecl { .. }
                    | StmtKind::InterfaceDecl { .. }
            )
        {
            return;
        }
        match &mut stmt.kind {
            // Statements with no expression and no nested body.
            StmtKind::Break(_)
            | StmtKind::Continue(_)
            | StmtKind::Goto(_)
            | StmtKind::GotoLabel(_)
            | StmtKind::IncludeOnceMark { .. }
            | StmtKind::NamespaceDecl { .. }
            | StmtKind::UseDecl { .. }
            | StmtKind::FunctionVariantGroup { .. }
            | StmtKind::FunctionVariantMark { .. }
            | StmtKind::Global { .. }
            | StmtKind::PackedClassDecl { .. }
            | StmtKind::ExternFunctionDecl { .. }
            | StmtKind::ExternClassDecl { .. }
            | StmtKind::ClassLikeActivate { .. }
            | StmtKind::ExternGlobalDecl { .. } => {}

            StmtKind::Echo(expr)
            | StmtKind::Throw(expr)
            | StmtKind::ExprStmt(expr)
            | StmtKind::Assign { value: expr, .. }
            | StmtKind::RefAssign { source: expr, .. }
            | StmtKind::TypedAssign { value: expr, .. }
            | StmtKind::ArrayPush { value: expr, .. }
            | StmtKind::ConstDecl { value: expr, .. }
            | StmtKind::ListUnpack { value: expr, .. }
            | StmtKind::StaticVar { init: expr, .. }
            | StmtKind::Include { path: expr, .. } => self.walk_expr(expr),

            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.walk_expr(value);
                }
            }
            StmtKind::ArrayAssign { index, value, .. } => {
                self.walk_expr(index);
                self.walk_expr(value);
            }
            StmtKind::NestedArrayAssign { target, value } => {
                self.walk_expr(target);
                self.walk_expr(value);
            }
            StmtKind::PropertyAssign { object, value, .. }
            | StmtKind::PropertyRefAssign { object, source: value, .. }
            | StmtKind::PropertyArrayPush { object, value, .. } => {
                self.walk_expr(object);
                self.walk_expr(value);
            }
            StmtKind::PropertyArrayAssign {
                object,
                index,
                value,
                ..
            } => {
                self.walk_expr(object);
                self.walk_expr(index);
                self.walk_expr(value);
            }
            StmtKind::StaticPropertyAssign { value, .. }
            | StmtKind::StaticPropertyArrayPush { value, .. } => self.walk_expr(value),
            StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
                self.walk_expr(index);
                self.walk_expr(value);
            }
            StmtKind::StaticPropertyElementRefAssign { index, source, .. } => {
                self.walk_expr(index);
                self.walk_expr(source);
            }
            StmtKind::DynamicStaticPropertyWrite {
                property,
                index,
                value,
                ..
            } => {
                self.walk_expr(property);
                if let Some(index) = index {
                    self.walk_expr(index);
                }
                self.walk_expr(value);
            }
            StmtKind::If {
                condition,
                then_body,
                elseif_clauses,
                else_body,
            } => {
                self.walk_expr(condition);
                self.walk_stmts(then_body);
                for (condition, body) in elseif_clauses.iter_mut() {
                    self.walk_expr(condition);
                    self.walk_stmts(body);
                }
                if let Some(body) = else_body {
                    self.walk_stmts(body);
                }
            }
            StmtKind::IfDef {
                then_body,
                else_body,
                ..
            } => {
                self.walk_stmts(then_body);
                if let Some(body) = else_body {
                    self.walk_stmts(body);
                }
            }
            StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
                self.walk_expr(condition);
                self.walk_stmts(body);
            }
            StmtKind::For {
                init,
                condition,
                update,
                body,
            } => {
                if let Some(init) = init {
                    self.walk_stmt(init);
                }
                if let Some(condition) = condition {
                    self.walk_expr(condition);
                }
                if let Some(update) = update {
                    self.walk_stmt(update);
                }
                self.walk_stmts(body);
            }
            StmtKind::Foreach { array, body, .. } => {
                self.walk_expr(array);
                self.walk_stmts(body);
            }
            StmtKind::Switch {
                subject,
                cases,
                default,
            } => {
                self.walk_expr(subject);
                for (conditions, body) in cases.iter_mut() {
                    self.walk_exprs(conditions);
                    self.walk_stmts(body);
                }
                if let Some(body) = default {
                    self.walk_stmts(body);
                }
            }
            StmtKind::Try {
                try_body,
                catches,
                finally_body,
            } => {
                self.walk_stmts(try_body);
                for catch in catches.iter_mut() {
                    self.walk_stmts(&mut catch.body);
                }
                if let Some(body) = finally_body {
                    self.walk_stmts(body);
                }
            }
            StmtKind::Synthetic(body)
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. } => self.walk_stmts(body),
            StmtKind::FunctionDecl {
                name,
                params,
                param_attributes,
                variadic,
                variadic_type,
                body,
                ..
            } => {
                let label = format!("function '{}'", name);
                let outer = std::mem::replace(&mut self.class_scope, false);
                // The compiler's own Throwable-string helpers read `getTrace()` on every program
                // (they are injected unconditionally), so their calls say nothing about whether
                // the user's program inspects traces. Counting them switched whole-program frame
                // capture on everywhere and appended the hidden variadic to every closure.
                let compiler_helper = crate::throwable_string_prelude::FUNCTIONS
                    .contains(&name.as_str());
                let saw_before = self.saw_backtrace;
                // A compiler-internal helper is called by synthesized wrappers with the arguments
                // they hold, never with a source argument count.
                self.next_scope_count_only = !self.detect_only
                    && !name.starts_with("__elephc_")
                    && !self.variant_function_names.contains(name.as_str());
                self.walk_function_scope(
                    label,
                    params,
                    Some(param_attributes),
                    variadic,
                    variadic_type,
                    body,
                );
                self.class_scope = outer;
                if compiler_helper {
                    self.saw_backtrace = saw_before;
                }
            }
            StmtKind::ClassDecl {
                name,
                methods,
                constants,
                properties,
                ..
            }
            | StmtKind::TraitDecl {
                name,
                methods,
                constants,
                properties,
                ..
            }
            | StmtKind::InterfaceDecl {
                name,
                methods,
                constants,
                properties,
                ..
            } => {
                let _ = (constants, properties);
                self.walk_methods(name, methods);
            }
            StmtKind::EnumDecl { name, methods, .. } => self.walk_methods(name, methods),
        }
    }

    /// Rewrites every method body of a class, trait, interface or enum. Each method is its
    /// own argument frame.
    fn walk_methods(&mut self, owner: &str, methods: &mut [ClassMethod]) {
        let outer = std::mem::replace(&mut self.class_scope, true);
        for method in methods.iter_mut() {
            let label = format!("method '{}::{}'", owner, method.name);
            self.next_scope_opts_out_of_capture = method.visibility
                != crate::parser::ast::Visibility::Private
                && self.capture_opt_outs.get(owner).is_some_and(|set| {
                    set.contains(&(crate::names::php_symbol_key(&method.name), method.is_static))
                });
            // A constructor or a private method belongs to no virtual family, so its ABI can
            // carry the count alone; every other method keeps the family's shared signature.
            self.next_scope_count_only = !self.detect_only
                && (method.visibility == crate::parser::ast::Visibility::Private
                    || crate::names::php_symbol_key(&method.name) == "__construct");
            let ClassMethod {
                params,
                param_attributes,
                variadic,
                variadic_type,
                body,
                ..
            } = method;
            self.walk_function_scope(
                label,
                params,
                Some(param_attributes),
                variadic,
                variadic_type,
                body,
            );
        }
        self.class_scope = outer;
    }

    /// Walks a function-like body in its own argument frame and installs its argument snapshot.
    ///
    /// `param_attributes` is `None` for closures, whose AST node carries no per-parameter
    /// attribute list; for every other scope it is kept aligned with `params` plus the one
    /// trailing entry the variadic parameter owns.
    fn walk_function_scope(
        &mut self,
        _label: String,
        params: &mut Vec<(String, Option<TypeExpr>, Option<Expr>, bool)>,
        param_attributes: Option<&mut Vec<Vec<AttributeGroup>>>,
        variadic: &mut Option<String>,
        variadic_type: &mut Option<TypeExpr>,
        body: &mut Vec<Stmt>,
    ) {
        // Consumed here so closures nested in the method body capture frames as usual.
        let opts_out = std::mem::take(&mut self.next_scope_opts_out_of_capture);
        let count_only_scope = std::mem::take(&mut self.next_scope_count_only);
        let scope = Scope {
            param_names: params.iter().map(|(name, ..)| name.clone()).collect(),
            optional_param: params
                .iter()
                .find(|(_, _, default, _)| default.is_some())
                .map(|(name, ..)| name.clone()),
            // Compiler-provided collectors already contain the passed-count metadata.
            // They must not be snapshotted again as a PHP-declared variadic tail.
            source_variadic: variadic.clone().filter(|name| name != HIDDEN_ARGS_PARAM),
            // A generator's parameters, `$this` included, live in the coroutine's fixed start
            // slots, and the snapshot collector would take one more: Symfony's six-parameter
            // `FileLoader::glob()` generator overflowed them only because a backtrace call
            // elsewhere asked for every frame's arguments. Such a frame keeps its source
            // signature; an explicit `func_get_args()` in it still sets `used` below.
            // A frame with an OPTIONAL BY-REFERENCE parameter always keeps the passed-argument
            // count: an omitted one holds a default cell the caller created, which an exception
            // trace must not list (php lists only the arguments passed), or the objects the
            // callee stored through it outlive the unwind until the exception dies.
            used: (self.capture_all_frames
                || (!self.detect_only
                    && params.iter().any(|(_, _, default, by_ref)| *by_ref && default.is_some())))
                && !opts_out
                && !(params.len() + 2
                    > crate::codegen_support::runtime::GENERATOR_START_ARGS_MAX as usize
                    && crate::types::checker::yield_validation::body_contains_yield(body)),
        };
        let outer = self.scope.replace(scope);
        self.walk_stmts(body);
        let scope = std::mem::replace(&mut self.scope, outer)
            .expect("function scope was installed before walking the body");
        if !scope.used {
            // A frame no introspection reads still lists its arguments in an exception trace,
            // and php lists only the ones passed: a scope with an optional parameter and no
            // variadic carries the caller's static argument count, nothing else. Generators
            // keep their fixed start slots, and a frame in a family that opted out keeps its
            // source ABI.
            if count_only_scope
                && !opts_out
                && variadic.is_none()
                && scope.optional_param.is_some()
                && !params.iter().any(|(name, ..)| name == HIDDEN_ARGC_PARAM)
                && !crate::types::checker::yield_validation::body_contains_yield(body)
            {
                let span = body
                    .first()
                    .map(|statement| statement.span)
                    .unwrap_or_else(crate::span::Span::dummy);
                let attribute_index = params.len();
                params.push((
                    HIDDEN_ARGC_PARAM.to_string(),
                    Some(TypeExpr::Int),
                    // An entry that does not pass the count (a runtime caller) reads as unknown.
                    Some(Expr::new(ExprKind::IntLiteral(-1), span)),
                    false,
                ));
                if let Some(param_attributes) = param_attributes {
                    if param_attributes.len() >= attribute_index {
                        param_attributes.insert(attribute_index, Vec::new());
                    }
                }
            }
            return;
        }
        if let Some(source_variadic) = scope.source_variadic {
            let count_metadata = scope.optional_param.is_some();
            let span = body
                .first()
                .map(|statement| statement.span)
                .unwrap_or_else(crate::span::Span::dummy);
            let snapshot = source_variadic_snapshot(&source_variadic, count_metadata, span);
            body.splice(0..0, snapshot);
            if count_metadata {
                let attribute_index = params.len();
                params.push((
                    HIDDEN_ARGC_PARAM.to_string(),
                    Some(TypeExpr::Int),
                    Some(Expr::new(ExprKind::IntLiteral(0), span)),
                    false,
                ));
                if let Some(param_attributes) = param_attributes {
                    param_attributes.insert(attribute_index, Vec::new());
                }
            }
            return;
        }
        *variadic = Some(HIDDEN_ARGS_PARAM.to_string());
        *variadic_type = Some(TypeExpr::Named(Name::unqualified("mixed")));
        if let Some(param_attributes) = param_attributes {
            if param_attributes.len() == params.len() {
                param_attributes.push(Vec::new());
            }
        }
    }

    /// Rewrites a list of expressions in source order.
    fn walk_exprs(&mut self, exprs: &mut [Expr]) {
        for expr in exprs.iter_mut() {
            self.walk_expr(expr);
        }
    }

    /// Rewrites one expression: children first, then the node itself when it is one of the
    /// three introspection calls.
    fn walk_expr(&mut self, expr: &mut Expr) {
        match &mut expr.kind {
            ExprKind::Runtime(runtime) => {
                for value in runtime.exprs_mut() {
                    self.walk_expr(value);
                }
            },
            ExprKind::Reference(inner) => self.walk_expr(inner),
            // A string literal is the only leaf that can name a callable, and every
            // dynamic backtrace form (literal `call_user_func*`, a callable held in a
            // variable, a callable array entry) spells the name through one.
            ExprKind::StringLiteral(literal) => {
                if string_literal_names_backtrace(literal) {
                    self.saw_backtrace = true;
                }
            }

            // Leaves and identifier-only forms.
            ExprKind::IntLiteral(_)
            | ExprKind::FloatLiteral(_)
            | ExprKind::BoolLiteral(_)
            | ExprKind::Null
            | ExprKind::This
            | ExprKind::Variable(_)
            | ExprKind::PreIncrement(_)
            | ExprKind::PostIncrement(_)
            | ExprKind::PreDecrement(_)
            | ExprKind::PostDecrement(_)
            | ExprKind::ConstRef(_)
            | ExprKind::MagicConstant(_)
            | ExprKind::StaticPropertyAccess { .. }
            | ExprKind::ClassConstant { .. }
            | ExprKind::ScopedConstantAccess { .. } => {}

            ExprKind::DynamicStaticPropertyAccess { property, .. } => self.walk_expr(property),
            ExprKind::DynamicScopedConstantAccess { receiver, .. } => self.walk_expr(receiver),

            ExprKind::Negate(inner)
            | ExprKind::ArrayReference(inner)
            | ExprKind::Not(inner)
            | ExprKind::BitNot(inner)
            | ExprKind::Throw(inner)
            | ExprKind::Clone(inner)
            | ExprKind::ErrorSuppress(inner)
            | ExprKind::Print(inner)
            | ExprKind::Spread(inner)
            | ExprKind::YieldFrom(inner)
            | ExprKind::Cast { expr: inner, .. }
            | ExprKind::PtrCast { expr: inner, .. }
            | ExprKind::ObjectClassName { object: inner }
            | ExprKind::PropertyAccess { object: inner, .. }
            | ExprKind::NullsafePropertyAccess { object: inner, .. }
            | ExprKind::NamedArg { value: inner, .. } => self.walk_expr(inner),

            ExprKind::BinaryOp { left, right, .. } => {
                self.walk_expr(left);
                self.walk_expr(right);
            }
            ExprKind::NullCoalesce { value, default }
            | ExprKind::ShortTernary { value, default } => {
                self.walk_expr(value);
                self.walk_expr(default);
            }
            ExprKind::Pipe { value, callable } => {
                self.walk_expr(value);
                self.walk_expr(callable);
            }
            ExprKind::InstanceOf { value, target } => {
                self.walk_expr(value);
                if let InstanceOfTarget::Expr(target) = target {
                    self.walk_expr(target);
                }
            }
            ExprKind::Assignment {
                target,
                value,
                result_target,
                prelude,
                ..
            } => {
                self.walk_stmts(prelude);
                self.walk_expr(target);
                self.walk_expr(value);
                if let Some(result_target) = result_target {
                    self.walk_expr(result_target);
                }
            }
            ExprKind::ArrayAccess { array, index } => {
                self.walk_expr(array);
                self.walk_expr(index);
            }
            ExprKind::Ternary {
                condition,
                then_expr,
                else_expr,
            } => {
                self.walk_expr(condition);
                self.walk_expr(then_expr);
                self.walk_expr(else_expr);
            }
            ExprKind::ArrayLiteral(items) => self.walk_exprs(items),
            ExprKind::ArrayLiteralAssoc(pairs) => {
                for (key, value) in pairs.iter_mut() {
                    self.walk_expr(key);
                    self.walk_expr(value);
                }
            }
            ExprKind::ArrayLiteralMixed(entries) => {
                for entry in entries.iter_mut() {
                    for expr in entry.exprs_mut() {
                        self.walk_expr(expr);
                    }
                }
            }
            ExprKind::Match {
                subject,
                arms,
                default,
            } => {
                self.walk_expr(subject);
                for (conditions, body) in arms.iter_mut() {
                    self.walk_exprs(conditions);
                    self.walk_expr(body);
                }
                if let Some(default) = default {
                    self.walk_expr(default);
                }
            }
            ExprKind::DynamicPropertyAccess { object, property }
            | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
                self.walk_expr(object);
                self.walk_expr(property);
            }
            ExprKind::MethodCall { object, method, args }
            | ExprKind::NullsafeMethodCall { object, method, args } => {
                // A Throwable records its frames, arguments included, when it is created, so a
                // program that reads one needs the same hidden argument-count snapshot as
                // `debug_backtrace()`. Without it every declared parameter prints, including a
                // defaulted one the caller never passed (`f('a', 'b', 0)` where php prints
                // `f('a', 'b')`). The receiver is not consulted; a user method of the same name
                // only costs the snapshot.
                if method.eq_ignore_ascii_case("getTrace")
                    || method.eq_ignore_ascii_case("getTraceAsString")
                {
                    self.saw_backtrace = true;
                }
                self.walk_expr(object);
                self.walk_exprs(args);
            }
            ExprKind::NullsafeDynamicMethodCall {
                object,
                method,
                args,
            } => {
                self.walk_expr(object);
                self.walk_expr(method);
                self.walk_exprs(args);
            }
            ExprKind::StaticMethodCall { args, .. }
            | ExprKind::NewScopedObject { args, .. }
            | ExprKind::NewObject { args, .. }
            | ExprKind::NewGeneric { args, .. }
            | ExprKind::ClosureCall { args, .. } => self.walk_exprs(args),
            ExprKind::NewDynamic { name_expr, args } => {
                self.walk_expr(name_expr);
                self.walk_exprs(args);
            }
            ExprKind::NewDynamicObject {
                class_name, args, ..
            } => {
                self.walk_expr(class_name);
                self.walk_exprs(args);
            }
            ExprKind::ExprCall { callee, args } => {
                self.walk_expr(callee);
                self.walk_exprs(args);
            }
            ExprKind::BufferNew { len, .. } => self.walk_expr(len),
            ExprKind::Yield { key, value } => {
                if let Some(key) = key {
                    self.walk_expr(key);
                }
                if let Some(value) = value {
                    self.walk_expr(value);
                }
            }
            // Transient: the resolver expands `IncludeValue` before this pass runs. Recurse
            // into the path expression so the walk stays exhaustive.
            ExprKind::IncludeValue { path, .. } => self.walk_expr(path),
            ExprKind::FirstClassCallable(target) => {
                match target {
                    CallableTarget::Function(name) => {
                        if name_is_backtrace(name) {
                            self.saw_backtrace = true;
                        }
                        if let Some(call) = IntrospectionCall::from_name(name) {
                            self.errors.push(CompileError::new(
                                expr.span,
                                &format!("Cannot call {}() dynamically", call.php_name()),
                            ));
                        }
                    }
                    CallableTarget::StaticMethod { .. } => {}
                    CallableTarget::Method { object, .. } => self.walk_expr(object),
                }
                return;
            }
            ExprKind::Closure {
                params,
                variadic,
                variadic_type,
                body,
                ..
            } => {
                self.next_scope_count_only = !self.detect_only;
                self.walk_function_scope(
                    "closure".to_string(),
                    params,
                    None,
                    variadic,
                    variadic_type,
                    body,
                );
                return;
            }
            ExprKind::FunctionCall { args, .. } => self.walk_exprs(args),
        }

        self.try_rewrite_call(expr);
    }

    /// Replaces direct and literal `call_user_func*` invocations of the three introspection
    /// constructs, recording a diagnostic when the enclosing scope cannot support them.
    fn try_rewrite_call(&mut self, expr: &mut Expr) {
        let ExprKind::FunctionCall { name, args } = &expr.kind else {
            return;
        };
        if (name_is_backtrace(name) && !backtrace_ignores_arguments(args)) || name_is_eval(name) {
            self.saw_backtrace = true;
        }
        if !self.rewrite_introspection {
            return;
        }
        if let Some(message) = self.forward_static_call_introspection_refusal(name, args) {
            self.errors.push(CompileError::new(expr.span, &message));
            return;
        }
        let replacement = IntrospectionCall::from_name(name)
            .map(|call| (call, args.clone()))
            .or_else(|| literal_call_user_func_introspection(name, args));
        let Some((call, args)) = replacement else {
            return;
        };
        match self.scope_replacement(call, &args, expr.span) {
            Ok(kind) => expr.kind = kind,
            Err(error) => self.errors.push(error),
        }
    }

    /// Returns the diagnostic for a `forward_static_call*()` call whose callback is the literal
    /// name of `func_get_args()`, `func_get_arg()` or `func_num_args()`, `None` for any other
    /// call.
    ///
    /// php-src compiles only the literal `call_user_func*()` forms into direct calls, so this
    /// callback is a dynamic call that always throws once the arguments are evaluated: an
    /// `ArgumentCountError` when their number does not fit the function, otherwise the
    /// dynamic-call `Error`. It is refused here with that message, as a direct call with the
    /// wrong arity is; the dynamic-call message stands for a count known only at run time.
    ///
    /// php-src binds the wrapper's own parameters first, so a call it refuses for those, a user
    /// function the name resolves to, and `forward_static_call()` outside a class scope (whose
    /// scope `Error` the lowering throws) are left to the later passes.
    fn forward_static_call_introspection_refusal(&self, name: &Name, args: &[Expr]) -> Option<String> {
        let function = name.last_segment()?;
        let array_form = if function.eq_ignore_ascii_case("forward_static_call") {
            false
        } else if function.eq_ignore_ascii_case("forward_static_call_array") {
            true
        } else {
            return None;
        };
        if self
            .declared_forwarders
            .contains(&php_symbol_key(name.as_str().trim_start_matches('\\')))
            || (!array_form && !self.class_scope)
        {
            return None;
        }
        let (callback, forwarded) = if array_form {
            let (callback, list) = forward_static_call_array_operands(args)?;
            (callback, forwarded_list(list))
        } else {
            forward_static_call_operands(args)?
        };
        let ExprKind::StringLiteral(callback) = &callback.kind else {
            return None;
        };
        let call = IntrospectionCall::from_segment(callback.strip_prefix('\\').unwrap_or(callback))?;
        let expected = call.arity();
        Some(match forwarded {
            Forwarded::NotAnArray => {
                "forward_static_call_array() second argument must be an array".to_string()
            }
            Forwarded::Count(given) if given != expected => format!(
                "{}() expects exactly {} argument{}, {} given",
                call.php_name(),
                expected,
                if expected == 1 { "" } else { "s" },
                given
            ),
            Forwarded::Count(_) | Forwarded::AtRunTime => {
                format!("Cannot call {}() dynamically", call.php_name())
            }
        })
    }

    /// Validates that `call` can be rewritten in the current scope and, if so, marks the
    /// scope as needing the hidden variadic parameter and builds the replacement.
    ///
    /// Every rejected shape produces a diagnostic instead of a silently different answer.
    /// Optional parameters use the hidden collector's passed-count metadata unless the source
    /// already owns the variadic slot, a combination which still has no count channel.
    fn scope_replacement(
        &mut self,
        call: IntrospectionCall,
        args: &[Expr],
        span: crate::span::Span,
    ) -> Result<ExprKind, CompileError> {
        if args.len() != call.arity() {
            return Err(CompileError::new(
                span,
                &format!(
                    "{}() expects {} arguments, got {}",
                    call.php_name(),
                    call.arity(),
                    args.len()
                ),
            ));
        }
        if args
            .iter()
            .any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)))
        {
            return Err(CompileError::new(
                span,
                &format!(
                    "{}() does not accept named or unpacked arguments",
                    call.php_name()
                ),
            ));
        }
        let Some(scope) = self.scope.as_mut() else {
            return Err(CompileError::new(
                span,
                &format!(
                    "{}() must be called from a function context",
                    call.php_name()
                ),
            ));
        };
        scope.used = true;
        let param_names = scope.param_names.clone();
        Ok(build::replacement(
            call,
            &param_names,
            args,
            scope.optional_param.is_some(),
            span,
        ))
    }
}

/// Extracts PHP's special literal `call_user_func*('func_*', ...)` call shapes.
fn literal_call_user_func_introspection(
    name: &Name,
    args: &[Expr],
) -> Option<(IntrospectionCall, Vec<Expr>)> {
    let function = name.last_segment()?;
    let ExprKind::StringLiteral(callback) = &args.first()?.kind else {
        return None;
    };
    let call = IntrospectionCall::from_segment(callback)?;
    if function.eq_ignore_ascii_case("call_user_func") {
        return Some((call, args[1..].to_vec()));
    }
    if !function.eq_ignore_ascii_case("call_user_func_array") || args.len() != 2 {
        return None;
    }
    match &args[1].kind {
        ExprKind::ArrayLiteral(values) => Some((call, values.clone())),
        ExprKind::ArrayLiteralAssoc(entries)
            if entries
                .iter()
                .all(|(key, _)| matches!(key.kind, ExprKind::IntLiteral(_))) =>
        {
            Some((call, entries.iter().map(|(_, value)| value.clone()).collect()))
        }
        _ => None,
    }
}

/// The arguments a `forward_static_call*()` call hands its callback.
enum Forwarded {
    /// This many, known before run time.
    Count(usize),
    /// Known only at run time: a spread, or an argument list that is not a literal.
    AtRunTime,
    /// `forward_static_call_array()`'s list is a scalar literal, which its `array` parameter
    /// refuses.
    NotAnArray,
}

/// Returns the callback of a `forward_static_call()` call php-src binds, a positional one or
/// the lone `callback:`, with the arguments it forwards; `None` for a call the wrapper refuses
/// itself (a named variadic argument, a repeated `callback`, or a positional argument after a
/// spread).
fn forward_static_call_operands(args: &[Expr]) -> Option<(&Expr, Forwarded)> {
    let (first, rest) = args.split_first()?;
    match &first.kind {
        ExprKind::NamedArg { name, value } if name == "callback" => {
            rest.is_empty().then_some((value.as_ref(), Forwarded::Count(0)))
        }
        ExprKind::NamedArg { .. } | ExprKind::Spread(_) => None,
        _ => {
            let mut spread = false;
            for arg in rest {
                match arg.kind {
                    ExprKind::NamedArg { .. } => return None,
                    ExprKind::Spread(_) => spread = true,
                    _ if spread => return None,
                    _ => {}
                }
            }
            let forwarded = if spread { Forwarded::AtRunTime } else { Forwarded::Count(rest.len()) };
            Some((first, forwarded))
        }
    }
}

/// Returns the callback and the argument list of a `forward_static_call_array()` call php-src
/// binds: exactly `callback` and `args`, positional or named; `None` for any other call.
fn forward_static_call_array_operands(args: &[Expr]) -> Option<(&Expr, &Expr)> {
    let [first, second] = args else {
        return None;
    };
    match (&first.kind, &second.kind) {
        (ExprKind::NamedArg { name: first_name, value: first_value }, ExprKind::NamedArg { name: second_name, value: second_value }) => {
            match (first_name.as_str(), second_name.as_str()) {
                ("callback", "args") => Some((first_value.as_ref(), second_value.as_ref())),
                ("args", "callback") => Some((second_value.as_ref(), first_value.as_ref())),
                _ => None,
            }
        }
        (ExprKind::NamedArg { .. } | ExprKind::Spread(_), _) => None,
        (_, ExprKind::NamedArg { name, value }) if name == "args" => Some((first, value.as_ref())),
        (_, ExprKind::NamedArg { .. } | ExprKind::Spread(_)) => None,
        _ => Some((first, second)),
    }
}

/// Classifies the argument list `forward_static_call_array()` forwards.
fn forwarded_list(list: &Expr) -> Forwarded {
    match &list.kind {
        ExprKind::ArrayLiteral(items)
            if items.iter().all(|item| !matches!(item.kind, ExprKind::Spread(_))) =>
        {
            Forwarded::Count(items.len())
        }
        ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null => Forwarded::NotAnArray,
        _ => Forwarded::AtRunTime,
    }
}

/// A direct metadata-only backtrace never needs argument snapshots in caller frames.
fn backtrace_ignores_arguments(args: &[Expr]) -> bool {
    matches!(args.first().map(|arg| &arg.kind),
        Some(ExprKind::IntLiteral(options)) if options & 2 != 0)
        || matches!(args.first().map(|arg| &arg.kind),
            Some(ExprKind::ConstRef(name)) if name.as_str() == "DEBUG_BACKTRACE_IGNORE_ARGS")
}

/// Returns whether an unqualified name segment spells one of PHP's Core backtrace builtins.
///
/// Both spellings are matched case-insensitively, exactly as PHP resolves function names.
fn segment_is_backtrace(segment: &str) -> bool {
    segment.eq_ignore_ascii_case("debug_backtrace")
        || segment.eq_ignore_ascii_case("debug_print_backtrace")
}

/// Returns whether a resolved call name refers to a Core backtrace builtin.
///
/// Matching the unqualified last segment accepts `debug_backtrace`, `\debug_backtrace` and
/// the `Foo\debug_backtrace` an unqualified call inside a namespace resolves to.
fn name_is_backtrace(name: &Name) -> bool {
    name.last_segment().is_some_and(segment_is_backtrace)
}

/// Returns whether a resolved call name is `eval()`.
///
/// Eval-originated PHP can request a backtrace over AOT frames at runtime, which the gate
/// cannot see in the AST, so any eval call keeps every frame's hidden argument snapshot.
fn name_is_eval(name: &Name) -> bool {
    name.last_segment()
        .is_some_and(|segment| segment.eq_ignore_ascii_case("eval"))
}

/// Returns whether a string literal spells a Core backtrace builtin as a callable name.
///
/// PHP accepts one optional leading namespace separator in a callable string, so exactly one
/// is stripped before the comparison.
fn string_literal_names_backtrace(literal: &str) -> bool {
    segment_is_backtrace(literal.strip_prefix('\\').unwrap_or(literal))
}

/// Returns whether the resolved program can reach a Core backtrace over AOT frames.
///
/// Deliberately conservative: a false positive only costs every frame its hidden argument
/// snapshot, while a false negative produces a backtrace with missing arguments.
///
/// The gate runs in the `func-args` pipeline phase, which is BEFORE `optimize::fold_constants`
/// (`crate::pipeline`), so a callable name that only becomes a literal through folding, such as
/// `call_user_func('debug_' . 'backtrace')`, is not yet a single literal when the detector looks
/// at it. Coverage is therefore conservative in one direction only: every spelling that is
/// already a literal, a direct call, or a first-class callable IS detected, and `eval()` is a
/// trigger in its own right, so eval-originated backtraces stay covered whatever they spell.
/// A name assembled at runtime and called indirectly remains outside this gate by construction,
/// which no phase ordering could fix. Moving the gate after folding would widen detection only
/// for the degenerate folded-literal case while making the detector and the rewriting walk see
/// different ASTs, so the ordering is deliberate rather than incidental.
///
/// The detector reuses the rewriting walk so the two can never disagree about which syntax is
/// reachable, and it takes `&mut` only because that walk does. With `capture_all_frames` and
/// `rewrite_introspection` both off it writes NOTHING: the only expression rewrite
/// (`try_rewrite_call`) returns before it on `!rewrite_introspection`, `Scope::used` starts at
/// `capture_all_frames` and is set solely by `scope_replacement` on that same path, and
/// `walk_function_scope` does descend into every `body` (that is how a backtrace call nested
/// inside a function is found at all), but it returns before the `params`/`variadic`/`body`
/// MUTATIONS while `used` is false. Borrowing the real program instead of cloning it keeps
/// this gate off the compiler's allocation path for every program, including the ones that
/// never mention a backtrace.
pub(super) fn program_uses_backtrace(program: &mut [Stmt]) -> bool {
    let mut detector = Rewriter::new_detector();
    detector.walk_stmts(program);
    detector.saw_backtrace
}

/// Builds an entry-time positional snapshot of a source-declared variadic parameter.
fn source_variadic_snapshot(
    source_variadic: &str,
    count_metadata: bool,
    span: crate::span::Span,
) -> Vec<Stmt> {
    let initial = if count_metadata {
        vec![Expr::new(
            ExprKind::Variable(HIDDEN_ARGC_PARAM.to_string()),
            span,
        )]
    } else {
        Vec::new()
    };
    let snapshot_init = Stmt::new(
        StmtKind::Assign {
            name: HIDDEN_ARGS_PARAM.to_string(),
            value: Expr::new(ExprKind::ArrayLiteral(initial), span),
        },
        span,
    );
    let key_name = SNAPSHOT_KEY_LOCAL.to_string();
    let value_name = SNAPSHOT_VALUE_LOCAL.to_string();
    let key = Expr::new(ExprKind::Variable(key_name.clone()), span);
    let is_positional = Expr::new(
        ExprKind::FunctionCall {
            name: Name::from_parts(NameKind::FullyQualified, vec!["is_int".to_string()]),
            args: vec![key],
        },
        span,
    );
    let append = Stmt::new(
        StmtKind::ArrayPush {
            array: HIDDEN_ARGS_PARAM.to_string(),
            value: Expr::new(ExprKind::Variable(value_name.clone()), span),
        },
        span,
    );
    let snapshot_positional = Stmt::new(
        StmtKind::Foreach {
            array: Expr::new(ExprKind::Variable(source_variadic.to_string()), span),
            key_var: Some(key_name),
            value_var: value_name,
            value_by_ref: false,
            body: vec![Stmt::new(
                StmtKind::If {
                    condition: is_positional,
                    then_body: vec![append],
                    elseif_clauses: Vec::new(),
                    else_body: None,
                },
                span,
            )],
        },
        span,
    );
    vec![snapshot_init, snapshot_positional]
}
