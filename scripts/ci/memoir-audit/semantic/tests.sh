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
# Require the MIR scan to run and accept distinct pointers despite inventory-only findings.
probe_clear_retirement() {
    local output
    output=$("$MEMOIR_DRIVER" rustc --crate-name "$2" --crate-type lib --edition=2024 -Awarnings \
        --emit metadata=- -Zmir-opt-level=0 - <<< "$1" 2>&1 >/dev/null || true)
    if [[ "$output" != *"memoir-retirements $2"* || "$output" == *'[memoir-retirement]'* ]]; then
        printf '%s\n' "$output" >&2
        exit 1
    fi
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
# Match allocation families through wrappers, including clones and wrong deleters.
heap='unsafe extern "C"{fn calloc(n:usize,w:usize)->*mut u8; fn free(p:*mut u8);}'
probe pass "$heap unsafe fn f(){let p=calloc(2,1);free(p)}" libc
probe 'mir] out of bounds' "$heap unsafe fn f(n:usize){let p=calloc(n,1);*p.wrapping_add(n)=7;free(p)}" libc
probe unknown "$heap unsafe fn f(n:usize,i:usize){let p=calloc(n,1);*p.wrapping_add(i)=7;free(p)}" libc
probe 'mir] allocator family' "$heap unsafe fn f(){let p=Box::into_raw(Box::new(1u8));free(p)}" libc
probe 'mir] allocator family' "$heap unsafe fn f(){let p=calloc(2,1);drop(Box::from_raw(p))}" libc
probe 'mir] out of bounds' "$heap unsafe fn f(){let p=calloc(2,1);*p.wrapping_add(2)=1;free(p)}" libc
crypto='unsafe extern "C"{fn elephc_crypto_clone(p:*mut u8)->*mut u8;fn elephc_crypto_free(p:*mut u8);}'
probe pass "$crypto unsafe fn f(p:*mut u8){let q=elephc_crypto_clone(p);elephc_crypto_free(p);elephc_crypto_free(q)}" elephc_crypto
probe 'mir] borrow after' "$crypto unsafe fn f(p:*mut u8){elephc_crypto_free(p);let q=elephc_crypto_clone(p);elephc_crypto_free(q)}" elephc_crypto
probe 'mir] unreleased' "$crypto unsafe fn f(p:*mut u8){let _=elephc_crypto_clone(p);elephc_crypto_free(p)}" elephc_crypto
probe pass "$helpers fn f(i:usize){let p=make();retire(p.wrapping_add(i).wrapping_sub(i))}"
probe 'mir] release through' "$helpers fn f(i:usize){let p=make();retire(p.wrapping_add(i).wrapping_sub(i as u8 as usize))}"
probe 'mir] release through' "$helpers fn f(i:usize,j:usize){let p=make();retire(p.wrapping_add(i).wrapping_sub(j))}"
probe 'mir] out of bounds' "$helpers unsafe fn f(){let p=make();*p.wrapping_add(1)=2;retire(p)}"
probe unknown "$helpers unsafe fn f(i:usize){let p=make();*p.wrapping_add(i)=2;retire(p)}"
wide='fn wide()->*mut u64{Box::into_raw(Box::new(0))} unsafe fn done(p:*mut u64){drop(Box::from_raw(p))}'
probe pass "$wide unsafe fn f(i:usize){let p=wide();*p.cast::<u8>().wrapping_add(i&7)=2;done(p)}"
probe 'mir] out of bounds' "$wide unsafe fn f(i:usize){let p=wide();*p.cast::<u8>().wrapping_add(i&15)=2;done(p)}"
probe 'mir] misaligned' "$wide unsafe fn f(){let p=wide();*p.cast::<u8>().wrapping_add(1).cast::<u32>()=2;done(p)}"
for set in HashSet BTreeSet; do
    trace="let mut s=std::collections::$set::new();let p=make();s.insert(p);let q=s.take(&p).unwrap();"
    PROBE_PANIC=abort probe pass "$helpers fn f(){$trace retire(q)}"
    PROBE_PANIC=abort probe 'mir] double' "$helpers fn f(){$trace retire(q);retire(p)}"
    PROBE_PANIC=abort probe 'mir] unreleased' "$helpers fn f(){$trace}"
done
for map in HashMap BTreeMap; do
    trace="let mut m=std::collections::$map::new();let p=make();m.insert(k,p);let q=m.remove(&k).unwrap();"
    PROBE_PANIC=abort probe pass "$helpers fn f(k:u32){$trace retire(q)}"
    PROBE_PANIC=abort probe 'mir] double' "$helpers fn f(k:u32){$trace retire(q);retire(p)}"
    PROBE_PANIC=abort probe unknown "$helpers fn f(k:u32,j:u32){let mut m=std::collections::$map::new();m.insert(k,make());retire(m.remove(&j).unwrap())}"
    PROBE_PANIC=abort probe pass "$helpers fn f(k:u32){let mut m=std::collections::$map::new();m.insert(k,make());retire(m.insert(k,make()).unwrap());retire(m.remove(&k).unwrap())}"
done
probe pass "$helpers fn f(){let mut d=std::collections::VecDeque::with_capacity(2);let p=make();d.push_front(p);retire(d.pop_back().unwrap())}"
probe 'mir] unreleased' "$helpers fn f(){let mut v=Vec::with_capacity(1);v.push(make());v.clear()}"
PROBE_PANIC=abort probe pass "$helpers fn f(){let mut v=Vec::with_capacity(1);let mut m=Vec::with_capacity(1);v.push(make());m.push(v);retire(m.pop().unwrap().pop().unwrap())}"
for iter in 'into_iter()' 'drain(..)'; do
    trace="let mut v=Vec::with_capacity(1);let p=make();v.push(p);let mut it=v.$iter;retire(it.next().unwrap());"
    PROBE_PANIC=abort probe pass "$helpers fn f(){$trace}"
    PROBE_PANIC=abort probe 'mir] double' "$helpers fn f(){$trace retire(p)}"
done
probe pass "$helpers fn f(){let mut v=Vec::with_capacity(1);v.push(make());v.retain(|_|true);retire(v.pop().unwrap())}"
probe 'mir] unreleased' "$helpers fn f(){let mut v=Vec::with_capacity(1);v.push(make());v.retain(|_|false)}"
trace='let mut v=Vec::with_capacity(2);let p=make();v.push(p);v.push(make());let q=v.remove(i&1);'
PROBE_PANIC=abort probe pass "$helpers fn f(i:usize){$trace retire(q);retire(v.pop().unwrap())}"
PROBE_PANIC=abort probe 'mir] double' "$helpers fn f(i:usize){$trace retire(q);retire(p)}"
borrow='mod curl_ffi{unsafe extern "C"{pub fn elephc_curl_easy_take_body(id:i64,p:*mut *mut u8,len:*mut usize)->i32;pub fn elephc_curl_easy_reset(id:i64);}}'
take='let mut p=std::ptr::null_mut();let mut len=0;curl_ffi::elephc_curl_easy_take_body(1,&mut p,&mut len);'
probe 'mir] borrowed output escapes' "$borrow unsafe fn f()->*mut u8{$take p}"
probe 'mir] invalid borrowed output use' "$borrow $helpers unsafe fn f(){$take retire(p)}"
probe 'mir] expired output borrow' "$borrow unsafe fn f(){$take curl_ffi::elephc_curl_easy_reset(1);let _=p.is_null();}"
probe pass "$heap unsafe fn f(){let p=calloc(1,1);if p.is_null(){return} free(p)}" libc
probe 'mir] null dereference' "$heap unsafe fn f(){let p=calloc(1,1);if p.is_null(){*p=2} free(p)}" libc
probe 'mir] unreleased' "$heap unsafe fn f(){let p=calloc(1,1);if p.is_null(){free(p)}}" libc
copy='mod elephc_memoir{pub mod runtime_bytes{pub fn copy_borrowed(_: *mut u8,_:usize){}}}'
probe pass "$borrow $copy unsafe fn f(){$take elephc_memoir::runtime_bytes::copy_borrowed(p,len)}"
probe 'mir] borrowed output length mismatch' "$borrow $copy unsafe fn f(){$take elephc_memoir::runtime_bytes::copy_borrowed(p,42)}"
# Strong edges survive the last external Drop. A weak edge or an explicit cut breaks the cycle.
for shared in 'rc::Rc' 'sync::Arc'; do
    node="use std::${shared} as P;use std::cell::RefCell;struct N(RefCell<Option<P<N>>>);"
    pair='let a=P::new(N(RefCell::new(None)));let b=P::new(N(RefCell::new(None)));'
    link='a.0.replace(Some(b.clone()));b.0.replace(Some(a.clone()));'
    PROBE_PANIC=abort probe heap "$node fn f(){$pair $link}"
    PROBE_PANIC=abort probe pass "$node fn f(){$pair $link a.0.take();}"
    PROBE_PANIC=abort probe heap "$node fn edge(a:&P<N>,b:&P<N>){a.0.replace(Some(b.clone()));} fn f(){$pair edge(&a,&b);edge(&b,&a);}"
    PROBE_PANIC=abort probe pass "$node fn edge(a:&P<N>,b:&P<N>){a.0.replace(Some(b.clone()));} fn f(){$pair edge(&a,&b);edge(&a,&b);}"
    PROBE_PANIC=abort probe heap "$node fn f(){$pair let link=||{a.0.replace(Some(a.clone()));};link();}"
    vector="use std::$shared as P;use std::cell::RefCell;struct N(RefCell<Vec<P<N>>>);"
    PROBE_PANIC=abort probe heap "$vector fn f(){let a=P::new(N(RefCell::new(vec![])));a.0.borrow_mut().push(a.clone());}"
    PROBE_PANIC=abort probe pass "$vector fn f(){let a=P::new(N(RefCell::new(vec![])));a.0.borrow_mut().push(a.clone());a.0.borrow_mut().clear();}"
    PROBE_PANIC=abort probe heap "$node fn f(){$pair *a.0.borrow_mut()=Some(a.clone());}"
    PROBE_PANIC=abort probe pass "$node fn f(){$pair a.0.replace(Some(b.clone()));}"
    PROBE_PANIC=abort probe heap "use std::${shared} as P;use std::cell::UnsafeCell;struct N(UnsafeCell<Option<P<N>>>);fn f(){let a=P::new(N(UnsafeCell::new(None)));unsafe{*a.0.get()=Some(a.clone())}}"
done
probe pass 'use std::rc::{Rc,Weak};use std::cell::RefCell;struct N(RefCell<Option<Weak<N>>>);fn f(){let a=Rc::new(N(RefCell::new(None)));a.0.replace(Some(Rc::downgrade(&a)));}'
# Keep the exported ABI constant while changing the provider's return or release.
crypto_provider='fn into_handle()->*mut u8{Box::into_raw(Box::new(1))} fn elephc_crypto_init_spec()->*mut u8{into_handle()}'
clone='fn elephc_crypto_clone(_: *mut u8)->*mut u8{Box::into_raw(Box::new(2))}'
free='unsafe fn elephc_crypto_free(p:*mut u8){drop(Box::from_raw(p))}'
MEMOIR_PROVIDER=1 probe pass "$crypto_provider $clone $free" elephc_crypto
MEMOIR_PROVIDER=1 probe 'provider] elephc_crypto_clone' "$crypto_provider fn elephc_crypto_clone(p:*mut u8)->*mut u8{p} $free" elephc_crypto
MEMOIR_PROVIDER=1 probe 'provider] elephc_crypto_free' "$crypto_provider $clone unsafe fn elephc_crypto_free(_: *mut u8){}" elephc_crypto
MEMOIR_PROVIDER=1 probe 'provider] elephc_crypto_free' "$crypto_provider $clone unsafe fn elephc_crypto_free(p:*mut u8){drop(Box::from_raw(p));drop(Box::from_raw(p))}" elephc_crypto

probe pass "$heap unsafe fn f(i:usize,n:usize){let p=calloc(n,1);if p.is_null(){return} if i<n{*p.wrapping_add(i)=7}free(p)}" libc
probe pass "$heap unsafe fn f(i:usize,n:usize){let p=calloc(n,8);if p.is_null(){return} if i<n{*p.cast::<u64>().wrapping_add(i)=7}free(p)}" libc
probe 'unknown] ' "$heap unsafe fn f(i:usize,n:usize){let p=calloc(n,1);if i<n{*p.wrapping_add(i).wrapping_add(1)=7}free(p)}" libc
probe unknown "$heap unsafe fn f(i:usize,n:usize){let p=calloc(n,8);if i<n{*p.wrapping_add(1).cast::<u32>().wrapping_add(i)=7}free(p)}" libc
MEMOIR_PROVIDER=1 probe 'provider] elephc_crypto_free' "$crypto_provider $clone unsafe fn elephc_crypto_free(p:*mut u8){std::mem::forget(Box::from_raw(p))}" elephc_crypto

cells='use std::rc::Rc;use std::cell::RefCell;struct N(RefCell<Option<Rc<N>>>,RefCell<Option<Rc<N>>>);'
init='let a=Rc::new(N(RefCell::new(None),RefCell::new(None)));a.0.replace(Some(a.clone()));'
PROBE_PANIC=abort probe heap "$cells fn f(){$init a.1.take();}"
PROBE_PANIC=abort probe pass "$cells fn f(){$init a.0.take();}"
PROBE_PANIC=abort probe heap "$cells fn f(n:usize){let a=Rc::new(N(RefCell::new(None),RefCell::new(None)));for _ in 0..n{a.1.replace(Some(a.clone()));}}"

probe pass "$heap unsafe fn f(i:usize,j:usize,n:usize){let p=calloc(n,2);if p.is_null(){return} if i<j && j<n{*p.wrapping_add(i).wrapping_add(j)=7}free(p)}" libc
probe unknown "$heap unsafe fn f(i:usize,j:usize,n:usize){let p=calloc(n,1);if p.is_null(){return} if i<n && j<n{*p.wrapping_add(i).wrapping_add(j)=7}free(p)}" libc

dropper='use std::{rc::Rc,cell::RefCell};struct N(RefCell<Option<Rc<N>>>);struct D(Rc<N>);'
PROBE_PANIC=abort probe heap "$dropper impl Drop for D{fn drop(&mut self){self.0.0.replace(Some(self.0.clone()));}}fn f(){let a=Rc::new(N(RefCell::new(None)));let _d=D(a);}"
PROBE_PANIC=abort probe pass "$dropper impl Drop for D{fn drop(&mut self){self.0.0.take();}}fn f(){let a=Rc::new(N(RefCell::new(None)));a.0.replace(Some(a.clone()));let _d=D(a);}"
MEMOIR_BRIDGES=elephc_fixture probe bridge 'use std::mem::forget as hide;fn f(){hide(String::new())}' elephc_fixture
MEMOIR_BRIDGES=elephc_fixture probe pass 'fn f(x:u32)->u32{x+1}' elephc_fixture
MEMOIR_BRIDGES=elephc_fixture probe retirement 'unsafe fn f(p:*mut i32){drop(Box::from_raw(p));let q=p as *mut u32;drop(Box::from_raw(q))}' elephc_fixture
MEMOIR_BRIDGES=elephc_fixture probe retirement 'struct Pair{a:*mut i32,b:*mut i32}unsafe fn f(s:Pair){drop(Box::from_raw(s.a));let q=s.a;drop(Box::from_raw(q))}' elephc_fixture
MEMOIR_BRIDGES=elephc_fixture probe_clear_retirement 'struct Pair{a:*mut i32,b:*mut i32}unsafe fn f(s:Pair){drop(Box::from_raw(s.a));drop(Box::from_raw(s.b))}' elephc_fixture
MEMOIR_BRIDGES=elephc_fixture probe retirement '#[inline(never)]unsafe fn retire(p:*mut i32){drop(Box::from_raw(p))}unsafe fn f(p:*mut i32){retire(p);retire(p)}' elephc_fixture
MEMOIR_BRIDGES=elephc_fixture probe_clear_retirement '#[inline(never)]unsafe fn retire(p:*mut i32){drop(Box::from_raw(p))}unsafe fn f(p:*mut i32,q:*mut i32){retire(p);retire(q)}' elephc_fixture
MEMOIR_BRIDGES=elephc_fixture probe_clear_retirement 'struct Pair{a:*mut i32,b:*mut i32}unsafe fn f(mut s:Pair,q:*mut i32){let old=s.a;s=Pair{a:q,b:q};drop(Box::from_raw(old));drop(Box::from_raw(s.a))}' elephc_fixture
