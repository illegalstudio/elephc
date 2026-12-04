//! Purpose:
//! The host's callee-saved registers survive a call into a library export: a C host pins
//! sentinels in them across exports that run stream-filtered `fread()`, return a scalar, an
//! owned string or a PHP exception, and across the lifecycle entries, then checks them.
//!
//! Called from:
//! - `cargo test --test integration cdylib_tests::callee_saved::` through Rust's harness.
//!
//! Key details:
//! - x86_64 (SysV): rbx and r12-r15. The runtime uses r12-r15 as scratch without saving
//!   them (`__rt_fread` -> `__rt_apply_stream_filter`'s base64 branch), so before the
//!   export shim a host got r13-r15 back clobbered. Runs on linux-x86_64 CI hosts.
//! - AArch64 (AAPCS64): x19-x28 and d8-d15, the twin guarding the existing behaviour, which
//!   runs locally on macOS and on linux-aarch64 CI hosts.
//! - The sentinels are loaded and read back inside ONE inline-asm block that also makes the
//!   call, so the C compiler cannot spill or rematerialize them around it.
//! - `weighted_sum` takes eleven integers, so the host passes five stack words on x86_64
//!   (an odd count, exercising the shim's padding and copy) and three on AArch64; the
//!   position weights make a misordered copy visible in the result.

use super::*;

/// Exports reaching the filtered-read runtime path through every wrapper kind.
const PHP: &str = r#"<?php
function filtered_read(string $filter, int $n): string {
    $h = fopen('data.txt', 'r');
    stream_filter_append($h, $filter, STREAM_FILTER_READ);
    $s = fread($h, $n);
    fclose($h);
    return $s;
}

#[Export]
function decoded_len(int $n): int {
    return strlen(filtered_read('convert.base64-decode', $n));
}

#[Export]
function upper(int $n): string {
    return filtered_read('string.toupper', $n);
}

#[Export]
function decode_then_throw(int $n): int {
    $s = filtered_read('convert.base64-decode', $n);
    throw new RuntimeException('decoded ' . strlen($s));
}

#[Export]
function weighted_sum(int $a, int $b, int $c, int $d, int $e, int $f, int $g, int $h,
    int $i, int $j, int $k): int {
    return $a + 2 * $b + 3 * $c + 4 * $d + 5 * $e + 6 * $f + 7 * $g + 8 * $h
        + 9 * $i + 10 * $j + 11 * $k;
}
"#;

/// The file the exports read: base64 of "elephc keeps the host registers intact".
const DATA: &str = "ZWxlcGhjIGtlZXBzIHRoZSBob3N0IHJlZ2lzdGVycyBpbnRhY3Q=";

/// A dlopen host calling each entry through `pinned_call`, which loads distinct sentinels
/// into every callee-saved register, calls, and stores what came back.
const HOST: &str = r#"
#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

/* fn, 8 register-argument words, 6 stack-argument words, result, 18 sentinels in and out. */
struct pin {
    uint64_t fn;
    uint64_t reg[8];
    uint64_t stack[6];
    uint64_t result;
    uint64_t in[18];
    uint64_t out[18];
};

#if defined(__x86_64__)
#define PINNED 5
#define REG_ARGS 6
static const char *names[PINNED] = {"rbx", "r12", "r13", "r14", "r15"};
/* Skip the red zone, align the stack, keep the state pointer in a stack slot, and pass six
   register arguments plus six stack words (a callee taking fewer ignores the rest). */
