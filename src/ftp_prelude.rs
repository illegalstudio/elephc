//! Purpose:
//! PHP's `ext/ftp` surface in elephc-PHP: the `FTP\Connection` class and the 36 `ftp_*`
//! functions, built on the `elephc_ftp` bridge extern block.
//!
//! Called from:
//! - `crate::pipeline::compile()` and the codegen test harness via `inject_if_used`,
//!   before name resolution.
//! - `crate::autoload::prelude_probe`, through `program_uses_surface`.
//!
//! Key details:
//! - WHY A PRELUDE AND NOT A NATIVE CLASS. Declaring the `extern "elephc_ftp"` block is
//!   what links `libelephc_ftp.a`, so the surface is bridge-gated: a program that never
//!   touches ftp declares no class and links no network client.
//! - BUILT, NOT PARSED. The declarations are `synthetic_class` builders transcribed from
//!   the PHP form in `fragments`. That text stays under `cfg(test)` as the node-by-node
//!   parse-parity oracle; the compiler never tokenizes it.
//! - The protocol engine is the bridge, a port of php-src's `ftp.c`. The prelude is the
//!   port of `php_ftp.c`: argument checks, warnings, and every read or write of a PHP
//!   stream, which the bridge never touches.
//! - `FTP\Connection` carries a class contract in the shared catalog so `instanceof`,
//!   reflection, casts and `var_dump` agree with PHP. It is an object on every PHP
//!   profile; the resource PHP 8.0 returned is not modelled.
//! - The `FTP_*` constants are predefined in the shared catalog and need no prelude.

mod build;
mod detect;
#[cfg(test)]
mod fragments;

use crate::parser::ast::{Program, Stmt};

/// Builds the ftp surface declarations.
pub(crate) fn ftp_declarations() -> Program {
    build::ftp_declarations()
}

/// Identifies the two classes whose private storage is shared by the FTP prelude.
pub(crate) fn owns_private_members(class: &str) -> bool {
    matches!(class, "FTP\\Connection" | "__elephc_ftp_session")
}

/// Matches the private owner class that never participates in PHP dispatch.
pub(crate) fn is_session_class(class: &str, info: &crate::types::ClassInfo) -> bool {
    class == "__elephc_ftp_session" && info.is_internal
}

/// Matches the connection minting method, which only direct prelude calls may reach.
pub(crate) fn is_connection_factory(class: &str, method: &str, info: &crate::types::ClassInfo) -> bool {
    class == "FTP\\Connection" && method == "__elephc_create" && info.is_internal
}

/// Hides implementation names whenever the compiler injected the FTP prelude.
pub(crate) fn hides_function(
    classes: &std::collections::HashMap<String, crate::types::ClassInfo>,
    name: &str,
) -> bool {
    classes.get("FTP\\Connection").is_some_and(|class| class.is_internal)
        && is_private_function(name)
}

/// Identifies the internal PHP helpers and C ABI names reserved by the FTP prelude.
pub(crate) fn is_private_function(name: &str) -> bool {
    use std::{collections::HashSet, sync::OnceLock};
    use crate::parser::ast::StmtKind;

    static PRIVATE_NAMES: OnceLock<HashSet<String>> = OnceLock::new();
    let name = crate::names::php_symbol_key(name.trim_start_matches('\\'));
    if !name.starts_with("__elephc_ftp_") && !name.starts_with("elephc_ftp_") {
        return false;
    }
    PRIVATE_NAMES
        .get_or_init(|| {
            ftp_declarations()
                .into_iter()
                .filter_map(|stmt| match stmt.kind {
                    StmtKind::FunctionDecl { name, .. } if name.starts_with("__elephc_ftp_") => {
                        Some(name)
                    }
                    StmtKind::ExternFunctionDecl { name, .. } if name.starts_with("elephc_ftp_") => {
                        Some(name)
                    }
                    _ => None,
                })
                .collect()
        })
        .contains(&name)
}

/// Identifies the free functions of the compiler-injected FTP prelude.
///
/// The caller must also establish that the declaration came from internal source.
pub(crate) fn is_prelude_function(name: &str) -> bool {
    name.starts_with("ftp_") || name.starts_with("__elephc_ftp_")
}

