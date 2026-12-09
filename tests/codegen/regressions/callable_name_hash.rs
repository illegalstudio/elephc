//! Purpose:
//! A string callable resolved at run time finds its function through an open-addressed name
//! table once the program has many callable names, and answers what the first-match scan did.
//!
//! Called from:
//! - `cargo test --test codegen_tests` through Rust's test harness.
//!
//! Key details:
//! - Every expected string is `php -n` 8.5's output on the same program.
//! - Names fold ASCII case and accept one leading backslash, as the scan's two spellings did.

use crate::support::*;

fn program() -> String {
    let mut source = String::from("<?php\n");
    for index in 0..40 {
        source.push_str(&format!("function Fn_{index}($v) {{ return $v + {index}; }}\n"));
    }
    source.push_str(
        r#"$names = ['Fn_0', 'fn_7', 'FN_13', '\Fn_21', '\fn_39', 'fN_31'];
foreach ($names as $name) {
    echo $name, '=', implode(',', array_map($name, [100])), "\n";
}
$a = [1, 2];
array_walk($a, function (&$v, $k) { $v = $v * 10; });
echo implode(',', $a), "\n";
echo call_user_func('FN_5', 1), call_user_func('\fn_6', 1), "\n";
"#,
    );
    source
}

/// A function declared in two namespaces: the case-insensitive probe hits each, with and
/// without a leading backslash.
#[test]
fn test_runtime_string_callables_fold_case_and_namespaces_in_the_name_table() {
    let mut source = String::from("<?php\nnamespace NS { function inc($v) { return $v + 1000; } }\nnamespace {\n");
    for index in 0..40 {
        source.push_str(&format!("function Fn_{index}($v) {{ return $v + {index}; }}\n"));
    }
    source.push_str("function inc($v) { return $v + 1; }\n");
    source.push_str(
        r#"foreach (['INC', 'Inc', 'inc', '\\Inc', 'NS\\inc', 'ns\\INC', '\\NS\\Inc', 'Fn_0', 'fn_39'] as $n) {
    echo $n, '=', implode(',', array_map($n, [100])), "\n";
}
}
"#,
    );
    let out = compile_and_run(&source);
    assert_eq!(
        out,
        "INC=101\nInc=101\ninc=101\n\\Inc=101\nNS\\inc=1100\nns\\INC=1100\n\\NS\\Inc=1100\nFn_0=100\nfn_39=139\n"
    );
}

/// Case folding and the optional leading backslash resolve through the hashed table.
#[test]
fn test_runtime_string_callables_resolve_through_the_name_table() {
    let out = compile_and_run(&program());
    assert_eq!(
        out,
        "Fn_0=100\nfn_7=107\nFN_13=113\n\\Fn_21=121\n\\fn_39=139\nfN_31=131\n10,20\n67\n"
    );
}
