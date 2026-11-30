//! Purpose:
//! Defines the on-target word layout of callable descriptors and their metadata records.
//!
//! Called from:
//! - Compiler data emission, native callable introspection, and callable heap traversal.
//!
//! Key details:
//! - Data writers may use symbolic words. Native readers use the same fields as 64-bit words.

use std::mem::{offset_of, size_of};

use crate::{Arch, Emitter, ValueTag};

/// Physical callable category stored in the first descriptor word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct DescriptorKind(u8);

impl DescriptorKind {
    /// Lexically captured closure.
    pub const CLOSURE: Self = Self(1);
    /// First-class callable syntax.
    pub const FIRST_CLASS: Self = Self(2);
    /// Runtime callback adapter.
    pub const CALLBACK_ADAPTER: Self = Self(3);
    /// String-shaped callable metadata.
    pub const STRING: Self = Self(4);
    /// Array-shaped callable metadata.
    pub const ARRAY: Self = Self(5);
    /// Invokable object receiver.
    pub const OBJECT_INVOKE: Self = Self(6);
    /// Static method target.
    pub const STATIC_METHOD: Self = Self(7);
    /// Instance method target.
    pub const INSTANCE_METHOD: Self = Self(8);
    /// Builtin function target.
    pub const BUILTIN: Self = Self(9);
    /// External native function target.
    pub const EXTERN: Self = Self(10);
    /// User function target.
    pub const FUNCTION: Self = Self(11);

    /// Returns the complete native descriptor word identity.
    pub const fn abi_u64(self) -> u64 { self.0 as u64 }
}

/// Mask selecting [`DescriptorKind`] from a descriptor's first word.
pub const DESCRIPTOR_KIND_MASK: u64 = 0xff;
/// Flag recording that an implicit descriptor represents a PHP string callable.
pub const DESCRIPTOR_ORIGIN_STRING: u64 = 1 << 8;
/// Flag recording that an implicit descriptor represents a PHP array callable.
pub const DESCRIPTOR_ORIGIN_ARRAY: u64 = 1 << 9;

/// Physical representation tag stored in callable parameter and return metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct DescriptorTypeTag(u8);

impl DescriptorTypeTag {
    /// Integer scalar or opaque pointer word.
    pub const INT: Self = Self(ValueTag::INT.raw());
    /// Persistent string pair.
    pub const STRING: Self = Self(ValueTag::STRING.raw());
    /// IEEE-754 floating-point word.
    pub const FLOAT: Self = Self(ValueTag::FLOAT.raw());
    /// Boolean scalar word.
    pub const BOOL: Self = Self(ValueTag::BOOL.raw());
    /// Indexed-array owner.
    pub const INDEXED_ARRAY: Self = Self(ValueTag::INDEXED_ARRAY.raw());
    /// Associative-array owner.
    pub const ASSOC_ARRAY: Self = Self(ValueTag::ASSOC_ARRAY.raw());
    /// Object owner.
    pub const OBJECT: Self = Self(ValueTag::OBJECT.raw());
    /// Boxed dynamic value.
    pub const MIXED: Self = Self(ValueTag::MIXED.raw());
    /// Void or null result.
    pub const NULL: Self = Self(ValueTag::NULL.raw());
    /// Resource handle.
    pub const RESOURCE: Self = Self(ValueTag::RESOURCE.raw());
    /// Callable descriptor owner.
    pub const CALLABLE: Self = Self(ValueTag::CALLABLE.raw());
    /// Raw pointer representation used by callable signatures.
    pub const POINTER: Self = Self(11);
    /// Erased iterable representation used by callable signatures.
    pub const ITERABLE: Self = Self(12);
    /// Buffer handle representation used by callable signatures.
    pub const BUFFER: Self = Self(13);
    /// Packed native value representation used by callable signatures.
    pub const PACKED: Self = Self(14);
    /// Never-returning callable marker.
    pub const NEVER: Self = Self(15);

    /// Returns the native metadata word stored in a callable signature record.
    pub const fn raw(self) -> u64 { self.0 as u64 }
}

/// Physical tag stored beside one serialized callable default value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct DefaultValueKind(u8);

impl DefaultValueKind {
    /// No default is declared for this parameter.
    pub const NONE: Self = Self(0);
    /// One signed integer word.
    pub const INT: Self = Self(1);
    /// Static string pointer and byte-count words.
    pub const STRING: Self = Self(2);
    /// IEEE-754 floating-point bits.
    pub const FLOAT: Self = Self(3);
    /// One boolean word.
    pub const BOOL: Self = Self(4);
    /// PHP null with no payload words.
    pub const NULL: Self = Self(5);
    /// An empty indexed array with no payload words.
    pub const EMPTY_ARRAY: Self = Self(6);
    /// A default that requires compiler-side semantic reconstruction.
    pub const COMPLEX: Self = Self(255);

