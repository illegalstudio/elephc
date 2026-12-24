//! Purpose:
//! Exhaustive AST-variant smoke tests for AST-to-EIR lowering.
//!
//! Called from:
//! - `crate::ir_lower::tests`.
//!
//! Key details:
//! - These tests construct AST directly so synthetic variants without stable
//!   PHP source syntax still exercise their explicit lowering branches.
//! - Success means lowering returned a validated module and printable EIR.

use std::collections::HashMap;

use crate::codegen::platform::Target;
use crate::ir::print_module;
use crate::names::Name;
use crate::parser::ast::{
    ArrayEntry, BinOp, CallableTarget, CastType, CatchClause, ClassConst, ClassMethod, ClassProperty,
    CType, EnumCaseDecl, Expr, ExprKind, ExternField, ExternParam, InstanceOfTarget,
    MagicConstant, PackedField, Program, PropertyHooks, StaticReceiver, Stmt, StmtKind,
    TraitUse, TypeExpr, UseItem, UseKind, Visibility,
};
use crate::span::Span;
use crate::types::{
    CheckResult, ClassInfo, EnumInfo, ExternClassInfo, ExternFunctionSig, FunctionSig,
    PackedClassInfo, PhpType,
};

/// Returns a dummy source span for synthetic AST nodes.
fn sp() -> Span {
    Span::dummy()
}

/// Constructs an expression with a dummy span.
fn expr(kind: ExprKind) -> Expr {
    Expr::new(kind, sp())
}

/// Constructs a statement with a dummy span.
fn stmt(kind: StmtKind) -> Stmt {
    Stmt::new(kind, sp())
}

/// Constructs an integer literal.
fn int(value: i64) -> Expr {
    expr(ExprKind::IntLiteral(value))
}

/// Constructs a string literal.
fn str_lit(value: &str) -> Expr {
    expr(ExprKind::StringLiteral(value.to_string()))
}

/// Constructs a boolean literal.
fn bool_lit(value: bool) -> Expr {
    expr(ExprKind::BoolLiteral(value))
}

/// Constructs a variable reference.
fn var(name: &str) -> Expr {
    expr(ExprKind::Variable(name.to_string()))
}

/// Constructs a function or class name.
fn name(value: &str) -> Name {
    Name::unqualified(value)
}

/// Constructs a minimal checker result with function/class/extern metadata used by tests.
fn dummy_check_result() -> CheckResult {
    let mut functions = HashMap::new();
    functions.insert(
        "f".to_string(),
        FunctionSig {
            params: vec![("x".to_string(), PhpType::Int)],
            param_type_exprs: vec![None],
            param_attributes: Vec::new(),
            defaults: vec![None],
            return_type: PhpType::Int,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false],
            declared_params: vec![true],
            variadic: None,
            deprecation: None,
            is_generator: false,
        },
    );

    let mut classes = HashMap::new();
    classes.insert("C".to_string(), class_info("C"));

    let mut extern_functions = HashMap::new();
    extern_functions.insert(
        "ef".to_string(),
        ExternFunctionSig {
            name: "ef".to_string(),
            params: vec![("x".to_string(), PhpType::Int)],
            abi_params: vec![crate::types::ExternAbiType::INT64],
            return_type: PhpType::Int,
            abi_return: crate::types::ExternAbiType::INT64,
            library: Some("c".to_string()),
        },
    );

    let mut extern_classes = HashMap::new();
    extern_classes.insert(
        "EC".to_string(),
        ExternClassInfo {
            name: "EC".to_string(),
            fields: Vec::new(),
            total_size: 0,
        },
    );

    let mut enums = HashMap::new();
    enums.insert("E".to_string(), EnumInfo { backing_type: None, cases: Vec::new() });

    let mut packed_classes = HashMap::new();
    packed_classes.insert(
        "P".to_string(),
        PackedClassInfo { fields: Vec::new(), total_size: 0, align: 1 },
    );

    CheckResult {
        trait_collision_defaults: HashMap::new(),
        class_binding: Default::default(),
        requested_instantiations: Vec::new(),
        requested_promotable_clones: Vec::new(),
        requested_class_instantiations: Vec::new(),
        requested_method_instantiations: Vec::new(),
        generic_method_sites: std::collections::HashMap::new(),
        generic_new_sites: Default::default(),
        program_contains_eval: false,
        program_can_hydrate_objects: false,
        program_names_unserialize: false,
        native_defined_constants: Default::default(),
        generic_call_sites: HashMap::new(),
        global_env: HashMap::new(),
        functions,
        function_attribute_names: HashMap::new(),
        function_attribute_args: HashMap::new(),
        callable_param_sigs: HashMap::new(),
        declared_callable_names: Default::default(),
        return_alias_summaries: Default::default(),
        callable_return_sigs: HashMap::new(),
        callable_array_return_sigs: HashMap::new(),
        closure_param_hints: HashMap::new(),
        keyed_variadic_closures: Default::default(),
        interfaces: HashMap::new(),
        classes,
        enums,
        packed_classes,
        extern_functions,
        extern_classes,
        extern_globals: HashMap::new(),
        required_libraries: Vec::new(),
        runtime_bridge_libraries: Vec::new(),
        callable_builtin_libraries: Vec::new(),
        warnings: Vec::new(),
        throw_access_sites: HashMap::new(),
        builtin_call_types: HashMap::new(),
        closure_generator_spans: Default::default(),
        array_push_property_plans: HashMap::new(),
        member_receiver_types: HashMap::new(),
        array_append_element_types: HashMap::new(),
        element_value_views: HashMap::new(),
        local_value_read_types: HashMap::new(),
        boxed_reference_promotion_sites: HashMap::new(),
        buffer_read_sites: Default::default(),
        scalar_guard_arg_sites: Default::default(),
        branch_boxed_store_sites: Default::default(),
        nullable_property_read_sites: Default::default(),
        first_class_builtin_call_types: HashMap::new(),
        loop_storage_types: HashMap::new(),
        string_incdec_locals: Default::default(),
        typed_scalar_store_sites: Default::default(),
        local_bind_kill_sites: Default::default(),
        local_ref_detach_sites: Default::default(),
        local_retype_sites: Default::default(),
        mixed_storage_store_sites: Default::default(),
        ref_alias_mixed_storage_store_sites: Default::default(),
        ref_alias_group_decisions: Default::default(),
        sparse_key_write_sites: Default::default(),
        array_layout_change_sites: Default::default(),
        promotable_arrays: Default::default(),
    }
}

