//! Purpose:
//! Detects OPcache usage and injects the selected prelude functions.
//!
//! Called from:
//! - The OPcache prelude facade and sibling rendering modules.
//!
//! Key details:
//! - Per-function pay-for-use and user-declaration precedence remain authoritative.
//! - A name counts as referenced (or declared) when the entry program OR a file of the autoload
//!   closure references (or declares) it: Composer class files are loaded after this decision,
//!   so `crate::autoload::prelude_probe` scans them for `PROBED_FUNCTIONS` beforehand.

#[allow(unused_imports)]
use super::*;

/// Every function this prelude injects per name, which `crate::autoload::prelude_probe` also
/// looks for in the autoload closure: a Composer class that alone calls `ini_get()` is loaded
/// only after [`inject_if_used`] has decided, from the entry program, that nobody does.
pub const PROBED_FUNCTIONS: &[&str] = &[
    "ini_get",
    "ini_set",
    "ini_alter",
    "ini_get_all",
    GET_CONFIGURATION_FN,
    RESET_FN,
    GET_STATUS_FN,
    IS_SCRIPT_CACHED_FN,
    INVALIDATE_FN,
    COMPILE_FILE_FN,
    IS_SCRIPT_CACHED_IN_FILE_CACHE_FN,
    JIT_BLACKLIST_FN,
];

/// Prepends the OPcache prelude functions (`opcache_get_configuration`, `opcache_reset`,
/// `opcache_get_status`) each when the program references it and does not declare its
/// own, so unrelated binaries pay nothing and a user definition is not clobbered. `web`
/// is the compiler SAPI flag that selects the baked enabled/disabled state for
/// `opcache_reset` and `opcache_get_status` (a disabled cache makes `opcache_get_status`
/// return `false`, matching reference `php script.php`). The prelude
/// is hoisted function declarations only, so prepending does not change top-level
/// execution order. The rendered source is static data, so a tokenize/parse failure is
/// a compiler bug and panics rather than degrading silently.
///
/// `manifest` is the compile-time OPcache script manifest (see `ScriptEntry`). It is baked into
/// `opcache_get_status` (the `scripts` map and cached-script counts), `opcache_is_script_cached`,
/// and `opcache_compile_file`. An empty manifest renders valid PHP (empty `scripts` map, `false`
/// membership).
///
/// At THIS point the manifest is necessarily a PLACEHOLDER: the autoloaded file set does not
/// exist until `autoload::run`, which runs after name resolution — but the declarations must
/// exist BEFORE name resolution or a namespaced caller would not resolve to them. The returned
/// [`ManifestBakeSites`] records which manifest-dependent functions were injected so
/// [`bake_manifest`] can re-render exactly those against the complete manifest. See
/// [`bake_manifest`] for the full argument and the soundness of the substitution.
///
/// `entry_path` is the canonicalized entry script (`canonical_entry_path`), used ONLY for the
/// `opcache.restrict_api` decision. When that directive denies (see `restrict_api_denies`), the
/// five RESTRICTED functions render as warning + `false` instead of their normal bodies.
/// `opcache_compile_file` is deliberately NOT among them: reference PHP does not guard it —
/// VERIFIED on PHP 8.5.6, where `restrict_api=/nonexistent` still returns `true` from
/// `opcache_compile_file()` with no warning, while all five others warn and return `false`.
/// With the default empty `restrict_api` every function renders byte-identically to before.
///
/// `preload` is the compile-time `opcache.preload` block ([`preload_statistics`]), or `None` when
/// this binary does not preload (the default, and every disabled-cache binary). It only ever adds
/// the `preload_statistics` key to `opcache_get_status`; `None` renders byte-identically to before
/// the directive was supported. The UNRESOLVABLE case never reaches here — `crate::pipeline`
/// turns [`PreloadVerdict::compile_error`] into a hard compile failure BEFORE injection, exactly
/// as reference PHP fatals at startup before running a line of the script, and independently of
/// whether the program calls any OPcache function at all.
///
/// `autoloaded` describes the autoload closure (`crate::autoload::prelude_probe`): a name one of
/// its files references is injected exactly as if the entry program referenced it, a name one of
/// its files declares is left to that declaration as one in the entry program is, and an
/// interpreter-backed `eval` there counts like one in the entry program. Callers without an
/// autoload closure pass `&AutoloadedFunctions::default()`.
///
/// Runs under `elephc_chopper::syntax::compiler_stack::with_compiler_stack` (issue #1149): its usage scan walks the
/// whole program, so an embedder calling it without the CLI driver's wrapper gets the same stack
/// budget.
pub fn inject_if_used(
    program: Program,
    php_version: PhpVersion,
    web: bool,
    entry_path: Option<&str>,
    manifest: &[ScriptEntry],
    overrides: &[(String, String)],
    preload: Option<&PreloadStatistics>,
    strict: bool,
    force_ini_get: bool,
    autoloaded: &AutoloadedFunctions,
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> (Program, ManifestBakeSites) {
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| {
        inject_if_used_on_compiler_stack(
            program,
            php_version,
            web,
            entry_path,
            manifest,
            overrides,
            preload,
            strict,
            force_ini_get,
            autoloaded,
            inventory,
        )
    })
}

