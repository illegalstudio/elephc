//! Purpose:
//! Defines the checker state and public type-checking surface for the compiler pipeline.
//! Owns cross-phase metadata including environments, declarations, warnings, FFI, classes, and required libraries.
//!
//! Called from:
//! - `crate::check()`
//!
//! Key details:
//! - Checker state is populated in ordered phases; later passes assume schemas, builtins, and signatures are complete.

mod binding_decision_ambiguity;
mod builtin_enums;
mod builtin_interfaces;
pub mod core_attributes;
mod builtin_iterators;
mod builtin_json;
pub use elephc_resolver::builtin_spl_classes;
#[cfg(test)]
mod builtin_spl_classes_oracle_tests;
mod builtin_spl_classes_patch;
pub use builtin_spl_classes_patch::patch_builtin_spl_storage_signatures;
pub mod builtin_class_gate;
mod builtin_spl_exceptions;
/// Shared builtin SPL parent edges for checker injection and exception-flow analysis.
pub use elephc_core::ast_probe::type_expr_declares_callable;
/// builtin_stdclass
pub mod builtin_stdclass;
mod builtin_types;
mod builtin_user_filter;
pub use elephc_builtins::checker_builtins as builtins;
use builtins::catalog;
use builtins::reject_array_at_string_param;
use builtins::contextual_callback_arg_positions;
use builtins::language_constructs;
mod callables;
pub mod clone_override_storage;
pub mod scope_dynamic_storage;
mod driver;
mod element_values;
mod integer_locals;
mod typed_scalar_locals;
mod extern_decl;
mod functions;
mod generic_bounds;
mod generic_method;
mod generic_new;
mod generic_variance;
mod inference;
pub mod constant_cycles;
mod loop_storage;
mod loop_flow;
mod finally_flow;
mod function_names;
mod loop_backedges;
mod method_pass;
mod override_returns;
mod member_receivers;
mod local_values;
mod binding_flow;
mod mixed_storage_scan;
mod numeric_regions;
mod packed_counter;
mod promotable_arrays;
mod array_layout_changes;
pub mod null_probe;
mod schema;
mod stmt_check;
mod type_compat;
/// yield_validation
pub mod yield_validation;

use std::collections::{BTreeSet, HashMap, HashSet};

use elephc_codegen_support::platform::Target;
use elephc_core::errors::{CompileError, CompileWarning};
use elephc_chopper::syntax::parser::ast::{
    CallableTarget, Expr, ExprKind, Program, Stmt, StaticReceiver, TypeExpr, Visibility,
};
use elephc_chopper::syntax::span::Span;
use crate::{
    collect_attribute_args, collect_attribute_names, CheckResult, ClassInfo, EnumInfo,
    ExternClassInfo, ExternFunctionSig, FunctionSig, InterfaceInfo, PackedClassInfo, PhpType,
    ThrowAccessInfo, TypeEnv,
};

pub use inference::{infer_expr_type_syntactic, infer_return_type_syntactic};
pub use loop_storage::{loop_assigned_local_names, loop_null_assigned_local_names};
pub use inference::closure_body_uses_this;
pub use builtin_types::InterfaceDeclInfo;
pub use schema::normalize_signature_default_receivers;
pub use schema::{deferred_default_error, normalize_lexical_callable_default};
use builtin_types::validate_magic_method_contracts;
use schema::propagate_abstract_return_types;


pub use elephc_core::fn_decl::FnDecl;
pub use elephc_core::value_model::single_object_class_name;


impl elephc_resolver::checker_access::CheckerAccess for Checker {
    fn target(&self) -> &Target { &self.target }
    fn fn_decls(&self) -> &std::collections::HashMap<String, FnDecl> { &self.fn_decls }
    fn functions(&self) -> &std::collections::HashMap<String, FunctionSig> { &self.functions }
    fn constants(&self) -> &std::collections::HashMap<String, PhpType> { &self.constants }
    fn strict_types(&self) -> bool { self.strict_types }
    fn classes(&self) -> &std::collections::HashMap<String, ClassInfo> { &self.classes }
    fn current_class(&self) -> &Option<String> { &self.current_class }
    fn active_ref_params(&self) -> &std::collections::HashSet<String> { &self.active_ref_params }
    fn active_globals(&self) -> &std::collections::HashSet<String> { &self.active_globals }
    fn active_statics(&self) -> &std::collections::HashSet<String> { &self.active_statics }
    fn eval_barrier_active(&self) -> bool { self.eval_barrier_active }
    fn warnings(&self) -> &Vec<CompileWarning> { &self.warnings }
    fn reference_property_promotions(&self) -> &std::collections::HashSet<(String, String)> { &self.reference_property_promotions }
    fn boxed_ref_aliased_locals(&self) -> &std::collections::HashSet<String> { &self.boxed_ref_aliased_locals }
    fn local_parameter_names(&self) -> &std::collections::HashSet<String> { &self.local_parameter_names }
    fn boxed_parameter_locals(&self) -> &std::collections::HashSet<String> { &self.boxed_parameter_locals }
    fn array_push_value_is_local(&self, value: &Expr, env: &TypeEnv) -> bool { self.array_push_value_is_local(value, env) }
    fn ensure_pointer_type(&self, ty: &PhpType, span: Span, context: &str) -> Result<(), CompileError> { self.ensure_pointer_type(ty, span, context) }
    fn ensure_word_pointer_value(&self, ty: &PhpType, span: Span) -> Result<(), CompileError> { self.ensure_word_pointer_value(ty, span) }
    fn infer_closure_type_with_param_hints(&mut self, params: &[(String, Option<TypeExpr>, Option<Expr>, bool)], variadic: &Option<String>, variadic_by_ref: bool, variadic_type: &Option<TypeExpr>, return_type: &Option<TypeExpr>, body: &[Stmt], captures: &[String], capture_refs: &[String], expr: &Expr, env: &TypeEnv, param_hints: &[PhpType]) -> Result<PhpType, CompileError> { self.infer_closure_type_with_param_hints(params, variadic, variadic_by_ref, variadic_type, return_type, body, captures, capture_refs, expr, env, param_hints) }
    fn infer_type(&mut self, expr: &Expr, env: &TypeEnv) -> Result<PhpType, CompileError> { self.infer_type(expr, env) }
    fn initial_function_param_types(&mut self, name: &str, decl: &FnDecl) -> Result<Vec<(String, PhpType)>, CompileError> { self.initial_function_param_types(name, decl) }
    fn local_has_non_builtin_reference_alias(&self, expr: &Expr) -> bool { self.local_has_non_builtin_reference_alias(expr) }
    fn local_has_prior_array_capture(&self, expr: &Expr) -> bool { self.local_has_prior_array_capture(expr) }
    fn normalize_pointer_target_type(&self, target_type: &str) -> Option<String> { self.normalize_pointer_target_type(target_type) }
    fn normalize_union_type(&self, members: Vec<PhpType>) -> PhpType { self.normalize_union_type(members) }
    fn object_type_implements_interface(&self, type_name: &str, interface_name: &str) -> bool { self.object_type_implements_interface(type_name, interface_name) }
    fn record_array_push_parent_storage(&mut self, receiver: &Expr, call_span: Span, env: &TypeEnv) { self.record_array_push_parent_storage(receiver, call_span, env) }
    fn record_scalar_guard_arg_site(&mut self, span: Span) { self.record_scalar_guard_arg_site(span) }
    fn resolve_closure_signature_with_param_hints(&mut self, params: &[(String, Option<TypeExpr>, Option<Expr>, bool)], variadic: &Option<String>, variadic_by_ref: bool, variadic_type: &Option<TypeExpr>, return_type: &Option<TypeExpr>, body: &[Stmt], captures: &[String], by_ref_return: bool, span: Span, env: &TypeEnv, param_hints: &[PhpType]) -> Result<FunctionSig, CompileError> { self.resolve_closure_signature_with_param_hints(params, variadic, variadic_by_ref, variadic_type, return_type, body, captures, by_ref_return, span, env, param_hints) }
    fn resolve_expr_callable_sig(&mut self, expr: &Expr, env: &TypeEnv) -> Result<Option<FunctionSig>, CompileError> { self.resolve_expr_callable_sig(expr, env) }
    fn resolve_first_class_callable_sig(&mut self, target: &CallableTarget, span: Span, env: &TypeEnv) -> Result<FunctionSig, CompileError> { self.resolve_first_class_callable_sig(target, span, env) }
    fn specialize_first_class_callable_target(&mut self, target: &CallableTarget, args: &[Expr], span: Span, env: &TypeEnv) -> Result<FunctionSig, CompileError> { self.specialize_first_class_callable_target(target, args, span, env) }
    fn resolve_function_signature(&mut self, name: &str, decl: &FnDecl, param_types: Vec<(String, PhpType)>) -> Result<PhpType, CompileError> { self.resolve_function_signature(name, decl, param_types) }
    fn record_array_push_reference_place(&mut self, receiver: &Expr, env: &TypeEnv) -> Result<bool, CompileError> { self.record_array_push_reference_place(receiver, env) }
    fn local_has_ref_assign_alias(&self, expr: &Expr) -> bool { self.local_has_ref_assign_alias(expr) }
    fn infer_runtime_iterated_call_arg_types(&mut self, expr: &Expr, env: &TypeEnv) -> Result<(PhpType, PhpType), CompileError> { self.infer_runtime_iterated_call_arg_types(expr, env) }
    fn canonical_function_name_folded(&self, name: &str) -> Option<String> { self.canonical_function_name_folded(name) }
    fn array_push_runtime_spread_supported(&mut self, receiver: &Expr, receiver_ty: &PhpType, env: &TypeEnv) -> Result<bool, CompileError> { self.array_push_runtime_spread_supported(receiver, receiver_ty, env) }
    fn record_clone_override_destination(&mut self, object_ty: &PhpType) { self.clone_override_destinations.record(object_ty) }
    fn can_access_member( &self, declaring_class: &str, visibility: &Visibility, ) -> bool { self.can_access_member(declaring_class, visibility) }
    fn canonical_extern_function_name_folded(&self, name: &str) -> Option<String> { self.canonical_extern_function_name_folded(name) }
    fn check_builtin( &mut self, name: &str, args: &[Expr], span: elephc_chopper::syntax::span::Span, env: &TypeEnv, ) -> Result<Option<PhpType>, CompileError> { self.check_builtin(name, args, span, env) }
    fn check_extern_function_call( &mut self, name: &str, args: &[Expr], span: elephc_chopper::syntax::span::Span, env: &TypeEnv, ) -> Result<PhpType, CompileError> { self.check_extern_function_call(name, args, span, env) }
    fn check_function_call( &mut self, name: &str, args: &[Expr], span: elephc_chopper::syntax::span::Span, caller_env: &TypeEnv, ) -> Result<PhpType, CompileError> { self.check_function_call(name, args, span, caller_env) }
    fn check_known_callable_call( &mut self, sig: &FunctionSig, args: &[Expr], span: elephc_chopper::syntax::span::Span, caller_env: &TypeEnv, callee_desc: &str, ) -> Result<PhpType, CompileError> { self.check_known_callable_call(sig, args, span, caller_env, callee_desc) }
    fn check_known_callable_call_by_value( &mut self, sig: &FunctionSig, args: &[Expr], span: elephc_chopper::syntax::span::Span, caller_env: &TypeEnv, callee_desc: &str, ) -> Result<PhpType, CompileError> { self.check_known_callable_call_by_value(sig, args, span, caller_env, callee_desc) }
    fn descriptor_call_has_traversable_spread( &mut self, args: &[Expr], env: &TypeEnv, ) -> Result<bool, CompileError> { self.descriptor_call_has_traversable_spread(args, env) }
    fn ensure_function_variant_group_signature( &mut self, name: &str, span: elephc_chopper::syntax::span::Span, ) -> Result<(), CompileError> { self.ensure_function_variant_group_signature(name, span) }
    fn expr_call_complex_callee_needs_runtime_capture(&self, callee: &Expr) -> bool { self.expr_call_complex_callee_needs_runtime_capture(callee) }
    fn failed_callback_body_errors( &self, error: &CompileError, ) -> Option<CompileError> { self.failed_callback_body_errors(error) }
    fn first_class_prelude_strict_adapter_signature( &self, target: &CallableTarget, sig: &FunctionSig, ) -> Option<FunctionSig> { self.first_class_prelude_strict_adapter_signature(target, sig) }
    fn guarded_local_storage_type(&self, arg: &Expr, env: &TypeEnv) -> Option<&PhpType> { self.guarded_local_storage_type(arg, env) }
    fn infer_contextual_first_class_builtin_call( &mut self, target: &CallableTarget, args: &[Expr], span: Span, env: &TypeEnv, ) -> Result<Option<PhpType>, CompileError> { self.infer_contextual_first_class_builtin_call(target, args, span, env) }
    fn infer_descriptor_call_arg_type( &mut self, expr: &Expr, env: &TypeEnv, ) -> Result<PhpType, CompileError> { self.infer_descriptor_call_arg_type(expr, env) }
    fn infer_method_call_on_class_type( &mut self, class_name: &str, method: &str, args: &[Expr], expr: &Expr, env: &TypeEnv, ) -> Result<PhpType, CompileError> { self.infer_method_call_on_class_type(class_name, method, args, expr, env) }
    fn infer_method_call_on_class_type_allowing_by_ref_spread( &mut self, class_name: &str, method: &str, args: &[Expr], expr: &Expr, env: &TypeEnv, ) -> Result<PhpType, CompileError> { self.infer_method_call_on_class_type_allowing_by_ref_spread(class_name, method, args, expr, env) }
    fn infer_null_probe_operand( &mut self, expr: &Expr, env: &TypeEnv, ) -> Result<PhpType, CompileError> { self.infer_null_probe_operand(expr, env) }
    fn infer_static_method_call_type( &mut self, receiver: &StaticReceiver, method: &str, args: &[Expr], expr: &Expr, env: &TypeEnv, ) -> Result<PhpType, CompileError> { self.infer_static_method_call_type(receiver, method, args, expr, env) }
    fn infer_static_method_call_type_allowing_by_ref_spread( &mut self, receiver: &StaticReceiver, method: &str, args: &[Expr], expr: &Expr, env: &TypeEnv, ) -> Result<PhpType, CompileError> { self.infer_static_method_call_type_allowing_by_ref_spread(receiver, method, args, expr, env) }
    fn invokable_class_for_type(&self, ty: &PhpType) -> Option<String> { self.invokable_class_for_type(ty) }
    fn prelude_strict_adapter_signature( &self, function: Option<&str>, owner: Option<&str>, callee_desc: Option<&str>, sig: &FunctionSig, ) -> Option<FunctionSig> { self.prelude_strict_adapter_signature(function, owner, callee_desc, sig) }
    fn promote_descriptor_variadic_container( &mut self, name: &str, ) -> Result<(), CompileError> { self.promote_descriptor_variadic_container(name) }
    fn record_member_receiver_type(&mut self, span: Span, ty: &PhpType) { self.record_member_receiver_type(span, ty) }
    fn record_unresolved_callee_argument_aliases(&mut self, args: &[Expr]) { self.record_unresolved_callee_argument_aliases(args) }
    fn require_compatible_arg_type( &self, expected: &PhpType, actual: &PhpType, span: elephc_chopper::syntax::span::Span, context: &str, ) -> Result<(), CompileError> { self.require_compatible_arg_type(expected, actual, span, context) }
    fn require_first_class_callable_builtin_libraries(&mut self, name: &str) { self.require_first_class_callable_builtin_libraries(name) }
    fn resolve_closure_return_type( &mut self, body: &[Stmt], return_type: &Option<TypeExpr>, span: Span, env: &TypeEnv, ) -> Result<(PhpType, bool), CompileError> { self.resolve_closure_return_type(body, return_type, span, env) }
    fn resolve_declared_param_type_hint( &self, type_expr: &TypeExpr, span: elephc_chopper::syntax::span::Span, context: &str, ) -> Result<PhpType, CompileError> { self.resolve_declared_param_type_hint(type_expr, span, context) }
    fn rewalk_marked_callable_target( &mut self, name: &str, args: &[Expr], span: elephc_chopper::syntax::span::Span, caller_env: &TypeEnv, ) -> Result<(), CompileError> { self.rewalk_marked_callable_target(name, args, span, caller_env) }
    fn rewalk_marked_function_from_initial_params( &mut self, name: &str, list_value_ty: &PhpType, ) -> Result<(), CompileError> { self.rewalk_marked_function_from_initial_params(name, list_value_ty) }
    fn specialize_first_class_callable_target_for_descriptor_call( &mut self, target: &CallableTarget, args: &[Expr], span: elephc_chopper::syntax::span::Span, env: &TypeEnv, ) -> Result<FunctionSig, CompileError> { self.specialize_first_class_callable_target_for_descriptor_call(target, args, span, env) }
    fn type_accepts(&self, expected: &PhpType, actual: &PhpType) -> bool { self.type_accepts(expected, actual) }
    fn union_single_object_class(&self, obj_ty: &PhpType) -> Option<String> { self.union_single_object_class(obj_ty) }
    fn validate_resolved_declared_default_type( &mut self, expected_ty: &PhpType, default_expr: Option<&Expr>, span: elephc_chopper::syntax::span::Span, context: &str, ) -> Result<(), CompileError> { self.validate_resolved_declared_default_type(expected_ty, default_expr, span, context) }
    fn set_strict_types(&mut self, value: bool) -> bool { std::mem::replace(&mut self.strict_types, value) }
    fn set_internal_callback_binding(&mut self, value: bool) -> bool { std::mem::replace(&mut self.internal_callback_binding, value) }
    fn with_callback_binding(&mut self, internal: bool, f: &mut dyn FnMut(&mut dyn elephc_resolver::checker_access::CheckerAccess) -> Result<PhpType, CompileError>) -> Result<PhpType, CompileError> {
        let outer_strict = std::mem::replace(&mut self.strict_types, false);
        let outer_binding = if internal { Some(std::mem::replace(&mut self.internal_callback_binding, true)) } else { None };
        let result = f(self);
        self.strict_types = outer_strict;
        if let Some(outer) = outer_binding { self.internal_callback_binding = outer; }
        result
    }
    fn null_probe_env(&mut self, arg: &Expr, env: &TypeEnv) -> Option<TypeEnv> { null_probe::null_probe_env(self, arg, env) }
    fn record_property_unset_destination(&mut self, object_ty: &PhpType, property: Option<&str>) { clone_override_storage::record_property_unset_destination(self, object_ty, property) }
    fn mutation_targets_scope_dynamic_name(&self, class_name: &str, property: &str) -> bool { scope_dynamic_storage::mutation_targets_scope_dynamic_name(self, class_name, property) }
    fn record_scope_dynamic_mutation(&mut self, class_name: &str, property: &str, magic_method: &str) { scope_dynamic_storage::record_scope_dynamic_mutation(self, class_name, property, magic_method) }
    fn constants_mut(&mut self) -> &mut std::collections::HashMap<String, PhpType> { &mut self.constants }
    fn warnings_mut(&mut self) -> &mut Vec<CompileWarning> { &mut self.warnings }
    fn reference_property_promotions_mut(&mut self) -> &mut std::collections::HashSet<(String, String)> { &mut self.reference_property_promotions }
    fn callable_sigs(&self) -> &std::collections::HashMap<String, elephc_core::builtin_semantics::FunctionSig> { &self.callable_sigs }
    fn function_variant_groups_mut(&mut self) -> &mut std::collections::HashMap<String, Vec<String>> { &mut self.function_variant_groups }
    fn functions_called_directly_mut(&mut self) -> &mut std::collections::HashSet<String> { &mut self.functions_called_directly }
    fn closure_return_types_mut(&mut self) -> &mut std::collections::HashMap<String, PhpType> { &mut self.closure_return_types }
    fn closure_param_hints_mut(&mut self) -> &mut std::collections::HashMap<elephc_chopper::syntax::span::Span, Vec<PhpType>> { &mut self.closure_param_hints }
    fn callable_sigs_mut(&mut self) -> &mut std::collections::HashMap<String, elephc_core::builtin_semantics::FunctionSig> { &mut self.callable_sigs }
    fn callable_param_names_mut(&mut self) -> &mut std::collections::HashSet<String> { &mut self.callable_param_names }
    fn callable_array_targets_mut(&mut self) -> &mut std::collections::HashMap<String, elephc_chopper::syntax::parser::ast::CallableTarget> { &mut self.callable_array_targets }
    fn first_class_callable_targets_mut(&mut self) -> &mut std::collections::HashMap<String, elephc_chopper::syntax::parser::ast::CallableTarget> { &mut self.first_class_callable_targets }
    fn first_class_builtin_call_types_mut(&mut self) -> &mut std::collections::HashMap<elephc_chopper::syntax::span::Span, PhpType> { &mut self.first_class_builtin_call_types }
}

