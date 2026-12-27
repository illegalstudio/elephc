#!/usr/bin/env bash
# Compile but never execute mutants. A syntax error cannot satisfy a diagnostic.
set -euo pipefail
probe() {
    local expected=$1 source=$2 crate=${3:-elephc_memoir} output
    if output=$("$MEMOIR_DRIVER" rustc --crate-name "$crate" --edition=2024 -Awarnings \
        --crate-type lib -C "panic=${PROBE_PANIC:-unwind}" --emit metadata=- -Zmir-opt-level=0 - <<< "$source" 2>&1 >/dev/null); then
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
# Generate matched controls, dropped releases and double releases for each alias shape.
for shape in \
    'let s=(0,p);let q=s.1;' \
    'struct S{data:*mut u8}let a=S{data:p};let b=a;let q=b.data;' \
    'let a=(Some(p),);let Some(q)=a.0 else{return};' \
    'let a=[p];let q=a[0];' \
    'let r=&p;let q=*r;' \
    'let mut q=0 as *mut u8;let r=&mut q;*r=p;'
do
    probe pass "$helpers fn f(){let p=make();$shape retire(q)}"
    probe 'mir] unreleased' "$helpers fn f(){let p=make();$shape let _=q;}"
    probe 'mir] double' "$helpers fn f(){let p=make();$shape retire(q);retire(p)}"
done
for invoke in \
    'let cb:fn(*mut u8)=retire;cb(p);' \
    'let cb=|x|retire(x);cb(p);' \
    'let cb=||retire(p);cb();' \
    'let cb=move ||retire(p);cb();' \
    'trait T{fn free(&self,p:*mut u8);}struct S;impl T for S{fn free(&self,p:*mut u8){retire(p)}}let s:&dyn T=&S;s.free(p);'
do
    probe pass "$helpers fn f(){let p=make();$invoke}"
    probe 'mir] double' "$helpers fn f(){let p=make();$invoke retire(p);}"
done
probe unknown "$helpers fn f(cb:fn(*mut u8)){let p=make();cb(p);retire(p)}"
probe unknown "$helpers fn f(i:usize){let p=make();let a=[p];let q=a[i];retire(p)}"
probe 'mir] unreleased' "$helpers fn f(){let p=make();panic!()}"
probe 'mir] unreleased' "$helpers fn f(){let guard=String::from(1.to_string());let p=make();panic!()}"
ffi='unsafe extern "C"{fn elephc_pcntl_exec_new()->*mut u8;fn elephc_pcntl_exec_run(p:*mut u8);fn elephc_pcntl_exec_add_arg(p:*mut u8);}'
probe pass "$ffi unsafe fn f(){let p=elephc_pcntl_exec_new();elephc_pcntl_exec_add_arg(p);elephc_pcntl_exec_run(p)}" elephc_pcntl
probe 'mir] borrow after' "$ffi unsafe fn f(){let p=elephc_pcntl_exec_new();elephc_pcntl_exec_run(p);elephc_pcntl_exec_add_arg(p)}" elephc_pcntl
# A reduced crate still compiles, but must fail its reviewed coverage floor.
MEMOIR_REPORT=default probe coverage 'pub fn missing_owner_protocol(){}'
probe unknown "$helpers fn maybe(p:*mut u8,b:bool){if b{panic!()}retire(p)}fn f(b:bool){maybe(make(),b)}"
probe pass "$helpers fn maybe(p:*mut u8,b:bool){retire(p);if b{panic!()}}fn f(b:bool){maybe(make(),b)}"
probe 'mir] double' "$helpers fn f(){let p=make();let mut s=(p,);let r=&mut s;retire(r.0);retire(p)}"
probe pass "$helpers fn f(b:bool){let p=make();let mut cb:fn(*mut u8)=retire;if b{cb=retire}cb(p)}"
# The inventory must reject even a new ABI that uses no known allocator.
MEMOIR_REPORT=default probe inventory 'unsafe extern "C"{fn custom(x:*mut u8);} pub unsafe fn f(p:*mut u8){custom(p)}' unreviewed
MEMOIR_REPORT=default probe inventory 'pub unsafe fn f(p:*const u8)->u8{*p}' unreviewed
MEMOIR_REPORT=default probe inventory 'pub fn f(cb:extern "C" fn(*mut u8),p:*mut u8){cb(p)}' unreviewed
probe unknown "$helpers unsafe fn f(out:*mut *mut u8){let p=make();*out=p;retire(p)}"
probe unknown "$helpers fn f(){let p=make();let _=std::hint::black_box(&p);retire(p)}"
for take in 'pop().unwrap()' 'remove(0)' 'swap_remove(0)'; do
    trace="let mut v=Vec::with_capacity(2);let p=make();v.push(p);let q=v.$take;"
    probe pass "$helpers fn f(){$trace retire(q)}"
    probe 'mir] double' "$helpers fn f(){$trace retire(q);retire(p)}"
    probe 'mir] unreleased' "$helpers fn f(){$trace}"
done
for map in HashMap BTreeMap; do
    trace="let mut m=std::collections::$map::new();let p=make();let k=5u8;m.insert(k,p);let q=m.remove(&k).unwrap();"
    # Isolate normal return from the allocation unwind edge tested separately.
    PROBE_PANIC=abort probe pass "$helpers fn f(){$trace retire(q)}"
    PROBE_PANIC=abort probe 'mir] double' "$helpers fn f(){$trace retire(q);retire(p)}"
    probe 'mir] unreleased' "$helpers fn f(){$trace retire(q)}"
done
for offset in wrapping_add wrapping_sub wrapping_byte_add; do
    probe pass "$helpers fn f(){let p=make();retire(p.$offset(0))}"
    probe 'mir] release through' "$helpers fn f(){let p=make();retire(p.$offset(1))}"
    probe 'mir] use after' "$helpers fn f(){let p=make();let q=p.$offset(1);retire(p);unsafe{*q=2}}"
done
probe pass "$helpers fn f(){let p=make();retire(p.wrapping_add(2).wrapping_sub(2))}"
probe pass "$helpers fn f(){let p=make();let q=p.cast::<u32>().wrapping_add(1);retire(q.cast::<u8>().wrapping_sub(4))}"
probe 'mir] release through' "$helpers fn f(){let p=make();let q=p.cast::<u32>().wrapping_add(1);retire(q.cast::<u8>().wrapping_sub(1))}"
MEMOIR_REPORT=default probe inventory 'pub extern "C" fn transfer(handle:usize)->usize{handle}' unreviewed
MEMOIR_REPORT=default probe inventory 'pub fn f(x:&mut u8){let _=&raw mut *x;}' unreviewed
MEMOIR_REPORT=default probe inventory 'pub unsafe fn f(x:std::mem::MaybeUninit<u8>)->u8{x.assume_init()}' unreviewed
MEMOIR_REPORT=default probe inventory 'pub fn f(){let _=std::mem::ManuallyDrop::new(String::new());}' unreviewed
MEMOIR_REPORT=default probe inventory 'pub unsafe fn f(){std::arch::asm!("nop")}' unreviewed
