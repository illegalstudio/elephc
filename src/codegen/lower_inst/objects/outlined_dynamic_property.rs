//! Purpose:
//! Emits the runtime-name property ladders ONCE per module per key and calls them from every
//! site, instead of re-emitting a class-id search, a name comparison per declared property and
//! one load/materialize arm per declared property at each `$obj->{$name}`.
//!
//! Called from:
//! - `lower_runtime_dynamic_mixed_prop_get()` in `dynamic_property_read_entry`, for a boxed
//!   `Mixed`/`Union` receiver whose result is a boxed `Mixed`.
//! - `crate::codegen::block_emit` through `emit_pending_property_guard_helpers()`, which writes
//!   the helper bodies right behind the function that first asked for them.
//!
//! Key details:
//! - Measured on the compiled Laravel `--web` app, ONE `dynamic_prop_get` site on an untyped
//!   receiver was ~245 000 instructions: the ladder spans every declared property of the whole
//!   program. `ReadsClassAttributes::getAttributeValue` has five of them and is copied into
//!   eight classes.
//! - Helper key: the fetch mode (value read versus silent probe) and the LEXICAL scope class.
//!   Those are the only inputs the ladder's arms depend on: which `(class, name)` pairs are
//!   visible, refused, scope-dynamic or magic is a function of the module (constant), the scope
//!   class and the mode. The eval-bridge flag is a module fact too. Receiver, name and the
//!   eval-retry flag are RUNTIME arguments.
//! - Calling convention. In: boxed `Mixed` receiver in the first integer argument register, the
//!   name's pointer and length in the second and third, and in the fourth a flag that is `1`
//!   when the caller has already given the eval owner its chance. Out: the owned boxed `Mixed`
//!   answer in the integer result register, or `0` when (and only when) the flag was `0` and the
//!   receiver may be owned by an eval context. The site then runs the eval-owner probe -- it
//!   needs the site's value operands -- and, when the probe declines, calls again with the flag
//!   set. A non-object receiver never needs the probe, so it is answered right away.
//! - Everything site-specific stays at the site: loading the operands, the eval-owner probe and
//!   storing the result. The helper restricts itself to results of `Mixed` shape (the dominant
//!   case: an untyped receiver reads untyped data); any other result shape keeps the inline
//!   ladder, whose arms materialize into the site's own representation.
//! - A body with a runtime closure scope (`CLOSURE_SCOPE_LOCAL`) resolves names as each
//!   property's declaring class would and relies on the scope gate at the site. The module-wide
//!   read helper's frame holds no such local and could not tell, so such a body's reads, writes
//!   and removals go through a synthetic helper taking the hidden scope capture as one more
//!   parameter of the same name: the lowering inside resolves and gates exactly as the site
//!   would. The DeepClone polyfill's hydrators (`Closure::bind`-scoped `$o->$name = $v`) were
//!   ~3 M instructions on a small Symfony probe before this, one whole-program ladder per site;
//!   a read was 830 000 lines per site in the Symfony Demo's `OptionsResolverIntrospector`.
//! - Writes and removals (`$mixed->{$name} = $boxed`, `unset($mixed->{$name})`) are shared the same
//!   way but are emitted as ordinary synthetic EIR functions holding the one instruction, taking the
//!   receiver, the name and (for a write) the boxed value as parameters in that order. That runs the
//!   existing lowering -- frame, parameter spills, exception cleanup -- unchanged, so the ladder
//!   inside is the code the inline sites used. A write helper receives the value as a BORROWED
//!   parameter, so it retains where the inline store adopted an owning temporary; the site releases
//!   that temporary after the call (see `try_lower_outlined_mixed_prop_set`).
//! - Scope. A body's lexical scope changes the arm of only the `(class, name)` pairs it resolves
//!   differently from the global scope (its own private and protected members and those of its
//!   relatives), so a scope whose set of such pairs is empty shares the global helper, and any other
//!   scope gets a thin helper holding just those pairs that hands every other receiver or name to
//!   the global helper with the same operands (`scope_overrides_with`). Without this a class-heavy
//!   program got one full-size helper per class, which is what the inline ladders already were.
//! - `ELEPHC_NO_OUTLINED_DYNAMIC_PROPS=1` keeps the inline ladders, for size and behaviour comparisons.
//! - Not outlined: results that are not a boxed `Mixed`, receivers typed as a class or `object`
//!   (their ladder is bounded by the class subtree), writes whose value is not already a boxed
//!   `Mixed`, `DynamicPropRefCell`, and bodies with a runtime closure scope.
//! - Helper bodies are emitted behind the function that requested them, bracketed with the
//!   keyed-helper markers the parallel codegen merge deduplicates on.

use super::*;
use crate::codegen::context::{helper_marker_scope, HELPER_MARKER_CLOSE, HELPER_MARKER_OPEN};
use crate::codegen::data_section::DataSection;
use crate::codegen_support::emit::Emitter;
use crate::codegen::shared_helper::emit_shared_helper_in_scope;
use crate::codegen::shared_state::{DynamicPropHelperKind, SharedCodegenState};
use crate::ir::{Effects, IrHeapKind, IrType, Module, Ownership};

/// Readable part of the read helper's entry symbol.
const GET_PREFIX: &str = "dyn_prop_get";
/// Readable part of the write helper's entry symbol.
pub(super) const SET_PREFIX: &str = "dyn_prop_set";
/// Readable part of the removal helper's entry symbol.
pub(super) const UNSET_PREFIX: &str = "dyn_prop_unset";
/// Bytes of the outer frame that parks the eval-retry flag.
const FLAG_FRAME_BYTES: usize = 16;
/// Bytes of the frame holding the stacked receiver (offset 16) and runtime name (offset 0).
const LADDER_FRAME_BYTES: usize = 32;

/// Environment switch that keeps the old inline ladders, for size comparisons.
fn outlining_disabled() -> bool {
    std::env::var_os("ELEPHC_NO_OUTLINED_DYNAMIC_PROPS").is_some()
}

/// The cache key of the read helper for one fetch mode and scope.
fn get_helper_key(mode: PropertyFetchMode, scope: Option<&str>) -> String {
    format!("{}:{:?}:{}", GET_PREFIX, mode, scope.unwrap_or(""))
}

/// Which part of a scope's `(class, name)` overrides a scoped helper holds.
///
/// A scope's overrides split in two. Its OWN pairs are the ones only that class can see: its
/// private slots and the properties it declares itself. Its FAMILY pairs are the protected members
/// of the classes it descends from or is an ancestor of, which every scope with the same such
/// relations sees alike. Keeping both in one helper per class made every class carry a copy of
/// every relative's protected members: N classes under one base meant N helpers of N arms each (36 MB
/// of assembly for 200 classes, 22 GB for 5 000). The own helper is tiny and hands the rest to the
/// family helper, which every scope of the group shares.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OverrideLevel {
    /// Every pair the scope resolves differently (the site's view, and the pre-split helpers).
    All,
    /// Only the pairs that belong to the scope alone.
    Own,
    /// Only the pairs scopes with the same relations share.
    Family,
}

/// The helper a site, or a scoped helper that does not match, hands a read, write or removal to.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum HelperRoute {
    /// The module-wide helper.
    Global,
    /// One helper per scope holding every override (programs whose scopes cannot be grouped).
    Legacy(String),
    /// The helper of the scope's own pairs; it delegates the rest.
    Own(String),
    /// The helper of a group of scopes with the same family relations, built in this scope.
    Family(String),
}

impl HelperRoute {
    /// The php scope the helper resolves visibility from.
    pub(super) fn scope(&self) -> Option<&str> {
        match self {
            Self::Global => None,
            Self::Legacy(scope) | Self::Own(scope) | Self::Family(scope) => Some(scope),
        }
    }

    /// The suffix the helper's label prefix and cache key carry, empty for the pre-split forms.
    fn level_tag(&self) -> &'static str {
        match self {
            Self::Own(_) => "own",
            Self::Family(_) => "family",
            Self::Global | Self::Legacy(_) => "",
        }
    }

    /// The label prefix of the helper: the plain one, or the plain one plus the level.
    pub(super) fn label_prefix(&self, prefix: &str) -> String {
        match self.level_tag() {
            "" => prefix.to_string(),
            tag => format!("{prefix}_{tag}"),
        }
    }

    /// The cache key of a write or removal helper.
    pub(super) fn function_key(&self, prefix: &str) -> String {
        match self.level_tag() {
            "" => function_helper_key(prefix, self.scope()),
            tag => format!("{prefix}:{tag}:{}", self.scope().unwrap_or("")),
        }
    }

    /// The cache key of a read helper.
    fn get_key(&self, mode: PropertyFetchMode) -> String {
        match self.level_tag() {
            "" => get_helper_key(mode, self.scope()),
            tag => format!("{}:{:?}:{tag}:{}", GET_PREFIX, mode, self.scope().unwrap_or("")),
        }
    }
}

/// The level of the scoped helper a cache key names (read helpers, which have no EIR function).
fn level_of_key(key: &str) -> OverrideLevel {
    if key.contains(":family:") {
        OverrideLevel::Family
    } else if key.contains(":own:") {
        OverrideLevel::Own
    } else {
        OverrideLevel::All
    }
}

/// The level of the write or removal helper the body being lowered is, `All` for any other body.
fn body_level(ctx: &FunctionContext<'_>) -> OverrideLevel {
    let name = ctx.function.name.as_str();
    if !ctx.function.flags.is_synthetic || !name.starts_with("_eir_shared_dyn_prop_") {
        OverrideLevel::All
    } else if name.contains("_family_") {
        OverrideLevel::Family
    } else if name.contains("_own_") {
        OverrideLevel::Own
    } else {
        OverrideLevel::All
    }
}

/// How the program's scopes group by their family relations; see [`OverrideLevel`].
pub(crate) struct DynScopeGroups {
    /// Whether scopes could be grouped at all (not in a program that can run eval, whose bridge
    /// receives scopes by name).
    enabled: bool,
    /// Scope class -> the lexically smallest class with the same family relations. A class with no
    /// relation to a class declaring something non-public has no family pairs and is absent.
    family_rep: crate::fast_hash::FastMap<String, String>,
}

