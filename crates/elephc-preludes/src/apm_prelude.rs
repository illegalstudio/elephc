//! Purpose:
//! Transaction boundaries outside HTTP for a build that carries transaction
//! monitoring (`--with-apm`, `--with-monitoring`): the methods whose every
//! call is a transaction of its own get their body wrapped so the probe
//! counts it, without a line of the application or its vendors changed.
//!
//! Called from:
//! - `crate::pipeline::compile()`, after `autoload::run`: the methods it wraps
//!   are mostly in vendor classes, which are part of the program only from
//!   there on. The declarations it adds are name-resolved on the way in.
//! - `crate::cli` (`check_transaction_target`), for `--apm-transaction`.
//!
//! Key details:
//! - Symfony Messenger: `Worker::handleMessage` is a message's whole life in
//!   a consumer — its handlers, its middleware, its acknowledgement — so each
//!   call is one transaction, named after the message's class
//!   (`MSG App\Message\SendEmail`). The worker catches a failing handler's
//!   exception itself and reports it by building a `WorkerMessageFailedEvent`
//!   during that call, so the event's constructor is what marks the message
//!   failed.
//! - `--apm-transaction Class::method` (or `function`) names any other
//!   boundary: each call is a transaction named `TXN Class::method`, failed
//!   when an exception leaves it. A generator is refused: a call only creates
//!   it, and its body runs while the caller iterates it. A method a class
//!   inherits is named by the class or trait that declares it, which the
//!   warning for an undeclared target names.
//! - The wrap is `begin; try { body } catch (\Throwable) { fail; rethrow }
//!   finally { end }`: the probe counts nothing unless the service was asked
//!   to count, and a transaction opened inside another counts nothing of its
//!   own (`elephc_probe_txn_begin`), so a message dispatched synchronously
//!   during a web request stays part of the request.

use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::{CType, Expr, Program, Stmt, StmtKind};
use crate::synthetic_class::{
    e_call, e_concat, e_int, e_method_call, e_str, e_var, extern_fn_unbound, internal_declarations,
    s_assign, s_expr, s_throw, s_try,
};

/// The Messenger class whose `handleMessage` handles one message.
const MESSENGER_WORKER: &str = "Symfony\\Component\\Messenger\\Worker";
/// The method of `MESSENGER_WORKER` each message goes through.
const MESSENGER_HANDLE: &str = "handleMessage";
/// The event the worker builds for a message whose handling failed.
const MESSENGER_FAILED_EVENT: &str = "Symfony\\Component\\Messenger\\Event\\WorkerMessageFailedEvent";

/// The HttpKernel class that turns an exception into an error response.
const HTTP_KERNEL: &str = "Symfony\\Component\\HttpKernel\\HttpKernel";
/// The method of `HTTP_KERNEL` every exception a request throws goes through.
const HTTP_KERNEL_HANDLE_THROWABLE: &str = "handleThrowable";

/// The variable the `--web` handler's catch-all catches into (`crate::web_prelude`), and the
/// one a catch-all that binds none is given: its catch notes the error of a request that
/// ends with an uncaught exception.
pub const WEB_CATCH_VAR: &str = "__elephc_exc";

/// The stem of the local holding the open transaction's token in a wrapped
/// body; the local itself is `generated_local_name`d, so PHP code cannot see it.
const TOKEN_VAR: &str = "__elephc_apm_txn";
/// The stem of the local the rethrown exception is caught into.
const ERROR_VAR: &str = "__elephc_apm_error";

/// What a transaction outside HTTP is named after, by kind: a message, a
/// named boundary. The page tells the kinds apart by these.
pub const MESSAGE_PREFIX: &str = "MSG ";
/// The prefix of a `--apm-transaction` boundary's name.
pub const BOUNDARY_PREFIX: &str = "TXN ";

