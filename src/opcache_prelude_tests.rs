#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]
//! Purpose:
//! Coordinates focused tests for OPcache prelude rendering and manifest behavior.
//!
//! Called from:
//! - cargo test through Rust's test harness.
//!
//! Key details:
//! - Shared fixtures are re-exported privately so sibling test modules can reuse them.

use crate::opcache_prelude::*;
use crate::opcache_prelude::manifest::*;
use crate::opcache_prelude::state_restriction::*;
use crate::opcache_prelude::preload::*;
use crate::opcache_prelude::restricted_status::*;
use crate::opcache_prelude::status_render::*;
use crate::opcache_prelude::scripts_configuration::*;
use crate::opcache_prelude::injection::*;
use crate::opcache_prelude::manifest_bake::*;
use crate::opcache_prelude::env_ini::*;
use crate::opcache_prelude::cli_ini::*;
use elephc_chopper::syntax::parser::ast::{Expr, Program, Stmt, StmtKind};
use elephc_core::php_version::PhpVersion;
use elephc_core::opcache::directives::{opcache_directives, DirectiveValue};
use std::path::{Path, PathBuf};

/// Injects the OPcache prelude with a throwaway declaration inventory for unit tests.
pub fn inject_for_test(
    program: Program,
    php_version: PhpVersion,
    web: bool,
    entry_path: Option<&str>,
    manifest: &[ScriptEntry],
    overrides: &[(String, String)],
    preload: Option<&PreloadStatistics>,
    strict: bool,
) -> (Program, ManifestBakeSites) {
    let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
    inject_if_used(
        program,
        php_version,
        web,
        entry_path,
        manifest,
        overrides,
        preload,
        strict,
        false,
        &crate::opcache_prelude::AutoloadedFunctions::default(),
        &mut inventory,
    )
}

mod basics;
mod env_restrict;
mod manifest_bake;
mod manifest_ini;
mod preload;

#[allow(unused_imports)]
use basics::*;
#[allow(unused_imports)]
use env_restrict::*;
#[allow(unused_imports)]
use manifest_bake::*;
#[allow(unused_imports)]
use manifest_ini::*;
#[allow(unused_imports)]
use preload::*;
