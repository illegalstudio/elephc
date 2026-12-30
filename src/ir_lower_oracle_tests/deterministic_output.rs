//! Purpose:
//! Pins that lowering and emitting one program twice in one process yields identical output.
//!
//! Called from:
//! - `crate::ir_lower::tests` through the Rust test harness.
//!
//! Key details:
//! - std seeds every `HashMap` separately, so two lowerings in one process already disagree
//!   when a map's iteration order reaches the module or the assembly.
//! - Each fixture carries enough entries (classes, externs, locals) that a leaked map order
//!   shows up in a handful of lowerings; a fixture with two entries would pass half the time.

use crate::ir::print_module;

/// How many times each fixture is lowered; one agreeing pair of random orders is likely, three is not.
const RUNS: usize = 3;

/// Lowers `source` several times and asserts the printed EIR and the emitted assembly never change.
fn assert_output_is_deterministic(label: &str, source: &str) {
    let mut first: Option<(String, String)> = None;
    for run in 0..RUNS {
        let module = super::lower_source(source);
        let eir = without_synthetic_spans(&print_module(&module));
        let asm = without_synthetic_source_comments(
            &crate::codegen::generate_user_asm_from_ir(&module, false, false)
                .unwrap_or_else(|error| panic!("{label}: asm emission failed: {error:?}")),
        );
        match &first {
            None => first = Some((eir, asm)),
            Some((first_eir, first_asm)) => {
                assert!(first_eir == &eir, "{label}: EIR differs on run {run}:\n{}", first_difference(first_eir, &eir));
                assert!(first_asm == &asm, "{label}: assembly differs on run {run}:\n{}", first_difference(first_asm, &asm));
            }
        }
    }
}

