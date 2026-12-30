//! Purpose:
//! End-to-end fixtures for PHP's curl MULTI interface: two loopback transfers driven in
//! parallel through `curl_multi_exec()`/`curl_multi_select()`, the completion queue
//! (`curl_multi_info_read()`) and its handle IDENTITY guarantee, `curl_multi_getcontent()`,
//! attach/detach bookkeeping (`curl_multi_get_handles()`, `curl_multi_remove_handle()`),
//! and the multi error surface (`curl_multi_errno()`/`curl_multi_strerror()`).
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext curl` through Rust's test harness.
//!
//! Key details:
//! - THE IDENTITY FIXTURE IS THE LOAD-BEARING ONE. `curl_multi_info_read()`'s `handle`
//!   key must be the SAME PHP object that was added (`$info['handle'] === $ch`), not a
//!   fresh `CurlHandle` wrapped around the same native id — two objects owning one native
//!   handle would double-free it at teardown. `multi_info_read_returns_the_same_handle_object`
//!   pins the identity and `multi_attached_handle_survives_unset` pins that the multi's own
//!   reference keeps the object alive, both with a balanced-heap assertion.
//! - No fixture reaches the public internet: every URL is the loopback fixture server's
//!   ephemeral port (`/a` and `/b`, distinct bodies so a parallel run is actually proven).
//! - `curl_multi_select()` is called only when there is still something running, exactly as
//!   PHP's own documented loop does; it maps to `curl_multi_wait`, which returns
//!   immediately when no descriptor is waitable, so the loop cannot hang on a fixture that
//!   finished early.

use super::h2_push_fixture::LocalH2PushServer;
use super::http_fixture::LocalHttpServer;
use crate::support::*;

/// The brief's Step 1: two easy handles with `RETURNTRANSFER`, added to one multi handle,
/// driven to completion through `curl_multi_exec()` and read back with
/// `curl_multi_getcontent()`. Both bodies must come back, each on its own handle.
#[test]
fn multi_runs_two_parallel_transfers() {
    if skip_without_curl_native("multi_runs_two_parallel_transfers") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url_a = server.url("/a");
    let url_b = server.url("/b");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $a = curl_init("{url_a}");
        curl_setopt($a, CURLOPT_RETURNTRANSFER, true);
        $b = curl_init("{url_b}");
        curl_setopt($b, CURLOPT_RETURNTRANSFER, true);
        curl_multi_add_handle($mh, $a);
        curl_multi_add_handle($mh, $b);
        $running = 0;
        do {{
            $status = curl_multi_exec($mh, $running);
            if ($running > 0) {{
                curl_multi_select($mh, 1.0);
            }}
        }} while ($running > 0 && $status === CURLM_OK);
        echo curl_multi_getcontent($a), "|", curl_multi_getcontent($b), "\n";
        echo $status === CURLM_OK ? "ok\n" : "err\n";
        "#
    ));
    assert_eq!(out, "body-a|body-b\nok\n");
}

/// `curl_multi_exec()`'s `$still_running` is a BY-REFERENCE parameter: the caller's own
/// variable has to change, which is the only way the documented PHP loop can terminate.
/// Asserted before the loop drains (`>= 1` while transfers are live) and after (`0`).
#[test]
fn multi_exec_updates_still_running_by_reference() {
    if skip_without_curl_native("multi_exec_updates_still_running_by_reference") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url_a = server.url("/a");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $a = curl_init("{url_a}");
        curl_setopt($a, CURLOPT_RETURNTRANSFER, true);
        curl_multi_add_handle($mh, $a);
        $running = -1;
        curl_multi_exec($mh, $running);
        echo $running >= 1 ? "live" : "dead", "\n";
        do {{
            curl_multi_exec($mh, $running);
            if ($running > 0) {{
                curl_multi_select($mh, 1.0);
            }}
        }} while ($running > 0);
        echo $running, "\n";
        "#
    ));
    assert_eq!(out, "live\n0\n");
}

/// THE IDENTITY GUARANTEE. `curl_multi_info_read()`'s `handle` key is the SAME PHP object
/// that was added, so `$info['handle'] === $ch` — php-src's
/// `_php_curl_multi_find_easy_handle` contract. A fresh `CurlHandle` wrapped around the
/// same native id would compare unequal here AND double-free at teardown, so this fixture
/// also runs under `--gc-stats` and asserts the heap is balanced.
#[test]
fn multi_info_read_returns_the_same_handle_object() {
    if skip_without_curl_native("multi_info_read_returns_the_same_handle_object") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url_a = server.url("/a");
    let url_b = server.url("/b");
    let output = compile_and_run_with_gc_stats(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $a = curl_init("{url_a}");
        curl_setopt($a, CURLOPT_RETURNTRANSFER, true);
        $b = curl_init("{url_b}");
        curl_setopt($b, CURLOPT_RETURNTRANSFER, true);
        curl_multi_add_handle($mh, $a);
        curl_multi_add_handle($mh, $b);
        $running = 0;
        do {{
            curl_multi_exec($mh, $running);
            if ($running > 0) {{
                curl_multi_select($mh, 1.0);
            }}
        }} while ($running > 0);
        $seen = 0;
        $queued = -1;
        while (true) {{
            $info = curl_multi_info_read($mh, $queued);
            if ($info === false) {{
                break;
            }}
            $seen++;
            echo $info['msg'] === CURLMSG_DONE ? "D" : "?";
            echo $info['result'] === CURLE_OK ? "0" : "E";
            $handle = $info['handle'];
            echo ($handle === $a || $handle === $b) ? "S" : "X";
            echo curl_multi_getcontent($handle) === "" ? "?" : "B";
        }}
        echo "\n", $seen, " ", $queued, "\n";
        "#
    ));
    assert_eq!(output.stdout, "D0SBD0SB\n2 0\n");
    let (allocs, frees) = parse_gc_stats(&output.stderr);
    assert_eq!(
        allocs, frees,
        "the identity map must not leak or double-free a CurlHandle"
    );
}

/// The `$queued_messages` by-reference parameter is OPTIONAL: omitting it must compile and
/// run (the lowering hazard this task's brief called out), and an empty queue must answer
/// `false` without touching a caller variable — php-src returns before its own
/// `ZEND_TRY_ASSIGN_REF_LONG`.
#[test]
fn multi_info_read_without_the_optional_by_reference_argument() {
    if skip_without_curl_native("multi_info_read_without_the_optional_by_reference_argument") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url_a = server.url("/a");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $a = curl_init("{url_a}");
        curl_setopt($a, CURLOPT_RETURNTRANSFER, true);
        curl_multi_add_handle($mh, $a);
        $running = 0;
        do {{
            curl_multi_exec($mh, $running);
        }} while ($running > 0);
        $first = curl_multi_info_read($mh);
        echo $first === false ? "none" : "msg", "\n";
        $keep = 7;
        $second = curl_multi_info_read($mh, $keep);
        echo $second === false ? "none" : "msg", " ", $keep, "\n";
        "#
    ));
    assert_eq!(out, "msg\nnone 7\n");
}

/// A `CURLMSG_DONE` message carries the transfer's own `CURLcode`, and `curl_multi_info_read()`
/// records it on the easy handle so `curl_errno()`/`curl_error()` answer the completed transfer.
/// The detailed message comes from the handle's `CURLOPT_ERRORBUFFER`, not the terse
/// `curl_easy_strerror` text. This is php-src's `bug77946`.
#[test]
fn multi_info_read_records_the_transfer_error_on_the_handle() {
    if skip_without_curl_native("multi_info_read_records_the_transfer_error_on_the_handle") {
        return;
    }
    let out = compile_and_run(
        r#"<?php
        $mh = curl_multi_init();
        $ch = curl_init("unknown://scheme.tld");
        curl_multi_add_handle($mh, $ch);
        $running = 0;
        do {
            $status = curl_multi_exec($mh, $running);
            $info = curl_multi_info_read($mh);
            if ($info !== false) {
                echo $info["result"], "|", curl_errno($info["handle"]), "|";
                echo str_contains(curl_error($info["handle"]), "Protocol") ? "protocol" : "other", "\n";
            }
        } while ($status === CURLM_CALL_MULTI_PERFORM || $running > 0);
        curl_multi_close($mh);
        "#
    );
    assert_eq!(out, "1|1|protocol\n");
}

/// `curl_multi_getcontent()` does NOT consume the captured body — php-src's
/// `RETURN_STR_COPY` leaves the buffer in place — and answers `null` (not `""`) for a
/// handle that was never capturing, which is a genuinely different answer.
#[test]
fn multi_getcontent_is_repeatable_and_null_without_returntransfer() {
    if skip_without_curl_native("multi_getcontent_is_repeatable_and_null_without_returntransfer") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url_a = server.url("/a");
    let url_b = server.url("/b");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $a = curl_init("{url_a}");
        curl_setopt($a, CURLOPT_RETURNTRANSFER, true);
        $b = curl_init("{url_b}");
        curl_multi_add_handle($mh, $a);
        curl_multi_add_handle($mh, $b);
        $running = 0;
        do {{
            curl_multi_exec($mh, $running);
            if ($running > 0) {{
                curl_multi_select($mh, 1.0);
            }}
        }} while ($running > 0);
        echo curl_multi_getcontent($a), "|", curl_multi_getcontent($a), "\n";
        echo curl_multi_getcontent($b) === null ? "null" : "notnull", "\n";
        "#
    ));
    // `$b` streams to stdout (no RETURNTRANSFER), so its body lands there ahead of the
    // echoes, exactly as it would in PHP CLI.
    assert_eq!(out, "body-bbody-a|body-a\nnull\n");
}

/// `curl_multi_get_handles()` (PHP 8.5) lists the attached easy handles IN ADD ORDER and
/// as the same objects, and `curl_multi_remove_handle()` takes one back out — the
/// bookkeeping half of the identity map.
#[test]
fn multi_get_handles_reports_add_order_and_tracks_removal() {
    if skip_without_curl_native("multi_get_handles_reports_add_order_and_tracks_removal") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url_a = server.url("/a");
    let url_b = server.url("/b");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $a = curl_init("{url_a}");
        $b = curl_init("{url_b}");
        echo count(curl_multi_get_handles($mh)), "\n";
        curl_multi_add_handle($mh, $a);
        curl_multi_add_handle($mh, $b);
        $handles = curl_multi_get_handles($mh);
        echo count($handles), ($handles[0] === $a ? "A" : "x"), ($handles[1] === $b ? "B" : "x"), "\n";
        echo curl_multi_remove_handle($mh, $a) === CURLM_OK ? "removed" : "kept", "\n";
        $left = curl_multi_get_handles($mh);
        echo count($left), ($left[0] === $b ? "B" : "x"), "\n";
        "#
    ));
    assert_eq!(out, "0\n2AB\nremoved\n1B\n");
}

/// A handle removed WHILE THE TRANSFER IS STILL RUNNING stops being driven by the multi
/// handle (the other one still completes) and stays fully usable afterwards: libcurl
/// leaves a detached easy handle alive, and its `CurlHandle` object still owns it.
#[test]
fn multi_remove_handle_mid_flight_leaves_the_handle_usable() {
    if skip_without_curl_native("multi_remove_handle_mid_flight_leaves_the_handle_usable") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url_a = server.url("/a");
    let url_b = server.url("/b");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $a = curl_init("{url_a}");
        curl_setopt($a, CURLOPT_RETURNTRANSFER, true);
        $b = curl_init("{url_b}");
        curl_setopt($b, CURLOPT_RETURNTRANSFER, true);
        curl_multi_add_handle($mh, $a);
        curl_multi_add_handle($mh, $b);
        $running = 0;
        curl_multi_exec($mh, $running);
        echo curl_multi_remove_handle($mh, $a) === CURLM_OK ? "detached" : "attached", "\n";
        echo count(curl_multi_get_handles($mh)), "\n";
        do {{
            curl_multi_exec($mh, $running);
            if ($running > 0) {{
                curl_multi_select($mh, 1.0);
            }}
        }} while ($running > 0);
        echo curl_multi_getcontent($b), "\n";
        echo curl_exec($a), "\n";
        "#
    ));
    assert_eq!(out, "detached\n1\nbody-b\nbody-a\n");
}

/// THE MULTI HANDLE'S MAP HOLDS A REAL REFERENCE. `unset($ch)` on an attached handle must
/// not tear the native easy handle down — php-src takes a refcount on every added handle
/// for exactly this reason — so the transfer still completes, the completion message still
/// names the object, and the heap still balances at exit.
#[test]
fn multi_attached_handle_survives_unset() {
    if skip_without_curl_native("multi_attached_handle_survives_unset") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url_a = server.url("/a");
    let output = compile_and_run_with_gc_stats(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $a = curl_init("{url_a}");
        curl_setopt($a, CURLOPT_RETURNTRANSFER, true);
        curl_multi_add_handle($mh, $a);
        unset($a);
        $running = 0;
        do {{
            curl_multi_exec($mh, $running);
            if ($running > 0) {{
                curl_multi_select($mh, 1.0);
            }}
        }} while ($running > 0);
        $handles = curl_multi_get_handles($mh);
        $kept = $handles[0];
        $queued = 0;
        $info = curl_multi_info_read($mh, $queued);
        if ($info !== false) {{
            echo $info['handle'] === $kept ? "same" : "other", "\n";
        }}
        echo curl_multi_getcontent($kept), "\n";
        "#
    ));
    assert!(output.success, "program failed: {}", output.stderr);
    assert_eq!(output.stdout, "same\nbody-a\n");
    let (allocs, frees) = parse_gc_stats(&output.stderr);
    assert_eq!(
        allocs, frees,
        "an attached handle that outlives its variable must still be freed exactly once"
    );
}

/// The multi error surface: `curl_multi_errno()` reports the last `CURLMcode` and
/// `curl_multi_strerror()` translates it — from the `CURLM_*` numbering space, NOT
/// `CURLE_*`. Adding the same handle twice is the loudest reachable failure
/// (`CURLM_ADDED_ALREADY`).
#[test]
fn multi_errno_and_strerror_report_the_multi_code_space() {
    if skip_without_curl_native("multi_errno_and_strerror_report_the_multi_code_space") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url_a = server.url("/a");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $a = curl_init("{url_a}");
        echo curl_multi_add_handle($mh, $a), curl_multi_errno($mh), "\n";
        $again = curl_multi_add_handle($mh, $a);
        echo $again === CURLM_ADDED_ALREADY ? "dup" : "ok", " ", curl_multi_errno($mh), "\n";
        echo count(curl_multi_get_handles($mh)), "\n";
        echo curl_multi_strerror(CURLM_OK), "\n";
        echo curl_multi_strerror(CURLM_ADDED_ALREADY), "\n";
        "#
    ));
    assert_eq!(
        out,
        "00\ndup 7\n1\nNo error\nThe easy handle is already added to a multi handle\n"
    );
}

/// `curl_multi_setopt()` applies a real `CURLMOPT_*` long, refuses the callback option
/// this build cannot carry with `false` plus PHP's warning, and raises
/// php-src's `ValueError` for a number that is not a multi option at all.
#[test]
fn multi_setopt_applies_longs_and_refuses_the_rest() {
    if skip_without_curl_native("multi_setopt_applies_longs_and_refuses_the_rest") {
        return;
    }
    let out = compile_and_run(
        r#"<?php
        $mh = curl_multi_init();
        echo curl_multi_setopt($mh, CURLMOPT_MAXCONNECTS, 4) ? "T" : "F";
        echo curl_multi_setopt($mh, CURLMOPT_PIPELINING, CURLPIPE_MULTIPLEX) ? "T" : "F";
        echo curl_multi_setopt($mh, CURLMOPT_MAX_TOTAL_CONNECTIONS, 2) ? "T" : "F";
        echo "\n";
        try {
            curl_multi_setopt($mh, 999999, 1);
            echo "no-throw\n";
        } catch (ValueError $e) {
            echo "ValueError\n";
        }
        "#,
    );
    assert_eq!(out, "TTT\nValueError\n");
}

/// `CURLMOPT_PUSHFUNCTION` IS A SUPPORTED OPTION. The bridge installs one push trampoline
/// per multi handle and reads the callable off each attached easy handle's push slot, so
/// `curl_multi_setopt()` must accept a callable and answer `true` — an inert `false` plus
/// an "unsupported" warning was the pre-push contract this fixture pins the end of.
#[test]
fn multi_setopt_pushfunction_installs_the_callable() {
    if skip_without_curl_native("multi_setopt_pushfunction_installs_the_callable") {
        return;
    }
    let output = compile_and_run_capture(
        r#"<?php
        $mh = curl_multi_init();
        echo curl_multi_setopt($mh, CURLMOPT_PUSHFUNCTION, function () { return 0; }) ? "T" : "F", "\n";
        "#,
    );
    assert_eq!(output.stdout, "T\n");
    assert!(
        !output.stderr.contains("is not supported by this build"),
        "the push option must not report itself unsupported; stderr was: {}",
        output.stderr
    );
}

/// PUNCH-LIST ITEM 7: `curl_multi_setopt()` CLASSIFIES THE OPTION BEFORE IT TYPE-CHECKS
/// THE VALUE, the order php-src uses (one `switch (option)`). A closure on
/// `CURLMOPT_PUSHFUNCTION` is now a real installation, and a number that is not a multi
/// option at all is php-src's `ValueError` — measured on PHP 8.4.20:
/// `curl_multi_setopt($mh, 999999, function () {})` raises `ValueError`.
#[test]
fn multi_setopt_classifies_the_option_before_type_checking_the_value() {
    if skip_without_curl_native("multi_setopt_classifies_the_option_before_type_checking_the_value")
    {
        return;
    }
    let output = compile_and_run_capture(
        r#"<?php
        $mh = curl_multi_init();
        try {
            echo curl_multi_setopt($mh, CURLMOPT_PUSHFUNCTION, function () { return 0; }) ? "T" : "F", "\n";
        } catch (TypeError $e) {
            echo "TypeError: ", $e->getMessage(), "\n";
        }
        try {
            curl_multi_setopt($mh, 999999, function () { return 0; });
            echo "no-throw\n";
        } catch (ValueError $e) {
            echo "ValueError\n";
        } catch (TypeError $e) {
            echo "TypeError\n";
        }
        // A non-scalar on a REAL carryable option is still a TypeError, unchanged.
        try {
            curl_multi_setopt($mh, CURLMOPT_MAXCONNECTS, [1]);
            echo "no-throw\n";
        } catch (TypeError $e) {
            echo "TypeError\n";
        }
        // A value that is not a callable is php-src's callback TypeError.
        try {
            curl_multi_setopt($mh, CURLMOPT_PUSHFUNCTION, "no_such_push_function");
            echo "no-throw\n";
        } catch (TypeError $e) {
            echo "callback-TypeError\n";
        }
        "#,
    );
    assert_eq!(output.stdout, "T\nValueError\nTypeError\ncallback-TypeError\n");
    assert!(
        !output.stderr.contains("is not supported by this build"),
        "no option here is unsupported; stderr was: {}",
        output.stderr
    );
}

/// A `mixed`-typed INTEGER OPERAND MUST REACH LIBCURL AS AN INTEGER. `curl_setopt()`'s
/// long setter used to load its operand as a plain register, so a value the checker had
/// widened to `mixed` arrived at the bridge as the ADDRESS of its box: libcurl answered
/// `CURLE_OK` for a wild option value and applied nothing. `CURLOPT_PROTOCOLS` makes that
/// observable without a network — a protocol mask that excludes FILE must make a
/// `file://` transfer fail with `CURLE_UNSUPPORTED_PROTOCOL`.
#[test]
fn mixed_long_option_operands_reach_libcurl_as_integers() {
    if skip_without_curl_native("mixed_long_option_operands_reach_libcurl_as_integers") {
        return;
    }
    let out = compile_and_run(
        r#"<?php
        function widen(mixed $value): mixed {
            return $value;
        }
        $ch = curl_init();
        echo curl_setopt($ch, CURLOPT_PROTOCOLS, widen(CURLPROTO_HTTP)) ? "T" : "F";
        echo curl_setopt($ch, CURLOPT_URL, "file://" . __FILE__) ? "T" : "F";
        echo "\n";
        var_dump(curl_exec($ch));
        echo curl_errno($ch), "\n";
        "#,
    );
    assert_eq!(out, "TT\nbool(false)\n1\n");
}