/// Checks a `--apm-transaction` target: `Class::method`, or a function name.
pub fn check_transaction_target(target: &str) -> Result<(), String> {
    let valid = |name: &str| {
        let name = name.trim_start_matches('\\');
        !name.is_empty()
            && name.split('\\').all(|part| {
                part.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
                    && part.chars().all(|c| c.is_alphanumeric() || c == '_')
            })
    };
    match target.split_once("::") {
        Some((class, method)) if valid(class) && valid(method) && !method.contains('\\') => Ok(()),
        None if valid(target) => Ok(()),
        _ => Err("expected Class::method or a function name".to_string()),
    }
}

/// Wraps the transaction boundaries of `program`, when the build carries
/// transaction monitoring (`enabled`): Messenger's, and the `targets` the
/// command line named. Declares the probe entries the wraps call, only when
/// something was wrapped.
pub fn inject(program: Program, targets: &[String], enabled: bool) -> Result<Program, CompileError> {
    if !enabled {
        return Ok(program);
    }
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| inject_on_compiler_stack(program, targets))
}

/// The body of [`inject`], run on the stack `with_compiler_stack` sized.
fn inject_on_compiler_stack(mut program: Program, targets: &[String]) -> Result<Program, CompileError> {
    // The command line checked them; an embedder passing its own gets the same rule.
    for target in targets {
        if let Err(error) = check_transaction_target(target) {
            return Err(CompileError::new(elephc_chopper::syntax::span::Span::dummy(), &format!("--apm-transaction {target}: {error}")));
        }
    }
    let mut search = Search { targets, found: vec![false; targets.len()], refused: None, owners: Default::default() };
    let mut wrapped = rewrite(&mut program, &mut search);
    if let Some(refusal) = search.refused {
        return Err(CompileError::new(elephc_chopper::syntax::span::Span::dummy(), &refusal));
    }
    wrapped |= note_web_catches(&mut program);
    for (target, found) in targets.iter().zip(&search.found) {
        if !found {
            elephc_core::errors::sink::emit_line(
                elephc_core::errors::sink::LineSeverity::Warning,
                format!("warning: --apm-transaction {target}: {}", search.not_found(target)),
            );
        }
    }
    if !wrapped {
        return Ok(program);
    }
    let mut combined = elephc_core::hooks::resolve::get()(declarations())?;
    combined.extend(program);
    Ok(combined)
}

/// The probe entries a wrapped body calls (the probe archive is linked by
/// the build that enabled this pass).
fn declarations() -> Program {
    internal_declarations(|| {
        vec![
            extern_fn_unbound("elephc_probe_txn_begin").param("name", CType::Str).returns(CType::Int).build(),
            extern_fn_unbound("elephc_probe_txn_fail").param("token", CType::Int).build(),
            extern_fn_unbound("elephc_probe_txn_fail_current").build(),
            extern_fn_unbound("elephc_probe_txn_end")
                .param("token", CType::Int)
                .param("failed", CType::Int)
                .build(),
            extern_fn_unbound("elephc_probe_note_error")
                .param("class", CType::Str)
                .param("file", CType::Str)
                .param("line", CType::Int)
                .build(),
        ]
    })
}

/// A method an owner declares, as far as finding the body a call runs needs.
struct OwnMethod {
    /// The declared name.
    name: String,
    /// Whether it has a body: an abstract declaration runs none.
    has_body: bool,
    /// Whether it is private, which a subclass does not inherit.
    private: bool,
}

/// What declares a method: a class, an enum or a trait, with what it inherits
/// from (`Search::resolve`).
pub struct Owner {
    /// The declared name, without a leading `\`.
    name: String,
    /// The class it extends, lowercased.
    parent: Option<String>,
    /// The traits it uses, lowercased, in the order written.
    traits: Vec<String>,
    /// The `insteadof` and `as` adaptations of those uses.
    adaptations: Vec<elephc_chopper::syntax::parser::ast::TraitAdaptation>,
    /// The methods it declares.
    methods: Vec<OwnMethod>,
}

