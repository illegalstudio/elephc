#!/usr/bin/env bash
# Compile but never execute mutants. A syntax error cannot satisfy a diagnostic.
set -euo pipefail
probe() {
    local expected=$1 source=$2 crate=${3:-elephc_memoir} output
    if output=$("$MEMOIR_DRIVER" rustc --crate-name "$crate" --edition=2024 -Awarnings \
        --crate-type lib --emit metadata=- -Zmir-opt-level=0 - <<< "$source" 2>&1 >/dev/null); then
        [[ "$expected" == pass ]] && return 0
    elif [[ "$expected" != pass && "$output" == *"error: [memoir-$expected"* ]]; then
        return 0
    fi
    printf 'Expected %s for %s\n%s\n' "$expected" "$source" "$output" >&2
    exit 1
}
probe hir 'use std::mem::forget as hide; macro_rules! m {()=>{hide(String::new())}} fn f(){m!()}' elephc_magician
probe hir 'fn f(){let leak = Box::leak(Box::new(0));}' elephc
probe hir 'unsafe fn f(p:*mut i32){p.write(1)}' elephc_magician
probe pointer 'unsafe fn f(p:*mut i32){let q=p; *q+=1}' elephc_magician
probe pass 'use std::io::Write; unsafe fn f(p:&mut i32,file:&mut std::fs::File){*p=2;file.write(b"x");}' elephc_magician
helpers='fn make()->*mut u8{Box::into_raw(Box::new(1))} fn retire(p:*mut u8){unsafe{drop(Box::from_raw(p))}}'
probe pass "$helpers fn f(b:bool){let p=make();if b{retire(p)}else{retire(p)}}"
probe pass "$helpers fn f()->*mut u8{make()}"
probe 'mir] unreleased' "$helpers fn f(b:bool){let p=make();if b{return}retire(p)}"
probe 'mir] double' "$helpers fn f(){let p=make();let q=p;retire(p);retire(q)}"
probe 'mir] use after' "$helpers fn f()->u8{let p=make();retire(p);unsafe{*p}}"
probe 'mir] return after' "$helpers fn f()->*mut u8{let p=make();retire(p);p}"
probe 'mir] double' "$helpers fn forward(p:*mut u8)->*mut u8{p} fn f(){let p=make();retire(forward(p));retire(p)}"
probe pass "$helpers fn forward(p:*mut u8)->*mut u8{p} fn f(){retire(forward(make()))}"
probe pass "$helpers fn f(b:bool){loop{let p=make();retire(p);if b{break}}}"
probe 'mir] use after' "$helpers fn f(){let p=make();let q=p as *mut i8;retire(p);unsafe{*q=2}}"
opaque='#[path="crates/elephc-memoir/src/runtime_opaque_owner.rs"] pub mod runtime_opaque_owner; use runtime_opaque_owner::{publish_new,reclaim};'
probe pass "$opaque fn f(){let p=publish_new(1);unsafe{drop(reclaim(p))}}"
probe 'mir] unreleased' "$opaque fn f(){let _=publish_new(1);}"
probe 'mir] double' "$opaque fn f(){let p=publish_new(1);unsafe{drop(reclaim(p));drop(reclaim(p));}}"
probe 'mir] unreleased' "$opaque fn f(){let _=runtime_opaque_owner::publish_registered(runtime_opaque_owner::allocate(1), |_|{});}"
probe hir 'use std::vec::Vec as Storage; unsafe fn f(p:*mut u8){let _=Storage::from_raw_parts(p,0,1);}' elephc_magician
probe hir 'fn f(s:std::ffi::CString){let _=s.into_raw();}' elephc_magician
probe pointer 'struct S{n:i32} unsafe fn f(p:*mut S){(*p).n=1;}' elephc_magician
