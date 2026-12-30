//! Purpose: regression fixtures and live mutation tests for Memoir boundary rules.
//! Called from: cargo test with the standalone manifest.
//! Key details: each fixture specifies rule, path, input, diagnostics and optional policy.
//! Inputs with from/to fields mutate exactly one span of a real production file.

use super::*;
use std::sync::OnceLock;
type Catalog = BTreeMap<&'static str, contracts::Contract>;
/// Load the production catalog once across all test workers.
fn catalog() -> &'static Catalog {
    static C: OnceLock<Catalog> = OnceLock::new();
    C.get_or_init(|| contracts::load().unwrap())
}

/// Read actual consumers independently from the expected inventories.
fn source(p: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join(p)).unwrap()
}

/// Require a unique mutation site and report stale test input.
fn input(path: &str, v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.into();
    }
    let s = source(path);
    let before = v["from"].as_str().unwrap();
    assert_eq!(
        s.matches(before).count(),
        1,
        "ambiguous mutation: {path} {before}"
    );
    s.replacen(before, v["to"].as_str().unwrap(), 1)
}

/// Select the same policy family for both positive and negative probes.
fn family(code: &str) -> &str {
    match code {
        "raw-pointer-access" | "raw-pointer-emission" => "raw_pointer_access",
        "raw-c-string-borrow" | "raw-slice-borrow" => "raw_ffi_slice_construction",
        "raw-box-owner" => "raw_ffi_box_ownership",
        "raw-byte-write" => "raw_ffi_byte_writes",
        "detached-owner-release" => "staged_owner_release",
        "coroutine-layout" => "coroutine_storage_geometry",
        "memoir-layout" => "memoir_storage_geometry",
        "untyped-memory-storage" => "mutable_storage_declarations",
        "packed-payload-layout" | "packed-slot-width" => "packed_allocation_geometry",
        "class-name-layout" => "class_name_table_access",
        "exception-abi" => "exception_abi_symbols",
        "protected-callback-layout" => "protected_callback_geometry",
        "resumable-exception-owner" => "resumable_exception_ownership",
        "heap-kind" | "memory-layout" => "raw_runtime_identities",
        "value-tag" | "null-sentinel" => "canonical_value_tags",
        _ => "semantic_memory_transactions",
    }
}

/// Exercise a public audit boundary with one fixture, including diagnostic positions.
fn probe(row: &Value) -> Result<()> {
    let rule = row[0].as_str().unwrap();
    let path = row[1].as_str().unwrap();
    let mut r = Report::default();
    let s = if rule == "metadata" {
        String::new()
    } else {
        input(path, &row[2])
    };
    let t = Scan::new(&s);
    match rule {
        "metadata" => r = cargo::metadata(Path::new(path), &row[2]),
        "archive_symbols" => r = cargo::symbols(&s),
        "memory_assembly_template" => assembly::template(&mut r, path, &s),
        "hosted_c_allocators" => assembly::hosted(&mut r, &s),
        "source" => owners::boundary(&mut r, path, &t),
        "migrated_owner_fields" => owners::fields(&mut r, &t),
        "owner_operands" => contracts::check_operands(&mut r, path, &s),
        "rust_syntax" => {
            for message in syntax::check(path, &s) {
                r.add("rust-ownership", 0, message)
            }
        }
        "migrated_source_contract" => {
            let local;
            let c = if row[4].is_null() {
                &catalog()[path]
            } else {
                local = serde_json::from_value(row[4].clone())?;
                &local
            };
            contracts::audit(&mut r, path, &s, c)?;
        }
        "centralized_memory_access" => {
            let symbols = if row[4].is_null() {
                LEGACY_CENTRALIZED_MEMORY_SYMBOLS
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            } else {
                serde_json::from_value(row[4].clone())?
            };
            assembly::access(&mut r, path, &Scan::new(&t.production()), &symbols)
        }
        "canonical_value_tags"
        | "class_name_table_access"
        | "coroutine_storage_geometry"
        | "exception_abi_symbols"
        | "memoir_storage_geometry"
        | "mutable_storage_declarations"
        | "packed_allocation_geometry"
        | "protected_callback_geometry"
        | "raw_ffi_box_ownership"
        | "raw_ffi_byte_writes"
        | "raw_ffi_slice_construction"
        | "raw_pointer_access"
        | "raw_runtime_identities"
        | "resumable_exception_ownership"
        | "semantic_memory_transactions"
        | "staged_owner_release" => {
            let prod = t.production();
            let scan = Scan::new(&prod);
            owners::raw(&mut r, path, &scan);
            rules::check(&mut r, path, &s, &scan)?;
            r.0.retain(|(code, _, _)| {
                family(code) == rule || (*code == "value-tag" && rule == "raw_runtime_identities")
            });
        }
        _ => panic!("unregistered fixture rule {rule}"),
    }
    let mut expected: Vec<String> = serde_json::from_value(row[3].clone())?;
    let mut actual: Vec<_> =
        r.0.iter()
            .map(|(code, line, _)| {
                if *line > 0 && rule != "migrated_source_contract" {
                    format!("{code}:{line}")
                } else {
                    code.to_string()
                }
            })
            .collect();
    expected.sort();
    actual.sort();
    assert_eq!(
        actual,
        expected,
        "{rule} {path}: {r:?}\n{}",
        s.chars().take(170).collect::<String>()
    );
    Ok(())
}