/// Drops the `span:` suffix of lines whose span is synthetic.
///
/// `Span::synthetic()` numbers its nodes from a process-wide counter, so a second lowering in
/// the same process sees larger line numbers than the first even when the module is identical.
/// A compiler process lowers once, where the numbering is stable.
fn without_synthetic_spans(eir: &str) -> String {
    eir.lines()
        .map(|line| match line.rfind("; span: ") {
            Some(at) => {
                let line_number = line[at + 8..].split(':').next().and_then(|n| n.parse::<u32>().ok());
                match line_number {
                    Some(n) if n >= 1_000_000 => &line[..at],
                    _ => line,
                }
            }
            None => line,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Masks synthetic line numbers in an assembly listing: the `@src line=N` comment and the
/// immediate a runtime call stores as its backtrace line, which follows that comment.
///
/// The comment is matched without its prefix, which depends on the host target the listing is
/// emitted for (`;` on macOS, `//` on linux-aarch64, `#` on linux-x86_64).
fn without_synthetic_source_comments(asm: &str) -> String {
    const MARKER: &str = "@src line=";
    let mut after_synthetic_marker = false;
    let mut masked = Vec::new();
    for line in asm.lines() {
        if let Some(at) = line.find(MARKER) {
            let digits_at = at + MARKER.len();
            let digits = line[digits_at..].chars().take_while(char::is_ascii_digit).collect::<String>();
            after_synthetic_marker = digits.parse::<u32>().is_ok_and(|n| n >= 1_000_000);
            if after_synthetic_marker {
                masked.push(format!("{}S{}", &line[..digits_at], &line[digits_at + digits.len()..]));
                continue;
            }
        } else if after_synthetic_marker {
            let trimmed = line.trim_start();
            let is_line_immediate = trimmed.starts_with("movz ")
                || trimmed.starts_with("movk ")
                || trimmed.rsplit(", ").next().is_some_and(|operand| {
                    trimmed.starts_with("mov ") && operand.parse::<u32>().is_ok_and(|n| n >= 1_000_000)
                });
            if is_line_immediate {
                masked.push("<synthetic line immediate>".to_string());
                continue;
            }
            after_synthetic_marker = false;
        }
        masked.push(line.to_string());
    }
    masked.join("\n")
}

/// Describes the first line where two listings disagree, for a readable failure message.
fn first_difference(left: &str, right: &str) -> String {
    for (index, (a, b)) in left.lines().zip(right.lines()).enumerate() {
        if a != b {
            return format!("line {}:\n  first : {a}\n  second: {b}", index + 1);
        }
    }
    format!("line counts differ: {} vs {}", left.lines().count(), right.lines().count())
}

/// Eight classes whose constructors take defaults, reached only through dynamic `new`.
const DYNAMIC_NEW: &str = r#"<?php
class A1 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A2 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A3 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A4 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A5 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A6 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A7 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A8 { public function __construct(public int $x = 1, public int $y = 2) {} }
$name = $argc > 5 ? "A1" : "A2";
$object = new $name(3);
echo $object->x;
"#;

/// A dynamic `new` thunk per class must not follow the class table's hash order.
#[test]
fn dynamic_constructor_thunks_are_emitted_in_a_stable_order() {
    assert_output_is_deterministic("dynamic new", DYNAMIC_NEW);
}

/// The whole-pipeline guard: a mixed program touching every construct the probe covers.
#[test]
fn lowering_is_deterministic_across_runs() {
    assert_output_is_deterministic(
        "constructs",
        r#"<?php
interface Shape { public function area(): float; }
interface Named { public function name(): string; }
enum Suit: string { case H = 'h'; case S = 's'; case D = 'd'; }
trait Greets { public function hi(): string { return "hi" . static::class; } }
class Circle implements Shape, Named { use Greets; function __construct(private float $r = 1.0) {}
    function area(): float { return 3.14 * $this->r ** 2; } function name(): string { return "c"; } }
class Square implements Shape, Named { function __construct(private float $s = 2.0) {}
    function area(): float { return $this->s ** 2; } function name(): string { return "s"; } }
class Boom extends RuntimeException {}
function gen(int $n) { for ($i = 0; $i < $n; $i++) { yield $i => $i * 2; } }
function risky(int $n): string {
    try { if ($n > 1) { throw new Boom("x"); } return "ok"; } catch (Boom | TypeError $e) { return get_class($e); } finally { echo "f"; }
}
class Counter { public static int $n = 0; public static array $log = []; }
$make = fn(int $x) => $x + 1;
foreach (gen(3) as $k => $v) { Counter::$n += $make($v); Counter::$log[] = $k; }
echo match(true) { $argc > 3 => "many", default => "few" }, risky($argc), Suit::from('h')->name;
echo (new Circle())->hi(), (new Square())->name();
"#,
    );
}

/// Builds a listing of one runtime call: `comment` is the target's comment prefix, `line` the
/// number in the source marker, and `immediate` the lines storing the backtrace line.
fn listing(comment: &str, line: u32, immediate: &[String], next: &str) -> String {
    let mut lines = vec![format!("    {comment} @src line={line} col=1 op=runtime_call")];
    lines.extend(immediate.iter().cloned());
    lines.push(next.to_string());
    lines.join("\n")
}

/// `movz`/`movk` pair loading `n`, as aarch64 emits it.
fn aarch64_immediate(n: u32) -> Vec<String> {
    vec![format!("    movz x0, #{:#x}", n & 0xffff), format!("    movk x0, #{:#x}, lsl #16", n >> 16)]
}

/// The mask must hide synthetic numbers whatever the target's comment prefix and immediate
/// spelling, and must keep hiding nothing else.
#[test]
fn synthetic_source_mask_covers_every_target_listing() {
    let x86_next = "    mov QWORD PTR [rip + _php_backtrace_next_line], rax";
    let x86 = |line: u32| listing("#", line, &[format!("    mov rax, {line}")], x86_next);
    let pairs = [
        (
            "macos-aarch64",
            listing(";", 1_000_028, &aarch64_immediate(1_000_028), "    bl _f"),
            listing(";", 1_000_487, &aarch64_immediate(1_000_487), "    bl _f"),
        ),
        (
            "linux-aarch64",
            listing("//", 1_000_028, &aarch64_immediate(1_000_028), "    bl f"),
            listing("//", 1_000_487, &aarch64_immediate(1_000_487), "    bl f"),
        ),
        ("linux-x86_64", x86(1_000_028), x86(1_000_487)),
    ];
    for (target, first, second) in &pairs {
        assert_eq!(
            without_synthetic_source_comments(first),
            without_synthetic_source_comments(second),
            "{target}: synthetic line numbers must be masked"
        );
    }

    // A real source line is not synthetic: a difference there is a real difference.
    assert_ne!(
        without_synthetic_source_comments(&listing("#", 12, &[String::from("    mov rax, 12")], x86_next)),
        without_synthetic_source_comments(&listing("#", 13, &[String::from("    mov rax, 13")], x86_next)),
        "non-synthetic line numbers must stay visible"
    );

    // The instruction after the immediate is not part of the mask.
    assert_ne!(
        without_synthetic_source_comments(&x86(1_000_028)),
        without_synthetic_source_comments(&listing(
            "#",
            1_000_487,
            &[String::from("    mov rax, 1000487")],
            "    mov QWORD PTR [rip + _other], rax",
        )),
        "the instruction after the immediate must stay visible"
    );
}
