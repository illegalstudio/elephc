//! Purpose:
//! Monomorphization support for generic function declarations: binding type parameters to the
//! concrete types a call site supplies, naming the resulting instantiation, and cloning the
//! template's declaration with those bindings substituted.
//!
//! Called from:
//! - `crate::types::checker` (inference and instantiation at a call site)
//! - `crate::pipeline` (splicing instantiated declarations back into the program)
//!
//! Key details:
//! - A generic declaration is a TEMPLATE and is never lowered as written. Every reachable
//!   instantiation becomes its own ordinary monomorphic function, so codegen, the ABI, and the
//!   optimizer never learn that generics exist.
//! - The instantiated name embeds its type arguments (`identity<int>`). `names::mangle_fqn` is
//!   total and injective and already escapes `<` and `>`, so no new symbol scheme is needed,
//!   and the name cannot collide with a user function: the parser rejects `<` in a name.
//!
//! - Every compile path must go through [`monomorphize`], not just the CLI pipeline: a caller
//!   that checks and lowers by hand leaves the templates in place and hands lowering a call to
//!   a function that does not exist.

pub mod classes;
mod constructors;
mod erasure;
mod function_variants;
pub(crate) use constructors::parameter_name;
pub mod methods;
mod php_names;
pub mod promotable_clones;
mod report;
mod shared;
mod value_types;
pub(crate) use value_types::{substitute_value_type, value_carrier_type};
mod site_scope;
mod splice;
pub(crate) mod stats;
pub mod variance;
pub(crate) mod dispatch;

pub use report::report as instantiation_report;
pub use splice::{
    instantiation_roots, splice_instantiations, strip_templates, substitute_in_body,
};

use crate::span::Span;

/// What the checker needs to know about generics beyond the program itself.
///
/// Two halves of one handover. `class_type_argument_bounds` is work the instantiating pass
/// could not finish — deciding whether `User` satisfies `T : Entity` needs the class table.
/// `class_templates` is work it cannot start — `new Box(5)` writes no arguments, so only the
/// checker's view of the argument types can determine them.
///
/// One struct rather than two parameters because both travel the same path, through the same
/// closure, to the same call; adding the third the next feature needs should not re-thread
/// every caller again.
#[derive(Debug, Default)]
pub struct GenericContext {
    pub class_type_argument_bounds: Vec<classes::BoundObligation>,
    pub class_templates: Vec<classes::TemplateSignature>,
    /// Every generic METHOD the program declares, rebuilt each round.
    ///
    /// A method template rides along when its class is instantiated, so `Box<int>` only gains
    /// `map<U>` once `Box<T>` has been instantiated — collecting once at the start would miss
    /// every method on an inferred class.
    pub method_templates:
        crate::fast_hash::FastMap<(String, String), methods::MethodTemplate>,
}

/// The upper bound on monomorphization rounds.
///
/// A backstop, not the primary defence: polymorphic recursion is caught by
/// [`elephc_generics::MAX_TYPE_ARGUMENT_DEPTH`] at the instantiation that creates it, which can name the type.
/// Exceeding this bound means something grew that depth did not describe, so it is an ERROR —
/// compiling on regardless would emit a program missing instantiations its call sites need.
pub const MAX_INSTANTIATION_ROUNDS: usize = 16;

/// The suffix of a PHPDoc function template's hidden twin declaration.
///
/// A PHPDoc `@template` must never remove or rename a php symbol, so the function keeps its
/// written name and types as an ordinary declaration, and the annotated reading is declared once
/// more under `<name><suffix>`. The checker consults the twin only at a direct call by name; it
/// is a template, so it never reaches lowering. The name is an ordinary identifier so every pass
/// that decodes names sees nothing unusual.
pub const DOC_TWIN_SUFFIX: &str = "__elephc_doc_template";

/// Type-checks `program` to a fixpoint, instantiating every generic call site along the way,
/// and returns the program with templates replaced by their instantiations.
///
/// Each round records the instantiations its call sites asked for, splices one declaration per
/// entry, and checks again — because an instantiated body can itself call a template. The loop
/// settles once a round adds nothing, which is guaranteed for any program without polymorphic
/// recursion, since instantiations are keyed by name.
///
/// Every compile path must go through this, not just the CLI pipeline: a caller that checks
/// and lowers by hand would leave the templates in place and hand lowering a call to a function
/// that does not exist.
pub fn monomorphize<F>(
    program: crate::parser::ast::Program,
    check: F,
) -> Result<(crate::parser::ast::Program, crate::types::CheckResult), crate::errors::CompileError>
where
    F: FnMut(
        &crate::parser::ast::Program,
        &GenericContext,
    ) -> Result<crate::types::CheckResult, crate::errors::CompileError>,
{
    monomorphize_recovering(program, check).map_err(|(_, error)| error)
}

/// [`monomorphize`], but a type-check refusal hands the program back with the error.
///
/// The CLI pipeline hands a refused autoloaded class file back to the runtime autoloader and
/// checks the rest of the program again, so it needs the program the checker refused. The
/// program comes back only when the FIRST round's check refuses it (every Symfony-style refusal
/// is raised there); an error from a later round, or from the generic-class expansion, carries
/// `None` and is final.
pub fn monomorphize_recovering<F>(
    program: crate::parser::ast::Program,
    mut check: F,
) -> Result<
    (crate::parser::ast::Program, crate::types::CheckResult),
    (Option<crate::parser::ast::Program>, crate::errors::CompileError),
>
where
    F: FnMut(
        &crate::parser::ast::Program,
        &GenericContext,
    ) -> Result<crate::types::CheckResult, crate::errors::CompileError>,
{
    let result = monomorphize_body(program, &mut check);
    stats::report();
    result
}

fn monomorphize_body<F>(
    program: crate::parser::ast::Program,
    check: &mut F,
) -> Result<
    (crate::parser::ast::Program, crate::types::CheckResult),
    (Option<crate::parser::ast::Program>, crate::errors::CompileError),
