//! The slice of the root `Checker` that extracted crates (builtins registry, lowering helpers)
//! need. The root implements this for `Checker`; moved code holds `&mut dyn CheckerAccess`.

use std::collections::{HashMap, HashSet};

use elephc_chopper::syntax::parser::ast::*;
use elephc_chopper::syntax::parser::ast::CallableTarget;
use elephc_chopper::syntax::span::Span;
use elephc_core::builtin_semantics::FunctionSig;
use elephc_core::class_schema::ClassInfo;
use elephc_core::errors::{CompileError, CompileWarning};
use elephc_core::fn_decl::FnDecl;
use elephc_core::platform::Target;
use elephc_core::value_model::{PhpType, TypeEnv};

pub trait CheckerAccess {
    fn target(&self) -> &Target;
    fn fn_decls(&self) -> &HashMap<String, FnDecl>;
    fn functions(&self) -> &HashMap<String, FunctionSig>;
    fn constants(&self) -> &HashMap<String, PhpType>;
    fn strict_types(&self) -> bool;
    fn classes(&self) -> &HashMap<String, ClassInfo>;
    fn current_class(&self) -> &Option<String>;
    fn active_ref_params(&self) -> &HashSet<String>;
    fn active_globals(&self) -> &HashSet<String>;
    fn active_statics(&self) -> &HashSet<String>;
    fn eval_barrier_active(&self) -> bool;
    fn warnings(&self) -> &Vec<CompileWarning>;
    fn reference_property_promotions(&self) -> &HashSet<(String, String)>;
    fn boxed_ref_aliased_locals(&self) -> &HashSet<String>;
    fn local_parameter_names(&self) -> &HashSet<String>;
    fn boxed_parameter_locals(&self) -> &HashSet<String>;

    fn array_push_value_is_local(&self, value: &Expr, env: &TypeEnv) -> bool;
    fn ensure_pointer_type(&self, ty: &PhpType, span: Span, context: &str) -> Result<(), CompileError>;
    fn ensure_word_pointer_value(&self, ty: &PhpType, span: Span) -> Result<(), CompileError>;
    fn infer_closure_type_with_param_hints(
        &mut self,
        params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
        variadic: &Option<String>,
        variadic_by_ref: bool,
        variadic_type: &Option<TypeExpr>,
        return_type: &Option<TypeExpr>,
        body: &[Stmt],
        captures: &[String],
        capture_refs: &[String],
        expr: &Expr,
        env: &TypeEnv,
        param_hints: &[PhpType],
    ) -> Result<PhpType, CompileError>;
    fn infer_type(&mut self, expr: &Expr, env: &TypeEnv) -> Result<PhpType, CompileError>;
    fn initial_function_param_types(&mut self, name: &str, decl: &FnDecl) -> Result<Vec<(String, PhpType)>, CompileError>;
    fn local_has_non_builtin_reference_alias(&self, expr: &Expr) -> bool;
    fn local_has_prior_array_capture(&self, expr: &Expr) -> bool;
    fn normalize_pointer_target_type(&self, target_type: &str) -> Option<String>;
    fn normalize_union_type(&self, members: Vec<PhpType>) -> PhpType;
    fn object_type_implements_interface(&self, type_name: &str, interface_name: &str) -> bool;
    fn record_array_push_parent_storage(&mut self, receiver: &Expr, call_span: Span, env: &TypeEnv);
    fn record_scalar_guard_arg_site(&mut self, span: Span);
    fn resolve_closure_signature_with_param_hints(
        &mut self,
        params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
        variadic: &Option<String>,
        variadic_by_ref: bool,
        variadic_type: &Option<TypeExpr>,
        return_type: &Option<TypeExpr>,
        body: &[Stmt],
        captures: &[String],
        by_ref_return: bool,
        span: Span,
        env: &TypeEnv,
        param_hints: &[PhpType],
    ) -> Result<FunctionSig, CompileError>;
    fn resolve_expr_callable_sig(&mut self, expr: &Expr, env: &TypeEnv) -> Result<Option<FunctionSig>, CompileError>;
    fn resolve_first_class_callable_sig(&mut self, target: &CallableTarget, span: Span, env: &TypeEnv) -> Result<FunctionSig, CompileError>;

