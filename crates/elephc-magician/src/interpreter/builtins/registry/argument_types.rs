//! Purpose:
//! Checks evaluated builtin arguments against the shared contract before any implementation runs.
//!
//! Called from:
//! - `super::eval_declared_builtin_values_call_from_scope()`, where every evaluated call meets.
//!
//! Key details:
//! - PHP parses an internal function's parameters before its body: a value the declared type
//!   refuses is a `TypeError`, `null` for a scalar is deprecated, other scalars are converted.
//! - The shared contract is the source of the types, including the PHP declarations it keeps
//!   beside `params` (`elephc_builtin_contract::php_parameter_types`).
//! - By-reference parameters are left to the handlers that own their storage.
//! - A class type refuses only values that are not objects: the handlers know their own objects.
//! - A stream filter's brigade is not checked: interpreted filters receive it as an object.

use super::*;
use elephc_builtin_contract::{
    gmp_parameter_type, php_array_tail, php_parameter_types, php_trailing_parameter_name,
    BuiltinContract, BuiltinKind, DefaultSpec, PhpModule, TypeSpec,
};

/// Arguments ready for a builtin implementation, with the conversions the call must release.
pub(in crate::interpreter) struct CheckedBuiltinArguments {
    /// Values in call order, converted where PHP converts them.
    pub(in crate::interpreter) arguments: Vec<RuntimeCellHandle>,
    /// Converted values this check allocated.
    pub(in crate::interpreter) owned: Vec<RuntimeCellHandle>,
}

/// The check PHP applies to one parameter before the builtin's body runs.
pub(in crate::interpreter) struct EvalArgumentCheck {
    /// Type as PHP prints it.
    label: TypeSpec,
    /// Name PHP prints, absent for the variadic tail.
    parameter: Option<&'static str>,
    /// Accepted members of `label`.
    shape: ParameterShape,
}

/// Every argument check of one builtin, resolved once when the registry is built.
#[derive(Default)]
pub(in crate::interpreter) struct EvalArgumentChecks {
    fixed: Box<[Option<EvalArgumentCheck>]>,
    /// Whether every argument after the fixed ones must be an array.
    array_tail: bool,
}

impl EvalArgumentChecks {
    /// Resolves the checks of one contract.
    pub(in crate::interpreter) fn new(contract: &'static BuiltinContract) -> Self {
        // Compiler extensions describe raw addresses and buffers, and the mbstring runtime
        // parses its own parameters.
        if contract.extension
            || contract.kind == BuiltinKind::LanguageConstruct
            || contract.module == PhpModule::Mbstring
        {
            return Self::default();
        }
        let listed = php_parameter_types(contract.name).collect::<Vec<_>>();
        let tail = php_array_tail(contract.name);
        let count = listed.iter().map(|(number, _)| *number).fold(contract.params.len(), usize::max);
        let fixed = (0..count)
            .map(|index| {
                let parameter = contract.params.get(index);
                let label = listed
                    .iter()
                    .find(|(number, _)| *number == index + 1)
                    .map(|(_, ty)| *ty)
                    .or_else(|| tail.filter(|first| index >= *first).map(|_| TypeSpec::Array))
                    .or_else(|| parameter.filter(|parameter| !parameter.by_ref).map(|parameter| parameter.ty))?;
                let label = if contract.module == PhpModule::Gmp { gmp_parameter_type(label) } else { label };
                let mut shape = ParameterShape::new(label)?;
                shape.allows_null |= parameter.and_then(|parameter| parameter.default) == Some(DefaultSpec::Null);
                let parameter = parameter
                    .map(|parameter| parameter.name)
                    .or_else(|| php_trailing_parameter_name(contract.name, index + 1));
                Some(EvalArgumentCheck { label, parameter, shape })
            })
            .collect();
        Self { fixed, array_tail: tail.is_some() }
    }

    /// Returns the check of the argument at `index`, if its type is one eval can decide.
    fn get(&self, index: usize) -> Option<&EvalArgumentCheck> {
        match self.fixed.get(index) {
            Some(check) => check.as_ref(),
            None => self.array_tail.then_some(&*ARRAY_ELEMENT),
        }
    }
}

/// The check of an array variadic, which has no name of its own.
static ARRAY_ELEMENT: std::sync::LazyLock<EvalArgumentCheck> = std::sync::LazyLock::new(|| EvalArgumentCheck {
    label: TypeSpec::Array,
    parameter: None,
    shape: ParameterShape::new(TypeSpec::Array).expect("array is a decidable type"),
});

