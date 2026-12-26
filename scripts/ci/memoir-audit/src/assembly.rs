//! Purpose: reject direct access to Memoir storage and heap APIs.
//! Called from: source, template and hosted C audits.
//! Key details: static storage declarations supplement the legacy inventory.

use super::*;
/// Resolve common-storage declarations, including constants used in loops.
pub fn discover(s: &str, names: &mut HashSet<String>) -> Result<()> {
    let constants: BTreeMap<_, _> =
        rx!(r#"\bconst\s+([A-Z][A-Z0-9_]*)\s*:\s*&(?:'static\s+)?str\s*=\s*"(_[A-Za-z0-9_]+)""#)
            .captures_iter(s)
            .map(|c| (c[1].to_owned(), c[2].to_owned()))
            .collect();
    static PATTERNS: std::sync::OnceLock<Vec<regex::Regex>> = std::sync::OnceLock::new();
    for re in PATTERNS.get_or_init(|| {
        STATIC_STORAGE_SYMBOL_PATTERNS
            .iter()
            .map(|p| regex::Regex::new(p).unwrap())
            .collect()
    }) {
        for c in re.captures_iter(s) {
            names.insert(c["symbol"].to_owned());
        }
    }
    for c in rx!(STATIC_STORAGE_LOOP_PATTERN).captures_iter(s) {
        if c["variable"] != c["argument"] {
            continue;
        }
        for sym in rx!(r#""(_[A-Za-z0-9_]+)""#).captures_iter(&c["items"]) {
            names.insert(sym[1].to_owned());
        }
        for id in rx!(r"\b[A-Z][A-Z0-9_]*\b").find_iter(&c["items"]) {
            if let Some(v) = constants.get(id.as_str()) {
                names.insert(v.clone());
            }
        }
    }
    for c in rx!(r"\b(?:symbol\s*:\s*|StaticOwnerSlot::new\s*\(\s*)([A-Z][A-Z0-9_]*)\b").captures_iter(s) {
        if let Some(v) = constants.get(&c[1]) {
            names.insert(v.clone());
        }
    }
    Ok(())
}

/// Handle direct and tail calls in either architecture.
fn owner(p: &str, name: &str) -> bool {
    RAW_HEAP_CALL_SYMBOLS.contains(&name)
        || REFCOUNT_SYMBOLS.contains(&name)
        || p.starts_with("src/codegen_support/runtime/arrays/")
            && rx!(RAW_ARRAY_OWNER_CALLS)
                .find(name)
                .is_some_and(|m| m.as_str() == name)
}

/// Audit emitted instructions, constants and static concat! fragments.
pub fn access(r: &mut Report, p: &str, t: &Scan, names: &HashSet<String>) {
    let s = scan::mask(t.source, t.comments.clone());
    let test = p.contains("/tests/")
        || p.ends_with("/tests.rs")
        || p.ends_with("_tests.rs")
        || p == "src/codegen_support/runtime/sysv_call_alignment.rs";
    let table = if p == "src/codegen_support/platform/linux_transform.rs" {
        rx!(r"const C_SYMBOLS: &\[&str\] = &\[[^\]]*\]").find(&s)
    } else {
        None
    };
    for (body, i) in scan::strings(t, &s) {
        if (p.starts_with("src/codegen/") || p.starts_with("src/codegen_support/"))
            && (rx!(NATIVE_CALL).is_match(&body)
                || !table.is_some_and(|m| m.range().contains(&i))
                    && rx!(format!("^_?{NATIVE_ALLOCATOR}$").as_str()).is_match(&body))
        {
            r.at("native-allocator", &s, i, "use Memoir for libc allocation")
        }
        for m in rx!(r"_[A-Za-z0-9_]+").find_iter(&body) {
            let name = m.as_str();
            if PRIVATE_HASH_LIFETIME_SYMBOLS.contains(&name) {
                r.at("hash-lifetime-api", &s, i + m.start(), name);
                continue;
            }
            let call = owner(p, name);
            if !call && !names.contains(name) {
                continue;
            }
            let a = s[..i].rfind([';', '{', '}']).map_or(0, |x| x + 1);
            let b = s[i..].find(';').map_or(s.len(), |x| i + x);
            let stmt: String = s[a..b].split_whitespace().collect();
            if call {
                let branch = rx!(format!(r"\b{BRANCH}[ \t]+$").as_str()).is_match(&body[..m.start()]);
                let alias = (RAW_HEAP_CALL_SYMBOLS.contains(&name) || REFCOUNT_SYMBOLS.contains(&name))
                    && body == name;
                let assigned =
                    rx!(r#"(?:^|[^=<>!])=\s*(?:concat\s*!\s*[(\[{]\s*)*(?:[bc]?r#*)?"$"#).is_match(&s[a..i]);
                if RAW_HEAP_EMITTERS.iter().any(|&v| stmt.contains(v))
                    || branch && (!test || stmt.contains(".instruction(") || stmt.contains(".raw("))
                    || alias && (!test || assigned)
                {
                    r.at("raw-heap-call", &s, i + m.start(), name)
                }
            } else if DIRECT_MEMORY_PRIMITIVES.iter().any(|&v| stmt.contains(v)) {
                r.at("physical-memory-access", &s, i + m.start(), name)
            }
        }
    }
}

/// Ignore quoted strings and comments in the hosted C adapter.
pub fn hosted(r: &mut Report, s: &str) {
    for c in rx!(HOSTED_C_ALLOCATOR).captures_iter(s) {
        if let Some(m) = c.name("allocator") {
            r.at("hosted-c-allocator", s, m.start(), m.as_str())
        }
    }
}

/// Include handwritten assembly with its own comment syntax.
pub fn template(r: &mut Report, p: &str, s: &str) {
    let clean = scan::mask(s, rx!(r"(?s)/\*.*?\*/").find_iter(s).map(|m| m.range()));
    for (i, line) in clean.lines().enumerate() {
        let line = line.split("//").next().unwrap().split('#').next().unwrap();
        if rx!(NATIVE_CALL).is_match(line) {
            r.add("native-allocator", i + 1, "use Memoir allocator")
        }
        for m in rx!(RAW_MEMORY_TEMPLATE_CALL).captures_iter(line) {
            if owner(p, &m["symbol"]) {
                r.add("raw-heap-call", i + 1, &m["symbol"])
            }
        }
    }
}
