//! Purpose:
//! Coverage for the eval demand that sizes the eval-only builtin surfaces: literal fragments
//! lower exactly the Reflection and DateTime bodies they name, runtime-sourced evals lower all.
//!
//! Called from:
//! - `crate::ir_lower::tests` through Rust's test harness.
//!
//! Key details:
//! - Every fixture here needs the magician bridge (a class declaration or a `throw` inside the
//!   fragment keeps the EIR AOT planner out), so the demand, not the planner, decides the surface.

use std::collections::HashSet;

use super::lower_source;
use crate::ir_lower::program::{eval_demand, EvalDemand};

/// An eval-only method is dispatched from a native Mixed frame with no native candidate.
#[test]
fn eval_only_method_from_context_free_mixed_frame_on_all_targets() {
    let source = r#"<?php
function callEvalOnlyMixed(mixed $object): mixed { return $object->evalOnlyRoundtrip(); }
eval('class EvalOnlyMixedReceiver { public function evalOnlyRoundtrip(): string { return "ok"; } }
echo callEvalOnlyMixed(new EvalOnlyMixedReceiver());');
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
            std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        let body = assembly.split_once("@fn name=callEvalOnlyMixed symbol=").unwrap().1
            .split_once("@endfn name=callEvalOnlyMixed").unwrap().0;
        let owner = body.find("__elephc_eval_object_context").expect("borrow the eval object's owner");
        let call = body.find("__elephc_eval_method_call").expect("dispatch the eval-only method");
        assert!(owner < call, "{target}: resolve object identity before entering its method");
    }
}

/// Collects the lowered class method names of a module.
fn lowered_methods(module: &crate::ir::Module) -> HashSet<String> {
    module
        .class_methods
        .iter()
        .map(|function| function.name.clone())
        .collect()
}

/// A literal fragment that names nothing date- or reflection-shaped lowers neither surface.
#[test]
fn literal_eval_without_date_or_reflection_names_lowers_neither_surface() {
    let module = lower_source(
        "<?php eval('class EvalDemandPlain { public int $n = 1; } echo (new EvalDemandPlain())->n;');",
    );
    assert!(module.required_runtime_features.eval_bridge);
    let EvalDemand::Names(names) = eval_demand(&module) else {
        panic!("a literal fragment must produce a named demand");
    };
    assert!(names.classes.contains("evaldemandplain"));
    let lowered = lowered_methods(&module);
    assert!(!lowered.contains("DateTime::createFromFormat"), "{lowered:?}");
    assert!(!lowered.contains("ReflectionClass::getName"), "{lowered:?}");
    assert!(!lowered.contains("ArrayObject::getArrayCopy"), "{lowered:?}");
}

/// Naming a date alias function inside the fragment lowers the DateTime alias surface.
#[test]
fn literal_eval_naming_a_date_function_lowers_the_date_surface() {
    let module = lower_source(
        "<?php eval('class EvalDemandDates {} echo date_create(\"2024-01-01\")->format(\"Y\");');",
    );
    let lowered = lowered_methods(&module);
    assert!(lowered.contains("DateTime::createFromFormat"), "{lowered:?}");
    assert!(!lowered.contains("ReflectionClass::getName"), "{lowered:?}");
}

/// Reflection over a named class is a dynamic lookup inline (the reachability scanner widens
/// every hazard for it), and a fragment is read exactly like inline code, so a fragment that
/// reflects demands everything and lowers the Reflection surface with the rest.
#[test]
fn literal_eval_reflecting_a_class_demands_everything_like_inline_reflection() {
    let module = lower_source(
        "<?php class EvalDemandSubject { public function run(): int { return 1; } } eval('class EvalDemandProbe {} echo (new ReflectionClass(\"EvalDemandSubject\"))->getName();');",
    );
    assert_eq!(eval_demand(&module), EvalDemand::Everything);
    let lowered = lowered_methods(&module);
    assert!(lowered.contains("ReflectionClass::getName"), "{lowered:?}");
    assert!(lowered.contains("ReflectionMethod::getName"), "{lowered:?}");
}

