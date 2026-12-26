//! Purpose:
//! Executes eval-declared functions and closures with bound scope and captures.
//!
//! Called from:
//! - Dynamic function dispatch and callable/Closure invocation paths.
//!
//! Key details:
//! - Bound `$this`, class scope, reference captures, and static locals survive execution.

use super::*;

/// Evaluates an eval-declared function after its positional arguments are prepared.
pub(in crate::interpreter) fn eval_dynamic_function_with_values(
    function: &EvalFunction,
    evaluated_args: Vec<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let evaluated_args = evaluated_args
        .into_iter()
        .map(|value| EvaluatedCallArg {
            evaluation_owner: None,
            name: None,
            value,
            ref_target: None,
        })
        .collect();
    eval_dynamic_function_with_evaluated_args(function, evaluated_args, context, values)
}

/// Evaluates an eval-declared function after call arguments preserve names and ref targets.
pub(in crate::interpreter) fn eval_dynamic_function_with_evaluated_args(
    function: &EvalFunction,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_dynamic_function_with_evaluated_args_and_ref_flags(
        function,
        function.parameter_is_by_ref(),
        evaluated_args,
        context,
        values,
    )
}

/// Evaluates an eval-declared function with caller-selected by-ref binding flags.
pub(in crate::interpreter) fn eval_dynamic_function_with_evaluated_args_and_ref_flags(
    function: &EvalFunction,
    parameter_is_by_ref: &[bool],
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_dynamic_function_with_evaluated_args_and_ref_mode(
        function,
        parameter_is_by_ref,
        evaluated_args,
        EvalByRefBindingMode::RequireTarget,
        context,
        values,
    )
}

/// Evaluates an eval-declared function with caller-selected by-ref mode.
pub(in crate::interpreter) fn eval_dynamic_function_with_evaluated_args_and_ref_mode(
    function: &EvalFunction,
    parameter_is_by_ref: &[bool],
    evaluated_args: Vec<EvaluatedCallArg>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let static_names = static_var_names(function.body());
    context.push_function(function.name());
    // Named functions have global lexical scope even when a method calls them. Empty sentinels
    // hide the caller's class and late-static scopes until this activation returns.
    context.push_class_scope(String::new());
    context.push_called_class_scope(String::new());
    let declaration = function_declaration(function);
    let bound_call = match bind_evaluated_function_args_with_ref_mode(
        EvalCallee::declared(function.name(), declaration),
        function.name(),
        function.params(),
        function.parameter_types(),
        function.parameter_defaults(),
        parameter_is_by_ref,
        function.parameter_is_variadic(),
        evaluated_args,
        by_ref_mode,
        context,
        values,
    ) {
        Ok(args) => args,
        Err(status) => {
            context.pop_called_class_scope();
            context.pop_class_scope();
            context.pop_function();
            return Err(status);
        }
    };
    let BoundEvalFunctionArgs {
        params: binding_params,
        parameter_is_by_ref: binding_by_ref,
        args: evaluated_args,
        mut frame,
    } = bound_call;
    let scope_parameter_is_by_ref =
        method_scope_parameter_ref_flags(&binding_by_ref, &evaluated_args, by_ref_mode);
    let mut function_scope = ElephcEvalScope::new();
    let binding_result = bind_method_scope_args(
        &mut function_scope,
        &binding_params,
        &scope_parameter_is_by_ref,
        &evaluated_args,
        context,
        values,
    );
    frame.bind_scope(&function_scope);
    frame.set_sensitive_parameters(function.parameter_attributes(), function.parameter_is_variadic());
    context.push_function_args(frame);
    // Argument binding above used the caller's mode, which is what PHP keys call-site coercion
    // on. The body and its return coercion run under the declaring fragment's mode.
    let caller_strict_types = context.strict_types();
    context.set_strict_types(function.strict_types());
    let site = function_site(function);
    let result = binding_result.and_then(|()| {
        if let Some(body) = function.bytecode().cloned() {
            super::super::bytecode::execute_bound_body(body, context, &mut function_scope, values)
        } else {
            execute_statements(function.body(), context, &mut function_scope, values)
        }
    });
    let persist_result = persist_static_locals(
        context,
        function.name(),
        &static_names,
        &function_scope,
        values,
    );
    let writeback_result = write_back_method_ref_args(
        function.params(),
        &evaluated_args,
        &function_scope,
        context,
        values,
    );
    let return_result = match (persist_result, writeback_result, result) {
        (Err(status), _, _) | (_, Err(status), _) | (_, _, Err(status)) => Err(status),
        (Ok(()), Ok(()), Ok(control)) => {
            locate_implicit_return(&control, function.source_location());
            eval_declared_return_control_value(
                function.name(),
                function.return_type(),
                None,
                None,
                control,
                context,
                values,
            )
        }
    };
    context.set_strict_types(caller_strict_types);
    drop(site);
    let return_result = retain_static_local_return(
        return_result,
        &static_names,
        &function_scope,
        values,
    );
    let return_result = release_function_args(return_result, context, values);
    context.pop_called_class_scope();
    context.pop_class_scope();
    let return_result = finish_activation_scope(&mut function_scope, return_result, context, values);
    let return_result = finish_native_bound_call(return_result, &evaluated_args, context, values);
    context.pop_function();
    return_result
}

