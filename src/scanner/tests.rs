//! Purpose:
//! Integration and regression tests for the capability scanner: the catalog sweep's
//! need/no-need decisions over synthetic programs, and the report renderers' text and
//! JSON shapes against hand-built outcomes.
//!
//! Called from:
//! - `cargo test` through the crate's test harness (`cargo test scanner::`).
//!
//! Key details:
//! - Sweep tests parse source in-process (tokenize + parse) and assert on findings that
//!   name managed packages, so the contract-requirement table cannot silently drift:
//!   every finding here is one `build` itself would end in a failed link or a refused
//!   prelude if the prerequisite were missing.
//! - Renderer tests build [`Outcome`] values by hand, so the text layout is pinned
//!   byte-exactly without running the pipeline.

use super::{filter_declared_packages, report, sweep, FailOn, Finding, Outcome, Remediation, Tier};
use crate::parser::ast::Stmt;
use crate::span::Span;

/// Parses source the way the sweep sees it: tokenize then parse.
fn parse(source: &str) -> Vec<Stmt> {
    let tokens = crate::lexer::tokenize(source).expect("test source must tokenize");
    crate::parser::parse(&tokens).expect("test source must parse")
}

/// An [`AutoloadedPreludes`] value with no autoloaded group, for sweep tests.
fn no_autoload() -> crate::autoload::prelude_probe::AutoloadedPreludes {
    crate::autoload::prelude_probe::AutoloadedPreludes {
        groups: std::collections::HashSet::new(),
        functions: Default::default(),
    }
}

/// The sorted package remedies of the findings, as `(symbol, packages)` pairs.
fn package_findings(program: &[Stmt], autoloaded: &crate::autoload::prelude_probe::AutoloadedPreludes) -> Vec<(String, Vec<String>)> {
    let mut items: Vec<(String, Vec<String>)> = sweep::sweep(program, autoloaded)
        .into_iter()
        .map(|finding| {
            match finding.remediation {
                Remediation::Package { packages, .. } => {
                    (finding.symbol.clone(), packages.iter().map(|p| p.to_string()).collect())
                }
                Remediation::Flag { flag } => (finding.symbol.clone(), vec![flag]),
                Remediation::Manual { .. } => (finding.symbol.clone(), Vec::new()),
            }
        })
        .collect();
    items.sort();
    items
}

/// The one-line rendered symbol + message pairs of the Stub-tier findings.
fn stub_findings(program: &[Stmt]) -> Vec<String> {
    sweep::sweep(program, &no_autoload())
        .into_iter()
        .filter(|finding| finding.tier == Tier::Stub)
        .map(|finding| format!("{}: {}", finding.symbol, finding.message))
        .collect()
}

/// A direct `curl_init()` call names the curl bridge's managed package need. An
/// iconv call has no managed package and is therefore never a finding.
#[test]
fn sweep_reports_curl_call_as_native_package_need() {
    let program = parse("<?php $ch = curl_init('https://example.com');\n");
    let findings = package_findings(&program, &no_autoload());
    assert!(!findings.is_empty(), "curl_init must name the managed curl package");
    assert!(findings.iter().any(|(_, packages)| packages.contains(&"curl".to_string())));

    let iconv = parse("<?php $x = iconv_mime_encode('Header', 'v');\n");
    assert!(package_findings(&iconv, &no_autoload()).is_empty(), "iconv needs no managed package");
}

/// The sweep covers the zip, pgsql and sodium surfaces the autoload probe knows about.
#[test]
fn sweep_reports_zip_pgsql_and_sodium_packages() {
    let zip = parse("<?php $z = new ZipArchive();\n");
    let zip_findings = package_findings(&zip, &no_autoload());
    assert!(
        zip_findings.iter().any(|(_, packages)| packages.contains(&"libzip".to_string())),
        "ZipArchive must name the managed libzip package: {zip_findings:?}"
    );

    let pgsql = parse("<?php pg_connect('host=localhost');\n");
    let pgsql_findings = package_findings(&pgsql, &no_autoload());
    assert!(
        pgsql_findings.iter().any(|(_, packages)| packages.contains(&"libpq".to_string())),
        "pg_connect must name the managed libpq package: {pgsql_findings:?}"
    );

    let sodium = parse("<?php sodium_crypto_secretbox('m', 'n', 'k');\n");
    let sodium_findings = package_findings(&sodium, &no_autoload());
    assert!(
        sodium_findings.iter().any(|(_, packages)| packages.contains(&"libsodium".to_string())),
        "sodium_* must name the managed libsodium package: {sodium_findings:?}"
    );
}

/// A vendor-only regex use still needs the managed PCRE2 package, even though `regex`
/// is a runtime capability rather than a bridge.
#[test]
fn sweep_reports_vendor_only_pcre2() {
    let autoloaded = crate::autoload::prelude_probe::AutoloadedPreludes {
        groups: ["pcre"].into_iter().collect(),
        functions: Default::default(),
    };
    let program = parse("<?php echo 1;\n");
    let findings = package_findings(&program, &autoloaded);
    assert!(
        findings.iter().any(|(_, packages)| packages.contains(&"pcre2".to_string())),
        "vendor pcre must name pcre2: {findings:?}"
    );
}

/// Curl has no contract requirement bucket, so its site comes from the surface prefix:
/// the report must attribute the earliest curl_* call, not leave the finding site-less.
#[test]
fn sweep_attributes_the_earliest_curl_reference() {
    let program = parse("<?php\ncurl_exec($h);\ncurl_close($h);\n");
    let findings = sweep::sweep(&program, &no_autoload());
    let curl = findings
        .iter()
        .find(|finding| finding.remediation.flag() == Some("curl"))
        .expect("curl is required");
    let site = curl.site.expect("curl must carry a call-site span");
    assert_eq!(site.line, 2, "{curl:?}");
}

/// The audit gate: the manifest must stay identical to a fresh extraction of the
/// sources that carry the stubs — every column, messages included — so a prelude change
/// that adds or removes a thrown member fails here until the script regenerates the data.
/// The curl rows are re-derived from the prelude arms and the frozen surface, not copied
/// from the manifest.
#[test]
fn stub_manifest_matches_the_prelude_sources() {
    use std::collections::BTreeSet;
    type Row = (String, String, String, String);
    let image_source = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/image_prelude.rs"));
    let curl_source = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/curl_prelude.rs"));
    let surface_source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/scripts/docs/curl_surface.json"
    ));
    let manifest_source = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/scanner/stubs.txt"));

    let mut derived: BTreeSet<Row> = BTreeSet::new();
    let mut cursor = 0;
    while let Some(start) = image_source[cursor..].find("e_str(\"") {
        let start = cursor + start + "e_str(\"".len();
        let Some(end) = image_source[start..].find('"') else {
            break;
        };
        let message = &image_source[start..start + end];
        cursor = start + end;
        if !message.contains("is not supported in elephc") {
            continue;
        }
        let head = message.split(" (").next().expect("non-empty message");
        let head = head.split(' ').next().expect("non-empty head");
        if message.trim_start().starts_with("is not supported") {
            continue; // dynamic message: not a static stub
        }
        if let Some((class, method)) = head.split_once("::") {
            let method = method
                .strip_suffix("()")
                .unwrap_or_else(|| panic!("unparsed image stub phrase: {message:?}"));
            derived.insert((
                "method".to_string(),
                "image".to_string(),
                format!("{class}::{method}"),
                message.to_string(),
            ));
        } else if head.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !head.is_empty() {
            derived.insert((
                "class".to_string(),
                "image".to_string(),
                head.to_string(),
                message.to_string(),
            ));
        } else {
            panic!("unparsed image stub phrase: {message:?}");
        }
    }

    // Curl: the current prelude only has the generic `$applied === 0` branch, so this
    // extraction derives no rows today. N is resolved through the frozen surface table
    // when a per-option arm returns; the empty set is still pinned against the manifest.
    let surface: serde_json::Value =
        serde_json::from_str(surface_source).expect("curl surface JSON parses");
    let constants = surface["constants"]
        .as_object()
        .expect("curl surface carries constants");
    let lines: Vec<&str> = curl_source.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        if !line.contains("__elephc_curl_multi_setopt_unsupported_warning($option);") {
            continue;
        }
        // The bridge also reports `$applied === 0` generically (an option libcurl itself
        // refused): that site names no specific constant and is not a manifest row, so
        // only the explicitly guarded arms derive entries.
        let Some(guard) = lines[..index]
            .iter()
            .rev()
            .take(3)
            .find_map(|candidate| candidate.split("$option === ").nth(1))
        else {
            continue;
        };
        let number: i64 = guard
            .trim()
            .trim_end_matches(')')
            .trim_end_matches(" {")
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("unparsed curl option guard: {guard:?}"));
        let name = constants
            .iter()
            .find(|(_, value)| value.as_i64() == Some(number))
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| panic!("curl option {number} has no surface name"));
        derived.insert((
            "const".to_string(),
            "curl".to_string(),
            name.clone(),
            format!(
                "{name} is not supported by this build (curl_multi_setopt() answers false with an unsupported-option warning)"
            ),
        ));
    }

    let committed: BTreeSet<Row> = manifest_source
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let parts: Vec<&str> = line.split('\t').collect();
            let [kind, surface, identifier, message] = parts.as_slice() else {
                panic!("malformed manifest row {line:?}");
            };
            (
                kind.to_string(),
                surface.to_string(),
                identifier.to_string(),
                message.to_string(),
            )
        })
        .collect();
    assert_eq!(derived, committed, "the stub manifest drifted from the sources");
}

/// A user class method sharing a stub's name must not be attributed to the builtin when
/// the manifest class is never referenced (the class-qualified gate).
#[test]
fn stub_methods_require_their_manifest_class() {
    let program = parse(
        "<?php class Mine { public function distortImage(int $a, array $b, bool $c): bool { return true; } }\n$other = new Imagick(); $m = new Mine(); $m->distortImage(1, [], false);",
    );
    let findings = stub_findings(&program);
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a user method must not be reported as the builtin: {findings:?}"
    );
}

/// A builtin method stub is reported when the class and method are correlated on a
/// receiver; two independent names elsewhere are not enough.
#[test]
fn stub_methods_require_a_correlated_receiver_class() {
    let positive = parse(
        "<?php $img = new Imagick(); $img->distortImage(1, [], false);\n",
    );
    let findings = stub_findings(&positive);
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a real Imagick receiver must be reported: {findings:?}"
    );

    let false_positive = parse(
        "<?php $draw = new ImagickDraw(); $view = new stdClass(); $view->render();\n",
    );
    let findings = stub_findings(&false_positive);
    assert!(
        !findings.iter().any(|line| line.contains("ImagickDraw::render")),
        "ImagickDraw and render occur independently and must not be paired: {findings:?}"
    );
}

/// Receiver bindings are callable-local: a `new Imagick` in one function must not
/// attribute a method call in another function.
#[test]
fn stub_does_not_leak_receivers_between_functions() {
    let program = parse(
        "<?php function make_image() { $img = new Imagick(); return $img; } function transform($img) { $img->distortImage(1, [], false); }\n",
    );
    let findings = stub_findings(&program);
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "receiver bindings must not cross a function boundary: {findings:?}"
    );
}

/// A user class declared in a namespace is distinct from the global builtin stub class,
/// even when both spell the same short name.
#[test]
fn stub_does_not_match_namespaced_user_class() {
    let program = parse(
        "<?php namespace Foo; class Imagick { function distortImage($a, $b, $c) { return 1; } } $i = new Imagick(); $i->distortImage(1, [], false);\n",
    );
    let findings = stub_findings(&program);
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a namespaced user class must not match the global builtin stub: {findings:?}"
    );
}

/// A receiver assignment inside one conditional branch must not leak into a sibling branch.
#[test]
fn stub_does_not_leak_receivers_across_branches() {
    let program = parse(
        "<?php class Mine {} $i = new Mine(); if ($flag) { $i = new Imagick(); } else { $i->distortImage(1, [], false); }\n",
    );
    let findings = stub_findings(&program);
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "an assignment in the then branch must not attribute the else branch: {findings:?}"
    );
}

/// Loop writes replace a receiver binding: a `foreach` value variable must not keep a
/// stale `new Imagick` binding for the body.
#[test]
fn stub_does_not_keep_stale_receivers_across_loop_writes() {
    let program = parse(
        "<?php class Mine { function distortImage($a, $b, $c) { return 1; } } $i = new Imagick(); foreach ([new Mine()] as $i) { $i->distortImage(1, [], false); }\n",
    );
    let findings = stub_findings(&program);
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a foreach value variable replaces the stale binding: {findings:?}"
    );
}

/// Every literal foreach element reaches the loop body regardless of element order.
#[test]
fn stub_literal_foreach_scans_every_element_class_in_body() {
    for source in [
        "<?php class Mine { function distortImage($a, $b, $c) { return 1; } } foreach ([new Imagick(), new Mine()] as $i) { $i->distortImage(0, [], false); }\n",
        "<?php class Mine { function distortImage($a, $b, $c) { return 1; } } foreach ([new Mine(), new Imagick()] as $i) { $i->distortImage(0, [], false); }\n",
        "<?php class Mine { function distortImage($a, $b, $c) { return 1; } } $c = $argc > 1; foreach ([$c ? new Imagick() : new Mine()] as $i) { $i->distortImage(0, [], false); }\n",
    ] {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "every literal element class must reach body stub attribution: {source} -> {findings:?}"
        );
    }
    let supported = "<?php class Mine { function distortImage($a, $b, $c) { return 1; } } foreach ([new Mine(), new Mine()] as $i) { $i->distortImage(0, [], false); }\n";
    let findings = stub_findings(&parse(supported));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a homogeneous supported literal must stay inert: {findings:?}"
    );
}

/// Conditional expression branches only contribute receiver bindings every branch agrees
/// on; an assignment in the then arm must not attribute a call after the expression.
#[test]
fn stub_does_not_leak_receivers_from_conditional_expressions() {
    let ternary = parse(
        "<?php class Mine {} $i = new Mine(); $flag ? ($i = new Imagick()) : null; $i->distortImage(1, [], false);\n",
    );
    let findings = stub_findings(&ternary);
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a ternary arm must not attribute the continuation: {findings:?}"
    );

    let short_circuit = parse(
        "<?php class Mine {} $i = new Mine(); $flag && ($i = new Imagick()); $i->distortImage(1, [], false);\n",
    );
    let findings = stub_findings(&short_circuit);
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a short-circuited assignment must not attribute the continuation: {findings:?}"
    );

    let match_expr = parse(
        "<?php class Mine {} $i = new Mine(); match ($flag) { true => ($i = new Imagick()), false => null }; $i->distortImage(1, [], false);\n",
    );
    let findings = stub_findings(&match_expr);
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a match arm must not attribute the continuation: {findings:?}"
    );
}

/// A `try`/`catch` pair is a branch: a catch assignment must not attribute the path where
/// the try body completed normally.
#[test]
fn stub_does_not_leak_receivers_from_catch_branches() {
    let program = parse(
        "<?php class Mine {} $i = new Mine(); try { $ok = true; } catch (Throwable $e) { $i = new Imagick(); } $i->distortImage(1, [], false);\n",
    );
    let findings = stub_findings(&program);
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a catch assignment must not attribute the non-throwing path: {findings:?}"
    );
}