/// Retain individually selectable test names without duplicating fixture bodies.
macro_rules! regressions {
    ($($name:ident),* $(,)?) => {
        $(
            #[doc = concat!("Exercise the ", stringify!($name), " boundary cases.")]
            #[test]
            fn $name() {
                fixture(stringify!($name))
            }
        )*

        /// Catch examples added without registering their case name.
        #[test]
        fn every_fixture_is_registered() {
            let groups: Value = serde_json::from_str(include_str!("../fixtures.json")).unwrap();
            let registered = [$(stringify!($name)),*];
            assert_eq!(groups.as_object().unwrap().len(), registered.len());
        }
    };
}

/// Read the fixed examples once. Live inventory tests are independent of this data.
fn fixture(name: &str) {
    static DATA: OnceLock<Value> = OnceLock::new();
    let data = DATA.get_or_init(|| serde_json::from_str(include_str!("../fixtures.json")).unwrap());
    let rows = data[name].as_array().unwrap();
    assert!(!rows.is_empty());
    for row in rows {
        probe(row).unwrap()
    }
}

regressions! {
    all_migrated_owner_fields_use_memoir_protocols,
    archive_rejects_codegen_even_with_the_runtime,
    archive_requires_the_memoir_runtime,
    array_runtime_requires_memoir_for_calls_and_tail_transfers,
    assembly_labels_do_not_hide_heap_calls,
    ast_mutations_and_legitimate_io,
    attribute_literal_text_does_not_create_exports,
    build_scripts_and_native_links_are_rejected,
    builtin_diagnostic_snapshot_words_are_discovered,
    cdata_debug_info_keeps_try_record_in_memoir,
    characters_are_skipped_and_following_types_are_still_checked,
    class_name_table_base_accepts_typed_row_projection,
    class_name_table_base_requires_typed_row_projection,
    cleanup_policy_and_result_ownership_mutations,
    commented_storage_names_are_not_physical_accesses,
    comments_and_all_string_forms_are_ignored,
    comments_literals_and_zend_apis_are_permitted,
    compiler_paths_including_raw_identifiers_are_rejected,
    consumer_features_cannot_enable_the_other_side,
    consumers_cannot_construct_physical_value_identities,
    consumers_cannot_copy_the_physical_null_marker,
    consumers_materialize_null_through_memoir,
    core_heap_geometry_access_is_rejected,
    coroutine_geometry_cannot_escape_memoir,
    crate_and_codegen_roots_require_unconditional_unsafe_policies,
    dead_code_cannot_hide_local_policy,
    delegation_requires_production_code,
    dev_and_build_consumers_do_not_link_into_generated_programs,
    diagnostics_retain_source_line,
    direct_allocator_and_retirement_calls_are_rejected,
    direct_evaluation_is_rejected,
    direct_fd_storage_address_access_is_rejected,
    direct_field_offsets_are_rejected,
    direct_heap_control_access_is_rejected,
    direct_packed_payload_access_is_allowlisted,
    direct_runtime_storage_access_is_rejected,
    each_backend_must_acquire_its_own_hash_payload,
    embedded_assembly_storage_access_is_rejected,
    emitted_diagnostic_comments_are_not_physical_accesses,
    exception_abi_names_are_private_to_memoir,
    external_test_module_keeps_the_following_constructor_in_the_audit,
    fopen_cannot_reload_retired_receiver_slot,
    foreign_result_tag_zero_remains_outside_memoir,
    hash_lifetime_calls_are_private_even_in_new_consumers,
    host_transfer_paths,
    inactive_delegation_cannot_replace_live_cleanup,
    indirect_production_dependency_is_rejected,
    isolated_compiler_and_magician_features_pass,
    lifetimes_do_not_swallow_type_identifiers,
    magician_indirect_consumers_are_rejected,
    magician_native_ownership_shortcuts,
    magician_requires_a_direct_local_runtime_dependency,
    memoir_features_cannot_enable_each_other_or_be_default,
    memoir_internal_mutations,
    message_publication_is_permitted,
    metadata_guard_surrounds_each_receiver,
    missing_compiler_dependency_is_rejected,
    missing_delegation_is_rejected,
    missing_migrated_inventory_is_rejected,
    mixed_null_boxes_require_memoir_arguments,
    monomorphized_registry_helpers_do_not_satisfy_public_boundary,
    multi_fragment_concat_requires_memoir_owner_transaction,
    native_allocators_are_rejected_across_lines_and_as_function_pointers,
    native_archive_hidden_in_an_example_target_is_rejected,
    native_export_attributes_and_cfg_wrappers_are_rejected,
    native_library_types_are_rejected,
    native_scratch_requires_memoir,
    nested_and_encoded_calls_and_assembly_variants,
    new_static_storage_symbols_are_discovered_without_a_gate_list_edit,
    non_memoir_cycles_terminate_without_false_positives,
    non_workspace_packages_are_not_production_consumers,
    normal_path_through_compiler_is_also_rejected,
    only_live_identifiers_can_satisfy_delegation,
    only_optional_libc_is_admitted,
    optional_target_specific_and_foreign_compiler_dependencies_are_rejected,
    owner_arguments_and_branch_changes,
    owner_slot_reservation_precedes_every_foreign_attach,
    ownership_steps_cannot_be_borrowed_from_another_function,
    packed_allocator_typed_width_passes,
    packed_allocator_width_literals_require_memoir,
    packed_allocator_width_variables_require_memoir,
    packed_geometry_audit_skips_tests_and_resumes_after_them,
    packed_heap_kind_decoding_requires_memoir,
    packed_value_tag_decoding_requires_memoir,
    php_and_eir_types_are_rejected,
    production_order_cannot_be_faked_by_a_comment,
    production_policy_allows_assembly_assertions_in_tests,
    program_storage_cannot_return_to_raw_common_declarations,
    property_binding_retires_each_reference_read,
    protected_callback_geometry_rejects_recomputed_spills,
    protected_callback_offsets_are_owned_by_memoir,
    protected_callback_test_expectations_may_inspect_assembly,
    raw_assembly_storage_access_is_rejected,
    raw_assembly_template_uses_memoir_constructor_fragment,
    raw_ffi_box_ownership_is_memoir_only,
    raw_ffi_byte_writes_are_memoir_only,
    raw_ffi_c_string_borrow_is_memoir_only,
    raw_ffi_slice_construction_is_memoir_only,
    raw_heap_alias_and_spacing_are_rejected,
    raw_owner_container_is_rejected,
    raw_pointer_access_is_memoir_only,
    raw_release_descriptors_are_rejected_but_test_assembly_is_permitted,
    raw_transitions_in_production_and_test_named_files,
    reader_and_projection_owners_cover_each_path,
    rebased_stream_storage_stays_behind_memoir,
    reference_count_handoffs_are_memoir_only,
    regex_delegation_requires_production_code,
    reintroduced_physical_policy_is_rejected,
    renamed_target_specific_runtime_dependency_is_rejected,
    required_delegation_passes_without_local_policy,
    resumable_exception_chaining_requires_memoir_transaction,
    runtime_only_archive_passes,
    runtime_owners_cannot_return_to_consumers,
    runtime_storage_geometry_cannot_escape_memoir,
    runtime_symbol_mentions_without_physical_access_are_allowed,
    safe_heap_release_requires_memoir,
    scalar_common_storage_remains_allowed,
    scope_snapshot_cannot_bypass_pending_transaction,
    scoped_borrows_and_native_ownership_protocols_are_guarded,
    scoped_evaluation_and_comments_are_permitted,
    split_literal_and_spaced_storage_access_are_rejected,
    sprintf_allows_assembly_assertions_but_rejects_local_overlap_emission,
    stack_sized_owner_storage_cannot_use_add_comm,
    stacked_mixed_box_retirement_requires_memoir,
    staged_owner_release_requires_live_inventory,
    string_reservation_and_publication_use_memoir,
    test_attributes_hide_only_the_exact_item,
    test_filenames_cannot_hide_actual_emitter_calls,
    unterminated_comments_and_strings_fail_closed,
    variable_sized_common_storage_requires_a_memoir_shape,
    wrong_workspace_or_missing_local_package_is_rejected,
    zero_value_tags_require_typed_memoir_emitters
}

