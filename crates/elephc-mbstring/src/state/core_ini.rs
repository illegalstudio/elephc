//! Purpose:
//! Owns the raw and parsed Core INI values used by mbstring query parsing.
//!
//! Called from:
//! - Shared request initialization, Core INI operations, and the V5 query provider.
//!
//! Key details:
//! - Startup validates quantities once; query callbacks read the resulting signed limits.
//! - Runtime changes respect access masks and preserve leased PHP string identities.
//! - Request reset restores the configured global values, including display_errors.
//! - A runtime `error_log` path outside the live `open_basedir` is refused like php's
//!   `OnUpdateErrorLog`; startup overrides are not checked, as in php.

use elephc_builtin_contract::mbstring_abi::ini::core::{lookup, Key, DIRECTIVES, REGISTRATION_ORDER};
use crate::{arrays::{ArrayGraph, Key as ArrayKey, Value}, coercion::Diagnostic};
use super::{IniString, ini::numeric};

/// One request's raw Core settings and their already-validated parser values.
#[derive(Clone)]
pub struct CoreIni {
    global: [IniString; DIRECTIVES.len()],
    local: [IniString; DIRECTIVES.len()],
    max_variables: i64,
    max_nesting: i64,
    display_errors: u8,
}

impl Default for CoreIni {
    /// Installs the catalog's non-null PHP defaults before any startup overrides.
    fn default() -> Self {
        let global = std::array::from_fn(|index| IniString::interned(DIRECTIVES[index].default.unwrap().as_bytes()));
        let max_variables = numeric::quantity(&global[Key::MaxVariables as usize]).0;
        let max_nesting = numeric::quantity(&global[Key::MaxNesting as usize]).0;
        let display_errors = numeric::display_errors(&global[Key::DisplayErrors as usize]);
        Self { local: global.clone(), global, max_variables, max_nesting, display_errors }
    }
}

impl CoreIni {
    /// Applies final raw overrides in registration order, retaining defaults after rejected values.
    pub fn with_overrides(overrides: &[(Vec<u8>, Vec<u8>)]) -> (Self, Vec<Diagnostic>) {
        let mut state = Self::default();
        let mut diagnostics = Vec::new();
        for key in REGISTRATION_ORDER {
            let directive = &DIRECTIVES[key as usize];
            let Some((_, value)) = overrides.iter().rev().find(|(name, _)| name == directive.name.as_bytes()) else { continue; };
            let accepted = match key {
                Key::Separators => !value.is_empty(),
                Key::FilterDefault | Key::FilterFlags => true,
                Key::ErrorLog | Key::HtmlErrors | Key::LogErrors => true,
                Key::DisplayErrors => { state.display_errors = numeric::display_errors(value); true },
                // `open_basedir`: any string is a legal value (php validates the paths only
                // against real file access); empty means "no restriction" and stays valid.
                Key::OpenBaseDir => true,
                Key::MaxNesting | Key::MaxVariables => {
                    let (parsed, warning) = numeric::quantity(value);
                    if let Some(warning) = warning {
                        let mut message = format!("Invalid \"{}\" setting. ", directive.name).into_bytes();
                        message.extend_from_slice(&warning);
                        diagnostics.push(Diagnostic { level: 2, message });
                    }
                    if parsed < 0 { false } else {
                        if key == Key::MaxNesting { state.max_nesting = parsed; } else { state.max_variables = parsed; }
                        true
                    }
                },
            };
            if accepted {
                state.global[key as usize] = IniString::interned(value);
                state.local[key as usize] = state.global[key as usize].clone();
            }
        }
        (state, diagnostics)
    }

    /// Returns one independently retained raw local string, or None for an unknown exact name.
    pub fn get(&self, name: &[u8]) -> Option<IniString> { Some(self.local[lookup(name)? as usize].scalar_result()) }

    /// Applies a permitted runtime setting and returns its previous exact string identity.
    pub fn set(&mut self, name: &[u8], value: IniString) -> Option<IniString> {
        let key = lookup(name)?;
        if DIRECTIVES[key as usize].access & 1 == 0 { return None; }
        // php's OnUpdateErrorLog refuses a runtime log file outside open_basedir (the caller
        // reports the warning); `syslog` and the empty value name no file.
        if key == Key::ErrorLog && &*value != b"syslog" && !value.is_empty()
            && !within_open_basedir(&value, &self.local[Key::OpenBaseDir as usize]) {
            return None;
        }
        // Only display_errors derives a parsed mode; every other Core directive stores its
        // raw string as given.
        if key == Key::DisplayErrors {
            self.display_errors = numeric::display_errors(&value);
        }
        Some(std::mem::replace(&mut self.local[key as usize], value).scalar_result())
    }

