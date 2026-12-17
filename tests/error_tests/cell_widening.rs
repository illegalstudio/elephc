//! Purpose:
//! Pins which reference cells the checker forces boxed `Mixed` (`by_ref_local_storage_types`):
//! exactly the alias groups some store of which the cell's first-store type cannot hold, and no
//! group that only ever stores its own type.
//!
//! Key details:
//! - Counts the published storage contracts instead of timing or measuring anything, so the
//!   answer is the same on any machine.

use super::check_source_full;

/// Number of cells the checker published as boxed `Mixed` for `source`.
fn forced_cells(source: &str) -> Vec<(String, String)> {
    let result = check_source_full(source).expect("the program checks");
    let mut cells: Vec<(String, String)> = result
        .by_ref_local_storage_types
        .keys()
        .filter(|(scope, _)| (scope.starts_with('f') || scope.starts_with('g')) && !scope.starts_with("__"))
        .cloned()
        .collect();
    cells.sort();
    cells
}

/// A `null`, a string and a float stored through an alias of an `int` cell box the whole group,
/// and the closure's by-reference capture boxes the enclosing body's name too.
#[test]
fn a_store_the_cell_cannot_hold_forces_the_whole_alias_group() {
    let cells = forced_cells(
        r#"<?php
function fa() { $r = 1; $q = &$r; $q = null; return $r; }
function fb() { $r = 1; $q = &$r; $z = &$q; $z = "s"; return $r; }
function fc() { $r = 1; $f = function () use (&$r) { $r = "z"; }; $f(); return $r; }
function fd() { static $s = 1; $s = null; return $s; }
echo fa(), fb(), fc(), fd();
"#,
    );
    let names: Vec<String> = cells.iter().map(|(scope, name)| format!("{scope}:{name}")).collect();
    assert!(names.contains(&"fa:q".to_string()) && names.contains(&"fa:r".to_string()), "{names:?}");
    assert!(
        ["fb:q", "fb:r", "fb:z"].iter().all(|cell| names.contains(&cell.to_string())),
        "{names:?}"
    );
    assert!(names.contains(&"fc:r".to_string()), "{names:?}");
    assert!(names.contains(&"fd:s".to_string()), "{names:?}");
}

/// Groups that only ever store their own type keep their raw cells: nothing is published.
#[test]
fn a_one_typed_alias_group_keeps_its_raw_cell() {
    let cells = forced_cells(
        r#"<?php
function ga() { $r = 1; $q = &$r; $q = $q + 1; $q += 2; return $r; }
function gb() { static $n = 0; $n++; $n = $n + 1; return $n; }
function gc() { $t = 0; $f = function () use (&$t) { $t = $t + 1; }; $f(); $f(); return $t; }
function gd() { $a = [1]; $q = &$a; $q[] = 2; return $a; }
echo ga(), gb(), gc(), count(gd());
"#,
    );
    assert!(cells.is_empty(), "{cells:?}");
}

/// A store through a reference a declared STATIC scalar property holds that does not fit the
/// property's representation is refused at compile time, never boxed into the property's raw cell
/// or stored as garbage. php raises its typed-reference TypeError for these (`php -n`: "Cannot
/// assign null to reference held by property P::$st of type int"); elephc cannot express that
/// without keeping the class alive, and a loud refusal is the rule until the class-keyed redesign
/// (elephc-mgtc). An INSTANCE property's own cell is typed (commit b929d3c5d4), so the same store
/// through it compiles and php's TypeError is raised when it runs.
#[test]
fn a_store_through_a_typed_property_reference_that_does_not_fit_is_refused() {
    for store in ["null", "\"abc\"", "2.5"] {
        let source = format!(
            "<?php class P {{ public int $p = 1; public static int $st = 2; }} $o = new P; $r = &$o->p; $r = {store}; $s = &P::$st; $s = {store};"
        );
        let error = check_source_full(&source).err().expect("the static store is refused");
        assert!(error.message.contains("cannot reassign"), "{}", error.message);
        let instance = format!(
            "<?php class P {{ public int $p = 1; }} $o = new P; $r = &$o->p; $r = {store};"
        );
        check_source_full(&instance).unwrap_or_else(|error| panic!("{instance}: {}", error.message));
    }
}

/// The refusal does not touch references to a plain local, and a property reference that only
/// stores its own type compiles.
#[test]
fn stores_that_fit_a_property_reference_still_compile() {
    check_source_full("<?php class P { public int $p = 1; } $o = new P; $r = &$o->p; $r = 5; $r++; echo $o->p;")
        .expect("a fitting store compiles");
}