/// A real mutation must change the verdict for a baseline that passes.
fn reject_operand(p: &str, s: &str) {
    let mut report = Report::default();
    contracts::check_operands(&mut report, p, s);
    assert!(!report.0.is_empty(), "missed operand change in {p}")
}

/// Modify distinct positions, including repeated identical instructions.
#[test]
fn production_registers_and_descriptor_tables() {
    let mut kinds = HashSet::new();
    let mut seen = HashSet::new();
    for (&p, rows) in contracts::operands() {
        let s = source(p);
        let prod = Scan::new(&s).production();
        let pattern = rx!(
            r#"mov (?:x0|rax), ([xr]\w+)"\);\s*(?://[^\n]*)?\s*(?:\}\s*)*(?:elephc_memoir::)?reference_count::|emit_publish_fd_word\([^,]+, FdTable::(\w+)"#
        );
        let expected = rows
            .iter()
            .filter(|row| {
                rx!(r#"mov (?:x0|rax), [xr]\w+"\); reference_count::|emit_publish_fd_word\("#).is_match(row)
            })
            .count();
        assert_eq!(expected, pattern.find_iter(&prod).count(), "{p}");
        for c in pattern.captures_iter(&prod) {
            let m = c.get(1).or_else(|| c.get(2)).unwrap();
            let value = m.as_str();
            kinds.insert(c.get(1).is_some());
            let alt = match value {
                "DirHandles" => "PopenFiles",
                "x14" => "x13",
                "r10" => "r11",
                _ if value.starts_with('x') => "x14",
                _ if value.starts_with('r') => "r10",
                _ => "DirHandles",
            };
            assert!(seen.insert((p, m.start())));
            assert_eq!(&s[m.range()], value);
            let mut changed = s.clone();
            changed.replace_range(m.range(), alt);
            reject_operand(p, &changed);
        }
    }
    assert_eq!(kinds.len(), 2);
}

/// Change implicit register and slot arguments independently of the expected row.
#[test]
fn real_slot_and_register_substitutions() {
    let mut kinds = HashSet::new();
    let re = rx!(
        r#"\b(?:Native\w*Owner|frame_owners|incref|packed_slots|owned_bytes|native_words)::emit_(?:close_at|transfer_at|retire_runtime_slot|retain_staged_pointer|release_frame_vector|release_safe|release|retire_spill)\(emitter, (\d+|"[xr]\w+")"#
    );
    for &p in contracts::operands().keys() {
        let mut s = source(p);
        if let Some(c) = re.captures(&Scan::new(&s).production()) {
            let m = c.get(1).unwrap();
            let num = m.as_str().parse::<usize>();
            kinds.insert(num.is_ok());
            let replacement = num.map_or_else(
                |_| {
                    if m.as_str() == r#""x23""# {
                        r#""x24""#.into()
                    } else {
                        r#""x23""#.into()
                    }
                },
                |n| (n + 8).to_string(),
            );
            s.replace_range(m.range(), &replacement);
            reject_operand(p, &s);
        }
    }
    assert_eq!(kinds.len(), 2);
}

