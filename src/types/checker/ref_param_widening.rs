//! Purpose:
//! Program-wide pre-pass that records every DECLARED by-reference parameter whose own body stores
//! a value the declaration cannot represent, so the CALLER and the CALLEE agree on one boxed cell
//! before either body is walked.
//!
//! Called from:
//! - `crate::types::checker::driver::check_types_impl`, once, after the function and class
//!   declarations are collected and the builtin signatures are patched.
//!
//! Key details:
//! - The fact is inter-procedural by nature and cannot be discovered while checking a body. The
//!   callee's cell IS the caller's slot, so a write the callee makes only reaches the caller if
//!   the CALLER's slot can hold it — and the checker's walk order does not guarantee the callee is
//!   checked first (a top-level call is checked before `resolve_unchecked_functions` ever reaches
//!   the callee, and `type_check_methods_until_stable` iterates classes in map order).
//! - Purely a STORAGE decision. The declared type stays in the signature and keeps validating
//!   arguments at every call site, so `function adv(int &$i) {…}; $s = "x"; adv($s);` is still the
//!   `parameter $i expects Int, got Str` diagnostic it is today — which matters, because `php -n`
//!   throws a TypeError there and silently accepting it would be a wrong answer, not a lost note.
//! - Missing a widening costs the pre-existing `cannot reassign` error, never a wrong
//!   representation, so every rule here fails towards saying nothing.

use crate::fast_hash::FastMap as HashMap;

use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind, Program, Stmt, StmtKind, TypeExpr};
use crate::span::Span;
use crate::types::traits::FlattenedClass;
use crate::types::PhpType;

use super::Checker;

impl Checker {
    /// Records the by-reference parameters whose bodies widen them, for every function and method
    /// in the program.
    ///
    /// PHP's reference cell is untyped: a declared `int &$i` gates what may be BOUND to it at the
    /// call, and nothing at all about what the body may later store through it. `php -n` runs
    /// `function adv(string $s, int &$i) { $i = strpos($s, ":", $i); }` and prints `int(2)` then
    /// `bool(false)` through the reference — `Symfony\Component\Yaml\Inline::parseMapping` is that
    /// exact shape, and `ProxyHelper::exportParameters` is its `?string &$args` twin, assigned an
    /// `array` by `explode`.
    ///
    /// elephc's cell is the caller's frame slot, so representing that needs BOTH sides to use a
    /// boxed one. The widened storage is published in two places, and they are the same statement
    /// read by two consumers:
    ///
    /// - [`Checker::widened_ref_params`], which the callee's environment seeding reads to bind the
    ///   parameter `mixed` for the body — so the incompatible store MERGES instead of reaching the
    ///   widening rule at all, exactly as a `mixed &$i` declaration already does today, and
    ///   `--strict-locals` accepts it for the same reason;
    /// - `by_ref_local_storage_types`, under the CALLEE's own scope key, which is the map
    ///   `LoweringContext::required_local_storage_type` consults when it declares the parameter's
    ///   slot. One entry gives the cell its boxed representation with no new plumbing, because the
    ///   scope keys the checker and EIR lowering use for a body are already the same string.
    ///
    /// The caller side is not recorded here: `prepare_by_ref_variable_storage` derives it per call
    /// site from the callee's effective storage, which is what makes an argument's own slot box.
    ///
    /// CLOSURES are deliberately out of scope. A closure's key is its SPAN inside an enclosing
    /// body (`nested_loop_storage_scope`), which nothing here can reconstruct without walking
    /// expressions in the same order the checker later does; a `function (&$x) { … }` that widens
    /// its parameter therefore keeps today's hard error rather than getting a decision the two
    /// sides might disagree about.
    pub(crate) fn scan_widened_ref_params(
        &mut self,
        program: &Program,
        classes: &[FlattenedClass],
    ) {
        let mut widened: Vec<(String, String)> = Vec::new();
        for stmt in program {
            let StmtKind::FunctionDecl { name, .. } = &stmt.kind else {
                continue;
            };
            let key = self
                .canonical_function_name_folded(name)
                .unwrap_or_else(|| name.clone());
            let Some(decl) = self.fn_decls.get(&key) else {
                continue;
            };
            let params: Vec<(String, Option<TypeExpr>, bool)> = decl
                .params
                .iter()
                .cloned()
                .zip(decl.param_types.iter().cloned())
                .zip(decl.ref_params.iter().copied())
                .map(|((name, type_expr), by_ref)| (name, type_expr, by_ref))
                .collect();
            self.collect_widened_ref_params(&key, &params, &decl.body.clone(), &mut widened);
        }
        for class in classes {
            for method in &class.methods {
                if !method.has_body {
                    continue;
                }
                let key = format!("{}::{}", class.name, method.name);
                let params: Vec<(String, Option<TypeExpr>, bool)> = method
                    .params
                    .iter()
                    .map(|(name, type_expr, _, by_ref)| {
                        (name.clone(), type_expr.clone(), *by_ref)
                    })
                    .collect();
                self.collect_widened_ref_params(&key, &params, &method.body, &mut widened);
            }
        }
        self.widen_dynamic_target_scalar_ref_params(program, classes, &mut widened);
        let after_stores = widened.len();
        self.widen_overflowing_int_ref_params(program, classes, &mut widened);
        let after_overflow = widened.len();
        let (escaping, property_bound) =
            self.propagate_widened_ref_params(program, classes, &mut widened);
        let after_propagation = widened.len();
        widen_override_families(classes, &mut widened);
        if std::env::var_os("ELEPHC_TRACE_REF_WIDEN").is_some() {
            for (index, (scope, param)) in widened.iter().enumerate() {
                let stage = if index < after_stores {
                    "store"
                } else if index < after_overflow {
                    "overflow"
                } else if index < after_propagation {
                    "forwarded"
                } else {
                    "override-family"
                };
                eprintln!("[ref-widen-stage] {stage} {scope} ${param}");
            }
        }
        // A parameter forwarded into a property-bound one carries the same cell, so its callers
        // must hand over a managed cell too.
        for (scope, param) in property_bound {
            self.property_bound_ref_params
                .insert((folded_scope_key(&scope), param));
        }
        // Codegen matches a call to its callee by NAME alone (a method call may reach several
        // implementations), so the escape fact is published as the bare lowercase name.
        for (scope, _) in &escaping {
            let name = scope.rsplit_once("::").map_or(scope.as_str(), |(_, method)| method);
            self.ref_param_escaping_callees.insert(php_symbol_key(name));
        }
        if std::env::var_os("ELEPHC_TRACE_REF_WIDEN").is_some() {
            for (scope, param) in &widened {
                eprintln!("[ref-widen] {scope} ${param}");
            }
            for (scope, param) in &escaping {
                eprintln!("[ref-escape] {scope} ${param}");
            }
            for (scope, param) in &self.property_bound_ref_params {
                eprintln!("[ref-property-bound] {scope} ${param}");
            }
        }
        for (scope, param) in widened {
            // EIR lowering looks the callee's own parameter slot up by the body scope key it
            // builds from the DECLARATION, so that entry keeps the exact spelling. The checker's
            // set is keyed by the case-FOLDED spelling instead, because a call site names the
            // callee the way the CALL spells it and PHP function and method names are
            // case-insensitive.
            self.by_ref_local_storage_types
                .insert((scope.clone(), param.clone()), PhpType::Mixed);
            self.widened_ref_params
                .insert((folded_scope_key(&scope), param.clone()));
            self.widened_ref_param_decls.push((scope, param));
        }
    }