/// Groups the scopes of `classes` by their family relations, deterministically.
///
/// The relations are the ones `named_helper_scope_groups_in` uses, minus the scope's relation to
/// itself (that is its own helper's business): for each class declaring something scope-sensitive
/// (a non-public property, a readonly one, one with an asymmetric `set` visibility), whether the
/// scope descends from it and whether it descends from the scope.
pub(crate) fn dyn_scope_groups_in(
    classes: &crate::fast_hash::FastMap<String, crate::types::ClassInfo>,
    eval_scopes: bool,
) -> DynScopeGroups {
    let mut groups = DynScopeGroups { enabled: !eval_scopes, family_rep: Default::default() };
    if eval_scopes {
        return groups;
    }
    let mut declaring: Vec<&str> = Vec::new();
    for (name, info) in classes {
        let declarer = |property: &str| {
            info.property_declaring_classes.get(property).map(String::as_str).unwrap_or(name.as_str())
        };
        for (property, _) in &info.properties {
            if !matches!(info.property_visibilities.get(property), Some(Visibility::Public)) {
                declaring.push(declarer(property));
            }
        }
        for property in info.readonly_properties.iter().chain(info.property_set_visibilities.keys()) {
            declaring.push(declarer(property));
        }
        if info.is_readonly_class {
            declaring.push(name.as_str());
        }
    }
    declaring.sort_unstable();
    declaring.dedup();
    let index: crate::fast_hash::FastMap<&str, u32> =
        declaring.iter().enumerate().map(|(position, name)| (*name, position as u32)).collect();
    let ancestors = |class: &str| {
        let mut chain = Vec::new();
        let mut current = classes.get(class).and_then(|info| info.parent.as_deref());
        while let Some(name) = current {
            if chain.len() > classes.len() {
                break;
            }
            chain.push(name);
            current = classes.get(name).and_then(|info| info.parent.as_deref());
        }
        chain
    };
    const DESCENDS: u8 = 2;
    const ANCESTOR: u8 = 4;
    fn mark<'a>(
        relations: &mut crate::fast_hash::FastMap<&'a str, Vec<(u32, u8)>>,
        class: &'a str,
        position: u32,
        bit: u8,
    ) {
        let entry = relations.entry(class).or_default();
        match entry.iter_mut().find(|(at, _)| *at == position) {
            Some((_, bits)) => *bits |= bit,
            None => entry.push((position, bit)),
        }
    }
    let mut relations: crate::fast_hash::FastMap<&str, Vec<(u32, u8)>> = Default::default();
    for name in classes.keys() {
        for ancestor in ancestors(name) {
            if let Some(&position) = index.get(ancestor) {
                mark(&mut relations, name, position, DESCENDS);
            }
        }
    }
    for (&declaring, &position) in &index {
        for ancestor in ancestors(declaring) {
            mark(&mut relations, ancestor, position, ANCESTOR);
        }
    }
    let mut by_relations: std::collections::BTreeMap<Vec<(u32, u8)>, Vec<&str>> = Default::default();
    for (name, mut bits) in relations {
        if classes.get(name).is_some_and(|info| info.is_internal) {
            continue;
        }
        bits.sort_unstable();
        by_relations.entry(bits).or_default().push(name);
    }
    for members in by_relations.into_values() {
        let representative = members
            .iter()
            .filter(|member| classes.contains_key(**member))
            .min()
            .or_else(|| members.iter().min())
            .copied()
            .unwrap_or_default()
            .to_string();
        for member in members {
            groups.family_rep.insert(member.to_string(), representative.clone());
        }
    }
    groups
}

/// The scope groups of the module being lowered, built once.
fn dyn_scope_groups(ctx: &FunctionContext<'_>) -> std::sync::Arc<DynScopeGroups> {
    let module = ctx.module;
    ctx.shared.dyn_scope_groups(|| {
        let features = &module.required_runtime_features;
        dyn_scope_groups_in(&module.class_infos, features.eval_bridge || features.eval_scope)
    })
}

/// The scope's lexical class, without a leading backslash.
fn lexical_scope(ctx: &FunctionContext<'_>) -> Option<String> {
    ctx.function.lexical_class.as_deref().map(|class| class.trim_start_matches('\\').to_string())
}

/// Whether the override pair `(class_name, property)` belongs to the body's own scope alone: the
/// scope's private slot, or a property the scope itself declares.
fn pair_is_own(ctx: &FunctionContext<'_>, class_name: &str, property: &str) -> bool {
    if matches!(
        resolve_property_name_in_current_scope(ctx, class_name, property),
        crate::types::PropertyNameResolution::ScopePrivate { .. }
    ) {
        return true;
    }
    let Some(lexical) = lexical_scope(ctx) else {
        return false;
    };
    ctx.module.class_infos.get(class_name).is_some_and(|info| {
        info.property_declaring_classes
            .get(property)
            .map(String::as_str)
            .unwrap_or(class_name)
            .trim_start_matches('\\')
            .eq_ignore_ascii_case(&lexical)
    })
}

/// Picks the helper that answers a site (or a delegating scoped helper) from the pairs the body's
/// scope resolves differently, `overrides` being the [`OverrideLevel::All`] set.
fn helper_route(
    ctx: &FunctionContext<'_>,
    overrides: &crate::fast_hash::FastSet<(String, String)>,
) -> HelperRoute {
    let Some(scope) = lexical_scope(ctx).filter(|_| !overrides.is_empty()) else {
        return HelperRoute::Global;
    };
    let groups = dyn_scope_groups(ctx);
    if !groups.enabled {
        return HelperRoute::Legacy(scope);
    }
    if overrides.iter().any(|(class_name, property)| pair_is_own(ctx, class_name, property)) {
        return HelperRoute::Own(scope);
    }
    let representative = groups.family_rep.get(&scope).cloned().unwrap_or(scope);
    HelperRoute::Family(representative)
}

/// The helper an own-level helper hands the pairs it does not hold to, from the pairs the scope's
/// family holds (`family`, the [`OverrideLevel::Family`] set).
fn own_delegate_route(
    ctx: &FunctionContext<'_>,
    family: &crate::fast_hash::FastSet<(String, String)>,
) -> HelperRoute {
    let Some(scope) = lexical_scope(ctx).filter(|_| !family.is_empty()) else {
        return HelperRoute::Global;
    };
    let groups = dyn_scope_groups(ctx);
    HelperRoute::Family(groups.family_rep.get(&scope).cloned().unwrap_or(scope))
}

/// Lowers a runtime-name read from a boxed `Mixed` receiver through the shared helper.
///
/// Returns `false` without emitting anything when this site must keep the inline ladder.
pub(super) fn try_lower_outlined_mixed_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property_value: ValueId,
) -> Result<bool> {
    if outlining_disabled() || super::property_resolution::is_compound_self_read(inst) || inst.result_php_type.codegen_repr() != PhpType::Mixed {
        return Ok(false);
    }
    if let Some(scope_slot) = ctx.local_slot_by_name(crate::names::CLOSURE_SCOPE_LOCAL) {
        if inside_function_helper(ctx, GET_PREFIX)
            || ctx.value_php_type(object)?.codegen_repr() != PhpType::Mixed
            || ctx.value_php_type(property_value)?.codegen_repr() != PhpType::Str
        {
            return Ok(false);
        }
        let mode = property_fetch_mode(inst);
        let key = format!("{}:runtime-scope:{:?}", GET_PREFIX, mode);
        let label = ctx.keyed_global_label(&key, GET_PREFIX);
        ctx.shared.request_dynamic_prop_helper(
            &key,
            &label,
            DynamicPropHelperKind::MixedGetRuntimeScope(mode),
            None,
        );
        emit_runtime_scope_helper_call(ctx, object, property_value, None, false, scope_slot, &label)?;
        store_if_result(ctx, inst)?;
        return Ok(true);
    }
    ensure_runtime_dynamic_property_name(ctx, property_value, inst)?;
    ensure_dynamic_property_miss_supported(inst)?;
    let mode = property_fetch_mode(inst);
    // The scope only matters through the (class, name) pairs it resolves differently from the
    // global scope. A scope with none shares the global helper; one with a few gets a thin helper
    // that answers those and delegates the rest to the global one.
    let Some(overrides) = scope_overrides(ctx, mode, inst, OverrideLevel::All)? else {
        return Ok(false);
    };
    let route = helper_route(ctx, &overrides);
    let label = request_get_route(ctx, mode, &route);

    let eval_fallback = super::mixed_property_reads::eval_owner_fallback_available(ctx);
    emit_get_call(ctx, object, property_value, &label, false)?;
    if eval_fallback {
        let done_label = ctx.next_label("outlined_dyn_prop_get_done");
        let native_label = ctx.next_label("outlined_dyn_prop_get_native");
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &done_label);
        builtins::lower_eval_owner_mixed_dynamic_property_get(
            ctx,
            object,
            property_value,
            &native_label,
            &done_label,
        )?;
        ctx.emitter.label(&native_label);
        emit_get_call(ctx, object, property_value, &label, true)?;
        ctx.emitter.label(&done_label);
    }
    store_if_result(ctx, inst)?;
    Ok(true)
}

/// Requests the read helper of `route` and returns its entry label.
fn request_get_route(
    ctx: &mut FunctionContext<'_>,
    mode: PropertyFetchMode,
    route: &HelperRoute,
) -> String {
    let key = route.get_key(mode);
    let label = ctx.keyed_global_label(&key, &route.label_prefix(GET_PREFIX));
    ctx.shared.request_dynamic_prop_helper(
        &key,
        &label,
        DynamicPropHelperKind::MixedGet(mode),
        route.scope(),
    );
    label
}

/// Requests the write or removal helper of `route` and returns its entry label.
fn request_function_route(ctx: &mut FunctionContext<'_>, prefix: &str, route: &HelperRoute) -> String {
    let key = route.function_key(prefix);
    let label = ctx.keyed_global_label(&key, &route.label_prefix(prefix));
    let kind = if prefix == SET_PREFIX {
        DynamicPropHelperKind::MixedSet
    } else {
        DynamicPropHelperKind::MixedUnset
    };
    ctx.shared.request_dynamic_prop_helper(&key, &label, kind, route.scope());
    label
}