/// Constructs minimal class metadata with one instance and one static method.
fn class_info(_class_name: &str) -> ClassInfo {
    let method_sig = FunctionSig {
        params: Vec::new(),
        param_type_exprs: Vec::new(),
        param_attributes: Vec::new(),
        defaults: Vec::new(),
        return_type: PhpType::Int,
        declared_return: true,
        by_ref_return: false,
        ref_params: Vec::new(),
        declared_params: Vec::new(),
        variadic: None,
        deprecation: None,
        is_generator: false,
    };
    let mut methods = HashMap::new();
    methods.insert("m".to_string(), method_sig.clone());
    let mut static_methods = HashMap::new();
    static_methods.insert("sm".to_string(), method_sig);
    ClassInfo {
        class_id: 1,
        declaration_span: crate::span::Span::dummy(),
        is_internal: false,
        php_name: None,
        owns_php_name: false,
        parent: None,
        is_abstract: false,
        is_final: false,
        is_readonly_class: false,
        allow_dynamic_properties: true,
        eval_property_storage: false,
        clone_override_property_storage: false,
        scope_dynamic_property_storage: false,
        constants: HashMap::new(),
        constant_order: Vec::new(),
        constant_deprecations: HashMap::new(),
        property_initialization_order: Vec::new(),
        trait_collision_defaults: Vec::new(),
        constant_types: HashMap::new(),
        constant_visibilities: Default::default(),
        final_constants: Default::default(),
        attribute_names: Vec::new(),
        attribute_args: Vec::new(),
        method_attribute_names: HashMap::new(),
        method_attribute_args: HashMap::new(),
        property_attribute_names: HashMap::new(),
        property_attribute_args: HashMap::new(),
        constant_attribute_names: HashMap::new(),
        constant_attribute_args: HashMap::new(),
        used_traits: Vec::new(),
        trait_aliases: Vec::new(),
        properties: Vec::new(),
        property_offsets: HashMap::new(),
        property_declaring_classes: HashMap::new(),
        defaults: Vec::new(),
        deferred_property_default_error: None,
        property_visibilities: HashMap::new(),
        property_set_visibilities: HashMap::new(),
        declared_properties: Default::default(),
        property_declared_slots: Vec::new(),
        final_properties: Default::default(),
        readonly_properties: Default::default(),
        reference_properties: Default::default(),
        owned_reference_properties: Default::default(),
        owned_reference_property_slots: Default::default(),
        promoted_properties: Default::default(),
        property_reference_slots: Vec::new(),
        abstract_properties: Default::default(),
        abstract_property_hooks: HashMap::new(),
        property_hooks: HashMap::new(),
        static_properties: Vec::new(),
        static_defaults: Vec::new(),
        static_property_declaring_classes: HashMap::new(),
        static_property_visibilities: HashMap::new(),
        declared_static_properties: Default::default(),
        final_static_properties: Default::default(),
        method_decls: Vec::new(),
        methods,
        static_methods,
        late_static_method_returns: Default::default(),
        late_static_static_method_returns: Default::default(),
        callable_method_return_sigs: HashMap::new(),
        callable_array_method_return_sigs: HashMap::new(),
        method_visibilities: HashMap::new(),
        final_methods: Default::default(),
        method_declaring_classes: HashMap::new(),
        method_impl_classes: HashMap::new(),
        abstract_methods: Default::default(),
        vtable_methods: Vec::new(),
        vtable_slots: HashMap::new(),
        narrowed_vtable_slots: HashMap::new(),
        static_method_visibilities: HashMap::new(),
        final_static_methods: Default::default(),
        static_method_declaring_classes: HashMap::new(),
        static_method_impl_classes: HashMap::new(),
        abstract_static_methods: Default::default(),
        static_vtable_methods: Vec::new(),
        static_vtable_slots: HashMap::new(),
        declared_interfaces: Vec::new(),
        interfaces: Vec::new(),
        constructor_param_to_prop: Vec::new(),
    }
}

