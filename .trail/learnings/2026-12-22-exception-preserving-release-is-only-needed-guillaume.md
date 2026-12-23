---
title: Exception-preserving release is only needed for the last owner
author: Guillaume
date: 2026-12-22
branch: wip/object-release
cost: { minutes: 29, tokens: 244048 }
id: l-6551860f
scope: repo
status: active
src: agent
touches:
  - src/codegen_support/runtime/exceptions/cleanup_preserve.rs
  - src/codegen_support/abi/values.rs
---

Releasing an object local went through __rt_cleanup_preserve_exception (setjmp) even when another owner remained. The planned fix was a static proof that the class and everything it reaches has no __destruct; that is not needed for the common case. A decref with an owner count above one runs no PHP code, so emit_decref_preserving_exception calls __rt_cleanup_preserve_exception_unless_shared for object, array, hash and Mixed owners, which decrements directly and only tail-jumps to the bounded release for a last owner. Works for every class, destructors included. Iterable and callable keep the bounded release. On the object benchmark this took instructions retired from 12341M to 9218M.
