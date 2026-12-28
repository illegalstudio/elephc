//! Purpose:
//! Collects the SYMBOL references and dynamic-dispatch hazards of an AST — the functions,
//! classes and methods it can reach, the string literals it carries, and whether it does
//! anything the walk cannot see through.
//!
//! Called from:
//! - `crate::prelude_prune::prune`, which turns this into a kept/dropped decision.
//! - `crate::web_prelude::inject_if_web()` for its pay-for-use declaration selection.
//!
//! Key details:
//! - Literal `function_exists`, `is_callable`, `class_exists` and callback names count as
//!   references. That matters more than it looks: a guard whose subject gets pruned takes its
//!   ELSE branch silently, which is the one failure mode with no diagnostic.
//! - A METHOD name is recorded without a receiver type, because this walk runs before name
//!   resolution. The pruner therefore roots every class carrying that method — an
//!   over-approximation by construction, never an under-approximation.
//! - Every string literal is recorded. It is the fallback root set for a program that dispatches
//!   dynamically: instead of surrendering and keeping the whole surface, the pruner keeps the
//!   symbols the program actually names.
//!
//! THE CONTRACT THIS MODULE OWES ITS CALLER. A reachability pass is only as safe as the set of
//! channels its walk knows about, so those channels are enumerated here rather than discovered
//! one incident at a time:
//!
//! - NORMALIZATION. Every recorded name is `php_symbol_key`-folded with any leading `\` stripped,
//!   because PHP symbol names are case-insensitive and the pruner's index is keyed the same way.
//!   A raw name would silently fail to match.
//! - THE PROBE SET (`FUNCTION_PROBES`, `CLASS_PROBES`) — builtins that NAME a symbol and answer
//!   quietly when it is absent. Their subject is a reference; a probe on a name this walk cannot
//!   read is introspection, because its wrong answer is silent. `CLASS_PROBES` carries WHICH
//!   ARGUMENT names the class, because it is not always the first: `is_a($obj, 'Imagick')` names
//!   its class second, and reading position zero there is how the one name that had to survive
//!   gets recorded as a method instead.
//! - CALLBACK BOUNDARIES (`callable_taking_builtin`): builtins that INVOKE or retain a callable. A literal
//!   there is a plain reference and does not depend on harvest mode:
//!   `register_shutdown_function('session_write_close')` contains no dynamic call at all.
//! - THE ENUMERATION SET (`INTROSPECTION_BUILTINS`) — builtins that hand over the whole symbol
//!   table and name nothing.
//! - IMPORTS. `use function imagecreate as ic;` names `imagecreate`, and this walk runs before
//!   name resolution, so nothing later will connect `ic()` back to it.
//!
//! Adding a prelude to `crate::prelude_prune` means checking this list against how that prelude's
//! declarations can be reached — including by a compiler pass that SYNTHESISES a call to one.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::names::php_symbol_key;
use crate::parser::ast::{
    BinOp, CallableTarget, CastType, ClassConst, ClassMethod, ClassProperty, Expr, ExprKind,
    InstanceOfTarget, StaticReceiver, Stmt, StmtKind,
};

/// Static emptiness fact for a variable assigned an array literal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArrayLiteralFact {
    Empty,
    NonEmpty,
}

/// Recorded body of a closure with by-reference captures, re-scanned on invocation with the
/// caller's then-current receiver bindings.
#[derive(Clone, Debug)]
struct ByRefClosure {
    params: Vec<(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)>,
    variadic: Option<String>,
    body: Vec<Stmt>,
    captures: Vec<String>,
    capture_refs: Vec<String>,
    by_value_receivers: HashMap<String, String>,
}

/// Symbol-reference summary for one AST subtree.
#[derive(Clone, Debug, Default)]
pub(crate) struct Usage {
    /// Free-function names, normalized case-insensitively.
    pub(crate) functions: HashSet<String>,
    /// Free-function names that are actually called or referenced as executable values.
    called_functions: HashSet<String>,
    /// Free-function names that appear only as literal existence-probe targets.
    probe_only_functions: HashSet<String>,
    /// Class names, normalized case-insensitively: `new C`, `C::`, `instanceof C`, a type hint,
    /// a `catch` type, an `extends`/`implements`, or a literal `class_exists('C')`.
    pub(crate) classes: HashSet<String>,
    /// Method names seen on a receiver whose class this walk cannot know.
    pub(crate) methods: HashSet<String>,
    /// Best-effort `$var = new Class` bindings used to correlate a method call with its
    /// receiver class instead of pairing two independent name sets.
    receiver_classes: HashMap<String, String>,
    /// Namespace active while walking the statements, so receiver classes recorded before
    /// name resolution still carry their namespace (a namespaced `Imagick` is not the
    /// builtin one).
    current_namespace: String,
    /// Correlated `(class, method)` pairs from instance and static receivers.
    pub(crate) method_receivers: HashSet<(String, String)>,
    /// Global constant names, case-sensitive, normalized without a leading separator.
    pub(crate) constants: HashSet<String>,
    /// Every string literal in the subtree, normalized. The fallback root set.
    pub(crate) literals: HashSet<String>,
    /// String literals seen outside extension-name queries (`extension_loaded()`,
    /// `phpversion()`, `get_extension_funcs()`). Prelude surface detectors use this
    /// set so an extension query does not masquerade as a function/class reference.
    pub(crate) referenced_literals: HashSet<String>,
    /// PHP variable names written exactly as they appear (`$_SERVER` → `_SERVER`),
    /// case-sensitively, since PHP variables are. Only names the source SPELLS land
    /// here: a `$$computed` access does not, which is what keeps a consumer honest
    /// about being a pay-for-use gate rather than a completeness claim.
    pub(crate) variables: HashSet<String>,
    /// Variable names held directly by statement storage slots or closure captures,
    /// rather than by a `Variable` expression. Kept separate from read-based CLI seeding.
    pub(crate) storage_variables: HashSet<String>,
    /// Conservative binding facts for calls whose spelling can become visible only after folding.
    pub(crate) callable_names: super::callable_names::CallableNames,
    /// A CALL whose target this walk cannot name (`$f()`, `call_user_func($x)`, a closure
    /// call). Its failure mode is LOUD — an undefined function at the call site — so the pruner
    /// answers it by widening the roots to the names the program does mention.
    pub(crate) dynamic_function_call: bool,
    /// The program contains a `yield` or `yield from`, which makes its enclosing function a
    /// generator and materializes a `Generator` object no source line names.
    pub(crate) uses_yield: bool,
    /// A `password_hash()`/`password_needs_rehash()` call selects Argon2 with PHP's integer
    /// algorithm selector (2 = argon2i, 3 = argon2id), which needs the sodium prelude.
    pub(crate) password_integer_argon2: bool,
    /// A `new $c` whose class name this walk cannot resolve to a literal.
    ///
    /// `codegen_support::dynamic_new::supported_dynamic_new_builtin_class_names` lists the
    /// builtin classes such a site can construct, and it includes every builtin throwable — so a
    /// gate that decides which of them to register has to treat this as "any of them". A literal
    /// name lands in `literals` and needs no such widening; this flag is for the rest.
    pub(crate) constructs_dynamic_class: bool,
    /// The program asks a question this walk cannot answer and whose WRONG ANSWER IS SILENT:
    /// it enumerates the symbol table (`get_defined_functions`, `eval`), or it PROBES a computed
    /// name (`function_exists($f)`). A dynamic CALL that is wrong fails loudly at the call site;
    /// a dynamic PROBE that is wrong just takes the guard's else branch and the program does
    /// something different for the rest of its life. Nothing approximates that, so it disables
    /// pruning outright.
    pub(crate) introspects: bool,
    /// Introspection that can reach PHP's `FFI` class surface.
    ///
    /// Only dynamic class construction can reach FFI without naming it:
    /// `new $class` may hold the string `FFI`. Every other opaque route — a computed
    /// function probe, a computed class probe, symbol-table enumeration, opaque eval, and a
    /// runtime include — does not opt in. FFI code that only exists behind one of those
    /// needs `--with-ffi`, which keeps the FFI prelude out of ordinary programs. The FFI
    /// surface is optional exactly like the PDO, curl, and XML preludes, so its classes are
    /// listed by `get_declared_classes()` only when the program actually links it.
    pub(crate) ffi_introspects: bool,
    /// Walk state, not a finding: true while the parsed source of a literal `eval` is being
    /// scanned, where an `include` resolves at runtime and names nothing this walk can read.
    pub(crate) scanning_eval_fragment: bool,
    /// Walk-only proof used by the environment gate to discard unreferenced callable facts.
    callable_declaration_roots: Option<super::environment_callables::DeclarationRoots>,
    /// Constructor roles are usable during full collection as well as declaration exclusion.
    callable_constructor_metadata: Option<super::environment_callables::ConstructorMetadata>,
    /// Defers native-constructor classification until forward aliases and parents are available.
    has_constructor_calls: bool,
    /// Environment-only static dispatch facts; ordinary symbol consumers still read `methods`.
    pub(super) callable_static_methods: HashSet<(String, String)>,
    pub(super) callable_wildcard_methods: HashSet<String>,
    pub(super) callable_class_edges: HashMap<String, HashSet<String>>,
    pub(super) callable_inherited_classes: HashSet<String>,
    pub(super) callable_interfaces: HashSet<String>,
    pub(super) callable_interface_methods: HashMap<String, HashSet<String>>,
    pub(super) callable_implementations: HashMap<String, HashSet<String>>,
    pub(super) callable_constructor_classes: HashSet<String>,
    /// Walk-only lexical class for self/static calls before namespace resolution.
    callable_current_class: Option<String>,
    /// Extra dispatch metadata is only needed by web environment demand, not ordinary consumers.
    environment_mode: bool,
    /// Whether callable-global metadata was collected (scanner stub analysis).
    receiver_metadata: bool,
    /// Whole-program call sites and escaped declaration identities, before name resolution.
    callable_parameter_inputs: super::environment_parameters::ParameterInputs,
    /// Present only in the environment walk, whose local binding facts are scope-isolated.
    callable_parameter_proof: Option<super::environment_parameters::ParameterProof>,
    /// Reachable global bindings whose mutation can invalidate top-level callable identities.
    callable_global_writes: HashSet<String>,
    /// Function names written as string literals where a user `callable` parameter or return
    /// keeps them (`apply("gmp_abs")`); a prelude whose wrapper they need treats them as calls.
    pub(crate) callable_slot_literals: HashSet<String>,
    /// The program's own `callable` parameter table, built once per collection.
    user_callable_slots: Option<std::rc::Rc<super::callable_slots::UserCallableSlots>>,
    /// Walk state: the import aliases in scope, scoped like the name resolver's imports.
    callable_imports: super::callable_slots::CallableImports,
    /// Walk state: the callable being scanned declares a `callable` return type.
    returns_callable: bool,
    /// Global variable names each user function mutates (via `global` or `$GLOBALS`).
    function_global_writes: HashMap<String, HashSet<String>>,
    /// User functions containing a dynamic `$GLOBALS` write that can rebind any global.
    function_global_writes_all: HashSet<String>,
    /// Definite `new Class()` values user functions leave in global storage.
    function_global_assignments: HashMap<String, HashMap<String, String>>,
    /// Definite `new Class()` values user functions leave on uncaught throw exits.
    function_global_throw_assignments: HashMap<String, HashMap<String, String>>,
    /// User functions whose every reachable path throws, so calls never return normally.
    function_always_throws: HashSet<String>,
    /// User methods whose every reachable path throws, keyed `class::method`.
    class_method_always_throws: HashSet<String>,
    /// Global names user functions may leave with the caller's previous value on an early return.
    function_global_retained: HashMap<String, HashSet<String>>,
    /// Definite `new Class()` values user functions write to by-reference parameters.
    function_ref_assignments: HashMap<String, HashMap<String, String>>,
    /// By-reference function parameters that may retain the caller's receiver on a throw.
    function_ref_throw_retained: HashMap<String, HashSet<String>>,
    /// Global variable names each user method mutates.
    method_global_writes: HashMap<String, HashSet<String>>,
    /// User methods containing a dynamic `$GLOBALS` write.
    method_global_writes_all: HashSet<String>,
    /// User-declared class parent links, keyed case-insensitively.
    class_parents: HashMap<String, String>,
    /// User-declared class-like names, keyed case-insensitively.
    declared_classes: HashSet<String>,
    /// User-declared classes carrying a constructor.
    class_constructors: HashSet<String>,
    /// Traits mapped to the classes using them.
    trait_users: HashMap<String, Vec<String>>,
    /// Variable-bound closure global effects for invocation-time invalidation.
    closure_global_effects: HashMap<String, crate::global_decls::GlobalEffects>,
    /// Receiver binding changes to by-ref captures observed when scanning each closure literal.
    closure_capture_effects: HashMap<crate::span::Span, HashMap<String, Option<String>>>,
    /// Receiver binding changes of a closure stored in one variable, applied on invocation.
    closure_capture_invocations: HashMap<String, HashMap<String, Option<String>>>,
    /// Deferred bodies of closures with by-ref captures, re-scanned when invoked.
    closure_by_ref_bodies: HashMap<String, Rc<ByRefClosure>>,
    /// Capture names whose writes are being tracked while scanning a closure literal body.
    active_capture_refs: HashSet<String>,
    /// By-ref captures written while scanning the current closure literal body.
    written_capture_refs: HashSet<String>,
    /// Variables known to hold a closure literal after the latest assignment.
    closure_variables: HashSet<String>,
    /// Variables whose latest assignment is a statically known empty/non-empty array literal.
    array_literal_vars: HashMap<String, ArrayLiteralFact>,
    /// Receiver classes reachable on one path when a variable has no definite single class.
    possible_receivers: HashMap<String, HashSet<String>>,
    /// Classes used behaviorally (construction/static member execution) for class stubs.
    pub(crate) behavioral_classes: HashSet<String>,
    /// User-declared function parameter names, by-ref flags and variadic by-ref flag.
    function_params: HashMap<String, crate::global_decls::CallableParams>,
    /// User-declared method parameter names, by-ref flags and variadic by-ref flag.
    method_params: HashMap<String, crate::global_decls::CallableParams>,
    /// Declaring-class method names, effective over trait composition.
    class_methods: HashMap<String, HashSet<String>>,
    /// Methods each class-like declares directly in source, before trait composition copies.
    own_class_methods: HashMap<String, HashSet<String>>,
    /// By-ref parameter modes keyed by `class::method`.
    class_method_params: HashMap<String, crate::global_decls::CallableParams>,
    /// Global writes keyed by `class::method`.
    class_method_global_writes: HashMap<String, HashSet<String>>,
    /// Methods with dynamic `$GLOBALS` writes, keyed by `class::method`.
    class_method_global_writes_all: HashSet<String>,
    /// Definite `new Class()` values user methods leave in global storage.
    class_method_global_assignments: HashMap<String, HashMap<String, String>>,
    /// Definite `new Class()` values user methods leave on uncaught throw exits.
    class_method_global_throw_assignments: HashMap<String, HashMap<String, String>>,
    /// Global names user methods may leave with the caller's previous value on an early return.
    class_method_global_retained: HashMap<String, HashSet<String>>,
    /// Definite `new Class()` values user methods write to by-reference parameters.
    class_method_ref_assignments: HashMap<String, HashMap<String, String>>,
    /// By-reference method parameters that may retain the caller's receiver on a throw.
    class_method_ref_throw_retained: HashMap<String, HashSet<String>>,
    /// Nesting depth of function/method/closure bodies currently being scanned.
    callable_depth: usize,
    /// Variables declared with `global` in the current callable scope.
    declared_globals: HashSet<String>,
    /// Whether the current straight-line path cannot reach its next statement (return, throw,
    /// exit/die, break or continue was scanned).
    receiver_terminated: bool,
    /// Whether the termination above came from `exit`/`die`, which skips `finally` blocks.
    receiver_exited: bool,
    /// True while scanning unreachable statements for symbol references only; receiver
    /// bindings and jump/throw collectors stay untouched.
    receiver_dead: bool,
    /// Receiver states captured at potentially throwing operations for each active try scope.
    throw_scopes: Vec<Vec<ThrownState>>,
    /// Enclosing loop/switch scopes collecting break and continue exit states.
    jump_scopes: Vec<JumpScope>,
    /// Receiver states at abrupt exits for active finally bodies, with exit-marked entries
    /// distinguishing paths that never enter `finally`.
    finally_scopes: Vec<FinallyScope>,
    /// Monotonic token identifying one thrown-state finally entry for catch cancellation.
    throw_entry_token: u64,
    /// Continuation states captured by `return` inside a literal eval fragment.
    eval_return_states: Vec<HashMap<String, String>>,
    /// Callable nesting depth at which each active literal eval fragment started.
    eval_depths: Vec<usize>,
}

/// Breakable construct kind for PHP jump-depth targeting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JumpKind {
    Loop,
    Switch,
}

/// Exit states collected by one loop or switch scope.
#[derive(Clone, Debug)]
struct JumpScope {
    kind: JumpKind,
    breaks: Vec<HashMap<String, String>>,
    continues: Vec<HashMap<String, String>>,
}

/// One potentially thrown path with its receiver state and exact thrown class when known.
#[derive(Clone, Debug)]
struct ThrownState {
    state: HashMap<String, String>,
    exception: Option<String>,
    /// Token tying the finally entries pushed for this throw to its catch routing.
    finally_token: u64,
}

impl JumpScope {
    /// Creates an empty collector for one loop or switch construct.
    fn new(kind: JumpKind) -> Self {
        Self {
            kind,
            breaks: Vec::new(),
            continues: Vec::new(),
        }
    }
}

/// Branch-local closure-effect bindings carried with receiver state.
#[derive(Clone, Debug, Default)]
struct ClosureBranchState {
    global_effects: HashMap<String, crate::global_decls::GlobalEffects>,
    capture_invocations: HashMap<String, HashMap<String, Option<String>>>,
    by_ref_bodies: HashMap<String, Rc<ByRefClosure>>,
    closure_variables: HashSet<String>,
    array_literal_vars: HashMap<String, ArrayLiteralFact>,
    possible_receivers: HashMap<String, HashSet<String>>,
}

/// One abrupt exit state waiting for an enclosing `finally` body.
#[derive(Clone, Debug)]
struct FinallyEntry {
    state: HashMap<String, String>,
    /// True for `exit`/`die`, which skips the finally block entirely.
    exited: bool,
    /// Set for thrown entries so a caught throw can retract impossible outer-finally states.
    throw_token: Option<u64>,
}

/// Entries plus the loop/switch nesting depth at which one try/finally was opened.
#[derive(Clone, Debug, Default)]
struct FinallyScope {
    entries: Vec<FinallyEntry>,
    /// Active jump scopes when the try was entered; jumps targeting an inner scope do not
    /// leave this try and must not publish abrupt finally entries here.
    jump_depth: usize,
}

/// Result of scanning one branch or block from an incoming receiver state.
struct ReceiverBranch {
    state: HashMap<String, String>,
    terminated: bool,
    /// Whether the termination came from `exit`/`die`.
    exited: bool,
    closures: ClosureBranchState,
}

impl Usage {
    /// Clears the current path's termination state.
    fn clear_receiver_termination(&mut self) {
        self.receiver_terminated = false;
        self.receiver_exited = false;
    }

    /// Marks the current path terminated, recording whether `exit`/`die` ended it.
    fn terminate_receiver(&mut self, exited: bool) {
        self.receiver_terminated = true;
        self.receiver_exited = exited;
    }

    /// Takes the current termination state, returning whether it terminated and whether by
    /// `exit`/`die`, leaving the path live for the next scan.
    fn take_receiver_termination(&mut self) -> (bool, bool) {
        let terminated = std::mem::replace(&mut self.receiver_terminated, false);
        let exited = std::mem::replace(&mut self.receiver_exited, false);
        (terminated, terminated && exited)
    }

    /// Returns true when a PHP function is referenced case-insensitively.
    pub(crate) fn references(&self, name: &str) -> bool {
        self.functions.contains(&php_symbol_key(name))
    }

    /// Whether a function name has an executable use rather than only a literal probe.
    pub(crate) fn is_executable_function(&self, name: &str) -> bool {
        let key = php_symbol_key(name.trim_start_matches('\\'));
        self.functions.contains(&key)
            && (!self.probe_only_functions.contains(&key) || self.called_functions.contains(&key))
    }

    /// Returns executable function names, excluding names that appear only inside
    /// existence probes (`function_exists('f')`, `is_callable('f')`).
    pub(crate) fn executable_function_names(&self) -> impl Iterator<Item = &str> {
        self.functions
            .iter()
            .filter(|name| !self.probe_only_functions.contains(*name) || self.called_functions.contains(*name))
            .map(String::as_str)
    }

    /// Updates a variable's receiver binding after the assignment's right side has been
    /// scanned with the previous bindings.
    fn set_receiver_from_assignment(&mut self, name: &str, value: &Expr) {
        if self.receiver_dead || self.receiver_terminated {
            return;
        }
        if self.active_capture_refs.contains(name) {
            self.written_capture_refs.insert(name.to_string());
        }
        self.possible_receivers.remove(name);
        if let ExprKind::NullCoalesce { value: inner, default } = &value.kind {
            if matches!(&inner.kind, ExprKind::Variable(source) if source == name) {
                if self.receiver_classes.contains_key(name) {
                    return;
                }
                if let Some(class) = single_receiver_class(self, default) {
                    self.receiver_classes.insert(name.to_string(), class);
                } else {
                    self.receiver_classes.remove(name);
                }
                return;
            }
        }
        if let Some(class) = single_receiver_class(self, value) {
            self.receiver_classes.insert(name.to_string(), class);
        } else if matches!(&value.kind, ExprKind::Variable(source) if source == name) {
            // Self-assignment keeps the existing binding.
        } else {
            self.receiver_classes.remove(name);
        }
    }

    /// Removes receiver bindings for a by-reference or aliased lvalue after the call/write.
    fn invalidate_receiver_lvalue(&mut self, expr: &Expr) {
        if self.receiver_dead {
            return;
        }
        match &expr.kind {
            ExprKind::Variable(name) => {
                self.receiver_classes.remove(name);
                self.possible_receivers.remove(name);
                self.array_literal_vars.remove(name);
                self.closure_global_effects.remove(name);
                self.closure_capture_invocations.remove(name);
                self.closure_by_ref_bodies.remove(name);
                self.closure_variables.remove(name);
            }
            ExprKind::Reference(inner) => self.invalidate_receiver_lvalue(inner),
            ExprKind::ArrayAccess { array, .. }
                if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") =>
            {
                self.invalidate_globals_write(expr);
            }
            ExprKind::ArrayAccess { array, .. } => self.invalidate_receiver_lvalue(array),
            ExprKind::NamedArg { value, .. } => self.invalidate_receiver_lvalue(value),
            _ => {}
        }
    }

    /// Invalidates bindings written through `$GLOBALS` anywhere in an lvalue chain: a literal
    /// key names one variable, a computed key or nested write can address any of them.
    fn invalidate_globals_write(&mut self, target: &Expr) {
        if self.receiver_dead {
            return;
        }
        match globals_write_key(target) {
            Some(Some(name)) => {
                clear_global_name_receiver(self, name);
            }
            Some(None) => {
                clear_global_receiver_state(self);
                clear_global_closure_state(self);
            }
            None => {}
        }
    }

    /// Captures variable-bound closure effects that must be balanced across branches.
    fn capture_closure_state(&self) -> ClosureBranchState {
        ClosureBranchState {
            global_effects: self.closure_global_effects.clone(),
            capture_invocations: self.closure_capture_invocations.clone(),
            by_ref_bodies: self.closure_by_ref_bodies.clone(),
            closure_variables: self.closure_variables.clone(),
            array_literal_vars: self.array_literal_vars.clone(),
            possible_receivers: self.possible_receivers.clone(),
        }
    }

    /// Restores a branch-local or merged closure-effect state.
    fn restore_closure_state(&mut self, state: &ClosureBranchState) {
        self.closure_global_effects = state.global_effects.clone();
        self.closure_capture_invocations = state.capture_invocations.clone();
        self.closure_by_ref_bodies = state.by_ref_bodies.clone();
        self.closure_variables = state.closure_variables.clone();
        self.array_literal_vars = state.array_literal_vars.clone();
        self.possible_receivers = state.possible_receivers.clone();
    }
}

/// Intersects closure-effect maps over live branches, keeping only facts common to all.
fn intersect_closure_states(states: Vec<ClosureBranchState>) -> ClosureBranchState {
    let mut iter = states.into_iter();
    let Some(first) = iter.next() else {
        return ClosureBranchState::default();
    };
    let rest: Vec<ClosureBranchState> = iter.collect();
    let global_effects = first
        .global_effects
        .into_iter()
        .filter(|(name, effects)| {
            rest.iter().all(|state| state.global_effects.get(name) == Some(effects))
        })
        .collect();
    let capture_invocations = first
        .capture_invocations
        .into_iter()
        .filter(|(name, captures)| {
            rest.iter()
                .all(|state| state.capture_invocations.get(name) == Some(captures))
        })
        .collect();
    let by_ref_bodies = first
        .by_ref_bodies
        .into_iter()
        .filter(|(name, body)| {
            rest.iter().all(|state| {
                state
                    .by_ref_bodies
                    .get(name)
                    .is_some_and(|other| Rc::ptr_eq(other, body))
            })
        })
        .collect();
    let closure_variables = first
        .closure_variables
        .into_iter()
        .filter(|name| rest.iter().all(|state| state.closure_variables.contains(name)))
        .collect();
    let array_literal_vars = first
        .array_literal_vars
        .into_iter()
        .filter(|(name, fact)| {
            rest.iter()
                .all(|state| state.array_literal_vars.get(name) == Some(fact))
        })
        .collect();
    let mut possible_receivers = first.possible_receivers;
    for state in &rest {
        for (name, classes) in &state.possible_receivers {
            possible_receivers
                .entry(name.clone())
                .or_default()
                .extend(classes.iter().cloned());
        }
    }
    ClosureBranchState {
        global_effects,
        capture_invocations,
        by_ref_bodies,
        closure_variables,
        array_literal_vars,
        possible_receivers,
    }
}

/// PHP builtins that hand the whole symbol table to the program. None of them names what it
/// will reach, so seeing one means the prelude must be kept whole.
const INTROSPECTION_BUILTINS: &[&str] = &[
    "eval",
    "get_defined_functions",
    "get_declared_classes",
    "get_declared_interfaces",
    "get_declared_traits",
    "spl_autoload_register",
];

/// Builtins whose FIRST argument names a FUNCTION and is answered silently when it is missing.
///
/// A probe is not a call. `function_exists('imagecreatefromwebp')` returning `false` because the
/// pruner dropped the subject does not fail — it takes the guard's else branch, and the program
/// quietly does something else forever. So the subject is a reference, and a probe on a name
/// this walk cannot read is INTROSPECTION, not a mere dynamic call.
const FUNCTION_PROBES: &[&str] = &["function_exists", "is_callable"];

/// The same, for builtins whose first argument names a CLASS, INTERFACE or TRAIT.
/// One class probe, and WHICH ARGUMENT of it names the class.
///
/// The position is not decoration. `is_a($obj, 'Imagick')` names its class SECOND — the first
/// argument is the subject being tested. A table that assumes position zero reads `$obj`, finds
/// no literal, and keeps the whole surface: safe, but it throws the pass away for a construct
/// that was perfectly readable. Worse, on `is_a('Foo', 'Imagick')` it recorded `Foo` as the class
/// and `Imagick` as a MEMBER, so the one name that actually had to survive was rooted nowhere and
/// the probe would have answered false in silence.
///
/// `member` is the index of an argument naming a method or property, where the builtin has one.
struct ClassProbe {
    name: &'static str,
    class: usize,
    member: Option<usize>,
}

/// Constructs a builtin-class usage probe with an optional member identifier.
const fn probe(name: &'static str, class: usize, member: Option<usize>) -> ClassProbe {
    ClassProbe {
        name,
        class,
        member,
    }
}

const CLASS_PROBES: &[ClassProbe] = &[
    probe("class_exists", 0, None),
    probe("interface_exists", 0, None),
    probe("trait_exists", 0, None),
    probe("enum_exists", 0, None),
    probe("method_exists", 0, Some(1)),
    probe("property_exists", 0, Some(1)),
    probe("get_class_methods", 0, None),
    probe("get_class_vars", 0, None),
    probe("get_parent_class", 0, None),
    probe("class_implements", 0, None),
    probe("class_parents", 0, None),
    probe("class_uses", 0, None),
    probe("is_a", 1, None),
    probe("is_subclass_of", 1, None),
];

/// Prelude hooks and dynamic-name APIs absent from shared fixed-parameter callback roles.
const CALLBACK_BOUNDARY_EXCEPTIONS: &[&str] = &[
    "class_alias",
    "header_register_callback",
    "preg_replace_callback_array",
    "register_tick_function",
    "session_set_save_handler",
];

/// Joins shared callback roles with prelude hooks, XML setters and descriptor-producing escapes.
fn callable_taking_builtin(name: &str) -> bool {
    // Autoload registration is handled by introspection; neither SPL stub invokes its value.
    if matches!(name, "spl_autoload_register" | "spl_autoload_unregister") { return false; }
    if CALLBACK_BOUNDARY_EXCEPTIONS.contains(&name) { return true; }
    crate::builtins::registry::lookup(name).is_some_and(|definition| {
        !crate::builtins::registry::callback_parameter_indices(definition).is_empty()
            || matches!(definition.spec.semantics.argument_lowering,
                crate::builtins::semantics::BuiltinArgumentLowering::XmlHandlerSetter)
            || definition.return_type == crate::types::PhpType::Callable
    })
}

