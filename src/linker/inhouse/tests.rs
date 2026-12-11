//! Tests for the in-tree Mach-O assembler: line handling, layout, and an end-to-end program
//! assembled both ways (here and by `as`), linked and run.

use super::*;

/// Writing the object hashes each relocation's target name once and each label's name twice
/// (export, slot), however many relocations share a target: the loop that adds the relocations
/// reads their symbols from slots. It used to hash every relocation twice more (a referenced
/// set, then a by-name symbol map).
#[test]
fn object_writer_hashes_each_relocation_name_once() {
    let relocations = 400;
    let mut text = String::from(".globl _main\n.p2align 2\n_main:\n");
    for index in 0..relocations {
        text.push_str(if index % 2 == 0 { "    bl _external\n" } else { "    adrp x9, Ltable@PAGE\n" });
    }
    text.push_str("Llocal:\n    ret\n.data\nLtable:\n    .quad 0\n");
    WRITE_NAME_HASHES.with(|cell| cell.set(0));
    assemble(&text).expect("the in-tree assembler handles the listing");
    let hashes = WRITE_NAME_HASHES.with(|cell| cell.get());
    let labels = 3;
    assert!(
        hashes <= relocations + 2 * labels,
        "{hashes} name hashes for {relocations} relocations and {labels} labels"
    );
}

/// An address load's two relocations share one name hash, and an assembler-local label nothing
/// exports or relocates against costs none: 200 `adrp`/`add` pairs and 300 branch-target `L`
/// labels hash about 200 names, not 400 plus two per label.
#[test]
fn object_writer_skips_local_labels_and_repeated_pair_targets() {
    let pairs = 200;
    let mut text = String::from(".globl _main\n.p2align 2\n_main:\n");
    for index in 0..pairs {
        text.push_str(&format!(
            "    adrp x9, _sym{index}@PAGE\n    add x9, x9, _sym{index}@PAGEOFF\n"
        ));
    }
    for index in 0..300 {
        text.push_str(&format!("    b Lnext{index}\nLnext{index}:\n"));
    }
    text.push_str("    adrp x9, Ltable@PAGE\n    ret\n.data\nLtable:\n    .quad 0\n");
    WRITE_NAME_HASHES.with(|cell| cell.set(0));
    let object = assemble(&text).expect("the in-tree assembler handles the listing");
    let hashes = WRITE_NAME_HASHES.with(|cell| cell.get());
    assert!(hashes <= pairs + 10, "{hashes} name hashes for {pairs} address loads");
    // The symbol string table: every target is named; neither the branch targets nor the relocated
    // `L` label are (as `as` does, the label is addressed as an offset from the section's `ltmp`
    // symbol).
    let names = |name: &str| object.windows(name.len() + 1).any(|window| *window == [name.as_bytes(), b"\0"].concat());
    assert!(names("_main") && names("_sym0") && names("_sym199") && names("ltmp1"));
    assert!(!names("Ltable") && !names("Lnext0") && !names("Lnext299"));
}

/// An instruction text with no symbolic operand is parsed once per slice: repeats take the word
/// from the cache, and a text with a fixup is parsed every time, since its target resolves per
/// line. The words written are the ones a fresh parse gives.
#[test]
fn repeated_plain_instructions_are_parsed_once() {
    let mut text = String::from(".globl _main\n_main:\n");
    for _ in 0..50 {
        text.push_str("    ldr x0, [x29, #-16]\n    add x1, x0, #1\n    bl _main\n");
    }
    text.push_str("    ret\n");
    super::INSTRUCTIONS_PARSED.with(|count| count.set(0));
    let object = assemble(&text).expect("assembles");
    let parsed = super::INSTRUCTIONS_PARSED.with(std::cell::Cell::get);
    // Two plain texts once each, `bl _main` 50 times, `ret` once.
    assert_eq!(parsed, 53, "{parsed} instruction texts parsed");
    // Every repeat carries the freshly parsed word: the 50 `ldr`/`add` pairs sit in the text
    // section, three words apart.
    let pair: Vec<u8> = ["ldr x0, [x29, #-16]", "add x1, x0, #1"]
        .iter()
        .flat_map(|line| super::encode::encode_instruction(line).unwrap().word.to_le_bytes())
        .collect();
    let pairs = object.windows(pair.len()).filter(|window| *window == pair.as_slice()).count();
    assert_eq!(pairs, 50, "{pairs} encoded ldr/add pairs");
}