/// Splits a declared type into the members a value is checked against.
struct ParameterShape {
    variants: Vec<EvalParameterTypeVariant>,
    allows_null: bool,
    resource: bool,
    callable: bool,
}

impl ParameterShape {
    /// Reads one contract type, or returns `None` when it accepts any PHP value.
    fn new(ty: TypeSpec) -> Option<Self> {
        let mut shape = Self { variants: Vec::new(), allows_null: false, resource: false, callable: false };
        match ty {
            TypeSpec::Union(members) => members.iter().try_for_each(|member| shape.add(*member)),
            TypeSpec::Nullable(inner) => {
                shape.allows_null = true;
                shape.add(*inner)
            }
            ty => shape.add(ty),
        }?;
        Some(shape)
    }

    /// Adds one atomic member, or returns `None` for one that this check does not decide.
    fn add(&mut self, ty: TypeSpec) -> Option<()> {
        let variant = match ty {
            TypeSpec::Int => EvalParameterTypeVariant::Int,
            TypeSpec::Float => EvalParameterTypeVariant::Float,
            TypeSpec::Str => EvalParameterTypeVariant::String,
            TypeSpec::Bool => EvalParameterTypeVariant::Bool,
            TypeSpec::Array => EvalParameterTypeVariant::Array,
            TypeSpec::Object => EvalParameterTypeVariant::Object,
            TypeSpec::Null => {
                self.allows_null = true;
                return Some(());
            }
            TypeSpec::Callable => {
                self.callable = true;
                return Some(());
            }
            TypeSpec::Class(name) if name.eq_ignore_ascii_case("resource") => {
                self.resource = true;
                return Some(());
            }
            TypeSpec::Class("HashContext") => {
                // Interpreted code holds a hash context as a resource.
                self.resource = true;
                EvalParameterTypeVariant::Object
            }
            TypeSpec::Class("array") => {
                self.variants.push(EvalParameterTypeVariant::Array);
                EvalParameterTypeVariant::Object
            }
            TypeSpec::Class(_) => EvalParameterTypeVariant::Object,
            _ => return None,
        };
        self.variants.push(variant);
        Some(())
    }

    /// Returns whether a value of runtime type `tag` needs no conversion.
    fn accepts(&self, tag: u64) -> bool {
        let wanted = match tag {
            EVAL_TAG_NULL => return self.allows_null,
            EVAL_TAG_RESOURCE => return self.resource,
            EVAL_TAG_INT => EvalParameterTypeVariant::Int,
            EVAL_TAG_FLOAT => EvalParameterTypeVariant::Float,
            EVAL_TAG_STRING => EvalParameterTypeVariant::String,
            EVAL_TAG_BOOL => EvalParameterTypeVariant::Bool,
            EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => EvalParameterTypeVariant::Array,
            EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE => EvalParameterTypeVariant::Object,
            _ => return true,
        };
        self.variants.contains(&wanted)
    }
}