    /// Widens the `int &$p` / `float &$p` parameters of a function the program can reach by NAME
    /// at run time (a string literal naming it, or a first-class callable).
    ///
    /// A dynamic call hands the callee the caller's own cell whatever its static type is
    /// (`$fn = 'f'; $v = "7"; $fn($v)`), and php binds it through the parameter's coercion rules,
    /// rewriting the variable. A raw int cell cannot take that (the callee read the string's
    /// pointer as an int), so those callees get the boxed cell their entry guard converts in
    /// place. Functions never named dynamically keep their raw cells.
    fn widen_dynamic_target_scalar_ref_params(
        &self,
        program: &Program,
        classes: &[FlattenedClass],
        widened: &mut Vec<(String, String)>,
    ) {
        let mut names: crate::fast_hash::FastSet<String> = crate::fast_hash::FastSet::default();
        // Method names a callable can reach: `[$o, 'm']` / `'C::m'` strings and `$o->m(...)` /
        // `C::m(...)`. A method is matched by NAME alone (any class), which errs towards
        // widening.
        let mut method_names: crate::fast_hash::FastSet<String> =
            crate::fast_hash::FastSet::default();
        crate::parser::ast::visit::walk_nodes(program, &mut |node| {
            if let crate::parser::ast::visit::Node::Expr(expr) = node {
                match &expr.kind {
                    ExprKind::StringLiteral(text) => {
                        names.insert(php_symbol_key(text.trim_start_matches('\\')));
                        method_names.insert(php_symbol_key(
                            text.rsplit_once("::").map_or(text.as_str(), |(_, method)| method),
                        ));
                    }
                    ExprKind::FirstClassCallable(target) => match target {
                        crate::parser::ast::CallableTarget::Function(name) => {
                            names.insert(php_symbol_key(name.as_str().trim_start_matches('\\')));
                        }
                        crate::parser::ast::CallableTarget::StaticMethod { method, .. }
                        | crate::parser::ast::CallableTarget::Method { method, .. } => {
                            method_names.insert(php_symbol_key(method));
                        }
                    },
                    _ => {}
                }
            }
        });
        for class in classes {
            for method in &class.methods {
                if !method.has_body || !method_names.contains(&php_symbol_key(&method.name)) {
                    continue;
                }
                let scope = format!("{}::{}", class.name, method.name);
                for (param, type_expr, _, by_ref) in &method.params {
                    if !*by_ref {
                        continue;
                    }
                    let Some(type_expr) = type_expr else { continue };
                    let Ok(declared) = self.resolve_type_expr(type_expr, Span::dummy()) else {
                        continue;
                    };
                    if matches!(declared, PhpType::Int | PhpType::Float)
                        && !widened.iter().any(|(s, p)| *s == scope && p == param)
                    {
                        if std::env::var_os("ELEPHC_TRACE_REF_WIDEN").is_some() {
                            eprintln!("[ref-widen-dynamic] {scope} ${param}");
                        }
                        widened.push((scope.clone(), param.clone()));
                    }
                }
            }
        }
        for stmt in program {
            let StmtKind::FunctionDecl { name, .. } = &stmt.kind else {
                continue;
            };
            let key = self
                .canonical_function_name_folded(name)
                .unwrap_or_else(|| name.clone());
            if !names.contains(&php_symbol_key(name.trim_start_matches('\\'))) {
                continue;
            }
            let Some(decl) = self.fn_decls.get(&key) else {
                continue;
            };
            for ((param, type_expr), by_ref) in decl
                .params
                .iter()
                .zip(decl.param_types.iter())
                .zip(decl.ref_params.iter())
            {
                if !*by_ref {
                    continue;
                }
                let Some(type_expr) = type_expr else { continue };
                let Ok(declared) = self.resolve_type_expr(type_expr, Span::dummy()) else {
                    continue;
                };
                if matches!(declared, PhpType::Int | PhpType::Float)
                    && !widened.iter().any(|(s, p)| *s == key && p == param)
                {
                    if std::env::var_os("ELEPHC_TRACE_REF_WIDEN").is_some() {
                        eprintln!("[ref-widen-dynamic] {key} ${param}");
                    }
                    widened.push((key.clone(), param.clone()));
                }
            }
        }
    }