/// Evaluates one runtime eval closure after callback arguments preserve names and ref targets.
pub(in crate::interpreter) fn eval_closure_with_evaluated_args(
    closure: &EvalClosure,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_closure_with_optional_binding(
        closure,
        function_ref_flags(closure),
        EvalByRefBindingMode::RequireTarget,
        None,
        evaluated_args,
        context,
        values,
    )
}

/// Evaluates one runtime eval closure with `$this` and an optional binding scope.
pub(in crate::interpreter) fn eval_closure_with_evaluated_args_and_bound_this_scope(
    closure: &EvalClosure,
    bound_this: RuntimeCellHandle,
    bound_scope: Option<String>,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if closure.is_static() {
        values.warning("Cannot bind an instance to a static closure")?;
        return values.null();
    }
    let called_class = eval_closure_bound_object_class_name(bound_this, context, values)?;
    let class_scope = bound_scope.unwrap_or_else(|| called_class.clone());
    eval_closure_with_optional_binding(
        closure,
        function_ref_flags(closure),
        EvalByRefBindingMode::RequireTarget,
        Some(EvalClosureBinding {
            this_object: Some(bound_this),
            class_scope,
            called_class,
        }),
        evaluated_args,
        context,
        values,
    )
}

/// Evaluates a runtime eval closure with `$this`, scope, and caller-selected by-ref flags.
pub(in crate::interpreter) fn eval_closure_with_evaluated_args_and_bound_this_scope_ref_flags(
    closure: &EvalClosure,
    bound_this: RuntimeCellHandle,
    bound_scope: Option<String>,
    parameter_is_by_ref: &[bool],
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if closure.is_static() {
        values.warning("Cannot bind an instance to a static closure")?;
        return values.null();
    }
    let called_class = eval_closure_bound_object_class_name(bound_this, context, values)?;
    let class_scope = bound_scope.unwrap_or_else(|| called_class.clone());
    eval_closure_with_optional_binding(
        closure,
        parameter_is_by_ref,
        EvalByRefBindingMode::RequireTarget,
        Some(EvalClosureBinding {
            this_object: Some(bound_this),
            class_scope,
            called_class,
        }),
        evaluated_args,
        context,
        values,
    )
}