/// THE DRIFT RATCHET FOR `curl_multi_setopt()`'s PRELUDE-SIDE OPTION TABLE. The prelude
/// classifies the option before it type-checks the value (the fixture above), which means
/// it carries its own copy of the frozen `CURLMOPT_*` numbers next to `multi_option_kind`'s
/// (`crates/elephc-curl/src/multi.rs`). Those two must move together: if the frozen surface
/// grows a `CURLMOPT_*` and only the bridge learns it, the crate's own
/// `multi_option_table_matches_the_frozen_surface` ratchet stays green while PHP code gets
/// a `ValueError` for a perfectly valid option — a hard, wrong failure with the bridge
/// never consulted.
///
/// THE OPTION LIST IS READ FROM THE FROZEN SURFACE AT TEST TIME, not hand-copied, so a new
/// `CURLMOPT_*` constant enters this fixture the moment it is registered and fails here
/// until the prelude classifies it too. The asserted property is only apply-or-refuse
/// (`true`/`false`, warning allowed) versus `ValueError` — it says nothing about WHICH of
/// the two an option gets, so it does not duplicate the fixtures above.
#[test]
fn every_registered_multi_option_is_classified_by_the_prelude() {
    if skip_without_curl_native("every_registered_multi_option_is_classified_by_the_prelude") {
        return;
    }
    let surface = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/docs/curl_surface.json"),
    )
    .expect("the frozen curl surface must be readable");
    let surface: serde_json::Value =
        serde_json::from_slice(&surface).expect("the frozen curl surface must be valid JSON");
    let mut names: Vec<&str> = surface["constants"]
        .as_object()
        .expect("constants must be an object")
        .keys()
        .filter(|name| name.starts_with("CURLMOPT_"))
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    assert!(!names.is_empty(), "the frozen surface must register CURLMOPT_* constants");
    let entries = names
        .iter()
        .map(|name| format!("            \"{name}\" => {name},\n"))
        .collect::<String>();

    let output = compile_and_run_capture(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $options = [
{entries}        ];
        echo count($options), "\n";
        foreach ($options as $name => $option) {{
            try {{
                curl_multi_setopt($mh, $option, 1);
            }} catch (ValueError $e) {{
                echo "VALUEERROR ", $name, "\n";
            }} catch (TypeError $e) {{
                echo "TYPEERROR ", $name, "\n";
            }}
        }}
        echo "classified\n";
        "#
    ));
    assert_eq!(
        output.stdout,
        format!("{}\nTYPEERROR CURLMOPT_PUSHFUNCTION\nclassified\n", names.len()),
        "every frozen CURLMOPT_* must be classified by the prelude, never rejected as \
         'not a valid cURL multi option': the prelude's table (src/curl_prelude.rs, \
         curl_multi_setopt) has drifted from multi_option_kind's. The callback option is \
         classified by validating its (here invalid) value, hence the TypeError."
    );
}