    /// Returns the native word written into the callable default table.
    pub const fn raw(self) -> u64 { self.0 as u64 }
}

#[cfg(test)]
mod descriptor_kind_tests {
    use super::{
        DESCRIPTOR_KIND_MASK, DESCRIPTOR_ORIGIN_ARRAY, DESCRIPTOR_ORIGIN_STRING, DescriptorKind,
    };

    /// Descriptor categories and adjacent origin flags retain their shared native ABI identities.
    #[test]
    fn descriptor_kinds_keep_their_abi_identities() {
        assert_eq!(DescriptorKind::CLOSURE.abi_u64(), 1);
        assert_eq!(DescriptorKind::OBJECT_INVOKE.abi_u64(), 6);
        assert_eq!(DescriptorKind::FUNCTION.abi_u64(), 11);
        assert_eq!(DESCRIPTOR_KIND_MASK, 0xff);
        assert_eq!(DESCRIPTOR_ORIGIN_STRING, 1 << 8);
        assert_eq!(DESCRIPTOR_ORIGIN_ARRAY, 1 << 9);
    }
}

/// Named word fields of the native header record.
#[repr(C)]
pub struct DescriptorHeader<T> {
    /// Callable dispatch shape.
    pub kind: T,
    /// Native entry symbol.
    pub entry: T,
    /// Display-name pointer.
    pub name: T,
    /// Display-name byte count.
    pub name_len: T,
    /// Signature record pointer.
    pub signature: T,
    /// Capture and hidden-argument metadata pointer.
    pub environment: T,
    /// Invocation metadata pointer.
    pub invocation: T,
    /// Uniform boxed invocation entry.
    pub invoker: T,
}

impl<T> DescriptorHeader<T> {
    /// Emits the fields in their native word order.
    pub fn into_words(self) -> [T; 8] {
        [
            self.kind, self.entry, self.name, self.name_len,
            self.signature, self.environment, self.invocation, self.invoker,
        ]
    }
}

/// Named word fields of the native signature record.
#[repr(C)]
pub struct DescriptorSignature<T> {
    /// Number of visible source parameters.
    pub param_count: T,
    /// Number of required parameters.
    pub required_count: T,
    /// Number of regular parameters.
    pub regular_count: T,
    /// Source variadic index or its sentinel.
    pub variadic_index: T,
    /// Return representation tag.
    pub return_tag: T,
    /// Return register count.
    pub return_words: T,
    /// Return declaration flags.
    pub return_flags: T,
    /// Parameter name table pointer.
    pub param_names: T,
    /// Parameter representation table pointer.
    pub param_types: T,
    /// Default-value table pointer.
    pub defaults: T,
    /// By-reference flag table pointer.
    pub ref_flags: T,
    /// Parameter declaration flags pointer.
    pub declared_flags: T,
}

impl<T> DescriptorSignature<T> {
    /// Emits the fields in their native word order.
    pub fn into_words(self) -> [T; 12] {
        [
            self.param_count, self.required_count, self.regular_count, self.variadic_index,
            self.return_tag, self.return_words, self.return_flags, self.param_names,
            self.param_types, self.defaults, self.ref_flags, self.declared_flags,
        ]
    }
}

/// Named word fields of the native environment record.
#[repr(C)]
pub struct DescriptorEnvironment<T> {
    /// Number of runtime captures.
    pub capture_count: T,
    /// Number of hidden parameters.
    pub hidden_count: T,
    /// Capture binding metadata table.
    pub captures: T,
    /// Hidden-parameter binding metadata table.
    pub hidden: T,
}

impl<T> DescriptorEnvironment<T> {
    /// Emits the fields in their native word order.
    pub fn into_words(self) -> [T; 4] {
        [
            self.capture_count, self.hidden_count, self.captures, self.hidden,
        ]
    }
}

/// Named word fields of the native binding record.
#[repr(C)]
pub struct DescriptorBinding<T> {
    /// Binding name pointer.
    pub name: T,
    /// Binding name byte count.
    pub name_len: T,
    /// Storage representation tag.
    pub tag: T,
    /// Whether the binding owns a reference cell.
    pub by_ref: T,
}

/// One native callable-name selector row.
#[repr(C)]
pub struct NameSelectorRow<T> {
    /// Callable name pointer.
    pub name: T,
    /// Callable name byte count.
    pub name_len: T,
    /// Callable descriptor pointer.
    pub descriptor: T,
}

impl<T> NameSelectorRow<T> {
    /// Returns the native words in their physical row order.
    pub fn into_words(self) -> [T; 3] {
        [self.name, self.name_len, self.descriptor]
    }
}