/// A runtime-sourced eval, or a literal with a dynamic hazard inside, demands everything.
#[test]
fn opaque_evals_demand_everything() {
    for source in [
        "<?php eval($argv[1]);",
        "<?php eval('class EvalDemandDyn {} $f = $argv[1]; $f();');",
        "<?php $d = new DateTime(\"2024-01-01\"); eval('class EvalDemandNullsafe {} $m = $argv[1]; $d?->$m(2025, 1, 1);');",
        "<?php eval('include $argv[1];');",
    ] {
        let module = lower_source(source);
        assert_eq!(eval_demand(&module), EvalDemand::Everything, "{source}");
        assert!(!module.required_runtime_features.regex,
            "{source}: opaque eval must not activate PCRE2 through unused SPL bodies");
        let lowered = lowered_methods(&module);
        assert!(lowered.contains("DateTime::createFromFormat"), "{source}");
        assert!(lowered.contains("ReflectionClass::getName"), "{source}");
        assert!(lowered.contains("ArrayObject::getArrayCopy"), "{source}");
        assert!(lowered.contains("ArrayIterator::getArrayCopy"), "{source}");
        let serializer = module.class_methods.iter().find(|method|
            method.name == "SplObjectStorage::__serialize").expect("opaque eval needs the serializer");
        // PHP's wire shape is positional (`[[object, info, ...], members]`), so the serializer
        // returns a list, not named entries.
        assert!(matches!(serializer.return_php_type,
            crate::types::PhpType::Array(_)), "{source}: serializer must return PHP's positional shape");
    }
}

/// An explicit regex capability still provides regex iterator methods to opaque eval.
#[test]
fn opaque_eval_with_static_regex_use_lowers_regex_iterator_methods() {
    let module = lower_source("<?php preg_match('/x/', 'x'); eval($argv[1]);");
    assert!(module.required_runtime_features.regex);
    assert!(lowered_methods(&module).contains("RegexIterator::accept"));
}

/// Methods invoked only by a bridge fragment still need their native SPL implementation.
#[test]
fn literal_eval_calling_spl_method_on_outer_object_lowers_native_body() {
    let module = lower_source(
        "<?php $bag = new ArrayObject([1]); eval('class EvalDemandSpl {} echo json_encode($bag->getArrayCopy());');",
    );
    let EvalDemand::Names(names) = eval_demand(&module) else {
        panic!("a literal fragment must produce a named demand");
    };
    assert!(names.wildcard_methods.contains("getarraycopy"));
    let lowered = lowered_methods(&module);
    assert!(lowered.contains("ArrayObject::getArrayCopy"), "{lowered:?}");
    assert!(lowered.contains("ArrayIterator::getArrayCopy"), "{lowered:?}");
}

/// A fragment calling a date method on an object the outer program built lowers that method
/// through the alias surface, while the same call in a program without any date object does not.
#[test]
fn literal_eval_calling_a_date_method_on_an_outer_object_lowers_the_date_surface() {
    let module = lower_source(
        "<?php $d = new DateTime(\"2024-01-01\"); eval('class EvalDemandOuterDate {} $d->setDate(2025, 1, 1); echo $d->format(\"Y-m-d\");');",
    );
    let EvalDemand::Names(names) = eval_demand(&module) else {
        panic!("a literal fragment must produce a named demand");
    };
    assert!(names.wildcard_methods.contains("setdate"));
    let lowered = lowered_methods(&module);
    assert!(lowered.contains("DateTime::setDate"), "{lowered:?}");
    let module = lower_source(
        "<?php eval('class EvalDemandNoDate { public function setDate(int $y): int { return $y; } } echo (new EvalDemandNoDate())->setDate(1);');",
    );
    let lowered = lowered_methods(&module);
    assert!(!lowered.contains("DateTime::setDate"), "{lowered:?}");
}

/// A program without eval has no demand and lowers no eval-only surface.
#[test]
fn programs_without_eval_have_no_demand() {
    let module = lower_source("<?php echo strlen(\"abc\");");
    assert_eq!(eval_demand(&module), EvalDemand::None);
    assert!(!module.required_runtime_features.eval_bridge);
}

/// A resolved eval callable keeps literal source and named demand on every supported target.
#[test]
fn known_callable_literal_eval_keeps_named_demand_on_all_targets() {
    let source = r#"<?php
$prefix = 'ev'; $invoke = $prefix . 'al';
$invoke('class KnownEvalDemand { public int $n = 3; } echo (new KnownEvalDemand())->n;');
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let EvalDemand::Names(names) = eval_demand(&module) else {
            panic!("{target}: a known callable with literal source must retain named demand");
        };
        assert!(names.classes.contains("knownevaldemand"), "{target}");
        assert!(module.functions.iter().flat_map(|function| &function.instructions)
            .any(|inst| inst.op == crate::ir::Op::EvalLiteralCall), "{target}");
        let lowered = lowered_methods(&module);
        assert!(!lowered.contains("DateTime::createFromFormat"), "{target}");
        assert!(!lowered.contains("ReflectionClass::getName"), "{target}");
    }
}