    /// Widens a by-reference parameter that is FORWARDED into a widened by-reference parameter.
    ///
    /// The forwarded argument is the caller's own cell, so the callee boxes exactly the storage the
    /// caller's declaration still calls concrete. `ContainerBuilder::doGet(?array &$inlineServices)`
    /// hands its cell to `createService(array &$inlineServices)`, which writes string keys and is
    /// widened; `doGet` kept its array contract and read the box back as the TypeError
    /// "Value must be of type array, int given" on every `lint:container`. Runs to a fixpoint,
    /// because a forwarding chain can be any length. A method call resolves by NAME among the
    /// classes it can reach (the caller's own chain for `$this`/`self`/`parent`/`static`, every
    /// class otherwise), which errs towards widening -- a boxed cell costs speed, a missed one
    /// costs a wrong value.
    fn propagate_widened_ref_params(
        &self,
        program: &Program,
        classes: &[FlattenedClass],
        widened: &mut Vec<(String, String)>,
    ) -> (
        crate::fast_hash::FastSet<(String, String)>,
        crate::fast_hash::FastSet<(String, String)>,
    ) {
        let mut bodies: Vec<RefBody<'_>> = Vec::new();
        // By-reference parameters whose DECLARED type is already a boxed cell -- `?array &`,
        // `mixed &`, a non-int union. They never enter `widened` (their representation is right
        // as declared), but a body forwarding its own concrete cell into one hands the callee a
        // raw pointer it reads as a box: `ContainerBuilder::createService(array &$inlineServices)`
        // recursing into `doGet(?array &$inlineServices)` read the array header's first word as
        // the type tag -- "Value must be of type array, int given" on every `lint:container`.
        let mut boxed_by_declaration: crate::fast_hash::FastSet<(String, String)> =
            crate::fast_hash::FastSet::default();
        // By-reference parameters declared with a concrete, non-gradual type (`int &`,
        // `array<int> &`). Their cell keeps that physical layout whatever captures it, so a
        // `use (&$param)` closure must not widen them: the callers, which bind the declared
        // type, would then hand a concrete slot to a boxed parameter (or be refused for the
        // boxed storage of an `array<int>` argument).
        let mut concrete_by_declaration: crate::fast_hash::FastSet<(String, String)> =
            crate::fast_hash::FastSet::default();
        let mut note_boxed = |scope: &str, param: &str, type_expr: Option<&TypeExpr>| {
            let Some(type_expr) = type_expr else {
                return;
            };
            if let Ok(declared) = self.resolve_type_expr(type_expr, Span::dummy()) {
                if declared.codegen_repr() == PhpType::Mixed {
                    boxed_by_declaration.insert((scope.to_string(), param.to_string()));
                } else {
                    concrete_by_declaration.insert((scope.to_string(), param.to_string()));
                }
            }
        };
        for stmt in program {
            let StmtKind::FunctionDecl { name, .. } = &stmt.kind else {
                continue;
            };
            let key = self
                .canonical_function_name_folded(name)
                .unwrap_or_else(|| name.clone());
            let Some(decl) = self.fn_decls.get(&key) else {
                continue;
            };
            for ((param, type_expr), by_ref) in decl
                .params
                .iter()
                .zip(decl.param_types.iter())
                .zip(decl.ref_params.iter())
            {
                if *by_ref {
                    note_boxed(&key, param, type_expr.as_ref());
                }
            }
            bodies.push(RefBody {
                scope: key,
                class: None,
                params: decl
                    .params
                    .iter()
                    .cloned()
                    .zip(decl.ref_params.iter().copied())
                    .collect(),
                body: std::borrow::Cow::Owned(decl.body.clone()),
            });
        }
        for class in classes {
            for method in &class.methods {
                if !method.has_body {
                    continue;
                }
                let scope = format!("{}::{}", class.name, method.name);
                for (param, type_expr, _, by_ref) in &method.params {
                    if *by_ref {
                        note_boxed(&scope, param, type_expr.as_ref());
                    }
                }
                bodies.push(RefBody {
                    scope,
                    class: Some(class.name.clone()),
                    params: method
                        .params
                        .iter()
                        .map(|(name, _, _, by_ref)| (name.clone(), *by_ref))
                        .collect(),
                    body: std::borrow::Cow::Borrowed(&method.body),
                });
            }
        }
        let parents: HashMap<String, String> = classes
            .iter()
            .filter_map(|class| {
                class.extends.as_ref().map(|parent| {
                    (
                        php_symbol_key(class.name.trim_start_matches('\\')),
                        php_symbol_key(parent.trim_start_matches('\\')),
                    )
                })
            })
            .collect();
        let chain = |class: &str| -> Vec<String> {
            let mut out = vec![php_symbol_key(class.trim_start_matches('\\'))];
            while let Some(parent) = parents.get(out.last().expect("chain starts non-empty")) {
                if out.contains(parent) {
                    break;
                }
                out.push(parent.clone());
            }
            out
        };
        let related = |a: &str, b: &str| {
            chain(a).contains(&php_symbol_key(b.trim_start_matches('\\')))
                || chain(b).contains(&php_symbol_key(a.trim_start_matches('\\')))
        };
        // The bodies a call can name, so a call site is compared with those alone and not with
        // every body of the program.
        let mut functions_by_scope: HashMap<&str, Vec<&RefBody<'_>>> = HashMap::default();
        let mut methods_by_name: HashMap<String, Vec<&RefBody<'_>>> = HashMap::default();
        for body in &bodies {
            match body.class.as_deref() {
                None => functions_by_scope.entry(body.scope.as_str()).or_default().push(body),
                Some(_) => {
                    if let Some((_, method)) = body.scope.rsplit_once("::") {
                        methods_by_name.entry(method.to_ascii_lowercase()).or_default().push(body);
                    }
                }
            }
        }
        // Whether `body` hands its by-reference `param` to a callee parameter `is_target` names.
        let forwards_into = |body: &RefBody<'_>,
                             param: &str,
                             is_target: &dyn Fn(&(String, String)) -> bool|
         -> bool {
            let mut forwards = false;
            for_each_call(&body.body, &mut |call| {
                if forwards {
                    return;
                }
                for (position, arg) in call.args.iter().enumerate() {
                    // `f(inl: $inl)` names its callee parameter instead of positioning it.
                    let (named, forwarded) = match &arg.kind {
                        ExprKind::NamedArg { name, value } => (Some(name.as_str()), &**value),
                        _ => (None, arg),
                    };
                    if !matches!(&forwarded.kind, ExprKind::Variable(name) if name == param) {
                        continue;
                    }
                    let candidates = match &call.target {
                        CallTarget::Function(name) => self
                            .canonical_function_name_folded(name)
                            .and_then(|key| functions_by_scope.get(key.as_str())),
                        CallTarget::Method { method, .. } => {
                            methods_by_name.get(&method.to_ascii_lowercase())
                        }
                        CallTarget::RefCapture(_) => None,
                    };
                    forwards |= candidates.into_iter().flatten().any(|callee| {
                        let target_matches = match &call.target {
                            CallTarget::Function(name) => {
                                callee.class.is_none()
                                    && self
                                        .canonical_function_name_folded(name)
                                        .is_some_and(|key| key == callee.scope)
                            }
                            CallTarget::Method {
                                method,
                                receiver_class,
                            } => {
                                let Some(owner) = callee.class.as_deref() else {
                                    return false;
                                };
                                let method_matches = callee
                                    .scope
                                    .rsplit_once("::")
                                    .is_some_and(|(_, m)| m.eq_ignore_ascii_case(method));
                                method_matches
                                    && match (receiver_class, body.class.as_deref()) {
                                        (Some(ReceiverClass::Own), Some(own)) => {
                                            related(own, owner)
                                        }
                                        (Some(ReceiverClass::Named(named)), _) => {
                                            related(named, owner)
                                        }
                                        _ => true,
                                    }
                            }
                            CallTarget::RefCapture(_) => false,
                        };
                        target_matches
                            && named
                                .map_or_else(
                                    || callee.params.get(position),
                                    |wanted| {
                                        callee.params.iter().find(|(callee_param, _)| callee_param == wanted)
                                    },
                                )
                                .is_some_and(
                                |(callee_param, callee_by_ref)| {
                                    *callee_by_ref
                                        && is_target(&(callee.scope.clone(), callee_param.clone()))
                                },
                            )
                    });
                }
            });
            forwards
        };
        // Grows `set` to a fixpoint: every by-reference parameter forwarded into a member joins.
        let grow = |set: &mut crate::fast_hash::FastSet<(String, String)>,
                    extra_targets: &crate::fast_hash::FastSet<(String, String)>|
         -> Vec<(String, String)> {
            let mut grown = Vec::new();
            loop {
                let mut added = Vec::new();
                for body in &bodies {
                    for (param, by_ref) in &body.params {
                        let key = (body.scope.clone(), param.clone());
                        if !by_ref || set.contains(&key) {
                            continue;
                        }
                        if forwards_into(body, param, &|target| {
                            set.contains(target) || extra_targets.contains(target)
                        }) {
                            added.push(key);
                        }
                    }
                }
                if added.is_empty() {
                    return grown;
                }
                for entry in added {
                    if set.insert(entry.clone()) {
                        grown.push(entry);
                    }
                }
            }
        };
        // By-reference parameters a closure binds with `use (&$param)`. Two facts follow.
        //
        // WIDENED: EIR lowering gives a by-reference capture a boxed `Mixed` cell, and the body
        // reads the parameter through that representation -- while the declaration, and so every
        // caller, still said `array`. The closure's first string-keyed write stored a box the
        // caller then read as a raw array ("count(): Argument #1 must be of type
        // Countable|array, string given").
        //
        // ESCAPES: the closure can outlive the call, and the cell with it, so a caller omitting
        // that argument must give it heap storage rather than a stack temporary.
        // `ContainerBuilder::doGet($id)` omits `$inlineServices`, forwards it through
        // `createService` into `doResolveServices`, whose `RewindableGenerator` closure captures
        // it and runs long after `doGet` returned -- reading freed stack as the container.
        let mut captured: crate::fast_hash::FastSet<(String, String)> =
            crate::fast_hash::FastSet::default();
        let mut captured_concrete: crate::fast_hash::FastSet<(String, String)> =
            crate::fast_hash::FastSet::default();
        let mut property_bound: crate::fast_hash::FastSet<(String, String)> =
            crate::fast_hash::FastSet::default();
        for body in &bodies {
            for (param, by_ref) in &body.params {
                if !by_ref {
                    continue;
                }
                // A property binding ESCAPES but is not widened: the property keeps its own
                // declared representation, which the caller's cell already has.
                if binds_property_to_ref_param(&body.body, param)
                    || binds_array_element_to_ref_param(&body.body, param)
                {
                    property_bound.insert((body.scope.clone(), param.clone()));
                }
                let mut is_captured = false;
                for_each_call(&body.body, &mut |call| {
                    if let CallTarget::RefCapture(names) = call.target {
                        is_captured |= names.iter().any(|name| name == param);
                    }
                });
                if is_captured {
                    captured.insert((body.scope.clone(), param.clone()));
                    if concrete_by_declaration.contains(&(body.scope.clone(), param.clone())) {
                        captured_concrete.insert((body.scope.clone(), param.clone()));
                    }
                }
            }
        }

        let mut widened_set: crate::fast_hash::FastSet<(String, String)> =
            widened.iter().cloned().collect();
        for entry in &captured {
            if captured_concrete.contains(entry) {
                continue;
            }
            if widened_set.insert(entry.clone()) {
                widened.push(entry.clone());
            }
        }
        widened.extend(grow(&mut widened_set, &boxed_by_declaration));

        let mut escaping = captured;
        grow(&mut escaping, &crate::fast_hash::FastSet::default());
        grow(&mut property_bound, &crate::fast_hash::FastSet::default());
        (escaping, property_bound)
    }

    /// Rewrites every widened by-reference parameter's type in the resolved signatures, once all
    /// checking is done.
    ///
    /// The signature is the ABI, and by this point it is nothing else: every diagnostic that reads
    /// it has already run, so the DECLARED type has finished doing the one job only it can do —
    /// rejecting an argument PHP rejects, `parameter $i expects Int, got Str`. What EIR lowering
    /// needs from the same field afterwards is the cell's runtime REPRESENTATION, and for these
    /// parameters that is a boxed `Mixed` on both sides of the call. Publishing it here rather
    /// than threading a parallel table is what keeps the callee's slot, the call site's argument
    /// coercion and `ir_lower::expr::ref_place_args`'s adapter decision reading ONE fact: the
    /// adapter exists to bridge a boxed caller slot to a CONCRETE declared cell, and a cell that
    /// is no longer concrete must not get one — measured, the concrete `int` temporary it built
    /// made `adv("ab:cd", $p)` print a raw pointer where `php -n` prints `int(2)`.
    ///
    /// Runs only on the success path: a program with errors never reaches lowering, and leaving
    /// the signatures alone keeps every diagnostic quoting the declared type.
    pub(crate) fn publish_widened_ref_param_signatures(&mut self) {
        for (scope, param) in std::mem::take(&mut self.widened_ref_param_decls) {
            let Some((owner, method_name)) = scope.split_once("::") else {
                if let Some(signature) = self.functions.get_mut(&scope) {
                    widen_signature_param(signature, &param);
                }
                continue;
            };
            let key = php_symbol_key(method_name);
            // EVERY class that runs this body, not just the one that declares it. `ClassInfo` is
            // flattened per class, so a subclass carries its own copy of an inherited method's
            // signature — and a call site reads the RECEIVER's copy. Leaving a descendant's copy
            // at the declared type would hand `ir_lower::expr::ref_place_args` a concrete
            // `expected` for a cell the callee opens boxed, which is the adapter shape that prints
            // a raw pointer. `method_impl_classes` is the same map codegen uses to find a method's
            // implementation, so "runs this body" cannot mean two different things in two places.
            let targets: Vec<String> = self
                .classes
                .iter()
                .filter(|(class_name, info)| {
                    let implementer = info
                        .method_impl_classes
                        .get(&key)
                        .or_else(|| info.static_method_impl_classes.get(&key));
                    match implementer {
                        Some(implementer) => implementer == owner,
                        // No entry means the method is not inherited from anywhere: the class
                        // runs the body only if it IS the owner.
                        None => class_name.as_str() == owner,
                    }
                })
                .map(|(class_name, _)| class_name.clone())
                .collect();
            for class_name in targets {
                let Some(info) = self.classes.get_mut(&class_name) else {
                    continue;
                };
                for signature in info
                    .methods
                    .get_mut(&key)
                    .into_iter()
                    .chain(info.static_methods.get_mut(&key))
                {
                    widen_signature_param(signature, &param);
                }
            }
        }
    }