static void pinned_call(struct pin *state) {
    register struct pin *rdi __asm__("rdi") = state;
    __asm__ volatile(
        "lea -128(%%rsp), %%rsp\n\t"
        "push %%rbp\n\t"
        "mov %%rsp, %%rbp\n\t"
        "and $-16, %%rsp\n\t"
        "sub $16, %%rsp\n\t"
        "mov %%rdi, (%%rsp)\n\t"
        "sub $48, %%rsp\n\t"
        "mov 72(%%rdi), %%rax\n\t"
        "mov %%rax, 0(%%rsp)\n\t"
        "mov 80(%%rdi), %%rax\n\t"
        "mov %%rax, 8(%%rsp)\n\t"
        "mov 88(%%rdi), %%rax\n\t"
        "mov %%rax, 16(%%rsp)\n\t"
        "mov 96(%%rdi), %%rax\n\t"
        "mov %%rax, 24(%%rsp)\n\t"
        "mov 104(%%rdi), %%rax\n\t"
        "mov %%rax, 32(%%rsp)\n\t"
        "mov 112(%%rdi), %%rax\n\t"
        "mov %%rax, 40(%%rsp)\n\t"
        "mov 128(%%rdi), %%rbx\n\t"
        "mov 136(%%rdi), %%r12\n\t"
        "mov 144(%%rdi), %%r13\n\t"
        "mov 152(%%rdi), %%r14\n\t"
        "mov 160(%%rdi), %%r15\n\t"
        "mov 0(%%rdi), %%rax\n\t"
        "mov 16(%%rdi), %%rsi\n\t"
        "mov 24(%%rdi), %%rdx\n\t"
        "mov 32(%%rdi), %%rcx\n\t"
        "mov 40(%%rdi), %%r8\n\t"
        "mov 48(%%rdi), %%r9\n\t"
        "mov 8(%%rdi), %%rdi\n\t"
        "call *%%rax\n\t"
        "add $48, %%rsp\n\t"
        "mov (%%rsp), %%rdi\n\t"
        "mov %%rax, 120(%%rdi)\n\t"
        "mov %%rbx, 272(%%rdi)\n\t"
        "mov %%r12, 280(%%rdi)\n\t"
        "mov %%r13, 288(%%rdi)\n\t"
        "mov %%r14, 296(%%rdi)\n\t"
        "mov %%r15, 304(%%rdi)\n\t"
        "mov %%rbp, %%rsp\n\t"
        "pop %%rbp\n\t"
        "lea 128(%%rsp), %%rsp\n\t"
        : "+r"(rdi)
        :
        : "rax", "rbx", "rcx", "rdx", "rsi", "r8", "r9", "r10", "r11", "r12", "r13",
          "r14", "r15", "xmm0", "xmm1", "xmm2", "xmm3", "xmm4", "xmm5", "xmm6", "xmm7",
          "xmm8", "xmm9", "xmm10", "xmm11", "xmm12", "xmm13", "xmm14", "xmm15",
          "memory", "cc");
}
#elif defined(__aarch64__)
#define PINNED 18
#define REG_ARGS 8
static const char *names[PINNED] = {"x19", "x20", "x21", "x22", "x23", "x24", "x25",
    "x26", "x27", "x28", "d8", "d9", "d10", "d11", "d12", "d13", "d14", "d15"};
/* Keep the frame record and the state pointer in a 32-byte slot, and pass eight register
   arguments plus six stack words below it (a callee taking fewer ignores the rest). */
