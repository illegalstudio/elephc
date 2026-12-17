---
title: preg_match MARK corrupts numbered captures
author: Guillaume
date: 2026-12-11
branch: m3-rebase
id: l-ca7cdb1b
scope: repo
status: active
src: agent
---

A plain preg_match() whose pattern passes a (*MARK:name) verb came back with integer captures (0, 2560, <pointer>) and one extra numeric entry. The boxed single-match path re-keys its finished row through __rt_preg_rekey_named, which already converts the row to hash storage and appends MARK when the pattern names a group or passes a mark. A second pass (__rt_preg_capture_mark, added with the MARK support) then called __rt_array_to_hash on that hash: array_to_hash read the hash header as an indexed-array header, so the numbered entries became header/garbage integers and MARK was inserted twice. Fix: the re-keyed row is the result as it stands; the redundant pass and its emitter are deleted. Evidence: php -n prints 3 entries {"/x/world","world",MARK:"22"}; the pre-fix compiler printed 4 entries with int(0), int(2560), int(pointer); runtime objects v0.27.10 and v0.27.11 have identical preg_match_capture and array_to_hash but differ in preg_match_all_capture's FIRST_ONLY tail, which called __rt_preg_capture_mark. Regression test test_pcre_mark_verb_keeps_the_numbered_captures_of_a_plain_preg_match is not eval-gated (the existing plain-form MARK coverage was, which is why CI missed it).
