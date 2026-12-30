//! FFI scalar ABI shapes shared by the value model and the type checker.
//! Extracted from the root crate's `types::ffi` (split step 7).

use crate::value_model::PhpType;
use elephc_chopper::syntax::parser::ast::TypeExpr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExternAbiType {
    /// Integer of `bits` width; `signed` selects sign or zero extension at the boundary.
    Int { bits: u8, signed: bool },
    /// C `double` in a floating-point register.
    Float64,
    /// C `float`: a single in the low half of the floating-point register, widened to the PHP double.
    Float32,
    /// C `bool`: only the low byte is defined.
    Bool,
    /// `char*` converted to and from a PHP string at the boundary.
    CStr,
    /// `char*` that may be NULL (`?string`): PHP null crosses as NULL in both directions, and any
    /// other value converts like `CStr`.
    NullableCStr,
    /// A raw opaque pointer (`void*` / `T*`); crosses as an untyped machine word.
    Ptr,
    /// C `void`: only valid as a return type, no register payload.
    Void,
    /// A PHP callable descriptor crossing the boundary as a raw pointer.
    Callable,
}

impl ExternAbiType {
    /// The 64-bit signed integer shape of a plain `int`.
    pub const INT64: Self = Self::Int { bits: 64, signed: true };
}

/// A storage width of an extern class field: which bytes a scalar occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScalarWidth {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
}

impl ScalarWidth {
    /// Returns the size in bytes, which is also the natural alignment.
    pub fn size(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
        }
    }

    /// Returns the C shape that selects the load extension and store truncation.
    pub fn abi(self) -> ExternAbiType {
        match self {
            Self::I8 => ExternAbiType::Int { bits: 8, signed: true },
            Self::U8 => ExternAbiType::Int { bits: 8, signed: false },
            Self::I16 => ExternAbiType::Int { bits: 16, signed: true },
            Self::U16 => ExternAbiType::Int { bits: 16, signed: false },
            Self::I32 => ExternAbiType::Int { bits: 32, signed: true },
            Self::U32 => ExternAbiType::Int { bits: 32, signed: false },
            Self::F32 => ExternAbiType::Float32,
        }
    }

    /// The PHP type a field of this width reads as.
    pub fn value_type(self) -> PhpType {
        match self {
            Self::F32 => PhpType::Float,
            _ => PhpType::Int,
        }
    }

    /// Returns the width's source spelling.
    pub fn name(self) -> &'static str {
        match self {
            Self::I8 => "i8",
            Self::U8 => "u8",
            Self::I16 => "i16",
            Self::U16 => "u16",
            Self::I32 => "i32",
            Self::U32 => "u32",
            Self::F32 => "f32",
        }
    }
}

/// Resolves a C width name written as a packed field or buffer element type.
///
/// Narrow names become `PhpType::Narrow`; the 8-byte names are the plain `int` and `float`
/// because their storage is the same word. Any other name is not a width (`None`).
pub fn width_type_from_name(name: &str) -> Option<PhpType> {
    let width = match name {
        "i8" => ScalarWidth::I8,
        "u8" => ScalarWidth::U8,
        "i16" => ScalarWidth::I16,
        "u16" => ScalarWidth::U16,
        "i32" => ScalarWidth::I32,
        "u32" => ScalarWidth::U32,
        "f32" => ScalarWidth::F32,
        "i64" | "u64" => return Some(PhpType::Int),
        "f64" => return Some(PhpType::Float),
        _ => return None,
    };
    Some(PhpType::Narrow(width))
}

/// Suggests the width a misspelled packed field or buffer element type probably meant.
///
/// Matches the width names in any letter case (`I32`, `U8`) and the common C spellings
/// (`int32_t`, `uint8`, `double`, `size_t`) on the last segment of a possibly namespaced name.
/// Returns `None` for a name that does not look like a width.
pub fn width_spelling_hint(name: &str) -> Option<&'static str> {
    let last = name.rsplit('\\').next().unwrap_or(name).to_ascii_lowercase();
    Some(match last.as_str() {
        "i8" | "int8" | "int8_t" => "i8",
        "u8" | "uint8" | "uint8_t" | "byte" => "u8",
        "i16" | "int16" | "int16_t" => "i16",
        "u16" | "uint16" | "uint16_t" => "u16",
        "i32" | "int32" | "int32_t" => "i32",
        "u32" | "uint32" | "uint32_t" => "u32",
        "i64" | "int64" | "int64_t" => "i64",
        "u64" | "uint64" | "uint64_t" | "size_t" => "u64",
        "f32" | "float32" => "f32",
        "f64" | "float64" | "double" => "f64",
        _ => return None,
    })
}

/// Resolves a packed field or buffer element type expression spelled as a C width name.
///
/// Only a bare, unqualified name qualifies: `buffer<i32>` and `public u8 $flags;` name a
/// width. `ptr<i32>` is a pointer target resolved separately by the checker, and `?i32` is
/// not a width type. The name resolver leaves a width name unqualified and marks every class it resolved as fully
/// qualified, so `buffer<\u8>`, `use Lib\u8;` and a class named `u8` visible in the current
/// namespace keep naming that class.
pub fn width_type_from_type_expr(type_expr: &TypeExpr) -> Option<PhpType> {
    match type_expr {
        TypeExpr::Named(name) if name.is_unqualified() => width_type_from_name(name.as_str()),
        _ => None,
    }
}

