//! Purpose:
//! Defines the source-position value threaded through tokens, AST nodes, diagnostics, and rewrites.
//! Carries one-based line/column coordinates and a source identity from lexer output into later passes.
//!
//! Called from:
//! - `crate::syntax::lexer`, `crate::syntax::parser`, and diagnostic-producing compiler passes.
//!
//! Key details:
//! - Spans describe the original PHP source location and should be preserved through AST rewrites.
//! - `end_line`/`end_col` are the EXCLUSIVE end position (the character after the
//!   spanned text). A span whose end equals its start is a point span: the extent
//!   is unknown and only the start position is meaningful.
//! - Spans stay 16 bytes: included-file identity is packed into unused high bits of `end_col`,
//!   preserving the AST and parser-frame size while distinguishing equal source coordinates.
//!   A pair too wide for those bits (a column past 65535, or a very late source identity) is
//!   interned in a process-wide table instead, so no source is ever too wide to compile.

/// The first line number handed out to synthetically built nodes.
///
/// Far above any plausible source file, so a synthetic span can never equal one the lexer
/// produced. That matters because spans are used as MAP KEYS, not just as coordinates.
pub const SYNTHETIC_LINE_BASE: u32 = 1_000_000;

/// Counts synthetic lines handed out this process. A compile is one process, so a given
/// program always gets the same numbering.
static NEXT_SYNTHETIC_LINE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Marks an `end_col` that carries an included file's source identity, not a bare column.
const PACKED_SOURCE_SPAN: u32 = 1 << 31;
/// Marks a packed `end_col` whose identity and column live in [`INTERNED_SPAN_ENDS`]: the low
/// bits are an index there. Used when either half is too wide for the inline form below.
const INTERNED_SOURCE_SPAN: u32 = 1 << 30;
/// Inline form: the source identity in bits 16 to 29 (so at most 16383), the end column in
/// bits 0 to 15 (at most 65535).
const SOURCE_ID_MASK: u32 = 0x3fff;
const PACKED_END_COL_MASK: u32 = 0xffff;
const INTERNED_INDEX_MASK: u32 = INTERNED_SOURCE_SPAN - 1;

/// `(source id, end column)` pairs that do not fit the inline form, such as a column past 65535
/// on one long line of an included file (#1292).
///
/// Process-wide rather than per thread, because a span may be read on another thread than the
/// one that built it. A pair always interns to the same index, so two spans are equal exactly
/// when their coordinates and source are: spans stay usable as map keys. Nothing is ever
/// removed. The table grows by one entry (about 24 bytes with its reverse map) per distinct
/// `(file, column)` pair that does not fit inline, so a long minified line interns roughly one
/// pair per token past column 65535, and a compile with more than 16383 included files interns
/// every span position of the files beyond that. Both cost a lock and a hash lookup per span
/// instead of a bit test, which is slower but no longer aborts.
static INTERNED_SPAN_ENDS: std::sync::OnceLock<std::sync::RwLock<InternedSpanEnds>> =
    std::sync::OnceLock::new();

/// The interned pairs, in index order, and the reverse map that keeps each pair unique.
#[derive(Default)]
struct InternedSpanEnds {
    pairs: Vec<(u32, u32)>,
    indices: crate::fast_hash::FastMap<(u32, u32), u32>,
}

/// Returns the process-wide table of wide span ends.
fn interned_span_ends() -> &'static std::sync::RwLock<InternedSpanEnds> {
    INTERNED_SPAN_ENDS.get_or_init(Default::default)
}

/// Returns the table index for one wide `(source id, end column)` pair, adding it if new.
fn intern_span_end(source_id: u32, end_col: u32) -> u32 {
    let key = (source_id, end_col);
    let table = interned_span_ends();
    if let Some(&index) = table.read().unwrap_or_else(|poison| poison.into_inner()).indices.get(&key) {
        return index;
    }
    let mut table = table.write().unwrap_or_else(|poison| poison.into_inner());
    if let Some(&index) = table.indices.get(&key) {
        return index;
    }
    let index = u32::try_from(table.pairs.len())
        .ok()
        .filter(|index| *index <= INTERNED_INDEX_MASK)
        .expect("more than 2^30 distinct wide included-source span ends in one process");
    table.pairs.push(key);
    table.indices.insert(key, index);
    index
}

