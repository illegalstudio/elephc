//! Purpose:
//! Defines include-discovery output records and accumulation behavior.
//! Tracks discovered statements, include entries, function variants, errors, and active symbols.
//!
//! Called from:
//! - `crate::resolver::discovery` walkers and function-variant rewriting.
//!
//! Key details:
//! - Output merging preserves deterministic discovery order while collecting branch-specific variant metadata.

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};
use std::path::{Path, PathBuf};

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Stmt, StmtKind};

use super::super::declarations::extract_discoverable_declarations;
use super::super::engine::resolve_stmts;
use super::super::function_variants;
use super::super::state::ResolveState;

/// Accumulated output from include discovery across all walked branches.
/// Contains all collected declarations organized by file, along with a registry
/// mapping file+function pairs to their discovered variants.
pub(in crate::resolver) struct IncludeDiscovery {
    pub(in crate::resolver) declarations: Vec<Stmt>,
    pub(in crate::resolver) function_variants: FunctionVariantRegistry,
    /// The file each discovered class-like was declared in, keyed like
    /// `ResolveState::declared_class_files`. Discovery reaches files the resolution pass never
    /// expands (an `include_once` in a method body stays a run-time include), so this is the only
    /// record of where their declarations came from.
    pub(in crate::resolver) class_files: crate::fast_hash::FastMap<String, String>,
    /// The same record for functions.
    pub(in crate::resolver) function_files: crate::fast_hash::FastMap<String, String>,
}

/// A key identifying a specific function variant within a concrete file path.
/// Combines the canonical file path with a case-normalized PHP function name
/// to uniquely locate a function declaration across the include graph.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::resolver) struct FunctionVariantKey {
    canonical: PathBuf,
    function_key: String,
}

impl FunctionVariantKey {
    /// Creates a new variant key from a file path and function name.
    pub(in crate::resolver) fn new(canonical: &Path, function_name: &str) -> Self {
        Self {
            canonical: canonical.to_path_buf(),
            function_key: php_symbol_key(function_name),
        }
    }

    /// The physical file the keyed declaration was written in.
    pub(in crate::resolver) fn canonical(&self) -> &Path {
        &self.canonical
    }
}

/// Metadata for a single discovered function variant.
/// `public_name` is the name used in the including file; `variant_name` is the
/// unique internal name assigned to disambiguate multiple definitions.
#[derive(Clone, Debug)]
pub(in crate::resolver) struct FunctionVariantInfo {
    pub(in crate::resolver) public_name: String,
    pub(in crate::resolver) variant_name: String,
}

/// A map from `FunctionVariantKey` to metadata about the discovered variant.
/// Used to track which file+function pairs have been loaded and rename them
/// to disambiguate multiple definitions in different include branches.
pub(in crate::resolver) type FunctionVariantRegistry = HashMap<FunctionVariantKey, FunctionVariantInfo>;

/// A single file's contribution to the discovery output.
/// Tracks the file's canonical path, source statements, resolved declarations,
/// include context, and exclusivity constraints for branching/looping scenarios.
#[derive(Clone)]
pub(in crate::resolver) struct DiscoveryEntry {
    pub(in crate::resolver) canonical: PathBuf,
    pub(in crate::resolver) span: crate::span::Span,
    pub(in crate::resolver) declarations: Vec<Stmt>,
    source_stmts: Vec<Stmt>,
    base_dir: PathBuf,
    declaration_state: ResolveState,
    include_chain: Vec<PathBuf>,
    pub(in crate::resolver) repeatable: bool,
    /// Records this file's own once guard, independently of an enclosing once include.
    explicitly_once: bool,
    pub(in crate::resolver) exclusive_group: Option<String>,
    pub(in crate::resolver) exclusive_branch: Option<usize>,
}

/// Accumulates all discovery entries from a single include-walk pass.
/// The entries preserve discovery order and carry exclusivity metadata used
/// to deduplicate or branch across alternative include paths.
#[derive(Default)]
pub(super) struct DiscoveryOutput {
    entries: Vec<DiscoveryEntry>,
}