/// A multi handle stays usable after closing and detaching its current easy handles.
#[test]
fn multi_init_returns_an_object_and_close_detaches_easy_handles() {
    if skip_without_curl_native("multi_init_returns_an_object_and_close_detaches_easy_handles") {
        return;
    }
    let out = compile_and_run(
        r#"<?php
        $mh = curl_multi_init();
        echo get_class($mh), "\n";
        echo ($mh instanceof CurlMultiHandle) ? "yes\n" : "no\n";
        $easy = curl_init();
        curl_multi_add_handle($mh, $easy);
        echo count(curl_multi_get_handles($mh)), "|";
        echo curl_multi_add_handle($mh, $easy), "|";
        curl_multi_close($mh);
        echo curl_multi_errno($mh), "|";
        echo count(curl_multi_get_handles($mh)), "|";
        echo curl_multi_add_handle($mh, $easy), "|";
        echo count(curl_multi_get_handles($mh)), "\n";
        "#,
    );
    assert_eq!(out, "CurlMultiHandle\nyes\n1|7|7|0|0|1\n");
}

/// A multi handle is an OBJECT in PHP 8, so it must consume no `fopen()`-visible resource
/// id — the kind-7 exclusion in `__rt_mixed_from_value`. A shifted id here would silently
/// renumber every stream in a curl-using program.
#[test]
fn multi_handle_does_not_consume_a_resource_id() {
    if skip_without_curl_native("multi_handle_does_not_consume_a_resource_id") {
        return;
    }
    let out = compile_and_run(
        r#"<?php
        $before = fopen("php://memory", "r+");
        $mh = curl_multi_init();
        $ch = curl_init();
        $after = fopen("php://memory", "r+");
        echo (int) $after - (int) $before, "\n";
        "#,
    );
    assert_eq!(out, "1\n");
}