>
where
    F: FnMut(
        &crate::parser::ast::Program,
        &GenericContext,
    ) -> Result<crate::types::CheckResult, crate::errors::CompileError>,
{
    let lost = |error: crate::errors::CompileError| (None, error);
    DOCBLOCK_INSTANCES.with(|names| names.borrow_mut().clear());
    // Generic CLASSES are resolved first and entirely without the checker: their type arguments
    // are written, not inferred, so instantiating them is pure syntax. Doing it here rather than
    // in the pipeline is what keeps the two in step — an instantiated FUNCTION body can name
    // `Box<T>`, which only becomes the concrete `Box<int>` once the checker has bound `T`.
    let program = constructors::lift(program);
    // A generic method reached through dynamic dispatch cannot be monomorphized (instantiations
    // are called statically), so it is erased before any template is collected or copied.
    let program = erasure::erase_dispatched(program);
    let mut class_templates = classes::collect(&program);
    if stats::enabled() {
        // PHPDoc-only templates are not instantiated, so they are counted from their views.
        let (total, doc) = class_templates.counts();
        stats::record_templates(total, doc + crate::docblock::doc_view_count());
    }
    // A variance marker is a promise about the DECLARATION, so it is checked once, here, before
    // anything is spliced. Checking it per instantiation would name a class the programmer never
    // wrote, and checking it after splicing would be too late to name the member at fault.
    let variance_warnings = variance::verify(&mut class_templates).map_err(lost)?;
    let first = constructors::instantiate(
        program,
        &mut class_templates,
        &classes::InferredConstructions::default(),
    )
    .map_err(lost)?;
    let program = first.program;
    let obligations = first.obligations;
    // Warnings the INSTANTIATING pass produced — a bare template name read as an instantiation —
    // travel with the checker's, so a compile reports both in one place.
    let mut instantiation_warnings = variance_warnings;
    instantiation_warnings.extend(first.warnings);
    let mut context = GenericContext {
        class_type_argument_bounds: obligations,
        // Carried for the checker's own half of the job: `new Box(5)` writes no type arguments,
        // so only the checker can determine them, and it needs the constructors to do it.
        class_templates: class_templates.signatures(),
        method_templates: methods::collect(&program),
    };
    let mut program = program;
    let mut rounds = 0usize;
    // Warnings are collected ACROSS rounds, not taken from the last one.
    //
    // Each round re-checks the whole program, so a warning about ordinary code is produced
    // again every time and the union is the same set the last round would give. What differs
    // is a warning only an EARLY round can produce: `new Box(anything())` warns that the
    // inferred `mixed` erases the instantiation, and by the next round that construction reads
    // `new Box<mixed>(…)` — an ordinary construction with nothing left to warn about. Taking
    // the last round's list silently dropped exactly the warnings this fixpoint exists to
    // produce.
    let mut collected_warnings: Vec<crate::errors::CompileWarning> = Vec::new();
    let mut check_result = loop {
        let check_phase = stats::Phase::start();
        let checked = check(&program, &context);
        let check_us = check_phase.finish_check();
        // A by-reference parameter with a written array layout that some call site cannot bind
        // is demoted to a bare `array` hint and the program is checked again (php does not
        // enforce the element annotation). Requests of a successful check are stale.
        let demotions = crate::types::checker::take_ref_param_demotions();
        if checked.is_err() && !demotions.is_empty() && demote_ref_array_params(&mut program, &demotions) > 0 {
            continue;
        }
        let mut result = match checked {
            Ok(result) => result,
            Err(error) if rounds == 0 => return Err((Some(program), error)),
            Err(error) => return Err((None, error)),
        };
        for warning in &result.warnings {
            if !collected_warnings
                .iter()
                .any(|seen| seen.span == warning.span && seen.message == warning.message)
            {
                collected_warnings.push(warning.clone());
            }
        }
        // Two kinds of work can come back from a check: FUNCTION instantiations, which the
        // checker resolved from call-site types, and CLASS instantiations, which it resolved
        // from constructor arguments at a `new` with no written type arguments. Either one
        // means the program is about to grow, so the round is not the last.
        let inferred = classes::InferredConstructions {
            requested: result.requested_class_instantiations.clone(),
            sites: result.generic_new_sites.clone(),
        };
        let class_work = !inferred.requested.is_empty();
        // A third kind of work: METHOD instantiations, which the checker resolved from the
        // argument types at a call to a generic method. Like the other two, it means the program
        // is about to grow, so the round is not the last.
        let method_work = methods::Requested {
            instantiations: result.requested_method_instantiations.clone(),
            sites: result.generic_method_sites.clone(),
        };
        // A fourth kind: typed clones of functions whose undeclared parameters receive a
        // promotable `array<int>` (`promotable_clones`). The checker already checked its own copy;
        // the splice is what makes the clone exist for lowering.
        let clone_work = &result.requested_promotable_clones;
        if result.requested_instantiations.is_empty()
            && !class_work
            && method_work.is_empty()
            && clone_work.is_empty()
        {
            break result;
        }
        let instantiate_phase = stats::Phase::start();
        let (spliced, added) = splice_instantiations(program, &result.requested_instantiations);
        program = spliced;
        let (with_methods, method_added) =
            methods::instantiate(program, &context.method_templates, &method_work).map_err(lost)?;
        program = with_methods;
        let (with_clones, clone_added) =
            promotable_clones::splice_promotable_clones(program, clone_work);
        program = with_clones;
        if stats::enabled() {
            // Which of the four kinds of work asks for another whole check, and a few names.
            eprintln!(
                "[elephc-generics] round work: functions={added} methods={method_added} \
                 clones={clone_added} classes={} requested: functions={:?} methods={:?} classes={:?}",
                inferred.requested.len(),
                result.requested_instantiations.iter().take(8).collect::<Vec<_>>(),
                method_work.instantiations.iter().take(8).collect::<Vec<_>>(),
                inferred.requested.iter().take(8).collect::<Vec<_>>(),
            );
        }
        if added == 0 && method_added == 0 && !class_work {
            // Typed clones alone do not make another round. The checker published, resolved and
            // checked each clone under the very declaration the splice adds (same name, positions
            // and source identity), so its answers already cover them; checking the whole program
            // again only repeated them, and cost two extra checks on the Symfony Demo. The one
            // answer read off the AST rather than the checker is rebuilt on the spliced program.
            if clone_added > 0 {
                result.return_alias_summaries = crate::types::collect_return_alias_summaries(&program);
            }
            break result;
        }
        // The bodies just spliced in were written against `T` and are concrete now, so a
        // `Box<T>` among them has become a `Box<int>` that needs its own class. This is also
        // where the checker's `new Box(5)` inferences are adopted: the class it asked for is
        // spliced and the construction is renamed to it.
        let round = constructors::instantiate(program, &mut class_templates, &inferred).map_err(lost)?;
        program = round.program;
        context.class_type_argument_bounds.extend(round.obligations);
        for warning in round.warnings {
            if !instantiation_warnings
                .iter()
                .any(|seen| seen.span == warning.span && seen.message == warning.message)
            {
                instantiation_warnings.push(warning);
            }
        }
        // Rebuilt from the program as it now stands: the classes just spliced in carry their
        // template's generic methods, and a call on one of them can only find them from here.
        context.method_templates = methods::collect(&program);
        context.class_templates = class_templates.signatures();
        stats::round(check_us, instantiate_phase.finish_instantiate());
        rounds += 1;
        if rounds >= MAX_INSTANTIATION_ROUNDS {
            return Err(lost(crate::errors::CompileError::new(
                Span::dummy(),
                &format!(
                    "Generic instantiation did not settle after {} rounds. Every round added a \
                     new instantiation, so some generic function instantiates itself at an \
                     ever-changing type",
                    MAX_INSTANTIATION_ROUNDS
                ),
            )));
        }
    };
    for warning in instantiation_warnings {
        if !collected_warnings
            .iter()
            .any(|seen| seen.span == warning.span && seen.message == warning.message)
        {
            collected_warnings.push(warning);
        }
    }
    // A clone body repeats the original's diagnostics under its own source identity.
    collected_warnings.retain(|warning| !promotable_clones::is_clone_span(warning.span));
    check_result.warnings = collected_warnings;
    // php-src has one class where a PHPDoc template has several instantiations, so each one
    // reports the template's written name at run time.
    php_names::apply(&mut check_result.classes, &class_templates);
    // A template is not a function: its annotations name types with no representation, so it
    // must never reach lowering. Every instantiation the program reaches now exists.
    let program = function_variants::specialize(program, &mut check_result);
    let program = strip_templates(program);
    // A generic METHOD is a template too, and lives on a class that itself survives. Its body
    // names types with no representation — `new Box<U>` — so leaving it in reaches lowering and
    // panics there. Every call the program makes has its own instantiated method by now.
    let program = methods::strip_templates(program);
    record_written_class_names(&mut check_result);
    Ok((program, check_result))
}

use crate::names::Name;
use crate::parser::ast::{TypeExpr, TypeParam};
use crate::types::PhpType;

/// Returns the `TypeExpr` that denotes `ty`, or `None` when the type has no source spelling.
///
/// Substitution rewrites the template's ANNOTATIONS, which are `TypeExpr`s, so a call site's
/// inferred `PhpType` has to be expressed back in that vocabulary. Types with no surface
/// syntax — the codegen-internal representations, and the pointer/resource/packed families
/// that a generic parameter has no way to name — return `None`, which makes the call site
/// decline to instantiate rather than invent a spelling.
pub fn type_expr_for_php_type(ty: &PhpType) -> Option<TypeExpr> {
    Some(match ty {
        PhpType::Int => TypeExpr::Int,
        PhpType::Float => TypeExpr::Float,
        PhpType::Str => TypeExpr::Str,
        PhpType::Bool => TypeExpr::Bool,
        PhpType::False => TypeExpr::False,
        PhpType::Void => TypeExpr::Void,
        PhpType::Never => TypeExpr::Never,
        PhpType::Iterable => TypeExpr::Iterable,
        PhpType::Mixed => TypeExpr::Named(Name::unqualified("mixed")),
        PhpType::Callable | PhpType::DeclaredCallable => TypeExpr::Named(Name::unqualified("callable")),
        PhpType::Object(name) if crate::parser::ast::is_c_width_type_name(name) => {
            TypeExpr::Named(Name::from_parts(crate::names::NameKind::FullyQualified, vec![name.clone()]))
        }
        PhpType::Object(name) => TypeExpr::Named(Name::unqualified(name)),
        PhpType::Array(elem) => TypeExpr::Array(Box::new(type_expr_for_php_type(elem)?)),
        PhpType::AssocArray { key, value } => TypeExpr::AssocArray {
            key: Box::new(type_expr_for_php_type(key)?),
            value: Box::new(type_expr_for_php_type(value)?),
        },
        PhpType::Union(members) => TypeExpr::Union(
            members
                .iter()
                .map(type_expr_for_php_type)
                .collect::<Option<Vec<_>>>()?,
        ),
        PhpType::Buffer(_)
        | PhpType::Packed(_)
        | PhpType::Pointer(_)
        | PhpType::Resource(_)
        | PhpType::Narrow(_)
        | PhpType::TaggedScalar => return None,
    })
}