/// Returns the `(source id, end column)` pair stored at one table index.
fn interned_span_end(index: u32) -> (u32, u32) {
    interned_span_ends().read().unwrap_or_else(|poison| poison.into_inner()).pairs[index as usize]
}

std::thread_local! {
    static NEXT_SOURCE_ID: std::cell::Cell<u32> = const { std::cell::Cell::new(1) };
    /// Source identities for synthetic parses (literal `eval` fragments).
    ///
    /// A SEPARATE counter from [`NEXT_SOURCE_ID`], which [`Span::reset_source_ids`] rewinds at
    /// the start of every compile: sharing it let a fragment parsed after a reset alias an
    /// included file's identity in span-keyed maps such as `builtin_call_types` (issue #1291).
    /// Starting above [`SOURCE_ID_MASK`] keeps every synthetic id clear of the include range for
    /// any realistic file count (an include or autoload id only reaches that range after 16_383
    /// file parses in one compile, which is pathological).
    static NEXT_SYNTHETIC_SOURCE_ID: std::cell::Cell<u32> =
        const { std::cell::Cell::new(SOURCE_ID_MASK + 1) };
    /// The physical file each source identity was lexed from, for diagnostics.
    /// Per thread like `NEXT_SOURCE_ID`, so parallel compilations name their own files.
    /// The pipeline registers the entry file under identity 0 before frontend processing.
    /// Codegen reads the map from the module (`Module::source_files`, built from
    /// [`Span::source_paths_snapshot`]), never from here, because it may run on worker threads.
    ///
    /// A checker error carries only a span; without this a diagnostic from an included or
    /// autoloaded file printed `error[line:col]` with no way to tell which of thousands of files
    /// it came from. Entries are overwritten when an identity is handed out again after
    /// [`Span::reset_source_ids`], so a lookup always names the latest file lexed with that id.
    static SOURCE_PATHS: std::cell::RefCell<std::collections::BTreeMap<u32, String>> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// The thread-local source-ID counters at one moment; see [`Span::counters_checkpoint`].
#[derive(Debug, Clone, Copy)]
pub struct SpanCounters {
    next_source_id: u32,
    next_synthetic_source_id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
/// Source position span for AST nodes.
pub struct Span {
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    /// The upper bits carry source identity for included files; use [`Span::end_column`]
    /// to read the coordinate without the packed identity.
    pub end_col: u32,
}

impl Span {
    /// Creates a point span from one-based line and column coordinates.
    /// The end position equals the start (extent unknown).
    pub fn new(line: u32, col: u32) -> Self {
        Self {
            line,
            col,
            end_line: line,
            end_col: Self::pack_end_column(col, 0),
        }
    }

    /// Creates a point span associated with one physical source file.
    pub fn new_in_source(line: u32, col: u32, source_id: u32) -> Self {
        Self {
            line,
            col,
            end_line: line,
            end_col: Self::pack_end_column(col, source_id),
        }
    }

    /// Creates a default-source span from one-based start and exclusive end positions.
    ///
    /// Test-only: the lexer builds extents with `with_end_from`, which keeps the start token's
    /// source identity; a bare default-source extent is only useful for constructing fixtures.
    #[cfg(test)]
    pub fn with_end(line: u32, col: u32, end_line: u32, end_col: u32) -> Self {
        Self {
            line,
            col,
            end_line,
            end_col: Self::pack_end_column(end_col, 0),
        }
    }

    /// Creates a span extent while preserving the identity attached to its token start.
    pub fn with_end_from(start: Span, end: Span) -> Self {
        Self {
            line: start.line,
            col: start.col,
            end_line: end.end_line,
            end_col: Self::pack_end_column(end.end_column(), start.source_id()),
        }
    }

    /// Returns a fresh source identity for a separately parsed included file.
    pub fn fresh_source_id() -> u32 {
        NEXT_SOURCE_ID.with(|next| {
            let id = next.get();
            // An identity past the inline range is interned with its column instead, so the
            // only limit left is the counter itself.
            next.set(id.checked_add(1).expect("included source identity counter overflowed u32"));
            id
        })
    }

    /// Records the physical file a source identity was lexed from.
    pub fn register_source_path(source_id: u32, path: impl Into<String>) {
        let path = path.into();
        SOURCE_PATHS.with(|paths| {
            paths.borrow_mut().insert(source_id, path);
        });
    }

    /// Returns the physical file this span was lexed from, when one was registered.
    pub fn source_path(self) -> Option<String> {
        let source_id = self.source_id();
        SOURCE_PATHS.with(|paths| paths.borrow().get(&source_id).cloned())
    }

    /// Snapshot of the source identities registered on this thread and their files.
    ///
    /// EIR lowering copies this into the module so codegen, which may run on another
    /// thread, can still name the physical file of an instruction's span. Identities are
    /// thread-local, so the snapshot — not the live table — is what keeps two parallel
    /// compilations from naming each other's files.
    pub fn registered_source_paths() -> Vec<(u32, String)> {
        SOURCE_PATHS.with(|paths| {
            paths
                .borrow()
                .iter()
                .map(|(id, path)| (*id, path.clone()))
                .collect()
        })
    }

    /// Resets source identities at the beginning of a compile's root include resolution.
    ///
    /// Only the root resolver resets the counter. Autoloaded files and their includes continue
    /// allocating fresh identities, so span-keyed checker results cannot leak between files.
    ///
    /// The path map forgets every included file of an earlier compile on this thread but keeps
    /// identity 0: the pipeline registers the entry file there before the resolver rewinds.
    pub fn reset_source_ids() {
        NEXT_SOURCE_ID.with(|next| next.set(1));
        SOURCE_PATHS.with(|paths| paths.borrow_mut().retain(|id, _| *id == 0));
    }

    /// Returns every file path recorded on this thread since the last reset, by source identity.
    pub fn source_paths_snapshot() -> std::collections::BTreeMap<u32, String> {
        SOURCE_PATHS.with(|paths| paths.borrow().clone())
    }

    /// Captures thread-local include and synthetic source IDs for discarded work.
    ///
    /// Process-global synthetic lines stay monotonic: another thread may allocate live spans
    /// while an autoload prelude probe is in progress.
    pub fn counters_checkpoint() -> SpanCounters {
        SpanCounters {
            next_source_id: NEXT_SOURCE_ID.with(|next| next.get()),
            next_synthetic_source_id: NEXT_SYNTHETIC_SOURCE_ID.with(|next| next.get()),
        }
    }

    /// Restores thread-local source IDs after a discarded parse, leaving global spans fresh.
    pub fn restore_counters(checkpoint: SpanCounters) {
        NEXT_SOURCE_ID.with(|next| next.set(checkpoint.next_source_id));
        NEXT_SYNTHETIC_SOURCE_ID.with(|next| next.set(checkpoint.next_synthetic_source_id));
    }

    /// Returns a source identity for a synthetic parse that [`Span::reset_source_ids`] must not
    /// rewind.
    ///
    /// Used for literal `eval` fragments: an included file's identity is only unique WITHIN one
    /// include-resolution unit, so a fragment sharing that counter could alias an already-stored
    /// include id in span-keyed maps such as `builtin_call_types` (issue #1291).
    pub fn fresh_synthetic_source_id() -> u32 {
        NEXT_SYNTHETIC_SOURCE_ID.with(|next| {
            let id = next.get();
            next.set(
                id.checked_add(1)
                    .expect("synthetic source identity counter overflowed u32"),
            );
            id
        })
    }

    /// Returns the source end column without the included-file identity bits.
    pub fn end_column(self) -> u32 {
        if self.end_col & PACKED_SOURCE_SPAN == 0 {
            self.end_col
        } else if self.end_col & INTERNED_SOURCE_SPAN != 0 {
            interned_span_end(self.end_col & INTERNED_INDEX_MASK).1
        } else {
            self.end_col & PACKED_END_COL_MASK
        }
    }

    /// Returns the included-file identity, or zero for the root/default source.
    pub fn source_id(self) -> u32 {
        if self.end_col & PACKED_SOURCE_SPAN == 0 {
            0
        } else if self.end_col & INTERNED_SOURCE_SPAN != 0 {
            interned_span_end(self.end_col & INTERNED_INDEX_MASK).0
        } else {
            (self.end_col >> 16) & SOURCE_ID_MASK
        }
    }

    /// Packs an included-file source identity with its end column.
    ///
    /// Inline when both fit; otherwise the pair is interned. The choice depends only on the pair,
    /// so one pair never has two encodings and span equality stays exact.
    ///
    /// A root-source column stays bare unless it reaches bit 31 (a line past 2^31 columns), where
    /// the bare value would read as a packed one; it is interned with source 0 instead.
    fn pack_end_column(end_col: u32, source_id: u32) -> u32 {
        if source_id == 0 && end_col & PACKED_SOURCE_SPAN == 0 {
            return end_col;
        }
        if source_id != 0 && source_id <= SOURCE_ID_MASK && end_col <= PACKED_END_COL_MASK {
            return PACKED_SOURCE_SPAN | (source_id << 16) | end_col;
        }
        PACKED_SOURCE_SPAN | INTERNED_SOURCE_SPAN | intern_span_end(source_id, end_col)
    }

    /// Creates a dummy span at line 0, column 0.
    /// Used for synthetic or generated nodes without a source location.
    pub fn dummy() -> Self {
        Self {
            line: 0,
            col: 0,
            end_line: 0,
            end_col: 0,
        }
    }

    /// A DISTINCT span for one synthetically built node.
    ///
    /// A span is not only a diagnostic coordinate: the checker records every builtin call's
    /// inferred type in `CheckResult::builtin_call_types`, KEYED BY SPAN, and lowering reads it
    /// back. Nodes that all carry `dummy()` therefore share one key, so the map cannot name an
    /// individual call among them and lowering falls back to the builtin's DECLARED return type.
    ///
    /// That fallback used to be a miscompile: six builtins checked as `PhpType::Pointer` or
    /// `PhpType::Callable` while declaring `mixed`, because `TypeSpec` had no variant for
    /// either, so codegen got a boxed cell for a raw descriptor. `TypeSpec::Ptr` and
    /// `TypeSpec::Callable` fixed that at the declaration, and it was measured: with `dummy()`
    /// put back, all 276 PDO tests pass.
    ///
    /// Distinct spans remain because the assertion in `resolve_registry_builtin_result_type`
    /// compares the declared and checked types, and can only do so where the checked one is
    /// findable — under `dummy()` the map is skipped for every prelude call, and the next
    /// mismatched declaration would go unwitnessed there.
    ///
    /// Lines start past `SYNTHETIC_LINE_BASE` so a synthetic node cannot collide with a node
    /// from real source either, and the counter is per-process: one compile is one process, so
    /// the numbering is stable for a given program.
    pub fn synthetic() -> Self {
        let line = SYNTHETIC_LINE_BASE
            + NEXT_SYNTHETIC_LINE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self {
            line,
            col: 1,
            end_line: line,
            end_col: 1,
        }
    }

    /// Does this span point at a place in the program's own source?
    ///
    /// Three things carry a span: real source, `dummy()`, and `synthetic()`. Passes that treat a
    /// node as compiler-generated must ask this rather than testing `line == 0`, which was the
    /// only spelling of "generated" before synthetic spans existed and now answers wrongly for
    /// half of them.
    pub fn is_from_source(self) -> bool {
        self.line != 0 && self.line < SYNTHETIC_LINE_BASE
    }

    /// The line a running program may report for this span: its source line, or 0 for a node
    /// the compiler built. A synthetic line (1 000 000 and up) names no place in the program, and
    /// it is numbered in an order that changes from run to run, so publishing it made two builds
    /// of one program differ.
    pub fn source_line(self) -> u32 {
        if self.is_from_source() {
            self.line
        } else {
            0
        }
    }

    /// Can this span single out ONE node?
    ///
    /// A `dummy()` cannot: every node built without a source location shares it, so anything
    /// keyed by it — `builtin_call_types`, `throw_access_sites`, `loop_storage_types`, the
    /// call-type memo in loop-storage stabilisation — hands one node's entry to all the others.
    /// A synthetic span can, which is the whole reason it exists.
    pub fn identifies_a_node(self) -> bool {
        self.line != 0
    }

    /// Returns true when the span covers a real extent (an end position past
    /// the start), as opposed to a point span or a dummy.
    pub fn has_extent(self) -> bool {
        self.end_line > self.line || (self.end_line == self.line && self.end_column() > self.col)
    }

    /// Returns the union of two spans: the earlier start and the later end.
    ///
    /// The merged span carries the EARLIER start's source identity and DROPS the other
    /// operand's, so a merge across an included file keys as the file that supplied the earlier
    /// start. A `dummy()` operand (line 0) is ignored so merging with a node built without a
    /// source location never drags a real span to 0:0; a `synthetic()` span is NOT ignored,
    /// because its line starts at `SYNTHETIC_LINE_BASE`.
    pub fn merge(self, other: Span) -> Span {
        if other.line == 0 {
            return self;
        }
        if self.line == 0 {
            return other;
        }
        let (line, col) = if (other.line, other.col) < (self.line, self.col) {
            (other.line, other.col)
        } else {
            (self.line, self.col)
        };
        let start_source_id = if (other.line, other.col) < (self.line, self.col) {
            other.source_id()
        } else {
            self.source_id()
        };
        let other_end = (other.end_line, other.end_column());
        let self_end = (self.end_line, self.end_column());
        let (end_line, end_col) = if other_end > self_end { other_end } else { self_end };
        Span {
            line,
            col,
            end_line,
            end_col: Self::pack_end_column(end_col, start_source_id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Restoring discarded source IDs must not recycle synthetic spans allocated on another thread.
    #[test]
    fn probe_source_restore_keeps_concurrent_synthetic_spans_monotonic() {
        let checkpoint = Span::counters_checkpoint();
        let source_id = Span::fresh_source_id();
        let synthetic_source_id = Span::fresh_synthetic_source_id();
        let concurrent_span = std::thread::spawn(Span::synthetic).join().unwrap();

        Span::restore_counters(checkpoint);

        assert_eq!(Span::fresh_source_id(), source_id);
        assert_eq!(Span::fresh_synthetic_source_id(), synthetic_source_id);
        assert!(
            Span::synthetic().line > concurrent_span.line,
            "restoring thread-local IDs must preserve another thread's synthetic span"
        );
    }

    /// Spans are embedded in every token and AST node and flow through the
    /// recursive-descent parser's stack frames; growing this struct directly
    /// deepens no recursion but fattens every frame, and 2 MiB test threads
    /// overflowed when it doubled to 32 bytes. Keep it at 16.
    #[test]
    fn span_stays_16_bytes() {
        assert_eq!(std::mem::size_of::<Span>(), 16);
    }

    /// A synthetic source id survives an include-resolution reset and stays clear of the include
    /// range, so an eval fragment cannot alias an included file's identity (issue #1291).
    #[test]
    fn synthetic_source_ids_survive_an_include_reset() {
        let first = Span::fresh_synthetic_source_id();
        Span::reset_source_ids();
        let second = Span::fresh_synthetic_source_id();
        assert_ne!(first, second);
        assert!(first > SOURCE_ID_MASK, "synthetic ids stay clear of the include range");
        assert!(second > SOURCE_ID_MASK);
    }

    /// A registered identity names its file through every span lexed with it, an unregistered
    /// one and an entry identity not yet registered by the pipeline name none. Registering the
    /// same identity after a reset replaces the earlier file.
    #[test]
    fn registered_source_paths_name_the_file_of_their_spans() {
        Span::register_source_path(9_101, "src/Counter.lfc");
        let span = Span::with_end_from(
            Span::new_in_source(9, 9, 9_101),
            Span::new_in_source(9, 47, 9_101),
        );
        assert_eq!(span.source_path().as_deref(), Some("src/Counter.lfc"));
        assert_eq!(Span::new_in_source(9, 9, 9_102).source_path(), None);
        assert_eq!(Span::new(9, 9).source_path(), None, "source 0 is unregistered outside the pipeline");
        Span::register_source_path(9_101, "src/Fixed.lfc");
        assert_eq!(span.source_path().as_deref(), Some("src/Fixed.lfc"));
    }

    /// A column past the inline 16 bits keeps its value and its source identity (#1292), and
    /// stays a distinct key from the same coordinates in another source or with another end.
    #[test]
    fn included_source_column_past_16_bits_round_trips() {
        let wide = Span::new_in_source(1, 70_000, 5);
        assert_eq!(wide.end_column(), 70_000);
        assert_eq!(wide.source_id(), 5);
        assert_eq!(wide.col, 70_000);
        assert_eq!(wide, Span::new_in_source(1, 70_000, 5));
        assert_ne!(wide, Span::new_in_source(1, 70_000, 6));
        assert_ne!(wide, Span::new(1, 70_000));

        let longer = Span::with_end_from(wide, Span::new_in_source(1, 70_010, 5));
        let shorter = Span::with_end_from(wide, Span::new_in_source(1, 70_004, 5));
        assert_eq!(longer.end_column(), 70_010);
        assert_eq!(longer.source_id(), 5);
        assert_ne!(longer, shorter);
        assert_eq!(shorter.merge(longer), longer);

        let crossing = Span::with_end_from(Span::new_in_source(1, 65_530, 5), wide);
        assert_eq!((crossing.col, crossing.end_column(), crossing.source_id()), (65_530, 70_000, 5));
    }

    /// A root column that reaches bit 31 is interned rather than read back as a packed value.
    #[test]
    fn root_column_past_31_bits_round_trips() {
        let huge = Span::new(1, 0xC000_0005);
        assert_eq!(huge.end_column(), 0xC000_0005);
        assert_eq!(huge.source_id(), 0);
        let extent = Span::with_end(1, 1, 1, 0x8000_0000);
        assert_eq!((extent.end_column(), extent.source_id()), (0x8000_0000, 0));
        assert_ne!(huge, Span::new_in_source(1, 0xC000_0005, 1));
    }

    /// A source identity past the inline 14 bits is interned rather than refused.
    #[test]
    fn source_identity_past_the_inline_range_round_trips() {
        let late = Span::new_in_source(3, 9, SOURCE_ID_MASK + 1);
        assert_eq!(late.source_id(), SOURCE_ID_MASK + 1);
        assert_eq!(late.end_column(), 9);
        assert_ne!(late, Span::new_in_source(3, 9, 1));
        let inline = Span::new_in_source(3, 9, SOURCE_ID_MASK);
        assert_eq!(inline.source_id(), SOURCE_ID_MASK);
        assert_eq!(inline.end_col & INTERNED_SOURCE_SPAN, 0);
    }

    /// Equal source coordinates from included files remain distinct map keys.
    #[test]
    fn included_source_identity_is_packed_without_changing_coordinates() {
        let first = Span::new_in_source(4, 10, 7);
        let second = Span::new_in_source(4, 10, 8);
        assert_ne!(first, second);
        assert_eq!(first.source_id(), 7);
        assert_eq!(first.end_column(), 10);

        let extended = Span::with_end_from(first, Span::new_in_source(4, 20, 7));
        assert_eq!(extended.source_id(), 7);
        assert_eq!(extended.end_column(), 20);
        assert!(extended.has_extent());
    }

    /// An included-file end past the inline 16-bit field keeps its exact column and identity.
    ///
    /// It used to abort the compile (#1292); a saturating fallback would put a token that
    /// STARTS past that column before its own end, so `has_extent()` would be false and source
    /// maps would drop the end (#1306).
    #[test]
    fn an_included_end_past_the_packed_field_stays_exact() {
        let point = Span::new_in_source(2, 70_000, 5);
        assert_eq!(point.source_id(), 5);
        assert_eq!(point.end_column(), 70_000);
        assert!(!point.has_extent());

        let token = Span::with_end_from(point, Span::new_in_source(2, 70_010, 5));
        assert_eq!(token.source_id(), 5);
        assert_eq!(token.end_column(), 70_010);
        assert!(token.has_extent(), "an end past the start is an extent");

        let wide = Span::with_end_from(Span::new_in_source(2, 6, 5), Span::new_in_source(2, 70_008, 5));
        assert_eq!(wide.end_column(), 70_008, "a span straddling column 65535 keeps its end");

        let merged = Span::new_in_source(2, 6, 5).merge(token);
        assert_eq!(merged.end_column(), 70_010);
        assert_eq!(merged.source_id(), 5);
    }

    /// Interned wide ends stay distinct map keys exactly as inline ones do.
    #[test]
    fn overflowing_ends_keep_spans_distinct_and_equal_where_they_should() {
        let a = Span::with_end_from(Span::new_in_source(3, 70_000, 9), Span::new_in_source(3, 70_004, 9));
        let same = Span::with_end_from(Span::new_in_source(3, 70_000, 9), Span::new_in_source(3, 70_004, 9));
        let longer = Span::with_end_from(Span::new_in_source(3, 70_000, 9), Span::new_in_source(3, 70_009, 9));
        let other_file = Span::with_end_from(Span::new_in_source(3, 70_000, 10), Span::new_in_source(3, 70_004, 10));
        assert_eq!(a, same, "equal ends are one table entry, so the spans compare equal");
        assert_ne!(a, longer);
        assert_ne!(a, other_file, "the same coordinates in another included file stay distinct");
        assert_eq!(other_file.source_id(), 10);
        assert_ne!(a, Span::with_end(3, 70_000, 3, 70_004), "an included span is never a root one");
    }

    /// Verifies merge takes the earlier start and later end across lines.
    #[test]
    fn merge_unions_start_and_end() {
        let a = Span::with_end(2, 5, 2, 8);
        let b = Span::with_end(2, 10, 3, 4);
        let merged = a.merge(b);
        assert_eq!(merged, Span::with_end(2, 5, 3, 4));
    }

    /// A merged span keys as the EARLIER start's source and drops the other operand's: merging
    /// spans from two included sources must not read back as root, and with distinct starts the
    /// surviving identity is independent of the operand order; a root operand on the start side
    /// still yields root (issue #1293). Two starts at identical coordinates tie-break to the
    /// receiver, which no parser path can produce across files.
    #[test]
    fn merge_keeps_the_earlier_starts_source_identity() {
        let first = Span::new_in_source(2, 4, 5);
        let later = Span::new_in_source(9, 7, 9);
        let merged = first.merge(later);
        assert_eq!(merged.source_id(), 5, "the earlier start's identity survives the merge");
        assert_eq!((merged.line, merged.col), (2, 4));
        assert_eq!((merged.end_line, merged.end_column()), (9, 7));
        assert_eq!(later.merge(first), merged, "operand order does not change the earlier start");

        assert_eq!(Span::new(2, 4).merge(later).source_id(), 0, "a root start stays root");
        assert_eq!(
            first.merge(Span::new(9, 7)).source_id(),
            5,
            "an included start keeps its identity against a root end"
        );
    }

    /// Verifies merging with a dummy span keeps the real span unchanged in
    /// both operand orders.
    #[test]
    fn merge_ignores_dummy_operands() {
        let real = Span::with_end(4, 1, 4, 9);
        assert_eq!(real.merge(Span::dummy()), real);
        assert_eq!(Span::dummy().merge(real), real);
    }

    /// Verifies a point span reports no extent and a widened span does.
    #[test]
    fn has_extent_distinguishes_point_spans() {
        assert!(!Span::new(3, 7).has_extent());
        assert!(!Span::dummy().has_extent());
        assert!(Span::with_end(3, 7, 3, 12).has_extent());
        assert!(Span::with_end(3, 7, 4, 1).has_extent());
    }
}