/// A multi handle whose transfers ran is freed exactly once at teardown, together with
/// every easy handle it drove: the kind-7 destructor is the only release path, exactly as
/// kind 6 is for `CurlHandle`.
#[test]
fn multi_handles_are_freed_exactly_once() {
    if skip_without_curl_native("multi_handles_are_freed_exactly_once") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url_a = server.url("/a");
    let url_b = server.url("/b");
    let output = compile_and_run_with_gc_stats(&format!(
        r#"<?php
        function fetch_pair(): string {{
            $mh = curl_multi_init();
            $a = curl_init("{url_a}");
            curl_setopt($a, CURLOPT_RETURNTRANSFER, true);
            $b = curl_init("{url_b}");
            curl_setopt($b, CURLOPT_RETURNTRANSFER, true);
            curl_multi_add_handle($mh, $a);
            curl_multi_add_handle($mh, $b);
            $running = 0;
            do {{
                curl_multi_exec($mh, $running);
                if ($running > 0) {{
                    curl_multi_select($mh, 1.0);
                }}
            }} while ($running > 0);
            $body = curl_multi_getcontent($a) . curl_multi_getcontent($b);
            curl_multi_remove_handle($mh, $a);
            unset($mh);
            unset($a);
            unset($b);
            return $body;
        }}
        echo fetch_pair(), fetch_pair(), "\n";
        "#
    ));
    assert_eq!(output.stdout, "body-abody-bbody-abody-b\n");
    let (allocs, frees) = parse_gc_stats(&output.stderr);
    assert_eq!(allocs, frees, "multi teardown must be balanced");
}