/// Lowers one synthetic program and returns printable EIR.
fn lower_program(program: Program) -> String {
    let target = Target::detect_host();
    let check_result = dummy_check_result();
    let module = crate::ir_lower::lower_program(&program, &check_result, target, false)
        .expect("synthetic AST should lower to valid EIR");
    let text = print_module(&module);
    assert!(text.contains("function {main}"), "expected main function in {text}");
    text
}

/// Verifies scalar, unary, binary, call, object, FFI, generator, and utility expression variants.
#[test]
fn lowers_every_expr_variant_smoke() {
    let object = expr(ExprKind::NewObject { class_name: name("C"), args: Vec::new() });
    let expressions = vec![
        str_lit("s"),
        int(1),
        expr(ExprKind::FloatLiteral(1.5)),
        var("x"),
        expr(ExprKind::BinaryOp {
            left: Box::new(int(1)),
            op: BinOp::Add,
            right: Box::new(int(2)),
        }),
        expr(ExprKind::InstanceOf {
            value: Box::new(object.clone()),
            target: InstanceOfTarget::Name(name("C")),
        }),
        expr(ExprKind::InstanceOf {
            value: Box::new(object.clone()),
            target: InstanceOfTarget::Expr(Box::new(str_lit("C"))),
        }),
        bool_lit(true),
        expr(ExprKind::Null),
        expr(ExprKind::Negate(Box::new(int(1)))),
        expr(ExprKind::Not(Box::new(bool_lit(false)))),
        expr(ExprKind::BitNot(Box::new(int(1)))),
        expr(ExprKind::Throw(Box::new(object.clone()))),
        expr(ExprKind::ErrorSuppress(Box::new(var("x")))),
        expr(ExprKind::Print(Box::new(str_lit("p")))),
        expr(ExprKind::NullCoalesce { value: Box::new(expr(ExprKind::Null)), default: Box::new(int(4)) }),
        expr(ExprKind::Pipe { value: Box::new(int(1)), callable: Box::new(var("callable")) }),
        expr(ExprKind::Assignment {
            target: Box::new(var("x")),
            value: Box::new(int(8)),
            result_target: None,
            prelude: vec![stmt(StmtKind::Assign { name: "pre".to_string(), value: int(1) })],
            conditional_value_temp: None,
        }),
        expr(ExprKind::PreIncrement("x".to_string())),
        expr(ExprKind::PostIncrement("x".to_string())),
        expr(ExprKind::PreDecrement("x".to_string())),
        expr(ExprKind::PostDecrement("x".to_string())),
        expr(ExprKind::FunctionCall { name: name("f"), args: vec![int(1)] }),
        expr(ExprKind::FunctionCall { name: name("ef"), args: vec![int(1)] }),
        expr(ExprKind::FunctionCall { name: name("strlen"), args: vec![str_lit("abc")] }),
        expr(ExprKind::ArrayLiteral(vec![int(1), int(2)])),
        expr(ExprKind::ArrayLiteralAssoc(vec![(str_lit("k"), int(1))])),
        expr(ExprKind::ArrayLiteralMixed(vec![
            ArrayEntry::Keyed(str_lit("k"), int(1)),
            ArrayEntry::Spread(expr(ExprKind::ArrayLiteral(vec![int(2)]))),
            ArrayEntry::Value(int(3)),
        ])),
        expr(ExprKind::Match {
            subject: Box::new(int(1)),
            arms: vec![(vec![int(1)], str_lit("one"))],
            default: Some(Box::new(str_lit("other"))),
        }),
        expr(ExprKind::ArrayAccess { array: Box::new(expr(ExprKind::ArrayLiteral(vec![int(1)]))), index: Box::new(int(0)) }),
        expr(ExprKind::Ternary { condition: Box::new(bool_lit(true)), then_expr: Box::new(int(1)), else_expr: Box::new(int(0)) }),
        expr(ExprKind::ShortTernary { value: Box::new(int(1)), default: Box::new(int(0)) }),
        expr(ExprKind::Cast { target: CastType::String, expr: Box::new(int(1)) }),
        expr(ExprKind::Closure {
            params: Vec::new(),
            param_attributes: Vec::new(),
            variadic: None,
            variadic_by_ref: false,
            variadic_type: None,
            return_type: None,
            by_ref_return: false,
            body: vec![stmt(StmtKind::Return(Some(int(1))))],
            is_arrow: false,
            is_static: false,
            captures: vec!["x".to_string()],
            capture_refs: Vec::new(),
        }),
        expr(ExprKind::NamedArg { name: "x".to_string(), value: Box::new(int(1)) }),
        expr(ExprKind::Spread(Box::new(expr(ExprKind::ArrayLiteral(vec![int(1)]))))),
        expr(ExprKind::ClosureCall { var: "callable".to_string(), args: vec![int(1)] }),
        expr(ExprKind::ExprCall { callee: Box::new(var("callable")), args: vec![int(1)] }),
        expr(ExprKind::ConstRef(name("MY_CONST"))),
        object.clone(),
        expr(ExprKind::NewDynamicObject {
            class_name: Box::new(str_lit("C")),
            fallback_class: name("C"),
            required_parent: name("C"),
            args: Vec::new(),
        }),
        expr(ExprKind::PropertyAccess { object: Box::new(object.clone()), property: "p".to_string() }),
        expr(ExprKind::DynamicPropertyAccess { object: Box::new(object.clone()), property: Box::new(str_lit("p")) }),
        expr(ExprKind::NullsafePropertyAccess { object: Box::new(object.clone()), property: "p".to_string() }),
        expr(ExprKind::NullsafeDynamicPropertyAccess { object: Box::new(object.clone()), property: Box::new(str_lit("p")) }),
        expr(ExprKind::StaticPropertyAccess { receiver: StaticReceiver::Named(name("C")), property: "sp".to_string() }),
        expr(ExprKind::MethodCall { object: Box::new(object.clone()), method: "m".to_string(), args: Vec::new() }),
        expr(ExprKind::NullsafeMethodCall { object: Box::new(object.clone()), method: "m".to_string(), args: Vec::new() }),
        expr(ExprKind::StaticMethodCall { receiver: StaticReceiver::Named(name("C")), method: "sm".to_string(), args: Vec::new() }),
        expr(ExprKind::FirstClassCallable(CallableTarget::Function(name("f")))),
        expr(ExprKind::FirstClassCallable(CallableTarget::StaticMethod {
            receiver: StaticReceiver::Named(name("C")),
            method: "sm".to_string(),
        })),
        expr(ExprKind::FirstClassCallable(CallableTarget::Method {
            object: Box::new(object.clone()),
            method: "m".to_string(),
        })),
        expr(ExprKind::This),
        expr(ExprKind::PtrCast { target_type: "C".to_string(), expr: Box::new(int(1)) }),
        expr(ExprKind::BufferNew { element_type: TypeExpr::Int, len: Box::new(int(4)) }),
        expr(ExprKind::ClassConstant { receiver: StaticReceiver::Named(name("C")) }),
        expr(ExprKind::ClassConstant { receiver: StaticReceiver::Self_ }),
        expr(ExprKind::ClassConstant { receiver: StaticReceiver::Static }),
        expr(ExprKind::ClassConstant { receiver: StaticReceiver::Parent }),
        expr(ExprKind::ObjectClassName { object: Box::new(object.clone()) }),
        expr(ExprKind::ScopedConstantAccess { receiver: StaticReceiver::Named(name("C")), name: "K".to_string() }),
        expr(ExprKind::NewScopedObject { receiver: StaticReceiver::Named(name("C")), args: Vec::new() }),
        expr(ExprKind::MagicConstant(MagicConstant::File)),
        expr(ExprKind::Yield { key: Some(Box::new(int(1))), value: Some(Box::new(str_lit("v"))) }),
        expr(ExprKind::Yield { key: None, value: None }),
        expr(ExprKind::YieldFrom(Box::new(expr(ExprKind::ArrayLiteral(vec![int(1)]))))),
    ];
    let program = expressions
        .into_iter()
        .map(|expr| stmt(StmtKind::ExprStmt(expr)))
        .collect();
    let text = lower_program(program);
    assert!(text.contains("function {main}"), "unexpected empty EIR: {text}");
}

