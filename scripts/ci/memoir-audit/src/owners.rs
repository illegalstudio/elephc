//! Purpose: keep compiler types out of Memoir and raw memory operations out of hosts.
//! Called from: the production walker and regression probes.
//! Key details: token checks include grouped imports, aliases and unexpanded macro inputs.

use super::*;
/// Inspect native attributes, compiler paths and root unsafe policies.
pub fn boundary(r: &mut Report, p: &str, t: &Scan) {
    if t.error {
        r.add("rust-source", 0, "malformed Rust");
        return;
    }
    let w: Vec<_> = t.tokens.iter().map(|x| x.text).collect();
    let mut depth = 0;
    let policy = match p.rsplit('/').next() {
        Some("lib.rs") => "deny",
        Some("codegen_root.rs") => "forbid",
        _ => "",
    };
    let mut ok = policy.is_empty();
    for (i, &word) in w.iter().enumerate() {
        let at = t.tokens[i].start;
        if BANNED_TYPES.contains(&word) {
            r.at("php-eir", t.source, at, word)
        }
        if w[i..].starts_with(&["crate", "::"]) && w.get(i + 2).is_some_and(|x| BANNED_MODULES.contains(x)) {
            r.at("compiler-module", t.source, at, "compiler module in Memoir")
        }
        if word == "#" {
            let j = i + 1 + usize::from(w.get(i + 1) == Some(&"!"));
            if w.get(j) == Some(&"[") {
                for &item in &w[j..=t.pairs[j]] {
                    if BANNED_ATTRIBUTES.contains(&item) {
                        r.at("native-export", t.source, at, item)
                    }
                }
            }
            if depth == 0 && w[i..].starts_with(&["#", "!", "[", policy, "(", "unsafe_code", ")", "]"]) {
                ok = true
            }
        }
        depth += (word == "{") as i32 - (word == "}") as i32;
    }
    if !ok {
        r.add(
            "unsafe-policy",
            0,
            format!("expected unconditional {policy}(unsafe_code)"),
        )
    }
}

/// Verify each persistent eval inventory uses its reviewed owner container.
pub fn fields(r: &mut Report, t: &Scan) {
    for &(name, expected) in MIGRATED_OWNER_FIELDS {
        match t
            .tokens
            .windows(3)
            .find(|a| a[0].text == name && a[1].text == ":")
        {
            None => r.add("owner-field", 0, format!("missing {name}")),
            Some(a) if a[2].text != expected => r.at(
                "owner-container",
                t.source,
                a[2].start,
                format!("{name} needs {expected}"),
            ),
            _ => (),
        }
    }
}

/// Follow import and type aliases through qualified paths.
fn aliases<'a>(w: &[&'a str], name: &'a str) -> HashSet<&'a str> {
    let mut out = HashSet::from([name]);
    for part in w.windows(3) {
        if part[0] == name && part[1] == "as" {
            out.insert(part[2]);
        }
    }
    for (i, v) in w.windows(4).enumerate() {
        if v[0] == "type" && v[2] == "=" {
            let mut j = i + 3;
            while w.get(j + 1) == Some(&"::") {
                j += 2
            }
            if w.get(j).is_some_and(|x| out.contains(x)) {
                out.insert(v[1]);
            }
        }
    }
    out
}

/// Check the names introduced by a pattern, including typed and nested bindings.
fn binds(pat: &syn::Pat, name: &str) -> bool {
    use syn::visit::Visit;
    struct Bound<'a>(&'a str, bool);
    impl<'ast> Visit<'ast> for Bound<'_> {
        /// Only binding identifiers count, excluding path and struct field names.
        fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
            self.1 |= pat.ident == self.0;
            syn::visit::visit_pat_ident(self, pat);
        }
    }
    let mut bound = Bound(name, false);
    bound.visit_pat(pat);
    bound.1
}

