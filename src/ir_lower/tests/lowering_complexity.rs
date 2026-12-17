//! Purpose:
//! Pins the cost of lowering passes that scale with the build without the interpreter to the program size, so a
//! return to a quadratic walk fails a test instead of only slowing a framework build.
//!
//! Called from:
//! - `crate::ir_lower::tests` through the Rust test harness.
//!
//! Key details:
//! - Counts work items with test-only counters rather than timing anything, so the bound is
//!   deterministic on any machine and under any load.

use super::lower_source;

/// `class C{i} extends Base { __construct(int $a = 1) }` for `count` classes, plus a dynamic
/// `new $c()` that makes lowering build one padding thunk per class (each thunk calls its own
/// class's constructor) and one interface-typed call site per class.
fn many_padded_constructors(count: usize) -> String {
    let mut source = String::from(
        "<?php\ninterface Runs { public function run(int $n): int; }\nabstract class Base implements Runs {}\n",
    );
    for index in 0..count {
        source.push_str(&format!(
            "final class C{index} extends Base {{\n    public function __construct(public int $a = 1) {{}}\n    public function run(int $n, int $extra = 0): int {{ return $n + $this->a + $extra; }}\n}}\nfunction call{index}(Runs $r): int {{ return $r->run({index}); }}\n"
        ));
    }
    source.push_str("$c = 'C' . ($argc - 1);\n$o = new $c();\necho call0($o), \"\\n\";\n");
    source
}

/// Candidates examined by `wider_override_classes` while lowering `source`.
fn wider_override_candidates(source: &str) -> u64 {
    crate::ir_lower::expr::WIDER_OVERRIDE_CANDIDATES.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::ir_lower::expr::WIDER_OVERRIDE_CANDIDATES.with(|count| count.get())
}

/// Every padding thunk calls its own class's constructor, and nearly every class declares one.
/// Walking every declarer per call made lowering quadratic in the class count (a third of
/// lowering the Symfony app); the examined candidates must stay linear in it.
#[test]
fn wider_override_dispatch_examines_a_linear_number_of_candidates() {
    let small = wider_override_candidates(&many_padded_constructors(40));
    let large = wider_override_candidates(&many_padded_constructors(160));
    assert!(small > 0, "the fixture no longer reaches the wider-override dispatch");
    // Four times the classes: linear work grows about fourfold, quadratic work sixteenfold.
    assert!(
        large <= small * 6,
        "wider-override candidates grew superlinearly: {small} for 40 classes, {large} for 160"
    );
}

/// `function f{i}(mixed $a)` comparing its untyped parameter `count` times: every comparison is
/// a numeric-domain question codegen answers on the fallback proof.
fn many_mixed_comparisons(count: usize) -> String {
    let mut body = String::new();
    for index in 0..count {
        body.push_str(&format!("    if ($a < {index}) {{ $n++; }}\n"));
    }
    format!("<?php\nfunction f($a) {{\n    $n = 0;\n{body}    return $n;\n}}\necho f($argc), \"\\n\";\n")
}

/// (numeric fallback questions, numeric proofs built) while generating code for `source`.
fn numeric_fallback_work(source: &str) -> (u64, usize) {
    let module = lower_source(source);
    crate::codegen::NUMERIC_FALLBACK_QUERIES.with(|count| count.set(0));
    let before = crate::ir_passes::numeric_domain::proof_builds_for_tests();
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    let builds = crate::ir_passes::numeric_domain::proof_builds_for_tests() - before;
    (crate::codegen::NUMERIC_FALLBACK_QUERIES.with(|count| count.get()), builds)
}

/// Codegen answers the numeric questions its frame proof left open on one proof per body:
/// building a fresh proof per comparison rescanned the function each time, quadratic in its
/// size. Sixteen times the comparisons must build the same number of proofs.
#[test]
fn codegen_numeric_fallback_builds_one_proof_per_body() {
    // The compiled exception and runtime prelude bodies every program carries ask a fixed number of
    // numeric questions of their own (12 of the 16 at four comparisons, since the merge brought
    // main's richer `ErrorException` / trace prelude). They are the same for every fixture, so
    // the scaling is measured on what the comparisons add over the empty fixture.
    let (base_queries, _) = numeric_fallback_work(&many_mixed_comparisons(0));
    let (small_total, small_builds) = numeric_fallback_work(&many_mixed_comparisons(4));
    let (large_total, large_builds) = numeric_fallback_work(&many_mixed_comparisons(64));
    let (small_queries, large_queries) = (small_total - base_queries, large_total - base_queries);
    assert!(small_queries > 0, "the fixture no longer reaches the codegen numeric fallback");
    assert!(large_queries >= small_queries * 8, "{small_queries} vs {large_queries} questions");
    assert_eq!(small_builds, large_builds, "proofs grew with the comparisons: {small_builds} vs {large_builds}");
}

/// One body with `count` untyped (`Mixed`) locals, each released when the body returns.
fn many_mixed_locals(count: usize) -> String {
    let mut body = String::new();
    for index in 0..count {
        body.push_str(&format!("    $v{index} = $a[{index}] ?? {index};\n    $n += is_int($v{index}) ? 1 : 0;\n"));
    }
    format!("<?php\nfunction f(array $a) {{\n    $n = 0;\n{body}    return $n;\n}}\necho f([$argc]), \"\\n\";\n")
}

/// Instructions scanned for a slot's stores while generating code for `source`.
fn local_store_scanned_instructions(source: &str) -> u64 {
    let module = lower_source(source);
    crate::codegen::LOCAL_STORE_SCANNED_INSTRUCTIONS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    crate::codegen::LOCAL_STORE_SCANNED_INSTRUCTIONS.with(|count| count.get())
}

/// Each release of a `Mixed` local scanned the WHOLE body for the slot's stores: locals times
/// instructions, the top codegen frame of the Symfony Demo build. The scan must stay linear.
#[test]
fn mixed_local_release_scans_the_body_once() {
    let small = local_store_scanned_instructions(&many_mixed_locals(40));
    let large = local_store_scanned_instructions(&many_mixed_locals(160));
    assert!(small > 0, "the fixture no longer reaches the mixed local release scan");
    assert!(
        large <= small * 6,
        "the store scan grew superlinearly: {small} instructions for 40 locals, {large} for 160"
    );
}

/// A generator yielding `count` keyed pairs whose keys are untyped (`Mixed`) values.
fn many_keyed_yields(count: usize) -> String {
    let mut body = String::new();
    for index in 0..count {
        body.push_str(&format!("    yield $k . '{index}' => $index + {index};\n"));
    }
    format!(
        "<?php\nfunction g($k) {{\n    $index = 0;\n{body}}}\nforeach (g($argv[0]) as $key => $value) {{ echo $key, '=', $value, \"\\n\"; }}\n"
    )
}

/// Whole-body use countings made while generating code for `source`.
fn codegen_use_countings(source: &str) -> u64 {
    let module = lower_source(source);
    crate::ir::VALUE_USE_COUNTINGS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    crate::ir::VALUE_USE_COUNTINGS.with(|count| count.get())
}

/// Codegen counts a body's value uses once: each keyed `yield` asked whether its key box is
/// single-use and recounted the whole body to answer, quadratic in the generator's size.
#[test]
fn codegen_counts_value_uses_once_per_body() {
    let small = codegen_use_countings(&many_keyed_yields(4));
    let large = codegen_use_countings(&many_keyed_yields(64));
    assert_eq!(small, large, "use countings grew with the yields: {small} for 4, {large} for 64");
}

/// `count` statements of untyped (`Mixed`) division, modulo, comparison and `switch`: each one
/// asks whether some declared class has internal operator handlers.
fn many_mixed_operators(count: usize) -> String {
    let mut body = String::new();
    for index in 0..count {
        body.push_str(&format!(
            "    $n += $a / ($b + {index}); $n += $a % ($b + {index}); if ($a < $b) {{ $n++; }}\n    switch ($a) {{ case {index}: $n++; break; }}\n"
        ));
    }
    format!("<?php\nfunction f($a, $b) {{\n    $n = 0;\n{body}    return $n;\n}}\necho f($argc, $argc), \"\\n\";\n")
}

/// Whole class-table operator scans made while checking and lowering `source`.
fn operator_class_scans(source: &str) -> u64 {
    crate::types::object_operators::OPERATOR_CLASS_SCANS.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::types::object_operators::OPERATOR_CLASS_SCANS.with(|count| count.get())
}

/// "Does a declared class have operator handlers?" is answered once per program by the checker
/// and once per lowering context: asking it at every binary operator scanned every declared
/// class each time, the top lowering frame on the Symfony build. Sixteen times the operators
/// must scan the class table the same number of times.
#[test]
fn operator_class_presence_is_scanned_once_not_per_operator() {
    let small = operator_class_scans(&many_mixed_operators(4));
    let large = operator_class_scans(&many_mixed_operators(64));
    assert!(small > 0, "the fixture no longer asks whether operator classes exist");
    assert_eq!(small, large, "operator-class scans grew with the operators: {small} vs {large}");
}

/// A program without an operator class has no plan to look for: every `mixed` operand used to
/// sort the whole class table to learn that, a tenth of the lowering of a Symfony build.
#[test]
fn mixed_operands_do_not_walk_the_class_table_without_operator_classes() {
    crate::types::object_operators::OPERATOR_PLAN_WALKS.with(|walks| walks.set(0));
    let _module = lower_source(&many_mixed_operators(8));
    let walks = crate::types::object_operators::OPERATOR_PLAN_WALKS.with(|walks| walks.get());
    assert_eq!(walks, 0, "operator lowering walked the class table {walks} times");
}

/// `count` functions of untyped operators in a program that declares an operator class.
fn many_mixed_operator_bodies_with_an_operator_class(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..count {
        source.push_str(&format!(
            "function f{index}($a, $b) {{ $n = $a / ($b + {index}); if ($a < $b) {{ $n++; }} return $n + ($a == $b ? 1 : 0); }}\n"
        ));
    }
    source.push_str("$big = new BcMath\\Number('2');\necho $big, \"\\n\";\n");
    for index in 0..count {
        source.push_str(&format!("echo f{index}($argc, $argc + 1), \"\\n\";\n"));
    }
    source
}

/// A program that has an operator class (`BcMath\Number`) lists them once: every untyped
/// operator filtered and sorted the whole class table again, and every body scanned it to learn
/// whether there was one.
#[test]
fn operator_classes_are_listed_once_per_program() {
    use crate::ir_lower::expr::array_access_types::CLASS_TABLE_WALKS;
    let walks = |source: &str| {
        CLASS_TABLE_WALKS.with(|walks| walks.set(0));
        let _module = lower_source(source);
        CLASS_TABLE_WALKS.with(|walks| walks.get())
    };
    let small = walks(&many_mixed_operator_bodies_with_an_operator_class(2));
    let large = walks(&many_mixed_operator_bodies_with_an_operator_class(32));
    assert!(small > 0, "the fixture no longer lists the operator classes");
    assert_eq!(small, large, "class table walks grew with the bodies: {small} vs {large}");
}

/// `count` subclasses of a class with constant arrays, all reachable through a runtime-named
/// `ReflectionClass`.
fn many_reflected_subclasses(count: usize) -> String {
    let mut source = String::from(
        "<?php\nclass Base { const MAP = ['a' => 1, 'b' => [2, 3], 'c' => 'x']; const N = 5; const LIST = [1, 2, 3, 4]; }\n",
    );
    for index in 0..count {
        source.push_str(&format!("class C{index} extends Base {{ const OWN{index} = {index}; }}\n"));
    }
    source.push_str("$r = new ReflectionClass($argc > 1 ? 'C0' : 'Base');\necho count($r->getConstants()), \"\\n\";\n");
    source
}

/// Reflection constant evaluations while generating code for `source`.
fn reflection_constant_evaluations(source: &str) -> usize {
    // The class table is a build without the interpreter's: every class gets a row.
    crate::no_interpreter::set_enabled(true);
    let mut module = lower_source(source);
    module.no_interpreter = true;
    crate::codegen::CLASS_CONSTANT_EVALUATIONS.with(|count| count.set(0));
    let generated = crate::codegen::generate_user_asm_from_ir(&module, false, false);
    crate::no_interpreter::set_enabled(false);
    generated.expect("codegen");
    crate::codegen::CLASS_CONSTANT_EVALUATIONS.with(|count| count.get())
}