pub struct Checker {
    /// Target platform for codegen (affects ABI, sizes, and platform checks).
    /// Full compilation target. `platform` drives OS constants; `apple_variant`
    /// distinguishes iOS from macOS, which share every one of those constants but
    /// not their sandbox rules.
    pub target: Target,
    /// User-defined function declarations, keyed by canonical name.
    pub fn_decls: HashMap<String, FnDecl>,
    /// Groups of function variant names that share the same logical function
    /// (used for overload resolution and `function_exists()`).
    pub function_variant_groups: HashMap<String, Vec<String>>,
    /// Immutable declared-contract failures cached independently from recursive placeholders.
    pub failed_variant_contracts: HashMap<String, CompileError>,
    /// Signatures whose body and return validation completed, rather than mere placeholders.
    pub completed_function_signatures: HashSet<String>,
    /// Body errors of each function's latest failed walk, cleared when the body is walked again.
    pub failed_function_body_errors: HashMap<String, Vec<CompileError>>,
    /// Failed untyped-parameter functions the final top-level pass walks again at their next
    /// direct call, with the argument types that call settles on.
    pub rewalk_failed_body_at_next_call: HashSet<String>,
    /// While a failed body is walked again, the completed callees with an inferred return
    /// already refreshed from the settled property types; `None` outside such a walk.
    pub refreshed_inferred_callees: Option<HashSet<String>>,
    /// Canonical function signatures indexed by fully-qualified name.
    pub functions: HashMap<String, FunctionSig>,
    function_name_indices: function_names::FunctionNameIndices,
    /// Functions whose body is currently being checked.
    ///
    /// Recursive calls may use their provisional signature, but must not re-specialize the same
    /// declaration while it is in flight.
    pub resolving_functions: HashSet<String>,
    /// Functions a real call site invoked with an argument list.
    ///
    /// Membership in `functions` cannot answer this: a first-class callable reference (`h(...)`)
    /// resolves a function's signature without passing it anything, so it inserts an entry while
    /// leaving every untyped parameter on the `Int` placeholder. That is the same situation as a
    /// function no call site touched at all, and both need the pass-through return widening
    /// (issue #576).
    pub functions_called_directly: HashSet<String>,
    /// Top-level constant types indexed by canonical name.
    pub constants: HashMap<String, PhpType>,
    /// Tracks the return type of closures assigned to variables, keyed by variable name.
    pub closure_return_types: HashMap<String, PhpType>,
    /// Contextual parameter types inferred for inline array-callback closures, keyed by span.
    pub closure_param_hints: HashMap<Span, Vec<PhpType>>,
    /// Closures whose body reads its by-value variadic collector as an exact `array`. Installed
    /// before the walk by `callables::keyed_closure_tail`.
    pub keyed_variadic_closures: HashSet<Span>,
    /// Every closure literal with a by-value variadic collector this walk has met.
    pub variadic_closures: HashSet<Span>,
    /// Whether some call through a callable value may pass string keys.
    pub callable_value_may_receive_names: bool,
    /// Tracks known callable signatures for variables holding first-class callables,
    /// keyed by variable name.
    pub callable_sigs: HashMap<String, FunctionSig>,
    /// Tracks source-declared callable parameters in the active function body.
    pub callable_param_names: HashSet<String>,
    /// Tracks callable signatures inferred for user-function callable parameters,
    /// keyed by (function_name, param_name).
    pub callable_param_sigs: HashMap<(String, String), FunctionSig>,
    /// Free-function names (PHP case-folded keys) spelled outside a direct call: string
    /// literals, literal callable arguments and first-class callables. Such a function can be
    /// invoked by a path the call-site scan does not see, so the callbacks it receives are
    /// not exhaustively known (see `Checker::record_callable_param_sig`).
    pub indirect_function_names: HashSet<String>,
    /// Set when interpreted code (`eval`, a runtime `include`, Reflection) can call any
    /// function with any callback.
    pub callbacks_reach_from_unseen_code: bool,
    /// Callable-parameter records seeded from a declared `callable(...)` contract rather than
    /// from a call site; the first call site replaces them.
    pub callable_param_declared_origin: HashSet<(String, String)>,
    /// Counts the callable-parameter records written, so a binding step can tell whether
    /// it recorded anything.
    pub callable_param_record_events: u64,
    /// Function names written as string literals where a declared `callable` keeps the
    /// string. Runtime string dispatch must reach each of them, including builtins it would
    /// not resolve from an arbitrary runtime name.
    pub declared_callable_names: std::collections::BTreeSet<String>,
    /// Whether the statement currently being checked was written in a file that opened with
    /// `declare(strict_types=1)`.
    ///
    /// PHP scopes the directive to the file containing the *call site*, so this is installed
    /// from `Stmt::strict_types` by `check_stmt` and restored afterwards. It is `false` outside
    /// any statement check, which keeps class/constant/default-value checking on PHP's coercive
    /// rules — the behaviour elephc had before the directive was honoured.
    pub strict_types: bool,
    /// Whether a direct call on one known concrete class may keep an undefined method and
    /// lower it to PHP's runtime `Error` instead of failing compilation.
    ///
    /// Union/interface dispatch stays strict: every member must provide the method for the
    /// closed-world vtable to be sound.
    pub allow_undefined_method_calls: bool,
    /// Whether the checker is validating arguments synthesized by an internal callback site.
    /// These expressions describe engine-provided values, not caller-owned lvalues, so they
    /// must not publish reference aliases or boxed write-back metadata.
    pub internal_callback_binding: bool,
    /// Tracks which undeclared function parameters have already had their type
    /// adopted from a real call site, keyed by (function_name, param_index). The
    /// first such call adopts the actual argument type; later disagreeing calls
    /// widen the parameter to `Mixed` (so e.g. a parameter called with both an int
    /// and a string is `Mixed`, not collapsed to one type).
    pub param_specialization_seen: HashSet<(String, usize)>,
    /// Widest untyped variadic container required by calls that reached a function while its own
    /// body was being walked, keyed by function name. `resolve_function_signature` joins it.
    pub in_flight_variadic_tails: HashMap<String, PhpType>,
    /// Functions whose bodies call each function, keyed by callee. A re-specialization that
    /// changes the callee's return walks them again.
    pub function_return_readers: HashMap<String, BTreeSet<String>>,
    /// Functions that read a return which changed while their own body was being walked.
    pub stale_in_flight_return_readers: HashSet<String>,
    /// Direct subclasses of every class, keyed by parent name, plus the `classes.len()` it was
    /// built for. Rebuilt whenever a class is registered, so it never answers for a stale table.
    ///
    /// `class_and_descendants` answers subclass queries from it (the late-bound `new static`
    /// target validation), which used to walk the parent chain from every registered class.
    pub class_children_index: Option<(usize, HashMap<String, Vec<String>>)>,
    /// The classes whose method table dispatches each `(implementing class, method key,
    /// is_static)` to that implementation, plus the `classes.len()` it was built for.
    ///
    /// Every method body's inferred return is copied to those classes after the body is
    /// checked. That used to scan the whole class table once per method body (methods ×
    /// classes per pass). Implementation maps are only written while classes are registered,
    /// which also changes the table's size, so the length is a sound staleness check.
    pub method_impl_users_index: Option<(usize, HashMap<(String, String, bool), Vec<String>>)>,
    /// The classes sharing each `(property, declaring class)` slot, plus the `classes.len()` it
    /// was built for; the same staleness rule as `method_impl_users_index`. A constructor
    /// argument retypes that slot in every class sharing it, which used to scan the whole class
    /// table per argument of every `new`.
    pub property_sharers_index: Option<(usize, HashMap<(String, String), Vec<String>>)>,
    /// Untyped interface positions whose implementation uses a stable boxed ABI.
    pub interface_method_boxed_params: HashSet<(String, usize)>,
    /// Every generic instantiation a call site asked for, as (template name, type arguments).
    ///
    /// The checker instantiates into `fn_decls`/`functions` so the CALL type-checks, but
    /// lowering walks the AST, not the checker's tables. The pipeline therefore reads this
    /// list, splices a real declaration per entry into the program, and re-checks — repeating
    /// until no new entry appears, since an instantiated body may itself call a template.
    /// Deduplicated by instantiated name, so the fixpoint terminates for any program without
    /// polymorphic recursion.
    pub requested_instantiations: Vec<(String, elephc_resolver::generics::Bindings)>,
    /// Typed clones the direct calls of this check redirected to, deduplicated by clone name.
    pub requested_promotable_clones: Vec<elephc_resolver::generics::promotable_clones::PromotableCloneRequest>,
    /// (enclosing function, call site) -> the instantiated function that call resolved to.
    ///
    /// Lowering cannot re-derive this: picking the instantiation needs the argument TYPES, and
    /// `lower_args_with_signature` needs the signature before it lowers the arguments. So the
    /// checker's answer is carried across, the way `builtin_call_types` already is.
    ///
    /// The ENCLOSING FUNCTION is half the key, and it has to be. One source position inside a
    /// generic template is reached once per instantiation of that template, and legitimately
    /// resolves differently each time: `twice<T>() { return identity($value); }` calls
    /// `identity<int>` from `twice<int>` and `identity<string>` from `twice<string>`, at the
    /// same line and column. Keying on `Span` alone collapsed those two into one and made the
    /// second call invoke the first's function.
    ///
    /// The scope half is `current_loop_storage_scope` (`#main`, a function's name,
    /// `Class::method`, or a closure's nested scope), which lowering spells the same way and
    /// `generics::site_scope` rebuilds for the AST rename passes. All three generic site maps
    /// use it.
    ///
    /// `Span` still carries no file identity, so two calls at the same position inside
    /// same-named functions in two included files remain indistinguishable. That residue is a
    /// hard error rather than a silent miscompile — see `instantiate_generic_call`.
    pub generic_call_sites: HashMap<(String, Span), String>,
    /// The generic class templates, for inferring type arguments at `new Box(5)`.
    ///
    /// Empty on every path that does not run `generics::monomorphize`, which makes those paths
    /// behave exactly as they did before this feature: a bare `new Box(…)` on a template is an
    /// unknown class, as it was.
    pub class_templates: Vec<elephc_resolver::generics::classes::TemplateSignature>,
    /// Every generic METHOD the program declares, by (class key, method key).
    ///
    /// Rebuilt each fixpoint round, because a template rides along when its class is
    /// instantiated: `Box<int>` gets `map<U>` from `Box<T>`.
    pub method_templates: std::collections::HashMap<
        (String, String),
        elephc_resolver::generics::methods::MethodTemplate,
    >,
    /// The method instantiations this round asked for, as (class key, method key, arguments).
    pub requested_method_instantiations:
        Vec<((String, String), elephc_resolver::generics::Bindings)>,
    /// (enclosing body scope, call site) -> the instantiated method name that site selected.
    pub generic_method_sites: std::collections::HashMap<
        (String, elephc_chopper::syntax::span::Span),
        std::collections::BTreeSet<String>,
    >,
    /// Every generic CLASS instantiation a `new` asked for, as (template key, type arguments).
    ///
    /// The mirror of `requested_instantiations` for classes. `generics::classes` splices one
    /// declaration per entry on the next round.
    pub requested_class_instantiations: Vec<(String, elephc_resolver::generics::Bindings)>,
    /// (enclosing body scope, `new` site) -> the instantiated class that construction resolved to.
    ///
    /// The ENCLOSING BODY is half the key for the same reason it is in `generic_call_sites`:
    /// one position inside a generic function is reached once per instantiation of it, and
    /// legitimately means a different class each time. `function wrap<T>(T $v) { new Box($v); }`
    /// builds a `Box<int>` from `wrap<int>` and a `Box<string>` from `wrap<string>`, at one line
    /// and column. The bodies are DIFFERENT AST nodes after splicing — a clone keeps its source
    /// spans — so the span alone was never enough to tell them apart.
    ///
    /// The consumer is not lowering but `generics::classes`, which rewrites the AST node in
    /// place; once it has, the program names the instantiated class outright and every later
    /// pass — reachability included — sees an ordinary construction with nothing to re-derive.
    ///
    /// The value is a SET because the key still cannot separate everything: a `Span` carries no
    /// file identity, so two same-named functions in two included files collide. That residue
    /// is a compile error naming both classes, not a choice between them.
    pub generic_new_sites: HashMap<(String, Span), std::collections::BTreeSet<String>>,
    /// Tracks callable signatures inferred for user-function callable returns.
    pub callable_return_sigs: HashMap<String, FunctionSig>,
    /// Tracks callable element signatures inferred for user-function array returns.
    pub callable_array_return_sigs: HashMap<String, FunctionSig>,
    /// Tracks capture payloads for closures assigned to variables, keyed by variable name.
    /// Each entry is (capture_name, capture_type, is_by_ref).
    pub callable_captures: HashMap<String, Vec<(String, PhpType, bool)>>,
    /// Array types a closure's BODY widened on its `use (&$x)` captures, recorded by closure
    /// inference and drained into the enclosing scope at the next statement. PHP aliases the
    /// capture, so a body write is observable outside — including for an inline closure
    /// argument, which no assignment exists to drain it from.
    pub byref_capture_writeback: HashMap<String, PhpType>,
    /// Tracks callable-array targets assigned to variables, keyed by variable name.
    pub callable_array_targets: HashMap<String, CallableTarget>,
    /// Identifies the assignment that produced each callable-array target fact.
    pub callable_array_target_versions: HashMap<String, u64>,
    /// Monotonic source for callable-array target assignment identities.
    pub next_callable_array_target_version: u64,
    /// Tracks first-class callable targets assigned to variables, keyed by variable name.
    pub first_class_callable_targets: HashMap<String, CallableTarget>,
    /// Tracks `ReflectionClass` locals whose reflected class is statically known.
    pub reflection_class_targets: HashMap<String, String>,
    /// Interface definitions collected during the first pass, keyed by canonical name.
    pub interfaces: HashMap<String, InterfaceInfo>,
    /// Class definitions collected during the first pass, keyed by canonical name.
    pub classes: HashMap<String, ClassInfo>,
    /// Canonical class names declared in the program, available for forward references
    /// before the full class definitions are available.
    pub declared_classes: HashSet<String>,
    /// Canonical names of the classes declared by compiler-generated statements (an injected
    /// prelude, `SourceMode::Internal`). Together with the builtins that have no source span,
    /// these are the classes `ClassInfo::is_internal` marks as elephc's own.
    pub internal_class_decls: HashSet<String>,
    /// Enum definitions collected during the first pass, keyed by canonical name.
    pub enums: HashMap<String, EnumInfo>,
    /// Canonical interface names declared in the program, available for forward references
    /// before the full interface definitions are available.
    pub declared_interfaces: HashSet<String>,
    /// Canonical trait names declared in the program, available for reflection
    /// and class-like metadata probes that accept traits.
    pub declared_traits: HashSet<String>,
    /// Reflection-visible method signatures declared directly on each trait.
    pub declared_trait_methods: HashMap<String, HashMap<String, FunctionSig>>,
    /// Reflection-visible class constant names declared directly on each trait.
    pub declared_trait_constants: HashMap<String, HashSet<String>>,
    /// Properties imported from traits, distinguished from directly declared class defaults.
    pub trait_imported_properties: HashMap<String, HashSet<String>>,
    /// Classes whose own flattened constructor was imported from a trait.
    pub trait_imported_constructors: HashSet<String>,
    /// Abstract methods each trait-using class owes to its traits, by class name
    /// ([`schema::collect_trait_method_requirements`]).
    pub trait_method_requirements: HashMap<String, schema::TraitMethodRequirements>,
    /// The first abstract trait binding failure of each class beside an abstract `as final`
    /// import ([`crate::traits::final_abstract_import_overrides`]).
    pub final_abstract_binding_failures: crate::traits::FinalAbstractBindingFailures,
    /// Own property order and trait-collision defaults of classes that use traits.
    pub trait_property_origins: schema::TraitPropertyOrigins,
    /// Name of the class currently being type-checked (used for `$this` resolution).
    pub current_class: Option<String>,
    /// Name of the current method being type-checked, when inside a class body.
    pub current_method: Option<String>,
    /// Name of the top-level function whose body is currently being type-checked
    /// (saved/restored around each `resolve_function_signature` body walk, so
    /// nested resolution of a called function tracks the innermost body). Used
    /// by prelude friend channels to identify compiler-owned procedural
    /// aliases, which have no class context.
    pub current_function: Option<String>,
    /// Whether the current method being type-checked is static.
    pub current_method_is_static: bool,
    /// Whether the function/method/closure body currently being checked returns by
    /// reference (`function &f()`). A `return $obj->prop` in such a body promotes the
    /// property to a reference property (see `reference_property_promotions`).
    pub current_by_ref_return: bool,
    /// Whether the body currently being checked declares a `callable` return type. A string
    /// literal it returns names a function the runtime callable dispatch must know, like a
    /// literal bound to a declared `callable` parameter (see `declared_callable_names`).
    pub current_return_declares_callable: bool,
    /// Nesting depth of closure bodies currently being type-checked. A non-zero
    /// depth means `$this` is allowed even outside a class method: such a
    /// closure can be bound to an object later via `Closure::bind` / `bindTo`.
    pub closure_depth: usize,
    /// Extern function declarations (e.g. `extern "C" { function foo(): void; }`).
    pub extern_functions: HashMap<String, ExternFunctionSig>,
    /// Extern class (C struct) declarations keyed by canonical name.
    pub extern_classes: HashMap<String, ExternClassInfo>,
    /// Packed layout-only records (`packed class`), keyed by canonical name.
    pub packed_classes: HashMap<String, PackedClassInfo>,
    /// Canonical names of every packed or extern record declared in the program.
    ///
    /// This predeclaration set lets `ptr<T>` fields name their own record or a record whose
    /// layout has not been built yet, without making duplicate detection treat each record as
    /// colliding with itself.
    pub declared_native_records: HashSet<String>,
    /// Extern global variable declarations, keyed by variable name.
    pub extern_globals: HashMap<String, PhpType>,
    /// Libraries required by `#[link]` attributes on extern blocks, in link order.
    pub required_libraries: Vec<String>,
    /// Subset of `required_libraries` whose bridge runtime a call site may reach.
    pub runtime_bridge_libraries: Vec<String>,
    /// Libraries a builtin named as a callable value requires (see `CheckResult`).
    pub callable_builtin_libraries: Vec<String>,
    /// Best-known top-level variable types visible to `global` statements in the
    /// current file scope.
    pub top_level_env: TypeEnv,
    /// Names that are by-ref parameters in the current function/closure scope.
    pub active_ref_params: HashSet<String>,
    /// Active incoming by-reference parameters and captures whose storage is owned outside this frame.
    ///
    /// `active_ref_params` additionally accumulates local `=&` targets while checking the body,
    /// so it cannot distinguish external storage from a frame-owned alias. This subset follows
    /// the incoming binding until `unset()` detaches the local name from the external cell.
    pub active_external_ref_bindings: HashSet<String>,
    /// Names introduced via `global` declarations in the current local scope.
    pub active_globals: HashSet<String>,
    /// Names ANY function-like body in the program declares `global`, collected once before the
    /// first walk from `crate::global_decls` — the same walk EIR lowering uses for
    /// `all_global_var_names`.
    ///
    /// `active_globals` cannot answer this question: it is per-body, and it is EMPTY at top level,
    /// which is exactly where a `global $a;` elsewhere aliases the top-level local's storage. See
    /// [`Checker::top_level_binding_is_program_global`].
    pub program_global_names: HashSet<String>,
    /// Names introduced via `static` declarations in the current local scope.
    pub active_statics: HashSet<String>,
    /// Names bound as `foreach` loop keys in the current function/closure scope.
    /// A foreach key is a boxed `Mixed` cell at runtime (`Op::IterCurrentKey`)
    /// even when the checker types it as `Int`/`Str` from the source array, so an
    /// `$dst[$k] = $v` write under such a key must defer the indexed-vs-hash
    /// decision to `Op::ArraySetMixedKey` (destination `Array(Mixed)`) instead of
    /// promoting to `AssocArray` like a statically-known string key would. Mirrors
    /// the lowering's `foreach_int_key_locals` lifetime (per function, not popped).
    pub foreach_key_locals: HashSet<String>,
    /// Locals whose checked type is a proof of what their cell holds, with that type.
    ///
    /// An ordinary assigned local is not one: `$t = null; if ($c) { $t = "s"; }` reads `string`
    /// afterwards while the cell can still hold the `null`. Two bindings are recorded here:
    /// the key and by-value value variables of an array `foreach` being checked, which hold an
    /// element of the source, and a local whose guard exits on every other path
    /// (`if (!is_bool($v)) { throw … }`), whose runtime tag the guard tested. An entry ends at
    /// the first store to the name, and a loop binding also at the end of its loop;
    /// `element_values` reads it to decide whether a boxed read may be projected.
    pub proven_local_views: HashMap<String, PhpType>,
    /// Locals of the body being checked whose every store is integer arithmetic.
    ///
    /// Found by `integer_locals::find` when the body is entered. A read of one holds an `int`,
    /// the float an overflowing add, subtract or multiply promoted it to, or `null` before its
    /// first store, even where its checked type had to widen to `mixed`.
    pub integer_valued_locals: HashSet<String>,
    /// Locals of the body being checked declared with a type other than exactly `int`, found by
    /// `integer_locals::converting_typed_locals` when the body is entered.
    pub converting_typed_locals: HashSet<String>,
    /// Names whose proof ended inside each conditional body being checked, innermost last.
    ///
    /// A body that may not run is a proof scope (`Checker::begin_proof_scope`): a proof it
    /// adds must not reach its sibling bodies or the code after it, while a proof it ends is
    /// gone for every enclosing scope as well.
    pub proof_scope_invalidations: Vec<HashSet<String>>,
    /// The proofs the body checked last held where it ended, `None` when it cannot fall through.
    ///
    /// The statement that owns the body takes it right after the check to join the bodies that
    /// reach the code after it (`Checker::record_joined_body_proofs`).
    pub body_exit_proofs: Option<HashMap<String, PhpType>>,
    /// The counter of the innermost `for` loop whose writes stay on packed storage, with the
    /// `local_conditional_depth` its body runs at.
    ///
    /// Packed storage has no keys — slot `n` IS key `n` — so a write past the logical end has
    /// to zero-fill the gap, and php would instead have promoted the array to a hash. The
    /// checker therefore refuses packed storage for a write it cannot bound against the
    /// array's length (see `array_key_contiguity_is_unproven`), EXCEPT for the one shape it
    /// can bound: a `for ($i = 0; …; $i++)` counter, written unconditionally in that loop's
    /// body, into an array that is still empty. There `$i` is 0 at the first write and grows
    /// one at a time with the array, so no gap is reachable.
    ///
    /// The depth is what makes "unconditionally" checkable: the loop body runs one conditional
    /// scope deeper than the `for` statement, and an `if` inside adds another, so a write at any
    /// greater depth may be skipped and is not covered. `Some` only ever names a loop whose body
    /// also has no `continue` to skip the write with, and no second write to the counter.
    pub packed_loop_counter: Option<packed_counter::PackedLoopCounter>,
    /// Whether the active local statement stream has crossed an `eval()` call.
    ///
    /// Once set, unknown local reads are treated as dynamic `Mixed` values because
    /// eval fragments can create caller-scope variables at runtime.
    pub eval_barrier_active: bool,
    /// Whether any checked `eval()` can select an AOT callable through the runtime registry.
    ///
    /// Function resolution can encounter eval while the selected function itself is still in
    /// flight, so the driver repeats the idempotent variadic-container promotion after all free
    /// functions have signatures.
    pub eval_native_callables_reachable: bool,
    /// Types recorded for `return <expr>;` statements at the moment each one was checked,
    /// keyed by the statement node's address in the AST plus its span.
    ///
    /// `collect_return_infos` runs *after* a body has been checked and re-infers every return
    /// against the body's FINAL environment. Without this side channel a flow-sensitive fact
    /// that only holds on part of the body — a property narrowing established halfway down —
    /// would be applied to returns that execute before it, silently accepting a nullable
    /// return. The address key is exact because both passes borrow the same immutable AST; the
    /// span is carried alongside so a recycled address can never be mistaken for a hit.
    pub flow_typed_returns: HashMap<usize, (Span, PhpType)>,
    /// Whether the statements being checked belong to the top-level (global) scope rather than a
    /// function, method, or closure body. `with_local_storage_context` clears it for every local
    /// scope, so `null_probe` only records deferred roots for the scope whose environment
    /// actually becomes `CheckResult::global_env`.
    pub null_probe_scope_is_top_level: bool,
    /// Never-declared variables named by a null probe (`isset`/`empty`/`unset`/`??`) at top level,
    /// with the span to blame if the tolerance turns out to be unjustified.
    ///
    /// PHP answers these probes without an `Undefined variable` warning, but EIR lowering can only
    /// represent the storage when the variable stays `null` for the whole scope: main's local
    /// types come from `global_env`, so a name that is *also* assigned somewhere at top level ends
    /// up with that assigned type and its slot is read before any store. `check_top_level_program`
    /// therefore defers the decision to the end of the pass, where `global_env` is authoritative.
    pub pending_null_probe_roots: Vec<(String, Span)>,
    /// Nesting depth of null-probe operand inference (`isset`/`empty`/`unset` arguments and the
    /// left operand of `??`).
    ///
    /// Inside a probe, reaching through a `null` base is legal PHP — `isset($n['k'])` and
    /// `$n->p ?? $d` answer `false`/`$d` for a null `$n` instead of faulting — so index and
    /// property access on `PhpType::Void` yield `Void` rather than a diagnostic. Outside a probe
    /// those accesses keep their errors.
    pub null_probe_depth: usize,
    /// Active break/continue target depth in the current function or closure body.
    pub break_continue_depth: usize,
    /// Control-flow exits owned by the current function-like frame's active loops.
    loop_flow_frames: Vec<loop_flow::LoopFlowFrame>,
    /// Every loop-relevant event of the current body in source-check order (variable reads and
    /// accepted `?int &$v` bindings); loop frames merge the slice captured while their stabilizer
    /// walked the loop (`loop_flow::merge_loop_pre_scan_events`).
    pub loop_event_log: Vec<loop_flow::LoopEvent>,
    /// Argument spans of the `?int &$v` bindings already accepted in the current body. The
    /// argument expression of a by-reference call is not a value read of the promoted slot, so
    /// `loop_flow::loop_read_precedes_call` ignores it.
    pub tagged_ref_call_arg_spans: HashSet<Span>,
    /// Shared callable exception summaries for source-order try/catch flow.
    exception_analysis: Option<elephc_optimize::CheckerExceptionAnalysis>,
    /// Function exits waiting for the active try statements' finally blocks.
    finally_flow_frames: Vec<finally_flow::FinallyFlowFrame>,
    /// Actual RHS types observed while validating finally, keyed by body scope and source node.
    finally_assigned_value_types: HashMap<(String, usize), (Span, PhpType)>,
    /// Stacks of break/continue depths at each enclosing `finally` block boundary,
    /// used to restore correct depth when branching through `finally`.
    pub finally_break_continue_bases: Vec<usize>,
    /// Stable function-like scope key used to disambiguate identical loop spans.
    pub current_loop_storage_scope: String,
    /// Warnings raised during type checking (e.g. `#[\Deprecated]` call sites).
    /// Merged with AST-only warnings from `collect_warnings` before being returned
    /// in `CheckResult`.
    pub warnings: Vec<elephc_core::errors::CompileWarning>,
    /// `(class, property)` pairs for regular properties that had a reference taken
    /// (`$x = &$obj->prop`, by-reference return of `$obj->prop`). Recorded while
    /// checking bodies and applied to `classes` after checking so every access lowers
    /// through the property's ref-cell. See `apply_reference_property_promotions`.
    pub reference_property_promotions: HashSet<(String, String)>,
    /// Parent links for classes whose `ClassInfo` is still being built.
    ///
    /// Override validation runs while the child class is not yet registered in `classes`, so a
    /// covariant return such as `?SimpleXMLIterator` would otherwise look unrelated to
    /// `?SimpleXMLElement`. The hint keeps ancestry answerable during that window.
    pub pending_class_parents: HashMap<String, String>,
    /// Every declared class's (and enum's) parent and directly implemented interfaces, from the
    /// declarations, while class schemas are being built.
    ///
    /// Covariance checks run in the class-build walk, which is name-ordered: when
    /// `EnumDef::make(): EnumNode` overrides `ScalarDef::make(): Scalar`, `EnumNode` may not be
    /// built yet, and without its declared ancestry it looked unrelated to `Scalar`. Cleared
    /// once every class is built, after which `classes` answers.
    pub declared_class_ancestry: HashMap<String, (Option<String>, Vec<String>)>,
    /// Physical instance slots refined during the current method fixed-point pass.
    /// A first constructor integer initialization may replay a placeholder from an older pass.
    pub method_property_refinements: Option<HashSet<(String, usize)>>,
    /// Untyped properties that a by-reference call argument needs in boxed `Mixed` storage.
    ///
    /// PHP treats an untyped property as `mixed`; elephc infers a narrow storage type from its
    /// default. Passing it to an untyped by-reference parameter would otherwise write a boxed
    /// temporary back into that narrow slot. Recorded while checking and applied to `classes`
    /// before lowering by `apply_reference_property_promotions`.
    pub reference_property_storage_widenings: HashSet<(String, String)>,
    /// Static properties that already have a reference alias, keyed to the statement that
    /// created it. A later target-direction `Class::$property =& $local` cannot detach that
    /// alias, so it is refused; re-checking the same statement is allowed.
    pub static_reference_sources: HashMap<String, Span>,
    /// Classes a two-argument `clone()` in this program can hand an override array to.
    ///
    /// Recorded by the `clone` builtin's check hook, and applied to `classes` after checking by
    /// `clone_override_storage::widen_clone_override_property_storage`: a PHP untyped property is
    /// `mixed`, so a slot an override can reach must carry runtime-shaped storage rather than the
    /// narrow type its default happened to infer.
    pub clone_override_destinations: clone_override_storage::CloneOverrideDestinations,
    /// Receivers of dynamic-name property writes, whose untyped slots are widened to `mixed`.
    pub dynamic_property_write_destinations: clone_override_storage::DynamicPropertyWriteDestinations,
    /// Fixed untyped property slots that a reachable `unset()` may remove.
    ///
    /// Applied after body checking so the physical slot and every inherited view use boxed
    /// `Mixed` storage, which can safely represent the post-unset null value.
    pub property_unset_destinations: clone_override_storage::PropertyUnsetDestinations,
    /// Classes where a reachable mutation in this program can create a dynamic property.
    ///
    /// Recorded by the property-write and `unset` checks, and applied to `classes` after checking
    /// by `scope_dynamic_storage::reserve_scope_dynamic_property_storage`: a runtime name can miss
    /// every declared slot, while a strict ancestor's private name becomes a distinct dynamic
    /// property outside its declaring scope. Both need per-instance hash storage.
    pub scope_dynamic_mutation_targets: scope_dynamic_storage::ScopeDynamicMutationTargets,
    /// Exact `(class, property)` names an ordinary PHP 8.5 write creates on a class without
    /// `#[\AllowDynamicProperties]`. A later read of that name must type-check because the
    /// per-instance hash holds it, even though no declared slot exists. Entries keep the
    /// receiver class the site named; the read query accepts its ancestors and descendants.
    pub dynamic_property_creations: std::collections::BTreeSet<(String, String)>,
    /// Statically-decided access violations that must lower to a catchable
    /// `Error` throw instead of a compile-time error, keyed by source span.
    ///
    /// Record through `record_throw_access_site`, which refuses a span that cannot identify
    /// one: lowering looks entries up by the span of the node it is lowering, so a key shared
    /// by many nodes makes all of them throw. See that method for why the preludes make this
    /// reachable rather than theoretical.
    pub throw_access_sites: HashMap<(String, Span), ThrowAccessInfo>,
    /// Authoritative result type of each checked builtin call, keyed by call span.
    /// EIR lowering consumes this instead of reimplementing builtin return inference.
    pub builtin_call_types: HashMap<Span, PhpType>,
    /// Closure literals whose checked source bodies contain yield, keyed by source identity.
    pub closure_generator_spans: HashSet<Span>,
    /// Native property reference plans retain checker facts across opaque argument effects.
    pub array_push_property_plans: HashMap<(String, Span), crate::ArrayPushPropertyPlan>,
    /// Receiver types observed at member uses, with conflicting checker visits disabled.
    pub member_receiver_types: HashMap<(String, Span), Option<PhpType>>,
    /// Exact element proofs at declared-array appends; conflicting visits retain no proof.
    pub array_append_element_types: HashMap<(String, Span), Option<PhpType>>,
    /// Scalar views of values written as container elements, agreed by every authoritative
    /// visit to one scoped expression; see `element_values`.
    pub element_value_views: crate::ElementValueViews,
    /// Integer reads agreed by every authoritative flow visit to one scoped local use.
    pub local_value_read_types: crate::LocalValueReadTypes,
    /// Named-function contexts and body scopes queried without their local branch guards.
    pub member_receiver_analysis_scopes: Vec<(Option<String>, String)>,
    /// Caller locals converted to canonical boxed storage by a validated by-reference call.
    /// Scoped call sites keep recursive signature checking from changing another body's env.
    pub boxed_reference_outputs: HashMap<(String, Span), HashMap<String, PhpType>>,
    /// Per scoped call site: how each declared-type local passed by reference is bound, as
    /// (through a boxed writeback cell, by its direct typed address). Both in one call cannot
    /// alias, so `record_boxed_reference_output` rejects that combination.
    pub declared_reference_bindings: HashMap<(String, Span), HashMap<String, (bool, bool)>>,
    /// Argument sites where the checker authorized widening an ordinary local to a Mixed cell.
    /// EIR lowering consumes this instead of inferring permission from a broad builtin signature.
    pub boxed_reference_promotion_sites: HashMap<(String, Span), HashSet<String>>,
    /// Result types for builtin calls reached through a FIRST-CLASS CALLABLE variable.
    ///
    /// Kept apart from `builtin_call_types` because that map is keyed by the span of whatever
    /// call the checker was inferring, and for `call_user_func($f, …)` that is the OUTER call.
    /// Lowering resolves `$f` statically and would otherwise read the outer call's `Mixed` as
    /// the inner builtin's result — the exact span collision that made a `bool`-returning
    /// builtin's raw result get dereferenced as a pointer. Only a span whose callee the checker
    /// itself resolved gets an entry here.
    pub first_class_builtin_call_types: HashMap<Span, PhpType>,
    /// Fixed-point storage contracts keyed by function-like scope and loop span.
    pub loop_storage_types: crate::LoopStorageTypes,
    /// The loop spans `loop_storage_types` holds for each scope, so a re-walk clears its scope
    /// in time proportional to that scope's loops. Clearing used to `retain` over the whole map
    /// once per method, function and closure body, which on Laravel was quadratic.
    pub loop_storage_scope_spans: HashMap<String, Vec<elephc_chopper::syntax::span::Span>>,
    /// `(scope, local)` pairs for `string` locals used as a `++`/`--` target.
    ///
    /// PHP's string increment can change the value's type (`"9"++` is `int(10)`), so EIR
    /// lowering must give those locals boxed `Mixed` frame storage from their FIRST store
    /// instead of widening the slot at the increment. Recorded here because the checker
    /// already visits every expression with a typed environment, so no second AST walk is
    /// needed. See `elephc_core::ast_probe::context::LoweringContext::boxed_incdec_storage_type`.
    pub string_incdec_locals: HashSet<(String, String)>,
    /// Stores into declared scalar locals that bind like a parameter, keyed by local name and
    /// value span (`CheckResult::typed_scalar_store_sites`).
    pub typed_scalar_store_sites: HashMap<(String, Span), PhpType>,
    /// Mirrors `CheckOptions::strict_locals` for the duration of the check. When set, the
    /// permissive local-retype path in `merge_local_assignment_type` and the branch-divergent
    /// `Mixed`-storage marking in `mixed_storage_scan::run_mixed_storage_scan` both step aside
    /// and leave the existing hard "cannot reassign" error / no-marking behavior in place
    /// instead of rebinding-with-warning or marking-with-warning.
    pub strict_locals: bool,
    /// Nesting depth of conditional statements (`if`/`switch`/loops/`try`/…) in the body being
    /// checked. Only depth 0 is straight-line code that unconditionally dominates everything
    /// after it, which is what makes a binding kill or re-bind safe to lower.
    pub local_conditional_depth: u32,
    /// Conditional depth at which each currently-bound local of the body was FIRST bound.
    /// A binding created inside a branch may be uninitialized at a later depth-0 point, so
    /// releasing or abandoning its slot there is not safe.
    pub local_binding_depth: HashMap<String, u32>,
    /// Bindings present on every currently reaching path, independent of storage eligibility.
    pub definitely_bound_locals: HashSet<String>,
    /// For each local currently VIEWED through a flow guard's narrowing, the type its binding
    /// held before the guard narrowed it, paired with the view the guard published.
    ///
    /// A guard narrows by overwriting the environment entry (`control_flow` inserts
    /// `guard.then_ty` / `guard.else_ty`), which is right for reads but leaves an assignment
    /// inside the guarded region measuring itself against a FLOW FACT about the value instead
    /// of against the binding that has to hold the new one. That is how the commonest PHP
    /// fallback idiom there is became a compile error (issue #509):
    ///
    /// ```php
    /// $g = glob($dir . '/*.meta');      // array<string>|false
    /// if ($g === false) { $g = []; }    // "cannot reassign $g from false to array<never>"
    /// ```
    ///
    /// The store is fine — the binding is `array<string>|false` and an empty array is one of
    /// the things it holds — so `merge_local_assignment_type` retries a failed merge against
    /// the recorded origin before reporting.
    ///
    /// Empty outside a guarded region, and reset per body — a name narrowed in the caller says
    /// nothing about a same-named local in a closure checked inside the branch.
    pub narrowed_local_origins: HashMap<String, NarrowedLocalOrigin>,
    /// Class-like constants proven not to lead back to themselves.
    pub finite_constants: constant_cycles::FiniteConstants,
    /// Monotonic binding revisions distinguish a fresh guard from an intervening store.
    pub next_guard_binding_revision: u64,
    /// Locals of the current body that a `preg_match()` / `preg_match_all()` call wrote its
    /// captures to, each with the statement block the call ran in
    /// ([`Checker::current_statement_block`]). EIR lowering stores such an output in a typed array
    /// slot, so the checker follows these names more closely than other array locals:
    ///
    /// - An `if` statement snapshots their type on entry and restores it before each sibling arm
    ///   (`snapshot_conditional_flow_inputs`), like the boxed locals it already tracks. A rebind
    ///   in one arm would otherwise widen the shared environment for the other arm too, where
    ///   lowering still reads the capture array.
    /// - The typed `array<array<string>>` capture used to be `array<mixed>`, which let code rebind
    ///   the variable to another array or to one of its own rows (`$m = $m[0]`).
    ///   `merge_local_assignment_type` retries a failed merge against that wider contract.
    /// - A store that makes one of them `mixed` is recorded as a boxed store site
    ///   ([`Checker::regex_output_rebind_sites`]).
    ///
    /// Reset per body, like every other fact about a frame's locals.
    pub regex_output_locals: HashMap<String, u64>,
    /// The statement list being checked: `0` for a body's own statements, and a fresh number for
    /// every nested list (an `if` arm, a loop body, a `switch` case, a `try` block) each time it
    /// is walked. Two STATEMENTS under the same number run one after the other with no branch
    /// between them, which is what lets a statement-form rebind of a regex output keep a
    /// concrete type. An expression does not have that property: a loop condition is inferred
    /// under the number of the list the loop stands in, and may not run at all.
    pub current_statement_block: u64,
    /// The last number handed out for [`Checker::current_statement_block`].
    pub statement_block_serial: u64,
    /// The store sites this checker added to `mixed_storage_store_sites` for a regex output
    /// that a store made `mixed`. Lowering boxes the value there, and the AST optimizer keeps
    /// the code after the enclosing branch out of its arms
    /// (`CheckResult::branch_boxed_store_sites`): the path that skips the store still holds the
    /// capture array, which code checked against `mixed` cannot always be lowered for. Kept
    /// apart from the pre-scan's entries so a later walk that decides the site again withdraws
    /// exactly its own.
    pub regex_output_rebind_sites: HashSet<(Span, String)>,
    /// Property reads whose receiver is a nullable object union (`C|null`) at the source point.
    /// PHP warns and evaluates the read to null. The post-typecheck optimizer keeps a tail
    /// containing one out of the arms of an `if`/`switch`/`try`: the tail was checked against
    /// the joined nullable type, while the path that did not assign the object holds a `Void`
    /// receiver, which property lowering does not support (#2699).
    pub nullable_property_read_sites: HashSet<Span>,
    /// Locals of the current body that a reference can reach: `=&` target or source,
    /// by-reference closure captures (`use (&$x)`), any plain variable passed to a
    /// by-reference parameter, and BOTH names a `foreach ($arr as &$v)` touches — the iterable
    /// the loop holds references into, and the value variable that IS one of those references.
    /// A reference can escape through a callee, so the alias is permanent for the rest of the
    /// body.
    pub ref_aliased_locals: HashSet<String>,
    /// Locals of the current body that a `?int &$v` call bound to the parameter's inline tagged
    /// cell (see `Checker::require_boxed_by_ref_storage`).
    ///
    /// The frame slot is pinned to that cell for the whole body: a later store of any other
    /// storage class (`$a += 1`, whose checked result is the `int|float` overflow union) must
    /// mint a FRESH slot at a recorded retype site instead of widening the tagged one the callee
    /// already wrote through. Only frame-private names qualify; an explicit `=&` alias, a
    /// by-reference capture, a global, a static or a declared local keeps the refusal.
    pub tagged_reference_locals: HashSet<String>,
    /// Locals bound by `$local =& $object->property`.
    ///
    /// Passing one to a mixed by-reference parameter cannot hand over the property's concrete
    /// cell; the call boundary rewrites it to the property place and writes a boxed temporary
    /// back through the property.
    pub property_ref_aliased_locals: HashSet<String>,
    /// Reference-aliased locals whose alias did not arise solely from a registry builtin call.
    ///
    /// Registry builtins can mutate by-reference arguments but do not retain their cells. Direct
    /// PHP aliases, captures, by-reference parameters, foreach references, and user callees can
    /// keep another path to the storage, so representation-changing writes must distinguish this
    /// subset from the broader kill/retype conservatism in `ref_aliased_locals`.
    pub non_builtin_ref_aliased_locals: HashSet<String>,
    /// Locals joined by an explicit `=&` assignment in the current body.
    ///
    /// Unlike captures and by-reference parameters, these can retain native packed-array
    /// storage through multiple local names, so a write must not widen only one view.
    pub ref_assign_aliased_locals: HashSet<String>,
    /// Locals already captured by reference at this point in the current body.
    pub by_ref_captured_locals: HashSet<String>,
    /// Locals a reference element of an array literal was taken from (`$bucket = [&$x]`,
    /// `['k' => &$x]`, `[[&$x]]`). The element shares the local's cell and travels with the
    /// array, so any code that receives the array can rebind the local. Consulted only by
    /// [`Checker::local_binding_is_unaliased`]: the facts kept about a local across code that
    /// may run user code need the local to be unreachable from that code.
    pub reference_element_locals: HashSet<String>,
    /// Earlier by-reference captures whose native element layout a later push must preserve.
    pub array_push_capture_sites: HashMap<String, HashSet<Span>>,
    /// Current local bindings that alias a managed container entry whose physical cell payload
    /// is canonical boxed `Mixed`, even when the checker's logical value type is narrower.
    pub boxed_ref_aliased_locals: HashSet<String>,
    /// Per-conditional-group bindings whose entry provenance was invalidated on any path.
    pub conditional_boxed_ref_invalidations: Vec<HashSet<String>>,
    /// Names declared `static` in the current body. Their storage outlives the call, so the
    /// binding is never killable.
    pub static_local_names: HashSet<String>,
    /// Every parameter name of the current body (empty at top level). The storage-only numeric
    /// re-bind skips these: backtrace frames read a parameter's argument value from the FIRST
    /// slot of that name, so splitting a parameter's binding would report a stale argument.
    pub local_parameter_names: HashSet<String>,
    /// Untyped formal bindings that still load through the callee's boxed incoming storage.
    pub boxed_parameter_locals: HashSet<String>,
    /// Disjoint binding starts for names dead between syntactically closed regions.
    pub numeric_region_sites: HashMap<Span, HashSet<String>>,
    /// Retype decisions justified only by region analysis, excluding independent binding rules.
    pub numeric_region_retypes: HashSet<(Span, String)>,
    /// Assignment dependencies whose numeric region decisions must be invalidated together.
    pub numeric_region_dependents: HashMap<String, HashSet<String>>,
    /// Names whose type was DECLARED in the current body by a `TypedAssign` local
    /// (`int $x = …`), and what each was declared AS. A declaration is a programmer contract
    /// and stays strict in both permissive and `--strict-locals` mode.
    ///
    /// The declared type is kept, not just the name, because a guard's narrowing is not the
    /// contract: `?Node $c = $head; while ($c !== null) { $c = $c->next; }` reaches the
    /// reassignment with `$c` bound `Node`, and only the declaration knows that `?Node` was
    /// always allowed. See `check_local_reassignment`.
    ///
    /// PARAMETERS are deliberately absent, type hint or not. A PHP parameter type constrains
    /// the INCOMING ARGUMENT; it says nothing about the local afterwards, and php-src lets
    /// `function f(float $v) { $v = (string) $v; }` reassign it freely (issue #857). Listing
    /// typed parameters here made them permanently monomorphic and rejected that valid PHP
    /// with `cannot reassign $v from float to string`.
    pub typed_local_names: HashMap<String, PhpType>,
    /// The `unset()` ARGUMENTS whose local binding the checker killed, as span -> the SET of local
    /// NAMES killed there. EIR lowering consults these to abandon the old frame slot instead of
    /// null-storing into it. The name is half the key: a `Span` has no file identity and include
    /// resolution does not rebase line numbers, so lowering has to confirm the decision is about
    /// the variable in front of it — and two DIFFERENT names at one position are two decisions,
    /// not one. See `CheckResult::local_bind_kill_sites`.
    pub local_bind_kill_sites: HashMap<Span, HashSet<String>>,
    /// Unconditional reference unsets that may retire a promoted ordinary local's binding.
    /// These do not relax escaped-reference type checking or ordinary kill eligibility.
    pub local_ref_detach_sites: HashMap<Span, HashSet<String>>,
    /// Removed detach keys still participate in cross-file ambiguity checks.
    pub retired_ref_detach_sites: HashSet<(Span, String)>,
    /// Statement-form assignments the checker re-bound to a fresh binding of an incompatible
    /// type, as span -> the SET of local NAMES re-bound there. Carried in `CheckResult` from here
    /// so the binding-decision maps travel together, keyed and shaped the same way.
    pub local_retype_sites: HashMap<Span, HashSet<String>>,
    /// Local array writes whose integer key may skip a slot of a non-empty packed array, as
    /// span -> the SET of local NAMES promoted to hash storage there. See
    /// `CheckResult::sparse_key_write_sites`.
    pub sparse_key_write_sites: HashMap<Span, HashSet<String>>,
    /// Key-preserving sort calls that promote their packed receiver to an int-keyed hash, as
    /// call span -> the locals retyped there. See `CheckResult::array_layout_change_sites`.
    pub array_layout_change_sites: HashMap<Span, HashSet<String>>,
    /// The current body's key-sort receivers whose alias set is known exactly.
    pub key_sort_alias_sites: array_layout_changes::KeySortAliasSites,
    /// Typed scalar packed locals promoted to hash storage only at run time, and their whole-value
    /// reads typed `array<mixed>`. See `CheckResult::promotable_arrays`.
    pub promotable_arrays: crate::PromotableArrays,
    /// The current body's locals `promotable_arrays::find_candidates` found free of references,
    /// unsets, nested writes and by-reference calls, so they may become promotable. Installed per
    /// body before it is checked, and saved and restored around nested bodies.
    pub promotable_array_candidates: promotable_arrays::PromotableCandidates,
    /// Spans of promotable values handed on raw: an argument bound to a promotable `array<int>`
    /// parameter, a `return` from a function declared `array<int>`, or an assignment to a
    /// candidate local. They skip the `array<mixed>` view.
    pub promotable_raw_sites: HashSet<Span>,
    /// `(function, parameter)` pairs some caller passes a promotable `array<int>` to, so the
    /// parameter is promotable from the function's entry.
    pub promotable_params: HashSet<(String, String)>,
    /// Functions declared to return `array<int>` that return a promotable value.
    pub promotable_returning: HashSet<String>,
    /// Functions to re-resolve once their current resolution ends, because a promotable
    /// decision about them appeared while their body was being checked.
    pub pending_promotable_reresolutions: Vec<String>,
    /// `(callee, parameter, argument)` for call arguments that are themselves calls: whether they
    /// return a promotable value is known only once they are checked.
    pub pending_promotable_call_args: Vec<(String, String, Expr)>,
    /// Candidate sets of callee bodies, computed once per function.
    pub promotable_callee_candidates: HashMap<String, promotable_arrays::PromotableCandidates>,
    /// `(scope, local)` pairs whose boxed or counter-key element reads took the `?int` view in the
    /// current walk of `scope`.
    pub promotable_view_reads: HashSet<(String, String)>,
    /// `(scope, local)` pairs some write or entry made promotable in the current walk of `scope`.
    pub promotable_walk_locals: HashSet<(String, String)>,
    /// `(scope, local)` pairs denied the `?int` view because a walk gave it to them and nothing in
    /// that walk made them promotable. It only grows, so re-walking a body until it stops growing
    /// terminates, and the last walk gives the view exactly to the locals it promotes.
    pub promotable_view_denied: HashSet<(String, String)>,
    /// AST address of the expression that forms the ENTIRE expression-statement currently being
    /// checked, or `None` outside one.
    ///
    /// PHP's grammar makes `unset(...)` a statement; elephc's parser is more permissive and accepts
    /// it as an expression, so `$c = $cond ? 1 : unset($a);` reaches the checker. The binding kill
    /// must not fire from there: the operand may never run, and the kill's side effects (the
    /// recorded kill site, the cleared per-name metadata, the dropped binding depth) live on the
    /// CHECKER, so they survive even when the branch's cloned `TypeEnv` is discarded. Measured: a
    /// kill recorded for a never-executed ternary arm (the program then printed nothing), and a
    /// callable-argument diagnostic lost because the metadata clear escaped the discarded clone.
    ///
    /// The address is exact because the statement walk and the expression walk borrow the same
    /// immutable AST, and it is scoped by the save/restore around the one place that sets it
    /// (`check_stmt`'s `ExprStmt` arm), so it can never name a stale node.
    pub statement_position_expr: Option<usize>,
    /// Whether the body being checked calls `eval()` ANYWHERE, above or below the statement being
    /// checked. Recorded by `mixed_storage_scan::run_mixed_storage_scan` before the body's first
    /// statement is checked, and consulted by [`Checker::local_binding_is_killable`].
    ///
    /// Distinct from `eval_barrier_active`, which is POINT-IN-TIME ("have we crossed an eval
    /// yet") and therefore cannot answer this question: an `unset` above the body's only `eval`
    /// sees no barrier at all. Per-body, like every other field in [`SavedLocalBindingScope`].
    pub body_contains_eval: bool,
    /// Locals of the body being checked that receive `$local[$key] = &$source` ANYWHERE in it.
    ///
    /// Recorded by `mixed_storage_scan::run_mixed_storage_scan` before the body's first statement
    /// is checked. Binding an entry by reference makes lowering box every value of a hash, while
    /// the checked type keeps the source's value type, so a spread of such a hash keeps PHP's
    /// boxed `iterable` variadic tail instead of specializing it from that type. Per-body, like
    /// every other field in [`SavedLocalBindingScope`].
    pub reference_entry_locals: HashSet<String>,
    /// Whether any checked body contains eval. Runtime fragments can write missing names on AOT
    /// objects even when no equivalent property mutation is visible in the source AST.
    pub program_contains_eval: bool,
    /// Whether the program can build objects of its own classes from data it does not write
    /// itself (`unserialize()`, session decoding, `eval()`): see
    /// `schema::property_default_selectors::program_can_hydrate_objects`. Every untyped instance
    /// property of a user class then has a writer of unknown type, so its slot is `Mixed`, and
    /// no later pass may narrow it again.
    pub program_can_hydrate_objects: bool,
    /// Whether the program names the runtime unserializer by any spelling (or injects the
    /// session decoder), `eval()` excluded: the subset of `program_can_hydrate_objects` that
    /// lowering and codegen use to keep every declared class and the SPL hooks. Evaluated code
    /// has its own demand tracking.
    pub program_names_unserialize: bool,
    /// Untyped constructor-promoted properties (declaring class, name) that a `new` site has
    /// already typed from its arguments or from a parameter default. A later site with another
    /// type widens the slot to `Mixed` instead of overwriting it.
    pub promoted_property_arg_seen: HashSet<(String, String)>,
    /// Untyped properties (declaring class, name) some method assigns `null` to. A null-only
    /// write leaves a `Void` slot unchanged, so a constructor argument typing the slot later
    /// would otherwise rebind it to a type that cannot hold that write.
    pub null_written_properties: HashSet<(String, String)>,
    /// Literal `define("NAME", …)` names found while normalizing property defaults, including
    /// calls inside functions the checker does not evaluate.
    ///
    /// A compiled `define()` writes native global storage, so EIR lowering must keep that lookup
    /// for these names even when an unrelated `eval()` makes the program eval-aware.
    pub native_defined_constants: HashSet<String>,
    /// Names of the CURRENT body's locals that the syntactic pre-scan marked as whole-frame boxed
    /// `Mixed` storage, because they are assigned incompatible types across a branch.
    ///
    /// A marked name is bound `PhpType::Mixed` on EVERY assignment path, not just at its first
    /// store: `merge_local_assignment_type` consults this set before it looks at the environment
    /// at all, so the retype hook and the "cannot reassign" error never fire for a marked name.
    ///
    /// "Mixed at the first store, and `Mixed` absorbs the rest" was the original story and it does
    /// not hold. Flow narrowing writes the guard's target straight into the shared environment for
    /// a guarded branch, so a marked local reached the merge bound `int` — an EXISTING binding,
    /// which the first-store consult never saw — and `if (…) { $a = 1; } else { $a = "s"; }
    /// if (is_int($a)) { $a = "z"; }` was a hard "cannot reassign" in both modes. The mark has to
    /// be authoritative rather than merely initial. Per-body, like every other field in
    /// [`SavedLocalBindingScope`].
    pub mixed_storage_locals: HashSet<String>,
    /// Union storage contracts retained while guards narrow reads of a local in the current body.
    pub guarded_union_types: HashMap<String, GuardedLocalStorage>,
    /// Reference captures discovered during immutable inference and awaiting the caller's effects walk.
    pub pending_ref_capture_invalidations: HashSet<String>,
    /// Every statement-form assignment to a mixed-storage local, as span -> the SET of local names
    /// boxed at that position, so EIR lowering can declare the slot boxed BEFORE the first store
    /// instead of inferring it from the first stored value. Cumulative across bodies, and keyed
    /// like the other two decision maps — see `CheckResult::local_bind_kill_sites` for why the
    /// name is half the key.
    ///
    /// The value is a SET rather than one name because a `Span` carries no file identity: two
    /// different locals in two different files can be assigned at the same (line, column), and
    /// both may be marked. A single-name value made the second body's insert EVICT the first's,
    /// with no retirement (the retire loop only matches a decision carrying the same name), so the
    /// evicted name left `CheckResult::mixed_storage_local_names` while the checker still typed the
    /// local `Mixed` — the compiler then PANICKED (`strlen cannot lower checked operand type Int`)
    /// on valid PHP. Same-name collisions are still ambiguous and still rejected; see
    /// `retired_mixed_storage_store_sites`.
    pub mixed_storage_store_sites: HashMap<Span, HashSet<String>>,
    /// True only when every visit to an indexed-read span used native buffer storage.
    /// Intersecting observations also fails closed when included files share a span.
    pub buffer_read_observations: HashMap<Span, bool>,
    /// Argument spans binding a `mixed`/union value to a declared scalar
    /// parameter, and returned-expression spans reaching a declared `string`/`float`/`bool`
    /// return, where EIR lowering emits the runtime `TypeError` check.
    pub scalar_guard_arg_sites: HashSet<Span>,
    /// The subset of `scalar_guard_arg_sites` recorded inside a function, method, closure or
    /// class body: the only ones a callee exception summary can see (see
    /// `driver::check_types_impl`).
    pub summary_scalar_guard_arg_sites: HashSet<Span>,
    /// Whether this pass opened a `try` region, the only place callee exception summaries
    /// change the checker's flow (see `driver::check_types_impl`).
    pub entered_exception_region: bool,
    /// The warnings that BELONG to a local-binding decision, keyed by that decision's
    /// `(span, local name)` instead of being pushed straight into `warnings`.
    ///
    /// Both the retype hook and the mixed-storage marking RE-DECIDE their sites on every walk, and
    /// the checker walks a body more than once — a function body once per call-site
    /// specialization. A warning pushed by a SUPERSEDED walk used to survive the removal of the
    /// decision that justified it, which made the diagnostic depend on the order of the call sites:
    /// `f(1); f("x");` warned "$a changes type from int to string" while `f("x"); f(1);` — the same
    /// two calls — did not, because the second specialization widens the parameter to `mixed` and
    /// the retype stops happening. Keying the warning like the decision lets the removal take the
    /// warning with it, so what is reported is what the LAST walk decided.
    ///
    /// Assembled into `CheckResult::warnings` at the end of the check, sorted by position so the
    /// output is deterministic. A decision whose span identifies no node keeps pushing its warning
    /// directly into `warnings`: it files no decision either, so there is nothing to retract it.
    pub binding_decision_warnings: HashMap<(Span, String), elephc_core::errors::CompileWarning>,
    /// Every `(span, name)` key `run_mixed_storage_scan` ever REMOVED from
    /// `mixed_storage_store_sites`, kept for the checker's whole lifetime.
    ///
    /// The removal is a re-decision: a scan drops the decisions already filed against the sites
    /// it is about to re-decide, so only the last walk's answer survives. A `Span` carries no
    /// file identity, though, so the removal loop of ONE body also matches an equal `(span, name)`
    /// recorded for a DIFFERENT body — and the decision then vanishes with nothing left for
    /// `binding_decision_ambiguity` to check. Recording the retired keys is what keeps that
    /// collision visible: a key that was legitimately re-decided names exactly one node, while a
    /// key retired by collision names two or more.
    ///
    /// Only the mixed-storage map needs this. Losing a KILL or RETYPE decision costs a lowering
    /// optimization — the site falls back to the null-store / slot-widening path it used before
    /// those decisions were lowered, which is correct — but losing a MIXED-storage decision
    /// changes what the rest of the compiler believes: `CheckResult::mixed_storage_local_names`
    /// is derived from this map's VALUES, so a stripped name stops blocking constant propagation
    /// while the checker still types the local `Mixed`. That disagreement panicked the compiler
    /// (`strlen cannot lower checked operand type Int`) on valid PHP.
    pub retired_mixed_storage_store_sites: HashSet<(Span, String)>,
}

