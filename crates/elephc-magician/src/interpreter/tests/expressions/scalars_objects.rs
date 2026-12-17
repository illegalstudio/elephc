//! Purpose:
//! Interpreter tests for scalar expressions, echo/print, object calls, and
//! runtime constructor argument handling.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - These cases assert EvalIR expression execution against fake runtime values.

use super::super::super::*;
use super::super::support::*;

/// Verifies simple variable compound assignments read, compute, and write the scope value.
#[test]
fn execute_program_evaluates_compound_assignments() {
    let program =
        parse_fragment(br#"$x = 2; $x += 3; $x *= 4; $x -= 5; $s = "v"; $s .= $x; echo $s;"#)
            .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let _ = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    let x = scope.visible_cell("x").expect("scope should contain x");

    assert_eq!(values.output, "v15");
    assert_eq!(values.get(x), FakeValue::Int(15));
}

/// Verifies null-coalescing assignment writes missing targets and keeps later defaults lazy.
#[test]
fn execute_program_evaluates_null_coalesce_assignment_lazily() {
    let program = parse_fragment(
        br#"$x ??= print "R"; $x ??= print "bad"; echo ":"; echo $x; $items = []; $items[0]["nested"] ??= 4; $items[0]["nested"] ??= print "bad"; return $items[0]["nested"];"#,
    )
    .expect("parse null-coalescing assignments");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values)
        .expect("execute null-coalescing assignments");

    assert_eq!(values.output, "R:1");
    assert_eq!(values.get(result), FakeValue::Int(4));
    let x = scope.visible_cell("x").expect("scope should contain x");
    assert_eq!(values.get(x), FakeValue::Int(1));
}

/// Verifies a compound assignment expression returns and stores the computed value.
#[test]
fn execute_program_evaluates_compound_assignment_expression() {
    let program = parse_fragment(
        b"$x = 1; $result = ($x += 2); $outer = $inner = 3; return $x + $result + $outer + $inner;",
    )
        .expect("parse compound assignment expression");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values)
        .expect("execute compound assignment expression");

    assert_eq!(values.get(result), FakeValue::Int(12));
    let x = scope.visible_cell("x").expect("scope should contain x");
    assert_eq!(values.get(x), FakeValue::Int(3));
}

