---
title: "Audit batch 3: merge sort, 64-bit date decomposition, SPL unserialize hooks"
author: Guillaume
date: 2026-12-01
branch: fix/security-audit-hardening
touches:
  - src/codegen_support/runtime/arrays/merge_sort.rs
  - src/codegen_support/runtime/system/date/decompose.rs
  - src/ir_lower/program/spl_discovery.rs
---

decided: one stable bottom-up merge sort (__rt_merge_sort, thunk per flavour) replaces the insertion/bubble sorts; it reads the array only until the final copy-back so a throwing comparator leaves it untouched. date() never calls gmtime/localtime directly: __rt_tm_fill keeps localtime_r when libc answers and otherwise borrows only offset/DST/zone from a 400-year-shifted timestamp and does civil_from_days in i64; the lowering resolves 'now' so -1 is a real timestamp. Unserialize of SPL containers needs the hooks lowered when the program calls unserialize (spl_discovery) and every storage property initialised inside __unserialize because no constructor runs. ruled out: pushing the payload's foreach value into SplDoublyLinkedList from a method (stores borrowed or aliased Mixed cells: elements read back null or equal, also for fill($list, $ints) in plain user code, pre-existing); the DLL hook goes through the runtime's legacy parser instead and refuses array/object elements. watch out: an array-typed local assigned from the decoder's hash payload is read as a packed list and crashes; keep the payload boxed and foreach it. array_multisort is still a bubble sort.