/// Checks and converts the evaluated arguments of one builtin call.
///
/// Returns `None` when every value already fits, which is the common case and allocates nothing.
pub(in crate::interpreter) fn eval_check_builtin_argument_types(
    spec: &EvalBuiltinSpec,
    arguments: &[RuntimeCellHandle],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<CheckedBuiltinArguments>, EvalStatus> {
    eval_check_extremum_argument(spec.name, arguments, context, values)?;
    let mut checked: Option<CheckedBuiltinArguments> = None;
    for (index, &value) in arguments.iter().enumerate() {
        let converted = eval_check_builtin_argument(spec, index, value, lexical_scope, context, values);
        let converted = match converted {
            Ok(None) => continue,
            Ok(Some(converted)) => converted,
            Err(status) => {
                for value in checked.into_iter().flat_map(|checked| checked.owned) {
                    let _ = eval_release_value(context, values, value);
                }
                return Err(status);
            }
        };
        let checked = checked.get_or_insert_with(|| CheckedBuiltinArguments {
            arguments: arguments.to_vec(),
            owned: Vec::new(),
        });
        checked.arguments[index] = converted.borrowed();
        checked.owned.push(converted);
    }
    Ok(checked)
}

/// Checks one argument and returns its owned conversion when PHP converts it.
pub(in crate::interpreter) fn eval_check_builtin_argument(
    spec: &EvalBuiltinSpec,
    index: usize,
    value: RuntimeCellHandle,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(check) = spec.argument_checks.get(index) else { return Ok(None) };
    let (label, parameter, shape) = (check.label, check.parameter, &check.shape);
    let tag = values.type_tag(value)?;
    if shape.callable {
        if tag != EVAL_TAG_NULL || !shape.allows_null {
            eval_validate_builtin_callback(
                value, spec.name, index + 1, parameter.unwrap_or("callback"), shape.allows_null,
                lexical_scope, context, values,
            )?;
        }
        return Ok(None);
    }
    if shape.accepts(tag) {
        // A finalized hash context stays a HashContext, which its own functions refuse.
        let stream = !shape.variants.contains(&EvalParameterTypeVariant::Object);
        if tag == EVAL_TAG_RESOURCE && stream && eval_resource_is_closed(value, context, values)? {
            return eval_refuse_closed_resource(spec.name, context, values).map(|()| None);
        }
        return Ok(None);
    }
    if context.strict_types() {
        if tag == EVAL_TAG_INT && shape.variants.contains(&EvalParameterTypeVariant::Float) {
            return values.cast_float(value).map(Some);
        }
    } else if tag == EVAL_TAG_NULL {
        if let Some(converted) = eval_deprecated_null_argument(
            spec.name, index + 1, parameter, label, shape, context, values,
        )? {
            return Ok(Some(converted));
        }
    } else if let Some(converted) =
        eval_weak_scalar_conversion(&shape.variants, value, context, values)?
    {
        return Ok(Some(converted));
    }
    let given = eval_given_type_name(value, context, values)?;
    let parameter = parameter.map(|name| format!(" (${name})")).unwrap_or_default();
    eval_throw_type_error(
        &format!("{}(): Argument #{}{parameter} must be of type {label}, {given} given", spec.name, index + 1),
        context,
        values,
    )
}

/// Throws PHP's `TypeError` for a handle that was closed, naming the kind the function wants.
///
/// `get_resource_id()`, `get_resource_type()` and the like still describe a closed handle.
fn eval_refuse_closed_resource(
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let kind = match name {
        "closedir" | "readdir" | "rewinddir" => "Directory",
        "fscanf" => "File-Handle",
        "get_resource_id" | "get_resource_type" => return Ok(()),
        _ => "stream",
    };
    eval_throw_type_error(
        &format!("{name}(): supplied resource is not a valid {kind} resource"),
        context,
        values,
    )
}

/// Converts `null` for a scalar parameter after PHP's deprecation, as the first scalar member.
fn eval_deprecated_null_argument(
    name: &str,
    number: usize,
    parameter: Option<&str>,
    ty: TypeSpec,
    shape: &ParameterShape,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let accepts = |wanted: EvalParameterTypeVariant| shape.variants.contains(&wanted);
    let scalar = if accepts(EvalParameterTypeVariant::Int) {
        values.int(0)
    } else if accepts(EvalParameterTypeVariant::Float) {
        values.float(0.0)
    } else if accepts(EvalParameterTypeVariant::String) {
        values.string("")
    } else if accepts(EvalParameterTypeVariant::Bool) {
        values.bool_value(false)
    } else {
        return Ok(None);
    }?;
    if !crate::eval_php_profile::eval_reports_conversion_deprecations() {
        return Ok(Some(scalar));
    }
    let parameter = parameter.map(|name| format!(" (${name})")).unwrap_or_default();
    let reported = super::super::eval_dispatch_php_error(
        &format!("{name}(): Passing null to parameter #{number}{parameter} of type {ty} is deprecated"),
        super::super::E_DEPRECATED,
        context,
        values,
    );
    if let Err(status) = reported {
        let _ = values.release(scalar);
        return Err(status);
    }
    Ok(Some(scalar))
}

/// Applies the single-argument form of `max()` and `min()`, which compares the array's elements.
fn eval_check_extremum_argument(
    name: &str,
    arguments: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let ([value], "max" | "min") = (arguments, name) else { return Ok(()) };
    if !values.is_array_like(*value)? || values.type_tag(*value)? == EVAL_TAG_OBJECT {
        let given = eval_given_type_name(*value, context, values)?;
        return eval_throw_type_error(
            &format!("{name}(): Argument #1 ($value) must be of type array, {given} given"),
            context,
            values,
        );
    }
    if values.array_len(*value)? == 0 {
        return eval_throw_builtin_value_error(
            &format!("{name}(): Argument #1 ($value) must contain at least one element"),
            context,
            values,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A parameter without a decidable PHP type accepts everything.
    #[test]
    fn open_types_are_not_checked() {
        assert!(ParameterShape::new(TypeSpec::Mixed).is_none());
        assert!(ParameterShape::new(TypeSpec::Untyped).is_none());
        assert!(ParameterShape::new(TypeSpec::Ptr).is_none());
    }
}