/// The per-body local-binding eligibility state, saved while a nested body is checked.
///
/// Every field it carries describes ONE function/method/closure/top-level body: a name that is
/// reference-aliased in the caller says nothing about a same-named local in the callee. See
/// [`Checker::enter_local_binding_scope`].
pub struct SavedLocalBindingScope {
    conditional_depth: u32,
    binding_depth: HashMap<String, u32>,
    definitely_bound: HashSet<String>,
    narrowed_origins: HashMap<String, NarrowedLocalOrigin>,
    regex_outputs: HashMap<String, u64>,
    statement_block: u64,
    loop_flow_frames: Vec<loop_flow::LoopFlowFrame>,
    loop_event_log: Vec<loop_flow::LoopEvent>,
    tagged_ref_call_arg_spans: HashSet<Span>,
    finally_flow_frames: Vec<finally_flow::FinallyFlowFrame>,
    ref_aliased: HashSet<String>,
    tagged_reference: HashSet<String>,
    non_builtin_ref_aliased: HashSet<String>,
    ref_assign_aliased: HashSet<String>,
    by_ref_captured: HashSet<String>,
    reference_elements: HashSet<String>,
    array_push_capture_sites: HashMap<String, HashSet<Span>>,
    boxed_ref_aliased: HashSet<String>,
    boxed_ref_invalidations: Vec<HashSet<String>>,
    statics: HashSet<String>,
    parameters: HashSet<String>,
    boxed_parameters: HashSet<String>,
    typed: HashMap<String, PhpType>,
    mixed_storage: HashSet<String>,
    guarded_unions: HashMap<String, GuardedLocalStorage>,
    pending_ref_captures: HashSet<String>,
    contains_eval: bool,
    reference_entry_locals: HashSet<String>,
    numeric_regions: HashMap<Span, HashSet<String>>,
    numeric_region_retypes: HashSet<(Span, String)>,
    numeric_region_dependents: HashMap<String, HashSet<String>>,
}