/// One native receiver-bound callable selector row.
#[repr(C)]
pub struct InstanceSelectorRow<T> {
    /// Exact runtime receiver class identifier.
    pub class_id: T,
    /// Method name pointer.
    pub method_name: T,
    /// Method name byte count.
    pub method_name_len: T,
    /// Callable descriptor template pointer.
    pub template: T,
}

/// One public instance-method name row used for runtime callable lookup.
#[repr(C)]
pub struct MethodNameRow<T> {
    /// Method name pointer.
    pub name: T,
    /// Method name byte count.
    pub name_len: T,
}

/// One user-function name row used by dynamic `function_exists` lookup.
#[repr(C)]
pub struct FunctionNameRow<T> {
    /// Function name pointer.
    pub name: T,
    /// Function name byte count.
    pub name_len: T,
    /// Optional include-variant active-symbol address.
    pub active_symbol: T,
}

impl<T> FunctionNameRow<T> {
    /// Returns the native words in their physical row order.
    pub fn into_words(self) -> [T; 3] {
        [self.name, self.name_len, self.active_symbol]
    }
}

impl<T> MethodNameRow<T> {
    /// Returns the native words in their physical row order.
    pub fn into_words(self) -> [T; 2] {
        [self.name, self.name_len]
    }
}

/// One public static-method name row used for runtime callable lookup.
#[repr(C)]
pub struct StaticMethodNameRow<T> {
    /// Class name pointer.
    pub class_name: T,
    /// Class name byte count.
    pub class_name_len: T,
    /// Static method name pointer.
    pub method_name: T,
    /// Static method name byte count.
    pub method_name_len: T,
}

impl<T> StaticMethodNameRow<T> {
    /// Returns the native words in their physical row order.
    pub fn into_words(self) -> [T; 4] {
        [
            self.class_name,
            self.class_name_len,
            self.method_name,
            self.method_name_len,
        ]
    }
}

impl<T> InstanceSelectorRow<T> {
    /// Returns the native words in their physical row order.
    pub fn into_words(self) -> [T; 4] {
        [
            self.class_id,
            self.method_name,
            self.method_name_len,
            self.template,
        ]
    }
}

impl<T> DescriptorBinding<T> {
    /// Emits the fields in their native word order.
    pub fn into_words(self) -> [T; 4] {
        [
            self.name, self.name_len, self.tag, self.by_ref,
        ]
    }
}

/// Selects one word from a callable descriptor header.
#[derive(Clone, Copy)]
pub enum DescriptorField {
    /// Callable dispatch shape.
    Kind,
    /// Native entry symbol.
    Entry,
    /// Display-name pointer.
    Name,
    /// Display-name byte count.
    NameLength,
    /// Signature record pointer.
    Signature,
    /// Capture and hidden-argument metadata pointer.
    Environment,
    /// Invocation metadata pointer.
    Invocation,
    /// Uniform boxed invocation entry.
    Invoker,
}

impl DescriptorField {
    /// Returns the field displacement inside one native header.
    const fn offset(self) -> usize {
        match self {
            Self::Kind => offset_of!(DescriptorHeader<u64>, kind),
            Self::Entry => offset_of!(DescriptorHeader<u64>, entry),
            Self::Name => offset_of!(DescriptorHeader<u64>, name),
            Self::NameLength => offset_of!(DescriptorHeader<u64>, name_len),
            Self::Signature => offset_of!(DescriptorHeader<u64>, signature),
            Self::Environment => offset_of!(DescriptorHeader<u64>, environment),
            Self::Invocation => offset_of!(DescriptorHeader<u64>, invocation),
            Self::Invoker => offset_of!(DescriptorHeader<u64>, invoker),
        }
    }
}

/// Selects one word from a callable environment record.
#[derive(Clone, Copy)]
pub enum EnvironmentField {
    /// Number of runtime captures.
    CaptureCount,
    /// Number of hidden parameters.
    HiddenCount,
    /// Capture binding metadata table.
    Captures,
    /// Hidden-parameter binding metadata table.
    Hidden,
}

impl EnvironmentField {
    /// Returns the field displacement inside one native environment record.
    const fn offset(self) -> usize {
        match self {
            Self::CaptureCount => offset_of!(DescriptorEnvironment<u64>, capture_count),
            Self::HiddenCount => offset_of!(DescriptorEnvironment<u64>, hidden_count),
            Self::Captures => offset_of!(DescriptorEnvironment<u64>, captures),
            Self::Hidden => offset_of!(DescriptorEnvironment<u64>, hidden),
        }
    }
}