/// The `(class, name)` pairs whose arm under the body's lexical scope differs from the one under
/// the global scope, or `None` when this scope cannot be expressed that way.
///
/// The arm of a pair is a function of how php resolves the name (visible, scope-private,
/// dynamic, inaccessible) plus module facts, so pairs that resolve alike under both scopes keep
/// the global helper's arm. `arm_exists` says whether the ladder has an arm for a pair under the
/// scope: a pair whose scoped arm drops out of the ladder (a silent probe of a name the scope
/// cannot reach) would need an explicit "answer null" entry, so it opts out, as does a body that
/// resolves names as `ReflectionProperty` does.
fn scope_overrides_with(
    ctx: &FunctionContext<'_>,
    readonly_scope: bool,
    silent_arm_allowed: bool,
    level: OverrideLevel,
    arm_exists: impl Fn(&FunctionContext<'_>, &str, &str) -> bool,
) -> Option<crate::fast_hash::FastSet<(String, String)>> {
    let mut pairs = crate::fast_hash::FastSet::default();
    let Some(lexical) = ctx.function.lexical_class.as_deref() else {
        return Some(pairs);
    };
    if lexical.trim_start_matches('\\').eq_ignore_ascii_case("ReflectionProperty") {
        return None;
    }
    for (class_name, class_info) in &ctx.module.class_infos {
        if crate::types::checker::builtin_stdclass::is_stdclass(class_name) {
            continue;
        }
        for (property, _) in &class_info.properties {
            let scoped = resolve_property_name_in_current_scope(ctx, class_name, property);
            let global = crate::types::resolve_property_name(
                &ctx.module.class_infos,
                class_name,
                property,
                None,
            );
            // A readonly property this scope may initialize is answered differently from the
            // global scope (which refuses to initialize it), even though the name resolves alike.
            let readonly_in_scope = readonly_scope
                && super::readonly_guard::scope_initializes_readonly_pair(ctx, class_name, property);
            if scoped == global && !readonly_in_scope {
                continue;
            }
            // A read whose scoped resolution has no arm (a silent probe of a name this scope
            // cannot reach) is answered by an explicit deferred arm that yields null, so the pair
            // still overrides the global helper's arm.
            if !arm_exists(ctx, class_name, property)
                && !(silent_arm_allowed
                    && resolve_property_slot_for_class(ctx, class_name, property, &synthetic_get_instruction(PropertyFetchMode::Read)).is_ok())
            {
                return None;
            }
            match level {
                OverrideLevel::All => {}
                OverrideLevel::Own if !pair_is_own(ctx, class_name, property) => continue,
                OverrideLevel::Family if pair_is_own(ctx, class_name, property) => continue,
                _ => {}
            }
            pairs.insert((class_name.clone(), property.clone()));
        }
    }
    Some(pairs)
}

/// [`scope_overrides_with`] for a runtime-name read.
fn scope_overrides(
    ctx: &FunctionContext<'_>,
    mode: PropertyFetchMode,
    inst: &Instruction,
    level: OverrideLevel,
) -> Result<Option<crate::fast_hash::FastSet<(String, String)>>> {
    Ok(scope_overrides_with(ctx, false, true, level, |ctx, class_name, property| {
        matches!(resolve_property_read_arm(ctx, class_name, property, mode, inst), Ok(Some(_)))
    }))
}

/// [`scope_overrides_with`] for a runtime-name write of the boxed `value`.
pub(super) fn scope_overrides_write(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    inst: &Instruction,
) -> Result<Option<crate::fast_hash::FastSet<(String, String)>>> {
    scope_overrides_write_at(ctx, value, inst, body_level(ctx))
}

/// [`scope_overrides_write`] for one level of the scope's overrides.
fn scope_overrides_write_at(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    inst: &Instruction,
    level: OverrideLevel,
) -> Result<Option<crate::fast_hash::FastSet<(String, String)>>> {
    // The helper receives every value boxed, so the pairs are resolved for a boxed `Mixed` one.
    let value_ty = PhpType::Mixed;
    Ok(scope_overrides_with(ctx, true, false, level, |ctx, class_name, property| {
        matches!(
            mixed_property_write_candidate(
                ctx,
                class_name,
                property,
                value,
                &value_ty,
                PropertyAccessKind::RuntimeWrite,
                inst,
            ),
            Ok(Some(_))
        )
    }))
}

/// [`scope_overrides_with`] for a runtime-name removal.
pub(super) fn scope_overrides_unset(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
) -> Result<Option<crate::fast_hash::FastSet<(String, String)>>> {
    scope_overrides_unset_at(ctx, inst, body_level(ctx))
}

/// [`scope_overrides_unset`] for one level of the scope's overrides.
fn scope_overrides_unset_at(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
    level: OverrideLevel,
) -> Result<Option<crate::fast_hash::FastSet<(String, String)>>> {
    Ok(scope_overrides_with(ctx, true, false, level, |ctx, class_name, property| {
        resolve_property_runtime_action(
            ctx,
            class_name,
            property,
            PropertyAccessKind::RuntimeUnset,
            inst,
        )
        .is_ok()
    }))
}

/// Loads the helper's arguments and calls it.
fn emit_get_call(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property_value: ValueId,
    label: &str,
    eval_already_asked: bool,
) -> Result<()> {
    let target = ctx.emitter.target;
    ctx.load_value_to_reg(object, abi::int_arg_reg_name(target, 0))?;
    ctx.load_string_value_to_regs(
        property_value,
        abi::int_arg_reg_name(target, 1),
        abi::int_arg_reg_name(target, 2),
    )?;
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(target, 3),
        i64::from(eval_already_asked),
    );
    abi::emit_call_label(ctx.emitter, label);
    Ok(())
}

/// Writes the body of every runtime-name property helper the function just emitted asked for.
///
/// Returns whether any body was written, so the caller can drain again: a body may itself ask
/// for another shared helper.
pub(in crate::codegen) fn emit_pending_dynamic_property_helpers(
    module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
) -> Result<bool> {
    let mut emitted_any = false;
    for pending in shared.take_pending_dynamic_prop_helpers() {
        if shared.postpones_helper(&pending) {
            shared.postpone_helper(pending);
            continue;
        }
        emitted_any = true;
        emitter.comment(&format!(
            "{}{:012x}",
            HELPER_MARKER_OPEN,
            helper_marker_scope(&pending.key)
        ));
        let emitted = match pending.kind.clone() {
            DynamicPropHelperKind::MixedGet(mode) => emit_shared_helper_in_scope(
                module,
                emitter,
                data,
                shared,
                false,
                &pending.label,
                PhpType::Mixed,
                pending.scope.as_deref(),
                &format!("--- shared runtime-name property helper: {} ---", pending.label),
                |ctx| emit_get_helper_body(ctx, mode, pending.scope.as_deref(), level_of_key(&pending.key)),
            ),
            DynamicPropHelperKind::MixedSet
            | DynamicPropHelperKind::MixedUnset
            | DynamicPropHelperKind::MixedSetTail
            | DynamicPropHelperKind::ObjectSetTail
            | DynamicPropHelperKind::MixedGetRuntimeScope(_)
            | DynamicPropHelperKind::MixedSetRuntimeScope
            | DynamicPropHelperKind::MixedUnsetRuntimeScope => {
                emit_function_helper(module, emitter, data, shared, &pending)
            }
            DynamicPropHelperKind::NamedMixedSet { .. } => {
                emit_named_set_helper(module, emitter, data, shared, &pending)
            }
            DynamicPropHelperKind::NamedMixedGet { property, mode } => {
                emit_named_get_helper(module, emitter, data, shared, &pending, &property, mode)
            }
            DynamicPropHelperKind::NamedMixedInit { .. } => {
                emit_named_init_helper(module, emitter, data, shared, &pending)
            }
            DynamicPropHelperKind::MixedMethodCall => {
                crate::codegen::lower_inst::emit_mixed_method_call_helper(
                    module, emitter, data, shared, &pending,
                )
            }
            DynamicPropHelperKind::ScopeIsCallableMatch => {
                crate::codegen::lower_inst::callables::emit_scope_match_helper(
                    module, emitter, data, shared, &pending.label, pending.scope.as_deref(),
                )
            }
            DynamicPropHelperKind::ScopeIsCallableStamp => {
                crate::codegen::lower_inst::callables::emit_scope_stamp_helper(
                    module, emitter, data, shared, &pending.label,
                )
            }
            DynamicPropHelperKind::MixedCallableArrayLookup(miss) => {
                crate::codegen::lower_inst::callables::emit_callable_array_lookup_helper(
                    module,
                    emitter,
                    data,
                    shared,
                    &pending.label,
                    pending.scope.as_deref(),
                    &miss,
                )
            }
        };
        emitter.comment(HELPER_MARKER_CLOSE);
        emitted?;
    }
    Ok(emitted_any)
}

/// The instruction the shared arms are written against: a `Mixed`-result read in `mode`.
fn synthetic_get_instruction(mode: PropertyFetchMode) -> Instruction {
    Instruction::new(
        Op::DynamicPropGet,
        Vec::new(),
        Some(Immediate::PropertyFetchMode(mode)),
        None,
        IrType::Heap(IrHeapKind::Mixed),
        PhpType::Mixed,
        Ownership::Owned,
        Effects::default(),
        None,
    )
}