    /// Records every declared by-reference parameter of ONE body that the body cannot keep at its
    /// declared representation.
    fn collect_widened_ref_params(
        &self,
        scope: &str,
        params: &[(String, Option<TypeExpr>, bool)],
        body: &[Stmt],
        widened: &mut Vec<(String, String)>,
    ) {
        let by_ref_declared: Vec<(&str, PhpType)> = params
            .iter()
            .filter(|(_, type_expr, by_ref)| *by_ref && type_expr.is_some())
            .filter_map(|(name, type_expr, _)| {
                let declared = self
                    .resolve_type_expr(type_expr.as_ref()?, Span::dummy())
                    .ok()?;
                Some((name.as_str(), declared))
            })
            .collect();
        if by_ref_declared.is_empty() {
            return;
        }
        let element_keys: Vec<String> = by_ref_declared
            .iter()
            .map(|(name, _)| element_write_bucket(name))
            .collect();
        // `$a =& $p` makes `$a` the same cell: a store through it is a store into the parameter
        // (`function t(int &$x) { $a =& $x; $a = "s"; }`). Every local linked to a parameter by
        // such a binding, in either direction and transitively, collects its stores for it.
        let alias_groups = by_ref_alias_groups(
            body,
            by_ref_declared.iter().map(|(name, _)| *name).collect(),
        );
        let mut stores: HashMap<&str, Vec<&Expr>> = HashMap::default();
        for (name, _) in &by_ref_declared {
            stores.insert(name, Vec::new());
        }
        for key in &element_keys {
            stores.insert(key.as_str(), Vec::new());
        }
        for (_, aliases) in &alias_groups {
            for alias in aliases {
                stores.entry(alias.as_str()).or_default();
            }
        }
        collect_local_stores(body, &mut stores);
        // A `use (&$p)` closure writes the PARAMETER's own cell, so its stores are stores into the
        // parameter: `static function () use (&$options): void { $options = null; }` on an
        // `array &$options` needs the boxed cell on both sides of the call, as a store in the
        // body itself does. The closure body is a scope of its own, so it is walked separately.
        {
            let mut captured_stores: Vec<(&str, Vec<&Expr>)> = Vec::new();
            crate::parser::ast::visit::walk_nodes(body, &mut |node| {
                let crate::parser::ast::visit::Node::Expr(expr) = node else {
                    return;
                };
                let ExprKind::Closure { capture_refs, body: closure_body, .. } = &expr.kind else {
                    return;
                };
                let mut inner: HashMap<&str, Vec<&Expr>> = HashMap::default();
                for name in capture_refs {
                    if by_ref_declared.iter().any(|(param, _)| *param == name.as_str()) {
                        inner.insert(name.as_str(), Vec::new());
                    }
                }
                if inner.is_empty() {
                    return;
                }
                collect_local_stores(closure_body, &mut inner);
                captured_stores.extend(inner);
            });
            for (name, values) in captured_stores {
                stores.entry(name).or_default().extend(values);
            }
        }
        // A `array &$p` parameter's callers may hand it a HASH (`function f(array $params)` fed a
        // `['id' => 1]` route-parameter map hands it on). The indexed-only builtins below rebuild
        // or drop entries by POSITION and renumber integer keys, so over hash storage they read
        // the header as a list: `array_shift`/`array_pop` answered garbage and `array_splice`,
        // `array_unshift`, `sort`, `rsort` and `usort` took a bus error. With the cell boxed the
        // same calls dispatch on the runtime kind, which is what `mixed &$p` already does.
        // Laravel's `ResolvesRouteDependencies::spliceIntoParameters(array &$parameters, ...)`.
        let mut positional_receivers: Vec<&str> = Vec::new();
        for_each_call(body, &mut |call| {
            let CallTarget::Function(name) = &call.target else {
                return;
            };
            if !POSITIONAL_ARRAY_BUILTINS
                .contains(&name.trim_start_matches('\\').to_ascii_lowercase().as_str())
            {
                return;
            }
            if let Some(ExprKind::Variable(receiver)) = call.args.first().map(|arg| &arg.kind) {
                positional_receivers.push(receiver.as_str());
            }
        });
        // No parameter is filtered out up front, including one already declared `mixed`: the
        // predicate below answers `false` for it (`mixed` merges everything and keeps its own
        // representation), and a declared UNION must NOT be filtered out on the strength of
        // having a boxed representation — `?string &$args` assigned `explode`'s array is exactly
        // `ProxyHelper::exportParameters`, whose cell is boxed already and whose BINDING the
        // checker still refuses.
        let locals =
            self.infer_scalar_locals(params, body, scope.split_once("::").map(|(class, _)| class));
        for (name, declared) in by_ref_declared {
            let aliases: &[String] = alias_groups
                .iter()
                .find(|(parameter, _)| *parameter == name)
                .map_or(&[], |(_, aliases)| aliases.as_slice());
            let store_ctx = StoreCtx {
                params,
                class: scope.split_once("::").map(|(class, _)| class),
                locals: &locals.types,
                unreliable: &locals.unreliable,
            };
            let values: Vec<&Expr> = std::iter::once(name)
                .chain(aliases.iter().map(String::as_str))
                .filter_map(|member| stores.get(member))
                .flatten()
                .copied()
                .collect();
            // A raw plain-scalar cell has room for that scalar alone, and php lets the body store
            // anything: a value whose type this pass cannot name may be a string or a float
            // (`$x = $arr['k']`, `$x = f()`), and read back as `int(0)` through the raw cell. The
            // answer is to widen, not to guess; the shapes that are cheap to name below keep the
            // common counters and cursors raw.
            let unnamed_store = matches!(
                declared,
                PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str
            ) && values
                .iter()
                .any(|value| self.stored_value_type(value, &store_ctx).is_none());
            if unnamed_store && std::env::var_os("ELEPHC_TRACE_REF_WIDEN").is_some() {
                for value in &values {
                    if self.stored_value_type(value, &store_ctx).is_none() {
                        let shape: String = format!("{:?}", value.kind).chars().take(110).collect();
                        eprintln!("[ref-widen-unnamed] {scope} ${name} line {}: {shape}", value.span.line);
                    }
                }
            }
            let widens = unnamed_store
                || values
                    .iter()
                    .filter_map(|value| self.stored_value_type(value, &store_ctx))
                    .any(|stored| self.store_leaves_declared_representation(&declared, &stored));
            // A string-keyed ELEMENT write is a store too: it promotes an indexed array to a hash,
            // and the promoted hash is what the caller's cell receives. With the declaration still
            // saying "indexed", the next entry re-promoted a hash as if it were a list and
            // corrupted it -- Symfony's recursive
            // `DefinitionErrorExceptionPass::isErrorForRuntime(string $id, array &$visitedIds)`
            // writing `$visitedIds[$id]`.
            let promotes_to_hash = matches!(declared.codegen_repr(), PhpType::Array(_))
                && stores
                    .get(element_write_bucket(name).as_str())
                    .into_iter()
                    .flatten()
                    .any(|index| index_is_string_key(index, params));
            let positional_on_array = matches!(declared.codegen_repr(), PhpType::Array(_))
                && positional_receivers.contains(&name);
            if widens || promotes_to_hash || positional_on_array {
                widened.push((scope.to_string(), name.to_string()));
            }
        }
    }

