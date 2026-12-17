//! Purpose:
//! Verifies how static descriptor entries own the string their implementation returns.
//!
//! Called from:
//! - `cargo test` unit tests of the descriptor entry emitter.
//!
//! Key details:
//! - Only a compiled PHP method publishes the return ownership marker; every other
//!   implementation, such as a native static intrinsic, has its string persisted.

use super::*;
use crate::codegen::platform::Target;

/// A compiled PHP static method, declared or imported from a trait, follows the marker, while
/// a native static intrinsic and a method the module does not compile always persist.
#[test]
fn static_string_result_follows_the_marker_only_for_compiled_php_methods() {
    for name in ["macos-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let module = crate::ir_lower::tests::lower_source_at_for_target(
            "<?php trait T { public static function fromTrait(): string { return strtoupper(static::class); } }
             class A { use T; public static function own(): string { return implode(',', [static::class]); } }
             function suspendOnce(): void { Fiber::suspend(1); }
             echo A::own(), A::fromTrait();",
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            target,
        );
        assert_eq!(static_string_result(&module, "A", "own"), StaticStringResult::FollowMarker, "{name}");
        assert_eq!(static_string_result(&module, "A", "fromtrait"), StaticStringResult::FollowMarker, "{name}");
        assert_eq!(static_string_result(&module, "Fiber", "suspend"), StaticStringResult::AlwaysPersist, "{name}");
        assert_eq!(static_string_result(&module, "A", "missing"), StaticStringResult::AlwaysPersist, "{name}");
    }
}