/// Selects one word from a callable binding record.
#[derive(Clone, Copy)]
pub enum BindingField {
    /// Binding name pointer.
    Name,
    /// Binding name byte count.
    NameLength,
    /// Storage representation tag.
    Tag,
    /// Whether the binding owns a reference cell.
    ByRef,
}

impl BindingField {
    /// Returns the field displacement inside one native binding record.
    const fn offset(self) -> usize {
        match self {
            Self::Name => offset_of!(DescriptorBinding<u64>, name),
            Self::NameLength => offset_of!(DescriptorBinding<u64>, name_len),
            Self::Tag => offset_of!(DescriptorBinding<u64>, tag),
            Self::ByRef => offset_of!(DescriptorBinding<u64>, by_ref),
        }
    }
}

/// Physical representation tag stored in callable capture and hidden-binding metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct BindingTag(u64);

impl BindingTag {
    /// Converts one canonical runtime value tag into its callable-binding representation.
    pub const fn from_value(tag: ValueTag) -> Self { Self(tag.raw() as u64) }

    /// Owned string payload.
    pub const STRING: Self = Self::from_value(ValueTag::STRING);
    /// Owned indexed-array payload.
    pub const INDEXED_ARRAY: Self = Self::from_value(ValueTag::INDEXED_ARRAY);
    /// Owned associative-array payload.
    pub const ASSOC_ARRAY: Self = Self::from_value(ValueTag::ASSOC_ARRAY);
    /// Owned object payload.
    pub const OBJECT: Self = Self::from_value(ValueTag::OBJECT);
    /// Owned nested Mixed cell.
    pub const MIXED: Self = Self::from_value(ValueTag::MIXED);
    /// Owned nested callable descriptor.
    pub const CALLABLE: Self = Self::from_value(ValueTag::CALLABLE);
    /// Erased iterable payload selected by compiler type lowering.
    pub const ITERABLE: Self = Self(12);
    /// Inline tagged scalar pair selected by compiler type lowering.
    pub const TAGGED_SCALAR: Self = Self(16);

    /// Binding tags whose low word owns a refcounted heap payload.
    pub const HEAP_OWNING: [Self; 6] = [
        Self::INDEXED_ARRAY,
        Self::ASSOC_ARRAY,
        Self::OBJECT,
        Self::MIXED,
        Self::CALLABLE,
        Self::ITERABLE,
    ];

    /// Returns the native metadata word stored in a callable binding record.
    pub const fn raw(self) -> u64 { self.0 }
}

/// Selects one word from a callable-name selector row.
#[derive(Clone, Copy)]
pub enum NameSelectorField {
    /// Callable name pointer.
    Name,
    /// Callable name byte count.
    NameLength,
    /// Callable descriptor pointer.
    Descriptor,
}

impl NameSelectorField {
    /// Returns the field displacement inside one native row.
    const fn offset(self) -> usize {
        match self {
            Self::Name => offset_of!(NameSelectorRow<u64>, name),
            Self::NameLength => offset_of!(NameSelectorRow<u64>, name_len),
            Self::Descriptor => offset_of!(NameSelectorRow<u64>, descriptor),
        }
    }
}

/// Selects one word from a receiver-bound callable selector row.
#[derive(Clone, Copy)]
pub enum InstanceSelectorField {
    /// Exact runtime receiver class identifier.
    ClassId,
    /// Method name pointer.
    MethodName,
    /// Method name byte count.
    MethodNameLength,
    /// Callable descriptor template pointer.
    Template,
}

/// Selects one word from a public instance-method name row.
#[derive(Clone, Copy)]
pub enum MethodNameField {
    /// Method name pointer.
    Name,
    /// Method name byte count.
    NameLength,
}

/// Selects one word from a dynamic user-function name row.
#[derive(Clone, Copy)]
pub enum FunctionNameField {
    /// Function name pointer.
    Name,
    /// Function name byte count.
    NameLength,
    /// Optional include-variant active-symbol address.
    ActiveSymbol,
}

impl FunctionNameField {
    /// Returns the field displacement inside one native row.
    const fn offset(self) -> usize {
        match self {
            Self::Name => offset_of!(FunctionNameRow<u64>, name),
            Self::NameLength => offset_of!(FunctionNameRow<u64>, name_len),
            Self::ActiveSymbol => offset_of!(FunctionNameRow<u64>, active_symbol),
        }
    }
}

impl MethodNameField {
    /// Returns the field displacement inside one native row.
    const fn offset(self) -> usize {
        match self {
            Self::Name => offset_of!(MethodNameRow<u64>, name),
            Self::NameLength => offset_of!(MethodNameRow<u64>, name_len),
        }
    }
}