/// Treats observer and callback-dispatch functions as opaque when carried by a callable value.
pub(super) fn callable_gateway(name: &str) -> bool {
    let key = php_symbol_key(name.trim_start_matches('\\'));
    matches!(key.as_str(), "eval" | "get_defined_vars" | "compact")
        || callable_taking_builtin(&key)
        || key.rsplit_once("::").is_some_and(|(_, method)| method == "fromcallable")
}

/// Records one runtime class-string name as a global symbol (class probes and string literals
/// name their target as written, not relative to the current namespace).
fn record_class(usage: &mut Usage, name: &str) {
    let name = name.trim_start_matches('\\');
    if !name.is_empty() {
        usage.classes.insert(php_symbol_key(name));
    }
}

/// Resolves a class-like Name against the active namespace without losing its explicit
/// fully-qualified marker: `new \\Imagick()` in a namespace is the global builtin class,
/// while `new Imagick()` there is namespace-local.
fn receiver_class_key(usage: &Usage, name: &crate::names::Name) -> String {
    let canonical = name.as_canonical();
    if name.is_fully_qualified() || usage.current_namespace.is_empty() {
        php_symbol_key(canonical.trim_start_matches('\\'))
    } else {
        php_symbol_key(&format!("{}\\{canonical}", usage.current_namespace))
    }
}

/// Records one class-like AST name as a prelude-symbol reference.
///
/// Prelude detectors answer for the global builtin surfaces they inject, so this keeps the
/// written canonical name like [`record_class`] rather than qualifying a namespace-local
/// spelling; receiver dataflow still uses [`receiver_class_key`] for its FQN keys.
fn record_class_name(usage: &mut Usage, name: &crate::names::Name) {
    let canonical = name.as_canonical();
    let key = php_symbol_key(canonical.trim_start_matches('\\'));
    if !key.is_empty() {
        usage.classes.insert(key);
    }
}

/// Records one class-like AST name that is executed (construction or static call), as
/// opposed to appearing only in a type hint, probe, or other structural reference.
fn record_behavioral_class_name(usage: &mut Usage, name: &crate::names::Name) {
    if usage.receiver_dead {
        return;
    }
    let key = receiver_class_key(usage, name);
    if !key.is_empty() {
        usage.behavioral_classes.insert(key);
    }
}

/// Records a construction's class and inherited constructors' unsupported base classes,
/// stopping at the first concrete constructor the child supplies.
fn record_behavioral_construction_key(usage: &mut Usage, key: String) {
    if usage.receiver_dead || key.is_empty() {
        return;
    }
    let mut current = Some(key);
    let mut seen = HashSet::new();
    while let Some(class) = current {
        if !seen.insert(class.clone()) {
            break;
        }
        usage.behavioral_classes.insert(class.clone());
        if usage.class_constructors.contains(&class) {
            break;
        }
        current = usage.class_parents.get(&class).cloned();
    }
}

/// Resolves the single declared receiver class an expression can carry, if one is known.
fn single_receiver_class(usage: &Usage, expr: &Expr) -> Option<String> {
    let classes = receiver_classes_for_expr(usage, expr);
    if classes.len() == 1 {
        classes.into_iter().next()
    } else {
        None
    }
}

/// Resolves every known receiver class an expression can carry.
fn receiver_classes_for_expr(usage: &Usage, expr: &Expr) -> Vec<String> {
    match &expr.kind {
        ExprKind::Variable(name) => usage.receiver_classes.get(name).cloned().into_iter().collect(),
        ExprKind::ArrayAccess { array, index }
            if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") =>
        {
            match &index.kind {
                ExprKind::StringLiteral(name) => {
                    global_receiver_class(usage, name).into_iter().collect()
                }
                _ => Vec::new(),
            }
        }
        ExprKind::This => usage
            .callable_current_class
            .as_ref()
            .map(|class| current_class_receivers(usage, class))
            .unwrap_or_default(),
        ExprKind::NewObject { class_name, .. } => {
            vec![receiver_class_key(usage, class_name)]
        }
        ExprKind::NewScopedObject { receiver, .. } => static_receiver_classes(usage, receiver),
        ExprKind::NewGeneric { class_type, .. } => class_type
            .named_classes()
            .iter()
            .map(|name| receiver_class_key(usage, name))
            .collect(),
        ExprKind::Assignment { value, .. }
        | ExprKind::Reference(value)
        | ExprKind::ErrorSuppress(value) => receiver_classes_for_expr(usage, value),
        ExprKind::Clone(inner) => receiver_classes_for_expr(usage, inner),
        ExprKind::Ternary {
            then_expr,
            else_expr,
            ..
        } => {
            let mut classes = receiver_classes_for_expr(usage, then_expr);
            for class in receiver_classes_for_expr(usage, else_expr) {
                if !classes.contains(&class) {
                    classes.push(class);
                }
            }
            classes
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            let mut classes = receiver_classes_for_expr(usage, value);
            for class in receiver_classes_for_expr(usage, default) {
                if !classes.contains(&class) {
                    classes.push(class);
                }
            }
            classes
        }
        _ => Vec::new(),
    }
}

/// Records a class declaration name in the active namespace, keeping later passes that
/// flattened namespaces (with a fully-qualified spelling) idempotent.
fn record_declared_class(usage: &mut Usage, name: &str) {
    let trimmed = name.trim_start_matches('\\');
    if trimmed.is_empty() {
        return;
    }
    if usage.current_namespace.is_empty() || name.starts_with('\\') || trimmed.contains('\\') {
        usage.classes.insert(php_symbol_key(trimmed));
    } else {
        usage.classes.insert(php_symbol_key(&format!(
            "{}\\{trimmed}",
            usage.current_namespace
        )));
    }
}

/// Inserts one receiver-method pair for `class` and each declared parent chain class.
fn record_receiver_class_chain(usage: &mut Usage, mut class: String, method: &str) {
    let method = php_symbol_key(method);
    // A trait method body is attributed through its concrete users, not by naming the trait
    // itself; an overriding own method on a user resolves to that user and never to the trait.
    if usage.trait_users.contains_key(&class)
        && !usage.class_methods.get(&class).is_some_and(|m| m.contains(&method))
    {
        let users: Vec<String> = usage
            .trait_users
            .get(&class)
            .map(|users| users.iter().cloned().collect())
            .unwrap_or_default();
        for user in users {
            record_receiver_class_chain(usage, user, method.as_str());
        }
        return;
    }
    let mut seen = HashSet::new();
    while seen.insert(class.clone()) {
        // A method declared on this class overrides any inherited or trait-provided stub, so
        // recording the pair here must stop the walk from also attributing the parent/trait body.
        // Trait-provided methods count as declared on every concrete user, but an own method on
        // the user wins over the trait body.
        let declares_here = usage
            .class_methods
            .get(&class)
            .is_some_and(|methods| methods.contains(&method));
        if declares_here {
            usage.method_receivers.insert((class.clone(), method.clone()));
            break;
        }
        usage.method_receivers.insert((class.clone(), method.clone()));

        let Some(parent) = usage.class_parents.get(&class).cloned() else {
            break;
        };
        class = parent;
    }
}

/// Expands a lexical trait/class receiver into its using classes for `$this`/`self` calls.
fn current_class_receivers(usage: &Usage, class: &str) -> Vec<String> {
    let mut classes = vec![class.to_string()];
    let mut pending = vec![class.to_string()];
    let mut seen = HashSet::new();
    while let Some(current) = pending.pop() {
        if !seen.insert(current.clone()) {
            continue;
        }
        if let Some(users) = usage.trait_users.get(&current) {
            for user in users {
                if !classes.contains(user) {
                    classes.push(user.clone());
                }
                if usage.trait_users.contains_key(user) {
                    pending.push(user.clone());
                }
            }
        }
    }
    classes
}

/// Resolves the classes a static receiver can execute against, including trait users.
fn static_receiver_classes(
    usage: &Usage,
    receiver: &crate::parser::ast::StaticReceiver,
) -> Vec<String> {
    match receiver {
        crate::parser::ast::StaticReceiver::Named(name) => {
            vec![receiver_class_key(usage, name)]
        }
        crate::parser::ast::StaticReceiver::Self_
        | crate::parser::ast::StaticReceiver::Static => usage
            .callable_current_class
            .as_ref()
            .map(|class| current_class_receivers(usage, class))
            .unwrap_or_default(),
        crate::parser::ast::StaticReceiver::Parent => usage
            .callable_current_class
            .as_ref()
            .map(|class| {
                current_class_receivers(usage, class)
                    .into_iter()
                    .filter_map(|receiver| usage.class_parents.get(&receiver).cloned())
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Whether constructing `class` can throw: user-declared classes whose full parent chain has
/// no constructor are safe; builtin classes without arguments are treated as safe because
/// their prelude constructors have no throwing path for the empty argument list; foreign
/// parents and constructor-bearing user classes may throw.
fn construction_may_throw(usage: &Usage, class: &str, has_args: bool) -> bool {
    let mut current = class.to_string();
    let mut seen = HashSet::new();
    loop {
        if !seen.insert(current.clone()) {
            return true;
        }
        if elephc_builtin_contract::lookup_class(&current).is_some() {
            return has_args;
        }
        if !usage.declared_classes.contains(&current) {
            return true;
        }
        if usage.class_constructors.contains(&current) {
            return true;
        }
        match usage.class_parents.get(&current) {
            Some(parent) => current = parent.clone(),
            None => return false,
        }
    }
}

/// Records whether a variable currently holds a closure with global-storage side effects.
fn set_closure_effect_from_value(usage: &mut Usage, name: &str, value: &Expr) {
    if !usage.receiver_metadata {
        return;
    }
    let value = unwrap_callback_expr(value);
    if let ExprKind::Variable(source) = &value.kind {
        if source != name {
            let copied_effects = usage.closure_global_effects.get(source).cloned();
            let copied_captures = usage.closure_capture_invocations.get(source).cloned();
            let copied_body = usage.closure_by_ref_bodies.get(source).cloned();
            let copied_variable = usage.closure_variables.contains(source);
            match copied_effects {
                Some(effects) => { usage.closure_global_effects.insert(name.to_string(), effects); }
                None => { usage.closure_global_effects.remove(name); }
            }
            match copied_captures {
                Some(captures) => { usage.closure_capture_invocations.insert(name.to_string(), captures); }
                None => { usage.closure_capture_invocations.remove(name); }
            }
            match copied_body {
                Some(body) => { usage.closure_by_ref_bodies.insert(name.to_string(), body); }
                None => { usage.closure_by_ref_bodies.remove(name); }
            }
            if copied_variable { usage.closure_variables.insert(name.to_string()); }
            else { usage.closure_variables.remove(name); }
            return;
        }
    }
    let ExprKind::Closure {
        params,
        variadic,
        body,
        captures,
        capture_refs,
        ..
    } = &value.kind
    else {
        usage.closure_global_effects.remove(name);
        usage.closure_capture_invocations.remove(name);
        usage.closure_by_ref_bodies.remove(name);
        usage.closure_variables.remove(name);
        return;
    };
    usage.closure_variables.insert(name.to_string());
    if capture_refs.is_empty() {
        usage.closure_by_ref_bodies.remove(name);
    } else {
        let by_value_receivers: HashMap<String, String> = captures
            .iter()
            .filter_map(|capture| {
                usage
                    .receiver_classes
                    .get(capture)
                    .map(|class| (capture.clone(), class.clone()))
            })
            .collect();
        usage.closure_by_ref_bodies.insert(
            name.to_string(),
            Rc::new(ByRefClosure {
                params: params.clone(),
                variadic: variadic.clone(),
                body: body.clone(),
                captures: captures.clone(),
                capture_refs: capture_refs.clone(),
                by_value_receivers,
            }),
        );
    }
    if let Some(capture_effects) = usage.closure_capture_effects.get(&value.span).cloned() {
        if capture_effects.is_empty() {
            usage.closure_capture_invocations.remove(name);
        } else {
            usage.closure_capture_invocations.insert(name.to_string(), capture_effects);
        }
    } else {
        usage.closure_capture_invocations.remove(name);
    }
    let effects = crate::global_decls::closure_global_effects(
        params,
        body,
        &usage.current_namespace,
        &usage.function_global_writes,
        &usage.function_global_writes_all,
        &usage.method_global_writes,
        &usage.method_global_writes_all,
    );
    if effects.names.is_empty() && !effects.all && effects.assignments.is_empty() {
        usage.closure_global_effects.remove(name);
    } else {
        usage.closure_global_effects.insert(name.to_string(), effects);
    }
}

/// Clears one program-global storage receiver fact, plus its local-alias mirrors when the
/// name denotes a top-level variable or an explicit `global` binding.
fn clear_global_name_receiver(usage: &mut Usage, name: &str) {
    let key = global_receiver_key(usage, name);
    usage.receiver_classes.remove(&key);
    if usage.callable_depth == 0 || usage.declared_globals.contains(name) {
        usage.possible_receivers.remove(name);
        usage.array_literal_vars.remove(name);
        usage.closure_global_effects.remove(name);
        usage.closure_capture_invocations.remove(name);
        usage.closure_by_ref_bodies.remove(name);
        usage.closure_variables.remove(name);
    }
}

/// Clears closure-effect facts that may belong to program-global storage on this path.
fn clear_global_closure_state(usage: &mut Usage) {
    if usage.callable_depth == 0 {
        usage.closure_global_effects.clear();
        usage.closure_capture_invocations.clear();
        usage.closure_by_ref_bodies.clear();
        usage.closure_variables.clear();
        return;
    }
    let declared = usage.declared_globals.clone();
    usage.closure_global_effects.retain(|key, _| !declared.contains(key));
    usage.closure_capture_invocations.retain(|key, _| !declared.contains(key));
    usage.closure_by_ref_bodies.retain(|key, _| !declared.contains(key));
    usage.closure_variables.retain(|key| !declared.contains(key));
}

/// Invalidates receiver bindings covered by one closure invocation's global effects.
fn invalidate_global_effects(
    usage: &mut Usage,
    effects: &crate::global_decls::GlobalEffects,
) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    if effects.all {
        clear_global_receiver_state(usage);
    } else {
        for name in &effects.names {
            clear_global_name_receiver(usage, name);
        }
    }
    for (name, class) in &effects.assignments {
        set_global_receiver_class(usage, name, Some(class.clone()));
    }
}

/// Applies definite receiver classes a callee leaves in global storage.
fn apply_global_assignments(usage: &mut Usage, assignments: &HashMap<String, String>) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    for (name, class) in assignments {
        set_global_receiver_class(usage, name, Some(class.clone()));
    }
}

/// Records a call's post-write throw state with the definite global assignments left on its
/// uncaught throw exits, restoring the normal continuation state afterwards.
fn note_may_throw_with_assignments(
    usage: &mut Usage,
    assignments: &HashMap<String, String>,
) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    if assignments.is_empty() {
        note_may_throw(usage);
        return;
    }
    let saved = usage.receiver_classes.clone();
    apply_global_assignments(usage, assignments);
    note_may_throw(usage);
    usage.receiver_classes = saved;
}

/// Collects class-qualified throw-exit global assignments for one method lookup.
fn method_throw_assignments(
    usage: &Usage,
    classes: &[String],
    method: &str,
) -> HashMap<String, String> {
    let mut assignments = HashMap::new();
    if classes.is_empty() {
        return assignments;
    }
    for key in method_lookup_keys(usage, classes, method) {
        if let Some(found) = usage.class_method_global_throw_assignments.get(&key) {
            assignments.extend(found.clone());
        }
    }
    assignments
}

/// Conservatively invalidates globals any user callable can write after an opaque call.
fn invalidate_unknown_callable_globals(usage: &mut Usage) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    if !usage.function_global_writes_all.is_empty()
        || !usage.method_global_writes_all.is_empty()
        || !usage.class_method_global_writes_all.is_empty()
    {
        clear_global_receiver_state(usage);
        return;
    }
    let mut names = HashSet::new();
    for globals in usage
        .function_global_writes
        .values()
        .chain(usage.method_global_writes.values())
        .chain(usage.class_method_global_writes.values())
    {
        names.extend(globals.iter().cloned());
    }
    for name in names {
        clear_global_name_receiver(usage, &name);
    }
}

/// Applies a named user function's definite global writes and assignments to the caller state.
fn apply_function_global_effects(usage: &mut Usage, name: &str) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    if usage.function_global_writes_all.contains(name) {
        clear_global_receiver_state(usage);
    } else if let Some(globals) = usage.function_global_writes.get(name).cloned() {
        let retained: Vec<(String, String)> = usage
            .function_global_retained
            .get(name)
            .into_iter()
            .flatten()
            .filter_map(|variable| {
                let key = global_receiver_key(usage, variable);
                usage
                    .receiver_classes
                    .get(&key)
                    .cloned()
                    .map(|class| (variable.clone(), class))
            })
            .collect();
        for variable in &globals {
            clear_global_name_receiver(usage, variable);
        }
        for (variable, class) in retained {
            set_global_receiver_class(usage, &variable, Some(class));
        }
    }
    if let Some(assignments) = usage.function_global_assignments.get(name).cloned() {
        apply_global_assignments(usage, &assignments);
    }
}

/// Unwraps transparent expression wrappers when classifying a callback argument.
fn unwrap_callback_expr(mut expr: &Expr) -> &Expr {
    loop {
        expr = match &expr.kind {
            ExprKind::ErrorSuppress(inner)
            | ExprKind::Reference(inner)
            | ExprKind::NamedArg { value: inner, .. } => inner.as_ref(),
            _ => return expr,
        };
    }
}

/// Applies the effects of one statically known callback argument, or invalidates unknown ones.
fn apply_callback_argument_effects(usage: &mut Usage, arg: &Expr) {
    let arg = unwrap_callback_expr(arg);
    match &arg.kind {
        ExprKind::Null => {}
        ExprKind::StringLiteral(text) => {
            if let Some(symbol) = crate::names::literal_symbol_name(text) {
                apply_function_global_effects(usage, &php_symbol_key(&symbol));
            } else {
                invalidate_unknown_callable_globals(usage);
            }
        }
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            apply_function_global_effects(usage, &php_symbol_key(name.as_str()));
        }
        ExprKind::ArrayLiteral(items) => match items.as_slice() {
            [receiver, method] => {
                let ExprKind::StringLiteral(method_name) = &unwrap_callback_expr(method).kind else {
                    invalidate_unknown_callable_globals(usage);
                    return;
                };
                let mut classes = receiver_classes_for_expr(usage, unwrap_callback_expr(receiver));
                if let ExprKind::StringLiteral(class) = &unwrap_callback_expr(receiver).kind {
                    if classes.is_empty() {
                        if let Some(name) = crate::names::literal_symbol_name(class) {
                            classes.push(php_symbol_key(&name));
                        }
                    }
                }
                if classes.is_empty() {
                    invalidate_unknown_callable_globals(usage);
                } else {
                    invalidate_method_globals(usage, &classes, method_name);
                }
            }
            _ => invalidate_unknown_callable_globals(usage),
        },
        ExprKind::Closure { params, variadic, body, captures, capture_refs, .. } => {
            if !capture_refs.is_empty() {
                let start_receivers: HashMap<String, String> = captures
                    .iter()
                    .chain(capture_refs)
                    .filter_map(|name| {
                        usage
                            .receiver_classes
                            .get(name)
                            .map(|class| (name.clone(), class.clone()))
                    })
                    .collect();
                scan_closure_body_isolated(
                    usage,
                    params,
                    variadic.as_deref(),
                    body,
                    captures,
                    capture_refs,
                    start_receivers,
                );
                if let Some(capture_effects) =
                    usage.closure_capture_effects.get(&arg.span).cloned()
                {
                    apply_capture_effects(usage, &capture_effects);
                }
            }
            let effects = crate::global_decls::closure_global_effects(
                params,
                body,
                &usage.current_namespace,
                &usage.function_global_writes,
                &usage.function_global_writes_all,
                &usage.method_global_writes,
                &usage.method_global_writes_all,
            );
            invalidate_global_effects(usage, &effects);
        }
        _ => invalidate_unknown_callable_globals(usage),
    }
}

/// Returns whether a callback argument runs during the builtin call itself.
///
/// Registration and handler-installation builtins keep their callback for a later event, so
/// the continuation must retain the incoming receiver state: the callback may run zero times
/// before the next statement. Their callback bodies still contribute symbol references from
/// the ordinary argument scan, but not immediate receiver/global mutation effects.
fn callback_runs_immediately(name: &str) -> bool {
    !matches!(
        php_symbol_key(name).as_str(),
        "header_register_callback"
            | "ob_start"
            | "pcntl_signal"
            | "register_shutdown_function"
            | "register_tick_function"
            | "session_set_save_handler"
            | "set_error_handler"
            | "set_exception_handler"
            | "spl_autoload_register"
            | "spl_autoload_unregister"
            | "unregister_tick_function"
    )
}

/// Applies global/receiver effects of callbacks passed to a callback-taking builtin call.
fn apply_callback_builtin_effects(usage: &mut Usage, name: &str, args: &[Expr]) {
    if args.is_empty() || !callable_taking_builtin(name) || !callback_runs_immediately(name) {
        return;
    }
    let indices: Option<Vec<usize>> = crate::builtins::registry::lookup(name).and_then(|definition| {
        let xml = matches!(
            definition.spec.semantics.argument_lowering,
            crate::builtins::semantics::BuiltinArgumentLowering::XmlHandlerSetter
        );
        let indices: Vec<usize> = if xml {
            (1..definition.params.len()).collect()
        } else {
            crate::builtins::registry::callback_parameter_indices(definition)
        };
        (!indices.is_empty()).then_some(indices)
    });
    let Some(indices) = indices else {
        return;
    };
    if args.iter().any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_))) {
        invalidate_unknown_callable_globals(usage);
        return;
    }
    for index in indices {
        if let Some(arg) = args.get(index) {
            apply_callback_argument_effects(usage, arg);
        }
    }
}

/// Applies the receiver-binding changes a closure makes to its by-ref captures on invocation.
fn apply_capture_effects(usage: &mut Usage, effects: &HashMap<String, Option<String>>) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    for (name, class) in effects {
        match class {
            Some(class) => {
                usage.receiver_classes.insert(name.clone(), class.clone());
            }
            None => {
                usage.receiver_classes.remove(name);
            }
        }
    }
}

/// Records one method name seen without a known receiver class.
fn record_method(usage: &mut Usage, name: &str) {
    usage.methods.insert(php_symbol_key(name));
    if usage.environment_mode { usage.callable_wildcard_methods.insert(php_symbol_key(name)); }
}

/// Records one method call whose receiver class is known (`new C()->m()` or `$x->m()` after
/// `$x = new C`), so a stub cannot pair a class and a method that occur independently.
fn record_receiver_method(usage: &mut Usage, object: &crate::parser::ast::Expr, method: &str) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    for class in receiver_classes_for_expr(usage, object) {
        record_receiver_class_chain(usage, class, method);
    }
    if let ExprKind::Variable(name) = &object.kind {
        if let Some(classes) = usage.possible_receivers.get(name).cloned() {
            for class in classes {
                record_receiver_class_chain(usage, class, method);
            }
        }
    }
}

/// Applies one method call's by-reference, global and throw effects after its arguments ran.
fn apply_method_call_effects(
    usage: &mut Usage,
    method: &str,
    args: &[Expr],
    receiver_classes: &[String],
) {
    if method_may_retain_ref_on_throw(usage, receiver_classes, method, args) {
        note_may_throw(usage);
    }
    invalidate_method_by_ref_args(usage, receiver_classes, method, args);
    note_may_throw(usage);
    invalidate_method_globals(usage, receiver_classes, method);
    let assignments = method_throw_assignments(usage, receiver_classes, method);
    let always_throws = !receiver_classes.is_empty()
        && method_lookup_keys(usage, receiver_classes, method)
            .iter()
            .any(|key| usage.class_method_always_throws.contains(key));
    if always_throws {
        if !usage.receiver_dead && !usage.receiver_terminated {
            apply_global_assignments(usage, &assignments);
            note_may_throw(usage);
            usage.terminate_receiver(false);
        }
    } else {
        note_may_throw_with_assignments(usage, &assignments);
    }
}

/// Invalidates every receiver and closure fact local to the current scope after opaque
/// inline code (an opaque `eval`, or an include executed inside a literal eval fragment).
fn clear_local_receiver_state(usage: &mut Usage) {
    usage.receiver_classes.clear();
    usage.possible_receivers.clear();
    usage.array_literal_vars.clear();
    usage.closure_global_effects.clear();
    usage.closure_capture_invocations.clear();
    usage.closure_by_ref_bodies.clear();
    usage.closure_variables.clear();
}

/// Returns the literal global name of a direct `$GLOBALS['name']` lvalue.
fn direct_globals_target(target: &Expr) -> Option<&str> {
    let ExprKind::ArrayAccess { array, index } = &target.kind else {
        return None;
    };
    if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
        if let ExprKind::StringLiteral(name) = &index.kind {
            return Some(name.as_str());
        }
    }
    None
}
/// Prefix keeping function-local `$GLOBALS['name']` receiver facts separate from a same-named
/// local variable when the function never declared `global $name`.
const GLOBAL_RECEIVER_PREFIX: &str = "\0global:";

/// Returns the receiver-map key for program-global storage named `name` in the current scope.
fn global_receiver_key(usage: &Usage, name: &str) -> String {
    if usage.callable_depth == 0 || usage.declared_globals.contains(name) {
        name.to_string()
    } else {
        format!("{GLOBAL_RECEIVER_PREFIX}{name}")
    }
}

/// Returns the known receiver class held by program-global storage `name`.
fn global_receiver_class(usage: &Usage, name: &str) -> Option<String> {
    let key = global_receiver_key(usage, name);
    usage.receiver_classes.get(&key).cloned()
}

/// Updates the receiver class held by program-global storage `name`.
fn set_global_receiver_class(usage: &mut Usage, name: &str, class: Option<String>) {
    let key = global_receiver_key(usage, name);
    if usage.callable_depth == 0 || usage.declared_globals.contains(name) {
        usage.possible_receivers.remove(name);
        usage.array_literal_vars.remove(name);
    }
    match class {
        Some(class) => {
            usage.receiver_classes.insert(key, class);
        }
        None => {
            usage.receiver_classes.remove(&key);
        }
    }
}

/// Clears every receiver fact that may belong to program-global storage on this path.
fn clear_global_receiver_state(usage: &mut Usage) {
    if usage.callable_depth == 0 {
        usage.receiver_classes.clear();
        usage.possible_receivers.clear();
        usage.array_literal_vars.clear();
        clear_global_closure_state(usage);
        return;
    }
    let declared = usage.declared_globals.clone();
    usage.receiver_classes.retain(|key, _| {
        !key.starts_with(GLOBAL_RECEIVER_PREFIX) && !declared.contains(key)
    });
    usage.possible_receivers.retain(|key, _| !declared.contains(key));
    usage.array_literal_vars.retain(|key, _| !declared.contains(key));
    clear_global_closure_state(usage);
}

/// Assigns a receiver class to a direct `$GLOBALS['name']` target, preserving an existing
/// non-null receiver through `??=` just like local assignment.
fn set_global_receiver_from_assignment(usage: &mut Usage, name: &str, value: &Expr) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    if let ExprKind::NullCoalesce { value: inner, default } = &value.kind {
        let reads_same_global = direct_globals_target(inner) == Some(name)
            || matches!(&inner.kind, ExprKind::Variable(source) if source == name);
        if reads_same_global {
            if global_receiver_class(usage, name).is_some() {
                return;
            }
            let class = single_receiver_class(usage, default);
            set_global_receiver_class(usage, name, class);
            return;
        }
    }
    let class = single_receiver_class(usage, value);
    set_global_receiver_class(usage, name, class);
}

/// Records the implicit `__toString()` conversion for a receiver with a known class.
fn record_implicit_to_string(usage: &mut Usage, expr: &Expr) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    for class in receiver_classes_for_expr(usage, expr) {
        record_receiver_class_chain(usage, class, "__toString");
    }
}

/// Records a named static receiver without rooting unrelated classes' same-named methods.
fn record_static_method(usage: &mut Usage, receiver: &crate::parser::ast::StaticReceiver, method: &str) {
    usage.methods.insert(php_symbol_key(method));
    if !usage.receiver_dead && !usage.receiver_terminated {
        for class in static_receiver_classes(usage, receiver) {
            record_receiver_class_chain(usage, class, method);
        }
    }
    if !usage.environment_mode { return; }
    let class = match receiver.written_class_receiver() {
        StaticReceiver::Named(name) => Some(name.as_canonical()),
        StaticReceiver::Self_ | StaticReceiver::Static => usage.callable_current_class.clone(),
        _ => None,
    };
    if let Some(class) = class {
        usage.callable_static_methods.insert((php_symbol_key(&class), php_symbol_key(method)));
    } else {
        usage.callable_wildcard_methods.insert(php_symbol_key(method));
    }
}

/// Applies native callback roles to every construction spelling before lowering changes its shape.
fn scan_constructor_callbacks(usage: &mut Usage, receiver: &crate::parser::ast::StaticReceiver, args: &[Expr]) {
    use super::environment_callables::ConstructorCallbacks;
    usage.has_constructor_calls |= usage.environment_mode && !args.is_empty();
    let Some(metadata) = &usage.callable_constructor_metadata else { return; };
    match metadata.constructor_callbacks_for_receiver(receiver, usage.callable_current_class.as_deref()) {
        Err(()) | Ok(Some(ConstructorCallbacks::Opaque)) => usage.callable_names.unknown_call(),
        Ok(Some(ConstructorCallbacks::Slots(indices))) => {
            let opaque_order = args.iter().any(|arg| matches!(arg.kind,
                ExprKind::NamedArg { .. } | ExprKind::Spread(_)));
            for index in indices {
                if opaque_order || !args.get(index).is_some_and(|arg| record_callback_slot(usage, arg, false)) {
                    usage.callable_names.unknown_call();
                }
            }
        }
        Ok(None) => {}
    }
}

