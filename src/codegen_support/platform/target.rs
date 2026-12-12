//! Purpose:
//! Defines target triples, architecture/platform enums, and derived codegen properties.
//! Maps user-facing target choices to assembly, object, and linker conventions.
//!
//! Called from:
//! - `crate::codegen_support::platform` and pipeline target selection
//!
//! Key details:
//! - Architecture and platform decisions here gate every downstream ABI helper.

use super::linux_transform::{map_syscall, needs_at_fdcwd, transform_for_linux};
use super::toolchain::host_has_native_aarch64_toolchain;

/// Target platform for code generation.
///
/// elephc emits target-specific assembly for the supported platform/architecture
/// pairs while keeping OS concerns separate from ISA concerns. Platform controls
/// syscall convention, relocation syntax, symbol naming, and struct layouts;
/// architecture controls registers, calling convention, and runtime slices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOS,
    Linux,
    Windows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Target architecture.
pub enum Arch {
    AArch64,
    X86_64,
}

/// Deployment floor recorded for iOS builds.
///
/// One constant on purpose: the assembler stamps it into each object's
/// `LC_BUILD_VERSION` and the linker stamps it into the image's
/// `-platform_version`. If those disagree the link fails, so they must read the
/// same value. iOS SDK versions run far ahead of any sensible floor, which is
/// why this is not derived from the SDK the way macOS derives its own.
pub const APPLE_IOS_MIN_OS: &str = "13.0";

/// Which Apple platform a Darwin target is built for.
///
/// iOS is deliberately *not* a `Platform`. Every syscall number, struct offset,
/// errno, open flag and Mach-O convention is identical between macOS and iOS on
/// arm64 — they share XNU — so a fourth `Platform` would grow ~181 match arms
/// across 54 files that all return the value macOS already returns. What
/// genuinely differs is narrow: which SDK `xcrun` resolves, which
/// `-platform_version` ld64 records, which compiler triple native dependencies
/// validate against, and which builtins the sandbox forbids.
///
/// Meaningful only when `Target::platform` is `Platform::MacOS`; other platforms
/// carry `MacOS` here and ignore it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppleVariant {
    MacOS,
    IOS,
    IOSSimulator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Target representation.
pub struct Target {
    pub platform: Platform,
    pub arch: Arch,
    /// Apple platform selector; see [`AppleVariant`]. Ignored off Darwin.
    pub apple_variant: AppleVariant,
}

impl Platform {
    /// Returns whether this platform follows the System V x86_64 calling convention.
    ///
    /// Darwin and Linux do; Win64 does not — it passes the first four integer
    /// arguments in rcx/rdx/r8/r9, reserves 32 bytes of shadow space, and makes
    /// rdi/rsi caller-saved, which no shim built for SysV may assume.
    pub fn uses_sysv_abi(self) -> bool {
        match self {
            Platform::MacOS | Platform::Linux => true,
            Platform::Windows => false,
        }
    }

    /// Detects the host operating system from the Rust compile-time target OS.
    ///
    /// Returns `Platform::MacOS` when compiling on macOS, otherwise `Platform::Linux`.
    pub fn detect_host() -> Self {
        if cfg!(target_os = "macos") {
            Platform::MacOS
        } else if cfg!(target_os = "windows") {
            Platform::Windows
        } else {
            Platform::Linux
        }
    }