/// A class's constants are evaluated once for its Reflection metadata, not once per member list.
#[test]
fn reflection_constants_are_evaluated_once_per_class() {
    let small = reflection_constant_evaluations(&many_reflected_subclasses(2));
    let large = reflection_constant_evaluations(&many_reflected_subclasses(20));
    assert!(small > 0, "the fixture no longer emits Reflection constant metadata");
    // Each added subclass evaluates its own constant once; the three it inherits from `Base` were
    // evaluated with `Base`. Without the cache each one cost its own and the inherited ones twice.
    assert_eq!(large - small, 18, "{small} evaluations for 2 subclasses, {large} for 20");
}

/// Eight classes a runtime class name can construct, and `sites` one-argument `new $c(…)` sites.
fn many_dynamic_new_sites(sites: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..8 {
        source.push_str(&format!(
            "class D{index} {{ public int $v; public function __construct(int $v) {{ $this->v = $v + {index}; }} }}\n"
        ));
    }
    source.push_str("function make(string $c): int {\n    $n = 0;\n");
    for index in 0..sites {
        source.push_str(&format!("    $n += (new $c({index}))->v;\n"));
    }
    source.push_str("    return $n;\n}\necho make($argc > 1 ? 'D1' : 'D0'), \"\\n\";\n");
    source
}

/// The arity of each dynamic-new class candidate list built while generating code for `source`.
fn dynamic_new_candidate_lists_built(source: &str) -> Vec<Option<usize>> {
    // A build without the interpreter: with the eval bridge in, a site with this many classes defers them all
    // to it and builds no candidate.
    crate::no_interpreter::set_enabled(true);
    let mut module = lower_source(source);
    module.no_interpreter = true;
    crate::codegen::DYNAMIC_NEW_CANDIDATE_LISTS_BUILT.with(|lists| lists.borrow_mut().clear());
    let generated = crate::codegen::generate_user_asm_from_ir(&module, false, false);
    crate::no_interpreter::set_enabled(false);
    generated.expect("codegen");
    crate::codegen::DYNAMIC_NEW_CANDIDATE_LISTS_BUILT.with(|lists| lists.take())
}

/// What a class and an arity decide about a `new $c(…)` candidate is built once per program: every
/// site sorted the class table and rebuilt every class's candidate, a tenth of the Symfony Demo's
/// code generation. The program's own sites and the runtime's dynamic-new helpers share the lists.
#[test]
fn dynamic_new_candidates_are_built_once_per_arity() {
    for sites in [2, 24] {
        let built = dynamic_new_candidate_lists_built(&many_dynamic_new_sites(sites));
        assert!(!built.is_empty(), "the fixture no longer builds dynamic-new candidates");
        let mut arities = built.clone();
        arities.sort();
        arities.dedup();
        assert_eq!(arities.len(), built.len(), "an arity's candidates were built again: {built:?}");
    }
}

/// `count` calls of one variadic method name on an untyped receiver.
fn many_boxed_receiver_variadic_calls(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..4 {
        source.push_str(&format!(
            "class V{index} {{ public function run(int ...$xs): int {{ return array_sum($xs) + {index}; }} }}\n"
        ));
    }
    source.push_str("function f(mixed $o): int {\n    $n = 0;\n");
    for index in 0..count {
        source.push_str(&format!("    $n += $o->run({index}, 2);\n"));
    }
    source.push_str("    return $n;\n}\necho f(new V0()), f(new V3()), \"\\n\";\n");
    source
}

/// What the declarations of a method name take is collected once per program: every call on a
/// boxed receiver walked every class to learn whether some declaration is variadic or takes a
/// reference.
#[test]
fn boxed_receiver_calls_read_each_method_shape_once() {
    use crate::ir_lower::expr::array_access_types::CLASS_TABLE_WALKS;
    let walks = |source: &str| {
        CLASS_TABLE_WALKS.with(|walks| walks.set(0));
        let _module = lower_source(source);
        CLASS_TABLE_WALKS.with(|walks| walks.get())
    };
    let small = walks(&many_boxed_receiver_variadic_calls(2));
    let large = walks(&many_boxed_receiver_variadic_calls(40));
    assert!(small > 0, "the fixture no longer asks for a method shape");
    assert_eq!(small, large, "class table walks grew with the calls: {small} vs {large}");
}

/// `count` classes, each writing a runtime-named property on `$this`: every class is a receiver
/// family the dynamic-storage pass resolves.
fn many_runtime_named_writers(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..count {
        source.push_str(&format!(
            "class W{index} {{ public function set(string $name): void {{ $this->$name = {index}; }} }}\n"
        ));
    }
    source.push_str("(new W0())->set('p' . $argc);\necho \"ok\\n\";\n");
    source
}

/// `is_subclass_of` questions asked while checking and lowering `source`.
fn subclass_queries(source: &str) -> u64 {
    crate::types::checker::SUBCLASS_QUERIES.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::types::checker::SUBCLASS_QUERIES.with(|count| count.get())
}

/// Each receiver class's family (the class and its subclasses) comes from a children index
/// built once, not from asking `is_subclass_of` of every class per receiver, which was
/// quadratic in the class count and the top checker frame on Symfony.
#[test]
fn receiver_families_do_not_ask_every_class_per_receiver() {
    let small = subclass_queries(&many_runtime_named_writers(40));
    let large = subclass_queries(&many_runtime_named_writers(160));
    // Four times the classes: linear work grows about fourfold, quadratic work sixteenfold.
    assert!(large <= small * 6 + 64, "subclass questions grew superlinearly: {small} for 40, {large} for 160");
}

/// One function with `count` runtime callable-array calls, plus classes they may reach.
fn many_callable_array_sites(count: usize) -> String {
    let mut body = String::new();
    for index in 0..count {
        body.push_str(&format!("    $n += call_user_func([$o, $m], {index});\n"));
    }
    format!(
        "<?php\nclass P {{ public function a(int $x): int {{ return $x; }} public function b(int $x): int {{ return $x + 1; }} }}\n\
         class Q {{ public function a(int $x): int {{ return $x * 2; }} }}\n\
         function f($o, $m) {{\n    $n = 0;\n{body}    return $n;\n}}\n\
         echo f($argc > 1 ? new P() : new Q(), $argc > 2 ? 'b' : 'a'), \"\\n\";\n"
    )
}

/// Callable-array instance candidate lists built while generating code for `source`.
fn instance_target_builds(source: &str) -> u64 {
    let module = lower_source(source);
    crate::codegen::INSTANCE_TARGET_BUILDS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    crate::codegen::INSTANCE_TARGET_BUILDS.with(|count| count.get())
}

/// Every runtime callable-array site of one class scope shares that scope's candidate list:
/// rebuilding it per site walked and recloned every emitted instance method each time.
#[test]
fn callable_array_sites_share_one_candidate_list_per_scope() {
    let small = instance_target_builds(&many_callable_array_sites(4));
    let large = instance_target_builds(&many_callable_array_sites(64));
    assert!(small > 0, "the fixture no longer reaches runtime callable-array dispatch");
    assert_eq!(small, large, "candidate lists grew with the sites: {small} vs {large}");
}

/// `count` classes whose method each makes a runtime callable-array call (one class scope per
/// class), plus public static methods enough for the static tables and a protected one.
fn many_callable_array_scopes(count: usize) -> String {
    let mut source = String::from("<?php\nclass S {\n");
    for index in 0..12 {
        source.push_str(&format!("    public static function s{index}(int $x): int {{ return $x + {index}; }}\n"));
    }
    source.push_str("    protected static function hidden(int $x): int { return -$x; }\n}\n");
    let mut calls = String::new();
    for index in 0..count {
        source.push_str(&format!(
            "class C{index} extends S {{ public function run($o, $m): int {{ return call_user_func([$o, $m], {index}); }} }}\n"
        ));
        calls.push_str(&format!("$n += (new C{index}())->run($argc > 1 ? new C0() : 'S', $argc > 2 ? 's1' : 's0');\n"));
    }
    format!("{source}$n = 0;\n{calls}echo $n, \"\\n\";\n")
}

/// (static lookup tables built, non-public static scans) while generating code for `source`.
fn static_table_work(source: &str) -> (u64, u64) {
    let module = lower_source(source);
    crate::codegen::STATIC_TABLE_BUILDS.with(|count| count.set(0));
    crate::codegen::NON_PUBLIC_STATIC_SCANS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    (
        crate::codegen::STATIC_TABLE_BUILDS.with(|count| count.get()),
        crate::codegen::NON_PUBLIC_STATIC_SCANS.with(|count| count.get()),
    )
}

/// The callable-array search body of each class scope shares the public static tables and the
/// module's non-public static list: each body rebuilt both tables from the same public cases
/// and re-sorted every class's static methods, 788 bodies on the Symfony demo console.
#[test]
fn callable_array_scopes_share_the_public_static_tables() {
    let (small_tables, small_scans) = static_table_work(&many_callable_array_scopes(4));
    let (large_tables, large_scans) = static_table_work(&many_callable_array_scopes(32));
    assert!(small_tables > 0, "the fixture no longer reaches the static lookup tables");
    assert_eq!(small_tables, large_tables, "static tables grew with the scopes: {small_tables} vs {large_tables}");
    assert!(small_scans <= 1 && large_scans <= 1, "non-public statics rescanned: {small_scans}, {large_scans}");
}

/// A scope `A` whose private method its subclass `B` shadows, making a runtime callable-array
/// call, beside `count` unrelated classes with public methods.
fn shadowing_scope_beside(count: usize) -> String {
    let mut source = String::from(
        "<?php\nclass A {\n    private function m(int $x): int { return $x; }\n    public function run($o, $n): int { return call_user_func([$o, $n], 1); }\n}\nclass B extends A {}\n",
    );
    for index in 0..count {
        source.push_str(&format!(
            "class U{index} {{ public function f(int $x): int {{ return $x + {index}; }} public function g(int $x): int {{ return $x; }} }}\n"
        ));
    }
    source.push_str("echo (new A())->run(new B(), $argc > 1 ? 'm' : 'run'), \"\\n\";\n");
    source
}

/// Targets compared against the scope's shadowed private methods during code generation.
fn shadow_pair_checks(source: &str) -> u64 {
    let module = lower_source(source);
    crate::codegen::SHADOW_PAIR_CHECKS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    crate::codegen::SHADOW_PAIR_CHECKS.with(|count| count.get())
}

/// A scope's private shadowing is checked only against targets of the shadowing classes: every
/// target of the program was compared, allocating both of its names each time (1 400 samples of
/// a sampled one-core Symfony demo console build).
#[test]
fn shadowed_private_methods_are_checked_against_their_classes_only() {
    let small = shadow_pair_checks(&shadowing_scope_beside(4));
    let large = shadow_pair_checks(&shadowing_scope_beside(32));
    assert!(small > 0, "the fixture no longer shadows a private method");
    assert_eq!(small, large, "shadow checks grew with unrelated classes: {small} vs {large}");
}

/// `count` classes under an interface pair, each with properties typed by its own class, an
/// interface its parent implements through an interface parent, and that parent; a dynamic
/// property write reaches every one of those typed slots with a runtime-shaped value.
fn many_object_typed_slots(count: usize) -> String {
    let mut source = String::from(
        "<?php\ninterface Shape {}\ninterface Round extends Shape {}\nclass Base implements Round {}\n",
    );
    for index in 0..count {
        source.push_str(&format!(
            "class K{index} extends Base {{ public ?K{index} $p = null; public ?Shape $s = null; public ?Base $b = null; }}\n"
        ));
    }
    source.push_str(
        "function w(object $o, string $n, mixed $v): void { $o->$n = $v; }\nw(new K0(), $argv[1] ?? 'p', null);\necho \"ok\\n\";\n",
    );
    source
}

/// Builds of the is-a index while generating code for `source`.
fn is_a_index_builds(source: &str) -> usize {
    let module = lower_source(source);
    crate::codegen::IS_A_INDEX_BUILDS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    crate::codegen::IS_A_INDEX_BUILDS.with(|count| count.get())
}

/// The classes satisfying a declared object type come from one index of the program, built
/// once, where each declared list asked every class of the program again. Under `cfg(test)`
/// every answer is also checked against that old scan, so the fixture's class, interface and
/// interface-parent targets each prove the index answers alike.
#[test]
fn object_typed_slots_share_one_is_a_index() {
    let small = is_a_index_builds(&many_object_typed_slots(3));
    let large = is_a_index_builds(&many_object_typed_slots(12));
    assert_eq!(small, 1, "the fixture no longer reaches the object-typed guard");
    assert_eq!(large, 1, "the is-a index was rebuilt: {large} builds");
}