/// What a flow guard did to one local: the type the binding held before it, and the view it
/// published to the environment in place of it.
#[derive(Clone)]
pub struct NarrowedLocalOrigin {
    /// Type the binding held before any guard on this name narrowed it.
    pub origin: PhpType,
    /// Logical value read before this guard, independent of its outer physical origin.
    pub read_input: PhpType,
    /// Identity of the value guarded, inherited by nested guards until a real store.
    pub binding_revision: u64,
    /// The guard's own view, or `None` once the region has stored something of its own.
    ///
    /// A failed assignment merge is re-measured against `origin` only while the environment
    /// still holds a guard view. After a store the entry is a fact the REGION established, the
    /// ordinary merge governs, and the shapes the branch-divergent `Mixed`-storage marking
    /// exists for keep reaching it: `$a = 1; if (is_string($a)) { $a = "x"; $a = 2; }` is one
    /// of those, decided by `mixed_storage_scan` and by `--strict-locals`, not here. Comparing
    /// the view to the environment is not enough to tell the two apart — the store in that
    /// example leaves `string` behind, which is also what the guard published.
    ///
    /// Restored by a COMPLEMENT: `restore_narrowed_var` puts the pre-`if` type back before the
    /// `elseif`/`else` clauses are checked, so what they see is a fresh guard fact whatever the
    /// then-branch stored — the `else` is a path the then-branch's store says nothing about.
    pub view: Option<PhpType>,
    /// Whether ANYTHING inside this entry's region has bound the name, on any path.
    ///
    /// Distinct from `view.is_none()` because a complement re-opens a view and this has to
    /// survive it. It travels OUTWARD at [`Checker::exit_flow_narrowing`]: the enclosing region
    /// CONTAINS the closing one, so a store the inner one made is a store the enclosing one
    /// made. Without that, nesting was a way around the rule —
    /// `$a = 1; if (is_string($a)) { if (is_float($a)) { $a = 1.5; } $a = 2; }` compiled while
    /// the same two stores written flat did not (raised in review on #509).
    pub stored_in_region: bool,
}

