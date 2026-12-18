/* Allocates native adapter transport values outside Zend bailout frames. */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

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

/* Output bytes remain valid while a host callback can reenter the native module. */
typedef struct {
    char *bytes;
    size_t length;
    size_t capacity;
    char *warning_owner;
} ep_host_output;

/* A failed resize preserves the published buffer and its length. */
static bool ep_host_output_capture(ep_host_output *output, const char *bytes, size_t length)
{
    if (length > output->capacity) {
        char *replacement = realloc(output->bytes, length);
        if (!replacement) { return false; }
        output->bytes = replacement;
        output->capacity = length;
    }
    memcpy(output->bytes, bytes, length);
    output->length = length;
    return true;
}

/* Owns the native warning bytes if Zend abandons the parked activation. */
static void ep_host_output_park_warning(ep_host_output *output, char *bytes)
{
    output->warning_owner = bytes;
}

/* Gives the warning bytes back to native cleanup when execution resumes. */
static void ep_host_output_resume_warning(ep_host_output *output)
{
    output->warning_owner = NULL;
}

/* Retires any warning owner before the transport buffer. */
static void ep_host_output_release(ep_host_output *output)
{
    free(output->warning_owner);
    free(output->bytes);
    *output = (ep_host_output){0};
}