/// A build that collects every invalid body validates each body once: when none fails, only
/// the module-level references are left to check, where each body used to be validated again.
#[test]
fn a_collecting_validation_checks_each_body_once() {
    let module = lower_source(&many_padded_constructors(6));
    let bodies = (module.functions.len()
        + module.class_methods.len()
        + module.closures.len()
        + module.fiber_wrappers.len()
        + module.callback_wrappers.len()
        + module.extern_callback_trampolines.len()
        + module.runtime_callable_invokers.len()) as u64;
    crate::ir::VALIDATED_FUNCTIONS.with(|count| count.set(0));
    crate::ir_lower::program::validate_finished_module(module, true).expect("a valid module");
    let validated = crate::ir::VALIDATED_FUNCTIONS.with(|count| count.get());
    assert!(bodies > 0, "the fixture lowered no body");
    assert_eq!(validated, bodies, "{validated} validations for {bodies} bodies");
}

/// `count` class scopes, each with a runtime callable-array call, over a `Wide` class with more
/// public instance methods than an inline search takes, so every scope searches a table.
fn many_instance_table_scopes(count: usize) -> String {
    let mut source = String::from("<?php\nclass Wide {\n");
    for index in 0..12 {
        source.push_str(&format!("    public function m{index}(int $x): int {{ return $x + {index}; }}\n"));
    }
    source.push_str("}\n");
    let mut calls = String::new();
    for index in 0..count {
        source.push_str(&format!(
            "class C{index} {{ public function run($o, $m): int {{ return call_user_func([$o, $m], {index}); }} }}\n"
        ));
        calls.push_str(&format!("$n += (new C{index}())->run(new Wide(), $argc > 1 ? 'm1' : 'm0');\n"));
    }
    format!("{source}$n = 0;\n{calls}echo $n, \"\\n\";\n")
}

/// Class-scope instance lookup tables split and built while generating code for `source`.
fn scope_instance_table_builds(source: &str) -> u64 {
    let module = lower_source(source);
    crate::codegen::SCOPE_INSTANCE_TABLE_BUILDS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    crate::codegen::SCOPE_INSTANCE_TABLE_BUILDS.with(|count| count.get())
}

/// Class scopes that see the same candidate list share its instance lookup tables: each scope's
/// search body split the list by visibility and keyed it by every signature address (23 000 on
/// the Symfony demo) before finding the table the first scope had built.
#[test]
fn callable_array_scopes_share_the_instance_lookup_tables() {
    let small = scope_instance_table_builds(&many_instance_table_scopes(4));
    let large = scope_instance_table_builds(&many_instance_table_scopes(32));
    assert!(small > 0, "the fixture no longer reaches the instance lookup tables");
    assert_eq!(small, large, "instance tables grew with the scopes: {small} vs {large}");
}

/// `count` classes reaching a protected method, each with two open Mixed callable sites (one
/// shared mixed-callable body per class scope), plus user functions enough for the string
/// lookup table every such body holds.
fn many_open_string_callable_sites(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..12 {
        source.push_str(&format!("function u{index}($x) {{ return $x + {index}; }}\n"));
    }
    let mut calls = String::new();
    for index in 0..count {
        source.push_str(&format!(
            "class C{index} {{\n    protected function p($x) {{ return $x; }}\n    \
             public function a($cb, array $args) {{ return call_user_func_array($cb, $args); }}\n    \
             public function b($cb, array $args) {{ return call_user_func_array($cb, $args); }}\n}}\n"
        ));
        calls.push_str(&format!(
            "$o = new C{index}();\n$n += $o->a($argv[1] ?? 'u1', [$argc]) + $o->b($argv[2] ?? 'u2', [$argc]);\n"
        ));
    }
    format!("{source}$n = 0;\n{calls}echo $n, \"\\n\";\n")
}

/// Runtime string-callable lookup tables built while generating code for `source`.
fn string_table_builds(source: &str) -> u64 {
    let module = lower_source(source);
    crate::codegen::STRING_TABLE_BUILDS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    crate::codegen::STRING_TABLE_BUILDS.with(|count| count.get())
}

/// Every site resolving an open runtime name shares the table of the cached case list: each
/// rebuilt and re-interned the same rows.
#[test]
fn open_string_callable_sites_share_one_lookup_table() {
    let small = string_table_builds(&many_open_string_callable_sites(4));
    let large = string_table_builds(&many_open_string_callable_sites(32));
    assert!(small > 0, "the fixture no longer reaches the string lookup table");
    assert_eq!(small, large, "string tables grew with the sites: {small} vs {large}");
}

/// `class Base` with `count` methods, `count` subclasses each overriding one, and a function
/// calling every method on a `Base` receiver: `count` dispatch folds over Base's family.
fn many_base_dispatch_folds(count: usize) -> String {
    let mut source = String::from("<?php\nclass Base {\n");
    for index in 0..count {
        source.push_str(&format!("    public function m{index}(int $x): int {{ return $x; }}\n"));
    }
    source.push_str("}\n");
    for index in 0..count {
        source.push_str(&format!(
            "class C{index} extends Base {{ public function m{index}(int $x): int {{ return $x + {index}; }} }}\n"
        ));
    }
    source.push_str("function f(Base $b): int {\n    $n = 0;\n");
    for index in 0..count {
        source.push_str(&format!("    $n += $b->m{index}(1);\n"));
    }
    source.push_str("    return $n;\n}\necho f($argc > 1 ? new C0() : new Base()), \"\\n\";\n");
    source
}

/// `is_same_or_descendant_class` questions asked while lowering `source`.
fn descendant_queries(source: &str) -> u64 {
    crate::ir_lower::expr::DESCENDANT_QUERIES.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::ir_lower::expr::DESCENDANT_QUERIES.with(|count| count.get())
}

/// A dispatch fold over a base class ranges over the base's family, computed once per base:
/// each new (base, method) fold walked every class's parent chain, quadratic when a base's
/// many methods are each called.
#[test]
fn dispatch_folds_share_one_family_per_base_class() {
    let small = descendant_queries(&many_base_dispatch_folds(20));
    let large = descendant_queries(&many_base_dispatch_folds(80));
    // Four times the classes and methods: linear work grows about fourfold, quadratic sixteenfold.
    assert!(large <= small * 6 + 64, "descendant questions grew superlinearly: {small} for 20, {large} for 80");
}

/// `class Base` with `count` static methods and constants read through `static::` from one
/// method, and `count` subclasses each overriding one of each: late-static dispatch folds and
/// late-static constant candidates over Base's family.
fn many_late_static_folds(count: usize) -> String {
    let mut source = String::from("<?php\nclass Base {\n");
    for index in 0..count {
        source.push_str(&format!(
            "    const K{index} = {index};\n    public static function m{index}(int $x): int {{ return $x; }}\n"
        ));
    }
    source.push_str("    public static function all(): int {\n        $n = 0;\n");
    for index in 0..count {
        source.push_str(&format!("        $n += static::m{index}(1) + static::K{index};\n"));
    }
    source.push_str("        return $n;\n    }\n}\n");
    for index in 0..count {
        source.push_str(&format!(
            "class C{index} extends Base {{ const K{index} = {index} + 1; public static function m{index}(int $x): int {{ return $x + {index}; }} }}\n"
        ));
    }
    source.push_str("echo C0::all(), Base::all(), \"\\n\";\n");
    source
}

/// Late-static method folds and constant candidates share the base's family as well.
#[test]
fn late_static_folds_share_one_family_per_base_class() {
    let small = descendant_queries(&many_late_static_folds(20));
    let large = descendant_queries(&many_late_static_folds(80));
    assert!(large <= small * 6 + 64, "descendant questions grew superlinearly: {small} for 20, {large} for 80");
}

/// An interface-typed call copies its implementations' signatures only for the all-enum check
/// that reads them. Copying every implementer's signature at each of the `count` call sites was
/// quadratic in the class count and a top checker frame on the Symfony app.
#[test]
fn interface_calls_copy_no_class_implementation_signatures() {
    crate::types::checker::INTERFACE_IMPLEMENTATION_SIG_COPIES
        .with(|count| count.set(0));
    let _module = lower_source(&many_padded_constructors(40));
    let copies = crate::types::checker::INTERFACE_IMPLEMENTATION_SIG_COPIES
        .with(|count| count.get());
    assert_eq!(copies, 0, "class implementations of an interface must not be copied per call");
}

/// The positive control of the test above: an interface implemented only by enums still takes
/// the all-enum branch and copies exactly its implementations' signatures, once per call.
#[test]
fn interface_calls_copy_enum_implementation_signatures_for_the_enum_check() {
    let source = "<?php\ninterface Named { public function label(int $n): string; }\n\
        enum A: string implements Named { case X = 'x'; public function label(int $n): string { return $this->value . $n; } }\n\
        enum B: string implements Named { case Y = 'y'; public function label(int $n): string { return $this->value . $n; } }\n\
        function show(Named $named): string { return $named->label(1); }\n\
        echo show($argc > 1 ? A::X : B::Y), \"\\n\";\n";
    crate::types::checker::INTERFACE_IMPLEMENTATION_SIG_COPIES.with(|count| count.set(0));
    let _module = lower_source(source);
    let copies = crate::types::checker::INTERFACE_IMPLEMENTATION_SIG_COPIES.with(|count| count.get());
    assert!(copies >= 2, "the all-enum interface check copied {copies} signatures, expected both enums");
    assert_eq!(copies % 2, 0, "each checked call copies both enum implementations: {copies}");
}

/// `final class C{i} { __construct(public $v) }` and one `new C{i}(..)` each: every constructor
/// argument propagates its type into the classes that share the promoted property.
fn many_promoted_constructor_calls(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..count {
        source.push_str(&format!(
            "final class C{index} {{ public function __construct(public $v) {{}} }}\n"
        ));
    }
    for index in 0..count {
        source.push_str(&format!("$o{index} = new C{index}({index});\n"));
    }
    source.push_str("echo $o0->v, \"\\n\";\n");
    source
}

/// Classes `propagate_constructor_arg_type` visited while checking `source`.
fn shared_property_classes_visited(source: &str) -> u64 {
    crate::types::checker::SHARED_PROPERTY_CLASSES_VISITED.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::types::checker::SHARED_PROPERTY_CLASSES_VISITED.with(|count| count.get())
}

/// Each `new C(..)` argument used to scan every class of the program for the ones sharing the
/// promoted property (a hash probe per class): quadratic in the class count, and the dominant
/// cost of a method-pass round on the Symfony app. The visits must stay linear.
#[test]
fn constructor_argument_propagation_visits_a_linear_number_of_classes() {
    let small = shared_property_classes_visited(&many_promoted_constructor_calls(40));
    let large = shared_property_classes_visited(&many_promoted_constructor_calls(160));
    assert!(small > 0, "the fixture no longer reaches constructor argument propagation");
    assert!(
        large <= small * 6,
        "constructor-argument visits grew superlinearly: {small} for 40 classes, {large} for 160"
    );
}

/// Owner classes `subtype_dispatch_owners` examined while checking `source`.
fn subtype_dispatch_owners_examined(source: &str) -> u64 {
    crate::types::checker::SUBTYPE_DISPATCH_OWNERS_EXAMINED.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::types::checker::SUBTYPE_DISPATCH_OWNERS_EXAMINED.with(|count| count.get())
}

/// Every interface-typed call site asked which of the method's declarers extend or implement the
/// receiver, walking each declarer's parent chain again: calls times declarers. The answer is
/// fixed per (receiver, method), so the examined owners must stay linear in the class count.
#[test]
fn subtype_dispatch_examines_a_linear_number_of_owners() {
    let small = subtype_dispatch_owners_examined(&many_padded_constructors(40));
    let large = subtype_dispatch_owners_examined(&many_padded_constructors(160));
    assert!(small > 0, "the fixture no longer reaches the subtype dispatch scan");
    assert!(
        large <= small * 6,
        "subtype-dispatch owners grew superlinearly: {small} for 40 classes, {large} for 160"
    );
}