/// The body a call of a method runs: the class or trait declaring it, the
/// name it is declared under there, and whether the caller's class sees it
/// as private (a subclass of that class does not inherit it).
struct Resolved {
    owner: String,
    method: String,
    private: bool,
}

/// The `--apm-transaction` targets looked for in one program, and what the
/// walk found of them.
pub struct Search<'a> {
    /// The targets, `Class::method` or a function name.
    pub targets: &'a [String],
    /// Per target, whether a declaration it names was found.
    pub found: Vec<bool>,
    /// The first target refused, with why: a generator.
    pub refused: Option<String>,
    /// Every class, enum and trait seen, by lowercased name, for the warning
    /// naming where an inherited method is declared.
    pub owners: std::collections::HashMap<String, Owner>,
}

/// A class, trait or method name as `Search` keys it: lowercased, without a
/// leading `\`.
fn owner_key(name: &str) -> String {
    name.trim_start_matches('\\').to_ascii_lowercase()
}

impl Search<'_> {
    /// Records `name` (a class, enum or trait) with what it inherits from, the
    /// adaptations of its trait uses and the methods it declares.
    fn note_owner(&mut self, name: &str, parent: Option<&elephc_chopper::syntax::names::Name>, uses: &[elephc_chopper::syntax::parser::ast::TraitUse], methods: &[elephc_chopper::syntax::parser::ast::ClassMethod]) {
        let name = name.trim_start_matches('\\').to_string();
        let owner = Owner {
            parent: parent.map(|parent| owner_key(parent.as_str())),
            traits: uses.iter().flat_map(|used| &used.trait_names).map(|used| owner_key(used.as_str())).collect(),
            adaptations: uses.iter().flat_map(|used| used.adaptations.iter().cloned()).collect(),
            methods: methods
                .iter()
                .map(|method| OwnMethod {
                    name: method.name.clone(),
                    has_body: method.has_body,
                    private: matches!(method.visibility, elephc_chopper::syntax::parser::ast::Visibility::Private),
                })
                .collect(),
            name,
        };
        self.owners.insert(owner_key(&owner.name), owner);
    }

    /// The body a call of `method` on `class` runs, as PHP resolves it: the
    /// class's own declaration, then its traits (`insteadof` excluding one,
    /// `as` renaming one), then its parent's, whose private methods a subclass
    /// does not inherit. `None` when nothing known declares it with a body.
    fn resolve(&self, class: &str, method: &str) -> Option<Resolved> {
        self.resolve_in(&owner_key(class), method, &mut std::collections::HashSet::new())
    }

    /// [`Search::resolve`] from the owner keyed `key`, never visiting one
    /// twice (`seen`), so a cyclic hierarchy ends.
    fn resolve_in(&self, key: &str, method: &str, seen: &mut std::collections::HashSet<String>) -> Option<Resolved> {
        use elephc_chopper::syntax::parser::ast::TraitAdaptation;
        if !seen.insert(key.to_string()) {
            return None;
        }
        let owner = self.owners.get(key)?;
        if let Some(own) = owner.methods.iter().find(|own| same_name(&own.name, method)) {
            // Declared here: its own body, or none when it is abstract.
            return own.has_body.then(|| Resolved { owner: owner.name.clone(), method: own.name.clone(), private: own.private });
        }
        // An alias: `T::run as again`, or `run as again` naming no trait.
        for adaptation in &owner.adaptations {
            if let TraitAdaptation::Alias { trait_name, method: original, alias: Some(alias), visibility, .. } = adaptation {
                if !same_name(alias, method) {
                    continue;
                }
                let traits: Vec<String> = match trait_name {
                    Some(name) => vec![owner_key(name.as_str())],
                    None => owner.traits.clone(),
                };
                for used in traits {
                    if let Some(mut found) = self.resolve_in(&used, original, &mut seen.clone()) {
                        if let Some(visibility) = visibility {
                            found.private = matches!(visibility, elephc_chopper::syntax::parser::ast::Visibility::Private);
                        }
                        return Some(found);
                    }
                }
            }
        }
        // The traits it uses, but not one an `insteadof` excludes for this method.
        let excluded = |used: &str| {
            owner.adaptations.iter().any(|adaptation| {
                matches!(adaptation, TraitAdaptation::InsteadOf { method: chosen, instead_of, .. }
                    if same_name(chosen, method) && instead_of.iter().any(|other| owner_key(other.as_str()) == used))
            })
        };
        for used in owner.traits.iter().filter(|used| !excluded(used)) {
            if let Some(mut found) = self.resolve_in(used, method, &mut seen.clone()) {
                // `run as private` (or `T::run as protected`) changes the imported
                // method's visibility on this class without renaming it. The last one
                // written wins, as in trait flattening.
                if let Some(visibility) = owner.adaptations.iter().rev().find_map(|adaptation| match adaptation {
                    TraitAdaptation::Alias { trait_name, method: changed, alias: None, visibility: Some(visibility), .. }
                        if same_name(changed, method)
                            && trait_name.as_ref().is_none_or(|name| owner_key(name.as_str()) == *used) =>
                    {
                        Some(visibility)
                    }
                    _ => None,
                }) {
                    found.private = matches!(visibility, elephc_chopper::syntax::parser::ast::Visibility::Private);
                }
                return Some(found);
            }
        }
        // The parent's, unless private to it: a subclass does not inherit that.
        let parent = owner.parent.as_deref()?;
        self.resolve_in(parent, method, seen).filter(|found| !found.private)
    }

    /// Why `target` matched nothing: a method its class inherits, or takes
    /// from a trait under another name, names the class or trait to give
    /// instead; anything else is not declared.
    pub fn not_found(&self, target: &str) -> String {
        if let Some((class, method)) = target.split_once("::") {
            if let Some(found) = self.resolve(class, method).filter(|found| owner_key(&found.owner) != owner_key(class)) {
                let (owner, declared) = (&found.owner, &found.method);
                return format!(
                    "{class}::{method} runs the body of {owner}::{declared}: name {owner}::{declared} \
                     (it then counts the calls on every class that inherits or uses it)"
                );
            }
        }
        "no such method or function is declared in this program \
         (a method a class takes from a trait is named by its trait: Trait::method)"
            .to_string()
    }

    /// Refuses `target` (the first refusal is reported) for naming `name`, a
    /// generator: a call only creates it, so there is no call to time.
    fn refuse_generator(&mut self, target: &str, name: &str) {
        self.refused.get_or_insert_with(|| {
            format!(
                "--apm-transaction {target}: {name} is a generator. A call only creates the generator, and its body \
                 runs while the caller iterates it, so the call has no duration of its own to count. Name the method \
                 or function that iterates it instead"
            )
        });
    }
}