static void pinned_call(struct pin *state) {
    register struct pin *x0 __asm__("x0") = state;
    __asm__ volatile(
        "sub sp, sp, #32\n\t"
        "stp x29, x30, [sp]\n\t"
        "str x0, [sp, #16]\n\t"
        "mov x10, x0\n\t"
        "sub sp, sp, #48\n\t"
        "ldp x11, x12, [x10, #72]\n\t"
        "stp x11, x12, [sp]\n\t"
        "ldp x11, x12, [x10, #88]\n\t"
        "stp x11, x12, [sp, #16]\n\t"
        "ldp x11, x12, [x10, #104]\n\t"
        "stp x11, x12, [sp, #32]\n\t"
        "ldp x19, x20, [x10, #128]\n\t"
        "ldp x21, x22, [x10, #144]\n\t"
        "ldp x23, x24, [x10, #160]\n\t"
        "ldp x25, x26, [x10, #176]\n\t"
        "ldp x27, x28, [x10, #192]\n\t"
        "ldp d8, d9, [x10, #208]\n\t"
        "ldp d10, d11, [x10, #224]\n\t"
        "ldp d12, d13, [x10, #240]\n\t"
        "ldp d14, d15, [x10, #256]\n\t"
        "ldr x9, [x10]\n\t"
        "ldp x0, x1, [x10, #8]\n\t"
        "ldp x2, x3, [x10, #24]\n\t"
        "ldp x4, x5, [x10, #40]\n\t"
        "ldp x6, x7, [x10, #56]\n\t"
        "blr x9\n\t"
        "add sp, sp, #48\n\t"
        "ldr x10, [sp, #16]\n\t"
        "str x0, [x10, #120]\n\t"
        "stp x19, x20, [x10, #272]\n\t"
        "stp x21, x22, [x10, #288]\n\t"
        "stp x23, x24, [x10, #304]\n\t"
        "stp x25, x26, [x10, #320]\n\t"
        "stp x27, x28, [x10, #336]\n\t"
        "stp d8, d9, [x10, #352]\n\t"
        "stp d10, d11, [x10, #368]\n\t"
        "stp d12, d13, [x10, #384]\n\t"
        "stp d14, d15, [x10, #400]\n\t"
        "ldp x29, x30, [sp]\n\t"
        "add sp, sp, #32\n\t"
        : "+r"(x0)
        :
        : "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12",
          "x13", "x14", "x15", "x16", "x17", "x19", "x20", "x21", "x22", "x23", "x24",
          "x25", "x26", "x27", "x28", "x30", "v0", "v1", "v2", "v3", "v4", "v5", "v6",
          "v7", "v8", "v9", "v10", "v11", "v12", "v13", "v14", "v15", "v16", "v17", "v18",
          "v19", "v20", "v21", "v22", "v23", "v24", "v25", "v26", "v27", "v28", "v29",
          "v30", "v31", "memory", "cc");
}
#else
#error "unsupported host architecture"
#endif

_Static_assert(sizeof(struct pin) == 416, "the inline assembly hard-codes these offsets");

static int clobbered = 0;

/* Calls one entry with `count` integer arguments (registers first, then the stack) and
   sentinels pinned, and reports every callee-saved register it handed back changed. */
static uint64_t call(const char *label, void *fn, int count, const uint64_t *args) {
    struct pin state;
    memset(&state, 0, sizeof state);
    state.fn = (uint64_t)(uintptr_t)fn;
    for (int i = 0; i < count; i++) {
        if (i < REG_ARGS) state.reg[i] = args[i];
        else state.stack[i - REG_ARGS] = args[i];
    }
    for (int i = 0; i < PINNED; i++) {
        state.in[i] = 0x5a5a000000000000ULL + 0x0101010101ULL * (uint64_t)(i + 1);
    }
    pinned_call(&state);
    for (int i = 0; i < PINNED; i++) {
        if (state.out[i] != state.in[i]) {
            printf("%s clobbered %s: %016llx -> %016llx\n", label, names[i],
                (unsigned long long)state.in[i], (unsigned long long)state.out[i]);
            clobbered = 1;
        }
    }
    return state.result;
}