/// THE DRAIN LOOP WITH THE OPTIONAL ARGUMENT OMITTED, under `--gc-stats`, across several
/// complete multi runs: `curl_multi_info_read($mh)` called until it answers `false`, with no
/// `$queued_messages` variable at all.
///
/// This is the shape that made the caller-side cell for an omitted optional by-reference
/// argument worth fixing: it used to leak one 16-byte block per call, which a long-running
/// program repeats forever. The balance assertion here is the curl-facing half of
/// `runtime_gc::omitted_by_ref_default_args`, which pins the same property with no curl
/// involved.
///
/// The loop is written in the `while (true) { … break; }` form rather than php.net's
/// `while ($info = curl_multi_info_read($mh))` because ASSIGNMENT-IN-A-LOOP-CONDITION leaks
/// the assigned value on every iteration in this compiler — a separate, pre-existing defect
/// with nothing to do with by-reference arguments (measured curl-free: a plain
/// `while ($x = f())` over an array-returning `f()` leaks one array per iteration).
/// `multi_info_read_php_documented_loop_shape` below covers that spelling's BEHAVIOUR.
#[test]
fn multi_info_read_drain_loop_is_heap_balanced() {
    if skip_without_curl_native("multi_info_read_drain_loop_is_heap_balanced") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url_a = server.url("/a");
    let url_b = server.url("/b");
    let output = compile_and_run_with_gc_stats(&format!(
        r#"<?php
        function drain(): int {{
            $mh = curl_multi_init();
            $a = curl_init("{url_a}");
            curl_setopt($a, CURLOPT_RETURNTRANSFER, true);
            $b = curl_init("{url_b}");
            curl_setopt($b, CURLOPT_RETURNTRANSFER, true);
            curl_multi_add_handle($mh, $a);
            curl_multi_add_handle($mh, $b);
            $running = 0;
            do {{
                curl_multi_exec($mh, $running);
                if ($running > 0) {{
                    curl_multi_select($mh, 1.0);
                }}
            }} while ($running > 0);
            $done = 0;
            while (true) {{
                $info = curl_multi_info_read($mh);
                if ($info === false) {{
                    break;
                }}
                if ($info['result'] === CURLE_OK) {{
                    $done++;
                }}
            }}
            return $done;
        }}
        echo drain(), drain(), drain(), "\n";
        "#
    ));
    assert_eq!(output.stdout, "222\n");
    let (allocs, frees) = parse_gc_stats(&output.stderr);
    assert_eq!(
        allocs, frees,
        "the drain loop with the optional by-reference argument omitted must not leak: {}",
        output.stderr
    );
}

/// php.net's own spelling of the drain loop — `while ($info = curl_multi_info_read($mh))` —
/// produces the right ANSWERS: two completed transfers, each naming the handle it belongs to,
/// and the loop terminates on the `false` that ends the queue.
///
/// Balance is asserted by `multi_info_read_drain_loop_is_heap_balanced` on the equivalent
/// `while (true)` form instead, because assignment-in-a-loop-condition leaks the assigned
/// value in this compiler regardless of what produced it (see that fixture's comment).
#[test]
fn multi_info_read_php_documented_loop_shape() {
    if skip_without_curl_native("multi_info_read_php_documented_loop_shape") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url_a = server.url("/a");
    let url_b = server.url("/b");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $a = curl_init("{url_a}");
        curl_setopt($a, CURLOPT_RETURNTRANSFER, true);
        $b = curl_init("{url_b}");
        curl_setopt($b, CURLOPT_RETURNTRANSFER, true);
        curl_multi_add_handle($mh, $a);
        curl_multi_add_handle($mh, $b);
        $running = 0;
        do {{
            curl_multi_exec($mh, $running);
            if ($running > 0) {{
                curl_multi_select($mh, 1.0);
            }}
        }} while ($running > 0);
        $seen = "";
        while ($info = curl_multi_info_read($mh)) {{
            $seen .= $info['result'] === CURLE_OK ? "0" : "E";
            $seen .= $info['handle'] === $a ? "A" : ($info['handle'] === $b ? "B" : "?");
        }}
        echo $seen, "\n";
        "#
    ));
    assert!(
        out == "0A0B\n" || out == "0B0A\n",
        "both transfers must be reported, each naming its own handle; got {out:?}"
    );
}

