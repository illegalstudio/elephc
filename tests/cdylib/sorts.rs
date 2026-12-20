//! Purpose:
//! Sorts of two or more elements run inside a cdylib export: `sort`, `rsort`, `asort` and `ksort`
//! over small and large int, float, string and mixed arrays return a checksum to a C host instead
//! of killing the process. `usort`/`uasort` are not covered: the cdylib safety analysis refuses an
//! export that reaches them ("opaque runtime callback"), so no host can ever run them.
//!
//! Called from:
//! - `cargo test --test integration cdylib_tests::sorts::` through Rust's harness.
//!
//! Key details:
//! - The sorts charge their scratch buffers against `memory_limit` through
//!   `elephc_memory_charge`, which returns 0 inside an active cdylib boundary when the charge would
//!   cross the ceiling. These fixtures stay far below the ceiling, so every charge must be accepted.

use super::*;

/// Exports whose checksum depends on every element landing in sorted order.
const PHP: &str = r#"<?php
function checksum(array $a): int {
    $sum = 0;
    $i = 0;
    foreach ($a as $v) {
        $i++;
        $sum = ($sum * 31 + (int) $v * $i) % 1000000007;
    }
    return $sum;
}

function build(int $n): array {
    $a = [];
    $x = 12345;
    for ($i = 0; $i < $n; $i++) {
        $x = ($x * 1103515245 + 12345) % 2147483648;
        $a[] = $x % 100000;
    }
    return $a;
}

#[Export]
function sort_ints(int $n): int {
    $a = build($n);
    sort($a);
    rsort($a);
    sort($a);
    return checksum($a);
}

#[Export]
function sort_mixed(int $n): int {
    $a = [];
    for ($i = 0; $i < $n; $i++) {
        $a[] = ($i % 3 == 0) ? (string) (($i * 7919) % 1000) : (($i * 7919) % 1000);
    }
    sort($a);
    return checksum($a);
}

#[Export]
function sort_floats(int $n): int {
    $a = [];
    for ($i = 0; $i < $n; $i++) {
        $a[] = (($i * 7919) % 1000) / 8;
    }
    sort($a);
    return checksum($a);
}

#[Export]
function sort_assoc(int $n): int {
    $a = ['k' => 0];
    foreach (build($n) as $i => $v) {
        $a['k' . $i] = $v;
    }
    asort($a);
    $s = checksum($a);
    ksort($a);
    return ($s + checksum($a)) % 1000000007;
}
"#;

/// A dlopen host that runs every export at 10 and 10000 elements and prints the results.
const HOST: &str = r#"
#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>

int main(int argc, char **argv) {
    if (argc != 2) return 1;
    void *lib = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL);
    if (!lib) { fprintf(stderr, "dlopen: %s\n", dlerror()); return 2; }
    int32_t (*init)(void) = (int32_t (*)(void))dlsym(lib, "elephc_init");
    int32_t (*status)(void) = (int32_t (*)(void))dlsym(lib, "elephc_last_status");
    void (*shutdown)(void) = (void (*)(void))dlsym(lib, "elephc_shutdown");
    const char *names[] = {"sort_ints", "sort_mixed", "sort_floats", "sort_assoc"};
    int64_t (*fns[4])(int64_t);
    for (int i = 0; i < 4; i++) {
        fns[i] = (int64_t (*)(int64_t))dlsym(lib, names[i]);
        if (!fns[i]) { fprintf(stderr, "dlsym %s\n", names[i]); return 3; }
    }
    if (!init || !status || !shutdown) return 3;
    if (init() != 0) return 4;
    int64_t sizes[] = {10, 10000};
    for (int s = 0; s < 2; s++) {
        for (int i = 0; i < 4; i++) {
            int64_t r = fns[i](sizes[s]);
            printf("%s %lld %lld status=%d\n", names[i], (long long)sizes[s], (long long)r, status());
        }
    }
    shutdown();
    return 0;
}
"#;

