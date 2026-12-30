//! Purpose: enforce semantic owner transactions and named runtime layouts.
//! Called from: the production walker after stripping test items.
//! Key details: scope low-level assembly checks to the domains that own the data.

use super::*;
/// Match a policy pattern and retain every location.
fn hits(r: &mut Report, s: &str, re: &regex::Regex, code: &'static str) {
    for m in re.find_iter(s) {
        r.at(
            code,
            s,
            m.start(),
            format!("use Memoir instead of {}", m.as_str()),
        )
    }
}

/// Check register immediates only in the value-tag or heap-kind domain.
fn identity(r: &mut Report, i: usize, l: &str) -> Result<()> {
    if !l.contains(concat!("emitter.", "instruction")) {
        return Ok(());
    }
    let Some((_, comment)) = l.split_once("//") else {
        return Ok(());
    };
    let lower = comment.to_lowercase();
    let any = |items: &[&str]| items.iter().any(|&v| lower.contains(v));
    let heap = any(&["heap kind", "heap-kind"]);
    if !heap
        && !any(FOREIGN)
        && rx!(VALUE_TAG_COMMENT).is_match(comment)
        && (rx!(r#""(?:cmp|mov)[^"\n]*,\s*#?(?:[0-9]|10|11)\b"#).is_match(l)
            || fancy!(r#""(?:xor\s+([A-Za-z0-9]+),\s*\1|mov\s+[A-Za-z0-9]+,\s*xzr)""#).is_match(l)?)
    {
        r.add("value-tag", i, "use ValueTag emitters")
    }
    if heap && rx!(r#""(?:cmp|mov)[^"\n]*,\s*#?[1-9]\b"#).is_match(l) {
        r.add("heap-kind", i, "use HeapKind emitters")
    }
    if any(&["value_type", "value type", "element tag", "payload descriptor"])
        && rx!(RAW_VALUE_LAYOUT).is_match(l)
    {
        r.add("memory-layout", i, "decode value tags through Memoir")
    }
    if (heap || any(&["storage kind", "storage-kind", "kind tag"])) && rx!(RAW_KIND_LAYOUT).is_match(l) {
        r.add("memory-layout", i, "decode kind bytes through Memoir")
    }
    Ok(())
}

/// Require typed descriptors for protected callbacks, allocations and static storage.
fn layout(r: &mut Report, p: &str, s: &str) -> Result<()> {
    if p == "src/codegen_support/runtime/data/user.rs" {
        hits(r, s, rx!(r"\bcomm_directive\s*\("), "untyped-memory-storage")
    }
    if p != "src/codegen_support/data_section.rs" {
        for c in rx!(r"\badd_comm\s*\(([^;]+)\);").captures_iter(s) {
            if c[1].rsplit(',').next().unwrap().trim() != "8" {
                r.at(
                    "untyped-memory-storage",
                    s,
                    c.get(0).unwrap().start(),
                    "use typed storage",
                )
            }
        }
    }
    if PROTECTED_CALLBACK_CONSUMERS.contains(&p) || rx!(r"\bemit_protected(?:_status)?\s*\(").is_match(s) {
        hits(r, s, rx!(PROTECTED_CALLBACK_OFFSET), "protected-callback-layout");
        if p.contains("/mbstring/array_value") {
            hits(
                r,
                s,
                rx!(PROTECTED_CALLBACK_REBASED_OFFSET),
                "protected-callback-layout",
            )
        }
    }
    if RESUMABLE_EXCEPTION_CONSUMERS.contains(&p) {
        hits(
            r,
            s,
            rx!(r#""(?:bl |call )?__rt_exception_chain""#),
            "resumable-exception-owner",
        )
    }
    if !DIRECT_PACKED_PAYLOAD_CONSUMERS.contains(&p) {
        hits(
            r,
            s,
            rx!(r"\bemit_packed_payload(?:_aarch64|_x86_64)?\s*\("),
            "packed-payload-layout",
        )
    }
    for &name in EXCEPTION_ABI_SYMBOLS {
        for (i, _) in s.match_indices(&format!("\"{name}\"")) {
            r.at("exception-abi", s, i, name)
        }
    }
    let lines: Vec<_> = s.lines().collect();
    let array = s.contains("__rt_array_new");
    for (i, &l) in lines.iter().enumerate() {
        identity(r, i + 1, l)?;
        if (l.contains("emit_class_name_table_address(")
            || l.contains("emit_local_class_name_table_address("))
            && !lines[i..]
                .iter()
                .take(12)
                .any(|l| l.contains("emit_class_name_row_address("))
        {
            r.add("class-name-layout", i + 1, "use typed class-name rows")
        }
        if array
            && (rx!(PACKED_SLOT_WIDTH_LITERAL).is_match(l) || rx!(PACKED_SLOT_WIDTH_VARIABLE).is_match(l))
            && lines[i..].iter().take(20).any(|l| l.contains("__rt_array_new"))
        {
            r.add("packed-slot-width", i + 1, "use PackedSlotWidth")
        }
    }
    Ok(())
}

/// A mixed transfer has three ordered calls, separated by bounded instruction windows.
fn transfer(s: &str) -> bool {
    if !s.contains("__rt_mixed_unbox") || !s.contains("__rt_decref_mixed") {
        return false;
    }
    let mut first = None;
    let mut retained = None;
    for c in rx!(r"(?:emit_call_label|instruction)\([^\n]*?(__rt_mixed_unbox|__rt_incref|__rt_decref_mixed)")
        .captures_iter(s)
    {
        let m = c.get(0).unwrap();
        match &c[1] {
            "__rt_mixed_unbox" => first = Some(m.end()),
            "__rt_incref" if first.is_some_and(|x| m.start() - x <= 1600) => retained = Some(m.end()),
            "__rt_decref_mixed" if retained.is_some_and(|x| m.start() - x <= 1600) => return true,
            _ => (),
        }
    }
    false
}

/// Match transactions spanning multiple host statements and reject local encodings.
pub fn check(r: &mut Report, p: &str, original: &str, t: &Scan) -> Result<()> {
    let s = t.source;
    layout(r, p, s)?;
    if s.contains("ValueTag") || s.contains("ArrayValueType") {
        for re in [
            rx!(r"\bValueTag::new\s*\("),
            rx!(r"\bArrayValueType::new\s*\("),
            rx!(r"\bValueTag::[A-Z_]+\.raw\(\)\s+as\s+(?:i64|u64)\b"),
            rx!(r"\bu64::from\(\s*ValueTag::[A-Z_]+\.raw\(\)\s*\)"),
        ] {
            hits(r, s, re, "value-tag")
        }
    }
    let eager = p.starts_with("crates/elephc-magician/src/interpreter/builtins/string/");
    for (i, x) in t.tokens.iter().enumerate() {
        if x.text.starts_with("0x7fff_ffff_ffff_fffe") {
            r.at("null-sentinel", s, x.start, "use Memoir null marker")
        }
        if x.text == "emit_load_int_immediate" {
            if let Some(j) = (i + 1..t.tokens.len()).find(|&j| t.tokens[j].text == "(") {
                if t.tokens[j..=t.pairs[j]].iter().any(|v| v.text == "NULL_SENTINEL") {
                    r.at("null-sentinel", s, x.start, "use typed null materialization")
                }
            }
        }
        if eager && x.text == "eval_expr" && t.tokens.get(i + 1).is_some_and(|x| x.text == "(") {
            r.at(
                "string-operand-ownership",
                s,
                x.start,
                "use scoped operand evaluation",
            )
        }
    }
    for (key, code) in [
        ("ThrowableField::", "throwable-field-layout"),
        ("output::emit_slot_field_address(", "output-slot-layout"),
    ] {
        if s.contains(key) {
            r.add(code, 0, key)
        }
    }
    if original.contains("fn emit_hash_may_have_cyclic_values") {
        r.add("gc-classifier", 0, "GC classifiers belong in Memoir")
    }
    for sym in [
        "_accept_peer_ptr",
        "_accept_peer_len",
        "_recvfrom_addr_ptr",
        "_recvfrom_addr_len",
    ] {
        if original.contains(sym) {
            r.add("owned-handoff", 0, sym)
        }
    }
    if transfer(s) {
        r.add("mixed-transfer", 0, "use a Memoir Mixed transfer")
    }
    if s.contains("abi::emit_push_reg(") && fancy!(STACKED_BOX_RETIREMENT).is_match(s)? {
        r.add("stacked-box-retirement", 0, "use Memoir stacked box retirement")
    }
    if s.contains("ValueTag::NULL") && s.contains("__rt_mixed_from_value") {
        hits(r, s, rx!(RAW_NULL_BOX), "mixed-null-box")
    }
    if s.contains("__rt_concat") {
        let mut last = None;
        for m in rx!(DIRECT_CONCAT_CALL).find_iter(s) {
            if let Some(i) = last {
                let gap = &s[i..m.start()];
                if gap.len() <= 1600
                    && !rx!(r"\bfn\s+\w+\s*\(").is_match(gap)
                    && !gap.contains("concat_owners::")
                    && !gap.contains("concat_scratch::emit_persist_concat_suffix(")
                {
                    r.at(
                        "transient-concat-owner",
                        s,
                        m.start(),
                        "retire transient concatenation inputs",
                    );
                    break;
                }
            }
            last = Some(m.end())
        }
    }
    if rx!(r"\b(?:emit_fd_slot_(?:grow_)?address|emit_user_filter_instance_pair_address)\s*\(").is_match(s) {
        r.add("fd-storage-access", 0, "use typed FD storage")
    }
    Ok(())
}
