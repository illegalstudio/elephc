//! Purpose:
//! Tests `get_browser()` in a library: the browscap table a `--ini browscap=...` library loads
//! through `elephc_init()` or an export's lazy startup check, and a failing load reported to
//! the host as a runtime failure.
//!
//! Called from:
//! - `cargo test --test integration -- cdylib_tests::browscap::` through Rust's test harness.
//!
//! Key details:
//! - The host runs in the fixture directory, since the browscap file name is relative to the
//!   working directory. The library writes its startup messages with `write()` before the
//!   host's buffered output is flushed at exit, so they come first.
//! - A library has no main: a fatal startup error must not end the host process. The library
//!   is built with the smallest heap, and the loaded file is larger than its parse would need
//!   from the heap, so a parse that still took its working memory there would end the host.

use super::*;

const LIBRARY: &str = include_str!("browscap/library.php");
const HOST: &str = include_str!("browscap/host.c");

/// Compiles the library with the smallest heap and the `browscap` directive set to `file`, and
/// links the C host.
fn build(dir: &Path, file: &str) -> PathBuf {
    fs::write(dir.join("browser.php"), LIBRARY).unwrap();
    let output = elephc_command(dir)
        .args(["--emit", "cdylib", "--heap-size=65536", "--ini", &format!("browscap={file}"), "browser.php"])
        .output()
        .expect("failed to run elephc");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    compile_linked_c_host(dir, HOST, "browser-host", "browser")
}

/// Runs the host in `dir`, with `init` when requested, and answers its exit success and stdout.
fn run(dir: &Path, host: &Path, init: bool) -> (bool, String) {
    let mut command = Command::new(host);
    command.current_dir(dir);
    if init {
        command.arg("init");
    }
    let output = command.output().expect("failed to run the C host");
    (output.status.success(), String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The table loads once, through `elephc_init()` or the first export's startup check.
#[test]
fn test_cdylib_get_browser_loads_the_browscap_table() {
    let dir = make_test_dir("elephc_cdylib_browscap");
    let padding: String = (0..200).map(|i| format!("[agent number {i:03}*]\nBrowser=B{i}\n")).collect();
    let file = format!("[exact agent]\nBrowser=Exact\n[Firefox*]\nBrowser=Firefox\n{padding}");
    fs::write(dir.join("browscap.ini"), file).unwrap();
    let host = build(&dir, "browscap.ini");
    assert_eq!(run(&dir, &host, true), (true, "init:0\n0:Exact\n0:Firefox\nhost alive\n".to_string()));
    assert_eq!(run(&dir, &host, false), (true, "0:Exact\n0:Firefox\nhost alive\n".to_string()));
}

/// A file that cannot be opened, or a section that names itself as its parent, prints php's
/// startup messages once and answers `ELEPHC_STATUS_RUNTIME_FAILURE` to `elephc_init()` and to
/// every export, and the host stays alive.
#[test]
fn test_cdylib_browscap_startup_failure_keeps_the_host_alive() {
    let dir = make_test_dir("elephc_cdylib_browscap_failure");
    let missing = "\nWarning: Cannot open \"missing.ini\" for reading in Unknown on line 0\n\nFatal error: Unable to start standard module in Unknown on line 0\nStack trace:\n#0 {main}\n";
    let host = build(&dir, "missing.ini");
    assert_eq!(run(&dir, &host, true), (true, format!("{missing}init:4\n4:\n4:\nhost alive\n")));
    assert_eq!(run(&dir, &host, false), (true, format!("{missing}4:\n4:\nhost alive\n")));

    let dir = make_test_dir("elephc_cdylib_browscap_parent");
    fs::write(dir.join("self.ini"), "[Self]\nParent=Self\n[After]\nBrowser=after\n").unwrap();
    let parent = "\nFatal error: Invalid browscap ini file: 'Parent' value cannot be same as the section name: Self (in file self.ini) in Unknown on line 0\nStack trace:\n#0 {main}\n";
    let host = build(&dir, "self.ini");
    assert_eq!(run(&dir, &host, true), (true, format!("{parent}init:4\n4:\n4:\nhost alive\n")));
    assert_eq!(run(&dir, &host, false), (true, format!("{parent}4:\n4:\nhost alive\n")));
}