/// Evaluates a runtime eval closure with `$this`, scope, and caller-selected by-ref mode.
pub(in crate::interpreter) fn eval_closure_with_evaluated_args_and_bound_this_scope_ref_mode(
    closure: &EvalClosure,
    bound_this: RuntimeCellHandle,
    bound_scope: Option<String>,
    parameter_is_by_ref: &[bool],
    evaluated_args: Vec<EvaluatedCallArg>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if closure.is_static() {
        values.warning("Cannot bind an instance to a static closure")?;
        return values.null();
    }
    let called_class = eval_closure_bound_object_class_name(bound_this, context, values)?;
    let class_scope = bound_scope.unwrap_or_else(|| called_class.clone());
    eval_closure_with_optional_binding(
        closure,
        parameter_is_by_ref,
        by_ref_mode,
        Some(EvalClosureBinding {
            this_object: Some(bound_this),
            class_scope,
            called_class,
        }),
        evaluated_args,
        context,
        values,
    )
}

/// Evaluates one runtime eval closure with a class scope but no `$this` binding.
pub(in crate::interpreter) fn eval_closure_with_evaluated_args_and_bound_scope(
    closure: &EvalClosure,
    bound_scope: Option<String>,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(class_scope) = bound_scope else {
        return eval_closure_with_evaluated_args(closure, evaluated_args, context, values);
    };
    eval_closure_with_optional_binding(
        closure,
        function_ref_flags(closure),
        EvalByRefBindingMode::RequireTarget,
        Some(EvalClosureBinding {
            this_object: None,
            called_class: class_scope.clone(),
            class_scope,
        }),
        evaluated_args,
        context,
        values,
    )
}

/// Evaluates a runtime eval closure with scope-only binding and caller-selected by-ref flags.
pub(in crate::interpreter) fn eval_closure_with_evaluated_args_and_bound_scope_ref_flags(
    closure: &EvalClosure,
    bound_scope: Option<String>,
    parameter_is_by_ref: &[bool],
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(class_scope) = bound_scope else {
        return eval_closure_with_optional_binding(
            closure,
            parameter_is_by_ref,
            EvalByRefBindingMode::RequireTarget,
            None,
            evaluated_args,
            context,
            values,
        );
    };
    eval_closure_with_optional_binding(
        closure,
        parameter_is_by_ref,
        EvalByRefBindingMode::RequireTarget,
        Some(EvalClosureBinding {
            this_object: None,
            called_class: class_scope.clone(),
            class_scope,
        }),
        evaluated_args,
        context,
        values,
    )
}

/// Evaluates a scope-only runtime eval closure with caller-selected by-ref mode.
pub(in crate::interpreter) fn eval_closure_with_evaluated_args_and_bound_scope_ref_mode(
    closure: &EvalClosure,
    bound_scope: Option<String>,
    parameter_is_by_ref: &[bool],
    evaluated_args: Vec<EvaluatedCallArg>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(class_scope) = bound_scope else {
        return eval_closure_with_optional_binding(
            closure,
            parameter_is_by_ref,
            by_ref_mode,
            None,
            evaluated_args,
            context,
            values,
        );
    };
    eval_closure_with_optional_binding(
        closure,
        parameter_is_by_ref,
        by_ref_mode,
        Some(EvalClosureBinding {
            this_object: None,
            called_class: class_scope.clone(),
            class_scope,
        }),
        evaluated_args,
        context,
        values,
    )
}

/// Class binding metadata for a runtime eval closure invocation.
struct EvalClosureBinding {
    this_object: Option<RuntimeCellHandle>,
    class_scope: String,
    called_class: String,
}

/// Returns where a function or closure is declared, for the errors of its refused arguments.
fn function_declaration(function: &EvalFunction) -> EvalCalleeDeclaration<'static> {
    EvalCalleeDeclaration {
        file: function.source_file(),
        line: function.source_location().map_or(1, |location| location.start_line()),
        class: None,
        object: None,
        is_static: false,
    }
}

/// Enters the body of a function or closure: the file that declared it and its first line.
fn function_site(function: &EvalFunction) -> SiteGuard {
    let line = function.source_location().map_or(1, |location| location.start_line());
    SiteGuard::enter(function.source_file(), line)
}

