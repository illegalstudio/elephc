//! Purpose:
//! Checks the source stripping that keeps the published compiler crate under the crates.io
//! size limit: `scripts/ci/strip_package_sources.py` may remove comments and `#[cfg(test)]`
//! modules from the package sources, and nothing else.
//!
//! Called from:
//! - `cargo test --test integration package_strip_tests::`.
//!
//! Key details:
//! - Every stripped file is compared with its original as a proc-macro2 token stream, an
//!   independent Rust lexer: a comment the script misreads inside a string or char literal fails
//!   here, on the pull request, instead of in the release.
//! - Needs `python3`, like the other CI scripts.
//! - Also covers how `build.rs` adopts the build id of the release index, which the stripped
//!   sources of the published crate could not reproduce.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;

use proc_macro2::{Delimiter, Group, Spacing, TokenStream, TokenTree};

#[path = "../build.rs"]
#[allow(dead_code)]
mod build_script;

/// The root of the compiler package: the runtime `CARGO_MANIFEST_DIR` that cargo and nextest
/// set (remapped when CI runs prebuilt test binaries elsewhere), or the build-time one.
fn root() -> PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from)
}

/// A directory removed when dropped, so a failing assertion leaves nothing behind.
struct Scratch(PathBuf);

impl Drop for Scratch {
    /// Removes the directory and everything in it.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Runs the strip script on the package sources and returns the directory it wrote them to.
fn stripped_sources() -> Scratch {
    let dir = std::env::temp_dir().join(format!("elephc_package_strip_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let scratch = Scratch(dir);
    let status = Command::new("python3")
        .arg("-B")
        .arg(root().join("scripts/ci/strip_package_sources.py"))
        .arg("--root")
        .arg(root())
        .arg("--output")
        .arg(&scratch.0)
        .status()
        .expect("run python3");
    assert!(status.success(), "strip_package_sources.py failed");
    scratch
}

/// Every Rust file the script reads, relative to the package root.
fn package_sources(dir: &Path, prefix: &str, files: &mut Vec<String>) {
    for entry in fs::read_dir(dir).expect("read a source directory") {
        let path = entry.expect("read a directory entry").path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let relative = format!("{prefix}{name}");
        if path.is_dir() {
            package_sources(&path, &format!("{relative}/"), files);
        } else if name.ends_with(".rs") {
            files.push(relative);
        }
    }
}

/// Whether the published crate keeps the doc comments of `path` (docs.rs shows them).
fn keeps_docs(path: &str) -> bool {
    path == "src/lib.rs" || path.starts_with("src/api/")
}

/// Whether `tree` is the punctuation character `ch`.
fn is_punct(tree: Option<&TokenTree>, ch: char) -> bool {
    matches!(tree, Some(TokenTree::Punct(punct)) if punct.as_char() == ch)
}

/// Whether `tree` is the identifier `name`.
fn is_ident(tree: Option<&TokenTree>, name: &str) -> bool {
    matches!(tree, Some(TokenTree::Ident(ident)) if ident == name)
}

/// The bracket group of the attribute `#[...]` (or `#![...]` when `inner`) starting at `i`.
fn attribute(trees: &[TokenTree], i: usize, inner: bool) -> Option<&Group> {
    if !is_punct(trees.get(i), '#') || (inner && !is_punct(trees.get(i + 1), '!')) {
        return None;
    }
    match trees.get(i + 1 + usize::from(inner)) {
        Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Bracket => Some(group),
        _ => None,
    }
}

/// Whether an attribute body is `doc = "..."`, the form doc comments take.
fn is_doc(group: &Group) -> bool {
    let body: Vec<TokenTree> = group.stream().into_iter().collect();
    body.len() == 3 && is_ident(body.first(), "doc") && is_punct(body.get(1), '=')
        && matches!(body[2], TokenTree::Literal(_))
}

/// Whether an attribute body is exactly `cfg(test)`.
fn is_cfg_test(group: &Group) -> bool {
    let body: Vec<TokenTree> = group.stream().into_iter().collect();
    match body.as_slice() {
        [TokenTree::Ident(cfg), TokenTree::Group(args)] if cfg == "cfg" => {
            let args: Vec<TokenTree> = args.stream().into_iter().collect();
            args.len() == 1 && is_ident(args.first(), "test")
        }
        _ => false,
    }
}

/// The index past the `[pub[(...)]] mod name;` or `mod name { ... }` item starting at `i`.
fn module_end(trees: &[TokenTree], mut i: usize) -> Option<usize> {
    if is_ident(trees.get(i), "pub") {
        i += 1;
        if matches!(trees.get(i), Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Parenthesis) {
            i += 1;
        }
    }
    let named = is_ident(trees.get(i), "mod") && matches!(trees.get(i + 1), Some(TokenTree::Ident(_)));
    let body = match trees.get(i + 2) {
        Some(TokenTree::Punct(punct)) => punct.as_char() == ';',
        Some(TokenTree::Group(group)) => group.delimiter() == Delimiter::Brace,
        _ => false,
    };
    (named && body).then_some(i + 3)
}

/// Appends one token, recursing into groups.
fn emit(tree: &TokenTree, keep_docs: bool, out: &mut Vec<String>) {
    match tree {
        TokenTree::Group(group) => {
            let (open, close) = match group.delimiter() {
                Delimiter::Parenthesis => ("(", ")"),
                Delimiter::Brace => ("{", "}"),
                Delimiter::Bracket => ("[", "]"),
                Delimiter::None => ("<none>", "</none>"),
            };
            out.push(open.to_string());
            flatten(group.stream(), keep_docs, out);
            out.push(close.to_string());
        }
        TokenTree::Punct(punct) => {
            let joint = if punct.spacing() == Spacing::Joint { "+" } else { "" };
            out.push(format!("{}{joint}", punct.as_char()));
        }
        TokenTree::Ident(ident) => out.push(ident.to_string()),
        TokenTree::Literal(literal) => out.push(literal.to_string()),
    }
}

/// Flattens a token stream the way the published crate must see it: without `#[cfg(test)]`
/// modules and, unless `keep_docs`, without doc attributes.
fn flatten(stream: TokenStream, keep_docs: bool, out: &mut Vec<String>) {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    let mut i = 0;
    while i < trees.len() {
        let mut attrs = Vec::new();
        while let Some(group) = attribute(&trees, i + attrs.len() * 2, false) {
            attrs.push(group);
        }
        let after = i + attrs.len() * 2;
        if attrs.iter().any(|group| is_cfg_test(group)) {
            if let Some(end) = module_end(&trees, after) {
                i = end;
                continue;
            }
        }
        for (k, group) in attrs.iter().enumerate() {
            if keep_docs || !is_doc(group) {
                emit(&trees[i + k * 2], keep_docs, out);
                emit(&trees[i + k * 2 + 1], keep_docs, out);
            }
        }
        i = after;
        if let Some(group) = attribute(&trees, i, true) {
            if keep_docs || !is_doc(group) {
                trees[i..i + 3].iter().for_each(|tree| emit(tree, keep_docs, out));
            }
            i += 3;
        } else if i < trees.len() {
            emit(&trees[i], keep_docs, out);
            i += 1;
        }
    }
}

/// The comparable tokens of a source file.
fn tokens(source: &str, keep_docs: bool) -> Result<Vec<String>, String> {
    let stream = TokenStream::from_str(source).map_err(|err| err.to_string())?;
    let mut out = Vec::new();
    flatten(stream, keep_docs, &mut out);
    Ok(out)
}

/// Compares one stripped file with its original, describing the first difference.
fn compare(path: &str, original: &str, stripped: &str) -> Result<(), String> {
    if original.matches('\n').count() != stripped.matches('\n').count() {
        return Err(format!("{path}: the stripped file has a different number of lines"));
    }
    let keep_docs = keeps_docs(path);
    let before = tokens(original, keep_docs).map_err(|err| format!("{path}: original: {err}"))?;
    let after = tokens(stripped, keep_docs).map_err(|err| format!("{path}: stripped: {err}"))?;
    if before == after {
        return Ok(());
    }
    let at = before.iter().zip(&after).take_while(|(a, b)| a == b).count();
    let window = |tokens: &[String]| tokens[at.saturating_sub(6)..(at + 6).min(tokens.len())].join(" ");
    Err(format!(
        "{path}: tokens differ at #{at}\n  original: {}\n  stripped: {}",
        window(&before),
        window(&after)
    ))
}

/// The stripped package sources keep every token of the originals except comments and
/// `#[cfg(test)]` modules, and keep every line where it was.
#[test]
fn stripping_removes_only_comments_and_test_modules() {
    let scratch = stripped_sources();
    let root = root();
    let mut files = vec!["build.rs".to_string()];
    package_sources(&root.join("src"), "src/", &mut files);

    let removed: Vec<&String> = files.iter().filter(|path| !scratch.0.join(path).is_file()).collect();
    assert!(!removed.is_empty(), "the script removed no test file");
    for path in &removed {
        assert!(
            !keeps_docs(path) && path.as_str() != "src/main.rs" && path.as_str() != "build.rs",
            "the script removed {path}, which the published crate needs"
        );
    }

    let kept: Vec<&String> = files.iter().filter(|path| scratch.0.join(path).is_file()).collect();
    let workers = std::thread::available_parallelism().map_or(4, |count| count.get());
    let failures: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = kept
            .chunks(kept.len().div_ceil(workers))
            .map(|chunk| {
                let (root, stripped) = (&root, &scratch.0);
                scope.spawn(move || {
                    chunk
                        .iter()
                        .filter_map(|path| {
                            let original = fs::read_to_string(root.join(path)).expect("read an original");
                            let output = fs::read_to_string(stripped.join(path)).expect("read a stripped file");
                            compare(path, &original, &output).err()
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().flat_map(|handle| handle.join().expect("a comparison thread")).collect()
    });
    assert!(failures.is_empty(), "{} files changed beyond comments and test modules:\n{}", failures.len(),
        failures.iter().take(10).cloned().collect::<Vec<_>>().join("\n"));
}

/// The comparison itself notices a token the script must never remove, and accepts the removals
/// the script is allowed to make.
#[test]
fn comparison_tells_comments_from_code() {
    let original = "/// Docs.\nfn f() -> &'static str { \"a // b\" } // trailing\n#[cfg(test)]\nmod tests { fn t() {} }\n";
    let stripped = "\nfn f() -> &'static str { \"a // b\" }\n\n\n";
    assert_eq!(compare("src/x.rs", original, stripped), Ok(()));
    let truncated = "\nfn f() -> &'static str { \"a \" }\n\n\n";
    assert!(compare("src/x.rs", original, truncated).is_err());
    let undocumented = "\nfn f() -> &'static str { \"a // b\" }\n\n\n";
    assert!(compare("src/api/x.rs", original, undocumented).is_err(), "src/api keeps its docs");
    assert!(compare("src/x.rs", original, "fn f() -> &'static str { \"a // b\" }\n").is_err(), "lines move");
}

/// `build.rs` takes the compiler build id from the release index, and none from a checkout's
/// empty index.
#[test]
fn build_script_adopts_the_release_build_id() {
    let index = "{\n  \"format\": 1,\n  \"elephc_version\": \"0.27.11\",\n  \"compiler_build_id\": \"0123456789abcdef\",\n  \"bundles\": {}\n}\n";
    assert_eq!(build_script::released_build_id(index), Some("0123456789abcdef"));
    assert_eq!(build_script::released_build_id(""), None);
    let broken = std::panic::catch_unwind(|| build_script::released_build_id("{\"compiler_build_id\": \"xyz\"}"));
    assert!(broken.is_err(), "a malformed id must fail the build");
}

/// `build.rs` watches the release index only through a path that exists: a missing watched
/// path makes Cargo rerun the script, and recompile the compiler, on every build.
#[test]
fn build_script_watches_only_existing_index_paths() {
    let root = std::env::temp_dir().join(format!("elephc_index_watch_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("create scratch");
    assert_eq!(build_script::index_watch_path(&root), None, "a checkout has neither");
    fs::create_dir_all(root.join("release")).expect("create release dir");
    assert_eq!(build_script::index_watch_path(&root), Some(root.join("release")));
    fs::write(root.join("release/bridge-bundles.json"), "{}").expect("write index");
    assert_eq!(build_script::index_watch_path(&root), Some(root.join("release/bridge-bundles.json")));
    let _ = fs::remove_dir_all(&root);
}