/// Emits the ladder itself: class-id search, name comparison, then the arm that matched.
///
/// With a `scope` the ladder holds only the pairs the scope resolves differently from the global
/// scope, and every other receiver or name is handed to the global helper unchanged.
fn emit_get_helper_body(
    ctx: &mut FunctionContext<'_>,
    mode: PropertyFetchMode,
    scope: Option<&str>,
    level: OverrideLevel,
) -> Result<()> {
    let target = ctx.emitter.target;
    let inst = synthetic_get_instruction(mode);
    let delegate = scope.is_some();
    let eval_fallback = !delegate && super::mixed_property_reads::eval_owner_fallback_available(ctx);
    let overrides = if delegate {
        scope_overrides(ctx, mode, &inst, level)?
    } else {
        None
    };
    let candidates =
        declared_mixed_property_get_candidates(ctx, mode, None, &inst, overrides.as_ref())?;
    let done_label = ctx.next_label("mixed_dyn_prop_get_done");
    let finish_label = ctx.next_label("mixed_dyn_prop_get_finish");
    let miss_label = ctx.next_label("mixed_dyn_prop_get_miss");
    let not_object_label = ctx.next_label("mixed_dyn_prop_get_not_object");
    let stdclass_label = ctx.next_label("mixed_dyn_prop_get_stdclass");
    let own_match_labels = candidates
        .iter()
        .map(|candidate| {
            ctx.next_label(&format!(
                "mixed_dyn_prop_get_{}",
                label_fragment(&candidate.candidate.slot.property)
            ))
        })
        .collect::<Vec<_>>();
    let class_names = super::dynamic_property_read_entry::class_names_by_id(ctx);
    let mut arm_owner = super::dynamic_property_read_entry::shared_read_arm_owners(ctx, &class_names, &candidates);
    // A class with both a name-addressable hash and a magic accessor answers from the hash first
    // and asks `__get` (or `__isset`) only on a miss, as php does: it gets one combined arm, and
    // is not also a plain hash arm, which would answer null on the miss without asking.
    let magic_hash_arms = if !delegate
        && (super::mixed_property_reads::magic_calls_get(mode)
            || super::mixed_property_reads::magic_isset_alone(mode))
    {
        runtime_magic_read_arms(ctx, mode)?
            .into_iter()
            .filter(|arm| arm.hash_offset.is_some())
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let magic_hash_ids = magic_hash_arms.iter().map(|arm| arm.magic.class_id).collect::<Vec<_>>();
    let magic_hash_labels = magic_hash_arms
        .iter()
        .map(|arm| ctx.next_label(&format!(
            "mixed_dyn_prop_get_hashmagic_{}", label_fragment(&arm.magic.class_name))))
        .collect::<Vec<_>>();
    let hash_arms = if delegate { Vec::new() } else { mixed_class_hash_arms(ctx, "", &magic_hash_ids)? };
    let hash_labels = hash_arms
        .iter()
        .map(|arm| {
            ctx.next_label(&format!(
                "mixed_dyn_prop_get_hash_{}",
                label_fragment(&arm.class_name)
            ))
        })
        .collect::<Vec<_>>();

    let hash_owner = super::dynamic_property_read_entry::shared_hash_arm_owners(&hash_arms);
    let hash_labels = hash_owner.iter().map(|owner| hash_labels[*owner].clone()).collect::<Vec<_>>();
    let box_arg = abi::int_arg_reg_name(target, 0);
    let name_ptr_arg = abi::int_arg_reg_name(target, 1);
    let name_len_arg = abi::int_arg_reg_name(target, 2);
    let flag_arg = abi::int_arg_reg_name(target, 3);
    let result_reg = abi::int_result_reg(ctx.emitter);

    // The outer frame parks the eval-retry flag (offset 0) and the receiver box (offset 8), which
    // the ladder's frame sits on top of.
    let outer = eval_fallback || delegate;
    if outer {
        abi::emit_reserve_temporary_stack(ctx.emitter, FLAG_FRAME_BYTES);
        abi::emit_store_to_sp(ctx.emitter, flag_arg, 0);
        abi::emit_store_to_sp(ctx.emitter, box_arg, 8);
    }
    abi::emit_reserve_temporary_stack(ctx.emitter, LADDER_FRAME_BYTES);
    abi::emit_store_to_sp(ctx.emitter, name_ptr_arg, 0);
    abi::emit_store_to_sp(ctx.emitter, name_len_arg, 8);
    abi::emit_reg_move(ctx.emitter, result_reg, box_arg);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_branch_if_mixed_unboxed_not_object(ctx, &not_object_label);
    let payload_reg = crate::codegen_support::mixed_unbox_payload_reg(target);
    abi::emit_store_to_sp(ctx.emitter, payload_reg, 16);

    let row_plan = super::dynamic_property_read_entry::plan_get_rows(ctx, &candidates, &class_names, mode, &hash_arms)?;
    let row_found_label = ctx.next_label("mixed_dyn_prop_get_row_found");
    let row_miss_label = ctx.next_label("mixed_dyn_prop_get_row_miss");
    let is_rowed = |index: usize| row_plan.as_ref().is_some_and(|plan| plan.rowed[index]);
    // A shared arm is emitted once, under its owner's label; when the row scan took the owner,
    // the remaining members keep their own arm rather than branch to a label nothing defines.
    for index in 0..arm_owner.len() {
        if !is_rowed(index) && is_rowed(arm_owner[index]) {
            arm_owner[index] = index;
        }
    }
    let match_labels = arm_owner.iter().map(|owner| own_match_labels[*owner].clone()).collect::<Vec<_>>();
    let dispatch_candidates = candidates
        .iter()
        .enumerate()
        .filter(|(index, _)| !is_rowed(*index))
        .map(|(_, candidate)| candidate.candidate.clone())
        .collect::<Vec<_>>();
    let dispatch_labels = match_labels
        .iter()
        .enumerate()
        .filter(|(index, _)| !is_rowed(*index))
        .map(|(_, label)| label.clone())
        .collect::<Vec<_>>();
    emit_mixed_dynamic_property_candidate_dispatch(ctx, &dispatch_candidates, &dispatch_labels);
    if let Some(plan) = &row_plan {
        super::dyn_prop_rows::emit_row_scan_by_class(
            ctx,
            &plan.table,
            plan.row_count,
            &row_found_label,
            &row_miss_label,
        )?;
        ctx.emitter.label(&row_miss_label);
    }
    for (index, (arm, label)) in hash_arms.iter().zip(hash_labels.iter()).enumerate() {
        if row_plan.as_ref().is_some_and(|plan| plan.hash_rowed[index]) {
            continue;
        }
        emit_branch_if_stacked_object_class_matches(ctx, arm.class_id, 16, label);
    }
    for (arm, label) in magic_hash_arms.iter().zip(magic_hash_labels.iter()) {
        emit_branch_if_stacked_object_class_matches(ctx, arm.magic.class_id, 16, label);
    }
    if !delegate {
        emit_branch_if_stacked_object_is_stdclass(ctx, 16, &stdclass_label);
    }
    abi::emit_jump(ctx.emitter, &miss_label);

    for (arm, label) in magic_hash_arms.iter().zip(magic_hash_labels.iter()) {
        ctx.emitter.label(label);
        // The arm releases the ladder frame itself on every path.
        emit_runtime_magic_property_arm(ctx, &arm.magic, arm.hash_offset, 16, 0, LADDER_FRAME_BYTES)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    for (index, (arm, label)) in hash_arms.iter().zip(hash_labels.iter()).enumerate() {
        if hash_owner[index] != index || row_plan.as_ref().is_some_and(|plan| plan.hash_rowed[index]) {
            continue;
        }
        ctx.emitter.label(label);
        // The runtime-key helper takes the key from the stacked block and releases it itself.
        lower_runtime_allow_dynamic_prop_get(ctx, &inst, arm.hash_offset, 16, 0, LADDER_FRAME_BYTES)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    if let Some(plan) = &row_plan {
        super::dynamic_property_read_entry::emit_get_row_bodies(
            ctx,
            plan,
            &inst,
            mode,
            &row_found_label,
            &done_label,
        )?;
    }
    for (index, (candidate, label)) in candidates.iter().zip(match_labels.iter()).enumerate() {
        if arm_owner[index] != index || !super::dynamic_property_read_entry::arm_group_dispatched(&arm_owner, index, &is_rowed) {
            continue;
        }
        ctx.emitter.label(label);
        if let Some(visibility) =
            super::dynamic_property_read_entry::read_arm_dynamic_refusal(ctx, &class_names, candidate)
        {
            // Composes the text from the receiver's own class name, releasing the block.
            super::closure_scope_gate::emit_scope_refusal(ctx, visibility);
            continue;
        }
        let mut shared_slot = candidate.candidate.slot.clone();
        if matches!(candidate.kind, MixedPropertyReadKind::Slot) {
            shared_slot.class_name = super::runtime_property_writes::message_class_for_slot(ctx, &shared_slot);
        }
        let slot = &shared_slot;
        let base_reg = abi::symbol_scratch_reg(ctx.emitter);
        abi::emit_load_temporary_stack_slot(ctx.emitter, base_reg, 16);
        match &candidate.kind {
            MixedPropertyReadKind::Refuse(message) => {
                abi::emit_release_temporary_stack(ctx.emitter, LADDER_FRAME_BYTES);
                emit_refused_read_or_eval_child_property(
                    ctx, slot, message, base_reg, mode, &done_label,
                )?;
                continue;
            }
            MixedPropertyReadKind::ScopeDynamic => {
                let class_name = slot.class_name.clone();
                let property = slot.property.clone();
                abi::emit_release_temporary_stack(ctx.emitter, LADDER_FRAME_BYTES);
                emit_scope_dynamic_property_read(ctx, &inst, &class_name, &property, base_reg, mode)?;
                abi::emit_jump(ctx.emitter, &done_label);
                continue;
            }
            MixedPropertyReadKind::MagicDeferred => {
                // A declared slot this scope cannot reach, on a class with the accessor php asks
                // instead: `__isset` for `isset()`, `__get` for a read, `??` and `empty()`.
                // `isset($o->$name)` over a private name answered false without asking.
                let accessor = if super::mixed_property_reads::magic_isset_alone(mode) { "__isset" } else { "__get" };
                let class_name = slot.class_name.clone();
                if super::property_resolution::class_declares_method(ctx, &class_name, accessor) {
                    super::mixed_property_reads::emit_runtime_name_magic_get_arm(
                        ctx,
                        &class_name,
                        mode,
                        LADDER_FRAME_BYTES,
                        &done_label,
                    )?;
                    continue;
                }
                abi::emit_release_temporary_stack(ctx.emitter, LADDER_FRAME_BYTES);
                emit_dynamic_property_miss_result(ctx, &inst);
                abi::emit_jump(ctx.emitter, &done_label);
                continue;
            }
            MixedPropertyReadKind::Slot => {}
        }
        let read_done = emit_property_read_state_guard(
            ctx,
            slot,
            base_reg,
            mode,
            PropertyReadMissingResult::Instruction(&inst),
        )?;
        emit_property_load(ctx, slot, base_reg)?;
        materialize_loaded_property_result(ctx, &inst, &slot.php_type)?;
        if let Some(read_done) = read_done {
            ctx.emitter.label(&read_done);
        }
        abi::emit_release_temporary_stack(ctx.emitter, LADDER_FRAME_BYTES);
        abi::emit_jump(ctx.emitter, &done_label);
    }

    if delegate {
        // Nothing here matched: the global helper answers for this receiver and name, with the
        // caller's own flag, so its eval handshake reaches the site unchanged.
        ctx.emitter.label(&not_object_label);
        ctx.emitter.label(&miss_label);
        abi::emit_load_temporary_stack_slot(ctx.emitter, name_ptr_arg, 0);
        abi::emit_load_temporary_stack_slot(ctx.emitter, name_len_arg, 8);
        abi::emit_load_temporary_stack_slot(ctx.emitter, flag_arg, LADDER_FRAME_BYTES);
        abi::emit_load_temporary_stack_slot(ctx.emitter, box_arg, LADDER_FRAME_BYTES + 8);
        abi::emit_release_temporary_stack(ctx.emitter, LADDER_FRAME_BYTES);
        // An own-level helper hands what it does not hold to its scope's family helper (when the
        // scope has family pairs); every other level hands it to the module-wide helper.
        let next = if level == OverrideLevel::Own {
            let family = scope_overrides(ctx, mode, &inst, OverrideLevel::Family)?.unwrap_or_default();
            own_delegate_route(ctx, &family)
        } else {
            HelperRoute::Global
        };
        let base_label = request_get_route(ctx, mode, &next);
        abi::emit_call_label(ctx.emitter, &base_label);
    } else {
        // An object of an eval-declared class is carried by a stdClass runtime object (or matches
        // no compiled class at all), so both arrival points hand the site a `0` the first time
        // round and let it ask the owning eval context before the native hash answers.
        ctx.emitter.label(&stdclass_label);
        if eval_fallback {
            emit_return_zero_unless_eval_asked(ctx, &finish_label);
        }
        emit_runtime_stdclass_get_for_stacked_name(ctx, &inst, 16, 0)?;
        abi::emit_release_temporary_stack(ctx.emitter, LADDER_FRAME_BYTES);
        abi::emit_jump(ctx.emitter, &done_label);

        ctx.emitter.label(&miss_label);
        // A class that declares no such property but has `__get` answers through it, as php
        // does, instead of the undefined-property miss; `isset()` asks its `__isset` instead.
        let magic_arms = if super::mixed_property_reads::magic_calls_get(mode)
            || super::mixed_property_reads::magic_isset_alone(mode)
        {
            super::mixed_property_reads::runtime_name_magic_get_classes(ctx, mode)
                .into_iter()
                .map(|(class_name, class_id)| {
                    let label = ctx.next_label(&format!(
                        "mixed_dyn_prop_get_magic_{}",
                        label_fragment(&class_name)
                    ));
                    (class_name, class_id, label)
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let plain_miss_label = ctx.next_label("mixed_dyn_prop_get_plain_miss");
        for (_, class_id, label) in &magic_arms {
            emit_branch_if_stacked_object_class_matches(ctx, *class_id, 16, label);
        }
        abi::emit_jump(ctx.emitter, &plain_miss_label);
        for (class_name, _, label) in &magic_arms {
            ctx.emitter.label(label);
            super::mixed_property_reads::emit_runtime_name_magic_get_arm(
                ctx,
                class_name,
                mode,
                LADDER_FRAME_BYTES,
                &done_label,
            )?;
        }
        ctx.emitter.label(&plain_miss_label);
        if eval_fallback {
            emit_return_zero_unless_eval_asked(ctx, &finish_label);
        }
        abi::emit_release_temporary_stack(ctx.emitter, LADDER_FRAME_BYTES);
        emit_dynamic_property_miss_result(ctx, &inst);
        abi::emit_jump(ctx.emitter, &done_label);

        // Only an object can have an eval owner, so a non-object receiver never asks the site.
        ctx.emitter.label(&not_object_label);
        // The unbox tag is still in the result register: php names the type it read through.
        if mode.is_read() {
            super::mixed_property_reads::emit_non_object_read_warning_for_unboxed_tag(
                ctx,
                super::mixed_property_reads::WarnedName::Stacked(0),
            );
        }
        abi::emit_release_temporary_stack(ctx.emitter, LADDER_FRAME_BYTES);
        emit_dynamic_property_miss_result(ctx, &inst);
    }

    ctx.emitter.label(&done_label);
    ctx.emitter.label(&finish_label);
    if outer {
        abi::emit_release_temporary_stack(ctx.emitter, FLAG_FRAME_BYTES);
    }
    Ok(())
}

/// At an eval arrival point: when the caller has not asked the eval owner yet, releases the
/// ladder's frame and leaves `0` in the result register, finishing the helper.
fn emit_return_zero_unless_eval_asked(ctx: &mut FunctionContext<'_>, finish_label: &str) {
    let asked_label = ctx.next_label("mixed_dyn_prop_get_eval_asked");
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, LADDER_FRAME_BYTES);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &asked_label);
    abi::emit_release_temporary_stack(ctx.emitter, LADDER_FRAME_BYTES);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 0);
    abi::emit_jump(ctx.emitter, finish_label);
    ctx.emitter.label(&asked_label);
}

/// The key of a write or removal helper for one scope.
fn function_helper_key(prefix: &str, scope: Option<&str>) -> String {
    format!("{}:{}", prefix, scope.unwrap_or(""))
}

/// Returns whether the body being lowered IS one of the shared write/removal helpers.
fn inside_function_helper(ctx: &FunctionContext<'_>, prefix: &str) -> bool {
    ctx.function.flags.is_synthetic && ctx.function.name.contains(&format!("_{}_", prefix))
}

/// Inside a SCOPED write/removal helper, the helper it delegates to.
///
/// A helper emitted for a scope that resolves some pairs differently only holds those pairs.
/// Whatever it does not match is the next helper's: the scope's family helper from an own-level
/// one that has family pairs, the module-wide helper otherwise, called with the same operands.
pub(super) fn outlined_helper_delegate(
    ctx: &mut FunctionContext<'_>,
    prefix: &str,
    value: Option<ValueId>,
    inst: &Instruction,
) -> Result<Option<HelperRoute>> {
    // A runtime-scope helper holds the whole ladder: its scope is only known at run time.
    if !inside_function_helper(ctx, prefix)
        || ctx.function.lexical_class.is_none()
        || ctx.local_slot_by_name(crate::names::CLOSURE_SCOPE_LOCAL).is_some()
    {
        return Ok(None);
    }
    if body_level(ctx) != OverrideLevel::Own {
        return Ok(Some(HelperRoute::Global));
    }
    let family = match value {
        Some(value) => scope_overrides_write_at(ctx, value, inst, OverrideLevel::Family)?,
        None => scope_overrides_unset_at(ctx, inst, OverrideLevel::Family)?,
    };
    Ok(Some(own_delegate_route(ctx, &family.unwrap_or_default())))
}

/// Calls the global helper from a scoped one with the operands the scoped helper received.
pub(super) fn emit_delegate_call_to_global_helper(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property_value: ValueId,
    value: Option<ValueId>,
    route: &HelperRoute,
) -> Result<()> {
    let target = ctx.emitter.target;
    ctx.load_value_to_reg(object, abi::int_arg_reg_name(target, 0))?;
    ctx.load_string_value_to_regs(
        property_value,
        abi::int_arg_reg_name(target, 1),
        abi::int_arg_reg_name(target, 2),
    )?;
    if let Some(value) = value {
        ctx.load_value_to_reg(value, abi::int_arg_reg_name(target, 3))?;
    }
    let prefix = if value.is_some() { SET_PREFIX } else { UNSET_PREFIX };
    let base_label = request_function_route(ctx, prefix, route);
    abi::emit_call_label(ctx.emitter, &base_label);
    Ok(())
}

/// Lowers a runtime-name write on a boxed `Mixed` receiver through the shared helper.
///
/// Returns `false` without emitting anything when this site must keep the inline ladder.
pub(super) fn try_lower_outlined_mixed_prop_set(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property_value: ValueId,
    value: ValueId,
    inst: &Instruction,
) -> Result<bool> {
    if outlining_disabled()
        || inside_function_helper(ctx, SET_PREFIX)
        || inside_magic_set_tail(ctx)
        || ctx.value_php_type(value)?.codegen_repr() == PhpType::Void
        || ctx.value_php_type(property_value)?.codegen_repr() != PhpType::Str
    {
        return Ok(false);
    }
    // The helper takes a boxed value. Any other representation is boxed into an owned temporary
    // parked on the stack for the call, so a site writing an int, a string or an array shares the
    // helper too instead of carrying a whole-program ladder of its own.
    let value_ty = ctx.value_php_type(value)?.codegen_repr();
    let boxed = value_ty != PhpType::Mixed;
    if let Some(scope_slot) = ctx.local_slot_by_name(crate::names::CLOSURE_SCOPE_LOCAL) {
        let label = request_runtime_scope_helper(ctx, SET_PREFIX, DynamicPropHelperKind::MixedSetRuntimeScope);
        if boxed {
            materialize_dynamic_property_mixed_value(ctx, value, &value_ty)?;
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        }
        emit_runtime_scope_helper_call(ctx, object, property_value, Some(value), boxed, scope_slot, &label)?;
    } else {
        let Some(overrides) = scope_overrides_write(ctx, value, inst)? else {
            return Ok(false);
        };
        let route = helper_route(ctx, &overrides);
        let label = request_function_route(ctx, SET_PREFIX, &route);
        if boxed {
            materialize_dynamic_property_mixed_value(ctx, value, &value_ty)?;
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        }
        emit_function_helper_call(ctx, object, property_value, Some(value), boxed, &label)?;
    }
    if boxed {
        abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        return Ok(true);
    }
    // The inline ladder ADOPTS an owning box into the slot, and the lowering that emitted this
    // write relies on it: it releases such a temporary only when the store would not take it
    // over. The helper receives the box as a borrowed parameter, so it retains instead; the
    // reference the inline store would have consumed is released here, once the call is done.
    if ctx.value_can_own_mixed_box_source(value)? {
        ctx.load_value_to_result(value)?;
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    }
    Ok(true)
}

/// Readable part of the shared magic-setter tail's entry symbol.
pub(super) const MAGIC_SET_TAIL_PREFIX: &str = "magic_set_tail";

/// Readable part of the raw-object entry of the magic-setter tail. Its name contains the shared
/// tail's own prefix, so the body counts as the tail for every other test.
pub(super) const OBJECT_SET_TAIL_PREFIX: &str = "magic_set_tail_obj";

/// Returns whether the body being lowered IS the module-wide magic-setter tail.
pub(super) fn inside_magic_set_tail(ctx: &FunctionContext<'_>) -> bool {
    inside_function_helper(ctx, MAGIC_SET_TAIL_PREFIX)
}

/// Returns whether the body being lowered is the raw-object entry of the tail, whose receiver
/// parameter holds the object pointer itself.
pub(super) fn inside_object_set_tail(ctx: &FunctionContext<'_>) -> bool {
    inside_function_helper(ctx, OBJECT_SET_TAIL_PREFIX)
}

/// Returns whether a site may hand the classes it did not answer itself to the shared tail.
///
/// The tail receives the value as a boxed `Mixed` parameter, so a site holding any other value
/// representation keeps its inline arms.
pub(super) fn magic_set_tail_applies(ctx: &FunctionContext<'_>, value: ValueId) -> Result<bool> {
    // The module-wide write helpers keep their own arms: they are one body per module already, and
    // a call into the tail would add a frame to every write that reaches them.
    Ok(!outlining_disabled()
        && !inside_magic_set_tail(ctx)
        && !inside_function_helper(ctx, SET_PREFIX)
        && ctx.value_php_type(value)?.codegen_repr() != PhpType::Void
        && ctx.shared.magic_set_tail_worthwhile(|| magic_set_tail_is_worthwhile(ctx.module)))
}

/// Classes with a `__set` method or a name-addressable hash from which a site stops carrying its own
/// arms: a call into the tail costs a frame, which a handful of arms inline does not.
const MAGIC_SET_TAIL_MIN_CLASSES: usize = 8;

/// Whether the module has enough classes with `__set` or a per-instance hash to share their arms.
fn magic_set_tail_is_worthwhile(module: &Module) -> bool {
    let magic = module
        .class_infos
        .iter()
        .filter(|(_, info)| info.methods.contains_key(&crate::names::php_symbol_key("__set")))
        .count();
    magic + module.name_addressable_hash_classes().len() >= MAGIC_SET_TAIL_MIN_CLASSES
}

/// Calls the module-wide tail of a runtime-name write: the classes with a `__set` method and the
/// classes holding undeclared names in a per-instance hash.
///
/// Every site used to carry one arm per such class, each with its own guarded `__set` call, so a
/// site's size grew with the number of classes of the program (14 GB of assembly for the DeepClone
/// hydrators of the Symfony Demo). The tail is one body per module: the site only calls it, with the
/// receiver, the runtime name and the boxed value. The value is a borrowed parameter of the tail,
/// which retains where the inline arm adopted an owning temporary; the site releases that temporary
/// after the call, exactly as for `try_lower_outlined_mixed_prop_set`.
pub(super) fn emit_magic_set_tail_call(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property_value: ValueId,
    value: ValueId,
) -> Result<()> {
    let key = function_helper_key(MAGIC_SET_TAIL_PREFIX, None);
    let label = ctx.keyed_global_label(&key, MAGIC_SET_TAIL_PREFIX);
    ctx.shared.request_dynamic_prop_helper(&key, &label, DynamicPropHelperKind::MixedSetTail, None);
    let value_ty = ctx.value_php_type(value)?.codegen_repr();
    if value_ty != PhpType::Mixed {
        // The tail takes a boxed value: box this one into an owned temporary, parked on the stack
        // for the call, and release it afterwards.
        let target = ctx.emitter.target;
        materialize_dynamic_property_mixed_value(ctx, value, &value_ty)?;
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        ctx.load_value_to_reg(object, abi::int_arg_reg_name(target, 0))?;
        ctx.load_string_value_to_regs(
            property_value,
            abi::int_arg_reg_name(target, 1),
            abi::int_arg_reg_name(target, 2),
        )?;
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 3), 0);
        abi::emit_call_label(ctx.emitter, &label);
        abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        return Ok(());
    }
    emit_function_helper_call(ctx, object, property_value, Some(value), false, &label)?;
    if ctx.value_can_own_mixed_box_source(value)? {
        ctx.load_value_to_result(value)?;
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    }
    Ok(())
}

/// [`emit_magic_set_tail_call`] for a receiver whose static type is a class, not a boxed `Mixed`.
///
/// The site passes the object pointer itself to the tail's raw-object entry
/// (`OBJECT_SET_TAIL_PREFIX`): no box is built and the tail neither unboxes nor tests a tag. A write
/// that reaches the tail is the miss of every declared name, so only a dynamic-property or `__set`
/// write pays for the call.
pub(super) fn emit_magic_set_tail_call_for_object_receiver(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property_value: ValueId,
    value: ValueId,
) -> Result<()> {
    let key = function_helper_key(OBJECT_SET_TAIL_PREFIX, None);
    let label = ctx.keyed_global_label(&key, OBJECT_SET_TAIL_PREFIX);
    ctx.shared.request_dynamic_prop_helper(&key, &label, DynamicPropHelperKind::ObjectSetTail, None);
    let target = ctx.emitter.target;
    let value_ty = ctx.value_php_type(value)?.codegen_repr();
    let boxed_value = value_ty != PhpType::Mixed;
    if boxed_value {
        materialize_dynamic_property_mixed_value(ctx, value, &value_ty)?;
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    }
    ctx.load_value_to_reg(object, abi::int_arg_reg_name(target, 0))?;
    ctx.load_string_value_to_regs(
        property_value,
        abi::int_arg_reg_name(target, 1),
        abi::int_arg_reg_name(target, 2),
    )?;
    if boxed_value {
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 3), 0);
    } else {
        ctx.load_value_to_reg(value, abi::int_arg_reg_name(target, 3))?;
    }
    abi::emit_call_label(ctx.emitter, &label);
    if boxed_value {
        abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    }
    if !boxed_value && ctx.value_can_own_mixed_box_source(value)? {
        ctx.load_value_to_result(value)?;
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    }
    Ok(())
}

