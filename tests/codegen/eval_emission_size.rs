//! Purpose:
//! Pins how much assembly an opaque `eval($code)` program emits, and that the pieces which used
//! to be written out once per parameter of every descriptor invoker are shared routines.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval eval_emission_size`.
//!
//! Key details:
//! - Counters only (bytes, lines, bodies), never wall-clock time. The ceilings carry headroom
//!   over the measured value, so a failure means a per-parameter or per-name emission came back.
//! - The fixture is opaque: the fragment is unknown to the compiler, so the whole builtin and
//!   prelude catalog gets descriptor invokers.
//! - Behaviour of the shared refusal routine is covered by the callable `TypeError` test below.

use crate::support::*;

/// Opaque eval whose string the compiler cannot see.
const OPAQUE_EVAL: &str = "<?php\n$code = $argc > 0 ? 'return 1 + 2;' : '';\necho eval($code), \"\\n\";\n";

/// Compiles `source` to user assembly through the library pipeline.
fn user_assembly(source: &str, tag: &str) -> String {
    let dir = make_cli_test_dir(tag);
    let (user_asm, _runtime_asm, _libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    user_asm
}

/// Counts the emitted descriptor invoker bodies, i.e. labels `..._callable_invoker_<n>:`.
fn invoker_bodies(asm: &str) -> usize {
    asm.lines()
        .filter(|line| {
            line.ends_with(':')
                && !line.starts_with('L')
                && line.rsplit_once("callable_invoker_").is_some_and(|(_, tail)| {
                    tail.trim_end_matches(':').bytes().all(|byte| byte.is_ascii_digit())
                })
        })
        .count()
}

/// The opaque-eval program stays under a fixed assembly size and shares its argument refusal.
#[test]
fn test_opaque_eval_assembly_stays_small_and_shares_argument_refusal() {
    let asm = user_assembly(OPAQUE_EVAL, "elephc_eval_emission_size");
    // Measured 113.5 MB / 3.71 M lines on 0.27.12 after the refusal routine was shared
    // (160 MB / 5.48 M lines before it).
    // Measured 101.4 MB / 3.29 M lines once the native inventory became table rows.
    assert!(asm.len() < 104_000_000, "opaque eval emitted {} bytes", asm.len());
    assert!(asm.lines().count() < 3_400_000, "opaque eval emitted {} lines", asm.lines().count());
    // The native inventory registration is a table of rows replayed by one runtime routine,
    // not 15,000 straight-line calls (14,933 before).
    let inline_registrations = asm
        .lines()
        .filter(|line| {
            let line = line.trim_start();
            (line.starts_with("bl ") || line.starts_with("call ")) && line.contains("eval_register_native")
        })
        .count();
    assert!(inline_registrations < 100, "{inline_registrations} inline inventory registration calls");
    assert!(asm.matches("__rt_eval_register_rows").count() >= 1, "inventory rows must be replayed by the shared routine");
    // Owner release, boundary pop and operand-record unlink are shared runtime routines: the
    // invokers only call them (3159 inline guarded cleanup calls before).
    assert!(
        asm.matches("__rt_cleanup_invoke").count() < 100,
        "{} inline guarded cleanup calls",
        asm.matches("__rt_cleanup_invoke").count()
    );
    assert!(
        asm.matches("__elephc_invoker_args_abort").count() > 100
            && asm.matches("\n__elephc_invoker_args_abort:\n").count() == 1,
        "the argument-container abort must be one module-level routine"
    );
    // The ref-cell decode is one routine, not a copy per by-value Mixed argument.
    assert_eq!(
        asm.matches("shared invoker ref-cell value materialization").count(),
        1,
        "the ref-cell value decode must be one module-level routine"
    );
    assert!(
        asm.matches("_invoker_ref_not_tagged_scalar_").count() <= 4,
        "{} inline ref-cell decodes",
        asm.matches("_invoker_ref_not_tagged_scalar_").count()
    );
    assert_eq!(
        asm.matches("\n__elephc_invoker_refuse_argument:\n").count(),
        1,
        "the scalar argument refusal must be one module-level routine"
    );
    // Before the routine was shared, every scalar parameter of every invoker carried its own
    // eleven-arm type-name ladder (an unbox call plus ten `cmp`/`b.eq` pairs naming a tag).
    assert!(
        asm.matches("_scalar_param_tag_").count() == 0,
        "per-parameter tag arms came back into the invokers"
    );
    // Measured 1,235 bodies; the number tracks the catalog, so only a gross regression trips this.
    assert!(invoker_bodies(&asm) < 1_500, "{} invoker bodies", invoker_bodies(&asm));
}

/// A program with no scalar-typed callable emits no refusal routine at all.
#[test]
fn test_program_without_guarded_invokers_emits_no_argument_refusal() {
    let asm = user_assembly("<?php echo strlen('abc');", "elephc_eval_emission_plain");
    assert!(!asm.contains("__elephc_invoker_refuse_argument"));
}

/// The shared routine keeps PHP's wording for every refused value category and callee form.
#[test]
fn test_callable_scalar_refusal_messages_through_shared_routine() {
    let out = compile_and_run(
        r#"<?php
class Plain {}
class Name { public function __toString(): string { return "name"; } }
function str(string $s): string { return "s:" . $s; }
function num(int $i): string { return "i:" . $i; }
function flag(bool $b): string { return $b ? "b:T" : "b:F"; }
function two(int $a, string $b): string { return "two:$a$b"; }
function box(mixed $v): mixed { return $v; }
function show(TypeError $e): void { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
foreach (["str", "num", "flag"] as $fn) {
    foreach ([null, [1], new Plain(), "x"] as $v) {
        try { echo call_user_func($fn, box($v)), "\n"; } catch (TypeError $e) { show($e); }
    }
}
try { echo call_user_func("two", 1, box([2])), "\n"; } catch (TypeError $e) { show($e); }
$c = function (int $x): int { return $x; };
try { echo call_user_func($c, box("abc")), "\n"; } catch (TypeError $e) { show($e); }
echo call_user_func("str", box(new Name())), "\n";
"#,
    );
    assert_eq!(
        out,
        "str(): Argument #1 ($s) must be of type string, null given, called in F on line 12\n\
         str(): Argument #1 ($s) must be of type string, array given, called in F on line 12\n\
         str(): Argument #1 ($s) must be of type string, Plain given, called in F on line 12\n\
         s:x\n\
         num(): Argument #1 ($i) must be of type int, null given, called in F on line 12\n\
         num(): Argument #1 ($i) must be of type int, array given, called in F on line 12\n\
         num(): Argument #1 ($i) must be of type int, Plain given, called in F on line 12\n\
         num(): Argument #1 ($i) must be of type int, string given, called in F on line 12\n\
         flag(): Argument #1 ($b) must be of type bool, null given, called in F on line 12\n\
         flag(): Argument #1 ($b) must be of type bool, array given, called in F on line 12\n\
         flag(): Argument #1 ($b) must be of type bool, Plain given, called in F on line 12\n\
         b:T\n\
         two(): Argument #2 ($b) must be of type string, array given, called in F on line 15\n\
         {closure:F:16}(): Argument #1 ($x) must be of type int, string given, called in F on line 17\n\
         s:name\n"
    );
}