/// A computed existence probe inside a literal fragment widens the demand to the full surface,
/// matching the runtime catalog the interpreter resolves names against, while literal probes
/// stay narrowed to the names they spell.
#[test]
fn literal_eval_computed_probes_widen_while_literal_probes_stay_narrow() {
    for probe in [
        "class_exists($name)",
        "function_exists($probe)",
        "method_exists($name, $probe)",
        "get_class_methods($name)",
    ] {
        let source = format!(
            "<?php $name = $argv[1]; $probe = $argv[2]; eval('class EvalDemandProbe {{}} echo ({{probe}}) ? \"y\" : \"n\";');"
        );
        let source = source.replace("{probe}", probe);
        let module = lower_source(&source);
        assert_eq!(
            eval_demand(&module),
            EvalDemand::Everything,
            "{probe} inside a literal fragment must widen the eval surface"
        );
    }
    let module = lower_source(
        "<?php eval('class EvalDemandLiteralProbe {} echo class_exists(\"DateTime\") ? \"y\" : \"n\";');",
    );
    let EvalDemand::Names(names) = eval_demand(&module) else {
        panic!("a literal probe must keep a named demand");
    };
    assert!(names.wildcard_methods.is_empty());
    assert!(names.classes.contains("datetime"), "{names:?}");
    let lowered = lowered_methods(&module);
    assert!(lowered.contains("DateTime::createFromFormat"), "{lowered:?}");
}

/// Literal existence, method, reflection and callable probes inside bridge-run fragments
/// contribute their exact named targets to the eval demand, so each probed surface is lowered.
#[test]
fn literal_eval_literal_probes_name_every_declaration_only_target() {
    let date_class_probe = lower_source(
        "<?php eval('class EvalDemandProbeDateClass {} echo class_exists(\"DateTime\") ? \"y\" : \"n\";');",
    );
    let EvalDemand::Names(names) = eval_demand(&date_class_probe) else {
        panic!("literal class probe must keep a named demand");
    };
    assert!(names.classes.contains("datetime"), "{names:?}");
    assert!(
        lowered_methods(&date_class_probe).contains("DateTime::createFromFormat"),
        "class_exists(DateTime) must lower the date surface"
    );

    for source in [
        "<?php eval('class EvalDemandProbeDateFn {} echo function_exists(\"date_create\") ? \"y\" : \"n\";');",
        "<?php eval('class EvalDemandProbeCallableFn {} echo is_callable(\"date_create\") ? \"y\" : \"n\";');",
    ] {
        let module = lower_source(source);
        let EvalDemand::Names(names) = eval_demand(&module) else {
            panic!("literal function probe must keep a named demand: {source}");
        };
        assert!(names.functions.contains("date_create"), "{source}: {names:?}");
        assert!(
            lowered_methods(&module).contains("DateTime::createFromFormat"),
            "{source}: function probe must lower the date surface"
        );
    }

    for source in [
        "<?php eval('class EvalDemandProbeDateMethod {} echo method_exists(\"DateTime\", \"setDate\") ? \"y\" : \"n\";');",
        "<?php eval('class EvalDemandProbeDateVars {} echo get_class_vars(\"DateTime\") ? \"y\" : \"n\";');",
        "<?php eval('class EvalDemandProbeDateCallable {} echo is_callable(\"DateTime::setDate\") ? \"y\" : \"n\";');",
    ] {
        let module = lower_source(source);
        let EvalDemand::Names(names) = eval_demand(&module) else {
            panic!("literal method/class probe must keep a named demand: {source}");
        };
        assert!(names.classes.contains("datetime"), "{source}: {names:?}");
        assert!(
            lowered_methods(&module).contains("DateTime::setDate"),
            "{source}: class probe must lower the date surface"
        );
    }

    let reflection = lower_source(
        "<?php eval('class EvalDemandProbeReflection {} echo class_exists(\"ReflectionClass\") ? \"y\" : \"n\";');",
    );
    let EvalDemand::Names(names) = eval_demand(&reflection) else {
        panic!("literal reflection probe must keep a named demand");
    };
    assert!(names.classes.contains("reflectionclass"), "{names:?}");
    assert!(
        lowered_methods(&reflection).contains("ReflectionClass::getName"),
        "class_exists(ReflectionClass) must lower the reflection surface"
    );
}

/// A known eval target still demands the full catalog when its source is runtime-sourced.
#[test]
fn known_callable_runtime_eval_keeps_opaque_demand() {
    let module = lower_source("<?php $prefix = 'ev'; $invoke = $prefix . 'al'; $invoke($argv[1]);");
    assert_eq!(eval_demand(&module), EvalDemand::Everything);
    assert!(module.functions.iter().flat_map(|function| &function.instructions)
        .any(|inst| inst.op == crate::ir::Op::LanguageConstructCall));
}