/// Verifies statement variants lower without panicking and produce valid EIR.
#[test]
fn lowers_every_stmt_variant_smoke() {
    let method = class_method("m", false);
    let static_method = class_method("sm", true);
    let property = ClassProperty {
        name: "p".to_string(),
        visibility: Visibility::Public,
        set_visibility: None,
        type_expr: Some(TypeExpr::Int),
        hooks: PropertyHooks::none(),
        readonly: false,
        is_final: false,
        is_static: false,
        is_abstract: false,
        by_ref: false,
        is_promoted: false,
        default: Some(int(0)),
        span: sp(),
        attributes: Vec::new(),
    };
    let class_const = ClassConst {
        name: "K".to_string(),
        visibility: Visibility::Public,
        is_final: false,
        type_expr: None,
        value: int(1),
        span: sp(),
        attributes: Vec::new(),
    };
    let trait_use = TraitUse {
        trait_names: vec![name("T")],
        type_args: vec![Vec::new()],
        adaptations: Vec::new(),
        span: sp(),
    };
    let object = expr(ExprKind::NewObject { class_name: name("C"), args: Vec::new() });

    let program = vec![
        stmt(StmtKind::Echo(str_lit("echo"))),
        stmt(StmtKind::Assign { name: "x".to_string(), value: int(1) }),
        stmt(StmtKind::RefAssign { target: "rx".to_string(), source: var("x") }),
        stmt(StmtKind::If {
            condition: bool_lit(true),
            then_body: vec![stmt(StmtKind::Echo(str_lit("then")))],
            elseif_clauses: vec![(bool_lit(false), vec![stmt(StmtKind::Echo(str_lit("elseif")))])],
            else_body: Some(vec![stmt(StmtKind::Echo(str_lit("else")))]),
        }),
        stmt(StmtKind::IfDef { symbol: "FEATURE".to_string(), then_body: vec![stmt(StmtKind::Echo(str_lit("ifdef")))], else_body: None }),
        stmt(StmtKind::While { condition: bool_lit(false), body: vec![stmt(StmtKind::Continue(1))] }),
        stmt(StmtKind::DoWhile { body: vec![stmt(StmtKind::Break(1))], condition: bool_lit(false) }),
        // A label that survives `goto` lowering (its file has no `goto`) lowers to nothing.
        // `StmtKind::Goto` has no lowering by design: it is refused, see `lower_stmt`.
        stmt(StmtKind::GotoLabel("unused".to_string())),
        stmt(StmtKind::For {
            init: Some(Box::new(stmt(StmtKind::Assign { name: "i".to_string(), value: int(0) }))),
            condition: Some(bool_lit(false)),
            update: Some(Box::new(stmt(StmtKind::ExprStmt(expr(ExprKind::PostIncrement("i".to_string())))))),
            body: vec![stmt(StmtKind::Continue(1))],
        }),
        stmt(StmtKind::Assign { name: "arr".to_string(), value: expr(ExprKind::ArrayLiteral(vec![int(1)])) }),
        stmt(StmtKind::ArrayAssign { array: "arr".to_string(), index: int(0), value: int(2) }),
        stmt(StmtKind::NestedArrayAssign { target: expr(ExprKind::ArrayAccess { array: Box::new(var("arr")), index: Box::new(int(0)) }), value: int(3) }),
        stmt(StmtKind::ArrayPush { array: "arr".to_string(), value: int(4) }),
        stmt(StmtKind::TypedAssign { type_expr: TypeExpr::Int, name: "typed".to_string(), value: int(5) }),
        stmt(StmtKind::Foreach {
            array: var("arr"),
            key_var: Some("k".to_string()),
            value_var: "v".to_string(),
            value_by_ref: false,
            body: vec![stmt(StmtKind::Echo(var("v")))],
        }),
        stmt(StmtKind::Switch {
            subject: int(1),
            cases: vec![(vec![int(1)], vec![stmt(StmtKind::Echo(str_lit("case")))])],
            default: Some(vec![stmt(StmtKind::Echo(str_lit("default")))]),
        }),
        stmt(StmtKind::Include { path: str_lit("file.php"), once: false, required: false }),
        stmt(StmtKind::IncludeOnceMark { label: "inc".to_string() }),
        stmt(StmtKind::IncludeOnceGuard { label: "inc".to_string(), body: vec![stmt(StmtKind::Echo(str_lit("guard")))] }),
        stmt(StmtKind::Throw(object.clone())),
        stmt(StmtKind::Synthetic(vec![stmt(StmtKind::Echo(str_lit("synthetic")))])),
        stmt(StmtKind::Try {
            try_body: vec![stmt(StmtKind::Echo(str_lit("try")))],
            catches: vec![CatchClause { exception_type_args: Vec::new(), exception_types: vec![name("Exception")], variable: Some("e".to_string()), body: vec![stmt(StmtKind::Echo(str_lit("catch")))] }],
            finally_body: Some(vec![stmt(StmtKind::Echo(str_lit("finally")))]),
        }),
        stmt(StmtKind::ExprStmt(int(0))),
        stmt(StmtKind::NamespaceDecl { name: Some(name("Ns")) }),
        stmt(StmtKind::NamespaceBlock { name: Some(name("Ns")), body: vec![stmt(StmtKind::Echo(str_lit("ns")))] }),
        stmt(StmtKind::UseDecl { imports: vec![UseItem { kind: UseKind::Class, name: name("Other"), alias: "Other".to_string() }] }),
        stmt(StmtKind::UseDecl { imports: vec![UseItem { kind: UseKind::Function, name: name("fn_name"), alias: "fn_name".to_string() }] }),
        stmt(StmtKind::UseDecl { imports: vec![UseItem { kind: UseKind::Const, name: name("CONST_NAME"), alias: "CONST_NAME".to_string() }] }),
        stmt(StmtKind::FunctionDecl {
            name: "f".to_string(),
            type_params: Vec::new(),
            params: vec![("x".to_string(), Some(TypeExpr::Int), None, false)],
            param_attributes: Vec::new(),
            variadic: None,
            variadic_by_ref: false,
            variadic_type: None,
            return_type: Some(TypeExpr::Int),
            by_ref_return: false,
            body: vec![stmt(StmtKind::Return(Some(var("x"))))],
        }),
        stmt(StmtKind::FunctionVariantGroup { name: "f".to_string(), variants: vec!["a".to_string()] }),
        stmt(StmtKind::FunctionVariantMark { name: "f".to_string(), variant: "a".to_string() }),
        stmt(StmtKind::Return(None)),
        stmt(StmtKind::ConstDecl { name: "CST".to_string(), value: int(1) }),
        stmt(StmtKind::ListUnpack { vars: vec!["a".to_string(), "b".to_string()], value: var("arr") }),
        stmt(StmtKind::Global { vars: vec!["g".to_string()] }),
        stmt(StmtKind::StaticVar { name: "sv".to_string(), init: int(1) }),
        stmt(StmtKind::ClassDecl {
            generics: None,
            name: "C".to_string(),
            extends: None,
            implements: Vec::new(),
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            trait_uses: vec![trait_use.clone()],
            properties: vec![property.clone()],
            methods: vec![method.clone(), static_method.clone()],
            constants: vec![class_const.clone()],
        }),
        stmt(StmtKind::EnumDecl { name: "E".to_string(), generics: None, backing_type: Some(TypeExpr::Int), cases: vec![EnumCaseDecl { name: "A".to_string(), value: Some(int(1)), span: sp(), attributes: Vec::new() }], implements: Vec::new(), trait_uses: Vec::new(), methods: Vec::new(), constants: Vec::new() }),
        stmt(StmtKind::PackedClassDecl { name: "P".to_string(), fields: vec![PackedField { name: "x".to_string(), type_expr: TypeExpr::Int, span: sp() }] }),
        stmt(StmtKind::InterfaceDecl { generics: None, name: "I".to_string(), extends: Vec::new(), properties: Vec::new(), methods: Vec::new(), constants: Vec::new() }),
        stmt(StmtKind::TraitDecl { name: "T".to_string(), generics: None, trait_uses: Vec::new(), properties: Vec::new(), methods: vec![method], constants: vec![class_const] }),
        stmt(StmtKind::PropertyAssign { object: Box::new(object.clone()), property: "p".to_string(), value: int(1) }),
        stmt(StmtKind::StaticPropertyAssign { receiver: StaticReceiver::Named(name("C")), property: "sp".to_string(), value: int(1) }),
        stmt(StmtKind::StaticPropertyArrayPush { receiver: StaticReceiver::Named(name("C")), property: "sp".to_string(), value: int(1) }),
        stmt(StmtKind::StaticPropertyArrayAssign { receiver: StaticReceiver::Named(name("C")), property: "sp".to_string(), index: int(0), value: int(1) }),
        stmt(StmtKind::PropertyArrayPush { object: Box::new(object.clone()), property: "p".to_string(), value: int(1) }),
        stmt(StmtKind::PropertyArrayAssign { object: Box::new(object), property: "p".to_string(), index: int(0), value: int(1) }),
        stmt(StmtKind::ExternFunctionDecl { name: "ef".to_string(), params: vec![ExternParam { name: "x".to_string(), c_type: CType::Int }], return_type: CType::Int, library: Some("c".to_string()) }),
        stmt(StmtKind::ExternClassDecl { name: "EC".to_string(), fields: vec![ExternField { name: "x".to_string(), c_type: CType::Int }] }),
        stmt(StmtKind::ExternGlobalDecl { name: "eg".to_string(), c_type: CType::Int }),
    ];

    for statement in program {
        let text = lower_program(vec![statement]);
        assert!(text.contains("function {main}"), "unexpected empty EIR: {text}");
    }
}

