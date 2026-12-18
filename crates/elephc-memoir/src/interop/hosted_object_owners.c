/* Owns request-side Zend identity leases and their hosted values. */
/* A sidecar lease preserves identity without changing standard Zend object allocation. */
typedef struct ep_object_value {
    struct ep_object_value *next;
    uint64_t owner;
    zval value;
} ep_object_value;

struct ep_object_lease {
    ep_object_lease *next;
    ep_object_lease *previous;
    ep_object_lease *native_next;
    ep_object_lease *stage_next;
    ep_call *staged_by;
    ep_call *release_staged_by;
    ep_object_request *request;
    ep_class_descriptor *type;
    const void *native;
    zend_object *wrapper;
    bool native_owner;
    bool native_root;
    bool pending_release;
};

struct ep_object_change {
    ep_object_change *next;
    ep_object_lease *lease;
    zval **properties;
    bool *initialized;
    bool prepared;
    bool captured;
    bool root_known;
    bool rooted;
    ep_object_value **host_properties;
};

struct ep_object_request {
    ep_object_lease *leases;
    ep_object_index native;
    ep_object_index wrappers;
    ep_object_value *values;
    uint64_t generation;
    size_t retiring;
};

/* Allocates a request registry with empty indexes before the host publishes it. */
static ep_object_request *ep_new_object_request(uint64_t generation)
{
    ep_object_request *request = calloc(1, sizeof(*request));
    if (request) { request->generation = generation; }
    return request;
}

/* Indexes the staged lease by native identity before its caller acquires the native owner. */
static const char *ep_stage_object_lease(ep_object_request *request, ep_call *call,
    const void *native, ep_class_descriptor *type, ep_object_lease **out)
{
    ep_object_lease *lease = calloc(1, sizeof(*lease));
    if (!lease) { return "PHP object lease allocation failed"; }
    lease->native_next = ep_object_index_find(&request->native, (uintptr_t)native);
    const char *error = ep_object_index_insert(&request->native, (uintptr_t)native, lease);
    if (error) { free(lease); return error; }
    lease->request = request;
    lease->type = type;
    lease->native = native;
    lease->native_owner = true;
    lease->staged_by = call;
    lease->stage_next = call->object_new_leases;
    call->object_new_leases = lease;
    lease->next = request->leases;
    if (request->leases) { request->leases->previous = lease; }
    request->leases = lease;
    *out = lease;
    return NULL;
}

/* Publish the reverse index before making a Zend wrapper visible through the lease. */
static const char *ep_bind_object_wrapper(ep_object_lease *lease, zend_object *object)
{
    const char *error = ep_object_index_insert(&lease->request->wrappers, (uintptr_t)object, lease);
    if (!error) { lease->wrapper = object; }
    return error;
}

/* Clear the reverse index and the wrapper slot together before Zend destroys the object. */
static void ep_unbind_object_wrapper(ep_object_lease *lease)
{
    ep_object_index_remove(&lease->request->wrappers, (uintptr_t)lease->wrapper);
    lease->wrapper = NULL;
}

/* Native ownership is already committed or rolled back before removing an identity record. */
static void ep_object_unlink(ep_object_lease *lease)
{
    ep_object_request *request = lease->request;
    if (lease->previous) { lease->previous->next = lease->next; }
    else { request->leases = lease->next; }
    if (lease->next) { lease->next->previous = lease->previous; }
    ep_object_lease *head = ep_object_index_find(&request->native, (uintptr_t)lease->native);
    if (head == lease) {
        if (lease->native_next) { ep_object_index_replace(&request->native, (uintptr_t)lease->native, lease->native_next); }
        else { ep_object_index_remove(&request->native, (uintptr_t)lease->native); }
    } else {
        while (head && head->native_next != lease) { head = head->native_next; }
        if (head) { head->native_next = lease->native_next; }
    }
    free(lease);
}

/* Links an uninitialized value before Zend can allocate or run a callback to populate it. */
static ep_object_value *ep_push_object_value(ep_object_request *request, uint64_t owner)
{
    ep_object_value *value = calloc(1, sizeof(*value));
    if (!value) { return NULL; }
    value->owner = owner;
    ZVAL_UNDEF(&value->value);
    value->next = request->values;
    request->values = value;
    return value;
}

/* Preserve the displaced property owner in the request journal until Zend can retire it. */
static void ep_swap_staged_object_value(ep_object_value *staged, zval *slot)
{
    zval old;
    ZVAL_COPY_VALUE(&old, slot);
    ZVAL_COPY_VALUE(slot, &staged->value);
    ZVAL_COPY_VALUE(&staged->value, &old);
}

/* Keep a Zend wrapper alive while it has an independent native root. */
static void ep_retain_object_wrapper_root(ep_object_lease *lease)
{
    GC_ADDREF(lease->wrapper);
    lease->native_root = true;
}

/* Transfer the wrapper root to an already published record before clearing the lease flag. */
static void ep_stage_object_wrapper_root(ep_object_lease *lease, ep_object_value *staged)
{
    ZVAL_OBJ(&staged->value, lease->wrapper);
    lease->native_root = false;
}

/* Detaches a value and frees its native node before the host can run its destructor. */
static bool ep_take_object_value(ep_object_request *request, uint64_t owner, zval *retired)
{
    ep_object_value **cursor = &request->values;
    while (*cursor && (*cursor)->owner != owner) { cursor = &(*cursor)->next; }
    if (!*cursor) { return false; }
    ep_object_value *value = *cursor;
    *cursor = value->next;
    ZVAL_COPY_VALUE(retired, &value->value);
    free(value);
    return true;
}

/* Keep the registry live through nested Zend destructors or until fatal request teardown. */
static void ep_retire_object_values(ep_object_request *request, uint64_t owner)
{
    request->retiring++;
    zval retired;
    while (ep_take_object_value(request, owner, &retired)) {
        if (!Z_ISUNDEF(retired)) { zval_ptr_dtor(&retired); }
    }
    request->retiring--;
}

/* Detaches surviving wrapper handlers and frees native storage without Zend destructors. */
static void ep_drop_object_request(ep_object_request *request, const zend_object_handlers *handlers)
{
    for (ep_object_lease *lease = request->leases; lease;) {
        ep_object_lease *next = lease->next;
        if (lease->wrapper) { lease->wrapper->handlers = handlers; }
        free(lease);
        lease = next;
    }
    for (ep_object_value *value = request->values; value;) {
        ep_object_value *next = value->next;
        free(value);
        value = next;
    }
    ep_object_index_destroy(&request->native);
    ep_object_index_destroy(&request->wrappers);
    free(request);
}
