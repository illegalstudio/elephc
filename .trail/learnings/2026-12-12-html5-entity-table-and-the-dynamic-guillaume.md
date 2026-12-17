---
title: HTML5 entity table and the dynamic by-ref name cache
author: Guillaume
date: 2026-12-12
branch: m3-rebase
id: l-e02b3241
scope: repo
status: active
src: agent
touches:
  - crates/elephc-builtin-contract/src/html_entities.rs
  - src/html_entity_decode_prelude.rs
  - src/codegen_support/runtime/strings/html_entity_decode.rs
  - src/types/checker/stmt_check/narrowing/operand_writes.rs
---

Two independent mechanisms. (1) html_entity_decode: the named table now lives once in elephc-builtin-contract (2125 HTML5 names including the trailing semicolon, shared with the DOM prelude). The AOT prelude returns UTF-8 string values, because a few references expand to two code points, and dispatches by doctype: HTML401 uses the HTML4 code-point table, XHTML adds the XML core names (&apos;), HTML5 takes every name, XML1 only the five core names. The native runtime helper used by autoloaded classes emits the same table as one _html_entity_data blob (48-byte records: name/value offsets+lengths, xml_core, html4) and a linear lookup; the result reserves source_len+8 because &nGt; and &nLt; grow by one byte. ENT_HTML5/HTML401/XHTML are accepted by the checker; UTF-8 and ISO-8859-1/Latin-1 are the accepted encodings (the prelude renders Latin-1 byte-for-byte). Evidence: test_html_entity_decode_html5_named_table (direct + dynamic callable; HTML5/NOQUOTES/XML1/XHTML/HTML401 cases all byte-identical to php -n) and the both-arch emitter unit test; the old ISO encoding test, failing at HEAD, now passes. (2) The checker's dynamic-receiver by-ref union walked every class/interface on every $object->method() call. It is now cached by (name, arity) in named_ref_params, dropped at every method-checking round and by the SPL schema patch. Evidence: a fixture with 50 classes and a 1-call vs 4-call && chain scans 102 classes both times; without the cache the four calls multiplied the scan. Focused tests: repeated_dynamic_method_calls_resolve_the_name_once, 14 ref_param tests.