/// `count` subclasses of `Base`, each declaring its own property, read through a `Base`
/// receiver: every read asks which descendants declare the property.
fn many_descendant_property_reads(count: usize) -> String {
    let mut source = String::from("<?php\nclass Base {}\n");
    for index in 0..count {
        source.push_str(&format!("final class D{index} extends Base {{ public int $p{index} = {index}; }}\n"));
    }
    source.push_str("function read(Base $b): int {\n    $sum = 0;\n");
    for index in 0..count {
        source.push_str(&format!("    if ($b instanceof D{index}) {{ $sum += 1; }} else {{ $sum += $b->p{index} ?? 0; }}\n"));
    }
    source.push_str("    return $sum;\n}\necho read(new D0()), \"\\n\";\n");
    source
}

/// Whole-table descendant scans made while checking `source`.
fn descendant_class_scans(source: &str) -> u64 {
    crate::types::checker::DESCENDANT_CLASS_SCANS.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::types::checker::DESCENDANT_CLASS_SCANS.with(|count| count.get())
}

/// Every property read on a class receiver scanned (and sorted) the WHOLE class table for the
/// descendants declaring it: reads times classes, the top cost of the Symfony Demo's method
/// pass. The descendants of an ancestor are fixed, so the scans must not grow with the reads.
#[test]
fn descendant_property_lookup_scans_once_per_ancestor() {
    let small = descendant_class_scans(&many_descendant_property_reads(40));
    let large = descendant_class_scans(&many_descendant_property_reads(160));
    assert!(small > 0, "the fixture no longer reaches the descendant property lookup");
    assert!(
        large <= small * 2,
        "descendant scans grew with the property reads: {small} for 40 reads, {large} for 160"
    );
}

/// `count` implementations of one interface and `count` calls through an interface receiver.
fn many_interface_calls(count: usize) -> String {
    let mut source = String::from("<?php\ninterface I { function m(): int; }\n");
    for index in 0..count {
        source.push_str(&format!("final class C{index} implements I {{ function m(): int {{ return {index}; }} }}\n"));
    }
    source.push_str("function total(I $i): int {\n    $sum = 0;\n");
    for _ in 0..count {
        source.push_str("    $sum += $i->m();\n");
    }
    source.push_str("    return $sum;\n}\necho total(new C0()), \"\\n\";\n");
    source
}

/// Whole-table implementer scans made while checking `source`.
fn interface_implementer_scans(source: &str) -> u64 {
    crate::types::checker::INTERFACE_IMPLEMENTER_SCANS.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::types::checker::INTERFACE_IMPLEMENTER_SCANS.with(|count| count.get())
}

/// Every call on an interface receiver collected and sorted the interface's implementers from
/// the WHOLE class table: calls times classes. They are fixed per interface.
#[test]
fn interface_call_collects_implementers_once_per_interface() {
    let small = interface_implementer_scans(&many_interface_calls(40));
    let large = interface_implementer_scans(&many_interface_calls(160));
    assert!(small > 0, "the fixture no longer reaches the interface implementer lookup");
    assert!(
        large <= small * 2,
        "implementer scans grew with the calls: {small} for 40 calls, {large} for 160"
    );
}

/// `count` classes and `count` writes of one property through a `mixed` receiver.
fn many_mixed_receiver_writes(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..count {
        source.push_str(&format!("class C{index} {{ public $v = {index}; }}\n"));
    }
    source.push_str("function set(mixed $o): void {\n");
    for index in 0..count {
        source.push_str(&format!("    $o->v = {index};\n"));
    }
    source.push_str("}\n$c = new C0();\nset($c);\necho $c->v, \"\\n\";\n");
    source
}

/// Whole-table scans for mixed-receiver writes made while checking `source`.
fn mixed_receiver_mutation_scans(source: &str) -> u64 {
    crate::types::checker::MIXED_RECEIVER_MUTATION_SCANS.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::types::checker::MIXED_RECEIVER_MUTATION_SCANS.with(|count| count.get())
}

/// Every property write through a mixed receiver scanned the WHOLE class table for the classes
/// whose private slot the name shadows: writes times classes. The answer depends only on the
/// scope and the name.
#[test]
fn mixed_receiver_writes_scan_once_per_scope_and_name() {
    let small = mixed_receiver_mutation_scans(&many_mixed_receiver_writes(40));
    let large = mixed_receiver_mutation_scans(&many_mixed_receiver_writes(160));
    assert!(small > 0, "the fixture no longer reaches the mixed-receiver mutation scan");
    assert!(
        large <= small * 2,
        "mixed-receiver scans grew with the writes: {small} for 40 writes, {large} for 160"
    );
}

/// Classes whose methods pass instances of each other around, plus one `DateTime` use so the
/// date/time reference scan runs over every class-typed value.
fn many_typed_object_values(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..count {
        let next = (index + 1) % count;
        // An interface-typed value names a class-like the class table does not hold, which is
        // what sent each question through a case-insensitive scan of every class.
        source.push_str(&format!(
            "interface I{index} {{ public function id(): int; }}\nclass T{index} implements I{index} {{\n    public function id(): int {{ return {index}; }}\n    public function pass(T{next} $o, I{next} $c): int {{ return $c->id() + $o->id() + $c->id(); }}\n}}\n"
        ));
    }
    source.push_str("$d = new DateTime('2020-01-01');\necho $d->format('Y'), \"\\n\";\n");
    source
}

/// Parent-chain walks run by the date/time reference scan while lowering `source`.
fn datetime_chain_walks(source: &str) -> u64 {
    crate::ir_lower::builtin_datetime::DATETIME_CHAIN_WALKS.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::ir_lower::builtin_datetime::DATETIME_CHAIN_WALKS.with(|count| count.get())
}

/// The date/time reference scan asks "is this a DateTime class?" for every class-typed value of
/// every function. Walking the parent chain per question -- and scanning every class for a name
/// the table does not hold verbatim -- grew with values times classes; the walks must stay linear
/// in the class count.
#[test]
fn datetime_descent_walks_a_linear_number_of_classes() {
    let small = datetime_chain_walks(&many_typed_object_values(40));
    let large = datetime_chain_walks(&many_typed_object_values(160));
    assert!(small > 0, "the fixture no longer reaches the date/time descent check");
    assert!(
        large <= small * 6,
        "date/time descent walks grew superlinearly: {small} for 40 classes, {large} for 160"
    );
}

/// `$mixed->has('k')` over `count` classes whose `has(string $k)` share one signature: every arm
/// converts the argument the same way and calls through the same vtable slot. The classes are
/// NOT final: a final class's arm calls its own body directly, so it differs from every other.
fn identical_has_ladder(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..count {
        source.push_str(&format!(
            "class H{index} {{ public function has(string $k): bool {{ return $k === 'k{index}'; }} }}\n"
        ));
    }
    source.push_str("function probe(mixed $o): bool { return $o->has('k'); }\n");
    source.push_str("$c = 'H' . ($argc - 1);\necho probe(new $c()) ? 'y' : 'n';\n");
    source
}

/// Ladder arms of the program that are only a jump to an earlier, identical arm. Counted in the
/// emitted text: codegen may run on worker threads, where a thread-local counter is not seen.
fn merged_ladder_arms(source: &str) -> usize {
    let module = lower_source(source);
    let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    let lines: Vec<&str> = asm.lines().collect();
    lines
        .windows(2)
        .filter(|pair| {
            let arm = |line: &str| line.contains("_mixed_method_H");
            arm(pair[0])
                && pair[0].ends_with(':')
                && arm(pair[1])
                && matches!(pair[1].split_whitespace().next(), Some("b" | "jmp"))
        })
        .count()
}

/// A class ladder emits one arm per DISTINCT arm body: the Symfony build carried 145 copies of
/// the same `has()` arm in one helper, because each class got its own copy of class-independent
/// code. Every class beyond the first now shares the first arm.
#[test]
fn identical_mixed_method_arms_are_emitted_once() {
    let small = merged_ladder_arms(&identical_has_ladder(4));
    let large = merged_ladder_arms(&identical_has_ladder(40));
    assert_eq!(large - small, 36, "each extra class reuses the shared arm: {small} for 4, {large} for 40");
}

/// A suspended frame's owner visitor is an interned slot table plus a tail call into
/// `__rt_gc_frame_owners_table`, not one unrolled address/tag/call sequence per slot (1.22 M
/// instructions of the Symfony `--web` build). The table keeps the unrolled visitor's order and
/// descriptors: `inner()` owns the parameter's copy-on-write local, two graph locals guarded by a
/// ref-cell state word (`$param`, `$local`) and two raw reference cells (`$local` and `$alias`
/// once `&` binds them), whose descriptor carries the 128 raw-cell flag. Checked on the emitted
/// text because no current program reaches the walker: the collector does not yet traverse a
/// suspended coroutine caught in a cycle.
#[test]
fn suspended_frame_visitor_is_a_table_and_a_tail_call() {
    let source = r#"<?php
function inner(array $param) {
    $local = [$param];
    $alias = &$local;
    Fiber::suspend();
    echo count($alias), "\n";
}
$f = new Fiber(function () { inner([1]); });
$f->start();
$f->resume();
"#;
    let module = lower_source(source);
    let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    let lines: Vec<&str> = asm.lines().collect();
    let at = lines
        .iter()
        .position(|line| line.ends_with("inner__gc_frame_owners:"))
        .expect("inner() publishes an owner visitor");
    let body: Vec<&str> = lines[at + 1..]
        .iter()
        .take_while(|line| !line.ends_with(':') && !line.trim_start().starts_with(".globl"))
        .copied()
        .filter(|line| {
            let line = line.trim();
            !line.is_empty() && !line.starts_with([';', '#']) && !line.starts_with("//")
        })
        .collect();
    assert!(body.len() <= 3, "the visitor is a stub: {body:?}");
    let last = body.last().expect("stub body");
    assert!(last.contains("__rt_gc_frame_owners_table"), "the stub tail-calls the walker: {body:?}");
    let table = body
        .iter()
        .find_map(|line| line.split_whitespace().find(|word| word.starts_with("_data_")))
        .map(|word| word.trim_end_matches(',').split('@').next().unwrap().to_string())
        .expect("the stub names its table");
    let start = lines
        .iter()
        .position(|line| *line == format!("{table}:"))
        .expect("the table is emitted");
    // A run of zero words is one `.zero <bytes>` directive (see `DataSection::emit`).
    let words: Vec<u64> = lines[start + 1..]
        .iter()
        .map(|line| line.trim_start())
        .take_while(|line| line.starts_with(".quad") || line.starts_with(".zero"))
        .flat_map(|line| {
            if let Some(bytes) = line.strip_prefix(".zero") {
                let bytes: usize = bytes.trim().parse().expect("zero byte count");
                return vec![0; bytes / 8];
            }
            let value = line.trim_start_matches(".quad").trim();
            vec![u64::from_str_radix(value.trim_start_matches("0x"), 16).expect("hex word")]
        })
        .collect();
    let count = words[0] as usize;
    assert_eq!(words.len(), 1 + 3 * count, "count then one triple per owner: {words:?}");
    let entries: Vec<&[u64]> = words[1..].chunks(3).collect();
    let plain = entries.iter().filter(|entry| entry[1] == 0 && entry[2] == 0).count();
    let guarded = entries.iter().filter(|entry| entry[1] != 0 && entry[2] == 0).count();
    let raw_cells = entries.iter().filter(|entry| entry[1] == 0 && entry[2] & 128 != 0).count();
    // The parameter's copy-on-write local is a plain owner on top of the four above.
    assert_eq!((count, plain, guarded, raw_cells), (5, 1, 2, 2), "owner table entries: {entries:?}");
    assert!(entries.iter().all(|entry| entry[0] != 0), "every owner has a frame offset: {entries:?}");
}

/// `count` interface-typed calls and quiet reads of a mixed element.
fn many_interface_sites(count: usize) -> String {
    let mut source = String::from(
        "<?php\ninterface Runs { public function run(int $n): int; }\n\
         final class A implements Runs { public function run(int $n): int { return $n; } }\n\
         final class B implements Runs { public function run(int $n): int { return $n + 1; } }\n\
         final class Bag implements ArrayAccess {\n\
             public function offsetExists(mixed $o): bool { return false; }\n\
             public function offsetGet(mixed $o): mixed { return 1; }\n\
             public function offsetSet(mixed $o, mixed $v): void {}\n\
             public function offsetUnset(mixed $o): void {}\n}\n\
         function f(Runs $r, Bag $b, mixed $m, string $k): int {\n    $t = 0;\n",
    );
    for index in 0..count {
        source.push_str(&format!(
            "    $t += $r->run({index});\n    if (isset($m[$k])) {{ $t += {index}; }}\n    \
             $t += (int) $b[$k];\n"
        ));
    }
    source.push_str("    return $t;\n}\necho f(new A(), new Bag(), [], 'k'), \"\\n\";\n");
    source
}