/// Loop and switch writes are branch-local: one iteration/case assigning a prelude
/// receiver must not attribute a call after the construct.
#[test]
fn stub_does_not_leak_receivers_from_loops_and_switch() {
    let cases = [
        "<?php class Mine {} $i = new Mine(); while ($flag) { $i = new Imagick(); break; } $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Mine(); for (; $flag; ) { $i = new Imagick(); break; } $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Mine(); do { if (!$flag) { break; } $i = new Imagick(); } while (false); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Mine(); switch ($flag) { case true: break; default: $i = new Imagick(); break; } $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Mine(); $x = $maybe ?? ($i = new Imagick()); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Mine(); $x = $maybe ?: ($i = new Imagick()); $i->distortImage(1, [], false);\n",
    ];
    for source in cases {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "a conditional assignment must not attribute the continuation: {source} -> {findings:?}"
        );
    }
}

/// Every remaining write and branch form invalidates or scopes receiver bindings.
#[test]
fn stub_invalidates_receivers_for_all_write_and_branch_forms() {
    let cases = [
        "<?php class Mine {} $i = new Imagick(); unset($i); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Imagick(); Mine $i = new Mine(); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} function f() { $i = new Imagick(); static $i = 0; $i->distortImage(1, [], false); }\n",
        "<?php class Mine {} $i = new Imagick(); $i =& $other; $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Imagick(); foreach ([new Mine()] as &$i) { $i->distortImage(1, [], false); }\n",
        "<?php class Mine {} function f() { $i = new Imagick(); global $i; $i->distortImage(1, [], false); }\n",
        "<?php class Mine {} $i = new Imagick(); list($i) = [new Mine()]; $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Imagick(); try { throw new Exception(); } catch (Exception $i) { } $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Mine(); if ($a) { } elseif ($b) { $i = new Imagick(); } $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Mine(); ifdef DEBUG { $i = new Imagick(); } $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Mine(); $flag || ($i = new Imagick()); $i->distortImage(1, [], false);\n",
    ];
    for source in cases {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "stale receiver must not attribute the call: {source} -> {findings:?}"
        );
    }
}

/// An assignment evaluates its right side with the previous receiver binding:
/// `$i = new C($i->m())` calls `m()` on `$i`'s old class, not on `C`. The same ordering
/// applies to foreach iterables, list/unpack values and try bodies before catch binding.
#[test]
fn assignment_rhs_uses_previous_receiver_binding() {
    let cases = [
        "<?php class Mine { function getHSL() { return 'hsl'; } } $i = new Mine(); $i = new ImagickPixel($i->getHSL());\n",
        "<?php class Mine { function getHSL() { return 'hsl'; } } $i = new Mine(); $x = ($i = new ImagickPixel($i->getHSL()));\n",
    ];
    for source in cases {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("ImagickPixel::getHSL")),
            "the RHS call belongs to the old receiver: {source} -> {findings:?}"
        );
    }

    let old_receiver_calls = [
        "<?php $i = new Imagick(); foreach ($i->distortImage(1, [], false) as $i) {}\n",
        "<?php $i = new Imagick(); [$i] = [$i->distortImage(1, [], false)];\n",
        "<?php $e = new Imagick(); try { $e->distortImage(1, [], false); } catch (Exception $e) {}\n",
    ];
    for source in old_receiver_calls {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "the call must still see the old receiver binding: {source} -> {findings:?}"
        );
    }
}

/// Alias, global, by-reference and condition-order writes invalidate or thread receiver
/// bindings so the scanner neither keeps stale receivers nor drops old-binding calls.
#[test]
fn receiver_bindings_follow_alias_global_byref_and_condition_order() {
    let no_finding = [
        "<?php class Mine {} $i = new Imagick(); $alias =& $i; $alias = new Mine(); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Imagick(); $GLOBALS['i'] = new Mine(); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} function change() { global $i; $i = new Mine(); } $i = new Imagick(); change(); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Imagick(); $f = function () use (&$i) { $i = new Mine(); }; $f(); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} function replace(&$slot) { $slot = new Mine(); } $i = new Imagick(); replace($i); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Imagick(); replace($i); $i->distortImage(1, [], false); function replace(&$slot) { $slot = new Mine(); }\n",
        "<?php class Mine {} function replace(&$slot) { $slot = new Mine(); } $i = new Imagick(); replace(slot: $i); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} class Helper { function replace(&$slot) { $slot = new Mine(); } } $i = new Imagick(); $h = new Helper(); $h->replace($i); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} function replace(&...$slots) { $slots[0] = new Mine(); } $i = new Imagick(); replace($i); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} class Helper { function __construct(&$slot) { $slot = new Mine(); } } $i = new Imagick(); $h = new Helper($i); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Imagick(); (function (&$slot) { $slot = new Mine(); })($i); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} function replace(&$slot) { $slot = new Mine(); } $i = new Imagick(); try { replace($i); throw new Exception('x'); } catch (Exception $e) { $i->distortImage(1, [], false); }\n",
        "<?php class Mine {} $i = new Imagick(); parse_str('x=1', $i); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Imagick(); extract(['i' => new Mine()]); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Imagick(); $GLOBALS['i'][] = new Mine(); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Imagick(); switch ('subject') { case ($i = new Mine()): break; default: $i->distortImage(1, [], false); break; }\n",
        "<?php class Mine {} $i = new Imagick(); $x = match ('subject') { ($i = new Mine()) => 1, default => $i->distortImage(1, [], false) };\n",
        "<?php class Mine {} $i = new Imagick(); if (false) { } elseif (($i = new Mine()) === null) { } else { $i->distortImage(1, [], false); }\n",
        "<?php class Mine {} class Helper { function change() { global $i; $i = new Mine(); } } $i = new Imagick(); $h = new Helper(); $h->change(); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} function change() { global $i; $x = ($i = new Mine()); } $i = new Imagick(); change(); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} function change($key) { $GLOBALS[$key] = new Mine(); } $i = new Imagick(); change('i'); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} function change($key) { $GLOBALS[$key]['x'] = new Mine(); } $i = new Imagick(); change('i'); $i->distortImage(1, [], false);\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "stale binding attributed a supported call: {source} -> {findings:?}"
        );
    }

    let finding_cases = [
        "<?php class Mine {} $i = new Mine(); try { $i = new Imagick(); throw new Exception(); } catch (Exception $e) { $i->distortImage(1, [], false); }\n",
        "<?php class Mine {} $i = new Mine(); do { $i = new Imagick(); } while ($flag); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Mine(); while ($flag) { $i->distortImage(1, [], false); $i = new Imagick(); }\n",
        "<?php $i = new Imagick(); eval('namespace Foo;'); $i->distortImage(1, [], false);\n",
        "<?php ($i = new Imagick())->distortImage(1, [], false);\n",
        "<?php $i = new Imagick(); call_user_func([$i, 'distortImage'], 1, [], false);\n",
        "<?php $i = new Imagick(); $j = $i; $j->distortImage(1, [], false);\n",
        "<?php $i = new Imagick(); $i = $i; $i->distortImage(1, [], false);\n",
        "<?php $i = new Imagick(); $set = isset($GLOBALS['i']); $i->distortImage(1, [], false);\n",
        "<?php class MyImagick extends Imagick {} $i = new MyImagick(); $i->distortImage(1, [], false);\n",
        "<?php class CustomImagick extends Imagick { function run() { $this->distortImage(1, [], false); } } $i = new CustomImagick(); $i->run();\n",
        "<?php class MyImagick extends Imagick {} MyImagick::distortImage(1, [], false);\n",
        "<?php class MyImagick extends Imagick { function run() { self::distortImage(1, [], false); } } $i = new MyImagick(); $i->run();\n",
        "<?php $i = new Imagick(); function read_only() { global $i; return $i; } read_only(); $i->distortImage(1, [], false);\n",
    ];
    for source in finding_cases {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "the reachable stub must be reported: {source} -> {findings:?}"
        );
    }
}

/// Exceptions enter catch handlers from the receiver state at potentially throwing calls,
/// remain local to closures, and propagate uncaught inner-try throws to enclosing handlers.
#[test]
fn stub_follows_exception_flow_and_callable_throw_scope() {
    let no_finding = [
        "<?php class Mine {} function may_throw() { throw new Exception(); } $i = new Imagick(); try { $i = new Mine(); may_throw(); } catch (Exception $e) { $i->distortImage(1, [], false); }\n",
        "<?php class Mine {} $i = new Imagick(); try { $f = function () use ($i) { throw new Exception(); }; $i = new Mine(); } catch (Exception $e) { $i->distortImage(1, [], false); }\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "catch must use the state at throwing calls, not a stale pre-try binding: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php class Mine {} function may_throw() { throw new Exception(); } $i = new Imagick(); try { may_throw(); $i = new Mine(); } catch (Exception $e) { $i->distortImage(1, [], false); }\n",
        "<?php class Mine {} $i = new Mine(); try { try { $i = new Imagick(); throw new Exception(); } finally {} } catch (Exception $e) { $i->distortImage(1, [], false); }\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "a catch reachable with the old receiver must report it: {source} -> {findings:?}"
        );
    }
}

/// Flow termination inside a branch and leveled break/continue targets keep receiver state
/// from leaking past returns or consuming the wrong enclosing scope.
#[test]
fn stub_follows_statement_termination_and_leveled_jumps() {
    let finding = [
        "<?php class Mine {} $i = new Imagick(); if ($flag) { $i = new Mine(); return; } $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Imagick(); if ($flag) { return; $i = new Mine(); } $i->distortImage(1, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "a terminated branch must not erase the fallthrough receiver: {source} -> {findings:?}"
        );
    }
    let no_finding = [
        "<?php class Mine {} $i = new Imagick(); while ($flag) { switch ($x) { case 1: $i = new Mine(); break 2; default: $i = new Mine(); break; } $i->distortImage(1, [], false); }\n",
        "<?php class Mine {} $i = new Imagick(); while ($flag) { switch ($x) { case 1: $i = new Mine(); continue 2; default: $i = new Mine(); break; } $i->distortImage(1, [], false); }\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "a leveled jump must not be consumed by the switch: {source} -> {findings:?}"
        );
    }
    let fallthrough = "<?php class Mine {} $i = new Mine(); switch ($x) { case 1: $i = new Imagick(); case 2: $i->distortImage(1, [], false); break; }\n";
    let findings = stub_findings(&parse(fallthrough));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a fallthrough case must scan the next body with the fallthrough state: {findings:?}"
    );
}

/// Eval starts in the global namespace, opaque eval invalidates receivers, and namespaced
/// eval declarations stay distinct from global builtin stub classes.
#[test]
fn stub_eval_uses_global_namespace_and_invalidates_opaque_receivers() {
    let no_finding = [
        "<?php class Mine {} $i = new Imagick(); eval('$i = new Mine();'); imagecreate(1, 1); $i->distortImage(1, [], false);\n",
        "<?php $i = new Imagick(); $code = $argv[1]; eval($code); imagecreate(1, 1); $i->distortImage(1, [], false);\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "opaque eval can rebind any local receiver: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php namespace Foo; class Imagick {} eval('$i = new \\Imagick();'); imagecreate(1, 1); $i->distortImage(1, [], false);\n",
        "<?php namespace Foo; class Imagick {} $i = new Imagick(); eval('$i = new Imagick();'); imagecreate(1, 1); $i->distortImage(1, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "eval class names resolve in the global namespace: {source} -> {findings:?}"
        );
    }
    let namespaced_eval = parse(
        "<?php eval('namespace Foo; class CairoPdfSurface {}'); $i = new Imagick(); $i->clear(); imagecreate(1, 1);\n",
    );
    let findings = stub_findings(&namespaced_eval);
    assert!(
        !findings.iter().any(|line| line.contains("CairoPdfSurface")),
        "a namespaced eval class must not match the global class stub: {findings:?}"
    );
}

/// By-reference signatures include variadic contracts and named constructor arguments.
#[test]
fn receiver_invalidation_covers_contract_variadics_and_named_constructor_args() {
    let no_finding = [
        "<?php class Mine {} $i = new Imagick(); mysqli_stmt_bind_param($s, 's', $i); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} class Helper { function __construct(&$slot) { $slot = new Mine(); } } $i = new Imagick(); $h = new Helper(slot: $i); $i->distortImage(1, [], false);\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "by-reference parameter metadata must invalidate the argument: {source} -> {findings:?}"
        );
    }
}

/// Deep loop-transfer chains converge instead of reporting the fourth partial state; a
/// foreach with a statically empty iterable preserves the pre-loop bindings.
#[test]
fn stub_converges_loop_transfers_and_preserves_zero_iteration_foreach() {
    let chain = "class Mine extends Imagick { public function distortImage(int $d, array $a, bool $b): bool { return true; } } $a = $b = $c = $d = $e = new Imagick(); $src = new Mine(); ";
    let no_finding = [
        format!("<?php {chain} for ($n = 0; $n < 5; $n++) {{ $e = $d; $d = $c; $c = $b; $b = $a; $a = $src; }} $e->distortImage(1, [], false);\n"),
        format!("<?php {chain} $n = 0; while ($n++ < 5) {{ $e = $d; $d = $c; $c = $b; $b = $a; $a = $src; }} $e->distortImage(1, [], false);\n"),
        format!("<?php {chain} $n = 0; do {{ $e = $d; $d = $c; $c = $b; $b = $a; $a = $src; }} while ($n++ < 4); $e->distortImage(1, [], false);\n"),
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(&source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "a converged loop transfer must not report a stale receiver: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php $i = new Imagick(); foreach ([] as $i) {} $i->distortImage(1, [], false);\n",
        "<?php $i = new Imagick(); foreach ([] as $k => $i) {} $i->distortImage(1, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "zero foreach iterations must preserve the pre-loop receiver: {source} -> {findings:?}"
        );
    }
}

/// Throwing constructors and abrupt try exits feed bracket states into finally and catch.
#[test]
fn stub_scans_finally_and_constructor_throw_paths() {
    let finding = [
        "<?php function f() { $i = $GLOBALS['x']; try { $i = new Imagick(); throw new Exception('x'); } finally { $i->distortImage(1, [], false); } } f();\n",
        "<?php class Thrower { public function __construct() { throw new Exception('x'); } } class Mine {} $i = new Imagick(); try { new Thrower(); $i = new Mine(); } catch (Exception $e) { $i->distortImage(1, [], false); }\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "finally/constructor throw path must see the receiver: {source} -> {findings:?}"
        );
    }
    let no_finding = "<?php class Mine {} function may_throw() { throw new Exception(); } $i = new Imagick(); try { $i = new Mine(); may_throw(); } catch (Exception $e) { $i->distortImage(1, [], false); }\n";
    let findings = stub_findings(&parse(no_finding));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a non-throwing user constructor must not invent a pre-assignment catch state: {findings:?}"
    );
}

/// Trait receivers, trait inheritance, and closure captures resolve in their using/calling
/// context.
#[test]
fn stub_resolves_traits_and_closure_captures() {
    let finding = [
        "<?php trait T { public function run() { $this->distortImage(1, [], false); } } class C extends Imagick { use T; } $c = new C(); $c->run();\n",
        "<?php trait T { public static function run() { self::distortImage(1, [], false); } } class C extends Imagick { use T; } C::run();\n",
        "<?php $i = new Imagick(); $f = function () use ($i) { $i->distortImage(1, [], false); }; $f();\n",
        "<?php $i = new Imagick(); $f = function () use (&$i) { $i->distortImage(1, [], false); }; $f();\n",
        "<?php $i = new Imagick(); $f = fn() => $i->distortImage(1, [], false); $f();\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "trait/capture receiver must report the reachable stub: {source} -> {findings:?}"
        );
    }
}