/// One resolved type argument list, in the template's declaration order.
pub type Bindings = Vec<(String, TypeExpr)>;

/// Why a call site could not be monomorphized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InferError {
    /// A type parameter appears in no parameter position the call site constrains, so nothing
    /// determines it. Explicit type arguments (a turbofish) would be the way out.
    Unconstrained(String),
    /// Two parameter positions bind the same type parameter to different types.
    Conflict {
        param: String,
        first: String,
        second: String,
    },
    /// The inferred type has no source spelling, so the template cannot be rewritten for it.
    Unspellable { param: String, ty: String },
    /// The type argument is nested deeper than [`elephc_generics::MAX_TYPE_ARGUMENT_DEPTH`].
    ///
    /// This is what polymorphic recursion looks like from the inside: `f<T>()` calling
    /// `f<array<T>>()` instantiates `f<int>`, then `f<array<int>>`, then
    /// `f<array<array<int>>>`, each one a legitimate instantiation, forever. Depth is the
    /// signal because it is what actually grows; the instantiation COUNT does not distinguish
    /// a runaway from a template a program simply uses with many types.
    TooDeep { param: String, ty: String },
}

/// Infers a type argument for every type parameter from the actual argument types.
///
/// Unification walks each declared parameter type against the corresponding argument type and
/// binds a type parameter wherever the declaration names one. The traversal deliberately
/// mirrors the shapes substitution can produce, so anything `substitute_type_params` rewrites
/// is also something this can read back:
///
/// - `T $x` against `int` binds `T = int`
/// - `array<T> $xs` against `array<string>` binds `T = string`
/// - `array<K, V> $m` against `array<string, int>` binds `K = string` and `V = int`
/// - `?T $x` against `int` binds `T = int` — the nullable wrapper is the declaration's, not
///   the type argument's
///
/// Every other shape contributes no binding rather than guessing, so an unconstrained NATIVE
/// type parameter is reported instead of silently becoming `mixed`. A PHPDoc one is read as
/// `mixed`; see [`infer_bindings_with_args`].
pub fn infer_bindings(
    type_params: &[TypeParam],
    declared_params: &[Option<TypeExpr>],
    actual_types: &[PhpType],
) -> Result<Bindings, InferError> {
    infer_bindings_with_args(type_params, declared_params, actual_types, &[], None)
}

/// Infers type arguments, also reading the argument EXPRESSIONS where the type cannot say enough.
///
/// One case needs this and it is the whole reason `TypeExpr::CallableSig` exists. A closure's
/// type is `PhpType::Callable` and carries no signature, so a `callable(T): U` parameter matched
/// against it binds nothing — the information is in the closure's own declared types, which live
/// on the expression. Every other parameter is decided by its type alone, exactly as before.
///
/// A PHPDoc type parameter never fails a call php-src runs. One the arguments leave undetermined,
/// bind to two different types, or bind to `null`/`never` is read as the type php-src gives the
/// position the annotation documents: the native hint the parameter took over
/// (`TypeParam::native_hint`), or `mixed` when it documents untyped positions. A native
/// parameter keeps the error: its author wrote compiler syntax and can write the type argument.
///
/// `lexical_class` is the class (and its parent) the CALL is written in. A closure literal's
/// `self`/`static`/`parent` types mean that class, not whatever scope the bound type is later
/// read in: `Factory::create(static function (int $code): self { ... })` inside a static method
/// binds `T` to the enclosing class, where the bare keyword was refused outside a class.
pub fn infer_bindings_with_args(
    type_params: &[TypeParam],
    declared_params: &[Option<TypeExpr>],
    actual_types: &[PhpType],
    args: &[crate::parser::ast::Expr],
    lexical_class: Option<(&str, Option<&str>)>,
) -> Result<Bindings, InferError> {
    // What php-src reads a PHPDoc parameter as when the annotation cannot be honoured.
    let fallback = |name: &str| {
        type_params
            .iter()
            .find(|param| param.from_docblock && param.name == name)
            .map(|param| param.native_hint.as_ref().map_or_else(mixed_type, |hint| hint.ty.clone()))
    };
    // Each retry erases one more PHPDoc parameter, so the loop ends within `type_params.len()`.
    let mut erased: Vec<(String, TypeExpr)> = Vec::new();
    loop {
        match infer_bindings_erasing(
            type_params,
            declared_params,
            actual_types,
            args,
            lexical_class,
            &erased,
        ) {
            Err(InferError::Unconstrained(param) | InferError::Conflict { param, .. })
                if fallback(&param).is_some()
                    && !erased.iter().any(|(name, _)| name == &param) =>
            {
                let ty = fallback(&param).unwrap_or_else(mixed_type);
                erased.push((param, ty));
            }
            Ok(mut bindings) => {
                for (name, ty) in bindings.iter_mut() {
                    if matches!(ty, TypeExpr::Void | TypeExpr::Never) {
                        if let Some(read_as) = fallback(name) {
                            *ty = read_as;
                        }
                    }
                }
                return Ok(bindings);
            }
            Err(error) => return Err(error),
        }
    }
}

/// The `mixed` type expression an erased PHPDoc type parameter is bound to.
pub(crate) fn mixed_type() -> TypeExpr {
    TypeExpr::Named(Name::unqualified("mixed"))
}

/// Returns the PHPDoc type parameters `bindings` reads as `mixed`.
///
/// Such a parameter is an annotation that could not be honoured, so the positions that mention
/// it go back to what php-src declares there (see [`substitute_signature_type`]).
pub(crate) fn docblock_params_read_as_mixed(
    type_params: &[TypeParam],
    bindings: &Bindings,
) -> Vec<String> {
    type_params
        .iter()
        .filter(|param| param.from_docblock)
        .filter(|param| {
            bindings.iter().any(|(name, ty)| name == &param.name && is_mixed_type(ty))
        })
        .map(|param| param.name.clone())
        .collect()
}

/// Returns the PHPDoc parameters of a function or method that no array element position may
/// type: those read as `mixed`, and those bound to nothing but their own bound.
///
/// `@template T of object` with `@return array<T>` and an argument that says nothing about `T`
/// (`class-string<T> $name`, a plain `array`) binds `T` to `object`. The body builds the array
/// php-src builds, boxed cells, and a declared `array<object>` holds raw object pointers: the
/// two storages are not interchangeable and the check refused the call. A bare `T` keeps its
/// bound reading; only the positions inside an array go back to the plain `array`.
pub(crate) fn docblock_params_read_bare(
    type_params: &[TypeParam],
    bindings: &Bindings,
) -> Vec<String> {
    type_params
        .iter()
        .filter(|param| param.from_docblock)
        .filter(|param| {
            bindings.iter().any(|(name, ty)| {
                name == &param.name
                    && (is_mixed_type(ty) || param.bound.as_ref() == Some(ty))
            })
        })
        .map(|param| param.name.clone())
        .collect()
}

/// Substitutes the type arguments into a declared type, giving an array that mentioned one of
/// the `erased` parameters its native spelling back.
///
/// `@return array<int, T>` documents a native `: array`. With `T` read as `mixed` the
/// substituted `array<int, mixed>` is hash storage of boxed cells, which is not what the
/// `array` the body returns holds; the plain `array` php-src declares is.
pub(crate) fn substitute_signature_type(
    ty: &TypeExpr,
    bindings: &Bindings,
    erased: &[String],
) -> TypeExpr {
    if erased.is_empty() || !ty.mentions_type_param(erased) {
        substitute_value_type(ty, bindings)
    } else {
        erasure::erase_containers(ty, bindings, erased)
    }
}

/// Returns whether `ty` is the `mixed` type expression.
pub(crate) fn is_mixed_type(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named(name) if name.as_str().eq_ignore_ascii_case("mixed"))
}