/// Compiles the fixture as a cdylib and runs the host against it, returning host stdout.
fn run_host(dir: &Path) -> std::process::Output {
    fs::write(dir.join("sorts.php"), PHP).unwrap();
    let output = elephc_command(dir)
        .args(["--emit", "cdylib", "sorts.php"])
        .output()
        .expect("failed to run elephc");
    assert!(
        output.status.success(),
        "cdylib compilation failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let host = compile_c_host(dir, HOST, "host");
    Command::new(&host)
        .arg(dir.join(shared_lib_name("sorts")))
        .output()
        .expect("failed to run the C host")
}

/// Every sort entry point finishes inside a cdylib at 10 and 10000 elements, and the checksums
/// match a standalone executable compiled from the same functions.
#[test]
fn test_cdylib_exports_sort_without_dying() {
    let dir = make_test_dir("elephc_cdylib_sorts");
    let run = run_host(&dir);
    assert!(
        run.status.success(),
        "C host failed (exit {:?}, signal-killed means the sort died):\n{}{}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
    assert_eq!(stdout.lines().count(), 8, "{stdout}");
    assert!(stdout.lines().all(|l| l.ends_with("status=0")), "{stdout}");

    // The same program as a plain executable gives the reference checksums.
    let main_php = PHP.replace("#[Export]\n", "")
        + r#"
foreach (['sort_ints', 'sort_mixed', 'sort_floats', 'sort_assoc'] as $f) {
    foreach ([10, 10000] as $n) {
        echo $f, ' ', $n, ' ', $f($n), " status=0\n";
    }
}
"#;
    fs::write(dir.join("ref.php"), main_php).unwrap();
    let build = elephc_command(&dir).arg("ref.php").output().expect("failed to run elephc");
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let reference = Command::new(dir.join("ref")).output().unwrap();
    let reference_out = String::from_utf8_lossy(&reference.stdout).into_owned();
    let mut ref_lines: Vec<&str> = reference_out.lines().collect();
    ref_lines.sort();
    let mut host_lines: Vec<&str> = stdout.lines().collect();
    host_lines.sort();
    assert_eq!(host_lines, ref_lines);

    fs::remove_dir_all(&dir).ok();
}

/// Exports that sort a large array under a lowered `memory_limit`.
const LIMIT_PHP: &str = r#"<?php
function limited_sort(int $n, string $limit): int {
    if ($limit !== '') {
        ini_set('memory_limit', $limit);
    }
    $a = [];
    for ($i = 0; $i < $n; $i++) {
        $a[] = ($i * 7919) % 100003;
    }
    sort($a);
    return $a[0] + $a[$n - 1];
}

#[Export]
function sort_roomy(int $n): int {
    return limited_sort($n, '');
}

#[Export]
function sort_tight(int $n): int {
    return limited_sort($n, '2M');
}

#[Export]
function still_alive(int $v): int {
    return $v + 1;
}
"#;

/// A host expecting the roomy sort to succeed, the tight one to report an allocation failure
/// (status 3) instead of killing the process, and a later call to work.
const LIMIT_HOST: &str = r#"
#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>

int main(int argc, char **argv) {
    if (argc != 2) return 1;
    void *lib = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL);
    if (!lib) { fprintf(stderr, "dlopen: %s\n", dlerror()); return 2; }
    int32_t (*init)(void) = (int32_t (*)(void))dlsym(lib, "elephc_init");
    int32_t (*status)(void) = (int32_t (*)(void))dlsym(lib, "elephc_last_status");
    int64_t (*roomy)(int64_t) = (int64_t (*)(int64_t))dlsym(lib, "sort_roomy");
    int64_t (*tight)(int64_t) = (int64_t (*)(int64_t))dlsym(lib, "sort_tight");
    int64_t (*alive)(int64_t) = (int64_t (*)(int64_t))dlsym(lib, "still_alive");
    if (!init || !status || !roomy || !tight || !alive) return 3;
    if (init() != 0) return 4;
    int64_t r = roomy(100000);
    if (status() != 0 || r <= 0) return 5;
    tight(100000);
    if (status() != 3) { fprintf(stderr, "tight status %d\n", status()); return 6; }
    if (alive(41) != 42 || status() != 0) return 7;
    printf("OK\n");
    return 0;
}
"#;

/// Under a `memory_limit` the sort scratch does not fit in, a cdylib export reports the
/// allocation-failure status to the host (the refused charge takes the recoverable exit)
/// rather than killing the host process, and the library stays usable.
#[test]
fn test_cdylib_sort_over_memory_limit_reports_allocation_failure() {
    let dir = make_test_dir("elephc_cdylib_sort_limit");
    fs::write(dir.join("limit.php"), LIMIT_PHP).unwrap();
    let output = elephc_command(&dir)
        .args(["--emit", "cdylib", "limit.php"])
        .output()
        .expect("failed to run elephc");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let host = compile_c_host(&dir, LIMIT_HOST, "host");
    let run = Command::new(&host)
        .arg(dir.join(shared_lib_name("limit")))
        .output()
        .expect("failed to run the C host");
    assert!(
        run.status.success(),
        "C host failed (exit {:?}):\n{}{}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "OK\n");
    fs::remove_dir_all(&dir).ok();
}