    /// Returns whether storing `stored` into a `declared` cell takes it off the declaration's
    /// runtime REPRESENTATION.
    ///
    /// The merge is `Checker::merged_assignment_type`, the same one the assignment itself will
    /// run, so this cannot answer differently from the checker about what the name ends up
    /// holding. What is compared afterwards is not the type but the `codegen_repr`, because that
    /// is the only thing the cell has to be able to hold: a nullable `?string` merges `null` and
    /// `string` without leaving `Str` storage, an `int` merges `int` and stays, and both keep
    /// their raw cell. A merge that comes back `None` — `?string` against `explode`'s array — or
    /// one that lands on a different representation — `int` against `strpos`, whose registered
    /// return type is `mixed` — is what needs a boxed one.
    ///
    /// The acceptance predicates are deliberately NOT the test. `Checker::types_compatible` and
    /// `Checker::type_accepts` are gradual: they answer `true` for `mixed` against every scalar,
    /// which is right for a call boundary that will narrow at runtime and wrong for a reference
    /// cell that has to STORE the value.
    fn store_leaves_declared_representation(&self, declared: &PhpType, stored: &PhpType) -> bool {
        // An UNKNOWN value stored into a declared UNION. The union's cell is boxed already, so
        // this widens nothing at runtime — it only stops the body's binding rule from refusing a
        // store it cannot see the type of, which for a union `merged_assignment_type` does for
        // every value the union does not literally contain. `ProxyHelper::exportParameters`'
        // `?string &$args` is the shape: `$args = \explode(", ", $args, 2)` is
        // `cannot reassign $args from string|null to array<string>`, and the registered return
        // type of `explode` is the same coarse `mixed` every builtin whose real return type is a
        // union carries here (the precise one lives in a `check` hook that needs a call context
        // this pass has not got). A declared `mixed` is excluded because it already merges
        // everything, and a CONCRETE declaration is excluded because widening it really would
        // change the ABI — that needs the representation evidence below, not a shrug.
        if matches!(stored, PhpType::Mixed)
            && declared.codegen_repr() == PhpType::Mixed
            && !matches!(declared, PhpType::Mixed)
        {
            return true;
        }
        // A container pointer has no null: `array &$options` then `$options = null;`, which is how
        // `AmpResponse::generateResponse()` drops what the request no longer needs.
        if matches!(stored, PhpType::Void)
            && matches!(declared.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. })
        {
            return true;
        }
        // A plain scalar declaration is a raw cell with room for that scalar only. php checks a
        // by-reference parameter's type on entry and then lets the body store ANYTHING, so a
        // store of any other known type (null, a string into an `int`, an int into a `float`)
        // has no place in it: the cell would read null back as its sentinel
        // (`int(9223372036854775806)`) or lose the value's type. An UNKNOWN (`mixed`) store
        // keeps the evidence rule below.
        if matches!(
            declared,
            PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str
        )
            && !matches!(stored, PhpType::Mixed)
            && stored != declared
        {
            return true;
        }
        match self.merged_assignment_type(declared, stored) {
            None => true,
            // An UNKNOWN value stored into a declared CONTAINER is not evidence. `mixed` is what
            // every builtin whose real return type this pass cannot reach carries here, and for a
            // container that is nearly always the same kind of container coming back:
            // `function __elephc_usort_mixed(array &$values, …) { $values = \array_values($values); }`
            // — the compiler's own sort prelude — was boxed on the strength of `array_values`'
            // registered `mixed`, which turned an array cell into a `Mixed` one under callers and
            // a runtime that both expect a container pointer, and `usort` over objects segfaulted
            // (`codegen::arrays::callbacks::test_usort_objects_typed_comparator`).
            //
            // A raw SCALAR cell is the opposite case and keeps the evidence: it is a register or a
            // pair with no room for a tag, so an unknown value genuinely cannot live in it, and
            // that is `int &$i` against `\strpos` — the shape this whole pass exists for. The
            // asymmetry is about what the representation can HOLD, not about how sure the pass is.
            Some(merged) => {
                merged.codegen_repr() != declared.codegen_repr()
                    && (!matches!(stored, PhpType::Mixed) || declared_is_raw_scalar(declared))
            }
        }
    }

    /// Returns the type a body stores, or `None` when this pass cannot name it.
    ///
    /// Deliberately narrow: a value whose type is only known once the body is really checked is
    /// NOT evidence, because the cost of missing one is the pre-existing hard error while the cost
    /// of guessing one wrong is a boxed cell on both sides of every call. The shapes answered here
    /// are the ones whose type is a property of the callee's own declaration rather than of the
    /// surrounding flow — a literal, a cast, a concatenation, a container literal, a constructor,
    /// and a call whose signature is already registered (every builtin, and a user function or
    /// method that DECLARED its return type).
    pub(super) fn stored_value_type(&self, value: &Expr, ctx: &StoreCtx<'_>) -> Option<PhpType> {
        use crate::parser::ast::BinOp;
        match &value.kind {
            // A parameter reads as its DECLARED type: the call boundary validated it on entry.
            ExprKind::Variable(name) => {
                if let Some(local) = ctx.locals.get(name) {
                    return Some(local.clone());
                }
                if ctx.unreliable.contains(name) {
                    return None;
                }
                let (_, type_expr, _) = ctx.params.iter().find(|(param, _, _)| param == name)?;
                self.resolve_type_expr(type_expr.as_ref()?, value.span).ok()
            }
            // A method with a DECLARED return type: `$this->m()`, `self::m()`, `Foo::m()`.
            ExprKind::MethodCall { object, method, .. } if matches!(object.kind, ExprKind::This) => {
                let sig = self.classes.get(ctx.class?)?.methods.get(&php_symbol_key(method))?;
                (sig.declared_return && !sig.by_ref_return).then(|| sig.return_type.clone())
            }
            ExprKind::StaticMethodCall { receiver, method, .. } => {
                use crate::parser::ast::StaticReceiver;
                let class = match receiver {
                    StaticReceiver::Named(name) => name.as_str().trim_start_matches('\\').to_string(),
                    StaticReceiver::Self_ | StaticReceiver::Static => ctx.class?.to_string(),
                    _ => return None,
                };
                let info = self.classes.get(&class)?;
                let key = php_symbol_key(method);
                let sig = info.static_methods.get(&key).or_else(|| info.methods.get(&key))?;
                (sig.declared_return && !sig.by_ref_return).then(|| sig.return_type.clone())
            }
            ExprKind::BinaryOp { left, op, right } => match op {
                BinOp::Add | BinOp::Sub | BinOp::Mul => {
                    let left = self.stored_value_type(left, ctx)?;
                    let right = self.stored_value_type(right, ctx)?;
                    match (left, right) {
                        (PhpType::Int, PhpType::Int) => Some(PhpType::Int),
                        (PhpType::Float, PhpType::Int | PhpType::Float)
                        | (PhpType::Int, PhpType::Float) => Some(PhpType::Float),
                        _ => None,
                    }
                }
                BinOp::Concat => Some(PhpType::Str),
                BinOp::Mod | BinOp::Spaceship => Some(PhpType::Int),
                BinOp::BitAnd
                | BinOp::BitOr
                | BinOp::BitXor
                | BinOp::ShiftLeft
                | BinOp::ShiftRight => {
                    // Bitwise operators on two strings yield a string, so both must be ints.
                    let left = self.stored_value_type(left, ctx)?;
                    let right = self.stored_value_type(right, ctx)?;
                    (left == PhpType::Int && right == PhpType::Int).then_some(PhpType::Int)
                }
                BinOp::Eq
                | BinOp::NotEq
                | BinOp::StrictEq
                | BinOp::StrictNotEq
                | BinOp::Lt
                | BinOp::Gt
                | BinOp::LtEq
                | BinOp::GtEq
                | BinOp::And
                | BinOp::Or
                | BinOp::Xor => Some(PhpType::Bool),
                _ => None,
            },
            ExprKind::Not(_) | ExprKind::InstanceOf { .. } => Some(PhpType::Bool),
            ExprKind::Negate(inner) => match self.stored_value_type(inner, ctx)? {
                numeric @ (PhpType::Int | PhpType::Float) => Some(numeric),
                _ => None,
            },
            ExprKind::Ternary { then_expr, else_expr, .. } => {
                let then_type = self.stored_value_type(then_expr, ctx)?;
                (then_type == self.stored_value_type(else_expr, ctx)?).then_some(then_type)
            }
            // A DECLARED property of the enclosing class: its type is the declaration's.
            ExprKind::PropertyAccess { object, property }
                if matches!(object.kind, ExprKind::This) =>
            {
                let class = self.classes.get(ctx.class?)?;
                if !class.declared_properties.contains(property) {
                    return None;
                }
                let (_, declared) = class.properties.iter().find(|(name, _)| name == property)?;
                (!matches!(declared, PhpType::Mixed)).then(|| declared.clone())
            }
            ExprKind::StringLiteral(_) => Some(PhpType::Str),
            ExprKind::IntLiteral(_) => Some(PhpType::Int),
            ExprKind::FloatLiteral(_) => Some(PhpType::Float),
            ExprKind::BoolLiteral(_) => Some(PhpType::Bool),
            ExprKind::Null => Some(PhpType::Void),
            ExprKind::ArrayLiteral(_) => Some(PhpType::Array(Box::new(PhpType::Mixed))),
            ExprKind::ArrayLiteralAssoc(_) => Some(PhpType::AssocArray {
                key: Box::new(PhpType::Mixed),
                value: Box::new(PhpType::Mixed),
            }),
            ExprKind::Cast { target, .. } => match target {
                crate::parser::ast::CastType::String => Some(PhpType::Str),
                crate::parser::ast::CastType::Int => Some(PhpType::Int),
                crate::parser::ast::CastType::Float => Some(PhpType::Float),
                crate::parser::ast::CastType::Bool => Some(PhpType::Bool),
                crate::parser::ast::CastType::Array => {
                    Some(PhpType::Array(Box::new(PhpType::Mixed)))
                }
                _ => None,
            },
            ExprKind::NewObject { class_name, .. } => {
                Some(PhpType::Object(class_name.as_str().to_string()))
            }
            ExprKind::Clone(inner) => self.stored_value_type(inner, ctx),
            ExprKind::ErrorSuppress(inner) => self.stored_value_type(inner, ctx),
            ExprKind::FunctionCall { name, .. } => {
                let key = php_symbol_key(name.trim_start_matches('\\'));
                if let Some(signature) = crate::types::builtin_call_sig(&key) {
                    return Some(signature.return_type);
                }
                let canonical = self
                    .canonical_function_name_folded(name)
                    .unwrap_or_else(|| name.to_string());
                // Only a DECLARED return type is a fact about the callee. An inferred one is a
                // fact about a walk that has not happened yet.
                let declaration = self.fn_decls.get(&canonical)?;
                let return_type = declaration.return_type.clone()?;
                self.resolve_type_expr(&return_type, value.span).ok()
            }
            _ => None,
        }
    }
}

