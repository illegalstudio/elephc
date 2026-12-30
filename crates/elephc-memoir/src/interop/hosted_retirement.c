/* Owns native hosted activation storage independently of Zend destructor reentry. */
static ep_call *ep_call_new(void)
{
    return calloc(1, sizeof(ep_call));
}

/* Also safe after a fatal has abandoned Zend frames and their request-owned values. */
static void ep_call_free_storage(ep_call *call)
{
#ifdef ELEPHC_PHPEXT_OBJECTS
    ep_objects_reset_transport(call);
#endif
    ep_transport_drop(&call->allocations);
    ep_state_drop_image(&call->checkpoint);
    ep_host_output_release(&call->output);
    free(call);
}

/* Fatal teardown cannot invoke request-owned Zend destructors. */
static void ep_retired_host_exceptions_abandon(ep_retired_host_exception *retired)
{
    while (retired) {
        ep_retired_host_exception *next = retired->next;
        free(retired);
        retired = next;
    }
}

/* Reserve every node before changing exception ownership, or abandon the incomplete batch. */
static bool ep_reserve_host_retirement(ep_retired_host_exception **out, size_t count)
{
    ep_retired_host_exception *reserved = NULL;
    for (size_t i = 0; i < count; i++) {
        ep_retired_host_exception *node = calloc(1, sizeof(*node));
        if (!node) {
            ep_retired_host_exceptions_abandon(reserved);
            return false;
        }
        node->next = reserved;
        reserved = node;
    }
    *out = reserved;
    return true;
}

/* Consume one reserved node and detach the old slot without invoking its Zend destructor. */
static void ep_retire_host_exception(ep_retired_host_exception **reserved,
    ep_retired_host_exception **retired, zval *slot)
{
    ep_retired_host_exception *node = *reserved;
    *reserved = node->next;
    node->exception = *slot;
    node->next = *retired;
    *retired = node;
    ZVAL_UNDEF(slot);
}

/* Fatal teardown cannot invoke parked request-owned Zend destructors either. */
static void ep_parked_host_exceptions_abandon(ep_parked_host_exception *parked)
{
    while (parked) {
        ep_parked_host_exception *next = parked->next;
        free(parked);
        parked = next;
    }
}

/* Publish zeroed storage before giving its exception owner to Zend. */
static ep_parked_host_exception *ep_push_parked_host_exception(ep_parked_host_exception **head)
{
    ep_parked_host_exception *node = calloc(1, sizeof(*node));
    if (!node) { return NULL; }
    node->next = *head;
    *head = node;
    return node;
}

/* Give the caller the saved exception and metadata while retiring the native list node. */
static ep_parked_host_exception ep_take_parked_host_exception(ep_parked_host_exception *volatile *head)
{
    ep_parked_host_exception *node = *head;
    ep_parked_host_exception record = *node;
    *head = record.next;
    free(node);
    return record;
}

/* Install the new owner before releasing the displaced one, which can run Zend code. */
static void ep_replace_host_exception(zval *slot, zval replacement)
{
    zval old = *slot;
    *slot = replacement;
    if (!Z_ISUNDEF(old)) { zval_ptr_dtor(&old); }
}

/* Pop the record before invoking Zend, keeping the remaining records reachable on bailout. */
static void ep_parked_host_exceptions_release(ep_parked_host_exception *volatile *head)
{
    while (*head) {
        zval exception = ep_take_parked_host_exception(head).exception;
        zval_ptr_dtor(&exception);
    }
}

/* Once Zend bails out, retire the remaining parked records without invoking callbacks. */
static void ep_parked_host_exceptions_release_or_abandon(ep_parked_host_exception **head)
{
    zend_try {
        ep_parked_host_exceptions_release(head);
    } zend_catch {
        ep_parked_host_exception *remaining = *head;
        *head = NULL;
        ep_parked_host_exceptions_abandon(remaining);
        zend_bailout();
    } zend_end_try();
}

/* Retire every partial input/result copy after normal returns, exceptions and bailouts. */
static void ep_call_destroy(ep_call *call)
{
    zval pending = call->pending_exception;
    ep_retired_host_exception *volatile retired = call->retired_host_exceptions;
    ep_parked_host_exception *volatile parked = call->parked_host_exceptions;
    zval host_predecessors[EP_HOST_PREDECESSOR_LIMIT];
    size_t host_predecessor_count = 0;
    for (size_t i = 0; i < call->host_predecessor_count; i++) {
        if (!Z_ISUNDEF(call->host_predecessors[i].exception)) {
            host_predecessors[host_predecessor_count++] = call->host_predecessors[i].exception;
        }
    }
#ifdef ELEPHC_PHPEXT_OBJECTS
    uint64_t object_identity = call->object_identity;
#endif
    ep_call_free_storage(call);
    /* A Zend destructor may bailout before the detached record lists are retired. */
    zend_try {
#ifdef ELEPHC_PHPEXT_OBJECTS
        ep_objects_retire(object_identity);
        ep_objects_finish_broken();
#endif
        if (!Z_ISUNDEF(pending)) { zval_ptr_dtor(&pending); }
        for (size_t i = 0; i < host_predecessor_count; i++) {
            zval_ptr_dtor(&host_predecessors[i]);
        }
        while (retired) {
            ep_retired_host_exception *node = retired;
            retired = node->next;
            zval exception = node->exception;
            free(node);
            zval_ptr_dtor(&exception);
        }
        ep_parked_host_exceptions_release(&parked);
#ifdef ELEPHC_PHPEXT_OBJECTS
        ep_objects_shutdown();
#endif
    } zend_catch {
        ep_retired_host_exceptions_abandon(retired);
        ep_parked_host_exceptions_abandon(parked);
        zend_bailout();
    } zend_end_try();
}

/* Fatal request termination can skip Fiber destructors, leaving parked calls in this chain. */
static void ep_call_abandon_chain(ep_call *call)
{
    while (call) {
        ep_call *parent = call->parent;
        ep_retired_host_exceptions_abandon(call->retired_host_exceptions);
        ep_parked_host_exceptions_abandon(call->parked_host_exceptions);
        ep_call_free_storage(call);
        call = parent;
    }
}
