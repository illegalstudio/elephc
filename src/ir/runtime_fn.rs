//! Purpose:
//! Defines stable typed identities for runtime semantic functions reached from EIR.
//!
//! Called from:
//! - Registry semantic descriptors and typed EIR `RuntimeCall` instructions.
//! - Target backend dispatch groups under `codegen/lower_inst/runtime_functions/`.
//!
//! Key details:
//! - IDs describe runtime functions, not PHP names or per-builtin EIR opcodes; aliases can share one ID.
//! - Backend dispatch never infers behavior from a source-level function name.
//! - Physical registers, helper symbols, and platform branches remain downstream in codegen.

/// Backend materialization selected by one runtime function descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeFnBackendMapping {
    /// The EIR backend owns a target-aware emitter that may call one or more raw helpers.
    TargetAwareEmitter,
}

/// Supported-target availability declared by a runtime function descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeFnTargetSupport {
    /// Implemented by the backend for all five supported targets; builtin semantics may narrow it.
    AllSupported,
}

/// A resource destructor `__rt_mixed_free_deep` runs at scope exit, beyond the plain
/// `close()` every kind-1 stream descriptor gets.
///
/// `RuntimeFnId::resource_cleanup_kind` is the SINGLE authority for which of these a
/// program can produce: the lowering stamps the kind from it, and the runtime emitter
/// omits the ladder arm for every kind no lowered call declares. A new producer that
/// does not declare itself here compiles and runs, and silently leaks its handle at
/// scope exit — declare it in `resource_cleanup_kind` before stamping it.
///
/// Kind 0 (generic, no destructor), kind 2 (`HashContext`, stamped by the runtime helper
/// `__rt_hash_init` rather than by a lowering) and kind 5 (the eval-owned inert handle,
/// which must never gain an arm) are deliberately absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceCleanupKind {
    /// Kind 1: a native stream descriptor closed with `close()`.
    StreamFd,
    /// Kind 3: a `popen()` pipe closed and reaped through `__rt_pclose`.
    PopenPipe,
    /// Kind 4: an `opendir()` stream released through `__rt_closedir`.
    Directory,
}

impl ResourceCleanupKind {
    /// Returns the value written into the Mixed high payload word for this kind.
    pub const fn stamp(self) -> u64 {
        match self {
            Self::StreamFd => 1,
            Self::PopenPipe => 3,
            Self::Directory => 4,
        }
    }
}

/// Complete central descriptor for one typed EIR runtime function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeFnDescriptor {
    /// Stable typed identity carried by `RuntimeCall`.
    pub id: RuntimeFnId,
    /// Stable backend-neutral EIR spelling.
    pub eir_name: &'static str,
    /// Logical storage ABI validated before target register materialization.
    pub logical_signature: Option<crate::ir::RuntimeCallSignature>,
    /// Conservative observable effects of the runtime function.
    pub effects: crate::ir::Effects,
    /// Ownership and argument-aliasing contract of the result.
    pub result_ownership: crate::builtins::semantics::BuiltinResultOwnership,
    /// Linker/runtime requirements independent of PHP source names.
    pub requirements: &'static [crate::builtins::semantics::BuiltinRequirement],
    /// Backend implementation mapping for the supported target matrix.
    pub backend_mapping: RuntimeFnBackendMapping,
    /// Explicit target availability.
    pub target_support: RuntimeFnTargetSupport,
    /// Machine-audited observability decision for this runtime boundary.
    pub monitoring: elephc_monitoring_contract::MonitoringPolicy,
}

/// Stable semantic identity for one runtime function callable from EIR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuntimeFnId {
    /// Escapes bytes selected by a literal character list and range expression.
    Addcslashes,
    ArrayAll,
    ArrayAny,
    ArrayChunk,
    ArrayColumn,
    ArrayCombine,
    ArrayCountValues,
    ArrayDiff,
    ArrayDiffAssoc,
    ArrayDiffKey,
    ArrayFill,
    ArrayFillKeys,
    ArrayFilter,
    /// Fused `count(array_filter($packedInts, fn($x) => $x % $literal === 0))` scalar kernel.
    ArrayFilterCountMod,
    /// Fused `is_*($packedMixedArray[$intIndex])` predicate that reads the stored tag in place.
    ArrayElementTypeCheck,
    ArrayFind,
    /// `array_find_key()`: the key-returning mode of the keyed predicate scan.
    ArrayFindKey,
    /// Boxes the first value of an array in insertion order for `array_first()`.
    ArrayFirst,
    ArrayFlip,
    ArrayIntersect,
    ArrayIntersectAssoc,
    ArrayIntersectKey,
    ArrayIsList,
    ArrayKeyExists,
    ArrayKeyFirst,
    ArrayKeyLast,
    ArrayKeys,
    /// Boxes the last value of an array in insertion order for `array_last()`.
    ArrayLast,
    ArrayMap,
    /// Fused `array_sum(array_map(fn($x) => $x + $literal, $packedInts))` scalar kernel.
    ArrayMapSumAdd,
    /// Raw-int observation of the fused map+sum kernel; avoids boxing the result.
    ArrayMapSumAddInt,
    /// One-time checked probe for the loop-invariant raw map+sum cache.
    ArrayMapSumProbeInt,
    /// Cached dispatch for the raw fused map+sum kernel.
    ArrayMapSumAddIntCached,
    /// Overflow preflight for a declared-int fused map+sum callback.
    ArrayMapSumAddSafe,
    ArrayMerge,
    ArrayMergeRecursive,
    ArrayMultisort,
    ArrayPad,
    ArrayPop,
    /// Resolves the next internal-array-pointer cursor for `reset`/`end`/`next`/`prev`.
    ArrayPtrSeek,
    /// Boxes the key at an internal-array-pointer cursor for `key()`.
    ArrayPtrKey,
    /// Boxes the value at an internal-array-pointer cursor for `current()` and friends.
    ArrayPtrValue,
    ArrayProduct,
    ArrayPush,
    ArrayReduce,
    ArrayReplace,
    ArrayReplaceRecursive,
    ArrayReverse,
    ArraySearch,
    ArrayShift,
    ArraySlice,
    ArraySplice,
    ArraySum,
    /// Allocation-free `array_sum()` observed only through an `(int)` cast.
    ArraySumInt,
    /// One-time exact sum probe for a packed int array that fits the cache path.
    ArraySumProbeSmall,
    /// Cached small-array dispatch for the raw `array_sum()` reducer.
    ArraySumIntCached,
    /// `array_change_key_case()`: the array with its string keys folded to one case.
    ArrayChangeKeyCase,
    ArrayUdiff,
    ArrayUintersect,
    /// `array_diff_ukey()`: entries of the first array whose key the comparator matches in no other.
    ArrayDiffUkey,
    /// `array_intersect_ukey()`: entries of the first array whose key the comparator matches in the other.
    ArrayIntersectUkey,
    /// `array_diff_uassoc()`: difference by string value and comparator-matched key.
    ArrayDiffUassoc,
    /// `array_intersect_uassoc()`: intersection by string value and comparator-matched key.
    ArrayIntersectUassoc,
    /// `array_udiff_assoc()`: difference by comparator-matched value under the same key.
    ArrayUdiffAssoc,
    /// `array_uintersect_assoc()`: intersection by comparator-matched value under the same key.
    ArrayUintersectAssoc,
    /// `array_udiff_uassoc()`: difference by value comparator and key comparator.
    ArrayUdiffUassoc,
    /// `array_uintersect_uassoc()`: intersection by value comparator and key comparator.
    ArrayUintersectUassoc,
    ArrayUnique,
    ArrayUnshift,
    ArrayValues,
    ArrayWalk,
    ArrayWalkRecursive,
    Arsort,
    Asort,
    Count,
    InArray,
    Krsort,
    Ksort,
    Natcasesort,
    Natsort,
    Range,
    Rsort,
    Shuffle,
    Sort,
    Uasort,
    Uksort,
    Usort,
    CallUserFunc,
    CallUserFuncArray,
    ForwardStaticCall,
    ForwardStaticCallArray,
    CloneWith,
    ClassAlias,
    ClassExists,
    ClassImplements,
    ClassParents,
    ClassUses,
    EnumExists,
    FunctionExists,
    GetClass,
    GetObjectVars,
    GetDeclaredClasses,
    GetDeclaredInterfaces,
    GetDeclaredTraits,
    GetLoadedExtensions,
    GetParentClass,
    InterfaceExists,
    IsA,
    IsSubclassOf,
    MethodExists,
    PregReplaceCallback,
    PropertyExists,
    TraitExists,
    ElephcPharBzip2Archive,
    ElephcPharDecompressArchive,
    ElephcPharEntryOp,
    ElephcPharGetFileMetadata,
    ElephcPharGetMetadata,
    ElephcPharGetSignatureHash,
    ElephcPharGetSignatureType,
    ElephcPharGetStub,
    ElephcPharGzipArchive,
    ElephcPharHasEntry,
    ElephcPharListEntries,
    ElephcPharSetCompression,
    ElephcPharSetFileMetadata,
    ElephcPharSetMetadata,
    ElephcPharSetStub,
    ElephcPharSetZipPassword,
    ElephcPharArchiveError,
    ElephcPharSignHash,
    ElephcPharSignOpenssl,
    ElephcUnserializeStoreProperty,
    Basename,
    Chdir,
    Chgrp,
    Chmod,
    Chown,
    Clearstatcache,
    Closedir,
    Copy,
    /// `dir()`: `opendir()` plus the `Directory` object holding the path and the handle.
    Dir,
    Dirname,
    DiskFreeSpace,
    DiskTotalSpace,
    Fclose,
    Fdatasync,
    Feof,
    Fflush,
    Flush,
    Fgetc,
    Fgetcsv,
    Fgets,
    File,
    FileExists,
    FileGetContents,
    FilePutContents,
    Fileatime,
    Filectime,
    Filegroup,
    Fileinode,
    Filemtime,
    Fileowner,
    Fileperms,
    Filesize,
    Filetype,
    Flock,
    Fnmatch,
    Fopen,
    Fpassthru,
    Fprintf,
    Fputcsv,
    Fread,
    Fscanf,
    Fseek,
    Fsockopen,
    Fstat,
    Fsync,
    Ftell,
    Ftruncate,
    Fwrite,
    Getcwd,
    Gethostbyaddr,
    Gethostbyname,
    Gethostname,
    Getprotobyname,
    Getprotobynumber,
    Getservbyname,
    Getservbyport,
    Glob,
    HashFile,
    IsDir,
    IsExecutable,
    IsFile,
    IsLink,
    IsReadable,
    IsWritable,
    IsWriteable,
    Lchgrp,
    Lchown,
    Link,
    Linkinfo,
    Lstat,
    Mkdir,
    ObClean,
    ObEndClean,
    ObEndFlush,
    ObFlush,
    ObGetClean,
    ObGetContents,
    ObGetFlush,
    ObGetLength,
    ObGetLevel,
    ObGetStatus,
    ObImplicitFlush,
    ObListHandlers,
    ObStart,
    Opendir,
    Pathinfo,
    Pclose,
    Pfsockopen,
    Popen,
    PrintR,
    Readdir,
    Readfile,
    Readlink,
    Realpath,
    RealpathCacheGet,
    RealpathCacheSize,
    Rename,
    Rewind,
    Rewinddir,
    Rmdir,
    Scandir,
    Stat,
    StreamBucketAppend,
    StreamBucketMakeWriteable,
    StreamBucketNew,
    StreamBucketPrepend,
    StreamContextCreate,
    StreamContextGetDefault,
    StreamContextGetOptions,
    StreamContextGetParams,
    StreamContextSetDefault,
    StreamContextSetOption,
    StreamContextSetParams,
    StreamCopyToStream,
    StreamFilterAppend,
    StreamFilterPrepend,
    StreamFilterRegister,
    StreamFilterRemove,
    StreamGetContents,
    StreamGetFilters,
    StreamGetLine,
    StreamGetMetaData,
    StreamGetTransports,
    StreamGetWrappers,
    StreamIsLocal,
    StreamIsatty,
    StreamResolveIncludePath,
    StreamSelect,
    StreamSetBlocking,
    StreamSetChunkSize,
    StreamSetReadBuffer,
    StreamSetTimeout,
    StreamSetWriteBuffer,
    StreamSocketAccept,
    StreamSocketClient,
    StreamSocketEnableCrypto,
    StreamSocketGetName,
    StreamSocketPair,
    StreamSocketRecvfrom,
    StreamSocketSendto,
    StreamSocketServer,
    StreamSocketShutdown,
    StreamSupportsLock,
    StreamWrapperRegister,
    StreamWrapperRestore,
    StreamWrapperUnregister,
    Symlink,
    SysGetTempDir,
    Tempnam,
    Tmpfile,
    Touch,
    Umask,
    Unlink,
    VarDump,
    /// `debug_zval_dump()`: the var_dump renderer with reference-count annotations.
    DebugZvalDump,
    Vfprintf,
    Abs,
    /// Raw integer absolute value observed only through an `(int)` cast.
    AbsInt,
    /// Length of `base64_encode()` output for a PHP string, without encoding it.
    Base64EncodedLen,
    /// Length of `bin2hex()` output for a PHP string, without encoding it.
    Bin2HexLen,
    Acos,
    Acosh,
    Asin,
    Asinh,
    Atan,
    Atan2,
    Atanh,
    BaseConvert,
    BcAdd,
    BcNumberAdd,
    BcCeil,
    BcNumberCeil,
    BcNumberCreate,
    BcComp,
    BcNumberComp,
    BcDiv,
    BcNumberDiv,
    BcDivmod,
    BcNumberDivmod,
    BcFloor,
    BcNumberFloor,
    BcMod,
    BcNumberMod,
    BcMul,
    BcNumberMul,
    BcPow,
    BcNumberPow,
    BcPowmod,
    BcNumberPowmod,
    BcRound,
    BcNumberRound,
    BcScale,
    BcSqrt,
    BcNumberSqrt,
    BcSub,
    BcNumberSub,
    Ceil,
    Clamp,
    Cos,
    Cosh,
    Bindec,
    Decbin,
    Dechex,
    Decoct,
    Deg2rad,
    Exp,
    Expm1,
    Fdiv,
    Floor,
    Fmod,
    Fpow,
    Hexdec,
    Hypot,
    Intdiv,
    Log,
    Log10,
    Log1p,
    Log2,
    Max,
    Min,
    MtRand,
    Octdec,
    Pi,
    Pow,
    Rad2deg,
    Rand,
    RandomInt,
    Round,
    Sin,
    Sinh,
    Sqrt,
    /// Raw `(int)sqrt(a + b)` for integer operands observed only through an int cast.
    SqrtAddInt,
    /// Sequential `sqrt(i + addend)` reduction over a half-open integer range.
    SqrtSumRange,
    Tan,
    Tanh,
    ElephcCloneOverrideReferenceGuard,
    ElephcObjectIsEnum,
    ElephcObjectPropCount,
    ElephcObjectPropName,
    ElephcObjectPropValue,
    ElephcOpcacheRtBlacklistEntry,
    ElephcOpcacheRtScriptField,
    ElephcOpcacheRtScriptPath,
    ElephcOpcacheRtReset,
    ElephcOpcacheRtIsCached,
    ElephcOpcacheRtDiscard,
    ElephcOpcacheRtSoftInvalidate,
    ElephcOpcacheRtCompile,
    ElephcOpcacheRtInFileCache,
    ElephcOpcacheRtStat,
    ElephcOpcacheRtSwap,
    ElephcReflectionClassBuild,
    ElephcEvalReflectionClassBuild,
    ElephcSetDisplayErrors,
    ElephcSetMemoryLimit,
    /// `__elephc_set_syslog_filter()`: installs the live `syslog.filter` mode.
    ElephcSetSyslogFilter,
    ElephcIniSetIncludePath,
    ElephcIniTimeLimitGet,
    ElephcIniTimeLimitSet,
    ElephcAssertionsEnabled,
    ElephcIniAssertGet,
    ElephcIniAssertSet,
    /// `__elephc_ini_highlight_get()`: a copy of a `highlight.*` directive's live text.
    ElephcIniHighlightGet,
    /// `__elephc_ini_highlight_set()`: stores a `highlight.*` text, answering the one it replaced.
    ElephcIniHighlightSet,
    ElephcPtrGet,
    ElephcPtrIsNull,
    ElephcPtrReadString,
    ElephcPtrWriteString,
    ElephcZvalFree,
    ElephcZvalPack,
    ElephcZvalUnpack,
    BufferFree,
    BufferLen,
    BufferPtr,
    Ptr,
    PtrGet,
    PtrIsNull,
    PtrNull,
    PtrOffset,
    PtrRead16,
    PtrRead32,
    PtrRead8,
    PtrReadF32,
    PtrReadF64,
    PtrReadString,
    PtrSet,
    PtrSizeof,
    PtrWrite16,
    PtrWrite32,
    PtrWrite8,
    PtrWriteF32,
    PtrWriteF64,
    PtrWriteString,
    ZvalFree,
    ZvalPack,
    ZvalType,
    ZvalUnpack,
    IteratorApply,
    IteratorCount,
    IteratorToArray,
    SplAutoload,
    SplAutoloadCall,
    SplAutoloadExtensions,
    SplAutoloadFunctions,
    SplAutoloadRegister,
    SplAutoloadUnregister,
    SplClasses,
    SplObjectHash,
    SplObjectId,
    Base64Decode,
    /// Allocation-free `strlen(base64_decode(...))` length computation.
    Base64DecodedLen,
    Chop,
    Chr,
    ChunkSplit,
    /// Allocation-free `strlen(chunk_split(...))` length computation.
    ChunkSplitLen,
    CountChars,
    /// Allocation-free distinct-byte count for `count(count_chars($s, 1))`.
    CountCharsDistinct,
    Crc32,
    CtypeAlnum,
    CtypeAlpha,
    CtypeCntrl,
    CtypeDigit,
    CtypeGraph,
    CtypeLower,
    CtypePrint,
    CtypePunct,
    CtypeSpace,
    CtypeUpper,
    CtypeXdigit,
    /// Allocates a libcurl easy handle and boxes it as a resource-kind-6 Mixed cell.
    CurlEasyInit,
    /// Boxes an ALREADY-EXISTING bridge easy-handle id as a resource-kind-6 Mixed cell.
    /// Used by the server-push trampoline, whose pushed handle libcurl created itself.
    CurlEasyFromId,
    /// Applies an integer-valued `curl_setopt()` option to an easy handle.
    CurlEasySetoptLong,
    /// Applies a string-valued `curl_setopt()` option to an easy handle.
    CurlEasySetoptStr,
    /// Clears a nullable string-valued `curl_setopt()` option (php-src forwards `NULL`).
    CurlEasySetoptNull,
    /// Applies a `struct curl_slist *`-valued `curl_setopt()` option to an easy handle.
    CurlEasySetoptSlist,
    /// Installs, replaces, or clears a PHP callable on one of `curl_setopt()`'s callback
    /// options (`CURLOPT_WRITEFUNCTION` and its five first-wave siblings).
    CurlEasySetCallback,
    /// Reports the address of `__rt_curl_invoke_callback`, the codegen adapter that
    /// re-enters compiled PHP from inside a libcurl callback. Reaches no bridge symbol.
    CurlAdapterAddr,
    /// Runs an easy handle's configured transfer to completion.
    CurlEasyPerform,
    /// Takes the `CURLOPT_RETURNTRANSFER`-captured response body from an easy handle.
    CurlEasyBody,
    /// Reports the `CURLcode` from an easy handle's most recent transfer.
    CurlEasyErrno,
    /// Reports libcurl's error message for an easy handle's most recent transfer.
    CurlEasyError,
    /// Reports the linked libcurl's `curl_version_info` data as a JSON blob.
    CurlVersion,
    /// Raises PHP's warning for a `curl_setopt()` option this build cannot apply.
    CurlSetoptUnsupportedWarning,
    /// Reads a `long`-typed `CURLINFO_*` field from an easy handle's most recent transfer
    /// (`CURLINFO_HTTP_CODE` only, for `curl_getinfo()`).
    CurlEasyGetinfoLong,
    /// Reads a `double`-typed `CURLINFO_*` field from an easy handle's most recent
    /// transfer.
    CurlEasyGetinfoDouble,
    /// Runs one of the bridge's string-producing easy-handle operations (the string,
    /// list and array forms of `curl_getinfo()`, plus `curl_escape`/`curl_unescape`).
    CurlEasyStrOp,
    /// Resets every libcurl option on an easy handle to its default.
    CurlEasyReset,
    /// Applies a `CURLPAUSE_*` bitmask to an easy handle's transfer.
    CurlEasyPause,
    /// Runs libcurl connection upkeep on an easy handle's idle connections.
    CurlEasyUpkeep,
    /// Duplicates an easy handle, boxing the copy as a new resource-kind-6 Mixed cell.
    CurlEasyCopy,
    /// Reports libcurl's human-readable message for a `CURLcode`.
    CurlStrerror,
    /// Classifies a `curl_setopt()` option number against the bridge's frozen option
    /// table, so the prelude can pick the setter that matches the option's C type.
    CurlOptionKind,
    /// Reads an easy handle's own bridge id out of its boxed Mixed cell, so the
    /// `CurlMultiHandle` object can key its PHP-side id -> `CurlHandle` map on it.
    CurlEasyId,
    /// Allocates a libcurl multi handle and boxes it as a resource-kind-7 Mixed cell.
    CurlMultiInit,
    /// Attaches an easy handle to a multi handle, answering a `CURLMcode`.
    CurlMultiAdd,
    /// Detaches an easy handle from a multi handle, answering a `CURLMcode`.
    CurlMultiRemove,
    /// Drives a multi handle's attached transfers, answering the still-running count
    /// and the `CURLMcode` packed into one integer.
    CurlMultiExec,
    /// Waits for a multi handle's attached transfers to become ready, answering the
    /// number of ready descriptors (or `-1`).
    CurlMultiSelect,
    /// Reads one field of a multi handle's completion queue (`curl_multi_info_read()`).
    CurlMultiInfoRead,
    /// Applies an integer-valued `CURLMOPT_*` option to a multi handle.
    CurlMultiSetopt,
    /// Reports the `CURLMcode` from a multi handle's most recent operation.
    CurlMultiErrno,
    /// Reports libcurl's human-readable message for a `CURLMcode`.
    CurlMultiStrerror,
    /// Raises PHP's warning for a `CURLMOPT_*` option this build cannot apply.
    CurlMultiSetoptUnsupportedWarning,
    /// Allocates a libcurl share handle and boxes it as a resource-kind-8 Mixed cell.
    CurlShareInit,
    /// Applies an integer-valued `CURLSHOPT_*` option to a share handle.
    CurlShareSetopt,
    /// Reports the `CURLSHcode` from a share handle's most recent operation.
    CurlShareErrno,
    /// Reports libcurl's human-readable message for a `CURLSHcode`.
    CurlShareStrerror,
    /// Attaches an easy handle to a share handle via `CURLOPT_SHARE`, answering a boolean.
    CurlEasySetShare,
    /// Builds or finds the process-lifetime share for `curl_share_init_persistent()`
    /// (PHP 8.5), boxed as a resource-kind-8 Mixed cell.
    CurlShareInitPersistent,
    /// Starts a fresh `curl_mime` builder for an easy handle's forthcoming
    /// `multipart/form-data` `CURLOPT_POSTFIELDS` body.
    CurlMimeNew,
    /// Appends a fresh, empty part to the pending mime builder.
    CurlMimeAddPart,
    /// Sets one field (name, data, a local file's data, MIME type, or posted filename) on
    /// the current pending mime part.
    CurlMimePartField,
    /// Attaches the pending mime builder to an easy handle via `CURLOPT_MIMEPOST`.
    CurlMimePost,
    /// Discards the pending mime builder without attaching it, for an array walk that
    /// failed partway through.
    CurlMimeAbort,
    Explode,
    GraphemeStrrev,
    Gzcompress,
    Gzdeflate,
    Gzinflate,
    Gzuncompress,
    Hash,
    HashAlgos,
    HashCopy,
    HashEquals,
    HashFinal,
    HashHmac,
    HashInit,
    HashUpdate,
    OpensslCipherIvLength,
    OpensslDecrypt,
    OpensslEncrypt,
    OpensslGetCipherMethods,
    Iconv,
    IconvGetEncoding,
    IconvMimeDecode,
    IconvMimeDecodeHeaders,
    IconvMimeEncode,
    IconvSetEncoding,
    IconvStrlen,
    IconvStrpos,
    IconvStrrpos,
    IconvSubstr,
    HtmlEntityDecode,
    Htmlentities,
    Htmlspecialchars,
    Implode,
    /// Alias of implode with its own PHP diagnostic name.
    Join,
    InetNtop,
    InetPton,
    /// Allocation-free `strlen(inet_pton(...))` packed-address length.
    InetPtonLen,
    /// Raw `(int)ip2long()` result; invalid addresses become zero.
    Ip2longInt,
    Ip2long,
    Lcfirst,
    Long2ip,
    Ltrim,
    MbEregMatch,
    /// Searches a multibyte pattern with an optional live capture reference.
    MbEreg,
    /// Parses multibyte query input into a live output reference using Core INI settings.
    MbParseStr,
    /// Internal byte-preserving parser behind `parse_str()`.
    ParseStr,
    /// Converts live variables, arrays, and object properties through shared mbstring policy.
    MbConvertVariables,
    /// Encodes and sends a message using shared mbstring language settings.
    MbSendMail,
    /// Searches a multibyte pattern without case sensitivity and preserves capture identity.
    MbEregi,
    /// Shared `mb_ereg_search_init` request operation.
    MbEregSearchInit,
    /// Shared `mb_ereg_search` request operation.
    MbEregSearch,
    /// Shared `mb_ereg_search_pos` request operation.
    MbEregSearchPos,
    /// Shared `mb_ereg_search_regs` request operation.
    MbEregSearchRegs,
    /// Shared `mb_ereg_search_getpos` request operation.
    MbEregSearchGetpos,
    /// Shared `mb_ereg_search_getregs` request operation.
    MbEregSearchGetregs,
    /// Shared `mb_ereg_search_setpos` request operation.
    MbEregSearchSetpos,
    /// Splits a multibyte subject through the shared regex engine.
    MbSplit,
    /// Allocation-free `count(mb_split(...))` for a single literal separator.
    MbSplitCount,
    /// Replaces multibyte matches through the shared regex engine.
    MbEregReplace,
    /// Allocation-free `strlen(mb_ereg_replace(...))` for the `[0-9]+`/`#` pattern.
    MbEregReplaceLen,
    /// Replaces multibyte regex matches through protected callback invocation.
    MbEregReplaceCallback,
    /// Replaces multibyte matches with case-insensitive shared regex semantics.
    MbEregiReplace,
    MbStrlen,
    MbStrwidth,
    MbStrtoupper,
    MbStrtolower,
    MbConvertCase,
    MbUcfirst,
    MbLcfirst,
    MbStrimwidth,
    /// Allocation-free `strlen(mb_strimwidth(...))` observed only through the string length.
    MbStrimwidthLen,
    MbSubstr,
    MbStrcut,
    MbScrub,
    MbTrim,
    MbLtrim,
    MbRtrim,
    MbStrPad,
    MbConvertKana,
    MbSubstrCount,
    MbOrd,
    /// Raw `(int)mb_ord()` observed only through an integer cast.
    MbOrdInt,
    MbChr,
    /// Allocation-free `strlen(mb_chr(...))` observed only through the string length.
    MbChrLen,
    MbStrpos,
    MbStripos,
    MbStrrpos,
    MbStrripos,
    /// Raw `(int)mb_strpos()` observed only through an integer cast; absent matches become zero.
    MbStrposInt,
    /// Raw `(int)mb_stripos()` observed only through an integer cast; absent matches become zero.
    MbStriposInt,
    /// Raw `(int)mb_strrpos()` observed only through an integer cast; absent matches become zero.
    MbStrrposInt,
    /// Raw `(int)mb_strripos()` observed only through an integer cast; absent matches become zero.
    MbStrriposInt,
    MbStrstr,
    MbStristr,
    MbStrrchr,
    MbStrrichr,
    /// Allocation-free `strlen(mb_strstr(...))` observed only through the string length.
    MbStrstrLen,
    /// Allocation-free `strlen(mb_stristr(...))` observed only through the string length.
    MbStristrLen,
    /// Allocation-free `strlen(mb_strrchr(...))` observed only through the string length.
    MbStrrchrLen,
    /// Allocation-free `strlen(mb_strrichr(...))` observed only through the string length.
    MbStrrichrLen,
    MbLanguage,
    /// Raw `(int)mb_language(...)` selected by the integer cast sink.
    MbLanguageInt,
    MbInternalEncoding,
    /// Raw `(int)mb_internal_encoding(...)` selected by the integer cast sink.
    MbInternalEncodingInt,
    MbHttpOutput,
    /// Raw `(int)mb_http_output(...)` selected by the integer cast sink.
    MbHttpOutputInt,
    MbEncodingAliases,
    /// Allocation-free `count(mb_encoding_aliases(...))` for a known encoding.
    MbEncodingAliasesCount,
    MbStrSplit,
    /// Allocation-free `count(mb_str_split(...))` observed only through the array count.
    MbStrSplitCount,
    MbPreferredMimeName,
    /// Allocation-free `strlen(mb_preferred_mime_name(...))` for known encodings.
    MbPreferredMimeNameLen,
    MbCheckEncoding,
    MbSubstituteCharacter,
    /// Raw `(int)mb_substitute_character(...)` selected by the integer cast sink.
    MbSubstituteCharacterInt,
    MbListEncodings,
    /// Allocation-free `count(mb_list_encodings())`.
    MbListEncodingsCount,
    MbDetectOrder,
    /// Sets the detection order from one compile-time UTF-8 literal.
    MbDetectOrderSingle,
    MbDetectEncoding,
    /// Allocation-free `strlen(mb_detect_encoding(...))` for a single explicit encoding.
    MbDetectEncodingLen,
    /// Converts strings and recursive arrays through the shared mbstring engine.
    MbConvertEncoding,
    /// Allocation-free `strlen(mb_convert_encoding(...))` for UTF-8 to Latin-1.
    MbConvertEncodingLen,
    MbEncodeNumericentity,
    /// Allocation-free `strlen(mb_encode_numericentity(...))` for the full decimal map.
    MbEncodeNumericentityLen,
    MbDecodeNumericentity,
    /// Allocation-free `strlen(mb_decode_numericentity(...))` for the full decimal map.
    MbDecodeNumericentityLen,
    /// Decodes MIME headers through the shared mbstring engine.
    MbDecodeMimeheader,
    /// Encodes MIME headers through the shared mbstring engine.
    MbEncodeMimeheader,
    /// Converts output-buffer phases through shared request codecs and response metadata.
    MbOutputHandler,
    /// Reads the shared request information as a scalar or heterogeneous array.
    MbGetInfo,
    /// Allocation-free `strlen(mb_get_info("internal_encoding"))`.
    MbGetInfoLen,
    /// Internal prelude access to shared INI state with protected diagnostic reentry.
    SharedIni,
    /// Reads recorded HTTP input identification and configured encoding names.
    MbHttpInput,
    /// Allocation-free `strlen(mb_http_input(...))` for the identified encoding name.
    MbHttpInputLen,
    /// Reads or changes the shared multibyte regex encoding.
    MbRegexEncoding,
    /// Raw `(int)mb_regex_encoding(...)` selected by the integer cast sink.
    MbRegexEncodingInt,
    /// Reads or changes the shared multibyte regex option defaults.
    MbRegexSetOptions,
    /// Allocation-free `strlen(mb_regex_set_options(...))` for the previous option string.
    MbRegexSetOptionsLen,
    Md5,
    /// `crypt()`: the hash its salt names, computed by the crypto bridge.
    Crypt,
    NumberFormat,
    Ord,
    ParseUrl,
    /// Allocation-free `count(parse_url(...))` component count.
    ParseUrlCount,
    Printf,
    Rtrim,
    Sha1,
    Sprintf,
    Sscanf,
    StrContains,
    StrEndsWith,
    StrGetcsv,
    StrIreplace,
    StrPad,
    StrRepeat,
    StrReplace,
    StrSplit,
    /// Allocation-free `count(str_split(...))` chunk count.
    StrSplitCount,
    StrStartsWith,
    StrWordCount,
    Strcasecmp,
    Strcmp,
    Strncasecmp,
    Strncmp,
    StripTags,
    /// Allocation-free `strlen(strip_tags(...))` output-length computation.
    StripTagsLen,
    Stripos,
    Stristr,
    Strpos,
    /// Raw `(int)strpos()` observed only through an integer cast; absent matches become zero.
    StrposInt,
    /// Raw `(int)stripos()` observed only through an integer cast; absent matches become zero.
    StriposInt,
    /// Raw `(int)strrpos()` observed only through an integer cast; absent matches become zero.
    StrrposInt,
    /// Raw `(int)strripos()` observed only through an integer cast; absent matches become zero.
    StrriposInt,
    Strripos,
    Strrpos,
    /// `strrchr()`: the haystack from the last occurrence of the needle's first byte.
    Strrchr,
    /// `strspn()`: length of the leading segment made only of listed bytes.
    Strspn,
    /// `strcspn()`: length of the leading segment made of no listed byte.
    Strcspn,
    /// `strnatcmp()`: natural-order comparison.
    Strnatcmp,
    /// `strnatcasecmp()`: case-insensitive natural-order comparison.
    Strnatcasecmp,
    /// `strcoll()`: libc collation under the active `LC_COLLATE`.
    Strcoll,
    /// `escapeshellarg()`: single-quoted shell argument, bytes classified by libc `mblen()`.
    EscapeShellArg,
    /// `escapeshellcmd()`: shell metacharacters backslashed, bytes classified by libc `mblen()`.
    EscapeShellCmd,
    /// `str_increment()`: alphanumeric successor of a string.
    StrIncrement,
    /// `str_decrement()`: alphanumeric predecessor of a string.
    StrDecrement,
    /// `str_shuffle()`: seeded Fisher-Yates permutation of a string's bytes.
    StrShuffle,
    /// `levenshtein()`: weighted edit distance between two byte strings.
    Levenshtein,
    /// `convert_uudecode()`: decodes uuencoded data, or warns and returns `false`.
    ConvertUudecode,
    /// `unpack()`: the array a binary string unpacks to under a format, or `false`.
    Unpack,
    /// `http_build_query()`: the URL-encoded query string of an array or object.
    HttpBuildQuery,
    /// `get_html_translation_table()`: the characters and entities `htmlentities()` maps.
    GetHtmlTranslationTable,
    /// `strtok()`: the stateful tokenizer; a null token continues the held string.
    Strtok,
    /// `htmlspecialchars_decode()`: decodes the five special-character entities.
    HtmlspecialcharsDecode,
    /// `version_compare()`: php-src version ordering, optionally tested against an operator.
    VersionCompare,
    /// `similar_text()`: two operands count the matching bytes, a third (that count) asks
    /// for the percentage instead.
    SimilarText,
    /// `hebrev()`: logical to visual Hebrew text.
    Hebrev,
    /// `metaphone()`: the metaphone key of a word.
    Metaphone,
    Strtr,
    Strstr,
    Strpbrk,
    /// Allocation-free `strlen(strstr(...))` observed only through the string length.
    StrstrLen,
    Substr,
    /// `substr_compare()`: binary or case-insensitive comparison from an offset.
    SubstrCompare,
    SubstrCount,
    SubstrReplace,
    Trim,
    Ucfirst,
    Ucwords,
    Vprintf,
    Vsprintf,
    Wordwrap,
    ElephcGmmktimeRaw,
    ElephcMktimeRaw,
    ElephcStrtotimeRaw,
    ElephcSetlocaleQuery,
    ElephcSetlocaleSet,
    Checkdate,
    ClassAttributeArgs,
    ClassAttributeNames,
    ClassGetAttributes,
    Date,
    DateDefaultTimezoneGet,
    DateDefaultTimezoneSet,
    Define,
    Defined,
    Dl,
    ErrorClearLast,
    ErrorGetLast,
    /// `getopt()`: parses the process arguments and boxes the array of options it found.
    Getopt,
    /// The `$rest_index` of the last `getopt()` call; its operand is that call's result, so
    /// the read stays after it.
    GetoptRestIndex,
    /// The `$long_options` type check of a `getopt()` call: php's `TypeError` comes before
    /// `$rest_index` takes 1, which comes before the parse.
    GetoptLongOptionsGuard,
    /// Takes what a `getopt()` long option conversion threw out of its data word, as a raw
    /// owned pointer (0 when nothing threw), right after the call: a `getopt()` that a
    /// destructor runs during the `$rest_index` store must not see it. Its operand is that
    /// call's result, so the take stays after it.
    GetoptTakeThrow,
    /// Takes the reference `__rt_getopt` kept to its long options out of their data word, as a
    /// raw owned hash pointer (0 for none), right after the call; its operand is that call's
    /// result. The settle releases it, as php frees a by-value argument once the call returned.
    GetoptTakeLongOptions,
    /// Finishes a `getopt()` call once `$rest_index` holds the final index: releases the
    /// `GetoptTakeLongOptions` hash, which can run destructors, then throws what a conversion
    /// or one of those destructors threw. Its operands are that call's result, which it
    /// releases before throwing, the `GetoptTakeThrow` pointer and the long options.
    GetoptSettle,
    GetCfgVar,
    GetIncludePath,
    IniParseQuantity,
    /// `parse_ini_file()`: opens a file as php's include does and parses it like
    /// `parse_ini_string()`, boxing the array or `false`.
    ParseIniFile,
    /// `highlight_string()`: writes or returns the source coloured as `zend_highlight()` does.
    HighlightString,
    /// `highlight_file()`: reads a file as php's include does and highlights it.
    HighlightFile,
    /// `show_source()`: `highlight_file()` under its alias, which its diagnostics name.
    ShowSource,
    /// `php_strip_whitespace()`: the file's source without comments and with folded whitespace.
    PhpStripWhitespace,
    /// `get_browser()`: the capabilities of a user agent from the browscap file loaded at
    /// startup, boxed as an object, an array or `false`.
    GetBrowser,
    /// `parse_ini_string()`: parses ini text with php-src's scanner and grammar and boxes the
    /// array it builds, or `false`.
    ParseIniString,
    PhpIniLoadedFile,
    PhpIniScannedFiles,
    SetIncludePath,
    SetTimeLimit,
    Assert,
    AssertOptions,
    /// `exec($command)`, or the collecting form when the caller's `$output` is the second operand.
    Exec,
    /// The array a collecting `exec()` starts from: the one `$output` holds, or an empty one.
    /// Refuses an empty command first, as php does before it touches `$output`.
    ExecOutputInit,
    /// The `$output` array of the last collecting `exec()` call, handed over once.
    ExecOutput,
    /// The exit status of the last `exec()`, `system()` or `passthru()` call.
    ExecStatus,
    ExtensionLoaded,
    Getdate,
    Getenv,
    Getmypid,
    /// `getmyuid()`: the owner of the running executable, from the stat taken once per process.
    Getmyuid,
    /// `getmygid()`: the group of the running executable.
    Getmygid,
    /// `getmyinode()`: the inode of the running executable, or `false`.
    Getmyinode,
    /// `getlastmod()`: the modification time of the running executable, or `false`.
    Getlastmod,
    /// `get_current_user()`: the name of the running executable's owner, or `""`.
    GetCurrentUser,
    /// `getrusage()`: the resource usage of the process or of its terminated children, boxed
    /// as php-src's seventeen-entry array, or `false`.
    Getrusage,
    /// `sys_getloadavg()`: the three load averages as a boxed list of floats, or `false`.
    SysGetloadavg,
    /// `nl_langinfo()`: a boxed copy of libc's answer for one item, or `false` (after PHP's
    /// warning for an item the target's libc does not define).
    NlLanginfo,
    /// `localeconv()`: the current locale's numeric and monetary formatting, boxed as php-src's
    /// eighteen-entry array.
    Localeconv,
    /// `time_nanosleep()`: sleeps, boxing `true`, `false` or the time left after a signal
    /// handler interrupted it; the lowering throws the `EINVAL` `ValueError`.
    TimeNanosleep,
    /// `time_sleep_until()`: sleeps until a Unix timestamp; the lowering throws for a target
    /// outside php-src's range and warns for one already past.
    TimeSleepUntil,
    /// `chroot()`: changes the root directory and moves into it, warning with `strerror()` and
    /// answering `false` when either step fails.
    Chroot,
    /// `cli_set_process_title()`: overwrites the process's argument and environment area with
    /// the title, warning and answering `false` when it does not fit or the area is missing.
    CliSetProcessTitle,
    /// `cli_get_process_title()`: boxes the title set last, or null after a warning when the
    /// title area is missing.
    CliGetProcessTitle,
    /// `openlog()`: opens the system logger with a C copy of the prefix, which the runtime
    /// keeps while the log is open.
    Openlog,
    /// `syslog()`: opens the system logger as `syslog.ident` when nothing did, then logs one
    /// entry per line through `syslog.filter`.
    Syslog,
    /// `closelog()`: closes the system logger and frees the kept prefix.
    Closelog,
    /// `mail()`: checks and cleans the message's parts, logs the call and pipes the message to the
    /// `sendmail_path` command.
    Mail,
    Gmdate,
    Gmmktime,
    Header,
    Hrtime,
    HttpResponseCode,
    JsonDecode,
    /// Count-only `count(json_decode($s, true))` result; avoids the decoded Mixed graph.
    JsonDecodeCount,
    JsonEncode,
    /// Raw `json_encode()` string observed only by `strlen()` after a string cast.
    JsonEncodeStr,
    JsonLastError,
    JsonLastErrorMsg,
    JsonValidate,
    Localtime,
    /// Native heap metric operation `memory_get_allocations`.
    MemoryGetAllocations,
    /// Native heap metric operation `memory_get_frees`.
    MemoryGetFrees,
    /// Native heap metric operation `memory_get_peak_usage`.
    MemoryGetPeakUsage,
    /// Native heap metric operation `memory_get_usage`.
    MemoryGetUsage,
    /// Native heap metric operation `memory_reset_peak_usage`.
    MemoryResetPeakUsage,
    Microtime,
    Mktime,
    Passthru,
    PhpUname,
    Phpversion,
    PregLastError,
    PregLastErrorMsg,
    PregMatch,
    PregMatchAll,
    /// Internal `__elephc_preg_compile`: resets the error state and compiles a pattern handle.
    PregCompile,
    /// Internal `__elephc_preg_match_compiled`: matches a subject against a pattern handle.
    PregMatchCompiled,
    /// Internal `__elephc_preg_free`: releases a pattern handle.
    PregFree,
    PregReplace,
    PregSplit,
    Putenv,
    Serialize,
    ShellExec,
    Sleep,
    Strtotime,
    System,
    Time,
    Unserialize,
    Usleep,
    ElephcPgLegacyHandle,
    ElephcPgWeakConnection,
    ElephcPgHydrateProperty,
    ElephcPgRuntimeFetch,
    GetResourceId,
    GetResourceType,
    Gettype,
    IntvalBase,
    IsCallable,
    IsFinite,
    IsInfinite,
    IsNan,
    IsNumeric,
    Settype,
    /// Stamps the source-buffer location on a tokenizer ParseError.
    TokenizerErrorLocation,
    /// Boxes a proc-bridge pipe descriptor as a stream resource (`__elephc_fd_stream`).
    ElephcFdStream,
    /// Boxes a proc-bridge process id as a `process` resource (`__elephc_proc_resource`).
    ElephcProcResource,
    /// Marks a resource cell closed without touching its handle (`__elephc_resource_close`).
    ElephcResourceClose,
    /// Reads a resource cell's kind word (`__elephc_resource_kind`).
    ElephcResourceKind,
    /// Reads a resource cell's payload word (`__elephc_resource_payload`).
    ElephcResourcePayload,
}

