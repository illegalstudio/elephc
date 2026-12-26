//! Purpose: define disjoint stack records for include and highlight readers.
//! Called from: the compiler's portable reader, renderer and cleanup emitters.
//! Key details: offsets are measured down from the frame pointer, with 16 bytes for linkage.

/// Checks increasing frame offsets and the complete extent of each multiword record.
const fn valid(frame: usize, slots: &[(usize, usize)]) -> bool {
    if frame < 16 || frame % 16 != 0 { return false; }
    let mut previous = 0;
    let mut i = 0;
    while i < slots.len() {
        let (offset, width) = slots[i];
        if width == 0 || width % 8 != 0 || offset % 8 != 0 || offset > frame - 16
            || offset < width || offset - width < previous {
            return false;
        }
        previous = offset;
        i += 1;
    }
    true
}

/// Derives public offsets and their compile-time validation from the same rows.
macro_rules! layout {
    ($frame:ident = $size:literal; $($(#[$attr:meta])* $name:ident = $offset:literal, $width:literal;)+) => {
        pub const $frame: usize = $size;
        $($(#[$attr])* pub const $name: usize = $offset;)+
        const _: () = assert!(super::valid($frame, &[$(($name, $width)),+]));
    };
}

/// Physical slots for the include frame.
pub mod include {
    layout! {
        FRAME = 368;
        /// The name as passed: pointer and length.
        NAME = 8, 8;
        NAME_LEN = 16, 8;
        /// The caller record: the calling function's name.
        CALLER = 24, 8;
        /// The out record: buffer and byte count.
        OUT_RECORD = 32, 8;
        /// The name as a C string, which the `php://` opener reads.
        WORK = 48, 8;
        /// The open descriptor, or -1.
        FD = 56, 8;
        /// The read buffer, the bytes in it, and the room left in it.
        BUF = 64, 8;
        SIZE = 72, 8;
        REMAIN = 80, 8;
        /// The byte count of the read in progress.
        REQUEST = 88, 8;
        /// The `errno` a notice reports.
        ERRNO = 104, 8;
        /// Whether the read in progress was retried after `EINTR`.
        RETRY = 112, 8;
        /// The `strerror()` text while its length is measured.
        TEXT = 120, 8;
        /// The out record of `__rt_stream_include_open`: descriptor, size, wrapper.
        OUT = 144, 24;
        /// The cleanup record: the previous activation, the callback, its data (this frame's
        /// pointer), two unused words and the GC owner visitor.
        GUARD = 192, 48;
        /// The `struct stat` of the open descriptor (macOS's 144 bytes is the largest layout).
        STAT = 352, 160;
    }
}

/// Physical slots for the highlight frame.
pub mod highlight {
    layout! {
        FRAME = 320;
        /// The builtin (`KIND_SOURCE` ...).
        KIND = 8, 8;
        /// `highlight_string()`'s source pointer, or the name record of the file builtins.
        ARG_A = 16, 8;
        /// `highlight_string()`'s source length.
        ARG_B = 24, 8;
        FLAGS = 32, 8;
        /// The startup `include_path`: pointer and length.
        INC = 40, 8;
        INC_LEN = 48, 8;
        /// The bytes the scanner reads: pointer and length.
        SOURCE = 56, 8;
        SOURCE_LEN = 64, 8;
        /// The owned file bytes, or zero.
        BUFFER = 72, 8;
        /// The scan, or zero, and its words and counts.
        SCAN = 80, 8;
        WORDS = 88, 8;
        TOKENS = 96, 8;
        WARNINGS = 104, 8;
        /// The token being written and the next warning to raise.
        TOKEN = 112, 8;
        WARNING = 120, 8;
        /// The colour of the open span (`KIND_HTML` when none is open).
        LAST = 128, 8;
        /// The internal output level this call started, or zero.
        LEVEL = 136, 8;
        /// The `error_reporting` mask `highlight_string()` set aside, and whether it did.
        REPORTING = 144, 8;
        SWAPPED = 152, 8;
        /// The `ValueError` an open failure leaves pending (`PENDING_*`).
        PENDING = 160, 8;
        /// The colour the current token needs.
        NEXT = 168, 8;
        /// The end of the current token: warnings before it are raised first.
        END = 176, 8;
        /// The warning being raised.
        WARN_AT = 184, 8;
        /// The returned text, or bytes on their way to the parent output level.
        RESULT = 192, 8;
        RESULT_LEN = 200, 8;
        /// Whether the strip's last write was a space.
        PREV_SPACE = 208, 8;
        /// Whether this call's body counts in `_ob_hold`: an output callback's exception is held
        /// then, and discarded when the body ends, as `zend_highlight()` and `zend_strip()` do.
        HOLD = 216, 8;
        /// The caller record the include reader names in its diagnostics.
        CALLER = 232, 16;
        /// The include reader's out record: the buffer and its byte count.
        OUT = 248, 16;
        /// The cleanup record: the previous activation, the callback, its data (this frame's
        /// pointer), two unused words and the GC owner visitor.
        GUARD = 296, 48;
        /// The word the scanner fills with the byte count of a refused `memory_limit` charge; beyond
        /// the single-instruction slot range, so it is reached through its address.
        REFUSED = 304, 8;
    }
}

/// Physical slots for the tag frame.
pub mod tag {
    layout! {
        TAG_FRAME = 128;
        TAG_KIND = 8, 8;
        TAG_INDEX = 16, 8;
        /// The heap block being written, or zero; the cleanup callback frees it.
        TAG_BLOCK = 24, 8;
        TAG_LENGTH = 32, 8;
        TAG_TEXT = 40, 8;
        TAG_TEXT_LEN = 48, 8;
        TAG_GUARD = 112, 48;
    }
}

#[cfg(test)]
mod tests {
    use super::valid;

    /// A valid start offset alone cannot validate a multiword slot.
    #[test]
    fn reader_frames_reject_overlap_misalignment_and_linkage_writes() {
        assert!(valid(48, &[(8, 8), (32, 24)]));
        for slots in [[(8, 8), (8, 8)], [(16, 8), (24, 16)], [(8, 8), (23, 8)],
                      [(8, 8), (40, 8)], [(8, 8), (16, 0)]] {
            assert!(!valid(48, &slots));
        }
        assert!(!valid(40, &[(8, 8)]));
    }
}