/// A storage contract retained independently of a local's current read type.
#[derive(Clone)]
pub struct GuardedLocalStorage {
    /// The binding representation that a reference still addresses.
    pub ty: PhpType,
    /// Coalescing needs the original assignment contract; a guard keeps ordinary flow merges.
    pub coalesced: bool,
}

/// One entry of [`Checker::narrowed_local_origins`] as it stood before a guard region opened it.
/// Produced by [`Checker::enter_flow_narrowing`] and consumed by
/// [`Checker::exit_flow_narrowing`].
pub struct SavedNarrowingOrigin {
    name: String,
    previous: Option<NarrowedLocalOrigin>,
}

impl Checker {
    /// True when `name`'s current binding may be killed (by `unset`) or re-bound to an
    /// incompatible type (by assignment) at the current program point. See
    /// `docs/php/types.md`, Local retyping: the depth-0 and non-aliased rule.
    ///
    /// A body that calls `eval()` anywhere answers `false` for EVERY name, so both the kill and
    /// the straight-line retype step aside there and the body keeps its pre-feature behaviour
    /// (`unset` is a typing no-op; an incompatible reassignment is the hard error). Ending a
    /// binding is not a typing detail down in EIR — it drops the name's frame slot and mints a
    /// fresh one — while the eval scope addresses caller locals BY NAME, so the fragment then
    /// reads or writes a slot the rest of the body no longer uses. Measured on HEAD before this
    /// gate, all three printing NOTHING where PHP prints a value:
    /// `$a = 1; unset($a); eval('$a = 5;'); echo $a;` (PHP: `5`),
    /// `$a = "old" . $argc; unset($a); $a = 7; eval('echo $a;');` (PHP: `7`), and — with no
    /// `unset` in sight — `$a = "old"; $a = 7; eval('echo $a;');` (PHP: `7`).
    ///
    /// Body-scoped, not point-in-time: `eval_barrier_active` is only set once the walk has
    /// PASSED an eval, and every repro above puts the eval BELOW the site being judged. The flag
    /// consulted here is filled by the pre-scan, which sees the whole body first.
    ///
    /// The branch-divergent (`Mixed`-storage) shape is deliberately NOT gated: it never ends a
    /// binding, it gives the local one boxed `Mixed` slot for the entire frame — which is the
    /// representation the eval scope wants anyway — so
    /// `if (…) { $b = 1; } else { $b = "z"; } eval('echo $b; $b = "w";'); echo "|", $b;` prints
    /// PHP's `z|w` with and without this gate.
    pub fn local_binding_is_killable(&self, name: &str) -> bool {
        !self.body_contains_eval
            && self.local_conditional_depth == 0
            // NO entry means "not a binding this body created", which is NOT killable. The
            // environment a body starts from is seeded with names nothing in it assigned:
            // superglobals in every scope, `$argc`/`$argv` and extern C globals at top level,
            // by-value closure captures. None of those live in a frame slot this body owns, so
            // abandoning them would strand storage the program still reaches by name.
            // PARAMETERS are the one seeded shape that IS frame storage, and they are seeded
            // with an explicit depth 0 by `enter_local_binding_scope`, so a parameter stays
            // kill-eligible — a TYPE HINT does not change that, because it constrains the
            // incoming argument rather than the local (`test_typed_param_is_killable`).
            //
            // A name a CONDITIONAL group introduced without going through an assignment (a
            // `foreach` or `list()` target, a `catch` variable, a builtin out-parameter, array
            // auto-vivification) also has no entry, and gets the same "not killable" answer for
            // free — which is why `in_conditional_scope` records nothing for those names. `Some(1)`
            // or more and `None` are indistinguishable HERE, and this is the only killable-relevant
            // reader of the map.
            && self.local_binding_depth.get(name).copied() == Some(0)
            && !self.active_ref_params.contains(name)
            && !self.ref_aliased_locals.contains(name)
            && !self.active_globals.contains(name)
            && !self.static_local_names.contains(name)
            && !self.typed_local_names.contains_key(name)
    }

    /// Authorizes reference-binding detachment outside conditional flow and name-addressed storage.
    /// The reference may be frame-owned or incoming from a caller/capture. `unset()` detaches the
    /// local name in both cases, while the external cell and its value remain owned by that scope.
    pub fn local_reference_is_detachable(&self, name: &str) -> bool {
        !self.body_contains_eval
            && self.local_conditional_depth == 0
            && (self.ref_aliased_locals.contains(name)
                || self.active_external_ref_bindings.contains(name))
            && !self.active_globals.contains(name)
            && !self.static_local_names.contains(name)
            && !self.typed_local_names.contains_key(name)
            && !self.name_is_seeded_program_storage(name)
            && !self.top_level_binding_is_program_global(name)
    }

    /// True when `name` is bound in a body's INCOMING environment by seeding rather than by
    /// anything the body does, and the storage behind it is not this frame's.
    ///
    /// That is exactly `driver::top_level::seed_global_env`'s contents — `$argc`, `$argv`, the
    /// request superglobals and the extern C globals — with the superglobals additionally
    /// recognised in every scope, because `resolve_function_signature` and `seed_method_env` seed
    /// them into function/method/closure environments too.
    ///
    /// Enumerated rather than read off the environment so the pre-scan, which runs before the first
    /// statement is checked and holds no environment, can consult it. PARAMETERS and by-value
    /// closure captures are deliberately NOT in it: both are seeded, but both live in a slot the
    /// body's own frame owns.
    pub fn name_is_seeded_program_storage(&self, name: &str) -> bool {
        elephc_preludes::superglobals::is_superglobal(name)
            || (self.null_probe_scope_is_top_level
                && (name == "argc" || name == "argv" || self.extern_globals.contains_key(name)))
    }

    /// True when `expr` IS the whole expression of the expression-statement being checked.
    ///
    /// The gate the `unset` binding kill fires behind. See [`Checker::statement_position_expr`] for
    /// why an `unset` anywhere else must leave the checker untouched.
    pub fn expr_is_in_statement_position(&self, expr: &Expr) -> bool {
        self.statement_position_expr == Some(expr as *const Expr as usize)
    }

    /// True when `name` is a TOP-LEVEL binding whose storage some other body reaches through a
    /// `global` declaration.
    ///
    /// `global $x;` inside a function binds `$x` to the program-global cell that the top level
    /// writes through its own slot, so ending the top-level binding of `$x` strands a name the
    /// rest of the program still uses: `function w() { global $a; $a = 5; } $a = 1; unset($a);
    /// w(); echo $a;` prints `5` in PHP and compiled before this feature existed, but the `unset`
    /// removed `$a` from the environment and the `echo` became `Undefined variable: $a`.
    ///
    /// Scoped to the top-level body on purpose, mirroring lowering's `in_main &&
    /// all_global_var_names.contains(name)` gate (`LoweringContext::uses_global_storage`) and
    /// reading the SAME collected set (`elephc_core::global_decls::collect_global_var_names`). A
    /// same-named local inside a function body is that frame's own storage — no `global` alias
    /// reaches it — so vetoing it would only cost the feature coverage it is entitled to.
    ///
    /// Consulted by the `unset` KILL alone, not by the straight-line retype. The kill REMOVES the
    /// name from the environment, which is the part that strands it; a retype leaves the name
    /// bound, and lowering already refuses to abandon the slot for exactly these names, so that
    /// site degrades to the pre-feature widening path and prints PHP's answer (measured). Vetoing
    /// it too would turn a working program into a compile error.
    pub fn top_level_binding_is_program_global(&self, name: &str) -> bool {
        self.null_probe_scope_is_top_level && self.program_global_names.contains(name)
    }

    /// Enters a fresh local-binding eligibility scope for one function/method/closure/top-level
    /// body, seeding the parameters (all of them at binding depth 0, and the type-hinted ones
    /// additionally as declared).
    ///
    /// Eligibility is a property of a single frame: the caller's aliasing, `static` names and
    /// binding depths say nothing about the body about to be checked, and a body entered from
    /// inside an `if` still starts at conditional depth 0 of its OWN statements. The returned
    /// value must be handed back to [`Checker::exit_local_binding_scope`].
    ///
    /// `param_names` is EVERY parameter, typed or not. A parameter is bound unconditionally on
    /// entry, so depth 0 is its true binding depth; recording it explicitly is what lets a
    /// MISSING depth entry mean "seeded, not bound here — not killable" in
    /// [`Checker::local_binding_is_killable`].
    ///
    /// The declared-type exclusion set starts EMPTY rather than seeded with the type-hinted
    /// parameters: a hint constrains the incoming argument, not the local, so a parameter is
    /// as retypable as any other local the body binds (see [`Checker::typed_local_names`]).
    pub fn enter_local_binding_scope(
        &mut self,
        param_names: Vec<String>,
    ) -> SavedLocalBindingScope {
        let saved = SavedLocalBindingScope {
            conditional_depth: self.local_conditional_depth,
            binding_depth: std::mem::take(&mut self.local_binding_depth),
            definitely_bound: std::mem::take(&mut self.definitely_bound_locals),
            // A guard in the ENCLOSING body narrows the enclosing frame's local. A closure
            // checked inside that branch binds its own name in its own frame, so inheriting the
            // origin would measure the closure's store against a binding it does not own.
            narrowed_origins: std::mem::take(&mut self.narrowed_local_origins),
            regex_outputs: std::mem::take(&mut self.regex_output_locals),
            statement_block: std::mem::take(&mut self.current_statement_block),
            loop_flow_frames: std::mem::take(&mut self.loop_flow_frames),
            loop_event_log: std::mem::take(&mut self.loop_event_log),
            tagged_ref_call_arg_spans: std::mem::take(&mut self.tagged_ref_call_arg_spans),
            finally_flow_frames: std::mem::take(&mut self.finally_flow_frames),
            ref_aliased: std::mem::take(&mut self.ref_aliased_locals),
            tagged_reference: std::mem::take(&mut self.tagged_reference_locals),
            non_builtin_ref_aliased: std::mem::take(
                &mut self.non_builtin_ref_aliased_locals,
            ),
            ref_assign_aliased: std::mem::take(&mut self.ref_assign_aliased_locals),
            by_ref_captured: std::mem::take(&mut self.by_ref_captured_locals),
            reference_elements: std::mem::take(&mut self.reference_element_locals),
            array_push_capture_sites: std::mem::take(&mut self.array_push_capture_sites),
            boxed_ref_aliased: std::mem::take(&mut self.boxed_ref_aliased_locals),
            boxed_ref_invalidations: std::mem::take(
                &mut self.conditional_boxed_ref_invalidations,
            ),
            statics: std::mem::take(&mut self.static_local_names),
            parameters: std::mem::take(&mut self.local_parameter_names),
            boxed_parameters: std::mem::take(&mut self.boxed_parameter_locals),
            typed: std::mem::take(&mut self.typed_local_names),
            // The mixed-storage marking describes ONE frame: a name boxed in the caller says
            // nothing about a same-named local in the callee, and leaking the set inward would
            // box a callee local the pre-scan never marked.
            mixed_storage: std::mem::take(&mut self.mixed_storage_locals),
            guarded_unions: std::mem::take(&mut self.guarded_union_types),
            pending_ref_captures: std::mem::take(&mut self.pending_ref_capture_invalidations),
            contains_eval: self.body_contains_eval,
            reference_entry_locals: std::mem::take(&mut self.reference_entry_locals),
            numeric_regions: std::mem::take(&mut self.numeric_region_sites),
            numeric_region_retypes: std::mem::take(&mut self.numeric_region_retypes),
            numeric_region_dependents: std::mem::take(&mut self.numeric_region_dependents),
        };
        self.local_conditional_depth = 0;
        self.local_parameter_names = param_names.iter().cloned().collect();
        self.definitely_bound_locals = param_names.iter().cloned().collect();
        self.local_binding_depth = param_names.into_iter().map(|name| (name, 0)).collect();
        self.typed_local_names = HashMap::new();
        // Cleared rather than inherited: a caller that runs `eval` says nothing about the body
        // about to be checked. `run_mixed_storage_scan` fills it in for real, and BOTH callers of
        // this method run that scan immediately afterwards — `with_local_storage_context` and
        // `check_top_level_program`. The clear is what makes a body whose scan somehow did not
        // run default to "no eval" rather than to the enclosing body's answer.
        self.body_contains_eval = false;
        saved
    }

