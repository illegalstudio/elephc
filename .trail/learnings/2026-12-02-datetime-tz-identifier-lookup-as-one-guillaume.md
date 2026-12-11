---
title: DateTime tz identifier lookup as one table literal and a loop
author: Guillaume
date: 2026-12-02
branch: perf/datetime-tz-table
cost: { minutes: 1532, tokens: 8335847 }
touches:
  - src/types/checker/builtin_types/datetime/bodies.rs
  - src/types/checker/builtin_types/datetime.rs
  - tests/codegen/oop/datetime.rs
---

## Decided
__elephc_tz_identifier is a loop over ONE string literal of fixed-width records (key padded to key_width, then canonical name padded to name_width, widths computed from TIMEZONE_CANONICAL_NAMES). Per step: strcmp(substr(table, mid*W, KEYW), paddedKey). The key is str_pad'ed once; empty, too-wide or pad-containing keys return false before padding. Pad is a space (sorts below every key byte, keys hold only a-z0-9/_+-): a NUL pad costs 4 listing bytes per byte (\000) and made the literal 98 KB. The literal is not copied: the EIR hoists it to one pointer+length pair before the loop, substr slices it by pointer arithmetic and only the 33-byte slice is persisted and freed. Listing for new DateTime('2024-01-02')->format('Y'): 4.22 MB -> 1.29 MB; the function 2.93 MB -> 45 KB, frame 74 KB -> 992 bytes. No script-cache FORMAT_VERSION bump: the fingerprint covers eval_ir, lexer token, parser state, segments.rs and errors.rs, not builtin class bodies, and eval reaches DateTime through the compiled class.

## Tried and ruled out
substr_compare(table, key, off, len): not lowered (EIR backend error: unsupported EIR backend feature: language construct substr_compare). Plain int arithmetic on the loop variables: int+int is typed int|float, so lo/hi/mid/off became boxed Mixed locals (mixed_numeric_add, ichecked_mul, an alloc per op). Wrapping every assignment in an (int) cast keeps them I64 and the integer-range pass turns the adds into iadd. A NUL pad byte: 4x listing size for the table.

## Watch out
Any new loop arithmetic in a synthetic body needs the (int) cast or its locals go Mixed. The same shape (table literal + fixed-width binary search) is the candidate for __elephc_abbr_offset (about 178-186 KB per class, a linear chain of === tests; it returns ints, so records would hold the offset as text and need an (int) cast, and whether the abbreviation entries are sorted in strcmp order must be checked first) but it was not changed here. Keys with a space or NUL must stay rejected before padding or 'utc ' would match 'utc'.