/// Parses the PHP form of the prelude; the oracle's reference side.
#[cfg(test)]
pub(crate) fn parsed_prelude() -> Program {
    let tokens = crate::lexer::tokenize(fragments::SRC).expect("ftp prelude PHP must tokenize");
    crate::parser::parse_internal(&tokens).expect("ftp prelude PHP must parse")
}

/// Whether `program` uses this prelude's surface; the same test `inject_if_used` applies.
///
/// Also run by `crate::autoload::prelude_probe` over the autoload closure, whose files
/// are only loaded after this prelude has been decided.
pub fn program_uses_surface(program: &[Stmt]) -> bool {
    detect::program_uses_ftp(program)
}

/// Injects the ftp prelude when the program references the `ext/ftp` surface, leaving
/// every other program untouched.
///
/// `force` comes from `--with-ftp`; otherwise the decision is
/// `detect::program_uses_ftp`. The prelude carries only declarations, so prepending it
/// is order-independent: PHP hoists them.
pub fn inject_if_used(
    program: Program,
    force: bool,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        if !force && !program_uses_surface(&program) {
            return program;
        }
        let mut declarations = ftp_declarations();
        inventory.record_program("ftp", &declarations);
        declarations.extend(program);
        declarations
    })
}

#[cfg(test)]
mod oracle_tests {
    //! Purpose:
    //! Parse-parity oracle for the built ftp surface: `build::ftp_declarations` must
    //! equal the parse of the PHP form, declaration by declaration.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Spans are stripped because a built node has none and a parsed one does;
    //!   everything else (order, types, nesting, name qualification) must match.
    //! - Every diverging declaration is reported, and `ELEPHC_FTP_ORACLE_DUMP=<dir>`
    //!   writes both renderings of each.

    use super::*;
    use crate::parser::ast::StmtKind;