/// Returns the name PHP gives a closure in diagnostics.
///
/// PHP 8.4 names a closure after where it is declared, `{closure:<file>:<line>}`; earlier
/// profiles print `{closure}`. Eval records the declaring file and line but not the enclosing
/// function, which PHP names instead of the file for a closure declared inside `f`
/// (`{closure:f():<line>}`).
fn eval_closure_display_name(function: &EvalFunction, context: &ElephcEvalContext) -> String {
    let file = function.source_file().map_or_else(|| context.eval_file_magic(), str::to_string);
    match function.source_location() {
        Some(location)
            if crate::eval_php_profile::eval_php_minor_version() >= 4 && !file.is_empty() =>
        {
            format!("{{closure:{file}:{}}}", location.start_line())
        }
        _ => "{closure}".to_string(),
    }
}

/// Returns the closure function's declared by-reference parameter flags.
fn function_ref_flags(closure: &EvalClosure) -> &[bool] {
    closure.function().parameter_is_by_ref()
}

/// Evaluates one runtime eval closure with optional class and `$this` binding metadata.
fn eval_closure_with_optional_binding(
    closure: &EvalClosure,
    parameter_is_by_ref: &[bool],
    by_ref_mode: EvalByRefBindingMode<'_>,
    binding: Option<EvalClosureBinding>,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let function = closure.function();
    let static_names = static_var_names(function.body());
    let bound_class_pushed = binding.is_some();
    let generator_call = closure.generator_call();
    let lengths = context.activation_lengths();
    context.push_function(function.name());
    if let Some(call) = generator_call {
        context.push_generator_magic_scope(call);
    }
    if let Some(binding) = &binding {
        context.push_class_scope(binding.class_scope.clone());
        context.push_called_class_scope(
            generator_call
                .and_then(|call| call.called_class.clone())
                .unwrap_or_else(|| binding.called_class.clone()),
        );
    }
    // Each copy of a trait method creates its own closure op_array in php-src, so the
    // closure's default cache is keyed by the class whose code created it as well.
    let default_site = closure.default_site();
    let display_name = eval_closure_display_name(function, context);
    let declaration = EvalCalleeDeclaration {
        class: binding.as_ref().map(|binding| binding.class_scope.as_str()),
        object: binding.as_ref().and_then(|binding| binding.this_object),
        is_static: binding.as_ref().is_some_and(|binding| binding.this_object.is_none()),
        ..function_declaration(function)
    };
    let bound_call = match bind_evaluated_function_args_with_ref_mode(
        EvalCallee::declared(&display_name, declaration),
        &default_site,
        function.params(),
        function.parameter_types(),
        function.parameter_defaults(),
        parameter_is_by_ref,
        function.parameter_is_variadic(),
        evaluated_args,
        by_ref_mode,
        context,
        values,
    ) {
        Ok(args) => args,
        Err(status) => {
            if bound_class_pushed {
                context.pop_called_class_scope();
                context.pop_class_scope();
            }
            if generator_call.is_some_and(|call| call.has_magic()) {
                context.pop_magic_scope();
            }
            context.pop_function();
            return Err(status);
        }
    };
    let BoundEvalFunctionArgs {
        params: binding_params,
        parameter_is_by_ref: binding_by_ref,
        args: evaluated_args,
        mut frame,
    } = bound_call;
    // A generator body reports the arguments of the call that created it. The closure keeps its
    // own references to the surplus ones, so the frame, which releases them, takes its own.
    if let Some(call) = generator_call {
        let surplus = call.surplus.iter().map(|&cell| values.retain(cell)).collect::<Result<_, _>>()?;
        frame = crate::context::EvalFunctionArgsFrame::new(call.regular_params.clone(), call.actual_count, surplus);
    }
    let mut function_scope = ElephcEvalScope::new();
    bind_closure_captures(&mut function_scope, closure.captures());
    let backtrace_class = binding
        .as_ref()
        .map(|binding| binding.class_scope.clone());
    let backtrace_object = binding.as_ref().and_then(|binding| binding.this_object);
    if let Some(object) = backtrace_object {
        function_scope.set("this", object, ScopeCellOwnership::Borrowed);
    }
    let scope_parameter_is_by_ref =
        method_scope_parameter_ref_flags(&binding_by_ref, &evaluated_args, by_ref_mode);
    let binding_result = bind_method_scope_args(
        &mut function_scope,
        &binding_params,
        &scope_parameter_is_by_ref,
        &evaluated_args,
        context,
        values,
    );
    frame.bind_scope(&function_scope);
    frame.set_sensitive_parameters(function.parameter_attributes(), function.parameter_is_variadic());
    context.push_function_args_with_backtrace(
        frame,
        backtrace_class,
        backtrace_object,
        backtrace_object.is_none(),
    );
    if generator_call.is_some() {
        function_scope.set_generator_depths(context.activation_depths_since(lengths));
    }
    // Argument binding above used the caller's mode; the body and its return coercion run under
    // the mode of the fragment that declared this closure.
    let caller_strict_types = context.strict_types();
    if generator_call.is_some() {
        function_scope.set_generator_resumer_strict_types(caller_strict_types);
    }
    context.set_strict_types(function.strict_types());
    let site = function_site(function);
    let result = binding_result.and_then(|()| {
        if let Some(body) = function.bytecode().cloned() {
            super::super::bytecode::execute_bound_body(body, context, &mut function_scope, values)
        } else {
            execute_statements(function.body(), context, &mut function_scope, values)
        }
    });
    let persist_result = persist_static_locals(
        context,
        function.name(),
        &static_names,
        &function_scope,
        values,
    );
    let capture_writeback_result =
        write_back_closure_ref_captures(closure.captures(), &function_scope, context, values);
    let arg_writeback_result = write_back_method_ref_args(
        function.params(),
        &evaluated_args,
        &function_scope,
        context,
        values,
    );
    let return_result = match (
        persist_result,
        capture_writeback_result,
        arg_writeback_result,
        result,
    ) {
        (Err(status), _, _, _)
        | (_, Err(status), _, _)
        | (_, _, Err(status), _)
        | (_, _, _, Err(status)) => Err(status),
        (Ok(()), Ok(()), Ok(()), Ok(control)) => {
            locate_implicit_return(&control, function.source_location());
            eval_declared_return_control_value(
                &eval_closure_display_name(function, context),
                function.return_type(),
                None,
                None,
                control,
                context,
                values,
            )
        }
    };
    // A generator body may end under a later resumer than the one that started it.
    context.set_strict_types(function_scope.generator_resumer_strict_types().unwrap_or(caller_strict_types));
    drop(site);
    let return_result = retain_static_local_return(
        return_result,
        &static_names,
        &function_scope,
        values,
    );
    if bound_class_pushed {
        context.pop_called_class_scope();
        context.pop_class_scope();
    }
    let return_result = release_function_args(return_result, context, values);
    let return_result = finish_activation_scope(&mut function_scope, return_result, context, values);
    let return_result = finish_native_bound_call(return_result, &evaluated_args, context, values);
    if generator_call.is_some_and(|call| call.has_magic()) {
        context.pop_magic_scope();
    }
    context.pop_function();
    return_result
}