/// Records a literal callable, in every form PHP accepts one, and reports whether it was READ.
///
/// `'strlen'` names a function; `'Imagick::clear'` names a class AND a method, and is legal
/// wherever a callable is; `['Imagick', 'clear']` and `[$obj, 'clear']` are the array forms,
/// whose second element names the method. `[$obj, 'clear']` counts as read even though the
/// receiver is opaque: the method name roots every class declaring it, which is the same
/// approximation `$obj->clear()` gets.
///
/// THE RETURN VALUE IS THE POINT. `$obj->$m()` desugars to `call_user_func([$obj, $m], …)`, so it
/// arrives wearing the very array literal that `['Imagick', 'clear']` wears. Judging the argument
/// by its SHAPE calls both analysable; judging it by what could be read separates them.
fn record_literal_callable(usage: &mut Usage, expr: &Expr) -> bool {
    record_literal_callable_with_invocation(usage, expr, true)
}

/// Variant of [`record_literal_callable`] that skips receiver-method correlations when the
/// literal only creates a callable value (`Closure::fromCallable`) without invoking it.
fn record_literal_callable_with_invocation(
    usage: &mut Usage,
    expr: &Expr,
    invoked: bool,
) -> bool {
    match &expr.kind {
        ExprKind::StringLiteral(text) => {
            let Some(text) = crate::names::literal_symbol_name(text) else { return false; };
            if callable_gateway(&text) { usage.callable_names.unknown_call(); }
            if let Some((class, method)) = text.split_once("::") {
                record_class(usage, class);
                record_method(usage, method);
                true
            } else if text.is_empty() {
                false
            } else {
                record_name(usage, &text);
                true
            }
        }
        ExprKind::ArrayLiteral(items) => match items.as_slice() {
            [receiver, method] => {
                let receiver_read = if let ExprKind::StringLiteral(name) = &receiver.kind {
                    let Some(name) = crate::names::literal_symbol_name(name) else { return false; };
                    record_class(usage, &name);
                    true
                } else {
                    // Inline, `[$obj, 'm']` roots every class declaring `m`. Inside a literal
                    // fragment the interpreter resolves `[$c, 'fromArray']` against whatever
                    // builtin classes were registered, so an opaque receiver is a dynamic call.
                    !usage.scanning_eval_fragment
                };
                match &method.kind {
                    ExprKind::StringLiteral(name) => {
                        let Some(name) = crate::names::literal_symbol_name(name) else { return false; };
                        if name.eq_ignore_ascii_case("fromCallable") { usage.callable_names.unknown_call(); }
                        record_method(usage, &name);
                        if invoked {
                            if let ExprKind::Variable(receiver_name) = &receiver.kind {
                                if !usage.receiver_dead && !usage.receiver_terminated {
                                    if let Some(class) = usage.receiver_classes.get(receiver_name).cloned() {
                                        record_receiver_class_chain(usage, class, &name);
                                    }
                                }
                            }
                        }
                        receiver_read
                    }
                    _ => false,
                }
            }
            _ => false,
        },
        _ => false,
    }
}

/// Recognizes a value only after its position is known to carry a callback.
/// The ordinary expression scan still visits closure bodies and their symbol uses.
fn record_callback_slot(usage: &mut Usage, arg: &Expr, nullable: bool) -> bool {
    record_callback_slot_with_invocation(usage, arg, nullable, true)
}

/// Callback-slot variant used when the callback value is created without being invoked.
fn record_callback_slot_with_invocation(
    usage: &mut Usage,
    arg: &Expr,
    nullable: bool,
    invoked: bool,
) -> bool {
    matches!(arg.kind, ExprKind::Closure { .. })
        || (nullable && matches!(arg.kind, ExprKind::Null))
        || record_literal_callable_with_invocation(usage, arg, invoked)
}

/// Requires every catalogued callback slot to be known, preserving opaque siblings.
/// Named/spread order remains conservative before the shared call planner runs.
fn record_builtin_callbacks(usage: &mut Usage, name: &str, args: &[Expr]) -> bool {
    if let Some(definition) = crate::builtins::registry::lookup(name) {
        let xml = matches!(definition.spec.semantics.argument_lowering,
            crate::builtins::semantics::BuiltinArgumentLowering::XmlHandlerSetter);
        let indices = if xml { (1..definition.params.len()).collect() }
            else { crate::builtins::registry::callback_parameter_indices(definition) };
        if !indices.is_empty() {
            if args.iter().any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_))) {
                return false;
            }
            return indices.into_iter().fold(true, |known, index| {
                let read = args.get(index).is_some_and(|arg| record_callback_slot(usage, arg, xml));
                read && known
            });
        }
    }
    // Prelude-only boundaries retain their existing symbol scan without accepting closure data.
    args.iter().fold(false, |seen, arg| record_literal_callable(usage, arg) || seen)
}

/// Collects direct and literal-indirect function references from a program without the
/// callable-global metadata walk, keeping ordinary prelude detectors single-pass.
pub(crate) fn collect(program: &[Stmt]) -> Usage {
    let mut usage = Usage {
        user_callable_slots: user_callable_slots(program),
        ..Usage::default()
    };
    scan_program(program, &mut usage);
    usage
}

/// Collects usage plus callable metadata needed for correlated runtime-stub receiver analysis.
pub(crate) fn collect_with_receiver_metadata(program: &[Stmt]) -> Usage {
    let metadata = crate::global_decls::collect_user_callable_metadata(program);
    let mut usage = Usage {
        user_callable_slots: user_callable_slots(program),
        receiver_metadata: true,
        function_global_writes: metadata.function_globals,
        function_global_writes_all: metadata.function_globals_all,
        function_global_assignments: metadata.function_global_assignments,
        function_global_throw_assignments: metadata.function_global_throw_assignments,
        function_always_throws: metadata.function_always_throws,
        class_method_always_throws: metadata.method_always_throws,
        function_global_retained: metadata.function_global_retained,
        function_ref_assignments: metadata.function_ref_assignments,
        function_ref_throw_retained: metadata.function_ref_throw_retained,
        method_global_writes: metadata.method_globals,
        method_global_writes_all: metadata.method_globals_all,
        class_parents: metadata.class_parents,
        declared_classes: metadata.declared_classes,
        class_constructors: metadata.class_constructors,
        trait_users: metadata.trait_users,
        function_params: metadata.callables,
        method_params: metadata.methods,
        class_methods: metadata.class_methods,
        own_class_methods: metadata.own_class_methods,
        class_method_params: metadata.class_method_params,
        class_method_global_writes: metadata.class_method_globals,
        class_method_global_writes_all: metadata.class_method_globals_all,
        class_method_global_assignments: metadata.class_method_global_assignments,
        class_method_global_throw_assignments: metadata.class_method_global_throw_assignments,
        class_method_global_retained: metadata.class_method_global_retained,
        class_method_ref_assignments: metadata.class_method_ref_assignments,
        class_method_ref_throw_retained: metadata.class_method_ref_throw_retained,
        ..Usage::default()
    };
    scan_program(program, &mut usage);
    usage
}

/// Builds the program's `callable` parameter table, or `None` when it declares none.
fn user_callable_slots(program: &[Stmt]) -> Option<std::rc::Rc<super::callable_slots::UserCallableSlots>> {
    let slots = super::callable_slots::UserCallableSlots::from_program(program);
    (!slots.is_empty()).then(|| std::rc::Rc::new(slots))
}

/// Records the literals one call hands to the program's own `callable` parameters.
///
/// Only a target named before types counts: a function, a method or constructor, a first-class
/// callable of one (`"x" |> apply(...)`, `(apply(...))("x")`) and `(new Box())("x")` through
/// `__invoke`. A call through a variable (`$f("x")`) has no knowable target here, so its
/// arguments may be ordinary text and inject nothing.
fn record_user_callable_slots(expr: &Expr, usage: &mut Usage) {
    let Some(slots) = usage.user_callable_slots.clone() else {
        return;
    };
    let imports = &usage.callable_imports;
    let out = &mut usage.callable_slot_literals;
    match &expr.kind {
        ExprKind::FunctionCall { name, args } => slots.function_call(name, imports, args, out),
        ExprKind::StaticMethodCall { receiver: StaticReceiver::Named(class), method, args } => {
            slots.class_method_call(class, imports, method, args, out);
        }
        ExprKind::MethodCall { method, args, .. }
        | ExprKind::NullsafeMethodCall { method, args, .. }
        | ExprKind::StaticMethodCall { method, args, .. } => slots.method_call(method, args, out),
        ExprKind::NewObject { class_name, args } => {
            slots.class_method_call(class_name, imports, "__construct", args, out);
        }
        ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. } => slots.method_call("__construct", args, out),
        ExprKind::ExprCall { callee, args } => {
            record_named_value_call(&slots, imports, callee, args, out);
        }
        ExprKind::Pipe { value, callable } => {
            let args = std::slice::from_ref(value.as_ref());
            record_named_value_call(&slots, imports, callable, args, out);
        }
        _ => {}
    }
}

/// Records the literals a call through a syntactically named callee hands to its `callable`
/// parameters: a first-class callable of a function or method, or a freshly built object.
fn record_named_value_call(
    slots: &super::callable_slots::UserCallableSlots,
    imports: &super::callable_slots::CallableImports,
    callee: &Expr,
    args: &[Expr],
    out: &mut HashSet<String>,
) {
    match &callee.kind {
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            slots.function_call(name, imports, args, out);
        }
        ExprKind::FirstClassCallable(
            CallableTarget::Method { method, .. } | CallableTarget::StaticMethod { method, .. },
        ) => slots.method_call(method, args, out),
        ExprKind::NewObject { .. } | ExprKind::NewGeneric { .. } | ExprKind::NewScopedObject { .. } => {
            slots.method_call("__invoke", args, out);
        }
        _ => {}
    }
}

/// Collects ordinary usage plus the dispatch metadata needed to exclude unreferenced callbacks.
pub(crate) fn collect_environment(program: &[Stmt]) -> Usage {
    let metadata = crate::global_decls::collect_user_callable_metadata(program);
    let mut usage = Usage {
        environment_mode: true,
        receiver_metadata: true,
        user_callable_slots: user_callable_slots(program),
        function_global_writes: metadata.function_globals,
        function_global_writes_all: metadata.function_globals_all,
        function_global_assignments: metadata.function_global_assignments,
        function_global_throw_assignments: metadata.function_global_throw_assignments,
        function_always_throws: metadata.function_always_throws,
        class_method_always_throws: metadata.method_always_throws,
        function_global_retained: metadata.function_global_retained,
        function_ref_assignments: metadata.function_ref_assignments,
        function_ref_throw_retained: metadata.function_ref_throw_retained,
        method_global_writes: metadata.method_globals,
        method_global_writes_all: metadata.method_globals_all,
        class_parents: metadata.class_parents,
        declared_classes: metadata.declared_classes,
        class_constructors: metadata.class_constructors,
        trait_users: metadata.trait_users,
        function_params: metadata.callables,
        method_params: metadata.methods,
        class_methods: metadata.class_methods,
        own_class_methods: metadata.own_class_methods,
        class_method_params: metadata.class_method_params,
        class_method_global_writes: metadata.class_method_globals,
        class_method_global_writes_all: metadata.class_method_globals_all,
        class_method_global_assignments: metadata.class_method_global_assignments,
        class_method_global_throw_assignments: metadata.class_method_global_throw_assignments,
        class_method_global_retained: metadata.class_method_global_retained,
        class_method_ref_assignments: metadata.class_method_ref_assignments,
        class_method_ref_throw_retained: metadata.class_method_ref_throw_retained,
        ..Usage::default()
    };
    scan_program(program, &mut usage);
    // A native callback can be the only opaque call, with no source helper to activate the gate.
    if usage.has_constructor_calls && !usage.callable_names.has_unknown_target() {
        usage.callable_constructor_metadata = Some(super::environment_callables::ConstructorMetadata::collect(&usage));
        scan_program(program, &mut usage);
        usage.callable_constructor_metadata = None;
    }
    usage
}

/// Checks opaque callable demand in a fixed point rooted by executable and implicit entries.
/// Direct storage observers remain the caller's whole-program findings. Escaped literals root
/// their declarations, and any remaining unknown callable forces population.
pub(crate) fn has_reachable_unknown_callable(program: &[Stmt], all_usage: &Usage) -> bool {
    let Some(roots) = super::environment_callables::declaration_roots(all_usage) else {
        return true;
    };
    let mut roots = roots.implicit_only(all_usage);
    let parameters = all_usage.callable_parameter_inputs.prove(&all_usage.literals, &roots, &all_usage.callable_class_edges);
    let constructors = super::environment_callables::ConstructorMetadata::collect(all_usage);
    loop {
        let mut usage = Usage {
            callable_declaration_roots: Some(roots.clone()),
            callable_constructor_metadata: Some(constructors.clone()),
            callable_parameter_proof: Some(parameters.clone()),
            environment_mode: true, ..Usage::default()
        };
        scan_program(program, &mut usage);
        for name in &usage.callable_global_writes { usage.callable_names.write(name); }
        let Some(next) = super::environment_callables::declaration_roots(&usage) else { return true; };
        if !roots.expand(next) { return usage.callable_names.has_unknown_target(); }
    }
}



/// Definite caller-visible exit kind of a literal eval fragment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EvalTerminal {
    Exit,
    Throw,
}

/// Returns a literal expression's truthiness when statically known.
fn eval_static_truthy(expr: &Expr) -> Option<bool> {
    match &expr.kind {
        ExprKind::BoolLiteral(value) => Some(*value),
        ExprKind::IntLiteral(value) => Some(*value != 0),
        _ => None,
    }
}

/// Combines alternative branch terminal kinds; every branch must leave the caller.
fn combine_eval_terminals(terminals: &[Option<EvalTerminal>]) -> Option<EvalTerminal> {
    if terminals.is_empty() || terminals.iter().any(Option::is_none) {
        return None;
    }
    if terminals.iter().all(|terminal| *terminal == Some(EvalTerminal::Exit)) {
        Some(EvalTerminal::Exit)
    } else {
        Some(EvalTerminal::Throw)
    }
}

/// Returns the terminal effect of a statement's directly evaluated expression, if any.
fn eval_statement_expr_terminal(stmt: &Stmt) -> Option<EvalTerminal> {
    use crate::parser::ast::StmtKind;
    match &stmt.kind {
        StmtKind::Echo(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::Throw(expr)
        | StmtKind::Return(Some(expr))
        | StmtKind::Include { path: expr, .. }
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. }
        | StmtKind::Assign { value: expr, .. }
        | StmtKind::TypedAssign { value: expr, .. } => eval_expr_terminal(expr),
        StmtKind::ArrayAssign { index, value, .. }
        | StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            eval_expr_terminal(index).or_else(|| eval_expr_terminal(value))
        }
        StmtKind::NestedArrayAssign { target, value } => {
            eval_expr_terminal(target).or_else(|| eval_expr_terminal(value))
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            eval_expr_terminal(object).or_else(|| eval_expr_terminal(value))
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => eval_expr_terminal(object)
            .or_else(|| eval_expr_terminal(index))
            .or_else(|| eval_expr_terminal(value)),
        StmtKind::ListUnpack { value, .. } => eval_expr_terminal(value),
        _ => None,
    }
}

/// Returns whether any path through a loop body may leave before its tail (break, return, or a
/// terminal expression), so a later update/condition check is not unconditionally executed.
fn eval_body_can_skip_iteration_tail(body: &[Stmt]) -> bool {
    body.iter().any(eval_statement_can_skip_iteration_tail)
}

/// Recursively checks one statement for a path that skips a loop tail.
fn eval_statement_can_skip_iteration_tail(stmt: &Stmt) -> bool {
    if eval_statement_expr_terminal(stmt).is_some() {
        return true;
    }
    match &stmt.kind {
        StmtKind::Break(_) | StmtKind::Return(_) | StmtKind::Throw(_) => true,
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            eval_body_can_skip_iteration_tail(then_body)
                || elseif_clauses
                    .iter()
                    .any(|(_, body)| eval_body_can_skip_iteration_tail(body))
                || else_body
                    .as_ref()
                    .is_some_and(|body| eval_body_can_skip_iteration_tail(body))
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            eval_body_can_skip_iteration_tail(then_body)
                || else_body
                    .as_ref()
                    .is_some_and(|body| eval_body_can_skip_iteration_tail(body))
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::Foreach { body, .. } => eval_body_can_skip_iteration_tail(body),
        StmtKind::For { init, update, body, .. } => {
            init.as_ref().is_some_and(|stmt| eval_statement_can_skip_iteration_tail(stmt))
                || update
                    .as_ref()
                    .is_some_and(|stmt| eval_statement_can_skip_iteration_tail(stmt))
                || eval_body_can_skip_iteration_tail(body)
        }
        StmtKind::Switch { cases, default, .. } => {
            cases
                .iter()
                .any(|(_, body)| eval_body_can_skip_iteration_tail(body))
                || default
                    .as_ref()
                    .is_some_and(|body| eval_body_can_skip_iteration_tail(body))
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            eval_body_can_skip_iteration_tail(try_body)
                || catches
                    .iter()
                    .any(|catch| eval_body_can_skip_iteration_tail(&catch.body))
                || finally_body
                    .as_ref()
                    .is_some_and(|body| eval_body_can_skip_iteration_tail(body))
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => eval_body_can_skip_iteration_tail(body),
        _ => false,
    }
}

/// Returns whether any path through a loop body may leave the loop or eval normally
/// (`break`/`continue`/`return`), so a later exit in the body is not unconditional.
fn eval_body_may_leave_loop(body: &[Stmt]) -> bool {
    body.iter().any(eval_statement_may_leave_loop)
}

/// Recursively checks one statement for a normal loop/eval escape.
fn eval_statement_may_leave_loop(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Break(_) | StmtKind::Continue(_) | StmtKind::Return(_) => true,
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            eval_body_may_leave_loop(then_body)
                || elseif_clauses
                    .iter()
                    .any(|(_, body)| eval_body_may_leave_loop(body))
                || else_body
                    .as_ref()
                    .is_some_and(|body| eval_body_may_leave_loop(body))
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            eval_body_may_leave_loop(then_body)
                || else_body
                    .as_ref()
                    .is_some_and(|body| eval_body_may_leave_loop(body))
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::Foreach { body, .. } => eval_body_may_leave_loop(body),
        StmtKind::For { body, .. } => eval_body_may_leave_loop(body),
        StmtKind::Switch { cases, default, .. } => {
            cases
                .iter()
                .any(|(_, body)| eval_body_may_leave_loop(body))
                || default
                    .as_ref()
                    .is_some_and(|body| eval_body_may_leave_loop(body))
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            eval_body_may_leave_loop(try_body)
                || catches
                    .iter()
                    .any(|catch| eval_body_may_leave_loop(&catch.body))
                || finally_body
                    .as_ref()
                    .is_some_and(|body| eval_body_may_leave_loop(body))
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => eval_body_may_leave_loop(body),
        _ => false,
    }
}

/// How one switch case/default body leaves the switch when entered.
enum EvalSwitchBodyOutcome {
    /// The body definitely exits or throws before reaching its end or a switch exit.
    Terminal(EvalTerminal),
    /// The body finishes normally and falls through into the next case body.
    FallsThrough,
    /// The body can `break`/`return`/`continue` (or otherwise leave the switch normally), so
    /// the switch does not definitely terminate the caller.
    NormalExit,
}

/// Classifies one switch case/default body for the literal eval terminal check.
fn eval_switch_body_outcome(body: &[Stmt]) -> EvalSwitchBodyOutcome {
    if eval_body_may_leave_loop(body) {
        return EvalSwitchBodyOutcome::NormalExit;
    }
    match eval_statements_terminal(body) {
        Some(terminal) => EvalSwitchBodyOutcome::Terminal(terminal),
        None => EvalSwitchBodyOutcome::FallsThrough,
    }
}

/// Classifies a literal eval `switch` in label-evaluation and body-fallthrough order.
///
/// An unmatched case label that is terminal removes the unmatched continuation; ordinary
/// labels can still match and enter their body. Only when every path either terminates or is
/// resolved by a terminal fallthrough body does the switch leave the caller.
fn eval_switch_terminal(
    cases: &[(Vec<Expr>, Vec<Stmt>)],
    default: Option<&Vec<Stmt>>,
) -> Option<EvalTerminal> {
    let mut unmatched = true;
    let mut matched = vec![false; cases.len()];
    let mut outcomes: Vec<Option<EvalTerminal>> = Vec::new();
    for (index, (labels, _)) in cases.iter().enumerate() {
        if !unmatched {
            continue;
        }
        let mut may_match = false;
        for label in labels {
            if let Some(terminal) = eval_expr_terminal(label) {
                outcomes.push(Some(terminal));
                unmatched = false;
                break;
            }
            may_match = true;
        }
        if may_match {
            matched[index] = true;
        }
    }
    enum Entry {
        Case(usize),
        Default,
    }
    let mut ordered = Vec::new();
    if let Some(default_body) = default {
        let default_pos = default_body
            .first()
            .map(|stmt| (stmt.span.line, stmt.span.col));
        let mut inserted = false;
        for (index, (labels, _)) in cases.iter().enumerate() {
            if !inserted {
                let case_pos = labels.first().map(|label| (label.span.line, label.span.col));
                if let (Some(default_pos), Some(case_pos)) = (default_pos, case_pos) {
                    if default_pos <= case_pos {
                        ordered.push(Entry::Default);
                        inserted = true;
                    }
                }
            }
            ordered.push(Entry::Case(index));
        }
        if !inserted {
            ordered.push(Entry::Default);
        }
    } else {
        for index in 0..cases.len() {
            ordered.push(Entry::Case(index));
        }
    }
    let mut fallthrough = false;
    let empty: Vec<Stmt> = Vec::new();
    let default_body = default.unwrap_or(&empty);
    for entry in ordered {
        let (body, may_execute) = match entry {
            Entry::Case(index) => (&cases[index].1, matched[index] || fallthrough),
            Entry::Default => (default_body, unmatched || fallthrough),
        };
        if !may_execute {
            fallthrough = false;
            continue;
        }
        match eval_switch_body_outcome(body) {
            EvalSwitchBodyOutcome::Terminal(terminal) => {
                outcomes.push(Some(terminal));
                fallthrough = false;
            }
            EvalSwitchBodyOutcome::FallsThrough => fallthrough = true,
            EvalSwitchBodyOutcome::NormalExit => return None,
        }
    }
    if unmatched && default.is_none() {
        return None;
    }
    if fallthrough {
        return None;
    }
    combine_eval_terminals(&outcomes)
}

/// Determines whether a parsed eval fragment definitely leaves its caller (exit/throw) rather
/// than returning normally or returning from the eval itself.
fn eval_statements_terminal(body: &[Stmt]) -> Option<EvalTerminal> {
    for stmt in body {
        if let Some(terminal) = eval_statement_expr_terminal(stmt) {
            return Some(terminal);
        }
        match &stmt.kind {
            StmtKind::Return(_) | StmtKind::Break(_) | StmtKind::Continue(_) => return None,
            StmtKind::Throw(_) => return Some(EvalTerminal::Throw),
            StmtKind::If {
                then_body,
                elseif_clauses,
                else_body,
                ..
            } => {
                let mut terminals = vec![eval_statements_terminal(then_body)];
                terminals.extend(
                    elseif_clauses
                        .iter()
                        .map(|(_, body)| eval_statements_terminal(body)),
                );
                // Without an else, the untaken path falls through to the next statement, so a
                // then-only terminal (throw/exit) is only a partial exit, not the whole block's.
                match else_body {
                    Some(else_body) => {
                        terminals.push(eval_statements_terminal(else_body));
                        if let Some(terminal) = combine_eval_terminals(&terminals) {
                            return Some(terminal);
                        }
                    }
                    None => {
                        if terminals.iter().any(|terminal| terminal.is_some()) {
                            return None;
                        }
                    }
                }
            }
            StmtKind::While { condition, body } => {
                if let Some(terminal) = eval_expr_terminal(condition) {
                    return Some(terminal);
                }
                if eval_static_truthy(condition) == Some(true)
                    && !eval_body_may_leave_loop(body)
                {
                    if let Some(terminal) = eval_statements_terminal(body) {
                        return Some(terminal);
                    }
                }
            }
            StmtKind::DoWhile { body, condition } => {
                if !eval_body_may_leave_loop(body) {
                    if let Some(terminal) = eval_statements_terminal(body) {
                        return Some(terminal);
                    }
                }
                if !eval_body_can_skip_iteration_tail(body) {
                    if let Some(terminal) = eval_expr_terminal(condition) {
                        return Some(terminal);
                    }
                }
            }
            StmtKind::For {
                init,
                condition,
                update,
                body,
            } => {
                if let Some(init) = init {
                    if let Some(terminal) =
                        eval_statements_terminal(std::slice::from_ref(init.as_ref()))
                    {
                        return Some(terminal);
                    }
                }
                if let Some(condition) = condition {
                    if let Some(terminal) = eval_expr_terminal(condition) {
                        return Some(terminal);
                    }
                    if eval_static_truthy(condition) == Some(false) {
                        continue;
                    }
                }
                let always = condition
                    .as_ref()
                    .is_none_or(|condition| eval_static_truthy(condition) == Some(true));
                if always {
                    if !eval_body_may_leave_loop(body) {
                        if let Some(terminal) = eval_statements_terminal(body) {
                            return Some(terminal);
                        }
                    }
                    // The update only runs when the body can reach its tail; a body that may
                    // break, return, or leave early may skip a terminal update entirely.
                    if !eval_body_can_skip_iteration_tail(body) {
                        if let Some(update) = update {
                            if let Some(terminal) =
                                eval_statements_terminal(std::slice::from_ref(update.as_ref()))
                            {
                                return Some(terminal);
                            }
                        }
                    }
                }
            }
            StmtKind::Switch { subject, cases, default } => {
                if let Some(terminal) = eval_expr_terminal(subject) {
                    return Some(terminal);
                }
                if let Some(terminal) = eval_switch_terminal(cases, default.as_ref()) {
                    return Some(terminal);
                }
            }
            StmtKind::Try {
                try_body,
                catches,
                finally_body,
            } => {
                if eval_statements_terminal(try_body) == Some(EvalTerminal::Exit) {
                    return Some(EvalTerminal::Exit);
                }
                let mut terminals = vec![eval_statements_terminal(try_body)];
                terminals.extend(
                    catches
                        .iter()
                        .map(|catch| eval_statements_terminal(&catch.body)),
                );
                let try_terminal = combine_eval_terminals(&terminals);
                if let Some(finally_terminal) = finally_body
                    .as_ref()
                    .and_then(|body| eval_statements_terminal(body))
                {
                    return Some(match finally_terminal {
                        // A finally that exits skips the throw entirely, matching PHP.
                        EvalTerminal::Exit => EvalTerminal::Exit,
                        other => match try_terminal {
                            Some(EvalTerminal::Exit) => EvalTerminal::Exit,
                            Some(EvalTerminal::Throw) => other,
                            None => other,
                        },
                    });
                }
                if let Some(terminal) = try_terminal {
                    return Some(terminal);
                }
            }
            StmtKind::Synthetic(body)
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. } => {
                if let Some(terminal) = eval_statements_terminal(body) {
                    return Some(terminal);
                }
            }
            _ => {}
        }
    }
    None
}