/// Class stubs are triggered by construction/static execution, not existence probes or type
/// declarations; a stub class construction still reports.
#[test]
fn stub_class_findings_require_behavioral_class_use() {
    let no_finding = [
        "<?php imagecreate(1, 1); class_exists('CairoPdfSurface');\n",
        "<?php imagecreate(1, 1); method_exists('CairoPdfSurface', 'foo');\n",
        "<?php imagecreate(1, 1); function f(CairoPdfSurface $x): ?CairoPdfSurface { return null; }\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("CairoPdfSurface")),
            "structural class references are not executable stubs: {source} -> {findings:?}"
        );
    }
    let findings = stub_findings(&parse("<?php imagecreate(1, 1); new CairoPdfSurface();\n"));
    assert!(
        findings.iter().any(|line| line.contains("CairoPdfSurface")),
        "constructing the stub class must still report: {findings:?}"
    );
}

/// Transitive global writes, catch-variable rebinding, and closure globals invalidate only
/// the right callers; a closure-local write does not taint its enclosing function.
#[test]
fn stub_follows_transitive_globals_and_closure_effects() {
    let no_finding = [
        "<?php class Mine {} function g() { global $i; $i = new Mine(); } function f() { g(); } $i = new Imagick(); f(); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} function f() { global $i; try { throw new Exception(); } catch (Exception $i) {} } $i = new Imagick(); f(); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Imagick(); $f = function () { global $i; $i = new Mine(); }; $f(); $i->distortImage(1, [], false);\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "global effects must invalidate the caller receiver: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php class Mine {} function f() { global $i; $g = function () { $i = new Mine(); return $i; }; return $g; } $i = $GLOBALS['x']; $i = new Imagick(); $g = f(); $i->distortImage(1, [], false);\n",
        "<?php class Mine {} $i = new Mine(); $f = function () { global $i; $i = new Imagick(); }; $f(); $i->distortImage(1, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "a closure-local write or invoked closure global assignment must preserve the receiver: {source} -> {findings:?}"
        );
    }
}

/// Literal eval termination reaches the caller for exit/throw but not for return or a
/// conditional exit.
#[test]
fn stub_literal_eval_exit_terminates_caller() {
    let no_finding = [
        "<?php $i = new Imagick(); eval('exit(1);'); $i->distortImage(1, [], false);\n",
        "<?php $i = new Imagick(); eval('throw new Exception();'); $i->distortImage(1, [], false);\n",
        "<?php $i = new Imagick(); eval('match (1) { 1 => exit(0), default => exit(0) };'); $i->distortImage(1, [], false);\n",
        "<?php $i = new Imagick(); eval('for (; true; exit(0)) {}'); $i->distortImage(1, [], false);\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "literal eval exit/throw leaves the caller: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php $i = new Imagick(); eval('return 1;'); $i->distortImage(1, [], false);\n",
        "<?php $i = new Imagick(); eval('if ($x) { exit(1); }'); $i->distortImage(1, [], false);\n",
        "<?php $i = new Imagick(); $flag = $argc > 1; eval('match ($flag) { 1 => exit(0), default => 1 };'); $i->distortImage(0, [], false);\n",
        "<?php $i = new Imagick(); eval('for (; false; exit(0)) {}'); $i->distortImage(1, [], false);\n",
        "<?php $i = new Imagick(); eval('for (; true; exit(0)) { break; }'); $i->distortImage(1, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "eval return/conditional exit leaves the caller reachable: {source} -> {findings:?}"
        );
    }
}

/// Conditional globals, empty foreach bindings and throw-retained global writes keep the
/// actual global receiver reachable instead of publishing a stale definite class.
#[test]
fn stub_global_flow_keeps_conditional_foreach_and_throw_receivers() {
    let no_finding = [
        "<?php class Mine { function distortImage($a,$b,$c){ return true; } } function f($flag) { if ($flag) { global $i; } $i = new Imagick(); } $i = new Mine(); f(false); $i->distortImage(0, [], false);\n",
        "<?php class Mine { function distortImage($a,$b,$c){ return true; } } function f() { global $i; foreach ([1] as $i) {} } $i = new Imagick(); f(); $i->distortImage(0, [], false);\n",
        "<?php class Mine { function distortImage($a,$b,$c){ return true; } } class Boom extends Exception {} function f() { throw new Boom(); $GLOBALS['i'] = new Imagick(); } $i = new Mine(); try { f(); } catch (Boom $e) { $i->distortImage(0, [], false); }\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "the old or overwritten receiver must not report an Imagick stub: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php class Mine { function distortImage($a,$b,$c){ return true; } } function f() { global $i; foreach ([] as $i) {} } $i = new Imagick(); f(); $i->distortImage(0, [], false);\n",
        "<?php class Mine { function distortImage($a,$b,$c){ return true; } } class Boom extends Exception {} function f() { $GLOBALS['i'] = new Imagick(); throw new Boom(); } $i = new Mine(); try { f(); } catch (Boom $e) { $i->distortImage(0, [], false); }\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "reachable global receiver must report the Imagick stub: {source} -> {findings:?}"
        );
    }
}

/// Assignment preludes evaluate complex lvalue reads before the RHS rebinds a receiver.
#[test]
fn stub_assignment_prelude_uses_pre_rhs_receiver_binding() {
    let no_finding = "<?php class Mine { function distortImage($a,$b,$c){ return true; } } $a = []; $i = new Mine(); $a[$i->distortImage(0, [], false)] = ($i = new Imagick());\n";
    let findings = stub_findings(&parse(no_finding));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "the lvalue prelude must see the old Mine receiver: {findings:?}"
    );
    let finding = "<?php class Mine { function distortImage($a,$b,$c){ return true; } } $a = []; $i = new Imagick(); $a[$i->distortImage(0, [], false)] = ($i = new Mine());\n";
    let findings = stub_findings(&parse(finding));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "the lvalue prelude must still see the old Imagick receiver: {findings:?}"
    );
}

/// Static local initializers keep their receiver class for subsequent same-invocation calls.
#[test]
fn stub_static_initializer_preserves_receiver_until_overwrite() {
    let finding = "<?php function run(): void { static $i = new Imagick(); $i->distortImage(0, [], false); } run();\n";
    let findings = stub_findings(&parse(finding));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "static initializer receiver must reach the following call: {findings:?}"
    );
    let no_finding = "<?php class Mine { function distortImage($a,$b,$c){ return true; } } function run(): void { static $i = new Imagick(); $i = new Mine(); $i->distortImage(0, [], false); } run();\n";
    let findings = stub_findings(&parse(no_finding));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a reassigned static local must replace the initializer receiver: {findings:?}"
    );
}

/// Spread literals with statically empty operands keep the zero-iteration foreach receiver.
#[test]
fn stub_foreach_spread_preserves_zero_iteration_receiver() {
    let finding = [
        "<?php class Mine { function distortImage($a,$b,$c){ return true; } } $i = new Imagick(); $arr = []; foreach ([...$arr] as $i) { $i = new Mine(); } $i->distortImage(0, [], false);\n",
        "<?php class Mine { function distortImage($a,$b,$c){ return true; } } $i = new Imagick(); foreach ([...[]] as $i) { $i = new Mine(); } $i->distortImage(0, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "empty spread must preserve the pre-loop receiver: {source} -> {findings:?}"
        );
    }
    let no_finding = "<?php class Mine { function distortImage($a,$b,$c){ return true; } } $i = new Imagick(); $arr = [1]; foreach ([...$arr] as $i) { $i = new Mine(); } $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(no_finding));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a statically non-empty spread overwrites the old receiver: {findings:?}"
    );
}

/// Circular include and maximum-depth resolver diagnostics are load failures, not parse
/// failures.
#[test]
fn failure_verb_classifies_resolver_load_errors() {
    assert_eq!(
        super::types::failure_verb("Circular include detected: 'a.php'"),
        "failed to load"
    );
    assert_eq!(
        super::types::failure_verb("maximum include depth exceeded"),
        "failed to load"
    );
}

/// `method_exists` names a member but does not call it; it must not create a stub finding.
#[test]
fn stub_does_not_treat_method_exists_as_a_call() {
    let program = parse(
        "<?php $img = new Imagick(); if (method_exists('Imagick', 'distortImage')) { echo 'has'; }\n",
    );
    let findings = stub_findings(&program);
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "an introspection probe is not a call: {findings:?}"
    );
}

/// A deferred callback registration must not replace the receiver used before it runs.
#[test]
fn stub_keeps_live_receiver_across_deferred_callback_registration() {
    let program = parse(
        "<?php class Mine { function distortImage($a, $b, $c) { return 1; } } $i = new Imagick(); register_shutdown_function(function() use (&$i) { $i = new Mine(); }); $i->distortImage(1, [], false);\n",
    );
    let findings = stub_findings(&program);
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a shutdown callback may not run before the continuation: {findings:?}"
    );
}

/// A nullsafe method's arguments do not execute when the receiver is null.
#[test]
fn stub_keeps_live_receiver_across_nullsafe_skipped_arguments() {
    let program = parse(
        "<?php class Mine { function m($v) { return $v; } function distortImage($a, $b, $c) { return 1; } } $i = new Imagick(); $c = $argc > 1 ? new Mine() : null; $c?->m($i = new Mine()); $i->distortImage(1, [], false);\n",
    );
    let findings = stub_findings(&program);
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "the null receiver path skips the argument assignment: {findings:?}"
    );
}

/// A nullsafe dynamic method call also skips its arguments and method expression when null.
#[test]
fn stub_keeps_live_receiver_across_nullsafe_dynamic_skipped_arguments() {
    let program = parse(
        "<?php class Mine { function m($v) { return $v; } function distortImage($a, $b, $c) { return 1; } } $i = new Imagick(); $c = $argc > 1 ? new Mine() : null; $m = 'm'; $c?->$m($i = new Mine()); $i->distortImage(1, [], false);\n",
    );
    let findings = stub_findings(&program);
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "the null receiver path skips the dynamic argument assignment: {findings:?}"
    );
}

/// An ordinary integer program carries no capability finding.
#[test]
fn sweep_reports_nothing_for_a_plain_program() {
    let program = parse("<?php echo 1 + 2;\n");
    assert!(package_findings(&program, &no_autoload()).is_empty());
}

/// A PDO reference is served automatically and is never a finding.
#[test]
fn sweep_does_not_report_automatically_served_pdo() {
    let program = parse("<?php $pdo = new PDO('mysql:host=localhost');\n");
    assert!(package_findings(&program, &no_autoload()).is_empty());
}

/// A program that declares its own `curl_init` must not be attributed to the managed
/// curl package, so the sweep stays quiet about a shadowed managed-capability name.
#[test]
fn sweep_ignores_user_declared_names() {
    let program = parse(
        "<?php function curl_init($url) { return 1; }\n$x = curl_init('https://example.com');\n",
    );
    assert!(package_findings(&program, &no_autoload()).is_empty());
}

/// The text renderer prints sections, sites, and the verdict line, and never invents a
/// section for a tier without findings.
#[test]
fn renderer_prints_sections_and_verdict() {
    let outcome = Outcome {
        entry: "app.php".to_string(),
        files_total: 3,
        files_autoloaded: 0,
        files_withheld: 0,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
        strict_php: false,
        fail_on: FailOn::Blocking,
        build_options: vec![],
        findings: vec![Finding {
            tier: Tier::Package,
            site: Some(Span::new(7, 2)),
            symbol: "iconv_mime_encode()".to_string(),
            message: "iconv_mime_encode() requires the managed package(s): iconv".to_string(),
            remediation: Remediation::Package {
                packages: vec!["iconv"],
                flag: Some("iconv"),
            },
            vendor_only: false,
        }],
    };
    let text = report::render_text(&outcome, false, FailOn::Blocking);
    assert!(text.starts_with("Scan app.php\n"), "{text:?}");
    assert!(text.contains("packages \u{00b7} 1"), "{text:?}");
    assert!(text.contains("package[app.php:7:2]: iconv_mime_encode() requires the managed package(s): iconv"), "{text:?}");
    assert!(text.contains("Result: 1 package · 0 blockers · 0 unscannable · 0 stubs"), "{text:?}");
    assert!(text.contains("Build with: elephc build app.php\n"), "{text:?}");
    assert!(text.contains("code generation was not checked"), "{text:?}");
    assert!(text.contains("Declare first: elephc native add iconv --target macos-aarch64"), "{text:?}");
    assert!(!text.contains("--with-iconv"), "a package finding must not put a flag on the build line: {text:?}");
    assert!(!text.contains("\nblockers \u{00b7}"), "an empty tier must not render a section: {text:?}");
}

/// A one-file closure prints `1 file`, not `1 files`, in the report header.
#[test]
fn renderer_uses_the_singular_for_one_file() {
    let outcome = Outcome {
        entry: "app.php".to_string(),
        files_total: 1,
        files_autoloaded: 0,
        files_withheld: 0,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
        strict_php: false,
        fail_on: FailOn::Blocking,
        build_options: vec![],
        findings: vec![],
    };
    let text = report::render_text(&outcome, false, FailOn::Blocking);
    assert!(text.contains("1 file in the file closure"), "{text:?}");
    assert!(!text.contains("1 files"), "{text:?}");
}

/// Packages the manifest already declares disappear from the report; a declared but stale
/// lock becomes the install command instead of another `native add`.
#[test]
fn declared_packages_are_not_demanded_again() {
    /// Builds a package-tier finding carrying only the package list under test.
    fn package(packages: Vec<&'static str>) -> Finding {
        Finding {
            tier: Tier::Package,
            site: None,
            symbol: "surface".to_string(),
            message: "surface requires the managed package(s)".to_string(),
            remediation: Remediation::Package {
                packages,
                flag: None,
            },
            vendor_only: false,
        }
    }

    let fresh = crate::native_deps::DeclaredPackages {
        packages: ["libzip"].into_iter().map(str::to_string).collect(),
        ready: ["libzip"].into_iter().map(str::to_string).collect(),
        failed_packages: Default::default(),
        lock_fresh: true,
    };
    let mut findings = vec![package(vec!["libzip"]), package(vec!["libpq"])];
    filter_declared_packages(&mut findings, &fresh, "macos-aarch64", "app.php");
    assert_eq!(findings.len(), 1);
    assert!(matches!(
        &findings[0].remediation,
        Remediation::Package { packages, .. } if packages == &["libpq"]
    ));
    assert!(!findings.iter().any(|finding| finding.symbol == "native lock"));

    let stale = crate::native_deps::DeclaredPackages {
        packages: ["libzip"].into_iter().map(str::to_string).collect(),
        ready: Default::default(),
        failed_packages: Default::default(),
        lock_fresh: false,
    };
    let mut findings = vec![package(vec!["libzip"])];
    filter_declared_packages(&mut findings, &stale, "linux-x86_64", "app.php");
    assert!(matches!(
        &findings[0].remediation,
        Remediation::Manual { hint } if hint.contains("elephc native install --target linux-x86_64")
    ));
    assert!(
        findings[0]
            .message
            .contains("elephc native install --target linux-x86_64"),
        "the command must survive a piped report: {}",
        findings[0].message
    );

    // A stale lock blocks the build even when the needed package is not declared yet:
    // keep the `native add` row and add the install command.
    let mut findings = vec![package(vec!["libpq"])];
    filter_declared_packages(&mut findings, &stale, "linux-x86_64", "app.php");
    assert_eq!(findings.len(), 2);
    assert!(findings.iter().any(|finding| matches!(
        &finding.remediation,
        Remediation::Package { packages, .. } if packages == &["libpq"]
    )));
    assert!(findings.iter().any(|finding| finding.symbol == "native lock"));

    // An empty manifest cannot be stale for the needed package: the missing declaration
    // is the only remediation, so no misleading native-lock row is added.
    let empty_stale = crate::native_deps::DeclaredPackages {
        packages: Default::default(),
        ready: Default::default(),
        failed_packages: Default::default(),
        lock_fresh: false,
    };
    let mut findings = vec![package(vec!["libmagic"])];
    filter_declared_packages(&mut findings, &empty_stale, "linux-x86_64", "app.php");
    assert_eq!(findings.len(), 1);
    assert!(!findings.iter().any(|finding| finding.symbol == "native lock"));

    // A fresh lock is not enough: a declared package whose target artifact is absent
    // must keep an install finding instead of disappearing from a clean scan.
    let missing = crate::native_deps::DeclaredPackages {
        packages: ["libzip"].into_iter().map(str::to_string).collect(),
        ready: Default::default(),
        failed_packages: [("libzip".to_string(), "libz".to_string())].into_iter().collect(),
        lock_fresh: true,
    };
    let mut findings = vec![package(vec!["libzip"])];
    filter_declared_packages(&mut findings, &missing, "linux-x86_64", "app.php");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].symbol, "native artifact");
    assert!(findings[0]
        .message
        .contains("elephc native install --locked --target linux-x86_64"));
    assert!(
        findings[0].message.contains("declared package libz"),
        "transitive failure must name the package whose artifact is missing: {}",
        findings[0].message
    );
}

