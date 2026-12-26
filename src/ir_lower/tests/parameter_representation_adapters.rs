//! Purpose:
//! Verifies the adapters that let an override take a parameter in another representation than
//! the ancestor its callers were compiled against.
//!
//! Called from:
//! - The EIR lowering unit suite.
//!
//! Key details:
//! - Instance and static slots are checked on all five supported targets, down to assembly.

use std::path::Path;

use crate::codegen::platform::Target;

/// Every target emits instance, by-reference (scalar, array, returned) and static adapters, none for an
/// override whose parameters keep the ancestor's representation.
#[test]
fn widened_parameter_adapters_emit_on_all_targets() {
    let source = r#"<?php
class Base {
    function value(string $x) { return $x; }
    function cell(int &$x) { $x = 2; }
    function same(string $x) { return $x; }
    function items(array<string,int> &$x): void {}
    function raw(iterable &$x, ?int &$y, Closure &$z): void {}
    function wider(array &$x, array<int> &$y, ArrayIterator &$z): void {}
    function &back(int &$x): mixed { mixed $r = "b"; return $r; }
    static function shared(int $x) { return $x; }
    static function late(int $x) { return static::shared($x); }
}
class Wide extends Base {
    function value(mixed $x) { return $x; }
    function cell(mixed &$x) { $x = 3; }
    function same(string $x) { return $x . "!"; }
    function items(mixed &$x): void {}
    function raw(mixed &$x, mixed &$y, mixed &$z): void {}
    function wider(iterable &$x, array<mixed> &$y, iterable &$z): void {}
    function &back(mixed &$x): mixed { return $x; }
    static function shared(int|string $x) { return $x; }
}
function run(Base $o, int $n) { echo $o->value("v" . $n), $o->same("s"); $o->cell($n); echo $n; $a = ["k" => $n]; $o->items($a); iterable $i = [$n]; ?int $j = $n; $k = fn() => $n; $o->raw($i, $j, $k); array $l = [$n]; array<int> $m = [$n]; ArrayIterator $t = new ArrayIterator([$n]); $o->wider($l, $m, $t); $r = &$o->back($n); echo $r; }
run(new Base, $argc); run(new Wide, $argc); echo Base::late($argc), Wide::late($argc);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(target).unwrap(),
        );
        let wide = &module.class_infos["Wide"];
        let adapted = |is_static: bool| {
            let mut methods: Vec<&str> = wide.narrowed_slots(is_static).iter()
                .filter(|(key, _)| {
                    wide.direct_narrowed_slot_method(key, is_static, &module.class_infos).is_none()
                })
                .map(|(key, _)| key.split('#').next().unwrap())
                .collect();
            methods.sort_unstable();
            methods
        };
        assert_eq!(adapted(false), ["back", "cell", "items", "raw", "value", "wider"], "{target}: instance adapters");
        assert_eq!(adapted(true), ["shared"], "{target}: static adapters");
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error}"));
        for prefix in ["_vtnarrow", "_stnarrow"] {
            assert!(assembly.lines().any(|line| line.contains(prefix) && line.ends_with(':')),
                "{target}: missing {prefix} adapter body");
        }
    }
}

/// `finfo::buffer()` collects surplus arguments, but an override of it need not. The adapter then
/// drops them, as PHP does, instead of passing an operand the override has no parameter for.
#[test]
fn adapter_drops_surplus_arguments_the_override_does_not_accept() {
    let source = r#"<?php
class Info extends finfo {
    public function buffer(string $string, int $flags = 0, mixed $context = null): string|false { return "o$flags"; }
}
function run(finfo $f): void { echo $f->buffer("a"), $f->buffer("a", 1), $f->buffer("a", 2, null); }
run(new Info(FILEINFO_MIME_TYPE));
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(target).unwrap(),
        );
        let info = &module.class_infos["Info"];
        assert!(info.narrowed_slots(false).iter().any(|(key, _)| key.starts_with("buffer#")
            && info.direct_narrowed_slot_method(key, false, &module.class_infos).is_none()),
            "{target}: buffer needs an adapter");
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error}"));
    }
}