/// php-src's push-callback TypeError names argument #3, the `$value` parameter.
#[test]
fn multi_setopt_push_callback_error_names_argument_three() {
    if skip_without_curl_native("multi_setopt_push_callback_error_names_argument_three") {
        return;
    }
    let out = compile_and_run(
        r#"<?php
        $mh = curl_multi_init();
        try {
            curl_multi_setopt($mh, CURLMOPT_PUSHFUNCTION, "undefined");
        } catch (TypeError $e) {
            echo $e->getMessage(), "\n";
        }
        "#,
    );
    assert_eq!(
        out,
        "curl_multi_setopt(): Argument #3 ($value) must be a valid callback for option CURLMOPT_PUSHFUNCTION, function \"undefined\" not found or invalid function name\n"
    );
}

/// The canonical `curl_multi_info_read()` loop feeds `$info['handle']` to
/// `curl_getinfo()`; the handle's mixed-array slot must reach the typed builtin.
#[test]
fn multi_info_handle_feeds_curl_getinfo() {
    if skip_without_curl_native("multi_info_handle_feeds_curl_getinfo") {
        return;
    }
    let server = LocalHttpServer::spawn_hello();
    let url = server.url("/hello");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $ch = curl_init("{url}");
        curl_setopt($ch, CURLOPT_RETURNTRANSFER, true);
        curl_multi_add_handle($mh, $ch);
        do {{
            $code = curl_multi_exec($mh, $still);
            if ($still > 0) {{
                curl_multi_select($mh, 1.0);
            }}
        }} while ($still > 0 && $code === CURLM_OK);
        $info = curl_multi_info_read($mh);
        echo is_array($info) ? curl_getinfo($info['handle'], CURLINFO_HTTP_CODE) : 0;
        "#,
    ));
    assert_eq!(out, "200");
}

/// End-to-end HTTP/2 server push over a loopback prior-knowledge connection.
///
/// This is the CI-covered counterpart of the ignored HTTPS fixture below: the local
/// `LocalH2PushServer` answers the parent request with a `PUSH_PROMISE` for `pushed response`,
/// so `CURLMOPT_PUSHFUNCTION`, the bridge trampoline, the pushed-handle teardown, and the
/// prelude's parked `CurlHandle` all run in the ordinary curl shard.
#[test]
fn curl_pushfunction_accepts_loopback_h2_push() {
    if skip_without_curl_native("curl_pushfunction_accepts_loopback_h2_push") {
        return;
    }
    let server = LocalH2PushServer::spawn();
    let url = server.url("/serverpush");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $pushes = 0;
        $callback = function (CurlHandle $parent, CurlHandle $pushed, array $headers) use (&$pushes): int {{
            $pushes = $pushes + 1;
            return CURL_PUSH_OK;
        }};
        curl_multi_setopt($mh, CURLMOPT_PUSHFUNCTION, $callback);
        $ch = curl_init("{url}");
        curl_setopt($ch, CURLOPT_HTTP_VERSION, CURL_HTTP_VERSION_2_PRIOR_KNOWLEDGE);
        curl_setopt($ch, CURLOPT_RETURNTRANSFER, true);
        curl_multi_add_handle($mh, $ch);
        $bodies = [];
        $iterations = 0;
        do {{
            $status = curl_multi_exec($mh, $active);
            do {{
                $info = curl_multi_info_read($mh);
                if ($info !== false && $info['msg'] == CURLMSG_DONE) {{
                    $handle = $info['handle'];
                    if ($handle !== null) {{
                        $bodies[] = curl_multi_getcontent($handle);
                        curl_multi_remove_handle($mh, $handle);
                    }}
                }}
            }} while ($info);
            if ($active > 0) {{
                curl_multi_select($mh, 0.1);
            }}
            $iterations = $iterations + 1;
        }} while ($active > 0 && $iterations < 500);
        sort($bodies);
        echo $pushes, "|", count($bodies), "|";
        echo $bodies[0] ?? "none", "|", $bodies[1] ?? "none", "\n";
        "#,
    ));
    assert_eq!(out, "1|2|main response|pushed response
");
}

/// Without `CURLMOPT_PUSHFUNCTION`, libcurl must not accept the server's offer. The parent
/// transfer still completes and no pushed handle reaches `curl_multi_info_read()`.
#[test]
fn curl_multi_without_push_callback_ignores_loopback_h2_push() {
    if skip_without_curl_native("curl_multi_without_push_callback_ignores_loopback_h2_push") {
        return;
    }
    let server = LocalH2PushServer::spawn();
    let url = server.url("/serverpush");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $ch = curl_init("{url}");
        curl_setopt($ch, CURLOPT_HTTP_VERSION, CURL_HTTP_VERSION_2_PRIOR_KNOWLEDGE);
        curl_setopt($ch, CURLOPT_RETURNTRANSFER, true);
        curl_multi_add_handle($mh, $ch);
        $bodies = [];
        $iterations = 0;
        do {{
            $status = curl_multi_exec($mh, $active);
            do {{
                $info = curl_multi_info_read($mh);
                if ($info !== false && $info['msg'] == CURLMSG_DONE) {{
                    $handle = $info['handle'];
                    if ($handle !== null) {{
                        $bodies[] = curl_multi_getcontent($handle);
                        curl_multi_remove_handle($mh, $handle);
                    }}
                }}
            }} while ($info);
            if ($active > 0) {{
                curl_multi_select($mh, 0.1);
            }}
            $iterations = $iterations + 1;
        }} while ($active > 0 && $iterations < 500);
        echo count($bodies), "|", $bodies[0] ?? "none", "\n";
        "#,
    ));
    assert_eq!(out, "1|main response
");
}