/// Resolve the nearest visible local from parsed statements, including let-else.
/// The nightly pass independently checks the actual adjusted type.
fn binding(t: &Scan, w: &[&str], at: usize, name: &str) -> Option<syn::Local> {
    for start in (0..at).rev() {
        if w[start] == "fn" { break; }
        if w[start] != "let" { continue; }
        let mut end = start + 1;
        while end < at && w[end] != ";" {
            if matches!(w[end], "(" | "[" | "{") && t.pairs[end] > end {
                end = t.pairs[end];
            }
            end += 1;
        }
        if end >= at || !w[start..end].contains(&name) { continue; }
        if (0..start).rev().any(|i| w[i] == "{" && t.pairs[i] > start && t.pairs[i] < at) {
            continue;
        }
        let text = &t.source[t.tokens[start].start..t.tokens[end].end];
        let Ok(syn::Stmt::Local(local)) = syn::parse_str(text) else { continue };
        if binds(&local.pat, name) { return Some(local); }
    }
    None
}

/// Accept a file parameter only in its declaring function and before any shadow.
fn file_parameter(t: &Scan, w: &[&str], at: usize, name: &str) -> bool {
    if binding(t, w, at, name).is_some() { return false; }
    let Some(start) = w[..at].iter().rposition(|&s| s == "fn") else { return false };
    let Some(open) = (start..at).find(|&i| w[i] == "{") else { return false };
    if t.pairs[open] <= at { return false; }
    let Ok(sig) = syn::parse_str::<syn::Signature>(&t.source[t.tokens[start].start..t.tokens[open].start]) else {
        return false;
    };
    sig.inputs.iter().any(|arg| {
        let syn::FnArg::Typed(arg) = arg else { return false };
        if !binds(&arg.pat, name) { return false; }
        let ty = match &*arg.ty {
            syn::Type::Reference(r) if r.mutability.is_some() => &*r.elem,
            ty => ty,
        };
        let syn::Type::Path(p) = ty else { return false };
        let parts: Vec<_> = p.path.segments.iter().map(|s| s.ident.to_string()).collect();
        parts == ["File"] || parts == ["std", "fs", "File"]
    })
}

/// Audit explicit unsafe pointer methods separately from ordinary file operations.
fn pointers(r: &mut Report, t: &Scan, w: &[&str]) {
    let code = t.code();
    let ptr: HashSet<_> = rx!(r"\b(\w+)\s*:\s*\*\s*(?:mut|const)\b")
        .captures_iter(&code)
        .map(|m| m.get(1).unwrap().as_str())
        .collect();
    let mut stack = vec![];
    for (i, &name) in w.iter().enumerate() {
        let active = stack.last().copied().unwrap_or(false);
        let offset = t.tokens[i].start;
        match name {
            "{" => stack.push(active || i > 0 && w[i - 1] == "unsafe"),
            "}" => {
                stack.pop();
            }
            "." if i > 0 && w.get(i + 2) == Some(&"(") => {
                let recv = w[i - 1];
                let method = w[i + 1];
                let mut io = method == "read" && w.get(i + 3) != Some(&")");
                if method == "write" && active && !ptr.contains(recv) {
                    io = file_parameter(t, w, i, recv);
                }
                if matches!(method, "copy_to" | "copy_from")
                    || matches!(method, "replace" | "swap") && ptr.contains(recv)
                    || matches!(method, "read" | "write") && (ptr.contains(recv) || active && !io)
                    || recv == "System" && matches!(method, "alloc" | "dealloc" | "realloc" | "alloc_zeroed")
                {
                    r.at("raw-pointer-access", t.source, offset, method)
                }
            }
            "*" if active
                && i + 2 < w.len()
                && w[i + 1].starts_with(|c: char| c.is_alphabetic() || c == '_') =>
            {
                let name = w[i + 1];
                let mut k = i + 2;
                while w.get(k) == Some(&")") {
                    k += 1
                }
                if w.get(k) == Some(&"=") && !binding(t, w, i, name)
                    .and_then(|local| local.init)
                    .is_some_and(|init| matches!(*init.expr, syn::Expr::Reference(r) if r.mutability.is_some()))
                {
                    r.at("raw-pointer-access", t.source, offset, "native slot write")
                }
            }
            _ => (),
        }
    }
}