impl RuntimeFnId {
    /// Returns the central logical ABI and backend contract for this runtime function.
    pub fn descriptor(self) -> RuntimeFnDescriptor {
        let logical_signature = self
            .lowering_owned_arity_bounds()
            .or_else(|| crate::builtins::registry::runtime_fn_arity_bounds(self))
            .map(
                |(min_operands, max_operands)| crate::ir::RuntimeCallSignature::Polymorphic {
                    min_operands,
                    max_operands,
                },
            );
        RuntimeFnDescriptor {
            id: self,
            eir_name: self.as_eir(),
            logical_signature,
            effects: self.effects(),
            result_ownership: self.result_ownership(),
            requirements: self.requirements(),
            backend_mapping: RuntimeFnBackendMapping::TargetAwareEmitter,
            target_support: RuntimeFnTargetSupport::AllSupported,
            monitoring: self.monitoring_policy(),
        }
    }

    /// Returns the operand bounds for runtime functions whose arity is owned by lowering
    /// rather than by a PHP builtin's declared parameter list.
    ///
    /// The registry normally supplies these bounds by reading the declared arity of every
    /// builtin that lists the target in its runtime-function inventory. That derivation
    /// cannot describe the internal-array-pointer family: `key`/`current`/`next`/`prev`/
    /// `reset`/`end` all take one PHP argument, but their lowering appends the hidden
    /// cursor (and, for a seek, the seek mode) as extra operands. Declaring the real
    /// runtime arity here keeps EIR validation meaningful instead of switching it off.
    const fn lowering_owned_arity_bounds(self) -> Option<(usize, Option<usize>)> {
        // The shared mbstring engine reports PHP arity errors at runtime, including calls
        // through first-class callables whose argument count is only known when invoked.
        if self.uses_mbstring_runtime() {
            return Some((0, None));
        }
        match self {
            RuntimeFnId::GetoptRestIndex
            | RuntimeFnId::GetoptLongOptionsGuard
            | RuntimeFnId::GetoptTakeThrow
            | RuntimeFnId::GetoptTakeLongOptions => Some((1, Some(1))),
            RuntimeFnId::GetoptSettle => Some((3, Some(3))),
            // The lowering assigns the outputs of a command, from `ExecOutput` and `ExecStatus`.
            RuntimeFnId::Exec => Some((1, Some(2))),
            RuntimeFnId::ExecOutputInit => Some((2, Some(2))),
            RuntimeFnId::System | RuntimeFnId::Passthru => Some((1, Some(1))),
            RuntimeFnId::ExecOutput | RuntimeFnId::ExecStatus => Some((0, Some(0))),
            // `$value::class` lowers to get_class() with a hidden literal second operand that
            // selects the `::class` TypeError message; PHP callers still pass at most one.
            RuntimeFnId::GetClass => Some((0, Some(2))),
            RuntimeFnId::ArrayPtrSeek => Some((3, Some(3))),
            RuntimeFnId::ArrayPtrKey | RuntimeFnId::ArrayPtrValue => Some((2, Some(2))),
            RuntimeFnId::ArrayMapSumAdd | RuntimeFnId::ArrayMapSumAddInt | RuntimeFnId::ArrayMapSumProbeInt | RuntimeFnId::ArrayFilterCountMod => Some((2, Some(2))),
            RuntimeFnId::ArrayMapSumAddIntCached => Some((3, Some(3))),
            RuntimeFnId::ArrayMapSumAddSafe => Some((2, Some(2))),
            RuntimeFnId::ArrayElementTypeCheck => Some((3, Some(3))),
            RuntimeFnId::ArraySumInt => Some((1, Some(1))),
            RuntimeFnId::ArraySumProbeSmall => Some((1, Some(1))),
            RuntimeFnId::ArraySumIntCached => Some((2, Some(2))),
            RuntimeFnId::AbsInt => Some((1, Some(1))),
            RuntimeFnId::Base64EncodedLen => Some((1, Some(1))),
            RuntimeFnId::StrposInt => Some((2, Some(3))),
            RuntimeFnId::StriposInt => Some((2, Some(3))),
            RuntimeFnId::StrrposInt => Some((2, Some(3))),
            RuntimeFnId::StrriposInt => Some((2, Some(3))),
            RuntimeFnId::MbOrdInt => Some((2, Some(2))),
            RuntimeFnId::MbDetectEncodingLen => Some((2, Some(2))),
            RuntimeFnId::MbPreferredMimeNameLen => Some((1, Some(1))),
            RuntimeFnId::MbEncodingAliasesCount => Some((1, Some(1))),
            RuntimeFnId::MbListEncodingsCount => Some((0, Some(0))),
            RuntimeFnId::MbDetectOrderSingle => Some((1, Some(1))),
            RuntimeFnId::MbGetInfoLen => Some((1, Some(1))),
            RuntimeFnId::MbHttpInputLen | RuntimeFnId::MbRegexSetOptionsLen => Some((1, Some(1))),
            RuntimeFnId::MbInternalEncodingInt
            | RuntimeFnId::MbLanguageInt
            | RuntimeFnId::MbHttpOutputInt
            | RuntimeFnId::MbRegexEncodingInt
            | RuntimeFnId::MbSubstituteCharacterInt => Some((1, Some(1))),
            RuntimeFnId::MbSplitCount => Some((2, Some(2))),
            RuntimeFnId::MbEregReplaceLen => Some((3, Some(3))),
            RuntimeFnId::MbChrLen => Some((2, Some(2))),
            RuntimeFnId::MbStrimwidthLen => Some((5, Some(5))),
            RuntimeFnId::MbConvertEncodingLen => Some((3, Some(3))),
            RuntimeFnId::MbEncodeNumericentityLen
            | RuntimeFnId::MbDecodeNumericentityLen => Some((3, Some(3))),
            RuntimeFnId::MbStrposInt
            | RuntimeFnId::MbStriposInt
            | RuntimeFnId::MbStrrposInt
            | RuntimeFnId::MbStrriposInt
            | RuntimeFnId::MbStrstrLen
            | RuntimeFnId::MbStristrLen
            | RuntimeFnId::MbStrrchrLen
            | RuntimeFnId::MbStrrichrLen => Some((4, Some(4))),
            RuntimeFnId::StrstrLen => Some((2, Some(3))),
            RuntimeFnId::ChunkSplitLen => Some((3, Some(3))),
            RuntimeFnId::Bin2HexLen => Some((1, Some(1))),
            RuntimeFnId::StrSplitCount => Some((1, Some(2))),
            RuntimeFnId::MbStrSplitCount => Some((2, Some(3))),
            RuntimeFnId::Base64DecodedLen => Some((1, Some(2))),
            RuntimeFnId::ParseUrlCount => Some((1, Some(1))),
            RuntimeFnId::CountCharsDistinct => Some((1, Some(1))),
            RuntimeFnId::InetPtonLen => Some((1, Some(1))),
            RuntimeFnId::Ip2longInt => Some((1, Some(1))),
            RuntimeFnId::StripTagsLen => Some((1, Some(2))),
            RuntimeFnId::SqrtAddInt => Some((2, Some(2))),
            RuntimeFnId::SqrtSumRange => Some((4, Some(4))),
            RuntimeFnId::JsonEncodeStr => Some((1, Some(3))),
            RuntimeFnId::JsonDecodeCount => Some((2, Some(2))),
            _ => None,
        }
    }