#define ARGS(...) (int)(sizeof((uint64_t[]){__VA_ARGS__}) / sizeof(uint64_t)), (uint64_t[]){__VA_ARGS__}

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    void *lib = dlopen(argv[1], RTLD_NOW);
    if (!lib) { fprintf(stderr, "dlopen failed: %s\n", dlerror()); return 3; }
    void *init = dlsym(lib, "elephc_init");
    void *shutdown = dlsym(lib, "elephc_shutdown");
    void *efree = dlsym(lib, "elephc_free");
    int32_t (*last_status)(void) = (int32_t (*)(void))dlsym(lib, "elephc_last_status");
    void *decoded_len = dlsym(lib, "decoded_len");
    void *upper = dlsym(lib, "upper");
    void *decode_then_throw = dlsym(lib, "decode_then_throw");
    void *weighted_sum = dlsym(lib, "weighted_sum");
    if (!init || !shutdown || !efree || !last_status || !decoded_len || !upper
        || !decode_then_throw || !weighted_sum) {
        fprintf(stderr, "dlsym failed\n");
        return 4;
    }

    printf("init %d\n", (int32_t)call("elephc_init", init, 0, NULL));
    int64_t length = (int64_t)call("decoded_len", decoded_len, ARGS(52));
    printf("decoded_len %lld status %d\n", (long long)length, last_status());
    char *text = NULL;
    size_t text_length = 0;
    int32_t status = (int32_t)call("upper", upper,
        ARGS(12, (uint64_t)(uintptr_t)&text, (uint64_t)(uintptr_t)&text_length));
    printf("upper %d %.*s\n", status, (int)text_length, text ? text : "");
    call("elephc_free", efree, ARGS((uint64_t)(uintptr_t)text));
    int64_t thrown = (int64_t)call("decode_then_throw", decode_then_throw, ARGS(52));
    printf("decode_then_throw %lld status %d\n", (long long)thrown, last_status());
    /* Eleven integers: five stack words on x86_64 (an odd count), three on AArch64. */
    int64_t sum = (int64_t)call("weighted_sum", weighted_sum,
        ARGS(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11));
    printf("weighted_sum %lld status %d\n", (long long)sum, last_status());
    call("elephc_shutdown", shutdown, 0, NULL);
    printf(clobbered ? "clobbered\n" : "preserved\n");
    return 0;
}
"#;

/// Builds the fixture library, runs the pinning host against it and returns its stdout.
fn run_pinning_host() -> String {
    let dir = make_test_dir("elephc_cdylib_callee_saved");
    fs::write(dir.join("lib.php"), PHP).unwrap();
    fs::write(dir.join("data.txt"), DATA).unwrap();
    let output = elephc_command(&dir)
        .args(["--emit", "cdylib", "lib.php"])
        .output()
        .expect("failed to run elephc");
    assert!(
        output.status.success(),
        "cdylib compilation failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lib_path = dir.join(shared_lib_name("lib"));
    let host = compile_c_host(&dir, HOST, "pinning-host");
    let run = Command::new(&host)
        .arg(&lib_path)
        .current_dir(&dir)
        .output()
        .expect("failed to run the C host");
    assert!(
        run.status.success(),
        "C host run failed (exit {:?}):\n{}\n{}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    fs::remove_dir_all(&dir).ok();
    String::from_utf8_lossy(&run.stdout).into_owned()
}

/// What the host prints when every entry returned the right values and kept every register.
const EXPECTED: &str = "init 0\n\
decoded_len 38 status 0\n\
upper 0 ZWXLCGHJIGTL\n\
decode_then_throw 0 status 2\n\
weighted_sum 506 status 0\n\
preserved\n";

/// SysV x86_64: rbx and r12-r15 survive every export kind and lifecycle entry, including a
/// `__rt_fread` through `convert.base64-decode` and a PHP exception's longjmp path.
#[cfg(target_arch = "x86_64")]
#[test]
fn test_cdylib_exports_preserve_sysv_callee_saved_registers() {
    assert_eq!(run_pinning_host(), EXPECTED);
}

/// AAPCS64 twin: x19-x28 and d8-d15 survive the same calls (existing behaviour, guarded).
#[cfg(target_arch = "aarch64")]
#[test]
fn test_cdylib_exports_preserve_aapcs64_callee_saved_registers() {
    assert_eq!(run_pinning_host(), EXPECTED);
}


/// Exports may not take a C name in elephc's reserved `__elephc_` bridge namespace: on
/// x86_64 an `__elephc_eval_*` name is a Rust-called entry with its own shim, and any such
/// name could collide with a runtime symbol at link time.
#[test]
fn test_cdylib_rejects_exports_in_the_reserved_bridge_namespace() {
    let stderr = compile_cdylib_failure(
        "elephc_cdylib_reserved_prefix",
        "<?php\n#[Export]\nfunction __elephc_eval_x(int $a): int { return $a; }\n",
    );
    assert!(
        stderr.contains("maps to C symbol '__elephc_eval_x'")
            && stderr.contains("'__elephc_' prefix is reserved"),
        "{stderr}"
    );
}