/// One physical file in both the include and autoload lists is counted once, both in
/// the closure total and in the autoloaded subset.
#[test]
fn closure_counts_each_physical_file_once() {
    let dir = std::env::temp_dir().join(format!("elephc-scan-closure-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("main.php");
    let shared = dir.join("vendor.php");
    let other = dir.join("other.php");
    for path in [&entry, &shared, &other] {
        std::fs::write(path, "<?php\n").unwrap();
    }
    let hardlink = dir.join("vendor-hardlink.php");
    std::fs::hard_link(&shared, &hardlink).unwrap();
    let included = vec![shared.clone(), hardlink.clone(), other.clone()];
    let autoloaded = vec![shared.clone(), hardlink.clone()];
    assert_eq!(
        super::closure_len(entry.to_str().unwrap(), &included, &autoloaded),
        3
    );
    assert_eq!(super::autoloaded_len(&autoloaded), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Template substitution is single-pass: an entry path containing `__SCAN_DATA__` is a
/// title, not a second copy of the payload.
#[test]
fn html_renderer_does_not_rescan_substituted_values() {
    let outcome = Outcome {
        entry: "__SCAN_DATA__.php".to_string(),
        files_total: 1,
        files_autoloaded: 0,
        files_withheld: 0,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
        strict_php: false,
        fail_on: FailOn::Blocking,
        build_options: vec![],
        findings: vec![],
    };
    let path = std::env::temp_dir().join(format!(
        "elephc-scan-html-placeholder-{}.html",
        std::process::id()
    ));
    super::html::write_html(&outcome, path.to_str().expect("utf-8 temp path"))
        .expect("write html");
    let page = std::fs::read_to_string(&path).expect("read html");
    assert!(
        page.contains("<title>Scan __SCAN_DATA__.php"),
        "the title must keep its literal placeholder: {}",
        &page[..page.len().min(300)]
    );
    let marker = "const DATA = ";
    let start = page.find(marker).expect("data marker") + marker.len();
    let end = page[start..].find(";\n").expect("data terminator");
    let data: serde_json::Value =
        serde_json::from_str(&page[start..start + end]).expect("payload parses");
    assert_eq!(data["entry"], "__SCAN_DATA__.php");
    assert!(page.contains("id=\"c-unscannable\""), "the verdict bar needs an unscannable count");
    assert!(page.contains("DATA.summary.unscannable"), "the count must read the payload");
    assert!(page.contains("quoteArg(DATA.entry)"), "the visible command needs the full entry");
    assert!(
        page.contains("const byFile = Object.create(null)"),
        "sidebar file map must not collide with inherited Object keys"
    );
    assert!(
        page.contains("const TIER_BY_KEY = new Map("),
        "hash-controlled tier lookup must not collide with inherited Object keys"
    );
    assert!(
        page.contains("if (!rows.length) continue;"),
        "unfiltered HTML must omit empty tier panels like text"
    );
    assert!(
        page.contains("const token = /elephc (?:native add|build)/"),
        "help highlighting must scan shell-quoted commands instead of stopping at quotes"
    );
    let _ = std::fs::remove_file(path);
}

/// Only withheld/parse/load unscannable rows name a file through their symbol; an
/// unrelated site-less unscannable diagnostic must not invent a phantom sidebar file.
#[test]
fn html_renderer_keeps_unrelated_unscannable_symbols_out_of_file_index() {
    let outcome = Outcome {
        entry: "app.php".to_string(),
        files_total: 1,
        files_autoloaded: 0,
        files_withheld: 0,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
        strict_php: false,
        fail_on: FailOn::Blocking,
        build_options: vec![],
        findings: vec![
            Finding {
                tier: Tier::Unscannable,
                site: None,
                symbol: "type check".to_string(),
                message: "unrelated backend diagnostic".to_string(),
                remediation: Remediation::Manual { hint: String::new() },
                vendor_only: false,
            },
            Finding {
                tier: Tier::Unscannable,
                site: None,
                symbol: "broken.php".to_string(),
                message: "failed to parse: Expected parameter variable".to_string(),
                remediation: Remediation::Manual { hint: String::new() },
                vendor_only: false,
            },
            Finding {
                tier: Tier::Blocking,
                site: None,
                symbol: "blocked".to_string(),
                message: "entry diagnostic".to_string(),
                remediation: Remediation::Manual { hint: String::new() },
                vendor_only: false,
            },
            Finding {
                tier: Tier::Package,
                site: None,
                symbol: "vendor-package".to_string(),
                message: "autoloaded vendor package".to_string(),
                remediation: Remediation::Manual { hint: String::new() },
                vendor_only: true,
            },
        ],
    };
    let json = report::report_json(&outcome);
    assert!(json["findings"][0]["sidebar_file"].is_null());
    assert_eq!(json["findings"][1]["sidebar_file"], "broken.php");
    assert_eq!(json["findings"][2]["sidebar_file"], "app.php");
    assert!(json["findings"][3]["sidebar_file"].is_null());
    let path = std::env::temp_dir().join(format!(
        "elephc-scan-html-unscannable-symbol-{}.html",
        std::process::id()
    ));
    super::html::write_html(&outcome, path.to_str().expect("utf-8 temp path"))
        .expect("write html");
    let page = std::fs::read_to_string(&path).expect("read html");
    assert!(
        page.contains("function fileOf(f) {\n  return f.sidebar_file || null;\n}"),
        "sidebar files come from the computed sidebar_file, not raw labels or symbols"
    );
    assert!(
        !page.contains("if (f.label && f.label !== 'autoload') return f.label;"),
        "diagnostic labels must not bypass the sidebar-file guard"
    );
    let _ = std::fs::remove_file(path);
}

/// The header and JSON count the file closure once: withheld files are not scanned,
/// and Composer-autoloaded files are reported separately.
#[test]
fn renderer_counts_healthy_withheld_and_autoloaded_files() {
    let outcome = Outcome {
        entry: "app.php".to_string(),
        files_total: 4,
        files_autoloaded: 1,
        files_withheld: 1,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
        strict_php: false,
        fail_on: FailOn::Blocking,
        build_options: vec![],
        findings: vec![],
    };
    let text = report::render_text(&outcome, false, FailOn::Blocking);
    assert!(
        text.contains("4 files in the file closure \u{00b7} 3 scanned \u{00b7} 1 withheld"),
        "{text:?}"
    );
    assert!(
        text.contains("1 composer-autoloaded file analyzed"),
        "{text:?}"
    );
    let json = report::report_json(&outcome);
    assert_eq!(json["files"]["total"], 4);
    assert_eq!(json["files"]["scanned"], 3);
    assert_eq!(json["files"]["unscannable"], 1);
    assert_eq!(json["files"]["autoloaded"], 1);
    assert_eq!(json["summary"]["unscannable"], 0);
}

/// `files.unscannable` counts withheld files, while `summary.unscannable` counts the
/// findings they produce: one broken include can raise several name errors.
#[test]
fn renderer_counts_unscannable_findings_separately_from_withheld_files() {
    let finding = |symbol: &str, message: &str| Finding {
        tier: Tier::Unscannable,
        site: None,
        symbol: symbol.to_string(),
        message: message.to_string(),
        remediation: Remediation::Manual {
            hint: "fix the broken include first".to_string(),
        },
        vendor_only: false,
    };
    let outcome = Outcome {
        entry: "app.php".to_string(),
        files_total: 2,
        files_autoloaded: 0,
        files_withheld: 1,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
        strict_php: false,
        fail_on: FailOn::Blocking,
        build_options: vec![],
        findings: vec![
            finding("broken.php", "failed to parse: Expected parameter variable"),
            finding("a.php", "Undefined class: A"),
        ],
    };
    let json = report::report_json(&outcome);
    assert_eq!(json["files"]["unscannable"], 1);
    assert_eq!(json["summary"]["unscannable"], 2);
}

/// The compile command is a claim: while blockers or unscannable files exist, the report
/// says the build happens after the fixes instead of claiming it compiles.
#[test]
fn renderer_does_not_claim_a_build_while_blocked() {
    let outcome = Outcome {
        entry: "app.php".to_string(),
        files_total: 1,
        files_autoloaded: 0,
        files_withheld: 0,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
        strict_php: false,
        fail_on: FailOn::Blocking,
        build_options: vec![],
        findings: vec![Finding {
            tier: Tier::Blocking,
            site: None,
            symbol: "PHP profile".to_string(),
            message: "this program needs PHP 8.4".to_string(),
            remediation: Remediation::Flag {
                flag: "--php-version 8.4".to_string(),
            },
            vendor_only: false,
        }],
    };
    let text = report::render_text(&outcome, false, FailOn::Blocking);
    assert!(
        text.contains("Build after fixes: elephc build app.php --php-version 8.4"),
        "{text:?}"
    );
    assert!(!text.contains("Compiles as:"), "{text:?}");
}

/// `elephc native add` takes one package, so a multi-package need becomes a shell sequence
/// and the help names each command separately.
#[test]
fn renderer_emits_one_native_add_per_package() {
    let outcome = Outcome {
        entry: "app.php".to_string(),
        files_total: 1,
        files_autoloaded: 0,
        files_withheld: 0,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
        strict_php: false,
        fail_on: FailOn::Blocking,
        build_options: vec![],
        findings: vec![Finding {
            tier: Tier::Package,
            site: None,
            symbol: "fileinfo".to_string(),
            message: "the build requires the managed package(s): libmagic, pcre2".to_string(),
            remediation: Remediation::Package {
                packages: vec!["libmagic", "pcre2"],
                flag: None,
            },
            vendor_only: false,
        }],
    };
    let text = report::render_text(&outcome, true, FailOn::Blocking);
    assert!(
        text.contains("Declare first: elephc native add libmagic --target macos-aarch64 && elephc native add pcre2 --target macos-aarch64"),
        "{text:?}"
    );
    assert!(
        text.contains("help: declare them with 'elephc native add libmagic --target macos-aarch64' and 'elephc native add pcre2 --target macos-aarch64'"),
        "{text:?}"
    );
    assert!(!text.contains("elephc native add libmagic pcre2"), "{text:?}");
}

/// Help commands quote the manifest argv once even when the project path needs shell
/// quoting, so contextual remediation remains copyable.
#[test]
fn renderer_help_quotes_manifest_path_without_double_wrapping() {
    let dir = std::env::temp_dir().join(format!(
        "elephc scan help {} project's dir",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("elephc.toml"), "[native]\nschema = 1\n").unwrap();
    let entry_path = dir.join("main.php");
    std::fs::write(&entry_path, "<?php curl_init();\n").unwrap();
    let manifest = dir
        .canonicalize()
        .unwrap()
        .join("elephc.toml")
        .display()
        .to_string();
    let outcome = Outcome {
        entry: entry_path.display().to_string(),
        files_total: 1,
        files_autoloaded: 0,
        files_withheld: 0,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
        strict_php: false,
        fail_on: FailOn::Blocking,
        build_options: vec![],
        findings: vec![Finding {
            tier: Tier::Package,
            site: None,
            symbol: "curl_init".to_string(),
            message: "curl_init requires the managed package(s): curl".to_string(),
            remediation: Remediation::Package {
                packages: vec!["curl"],
                flag: None,
            },
            vendor_only: false,
        }],
    };
    let text = report::render_text(&outcome, true, FailOn::Blocking);
    let expected = format!(
        "help: declare it with elephc native add curl --manifest-path {} --target macos-aarch64",
        super::shell_quote(&manifest)
    );
    assert!(text.contains(&expected), "{text:?}");
    assert!(
        !text.contains("help: declare it with 'elephc native add curl --manifest-path"),
        "help must not wrap a command that already carries quoted argv: {text:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The suggested build repeats the scan's result-affecting options and quotes paths
/// that need it, instead of describing a different build.
#[test]
fn renderer_repeats_scan_options_and_quotes_paths() {
    let outcome = Outcome {
        entry: "main app.php".to_string(),
        files_total: 1,
        files_autoloaded: 0,
        files_withheld: 0,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
        strict_php: true,
        fail_on: FailOn::Blocking,
        build_options: vec![
            "--strict-php".to_string(),
            "--define FOO".to_string(),
            "--ini 'a b=c'".to_string(),
        ],
        findings: vec![],
    };
    let text = report::render_text(&outcome, false, FailOn::Blocking);
    assert!(
        text.contains(
            "Build with: elephc build 'main app.php' --strict-php --define FOO --ini 'a b=c'"
        ),
        "{text:?}"
    );
    assert!(text.contains("code generation was not checked"), "{text:?}");
}

/// The build command must survive a paste: quote spaces, quotes and shell
/// metacharacters, and leave safe arguments bare.
#[test]
fn shell_quote_quotes_only_what_needs_it() {
    assert_eq!(super::shell_quote("main.php"), "main.php");
    assert_eq!(super::shell_quote("main app.php"), "'main app.php'");
    assert_eq!(super::shell_quote("a'b"), "'a'\\''b'");
    assert_eq!(super::shell_quote(""), "''");
    assert_eq!(super::shell_quote("a;b"), "'a;b'");
    assert_eq!(super::shell_quote("~"), "'~'");
    assert_eq!(super::shell_quote("--define=FOO"), "--define=FOO");
}

/// The `help:` line is a command too: a path with spaces must be quoted there as well.
#[test]
fn renderer_quotes_the_entry_in_a_flag_help_line() {
    let outcome = Outcome {
        entry: "main app.php".to_string(),
        files_total: 1,
        files_autoloaded: 0,
        files_withheld: 0,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
        strict_php: false,
        fail_on: FailOn::Blocking,
        build_options: vec![
            "--target ios-arm64".to_string(),
            "--emit staticlib".to_string(),
            "--php-version 8.5".to_string(),
            "--strict-php".to_string(),
        ],
        findings: vec![Finding {
            tier: Tier::Blocking,
            site: None,
            symbol: "PHP profile".to_string(),
            message: "the profile floor requires PHP 8.4".to_string(),
            remediation: Remediation::Flag {
                flag: "--php-version 8.4".to_string(),
            },
            vendor_only: false,
        }],
    };
    let text = report::render_text(&outcome, true, FailOn::Blocking);
    assert!(
        text.contains(
            "help: compile with elephc build 'main app.php' --target ios-arm64 --emit staticlib --strict-php --php-version 8.4"
        ),
        "{text:?}"
    );
}

/// A failed `--fail-on=blocking` scan leaves advisory findings at exit 0, and one proven
/// blocker flips the exit to 2.
#[test]
fn exit_code_follows_the_fail_on_threshold() {
    let blocker = Outcome {
        entry: "app.php".to_string(),
        files_total: 1,
        files_autoloaded: 0,
        files_withheld: 0,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
        strict_php: false,
        fail_on: FailOn::Blocking,
        build_options: vec![],
        findings: vec![Finding {
            tier: Tier::Blocking,
            site: None,
            symbol: "PHP profile".to_string(),
            message: "blocked".to_string(),
            remediation: Remediation::Flag {
                flag: "--php-version 8.4".to_string(),
            },
            vendor_only: false,
        }],
    };
    assert_eq!(report::exit_code(&blocker, FailOn::Blocking), 2);
    let advisory_only = Outcome {
        strict_php: false,
        fail_on: FailOn::Blocking,
        build_options: vec![],
        findings: vec![Finding {
            tier: Tier::Package,
            site: None,
            symbol: "iconv_mime_encode()".to_string(),
            message: "needs".to_string(),
            remediation: Remediation::Package {
                packages: vec!["iconv"],
                flag: Some("iconv"),
            },
            vendor_only: false,
        }],
        entry: "app.php".to_string(),
        files_total: 1,
        files_autoloaded: 0,
        files_withheld: 0,
        php: "8.5".to_string(),
        target: "macos-aarch64".to_string(),
    };
    assert_eq!(report::exit_code(&advisory_only, FailOn::Blocking), 0);
    assert_eq!(report::exit_code(&advisory_only, FailOn::Advisory), 2);
}

/// Prepares the scanner stub prepass (unused closures and always-supplied defaults) then sweeps.
fn prepared_stub_findings(source: &str) -> Vec<String> {
    let mut program = parse(source);
    super::stub_prepass::prepare_stub_program(&mut program);
    stub_findings(&program)
}

/// Overridden methods resolve on the overriding class; explicit parent:: calls still reach
/// the parent stub, and inherited constructors propagate a stub class to the subclass.
#[test]
fn stub_respects_overrides_and_inherited_constructors() {
    let no_finding = [
        "<?php class MyImagick extends Imagick { public function distortImage(int $d, array $a, bool $b): bool { return true; } } $x = new MyImagick(); $x->distortImage(1, [], false);\n",
        "<?php imagecreate(1, 1); class MyPdf extends CairoPdfSurface { public function __construct() {} } new MyPdf();\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("distortImage") || line.contains("CairoPdfSurface")),
            "override or own constructor must stop parent stub propagation: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php class MyImagick extends Imagick { public function distortImage(int $d, array $a, bool $b): bool { return parent::distortImage($d, $a, $b); } } $x = new MyImagick(); $x->distortImage(1, [], false);\n",
        "<?php imagecreate(1, 1); class MyPdf extends CairoPdfSurface {} new MyPdf();\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage") || line.contains("CairoPdfSurface")),
            "parent call and inherited constructor reach the stub: {source} -> {findings:?}"
        );
    }
}

/// Receiver bindings transfer through chained assignment, unpack, $GLOBALS writes, literal
/// foreach values, clone, scoped constructions and direct call receivers.
#[test]
fn stub_tracks_receiver_values_across_forms() {
    let sources = [
        "<?php $a = $b = new Imagick(); $a->distortImage(0, [], false);",
        "<?php [$i] = [new Imagick()]; $i->distortImage(0, [], false);",
        "<?php $GLOBALS['i'] = new Imagick(); $i->distortImage(0, [], false);",
        "<?php foreach ([new Imagick()] as $i) { break; } $i->distortImage(0, [], false);",
        "<?php $i = new Imagick(); $j = clone $i; $j->distortImage(0, [], false);",
        "<?php $i = ($j = new Imagick()); $i->distortImage(0, [], false);",
        "<?php class MyImagick extends Imagick { public function run(): void { $x = new static(); $x->distortImage(0, [], false); } }",
        "<?php class MyImagick extends Imagick { public function run(): void { $x = new self(); $x->distortImage(0, [], false); } }",
        "<?php class MyImagick extends Imagick { public function run(): void { $x = new parent(); $x->distortImage(0, [], false); } }",
        "<?php (new Imagick())->distortImage(0, [], false);",
        "<?php $i = new Imagick(); (clone $i)->distortImage(0, [], false);",
        "<?php ($j = new Imagick())->distortImage(0, [], false);",
    ];
    for source in sources {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "receiver assignment form must report the stub: {source} -> {findings:?}"
        );
    }
}

/// A by-reference capture preserves the outer receiver at closure creation and applies its
/// mutations only when the closure is invoked.
#[test]
fn stub_by_ref_capture_preserves_outer_until_invocation() {
    let finding = "<?php $i = new Imagick(); $f = function () use (&$i) { }; $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(finding));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "uninvoked by-ref capture must keep the outer receiver: {findings:?}"
    );
    let no_finding = "<?php class Mine {} $i = new Imagick(); $f = function () use (&$i) { $i = new Mine(); }; $f(); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(no_finding));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "invoked by-ref capture assignment must replace the outer receiver: {findings:?}"
    );
}

/// Unused closure bodies and parameter defaults every call supplies stay out of stub analysis.
#[test]
fn stub_prepass_ignores_unused_closures_and_supplied_defaults() {
    let no_finding = [
        "<?php $f = function () { $i = new Imagick(); $i->distortImage(0, [], false); }; echo \"ok\";\n",
        "<?php $f = fn() => (new Imagick())->distortImage(0, [], false); echo \"ok\";\n",
        "<?php class C { public function m($x = new Imagick()->distortImage(0, [], false)) { return 1; } } $c = new C(); $c->m(5);\n",
    ];
    for source in no_finding {
        let findings = prepared_stub_findings(source);
        assert!(
            !findings.iter().any(|line| line.contains("distortImage")),
            "unused closure or supplied default must stay inert: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php $f = function () { $i = new Imagick(); $i->distortImage(0, [], false); }; $f();\n",
        "<?php class C { public function m($x = new Imagick()->distortImage(0, [], false)) { return 1; } } $c = new C(); $c->m();\n",
        "<?php $g = function () { $i = new Imagick(); $i->distortImage(0, [], false); }; $h = fn() => $g(); $h();\n",
        "<?php $f = function () { $i = new Imagick(); $i->distortImage(0, [], false); }; $GLOBALS['f']();\n",
    ];
    for source in finding {
        let findings = prepared_stub_findings(source);
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "invoked closure or omitted default still reports: {source} -> {findings:?}"
        );
    }
}

/// Termination in loop/conditional/match/short-circuit operands suppresses later stubs.
#[test]
fn stub_termination_in_controlling_operands() {
    let sources = [
        "<?php while (exit()) {} $i = new Imagick(); $i->distortImage(0, [], false);",
        "<?php foreach (exit() as $x) {} $i = new Imagick(); $i->distortImage(0, [], false);",
        "<?php for ($x = exit(1); $cond; $x++) {} $i = new Imagick(); $i->distortImage(0, [], false);",
        "<?php $x = match (exit()) { default => 1 }; $i = new Imagick(); $i->distortImage(0, [], false);",
        "<?php $x = exit() ? 1 : 2; $i = new Imagick(); $i->distortImage(0, [], false);",
        "<?php $x = exit() && true; $i = new Imagick(); $i->distortImage(0, [], false);",
        "<?php $x = exit() ?? 2; $i = new Imagick(); $i->distortImage(0, [], false);",
        "<?php $x = exit() ?: 2; $i = new Imagick(); $i->distortImage(0, [], false);",
    ];
    for source in sources {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "code after terminating operand must be dead: {source} -> {findings:?}"
        );
    }
}