    /// Restores a user-modifiable setting to its startup string and parsed value.
    pub fn restore(&mut self, name: &[u8]) {
        if let Some(key) = lookup(name) { self.set(name, self.global[key as usize].clone()); }
    }

    /// Restores request-local mutations while retaining validated startup limits and separators.
    pub fn reset(&mut self) {
        self.local = self.global.clone();
        self.display_errors = numeric::display_errors(&self.local[Key::DisplayErrors as usize]);
    }

    /// Borrows the C-string separator bytes until the next request mutation or reset.
    pub fn separators(&self) -> &[u8] {
        self.local[Key::Separators as usize].split(|byte| *byte == 0).next().unwrap()
    }

    /// Returns the validated whole-query input variable limit, including zero.
    pub fn max_variables(&self) -> i64 { self.max_variables }

    /// Returns the validated nesting limit read before each field registration.
    pub fn max_nesting(&self) -> i64 { self.max_nesting }

    /// Returns PHP's disabled, stdout, or stderr display mode without collapsing its raw INI value.
    pub fn display_errors(&self) -> u8 { self.display_errors }

    /// Builds a sorted Core directive graph with an identity owner for every string-valued cell.
    pub fn all(&self, details: bool) -> (ArrayGraph, Vec<(usize, usize, IniString)>) {
        let mut arrays = vec![Vec::new()];
        let mut strings = Vec::new();
        for (index, directive) in DIRECTIVES.iter().enumerate() {
            let mut raw = |value: &IniString, array, entry| {
                strings.push((array, entry, value.clone()));
                Value::String(value.to_vec())
            };
            let value = if details {
                let child = arrays.len();
                arrays.push(vec![
                    (ArrayKey::String(b"global_value".to_vec()), raw(&self.global[index], child, 0)),
                    (ArrayKey::String(b"local_value".to_vec()), raw(&self.local[index], child, 1)),
                    (ArrayKey::String(b"access".to_vec()), Value::Int(directive.access as i64)),
                ]);
                Value::Array(child)
            } else { raw(&self.local[index], 0, index) };
            arrays[0].push((ArrayKey::String(directive.name.as_bytes().to_vec()), value));
        }
        (ArrayGraph::new(0, arrays).expect("unique Core keys and complete detail children"), strings)
    }
}

/// Reports whether `path` lies under one of the `:`-separated `open_basedir` roots, with
/// php 8's php_check_specific_open_basedir rules: both sides are made absolute against the
/// working directory, `.`/`..` are folded lexically, the longest existing prefix is resolved
/// through symlinks, and each root is a directory: a separator is appended before the prefix
/// test (`/srv/a` admits `/srv/a/x` but not `/srv/ab`), and the root itself is admitted. An
/// empty `open_basedir` admits everything.
fn within_open_basedir(path: &[u8], open_basedir: &[u8]) -> bool {
    if open_basedir.is_empty() { return true; }
    let Some(mut resolved) = resolve_path(path) else { return false; };
    if path.ends_with(b"/") && !resolved.ends_with(b"/") { resolved.push(b'/'); }
    open_basedir.split(|byte| *byte == b':').filter(|root| !root.is_empty()).any(|root| {
        let Some(mut base) = resolve_path(root) else { return false; };
        if !base.ends_with(b"/") { base.push(b'/'); }
        resolved.starts_with(&base) || resolved == base[..base.len() - 1]
    })
}

/// Makes `path` absolute, folds `.` and `..` lexically, and resolves the longest existing
/// prefix through symlinks; `None` when the working directory is unknown or the path holds a
/// NUL byte.
fn resolve_path(path: &[u8]) -> Option<Vec<u8>> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::{Component, Path, PathBuf};
    if path.contains(&0) { return None; }
    let raw = Path::new(std::ffi::OsStr::from_bytes(path));
    let absolute = if raw.is_absolute() { raw.to_path_buf() } else { std::env::current_dir().ok()?.join(raw) };
    let mut folded = PathBuf::from("/");
    for component in absolute.components() {
        match component {
            Component::ParentDir => { folded.pop(); },
            Component::Normal(part) => folded.push(part),
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {},
        }
    }
    let mut existing = folded.clone();
    let mut rest = Vec::new();
    let canonical = loop {
        if let Ok(canonical) = existing.canonicalize() { break canonical; }
        rest.push(existing.file_name()?.to_os_string());
        if !existing.pop() { return None; }
    };
    let mut resolved = canonical;
    for part in rest.into_iter().rev() { resolved.push(part); }
    Some(resolved.into_os_string().into_vec())
}