/// Injects ONLY the CLI ini surface (`ini_get`/`ini_set`/`ini_get_all` plus the shared
/// helpers and the `ELEPHC_INI_*` block) for a program that references them.
///
/// Used by the in-process codegen harness, whose injection chain mirrors the production
/// pipeline stage by stage and must offer the same names for tests that compile curl+ini
/// programs in-process — the curl prelude's open_basedir guard reads `ini_get` now, so a
/// curl test harness compile without this surface says `Undefined function: ini_get`.
/// The `--web` variants are excluded: the harness does not build web binaries, and the
/// production pipeline's ini block skips them for exactly the redeclaration reason the
/// block above documents.
///
/// Runs under `elephc_chopper::syntax::compiler_stack::with_compiler_stack` like every prelude injection
/// whose usage scan walks the whole program.
#[allow(dead_code)] // public test/support API; the compiler pipeline inlines the same block in `inject_if_used`.
pub fn inject_ini_wrappers(
    program: Program,
    php_version: PhpVersion,
    overrides: &[(String, String)],
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> Program {
    let ini_get_used = detect::program_references(&program, "ini_get")
        && !detect::program_declares(&program, "ini_get");
    let ini_alter_used = detect::program_references(&program, "ini_alter")
        && !detect::program_declares(&program, "ini_alter");
    let ini_set_used = (detect::program_references(&program, "ini_set") || ini_alter_used)
        && !detect::program_declares(&program, "ini_set");
    let ini_get_all_used = detect::program_references(&program, "ini_get_all")
        && !detect::program_declares(&program, "ini_get_all");
    if !(ini_get_used || ini_set_used || ini_get_all_used || ini_alter_used) {
        return program;
    }
    let mut combined = elephc_preludes::synthetic_class::internal_declarations(|| {
        let mut declarations = ini_helper_declarations(php_version, overrides);
        if ini_get_used {
            declarations.push(build::cli_ini_get_decl());
        }
        if ini_set_used {
            declarations.push(build::cli_ini_set_decl());
        }
        if ini_alter_used {
            declarations.push(elephc_preludes::shared_ini_prelude::alter_declaration());
        }
        if ini_get_all_used {
            declarations.push(ini_module_known_declaration(false));
            declarations.push(build::cli_ini_get_all_decl());
        }
        // The runtime `ELEPHC_INI_*` helper block ships with the ini surface on the CLI
        // path, exactly as the full pipeline's ini block does.
        declarations.extend(env_override_declarations());
        declarations
    });
    inventory.record_program("opcache-ini", &combined);
    combined.extend(program);
    combined
}

/// Whether a binary's OPcache configuration is the CLI default: no `--web`, and no `--ini` for an
/// `opcache.*` directive.
///
/// The eval interpreter's fallback OPcache functions answer from exactly that configuration,
/// so they are only allowed to answer for a binary that has it.
pub fn opcache_configuration_is_cli_default(web: bool, overrides: &[(String, String)]) -> bool {
    !web && !overrides
        .iter()
        .any(|(name, _)| name.to_ascii_lowercase().starts_with("opcache."))
}

/// The body of [`inject_if_used`], run on the stack `with_compiler_stack` sized.
fn inject_if_used_on_compiler_stack(
    program: Program,
    php_version: PhpVersion,
    web: bool,
    entry_path: Option<&str>,
    manifest: &[ScriptEntry],
    overrides: &[(String, String)],
    preload: Option<&PreloadStatistics>,
    strict: bool,
    force_ini_get: bool,
    autoloaded: &AutoloadedFunctions,
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> (Program, ManifestBakeSites) {
    let mut sites = ManifestBakeSites {
        restricted: restrict_api_denies(entry_path, php_version.version_id(), overrides),
        ..ManifestBakeSites::default()
    };

    // One compile-time decision shared by all five restricted functions.
    let restricted = sites.restricted;
    let warning = || {
        restrict_api_warning(true).expect("a restricted function always carries the warning")
    };

    // Whether the runtime `ELEPHC_INI_*` helper block has to be emitted here. It is needed by
    // `opcache_get_configuration`'s directives array (including the RESTRICTED form's dead
    // array exit, which still has to name-resolve) and by the `opcache.*` INI dispatcher's
    // raw-string arms. Under `--web` the web prelude owns the block — emitting it here too would
    // be a redeclaration — so the flag is only ever consulted on the `!web` path below.
    let mut needs_env_helpers = false;

    // The declarations are BUILT under the internal source mode, which is what the PHP form got
    // from `parse_internal`: the mode is read off a thread-local as each node is created, and
    // this runs inside a pipeline that has `SourceMode::Php` installed for the user's program.
    let mut declarations = elephc_preludes::synthetic_class::internal_declarations(|| {
        let mut declarations: Program = Vec::new();

        // A reference, or a user declaration, in the entry program or in a file of the
        // autoload closure.
        let references = |name: &str| {
            autoloaded.references(name) || detect::program_references(&program, name)
        };
        let declares =
            |name: &str| autoloaded.declares(name) || detect::program_declares(&program, name);

        // Whether THIS binary gets an `ini_set()` that can install an override. The
        // configuration literal below consults the override store only then: without such a
        // wrapper no override can exist, and the store's helper is injected with the INI
        // surface, so referencing it anyway would be an undefined function.
        //
        // Under `--web` the web prelude owns the `ini_set` name and emits it
        // UNCONDITIONALLY (pay-for-use there comes from
        // `prune_unreachable_prelude_functions`, not from a reference check), and its body
        // runs the same opcache arms — so the flag is simply true.
        // `ini_alter()` is php-src's alias of `ini_set()`: its injected wrapper calls the
        // `ini_set()` one, so a reference to either needs it.
        let ini_alter_used = references("ini_alter") && !declares("ini_alter");
        let ini_set_injected = web
            || ((references("ini_set") || ini_alter_used)
                && !declares("ini_set"));

        // Interpreter-backed eval can select an OPcache callable at runtime, including
        // literal fragments with computed names. Supply declarations in configured binaries,
        // while native and scope-only literals keep their no-interpreter startup behavior.
        let eval_reads_opcache =
            !opcache_configuration_is_cli_default(web, overrides)
                && (autoloaded.has_bridge_eval() || detect::program_has_bridge_eval(&program));
        let wanted = |name: &str| {
            (references(name) || eval_reads_opcache)
                && !declares(name)
        };

        if wanted(GET_CONFIGURATION_FN) {
            needs_env_helpers = true;
            let configuration = configuration_expr(php_version, overrides, ini_set_injected);
            declarations.push(if restricted {
                build::restricted_get_configuration_decl(configuration, warning())
            } else {
                build::get_configuration_decl(configuration)
            });
        }

        if wanted(RESET_FN) {
            declarations.push(if restricted {
                build::restricted_reset_decl(warning())
            } else {
                build::reset_decl(cache_enabled(php_version, web, overrides))
            });
        }

        if wanted(GET_STATUS_FN) {
            // Manifest-dependent even when restricted: the restricted gate keeps the array exit
            // (as a dead branch) so the `array|false` signature survives, and that exit still
            // carries the `scripts` map and the cached-script counts.
            sites.get_status = true;
            declarations.push(get_status_declaration(
                php_version,
                web,
                manifest,
                overrides,
                restricted,
                preload,
            ));
        }

        if wanted(IS_SCRIPT_CACHED_FN) {
            // The restricted body is a bare warning + `false` with no manifest in it, so only the
            // normal body is a bake site.
            sites.is_script_cached = !restricted;
            declarations.push(if restricted {
                build::restricted_is_script_cached_decl(warning())
            } else {
                is_script_cached_declaration(php_version, web, manifest, overrides)
            });
        }

        if wanted(INVALIDATE_FN) {
            // The restricted body warns and returns `false` with no manifest in it, so only the
            // normal body is a bake site.
            sites.invalidate = !restricted;
            declarations.push(if restricted {
                build::restricted_invalidate_decl(warning())
            } else {
                invalidate_declaration(php_version, web, manifest, overrides, strict)
            });
        }

        // NOT restricted in reference PHP (verified) — always the normal body.
        if wanted(COMPILE_FILE_FN) {
            sites.compile_file = true;
            declarations.push(compile_file_declaration(php_version, web, manifest, overrides));
        }

        if wanted(IS_SCRIPT_CACHED_IN_FILE_CACHE_FN) {
            // Carries no manifest either way — it asks the ON-DISK cache through
            // `__elephc_opcache_rt_in_file_cache`, not the baked script list — so it is
            // never a bake site. It used to be a hardcoded `false` justified by "elephc has
            // no file cache", which stopped being true the moment this branch shipped
            // `file_store` and `opcache.file_cache`.
            declarations.push(if restricted {
                build::restricted_is_script_cached_in_file_cache_decl(warning())
            } else {
                build::is_script_cached_in_file_cache_decl()
            });
        }

        // NOT restricted in reference PHP (verified) — always the normal body, and it needs no
        // baked compile-time data at all.
        if wanted(JIT_BLACKLIST_FN) {
            declarations.push(build::jit_blacklist_decl());
        }

        // The in-process OPcache state block, emitted ONCE for whichever of the five
        // state-touching functions were injected. `opcache_get_status` needs it for
        // `restart_pending` and for the `scripts` map's `timestamp` / `last_used`;
        // `opcache_reset` for the restart latch; the three path functions for the discard set.
        // Unlike the INI/env helpers this is NOT web-gated, because `crate::web_prelude` never
        // emits a copy — the OPcache functions themselves are injected from here under `--web` too.
        let needs_state_helpers = [
            RESET_FN,
            GET_STATUS_FN,
            IS_SCRIPT_CACHED_FN,
            INVALIDATE_FN,
            COMPILE_FILE_FN,
        ]
        .iter()
        .any(|name| wanted(name));
        if needs_state_helpers {
            declarations.extend(build::state_helper_decls());
        }

        // The `opcache.*` INI surface (`ini_get`/`ini_set`/`ini_get_all`) for CLI binaries.
        // Under `--web` the session-aware definitions in `web_prelude` own these three names
        // (and consult the shared opcache helpers themselves), so the CLI wrappers are injected
        // only when NOT web — otherwise a `--web` build would redeclare `ini_get`. Each wrapper
        // is pay-for-use with its own redeclaration guard; the shared helpers are injected once
        // whenever any of the three is.
        if !web {
            // `force_ini_get` covers the tokenizer memory guard when `--ini memory_limit=...`
            // configured a limit but the user program never mentions `ini_get`: the guard has to
            // read the active Core INI value instead of falling back to the compiled heap size.
            let ini_get_used = (force_ini_get || references("ini_get"))
                && !declares("ini_get");
            // Inside `if !web`, so the flag reduces to the CLI reference check.
            let ini_set_used = ini_set_injected;
            let ini_get_all_used = references("ini_get_all")
                && !declares("ini_get_all");
            if ini_get_used || ini_set_used || ini_get_all_used {
                needs_env_helpers = true;
                declarations.extend(ini_helper_declarations(php_version, overrides));
                declarations.extend(elephc_preludes::shared_ini_prelude::memory_limit_state_decls(
                    &elephc_preludes::shared_ini_prelude::memory_limit_initial(overrides),
                ));
                if ini_get_used {
                    declarations.push(build::cli_ini_get_decl());
                }
                if ini_set_used {
                    declarations.push(build::cli_ini_set_decl());
                }
                if ini_get_all_used {
                    // The known-module predicate is only reachable from ini_get_all's extension
                    // filter, so it is injected with it rather than with the shared helpers.
                    declarations.push(ini_module_known_declaration(false));
                    declarations.push(build::cli_ini_get_all_decl());
                }
            }
        }

        // The alias rides on whichever `ini_set()` this binary has, the CLI wrapper above or
        // the `--web` one, which the web prelude always declares.
        if ini_alter_used {
            declarations.push(elephc_preludes::shared_ini_prelude::alter_declaration());
        }

        // The runtime `ELEPHC_INI_*` helper block, emitted ONCE and only on the CLI path (under
        // `--web` the web prelude bakes it). It is appended last because these are hoisted
        // function declarations: order among them is irrelevant.
        if !web && needs_env_helpers {
            declarations.extend(env_override_declarations());
        }

        declarations
    });

    if declarations.is_empty() {
        return (program, ManifestBakeSites::default());
    }

    // Per-function injection remains the cheapest first filter; whole-program
    // declaration reachability is the conservative backstop for injected helpers.
    inventory.record_program("opcache", &declarations);
    declarations.extend(program);
    (declarations, sites)
}
