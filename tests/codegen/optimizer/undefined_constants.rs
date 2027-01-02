//! Purpose:
//! Regression tests for global constant reads that may be undefined at run time.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Only programs using Reflection leave an unknown constant to run time, so the fixture
//!   reflects a class first.
//! - Expected output measured on PHP 8.5.10.

use crate::support::*;

/// A discarded read of an undefined constant still throws, wherever the optimizer meets it.
#[test]
fn test_discarded_undefined_constant_reads_still_throw() {
    let source = r#"<?php
namespace App;
class K { public int $a = 1; }
$r = new \ReflectionClass(K::class); echo $r->getName(), "\n";
function one(): void { try { MISSING; echo "miss\n"; } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } }
function two(): void { try { $x = \GONE; echo "miss\n"; } catch (\Error $e) { echo $e->getMessage(), "\n"; } finally { echo "fin\n"; } }
function three(bool $b): void { try { $b && NOPE; $b ? NOPE2 : 1; echo "miss\n"; } catch (\Error $e) { echo $e->getMessage(), "\n"; } }
function four(): void { try { [MISSA, 1]; echo "miss\n"; } catch (\Error $e) { echo $e->getMessage(), "\n"; } }
function five(): void { try { -MISSB; echo "miss\n"; } catch (\Error $e) { echo $e->getMessage(), "\n"; } }
function six(): void { try { if (MISSC) {} echo "miss\n"; } catch (\Error $e) { echo $e->getMessage(), "\n"; } }
function seven(): int { try { return 1; } finally { try { MISSD; } catch (\Error $e) { echo $e->getMessage(), "\n"; } } }
const LATER = 5;
function eight(): void { LATER; \PHP_INT_MAX; echo LATER, "\n"; }
one(); two(); three($argc > 0); three($argc > 9); four(); five(); six(); seven(); eight();
"#;
    let expected = r#"App\K
Error: Undefined constant "App\MISSING"
Undefined constant "GONE"
fin
Undefined constant "App\NOPE"
miss
Undefined constant "App\MISSA"
Undefined constant "App\MISSB"
Undefined constant "App\MISSC"
Undefined constant "App\MISSD"
5
"#;
    assert_eq!(compile_and_run(source), expected);
    assert_eq!(without_ir_opt(|| compile_and_run(source)), expected);
}