/// Determines whether one eval expression directly exits or throws.
fn eval_expr_terminal(expr: &Expr) -> Option<EvalTerminal> {
    match &expr.kind {
        ExprKind::FunctionCall { name, .. }
            if matches!(
                php_symbol_key(name.as_str().trim_start_matches('\\')).as_str(),
                "exit" | "die"
            ) =>
        {
            Some(EvalTerminal::Exit)
        }
        ExprKind::Throw(_) => Some(EvalTerminal::Throw),
        ExprKind::Assignment {
            value,
            prelude,
            result_target,
            ..
        } => eval_statements_terminal(prelude)
            .or_else(|| eval_expr_terminal(value))
            .or_else(|| {
                result_target
                    .as_deref()
                    .and_then(eval_expr_terminal)
            }),
        ExprKind::Print(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. }
        | ExprKind::Reference(inner)
        | ExprKind::Clone(inner) => eval_expr_terminal(inner),
        ExprKind::BinaryOp { left, right, op } => {
            if let Some(terminal) = eval_expr_terminal(left) {
                return Some(terminal);
            }
            if matches!(op, BinOp::And | BinOp::Or | BinOp::NullCoalesce) {
                None
            } else {
                eval_expr_terminal(right)
            }
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            let left = eval_expr_terminal(value);
            if left.is_some() {
                return left;
            }
            let right = eval_expr_terminal(default);
            if left.is_some() && left == right {
                left
            } else {
                None
            }
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            if let Some(terminal) = eval_expr_terminal(condition) {
                return Some(terminal);
            }
            let then_terminal = eval_expr_terminal(then_expr);
            let else_terminal = eval_expr_terminal(else_expr);
            if then_terminal.is_some() && then_terminal == else_terminal {
                then_terminal
            } else {
                None
            }
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::ExprCall { args, .. }
        | ExprKind::ClosureCall { args, .. }
        | ExprKind::MethodCall { args, .. }
        | ExprKind::NullsafeMethodCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewDynamic { args, .. }
        | ExprKind::NewDynamicObject { args, .. }
        | ExprKind::NewScopedObject { args, .. } => {
            args.iter().find_map(eval_expr_terminal)
        }
        ExprKind::ArrayLiteral(items) => items.iter().find_map(eval_expr_terminal),
        ExprKind::ArrayLiteralAssoc(items) => items
            .iter()
            .find_map(|(key, value)| eval_expr_terminal(key).or_else(|| eval_expr_terminal(value))),
        ExprKind::ArrayLiteralMixed(items) => items
            .iter()
            .flat_map(|entry| entry.exprs())
            .find_map(eval_expr_terminal),
        ExprKind::ArrayAccess { array, index } => {
            eval_expr_terminal(array).or_else(|| eval_expr_terminal(index))
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            eval_expr_terminal(object).or_else(|| eval_expr_terminal(property))
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => eval_expr_terminal(object),
        ExprKind::Pipe { value, callable } => {
            eval_expr_terminal(value).or_else(|| eval_expr_terminal(callable))
        }
        ExprKind::InstanceOf { value, target } => {
            eval_expr_terminal(value).or_else(|| match target {
                crate::parser::ast::InstanceOfTarget::Expr(expr) => eval_expr_terminal(expr),
                _ => None,
            })
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            if let Some(terminal) = eval_expr_terminal(subject) {
                return Some(terminal);
            }
            let mut outcomes: Vec<Option<EvalTerminal>> = Vec::new();
            let mut unmatched_can_continue = true;
            for (conditions, value) in arms {
                if !unmatched_can_continue {
                    break;
                }
                let mut may_match = conditions.is_empty();
                let mut terminal_condition = None;
                for condition in conditions {
                    if let Some(terminal) = eval_expr_terminal(condition) {
                        terminal_condition = Some(terminal);
                        break;
                    }
                    may_match = true;
                }
                if let Some(terminal) = terminal_condition {
                    outcomes.push(Some(terminal));
                    if may_match {
                        match eval_expr_terminal(value) {
                            Some(value_terminal) => outcomes.push(Some(value_terminal)),
                            None => return None,
                        }
                    }
                    unmatched_can_continue = false;
                    break;
                }
                if may_match {
                    match eval_expr_terminal(value) {
                        Some(terminal) => outcomes.push(Some(terminal)),
                        None => return None,
                    }
                }
            }
            if unmatched_can_continue {
                let default = default.as_deref()?;
                outcomes.push(eval_expr_terminal(default));
            }
            combine_eval_terminals(&outcomes)
        }
        _ => None,
    }
}

/// Returns whether one expression can throw (directly or through a nested expression).
fn expr_may_throw(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Throw(_) => true,
        ExprKind::Runtime(runtime) => runtime.exprs().any(expr_may_throw),
        ExprKind::Reference(inner)
        | ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::Clone(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Spread(inner)
        | ExprKind::NamedArg { value: inner, .. } => expr_may_throw(inner),
        ExprKind::BinaryOp { left, right, .. } => expr_may_throw(left) || expr_may_throw(right),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => expr_may_throw(value) || expr_may_throw(default),
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            expr_may_throw(condition) || expr_may_throw(then_expr) || expr_may_throw(else_expr)
        }
        ExprKind::Assignment { target, value, result_target, prelude, .. } => {
            expr_may_throw(target)
                || expr_may_throw(value)
                || result_target.as_ref().is_some_and(|expr| expr_may_throw(expr))
                || prelude.iter().any(stmt_may_throw)
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::MethodCall { args, .. }
        | ExprKind::ArrayLiteral(args) => args.iter().any(expr_may_throw),
        _ => false,
    }
}

/// Returns whether a literal eval fragment can throw on any path.
fn fragment_may_throw(body: &[Stmt]) -> bool {
    body.iter().any(stmt_may_throw)
}

/// Recursively checks one statement for a throw path.
fn stmt_may_throw(stmt: &Stmt) -> bool {
    if eval_statement_expr_terminal(stmt) == Some(EvalTerminal::Throw) {
        return true;
    }
    match &stmt.kind {
        StmtKind::Throw(_) => true,
        StmtKind::ExprStmt(expr) | StmtKind::Echo(expr) => expr_may_throw(expr),
        StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
            stmt_may_throw_list(then_body)
                || elseif_clauses.iter().any(|(_, body)| stmt_may_throw_list(body))
                || else_body.as_ref().is_some_and(|body| stmt_may_throw_list(body))
        }
        StmtKind::While { body, .. } | StmtKind::DoWhile { body, .. } | StmtKind::Foreach { body, .. } => {
            stmt_may_throw_list(body)
        }
        StmtKind::For { init, update, body, .. } => {
            init.as_deref().is_some_and(stmt_may_throw)
                || update.as_deref().is_some_and(stmt_may_throw)
                || stmt_may_throw_list(body)
        }
        StmtKind::Switch { cases, default, .. } => {
            cases.iter().any(|(_, body)| stmt_may_throw_list(body))
                || default.as_ref().is_some_and(|body| stmt_may_throw_list(body))
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            // A finally that exits overrides a try-body throw for terminal purposes.
            if finally_body
                .as_ref()
                .and_then(|body| eval_statements_terminal(body))
                == Some(EvalTerminal::Exit)
            {
                false
            } else {
                stmt_may_throw_list(try_body)
                    || catches.iter().any(|catch| stmt_may_throw_list(&catch.body))
                    || finally_body.as_ref().is_some_and(|body| stmt_may_throw_list(body))
            }
        }
        StmtKind::Synthetic(body) | StmtKind::NamespaceBlock { body, .. } | StmtKind::IncludeOnceGuard { body, .. } => {
            stmt_may_throw_list(body)
        }
        _ => false,
    }
}

/// Checks a statement list for a throw path.
fn stmt_may_throw_list(body: &[Stmt]) -> bool {
    body.iter().any(stmt_may_throw)
}

/// Scans the source of a literal `eval` as the inline code it will run as, returning false
/// when the argument is not a string literal or does not parse (the interpreter reports the
/// latter at runtime). The fragment's own names, literals and hazards land in `usage` exactly
/// as if the statements were spelled inline; a runtime `include` inside it is introspection.
fn scan_literal_eval_fragment(source: Option<&Expr>, usage: &mut Usage) -> bool {
    let Some(Expr {
        kind: ExprKind::StringLiteral(source),
        ..
    }) = source
    else {
        return false;
    };
    let Some(fragment) =
        crate::eval_aot::parse_literal_fragment(source, crate::strict_php::is_enabled())
    else {
        return false;
    };
    // A fragment whose scan will collect thrown states is not a definite terminal, even when a
    // trailing `exit` makes the static classifier say Exit: the conditional throw path survives.
    // A fragment that can throw on any path is never a definite terminal: even a trailing exit
    // leaves the conditional throw path live for enclosing catches.
    let static_terminal = eval_statements_terminal(&fragment);
    let fragment_throws_at_runtime = fragment_may_throw(&fragment);
    let terminal = match static_terminal {
        // A conditional throw path survives a trailing exit; an unconditional throw still
        // terminates the caller as a throw.
        Some(EvalTerminal::Exit) if fragment_throws_at_runtime && static_terminal != Some(EvalTerminal::Throw) => None,
        other => other,
    };
    let outer = std::mem::replace(&mut usage.scanning_eval_fragment, true);
    // Runtime eval starts in the global namespace with no inherited `use` imports, while
    // keeping the caller's variable scope (`$this`/locals); restore the lexical context after.
    let outer_namespace = std::mem::take(&mut usage.current_namespace);
    let outer_imports = std::mem::take(&mut usage.callable_imports);
    let outer_termination = usage.take_receiver_termination();
    let outer_dead = usage.receiver_dead;
    let outer_throw_scopes = std::mem::take(&mut usage.throw_scopes);
    let outer_jump_scopes = std::mem::take(&mut usage.jump_scopes);
    let outer_finally_scopes = std::mem::take(&mut usage.finally_scopes);
    let saved_return_states = std::mem::take(&mut usage.eval_return_states);
    usage.eval_depths.push(usage.callable_depth);
    // The fragment's own dynamic calls are judged on their own: the two flags are cleared for
    // the scan and restored afterwards, so inline code that already made a computed call does
    // not hide the one the fragment makes.
    let dynamic_call_before = std::mem::take(&mut usage.dynamic_function_call);
    let dynamic_class_before = std::mem::take(&mut usage.constructs_dynamic_class);
    usage.throw_scopes.push(Vec::new());
    scan_program(&fragment, usage);
    let fragment_scope_throws = usage.throw_scopes.pop().unwrap_or_default();
    usage.eval_depths.pop();
    let final_terminated = usage.receiver_terminated;
    let final_exited = usage.receiver_exited;
    let final_state = usage.receiver_classes.clone();
    let returned_states = std::mem::take(&mut usage.eval_return_states);
    let has_return_continuation = !returned_states.is_empty();
    // A literal fragment can still throw on one path while another exits or returns, so its
    // collected throw states belong to the caller's active catch scopes, not a discarded stack.
    let fragment_throws = fragment_scope_throws;
    let fragment_has_throws = !fragment_throws.is_empty();
    usage.eval_return_states = saved_return_states;
    usage.scanning_eval_fragment = outer;
    usage.current_namespace = outer_namespace;
    usage.callable_imports = outer_imports;
    usage.receiver_terminated = outer_termination.0;
    usage.receiver_exited = outer_termination.1;
    usage.receiver_dead = outer_dead;
    usage.throw_scopes = outer_throw_scopes;
    usage.jump_scopes = outer_jump_scopes;
    usage.finally_scopes = outer_finally_scopes;
    if terminal != Some(EvalTerminal::Exit) {
        for state in fragment_throws.iter().cloned() {
            if let Some(scope) = usage.throw_scopes.last_mut() {
                scope.push(state);
            }
        }
    }

    let mut continuations = returned_states;
    // A conditional throw inside the fragment is a live continuation for the caller's catch
    // handlers even when the trailing statement exits on another path; a definite exit clears it.
    if terminal == Some(EvalTerminal::Exit) && !has_return_continuation {
        continuations.clear();
    } else if !fragment_throws.is_empty() && terminal != Some(EvalTerminal::Throw) {
        if !continuations.contains(&final_state) {
            continuations.push(final_state.clone());
        }
    } else if terminal.is_none() && !final_terminated {
        if !continuations.contains(&final_state) {
            continuations.push(final_state.clone());
        }
    }
    if !continuations.is_empty() {
        if !usage.receiver_dead {
            if let Some(merged) = merge_state_maps(continuations) {
                usage.receiver_classes = merged;
                usage.clear_receiver_termination();
            }
            if fragment_has_throws && terminal != Some(EvalTerminal::Exit) {
                // Keep a live continuation AND the thrown catch state: the exit path does not
                // erase the conditional throw path's receiver binding.
                note_may_throw(usage);
            }
        }
    } else if let Some(terminal) = terminal.filter(|_| !fragment_has_throws) {
        if !usage.receiver_dead {
            match terminal {
                EvalTerminal::Exit => note_finally_entry(usage, true),
                EvalTerminal::Throw => note_may_throw(usage),
            }
            usage.terminate_receiver(matches!(terminal, EvalTerminal::Exit));
        }
    } else if final_terminated && !usage.receiver_dead {
        if final_exited {
            note_finally_entry(usage, true);
        } else {
            note_abrupt_state(usage);
        }
        usage.terminate_receiver(final_exited);
    }
    // Inline, a computed call or `new $c` is answered by rooting the names the program spells,
    // because the compiled call site fails loudly when the pruner guessed wrong. The interpreter
    // resolves the same constructs against whatever the binary registered and reports a missing
    // builtin as if the program never had it, so inside a fragment they are introspection: the
    // whole surface stays registered, exactly as it did when every eval was opaque.
    if usage.dynamic_function_call || usage.constructs_dynamic_class {
        usage.introspects = true;
    }
    if usage.constructs_dynamic_class {
        usage.ffi_introspects = true;
    }
    usage.dynamic_function_call |= dynamic_call_before;
    usage.constructs_dynamic_class |= dynamic_class_before;
    true
}

/// Records a literal extension-name query argument as a query-only literal, returning
/// false when the expression is not a constant string so normal scanning still applies.
fn record_extension_query_argument(expr: &Expr, usage: &mut Usage) -> bool {
    let mut value = expr;
    while let ExprKind::NamedArg { value: inner, .. } | ExprKind::Spread(inner) = &value.kind {
        value = inner;
    }
    let Some(folded) = folded_concat_literal(value) else {
        return false;
    };
    if let Some(text) = crate::names::literal_symbol_name(&folded) {
        usage
            .literals
            .insert(php_symbol_key(text.trim_start_matches('\\')));
    }
    true
}

/// Folds a concatenation tree whose leaves are all string literals.
///
/// Returns `None` as soon as one leaf is not a literal, so a partly dynamic expression is
/// never mistaken for a statically known callable name.
pub(super) fn folded_concat_literal(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::StringLiteral(text) => Some(text.clone()),
        ExprKind::BinaryOp { left, right, op: BinOp::Concat } => Some(format!(
            "{}{}",
            folded_concat_literal(left)?,
            folded_concat_literal(right)?
        )),
        _ => None,
    }
}

/// Records one normalized PHP function name.
fn record_name(usage: &mut Usage, name: &str) {
    usage
        .functions
        .insert(php_symbol_key(name.trim_start_matches('\\')));
}

/// Records a literal callback/probe target when it denotes a free function.
fn record_literal_function(usage: &mut Usage, expr: Option<&Expr>) {
    let Some(Expr {
        kind: ExprKind::StringLiteral(name),
        ..
    }) = expr
    else {
        return;
    };
    if let Some(name) = crate::names::literal_symbol_name(name) {
        if !name.contains("::") && !name.is_empty() {
            record_name(usage, &name);
            usage
                .probe_only_functions
                .insert(php_symbol_key(name.trim_start_matches('\\')));
        }
    }
}

