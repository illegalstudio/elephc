//! Purpose:
//! Quotes shell-displayed values and rebuilds the result-affecting options on the
//! suggested build command.
//!
//! Called from:
//! - The scanner terminal outcome and text/JSON/HTML renderers.
//!
//! Key details:
//! - Every option that changes the analyzed build is repeated deterministically.

use crate::cli::CliConfig;

/// Quotes one command argument for display. Safe path/option characters stay bare; a
/// value with spaces or shell metacharacters is single-quoted.
pub(crate) fn shell_quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:@%+=,".contains(c))
    {
        return arg.to_string();
    }
    let escaped = arg.replace('\'', r"'\''");
    format!("'{escaped}'")
}

/// Reproduces the scan's result-affecting options on the suggested build command.
pub(super) fn scan_build_options(config: &CliConfig) -> Vec<String> {
    let mut options = vec![format!(
        "--target {}",
        shell_quote(&config.target.to_string())
    )];
    // iOS cannot emit a standalone executable; the suggested build must be a valid
    // command, so it asks for the library mode the target supports.
    if config.target.is_ios() {
        options.push("--emit staticlib".to_string());
    }
    if config.php_version_provenance != crate::php_profile::Provenance::Default {
        options.push(format!(
            "--php-version {}",
            shell_quote(config.php_version.spelling())
        ));
    }
    if config.strict_php {
        options.push("--strict-php".to_string());
    }
    if config.strict_locals {
        options.push("--strict-locals".to_string());
    }
    if config.null_repr != crate::codegen::NullRepr::default() {
        let mode = match config.null_repr {
            crate::codegen::NullRepr::Sentinel => "sentinel",
            crate::codegen::NullRepr::Tagged => "tagged",
        };
        options.push(format!("--null-repr {mode}"));
    }
    let mut with_crates: Vec<&String> = config.with_crates.iter().collect();
    with_crates.sort();
    for flag in with_crates {
        options.push(format!("--with-{flag}"));
    }
    let mut defines: Vec<&String> = config.defines.iter().collect();
    defines.sort();
    for define in defines {
        options.push(format!("--define {}", shell_quote(define)));
    }
    for library in &config.extra_link_libs {
        options.push(format!("--link {}", shell_quote(library)));
    }
    for path in &config.extra_link_paths {
        options.push(format!("--link-path {}", shell_quote(path)));
    }
    for framework in &config.extra_frameworks {
        options.push(format!("--framework {}", shell_quote(framework)));
    }
    if config.heap_size_explicit {
        options.push(format!(
            "--heap-size {}",
            shell_quote(&config.heap_size.to_string())
        ));
    }
    if config.strict_opcache {
        options.push("--strict-opcache".to_string());
    }
    for (key, value) in &config.ini_overrides {
        // parse_ini_assignment strips one surrounding double-quote pair; add one back when
        // the effective value itself has that shape so re-parsing is idempotent.
        let rendered = if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
            format!("\"{value}\"")
        } else {
            value.clone()
        };
        options.push(format!(
            "--ini {}",
            shell_quote(&format!("{key}={rendered}"))
        ));
    }
    options
}