/// What the body around a store lets [`Checker::stored_value_type`] read off the syntax: the
/// parameters' declarations, and the class a `$this->p` read names.
pub(super) struct StoreCtx<'a> {
    pub(super) params: &'a [(String, Option<TypeExpr>, bool)],
    pub(super) class: Option<&'a str>,
    /// Plain locals and by-value parameters whose scalar type the body's own stores prove
    /// (`Checker::infer_scalar_locals`).
    pub(super) locals: &'a HashMap<String, PhpType>,
    /// By-value parameters the body overwrites or hands away: their declaration says nothing.
    pub(super) unreliable: &'a crate::fast_hash::FastSet<String>,
}

/// For each by-reference parameter, the locals a `$a =& $b` between plain locals links to it, in
/// either direction and transitively. Only the statement form binds here; closure bodies are not
/// descended into, as everywhere in this pass.
pub(super) fn by_ref_alias_groups<'a>(body: &[Stmt], parameters: Vec<&'a str>) -> Vec<(&'a str, Vec<String>)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    crate::parser::ast::visit::walk_nodes(body, &mut |node| {
        if let crate::parser::ast::visit::Node::Stmt(stmt) = node {
            if let StmtKind::RefAssign { target, source } = &stmt.kind {
                if let ExprKind::Variable(source) = &source.kind {
                    pairs.push((target.to_string(), source.clone()));
                }
            }
        }
    });
    if pairs.is_empty() {
        return Vec::new();
    }
    parameters
        .into_iter()
        .map(|parameter| {
            let mut group: Vec<String> = Vec::new();
            let mut frontier: Vec<String> = vec![parameter.to_string()];
            while let Some(current) = frontier.pop() {
                for (target, source) in &pairs {
                    let other = if *source == current {
                        target
                    } else if *target == current {
                        source
                    } else {
                        continue;
                    };
                    if other != parameter && !group.contains(other) {
                        group.push(other.clone());
                        frontier.push(other.clone());
                    }
                }
            }
            (parameter, group)
        })
        .collect()
}

/// Collects every statement-form assignment `$name = <expr>` for the tracked names, at any
/// conditional depth.
///
/// Depth is irrelevant to this question: a widening keeps the slot and boxes it, so it is sound on
/// the taken and the untaken path alike — the same reason `Checker::local_binding_is_widenable`
/// drops the conditional-depth condition the kill needs. Closure bodies are not descended into
/// (see [`Checker::scan_widened_ref_params`]), and neither are nested function or class
/// declarations, whose parameters are their own scope's.
fn collect_local_stores<'a>(stmts: &'a [Stmt], out: &mut HashMap<&str, Vec<&'a Expr>>) {
    for stmt in stmts {
        collect_local_stores_in_stmt(stmt, out);
    }
}

/// Walks one statement and the executable bodies nested inside it.
fn collect_local_stores_in_stmt<'a>(stmt: &'a Stmt, out: &mut HashMap<&str, Vec<&'a Expr>>) {
    match &stmt.kind {
        StmtKind::ArrayAssign { array, index, value } => {
            if let Some(indexes) = out.get_mut(element_write_bucket(array).as_str()) {
                indexes.push(index);
            }
            collect_local_stores_in_expr(index, out);
            collect_local_stores_in_expr(value, out);
        }
        StmtKind::Assign { name, value } | StmtKind::TypedAssign { name, value, .. } => {
            if let Some(values) = out.get_mut(name.as_str()) {
                values.push(value);
            }
            collect_local_stores_in_expr(value, out);
        }
        StmtKind::ExprStmt(expr) | StmtKind::Echo(expr) | StmtKind::Throw(expr) => {
            collect_local_stores_in_expr(expr, out)
        }
        StmtKind::Return(Some(expr)) => collect_local_stores_in_expr(expr, out),
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            collect_local_stores_in_expr(condition, out);
            collect_local_stores(then_body, out);
            for (clause_condition, body) in elseif_clauses {
                collect_local_stores_in_expr(clause_condition, out);
                collect_local_stores(body, out);
            }
            if let Some(body) = else_body {
                collect_local_stores(body, out);
            }
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            collect_local_stores_in_expr(condition, out);
            collect_local_stores(body, out);
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            if let Some(init) = init {
                collect_local_stores_in_stmt(init, out);
            }
            if let Some(condition) = condition {
                collect_local_stores_in_expr(condition, out);
            }
            if let Some(update) = update {
                collect_local_stores_in_stmt(update, out);
            }
            collect_local_stores(body, out);
        }
        StmtKind::Foreach { array, body, .. } => {
            collect_local_stores_in_expr(array, out);
            collect_local_stores(body, out);
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            collect_local_stores_in_expr(subject, out);
            for (values, body) in cases {
                for value in values {
                    collect_local_stores_in_expr(value, out);
                }
                collect_local_stores(body, out);
            }
            if let Some(body) = default {
                collect_local_stores(body, out);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            collect_local_stores(try_body, out);
            for catch in catches {
                collect_local_stores(&catch.body, out);
            }
            if let Some(body) = finally_body {
                collect_local_stores(body, out);
            }
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => collect_local_stores(body, out),
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            collect_local_stores(then_body, out);
            if let Some(body) = else_body {
                collect_local_stores(body, out);
            }
        }
        _ => {}
    }
}

/// Walks the statement lists an expression carries, for the assignment forms that live there.
///
/// An `$x = …` written in EXPRESSION position (`$a = $x = f();`, `while ($x = next())`) is an
/// `ExprKind::Assignment`, not a `StmtKind::Assign`, and it stores through the reference just the
/// same.
fn collect_local_stores_in_expr<'a>(expr: &'a Expr, out: &mut HashMap<&str, Vec<&'a Expr>>) {
    match &expr.kind {
        ExprKind::Assignment {
            target,
            value,
            prelude,
            ..
        } => {
            collect_local_stores(prelude, out);
            if let ExprKind::Variable(name) = &target.kind {
                if let Some(values) = out.get_mut(name.as_str()) {
                    values.push(value);
                }
            }
            if let ExprKind::ArrayAccess { array, index } = &target.kind {
                if let ExprKind::Variable(name) = &array.kind {
                    if let Some(indexes) = out.get_mut(element_write_bucket(name).as_str()) {
                        indexes.push(index);
                    }
                }
            }
            collect_local_stores_in_expr(value, out);
        }
        ExprKind::BinaryOp { left, right, .. } => {
            collect_local_stores_in_expr(left, out);
            collect_local_stores_in_expr(right, out);
        }
        // `$v[$k] ?? $v[$k] = f()` keeps its write in the DEFAULT arm, and Symfony writes its
        // memoized recursion exactly that way.
        ExprKind::NullCoalesce { value, default } | ExprKind::ShortTernary { value, default } => {
            collect_local_stores_in_expr(value, out);
            collect_local_stores_in_expr(default, out);
        }
        ExprKind::ArrayAccess { array, index } => {
            collect_local_stores_in_expr(array, out);
            collect_local_stores_in_expr(index, out);
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                collect_local_stores_in_expr(item, out);
            }
        }
        ExprKind::ArrayLiteralAssoc(pairs) => {
            for (key, value) in pairs {
                collect_local_stores_in_expr(key, out);
                collect_local_stores_in_expr(value, out);
            }
        }
        ExprKind::NewObject { args, .. } => {
            for arg in args {
                collect_local_stores_in_expr(arg, out);
            }
        }
        ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Cast { expr: inner, .. } => collect_local_stores_in_expr(inner, out),
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_local_stores_in_expr(condition, out);
            collect_local_stores_in_expr(then_expr, out);
            collect_local_stores_in_expr(else_expr, out);
        }
        ExprKind::FunctionCall { args, .. } => {
            for arg in args {
                collect_local_stores_in_expr(arg, out);
            }
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            collect_local_stores_in_expr(object, out);
            for arg in args {
                collect_local_stores_in_expr(arg, out);
            }
        }
        ExprKind::StaticMethodCall { args, .. } => {
            for arg in args {
                collect_local_stores_in_expr(arg, out);
            }
        }
        _ => {}
    }
}