/// Whole-table walks for class-against-interface questions while lowering `source`.
fn class_table_walks(source: &str) -> usize {
    use crate::ir_lower::expr::array_access_types::CLASS_TABLE_WALKS;
    CLASS_TABLE_WALKS.with(|walks| walks.set(0));
    let _module = lower_source(source);
    CLASS_TABLE_WALKS.with(|walks| walks.get())
}

/// These questions cover every class and come from each call site: a tenth of the lowering of a
/// Symfony build walked parents and interface trees per class per site.
#[test]
fn interface_questions_walk_the_class_table_once_not_per_site() {
    let small = class_table_walks(&many_interface_sites(4));
    let large = class_table_walks(&many_interface_sites(64));
    assert!(small > 0, "the fixture no longer asks a class table question");
    assert_eq!(small, large, "class table walks grew with the sites: {small} vs {large}");
}

/// `count` interfaces in a chain, each extended by the next and implemented by its own class,
/// with an interface-typed call and an `instanceof` per interface.
fn many_interfaces_asked(count: usize) -> String {
    let mut source = String::from("<?php\ninterface I0 { public function run(): int; }\n");
    for index in 1..count {
        source.push_str(&format!("interface I{index} extends I{} {{}}\n", index - 1));
    }
    for index in 0..count {
        source.push_str(&format!(
            "final class C{index} implements I{index} {{ public function run(): int {{ return {index}; }} }}\n\
             function f{index}(I{index} $r, mixed $m): int {{ return $r->run() + ($m instanceof I{index} ? 1 : 0); }}\n"
        ));
    }
    source.push_str("echo f0(new C0(), new C1()), \"\\n\";\n");
    source
}

/// Every interface asked used to walk the whole class table again; one index answers them all.
/// The lowering tests check that index against the walk (`class_implements_interface_for_ir`).
#[test]
fn interface_questions_build_one_index_whatever_the_interfaces() {
    let small = class_table_walks(&many_interfaces_asked(2));
    let large = class_table_walks(&many_interfaces_asked(16));
    assert!(small > 0, "the fixture no longer asks a class table question");
    assert_eq!(small, large, "class table walks grew with the interfaces: {small} vs {large}");
}

/// `count` reads of one name on untyped receivers, with enough classes declaring it for a helper.
fn many_mixed_reads(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..4 {
        source.push_str(&format!("class R{index} {{ public $value = {index}; }}\n"));
    }
    source.push_str("function f(mixed $o): int {\n    $n = 0;\n");
    for _ in 0..count {
        source.push_str("    $n += (int) $o->value;\n");
    }
    source.push_str("    return $n;\n}\necho f(new R0()), f(new R1()), f(new R2()), f(new R3());\n");
    source
}

/// Whole-program arm searches of `$mixed->name` reads while generating code for `source`.
fn mixed_read_searches(source: &str) -> usize {
    let module = lower_source(source);
    crate::codegen::MIXED_READ_SEARCHES.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    crate::codegen::MIXED_READ_SEARCHES.with(|count| count.get())
}

/// The arms of a name are searched for its first site only: the helper serves the others, and
/// each search walks every class of the program.
#[test]
fn mixed_reads_of_one_name_search_the_program_once() {
    let small = mixed_read_searches(&many_mixed_reads(4));
    let large = mixed_read_searches(&many_mixed_reads(64));
    assert!(small > 0, "the fixture no longer reaches the named read");
    assert_eq!(small, large, "arm searches grew with the sites: {small} vs {large}");
}

/// `count` silent reads (`??`, `isset()`) of one literal name on untyped receivers.
fn many_mixed_coalesce_reads(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..4 {
        source.push_str(&format!("class R{index} {{ public $value = {index}; }}\n"));
    }
    source.push_str("function f(mixed $o): int {\n    $n = 0;\n");
    for _ in 0..count {
        source.push_str("    $n += (int) ($o->value ?? 7);\n    $n += isset($o->value) ? 1 : 0;\n");
    }
    source.push_str("    return $n;\n}\necho f(new R0()), f(new R1()), f(new R2()), f(new R3());\n");
    source
}

/// A literal-name read under `??` or `isset()` lowers to the dynamic-name opcode in a silent mode,
/// not to `prop_get`; its sites share the named helper too. Symfony's container reads
/// `$container->privates['id'] ?? ...` at over a thousand sites, each of which searched and
/// inlined a ladder over every class of the program.
#[test]
fn mixed_coalesce_reads_of_one_name_search_the_program_once() {
    let small = mixed_read_searches(&many_mixed_coalesce_reads(4));
    let large = mixed_read_searches(&many_mixed_coalesce_reads(64));
    assert!(small > 0, "the fixture no longer reaches the named read");
    assert_eq!(small, large, "arm searches grew with the sites: {small} vs {large}");
}

/// `count` service-like classes extending a base that declares `protected $privates`, each reading
/// and writing `$mixed->privates` from its own scope, as Symfony's dumped container factories do.
fn many_related_scopes_reading_a_protected_name(count: usize) -> String {
    let mut source = String::from(
        "<?php\nclass Container { protected $privates = []; public $other = 0; }\nclass Holder { public $privates = 1; }\nclass Other { public $privates = 2; }\n",
    );
    for index in 0..count {
        source.push_str(&format!(
            "class Service{index} extends Container {{ public static function make(mixed $c, mixed $v) {{ $c->privates = $v; return $c->privates ?? $c->privates; }} }}\n"
        ));
    }
    source.push_str("$c = new Container();\n");
    for index in 0..count {
        source.push_str(&format!("echo json_encode(Service{index}::make($argc > 1 ? new Holder() : $c, [{index}])), \"\\n\";\n"));
    }
    source
}

/// Named property helpers defined in the assembly generated for `source`.
fn named_helper_definitions(source: &str) -> usize {
    let module = lower_source(source);
    let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    asm.lines()
        .filter(|line| {
            (line.starts_with("_eir_shared_named_prop_get_") || line.starts_with("_eir_shared_named_prop_set_"))
                && line.trim_end().ends_with("_0:")
        })
        .count()
}

/// Scopes that relate to the declaring class the same way resolve the name alike, so they share
/// one helper per access instead of one per scope: Symfony's container has a factory class per
/// service, and each built its own copy of a ladder over every class of the program.
#[test]
fn related_scopes_share_the_named_property_helpers() {
    let small = named_helper_definitions(&many_related_scopes_reading_a_protected_name(3));
    let large = named_helper_definitions(&many_related_scopes_reading_a_protected_name(24));
    assert!(small > 0, "the fixture no longer reaches the named helpers");
    assert_eq!(small, large, "named helpers grew with the scopes: {small} vs {large}");
}

/// The scope groups of a name are built once per program, not once per site.
#[test]
fn named_helper_scope_groups_are_built_once_per_name() {
    let module = lower_source(&many_related_scopes_reading_a_protected_name(12));
    crate::codegen::NAMED_SCOPE_GROUP_BUILDS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    let builds = crate::codegen::NAMED_SCOPE_GROUP_BUILDS.with(|count| count.get());
    // One build per (access kind, name): a read and a write of `privates`.
    assert!((1..=2).contains(&builds), "{builds} scope group builds for one name");
}

/// `count` classes with public instance methods, one with a protected one, and runtime
/// callable-array calls from eight class scopes, the first of which extends the protected one's
/// class (the only scope that can reach it).
fn callable_array_scopes_over_public_methods(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..count {
        source.push_str(&format!("class P{index} {{ public function p{index}(int $x): int {{ return $x + {index}; }} }}\n"));
    }
    source.push_str("class Guarded { protected function hidden(int $x): int { return -$x; } public function open(int $x): int { return $x; } }\n");
    let mut calls = String::new();
    for scope in 0..8 {
        let extends = if scope == 0 { " extends Guarded" } else { "" };
        source.push_str(&format!(
            "class S{scope}{extends} {{ public function run($o, $m) {{ return call_user_func([$o, $m], {scope}); }} }}\n"
        ));
        calls.push_str(&format!("$n += (new S{scope}())->run($argc > 1 ? new P0() : new Guarded(), $argc > 2 ? 'p0' : 'open');\n"));
    }
    format!("{source}$n = 0;\n{calls}echo $n, \"\\n\";\n")
}

/// Per-scope reachability checks while generating code for `source`.
fn instance_reach_checks(source: &str) -> u64 {
    let module = lower_source(source);
    crate::codegen::INSTANCE_REACH_CHECKS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    crate::codegen::INSTANCE_REACH_CHECKS.with(|count| count.get())
}

/// A public method is a candidate in every scope: each scope asks only about the protected and
/// private ones, so the per-scope work does not grow with the program's public methods. Nor is a
/// scope asked about a method of a class it is not related to: only `S0`, which extends
/// `Guarded`, checks `Guarded::hidden()`, where all eight scopes used to.
#[test]
fn callable_array_scopes_check_only_non_public_methods() {
    let small = instance_reach_checks(&callable_array_scopes_over_public_methods(10));
    let large = instance_reach_checks(&callable_array_scopes_over_public_methods(120));
    assert!(small > 0, "the fixture no longer checks a non-public method per scope");
    assert_eq!(small, large, "per-scope checks grew with the public methods: {small} vs {large}");
    assert!(small <= 2, "{small} checks: unrelated scopes asked about Guarded::hidden()");
}

/// Every `class_exists()` site, constant or run-time name, reads one candidate list built once
/// per builtin: each site sorted the whole class table again, and a constant name folded every
/// class to test its membership.
#[test]
fn class_exists_sites_share_one_candidate_list() {
    let mut source = String::from("<?php\n");
    for index in 0..30 {
        source.push_str(&format!("class K{index} {{}}\n"));
    }
    source.push_str("$n = 0;\n");
    for index in 0..30 {
        source.push_str(&format!("$n += class_exists('K{index}') ? 1 : 0;\n$n += class_exists($argv[0] . '{index}') ? 1 : 0;\n"));
    }
    source.push_str("echo $n, \"\\n\";\n");
    let module = lower_source(&source);
    crate::codegen::CLASS_LIKE_NAME_BUILDS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    let builds = crate::codegen::CLASS_LIKE_NAME_BUILDS.with(|count| count.get());
    assert_eq!(builds, 1, "class_exists candidates built {builds} times for sixty sites");
}

/// A computed `class_exists()` name keeps the WeakMap prelude; its `mixed`-receiver calls
/// (`__elephc_retire`) must not declare an eval context, which would link the interpreter into a
/// program with no way to load PHP at run time.
#[test]
fn weak_map_prelude_does_not_link_the_eval_bridge() {
    let module = lower_source("<?php\nclass K {}\n$n = class_exists($argv[0] . 'K') ? 1 : 0;\necho $n, \"\\n\";\n");
    assert!(!module.required_runtime_features.eval_bridge,
        "a program that cannot load PHP at run time must not require the eval bridge");
}

/// Property plans over a receiver class with subclasses read the subclasses from one index,
/// built once, instead of asking every class of the module whether it inherits.
#[test]
fn property_plans_share_one_descendant_index() {
    let mut source = String::from("<?php\n#[\\AllowDynamicProperties]\nclass Base { public int $p = 1; public int $q = 2; }\n");
    for index in 0..12 {
        source.push_str(&format!("class C{index} extends Base {{ public int $r{index} = {index}; }}\n"));
    }
    source.push_str("function f(Base $b, string $n) { $b->$n = 3; $b->extra = 4; return $b->$n + $b->extra; }\n");
    source.push_str("echo f($argc > 1 ? new C0() : new C1(), $argc > 2 ? 'p' : 'q'), \"\\n\";\n");
    let module = lower_source(&source);
    crate::codegen::CLASS_DESCENDANT_BUILDS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    let builds = crate::codegen::CLASS_DESCENDANT_BUILDS.with(|count| count.get());
    assert_eq!(builds, 1, "descendant index built {builds} times for one codegen");
}

/// The scope checks of every callable-array scope read one set of ancestor chains, built once,
/// instead of walking a parent chain through the class table at every question.
#[test]
fn callable_array_scope_checks_share_one_ancestor_table() {
    let module = lower_source(&callable_array_scopes_over_public_methods(40));
    crate::codegen::CLASS_ANCESTOR_BUILDS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    let builds = crate::codegen::CLASS_ANCESTOR_BUILDS.with(|count| count.get());
    assert_eq!(builds, 1, "ancestor chains built {builds} times for one codegen");
}