/// Returns the PHP class name used as the bound scope for `Closure::call()`.
pub(in crate::interpreter) fn eval_closure_bound_object_class_name(
    object: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    if values.type_tag(object)? != EVAL_TAG_OBJECT {
        return Err(EvalStatus::RuntimeFatal);
    }
    if let Ok(identity) = values.object_identity(object) {
        if let Some(class) = context.dynamic_object_class(identity) {
            return Ok(class.name().to_string());
        }
    }
    runtime_object_class_name(object, values)
}

/// Seeds one closure activation scope with values captured when the closure was created.
fn bind_closure_captures(
    function_scope: &mut ElephcEvalScope,
    captures: &[EvalClosureCaptureBinding],
) {
    for capture in captures {
        if let Some(target) = capture.by_ref_target().cloned() {
            function_scope.set_reference(
                capture.name().to_string(),
                capture.name().to_string(),
                capture.value(),
                ScopeCellOwnership::Borrowed,
            );
            function_scope.set_reference_target(capture.name().to_string(), target);
        } else {
            function_scope.set(
                capture.name().to_string(),
                capture.value(),
                ScopeCellOwnership::Borrowed,
            );
        }
    }
}

/// Writes modified by-reference closure captures back to their defining caller targets.
fn write_back_closure_ref_captures(
    captures: &[EvalClosureCaptureBinding],
    function_scope: &ElephcEvalScope,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for capture in captures {
        let Some(target) = capture.by_ref_target() else {
            continue;
        };
        let Some(entry) = function_scope
            .entry(capture.name())
            .filter(|entry| entry.flags().is_visible() && entry.flags().by_ref)
        else {
            continue;
        };
        write_back_method_ref_target(target, entry.cell(), context, values)?;
    }
    Ok(())
}

