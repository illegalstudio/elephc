//! Purpose:
//! Interpreter tests for userspace stream-wrapper option dispatch.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - `stream_set_blocking()` and `stream_set_timeout()` map to
//!   `stream_set_option($option, $arg1, $arg2)` on wrapper streams.

use super::super::*;
use super::support::*;

/// Verifies stream setting builtins dispatch to wrapper `stream_set_option()`.
#[test]
fn execute_program_dispatches_user_stream_wrapper_options() {
    let program = parse_fragment(
        br#"class EvalOptionWrapperW {
    public function stream_open($path, $mode, $options, &$opened_path): bool {
        return true;
    }
    public function stream_set_option($option, $arg1, $arg2): bool {
        echo "O(" . $option . "," . $arg1 . "," . $arg2 . ")";
        if ($option === 1) {
            return $arg1 === 1;
        }
        if ($option === 4) {
            return $arg2 === 7;
        }
        return false;
    }
}
stream_wrapper_register("optw", "EvalOptionWrapperW");
$h = fopen("optw://one", "r");
echo stream_set_blocking($h, true) ? "block" : "bad"; echo ":";
echo stream_set_blocking($h, false) === false ? "nonblockfalse" : "bad"; echo ":";
echo stream_set_timeout($h, 3, 7) ? "timeout" : "bad"; echo ":";
echo call_user_func("stream_set_timeout", $h, 5) === false ? "calltimeoutfalse" : "bad";
return true;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "O(1,1,0)block:O(1,0,0)nonblockfalse:O(4,3,7)timeout:O(4,5,0)calltimeoutfalse"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// A callback preparation failure retires every synthesized argument and leaves the receiver live.
#[test]
fn staged_wrapper_arguments_retire_the_prepared_prefix() {
    let program = parse_fragment(br#"
class EvalFailedOptionWrapper {
    public function stream_set_option($option, $arg1, $arg2): bool {
        echo "unexpected";
        return true;
    }
}
return new EvalFailedOptionWrapper();
"#).unwrap();
    let mut context = ElephcEvalContext::new();
    let mut values = FakeOps::default();
    let object = execute_program_with_context(
        &mut context, &program, &mut ElephcEvalScope::new(), &mut values,
    ).unwrap();
    let (declaring, method) = context.class_method(
        "EvalFailedOptionWrapper", "stream_set_option",
    ).unwrap();
    values.releases.clear();
    let [mut option, mut argument] = [RuntimeCellHandle::from_raw(std::ptr::null_mut()); 2];
    let result = eval_dynamic_method_with_staged_values(
        &declaring, "EvalFailedOptionWrapper", &method, object, &mut context, &mut values,
        |values, owners| {
            option = owners.stage(values.int(4)?);
            argument = owners.stage(values.int(7)?);
            Err(EvalStatus::UnsupportedConstruct)
        },
    );
    assert_eq!(result, Err(EvalStatus::UnsupportedConstruct));
    assert_eq!(values.releases, [argument, option]);
    assert!(values.output.is_empty());
}