/// `.ascii` operands decode the escapes the data section writes, and refuse what `as` reads
/// differently: two comma-separated strings are not one.
#[test]
fn ascii_operands_decode_the_emitted_escapes() {
    let mut out = Vec::new();
    decode_ascii(r#""a\n\t\\\"\000\177z""#, &mut out).expect("decodes");
    assert_eq!(out, b"a\n\t\\\"\0\x7fz");
    assert!(decode_ascii(r#""unterminated"#, &mut Vec::new()).is_none());
    assert!(decode_ascii(r#""a", "b""#, &mut Vec::new()).is_none());
}

/// A leading zero makes a literal octal as in `as`; `.byte 010` is 8 and `.quad 0755` is 0x1ed.
/// The forms the in-tree assembler does not model are refused, never given another meaning.
#[test]
fn leading_zero_literals_are_octal_and_subsections_are_refused() {
    assert_eq!(integer("010"), Some(8));
    assert_eq!(integer("0755"), Some(0x1ed));
    assert_eq!(integer("0"), Some(0));
    assert_eq!(integer("-010"), Some(-8));
    assert_eq!(integer("08"), None);
    let text = ".globl _main\n.p2align 2\n_main:\n    bl _main\n    ret\n.subsections_via_symbols\n";
    assert!(assemble(text).is_err(), "`as` relocates the branch under this flag");
}

/// A `.quad` above the signed range is a bit pattern: the Demo's data has `u64::MAX`.
#[test]
fn integers_cover_the_whole_unsigned_range() {
    assert_eq!(integer("18446744073709551615"), Some(-1));
    assert_eq!(integer("-1"), Some(-1));
    assert_eq!(integer("0xffffffffffffffff"), Some(-1));
    assert_eq!(integer("18446744073709551616"), None);
}

/// Numeric labels resolve forward and backward from the referencing line.
#[test]
fn numeric_labels_resolve_by_direction() {
    let text = "1:\n    mov x0, x1\n1:\n    mov x0, x2\n    mov x0, x3\n1:\n";
    let layout = layout(text).expect("layout");
    // Line indexes: 0 `1:`, 1 mov, 2 `1:`, 3 mov, 4 mov, 5 `1:`.
    assert_eq!(numeric_target(&layout, "1b", 4).map(|p| p.offset), Some(4));
    assert_eq!(numeric_target(&layout, "1f", 4).map(|p| p.offset), Some(12));
    assert_eq!(numeric_target(&layout, "1b", 1).map(|p| p.offset), Some(0));
    assert!(numeric_target(&layout, "1f", 5).is_none());
}

/// Alignment pads code with `nop` and data with zeros, and `L1 - L2` folds to a constant.
#[test]
fn layout_aligns_and_folds_label_differences() {
    let text = ".data\nLa:\n    .byte 1\n.p2align 3\nLb:\n    .quad 7\n    .long Lb - La\n";
    let layout = layout(text).expect("layout");
    assert_eq!(layout.labels["Lb"].offset, 8);
    assert_eq!(label_difference(&layout, "Lb - La", Names::IDENTITY), Some(8));
    assert_eq!(padding(13, 3), 3);
    assert_eq!(padding(16, 3), 0);
}

/// The single pass places labels while it emits, and resolves what needed a later label after:
/// forward and backward branches (named and numeric), external calls, `A - B` data operands in
/// either order, several operands on one line, commons and alignment. Its object is byte for byte
/// the two-pass assembler's, relocations and their order included; so is its refusal of a
/// listing it cannot assemble.
#[test]
fn one_pass_matches_two_pass() {
    let listings = [
        r#".globl _main
.p2align 2
_main:
    stp x29, x30, [sp, #-32]!
    b.eq Llater
    cbz x1, 2f
    tbnz x2, #3, Llater
    bl _external
    bl _helper
    adrp x9, _counter@PAGE
    add x9, x9, _counter@PAGEOFF
    adrp x10, Ltable@PAGE
    ldr x1, [x10, Ltable@PAGEOFF]
1:
    subs x3, x3, #1
    b.ne 1b
2:
    b 3f
    mov x0, #9
3:
    adr x4, Llater
Llater:
    ldp x29, x30, [sp], #32
    ret
_helper:
    b _main
    mov x0, #42
    ret
.data
.comm _counter, 8, 3
Lmsg:
    .ascii "hello\n"
    .long Ltable - Lmsg, Lend - Lmsg
.p2align 3
Ltable:
    .quad 0, Lmsg, _external+8, Lend - Ltable
    .quad Lmsg
    .long Ltable - Lmsg
Lend:
    .byte 1, 2, 3
"#,
        "1:\n    mov x0, x1\n1:\n    mov x0, x2\n    b 1b\n    b 1f\n1:\n    ret\n",
        ".section __TEXT,__cstring\n",
        "    b.eq _undefined_short\n",
        ".data\n    mov x0, x1\n",
    ];
    for listing in listings {
        let one = super::assemble_parts(&[listing], Names::IDENTITY);
        let two = super::assemble_parts_two_pass(&[listing], Names::IDENTITY);
        match (&one, &two) {
            (Ok(one), Ok(two)) => assert!(one == two, "objects differ for:\n{listing}"),
            (Err(_), Err(_)) => {}
            _ => panic!("one pass {:?} vs two pass {:?} for:\n{listing}", one.is_ok(), two.is_ok()),
        }
    }
    // The same listing cut into parts at line boundaries assembles the same.
    let whole = super::assemble_parts(&[listings[0]], Names::IDENTITY).expect("assembles");
    let lines: Vec<&str> = listings[0].split_inclusive('\n').collect();
    let parts: Vec<String> = lines.chunks(5).map(|chunk| chunk.concat()).collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    assert!(super::assemble_parts(&parts, Names::IDENTITY).expect("assembles") == whole);
}

/// A directive or section the assembler does not model hands the slice back to `as`.
#[test]
fn unknown_directives_are_unsupported() {
    assert!(assemble(".section __TEXT,__cstring\n").is_err());
    assert!(assemble(".data\n    mov x0, x1\n").is_err());
}

/// A small program that exercises every relocation the compiler's listings use, local and
/// numeric branches, `.quad` pointers, `.comm` and alignment: assembled here and by `as`, both
/// linked and run, the two must behave identically.
#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn inhouse_object_runs_like_the_assembler_one() {
    let listing = r#".globl _main
.p2align 2
_main:
    stp x29, x30, [sp, #-32]!
    mov x29, sp
    bl _helper
    adrp x9, _counter@PAGE
    add x9, x9, _counter@PAGEOFF
    str x0, [x9]
    adrp x10, _table@PAGE
    add x10, x10, _table@PAGEOFF
    ldr x1, [x10, #8]
    mov x2, #6
    mov x0, #1
    bl _write
    mov x3, #3
1:
    subs x3, x3, #1
    b.ne 1b
    cbz x3, 2f
    mov x0, #9
2:
    adrp x9, _counter@PAGE
    ldr x0, [x9, _counter@PAGEOFF]
    sub x0, x0, #42
    ldp x29, x30, [sp], #32
    ret
_helper:
    mov x0, #42
    ret
.data
.comm _counter, 8, 3
Lmsg:
    .ascii "hello\n"
.p2align 3
_table:
    .quad 0
    .quad Lmsg
    .long _table - Lmsg
"#;
    let dir = crate::linker::archive_dedup::create_private_dir("elephc-inhouse-e2e-")
        .expect("a private scratch directory");
    let source = dir.join("prog.s");
    std::fs::write(&source, listing).unwrap();
    let ours = dir.join("ours.o");
    std::fs::write(&ours, assemble(listing).expect("the in-tree assembler handles the listing")).unwrap();
    let theirs = dir.join("theirs.o");
    let status = std::process::Command::new("as")
        .args(["-arch", "arm64", "-o"])
        .arg(&theirs)
        .arg(&source)
        .status()
        .unwrap();
    assert!(status.success());
    let mut outputs = Vec::new();
    for (object, exe) in [(&ours, dir.join("ours")), (&theirs, dir.join("theirs"))] {
        let link = std::process::Command::new("cc").arg(object).arg("-o").arg(&exe).output().unwrap();
        if std::env::var_os("ELEPHC_INHOUSE_KEEP").is_some() && !link.status.success() {
            eprintln!("kept {}", dir.display());
            continue;
        }
        assert!(link.status.success(), "link {}: {}", object.display(), String::from_utf8_lossy(&link.stderr));
        assert!(link.stderr.is_empty(), "the linker warned: {}", String::from_utf8_lossy(&link.stderr));
        let run = std::process::Command::new(&exe).output().unwrap();
        outputs.push((run.status.code(), run.stdout));
    }
    if std::env::var_os("ELEPHC_INHOUSE_KEEP").is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(outputs[0], (Some(0), b"hello\n".to_vec()));
}

/// The call-site table of the mixed numeric helpers (`.pushsection __DATA,__numsite`) becomes its
/// own live-support Mach-O section: the linker keeps its pairs only while the code they point at
/// is live, as it does for `__eh_frame` records, so a dead function takes its table entry with
/// it under `-dead_strip`. The text continues after `.popsection` where it left off.
#[test]
fn call_site_table_is_a_live_support_section_with_a_relocated_pair_per_call() {
    let text = ".globl _main\n.p2align 2\n_main:\n    bl _helper\nLret:\n.pushsection __DATA,__numsite,regular,live_support\n.p2align 3\n    .quad Lret\n    .quad _record\n.popsection\n    ret\n.data\n_record:\n    .quad 0\n";
    let object = assemble(text).expect("the in-tree assembler handles the call-site table");
    let name = b"__numsite\0";
    let at = object
        .windows(name.len())
        .position(|window| window == name)
        .expect("the object has a __numsite section");
    let word = |offset: usize| u32::from_le_bytes(object[at + offset..at + offset + 4].try_into().unwrap());
    assert_eq!(word(40), 16, "one pair of words");
    assert_eq!(word(60), 2, "both words are relocated");
    assert_ne!(word(64) & object::macho::S_ATTR_LIVE_SUPPORT, 0, "the section is live-support");
}

/// Trailing `;` and `//` comments are dropped from instruction and label lines, and left alone in
/// directives, whose string operands may contain either marker.
#[test]
fn trailing_comments_are_stripped_except_in_directives() {
    assert_eq!(strip_trailing_comment("mov x0, #1    ; why"), "mov x0, #1");
    assert_eq!(strip_trailing_comment("_f: // entry"), "_f:");
    assert_eq!(strip_trailing_comment("bl _f"), "bl _f");
    assert_eq!(strip_trailing_comment("; only a comment"), "");
    assert_eq!(strip_trailing_comment(".ascii \"a;b//c\""), ".ascii \"a;b//c\"");
    assert_eq!(strip_trailing_comment("cmp w9, #';'   ; semicolon"), "cmp w9, #';'");
    let object = assemble(".globl _f\n_f:\n    ret   ; done\n").expect("comment after an instruction");
    assert_eq!(object, assemble(".globl _f\n_f:\n    ret\n").expect("without the comment"));
}

/// A double quote before a comment marker keeps the line whole, so a marker inside a string is
/// never cut; the parser then handles or refuses the line, and never assembles a different one.
#[test]
fn a_line_with_a_quote_before_the_marker_is_not_cut() {
    let semi = "Lstr: .ascii \"a;b\"";
    let slashes = "Lstr: .ascii \"a//b\"";
    assert_eq!(lines(semi).collect::<Vec<_>>(), vec![semi]);
    assert_eq!(lines(slashes).collect::<Vec<_>>(), vec![slashes]);
    // A string followed by a real comment is kept whole too (the safe direction).
    let commented = "Lstr: .ascii \"ab\" ; note";
    assert_eq!(lines(commented).collect::<Vec<_>>(), vec![commented]);
    // Character literals followed by a comment still lose only the comment.
    assert_eq!(lines("cmp w9, #';'   ; semicolon").collect::<Vec<_>>(), vec!["cmp w9, #';'"]);
    assert_eq!(lines("cmp w9, #'/'   // slash").collect::<Vec<_>>(), vec!["cmp w9, #'/'"]);
    assert_eq!(lines("cmp w9, #'/'   ; slash").collect::<Vec<_>>(), vec!["cmp w9, #'/'"]);
    // The whole listing is refused, never assembled into something else.
    for line in [semi, slashes, commented] {
        let listing = format!(".globl _f\n_f:\n    ret\n.data\n{line}\n");
        assert!(assemble(&listing).is_err(), "refused so the system assembler decides: {line}");
    }
}

/// A `.comm` symbol is an undefined external carrying its size and alignment, the way `as` writes
/// it, not a symbol defined in a zero-fill section.
#[test]
fn common_symbols_are_undefined_externals_with_size_and_alignment() {
    let object = assemble(".globl _f\n_f:\n    ret\n.comm _c, 24, 3\n").expect("assembles");
    assert!(!object.windows(8).any(|window| window == b"__common"), "no __common section");
}

/// A planted `empty.s` symlink in the probe directory is never followed: the probe reports no
/// version and the symlink's target keeps its content.
#[test]
fn version_probe_refuses_a_planted_source_symlink() {
    use std::os::unix::fs::symlink;

    let attacker = crate::linker::archive_dedup::create_private_dir("elephc-version-probe-test-")
        .expect("a scratch directory");
    let sentinel = attacker.join("sentinel");
    std::fs::write(&sentinel, b"precious").unwrap();
    let planted = attacker.join("probe");
    std::fs::create_dir(&planted).unwrap();
    symlink(&sentinel, planted.join("empty.s")).unwrap();

    // The would-be directory already exists and holds the symlink, as if pre-created by
    // another user at a predictable path.
    let result = read_build_version_in(&|| Some(planted.clone()));

    assert_eq!(result, None, "a probe that cannot create its source reports no version");
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"precious", "the symlink target is untouched");
    let _ = std::fs::remove_dir_all(&attacker);
}

/// The production probe directory is fresh, owner-only and not derived from the process id, so
/// it cannot be pre-created at a predictable path, and it is removed after the probe.
#[test]
fn version_probe_directory_is_private_unpredictable_and_removed() {
    use std::os::unix::fs::PermissionsExt;

    let seen = std::cell::RefCell::new(Vec::new());
    let _ = read_build_version_in(&|| {
        let dir = crate::linker::archive_dedup::create_private_dir("elephc-inhouse-version-")?;
        let mode = std::fs::metadata(&dir).ok()?.permissions().mode() & 0o777;
        seen.borrow_mut().push((dir.clone(), mode));
        Some(dir)
    });
    let seen = seen.into_inner();
    assert_eq!(seen.len(), 1);
    let (dir, mode) = &seen[0];
    assert_eq!(*mode, 0o700, "the probe directory is owner-only");
    assert!(
        !dir.to_string_lossy().ends_with(&format!("elephc-inhouse-version-{}", std::process::id())),
        "the name must not be the old predictable pid-derived one: {dir:?}"
    );
    assert!(!dir.exists(), "the probe removes its directory");
}
