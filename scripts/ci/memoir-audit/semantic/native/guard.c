// Linux x86-64 diagnostics only. A strong definition replaces the common arena.
#include <stdint.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <valgrind/memcheck.h>

enum { PAGE = 4096, HEAP = 8388608 };
extern unsigned char _heap_buf[], _heap_small_bins[], _heap_bin_marks[];
extern uintptr_t _heap_off, _heap_free_list;
uintptr_t attempts, fail_at;
static unsigned retired;

__asm__(".pushsection .bss\n.balign 4096\n.skip 4096\n.globl _heap_buf\n"
        "_heap_buf:\n.skip 8388608\n.skip 4096\n.popsection");

static void guard_fault(int sig) {
    _exit(sig == SIGSEGV ? 82 : 83);
}

__attribute__((constructor)) static void protect_heap(void) {
    if (sysconf(_SC_PAGESIZE) != PAGE ||
        mprotect((void *)((uintptr_t)_heap_buf - PAGE), PAGE, PROT_NONE) ||
        mprotect(_heap_buf + HEAP, PAGE, PROT_NONE))
        _exit(80);
    const char *guard = getenv("MEMOIR_TEST_GUARD");
    if (guard) {
        if (signal(SIGSEGV, guard_fault) == SIG_ERR) _exit(84);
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
    fprintf(stderr, "memoir-native attempts=%lu quarantined=%u\n", (unsigned long)attempts, retired);
    if (getenv("MEMOIR_TEST_STALE")) {
        volatile unsigned char byte = *(volatile unsigned char *)pointer;
        (void)byte;
    }
}
