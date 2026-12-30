//! Purpose: check Cargo edges and the symbols physically present in Magician.
//! Called from: the audit driver and metadata fixtures.
//! Key details: include renamed and conditional edges, exclude build and dev edges.

use super::*;
use serde_json::json;
use std::collections::HashMap;

/// Preserve diagnostics from missing tools and malformed archives.
pub fn run(cmd: &mut Command) -> Result<String> {
    let output = cmd.output()?;
    if !output.status.success() {
        return Err(format!("{cmd:?}: {}", String::from_utf8_lossy(&output.stderr)).into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

/// Inspect only objects from Memoir, keeping platform nm away from unrelated members.
pub fn archive(p: &Path) -> Result<Report> {
    let p = p.canonicalize()?;
    let list = run(Command::new("ar").arg("t").arg(&p))?;
    let names: Vec<_> = list
        .lines()
        .filter(|n| n.starts_with("elephc_memoir-") && n.ends_with(".o"))
        .collect();
    if names.is_empty() {
        return Ok(symbols(""));
    }
    if names.iter().any(|n| n.contains('/')) {
        return Err("unexpected archive member path".into());
    }
    let dir = tempfile::Builder::new().prefix("memoir-symbols-").tempdir()?;
    run(Command::new("ar")
        .current_dir(dir.path())
        .arg("x")
        .arg(p)
        .args(&names))?;
    Ok(symbols(&run(Command::new("nm")
        .current_dir(dir.path())
        .arg("-gU")
        .args(names))?))
}

/// Recognize length-prefixed Rust symbols in both mangling schemes.
pub fn symbols(s: &str) -> Report {
    let mut r = Report::default();
    for name in ["allocate", "resolve", "release"] {
        if !s.contains(&format!("13elephc_memoir12eval_buffers{}{name}", name.len())) {
            r.add("archive-runtime", 0, format!("missing eval_buffers::{name}"))
        }
    }
    if s.lines()
        .any(|l| l.contains("elephc_memoir") && l.contains("codegen_root"))
    {
        r.add("archive-codegen", 0, "compiler emitter present in Magician")
    }
    r
}

/// Read arrays from Cargo's JSON representation.
fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// Compare canonical paths, retaining absolute fixture paths that do not exist.
fn path(v: &Value) -> PathBuf {
    let p = PathBuf::from(v.as_str().unwrap_or(""));
    p.canonicalize().unwrap_or(p)
}

/// Validate all workspace consumers, including cycles and transitive paths.
pub fn metadata(root: &Path, m: &Value) -> Report {
    let mut r = Report::default();
    if path(&m["workspace_root"]) != root {
        r.add("workspace", 0, "Cargo metadata belongs to another workspace");
        return r;
    }
    let packages: Vec<_> = array(&m["packages"])
        .iter()
        .filter(|p| array(&m["workspace_members"]).contains(&p["id"]))
        .collect();
    let dir = root.join("crates/elephc-memoir");
    let find = |name: &str, file: PathBuf| {
        let mut hit = packages
            .iter()
            .copied()
            .filter(|p| (name.is_empty() || p["name"] == name) && path(&p["manifest_path"]) == file);
        hit.next().filter(|_| hit.next().is_none())
    };
    let Some(mem) = find("elephc-memoir", dir.join("Cargo.toml")) else {
        r.add("package", 0, "expected local Memoir package");
        return r;
    };
    let deps = array(&mem["dependencies"]);
    if deps.len() != 1
        || deps[0]["name"] != "libc"
        || deps[0]["optional"] != true
        || ["kind", "target", "rename", "path"]
            .iter()
            .any(|k| !deps[0][*k].is_null())
    {
        r.add("dependency", 0, "only optional registry libc is allowed")
    }
    if mem["features"] != json!({"default":[],"codegen":[],"runtime":["dep:libc"]}) {
        r.add("features", 0, "separate codegen and runtime features")
    }
    if !mem["links"].is_null() {
        r.add("native-link", 0, "native links are forbidden")
    }
    let targets = array(&mem["targets"]);
    let libs: Vec<_> = targets
        .iter()
        .filter(|t| path(&t["src_path"]) == dir.join("src/lib.rs"))
        .collect();
    if libs.len() != 1
        || libs[0]["crate_types"] != json!(["rlib"])
        || targets
            .iter()
            .any(|t| array(&t["crate_types"]).iter().any(|c| c != "rlib" && c != "bin"))
    {
        r.add("crate-type", 0, "only an rlib is allowed")
    }
    if targets.iter().any(|t| {
        array(&t["kind"])
            .iter()
            .any(|k| k == "custom-build" || k == "bin")
    }) {
        r.add("native-build", 0, "no build script or executable")
    }
    let Some(compiler) = find("", root.join("Cargo.toml")) else {
        r.add("compiler", 0, "missing compiler");
        return r;
    };
    let Some(mag) = find("elephc-magician", root.join("crates/elephc-magician/Cargo.toml")) else {
        r.add("magician-link", 0, "missing Magician");
        return r;
    };
    let mut graph = HashMap::new();
    for &p in &packages {
        let mut edges = vec![];
        let mut direct = vec![];
        for dep in array(&p["dependencies"]).iter().filter(|d| d["kind"].is_null()) {
            let target = if dep["name"] == "elephc-memoir" {
                Some(mem)
            } else {
                packages.iter().copied().find(|q| {
                    if dep["path"].is_null() {
                        q["name"] == dep["name"]
                    } else {
                        path(&q["manifest_path"]) == path(&dep["path"]).join("Cargo.toml")
                    }
                })
            };
            if let Some(q) = target {
                edges.push(&q["id"]);
                if q == mem {
                    direct.push(dep)
                }
            }
        }
        graph.insert(&p["id"], edges);
        for (consumer, feature, code) in [
            (compiler, "codegen", "compiler-link"),
            (mag, "runtime", "magician-link"),
        ] {
            if p == consumer
                && (direct.len() != 1
                    || direct[0]["optional"] == true
                    || !direct[0]["target"].is_null()
                    || path(&direct[0]["path"]) != dir
                    || direct[0]["uses_default_features"] != false
                    || direct[0]["features"] != json!([feature]))
            {
                r.add(
                    code,
                    0,
                    format!("expected direct local Memoir edge with only {feature}"),
                )
            }
        }
    }
    for p in packages {
        if [compiler, mag, mem].contains(&p) {
            continue;
        }
        let mut stack = vec![&p["id"]];
        let mut visited = HashSet::new();
        while let Some(id) = stack.pop() {
            if id == &mem["id"] {
                r.add("runtime-consumer", 0, format!("{} reaches Memoir", p["name"]));
                break;
            }
            if visited.insert(id) {
                stack.extend(graph[id].iter().copied())
            }
        }
    }
    r
}
