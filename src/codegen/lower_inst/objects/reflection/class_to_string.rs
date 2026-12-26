//! Purpose:
//! Renders `ReflectionClass`, `ReflectionObject`, `ReflectionEnum`, interface and trait
//! `__toString()` dumps from retained metadata.
//!
//! Called from:
//! - `owner_emission` when a ReflectionClass-like object is materialized.
//!
//! Key details:
//! - Matches PHP 8.5's class dump: a leading doc comment, header, `@@` extent and the
//!   Constants / Enum cases / Static properties / Static methods / Properties / Methods
//!   sections in php-src's order.

use super::*;

/// Renders the complete PHP class-ish dump for one reflection owner.
pub(super) fn reflection_class_to_string(
    ctx: &FunctionContext<'_>,
    metadata: &ReflectionOwnerMetadata,
) -> String {
    let name = metadata.reflected_name.as_deref().unwrap_or("");
    let internal = ctx
        .module
        .class_infos
        .get(name)
        .is_some_and(|info| info.is_internal);
    let (file, start_line, end_line, _) =
        reflection_source_metadata(ctx, "ReflectionClass", metadata);
    let mut out = String::new();
    if let Some(doc) = metadata.doc_comment.as_deref() {
        out.push_str(doc);
        out.push('\n');
    }
    out.push_str(&class_dump_header(ctx, name, metadata));
    out.push_str(" {\n");
    if let Some(file) = file {
        out.push_str(&format!(
            "  @@ {file} {}-{}\n",
            start_line.unwrap_or(0),
            end_line.unwrap_or(0)
        ));
    }

    if metadata.is_enum {
        let cases = metadata
            .enum_case_members
            .iter()
            .map(enum_case_dump_line)
            .collect::<Vec<_>>();
        push_dump_section(&mut out, "Enum cases", &cases, false);
    }

    let constants = metadata
        .constant_reflection_members
        .iter()
        .filter(|member| !member.is_enum_case)
        .map(|member| constant_dump_line(ctx, member))
        .collect::<Vec<_>>();
    push_dump_section(&mut out, "Constants", &constants, false);

    let static_properties = metadata
        .property_members
        .iter()
        .filter(|member| member.flags.is_static)
        .filter(|member| !(internal && member.name.starts_with("__")))
        .map(|member| property_dump_line(ctx, member, internal))
        .collect::<Vec<_>>();
    push_dump_section(&mut out, "Static properties", &static_properties, false);

    let mut static_methods = metadata
        .method_members
        .iter()
        .filter(|member| member.flags.is_static)
        .collect::<Vec<_>>();
    if metadata.is_enum {
        // php orders an enum's inherited static surface UnitEnum::cases, BackedEnum::from,
        // BackedEnum::tryFrom before user-declared static methods.
        static_methods.sort_by_key(|member| enum_static_method_rank(&member.name));
    }
    let static_methods = static_methods
        .into_iter()
        .map(|member| enum_static_method_dump(ctx, member, name, metadata.is_enum))
        .collect::<Vec<_>>();
    push_dump_section(&mut out, "Static methods", &static_methods, true);

    let properties = metadata
        .property_members
        .iter()
        .filter(|member| !member.flags.is_static)
        .filter(|member| !(internal && member.name.starts_with("__")))
        .map(|member| property_dump_line(ctx, member, internal))
        .collect::<Vec<_>>();
    push_dump_section(&mut out, "Properties", &properties, false);

    let methods = metadata
        .method_members
        .iter()
        .filter(|member| !member.flags.is_static)
        .map(|member| reflection_listed_method_to_string(ctx, member))
        .collect::<Vec<_>>();
    push_dump_section(&mut out, "Methods", &methods, true);

    out.push_str("}\n");
    out
}

