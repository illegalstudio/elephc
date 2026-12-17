---
title: Paused worker chunks lost their relaxation table entries
author: Guillaume
date: 2026-12-12
branch: m3-rebase
id: l-8fa2417d
scope: repo
status: active
src: agent
touches:
  - src/codegen_support/emit.rs
---

append_scanned_block merged a parallel worker chunk by shifting its RelaxScan table to the current absolute base, but when an out-of-line scope was being captured it fell back to append_block, which skips recording while relax_pause != 0. A large worker chunk merged in that window was appended with no branch/label entries, so its conditional branches kept the short +/-1MB encodings. symfony/demo then failed at assembly with 5068 'fixup value out of range' on a 5.4M-line slice: b.eq Lze863e8 at line 4810164 targets line 5077284 in the same slice, ~267k instruction lines away. The paused path now merges the worker table when one exists, or scans the chunk text at the current absolute base, before appending; a branch and a label emitted through a paused append are pinned by test_a_chunk_merged_during_an_out_of_line_scope_is_recorded. Fix c2f28f4920.