    /// Restores the enclosing body's local-binding eligibility scope.
    pub fn exit_local_binding_scope(&mut self, saved: SavedLocalBindingScope) {
        self.local_conditional_depth = saved.conditional_depth;
        self.local_binding_depth = saved.binding_depth;
        self.definitely_bound_locals = saved.definitely_bound;
        self.narrowed_local_origins = saved.narrowed_origins;
        self.regex_output_locals = saved.regex_outputs;
        self.current_statement_block = saved.statement_block;
        self.loop_flow_frames = saved.loop_flow_frames;
        self.loop_event_log = saved.loop_event_log;
        self.tagged_ref_call_arg_spans = saved.tagged_ref_call_arg_spans;
        self.finally_flow_frames = saved.finally_flow_frames;
        self.ref_aliased_locals = saved.ref_aliased;
        self.tagged_reference_locals = saved.tagged_reference;
        self.non_builtin_ref_aliased_locals = saved.non_builtin_ref_aliased;
        self.ref_assign_aliased_locals = saved.ref_assign_aliased;
        self.by_ref_captured_locals = saved.by_ref_captured;
        self.reference_element_locals = saved.reference_elements;
        self.array_push_capture_sites = saved.array_push_capture_sites;
        self.boxed_ref_aliased_locals = saved.boxed_ref_aliased;
        self.conditional_boxed_ref_invalidations = saved.boxed_ref_invalidations;
        self.static_local_names = saved.statics;
        self.local_parameter_names = saved.parameters;
        self.boxed_parameter_locals = saved.boxed_parameters;
        self.typed_local_names = saved.typed;
        self.mixed_storage_locals = saved.mixed_storage;
        self.guarded_union_types = saved.guarded_unions;
        self.pending_ref_capture_invalidations = saved.pending_ref_captures;
        self.body_contains_eval = saved.contains_eval;
        self.reference_entry_locals = saved.reference_entry_locals;
        self.numeric_region_sites = saved.numeric_regions;
        self.numeric_region_retypes = saved.numeric_region_retypes;
        self.numeric_region_dependents = saved.numeric_region_dependents;
    }

    /// Opens a region in which `name` is viewed as `view` through a flow guard's narrowing,
    /// recording the type its binding held just before (`pre_guard`, the environment entry the
    /// guard is about to overwrite). The returned value must be handed back to
    /// [`Checker::exit_flow_narrowing`] when the region ends.
    ///
    /// NESTED guards keep the OUTERMOST origin, which is the binding's own type: in
    /// `if (is_scalar($x)) { if (is_float($x)) { $x = "s"; } }` the inner guard's `pre_guard` is
    /// already the outer guard's target, and a store inside it has to be measured against the
    /// binding rather than against another guard's view of the value. The VIEW is the innermost
    /// guard's, because that is what the environment holds.
    pub fn enter_flow_narrowing(
        &mut self,
        name: &str,
        pre_guard: Option<&PhpType>,
        view: &PhpType,
    ) -> SavedNarrowingOrigin {
        if !name.starts_with('\u{1}') && stmt_check::type_is_definitely_non_null(view) {
            self.definitely_bound_locals.insert(name.to_string());
        }
        let previous = self.narrowed_local_origins.get(name).cloned();
        let binding_revision = previous.as_ref().map_or_else(|| {
            self.next_guard_binding_revision += 1;
            self.next_guard_binding_revision
        }, |entry| entry.binding_revision);
        let read_input = pre_guard.map(|input| previous.as_ref()
            .filter(|entry| !entry.stored_in_region && entry.view.as_ref() == Some(input)
                && !self.type_contains_values(&entry.read_input, input))
            .map_or_else(|| input.clone(), |entry| entry.read_input.clone()));
        match previous
            .as_ref()
            .map(|entry| entry.origin.clone())
            .or_else(|| pre_guard.cloned())
        {
            Some(origin) => {
                let read_input = read_input.unwrap_or_else(|| origin.clone());
                if !name.starts_with('\u{1}')
                    && matches!(origin.codegen_repr(), PhpType::Mixed | PhpType::TaggedScalar)
                {
                    self.guarded_union_types.entry(name.to_string()).or_insert_with(|| {
                        GuardedLocalStorage { ty: origin.clone(), coalesced: false }
                    });
                }
                self.narrowed_local_origins.insert(
                    name.to_string(),
                    NarrowedLocalOrigin {
                        origin,
                        read_input,
                        binding_revision,
                        view: Some(view.clone()),
                        // The REGION is new even when the entry inherits an outer origin, so a
                        // store the enclosing region already made does not follow it inward. It
                        // is still recorded on the enclosing entry, which comes back at
                        // `exit_flow_narrowing`.
                        stored_in_region: false,
                    },
                );
            }
            // `guard_narrowing` bails on an unbound plain variable, so this is the property and
            // synthetic-key shapes: nothing to measure a later store against, and recording an
            // absent origin would only make `merge_local_assignment_type` look one up in vain.
            None => {
                self.narrowed_local_origins.remove(name);
            }
        }
        SavedNarrowingOrigin { name: name.to_string(), previous }
    }

    /// Replaces the published view of an OPEN narrowing region, keeping its origin.
    ///
    /// An `if`/`elseif` chain narrows twice per guarded clause: to the guard's target for its own
    /// body, then to the COMPLEMENT for every clause after it and the final `else`. Both are the
    /// guard's view of the value rather than anything the region stored, so
    /// `if ($h !== false) { … } else { $h = []; }` — the same issue-#509 idiom written the other
    /// way round — has to be recognised on the complement side too.
    ///
    /// `stored_in_region` deliberately SURVIVES this. The complement is a fresh fact about the
    /// `else` path, but a store the then-branch made is still a store the construct made, and
    /// that is what the enclosing region has to hear about. It also fires for a single-clause
    /// `if` with nothing after it, where the "rest of the chain" is empty — which is how
    /// clearing only `view` let a nested store's effect evaporate before `exit_flow_narrowing`
    /// could see it.
    pub fn republish_flow_narrowing(&mut self, name: &str, view: &PhpType) {
        if !name.starts_with('\u{1}') && stmt_check::type_is_definitely_non_null(view) {
            self.definitely_bound_locals.insert(name.to_string());
        }
        if let Some(entry) = self.narrowed_local_origins.get_mut(name) {
            entry.view = Some(view.clone());
        }
    }

    /// Records that a guarded region has bound `name` itself, which ends the guard view: from
    /// here on the environment entry is the region's own fact and an assignment measures itself
    /// against it in the ordinary way.
    ///
    /// The store also ends any proof recorded for the name in `proven_local_views`. Otherwise
    /// a no-op for a name no guard has narrowed, which is every name most of the time.
    pub fn record_store_over_flow_narrowing(&mut self, name: &str) {
        self.end_local_proof(name);
        if let Some(entry) = self.narrowed_local_origins.get_mut(name) {
            self.next_guard_binding_revision += 1;
            entry.binding_revision = self.next_guard_binding_revision;
            entry.view = None;
            entry.stored_in_region = true;
        }
    }

    /// Closes a region opened by [`Checker::enter_flow_narrowing`]. Regions opened in order must
    /// be closed in REVERSE order, the way the environment's own narrowings are restored.
    ///
    /// A store inside the closing region travels OUTWARD: the enclosing entry comes back with
    /// its view cleared. See [`NarrowedLocalOrigin::stored_in_region`] for why nesting would
    /// otherwise be a way around the rule.
    pub fn exit_flow_narrowing(&mut self, saved: SavedNarrowingOrigin) {
        let region = self
            .narrowed_local_origins
            .get(&saved.name)
            .map(|entry| (entry.stored_in_region, entry.binding_revision));
        match saved.previous {
            Some(mut entry) => {
                if let Some((true, revision)) = region {
                    entry.view = None;
                    entry.stored_in_region = true;
                    entry.binding_revision = revision;
                }
                self.narrowed_local_origins.insert(saved.name, entry);
            }
            None => {
                self.narrowed_local_origins.remove(&saved.name);
            }
        }
    }

    /// Drops every per-name fact the checker carries for a local whose binding just ended.
    ///
    /// The callable/reflection tables are keyed by variable name and outlive the type
    /// environment, so a killed (or re-bound) name must not keep answering with the signature,
    /// captures, or reflected class of the binding that is gone — that is how a stale
    /// `$f()` signature would survive an `unset($f)`.
    pub fn clear_local_binding_metadata(&mut self, name: &str) {
        self.record_loop_binding_end(name);
        self.guarded_union_types.remove(name);
        self.pending_ref_capture_invalidations.remove(name);
        self.boxed_parameter_locals.remove(name);
        self.array_push_capture_sites.remove(name);
        self.by_ref_captured_locals.remove(name);
        self.reference_element_locals.remove(name);
        self.invalidate_boxed_ref_alias_binding(name);
        self.closure_return_types.remove(name);
        self.callable_sigs.remove(name);
        self.callable_captures.remove(name);
        self.callable_array_targets.remove(name);
        self.mark_callable_array_target_write(name);
        self.first_class_callable_targets.remove(name);
        self.reflection_class_targets.remove(name);
        self.foreach_key_locals.remove(name);
        self.end_local_proof(name);
    }

    /// Ends a retained local read view before a store or rebinding chooses its new contract.
    pub fn invalidate_local_flow_narrowing(&mut self, name: &str, env: &mut TypeEnv) {
        let origin = self.guarded_union_types.remove(name).map(|origin| origin.ty).or_else(|| {
            self.narrowed_local_origins.get(name)
                .filter(|origin| origin.view.is_some()).map(|origin| origin.origin.clone())
        });
        if let Some(origin) = origin {
            env.insert(name.to_string(), origin);
        }
        self.record_store_over_flow_narrowing(name);
    }

    /// Ends a read guard and drops retained storage when an effect installs a wider layout.
    pub fn record_local_storage_effect(&mut self, name: &str, ty: &PhpType) {
        let retain = self.guarded_union_types.get(name).is_some_and(|storage| {
            self.merged_assignment_type(&storage.ty, ty).as_ref() == Some(&storage.ty)
        });
        if !retain {
            self.guarded_union_types.remove(name);
        }
        self.record_store_over_flow_narrowing(name);
    }

    /// Restores read-fact provenance after a conditional region when its storage did not change.
    pub fn restore_guarded_storage_provenance(&mut self, saved: &HashMap<String, GuardedLocalStorage>) {
        for (name, previous) in saved {
            if let Some(current) = self.guarded_union_types.get_mut(name) {
                if current.ty == previous.ty {
                    current.coalesced = previous.coalesced;
                }
            }
        }
    }

    /// Ends the current binding's managed-cell provenance and records conditional uncertainty.
    pub fn invalidate_boxed_ref_alias_binding(&mut self, name: &str) {
        self.boxed_ref_aliased_locals.remove(name);
        for invalidations in &mut self.conditional_boxed_ref_invalidations {
            invalidations.insert(name.to_string());
        }
    }

    /// Records that one local's callable-array target fact was assigned or invalidated.
    pub fn mark_callable_array_target_write(&mut self, name: &str) {
        self.next_callable_array_target_version =
            self.next_callable_array_target_version.wrapping_add(1);
        self.callable_array_target_versions.insert(
            name.to_string(),
            self.next_callable_array_target_version,
        );
    }

    /// Records that a reference was taken to the storage `expr` names, so the local at the root
    /// of its access chain is reference-aliased for the rest of the body.
    ///
    /// Covers a by-reference call argument and a `=&` source alike. The reference can escape
    /// through the callee (stored in a property, captured by a closure it creates), so the
    /// alias is permanent rather than scoped to the call. Walking the whole chain is
    /// deliberate: a reference to `$a[0]` or `$o->p` keeps `$a` / `$o` alive too.
    ///
    /// The unwrapping arms are kept in step with `mixed_storage_scan::disqualify_root`, which asks
    /// the same question about the same expressions: `sort(...$args)`, `sort(@$a)` and
    /// `sort(array: $a)` all reach the local behind the wrapper, and a shape one walker sees
    /// through while the other stops at is exactly how the checker and the pre-scan drift apart.
    pub fn record_reference_alias_root(&mut self, expr: &Expr) {
        self.record_reference_alias_root_with_origin(expr, true);
    }

    /// Records the local a reference element of an array literal is taken from.
    ///
    /// `place` is the operand of `&`. A place inside the local (`&$x[0]`) counts as well: a
    /// write through the element can turn a null or scalar `$x` into an array. A property
    /// place does not, because a write through `$x->p` cannot rebind `$x` itself.
    pub fn record_reference_element_local(&mut self, place: &Expr) {
        let mut current = place;
        while let ExprKind::ArrayAccess { array: base, .. } | ExprKind::ErrorSuppress(base) = &current.kind {
            current = base;
        }
        if let ExprKind::Variable(name) = &current.kind {
            self.reference_element_locals.insert(name.clone());
        }
    }

    /// Records a registry builtin's by-reference argument without treating it as an escaped cell.
    pub fn record_builtin_reference_alias_root(&mut self, expr: &Expr) {
        self.record_reference_alias_root_with_origin(expr, false);
    }

    /// Returns whether a local at an indexed receiver's root has a non-builtin reference alias.
    pub fn local_has_non_builtin_reference_alias(&self, expr: &Expr) -> bool {
        self.local_root_is_in_set(expr, &self.non_builtin_ref_aliased_locals)
    }

    /// Returns whether a local at an indexed receiver's root belongs to an explicit `=&` group.
    pub fn local_has_ref_assign_alias(&self, expr: &Expr) -> bool {
        self.local_root_is_in_set(expr, &self.ref_assign_aliased_locals)
    }

    /// Returns whether an earlier closure in this body can still read the receiver's native layout.
    pub fn local_has_prior_array_capture(&self, expr: &Expr) -> bool {
        let mut current = expr;
        while let ExprKind::ArrayAccess { array, .. }
        | ExprKind::NamedArg { value: array, .. }
        | ExprKind::ErrorSuppress(array) = &current.kind { current = array; }
        matches!(&current.kind, ExprKind::Variable(name) if self.array_push_capture_sites.contains_key(name))
    }

    /// Returns whether the local at an expression's root belongs to `names`.
    fn local_root_is_in_set(&self, expr: &Expr, names: &HashSet<String>) -> bool {
        let mut current = expr;
        while let ExprKind::ArrayAccess { array: value, .. }
        | ExprKind::NamedArg { value, .. }
        | ExprKind::ErrorSuppress(value) = &current.kind
        {
            current = value;
        }
        matches!(&current.kind, ExprKind::Variable(name)
            if names.contains(name))
    }

    /// Records the local root of an explicit `=&` source.
    pub fn record_ref_assign_alias_root(&mut self, expr: &Expr) {
        let mut current = expr;
        while let ExprKind::ArrayAccess { array: value, .. }
        | ExprKind::PropertyAccess { object: value, .. }
        | ExprKind::NullsafePropertyAccess { object: value, .. }
        | ExprKind::DynamicPropertyAccess { object: value, .. }
        | ExprKind::NullsafeDynamicPropertyAccess { object: value, .. }
        | ExprKind::ErrorSuppress(value)
        | ExprKind::NamedArg { value, .. } = &current.kind
        {
            current = value;
        }
        if let ExprKind::Variable(name) = &current.kind {
            self.ref_assign_aliased_locals.insert(name.clone());
        }
    }

    /// Records the local root of a reference-producing expression and its origin category.
    fn record_reference_alias_root_with_origin(&mut self, expr: &Expr, non_builtin: bool) {
        let mut current = expr;
        loop {
            match &current.kind {
                ExprKind::Variable(name) => {
                    self.ref_aliased_locals.insert(name.clone());
                    if non_builtin {
                        self.non_builtin_ref_aliased_locals.insert(name.clone());
                    }
                    return;
                }
                ExprKind::ArrayAccess { array: base, .. }
                | ExprKind::PropertyAccess { object: base, .. }
                | ExprKind::NullsafePropertyAccess { object: base, .. }
                | ExprKind::DynamicPropertyAccess { object: base, .. }
                | ExprKind::NullsafeDynamicPropertyAccess { object: base, .. }
                | ExprKind::Spread(base)
                | ExprKind::ErrorSuppress(base)
                | ExprKind::NamedArg { value: base, .. } => current = base,
                _ => return,
            }
        }
    }

