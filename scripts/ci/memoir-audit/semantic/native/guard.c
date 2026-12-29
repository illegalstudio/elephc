// ELF and Darwin diagnostics only. A strong definition replaces the common arena.
#include <stdint.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <unistd.h>
#ifdef __APPLE__
#include <sanitizer/asan_interface.h>
#define VALGRIND_MAKE_MEM_NOACCESS(addr, len) __asan_poison_memory_region((void *)(addr), (len))
#else
#include <valgrind/memcheck.h>
#endif

enum { HEAP = 8388608 };
extern unsigned char _heap_buf[] __asm__("_heap_buf");
extern unsigned char _heap_small_bins[] __asm__("_heap_small_bins");
extern unsigned char _heap_bin_marks[] __asm__("_heap_bin_marks");
extern uintptr_t _heap_off __asm__("_heap_off");
extern uintptr_t _heap_free_list __asm__("_heap_free_list");
uintptr_t attempts, fail_at;
static unsigned retired;

#ifdef __APPLE__
__asm__(".data\n.p2align 14\n.space 16384\n.globl _heap_buf\n"
        "_heap_buf:\n.space 8388608\n.space 16384\n.text");
#else
__asm__(".pushsection .bss\n.balign 65536\n.skip 65536\n.globl _heap_buf\n"
        "_heap_buf:\n.skip 8388608\n.skip 65536\n.popsection");
#endif

static void guard_fault(int sig) {
    _exit((sig == SIGSEGV || sig == SIGBUS) ? 82 : 83);
}

__attribute__((constructor(101))) static void protect_heap(void) {
    long page = sysconf(_SC_PAGESIZE);
    if (page <= 0 || page > 65536 || (uintptr_t)_heap_buf % page ||
        mprotect((void *)((uintptr_t)_heap_buf - page), page, PROT_NONE) ||
        mprotect(_heap_buf + HEAP, page, PROT_NONE))
        _exit(80);
    const char *guard = getenv("MEMOIR_TEST_GUARD");
    if (guard) {
        if (signal(SIGSEGV, guard_fault) == SIG_ERR || signal(SIGBUS, guard_fault) == SIG_ERR) _exit(84);
        uintptr_t edge = (uintptr_t)_heap_buf;
        edge = *guard == 'L' ? edge - 1 : edge + HEAP;
        *(volatile unsigned char *)edge = 1;
        _exit(85);
    }
    const char *point = getenv("MEMOIR_FAIL_AT");
    if (point) fail_at = strtoul(point, NULL, 10);
}

// Keep the real allocator's accounting and poisoning. Prevent reuse within this small fixture.
void quarantine(uintptr_t pointer, uintptr_t old_top) {
    uintptr_t base = (uintptr_t)_heap_buf;
    if (pointer < base + 16 || pointer >= base + old_top) return;
    uint32_t size;
    memcpy(&size, (void *)(pointer - 16), sizeof size);
    if (!size || size > base + old_top - pointer) _exit(81);
    _heap_off = old_top;
    _heap_free_list = 0;
    memset(_heap_small_bins, 0, 2048);
    memset(_heap_bin_marks, 0, HEAP / 16 + 2);
    memset((void *)pointer, 0xa5, size);
    VALGRIND_MAKE_MEM_NOACCESS((void *)pointer, size);
    retired++;
    struct rusage usage;
    if (getrusage(RUSAGE_SELF, &usage) != 0) _exit(86);
    unsigned long peak = (unsigned long)usage.ru_maxrss;
#ifndef __APPLE__
    peak *= 1024;
#endif
    fprintf(stderr, "memoir-native process_peak_rss_bytes=%lu\n", peak);
    fprintf(stderr, "memoir-native attempts=%lu quarantined=%u\n", (unsigned long)attempts, retired);
    if (getenv("MEMOIR_TEST_STALE")) {
        volatile unsigned char byte = *(volatile unsigned char *)pointer;
        (void)byte;
    }
}

#ifdef __aarch64__
// Both ARM64 targets pass the allocation argument in x0. Invoke the actual
// generated symbols in a separate process, before PHP initializes its roots.
extern void *allocate_block(uintptr_t) __asm__("__rt_heap_alloc");
extern void release_block(void *) __asm__("__rt_heap_free");
extern uintptr_t limit __asm__("_heap_limit");

__attribute__((constructor(200))) static void probe_arm_allocator(void) {
    if (!getenv("MEMOIR_ARM_PROBE")) return;
    for (unsigned i = 0; i < 3; i++) {
        attempts++;
        if (attempts == fail_at) limit = 0;
        unsigned char *p = allocate_block(32 + i * 16);
        if (!p) _exit(86);
        memset(p, 0x3c, 32 + i * 16);
        uintptr_t top = _heap_off;
        release_block(p);
        quarantine((uintptr_t)p, top);
    }
    _exit(retired == 3 ? 0 : 87);
}
#endif
