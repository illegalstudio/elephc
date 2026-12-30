#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]

use elephc_chopper::syntax::parser::ast::Program;
use std::collections::BTreeSet;

    use elephc_core::return_alias::*;

    /// Parses one PHP fixture for return-alias summary unit tests.
    fn parse(source: &str) -> Program {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("tokenization failed");
        elephc_chopper::syntax::parser::parse(&tokens).expect("parse failed")
    }

    /// A signature removes its callee-owned parameters from a summary and keeps the others. A
    /// variadic signature cannot vouch for raw arguments past its regular parameters.
    #[test]
    fn signature_narrows_only_callee_owned_parameters() {
        let mut signature = crate::types::signatures::closure_factory_signature();
        signature.params = vec![
            ("n".to_string(), elephc_core::value_model::PhpType::Str),
            ("a".to_string(), elephc_core::value_model::PhpType::Mixed),
        ];
        signature.ref_params = vec![false, false];
        signature.return_type = elephc_core::value_model::PhpType::Mixed;
        signature.variadic = None;
        let first = ReturnArgAlias::parameter(0);
        assert_eq!(ReturnArgAlias::Unknown.narrowed_by_signature(&signature), first);
        assert_eq!(first.narrowed_by_signature(&signature), first);
        assert_eq!(
            ReturnArgAlias::parameter(1).narrowed_by_signature(&signature),
            ReturnArgAlias::None
        );
        signature.variadic = Some("rest".to_string());
        assert_eq!(
            ReturnArgAlias::Unknown.narrowed_by_signature(&signature),
            ReturnArgAlias::Unknown
        );
    }

    /// Verifies a locally-created array remains independent through loop appends.
    #[test]
    fn fresh_local_array_does_not_alias_method_parameters() {
        let program = parse(
            "<?php class S { function scan(array $input): array { $out = []; foreach ($input as $v) { $out[] = $v; } return $out; } }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.method("S", "scan"), Some(&ReturnArgAlias::None));
    }

    /// The current Fiber's fresh boxed result cannot reuse a default argument's storage.
    #[test]
    fn current_fiber_result_is_independent_of_callable_parameters() {
        let program = parse("<?php class CurrentFiberFactory { \
            function instance(mixed $argument): mixed { return \\Fiber::getCurrent(); } \
            static function stat(mixed $argument): mixed { return fIbEr::GETCURRENT(); } }");
        let summaries = collect_return_alias_summaries(&program);
        for method in ["instance", "stat"] {
            assert_eq!(summaries.method("CurrentFiberFactory", method), Some(&ReturnArgAlias::None));
        }
    }

    /// Verifies `implode()` returns storage independent of a method's string parameters.
    #[test]
    fn implode_return_is_independent_of_callable_parameters() {
        let program = parse(
            "<?php class H { function join(string $left, string $right): string { $parts = [$left, $right]; return implode('', $parts); } }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.method("H", "join"), Some(&ReturnArgAlias::None));
    }

    /// Verifies a scratch-backed HTML escape result cannot alias its string parameter.
    #[test]
    fn htmlspecialchars_return_is_independent_of_callable_parameters() {
        let program = parse(
            "<?php class E { function escape(string $value): string { return htmlspecialchars($value); } }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.method("E", "escape"), Some(&ReturnArgAlias::None));
    }

    /// Verifies direct parameter passthrough records only the returned parameter.
    #[test]
    fn passthrough_records_the_aliased_parameter() {
        let program = parse("<?php function choose(array $a, array $b): array { return $b; }");
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(
            summaries.function("choose"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([1])))
        );
    }

    /// Verifies a string offset write makes a `string` parameter (or a local copy of one) fresh.
    ///
    /// `$w[0] = "X"` builds a new string, so returning `$w` no longer hands back the caller's
    /// argument; claiming the passthrough leaked one string per call. An array parameter keeps
    /// its previous provenance.
    #[test]
    fn string_offset_write_makes_a_string_parameter_fresh() {
        let program = parse(
            "<?php function up(string $w): string { $w[0] = 'X'; return $w; } function copy(string $w): string { $x = $w; $x[0] = 'X'; return $x; } function arr(array $a): array { $a[0] = 1; return $a; }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.function("up"), Some(&ReturnArgAlias::None));
        assert_eq!(summaries.function("copy"), Some(&ReturnArgAlias::None));
        assert_eq!(
            summaries.function("arr"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([0])))
        );
    }

    /// Verifies a string offset assignment expression returns fresh storage, not its value.
    ///
    /// `($s[0] = $v)` on a string (or a boxed local that may hold one) evaluates to a new
    /// one-byte string in an owned temporary; claiming `$v`'s passthrough leaked it once per
    /// call. An array element write still evaluates to the value, so it keeps the claim, and
    /// so does a local whose last binding was not a string.
    #[test]
    fn string_offset_assignment_expression_result_is_fresh() {
        let program = parse(
            "<?php function lit(string $v) { $s = 'abc'; return ($s[0] = $v); } function via(string $s, string $v) { $r = ($s[0] = $v); return $r; } function boxed(mixed $s, string $v) { return ($s[0] = $v); } function untyped($s, $v) { return ($s[0] = $v); } function arr(array $a, array $v) { return ($a[0] = $v); } function rebound(mixed $s, array $v) { $s = [1]; return ($s[0] = $v); }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.function("lit"), Some(&ReturnArgAlias::None));
        assert_eq!(summaries.function("via"), Some(&ReturnArgAlias::None));
        assert_eq!(summaries.function("boxed"), Some(&ReturnArgAlias::None));
        assert_eq!(summaries.function("untyped"), Some(&ReturnArgAlias::None));
        assert_eq!(
            summaries.function("arr"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([1])))
        );
        assert_eq!(
            summaries.function("rebound"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([1])))
        );
    }

    /// Verifies property and nested-element reads never claim fresh storage,
    /// because either can expose refcounted payloads stored from an argument.
    #[test]
    fn indirect_storage_reads_remain_conservative() {
        let program = parse(
            "<?php class S { public array $saved = []; function property(array $input): array { $this->saved = $input; return $this->saved; } function element(array $input): array { return $input[0]; } }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(
            summaries.method("S", "property"),
            Some(&ReturnArgAlias::Unknown)
        );
        assert_eq!(
            summaries.method("S", "element"),
            Some(&ReturnArgAlias::Unknown)
        );
    }

    /// Verifies a bare `string` parameter keeps its passthrough through a `(string)` cast.
    ///
    /// This is the one cast `lower_cast` elides: the parameter already has a bare `Str` slot,
    /// so the cast compiles to nothing and the result IS the caller's string.
    #[test]
    fn string_cast_over_a_string_parameter_is_a_borrow() {
        let program = parse("<?php function f(string $s): string { return (string)$s; }");
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(
            summaries.function("f"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([0])))
        );
    }

    /// Verifies the wrappers that produce no value of their own stay transparent.
    ///
    /// `@$s` and an already-elided inner `(string)` both leave the same bare `Str` behind, so
    /// `lower_cast` still elides the outer cast. Failing to see through them would call a
    /// borrowed result independent, and the caller would free its own argument.
    #[test]
    fn string_cast_sees_through_suppression_and_a_nested_cast() {
        let program = parse(
            "<?php function suppressed(string $s): string { return (string)@$s; } function nested(string $s): string { return (string)(string)$s; }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(
            summaries.function("suppressed"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([0])))
        );
        assert_eq!(
            summaries.function("nested"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([0])))
        );
    }

    /// A string-slot assignment returns its source, while a boxed target requires a cast copy.
    #[test]
    fn string_cast_sees_through_assignment_expression() {
        let program = parse(
            "<?php function assign(string $a, string $b): string { return (string)($a = $b); } function widened(string $a, mixed $b): string { return (string)($a = $b); } function boxed(mixed $a, string $b): string { return (string)($a = $b); } function element(array $a, string $b): string { return (string)($a[0] = $b); } function incremented(string $a, string $b): string { ++$a; return (string)($a = $b); }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(
            summaries.function("assign"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([1])))
        );
        assert_eq!(summaries.function("widened"), Some(&ReturnArgAlias::None));
        assert_eq!(summaries.function("boxed"), Some(&ReturnArgAlias::None));
        assert_eq!(
            summaries.function("element"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([1])))
        );
        assert_eq!(summaries.function("incremented"), Some(&ReturnArgAlias::None));
    }

    /// Verifies every parameter spelling other than exactly `string` makes the cast COPY.
    ///
    /// `mixed`, `?string` and `string|int` are all boxed slots, so `lower_cast` emits `Op::Cast`
    /// and the result is a fresh allocation the caller owns. Reporting a borrow here is the
    /// per-call leak issue #700 was filed for.
    #[test]
    fn string_cast_over_a_boxed_parameter_is_a_copy() {
        let program = parse(
            "<?php function anything(mixed $v): string { return (string)$v; } function nullable(?string $v): string { return (string)$v; } function union(string|int $v): string { return (string)$v; }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.function("anything"), Some(&ReturnArgAlias::None));
        assert_eq!(summaries.function("nullable"), Some(&ReturnArgAlias::None));
        assert_eq!(summaries.function("union"), Some(&ReturnArgAlias::None));
    }

    /// Verifies a `string` parameter loses the passthrough as soon as it is widened.
    ///
    /// The declaration says what the slot began as, not what it holds now: assigning a `mixed`
    /// parameter into `$a` boxes it, and the cast allocates from there on. Assigning another
    /// bare `Str` keeps the slot, and the summary then names the SOURCE parameter.
    #[test]
    fn assigning_a_string_parameter_decides_the_passthrough_by_source() {
        let program = parse(
            "<?php function widened(string $a, mixed $b): string { $a = $b; return (string)$a; } function kept(string $a, string $b): string { $a = $b; return (string)$a; }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.function("widened"), Some(&ReturnArgAlias::None));
        assert_eq!(
            summaries.function("kept"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([1])))
        );
    }

    /// Verifies a slot only stays a bare `Str` when it is one on EVERY path into the cast.
    ///
    /// The widening happens on one branch of the `if`, so the merge has to intersect the two
    /// sets. Keeping the union would elide the cast on the widened path and leak a copy there.
    #[test]
    fn a_branch_that_widens_the_slot_removes_it_after_the_merge() {
        let program = parse(
            "<?php function maybe(string $a, mixed $b, bool $c): string { if ($c) { $a = $b; } return (string)$a; }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.function("maybe"), Some(&ReturnArgAlias::None));
    }

    /// Verifies binding a `string` parameter by reference drops its bare `Str` slot.
    ///
    /// A `&` write is not an assignment statement the pass can see, so the slot could widen
    /// behind its back; the name leaves the set the moment the reference is taken. The cast
    /// therefore allocates and the result is the caller's to release, even though the name's
    /// provenance itself became `Unknown` at the same point.
    #[test]
    fn a_reference_binding_drops_the_str_slot() {
        let program = parse(
            "<?php function aliased(string $a, mixed $b): string { $a = &$b; return (string)$a; }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.function("aliased"), Some(&ReturnArgAlias::None));
    }

    /// Verifies switch fallthrough and catch entry cannot hide a parameter alias
    /// written along a predecessor path that the lightweight CFG does not model.
    #[test]
    fn fallthrough_and_exception_joins_remain_conservative() {
        let program = parse(
            "<?php function switched(array $input): array { $out = []; switch (1) { case 1: $out = $input; case 2: return $out; } return []; } function caught(array $input): array { $out = []; try { $out = $input; throw new Exception(); } catch (Exception $e) { return $out; } }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(
            summaries.function("switched"),
            Some(&ReturnArgAlias::Unknown)
        );
        assert_eq!(
            summaries.function("caught"),
            Some(&ReturnArgAlias::Unknown)
        );
    }

    /// Verifies a call to a summarized function maps the callee's aliased parameters back
    /// onto the caller's arguments, and a fresh callee result stays fresh.
    #[test]
    fn calls_compose_their_callee_summaries() {
        let program = parse(
            "<?php function id(array $a): array { return $a; } function fresh(array $a): array { return []; } function second(array $x, array $y): array { return id($y); } function built(array $x): array { return fresh($x); } class K { static function pick(array $a, array $b): array { return $b; } } function viaStatic(array $x, array $y): array { return K::pick($y, $x); }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(
            summaries.function("second"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([1])))
        );
        assert_eq!(summaries.function("built"), Some(&ReturnArgAlias::None));
        assert_eq!(
            summaries.function("viaStatic"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([0])))
        );
    }

    /// Verifies a call nobody summarized still makes the result conservative.
    #[test]
    fn calls_to_unsummarized_functions_remain_conservative() {
        let program = parse("<?php function g(array $a): array { return array_reverse_unknown($a); }");
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.function("g"), Some(&ReturnArgAlias::Unknown));
    }

    /// Verifies recursion reaches the least fixed point: a self-call adds nothing, and the
    /// parameter a base case returns is still recorded through the recursive path.
    #[test]
    fn recursion_reaches_the_least_fixed_point() {
        let program = parse(
            "<?php function down(array $a, int $n): array { if ($n > 0) { return down($a, $n - 1); } return []; } function keep(array $a, array $b, int $n): array { if ($n > 0) { return keep($b, $a, $n - 1); } return $a; } function even(array $a, int $n): array { if ($n > 0) { return odd($a, $n - 1); } return []; } function odd(array $a, int $n): array { return even($a, $n); }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.function("down"), Some(&ReturnArgAlias::None));
        // The swap makes either argument reachable as the returned `$a`.
        assert_eq!(
            summaries.function("keep"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([0, 1])))
        );
        assert_eq!(summaries.function("even"), Some(&ReturnArgAlias::None));
        assert_eq!(summaries.function("odd"), Some(&ReturnArgAlias::None));
    }

    /// Verifies a scalar or void return can never alias an argument, whatever the body returns.
    #[test]
    fn scalar_returns_never_alias() {
        let program = parse(
            "<?php function first(array $a): bool { return $a[0]; } function size(array $a): int { return $a[0]; } function none(array $a): void { return; }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.function("first"), Some(&ReturnArgAlias::None));
        assert_eq!(summaries.function("size"), Some(&ReturnArgAlias::None));
        assert_eq!(summaries.function("none"), Some(&ReturnArgAlias::None));
    }

    /// Verifies a bare string parameter returned as `mixed` is boxed into fresh storage,
    /// while an untyped parameter returned the same way still aliases its argument.
    #[test]
    fn a_string_parameter_returned_as_mixed_is_a_copy() {
        let program = parse(
            "<?php function boxed(string $s): mixed { return $s; } function loose($s): mixed { return $s; }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(summaries.function("boxed"), Some(&ReturnArgAlias::None));
        assert_ne!(summaries.function("loose"), Some(&ReturnArgAlias::None));
    }

    /// Verifies storing into a property does not forget which parameter a local aliases.
    #[test]
    fn a_property_store_keeps_local_aliases() {
        let program = parse(
            "<?php class P { public array $p = []; function f(array $a, array $b): array { $kept = $b; $this->p = $a; return $kept; } }",
        );
        let summaries = collect_return_alias_summaries(&program);
        assert_eq!(
            summaries.method("P", "f"),
            Some(&ReturnArgAlias::Parameters(BTreeSet::from([1])))
        );
    }