    /// Records every argument of a call whose callee the checker could NOT resolve to a signature
    /// as reference-aliased, so none of the locals behind them stays kill/retype eligible.
    ///
    /// A `$cb($a)` on a signatureless `callable`, a variable function (`$f = "sort"; $f($a);`), a
    /// dynamic constructor or a runtime-dispatched method has no `ref_params` to consult: the
    /// callee may bind `$a` by reference, and a reference can escape. Ending or re-binding the
    /// local then abandons storage the callee still points into, so the conservative answer is the
    /// only sound one — and it is the answer `mixed_storage_scan::disqualify_call_arguments`
    /// already gives on exactly these shapes. Losing eligibility costs nothing but the feature:
    /// the kill degrades to the pre-feature null store, the retype to the pre-feature error.
    ///
    /// Only for UNRESOLVABLE callees. A known signature records its aliases per parameter through
    /// [`Checker::record_reference_alias_root`] at the by-ref slots alone, and must keep doing so —
    /// blanket-disqualifying a resolved by-VALUE call would take the feature away from the
    /// ordinary case it exists for.
    pub fn record_unresolved_callee_argument_aliases(&mut self, args: &[Expr]) {
        for arg in args {
            self.record_reference_alias_root(arg);
            let mut value = arg;
            while let ExprKind::NamedArg { value: inner, .. }
                | ExprKind::ErrorSuppress(inner) = &value.kind
            {
                value = inner;
            }
            let ExprKind::Variable(name) = &value.kind else {
                continue;
            };
            // The call-site promotion below changes this local to a rebindable Mixed cell.
            // Keep the checker environment aligned with that storage after the call so a
            // later assignment writes through the cell instead of being rejected as a change
            // from the pre-call concrete type. `unset()` clears this provenance normally.
            self.boxed_ref_aliased_locals.insert(name.clone());
            if value.span.identifies_a_node() {
                self.boxed_reference_promotion_sites
                    .entry((self.current_loop_storage_scope.clone(), value.span))
                    .or_default()
                    .insert(name.clone());
            }
        }
    }
}

/// Options controlling type-checker behavior beyond its default permissive rules.
///
/// Threaded from `CliConfig::strict_locals` (the `--strict-locals` flag) down to the
/// `Checker`. All fields default to today's behavior, so a caller that does not opt in
/// (`CheckOptions::default()`) sees no change.
#[derive(Debug, Clone, Copy, Default)]
pub struct CheckOptions {
    /// Make an incompatible local retype (e.g. a variable assigned `int` then later
    /// `string`) a compile error instead of a warning.
    pub strict_locals: bool,
}


/// Returns whether a called name is PHP's `unset`, the only builtin that ends a local binding.
///
/// ONE recogniser for all three sides of the feature — the pre-scan's disqualification
/// (`mixed_storage_scan`), the kill itself (`inference::expr::effects`) and the ambiguity pass's
/// node tally (`binding_decision_ambiguity`). They have to agree exactly: a name the scan does not
/// see as `unset`-mentioned can be marked while the kill still fires on it, and a kill the tally
/// does not count is a decision nothing checks for ambiguity.
///
/// `php_symbol_key` is an ASCII lowercase, so this comparison gives that key's answer without the
/// `String` it would allocate at every call node the pre-scan walks.
pub fn is_unset_call(name: &str) -> bool {
    name.trim_start_matches('\\').eq_ignore_ascii_case("unset")
}

/// Records an access violation that must lower to a catchable exception throw.
///
/// Refuses a span that identifies no single node. `throw_access_sites` is read back by lowering
/// as `get(&span)` for the node being lowered, so an entry filed under a span many nodes share
/// turns ALL of them into throws — a `$this->prop = ...` in an unrelated class would start
/// raising "Cannot modify readonly property".
///
/// That is reachable, not theoretical. Every node the `synthetic_class` builders produce carries
/// `Span::dummy()`, the PDO prelude declares `public readonly string $queryString` and writes it,
/// and the write is allowed only by an `internal_pdo_statement_initializer` special case in
/// `check_property_assignment`. The day that case stops matching, the violation would be filed
/// under the shared dummy span rather than reported. Failing the build is the right answer there:
/// a readonly violation inside a compiler-generated prelude is a compiler bug, not user code to
/// diagnose at run time.
///
/// Takes the map rather than the `Checker` so a caller already holding a borrow of another field
/// — `self.classes`, at both current call sites — can still record.
pub fn record_throw_access_site(
    sites: &mut HashMap<(String, Span), ThrowAccessInfo>,
    scope: &str,
    span: Span,
    info: ThrowAccessInfo,
) {
    debug_assert!(
        span.line != 0,
        "throw-access site at a span that names no node ({:?}). Lowering would attach this throw \
         to every other node sharing the span.",
        info.kind,
    );
    if span.line == 0 {
        return;
    }
    sites.insert((scope.to_string(), span), info);
}


/// Runs the type checker on `program` for the given `target` with default
/// `CheckOptions`, returning a `CheckResult` on success or a `CompileError` on failure.
/// Delegates to `check_types_with_options`; see it for the full behavior.
///
/// Only reachable through `result::check`/`check_with_target` (both of which now go through
/// `*_with_options`) and a unit test, so this is dead code outside of tests.
#[allow(dead_code)]
pub fn check_types(
    program: &Program,
    target: Target,
) -> Result<CheckResult, CompileError> {
    check_types_with_options(
        program,
        target,
        CheckOptions::default(),
        &elephc_resolver::generics::GenericContext::default(),
    )
}

/// Runs the type checker on `program` for the given `target` and `options`,
/// returning a `CheckResult` on success or a `CompileError` on failure. The checker
/// validates types, resolves declarations, infers return types, and collects warnings.
/// Abstract return types are propagated from concrete implementations before returning.
pub fn check_types_with_options(
    program: &Program,
    target: Target,
    options: CheckOptions,
    generics: &elephc_resolver::generics::GenericContext,
) -> Result<CheckResult, CompileError> {
    // Every `check*` spelling funnels through here, so this is the one place the checker needs
    // the stack its own recursion depth implies (issue #686).
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| {
        check_types_on_compiler_stack(program, target, options, generics)
    })
}

/// The checker body, running on the stack [`check_types_with_options`] established.
fn check_types_on_compiler_stack(
    program: &Program,
    target: Target,
    options: CheckOptions,
    generics: &elephc_resolver::generics::GenericContext,
) -> Result<CheckResult, CompileError> {
    let (mut checker, global_env) = driver::check_types_impl(program, target, options, generics)?;

    // Generic class instantiation happened before this checker ran, and on purpose: its type
    // arguments are written, not inferred. What it could NOT do is decide whether `User`
    // satisfies `T : Entity` — that is a subtyping question, and the class table that answers it
    // exists only here. `check_types_impl` already answered every obligation it could before
    // the bodies; this answers the ones it deferred, against the final interface lists.
    checker.verify_class_type_argument_bounds(&generics.class_type_argument_bounds)?;

    propagate_abstract_return_types(&mut checker);
    apply_reference_property_promotions(&mut checker);
    clone_override_storage::widen_clone_override_property_storage(&mut checker);
    clone_override_storage::widen_property_unset_storage(&mut checker);
    scope_dynamic_storage::reserve_scope_dynamic_property_storage(&mut checker);
    validate_magic_method_contracts(&checker)?;
    core_attributes::validate(&checker)?;

    let mut warnings = crate::warnings::collect_warnings(program);
    warnings.extend(checker.warnings);
    // The warnings that belong to a local-binding decision, appended once the last walk has
    // settled which decisions actually survive. Sorted by position (then message) because they
    // come out of a hash map — the order has to be the same on every run.
    let mut decision_warnings: Vec<elephc_core::errors::CompileWarning> =
        std::mem::take(&mut checker.binding_decision_warnings)
            .into_values()
            .collect();
    decision_warnings.sort_by(|left, right| {
        (left.span.line, left.span.col, &left.message).cmp(&(
            right.span.line,
            right.span.col,
            &right.message,
        ))
    });
    warnings.extend(decision_warnings);
    let function_attribute_names = checker.fn_decls
        .iter()
        .map(|(name, decl)| (name.clone(), collect_attribute_names(&decl.attributes)))
        .collect();
    let function_attribute_args = checker.fn_decls
        .iter()
        .map(|(name, decl)| (name.clone(), collect_attribute_args(&decl.attributes)))
        .collect();
    let return_alias_summaries = crate::collect_return_alias_summaries(program);
    dedupe_warnings(&mut warnings);

    // A decision key that names more than one syntactic site would let EIR lowering re-bind a
    // local the checker never approved — silently, and with the wrong answer. Reject it here so
    // the checker and lowering agree on exactly which programs are accepted.
    binding_decision_ambiguity::reject_ambiguous_local_binding_decisions(
        program,
        &checker.local_bind_kill_sites,
        &checker.local_ref_detach_sites,
        &checker.retired_ref_detach_sites,
        &checker.local_retype_sites,
        &checker.mixed_storage_store_sites,
        &checker.retired_mixed_storage_store_sites,
    )?;

    Ok(CheckResult {
        trait_collision_defaults: std::mem::take(&mut checker.trait_property_origins.collision_defaults),
        class_binding: std::mem::take(&mut checker.trait_property_origins.binding),
        requested_instantiations: checker.requested_instantiations,
        requested_promotable_clones: checker.requested_promotable_clones,
        generic_call_sites: checker.generic_call_sites,
        requested_class_instantiations: checker.requested_class_instantiations,
        requested_method_instantiations: checker.requested_method_instantiations,
        generic_method_sites: checker.generic_method_sites,
        generic_new_sites: checker.generic_new_sites,
        program_contains_eval: checker.program_contains_eval,
        program_can_hydrate_objects: checker.program_can_hydrate_objects,
        program_names_unserialize: checker.program_names_unserialize,
        native_defined_constants: checker.native_defined_constants,
        global_env,
        functions: checker.functions,
        function_attribute_names,
        function_attribute_args,
        callable_param_sigs: checker.callable_param_sigs,
        declared_callable_names: checker.declared_callable_names,
        return_alias_summaries,
        callable_return_sigs: checker.callable_return_sigs,
        callable_array_return_sigs: checker.callable_array_return_sigs,
        interfaces: checker.interfaces,
        classes: checker.classes,
        enums: checker.enums,
        packed_classes: checker.packed_classes,
        extern_functions: checker.extern_functions,
        extern_classes: checker.extern_classes,
        extern_globals: checker.extern_globals,
        required_libraries: checker.required_libraries,
        runtime_bridge_libraries: checker.runtime_bridge_libraries,
        callable_builtin_libraries: checker.callable_builtin_libraries,
        warnings,
        throw_access_sites: checker.throw_access_sites,
        builtin_call_types: checker.builtin_call_types,
        closure_generator_spans: checker.closure_generator_spans,
        closure_param_hints: checker.closure_param_hints,
        keyed_variadic_closures: checker.keyed_variadic_closures,
        array_push_property_plans: checker.array_push_property_plans,
        member_receiver_types: checker.member_receiver_types,
        array_append_element_types: checker.array_append_element_types,
        element_value_views: checker.element_value_views,
        local_value_read_types: checker.local_value_read_types,
        boxed_reference_promotion_sites: checker.boxed_reference_promotion_sites,
        buffer_read_sites: checker.buffer_read_observations.into_iter()
            .filter_map(|(span, buffer)| buffer.then_some(span)).collect(),
        scalar_guard_arg_sites: checker.scalar_guard_arg_sites,
        branch_boxed_store_sites: checker.regex_output_rebind_sites.into_iter()
            .map(|(span, _)| span).collect(),
        nullable_property_read_sites: checker.nullable_property_read_sites,
        first_class_builtin_call_types: checker.first_class_builtin_call_types,
        loop_storage_types: checker.loop_storage_types,
        string_incdec_locals: checker.string_incdec_locals,
        typed_scalar_store_sites: checker.typed_scalar_store_sites,
        local_bind_kill_sites: checker.local_bind_kill_sites,
        local_ref_detach_sites: checker.local_ref_detach_sites,
        local_retype_sites: checker.local_retype_sites,
        mixed_storage_store_sites: checker.mixed_storage_store_sites,
        sparse_key_write_sites: checker.sparse_key_write_sites,
        array_layout_change_sites: checker.array_layout_change_sites,
        promotable_arrays: checker.promotable_arrays,
    })
}

/// Removes duplicate warnings emitted by repeated checker stabilization passes.
///
/// The first occurrence is preserved so diagnostic order stays stable; duplicates are keyed by
/// source span and message, matching the user-visible warning identity.
fn dedupe_warnings(warnings: &mut Vec<elephc_core::errors::CompileWarning>) {
    let mut seen = HashSet::new();
    warnings.retain(|warning| {
        seen.insert((
            warning.span.line,
            warning.span.col,
            warning.message.clone(),
        ))
    });
}


/// Applies recorded reference-property promotions to the class table after body checking.
///
/// A regular property that had a reference taken (`$x = &$obj->prop`, or returned by
/// reference) must be treated as a reference property by codegen so every access lowers
/// through its ref-cell. Promotion is applied to the declaring class and every class that
/// inherits the property, keeping the runtime representation consistent across the
/// hierarchy. Exact Mixed constructor-promoted references also acquire an object owner;
/// other constructor-promoted payloads retain their existing representation. Owned cells are recorded
/// in `owned_reference_properties` so the object allocates and frees them.
fn apply_reference_property_promotions(checker: &mut Checker) {
    {
        let contains_eval = checker.program_contains_eval;
        let classes = &checker.classes;
        let candidates = classes.iter().flat_map(|(name, info)| {
            info.properties.iter().enumerate().filter_map(move |(index, (property, ty))| {
                let declaring = info.property_declaring_classes.get(property).unwrap_or(name);
                (ty == &PhpType::Mixed && info.visible_property_index(property) == Some(index)
                    && info.property_slot_is_declared(index, property)
                    && ((!info.reference_properties.contains(property) && contains_eval)
                        || (info.reference_properties.contains(property)
                            && info.promoted_properties.contains(property)))
                    && !info.readonly_properties.contains(property)
                    && !info.property_set_visibilities.contains_key(property)
                    && info.property_hooks.get(property).is_none_or(|hooks| !hooks.any())
                    && classes.get(declaring).is_some_and(|owner| !owner.is_internal))
                    .then(|| (name.clone(), property.clone()))
            })
        }).collect::<Vec<_>>();
        checker.reference_property_promotions.extend(candidates);
    }
    let widenings = std::mem::take(&mut checker.reference_property_storage_widenings);
    for (access_class, prop) in widenings {
        let mut declaring = checker.classes
            .get(&access_class)
            .and_then(|info| info.property_declaring_classes.get(&prop).cloned())
            .unwrap_or_else(|| access_class.clone());
        // A subclass may redeclare the untyped property (with its own default). PHP keeps
        // one property for the whole hierarchy, so widening only the class the access names
        // desynchronises every redeclaration below it: an inherited method would read a
        // slot whose representation no longer matches the method's lowering. Start from the
        // topmost declaration and widen every untyped slot in that subtree.
        // A PRIVATE declaration is a property of its own: a child that redeclares the same
        // name gets a separate slot, so widening one must not cross into the other.
        let declares_private = |name: &str| {
            checker.classes
                .get(name)
                .and_then(|info| info.property_visibilities.get(&prop))
                .is_some_and(|visibility| *visibility == elephc_chopper::syntax::parser::ast::Visibility::Private)
        };
        if !declares_private(&declaring) {
            while let Some(parent) = checker.classes
                .get(&declaring)
                .and_then(|info| info.parent.clone())
            {
                // A parent that only INHERITS the property still shares the slot: jump through
                // it to the ancestor that declares it instead of stopping the walk at the
                // immediate parent.
                let Some(owner) = checker.classes
                    .get(&parent)
                    .and_then(|info| info.property_declaring_classes.get(&prop).cloned())
                else {
                    break;
                };
                if owner == declaring || declares_private(&owner) {
                    break;
                }
                declaring = owner;
            }
        }
        let hierarchy: HashSet<String> = checker.classes
            .keys()
            .filter(|name| {
                let mut current = Some(name.as_str());
                let mut seen = HashSet::new();
                while let Some(name) = current {
                    if name == declaring {
                        return true;
                    }
                    if !seen.insert(name) {
                        break;
                    }
                    current = checker.classes
                        .get(name)
                        .and_then(|info| info.parent.as_deref());
                }
                false
            })
            .cloned()
            .collect();
        for (name, info) in checker.classes.iter_mut() {
            if !hierarchy.contains(name) {
                continue;
            }
            let Some(slot) = info.visible_property_index(&prop) else {
                continue;
            };
            if info.property_slot_is_declared(slot, &prop)
                || info.property_slot_is_reference(slot, &prop)
                || !info
                    .property_declaring_classes
                    .get(&prop)
                    .is_some_and(|decl| hierarchy.contains(decl))
            {
                continue;
            }
            info.properties[slot].1 = PhpType::Mixed;
        }
    }
    let promotions = std::mem::take(&mut checker.reference_property_promotions);
    for (access_class, prop) in promotions {
        let declaring = checker.classes
            .get(&access_class)
            .and_then(|info| info.property_declaring_classes.get(&prop).cloned())
            .unwrap_or_else(|| access_class.clone());
        let Some(slot) = checker.classes.get(&declaring)
            .and_then(|info| info.visible_property_index(&prop)) else { continue; };
        let owned_constructor_reference = checker.classes.get(&declaring).is_some_and(|info| {
            info.properties[slot].1 == PhpType::Mixed && info.promoted_properties.contains(&prop)
        });
        let descendants = checker.classes.keys().filter(|name| {
            let mut current = Some(name.as_str());
            let mut seen = HashSet::new();
            while let Some(name) = current {
                if name == declaring { return true; }
                if !seen.insert(name) { break; }
                current = checker.classes.get(name).and_then(|info| info.parent.as_deref());
            }
            false
        }).cloned().collect::<Vec<_>>();
        for name in descendants {
            let info = checker.classes.get_mut(&name).unwrap();
            if info.properties.get(slot).is_none_or(|(name, _)| name != &prop) { continue; }
            // Raw constructor cells keep their existing borrowed payload ABI.
            if info.property_slot_is_reference(slot, &prop)
                && !info.property_slot_owns_reference(slot)
                && !owned_constructor_reference { continue; }
            info.property_reference_slots.resize(info.properties.len(), false);
            info.property_reference_slots[slot] = true;
            info.owned_reference_property_slots.insert(slot);
            if info.visible_property_index(&prop) == Some(slot) {
                info.reference_properties.insert(prop.clone());
                info.owned_reference_properties.insert(prop.clone());
            }
        }
    }
}

#[cfg(test)]
mod throw_access_site_tests {
    use super::record_throw_access_site;
    use elephc_chopper::syntax::span::Span;
    use crate::{ThrowAccessInfo, ThrowAccessKind};
    use std::collections::HashMap;

    /// Builds a readonly write violation for throw-site identity regression tests.
    fn readonly_violation(span: Span) -> ThrowAccessInfo {
        ThrowAccessInfo {
            span,
            kind: ThrowAccessKind::ReadonlyProperty {
                class_name: "PDOStatement".to_string(),
                property: "queryString".to_string(),
                initialization_error: None,
            },
        }
    }

