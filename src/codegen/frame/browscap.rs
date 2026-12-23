//! Purpose:
//! Emits the startup of `get_browser()`'s browscap table: php-src's `PHP_MINIT(browscap)`,
//! which reads the `browscap` file before any script code runs.
//!
//! Called from:
//! - `crate::codegen::frame::emit_main_prologue()` for a program.
//! - `crate::codegen::frame::emit_web_entry_stub()` for a `--web` server's master process.
//! - `crate::codegen::generate()` for a library's startup check (`emit_library_startup`).
//!
//! Key details:
//! - Nothing is emitted while the startup `browscap` directive is empty: the table stays null
//!   and `get_browser()` warns that the directive is not set.
//! - The file name is a NUL-terminated data string opened relative to the run-time working
//!   directory, as php-src's `VCWD_FOPEN()` does.
//! - The startup messages follow the compiled `display_errors` and `display_startup_errors`.
//! - A program copies the startup environment's `HTTP_USER_AGENT`, its `$_SERVER` entry, when
//!   `variables_order` registers `$_SERVER`. A `--web` master instead publishes the bridge's
//!   request header accessors, so a request's own `User-Agent` header answers.
//! - A library has no main: `elephc_init()` and every export's lazy startup check call
//!   `__rt_library_startup_status`, which runs the mbstring startup when configured, then loads
//!   the table once in status mode, so a fatal startup error answers a runtime failure to the
//!   host instead of ending its process.

use crate::codegen::abi;
use crate::codegen::context::FunctionContext;
use crate::codegen::emit::Emitter;
use crate::codegen::platform::Arch;
use crate::codegen_support::data_section::DataSection;
use crate::codegen_support::runtime::{
    BROWSCAP_DISPLAY_LOG, BROWSCAP_DISPLAY_STDERR, BROWSCAP_DISPLAY_STDOUT, BROWSCAP_HEADERS,
    BROWSCAP_STARTUP, BROWSCAP_STARTUP_CAPTURE, BROWSCAP_STARTUP_STATUS,
};

/// A library's startup check when it loads a browscap table: answers 0, or the failing status.
const LIBRARY_STARTUP: &str = "__rt_library_startup_status";
/// The mbstring startup check a library runs first when it configures mbstring.
const MBSTRING_STARTUP: &str = "__rt_mbstring_startup_status";

/// The `--web` bridge's request header accessors, in the order of `BROWSCAP_HEADERS`' words.
const HEADER_ACCESSORS: [&str; 3] = ["elephc_web_header_count", "elephc_web_header_name", "elephc_web_header_value"];

/// Loads the browscap table at startup when the `browscap` directive is set; `web` selects the
/// `--web` master's agent source over the startup environment's.
pub(super) fn emit_browscap_startup(ctx: &mut FunctionContext<'_>, web: bool) {
    let Some(path) = crate::codegen_support::startup_browscap() else {
        return;
    };
    ctx.emitter.comment("browscap: load the table before any script code runs");
    let flags = if web {
        emit_header_publication(ctx.emitter);
        0
    } else {
        capture_flag()
    };
    emit_startup_call(ctx.emitter, ctx.data, path, flags);
}

/// Emits a library's startup check when it needs one and returns its symbol: the mbstring
/// check alone when no browscap table is configured, `__rt_library_startup_status` when one is,
/// and `None` when the library configures neither.
pub(crate) fn emit_library_startup(
    emitter: &mut Emitter,
    data: &mut DataSection,
    mbstring: bool,
) -> Option<&'static str> {
    let Some(path) = crate::codegen_support::startup_browscap() else {
        return mbstring.then_some(MBSTRING_STARTUP);
    };
    let done = "L_library_startup_done";
    emitter.blank();
    emitter.comment("library startup check: mbstring, then the browscap table once");
    emitter.label_global(LIBRARY_STARTUP);
    abi::emit_frame_prologue(emitter, 16);
    if mbstring {
        abi::emit_call_label(emitter, MBSTRING_STARTUP);
        abi::emit_branch_if_int_result_nonzero(emitter, done);
    }
    emit_startup_call(emitter, data, path, capture_flag() | BROWSCAP_STARTUP_STATUS);
    emitter.label(done);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
    Some(LIBRARY_STARTUP)
}