/// Rotate dead, missing, indirect and duplicated calls through production sites.
#[test]
fn disguised_production_transfers() {
    let variants = [
        "let _ = false && { @ true };",
        "let inc = elephc_memoir::reference_count::retain; inc(emitter); @",
        "(elephc_memoir::reference_count::retain)(emitter); @",
        "",
        "for _ in 0..0 { @ }",
        "@ @",
        "macro_rules! unused { () => {{@}} }",
        "let f = || { @ }; drop(f);",
    ];
    let mut count = 0;
    for &p in contracts::operands().keys() {
        let mut s = source(p);
        if let Some(m) = rx!(r"(?m)^[ \t]+(elephc_memoir::reference_count::(?:retain|release)\(emitter\);)")
            .captures(&s)
            .and_then(|c| c.get(1))
        {
            let replacement = variants[count % variants.len()].replace('@', m.as_str());
            count += 1;
            s.replace_range(m.range(), &replacement);
            if syntax::check(p, &s).is_empty() {
                reject_operand(p, &s)
            }
        }
    }
    assert!(count >= variants.len());
}

/// Whitespace and a trailing comma have no ownership effect.
#[test]
fn formatting_does_not_change_physical_operands() {
    let p = "src/codegen_support/runtime/io/opendir.rs";
    let s = source(p);
    let formatted = s.replace(
        "owner.emit_transfer_at(emitter);",
        "owner.emit_transfer_at(\n emitter,\n);",
    );
    assert_ne!(formatted, s);
    let mut r = Report::default();
    contracts::check_operands(&mut r, p, &formatted);
    assert!(r.0.is_empty());
    reject_operand(p, &format!("{s}\nfn f(){{ reference_count :: retain(e); }}"))
}