/// Lowers a runtime-name removal on a boxed `Mixed` receiver through the shared helper.
pub(super) fn try_lower_outlined_mixed_prop_unset(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property_value: ValueId,
    inst: &Instruction,
) -> Result<bool> {
    if outlining_disabled()
        || inside_function_helper(ctx, UNSET_PREFIX)
        || ctx.value_php_type(object)?.codegen_repr() != PhpType::Mixed
        || ctx.value_php_type(property_value)?.codegen_repr() != PhpType::Str
    {
        return Ok(false);
    }
    if let Some(scope_slot) = ctx.local_slot_by_name(crate::names::CLOSURE_SCOPE_LOCAL) {
        let label =
            request_runtime_scope_helper(ctx, UNSET_PREFIX, DynamicPropHelperKind::MixedUnsetRuntimeScope);
        emit_runtime_scope_helper_call(ctx, object, property_value, None, false, scope_slot, &label)?;
        return Ok(true);
    }
    let Some(overrides) = scope_overrides_unset(ctx, inst)? else {
        return Ok(false);
    };
    let route = helper_route(ctx, &overrides);
    let label = request_function_route(ctx, UNSET_PREFIX, &route);
    emit_function_helper_call(ctx, object, property_value, None, false, &label)?;
    Ok(true)
}