/// Cover native ABI conversions, geometry, byte operations and raw pointer handoffs.
pub fn raw(r: &mut Report, p: &str, t: &Scan) {
    let mag = p.starts_with("crates/elephc-magician/src/");
    let w: Vec<_> = t.tokens.iter().map(|x| x.text).collect();
    let mut boxes = aliases(&w, "Box");
    if mag {
        boxes.extend(aliases(&w, "Vec"));
        boxes.extend(aliases(&w, "CString"));
        if w.contains(&"unsafe") {
            pointers(r, t, &w)
        }
    }
    let strings = if mag { aliases(&w, "CStr") } else { HashSet::new() };
    let mut paths = std::collections::HashMap::new();
    if mag {
        for &(module, ops) in MODULES {
            for alias in aliases(&w, module) {
                paths.insert(alias, ops);
            }
        }
    }
    for (i, &name) in w.iter().enumerate() {
        let at = t.tokens[i].start;
        if !p.starts_with("crates/elephc-memoir/") {
            if rx!(COROUTINE_GEOMETRY_IDENTIFIER).is_match(name) {
                r.at("coroutine-layout", t.source, at, name)
            }
            if rx!(MEMOIR_STORAGE_GEOMETRY_IDENTIFIER).is_match(name) {
                r.at("memoir-layout", t.source, at, name)
            }
        }
        if boxes.contains(name) && w.get(i + 1) == Some(&"::") {
            let mut k = i + 2;
            if w.get(k) == Some(&"<") {
                let mut depth = 1;
                k += 1;
                while k < w.len() && depth > 0 {
                    depth += (w[k] == "<") as i32 - (w[k] == ">") as i32;
                    k += 1
                }
                if w.get(k) != Some(&"::") {
                    continue;
                }
                k += 1
            }
            if let Some(&op) = w.get(k) {
                if matches!(
                    op,
                    "into_raw" | "from_raw" | "into_raw_with_allocator" | "from_raw_in"
                ) || mag && matches!(op, "leak" | "into_raw_parts" | "into_raw_parts_with_alloc")
                {
                    r.at("raw-box-owner", t.source, at, op)
                }
            }
        }
        if !mag {
            continue;
        }
        if w[i..].starts_with(&[".", "take_all", "(", ")", ".", "release", "("]) {
            r.at(
                "detached-owner-release",
                t.source,
                at,
                "publish detached owners before release",
            )
        }
        if strings.contains(name) && w[i + 1..].starts_with(&["::", "from_ptr"]) {
            r.at("raw-c-string-borrow", t.source, at, "use runtime_bytes")
        }
        match name {
            "from_raw_parts" | "from_raw_parts_mut" | "slice_from_raw_parts" | "slice_from_raw_parts_mut" => {
                r.at("raw-slice-borrow", t.source, at, name)
            }
            "copy_nonoverlapping" | "write_bytes" | "copy_to_nonoverlapping" | "copy_from_nonoverlapping" => {
                r.at("raw-byte-write", t.source, at, name)
            }
            "read_unaligned" | "write_unaligned" | "read_volatile" | "write_volatile" => {
                r.at("raw-pointer-access", t.source, at, name)
            }
            _ => (),
        }
        if let Some(ops) = paths.get(name) {
            if w.get(i + 1) == Some(&"::") && i + 2 < w.len() {
                let j = i + 2;
                let end = if w[j] == "{" { t.pairs[j] } else { j + 1 };
                for op in &t.tokens[j..end] {
                    if ops.contains(&op.text) {
                        r.at("raw-pointer-access", t.source, op.start, op.text)
                    }
                }
            }
        }
    }
    if p == "src/codegen/lower_inst/builtins/pointers.rs" {
        for &op in PHYSICAL_INSTRUCTIONS {
            for (i, _) in t.source.match_indices(op) {
                r.at("raw-pointer-emission", t.source, i, op)
            }
        }
    }
}