/// Runs one inference pass with the parameters in `erased` bound to their fallback up front.
///
/// An erased parameter is left out of unification, so the positions that mention it constrain
/// nothing, and it reaches `finish` already bound.
fn infer_bindings_erasing(
    type_params: &[TypeParam],
    declared_params: &[Option<TypeExpr>],
    actual_types: &[PhpType],
    args: &[crate::parser::ast::Expr],
    lexical_class: Option<(&str, Option<&str>)>,
    erased: &[(String, TypeExpr)],
) -> Result<Bindings, InferError> {
    let names: Vec<String> = type_params
        .iter()
        .map(|param| param.name.clone())
        .filter(|name| !erased.iter().any(|(erased, _)| erased == name))
        .collect();
    let mut bound: Vec<(String, TypeExpr)> = erased.to_vec();
    for (index, declared) in declared_params.iter().enumerate() {
        let (Some(TypeExpr::CallableSig { params, ret }), Some(arg)) =
            (declared.as_ref(), args.get(index))
        else {
            continue;
        };
        bind_from_closure(&names, params, ret, arg, lexical_class, &mut bound)?;
    }
    // `@param class-string<T> $c` (a PHPDoc method template's twin) binds `T` to the class a
    // `Foo::class` argument names. Any other argument binds nothing: `T` then reads as its bound.
    for (index, declared) in declared_params.iter().enumerate() {
        let (Some(TypeExpr::Named(written)), Some(arg)) = (declared.as_ref(), args.get(index))
        else {
            continue;
        };
        let Some(template) = crate::docblock::class_string_template(written.as_str()) else {
            continue;
        };
        if !names.iter().any(|name| name == template)
            || bound.iter().any(|(name, _)| name == template)
        {
            continue;
        }
        let crate::parser::ast::ExprKind::ClassConstant { receiver } = &arg.kind else {
            continue;
        };
        let class = match receiver {
            crate::parser::ast::StaticReceiver::Named(name) => Some(name.clone()),
            crate::parser::ast::StaticReceiver::Self_ => {
                lexical_class.map(|(class, _)| Name::unqualified(class))
            }
            _ => None,
        };
        if let Some(class) = class {
            bound.push((template.to_string(), TypeExpr::Named(class)));
        }
    }
    for (declared, actual) in declared_params.iter().zip(actual_types.iter()) {
        let Some(declared) = declared else { continue };
        if !declared.mentions_type_param(&names) {
            continue;
        }
        unify(&names, declared, actual, &mut bound)?;
    }
    // A PHPDoc `@template` no argument binds (Twig's `@param class-string<TExtension>`, a type
    // this inference cannot read) takes its bare reading — bound, else `mixed` — instead of
    // refusing the call: php never reads the annotation, so it cannot make a valid call fail.
    for param in type_params {
        if param.from_docblock
            && param.default.is_none()
            && !bound.iter().any(|(name, _)| name == &param.name)
        {
            let reading = param
                .bound
                .clone()
                .unwrap_or_else(|| TypeExpr::Named(crate::names::Name::unqualified("mixed")));
            bound.push((param.name.clone(), reading));
        }
    }
    let inferred = bound.iter().map(|(name, ty)| (name.clone(), shared::to_shared(ty))).collect();
    elephc_generics::finish(&shared::parameters(type_params), &inferred)
        .map(|bindings| bindings.into_iter().map(|(name, ty)| (name, shared::from_shared(ty))).collect())
        .map_err(shared::infer_error)
}

/// Rebinds a PHPDoc template parameter to `mixed`, the reading its erased declaration has.
pub fn erase_doc_binding(bindings: &mut Bindings, name: &str) {
    let mixed = crate::parser::ast::TypeExpr::Named(crate::names::Name::unqualified("mixed"));
    match bindings.iter_mut().find(|(bound, _)| bound == name) {
        Some((_, ty)) => *ty = mixed,
        None => bindings.push((name.to_string(), mixed)),
    }
}

/// Places a call's arguments at the declaration positions they bind to.
///
/// Inference pairs a declared parameter with the argument at the SAME INDEX, so a call's source
/// order has to become the declaration's first: a named argument binds by name and may be written
/// anywhere. A positional argument takes the next declared slot; a named one takes the slot whose
/// parameter it names, unwrapped to its value so inference sees the expression rather than the
/// `NamedArg` wrapper.
///
/// Anything left over — a name the declaration does not have, or a surplus positional bound for a
/// variadic — keeps its source order after the declared slots, which is the order the variadic
/// collects them in. A slot no argument fills stays `None`: its default is not an argument, and
/// inference must not read a type from one.
/// Static associative unpacks use the shared call planner's expansion before matching names.
pub fn arguments_in_declaration_order(
    param_names: &[String],
    args: &[crate::parser::ast::Expr],
) -> Vec<Option<crate::parser::ast::Expr>> {
    let mut slots: Vec<Option<crate::parser::ast::Expr>> = vec![None; param_names.len()];
    let mut positional_surplus: Vec<crate::parser::ast::Expr> = Vec::new();
    let mut named_surplus: Vec<crate::parser::ast::Expr> = Vec::new();
    let expanded = expand_static_spreads(args);
    // Source order, with the call planner's cursor: a positional argument takes the cursor's slot,
    // and a named one moves the cursor past the parameter it binds (`StaticNamedCursor`). So
    // `show(...["b" => 8], ...["Q"])` puts "Q" in `$c` and leaves `$a` to its default, as the
    // call binds it. Filling the first free slot instead put "Q" in `$a` and inferred `<T>` from
    // the wrong argument. A written `name:` argument can be followed by nothing positional, so
    // moving the cursor for it too changes nothing.
    let mut cursor = 0usize;
    for arg in &expanded {
        if let crate::parser::ast::ExprKind::NamedArg { name, value } = &arg.kind {
            match param_names.iter().position(|param| param == name) {
                Some(index) => {
                    slots[index] = Some((**value).clone());
                    cursor = cursor.max(index + 1);
                }
                None => named_surplus.push((**value).clone()),
            }
            continue;
        }
        if cursor < slots.len() {
            slots[cursor] = Some(arg.clone());
            cursor += 1;
        } else {
            positional_surplus.push(arg.clone());
        }
    }
    slots.extend(positional_surplus.into_iter().chain(named_surplus).map(Some));
    slots
}

/// Expands the spreads whose keys are known at compile time, exactly as the call planner does.
///
/// The planner (`call_args::expand_static_assoc_spread_args`) turns an associative literal into
/// arguments by `static_assoc_spread_key`: an integer-like key, `"0"` included, stays positional
/// and any other string key becomes named. A list literal is flattened to positional arguments.
/// Inference has to read the same arguments the call will bind, or it infers `<T>` from a slot
/// the call never fills. Any other spread is kept as written: its keys are not known here.
fn expand_static_spreads(args: &[crate::parser::ast::Expr]) -> Vec<crate::parser::ast::Expr> {
    use crate::parser::ast::ExprKind;
    let mut out = Vec::with_capacity(args.len());
    for arg in crate::types::call_args::expand_static_assoc_spread_args(args) {
        match &arg.kind {
            ExprKind::Spread(source) => match &source.kind {
                ExprKind::ArrayLiteral(values)
                    if !values.iter().any(|value| matches!(value.kind, ExprKind::Spread(_))) =>
                {
                    out.extend(values.iter().cloned())
                }
                _ => out.push(arg),
            },
            _ => out.push(arg),
        }
    }
    out
}

/// Returns the declared type at one ordered argument position.
///
/// Past the declared parameters sit the arguments the VARIADIC collects, and its declared element
/// type is a binding position like any other: `function first<T>(T ...$xs)` determines `T` from
/// the first of them.
pub fn declared_type_at(
    index: usize,
    declared_count: usize,
    param_types: &[Option<TypeExpr>],
    variadic_type: Option<&TypeExpr>,
) -> Option<TypeExpr> {
    if index < declared_count {
        param_types.get(index).cloned().flatten()
    } else {
        variadic_type.cloned()
    }
}

/// Binds the type parameters a `callable(T): U` mentions, from the closure the call passes.
///
/// Only a closure LITERAL can answer: a callable named by a string or held in a variable has no
/// declared types at the call site. An argument that is not one simply binds nothing here and
/// falls through to the ordinary type-driven pass, which reports the honest
/// `Unconstrained` if that leaves a parameter undetermined.
///
/// A closure parameter with no hint is skipped rather than treated as `mixed`: inferring `mixed`
/// would silently give up the storage the annotation exists to pin, which is the same reason an
/// unconstrained parameter is an error instead of a guess.
fn bind_from_closure(
    names: &[String],
    declared_params: &[TypeExpr],
    declared_ret: &TypeExpr,
    arg: &crate::parser::ast::Expr,
    lexical_class: Option<(&str, Option<&str>)>,
    bound: &mut Vec<(String, TypeExpr)>,
) -> Result<(), InferError> {
    let crate::parser::ast::ExprKind::Closure {
        params,
        return_type,
        ..
    } = &arg.kind
    else {
        return Ok(());
    };
    let lexical = |ty: &TypeExpr| match lexical_class {
        Some((self_class, parent)) => ty.substitute_relative_class_types(self_class, parent),
        None => ty.clone(),
    };
    for (declared, (_, actual, _, _)) in declared_params.iter().zip(params.iter()) {
        let Some(actual) = actual else { continue };
        if declared.mentions_type_param(names) {
            unify_type_exprs(names, declared, &lexical(actual), bound)?;
        }
    }
    if let Some(actual) = return_type {
        if declared_ret.mentions_type_param(names) {
            unify_type_exprs(names, declared_ret, &lexical(actual), bound)?;
        }
    }
    Ok(())
}