/// Constructs a concrete class method declaration for synthetic class-like AST nodes.
fn class_method(name: &str, is_static: bool) -> ClassMethod {
    ClassMethod {
        type_params: Vec::new(),
        name: name.to_string(),
        visibility: Visibility::Public,
        is_static,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: Vec::new(),
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(TypeExpr::Int),
        by_ref_return: false,
        body: vec![stmt(StmtKind::Return(Some(int(1))))],
        span: sp(),
        attributes: Vec::new(),
    }
}

/// Verifies the three `ArrayLiteralMixed` entry forms lower to the ops their order depends on.
///
/// The smoke list above only proves the node lowers at all. `["k" => 1, ...[2], 3]` is the shape
/// the ORDER matters for -- the spread's elements take the next free integer key where the
/// spread sits -- so each form has to emit its own op, in source order, into the one hash the
/// literal opens with. The bare value appends through a generic `runtime_call` rather than an
/// op of its own, so this also pins that the call takes the literal's hash as its receiver.
#[test]
fn lowers_a_mixed_array_literal_through_set_spread_and_append() {
    let text = lower_program(vec![stmt(StmtKind::Assign {
        name: "mixed".to_string(),
        value: expr(ExprKind::ArrayLiteralMixed(vec![
            ArrayEntry::Keyed(str_lit("k"), int(1)),
            ArrayEntry::Spread(expr(ExprKind::ArrayLiteral(vec![int(2)]))),
            ArrayEntry::Value(int(3)),
        ])),
    })]);

    let ops: Vec<&str> = text
        .lines()
        .filter_map(|line| {
            ["hash_new", "hash_set", "array_to_hash", "hash_spread", "runtime_call"]
                .into_iter()
                .find(|op| line.contains(op))
        })
        .collect();
    assert_eq!(
        ops,
        vec!["hash_new", "hash_set", "array_to_hash", "hash_spread", "runtime_call"],
        "unexpected mixed-literal EIR: {text}"
    );

    // The one hash every entry writes into: an indexed source is promoted to its own hash first
    // (`array_to_hash`), so "a hash exists" is not enough to prove the append went to the right
    // one.
    let hash = text
        .lines()
        .find_map(|line| line.split_once(": Heap(Hash)"))
        .map(|(value, _)| value.trim())
        .unwrap_or_else(|| panic!("no hash in mixed-literal EIR: {text}"));
    for op in ["hash_set", "hash_spread", "runtime_call"] {
        assert!(
            text.lines().any(|line| {
                let line = line.trim();
                line.starts_with(&format!("{op} {hash} "))
                    // Associative literals use the reference-detaching value writer.
                    || (op == "hash_set"
                        && line.starts_with(&format!("hash_set_value {hash} ")))
            }),
            "{op} does not write into the literal's own hash {hash}: {text}"
        );
    }
}