/// Wraps every boundary in `statements`, namespace blocks included; true
/// when anything was wrapped.
pub fn rewrite(statements: &mut [Stmt], search: &mut Search) -> bool {
    let mut wrapped = false;
    for stmt in statements.iter_mut() {
        match &mut stmt.kind {
            StmtKind::NamespaceBlock { body, .. } => wrapped |= rewrite(body, search),
            StmtKind::ClassDecl { name, extends, trait_uses, methods, .. } => {
                search.note_owner(name, extends.as_ref(), trait_uses, methods);
                let class = name.trim_start_matches('\\').to_string();
                for method in methods.iter_mut().filter(|method| method.has_body) {
                    // Once per method: a target naming Messenger's own boundary, or
                    // named twice, would nest two wraps whose inner begin opens
                    // nothing (review).
                    let mut boundary_wrapped = false;
                    if same_name(&class, MESSENGER_WORKER) && same_name(&method.name, MESSENGER_HANDLE) {
                        if let Some((envelope, ..)) = method.params.first() {
                            let message_class = e_call(
                                "\\get_class",
                                vec![e_method_call(e_var(envelope), "getMessage", vec![])],
                            );
                            let name = e_concat(e_str(MESSAGE_PREFIX), message_class);
                            method.body = wrap(std::mem::take(&mut method.body), name);
                            boundary_wrapped = true;
                            wrapped = true;
                        }
                    } else if same_name(&class, MESSENGER_FAILED_EVENT) && same_name(&method.name, "__construct") {
                        method.body.insert(0, s_expr(e_call("\\elephc_probe_txn_fail_current", vec![])));
                        // `(Envelope $envelope, string $receiverName, \Throwable $error)`: the
                        // handler's exception is the message's error.
                        if let Some((error, ..)) = method.params.get(2) {
                            method.body.insert(0, note_error(error));
                        }
                        wrapped = true;
                    } else if same_name(&class, HTTP_KERNEL) && same_name(&method.name, HTTP_KERNEL_HANDLE_THROWABLE) {
                        // Symfony answers a request's exception itself, with an error page: the
                        // probe counts it if that answer is a 5xx, not a 404.
                        if let Some((error, ..)) = method.params.first() {
                            method.body.insert(0, note_error(error));
                            wrapped = true;
                        }
                    }
                    wrapped |= wrap_named_method(&class, method, search, boundary_wrapped);
                }
            }
            // An enum's methods are named boundaries too, and so are a trait's,
            // under the trait's name: its body is what every class using it
            // runs (review).
            StmtKind::EnumDecl { name, trait_uses, methods, .. } | StmtKind::TraitDecl { name, trait_uses, methods, .. } => {
                search.note_owner(name, None, trait_uses, methods);
                let owner = name.trim_start_matches('\\').to_string();
                for method in methods.iter_mut().filter(|method| method.has_body) {
                    wrapped |= wrap_named_method(&owner, method, search, false);
                }
            }
            StmtKind::FunctionDecl { name, body, .. } => {
                let function = name.trim_start_matches('\\').to_string();
                let mut boundary_wrapped = false;
                let targets = search.targets;
                for (index, target) in targets.iter().enumerate() {
                    if !target.contains("::") && same_name(&function, target.trim_start_matches('\\')) {
                        search.found[index] = true;
                        if elephc_core::hooks::body_contains_yield::get()(body) {
                            search.refuse_generator(target, &function);
                        } else if !boundary_wrapped {
                            let label = format!("{BOUNDARY_PREFIX}{function}");
                            *body = wrap(std::mem::take(body), e_str(&label));
                            boundary_wrapped = true;
                            wrapped = true;
                        }
                    }
                }
            }
            // A declaration inside a block is declared when the block runs:
            // `if (!function_exists('f')) { function f() {} }`, a polyfill's
            // shape. Its boundaries are looked for there too (review: they
            // were reported missing and never counted).
            kind => {
                for body in nested_bodies(kind) {
                    wrapped |= rewrite(body, search);
                }
            }
        }
    }
    wrapped
}