    /// Returns the assembler-local label prefix for this platform.
    ///
    /// Labels starting with it are assembler-temporary: they never enter the object's
    /// symbol table, so profilers symbolicate frames from the enclosing function (DWARF or
    /// the function's own symbol) instead of whichever intra-function label sits closest,
    /// and the linker's dead-strip atom model never sees them.
    pub fn local_label_prefix(&self) -> &'static str {
        match self {
            Platform::MacOS => "L",
            Platform::Linux | Platform::Windows => ".L",
        }
    }

    /// Returns the PHP-compatible OS name string for this platform.
    ///
    /// macOS reports `"Darwin"` and Linux reports `"Linux"`, matching PHP's `PHP_OS` constant.
    pub fn php_os_name(&self) -> &'static str {
        match self {
            Platform::MacOS => "Darwin",
            Platform::Linux => "Linux",
            Platform::Windows => "WINNT",
        }
    }

    /// Returns the PHP-compatible operating-system family name.
    pub fn php_os_family_name(&self) -> &'static str {
        match self {
            Platform::MacOS => "Darwin",
            Platform::Linux => "Linux",
            Platform::Windows => "Windows",
        }
    }

    /// Returns the `O_WRONLY | O_CREAT | O_TRUNC` flag combination for `open()`.
    ///
    /// These flags open a file for writing, creating it if it does not exist,
    /// and truncating it to zero length if it does. Platform values differ in
    /// the high bits used for mode flags.
    pub fn o_wronly_creat_trunc(&self) -> u32 {
        match self {
            Platform::MacOS => 0x601,
            Platform::Linux => 0x241,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// `O_CLOEXEC` open flag bit — the value differs between macOS and Linux.
    ///
    /// php-src's plain-files wrapper sets it for an `fopen()` mode carrying an `e`
    /// (`ext/standard/plain_wrapper.c`), which is the only way PHP code can ask for a descriptor
    /// that does NOT survive `exec`. Nothing inside the process can observe the bit — it changes
    /// only what a child sees — so the flag is pinned by asserting on the emitted assembly.
    pub fn o_cloexec(&self) -> u32 {
        match self {
            Platform::MacOS => 0x0100_0000,
            Platform::Linux => 0x0008_0000,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// `ioctl` request that reads terminal attributes — `TIOCGETA` on macOS,
    /// `TCGETS` on Linux. `stream_isatty()` issues it to detect a terminal.
    pub fn tty_get_request(&self) -> u32 {
        match self {
            Platform::MacOS => 0x4048_7413,
            Platform::Linux => 0x5401,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// `O_NONBLOCK` open/`fcntl` flag bit — the value differs between macOS
    /// and Linux. `stream_set_blocking()` toggles it through `fcntl`.
    pub fn o_nonblock(&self) -> u32 {
        match self {
            Platform::MacOS => 0x0004,
            Platform::Linux => 0x0800,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// `SOL_SOCKET` level for `setsockopt` — the value differs between macOS
    /// and Linux. `stream_set_timeout()` uses it to set a socket option.
    pub fn sol_socket(&self) -> u32 {
        match self {
            Platform::MacOS => 0xffff,
            Platform::Linux => 1,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// `SO_RCVTIMEO` receive-timeout `setsockopt` option name — the value
    /// differs between macOS and Linux. `stream_set_timeout()` sets it.
    pub fn so_rcvtimeo(&self) -> u32 {
        match self {
            Platform::MacOS => 0x1006,
            Platform::Linux => 20,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// `IPPROTO_TCP` setsockopt level for TCP_NODELAY. Same value (6) on both
    /// macOS and Linux — kept here so socket option emitters never name the
    /// protocol number directly.
    pub fn ipproto_tcp(&self) -> u32 {
        6
    }

    /// `TCP_NODELAY` setsockopt option name. Same value (1) on both macOS and
    /// Linux.
    pub fn tcp_nodelay(&self) -> u32 {
        1
    }

    /// `SO_REUSEPORT` setsockopt option name. Differs between BSD (macOS) and
    /// Linux: macOS uses 0x0200, Linux uses 15.
    pub fn so_reuseport(&self) -> u32 {
        match self {
            Platform::MacOS => 0x0200,
            Platform::Linux => 15,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// `SO_REUSEADDR` setsockopt option name. Differs between BSD (macOS) and
    /// Linux: macOS uses 0x0004, Linux uses 2. php-src sets this on every socket
    /// it binds, so a server that restarts can rebind a port still in TIME_WAIT.
    pub fn so_reuseaddr(&self) -> u32 {
        match self {
            Platform::MacOS => 0x0004,
            Platform::Linux => 2,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// `SO_BROADCAST` setsockopt option name. Differs between BSD (macOS) and
    /// Linux: macOS uses 0x0020, Linux uses 6. Enables sending to broadcast
    /// addresses on a UDP socket.
    pub fn so_broadcast(&self) -> u32 {
        match self {
            Platform::MacOS => 0x0020,
            Platform::Linux => 6,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// `IPPROTO_IPV6` setsockopt level for IPV6_V6ONLY. Same value (41) on
    /// both macOS and Linux. Consumed by the IPv6 server/client option emitter.
    #[allow(dead_code)]
    pub fn ipproto_ipv6(&self) -> u32 {
        41
    }

    /// `IPV6_V6ONLY` setsockopt option name. macOS = 27, Linux = 26. Consumed
    /// by the IPv6 server/client option emitter.
    #[allow(dead_code)]
    pub fn ipv6_v6only(&self) -> u32 {
        match self {
            Platform::MacOS => 27,
            Platform::Linux => 26,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// `AF_INET6` family value — 30 on macOS (BSD), 10 on Linux. Passed to
    /// `socket()` for IPv6 sockets and stored as the family byte in
    /// `sockaddr_in6` before `bind()` / `connect()`.
    pub fn af_inet6(&self) -> i64 {
        match self {
            Platform::MacOS => 30,
            Platform::Linux => 10,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Byte offset of `ai_addr` inside `struct addrinfo`. macOS / BSD orders
    /// the fields as `..., ai_canonname (ptr), ai_addr (ptr), ai_next (ptr)`
    /// — putting `ai_addr` at offset 32. Linux (glibc) swaps the canonname
    /// and addr fields, so `ai_addr` lives at offset 24. The earlier fields
    /// (ai_flags/family/socktype/protocol/addrlen + pad) are identical at
    /// 24 bytes total on both LP64 platforms.
    pub fn addrinfo_addr_offset(&self) -> i64 {
        match self {
            Platform::MacOS => 32,
            Platform::Linux => 24,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the `O_WRONLY | O_CREAT` flag combination for `open()`.
    ///
    /// Opens an existing file for writing or creates a new file; does not truncate.
    pub fn o_wronly_creat(&self) -> u32 {
        match self {
            Platform::MacOS => 0x201,
            Platform::Linux => 0x41,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the `O_WRONLY | O_CREAT | O_EXCL` flag combination for `open()`.
    ///
    /// Creates a new file for writing and fails when one already exists, which is what PHP's
    /// `x` fopen mode asks for.
    pub fn o_wronly_creat_excl(&self) -> u32 {
        match self {
            Platform::MacOS => 0xA01,
            Platform::Linux => 0xC1,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the bare `O_APPEND` descriptor flag.
    ///
    /// Used to turn an already-open descriptor into an appending one through `fcntl(F_SETFL)`,
    /// which is how a `php://memory` or `php://temp` stream opened with an `a` mode gets php's
    /// "every write goes to the end" behaviour from the same code path a real file uses.
    pub fn o_append(&self) -> u32 {
        match self {
            Platform::MacOS => 0x0008,
            Platform::Linux => 0x0400,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the `O_WRONLY | O_CREAT | O_APPEND` flag combination for `open()`.
    ///
    /// Opens or creates a file for writing, with all writes appended to the end.
    pub fn o_wronly_creat_append(&self) -> u32 {
        match self {
            Platform::MacOS => 0x209,
            Platform::Linux => 0x441,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Emits a conditional branch instruction that jumps to `label` on syscall success.
    ///
    /// macOS uses `b.cc` (conditional continue) and Linux uses `b.ge` (greater-than-or-equal),
    /// since Linux syscalls return 0 or positive on success, negative on error.
    pub fn branch_on_syscall_success(&self, label: &str) -> String {
        match self {
            Platform::MacOS => format!("b.cc {}", label),
            Platform::Linux => format!("b.ge {}", label),
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns `true` if the platform requires a `cmp` instruction before an error branch.
    ///
    /// Linux syscall results need a comparison against zero before branching on error,
    /// whereas macOS uses the condition flags set directly by `svc`.
    pub fn needs_cmp_before_error_branch(&self) -> bool {
        matches!(self, Platform::Linux)
    }

    /// Returns the platform errno value for `EAGAIN`/`EWOULDBLOCK`.
    ///
    /// Non-blocking stream reads use this to distinguish a transient would-block
    /// result from EOF or a permanent read failure.
    pub fn would_block_errno(&self) -> u32 {
        match self {
            Platform::MacOS => 35,
            Platform::Linux => 11,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the size of `struct stat` for this platform and ARCH in bytes.
    ///
    /// Used when allocating the stat buffer passed to `stat()`/`fstat()`. Linux does not have one
    /// layout: the x86_64 struct is 144 bytes where the aarch64 one is 128, because x86_64 widens
    /// `st_nlink` to 8 bytes and adds a `__pad0`. Reserving the smaller size on x86_64 lets the
    /// call write 16 bytes PAST the buffer, over whatever the frame put below it.
    pub fn stat_buf_size(&self, arch: Arch) -> usize {
        match (self, arch) {
            (Platform::MacOS, _) => 144,
            (Platform::Linux, Arch::X86_64) => 144,
            (Platform::Linux, Arch::AArch64) => 128,
            (Platform::Windows, _) => {
                panic!("Windows target is not yet supported (see issue #379)")
            }
        }
    }

    /// Returns the byte offset of `st_mode` within `struct stat`.
    ///
    /// x86_64 Linux puts an 8-byte `st_nlink` before it and lands `st_mode` at 24; aarch64 Linux
    /// puts `st_mode` first, at 16. Reading 16 on x86_64 reads `st_nlink`, which is 1 for an
    /// ordinary file and so never matched `S_IFDIR`.
    pub fn stat_mode_offset(&self, arch: Arch) -> usize {
        match (self, arch) {
            (Platform::MacOS, _) => 4,
            (Platform::Linux, Arch::X86_64) => 24,
            (Platform::Linux, Arch::AArch64) => 16,
            (Platform::Windows, _) => {
                panic!("Windows target is not yet supported (see issue #379)")
            }
        }
    }

    /// Returns the ARM64 load instruction to read `st_mode` from a stat buffer.
    ///
    /// macOS uses `ldrh` (unsigned halfword) since `st_mode` is 16 bits;
    /// Linux uses `ldr` (word) since `st_mode` is 32 bits.
    pub fn stat_mode_load_instr(&self, dest: &str, base: &str, offset: usize) -> String {
        match self {
            Platform::MacOS => format!("ldrh {}, [{}, #{}]", dest, base, offset),
            Platform::Linux => format!("ldr {}, [{}, #{}]", dest, base, offset),
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the byte offset of `st_size` within `struct stat`.
    pub fn stat_size_offset(&self) -> usize {
        match self {
            Platform::MacOS => 96,
            Platform::Linux => 48,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Byte size of the platform `struct statfs` buffer that `statfs` fills in.
    pub fn statfs_buf_size(&self) -> usize {
        match self {
            Platform::MacOS => 2168,
            Platform::Linux => 128,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Offset of the `f_bsize` (fundamental block size) field in `struct statfs`.
    pub fn statfs_bsize_offset(&self) -> usize {
        match self {
            Platform::MacOS => 0,
            Platform::Linux => 8,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Offset of the `f_blocks` (total block count) field in `struct statfs`.
    pub fn statfs_blocks_offset(&self) -> usize {
        match self {
            Platform::MacOS => 8,
            Platform::Linux => 16,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Offset of the `f_bavail` (available block count) field in `struct statfs`.
    pub fn statfs_bavail_offset(&self) -> usize {
        match self {
            Platform::MacOS => 24,
            Platform::Linux => 32,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the byte offset of `st_mtime` within `struct stat`.
    pub fn stat_mtime_offset(&self) -> usize {
        match self {
            Platform::MacOS => 48,
            Platform::Linux => 88,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the byte offset of `st_atime` within `struct stat`.
    pub fn stat_atime_offset(&self) -> usize {
        match self {
            Platform::MacOS => 32,
            Platform::Linux => 72,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the byte offset of `st_ctime` within `struct stat`.
    pub fn stat_ctime_offset(&self) -> usize {
        match self {
            Platform::MacOS => 64,
            Platform::Linux => 104,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the byte offset of `st_ino` within `struct stat`.
    pub fn stat_ino_offset(&self) -> usize {
        match self {
            Platform::MacOS => 8,
            Platform::Linux => 8,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the byte offset of `st_uid` within `struct stat`.
    pub fn stat_uid_offset(&self, arch: Arch) -> usize {
        match (self, arch) {
            (Platform::MacOS, _) => 16,
            (Platform::Linux, Arch::X86_64) => 28,
            (Platform::Linux, Arch::AArch64) => 24,
            (Platform::Windows, _) => {
                panic!("Windows target is not yet supported (see issue #379)")
            }
        }
    }

    /// Returns the byte offset of `st_gid` within `struct stat`.
    pub fn stat_gid_offset(&self, arch: Arch) -> usize {
        match (self, arch) {
            (Platform::MacOS, _) => 20,
            (Platform::Linux, Arch::X86_64) => 32,
            (Platform::Linux, Arch::AArch64) => 28,
            (Platform::Windows, _) => {
                panic!("Windows target is not yet supported (see issue #379)")
            }
        }
    }

    /// Returns the byte offset of `st_dev` within `struct stat`.
    ///
    /// Darwin stores `st_dev` as a signed 32-bit `int32_t`; Linux uses `__dev_t` (64-bit).
    /// Both platforms place `st_dev` at offset 0.
    pub fn stat_dev_offset(&self) -> usize {
        match self {
            Platform::MacOS => 0,
            Platform::Linux => 0,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Whether this platform's `st_dev` occupies only the low 32 bits of its slot.
    ///
    /// Darwin's `dev_t` is `int32_t`; Linux's is 64 bits. A comparison that reads eight bytes on
    /// Darwin reads `st_mode` and `st_nlink` along with it.
    pub fn stat_dev_is_narrow(&self) -> bool {
        match self {
            Platform::MacOS => true,
            Platform::Linux => false,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the byte offset of `st_rdev` within `struct stat`.
    pub fn stat_rdev_offset(&self) -> usize {
        match self {
            Platform::MacOS => 24,
            Platform::Linux => 32,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the byte offset of `st_nlink` within `struct stat`.
    pub fn stat_nlink_offset(&self) -> usize {
        match self {
            Platform::MacOS => 6,
            Platform::Linux => 20,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the byte offset of `st_blksize` within `struct stat`.
    pub fn stat_blksize_offset(&self) -> usize {
        match self {
            Platform::MacOS => 112,
            Platform::Linux => 56,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the byte offset of `st_blocks` within `struct stat`.
    pub fn stat_blocks_offset(&self) -> usize {
        match self {
            Platform::MacOS => 104,
            Platform::Linux => 64,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the ARM64 load instruction for `st_dev`, accounting for its width on each platform.
    ///
    /// Darwin stores `st_dev` as a signed 32-bit field loaded with `ldrsw` (sign-extending word);
    /// Linux stores it as a 64-bit value loaded with `ldr` (zero-extending word).
    pub fn stat_dev_load_instr(&self, dest_x: &str, base: &str, offset: usize) -> String {
        match self {
            Platform::MacOS => format!("ldrsw {}, [{}, #{}]", dest_x, base, offset),
            Platform::Linux => format!("ldr {}, [{}, #{}]", dest_x, base, offset),
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the ARM64 load instruction for `st_rdev`, accounting for its width on each platform.
    ///
    /// Same semantics as `stat_dev_load_instr`: Darwin uses `ldrsw`, Linux uses `ldr`.
    pub fn stat_rdev_load_instr(&self, dest_x: &str, base: &str, offset: usize) -> String {
        match self {
            Platform::MacOS => format!("ldrsw {}, [{}, #{}]", dest_x, base, offset),
            Platform::Linux => format!("ldr {}, [{}, #{}]", dest_x, base, offset),
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the ARM64 load instruction for `st_nlink`, accounting for its width on each platform.
    ///
    /// Darwin packs `st_nlink` into 16 bits (loaded with `ldrh`); Linux uses 32 bits (loaded with `ldr`).
    pub fn stat_nlink_load_instr(&self, dest_w: &str, base: &str, offset: usize) -> String {
        match self {
            Platform::MacOS => format!("ldrh {}, [{}, #{}]", dest_w, base, offset),
            Platform::Linux => format!("ldr {}, [{}, #{}]", dest_w, base, offset),
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the platform-native value of `AT_FDCWD` for `*at()` syscalls.
    ///
    /// macOS uses `-2` and Linux uses `-100`. The libc `*at()` family functions
    /// consume this platform-native value directly.
    pub fn at_fdcwd(&self) -> i64 {
        match self {
            Platform::MacOS => -2,
            Platform::Linux => -100,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the `tv_nsec` value used to set file access/modify times to "now".
    ///
    /// macOS uses `-1` which preserves the existing timestamp; Linux uses `0x3FFF_FFFF`
    /// as a sentinel meaning "current time".
    pub fn utime_now_nsec(&self) -> i64 {
        match self {
            Platform::MacOS => -1,
            Platform::Linux => 0x3FFF_FFFF,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the byte offset of `d_name` within `struct dirent`.
    pub fn dirent_name_offset(&self) -> usize {
        match self {
            Platform::MacOS => 21,
            Platform::Linux => 19,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the byte offset of `gl_pathv` within `struct glob`.
    pub fn glob_pathv_offset(&self) -> usize {
        match self {
            Platform::MacOS => 32,
            Platform::Linux => 8,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the host libc's `glob()` flag bits, which are NOT php's.
    ///
    /// php 8.5 ships its own glob implementation, so `GLOB_ERR` and friends carry php's numbering
    /// on every platform. `__rt_glob` calls the system `glob()`, so each php bit has to be
    /// translated to the bit the local libc gives that meaning. The two differ almost everywhere:
    /// php's `GLOB_NOESCAPE` is 4096, which macOS's glob.h defines as `GLOB_LIMIT`, and glibc
    /// agrees with php on `GLOB_NOCHECK` alone.
    ///
    /// `GLOB_ONLYDIR` is absent on purpose: macOS has no such flag, and glibc documents its own as
    /// a hint that may still return non-directories. php filters, so `__rt_glob` filters.
    pub fn glob_libc_flags(&self) -> GlobLibcFlags {
        match self {
            // /usr/include/glob.h in the macOS SDK.
            Platform::MacOS => GlobLibcFlags {
                err: 0x0004,
                mark: 0x0008,
                nocheck: 0x0010,
                nosort: 0x0020,
                brace: 0x0080,
                noescape: 0x2000,
            },
            // glibc's bits/glob.h, as mirrored by the `libc` crate.
            Platform::Linux => GlobLibcFlags {
                err: 1 << 0,
                mark: 1 << 1,
                nosort: 1 << 2,
                nocheck: 1 << 4,
                noescape: 1 << 6,
                brace: 1 << 10,
            },
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the value of `LC_CTYPE` for `setlocale()`.
    pub fn lc_ctype(&self) -> u32 {
        match self {
            Platform::MacOS => 2,
            Platform::Linux => 0,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the value of `LC_ALL` for `setlocale()`.
    pub fn lc_all(&self) -> u32 {
        match self {
            Platform::MacOS => 0,
            Platform::Linux => 6,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Returns the value of `_SC_ARG_MAX` for `sysconf()`.
    pub fn sc_arg_max(&self) -> u32 {
        match self {
            Platform::MacOS => 1,
            Platform::Linux => 0,
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }
}

/// The host libc's `glob()` flag bits, one field per flag php exposes and libc implements.
///
/// php's `GLOB_ONLYDIR` has no field: no libc bit means what php means by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlobLibcFlags {
    /// libc `GLOB_ERR`.
    pub err: i64,
    /// libc `GLOB_MARK`.
    pub mark: i64,
    /// libc `GLOB_NOCHECK`.
    pub nocheck: i64,
    /// libc `GLOB_NOSORT`.
    pub nosort: i64,
    /// libc `GLOB_BRACE`.
    pub brace: i64,
    /// libc `GLOB_NOESCAPE`.
    pub noescape: i64,
}

impl Arch {
    /// Detects the host architecture from the Rust compile-time target architecture.
    ///
    /// Returns `Arch::AArch64` on ARM64 hosts and `Arch::X86_64` on x86_64 hosts.
    /// Panics if running on an unsupported architecture.
    pub fn detect_host() -> Self {
        if cfg!(target_arch = "aarch64") {
            Arch::AArch64
        } else if cfg!(target_arch = "x86_64") {
            Arch::X86_64
        } else {
            panic!("unsupported host architecture for elephc")
        }
    }
}

impl Target {
    /// Constructs a `Target` from a `Platform` and `Arch`.
    ///
    /// Darwin targets built this way mean macOS; use [`Target::new_apple`] to
    /// select iOS or the iOS Simulator.
    pub const fn new(platform: Platform, arch: Arch) -> Self {
        Self {
            platform,
            arch,
            apple_variant: AppleVariant::MacOS,
        }
    }

    /// Constructs a Darwin `Target` for a specific Apple platform.
    pub const fn new_apple(arch: Arch, apple_variant: AppleVariant) -> Self {
        Self {
            platform: Platform::MacOS,
            arch,
            apple_variant,
        }
    }

    /// Returns the `xcrun --sdk` name for this Darwin target.
    ///
    /// Note that `macosx` is passed explicitly rather than relying on `xcrun`'s
    /// default: the default follows the selected developer directory, which
    /// would silently resolve the wrong SDK once a non-macOS variant is in play.
    pub fn apple_sdk_name(&self) -> &'static str {
        match self.apple_variant {
            AppleVariant::MacOS => "macosx",
            AppleVariant::IOS => "iphoneos",
            AppleVariant::IOSSimulator => "iphonesimulator",
        }
    }

    /// Returns the ld64 `-platform_version` platform token for this target.
    pub fn apple_platform_name(&self) -> &'static str {
        match self.apple_variant {
            AppleVariant::MacOS => "macos",
            AppleVariant::IOS => "ios",
            AppleVariant::IOSSimulator => "ios-simulator",
        }
    }

    /// Returns the `clang -target` triple for a Darwin target.
    ///
    /// Used for assembling, because a Mach-O object records the platform it was
    /// built for and `ld` refuses to link a macOS-tagged object into an iOS
    /// image. `as` has no way to express "iOS", so the triple is what carries it.
    pub fn apple_clang_triple(&self) -> String {
        let arch = self.darwin_arch_name();
        match self.apple_variant {
            AppleVariant::MacOS => format!("{arch}-apple-macos"),
            AppleVariant::IOS => format!("{arch}-apple-ios{APPLE_IOS_MIN_OS}"),
            AppleVariant::IOSSimulator => {
                format!("{arch}-apple-ios{APPLE_IOS_MIN_OS}-simulator")
            }
        }
    }

    /// Returns whether this target's sandbox forbids `fork`, which makes every
    /// process-spawning builtin unusable.
    ///
    /// iOS apps run sandboxed with no ability to spawn a child process at all —
    /// `system`, `popen` and friends exist as symbols in libSystem but always
    /// fail. Compiling a call to one is therefore a mistake worth reporting at
    /// build time rather than shipping as a runtime surprise.
    pub fn forbids_process_spawn(&self) -> bool {
        matches!(
            self.apple_variant,
            AppleVariant::IOS | AppleVariant::IOSSimulator
        )
    }

    /// Returns whether this Darwin target represents iOS device or Simulator.
    pub fn is_ios(&self) -> bool {
        matches!(
            self.apple_variant,
            AppleVariant::IOS | AppleVariant::IOSSimulator
        )
    }

    /// Returns the OS component of the Apple compiler triple, as reported by
    /// `clang -dumpmachine` — `arm64-apple-darwin` versus `arm64-apple-ios`.
    /// Native-dependency toolchain validation compares against this.
    pub fn apple_triple_os(&self) -> &'static str {
        match self.apple_variant {
            AppleVariant::MacOS => "darwin",
            AppleVariant::IOS | AppleVariant::IOSSimulator => "ios",
        }
    }


    /// Detects the host platform and architecture from the Rust compile-time target.
    ///
    /// Combines `Platform::detect_host()` and `Arch::detect_host()` into a single `Target`.
    pub fn detect_host() -> Self {
        Self::new(Platform::detect_host(), Arch::detect_host())
    }

    /// Parses a target string into a `Target`.
    ///
    /// Supported values: `macos-aarch64`, `macos-arm64`, `aarch64-apple-darwin`,
    /// `macos-x86_64`, `x86_64-apple-darwin`, `ios-arm64`, `aarch64-apple-ios`,
    /// `ios-sim-arm64`, `aarch64-apple-ios-simulator`, `linux-aarch64`,
    /// `linux-arm64`, `aarch64-unknown-linux-gnu`, `linux-x86_64`,
    /// `x86_64-unknown-linux-gnu`, `windows-x86_64`.
    /// Returns an error for any unrecognized string.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "macos-aarch64" | "macos-arm64" | "aarch64-apple-darwin" => {
                Ok(Self::new(Platform::MacOS, Arch::AArch64))
            }
            "macos-x86_64" | "x86_64-apple-darwin" => {
                Ok(Self::new(Platform::MacOS, Arch::X86_64))
            }
            "ios-arm64" | "ios-aarch64" | "aarch64-apple-ios" => {
                Ok(Self::new_apple(Arch::AArch64, AppleVariant::IOS))
            }
            "ios-sim-arm64" | "ios-simulator-arm64" | "aarch64-apple-ios-simulator" => {
                Ok(Self::new_apple(Arch::AArch64, AppleVariant::IOSSimulator))
            }
            "ios-x86_64"
            | "x86_64-apple-ios"
            | "ios-sim-x86_64"
            | "x86_64-apple-ios-simulator" => Err(format!(
                "unsupported iOS target '{}'; only arm64 iOS targets are available: ios-arm64, ios-sim-arm64",
                value
            )),
            "linux-aarch64" | "linux-arm64" | "aarch64-unknown-linux-gnu" => {
                Ok(Self::new(Platform::Linux, Arch::AArch64))
            }
            "linux-x86_64" | "x86_64-unknown-linux-gnu" => {
                Ok(Self::new(Platform::Linux, Arch::X86_64))
            }
            "windows-x86_64" | "x86_64-pc-windows-msvc" | "x86_64-pc-windows-gnu" => {
                Ok(Self::new(Platform::Windows, Arch::X86_64))
            }
            _ => Err(format!(
                "unsupported target '{}'; expected one of: macos-aarch64, macos-x86_64, ios-arm64, ios-sim-arm64, linux-aarch64, linux-x86_64, windows-x86_64",
                value
            )),
        }
    }

    /// Returns the canonical string representation of this target.
    ///
    /// The Apple variant is part of the string, not decoration: three persisted
    /// keys are derived from it — the runtime object's cache filename, the
    /// native-dependency `ArtifactReceipt` JSON, and the per-package
    /// `supported_targets` catalog. A macOS and an iOS build sharing a string
    /// would collide on all three and silently reuse each other's artifacts.
    pub fn as_str(&self) -> &'static str {
        match self.platform {
            Platform::MacOS => match (self.apple_variant, self.arch) {
                (AppleVariant::MacOS, Arch::AArch64) => "macos-aarch64",
                (AppleVariant::MacOS, Arch::X86_64) => "macos-x86_64",
                (AppleVariant::IOS, Arch::AArch64) => "ios-arm64",
                (AppleVariant::IOS, Arch::X86_64) => "ios-x86_64",
                (AppleVariant::IOSSimulator, Arch::AArch64) => "ios-sim-arm64",
                (AppleVariant::IOSSimulator, Arch::X86_64) => "ios-sim-x86_64",
            },
            Platform::Linux => match self.arch {
                Arch::AArch64 => "linux-aarch64",
                Arch::X86_64 => "linux-x86_64",
            },
            Platform::Windows => match self.arch {
                Arch::AArch64 => "windows-aarch64",
                Arch::X86_64 => "windows-x86_64",
            },
        }
    }

    /// Returns `true` if this target has a working codegen backend.
    ///
    /// Currently returns `true` for all targets except `macos-x86_64`, which is not yet implemented.
    pub fn supports_current_backend(&self) -> bool {
        matches!(
            (self.platform, self.arch),
            (Platform::MacOS, Arch::AArch64)
                | (Platform::Linux, Arch::AArch64)
                | (Platform::Linux, Arch::X86_64)
        )
    }

    /// Returns the Darwin architecture name used in Mach-O files and `AS`/`LD` flags.
    ///
    /// Returns `"arm64"` for `AArch64` and `"x86_64"` for `X86_64`.
    pub fn darwin_arch_name(&self) -> &'static str {
        match self.arch {
            Arch::AArch64 => "arm64",
            Arch::X86_64 => "x86_64",
        }
    }

    /// Panics with a descriptive message if the target is not AArch64.
    ///
    /// Used to gate AArch64-only codegen paths. The `feature` argument is included
    /// in the assertion message to identify which codegen feature is missing.
    pub fn ensure_aarch64_backend(&self, feature: &str) {
        assert!(
            self.arch == Arch::AArch64,
            "{} is not implemented yet for target {}",
            feature,
            self.as_str()
        );
    }

    /// Applies platform-specific assembly transforms to the input string.
    ///
    /// On macOS, returns the input unchanged. On Linux ARM64, applies the transform
    /// from `super::linux_transform` to convert macOS-style assembly to Linux style.
    #[allow(dead_code)]
    pub fn transform_assembly(&self, asm: &str) -> String {
        match (self.platform, self.arch) {
            (Platform::MacOS, Arch::AArch64) => asm.to_string(),
            (Platform::Linux, Arch::AArch64) => transform_for_linux(asm),
            _ => asm.to_string(),
        }
    }

    /// Returns the line comment prefix used by the assembler for this target.
    ///
    /// macOS ARM64 uses `;`, Linux ARM64 uses `//`, and x86_64 (both platforms) uses `#`.
    pub fn line_comment_prefix(&self) -> &'static str {
        match (self.platform, self.arch) {
            (Platform::MacOS, Arch::AArch64) => ";",
            (Platform::Linux, Arch::AArch64) => "//",
            (Platform::Windows, _) => ";",
            (_, Arch::X86_64) => "#",
        }
    }

    /// Emits Linux ARM64 syscall code for a macOS syscall number.
    ///
    /// Transforms the macOS syscall number to its Linux equivalent using `map_syscall`,
    /// emits `AT_FDCWD` setup for `*at()` family syscalls when required, then loads
    /// the Linux syscall number into `x8` and invokes `svc #0`. Panics if the target
    /// is not ARM64 or if the syscall number is not recognized.
    pub fn emit_linux_syscall(&self, emitter: &mut super::super::emit::Emitter, macos_num: u32) {
        self.ensure_aarch64_backend("linux syscall emission");
        let linux_num = map_syscall(macos_num);

        if needs_at_fdcwd(macos_num) {
            match macos_num {
                128 => {
                    emitter.instruction("mov x3, x1");                          // shift new path to x3
                    emitter.instruction("mov x1, x0");                          // shift old path to x1
                    emitter.instruction("mov x2, #-100");                       // AT_FDCWD for new path dir
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD for old path dir
                }
                338 => {
                    emitter.instruction("mov x2, x1");                          // shift buf to x2
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                    emitter.instruction("mov x3, #0");                          // flags = 0
                }
                340 => {
                    emitter.instruction("mov x2, x1");                          // shift buf to x2
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                    emitter.instruction("mov x3, #0x100");                      // AT_SYMLINK_NOFOLLOW (lstat semantics)
                }
                5 => {
                    emitter.instruction("mov x3, x2");                          // shift mode to x3
                    emitter.instruction("mov x2, x1");                          // shift flags to x2
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                }
                136 => {
                    emitter.instruction("mov x2, x1");                          // shift mode to x2
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                }
                10 => {
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                    emitter.instruction("mov x2, #0");                          // flags = 0
                }
                137 => {
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                    emitter.instruction("mov x2, #0x200");                      // AT_REMOVEDIR
                }
                33 => {
                    emitter.instruction("mov x2, x1");                          // shift mode to x2
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                    emitter.instruction("mov x3, #0");                          // flags = 0
                }
                _ => unreachable!(),
            }
        }

        emitter.instruction(&format!("mov x8, #{}", linux_num));                // load the Linux syscall number into x8
        emitter.instruction("svc #0");                                          // invoke the Linux kernel supervisor call
    }


    /// Returns the platform-mangled extern symbol name.
    ///
    /// macOS prefixes C symbols with `_` (e.g., `"printf"` → `"_printf"`);
    /// Linux returns the name unchanged.
    pub fn extern_symbol(&self, name: &str) -> String {
        match self.platform {
            Platform::MacOS => format!("_{}", name),
            Platform::Linux => name.to_string(),
            Platform::Windows => name.to_string(),
        }
    }

    /// Returns the assembler command used to assemble `.s` files for this target.
    ///
    /// On macOS always uses `as`. On Linux ARM64 uses `as` if a native toolchain
    /// is available, otherwise `aarch64-linux-gnu-as`. On Linux x86_64 uses `as`.
    pub fn assembler_cmd(&self) -> &'static str {
        match (self.platform, self.arch) {
            (Platform::MacOS, Arch::AArch64 | Arch::X86_64) => "as",
            (Platform::Linux, Arch::AArch64) => {
                if host_has_native_aarch64_toolchain() {
                    "as"
                } else {
                    "aarch64-linux-gnu-as"
                }
            }
            (Platform::Linux, Arch::X86_64) => "as",
            (Platform::Windows, _) => "as",
        }
    }

    /// Returns the symbol-stripping command for this target.
    ///
    /// Same cross-toolchain rule as [`Self::assembler_cmd`]: a Linux ARM64 binary produced from a
    /// host without a native toolchain must be stripped by that toolchain's `strip`, because the
    /// host's own `strip` does not read the foreign object format.
    pub fn strip_cmd(&self) -> &'static str {
        match (self.platform, self.arch) {
            (Platform::MacOS, Arch::AArch64 | Arch::X86_64) => "strip",
            (Platform::Linux, Arch::AArch64) => {
                if host_has_native_aarch64_toolchain() {
                    "strip"
                } else {
                    "aarch64-linux-gnu-strip"
                }
            }
            (Platform::Linux, Arch::X86_64) => "strip",
            (Platform::Windows, _) => "strip",
        }
    }

    /// Returns the linker command used to link object files into a final binary for this target.
    ///
    /// On macOS always uses `ld`. On Linux ARM64 uses `gcc` if a native toolchain
    /// is available, otherwise `aarch64-linux-gnu-gcc`. On Linux x86_64 uses `gcc`.
    pub fn linker_cmd(&self) -> &'static str {
        match (self.platform, self.arch) {
            (Platform::MacOS, Arch::AArch64 | Arch::X86_64) => "ld",
            (Platform::Linux, Arch::AArch64) => {
                if host_has_native_aarch64_toolchain() {
                    "gcc"
                } else {
                    "aarch64-linux-gnu-gcc"
                }
            }
            (Platform::Linux, Arch::X86_64) => "gcc",
            (Platform::Windows, _) => "gcc",
        }
    }
}

impl std::fmt::Display for Target {
    /// Formats the target as its canonical string representation.
    ///
    /// Equivalent to calling `as_str()`, returning one of:
    /// `"macos-aarch64"`, `"macos-x86_64"`, `"linux-aarch64"`,
    /// `"linux-x86_64"`, `"ios-arm64"`, `"ios-sim-arm64"`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