/// Decision-map assertions alone do not prove the physical alias layout. Lower real checked
/// sources and inspect the owner slots and read opcodes for conditional Mixed and concrete Int
/// publication (#2700 review).
#[test]
fn reference_alias_publication_has_the_checked_physical_layout() {
    /// Checks and lowers one real alias fixture, then validates its EIR.
    fn lower(source: &str) -> (CheckResult, crate::ir::Module) {
        let tokens = crate::lexer::tokenize(source).expect("tokenize alias fixture");
        let program = crate::parser::parse(&tokens).expect("parse alias fixture");
        let check = crate::types::check(&program).expect("check alias fixture");
        let module = crate::ir_lower::lower_program(
            &program,
            &check,
            Target::detect_host(),
            false,
        )
        .expect("lower alias fixture");
        crate::ir::validate_module(&module).expect("validate alias fixture");
        (check, module)
    }

    /// Returns the hidden ref-cell owner attached to the named PHP local.
    fn owner<'a>(function: &'a crate::ir::Function, name: &str) -> &'a crate::ir::LocalSlot {
        let local = function
            .locals
            .iter()
            .find(|local| local.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("missing local {name} in {function:?}", function = function.name));
        let owner = local.ref_cell_owner.unwrap_or_else(|| panic!("{name} has no ref-cell owner"));
        &function.locals[owner.as_raw() as usize]
    }

    let (conditional_check, conditional) = lower(
        r#"<?php
function conditionalLayout($flag): void {
    $c = null;
    $r =& $c;
    if ($flag) { $r = 1; } else { $r = "s"; }
    var_dump($c, $r);
}
"#,
    );
    assert!(
        conditional_check
            .ref_alias_group_decisions
            .decisions
            .values()
            .any(|decision| *decision == crate::types::RefAliasGroupDecision::PublishConditional)
    );
    let function = conditional
        .functions
        .iter()
        .find(|function| function.name == "conditionalLayout")
        .expect("conditional function");
    for name in ["c", "r"] {
        let owner = owner(function, name);
        assert_eq!(owner.kind, crate::ir::LocalKind::RefCell, "{name}");
        assert_eq!(owner.php_type.codegen_repr(), PhpType::Mixed, "{name}");
        assert_eq!(
            owner.ir_type,
            crate::ir::IrType::Heap(crate::ir::IrHeapKind::Mixed),
            "{name}"
        );
    }
    assert!(function
        .instructions
        .iter()
        .any(|instruction| instruction.op == crate::ir::Op::AliasLocalRefCell));
    assert!(function.instructions.iter().any(|instruction| {
        instruction.op == crate::ir::Op::LoadRefCell
            && instruction.result_php_type.codegen_repr() == PhpType::Mixed
    }));

    let (straight_check, straight) = lower(
        r#"<?php
function straightLayout(): void {
    $a = 1;
    $r =& $a;
    $r = 2;
    var_dump($a, $r);
}
"#,
    );
    assert!(
        straight_check
            .ref_alias_group_decisions
            .decisions
            .values()
            .any(|decision| *decision == crate::types::RefAliasGroupDecision::Publish)
    );
    let function = straight
        .functions
        .iter()
        .find(|function| function.name == "straightLayout")
        .expect("straight function");
    for name in ["a", "r"] {
        let owner = owner(function, name);
        assert_eq!(owner.kind, crate::ir::LocalKind::RefCell, "{name}");
        assert_eq!(owner.php_type.codegen_repr(), PhpType::Int, "{name}");
        assert_eq!(owner.ir_type, crate::ir::IrType::I64, "{name}");
    }

}