/// Renders the `Class [ ... ]` header through the opening brace's description.
fn class_dump_header(
    ctx: &FunctionContext<'_>,
    name: &str,
    metadata: &ReflectionOwnerMetadata,
) -> String {
    let internal = ctx
        .module
        .class_infos
        .get(name)
        .is_some_and(|info| info.is_internal);
    let origin = if internal {
        match elephc_builtin_contract::lookup_class(name) {
            Some(class) => format!("<internal:{}>", class.module.registered_name()),
            None => "<internal>".to_string(),
        }
    } else {
        "<user>".to_string()
    };
    let mut parts = vec![origin];
    if metadata.is_enum {
        let backing = metadata
            .type_metadata
            .as_ref()
            .map(reflection_type_metadata_to_string)
            .map(|ty| format!(": {ty}"))
            .unwrap_or_default();
        parts.push(format!("enum {name}{backing}"));
        if !metadata.interface_names.is_empty() {
            parts.push(format!("implements {}", interface_list(&metadata.interface_names)));
        }
    } else if metadata.is_interface {
        parts.push(format!("interface {name}"));
        if !metadata.interface_names.is_empty() {
            parts.push(format!("extends {}", interface_list(&metadata.interface_names)));
        }
    } else if metadata.is_trait {
        parts.push(format!("trait {name}"));
    } else {
        if metadata.is_iterable
            || metadata
                .property_members
                .iter()
                .any(|member| !member.property_hook_members.is_empty())
        {
            // php's class dump keeps the legacy `<iterateable>` marker; hooked properties set
            // the same engine flag even though `ReflectionClass::isIterable()` answers false.
            parts.push("<iterateable>".to_string());
        }
        if metadata.is_abstract {
            parts.push("abstract".to_string());
        }
        if metadata.is_final {
            parts.push("final".to_string());
        }
        if metadata.is_readonly {
            parts.push("readonly".to_string());
        }
        parts.push(format!("class {name}"));
        if let Some(parent) = metadata.parent_class_name.as_deref() {
            parts.push(format!("extends {}", reflection_dump_text(parent)));
        }
        if !metadata.interface_names.is_empty() {
            parts.push(format!("implements {}", interface_list(&metadata.interface_names)));
        }
    }
    match (metadata.is_enum, metadata.is_interface, metadata.is_trait) {
        (true, _, _) => format!("Enum [ {} ]", parts.join(" ")),
        (_, true, _) => format!("Interface [ {} ]", parts.join(" ")),
        (_, _, true) => format!("Trait [ {} ]", parts.join(" ")),
        _ => format!("Class [ {} ]", parts.join(" ")),
    }
}

/// Returns the display order of an enum's static methods.
fn enum_static_method_rank(name: &str) -> u8 {
    match name.to_ascii_lowercase().as_str() {
        "cases" => 0,
        "from" => 1,
        "tryfrom" => 2,
        _ => 3,
    }
}

/// Renders an enum static method, keeping php's internal origin and `static` return spelling.
fn enum_static_method_dump(
    ctx: &FunctionContext<'_>,
    member: &ReflectionListedMember,
    enum_name: &str,
    is_enum: bool,
) -> String {
    let mut rendered = reflection_listed_method_to_string(ctx, member);
    if !is_enum {
        return rendered;
    }
    let method = member.name.to_ascii_lowercase();
    if matches!(method.as_str(), "cases" | "from" | "tryfrom") {
        rendered = rendered.replacen("Method [ <user", "Method [ <internal", 1);
        let return_spelling = match method.as_str() {
            "from" => Some("static"),
            "tryfrom" => Some("?static"),
            _ => None,
        };
        if let (Some(return_spelling), Some(position)) =
            (return_spelling, rendered.rfind("  - Return ["))
        {
            let end = rendered[position..]
                .find('\n')
                .map(|offset| position + offset)
                .unwrap_or(rendered.len());
            rendered.replace_range(
                position..end,
                &format!("  - Return [ {return_spelling} ]"),
            );
        }
        let _ = enum_name;
    }
    rendered
}