/// Impossible catches and non-throwing safe calls do not invent catch states; a reachable
/// throw catches the pre-write state of a call later writing a global.
#[test]
fn stub_catch_reachability_uses_real_throwing_operations() {
    let no_finding = [
        "<?php try { $ok = true; } catch (Throwable $e) { $x = new Imagick(); $x->distortImage(0, [], false); }\n",
        "<?php $i = new Imagick(); try { isset($x); $i = new Imagick(); } catch (Throwable $e) { $i->distortImage(0, [], false); }\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "impossible catch must stay inert: {source} -> {findings:?}"
        );
    }
    let finding = "<?php class Mine extends Imagick {} function f($flag) { global $i; if ($flag) { throw new Exception('x'); } $i = new Mine(); } $i = new Imagick(); try { f(true); } catch (Exception $e) { $i->distortImage(0, [], false); }\n";
    let findings = stub_findings(&parse(finding));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "catch must see the pre-write throw state: {findings:?}"
    );
}

/// A by-reference callee that can throw before mutating its argument must leave the pre-call
/// receiver visible in catch handlers for function, method and constructor call forms.
#[test]
fn stub_catch_keeps_pre_call_receiver_before_by_ref_mutation() {
    let sources = [
        "<?php function f(&$c, $flag) { if ($flag) { throw new Exception(); } $c = new Mine(); } class Mine { public function distortImage($a,$b,$c){ return true; } } $c = new Imagick(); try { f($c, true); } catch (Exception $e) { $c->distortImage(0, [], false); }\n",
        "<?php class Mutator { function mutate(&$c, $flag) { if ($flag) { throw new Exception(); } $c = new Mine(); } } class Mine { public function distortImage($a,$b,$c){ return true; } } $m = new Mutator(); $c = new Imagick(); try { $m->mutate($c, true); } catch (Exception $e) { $c->distortImage(0, [], false); }\n",
        "<?php class Mutator { function __construct(&$c, $flag) { if ($flag) { throw new Exception(); } $c = new Mine(); } } class Mine { public function distortImage($a,$b,$c){ return true; } } $c = new Imagick(); try { new Mutator($c, true); } catch (Exception $e) { $c->distortImage(0, [], false); }\n",
    ];
    for source in sources {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "catch must see the pre-mutation receiver: {source} -> {findings:?}"
        );
    }
}

/// An opaque read-only call after a conditional global write still preserves the caller's
/// receiver on the path that skipped the write.
#[test]
fn stub_opaque_call_after_conditional_global_write_keeps_caller_receiver() {
    let source = "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } function change($flag) { global $i; if ($flag) { $i = new Mine(); } echo getenv('SCAN_LABEL'); } $i = new Imagick(); change($argc); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(source));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "the caller's receiver survives the skipped conditional write: {findings:?}"
    );
}

/// Top-level global declarations and repeated declarations in the same callable do not erase
/// a valid receiver, while method metadata is keyed by declaring class.
#[test]
fn stub_globals_and_class_scoped_method_metadata() {
    let finding = [
        "<?php $i = new Imagick(); global $i; $i->distortImage(0, [], false);\n",
        "<?php function f() { global $i; $i = new Imagick(); global $i; $i->distortImage(0, [], false); } f();\n",
        "<?php class A { function set(&$x) {} } class B { function set($x) {} } $a = new A(); $tmp = null; $a->set($tmp); $i = new Imagick(); $b = new B(); $b->set($i); $i->distortImage(0, [], false);\n",
        "<?php class A { function set() { global $i; $i = new Mine(); } } class B { function set() {} } class Mine {} $i = new Imagick(); $b = new B(); $b->set(); $i->distortImage(0, [], false);\n",
        "<?php function f() { $x =& $GLOBALS['i']; } $i = new Imagick(); f(); $i->distortImage(0, [], false);\n",
        "<?php function f() { global $i; unset($i); } $i = new Imagick(); f(); $i->distortImage(0, [], false);\n",
        "<?php function f() { global $i; unset($i); $i = 1; } $i = new Imagick(); f(); $i->distortImage(0, [], false);\n",
        "<?php function f() { $x =& $GLOBALS['i']; unset($x); } $i = new Imagick(); f(); $i->distortImage(0, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "valid receiver must survive unrelated globals/methods: {source} -> {findings:?}"
        );
    }
    let no_finding = [
        "<?php class A { function set(&$x) {} } $a = new A(); $i = new Imagick(); $a->set($i); $i->distortImage(0, [], false);\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "by-ref/global write must invalidate the receiver: {source} -> {findings:?}"
        );
    }
}

/// A literal eval whose early branch returns does not make a later caller unreachable, while a
/// definite exit does; nested trait composition reaches the using class.
#[test]
fn stub_eval_conditional_return_and_nested_traits() {
    let finding = [
        "<?php $i = new Imagick(); $flag = $argc > 1; eval('if ($flag) { return; } exit;'); $i->distortImage(0, [], false);\n",
        "<?php trait T2 { function run() { $this->distortImage(0, [], false); } } trait T1 { use T2; } class C extends Imagick { use T1; } $c = new C(); $c->run();\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "reachable eval return or nested trait call must report: {source} -> {findings:?}"
        );
    }
}

/// MBREGEX contract needs report Oniguruma with the source call site, and literal probes stay
/// out of failure-terminal runtime-feature names.
#[test]
fn sweep_mb_ereg_site_and_probe_runtime_names() {
    let program = parse("<?php\nmb_ereg('a', 'b');\n");
    let findings = sweep::sweep(&program, &no_autoload());
    let mb = findings
        .iter()
        .find(|finding| matches!(&finding.remediation, Remediation::Package { packages, .. } if packages.contains(&"oniguruma")))
        .expect("mb_ereg must name oniguruma");
    let site = mb.site.expect("mb_ereg finding must carry its call site");
    assert_eq!(site.line, 2);

    let probes = crate::prelude_prune::usage::collect(&parse(
        "<?php is_callable('mb_ereg'); function_exists('mb_ereg');\n",
    ));
    assert!(
        !probes.executable_function_names().any(|name| name == "mb_ereg"),
        "literal probes must not count as executable runtime-feature calls"
    );
    let direct = crate::prelude_prune::usage::collect(&parse("<?php mb_ereg('a', 'b');\n"));
    assert!(direct.executable_function_names().any(|name| name == "mb_ereg"));

    let plain_mbstring = sweep::sweep(&parse("<?php mb_strlen('x');\n"), &no_autoload());
    assert!(
        !plain_mbstring.iter().any(|finding| matches!(
            &finding.remediation,
            Remediation::Package { packages, .. } if packages.contains(&"oniguruma")
        )),
        "mbstring text helpers must not demand Oniguruma: {plain_mbstring:?}"
    );
    let mixed = sweep::sweep(
        &parse("<?php mb_strlen('x');\nmb_ereg('a', 'b');\n"),
        &no_autoload(),
    );
    let mb = mixed
        .iter()
        .find(|finding| matches!(
            &finding.remediation,
            Remediation::Package { packages, .. } if packages.contains(&"oniguruma")
        ))
        .expect("mixed program must attribute the Oniguruma need");
    assert_eq!(mb.symbol, "mb_ereg", "site attribution must name the regex call");
    assert_eq!(mb.site.expect("site").line, 2);
}

/// Verifies receiver dataflow for branch-local closure effects, foreach exits, closure global
/// writes, flow-sensitive global assignments and do/while evaluation order.
#[test]
fn stub_receiver_state_follows_branch_order_and_closure_effects() {
    let no_finding = [
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } function replace(&$x) { $x = new Mine(); } foreach ([new Imagick()] as $i) { replace($i); } $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } class C { function run() { $f = function () { global $i; $i = new Mine(); }; $f(); } } $i = $GLOBALS['x']; $i = new Imagick(); (new C())->run(); $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } $i = $GLOBALS['x']; $i = new Mine(); $flag = $argc > 1; $f = function () use ($flag) { global $i; if ($flag) { $i = new Imagick(); } }; $f(); $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } $i = $GLOBALS['x']; $i = new Imagick(); function f() { do { global $i; } while (($i = new Mine()) && false); } f(); $i->distortImage(0, [], false);\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "the merged receiver state must keep the reachable stub out: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } $i = $GLOBALS['x']; $i = new Mine(); $f = function () { global $i; $i = new Imagick(); unset($i); }; $f(); if (isset($i)) { $i->distortImage(0, [], false); }\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } $i = $GLOBALS['x']; $i = new Imagick(); $f = function () {}; if ($argc > 1) { $f = function () use (&$i) { $i = new Mine(); }; } $f(); $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } $i = $GLOBALS['x']; $i = new Imagick(); $f = function () {}; if ($argc > 1) { $f = function () use (&$i) { $i = new Mine(); }; } else { } $f(); $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } function replace(&$x) { $x = new Imagick(); } foreach ([new Mine()] as $i) { replace($i); } $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } $i = $GLOBALS['x']; $i = new Mine(); $f = function () { global $i; $x = ($i = new Imagick()); }; $f(); $i->distortImage(0, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "the reachable Imagick receiver must report a stub: {source} -> {findings:?}"
        );
    }
}

