//! Purpose:
//! Eval registry entry and implementation for `get_loaded_extensions`.
//!
//! Called from:
//! - `crate::interpreter::builtins::network_env` direct and by-value dispatch.
//!
//! Key details:
//! - Returns a compile-time-known list of extension-name strings, matching native codegen,
//!   plus the two entries that depend on the HOST program: `xml` / `xmlwriter` exactly when
//!   the compiled program registered the xml prelude into this context.
//! - The optional `$zend_extensions` flag selects the Zend extension list; it defaults to false.

use super::*;

/// Regular (non-Zend) extension list returned by `get_loaded_extensions(false)`.
///
/// Most entries mirror AOT's `CORE_LOADED_EXTENSIONS`. BCMath deliberately differs: Magician
/// always implements every `bc*` function, so eval always lists `bcmath`; AOT lists it only when
/// `elephc_bcmath` is linked through static detection or `--with-bcmath`. Other bridge-linked AOT
/// extensions remain absent because eval has no AOT link manifest — except `xml` / `xmlwriter`,
/// which the host's registration of the xml prelude reveals (`XML_BRIDGE_EXTENSIONS`).
const CORE_LOADED_EXTENSIONS: &[&str] = &[
    "Core",
    "standard",
    "SPL",
    "bcmath",
    "json",
    "pcre",
    "date",
    "ctype",
    "mbstring",
    "Reflection",
    "Zend OPcache",
];

/// Zend extension list returned by `get_loaded_extensions(true)`.
///
/// KEEP IN SYNC with `src/codegen/lower_inst/builtins.rs` (`ZEND_LOADED_EXTENSIONS`).
const ZEND_LOADED_EXTENSIONS: &[&str] = &["Zend OPcache"];

/// The extensions the xml bridge contributes, appended when the host linked it.
///
/// KEEP IN SYNC with `src/linker/bridges.rs` (the `elephc_xml` bridge's `php_extensions`).
const XML_BRIDGE_EXTENSIONS: &[&str] = &["xml", "xmlwriter", "SimpleXML"];

eval_builtin! {
    contract: "get_loaded_extensions",
    area: NetworkEnv,
    direct: NetworkEnv,
    values: NetworkEnv,
}

/// Evaluates PHP `get_loaded_extensions($zend_extensions = false)` over its eval expressions.
pub(in crate::interpreter) fn eval_builtin_get_loaded_extensions(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let zend_extensions = match args {
        [] => false,
        [flag] => {
            let flag = eval_expr(flag, context, scope, values)?;
            values.truthy(flag)?
        }
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    eval_get_loaded_extensions_result(zend_extensions, context, values)
}

/// Returns the core extension names for eval `phpinfo()` without allocating runtime values.
pub(in crate::interpreter) fn eval_loaded_extension_names() -> Vec<String> {
    CORE_LOADED_EXTENSIONS.iter().map(|name| (*name).to_string()).collect()
}

/// Builds the extension-name array for an already-resolved `$zend_extensions` flag.
///
/// The non-Zend list appends `"curl"` exactly when `cfg!(feature = "curl")` is set — the
/// same single condition `extension_loaded.rs`'s `eval_extension_is_loaded` uses for
/// `curl`, so `in_array('curl', get_loaded_extensions())` can never disagree with
/// `extension_loaded('curl')`. See that file's module doc for why `curl` is the one
/// deliberate exception to the otherwise-static extension lists here.
///
/// `"xml"` / `"xmlwriter"` are the other host-dependent entries: they are appended exactly
/// when the compiled program registered the xml prelude into this context
/// (`eval_xml_bridge_linked`), the same condition `extension_loaded('xml')` answers through
/// `eval_extension_is_loaded_in`, mirroring the native side where the link manifest lists
/// both names for a program that links `elephc_xml`.
pub(in crate::interpreter) fn eval_get_loaded_extensions_result(
    zend_extensions: bool,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let set = if zend_extensions {
        ZEND_LOADED_EXTENSIONS
    } else {
        CORE_LOADED_EXTENSIONS
    };
    let with_curl = !zend_extensions && cfg!(feature = "curl");
    let with_xml = !zend_extensions && eval_xml_bridge_linked(context);
    let with_gmp = !zend_extensions && eval_gmp_bridge_linked(context);
    let with_tidy = !zend_extensions && eval_tidy_bridge_linked(context);
    let with_filter = !zend_extensions && eval_filter_bridge_linked(context);
    let with_sodium = !zend_extensions && eval_sodium_bridge_linked(context);
    let with_ftp = !zend_extensions && eval_ftp_bridge_linked(context);
    let with_readline = !zend_extensions && eval_readline_bridge_linked(context);
    let extra_capacity = usize::from(with_curl)
        + usize::from(with_gmp)
        + usize::from(with_tidy)
        + usize::from(with_filter)
        + usize::from(with_sodium)
        + usize::from(with_ftp)
        + usize::from(with_readline)
        + if with_xml { XML_BRIDGE_EXTENSIONS.len() } else { 0 };
    let mut names = values.string_array_new(set.len().max(1) + extra_capacity)?;
    for name in set {
        names = values.string_array_push(names, name)?;
    }
    if with_curl {
        names = values.string_array_push(names, "curl")?;
    }
    if with_gmp {
        names = values.string_array_push(names, "gmp")?;
    }
    if with_tidy {
        names = values.string_array_push(names, "tidy")?;
    }
    if with_filter {
        names = values.string_array_push(names, "filter")?;
    }
    if with_sodium {
        names = values.string_array_push(names, "sodium")?;
    }
    if with_ftp {
        names = values.string_array_push(names, "ftp")?;
    }
    if with_readline {
        names = values.string_array_push(names, "readline")?;
    }
    if !zend_extensions && context.native_function("finfo_open").is_some() {
        names = values.string_array_push(names, "fileinfo")?;
    }
    if !zend_extensions {
        for (surface, probe) in super::extension_loaded::EVAL_PRELUDE_SURFACES {
            if context.native_function(probe).is_some() {
                names = values.string_array_push(names, surface)?;
            }
        }
    }
    if with_xml {
        for name in XML_BRIDGE_EXTENSIONS {
            names = values.string_array_push(names, name)?;
        }
    }
    Ok(names)
}