/// A conditional rebind onto a NON-variable source (array element, property,
/// call) is staged through a synthetic local at lowering time, so it records
/// no per-site publication decision; the scan files it in the conditional-site
/// inventory instead, keyed without the source name, and lowering consults
/// that inventory to skip the whole-frame payload-metadata retype inside the
/// conditional arm (#2700 review R5, finding P1). The unconditional control
/// files nothing.
#[test]
fn conditional_non_variable_rebind_files_the_conditional_site_inventory() {
    /// Checks one real alias fixture and returns its check result.
    fn check(source: &str) -> CheckResult {
        let tokens = crate::lexer::tokenize(source).expect("tokenize alias fixture");
        let program = crate::parser::parse(&tokens).expect("parse alias fixture");
        crate::types::check(&program).expect("check alias fixture")
    }

    let conditional_check = check(
        r#"<?php
function conditionalArrayRebind(array &$arr, bool $flag): void {
    $a = 1;
    $r =& $a;
    if ($flag) { $r =& $arr[0]; }
    var_dump($a, $r);
}
"#,
    );
    assert!(
        !conditional_check
            .ref_alias_group_decisions
            .conditional_sites
            .is_empty(),
        "the conditional array-element rebind files a conditional site",
    );
    assert!(
        conditional_check
            .ref_alias_group_decisions
            .conditional_sites
            .iter()
            .any(|(_, _, target)| target == "r"),
        "the site is keyed by its target name",
    );
    let straight_check = check(
        r#"<?php
function straightArrayRebind(array &$arr): void {
    $a = 1;
    $r =& $a;
    $r =& $arr[0];
    var_dump($a, $r);
}
"#,
    );
    assert!(
        straight_check
            .ref_alias_group_decisions
            .conditional_sites
            .is_empty(),
        "an unconditional rebind files no conditional site",
    );
}