/// `count` unrelated classes, two classes declaring `run`, and calls of `run` and `size` through
/// a receiver of no known class.
fn many_classes_one_dynamic_method(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..count {
        source.push_str(&format!("class U{index} {{ public function u{index}(): int {{ return {index}; }} }}\n"));
    }
    source.push_str("class A { public function run(): int { return 1; } public function size(): int { return 2; } }\n");
    source.push_str("class B { public function run(): int { return 3; } public function size(): int { return 4; } }\n");
    source.push_str("function call($o) { return $o->run() + $o->size(); }\n");
    source.push_str("echo call($argc > 1 ? new A() : new B()), \"\\n\";\n");
    source
}

/// Classes the whole-table method scans visited while lowering `source`.
fn method_scan_classes(source: &str) -> usize {
    crate::ir_lower::expr::METHOD_SCAN_CLASSES.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::ir_lower::expr::METHOD_SCAN_CLASSES.with(|count| count.get())
}

/// A call through a receiver of no known class folds the signatures and return summaries of the
/// classes declaring the method, found through a method index: the scans visited every class of
/// the program per method name.
#[test]
fn dynamic_method_scans_visit_only_the_declaring_classes() {
    let small = method_scan_classes(&many_classes_one_dynamic_method(10));
    let large = method_scan_classes(&many_classes_one_dynamic_method(200));
    assert!(small > 0, "the fixture no longer reaches the whole-table method scans");
    assert_eq!(small, large, "method scans grew with the class count: {small} for 10, {large} for 200");
}

/// A constant string emits no call to the literal identity hook, which records nothing: with
/// mbstring linked, every constant string of a program paid a `bl` to a `ret`.
#[test]
fn constant_strings_do_not_call_the_noop_literal_hook() {
    let source = "<?php\n$s = 'héllo';\necho mb_strlen($s), mb_strtoupper('abc'), \"\\n\";\n";
    let module = lower_source(source);
    assert!(module.required_runtime_features.mbstring, "the fixture no longer links mbstring");
    let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    assert!(asm.contains("_str_"), "the fixture no longer emits constant strings");
    assert!(!asm.contains("bl __rt_mbstring_ini_literal"), "a constant string calls the no-op literal hook");
}

/// The optimizer turns an owned container handed to a slot (`acquire` of the fresh value, then
/// its release) into a transfer: lowering writes that shape for every constructed container.
#[test]
fn optimized_container_handoffs_become_owner_transfers() {
    let source = "<?php\nfunction build(int $n): array {\n    $items = [$n, $n + 1];\n    $pairs = ['a' => $items, 'b' => [$n]];\n    return $pairs;\n}\necho count(build($argc)), \"\\n\";\n";
    let mut module = lower_source(source);
    crate::ir_passes::OWNER_TRANSFERS.with(|count| count.set(0));
    crate::ir_passes::optimize_module(&mut module);
    let transfers = crate::ir_passes::OWNER_TRANSFERS.with(|count| count.get());
    assert!(transfers > 0, "no container handoff became an owner transfer");
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
}

/// Unwind-visible owner registrations in function `name` of the lowered `source`.
fn owner_pushes_in(source: &str, name: &str) -> usize {
    let module = lower_source(source);
    let function = module
        .functions
        .iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("function {name} was not lowered"));
    function
        .instructions
        .iter()
        .filter(|inst| inst.op == crate::ir::Op::PushCallOperandOwner)
        .count()
}

/// A nested literal none of whose entries can throw is built in the direct SSA form: no entry
/// can strand the partial hash, so it registers no unwind owner. Every nested array of the
/// `symfony/intl` data files paid an owner push, pop, retire and throw check.
#[test]
fn constant_nested_literals_register_no_unwind_owner() {
    let constant = "<?php\nfunction data() {\n    return ['Names' => ['AED' => ['AED', 'dirham'], 'AOA' => ['AOA', 'kwanza']], 'Version' => 3];\n}\necho count(data()), \"\\n\";\n";
    assert_eq!(owner_pushes_in(constant, "data"), 0);
    // A value that can throw still publishes the hash under construction.
    let throwing = "<?php\nfunction pick(int $n): string { if ($n > 3) { throw new Exception('x'); } return 'p'; }\nfunction data(int $n) {\n    return ['Names' => ['AED' => ['AED', 'dirham']], 'Pick' => pick($n)];\n}\necho count(data($argc)), \"\\n\";\n";
    assert!(owner_pushes_in(throwing, "data") > 0, "a throwing entry lost its unwind owner");
}

/// `count` classes declaring `m` and `count` calls of it through a `mixed` receiver in one body.
fn many_named_method_calls(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..count {
        source.push_str(&format!("class C{index} {{ public function m($v) {{ return $v; }} }}\n"));
    }
    source.push_str("function run(mixed $o): void {\n    $x = null;\n");
    for _ in 0..count {
        source.push_str("    $o->m($x);\n");
    }
    source.push_str("}\nrun(new C0());\necho \"done\\n\";\n");
    source
}

/// Whole-table scans for the methods of a name made while checking `source`.
fn named_method_table_scans(source: &str) -> u64 {
    crate::types::checker::NAMED_METHOD_TABLE_SCANS.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::types::checker::NAMED_METHOD_TABLE_SCANS.with(|count| count.get())
}

/// The mixed-storage scan filtered the WHOLE class table for the methods named by every method
/// call it walked: call sites times methods, the top cost (70% of samples) of the Symfony Demo
/// check. The methods of a name are fixed per class table, so the scans must not grow with the
/// calls.
#[test]
fn mixed_storage_scan_indexes_named_methods_once_per_class_table() {
    let small = named_method_table_scans(&many_named_method_calls(40));
    let large = named_method_table_scans(&many_named_method_calls(160));
    assert!(small > 0, "the fixture no longer reaches the named method lookup");
    assert!(
        large <= small * 2,
        "named method table scans grew with the calls: {small} for 40 calls, {large} for 160"
    );
}

/// `count` bodies with an untyped method call, an untyped condition and a `new`, in a program that
/// declares `__call` classes: the questions that used to walk the class table at each of them.
fn many_untyped_calls(count: usize) -> String {
    let mut source = String::from(
        "<?php\nclass M { public function __call($n, $a) { return $n; } }\n\
         class Z { public function __call($n, $a) { return $n; } }\n\
         class P { const A = 1; public $v = self::A; public function go($x) { return $x; } }\n",
    );
    for index in 0..count {
        source.push_str(&format!(
            "function f{index}($o, $c) {{ $p = new P; if ($c) {{ return $o->go($p->go({index})); }} return $o->other({index}); }}\n"
        ));
    }
    source.push_str("$o = $argc > 1 ? new M : new P;\n");
    for index in 0..count {
        source.push_str(&format!("echo f{index}($o, $argc);\n"));
    }
    source
}

/// Untyped calls and conditions ask their class-table questions once per program, not once per
/// site: those walks were most of the Symfony Demo's lowering.
#[test]
fn untyped_calls_walk_the_class_table_once_per_program() {
    let walks = |count: usize| {
        let before = crate::ir_lower::class_scans::walks();
        let _module = lower_source(&many_untyped_calls(count));
        crate::ir_lower::class_scans::walks() - before
    };
    let (small, large) = (walks(2), walks(32));
    assert!(small > 0, "the fixture no longer asks about the class table");
    assert_eq!(small, large, "class table walks grew with the call sites: {small} vs {large}");
}

/// Method-body fixpoint runs `(passes, stabilized, cycling)` while checking `source`.
fn method_fixpoint_runs(source: &str) -> Vec<(usize, bool, bool)> {
    crate::types::checker::METHOD_FIXPOINT_RUNS.with(|runs| runs.borrow_mut().clear());
    let _module = lower_source(source);
    crate::types::checker::METHOD_FIXPOINT_RUNS.with(|runs| runs.borrow().clone())
}

/// A constructor whose untyped parameter feeds a DECLARED property keeps no accumulated type on
/// that property, so the parameter used to take whatever the last `new` walked passed, and a pass
/// that replayed only some of the bodies flipped it. Twig's `Markup` kept the Symfony Demo's
/// fixpoint cycling (`stabilized=false cycling=true`) for that reason. Every run must settle
/// within a fixed pass bound, whatever the order and kind of the call sites.
#[test]
fn constructor_param_over_declared_property_converges_across_call_sites() {
    let source = r#"<?php
class Markup {
    private ?string $charset;
    private $content;
    public function __construct($content, $charset) {
        $this->content = (string) $content;
        $this->charset = $charset;
    }
    public function getContent() { return $this->content; }
    public function getCharset() { return $this->charset; }
}
class A { public function make($x) { return new Markup($x, "A"); } }
class B { public function make(Markup $m) { return new Markup($m->getContent(), $m->getCharset()); } }
class C { public function make($x, Markup $m) { return new Markup($x + 1, $m->getContent()); } }
class D { public function make(Markup $m) { return new Markup([$m->getContent()], null); } }
class E { public function make() { return new Markup(true, "e"); } }
$m = (new A())->make(1);
$m = (new B())->make($m);
$m = (new C())->make(2.5, $m);
$m = (new D())->make($m);
echo (new E())->make()->getContent(), $m->getCharset();
"#;
    let runs = method_fixpoint_runs(source);
    assert!(!runs.is_empty(), "the fixture no longer reaches the method fixpoint");
    for (passes, stabilized, cycling) in runs {
        assert!(stabilized && !cycling, "fixpoint did not converge: passes={passes}");
        assert!(passes <= 4, "fixpoint needed {passes} passes");
    }
}

/// One function with `locals` locals assigned up front and `branches` independent `if` statements
/// that each change one of them.
fn many_locals_many_branches(locals: usize, branches: usize) -> String {
    let mut body = String::new();
    for index in 0..locals {
        body.push_str(&format!("    $v{index} = $n + {index};\n"));
    }
    for index in 0..branches {
        body.push_str(&format!("    if ($n > {index}) {{ $v{} = \"s\"; }}\n", index % locals));
    }
    body.push_str("    return $v0;\n");
    format!("<?php\nfunction f(int $n) {{\n{body}}}\necho f($argc), \"\\n\";\n")
}

/// Names `if` merges examined while lowering `source`.
fn join_names_examined(source: &str) -> usize {
    crate::ir_lower::stmt::conditionals::JOIN_NAMES_EXAMINED.with(|count| count.set(0));
    let _module = lower_source(source);
    crate::ir_lower::stmt::conditionals::JOIN_NAMES_EXAMINED.with(|count| count.get())
}

/// An `if` merge joined the type of every local of the body, sorting and cloning all of them
/// whether or not the arms differed: the cost of a merge grew with the body's locals, so a long
/// container factory was quadratic. Only the names an arm changed are examined now: with the locals
/// quadrupled, the examined names stay proportional to the branches.
#[test]
fn if_merges_examine_only_the_names_their_arms_changed() {
    let few = join_names_examined(&many_locals_many_branches(40, 40));
    let many = join_names_examined(&many_locals_many_branches(160, 40));
    assert!(few > 0, "the fixture no longer reaches an if merge");
    assert!(many <= few * 2, "merges examined {few} names with 40 locals and {many} with 160");
}

/// `count` functions that each hold either a loop or a straight line of the same size.
fn many_functions(count: usize, looping: bool) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..count {
        let body = if looping {
            format!("$s = {index}; for ($i = 0; $i < $n; $i++) {{ $s += $i; }} return $s;")
        } else {
            format!("$s = $n + {index}; $s = $s * 2; return $s + $n;")
        };
        source.push_str(&format!("function f{index}(int $n) {{ {body} }}\n"));
    }
    source.push_str("$t = 0;\n");
    for index in 0..count {
        source.push_str(&format!("$t += f{index}($argc);\n"));
    }
    source.push_str("echo $t, \"\\n\";\n");
    source
}

/// Dominator analyses the EIR optimizer built for `source`.
fn dominance_runs_while_optimizing(source: &str) -> usize {
    let mut module = lower_source(source);
    crate::ir_passes::dominance::DOMINANCE_RUNS.with(|runs| runs.set(0));
    crate::ir_passes::optimize_module(&mut module);
    crate::ir_passes::dominance::DOMINANCE_RUNS.with(|runs| runs.get())
}

