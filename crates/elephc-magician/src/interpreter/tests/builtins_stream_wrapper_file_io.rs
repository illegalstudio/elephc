//! Purpose:
//! Interpreter tests for one-shot file I/O through userspace stream wrappers.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - `file_get_contents()`, `file()`, `readfile()`, and `file_put_contents()`
//!   should use `stream_open()` plus stream read/write/close methods.

use super::super::*;
use super::support::*;

/// Verifies one-shot file I/O builtins dispatch through userspace stream wrappers.
#[test]
fn execute_program_dispatches_user_stream_wrapper_file_io() {
    let program = parse_fragment(
        br#"class EvalFileIoWrapperW {
    public $data;
    public $pos;
    public function stream_open($path, $mode, $options, &$opened_path): bool {
        echo "O(" . $mode . ")";
        $this->data = "aa\nbb";
        $this->pos = 0;
        return true;
    }
    public function stream_read($count): string {
        $chunk = substr($this->data, $this->pos, $count);
        $this->pos += strlen($chunk);
        return $chunk;
    }
    public function stream_write($data): int {
        echo "W(" . $data . ")";
        if ($data === "fail") { return -1; }
        if ($data === "stop") { return 0; }
        if ($data === "retry") { return 2; }
        return strlen($data);
    }
    public function stream_eof(): bool {
        return $this->pos >= strlen($this->data);
    }
    public function stream_close(): void {
        echo "C";
    }
}
stream_wrapper_register("fio", "EvalFileIoWrapperW");
echo file_get_contents("fio://read") === "aa\nbb" ? "fgc" : "bad"; echo ":";
$lines = file("fio://read");
echo count($lines) === 2 && $lines[0] === "aa\n" && $lines[1] === "bb" ? "file" : "bad"; echo ":";
echo readfile("fio://read") === 5 ? "readfile" : "bad"; echo ":";
echo file_put_contents("fio://write", "xyz") === 3 ? "put" : "bad";
echo file_put_contents("fio://write", "fail") === false ? "failed" : "bad";
echo file_put_contents("fio://write", "stop") === false ? "stopped" : "bad";
echo file_put_contents("fio://write", "retry") === 5 ? "retried" : "bad";
echo file_put_contents("fio://write", "") === 0 ? "empty" : "bad";
return true;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "O(r)Cfgc:O(r)Cfile:O(r)aa\nbbCreadfile:O(w)W(xyz)Cput\
         O(w)W(fail)CfailedO(w)W(stop)CstoppedO(w)W(retry)W(try)CretriedO(w)Cempty"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// A thrown write skips stream_close. Both throwing hooks release the temporary stream.
#[test]
fn file_put_contents_closes_wrapper_after_a_throw() {
    let program = parse_fragment(
        br#"class ShortWriter {
    public function stream_open($path, $mode, $options, &$opened_path): bool { return true; }
    public function stream_write($data): int {
        if ($data === "retry") { return 2; }
        if ($data === "ok") { return 2; }
        throw new Exception($data);
    }
    public function stream_close(): void { throw new Exception("close"); }
}
stream_wrapper_register("fio", "ShortWriter");
foreach (["first", "retry", "ok"] as $data) {
    try { file_put_contents("fio://write", $data); }
    catch (Exception $e) { echo $e->getMessage(); }
}"#,
    )
    .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("catch wrapper exceptions");

    let entries = context.stream_resources().resource_entries();
    assert_eq!(entries.iter().filter(|(_, kind)| *kind == "stream").count(), 0);
    assert_eq!(values.output, "firsttryclose");
}
