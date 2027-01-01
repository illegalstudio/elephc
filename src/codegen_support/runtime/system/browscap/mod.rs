//! Purpose:
//! Emits the runtime of `get_browser()`: the table php-src's browscap module builds from the
//! `browscap` ini file before any script code runs, and the lookup that answers from it.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::system`.
//! - The ini parser's browscap mode (`super::ini_parse`), main's prologue
//!   (`crate::codegen::frame`) and the lowering of `get_browser()`
//!   (`crate::codegen::lower_inst::builtins::get_browser`).
//!
//! Key details:
//! - The table lives in `malloc` memory, outside the PHP heap, like php-src's persistent
//!   `global_bdata`: it is built once at startup and lasts for the process, so `memory_limit`,
//!   the web request reset and the heap debug report never see it.
//! - `_browscap_state` holds the table (null when the directive is empty), the startup display
//!   mode, the file name the messages quote, the `HTTP_USER_AGENT` captured at startup, and
//!   for a library whether startup failed: a library answers a status instead of ending its
//!   host process, and every later startup check fails again.
//! - A `--web` build publishes the bridge's request header accessors in `_browscap_headers`, so
//!   a missing agent is read from the current request's `User-Agent` header instead.
//! - Sections and pairs keep the file's order; a hash of section names (exact bytes) finds a
//!   repeated section, the agent's exact match and a parent.

mod lookup;
mod startup;
mod table;

use crate::codegen_support::data_section::comm_directive;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Target;
use crate::codegen_support::runtime::portable::Asm;

pub(crate) use lookup::{GET_BROWSER, HEADERS};
pub(crate) use startup::{STARTUP, STARTUP_CAPTURE, STARTUP_STATUS};
pub(crate) use table::{ALLOC, ENTRY, SECTION};

/// The runtime state record: `S_*` words.
const STATE: &str = "_browscap_state";
/// The table's header, or null while the `browscap` directive is empty.
const S_TABLE: usize = 0;
/// How startup messages are shown (`DISPLAY_*`).
const S_DISPLAY: usize = 8;
/// The `browscap` file name, NUL-terminated, and its length: the record the ini parser names
/// in its messages.
const S_PATH: usize = 16;
const S_PATH_LEN: usize = 24;
/// The `HTTP_USER_AGENT` of the startup environment, and whether it was set.
const S_AGENT: usize = 32;
const S_AGENT_LEN: usize = 40;
const S_AGENT_SET: usize = 48;
/// Whether a startup failure answers a status (a library) instead of ending the process.
const S_STATUS: usize = 56;
/// Whether startup failed in status mode; the callbacks then skip the rest of the file.
const S_FAILED: usize = 64;
const S_SIZE: usize = 72;

/// Startup messages are logged to stderr as `PHP Warning:  ...` (`display_errors` or
/// `display_startup_errors` off).
pub(crate) const DISPLAY_LOG: i64 = 0;
/// Startup messages go to stdout, each after an empty line.
pub(crate) const DISPLAY_STDOUT: i64 = 1;
/// Startup messages go to stderr (`display_errors=stderr`).
pub(crate) const DISPLAY_STDERR: i64 = 2;

// The table header.
/// The section records (`E_*`), their count and capacity.
const T_ENTRIES: usize = 0;
const T_COUNT: usize = 8;
const T_CAP: usize = 16;
/// The pairs (`KV_*`), their count and capacity.
const T_KVS: usize = 24;
const T_KV_COUNT: usize = 32;
const T_KV_CAP: usize = 40;
/// The section hash: one word per slot, a record index plus one (0 = empty), and the slot
/// count minus one.
const T_SLOTS: usize = 48;
const T_MASK: usize = 56;
/// The section the parser is in, as a record index plus one (0 = none yet).
const T_CURRENT: usize = 64;
const T_SIZE: usize = 72;

// A section record.
/// The section name as written, and its length.
const E_PATTERN: usize = 0;
const E_LEN: usize = 8;
/// The name lowercased, the form the matcher compares.
const E_LOWER: usize = 16;
/// The `Parent` value, its length, and whether the section has one (an empty one counts).
const E_PARENT: usize = 24;
const E_PARENT_LEN: usize = 32;
const E_HAS_PARENT: usize = 40;
/// The section's pairs: indexes into the pair array.
const E_KV_START: usize = 48;
const E_KV_END: usize = 56;
const E_SHIFT: u32 = 6;

// A pair: the key lowercased and the value.
const KV_KEY: usize = 0;
const KV_KEY_LEN: usize = 8;
const KV_VALUE: usize = 16;
const KV_VALUE_LEN: usize = 24;
const KV_SHIFT: u32 = 5;

/// The capacities a new table starts with.
const INITIAL_ENTRIES: i64 = 64;
const INITIAL_KVS: i64 = 256;
const INITIAL_SLOTS: i64 = 128;

