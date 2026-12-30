//! The shared Zend ABI headers embedded into the packaged root crate (its `include` covers `/shared/zend/**`).

pub(crate) const ABI_HEADER: &str = include_str!("../../shared/zend/elephc_zend_abi.h");
pub(crate) const MACROS_HEADER: &str = include_str!("../../shared/zend/include/zend_macros.h");
pub(crate) const HEADER_NAMES: &str = include_str!("../../shared/zend/include/headers.list");
