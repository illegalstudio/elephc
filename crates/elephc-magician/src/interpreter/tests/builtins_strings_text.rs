//! Purpose:
//! Interpreter tests for text-case, wrapping, search, comparison, and trim string builtins.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - These cases cover PHP byte-string behavior for text-oriented helpers.

use super::super::*;
use super::support::*;

/// Verifies eval ASCII string case builtins work directly and through callable dispatch.
#[test]
fn execute_program_dispatches_string_case_builtins() {
    let program = parse_fragment(
            br#"echo strtoupper("Hello World"); echo ":";
echo strtolower("LOUD"); echo ":";
echo ucfirst("eval"); echo ":";
echo lcfirst("LOUD"); echo ":";
echo call_user_func("strtoupper", "xy"); echo ":";
echo call_user_func_array("strtolower", ["ZZ"]); echo ":";
echo call_user_func("ucfirst", "case"); echo ":";
echo call_user_func_array("lcfirst", ["CASE"]);
echo ":"; echo function_exists("strtoupper"); echo function_exists("strtolower"); echo function_exists("ucfirst");
return function_exists("lcfirst");"#,
        )
        .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "HELLO WORLD:loud:Eval:lOUD:XY:zz:Case:cASE:111"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `ucwords()` capitalizes word starts directly and by callable dispatch.
#[test]
fn execute_program_dispatches_ucwords_builtin() {
    let program = parse_fragment(
        br#"echo ucwords("hello world"); echo ":";
echo ucwords(string: "hello-world", separators: "-"); echo ":";
echo ucwords("hello\tworld"); echo ":";
echo call_user_func("ucwords", "a b"); echo ":";
echo call_user_func_array("ucwords", ["string" => "a-b", "separators" => "-"]); echo ":";
return function_exists("ucwords");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "Hello World:Hello-World:Hello\tWorld:A B:A-B:"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `wordwrap()` wraps at word boundaries and can cut long words.
#[test]
fn execute_program_dispatches_wordwrap_builtin() {
    let program = parse_fragment(
        br#"echo wordwrap("The quick brown fox", 10, "|"); echo ":";
echo wordwrap(string: "A verylongword here", width: 8, break: "|"); echo ":";
echo wordwrap("abcdefghij", 4, "|", true); echo ":";
echo wordwrap("preserve\nnewlines here ok", 10, "|"); echo ":";
echo call_user_func("wordwrap", "aaa bbb ccc", 3, "<br>"); echo ":";
echo call_user_func_array("wordwrap", ["string" => "hello world", "width" => 5, "break" => "|"]);
echo ":";
return function_exists("wordwrap");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
            values.output,
            "The quick|brown fox:A|verylongword|here:abcd|efgh|ij:preserve\nnewlines|here ok:aaa<br>bbb<br>ccc:hello|world:"
        );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `str_contains()` uses byte-string search and supports callable dispatch.
#[test]
fn execute_program_dispatches_str_contains_builtin() {
    let program = parse_fragment(
        br#"echo str_contains("Hello World", "World") ? "Y" : "N";
echo str_contains("Hello", "z") ? "bad" : ":N";
echo str_contains("Hello", "") ? ":E" : "bad";
echo call_user_func("str_contains", "abc", "b") ? ":C" : "bad";
echo call_user_func_array("str_contains", ["abc", "x"]) ? "bad" : ":A";
return function_exists("str_contains");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "Y:N:E:C:A");
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval string position builtins return byte offsets or PHP false.
#[test]
fn execute_program_dispatches_string_position_builtins() {
    let program = parse_fragment(
        br#"echo strpos("banana", "na");
echo ":" . strrpos("banana", "na");
echo ":"; echo strpos("abc", "z") === false ? "F" : "bad";
echo ":" . strpos("abc", "");
echo ":" . strrpos("abc", "");
echo ":" . call_user_func("strpos", "abc", "b");
echo ":" . call_user_func_array("strrpos", ["ababa", "ba"]);
echo ":"; echo function_exists("strpos");
return function_exists("strrpos");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "2:4:F:0:3:1:3:1");
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `strstr()` returns suffixes, prefixes, or false for misses.
#[test]
fn execute_program_dispatches_strstr_builtin() {
    let program = parse_fragment(
            br#"echo strstr("user@example.com", "@"); echo ":";
echo strstr(haystack: "hello world", needle: "lo", before_needle: true); echo ":";
echo strstr("hello", "x") === false ? "F" : "bad"; echo ":";
echo strstr("hello", ""); echo ":";
echo call_user_func("strstr", "abcabc", "bc"); echo ":";
echo call_user_func_array("strstr", ["haystack" => "abcabc", "needle" => "bc", "before_needle" => true]); echo ":";
return function_exists("strstr");"#,
        )
        .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "@example.com:hel:F:hello:bcabc:a:");
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `strpbrk()` returns the suffix at the first set member or false, stays
/// byte-wise for high bytes, dispatches through callables, and raises PHP's catchable
/// `ValueError` for an empty character set.
#[test]
fn execute_program_dispatches_strpbrk_builtin() {
    let program = parse_fragment(
        br#"echo strpbrk("hello world", "ow"); echo ":";
echo strpbrk("ABC", "c") === false ? "F" : "bad"; echo ":";
echo strpbrk("", "a") === false ? "F" : "bad"; echo ":";
echo bin2hex(strpbrk("x\xFFz", "\xFF")); echo ":";
echo call_user_func("strpbrk", "abcabc", "cb"); echo ":";
echo call_user_func_array("strpbrk", ["string" => "key=value", "characters" => "=:"]); echo ":";
try {
    strpbrk("abc", "");
} catch (ValueError $error) {
    echo get_class($error), ":", $error->getMessage(), ":";
}
return function_exists("strpbrk");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "o world:F:F:ff7a:bcabc:=value:ValueError:strpbrk(): Argument #2 ($characters) must be a non-empty string:"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval prefix/suffix string search builtins use byte-string semantics.
#[test]
fn execute_program_dispatches_string_boundary_builtins() {
    let program = parse_fragment(
        br#"echo str_starts_with("Hello World", "Hello") ? "S" : "bad";
echo str_starts_with("Hello", "World") ? "bad" : ":s";
echo str_starts_with("Hello", "") ? ":se" : "bad";
echo str_ends_with("Hello World", "World") ? ":E" : "bad";
echo str_ends_with("Hello", "World") ? "bad" : ":e";
echo str_ends_with("Hello", "") ? ":ee" : "bad";
echo call_user_func("str_starts_with", "abc", "a") ? ":CS" : "bad";
echo call_user_func_array("str_ends_with", ["abc", "c"]) ? ":CE" : "bad";
echo ":"; echo function_exists("str_starts_with");
return function_exists("str_ends_with");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "S:s:se:E:e:ee:CS:CE:1");
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval string comparison builtins return PHP-compatible scalar results.
#[test]
fn execute_program_dispatches_string_compare_builtins() {
    let program = parse_fragment(
        br#"echo strcmp("a", "z");
echo ":"; echo strcmp("abc", "abd") < 0 ? "lt" : "bad";
echo ":"; echo strcasecmp("Hello", "hello");
echo ":"; echo strncmp("abc", "axc", 1);
echo ":"; echo strncmp("abc", "axc", 2);
echo ":"; echo strncasecmp("AbC", "aXc", 1);
echo ":"; echo strncasecmp("AbC", "aXc", 2);
echo ":"; echo call_user_func("strcmp", "b", "a") > 0 ? "gt" : "bad";
echo ":"; echo call_user_func_array("strcasecmp", ["A", "a"]) === 0 ? "ci" : "bad";
echo ":"; echo call_user_func("strncmp", "z", "a", 1);
echo ":"; echo call_user_func_array("strncasecmp", ["A", "a", 1]);
echo ":"; echo hash_equals("abc", "abc") ? "heq" : "bad";
echo ":"; echo hash_equals("abc", "abcd") ? "bad" : "hlen";
echo ":"; echo call_user_func("hash_equals", "abc", "abd") ? "bad" : "hneq";
echo ":"; echo function_exists("strcmp"); echo function_exists("strcasecmp");
echo function_exists("strncmp"); echo function_exists("strncasecmp");
return function_exists("hash_equals");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "-25:lt:0:0:-22:0:-22:gt:ci:25:0:heq:hlen:hneq:1111"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// Verifies eval `crypt()` answers as PHP 8.5 for each hash family and the failure strings,
/// directly and through callable dispatch, and that it truncates at a NUL byte.
#[test]
fn execute_program_dispatches_crypt_builtin() {
    let program = parse_fragment(
        br#"echo crypt("rasmuslerdorf", "rl");
echo ":"; echo crypt("rasmuslerdorf", "_J9..rasm");
echo ":"; echo crypt("rasmuslerdorf", '$1$rasmusle$');
echo ":"; echo CRYPT("rasmuslerdorf", '$2y$04$usesomesillystringforsalt$');
echo ":"; echo crypt("rasmuslerdorf", '$5$rounds=5000$usesomesillystringforsalt$');
echo ":"; echo call_user_func("crypt", "rasmuslerdorf", '$6$saltstring');
echo ":"; echo crypt("password", "*0") . crypt("password", "*1") . crypt("password", '$3$');
echo ":"; echo crypt("ab\0cd", "xy") === crypt("ab", "xy") ? "nul" : "bad";
return function_exists("crypt");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "rl.3StKT.4T8M:_J9..rasmBYk8r9AiWNc:$1$rasmusle$rISCgZzpwk3UhDidwXvin0\
:$2y$04$usesomesillystringforeSZ3saLXGnQtLrpxgqydzBYMhY/4iDpG\
:$5$rounds=5000$usesomesillystri$KqJWpanXZHKq2BOB43TSaYhEWsQ1Lr5QNyPCDH/Tp.6\
:$6$saltstring$jRRe28CuYa4mk/iQwLNsE.29duEG6zP5eGsoozlYu/Qi9y6utgXWQQxeFF48eVCDq9b1ysyTDbTk7pLr4P6Kd.\
:*1*0*0:nul"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// Verifies bounded string comparison rejects a negative length with catchable `ValueError`.
#[test]
fn execute_program_catches_string_ncompare_negative_length() {
    let program = parse_fragment(
        br#"try {
    strncmp("a", "b", -1);
} catch (ValueError $error) {
    echo get_class($error), ":", $error->getMessage();
}
try {
    call_user_func("strncasecmp", "a", "b", -2);
} catch (ValueError $error) {
    echo "|", $error->getMessage();
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "ValueError:strncmp(): Argument #3 ($length) must be greater than or equal to 0|strncasecmp(): Argument #3 ($length) must be greater than or equal to 0"
    );
}
/// Verifies eval trim-like builtins strip default and explicit byte masks.
#[test]
fn execute_program_dispatches_trim_like_builtins() {
    let program = parse_fragment(
            br#"echo "[" . trim("  hello  ") . "]";
echo ":[" . ltrim("  left") . "]";
echo ":[" . rtrim("right  ") . "]";
echo ":[" . chop("tail... ", " .") . "]";
echo ":[" . trim("**boxed**", "*") . "]";
echo ":[" . call_user_func("trim", "  cuf  ") . "]";
echo ":[" . call_user_func_array("ltrim", ["0007", "0"]) . "]";
echo ":"; echo function_exists("trim"); echo function_exists("ltrim"); echo function_exists("rtrim");
return function_exists("chop");"#,
        )
        .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "[hello]:[left]:[right]:[tail]:[boxed]:[cuf]:[7]:111"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