/// Remove or disable one exit, even when the same helper remains in another backend.
#[test]
fn repeated_transfer_campaign() {
    let mut deleted = 0;
    let mut substituted = 0;
    for (&p, rows) in contracts::calls() {
        let s = source(p);
        let c = &catalog()[p];
        let verify = |candidate: &str, fail: bool| {
            let mut r = Report::default();
            contracts::repeated(&mut r, p, candidate, c).unwrap();
            assert_eq!(!r.0.is_empty(), fail, "{p}: {r:?}");
        };
        verify(&s, false);
        let calls: Vec<_> = rows
            .iter()
            .flat_map(|row| row.split_whitespace().skip(1))
            .collect();
        let mut replaced = false;
        for &name in &calls {
            if calls.iter().filter(|&&other| other == name).count() < 2 {
                continue;
            }
            if !replaced {
                let prefix = if name.starts_with('.') { "" } else { r"\b" };
                let re = regex::Regex::new(&format!(r"{prefix}{}\s*\(", regex::escape(name))).unwrap();
                let changed = re.replace(&s, "alternate(");
                assert_ne!(changed, s);
                verify(&changed, true);
                replaced = true;
                substituted += 1;
            }
            if !rx!("release|retire|acquire|retain|incref|decref|cleanup|destroy|free").is_match(name) {
                continue;
            }
            let re = regex::Regex::new(&format!(r"(?m)^[ \t]*{}\([^;\n]*\);[ \t]*$", regex::escape(name)))
                .unwrap();
            let lines: Vec<_> = re.find_iter(&s).collect();
            if lines.len() < 2 {
                continue;
            }
            for m in [lines[0], *lines.last().unwrap()] {
                for replacement in [String::new(), format!("if false {{ {} }}", m.as_str())] {
                    let mut copy = s.clone();
                    copy.replace_range(m.range(), &replacement);
                    verify(&copy, true);
                }
            }
            deleted += 1;
            break;
        }
    }
    assert!(deleted >= 29 && substituted >= deleted);
}