    /// A violation the checker CAN locate is recorded, keyed by where it happened.
    #[test]
    fn a_located_violation_is_recorded() {
        let mut sites = HashMap::new();
        let span = Span::new(7, 3);
        record_throw_access_site(&mut sites, "Base::run", span, readonly_violation(span));
        assert_eq!(sites.len(), 1);
        assert!(sites.contains_key(&("Base::run".to_string(), span)));
    }

    /// A violation the checker CANNOT locate never becomes a key.
    ///
    /// Debug builds abort on it instead — a compiler-generated node that violates readonly is a
    /// compiler bug — so this covers the release behaviour, which is to degrade to silence
    /// rather than attach the throw to every other node carrying the same dummy span.
    #[cfg(not(debug_assertions))]
    #[test]
    fn an_unlocatable_violation_never_becomes_a_key() {
        let mut sites = HashMap::new();
        record_throw_access_site(
            &mut sites,
            "Base::run",
            Span::dummy(),
            readonly_violation(Span::dummy()),
        );
        assert!(sites.is_empty());
    }
}

impl Checker {
    /// Records an external link library required on every target.
    pub fn require_builtin_library(&mut self, library: &str) {
        self.require_builtin_library_identity(library);
        if !self.runtime_bridge_libraries.iter().any(|lib| lib == library) {
            self.runtime_bridge_libraries.push(library.to_string());
        }
    }

    /// Records a link library whose call site may lower natively without its runtime.
    ///
    /// The library still joins the link plan, so `extension_loaded()` reports its PHP
    /// extension, but it is not listed as a bridge whose runtime this call reaches.
    pub fn require_builtin_library_identity(&mut self, library: &str) {
        if !self.required_libraries.iter().any(|lib| lib == library) {
            self.required_libraries.push(library.to_string());
        }
    }

    /// Records that a macOS target requires the given shared library.
    ///
    /// No-op on non-macOS targets. Used for libraries that live in libc on
    /// Linux (glibc/musl) but need explicit linkage on macOS — e.g. `iconv`.
    pub fn require_macos_builtin_library(&mut self, library: &str) {
        if self.target.platform == elephc_codegen_support::platform::Platform::MacOS
            && !self.required_libraries.iter().any(|lib| lib == library)
        {
            self.required_libraries.push(library.to_string());
        }
    }

    /// Records the link requirements of a builtin reached through first-class callable syntax.
    ///
    /// A direct call records them while checking its arguments, but `iconv_strlen(...)`
    /// never takes that path even though the emitted callable wrapper references the same
    /// bridge entry points. A first-class callable has no arguments to inspect, so a
    /// source-dependent resolver is asked with an empty argument list, which is exactly
    /// the conservative branch every resolver already answers for a non-literal argument.
    pub fn require_first_class_callable_builtin_libraries(&mut self, name: &str) {
        let Some(def) = elephc_builtins::registry::lookup(name) else {
            return;
        };
        let requirements = match def.spec.semantics.requirements {
            elephc_builtins::semantics::BuiltinRequirements::Static(requirements) => {
                requirements.to_vec()
            }
            elephc_builtins::semantics::BuiltinRequirements::Shared(resolve) => {
                resolve(&elephc_builtins::semantics::BuiltinRequirementInput { args: &[] })
            }
        };
        for requirement in requirements {
            match requirement {
                elephc_builtins::semantics::BuiltinRequirement::Bridge(library)
                | elephc_builtins::semantics::BuiltinRequirement::SystemLibrary(library) => {
                    self.require_builtin_library(library);
                    self.record_callable_builtin_library(library);
                }
                elephc_builtins::semantics::BuiltinRequirement::BridgeIdentity(library) => {
                    self.require_builtin_library_identity(library);
                    self.record_callable_builtin_library(library);
                }
                elephc_builtins::semantics::BuiltinRequirement::MacOsLibrary(library) => {
                    self.require_macos_builtin_library(library);
                    self.record_callable_builtin_library(library);
                }
                elephc_builtins::semantics::BuiltinRequirement::RuntimeFeature(_) => {}
            }
        }
    }

    /// Records a library a callable builtin reference requires, so dead-code pruning, whose
    /// usage scan sees only direct calls, never unlinks it.
    fn record_callable_builtin_library(&mut self, library: &str) {
        if !self.callable_builtin_libraries.iter().any(|lib| lib == library) {
            self.callable_builtin_libraries.push(library.to_string());
        }
    }

    /// Type-checks a PHP builtin function call, returning the inferred return type or `None` if unhandled.
    pub fn check_builtin(
        &mut self,
        name: &str,
        args: &[Expr],
        span: elephc_chopper::syntax::span::Span,
        env: &TypeEnv,
    ) -> Result<Option<PhpType>, CompileError> {
        // `isset`/`unset` are lazy language constructs: their operands may be an
        // undeclared property routed to `__isset`/`__unset`, which must not be
        // eagerly inferred by argument normalization. Their handlers inspect the
        // raw operands directly.
        let builtin_key = elephc_chopper::syntax::names::php_symbol_key(name.trim_start_matches('\\'));
        if self.target.is_ios() && elephc_preludes::sysv_prelude::is_host_function(&builtin_key)
            && !self.has_function_decl_folded(name)
        {
            return Err(CompileError::new(span, &format!(
                "{name}() is host-only and unavailable on {}", self.target
            )));
        }
        // The declaration lookup scans every declared function, so it runs last: almost every
        // builtin is available on the target, which settles the condition without it.
        if elephc_builtins::registry::lookup(name).is_some()
            && !catalog::builtin_is_available_for_target(name, self.target)
            && self.has_function_decl_folded(name)
        {
            return Ok(None);
        }
        // `--strict-php` hides extension builtins entirely: the call must fall
        // through to user-function resolution and the standard undefined-function
        // diagnostics, mirroring PHP where these names do not exist. This must
        // run before argument normalization so the hidden builtin's signature is
        // never applied to the call.
        if catalog::strict_php_hidden_builtin(&builtin_key) {
            return Ok(None);
        }
        // A compiler-only builtin named in PHP source is no builtin at all: fall through to
        // the undefined-function diagnostic (`Checker::can_name_function_at`).
        if span.is_from_source() && catalog::compiler_only_builtin(&builtin_key) {
            return Ok(None);
        }
        let is_lazy_construct = matches!(builtin_key.as_str(), "isset" | "unset");
        // CUF accepts named variadic entries, then checks them against the callback.
        // Its own callback parameter must still obey duplicate and ordering rules.
        // `forward_static_call()` shares its callback handling but not this: php-src refuses
        // its unknown named parameters, which the builtin planner reports.
        let forwards_callback_names = builtin_key == "call_user_func";
        let normalized_args;
        let mut builtin_arg_plan = None;
        let args = if let Some(sig) =
            (!is_lazy_construct).then(|| elephc_core::signatures::builtin_call_sig(name)).flatten()
        {
            normalized_args = if forwards_callback_names {
                self.normalize_named_call_args(&sig, args, span, &format!("Builtin '{}'", name), env)?
            } else {
                let plan = self.plan_builtin_call_args(
                    &sig,
                    args,
                    span,
                    &format!("Builtin '{}'", name),
                    env,
                )?;
                let normalized = plan.normalized_args();
                builtin_arg_plan = Some(plan);
                normalized
            };
            normalized_args.as_slice()
        } else {
            args
        };
        // The source planner keeps indexed unpacks visible for runtime checks.
        // Builtin signatures count literal unpacked values instead of containers,
        // but only after the planner has validated ordering and named arguments.
        let static_positional_args = (!is_lazy_construct)
            .then(|| elephc_core::call_args::expand_planned_positional_spreads(args))
            .flatten();
        let args = static_positional_args.as_deref().unwrap_or(args);
        let mut spread_type_error = None;
        let indexed_spread_args = (!is_lazy_construct && !forwards_callback_names
            && elephc_core::signatures::builtin_call_sig(name)
                .is_some_and(|sig| !sig.ref_params.iter().any(|by_ref| *by_ref)))
            .then(|| elephc_core::call_args::coalesce_planned_indexed_spreads(args, |source| {
                match self.infer_type(source, env) {
                    Ok(ty) => matches!(ty.codegen_repr(), PhpType::Array(_)),
                    Err(error) => { spread_type_error = Some(error); false }
                }
            }))
            .flatten();
        if let Some(error) = spread_type_error {
            return Err(error);
        }
        let args = indexed_spread_args.as_deref().unwrap_or(args);

        if name == "eval" {
            // eval is not registry-backed, and argument normalization tolerates
            // zero-arg calls (trailing defaults are trimmed), so arity must be
            // enforced here before the fast-path return.
            if args.len() != 1 {
                return Err(CompileError::new(span, "eval() takes exactly 1 argument"));
            }
            // The magician archive contains the encoding-aware `mb_strlen()` implementation;
            // macOS exposes iconv through a separate system library while Linux keeps it in libc.
            self.require_macos_builtin_library("iconv");
            // Eval can select any generated method or constructor by a runtime string. Magician
            // collects every source variadic in a boxed-Mixed array, so the native frame must use
            // that same storage even when PHP declared a narrower element type. The declaration's
            // type expression remains authoritative for per-element coercion and Reflection.
            self.promote_eval_native_variadic_containers()?;
            self.infer_type(&args[0], env)?;
            return Ok(Some(PhpType::Mixed));
        }

        // Registry-backed builtins use their spec for arity, requirements,
        // validation, and result typing. Only compiler-resident language
        // constructs continue below this branch.
        if let Some(def) = elephc_builtins::registry::lookup(name) {
            // An unpack contributes its runtime entries, not one argument. Shared
            // validators accept unknown argument types and leave dynamic bounds to
            // EIR binding. Mbstring checker hooks also accept dynamic spreads;
            // other legacy hooks still require their fixed AST shape.
            let runtime_arity = builtin_arg_plan.as_ref().is_some_and(|plan| plan.has_spread_args())
                || args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_)));
            let runtime_arity = runtime_arity
                && (builtin_key.starts_with("mb_")
                    || !matches!(
                        def.spec.semantics.validation,
                        elephc_builtins::semantics::BuiltinValidation::CheckerHook { .. }
                    ));
            if !runtime_arity {
                elephc_builtins::registry::check_arity(name, args.len(), span)?;
            }
            if !catalog::builtin_is_available_for_target(name, self.target) {
                return Err(CompileError::new(
                    span,
                    &format!(
                        "{}() is not available for the {} target",
                        def.name, self.target
                    ),
                ));
            }
            // One authority for every builtin that declares a by-reference parameter. Several
            // builtins used to hand-roll this check, which is a catalogue: the ones nobody
            // wrote it for silently accepted a literal and ran, where PHP raises an Error.
            for (index, arg) in args.iter().enumerate() {
                if !def.ref_params.get(index).copied().unwrap_or(false) {
                    continue;
                }
                if matches!(
                    builtin_arg_plan
                        .as_ref()
                        .and_then(|plan| plan.regular_args.get(index)),
                    Some(elephc_core::call_args::PlannedRegularArg::Default(_))
                ) {
                    continue;
                }
                // `sort($a)`, `preg_match(..., $m)` and friends reach this local through its
                // storage, so the local is never kill/retype eligible in this body. Registry
                // builtins do not retain the cell, so this deliberately leaves the narrower
                // non-builtin alias set unchanged.
                //
                // Recorded BEFORE the spread bail-out below, not after it. `sort(...$args)` hands
                // the callee the very same by-reference parameter, so `$args` is aliased just as
                // surely; only the LVALUE-SHAPE diagnostic underneath has nothing to say about a
                // spread, which is what that bail-out is for.
                let can_widen_local = self.by_ref_argument_can_widen_local_to_mixed(arg)
                    || self.boxed_reference_promotion_pending(arg, span);
                self.record_builtin_reference_alias_root(arg);
                if matches!(arg.kind, ExprKind::Spread(_)) {
                    continue;
                }
                if self.is_builtin_by_ref_argument_lvalue(arg) {
                    if matches!(
                        def.spec.semantics.lowering,
                        elephc_builtins::semantics::BuiltinLowering::Runtime(
                            elephc_ir::RuntimeCallTarget::Function(elephc_ir::RuntimeFnId::ArrayUnshift)
                        )
                    ) {
                        self.promote_array_property_reference_slot(arg, env, true)?;
                    }
                    // A mixed reference can replace a guarded value and require a wider cell.
                    // Publish the same storage transition as an ordinary mixed-reference call.
                    if def.params.get(index).is_some_and(|(_, ty)| *ty == PhpType::Mixed)
                        && self.guarded_local_storage_type(arg, env)
                            .is_some_and(|storage| !Self::is_raw_non_null_contract(storage))
                    {
                        let actual = self.infer_type(arg, env)?;
                        let output = if def.spec.semantics.preserves_array_reference(index)
                            && (actual.is_php_array()
                                || matches!(actual, PhpType::Array(_) | PhpType::AssocArray { .. }))
                        {
                            PhpType::php_array()
                        } else {
                            PhpType::Mixed
                        };
                        self.require_boxed_by_ref_storage(
                            &output, &actual, arg, env, can_widen_local, false,
                            &format!("Builtin '{}'", name),
                            false,
                        )?;
                        self.record_boxed_reference_output(arg, &output, &actual, span, env, false)?;
                    }
                    if let Some((_, param_ty)) = def.params.get(index) {
                        self.widen_untyped_builtin_ref_property(arg, param_ty, env)?;
                    }
                    continue;
                }
                let param_name = def
                    .params
                    .get(index)
                    .map(|(param_name, _)| param_name.as_str())
                    .unwrap_or("arg");
                return Err(CompileError::new(
                    arg.span,
                    &format!(
                        "{}(): Argument #{} (${}) could not be passed by reference",
                        name,
                        index + 1,
                        param_name
                    ),
                ));
            }
            let requirement_input = elephc_builtins::semantics::BuiltinRequirementInput {
                args,
            };
            let requirements = match def.spec.semantics.requirements {
                elephc_builtins::semantics::BuiltinRequirements::Static(requirements) => {
                    requirements.to_vec()
                }
                elephc_builtins::semantics::BuiltinRequirements::Shared(resolve) => {
                    resolve(&requirement_input)
                }
            };
            for requirement in requirements {
                match requirement {
                    elephc_builtins::semantics::BuiltinRequirement::Bridge(library)
                    | elephc_builtins::semantics::BuiltinRequirement::SystemLibrary(library) => {
                        self.require_builtin_library(library);
                    }
                    elephc_builtins::semantics::BuiltinRequirement::BridgeIdentity(library) => {
                        self.require_builtin_library_identity(library);
                    }
                    elephc_builtins::semantics::BuiltinRequirement::MacOsLibrary(library) => {
                        self.require_macos_builtin_library(library);
                    }
                    elephc_builtins::semantics::BuiltinRequirement::RuntimeFeature(_) => {}
                }
            }
            if !matches!(
                def.spec.semantics.validation,
                elephc_builtins::semantics::BuiltinValidation::CheckerHook { .. }
            ) {
                let mut arg_types = Vec::with_capacity(args.len());
                for (index, arg) in args.iter().enumerate() {
                    // A never-declared variable at a by-reference parameter is created by the
                    // binding; reading it here would report `Undefined variable` before the
                    // callee can write it. Registry builtins whose pass-by-reference surface is
                    // provided by a synthetic prelude declaration (the Intl object entry points)
                    // hit this path instead of the shared user-call validator.
                    let undefined_by_ref = def.ref_params.get(index).copied().unwrap_or(false)
                        && !matches!(
                            builtin_arg_plan
                                .as_ref()
                                .and_then(|plan| plan.regular_args.get(index)),
                            Some(elephc_core::call_args::PlannedRegularArg::Default(_))
                        )
                        && matches!(&arg.kind, ExprKind::Variable(name) if !env.contains_key(name));
                    if undefined_by_ref {
                        let expected = def
                            .params
                            .get(index)
                            .map(|(_, ty)| ty.clone())
                            .unwrap_or(PhpType::Mixed);
                        self.record_undefined_by_ref_argument(arg, &expected, span);
                        arg_types.push(expected);
                        continue;
                    }
                    arg_types.push(self.infer_type(arg, env)?);
                }
                reject_array_at_string_param(name, &def.params, def.variadic.is_some(), args, &arg_types)?;
                let semantic_input = elephc_builtins::semantics::BuiltinSemanticInput {
                    name: &builtin_key,
                    args,
                    arg_types: &arg_types,
                    span,
                };
                if let elephc_builtins::semantics::BuiltinValidation::Shared(validate) =
                    def.spec.semantics.validation
                {
                    validate(&semantic_input)?;
                }
                let ret = match def.spec.semantics.result_type {
                    elephc_builtins::semantics::BuiltinResultType::Declared => {
                        def.return_type.clone()
                    }
                    elephc_builtins::semantics::BuiltinResultType::Shared(resolve) => {
                        resolve(&semantic_input)
                    }
                    elephc_builtins::semantics::BuiltinResultType::Checked => {
                        return Err(CompileError::new(
                            span,
                            "shared builtin validation must define a shared or declared result type",
                        ));
                    }
                };
                return Ok(Some(ret));
            }
            // Infer argument types unconditionally so that type-environment side effects
            // (variable narrowing, undefined-variable diagnostics, etc.) fire for every
            // registry builtin — including pure-data builtins that have no check hook.
            // Check hooks may still inspect inferred types; they should not call
            // infer_type again on the same args to avoid redundant inference.
            //
            // Exception: lazy checker hooks skip pre-inference so the hook can
            // control argument inference order (e.g., to supply object-element type hints
            // to an unannotated closure before `infer_type` is called on it). These hooks
            // are responsible for calling `infer_type` on each argument themselves.
            let elephc_builtins::semantics::BuiltinValidation::CheckerHook {
                check,
                lazy,
            } = def.spec.semantics.validation
            else {
                unreachable!("non-checker builtin returned from semantic validation branch");
            };
            if !lazy {
                // A contextual callback position is deliberately left to the hook, which
                // types the closure's unannotated parameters from the array element/key
                // before checking its body. Pre-inferring it here would check that body
                // once against the unhinted parameter fallback and reject valid PHP.
                let contextual = contextual_callback_arg_positions(name);
                for (idx, arg) in args.iter().enumerate() {
                    if contextual.contains(&idx) {
                        continue;
                    }
                    self.infer_type(arg, env)?;
                }
            }
            let mut cx = elephc_builtins::spec::BuiltinCheckCtx {
                checker: self,
                name,
                args,
                argument_plan: builtin_arg_plan.as_ref(),
                span,
                env,
            };
            let ret = check(&mut cx)?;
            return Ok(Some(ret));
        }

        if matches!(builtin_key.as_str(), "exit" | "die" | "empty" | "unset" | "isset") {
            return language_constructs::check(self, &builtin_key, args, span, env).map(Some);
        }
        Ok(None)
    }
}