/// Selects one word from a public static-method name row.
#[derive(Clone, Copy)]
pub enum StaticMethodNameField {
    /// Class name pointer.
    ClassName,
    /// Class name byte count.
    ClassNameLength,
    /// Static method name pointer.
    MethodName,
    /// Static method name byte count.
    MethodNameLength,
}

impl StaticMethodNameField {
    /// Returns the field displacement inside one native row.
    const fn offset(self) -> usize {
        match self {
            Self::ClassName => offset_of!(StaticMethodNameRow<u64>, class_name),
            Self::ClassNameLength => offset_of!(StaticMethodNameRow<u64>, class_name_len),
            Self::MethodName => offset_of!(StaticMethodNameRow<u64>, method_name),
            Self::MethodNameLength => offset_of!(StaticMethodNameRow<u64>, method_name_len),
        }
    }
}

impl InstanceSelectorField {
    /// Returns the field displacement inside one native row.
    const fn offset(self) -> usize {
        match self {
            Self::ClassId => offset_of!(InstanceSelectorRow<u64>, class_id),
            Self::MethodName => offset_of!(InstanceSelectorRow<u64>, method_name),
            Self::MethodNameLength => offset_of!(InstanceSelectorRow<u64>, method_name_len),
            Self::Template => offset_of!(InstanceSelectorRow<u64>, template),
        }
    }
}

/// Byte offset of the native entry word.
pub const ENTRY_OFFSET: usize = offset_of!(DescriptorHeader<u64>, entry);
/// Byte offset of the native kind word.
pub const KIND_OFFSET: usize = offset_of!(DescriptorHeader<u64>, kind);
/// Byte offset of the native name word.
pub const NAME_OFFSET: usize = offset_of!(DescriptorHeader<u64>, name);
/// Byte offset of the native name len word.
pub const NAME_LENGTH_OFFSET: usize = offset_of!(DescriptorHeader<u64>, name_len);
/// Byte offset of the native signature word.
pub const SIGNATURE_OFFSET: usize = offset_of!(DescriptorHeader<u64>, signature);
/// Byte offset of the native environment word.
pub const ENVIRONMENT_OFFSET: usize = offset_of!(DescriptorHeader<u64>, environment);
/// Byte offset of the native invoker word.
pub const INVOKER_OFFSET: usize = offset_of!(DescriptorHeader<u64>, invoker);
/// Byte offset of the native param count word.
pub const SIGNATURE_COUNT_OFFSET: usize = offset_of!(DescriptorSignature<u64>, param_count);
/// Byte offset of the native regular count word.
pub const SIGNATURE_REGULAR_OFFSET: usize = offset_of!(DescriptorSignature<u64>, regular_count);
/// Byte offset of the native variadic index word.
pub const SIGNATURE_VARIADIC_OFFSET: usize = offset_of!(DescriptorSignature<u64>, variadic_index);
/// Byte offset of the native param names word.
pub const SIGNATURE_NAMES_OFFSET: usize = offset_of!(DescriptorSignature<u64>, param_names);
/// Byte offset of the native param types word.
pub const SIGNATURE_TYPES_OFFSET: usize = offset_of!(DescriptorSignature<u64>, param_types);
/// Byte offset of the native ref flags word.
pub const SIGNATURE_REF_FLAGS_OFFSET: usize = offset_of!(DescriptorSignature<u64>, ref_flags);
/// Byte offset of the native captures word.
pub const CAPTURE_TABLE_OFFSET: usize = offset_of!(DescriptorEnvironment<u64>, captures);
/// Byte offset of the native capture count word.
pub const CAPTURE_COUNT_OFFSET: usize = offset_of!(DescriptorEnvironment<u64>, capture_count);
// Collector scans use the first word directly and preserve their instruction comments.
const _: () = assert!(CAPTURE_COUNT_OFFSET == 0);
/// Byte offset of the native tag word.
pub const BINDING_TAG_OFFSET: usize = offset_of!(DescriptorBinding<u64>, tag);
/// Byte offset of the native by ref word.
pub const BINDING_REF_OFFSET: usize = offset_of!(DescriptorBinding<u64>, by_ref);