/// Production requirements cannot be satisfied by disabled test modules.
#[test]
fn contract_production_requirements() {
    for (&p, c) in catalog() {
        let s = source(p);
        let mut live = Report::default();
        contracts::audit(&mut live, p, &s, c).unwrap();
        assert!(live.0.is_empty(), "{p} {live:?}");
        if c.positive() {
            let mut r = Report::default();
            contracts::audit(&mut r, p, &format!("#[cfg(test)] mod regression {{\n{s}\n}}"), c).unwrap();
            assert!(r.0.iter().any(|(code, _, _)| *code == "memoir-delegation"), "{p}");
        }
    }
}

/// Guard specific storage declarations and protocol requirements against catalog deletion.
fn witnesses(name: &str) {
    type Groups = BTreeMap<String, Vec<Vec<String>>>;
    static GROUPS: OnceLock<Groups> = OnceLock::new();
    let groups = GROUPS.get_or_init(|| serde_json::from_str(include_str!("../witnesses.json")).unwrap());
    for row in &groups[name] {
        let c = &catalog()[row[0].as_str()];
        match row.as_slice() {
            [_] => (),
            [_, field, expected] => {
                let v = serde_json::to_value(c).unwrap();
                assert!(
                    v[field].as_array().unwrap().iter().any(|x| x == expected
                        || expected == "unserialize_state" && x.as_str().unwrap().contains(expected)),
                    "{name}: {row:?}"
                );
            }
            _ => panic!("invalid catalog witness {row:?}"),
        }
    }
}

/// Keep each migration group independently selectable.
macro_rules! migration_groups {
    ($($name:ident),* $(,)?) => {
        $(
            #[doc = concat!("Validate ", stringify!($name), " against the production catalog.")]
            #[test]
            fn $name() { witnesses(stringify!($name)); }
        )*
    };
}

mod catalog_witnesses {
    use super::witnesses;
    migration_groups! {
        eval_inventory_context_slot_is_guarded,
        fd_retirement_protocols_are_guarded,
        hash_write_guard_storage_is_guarded,
        multi_fragment_string_owners_are_guarded,
        mutable_eval_owner_frames_and_callback_transfers_are_guarded,
        owner_publication_and_shutdown_consumers_are_guarded,
        repository_contracts_cover_all_eight_migration_groups,
        repository_contracts_cover_final_exception_and_owner_boundaries,
        repository_contracts_cover_generated_layout_migrations,
        resource_inventory_head_is_guarded,
        scoped_borrows_and_native_ownership_protocols_are_guarded,
        terminal_and_batch_migrations_are_guarded,
        unserialize_registry_storage_is_guarded,
        unserialize_scope_state_is_guarded,
        web_stream_state_reset_is_guarded,
        web_validation_pin_and_unserialize_resets_are_guarded,
        wire_reference_state_is_guarded,
    }
}