    fn specialize_first_class_callable_target(&mut self, target: &CallableTarget, args: &[Expr], span: Span, env: &TypeEnv) -> Result<FunctionSig, CompileError>;
    fn resolve_function_signature(&mut self, name: &str, decl: &FnDecl, param_types: Vec<(String, PhpType)>) -> Result<PhpType, CompileError>;
    fn record_array_push_reference_place(&mut self, receiver: &Expr, env: &TypeEnv) -> Result<bool, CompileError>;
    fn local_has_ref_assign_alias(&self, expr: &Expr) -> bool;
    fn infer_runtime_iterated_call_arg_types(&mut self, expr: &Expr, env: &TypeEnv) -> Result<(PhpType, PhpType), CompileError>;
    fn canonical_function_name_folded(&self, name: &str) -> Option<String>;
    fn array_push_runtime_spread_supported(&mut self, receiver: &Expr, receiver_ty: &PhpType, env: &TypeEnv) -> Result<bool, CompileError>;
    fn record_clone_override_destination(&mut self, object_ty: &PhpType);
    fn can_access_member( &self, declaring_class: &str, visibility: &Visibility, ) -> bool;
    fn canonical_extern_function_name_folded(&self, name: &str) -> Option<String>;
    fn check_builtin( &mut self, name: &str, args: &[Expr], span: elephc_chopper::syntax::span::Span, env: &TypeEnv, ) -> Result<Option<PhpType>, CompileError>;
    fn check_extern_function_call( &mut self, name: &str, args: &[Expr], span: elephc_chopper::syntax::span::Span, env: &TypeEnv, ) -> Result<PhpType, CompileError>;
    fn check_function_call( &mut self, name: &str, args: &[Expr], span: elephc_chopper::syntax::span::Span, caller_env: &TypeEnv, ) -> Result<PhpType, CompileError>;
    fn check_known_callable_call( &mut self, sig: &FunctionSig, args: &[Expr], span: elephc_chopper::syntax::span::Span, caller_env: &TypeEnv, callee_desc: &str, ) -> Result<PhpType, CompileError>;
    fn check_known_callable_call_by_value( &mut self, sig: &FunctionSig, args: &[Expr], span: elephc_chopper::syntax::span::Span, caller_env: &TypeEnv, callee_desc: &str, ) -> Result<PhpType, CompileError>;
    fn descriptor_call_has_traversable_spread( &mut self, args: &[Expr], env: &TypeEnv, ) -> Result<bool, CompileError>;
    fn ensure_function_variant_group_signature( &mut self, name: &str, span: elephc_chopper::syntax::span::Span, ) -> Result<(), CompileError>;
    fn expr_call_complex_callee_needs_runtime_capture(&self, callee: &Expr) -> bool;
    fn failed_callback_body_errors( &self, error: &CompileError, ) -> Option<CompileError>;
    fn first_class_prelude_strict_adapter_signature( &self, target: &CallableTarget, sig: &FunctionSig, ) -> Option<FunctionSig>;
    fn guarded_local_storage_type(&self, arg: &Expr, env: &TypeEnv) -> Option<&PhpType>;
    fn infer_contextual_first_class_builtin_call( &mut self, target: &CallableTarget, args: &[Expr], span: Span, env: &TypeEnv, ) -> Result<Option<PhpType>, CompileError>;
    fn infer_descriptor_call_arg_type( &mut self, expr: &Expr, env: &TypeEnv, ) -> Result<PhpType, CompileError>;
    fn infer_method_call_on_class_type( &mut self, class_name: &str, method: &str, args: &[Expr], expr: &Expr, env: &TypeEnv, ) -> Result<PhpType, CompileError>;
    fn infer_method_call_on_class_type_allowing_by_ref_spread( &mut self, class_name: &str, method: &str, args: &[Expr], expr: &Expr, env: &TypeEnv, ) -> Result<PhpType, CompileError>;
    fn infer_null_probe_operand( &mut self, expr: &Expr, env: &TypeEnv, ) -> Result<PhpType, CompileError>;
    fn infer_static_method_call_type( &mut self, receiver: &StaticReceiver, method: &str, args: &[Expr], expr: &Expr, env: &TypeEnv, ) -> Result<PhpType, CompileError>;
    fn infer_static_method_call_type_allowing_by_ref_spread( &mut self, receiver: &StaticReceiver, method: &str, args: &[Expr], expr: &Expr, env: &TypeEnv, ) -> Result<PhpType, CompileError>;
    fn invokable_class_for_type(&self, ty: &PhpType) -> Option<String>;
    fn prelude_strict_adapter_signature( &self, function: Option<&str>, owner: Option<&str>, callee_desc: Option<&str>, sig: &FunctionSig, ) -> Option<FunctionSig>;
    fn promote_descriptor_variadic_container( &mut self, name: &str, ) -> Result<(), CompileError>;
    fn record_member_receiver_type(&mut self, span: Span, ty: &PhpType);
    fn record_unresolved_callee_argument_aliases(&mut self, args: &[Expr]);
    fn require_compatible_arg_type( &self, expected: &PhpType, actual: &PhpType, span: elephc_chopper::syntax::span::Span, context: &str, ) -> Result<(), CompileError>;
    fn require_first_class_callable_builtin_libraries(&mut self, name: &str);
    fn resolve_closure_return_type( &mut self, body: &[Stmt], return_type: &Option<TypeExpr>, span: Span, env: &TypeEnv, ) -> Result<(PhpType, bool), CompileError>;
    fn resolve_declared_param_type_hint( &self, type_expr: &TypeExpr, span: elephc_chopper::syntax::span::Span, context: &str, ) -> Result<PhpType, CompileError>;
    fn rewalk_marked_callable_target( &mut self, name: &str, args: &[Expr], span: elephc_chopper::syntax::span::Span, caller_env: &TypeEnv, ) -> Result<(), CompileError>;
    fn rewalk_marked_function_from_initial_params( &mut self, name: &str, list_value_ty: &PhpType, ) -> Result<(), CompileError>;
    fn specialize_first_class_callable_target_for_descriptor_call( &mut self, target: &CallableTarget, args: &[Expr], span: elephc_chopper::syntax::span::Span, env: &TypeEnv, ) -> Result<FunctionSig, CompileError>;
    fn type_accepts(&self, expected: &PhpType, actual: &PhpType) -> bool;
    fn union_single_object_class(&self, obj_ty: &PhpType) -> Option<String>;
    fn validate_resolved_declared_default_type( &mut self, expected_ty: &PhpType, default_expr: Option<&Expr>, span: elephc_chopper::syntax::span::Span, context: &str, ) -> Result<(), CompileError>;
    fn set_strict_types(&mut self, value: bool) -> bool;
    fn set_internal_callback_binding(&mut self, value: bool) -> bool;
    fn with_callback_binding(&mut self, internal: bool, f: &mut dyn FnMut(&mut dyn CheckerAccess) -> Result<PhpType, CompileError>) -> Result<PhpType, CompileError>;