/// Verifies receiver correlations for `$GLOBALS` reads and expression writes, implicit
/// `__toString` conversion, loop-terminating literal eval and unused callable creation.
#[test]
fn stub_receiver_state_follows_globals_tostring_loops_and_callable_creation() {
    let finding = [
        "<?php $GLOBALS['i'] = new Imagick(); $GLOBALS['i']->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } $i = $GLOBALS['x']; $i = new Mine(); $x = ($GLOBALS['i'] = new Imagick()); $i->distortImage(0, [], false);\n",
        "<?php $i = new Imagick(); echo $i;\n",
        "<?php $i = new Imagick(); print $i;\n",
        "<?php $i = new Imagick(); echo (string) $i;\n",
        "<?php $i = new Imagick(); echo 'x' . $i;\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage") || line.contains("Imagick::__toString")),
            "the correlated Imagick operation must report a stub: {source} -> {findings:?}"
        );
    }
    let no_finding = [
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } class C { public function __construct() { global $i; $i = new Mine(); } } function f($x = new C()) {} $i = $GLOBALS['x']; $i = new Imagick(); f(); $i->distortImage(0, [], false);\n",
        "<?php $i = new Imagick(); eval('while (true) { exit; }'); $i->distortImage(0, [], false);\n",
        "<?php $i = new Imagick(); eval('switch (1) { case 1: exit; default: exit; }'); $i->distortImage(0, [], false);\n",
        "<?php $i = new Imagick(); $cb = Closure::fromCallable([$i, 'distortImage']); echo \"ok\\n\";\n",
        "<?php class Mine { public function __toString(): string { return 'ok'; } } $i = new Mine(); echo $i;\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::")),
            "dead or non-Imagick operation must stay inert: {source} -> {findings:?}"
        );
    }
}

/// Verifies supplied-default prepass class-scoped method keys, callback-taking builtins and
/// closure escapes through by-reference parameters and globals.
#[test]
fn stub_prepass_keys_methods_by_class_and_honors_dynamic_callbacks() {
    let no_finding = [
        "<?php class A { public function m($x = 1) { return 0; } } class B { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } $a = new A(); $b = new B(); $a->m(); $b->m(5);\n",
    ];
    for source in no_finding {
        let findings = prepared_stub_findings(source);
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "class-scoped supplied default must stay inert: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php class A { public function m($x = 1) { return 0; } } class B { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } $a = new A(); $b = new B(); $a->m(); $b->m();\n",
        "<?php function f($a, $b = (new Imagick())->distortImage(0, [], false)) { return 1; } f(1, 2); array_map('f', [1]);\n",
        "<?php function register(&$slot) { $slot = function () { $i = new Imagick(); $i->distortImage(0, [], false); }; } register($f); $f();\n",
        "<?php function register() { global $f; $f = function () { $i = new Imagick(); $i->distortImage(0, [], false); }; } function run_closure() { global $f; $f(); } register(); run_closure();\n",
    ];
    for source in finding {
        let findings = prepared_stub_findings(source);
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "reachable default, callback invocation or escaped closure must report: {source} -> {findings:?}"
        );
    }
}


/// `??=` keeps a definitely non-null receiver and `unset($GLOBALS[...])` invalidates it.
#[test]
fn stub_coalesce_assign_and_globals_unset_keep_receiver_semantics() {
    let finding = [
        "<?php class Mine {} $i = new Imagick(); $i ??= new Mine(); $i->distortImage(1, [], false);\n",
        "<?php $GLOBALS['i'] = new Imagick(); $GLOBALS['i']->distortImage(0, [], false);\n",
        "<?php class Mine {} $i = $GLOBALS['x']; $i = new Mine(); $x = ($GLOBALS['i'] = new Imagick()); $i->distortImage(0, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "known receiver must still report a stub: {source} -> {findings:?}"
        );
    }
    let no_finding = [
        "<?php class Mine {} $i = new Mine(); $i ??= new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php $i = new Imagick(); unset($GLOBALS['i']); if (isset($i)) { $i->distortImage(0, [], false); }\n",
        "<?php $i = new Imagick(); $key = 'i'; unset($GLOBALS[$key]); $i->distortImage(0, [], false);\n",
        "<?php class Mine {} function f() { $a =& $GLOBALS['i']; foreach ([new Mine(), new Mine()] as $a) {} } $i = new Imagick(); f(); $i->distortImage(0, [], false);\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "unsets and alias writes must clear the stale receiver: {source} -> {findings:?}"
        );
    }
    // An ordinary array unset must not discard a by-ref parameter's definite assignment.
    let findings = stub_findings(&parse(
        "<?php class Mine {} function replace(&$slot) { $slot = new Imagick(); unset($config['k']); } $x = new Mine(); replace($x); $x->distortImage(0, [], false);\n",
    ));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "unset of an ordinary array element must retain the ref-param fact: {findings:?}"
    );
}

/// Calling dynamic closures/functions and copying closures apply global effects; closure
/// parameter defaults belong to invocation, while dynamic constructors clear written globals.
#[test]
fn stub_tracks_dynamic_calls_closure_copies_and_invocation_defaults() {
    let finding = [
        "<?php class Mine {} $i = $GLOBALS['x']; $f = function () { global $i; $i = new Imagick(); }; $g = $f; $g(); $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } class C { public function __construct() { global $i; $i = new Mine(); } } function outer() { return function ($x = new C()) {}; } $i = $GLOBALS['x'] ?? new Imagick(); outer(); $i->distortImage(0, [], false);\n",
        "<?php function install() { global $i; $i = new Imagick(); } $i = $GLOBALS['x']; install(); $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } function outer() { $f = function () { global $i; $i = new Mine(); }; $f = function () {}; $f(); } $i = $GLOBALS['x'] ?? new Imagick(); outer(); $i->distortImage(0, [], false);\n",
    ];
    for source in &finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "the reachable Imagick call must report: {source} -> {findings:?}"
        );
    }
    let no_finding = [
        "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } function change() { global $i; $i = new Mine(); } $i = $GLOBALS['x'] ?? new Imagick(); $f = 'change'; $f(); $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } class C { public function __construct() { global $i; $i = new Mine(); } } $i = $GLOBALS['x'] ?? new Imagick(); $cls = 'C'; new $cls(); $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } class C { public function __construct() { global $i; $i = new Mine(); } } $i = $GLOBALS['x'] ?? new Imagick(); $f = function ($x = new C()) {}; $f(); $i->distortImage(0, [], false);\n",
        "<?php $f = Imagick::getVersion(...); echo \"ok\\n\";\n",
        "<?php $i = new Imagick(); $f = $i->getVersion(...); echo \"ok\\n\";\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::")),
            "dynamic writes and callable creation must be handled: {source} -> {findings:?}"
        );
    }
}

/// Pattern termination, catch compatibility, middle-default fallthrough and eval terminals.
#[test]
fn stub_patterns_catches_defaults_eval_and_trait_constructors() {
    let no_finding = [
        "<?php $x = match (1) { exit() => 1, default => 2 }; $i = new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php switch (0) { case exit(): break; } $i = new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php trait T { public function __construct() {} } class MyPdf extends CairoPdfSurface { use T; } new MyPdf();\n",
        "<?php eval('$x = exit();'); $i = new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php eval('echo exit();'); $i = new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php try { try { $i = new Imagick(); throw new TypeError(); } catch (TypeError $e) { } } catch (Exception $e) { $i->distortImage(0, [], false); }\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.is_empty(),
            "terminating/aliased code must stay inert: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php try { try { $i = new Imagick(); throw new TypeError(); } catch (Exception $e) { } } catch (TypeError $e) { $i->distortImage(0, [], false); }\n",
        "<?php $i = $GLOBALS['x']; switch (0) { default: $i = new Imagick(); case 1: $i->distortImage(0, [], false); break; }\n",
        "<?php $i = $GLOBALS['x']; switch (2) { default: $i = new Imagick(); case 1: $i->distortImage(0, [], false); break; }\n",
        "<?php $i = null; try { throw new ParseError(); } catch (Error $e) { $i = new Imagick(); $i->distortImage(0, [], false); }\n",
        "<?php $i = null; try { throw new CompileError(); } catch (Error $e) { $i = new Imagick(); $i->distortImage(0, [], false); }\n",
        "<?php $i = null; try { throw new BadMethodCallException(); } catch (LogicException $e) { $i = new Imagick(); $i->distortImage(0, [], false); }\n",
        "<?php $i = null; try { throw new InvalidArgumentException(); } catch (LogicException $e) { $i = new Imagick(); $i->distortImage(0, [], false); }\n",
        "<?php $i = null; try { throw new OutOfBoundsException(); } catch (RuntimeException $e) { $i = new Imagick(); $i->distortImage(0, [], false); }\n",
        "<?php $i = null; try { throw new PDOException(); } catch (RuntimeException $e) { $i = new Imagick(); $i->distortImage(0, [], false); }\n",
        "<?php $i = null; try { throw new IntlException(); } catch (Exception $e) { $i = new Imagick(); $i->distortImage(0, [], false); }\n",
        "<?php $i = null; try { throw new \\Random\\RandomException(); } catch (Exception $e) { $i = new Imagick(); $i->distortImage(0, [], false); }\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "reachable catch/default body must report: {source} -> {findings:?}"
        );
    }
    // Nested global declarations keep a top-level closure escape visible to the prepass.
    let findings = prepared_stub_findings(
        "<?php $f = function () { (new Imagick())->distortImage(0, [], false); }; function run() { global $f; $f(); } run();\n",
    );
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "nested global escape must prevent unused-closure stripping: {findings:?}"
    );
}

/// Supplied-default prepass covers reflection, inherited calls and branch-merged receivers.
#[test]
fn stub_prepass_handles_reflection_inheritance_and_branch_receivers() {
    let finding = [
        "<?php function f($x = (new Imagick())->distortImage(0, [], false)) {} f(1); (new ReflectionFunction('f'))->invoke();\n",
        "<?php class P { function m($x = (new Imagick())->distortImage(0, [], false)) {} } class C extends P {} $p = new P(); $p->m(1); $c = new C(); $c->m();\n",
        "<?php class A { function m($x = (new Imagick())->distortImage(0, [], false)) {} } class B extends A { function m($x = null) {} } $a = new A(); $a->m(1); if ($argc > 1) { $a = new B(); } $a->m();\n",
    ];
    for source in finding {
        let findings = prepared_stub_findings(source);
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "unsupplied default must survive the prepass: {source} -> {findings:?}"
        );
    }
    let no_finding = [
        "<?php class P { function m($x = (new Imagick())->distortImage(0, [], false)) {} } class C extends P {} $p = new P(); $p->m(1); $c = new C(); $c->m(2);\n",
    ];
    for source in no_finding {
        let findings = prepared_stub_findings(source);
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "fully supplied inherited default must clear safely: {source} -> {findings:?}"
        );
    }
}

/// Calls routed through a trait-provided method clear that trait method's supplied default,
/// including nested trait compositions, while an omitted argument keeps the default live.
#[test]
fn stub_prepass_clears_trait_supplied_defaults() {
    let no_finding = [
        "<?php trait T { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class C { use T; } $c = new C(); $c->m(5);\n",
        "<?php trait U { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } trait T { use U; } class C { use T; } $c = new C(); $c->m(5);\n",
        "<?php trait T { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class P { use T; } class C extends P {} $c = new C(); $c->m(5);\n",
    ];
    for source in no_finding {
        let findings = prepared_stub_findings(source);
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "fully supplied trait default must clear safely: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php trait T { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class C { use T; } $c = new C(); $c->m();\n",
        "<?php trait T { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class C { use T; } class D { use T; } $c = new C(); $d = new D(); $c->m(5); $d->m();\n",
    ];
    for source in finding {
        let findings = prepared_stub_findings(source);
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "omitted trait default must survive the prepass: {source} -> {findings:?}"
        );
    }
}

/// Early returns keep the caller's receiver on paths that skip a definite global write.
#[test]
fn stub_early_returns_keep_caller_receiver_when_write_is_skipped() {
    let source = "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } function change($flag) { global $i; if ($flag) return; $i = new Mine(); } $i = $GLOBALS['x'] ?? new Imagick(); change($argc > 1); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(source));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "an early return must keep the caller receiver reachable: {findings:?}"
    );
    let method_source = "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } class Helper { public function change($flag) { global $i; if ($flag) return; $i = new Mine(); } } $i = $GLOBALS['x'] ?? new Imagick(); $h = new Helper(); $h->change($argc > 1); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(method_source));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "an early-returning method must keep the caller receiver reachable: {findings:?}"
    );
    let partial_early_return = "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } function change($flag, $other) { global $i; if ($flag) { if ($other) { $i = new Mine(); } return; } $i = new Mine(); } $i = $GLOBALS['x'] ?? new Imagick(); change($argc > 1, $argc > 2); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(partial_early_return));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "an early return whose conditional write is skipped must keep the caller receiver: {findings:?}"
    );
    let all_write = "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } function change($flag) { global $i; if ($flag) { $i = new Mine(); return; } $i = new Mine(); } $i = $GLOBALS['x'] ?? new Imagick(); change($argc > 1); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(all_write));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "all normal exits assign Mine: {findings:?}"
    );
    let unknown_write = "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } function change() { global $i; $i = $GLOBALS['y']; } $i = $GLOBALS['x'] ?? new Imagick(); change(); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(unknown_write));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "an unconditional unknown write must clear the old receiver: {findings:?}"
    );
}

/// A finally block runs on pending returns and thrown exceptions, not on exit(), and its
/// assignments update the global receiver carried out of the callable.
#[test]
fn stub_try_finally_updates_returned_global_receiver() {
    let finally_overwrites = "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } function f() { global $i; try { $i = new Imagick(); return; } finally { $i = new Mine(); } } $i = new Imagick(); f(); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(finally_overwrites));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "finally must run on a pending return: {findings:?}"
    );
    let finally_imagick = "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } function f() { global $i; try { $i = new Mine(); return; } finally { $i = new Imagick(); } } $i = new Mine(); f(); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(finally_imagick));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "finally must run on a pending return and publish its receiver: {findings:?}"
    );
    let throw_finally_return = "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } function f() { global $i; try { throw new Exception(); } finally { $i = new Imagick(); return; } } $i = new Mine(); f(); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(throw_finally_return));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a return from finally overrides a throw and publishes its receiver: {findings:?}"
    );
    let exit_skips_finally = "<?php class Mine { public function distortImage($a, $b, $c) { return 1; } } function f() { global $i; try { exit; } finally { $i = new Imagick(); return; } } $i = new Mine(); f(); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(exit_skips_finally));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "exit() must not execute finally or publish its receiver: {findings:?}"
    );
}