/// Every loop pass of the EIR optimizer built the dominator tree and the loop forest of every
/// function before finding it had no loop (twelve passes, each over every function of the closed
/// world: a fifth of the optimizer's time on the Symfony demo). A function without a cycle returns
/// at once now, so straight-line functions cost the optimizer far fewer analyses than looping ones.
#[test]
fn loop_passes_skip_acyclic_functions() {
    let straight = dominance_runs_while_optimizing(&many_functions(30, false));
    let looping = dominance_runs_while_optimizing(&many_functions(30, true));
    assert!(looping > 0, "the loop fixture no longer reaches a loop pass");
    assert!(
        straight * 2 < looping,
        "acyclic functions built {straight} dominator trees against {looping} for looping ones"
    );
}

/// `count` classes with public defaults and one `get_class_vars($name)` of a computed name, which
/// lowers a case-insensitive name ladder with one rung per class.
fn many_class_vars_rungs(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..count {
        source.push_str(&format!(
            "class V{index} {{ public $a = 1; public ?string $b = null; public static $c = 'x{index}'; }}\n"
        ));
    }
    source.push_str("$n = 'V' . ($argc - 1);\necho json_encode(get_class_vars($n)), \"\\n\";\n");
    source
}

/// (locals, instructions) of the body that holds the ladder.
fn ladder_body_size(source: &str) -> (usize, usize) {
    let module = lower_source(source);
    let main = module
        .functions
        .iter()
        .find(|function| function.flags.is_main)
        .expect("a main body");
    (main.locals.len(), main.instructions.len())
}

/// Every rung of a runtime class-name ladder was lowered as a PHP expression: a `||` and two
/// calls, each of which declared hidden locals and joined the type of every local of the body,
/// so the ladder's cost grew with the square of the class count (the `get_class_vars` wrapper of
/// the Symfony demo took 22 to 34 s). A rung is a few instructions now and declares no local.
#[test]
fn class_name_ladder_rungs_add_no_locals_and_a_bounded_number_of_instructions() {
    let (small_locals, small_instructions) = ladder_body_size(&many_class_vars_rungs(40));
    let (large_locals, large_instructions) = ladder_body_size(&many_class_vars_rungs(160));
    assert_eq!(small_locals, large_locals, "a ladder rung declared locals");
    let per_rung = (large_instructions - small_instructions) / 120;
    assert!(per_rung <= 30, "a class-name ladder rung took {per_rung} instructions");
}

/// `count` functions, methods and closures that each read a local assigned on one branch only
/// (`if ($n > i) { $v = ...; } return $v;`): every read may find its binding missing, so each body
/// needs the definedness flags of its names.
fn many_maybe_missing_reads(count: usize) -> String {
    let mut source = String::from("<?php\nclass Reader {\n");
    for index in 0..count {
        source.push_str(&format!(
            "    public function m{index}(int $n) {{ if ($n > {index}) {{ $v = {index}; $w = [$n]; }} return [@$v, @$w]; }}\n"
        ));
    }
    source.push_str("}\n");
    for index in 0..count {
        source.push_str(&format!(
            "function f{index}(int $n) {{ if ($n > {index}) {{ $v = \"s{index}\"; }} $g = function () use ($n) {{ if ($n) {{ $c = 1.5; }} return @$c; }}; return [@$v, $g()]; }}\n"
        ));
    }
    source.push_str("$r = new Reader();\n");
    for index in 0..count {
        source.push_str(&format!("echo json_encode([$r->m{index}($argc), f{index}($argc)]), \"\\n\";\n"));
    }
    source
}

/// (bodies lowered, bodies lowered twice) while lowering `source`.
fn definedness_replays(source: &str) -> (usize, usize) {
    let before = crate::ir_lower::local_definedness::stats::snapshot();
    let _module = lower_source(source);
    let after = crate::ir_lower::local_definedness::stats::snapshot();
    (after.bodies - before.bodies, after.replayed - before.replayed)
}

/// A read the checker found possibly unbound gives its name the definedness flag before the first
/// lowering, so the body is lowered once. Discovering the name by lowering the body, then lowering
/// it again with the flag, doubled the lowering of every such body of a framework build; the count
/// of lowered-twice bodies must not grow with the number of bodies that read a maybe-missing local.
#[test]
fn maybe_missing_reads_are_flagged_without_lowering_the_body_twice() {
    let (small_bodies, small_replays) = definedness_replays(&many_maybe_missing_reads(10));
    let (large_bodies, large_replays) = definedness_replays(&many_maybe_missing_reads(40));
    assert!(
        large_bodies >= small_bodies + 60,
        "the fixture no longer scales with its size: {small_bodies} then {large_bodies}"
    );
    assert_eq!(small_replays, 0, "bodies lowered twice for 10 maybe-missing reads");
    assert_eq!(large_replays, 0, "bodies lowered twice for 40 maybe-missing reads");
}

/// `magic` subclasses of one `__set` base, a few plain classes with dynamic properties, and `sites`
/// functions writing a property of an untyped receiver: a runtime name with a boxed value, a
/// runtime name with an int, and a literal name.
fn dynamic_writes_over_magic_classes(magic: usize, sites: usize) -> String {
    let mut source = String::from("<?php\nclass Magic { private array $d = []; public function __set($n, $v) { $this->d[$n] = $v; } }\n");
    for index in 0..magic {
        source.push_str(&format!("class Mg{index} extends Magic {{ public int $x{index} = {index}; }}\n"));
    }
    for index in 0..3 {
        source.push_str(&format!("#[\\AllowDynamicProperties] class Pl{index} {{ public $a{index} = 1; public $name = 'n'; }}\n"));
    }
    for site in 0..sites {
        source.push_str(&format!("function w{site}($o, $n, $v) {{ $o->$n = $v; }}\n"));
        source.push_str(&format!("function i{site}($o, $n) {{ $o->$n = {site}; }}\n"));
        source.push_str(&format!("function l{site}($o, $v) {{ $o->{{'name'}} = $v; }}\n"));
    }
    source.push_str("$o = $argc > 1 ? new Mg0() : new Pl0();\n");
    for site in 0..sites {
        source.push_str(&format!("w{site}($o, 'a0', 1); i{site}($o, 'q'); l{site}($o, 2);\n"));
    }
    source
}

/// Lines of user assembly emitted for `source`.
fn emitted_lines(source: &str) -> usize {
    let module = lower_source(source);
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen").lines().count()
}

/// A dynamic property write on an untyped receiver is a call: what a site costs does not follow the
/// number of classes declaring `__set` (the tail with their guarded calls exists once per module).
#[test]
fn dynamic_write_sites_do_not_grow_with_magic_classes() {
    let per_site = |magic: usize| {
        let few = emitted_lines(&dynamic_writes_over_magic_classes(magic, 2));
        let many = emitted_lines(&dynamic_writes_over_magic_classes(magic, 12));
        (many - few) / 10
    };
    let small = per_site(10);
    let large = per_site(40);
    assert_eq!(small, large, "a site cost {small} lines with 10 magic classes, {large} with 40");
    // Three small functions: their frames and cleanups are most of it; the writes are calls.
    assert!(large < 2300, "a group of three writes costs {large} lines");
}

/// Source with `classes` unrelated classes, one by-reference `items()` family of two classes, and
/// `sites` calls of `items()` and `size()` through typed receivers.
fn by_reference_family_with_many_classes(classes: usize, sites: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..classes {
        source.push_str(&format!("class U{index} {{ public function size(): int {{ return {index}; }} }}\n"));
    }
    source.push_str("class Base { private array $a = [1]; public function &items(): array { return $this->a; } public function size(): int { return 1; } }\n");
    source.push_str("class Child extends Base { public function &items(): array { return parent::items(); } }\n");
    for site in 0..sites {
        source.push_str(&format!("function s{site}(Base $b) {{ return count($b->items()) + $b->size(); }}\n"));
    }
    source.push_str("echo s0($argc > 1 ? new Base() : new Child()), \"\\n\";\n");
    source
}

/// Reference-return adaptation of resolved method calls reads one index of the module's by-ref
/// implementations: examined candidates follow the by-ref family and the call sites, never the
/// number of classes of the module.
#[test]
fn reference_return_entries_do_not_scan_every_class() {
    let measure = |classes: usize| {
        let module = lower_source(&by_reference_family_with_many_classes(classes, 20));
        crate::codegen::REFERENCE_RETURN_INDEX_BUILDS.with(|count| count.set(0));
        crate::codegen::REFERENCE_RETURN_CANDIDATES.with(|count| count.set(0));
        crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
        (
            crate::codegen::REFERENCE_RETURN_INDEX_BUILDS.with(|count| count.get()),
            crate::codegen::REFERENCE_RETURN_CANDIDATES.with(|count| count.get()),
        )
    };
    let (small_builds, small_candidates) = measure(5);
    let (large_builds, large_candidates) = measure(200);
    assert_eq!(small_builds, 1, "index built {small_builds} times");
    assert_eq!(large_builds, 1, "index built {large_builds} times");
    assert_eq!(
        small_candidates, large_candidates,
        "candidates examined grew with the classes: {small_candidates} then {large_candidates}"
    );
    assert!(large_candidates <= 20 * 8, "{large_candidates} candidates for 20 sites");
}

/// `count` classes, each with a protected and a private static method and two runtime string or
/// array callable calls (so each class scope owns a scoped mixed-callable helper), next to public
/// static methods the scopes do not own.
fn many_scoped_static_callable_scopes(count: usize) -> String {
    let mut source = String::from("<?php\nclass P {\n");
    for index in 0..8 {
        source.push_str(&format!("    public static function p{index}(int $x): int {{ return $x + {index}; }}\n"));
    }
    source.push_str("}\n");
    let mut calls = String::new();
    for index in 0..count {
        source.push_str(&format!(
            "class K{index} {{\n  protected static function prot(int $x): int {{ return $x + {index}; }}\n  private static function priv(int $x): int {{ return $x * 2; }}\n  public function run($k) {{ $cb = $k > 100 ? [$this, 'prot'] : 'P::p' . ($k % 8); $t = $cb(1); $t += $cb(2); return $t; }}\n}}\n"
        ));
        calls.push_str(&format!("$n += (new K{index}())->run($argc);\n"));
    }
    format!("{source}$n = 0;\n{calls}echo $n, \"\\n\";\n")
}

/// Full walks over every class's static methods while generating code for `source`.
fn static_case_walks(source: &str) -> u64 {
    let module = lower_source(source);
    crate::codegen::STATIC_CASE_WALKS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    crate::codegen::STATIC_CASE_WALKS.with(|count| count.get())
}

/// A class scope's string-callable and callable-array static cases come from the module's shared
/// public list and the shared non-public list, not from a walk of every class and method per
/// scope: the scoped build used to repeat that walk once per scope.
#[test]
fn scoped_static_cases_do_not_walk_the_module_per_scope() {
    let small = static_case_walks(&many_scoped_static_callable_scopes(4));
    let large = static_case_walks(&many_scoped_static_callable_scopes(32));
    assert!(small > 0, "the fixture no longer builds static descriptor cases");
    assert_eq!(small, large, "static case walks grew with the scopes: {small} vs {large}");
}

/// Non-public static rows the scopes' reach lookups examined while generating code for `source`.
fn non_public_static_rows_examined(source: &str) -> u64 {
    let module = lower_source(source);
    crate::codegen::NON_PUBLIC_STATIC_ROWS_EXAMINED.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    crate::codegen::NON_PUBLIC_STATIC_ROWS_EXAMINED.with(|count| count.get())
}

/// A scope examines only the non-public statics it reaches (its own private ones, and the
/// protected ones of its hierarchy), not every non-public static of the module: the work grows
/// linearly with the scopes, where a scan of the whole list was quadratic.
#[test]
fn scope_static_reach_examines_only_reachable_rows() {
    let small = non_public_static_rows_examined(&many_scoped_static_callable_scopes(4));
    let large = non_public_static_rows_examined(&many_scoped_static_callable_scopes(32));
    assert!(small > 0, "the fixture no longer reaches non-public statics");
    assert!(large <= 3 * 32, "rows examined grew faster than the scopes: {large} for 32 scopes");
}

