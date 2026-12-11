/* Allocates native adapter transport values outside Zend bailout frames. */
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

typedef struct ep_allocation {
    struct ep_allocation *next;
    max_align_t alignment;
    unsigned char bytes[];
} ep_allocation;

typedef enum {
    EP_TRANSPORT_OK,
    EP_TRANSPORT_SIZE_OVERFLOW,
    EP_TRANSPORT_BUDGET_EXCEEDED,
    EP_TRANSPORT_ALLOCATION_FAILED,
} ep_transport_status;

/* Checks the complete allocation size before changing either owner's budget or list. */
static ep_transport_status ep_transport_allocate(size_t size, size_t limit,
    size_t *charged, ep_allocation **slot, size_t *group_bytes, void **result)
{
    if (size > SIZE_MAX - offsetof(ep_allocation, bytes)) {
        return EP_TRANSPORT_SIZE_OVERFLOW;
    }
    size_t bytes = offsetof(ep_allocation, bytes) + size;
    if (*charged > limit || bytes > limit - *charged) {
        return EP_TRANSPORT_BUDGET_EXCEEDED;
    }
    ep_allocation *allocation = calloc(1, bytes);
    if (!allocation) { return EP_TRANSPORT_ALLOCATION_FAILED; }
    allocation->next = *slot;
    *slot = allocation;
    if (group_bytes) { *group_bytes += bytes; }
    *charged += bytes;
    *result = allocation->bytes;
    return EP_TRANSPORT_OK;
}

/* Detaches and releases the complete list without reentering the PHP runtime. */
static void ep_transport_drop(ep_allocation **slot)
{
    ep_allocation *allocation = *slot;
    *slot = NULL;
    while (allocation) {
        ep_allocation *next = allocation->next;
        free(allocation);
        allocation = next;
    }
}

#ifdef ELEPHC_PHPEXT_OBJECTS
/* Reclaims one group and makes precisely its former budget available again. */
static void ep_transport_drop_charged(ep_allocation **slot, size_t *charged,
    size_t *group_bytes)
{
    ep_transport_drop(slot);
    *charged -= *group_bytes;
    *group_bytes = 0;
}
#endif