/// Detaching an easy handle drops the push binding it inherited from the multi, matching
/// php-src's `_php_curl_cleanup_handle()`. A stale binding would route a later push on a
/// different multi through the old callable.
#[test]
fn curl_multi_remove_handle_clears_the_easy_push_binding() {
    if skip_without_curl_native("curl_multi_remove_handle_clears_the_easy_push_binding") {
        return;
    }
    let out = compile_and_run(
        r#"<?php
        $mh = curl_multi_init();
        $ch = curl_init();
        $pushes = 0;
        $callback = function (CurlHandle $parent, CurlHandle $pushed, array $headers) use (&$pushes): int {
            $pushes = $pushes + 1;
            return CURL_PUSH_OK;
        };
        curl_multi_setopt($mh, CURLMOPT_PUSHFUNCTION, $callback);
        echo curl_multi_add_handle($mh, $ch), "\n";
        echo $ch->__elephc_push_user === null ? "missing\n" : "bound\n";
        echo curl_multi_remove_handle($mh, $ch), "\n";
        echo $ch->__elephc_push_user === null ? "cleared\n" : "stale\n";
        "#,
    );
    assert_eq!(out, "0\nbound\n0\ncleared\n");
}

/// php-src normalizes every non-DENY answer to CURL_PUSH_OK, including
/// `CURL_PUSH_ERROROUT` (2). The bridge does the same, and the prelude must park the pushed
/// handle for that answer too; otherwise the PHP object dies while libcurl still owns the
/// native handle.
#[test]
fn curl_pushfunction_treats_errorout_as_accepted() {
    if skip_without_curl_native("curl_pushfunction_treats_errorout_as_accepted") {
        return;
    }
    let server = LocalH2PushServer::spawn();
    let url = server.url("/serverpush");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $pushes = 0;
        $callback = function (CurlHandle $parent, CurlHandle $pushed, array $headers) use (&$pushes): int {{
            $pushes = $pushes + 1;
            // libcurl's CURL_PUSH_ERROROUT value; PHP 8.5 exposes no constant for it.
            return 2;
        }};
        curl_multi_setopt($mh, CURLMOPT_PUSHFUNCTION, $callback);
        $ch = curl_init("{url}");
        curl_setopt($ch, CURLOPT_HTTP_VERSION, CURL_HTTP_VERSION_2_PRIOR_KNOWLEDGE);
        curl_setopt($ch, CURLOPT_RETURNTRANSFER, true);
        curl_multi_add_handle($mh, $ch);
        $bodies = [];
        $iterations = 0;
        do {{
            $status = curl_multi_exec($mh, $active);
            do {{
                $info = curl_multi_info_read($mh);
                if ($info !== false && $info['msg'] == CURLMSG_DONE) {{
                    $handle = $info['handle'];
                    if ($handle !== null) {{
                        $bodies[] = curl_multi_getcontent($handle);
                        curl_multi_remove_handle($mh, $handle);
                    }}
                }}
            }} while ($info);
            if ($active > 0) {{
                curl_multi_select($mh, 0.1);
            }}
            $iterations = $iterations + 1;
        }} while ($active > 0 && $iterations < 500);
        sort($bodies);
        echo $pushes, "|", count($bodies), "|";
        echo $bodies[0] ?? "none", "|", $bodies[1] ?? "none", "\n";
        "#,
    ));
    assert_eq!(out, "1|2|main response|pushed response
");
}

/// A denied loopback push destroys libcurl's offered handle and leaves only the parent.
#[test]
fn curl_pushfunction_denies_loopback_h2_push() {
    if skip_without_curl_native("curl_pushfunction_denies_loopback_h2_push") {
        return;
    }
    let server = LocalH2PushServer::spawn();
    let url = server.url("/serverpush");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $pushes = 0;
        $callback = function (CurlHandle $parent, CurlHandle $pushed, array $headers) use (&$pushes): int {{
            $pushes = $pushes + 1;
            return CURL_PUSH_DENY;
        }};
        curl_multi_setopt($mh, CURLMOPT_PUSHFUNCTION, $callback);
        $ch = curl_init("{url}");
        curl_setopt($ch, CURLOPT_HTTP_VERSION, CURL_HTTP_VERSION_2_PRIOR_KNOWLEDGE);
        curl_setopt($ch, CURLOPT_RETURNTRANSFER, true);
        curl_multi_add_handle($mh, $ch);
        $bodies = [];
        $iterations = 0;
        do {{
            $status = curl_multi_exec($mh, $active);
            do {{
                $info = curl_multi_info_read($mh);
                if ($info !== false && $info['msg'] == CURLMSG_DONE) {{
                    $handle = $info['handle'];
                    if ($handle !== null) {{
                        $bodies[] = curl_multi_getcontent($handle);
                        curl_multi_remove_handle($mh, $handle);
                    }}
                }}
            }} while ($info);
            if ($active > 0) {{
                curl_multi_select($mh, 0.1);
            }}
            $iterations = $iterations + 1;
        }} while ($active > 0 && $iterations < 500);
        echo $pushes, "|", count($bodies), "|", $bodies[0] ?? "none", "\n";
        "#,
    ));
    assert_eq!(out, "1|1|main response
");
}

