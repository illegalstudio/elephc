/* Exercises the generated retirement fragment without relying on a host PHP SDK. */
#include <assert.h>
#include <setjmp.h>
#include <stdbool.h>
#include <stdlib.h>

typedef int zval;
#define Z_ISUNDEF(value) (!(value))
#define ZVAL_UNDEF(value) (*(value) = 0)
#define EP_HOST_PREDECESSOR_LIMIT 64

typedef struct ep_retired_host_exception {
    struct ep_retired_host_exception *next;
    zval exception;
} ep_retired_host_exception;

typedef struct ep_parked_host_exception {
    struct ep_parked_host_exception *next;
    zval exception;
} ep_parked_host_exception;

typedef struct ep_call {
    struct ep_call *parent;
    void *allocations;
    unsigned char *checkpoint;
    int output;
    zval pending_exception;
    ep_retired_host_exception *retired_host_exceptions;
    ep_parked_host_exception *parked_host_exceptions;
    struct { zval exception; } host_predecessors[EP_HOST_PREDECESSOR_LIMIT];
    size_t host_predecessor_count;
} ep_call;

static jmp_buf *active_bailout;
#define zend_try { \
    jmp_buf *previous = active_bailout; \
    jmp_buf handler; \
    active_bailout = &handler; \
    if (!setjmp(handler)) {
#define zend_catch } else { active_bailout = previous;
#define zend_end_try() } active_bailout = previous; }
#define zend_bailout() longjmp(*active_bailout, 1)

static int fail_at;
static void *records[4];
static unsigned destructor_calls[6];
static ep_parked_host_exception *replacement_head;
static zval predecessor_exception;
static bool track_reservation;
static size_t allocation_attempts, allocation_failure, live_allocations;

static void zval_ptr_dtor(zval *value)
{
    destructor_calls[*value]++;
    if (*value == fail_at) { zend_bailout(); }
}

static void release_record(void *record)
{
    for (size_t i = 0; i < sizeof(records) / sizeof(*records); i++) {
        if (record == records[i]) { records[i] = NULL; break; }
    }
    if (track_reservation) { assert(live_allocations); live_allocations--; }
    free(record);
}

static void *allocate_record(size_t count, size_t size)
{
    if (track_reservation && ++allocation_attempts == allocation_failure) { return NULL; }
    void *record = calloc(count, size);
    if (record && track_reservation) { live_allocations++; }
    return record;
}

static void ep_transport_drop(void **slot) { assert(!*slot); }
static void ep_state_drop_image(unsigned char **slot) { assert(!*slot); }
static void ep_host_output_release(int *output) { assert(!*output); }

#define free release_record
#define calloc allocate_record
#include "hosted_retirement.c"
#undef calloc
#undef free

/* Reserving an incomplete batch frees every node and keeps all owners untouched. */
static void verify_retirement_reservation(void)
{
    track_reservation = true;
    for (allocation_failure = 1; allocation_failure <= 3; allocation_failure++) {
        ep_retired_host_exception *reserved = NULL;
        allocation_attempts = 0;
        assert(!ep_reserve_host_retirement(&reserved, 3));
        assert(!reserved && !live_allocations && allocation_attempts == allocation_failure);
    }
    ep_retired_host_exception *reserved;
    ep_retired_host_exception *retired = NULL;
    allocation_attempts = 0;
    assert(ep_reserve_host_retirement(&reserved, 3));
    assert(live_allocations == 3 && allocation_attempts == 3);
    for (zval number = 1; number <= 3; number++) {
        zval slot = number;
        ep_retire_host_exception(&reserved, &retired, &slot);
        assert(Z_ISUNDEF(slot) && retired->exception == number);
    }
    assert(!reserved && live_allocations == 3);
    assert(retired->exception == 3 && retired->next->exception == 2 && retired->next->next->exception == 1);
    ep_retired_host_exceptions_abandon(retired);
    assert(!live_allocations);
    track_reservation = false;
}

/* One pending exception precedes two retired and two parked records. */
static void verify_retirement(int injected_failure)
{
    ep_call *call = ep_call_new();
    ep_retired_host_exception *retired = calloc(1, sizeof(*retired));
    ep_retired_host_exception *retired_tail = calloc(1, sizeof(*retired_tail));
    ep_parked_host_exception *parked = calloc(1, sizeof(*parked));
    ep_parked_host_exception *parked_tail = calloc(1, sizeof(*parked_tail));
    assert(call && retired && retired_tail && parked && parked_tail);
    *retired = (ep_retired_host_exception){retired_tail, 2};
    *retired_tail = (ep_retired_host_exception){NULL, 4};
    *parked = (ep_parked_host_exception){parked_tail, 3};
    *parked_tail = (ep_parked_host_exception){NULL, 5};
    records[0] = retired;
    records[1] = retired_tail;
    records[2] = parked;
    records[3] = parked_tail;
    call->pending_exception = 1;
    call->retired_host_exceptions = retired;
    call->parked_host_exceptions = parked;

    fail_at = injected_failure;
    jmp_buf boundary;
    active_bailout = &boundary;
    if (setjmp(boundary)) {
        assert(injected_failure);
    } else {
        ep_call_destroy(call);
        assert(!injected_failure);
    }
    for (size_t i = 0; i < sizeof(records) / sizeof(*records); i++) {
        assert(!records[i]);
    }
}

/* A bailout during eager parked cleanup abandons the tail without another destructor. */
static void verify_parked_retirement(void)
{
    ep_parked_host_exception *head = calloc(1, sizeof(*head));
    ep_parked_host_exception *tail = calloc(1, sizeof(*tail));
    assert(head && tail);
    *head = (ep_parked_host_exception){tail, 1};
    *tail = (ep_parked_host_exception){NULL, 2};
    records[0] = head;
    records[1] = tail;
    fail_at = 1;
    jmp_buf boundary;
    active_bailout = &boundary;
    if (!setjmp(boundary)) {
        ep_parked_host_exceptions_release_or_abandon(&head);
        assert(0);
    }
    assert(!records[0] && !records[1]);
    assert(destructor_calls[1] == 1 && destructor_calls[2] == 0);
}

/* A displaced destructor observes a published successor and cannot strand the parked node. */
static void verify_parked_predecessor_replacement(void)
{
    ep_parked_host_exception *parked = ep_push_parked_host_exception(&replacement_head);
    assert(parked && parked == replacement_head && Z_ISUNDEF(parked->exception));
    parked->exception = 2;
    records[0] = parked;
    predecessor_exception = 1;

    fail_at = 1;
    jmp_buf boundary;
    active_bailout = &boundary;
    if (!setjmp(boundary)) {
        zval replacement = ep_take_parked_host_exception(&replacement_head).exception;
        ep_replace_host_exception(&predecessor_exception, replacement);
        assert(0);
    }
    assert(!records[0] && !replacement_head && predecessor_exception == 2);
}

int main(void)
{
    ep_call_abandon_chain(NULL);
    verify_retirement_reservation();
    verify_parked_retirement();
    verify_parked_predecessor_replacement();
    for (int failure = 0; failure <= 3; failure++) {
        verify_retirement(failure);
    }
    return 0;
}