/// Persists static local variables from one eval-declared function activation.
pub(in crate::interpreter) fn persist_static_locals(
    context: &mut ElephcEvalContext,
    function_name: &str,
    names: &[String],
    scope: &ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for name in names {
        if let Some(cell) = scope.visible_cell(name) {
            if context.static_local(function_name, name) == Some(cell) { continue; }
            let cell = values.retain(cell)?;
            if let Some(replaced) =
                context.set_static_local(function_name.to_string(), name.clone(), cell)
            {
                values.release(replaced)?;
            }
        }
    }
    Ok(())
}

/// Retains a borrowed return before its activation releases local owners.
pub(in crate::interpreter) fn retain_static_local_return(
    result: Result<RuntimeCellHandle, EvalStatus>,
    _static_names: &[String],
    _scope: &ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let result = result?;
    if result.is_borrowed() { values.retain(result) } else { Ok(result) }
}

/// One source-order static local declaration and its initializer expression.
#[derive(Clone)]
pub(in crate::interpreter) struct EvalStaticVarInitializer {
    pub name: String,
    pub init: EvalExpr,
}

/// Returns the distinct static local names declared anywhere in an eval function body.
pub(in crate::interpreter) fn static_var_names(body: &[EvalStmt]) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = std::collections::HashSet::new();
    visit_static_var_declarations(body, &mut seen, &mut |name, _| {
        names.push(name.to_string());
    });
    names
}

/// Returns static local declarations and initializers in first-seen source order.
pub(in crate::interpreter) fn static_var_initializers(
    body: &[EvalStmt],
) -> Vec<EvalStaticVarInitializer> {
    let mut vars = Vec::new();
    let mut seen = std::collections::HashSet::new();
    visit_static_var_declarations(body, &mut seen, &mut |name, init| {
        vars.push(EvalStaticVarInitializer {
            name: name.to_string(),
            init: init.clone(),
        });
    });
    vars
}