/// Fixed bytes in a native callable descriptor before its captures.
pub const HEADER_BYTES: usize = size_of::<DescriptorHeader<u64>>();
/// Byte offset of the first runtime capture following the fixed descriptor header.
pub const RUNTIME_CAPTURE_OFFSET: usize = HEADER_BYTES;
/// Bytes reserved for each inline runtime capture pair.
pub const RUNTIME_CAPTURE_BYTES: usize = 2 * size_of::<u64>();
/// Shift from an inline runtime capture index to its byte displacement.
pub const RUNTIME_CAPTURE_SHIFT: u32 = RUNTIME_CAPTURE_BYTES.trailing_zeros();
/// Bytes reserved for each callback-environment entry or capture pair.
pub const CALLBACK_ENVIRONMENT_SLOT_BYTES: usize = 2 * size_of::<u64>();
/// Words in a parameter-name row.
pub const PARAM_NAME_WORDS: usize = 2;
/// Words in a parameter type, size and register-count row.
pub const PARAM_TYPE_WORDS: usize = 3;
/// Words consumed by one capture or hidden-parameter binding.
pub const BINDING_WORDS: usize = BINDING_BYTES / size_of::<u64>();
/// Bytes in the native binding row.
pub const BINDING_BYTES: usize = size_of::<DescriptorBinding<u64>>();
/// Bytes in one callable-name selector row.
pub const NAME_SELECTOR_ROW_BYTES: usize = size_of::<NameSelectorRow<u64>>();
/// Bytes in one receiver-bound callable selector row.
pub const INSTANCE_SELECTOR_ROW_BYTES: usize = size_of::<InstanceSelectorRow<u64>>();
/// Bytes occupied by the leading row-count word of an instance-method name table.
pub const METHOD_NAME_COUNT_BYTES: usize = size_of::<u64>();
/// Bytes in one public instance-method name row.
pub const METHOD_NAME_ROW_BYTES: usize = size_of::<MethodNameRow<u64>>();
/// Bytes in one public static-method name row.
pub const STATIC_METHOD_NAME_ROW_BYTES: usize = size_of::<StaticMethodNameRow<u64>>();
/// Bytes in one dynamic user-function name row.
pub const FUNCTION_NAME_ROW_BYTES: usize = size_of::<FunctionNameRow<u64>>();
/// Shift from logical binding index to its byte displacement.
pub const BINDING_SHIFT: u32 = BINDING_BYTES.trailing_zeros();
/// Signature marker for a nonvariadic callable.
pub const NO_VARIADIC_PARAMETER: u64 = u64::MAX;

/// Returns the total bytes needed by a descriptor with inline runtime captures.
pub const fn runtime_descriptor_bytes(capture_count: usize) -> usize {
    RUNTIME_CAPTURE_OFFSET + capture_count * RUNTIME_CAPTURE_BYTES
}

/// Returns one word offset inside an inline runtime capture pair.
pub const fn runtime_capture_word_offset(index: usize, word: usize) -> usize {
    debug_assert!(word < 2);
    RUNTIME_CAPTURE_OFFSET + index * RUNTIME_CAPTURE_BYTES + word * size_of::<u64>()
}

/// Materializes the descriptor byte size for a capture count held in a register.
pub fn emit_runtime_descriptor_size(
    emitter: &mut impl Emitter,
    destination: &str,
    capture_count: &str,
) {
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!("mov {destination}, #{RUNTIME_CAPTURE_OFFSET}")); // start with the fixed descriptor header size
            emitter.instruction(&format!(
                "add {destination}, {destination}, {capture_count}, lsl #{RUNTIME_CAPTURE_SHIFT}"
            ));                                                                 // add the inline capture bytes
        }
        crate::Arch::X86_64 => {
            emitter.emit_reg_move(destination, capture_count);
            emitter.instruction(&format!("shl {destination}, {RUNTIME_CAPTURE_SHIFT}")); // scale the capture count to bytes
            emitter.instruction(&format!("add {destination}, {RUNTIME_CAPTURE_OFFSET}")); // include the fixed descriptor header
        }
    }
}

/// Forms the address of one inline runtime capture selected by a register index.
pub fn emit_runtime_capture_address(
    emitter: &mut impl Emitter,
    destination: &str,
    descriptor: &str,
    index: &str,
    scratch: &str,
) {
    emit_indexed_row_address(
        emitter,
        destination,
        descriptor,
        index,
        scratch,
        RUNTIME_CAPTURE_OFFSET,
        RUNTIME_CAPTURE_BYTES,
    );
}

/// Loads one word from an inline runtime capture pair.
pub fn emit_load_runtime_capture_word(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    descriptor: &str,
    index: usize,
    word: usize,
) {
    emitter.emit_load_from_address(
        destination,
        descriptor,
        runtime_capture_word_offset(index, word),
    );
}

/// Stores one word into an inline runtime capture pair.
pub fn emit_store_runtime_capture_word(
    emitter: &mut impl crate::TargetAbi,
    value: &str,
    descriptor: &str,
    index: usize,
    word: usize,
) {
    emitter.emit_store_to_address(value, descriptor, runtime_capture_word_offset(index, word));
}