/// The fixed texts of the messages and the comparisons.
const TEXTS: [(&str, &str); 32] = [
    ("_browscap_on", "on"),
    ("_browscap_yes", "yes"),
    ("_browscap_true", "true"),
    ("_browscap_no", "no"),
    ("_browscap_off", "off"),
    ("_browscap_none", "none"),
    ("_browscap_false", "false"),
    ("_browscap_one", "1"),
    ("_browscap_parent", "parent"),
    ("_browscap_default", "Default Browser Capability Settings"),
    ("_browscap_regex_key", "browser_name_regex"),
    ("_browscap_pattern_key", "browser_name_pattern"),
    ("_browscap_agent_name", "HTTP_USER_AGENT\0"),
    ("_browscap_header_name", "user_agent\0"),
    ("_browscap_mode_r", "r\0"),
    ("_browscap_out_of_memory", "Out of memory\n"),
    ("_browscap_cannot_open", "Cannot open \""),
    ("_browscap_for_reading", "\" for reading"),
    ("_browscap_unable", "Unable to start standard module"),
    ("_browscap_long", "PHP Startup: Skipping excessively long pattern of length "),
    ("_browscap_same_parent", "Invalid browscap ini file: 'Parent' value cannot be same as the section name: "),
    ("_browscap_in_file", " (in file "),
    ("_browscap_close", ")"),
    ("_browscap_newline", "\n"),
    ("_browscap_log", "PHP "),
    ("_browscap_warning", "Warning"),
    ("_browscap_fatal", "Fatal error"),
    ("_browscap_colon", ":  "),
    ("_browscap_location", " in Unknown on line 0\n"),
    ("_browscap_trace", "Stack trace:\n#0 {main}\n"),
    ("_browscap_not_set", "Warning: get_browser(): browscap ini directive not set\n"),
    (
        "_browscap_no_agent",
        "Warning: get_browser(): HTTP_USER_AGENT variable is not set, cannot determine user agent name\n",
    ),
];

/// Returns the length of one of the fixed texts.
fn text_len(symbol: &str) -> usize {
    TEXTS
        .iter()
        .find(|(name, _)| *name == symbol)
        .map(|(_, text)| text.len())
        .unwrap_or_else(|| panic!("unknown browscap text {symbol}"))
}

/// Emits the state record, the empty lookup tables the ini parser reads in browscap mode and
/// the fixed texts.
pub(crate) fn emit_browscap_data(out: &mut String, target: Target) {
    out.push_str(&comm_directive(STATE, S_SIZE, target));
    // `[constants, constant_count, configuration, configuration_count]`: a raw parse expands
    // nothing, so the tables are empty.
    out.push_str(&comm_directive(startup::ENV, 32, target));
    out.push_str(&comm_directive(lookup::HEADERS, 24, target));
    for (symbol, text) in TEXTS {
        let escaped = text
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\0', "\\000");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
    // The words that follow in the runtime data need their alignment back.
    out.push_str(".p2align 3\n");
}

/// Emits the table builder, the startup loader and the lookup.
pub(crate) fn emit_browscap(emitter: &mut Emitter) {
    table::emit(emitter);
    startup::emit(emitter);
    lookup::emit(emitter);
}

/// Loads the table header into `dst`; on AArch64 a symbol load borrows no other register.
fn load_table(a: &mut Asm<'_>, dst: &str) {
    a.symbol(dst, STATE);
    a.load_word(dst, dst, S_TABLE);
}

/// `dst &= src`.
fn and(a: &mut Asm<'_>, dst: &str, src: &str) {
    if a.e.target.arch == crate::codegen_support::platform::Arch::X86_64 {
        a.e.instruction(&format!("and {dst}, {src}"));                          // keep the bits of the mask
    } else {
        a.e.instruction(&format!("and {dst}, {dst}, {src}"));                   // keep the bits of the mask
    }
}

/// Folds an ASCII capital in `byte` to lowercase; `scratch` is clobbered.
fn fold_ascii(a: &mut Asm<'_>, byte: &str, scratch: &str) {
    let kept = a.fresh("folded");
    a.mov(scratch, byte);
    a.subi(scratch, b'A' as u32);
    a.branch_const(crate::codegen_support::runtime::portable::Cond::Hi, scratch, 25, &kept);
    a.addi(byte, 32);
    a.bind(&kept);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies every target emits the builder, the loader and the lookup, and that the data
    /// declares the state record and every text.
    #[test]
    fn browscap_runtime_is_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_browscap(&mut emitter);
            let assembly = emitter.output();
            for symbol in [SECTION, ENTRY, STARTUP, startup::CAPTURE_AGENT, GET_BROWSER, lookup::REQUEST_AGENT] {
                assert!(assembly.contains(&format!("{symbol}:")), "{name}: {symbol}");
            }
            for helper in ["malloc", "fopen", "fread", "getenv", "__rt_parse_ini_core", "__rt_stdclass_from_hash"] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
            let mut data = String::new();
            emit_browscap_data(&mut data, target);
            assert!(data.contains(STATE), "{name}");
            assert!(data.contains(HEADERS), "{name}");
            for (symbol, _) in TEXTS {
                assert!(data.contains(&format!("{symbol}:")), "{name}: {symbol}");
            }
        }
    }
}