    /// Returns representation-safe EIR result metadata when no checked call-site type survives.
    ///
    /// Most runtime functions use the registry declaration unchanged. Operations whose registry
    /// declaration is deliberately broad refine it here so compiler-injected or synthesized calls
    /// still materialize the container layout required by the backend.
    pub fn fallback_result_type(
        self,
        arg_types: &[crate::types::PhpType],
        declared: &crate::types::PhpType,
    ) -> crate::types::PhpType {
        use crate::types::PhpType;
        match self {
            // Narrowing a hash keeps its key and value layout in both `preserve_keys` modes,
            // which is the layout `__rt_hash_slice` builds. A callee resolved only by lowering,
            // such as `$fn = "array_slice"; $fn($assoc, 1, 2)`, has no checked type to supply it,
            // and the indexed fallback refused the associative source outright.
            RuntimeFnId::ArraySlice => match arg_types.first().map(PhpType::codegen_repr) {
                Some(hash @ PhpType::AssocArray { .. }) => hash,
                // A boxed source may hold a list or a hash, so the result is the boxed PHP array
                // type, exactly as the checker types a boxed source.
                Some(PhpType::Mixed | PhpType::Union(_)) => PhpType::php_array(),
                _ => PhpType::Array(Box::new(PhpType::Mixed)),
            },
            RuntimeFnId::ArrayKeys => PhpType::Array(Box::new(PhpType::Mixed)),
            RuntimeFnId::GetHtmlTranslationTable => PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Str),
            },
            // The removed-elements array copies the receiver's payload slots, so its element
            // layout is the receiver's. A type-changing `$replacement` promotes that receiver to
            // `array<mixed>` during lowering, and the checker's pre-promotion `array<int>` no
            // longer describes what the helper produces.
            RuntimeFnId::ArraySplice => match arg_types.first().map(PhpType::codegen_repr) {
                Some(PhpType::Array(element)) => PhpType::Array(element),
                _ => declared.clone(),
            },
            RuntimeFnId::ArrayValues if arg_types.first().is_some_and(PhpType::is_php_array) => {
                PhpType::Array(Box::new(PhpType::Mixed))
            }
            RuntimeFnId::ArrayMerge if arg_types.iter().any(PhpType::is_php_array) => {
                PhpType::php_array()
            }
            // The boxed merge helper installs a Mixed cell in every ordinary result entry.
            // A concrete hash result must declare that storage even when the checker's
            // logical value type is narrower, or a concrete reader copies the cell address.
            RuntimeFnId::ArrayMerge
                if arg_types.iter().any(|ty| {
                    matches!(ty.codegen_repr(), PhpType::AssocArray { .. })
                }) =>
            {
                PhpType::AssocArray {
                    key: Box::new(PhpType::Mixed),
                    value: Box::new(PhpType::Mixed),
                }
            }
            RuntimeFnId::ArrayValues => match arg_types.first().map(PhpType::codegen_repr) {
                Some(PhpType::Array(element)) => PhpType::Array(element),
                Some(PhpType::AssocArray { value, .. }) => PhpType::Array(value),
                Some(other) => other,
                None => declared.clone(),
            },
            // Reversing keeps the container shape, so a synthetic or callable-dispatched
            // `array_reverse()` with no checked call-site type still returns concrete array
            // metadata. Without it the broad declared `mixed` reached the backend, which stored a
            // raw array pointer into a boxed-Mixed slot: `$f = 'array_reverse'; $f([1, 2])` then
            // read the pointer as a Mixed cell and crashed. The `$preserve_keys` hash shape needs
            // a compile-time literal, which a dynamic wrapper cannot provide, so it is dropped
            // from the callable ABI by `refine_runtime_callable_wrapper_sig`.
            RuntimeFnId::ArrayReverse if arg_types.first().is_some_and(PhpType::is_php_array) => {
                PhpType::php_array()
            }
            RuntimeFnId::ArrayReverse => match arg_types.first().map(PhpType::codegen_repr) {
                Some(element @ (PhpType::Array(_) | PhpType::AssocArray { .. })) => element,
                _ => declared.clone(),
            },
            // A synthetic or callable-dispatched `array_chunk()` cannot pass a literal
            // `$preserve_keys`, so it always produces the renumbered `array<array<T>>` nesting.
            RuntimeFnId::ArrayChunk => match arg_types.first().map(PhpType::codegen_repr) {
                Some(PhpType::Array(element)) => {
                    PhpType::Array(Box::new(PhpType::Array(element)))
                }
                _ => declared.clone(),
            },
            RuntimeFnId::ClassAttributeArgs => PhpType::AssocArray {
                key: Box::new(PhpType::Mixed),
                value: Box::new(PhpType::Mixed),
            },
            // `fgetcsv()` answers `false` at end of file and `file()` answers `false` when the
            // read fails, so their fallback type must carry that arm too: the checker declares
            // the union, and a builtin whose EIR and checker types disagree miscompiles rather
            // than failing to build. This is the authority that is easy to forget, because a
            // SYNTHESIZED call has no call-site type to fall back on — leaving `fgetcsv()` here
            // made `SplFileObject::fgetcsv()` read the boxed cell as a raw pointer.
            RuntimeFnId::Fgetcsv | RuntimeFnId::File => PhpType::Union(vec![
                PhpType::Array(Box::new(PhpType::Str)),
                PhpType::False,
            ]),
            RuntimeFnId::ClassAttributeNames
            | RuntimeFnId::BcDivmod | RuntimeFnId::BcNumberDivmod
            | RuntimeFnId::Explode
            | RuntimeFnId::Glob
            | RuntimeFnId::Scandir
            | RuntimeFnId::SplClasses
            | RuntimeFnId::StrGetcsv => PhpType::Array(Box::new(PhpType::Str)),
            RuntimeFnId::ClassGetAttributes => PhpType::Array(Box::new(PhpType::Object(
                "ReflectionAttribute".to_string(),
            ))),
            RuntimeFnId::ElephcPharListEntries => PhpType::Array(Box::new(PhpType::Str)),
            RuntimeFnId::OpensslGetCipherMethods => PhpType::Array(Box::new(PhpType::Str)),
            RuntimeFnId::PregSplit => PhpType::Array(Box::new(PhpType::Mixed)),
            RuntimeFnId::Range => PhpType::Array(Box::new(PhpType::Int)),
            _ => declared.clone(),
        }
    }

    /// Reports whether a checked call-site result type is a valid EIR layout for these operands.
    ///
    /// `BuiltinResultType::Checked` replays the type the checker recorded for one call site, and the
    /// checker knows more about a value than EIR does in two routine cases: call-site specialization
    /// narrows an untyped parameter (`function top($scores)`) that
    /// `eir_signature_with_php_param_contracts` still lowers under the boxed-`Mixed` ABI contract,
    /// and a builtin whose EIR result was widened to `array<mixed>` keeps its precise checker type
    /// in the variable that receives it. A runtime function that COPIES an argument's element layout
    /// into its result must therefore re-derive that layout from the EIR-visible argument types.
    /// Taking the checker's narrower type would describe an array of raw payload pointers where the
    /// helper really produced boxed `Mixed` cells, and every later element read would misinterpret
    /// them.
    ///
    /// `array_slice()` and `array_splice()` are the only such targets today, because they are the
    /// only copying array helpers with a boxed-`Mixed` lowering; every other runtime function
    /// accepts the checked type unchanged. The accepted shapes mirror
    /// `require_array_slice_result_type` in the backend: the result element layout must equal the
    /// source element layout, or be the `Mixed` widening the lowering emits explicitly. A non-array checked type is the key-preserving hash form, whose
    /// values carry the source array's runtime value_type header rather than a copied static
    /// element layout, and a source the lowering cannot slice at all is left to the backend so it
    /// reports its own diagnostic. Rejecting here makes the caller fall back to
    /// `fallback_result_type`, the representation-safe layout the boxed-`Mixed` lowering builds.
    pub fn checked_result_type_fits_operands(
        self,
        arg_types: &[crate::types::PhpType],
        checked: &crate::types::PhpType,
    ) -> bool {
        use crate::types::PhpType;
        match self {
            // Reversing a boxed source answers with a boxed hash, so a concrete checked shape only
            // fits a concrete source. A local that a `global` somewhere binds to program storage
            // is checked by its concrete assignments but LOADED as a boxed `Mixed` cell, and the
            // checker's `array<int>` there refused the boxed reversal outright.
            RuntimeFnId::ArrayReverse => !(matches!(
                arg_types.first().map(PhpType::codegen_repr),
                Some(PhpType::Mixed | PhpType::Union(_))
            ) && matches!(
                checked.codegen_repr(),
                PhpType::Array(_) | PhpType::AssocArray { .. }
            )),
            // An indexed source slices to a list, or to an integer-keyed hash under a literal
            // `preserve_keys`, and a boxed source answers with the boxed PHP array. A checked hash
            // outside those shapes describes some other operand: a call-site-specialized untyped
            // parameter, or the two slices the `func_get_args()` rewrite nests under one span,
            // which then read each other's checked type.
            RuntimeFnId::ArraySlice
                if matches!(
                    (arg_types.first().map(PhpType::codegen_repr), checked.codegen_repr()),
                    (Some(PhpType::Array(_)), PhpType::AssocArray { key, .. }) if *key != PhpType::Int
                ) || matches!(
                    (arg_types.first().map(PhpType::codegen_repr), checked.codegen_repr()),
                    (Some(PhpType::Mixed | PhpType::Union(_)), PhpType::AssocArray { .. })
                ) =>
            {
                false
            }
            // The boxed merge helper writes Mixed cells into an ordinary hash. The checker's
            // concrete array shape describes the logical values, not that storage, so the
            // backend must derive its own Mixed-valued hash type.
            RuntimeFnId::ArrayMerge
                if arg_types.iter().any(|ty| {
                    matches!(
                        ty.codegen_repr(),
                        PhpType::AssocArray { .. } | PhpType::Mixed
                    )
                }) && matches!(
                    checked.codegen_repr(),
                    PhpType::Array(_) | PhpType::AssocArray { .. }
                ) =>
            {
                false
            }
            // A Mixed-valued hash stores boxed cells, so `array_values()` must derive its
            // element storage from the operand, not from the checker's narrower logical type.
            RuntimeFnId::ArrayValues
                if matches!(
                    arg_types.first().map(PhpType::codegen_repr),
                    Some(PhpType::AssocArray { value, .. }) if value.codegen_repr() == PhpType::Mixed
                ) && matches!(checked.codegen_repr(), PhpType::Array(_)) =>
            {
                false
            }
            RuntimeFnId::ArraySlice | RuntimeFnId::ArraySplice => {
                let PhpType::Array(result_element) = checked.codegen_repr() else {
                    return true;
                };
                let source_element = match arg_types.first().map(PhpType::codegen_repr) {
                    Some(PhpType::Mixed | PhpType::Union(_)) => PhpType::Mixed,
                    Some(PhpType::Array(element)) => element.codegen_repr(),
                    _ => return true,
                };
                let result_element = result_element.codegen_repr();
                result_element == source_element || result_element == PhpType::Mixed
            }
            _ => true,
        }
    }

    /// Refines the first-class callable ABI where the direct PHP signature is broader.
    pub fn refine_first_class_callable_sig(self, sig: &mut crate::types::FunctionSig) {
        use crate::types::PhpType;
        match self {
            RuntimeFnId::CloneWith => {
                // A first-class invocation can carry a runtime Mixed value that must be checked
                // before any clone is allocated or hook is invoked. Keep the public builtin
                // contract typed as array while widening only the callable ABI.
                set_callable_param_type(sig, 1, PhpType::Mixed);
            }
            RuntimeFnId::Getenv => {
                // Preserve null in both direct operands and generated callable wrappers.
                if let Some((_, name_ty)) = sig.params.get_mut(0) {
                    *name_ty = PhpType::Union(vec![PhpType::Str, PhpType::Void]);
                }
            }
            RuntimeFnId::GetHtmlTranslationTable => {
                // Every route receives the helper's hash of strings; the registry's plain
                // `array` would have an FCC wrapper box it as a hash of boxed values.
                sig.return_type = PhpType::AssocArray {
                    key: Box::new(PhpType::Str),
                    value: Box::new(PhpType::Str),
                };
            }
            RuntimeFnId::Strtok | RuntimeFnId::VersionCompare | RuntimeFnId::HttpBuildQuery => {
                // `strtok($string, null)` continues the held string, a null `$operator`
                // asks for the three-way result and a null `$arg_separator` selects the
                // default one: null is not the empty string for any of them.
                let nullable = if self == RuntimeFnId::Strtok { 1 } else { 2 };
                if let Some((_, ty)) = sig.params.get_mut(nullable) {
                    *ty = PhpType::Union(vec![PhpType::Str, PhpType::Void]);
                }
            }
            RuntimeFnId::PregReplaceCallback => {
                if let Some((_, callback_ty)) = sig.params.get_mut(1) {
                    *callback_ty = PhpType::Callable;
                }
            }
            RuntimeFnId::ArrayUdiff | RuntimeFnId::ArrayUintersect
            | RuntimeFnId::ArrayDiffUkey
            | RuntimeFnId::ArrayIntersectUkey
            | RuntimeFnId::ArrayDiffUassoc
            | RuntimeFnId::ArrayIntersectUassoc
            | RuntimeFnId::ArrayUdiffAssoc
            | RuntimeFnId::ArrayUintersectAssoc
            | RuntimeFnId::ArrayUdiffUassoc
            | RuntimeFnId::ArrayUintersectUassoc
            | RuntimeFnId::ArrayChangeKeyCase => {
                // Every invocation route receives the same owned hash-capable Mixed cell.
                // Do not let an FCC wrapper narrow that ABI to a packed Array<Mixed> pointer.
                sig.return_type = PhpType::php_array();
            }
            RuntimeFnId::ZvalPack | RuntimeFnId::ElephcZvalPack => {
                if let Some((_, value_ty)) = sig.params.get_mut(0) {
                    *value_ty = PhpType::Mixed;
                }
                sig.return_type = PhpType::Pointer(None);
            }
            RuntimeFnId::ZvalUnpack | RuntimeFnId::ElephcZvalUnpack => {
                if let Some((_, zval_ty)) = sig.params.get_mut(0) {
                    *zval_ty = PhpType::Pointer(None);
                }
                sig.return_type = PhpType::Mixed;
            }
            RuntimeFnId::ZvalType => {
                if let Some((_, zval_ty)) = sig.params.get_mut(0) {
                    *zval_ty = PhpType::Pointer(None);
                }
                sig.return_type = PhpType::Int;
            }
            RuntimeFnId::ZvalFree | RuntimeFnId::ElephcZvalFree => {
                if let Some((_, zval_ty)) = sig.params.get_mut(0) {
                    *zval_ty = PhpType::Pointer(None);
                }
                sig.return_type = PhpType::Void;
            }
            // The wrapper takes the raw buffer handle, whatever the element type: `buffer<mixed>`
            // is the internal any-buffer shape (no program can declare it) that
            // `types_compatible` accepts for every `buffer<T>` argument. `buffer_ptr(...)`
            // answers the untyped `ptr` for every buffer, since the callable has no call-site
            // element type to refine it to `ptr<T>`.
            RuntimeFnId::BufferLen => {
                if let Some((_, buffer_ty)) = sig.params.get_mut(0) {
                    *buffer_ty = PhpType::Buffer(Box::new(PhpType::Mixed));
                }
                sig.return_type = PhpType::Int;
            }
            RuntimeFnId::BufferPtr => {
                if let Some((_, buffer_ty)) = sig.params.get_mut(0) {
                    *buffer_ty = PhpType::Buffer(Box::new(PhpType::Mixed));
                }
                sig.return_type = PhpType::Pointer(None);
            }
            _ => {}
        }
    }

    /// Refines the PHP-ABI wrapper signature required by this runtime implementation.
    pub fn refine_runtime_callable_wrapper_sig(self, sig: &mut crate::types::FunctionSig) {
        use crate::types::PhpType;
        if self.uses_mbstring_runtime() {
            for (_, ty) in &mut sig.params { *ty = PhpType::Mixed; }
            sig.declared_params = vec![true; sig.params.len()];
            return;
        }
        match self {
            RuntimeFnId::MemoryGetUsage | RuntimeFnId::MemoryGetPeakUsage => {
                // Preserve dynamic flags until the builtin can reject non-scalar values.
                set_callable_param_type(sig, 0, PhpType::Mixed);
            }
            RuntimeFnId::Count => truncate_callable_params(sig, 1),
            RuntimeFnId::CloneWith => {
                set_callable_param_type(sig, 0, PhpType::Mixed);
                // Dynamic callable arguments reach the runtime before their PHP parameter type
                // is known. Preserve the value as Mixed so `CloneWith` can raise the catchable
                // second-argument TypeError before allocating a clone or invoking `__clone`.
                set_callable_param_type(sig, 1, PhpType::Mixed);
                sig.return_type = PhpType::Mixed;
            }
            // `array_chunk()`'s `$preserve_keys` picks between nested lists and nested
            // integer-keyed hashes, so the backend needs it as a compile-time literal. A dynamic
            // callable wrapper receives runtime parameters, so the flag is dropped from the
            // wrapper ABI exactly like `count()`'s `$mode`. `array_reverse()` and `array_slice()`
            // keep every parameter: their wrappers take a boxed source, whose result is the boxed
            // PHP array whatever the flag says, so the boxed lowering reads `$preserve_keys` at
            // runtime (the invoker converts a dynamic argument with PHP truthiness for the `bool`
            // parameter). `array_slice()`'s return type is pinned to that boxed PHP array,
            // because the wrapper has no per-call-site checked type to read.
            RuntimeFnId::ArrayChunk => truncate_callable_params(sig, 2),
            // `similar_text()` stores `$percent` into the caller's variable, which a wrapper's
            // parameter is not: a dynamic call counts the matching bytes of its two strings.
            RuntimeFnId::SimilarText => truncate_callable_params(sig, 2),
            // `exec()`, `system()` and `passthru()` store their outputs the same way, and box
            // their `string|false` and `?false`.
            RuntimeFnId::Exec | RuntimeFnId::System | RuntimeFnId::Passthru => {
                truncate_callable_params(sig, 1);
                sig.return_type = PhpType::Mixed;
            }
            RuntimeFnId::ArraySlice => sig.return_type = PhpType::php_array(),
            // The contract's `?array` converts to a bare array; the helper boxes null or an array.
            RuntimeFnId::ErrorGetLast => sig.return_type = PhpType::Mixed,
            // The `Throwable|string|null` description reaches the helper boxed, which tells the
            // three apart and refuses the rest with php's TypeError.
            RuntimeFnId::Assert => set_callable_param_type(sig, 1, PhpType::Mixed),
            // `getopt()` stores `$rest_index` into the caller's variable, which a wrapper's
            // parameter is not; its `array|false` is the boxed result.
            RuntimeFnId::Getopt => {
                truncate_callable_params(sig, 2);
                sig.return_type = PhpType::Mixed;
            }
            // The highlighters answer `true`, their text or `false` by the run-time `$return`, so
            // a wrapper boxes the answer. Their wrappers, and `php_strip_whitespace()`'s, bind the
            // arguments themselves, left to right and by the caller's `strict_types`, as
            // `parse_ini_string()`'s do below: a `string` or `bool` slot would let the invoker
            // cast what php refuses (an array, an object) before the lowering could throw.
            RuntimeFnId::HighlightString | RuntimeFnId::HighlightFile | RuntimeFnId::ShowSource => {
                sig.return_type = PhpType::Mixed;
                for index in [0, 1] {
                    set_callable_param_type(sig, index, PhpType::Mixed);
                    if let Some(type_expr) = sig.param_type_exprs.get_mut(index) {
                        *type_expr = None;
                    }
                }
            }
            RuntimeFnId::PhpStripWhitespace => {
                set_callable_param_type(sig, 0, PhpType::Mixed);
                if let Some(type_expr) = sig.param_type_exprs.get_mut(0) {
                    *type_expr = None;
                }
            }
            // `get_browser()` boxes its `object|array|false`, and its wrapper binds `?string`
            // and `bool` itself, as the highlighters' do.
            RuntimeFnId::GetBrowser => {
                sig.return_type = PhpType::Mixed;
                for index in [0, 1] {
                    set_callable_param_type(sig, index, PhpType::Mixed);
                    if let Some(type_expr) = sig.param_type_exprs.get_mut(index) {
                        *type_expr = None;
                    }
                }
            }
            // `parse_ini_string()` and `parse_ini_file()` box their `array|false`, and their
            // wrappers bind the three arguments themselves, left to right and by the caller's
            // `strict_types`, as `set_time_limit()`'s does below.
            RuntimeFnId::ParseIniString | RuntimeFnId::ParseIniFile => {
                sig.return_type = PhpType::Mixed;
                for index in [0, 1, 2] {
                    set_callable_param_type(sig, index, PhpType::Mixed);
                    if let Some(type_expr) = sig.param_type_exprs.get_mut(index) {
                        *type_expr = None;
                    }
                }
            }
            RuntimeFnId::ArraySum | RuntimeFnId::ArrayProduct => {
                set_callable_param_type(sig, 0, PhpType::php_array());
                sig.return_type = PhpType::Mixed;
            }
            RuntimeFnId::Clamp => {
                set_callable_param_type(sig, 0, PhpType::Int);
                set_callable_param_type(sig, 1, PhpType::Int);
                set_callable_param_type(sig, 2, PhpType::Int);
                sig.return_type = PhpType::Int;
            }
            RuntimeFnId::Sort
            | RuntimeFnId::Rsort
            | RuntimeFnId::Shuffle
            | RuntimeFnId::Natsort
            | RuntimeFnId::Natcasesort
            | RuntimeFnId::Asort
            | RuntimeFnId::Arsort => {
                set_callable_param_type(sig, 0, PhpType::Array(Box::new(PhpType::Int)));
            }
            // The wrapper binds `$seconds` itself, by the caller's `strict_types`: an `int` slot
            // would let the invoker cast `false` to 0 before a strict caller could refuse it.
            RuntimeFnId::SetTimeLimit => {
                set_callable_param_type(sig, 0, PhpType::Mixed);
                if let Some(type_expr) = sig.param_type_exprs.get_mut(0) {
                    *type_expr = None;
                }
            }
            // `getrusage()` binds `$mode` the same way, and it and `sys_getloadavg()` box their
            // `array|false`.
            RuntimeFnId::Getrusage => {
                sig.return_type = PhpType::Mixed;
                set_callable_param_type(sig, 0, PhpType::Mixed);
                if let Some(type_expr) = sig.param_type_exprs.get_mut(0) {
                    *type_expr = None;
                }
            }
            RuntimeFnId::SysGetloadavg => sig.return_type = PhpType::Mixed,
            // `nl_langinfo()` binds `$item` like `getrusage()`'s `$mode` and boxes its
            // `string|false`; `localeconv()` boxes its array.
            RuntimeFnId::NlLanginfo => {
                sig.return_type = PhpType::Mixed;
                set_callable_param_type(sig, 0, PhpType::Mixed);
                if let Some(type_expr) = sig.param_type_exprs.get_mut(0) {
                    *type_expr = None;
                }
            }
            RuntimeFnId::Localeconv => sig.return_type = PhpType::Mixed,
            // `time_nanosleep()` binds both `int`s and `time_sleep_until()` its `float` the same
            // way; `time_nanosleep()` boxes its `array|bool`.
            RuntimeFnId::TimeNanosleep | RuntimeFnId::TimeSleepUntil => {
                if self == RuntimeFnId::TimeNanosleep {
                    sig.return_type = PhpType::Mixed;
                }
                for index in 0..sig.params.len() {
                    set_callable_param_type(sig, index, PhpType::Mixed);
                    if let Some(type_expr) = sig.param_type_exprs.get_mut(index) {
                        *type_expr = None;
                    }
                }
            }
            // `chroot()`, `cli_set_process_title()` and `dir()` bind their `string` the same way.
            RuntimeFnId::Chroot | RuntimeFnId::CliSetProcessTitle | RuntimeFnId::Dir => {
                set_callable_param_type(sig, 0, PhpType::Mixed);
                if let Some(type_expr) = sig.param_type_exprs.get_mut(0) {
                    *type_expr = None;
                }
            }
            // `cli_get_process_title()` boxes its `?string`.
            RuntimeFnId::CliGetProcessTitle => sig.return_type = PhpType::Mixed,
            // `openlog()`, `syslog()` and `mail()` bind every parameter the same way.
            RuntimeFnId::Openlog | RuntimeFnId::Syslog | RuntimeFnId::Mail => {
                for index in 0..sig.params.len() {
                    set_callable_param_type(sig, index, PhpType::Mixed);
                    if let Some(type_expr) = sig.param_type_exprs.get_mut(index) {
                        *type_expr = None;
                    }
                }
            }
            _ => {}
        }
    }

    /// Returns whether this target's callable wrapper binds its arguments by the caller's
    /// `strict_types`, read from the descriptor invoker's hidden invocation-scope word.
    ///
    /// Such a wrapper receives the PHP arguments unconverted, as `mixed`, and lowers the builtin
    /// once per mode. A runtime-selected `$f(false)` in a strict file then throws `TypeError`
    /// like PHP, while a callback an internal function such as `array_map()` invokes stays
    /// coercive, because those runtimes pass a weak scope.
    pub const fn callable_wrapper_reads_caller_strict_types(self) -> bool {
        matches!(
            self,
            RuntimeFnId::SetTimeLimit
                | RuntimeFnId::Getrusage
                | RuntimeFnId::NlLanginfo
                | RuntimeFnId::TimeNanosleep
                | RuntimeFnId::TimeSleepUntil
                | RuntimeFnId::Chroot
                | RuntimeFnId::Dir
                | RuntimeFnId::CliSetProcessTitle
                | RuntimeFnId::Openlog
                | RuntimeFnId::Syslog
                | RuntimeFnId::Mail
                | RuntimeFnId::ParseIniString
                | RuntimeFnId::ParseIniFile
                | RuntimeFnId::HighlightString
                | RuntimeFnId::HighlightFile
                | RuntimeFnId::ShowSource
                | RuntimeFnId::PhpStripWhitespace
                | RuntimeFnId::GetBrowser
        )
    }

    /// Returns whether this target's lowering binds every argument itself, left to right by
    /// PHP's parameter rules at run time, from the caller's values
    /// (`BuiltinArgumentLowering::PreserveValues`, or the shared scalar guards that
    /// `time_nanosleep()` binds its two operands with).
    ///
    /// A static callable's compile-time type guard leaves such a call to that binding, so the
    /// first argument PHP refuses is the one named, after the conversions before it ran. That
    /// binding reads an object (its `Stringable` test, `__toString()`, its runtime class name)
    /// from a boxed value, so an object argument reaches it boxed even when its class is known
    /// statically.
    pub const fn binds_arguments_at_runtime(self) -> bool {
        matches!(
            self,
            RuntimeFnId::ParseIniString
                | RuntimeFnId::ParseIniFile
                | RuntimeFnId::HighlightString
                | RuntimeFnId::HighlightFile
                | RuntimeFnId::ShowSource
                | RuntimeFnId::PhpStripWhitespace
                | RuntimeFnId::TimeNanosleep
                | RuntimeFnId::TimeSleepUntil
                | RuntimeFnId::Chroot
                | RuntimeFnId::CliSetProcessTitle
                | RuntimeFnId::Dir
                | RuntimeFnId::Openlog
                | RuntimeFnId::Syslog
                | RuntimeFnId::GetBrowser
                | RuntimeFnId::Mail
        )
    }

    /// Returns the conservative observable effects for this typed backend operation.
    pub const fn effects(self) -> crate::ir::Effects {
        if self.uses_mbstring_runtime() {
            // Parameter conversion can invoke Stringable methods and destructors. Their
            // global writes are observable; nested I/O keeps its own monitoring policy.
            return crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::REFCOUNT_OP.bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            );
        }
        match self {
            // User constructors and setters have arbitrary PHP effects. Their nested I/O is monitored separately.
            RuntimeFnId::ElephcPgRuntimeFetch => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            ),
            // Typed row fields can coerce with a deprecation and invoke a user error handler.
            RuntimeFnId::ElephcPgHydrateProperty => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits() | crate::ir::Effects::WRITES_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits() | crate::ir::Effects::REFCOUNT_OP.bits()
                    | crate::ir::Effects::MAY_WARN.bits() | crate::ir::Effects::MAY_THROW.bits(),
            ),
            RuntimeFnId::ElephcPgLegacyHandle | RuntimeFnId::ElephcPgWeakConnection => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::READS_HEAP.bits() | crate::ir::Effects::WRITES_HEAP.bits()
                | crate::ir::Effects::ALLOC_HEAP.bits() | crate::ir::Effects::WRITES_GLOBAL.bits()
                | crate::ir::Effects::MAY_THROW.bits(),
            ),
            // Invalid `..` charlists emit PHP warnings and can invoke a user error handler.
            RuntimeFnId::Chop
            | RuntimeFnId::Ltrim
            | RuntimeFnId::Rtrim
            | RuntimeFnId::Trim
            | RuntimeFnId::Addcslashes => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_HEAP.bits()
                        | crate::ir::Effects::ALLOC_HEAP.bits()
                        | crate::ir::Effects::MAY_WARN.bits()
                        | crate::ir::Effects::MAY_THROW.bits(),
                )
            }
            RuntimeFnId::MbDetectOrderSingle => RuntimeFnId::MbDetectOrder.effects(),
            // Persistent web requests retire the preceding ambient context owner on replacement.
            // Captured objects can run destructors, mutate globals, and throw during that release.
            RuntimeFnId::StreamContextCreate | RuntimeFnId::StreamContextSetDefault
            | RuntimeFnId::StreamContextSetParams | RuntimeFnId::StreamContextSetOption
            => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            ),
            RuntimeFnId::TokenizerErrorLocation => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits() | crate::ir::Effects::WRITES_HEAP.bits(),
            ),
            // Clone hooks and property hooks can execute arbitrary user code. I/O effects are
            // attributed to the nested operation that performs them.
            RuntimeFnId::CloneWith => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            ),
            RuntimeFnId::ArrayMultisort => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::REFCOUNT_OP.bits()
                    | crate::ir::Effects::MAY_THROW.bits()
                    | crate::ir::Effects::MAY_FATAL.bits(),
            ),
            // Callback results and snapshots can run destructors independently of the callback body.
            // Keep every observable callback effect, but classify I/O at the nested runtime
            // boundary that performs it, not at the surrounding array operation.
            RuntimeFnId::ArrayFilter | RuntimeFnId::ArrayFind | RuntimeFnId::ArrayFindKey | RuntimeFnId::ArrayAny
            | RuntimeFnId::ArrayAll | RuntimeFnId::ArrayReduce | RuntimeFnId::ArrayUdiff
            | RuntimeFnId::ArrayUintersect | RuntimeFnId::ArrayWalk
            | RuntimeFnId::ArrayDiffUkey
            | RuntimeFnId::ArrayIntersectUkey
            | RuntimeFnId::ArrayDiffUassoc
            | RuntimeFnId::ArrayIntersectUassoc
            | RuntimeFnId::ArrayUdiffAssoc
            | RuntimeFnId::ArrayUintersectAssoc
            | RuntimeFnId::ArrayUdiffUassoc
            | RuntimeFnId::ArrayUintersectUassoc
            | RuntimeFnId::ArrayWalkRecursive => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            ),
            // Unsupported entries can invoke arbitrary warning handlers, including
            // mutation of globals and destruction of the replaced source array.
            RuntimeFnId::ArraySum | RuntimeFnId::ArrayProduct => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            ),
            // Both transfer drivers may invoke arbitrary PHP callbacks. Keep the
            // callback-capable conservative set, then preserve their typed network and
            // blocking distinctions so optimizer and monitoring consumers agree.
            RuntimeFnId::CurlEasyPerform => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::REFCOUNT_OP.bits()
                    & !crate::ir::Effects::WRITES_GLOBAL.bits(),
            ),
            RuntimeFnId::CurlMultiExec => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::REFCOUNT_OP.bits()
                    & !crate::ir::Effects::WRITES_GLOBAL.bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits(),
            ),
            RuntimeFnId::CurlEasyUpkeep | RuntimeFnId::CurlMultiSelect => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_HEAP.bits()
                        | crate::ir::Effects::WRITES_HEAP.bits()
                        | crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::WRITES_PROCESS.bits()
                    | crate::ir::Effects::MAY_WARN.bits()
                    | crate::ir::Effects::BLOCKING_IO.bits()
                        | crate::ir::Effects::NETWORK_IO.bits(),
                )
            }
            RuntimeFnId::BcScale => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::WRITES_PROCESS.bits()
                    | crate::ir::Effects::MAY_THROW.bits(),
            ),
            RuntimeFnId::BcComp | RuntimeFnId::BcNumberComp => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::MAY_THROW.bits(),
            ),
            RuntimeFnId::BcAdd | RuntimeFnId::BcNumberAdd
            | RuntimeFnId::BcCeil | RuntimeFnId::BcNumberCeil | RuntimeFnId::BcNumberCreate
            | RuntimeFnId::BcDiv | RuntimeFnId::BcNumberDiv
            | RuntimeFnId::BcDivmod | RuntimeFnId::BcNumberDivmod
            | RuntimeFnId::BcFloor | RuntimeFnId::BcNumberFloor
            | RuntimeFnId::BcMod | RuntimeFnId::BcNumberMod
            | RuntimeFnId::BcMul | RuntimeFnId::BcNumberMul
            | RuntimeFnId::BcPow | RuntimeFnId::BcNumberPow
            | RuntimeFnId::BcPowmod | RuntimeFnId::BcNumberPowmod
            | RuntimeFnId::BcRound | RuntimeFnId::BcNumberRound
            | RuntimeFnId::BcSqrt | RuntimeFnId::BcNumberSqrt
            | RuntimeFnId::BcSub | RuntimeFnId::BcNumberSub => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::MAY_THROW.bits(),
            ),
            RuntimeFnId::ArrayMerge | RuntimeFnId::ArrayReverse | RuntimeFnId::ArrayValues => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::REFCOUNT_OP.bits()
                    | crate::ir::Effects::MAY_THROW.bits()
                    | crate::ir::Effects::MAY_FATAL.bits(),
            ),
            // String conversions, flip warnings and cleanup destructors may execute
            // arbitrary PHP. Discarded calls must retain these observable effects.
            // I/O inside those callbacks is monitored at its own runtime boundary;
            // the join itself does not perform a network or blocking operation.
            RuntimeFnId::Implode | RuntimeFnId::Join | RuntimeFnId::ArrayFlip | RuntimeFnId::StripTags
            | RuntimeFnId::ArrayChangeKeyCase => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            ),
            RuntimeFnId::Abs |
            RuntimeFnId::Acos |
            RuntimeFnId::Acosh |
            RuntimeFnId::ArrayColumn |
            RuntimeFnId::ArrayDiff |
            RuntimeFnId::ArrayDiffAssoc |
            RuntimeFnId::ArrayDiffKey |
            RuntimeFnId::ArrayFillKeys |
            RuntimeFnId::ArrayIntersect |
            RuntimeFnId::ArrayIntersectAssoc |
            RuntimeFnId::ArrayIntersectKey |
            RuntimeFnId::ArrayIsList |
            RuntimeFnId::ArrayKeyExists |
            RuntimeFnId::ArrayMergeRecursive |
            RuntimeFnId::ArrayReplace |
            RuntimeFnId::ArrayReplaceRecursive |
            RuntimeFnId::ArraySearch |
            RuntimeFnId::ArraySlice |
            RuntimeFnId::ArrayUnique |
            RuntimeFnId::Asin |
            RuntimeFnId::Asinh |
            RuntimeFnId::Atan |
            // `base64_decode()` only reads the subject's bytes and writes its answer into a
            // fresh concat reservation; even `$strict = true` reports a bad character as a
            // plain `false` return rather than a diagnostic, so nothing observable is lost
            // when an unused call is eliminated.
            RuntimeFnId::Base64Decode |
            RuntimeFnId::Atan2 |
            RuntimeFnId::Atanh |
            RuntimeFnId::Ceil |
            RuntimeFnId::Chr |
            RuntimeFnId::Cos |
            RuntimeFnId::Cosh |
            RuntimeFnId::Crc32 |
            RuntimeFnId::Bindec |
            RuntimeFnId::Decbin |
            RuntimeFnId::Dechex |
            RuntimeFnId::Decoct |
            RuntimeFnId::Deg2rad |
            RuntimeFnId::Exp |
            RuntimeFnId::Expm1 |
            RuntimeFnId::Fdiv |
            RuntimeFnId::Floor |
            RuntimeFnId::Fmod |
            RuntimeFnId::Fpow |
            RuntimeFnId::GetResourceId |
            RuntimeFnId::GetResourceType |
            RuntimeFnId::Gettype |
            RuntimeFnId::GraphemeStrrev |
            RuntimeFnId::HashAlgos |
            RuntimeFnId::HashEquals |
            RuntimeFnId::HtmlEntityDecode |
            RuntimeFnId::Htmlentities |
            RuntimeFnId::Htmlspecialchars |
            RuntimeFnId::HtmlspecialcharsDecode |
            RuntimeFnId::Hexdec |
            RuntimeFnId::Hypot |
            RuntimeFnId::InetNtop |
            RuntimeFnId::InetPton |
            RuntimeFnId::Ip2long |
            RuntimeFnId::IsFinite |
            RuntimeFnId::IsInfinite |
            RuntimeFnId::IsNan |
            RuntimeFnId::IsNumeric |
            RuntimeFnId::Lcfirst |
            RuntimeFnId::Log |
            RuntimeFnId::Log10 |
            RuntimeFnId::Log1p |
            RuntimeFnId::Log2 |
            RuntimeFnId::Long2ip |
            RuntimeFnId::Md5 |
            RuntimeFnId::Crypt |
            RuntimeFnId::NumberFormat |
            RuntimeFnId::Octdec |
            RuntimeFnId::Ord |
            RuntimeFnId::Pi |
            RuntimeFnId::Pow |
            RuntimeFnId::Rad2deg |
            RuntimeFnId::Sha1 |
            RuntimeFnId::Sin |
            RuntimeFnId::Sinh |
            RuntimeFnId::Sqrt |
            RuntimeFnId::StrContains |
            RuntimeFnId::StrEndsWith |
            RuntimeFnId::StrIreplace |
            RuntimeFnId::StrReplace |
            RuntimeFnId::StrStartsWith |
            RuntimeFnId::Strcasecmp |
            RuntimeFnId::Strcmp |
            RuntimeFnId::Stristr |
            RuntimeFnId::Levenshtein |
            RuntimeFnId::Hebrev |
            RuntimeFnId::SimilarText |
            RuntimeFnId::Strrchr |
            RuntimeFnId::Strspn |
            RuntimeFnId::Strcspn |
            RuntimeFnId::Strnatcmp |
            RuntimeFnId::Strnatcasecmp |
            RuntimeFnId::Strstr |
            RuntimeFnId::Substr |
            RuntimeFnId::SubstrReplace |
            RuntimeFnId::Tan |
            RuntimeFnId::Tanh |
            RuntimeFnId::Ucfirst |
            RuntimeFnId::Ucwords => crate::ir::Effects::empty(),
            // A ctype call on a non-string argument emits the php-src 8.1+ deprecation
            // naming that argument's runtime type, which can enter a user error handler and
            // throw. `prepare_call_site` therefore has to publish the caller location before
            // the call; the pure string path still performs no observable work.
            RuntimeFnId::CtypeAlnum
            | RuntimeFnId::CtypeAlpha
            | RuntimeFnId::CtypeCntrl
            | RuntimeFnId::CtypeDigit
            | RuntimeFnId::CtypeGraph
            | RuntimeFnId::CtypeLower
            | RuntimeFnId::CtypePrint
            | RuntimeFnId::CtypePunct
            | RuntimeFnId::CtypeSpace
            | RuntimeFnId::CtypeUpper
            | RuntimeFnId::CtypeXdigit => crate::ir::Effects::MAY_WARN,
            // These raise reference PHP's catchable `ValueError` for out-of-range
            // arguments (`array_chunk()` non-positive length, `array_combine()` length
            // mismatch, `clamp()` inverted bounds,
            // `array_fill()` negative count, `array_pad()` oversized length, `explode()`
            // empty separator, `str_pad()` empty pad string or bad pad type,
            // `str_repeat()` negative count, `str_split()` non-positive length,
            // `str_word_count()` unknown format, `count_chars()` unknown mode,
            // `range()` zero/negative/oversized `$step`, `round()` unknown rounding mode,
            // `strncmp()`/`strncasecmp()` negative compare length,
            // `strpos()`/`strrpos()`/`stripos()`/`strripos()` `$offset` outside the haystack,
            // `strpbrk()` empty character set, `substr_count()` empty needle or out-of-subject offset/length,
            // `wordwrap()` empty break or zero cutting width, `min()`/`max()` over an
            // empty array, `parse_url()` unknown `$component` identifier), so they must not
            // be treated
            // as removable pure calls: dead-code elimination would drop the diagnostic, and
            // the try-prefix hoist would move the call out of the `try` that must catch it.
            RuntimeFnId::ArrayChunk
            | RuntimeFnId::ArrayCombine
            | RuntimeFnId::ArrayFill
            | RuntimeFnId::CountChars
            | RuntimeFnId::ArrayPad
            | RuntimeFnId::Clamp
            | RuntimeFnId::Explode
            | RuntimeFnId::Max
            | RuntimeFnId::Min
            | RuntimeFnId::Range
            | RuntimeFnId::Round
            | RuntimeFnId::StrPad
            | RuntimeFnId::StrRepeat
            | RuntimeFnId::StrSplit
            | RuntimeFnId::Strpbrk
            | RuntimeFnId::StrWordCount
            | RuntimeFnId::Strncasecmp
            | RuntimeFnId::Strncmp
            | RuntimeFnId::Stripos
            | RuntimeFnId::Strpos
            | RuntimeFnId::Strripos
            | RuntimeFnId::Strrpos
            | RuntimeFnId::SubstrCompare
            | RuntimeFnId::VersionCompare
            | RuntimeFnId::StrIncrement
            | RuntimeFnId::Metaphone
            | RuntimeFnId::StrDecrement
            | RuntimeFnId::SubstrCount
            | RuntimeFnId::BaseConvert
            | RuntimeFnId::ChunkSplit
            | RuntimeFnId::ParseUrl
            | RuntimeFnId::Wordwrap => crate::ir::Effects::MAY_THROW,
            RuntimeFnId::FunctionExists
            | RuntimeFnId::Defined
            | RuntimeFnId::JsonLastError
            | RuntimeFnId::JsonLastErrorMsg
            | RuntimeFnId::PregLastError
            | RuntimeFnId::PregLastErrorMsg
            | RuntimeFnId::DateDefaultTimezoneGet
            | RuntimeFnId::ObGetLevel
            // `setlocale()` changes what `strcoll()` answers, so it is not a pure function.
            | RuntimeFnId::Strcoll => crate::ir::Effects::READS_GLOBAL,
            // `error_get_last()` reads the error the diagnostic paths recorded and boxes a
            // fresh array of copies; `error_clear_last()` frees those copies.
            RuntimeFnId::ErrorGetLast => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::REFCOUNT_OP.bits(),
            ),
            // `getopt()` reads the process arguments, publishes where it stopped, and builds a
            // fresh array. Converting a long option to string runs `__toString()` or a warning
            // handler, arbitrary PHP that can throw, as `implode()`'s conversions do; the parse
            // itself performs no network or blocking operation.
            RuntimeFnId::Getopt => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            ),
            RuntimeFnId::GetoptRestIndex | RuntimeFnId::ExecStatus => crate::ir::Effects::READS_GLOBAL,
            // Taking the array clears the word it waited in.
            RuntimeFnId::ExecOutput => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::WRITES_GLOBAL.bits(),
            ),
            // The guard reads the boxed `$long_options` and throws a new `TypeError`.
            RuntimeFnId::GetoptLongOptionsGuard | RuntimeFnId::ExecOutputInit => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::MAY_THROW.bits(),
            ),
            // Each take reads its data word and clears it.
            RuntimeFnId::GetoptTakeThrow | RuntimeFnId::GetoptTakeLongOptions => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::WRITES_GLOBAL.bits(),
                )
            }
            // Releasing the long options can run any destructor, so the settle runs PHP code as
            // the call does, then it can release the result and throw.
            RuntimeFnId::GetoptSettle => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            ),
            RuntimeFnId::ErrorClearLast => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::WRITES_GLOBAL.bits(),
            ),
            // The ini configuration readers box a fresh answer: `get_include_path()` reads the
            // live directive, `get_cfg_var()` the build-time table, `php_ini_*()` nothing.
            RuntimeFnId::GetIncludePath
            | RuntimeFnId::GetCfgVar
            | RuntimeFnId::PhpIniLoadedFile
            | RuntimeFnId::PhpIniScannedFiles => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits(),
            ),
            // `set_include_path()` replaces the runtime's copy of the directive, freeing the
            // previous one, and throws for a NUL byte.
            // The internal `ini_set()` entry moves the same copy and never throws.
            RuntimeFnId::ElephcIniSetIncludePath => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits(),
            ),
            RuntimeFnId::SetIncludePath => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::MAY_THROW.bits(),
            ),
            // The `max_execution_time` reader copies the runtime's text of the directive.
            RuntimeFnId::ElephcIniTimeLimitGet => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits(),
            ),
            // `set_time_limit()` and the internal `ini_set()` entry replace that text and rearm
            // the process CPU timer, so neither may be dropped when its answer is unused.
            RuntimeFnId::ElephcIniTimeLimitSet => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::WRITES_PROCESS.bits(),
            ),
            // zend.assertions guards every compiled `assert()`; the read must stay ordered after
            // the `ini_set()` calls that move it.
            RuntimeFnId::ElephcAssertionsEnabled => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits(),
            ),
            // The assertion directive reader copies the runtime's text of one directive.
            RuntimeFnId::ElephcIniAssertGet => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits(),
            ),
            // The highlight directive reader copies the runtime's text of one directive.
            RuntimeFnId::ElephcIniHighlightGet => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits(),
            ),
            // The writer stores an owned copy of the new text and frees the old one; php-src
            // registers the directives with no handler, so it never warns.
            RuntimeFnId::ElephcIniHighlightSet => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits(),
            ),
            // The writer replaces that text and the parsed value, and warns: the assert.*
            // deprecations, the refused zend.assertions change and its quantity diagnostic.
            // A user error handler may throw from those warnings.
            RuntimeFnId::ElephcIniAssertSet => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::MAY_WARN.bits()
                    | crate::ir::Effects::MAY_THROW.bits(),
            ),
            // A failing `assert()` throws `AssertionError` or its Throwable description, warns,
            // or ends the program under assert.bail; `assert_options()` moves the directives and
            // the stored callback and converts its value to a string, which may warn or throw.
            RuntimeFnId::Assert | RuntimeFnId::AssertOptions => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::REFCOUNT_OP.bits()
                    | crate::ir::Effects::WRITES_PROCESS.bits()
                    | crate::ir::Effects::MAY_WARN.bits()
                    | crate::ir::Effects::MAY_THROW.bits(),
            ),
            // `set_time_limit()` also binds its `int` argument as PHP does: a refused value throws
            // `TypeError` (so the caller links its temporary arguments for release) and a
            // float-string or fractional float emits the precision deprecation first.
            RuntimeFnId::SetTimeLimit => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::WRITES_PROCESS.bits()
                    | crate::ir::Effects::MAY_WARN.bits()
                    | crate::ir::Effects::MAY_THROW.bits(),
            ),
            RuntimeFnId::SplAutoloadExtensions => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits(),
            ),
            RuntimeFnId::SplAutoloadFunctions => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits(),
            ),
            // The clone override guard only reads one hash entry's reference state, and
            // raises the catchable refusal itself when that entry is still a PHP reference.
            RuntimeFnId::ElephcCloneOverrideReferenceGuard => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_HEAP.bits()
                        | crate::ir::Effects::MAY_THROW.bits(),
                )
            }
            RuntimeFnId::GetClass
            | RuntimeFnId::GetParentClass => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_HEAP.bits()
                        | crate::ir::Effects::MAY_THROW.bits(),
                )
            }
            RuntimeFnId::ElephcObjectIsEnum
            | RuntimeFnId::ElephcObjectPropCount
            | RuntimeFnId::ElephcObjectPropName
            | RuntimeFnId::SplObjectId => crate::ir::Effects::READS_HEAP,
            // Array-edge value/key functions read one edge and box it into a fresh
            // Mixed cell (retaining a container payload inside the box). No user code runs and
            // nothing is written, but the result depends on the array's current contents, so
            // the call must never be treated as pure and merged with an earlier read. A `mixed`
            // argument holding no array raises PHP's TypeError, so the call may throw: operands
            // are pinned for unwind and stores before it stay observable by a catch.
            RuntimeFnId::ArrayFirst | RuntimeFnId::ArrayLast
            | RuntimeFnId::ArrayKeyFirst | RuntimeFnId::ArrayKeyLast => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::ALLOC_CONCAT.bits()
                    | crate::ir::Effects::MAY_THROW.bits(),
            ),
            // The runtime script cache is process state: these read it and nothing else,
            // so they must NOT be folded across an include that can move the counters.
            RuntimeFnId::ElephcOpcacheRtScriptField | RuntimeFnId::ElephcOpcacheRtStat => {
                crate::ir::Effects::READS_GLOBAL
            }
            // WRITES, unlike every other `rt_*` reader: it installs a directive on the
            // live cache configuration and answers the value it replaced. Marking it a
            // pure read would let the optimizer fold two `ini_set()` calls into one, or
            // drop one whose result is discarded — which is the common spelling.
            RuntimeFnId::ElephcOpcacheRtSwap => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::WRITES_GLOBAL.bits(),
            ),
            // The live `memory_limit` ceiling is process-wide heap state: every later
            // allocation observes the new value, so this neither folds nor hoists, and it
            // reads the reserved arena capacity to clamp an unlimited request.
            // The diagnostic writer reads `_rt_display_errors` at every warning, so this
            // store must neither fold nor hoist.
            RuntimeFnId::ElephcSetDisplayErrors => crate::ir::Effects::WRITES_GLOBAL,
            // `syslog()` reads `_rt_syslog_filter` at every call, so this store stays put too.
            RuntimeFnId::ElephcSetSyslogFilter => crate::ir::Effects::WRITES_GLOBAL,
            RuntimeFnId::ElephcSetMemoryLimit => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::WRITES_GLOBAL.bits(),
            ),
            // Also a WRITE: it latches a restart on the process-wide cache. Its result is
            // the once-then-false answer `opcache_reset()` reports, so a second call must
            // not be folded into the first.
            RuntimeFnId::ElephcOpcacheRtReset => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::WRITES_GLOBAL.bits(),
            ),
            // Every call allocates a FRESH reflector (php never hands out the same one twice),
            // so two calls must not be folded into one. Its metadata snapshots read the
            // class's live static properties.
            RuntimeFnId::ElephcReflectionClassBuild => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::REFCOUNT_OP.bits(),
            ),
            // The eval twin also builds a fresh reflector per call, and it registers the new
            // identity in the eval reflection registry and can surface an eval-bridge failure.
            RuntimeFnId::ElephcEvalReflectionClassBuild => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::REFCOUNT_OP.bits()
                    | crate::ir::Effects::MAY_THROW.bits()
                    | crate::ir::Effects::MAY_FATAL.bits(),
            ),
            // The three path-taking runtime-tier operations. `is_cached` only reads, but
            // `discard` and `compile` MUTATE the process-wide cache, and neither may be
            // folded away or hoisted: two `opcache_compile_file()` calls on one path are
            // not one call, and a discard between two `is_cached` reads changes the answer.
            // `is_cached` RENEWS the revalidation window on a successful check (and bumps the
            // status generation), and it stats the source. `in_file_cache` reads the disk and
            // REMOVES a stale entry it rejects. Both were declared pure reads.
            RuntimeFnId::ElephcOpcacheRtIsCached => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::READS_FS.bits(),
            ),
            RuntimeFnId::ElephcOpcacheRtInFileCache => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::READS_FS.bits()
                    | crate::ir::Effects::WRITES_FS.bits(),
            ),
            // Both halves of `opcache_invalidate()` also REMOVE the on-disk entry, and the
            // non-forced one stats the source to decide.
            RuntimeFnId::ElephcOpcacheRtDiscard | RuntimeFnId::ElephcOpcacheRtSoftInvalidate => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_GLOBAL.bits()
                        | crate::ir::Effects::WRITES_GLOBAL.bits()
                        | crate::ir::Effects::READS_FS.bits()
                        | crate::ir::Effects::WRITES_FS.bits(),
                )
            }
            // `compile` also READS the source and WARNS when it cannot open it: the bridge
            // prints `opcache_compile_file()`'s two open-failure warnings itself.
            RuntimeFnId::ElephcOpcacheRtCompile => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::READS_FS.bits()
                    | crate::ir::Effects::MAY_WARN.bits(),
            ),
            // Same read, plus the owned PHP string copied out of the bridge's buffer.
            RuntimeFnId::ElephcOpcacheRtScriptPath => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::ALLOC_HEAP.bits(),
            ),
            // Identical shape: reads the bridge's loaded blacklist, allocates the copy.
            RuntimeFnId::ElephcOpcacheRtBlacklistEntry => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::ALLOC_HEAP.bits(),
            ),
            // Re-boxing a property slot allocates the Mixed cell it hands back.
            RuntimeFnId::ElephcObjectPropValue => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits() | crate::ir::Effects::ALLOC_HEAP.bits(),
            ),
            RuntimeFnId::GetObjectVars => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::REFCOUNT_OP.bits()
                    | crate::ir::Effects::MAY_FATAL.bits(),
            ),
            RuntimeFnId::SplObjectHash => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::ALLOC_CONCAT.bits(),
            ),
            // Both resolve the handle (a stale one is fatal) and read the descriptor.
            RuntimeFnId::BufferLen | RuntimeFnId::BufferPtr => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits() | crate::ir::Effects::MAY_FATAL.bits(),
            ),
            // Heap samples observe allocation and release boundaries, including peak resets.
            RuntimeFnId::MemoryGetUsage | RuntimeFnId::MemoryGetPeakUsage => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::READS_HEAP.bits()
                        | crate::ir::Effects::MAY_WARN.bits() | crate::ir::Effects::MAY_THROW.bits(),
                )
            }
            RuntimeFnId::MemoryGetAllocations | RuntimeFnId::MemoryGetFrees => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::READS_HEAP.bits(),
                )
            }
            RuntimeFnId::MemoryResetPeakUsage => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::WRITES_GLOBAL.bits(),
            ),
            // `getmypid()` is not a constant: a `pcntl_fork()` child reads its own id.
            RuntimeFnId::Time | RuntimeFnId::Getmypid => crate::ir::Effects::READS_PROCESS,
            // The script identity readers stat the executable once and keep the answer in
            // runtime words; they box their answer, and `get_current_user()` reads the user
            // database and copies the name.
            RuntimeFnId::Getmyuid
            | RuntimeFnId::Getmygid
            | RuntimeFnId::Getmyinode
            | RuntimeFnId::Getlastmod
            | RuntimeFnId::GetCurrentUser => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::READS_FS.bits()
                    | crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits(),
            ),
            // `getrusage()` reads counters that move on every call and binds `$mode` by PHP's
            // `int` rules: a value PHP refuses throws `TypeError`, a null or a fractional float
            // is deprecated first. `sys_getloadavg()` reads the kernel's averages.
            RuntimeFnId::Getrusage => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::MAY_WARN.bits()
                    | crate::ir::Effects::MAY_THROW.bits(),
            ),
            RuntimeFnId::SysGetloadavg => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::READS_FS.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits(),
            ),
            // `nl_langinfo()` reads the process locale `setlocale()` changes and binds `$item`
            // like `getrusage()`'s `$mode`; an item the libc does not define warns, which a
            // user error handler can observe. `localeconv()` reads the same locale.
            RuntimeFnId::NlLanginfo => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::WRITES_GLOBAL.bits()
                    | crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::WRITES_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::MAY_WARN.bits()
                    | crate::ir::Effects::MAY_THROW.bits(),
            ),
            RuntimeFnId::Localeconv => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_GLOBAL.bits()
                    | crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits(),
            ),
            // The sleepers block the process, bind their arguments by PHP's rules (a refused
            // value throws `TypeError`, a null or a fractional value is deprecated first), throw
            // php-src's `ValueError`s, and `time_sleep_until()` warns for a past target.
            // `time_nanosleep()` boxes a new array when a signal handler interrupts it.
            RuntimeFnId::TimeNanosleep | RuntimeFnId::TimeSleepUntil => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_GLOBAL.bits()
                        | crate::ir::Effects::WRITES_GLOBAL.bits()
                        | crate::ir::Effects::READS_HEAP.bits()
                        | crate::ir::Effects::WRITES_HEAP.bits()
                        | crate::ir::Effects::ALLOC_HEAP.bits()
                        | crate::ir::Effects::READS_PROCESS.bits()
                        | crate::ir::Effects::WRITES_PROCESS.bits()
                        | crate::ir::Effects::MAY_WARN.bits()
                        | crate::ir::Effects::MAY_THROW.bits(),
                )
            }
            // `chroot()` changes the process's root and working directory and warns on failure;
            // `cli_set_process_title()` rewrites the argument area and moves the environment
            // and the arguments to copies at its first call, as `cli_get_process_title()` does,
            // which boxes a new string. Both setters bind a `string` by PHP's rules, so a refused
            // value throws `TypeError` and `null` is deprecated first; `chroot()` throws
            // `ValueError` for a NUL byte.
            RuntimeFnId::Chroot | RuntimeFnId::CliSetProcessTitle | RuntimeFnId::CliGetProcessTitle => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_GLOBAL.bits()
                        | crate::ir::Effects::WRITES_GLOBAL.bits()
                        | crate::ir::Effects::READS_HEAP.bits()
                        | crate::ir::Effects::WRITES_HEAP.bits()
                        | crate::ir::Effects::ALLOC_HEAP.bits()
                        | crate::ir::Effects::READS_PROCESS.bits()
                        | crate::ir::Effects::WRITES_PROCESS.bits()
                        | crate::ir::Effects::READS_FS.bits()
                        | crate::ir::Effects::WRITES_FS.bits()
                        | crate::ir::Effects::MAY_WARN.bits()
                        | crate::ir::Effects::MAY_THROW.bits(),
                )
            }
            // `dir()` binds its `string` by PHP's rules, which may run `__toString()`, and opens
            // through a user stream wrapper's `dir_opendir()`: both are user code. `mail()` binds
            // its strings the same way, then logs and runs the sendmail command.
            RuntimeFnId::Dir | RuntimeFnId::Mail => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::REFCOUNT_OP.bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            ),
            // `openlog()`, `syslog()` and `closelog()` open, write to and close the process's
            // connection to the system logger, whose entries leave the process, and keep the
            // prefix in runtime state. `openlog()` and `syslog()` bind their parameters by PHP's
            // rules, so a refused value throws `TypeError` and `null` is deprecated first.
            RuntimeFnId::Openlog | RuntimeFnId::Syslog | RuntimeFnId::Closelog => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_GLOBAL.bits()
                        | crate::ir::Effects::WRITES_GLOBAL.bits()
                        | crate::ir::Effects::READS_HEAP.bits()
                        | crate::ir::Effects::WRITES_HEAP.bits()
                        | crate::ir::Effects::ALLOC_HEAP.bits()
                        | crate::ir::Effects::READS_PROCESS.bits()
                        | crate::ir::Effects::WRITES_PROCESS.bits()
                        | crate::ir::Effects::OUTPUT.bits()
                        | crate::ir::Effects::MAY_WARN.bits()
                        | crate::ir::Effects::MAY_THROW.bits(),
                )
            }
            RuntimeFnId::Microtime | RuntimeFnId::Hrtime => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_PROCESS.bits()
                        | crate::ir::Effects::ALLOC_HEAP.bits(),
                )
            }
            RuntimeFnId::Getenv => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits(),
            ),
            RuntimeFnId::Gethostname => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_PROCESS.bits()
                        | crate::ir::Effects::ALLOC_CONCAT.bits(),
                )
            }
            RuntimeFnId::PhpUname => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::ALLOC_CONCAT.bits()
                    | crate::ir::Effects::MAY_FATAL.bits(),
            ),
            RuntimeFnId::Phpversion => crate::ir::Effects::PURE,
            RuntimeFnId::Rand => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::WRITES_PROCESS.bits(),
            ),
            // The escapers classify bytes under the `LC_CTYPE` that `setlocale()` can change,
            // and raise `ValueError` for a NUL byte or a length past `sysconf(_SC_ARG_MAX)`.
            RuntimeFnId::EscapeShellArg | RuntimeFnId::EscapeShellCmd => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_GLOBAL.bits() | crate::ir::Effects::MAY_THROW.bits(),
                )
            }
            // `str_shuffle()` draws from, and so advances, the global Mt19937 state.
            RuntimeFnId::StrShuffle => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_PROCESS.bits() | crate::ir::Effects::WRITES_PROCESS.bits(),
            ),
            // `mt_rand()` and `random_int()` raise a catchable `ValueError` for an inverted
            // `[min, max]` range; `rand()` silently swaps the bounds instead.
            RuntimeFnId::MtRand | RuntimeFnId::RandomInt => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_PROCESS.bits()
                        | crate::ir::Effects::WRITES_PROCESS.bits()
                        | crate::ir::Effects::MAY_THROW.bits(),
                )
            }
            // C `sleep()`/`usleep()` take unsigned parameters, so the lowering screens a
            // negative duration and raises reference PHP's catchable `ValueError` before the
            // C call. Like the other ValueError-raising builtins, the call must keep its
            // throwing effects: dead-code elimination would otherwise drop the diagnostic,
            // and try/catch pruning would remove the `try` that must catch it.
            RuntimeFnId::Sleep | RuntimeFnId::Usleep => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::WRITES_PROCESS.bits() | crate::ir::Effects::MAY_THROW.bits(),
            ),
            // `intval($value, $base)` only inspects the subject's bytes: the string parser
            // allocates nothing, and the boxed-`Mixed` entry point reads the cell before
            // handing a non-string payload to the ordinary integer cast.
            RuntimeFnId::IntvalBase => crate::ir::Effects::READS_HEAP,
            // `strtr()` reads the replacement-pair hash and materializes its result through
            // the shared concat reservation front end; it never throws or warns.
            RuntimeFnId::Strtr => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::ALLOC_CONCAT.bits(),
            ),
            // A `%s` conversion can invoke arbitrary userland `__toString()` code. Keep the
            // full externally observable call surface here so AST try/catch pruning retains
            // handlers and propagation never treats state touched by that method as stable.
            RuntimeFnId::Fprintf
            | RuntimeFnId::Printf
            | RuntimeFnId::Sprintf
            | RuntimeFnId::Vfprintf
            | RuntimeFnId::Vprintf
            | RuntimeFnId::Vsprintf => {
                crate::ir::Effects::from_bits_retain(
                    crate::ir::Effects::READS_HEAP.bits()
                        | crate::ir::Effects::WRITES_HEAP.bits()
                        | crate::ir::Effects::READS_GLOBAL.bits()
                        | crate::ir::Effects::WRITES_GLOBAL.bits()
                        | crate::ir::Effects::READS_FS.bits()
                        | crate::ir::Effects::WRITES_FS.bits()
                        | crate::ir::Effects::READS_PROCESS.bits()
                        | crate::ir::Effects::WRITES_PROCESS.bits()
                        | crate::ir::Effects::OUTPUT.bits()
                        | crate::ir::Effects::ALLOC_HEAP.bits()
                        | crate::ir::Effects::ALLOC_CONCAT.bits()
                        | crate::ir::Effects::MAY_THROW.bits()
                        | crate::ir::Effects::MAY_FATAL.bits()
                        | crate::ir::Effects::MAY_WARN.bits(),
                )
            }
            // The iconv family reads string payloads, allocates its results, consults and
            // updates the process-wide encoding trio, prints php-src's diagnostics, and can
            // throw the out-of-range `$offset` ValueError.
            RuntimeFnId::Iconv
            | RuntimeFnId::IconvGetEncoding
            | RuntimeFnId::IconvMimeDecode
            | RuntimeFnId::IconvMimeDecodeHeaders
            | RuntimeFnId::IconvMimeEncode
            | RuntimeFnId::IconvSetEncoding
            | RuntimeFnId::IconvStrlen
            | RuntimeFnId::IconvStrpos
            | RuntimeFnId::IconvStrrpos
            | RuntimeFnId::IconvSubstr => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::WRITES_PROCESS.bits()
                    | crate::ir::Effects::OUTPUT.bits()
                    | crate::ir::Effects::MAY_WARN.bits()
                    | crate::ir::Effects::MAY_THROW.bits(),
            ),
            RuntimeFnId::MbSendMail => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::READS_HEAP.bits()
                    | crate::ir::Effects::ALLOC_HEAP.bits()
                    | crate::ir::Effects::READS_PROCESS.bits()
                    | crate::ir::Effects::WRITES_PROCESS.bits()
                    | crate::ir::Effects::OUTPUT.bits()
                    | crate::ir::Effects::MAY_WARN.bits()
                    | crate::ir::Effects::MAY_THROW.bits()
                    | crate::ir::Effects::BLOCKING_IO.bits()
                    | crate::ir::Effects::NETWORK_IO.bits(),
            ),
            // Every regex call records its outcome for `preg_last_error()`, and the compiled
            // pattern handles of the `preg_grep()` prelude own native PCRE2 memory.
            RuntimeFnId::PregMatch
            | RuntimeFnId::PregMatchAll
            | RuntimeFnId::PregReplace
            | RuntimeFnId::PregReplaceCallback
            | RuntimeFnId::PregSplit
            | RuntimeFnId::PregCompile
            | RuntimeFnId::PregMatchCompiled
            | RuntimeFnId::PregFree => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::REFCOUNT_OP.bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            ),
            // The fallback notice can run a user error handler that writes globals, and so can
            // the "Invalid quantity" warning of `ini_parse_quantity()` and the syntax error and
            // "Array to string conversion" warnings of `parse_ini_string()`.
            // `parse_ini_file()` also reads a file, which the process-state bits cover as they
            // do `file_get_contents()`'s: an include-style open never reaches the network, and
            // `BLOCKING_IO` is the monitored wait of the network and database operations.
            // The highlighters write output, through output callbacks that may throw, read a
            // file the same way, and warn; `highlight_string()` moves `error_reporting` while
            // it runs. `get_browser()` reads the table loaded at startup and warns.
            RuntimeFnId::Tempnam
            | RuntimeFnId::IniParseQuantity
            | RuntimeFnId::ParseIniString
            | RuntimeFnId::ParseIniFile
            | RuntimeFnId::HighlightString
            | RuntimeFnId::HighlightFile
            | RuntimeFnId::ShowSource
            | RuntimeFnId::PhpStripWhitespace
            | RuntimeFnId::GetBrowser => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::REFCOUNT_OP.bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            ),
            _ => crate::ir::Effects::from_bits_retain(
                crate::ir::Effects::all().bits()
                    & !crate::ir::Effects::REFCOUNT_OP.bits()
                    & !crate::ir::Effects::WRITES_GLOBAL.bits()
                    & !crate::ir::Effects::BLOCKING_IO.bits()
                    & !crate::ir::Effects::NETWORK_IO.bits(),
            ),
        }
    }

    /// Returns effects intrinsic to a callback builtin before invoking user code.
    ///
    /// Optimizer effect analysis combines this base with a statically-known closure or
    /// first-class-callable summary. Dynamic callbacks still use [`Self::effects`].
    pub const fn intrinsic_effects(self) -> crate::ir::Effects {
        use crate::ir::Effects as E;
        match self {
            // A boxed source (`mixed`/union, admitted by the checker) is validated by the
            // lowering and raises PHP's `Argument #2 ($array)` TypeError when it holds no
            // array. Marked here so a discarded call survives and a surrounding `try`
            // keeps its handler, exactly as PHP's catchable TypeError requires.
            RuntimeFnId::ArrayMap => {
                E::from_bits_retain(
                    E::READS_HEAP.bits() | E::ALLOC_HEAP.bits() | E::MAY_THROW.bits(),
                )
            }
            // Same contract for `array_keys()`'s argument #1: a boxed source that holds
            // no array raises PHP's catchable TypeError, so an unused call must survive.
            RuntimeFnId::ArrayKeys => {
                E::from_bits_retain(
                    E::READS_HEAP.bits() | E::ALLOC_HEAP.bits() | E::MAY_THROW.bits(),
                )
            }
            // The fused map+sum kernel walks a packed payload and boxes one result cell.
            RuntimeFnId::ArrayMapSumAdd => {
                E::from_bits_retain(E::READS_HEAP.bits() | E::ALLOC_HEAP.bits())
            }
            // The raw map+sum entry returns a scalar; a promoted sum applies PHP's warned
            // float-to-int conversion.
            RuntimeFnId::ArrayMapSumAddInt => {
                E::from_bits_retain(E::READS_HEAP.bits() | E::MAY_WARN.bits())
            }
            // The one-time probe only reads the packed payload.
            RuntimeFnId::ArrayMapSumProbeInt => E::from_bits_retain(E::READS_HEAP.bits()),
            // The cached dispatch may run the raw kernel and its warned cast fallback.
            RuntimeFnId::ArrayMapSumAddIntCached => RuntimeFnId::ArrayMapSumAddInt.effects(),
            // The preflight only reads the packed payload and returns a raw bool.
            RuntimeFnId::ArrayMapSumAddSafe => E::from_bits_retain(E::READS_HEAP.bits()),
            // The fused filter-count kernel only reads the packed payload.
            RuntimeFnId::ArrayFilterCountMod => E::from_bits_retain(E::READS_HEAP.bits()),
            // The tag predicate reads one cell directly; its fallback read may warn and box.
            RuntimeFnId::ArrayElementTypeCheck => E::from_bits_retain(
                E::READS_HEAP.bits() | E::ALLOC_HEAP.bits() | E::MAY_WARN.bits(),
            ),
            // The unboxed sum reads a packed int payload and returns a raw integer; an
            // overflow-promoted sum applies PHP's warned float-to-int cast warning.
            RuntimeFnId::ArraySumInt => E::from_bits_retain(
                E::READS_HEAP.bits() | E::MAY_WARN.bits(),
            ),
            // The one-time probe only reads the packed payload.
            RuntimeFnId::ArraySumProbeSmall => E::from_bits_retain(E::READS_HEAP.bits()),
            // The cached dispatch may run the guarded reducer and its warned float cast.
            RuntimeFnId::ArraySumIntCached => RuntimeFnId::ArraySumInt.effects(),
            // The raw integer abs returns a scalar; INT_MIN applies the warned float cast.
            RuntimeFnId::AbsInt => E::from_bits_retain(E::MAY_WARN.bits()),
            // The encoded-length helper reads only the already-materialized string length.
            RuntimeFnId::Base64EncodedLen => E::PURE,
            // The raw position keeps the search's offset-validation and coercion effects.
            RuntimeFnId::StrposInt => RuntimeFnId::Strpos.effects(),
            RuntimeFnId::StriposInt => RuntimeFnId::Stripos.effects(),
            RuntimeFnId::StrrposInt => RuntimeFnId::Strrpos.effects(),
            RuntimeFnId::StrriposInt => RuntimeFnId::Strripos.effects(),
            RuntimeFnId::MbOrdInt => RuntimeFnId::MbOrd.effects(),
            RuntimeFnId::MbDetectEncodingLen => RuntimeFnId::MbDetectEncoding.effects(),
            RuntimeFnId::MbPreferredMimeNameLen => RuntimeFnId::MbPreferredMimeName.effects(),
            RuntimeFnId::MbEncodingAliasesCount => RuntimeFnId::MbEncodingAliases.effects(),
            RuntimeFnId::MbListEncodingsCount => RuntimeFnId::MbListEncodings.effects(),
            RuntimeFnId::MbGetInfoLen => RuntimeFnId::MbGetInfo.effects(),
            RuntimeFnId::MbHttpInputLen => RuntimeFnId::MbHttpInput.effects(),
            RuntimeFnId::MbRegexSetOptionsLen => RuntimeFnId::MbRegexSetOptions.effects(),
            RuntimeFnId::MbInternalEncodingInt => RuntimeFnId::MbInternalEncoding.effects(),
            RuntimeFnId::MbLanguageInt => RuntimeFnId::MbLanguage.effects(),
            RuntimeFnId::MbHttpOutputInt => RuntimeFnId::MbHttpOutput.effects(),
            RuntimeFnId::MbRegexEncodingInt => RuntimeFnId::MbRegexEncoding.effects(),
            RuntimeFnId::MbSubstituteCharacterInt => RuntimeFnId::MbSubstituteCharacter.effects(),
            RuntimeFnId::MbSplitCount => RuntimeFnId::MbSplit.effects(),
            RuntimeFnId::MbEregReplaceLen => RuntimeFnId::MbEregReplace.effects(),
            RuntimeFnId::MbChrLen => RuntimeFnId::MbChr.effects(),
            RuntimeFnId::MbStrimwidthLen => RuntimeFnId::MbStrimwidth.effects(),
            RuntimeFnId::MbConvertEncodingLen => RuntimeFnId::MbConvertEncoding.effects(),
            RuntimeFnId::MbEncodeNumericentityLen => RuntimeFnId::MbEncodeNumericentity.effects(),
            RuntimeFnId::MbDecodeNumericentityLen => RuntimeFnId::MbDecodeNumericentity.effects(),
            // The raw mbstring position keeps the bridge search's offset/encoding validation.
            RuntimeFnId::MbStrposInt => RuntimeFnId::MbStrpos.effects(),
            RuntimeFnId::MbStriposInt => RuntimeFnId::MbStripos.effects(),
            RuntimeFnId::MbStrrposInt => RuntimeFnId::MbStrrpos.effects(),
            RuntimeFnId::MbStrriposInt => RuntimeFnId::MbStrripos.effects(),
            RuntimeFnId::MbStrstrLen => RuntimeFnId::MbStrstr.effects(),
            RuntimeFnId::MbStristrLen => RuntimeFnId::MbStristr.effects(),
            RuntimeFnId::MbStrrchrLen => RuntimeFnId::MbStrrchr.effects(),
            RuntimeFnId::MbStrrichrLen => RuntimeFnId::MbStrrichr.effects(),
            // The length-only search keeps strstr()'s coercions and search effects.
            RuntimeFnId::StrstrLen => RuntimeFnId::Strstr.effects(),
            // The length-only split keeps chunk_split()'s validation and allocation fatal.
            RuntimeFnId::ChunkSplitLen => RuntimeFnId::ChunkSplit.effects(),
            // The length-only encoder keeps bin2hex()'s coercion and allocation fatal.
            RuntimeFnId::Bin2HexLen => E::from_bits_retain(E::MAY_FATAL.bits()),
            // The count-only split keeps str_split()'s length validation and coercion.
            RuntimeFnId::StrSplitCount => RuntimeFnId::StrSplit.effects(),
            RuntimeFnId::MbStrSplitCount => RuntimeFnId::MbStrSplit.effects(),
            // The length-only decoder keeps base64_decode()'s strict rejection semantics.
            RuntimeFnId::Base64DecodedLen => RuntimeFnId::Base64Decode.effects(),
            // The count-only parser keeps parse_url()'s invalid-URL/error effects.
            RuntimeFnId::ParseUrlCount => RuntimeFnId::ParseUrl.effects(),
            // The distinct-byte scan keeps count_chars()'s mode validation effects.
            RuntimeFnId::CountCharsDistinct => RuntimeFnId::CountChars.effects(),
            // The length-only scan keeps inet_pton()'s address validation and warnings.
            RuntimeFnId::InetPtonLen => RuntimeFnId::InetPton.effects(),
            // The raw integer keeps ip2long()'s address parsing and warnings.
            RuntimeFnId::Ip2longInt => RuntimeFnId::Ip2long.effects(),
            // The length-only scan keeps strip_tags()'s allow-list coercion and diagnostics.
            RuntimeFnId::StripTagsLen => RuntimeFnId::StripTags.effects(),
            // A negative integer sum has a NAN square root and PHP's cast warning.
            RuntimeFnId::SqrtAddInt => E::from_bits_retain(E::MAY_WARN.bits()),
            // The range reducer computes only floats and has no observable side effects.
            RuntimeFnId::SqrtSumRange => E::PURE,
            // The raw encoder keeps the JSON error state and encoder side effects.
            RuntimeFnId::JsonEncodeStr => RuntimeFnId::JsonEncode.effects(),
            // The count-only fast path may fall back to the full decoder and count.
            RuntimeFnId::JsonDecodeCount => RuntimeFnId::JsonDecode.effects(),
            // Carry, predicate-result and snapshot cleanup can invoke destructors independently
            // of the selected callback's effect summary. Validation may also throw.
            RuntimeFnId::ArrayFilter | RuntimeFnId::ArrayReduce | RuntimeFnId::ArrayFind | RuntimeFnId::ArrayFindKey
            | RuntimeFnId::ArrayAny | RuntimeFnId::ArrayAll
            | RuntimeFnId::ArrayUdiff | RuntimeFnId::ArrayUintersect
            | RuntimeFnId::ArrayDiffUkey
            | RuntimeFnId::ArrayIntersectUkey
            | RuntimeFnId::ArrayDiffUassoc
            | RuntimeFnId::ArrayIntersectUassoc
            | RuntimeFnId::ArrayUdiffAssoc
            | RuntimeFnId::ArrayUintersectAssoc
            | RuntimeFnId::ArrayUdiffUassoc
            | RuntimeFnId::ArrayUintersectUassoc
            | RuntimeFnId::ArrayWalk | RuntimeFnId::ArrayWalkRecursive => self.effects(),
            RuntimeFnId::PregReplaceCallback => E::from_bits_retain(
                E::READS_HEAP.bits()
                    | E::ALLOC_HEAP.bits()
                    | E::MAY_WARN.bits()
                    | E::WRITES_GLOBAL.bits(),
            ),
            RuntimeFnId::Uasort
            | RuntimeFnId::Uksort
            | RuntimeFnId::Usort => {
                E::from_bits_retain(
                    E::READS_HEAP.bits() | E::WRITES_HEAP.bits() | E::REFCOUNT_OP.bits(),
                )
            }
            RuntimeFnId::CallUserFunc => E::PURE,
            // `forward_static_call()` throws php's `Error` outside a class scope whatever its
            // callback does, so a call with a pure callback is still observable.
            RuntimeFnId::ForwardStaticCall => E::MAY_THROW,
            RuntimeFnId::CallUserFuncArray | RuntimeFnId::ForwardStaticCallArray => E::READS_HEAP,
            _ => self.effects(),
        }
    }

    /// Returns the explicit monitoring policy for bridge-backed or I/O runtime work.
    ///
    /// The registry audit rejects `Unspecified` whenever an operation requires a bridge
    /// or carries `BLOCKING_IO`/`NETWORK_IO`. Adding another bridge operation therefore
    /// requires updating this match in the same change, even inside an existing bridge.
    pub const fn monitoring_policy(
        self,
    ) -> elephc_monitoring_contract::MonitoringPolicy {
        use elephc_monitoring_contract::{
            IoKind, MonitoringPolicy, TraceContextPolicy, WaitPolicy,
        };
        match self {
            RuntimeFnId::MtRand
            | RuntimeFnId::Rand
            | RuntimeFnId::Shuffle
            | RuntimeFnId::StrShuffle => MonitoringPolicy::GenericTiming,
            // The tokenizer bridge only scans the source in memory.
            RuntimeFnId::HighlightString
            | RuntimeFnId::HighlightFile
            | RuntimeFnId::ShowSource
            | RuntimeFnId::PhpStripWhitespace => MonitoringPolicy::GenericTiming,
            // The browscap table is in memory: the file was read at startup.
            RuntimeFnId::GetBrowser => MonitoringPolicy::GenericTiming,
            RuntimeFnId::MbSendMail => MonitoringPolicy::Io {
                kind: IoKind::Network,
                wait: WaitPolicy::Measured,
                trace_context: TraceContextPolicy::NotApplicable,
            },
            RuntimeFnId::CurlEasyPerform => MonitoringPolicy::Io {
                kind: IoKind::Network,
                wait: WaitPolicy::Measured,
                trace_context: TraceContextPolicy::Automatic,
            },
            RuntimeFnId::CurlEasyUpkeep | RuntimeFnId::CurlMultiSelect => {
                MonitoringPolicy::Io {
                    kind: IoKind::Network,
                    wait: WaitPolicy::Measured,
                    trace_context: TraceContextPolicy::NotApplicable,
                }
            }
            RuntimeFnId::CurlMultiExec => MonitoringPolicy::Io {
                kind: IoKind::Network,
                wait: WaitPolicy::GenericTiming,
                trace_context: TraceContextPolicy::Automatic,
            },
            RuntimeFnId::BcAdd | RuntimeFnId::BcNumberAdd
            | RuntimeFnId::BcCeil | RuntimeFnId::BcNumberCeil | RuntimeFnId::BcNumberCreate
            | RuntimeFnId::BcComp | RuntimeFnId::BcNumberComp
            | RuntimeFnId::BcDiv | RuntimeFnId::BcNumberDiv
            | RuntimeFnId::BcDivmod | RuntimeFnId::BcNumberDivmod
            | RuntimeFnId::BcFloor | RuntimeFnId::BcNumberFloor
            | RuntimeFnId::BcMod | RuntimeFnId::BcNumberMod
            | RuntimeFnId::BcMul | RuntimeFnId::BcNumberMul
            | RuntimeFnId::BcPow | RuntimeFnId::BcNumberPow
            | RuntimeFnId::BcPowmod | RuntimeFnId::BcNumberPowmod
            | RuntimeFnId::BcRound | RuntimeFnId::BcNumberRound
            | RuntimeFnId::BcScale
            | RuntimeFnId::BcSqrt | RuntimeFnId::BcNumberSqrt
            | RuntimeFnId::BcSub | RuntimeFnId::BcNumberSub
            | RuntimeFnId::ElephcPharArchiveError
            | RuntimeFnId::ElephcPharBzip2Archive
            | RuntimeFnId::ElephcPharDecompressArchive
            | RuntimeFnId::ElephcPharEntryOp
            | RuntimeFnId::ElephcPharGetFileMetadata
            | RuntimeFnId::ElephcPharGetMetadata
            | RuntimeFnId::ElephcPharGetSignatureHash
            | RuntimeFnId::ElephcPharGetSignatureType
            | RuntimeFnId::ElephcPharGetStub
            | RuntimeFnId::ElephcPharGzipArchive
            | RuntimeFnId::ElephcPharHasEntry
            | RuntimeFnId::ElephcPharListEntries
            | RuntimeFnId::ElephcPharSetCompression
            | RuntimeFnId::ElephcPharSetFileMetadata
            | RuntimeFnId::ElephcPharSetMetadata
            | RuntimeFnId::ElephcPharSetStub
            | RuntimeFnId::ElephcPharSetZipPassword
            | RuntimeFnId::ElephcPharSignHash
            | RuntimeFnId::ElephcPharSignOpenssl
            | RuntimeFnId::CurlEasyBody
            | RuntimeFnId::CurlEasyErrno
            | RuntimeFnId::CurlEasyError
            | RuntimeFnId::CurlEasyGetinfoLong
            | RuntimeFnId::CurlEasyInit
            | RuntimeFnId::CurlEasySetoptLong
            | RuntimeFnId::CurlEasySetCallback
            | RuntimeFnId::CurlEasyCopy
            | RuntimeFnId::CurlEasyPause
            | RuntimeFnId::CurlEasyReset
            | RuntimeFnId::CurlStrerror
            | RuntimeFnId::CurlEasyGetinfoDouble
            | RuntimeFnId::CurlEasyStrOp
            | RuntimeFnId::CurlEasySetoptSlist
            | RuntimeFnId::CurlEasySetoptStr
            | RuntimeFnId::CurlOptionKind
            | RuntimeFnId::CurlEasyId
            | RuntimeFnId::CurlMultiInit
            | RuntimeFnId::CurlMultiAdd
            | RuntimeFnId::CurlMultiRemove
            | RuntimeFnId::CurlMultiInfoRead
            | RuntimeFnId::CurlMultiSetopt
            | RuntimeFnId::CurlMultiErrno
            | RuntimeFnId::CurlMultiStrerror
            | RuntimeFnId::CurlShareInit
            | RuntimeFnId::CurlShareSetopt
            | RuntimeFnId::CurlShareErrno
            | RuntimeFnId::CurlShareStrerror
            | RuntimeFnId::CurlEasySetShare
            | RuntimeFnId::CurlShareInitPersistent
            | RuntimeFnId::CurlMimeNew
            | RuntimeFnId::CurlMimeAddPart
            | RuntimeFnId::CurlMimePartField
            | RuntimeFnId::CurlMimePost
            | RuntimeFnId::CurlMimeAbort
            | RuntimeFnId::CurlVersion
            | RuntimeFnId::Hash
            | RuntimeFnId::HashCopy
            | RuntimeFnId::HashFile
            | RuntimeFnId::HashFinal
            | RuntimeFnId::HashHmac
            | RuntimeFnId::HashInit
            | RuntimeFnId::HashUpdate
            | RuntimeFnId::OpensslCipherIvLength
            | RuntimeFnId::OpensslDecrypt
            | RuntimeFnId::OpensslEncrypt
            | RuntimeFnId::OpensslGetCipherMethods
            | RuntimeFnId::Iconv
            | RuntimeFnId::IconvGetEncoding
            | RuntimeFnId::IconvMimeDecode
            | RuntimeFnId::IconvMimeDecodeHeaders
            | RuntimeFnId::IconvMimeEncode
            | RuntimeFnId::IconvSetEncoding
            | RuntimeFnId::IconvStrlen
            | RuntimeFnId::IconvStrpos
            | RuntimeFnId::IconvStrrpos
            | RuntimeFnId::IconvSubstr
            | RuntimeFnId::MbStrlen
            | RuntimeFnId::MbStrwidth
            | RuntimeFnId::MbStrtoupper
            | RuntimeFnId::MbStrtolower
            | RuntimeFnId::MbConvertCase
            | RuntimeFnId::MbUcfirst
            | RuntimeFnId::MbLcfirst
            | RuntimeFnId::MbStrimwidth
            | RuntimeFnId::MbSubstr
            | RuntimeFnId::MbStrcut
            | RuntimeFnId::MbScrub
            | RuntimeFnId::MbTrim
            | RuntimeFnId::MbLtrim
            | RuntimeFnId::MbRtrim
            | RuntimeFnId::MbStrPad
            | RuntimeFnId::MbConvertKana
            | RuntimeFnId::MbSubstrCount
            | RuntimeFnId::MbOrd
            | RuntimeFnId::MbChr
            | RuntimeFnId::MbStrpos
            | RuntimeFnId::MbStripos
            | RuntimeFnId::MbStrrpos
            | RuntimeFnId::MbStrripos
            | RuntimeFnId::MbStrstr
            | RuntimeFnId::MbStristr
            | RuntimeFnId::MbStrrchr
            | RuntimeFnId::MbStrrichr
            | RuntimeFnId::MbLanguage
            | RuntimeFnId::MbInternalEncoding
            | RuntimeFnId::MbHttpOutput
            | RuntimeFnId::MbEncodingAliases
            | RuntimeFnId::MbStrSplit
            | RuntimeFnId::MbSubstituteCharacter
            | RuntimeFnId::MbListEncodings
            | RuntimeFnId::MbDetectOrder
            | RuntimeFnId::MbDetectEncoding
            | RuntimeFnId::MbConvertEncoding
            | RuntimeFnId::MbConvertVariables
            | RuntimeFnId::MbEncodeNumericentity
            | RuntimeFnId::MbDecodeMimeheader
            | RuntimeFnId::MbEncodeMimeheader
            | RuntimeFnId::MbOutputHandler
            | RuntimeFnId::MbGetInfo
            | RuntimeFnId::SharedIni
            | RuntimeFnId::MbParseStr
            | RuntimeFnId::ParseStr
            | RuntimeFnId::MbHttpInput
            | RuntimeFnId::MbRegexEncoding
            | RuntimeFnId::MbRegexSetOptions
            | RuntimeFnId::MbEregMatch
            | RuntimeFnId::MbEreg
            | RuntimeFnId::MbEregi
            | RuntimeFnId::MbEregSearchInit
            | RuntimeFnId::MbEregSearch
            | RuntimeFnId::MbEregSearchPos
            | RuntimeFnId::MbEregSearchRegs
            | RuntimeFnId::MbEregSearchGetpos
            | RuntimeFnId::MbEregSearchGetregs
            | RuntimeFnId::MbEregSearchSetpos
            | RuntimeFnId::MbSplit
            | RuntimeFnId::MbEregReplace
            | RuntimeFnId::MbEregReplaceCallback
            | RuntimeFnId::MbEregiReplace
            | RuntimeFnId::MbDecodeNumericentity
            | RuntimeFnId::MbCheckEncoding
            | RuntimeFnId::MbPreferredMimeName
            | RuntimeFnId::Md5
            | RuntimeFnId::Crypt
            | RuntimeFnId::Sha1
            | RuntimeFnId::StreamSocketEnableCrypto => MonitoringPolicy::GenericTiming,
            _ => MonitoringPolicy::Unspecified,
        }
    }

    /// Returns runtime and linker requirements declared by this typed operation.
    pub const fn requirements(
        self,
    ) -> &'static [crate::builtins::semantics::BuiltinRequirement] {
        use crate::builtins::semantics::BuiltinRequirement;
        if self.uses_mbregex_runtime() {
            return &[
                BuiltinRequirement::Bridge("elephc_mbstring"),
                BuiltinRequirement::RuntimeFeature("oniguruma"),
            ];
        }
        match self {
            RuntimeFnId::BcAdd | RuntimeFnId::BcNumberAdd
            | RuntimeFnId::BcCeil | RuntimeFnId::BcNumberCeil | RuntimeFnId::BcNumberCreate
            | RuntimeFnId::BcComp | RuntimeFnId::BcNumberComp
            | RuntimeFnId::BcDiv | RuntimeFnId::BcNumberDiv
            | RuntimeFnId::BcDivmod | RuntimeFnId::BcNumberDivmod
            | RuntimeFnId::BcFloor | RuntimeFnId::BcNumberFloor
            | RuntimeFnId::BcMod | RuntimeFnId::BcNumberMod
            | RuntimeFnId::BcMul | RuntimeFnId::BcNumberMul
            | RuntimeFnId::BcPow | RuntimeFnId::BcNumberPow
            | RuntimeFnId::BcPowmod | RuntimeFnId::BcNumberPowmod
            | RuntimeFnId::BcRound | RuntimeFnId::BcNumberRound
            | RuntimeFnId::BcScale
            | RuntimeFnId::BcSqrt | RuntimeFnId::BcNumberSqrt
            | RuntimeFnId::BcSub | RuntimeFnId::BcNumberSub => &[BuiltinRequirement::Bridge("elephc_bcmath")],
            // `mt_rand`/`rand` now draw from the global Mt19937 state in the random bridge,
            // and `array_rand`/`shuffle` reach the same state through a published slot.
            RuntimeFnId::MtRand
            | RuntimeFnId::Rand
            | RuntimeFnId::Shuffle
            | RuntimeFnId::StrShuffle => &[BuiltinRequirement::Bridge("elephc_random")],
            // The highlighters scan the source with the tokenizer bridge, whose two exports a
            // call site publishes into the runtime's scan slots.
            RuntimeFnId::HighlightString
            | RuntimeFnId::HighlightFile
            | RuntimeFnId::ShowSource
            | RuntimeFnId::PhpStripWhitespace => &[BuiltinRequirement::Bridge("elephc_tokenizer")],
            RuntimeFnId::ElephcPharBzip2Archive => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharDecompressArchive => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharEntryOp => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharGetFileMetadata => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharGetMetadata => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharGetSignatureHash => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharGetSignatureType => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharGetStub => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharGzipArchive => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharHasEntry => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharListEntries => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharSetCompression => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharSetFileMetadata => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharSetMetadata => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharSetStub => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharSetZipPassword => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharArchiveError => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharSignHash => &[BuiltinRequirement::Bridge("elephc_phar")],
            RuntimeFnId::ElephcPharSignOpenssl => &[BuiltinRequirement::Bridge("elephc_phar")],
            // Every curl operation needs the `elephc_curl` bridge, which in turn makes
            // `crate::pipeline::backend` require the managed native `curl` package (and
            // transitively `openssl`/`zlib`). This is the whole pay-for-use contract:
            // a program that never reaches one of these ids links none of it.
            RuntimeFnId::CurlEasyBody
            | RuntimeFnId::CurlEasyErrno
            | RuntimeFnId::CurlEasyError
            | RuntimeFnId::CurlEasyGetinfoLong
            | RuntimeFnId::CurlEasyInit
            | RuntimeFnId::CurlEasyPerform
            | RuntimeFnId::CurlEasySetoptLong
            // `CurlAdapterAddr` is deliberately ABSENT: it materializes a runtime label's
            // address and reaches no `elephc_curl_*` symbol, exactly like the two
            // unsupported-option warning ids below it.
            | RuntimeFnId::CurlEasySetCallback
            | RuntimeFnId::CurlEasyCopy
            | RuntimeFnId::CurlEasyPause
            | RuntimeFnId::CurlEasyReset
            | RuntimeFnId::CurlEasyUpkeep
            | RuntimeFnId::CurlStrerror
            | RuntimeFnId::CurlEasyGetinfoDouble
            | RuntimeFnId::CurlEasyStrOp
            | RuntimeFnId::CurlEasySetoptSlist
            | RuntimeFnId::CurlEasySetoptStr
            | RuntimeFnId::CurlOptionKind
            | RuntimeFnId::CurlEasyId
            | RuntimeFnId::CurlMultiInit
            | RuntimeFnId::CurlMultiAdd
            | RuntimeFnId::CurlMultiRemove
            | RuntimeFnId::CurlMultiExec
            | RuntimeFnId::CurlMultiSelect
            | RuntimeFnId::CurlMultiInfoRead
            | RuntimeFnId::CurlMultiSetopt
            | RuntimeFnId::CurlMultiErrno
            | RuntimeFnId::CurlMultiStrerror
            | RuntimeFnId::CurlShareInit
            | RuntimeFnId::CurlShareSetopt
            | RuntimeFnId::CurlShareErrno
            | RuntimeFnId::CurlShareStrerror
            | RuntimeFnId::CurlEasySetShare
            | RuntimeFnId::CurlShareInitPersistent
            | RuntimeFnId::CurlMimeNew
            | RuntimeFnId::CurlMimeAddPart
            | RuntimeFnId::CurlMimePartField
            | RuntimeFnId::CurlMimePost
            | RuntimeFnId::CurlMimeAbort
            | RuntimeFnId::CurlVersion => &[BuiltinRequirement::Bridge("elephc_curl")],
            RuntimeFnId::Gzcompress => &[BuiltinRequirement::SystemLibrary("z")],
            RuntimeFnId::Gzdeflate => &[BuiltinRequirement::SystemLibrary("z")],
            RuntimeFnId::Gzinflate => &[BuiltinRequirement::SystemLibrary("z")],
            RuntimeFnId::Gzuncompress => &[BuiltinRequirement::SystemLibrary("z")],
            RuntimeFnId::Hash => &[BuiltinRequirement::Bridge("elephc_crypto")],
            RuntimeFnId::HashCopy => &[BuiltinRequirement::Bridge("elephc_crypto")],
            RuntimeFnId::HashFile => &[BuiltinRequirement::Bridge("elephc_crypto")],
            RuntimeFnId::HashFinal => &[BuiltinRequirement::Bridge("elephc_crypto")],
            RuntimeFnId::HashHmac => &[BuiltinRequirement::Bridge("elephc_crypto")],
            RuntimeFnId::HashInit => &[BuiltinRequirement::Bridge("elephc_crypto")],
            RuntimeFnId::HashUpdate => &[BuiltinRequirement::Bridge("elephc_crypto")],
            RuntimeFnId::OpensslCipherIvLength
            | RuntimeFnId::OpensslDecrypt
            | RuntimeFnId::OpensslEncrypt
            | RuntimeFnId::OpensslGetCipherMethods => {
                &[BuiltinRequirement::Bridge("elephc_openssl")]
            }
            RuntimeFnId::Iconv
            | RuntimeFnId::IconvGetEncoding
            | RuntimeFnId::IconvMimeDecode
            | RuntimeFnId::IconvMimeDecodeHeaders
            | RuntimeFnId::IconvMimeEncode
            | RuntimeFnId::IconvSetEncoding
            | RuntimeFnId::IconvStrlen
            | RuntimeFnId::IconvStrpos
            | RuntimeFnId::IconvStrrpos
            | RuntimeFnId::IconvSubstr => &[
                BuiltinRequirement::Bridge("elephc_iconv"),
                BuiltinRequirement::MacOsLibrary("iconv"),
            ],
            RuntimeFnId::MbStrlen
            | RuntimeFnId::MbStrwidth
            | RuntimeFnId::MbStrtoupper
            | RuntimeFnId::MbStrtolower
            | RuntimeFnId::MbConvertCase
            | RuntimeFnId::MbUcfirst
            | RuntimeFnId::MbLcfirst
            | RuntimeFnId::MbStrimwidth
            | RuntimeFnId::MbSubstr
            | RuntimeFnId::MbStrcut
            | RuntimeFnId::MbScrub
            | RuntimeFnId::MbTrim
            | RuntimeFnId::MbLtrim
            | RuntimeFnId::MbRtrim
            | RuntimeFnId::MbStrPad
            | RuntimeFnId::MbConvertKana
            | RuntimeFnId::MbSubstrCount
            | RuntimeFnId::MbOrd
            | RuntimeFnId::MbChr
            | RuntimeFnId::MbStrpos
            | RuntimeFnId::MbStripos
            | RuntimeFnId::MbStrrpos
            | RuntimeFnId::MbStrripos
            | RuntimeFnId::MbStrstr
            | RuntimeFnId::MbStristr
            | RuntimeFnId::MbStrrchr
            | RuntimeFnId::MbStrrichr
            | RuntimeFnId::MbLanguage
            | RuntimeFnId::MbInternalEncoding
            | RuntimeFnId::MbHttpOutput
            | RuntimeFnId::MbEncodingAliases
            | RuntimeFnId::MbStrSplit
            | RuntimeFnId::MbSubstituteCharacter
            | RuntimeFnId::MbListEncodings
            | RuntimeFnId::MbDetectOrder
            | RuntimeFnId::MbDetectEncoding
            | RuntimeFnId::MbConvertEncoding
            | RuntimeFnId::MbConvertVariables
            | RuntimeFnId::MbEncodeNumericentity
            | RuntimeFnId::MbDecodeMimeheader
            | RuntimeFnId::MbEncodeMimeheader
            | RuntimeFnId::MbOutputHandler
            | RuntimeFnId::MbGetInfo
            | RuntimeFnId::SharedIni
            | RuntimeFnId::MbParseStr
            | RuntimeFnId::MbSendMail
            | RuntimeFnId::MbHttpInput
            | RuntimeFnId::MbRegexEncoding
            | RuntimeFnId::MbRegexSetOptions
            | RuntimeFnId::MbDecodeNumericentity
            | RuntimeFnId::MbCheckEncoding
            | RuntimeFnId::MbPreferredMimeName => &[BuiltinRequirement::Bridge("elephc_mbstring")],
            RuntimeFnId::Md5 => &[BuiltinRequirement::Bridge("elephc_crypto")],
            RuntimeFnId::Crypt => &[BuiltinRequirement::Bridge("elephc_crypto")],
            RuntimeFnId::Sha1 => &[BuiltinRequirement::Bridge("elephc_crypto")],
            RuntimeFnId::StreamSocketEnableCrypto => &[BuiltinRequirement::Bridge("elephc_tls")],
            _ => &[],
        }
    }

    /// Maps an EIR runtime identity to the shared mbstring engine operation.
    pub const fn mbstring_operation(self) -> Option<elephc_builtin_contract::RuntimeBuiltinId> {
        use elephc_builtin_contract::RuntimeBuiltinId;
        match self {
            Self::MbStrlen => Some(RuntimeBuiltinId::MbStrlen),
            Self::MbStrwidth => Some(RuntimeBuiltinId::MbStrwidth),
            Self::MbStrtoupper => Some(RuntimeBuiltinId::MbStrtoupper),
            Self::MbStrtolower => Some(RuntimeBuiltinId::MbStrtolower),
            Self::MbConvertCase => Some(RuntimeBuiltinId::MbConvertCase),
            Self::MbUcfirst => Some(RuntimeBuiltinId::MbUcfirst),
            Self::MbLcfirst => Some(RuntimeBuiltinId::MbLcfirst),
            Self::MbStrimwidth => Some(RuntimeBuiltinId::MbStrimwidth),
            Self::MbSubstr => Some(RuntimeBuiltinId::MbSubstr),
            Self::MbStrcut => Some(RuntimeBuiltinId::MbStrcut),
            Self::MbScrub => Some(RuntimeBuiltinId::MbScrub),
            Self::MbTrim => Some(RuntimeBuiltinId::MbTrim),
            Self::MbLtrim => Some(RuntimeBuiltinId::MbLtrim),
            Self::MbRtrim => Some(RuntimeBuiltinId::MbRtrim),
            Self::MbStrPad => Some(RuntimeBuiltinId::MbStrPad),
            Self::MbConvertKana => Some(RuntimeBuiltinId::MbConvertKana),
            Self::MbSubstrCount => Some(RuntimeBuiltinId::MbSubstrCount),
            Self::MbOrd => Some(RuntimeBuiltinId::MbOrd),
            Self::MbChr => Some(RuntimeBuiltinId::MbChr),
            Self::MbStrpos => Some(RuntimeBuiltinId::MbStrpos),
            Self::MbStripos => Some(RuntimeBuiltinId::MbStripos),
            Self::MbStrrpos => Some(RuntimeBuiltinId::MbStrrpos),
            Self::MbStrripos => Some(RuntimeBuiltinId::MbStrripos),
            Self::MbStrstr => Some(RuntimeBuiltinId::MbStrstr),
            Self::MbStristr => Some(RuntimeBuiltinId::MbStristr),
            Self::MbStrrchr => Some(RuntimeBuiltinId::MbStrrchr),
            Self::MbStrrichr => Some(RuntimeBuiltinId::MbStrrichr),
            Self::MbLanguage => Some(RuntimeBuiltinId::MbLanguage),
            Self::MbInternalEncoding => Some(RuntimeBuiltinId::MbInternalEncoding),
            Self::MbHttpOutput => Some(RuntimeBuiltinId::MbHttpOutput),
            Self::MbEncodingAliases => Some(RuntimeBuiltinId::MbEncodingAliases),
            Self::MbStrSplit => Some(RuntimeBuiltinId::MbStrSplit),
            Self::MbPreferredMimeName => Some(RuntimeBuiltinId::MbPreferredMimeName),
            Self::MbCheckEncoding => Some(RuntimeBuiltinId::MbCheckEncoding),
            Self::MbSubstituteCharacter => Some(RuntimeBuiltinId::MbSubstituteCharacter),
            Self::MbListEncodings => Some(RuntimeBuiltinId::MbListEncodings),
            Self::MbDetectOrder => Some(RuntimeBuiltinId::MbDetectOrder),
            Self::MbDetectEncoding => Some(RuntimeBuiltinId::MbDetectEncoding),
            Self::MbConvertEncoding => Some(RuntimeBuiltinId::MbConvertEncoding),
            Self::MbConvertVariables => Some(RuntimeBuiltinId::MbConvertVariables),
            Self::MbEncodeNumericentity => Some(RuntimeBuiltinId::MbEncodeNumericentity),
            Self::MbDecodeNumericentity => Some(RuntimeBuiltinId::MbDecodeNumericentity),
            Self::MbDecodeMimeheader => Some(RuntimeBuiltinId::MbDecodeMimeheader),
            Self::MbEncodeMimeheader => Some(RuntimeBuiltinId::MbEncodeMimeheader),
            Self::MbOutputHandler => Some(RuntimeBuiltinId::MbOutputHandler),
            Self::MbGetInfo => Some(RuntimeBuiltinId::MbGetInfo),
            Self::SharedIni => Some(RuntimeBuiltinId::SharedIni),
            Self::MbParseStr => Some(RuntimeBuiltinId::MbParseStr),
            Self::ParseStr => Some(RuntimeBuiltinId::ParseStr),
            Self::MbSendMail => Some(RuntimeBuiltinId::MbSendMail),
            Self::MbHttpInput => Some(RuntimeBuiltinId::MbHttpInput),
            Self::MbRegexEncoding => Some(RuntimeBuiltinId::MbRegexEncoding),
            Self::MbRegexSetOptions => Some(RuntimeBuiltinId::MbRegexSetOptions),
            Self::MbEregMatch => Some(RuntimeBuiltinId::MbEregMatch),
            Self::MbEreg => Some(RuntimeBuiltinId::MbEreg),
            Self::MbEregi => Some(RuntimeBuiltinId::MbEregi),
            Self::MbEregSearchInit => Some(RuntimeBuiltinId::MbEregSearchInit),
            Self::MbEregSearch => Some(RuntimeBuiltinId::MbEregSearch),
            Self::MbEregSearchPos => Some(RuntimeBuiltinId::MbEregSearchPos),
            Self::MbEregSearchRegs => Some(RuntimeBuiltinId::MbEregSearchRegs),
            Self::MbEregSearchGetpos => Some(RuntimeBuiltinId::MbEregSearchGetpos),
            Self::MbEregSearchGetregs => Some(RuntimeBuiltinId::MbEregSearchGetregs),
            Self::MbEregSearchSetpos => Some(RuntimeBuiltinId::MbEregSearchSetpos),
            Self::MbSplit => Some(RuntimeBuiltinId::MbSplit),
            Self::MbEregReplace => Some(RuntimeBuiltinId::MbEregReplace),
            Self::MbEregReplaceCallback => Some(RuntimeBuiltinId::MbEregReplaceCallback),
            Self::MbEregiReplace => Some(RuntimeBuiltinId::MbEregiReplace),
            _ => None,
        }
    }

    /// Returns whether the operation has a proven generic runtime-callable wrapper.
    ///
    /// `Getmypid` qualifies because its wrapper has no parameters to adapt and returns a plain
    /// integer: `$name = "getmypid"; $name()` and `call_user_func($name)` must reach it like PHP.
    /// `Flush` likewise takes nothing and returns null.
    /// The escapers take one string and throw only `ValueError`s their wrapper already raises,
    /// so `foreach (['escapeshellarg', 'escapeshellcmd'] as $f) { $f($s); }` reaches them too.
    /// `Crypt` takes two strings and returns a string, which its wrapper passes through.
    pub const fn runtime_callable_supported(self) -> bool {
        if matches!(self, Self::MbEreg | Self::MbEregi | Self::MbParseStr | Self::ParseStr) { return false; }
        if self.uses_mbstring_runtime() { return true; }
        matches!(
            self,
            RuntimeFnId::Abs
                | RuntimeFnId::ArraySum
                | RuntimeFnId::ArrayProduct
                | RuntimeFnId::CloneWith
                | RuntimeFnId::Count
                | RuntimeFnId::CtypeAlnum
                | RuntimeFnId::CtypeAlpha
                | RuntimeFnId::CtypeCntrl
                | RuntimeFnId::CtypeDigit
                | RuntimeFnId::CtypeGraph
                | RuntimeFnId::CtypeLower
                | RuntimeFnId::CtypePrint
                | RuntimeFnId::CtypePunct
                | RuntimeFnId::CtypeSpace
                | RuntimeFnId::CtypeUpper
                | RuntimeFnId::CtypeXdigit
                | RuntimeFnId::Dir
                | RuntimeFnId::Dl
                | RuntimeFnId::ErrorClearLast
                | RuntimeFnId::ErrorGetLast
                | RuntimeFnId::GetCfgVar
                | RuntimeFnId::GetIncludePath
                | RuntimeFnId::IniParseQuantity
                | RuntimeFnId::ParseIniFile
                | RuntimeFnId::ParseIniString
                | RuntimeFnId::HighlightString
                | RuntimeFnId::HighlightFile
                | RuntimeFnId::ShowSource
                | RuntimeFnId::PhpStripWhitespace
                | RuntimeFnId::GetBrowser
                | RuntimeFnId::PhpIniLoadedFile
                | RuntimeFnId::PhpIniScannedFiles
                | RuntimeFnId::SetIncludePath
                | RuntimeFnId::SetTimeLimit
                | RuntimeFnId::Assert
                | RuntimeFnId::AssertOptions
                | RuntimeFnId::Flush
                | RuntimeFnId::Getmypid
                | RuntimeFnId::Getmyuid
                | RuntimeFnId::Getmygid
                | RuntimeFnId::Getmyinode
                | RuntimeFnId::Getlastmod
                | RuntimeFnId::GetCurrentUser
                | RuntimeFnId::Getrusage
                | RuntimeFnId::SysGetloadavg
                | RuntimeFnId::NlLanginfo
                | RuntimeFnId::Localeconv
                | RuntimeFnId::TimeNanosleep
                | RuntimeFnId::TimeSleepUntil
                | RuntimeFnId::Chroot
                | RuntimeFnId::CliSetProcessTitle
                | RuntimeFnId::CliGetProcessTitle
                | RuntimeFnId::Openlog
                | RuntimeFnId::Syslog
                | RuntimeFnId::Closelog
                | RuntimeFnId::Mail
                | RuntimeFnId::MemoryGetAllocations
                | RuntimeFnId::MemoryGetFrees
                | RuntimeFnId::MemoryGetPeakUsage
                | RuntimeFnId::MemoryGetUsage
                | RuntimeFnId::MemoryResetPeakUsage
                | RuntimeFnId::Gettype
                | RuntimeFnId::InArray
                | RuntimeFnId::Trim
                | RuntimeFnId::Addcslashes
                | RuntimeFnId::EscapeShellArg
                | RuntimeFnId::EscapeShellCmd
                | RuntimeFnId::Crypt
        )
    }

    /// Returns whether this runtime target is one of the `ctype_*` byte predicates.
    pub const fn is_ctype(self) -> bool {
        matches!(
            self,
            Self::CtypeAlnum
                | Self::CtypeAlpha
                | Self::CtypeCntrl
                | Self::CtypeDigit
                | Self::CtypeGraph
                | Self::CtypeLower
                | Self::CtypePrint
                | Self::CtypePunct
                | Self::CtypeSpace
                | Self::CtypeUpper
                | Self::CtypeXdigit
        )
    }

    /// Returns whether a dynamic source value can use this target's generic wrapper.
    pub fn callable_accepts(self, source: Option<&crate::types::PhpType>) -> bool {
        use crate::types::PhpType;
        if self.uses_mbstring_runtime() { return true; }
        let source = source.map(PhpType::codegen_repr);
        match self {
            RuntimeFnId::CloneWith => source.is_none_or(|ty| {
                matches!(ty, PhpType::Object(_) | PhpType::Mixed | PhpType::Union(_))
            }),
            RuntimeFnId::Abs => source.is_none_or(|ty| {
                matches!(
                    ty,
                    PhpType::Bool
                        | PhpType::Float
                        | PhpType::Int
                        | PhpType::Mixed
                        | PhpType::Never
                        | PhpType::TaggedScalar
                        | PhpType::Union(_)
                        | PhpType::Void
                )
            }),
            RuntimeFnId::ArraySum | RuntimeFnId::ArrayProduct | RuntimeFnId::Flush | RuntimeFnId::Getmypid
            | RuntimeFnId::Getmyuid | RuntimeFnId::Getmygid | RuntimeFnId::Getmyinode
            | RuntimeFnId::Getlastmod | RuntimeFnId::GetCurrentUser | RuntimeFnId::SysGetloadavg
            | RuntimeFnId::Localeconv
            | RuntimeFnId::CliGetProcessTitle
            | RuntimeFnId::Closelog
            | RuntimeFnId::ErrorClearLast | RuntimeFnId::ErrorGetLast
            | RuntimeFnId::GetIncludePath
            | RuntimeFnId::PhpIniLoadedFile | RuntimeFnId::PhpIniScannedFiles
            | RuntimeFnId::Gettype | RuntimeFnId::InArray
            | RuntimeFnId::MemoryGetAllocations
            | RuntimeFnId::MemoryGetFrees
            | RuntimeFnId::MemoryGetPeakUsage
            | RuntimeFnId::MemoryGetUsage
            | RuntimeFnId::MemoryResetPeakUsage
            => true,
            RuntimeFnId::Trim
            | RuntimeFnId::Addcslashes
            | RuntimeFnId::EscapeShellArg
            | RuntimeFnId::EscapeShellCmd
            | RuntimeFnId::Dl
            | RuntimeFnId::GetCfgVar
            | RuntimeFnId::IniParseQuantity
            | RuntimeFnId::Crypt
            | RuntimeFnId::SetIncludePath => source.is_none_or(|ty| matches!(ty, PhpType::Str)),
            // These wrappers take their arguments as `mixed` and bind them by php's parameter
            // rules (`set_time_limit()`'s `int`, the `string`, `bool` and `int` of
            // `parse_ini_string()` and `parse_ini_file()`, the `string` and `bool` of the
            // highlighters, `getrusage()`'s `int`, `time_nanosleep()`'s two `int`s,
            // `time_sleep_until()`'s `float`, the `string` of `chroot()`,
            // `cli_set_process_title()` and `dir()`, which checks its `?resource` context itself,
            // the `string` and `int`s of `openlog()` and `syslog()`, and `nl_langinfo()`'s
            // `int`), so a dynamically selected source of any type fits.
            RuntimeFnId::SetTimeLimit
            | RuntimeFnId::Getrusage
            | RuntimeFnId::NlLanginfo
            | RuntimeFnId::TimeNanosleep
            | RuntimeFnId::TimeSleepUntil
            | RuntimeFnId::Chroot
            | RuntimeFnId::Dir
            | RuntimeFnId::CliSetProcessTitle
            | RuntimeFnId::Openlog
            | RuntimeFnId::Syslog
            | RuntimeFnId::Mail
            | RuntimeFnId::ParseIniString
            | RuntimeFnId::ParseIniFile
            | RuntimeFnId::HighlightString
            | RuntimeFnId::HighlightFile
            | RuntimeFnId::ShowSource
            | RuntimeFnId::PhpStripWhitespace => true,
            // `assert()` takes any assertion and checks its description itself, and
            // `assert_options()` takes any value.
            RuntimeFnId::Assert | RuntimeFnId::AssertOptions => true,
            // `get_browser()` binds its `?string` and `bool` itself, so any source type fits.
            RuntimeFnId::GetBrowser => true,
            // ctype accepts PHP's whole `mixed` surface and implements the non-string
            // fallback itself, so a dynamically selected source value always fits.
            RuntimeFnId::CtypeAlnum
            | RuntimeFnId::CtypeAlpha
            | RuntimeFnId::CtypeCntrl
            | RuntimeFnId::CtypeDigit
            | RuntimeFnId::CtypeGraph
            | RuntimeFnId::CtypeLower
            | RuntimeFnId::CtypePrint
            | RuntimeFnId::CtypePunct
            | RuntimeFnId::CtypeSpace
            | RuntimeFnId::CtypeUpper
            | RuntimeFnId::CtypeXdigit => true,
            _ => false,
        }
    }

    /// Accepts a proven callback arity when a builtin's wrapper supports a narrower optional-argument subset.
    pub fn callable_accepts_arity(self, source: Option<&crate::types::PhpType>, arity: Option<usize>) -> bool {
        if self == Self::Count { return arity == Some(1); }
        self.callable_accepts(source)
    }

    /// Returns whether this operation requires the optional regex runtime family.
    pub const fn uses_regex_runtime(self) -> bool {
        matches!(
            self,
            RuntimeFnId::PregMatch
                | RuntimeFnId::PregMatchAll
                | RuntimeFnId::PregReplace
                | RuntimeFnId::PregReplaceCallback
                | RuntimeFnId::PregSplit
                | RuntimeFnId::PregCompile
                | RuntimeFnId::PregMatchCompiled
                | RuntimeFnId::PregFree
        )
    }

    /// Returns whether this operation requires the optional shared mbstring runtime.
    pub const fn uses_mbstring_runtime(self) -> bool {
        self.mbstring_operation().is_some()
    }

    /// Selects the managed Oniguruma runtime separately from ordinary multibyte text and PCRE2.
    pub const fn uses_mbregex_runtime(self) -> bool {
        match self.mbstring_operation() { Some(operation) => operation.is_mbregex(), None => false }
    }

    /// Selects the managed PCRE2 MIME provider only for output MIME matching.
    pub const fn uses_mbstring_mime_runtime(self) -> bool {
        matches!(self, RuntimeFnId::MbOutputHandler)
    }

    /// Returns the scope-cleanup kind stamped into the resource this operation boxes.
    ///
    /// Read twice, and that is the point: the lowering stamps `Some(kind).stamp()` into the
    /// Mixed high payload word, and `lowered_runtime_features` turns the same answer into the
    /// runtime feature bit that decides whether `__rt_mixed_free_deep` emits the matching arm.
    /// One table, so the producer and the destructor cannot drift apart.
    ///
    /// Only kinds with a destructor appear. Every other resource-boxing builtin — `fopen`,
    /// `tmpfile`, `fsockopen`, the socket family — carries kind 1, whose `close()` is a raw
    /// syscall on AArch64 and needs nothing gated.
    pub const fn resource_cleanup_kind(self) -> Option<ResourceCleanupKind> {
        match self {
            RuntimeFnId::Popen => Some(ResourceCleanupKind::PopenPipe),
            RuntimeFnId::Opendir | RuntimeFnId::Dir => Some(ResourceCleanupKind::Directory),
            _ => None,
        }
    }

    /// Returns whether this operation can add an owned OS handle to the resource inventory.
    pub const fn produces_resource_inventory_entry(self) -> bool {
        matches!(
            self,
            RuntimeFnId::Fopen
                | RuntimeFnId::Fsockopen
                | RuntimeFnId::Opendir
                | RuntimeFnId::Dir
                | RuntimeFnId::Popen
                | RuntimeFnId::Tmpfile
                | RuntimeFnId::ElephcFdStream
                | RuntimeFnId::ElephcProcResource
        )
    }

    /// Returns whether this operation can publish PHAR bridge helper symbols.
    pub const fn publishes_phar_symbols(self) -> bool {
        matches!(
            self,
            RuntimeFnId::ElephcPharArchiveError
                | RuntimeFnId::ElephcPharListEntries
                | RuntimeFnId::ElephcPharHasEntry
                | RuntimeFnId::ElephcPharEntryOp
                | RuntimeFnId::ElephcPharGetMetadata
                | RuntimeFnId::ElephcPharGetStub
                | RuntimeFnId::ElephcPharSetMetadata
                | RuntimeFnId::ElephcPharSetStub
                | RuntimeFnId::ElephcPharGetFileMetadata
                | RuntimeFnId::ElephcPharSetFileMetadata
                | RuntimeFnId::ElephcPharGzipArchive
                | RuntimeFnId::ElephcPharBzip2Archive
                | RuntimeFnId::ElephcPharDecompressArchive
                | RuntimeFnId::ElephcPharSignOpenssl
                | RuntimeFnId::ElephcPharSignHash
                | RuntimeFnId::ElephcPharSetZipPassword
                | RuntimeFnId::ElephcPharGetSignatureHash
                | RuntimeFnId::ElephcPharGetSignatureType
                | RuntimeFnId::FileGetContents
                | RuntimeFnId::FilePutContents
                | RuntimeFnId::Fopen
        )
    }

    /// Returns the callback operand inspected for runtime string dispatch, if any.
    pub const fn string_callback_operand_index(self) -> Option<usize> {
        match self {
            RuntimeFnId::ArrayMap
            | RuntimeFnId::CallUserFunc
            | RuntimeFnId::CallUserFuncArray
            | RuntimeFnId::ForwardStaticCall
            | RuntimeFnId::ForwardStaticCallArray => Some(0),
            RuntimeFnId::ArrayFilter
            | RuntimeFnId::ArrayReduce
            | RuntimeFnId::ArrayWalk
            | RuntimeFnId::ArrayWalkRecursive
            | RuntimeFnId::Usort
            | RuntimeFnId::Uksort
            | RuntimeFnId::Uasort
            | RuntimeFnId::IteratorApply
            | RuntimeFnId::PregReplaceCallback
            | RuntimeFnId::ArrayFind | RuntimeFnId::ArrayFindKey
            | RuntimeFnId::ArrayAny
            | RuntimeFnId::ArrayAll => Some(1),
            RuntimeFnId::ArrayUdiff | RuntimeFnId::ArrayUintersect
            | RuntimeFnId::ArrayDiffUkey
            | RuntimeFnId::ArrayIntersectUkey
            | RuntimeFnId::ArrayDiffUassoc
            | RuntimeFnId::ArrayIntersectUassoc
            | RuntimeFnId::ArrayUdiffAssoc
            | RuntimeFnId::ArrayUintersectAssoc
            | RuntimeFnId::ArrayUdiffUassoc
            | RuntimeFnId::ArrayUintersectUassoc
            => Some(2),
            _ => None,
        }
    }

    /// Returns the second callback operand of a builtin that takes two comparators: the key
    /// comparator of `array_udiff_uassoc()` and `array_uintersect_uassoc()`. Every consumer
    /// of `string_callback_operand_index()` that inspects the operand inspects this one too.
    pub const fn second_string_callback_operand_index(self) -> Option<usize> {
        match self {
            RuntimeFnId::ArrayUdiffUassoc | RuntimeFnId::ArrayUintersectUassoc => Some(3),
            _ => None,
        }
    }

    /// Returns every callback operand inspected for runtime string dispatch, in call order.
    pub fn string_callback_operand_indices(self) -> impl Iterator<Item = usize> {
        self.string_callback_operand_index()
            .into_iter()
            .chain(self.second_string_callback_operand_index())
    }

    /// Returns whether this operation performs dynamic callable lookup.
    pub const fn is_callable_lookup(self) -> bool {
        matches!(self, RuntimeFnId::IsCallable)
    }

    /// Returns whether this operation reads a class name from object metadata.
    pub const fn is_class_name_lookup(self) -> bool {
        matches!(self, RuntimeFnId::GetClass | RuntimeFnId::GetParentClass)
    }

    /// Returns whether this operation registers a stream wrapper or filter class.
    pub const fn is_stream_registration(self) -> bool {
        matches!(
            self,
            RuntimeFnId::StreamWrapperRegister
                | RuntimeFnId::StreamFilterRegister
        )
    }

    /// Returns the ownership and argument-aliasing contract for this operation.
    pub const fn result_ownership(
        self,
    ) -> crate::builtins::semantics::BuiltinResultOwnership {
        use crate::builtins::semantics::BuiltinResultOwnership;
        if matches!(self, RuntimeFnId::MbDetectOrderSingle | RuntimeFnId::ElephcPgLegacyHandle | RuntimeFnId::ElephcPgWeakConnection | RuntimeFnId::ElephcPgRuntimeFetch) {
            return BuiltinResultOwnership::Fresh;
        }
        // Decoding always constructs an independent Mixed graph. String payloads are
        // persisted from decoder scratch; no result borrows the source argument pin.
        if matches!(
            self,
            RuntimeFnId::JsonDecode
                | RuntimeFnId::JsonEncodeStr
                | RuntimeFnId::ElephcSetlocaleQuery
                | RuntimeFnId::ElephcSetlocaleSet
        ) {
            return BuiltinResultOwnership::Fresh;
        }
        if matches!(self, RuntimeFnId::JsonDecodeCount) {
            return BuiltinResultOwnership::NonHeap;
        }
        if self.uses_mbstring_runtime() {
            return if matches!(self, Self::MbStrlen | Self::MbStrwidth | Self::MbSubstrCount | Self::MbCheckEncoding
                | Self::MbEregMatch | Self::MbEreg | Self::MbEregi | Self::MbParseStr | Self::ParseStr | Self::MbSendMail | Self::MbEregSearchInit | Self::MbEregSearch | Self::MbEregSearchGetpos | Self::MbEregSearchSetpos) {
                BuiltinResultOwnership::NonHeap
            } else { BuiltinResultOwnership::Fresh };
        }
        // `intval($value, $base)` hands back a raw machine integer, never storage. Leaving it
        // in the default `MayAliasArguments` bucket would keep an owned subject temporary
        // alive for the integer's whole lifetime, which is the leak shape already documented
        // for `Strpos` and `Strtr` below.
        if matches!(
            self,
            RuntimeFnId::MemoryGetAllocations
                | RuntimeFnId::MemoryGetFrees
                | RuntimeFnId::MemoryGetPeakUsage
                | RuntimeFnId::MemoryGetUsage
                | RuntimeFnId::MemoryResetPeakUsage
                | RuntimeFnId::IntvalBase
                // File writes return a bare byte count, never either input string.
                | RuntimeFnId::FilePutContents
                // The first byte is a scalar integer, independent of its source string.
                | RuntimeFnId::Ord
                // Raw-memory writes return only the byte count, never the borrowed input string.
                | RuntimeFnId::PtrWriteString
                // Brigade insertion mutates its inputs and returns no owning value.
                | RuntimeFnId::StreamBucketAppend
                | RuntimeFnId::StreamBucketPrepend
                | RuntimeFnId::ElephcPtrWriteString
                | RuntimeFnId::TokenizerErrorLocation
                // A compiled pattern handle and a match status are machine integers that
                // never borrow the pattern or the subject string.
                | RuntimeFnId::PregCompile
                | RuntimeFnId::PregMatchCompiled
                // The proc prelude's resource readers answer machine integers, and the
                // closer answers nothing; none can keep its operand cell alive.
                | RuntimeFnId::ElephcResourceClose
                | RuntimeFnId::ElephcResourceKind
                | RuntimeFnId::ElephcResourcePayload
                // The `$rest_index` of the last `getopt()` call is a machine integer, and its
                // guard and settle answer nothing.
                | RuntimeFnId::GetoptRestIndex
                | RuntimeFnId::ExecStatus
                | RuntimeFnId::GetoptLongOptionsGuard
                | RuntimeFnId::GetoptTakeThrow
                | RuntimeFnId::GetoptTakeLongOptions
                | RuntimeFnId::GetoptSettle
                // Both array mutators answer the resulting element count. The returned
                // machine integer cannot keep any variadic value operand alive.
                | RuntimeFnId::ArrayPush
                | RuntimeFnId::ArrayUnshift
                | RuntimeFnId::ArrayAny
                | RuntimeFnId::ArrayAll
                | RuntimeFnId::ArrayFilterCountMod
                | RuntimeFnId::ArrayElementTypeCheck
                | RuntimeFnId::ArraySumInt
                | RuntimeFnId::ArraySumProbeSmall
                | RuntimeFnId::ArraySumIntCached
                | RuntimeFnId::ArrayMapSumAddInt
                | RuntimeFnId::ArrayMapSumProbeInt
                | RuntimeFnId::ArrayMapSumAddIntCached
                | RuntimeFnId::ArrayMapSumAddSafe
                | RuntimeFnId::AbsInt
                | RuntimeFnId::Base64EncodedLen
                | RuntimeFnId::StrposInt
                | RuntimeFnId::StriposInt
                | RuntimeFnId::StrrposInt
                | RuntimeFnId::StrriposInt
                | RuntimeFnId::StrstrLen
                | RuntimeFnId::ChunkSplitLen
                | RuntimeFnId::Bin2HexLen
                | RuntimeFnId::StrSplitCount
                | RuntimeFnId::Base64DecodedLen
                | RuntimeFnId::ParseUrlCount
                | RuntimeFnId::CountCharsDistinct
                | RuntimeFnId::InetPtonLen
                | RuntimeFnId::Ip2longInt
                | RuntimeFnId::StripTagsLen
                | RuntimeFnId::SqrtAddInt
                | RuntimeFnId::SqrtSumRange
                | RuntimeFnId::BcComp | RuntimeFnId::BcNumberComp
                | RuntimeFnId::BcScale
                // `iconv_set_encoding()` answers with a bare boolean.
                | RuntimeFnId::IconvSetEncoding
                // `error_clear_last()` answers nothing and `dl()` a bare `false`.
                | RuntimeFnId::ErrorClearLast
                | RuntimeFnId::Dl
                // `ini_parse_quantity()` answers a bare integer, `set_time_limit()` `true`,
                // `time_sleep_until()`, `chroot()` and `cli_set_process_title()` a bare boolean.
                | RuntimeFnId::IniParseQuantity
                | RuntimeFnId::SetTimeLimit
                | RuntimeFnId::TimeSleepUntil
                | RuntimeFnId::Chroot
                | RuntimeFnId::CliSetProcessTitle
                // `openlog()`, `syslog()` and `closelog()` answer a bare `true`.
                | RuntimeFnId::Openlog
                | RuntimeFnId::Syslog
                | RuntimeFnId::Closelog
                // `mail()` answers whether the command took the message.
                | RuntimeFnId::Mail
                // `assert()` and the zend.assertions guard answer a bare boolean.
                | RuntimeFnId::Assert
                | RuntimeFnId::ElephcAssertionsEnabled
                // `buffer_ptr()` answers the raw payload address of a scalar buffer handle.
                | RuntimeFnId::BufferPtr
                // The clone override reference guard answers nothing at all: it returns or
                // throws, so a result temporary would only keep the override array alive.
                | RuntimeFnId::ElephcCloneOverrideReferenceGuard
                // `in_array()` answers a bool, so no result temporary may keep an owned haystack
                // alive (the default bucket did when `$strict` was written).
                | RuntimeFnId::InArray
        ) {
            return BuiltinResultOwnership::NonHeap;
        }
        // Every other iconv entry point boxes a freshly built string, integer, or array,
        // so its result never aliases an argument. `zval_unpack` builds a new Elephc value
        // from a C zval its only argument points to, which is not refcounted storage.
        if matches!(
            self,
            RuntimeFnId::ZvalUnpack
                | RuntimeFnId::ElephcZvalUnpack
                | RuntimeFnId::Iconv
                | RuntimeFnId::IconvGetEncoding
                | RuntimeFnId::IconvMimeDecode
                | RuntimeFnId::IconvMimeDecodeHeaders
                | RuntimeFnId::IconvMimeEncode
                | RuntimeFnId::IconvStrlen
                | RuntimeFnId::IconvStrpos
                | RuntimeFnId::IconvStrrpos
                | RuntimeFnId::IconvSubstr
        ) {
            return BuiltinResultOwnership::Fresh;
        }
        // The two OPcache runtime-status string helpers hand back a BORROWED `(ptr, len)`
        // into a thread-local buffer, which the lowering immediately copies with
        // `__rt_str_persist`. That copy is owned heap storage and somebody has to free it.
        //
        // Left in the default `MayAliasArguments` bucket they were classified as scratch
        // strings by `value_is_scratch_string`, whose whole purpose is to DROP the release —
        // correct for a pointer into `_concat_buf`, wrong for a persisted copy. MEASURED:
        // `opcache_get_status(true)` over a six-script runtime cache grew `live_blocks` from
        // 146 at one call to 1550 at forty, about five blocks per cached script per call. A
        // `--web` status endpoint leaked on every request.
        if matches!(
            self,
            RuntimeFnId::ElephcOpcacheRtScriptPath | RuntimeFnId::ElephcOpcacheRtBlacklistEntry
        ) {
            return BuiltinResultOwnership::Fresh;
        }
        // The curl status/answer operations hand back a raw machine value — a `CURLcode`
        // or a 0/1 acceptance flag — never storage. Their one operand is the boxed Mixed
        // handle cell, so the default `MayAliasArguments` bucket would keep that owned
        // temporary alive for the integer's whole lifetime: the leak shape already
        // documented for `IntvalBase` above, except here the temporary owns a live
        // libcurl handle, so the leak would also keep a socket and its TLS session open.
        if matches!(
            self,
            RuntimeFnId::CurlEasyErrno
                | RuntimeFnId::CurlEasyPerform
                | RuntimeFnId::CurlEasySetoptLong
                | RuntimeFnId::CurlEasySetoptSlist
                | RuntimeFnId::CurlEasySetoptStr
                // Installing a callback answers a bare 0/1 acceptance flag; the pointers
                // it forwards are borrowed by the bridge, never storage it hands back.
                | RuntimeFnId::CurlEasySetCallback
                // A bare machine address with no operands at all: nothing to alias.
                | RuntimeFnId::CurlAdapterAddr
                // `curl_reset`/`curl_upkeep` answer a bare acceptance flag and
                // `curl_pause` a bare `CURLcode`; none of the three produces storage.
                | RuntimeFnId::CurlEasyPause
                | RuntimeFnId::CurlEasyReset
                | RuntimeFnId::CurlEasyUpkeep
                // A pure table lookup: it hands back a small integer kind code and takes
                // no handle at all, so there is no storage and nothing to alias.
                | RuntimeFnId::CurlOptionKind
                // A pure diagnostic: it returns nothing at all, so there is certainly no
                // storage for the caller to keep an argument temporary alive for.
                | RuntimeFnId::CurlSetoptUnsupportedWarning
                | RuntimeFnId::CurlMultiSetoptUnsupportedWarning
                // Every multi operation below hands back a raw machine integer — a
                // `CURLMcode`, a ready-descriptor count, a packed (running, code) pair, or
                // one completion-queue field — never storage. `CurlEasyId` merely unboxes
                // the id the handle cell already carries, which is the purest case of all:
                // it allocates nothing and reads no bridge state.
                | RuntimeFnId::CurlEasyId
                | RuntimeFnId::CurlMultiAdd
                | RuntimeFnId::CurlMultiRemove
                | RuntimeFnId::CurlMultiExec
                | RuntimeFnId::CurlMultiSelect
                | RuntimeFnId::CurlMultiInfoRead
                | RuntimeFnId::CurlMultiSetopt
                | RuntimeFnId::CurlMultiErrno
                // The share operations answer the identical shape: `CurlShareSetopt` a
                // three-way `CURLSHcode`-derived status, `CurlShareErrno` a bare
                // `CURLSHcode`, `CurlEasySetShare` a bare acceptance flag — none of the
                // three produces storage, and their handle operand(s) must not be kept
                // alive by a default `MayAliasArguments` bucket that assumes otherwise.
                | RuntimeFnId::CurlShareSetopt
                | RuntimeFnId::CurlShareErrno
                | RuntimeFnId::CurlEasySetShare
                // The mime builder entry points every answer a bare `0`/`1`
                // acceptance flag — never storage — for the identical reason: their one
                // (or, for `CurlMimePartField`, two) operand(s) is a boxed Mixed handle
                // cell, and the default `MayAliasArguments` bucket would keep it (and the
                // live libcurl handle/socket it owns) alive for the boolean's whole
                // lifetime.
                | RuntimeFnId::CurlMimeNew
                | RuntimeFnId::CurlMimeAddPart
                | RuntimeFnId::CurlMimePartField
                | RuntimeFnId::CurlMimePost
                | RuntimeFnId::CurlMimeAbort
        ) {
            return BuiltinResultOwnership::NonHeap;
        }
        if matches!(
            self,
            RuntimeFnId::Abs
                | RuntimeFnId::BcAdd | RuntimeFnId::BcNumberAdd
                | RuntimeFnId::BcCeil | RuntimeFnId::BcNumberCeil | RuntimeFnId::BcNumberCreate
                | RuntimeFnId::BcDiv | RuntimeFnId::BcNumberDiv
                | RuntimeFnId::BcDivmod | RuntimeFnId::BcNumberDivmod
                | RuntimeFnId::BcFloor | RuntimeFnId::BcNumberFloor
                | RuntimeFnId::BcMod | RuntimeFnId::BcNumberMod
                | RuntimeFnId::BcMul | RuntimeFnId::BcNumberMul
                | RuntimeFnId::BcPow | RuntimeFnId::BcNumberPow
                | RuntimeFnId::BcPowmod | RuntimeFnId::BcNumberPowmod
                | RuntimeFnId::BcRound | RuntimeFnId::BcNumberRound
                | RuntimeFnId::BcSqrt | RuntimeFnId::BcNumberSqrt
                | RuntimeFnId::BcSub | RuntimeFnId::BcNumberSub
                | RuntimeFnId::ArrayChunk
                | RuntimeFnId::ArrayColumn
                | RuntimeFnId::ArrayCombine
                | RuntimeFnId::ArrayDiff
                // The pair set operations build their result with `__rt_hash_new` exactly like
                // `array_diff`, so it never aliases an operand; in the default bucket a named
                // operand's call-argument pin was never released. `array_merge_recursive` builds
                // its result the same way and leaked its whole first table.
                | RuntimeFnId::ArrayDiffAssoc
                | RuntimeFnId::ArrayIntersectAssoc
                | RuntimeFnId::ArrayMergeRecursive
                // The key-set helpers build their result with `__rt_hash_new` and retain each
                // copied value, so the hash is never an argument. Left in the default
                // `MayAliasArguments` bucket, the result of `array_diff_key($h, $g)` and
                // `array_intersect_key($h, $g)` was never released (four blocks per call).
                | RuntimeFnId::ArrayDiffKey
                | RuntimeFnId::ArrayIntersectKey
                | RuntimeFnId::ArrayFill
                | RuntimeFnId::ArrayFillKeys
                // Every `array_flip` lowering allocates its destination table before writing a
                // single entry — `__rt_hash_flip` calls `__rt_hash_new`, the indexed helpers
                // call `__rt_array_new` — so the result can never alias the source. The default
                // `MayAliasArguments` bucket suppressed the release of an owned source
                // temporary, which leaked the whole source table on `array_flip(build())` while
                // the same call through a named local stayed clean. Its Fresh-owning siblings
                // `ArrayKeys` / `ArrayValues` were already listed here; this was the gap.
                | RuntimeFnId::ArrayCountValues
                | RuntimeFnId::ArrayFlip
                | RuntimeFnId::ArrayFind | RuntimeFnId::ArrayFindKey
                | RuntimeFnId::ArrayFilter
                | RuntimeFnId::ArrayIntersect
                | RuntimeFnId::ArrayKeys
                | RuntimeFnId::ArrayMap
                | RuntimeFnId::ArrayMapSumAdd
                | RuntimeFnId::ArrayMerge
                | RuntimeFnId::ArrayPad
                | RuntimeFnId::ArrayPop
                // Bucket construction and brigade extraction transfer an independent boxed owner.
                | RuntimeFnId::StreamBucketNew
                | RuntimeFnId::StreamBucketMakeWriteable
                // `key()`/`current()` and the seek family all hand back a cell built by
                // `__rt_mixed_from_value`, which persists strings and increfs containers, so
                // the box is independently owned and never aliases the receiving array.
                | RuntimeFnId::ArrayPtrKey
                | RuntimeFnId::ArrayPtrValue
                // Array-edge value/key functions box their answer through the same
                // `__rt_mixed_from_value` / `__rt_array_get_mixed_key` paths, so the cell is
                // independently owned and never aliases the source array.
                | RuntimeFnId::ArrayFirst
                | RuntimeFnId::ArrayLast
                | RuntimeFnId::ArrayKeyFirst
                | RuntimeFnId::ArrayKeyLast
                | RuntimeFnId::ArrayProduct
                | RuntimeFnId::ArrayReduce
                | RuntimeFnId::ArrayReplace
                | RuntimeFnId::ArrayReplaceRecursive
                | RuntimeFnId::ArrayReverse
                // `array_search()` boxes a COPY of the matching key (or false), never a view into
                // the haystack, so an owned haystack operand can be released after the call; the
                // default bucket kept it alive when `$strict` was written (one leaked haystack).
                | RuntimeFnId::ArraySearch
                | RuntimeFnId::ArrayShift
                | RuntimeFnId::ArraySlice
                | RuntimeFnId::ArraySum
                // Comparator set operations always allocate a fresh hash-backed result and
                // retain each selected value independently of both borrowed source operands.
                | RuntimeFnId::ArrayUdiff
                | RuntimeFnId::ArrayUintersect
                | RuntimeFnId::ArrayChangeKeyCase
                // The translation table is a hash built for the call.
                | RuntimeFnId::GetHtmlTranslationTable
                | RuntimeFnId::ArrayDiffUkey
                | RuntimeFnId::ArrayIntersectUkey
                | RuntimeFnId::ArrayDiffUassoc
                | RuntimeFnId::ArrayIntersectUassoc
                | RuntimeFnId::ArrayUdiffAssoc
                | RuntimeFnId::ArrayUintersectAssoc
                | RuntimeFnId::ArrayUdiffUassoc
                | RuntimeFnId::ArrayUintersectUassoc
                | RuntimeFnId::ArrayUnique
                | RuntimeFnId::ArrayValues
                // `base64_decode()`'s result is `string|false`, so its lowering boxes BOTH
                // arms into a fresh Mixed cell and `__rt_mixed_from_value` persists (copies)
                // the decoded payload. Nothing handed back points into the encoded subject,
                // so the default `MayAliasArguments` bucket would only keep an owned subject
                // temporary alive for the boxed result's whole lifetime.
                | RuntimeFnId::Base64Decode
                // The crypto bridge allocates independent digest strings and hash contexts.
                | RuntimeFnId::Hash
                | RuntimeFnId::HashCopy
                | RuntimeFnId::HashFile
                | RuntimeFnId::HashFinal
                | RuntimeFnId::HashHmac
                | RuntimeFnId::HashInit
                // Compression allocates independent output storage, including failure cells.
                | RuntimeFnId::Gzcompress
                | RuntimeFnId::Gzdeflate
                | RuntimeFnId::Gzinflate
                | RuntimeFnId::Gzuncompress
                // hexdec()/bindec()/octdec() box their `int|float` answer through
                // `__rt_mixed_from_value`, so the cell handed back is a fresh allocation
                // that cannot alias the parsed subject string.
                // Every `count_chars()` shape allocates its own result: modes 0-2 build a
                // brand-new tally hash and modes 3-4 hand back a `__rt_str_persist`-owned
                // byte list, so nothing returned can alias the subject string.
                | RuntimeFnId::CountChars
                | RuntimeFnId::Bindec
                | RuntimeFnId::Hexdec
                | RuntimeFnId::Octdec
                // The curl operations that DO produce storage all allocate it fresh and
                // can never alias an argument: `CurlEasyInit` boxes a brand-new Mixed
                // handle cell (there is no argument to alias), `CurlEasyBody` /
                // `CurlEasyError` / `CurlVersion` copy bytes out of bridge-owned buffers
                // through `__rt_str_persist` — deliberately, because those buffers are
                // only borrowed until the next call on the same handle — and
                // `CurlEasyGetinfoLong` boxes its `int`/`false` answer through
                // `__rt_mixed_from_value` from a stack out-parameter, never from the
                // handle argument's own storage.
                | RuntimeFnId::CurlEasyBody
                | RuntimeFnId::CurlEasyError
                // `curl_copy_handle` boxes a BRAND-NEW handle id: the copy shares no
                // storage with the handle it was duplicated from, so treating it as an
                // alias would keep the source's temporary (and its socket and TLS
                // session) alive for the copy's whole lifetime. `curl_strerror` copies
                // libcurl's `'static` message text into an owned string.
                | RuntimeFnId::CurlEasyCopy
                | RuntimeFnId::CurlStrerror
                | RuntimeFnId::CurlEasyGetinfoDouble
                | RuntimeFnId::CurlEasyGetinfoLong
                | RuntimeFnId::CurlEasyInit
                // Its bytes are copied out of the bridge's borrowed scratch buffer and
                // boxed by `__rt_mixed_from_value`, which persists the string, so the
                // cell handed back owns storage no argument shares.
                | RuntimeFnId::CurlEasyStrOp
                // `curl_multi_init()` boxes a brand-new resource-kind-7 Mixed cell (there
                // is no argument to alias) and `curl_multi_strerror()` copies libcurl's
                // `'static` `CURLMcode` text into an owned string, exactly as their easy
                // siblings above do.
                | RuntimeFnId::CurlMultiInit
                | RuntimeFnId::CurlMultiStrerror
                // `curl_share_init()`/`curl_share_init_persistent()` box a brand-new
                // resource-kind-8 Mixed cell (there is no argument to alias — the
                // persistent form's one argument is a CSV STRING, never a handle) and
                // `curl_share_strerror()` copies libcurl's `'static` `CURLSHcode` text
                // into an owned string, exactly as their easy/multi siblings above do.
                | RuntimeFnId::CurlShareInit
                | RuntimeFnId::CurlShareInitPersistent
                | RuntimeFnId::CurlShareStrerror
                | RuntimeFnId::CurlVersion
                // Every property slot is re-boxed through `__rt_mixed_from_value`,
                // which persists strings and increfs containers, so the cell handed
                // back is independently owned and never aliases the source object's
                // storage — the caller may release it like any other temporary.
                | RuntimeFnId::ElephcObjectPropValue
                // Both disk-space helpers box their float-or-false answer through
                // `__rt_mixed_from_value`; the fresh cell cannot alias the directory string.
                | RuntimeFnId::DiskFreeSpace
                | RuntimeFnId::DiskTotalSpace
                | RuntimeFnId::Explode
                | RuntimeFnId::Fgetcsv
                // `str_getcsv()` persists every field into a brand-new indexed array.
                | RuntimeFnId::StrGetcsv
                | RuntimeFnId::FileGetContents
                // Stream results own new cells and cannot retain the filename, mode,
                // or input resource temporary through a returned argument alias.
                | RuntimeFnId::Fopen
                | RuntimeFnId::ElephcFdStream
                | RuntimeFnId::ElephcProcResource
                | RuntimeFnId::StreamGetContents
                // Writes box a fresh count or false and only borrow the input bytes.
                | RuntimeFnId::Fwrite
                | RuntimeFnId::Fputcsv
                // Filter attachment boxes a fresh resource or false; names are only compared.
                | RuntimeFnId::StreamFilterAppend
                | RuntimeFnId::StreamFilterPrepend
                // These mixed-return helpers always allocate a new result cell. Date
                // decomposition boxes a newly allocated hash, `strtotime` boxes its scalar
                // answer, `hrtime` boxes either a scalar or a new hash, and grapheme reversal
                // boxes both its string and false paths. None can alias an argument.
                | RuntimeFnId::Getdate
                | RuntimeFnId::Hrtime
                // `error_get_last()` boxes null or a newly built hash of copied strings.
                | RuntimeFnId::ErrorGetLast
                // The script identity readers box an integer or `false`, `get_current_user()`
                // persists a copy of the user name, and `getrusage()` and `sys_getloadavg()`
                // box a newly built hash or `false`. `nl_langinfo()` boxes a copy of libc's
                // string or `false`, `localeconv()` a newly built hash.
                | RuntimeFnId::NlLanginfo
                | RuntimeFnId::Localeconv
                | RuntimeFnId::Getmyuid
                | RuntimeFnId::Getmygid
                | RuntimeFnId::Getmyinode
                | RuntimeFnId::Getlastmod
                | RuntimeFnId::GetCurrentUser
                | RuntimeFnId::Getrusage
                | RuntimeFnId::SysGetloadavg
                // `time_nanosleep()` boxes `true`, `false` or a newly built array.
                | RuntimeFnId::TimeNanosleep
                // `cli_get_process_title()` boxes a copy of the title, or null.
                | RuntimeFnId::CliGetProcessTitle
                // `getopt()` boxes a newly built hash of copied strings, or `false`.
                | RuntimeFnId::Getopt
                // `parse_ini_string()` and `parse_ini_file()` box a newly built hash of persisted
                // values, or `false`.
                | RuntimeFnId::ParseIniString
                | RuntimeFnId::ParseIniFile
                // The ini configuration functions box a copy of a runtime or data string, or
                // `false`, and never hand back an argument.
                | RuntimeFnId::GetCfgVar
                | RuntimeFnId::GetIncludePath
                | RuntimeFnId::PhpIniLoadedFile
                | RuntimeFnId::PhpIniScannedFiles
                | RuntimeFnId::SetIncludePath
                | RuntimeFnId::ElephcIniSetIncludePath
                // The `max_execution_time` accessors answer a copy of the runtime's text.
                | RuntimeFnId::ElephcIniTimeLimitGet
                | RuntimeFnId::ElephcIniTimeLimitSet
                // So do the assertion directive accessors, and `assert_options()` boxes an
                // integer, null or a copy of the stored callback.
                | RuntimeFnId::ElephcIniAssertGet
                | RuntimeFnId::ElephcIniAssertSet
                | RuntimeFnId::AssertOptions
                // The highlight directive accessors answer a copy of the runtime's text, and the
                // highlighters a boolean, a copy of their internal output buffer or a box of it.
                | RuntimeFnId::ElephcIniHighlightGet
                | RuntimeFnId::ElephcIniHighlightSet
                | RuntimeFnId::HighlightString
                | RuntimeFnId::HighlightFile
                | RuntimeFnId::ShowSource
                | RuntimeFnId::PhpStripWhitespace
                // `get_browser()` boxes a new object or array of copied strings, or `false`.
                | RuntimeFnId::GetBrowser
                // `getcwd()` takes NO arguments, so its result cannot alias one by
                // construction; `__rt_getcwd` copies the kernel's buffer out through
                // `__rt_str_persist`. The default `MayAliasArguments` bucket made
                // `value_is_scratch_string` treat that owned block as concat scratch and skip
                // its release, leaking one block per call — measured unbounded, 10 calls left
                // 10 live blocks, so a `--web` worker calling it per request grows forever.
                | RuntimeFnId::Getcwd
                // `http_build_query()` persists the text it streamed into its own buffer.
                | RuntimeFnId::HttpBuildQuery
                | RuntimeFnId::GraphemeStrrev
                // `getenv($name)` boxes `false` or an owned copy made by `__rt_str_persist`
                // in a fresh Mixed cell. `getenv()` owns a newly built environment hash.
                // Neither result can alias an argument, so the default `MayAliasArguments`
                // bucket would keep an owned name temporary — and skip releasing the hash.
                | RuntimeFnId::Getenv
                | RuntimeFnId::GetObjectVars
                | RuntimeFnId::CloneWith
                // The join lowerer persists every result before retiring normalized
                // input values, so destructor reentry cannot overwrite returned bytes.
                | RuntimeFnId::Implode
                | RuntimeFnId::Join
                | RuntimeFnId::IteratorToArray
                // `json_encode()` builds its text in fresh storage and persists it; the result
                // is new bytes, never a slice of the encoded value. Same leak shape as the
                // three siblings already documented below.
                | RuntimeFnId::JsonEncode
                | RuntimeFnId::Localtime
                // `microtime()` formats into fresh storage from the clock; it has no string
                // argument to alias. Its float mode is non-heap and unaffected.
                | RuntimeFnId::Microtime
                // Every `min()` / `max()` return path materializes fresh storage rather
                // than handing back argument storage: the scalar forms return a plain
                // register value, a `Mixed` result is boxed through
                // `__rt_mixed_from_value` (which persists strings and increfs heap
                // children), and the single-array string reduction runs its borrowed
                // winner through `__rt_str_persist`. Leaving them in the default
                // `MayAliasArguments` bucket suppressed nothing useful and leaked the
                // boxed `Mixed` result of `min([...])`.
                | RuntimeFnId::Max
                | RuntimeFnId::Min
                | RuntimeFnId::ObGetClean
                | RuntimeFnId::ObGetContents
                | RuntimeFnId::ObGetFlush
                | RuntimeFnId::ObGetLength
                | RuntimeFnId::ObGetStatus
                | RuntimeFnId::ObListHandlers
                | RuntimeFnId::OpensslCipherIvLength
                | RuntimeFnId::OpensslDecrypt
                | RuntimeFnId::OpensslEncrypt
                | RuntimeFnId::OpensslGetCipherMethods
                | RuntimeFnId::ParseUrl
                // `preg_match()` boxes `int|false` through `__rt_mixed_from_value`.
                // That cell is fresh and does not alias the pattern, subject, or capture array.
                | RuntimeFnId::PregMatch
                | RuntimeFnId::PregMatchAll
                | RuntimeFnId::PregReplace
                | RuntimeFnId::PregSplit
                // print_r renders into the `_print_r_ptr` raw buffer and `__rt_pr_finish`
                // copies those bytes out through `__rt_str_persist`, so every mode returns
                // storage that is freshly allocated and cannot alias an argument: return mode
                // yields an owned heap string, echo mode a non-heap `true`, and the runtime-flag
                // mode a fresh Mixed cell. The default `MayAliasArguments` bucket made
                // `value_is_scratch_string` classify the return-mode string as concat scratch and
                // skip its release, leaking one block per `print_r($v, true)` call.
                | RuntimeFnId::PrintR
                | RuntimeFnId::PtrReadString
                | RuntimeFnId::ElephcPtrReadString
                | RuntimeFnId::Range
                | RuntimeFnId::StrSplit
                | RuntimeFnId::Strtotime
                // Every `str_word_count()` shape allocates its own result: format 0 is a plain
                // integer, format 1 pushes persisted copies into a brand-new indexed array, and
                // format 2 persists each word before inserting it into a brand-new hash. Nothing
                // handed back can alias the subject or the character-list argument.
                | RuntimeFnId::StrWordCount
                // addcslashes writes into a concat reservation and publishes it, so the result
                // never aliases the subject or the character list.
                | RuntimeFnId::Addcslashes
                | RuntimeFnId::Stripos
                | RuntimeFnId::Strpos
                | RuntimeFnId::Strripos
                | RuntimeFnId::Strrpos
                // `strip_tags()` publishes its concat reservation and then persists it before
                // returning. Scratch results are copied, while a sole oversized reservation is
                // adopted in place; either path hands the caller one fresh owned string.
                | RuntimeFnId::StripTags
                // `strtr()` writes into a reservation taken from `__rt_concat_reserve` and then
                // copies the finished bytes into owned heap storage through `__rt_str_persist`,
                // releasing the reservation afterwards, so the result is caller-owned and can
                // never alias the subject, the pair array, or the byte lists.
                | RuntimeFnId::Strtr
                // `strstr()` and `stristr()` return `string|false`, so lowering boxes both arms into a
                // fresh Mixed cell and `__rt_mixed_from_value` persists (copies) the string
                // payload — it no longer hands back a borrowed slice of the haystack. Leaving
                // it in the default `MayAliasArguments` bucket kept an owned haystack
                // temporary alive for the boxed result's whole lifetime, which leaked one
                // block per iteration for `strstr($h, $cond ? "a" : "b")` in a loop.
                | RuntimeFnId::Strstr
                | RuntimeFnId::Stristr
                | RuntimeFnId::Strpbrk
                // `strrchr()` shares that lowering, so its boxed result is a fresh copy too.
                | RuntimeFnId::Strrchr
                | RuntimeFnId::ConvertUudecode
                | RuntimeFnId::Unpack
                | RuntimeFnId::Strtok
                | RuntimeFnId::VersionCompare
                // `tempnam()` persists the path written by `mkstemp()` into its local buffer.
                | RuntimeFnId::Tempnam
                // `array_splice()` always answers with the array `__rt_array_new` allocated for
                // the removed window; the receiver is mutated through its by-reference slot and
                // is never handed back. The default `MayAliasArguments` bucket suppressed the
                // release of an owned `$replacement` argument, so `array_splice($a, 1, 2, [9])`
                // leaked the literal replacement array on every call.
                | RuntimeFnId::ArraySplice
                | RuntimeFnId::ZvalUnpack
                | RuntimeFnId::ElephcZvalUnpack
                // Parsed values own their storage independently of the wire input and options.
                | RuntimeFnId::Unserialize
                // `dir()` boxes a newly allocated Directory object, or `false` on failure.
                | RuntimeFnId::Dir
                // Success copies the owned output buffer into a Mixed string and releases
                // that buffer. An invalid pattern or the removed `/e` modifier boxes PHP
                // null. Neither cell aliases an argument.
                | RuntimeFnId::PregReplaceCallback
                // A command's last line and its collected lines are fresh cells. Fresh, and not
                // an alias of `$output`: the array shares storage with it only by reference count.
                | RuntimeFnId::Exec
                | RuntimeFnId::ExecOutputInit
                | RuntimeFnId::ExecOutput
                | RuntimeFnId::System
                | RuntimeFnId::Passthru
                // `shell_exec` reserves or persists its own result; failure copies the
                // empty output rather than aliasing an argument.
                | RuntimeFnId::ShellExec
                // These string transforms always answer with a fresh mutable copy. The
                // caller persists it for assignment and may then release the original result.
                | RuntimeFnId::StrPad
                | RuntimeFnId::Ucfirst
                | RuntimeFnId::Lcfirst
                | RuntimeFnId::Ucwords
        ) {
            BuiltinResultOwnership::Fresh
        } else if matches!(
            self,
            RuntimeFnId::BaseConvert
                // Reads produce independent scratch or heap bytes. User-filter callbacks
                // transfer owned returns and persist borrowed strings before returning.
                | RuntimeFnId::Fread
                // Type names live in static data, never in the inspected value. A possible
                // alias would suppress cleanup of boxed array/property read temporaries.
                | RuntimeFnId::Gettype
                // Class names come from metadata, including Closure and incomplete-class
                // literals, not the inspected object's storage or its boxed read cell.
                | RuntimeFnId::GetClass
                | RuntimeFnId::GetParentClass
                // Reads return stream-owned bytes, never an argument view. Scratch is
                // ignored by validated release; detached filter output must be retired.
                | RuntimeFnId::Fgetc
                // `__rt_chunk_split` always writes into a reservation taken from
                // `__rt_concat_reserve`, so the split result can never alias the subject or
                // the separator. The default `MayAliasArguments` bucket kept an owned subject
                // temporary alive for the result's whole lifetime, leaking one block per
                // `chunk_split(build())` call.
                | RuntimeFnId::ChunkSplit
                | RuntimeFnId::Decbin
                | RuntimeFnId::Dechex
                | RuntimeFnId::Decoct
                | RuntimeFnId::HtmlEntityDecode
                | RuntimeFnId::Htmlentities
                | RuntimeFnId::Htmlspecialchars
                | RuntimeFnId::HtmlspecialcharsDecode
                // Both network conversions build a fresh boxed string or false; the packed
                // address or textual address is only read. The default MayAlias bucket kept
                // an owned `inet_pton()`/Mixed-to-string temporary alive for the result's
                // whole lifetime, leaking one allocation per `inet_ntop(inet_pton($s))`.
                | RuntimeFnId::InetNtop
                | RuntimeFnId::InetPton
                // Replacement always writes into a separate concat reservation, even
                // for an empty search or no match. It never returns an argument view,
                // but scratch-backed results still need ordinary string persistence.
                | RuntimeFnId::StrReplace
                | RuntimeFnId::StrIreplace
                // Repetition uses separate concat storage and cannot alias its subject.
                | RuntimeFnId::StrRepeat
                // The stepped or shuffled copy is written into its own concat reservation.
                | RuntimeFnId::StrIncrement
                | RuntimeFnId::Hebrev
                | RuntimeFnId::Metaphone
                | RuntimeFnId::StrDecrement
                | RuntimeFnId::StrShuffle
                // The escaped copy is written into its own concat reservation.
                | RuntimeFnId::EscapeShellArg
                | RuntimeFnId::EscapeShellCmd
                // Wire bytes occupy concat storage, never an operand's allocation. This also
                // keeps temporary inputs pinned while serialization hooks can unwind.
                | RuntimeFnId::Serialize
                // A digest is formatted into its own concat reservation, never into or over
                // the subject. The default `MayAliasArguments` bucket suppressed the release
                // of an owned subject temporary, so `md5(str_repeat("x", 70000))` leaked the
                // 70 KB subject on every call.
                | RuntimeFnId::Md5
                | RuntimeFnId::Sha1
                // `crypt()` copies the bridge's answer into a new string.
                | RuntimeFnId::Crypt
                // The formatters write into concat storage, and the literal `"%s"` shortcut
                // copies its string operand, so no result aliases the format or a value. The
                // default `MayAliasArguments` bucket suppressed the release of owned operands:
                // `sprintf($formats[$i], $f)` leaked its format on every call, which
                // `var_export()` of a float did once per probed precision.
                | RuntimeFnId::Sprintf
                | RuntimeFnId::Vsprintf
                // Both write the formatted date into concat storage and only read the format.
                // `date()` persists its format operand, so the default bucket leaked that copy
                // on every call, including through `DateTime::format()` and `__debugInfo()`.
                | RuntimeFnId::Date
                | RuntimeFnId::Gmdate
                // The grouped number is assembled in concat storage from a float, an integer
                // and two separator bytes. The default bucket suppressed the release of boxed
                // numbers and owned separators, so `number_format($mixed[0], 1)` leaked a cell.
                | RuntimeFnId::NumberFormat
        ) {
            BuiltinResultOwnership::Independent
        } else {
            BuiltinResultOwnership::MayAliasArguments
        }
    }

    /// Returns the stable textual EIR spelling for diagnostics and snapshots.
    pub fn as_eir(self) -> &'static str {
        match self {
            RuntimeFnId::ArrayAll => "array_all",
            RuntimeFnId::ArrayAny => "array_any",
            RuntimeFnId::ArrayChunk => "array_chunk",
            RuntimeFnId::ArrayColumn => "array_column",
            RuntimeFnId::ArrayCombine => "array_combine",
            RuntimeFnId::ArrayDiff => "array_diff",
            RuntimeFnId::ArrayDiffAssoc => "array_diff_assoc",
            RuntimeFnId::ArrayDiffKey => "array_diff_key",
            RuntimeFnId::ArrayFill => "array_fill",
            RuntimeFnId::ArrayFillKeys => "array_fill_keys",
            RuntimeFnId::ArrayFilter => "array_filter",
            RuntimeFnId::ArrayFind => "array_find",
            RuntimeFnId::ArrayFindKey => "array_find_key",
            RuntimeFnId::ArrayFirst => "array_first",
            RuntimeFnId::ArrayCountValues => "array_count_values",
            RuntimeFnId::ArrayFlip => "array_flip",
            RuntimeFnId::ArrayIntersect => "array_intersect",
            RuntimeFnId::ArrayIntersectAssoc => "array_intersect_assoc",
            RuntimeFnId::ArrayIntersectKey => "array_intersect_key",
            RuntimeFnId::ArrayIsList => "array_is_list",
            RuntimeFnId::ArrayKeyExists => "array_key_exists",
            RuntimeFnId::ArrayKeyFirst => "array_key_first",
            RuntimeFnId::ArrayKeyLast => "array_key_last",
            RuntimeFnId::ArrayKeys => "array_keys",
            RuntimeFnId::ArrayLast => "array_last",
            RuntimeFnId::ArrayMap => "array_map",
            RuntimeFnId::ArrayMapSumAdd => "array_map_sum_add",
            RuntimeFnId::ArrayMapSumAddInt => "array_map_sum_add_int",
            RuntimeFnId::ArrayMapSumProbeInt => "array_map_sum_probe_int",
            RuntimeFnId::ArrayMapSumAddIntCached => "array_map_sum_add_int_cached",
            RuntimeFnId::ArrayMapSumAddSafe => "array_map_sum_add_safe",
            RuntimeFnId::ArrayMerge => "array_merge",
            RuntimeFnId::ArrayFilterCountMod => "array_filter_count_mod",
            RuntimeFnId::ArrayElementTypeCheck => "array_element_type_check",
            RuntimeFnId::ArrayMergeRecursive => "array_merge_recursive",
            RuntimeFnId::ArrayMultisort => "array_multisort",
            RuntimeFnId::ArrayPad => "array_pad",
            RuntimeFnId::ArrayPop => "array_pop",
            RuntimeFnId::ArrayPtrSeek => "array_ptr_seek",
            RuntimeFnId::ArrayPtrKey => "array_ptr_key",
            RuntimeFnId::ArrayPtrValue => "array_ptr_value",
            RuntimeFnId::ArrayProduct => "array_product",
            RuntimeFnId::ArrayPush => "array_push",
            RuntimeFnId::ArrayReduce => "array_reduce",
            RuntimeFnId::ArrayReplace => "array_replace",
            RuntimeFnId::ArrayReplaceRecursive => "array_replace_recursive",
            RuntimeFnId::ArrayReverse => "array_reverse",
            RuntimeFnId::ArraySearch => "array_search",
            RuntimeFnId::ArrayShift => "array_shift",
            RuntimeFnId::ArraySlice => "array_slice",
            RuntimeFnId::ArraySplice => "array_splice",
            RuntimeFnId::ArraySum => "array_sum",
            RuntimeFnId::ArraySumInt => "array_sum_int_value",
            RuntimeFnId::ArraySumProbeSmall => "array_sum_probe_small",
            RuntimeFnId::ArraySumIntCached => "array_sum_int_cached",
            RuntimeFnId::ArrayChangeKeyCase => "array_change_key_case",
            RuntimeFnId::ArrayUdiff => "array_udiff",
            RuntimeFnId::ArrayUintersect => "array_uintersect",
            RuntimeFnId::ArrayDiffUkey => "array_diff_ukey",
            RuntimeFnId::ArrayIntersectUkey => "array_intersect_ukey",
            RuntimeFnId::ArrayDiffUassoc => "array_diff_uassoc",
            RuntimeFnId::ArrayIntersectUassoc => "array_intersect_uassoc",
            RuntimeFnId::ArrayUdiffAssoc => "array_udiff_assoc",
            RuntimeFnId::ArrayUintersectAssoc => "array_uintersect_assoc",
            RuntimeFnId::ArrayUdiffUassoc => "array_udiff_uassoc",
            RuntimeFnId::ArrayUintersectUassoc => "array_uintersect_uassoc",
            RuntimeFnId::ArrayUnique => "array_unique",
            RuntimeFnId::ArrayUnshift => "array_unshift",
            RuntimeFnId::ArrayValues => "array_values",
            RuntimeFnId::ArrayWalk => "array_walk",
            RuntimeFnId::ArrayWalkRecursive => "array_walk_recursive",
            RuntimeFnId::Arsort => "arsort",
            RuntimeFnId::Asort => "asort",
            RuntimeFnId::Count => "count",
            RuntimeFnId::InArray => "in_array",
            RuntimeFnId::Krsort => "krsort",
            RuntimeFnId::Ksort => "ksort",
            RuntimeFnId::Natcasesort => "natcasesort",
            RuntimeFnId::Natsort => "natsort",
            RuntimeFnId::Range => "range",
            RuntimeFnId::Rsort => "rsort",
            RuntimeFnId::Shuffle => "shuffle",
            RuntimeFnId::Sort => "sort",
            RuntimeFnId::Uasort => "uasort",
            RuntimeFnId::Uksort => "uksort",
            RuntimeFnId::Usort => "usort",
            RuntimeFnId::CallUserFunc => "call_user_func",
            RuntimeFnId::CallUserFuncArray => "call_user_func_array",
            RuntimeFnId::ForwardStaticCall => "forward_static_call",
            RuntimeFnId::ForwardStaticCallArray => "forward_static_call_array",
            RuntimeFnId::CloneWith => "clone",
            RuntimeFnId::ClassAlias => "class_alias",
            RuntimeFnId::ClassExists => "class_exists",
            RuntimeFnId::ClassImplements => "class_implements",
            RuntimeFnId::ClassParents => "class_parents",
            RuntimeFnId::ClassUses => "class_uses",
            RuntimeFnId::EnumExists => "enum_exists",
            RuntimeFnId::FunctionExists => "function_exists",
            RuntimeFnId::GetClass => "get_class",
            RuntimeFnId::GetObjectVars => "get_object_vars",
            RuntimeFnId::GetDeclaredClasses => "get_declared_classes",
            RuntimeFnId::GetDeclaredInterfaces => "get_declared_interfaces",
            RuntimeFnId::GetDeclaredTraits => "get_declared_traits",
            RuntimeFnId::GetLoadedExtensions => "get_loaded_extensions",
            RuntimeFnId::GetParentClass => "get_parent_class",
            RuntimeFnId::InterfaceExists => "interface_exists",
            RuntimeFnId::IsA => "is_a",
            RuntimeFnId::IsSubclassOf => "is_subclass_of",
            RuntimeFnId::MethodExists => "method_exists",
            RuntimeFnId::PregReplaceCallback => "preg_replace_callback",
            RuntimeFnId::PropertyExists => "property_exists",
            RuntimeFnId::TraitExists => "trait_exists",
            RuntimeFnId::ElephcPharBzip2Archive => "__elephc_phar_bzip2_archive",
            RuntimeFnId::ElephcPharDecompressArchive => "__elephc_phar_decompress_archive",
            RuntimeFnId::ElephcPharGetFileMetadata => "__elephc_phar_get_file_metadata",
            RuntimeFnId::ElephcPharGetMetadata => "__elephc_phar_get_metadata",
            RuntimeFnId::ElephcPharGetSignatureHash => "__elephc_phar_get_signature_hash",
            RuntimeFnId::ElephcPharGetSignatureType => "__elephc_phar_get_signature_type",
            RuntimeFnId::ElephcPharGetStub => "__elephc_phar_get_stub",
            RuntimeFnId::ElephcPharGzipArchive => "__elephc_phar_gzip_archive",
            RuntimeFnId::ElephcPharEntryOp => "__elephc_phar_entry_op",
            RuntimeFnId::ElephcPharHasEntry => "__elephc_phar_has_entry",
            RuntimeFnId::ElephcPharListEntries => "__elephc_phar_list_entries",
            RuntimeFnId::ElephcPharSetCompression => "__elephc_phar_set_compression",
            RuntimeFnId::ElephcPharSetFileMetadata => "__elephc_phar_set_file_metadata",
            RuntimeFnId::ElephcPharSetMetadata => "__elephc_phar_set_metadata",
            RuntimeFnId::ElephcPharSetStub => "__elephc_phar_set_stub",
            RuntimeFnId::ElephcPharSetZipPassword => "__elephc_phar_set_zip_password",
            RuntimeFnId::ElephcPharArchiveError => "__elephc_phar_archive_error",
            RuntimeFnId::ElephcPharSignHash => "__elephc_phar_sign_hash",
            RuntimeFnId::ElephcPharSignOpenssl => "__elephc_phar_sign_openssl",
            RuntimeFnId::ElephcUnserializeStoreProperty => "__elephc_unserialize_store_property",
            RuntimeFnId::Basename => "basename",
            RuntimeFnId::Chdir => "chdir",
            RuntimeFnId::Chgrp => "chgrp",
            RuntimeFnId::Chmod => "chmod",
            RuntimeFnId::Chown => "chown",
            RuntimeFnId::Clearstatcache => "clearstatcache",
            RuntimeFnId::Closedir => "closedir",
            RuntimeFnId::Copy => "copy",
            RuntimeFnId::Dir => "dir",
            RuntimeFnId::Dirname => "dirname",
            RuntimeFnId::DiskFreeSpace => "disk_free_space",
            RuntimeFnId::DiskTotalSpace => "disk_total_space",
            RuntimeFnId::Fclose => "fclose",
            RuntimeFnId::Fdatasync => "fdatasync",
            RuntimeFnId::Feof => "feof",
            RuntimeFnId::Fflush => "fflush",
            RuntimeFnId::Flush => "flush",
            RuntimeFnId::Fgetc => "fgetc",
            RuntimeFnId::Fgetcsv => "fgetcsv",
            RuntimeFnId::Fgets => "fgets",
            RuntimeFnId::File => "file",
            RuntimeFnId::FileExists => "file_exists",
            RuntimeFnId::FileGetContents => "file_get_contents",
            RuntimeFnId::FilePutContents => "file_put_contents",
            RuntimeFnId::Fileatime => "fileatime",
            RuntimeFnId::Filectime => "filectime",
            RuntimeFnId::Filegroup => "filegroup",
            RuntimeFnId::Fileinode => "fileinode",
            RuntimeFnId::Filemtime => "filemtime",
            RuntimeFnId::Fileowner => "fileowner",
            RuntimeFnId::Fileperms => "fileperms",
            RuntimeFnId::Filesize => "filesize",
            RuntimeFnId::Filetype => "filetype",
            RuntimeFnId::Flock => "flock",
            RuntimeFnId::Fnmatch => "fnmatch",
            RuntimeFnId::Fopen => "fopen",
            RuntimeFnId::Fpassthru => "fpassthru",
            RuntimeFnId::Fprintf => "fprintf",
            RuntimeFnId::Fputcsv => "fputcsv",
            RuntimeFnId::Fread => "fread",
            RuntimeFnId::Fscanf => "fscanf",
            RuntimeFnId::Fseek => "fseek",
            RuntimeFnId::Fsockopen => "fsockopen",
            RuntimeFnId::Fstat => "fstat",
            RuntimeFnId::Fsync => "fsync",
            RuntimeFnId::Ftell => "ftell",
            RuntimeFnId::Ftruncate => "ftruncate",
            RuntimeFnId::Fwrite => "fwrite",
            RuntimeFnId::Getcwd => "getcwd",
            RuntimeFnId::Gethostbyaddr => "gethostbyaddr",
            RuntimeFnId::Gethostbyname => "gethostbyname",
            RuntimeFnId::Gethostname => "gethostname",
            RuntimeFnId::Getprotobyname => "getprotobyname",
            RuntimeFnId::Getprotobynumber => "getprotobynumber",
            RuntimeFnId::Getservbyname => "getservbyname",
            RuntimeFnId::Getservbyport => "getservbyport",
            RuntimeFnId::Glob => "glob",
            RuntimeFnId::HashFile => "hash_file",
            RuntimeFnId::IsDir => "is_dir",
            RuntimeFnId::IsExecutable => "is_executable",
            RuntimeFnId::IsFile => "is_file",
            RuntimeFnId::IsLink => "is_link",
            RuntimeFnId::IsReadable => "is_readable",
            RuntimeFnId::IsWritable => "is_writable",
            RuntimeFnId::IsWriteable => "is_writeable",
            RuntimeFnId::Lchgrp => "lchgrp",
            RuntimeFnId::Lchown => "lchown",
            RuntimeFnId::Link => "link",
            RuntimeFnId::Linkinfo => "linkinfo",
            RuntimeFnId::Lstat => "lstat",
            RuntimeFnId::Mkdir => "mkdir",
            RuntimeFnId::ObClean => "ob_clean",
            RuntimeFnId::ObEndClean => "ob_end_clean",
            RuntimeFnId::ObEndFlush => "ob_end_flush",
            RuntimeFnId::ObFlush => "ob_flush",
            RuntimeFnId::ObGetClean => "ob_get_clean",
            RuntimeFnId::ObGetContents => "ob_get_contents",
            RuntimeFnId::ObGetFlush => "ob_get_flush",
            RuntimeFnId::ObGetLength => "ob_get_length",
            RuntimeFnId::ObGetLevel => "ob_get_level",
            RuntimeFnId::ObGetStatus => "ob_get_status",
            RuntimeFnId::ObImplicitFlush => "ob_implicit_flush",
            RuntimeFnId::ObListHandlers => "ob_list_handlers",
            RuntimeFnId::ObStart => "ob_start",
            RuntimeFnId::Opendir => "opendir",
            RuntimeFnId::Pathinfo => "pathinfo",
            RuntimeFnId::Pclose => "pclose",
            RuntimeFnId::Pfsockopen => "pfsockopen",
            RuntimeFnId::Popen => "popen",
            RuntimeFnId::PrintR => "print_r",
            RuntimeFnId::Readdir => "readdir",
            RuntimeFnId::Readfile => "readfile",
            RuntimeFnId::Readlink => "readlink",
            RuntimeFnId::Realpath => "realpath",
            RuntimeFnId::RealpathCacheGet => "realpath_cache_get",
            RuntimeFnId::RealpathCacheSize => "realpath_cache_size",
            RuntimeFnId::Rename => "rename",
            RuntimeFnId::Rewind => "rewind",
            RuntimeFnId::Rewinddir => "rewinddir",
            RuntimeFnId::Rmdir => "rmdir",
            RuntimeFnId::Scandir => "scandir",
            RuntimeFnId::Stat => "stat",
            RuntimeFnId::StreamBucketAppend => "stream_bucket_append",
            RuntimeFnId::StreamBucketMakeWriteable => "stream_bucket_make_writeable",
            RuntimeFnId::StreamBucketNew => "stream_bucket_new",
            RuntimeFnId::StreamBucketPrepend => "stream_bucket_prepend",
            RuntimeFnId::StreamContextCreate => "stream_context_create",
            RuntimeFnId::StreamContextGetDefault => "stream_context_get_default",
            RuntimeFnId::StreamContextGetOptions => "stream_context_get_options",
            RuntimeFnId::StreamContextGetParams => "stream_context_get_params",
            RuntimeFnId::StreamContextSetDefault => "stream_context_set_default",
            RuntimeFnId::StreamContextSetOption => "stream_context_set_option",
            RuntimeFnId::StreamContextSetParams => "stream_context_set_params",
            RuntimeFnId::StreamCopyToStream => "stream_copy_to_stream",
            RuntimeFnId::StreamFilterAppend => "stream_filter_append",
            RuntimeFnId::StreamFilterPrepend => "stream_filter_prepend",
            RuntimeFnId::StreamFilterRegister => "stream_filter_register",
            RuntimeFnId::StreamFilterRemove => "stream_filter_remove",
            RuntimeFnId::StreamGetContents => "stream_get_contents",
            RuntimeFnId::StreamGetFilters => "stream_get_filters",
            RuntimeFnId::StreamGetLine => "stream_get_line",
            RuntimeFnId::StreamGetMetaData => "stream_get_meta_data",
            RuntimeFnId::StreamGetTransports => "stream_get_transports",
            RuntimeFnId::StreamGetWrappers => "stream_get_wrappers",
            RuntimeFnId::StreamIsLocal => "stream_is_local",
            RuntimeFnId::StreamIsatty => "stream_isatty",
            RuntimeFnId::StreamResolveIncludePath => "stream_resolve_include_path",
            RuntimeFnId::StreamSelect => "stream_select",
            RuntimeFnId::StreamSetBlocking => "stream_set_blocking",
            RuntimeFnId::StreamSetChunkSize => "stream_set_chunk_size",
            RuntimeFnId::StreamSetReadBuffer => "stream_set_read_buffer",
            RuntimeFnId::StreamSetTimeout => "stream_set_timeout",
            RuntimeFnId::StreamSetWriteBuffer => "stream_set_write_buffer",
            RuntimeFnId::StreamSocketAccept => "stream_socket_accept",
            RuntimeFnId::StreamSocketClient => "stream_socket_client",
            RuntimeFnId::StreamSocketEnableCrypto => "stream_socket_enable_crypto",
            RuntimeFnId::StreamSocketGetName => "stream_socket_get_name",
            RuntimeFnId::StreamSocketPair => "stream_socket_pair",
            RuntimeFnId::StreamSocketRecvfrom => "stream_socket_recvfrom",
            RuntimeFnId::StreamSocketSendto => "stream_socket_sendto",
            RuntimeFnId::StreamSocketServer => "stream_socket_server",
            RuntimeFnId::StreamSocketShutdown => "stream_socket_shutdown",
            RuntimeFnId::StreamSupportsLock => "stream_supports_lock",
            RuntimeFnId::StreamWrapperRegister => "stream_wrapper_register",
            RuntimeFnId::StreamWrapperRestore => "stream_wrapper_restore",
            RuntimeFnId::StreamWrapperUnregister => "stream_wrapper_unregister",
            RuntimeFnId::Symlink => "symlink",
            RuntimeFnId::SysGetTempDir => "sys_get_temp_dir",
            RuntimeFnId::Tempnam => "tempnam",
            RuntimeFnId::Tmpfile => "tmpfile",
            RuntimeFnId::Touch => "touch",
            RuntimeFnId::Umask => "umask",
            RuntimeFnId::Unlink => "unlink",
            RuntimeFnId::VarDump => "var_dump",
            RuntimeFnId::DebugZvalDump => "debug_zval_dump",
            RuntimeFnId::Vfprintf => "vfprintf",
            RuntimeFnId::Abs => "abs",
            RuntimeFnId::AbsInt => "abs_int",
            RuntimeFnId::Base64EncodedLen => "base64_encoded_len",
            RuntimeFnId::Acos => "acos",
            RuntimeFnId::Acosh => "acosh",
            RuntimeFnId::Asin => "asin",
            RuntimeFnId::Asinh => "asinh",
            RuntimeFnId::Atan => "atan",
            RuntimeFnId::Atan2 => "atan2",
            RuntimeFnId::Atanh => "atanh",
            RuntimeFnId::BcAdd => "bcadd",
            RuntimeFnId::BcNumberAdd => "__elephc_bcnumber_add",
            RuntimeFnId::BcCeil => "bcceil",
            RuntimeFnId::BcNumberCeil => "__elephc_bcnumber_ceil",
            RuntimeFnId::BcNumberCreate => "__elephc_bcnumber_create",
            RuntimeFnId::BcComp => "bccomp",
            RuntimeFnId::BcNumberComp => "__elephc_bcnumber_comp",
            RuntimeFnId::BcDiv => "bcdiv",
            RuntimeFnId::BcNumberDiv => "__elephc_bcnumber_div",
            RuntimeFnId::BcDivmod => "bcdivmod",
            RuntimeFnId::BcNumberDivmod => "__elephc_bcnumber_divmod",
            RuntimeFnId::BcFloor => "bcfloor",
            RuntimeFnId::BcNumberFloor => "__elephc_bcnumber_floor",
            RuntimeFnId::BcMod => "bcmod",
            RuntimeFnId::BcNumberMod => "__elephc_bcnumber_mod",
            RuntimeFnId::BcMul => "bcmul",
            RuntimeFnId::BcNumberMul => "__elephc_bcnumber_mul",
            RuntimeFnId::BcPow => "bcpow",
            RuntimeFnId::BcNumberPow => "__elephc_bcnumber_pow",
            RuntimeFnId::BcPowmod => "bcpowmod",
            RuntimeFnId::BcNumberPowmod => "__elephc_bcnumber_powmod",
            RuntimeFnId::BcRound => "bcround",
            RuntimeFnId::BcNumberRound => "__elephc_bcnumber_round",
            RuntimeFnId::BcScale => "bcscale",
            RuntimeFnId::BcSqrt => "bcsqrt",
            RuntimeFnId::BcNumberSqrt => "__elephc_bcnumber_sqrt",
            RuntimeFnId::BcSub => "bcsub",
            RuntimeFnId::BcNumberSub => "__elephc_bcnumber_sub",
            RuntimeFnId::Ceil => "ceil",
            RuntimeFnId::Clamp => "clamp",
            RuntimeFnId::Cos => "cos",
            RuntimeFnId::Cosh => "cosh",
            RuntimeFnId::Bindec => "bindec",
            RuntimeFnId::BaseConvert => "base_convert",
            RuntimeFnId::Decbin => "decbin",
            RuntimeFnId::Dechex => "dechex",
            RuntimeFnId::Decoct => "decoct",
            RuntimeFnId::Deg2rad => "deg2rad",
            RuntimeFnId::Exp => "exp",
            RuntimeFnId::Expm1 => "expm1",
            RuntimeFnId::Fdiv => "fdiv",
            RuntimeFnId::Floor => "floor",
            RuntimeFnId::Fmod => "fmod",
            RuntimeFnId::Fpow => "fpow",
            RuntimeFnId::Hexdec => "hexdec",
            RuntimeFnId::Hypot => "hypot",
            RuntimeFnId::Intdiv => "intdiv",
            RuntimeFnId::Log => "log",
            RuntimeFnId::Log10 => "log10",
            RuntimeFnId::Log1p => "log1p",
            RuntimeFnId::Log2 => "log2",
            RuntimeFnId::Max => "max",
            RuntimeFnId::Min => "min",
            RuntimeFnId::MtRand => "mt_rand",
            RuntimeFnId::Pi => "pi",
            RuntimeFnId::Pow => "pow",
            RuntimeFnId::Rad2deg => "rad2deg",
            RuntimeFnId::Rand => "rand",
            RuntimeFnId::RandomInt => "random_int",
            RuntimeFnId::Round => "round",
            RuntimeFnId::Sin => "sin",
            RuntimeFnId::Sinh => "sinh",
            RuntimeFnId::Sqrt => "sqrt",
            RuntimeFnId::SqrtAddInt => "sqrt_add_int",
            RuntimeFnId::SqrtSumRange => "sqrt_sum_range",
            RuntimeFnId::Tan => "tan",
            RuntimeFnId::Tanh => "tanh",
            RuntimeFnId::ElephcCloneOverrideReferenceGuard => {
                "__elephc_clone_override_reference_guard"
            }
            RuntimeFnId::ElephcObjectIsEnum => "__elephc_object_is_enum",
            RuntimeFnId::ElephcObjectPropCount => "__elephc_object_prop_count",
            RuntimeFnId::ElephcObjectPropName => "__elephc_object_prop_name",
            RuntimeFnId::ElephcObjectPropValue => "__elephc_object_prop_value",
            RuntimeFnId::ElephcOpcacheRtScriptField => "__elephc_opcache_rt_script_field",
            RuntimeFnId::ElephcOpcacheRtScriptPath => "__elephc_opcache_rt_script_path",
            RuntimeFnId::ElephcOpcacheRtBlacklistEntry => "__elephc_opcache_rt_blacklist_entry",
            RuntimeFnId::ElephcOpcacheRtReset => "__elephc_opcache_rt_reset",
            RuntimeFnId::ElephcOpcacheRtIsCached => "__elephc_opcache_rt_is_cached",
            RuntimeFnId::ElephcOpcacheRtDiscard => "__elephc_opcache_rt_discard",
            RuntimeFnId::ElephcOpcacheRtSoftInvalidate => "__elephc_opcache_rt_soft_invalidate",
            RuntimeFnId::ElephcOpcacheRtCompile => "__elephc_opcache_rt_compile",
            RuntimeFnId::ElephcOpcacheRtInFileCache => "__elephc_opcache_rt_in_file_cache",
            RuntimeFnId::ElephcOpcacheRtStat => "__elephc_opcache_rt_stat",
            RuntimeFnId::ElephcOpcacheRtSwap => "__elephc_opcache_rt_swap",
            RuntimeFnId::ElephcReflectionClassBuild => "__elephc_reflection_class_build",
            RuntimeFnId::ElephcEvalReflectionClassBuild => "__elephc_eval_reflection_class_build",
            RuntimeFnId::ElephcSetDisplayErrors => "__elephc_set_display_errors",
            RuntimeFnId::ElephcSetMemoryLimit => "__elephc_set_memory_limit",
            RuntimeFnId::ElephcSetSyslogFilter => "__elephc_set_syslog_filter",
            RuntimeFnId::ElephcIniSetIncludePath => "__elephc_ini_set_include_path",
            RuntimeFnId::ElephcIniTimeLimitGet => "__elephc_ini_time_limit_get",
            RuntimeFnId::ElephcIniTimeLimitSet => "__elephc_ini_time_limit_set",
            RuntimeFnId::ElephcAssertionsEnabled => "__elephc_assertions_enabled",
            RuntimeFnId::ElephcIniAssertGet => "__elephc_ini_assert_get",
            RuntimeFnId::ElephcIniAssertSet => "__elephc_ini_assert_set",
            RuntimeFnId::ElephcIniHighlightGet => "__elephc_ini_highlight_get",
            RuntimeFnId::ElephcIniHighlightSet => "__elephc_ini_highlight_set",
            RuntimeFnId::ElephcPtrGet => "__elephc_ptr_get",
            RuntimeFnId::ElephcPtrIsNull => "__elephc_ptr_is_null",
            RuntimeFnId::ElephcPtrReadString => "__elephc_ptr_read_string",
            RuntimeFnId::ElephcPtrWriteString => "__elephc_ptr_write_string",
            RuntimeFnId::ElephcZvalFree => "__elephc_zval_free",
            RuntimeFnId::ElephcZvalPack => "__elephc_zval_pack",
            RuntimeFnId::ElephcZvalUnpack => "__elephc_zval_unpack",
            RuntimeFnId::BufferFree => "buffer_free",
            RuntimeFnId::BufferLen => "buffer_len",
            RuntimeFnId::BufferPtr => "buffer_ptr",
            RuntimeFnId::Ptr => "ptr",
            RuntimeFnId::PtrGet => "ptr_get",
            RuntimeFnId::PtrIsNull => "ptr_is_null",
            RuntimeFnId::PtrNull => "ptr_null",
            RuntimeFnId::PtrOffset => "ptr_offset",
            RuntimeFnId::PtrRead16 => "ptr_read16",
            RuntimeFnId::PtrRead32 => "ptr_read32",
            RuntimeFnId::PtrRead8 => "ptr_read8",
            RuntimeFnId::PtrReadF32 => "ptr_read_f32",
            RuntimeFnId::PtrReadF64 => "ptr_read_f64",
            RuntimeFnId::PtrReadString => "ptr_read_string",
            RuntimeFnId::PtrSet => "ptr_set",
            RuntimeFnId::PtrSizeof => "ptr_sizeof",
            RuntimeFnId::PtrWrite16 => "ptr_write16",
            RuntimeFnId::PtrWrite32 => "ptr_write32",
            RuntimeFnId::PtrWrite8 => "ptr_write8",
            RuntimeFnId::PtrWriteF32 => "ptr_write_f32",
            RuntimeFnId::PtrWriteF64 => "ptr_write_f64",
            RuntimeFnId::PtrWriteString => "ptr_write_string",
            RuntimeFnId::ZvalFree => "zval_free",
            RuntimeFnId::ZvalPack => "zval_pack",
            RuntimeFnId::ZvalType => "zval_type",
            RuntimeFnId::ZvalUnpack => "zval_unpack",
            RuntimeFnId::IteratorApply => "iterator_apply",
            RuntimeFnId::IteratorCount => "iterator_count",
            RuntimeFnId::IteratorToArray => "iterator_to_array",
            RuntimeFnId::SplAutoload => "spl_autoload",
            RuntimeFnId::SplAutoloadCall => "spl_autoload_call",
            RuntimeFnId::SplAutoloadExtensions => "spl_autoload_extensions",
            RuntimeFnId::SplAutoloadFunctions => "spl_autoload_functions",
            RuntimeFnId::SplAutoloadRegister => "spl_autoload_register",
            RuntimeFnId::SplAutoloadUnregister => "spl_autoload_unregister",
            RuntimeFnId::SplClasses => "spl_classes",
            RuntimeFnId::SplObjectHash => "spl_object_hash",
            RuntimeFnId::SplObjectId => "spl_object_id",
            RuntimeFnId::Base64Decode => "base64_decode",
            RuntimeFnId::Chop => "chop",
            RuntimeFnId::Chr => "chr",
            RuntimeFnId::Addcslashes => "addcslashes",
            RuntimeFnId::ChunkSplit => "chunk_split",
            RuntimeFnId::CountChars => "count_chars",
            RuntimeFnId::Crc32 => "crc32",
            RuntimeFnId::CurlEasyBody => "__elephc_curl_easy_body",
            RuntimeFnId::CurlEasyErrno => "__elephc_curl_easy_errno",
            RuntimeFnId::CurlEasyError => "__elephc_curl_easy_error",
            RuntimeFnId::CurlEasyGetinfoDouble => "__elephc_curl_easy_getinfo_double",
            RuntimeFnId::CurlEasyGetinfoLong => "__elephc_curl_easy_getinfo_long",
            RuntimeFnId::CurlEasyStrOp => "__elephc_curl_easy_str_op",
            RuntimeFnId::CurlEasyCopy => "__elephc_curl_easy_copy",
            RuntimeFnId::CurlEasyInit => "__elephc_curl_easy_init",
            RuntimeFnId::CurlEasyFromId => "__elephc_curl_easy_from_id",
            RuntimeFnId::CurlEasyPause => "__elephc_curl_easy_pause",
            RuntimeFnId::CurlEasyReset => "__elephc_curl_easy_reset",
            RuntimeFnId::CurlEasyUpkeep => "__elephc_curl_easy_upkeep",
            RuntimeFnId::CurlStrerror => "__elephc_curl_strerror",
            RuntimeFnId::CurlEasyPerform => "__elephc_curl_easy_perform",
            RuntimeFnId::CurlEasySetoptLong => "__elephc_curl_easy_setopt_long",
            RuntimeFnId::CurlEasySetoptSlist => "__elephc_curl_easy_setopt_slist",
            RuntimeFnId::CurlEasySetoptStr => "__elephc_curl_easy_setopt_str",
            RuntimeFnId::CurlEasySetoptNull => "__elephc_curl_easy_setopt_null",
            RuntimeFnId::CurlEasySetCallback => "__elephc_curl_easy_set_callback",
            RuntimeFnId::CurlAdapterAddr => "__elephc_curl_adapter_addr",
            RuntimeFnId::CurlOptionKind => "__elephc_curl_option_kind",
            RuntimeFnId::CurlEasyId => "__elephc_curl_easy_id",
            RuntimeFnId::CurlMultiInit => "__elephc_curl_multi_init",
            RuntimeFnId::CurlMultiAdd => "__elephc_curl_multi_add",
            RuntimeFnId::CurlMultiRemove => "__elephc_curl_multi_remove",
            RuntimeFnId::CurlMultiExec => "__elephc_curl_multi_exec",
            RuntimeFnId::CurlMultiSelect => "__elephc_curl_multi_select",
            RuntimeFnId::CurlMultiInfoRead => "__elephc_curl_multi_info_read",
            RuntimeFnId::CurlMultiSetopt => "__elephc_curl_multi_setopt",
            RuntimeFnId::CurlMultiErrno => "__elephc_curl_multi_errno",
            RuntimeFnId::CurlMultiStrerror => "__elephc_curl_multi_strerror",
            RuntimeFnId::CurlMultiSetoptUnsupportedWarning => {
                "__elephc_curl_multi_setopt_unsupported_warning"
            }
            RuntimeFnId::CurlSetoptUnsupportedWarning => {
                "__elephc_curl_setopt_unsupported_warning"
            }
            RuntimeFnId::CurlShareInit => "__elephc_curl_share_init",
            RuntimeFnId::CurlShareSetopt => "__elephc_curl_share_setopt",
            RuntimeFnId::CurlShareErrno => "__elephc_curl_share_errno",
            RuntimeFnId::CurlShareStrerror => "__elephc_curl_share_strerror",
            RuntimeFnId::CurlEasySetShare => "__elephc_curl_easy_set_share",
            RuntimeFnId::CurlShareInitPersistent => "__elephc_curl_share_init_persistent",
            RuntimeFnId::CurlMimeNew => "__elephc_curl_mime_new",
            RuntimeFnId::CurlMimeAddPart => "__elephc_curl_mime_add_part",
            RuntimeFnId::CurlMimePartField => "__elephc_curl_mime_part_field",
            RuntimeFnId::CurlMimePost => "__elephc_curl_mime_post",
            RuntimeFnId::CurlMimeAbort => "__elephc_curl_mime_abort",
            RuntimeFnId::CurlVersion => "__elephc_curl_version",
            RuntimeFnId::CtypeAlnum => "ctype_alnum",
            RuntimeFnId::CtypeAlpha => "ctype_alpha",
            RuntimeFnId::CtypeCntrl => "ctype_cntrl",
            RuntimeFnId::CtypeDigit => "ctype_digit",
            RuntimeFnId::CtypeGraph => "ctype_graph",
            RuntimeFnId::CtypeLower => "ctype_lower",
            RuntimeFnId::CtypePrint => "ctype_print",
            RuntimeFnId::CtypePunct => "ctype_punct",
            RuntimeFnId::CtypeSpace => "ctype_space",
            RuntimeFnId::CtypeUpper => "ctype_upper",
            RuntimeFnId::CtypeXdigit => "ctype_xdigit",
            RuntimeFnId::Explode => "explode",
            RuntimeFnId::GraphemeStrrev => "grapheme_strrev",
            RuntimeFnId::Gzcompress => "gzcompress",
            RuntimeFnId::Gzdeflate => "gzdeflate",
            RuntimeFnId::Gzinflate => "gzinflate",
            RuntimeFnId::Gzuncompress => "gzuncompress",
            RuntimeFnId::Hash => "hash",
            RuntimeFnId::HashAlgos => "hash_algos",
            RuntimeFnId::HashCopy => "__elephc_hash_ctx_copy",
            RuntimeFnId::HashEquals => "hash_equals",
            RuntimeFnId::HashFinal => "__elephc_hash_ctx_final",
            RuntimeFnId::HashHmac => "hash_hmac",
            RuntimeFnId::HashInit => "__elephc_hash_ctx_init",
            RuntimeFnId::HashUpdate => "__elephc_hash_ctx_update",
            RuntimeFnId::OpensslCipherIvLength => "openssl_cipher_iv_length",
            RuntimeFnId::OpensslDecrypt => "openssl_decrypt",
            RuntimeFnId::OpensslEncrypt => "openssl_encrypt",
            RuntimeFnId::OpensslGetCipherMethods => "openssl_get_cipher_methods",
            RuntimeFnId::Iconv => "iconv",
            RuntimeFnId::IconvGetEncoding => "iconv_get_encoding",
            RuntimeFnId::IconvMimeDecode => "iconv_mime_decode",
            RuntimeFnId::IconvMimeDecodeHeaders => "iconv_mime_decode_headers",
            RuntimeFnId::IconvMimeEncode => "iconv_mime_encode",
            RuntimeFnId::IconvSetEncoding => "iconv_set_encoding",
            RuntimeFnId::IconvStrlen => "iconv_strlen",
            RuntimeFnId::IconvStrpos => "iconv_strpos",
            RuntimeFnId::IconvStrrpos => "iconv_strrpos",
            RuntimeFnId::IconvSubstr => "iconv_substr",
            RuntimeFnId::HtmlEntityDecode => "html_entity_decode",
            RuntimeFnId::Htmlentities => "htmlentities",
            RuntimeFnId::Htmlspecialchars => "htmlspecialchars",
            RuntimeFnId::Implode => "implode",
            RuntimeFnId::Join => "join",
            RuntimeFnId::InetNtop => "inet_ntop",
            RuntimeFnId::InetPton => "inet_pton",
            RuntimeFnId::Ip2long => "ip2long",
            RuntimeFnId::Lcfirst => "lcfirst",
            RuntimeFnId::Long2ip => "long2ip",
            RuntimeFnId::Ltrim => "ltrim",
            RuntimeFnId::MbEregMatch => "mb_ereg_match",
            RuntimeFnId::MbEreg => "mb_ereg",
            RuntimeFnId::MbEregi => "mb_eregi",
            RuntimeFnId::MbEregSearchInit => "mb_ereg_search_init",
            RuntimeFnId::MbEregSearch => "mb_ereg_search",
            RuntimeFnId::MbEregSearchPos => "mb_ereg_search_pos",
            RuntimeFnId::MbEregSearchRegs => "mb_ereg_search_regs",
            RuntimeFnId::MbEregSearchGetpos => "mb_ereg_search_getpos",
            RuntimeFnId::MbEregSearchGetregs => "mb_ereg_search_getregs",
            RuntimeFnId::MbEregSearchSetpos => "mb_ereg_search_setpos",
            RuntimeFnId::MbSplit => "mb_split",
            RuntimeFnId::MbSplitCount => "mb_split_count",
            RuntimeFnId::MbEregReplace => "mb_ereg_replace",
            RuntimeFnId::MbEregReplaceLen => "mb_ereg_replace_len",
            RuntimeFnId::MbEregReplaceCallback => "mb_ereg_replace_callback",
            RuntimeFnId::MbEregiReplace => "mb_eregi_replace",
            RuntimeFnId::MbStrlen => "mb_strlen",
            RuntimeFnId::MbStrwidth => "mb_strwidth",
            RuntimeFnId::MbStrtoupper => "mb_strtoupper",
            RuntimeFnId::MbStrtolower => "mb_strtolower",
            RuntimeFnId::MbConvertCase => "mb_convert_case",
            RuntimeFnId::MbUcfirst => "mb_ucfirst",
            RuntimeFnId::MbLcfirst => "mb_lcfirst",
            RuntimeFnId::MbStrimwidth => "mb_strimwidth",
            RuntimeFnId::MbStrimwidthLen => "mb_strimwidth_len",
            RuntimeFnId::MbSubstr => "mb_substr",
            RuntimeFnId::MbStrcut => "mb_strcut",
            RuntimeFnId::MbScrub => "mb_scrub",
            RuntimeFnId::MbTrim => "mb_trim",
            RuntimeFnId::MbLtrim => "mb_ltrim",
            RuntimeFnId::MbRtrim => "mb_rtrim",
            RuntimeFnId::MbStrPad => "mb_str_pad",
            RuntimeFnId::MbConvertKana => "mb_convert_kana",
            RuntimeFnId::MbSubstrCount => "mb_substr_count",
            RuntimeFnId::MbOrd => "mb_ord",
            RuntimeFnId::MbOrdInt => "mb_ord_int",
            RuntimeFnId::MbChr => "mb_chr",
            RuntimeFnId::MbChrLen => "mb_chr_len",
            RuntimeFnId::MbStrpos => "mb_strpos",
            RuntimeFnId::MbStripos => "mb_stripos",
            RuntimeFnId::MbStrrpos => "mb_strrpos",
            RuntimeFnId::MbStrripos => "mb_strripos",
            RuntimeFnId::MbStrposInt => "mb_strpos_int",
            RuntimeFnId::MbStriposInt => "mb_stripos_int",
            RuntimeFnId::MbStrrposInt => "mb_strrpos_int",
            RuntimeFnId::MbStrriposInt => "mb_strripos_int",
            RuntimeFnId::MbStrstr => "mb_strstr",
            RuntimeFnId::MbStristr => "mb_stristr",
            RuntimeFnId::MbStrrchr => "mb_strrchr",
            RuntimeFnId::MbStrrichr => "mb_strrichr",
            RuntimeFnId::MbStrstrLen => "mb_strstr_len",
            RuntimeFnId::MbStristrLen => "mb_stristr_len",
            RuntimeFnId::MbStrrchrLen => "mb_strrchr_len",
            RuntimeFnId::MbStrrichrLen => "mb_strrichr_len",
            RuntimeFnId::MbLanguage => "mb_language",
            RuntimeFnId::MbLanguageInt => "mb_language_int",
            RuntimeFnId::MbInternalEncoding => "mb_internal_encoding",
            RuntimeFnId::MbInternalEncodingInt => "mb_internal_encoding_int",
            RuntimeFnId::MbHttpOutput => "mb_http_output",
            RuntimeFnId::MbHttpOutputInt => "mb_http_output_int",
            RuntimeFnId::MbEncodingAliases => "mb_encoding_aliases",
            RuntimeFnId::MbEncodingAliasesCount => "mb_encoding_aliases_count",
            RuntimeFnId::MbStrSplit => "mb_str_split",
            RuntimeFnId::MbStrSplitCount => "mb_str_split_count",
            RuntimeFnId::MbPreferredMimeName => "mb_preferred_mime_name",
            RuntimeFnId::MbPreferredMimeNameLen => "mb_preferred_mime_name_len",
            RuntimeFnId::MbCheckEncoding => "mb_check_encoding",
            RuntimeFnId::MbSubstituteCharacter => "mb_substitute_character",
            RuntimeFnId::MbSubstituteCharacterInt => "mb_substitute_character_int",
            RuntimeFnId::MbListEncodings => "mb_list_encodings",
            RuntimeFnId::MbListEncodingsCount => "mb_list_encodings_count",
            RuntimeFnId::MbDetectOrder => "mb_detect_order",
            RuntimeFnId::MbDetectOrderSingle => "mb_detect_order_single",
            RuntimeFnId::MbDetectEncoding => "mb_detect_encoding",
            RuntimeFnId::MbDetectEncodingLen => "mb_detect_encoding_len",
            RuntimeFnId::MbConvertEncoding => "mb_convert_encoding",
            RuntimeFnId::MbConvertEncodingLen => "mb_convert_encoding_len",
            RuntimeFnId::MbConvertVariables => "mb_convert_variables",
            RuntimeFnId::MbEncodeNumericentity => "mb_encode_numericentity",
            RuntimeFnId::MbEncodeNumericentityLen => "mb_encode_numericentity_len",
            RuntimeFnId::MbDecodeNumericentity => "mb_decode_numericentity",
            RuntimeFnId::MbDecodeNumericentityLen => "mb_decode_numericentity_len",
            RuntimeFnId::MbDecodeMimeheader => "mb_decode_mimeheader",
            RuntimeFnId::MbEncodeMimeheader => "mb_encode_mimeheader",
            RuntimeFnId::MbOutputHandler => "mb_output_handler",
            RuntimeFnId::MbGetInfo => "mb_get_info",
            RuntimeFnId::MbGetInfoLen => "mb_get_info_len",
            RuntimeFnId::SharedIni => "__elephc_shared_ini",
            RuntimeFnId::TokenizerErrorLocation => "__elephc_tokenizer_error_location",
            RuntimeFnId::ElephcFdStream => "__elephc_fd_stream",
            RuntimeFnId::ElephcProcResource => "__elephc_proc_resource",
            RuntimeFnId::ElephcResourceClose => "__elephc_resource_close",
            RuntimeFnId::ElephcResourceKind => "__elephc_resource_kind",
            RuntimeFnId::ElephcResourcePayload => "__elephc_resource_payload",
            RuntimeFnId::MbParseStr => "mb_parse_str",
            RuntimeFnId::ParseStr => "__elephc_parse_str",
            RuntimeFnId::MbSendMail => "mb_send_mail",
            RuntimeFnId::MbHttpInput => "mb_http_input",
            RuntimeFnId::MbHttpInputLen => "mb_http_input_len",
            RuntimeFnId::MbRegexEncoding => "mb_regex_encoding",
            RuntimeFnId::MbRegexEncodingInt => "mb_regex_encoding_int",
            RuntimeFnId::MbRegexSetOptions => "mb_regex_set_options",
            RuntimeFnId::MbRegexSetOptionsLen => "mb_regex_set_options_len",
            RuntimeFnId::Md5 => "md5",
            RuntimeFnId::Crypt => "crypt",
            RuntimeFnId::NumberFormat => "number_format",
            RuntimeFnId::Octdec => "octdec",
            RuntimeFnId::Ord => "ord",
            RuntimeFnId::ParseUrl => "parse_url",
            RuntimeFnId::Printf => "printf",
            RuntimeFnId::Rtrim => "rtrim",
            RuntimeFnId::Sha1 => "sha1",
            RuntimeFnId::Sprintf => "sprintf",
            RuntimeFnId::Sscanf => "sscanf",
            RuntimeFnId::StrContains => "str_contains",
            RuntimeFnId::StrEndsWith => "str_ends_with",
            RuntimeFnId::StrGetcsv => "str_getcsv",
            RuntimeFnId::StrIreplace => "str_ireplace",
            RuntimeFnId::StrPad => "str_pad",
            RuntimeFnId::StrRepeat => "str_repeat",
            RuntimeFnId::StrReplace => "str_replace",
            RuntimeFnId::StrSplit => "str_split",
            RuntimeFnId::StrStartsWith => "str_starts_with",
            RuntimeFnId::StrWordCount => "str_word_count",
            RuntimeFnId::Strcasecmp => "strcasecmp",
            RuntimeFnId::Strcmp => "strcmp",
            RuntimeFnId::Strncasecmp => "strncasecmp",
            RuntimeFnId::Strncmp => "strncmp",
            RuntimeFnId::StripTags => "strip_tags",
            RuntimeFnId::Stripos => "stripos",
            RuntimeFnId::Strpos => "strpos",
            RuntimeFnId::StrposInt => "strpos_int",
            RuntimeFnId::StriposInt => "stripos_int",
            RuntimeFnId::StrrposInt => "strrpos_int",
            RuntimeFnId::StrriposInt => "strripos_int",
            RuntimeFnId::Strripos => "strripos",
            RuntimeFnId::Strrpos => "strrpos",
            RuntimeFnId::Strrchr => "strrchr",
            RuntimeFnId::Strspn => "strspn",
            RuntimeFnId::Strcspn => "strcspn",
            RuntimeFnId::VersionCompare => "version_compare",
            RuntimeFnId::Levenshtein => "levenshtein",
            RuntimeFnId::Hebrev => "hebrev",
            RuntimeFnId::Metaphone => "metaphone",
            RuntimeFnId::SimilarText => "similar_text",
            RuntimeFnId::ConvertUudecode => "convert_uudecode",
            RuntimeFnId::Unpack => "unpack",
            RuntimeFnId::HttpBuildQuery => "http_build_query",
            RuntimeFnId::GetHtmlTranslationTable => "get_html_translation_table",
            RuntimeFnId::Strtok => "strtok",
            RuntimeFnId::HtmlspecialcharsDecode => "htmlspecialchars_decode",
            RuntimeFnId::Strnatcmp => "strnatcmp",
            RuntimeFnId::Strnatcasecmp => "strnatcasecmp",
            RuntimeFnId::Strcoll => "strcoll",
            RuntimeFnId::EscapeShellArg => "escapeshellarg",
            RuntimeFnId::EscapeShellCmd => "escapeshellcmd",
            RuntimeFnId::StrIncrement => "str_increment",
            RuntimeFnId::StrDecrement => "str_decrement",
            RuntimeFnId::StrShuffle => "str_shuffle",
            RuntimeFnId::Strtr => "strtr",
            RuntimeFnId::Strstr => "strstr",
            RuntimeFnId::Stristr => "stristr",
            RuntimeFnId::Strpbrk => "strpbrk",
            RuntimeFnId::StrstrLen => "strstr_len",
            RuntimeFnId::ChunkSplitLen => "chunk_split_len",
            RuntimeFnId::Bin2HexLen => "bin2hex_len",
            RuntimeFnId::StrSplitCount => "str_split_count",
            RuntimeFnId::Base64DecodedLen => "base64_decoded_len",
            RuntimeFnId::ParseUrlCount => "parse_url_count",
            RuntimeFnId::CountCharsDistinct => "count_chars_distinct",
            RuntimeFnId::InetPtonLen => "inet_pton_len",
            RuntimeFnId::Ip2longInt => "ip2long_int",
            RuntimeFnId::StripTagsLen => "strip_tags_len",
            RuntimeFnId::Substr => "substr",
            RuntimeFnId::SubstrCompare => "substr_compare",
            RuntimeFnId::SubstrCount => "substr_count",
            RuntimeFnId::SubstrReplace => "substr_replace",
            RuntimeFnId::Trim => "trim",
            RuntimeFnId::Ucfirst => "ucfirst",
            RuntimeFnId::Ucwords => "ucwords",
            RuntimeFnId::Vprintf => "vprintf",
            RuntimeFnId::Vsprintf => "vsprintf",
            RuntimeFnId::Wordwrap => "wordwrap",
            RuntimeFnId::ElephcGmmktimeRaw => "__elephc_gmmktime_raw",
            RuntimeFnId::ElephcMktimeRaw => "__elephc_mktime_raw",
            RuntimeFnId::ElephcStrtotimeRaw => "__elephc_strtotime_raw",
            RuntimeFnId::ElephcSetlocaleQuery => "__elephc_setlocale_query",
            RuntimeFnId::ElephcSetlocaleSet => "__elephc_setlocale_set",
            RuntimeFnId::Checkdate => "checkdate",
            RuntimeFnId::ClassAttributeArgs => "class_attribute_args",
            RuntimeFnId::ClassAttributeNames => "class_attribute_names",
            RuntimeFnId::ClassGetAttributes => "class_get_attributes",
            RuntimeFnId::Date => "date",
            RuntimeFnId::DateDefaultTimezoneGet => "date_default_timezone_get",
            RuntimeFnId::DateDefaultTimezoneSet => "date_default_timezone_set",
            RuntimeFnId::Define => "define",
            RuntimeFnId::Defined => "defined",
            RuntimeFnId::Dl => "dl",
            RuntimeFnId::ErrorClearLast => "error_clear_last",
            RuntimeFnId::ErrorGetLast => "error_get_last",
            RuntimeFnId::Getopt => "getopt",
            RuntimeFnId::GetoptRestIndex => "__elephc_getopt_rest_index",
            RuntimeFnId::GetoptLongOptionsGuard => "__elephc_getopt_long_options_guard",
            RuntimeFnId::GetoptTakeThrow => "__elephc_getopt_take_throw",
            RuntimeFnId::GetoptTakeLongOptions => "__elephc_getopt_take_long_options",
            RuntimeFnId::GetoptSettle => "__elephc_getopt_settle",
            RuntimeFnId::GetCfgVar => "get_cfg_var",
            RuntimeFnId::GetIncludePath => "get_include_path",
            RuntimeFnId::IniParseQuantity => "ini_parse_quantity",
            RuntimeFnId::ParseIniFile => "parse_ini_file",
            RuntimeFnId::HighlightString => "highlight_string",
            RuntimeFnId::HighlightFile => "highlight_file",
            RuntimeFnId::ShowSource => "show_source",
            RuntimeFnId::PhpStripWhitespace => "php_strip_whitespace",
            RuntimeFnId::GetBrowser => "get_browser",
            RuntimeFnId::ParseIniString => "parse_ini_string",
            RuntimeFnId::PhpIniLoadedFile => "php_ini_loaded_file",
            RuntimeFnId::PhpIniScannedFiles => "php_ini_scanned_files",
            RuntimeFnId::SetIncludePath => "set_include_path",
            RuntimeFnId::SetTimeLimit => "set_time_limit",
            RuntimeFnId::Assert => "assert",
            RuntimeFnId::AssertOptions => "assert_options",
            RuntimeFnId::Exec => "exec",
            RuntimeFnId::ExecOutputInit => "__elephc_exec_output_init",
            RuntimeFnId::ExecOutput => "__elephc_exec_output",
            RuntimeFnId::ExecStatus => "__elephc_exec_status",
            RuntimeFnId::ExtensionLoaded => "extension_loaded",
            RuntimeFnId::Getdate => "getdate",
            RuntimeFnId::Getenv => "getenv",
            RuntimeFnId::Getmypid => "getmypid",
            RuntimeFnId::Getmyuid => "getmyuid",
            RuntimeFnId::Getmygid => "getmygid",
            RuntimeFnId::Getmyinode => "getmyinode",
            RuntimeFnId::Getlastmod => "getlastmod",
            RuntimeFnId::GetCurrentUser => "get_current_user",
            RuntimeFnId::Getrusage => "getrusage",
            RuntimeFnId::SysGetloadavg => "sys_getloadavg",
            RuntimeFnId::NlLanginfo => "nl_langinfo",
            RuntimeFnId::Localeconv => "localeconv",
            RuntimeFnId::TimeNanosleep => "time_nanosleep",
            RuntimeFnId::TimeSleepUntil => "time_sleep_until",
            RuntimeFnId::Chroot => "chroot",
            RuntimeFnId::CliSetProcessTitle => "cli_set_process_title",
            RuntimeFnId::CliGetProcessTitle => "cli_get_process_title",
            RuntimeFnId::Openlog => "openlog",
            RuntimeFnId::Syslog => "syslog",
            RuntimeFnId::Closelog => "closelog",
            RuntimeFnId::Mail => "mail",
            RuntimeFnId::Gmdate => "gmdate",
            RuntimeFnId::Gmmktime => "gmmktime",
            RuntimeFnId::Header => "header",
            RuntimeFnId::Hrtime => "hrtime",
            RuntimeFnId::HttpResponseCode => "http_response_code",
            RuntimeFnId::JsonDecode => "json_decode",
            RuntimeFnId::JsonEncode => "json_encode",
            RuntimeFnId::JsonEncodeStr => "json_encode_str",
            RuntimeFnId::JsonDecodeCount => "json_decode_count",
            RuntimeFnId::JsonLastError => "json_last_error",
            RuntimeFnId::JsonLastErrorMsg => "json_last_error_msg",
            RuntimeFnId::JsonValidate => "json_validate",
            RuntimeFnId::Localtime => "localtime",
            RuntimeFnId::MemoryGetAllocations => "memory_get_allocations",
            RuntimeFnId::MemoryGetFrees => "memory_get_frees",
            RuntimeFnId::MemoryGetPeakUsage => "memory_get_peak_usage",
            RuntimeFnId::MemoryGetUsage => "memory_get_usage",
            RuntimeFnId::MemoryResetPeakUsage => "memory_reset_peak_usage",
            RuntimeFnId::Microtime => "microtime",
            RuntimeFnId::Mktime => "mktime",
            RuntimeFnId::Passthru => "passthru",
            RuntimeFnId::PhpUname => "php_uname",
            RuntimeFnId::Phpversion => "phpversion",
            RuntimeFnId::PregLastError => "preg_last_error",
            RuntimeFnId::PregLastErrorMsg => "preg_last_error_msg",
            RuntimeFnId::PregMatch => "preg_match",
            RuntimeFnId::PregMatchAll => "preg_match_all",
            RuntimeFnId::PregReplace => "preg_replace",
            RuntimeFnId::PregSplit => "preg_split",
            RuntimeFnId::PregCompile => "__elephc_preg_compile",
            RuntimeFnId::PregMatchCompiled => "__elephc_preg_match_compiled",
            RuntimeFnId::PregFree => "__elephc_preg_free",
            RuntimeFnId::Putenv => "putenv",
            RuntimeFnId::Serialize => "serialize",
            RuntimeFnId::ShellExec => "shell_exec",
            RuntimeFnId::Sleep => "sleep",
            RuntimeFnId::Strtotime => "strtotime",
            RuntimeFnId::System => "system",
            RuntimeFnId::Time => "time",
            RuntimeFnId::Unserialize => "unserialize",
            RuntimeFnId::Usleep => "usleep",
            RuntimeFnId::ElephcPgLegacyHandle => "__elephc_pg_legacy_handle",
            RuntimeFnId::ElephcPgWeakConnection => "__elephc_pg_weak_connection",
            RuntimeFnId::ElephcPgHydrateProperty => "__elephc_pg_hydrate_property",
            RuntimeFnId::ElephcPgRuntimeFetch => "__elephc_pg_runtime_fetch",
            RuntimeFnId::GetResourceId => "get_resource_id",
            RuntimeFnId::GetResourceType => "get_resource_type",
            RuntimeFnId::Gettype => "gettype",
            RuntimeFnId::IntvalBase => "intval_base",
            RuntimeFnId::IsCallable => "is_callable",
            RuntimeFnId::IsFinite => "is_finite",
            RuntimeFnId::IsInfinite => "is_infinite",
            RuntimeFnId::IsNan => "is_nan",
            RuntimeFnId::IsNumeric => "is_numeric",
            RuntimeFnId::Settype => "settype",
        }
    }
}