/// A reference to a dynamic `$GLOBALS[$key]` cell can address any global, so writes through
/// it clear receiver facts in both callable summaries and direct top-level scans.
#[test]
fn stub_dynamic_globals_reference_alias_invalidates_unknown_globals() {
    let no_finding = [
        "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } $GLOBALS['i'] = new Imagick(); function w($k) { $a =& $GLOBALS[$k]; $a = new Mine(); } w('i'); $GLOBALS['i']->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } $GLOBALS['i'] = new Imagick(); $k = 'i'; $a =& $GLOBALS[$k]; $a = new Mine(); $GLOBALS['i']->distortImage(0, [], false);\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "dynamic global alias writes must invalidate the old receiver: {source} -> {findings:?}"
        );
    }
}

/// Nested array assignment evaluates its lvalue before its RHS, so the RHS class wins in either
/// direction; scan receiver state must agree with that evaluation order.
#[test]
fn stub_nested_array_assignment_evaluates_target_before_value() {
    let finding = "<?php $arr = []; $i = new Imagick(); $arr[$i = new Mine()][0] = ($i = new Imagick()); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(finding));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "the RHS Imagick assignment must be the final receiver: {findings:?}"
    );
    let no_finding = "<?php $arr = []; $i = new Imagick(); $arr[$i = new Imagick()][0] = ($i = new Mine()); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(no_finding));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "the RHS Mine assignment must clear the target-index Imagick receiver: {findings:?}"
    );
}

/// A same-line `default:` label before a `case` falls through in source order; the case body
/// must run after the default body rather than being reordered by equal source positions.
#[test]
fn stub_same_line_switch_default_precedes_case_in_source_order() {
    let no_finding = "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } $i = $GLOBALS['x']; switch ($x) { default: $i = new Imagick(); case 1: $i = new Mine(); } $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(no_finding));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "case body after default must win on every path: {findings:?}"
    );
    let finding = "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } $i = $GLOBALS['x']; switch ($x) { default: $i = new Mine(); case 1: $i = new Imagick(); } $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(finding));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "fallthrough into the Imagick case body must report: {findings:?}"
    );
}

/// Inner-loop jumps and exceptions caught inside a try must not feed impossible receiver
/// states into an enclosing finally body; an incompatible catch still propagates.
#[test]
fn stub_finally_ignores_inner_loop_jumps_and_caught_throws() {
    let no_finding = [
        "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } $i = $GLOBALS['x']; $i = new Mine(); try { while ($flag) { if ($other) { $i = new Imagick(); break; } } $i = new Mine(); } finally { $i->distortImage(0, [], false); }\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } $i = $GLOBALS['x']; $i = new Mine(); try { while ($flag) { if ($other) { $i = new Imagick(); continue; } } $i = new Mine(); } finally { $i->distortImage(0, [], false); }\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } $i = $GLOBALS['x']; $i = new Mine(); try { try { $i = new Imagick(); throw new Exception('x'); } catch (Exception $e) { $i = new Mine(); } } finally { $i->distortImage(0, [], false); }\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } function may_throw(): void { throw new Exception('x'); } $i = $GLOBALS['x']; $i = new Imagick(); try { try { may_throw(); } catch (Exception $e) { $i = new Mine(); } } finally { $i->distortImage(0, [], false); }\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } $i = new Imagick(); try { throw new Exception('x'); } catch (Exception $e) { $i = new Mine(); } finally { $i->distortImage(0, [], false); }\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "finally must not see inner-loop or caught-throw states: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } $i = new Imagick(); try { try { throw new Exception('x'); } catch (TypeError $e) {} } finally { $i->distortImage(0, [], false); }\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } $i = new Imagick(); try { throw new Exception('x'); } finally { $i->distortImage(0, [], false); }\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "an uncaught or incompatible throw must still reach finally: {source} -> {findings:?}"
        );
    }
}

/// A literal foreach with a possible break retains every element class reachable at the
/// post-loop continuation, not just the last element's class.
#[test]
fn stub_foreach_literal_break_exit_preserves_every_element_class() {
    let finding = [
        "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } foreach ([new Imagick(), new Mine()] as $i) { if ($argc > 1) { break; } } $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } foreach ([new Mine(), new Imagick()] as $i) { if ($argc > 1) { break; } } $i->distortImage(0, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "a literal foreach break must keep the earlier element class: {source} -> {findings:?}"
        );
    }
    let no_finding = "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } foreach ([new Mine(), new Mine()] as $i) { if ($argc > 1) { break; } } $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(no_finding));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a homogeneous supported literal with break stays inert: {findings:?}"
    );
}

/// A conditional break inside an always-loop eval does not make the loop terminal, while a
/// direct unconditional break stays reachable and unconditional exit still terminates.
#[test]
fn stub_eval_conditional_break_keeps_loop_reachable() {
    let finding = [
        "<?php $i = new Imagick(); $flag = $argc > 1; eval('while (true) { if ($flag) { break; } exit; }'); $i->distortImage(0, [], false);\n",
        "<?php $i = new Imagick(); $flag = $argc > 1; eval('for (;;) { if ($flag) { break; } exit; }'); $i->distortImage(0, [], false);\n",
        "<?php $i = new Imagick(); $flag = $argc > 1; eval('do { if ($flag) { break; } exit; } while (true);'); $i->distortImage(0, [], false);\n",
        "<?php $i = new Imagick(); eval('while (true) { break; }'); $i->distortImage(0, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "a conditional loop break leaves the caller reachable: {source} -> {findings:?}"
        );
    }
    let no_finding = "<?php $i = new Imagick(); eval('while (true) { exit(0); }'); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(no_finding));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "an always-loop without a break still terminates on exit: {findings:?}"
    );
}

/// Stacked match/switch patterns keep earlier matchable arms live before a later terminating
/// pattern, and the continuation stays reachable for those arms.
#[test]
fn stub_stacked_patterns_keep_earlier_matchable_arms() {
    let finding = [
        "<?php $i = new Imagick(); $x = $argc > 1 ? 1 : 2; $v = match ($x) { 1, exit() => 1 }; $i->distortImage(0, [], false);\n",
        "<?php $i = new Imagick(); $x = $argc > 1 ? 1 : 2; switch ($x) { case 1: case exit(): $v = 1; break; } $i->distortImage(0, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "an earlier stacked pattern can match before the terminating pattern: {source} -> {findings:?}"
        );
    }
    let no_finding = [
        "<?php $x = $argc > 1 ? 1 : 2; $v = match ($x) { exit() => 1, 1 => 2 }; $i = new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php $x = $argc > 1 ? 1 : 2; switch ($x) { case exit(): $v = 1; break; } $i = new Imagick(); $i->distortImage(0, [], false);\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "a leading terminating pattern leaves the continuation dead: {source} -> {findings:?}"
        );
    }
}

/// Dynamic `unset($GLOBALS[$key])` clears a definite class written through a literal global
/// key, while a write without the unset still publishes the receiver.
#[test]
fn stub_dynamic_globals_unset_clears_direct_global_fact() {
    let no_finding = "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } function w() { $GLOBALS['i'] = new Imagick(); $key = 'i'; unset($GLOBALS[$key]); } $i = new Mine(); w(); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(no_finding));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "dynamic global unset must clear the written class fact: {findings:?}"
    );
    let finding = "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } function w() { $GLOBALS['i'] = new Imagick(); } $i = new Mine(); w(); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(finding));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a surviving direct global write must still publish the receiver: {findings:?}"
    );
}

/// A callable whose every reachable path throws terminates the caller path, while one that
/// can return normally keeps following code reachable.
#[test]
fn stub_always_throwing_callable_termination_is_path_sensitive() {
    let no_finding = "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } function fail() { throw new Exception(); } $i = new Imagick(); fail(); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(no_finding));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "an always-throwing call makes following code unreachable: {findings:?}"
    );
    let finding = "<?php class Mine { public function distortImage($a,$b,$c){ return 1; } } function maybe_throw($flag) { if ($flag) { throw new Exception(); } } $i = new Imagick(); maybe_throw($argc); $i->distortImage(0, [], false);\n";
    let findings = stub_findings(&parse(finding));
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a callable that can return keeps following code reachable: {findings:?}"
    );
}

/// Always-throwing user methods and nested free-function calls terminate the calling path,
/// including `new C()->fail()`, `$this->fail()`, trait-provided methods, and global writers
/// that never return normally.
#[test]
fn stub_always_throwing_methods_and_nested_helpers_terminate_paths() {
    let no_finding = [
        "<?php class C { public function fail(): void { throw new Exception('boom'); } } $i = new Imagick(); (new C())->fail(); $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } function always_throw(): void { throw new Exception('boom'); } function change(): void { global $i; always_throw(); $i = new Imagick(); } $i = $GLOBALS['x'] ?? new Mine(); change(); $i->distortImage(0, [], false);\n",
        "<?php trait T { public function fail(): void { throw new Exception(); } } class C { use T; } $i = new Imagick(); (new C())->fail(); $i->distortImage(0, [], false);\n",
        "<?php class C { private function fail(): void { throw new Exception(); } public function run(): void { $this->fail(); $i = new Imagick(); $i->distortImage(0, [], false); } } (new C())->run();\n",
        "<?php class C { public function fail(): void { throw new Exception(); } } $i = new Imagick(); $flag = $argc > 1; if ($flag) { (new C())->fail(); } else { (new C())->fail(); } $i->distortImage(0, [], false);\n",
        "<?php class P { public function fail(): void { throw new Exception(); } } class C extends P {} $i = new Imagick(); (new C())->fail(); $i->distortImage(0, [], false);\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "an always-throwing method/helper makes following code unreachable: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php class C { public function maybe(): void { if ($argc) { throw new Exception(); } } } $i = new Imagick(); (new C())->maybe(); $i->distortImage(0, [], false);\n",
        "<?php function maybe_throw($flag): void { if ($flag) { throw new Exception(); } } function change(): void { global $i; maybe_throw($argc); $i = new Imagick(); } $i = new Mine(); change(); $i->distortImage(0, [], false);\n",
        "<?php class P { public function fail(): void { throw new Exception(); } } class C extends P { public function fail(): void {} } $i = new Imagick(); (new C())->fail(); $i->distortImage(0, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "a method/helper that can return keeps following code reachable: {source} -> {findings:?}"
        );
    }
}

/// Unconditional infinite loops never reach their normal continuation, while a loop that can
/// break keeps the post-loop path reachable.
#[test]
fn stub_infinite_loops_terminate_after_the_loop() {
    let no_finding = [
        "<?php while (true) { throw new Exception(); } $i = new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php do { throw new Exception(); } while (true); $i = new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php for (;;) { throw new Exception(); } $i = new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php for (; true; ) { return; } $i = new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php function spin(): void { while (true) { return; } $i = new Imagick(); $i->distortImage(0, [], false); } spin();\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "an infinite loop without a break leaves following code dead: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php while (true) { if ($argc) { break; } } $i = new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php do { if ($argc) { break; } } while (true); $i = new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php for (;;) { if ($argc) { break; } } $i = new Imagick(); $i->distortImage(0, [], false);\n",
        "<?php while (true) { break; } $i = new Imagick(); $i->distortImage(0, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "a loop break keeps the continuation reachable: {source} -> {findings:?}"
        );
    }
}

/// Callable and closure bodies isolate local closure-variable bindings from enclosing scopes,
/// and function declarations scanned after an early top-level exit still analyze their bodies.
#[test]
fn stub_callable_scopes_isolate_closure_maps_and_dead_outer_paths() {
    let no_finding = [
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } function change(): void { global $i; $i = new Mine(); } $i = new Imagick(); $f = 'change'; function decoy(): void { $f = function (): void {}; } decoy(); $f(); $i->distortImage(0, [], false);\n",
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } $i = new Imagick(); $f = function () use (&$i) { $i = new Mine(); }; function decoy(): void { $f = function () use (&$x) { $x = new Imagick(); }; } decoy(); $f(); $i->distortImage(0, [], false);\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "callable-local closure maps must not leak to sibling/outer scopes: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php class Mine { public function distortImage($a,$b,$c){ return true; } } $i = new Mine(); $f = function () use (&$i) { $i = new Imagick(); }; function decoy(): void { $f = function () use (&$x) { $x = new Mine(); }; } decoy(); $f(); $i->distortImage(0, [], false);\n",
        "<?php echo f(); exit; function f(): void { $i = new Imagick(); $i->distortImage(0, [], false); }\n",
        "<?php echo f(); return; function f(): void { $i = new Imagick(); $i->distortImage(0, [], false); }\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "captured closure maps and hoisted declarations must keep reachable receiver pairs: {source} -> {findings:?}"
        );
    }
}

/// Literal-eval terminal classification follows switch cases, stacked match labels, and
/// try/finally exit precedence, while infinite loops still terminate their finally body.
#[test]
fn stub_literal_eval_switch_match_and_finally_precedence() {
    let no_finding = [
        "<?php $i = new Imagick(); eval('switch (1) { case 1: exit(0); default: exit(0); }'); $i->distortImage(0, [], false);\n",
        "<?php $i = new Imagick(); eval('match (1) { exit(0) => 1, default => 1 };'); $i->distortImage(0, [], false);\n",
        "<?php $i = new Imagick(); try { eval('try { exit(0); } finally { throw new Exception(); }'); } catch (Exception $e) { $i->distortImage(0, [], false); }\n",
        "<?php $i = new Imagick(); try { eval('try { throw new Exception(); } finally { exit(0); }'); } catch (Exception $e) { $i->distortImage(0, [], false); }\n",
        "<?php $i = new Imagick(); try { while (true) { exit(0); } } finally { $i->distortImage(0, [], false); }\n",
        "<?php $i = new Imagick(); try { switch (1) { default: exit(0); } } finally { $i->distortImage(0, [], false); }\n",
        "<?php $i = new Imagick(); try { eval('while (true) { switch (1) { case 1: exit(0); default: exit(0); } }'); } finally { $i->distortImage(0, [], false); }\n",
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "terminal eval switch/match/finally paths must keep the continuation dead: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php $i = new Imagick(); try { eval('switch (1) { case 1: throw new Exception(); default: throw new Exception(); }'); } catch (Exception $e) { $i->distortImage(0, [], false); }\n",
        "<?php $i = new Imagick(); try { eval('try { throw new Exception(); } finally { throw new Exception(); }'); } catch (Exception $e) { $i->distortImage(0, [], false); }\n",
        "<?php $i = new Imagick(); eval('match (1) { 1, exit(0) => 1, default => 1 };'); $i->distortImage(0, [], false);\n",
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "reachable switch/match/finally throw or earlier match paths must keep receiver pairs: {source} -> {findings:?}"
        );
    }
}

/// Overridden trait methods are not kept live on behalf of a user that resolves the same name
/// to its own declaration, while a genuine trait user still reports the trait body's stub.
#[test]
fn stub_overridden_trait_method_is_dead_for_the_overriding_class() {
    let no_finding = "<?php trait T { public function run() { $i = new Imagick(); $i->distortImage(0, [], false); } } class C { use T; public function run() { echo \"ok\n\"; } } (new C())->run();\n";
    let findings = prepared_stub_findings(no_finding);
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "an overridden trait method must not report through the overriding class: {findings:?}"
    );
    let finding = "<?php trait T { public function run() { $i = new Imagick(); $i->distortImage(0, [], false); } } class C { use T; } (new C())->run();\n";
    let findings = prepared_stub_findings(finding);
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a non-overridden trait method must still report: {findings:?}"
    );
}