/// Scans parameter default expressions.
fn scan_params(
    params: &[(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
    owner: Option<&str>,
    usage: &mut Usage,
) {
    for (index, (name, ty, default, _)) in params.iter().enumerate() {
        if owner.zip(usage.callable_parameter_proof.as_ref())
            .is_some_and(|(owner, proof)| proof.contains(owner, index))
        {
            usage.callable_names.simple_binding(name);
        } else { usage.callable_names.write(name); }
        if let Some(ty) = ty {
            scan_type(ty, usage);
        }
        if let Some(default) = default {
            scan_expr(default, usage);
        }
    }
}

/// Records every class named by a type expression.
///
/// A type hint is a reference: a kept method whose parameter is typed `ImagickPixel` needs that
/// class to exist, so the closure has to follow hints as well as call sites.
fn scan_type(ty: &crate::parser::ast::TypeExpr, usage: &mut Usage) {
    use crate::parser::ast::TypeExpr;
    match ty {
        TypeExpr::Named(name) => record_class_name(usage, name),
        TypeExpr::Nullable(inner) | TypeExpr::Array(inner) | TypeExpr::Buffer(inner) => {
            scan_type(inner, usage)
        }
        // Both halves, so a prelude class named only in an `array<K, V>` key or value is not
        // pruned out from under the program that declared it.
        TypeExpr::AssocArray { key, value } => {
            scan_type(key, usage);
            scan_type(value, usage);
        }
        TypeExpr::Union(members) | TypeExpr::Intersection(members) => {
            for member in members {
                scan_type(member, usage);
            }
        }
        TypeExpr::Ptr(Some(name)) => record_class_name(usage, name),
        _ => {}
    }
}

/// Scans one class property's type and initializer.
fn scan_property(property: &ClassProperty, usage: &mut Usage) {
    if let Some(ty) = &property.type_expr {
        scan_type(ty, usage);
    }
    if let Some(default) = &property.default {
        scan_expr(default, usage);
    }
}

/// Scans one class-like method body, parameter types and defaults.
fn scan_method(method: &ClassMethod, usage: &mut Usage, can_exclude: bool) {
    let name = usage.callable_current_class.as_ref()
        .map(|class| format!("{class}::{}", method.name));
    if usage.environment_mode {
        // Trait/enum/interface methods may have no lexical class in this scan.
        usage.callable_parameter_inputs.declaration(
            name.as_deref().unwrap_or(&method.name), &method.params,
            can_exclude && method.attributes.is_empty(),
        );
    }
    scan_callable(
        name.as_deref().filter(|_| can_exclude && method.attributes.is_empty()),
        &method.params, method.variadic.as_deref(), method.return_type.as_ref(), &method.body, usage,
    );
}

/// Scans a callable contract/body only after its entry becomes reachable in the environment walk.
/// A missing name means an implicit, inherited, attributed or trait entry that stays conservative.
fn scan_callable(
    name: Option<&str>,
    params: &[(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
    variadic: Option<&str>,
    return_type: Option<&crate::parser::ast::TypeExpr>,
    body: &[Stmt],
    usage: &mut Usage,
) {
    let exclude = name.zip(usage.callable_declaration_roots.as_ref()).is_some_and(|(name, roots)| {
        !super::environment_callables::is_referenced(roots, name)
    });
    if exclude { return; }
    let outer_receivers = enter_receiver_scope(usage);
    let outer = enter_callable_scope(usage, &[]);
    let outer_throws = std::mem::take(&mut usage.throw_scopes);
    let outer_jumps = std::mem::take(&mut usage.jump_scopes);
    let outer_finally = std::mem::take(&mut usage.finally_scopes);
    let outer_closures = std::mem::take(&mut usage.closure_global_effects);
    let outer_array_literals = std::mem::take(&mut usage.array_literal_vars);
    let outer_possible_receivers = std::mem::take(&mut usage.possible_receivers);
    let outer_termination = usage.take_receiver_termination();
    let outer_dead = std::mem::replace(&mut usage.receiver_dead, false);
    let outer_closure_variables = std::mem::take(&mut usage.closure_variables);
    let outer_capture_invocations =
        std::mem::take(&mut usage.closure_capture_invocations);
    let outer_by_ref_bodies = std::mem::take(&mut usage.closure_by_ref_bodies);
    let outer_active_captures = std::mem::take(&mut usage.active_capture_refs);
    let outer_written_captures = std::mem::take(&mut usage.written_capture_refs);
    let outer_declared_globals = std::mem::take(&mut usage.declared_globals);
    usage.callable_depth += 1;
    scan_params(params, name, usage);
    if let Some(name) = variadic { usage.callable_names.write(name); }
    if let Some(ty) = return_type {
        scan_type(ty, usage);
    }
    let outer_returns_callable = std::mem::replace(
        &mut usage.returns_callable,
        return_type.is_some_and(crate::parser::ast::TypeExpr::declares_callable),
    );
    scan_program(body, usage);
    usage.callable_depth = usage.callable_depth.saturating_sub(1);
    usage.returns_callable = outer_returns_callable;
    usage.throw_scopes = outer_throws;
    usage.jump_scopes = outer_jumps;
    usage.finally_scopes = outer_finally;
    usage.closure_global_effects = outer_closures;
    usage.array_literal_vars = outer_array_literals;
    usage.possible_receivers = outer_possible_receivers;
    usage.declared_globals = outer_declared_globals;
    usage.receiver_terminated = outer_termination.0;
    usage.receiver_exited = outer_termination.1;
    usage.receiver_dead = outer_dead;
    usage.closure_variables = outer_closure_variables;
    usage.closure_capture_invocations = outer_capture_invocations;
    usage.closure_by_ref_bodies = outer_by_ref_bodies;
    usage.active_capture_refs = outer_active_captures;
    usage.written_capture_refs = outer_written_captures;
    leave_callable_scope(usage, outer);
    leave_receiver_scope(usage, outer_receivers);
}

/// Re-scans a closure body with invocation-time receiver bindings without leaking any
/// callable-local state back into the caller. Method/receiver pairs recorded during the scan
/// stay in the shared symbol tables so stub correlation sees the invocation context.
#[allow(clippy::too_many_arguments)]
fn scan_closure_body_isolated(
    usage: &mut Usage,
    params: &[(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
    variadic: Option<&str>,
    body: &[Stmt],
    captures: &[String],
    capture_refs: &[String],
    start_receivers: HashMap<String, String>,
) {
    usage
        .storage_variables
        .extend(captures.iter().chain(capture_refs).cloned());
    let outer_receivers = enter_receiver_scope(usage);
    let outer = enter_callable_scope(usage, captures);
    let outer_throws = std::mem::take(&mut usage.throw_scopes);
    let outer_jumps = std::mem::take(&mut usage.jump_scopes);
    let outer_finally = std::mem::take(&mut usage.finally_scopes);
    let outer_closures = std::mem::take(&mut usage.closure_global_effects);
    let outer_array_literals = std::mem::take(&mut usage.array_literal_vars);
    let outer_possible_receivers = std::mem::take(&mut usage.possible_receivers);
    let outer_termination = usage.take_receiver_termination();
    let outer_dead = std::mem::replace(&mut usage.receiver_dead, false);
    let outer_closure_variables = std::mem::take(&mut usage.closure_variables);
    let outer_capture_invocations = std::mem::take(&mut usage.closure_capture_invocations);
    let outer_by_ref_bodies = std::mem::take(&mut usage.closure_by_ref_bodies);
    let outer_active_captures = std::mem::take(&mut usage.active_capture_refs);
    let outer_written_captures = std::mem::take(&mut usage.written_capture_refs);
    let outer_declared_globals = std::mem::take(&mut usage.declared_globals);
    let outer_returns_callable = std::mem::replace(&mut usage.returns_callable, false);
    scan_params(params, None, usage);
    usage.receiver_classes = start_receivers;
    usage.callable_depth += 1;
    if let Some(name) = variadic {
        usage.callable_names.write(name);
    }
    scan_program(body, usage);
    usage.callable_depth = usage.callable_depth.saturating_sub(1);
    usage.returns_callable = outer_returns_callable;
    usage.throw_scopes = outer_throws;
    usage.jump_scopes = outer_jumps;
    usage.finally_scopes = outer_finally;
    usage.closure_global_effects = outer_closures;
    usage.array_literal_vars = outer_array_literals;
    usage.possible_receivers = outer_possible_receivers;
    usage.declared_globals = outer_declared_globals;
    usage.receiver_terminated = outer_termination.0;
    usage.receiver_exited = outer_termination.1;
    usage.receiver_dead = outer_dead;
    usage.closure_variables = outer_closure_variables;
    usage.closure_capture_invocations = outer_capture_invocations;
    usage.closure_by_ref_bodies = outer_by_ref_bodies;
    usage.active_capture_refs = outer_active_captures;
    usage.written_capture_refs = outer_written_captures;
    leave_callable_scope(usage, outer);
    leave_receiver_scope(usage, outer_receivers);
}

/// Starts a callable-local receiver map: PHP variables do not cross function boundaries.
fn enter_receiver_scope(usage: &mut Usage) -> HashMap<String, String> {
    std::mem::take(&mut usage.receiver_classes)
}

/// Restores the enclosing receiver map after a callable.
fn leave_receiver_scope(usage: &mut Usage, outer: HashMap<String, String>) {
    usage.receiver_classes = outer;
}

/// Separates callable-local bindings while preserving only explicitly captured identities.
fn enter_callable_scope(usage: &mut Usage, captures: &[String]) -> Option<super::callable_names::CallableNames> {
    usage.callable_parameter_proof.as_ref()?;
    let inner = usage.callable_names.captures(captures);
    Some(std::mem::replace(&mut usage.callable_names, inner))
}

/// Propagates unresolved child calls without leaking its local identities into its parent.
fn leave_callable_scope(usage: &mut Usage, outer: Option<super::callable_names::CallableNames>) {
    if let Some(mut outer) = outer {
        if usage.callable_names.has_unknown_target() { outer.unknown_call(); }
        usage.callable_names = outer;
    }
}

/// Scans one class constant initializer.
fn scan_class_const(constant: &ClassConst, usage: &mut Usage) {
    scan_expr(&constant.value, usage);
}

/// Returns the literal `$GLOBALS['name']` key written by an lvalue chain, `Some(None)` for a
/// computed/nested global write, or `None` when the lvalue does not address `$GLOBALS`.
fn globals_write_key(target: &Expr) -> Option<Option<&str>> {
    match &target.kind {
        ExprKind::Variable(name) if name == "GLOBALS" => Some(None),
        ExprKind::ArrayAccess { array, index } => {
            if let ExprKind::Variable(name) = &array.kind {
                if name == "GLOBALS" {
                    return Some(match &index.kind {
                        ExprKind::StringLiteral(key) => Some(key.as_str()),
                        ExprKind::IntLiteral(_) => None,
                        _ => None,
                    });
                }
            }
            globals_write_key(array)
        }
        ExprKind::Reference(inner) | ExprKind::NamedArg { value: inner, .. } => {
            globals_write_key(inner)
        }
        _ => None,
    }
}

/// Captures the current receiver state for every active try scope at a potentially
/// throwing operation; callables and already-terminated paths contribute nothing.
fn note_may_throw(usage: &mut Usage) {
    note_thrown_state(usage, None);
}

/// Captures one throwing path with its exact exception class when the expression names one.
fn note_thrown_state(usage: &mut Usage, exception: Option<String>) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    let token = usage.throw_entry_token;
    usage.throw_entry_token = usage.throw_entry_token.wrapping_add(1);
    note_finally_throw_entries(usage, token);
    if usage.throw_scopes.is_empty() {
        return;
    }
    let state = usage.receiver_classes.clone();
    if let Some(scope) = usage.throw_scopes.last_mut() {
        scope.push(ThrownState { state, exception, finally_token: token });
    }
}

/// Returns the exact exception class of a directly thrown `new Class()` expression.
fn throw_exception_type(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::NewObject { class_name, .. } => {
            Some(php_symbol_key(class_name.as_str()))
        }
        ExprKind::NewScopedObject {
            receiver: crate::parser::ast::StaticReceiver::Named(name),
            ..
        } => Some(php_symbol_key(name.as_str())),
        ExprKind::Reference(inner) => throw_exception_type(inner),
        ExprKind::Assignment { value, .. } => throw_exception_type(value),
        _ => None,
    }
}

/// Returns the builtin parent of a throwable class for catch-compatibility routing.
///
/// Mirrors the internal PHP 8.5 throwable inheritance hierarchy; userland parents come from
/// `Usage::class_parents` first.
fn builtin_exception_parent(key: &str) -> Option<&'static str> {
    match key {
        "error" | "exception" => Some("throwable"),
        "typeerror" | "valueerror" | "arithmeticerror" | "unhandledmatcherror"
        | "assertionerror" | "fibererror" | "compileerror" | "dateerror"
        | "ffi\\exception" | "random\\randomerror" | "uri\\urierror" => Some("error"),
        "argumentcounterror" => Some("typeerror"),
        "divisionbyzeroerror" => Some("arithmeticerror"),
        "parseerror" => Some("compileerror"),
        "dateobjecterror" | "daterangeerror" => Some("dateerror"),
        "errorexception" | "runtimeexception" | "logicexception" | "jsonexception"
        | "reflectionexception" | "intlexception" | "dateexception" | "domexception"
        | "dom\\domexception" | "closedgeneratorexception" | "pharexception"
        | "random\\randomexception" | "requestparsebodyexception" | "soapfault"
        | "sodiumexception" | "sqlite3exception" | "uri\\uriexception"
        | "filter\\filterexception" => Some("exception"),
        "badfunctioncallexception" | "invalidargumentexception" | "domainexception"
        | "lengthexception" | "outofrangeexception" => Some("logicexception"),
        "badmethodcallexception" => Some("badfunctioncallexception"),
        "outofboundsexception" | "overflowexception" | "rangeexception"
        | "underflowexception" | "unexpectedvalueexception" | "pdoexception"
        | "mysqli_sql_exception" | "snmpexception" => Some("runtimeexception"),
        "dateinvalidoperationexception" | "dateinvalidtimezoneexception"
        | "datemalformedintervalstringexception" | "datemalformedperiodstringexception"
        | "datemalformedstringexception" => Some("dateexception"),
        "ffi\\parserexception" => Some("ffi\\exception"),
        "filter\\filterfailedexception" => Some("filter\\filterexception"),
        "random\\brokenrandomengineerror" => Some("random\\randomerror"),
        "uri\\invaliduriexception" => Some("uri\\uriexception"),
        "uri\\whatwg\\invalidurlexception" => Some("uri\\invaliduriexception"),
        _ => None,
    }
}

/// Returns whether a thrown class can be caught by any of the catch clause's types.
fn exception_matches_catch(
    usage: &Usage,
    thrown: &str,
    catch_types: &[crate::names::Name],
) -> bool {
    for catch in catch_types {
        let catch_key = php_symbol_key(catch.as_str());
        if catch_key == "throwable" || catch_key == thrown {
            return true;
        }
        let mut current = thrown.to_string();
        let mut seen = HashSet::new();
        while seen.insert(current.clone()) {
            if current == catch_key {
                return true;
            }
            if let Some(parent) = usage.class_parents.get(&current) {
                current = parent.clone();
                continue;
            }
            match builtin_exception_parent(&current) {
                Some(parent) => current = parent.to_string(),
                None => break,
            }
        }
    }
    false
}

/// Records the current receiver state at an abrupt exit so an enclosing `finally` body is
/// scanned with every state that can enter it.
fn note_abrupt_state(usage: &mut Usage) {
    note_finally_entry(usage, false);
}

/// Records one abrupt exit entry, marking `exit`/`die` paths that skip `finally` execution.
fn note_finally_entry(usage: &mut Usage, exited: bool) {
    if usage.receiver_dead {
        return;
    }
    let entry = FinallyEntry {
        state: usage.receiver_classes.clone(),
        exited,
        throw_token: None,
    };
    for scope in &mut usage.finally_scopes {
        scope.entries.push(entry.clone());
    }
}

/// Records one thrown abrupt exit in every active finally scope under a catch-cancellable token.
fn note_finally_throw_entries(usage: &mut Usage, token: u64) {
    if usage.receiver_dead {
        return;
    }
    let entry = FinallyEntry {
        state: usage.receiver_classes.clone(),
        exited: false,
        throw_token: Some(token),
    };
    for scope in &mut usage.finally_scopes {
        scope.entries.push(entry.clone());
    }
}

/// Removes thrown finally entries once an inner catch handles that exception.
fn retract_finally_throw_token(usage: &mut Usage, token: u64) {
    for scope in &mut usage.finally_scopes {
        scope.entries.retain(|entry| entry.throw_token != Some(token));
    }
}

/// Records one `break`/`continue` jump and marks its path terminated; the target scope is
/// counted outward using PHP's depth semantics where switches also count for `continue`.
fn record_jump(usage: &mut Usage, level: usize, is_continue: bool) {
    if usage.receiver_dead {
        return;
    }
    let state = usage.receiver_classes.clone();
    let len = usage.jump_scopes.len();
    if let Some(index) = len.checked_sub(level.max(1)) {
        // Only finally scopes opened inside the target loop/switch are unwound by this jump;
        // a break from an inner loop inside `try` stays inside the try.
        for finally in &mut usage.finally_scopes {
            if finally.jump_depth > index {
                finally.entries.push(FinallyEntry {
                    state: state.clone(),
                    exited: false,
                    throw_token: None,
                });
            }
        }
        let scope = &mut usage.jump_scopes[index];
        if is_continue && scope.kind == JumpKind::Loop {
            scope.continues.push(state);
        } else {
            // A switch consumed by `break` (or `continue` targeting a switch) exits it.
            scope.breaks.push(state);
        }
    } else {
        note_abrupt_state(usage);
    }
    usage.terminate_receiver(false);
}

/// Returns whether an expression is a statically empty array literal (zero foreach iterations).
/// Extracts the value expressions an array literal evaluates, including associative and
/// mixed literal entries (spreads keep an `ExprKind::Spread` placeholder so unknown entries
/// stay unknown to receiver-class candidate analysis).
fn literal_array_values(expr: &Expr) -> Option<Vec<Expr>> {
    let values: Vec<Expr> = match &expr.kind {
        ExprKind::ArrayLiteral(items) => items.clone(),
        ExprKind::ArrayLiteralAssoc(pairs) => {
            pairs.iter().map(|(_, value)| value.clone()).collect()
        }
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .map(|entry| match entry {
                crate::parser::ast::ArrayEntry::Value(value)
                | crate::parser::ast::ArrayEntry::Keyed(_, value)
                | crate::parser::ast::ArrayEntry::Reference(value)
                | crate::parser::ast::ArrayEntry::KeyReference(_, value) => value.clone(),
                crate::parser::ast::ArrayEntry::Spread(inner) => {
                    Expr::new(ExprKind::Spread(Box::new(inner.clone())), inner.span)
                }
            })
            .collect(),
        _ => return None,
    };
    (!values.is_empty()).then_some(values)
}

/// Returns whether an array literal expression has no elements in any literal shape.
fn array_literal_is_empty(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::ArrayLiteral(items) => items.is_empty(),
        ExprKind::ArrayLiteralAssoc(items) => items.is_empty(),
        ExprKind::ArrayLiteralMixed(entries) => entries.is_empty(),
        _ => false,
    }
}

/// Resolves a statically known empty/non-empty array literal, including known-variable spreads.
fn expr_array_literal_fact(usage: &Usage, expr: &Expr) -> Option<ArrayLiteralFact> {
    match &expr.kind {
        ExprKind::Variable(name) => usage.array_literal_vars.get(name).copied(),
        ExprKind::ArrayLiteral(items) => {
            let mut all_empty = true;
            for item in items {
                match &item.kind {
                    ExprKind::Spread(inner) => match expr_array_literal_fact(usage, inner) {
                        Some(ArrayLiteralFact::Empty) => {}
                        Some(ArrayLiteralFact::NonEmpty) => return Some(ArrayLiteralFact::NonEmpty),
                        None => all_empty = false,
                    },
                    _ => return Some(ArrayLiteralFact::NonEmpty),
                }
            }
            all_empty.then_some(ArrayLiteralFact::Empty)
        }
        ExprKind::ArrayLiteralAssoc(items) => {
            if items.is_empty() {
                Some(ArrayLiteralFact::Empty)
            } else {
                Some(ArrayLiteralFact::NonEmpty)
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            let mut all_empty = true;
            for entry in entries {
                match entry {
                    crate::parser::ast::ArrayEntry::Spread(inner) => {
                        match expr_array_literal_fact(usage, inner) {
                            Some(ArrayLiteralFact::Empty) => {}
                            Some(ArrayLiteralFact::NonEmpty) => {
                                return Some(ArrayLiteralFact::NonEmpty);
                            }
                            None => all_empty = false,
                        }
                    }
                    _ => return Some(ArrayLiteralFact::NonEmpty),
                }
            }
            all_empty.then_some(ArrayLiteralFact::Empty)
        }
        _ => None,
    }
}

/// Records the statically known array emptiness of one variable assignment.
fn record_array_literal_assignment(usage: &mut Usage, name: &str, value: &Expr) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    let fact = expr_array_literal_fact(usage, value);
    match fact {
        Some(fact) => {
            usage.array_literal_vars.insert(name.to_string(), fact);
        }
        None => {
            usage.array_literal_vars.remove(name);
        }
    }
}

/// Returns the root variable of an array lvalue chain, when it starts at one.
fn array_lvalue_root_variable(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Variable(name) => Some(name.as_str()),
        ExprKind::ArrayAccess { array, .. } => array_lvalue_root_variable(array),
        ExprKind::Reference(inner) | ExprKind::NamedArg { value: inner, .. } => {
            array_lvalue_root_variable(inner)
        }
        _ => None,
    }
}

/// Public wrapper over [`array_lvalue_root_variable`] for lowering callers that clear tracked
/// facts on an in-place array write.
pub(crate) fn array_lvalue_root_variable_public(expr: &Expr) -> Option<&str> {
    array_lvalue_root_variable(expr)
}

/// Scans one conditional branch from the incoming receiver bindings and returns the
/// bindings that branch ends with plus whether it can still fall through.
fn scan_receiver_branch(
    body: &[Stmt],
    usage: &mut Usage,
    incoming: &HashMap<String, String>,
    incoming_closures: &ClosureBranchState,
) -> ReceiverBranch {
    usage.receiver_classes = incoming.clone();
    usage.clear_receiver_termination();
    usage.restore_closure_state(incoming_closures);
    scan_program(body, usage);
    let (terminated, exited) = usage.take_receiver_termination();
    ReceiverBranch {
        state: std::mem::take(&mut usage.receiver_classes),
        terminated,
        exited,
        closures: usage.capture_closure_state(),
    }
}

/// Scans one expression branch from the incoming receiver bindings and returns the
/// bindings that branch ends with plus whether it terminates the current path.
fn scan_expr_receiver_branch(
    expr: &Expr,
    usage: &mut Usage,
    incoming: &HashMap<String, String>,
    incoming_closures: &ClosureBranchState,
) -> ReceiverBranch {
    usage.receiver_classes = incoming.clone();
    usage.clear_receiver_termination();
    usage.restore_closure_state(incoming_closures);
    scan_expr(expr, usage);
    let (terminated, exited) = usage.take_receiver_termination();
    ReceiverBranch {
        state: std::mem::take(&mut usage.receiver_classes),
        terminated,
        exited,
        closures: usage.capture_closure_state(),
    }
}

/// Intersects two receiver binding maps, keeping only shared bindings.
fn intersect_receiver_states(
    left: &HashMap<String, String>,
    right: &HashMap<String, String>,
) -> HashMap<String, String> {
    left.iter()
        .filter(|(name, class)| right.get(*name) == Some(*class))
        .map(|(name, class)| (name.clone(), class.clone()))
        .collect()
}

/// Intersects every state in `states`; returns `None` when there are no continuing states.
fn merge_state_maps(states: Vec<HashMap<String, String>>) -> Option<HashMap<String, String>> {
    let mut iter = states.into_iter();
    let mut merged = iter.next()?;
    for state in iter {
        merged = intersect_receiver_states(&merged, &state);
    }
    Some(merged)
}

/// Merges branch outcomes, excluding paths that returned/threw/left through a jump. If no
/// path falls through, marks the current path terminated so later statements are dead.
fn merge_receiver_outcomes(
    usage: &mut Usage,
    incoming: HashMap<String, String>,
    branches: Vec<ReceiverBranch>,
) {
    let mut states = Vec::new();
    let mut closures = Vec::new();
    let mut any_terminated = false;
    let mut all_terminated_exited = true;
    for branch in branches {
        if !branch.terminated {
            states.push(branch.state);
            closures.push(branch.closures);
        } else {
            any_terminated = true;
            all_terminated_exited &= branch.exited;
        }
    }
    match merge_state_maps(states) {
        Some(state) => {
            usage.receiver_classes = state;
            usage.clear_receiver_termination();
            if !closures.is_empty() {
                usage.restore_closure_state(&intersect_closure_states(closures));
            }
        }
        None => {
            usage.receiver_classes = incoming;
            usage.terminate_receiver(any_terminated && all_terminated_exited);
        }
    }
}

/// Marks a construct whose every path left the current block, preserving whether every path
/// exited the process (`exit`/`die`), which decides whether an enclosing `finally` runs.
fn merge_terminated_outcomes(
    usage: &mut Usage,
    incoming: HashMap<String, String>,
    exited: bool,
) {
    usage.receiver_classes = incoming;
    usage.terminate_receiver(exited);
}

/// Scans one expression for symbol references only, preserving the live receiver/termination state.
fn scan_expr_dead(expr: &Expr, usage: &mut Usage) {
    let saved_classes = std::mem::take(&mut usage.receiver_classes);
    let saved_termination = usage.take_receiver_termination();
    let saved_dead = std::mem::replace(&mut usage.receiver_dead, true);
    let saved_closures = usage.capture_closure_state();
    scan_expr(expr, usage);
    usage.restore_closure_state(&saved_closures);
    usage.receiver_dead = saved_dead;
    usage.receiver_classes = saved_classes;
    usage.receiver_terminated = saved_termination.0;
    usage.receiver_exited = saved_termination.1;
}

/// Scans one statement for symbol references only, preserving the live receiver state.
fn scan_stmt_dead(stmt: &Stmt, usage: &mut Usage) {
    let saved_classes = std::mem::take(&mut usage.receiver_classes);
    let saved_termination = usage.take_receiver_termination();
    let saved_dead = std::mem::replace(&mut usage.receiver_dead, true);
    let saved_closures = usage.capture_closure_state();
    scan_stmt(stmt, usage);
    usage.restore_closure_state(&saved_closures);
    usage.receiver_dead = saved_dead;
    usage.receiver_classes = saved_classes;
    usage.receiver_terminated = saved_termination.0;
    usage.receiver_exited = saved_termination.1;
}

/// Scans a statement list for symbol references only, preserving live receiver state.
fn scan_program_dead(program: &[Stmt], usage: &mut Usage) {
    let saved_classes = std::mem::take(&mut usage.receiver_classes);
    let saved_termination = usage.take_receiver_termination();
    let saved_dead = std::mem::replace(&mut usage.receiver_dead, true);
    let saved_closures = usage.capture_closure_state();
    scan_program(program, usage);
    usage.restore_closure_state(&saved_closures);
    usage.receiver_dead = saved_dead;
    usage.receiver_classes = saved_classes;
    usage.receiver_terminated = saved_termination.0;
    usage.receiver_exited = saved_termination.1;
}

/// Returns whether a direct builtin call is known never to throw in the analyzed subset.
fn function_is_non_throwing(name: &str) -> bool {
    matches!(
        name,
        "isset"
            | "empty"
            | "unset"
            | "function_exists"
            | "is_callable"
            | "method_exists"
            | "property_exists"
            | "class_exists"
            | "interface_exists"
            | "enum_exists"
            | "trait_exists"
    )
}

/// Scans a statement list into an existing summary.
///
/// A `use` inside the list applies to the statements after it and ends with the list, as in the
/// name resolver, so the import scope is restored on the way out.
fn scan_program(program: &[Stmt], usage: &mut Usage) {
    let imports = usage.callable_imports.clone();
    for stmt in program {
        if usage.receiver_terminated && !usage.receiver_dead {
            // Unreachable statements still contribute symbol references, but must not mutate
            // the terminated path's receiver bindings or jump/throw collectors.
            let saved_classes = std::mem::take(&mut usage.receiver_classes);
            let saved_termination = usage.take_receiver_termination();
            usage.receiver_dead = true;
            scan_stmt(stmt, usage);
            usage.receiver_dead = false;
            usage.receiver_classes = saved_classes;
            usage.receiver_terminated = saved_termination.0;
            usage.receiver_exited = saved_termination.1;
        } else {
            scan_stmt(stmt, usage);
        }
    }
    usage.callable_imports = imports;
}

/// Scans every expression-bearing position of one statement.
fn scan_stmt(stmt: &Stmt, usage: &mut Usage) {
    match &stmt.kind {
        StmtKind::Assign { name, value } | StmtKind::TypedAssign { name, value, .. }
        | StmtKind::StaticVar { name, init: value } => {
            usage.callable_names.assignment(name, value);
        }
        StmtKind::RefAssign { target, source } => {
            usage.callable_names.write(target);
            usage.callable_names.write_target(source);
        }
        StmtKind::ArrayAssign { array, .. } | StmtKind::ArrayPush { array, .. } => usage.callable_names.write(array),
        StmtKind::NestedArrayAssign { target, .. } => usage.callable_names.write_target(target),
        StmtKind::Global { vars } => {
            for name in vars {
                usage.callable_names.write(name);
                usage.array_literal_vars.remove(name);
                usage.possible_receivers.remove(name);
                if usage.callable_depth > 0 && usage.declared_globals.insert(name.clone()) {
                    usage.receiver_classes.remove(name);
                    usage.closure_global_effects.remove(name);
                    usage.closure_variables.remove(name);
                }
            }
            if usage.environment_mode { usage.callable_global_writes.extend(vars.iter().cloned()); }
        }
        StmtKind::ListUnpack { vars, .. } => {
            for name in vars {
                usage.callable_names.write(name);
            }
        }
        StmtKind::Foreach { array, key_var, value_var, value_by_ref, .. } => {
            if let Some(name) = key_var {
                usage.callable_names.write(name);
                usage.closure_global_effects.remove(name);
                usage.closure_variables.remove(name);
            }
            usage.callable_names.write(value_var);
            usage.closure_global_effects.remove(value_var);
            usage.closure_variables.remove(value_var);
            if *value_by_ref { usage.callable_names.write_target(array); }
        }
        StmtKind::Try { catches, .. } => {
            for name in catches.iter().filter_map(|catch| catch.variable.as_ref()) {
                usage.callable_names.write(name);
                usage.closure_global_effects.remove(name);
                usage.closure_variables.remove(name);
            }
        }
        _ => {}
    }
    match &stmt.kind {
        StmtKind::Assign { name, .. }
        | StmtKind::TypedAssign { name, .. }
        | StmtKind::StaticVar { name, .. }
        | StmtKind::RefAssign { target: name, .. }
        | StmtKind::ArrayAssign { array: name, .. }
        | StmtKind::ArrayPush { array: name, .. } => {
            usage.storage_variables.insert(name.clone());
        }
        StmtKind::Global { vars } | StmtKind::ListUnpack { vars, .. } => {
            usage.storage_variables.extend(vars.iter().cloned());
        }
        StmtKind::Foreach { key_var, value_var, .. } => {
            usage.storage_variables.extend(key_var.iter().cloned());
            usage.storage_variables.insert(value_var.clone());
        }
        StmtKind::Try { catches, .. } => {
            usage.storage_variables.extend(catches.iter().filter_map(|c| c.variable.clone()));
        }
        _ => {}
    }
    if let StmtKind::Return(Some(expr)) = &stmt.kind {
        if usage.returns_callable {
            super::callable_slots::record_literal(expr, &mut usage.callable_slot_literals);
        }
    }
    match &stmt.kind {
        StmtKind::Assign { name, value } | StmtKind::TypedAssign { name, value, .. } => {
            // Evaluate the right side with the old bindings: `$i = new C($i->m())`
            // calls `$i->m()` on the previous value of `$i`, not on `C`.
            scan_expr(value, usage);
            usage.set_receiver_from_assignment(name, value);
            set_closure_effect_from_value(usage, name, value);
            record_array_literal_assignment(usage, name, value);
        }
        StmtKind::StaticVar { name, init } => {
            // On the first invocation the initializer runs before subsequent statements and a
            // known fresh object persists in static storage until overwritten; an unknown
            // initializer still clears any prior binding.
            scan_expr(init, usage);
            if !usage.receiver_dead && !usage.receiver_terminated {
                if let Some(class) = single_receiver_class(usage, init) {
                    usage.receiver_classes.insert(name.clone(), class);
                } else {
                    usage.receiver_classes.remove(name);
                }
                usage.array_literal_vars.remove(name);
                usage.possible_receivers.remove(name);
            }
            usage.closure_global_effects.remove(name);
            usage.closure_variables.remove(name);
        }
        StmtKind::ListUnpack { vars, value } => {
            // The right side may read a variable the pattern is about to overwrite.
            scan_expr(value, usage);
            if !usage.receiver_dead && !usage.receiver_terminated {
                let literal_elements = match &value.kind {
                    ExprKind::ArrayLiteral(items) => Some(items.as_slice()),
                    _ => None,
                };
                for (index, name) in vars.iter().enumerate() {
                    match literal_elements.and_then(|items| items.get(index)) {
                        Some(element) => {
                            if let Some(class) = single_receiver_class(usage, element) {
                                usage.receiver_classes.insert(name.clone(), class);
                            } else {
                                usage.receiver_classes.remove(name);
                            }
                        }
                        None => {
                            usage.receiver_classes.remove(name);
                        }
                    }
                    usage.closure_global_effects.remove(name);
                    usage.array_literal_vars.remove(name);
                    usage.possible_receivers.remove(name);
                }
            }
        }
        StmtKind::Throw(expr) => {
            let exception = throw_exception_type(expr);
            scan_expr(expr, usage);
            if !usage.receiver_dead {
                note_thrown_state(usage, exception);
                usage.terminate_receiver(false);
            }
        }
        StmtKind::Break(level) => record_jump(usage, *level, false),
        StmtKind::Continue(level) => record_jump(usage, *level, true),
        StmtKind::Return(Some(expr)) => {
            scan_expr(expr, usage);
            if !usage.receiver_dead {
                if usage.scanning_eval_fragment
                    && usage.eval_depths.last() == Some(&usage.callable_depth)
                {
                    usage.eval_return_states.push(usage.receiver_classes.clone());
                } else {
                    note_abrupt_state(usage);
                }
                usage.terminate_receiver(false);
            }
        }
        StmtKind::Return(None) => {
            if !usage.receiver_dead {
                if usage.scanning_eval_fragment
                    && usage.eval_depths.last() == Some(&usage.callable_depth)
                {
                    usage.eval_return_states.push(usage.receiver_classes.clone());
                } else {
                    note_abrupt_state(usage);
                }
                usage.terminate_receiver(false);
            }
        }
        StmtKind::Echo(expr) => {
            record_implicit_to_string(usage, expr);
            scan_expr(expr, usage);
        }
        StmtKind::ExprStmt(expr)
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. } => scan_expr(expr, usage),
        StmtKind::Include { path: expr, .. } => {
            // The resolver has already inlined every include it could read, so one still here
            // resolves at runtime. Inside a literal eval fragment that is the normal case, and the
            // included file's contents are exactly what this walk cannot see: it executes in the
            // current scope, so every local receiver/closure fact is invalidated.
            if usage.scanning_eval_fragment {
                usage.introspects = true;
                clear_local_receiver_state(usage);
            }
            scan_expr(expr, usage)
        }
        StmtKind::RefAssign { target, source } => {
            scan_expr(source, usage);
            if !usage.receiver_dead && !usage.receiver_terminated {
                usage.receiver_classes.remove(target);
                usage.array_literal_vars.remove(target);
                usage.possible_receivers.remove(target);
                usage.closure_global_effects.remove(target);
                usage.closure_variables.remove(target);
                usage.invalidate_receiver_lvalue(source);
                usage.invalidate_globals_write(source);
            }
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            scan_expr(object, usage);
            scan_expr(value, usage);
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => {
            scan_expr(object, usage);
            scan_expr(index, usage);
            scan_expr(value, usage);
        }
        StmtKind::ArrayAssign { array, index, value } => {
            scan_expr(index, usage);
            scan_expr(value, usage);
            if !usage.receiver_dead && !usage.receiver_terminated && array != "GLOBALS" {
                usage
                    .array_literal_vars
                    .insert(array.clone(), ArrayLiteralFact::NonEmpty);
            }
            if array == "GLOBALS" && !usage.receiver_dead && !usage.receiver_terminated {
                match &index.kind {
                    ExprKind::StringLiteral(name) => {
                        set_global_receiver_from_assignment(usage, name, value);
                        if usage.callable_depth == 0 || usage.declared_globals.contains(name) {
                            set_closure_effect_from_value(usage, name, value);
                        }
                    }
                    ExprKind::IntLiteral(_) => {}
                    _ => clear_global_receiver_state(usage),
                }
            }
        }
        StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            scan_expr(index, usage);
            scan_expr(value, usage);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            scan_expr(target, usage);
            scan_expr(value, usage);
            if !usage.receiver_terminated {
                usage.invalidate_globals_write(target);
            }
            if !usage.receiver_dead && !usage.receiver_terminated {
                if let Some(root) = array_lvalue_root_variable(target) {
                    usage
                        .array_literal_vars
                        .insert(root.to_string(), ArrayLiteralFact::NonEmpty);
                }
            }
        }
        StmtKind::ArrayPush { array, value } => {
            scan_expr(value, usage);
            if !usage.receiver_dead && !usage.receiver_terminated {
                if array == "GLOBALS" {
                    clear_global_receiver_state(usage);
                } else {
                    usage.receiver_classes.remove(array);
                    usage
                        .array_literal_vars
                        .insert(array.clone(), ArrayLiteralFact::NonEmpty);
                    usage.closure_global_effects.remove(array);
                    usage.closure_variables.remove(array);
                }
            }
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            scan_expr(condition, usage);
            let condition_terminated = usage.receiver_terminated;
            let after_condition = usage.receiver_classes.clone();
            if condition_terminated {
                let saved_classes = std::mem::take(&mut usage.receiver_classes);
                let saved_termination = usage.take_receiver_termination();
                usage.receiver_dead = true;
                scan_program(then_body, usage);
                for (condition, body) in elseif_clauses {
                    scan_expr(condition, usage);
                    scan_program(body, usage);
                }
                if let Some(body) = else_body {
                    scan_program(body, usage);
                }
                usage.receiver_dead = false;
                usage.receiver_classes = saved_classes;
                usage.receiver_terminated = saved_termination.0;
                usage.receiver_exited = saved_termination.1;
                return;
            }
            let after_condition_closures = usage.capture_closure_state();
            let mut branches = Vec::new();
            branches.push(scan_receiver_branch(
                then_body,
                usage,
                &after_condition,
                &after_condition_closures,
            ));
            let mut condition_state = after_condition.clone();
            let mut condition_closures = after_condition_closures.clone();
            let mut condition_terminated = false;
            for (condition, body) in elseif_clauses {
                usage.receiver_classes = condition_state.clone();
                usage.restore_closure_state(&condition_closures);
                usage.clear_receiver_termination();
                scan_expr(condition, usage);
                let next_condition_state = usage.receiver_classes.clone();
                let next_condition_closures = usage.capture_closure_state();
                if usage.receiver_terminated {
                    condition_state = next_condition_state;
                    condition_closures = next_condition_closures;
                    condition_terminated = true;
                    break;
                }
                branches.push(scan_receiver_branch(
                    body,
                    usage,
                    &next_condition_state,
                    &next_condition_closures,
                ));
                condition_state = next_condition_state;
                condition_closures = next_condition_closures;
            }
            if !condition_terminated {
                if let Some(body) = else_body {
                    branches.push(scan_receiver_branch(
                        body,
                        usage,
                        &condition_state,
                        &condition_closures,
                    ));
                } else {
                    branches.push(ReceiverBranch {
                        state: condition_state.clone(),
                        terminated: false,
                        exited: false,
                        closures: condition_closures.clone(),
                    });
                }
            }
            merge_receiver_outcomes(usage, after_condition, branches);
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            let incoming = usage.receiver_classes.clone();
            let incoming_closures = usage.capture_closure_state();
            let mut branches = vec![scan_receiver_branch(
                then_body,
                usage,
                &incoming,
                &incoming_closures,
            )];
            if let Some(body) = else_body {
                branches.push(scan_receiver_branch(
                    body,
                    usage,
                    &incoming,
                    &incoming_closures,
                ));
            } else {
                branches.push(ReceiverBranch {
                    state: incoming.clone(),
                    terminated: false,
                    exited: false,
                    closures: incoming_closures.clone(),
                });
            }
            merge_receiver_outcomes(usage, incoming, branches);
        }
        StmtKind::While { condition, body } => {
            scan_expr(condition, usage);
            if usage.receiver_terminated && !usage.receiver_dead {
                scan_program_dead(body, usage);
                usage.receiver_terminated = true;
                return;
            }
            let always = eval_static_truthy(condition) == Some(true);
            let after_condition = usage.receiver_classes.clone();
            let loop_closures = usage.capture_closure_state();
            usage.jump_scopes.push(JumpScope::new(JumpKind::Loop));
            let mut entry = after_condition.clone();
            let mut exit_states = if always { Vec::new() } else { vec![after_condition.clone()] };
            let mut converged = false;
            let mut observed_terminated = false;
            let mut observed_all_exited = true;
            for _ in 0..256 {
                let outcome = scan_receiver_branch(body, usage, &entry, &loop_closures);
                let mut body_end = Vec::new();
                if outcome.terminated {
                    observed_terminated = true;
                    observed_all_exited &= outcome.exited;
                } else {
                    observed_all_exited = false;
                    body_end.push(outcome.state);
                }
                body_end.extend(std::mem::take(
                    &mut usage.jump_scopes.last_mut().expect("loop scope").continues,
                ));
                let Some(next_entry) = merge_state_maps(body_end) else {
                    converged = true;
                    break;
                };
                usage.receiver_classes = next_entry;
                usage.clear_receiver_termination();
                scan_expr(condition, usage);
                if usage.receiver_terminated {
                    observed_terminated = true;
                    observed_all_exited &= usage.receiver_exited;
                    converged = true;
                    break;
                }
                let next = std::mem::take(&mut usage.receiver_classes);
                if !always {
                    exit_states.push(next.clone());
                }
                if next == entry {
                    converged = true;
                    break;
                }
                entry = next;
            }
            if !converged {
                observed_all_exited = false;
                entry.clear();
                for state in &mut exit_states {
                    state.clear();
                }
            }
            let mut breaks = usage.jump_scopes.pop().expect("loop scope").breaks;
            if always {
                exit_states = breaks;
            } else {
                exit_states.append(&mut breaks);
            }
            if exit_states.is_empty() {
                merge_terminated_outcomes(
                    usage,
                    after_condition,
                    observed_terminated && observed_all_exited,
                );
            } else {
                let outcomes = exit_states
                    .into_iter()
                    .map(|state| ReceiverBranch {
                        state,
                        terminated: false,
                        exited: false,
                        closures: loop_closures.clone(),
                    })
                    .collect();
                merge_receiver_outcomes(usage, after_condition, outcomes);
            }
            usage.array_literal_vars.clear();
        }
        StmtKind::DoWhile { condition, body } => {
            let incoming = usage.receiver_classes.clone();
            let loop_closures = usage.capture_closure_state();
            let always = eval_static_truthy(condition) == Some(true);
            usage.jump_scopes.push(JumpScope::new(JumpKind::Loop));
            let mut entry = incoming.clone();
            let mut exit_states = Vec::new();
            let mut converged = false;
            let mut observed_terminated = false;
            let mut observed_all_exited = true;
            for _ in 0..256 {
                let outcome = scan_receiver_branch(body, usage, &entry, &loop_closures);
                let mut body_end = Vec::new();
                if outcome.terminated {
                    observed_terminated = true;
                    observed_all_exited &= outcome.exited;
                } else {
                    observed_all_exited = false;
                    body_end.push(outcome.state);
                }
                body_end.extend(std::mem::take(
                    &mut usage.jump_scopes.last_mut().expect("loop scope").continues,
                ));
                let Some(body_state) = merge_state_maps(body_end) else {
                    converged = true;
                    break;
                };
                usage.receiver_classes = body_state;
                usage.clear_receiver_termination();
                scan_expr(condition, usage);
                if usage.receiver_terminated {
                    observed_terminated = true;
                    observed_all_exited &= usage.receiver_exited;
                    converged = true;
                    break;
                }
                let next = std::mem::take(&mut usage.receiver_classes);
                if !always {
                    exit_states.push(next.clone());
                }
                if next == entry {
                    converged = true;
                    break;
                }
                entry = next;
            }
            if !converged {
                observed_all_exited = false;
                entry.clear();
                for state in &mut exit_states {
                    state.clear();
                }
            }
            let mut breaks = usage.jump_scopes.pop().expect("loop scope").breaks;
            if always {
                exit_states = breaks;
            } else {
                exit_states.append(&mut breaks);
            }
            if exit_states.is_empty() {
                merge_terminated_outcomes(
                    usage,
                    incoming,
                    observed_terminated && observed_all_exited,
                );
            } else {
                let outcomes = exit_states
                    .into_iter()
                    .map(|state| ReceiverBranch {
                        state,
                        terminated: false,
                        exited: false,
                        closures: loop_closures.clone(),
                    })
                    .collect();
                merge_receiver_outcomes(usage, incoming, outcomes);
            }
            usage.array_literal_vars.clear();
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            if let Some(init) = init {
                scan_stmt(init, usage);
                if usage.receiver_terminated && !usage.receiver_dead {
                    if let Some(condition) = condition {
                        scan_expr_dead(condition, usage);
                    }
                    if let Some(update) = update {
                        scan_stmt_dead(update, usage);
                    }
                    scan_program_dead(body, usage);
                    usage.receiver_terminated = true;
                    return;
                }
            }
            if let Some(condition) = condition {
                usage.clear_receiver_termination();
                scan_expr(condition, usage);
                if usage.receiver_terminated && !usage.receiver_dead {
                    if let Some(update) = update {
                        scan_stmt_dead(update, usage);
                    }
                    scan_program_dead(body, usage);
                    usage.receiver_terminated = true;
                    return;
                }
            }
            let always = condition
                .as_ref()
                .is_none_or(|condition| eval_static_truthy(condition) == Some(true));
            let after_condition = usage.receiver_classes.clone();
            let loop_closures = usage.capture_closure_state();
            usage.jump_scopes.push(JumpScope::new(JumpKind::Loop));
            let mut entry = after_condition.clone();
            let mut exit_states = if always { Vec::new() } else { vec![after_condition.clone()] };
            let mut converged = false;
            let mut observed_terminated = false;
            let mut observed_all_exited = true;
            for _ in 0..256 {
                let outcome = scan_receiver_branch(body, usage, &entry, &loop_closures);
                let mut body_end = Vec::new();
                if outcome.terminated {
                    observed_terminated = true;
                    observed_all_exited &= outcome.exited;
                } else {
                    observed_all_exited = false;
                    body_end.push(outcome.state);
                }
                body_end.extend(std::mem::take(
                    &mut usage.jump_scopes.last_mut().expect("loop scope").continues,
                ));
                let Some(body_state) = merge_state_maps(body_end) else {
                    converged = true;
                    break;
                };
                usage.receiver_classes = body_state;
                usage.clear_receiver_termination();
                if let Some(update) = update {
                    scan_stmt(update, usage);
                }
                if usage.receiver_terminated {
                    observed_terminated = true;
                    observed_all_exited &= usage.receiver_exited;
                    converged = true;
                    break;
                }
                if let Some(condition) = condition {
                    scan_expr(condition, usage);
                    if usage.receiver_terminated {
                        observed_terminated = true;
                        observed_all_exited &= usage.receiver_exited;
                        converged = true;
                        break;
                    }
                }
                let next = std::mem::take(&mut usage.receiver_classes);
                if !always {
                    exit_states.push(next.clone());
                }
                if next == entry {
                    converged = true;
                    break;
                }
                entry = next;
            }
            if !converged {
                observed_all_exited = false;
                entry.clear();
                for state in &mut exit_states {
                    state.clear();
                }
            }
            let mut breaks = usage.jump_scopes.pop().expect("loop scope").breaks;
            if always {
                exit_states = breaks;
            } else {
                exit_states.append(&mut breaks);
            }
            if exit_states.is_empty() {
                merge_terminated_outcomes(
                    usage,
                    after_condition,
                    observed_terminated && observed_all_exited,
                );
            } else {
                let outcomes = exit_states
                    .into_iter()
                    .map(|state| ReceiverBranch {
                        state,
                        terminated: false,
                        exited: false,
                        closures: loop_closures.clone(),
                    })
                    .collect();
                merge_receiver_outcomes(usage, after_condition, outcomes);
            }
            usage.array_literal_vars.clear();
        }
        StmtKind::Foreach { array, key_var, value_var, body, .. } => {
            // The iterable is evaluated before the loop variables are bound.
            scan_expr(array, usage);
            if usage.receiver_terminated && !usage.receiver_dead {
                scan_program_dead(body, usage);
                usage.receiver_terminated = true;
                return;
            }
            let array_fact = expr_array_literal_fact(usage, array);
            let empty_iterable = array_literal_is_empty(array)
                || array_fact == Some(ArrayLiteralFact::Empty);
            let literal_values: Option<Vec<Expr>> = literal_array_values(array);
            let literal_guaranteed_non_empty = array_fact == Some(ArrayLiteralFact::NonEmpty)
                || literal_values.as_ref().is_some_and(|items| {
                    items
                        .iter()
                        .any(|item| !matches!(item.kind, ExprKind::Spread(_)))
                });
            let last_value_class = literal_values
                .as_ref()
                .and_then(|items| items.last())
                .and_then(|value| single_receiver_class(usage, value));
            // Every literal element may reach the body, not only the final one: collect each
            // distinct possible class (plus an unknown slot when an element has no class) so
            // stub attribution inside the body sees non-last element receivers too.
            let mut literal_value_candidates: Vec<Option<String>> = Vec::new();
            if let Some(items) = literal_values.as_ref() {
                for value in items {
                    let classes = receiver_classes_for_expr(usage, value);
                    if classes.is_empty() {
                        if !literal_value_candidates.contains(&None) {
                            literal_value_candidates.push(None);
                        }
                    } else {
                        for class in classes {
                            let candidate = Some(class);
                            if !literal_value_candidates.contains(&candidate) {
                                literal_value_candidates.push(candidate);
                            }
                        }
                    }
                }
            }
            // Zero iterations preserve every pre-loop binding, including key/value variables.
            let incoming = usage.receiver_classes.clone();
            let mut loop_incoming = incoming.clone();
            if !usage.receiver_dead && !usage.receiver_terminated {
                if let Some(name) = key_var {
                    loop_incoming.remove(name);
                }
                if let Some(class) = last_value_class.clone() {
                    loop_incoming.insert(value_var.clone(), class);
                } else {
                    loop_incoming.remove(value_var);
                }
            }
            if empty_iterable {
                let saved_classes = std::mem::take(&mut usage.receiver_classes);
                let saved_termination = usage.take_receiver_termination();
                let saved_closures = usage.capture_closure_state();
                usage.receiver_dead = true;
                scan_program(body, usage);
                usage.receiver_dead = false;
                usage.receiver_classes = saved_classes;
                usage.receiver_terminated = saved_termination.0;
                usage.receiver_exited = saved_termination.1;
                usage.restore_closure_state(&saved_closures);
                merge_receiver_outcomes(
                    usage,
                    incoming.clone(),
                    vec![ReceiverBranch {
                        state: incoming,
                        terminated: false,
                        exited: false,
                        closures: saved_closures,
                    }],
                );
                return;
            }
            if let Some(name) = key_var {
                usage.closure_global_effects.remove(name);
                usage.array_literal_vars.remove(name);
                usage.possible_receivers.remove(name);
            }
            usage.closure_global_effects.remove(value_var);
            usage.array_literal_vars.remove(value_var);
            usage.possible_receivers.remove(value_var);
            let loop_closures = usage.capture_closure_state();
            usage.jump_scopes.push(JumpScope::new(JumpKind::Loop));
            let mut entry = loop_incoming;
            let mut exit_states = if literal_guaranteed_non_empty {
                Vec::new()
            } else {
                vec![incoming.clone()]
            };
            let mut converged = false;
            let mut observed_terminated = false;
            let mut observed_all_exited = true;
            for _ in 0..256 {
                let outcome = scan_receiver_branch(body, usage, &entry, &loop_closures);
                let mut body_end = Vec::new();
                if outcome.terminated {
                    observed_terminated = true;
                    observed_all_exited &= outcome.exited;
                } else {
                    observed_all_exited = false;
                    body_end.push(outcome.state);
                }
                body_end.extend(std::mem::take(
                    &mut usage.jump_scopes.last_mut().expect("loop scope").continues,
                ));
                let Some(body_state) = merge_state_maps(body_end) else {
                    converged = true;
                    break;
                };
                // The body-final state is the loop's exit state; rebinding key/value belongs
                // only to the next iteration's entry, not to the exiting path.
                exit_states.push(body_state.clone());
                let mut next = body_state;
                if let Some(name) = key_var {
                    next.remove(name);
                }
                if let Some(class) = last_value_class.clone() {
                    next.insert(value_var.clone(), class);
                } else {
                    next.remove(value_var);
                }
                if next == entry {
                    converged = true;
                    break;
                }
                entry = next;
            }
            if !converged {
                observed_all_exited = false;
                entry.clear();
                for state in &mut exit_states {
                    state.clear();
                }
            }
            if literal_values.is_some() {
                let base_candidate = last_value_class.clone();
                for candidate in literal_value_candidates {
                    if candidate == base_candidate {
                        continue;
                    }
                    let mut candidate_entry = incoming.clone();
                    if let Some(name) = key_var {
                        candidate_entry.remove(name);
                    }
                    match &candidate {
                        Some(class) => {
                            candidate_entry.insert(value_var.clone(), class.clone());
                        }
                        None => {
                            candidate_entry.remove(value_var);
                        }
                    }
                    let _ = scan_receiver_branch(body, usage, &candidate_entry, &loop_closures);
                }
            }
            let breaks = usage.jump_scopes.pop().expect("loop scope").breaks;
            exit_states.extend(breaks);
            let exit_count = exit_states.len();
            let mut possible_after_loop: HashMap<String, (HashSet<String>, usize)> = HashMap::new();
            for state in &exit_states {
                for (variable, class) in state {
                    let entry = possible_after_loop.entry(variable.clone()).or_default();
                    entry.0.insert(class.clone());
                    entry.1 += 1;
                }
            }
            if exit_states.is_empty() {
                merge_terminated_outcomes(
                    usage,
                    incoming.clone(),
                    observed_terminated && observed_all_exited,
                );
            } else {
                let outcomes = exit_states
                    .into_iter()
                    .map(|state| ReceiverBranch {
                        state,
                        terminated: false,
                        exited: false,
                        closures: loop_closures.clone(),
                    })
                    .collect();
                merge_receiver_outcomes(usage, incoming, outcomes);
            }
            usage.possible_receivers.clear();
            for (variable, (classes, states_with_variable)) in possible_after_loop {
                if classes.len() > 1
                    && states_with_variable == exit_count
                    && !usage.receiver_classes.contains_key(&variable)
                {
                    usage.possible_receivers.insert(variable, classes);
                }
            }
            // Loop bodies may have reassigned arrays; clear the pre-loop emptiness snapshot.
            usage.array_literal_vars.clear();
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            enum SwitchEntry {
                Case(usize),
                Default,
            }
            scan_expr(subject, usage);
            if usage.receiver_terminated && !usage.receiver_dead {
                for (patterns, body) in cases {
                    for pattern in patterns {
                        scan_expr_dead(pattern, usage);
                    }
                    scan_program_dead(body, usage);
                }
                if let Some(body) = default {
                    scan_program_dead(body, usage);
                }
                usage.receiver_terminated = true;
                return;
            }
            let after_subject = usage.receiver_classes.clone();
            let after_subject_closures = usage.capture_closure_state();
            let mut pattern_state = after_subject.clone();
            let mut unmatched_terminated = false;
            let mut terminated_outcomes: Vec<bool> = Vec::new();
            let mut match_states: Vec<Option<HashMap<String, String>>> =
                Vec::with_capacity(cases.len());
            for (patterns, _) in cases {
                if unmatched_terminated {
                    match_states.push(None);
                    continue;
                }
                usage.receiver_classes = pattern_state.clone();
                usage.restore_closure_state(&after_subject_closures);
                usage.clear_receiver_termination();
                let mut prefix_states = Vec::new();
                let mut pattern_terminated = false;
                for pattern in patterns {
                    scan_expr(pattern, usage);
                    if usage.receiver_terminated {
                        pattern_terminated = true;
                        break;
                    }
                    prefix_states.push(usage.receiver_classes.clone());
                }
                pattern_state = usage.receiver_classes.clone();
                if pattern_terminated {
                    terminated_outcomes.push(usage.receiver_exited);
                    // Earlier stacked labels still select this case before the terminating
                    // label is evaluated; all-mismatch paths terminate at the later label.
                    match_states.push(merge_state_maps(prefix_states));
                    unmatched_terminated = true;
                } else {
                    let match_state = merge_state_maps(prefix_states)
                        .unwrap_or_else(|| pattern_state.clone());
                    match_states.push(Some(match_state));
                }
            }
            // Process bodies in source order so a middle `default:` falls through into the
            // following case body, while a case after `default` can still be selected by
            // its label without running the default body.
            let default_pos = default
                .as_ref()
                .and_then(|body| body.first())
                .map(|stmt| (stmt.span.line, stmt.span.col));
            let mut ordered: Vec<SwitchEntry> = Vec::new();
            let mut inserted_default = false;
            for (index, (patterns, _)) in cases.iter().enumerate() {
                if !inserted_default && default.is_some() {
                    let case_pos = patterns
                        .first()
                        .map(|pattern| (pattern.span.line, pattern.span.col));
                    if let (Some(default_pos), Some(case_pos)) = (default_pos, case_pos) {
                        // Same-line spans can compare equal; keep the default before that case.
                        if default_pos <= case_pos {
                            ordered.push(SwitchEntry::Default);
                            inserted_default = true;
                        }
                    }
                }
                ordered.push(SwitchEntry::Case(index));
            }
            if default.is_some() && !inserted_default {
                ordered.push(SwitchEntry::Default);
            }
            let mut fallthrough: Vec<HashMap<String, String>> = Vec::new();
            let mut exit_states: Vec<HashMap<String, String>> = Vec::new();
            usage.jump_scopes.push(JumpScope::new(JumpKind::Switch));
            for entry in ordered {
                let (body, mut entries) = match entry {
                    SwitchEntry::Case(index) => {
                        let mut entries = Vec::new();
                        if let Some(state) = match_states[index].clone() {
                            entries.push(state);
                        }
                        (&cases[index].1[..], entries)
                    }
                    SwitchEntry::Default => {
                        let mut entries = Vec::new();
                        if !unmatched_terminated && !entries.contains(&pattern_state) {
                            entries.push(pattern_state.clone());
                        }
                        (default.as_deref().unwrap_or(&[]), entries)
                    }
                };
                for state in std::mem::take(&mut fallthrough) {
                    if !entries.contains(&state) {
                        entries.push(state);
                    }
                }
                let mut next_fallthrough = Vec::new();
                for state in entries {
                    let outcome = scan_receiver_branch(
                        body,
                        usage,
                        &state,
                        &after_subject_closures,
                    );
                    if outcome.terminated {
                        terminated_outcomes.push(outcome.exited);
                    } else if !next_fallthrough.contains(&outcome.state) {
                        next_fallthrough.push(outcome.state);
                    }
                }
                fallthrough = next_fallthrough;
            }
            if default.is_none() && !unmatched_terminated {
                if !exit_states.contains(&pattern_state) {
                    exit_states.push(pattern_state.clone());
                }
            }
            for state in fallthrough {
                if !exit_states.contains(&state) {
                    exit_states.push(state);
                }
            }
            let breaks = usage.jump_scopes.pop().expect("switch scope").breaks;
            for state in breaks {
                if !exit_states.contains(&state) {
                    exit_states.push(state);
                }
            }
            if exit_states.is_empty() {
                let exited = !terminated_outcomes.is_empty()
                    && terminated_outcomes.iter().all(|exited| *exited);
                merge_terminated_outcomes(usage, after_subject, exited);
            } else {
                let outcomes = exit_states
                    .into_iter()
                    .map(|state| ReceiverBranch {
                        state,
                        terminated: false,
                        exited: false,
                        closures: after_subject_closures.clone(),
                    })
                    .collect();
                merge_receiver_outcomes(usage, after_subject, outcomes);
            }
        }
        StmtKind::NamespaceBlock { name, body } => {
            // Names inside a namespaced fragment resolve through aliases this walk does not
            // perform, so such a fragment is introspection.
            if usage.scanning_eval_fragment {
                usage.introspects = true;
            }
            // A namespace block starts with no imports.
            let imports = std::mem::take(&mut usage.callable_imports);
            let outer_namespace = std::mem::replace(
                &mut usage.current_namespace,
                name.as_ref()
                    .map(|name| name.as_canonical())
                    .unwrap_or_default(),
            );
            scan_program(body, usage);
            usage.current_namespace = outer_namespace;
            usage.callable_imports = imports;
        }
        StmtKind::Synthetic(body)
        | StmtKind::IncludeOnceGuard { body, .. } => scan_program(body, usage),
        StmtKind::FunctionDecl {
            name,
            params,
            variadic,
            return_type,
            body,
            ..
        } => {
            // A function the fragment declares keeps a builtin or native declaration of the
            // same name registered, so the interpreter can refuse the duplicate as PHP does.
            if usage.scanning_eval_fragment {
                record_name(usage, name);
            }
            if usage.environment_mode {
                usage.callable_parameter_inputs.declaration(name, params, stmt.attributes.is_empty());
            }
            scan_callable(
                stmt.attributes.is_empty().then_some(name.as_str()),
                params, variadic.as_deref(), return_type.as_ref(), body, usage,
            );
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            let incoming = usage.receiver_classes.clone();
            let incoming_closures = usage.capture_closure_state();
            usage.throw_scopes.push(Vec::new());
            usage.finally_scopes.push(FinallyScope {
                entries: Vec::new(),
                jump_depth: usage.jump_scopes.len(),
            });
            let try_outcome = scan_receiver_branch(try_body, usage, &incoming, &incoming_closures);
            let thrown = usage.throw_scopes.pop().unwrap_or_default();
            let mut catch_inputs: Vec<Vec<HashMap<String, String>>> =
                vec![Vec::new(); catches.len()];
            let mut uncaught = Vec::new();
            for thrown_state in thrown {
                let mut routed = false;
                match &thrown_state.exception {
                    Some(exception) => {
                        if let Some(index) = catches.iter().position(|catch| {
                            exception_matches_catch(usage, exception, &catch.exception_types)
                        }) {
                            let mut state = thrown_state.state.clone();
                            if let Some(name) = catches[index].variable.as_ref() {
                                state.remove(name);
                            }
                            if !catch_inputs[index].contains(&state) {
                                catch_inputs[index].push(state);
                            }
                            routed = true;
                        }
                    }
                    None => {
                        // An operation that may throw any class reaches every handler.
                        for (index, catch) in catches.iter().enumerate() {
                            let mut state = thrown_state.state.clone();
                            if let Some(name) = catch.variable.as_ref() {
                                state.remove(name);
                            }
                            if !catch_inputs[index].contains(&state) {
                                catch_inputs[index].push(state);
                            }
                            routed = true;
                        }
                    }
                }
                if routed {
                    retract_finally_throw_token(usage, thrown_state.finally_token);
                } else {
                    uncaught.push(thrown_state);
                }
            }
            if let Some(scope) = usage.throw_scopes.last_mut() {
                scope.extend(uncaught);
            }
            let mut branches = vec![try_outcome];
            for (index, catch) in catches.iter().enumerate() {
                // `catch (ImagickException $e)` names the class as surely as `new` does.
                for exception in &catch.exception_types {
                    record_class_name(usage, exception);
                }
                if catch_inputs[index].is_empty() {
                    // No compatible potentially throwing operation reaches this handler:
                    // still walk the catch body for symbol references only.
                    scan_program_dead(&catch.body, usage);
                    continue;
                }
                let mut catch_closures = incoming_closures.clone();
                if let Some(name) = catch.variable.as_ref() {
                    catch_closures.array_literal_vars.remove(name);
                }
                for state in catch_inputs[index].iter().cloned() {
                    branches.push(scan_receiver_branch(
                        &catch.body,
                        usage,
                        &state,
                        &catch_closures,
                    ));
                }
            }
            let finally_abrupt = usage
                .finally_scopes
                .pop()
                .map(|scope| scope.entries)
                .unwrap_or_default();
            if let Some(body) = finally_body {
                // Each distinct state carries whether only exit/die paths reach it; those
                // paths skip the finally body while still collecting symbol references only.
                let mut entries: Vec<(HashMap<String, String>, bool, bool)> = Vec::new();
                for branch in &branches {
                    // Abrupt exits reach `finally` through the dedicated finally-entry records,
                    // which can retract a throw handled by a compatible catch. A terminated
                    // try/catch branch state is pre-handler state and must not resurface here.
                    if branch.terminated {
                        continue;
                    }
                    if let Some(entry) = entries
                        .iter_mut()
                        .find(|(state, _, _)| state == &branch.state)
                    {
                        entry.1 = true;
                    } else {
                        entries.push((branch.state.clone(), true, false));
                    }
                }
                for entry in finally_abrupt {
                    if let Some(existing) = entries
                        .iter_mut()
                        .find(|(state, _, _)| state == &entry.state)
                    {
                        existing.2 &= entry.exited;
                    } else {
                        entries.push((entry.state, false, entry.exited));
                    }
                }
                let mut outcomes = Vec::new();
                let mut scanned_live = false;
                for (state, is_normal, exit_only) in entries {
                    if exit_only {
                        outcomes.push(ReceiverBranch {
                            state,
                            terminated: true,
                            exited: true,
                            closures: incoming_closures.clone(),
                        });
                        continue;
                    }
                    scanned_live = true;
                    let outcome =
                        scan_receiver_branch(body, usage, &state, &incoming_closures);
                    if is_normal {
                        outcomes.push(outcome);
                    } else {
                        let exited = outcome.terminated && outcome.exited;
                        outcomes.push(ReceiverBranch {
                            state: outcome.state,
                            terminated: true,
                            exited,
                            closures: outcome.closures,
                        });
                    }
                }
                if !scanned_live {
                    scan_program_dead(body, usage);
                }
                merge_receiver_outcomes(usage, incoming, outcomes);
            } else {
                merge_receiver_outcomes(usage, incoming, branches);
            }
        }
        StmtKind::ClassDecl {
            name,
            extends,
            implements,
            trait_uses,
            properties,
            methods,
            constants,
            ..
        } => {
            if usage.environment_mode
                && methods.iter().any(|method| method.name.eq_ignore_ascii_case("__construct"))
            {
                usage.callable_constructor_classes.insert(php_symbol_key(name));
            }
            let declared_key = if usage.current_namespace.is_empty() || name.contains('\\') {
                php_symbol_key(name.trim_start_matches('\\'))
            } else {
                php_symbol_key(&format!("{}\\{name}", usage.current_namespace))
            };
            let previous_class = usage.callable_current_class.replace(declared_key.clone());
            // A class the fragment declares keeps a builtin of the same name registered, so the
            // interpreter can refuse the duplicate as PHP does (`eval('class SplStack {}')`).
            if usage.scanning_eval_fragment {
                record_declared_class(usage, name);
            }
            // A supertype is a reference: keeping a class means keeping what it inherits from.
            if let Some(parent) = extends {
                record_class_name(usage, parent);
                if usage.environment_mode {
                    super::environment_callables::class_edge(
                        &mut usage.callable_class_edges, name, &parent.as_canonical(),
                    );
                    usage.callable_inherited_classes.insert(php_symbol_key(&parent.as_canonical()));
                }
            }
            for interface in implements {
                record_class_name(usage, interface);
                if usage.environment_mode {
                    usage.callable_implementations.entry(php_symbol_key(name)).or_default()
                        .insert(php_symbol_key(&interface.as_canonical()));
                }
            }
            for property in properties {
                scan_property(property, usage);
            }
            for method in methods {
                let known_interfaces = implements.is_empty()
                    || usage.callable_declaration_roots.as_ref().is_some_and(|roots| {
                        implements.iter().all(|name| roots.knows_interface(&name.as_canonical()))
                    });
                scan_method(method, usage, extends.is_none() && known_interfaces
                    && trait_uses.is_empty() && stmt.attributes.is_empty());
            }
            for constant in constants {
                scan_class_const(constant, usage);
            }
            usage.callable_current_class = previous_class;
        }
        StmtKind::InterfaceDecl {
            name,
            extends,
            properties,
            methods,
            constants,
            ..
        } => {
            if usage.environment_mode {
                usage.callable_interfaces.insert(php_symbol_key(name));
                usage.callable_interface_methods.entry(php_symbol_key(name)).or_default()
                    .extend(methods.iter().map(|method| php_symbol_key(&method.name)));
            }
            // Same as a class declaration: the declared name keeps a builtin of that name, and
            // a parent interface is a reference (`interface Child extends DateTimeInterface`).
            if usage.scanning_eval_fragment {
                record_declared_class(usage, name);
            }
            for parent in extends {
                record_class_name(usage, parent);
                if usage.environment_mode {
                    super::environment_callables::class_edge(
                        &mut usage.callable_class_edges, name, &parent.as_canonical(),
                    );
                }
            }
            for property in properties {
                scan_property(property, usage);
            }
            for method in methods {
                scan_method(method, usage, false);
            }
            for constant in constants {
                scan_class_const(constant, usage);
            }
        }
        StmtKind::TraitDecl {
            name,
            properties,
            methods,
            constants,
            ..
        } => {
            // Same as a class declaration: the declared name keeps a builtin of that name.
            if usage.scanning_eval_fragment {
                record_declared_class(usage, name);
            }
            let declared_key = if usage.current_namespace.is_empty() || name.contains('\\') {
                php_symbol_key(name.trim_start_matches('\\'))
            } else {
                php_symbol_key(&format!("{}\\{name}", usage.current_namespace))
            };
            let previous_class = usage.callable_current_class.replace(declared_key.clone());
            for property in properties {
                scan_property(property, usage);
            }
            for method in methods {
                // A trait body executes only for users that do not declare their own method of
                // the same name; when every user overrides it, the body is dead code.
                let method_key = php_symbol_key(&method.name);
                // With no recorded concrete user, the trait body is not proven dead and must
                // still participate in usage/demand/callback analysis. Only a known user set
                // whose every class overrides the method makes the trait body dead.
                let live_user = match usage.trait_users.get(&declared_key) {
                    None => true,
                    Some(users) if users.is_empty() => true,
                    Some(users) => users.iter().any(|user| {
                        !usage
                            .own_class_methods
                            .get(user)
                            .is_some_and(|methods| methods.contains(&method_key))
                    }),
                };
                if live_user {
                    scan_method(method, usage, false);
                }
            }
            for constant in constants {
                scan_class_const(constant, usage);
            }
            usage.callable_current_class = previous_class;
        }
        StmtKind::EnumDecl { name, cases, methods, constants, .. } => {
            if usage.scanning_eval_fragment {
                record_declared_class(usage, name);
            }
            for case in cases {
                if let Some(value) = &case.value {
                    scan_expr(value, usage);
                }
            }
            for method in methods {
                scan_method(method, usage, false);
            }
            for constant in constants {
                scan_class_const(constant, usage);
            }
        }
        // `use function imagecreate as ic;` names `imagecreate`, and this walk runs BEFORE name
        // resolution — so by the time anything could resolve `ic()` back to it, the pruner has
        // already decided. The IMPORT is the reference, whichever kind it is.
        StmtKind::UseDecl { imports } => {
            // An import inside a fragment aliases names this walk cannot follow.
            if usage.scanning_eval_fragment {
                usage.introspects = true;
            }
            usage.callable_imports.register(imports);
            for import in imports {
                let name = import.name.as_canonical();
                if usage.environment_mode && import.kind == crate::parser::ast::UseKind::Class {
                    super::environment_callables::class_edge(
                        &mut usage.callable_class_edges, &import.alias, &name,
                    );
                }
                record_name(usage, &name);
                record_class(usage, &name);
                if usage.environment_mode && import.kind == crate::parser::ast::UseKind::Function {
                    usage.callable_parameter_inputs.escape(&name, false);
                }
                if callable_taking_builtin(&php_symbol_key(&name)) {
                    usage.callable_names.unknown_call();
                }
            }
        }
        StmtKind::FunctionVariantGroup { variants, .. } => {
            // The resolver dispatches the public name through any of these internal bodies.
            for variant in variants {
                record_name(usage, variant);
                if usage.environment_mode { usage.callable_parameter_inputs.escape(variant, false); }
            }
        }
        StmtKind::ExternFunctionDecl { params, .. } => {
            // Native code can retain and invoke an escaped callable without a PHP call site.
            if params.iter().any(|param| matches!(param.c_type, crate::parser::ast::CType::Callable)) {
                usage.callable_names.unknown_call();
            }
        }
        StmtKind::NamespaceDecl { name } => {
            // A namespaced fragment resolves its names through aliases this walk does not perform.
            if usage.scanning_eval_fragment {
                usage.introspects = true;
            }
            // `namespace X;` drops the imports of the namespace before it.
            usage.callable_imports = Default::default();
            usage.current_namespace = name
                .as_ref()
                .map(|name| name.as_canonical())
                .unwrap_or_default();
        }
        StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::Global { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. } => {}
    }
}