/// Truncates a runtime callable signature while keeping all parameter metadata aligned.
fn truncate_callable_params(sig: &mut crate::types::FunctionSig, count: usize) {
    sig.params.truncate(count);
    sig.param_type_exprs.truncate(count);
    sig.param_attributes.truncate(count);
    sig.defaults.truncate(count);
    sig.ref_params.truncate(count);
    sig.declared_params.truncate(count);
    if sig
        .variadic
        .as_deref()
        .is_some_and(|name| !sig.params.iter().any(|(param_name, _)| param_name == name))
    {
        sig.variadic = None;
    }
}

/// Replaces one runtime callable parameter type when the parameter exists.
fn set_callable_param_type(
    sig: &mut crate::types::FunctionSig,
    index: usize,
    php_type: crate::types::PhpType,
) {
    if let Some((_, param_ty)) = sig.params.get_mut(index) {
        *param_ty = php_type;
    }
}

#[cfg(test)]
mod tests {
    use super::RuntimeFnId;
    use crate::builtins::semantics::BuiltinResultOwnership;
    use crate::types::PhpType;

    /// The declared-array union is boxed, but `array_values()` always returns dense Mixed slots.
    #[test]
    fn array_values_fallback_normalizes_declared_array_union_result() {
        assert_eq!(
            RuntimeFnId::ArrayValues.fallback_result_type(
                &[PhpType::php_array()],
                &PhpType::Mixed,
            ),
            PhpType::Array(Box::new(PhpType::Mixed)),
        );
    }