/// Subclass questions the shared ancestor chains answered while generating code for `source`,
/// with the number of times those chains were built.
fn shared_ancestor_answers(source: &str) -> (u64, u64) {
    let module = lower_source(source);
    crate::codegen::SHARED_ANCESTOR_LOOKUPS.with(|count| count.set(0));
    crate::codegen::CLASS_ANCESTOR_BUILDS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    (
        crate::codegen::SHARED_ANCESTOR_LOOKUPS.with(|count| count.get()),
        crate::codegen::CLASS_ANCESTOR_BUILDS.with(|count| count.get()),
    )
}

/// Subclass and lexical-private questions are answered from one shared ancestor table per
/// module, however many scopes ask: the table is built once, not per question.
#[test]
fn subclass_questions_share_one_ancestor_table() {
    let (lookups, builds) = shared_ancestor_answers(&many_scoped_static_callable_scopes(16));
    assert!(lookups >= 16, "the shared ancestor table answered only {lookups} questions");
    assert_eq!(builds, 1, "the ancestor chains were built {builds} times");
}

/// Declared callable name lookups, invoker default helper lookups and builds of the default
/// helper span index for `source`.
fn declared_name_and_default_counts(source: &str) -> (u64, u64, u64) {
    let module = lower_source(source);
    crate::codegen::DECLARED_NAME_INDEX_LOOKUPS.with(|count| count.set(0));
    crate::ir::CALLABLE_DEFAULT_INDEX_BUILDS.with(|count| count.set(0));
    crate::ir::CALLABLE_DEFAULT_LOOKUPS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    (
        crate::codegen::DECLARED_NAME_INDEX_LOOKUPS.with(|count| count.get()),
        crate::ir::CALLABLE_DEFAULT_LOOKUPS.with(|count| count.get()),
        crate::ir::CALLABLE_DEFAULT_INDEX_BUILDS.with(|count| count.get()),
    )
}

/// Declared callable names resolve through the module function index, and the invoker default
/// helpers through the span index built once per module shape, however many invokers ask.
#[test]
fn declared_names_and_invoker_defaults_use_the_module_indexes() {
    let mut source = String::from("<?php\nfunction take(callable $c) { return $c('ab'); }\n");
    for index in 0..24 {
        source.push_str(&format!(
            "function dflt{index}($o = new stdClass, int $n = {index}) {{ return $n; }}\n"
        ));
    }
    source.push_str("$n = 0;\n");
    for name in ["strlen", "strtoupper", "strrev", "ucfirst", "trim"] {
        source.push_str(&format!("$n += strlen((string) take('{name}'));\n"));
    }
    for index in 0..24 {
        source.push_str(&format!("$n += call_user_func($argc > 5 ? 'dflt{index}' : 'strlen', 'x');\n"));
    }
    source.push_str("echo $n, \"\\n\";\n");
    let (names, default_lookups, index_builds) = declared_name_and_default_counts(&source);
    assert!(names >= 5, "declared callable names did not reach the function index ({names})");
    assert!(default_lookups >= 1, "no invoker default reached the helper index");
    assert_eq!(index_builds, 1, "the default-helper index was built {index_builds} times");
}

/// The literal property read/write plans walk each body once and examine only property
/// instructions. Asking the body-level exemption (two name scans and a linear walk of the body's
/// locals and params) inside the instruction walk made the plan quadratic in a body's size, and
/// the serial helper phase dominated the whole build on the Symfony skeleton.
#[test]
fn literal_property_plans_visit_each_body_once_and_only_its_property_sites() {
    let mut source = String::from(
        "<?php\nfunction read_v($o) { return $o->v; }\nfunction read_w($o) { return $o->w; }\n",
    );
    for index in 0..200 {
        source.push_str(&format!(
            "function plain{index}($x) {{ $a = $x + 1; $b = $a * 2; $c = $b - 3; $d = $c / 2; $e = $d % 5; return $e + {index}; }}\n"
        ));
    }
    source.push_str("$t = read_v($argc > 0 ? new stdClass : null) + read_w($argc > 0 ? new stdClass : null);\n");
    for index in 0..200 {
        source.push_str(&format!("$t += plain{index}($argc);\n"));
    }
    source.push_str("echo $t;\n");
    let module = lower_source(&source);
    let bodies = module.functions.len() + module.class_methods.len() + module.closures.len();
    let instructions: u64 = module
        .functions
        .iter()
        .chain(&module.class_methods)
        .chain(&module.closures)
        .map(|function| function.instructions.len() as u64)
        .sum();
    crate::codegen::READ_BODIES_VISITED.with(|count| count.set(0));
    crate::codegen::READ_EXEMPT_CHECKS.with(|count| count.set(0));
    crate::codegen::READ_CANDIDATES.with(|count| count.set(0));
    crate::codegen::WRITE_BODIES_VISITED.with(|count| count.set(0));
    crate::codegen::WRITE_EXEMPT_CHECKS.with(|count| count.set(0));
    crate::codegen::WRITE_CANDIDATES.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    let read_bodies = crate::codegen::READ_BODIES_VISITED.with(|count| count.get());
    let read_exempt = crate::codegen::READ_EXEMPT_CHECKS.with(|count| count.get());
    let read_candidates = crate::codegen::READ_CANDIDATES.with(|count| count.get());
    let write_bodies = crate::codegen::WRITE_BODIES_VISITED.with(|count| count.get());
    let write_exempt = crate::codegen::WRITE_EXEMPT_CHECKS.with(|count| count.get());
    let write_candidates = crate::codegen::WRITE_CANDIDATES.with(|count| count.get());
    assert!(bodies > 200, "the fixture lowered only {bodies} bodies");
    assert!(instructions > 1_000, "the fixture lowered only {instructions} instructions");
    let bodies = bodies as u64;
    assert_eq!(read_bodies, bodies, "the read plan walked {read_bodies} bodies for {bodies} bodies");
    assert_eq!(write_bodies, bodies, "the write plan walked {write_bodies} bodies for {bodies} bodies");
    // The opcode prefilter is what keeps the walk linear in the sites: without it the plan
    // examines every instruction of every body, which is the quadratic shape this pins away.
    assert!(
        read_candidates * 10 <= instructions,
        "the read plan examined {read_candidates} of {instructions} instructions"
    );
    assert!(
        write_candidates * 10 <= instructions,
        "the write plan examined {write_candidates} of {instructions} instructions"
    );
    // The exemption is a body-level question: once per body in the plan, plus the sites the body
    // lowering asks about. One per instruction is the quadratic shape this test pins away.
    assert!(
        read_exempt <= read_bodies + read_candidates,
        "{read_exempt} read exemption checks for {read_bodies} bodies and {read_candidates} sites"
    );
    assert!(
        write_exempt <= write_bodies + write_candidates,
        "{write_exempt} write exemption checks for {write_bodies} bodies and {write_candidates} sites"
    );
}

/// A program whose function bodies each ask the pure module facts (ancestors, instance and
/// static callable targets, the `instanceof` index, the callable index): `functions` bodies, hence
/// roughly `functions / 5` parallel chunks, up to the 256 the pass caps at.
fn chunked_module_fact_program(functions: usize) -> String {
    let mut source = String::from("<?php\nclass Base { public function m($x) { return $x; } protected static function ps($x) { return $x + 1; } public static function pub($x) { return $x; } }\n");
    for index in 0..5 {
        source.push_str(
            &"class CN extends Base { public $p = N; public function m($x) { return $x + N; } protected static function prot($x) { return $x; } }\n"
                .replace("CN", &format!("C{index}"))
                .replace("N;", &format!("{index};"))
                .replace("+ N", &format!("+ {index}")),
        );
    }
    for index in 0..functions {
        source.push_str(&format!(
            "function f{index}($o, $k) {{ if ($o instanceof Base) {{ $r = $o->m($k); }} else {{ $r = 0; }} $cb = $k > 5 ? [$o, 'm'] : 'Base::pub'; $r += $cb({index}); $n = $o->p; $c = 'C' . ($k % 5); $q = new $c(); return $r + $n + $q->m(1) + strlen(call_user_func('strlen', 'abc')); }}\n"
        ));
    }
    source.push_str("$t = 0; $o = new C1();\n");
    for index in 0..functions {
        source.push_str(&format!("$t += f{index}($argc > 0 ? $o : null, $argc);\n"));
    }
    source.push_str("echo $t;\n");
    source
}

/// Module-fact constructions and parallel chunks merged while generating code for `source`.
fn module_fact_builds_and_chunks(source: &str) -> (usize, usize) {
    let module = lower_source(source);
    crate::codegen::LAST_FACT_BUILDS.with(|last| last.set(0));
    crate::codegen::CHUNKS_MERGED.with(|chunks| chunks.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    (
        crate::codegen::LAST_FACT_BUILDS.with(|last| last.get()),
        crate::codegen::CHUNKS_MERGED.with(|chunks| chunks.get()),
    )
}

/// The pure module facts (ancestors, callable targets, static and `is_a` indexes, the callable
/// index) are built once per module however many parallel chunks ask for them: a program with
/// four times the chunks constructs exactly as many facts, where each chunk used to build its own.
#[test]
fn chunks_share_the_pure_module_facts() {
    let (small_builds, small_chunks) = module_fact_builds_and_chunks(&chunked_module_fact_program(260));
    let (large_builds, large_chunks) = module_fact_builds_and_chunks(&chunked_module_fact_program(1200));
    assert!(small_chunks >= 8 && large_chunks > small_chunks, "the parallel pass did not run: {small_chunks} / {large_chunks} chunks");
    assert!(small_builds >= 3, "the fixture asked for no shared fact ({small_builds})");
    assert_eq!(small_builds, large_builds, "fact constructions grew with the chunk count ({small_chunks} -> {large_chunks} chunks)");
    assert!(large_builds <= 24, "more than one construction per fact: {large_builds}");
}

/// Every label of a body spells the body's readable name fragment, which is computed once per
/// body context instead of once per label: the labels minted while generating code for a program
/// outnumber the fragment computations many times over (they were equal when each label rebuilt
/// the fragment).
#[test]
fn labels_reuse_their_bodys_name_fragment() {
    use std::sync::atomic::Ordering::Relaxed;
    let module = lower_source(&chunked_module_fact_program(260));
    let calls_before = crate::codegen::NEXT_LABEL_CALLS.load(Relaxed);
    let builds_before = crate::codegen::LABEL_OWNER_FRAGMENT_BUILDS.load(Relaxed);
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    let calls = crate::codegen::NEXT_LABEL_CALLS.load(Relaxed) - calls_before;
    let builds = crate::codegen::LABEL_OWNER_FRAGMENT_BUILDS.load(Relaxed) - builds_before;
    assert!(calls >= 1000, "the fixture minted only {calls} labels");
    assert!(builds * 4 <= calls, "{builds} fragment computations for {calls} labels");
}

/// The callable-provenance fixed point runs only for a body that has a callable site to classify:
/// a program of plain functions used to run it twice per body (site counting and emission).
#[test]
fn callable_reachability_is_not_run_for_bodies_without_callable_sites() {
    use std::sync::atomic::Ordering::Relaxed;
    let mut source = String::from("<?php\n");
    for index in 0..400 {
        source.push_str(&format!("function g{index}($x) {{ return $x + {index}; }}\n"));
    }
    source.push_str("$t = 0;\n");
    for index in 0..400 {
        source.push_str(&format!("$t += g{index}($argc);\n"));
    }
    source.push_str("echo $t;\n");
    let module = lower_source(&source);
    let before = crate::codegen::REACHABILITY_ANALYSES.load(Relaxed);
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    let runs = crate::codegen::REACHABILITY_ANALYSES.load(Relaxed) - before;
    assert!(runs < 100, "{runs} reachability analyses for 401 bodies with no callable site");
}

/// Builds of the user-function callable table while generating code for `source`.
fn user_callable_entry_builds(source: &str) -> u64 {
    let module = lower_source(source);
    crate::codegen::USER_CALLABLE_ENTRY_BUILDS.with(|count| count.set(0));
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("codegen");
    crate::codegen::USER_CALLABLE_ENTRY_BUILDS.with(|count| count.get())
}

/// The table of user functions a runtime string callable can name is the module's, built once per
/// module shape and read by every callable table: each table used to re-sort every function and
/// re-collect the include-variant groups.
#[test]
fn user_callable_table_is_built_once_per_module_shape() {
    let small = user_callable_entry_builds(&many_scoped_static_callable_scopes(4));
    let large = user_callable_entry_builds(&many_scoped_static_callable_scopes(32));
    assert!(small > 0, "the fixture no longer builds the user function callable table");
    assert_eq!(small, large, "user callable table builds grew with the scopes: {small} vs {large}");
}
