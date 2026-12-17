---
title: Shared-body replay bypassed the relaxation recorder
author: Guillaume
date: 2026-12-12
branch: m3-rebase
id: l-5ed4bb67
scope: repo
status: active
src: agent
touches:
  - src/codegen/aarch64_relax.rs
---

emit_content_shared_with_entry emits a body, hashes it, rolls the text back with rollback_to (which truncates the relaxation table to the checkpoint), then replays the body straight into the buffer with buf.push_str. The replay therefore wrote labels and branch lines that no writer recorded: a test comparing the table against a scan of the emitted text measured 3 634 973 table edits versus 4 360 300 scanned, 725 327 branches missing. The missing labels were the compact intra-body ones (L_<scope>_<n>), and a conditional branch to one of them inside a shared body (35k-line _eir_shared_mixed_to_string, thousands of identical invoker bodies replayed from _eir_cbody_* regions) kept its short +/-1MB encoding. symfony/demo then failed at assembly with 5068 'fixup value out of range' on index.slice31.s: b.eq Lze863e8 at line 4 810 164 targets line 5 077 284. The replay now joins its label-substituted pieces (a '<label>:' definition is split across two pieces) and passes them to append_text, which records at the absolute landing position; shared_body_replay_records_its_labels_and_branches asserts table == scan. Fix 29ef43701e. The same build also hit 'cmp x9, #4509' (12-bit immediate) in the closure-scope stamp helper, fixed in 2679bbbdb5 by loading the class id into x11 as the sibling dispatch already did.