    /// Pins the contracts used by argument cleanup and synthetic callable wrappers.
    #[test]
    fn runtime_result_ownership_distinguishes_fresh_boxes_from_concat_storage() {
        assert_eq!(RuntimeFnId::FilePutContents.result_ownership(), BuiltinResultOwnership::NonHeap);
        for target in [
            RuntimeFnId::Getdate,
            RuntimeFnId::Localtime,
            RuntimeFnId::Strtotime,
            RuntimeFnId::Hrtime,
            RuntimeFnId::GraphemeStrrev,
            RuntimeFnId::StripTags,
            RuntimeFnId::Fwrite,
            RuntimeFnId::Fputcsv,
            RuntimeFnId::StreamFilterAppend,
            RuntimeFnId::StreamFilterPrepend,
        ] {
            assert_eq!(target.result_ownership(), BuiltinResultOwnership::Fresh);
        }
        for target in [
            RuntimeFnId::StrRepeat,
            RuntimeFnId::StrReplace,
            RuntimeFnId::Fread,
            RuntimeFnId::Sprintf,
            RuntimeFnId::Vsprintf,
            RuntimeFnId::Date,
            RuntimeFnId::Gmdate,
            RuntimeFnId::NumberFormat,
        ] {
            assert_eq!(
                target.result_ownership(),
                BuiltinResultOwnership::Independent
            );
        }
    }
}
