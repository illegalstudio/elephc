#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]

/// Returns the PHP spellings of every builtin class-like name, internal helpers included.
pub fn builtin_class_like_names() -> impl Iterator<Item = &'static str> {
    elephc_builtin_contract::classes().iter().map(|class| class.name)
}