impl Checker {
    /// Returns the type a body's environment binds `param` to on entry.
    ///
    /// `PhpType::Mixed` for a by-reference parameter [`Checker::scan_widened_ref_params`] widened,
    /// and `declared` unchanged for everything else. Applied to the ENVIRONMENT only: the
    /// signature keeps the declared type, so a call site still reports
    /// `parameter $i expects Int, got Str` for an argument PHP rejects with a TypeError.
    pub(crate) fn widened_ref_param_env_type(
        &self,
        scope: &str,
        param: &str,
        declared: &PhpType,
    ) -> PhpType {
        if self.ref_param_is_widened(scope, param) {
            PhpType::Mixed
        } else {
            declared.clone()
        }
    }

    /// Whether some body binds a property to by-reference parameter `param` of `scope`, or,
    /// with no resolved callee, of any user callee.
    pub(crate) fn ref_param_is_property_bound(&self, scope: Option<&str>, param: &str) -> bool {
        match scope {
            Some(scope) => self
                .property_bound_ref_params
                .contains(&(folded_scope_key(scope), param.to_string())),
            None => self
                .property_bound_ref_params
                .iter()
                .any(|(_, bound)| bound == param),
        }
    }

    /// Returns whether `param`'s by-reference cell in `scope` was widened to boxed storage.
    pub(crate) fn ref_param_is_widened(&self, scope: &str, param: &str) -> bool {
        self.widened_ref_params
            .contains(&(folded_scope_key(scope), param.to_string()))
    }

    /// Returns the storage a CALL SITE must give the caller's variable for one by-reference
    /// parameter of `callee`.
    ///
    /// The declared type, except where the callee's body widens the parameter — there the cell is
    /// boxed and the caller's slot has to be boxed with it, or the callee's write lands in a slot
    /// that cannot hold it and the caller reads the box back as whatever its declared
    /// representation says. `None` for a callee this pass cannot name (a closure, a runtime
    /// callable, a `$f(...)`), which leaves the call on its pre-existing storage decision.
    pub(crate) fn effective_ref_param_type(
        &self,
        callee_scope: Option<&str>,
        param: &str,
        declared: &PhpType,
    ) -> PhpType {
        match callee_scope {
            Some(scope) => self.widened_ref_param_env_type(scope, param, declared),
            None => declared.clone(),
        }
    }

    /// Names the BODY that a `Class::method` call actually runs, for the widening lookup.
    ///
    /// An inherited method's body belongs to the class that DECLARED it, and that is the scope the
    /// pre-pass scanned — `$child->m($x)` where `m` comes from `Parent` has to ask about
    /// `Parent::m`. `method_impl_classes` is the same map codegen uses to find a method's
    /// implementation, so the two cannot drift; a method with no entry is answered against the
    /// receiver's own class, which is the non-inherited case.
    pub(crate) fn method_body_scope(&self, class_name: &str, method: &str) -> Option<String> {
        let class_name = class_name.trim_start_matches('\\');
        let info = self.classes.get(class_name)?;
        let key = php_symbol_key(method);
        let owner = info
            .method_impl_classes
            .get(&key)
            .or_else(|| info.static_method_impl_classes.get(&key))
            .map(String::as_str)
            .unwrap_or(class_name);
        Some(format!("{}::{}", owner, method))
    }
}

/// Case-folds a body scope key so a call site's spelling of the callee matches the declaration's.
///
/// PHP function and class/method names are case-insensitive, and the scope key is built from the
/// DECLARATION on one side and from the CALL on the other. `php_symbol_key` is applied per segment
/// so `Foo::Bar` and `foo::bar` agree without `Foo::bar` colliding with a function named `foo::bar`
/// (which cannot exist).
pub(crate) fn folded_scope_key(scope: &str) -> String {
    match scope.split_once("::") {
        Some((class, method)) => {
            format!("{}::{}", php_symbol_key(class), php_symbol_key(method))
        }
        None => php_symbol_key(scope),
    }
}

/// Extends every widened by-reference parameter to the same parameter of every method that
/// overrides, or is overridden by, the widened one.
///
/// A virtual call is typed against the ANCESTOR (`abstract protected function getType(string
/// &$value)` called as `$this->getType($v)`), so the caller hands the cell its declaration asks
/// for, while an override that stores another type through the reference (Doctrine's lexer assigns
/// `(int) $value`) had widened ITS parameter to a boxed cell and read the caller's raw string slot
/// as a box. Caller and every implementation must agree on the boxed cell, abstract declarations
/// included: `widened` records the abstract and sibling methods' parameters too. The parameter is
/// matched by POSITION, since an override may rename it.
fn widen_override_families(classes: &[FlattenedClass], widened: &mut Vec<(String, String)>) {
    let parents: HashMap<String, String> = classes
        .iter()
        .filter_map(|class| {
            class.extends.as_ref().map(|parent| {
                (
                    php_symbol_key(class.name.trim_start_matches('\\')),
                    php_symbol_key(parent.trim_start_matches('\\')),
                )
            })
        })
        .collect();
    let chain = |class: &str| -> Vec<String> {
        let mut out = vec![php_symbol_key(class.trim_start_matches('\\'))];
        while let Some(parent) = parents.get(out.last().expect("chain starts non-empty")) {
            if out.contains(parent) {
                break;
            }
            out.push(parent.clone());
        }
        out
    };
    // (class, lowercase method, scope, by-reference parameters by position)
    let mut methods: Vec<(String, String, String, Vec<(String, bool)>)> = Vec::new();
    for class in classes {
        for method in &class.methods {
            if !method.params.iter().any(|(_, _, _, by_ref)| *by_ref) {
                continue;
            }
            methods.push((
                class.name.clone(),
                method.name.to_ascii_lowercase(),
                format!("{}::{}", class.name, method.name),
                method.params.iter().map(|(name, _, _, by_ref)| (name.clone(), *by_ref)).collect(),
            ));
        }
    }
    let mut known: crate::fast_hash::FastSet<(String, String)> = widened.iter().cloned().collect();
    loop {
        let mut added = Vec::new();
        for (scope, param) in known.iter() {
            let Some((class, method, _, params)) = methods.iter().find(|entry| &entry.2 == scope)
            else {
                continue;
            };
            let Some(position) = params.iter().position(|(name, _)| name == param) else {
                continue;
            };
            let class_chain = chain(class);
            for (other_class, other_method, other_scope, other_params) in &methods {
                if other_method != method || other_scope == scope {
                    continue;
                }
                let related = class_chain.contains(&php_symbol_key(other_class.trim_start_matches('\\')))
                    || chain(other_class).contains(&php_symbol_key(class.trim_start_matches('\\')));
                if !related {
                    continue;
                }
                if let Some((name, true)) = other_params.get(position) {
                    let entry = (other_scope.clone(), name.clone());
                    if !known.contains(&entry) {
                        added.push(entry);
                    }
                }
            }
        }
        if added.is_empty() {
            break;
        }
        for entry in added {
            if known.insert(entry.clone()) {
                widened.push(entry);
            }
        }
    }
}

/// Replaces one named parameter's type with boxed `Mixed` in a resolved signature.
fn widen_signature_param(signature: &mut crate::types::FunctionSig, param: &str) {
    for (name, ty) in &mut signature.params {
        if name == param {
            *ty = PhpType::Mixed;
        }
    }
}

/// Returns whether a declared type's cell is a raw scalar — a register or a register pair with no
/// room for a runtime tag.
///
/// `TaggedScalar` is included: a nullable integer carries its tag in a second word rather than in a
/// box, so it can no more hold an arbitrary value than a bare `int` can.
/// Names the bucket that collects the INDEX expressions of `$name[...] = …` writes.
///
/// Shares the store map with the whole-variable stores; a NUL cannot appear in a PHP variable
/// name, so the bucket can never collide with a real one.
fn element_write_bucket(name: &str) -> String {
    format!("{name}\u{0}[]")
}