/// Visits distinct static local declarations in first-seen source order.
fn visit_static_var_declarations(
    body: &[EvalStmt],
    seen: &mut std::collections::HashSet<String>,
    visitor: &mut impl FnMut(&str, &EvalExpr),
) {
    for stmt in body {
        match stmt {
            EvalStmt::StaticVar { name, init } => {
                if seen.insert(name.clone()) {
                    visitor(name, init);
                }
            }
            EvalStmt::DoWhile { body, .. }
            | EvalStmt::Foreach { body, .. }
            | EvalStmt::ForeachReference { body, .. }
            | EvalStmt::For { body, .. }
            | EvalStmt::While { body, .. } => visit_static_var_declarations(body, seen, visitor),
            EvalStmt::FunctionDecl { .. } | EvalStmt::GenericDecl(_) => {}
            EvalStmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                visit_static_var_declarations(then_branch, seen, visitor);
                visit_static_var_declarations(else_branch, seen, visitor);
            }
            EvalStmt::Switch { cases, .. } => {
                for case in cases {
                    visit_static_var_declarations(&case.body, seen, visitor);
                }
            }
            EvalStmt::Try {
                body,
                catches,
                finally_body,
            } => {
                visit_static_var_declarations(body, seen, visitor);
                for catch in catches {
                    visit_static_var_declarations(&catch.body, seen, visitor);
                }
                visit_static_var_declarations(finally_body, seen, visitor);
            }
            EvalStmt::Line(_)
            | EvalStmt::Generator(_)
            | EvalStmt::ArrayAppendVar { .. }
            | EvalStmt::ArraySetVar { .. }
            | EvalStmt::StoreElementResult { .. }
            | EvalStmt::ElementUpdateRead { .. }
            | EvalStmt::DimensionWrite { .. }
            | EvalStmt::Break
            | EvalStmt::Goto(_)
            | EvalStmt::Label(_)
            | EvalStmt::ClassDecl(_)
            | EvalStmt::Continue
            | EvalStmt::BreakLevels(_)
            | EvalStmt::ContinueLevels(_)
            | EvalStmt::Echo(_)
            | EvalStmt::EnumDecl(_)
            | EvalStmt::Expr(_)
            | EvalStmt::Global { .. }
            | EvalStmt::ConstDecl { .. }
            | EvalStmt::InterfaceDecl(_)
            | EvalStmt::DynamicPropertyArrayAppend { .. }
            | EvalStmt::DynamicPropertyArraySet { .. }
            | EvalStmt::DynamicPropertyCompoundAssign { .. }
            | EvalStmt::DynamicPropertyIncDec { .. }
            | EvalStmt::DynamicPropertyReferenceBind { .. }
            | EvalStmt::DynamicPropertySet { .. }
            | EvalStmt::DynamicStaticPropertyArrayAppend { .. }
            | EvalStmt::DynamicStaticPropertyArraySet { .. }
            | EvalStmt::DynamicStaticPropertyIncDec { .. }
            | EvalStmt::DynamicStaticPropertyReferenceBind { .. }
            | EvalStmt::DynamicStaticPropertyNameArrayAppend { .. }
            | EvalStmt::DynamicStaticPropertyNameArraySet { .. }
            | EvalStmt::DynamicStaticPropertyNameIncDec { .. }
            | EvalStmt::DynamicStaticPropertyNameReferenceBind { .. }
            | EvalStmt::DynamicStaticPropertyNameSet { .. }
            | EvalStmt::DynamicStaticPropertySet { .. }
            | EvalStmt::PropertyReferenceBind { .. }
            | EvalStmt::PropertyArrayAppend { .. }
            | EvalStmt::PropertyArraySet { .. }
            | EvalStmt::PropertyCompoundAssign { .. }
            | EvalStmt::PropertyIncDec { .. }
            | EvalStmt::PropertySet { .. }
            | EvalStmt::ReferenceAssign { .. }
            | EvalStmt::BindLocalReference { .. }
            | EvalStmt::BindGlobal { .. }
            | EvalStmt::UnsetGlobal { .. }
            | EvalStmt::Return(_)
            | EvalStmt::StaticPropertyArrayAppend { .. }
            | EvalStmt::StaticPropertyArraySet { .. }
            | EvalStmt::StaticPropertyIncDec { .. }
            | EvalStmt::StaticPropertyReferenceBind { .. }
            | EvalStmt::StaticPropertySet { .. }
            | EvalStmt::TypedVar { .. }
            | EvalStmt::StoreVar { .. }
            | EvalStmt::IncDecVar { .. }
            | EvalStmt::Throw(_)
            | EvalStmt::TraitDecl(_)
            | EvalStmt::UnsetArrayElement { .. }
            | EvalStmt::UnsetDynamicProperty { .. }
            | EvalStmt::UnsetDynamicStaticProperty { .. }
            | EvalStmt::UnsetDynamicStaticPropertyName { .. }
            | EvalStmt::UnsetProperty { .. }
            | EvalStmt::UnsetStaticProperty { .. }
            | EvalStmt::UnsetVar { .. }
            | EvalStmt::GcCollect => {}
        }
    }
}