/// End-to-end HTTP/2 server push. Ignored by default because it needs a real HTTPS/2
/// server serving `/serverpush` with a PUSH_PROMISE for `/serverpush/pushed`; run it with
/// `ELEPHC_CURL_PUSH_URL=https://localhost:8443/serverpush cargo test --test
/// codegen_tests_ext curl_pushfunction_accepts_a_real_http2_push -- --ignored`.
#[test]
#[ignore = "requires an HTTP/2 server with /serverpush and /serverpush/pushed"]
fn curl_pushfunction_accepts_a_real_http2_push() {
    let url = std::env::var("ELEPHC_CURL_PUSH_URL")
        .expect("set ELEPHC_CURL_PUSH_URL to the HTTPS/2 /serverpush URL");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $pushes = 0;
        $callback = function (CurlHandle $parent, CurlHandle $pushed, array $headers) use (&$pushes): int {{
            $pushes = $pushes + 1;
            return CURL_PUSH_OK;
        }};
        curl_multi_setopt($mh, CURLMOPT_PIPELINING, CURLPIPE_MULTIPLEX);
        curl_multi_setopt($mh, CURLMOPT_PUSHFUNCTION, $callback);
        $ch = curl_init("{url}");
        curl_setopt($ch, CURLOPT_HTTP_VERSION, CURL_HTTP_VERSION_2_0);
        curl_setopt($ch, CURLOPT_RETURNTRANSFER, true);
        curl_setopt($ch, CURLOPT_SSL_VERIFYPEER, false);
        curl_setopt($ch, CURLOPT_SSL_VERIFYHOST, 0);
        curl_multi_add_handle($mh, $ch);
        $bodies = [];
        do {{
            $status = curl_multi_exec($mh, $active);
            do {{
                $info = curl_multi_info_read($mh);
                if ($info !== false && $info['msg'] == CURLMSG_DONE) {{
                    $handle = $info['handle'];
                    if ($handle !== null) {{
                        $bodies[] = curl_multi_getcontent($handle);
                        curl_multi_remove_handle($mh, $handle);
                    }}
                }}
            }} while ($info);
        }} while (count($bodies) !== 2);
        sort($bodies);
        echo $pushes > 0 ? "push\n" : "no-push\n";
        echo $bodies[0], "\n", $bodies[1], "\n";
        "#,
    ));
    assert!(out.contains("push\n"), "{out}");
    assert!(out.contains("main response"), "{out}");
    assert!(out.contains("pushed response"), "{out}");
}

/// End-to-end denial of an HTTP/2 push: the callback returns `CURL_PUSH_DENY`, libcurl
/// destroys the offered handle, and only the parent response reaches the application.
#[test]
#[ignore = "requires an HTTP/2 server with /serverpush and /serverpush/pushed"]
fn curl_pushfunction_denies_a_real_http2_push() {
    let url = std::env::var("ELEPHC_CURL_PUSH_URL")
        .expect("set ELEPHC_CURL_PUSH_URL to the HTTPS/2 /serverpush URL");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $pushes = 0;
        $callback = function (CurlHandle $parent, CurlHandle $pushed, array $headers) use (&$pushes): int {{
            $pushes = $pushes + 1;
            return CURL_PUSH_DENY;
        }};
        curl_multi_setopt($mh, CURLMOPT_PIPELINING, CURLPIPE_MULTIPLEX);
        curl_multi_setopt($mh, CURLMOPT_PUSHFUNCTION, $callback);
        $ch = curl_init("{url}");
        curl_setopt($ch, CURLOPT_HTTP_VERSION, CURL_HTTP_VERSION_2_0);
        curl_setopt($ch, CURLOPT_RETURNTRANSFER, true);
        curl_setopt($ch, CURLOPT_SSL_VERIFYPEER, false);
        curl_setopt($ch, CURLOPT_SSL_VERIFYHOST, 0);
        curl_multi_add_handle($mh, $ch);
        $bodies = [];
        do {{
            $status = curl_multi_exec($mh, $active);
            do {{
                $info = curl_multi_info_read($mh);
                if ($info !== false && $info['msg'] == CURLMSG_DONE) {{
                    $handle = $info['handle'];
                    if ($handle !== null) {{
                        $bodies[] = curl_multi_getcontent($handle);
                        curl_multi_remove_handle($mh, $handle);
                    }}
                }}
            }} while ($info);
        }} while ($active > 0);
        echo count($bodies), ":", $bodies[0] ?? "none", ":", $pushes;
        "#,
    ));
    assert_eq!(out, "1:main response:1");
}

/// The pushed transfer re-binds the parent's user DEBUGFUNCTION to the pushed object and
/// receives libcurl's outgoing-header debug event (`type == 2`).
#[test]
#[ignore = "requires an HTTP/2 server with /serverpush and /serverpush/pushed"]
fn curl_pushfunction_rebinds_debug_callback() {
    let url = std::env::var("ELEPHC_CURL_PUSH_URL")
        .expect("set ELEPHC_CURL_PUSH_URL to the HTTPS/2 /serverpush URL");
    let out = compile_and_run(&format!(
        r#"<?php
        $mh = curl_multi_init();
        $state = ["pushed" => null, "types" => [], "all" => 0, "same" => 0];
        $push = function (CurlHandle $parent, CurlHandle $pushed, array $headers) use (&$state): int {{
            $state["pushed"] = $pushed;
            return CURL_PUSH_OK;
        }};
        $debug = function (CurlHandle $ch, int $type, string $data) use (&$state): int {{
            $state["all"] = $state["all"] + 1;
            $pushed = $state["pushed"] ?? null;
            if ($pushed instanceof CurlHandle && $ch === $pushed) {{
                $state["same"] = $state["same"] + 1;
                $state["types"][] = $type;
            }}
            return 0;
        }};
        curl_multi_setopt($mh, CURLMOPT_PIPELINING, CURLPIPE_MULTIPLEX);
        curl_multi_setopt($mh, CURLMOPT_PUSHFUNCTION, $push);
        $ch = curl_init("{url}");
        curl_setopt($ch, CURLOPT_HTTP_VERSION, CURL_HTTP_VERSION_2_0);
        curl_setopt($ch, CURLOPT_RETURNTRANSFER, true);
        curl_setopt($ch, CURLOPT_SSL_VERIFYPEER, false);
        curl_setopt($ch, CURLOPT_SSL_VERIFYHOST, 0);
        curl_setopt($ch, CURLOPT_VERBOSE, true);
        curl_setopt($ch, CURLOPT_DEBUGFUNCTION, $debug);
        curl_multi_add_handle($mh, $ch);
        $bodies = [];
        do {{
            $status = curl_multi_exec($mh, $active);
            do {{
                $info = curl_multi_info_read($mh);
                if ($info !== false && $info['msg'] == CURLMSG_DONE) {{
                    $handle = $info['handle'];
                    if ($handle !== null) {{
                        $bodies[] = curl_multi_getcontent($handle);
                        curl_multi_remove_handle($mh, $handle);
                    }}
                }}
            }} while ($info);
        }} while (count($bodies) !== 2);
        echo $state["same"] > 0 ? "pushed-debug" : "no-pushed-debug";
        "#,
    ));
    assert_eq!(out, "pushed-debug");
}