/// Mixed positional/named calls count as supplying a parameter; `for` evaluates its body before
/// the update, so loop-carried receivers reach the update's call shape.
#[test]
fn stub_supplied_defaults_normalize_named_and_loop_order() {
    let no_finding = [
        "<?php class C { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } $c = new C(); $c->m(5); $c->m(x: 6);\n",
        "<?php class A { public function m($x = 1) { return 1; } } class B extends A { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } $o = new A(); for ($i = 0; $i < 2; $o->m(5)) { $o = new B(); $i++; if ($i >= 2) { break; } }\n",
        "<?php if ($argc > 1) { $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; } else { $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; } $f(x: 1);\n",
        "<?php class Box { function __construct($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } new Box(1); $f = function ($v = new Box(2)) { return $v; }; $f();\n",
    ];
    for source in no_finding {
        let findings = prepared_stub_findings(source);
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "every recorded call supplies the default here: {source} -> {findings:?}"
        );
    }
    let finding = [
        "<?php class C { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } $c = new C(); $c->m(5); $c->m();\n",
        "<?php function f($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; } f(X: 1);\n",
        "<?php class C { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } $c = new C(); $c->m(X: 1);\n",
        "<?php $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $F = function ($y = 0) { return 1; }; $f(y: 1); $F(y: 1);\n",
        "<?php function seedA() { $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return $x; }; return $f; } function seedB() { $f = function ($y = 0) { return $y; }; $f(y: 1); } seedA(); seedB();\n",
        "<?php if ($argc > 1) { $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; } else { $f = function ($y = 0, ...$rest) { return 1; }; } $f(y: 1);\n",
        "<?php class Box { function __construct($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } new Box(1); $f = function ($v = new Box()) { return $v; }; $f();\n",
        "<?php $f = function ($y = 0, ...$rest) { return 1; }; $n = 0; while ($n++ < 2) { $f(y: 1); $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $f(x: 1); }\n",
        "<?php $f = function ($y = 0, ...$rest) { return 1; }; for ($n = 0; $n < 2; $n++) { $f(y: 1); $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $f(x: 1); }\n",
        "<?php $f = function ($y = 0, ...$rest) { return 1; }; $n = 0; do { $f(y: 1); $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $f(x: 1); $n++; } while ($n < 2);\n",
        "<?php $f = function ($y = 0, ...$rest) { return 1; }; foreach ([1, 2] as $n) { $f(y: 1); $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $f(x: 1); }\n",
        "<?php $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $f(x: 1); ($argc > 1) && ($f = function ($y = 0, ...$rest) { return 1; }); $f(y: 1);\n",
        "<?php $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $f(x: 1); ($argc > 1) || ($f = function ($y = 0, ...$rest) { return 1; }); $f(y: 1);\n",
        "<?php $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $f(x: 1); $v = $GLOBALS['maybe'] ?? ($f = function ($y = 0, ...$rest) { return 1; }); $f(y: 1);\n",
        "<?php $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $f(x: 1); $v = $argc ?: ($f = function ($y = 0, ...$rest) { return 1; }); $f(y: 1);\n",
        "<?php $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $f(x: 1); $v = $argc > 1 ? ($f = function ($y = 0, ...$rest) { return 1; }) : 0; $f(y: 1);\n",
        "<?php $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $f(x: 1); $v = match ($argc) { 1 => ($f = function ($y = 0, ...$rest) { return 1; }), default => 0 }; $f(y: 1);\n",
        "<?php class A { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { public function m() { return 1; } } $o = new A(); $o->m(1); ($argc > 1) && ($o = new B()); $o->m();\n",
        "<?php class A { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { public function m() { return 1; } } $o = new A(); $o->m(1); $v = $argc > 1 ? ($o = new B()) : 0; $o->m();\n",
        "<?php class A { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { public function m() { return 1; } } $o = new A(); $o->m(1); $v = match ($argc) { 1 => ($o = new B()), default => 0 }; $o->m();\n",
        "<?php class A { public function m($y = 0, ...$rest) { return 1; } } class B { public function m($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; } } $o = new A(); $n = 0; while ($n++ < 2) { $o->m(y: 1); $o = new B(); $o->m(x: 1); }\n",
        "<?php class A { public function m($y = 0, ...$rest) { return 1; } } class B { public function m($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; } } $o = new A(); $n = 0; do { $o->m(y: 1); $o = new B(); $o->m(x: 1); $n++; } while ($n < 2);\n",
        "<?php class A { public function m($y = 0, ...$rest) { return 1; } } class B { public function m($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; } } $o = new A(); for ($n = 0; $n < 2; $n++) { $o->m(y: 1); $o = new B(); $o->m(x: 1); }\n",
        "<?php class A { public function m($y = 0, ...$rest) { return 1; } } class B { public function m($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; } } $o = new A(); foreach ([1, 2] as $n) { $o->m(y: 1); $o = new B(); $o->m(x: 1); }\n",
        "<?php class A { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { public function m() { return 1; } } class C { public function set($v) { return 1; } } $o = new A(); $o->m(1); $c = $argc > 1 ? new C() : null; $c?->set($o = new B()); $o->m();\n",
        "<?php class C { public function set($v) { return 1; } } $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $f(x: 1); $c = $argc > 1 ? new C() : null; $c?->set($f = function ($y = 0, ...$rest) { return 1; }); $f(y: 1);\n",
        "<?php class A { function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { function m($x = 0) { return 1; } } function replace(&$v) { $v = new A(); } $o = new A(); $o->m(1); $o = new B(); replace($o); $o->m();\n",
        "<?php class A { function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { function m($x = 0) { return 1; } } class Replacer { function replace(&$v) { $v = new A(); } } $o = new A(); $o->m(1); $o = new B(); (new Replacer())->replace($o); $o->m();\n",
        "<?php class A { function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { function m($x = 0) { return 1; } } $o = new A(); $o->m(1); $o = new B(); $replace = function (&$v) { $v = new A(); }; $replace($o); $o->m();\n",
        "<?php class A { function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { function m($x = 0) { return 1; } } $o = new A(); $o->m(1); $o = new B(); try { if ($argc > 1) { $o = new A(); throw new Exception(); } } catch (Exception $e) { $o->m(); }\n",
        "<?php class A { function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { function m($x = 0) { return 1; } } function change() { global $o; $o = new A(); } $o = new A(); $o->m(1); $o = new B(); change(); $o->m();\n",
        "<?php class A { function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { function m($x = 0) { return 1; } } class Changer { function change() { global $o; $o = new A(); } } $o = new A(); $o->m(1); $o = new B(); (new Changer())->change(); $o->m();\n",
        "<?php class A { function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { function m($x = 0) { return 1; } } $o = new A(); $o->m(1); $o = new B(); $change = function () use (&$o) { $o = new A(); }; $change(); $o->m();\n",
        "<?php $f = function ($x = (new Imagick())->distortImage(0, [], false), ...$rest) { return 1; }; $f(x: 1); $change = function () use (&$f) { $f = function ($y = 0, ...$rest) { return 1; }; }; $change(); $f(y: 1);\n",
        "<?php class A { function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { function m($x = 0) { return 1; } } $o = new A(); $o->m(1); $o = new B(); $alias =& $o; $alias = new A(); $o->m();\n",
        "<?php class A { function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { function m($x = 0) { return 1; } } $seed = new A(); $seed->m(1); $o = new B(); switch ($argc) { case 1: $o = new A(); case 2: $o->m(); break; default: break; }\n",
        "<?php class A { function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } } class B { function m($x = 0) { return 1; } } $o = new A(); $o->m(1); function run() { $o = new B(); global $o; $o->m(); } run();\n",
    ];
    for source in finding {
        let findings = prepared_stub_findings(source);
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "an omitted or case-mismatched call keeps the default live: {source} -> {findings:?}"
        );
    }
}

/// A circular parent chain in an invalid program must terminate the flow metadata walk instead
/// of looping forever before the checker can diagnose it.
#[test]
fn stub_circular_inheritance_metadata_walk_terminates() {
    let _ = prepared_stub_findings(
        "<?php class A extends B { function m() {} } class B extends A {}\n",
    );
}

/// Closure-literal parameter defaults clear when every invocation supplies them, both for a
/// variable-held closure and an immediate call.
#[test]
fn stub_closure_supplied_defaults_clear_on_every_call_shape() {
    let no_finding = [
        "<?php $f = function ($x = (new Imagick())->distortImage(0, [], false)) { return 1; }; $f(5);\n",
        "<?php (function ($x = (new Imagick())->distortImage(0, [], false)) { echo $x; })(5);\n",
    ];
    for source in no_finding {
        let findings = prepared_stub_findings(source);
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "supplied closure defaults stay inert: {source} -> {findings:?}"
        );
    }
    let finding = "<?php $f = function ($x = (new Imagick())->distortImage(0, [], false)) { return 1; }; $f();\n";
    let findings = prepared_stub_findings(finding);
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "an omitted closure argument keeps the default live: {findings:?}"
    );
}

/// A literal eval fragment that can throw on one path does not become a definite caller exit.
#[test]
fn stub_literal_eval_conditional_throw_keeps_catch_receiver() {
    let finding = "<?php $i = new Imagick(); $x = $argc > 1; try { eval('if ($x) { throw new Exception(); } exit;'); } catch (Exception $e) { $i->distortImage(0, [], false); }\n";
    let findings = prepared_stub_findings(finding);
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "a conditional throw inside eval must reach the outer catch receiver: {findings:?}"
    );
    let no_finding = "<?php $i = new Imagick(); eval('throw new Exception();'); $i->distortImage(0, [], false);\n";
    let findings = prepared_stub_findings(no_finding);
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "an unconditional eval throw still terminates the caller: {findings:?}"
    );
}

/// Callback-taking builtins and interprocedural direct `$GLOBALS` writes invalidate or update
/// top-level receiver facts, while `$GLOBALS` writes inside a function stay separate from a
/// same-named local and `$GLOBALS['i'] ??=` keeps a known non-null receiver.
#[test]
fn stub_globals_scopes_callbacks_and_coalesce_keep_receiver_facts() {
    let no_finding = [
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
function change() { $GLOBALS['i'] = new Mine(); }
function setup() { $GLOBALS['i'] = new Imagick(); change(); }
setup(); $i->distortImage(0, [], false);"#,
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
function change() { $GLOBALS['i'] = new Mine(); }
$GLOBALS['i'] = new Imagick(); call_user_func('change'); $i->distortImage(0, [], false);"#,
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
function f() { $i = new Mine(); $GLOBALS['i'] = new Imagick(); $i->distortImage(0, [], false); }
f();"#,
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "callback/global invalidation or local scope must drop the stale Imagick receiver: {source} -> {findings:?}"
        );
    }
    let finding = [
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
function change() { $GLOBALS['i'] = new Imagick(); }
$GLOBALS['i'] = new Mine(); array_map('change', [1]); $i->distortImage(0, [], false);"#,
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
function f() { $i = new Imagick(); $GLOBALS['i'] = new Mine(); $i->distortImage(0, [], false); }
f();"#,
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
function f() { $i = new Imagick(); unset($GLOBALS['i']); $i->distortImage(0, [], false); }
f();"#,
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
$GLOBALS['i'] = new Imagick(); $GLOBALS['i'] ??= new Mine(); $GLOBALS['i']->distortImage(0, [], false);"#,
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "the reachable Imagick receiver must still report its stub: {source} -> {findings:?}"
        );
    }
}

/// Associative and mixed literal foreach bodies scan every element class, and by-reference
/// closure captures use invocation-time receiver bindings without erasing the caller's value
/// when the closure body never writes the capture.
#[test]
fn stub_assoc_foreach_and_byref_closure_captures_follow_invocation_state() {
    let finding = [
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
foreach (['k' => new Imagick()] as $i) { $i->distortImage(0, [], false); }"#,
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
foreach ([new Mine(), 'k' => new Imagick()] as $i) { $i->distortImage(0, [], false); }"#,
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
$GLOBALS['seed'] = new Mine(); $i = $GLOBALS['seed'];
$g = function () use (&$i) { $i->distortImage(0, [], false); };
$i = new Imagick(); $g();"#,
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
$i = new Imagick(); $g = function () use (&$i) {}; $g(); $i->distortImage(0, [], false);"#,
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
$i = new Mine(); $g = function () use (&$i) { $i = new Imagick(); }; $g(); $i->distortImage(0, [], false);"#,
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "associative literals and by-reference captures must reach the Imagick stub: {source} -> {findings:?}"
        );
    }
    let no_finding = [
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
foreach (['k' => new Mine(), 'j' => new Mine()] as $i) { $i->distortImage(0, [], false); }"#,
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } }
$i = new Imagick(); $g = function () use (&$i) { $i = new Mine(); }; $g(); $i->distortImage(0, [], false);"#,
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "supported associative elements and capture writes must stay inert: {source} -> {findings:?}"
        );
    }
}

/// Error-suppressed closure literals still participate in supplied-default clearing and unused
/// closure body stripping in the stub prepasses.
#[test]
fn stub_error_suppressed_closures_clear_supplied_and_unused_defaults() {
    let no_finding = [
        r#"<?php $f = @function ($x = (new Imagick())->distortImage(0, [], false)) { return $x; }; echo $f(1);"#,
        r#"<?php $f = @function () { $i = new Imagick(); $i->distortImage(0, [], false); }; echo "ok";"#,
    ];
    for source in no_finding {
        let findings = prepared_stub_findings(source);
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "supplied or unused `@` closure artifacts must stay inert: {source} -> {findings:?}"
        );
    }
    let finding = r#"<?php $f = @function ($x = (new Imagick())->distortImage(0, [], false)) { return $x; }; echo $f();"#;
    let findings = prepared_stub_findings(finding);
    assert!(
        findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "an omitted supplied default under `@` stays live: {findings:?}"
    );
}

/// A literal eval fragment executing `include`/`require` invalidates local receiver bindings
/// because the included file runs in the caller scope and can rebind variables.
#[test]
fn stub_eval_fragment_include_invalidates_local_receivers() {
    let no_finding = [
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } } $i = new Imagick(); eval('include "other.php";'); $i->distortImage(0, [], false);"#,
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } } $i = new Mine(); eval('$v = include "other.php";'); $i->distortImage(0, [], false);"#,
        r#"<?php class Mine { function distortImage($a, $b, $c) { return 1; } } $i = new Imagick(); eval('require "other.php";'); $i->distortImage(0, [], false);"#,
    ];
    for source in no_finding {
        let findings = stub_findings(&parse(source));
        assert!(
            !findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "eval-fragment include must clear stale receiver facts: {source} -> {findings:?}"
        );
    }
}

/// Overwriting a closure variable through by-reference arguments or `$GLOBALS` removes its
/// stale global-effect summary, so invoking the overwritten variable no longer mutates globals.
#[test]
fn stub_closure_overwrites_clear_stale_global_effects() {
    let no_finding = r#"<?php class Mine { public function distortImage($a, $b, $c) { return true; } } $i = $GLOBALS['i'] ?? new Imagick(); $f = function () { global $i; $i = new Mine(); }; $f(); $i->distortImage(0, [], false);"#;
    let findings = stub_findings(&parse(no_finding));
    assert!(
        !findings.iter().any(|line| line.contains("Imagick::distortImage")),
        "the live closure replaces the global receiver: {findings:?}"
    );
    let finding = [
        r#"<?php class Mine { public function distortImage($a, $b, $c) { return true; } } $i = $GLOBALS['i'] ?? new Imagick(); $f = function () { global $i; $i = new Mine(); }; function replace(&$slot) { $slot = function () {}; } replace($f); $f(); $i->distortImage(0, [], false);"#,
        r#"<?php class Mine { public function distortImage($a, $b, $c) { return true; } } $i = $GLOBALS['i'] ?? new Imagick(); $f = function () { global $i; $i = new Mine(); }; $GLOBALS['f'] = function () {}; $f(); $i->distortImage(0, [], false);"#,
    ];
    for source in finding {
        let findings = stub_findings(&parse(source));
        assert!(
            findings.iter().any(|line| line.contains("Imagick::distortImage")),
            "an overwritten closure must not mask the remaining Imagick receiver: {source} -> {findings:?}"
        );
    }
}
