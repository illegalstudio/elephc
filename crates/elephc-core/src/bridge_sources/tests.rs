//! Purpose:
//! Reproduces stale shared-contract staticlibs with controlled source/archive timestamps.
//!
//! Called from:
//! - The compiler library's focused bridge source-discovery unit tests.
//!
//! Key details:
//! - Synthetic local dependency graphs avoid rebuilding real bridges or sleeping for timestamps.
//! - Transitive, workspace, build, target, and cyclic paths are exercised independently.
//! - The real workspace is scanned once, to require every `shared/` directory a crate embeds
//!   to be declared as one of its inputs.

use super::*;
use std::collections::BTreeSet;
use std::io::Write;

/// An isolated source tree with deterministic timestamps and automatic temporary cleanup.
struct Tree(PathBuf);

impl Tree {
    /// Creates a uniquely named root for a synthetic Cargo workspace.
    fn new() -> Self {
        let nonce = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("elephc-bridge-inputs-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    /// Writes one file and assigns its modification time without relying on filesystem resolution.
    fn write(&self, path: &str, contents: &str, second: u64) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = std::fs::File::create(path).unwrap();
        file.write_all(contents.as_bytes()).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(second))).unwrap();
    }

    /// Checks the synthetic bridge against an archive timestamp between old and changed inputs.
    fn stale(&self) -> bool {
        local_inputs_newer_than(&self.0, "bridge", SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(7200))
    }
}

impl Drop for Tree {
    /// Removes only this test's owned temporary source tree.
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

/// Verifies shared contracts invalidate separate staticlibs through all local dependency forms.
#[test]
fn bridge_source_inputs_include_transitive_contracts() {
    let tree = Tree::new();
    tree.write("Cargo.toml", "[workspace.dependencies]\nshared = { path = 'crates/shared' }\ntool = { path = 'crates/tool' }\n", 3600);
    tree.write("crates/bridge/Cargo.toml", "[dependencies]\ncontract = { path = '../contract' }\n[build-dependencies]\ntool = { workspace = true }\n[target.'cfg(unix)'.dependencies]\nplatform = { path = '../platform', optional = true }\n[dev-dependencies]\ndev = { path = '../dev' }\n", 3600);
    tree.write("crates/contract/Cargo.toml", "[dependencies]\nshared = { workspace = true }\n", 3600);
    tree.write("crates/shared/Cargo.toml", "[dependencies]\ncycle = { path = '../bridge' }\n", 3600);
    for name in ["shared", "tool", "platform"] { tree.write(&format!("crates/{name}/src/lib.rs"), "// initial input\n", 3600); }
    assert!(!tree.stale());
    for name in ["shared", "tool", "platform"] {
        tree.write(&format!("crates/{name}/src/lib.rs"), "// changed input\n", 10800);
        assert!(tree.stale(), "changed {name} must invalidate an embedded staticlib");
        tree.write(&format!("crates/{name}/src/lib.rs"), "// initial input\n", 3600);
        assert!(!tree.stale());
    }
    tree.write("crates/dev/src/lib.rs", "// development-only dependency\n", 10800);
    tree.write("crates/unrelated/src/lib.rs", "// unrelated crate\n", 10800);
    tree.write("crates/bridge/target/debug/output.a", "build output", 10800);
    assert!(!tree.stale());
}

/// Verifies lockfiles and workspace Cargo configuration also invalidate an existing archive.
#[test]
fn bridge_source_inputs_include_workspace_configuration() {
    let tree = Tree::new();
    tree.write("Cargo.toml", "[workspace]\n", 3600);
    tree.write("crates/bridge/Cargo.toml", "[package]\nname = 'bridge'\n", 3600);
    assert!(!tree.stale());
    for name in ["Cargo.toml", "Cargo.lock", ".cargo/config", ".cargo/config.toml"] {
        tree.write(name, "# changed input\n", 10800);
        assert!(tree.stale(), "changed {name} must invalidate the archive");
        tree.write(name, "# old input\n", 3600);
        assert!(!tree.stale());
    }
}

/// Verifies a directory a bridge declares as an input invalidates its archive, and that
/// another directory beside it does not.
#[test]
fn bridge_source_inputs_include_declared_shared_directories() {
    let tree = Tree::new();
    tree.write("Cargo.toml", "[workspace]\n", 3600);
    tree.write("crates/bridge/Cargo.toml", "[package]\nname = 'bridge'\n[package.metadata.elephc]\ninputs = ['../../shared/tables']\n", 3600);
    tree.write("shared/tables/zones.data", "old tables\n", 3600);
    tree.write("shared/other/unrelated.data", "unrelated\n", 10800);
    assert!(!tree.stale(), "an undeclared directory is not an input");
    tree.write("shared/tables/zones.data", "new tables\n", 10800);
    assert!(tree.stale(), "a changed declared input must invalidate the archive");
}

/// Every workspace crate whose sources reach into `shared/` lists that directory in
/// `[package.metadata.elephc] inputs`, so editing a file there rebuilds its bridge archive.
#[test]
fn every_crate_declares_the_shared_directories_it_embeds() {
    // This module now lives in the elephc-core sub-crate, so CARGO_MANIFEST_DIR is
    // crates/elephc-core: walk up to the directory that holds both `crates/` and `shared/`.
    let mut workspace = Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf();
    while !(workspace.join("crates").is_dir() && workspace.join("shared").is_dir()) {
        if !workspace.pop() {
            panic!("cannot locate the workspace root above {}", env!("CARGO_MANIFEST_DIR"));
        }
    }
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(workspace.join("crates")).unwrap().flatten() {
        let crate_dir = entry.path();
        let Some(manifest) = read_manifest(&crate_dir.join("Cargo.toml")) else { continue; };
        let declared: Vec<PathBuf> = manifest
            .as_table()
            .map(|table| declared_inputs(table, &crate_dir))
            .unwrap_or_default()
            .iter()
            .filter_map(|directory| std::fs::canonicalize(directory).ok())
            .collect();
        let mut referenced = BTreeSet::new();
        collect_shared_references(&crate_dir, &mut referenced);
        for name in referenced {
            let directory = std::fs::canonicalize(workspace.join("shared").join(&name))
                .unwrap_or_else(|_| panic!("{} names shared/{name}, which does not exist", crate_dir.display()));
            if !declared.contains(&directory) {
                missing.push(format!("{} embeds shared/{name}", crate_dir.display()));
            }
        }
    }
    assert!(missing.is_empty(), "list these in [package.metadata.elephc] inputs: {missing:?}");
}

/// Collects the `shared/<name>` directories named outside comments by the Rust sources under
/// `directory`, skipping Cargo output.
fn collect_shared_references(directory: &Path, found: &mut BTreeSet<String>) {
    let Ok(entries) = std::fs::read_dir(directory) else { return; };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "target") {
                collect_shared_references(&path, found);
            }
            continue;
        }
        if path.extension().is_none_or(|extension| extension != "rs") { continue; }
        // Test fixtures quote `shared/…` paths as strings; they are not embedded inputs.
        if path.file_name().is_some_and(|name| name == "tests.rs") { continue; }
        let Ok(text) = std::fs::read_to_string(&path) else { continue; };
        for line in text.lines().filter(|line| !line.trim_start().starts_with("//")) {
            let mut rest = line;
            while let Some(at) = rest.find("shared/") {
                let named = rest[..at].ends_with('/') || rest[..at].ends_with('"');
                rest = &rest[at + "shared/".len()..];
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-').collect();
                if named && !name.is_empty() { found.insert(name); }
            }
        }
    }
}