/// The `STARTUP` flag that copies the startup `HTTP_USER_AGENT`: set when `variables_order`
/// registers `$_SERVER`, as php's CLI does.
fn capture_flag() -> i64 {
    if crate::codegen_support::startup_server_variables_enabled() {
        BROWSCAP_STARTUP_CAPTURE
    } else {
        0
    }
}

/// Calls the runtime startup with the `browscap` file name as a NUL-terminated data string, the
/// display mode and `flags`.
fn emit_startup_call(emitter: &mut Emitter, data: &mut DataSection, path: String, flags: i64) {
    let mut bytes = path.into_bytes();
    let length = bytes.len();
    bytes.push(0);
    let (label, _) = data.add_string(&bytes);
    let target = emitter.target;
    abi::emit_symbol_address(emitter, abi::int_arg_reg_name(target, 0), &label);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 1), length as i64);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 2), display_mode());
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 3), flags);
    abi::emit_call_label(emitter, BROWSCAP_STARTUP);
}

/// Returns where startup messages go: php-src's `php_error_cb()` displays them only while both
/// `display_errors` and `display_startup_errors` are on, and logs them to stderr otherwise.
fn display_mode() -> i64 {
    if !crate::codegen_support::display_startup_errors_enabled() {
        return BROWSCAP_DISPLAY_LOG;
    }
    match crate::codegen_support::display_errors_mode() {
        0 => BROWSCAP_DISPLAY_LOG,
        2 => BROWSCAP_DISPLAY_STDERR,
        _ => BROWSCAP_DISPLAY_STDOUT,
    }
}

/// Stores the addresses of the bridge's three request header accessors into the runtime's
/// `BROWSCAP_HEADERS` words, by their platform C symbols.
fn emit_header_publication(emitter: &mut Emitter) {
    let (value, slot) = match emitter.target.arch {
        Arch::AArch64 => ("x9", "x10"),
        Arch::X86_64 => ("r9", "r10"),
    };
    abi::emit_symbol_address(emitter, slot, BROWSCAP_HEADERS);
    for (index, accessor) in HEADER_ACCESSORS.iter().enumerate() {
        let symbol = emitter.target.extern_symbol(accessor);
        abi::emit_extern_symbol_address(emitter, value, &symbol);
        let offset = index * 8;
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("str {value}, [{slot}, #{offset}]"));      // publish one request header accessor
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("mov QWORD PTR [{slot} + {offset}], {value}")); // publish one request header accessor
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The publication names the bridge's accessors by their platform C symbols, in the order
    /// of the runtime's words, and stores each into its own word on every target.
    #[test]
    fn header_publication_fills_the_accessor_words_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = crate::codegen_support::platform::Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_header_publication(&mut emitter);
            let output = emitter.output();
            assert!(output.contains(BROWSCAP_HEADERS), "{name}");
            let positions: Vec<usize> = HEADER_ACCESSORS
                .iter()
                .map(|accessor| {
                    output
                        .find(&target.extern_symbol(accessor))
                        .unwrap_or_else(|| panic!("{name}: {accessor} is not published"))
                })
                .collect();
            assert!(positions.windows(2).all(|pair| pair[0] < pair[1]), "{name}: {positions:?}");
            for offset in [0, 8, 16] {
                let store = match target.arch {
                    Arch::AArch64 => format!("str x9, [x10, #{offset}]"),
                    Arch::X86_64 => format!("mov QWORD PTR [r10 + {offset}], r9"),
                };
                assert!(output.contains(&store), "{name}: {store}");
            }
        }
    }
}
