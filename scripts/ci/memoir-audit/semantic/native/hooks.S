# Test-only wrappers preserve the runtime's rax input convention.
.intel_syntax noprefix
.text
.global __rt_heap_alloc
__rt_heap_alloc:
    inc QWORD PTR [rip + attempts]
    mov r10, QWORD PTR [rip + attempts]
    cmp r10, QWORD PTR [rip + fail_at]
    jne original_alloc
    mov QWORD PTR [rip + _heap_limit], 0
    jmp original_alloc

.global __rt_heap_free
__rt_heap_free:
    push rax
    push QWORD PTR [rip + _heap_off]
    sub rsp, 8
    call original_free
    add rsp, 8
    pop rsi
    pop rdi
    push rax
    call quarantine
    pop rax
    ret
.section .note.GNU-stack,"",@progbits