/// Invalidates receiver bindings for arguments passed to by-reference parameters, using
/// every known signature for the spelling (registry builtin, shared contract, user function)
/// conservatively: an argument is invalidated when any applicable signature marks it by-ref.
/// Normalizes one `(declaring class, method)` effect key.
fn class_method_key(class: &str, method: &str) -> String {
    format!(
        "{}::{}",
        php_symbol_key(class),
        php_symbol_key(method)
    )
}

/// Resolves known receiver classes to the declaring-class method keys to inspect.
fn method_lookup_keys(usage: &Usage, classes: &[String], method: &str) -> Vec<String> {
    let method_key = php_symbol_key(method);
    let mut keys = Vec::new();
    for class in classes {
        let mut current = Some(php_symbol_key(class));
        let mut seen = HashSet::new();
        while let Some(candidate) = current {
            if !seen.insert(candidate.clone()) {
                break;
            }
            let key = class_method_key(&candidate, &method_key);
            let declared = usage
                .class_methods
                .get(&candidate)
                .is_some_and(|methods| methods.contains(&method_key))
                || usage.class_method_params.contains_key(&key)
                || usage.class_method_global_writes.contains_key(&key)
                || usage.class_method_global_writes_all.contains(&key)
                || usage.class_method_always_throws.contains(&key);
            if declared {
                keys.push(key);
                break;
            }
            current = usage.class_parents.get(&candidate).cloned();
        }
    }
    keys.sort();
    keys.dedup();
    keys
}