/// Readable part of the named-read helper's entry symbol.
pub(super) const NAMED_GET_PREFIX: &str = "named_prop_get";

/// Smallest ladder, in class arms, worth a call: below it the inline ladder is smaller than
/// the call sequence plus a helper of its own.
const NAMED_GET_MIN_ARMS: usize = 3;

/// Lowers `$mixed->name` (a declared name, a `Mixed` result) through a helper shared by every
/// site that reads that name from the same scope.
///
/// The inline ladder is one arm per class that declares the name, re-emitted at every site, so
/// its cost is sites x classes. Measured on the compiled Laravel `--web` app: 18 212 `prop_get`
/// sites averaging 2 430 instructions, 44 M instructions in all, 16% of the binary; the average
/// had grown 3.7x as more of the vendor tree compiled, because every site's ladder grows with the
/// class count. The helper is an ordinary synthetic EIR function `(object: Mixed) -> Mixed`
/// holding the one instruction, so the existing lowering -- ladder, eval-owner fallback, refusal
/// and undefined-property diagnostics -- runs unchanged inside it.
///
/// `arm_count` is `None` when the arms are not counted yet: only a site whose helper already
/// exists goes through then, and it skips the whole-program search of the arms it would not emit.
///
/// Key: the name, the opcode (plain or nullsafe read) and, only when the name resolves
/// differently by scope, the lexical class. A name is scope-sensitive when some class declares it
/// non-public or keeps more than one slot under it (an ancestor's hidden private); otherwise
/// every scope reads it alike and one global helper serves the whole program.
pub(super) fn try_lower_outlined_named_mixed_prop_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
    arm_count: Option<usize>,
) -> Result<bool> {
    if outlining_disabled()
        || super::property_resolution::is_compound_self_read(inst)
        || arm_count.is_some_and(|count| count < NAMED_GET_MIN_ARMS)
        || inside_function_helper(ctx, NAMED_GET_PREFIX)
        || ctx.local_slot_by_name(crate::names::CLOSURE_SCOPE_LOCAL).is_some()
        || inst.result_php_type.codegen_repr() != PhpType::Mixed
        || inst.result_ownership != Ownership::Owned
        || ctx.value_php_type(object)?.codegen_repr() != PhpType::Mixed
    {
        return Ok(false);
    }
    // `$o->name` carries the name as its data immediate. `$o->{'name'}` -- what `??`, `isset()`
    // and `empty()` over a literal name lower to -- carries its fetch mode instead and takes the
    // name as a literal operand, which the helper re-creates from the same data id. Symfony's
    // container reads `$container->privates['id'] ?? ...` that way at over a thousand sites,
    // each of which inlined a ladder over every class of the program.
    let name_data = match (inst.op, &inst.immediate) {
        (Op::PropGet, Some(Immediate::Data(_))) => None,
        (Op::DynamicPropGet, Some(Immediate::PropertyFetchMode(_))) => {
            match literal_name_data(ctx, expect_operand(inst, 1)?)? {
                Some(data) => Some(data),
                None => return Ok(false),
            }
        }
        _ => return Ok(false),
    };
    let scope = named_helper_scope(ctx, property, false);
    let mode = super::property_resolution::property_fetch_mode(inst);
    let key = format!(
        "{}:{}:{}:{:?}:{}",
        NAMED_GET_PREFIX,
        inst.op.name(),
        property,
        mode,
        scope.as_deref().unwrap_or("")
    );
    if arm_count.is_none() && !ctx.shared.dynamic_prop_helper_requested(&key) {
        return Ok(false);
    }
    let label = ctx.keyed_global_label(&key, NAMED_GET_PREFIX);
    ctx.shared.request_dynamic_prop_helper(
        &key,
        &label,
        DynamicPropHelperKind::NamedMixedGet {
            property: property.to_string(),
            mode,
        },
        scope.as_deref(),
    );
    pending_named_get_ops(ctx, &key, inst, name_data);
    ctx.load_value_to_reg(object, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    abi::emit_call_label(ctx.emitter, &label);
    store_if_result(ctx, inst)?;
    Ok(true)
}

/// The data id of a property-name operand defined by a string literal, `None` for any other.
fn literal_name_data(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<crate::ir::DataId>> {
    let Some(metadata) = ctx.function.value(value) else {
        return Ok(None);
    };
    let crate::ir::ValueDef::Instruction { inst, .. } = metadata.def else {
        return Ok(None);
    };
    Ok(ctx.function.instruction(inst).and_then(|instruction| {
        match (instruction.op, &instruction.immediate) {
            (Op::ConstStr, Some(Immediate::Data(data))) => Some(*data),
            _ => None,
        }
    }))
}

/// Readable part of the named-write helper's entry symbol.
pub(super) const NAMED_SET_PREFIX: &str = "named_prop_set";

/// Lowers `$mixed->name = $boxed` (a declared name, a boxed `Mixed` value) through a helper shared
/// by every site that writes that name from the same scope.
///
/// The inline ladder is one arm per class that declares the name (a typed-slot guard and a store
/// each), re-emitted at every site, so its cost is sites x classes: a Symfony console carried 7.9 M
/// instructions of them. The helper is an ordinary synthetic EIR function
/// `(object: Mixed, value: Mixed)` holding the one `PropSet`, so the ladder, the dynamic-hash table
/// block, the eval-owner probe and every refusal run unchanged inside it.
///
/// Key: the name and, only when the name resolves differently by scope (see
/// [`named_property_is_scope_sensitive`]), the lexical class. The value is a BORROWED parameter of
/// the helper, which retains where the inline store adopted an owning temporary; the site releases
/// that temporary after the call, exactly as for the runtime-name write.
pub(super) fn try_lower_outlined_named_mixed_prop_set(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    value: ValueId,
    property: &str,
    arm_count: Option<usize>,
) -> Result<bool> {
    if outlining_disabled()
        || super::property_resolution::is_compound_self_read(inst)
        || arm_count.is_some_and(|count| count < NAMED_GET_MIN_ARMS)
        || !matches!(inst.op, Op::PropSet | Op::DynamicPropSet)
        || inside_function_helper(ctx, NAMED_SET_PREFIX)
        || ctx.local_slot_by_name(crate::names::CLOSURE_SCOPE_LOCAL).is_some()
        || ctx.value_php_type(object)?.codegen_repr() != PhpType::Mixed
        || ctx.value_php_type(value)?.codegen_repr() != PhpType::Mixed
        || (inst.op == Op::PropSet && !matches!(inst.immediate, Some(Immediate::Data(_))))
    {
        return Ok(false);
    }
    // `$o->{'name'} = $v` (a literal name operand) is the same write as `$o->name = $v`; the helper
    // re-creates the literal from its data id.
    let name_data = if inst.op == Op::DynamicPropSet {
        match literal_name_data(ctx, expect_operand(inst, 1)?)? {
            Some(data) => Some(data),
            None => return Ok(false),
        }
    } else {
        None
    };
    let scope = named_helper_scope(ctx, property, true);
    let key = format!("{}:{}:{}:{}", NAMED_SET_PREFIX, inst.op.name(), property, scope.as_deref().unwrap_or(""));
    if arm_count.is_none() && !ctx.shared.dynamic_prop_helper_requested(&key) {
        return Ok(false);
    }
    let label = ctx.keyed_global_label(&key, NAMED_SET_PREFIX);
    ctx.shared.request_dynamic_prop_helper(
        &key,
        &label,
        DynamicPropHelperKind::NamedMixedSet { property: property.to_string() },
        scope.as_deref(),
    );
    pending_named_get_ops(ctx, &key, inst, name_data);
    let target = ctx.emitter.target;
    ctx.load_value_to_reg(object, abi::int_arg_reg_name(target, 0))?;
    ctx.load_value_to_reg(value, abi::int_arg_reg_name(target, 1))?;
    abi::emit_call_label(ctx.emitter, &label);
    if ctx.value_can_own_mixed_box_source(value)? {
        ctx.load_value_to_result(value)?;
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    }
    Ok(true)
}

/// Readable part of the named initialization probe helper's entry symbol.
pub(super) const NAMED_INIT_PREFIX: &str = "named_prop_init";

/// Lowers the initialization probe of one declared name on a boxed `Mixed` receiver through a
/// helper shared by every site that asks it from the same scope.
///
/// `isset()`, `??` and the element updates (`$o->p[$k] ??= $v`) ask whether a typed slot is
/// initialized before they read it; the answer is a ladder with one arm per class that declares
/// the name, so the inline form costs sites x classes, as the named reads and writes did. The
/// helper is a synthetic EIR function `(object: Mixed): bool` holding the one `PropInitialized`,
/// keyed like the named reads (the name and the scope group), so the ladder runs unchanged in it.
pub(super) fn try_lower_outlined_named_mixed_prop_init(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<bool> {
    if outlining_disabled()
        || super::property_resolution::is_compound_self_read(inst)
        || inside_function_helper(ctx, NAMED_INIT_PREFIX)
        || ctx.local_slot_by_name(crate::names::CLOSURE_SCOPE_LOCAL).is_some()
        || inst.op != Op::PropInitialized
        || !matches!(inst.immediate, Some(Immediate::Data(_)))
        || ctx.value_php_type(object)?.codegen_repr() != PhpType::Mixed
    {
        return Ok(false);
    }
    let scope = named_helper_scope(ctx, property, false);
    let key = format!("{}:{}:{}", NAMED_INIT_PREFIX, property, scope.as_deref().unwrap_or(""));
    let label = ctx.keyed_global_label(&key, NAMED_INIT_PREFIX);
    ctx.shared.request_dynamic_prop_helper(
        &key,
        &label,
        DynamicPropHelperKind::NamedMixedInit { property: property.to_string() },
        scope.as_deref(),
    );
    pending_named_get_ops(ctx, &key, inst, None);
    ctx.load_value_to_reg(object, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    abi::emit_call_label(ctx.emitter, &label);
    store_if_result(ctx, inst)?;
    Ok(true)
}

/// Emits a named initialization probe helper as a synthetic EIR function holding the one
/// `PropInitialized`.
fn emit_named_init_helper(
    module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
    pending: &crate::codegen::shared_state::PendingDynamicPropHelper,
) -> Result<()> {
    use crate::ir::{Builder, Function, FunctionParam, LocalKind, LocalSlotId, Terminator};

    let Some((op, immediate, _)) = shared.named_get_templates.get(&pending.key).cloned() else {
        return Err(CodegenIrError::invalid_module(format!(
            "named property probe helper {} has no template",
            pending.key
        )));
    };
    let mixed = IrType::Heap(IrHeapKind::Mixed);
    let mut function = Function::new(pending.label.clone(), IrType::I64, PhpType::Bool);
    function.flags.is_synthetic = true;
    function.lexical_class = pending.scope.clone();
    function.params.push(FunctionParam {
        name: "object".to_string(),
        ir_type: mixed.clone(),
        php_type: PhpType::Mixed,
        by_ref: false,
        variadic: false,
    });
    function.add_local(Some("object".to_string()), mixed.clone(), PhpType::Mixed, LocalKind::PhpLocal);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let object = builder.emit_load_local(LocalSlotId::from_raw(0), mixed.clone(), PhpType::Mixed);
        let value = builder.emit_with_effects(
            op,
            vec![object],
            immediate,
            IrType::I64,
            PhpType::Bool,
            Ownership::NonHeap,
            // The site already published the file and line of the PHP statement.
            op.default_effects() - crate::ir::Effects::MAY_WARN,
            None,
        );
        builder.terminate(Terminator::Return { value });
    }
    crate::codegen::block_emit::emit_synthetic_function_with_label(
        module,
        &function,
        &pending.label,
        emitter,
        data,
        shared,
        false,
    )
}

/// Emits a named-write helper as a synthetic EIR function holding the one `PropSet`.
fn emit_named_set_helper(
    module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
    pending: &crate::codegen::shared_state::PendingDynamicPropHelper,
) -> Result<()> {
    use crate::ir::{Builder, Function, FunctionParam, LocalKind, LocalSlotId, Terminator};

    let Some((op, immediate, name_data)) = shared.named_get_templates.get(&pending.key).cloned() else {
        return Err(CodegenIrError::invalid_module(format!(
            "named property write helper {} has no template",
            pending.key
        )));
    };
    let mixed = IrType::Heap(IrHeapKind::Mixed);
    let mut function = Function::new(pending.label.clone(), IrType::Void, PhpType::Void);
    function.flags.is_synthetic = true;
    function.lexical_class = pending.scope.clone();
    for name in ["object", "value"] {
        function.params.push(FunctionParam {
            name: name.to_string(),
            ir_type: mixed.clone(),
            php_type: PhpType::Mixed,
            by_ref: false,
            variadic: false,
        });
        function.add_local(Some(name.to_string()), mixed.clone(), PhpType::Mixed, LocalKind::PhpLocal);
    }
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let mut operands = (0..2)
            .map(|index| {
                builder.emit_load_local(LocalSlotId::from_raw(index), mixed.clone(), PhpType::Mixed)
            })
            .collect::<Vec<_>>();
        if let Some(data) = name_data {
            let name = builder.emit_const_str(data);
            operands.insert(1, name);
        }
        builder.emit_with_effects(
            op,
            operands,
            immediate,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
            // The site already published the file and line of the PHP statement.
            op.default_effects() - crate::ir::Effects::MAY_WARN,
            None,
        );
        builder.terminate(Terminator::Return { value: None });
    }
    crate::codegen::block_emit::emit_synthetic_function_with_label(
        module,
        &function,
        &pending.label,
        emitter,
        data,
        shared,
        false,
    )
}

/// Remembers the opcode, immediate and literal-name operand a named helper is built from.
fn pending_named_get_ops(
    ctx: &mut FunctionContext<'_>,
    key: &str,
    inst: &Instruction,
    name_data: Option<crate::ir::DataId>,
) {
    ctx.shared
        .named_get_templates
        .entry(key.to_string())
        .or_insert_with(|| (inst.op, inst.immediate.clone(), name_data));
}

/// The lexical class a named helper for `property` is built in and keyed on, `None` for the
/// module-wide helper.
///
/// A name no class declares non-public, nor keeps under more than one slot, reads alike from
/// every scope. Otherwise php's answer depends on the scope only through its relation to the
/// classes DECLARING the name non-public (`crate::types::resolve_property_name`): whether the
/// scope is one of them (its own private slot), and whether it descends from or is an ancestor of
/// each (the protected test). Scopes with the same relations therefore build the same helper and
/// share it, in the scope with the smallest name. Symfony's dumped container has one factory class
/// per service, all extending the container, and keyed by the raw lexical class every one of them
/// built its own copy of the `$container->privates` ladder over every class of the program.
///
/// Raw lexical keying stays where something besides name resolution reads the scope: a builtin
/// scope (engine storage and `ReflectionProperty`), a write to a name some class declares
/// readonly or with an asymmetric `set` visibility (the scope is in the refusal), and a program
/// that can run eval (the eval bridge receives the scope by name).
fn named_helper_scope(ctx: &FunctionContext<'_>, property: &str, write: bool) -> Option<String> {
    let module = ctx.module;
    let scopes = ctx
        .shared
        .named_helper_scopes(property, write, || named_helper_scope_groups(module, property, write));
    let lexical = || {
        ctx.function
            .lexical_class
            .as_deref()
            .map(|class| class.trim_start_matches('\\').to_string())
    };
    scopes.scope_of(lexical().as_deref(), &module.class_infos)
}

impl NamedHelperScopes {
    /// The scope the helper of a body whose lexical class is `lexical` is built in and keyed on,
    /// `None` for the module-wide helper.
    pub(crate) fn scope_of(
        &self,
        lexical: Option<&str>,
        classes: &crate::fast_hash::FastMap<String, crate::types::ClassInfo>,
    ) -> Option<String> {
        match self {
            NamedHelperScopes::Insensitive => None,
            NamedHelperScopes::ByLexicalClass => lexical.map(str::to_string),
            NamedHelperScopes::Grouped(groups) => {
                let lexical = lexical?;
                match groups.get(lexical) {
                    Some(representative) => Some(representative.clone()),
                    // Related to no declaring class: resolves every name as global code does.
                    None if !classes.get(lexical).is_some_and(|info| info.is_internal) => None,
                    None => Some(lexical.to_string()),
                }
            }
        }
    }
}

/// How the scopes of a program share the named helpers of one property; see `named_helper_scope`.
pub(crate) enum NamedHelperScopes {
    /// Every scope reads the name alike: one module-wide helper.
    Insensitive,
    /// Every scope keeps its own helper.
    ByLexicalClass,
    /// Each class related to a declaring class -> the scope its helper is built in. A class
    /// absent from the map shares the module-wide helper.
    Grouped(crate::fast_hash::FastMap<String, String>),
}

#[cfg(test)]
thread_local! {
    /// Builds of a property's scope groups.
    pub(crate) static NAMED_SCOPE_GROUP_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Groups the program's class scopes by their relations to the classes declaring `property`
/// non-public; see `named_helper_scope`.
fn named_helper_scope_groups(module: &Module, property: &str, write: bool) -> NamedHelperScopes {
    let features = &module.required_runtime_features;
    named_helper_scope_groups_in(
        &module.class_infos,
        features.eval_bridge || features.eval_scope,
        property,
        write,
    )
}

/// [`named_helper_scope_groups`] over a class table, for a caller that has no finished module yet.
/// `eval_scopes` says whether the program can run eval (the eval bridge receives scopes by name).
pub(crate) fn named_helper_scope_groups_in(
    classes: &crate::fast_hash::FastMap<String, crate::types::ClassInfo>,
    eval_scopes: bool,
    property: &str,
    write: bool,
) -> NamedHelperScopes {
    #[cfg(test)]
    NAMED_SCOPE_GROUP_BUILDS.with(|count| count.set(count.get() + 1));
    let mut sensitive = false;
    let mut declaring: Vec<&str> = Vec::new();
    for (name, info) in classes {
        let slots = info.properties.iter().filter(|(slot, _)| slot == property).count();
        if slots == 0 {
            continue;
        }
        if write
            && (info.is_readonly_class
                || info.readonly_properties.contains(property)
                || info.property_set_visibilities.contains_key(property))
        {
            return NamedHelperScopes::ByLexicalClass;
        }
        let non_public = !matches!(info.property_visibilities.get(property), Some(Visibility::Public));
        sensitive |= slots > 1 || non_public;
        if non_public {
            declaring.push(
                info.property_declaring_classes
                    .get(property)
                    .map(String::as_str)
                    .unwrap_or(name.as_str()),
            );
        }
    }
    if !sensitive {
        return NamedHelperScopes::Insensitive;
    }
    if eval_scopes {
        return NamedHelperScopes::ByLexicalClass;
    }
    declaring.sort_unstable();
    declaring.dedup();
    let index: crate::fast_hash::FastMap<&str, u32> =
        declaring.iter().enumerate().map(|(position, name)| (*name, position as u32)).collect();
    // The strict ancestors `crate::types::class_inherits_from` walks: the parent chain, with the
    // same cycle bound.
    let ancestors = |class: &str| {
        let mut chain = Vec::new();
        let mut current = classes.get(class).and_then(|info| info.parent.as_deref());
        while let Some(name) = current {
            if chain.len() > classes.len() {
                break;
            }
            chain.push(name);
            current = classes.get(name).and_then(|info| info.parent.as_deref());
        }
        chain
    };
    const IS: u8 = 1;
    const DESCENDS: u8 = 2;
    const ANCESTOR: u8 = 4;
    // Per class -- named in the program or only in a parent chain, as a scope may be -- its
    // (declaring class position, relation bits) pairs.
    fn mark<'a>(
        relations: &mut crate::fast_hash::FastMap<&'a str, Vec<(u32, u8)>>,
        class: &'a str,
        position: u32,
        bit: u8,
    ) {
        let entry = relations.entry(class).or_default();
        match entry.iter_mut().find(|(at, _)| *at == position) {
            Some((_, bits)) => *bits |= bit,
            None => entry.push((position, bit)),
        }
    }
    let mut relations: crate::fast_hash::FastMap<&str, Vec<(u32, u8)>> = Default::default();
    for name in classes.keys() {
        if let Some(&position) = index.get(name.as_str()) {
            mark(&mut relations, name, position, IS);
        }
        for ancestor in ancestors(name) {
            if let Some(&position) = index.get(ancestor) {
                mark(&mut relations, name, position, DESCENDS);
            }
        }
    }
    for (&declaring, &position) in &index {
        for ancestor in ancestors(declaring) {
            mark(&mut relations, ancestor, position, ANCESTOR);
        }
    }
    let mut by_relations: std::collections::BTreeMap<Vec<(u32, u8)>, Vec<&str>> = Default::default();
    for (name, mut bits) in relations {
        if classes.get(name).is_some_and(|info| info.is_internal) {
            continue;
        }
        bits.sort_unstable();
        by_relations.entry(bits).or_default().push(name);
    }
    let mut groups = crate::fast_hash::FastMap::default();
    for members in by_relations.into_values() {
        // A class the program declares, so the helper's scope is a real class of the module.
        let representative = members
            .iter()
            .filter(|member| classes.contains_key(**member))
            .min()
            .or_else(|| members.iter().min())
            .copied()
            .unwrap_or_default()
            .to_string();
        for member in members {
            groups.insert(member.to_string(), representative.clone());
        }
    }
    NamedHelperScopes::Grouped(groups)
}

/// Emits a named-read helper as a synthetic EIR function holding the one read instruction.
fn emit_named_get_helper(
    module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
    pending: &crate::codegen::shared_state::PendingDynamicPropHelper,
    _property: &str,
    _mode: crate::ir::PropertyFetchMode,
) -> Result<()> {
    use crate::ir::{Builder, Function, FunctionParam, LocalKind, LocalSlotId, Terminator};

    let Some((op, immediate, name_data)) = shared.named_get_templates.get(&pending.key).cloned()
    else {
        return Err(CodegenIrError::invalid_module(format!(
            "named property read helper {} has no template",
            pending.key
        )));
    };
    let mixed = IrType::Heap(IrHeapKind::Mixed);
    let mut function = Function::new(pending.label.clone(), mixed.clone(), PhpType::Mixed);
    function.flags.is_synthetic = true;
    function.lexical_class = pending.scope.clone();
    function.params.push(FunctionParam {
        name: "object".to_string(),
        ir_type: mixed.clone(),
        php_type: PhpType::Mixed,
        by_ref: false,
        variadic: false,
    });
    function.add_local(Some("object".to_string()), mixed.clone(), PhpType::Mixed, LocalKind::PhpLocal);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let object = builder.emit_load_local(LocalSlotId::from_raw(0), mixed.clone(), PhpType::Mixed);
        let mut operands = vec![object];
        if let Some(data) = name_data {
            operands.push(builder.emit_const_str(data));
        }
        let value = builder.emit_with_effects(
            op,
            operands,
            immediate,
            mixed.clone(),
            PhpType::Mixed,
            Ownership::Owned,
            // The site already published the file and line of the PHP statement. This
            // instruction has no span, so letting it warn-publish would overwrite them with zero.
            op.default_effects() - crate::ir::Effects::MAY_WARN,
            None,
        );
        builder.terminate(Terminator::Return { value });
    }
    crate::codegen::block_emit::emit_synthetic_function_with_label(
        module,
        &function,
        &pending.label,
        emitter,
        data,
        shared,
        false,
    )
}

/// Requests THE runtime-scope write/removal helper (one per prefix for the whole program).
///
/// The helper holds the whole `(class, name)` ladder, so keying it by the caller's lexical class
/// emitted one full-size copy per class that binds a scope (DeepClone's hydrators, the console's
/// `Ask`/`AskChoice` closures, ...): three copies of a 330 000-instruction body on the Symfony
/// app. The lexical class only mattered as the FALLBACK for an unstamped scope, and the caller
/// now supplies that fallback in the scope argument itself (`emit_runtime_scope_helper_call`),
/// so the helper is the same for every caller.
fn request_runtime_scope_helper(
    ctx: &mut FunctionContext<'_>,
    prefix: &str,
    kind: DynamicPropHelperKind,
) -> String {
    let key = format!("{}:runtime-scope", prefix);
    let label = ctx.keyed_global_label(&key, prefix);
    ctx.shared.request_dynamic_prop_helper(&key, &label, kind, None);
    label
}

/// Calls a runtime-scope helper: the ordinary operands, then the raw hidden scope
/// capture in the next argument register.
fn emit_runtime_scope_helper_call(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property_value: ValueId,
    value: Option<ValueId>,
    value_boxed_on_stack: bool,
    scope_slot: crate::ir::LocalSlotId,
    label: &str,
) -> Result<()> {
    let target = ctx.emitter.target;
    ctx.load_value_to_reg(object, abi::int_arg_reg_name(target, 0))?;
    ctx.load_string_value_to_regs(
        property_value,
        abi::int_arg_reg_name(target, 1),
        abi::int_arg_reg_name(target, 2),
    )?;
    let mut next = 3;
    if value_boxed_on_stack {
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 3), 0);
        next = 4;
    } else if let Some(value) = value {
        ctx.load_value_to_reg(value, abi::int_arg_reg_name(target, 3))?;
        next = 4;
    }
    let offset = ctx.local_offset(scope_slot)?;
    let scope_arg = abi::int_arg_reg_name(target, next);
    abi::load_at_offset(ctx.emitter, scope_arg, offset);
    // An unstamped capture (0) means "the closure's own lexical class". The shared helper has no
    // lexical class of its own, so the fallback travels in the argument, in the stamp's own
    // encoding (class id plus one). A closure outside any class keeps 0: the helper's global scope.
    let lexical_id = ctx.lexical_class_id();
    if lexical_id >= 0 {
        let stamped = ctx.next_label("scope_stamped");
        match target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cbnz {scope_arg}, {stamped}")); // a bound scope keeps its stamp
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("test {scope_arg}, {scope_arg}")); // 0 = never rebound
                ctx.emitter.instruction(&format!("jnz {stamped}"));             // a bound scope keeps its stamp
            }
        }
        abi::emit_load_int_immediate(ctx.emitter, scope_arg, lexical_id + 1);
        ctx.emitter.label(&stamped);
    }
    abi::emit_call_label(ctx.emitter, label);
    Ok(())
}