/// Returns whether an element write's key is a string this pass can see without checking the body.
///
/// A literal, a concatenation, or a parameter declared `string`. A numeric string literal is an
/// integer key in PHP (`$a["1"]` writes key 1), so it keeps a list a list and is not counted.
fn index_is_string_key(index: &Expr, params: &[(String, Option<TypeExpr>, bool)]) -> bool {
    match &index.kind {
        ExprKind::StringLiteral(value) => value.parse::<i64>().is_err(),
        ExprKind::BinaryOp {
            op: crate::parser::ast::BinOp::Concat,
            ..
        } => true,
        ExprKind::Variable(name) => params
            .iter()
            .any(|(param, type_expr, _)| param == name && matches!(type_expr, Some(TypeExpr::Str))),
        _ => false,
    }
}

fn declared_is_raw_scalar(declared: &PhpType) -> bool {
    matches!(
        declared.codegen_repr(),
        PhpType::Int
            | PhpType::Float
            | PhpType::Bool
            | PhpType::False
            | PhpType::Str
            | PhpType::TaggedScalar
    )
}

/// Returns whether a body binds a property to by-reference parameter `param`'s cell:
/// `$this->p = &$param`, which the parser spells as the pair `$this->p = $param;
/// $param = &$this->p;` (`parse_complex_ref_assignment`).
///
/// The property keeps the CALLER's reference for the object's whole life, exactly like a closure
/// capturing `use (&$param)`, so the parameter escapes: the caller must hand over a managed cell
/// that outlives the call, and the callee binds the property to that cell
/// (`ir_lower::stmt::param_property_reference`). Symfony's `ContainerConfigurator` and
/// `ServicesConfigurator` constructors share the loader's `$instanceof` this way.
pub(crate) fn binds_property_to_ref_param(body: &[Stmt], param: &str) -> bool {
    let mut found = false;
    crate::parser::ast::visit::walk_stmts(body, &mut |stmt| {
        found |= crate::parser::ast::visit::param_property_reference_pair(stmt).is_some_and(|(_, _, name)| name == param);
    });
    found
}

/// Returns whether a body stores a reference to by-reference parameter `param` into an array:
/// `$store[] = &$param`, `$store['k'] = &$param` or `[&$param]`.
///
/// The array keeps the CALLER's reference for as long as it lives, exactly like a property bound
/// to the parameter, so the caller must hand over a managed cell. A variable lent by its frame
/// address was released into a marker that incremented and later decremented a "header" in the
/// caller's stack: `keep($v)` with `function keep(&$r) { global $refs; $refs[] = &$r; }` ended
/// in `heap debug detected bad refcount` and a corrupted stack neighbour.
pub(crate) fn binds_array_element_to_ref_param(body: &[Stmt], param: &str) -> bool {
    let mut found = false;
    crate::parser::ast::visit::walk_nodes(body, &mut |node| {
        if let crate::parser::ast::visit::Node::Expr(expr) = node {
            if let ExprKind::ArrayReference(inner) = &expr.kind {
                found |= matches!(&inner.kind, ExprKind::Variable(name) if name == param);
            }
        }
    });
    found
}

/// One function or method body with its parameters, for the forwarding fixpoint.
struct RefBody<'a> {
    scope: String,
    class: Option<String>,
    params: Vec<(String, bool)>,
    body: std::borrow::Cow<'a, [Stmt]>,
}

/// Whose class a method call's receiver names, when the call says.
pub(super) enum ReceiverClass {
    /// `$this->m()`, `self::m()`, `static::m()`, `parent::m()`: the calling body's own chain.
    Own,
    /// `Foo::m()`.
    Named(String),
}

/// What a call reaches, as far as this pass can tell from syntax.
pub(super) enum CallTarget<'a> {
    Function(String),
    Method {
        method: String,
        receiver_class: Option<ReceiverClass>,
    },
    /// Not a call: a closure literal binding these enclosing variables by reference. Reported
    /// through the same walk because the escape analysis needs both from one body.
    RefCapture(&'a [String]),
}

/// One call site: its target and its positional arguments.
pub(super) struct CallSite<'a> {
    pub(super) target: CallTarget<'a>,
    pub(super) args: &'a [Expr],
}

/// By-reference array builtins that work by position and renumber integer keys, and so cannot
/// run over hash storage when their receiver's representation is the dense indexed one.
const POSITIONAL_ARRAY_BUILTINS: &[&str] = &[
    "array_shift",
    "array_unshift",
    "array_pop",
    "array_splice",
    "sort",
    "rsort",
    "usort",
];

/// Visits every call in a body, including calls nested in expressions and in nested statements.
///
/// Every statement and expression form is reached (`ast::visit::walk_nodes`, the walk the sibling
/// `binds_array_element_to_ref_param` uses): a hand-written subset missed a `use (&$param)` or a
/// forward inside a `[$a, $b] = f($p)`, a `yield`, a `match` arm or a property array write, and a
/// missed fact costs a wrong value. Closure bodies and nested declarations are not entered, for
/// the reason `collect_local_stores` gives: their variables are their own.
pub(super) fn for_each_call<'a>(stmts: &'a [Stmt], visit: &mut dyn FnMut(CallSite<'a>)) {
    use crate::parser::ast::visit::{walk_nodes, Node};
    // Pre-order: the nodes of a skipped body follow its owner, so they are counted off.
    let mut skip = 0usize;
    walk_nodes(stmts, &mut |node| {
        if skip > 0 {
            skip -= 1;
            return;
        }
        match node {
            Node::Stmt(stmt) => match &stmt.kind {
                StmtKind::FunctionDecl { body, .. } => skip = count_nodes(body),
                StmtKind::ClassDecl { methods, .. }
                | StmtKind::EnumDecl { methods, .. }
                | StmtKind::InterfaceDecl { methods, .. }
                | StmtKind::TraitDecl { methods, .. } => {
                    skip = methods.iter().map(|method| count_nodes(&method.body)).sum();
                }
                _ => {}
            },
            Node::Expr(expr) => {
                if let ExprKind::Closure { body, .. } = &expr.kind {
                    skip = count_nodes(body);
                }
                if let Some(site) = call_site_of_expr(expr) {
                    visit(site);
                }
            }
        }
    });
}

/// Counts the nodes `walk_nodes` reaches in `stmts`.
fn count_nodes(stmts: &[Stmt]) -> usize {
    let mut count = 0usize;
    crate::parser::ast::visit::walk_nodes(stmts, &mut |_| count += 1);
    count
}

/// The call (or by-reference capture) one expression node is, when it is one.
fn call_site_of_expr(expr: &Expr) -> Option<CallSite<'_>> {
    use crate::parser::ast::StaticReceiver;
    match &expr.kind {
        ExprKind::FunctionCall { name, args } => {
            Some(CallSite {
                target: CallTarget::Function(name.as_str().to_string()),
                args,
            })
        }
        ExprKind::MethodCall {
            object,
            method,
            args,
        }
        | ExprKind::NullsafeMethodCall {
            object,
            method,
            args,
        } => {
            let receiver_class =
                matches!(object.kind, ExprKind::This).then_some(ReceiverClass::Own);
            Some(CallSite {
                target: CallTarget::Method {
                    method: method.clone(),
                    receiver_class,
                },
                args,
            })
        }
        ExprKind::StaticMethodCall {
            receiver,
            method,
            args,
        } => {
            let receiver_class = Some(match receiver {
                // A generic receiver is instantiated into an ordinary named one before type checking;
                // a template has no class to reach through.
                StaticReceiver::Generic(_) => unreachable!(
                    "StaticReceiver::Generic must be instantiated by generics::classes"
                ),
                StaticReceiver::Dynamic(_) => return None,
                StaticReceiver::Named(name) => {
                    ReceiverClass::Named(name.as_str().trim_start_matches('\\').to_string())
                }
                StaticReceiver::Self_ | StaticReceiver::Static | StaticReceiver::Parent => {
                    ReceiverClass::Own
                }
            });
            Some(CallSite {
                target: CallTarget::Method {
                    method: method.clone(),
                    receiver_class,
                },
                args,
            })
        }
        // `new Foo(...)` runs `Foo::__construct`, and a constructor is where a by-reference
        // parameter is most often kept (`$this->p = &$param`).
        ExprKind::NewObject { class_name, args } => {
            Some(CallSite {
                target: CallTarget::Method {
                    method: "__construct".to_string(),
                    receiver_class: Some(ReceiverClass::Named(
                        class_name.as_str().trim_start_matches('\\').to_string(),
                    )),
                },
                args,
            })
        }
        // The body is not entered (see `for_each_call`), but the capture list belongs to the
        // enclosing body: `use (&$x)` binds the enclosing `$x`'s cell into the closure.
        ExprKind::Closure { capture_refs, .. } if !capture_refs.is_empty() => {
            Some(CallSite {
                target: CallTarget::RefCapture(capture_refs),
                args: &[],
            })
        }
        _ => None,
    }
}