/// Invalidates receiver bindings for by-reference parameters of one direct function call.
fn invalidate_by_ref_args(usage: &mut Usage, name: &str, args: &[Expr]) {
    if name == "extract" {
        // `extract()` writes arbitrary local variable names into the current symbol table.
        usage.receiver_classes.clear();
        return;
    }
    let mut sources: Vec<(Vec<(String, bool)>, bool)> = Vec::new();
    if let Some(definition) = crate::builtins::registry::lookup(name) {
        let fixed = definition.variadic.as_ref().map_or(definition.params.len(), |_| {
            definition.params.len().saturating_sub(1)
        });
        let params = definition
            .params
            .iter()
            .zip(definition.ref_params.iter())
            .take(fixed)
            .map(|((param, _), by_ref)| (param.clone(), *by_ref))
            .collect();
        let variadic_ref = definition
            .variadic
            .as_ref()
            .is_some_and(|_| *definition.ref_params.last().unwrap_or(&false));
        sources.push((params, variadic_ref));
    }
    if let Some(contract) = elephc_builtin_contract::lookup(name) {
        let params = contract
            .params
            .iter()
            .map(|param| (param.name.to_string(), param.by_ref))
            .collect();
        sources.push((params, contract.variadic.is_some() && contract.variadic_by_ref));
    }
    if let Some((params, variadic_ref)) = usage.function_params.get(name).cloned() {
        sources.push((params, variadic_ref));
    }
    if sources.is_empty() {
        return;
    }
    for (index, arg) in args.iter().enumerate() {
        let (is_ref, value) = match &arg.kind {
            ExprKind::NamedArg { name: param, value } => {
                let is_ref = sources.iter().any(|(params, variadic_ref)| {
                    params
                        .iter()
                        .find(|(candidate, _)| candidate == param)
                        .map_or(*variadic_ref, |(_, by_ref)| *by_ref)
                });
                (is_ref, value.as_ref())
            }
            _ => {
                let is_ref = sources.iter().any(|(params, variadic_ref)| {
                    params
                        .get(index)
                        .map_or(*variadic_ref, |(_, by_ref)| *by_ref)
                });
                (is_ref, arg)
            }
        };
        if is_ref {
            usage.invalidate_receiver_lvalue(value);
        }
    }
    if let (Some((params, variadic)), Some(assignments)) = (
        usage.function_params.get(&php_symbol_key(name)).cloned(),
        usage.function_ref_assignments.get(&php_symbol_key(name)).cloned(),
    ) {
        apply_ref_assignments(usage, &assignments, &params, variadic, args);
    }
}

/// Applies definite receiver classes a callee writes through by-reference parameters.
fn apply_ref_assignments(
    usage: &mut Usage,
    assignments: &HashMap<String, String>,
    params: &[(String, bool)],
    variadic: bool,
    args: &[Expr],
) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    for (index, arg) in args.iter().enumerate() {
        let (param, value) = match &arg.kind {
            ExprKind::NamedArg { name, value } => (Some(name.as_str()), value.as_ref()),
            _ => (
                params
                    .get(index)
                    .filter(|(_, by_ref)| *by_ref)
                    .or_else(|| variadic.then(|| params.last()).flatten())
                    .map(|(name, _)| name.as_str()),
                arg,
            ),
        };
        let Some(class) = param.and_then(|name| assignments.get(name)) else {
            continue;
        };
        if let ExprKind::Variable(variable) = &value.kind {
            usage
                .receiver_classes
                .insert(variable.clone(), class.clone());
        }
    }
}

/// Returns whether `args` bind to a by-reference parameter listed in `retained`, meaning a
/// callee throwing before its write can leave the caller's old receiver visible to catch.
fn args_pass_retained_ref(
    params: &[(String, bool)],
    variadic: bool,
    args: &[Expr],
    retained: &HashSet<String>,
) -> bool {
    if retained.is_empty() {
        return false;
    }
    let variadic_ref = variadic
        .then(|| params.last())
        .flatten()
        .filter(|(name, by_ref)| *by_ref && retained.contains(name));
    for (index, arg) in args.iter().enumerate() {
        if let ExprKind::NamedArg { name, .. } = &arg.kind {
            if let Some((param_name, by_ref)) =
                params.iter().find(|(candidate, _)| candidate == name)
            {
                if *by_ref && retained.contains(param_name) {
                    return true;
                }
            } else if variadic_ref.is_some() {
                return true;
            }
        } else if let Some((param_name, by_ref)) = params.get(index) {
            if *by_ref && retained.contains(param_name) {
                return true;
            }
        } else if variadic_ref.is_some() {
            return true;
        }
    }
    false
}

/// Returns whether a direct function call's by-reference argument may retain its pre-call
/// receiver on an uncaught throw path before the callee writes it.
fn function_call_may_retain_ref_on_throw(usage: &Usage, name: &str, args: &[Expr]) -> bool {
    let key = php_symbol_key(name.trim_start_matches('\\'));
    let Some(retained) = usage.function_ref_throw_retained.get(&key) else {
        return false;
    };
    let Some((params, variadic)) = usage.function_params.get(&key) else {
        return false;
    };
    args_pass_retained_ref(params, *variadic, args, retained)
}

/// Returns whether a method/constructor call's by-reference argument may retain its pre-call
/// receiver on an uncaught throw path before the callee writes it.
fn method_may_retain_ref_on_throw(
    usage: &Usage,
    classes: &[String],
    method: &str,
    args: &[Expr],
) -> bool {
    if classes.is_empty() {
        let key = php_symbol_key(method);
        let Some((params, variadic)) = usage.method_params.get(&key) else {
            return false;
        };
        return usage
            .class_method_ref_throw_retained
            .iter()
            .any(|(candidate, retained)| {
                candidate.rsplit("::").next() == Some(key.as_str())
                    && args_pass_retained_ref(params, *variadic, args, retained)
            });
    }
    method_lookup_keys(usage, classes, method).iter().any(|key| {
        let Some(retained) = usage.class_method_ref_throw_retained.get(key) else {
            return false;
        };
        let Some((params, variadic)) = usage.class_method_params.get(key) else {
            return false;
        };
        args_pass_retained_ref(params, *variadic, args, retained)
    })
}

/// Invalidates by-reference arguments of one method call from user-declared method signatures.
fn invalidate_method_by_ref_args(
    usage: &mut Usage,
    classes: &[String],
    method: &str,
    args: &[Expr],
) {
    if classes.is_empty() {
        let Some((params, variadic)) = usage.method_params.get(&php_symbol_key(method)).cloned()
        else {
            return;
        };
        invalidate_closure_params(usage, &params, variadic, args);
        return;
    }
    let keys = method_lookup_keys(usage, classes, method);
    let signatures: Vec<_> = keys
        .iter()
        .filter_map(|key| {
            usage.class_method_params.get(key).cloned().map(|params| {
                let assignments = usage.class_method_ref_assignments.get(key).cloned();
                (params, assignments)
            })
        })
        .collect();
    for ((params, variadic), assignments) in signatures {
        invalidate_closure_params(usage, &params, variadic, args);
        if let Some(assignments) = assignments {
            apply_ref_assignments(usage, &assignments, &params, variadic, args);
        }
    }
}

/// Invalidates receiver bindings a user method can mutate through shared global storage.
fn invalidate_method_globals(usage: &mut Usage, classes: &[String], method: &str) {
    if usage.receiver_dead || usage.receiver_terminated {
        return;
    }
    if classes.is_empty() {
        let key = php_symbol_key(method);
        if usage.method_global_writes_all.contains(&key) {
            usage.receiver_classes.clear();
            return;
        }
        if let Some(globals) = usage.method_global_writes.get(&key).cloned() {
            for variable in globals {
                usage.receiver_classes.remove(&variable);
            }
        }
        return;
    }
    let keys = method_lookup_keys(usage, classes, method);
    if keys.is_empty() {
        return;
    }
    if keys
        .iter()
        .any(|key| usage.class_method_global_writes_all.contains(key))
    {
        usage.receiver_classes.clear();
        return;
    }
    let retained: Vec<(String, String)> = keys
        .iter()
        .filter_map(|key| usage.class_method_global_retained.get(key))
        .flatten()
        .filter_map(|variable| {
            usage
                .receiver_classes
                .get(variable)
                .cloned()
                .map(|class| (variable.clone(), class))
        })
        .collect();
    for key in &keys {
        if let Some(globals) = usage.class_method_global_writes.get(key).cloned() {
            for variable in globals {
                usage.receiver_classes.remove(&variable);
            }
        }
    }
    for (variable, class) in retained {
        usage.receiver_classes.insert(variable, class);
    }
    for key in &keys {
        if let Some(assignments) = usage.class_method_global_assignments.get(key).cloned() {
            apply_global_assignments(usage, &assignments);
        }
    }
}

/// Invalidates arguments corresponding to a closure/function parameter list whose tail is
/// marked `variadic_by_ref`.
fn invalidate_closure_params(
    usage: &mut Usage,
    params: &[(String, bool)],
    variadic: bool,
    args: &[Expr],
) {
    for (index, arg) in args.iter().enumerate() {
        let (is_ref, value) = match &arg.kind {
            ExprKind::NamedArg { name, value } => {
                let position = params
                    .iter()
                    .position(|(candidate, _)| candidate == name.as_str());
                let is_ref = position
                    .map(|index| params[index].1)
                    .unwrap_or(variadic);
                (is_ref, value.as_ref())
            }
            _ => (
                params
                    .get(index)
                    .map(|(_, by_ref)| *by_ref)
                    .unwrap_or(variadic),
                arg,
            ),
        };
        if is_ref {
            usage.invalidate_receiver_lvalue(value);
        }
    }
}