/// Walks one declared parameter type against its argument type, recording bindings.
fn unify(
    type_params: &[String],
    declared: &TypeExpr,
    actual: &PhpType,
    bound: &mut Vec<(String, TypeExpr)>,
) -> Result<(), InferError> {
    match declared {
        TypeExpr::Named(name) if type_params.iter().any(|param| param == name.as_str()) => {
            let param = name.as_str().to_string();
            let Some(spelled) = type_expr_for_php_type(actual) else {
                return Err(InferError::Unspellable {
                    param,
                    ty: actual.to_string(),
                });
            };
            if let Some((_, existing)) = bound.iter().find(|(existing, _)| existing == &param) {
                if existing != &spelled {
                    return Err(InferError::Conflict {
                        param,
                        first: describe(existing),
                        second: actual.to_string(),
                    });
                }
                return Ok(());
            }
            bound.push((param, spelled));
            Ok(())
        }
        // The declaration's own nullable wrapper is not part of the type argument: `?T` called
        // with an `int` binds `T = int`, and the parameter stays `?int` after substitution.
        TypeExpr::Nullable(inner) => unify(type_params, inner, actual, bound),
        TypeExpr::Array(inner) => match actual {
            PhpType::Array(elem) => unify(type_params, inner, elem, bound),
            _ => Ok(()),
        },
        TypeExpr::AssocArray { key, value } => match actual {
            PhpType::AssocArray {
                key: actual_key,
                value: actual_value,
            } => {
                unify(type_params, key, actual_key, bound)?;
                unify(type_params, value, actual_value, bound)
            }
            _ => Ok(()),
        },
        // `Box<T>` against an argument of type `Box<int>`. The ACTUAL type is an ordinary
        // object by now — `generics::classes` instantiated it long before the checker ran —
        // but its name still carries the arguments it was instantiated with, so decoding the
        // name recovers exactly the structure this declaration has to be matched against.
        //
        // The decode is a round trip through the language's own type grammar, not string
        // surgery: `instantiated_name` writes the name with `describe`, whose output is valid
        // type syntax by construction, so `parse_type_expr` is its inverse.
        TypeExpr::GenericClass { name, args } => {
            let PhpType::Object(object) = actual else {
                return Ok(());
            };
            let Some(TypeExpr::GenericClass {
                name: actual_name,
                args: actual_args,
            }) = instantiated_type(object)
            else {
                return Ok(());
            };
            // A different class entirely says nothing about this declaration's parameters, and
            // the checker reports the argument mismatch on its own.
            if !actual_name.as_str().eq_ignore_ascii_case(name.as_str())
                || actual_args.len() != args.len()
            {
                return Ok(());
            }
            for (declared, actual) in args.iter().zip(actual_args.iter()) {
                unify_type_exprs(type_params, declared, actual, bound)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Unifies a declared type against a type ARGUMENT that is itself a type expression.
///
/// The ordinary [`unify`] matches against a `PhpType`, which is what a call site's argument
/// carries. Decoding an instantiated class name gives back `TypeExpr`s instead, so the same
/// walk is needed one vocabulary over.
fn unify_type_exprs(
    type_params: &[String],
    declared: &TypeExpr,
    actual: &TypeExpr,
    bound: &mut Vec<(String, TypeExpr)>,
) -> Result<(), InferError> {
    let mut bindings = bound.iter().map(|(name, ty)| (name.clone(), shared::to_shared(ty))).collect();
    elephc_generics::unify(type_params, &shared::to_shared(declared), &shared::to_shared(actual), &mut bindings)
        .map_err(shared::infer_error)?;
    *bound = bindings.into_iter().map(|(name, ty)| (name, shared::from_shared(ty))).collect();
    Ok(())
}

/// Decodes an instantiated class name back into the type it denotes.
///
/// `Box<Box<int>>` is a CLASS NAME after instantiation, and also a complete description of what
/// that class holds — `instantiated_name` built it with `describe`, whose output is valid type
/// syntax. Reading it back through `parser::stmt::parse_type_expr`, the language's own grammar,
/// is what lets a generic function infer `T` from an argument whose class is generic, without a
/// side table mapping instantiations to their arguments.
///
/// Returns `None` for an ordinary class name, which has no `<` and therefore nothing to decode.
/// The decode lexes and parses a synthesized source, and the SAME name is decoded repeatedly while
/// one program is checked — generic inference, variance checks, and written-call resolution all
/// decode the receiver's spelling — so the result is memoized per thread. The decode is a pure
/// function of the name, and `None` is cached too: a name this module did not write loses nothing
/// by answering nothing every time.
pub fn instantiated_type(name: &str) -> Option<TypeExpr> {
    if !name.contains('<') {
        return None;
    }
    if let Some(cached) = DECODED_INSTANTIATIONS.with(|cache| cache.borrow().get(name).cloned()) {
        return cached;
    }
    let decoded = decode_instantiated_type(name);
    DECODED_INSTANTIATIONS.with(|cache| {
        cache.borrow_mut().insert(name.to_string(), decoded.clone());
    });
    decoded
}

thread_local! {
    /// Per-thread memo for [`instantiated_type`], keyed by the instantiated name.
    static DECODED_INSTANTIATIONS: std::cell::RefCell<
        crate::fast_hash::FastMap<String, Option<TypeExpr>>,
    > = std::cell::RefCell::new(crate::fast_hash::FastMap::default());
}

/// Decodes one instantiated name from scratch, without consulting the memo.
fn decode_instantiated_type(name: &str) -> Option<TypeExpr> {
    let source = format!("<?php {};", name);
    let tokens = crate::lexer::tokenize(&source).ok()?;
    let mut pos = 1usize;
    let span = tokens.get(pos).map(|(_, meta)| meta.span)?;
    let parsed = crate::parser::stmt::parse_type_expr(&tokens, &mut pos, span).ok()?;
    // The whole name must be consumed, or a name this module did not write could decode to a
    // prefix of itself and bind a type parameter to the wrong argument.
    match tokens.get(pos).map(|(token, _)| token) {
        Some(crate::lexer::Token::Semicolon) => Some(parsed),
        _ => None,
    }
}

/// Renders a `TypeExpr` for a diagnostic, in the spelling a programmer would write.
///
/// Public under a fuller name for the passes outside this module that report a type they were
/// handed: the instantiated name and the diagnostic have to agree on how a type is spelled.
pub fn describe_type(ty: &TypeExpr) -> String {
    describe(ty)
}

/// Renders a `TypeExpr` for a diagnostic, in the spelling a programmer would write.
fn describe(ty: &TypeExpr) -> String {
    describe_with_roots(ty, false)
}

/// Renders nested type syntax in either canonical identity or unresolved source mode.
fn describe_with_roots(ty: &TypeExpr, preserve_roots: bool) -> String {
    match ty {
        TypeExpr::Int => "int".to_string(),
        TypeExpr::Float => "float".to_string(),
        TypeExpr::Str => "string".to_string(),
        TypeExpr::Bool => "bool".to_string(),
        TypeExpr::False => "false".to_string(),
        TypeExpr::Void => "null".to_string(),
        TypeExpr::Never => "never".to_string(),
        TypeExpr::Iterable => "iterable".to_string(),
        TypeExpr::CallableSig { params, ret } => format!(
            "callable({}): {}",
            params.iter().map(|ty| describe_with_roots(ty, preserve_roots)).collect::<Vec<_>>().join(", "),
            describe_with_roots(ret, preserve_roots)
        ),
        TypeExpr::Named(name) => {
            let root = if (preserve_roots && name.is_fully_qualified()) || (!name.is_unqualified() && crate::parser::ast::is_c_width_type_name(name.as_str())) { "\\" } else { "" };
            format!("{}{}", root, name.as_str())
        },
        TypeExpr::Array(inner) => format!("array<{}>", describe_with_roots(inner, preserve_roots)),
        TypeExpr::AssocArray { key, value } => {
            format!("array<{}, {}>", describe_with_roots(key, preserve_roots), describe_with_roots(value, preserve_roots))
        }
        TypeExpr::Buffer(inner) => format!("buffer<{}>", describe_with_roots(inner, preserve_roots)),
        TypeExpr::GenericClass { name, args } => {
            let root = if preserve_roots && name.is_fully_qualified() { "\\" } else { "" };
            format!("{}{}<{}>", root, name.as_str(),
                args.iter().map(|ty| describe_with_roots(ty, preserve_roots)).collect::<Vec<_>>().join(", "))
        },
        TypeExpr::Nullable(inner) => format!("?{}", describe_with_roots(inner, preserve_roots)),
        TypeExpr::Ptr(Some(name)) => {
            let root = if (preserve_roots && name.is_fully_qualified()) || (!name.is_unqualified() && crate::parser::ast::is_c_width_type_name(name.as_str())) { "\\" } else { "" };
            format!("ptr<{}{}>", root, name.as_str())
        },
        TypeExpr::Ptr(None) => "ptr".to_string(),
        TypeExpr::Union(members) => members
            .iter()
            .map(|ty| describe_with_roots(ty, preserve_roots))
            .collect::<Vec<_>>()
            .join("|"),
        TypeExpr::Intersection(members) => members
            .iter()
            .map(|ty| describe_with_roots(ty, preserve_roots))
            .collect::<Vec<_>>()
            .join("&"),
    }
}

/// Why a WRITTEN type argument list does not bind a template's parameters.
#[derive(Debug, Clone, PartialEq)]
pub enum WrittenError {
    /// More arguments than the template declares parameters.
    TooMany { written: usize, declared: usize },
    /// A parameter past the written list, with no default to fall back on.
    Unbound { param: String, written: usize },
}

/// Binds type parameters from the arguments a CALL SITE wrote, filling the rest from defaults.
///
/// The written list is positional, like every other type argument list in the language, and it
/// may be shorter than the parameter list only where the remaining parameters declare defaults:
/// `pair<int>(1, "x")` against `pair<A, B = string>` binds `B` to `string`. Inferring the
/// remainder from the call's arguments instead would make one list half-written and
/// half-inferred, which is two rules for one syntax.
///
/// Shared by the function and method paths so both accept exactly the same lists; only the
/// wording of the diagnostic differs, and that belongs to the caller which knows what it is
/// resolving.
pub fn bindings_from_written_arguments(
    type_params: &[TypeParam],
    written: &[TypeExpr],
) -> Result<Bindings, WrittenError> {
    let arguments = written.iter().map(shared::to_shared).collect::<Vec<_>>();
    elephc_generics::written(&shared::parameters(type_params), &arguments)
        .map(|bindings| bindings.into_iter().map(|(name, ty)| (name, shared::from_shared(ty))).collect())
        .map_err(|error| match error {
            elephc_generics::Error::TooMany { written, declared } => WrittenError::TooMany { written, declared },
            elephc_generics::Error::Unbound { param, written } => WrittenError::Unbound { param, written },
            _ => unreachable!("written binding never performs inference"),
        })
}

/// Splits `map<string>` into its base name and its decoded type arguments.
///
/// The name IS the encoding — the same spelling `instantiated_name` produces — so decoding it
/// with the language's own type grammar is exact, nested arguments included. Returns `None` for
/// an ordinary name, which costs one `contains` on the common path.
pub fn split_written_instantiation(name: &str) -> Option<(String, Vec<TypeExpr>)> {
    if !name.contains('<') {
        return None;
    }
    match instantiated_type(name)? {
        TypeExpr::GenericClass { name, args } => Some((name.as_str().to_string(), args)),
        _ => None,
    }
}

/// Renders a WRITTEN type argument list that does not fit, for a function or a method.
///
/// Shared so the two surfaces answer the same way about the same list; `kind` is the only word
/// that differs, and it is what tells the reader which declaration to go and look at.
pub fn describe_written_error(
    kind: &str,
    name: &str,
    error: &WrittenError,
) -> String {
    match error {
        WrittenError::TooMany { written, declared } => format!(
            "Call to generic {} '{}' writes {} type argument{}, but it declares {}",
            kind,
            name,
            written,
            if *written == 1 { "" } else { "s" },
            declared
        ),
        WrittenError::Unbound { param, written } => format!(
            "Call to generic {} '{}' writes {} type argument{} but leaves <{}> unbound, and it \
             declares no default",
            kind,
            name,
            written,
            if *written == 1 { "" } else { "s" },
            param
        ),
    }
}

thread_local! {
    /// Instantiated names of classes whose generic half came from PHPDoc only (`Box<int>`),
    /// collected while one program monomorphizes.
    static DOCBLOCK_INSTANCES: std::cell::RefCell<crate::fast_hash::FastSet<String>> =
        std::cell::RefCell::new(crate::fast_hash::FastSet::default());
}

/// Records that `instantiated` monomorphizes a PHPDoc-only template: php never read the
/// annotation, so the class it knows is the written one.
pub(crate) fn note_docblock_instance(instantiated: &str) {
    DOCBLOCK_INSTANCES.with(|names| {
        names.borrow_mut().insert(instantiated.to_string());
    });
}

/// Gives each PHPDoc-template instantiation of the finished check the name php shows for it
/// (`Box<int>` is `Box`). A native `class Box<T>` instantiation is elephc's own extension and
/// keeps its spelling.
fn record_written_class_names(check_result: &mut crate::types::CheckResult) {
    let names = DOCBLOCK_INSTANCES.with(|names| std::mem::take(&mut *names.borrow_mut()));
    for name in names {
        let Some(cut) = name.find('<') else {
            continue;
        };
        if let Some(info) = check_result.classes.get_mut(&name) {
            info.written_name = Some(name[..cut].to_string());
        } else if let Some(info) = check_result.interfaces.get_mut(&name) {
            info.written_name = Some(name[..cut].to_string());
        }
    }
}

/// Returns the monomorphic name for one instantiation, e.g. `identity<int>`.
///
/// The type arguments are part of the name so two instantiations of the same template are two
/// distinct functions everywhere downstream — signature table, symbol, diagnostics. The
/// spelling is the programmer's, which keeps an error message about `identity<string>`
/// readable, and `names::mangle_fqn` turns it into a valid symbol without further help.
pub fn instantiated_name(base: &str, bindings: &[(String, TypeExpr)]) -> String {
    let args = bindings
        .iter()
        .map(|(_, ty)| describe(ty))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{}<{}>", base, args)
}

/// Rewrites the written array hint of each requested by-reference function parameter to a bare
/// `array`, returning how many parameters changed.
///
/// `requests` pairs a case-folded function name with a parameter name, as recorded by
/// `Checker::request_ref_param_demotion`. Only a by-reference parameter carrying a written
/// `array<T>` / `array<K, V>` hint is touched.
fn demote_ref_array_params(
    program: &mut crate::parser::ast::Program,
    requests: &[(String, String)],
) -> usize {
    use crate::parser::ast::StmtKind;
    let mut changed = 0;
    for stmt in program.iter_mut() {
        let StmtKind::FunctionDecl { name, params, .. } = &mut stmt.kind else {
            continue;
        };
        let key = crate::names::php_symbol_key(name.trim_start_matches('\\'));
        for (param_name, type_expr, _, by_ref) in params.iter_mut() {
            if !*by_ref
                || !matches!(type_expr, Some(TypeExpr::Array(_) | TypeExpr::AssocArray { .. }))
                || !requests.iter().any(|(function, param)| *function == key && param == param_name)
            {
                continue;
            }
            *type_expr = Some(TypeExpr::Named(Name::unqualified("array")));
            changed += 1;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::ast::Variance;

    /// A static named unpack binds by parameter name instead of occupying a positional slot.
    #[test]
    fn named_spreads_are_ordered_before_generic_inference() {
        let tokens = crate::lexer::tokenize("<?php f(...[\"v\" => \"abc\", \"n\" => 1]);").expect("tokens");
        let program = crate::parser::parse(&tokens).expect("program");
        let crate::parser::ast::StmtKind::ExprStmt(expr) = &program[0].kind else {
            panic!("expected a call");
        };
        let crate::parser::ast::ExprKind::FunctionCall { args, .. } = &expr.kind else {
            panic!("expected a function call");
        };
        let ordered = arguments_in_declaration_order(&["n".into(), "v".into()], args);
        assert!(matches!(ordered[0].as_ref().map(|expr| &expr.kind), Some(crate::parser::ast::ExprKind::IntLiteral(1))));
        assert!(matches!(ordered[1].as_ref().map(|expr| &expr.kind), Some(crate::parser::ast::ExprKind::StringLiteral(value)) if value == "abc"));
    }

    /// Wraps a declared parameter type for inference fixtures.
    fn param(ty: TypeExpr) -> Option<TypeExpr> {
        Some(ty)
    }

    /// A plain type parameter: no bound, no default.
    fn tp(name: &str) -> TypeParam {
        TypeParam {
            name: name.to_string(),
            bound: None,
            default: None,
            variance: Variance::Invariant,
            from_docblock: false,
            native_hint: None,
        }
    }

    /// Builds a named type parameter reference for inference fixtures.
    fn t(name: &str) -> TypeExpr {
        TypeExpr::Named(Name::unqualified(name))
    }

    /// Infers a scalar argument binding for a bare type parameter.
    #[test]
    fn binds_a_bare_type_parameter_from_the_argument() {
        let bindings = infer_bindings(
            &[tp("T")],
            &[param(t("T"))],
            &[PhpType::Int],
        )
        .expect("T is constrained by the only parameter");
        assert_eq!(bindings, vec![("T".to_string(), TypeExpr::Int)]);
    }

    /// Infers a binding through an indexed array element type.
    #[test]
    fn binds_through_an_array_element_type() {
        let bindings = infer_bindings(
            &[tp("T")],
            &[param(TypeExpr::Array(Box::new(t("T"))))],
            &[PhpType::Array(Box::new(PhpType::Str))],
        )
        .expect("T is constrained by the element type");
        assert_eq!(bindings, vec![("T".to_string(), TypeExpr::Str)]);
    }

    /// Infers the key and value type parameters of an associative array.
    #[test]
    fn binds_both_halves_of_an_associative_array() {
        let bindings = infer_bindings(
            &[tp("K"), tp("V")],
            &[param(TypeExpr::AssocArray {
                key: Box::new(t("K")),
                value: Box::new(t("V")),
            })],
            &[PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Int),
            }],
        )
        .expect("both halves are constrained");
        assert_eq!(
            bindings,
            vec![
                ("K".to_string(), TypeExpr::Str),
                ("V".to_string(), TypeExpr::Int),
            ]
        );
    }

    /// The declaration's own nullable wrapper is not part of the type argument.
    #[test]
    fn a_nullable_declaration_binds_the_inner_type() {
        let bindings = infer_bindings(
            &[tp("T")],
            &[param(TypeExpr::Nullable(Box::new(t("T"))))],
            &[PhpType::Int],
        )
        .expect("T is constrained through the nullable wrapper");
        assert_eq!(bindings, vec![("T".to_string(), TypeExpr::Int)]);
    }

    /// Rejects conflicting argument types for the same type parameter.
    #[test]
    fn two_positions_disagreeing_is_a_conflict() {
        let err = infer_bindings(
            &[tp("T")],
            &[param(t("T")), param(t("T"))],
            &[PhpType::Int, PhpType::Str],
        )
        .expect_err("one parameter cannot be both int and string");
        assert!(matches!(err, InferError::Conflict { .. }));
    }

    /// Accepts matching bindings from multiple argument positions.
    #[test]
    fn two_positions_agreeing_is_fine() {
        let bindings = infer_bindings(
            &[tp("T")],
            &[param(t("T")), param(t("T"))],
            &[PhpType::Int, PhpType::Int],
        )
        .expect("both positions agree");
        assert_eq!(bindings, vec![("T".to_string(), TypeExpr::Int)]);
    }

    /// Rejects a type parameter without an argument or default binding.
    #[test]
    fn a_type_parameter_no_argument_mentions_is_unconstrained() {
        let err = infer_bindings(&[tp("T")], &[param(TypeExpr::Int)], &[PhpType::Int])
            .expect_err("nothing determines T");
        assert_eq!(err, InferError::Unconstrained("T".to_string()));
    }

    /// A PHPDoc type parameter: php-src never reads it, so it must not fail a call.
    fn doc_tp(name: &str) -> TypeParam {
        TypeParam {
            from_docblock: true,
            native_hint: None,
            ..tp(name)
        }
    }

    /// An undetermined, a conflicting and a `null`-bound PHPDoc parameter each read as `mixed`,
    /// while a PHPDoc parameter the arguments do determine keeps its inferred type.
    #[test]
    fn a_docblock_parameter_inference_cannot_settle_reads_as_mixed() {
        let mixed = mixed_type();
        let undetermined =
            infer_bindings(&[doc_tp("T")], &[param(TypeExpr::Int)], &[PhpType::Int])
                .expect("an undetermined PHPDoc parameter is mixed");
        assert_eq!(undetermined, vec![("T".to_string(), mixed.clone())]);

        let conflicting = infer_bindings(
            &[doc_tp("T"), doc_tp("U")],
            &[param(t("T")), param(t("T")), param(t("U"))],
            &[PhpType::Int, PhpType::Str, PhpType::Float],
        )
        .expect("a conflicting PHPDoc parameter is mixed");
        assert_eq!(
            conflicting,
            vec![("T".to_string(), mixed.clone()), ("U".to_string(), TypeExpr::Float)]
        );

        let null_bound = infer_bindings(&[doc_tp("T")], &[param(t("T"))], &[PhpType::Void])
            .expect("a PHPDoc parameter bound to null is mixed");
        assert_eq!(null_bound, vec![("T".to_string(), mixed)]);
    }

    /// A PHPDoc parameter that took over a native hint reads as that hint, not as `mixed`, when
    /// inference cannot settle it: the hint is what php-src enforces at the position.
    #[test]
    fn a_docblock_parameter_falls_back_to_the_native_hint_it_took_over() {
        let model = TypeExpr::Named(Name::unqualified("Model"));
        let hinted = TypeParam {
            native_hint: Some(crate::parser::ast::NativeHint {
                ty: model.clone(),
                params: vec![("m".to_string(), model.clone())],
                return_type: None,
                member_returns: Vec::new(),
                member_params: Vec::new(),
            }),
            ..doc_tp("T")
        };
        let object = |name: &str| PhpType::Object(name.to_string());
        let conflicting = infer_bindings(
            std::slice::from_ref(&hinted),
            &[param(t("T")), param(t("T"))],
            &[object("User"), object("Admin")],
        )
        .expect("a conflicting hinted parameter is its native hint");
        assert_eq!(conflicting, vec![("T".to_string(), model.clone())]);

        let null_bound = infer_bindings(
            std::slice::from_ref(&hinted),
            &[param(TypeExpr::Nullable(Box::new(t("T"))))],
            &[PhpType::Void],
        )
        .expect("a hinted parameter bound to null is its native hint");
        assert_eq!(null_bound, vec![("T".to_string(), model)]);
    }

    /// A native parameter beside a PHPDoc one keeps its own error: only the PHPDoc half erases.
    #[test]
    fn a_native_parameter_beside_a_docblock_one_still_reports() {
        let err = infer_bindings(
            &[doc_tp("T"), tp("U")],
            &[param(TypeExpr::Int)],
            &[PhpType::Int],
        )
        .expect_err("nothing determines the native U");
        assert_eq!(err, InferError::Unconstrained("U".to_string()));
    }

    /// A type with no source spelling makes the call site decline rather than invent one.
    #[test]
    fn an_unspellable_argument_type_is_reported() {
        let err = infer_bindings(
            &[tp("T")],
            &[param(t("T"))],
            &[PhpType::Pointer(None)],
        )
        .expect_err("ptr has no generic spelling");
        assert!(matches!(err, InferError::Unspellable { .. }));
    }

    /// A default is what an unconstrained parameter falls back to, instead of erroring.
    #[test]
    fn an_unconstrained_parameter_falls_back_to_its_default() {
        let declared = TypeParam {
            name: "K".to_string(),
            bound: None,
            default: Some(TypeExpr::Str),
            variance: Variance::Invariant,
            from_docblock: false,
            native_hint: None,
        };
        let bindings = infer_bindings(&[declared], &[param(TypeExpr::Int)], &[PhpType::Int])
            .expect("the default determines K");
        assert_eq!(bindings, vec![("K".to_string(), TypeExpr::Str)]);
    }

    /// An inferred argument still wins over the default.
    #[test]
    fn inference_beats_the_default() {
        let declared = TypeParam {
            name: "T".to_string(),
            bound: None,
            default: Some(TypeExpr::Str),
            variance: Variance::Invariant,
            from_docblock: false,
            native_hint: None,
        };
        let bindings = infer_bindings(&[declared], &[param(t("T"))], &[PhpType::Int])
            .expect("T is constrained by the argument");
        assert_eq!(bindings, vec![("T".to_string(), TypeExpr::Int)]);
    }

    /// Includes concrete arguments in readable instantiation names.
    #[test]
    fn instantiated_names_are_distinct_and_readable() {
        let int = instantiated_name("identity", &[("T".to_string(), TypeExpr::Int)]);
        let string = instantiated_name("identity", &[("T".to_string(), TypeExpr::Str)]);
        assert_eq!(int, "identity<int>");
        assert_eq!(string, "identity<string>");
        assert_ne!(int, string);
    }

    /// Preserves distinct instantiations through assembly symbol mangling.
    #[test]
    fn instantiated_names_mangle_to_distinct_symbols() {
        let int = crate::names::mangle_fqn(&instantiated_name(
            "identity",
            &[("T".to_string(), TypeExpr::Int)],
        ));
        let string = crate::names::mangle_fqn(&instantiated_name(
            "identity",
            &[("T".to_string(), TypeExpr::Str)],
        ));
        assert_ne!(int, string);
        assert!(int.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    }

    /// Substitutes parameters in every nested type expression position.
    #[test]
    fn substitution_rewrites_every_position() {
        let bindings = vec![("T".to_string(), TypeExpr::Int)];
        assert_eq!(t("T").substitute_type_params(&bindings), TypeExpr::Int);
        assert_eq!(
            TypeExpr::Array(Box::new(t("T"))).substitute_type_params(&bindings),
            TypeExpr::Array(Box::new(TypeExpr::Int))
        );
        assert_eq!(
            TypeExpr::Nullable(Box::new(t("T"))).substitute_type_params(&bindings),
            TypeExpr::Nullable(Box::new(TypeExpr::Int))
        );
        // A name that is not a type parameter survives untouched.
        assert_eq!(t("Foo").substitute_type_params(&bindings), t("Foo"));
    }

    /// Decodes one name without the memo, so a test can compare a cached answer to a fresh one.
    fn decode_ignoring_memo(name: &str) -> Option<TypeExpr> {
        if !name.contains('<') {
            return None;
        }
        decode_instantiated_type(name)
    }

    /// Number of names the per-thread memo holds, so a test can prove a hit did not re-decode.
    fn memo_len() -> usize {
        super::DECODED_INSTANTIATIONS.with(|cache| cache.borrow().len())
    }

    /// The memo answers exactly what a fresh decode would, for every shape a name can take.
    ///
    /// A cache that returned the wrong entry, or a stale one, would bind a type parameter to the
    /// wrong argument while every other test still passed. Comparing the cached path against the
    /// uncached one over scalar, nested, function-style and malformed names is what pins it.
    #[test]
    fn instantiated_type_memo_matches_a_fresh_decode() {
        let names = [
            "Box<int>",
            "Box<string>",
            "Box<Box<int>>",
            "array<string, int>",
            "identity<string>",
            "not_a_type_without_angles",
            "Box<int",
            "Box<>",
        ];
        for name in names {
            let first = instantiated_type(name);
            let second = instantiated_type(name);
            let fresh = decode_ignoring_memo(name);
            assert_eq!(first, fresh, "first decode diverged for {name:?}");
            assert_eq!(second, fresh, "cached decode diverged for {name:?}");
        }
    }

    /// A repeated decode is served from the memo, and a new name is added to it.
    ///
    /// The assertion is on the memo's length: a second decode of the same name must not grow it,
    /// and a new name must. Without that, the "optimization" could silently stop working while the
    /// correctness test above still passed.
    #[test]
    fn instantiated_type_memoizes_repeated_decodes() {
        let first_name = "MemoProbe<int>";
        let second_name = "MemoProbe<string>";
        // A unique pair keeps the deltas independent of whatever else this test thread decoded.
        let before = memo_len();
        let _ = instantiated_type(first_name);
        let after_first = memo_len();
        assert_eq!(after_first, before + 1, "a new name must be memoized");
        let _ = instantiated_type(first_name);
        assert_eq!(memo_len(), after_first, "a repeated decode must not re-insert");
        let _ = instantiated_type(second_name);
        assert_eq!(memo_len(), after_first + 1, "a distinct name is a distinct entry");
        // The first name still decodes to its own type after a second entry was added: the memo is
        // keyed by name, not by insertion order.
        assert_eq!(
            instantiated_type(first_name),
            decode_ignoring_memo(first_name)
        );
    }

    /// A typed clone of an untyped parameter does not check the whole program again: the round
    /// that asked for it already checked it (two extra full checks on the Symfony Demo).
    #[test]
    fn promotable_clones_do_not_cost_another_check() {
        let source = r#"<?php
function shift_into($p, $k) {
    $n = count($p);
    for ($i = 0; $i < $n; $i++) { $j = $i + $k; $p[$j] = $p[$i]; }
    return $p;
}
function run(int $n) {
    $a = [1, 2, 3];
    for ($i = 0; $i < 2; $i++) { $j = $i + 1; $a[$j] = $a[$i]; }
    $b = shift_into($a, $n);
    return count($b);
}
echo run(1);
"#;
        let tokens = crate::lexer::tokenize(source).expect("tokens");
        let program = crate::parser::parse(&tokens).expect("program");
        let program = crate::name_resolver::resolve(program).expect("resolved names");
        let mut checks = 0;
        let (program, result) = crate::generics::monomorphize(program, |program, context| {
            checks += 1;
            crate::types::check_with_options_and_bounds(program, Default::default(), context)
        })
        .unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(result.requested_promotable_clones.len(), 1, "the clone must be requested");
        let clone = &result.requested_promotable_clones[0].clone;
        assert!(
            program.iter().any(|stmt| matches!(&stmt.kind,
                crate::parser::ast::StmtKind::FunctionDecl { name, .. } if name == clone)),
            "the clone must be spliced"
        );
        assert!(result.functions.contains_key(clone), "the clone must be typed");
        assert_eq!(checks, 1, "a clone must not check the program again");
    }
    /// A method whose type parameters all come from PHPDoc is not instantiated: several such
    /// methods called at several types cost the one check, spawn no method copy, and every call
    /// is still typed by its own binding (php never reads the annotation, so the method stays
    /// one body under its written name).
    #[test]
    fn phpdoc_method_templates_cost_one_check() {
        let source = r#"<?php
class Foo { public function hi(): string { return "foo"; } }
class Bar { public function hi(): string { return "bar"; } }
class Reg {
    /**
     * @template T of object
     * @param class-string<T> $c
     * @return T
     */
    public function get(string $c) { return new $c(); }
    /**
     * @template T
     * @param T $x
     * @return T
     */
    public function id($x) { return $x; }
    /**
     * @template T
     * @param array<T> $xs
     * @return T
     */
    public function first(array $xs) { return $xs[0]; }
    /**
     * @template T of object
     * @param class-string<T> $c
     * @return T
     */
    public static function make(string $c): object { return new $c(); }
}
function run(Reg $r, int $n, string $s, float $f) {
    echo $r->get(Foo::class)->hi(), $r->get(Bar::class)->hi();
    echo $r->id($n) + 1, strlen($r->id($s)), $r->id($f) * 2;
    echo $r->first([1, 2, 3]) * 2, Reg::make(Foo::class)->hi();
}
run(new Reg(), 1, "a", 1.5);
"#;
        let tokens = crate::lexer::tokenize(source).expect("tokens");
        let program = crate::parser::parse(&tokens).expect("program");
        let program = crate::docblock::apply(program, source);
        let program = crate::name_resolver::resolve(program).expect("resolved names");
        let mut checks = 0;
        let (program, result) = crate::generics::monomorphize(program, |program, context| {
            checks += 1;
            crate::types::check_with_options_and_bounds(program, Default::default(), context)
        })
        .unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(checks, 1, "PHPDoc method templates must not cost another check");
        assert!(result.requested_method_instantiations.is_empty());
        let methods: Vec<String> = program
            .iter()
            .filter_map(|stmt| match &stmt.kind {
                crate::parser::ast::StmtKind::ClassDecl { name, methods, .. } if name == "Reg" => {
                    Some(methods.iter().map(|method| method.name.clone()).collect())
                }
                _ => None,
            })
            .next()
            .expect("class Reg");
        assert_eq!(methods, ["get", "id", "first", "make"], "only the written methods remain");
        // `return new $c();` called with `Foo::class` is a `Foo`, whatever the annotation says;
        // `return $x;` is its argument: an int or float is the value itself, a string variable keeps
        // its call and is read back from the box. `first` returns `$xs[0]`,
        // which proves nothing, so its call keeps the native type.
        let mut retyped: Vec<String> =
            result.doc_return_sites.values().map(|ty| format!("{ty:?}")).collect();
        retyped.sort();
        retyped.dedup();
        assert_eq!(
            retyped,
            ["Object(\"Bar\")".to_string(), "Object(\"Foo\")".to_string(), "Str".to_string()],
            "a string variable keeps its call (the box holds it exactly) and is read back"
        );
        let mut inlined: Vec<String> =
            result.doc_inline_sites.values().map(|ty| format!("{ty:?}")).collect();
        inlined.sort();
        inlined.dedup();
        assert_eq!(inlined, ["Float".to_string(), "Int".to_string()]);
    }
}
