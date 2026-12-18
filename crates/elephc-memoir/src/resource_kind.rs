//! Purpose:
//! Defines the resource-subtype word stored in boxed runtime resources.
//!
//! Called from:
//! - Memoir resource retirement and deep cleanup.
//! - Compiler resource producers, inventory, display and eval adapters.
//!
//! Key details:
//! - Numeric identities select native destructors and PHP resource-type reporting.
//! - The type is shared by codegen and runtime consumers without importing compiler semantics.

use core::fmt;

/// One physical resource subtype stored in a boxed resource's high payload word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct ResourceKind(u8);

impl ResourceKind {
    /// Generic resource with no native destructor.
    pub const GENERIC: Self = Self(0);
    /// Native stream descriptor.
    pub const STREAM: Self = Self(1);
    /// Incremental crypto hash context.
    pub const HASH_CONTEXT: Self = Self(2);
    /// `popen()` pipe handle.
    pub const POPEN: Self = Self(3);
    /// Open directory handle.
    pub const DIRECTORY: Self = Self(4);
    /// Eval-owned inert object handle with no PHP resource id or destructor.
    pub const EVAL_INERT: Self = Self(5);
    /// libcurl easy handle.
    pub const CURL_EASY: Self = Self(6);
    /// libcurl multi handle.
    pub const CURL_MULTI: Self = Self(7);
    /// libcurl share handle.
    pub const CURL_SHARE: Self = Self(8);
    /// User stream-filter resource.
    pub const STREAM_FILTER: Self = Self(9);
    /// Implicit stream-context resource.
    pub const STREAM_CONTEXT: Self = Self(10);
    /// First legacy PgSql resource subtype backed by a refcounted object.
    pub const PGSQL_OBJECT_FIRST: Self = Self(11);
    /// Last legacy PgSql resource subtype backed by a refcounted object.
    pub const PGSQL_OBJECT_LAST: Self = Self(14);
    /// Process handle owned by the proc bridge.
    pub const PROCESS: Self = Self(15);

    /// Returns the compact stored identity.
    pub const fn raw(self) -> u8 { self.0 }

    /// Returns the identity widened for emitted integer operands.
    pub const fn abi_i64(self) -> i64 { self.0 as i64 }
}

#[cfg(feature = "codegen")]
/// Compares an unsigned subtype against the contiguous range of object-backed PgSql resources.
///
/// The comparison modifies the scratch register when it is also the source.
pub fn emit_compare_pgsql_object_range(
    emitter: &mut impl crate::Emitter, scratch: &str, subtype: &str,
) {
    let first = ResourceKind::PGSQL_OBJECT_FIRST;
    let width = ResourceKind::PGSQL_OBJECT_LAST.raw() - first.raw();
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!("sub {scratch}, {subtype}, #{first}")); // translate the range to start at zero
            emitter.instruction(&format!("cmp {scratch}, #{width}"));           // compare the unsigned distance from the first legacy subtype
        }
        crate::Arch::X86_64 => {
            if scratch == subtype {
                emitter.instruction(&format!("sub {scratch}, {first}"));        // translate the range to start at zero
            } else {
                emitter.instruction(&format!("lea {scratch}, [{subtype} - {first}]")); // translate the range without modifying the source subtype
            }
            emitter.instruction(&format!("cmp {scratch}, {width}"));            // compare the unsigned distance from the first legacy subtype
        }
    }
}

impl fmt::Display for ResourceKind {
    /// Formats the ABI identity as a decimal assembly operand.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.0, f) }
}

#[cfg(feature = "codegen")]
/// Loads one resource-kind identity into a target integer register.
pub fn emit_load_resource_kind(
    emitter: &mut impl crate::Emitter,
    destination: &str,
    kind: ResourceKind,
) {
    emitter.emit_load_int_immediate(destination, kind.abi_i64());
}

#[cfg(feature = "codegen")]
/// Compares a target integer register with one resource-kind identity.
pub fn emit_compare_resource_kind(
    emitter: &mut impl crate::Emitter,
    register: &str,
    kind: ResourceKind,
) {
    match emitter.arch() {
        crate::Arch::AArch64 => emitter.instruction(&format!("cmp {register}, #{kind}")), // compare the stored subtype
        crate::Arch::X86_64 => emitter.instruction(&format!("cmp {register}, {kind}")), // compare the stored subtype
    }
}

#[cfg(test)]
mod tests {
    use super::ResourceKind;

    /// Keeps destructor-routing and introspection identities stable.
    #[test]
    fn resource_kinds_keep_their_abi_identities() {
        assert_eq!(ResourceKind::GENERIC.raw(), 0);
        assert_eq!(ResourceKind::HASH_CONTEXT.raw(), 2);
        assert_eq!(ResourceKind::CURL_SHARE.raw(), 8);
        assert_eq!(ResourceKind::STREAM_CONTEXT.raw(), 10);
        assert_eq!(ResourceKind::PROCESS.raw(), 15);
    }
}