/// The statement lists nested in a control statement, whose declarations run
/// when it runs it.
fn nested_bodies(kind: &mut StmtKind) -> Vec<&mut Vec<Stmt>> {
    match kind {
        StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
            let mut bodies = vec![then_body];
            bodies.extend(elseif_clauses.iter_mut().map(|(_, body)| body));
            bodies.extend(else_body.as_mut());
            bodies
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            let mut bodies = vec![then_body];
            bodies.extend(else_body.as_mut());
            bodies
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::Foreach { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => vec![body],
        StmtKind::Switch { cases, default, .. } => {
            let mut bodies: Vec<&mut Vec<Stmt>> = cases.iter_mut().map(|(_, body)| body).collect();
            bodies.extend(default.as_mut());
            bodies
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            let mut bodies = vec![try_body];
            bodies.extend(catches.iter_mut().map(|clause| &mut clause.body));
            bodies.extend(finally_body.as_mut());
            bodies
        }
        _ => Vec::new(),
    }
}

/// Wraps `method` of `owner` (a class, an enum or a trait) when a
/// `--apm-transaction` target names it, once however many do: not when it is
/// already a boundary (`already`), nor when it is a generator, which refuses
/// the target. True when it was wrapped.
fn wrap_named_method(
    owner: &str,
    method: &mut elephc_chopper::syntax::parser::ast::ClassMethod,
    search: &mut Search,
    already: bool,
) -> bool {
    let mut wrapped = already;
    let targets = search.targets;
    for (index, target) in targets.iter().enumerate() {
        let Some((target_owner, target_method)) = target.split_once("::") else {
            continue;
        };
        if same_name(owner, target_owner.trim_start_matches('\\')) && same_name(&method.name, target_method) {
            search.found[index] = true;
            if elephc_core::hooks::body_contains_yield::get()(&method.body) {
                search.refuse_generator(target, &format!("{owner}::{}", method.name));
            } else if !wrapped {
                let name = format!("{BOUNDARY_PREFIX}{owner}::{}", method.name);
                method.body = wrap(std::mem::take(&mut method.body), e_str(&name));
                wrapped = true;
            }
        }
    }
    wrapped && !already
}

/// `\elephc_probe_note_error(\get_class($var), $var->getFile(), $var->getLine());`: notes the
/// exception in `$var` as the error of the transaction it is failing.
fn note_error(var: &str) -> Stmt {
    s_expr(e_call(
        "\\elephc_probe_note_error",
        vec![
            e_call("\\get_class", vec![e_var(var)]),
            e_method_call(e_var(var), "getFile", vec![]),
            e_method_call(e_var(var), "getLine", vec![]),
        ],
    ))
}

/// Notes the error in every catch of a `--web` catch-all, wherever the web prelude put it:
/// the program's top level, or a function of the application adapter. Found by the call
/// they make (`web_prelude::answers_uncaught`), not by how their variable is named. True
/// when one was found.
fn note_web_catches(statements: &mut [Stmt]) -> bool {
    let mut noted = false;
    for stmt in statements.iter_mut() {
        if let StmtKind::Try { catches, .. } = &mut stmt.kind {
            for clause in catches.iter_mut().filter(|clause| crate::web_prelude::answers_uncaught(&clause.body)) {
                // The application adapter's catch binds nothing: the exception gets a name here.
                let var = clause.variable.get_or_insert_with(|| WEB_CATCH_VAR.to_string()).clone();
                clause.body.insert(0, note_error(&var));
                noted = true;
            }
        }
        match &mut stmt.kind {
            StmtKind::NamespaceBlock { body, .. } | StmtKind::FunctionDecl { body, .. } => noted |= note_web_catches(body),
            kind => {
                for body in nested_bodies(kind) {
                    noted |= note_web_catches(body);
                }
            }
        }
    }
    noted
}

/// PHP class, method and function names compare without regard to case.
fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The body counted as one transaction named `name`:
///
/// ```php
/// $__elephc_apm_txn = \elephc_probe_txn_begin(<name>);
/// try { <body> }
/// catch (\Throwable $__elephc_apm_error) { \elephc_probe_txn_fail($__elephc_apm_txn); throw $__elephc_apm_error; }
/// finally { \elephc_probe_txn_end($__elephc_apm_txn, 0); }
/// ```
pub fn wrap(body: Vec<Stmt>, name: Expr) -> Vec<Stmt> {
    let token = elephc_chopper::syntax::names::generated_local_name(TOKEN_VAR);
    let error = elephc_chopper::syntax::names::generated_local_name(ERROR_VAR);
    vec![
        s_assign(&token, e_call("\\elephc_probe_txn_begin", vec![name])),
        s_try(
            body,
            vec![(
                vec!["\\Throwable"],
                Some(&error),
                vec![
                    note_error(&error),
                    s_expr(e_call("\\elephc_probe_txn_fail", vec![e_var(&token)])),
                    s_throw(e_var(&error)),
                ],
            )],
            Some(vec![s_expr(e_call("\\elephc_probe_txn_end", vec![e_var(&token), e_int(0)]))]),
        ),
    ]
}

