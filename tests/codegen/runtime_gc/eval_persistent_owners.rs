//! Purpose:
//! Verifies teardown of persistent values owned by an opaque eval context.
//!
//! Called from:
//! - The runtime GC integration suite.
//!
//! Key details:
//! - Static locals, static properties and materialized class constants outlive eval execution.
//! - A destructor exception must reach native PHP only after every persistent owner retires.
//! - Instances of eval-declared classes keep their context, and its statics, until the script ends.

use crate::support::*;

/// The script every mode runs; `__EVAL_PROBE__` or `__NATIVE_PROBE__` receives the probe class.
const SCRIPT: &str = r#"<?php
__NATIVE_PROBE__function runPersistentEvalOwners(bool $throwing, int $argumentCount): void {
    $source = $argumentCount > 0 ? '
class PersistentOwnerHolder {
    public static mixed $value;
    public const TOKEN = "constant";
}
__EVAL_PROBE__function keepPersistentOwnerLocal(): void {
    static $value;
    $value = new PersistentOwnerProbe("local");
}
keepPersistentOwnerLocal();
PersistentOwnerHolder::$value = new PersistentOwnerProbe("property", $throwing);
echo strlen(PersistentOwnerHolder::TOKEN), "|";
' : '';
    if ($argumentCount === 3) { $source = ''; }
    elseif ($argumentCount === 4) {
        $source = str_replace('echo strlen(PersistentOwnerHolder::TOKEN), "|";', 'echo PersistentOwnerHolder::TOKEN, "|";', $source);
    } elseif ($argumentCount === 5) {
        $source = str_replace('keepPersistentOwnerLocal();', '', $source);
    } elseif ($argumentCount === 6) {
        $source = str_replace('PersistentOwnerHolder::$value = new PersistentOwnerProbe("property", $throwing);', '', $source);
    } elseif ($argumentCount === 7) {
        $source = str_replace('echo strlen(PersistentOwnerHolder::TOKEN), "|";', 'echo "ready|";', $source);
    } elseif ($argumentCount === 8) {
        $source = str_replace('new PersistentOwnerProbe("local")', 'new PersistentOwnerProbe("local", false)', $source);
    }
    eval($source);
}
try {
    runPersistentEvalOwners($argc > 1, $argc);
    echo "after|";
} catch (RuntimeException $error) { echo $error->getMessage(), "|"; }
"#;

/// The destructible value the persistent owners hold.
const PROBE: &str = r#"class PersistentOwnerProbe {
    public function __construct(public string $label, public bool $throwing = false) {}
    public function __destruct() {
        echo $this->label, "|";
        if ($this->throwing) { throw new RuntimeException("caught"); }
    }
}
"#;

/// Runs one script for every mode, returning each run and the assembly.
fn run_modes(script: &str) -> (Vec<ProgramOutput>, String) {
    let args: Vec<_> = (0..8).map(|count| vec!["x"; count]).collect();
    let argvs: Vec<_> = args.iter().map(Vec::as_slice).collect();
    compile_and_run_with_heap_debug_and_asm_per_argv(script, &argvs)
}

/// Persistent cells of an eval context without eval-declared instances retire when the declaring
/// function returns, and a destructor exception reaches native PHP after all of them.
#[test]
fn test_eval_context_releases_persistent_cell_owners_bundle() {
    let script = SCRIPT.replace("__NATIVE_PROBE__", PROBE).replace("__EVAL_PROBE__", "");
    let (runs, assembly) = run_modes(&script);
    let mut failures = Vec::new();
    for (mode, out) in runs.iter().enumerate() {
        let expected = match mode {
            0 => "8|local|property|after|",
            1 => "8|local|property|caught|",
            2 => "after|",
            3 => "constant|local|property|caught|",
            4 => "8|property|caught|",
            5 => "8|local|after|",
            6 => "ready|local|property|caught|",
            _ => "8|local|property|caught|",
        };
        if !out.success || out.stdout != expected || !out.stderr.contains("HEAP DEBUG: leak summary: clean") {
            failures.push(format!("mode={mode} stdout={:?} expected={expected:?}\n{}", out.stdout, out.stderr));
        }
    }
    assert!(failures.is_empty(), "{}\nPersistent context owner assembly:\n{}", failures.join("\n"),
        selected_function_assembly(&assembly, &["_main".into(), elephc::names::function_symbol("runPersistentEvalOwners")]));
}

/// Statics holding instances of eval-declared classes live until the script ends, as in PHP, so
/// their destructors run after `after` and a throwing one is uncaught.
#[test]
fn test_eval_instances_in_statics_are_destructed_at_script_end_bundle() {
    let script = SCRIPT.replace("__NATIVE_PROBE__", "").replace("__EVAL_PROBE__", PROBE);
    let (runs, _) = run_modes(&script);
    let mut failures = Vec::new();
    for (mode, out) in runs.iter().enumerate() {
        let (expected, throws) = match mode {
            0 => ("8|after|local|property|", false),
            1 => ("8|after|local|property|", true),
            2 => ("after|", false),
            3 => ("constant|after|local|property|", true),
            4 => ("8|after|property|", true),
            5 => ("8|after|local|", false),
            6 => ("ready|after|local|property|", true),
            _ => ("8|after|local|property|", true),
        };
        let ended = if throws {
            !out.success && format!("{}{}", out.stdout, out.stderr).contains("Uncaught RuntimeException: caught")
        } else {
            out.success && out.stderr.contains("HEAP DEBUG: leak summary: clean")
        };
        if !ended || !out.stdout.starts_with(expected) {
            failures.push(format!("mode={mode} stdout={:?} expected={expected:?}\n{}", out.stdout, out.stderr));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