/// Joins interface names the way php's class dump prints them.
fn interface_list(names: &[String]) -> String {
    names
        .iter()
        .map(|name| reflection_dump_text(name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Appends one dump section with four-space entries.
fn push_dump_section(out: &mut String, title: &str, entries: &[String], blank_between: bool) {
    out.push_str(&format!("\n  - {title} [{}] {{\n", entries.len()));
    for (index, entry) in entries.iter().enumerate() {
        if blank_between && index > 0 {
            out.push('\n');
        }
        for line in entry.lines() {
            if !line.is_empty() {
                out.push_str("    ");
            }
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str("  }\n");
}

/// Renders one enum case line for the Enum cases section.
fn enum_case_dump_line(member: &ReflectionListedMember) -> String {
    match &member.backing_value {
        Some(value) => format!("Case {} = {}", member.name, constant_value_dump(value)),
        None => format!("Case {}", member.name),
    }
}

/// Renders one `Constant [ ... ] { value }` entry.
fn constant_dump_line(ctx: &FunctionContext<'_>, member: &ReflectionListedMember) -> String {
    let doc = member
        .declaring_class_name
        .as_deref()
        .and_then(|declaring| {
            ctx.module.doc_comments.get(&format!(
                "constant:{}::{}",
                php_symbol_key(declaring),
                php_symbol_key(&member.name)
            ))
        })
        .map(|doc| format!("{doc}\n"))
        .unwrap_or_default();
    let mut modifiers = Vec::new();
    if member.flags.is_final {
        modifiers.push("final".to_string());
    }
    modifiers.push(reflection_property_visibility_label(member.flags).to_string());
    let ty = member
        .type_metadata
        .as_ref()
        .map(reflection_type_metadata_to_string)
        .or_else(|| {
            member
                .constant_value
                .as_ref()
                .map(constant_value_type_name)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "mixed".to_string());
    let value = member
        .constant_value
        .as_ref()
        .map(constant_value_dump)
        .unwrap_or_default();
    format!(
        "{doc}Constant [ {} {} {} ] {{ {} }}",
        modifiers.join(" "),
        ty,
        member.name,
        value
    )
}

/// Returns PHP's inferred type name for one constant value.
fn constant_value_type_name(value: &ReflectionConstantValue) -> &str {
    match value {
        ReflectionConstantValue::Int(_) => "int",
        ReflectionConstantValue::Bool(_) => "bool",
        ReflectionConstantValue::Float(_) => "float",
        ReflectionConstantValue::Str(_) => "string",
        ReflectionConstantValue::Null => "null",
        ReflectionConstantValue::EnumCase { enum_name, .. } => enum_name,
        ReflectionConstantValue::Evaluated { value, .. } => constant_value_type_name(value),
        ReflectionConstantValue::Array(_) | ReflectionConstantValue::AssocArray(_) => "array",
    }
}

/// Renders one constant value the way php's class dump prints `{ ... }`.
fn constant_value_dump(value: &ReflectionConstantValue) -> String {
    match value {
        ReflectionConstantValue::Int(value) => value.to_string(),
        ReflectionConstantValue::Bool(value) => {
            if *value { "1" } else { "" }.to_string()
        }
        ReflectionConstantValue::Float(value) => reflection_dump_float(*value),
        ReflectionConstantValue::Str(value) => value.clone(),
        ReflectionConstantValue::Null => String::new(),
        ReflectionConstantValue::EnumCase { .. } => "Object".to_string(),
        ReflectionConstantValue::Evaluated { value, .. } => constant_value_dump(value),
        ReflectionConstantValue::Array(_) | ReflectionConstantValue::AssocArray(_) => {
            "Array".to_string()
        }
    }
}

/// Renders one `Property [ ... ]` entry, including its doc comment.
fn property_dump_line(
    ctx: &FunctionContext<'_>,
    member: &ReflectionListedMember,
    internal: bool,
) -> String {
    let doc = member
        .declaring_class_name
        .as_deref()
        .and_then(|declaring| {
            ctx.module.doc_comments.get(&format!(
                "property:{}::{}",
                php_symbol_key(declaring),
                php_symbol_key(&member.name)
            ))
        })
        .map(|doc| format!("{doc}\n"))
        .unwrap_or_default();
    let declaring = member.declaring_class_name.as_deref();
    let enum_synthetic_property = declaring.is_some_and(|declaring| {
        ctx.module.enum_infos.contains_key(declaring)
            && matches!(member.name.as_str(), "name" | "value")
    });
    let set_visibility = declaring
        .and_then(|declaring| ctx.module.class_infos.get(declaring))
        .and_then(|info| info.property_set_visibilities.get(&member.name))
        .map(|visibility| visibility.clone())
        .or_else(|| enum_synthetic_property.then_some(Visibility::Protected));
    let rendered = reflection_property_to_string(
        &member.name,
        member.flags,
        member.type_metadata.as_ref(),
        member.default_value.as_ref(),
        set_visibility.as_ref(),
        &member.property_hook_members,
        !internal,
    );
    format!("{doc}{rendered}")
}