    /// The built declarations are the parse of the PHP form, node for node.
    #[test]
    fn built_declarations_match_the_php() {
        let parsed = parsed_prelude();
        let built = build::ftp_declarations();
        assert_eq!(
            built.len(),
            parsed.len(),
            "declaration count differs: built {} vs parsed {}",
            built.len(),
            parsed.len()
        );
        let mut differing = Vec::new();
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            let decl = declaration_label(parsed_stmt);
            let left = strip_spans(&format!("{built_stmt:?}"));
            let right = strip_spans(&format!("{parsed_stmt:?}"));
            if left == right {
                continue;
            }
            if let Ok(dir) = std::env::var("ELEPHC_FTP_ORACLE_DUMP") {
                std::fs::write(format!("{dir}/built_{decl}.txt"), left.replace("}, ", "},\n"))
                    .expect("dump built");
                std::fs::write(format!("{dir}/parsed_{decl}.txt"), right.replace("}, ", "},\n"))
                    .expect("dump parsed");
            }
            differing.push(decl);
        }
        assert!(
            differing.is_empty(),
            "built declarations differ from their PHP form: {differing:?}"
        );
    }

    /// Names one declaration for the oracle's failure message.
    fn declaration_label(stmt: &Stmt) -> String {
        match &stmt.kind {
            StmtKind::FunctionDecl { name, .. }
            | StmtKind::ClassDecl { name, .. }
            | StmtKind::ExternFunctionDecl { name, .. } => name.clone(),
            StmtKind::NamespaceBlock { .. } => "namespace".to_string(),
            _ => "other".to_string(),
        }
    }

    /// Removes span payloads so a synthetic node and a parsed node compare on structure.
    fn strip_spans(rendered: &str) -> String {
        let mut cleaned = String::with_capacity(rendered.len());
        let mut rest = rendered;
        while let Some(at) = rest.find("Span {") {
            cleaned.push_str(&rest[..at]);
            cleaned.push_str("Span");
            let after = &rest[at..];
            let close = after.find('}').map(|end| end + 1).unwrap_or(after.len());
            rest = &after[close..];
        }
        cleaned.push_str(rest);
        cleaned
    }
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Structural checks for the ftp prelude declarations.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The public function set is compared with the shared builtin catalog, so a
    //!   contract without a prelude function (or the reverse) fails here.
    //! - The extern block is compared with the bridge's exported symbols by name.

    use super::*;
    use crate::parser::ast::StmtKind;
    use elephc_builtin_contract::{contracts, PhpModule};

    /// The top-level function names the prelude declares.
    fn declared_functions() -> Vec<String> {
        ftp_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::FunctionDecl { name, .. } => Some(name),
                _ => None,
            })
            .collect()
    }

    /// The prelude declares exactly the catalogued `ftp_*` functions, and every other
    /// function is an `__elephc_ftp_*` helper.
    #[test]
    fn declares_exactly_the_catalogued_functions() {
        let declared = declared_functions();
        let mut public: Vec<&str> = declared
            .iter()
            .map(String::as_str)
            .filter(|name| !name.starts_with("__elephc_ftp_"))
            .collect();
        public.sort_unstable();
        let mut catalogued: Vec<&str> = contracts()
            .iter()
            .filter(|contract| contract.module == PhpModule::Ftp && !contract.internal)
            .map(|contract| contract.name)
            .collect();
        catalogued.sort_unstable();
        assert_eq!(public.len(), 36);
        assert_eq!(public, catalogued);
    }

    /// The surface has the session owner at the top level and `FTP\Connection` inside
    /// its namespace block, both final.
    #[test]
    fn declares_the_connection_class_in_its_namespace() {
        let declarations = ftp_declarations();
        let owner_is_final = declarations.iter().any(|stmt| {
            matches!(
                &stmt.kind,
                StmtKind::ClassDecl { name, is_final: true, .. } if name == "__elephc_ftp_session"
            )
        });
        assert!(owner_is_final, "the session owner must be a final top-level class");
        let namespaced: Vec<&Stmt> = declarations
            .iter()
            .filter_map(|stmt| match &stmt.kind {
                StmtKind::NamespaceBlock { name: Some(name), body } if name.as_str() == "FTP" => {
                    Some(body)
                }
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(namespaced.len(), 1);
        let StmtKind::ClassDecl {
            name,
            is_final,
            methods,
            ..
        } = &namespaced[0].kind
        else {
            panic!("namespace FTP must hold a class");
        };
        assert_eq!(name, "Connection");
        assert!(*is_final);
        assert!(methods.iter().any(|method| method.name == "__construct"));
        assert_ne!(namespaced[0].span.line, 0, "the class needs a synthetic span");
    }

    /// The bridge externs match its exports and stream helpers use the compiler runtime.
    #[test]
    fn extern_block_matches_the_bridge_exports() {
        let mut declared: Vec<String> = ftp_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::ExternFunctionDecl { name, library, .. } => {
                    if matches!(
                        name.as_str(),
                        "elephc_stream_path_has_user_wrapper" | "elephc_runtime_has_warning_handler"
                    ) {
                        assert!(library.is_none());
                        return None;
                    }
                    assert_eq!(library.as_deref(), Some("elephc_ftp"), "{name}");
                    Some(name)
                }
                _ => None,
            })
            .collect();
        declared.sort_unstable();
        let abi = include_str!("../crates/elephc-ftp/src/abi.rs");
        let mut exported: Vec<String> = abi
            .lines()
            .filter_map(|line| {
                let rest = line
                    .strip_prefix("pub unsafe extern \"C\" fn ")
                    .or_else(|| line.strip_prefix("pub extern \"C\" fn "))?;
                Some(rest.split('(').next().unwrap_or(rest).to_string())
            })
            .collect();
        exported.sort_unstable();
        assert!(exported.len() >= 40, "unexpected export count {}", exported.len());
        assert_eq!(declared, exported);
    }

    /// `--with-ftp` force-injects the surface for opaque dynamic eval source, and a
    /// program without the surface is left alone otherwise.
    #[test]
    fn injection_follows_use_or_force() {
        let mut inventory = crate::optimize::reachability::PreludeInventory::new();
        let untouched = inject_if_used(Vec::new(), false, &mut inventory);
        assert!(untouched.is_empty());
        let forced = inject_if_used(Vec::new(), true, &mut inventory);
        assert!(forced.iter().any(|stmt| {
            matches!(&stmt.kind, StmtKind::FunctionDecl { name, .. } if name == "ftp_connect")
        }));
        assert!(forced
            .iter()
            .any(|stmt| matches!(&stmt.kind, StmtKind::NamespaceBlock { .. })));
    }
}