/// Returns one word offset in a callback environment whose slot zero owns the entry target.
pub const fn callback_environment_word_offset(slot: usize, word: usize) -> usize {
    debug_assert!(word < 2);
    slot * CALLBACK_ENVIRONMENT_SLOT_BYTES + word * size_of::<u64>()
}

/// Loads one typed word from a callback environment slot.
pub fn emit_load_callback_environment_word(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    environment: &str,
    slot: usize,
    word: usize,
) {
    emitter.emit_load_from_address(
        destination,
        environment,
        callback_environment_word_offset(slot, word),
    );
}

const _: () = assert!(NAME_SELECTOR_ROW_BYTES == 24);
const _: () = assert!(INSTANCE_SELECTOR_ROW_BYTES == 32);
const _: () = assert!(METHOD_NAME_COUNT_BYTES == 8);
const _: () = assert!(METHOD_NAME_ROW_BYTES == 16);
const _: () = assert!(STATIC_METHOD_NAME_ROW_BYTES == 32);
const _: () = assert!(FUNCTION_NAME_ROW_BYTES == 24);

/// Loads the dispatch kind from an already validated callable descriptor.
pub fn emit_load_kind(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    descriptor: &str,
) {
    emit_load_descriptor_field(emitter, destination, descriptor, DescriptorField::Kind);
}

/// Loads one typed word from a callable descriptor header.
pub fn emit_load_descriptor_field(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    descriptor: &str,
    field: DescriptorField,
) {
    emitter.emit_load_from_address(destination, descriptor, field.offset());
}

/// Stores one typed word in a callable descriptor header.
pub fn emit_store_descriptor_field(
    emitter: &mut impl crate::TargetAbi,
    value: &str,
    descriptor: &str,
    field: DescriptorField,
) {
    emitter.emit_store_to_address(value, descriptor, field.offset());
}

/// Loads one typed word from a callable environment record.
pub fn emit_load_environment_field(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    environment: &str,
    field: EnvironmentField,
) {
    emitter.emit_load_from_address(destination, environment, field.offset());
}

/// Forms the address of one callable binding row.
pub fn emit_binding_row_address(
    emitter: &mut impl Emitter,
    destination: &str,
    table: &str,
    index: &str,
    scratch: &str,
) {
    emit_indexed_row_address(
        emitter,
        destination,
        table,
        index,
        scratch,
        0,
        BINDING_BYTES,
    );
}

/// Loads one typed word from a callable binding row.
pub fn emit_load_binding_field(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    binding: &str,
    field: BindingField,
) {
    emitter.emit_load_from_address(destination, binding, field.offset());
}

/// Compares a loaded callable-binding representation with one canonical tag.
pub fn emit_compare_binding_tag(
    emitter: &mut impl Emitter,
    register: &str,
    tag: BindingTag,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {register}, #{}", tag.raw()));    // compare the binding representation with its canonical tag
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {register}, {}", tag.raw()));     // compare the binding representation with its canonical tag
        }
    }
}

/// Loads one typed word from a constant-index callable binding row.
pub fn emit_load_binding_field_at(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    table: &str,
    index: usize,
    field: BindingField,
) {
    emitter.emit_load_from_address(
        destination,
        table,
        index * BINDING_BYTES + field.offset(),
    );
}

/// Loads one typed word from a callable-name selector row.
pub fn emit_load_name_selector_field(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    row: &str,
    field: NameSelectorField,
) {
    emitter.emit_load_from_address(destination, row, field.offset());
}

/// Loads one typed word from a receiver-bound callable selector row.
pub fn emit_load_instance_selector_field(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    row: &str,
    field: InstanceSelectorField,
) {
    emitter.emit_load_from_address(destination, row, field.offset());
}

/// Loads the leading row count from a public instance-method name table.
pub fn emit_load_method_name_count(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    table: &str,
) {
    emitter.emit_load_from_address(destination, table, 0);
}

/// Forms the address of one public instance-method name row after its count word.
pub fn emit_method_name_row_address(
    emitter: &mut impl Emitter,
    destination: &str,
    table: &str,
    index: &str,
    scratch: &str,
) {
    emit_indexed_row_address(
        emitter,
        destination,
        table,
        index,
        scratch,
        METHOD_NAME_COUNT_BYTES,
        METHOD_NAME_ROW_BYTES,
    );
}

/// Loads one typed word from a public instance-method name row.
pub fn emit_load_method_name_field(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    row: &str,
    field: MethodNameField,
) {
    emitter.emit_load_from_address(destination, row, field.offset());
}

/// Forms the address of one public static-method name row.
pub fn emit_static_method_name_row_address(
    emitter: &mut impl Emitter,
    destination: &str,
    table: &str,
    index: &str,
    scratch: &str,
) {
    emit_indexed_row_address(
        emitter,
        destination,
        table,
        index,
        scratch,
        0,
        STATIC_METHOD_NAME_ROW_BYTES,
    );
}

