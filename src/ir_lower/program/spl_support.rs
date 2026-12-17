//! Purpose:
//! Supported builtin SPL method inventory and intrinsic wrapper selection.
//!
//! Called from:
//! - `crate::ir_lower::program`.
//!
//! Key details:
//! - Keeps program metadata deterministic and EIR lowering behavior unchanged.

use super::*;

/// Returns true for builtin SPL methods intentionally lowered into EIR today.
pub(super) fn is_supported_builtin_spl_method(class_name: &str, method_key: &str) -> bool {
    match class_name {
        // `__toString()` and `getTraceAsString()` have real bodies that call the
        // `throwable_string_prelude` renderers; emitting them fills the vtable slots.
        //
        // `__clone()` throws php's uncloneable-object `Error`, and `__wakeup()` of a program whose
        // `$message` slot is a boxed `mixed` resets a wrongly typed unserialized message.
        "Error" | "Exception" => {
            matches!(
                method_key,
                "__construct" | "__tostring" | "gettraceasstring" | "__clone"
            ) || (method_key == "__wakeup"
                && crate::codegen_support::throwable_layout::message_slot_is_boxed())
        }
        // Every reflector family root carries php's uncloneable-object guard.
        "ReflectionAttribute" | "ReflectionClass" | "ReflectionFunctionAbstract"
        | "ReflectionProperty" | "ReflectionParameter" | "ReflectionType"
        | "ReflectionClassConstant"
            if method_key == "__clone" =>
        {
            true
        }
        "SplFileInfo" => matches!(
            method_key,
            "__construct"
                | "__tostring"
                | "getpath"
                | "getfilename"
                | "getextension"
                | "getbasename"
                | "getpathname"
                | "getperms"
                | "getinode"
                | "getsize"
                | "getowner"
                | "getgroup"
                | "getatime"
                | "getmtime"
                | "getctime"
                | "gettype"
                | "iswritable"
                | "iswriteable"
                | "isreadable"
                | "isexecutable"
                | "isfile"
                | "isdir"
                | "islink"
                | "getlinktarget"
                | "getrealpath"
                | "getfileinfo"
                | "getpathinfo"
                | "setinfoclass"
                | "openfile"
                | "setfileclass"
        ),
        "SplFileObject" => matches!(
            method_key,
            "__construct"
                | "current"
                | "key"
                | "next"
                | "rewind"
                | "valid"
                | "seek"
                | "haschildren"
                | "getchildren"
                | "eof"
                | "fgets"
                | "getcurrentline"
                | "fgetc"
                | "fread"
                | "fwrite"
                | "ftruncate"
                | "ftell"
                | "fseek"
                | "getflags"
                | "setflags"
                | "getmaxlinelen"
                | "setmaxlinelen"
                | "setcsvcontrol"
                | "getcsvcontrol"
                | "fgetcsv"
                | "fputcsv"
        ),
        "SplTempFileObject" => matches!(
            method_key,
            "__construct"
                | "eof"
                | "fgetc"
                | "fflush"
                | "fgets"
                | "fread"
                | "fwrite"
                | "fstat"
                | "ftell"
                | "fseek"
                | "ftruncate"
                | "rewind"
                | "__elephcspilltofile"
        ),
        "DirectoryIterator" => matches!(
            method_key,
            "__construct"
                | "current"
                | "key"
                | "next"
                | "rewind"
                | "seek"
                | "valid"
                | "isdot"
                | "__tostring"
                | "__elephcrefreshpath"
        ),
        "FilesystemIterator" => matches!(
            method_key,
            "__construct" | "current" | "key" | "getflags" | "setflags"
        ),
        "GlobIterator" => matches!(method_key, "__construct" | "count" | "setflags"),
        // `getSubPath` has a body in the checker's declaration; leaving it out of this list
        // left its vtable slot null, and Symfony Finder's `RecursiveDirectoryIterator::current()`
        // -- every `lint:twig`, `cache:warmup` -- jumped to address 0.
        "RecursiveDirectoryIterator" => matches!(
            method_key,
            "__construct" | "haschildren" | "getchildren" | "getsubpath" | "getsubpathname"
        ),
        "RecursiveCachingIterator" => matches!(
            method_key,
            "__construct" | "haschildren" | "getchildren" | "__elephcassumerecursiveiterator"
        ),
        "EmptyIterator" => matches!(method_key, "current" | "key" | "next" | "rewind" | "valid"),
        "ArrayIterator" => matches!(
            method_key,
            "__construct"
                | "__elephcfollow"
                | "__elephc_offset_index"
                | "__elephc_fetch_for_write"
                | "__elephc_values_ref"
                | "__elephc_key_at"
                | "__elephc_source"
                | "current"
                | "key"
                | "next"
                | "rewind"
                | "valid"
                | "seek"
                | "count"
                | "offsetexists"
                | "offsetget"
                | "offsetset"
                | "offsetunset"
                | "append"
                | "getarraycopy"
                | "getflags"
                | "setflags"
                | "__serialize"
                | "__unserialize"
        ),
        "ArrayObject" => matches!(
            method_key,
            "__construct"
                | "__elephc_offset_index"
                | "__elephc_fetch_for_write"
                | "__elephc_storage_ref"
                | "getiterator"
                | "count"
                | "offsetexists"
                | "offsetget"
                | "offsetset"
                | "offsetunset"
                | "append"
                | "getarraycopy"
                | "exchangearray"
                | "getflags"
                | "setflags"
                | "__serialize"
                | "__unserialize"
        ),
        "SplFixedArray" => matches!(
            method_key,
            "__construct"
                | "__wakeup"
                | "__serialize"
                | "__unserialize"
                | "count"
                | "getiterator"
                | "toarray"
                | "getsize"
                | "setsize"
                | "offsetexists"
                | "offsetget"
                | "offsetset"
                | "offsetunset"
                | "jsonserialize"
        ),
        "InternalIterator" => matches!(
            method_key,
            "__construct" | "current" | "key" | "next" | "rewind" | "valid"
        ),
        "SplDoublyLinkedList" | "SplStack" | "SplQueue" => matches!(
            method_key,
            "add"
                | "pop"
                | "shift"
                | "push"
                | "unshift"
                | "top"
                | "bottom"
                | "count"
                | "isempty"
                | "setiteratormode"
                | "getiteratormode"
                | "offsetexists"
                | "offsetget"
                | "offsetset"
                | "offsetunset"
                | "rewind"
                | "current"
                | "key"
                | "prev"
                | "next"
                | "valid"
                | "serialize"
                | "unserialize"
                | "__serialize"
                | "__unserialize"
                | "__debuginfo"
                | "enqueue"
                | "dequeue"
        ),
        "SplHeap" => matches!(
            method_key,
            "__construct"
                | "insert"
                | "extract"
                | "top"
                | "count"
                | "isempty"
                | "rewind"
                | "current"
                | "key"
                | "next"
                | "valid"
                | "recoverfromcorruption"
                | "iscorrupted"
                | "__debuginfo"
                | "compare"
                | "__elephcbestindex"
                | "__elephcremoveat"
                | "__serialize"
                | "__unserialize"
        ),
        "SplMaxHeap" | "SplMinHeap" => matches!(method_key, "compare"),
        "SplPriorityQueue" => matches!(
            method_key,
            "__construct"
                | "compare"
                | "insert"
                | "setextractflags"
                | "getextractflags"
                | "extract"
                | "top"
                | "count"
                | "isempty"
                | "rewind"
                | "current"
                | "key"
                | "next"
                | "valid"
                | "recoverfromcorruption"
                | "iscorrupted"
                | "__debuginfo"
                | "__elephcbestindex"
                | "__elephcoutputat"
                | "__elephcremoveat"
                | "__serialize"
                | "__unserialize"
        ),
        "SplObjectStorage" | "WeakMap" => matches!(
            method_key,
            "__construct"
                | "attach"
                | "detach"
                | "contains"
                | "addall"
                | "removeall"
                | "removeallexcept"
                | "getinfo"
                | "setinfo"
                | "count"
                | "rewind"
                | "valid"
                | "key"
                | "current"
                | "next"
                | "seek"
                | "offsetexists"
                | "offsetget"
                | "offsetset"
                | "offsetunset"
                | "gethash"
                | "serialize"
                | "unserialize"
                | "__serialize"
                | "__unserialize"
                | "__debuginfo"
                | "__elephcindexof"
        ),
        "Phar" | "PharData" => matches!(
            method_key,
            "__construct"
                | "offsetexists"
                | "offsetget"
                | "offsetset"
                | "offsetunset"
                | "addfromstring"
                | "__tostring"
                | "getpath"
                | "getpathname"
                | "getfilename"
                | "setmetadata"
                | "getmetadata"
                | "hasmetadata"
                | "delmetadata"
                | "setstub"
                | "getstub"
                | "rewind"
                | "next"
                | "valid"
                | "key"
                | "current"
                | "count"
                | "compressfiles"
                | "decompressfiles"
                | "compress"
                | "decompress"
                | "setsignaturealgorithm"
                | "getsignature"
                | "setzippassword"
                | "delete"
                | "running"
                | "extractto"
        ),
        "PharFileInfo" => matches!(
            method_key,
            "__construct"
                | "getcontent"
                | "setmetadata"
                | "getmetadata"
                | "hasmetadata"
                | "delmetadata"
                | "__tostring"
                | "getpath"
                | "getfilename"
                | "getextension"
                | "getbasename"
                | "getpathname"
                | "getperms"
                | "getinode"
                | "getsize"
                | "getowner"
                | "getgroup"
                | "getatime"
                | "getmtime"
                | "getctime"
                | "gettype"
                | "iswritable"
                | "iswriteable"
                | "isreadable"
                | "isexecutable"
                | "isfile"
                | "isdir"
                | "islink"
                | "getlinktarget"
                | "getrealpath"
        ),
        "IteratorIterator" => matches!(
            method_key,
            "__construct" | "current" | "key" | "next" | "rewind" | "valid" | "getinneriterator"
        ),
        "LimitIterator" => matches!(
            method_key,
            "__construct" | "rewind" | "next" | "valid" | "seek" | "getposition"
        ),
        "NoRewindIterator" => matches!(method_key, "__construct" | "rewind"),
        "InfiniteIterator" => matches!(method_key, "__construct" | "next"),
        "FilterIterator" => matches!(method_key, "__construct" | "rewind" | "next"),
        // `new CallbackFilterIterator` in compiled code is built inline, but the interpreter
        // constructs through the class's `__construct` bridge, which needs an emitted body:
        // without it `new \CallbackFilterIterator(...)` in an included or eval'd file was a
        // fatal (Twig's `filter` filter over a Traversable).
        "CallbackFilterIterator" => {
            matches!(method_key, "__construct" | "accept" | "__elephcsetcallbackenv")
        }
        "CachingIterator" => matches!(
            method_key,
            "__construct"
                | "rewind"
                | "valid"
                | "next"
                | "current"
                | "key"
                | "hasnext"
                | "__tostring"
                | "getflags"
                | "setflags"
                | "offsetget"
                | "offsetset"
                | "offsetunset"
                | "offsetexists"
                | "getcache"
                | "count"
                | "__elephccapturecurrent"
        ),
        "AppendIterator" => matches!(
            method_key,
            "__construct"
                | "append"
                | "rewind"
                | "valid"
                | "current"
                | "key"
                | "next"
                | "getinneriterator"
                | "getiteratorindex"
                | "getarrayiterator"
                | "__elephcstoragecount"
                | "__elephcstoragephysicalcount"
                | "__elephcstorageisactive"
                | "__elephcstorageappend"
                | "__elephcstorageoffsetset"
                | "__elephcstorageoffsetexists"
                | "__elephcstorageoffsetget"
                | "__elephcstorageoffsetunset"
                | "__elephcstoragegetarraycopy"
                | "__elephcstoragekey"
                | "__elephcstoragecurrent"
        ),
        "MultipleIterator" => matches!(
            method_key,
            "__construct"
                | "getflags"
                | "setflags"
                | "attachiterator"
                | "detachiterator"
                | "containsiterator"
                | "countiterators"
                | "rewind"
                | "valid"
                | "key"
                | "current"
                | "next"
        ),
        "RegexIterator" | "RecursiveRegexIterator" => matches!(
            method_key,
            "__construct"
                | "accept"
                | "current"
                | "key"
                | "getmode"
                | "setmode"
                | "getflags"
                | "setflags"
                | "getregex"
                | "getpregflags"
                | "setpregflags"
                | "__elephcregextarget"
                | "__elephcfirstmatch"
                | "__elephcallmatches"
                | "__elephcsplit"
                | "haschildren"
                | "getchildren"
                | "__elephcassumerecursiveiterator"
        ),
        "RecursiveArrayIterator" => matches!(
            method_key,
            "__construct" | "haschildren" | "getchildren" | "__elephcassumerecursiveiterator"
        ),
        "RecursiveFilterIterator" => matches!(
            method_key,
            "__construct" | "haschildren" | "getchildren" | "__elephcassumerecursiveiterator"
        ),
        "RecursiveCallbackFilterIterator" => matches!(
            method_key,
            "__construct" | "haschildren" | "getchildren" | "__elephcassumerecursiveiterator"
        ),
        "ParentIterator" => matches!(
            method_key,
            "__construct" | "accept" | "getchildren" | "__elephcassumerecursiveiterator"
        ),
        "RecursiveIteratorIterator" => matches!(
            method_key,
            "__construct"
                | "rewind"
                | "valid"
                | "current"
                | "key"
                | "next"
                | "getdepth"
                | "setmaxdepth"
                | "getmaxdepth"
                | "getinneriterator"
                | "getsubiterator"
                | "__call"
                | "__elephcadvance"
                | "__elephcslotfordepth"
                | "__elephcassumerecursiveiterator"
        ),
        "RecursiveTreeIterator" => matches!(
            method_key,
            "__construct"
                | "key"
                | "current"
                | "getprefix"
                | "setpostfix"
                | "setprefixpart"
                | "getentry"
                | "getpostfix"
        ),
        "__ElephcAppendIteratorArrayIterator" => matches!(
            method_key,
            "__construct"
                | "count"
                | "append"
                | "offsetset"
                | "offsetexists"
                | "offsetget"
                | "offsetunset"
                | "getarraycopy"
                | "rewind"
                | "next"
                | "valid"
                | "key"
                | "current"
        ),
        _ => false,
    }
}

/// Returns true when this SPL method is implemented by an intrinsic runtime wrapper.
pub(super) fn runtime_intrinsic_method_has_wrapper(
    class_name: &str,
    method_key: &str,
    is_static: bool,
) -> bool {
    let intrinsic = if is_static {
        IntrinsicCall::static_method(class_name, method_key)
    } else {
        IntrinsicCall::instance_method(class_name, method_key)
    };
    intrinsic.is_some_and(|intrinsic| intrinsic.runtime_helper().is_some())
}