/// A FIRST-TIME alias formed inside a conditional arm is not a true rebind: the
/// `conditional_rebind_locals` seed requires the target on >= 2 alias sites, so a
/// first-time conditional formation is not force-boxed — no entry or first-store
/// hoist promotes the target ahead of the branch and its first store stays a raw
/// int store (review R10 deepseek F-2: the >= 2 seed gate had no discriminating
/// fixture; dropping it would hoist a promotion into the entry block while the
/// decision-map suites stayed green). The two-site positive case is pinned by
/// `reference_alias_publication_has_the_checked_physical_layout`.
#[test]
fn first_time_conditional_formation_is_not_force_boxed() {
    /// Checks and lowers one real alias fixture, then validates its EIR.
    fn lower(source: &str) -> crate::ir::Module {
        let tokens = crate::lexer::tokenize(source).expect("tokenize alias fixture");
        let program = crate::parser::parse(&tokens).expect("parse alias fixture");
        let check = crate::types::check(&program).expect("check alias fixture");
        let module =
            crate::ir_lower::lower_program(&program, &check, Target::detect_host(), false)
                .expect("lower alias fixture");
        crate::ir::validate_module(&module).expect("validate alias fixture");
        module
    }

    /// Resolves one block's instruction ids to their ops through the function table.
    fn block_ops<'a>(
        function: &'a crate::ir::Function,
        block: &crate::ir::BasicBlock,
    ) -> Vec<&'a crate::ir::Op> {
        block
            .instructions
            .iter()
            .map(|id| &function.instructions[id.as_raw() as usize].op)
            .collect()
    }

    let module = lower(
        r#"<?php
function firstTimeFormation($flag): void {
    $c = null;
    $r = 1;
    if ($flag) { $r =& $c; }
    var_dump($c, $r);
}
"#,
    );
    let function = module
        .functions
        .iter()
        .find(|function| function.name == "firstTimeFormation")
        .expect("first-time function");

    // Exactly one promotion in the whole function: the in-arm source promotion at
    // the alias site. A seeded target would add an entry or first-store hoist.
    let promotions = function
        .instructions
        .iter()
        .filter(|instruction| instruction.op == crate::ir::Op::PromoteLocalRefCell)
        .count();
    assert_eq!(
        promotions, 1,
        "a first-time conditional formation must lower exactly one promotion"
    );

    // No promotion before the branch: the entry block carries none, and the single
    // promotion lives in the arm the branch jumps to, not on the untaken path.
    let entry = &function.blocks[function.entry.as_raw() as usize];
    assert!(
        block_ops(function, entry)
            .iter()
            .all(|op| **op != crate::ir::Op::PromoteLocalRefCell),
        "a first-time conditional formation must not be force-boxed before the branch"
    );
    let (then_target, else_target) = match &entry.terminator {
        Some(crate::ir::Terminator::CondBr {
            then_target,
            else_target,
            ..
        }) => (*then_target, *else_target),
        other => panic!("entry block must end in a conditional branch, got {other:?}"),
    };
    let then_block = &function.blocks[then_target.as_raw() as usize];
    assert!(
        block_ops(function, then_block)
            .iter()
            .any(|op| **op == crate::ir::Op::PromoteLocalRefCell),
        "the single promotion belongs to the alias arm"
    );
    let else_block = &function.blocks[else_target.as_raw() as usize];
    assert!(
        block_ops(function, else_block)
            .iter()
            .all(|op| **op != crate::ir::Op::PromoteLocalRefCell),
        "the untaken arm carries no promotion"
    );
}

/// A conditional rebind involving a STATIC local keeps the static's declared type on every
/// arm (review R12 GLM F-1): the component-Legacy planner rule keeps every generation
/// Legacy and the lowering force-box filter keeps the component out of the marked set, so
/// no arm reads the static's raw slot as a Mixed box. Pre-fix the taken arm's
/// `load_static_local` was typed Heap(Mixed) while `init_static_local` still stored the raw
/// I64, and the read dereferenced the payload word as a box pointer (measured segfault
/// exit 139 where PHP and clean main exit 0). The legacy alias promotions at the alias
/// sites (promote_local_ref_cell) are pre-existing main behavior and are NOT what gated
/// the crash — the load type uniformity is the invariant. Runtime behavior is pinned by
/// test_reference_alias_static_local_in_conditional_rebind_runs_main_identical.
#[test]
fn static_component_conditional_rebind_keeps_one_static_load_type_on_every_arm() {
    /// Checks and lowers one real alias fixture, then validates its EIR.
    fn lower(source: &str) -> crate::ir::Module {
        let tokens = crate::lexer::tokenize(source).expect("tokenize alias fixture");
        let program = crate::parser::parse(&tokens).expect("parse alias fixture");
        let check = crate::types::check(&program).expect("check alias fixture");
        let module =
            crate::ir_lower::lower_program(&program, &check, Target::detect_host(), false)
                .expect("lower alias fixture");
        crate::ir::validate_module(&module).expect("validate alias fixture");
        module
    }

    let module = lower(
        r#"<?php
function staticRebind($flag): void {
    static $s = 1;
    $c = null;
    $r =& $c;
    if ($flag) { $r =& $s; }
    var_dump($s, $c, $r);
}
"#,
    );
    let function = module
        .functions
        .iter()
        .find(|function| function.name == "staticRebind")
        .expect("static rebind function");
    let static_loads: Vec<&crate::ir::Instruction> = function
        .instructions
        .iter()
        .filter(|instruction| instruction.op == crate::ir::Op::LoadStaticLocal)
        .collect();
    assert!(
        !static_loads.is_empty(),
        "the fixture must load the static local"
    );
    let first = &static_loads[0].result_php_type;
    assert!(
        static_loads
            .iter()
            .all(|instruction| &instruction.result_php_type == first),
        "load_static_local must keep one PHP type in every arm"
    );
}