/// Loads one typed word from a public static-method name row.
pub fn emit_load_static_method_name_field(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    row: &str,
    field: StaticMethodNameField,
) {
    emitter.emit_load_from_address(destination, row, field.offset());
}

/// Forms the address of one dynamic user-function name row.
pub fn emit_function_name_row_address(
    emitter: &mut impl Emitter,
    destination: &str,
    table: &str,
    index: &str,
    scratch: &str,
) {
    emit_indexed_row_address(
        emitter,
        destination,
        table,
        index,
        scratch,
        0,
        FUNCTION_NAME_ROW_BYTES,
    );
}

/// Loads one typed word from a dynamic user-function name row.
pub fn emit_load_function_name_field(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    row: &str,
    field: FunctionNameField,
) {
    emitter.emit_load_from_address(destination, row, field.offset());
}

/// Forms an address inside a table of uniform native rows.
fn emit_indexed_row_address(
    emitter: &mut impl Emitter,
    destination: &str,
    table: &str,
    index: &str,
    scratch: &str,
    prefix_bytes: usize,
    row_bytes: usize,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.emit_load_int_immediate(scratch, row_bytes as i64);
            emitter.instruction(&format!("mul {scratch}, {index}, {scratch}")); // scale the row index to bytes
            emitter.instruction(&format!("add {destination}, {table}, {scratch}")); // add the scaled row offset to the table base
            if prefix_bytes != 0 {
                emitter.instruction(&format!("add {destination}, {destination}, #{prefix_bytes}")); // skip the table prefix
            }
        }
        Arch::X86_64 => {
            let offset = if destination == table { scratch } else { destination };
            emitter.emit_reg_move(offset, index);
            emitter.instruction(&format!("imul {offset}, {offset}, {row_bytes}")); // scale the row index to bytes
            if destination == table {
                emitter.instruction(&format!("add {destination}, {offset}"));   // add the row offset without clobbering the table base
            } else {
                emitter.instruction(&format!("add {destination}, {table}"));    // add the table base to the scaled row offset
            }
            if prefix_bytes != 0 {
                emitter.instruction(&format!("add {destination}, {prefix_bytes}")); // skip the table prefix
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BindingTag, DefaultValueKind, DescriptorTypeTag};

    /// Callable binding tags preserve value identities plus their two callable-only forms.
    #[test]
    fn callable_binding_tags_keep_their_native_identities() {
        assert_eq!(BindingTag::STRING.raw(), 1);
        assert_eq!(BindingTag::INDEXED_ARRAY.raw(), 4);
        assert_eq!(BindingTag::ASSOC_ARRAY.raw(), 5);
        assert_eq!(BindingTag::OBJECT.raw(), 6);
        assert_eq!(BindingTag::MIXED.raw(), 7);
        assert_eq!(BindingTag::CALLABLE.raw(), 10);
        assert_eq!(BindingTag::ITERABLE.raw(), 12);
        assert_eq!(BindingTag::TAGGED_SCALAR.raw(), 16);
        assert_eq!(BindingTag::HEAP_OWNING.len(), 6);
    }

    /// Callable signature type tags retain their complete compiler representation domain.
    #[test]
    fn descriptor_type_tags_keep_their_abi_identities() {
        assert_eq!(DescriptorTypeTag::INT.raw(), 0);
        assert_eq!(DescriptorTypeTag::CALLABLE.raw(), 10);
        assert_eq!(DescriptorTypeTag::POINTER.raw(), 11);
        assert_eq!(DescriptorTypeTag::ITERABLE.raw(), 12);
        assert_eq!(DescriptorTypeTag::BUFFER.raw(), 13);
        assert_eq!(DescriptorTypeTag::PACKED.raw(), 14);
        assert_eq!(DescriptorTypeTag::NEVER.raw(), 15);
    }

    /// Callable default tags keep the descriptor ABI consumed by native reflection.
    #[test]
    fn callable_default_value_kinds_keep_their_native_identities() {
        assert_eq!(DefaultValueKind::NONE.raw(), 0);
        assert_eq!(DefaultValueKind::INT.raw(), 1);
        assert_eq!(DefaultValueKind::STRING.raw(), 2);
        assert_eq!(DefaultValueKind::FLOAT.raw(), 3);
        assert_eq!(DefaultValueKind::BOOL.raw(), 4);
        assert_eq!(DefaultValueKind::NULL.raw(), 5);
        assert_eq!(DefaultValueKind::EMPTY_ARRAY.raw(), 6);
        assert_eq!(DefaultValueKind::COMPLEX.raw(), 255);
    }
}