/// Scans every child and callable position of one expression.
fn scan_expr(expr: &Expr, usage: &mut Usage) {
    if usage.environment_mode {
        match &expr.kind {
            ExprKind::FunctionCall { name, args } => usage.callable_parameter_inputs.call(name.as_str(), false, args),
            ExprKind::StaticMethodCall { receiver, method, args } => usage.callable_parameter_inputs.static_call(
                receiver, usage.callable_current_class.as_deref(), method, args,
            ),
            ExprKind::MethodCall { method, args, .. }
            | ExprKind::NullsafeMethodCall { method, args, .. } => usage.callable_parameter_inputs.call(method, true, args),
            ExprKind::FirstClassCallable(CallableTarget::Function(name)) => usage.callable_parameter_inputs.escape(name.as_str(), false),
            ExprKind::FirstClassCallable(CallableTarget::Method { method, .. }
                | CallableTarget::StaticMethod { method, .. }) => usage.callable_parameter_inputs.escape(method, true),
            _ => {}
        }
    }
    match &expr.kind {
        ExprKind::FunctionCall { args, .. } | ExprKind::ExprCall { args, .. }
        | ExprKind::ClosureCall { args, .. } | ExprKind::MethodCall { args, .. }
        | ExprKind::NullsafeMethodCall { args, .. } | ExprKind::NullsafeDynamicMethodCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. } | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. } | ExprKind::NewDynamic { args, .. }
        | ExprKind::NewDynamicObject { args, .. } | ExprKind::NewScopedObject { args, .. } => {
            usage.callable_names.arguments(args);
            record_user_callable_slots(expr, usage);
        }
        _ => {}
    }
    match &expr.kind {
        ExprKind::Runtime(runtime) => {
            usage.introspects = true;
            for value in runtime.exprs() { scan_expr(value, usage); }
        },
        ExprKind::Reference(inner) => scan_expr(inner, usage),
        ExprKind::IncludeValue { path, .. } => {
            // Like the include statement: a runtime include inside a fragment loads code this
            // walk cannot read, executing in the current scope.
            if usage.scanning_eval_fragment {
                usage.introspects = true;
                clear_local_receiver_state(usage);
            }
            scan_expr(path, usage)
        }
        ExprKind::FunctionCall { name, args } => {
            let name = php_symbol_key(name.as_str().trim_start_matches('\\'));
            record_name(usage, &name);
            usage.called_functions.insert(name.clone());
            // `unset()` is a language construct parsed as a function call; removing a
            // variable invalidates any receiver binding it carried.
            if name == "unset" {
                for arg in args {
                    match globals_write_key(arg) {
                        Some(Some(variable)) => {
                            let aliases_local = usage.callable_depth == 0
                                || usage.declared_globals.contains(variable);
                            let key = global_receiver_key(usage, variable);
                            usage.receiver_classes.remove(&key);
                            if aliases_local {
                                usage.array_literal_vars.remove(variable);
                                usage.possible_receivers.remove(variable);
                                usage.closure_global_effects.remove(variable);
                                usage.closure_capture_invocations.remove(variable);
                                usage.closure_by_ref_bodies.remove(variable);
                                usage.closure_variables.remove(variable);
                            }
                        }
                        Some(None) => clear_global_receiver_state(usage),
                        None => {
                            if let ExprKind::Variable(variable) = &arg.kind {
                                usage.receiver_classes.remove(variable);
                                usage.array_literal_vars.remove(variable);
                                usage.possible_receivers.remove(variable);
                                usage.closure_global_effects.remove(variable);
                                usage.closure_variables.remove(variable);
                            }
                        }
                    }
                }
            }
            if matches!(name.as_str(), "password_hash" | "password_needs_rehash")
                && matches!(
                    args.get(1).map(|arg| &arg.kind),
                    Some(ExprKind::IntLiteral(2 | 3))
                )
            {
                usage.password_integer_argon2 = true;
            }
            if callable_taking_builtin(&name) && !args.is_empty() {
                usage.callable_names.unknown_call();
            }
            let literal_first = matches!(
                args.first().map(|arg| &arg.kind),
                Some(ExprKind::StringLiteral(_))
            );
            if FUNCTION_PROBES.contains(&name.as_str()) {
                // A PROBE on a name this walk cannot read fails SILENTLY when it is wrong, so it
                // is introspection rather than a mere dynamic call.
                if literal_first {
                    record_literal_function(usage, args.first());
                } else {
                    // A computed FUNCTION probe cannot name FFI: ext/ffi exposes a class, not
                    // free functions. Widening the callable domain must not drag the whole FFI
                    // prelude into every `function_exists($name)` / `is_callable($value)`.
                    usage.introspects = true;
                }
            } else if let Some(probe) = CLASS_PROBES.iter().find(|p| p.name == name) {
                // Read the argument that actually names the class, not whichever came first.
                if let Some(Expr {
                    kind: ExprKind::StringLiteral(class),
                    ..
                }) = args.get(probe.class)
                {
                    record_class(usage, class);
                    // `method_exists('C', 'm')` and friends name the member too.
                    if let Some(Expr {
                        kind: ExprKind::StringLiteral(member),
                        ..
                    }) = probe.member.and_then(|index| args.get(index))
                    {
                        // A probe names a member but does not call it; keeping it out of
                        // the call-receiver set prevents false runtime-stub findings.
                        record_method(usage, member);
                    }
                } else {
                    // The class it asks about cannot be read, and a wrong answer is silent.
                    // It still does not opt into FFI: like PDO/curl/XML, FFI is an optional
                    // prelude, and a name computed from data needs `--with-ffi`. Widening the
                    // class domain must not make every `get_parent_class($object)` or
                    // `method_exists($object, 'm')` compile the whole FFI surface.
                    usage.introspects = true;
                }
                // `is_a`/`is_subclass_of` accept a class NAME as their subject as well, so that
                // argument names a class too when it is a literal.
                if probe.class != 0 {
                    if let Some(Expr {
                        kind: ExprKind::StringLiteral(subject),
                        ..
                    }) = args.first()
                    {
                        record_class(usage, subject);
                    }
                }
            } else if callable_taking_builtin(&name) {
                // Callback positions come from the catalog, including every XML handler slot.
                let read = record_builtin_callbacks(usage, &name, args);
                // An argumentless `ob_start()` installs no callback and is not a hazard; one whose
                // arguments exist but say nothing — `usort($a, $cmp)`, `call_user_func($x)` — is.
                if !read && !args.is_empty() {
                    usage.dynamic_function_call = true;
                }
            } else if name == "eval" {
                // Only a runtime-sourced (or unparsable) eval hands the whole symbol table over;
                // a literal one is scanned as the inline code it is.
                if !scan_literal_eval_fragment(args.first(), usage) {
                    // Opaque eval may reach any language construct but does not name the
                    // FFI surface; --with-ffi remains the explicit opt-in for FFI code
                    // that only exists inside a runtime-provided eval string.
                    usage.introspects = true;
                    clear_local_receiver_state(usage);
                }
            } else if INTROSPECTION_BUILTINS.contains(&name.as_str()) {
                // Enumerating the symbol table widens the callable/class domains, but it does
                // not NAME the FFI surface: like every other optional prelude, FFI is present
                // only when the program uses it or passes `--with-ffi`. Pulling the whole FFI
                // surface in for `get_declared_classes()` made every introspection program pay
                // a multi-second compile.
                usage.introspects = true;
            }
            let extension_query = matches!(
                name.as_str(),
                "extension_loaded" | "phpversion" | "get_extension_funcs"
            );
            for (index, arg) in args.iter().enumerate() {
                if extension_query && index == 0 && record_extension_query_argument(arg, usage) {
                    continue;
                }
                scan_expr(arg, usage);
            }
            let throws = !matches!(name.as_str(), "exit" | "die")
                && !function_is_non_throwing(&name);
            if throws && function_call_may_retain_ref_on_throw(usage, &name, args) {
                // A callee may throw before its by-reference writes land, so catch handlers
                // must also see the arguments' pre-call receiver bindings.
                note_may_throw(usage);
            }
            invalidate_by_ref_args(usage, &name, args);
            if throws {
                note_may_throw(usage);
            }
            apply_function_global_effects(usage, &name);
            apply_callback_builtin_effects(usage, &name, args);
            if matches!(name.as_str(), "exit" | "die") {
                if !usage.receiver_dead {
                    note_finally_entry(usage, true);
                    usage.terminate_receiver(true);
                }
            } else if usage.function_always_throws.contains(&name) {
                if !usage.receiver_dead && !usage.receiver_terminated {
                    let assignments = usage
                        .function_global_throw_assignments
                        .get(&name)
                        .cloned()
                        .unwrap_or_default();
                    apply_global_assignments(usage, &assignments);
                    note_may_throw(usage);
                    usage.terminate_receiver(false);
                }
            } else if throws {
                let assignments = usage
                    .function_global_throw_assignments
                    .get(&name)
                    .cloned()
                    .unwrap_or_default();
                note_may_throw_with_assignments(usage, &assignments);
            }
        }
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            record_name(usage, name.as_str());
            usage
                .called_functions
                .insert(php_symbol_key(name.as_str().trim_start_matches('\\')));
            if callable_gateway(name.as_str()) { usage.callable_names.unknown_call(); }
        }
        // A first-class callable ROOTS EXACTLY WHAT CALLING IT WOULD. `Imagick::queryFormats(...)`
        // names a class and a method just as `Imagick::queryFormats()` does; deferring the call
        // does not make the declaration unnecessary, it makes the reference easier to miss.
        //
        // These two arms used to root less than their calling counterparts a few lines below:
        // the static one recorded nothing at all, and the instance one scanned the receiver but
        // dropped the method name — which is the ONLY handle there is, since the receiver's
        // class is unknown before name resolution. Either way the pruner then deleted a
        // declaration the program goes on to use, and the failure surfaces as an undefined
        // class rather than as anything pointing back here.
        ExprKind::FirstClassCallable(CallableTarget::Method { object, method }) => {
            if method.eq_ignore_ascii_case("fromCallable") || method == crate::parser::ast::DYNAMIC_CALLABLE_FACTORY { usage.callable_names.unknown_call(); }
            // Creating a callable does not invoke the method; retain the declaration edge
            // without recording a receiver-method invocation pair.
            record_method(usage, method);
            scan_expr(object, usage);
        }
        ExprKind::FirstClassCallable(CallableTarget::StaticMethod { receiver, method }) => {
            if method.eq_ignore_ascii_case("fromCallable") || method == crate::parser::ast::DYNAMIC_CALLABLE_FACTORY { usage.callable_names.unknown_call(); }
            if let crate::parser::ast::StaticReceiver::Named(name) = receiver {
                record_class_name(usage, name);
            }
            record_method(usage, method);
            if let crate::parser::ast::StaticReceiver::Dynamic(receiver) = receiver {
                scan_expr(receiver, usage);
            }
        }
        ExprKind::ExprCall { callee, args } => {
            usage.callable_names.expression_call(callee);
            usage.dynamic_function_call = true;
            scan_expr(callee, usage);
            for arg in args {
                scan_expr(arg, usage);
            }
            let callee = unwrap_callback_expr(callee);
            if let ExprKind::Closure {
                params,
                variadic,
                variadic_by_ref,
                body,
                captures,
                capture_refs,
                ..
            } = &callee.kind
            {
                let param_modes: Vec<(String, bool)> = params
                    .iter()
                    .map(|(name, _, _, by_ref)| (name.clone(), *by_ref))
                    .collect();
                invalidate_closure_params(usage, &param_modes, *variadic_by_ref, args);
                if !capture_refs.is_empty() {
                    let start_receivers: HashMap<String, String> = captures
                        .iter()
                        .chain(capture_refs)
                        .filter_map(|name| {
                            usage
                                .receiver_classes
                                .get(name)
                                .map(|class| (name.clone(), class.clone()))
                        })
                        .collect();
                    scan_closure_body_isolated(
                        usage,
                        params,
                        variadic.as_deref(),
                        body,
                        captures,
                        capture_refs,
                        start_receivers,
                    );
                }
                if let Some(capture_effects) =
                    usage.closure_capture_effects.get(&callee.span).cloned()
                {
                    apply_capture_effects(usage, &capture_effects);
                }
                let effects = crate::global_decls::closure_global_effects(
                    params,
                    body,
                    &usage.current_namespace,
                    &usage.function_global_writes,
                    &usage.function_global_writes_all,
                    &usage.method_global_writes,
                    &usage.method_global_writes_all,
                );
                note_may_throw(usage);
                invalidate_global_effects(usage, &effects);
                note_may_throw(usage);
            } else {
                note_may_throw(usage);
                invalidate_unknown_callable_globals(usage);
                note_may_throw(usage);
            }
        }
        ExprKind::ClosureCall { var, args } => {
            usage.callable_names.variable_call(var);
            usage.dynamic_function_call = true;
            for arg in args {
                scan_expr(arg, usage);
            }
            note_may_throw(usage);
            if let Some(meta) = usage.closure_by_ref_bodies.get(var).cloned() {
                let outer_receivers = usage.receiver_classes.clone();
                let mut start_receivers = meta.by_value_receivers.clone();
                for name in &meta.capture_refs {
                    match outer_receivers.get(name) {
                        Some(class) => {
                            start_receivers.insert(name.clone(), class.clone());
                        }
                        None => {
                            start_receivers.remove(name);
                        }
                    }
                }
                scan_closure_body_isolated(
                    usage,
                    &meta.params,
                    meta.variadic.as_deref(),
                    &meta.body,
                    &meta.captures,
                    &meta.capture_refs,
                    start_receivers,
                );
            }
            let known_closure = usage.closure_variables.contains(var)
                || usage.closure_global_effects.contains_key(var)
                || usage.closure_capture_invocations.contains_key(var)
                || usage.closure_by_ref_bodies.contains_key(var);
            if let Some(capture_effects) = usage.closure_capture_invocations.get(var).cloned() {
                apply_capture_effects(usage, &capture_effects);
            }
            if let Some(effects) = usage.closure_global_effects.get(var).cloned() {
                invalidate_global_effects(usage, &effects);
            } else if !known_closure {
                invalidate_unknown_callable_globals(usage);
            }
            note_may_throw(usage);
        }
        ExprKind::BinaryOp { left, right, op } => {
            if *op == BinOp::Concat {
                record_implicit_to_string(usage, left);
            }
            scan_expr(left, usage);
            if usage.receiver_terminated && !usage.receiver_dead {
                scan_expr_dead(right, usage);
                return;
            }
            if matches!(op, BinOp::And | BinOp::Or | BinOp::NullCoalesce) {
                // Short-circuit operators evaluate the right operand conditionally, so a
                // receiver assignment there must not leak into the continuation.
                let after_left = usage.receiver_classes.clone();
                let after_left_closures = usage.capture_closure_state();
                let branch =
                    scan_expr_receiver_branch(right, usage, &after_left, &after_left_closures);
                merge_receiver_outcomes(
                    usage,
                    after_left.clone(),
                    vec![
                        ReceiverBranch {
                            state: after_left,
                            terminated: false,
                            exited: false,
                            closures: after_left_closures,
                        },
                        branch,
                    ],
                );
            } else {
                if *op == BinOp::Concat {
                    record_implicit_to_string(usage, right);
                }
                scan_expr(right, usage);
            }
            // A callable or prelude-visible name assembled from string literals is a constant
            // expression: the optimizer folds it before lowering, so detection has to see the
            // folded spelling too (`call_user_func("array" . "_rand", ...)`).
            if *op == BinOp::Concat {
                if let Some(folded) = folded_concat_literal(expr) {
                    let key = php_symbol_key(folded.trim_start_matches('\\'));
                    usage.literals.insert(key.clone());
                    usage.referenced_literals.insert(key);
                }
            }
        }
        ExprKind::InstanceOf { value, target } => {
            scan_expr(value, usage);
            match target {
                InstanceOfTarget::Expr(target) => scan_expr(target, usage),
                InstanceOfTarget::Name(name) => record_class_name(usage, name),
                InstanceOfTarget::Generic(class_type) => {
                    for name in class_type.named_classes() {
                        record_class_name(usage, name);
                    }
                }
            }
        }
        ExprKind::Throw(inner) => {
            let exception = throw_exception_type(inner);
            scan_expr(inner, usage);
            if !usage.receiver_dead {
                note_thrown_state(usage, exception);
                usage.terminate_receiver(false);
            }
        }
        ExprKind::Print(inner) => {
            record_implicit_to_string(usage, inner);
            scan_expr(inner, usage);
        }
        ExprKind::Cast { expr: inner, target } => {
            if matches!(target, CastType::String) {
                record_implicit_to_string(usage, inner);
            }
            scan_expr(inner, usage);
        }
        ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Clone(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Spread(inner)
        | ExprKind::PtrCast { expr: inner, .. } => scan_expr(inner, usage),
        ExprKind::YieldFrom(inner) => {
            usage.uses_yield = true;
            scan_expr(inner, usage);
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            scan_expr(value, usage);
            if usage.receiver_terminated && !usage.receiver_dead {
                scan_expr_dead(default, usage);
                return;
            }
            let after_value = usage.receiver_classes.clone();
            let after_value_closures = usage.capture_closure_state();
            let branch =
                scan_expr_receiver_branch(default, usage, &after_value, &after_value_closures);
            merge_receiver_outcomes(
                usage,
                after_value.clone(),
                vec![
                    ReceiverBranch {
                        state: after_value,
                        terminated: false,
                        exited: false,
                        closures: after_value_closures,
                    },
                    branch,
                ],
            );
        }
        ExprKind::Pipe { value, callable } => {
            record_user_callable_slots(expr, usage);
            usage.callable_names.expression_call(callable);
            usage.callable_names.arguments(std::slice::from_ref(value.as_ref()));
            scan_expr(value, usage);
            scan_expr(callable, usage);
            note_may_throw(usage);
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            if let ExprKind::Variable(name) = &target.kind {
                usage.callable_names.assignment(name, value);
            } else {
                usage.callable_names.write_target(target);
            }
            // Complex-lvalue reads (the prelude) evaluate before the RHS and must see the
            // incoming bindings; then target/value/result-target are scanned in order.
            scan_program(prelude, usage);
            scan_expr(target, usage);
            scan_expr(value, usage);
            if let Some(result_target) = result_target {
                scan_expr(result_target, usage);
            }
            if let ExprKind::Variable(name) = &target.kind {
                usage.set_receiver_from_assignment(name, value);
                set_closure_effect_from_value(usage, name, value);
                record_array_literal_assignment(usage, name, value);
            } else if let Some(global) = direct_globals_target(target) {
                if !usage.receiver_dead && !usage.receiver_terminated {
                    set_global_receiver_from_assignment(usage, global, value);
                    set_closure_effect_from_value(usage, global, value);
                    record_array_literal_assignment(usage, global, value);
                }
            } else {
                usage.invalidate_globals_write(target);
                if let Some(root) = array_lvalue_root_variable(target) {
                    usage.array_literal_vars.remove(root);
                }
            }
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                scan_expr(item, usage);
            }
        }
        ExprKind::ArrayLiteralAssoc(items) => {
            for (key, value) in items {
                scan_expr(key, usage);
                scan_expr(value, usage);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries.iter() {
                for expr in entry.exprs() {
                    scan_expr(expr, usage);
                }
            }
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            scan_expr(subject, usage);
            if usage.receiver_terminated && !usage.receiver_dead {
                for (patterns, value) in arms {
                    for pattern in patterns {
                        scan_expr_dead(pattern, usage);
                    }
                    scan_expr_dead(value, usage);
                }
                if let Some(default) = default {
                    scan_expr_dead(default, usage);
                }
                return;
            }
            let after_subject = usage.receiver_classes.clone();
            let after_subject_closures = usage.capture_closure_state();
            let mut pattern_state = after_subject.clone();
            let mut branches = Vec::new();
            let mut pattern_terminated_chain = false;
            for (patterns, value) in arms {
                if pattern_terminated_chain {
                    for pattern in patterns {
                        scan_expr_dead(pattern, usage);
                    }
                    scan_expr_dead(value, usage);
                    continue;
                }
                usage.receiver_classes = pattern_state.clone();
                usage.restore_closure_state(&after_subject_closures);
                usage.clear_receiver_termination();
                let mut prefix_states = Vec::new();
                let mut pattern_terminated = false;
                for pattern in patterns {
                    scan_expr(pattern, usage);
                    if usage.receiver_terminated {
                        pattern_terminated = true;
                        break;
                    }
                    prefix_states.push(usage.receiver_classes.clone());
                }
                if pattern_terminated {
                    let terminated_state = usage.receiver_classes.clone();
                    let terminated_exited = usage.receiver_exited;
                    let terminated_closures = usage.capture_closure_state();
                    // An earlier pattern in this comma list can match before the terminating
                    // later pattern is evaluated; that path executes the arm value normally.
                    if let Some(value_entry) = merge_state_maps(prefix_states) {
                        branches.push(scan_expr_receiver_branch(
                            value,
                            usage,
                            &value_entry,
                            &after_subject_closures,
                        ));
                    }
                    branches.push(ReceiverBranch {
                        state: terminated_state,
                        terminated: true,
                        exited: terminated_exited,
                        closures: terminated_closures,
                    });
                    pattern_terminated_chain = true;
                    continue;
                }
                pattern_state = usage.receiver_classes.clone();
                let value_entry = merge_state_maps(prefix_states)
                    .unwrap_or_else(|| pattern_state.clone());
                branches.push(scan_expr_receiver_branch(
                    value,
                    usage,
                    &value_entry,
                    &after_subject_closures,
                ));
            }
            if let Some(default) = default {
                if pattern_terminated_chain {
                    scan_expr_dead(default, usage);
                } else {
                    branches.push(scan_expr_receiver_branch(
                        default,
                        usage,
                        &pattern_state,
                        &after_subject_closures,
                    ));
                }
            } else if !pattern_terminated_chain {
                branches.push(ReceiverBranch {
                    state: pattern_state.clone(),
                    terminated: false,
                    exited: false,
                    closures: after_subject_closures.clone(),
                });
            }
            merge_receiver_outcomes(usage, after_subject, branches);
        }
        ExprKind::ArrayAccess { array, index } => {
            scan_expr(array, usage);
            scan_expr(index, usage);
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            scan_expr(condition, usage);
            if usage.receiver_terminated && !usage.receiver_dead {
                scan_expr_dead(then_expr, usage);
                scan_expr_dead(else_expr, usage);
                return;
            }
            let after_condition = usage.receiver_classes.clone();
            let after_condition_closures = usage.capture_closure_state();
            let then_branch = scan_expr_receiver_branch(
                then_expr,
                usage,
                &after_condition,
                &after_condition_closures,
            );
            let else_branch = scan_expr_receiver_branch(
                else_expr,
                usage,
                &after_condition,
                &after_condition_closures,
            );
            merge_receiver_outcomes(usage, after_condition, vec![then_branch, else_branch]);
        }
        ExprKind::Closure { params, variadic, body, captures, capture_refs, return_type, .. } => {
            // By-value captures snapshot the creation-time receiver; by-ref captures are
            // re-bound to the caller's invocation-time bindings by the deferred body scan.
            let captured_receivers: HashMap<String, String> = captures
                .iter()
                .filter_map(|name| {
                    usage
                        .receiver_classes
                        .get(name)
                        .map(|class| (name.clone(), class.clone()))
                })
                .collect();
            for name in capture_refs {
                usage.callable_names.write(name);
            }
            usage.storage_variables.extend(captures.iter().chain(capture_refs).cloned());
            let outer_receivers = enter_receiver_scope(usage);
            let mut outer = enter_callable_scope(usage, captures);
            let outer_throws = std::mem::take(&mut usage.throw_scopes);
            let outer_jumps = std::mem::take(&mut usage.jump_scopes);
            let outer_finally = std::mem::take(&mut usage.finally_scopes);
            let outer_closures = std::mem::take(&mut usage.closure_global_effects);
            let outer_array_literals = std::mem::take(&mut usage.array_literal_vars);
            let outer_possible_receivers = std::mem::take(&mut usage.possible_receivers);
            let outer_termination = usage.take_receiver_termination();
            let outer_dead = std::mem::replace(&mut usage.receiver_dead, false);
            let outer_closure_variables = std::mem::take(&mut usage.closure_variables);
            let outer_capture_invocations =
                std::mem::take(&mut usage.closure_capture_invocations);
            let outer_by_ref_bodies = std::mem::take(&mut usage.closure_by_ref_bodies);
            let outer_active_captures = std::mem::take(&mut usage.active_capture_refs);
            let outer_written_captures = std::mem::take(&mut usage.written_capture_refs);
            let outer_declared_globals = std::mem::take(&mut usage.declared_globals);
            usage.active_capture_refs = capture_refs.iter().cloned().collect();
            scan_params(params, None, usage);
            usage.receiver_classes = captured_receivers;
            usage.callable_depth += 1;
            if let Some(name) = variadic { usage.callable_names.write(name); }
            let outer_returns_callable = std::mem::replace(
                &mut usage.returns_callable,
                return_type.as_ref().is_some_and(crate::parser::ast::TypeExpr::declares_callable),
            );
            scan_program(body, usage);
            usage.callable_depth = usage.callable_depth.saturating_sub(1);
            let written_captures = std::mem::replace(
                &mut usage.written_capture_refs,
                outer_written_captures,
            );
            usage.active_capture_refs = outer_active_captures;
            if !capture_refs.is_empty() {
                let capture_effects: HashMap<String, Option<String>> = capture_refs
                    .iter()
                    .filter(|name| written_captures.contains(*name))
                    .map(|name| (name.clone(), usage.receiver_classes.get(name).cloned()))
                    .collect();
                usage.closure_capture_effects.insert(expr.span, capture_effects);
            }
            usage.returns_callable = outer_returns_callable;
            usage.throw_scopes = outer_throws;
            usage.jump_scopes = outer_jumps;
            usage.finally_scopes = outer_finally;
            usage.closure_global_effects = outer_closures;
            usage.array_literal_vars = outer_array_literals;
            usage.possible_receivers = outer_possible_receivers;
            usage.declared_globals = outer_declared_globals;
            usage.receiver_terminated = outer_termination.0;
            usage.receiver_exited = outer_termination.1;
            usage.receiver_dead = outer_dead;
            usage.closure_variables = outer_closure_variables;
            usage.closure_capture_invocations = outer_capture_invocations;
            usage.closure_by_ref_bodies = outer_by_ref_bodies;
            if let Some(outer) = &mut outer {
                usage.callable_names.propagate_capture_calls(outer, captures);
            }
            leave_callable_scope(usage, outer);
            leave_receiver_scope(usage, outer_receivers);
        }
        ExprKind::NamedArg { value, .. } => scan_expr(value, usage),
        ExprKind::StaticMethodCall {
            receiver,
            method,
            args,
        } => {
            if method.eq_ignore_ascii_case("__construct") {
                scan_constructor_callbacks(usage, receiver, args);
            }
            // An alias may hide the Closure class before name resolution.
            if (method.eq_ignore_ascii_case("fromCallable") || method == crate::parser::ast::DYNAMIC_CALLABLE_FACTORY) && !args.is_empty()
                && !args.first().is_some_and(|arg| record_callback_slot_with_invocation(usage, arg, false, false))
            {
                usage.callable_names.unknown_call();
            }
            if let crate::parser::ast::StaticReceiver::Named(name) = receiver {
                let class = name.as_canonical();
                record_class_name(usage, name);
                record_behavioral_class_name(usage, name);
                // `Closure::fromCallable('f')` invokes what it names, like `call_user_func`; one
                // whose argument this walk cannot read is a dynamic call.
                if php_symbol_key(&class) == "closure" && (php_symbol_key(method) == "fromcallable"
                    || method == crate::parser::ast::DYNAMIC_CALLABLE_FACTORY) {
                    let read = args.iter().fold(false, |seen, arg| {
                        record_literal_callable_with_invocation(usage, arg, false) || seen
                    });
                    if !read && !args.is_empty() {
                        usage.dynamic_function_call = true;
                    }
                }
            }
            record_static_method(usage, receiver, method);
            for arg in args {
                scan_expr(arg, usage);
            }
            let receiver_classes = static_receiver_classes(usage, receiver);
            if method_may_retain_ref_on_throw(usage, &receiver_classes, method, args) {
                note_may_throw(usage);
            }
            invalidate_method_by_ref_args(usage, &receiver_classes, method, args);
            note_may_throw(usage);
            invalidate_method_globals(usage, &receiver_classes, method);
            let assignments = method_throw_assignments(usage, &receiver_classes, method);
            let always_throws = !receiver_classes.is_empty()
                && method_lookup_keys(usage, &receiver_classes, method)
                    .iter()
                    .any(|key| usage.class_method_always_throws.contains(key));
            if always_throws {
                if !usage.receiver_dead && !usage.receiver_terminated {
                    apply_global_assignments(usage, &assignments);
                    note_may_throw(usage);
                    usage.terminate_receiver(false);
                }
            } else {
                note_may_throw_with_assignments(usage, &assignments);
            }
        }
        // The head of the constructed type is the class this construction keeps alive; its
        // type arguments name classes of their own and are recorded the same way.
        ExprKind::NewGeneric { class_type, args } => {
            scan_constructor_callbacks(usage, &crate::parser::ast::StaticReceiver::Generic(class_type.clone()), args);
            for name in class_type.named_classes() {
                record_class_name(usage, name);
                record_behavioral_construction_key(usage, receiver_class_key(usage, name));
            }
            for arg in args {
                scan_expr(arg, usage);
            }
            let constructor_classes: Vec<String> = class_type
                .named_classes()
                .iter()
                .map(|name| receiver_class_key(usage, name))
                .collect();
            let may_throw = class_type
                .named_classes()
                .iter()
                .any(|name| construction_may_throw(usage, &receiver_class_key(usage, name), !args.is_empty()));
            if may_throw && method_may_retain_ref_on_throw(usage, &constructor_classes, "__construct", args) {
                note_may_throw(usage);
            }
            invalidate_method_by_ref_args(usage, &constructor_classes, "__construct", args);
            if may_throw {
                note_may_throw(usage);
            }
            invalidate_method_globals(usage, &constructor_classes, "__construct");
            if may_throw {
                let assignments =
                    method_throw_assignments(usage, &constructor_classes, "__construct");
                note_may_throw_with_assignments(usage, &assignments);
            }
        }
        ExprKind::NewObject { class_name, args } => {
            record_class_name(usage, class_name);
            record_behavioral_construction_key(usage, receiver_class_key(usage, class_name));
            scan_constructor_callbacks(usage, &crate::parser::ast::StaticReceiver::Named(class_name.clone()), args);
            for arg in args {
                scan_expr(arg, usage);
            }
            let class_key = receiver_class_key(usage, class_name);
            let constructor_classes = vec![class_key.clone()];
            let may_throw = construction_may_throw(usage, &class_key, !args.is_empty());
            if may_throw && method_may_retain_ref_on_throw(usage, &constructor_classes, "__construct", args) {
                note_may_throw(usage);
            }
            invalidate_method_by_ref_args(usage, &constructor_classes, "__construct", args);
            if may_throw {
                note_may_throw(usage);
            }
            invalidate_method_globals(usage, &constructor_classes, "__construct");
            if may_throw {
                let assignments =
                    method_throw_assignments(usage, &constructor_classes, "__construct");
                note_may_throw_with_assignments(usage, &assignments);
            }
        }
        ExprKind::NewScopedObject { receiver, args } => {
            for class in static_receiver_classes(usage, receiver) {
                record_behavioral_construction_key(usage, class);
            }
            scan_constructor_callbacks(usage, receiver, args);
            let receivers = static_receiver_classes(usage, receiver);
            for arg in args {
                scan_expr(arg, usage);
            }
            let may_throw = receivers.is_empty()
                || receivers
                    .iter()
                    .any(|class| construction_may_throw(usage, class, !args.is_empty()));
            if may_throw && method_may_retain_ref_on_throw(usage, &receivers, "__construct", args) {
                note_may_throw(usage);
            }
            invalidate_method_by_ref_args(usage, &receivers, "__construct", args);
            if may_throw {
                note_may_throw(usage);
            }
            invalidate_method_globals(usage, &receivers, "__construct");
            if may_throw {
                let assignments = method_throw_assignments(usage, &receivers, "__construct");
                note_may_throw_with_assignments(usage, &assignments);
            }
        }
        ExprKind::NewDynamic { name_expr, args } => {
            usage.constructs_dynamic_class = true;
            usage.ffi_introspects = true;
            usage.callable_names.unknown_call();
            scan_expr(name_expr, usage);
            for arg in args {
                scan_expr(arg, usage);
            }
            note_may_throw(usage);
            invalidate_unknown_callable_globals(usage);
            note_may_throw(usage);
        }
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => {
            usage.constructs_dynamic_class = true;
            usage.ffi_introspects = true;
            usage.callable_names.unknown_call();
            scan_expr(class_name, usage);
            for arg in args {
                scan_expr(arg, usage);
            }
            note_may_throw(usage);
            invalidate_unknown_callable_globals(usage);
            note_may_throw(usage);
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => scan_expr(object, usage),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            scan_expr(object, usage);
            scan_expr(property, usage);
        }
        ExprKind::MethodCall {
            object,
            method,
            args,
        } => {
            if method.eq_ignore_ascii_case("__construct") { usage.callable_names.unknown_call(); }
            // The pruner still roots every class that declares the method; the scan also
            // records the correlated receiver pair for stub attribution.
            record_receiver_method(usage, object, method);
            record_method(usage, method);
            let receiver_classes = receiver_classes_for_expr(usage, object);
            scan_expr(object, usage);
            for arg in args {
                scan_expr(arg, usage);
            }
            apply_method_call_effects(usage, method, args, &receiver_classes);
        }
        ExprKind::NullsafeMethodCall {
            object,
            method,
            args,
        } => {
            if method.eq_ignore_ascii_case("__construct") { usage.callable_names.unknown_call(); }
            record_receiver_method(usage, object, method);
            record_method(usage, method);
            let receiver_classes = receiver_classes_for_expr(usage, object);
            scan_expr(object, usage);
            if usage.receiver_terminated && !usage.receiver_dead {
                for arg in args {
                    scan_expr_dead(arg, usage);
                }
                return;
            }
            // A null receiver short-circuits the method and its arguments. Scan that path from
            // the post-receiver bindings and merge it with the path that calls the method, so
            // argument assignments cannot overwrite facts on the skipped path.
            let after_object = usage.receiver_classes.clone();
            let after_closures = usage.capture_closure_state();
            for arg in args {
                scan_expr(arg, usage);
            }
            apply_method_call_effects(usage, method, args, &receiver_classes);
            let (terminated, exited) = usage.take_receiver_termination();
            let call_state = std::mem::take(&mut usage.receiver_classes);
            let call_branch = ReceiverBranch {
                state: call_state.clone(),
                terminated,
                exited,
                closures: usage.capture_closure_state(),
            };
            let null_branch = ReceiverBranch {
                state: after_object.clone(),
                terminated: false,
                exited: false,
                closures: after_closures,
            };
            merge_receiver_outcomes(usage, after_object.clone(), vec![null_branch, call_branch]);
            if !usage.receiver_terminated && !usage.receiver_dead && !terminated {
                // The call path may run an argument write while the null path preserves the
                // incoming receiver; keep both as candidates for the continuation's calls.
                let mut names: HashSet<&String> =
                    after_object.keys().chain(call_state.keys()).collect();
                names.retain(|name| after_object.get(*name) != call_state.get(*name));
                for name in names {
                    let entry = usage.possible_receivers.entry(name.clone()).or_default();
                    if let Some(class) = after_object.get(name) {
                        entry.insert(class.clone());
                    }
                    if let Some(class) = call_state.get(name) {
                        entry.insert(class.clone());
                    }
                }
            }
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            // `$obj?->$m()` keeps its own node, where `$obj->$m()` desugars to `call_user_func`.
            // Only the nullsafe spelling reaches here, so the hazard is armed at both places or
            // at neither.
            if !record_literal_callable(usage, method) {
                usage.dynamic_function_call = true;
                usage.callable_names.unknown_call();
            }
            scan_expr(object, usage);
            if usage.receiver_terminated && !usage.receiver_dead {
                scan_expr_dead(method, usage);
                for arg in args {
                    scan_expr_dead(arg, usage);
                }
                return;
            }
            let after_object = usage.receiver_classes.clone();
            let after_closures = usage.capture_closure_state();
            scan_expr(method, usage);
            for arg in args {
                scan_expr(arg, usage);
            }
            note_may_throw(usage);
            let (terminated, exited) = usage.take_receiver_termination();
            let call_state = std::mem::take(&mut usage.receiver_classes);
            let call_branch = ReceiverBranch {
                state: call_state.clone(),
                terminated,
                exited,
                closures: usage.capture_closure_state(),
            };
            let null_branch = ReceiverBranch {
                state: after_object.clone(),
                terminated: false,
                exited: false,
                closures: after_closures,
            };
            merge_receiver_outcomes(usage, after_object.clone(), vec![null_branch, call_branch]);
            if !usage.receiver_terminated && !usage.receiver_dead && !terminated {
                let mut names: HashSet<&String> =
                    after_object.keys().chain(call_state.keys()).collect();
                names.retain(|name| after_object.get(*name) != call_state.get(*name));
                for name in names {
                    let entry = usage.possible_receivers.entry(name.clone()).or_default();
                    if let Some(class) = after_object.get(name) {
                        entry.insert(class.clone());
                    }
                    if let Some(class) = call_state.get(name) {
                        entry.insert(class.clone());
                    }
                }
            }
        }
        ExprKind::BufferNew { len, .. } => scan_expr(len, usage),
        ExprKind::Yield { key, value } => {
            usage.uses_yield = true;
            if let Some(key) = key {
                scan_expr(key, usage);
            }
            if let Some(value) = value {
                scan_expr(value, usage);
            }
        }
        ExprKind::Variable(name) => {
            // A name repeats far more often than it first appears, and `collect` runs
            // five times per compile, so check membership before paying for the clone.
            if !usage.variables.contains(name.as_str()) {
                usage.variables.insert(name.clone());
            }
        }
        ExprKind::StringLiteral(text) => {
            if let Some(text) = crate::names::literal_symbol_name(text) {
                let key = php_symbol_key(text.trim_start_matches('\\'));
                usage.literals.insert(key.clone());
                usage.referenced_literals.insert(key);
            }
        }
        ExprKind::ClassConstant { receiver, .. }
        | ExprKind::StaticPropertyAccess { receiver, .. }
        | ExprKind::ScopedConstantAccess { receiver, .. } => {
            if let crate::parser::ast::StaticReceiver::Named(name) = receiver {
                record_class_name(usage, name);
            }
        }
        ExprKind::ConstRef(name) => {
            usage.constants.insert(
                name.as_canonical()
                    .trim_start_matches('\\')
                    .to_string(),
            );
        }
        ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::This
        | ExprKind::MagicConstant(_) => {}
        ExprKind::PreIncrement(name)
        | ExprKind::PostIncrement(name)
        | ExprKind::PreDecrement(name)
        | ExprKind::PostDecrement(name) => {
            usage.callable_names.write(name);
            usage.storage_variables.insert(name.clone());
        }
        ExprKind::ObjectClassName { object } => scan_expr(object, usage),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::ast::Program;

    /// Parses one tagged fixture without resolution or optimization passes.
    fn parse(source: &str) -> Program {
        let tokens = crate::lexer::tokenize(source).expect("fixture must tokenize");
        crate::parser::parse(&tokens).expect("fixture must parse")
    }

    /// Literal XML handlers retain their bodies without activating unrelated native bridges.
    #[test]
    fn literal_xml_handlers_do_not_activate_tokenizer() {
        let program = parse(include_str!("../../scripts/ci/fixtures/ios-xml-link/main.php"));
        assert!(!crate::tokenizer_prelude::program_uses_surface(&program));
        assert!(!collect(&program).dynamic_function_call);

        let observing = parse("<?php xml_set_character_data_handler($parser, function () { echo $_ENV['PATH']; });");
        assert!(!crate::tokenizer_prelude::program_uses_surface(&observing));
        assert!(crate::web_prelude::program_observes_environment(&observing));

        let opaque = parse("<?php xml_set_character_data_handler($parser, $callback);");
        assert!(crate::tokenizer_prelude::program_uses_surface(&opaque));
        assert!(crate::web_prelude::program_observes_environment(&opaque));
    }

    /// A known callback cannot hide an opaque callback slot or a dynamic method target.
    #[test]
    fn literal_callback_slots_preserve_opaque_siblings() {
        for source in [
            "<?php xml_set_element_handler($parser, function () {}, $callback);",
            "<?php xml_set_element_handler($parser, $callback, function () {});",
            "<?php xml_set_element_handler($parser, 'start_handler', $callback);",
            "<?php xml_set_element_handler($parser, function () {}, ...$handlers);",
            "<?php xml_set_element_handler(parser: $parser, start_handler: function () {}, end_handler: $callback);",
            "<?php xml_set_character_data_handler($parser, function () use ($callback) { $callback(); });",
            "<?php call_user_func($callback, function () { return 1; });",
            "<?php $object->$method(function () { return 1; });",
            "<?php $object?->$method(function () { return 1; });",
        ] {
            let program = parse(source);
            assert!(collect(&program).dynamic_function_call, "{source}");
            assert!(crate::tokenizer_prelude::program_uses_surface(&program), "{source}");
        }
        let usage = collect(&parse("<?php eval('call_user_func($callback, function () {});');"));
        assert!(usage.introspects);
    }

    /// Disabled XML handlers and known callback slots retain precise symbol references.
    #[test]
    fn literal_callback_slots_keep_disabled_xml_handlers_precise() {
        for source in [
            "<?php xml_set_element_handler($parser, function () {}, null);",
            "<?php xml_set_element_handler($parser, null, function () {});",
            "<?php xml_set_character_data_handler($parser, null);",
            "<?php call_user_func(function ($value) {}, $unknownData);",
            "<?php usort($array, function ($a, $b) { return 0; });",
        ] {
            let program = parse(source);
            assert!(!collect(&program).dynamic_function_call, "{source}");
            assert!(!crate::tokenizer_prelude::program_uses_surface(&program), "{source}");
        }
        let usage = collect(&parse("<?php xml_set_element_handler($parser, 'start_handler', 'end_handler');"));
        assert!(usage.references("start_handler"));
        assert!(usage.references("end_handler"));
    }

    /// Autoload registration preserves the complete prelude without implying a callback invoke.
    #[test]
    fn autoload_registration_preserves_introspection_without_callback_demand() {
        for source in [
            "<?php spl_autoload_register();",
            "<?php spl_autoload_register(function ($class) { require __DIR__ . '/' . $class . '.php'; });",
            "<?php spl_autoload_register('loader');",
        ] {
            let program = parse(source);
            let usage = collect(&program);
            assert!(usage.introspects, "{source}");
            assert!(!usage.dynamic_function_call, "{source}");
            assert!(!crate::web_prelude::program_observes_environment(&program), "{source}");
        }
        let import = parse("<?php use function spl_autoload_register as reg;");
        assert!(!crate::web_prelude::program_observes_environment(&import));
        let observer = parse("<?php spl_autoload_register(function () { echo $_ENV['PATH']; });");
        assert!(crate::web_prelude::program_observes_environment(&observer));
    }

    /// Removing an autoload hook does not invoke or dynamically discover the supplied callable.
    #[test]
    fn autoload_unregistration_does_not_invoke_callbacks() {
        for source in [
            "<?php spl_autoload_unregister('loader');",
            "<?php spl_autoload_unregister($callback);",
            "<?php use function spl_autoload_unregister as unreg;",
        ] {
            let program = parse(source);
            let usage = collect(&program);
            assert!(!usage.introspects, "{source}");
            assert!(!usage.dynamic_function_call, "{source}");
            assert!(!crate::tokenizer_prelude::program_uses_surface(&program), "{source}");
            assert!(!crate::web_prelude::program_observes_environment(&program), "{source}");
        }
    }

    /// A literal eval contributes the names and literals of its source and is not introspection.
    #[test]
    fn literal_eval_is_collected_as_inline_code() {
        let usage = collect(&parse(
            "<?php eval('throw new DomainException(\"x\"); echo imagecreate(1, 1);');",
        ));
        assert!(!usage.introspects);
        assert!(!usage.scanning_eval_fragment);
        assert!(usage.classes.contains("domainexception"));
        assert!(usage.references("imagecreate"));
    }

    /// A runtime-sourced eval, an unparsable literal, and a runtime include inside a literal
    /// fragment are all introspection: nothing the walk can read names what they reach.
    #[test]
    fn opaque_evals_remain_introspection() {
        for source in [
            "<?php eval($argv[1]);",
            "<?php eval('not php at all');",
            "<?php eval('include \"part.php\";');",
        ] {
            let usage = collect(&parse(source));
            assert!(usage.introspects, "{source}");
            assert!(!usage.scanning_eval_fragment, "{source}");
        }
    }

    /// A computed call inside a literal fragment is introspection: the interpreter resolves it
    /// against whatever was registered, with no literal fallback roots to lean on.
    #[test]
    fn literal_eval_dynamic_call_is_introspection() {
        let usage = collect(&parse("<?php eval('$f = \"strlen\"; echo $f(\"x\");');"));
        assert!(usage.introspects);
        assert!(usage.dynamic_function_call);
    }

    /// A computed call outside the fragment stays a plain dynamic call even when a literal eval
    /// is present, so the fragment scan does not retroactively reclassify inline code.
    #[test]
    fn inline_dynamic_call_beside_a_literal_eval_stays_a_dynamic_call() {
        let usage = collect(&parse("<?php $f = $argv[1]; $f(); eval('echo 1;');"));
        assert!(!usage.introspects);
        assert!(usage.dynamic_function_call);
    }

    /// A computed call inside the fragment is introspection even when inline code already made
    /// one: the fragment is judged on its own calls, not on the flags it inherited.
    #[test]
    fn literal_eval_dynamic_call_after_an_inline_one_is_still_introspection() {
        let usage = collect(&parse(
            "<?php $f = 'strlen'; $f('x'); eval('$p = $argv[1]; echo $p($argv[2]) ? \"yes\" : \"no\";');",
        ));
        assert!(usage.introspects);
        assert!(usage.dynamic_function_call);
    }

    /// An array callable with an opaque receiver, `Closure::fromCallable` with a computed
    /// argument, and a runtime include expression are introspection inside a fragment, while
    /// the fully literal pair stays a plain reference.
    #[test]
    fn literal_eval_opaque_callables_and_include_values_are_introspection() {
        for source in [
            "<?php eval('class F {} $c = $argv[1]; $a = $c::fromArray([1]); echo count($a);');",
            "<?php eval('echo call_user_func([$argv[1], \"fromArray\"], [1]);');",
            "<?php eval('$c = Closure::fromCallable($argv[1]); echo $c();');",
            "<?php eval('$result = require \"part.php\"; echo $result;');",
        ] {
            let usage = collect(&parse(source));
            assert!(usage.introspects, "{source}");
        }
        let usage = collect(&parse("<?php eval('echo call_user_func([\"SplFixedArray\", \"fromArray\"], [1]);');"));
        assert!(!usage.introspects);
        assert!(usage.classes.contains("splfixedarray"));
        let usage = collect(&parse("<?php $o = new SplStack(); call_user_func([$o, 'push'], 1);"));
        assert!(!usage.introspects);
    }

    /// A function the fragment declares is recorded by name, so a builtin of that name stays
    /// registered for the interpreter to refuse the duplicate.
    #[test]
    fn literal_eval_declared_functions_are_recorded() {
        let usage = collect(&parse("<?php eval('function strlen(string $s): int { return 1; }');"));
        assert!(usage.references("strlen"));
        assert!(!usage.introspects);
    }

    /// A class, interface, trait or enum the fragment declares is recorded by name for the same
    /// reason, without turning the fragment into introspection.
    #[test]
    fn literal_eval_declared_class_likes_are_recorded() {
        let usage = collect(&parse(
            "<?php eval('class SplStack {} interface DateTimeInterface {} trait Fiber {} enum Generator {}');",
        ));
        for name in ["splstack", "datetimeinterface", "fiber", "generator"] {
            assert!(usage.classes.contains(name), "{name}");
        }
        assert!(!usage.introspects);
        let usage = collect(&parse("<?php eval('interface Child extends DateTimeInterface {}');"));
        assert!(usage.classes.contains("datetimeinterface"));
        assert!(!usage.introspects);
    }
}
