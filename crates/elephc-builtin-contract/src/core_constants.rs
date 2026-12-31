//! Purpose:
//! Shares Elephc's build and target environment constants between native and eval backends.
//!
//! Called from:
//! - Compiler constant prescan and Magician's predefined-constant evaluator.
//!
//! Key details:
//! - Standalone programs have no PHP installation, ini directories, PEAR, or Zend VM.
//! - PHP_BINARY is materialized by the running program, outside this static value table.

use crate::ConstValue;

/// Native default-value ABI kind that resolves PHP_BINARY in the running program.
pub const EXECUTABLE_PATH_DEFAULT_KIND: u64 = 6;

/// Returns target/build Core metadata without embedding the compiler host's installation paths.
///
/// An `nl_langinfo()` item answers its number on the selected libc, and `None` on Apple's when
/// that libc lacks it, which leaves the name undefined there as in PHP.
pub fn core_environment_constant(name: &str, apple: bool) -> Option<ConstValue> {
    if crate::LANGINFO_ITEMS.iter().any(|(item, _, _)| *item == name) {
        return crate::langinfo_item(name, apple).map(ConstValue::Int);
    }
    Some(match name {
        "DEFAULT_INCLUDE_PATH" => ConstValue::Str("."),
        "PEAR_EXTENSION_DIR" | "PEAR_INSTALL_DIR" | "PHP_BINDIR" | "PHP_CONFIG_FILE_PATH"
        | "PHP_CONFIG_FILE_SCAN_DIR" | "PHP_DATADIR" | "PHP_EXTENSION_DIR" | "PHP_LIBDIR"
        | "PHP_LOCALSTATEDIR" | "PHP_MANDIR" | "PHP_PREFIX" | "PHP_SBINDIR" | "PHP_SYSCONFDIR" => ConstValue::Str(""),
        "PHP_BUILD_DATE" => ConstValue::Str(env!("ELEPHC_CORE_BUILD_DATE")),
        "PHP_BUILD_PROVIDER" => ConstValue::Str("elephc"),
        // PHP's CLI clobbers argv for its title on Linux and Darwin alike (`PS_USE_CLOBBER_ARGV`),
        // and every supported target emits the title helpers.
        "PHP_CLI_PROCESS_TITLE" => ConstValue::Bool(true),
        "PHP_FD_SETSIZE" => ConstValue::Int(1024),
        "PHP_MAXPATHLEN" => ConstValue::Int(if apple { 1024 } else { 4096 }),
        "PHP_SHLIB_SUFFIX" => ConstValue::Str(if apple { "dylib" } else { "so" }),
        // locale.h category numbers differ between Apple's libc and glibc.
        "LC_ALL" => ConstValue::Int(if apple { 0 } else { 6 }),
        "LC_COLLATE" => ConstValue::Int(if apple { 1 } else { 3 }),
        "LC_CTYPE" => ConstValue::Int(if apple { 2 } else { 0 }),
        "LC_MONETARY" => ConstValue::Int(if apple { 3 } else { 4 }),
        "LC_NUMERIC" => ConstValue::Int(if apple { 4 } else { 1 }),
        "LC_TIME" => ConstValue::Int(if apple { 5 } else { 2 }),
        "LC_MESSAGES" => ConstValue::Int(if apple { 6 } else { 5 }),
        // AF_INET6 is 30 in Apple's socket.h and 10 on Linux.
        "STREAM_PF_INET6" => ConstValue::Int(if apple { 30 } else { 10 }),
        "ZEND_VM_KIND" => ConstValue::Str("ZEND_VM_KIND_NONE"),
        _ => return None,
    })
}
