---
title: "Demo build gaps: weak intl binding and proc_open property places"
author: Guillaume
date: 2026-12-12
branch: m3-rebase
id: l-438311e4
scope: repo
status: active
src: agent
touches:
  - src/types/checker/functions/call_validation.rs
  - src/builtins/proc/proc_open.rs
  - tests/codegen/intl_review_fixes.rs
  - tests/codegen/io/proc_open.rs
---

Two compiler-injected surfaces refused ordinary PHP calls that symfony/demo makes. (1) NumberFormatter is an intl prelude class, so class_supports_coercive_param_binding fell through to the strict path and refused MoneyType's formatCurrency('123', 'USD'); PHP weak-coerces the numeric string to float. Adding NumberFormatter to the same allowlist as DateTime/IteratorIterator makes the ordinary coercive lowering run (test_review_number_formatter_coerces_numeric_string_arguments covers formatCurrency/format/getAttribute). (2) proc_open's bespoke check required ExprKind::Variable for its by-reference $pipes output; Symfony Process passes $this->processPipes->pipes on a WindowsPipes|UnixPipes union. The generic reference-place lowering already handles a declared property chain, so the check now asks is_by_ref_argument_lvalue and the property cell is written back (test_proc_open_property_chain_pipes_output). Evidence: the demo no-eval build previously deferred 4 classes; the remaining known deferral is html_entity_decode ENT_HTML5 (league/commonmark Html5EntityDecoder, nette Html) because the string runtime only decodes five named entities and fails closed on the doctype bits. The entity table already exists in src/dom_modern_prelude/build.rs (ENTITY_TABLE + LEGACY_ENTITIES); the runtime emitter must consume it on both arches.