/// Loads the operands into the argument registers and calls a write/removal helper.
fn emit_function_helper_call(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    property_value: ValueId,
    value: Option<ValueId>,
    value_boxed_on_stack: bool,
    label: &str,
) -> Result<()> {
    let target = ctx.emitter.target;
    ctx.load_value_to_reg(object, abi::int_arg_reg_name(target, 0))?;
    ctx.load_string_value_to_regs(
        property_value,
        abi::int_arg_reg_name(target, 1),
        abi::int_arg_reg_name(target, 2),
    )?;
    if value_boxed_on_stack {
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 3), 0);
    } else if let Some(value) = value {
        ctx.load_value_to_reg(value, abi::int_arg_reg_name(target, 3))?;
    }
    abi::emit_call_label(ctx.emitter, label);
    Ok(())
}

/// Emits a function helper as an ordinary synthetic EIR function whose body is the one
/// instruction, so the existing lowering (frame, parameter spills, exception cleanup) runs
/// unchanged and the ladder inside it is the same code the inline sites used.
fn emit_function_helper(
    module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
    pending: &crate::codegen::shared_state::PendingDynamicPropHelper,
) -> Result<()> {
    use crate::ir::{Builder, Function, FunctionParam, LocalKind, LocalSlotId, Terminator};

    let is_set = matches!(
        pending.kind,
        DynamicPropHelperKind::MixedSet
            | DynamicPropHelperKind::MixedSetRuntimeScope
            | DynamicPropHelperKind::MixedSetTail
            | DynamicPropHelperKind::ObjectSetTail
    );
    let read_mode = match pending.kind {
        DynamicPropHelperKind::MixedGetRuntimeScope(mode) => Some(mode),
        _ => None,
    };
    let runtime_scope = read_mode.is_some()
        || matches!(
            pending.kind,
            DynamicPropHelperKind::MixedSetRuntimeScope | DynamicPropHelperKind::MixedUnsetRuntimeScope
        );
    let mixed = IrType::Heap(IrHeapKind::Mixed);
    let (return_ir, return_php) = match read_mode {
        Some(_) => (mixed.clone(), PhpType::Mixed),
        None => (IrType::Void, PhpType::Void),
    };
    let mut function = Function::new(pending.label.clone(), return_ir.clone(), return_php.clone());
    function.flags.is_synthetic = true;
    function.lexical_class = pending.scope.clone();
    let mut params = vec![
        ("object", IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed),
        ("name", IrType::Str, PhpType::Str),
    ];
    if is_set {
        params.push(("value", IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed));
    }
    // The opcode's operands; a runtime-scope helper's trailing scope capture is not one of them.
    let operand_count = params.len();
    if runtime_scope {
        params.push((crate::names::CLOSURE_SCOPE_LOCAL, IrType::I64, PhpType::Int));
    }
    for (name, ir_type, php_type) in &params {
        function.params.push(FunctionParam {
            name: (*name).to_string(),
            ir_type: ir_type.clone(),
            php_type: php_type.clone(),
            by_ref: false,
            variadic: false,
        });
        function.add_local(
            Some((*name).to_string()),
            ir_type.clone(),
            php_type.clone(),
            LocalKind::PhpLocal,
        );
    }
    let op = match (read_mode, is_set) {
        (Some(_), _) => Op::DynamicPropGet,
        (None, true) => Op::DynamicPropSet,
        (None, false) => Op::DynamicPropUnset,
    };
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let operands = params[..operand_count]
            .iter()
            .enumerate()
            .map(|(index, (_, ir_type, php_type))| {
                builder.emit_load_local(
                    LocalSlotId::from_raw(index as u32),
                    ir_type.clone(),
                    php_type.clone(),
                )
            })
            .collect::<Vec<_>>();
        let result = builder.emit_with_effects(
            op,
            operands,
            read_mode.map(Immediate::PropertyFetchMode),
            return_ir,
            return_php,
            if read_mode.is_some() { Ownership::Owned } else { Ownership::NonHeap },
            // The site already published the file and line of the PHP statement. This
            // instruction has no span, so letting it warn-publish would overwrite them with zero.
            op.default_effects() - crate::ir::Effects::MAY_WARN,
            None,
        );
        builder.terminate(Terminator::Return { value: result });
    }
    crate::codegen::block_emit::emit_synthetic_function_with_label(
        module,
        &function,
        &pending.label,
        emitter,
        data,
        shared,
        false,
    )
}