impl DiscoveryOutput {
    /// Adds a new entry to the output if it has declarations and is either
    /// repeatable or has not already been included. Entries become non-repeatable
    /// unless explicitly marked otherwise.
    pub(super) fn push(
        &mut self,
        canonical: PathBuf,
        span: crate::span::Span,
        declarations: Vec<Stmt>,
        source_stmts: Vec<Stmt>,
        base_dir: PathBuf,
        declaration_state: ResolveState,
        include_chain: Vec<PathBuf>,
        repeatable: bool,
    ) {
        if declarations.is_empty() {
            return;
        }
        if !repeatable && self.contains_canonical(&canonical) {
            return;
        }
        self.entries.push(DiscoveryEntry {
            canonical,
            span,
            declarations,
            source_stmts,
            base_dir,
            declaration_state,
            include_chain,
            repeatable,
            explicitly_once: !repeatable,
            exclusive_group: None,
            exclusive_branch: None,
        });
    }

    /// Merges declarations in order, sharing each explicit once file across nested outputs.
    pub(super) fn extend(&mut self, other: DiscoveryOutput) {
        for entry in other.entries {
            // An enclosing once guard only limits repetition of its own body: a plain child
            // include can still redeclare an earlier file and must retain that diagnosis.
            if entry.explicitly_once && self.contains_canonical(&entry.canonical) {
                continue;
            }
            self.entries.push(entry);
        }
    }