    fn null_probe_env(&mut self, arg: &Expr, env: &TypeEnv) -> Option<TypeEnv>;
    fn record_property_unset_destination(&mut self, object_ty: &PhpType, property: Option<&str>);
    fn mutation_targets_scope_dynamic_name(&self, class_name: &str, property: &str) -> bool;
    fn record_scope_dynamic_mutation(&mut self, class_name: &str, property: &str, magic_method: &str);
    fn constants_mut(&mut self) -> &mut HashMap<String, PhpType>;
    fn warnings_mut(&mut self) -> &mut Vec<CompileWarning>;
    fn reference_property_promotions_mut(&mut self) -> &mut HashSet<(String, String)>;
    fn callable_sigs(&self) -> &HashMap<String, FunctionSig>;
    fn function_variant_groups_mut(&mut self) -> &mut HashMap<String, Vec<String>>;
    fn functions_called_directly_mut(&mut self) -> &mut HashSet<String>;
    fn closure_return_types_mut(&mut self) -> &mut HashMap<String, PhpType>;
    fn closure_param_hints_mut(&mut self) -> &mut HashMap<Span, Vec<PhpType>>;
    fn callable_sigs_mut(&mut self) -> &mut HashMap<String, FunctionSig>;
    fn callable_param_names_mut(&mut self) -> &mut HashSet<String>;
    fn callable_array_targets_mut(&mut self) -> &mut HashMap<String, CallableTarget>;
    fn first_class_callable_targets_mut(&mut self) -> &mut HashMap<String, CallableTarget>;
    fn first_class_builtin_call_types_mut(&mut self) -> &mut HashMap<Span, PhpType>;
}