/// Verify common storage derived from constants, loops and static record heads.
#[test]
fn storage_discovery() {
    let mut names = HashSet::new();
    assembly::discover(
        r#"
 const HEAD: &str = "_registry_head";
 for symbol in ["_registry_count", HEAD] { out.push_str(&target.common(symbol, 8)); }
 out.push_str(&target.aligned_common("_new_heap_arena", heap_size, 16));
 pub const SLOT: &str = "_named_owner_slot";
 pub const STORAGE: StaticStorage = StaticStorage { symbol: SLOT, bytes: 8 };
 pub const ACTIVE: StaticRecordHead = StaticRecordHead::new("_record_head");
 Field::Owner => "_uncaught_internal_frame_owner"
 pub const NEW: StaticStorage = StaticStorage { symbol: "_new_owner_slot", bytes: 8 };
 "#,
        &mut names,
    )
    .unwrap();
    for sym in [
        "_registry_head",
        "_registry_count",
        "_new_heap_arena",
        "_named_owner_slot",
        "_record_head",
        "_uncaught_internal_frame_owner",
        "_new_owner_slot",
    ] {
        assert!(names.contains(sym), "{sym}")
    }
    assert!(!names.contains("__rt_uncaught_internal_frame_none"));
}

/// Long invalid macro gaps must fail without backtracking.
#[test]
fn separators_and_characters() {
    assert_eq!(scan::exits(&" )".repeat(10000)), None);
    assert_eq!(scan::exits(" , ) } , ] , "), Some(3));
    assert_eq!(scan::exits(", ,"), None);
    let t = Scan::new("let c = '{'; fn view<'a>(value: &'a str) {}");
    assert_eq!(t.tokens.iter().filter(|x| x.text == "{").count(), 1);
    assert!(t.tokens.iter().any(|x| x.text == "view"));
}

/// Preserve argument errors, multiple archives and the default checkout audit.
#[test]
fn archive_options() {
    assert!(parse(["--archive-only".into()]).is_err());
    let o = parse(
        [
            "--archive-only",
            "--magician-archive",
            "plain.a",
            "--magician-archive",
            "curl.a",
        ]
        .map(String::from),
    )
    .unwrap();
    assert!(o.only);
    assert_eq!(o.archives, [PathBuf::from("plain.a"), PathBuf::from("curl.a")]);
    let o = parse(["--root", "/workspace", "--magician-archive", "plain.a"].map(String::from)).unwrap();
    assert!(!o.only);
    assert_eq!(o.root, Path::new("/workspace"));
    assert_eq!(o.archives.len(), 1);
}

/// Reproduce the cross-rule mutation campaign on real production files.
#[test]
fn production_campaign() {
    let rows: Vec<[String; 3]> = serde_json::from_str(include_str!("../mutations.json")).unwrap();
    let symbols = LEGACY_CENTRALIZED_MEMORY_SYMBOLS
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut visited = HashSet::new();
    for [path, before, after] in rows {
        let p = path.as_str();
        let s = source(p);
        let check = |s: &str| audit_file(p, s, catalog().get(p), &symbols).unwrap();
        let baseline = check(&s);
        assert!(baseline.0.is_empty(), "{p}: {baseline:?}");
        let changed = if before.is_empty() {
            format!("{s}{after}")
        } else {
            s.replacen(&before, &after, 1)
        };
        assert!(s != changed, "missing mutation in {p}: {before}");
        assert!(!check(&changed).0.is_empty(), "missed {p}: {before} -> {after}");
        assert!(visited.insert(path));
    }
    assert!(visited.len() >= 82);
}

/// Duplicate map keys and fields must never override an earlier obligation.
#[test]
fn contracts_reject_shadows() {
    for bad in [
        r#"[["p",{"required":["a"]}],["p",{"required":["b"]}]]"#,
        r#"[["p",{"required":["a"],"required":["b"]}]]"#,
        r#"[["p",{"required":["a"],"typo":["b"]}]]"#,
        r#"[["p",{"required":[""]}]]"#,
        r#"[["p",{"function_sequences":[["f"]]}]]"#,
        r#"[["p",{}]]"#,
    ] {
        assert!(contracts::parse_catalog(bad).is_err(), "{bad}");
    }
}
