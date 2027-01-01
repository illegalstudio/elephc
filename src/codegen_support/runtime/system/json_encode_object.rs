//! Purpose:
//! Emits JSON object encoder runtime helper.
//! Provides the runtime assembly used by JSON builtins on the selected target.
//!
//! Called from:
//! - `crate::codegen_support::runtime::system` during runtime emission.
//!
//! Key details:
//! - Public-property walking and JsonSerializable dispatch depend on emitted per-class JSON descriptors.
//! - A serializer returning its own receiver walks the public properties once,
//!   for ordinary classes and enums alike (php-src semantics).

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::abi;
use crate::codegen_support::sentinels::{emit_resolve_tagged_scalar_property_tag, JSON_REFERENCE_PROPERTY_FLAG};

mod property_presence;

#[cfg(test)]
mod reference_tests;
#[cfg(test)]
mod cleanup_tests;

/// __rt_json_encode_object: encode a PHP object instance as JSON.
///
/// Looks up the per-class JSON descriptor (emitted by runtime/data.rs) and
/// either dispatches to the class's `jsonSerialize()` method when the class
/// implements `JsonSerializable`, or walks the public-property table and
/// emits `{"name":<value>,...}`.
///
/// Input:
///   ARM64: x0 = object pointer
///   x86_64: rax = object pointer
///
/// Output:
///   ARM64: x1 = ptr in concat_buf, x2 = length
///   x86_64: rax = ptr, rdx = length
pub(crate) fn emit_json_encode_object(emitter: &mut Emitter) {
    super::json_encode_recursion::emit_json_encode_recursion(emitter);
    if emitter.target.arch == Arch::X86_64 {
        emit_json_encode_object_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: json_encode_object ---");
    emitter.label_global("__rt_json_encode_object_body");
    emitter.instruction("sub sp, sp, #32");                                     // keep the object and linkage across the eval probe
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("str x0, [sp]");                                        // save the object
    emitter.instruction("mov x1, #5");                                          // view 5 is the JSON value
    emitter.instruction("mov x2, #-1");                                         // the view needs no scope
    emitter.instruction("bl __rt_eval_object_view");                            // eval() classes are known only to Magician
    emitter.instruction("mov x9, x0");                                          // keep the view
    emitter.instruction("ldr x0, [sp]");                                        // reload the object
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore the linkage
    emitter.instruction("add sp, sp, #32");                                     // release the probe frame
    emitter.instruction("cbz x9, __rt_json_encode_object_compiled");            // compiled objects continue below
    emitter.instruction("ldr x10, [x9]");                                       // load the view's runtime tag
    emitter.instruction("cmp x10, #6");                                         // only an unsupported unit enum comes back as an object
    emitter.instruction("b.ne __rt_json_encode_object_view");                   // other views are encoded as they are
    emitter.instruction("ldr x10, [x9, #8]");                                   // load the viewed object
    emitter.instruction("cmp x10, x0");                                         // is it the enum case itself?
    emitter.instruction("b.ne __rt_json_encode_object_view");                   // another object is an ordinary view
    emitter.instruction("sub sp, sp, #16");                                     // reserve a helper call frame
    emitter.instruction("stp x29, x30, [sp]");                                  // preserve the linkage across the release
    emitter.instruction("mov x0, x9");                                          // pass the view
    emitter.instruction("bl __rt_decref_mixed");                                // release the returned enum reference
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore the linkage
    emitter.instruction("add sp, sp, #16");                                     // release the helper call frame
    emitter.instruction("b __rt_json_enum_unit");                               // report the unsupported unit enum
    emitter.label("__rt_json_encode_object_view");
    emitter.instruction("mov x0, x9");                                          // pass the view
    emitter.instruction("b __rt_eval_json_value");                              // encode it in place of the object
    emitter.label("__rt_json_encode_object_compiled");
    // -- typed containers reach stdClass here: its properties live in a hash, not a descriptor --
    emitter.instruction("ldr x9, [x0]");                                        // load the class id
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_stdclass_class_id");
    emitter.instruction("ldr x10, [x10]");                                      // load the stdClass class id
    emitter.instruction("cmp x9, x10");                                         // is this a stdClass instance?
    emitter.instruction("b.ne __rt_json_encode_object_declared");               // declared classes walk their descriptor
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the property hash
    emitter.instruction("b __rt_json_encode_stdclass");                         // encode it as an object
    emitter.label("__rt_json_encode_object_declared");
    super::json_encode_enum::emit_dispatch(emitter);

    // -- set up stack frame --
    // Stack layout (256 bytes):
    //   [sp, #0]   = object pointer / scratch-copy owner during the final release
    //   [sp, #8]   = emitted property count / saved scratch length and concat offset
    //   [sp, #16]  = call-frame receiver / returned-result Mixed owner
    //   [sp, #24]  = descriptor pointer
    //   [sp, #32]  = property index (loop counter)
    //   [sp, #40]  = property count / prefix-copy owner during the serializer call
    //   [sp, #48]  = scratch (prop_index)
    //   [sp, #56]  = scratch (type_tag)
    //   [sp, #64]  = scratch (prop value lo)
    //   [sp, #72]  = scratch (prop value hi) / saved _json_depth_limit
    //   [sp, #80]  = JsonSerializable saved _json_last_error
    //   [sp, #88]  = JsonSerializable saved _json_active_flags
    //   [sp, #96]  = JsonSerializable saved _json_active_depth
    //   [sp, #104] = JsonSerializable saved _json_indent_depth
    //   [sp, #112] = saved x29
    //   [sp, #120] = saved x30
    //   [sp, #128..#159] = output-buffer descriptor (start, cursor, end, opening offset)
    //   [sp, #160..#207] = call-frame receiver / returned-result exception-owner record
    //   [sp, #208..#255] = prefix-copy / scratch-copy exception-owner record
    emitter.instruction("sub sp, sp, #256");                                    // allocate the encoder frame, output descriptor, and two fixed cleanup records
    emitter.instruction("stp x29, x30, [sp, #112]");                            // save frame pointer and return address
    emitter.instruction("add x29, sp, #112");                                   // establish a stable frame pointer for the encoder
    emitter.instruction("str x0, [sp, #0]");                                    // save the object pointer for downstream loads
    emitter.instruction("str xzr, [sp, #16]");                                  // default the receiver/result owner slot to null for ordinary encoding

    // -- enter the recursion-depth check --
    emitter.instruction("bl __rt_json_depth_enter");                            // increment _json_active_depth and throw on overflow when requested

    // -- open the output buffer at the scratch tail --
    emitter.instruction("add x0, sp, #128");                                    // address of the output-buffer descriptor
    emitter.instruction("bl __rt_strbuf_init");                                 // open the buffer at the current scratch offset
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the object pointer the helper call clobbered

    // -- bounds-check the class id and resolve the JSON descriptor --
    emitter.instruction("ldr x12, [x0]");                                       // load class_id from the object header
    crate::codegen_support::abi::emit_symbol_address(emitter, "x13", "_class_gc_desc_count");
    emitter.instruction("ldr x13, [x13]");                                      // load the total number of registered class descriptors
    emitter.instruction("cmp x12, x13");                                        // is the class_id within the descriptor table?
    emitter.instruction("b.hs __rt_json_obj_open_only");                        // an out-of-range class_id falls back to an empty object literal
    crate::codegen_support::abi::emit_symbol_address(emitter, "x13", "_class_json_desc_ptrs");
    emitter.instruction("lsl x14, x12, #3");                                    // scale class_id by 8 bytes per descriptor pointer
    emitter.instruction("ldr x13, [x13, x14]");                                 // load the descriptor pointer for the current class
    emitter.instruction("str x13, [sp, #24]");                                  // save the descriptor pointer for downstream loads

    // -- check the JsonSerializable flag --
    emitter.instruction("ldr x12, [x13]");                                      // load the class JSON descriptor flags word
    emitter.instruction("tst x12, #1");                                         // is JsonSerializable bit set on the descriptor?
    emitter.instruction("b.eq __rt_json_obj_walk_props");                       // ordinary classes walk public properties directly
    emitter.instruction("ldr x14, [x13, #8]");                                  // load the jsonSerialize method symbol from the descriptor
    emitter.instruction("cbz x14, __rt_json_obj_walk_props");                   // missing method targets fall through to the property walker
    emitter.instruction("str x14, [sp, #32]");                                  // park the jsonSerialize target across helper calls that clobber x14
    // The user method's body resets _concat_off and writes scratch at the
    // beginning of concat_buf, which would trash any caller prefix already
    // there (e.g. an enclosing assoc/array encoder's `{"key":` bytes).
    // Persist the caller's prefix to heap, run jsonSerialize, then copy the
    // prefix back before re-establishing concat_off and encoding the result.
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [x9]");                                       // capture the caller-visible concat-buffer offset before the user method runs
    emitter.instruction("str x10, [sp, #24]");                                  // save the captured offset (= prefix length) across the user method invocation
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_json_last_error");
    emitter.instruction("ldr x10, [x9]");                                       // capture the outer JSON error state before user code can run nested JSON calls
    emitter.instruction("str x10, [sp, #80]");                                  // save _json_last_error across jsonSerialize()
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_json_active_flags");
    emitter.instruction("ldr x10, [x9]");                                       // capture the outer JSON flag bitmask before user code can change it
    emitter.instruction("str x10, [sp, #88]");                                  // save _json_active_flags across jsonSerialize()
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_json_active_depth");
    emitter.instruction("ldr x10, [x9]");                                       // capture the outer JSON depth before user code can reset it
    emitter.instruction("str x10, [sp, #96]");                                  // save _json_active_depth across jsonSerialize()
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_json_indent_depth");
    emitter.instruction("ldr x10, [x9]");                                       // capture the outer pretty-print depth before user code can reset it
    emitter.instruction("str x10, [sp, #104]");                                 // save _json_indent_depth across jsonSerialize()
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_json_depth_limit");
    emitter.instruction("ldr x10, [x9]");                                       // capture the outer JSON depth limit before user code can change it
    emitter.instruction("str x10, [sp, #72]");                                  // save _json_depth_limit across jsonSerialize()
    emitter.instruction("str xzr, [sp, #40]");                                  // default the saved prefix heap pointer to null for empty prefixes
    emitter.instruction("add x11, sp, #40");                                    // address the prefix owner for exceptions during the serializer call
    abi::emit_link_call_operand_owner_at_stack(emitter, "x11", false, 208);
    emitter.instruction("ldr x10, [sp, #24]");                                  // recover the prefix length after saving unrelated JSON state
    emitter.instruction("cbz x10, __rt_json_obj_jsonserialize_invoke");         // skip the prefix copy when there is no caller-visible prefix to preserve
    crate::codegen_support::abi::emit_symbol_address(emitter, "x1", "_concat_buf");
    emitter.instruction("mov x2, x10");                                         // copy the prefix length into the str_persist length register
    emitter.instruction("bl __rt_str_persist");                                 // duplicate the caller prefix into a heap-owned buffer
    emitter.instruction("str x1, [sp, #40]");                                   // remember the heap-owned prefix pointer for the post-call restore
    emitter.label("__rt_json_obj_jsonserialize_invoke");
    emitter.instruction("ldr x0, [sp, #0]");                                    // load the receiver before acquiring the call-frame owner
    emitter.instruction("bl __rt_incref");                                      // keep the receiver alive even when jsonSerialize drops its last external reference
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the receiver after the incref helper
    emitter.instruction("str x0, [sp, #16]");                                   // publish the call-frame receiver owner for exceptional cleanup
    emitter.instruction("add x11, sp, #16");                                    // address the call-frame owner record
    abi::emit_link_call_operand_owner_at_stack(emitter, "x11", false, 160);
    emitter.instruction("ldr x0, [sp, #0]");                                    // restore the receiver object pointer for the method call
    emitter.instruction("ldr x14, [sp, #32]");                                  // reload the saved jsonSerialize method target
    emitter.instruction("blr x14");                                             // invoke jsonSerialize on the receiver and capture the boxed result
    emitter.instruction("str x0, [sp, #48]");                                   // park the boxed mixed return value across the receiver release
    emitter.instruction("ldr x0, [sp, #16]");                                   // load the call-frame receiver after the returned box acquired its own reference
    emitter.instruction("ldr x11, [sp, #48]");                                  // load the returned box before transferring its guard
    emitter.instruction("str x11, [sp, #16]");                                  // transfer the guard to the result before a receiver destructor can throw
    emitter.instruction("bl __rt_decref_any");                                  // balance the call-frame retain while the result and prefix stay guarded
    // Copy the heap-owned prefix back into concat_buf[0..prefix_len].
    emitter.instruction("ldr x10, [sp, #24]");                                  // reload the saved prefix length
    emitter.instruction("cbz x10, __rt_json_obj_jsonserialize_after_restore");  // skip the prefix restore when no prefix was preserved
    emitter.instruction("ldr x11, [sp, #40]");                                  // reload the heap-owned prefix pointer
    emitter.instruction("cbz x11, __rt_json_obj_jsonserialize_after_restore");  // defensive null guard for the heap-owned prefix pointer
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_concat_buf");
    emitter.instruction("mov x13, #0");                                         // initialize the prefix copy index
    emitter.label("__rt_json_obj_prefix_restore");
    emitter.instruction("cmp x13, x10");                                        // have we copied every prefix byte back?
    emitter.instruction("b.ge __rt_json_obj_jsonserialize_after_restore");      // exit once the entire prefix is restored
    emitter.instruction("ldrb w14, [x11, x13]");                                // load the next prefix byte from the heap-owned copy
    emitter.instruction("strb w14, [x12, x13]");                                // restore the byte into concat_buf at the original offset
    emitter.instruction("add x13, x13, #1");                                    // advance the prefix copy index
    emitter.instruction("b __rt_json_obj_prefix_restore");                      // continue the prefix restore loop
    emitter.label("__rt_json_obj_jsonserialize_after_restore");
    abi::emit_unlink_call_operand_owner_at_stack(emitter, 208);
    emitter.instruction("ldr x0, [sp, #40]");                                   // load the owned prefix copy after its bytes have been restored
    emitter.instruction("str xzr, [sp, #40]");                                  // clear the prefix owner before releasing it
    emitter.instruction("bl __rt_decref_any");                                  // release the temporary string copy, including the null-prefix case
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [sp, #24]");                                  // reload the saved pre-call concat-buffer offset
    emitter.instruction("str x10, [x9]");                                       // restore the concat-buffer offset so encode_mixed appends at our intended slot
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_json_last_error");
    emitter.instruction("ldr x10, [sp, #80]");                                  // reload the outer JSON error state after user code returns
    emitter.instruction("str x10, [x9]");                                       // restore _json_last_error before encoding the serialized value
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_json_active_flags");
    emitter.instruction("ldr x10, [sp, #88]");                                  // reload the outer JSON flag bitmask after user code returns
    emitter.instruction("str x10, [x9]");                                       // restore _json_active_flags before encoding the serialized value
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_json_active_depth");
    emitter.instruction("ldr x10, [sp, #96]");                                  // reload the outer JSON depth after user code returns
    emitter.instruction("str x10, [x9]");                                       // restore _json_active_depth before recursive JSON encoding resumes
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_json_indent_depth");
    emitter.instruction("ldr x10, [sp, #104]");                                 // reload the outer pretty-print depth after user code returns
    emitter.instruction("str x10, [x9]");                                       // restore _json_indent_depth before recursive JSON encoding resumes
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_json_depth_limit");
    emitter.instruction("ldr x10, [sp, #72]");                                  // reload the outer JSON depth limit after user code returns
    emitter.instruction("str x10, [x9]");                                       // restore _json_depth_limit before recursive JSON encoding resumes
    emitter.instruction("ldr x0, [sp, #48]");                                   // restore the boxed mixed return value before encoding it
    // -- walk public properties once on a serializer self return --
    // php-src encodes a self-returned receiver by walking its public properties
    // rather than recursing into jsonSerialize again, and this holds for every
    // class, not only enums. A call-frame retain keeps the receiver alive until
    // the returned box acquires its own reference; after that retain is balanced,
    // the box owns the receiver through the property walk and any final destructor.
    emitter.instruction("cbz x0, __rt_json_obj_jsonserialize_mixed");           // null returns retain the ordinary mixed encoder
    emitter.instruction("ldr x9, [x0]");                                        // inspect the boxed result tag
    emitter.instruction("cmp x9, #6");                                          // only object results can be the receiver
    emitter.instruction("b.ne __rt_json_obj_jsonserialize_mixed");              // other values retain recursive encoding
    emitter.instruction("ldr x9, [x0, #8]");                                    // load the returned object identity
    emitter.instruction("ldr x10, [sp, #0]");                                   // load the original receiver identity
    emitter.instruction("cmp x9, x10");                                         // did jsonSerialize return its own receiver?
    emitter.instruction("b.ne __rt_json_obj_jsonserialize_mixed");              // distinct objects retain recursive encoding
    emitter.instruction("str x0, [sp, #16]");                                   // keep the already-guarded result box alive until the property walk completes
    emitter.instruction("ldr x12, [sp, #0]");                                   // reload the receiver kept alive by the saved result box
    emitter.instruction("ldr x12, [x12]");                                      // recover its class id
    abi::emit_symbol_address(emitter, "x13", "_class_json_desc_ptrs");
    emitter.instruction("ldr x13, [x13, x12, lsl #3]");                         // recover the descriptor overwritten by prefix storage
    emitter.instruction("str x13, [sp, #24]");                                  // restore the descriptor for the property walker
    emitter.instruction("b __rt_json_obj_walk_props");                          // walk the receiver without invoking the serializer again
    emitter.label("__rt_json_obj_jsonserialize_mixed");
    emitter.instruction("ldr x0, [sp, #48]");                                   // reload a non-self result for ordinary recursive encoding
    emitter.instruction("bl __rt_json_encode_mixed");                           // encode the boxed mixed return value as JSON
    emitter.instruction("stp x1, x2, [sp, #32]");                               // checkpoint the encoded result slice across depth cleanup
    abi::emit_unlink_call_operand_owner_at_stack(emitter, 160);
    emitter.instruction("ldr x0, [sp, #48]");                                   // recover the owned serializer result after encoding
    emitter.instruction("str xzr, [sp, #16]");                                  // clear the result owner before its normal release
    emitter.instruction("bl __rt_decref_mixed");                                // release the temporary projection and its nested values
    emitter.instruction("bl __rt_json_depth_exit");                             // balance object entry after recursive result encoding
    emitter.instruction("ldp x1, x2, [sp, #32]");                               // restore the encoded result slice after cleanup
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address after JsonSerializable encoding
    emitter.instruction("add sp, sp, #256");                                    // deallocate the object encoder scratch frame
    emitter.instruction("ret");                                                 // return the JSON encoded result produced by mixed encoding

    // -- empty object fallback (missing class id) --
    emitter.label("__rt_json_obj_open_only");
    emitter.instruction("add x0, sp, #128");                                    // address of the output-buffer descriptor
    emitter.instruction("mov x1, #2");                                          // room for the empty object literal
    emitter.instruction("bl __rt_json_buf_ensure");                             // x11 = cursor with headroom reserved
    emitter.instruction("mov w12, #123");                                       // ASCII '{'
    emitter.instruction("strb w12, [x11]");                                     // emit the opening brace for the empty object literal
    emitter.instruction("add x11, x11, #1");                                    // advance past the opening brace
    emitter.instruction("mov w12, #125");                                       // ASCII '}'
    emitter.instruction("strb w12, [x11]");                                     // emit the closing brace for the empty object literal
    emitter.instruction("add x11, x11, #1");                                    // advance past the closing brace
    emitter.instruction("b __rt_json_obj_finalize");                            // jump to the shared finalization tail

    // -- walk public properties from the descriptor --
    emitter.label("__rt_json_obj_walk_props");
    emitter.instruction("ldr x13, [sp, #24]");                                  // reload the descriptor pointer
    emitter.instruction("ldr x14, [x13, #16]");                                 // load the public property count
    emitter.instruction("str x14, [sp, #40]");                                  // save the public property count for the loop guard

    emitter.instruction("add x0, sp, #128");                                    // address of the output-buffer descriptor
    emitter.instruction("mov x1, #1");                                          // room for the opening brace
    emitter.instruction("bl __rt_json_buf_ensure");                             // x11 = cursor with headroom reserved
    emitter.instruction("mov w12, #123");                                       // ASCII '{'
    emitter.instruction("strb w12, [x11]");                                     // emit the opening brace before the first property
    emitter.instruction("add x11, x11, #1");                                    // advance past the opening brace
    emitter.instruction("str x11, [sp, #136]");                                 // save the running write pointer after the opening brace
    emitter.instruction("bl __rt_json_pretty_push");                            // enter one pretty-print indentation level after the object opens
    emitter.instruction("str xzr, [sp, #32]");                                  // initialize the property loop index to zero
    emitter.instruction("str xzr, [sp, #8]");                                   // count properties that actually produce JSON entries

    emitter.label("__rt_json_obj_loop");
    emitter.instruction("ldr x10, [sp, #32]");                                  // reload the current property loop index
    emitter.instruction("ldr x14, [sp, #40]");                                  // reload the total public property count
    emitter.instruction("cmp x10, x14");                                        // are there more properties to encode?
    emitter.instruction("b.ge __rt_json_obj_close");                            // emit the closing brace once every property is encoded

    // Compute descriptor entry address: descriptor + 24 + index * 32
    emitter.instruction("ldr x13, [sp, #24]");                                  // reload the descriptor pointer for the current iteration
    emitter.instruction("add x13, x13, #24");                                   // skip the leading flags / jsonSerialize / count words
    emitter.instruction("mov x9, #32");                                         // each descriptor entry occupies 32 bytes
    emitter.instruction("mul x9, x10, x9");                                     // compute the byte offset of the current entry
    emitter.instruction("add x13, x13, x9");                                    // advance to the requested property descriptor entry

    // Save name_ptr / name_len / prop_index / type_tag in scratch slots
    emitter.instruction("ldr x14, [x13]");                                      // load the property name pointer
    emitter.instruction("ldr x15, [x13, #8]");                                  // load the property name length
    emitter.instruction("ldr x16, [x13, #16]");                                 // load the property runtime slot index
    emitter.instruction("ldr x17, [x13, #24]");                                 // load the property compile-time type tag
    emitter.instruction("str x16, [sp, #48]");                                  // save the property slot index for value loading
    emitter.instruction("str x17, [sp, #56]");                                  // save the property type tag for runtime dispatch
    property_presence::emit_skip_uninitialized(emitter);

    // Reserve room for the separator, the indentation, and the key punctuation.
    emitter.instruction("add x0, sp, #128");                                    // address of the output-buffer descriptor
    emitter.instruction("mov x1, #1");                                          // room for the comma separator
    emitter.instruction("bl __rt_json_buf_ensure");                             // grow first: every punctuation byte of this key prefix fits after it

    // Comma separator before all but the first property
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the property loop index after the reservation
    emitter.instruction("cbz x10, __rt_json_obj_key");                          // skip the comma before the first property entry
    emitter.instruction("ldr x11, [sp, #136]");                                 // reload the running write pointer
    emitter.instruction("mov w12, #44");                                        // ASCII ','
    emitter.instruction("strb w12, [x11]");                                     // emit the comma between encoded property entries
    emitter.instruction("add x11, x11, #1");                                    // advance past the comma separator
    emitter.instruction("str x11, [sp, #136]");                                 // save the running write pointer after the comma

    emitter.label("__rt_json_obj_key");
    emitter.instruction("ldr x11, [sp, #136]");                                 // reload the running write pointer for the key prefix
    emitter.instruction("bl __rt_json_pretty_line");                            // append newline and indentation for this property when pretty-printing
    emitter.instruction("str x11, [sp, #136]");                                 // save the write pointer after any pretty indentation
    emitter.instruction("mov w12, #34");                                        // ASCII '"'
    emitter.instruction("strb w12, [x11]");                                     // emit the opening quote for the property name
    emitter.instruction("add x11, x11, #1");                                    // advance past the opening quote
    emitter.instruction("str x11, [sp, #136]");                                 // record the cursor past the opening quote

    // Append the property name bytes (no escaping — PHP property names cannot
    // legally contain JSON-significant control or escape chars). The append grows
    // the buffer first, so a long name cannot run past it.
    emitter.instruction("ldr x13, [sp, #24]");                                  // reload the descriptor pointer
    emitter.instruction("add x13, x13, #24");                                   // skip the leading flags / jsonSerialize / count words
    emitter.instruction("ldr x10, [sp, #32]");                                  // reload the property loop index
    emitter.instruction("add x13, x13, x10, lsl #5");                           // advance to the current 32-byte property descriptor entry
    emitter.instruction("ldr x1, [x13]");                                       // property name pointer
    emitter.instruction("ldr x2, [x13, #8]");                                   // property name length
    emitter.instruction("add x0, sp, #128");                                    // address of the output-buffer descriptor
    emitter.instruction("bl __rt_json_buf_append");                             // copy the name to the cursor; x11 = advanced cursor
    emitter.instruction("mov w12, #34");                                        // ASCII '"'
    emitter.instruction("strb w12, [x11]");                                     // emit the closing quote for the property name
    emitter.instruction("add x11, x11, #1");                                    // advance past the closing quote
    emitter.instruction("mov w12, #58");                                        // ASCII ':'
    emitter.instruction("strb w12, [x11]");                                     // emit the colon separating key and value
    emitter.instruction("add x11, x11, #1");                                    // advance past the colon
    emitter.instruction("bl __rt_json_pretty_colon_space");                     // append the pretty-print key/value space when requested
    emitter.instruction("str x11, [sp, #136]");                                 // save the running write pointer after the key prefix

    // Sync concat_off so nested encoders do not format over the existing prefix.
    emitter.instruction("add x0, sp, #128");                                    // address of the output-buffer descriptor
    emitter.instruction("bl __rt_strbuf_sync");                                 // publish the scratch offset for nested value encoders

    // Load property value from the object instance.
    // Property slot offset = 8 + prop_index * 16
    emitter.instruction("ldr x16, [sp, #48]");                                  // reload the property runtime slot index
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the receiver object pointer
    emitter.instruction("mov x9, #16");                                         // each property slot occupies 16 bytes
    emitter.instruction("mul x9, x16, x9");                                     // compute the property slot byte offset within the instance
    emitter.instruction("add x9, x9, #8");                                      // skip the leading class_id field at offset 0
    emitter.instruction("add x9, x0, x9");                                      // resolve the absolute address of the property slot
    emitter.instruction("ldr x17, [sp, #56]");                                  // recover the payload tag and reference-storage flag
    emitter.instruction(&format!("tbz x17, #{}, __rt_json_obj_direct_payload", JSON_REFERENCE_PROPERTY_FLAG.trailing_zeros())); // ordinary properties already point at their payload words
    emitter.instruction("ldr x9, [x9]");                                        // follow the reference cell without acquiring another owner
    emitter.instruction("ldr x14, [x9]");                                       // provide the low word for canonical scalar payload resolution
    crate::codegen_support::runtime::reference_cells::resolve_scalar_property(
        emitter, "x9", "x17", "x14", "__rt_json_obj_scalar",
    );
    emitter.label("__rt_json_obj_direct_payload");
    emitter.instruction("and x17, x17, #255");                                  // leave the concrete PHP tag for value encoding
    emitter.instruction("str x17, [sp, #56]");                                  // preserve the resolved tag across nested encoding
    // x14, not x18: Apple AArch64 reserves x18 for the OS, which is free to overwrite it at
    // any point — the load and the store below are two instructions apart, and that is enough.
    // x14 carries nothing across this whole region, and x15 already served the same purpose
    // for the high word to avoid clobbering the caller's x19.
    emitter.instruction("ldr x14, [x9]");                                       // load the property low payload word
    emitter.instruction("ldr x15, [x9, #8]");                                   // load the property high payload word without clobbering caller x19
    emitter.instruction("str x14, [sp, #64]");                                  // save the property low payload across the encoder dispatch
    emitter.instruction("str x15, [sp, #72]");                                  // save the property high payload across the encoder dispatch

    // Dispatch on the property type tag. Each branch leaves the encoded
    // result in x1=ptr, x2=len so the shared copy code can append it.
    emitter.instruction("ldr x17, [sp, #56]");                                  // reload the saved property type tag
    emit_resolve_tagged_scalar_property_tag(emitter, "x17", "x15");
    emitter.instruction("cmp x17, #0");                                         // tag 0 = integer
    emitter.instruction("b.eq __rt_json_obj_val_int");                          // branch on the current JSON object encoder condition
    emitter.instruction("cmp x17, #1");                                         // tag 1 = string
    emitter.instruction("b.eq __rt_json_obj_val_str");                          // branch on the current JSON object encoder condition
    emitter.instruction("cmp x17, #2");                                         // tag 2 = float
    emitter.instruction("b.eq __rt_json_obj_val_float");                        // branch on the current JSON object encoder condition
    emitter.instruction("cmp x17, #3");                                         // tag 3 = bool
    emitter.instruction("b.eq __rt_json_obj_val_bool");                         // branch on the current JSON object encoder condition
    emitter.instruction("cmp x17, #4");                                         // tag 4 = indexed array
    emitter.instruction("b.eq __rt_json_obj_val_array");                        // branch on the current JSON object encoder condition
    emitter.instruction("cmp x17, #5");                                         // tag 5 = associative array
    emitter.instruction("b.eq __rt_json_obj_val_assoc");                        // branch on the current JSON object encoder condition
    emitter.instruction("cmp x17, #6");                                         // tag 6 = nested object
    emitter.instruction("b.eq __rt_json_obj_val_object");                       // branch on the current JSON object encoder condition
    emitter.instruction("cmp x17, #7");                                         // tag 7 = boxed mixed
    emitter.instruction("b.eq __rt_json_obj_val_mixed");                        // branch on the current JSON object encoder condition
    emitter.instruction("b __rt_json_obj_val_null");                            // every other tag (null, resource, ...) falls back to JSON null

    emitter.label("__rt_json_obj_val_int");
    emitter.instruction("ldr x0, [sp, #64]");                                   // load the integer payload
    emitter.instruction("bl __rt_itoa");                                        // format the integer as a decimal string
    emitter.instruction("b __rt_json_obj_val_copy");                            // jump to the shared result copy

    emitter.label("__rt_json_obj_val_str");
    emitter.instruction("ldr x1, [sp, #64]");                                   // load the string pointer payload
    emitter.instruction("ldr x2, [sp, #72]");                                   // load the string length payload
    emitter.instruction("bl __rt_json_encode_str");                             // encode the string as a quoted JSON string
    emitter.instruction("b __rt_json_obj_val_copy");                            // jump to the shared result copy

    emitter.label("__rt_json_obj_val_float");
    emitter.instruction("ldr x9, [sp, #64]");                                   // load the float bit pattern payload
    emitter.instruction("fmov d0, x9");                                         // move the float bits into the FP argument register
    emitter.instruction("bl __rt_json_encode_float");                           // encode the float, rejecting Inf/NaN per JSON semantics
    emitter.instruction("b __rt_json_obj_val_copy");                            // jump to the shared result copy

    emitter.label("__rt_json_obj_val_bool");
    emitter.instruction("ldr x0, [sp, #64]");                                   // load the bool payload
    emitter.instruction("bl __rt_json_encode_bool");                            // encode the bool as the true/false literal
    emitter.instruction("b __rt_json_obj_val_copy");                            // jump to the shared result copy

    emitter.label("__rt_json_obj_val_array");
    emitter.instruction("ldr x0, [sp, #64]");                                   // load the indexed-array pointer payload
    emitter.instruction("bl __rt_json_encode_array_dynamic");                   // encode the array via the dynamic array helper
    emitter.instruction("b __rt_json_obj_val_copy");                            // jump to the shared result copy

    emitter.label("__rt_json_obj_val_assoc");
    emitter.instruction("ldr x0, [sp, #64]");                                   // load the associative-array pointer payload
    emitter.instruction("bl __rt_json_encode_assoc");                           // encode the hash table as a JSON object
    emitter.instruction("b __rt_json_obj_val_copy");                            // jump to the shared result copy

    emitter.label("__rt_json_obj_val_object");
    emitter.instruction("ldr x0, [sp, #64]");                                   // load the nested object pointer payload
    emitter.instruction("bl __rt_json_encode_object");                          // recursively encode the nested object
    emitter.instruction("b __rt_json_obj_val_copy");                            // jump to the shared result copy

    emitter.label("__rt_json_obj_val_mixed");
    emitter.instruction("ldr x0, [sp, #64]");                                   // load the boxed mixed pointer payload
    emitter.instruction("bl __rt_json_encode_mixed");                           // encode the boxed mixed payload recursively
    emitter.instruction("b __rt_json_obj_val_copy");                            // jump to the shared result copy

    emitter.label("__rt_json_obj_val_null");
    emitter.instruction("bl __rt_json_encode_null");                            // encode unsupported tags as the JSON null literal

    emitter.label("__rt_json_obj_val_copy");
    // Append the encoded value bytes from (x1, x2) at the running write
    // position. Scalar encoders write in place at the prefix tail, but a
    // grown container or a long string comes back in its own transient block,
    // which the append copies and releases.
    emitter.instruction("add x0, sp, #128");                                    // address of the output-buffer descriptor
    emitter.instruction("bl __rt_json_buf_append");                             // copy the encoded value to the cursor, growing first

    emitter.instruction("ldr x10, [sp, #8]");                                   // recover the number of encoded properties
    emitter.instruction("add x10, x10, #1");                                    // count the completed key and value
    emitter.instruction("str x10, [sp, #8]");                                   // retain the emitted count for commas and closing lines
    emitter.label("__rt_json_obj_next_property");
    // Advance the loop index and continue.
    emitter.instruction("ldr x10, [sp, #32]");                                  // reload the property loop index
    emitter.instruction("add x10, x10, #1");                                    // advance to the next property entry
    emitter.instruction("str x10, [sp, #32]");                                  // save the updated loop index
    emitter.instruction("b __rt_json_obj_loop");                                // continue with the next property entry

    emitter.label("__rt_json_obj_close");
    emitter.instruction("add x0, sp, #128");                                    // address of the output-buffer descriptor
    emitter.instruction("mov x1, #1");                                          // room for the closing brace
    emitter.instruction("bl __rt_json_buf_ensure");                             // x11 = cursor with headroom for the closing line
    emitter.instruction("bl __rt_json_pretty_pop");                             // leave the object indentation level before closing it
    emitter.instruction("ldr x14, [sp, #8]");                                   // reload public property count to decide whether closing needs its own line
    emitter.instruction("cbz x14, __rt_json_obj_close_emit");                   // empty objects stay compact even under JSON_PRETTY_PRINT
    emitter.instruction("bl __rt_json_pretty_line");                            // append the closing-line indentation for non-empty pretty objects
    emitter.label("__rt_json_obj_close_emit");
    emitter.instruction("mov w12, #125");                                       // ASCII '}'
    emitter.instruction("strb w12, [x11]");                                     // emit the closing brace after the last property
    emitter.instruction("add x11, x11, #1");                                    // advance past the closing brace

    emitter.label("__rt_json_obj_finalize");
    emitter.instruction("str x11, [sp, #136]");                                 // checkpoint the write pointer across the depth-exit helper call
    emitter.instruction("ldr x0, [sp, #16]");                                   // load the self-return box saved for post-walk release
    emitter.instruction("cbz x0, __rt_json_obj_finalize_depth");                // ordinary walks have no self-return box to release
    // -- preserve scratch and JSON state across a self-return destructor --
    emitter.instruction("add x0, sp, #128");                                    // address the output descriptor before publishing its final cursor
    emitter.instruction("bl __rt_strbuf_sync");                                 // publish the final scratch offset before preserving its bytes
    abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [x9]");                                       // load the scratch length a nested destructor could overwrite
    emitter.instruction("str x10, [sp, #8]");                                   // save the scratch length and eventual concat offset
    abi::emit_symbol_address(emitter, "x9", "_json_last_error");
    emitter.instruction("ldr x10, [x9]");                                       // capture the current JSON error before the destructor runs
    emitter.instruction("str x10, [sp, #80]");                                  // save _json_last_error across the self-return release
    abi::emit_symbol_address(emitter, "x9", "_json_active_flags");
    emitter.instruction("ldr x10, [x9]");                                       // capture the current JSON flags before the destructor runs
    emitter.instruction("str x10, [sp, #88]");                                  // save _json_active_flags across the self-return release
    abi::emit_symbol_address(emitter, "x9", "_json_active_depth");
    emitter.instruction("ldr x10, [x9]");                                       // capture the current depth before the destructor runs
    emitter.instruction("str x10, [sp, #96]");                                  // save _json_active_depth across the self-return release
    abi::emit_symbol_address(emitter, "x9", "_json_indent_depth");
    emitter.instruction("ldr x10, [x9]");                                       // capture the current pretty depth before the destructor runs
    emitter.instruction("str x10, [sp, #104]");                                 // save _json_indent_depth across the self-return release
    abi::emit_symbol_address(emitter, "x9", "_json_depth_limit");
    emitter.instruction("ldr x10, [x9]");                                       // capture the current depth limit before the destructor runs
    emitter.instruction("str x10, [sp, #72]");                                  // save _json_depth_limit across the self-return release
    abi::emit_symbol_address(emitter, "x1", "_concat_buf");
    emitter.instruction("ldr x2, [sp, #8]");                                    // pass the exact scratch length to the persistence helper
    emitter.instruction("bl __rt_str_persist");                                 // copy every scratch byte a nested destructor could overwrite
    emitter.instruction("str x1, [sp, #0]");                                    // keep the scratch copy in its owner slot
    emitter.instruction("str x2, [sp, #8]");                                    // keep the returned copy length for the restore loop
    emitter.instruction("add x11, sp, #0");                                     // address the scratch-copy owner slot for exceptional cleanup
    abi::emit_link_call_operand_owner_at_stack(emitter, "x11", false, 208);
    abi::emit_unlink_call_operand_owner_at_stack(emitter, 160);
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload the self-return box after detaching its guard
    emitter.instruction("str xzr, [sp, #16]");                                  // clear the owner before a destructor can reenter cleanup
    emitter.instruction("bl __rt_decref_mixed");                                // release the self-return box after its receiver was encoded
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the scratch-copy length for restoration
    emitter.instruction("cbz x10, __rt_json_obj_release_scratch_done");         // skip the copy loop for an empty scratch prefix
    emitter.instruction("ldr x11, [sp, #0]");                                   // reload the owned scratch copy
    abi::emit_symbol_address(emitter, "x12", "_concat_buf");
    emitter.instruction("mov x13, #0");                                         // initialize the scratch restore index
    emitter.label("__rt_json_obj_release_scratch_restore");
    emitter.instruction("cmp x13, x10");                                        // have we restored every saved scratch byte?
    emitter.instruction("b.ge __rt_json_obj_release_scratch_done");             // leave the loop once the scratch prefix is restored
    emitter.instruction("ldrb w14, [x11, x13]");                                // load one saved scratch byte
    emitter.instruction("strb w14, [x12, x13]");                                // restore that byte after the destructor returned
    emitter.instruction("add x13, x13, #1");                                    // advance to the next scratch byte
    emitter.instruction("b __rt_json_obj_release_scratch_restore");             // continue restoring the saved prefix
    emitter.label("__rt_json_obj_release_scratch_done");
    abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the preserved scratch length
    emitter.instruction("str x10, [x9]");                                       // restore the outer concat offset after the destructor
    abi::emit_symbol_address(emitter, "x9", "_json_last_error");
    emitter.instruction("ldr x10, [sp, #80]");                                  // reload the preserved JSON error
    emitter.instruction("str x10, [x9]");                                       // restore _json_last_error after the destructor
    abi::emit_symbol_address(emitter, "x9", "_json_active_flags");
    emitter.instruction("ldr x10, [sp, #88]");                                  // reload the preserved JSON flags
    emitter.instruction("str x10, [x9]");                                       // restore _json_active_flags after the destructor
    abi::emit_symbol_address(emitter, "x9", "_json_active_depth");
    emitter.instruction("ldr x10, [sp, #96]");                                  // reload the preserved JSON depth
    emitter.instruction("str x10, [x9]");                                       // restore _json_active_depth before the outer depth exit
    abi::emit_symbol_address(emitter, "x9", "_json_indent_depth");
    emitter.instruction("ldr x10, [sp, #104]");                                 // reload the preserved pretty depth
    emitter.instruction("str x10, [x9]");                                       // restore _json_indent_depth after the destructor
    abi::emit_symbol_address(emitter, "x9", "_json_depth_limit");
    emitter.instruction("ldr x10, [sp, #72]");                                  // reload the preserved depth limit
    emitter.instruction("str x10, [x9]");                                       // restore _json_depth_limit after the destructor
    abi::emit_unlink_call_operand_owner_at_stack(emitter, 208);
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the scratch copy after restoring its bytes
    emitter.instruction("str xzr, [sp, #0]");                                   // clear the scratch-copy owner before releasing it
    emitter.instruction("bl __rt_decref_any");                                  // release the temporary scratch copy
    emitter.label("__rt_json_obj_finalize_depth");
    emitter.instruction("bl __rt_json_depth_exit");                             // decrement _json_active_depth before computing the result slice
    // Return the finished slice and publish the scratch offset for the caller.
    emitter.instruction("add x0, sp, #128");                                    // address of the output-buffer descriptor
    emitter.instruction("bl __rt_strbuf_finish");                               // x1/x2 = encoded object, _concat_off published
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #256");                                    // deallocate the object encoder scratch frame
    emitter.instruction("ret");                                                 // return the encoded object slice in the standard string registers
}

/// x86_64 SysV ABI implementation of `__rt_json_encode_object`.
///
/// Mirrors the ARM64 path but uses rbp-relative stack slots and System V
/// calling conventions. Dispatches to `jsonSerialize()` when the class
/// implements `JsonSerializable`, otherwise walks the public-property table.
///
/// Input:
///   rax = object pointer (SysV first integer argument)
///
/// Output:
///   rax = ptr in concat_buf, rdx = length
///
/// Stack layout (rbp-relative, 240 bytes):
///   [rbp - 8]  = object pointer / scratch-copy owner during the final release
///   [rbp - 16] = emitted property count / saved scratch length and concat offset
///   [rbp - 136] = call-frame receiver / returned-result Mixed owner
///   [rbp - 128..-97] = output-buffer descriptor (start, cursor, end, opening offset)
///   [rbp - 240..-193] = call-frame receiver / returned-result exception-owner record (sp + 0)
///   [rbp - 192..-145] = prefix-copy / scratch-copy exception-owner record (sp + 48)
///   [rbp - 32] = descriptor pointer / prefix length
///   [rbp - 40] = property loop index / _json_last_error
///   [rbp - 48] = property count / _json_active_flags
///   [rbp - 56] = scratch (prop_index)
///   [rbp - 64] = scratch (type_tag) / saved prefix ptr
///   [rbp - 72] = scratch (prop value lo)
///   [rbp - 80] = scratch (prop value hi) / _json_active_depth
///   [rbp - 88] = scratch (prop name_ptr) / _json_indent_depth
///   [rbp - 96] = scratch (prop name_len) / _json_depth_limit
///
/// Called from:
/// - `emit_json_encode_object` when `emitter.target.arch == Arch::X86_64`.
fn emit_json_encode_object_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: json_encode_object ---");
    emitter.label_global("__rt_json_encode_object_body");
    emitter.instruction("push rax");                                            // keep the object across the eval probe
    emitter.instruction("mov rdi, rax");                                        // pass the object
    emitter.instruction("mov rsi, 5");                                          // view 5 is the JSON value
    emitter.instruction("mov rdx, -1");                                         // the view needs no scope
    emitter.instruction("call __rt_eval_object_view");                          // eval() classes are known only to Magician
    emitter.instruction("mov r10, rax");                                        // keep the view
    emitter.instruction("pop rax");                                             // reload the object
    emitter.instruction("test r10, r10");                                       // did an eval class answer?
    emitter.instruction("jz __rt_json_encode_object_compiled_x");               // compiled objects continue below
    emitter.instruction("cmp QWORD PTR [r10], 6");                              // only an unsupported unit enum comes back as an object
    emitter.instruction("jne __rt_json_encode_object_view_x");                  // other views are encoded as they are
    emitter.instruction("cmp QWORD PTR [r10 + 8], rax");                        // is it the enum case itself?
    emitter.instruction("jne __rt_json_encode_object_view_x");                  // another object is an ordinary view
    emitter.instruction("push rax");                                            // keep the object across the release and align the call
    emitter.instruction("mov rax, r10");                                        // pass the view
    emitter.instruction("call __rt_decref_mixed");                              // release the returned enum reference
    emitter.instruction("pop rax");                                             // restore the object
    emitter.instruction("jmp __rt_json_enum_unit_x");                           // report the unsupported unit enum
    emitter.label("__rt_json_encode_object_view_x");
    emitter.instruction("mov rax, r10");                                        // pass the view
    emitter.instruction("jmp __rt_eval_json_value");                            // encode it in place of the object
    emitter.label("__rt_json_encode_object_compiled_x");
    // -- typed containers reach stdClass here: its properties live in a hash, not a descriptor --
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // load the class id
    abi::emit_load_symbol_to_reg(emitter, "r11", "_stdclass_class_id", 0);
    emitter.instruction("cmp r10, r11");                                        // is this a stdClass instance?
    emitter.instruction("jne __rt_json_encode_object_declared_x");              // declared classes walk their descriptor
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // load the property hash
    emitter.instruction("jmp __rt_json_encode_stdclass");                       // encode it as an object
    emitter.label("__rt_json_encode_object_declared_x");
    super::json_encode_enum::emit_dispatch(emitter);

    // Stack layout (rbp-relative, 240 bytes reserved):
    //   [rbp - 8]  = object pointer / scratch-copy owner during the final release
    //   [rbp - 16] = emitted property count / saved scratch length and concat offset
    //   [rbp - 136] = call-frame receiver / returned-result Mixed owner
    //   [rbp - 128..-97] = output-buffer descriptor (start, cursor, end, opening offset)
    //   [rbp - 240..-193] = call-frame receiver / returned-result exception-owner record (sp + 0)
    //   [rbp - 192..-145] = prefix-copy / scratch-copy exception-owner record (sp + 48)
    //   [rbp - 32] = descriptor pointer
    //   [rbp - 40] = property loop index
    //   [rbp - 48] = property count
    //   [rbp - 56] = scratch (prop_index)
    //   [rbp - 64] = scratch (type_tag)
    //   [rbp - 72] = scratch (prop value lo)
    //   [rbp - 80] = scratch (prop value hi)
    //   [rbp - 88] = scratch (prop name_ptr)
    //   [rbp - 96] = scratch (prop name_len)
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the object encoder
    emitter.instruction("sub rsp, 240");                                        // reserve the encoder frame, output descriptor, and two fixed cleanup records
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the object pointer
    emitter.instruction("mov QWORD PTR [rbp - 136], 0");                        // default the receiver/result owner slot to null for ordinary encoding

    // Enter the recursion-depth check.
    emitter.instruction("call __rt_json_depth_enter");                          // increment _json_active_depth and throw on overflow when requested

    // Open the output buffer at the scratch tail.
    emitter.instruction("lea rdi, [rbp - 128]");                                // address of the output-buffer descriptor
    emitter.instruction("call __rt_strbuf_init");                               // open the buffer at the current scratch offset

    // Bounds-check the class id and resolve the JSON descriptor.
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the receiver for descriptor lookup
    emitter.instruction("mov rcx, QWORD PTR [rax]");                            // load class_id from the object header
    abi::emit_load_symbol_to_reg(emitter, "rdi", "_class_gc_desc_count", 0);    // load the total number of registered class descriptors
    emitter.instruction("cmp rcx, rdi");                                        // is the class_id within the descriptor table?
    emitter.instruction("jae __rt_json_obj_open_only_x");                       // an out-of-range class_id falls back to an empty object literal
    abi::emit_symbol_address(emitter, "rdi", "_class_json_desc_ptrs");          // materialize the descriptor pointer table base
    emitter.instruction("mov rdi, QWORD PTR [rdi + rcx*8]");                    // load the descriptor pointer for the current class
    emitter.instruction("mov QWORD PTR [rbp - 32], rdi");                       // save the descriptor pointer for downstream loads

    // Check the JsonSerializable flag.
    emitter.instruction("mov rcx, QWORD PTR [rdi]");                            // load the class JSON descriptor flags word
    emitter.instruction("test rcx, 1");                                         // is JsonSerializable bit set?
    emitter.instruction("je __rt_json_obj_walk_props_x");                       // ordinary classes walk public properties directly
    emitter.instruction("mov rdx, QWORD PTR [rdi + 8]");                        // load the jsonSerialize method symbol from the descriptor
    emitter.instruction("test rdx, rdx");                                       // is the method target populated?
    emitter.instruction("je __rt_json_obj_walk_props_x");                       // missing method targets fall through to the property walker
    emitter.instruction("mov QWORD PTR [rbp - 56], rdx");                       // park the jsonSerialize target across helper calls that clobber rdx
    // The user method's body resets _concat_off and writes scratch at the
    // beginning of concat_buf, which would trash any caller prefix already
    // there. Persist the caller's prefix to heap, run jsonSerialize, then
    // copy the prefix back before re-establishing concat_off and encoding.
    abi::emit_load_symbol_to_reg(emitter, "r10", "_concat_off", 0);             // capture the caller-visible concat-buffer offset before the user method runs
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // save the captured offset (= prefix length) across the user method invocation
    abi::emit_load_symbol_to_reg(emitter, "r10", "_json_last_error", 0);        // capture the outer JSON error state before user code can run nested JSON calls
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // save _json_last_error across jsonSerialize()
    abi::emit_load_symbol_to_reg(emitter, "r10", "_json_active_flags", 0);      // capture the outer JSON flag bitmask before user code can change it
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // save _json_active_flags across jsonSerialize()
    abi::emit_load_symbol_to_reg(emitter, "r10", "_json_active_depth", 0);      // capture the outer JSON depth before user code can reset it
    emitter.instruction("mov QWORD PTR [rbp - 80], r10");                       // save _json_active_depth across jsonSerialize()
    abi::emit_load_symbol_to_reg(emitter, "r10", "_json_indent_depth", 0);      // capture the outer pretty-print depth before user code can reset it
    emitter.instruction("mov QWORD PTR [rbp - 88], r10");                       // save _json_indent_depth across jsonSerialize()
    abi::emit_load_symbol_to_reg(emitter, "r10", "_json_depth_limit", 0);       // capture the outer JSON depth limit before user code can change it
    emitter.instruction("mov QWORD PTR [rbp - 96], r10");                       // save _json_depth_limit across jsonSerialize()
    emitter.instruction("mov QWORD PTR [rbp - 64], 0");                         // default the saved prefix heap pointer to null for empty prefixes
    emitter.instruction("lea r11, [rbp - 64]");                                 // address the prefix owner for exceptions during the serializer call
    abi::emit_link_call_operand_owner_at_stack(emitter, "r11", false, 48);
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // recover the prefix length after saving unrelated JSON state
    emitter.instruction("test r10, r10");                                       // is there any caller-visible prefix to preserve?
    emitter.instruction("jz __rt_json_obj_jsonserialize_invoke_x");             // skip the prefix copy when the prefix is empty
    abi::emit_symbol_address(emitter, "rax", "_concat_buf");                    // materialize the concat-buffer base for the str_persist input
    emitter.instruction("mov rdx, r10");                                        // copy the prefix length into the str_persist length register
    emitter.instruction("call __rt_str_persist");                               // duplicate the caller prefix into a heap-owned buffer
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // remember the heap-owned prefix pointer for the post-call restore
    emitter.label("__rt_json_obj_jsonserialize_invoke_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // load the receiver before acquiring the call-frame owner
    emitter.instruction("call __rt_incref");                                    // keep the receiver alive even when jsonSerialize drops its last external reference
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the receiver after the incref helper
    emitter.instruction("mov QWORD PTR [rbp - 136], rax");                      // publish the call-frame receiver owner for exceptional cleanup
    emitter.instruction("lea r11, [rbp - 136]");                                // address the call-frame owner record
    abi::emit_link_call_operand_owner_at_stack(emitter, "r11", false, 0);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // restore the receiver object pointer as the SysV $this argument
    emitter.instruction("mov rdx, QWORD PTR [rbp - 56]");                       // reload the saved jsonSerialize method target
    emitter.instruction("call rdx");                                            // invoke jsonSerialize on the receiver and capture the boxed result
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // park the boxed mixed return value across the receiver release
    emitter.instruction("mov rax, QWORD PTR [rbp - 136]");                      // load the call-frame receiver after the returned box acquired its own reference
    emitter.instruction("mov r11, QWORD PTR [rbp - 72]");                       // load the returned box before transferring its guard
    emitter.instruction("mov QWORD PTR [rbp - 136], r11");                      // transfer the guard to the result before a receiver destructor can throw
    emitter.instruction("call __rt_decref_any");                                // balance the call-frame retain while the result and prefix stay guarded
    // Copy the heap-owned prefix back into concat_buf[0..prefix_len].
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload the saved prefix length
    emitter.instruction("test r10, r10");                                       // anything to restore?
    emitter.instruction("jz __rt_json_obj_jsonserialize_after_restore_x");      // skip restore for empty prefixes
    emitter.instruction("mov r11, QWORD PTR [rbp - 64]");                       // reload the heap-owned prefix pointer
    emitter.instruction("test r11, r11");                                       // defensive null guard for the heap-owned prefix pointer
    emitter.instruction("jz __rt_json_obj_jsonserialize_after_restore_x");      // skip restore when no heap copy was made
    abi::emit_symbol_address(emitter, "r9", "_concat_buf");                     // materialize the concat-buffer base for the prefix restore loop
    emitter.instruction("xor rcx, rcx");                                        // initialize the prefix copy index
    emitter.label("__rt_json_obj_prefix_restore_x");
    emitter.instruction("cmp rcx, r10");                                        // have we copied every prefix byte back?
    emitter.instruction("jae __rt_json_obj_jsonserialize_after_restore_x");     // exit once the entire prefix is restored
    emitter.instruction("mov dl, BYTE PTR [r11 + rcx]");                        // load the next prefix byte from the heap-owned copy
    emitter.instruction("mov BYTE PTR [r9 + rcx], dl");                         // restore the byte into concat_buf at the original offset
    emitter.instruction("add rcx, 1");                                          // advance the prefix copy index
    emitter.instruction("jmp __rt_json_obj_prefix_restore_x");                  // continue the prefix restore loop
    emitter.label("__rt_json_obj_jsonserialize_after_restore_x");
    abi::emit_unlink_call_operand_owner_at_stack(emitter, 48);
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // load the owned prefix copy after its bytes have been restored
    emitter.instruction("mov QWORD PTR [rbp - 64], 0");                         // clear the prefix owner before releasing it
    emitter.instruction("call __rt_decref_any");                                // release the temporary string copy, including the null-prefix case
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload the saved pre-call concat-buffer offset
    abi::emit_store_reg_to_symbol(emitter, "r10", "_concat_off", 0);            // restore the concat-buffer offset so encode_mixed appends at our intended slot
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the outer JSON error state after user code returns
    abi::emit_store_reg_to_symbol(emitter, "r10", "_json_last_error", 0);       // restore _json_last_error before encoding the serialized value
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // reload the outer JSON flag bitmask after user code returns
    abi::emit_store_reg_to_symbol(emitter, "r10", "_json_active_flags", 0);     // restore _json_active_flags before encoding the serialized value
    emitter.instruction("mov r10, QWORD PTR [rbp - 80]");                       // reload the outer JSON depth after user code returns
    abi::emit_store_reg_to_symbol(emitter, "r10", "_json_active_depth", 0);     // restore _json_active_depth before recursive JSON encoding resumes
    emitter.instruction("mov r10, QWORD PTR [rbp - 88]");                       // reload the outer pretty-print depth after user code returns
    abi::emit_store_reg_to_symbol(emitter, "r10", "_json_indent_depth", 0);     // restore _json_indent_depth before recursive JSON encoding resumes
    emitter.instruction("mov r10, QWORD PTR [rbp - 96]");                       // reload the outer JSON depth limit after user code returns
    abi::emit_store_reg_to_symbol(emitter, "r10", "_json_depth_limit", 0);      // restore _json_depth_limit before recursive JSON encoding resumes
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // restore the boxed mixed return value before encoding it
    // -- walk public properties once on a serializer self return --
    // php-src encodes a self-returned receiver by walking its public properties
    // rather than recursing into jsonSerialize again, and this holds for every
    // class, not only enums. A call-frame retain keeps the receiver alive until
    // the returned box acquires its own reference; after that retain is balanced,
    // the box owns the receiver through the property walk and any final destructor.
    emitter.instruction("test rax, rax");                                       // null returns retain the ordinary mixed encoder
    emitter.instruction("je __rt_json_obj_jsonserialize_mixed_x");              // skip object inspection for a null result
    emitter.instruction("cmp QWORD PTR [rax], 6");                              // only object results can be the receiver
    emitter.instruction("jne __rt_json_obj_jsonserialize_mixed_x");             // other values retain recursive encoding
    emitter.instruction("mov rcx, QWORD PTR [rax + 8]");                        // load the returned object identity
    emitter.instruction("cmp rcx, QWORD PTR [rbp - 8]");                        // compare against the original receiver identity
    emitter.instruction("jne __rt_json_obj_jsonserialize_mixed_x");             // distinct objects retain recursive encoding
    emitter.instruction("mov QWORD PTR [rbp - 136], rax");                      // keep the already-guarded result box alive until the property walk completes
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the receiver kept alive by the saved result box
    emitter.instruction("mov rcx, QWORD PTR [rax]");                            // recover its class id
    abi::emit_symbol_address(emitter, "rdi", "_class_json_desc_ptrs");
    emitter.instruction("mov rdi, QWORD PTR [rdi + rcx*8]");                    // recover the descriptor overwritten by prefix storage
    emitter.instruction("mov QWORD PTR [rbp - 32], rdi");                       // restore the descriptor for the property walker
    emitter.instruction("jmp __rt_json_obj_walk_props_x");                      // walk the receiver without invoking the serializer again
    emitter.label("__rt_json_obj_jsonserialize_mixed_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // reload a non-self result for ordinary recursive encoding
    emitter.instruction("call __rt_json_encode_mixed");                         // encode the boxed mixed return value as JSON
    // Save the (rax, rdx) result across __rt_json_depth_exit.
    emitter.instruction("mov QWORD PTR [rbp - 120], rax");                      // checkpoint the encoded result pointer
    emitter.instruction("mov QWORD PTR [rbp - 32], rdx");                       // checkpoint the encoded result length
    abi::emit_unlink_call_operand_owner_at_stack(emitter, 0);
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // recover the owned serializer result after encoding
    emitter.instruction("mov QWORD PTR [rbp - 136], 0");                        // clear the result owner before its normal release
    emitter.instruction("call __rt_decref_mixed");                              // release the temporary projection and its nested values
    emitter.instruction("call __rt_json_depth_exit");                           // balance object entry after recursive result encoding
    emitter.instruction("mov rax, QWORD PTR [rbp - 120]");                      // restore the encoded result pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // restore the encoded result length
    emitter.instruction("mov rsp, rbp");                                        // unwind the encoder scratch frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the encoded result produced by mixed encoding

    emitter.label("__rt_json_obj_open_only_x");
    emitter.instruction("lea rdi, [rbp - 128]");                                // address of the output-buffer descriptor
    emitter.instruction("mov esi, 2");                                          // room for the empty object literal
    emitter.instruction("call __rt_json_buf_ensure");                           // r11 = cursor with headroom reserved
    emitter.instruction("mov BYTE PTR [r11], 123");                             // emit the opening brace for the empty object literal
    emitter.instruction("add r11, 1");                                          // advance past the opening brace
    emitter.instruction("mov BYTE PTR [r11], 125");                             // emit the closing brace for the empty object literal
    emitter.instruction("add r11, 1");                                          // advance past the closing brace
    emitter.instruction("jmp __rt_json_obj_finalize_x");                        // jump to the shared finalization tail

    emitter.label("__rt_json_obj_walk_props_x");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // reload the descriptor pointer
    emitter.instruction("mov rcx, QWORD PTR [rdi + 16]");                       // load the public property count
    emitter.instruction("mov QWORD PTR [rbp - 48], rcx");                       // save the public property count for the loop guard

    emitter.instruction("lea rdi, [rbp - 128]");                                // address of the output-buffer descriptor
    emitter.instruction("mov esi, 1");                                          // room for the opening brace
    emitter.instruction("call __rt_json_buf_ensure");                           // r11 = cursor with headroom reserved
    emitter.instruction("mov BYTE PTR [r11], 123");                             // emit the opening brace before the first property
    emitter.instruction("add r11, 1");                                          // advance past the opening brace
    emitter.instruction("mov QWORD PTR [rbp - 120], r11");                      // save the running write pointer after the opening brace
    emitter.instruction("call __rt_json_pretty_push");                          // enter one pretty-print indentation level after the object opens
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // initialize the property loop index to zero
    emitter.instruction("mov QWORD PTR [rbp - 16], 0");                         // count properties that actually produce JSON entries

    emitter.label("__rt_json_obj_loop_x");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 40]");                       // reload the current property loop index
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // reload the total public property count
    emitter.instruction("cmp rcx, rdx");                                        // are there more properties to encode?
    emitter.instruction("jae __rt_json_obj_close_x");                           // emit the closing brace once every property is encoded

    // Compute descriptor entry address: descriptor + 24 + index * 32
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // reload the descriptor pointer for the current iteration
    emitter.instruction("add rdi, 24");                                         // skip the leading flags / jsonSerialize / count words
    emitter.instruction("mov rax, rcx");                                        // copy the loop index for the byte-offset computation
    emitter.instruction("shl rax, 5");                                          // multiply the index by 32 (entry stride)
    emitter.instruction("add rdi, rax");                                        // advance to the requested property descriptor entry

    // Save name_ptr / name_len / prop_index / type_tag in scratch slots.
    emitter.instruction("mov rsi, QWORD PTR [rdi]");                            // load the property name pointer
    emitter.instruction("mov rdx, QWORD PTR [rdi + 8]");                        // load the property name length
    emitter.instruction("mov r8, QWORD PTR [rdi + 16]");                        // load the property runtime slot index
    emitter.instruction("mov r9, QWORD PTR [rdi + 24]");                        // load the property compile-time type tag
    emitter.instruction("mov QWORD PTR [rbp - 88], rsi");                       // save the property name pointer for the key copy loop
    emitter.instruction("mov QWORD PTR [rbp - 96], rdx");                       // save the property name length for the key copy loop
    emitter.instruction("mov QWORD PTR [rbp - 56], r8");                        // save the property slot index for value loading
    emitter.instruction("mov QWORD PTR [rbp - 64], r9");                        // save the property type tag for runtime dispatch
    property_presence::emit_skip_uninitialized(emitter);

    // Reserve room for the separator, the indentation, and the key punctuation.
    emitter.instruction("lea rdi, [rbp - 128]");                                // address of the output-buffer descriptor
    emitter.instruction("mov esi, 1");                                          // room for the comma separator
    emitter.instruction("call __rt_json_buf_ensure");                           // grow first: every punctuation byte of this key prefix fits after it

    // Comma separator before all but the first property.
    emitter.instruction("cmp QWORD PTR [rbp - 16], 0");                         // is this the first property entry?
    emitter.instruction("je __rt_json_obj_key_x");                              // skip the comma before the first property
    emitter.instruction("mov r11, QWORD PTR [rbp - 120]");                      // reload the running write pointer
    emitter.instruction("mov BYTE PTR [r11], 44");                              // emit the comma separator between properties
    emitter.instruction("add r11, 1");                                          // advance past the comma
    emitter.instruction("mov QWORD PTR [rbp - 120], r11");                      // save the running write pointer after the comma

    emitter.label("__rt_json_obj_key_x");
    emitter.instruction("mov r11, QWORD PTR [rbp - 120]");                      // reload the running write pointer for the key prefix
    emitter.instruction("call __rt_json_pretty_line");                          // append newline and indentation for this property when pretty-printing
    emitter.instruction("mov QWORD PTR [rbp - 120], r11");                      // save the write pointer after any pretty indentation
    emitter.instruction("mov BYTE PTR [r11], 34");                              // emit the opening quote for the property name
    emitter.instruction("add r11, 1");                                          // advance past the opening quote
    emitter.instruction("mov QWORD PTR [rbp - 120], r11");                      // record the cursor past the opening quote
    emitter.instruction("mov rsi, QWORD PTR [rbp - 88]");                       // reload the property name pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 96]");                       // reload the property name length
    emitter.instruction("lea rdi, [rbp - 128]");                                // address of the output-buffer descriptor
    emitter.instruction("call __rt_json_buf_append");                           // copy the name to the cursor, growing first; r11 = advanced cursor
    emitter.instruction("mov BYTE PTR [r11], 34");                              // emit the closing quote for the property name
    emitter.instruction("add r11, 1");                                          // advance past the closing quote
    emitter.instruction("mov BYTE PTR [r11], 58");                              // emit the colon separating key and value
    emitter.instruction("add r11, 1");                                          // advance past the colon
    emitter.instruction("call __rt_json_pretty_colon_space");                   // append the pretty-print key/value space when requested
    emitter.instruction("mov QWORD PTR [rbp - 120], r11");                      // save the running write pointer after the key prefix

    // Sync concat_off so nested encoders do not format over the existing prefix.
    emitter.instruction("lea rdi, [rbp - 128]");                                // address of the output-buffer descriptor
    emitter.instruction("call __rt_strbuf_sync");                               // publish the scratch offset for nested value encoders

    // Load property value from the object instance (slot offset = 8 + prop_index * 16).
    emitter.instruction("mov r8, QWORD PTR [rbp - 56]");                        // reload the property runtime slot index
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the receiver object pointer
    emitter.instruction("mov rcx, r8");                                         // copy the slot index for the offset computation
    emitter.instruction("shl rcx, 4");                                          // multiply by 16 (slot stride)
    emitter.instruction("add rcx, 8");                                          // skip the leading class_id field at offset 0
    emitter.instruction("add rax, rcx");                                        // resolve the absolute address of the property slot
    emitter.instruction("mov r9, QWORD PTR [rbp - 64]");                        // recover the payload tag and reference-storage flag
    emitter.instruction(&format!("test r9, {JSON_REFERENCE_PROPERTY_FLAG}"));   // distinguish indirect reference storage from ordinary payload words
    emitter.instruction("jz __rt_json_obj_direct_payload_x");                   // ordinary properties already address their payload
    emitter.instruction("mov rax, QWORD PTR [rax]");                            // follow the reference cell without acquiring another owner
    emitter.instruction("mov rcx, QWORD PTR [rax]");                            // provide the low word for canonical scalar payload resolution
    crate::codegen_support::runtime::reference_cells::resolve_scalar_property(
        emitter, "rax", "r9", "rcx", "__rt_json_obj_scalar_x",
    );
    emitter.label("__rt_json_obj_direct_payload_x");
    emitter.instruction("and r9, 255");                                         // leave the concrete PHP tag for value encoding
    emitter.instruction("mov QWORD PTR [rbp - 64], r9");                        // preserve the resolved tag across nested encoding
    emitter.instruction("mov rdx, QWORD PTR [rax]");                            // load the property low payload word
    emitter.instruction("mov rsi, QWORD PTR [rax + 8]");                        // load the property high payload word
    emitter.instruction("mov QWORD PTR [rbp - 72], rdx");                       // save the property low payload across the encoder dispatch
    emitter.instruction("mov QWORD PTR [rbp - 80], rsi");                       // save the property high payload across the encoder dispatch

    // Dispatch on the property type tag.
    emitter.instruction("mov r9, QWORD PTR [rbp - 64]");                        // reload the saved property type tag
    emit_resolve_tagged_scalar_property_tag(emitter, "r9", "rsi");
    emitter.instruction("cmp r9, 0");                                           // tag 0 = integer
    emitter.instruction("je __rt_json_obj_val_int_x");                          // branch on the current JSON object encoder condition
    emitter.instruction("cmp r9, 1");                                           // tag 1 = string
    emitter.instruction("je __rt_json_obj_val_str_x");                          // branch on the current JSON object encoder condition
    emitter.instruction("cmp r9, 2");                                           // tag 2 = float
    emitter.instruction("je __rt_json_obj_val_float_x");                        // branch on the current JSON object encoder condition
    emitter.instruction("cmp r9, 3");                                           // tag 3 = bool
    emitter.instruction("je __rt_json_obj_val_bool_x");                         // branch on the current JSON object encoder condition
    emitter.instruction("cmp r9, 4");                                           // tag 4 = indexed array
    emitter.instruction("je __rt_json_obj_val_array_x");                        // branch on the current JSON object encoder condition
    emitter.instruction("cmp r9, 5");                                           // tag 5 = associative array
    emitter.instruction("je __rt_json_obj_val_assoc_x");                        // branch on the current JSON object encoder condition
    emitter.instruction("cmp r9, 6");                                           // tag 6 = nested object
    emitter.instruction("je __rt_json_obj_val_object_x");                       // branch on the current JSON object encoder condition
    emitter.instruction("cmp r9, 7");                                           // tag 7 = boxed mixed
    emitter.instruction("je __rt_json_obj_val_mixed_x");                        // branch on the current JSON object encoder condition
    emitter.instruction("jmp __rt_json_obj_val_null_x");                        // every other tag falls back to JSON null

    emitter.label("__rt_json_obj_val_int_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // load the integer payload
    emitter.instruction("call __rt_itoa");                                      // format the integer as a decimal string
    emitter.instruction("jmp __rt_json_obj_val_copy_x");                        // continue in the JSON object encoder control path

    emitter.label("__rt_json_obj_val_str_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // load the string pointer payload
    emitter.instruction("mov rdx, QWORD PTR [rbp - 80]");                       // load the string length payload
    emitter.instruction("call __rt_json_encode_str");                           // encode the string as a quoted JSON string
    emitter.instruction("jmp __rt_json_obj_val_copy_x");                        // continue in the JSON object encoder control path

    emitter.label("__rt_json_obj_val_float_x");
    emitter.instruction("mov r10, QWORD PTR [rbp - 72]");                       // load the float bit pattern payload
    emitter.instruction("movq xmm0, r10");                                      // move the float bits into the FP argument register
    emitter.instruction("call __rt_json_encode_float");                         // encode the float, rejecting Inf/NaN per JSON semantics
    emitter.instruction("jmp __rt_json_obj_val_copy_x");                        // continue in the JSON object encoder control path

    emitter.label("__rt_json_obj_val_bool_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // load the bool payload
    emitter.instruction("call __rt_json_encode_bool");                          // encode the bool as the true/false literal
    emitter.instruction("jmp __rt_json_obj_val_copy_x");                        // continue in the JSON object encoder control path

    emitter.label("__rt_json_obj_val_array_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // load the indexed-array pointer payload
    emitter.instruction("call __rt_json_encode_array_dynamic");                 // encode the array via the dynamic array helper
    emitter.instruction("jmp __rt_json_obj_val_copy_x");                        // continue in the JSON object encoder control path

    emitter.label("__rt_json_obj_val_assoc_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // load the associative-array pointer payload
    emitter.instruction("call __rt_json_encode_assoc");                         // encode the hash table as a JSON object
    emitter.instruction("jmp __rt_json_obj_val_copy_x");                        // continue in the JSON object encoder control path

    emitter.label("__rt_json_obj_val_object_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // load the nested object pointer payload
    emitter.instruction("call __rt_json_encode_object");                        // recursively encode the nested object
    emitter.instruction("jmp __rt_json_obj_val_copy_x");                        // continue in the JSON object encoder control path

    emitter.label("__rt_json_obj_val_mixed_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // load the boxed mixed pointer payload
    emitter.instruction("call __rt_json_encode_mixed");                         // encode the boxed mixed payload recursively
    emitter.instruction("jmp __rt_json_obj_val_copy_x");                        // continue in the JSON object encoder control path

    emitter.label("__rt_json_obj_val_null_x");
    emitter.instruction("call __rt_json_encode_null");                          // encode unsupported tags as the JSON null literal

    emitter.label("__rt_json_obj_val_copy_x");
    emitter.instruction("mov rsi, rax");                                        // pass the encoded value pointer to the append helper (rdx = length)
    emitter.instruction("lea rdi, [rbp - 128]");                                // address of the output-buffer descriptor
    emitter.instruction("call __rt_json_buf_append");                           // copy the encoded value to the cursor, growing first, and release a transient child buffer

    emitter.instruction("add QWORD PTR [rbp - 16], 1");                         // count the completed key and value
    emitter.label("__rt_json_obj_next_property_x");
    // Advance the loop index and continue.
    emitter.instruction("mov rcx, QWORD PTR [rbp - 40]");                       // reload the property loop index
    emitter.instruction("add rcx, 1");                                          // advance to the next property entry
    emitter.instruction("mov QWORD PTR [rbp - 40], rcx");                       // save the updated loop index
    emitter.instruction("jmp __rt_json_obj_loop_x");                            // continue with the next property entry

    emitter.label("__rt_json_obj_close_x");
    emitter.instruction("lea rdi, [rbp - 128]");                                // address of the output-buffer descriptor
    emitter.instruction("mov esi, 1");                                          // room for the closing brace
    emitter.instruction("call __rt_json_buf_ensure");                           // r11 = cursor with headroom for the closing line
    emitter.instruction("call __rt_json_pretty_pop");                           // leave the object indentation level before closing it
    emitter.instruction("cmp QWORD PTR [rbp - 16], 0");                         // did the object contain any public properties?
    emitter.instruction("je __rt_json_obj_close_emit_x");                       // empty objects stay compact even under JSON_PRETTY_PRINT
    emitter.instruction("call __rt_json_pretty_line");                          // append the closing-line indentation for non-empty pretty objects
    emitter.label("__rt_json_obj_close_emit_x");
    emitter.instruction("mov BYTE PTR [r11], 125");                             // emit the closing brace after the last property
    emitter.instruction("add r11, 1");                                          // advance past the closing brace

    emitter.label("__rt_json_obj_finalize_x");
    emitter.instruction("mov QWORD PTR [rbp - 120], r11");                      // checkpoint the write pointer across the depth-exit helper call
    emitter.instruction("mov rax, QWORD PTR [rbp - 136]");                      // load the self-return box saved for post-walk release
    emitter.instruction("test rax, rax");                                       // check whether this walk retained a self-return box
    emitter.instruction("je __rt_json_obj_finalize_depth_x");                   // ordinary walks have no self-return box to release
    // -- preserve scratch and JSON state across a self-return destructor --
    emitter.instruction("lea rdi, [rbp - 128]");                                // address the output descriptor before publishing its final cursor
    emitter.instruction("call __rt_strbuf_sync");                               // publish the final scratch offset before preserving its bytes
    abi::emit_load_symbol_to_reg(emitter, "r10", "_concat_off", 0);             // load the scratch length a nested destructor could overwrite
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // save the scratch length and eventual concat offset
    abi::emit_load_symbol_to_reg(emitter, "r10", "_json_last_error", 0);        // capture the current JSON error before the destructor runs
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // save _json_last_error across the self-return release
    abi::emit_load_symbol_to_reg(emitter, "r10", "_json_active_flags", 0);      // capture the current JSON flags before the destructor runs
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // save _json_active_flags across the self-return release
    abi::emit_load_symbol_to_reg(emitter, "r10", "_json_active_depth", 0);      // capture the current depth before the destructor runs
    emitter.instruction("mov QWORD PTR [rbp - 80], r10");                       // save _json_active_depth across the self-return release
    abi::emit_load_symbol_to_reg(emitter, "r10", "_json_indent_depth", 0);      // capture the current pretty depth before the destructor runs
    emitter.instruction("mov QWORD PTR [rbp - 88], r10");                       // save _json_indent_depth across the self-return release
    abi::emit_load_symbol_to_reg(emitter, "r10", "_json_depth_limit", 0);       // capture the current depth limit before the destructor runs
    emitter.instruction("mov QWORD PTR [rbp - 96], r10");                       // save _json_depth_limit across the self-return release
    abi::emit_symbol_address(emitter, "rax", "_concat_buf");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // pass the exact scratch length to the persistence helper
    emitter.instruction("call __rt_str_persist");                               // copy every scratch byte a nested destructor could overwrite
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the scratch copy in its owner slot
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the returned copy length for the restore loop
    emitter.instruction("lea r11, [rbp - 8]");                                  // address the scratch-copy owner slot for exceptional cleanup
    abi::emit_link_call_operand_owner_at_stack(emitter, "r11", false, 48);
    abi::emit_unlink_call_operand_owner_at_stack(emitter, 0);
    emitter.instruction("mov rax, QWORD PTR [rbp - 136]");                      // reload the self-return box after detaching its guard
    emitter.instruction("mov QWORD PTR [rbp - 136], 0");                        // clear the owner before a destructor can reenter cleanup
    emitter.instruction("call __rt_decref_mixed");                              // release the self-return box after its receiver was encoded
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the scratch-copy length for restoration
    emitter.instruction("test r10, r10");                                       // check whether any scratch bytes need restoration
    emitter.instruction("je __rt_json_obj_release_scratch_done_x");             // skip the copy loop for an empty scratch prefix
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the owned scratch copy
    abi::emit_symbol_address(emitter, "r9", "_concat_buf");
    emitter.instruction("xor ecx, ecx");                                        // initialize the scratch restore index
    emitter.label("__rt_json_obj_release_scratch_restore_x");
    emitter.instruction("cmp rcx, r10");                                        // have we restored every saved scratch byte?
    emitter.instruction("jae __rt_json_obj_release_scratch_done_x");            // leave the loop once the scratch prefix is restored
    emitter.instruction("mov dl, BYTE PTR [r11 + rcx]");                        // load one saved scratch byte
    emitter.instruction("mov BYTE PTR [r9 + rcx], dl");                         // restore that byte after the destructor returned
    emitter.instruction("add rcx, 1");                                          // advance to the next scratch byte
    emitter.instruction("jmp __rt_json_obj_release_scratch_restore_x");         // continue restoring the saved prefix
    emitter.label("__rt_json_obj_release_scratch_done_x");
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the preserved scratch length
    abi::emit_store_reg_to_symbol(emitter, "r10", "_concat_off", 0);            // restore the outer concat offset after the destructor
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the preserved JSON error
    abi::emit_store_reg_to_symbol(emitter, "r10", "_json_last_error", 0);       // restore _json_last_error after the destructor
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // reload the preserved JSON flags
    abi::emit_store_reg_to_symbol(emitter, "r10", "_json_active_flags", 0);     // restore _json_active_flags after the destructor
    emitter.instruction("mov r10, QWORD PTR [rbp - 80]");                       // reload the preserved JSON depth
    abi::emit_store_reg_to_symbol(emitter, "r10", "_json_active_depth", 0);     // restore _json_active_depth before the outer depth exit
    emitter.instruction("mov r10, QWORD PTR [rbp - 88]");                       // reload the preserved pretty depth
    abi::emit_store_reg_to_symbol(emitter, "r10", "_json_indent_depth", 0);     // restore _json_indent_depth after the destructor
    emitter.instruction("mov r10, QWORD PTR [rbp - 96]");                       // reload the preserved depth limit
    abi::emit_store_reg_to_symbol(emitter, "r10", "_json_depth_limit", 0);      // restore _json_depth_limit after the destructor
    abi::emit_unlink_call_operand_owner_at_stack(emitter, 48);
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the scratch copy after restoring its bytes
    emitter.instruction("mov QWORD PTR [rbp - 8], 0");                          // clear the scratch-copy owner before releasing it
    emitter.instruction("call __rt_decref_any");                                // release the temporary scratch copy
    emitter.label("__rt_json_obj_finalize_depth_x");
    emitter.instruction("call __rt_json_depth_exit");                           // decrement _json_active_depth before computing the result slice
    emitter.instruction("lea rdi, [rbp - 128]");                                // address of the output-buffer descriptor
    emitter.instruction("call __rt_strbuf_finish");                             // rax/rdx = encoded object, _concat_off published
    emitter.instruction("mov rsp, rbp");                                        // unwind the encoder scratch frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the encoded object slice in the standard string registers
}