    /// Returns true if any entry in this output has the given canonical path.
    fn contains_canonical(&self, canonical: &Path) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.canonical.as_path() == canonical)
    }

    /// Merges entries from a branch that should only contribute once.
    /// Marks all entries from `other` as non-repeatable before appending so they
    /// are excluded on subsequent encounters within the same branch.
    pub(super) fn extend_once_guarded(&mut self, mut other: DiscoveryOutput) {
        for entry in &mut other.entries {
            entry.repeatable = false;
        }
        self.extend(other);
    }

    /// Merges entries from a loop body, replaying repeatable entries once more
    /// after the full output is appended. Preserves the original discovery order
    /// while ensuring loop-iterated files are included at least twice if marked repeatable.
    pub(super) fn extend_loop_body(&mut self, other: DiscoveryOutput) {
        let repeated = other
            .entries
            .iter()
            .filter(|entry| entry.repeatable)
            .cloned()
            .collect::<Vec<_>>();
        self.extend(other);
        self.entries.extend(repeated);
    }

    /// Merges multiple alternative discovery outputs from branching conditionals.
    /// Assigns a common `exclusive_group` to all entries and assigns each entry a
    /// distinct `exclusive_branch` index. Entries appearing in multiple branches are
    /// deduplicated by canonical path while preserving their repeatability flags.
    pub(super) fn merge_alternatives(alternatives: Vec<DiscoveryOutput>, group_id: String) -> DiscoveryOutput {
        let mut order: Vec<PathBuf> = Vec::new();
        let mut merged: HashMap<PathBuf, (DiscoveryEntry, usize)> = HashMap::default();

        for (branch_idx, alternative) in alternatives.into_iter().enumerate() {
            let mut branch_order: Vec<PathBuf> = Vec::new();
            let mut branch: HashMap<PathBuf, (DiscoveryEntry, usize)> = HashMap::default();

            for mut entry in alternative.entries {
                if entry.exclusive_group.is_none() {
                    entry.exclusive_group = Some(group_id.clone());
                    entry.exclusive_branch = Some(branch_idx);
                }
                let key = entry.canonical.clone();
                let branch_entry = branch.entry(key.clone()).or_insert_with(|| {
                    branch_order.push(key);
                    (entry.clone(), 0)
                });
                branch_entry.0.repeatable |= entry.repeatable;
                branch_entry.0.explicitly_once &= entry.explicitly_once;
                branch_entry.1 += 1;
            }

            for key in branch_order {
                let (entry, count) = branch.remove(&key).expect("branch key should exist");
                let merged_entry = merged.entry(key.clone()).or_insert_with(|| {
                    order.push(key);
                    (entry.clone(), 0)
                });
                merged_entry.0.repeatable |= entry.repeatable;
                merged_entry.0.explicitly_once &= entry.explicitly_once;
                merged_entry.1 = merged_entry.1.max(count);
            }
        }

        let mut output = DiscoveryOutput::default();
        for key in order {
            let (entry, count) = merged.remove(&key).expect("merged key should exist");
            for _ in 0..count {
                output.entries.push(entry.clone());
            }
        }
        output
    }

    /// Converts the accumulated discovery output into the final `IncludeDiscovery`.
    /// Runs two passes of function-variant rewriting and rebuilds declarations
    /// from source statements using the resolved function variant registry.
    pub(super) fn into_include_discovery(mut self) -> Result<IncludeDiscovery, CompileError> {
        // Where each discovered declaration came from. Discovery reaches files the resolution
        // pass never expands -- an `include_once` in a method body, which Symfony's dumped
        // container writes for service classes, stays a run-time include -- so without this the
        // build never learned the file was compiled: the autoload walk skipped the already
        // declared class, and the runtime autoloader's include of its file was refused.
        let mut sources = ResolveState::default();
        for entry in &self.entries {
            super::super::engine_includes::record_declaration_sources(
                &entry.source_stmts,
                &entry.canonical,
                &mut sources,
            )?;
        }
        let (_, preliminary_function_variants) =
            function_variants::rewrite_include_loaded_function_variants(&mut self.entries);
        self.rebuild_declarations(&preliminary_function_variants)?;
        let (groups, function_variants) =
            function_variants::rewrite_include_loaded_function_variants(&mut self.entries);
        let mut declarations = groups;
        let mut anonymous_classes = HashSet::default();
        declarations.extend(self.entries
            .into_iter()
            .map(|entry| {
                Stmt::new(
                    StmtKind::NamespaceBlock {
                        name: None,
                        body: without_repeated_anonymous_classes(
                            entry.declarations,
                            &mut anonymous_classes,
                        ),
                    },
                    entry.span,
                )
            })
        );
        Ok(IncludeDiscovery {
            declarations,
            function_variants,
            class_files: sources.declared_class_files,
            function_files: sources.declared_function_files,
        })
    }

    /// Re-resolves all entries against the function variant registry and updates
    /// their declarations. This is called after variant rewriting to ensure
    /// declarations reflect the correct resolved symbols.
    fn rebuild_declarations(
        &mut self,
        function_variants: &FunctionVariantRegistry,
    ) -> Result<(), CompileError> {
        for entry in &mut self.entries {
            let mut declaration_declared_once = HashSet::default();
            let mut declaration_include_chain = entry.include_chain.clone();
            let mut declaration_state = entry.declaration_state.clone();
            let resolved_declarations = resolve_stmts(
                entry.source_stmts.clone(),
                &entry.base_dir,
                &mut declaration_declared_once,
                &mut declaration_include_chain,
                &mut declaration_state,
                function_variants,
            )?;
            entry.declarations = extract_discoverable_declarations(&resolved_declarations);
        }
        Ok(())
    }
}

/// Drops each anonymous class `seen` already holds, recording the others.
///
/// A file an ordinary `require` loads twice contributes one entry per load, and both declare its
/// anonymous classes under the same name (the name is derived from the file and the class's
/// position in it). PHP accepts the repeat, so the class is declared once and both bodies
/// construct it; a repeated named class still reaches the checker as a duplicate.
fn without_repeated_anonymous_classes(stmts: Vec<Stmt>, seen: &mut HashSet<String>) -> Vec<Stmt> {
    stmts
        .into_iter()
        .filter_map(|stmt| {
            let span = stmt.span;
            match stmt.kind {
                StmtKind::ClassDecl { ref name, .. } if crate::parser::is_anonymous_class_name(name) => {
                    seen.insert(name.clone()).then_some(stmt)
                }
                StmtKind::NamespaceBlock { name, body } => Some(Stmt::new(
                    StmtKind::NamespaceBlock {
                        name,
                        body: without_repeated_anonymous_classes(body, seen),
                    },
                    span,
                )),
                StmtKind::Synthetic(body) => Some(Stmt::new(
                    StmtKind::Synthetic(without_repeated_anonymous_classes(body, seen)),
                    span,
                )),
                _ => Some(stmt),
            }
        })
        .collect()
}
