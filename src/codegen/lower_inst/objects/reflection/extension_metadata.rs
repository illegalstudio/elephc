//! Purpose:
//! Compile-time metadata for synthetic `ReflectionExtension` objects.
//!
//! Called from:
//! - `reflection_owner_metadata` when lowering `new ReflectionExtension(...)`.
//!
//! Key details:
//! - Only scalar/string collection slots are emitted here; object collections are separate.

use super::*;

/// One extension's reflection-visible metadata.
struct ExtensionDescriptor {
    display_name: &'static str,
    class_names: &'static [&'static str],
    function_names: &'static [&'static str],
    dependencies: &'static [(&'static str, &'static str)],
}

/// php-src 8.5.10's `reflection` extension class list, in declaration order.
const REFLECTION_CLASSES: &[&str] = &[
    "ReflectionException",
    "Reflection",
    "Reflector",
    "ReflectionFunctionAbstract",
    "ReflectionFunction",
    "ReflectionGenerator",
    "ReflectionParameter",
    "ReflectionType",
    "ReflectionNamedType",
    "ReflectionUnionType",
    "ReflectionIntersectionType",
    "ReflectionMethod",
    "ReflectionClass",
    "ReflectionObject",
    "ReflectionProperty",
    "ReflectionClassConstant",
    "ReflectionExtension",
    "ReflectionZendExtension",
    "ReflectionReference",
    "ReflectionAttribute",
    "ReflectionEnum",
    "ReflectionEnumUnitCase",
    "ReflectionEnumBackedCase",
    "ReflectionFiber",
    "ReflectionConstant",
    "PropertyHookType",
];

/// php-src 8.5.10's `standard` extension classes surfaced by `getClassNames()`.
const STANDARD_CLASSES: &[&str] = &[
    "AssertionError",
    "Directory",
    "RoundingMode",
    "StreamBucket",
    "__PHP_Incomplete_Class",
    "php_user_filter",
];

/// Returns the descriptor for one extension name, or `None` for an unknown extension.
fn extension_descriptor(name: &str) -> Option<ExtensionDescriptor> {
    match name.trim_start_matches('\\').to_ascii_lowercase().as_str() {
        "reflection" => Some(ExtensionDescriptor {
            display_name: "Reflection",
            class_names: REFLECTION_CLASSES,
            function_names: &[],
            dependencies: &[],
        }),
        "standard" => Some(ExtensionDescriptor {
            display_name: "standard",
            class_names: STANDARD_CLASSES,
            function_names: &["dl"],
            dependencies: &[("uri", "Required"), ("session", "Optional")],
        }),
        "ctype" => Some(ExtensionDescriptor {
            display_name: "ctype",
            class_names: &[],
            function_names: &[],
            dependencies: &[],
        }),
        _ => None,
    }
}

/// Resolves `new ReflectionExtension(name)` metadata.
pub(super) fn reflection_extension_metadata(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
) -> Result<ReflectionOwnerMetadata> {
    let Some(name_operand) = inst.operands.first().copied() else {
        return Ok(empty_reflection_metadata());
    };
    let name = const_required_string_operand(ctx, name_operand, "ReflectionExtension")?;
    let Some(descriptor) = extension_descriptor(&name) else {
        return Ok(empty_reflection_metadata());
    };
    let mut metadata = empty_reflection_metadata();
    metadata.reflected_name = Some(descriptor.display_name.to_string());
    metadata.extension = Some(ReflectionExtensionMetadata {
        version: crate::codegen::compile_php_version()
            .version_string()
            .to_string(),
        class_names: descriptor
            .class_names
            .iter()
            .map(|name| (*name).to_string())
            .collect(),
        function_names: descriptor
            .function_names
            .iter()
            .map(|name| (*name).to_string())
            .collect(),
        dependencies: descriptor
            .dependencies
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect(),
        is_persistent: true,
        is_temporary: false,
    });
    Ok(metadata)
}

/// Resolves `new ReflectionZendExtension(name)` metadata.
pub(super) fn reflection_zend_extension_metadata(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
) -> Result<ReflectionOwnerMetadata> {
    let Some(name_operand) = inst.operands.first().copied() else {
        return Ok(empty_reflection_metadata());
    };
    let name = const_required_string_operand(ctx, name_operand, "ReflectionZendExtension")?;
    if !name.trim_start_matches('\\').eq_ignore_ascii_case("Zend OPcache") {
        return Ok(empty_reflection_metadata());
    }
    let mut metadata = empty_reflection_metadata();
    metadata.reflected_name = Some("Zend OPcache".to_string());
    metadata.zend_extension = Some(ReflectionZendExtensionMetadata {
        author: "Zend Technologies".to_string(),
        copyright: "Copyright (c)".to_string(),
        url: "http://www.zend.com/".to_string(),
        version: crate::codegen::compile_php_version()
            .version_string()
            .to_string(),
    });
    Ok(metadata)
}