/// Verifies array `+=` keeps left keys and appends only missing right keys.
#[test]
fn execute_program_evaluates_array_union_compound_assignment() {
    let program = parse_fragment(
        br#"$options = ["keep" => "left"]; $options += ["keep" => "right", "project_dir" => "/tmp"]; return $options["keep"] . ":" . $options["project_dir"];"#,
    )
    .expect("parse array union compound assignment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values)
        .expect("execute array union compound assignment");

    assert_eq!(
        values.get(result),
        FakeValue::String("left:/tmp".to_string())
    );
}

/// Verifies array-element concatenation assignments work in statements and `for` update clauses.
#[test]
fn execute_program_evaluates_array_element_concat_assignment() {
    let program = parse_fragment(
        br#"
$info = ["message" => "first"];
$info["message"] .= " second";
for ($i = 0; $i < 1; $info["message"] .= "!") {
    $i += 1;
}
return $info["message"];
"#,
    )
    .expect("parse array element concatenation assignment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values)
        .expect("execute array element concatenation assignment");

    assert_eq!(
        values.get(result),
        FakeValue::String("first second!".to_string())
    );
}

/// Verifies coalesce and union writes reach an implicitly aliased superglobal array.
#[test]
fn execute_program_writes_compound_assignment_through_superglobal_alias() {
    let program = parse_fragment(
        br#"
$_SERVER["APP_RUNTIME_OPTIONS"] ??= [];
$result = $_SERVER["APP_RUNTIME_OPTIONS"] += [
    "project_dir" => "/tmp",
];
return $result["project_dir"];
"#,
    )
    .expect("parse superglobal compound assignments");
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let mut global_scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let server = values.assoc_new(1).expect("create fake server array");
    global_scope.set("_SERVER", server, ScopeCellOwnership::Borrowed);
    context.set_global_scope(&mut global_scope);
    scope.mark_global_alias_to("_SERVER", "_SERVER");

    let result = execute_program_with_context(
        &mut context,
        &program,
        &mut scope,
        &mut values,
    )
    .expect("execute superglobal compound assignments");

    assert_eq!(values.get(result), FakeValue::String("/tmp".to_string()));
}

/// Verifies short array destructuring stores positional values in source order.
#[test]
fn execute_program_evaluates_short_array_destructuring() {
    let program = parse_fragment(b"[$left, $right] = [2, 3]; return $left + $right;")
        .expect("parse short array destructuring");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values)
        .expect("execute short array destructuring");

    assert_eq!(values.get(result), FakeValue::Int(5));
}

/// Verifies a nested array assignment expression autovivifies and writes through its root.
#[test]
fn execute_program_evaluates_nested_array_assignment() {
    let program = parse_fragment(
        br#"$items = []; $items["outer"]["inner"] = 4; return $items["outer"]["inner"];"#,
    )
    .expect("parse nested array assignment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values)
        .expect("execute nested array assignment");

    assert_eq!(values.get(result), FakeValue::Int(4));
}

/// Verifies assignment on the right of `??` and both ternary branches binds to that operand,
/// matching PHP's grammar quirk (`$a ?? $b = 1` is `$a ?? ($b = 1)`).
#[test]
fn execute_program_parses_assignment_on_coalesce_and_ternary_rhs() {
    let program = parse_fragment(
        br#"$value = null; $first = 0;
$coalesced = $value ?? $first = 1;
$flag = true; $second = 0;
$then_assigned = $flag ? $second = 2 : 3;
$third = 0;
$else_skipped = $flag ? 4 : $third = 5;
return $coalesced . ":" . $first . ":" . $then_assigned . ":" . $second . ":" . $else_skipped . ":" . $third;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.get(result),
        FakeValue::String("1:1:2:2:4:0".to_string())
    );
}
/// Verifies division and modulo evaluate through fake runtime numeric hooks.
#[test]
fn execute_program_evaluates_division_and_modulo() {
    let program = parse_fragment(br#"$x = 20; $x /= 2; $x %= 6; echo $x; return 9 / 2;"#)
        .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    let x = scope.visible_cell("x").expect("scope should contain x");

    assert_eq!(values.output, "4");
    assert_eq!(values.get(x), FakeValue::Int(4));
    assert_eq!(values.get(result), FakeValue::Float(4.5));
}
/// Verifies exponentiation evaluates through fake runtime numeric hooks.
#[test]
fn execute_program_evaluates_exponentiation() {
    let program = parse_fragment(
        br#"$x = 2; $x **= 3; echo $x; echo ":"; echo -2 ** 2; return 2 ** 3 ** 2;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    let x = scope.visible_cell("x").expect("scope should contain x");

    assert_eq!(values.output, "8:-4");
    assert_eq!(values.get(x), FakeValue::Float(8.0));
    assert_eq!(values.get(result), FakeValue::Float(512.0));
}
/// Verifies bitwise and shift operators evaluate through fake runtime hooks.
#[test]
fn execute_program_evaluates_bitwise_and_shift_ops() {
    let program = parse_fragment(
        br#"$x = 6; $x &= 3; echo $x; echo ":";
$x = 4; $x |= 1; echo $x; echo ":";
$x = 7; $x ^= 3; echo $x; echo ":";
$x = 1; $x <<= 5; echo $x; echo ":";
$x = 64; $x >>= 3; echo $x; echo ":";
echo ~0; echo ":"; echo -16 >> 2;
return (1 << 4) | ((16 >> 2) ^ (3 & 1));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "2:5:4:32:8:-1:-4");
    assert_eq!(values.get(result), FakeValue::Int(21));
}
/// Verifies simple variable increment and decrement statements update the scope value.
#[test]
fn execute_program_evaluates_inc_dec_statements() {
    let program = parse_fragment(br#"$i = 1; $i++; ++$i; $i--; --$i; echo $i;"#)
        .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let _ = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    let i = scope.visible_cell("i").expect("scope should contain i");

    assert_eq!(values.output, "1");
    assert_eq!(values.get(i), FakeValue::Int(1));
}
/// Verifies a null decrement keeps the scope value null and records PHP's warning.
#[test]
fn execute_program_preserves_null_decrement() {
    let program = parse_fragment(
        br#"$n = null; $n--; --$n; echo ($n === null ? "n" : "x");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let _ = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    let n = scope.visible_cell("n").expect("scope should contain n");

    assert_eq!(values.output, "n");
    assert_eq!(values.get(n), FakeValue::Null);
    assert_eq!(
        values
            .warnings
            .iter()
            .filter(|warning| warning.contains("Decrement on type null has no effect"))
            .count(),
        2
    );
}
/// Verifies a bool step keeps the scope value unchanged and records PHP 8's warning.
#[test]
fn execute_program_preserves_bool_steps() {
    let program = parse_fragment(
        br#"$b = true; $b--; ++$b; $f = false; $f++; echo ($b === true && $f === false ? "b" : "x");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let _ = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    let b = scope.visible_cell("b").expect("scope should contain b");

    assert_eq!(values.output, "b");
    assert_eq!(values.get(b), FakeValue::Bool(true));
    assert_eq!(
        values
            .warnings
            .iter()
            .filter(|warning| warning.contains("on type bool has no effect"))
            .count(),
        3
    );
}
/// Verifies string steps follow PHP's string rules: perl-style carry for `++`, numeric strings
/// step numerically, `""` steps to `"1"` or `-1`, and `--` leaves other strings unchanged.
#[test]
fn execute_program_steps_strings_like_php() {
    let program = parse_fragment(
        br#"$a = "Az"; $a++; $z = "zz"; $z++; $c = "a9"; $c++; $h = "a-"; $h++; $e = ""; $e--; $o = ""; $o++; $d = "abc"; $d--; $n = "9"; $n++; echo "$a,$z,$c,$h,$e,$o,$d,$n";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let _ = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "Ba,aaa,b0,a-,-1,1,abc,10");
}
/// Verifies echo and unset operate through runtime hooks and scope metadata.
#[test]
fn execute_program_echoes_and_unsets_scope_value() {
    let program =
        parse_fragment(br#"echo "hi" . $name; unset($name);"#).expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let name = values.string(" Ada").expect("create fake string");
    scope.set("name", name, ScopeCellOwnership::Owned);

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "hi Ada");
    assert_eq!(values.get(result), FakeValue::Null);
    assert!(scope.entry("name").expect("unset marker").flags().unset);
}
/// Verifies comma-separated echo expressions are executed in source order.
#[test]
fn execute_program_echoes_comma_list() {
    let program = parse_fragment(br#"echo "a", $b, "c";"#).expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let b = values.string("b").expect("create fake string");
    scope.set("b", b, ScopeCellOwnership::Owned);

    let _ = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "abc");
}
/// Verifies print writes output and returns integer 1.
#[test]
fn execute_program_print_returns_one() {
    let program = parse_fragment(br#"return print "p";"#).expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "p");
    assert_eq!(values.get(result), FakeValue::Int(1));
}
/// Verifies eval property reads and writes dispatch through runtime hooks.
#[test]
fn execute_program_reads_and_writes_object_property() {
    let program = parse_fragment(br#"$this->x = $this->x + 1; return $this->x;"#)
        .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let x = values.int(1).expect("create fake int");
    let properties = vec![("x".to_string(), x)];
    let object = values.alloc(FakeValue::Object(properties));
    scope.set("this", object, ScopeCellOwnership::Borrowed);

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.get(result), FakeValue::Int(2));
    assert_eq!(
        values
            .property_get(object, "x")
            .map(|value| values.get(value))
            .expect("property should be readable"),
        FakeValue::Int(2)
    );
}
/// Verifies eval method calls dispatch through the runtime method hook.
#[test]
fn execute_program_calls_object_method() {
    let program = parse_fragment(br#"return $this->answer();"#).expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let object = values.alloc(FakeValue::Object(Vec::new()));
    scope.set("this", object, ScopeCellOwnership::Borrowed);

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.get(result), FakeValue::Int(42));
}
/// Verifies eval method calls forward evaluated arguments to the runtime hook.
#[test]
fn execute_program_calls_object_method_with_argument() {
    let program = parse_fragment(br#"return $this->add_x(5);"#).expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let x = values.int(7).expect("create fake int");
    let properties = vec![("x".to_string(), x)];
    let object = values.alloc(FakeValue::Object(properties));
    scope.set("this", object, ScopeCellOwnership::Borrowed);

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.get(result), FakeValue::Int(12));
}
/// Verifies eval method calls forward multiple evaluated arguments to the runtime hook.
#[test]
fn execute_program_calls_object_method_with_two_arguments() {
    let program = parse_fragment(br#"return $this->add2_x(5, 6);"#).expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let x = values.int(7).expect("create fake int");
    let properties = vec![("x".to_string(), x)];
    let object = values.alloc(FakeValue::Object(properties));
    scope.set("this", object, ScopeCellOwnership::Borrowed);

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.get(result), FakeValue::Int(18));
}
/// Verifies eval method calls forward numerically unpacked arguments.
#[test]
fn execute_program_calls_object_method_with_spread_arguments() {
    let program =
        parse_fragment(br#"return $this->add2_x(...[5, 6]);"#).expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let x = values.int(7).expect("create fake int");
    let properties = vec![("x".to_string(), x)];
    let object = values.alloc(FakeValue::Object(properties));
    scope.set("this", object, ScopeCellOwnership::Borrowed);

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.get(result), FakeValue::Int(18));
}
/// Verifies eval object construction dispatches through runtime hooks.
#[test]
fn execute_program_constructs_named_object() {
    let program = parse_fragment(br#"return new Box();"#).expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.get(result), FakeValue::Object(Vec::new()));
}
/// Verifies eval object construction passes constructor arguments through runtime hooks.
#[test]
fn execute_program_constructs_named_object_with_args() {
    let program = parse_fragment(br#"return new Box(1);"#).expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    let FakeValue::Object(properties) = values.get(result) else {
        panic!("expected fake object");
    };
    let x = FakeOps::object_property(&properties, "x").expect("constructor should set x");

    assert_eq!(values.get(x), FakeValue::Int(1));
}

/// Verifies dynamic construction resolves an array-held class name before its arguments.
#[test]
fn execute_program_constructs_array_element_dynamic_class_with_args() {
    let program = parse_fragment(
        br#"$classes = ["box" => "Box"]; return new $classes["box"](1);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    let FakeValue::Object(properties) = values.get(result) else {
        panic!("expected fake object");
    };
    let x = FakeOps::object_property(&properties, "x").expect("constructor should set x");

    assert_eq!(values.get(x), FakeValue::Int(1));
}

/// Verifies eval object construction binds registered AOT constructor named arguments.
#[test]
fn execute_program_constructs_named_object_with_registered_named_args() {
    let program = parse_fragment(br#"$box = new KnownClass(value: 9); return $box->read_x();"#)
        .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    let mut signature = NativeCallableSignature::new(1);
    assert!(signature.set_param_name(0, "value"));
    assert!(context.define_native_constructor_signature("KnownClass", signature));
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("registered constructor named args should bind");

    assert_eq!(values.get(result), FakeValue::Int(9));
}

/// Verifies a dynamic child binds named constructor arguments from its declaring AOT ancestor.
#[test]
fn execute_program_constructs_dynamic_child_with_inherited_constructor_signature() {
    let program = parse_fragment(
        br#"class EvalInheritedRuntimeChild extends KnownClass {}
$box = new EvalInheritedRuntimeChild(value: 9);
return $box->read_x();"#,
    )
    .expect("parse inherited runtime constructor source");
    let mut context = ElephcEvalContext::new();
    assert!(context.define_native_class_parent("KnownClass", "KnownConstructorOwner"));
    let mut signature = NativeCallableSignature::new(1);
    assert!(signature.set_param_name(0, "value"));
    assert!(context.define_native_constructor_signature("KnownConstructorOwner", signature));
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("inherited constructor signature should bind named args");

    assert_eq!(values.get(result), FakeValue::Int(9));
}

/// Verifies runtime/AOT constructor fallback honors by-reference parameter metadata.
#[test]
fn execute_program_rejects_runtime_constructor_by_ref_temporary_arg() {
    let program = parse_fragment(br#"$box = new KnownClass(9); return $box->read_x();"#)
        .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    let mut signature = NativeCallableSignature::new(1);
    assert!(signature.set_param_name(0, "value"));
    assert!(signature.set_param_by_ref(0, true));
    assert!(context.define_native_constructor_signature("KnownClass", signature));
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let err = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect_err("literal cannot satisfy a constructor by-reference parameter");

    assert_eq!(err, EvalStatus::RuntimeFatal);
}

/// Verifies runtime/AOT constructor fallback writes coerced by-reference args back.
#[test]
fn execute_program_writes_back_runtime_constructor_by_ref_type_coercion() {
    let program = parse_fragment(
        br#"$value = "9";
$box = new KnownClass($value);
echo $box->read_x();
return $value;"#,
    )
    .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    let mut signature = NativeCallableSignature::new(1);
    assert!(signature.set_param_name(0, "value"));
    assert!(signature.set_param_type(
        0,
        EvalParameterType::new(vec![EvalParameterTypeVariant::Int], false)
    ));
    assert!(signature.set_param_by_ref(0, true));
    assert!(context.define_native_constructor_signature("KnownClass", signature));
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("registered constructor by-ref coercion should bind");

    assert_eq!(values.output, "9");
    assert_eq!(values.get(result), FakeValue::Int(9));
}

/// Verifies AOT constructor by-reference writeback still runs when construction fatals.
#[test]
fn execute_program_writes_back_runtime_constructor_by_ref_before_fatal() {
    let program = parse_fragment(
        br#"$value = "9";
new KnownFailingConstructor($value);"#,
    )
    .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    let mut signature = NativeCallableSignature::new(1);
    assert!(signature.set_param_name(0, "value"));
    assert!(signature.set_param_type(
        0,
        EvalParameterType::new(vec![EvalParameterTypeVariant::Int], false)
    ));
    assert!(signature.set_param_by_ref(0, true));
    assert!(context.define_native_constructor_signature("KnownFailingConstructor", signature));
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let err = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect_err("failing constructor should abort after argument binding");
    let value = scope
        .entry("value")
        .expect("caller variable should remain visible")
        .cell();

    assert_eq!(err, EvalStatus::RuntimeFatal);
    assert_eq!(values.get(value), FakeValue::Int(9));
}
