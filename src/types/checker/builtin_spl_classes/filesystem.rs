//! Purpose:
//! Injects file and directory SPL iterator metadata and synthetic method bodies.
//! Builds Phase 8 filesystem classes from existing path, stat, stream, scandir, and glob builtins.
//!
//! Called from:
//! - `super::inject_builtin_spl_classes()`.
//!
//! Key details:
//! - Directory iterators snapshot entry names into array-backed iterator state.
//! - SplFileObject iterates a file through the existing `file()` line-array builtin.
//! - Recursive wrappers keep typed recursive-inner storage for child traversal.

use std::collections::HashMap;

use crate::parser::ast::{
    BinOp, ClassConst, ClassMethod, ClassProperty, Expr, ExprKind, Stmt, TypeExpr, Visibility,
};
use crate::types::traits::FlattenedClass;

use super::common::*;

const SPL_FILE_DROP_NEW_LINE: i64 = 1;
const SPL_FILE_READ_AHEAD: i64 = 2;
const SPL_FILE_SKIP_EMPTY: i64 = 4;
const SPL_FILE_READ_CSV: i64 = 8;

const FS_CURRENT_AS_FILEINFO: i64 = 0;
const FS_CURRENT_AS_SELF: i64 = 16;
const FS_CURRENT_AS_PATHNAME: i64 = 32;
const FS_CURRENT_MODE_MASK: i64 = 240;
const FS_KEY_AS_PATHNAME: i64 = 0;
const FS_KEY_AS_FILENAME: i64 = 256;
const FS_KEY_MODE_MASK: i64 = 3840;
const FS_NEW_CURRENT_AND_KEY: i64 = 256;
const FS_SKIP_DOTS: i64 = 4096;
const FS_UNIX_PATHS: i64 = 8192;
const FS_FOLLOW_SYMLINKS: i64 = 16384;
const FS_OTHER_MODE_MASK: i64 = 0x7000;

/// Inserts Phase 8 filesystem SPL classes into the supplied metadata registry.
pub(super) fn insert_classes(class_map: &mut HashMap<String, FlattenedClass>) {
    class_map.insert(
        "SplFileInfo".to_string(),
        FlattenedClass {
            name: "SplFileInfo".to_string(),
            span: crate::span::Span::dummy(),
            extends: None,
            implements: vec!["Stringable".to_string()],
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: spl_file_info_properties(),
            methods: spl_file_info_methods(),
            attributes: Vec::new(),
            constants: Vec::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "SplFileObject".to_string(),
        FlattenedClass {
            name: "SplFileObject".to_string(),
            span: crate::span::Span::dummy(),
            extends: Some("SplFileInfo".to_string()),
            implements: vec!["RecursiveIterator".to_string(), "SeekableIterator".to_string()],
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: spl_file_object_properties(),
            methods: spl_file_object_methods(),
            attributes: Vec::new(),
            constants: spl_file_object_constants(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "SplTempFileObject".to_string(),
        FlattenedClass {
            name: "SplTempFileObject".to_string(),
            span: crate::span::Span::dummy(),
            extends: Some("SplFileObject".to_string()),
            implements: Vec::new(),
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: spl_temp_file_object_properties(),
            methods: spl_temp_file_object_methods(),
            attributes: Vec::new(),
            constants: spl_file_object_constants(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "DirectoryIterator".to_string(),
        FlattenedClass {
            name: "DirectoryIterator".to_string(),
            span: crate::span::Span::dummy(),
            extends: Some("SplFileInfo".to_string()),
            implements: vec!["Iterator".to_string(), "SeekableIterator".to_string()],
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: directory_iterator_properties(),
            methods: directory_iterator_methods(),
            attributes: Vec::new(),
            constants: Vec::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "FilesystemIterator".to_string(),
        FlattenedClass {
            name: "FilesystemIterator".to_string(),
            span: crate::span::Span::dummy(),
            extends: Some("DirectoryIterator".to_string()),
            implements: Vec::new(),
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: Vec::new(),
            methods: filesystem_iterator_methods(),
            attributes: Vec::new(),
            constants: filesystem_iterator_constants(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "GlobIterator".to_string(),
        FlattenedClass {
            name: "GlobIterator".to_string(),
            span: crate::span::Span::dummy(),
            extends: Some("FilesystemIterator".to_string()),
            implements: vec!["Countable".to_string()],
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: glob_iterator_properties(),
            methods: glob_iterator_methods(),
            attributes: Vec::new(),
            constants: filesystem_iterator_constants(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "RecursiveDirectoryIterator".to_string(),
        FlattenedClass {
            name: "RecursiveDirectoryIterator".to_string(),
            span: crate::span::Span::dummy(),
            extends: Some("FilesystemIterator".to_string()),
            implements: vec!["RecursiveIterator".to_string()],
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: Vec::new(),
            methods: recursive_directory_iterator_methods(),
            attributes: Vec::new(),
            constants: filesystem_iterator_constants(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "RecursiveCachingIterator".to_string(),
        FlattenedClass {
            name: "RecursiveCachingIterator".to_string(),
            span: crate::span::Span::dummy(),
            extends: Some("CachingIterator".to_string()),
            implements: vec!["RecursiveIterator".to_string()],
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: recursive_caching_iterator_properties(),
            methods: recursive_caching_iterator_methods(),
            attributes: Vec::new(),
            constants: Vec::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );
}

/// Builds shared filesystem iterator constants.
fn filesystem_iterator_constants() -> Vec<ClassConst> {
    vec![
        class_const("CURRENT_AS_PATHNAME", FS_CURRENT_AS_PATHNAME),
        class_const("CURRENT_AS_FILEINFO", FS_CURRENT_AS_FILEINFO),
        class_const("CURRENT_AS_SELF", FS_CURRENT_AS_SELF),
        class_const("CURRENT_MODE_MASK", FS_CURRENT_MODE_MASK),
        class_const("KEY_AS_PATHNAME", FS_KEY_AS_PATHNAME),
        class_const("KEY_AS_FILENAME", FS_KEY_AS_FILENAME),
        class_const("KEY_MODE_MASK", FS_KEY_MODE_MASK),
        class_const("NEW_CURRENT_AND_KEY", FS_NEW_CURRENT_AND_KEY),
        class_const("SKIP_DOTS", FS_SKIP_DOTS),
        class_const("UNIX_PATHS", FS_UNIX_PATHS),
        class_const("FOLLOW_SYMLINKS", FS_FOLLOW_SYMLINKS),
        class_const("OTHER_MODE_MASK", FS_OTHER_MODE_MASK),
    ]
}

/// Builds SplFileObject line-reading constants.
fn spl_file_object_constants() -> Vec<ClassConst> {
    vec![
        class_const("DROP_NEW_LINE", SPL_FILE_DROP_NEW_LINE),
        class_const("READ_AHEAD", SPL_FILE_READ_AHEAD),
        class_const("SKIP_EMPTY", SPL_FILE_SKIP_EMPTY),
        class_const("READ_CSV", SPL_FILE_READ_CSV),
    ]
}

/// Builds SplFileInfo storage properties.
fn spl_file_info_properties() -> Vec<ClassProperty> {
    vec![
        protected_storage_property("path", TypeExpr::Str),
        storage_property_with_default("pathName", TypeExpr::Str, None),
        storage_property_with_default("fileName", TypeExpr::Str, None),
        protected_storage_property("fileClass", TypeExpr::Str),
        protected_storage_property("infoClass", TypeExpr::Str),
    ]
}

/// Sentinel default for the CSV `$escape` parameter.
///
/// A real escape character is at most one byte, so this multi-byte marker lets a synthetic body
/// detect an omitted argument and emit php's deprecation before falling back to the real default.
const CSV_CONTROL_UNSET: &str = "__elephc_csv_escape_unset__";

/// Builds SplFileObject storage properties.
fn spl_file_object_properties() -> Vec<ClassProperty> {
    vec![
        protected_storage_property("backingPath", TypeExpr::Str),
        protected_storage_property("openMode", TypeExpr::Str),
        protected_storage_property("stream", mixed_type()),
        protected_storage_property("lines", array_type()),
        protected_storage_property("lineNumber", TypeExpr::Int),
        protected_storage_property("flags", TypeExpr::Int),
        protected_storage_property("delimiter", TypeExpr::Str),
        protected_storage_property("enclosure", TypeExpr::Str),
        protected_storage_property("escape", TypeExpr::Str),
        protected_storage_property("__elephcCsvEscapeSet", TypeExpr::Bool),
        protected_storage_property("maxLineLen", TypeExpr::Int),
    ]
}

/// Builds SplTempFileObject-only storage properties.
fn spl_temp_file_object_properties() -> Vec<ClassProperty> {
    vec![
        protected_storage_property("tempMaxMemory", TypeExpr::Int),
        protected_storage_property("tempBuffer", TypeExpr::Str),
        protected_storage_property("tempPosition", TypeExpr::Int),
        protected_storage_property("tempSpilled", TypeExpr::Bool),
    ]
}

/// Builds directory iterator storage properties shared by directory subclasses.
fn directory_iterator_properties() -> Vec<ClassProperty> {
    vec![
        protected_storage_property("directory", TypeExpr::Str),
        protected_storage_property("entries", array_type()),
        protected_storage_property("position", TypeExpr::Int),
        protected_storage_property("fsFlags", TypeExpr::Int),
        protected_storage_property("entriesArePathnames", TypeExpr::Bool),
        // php lists these two in var_dump/print_r alongside SplFileInfo's pathName/fileName.
        storage_property_default("glob", TypeExpr::Bool, bool_expr(false)),
        storage_property_default("subPathName", TypeExpr::Str, string_expr("")),
    ]
}

/// Builds GlobIterator storage properties.
fn glob_iterator_properties() -> Vec<ClassProperty> {
    vec![protected_storage_property("pattern", TypeExpr::Str)]
}

/// Builds RecursiveCachingIterator storage properties.
fn recursive_caching_iterator_properties() -> Vec<ClassProperty> {
    vec![storage_property("recursiveInner", named_type("RecursiveIterator"))]
}

/// Builds SplFileInfo methods.
fn spl_file_info_methods() -> Vec<ClassMethod> {
    vec![
        method_with_body(
            "__construct",
            vec![param("filename", TypeExpr::Str)],
            Some(TypeExpr::Void),
            spl_file_info_construct_body(),
        ),
        method_with_body("__toString", Vec::new(), Some(TypeExpr::Str), return_body(file_path_expr())),
        method_with_body("getPath", Vec::new(), Some(TypeExpr::Str), return_body(function_call("dirname", vec![file_path_arg_expr()]))),
        method_with_body("getFilename", Vec::new(), Some(TypeExpr::Str), return_body(function_call("basename", vec![file_path_arg_expr()]))),
        method_with_body(
            "getExtension",
            Vec::new(),
            Some(TypeExpr::Str),
            return_body(function_call("pathinfo", vec![file_path_arg_expr(), int_expr(4)])),
        ),
        method_with_body(
            "getBasename",
            vec![param_default("suffix", TypeExpr::Str, string_expr(""))],
            Some(TypeExpr::Str),
            return_body(function_call("basename", vec![file_path_arg_expr(), var_expr("suffix")])),
        ),
        method_with_body("getPathname", Vec::new(), Some(TypeExpr::Str), return_body(file_path_expr())),
        method_with_body("getPerms", Vec::new(), Some(mixed_type()), stat_method_body("fileperms", "getPerms")),
        method_with_body("getInode", Vec::new(), Some(mixed_type()), stat_method_body("fileinode", "getInode")),
        method_with_body("getSize", Vec::new(), Some(TypeExpr::Int), stat_method_body("filesize", "getSize")),
        method_with_body("getOwner", Vec::new(), Some(mixed_type()), stat_method_body("fileowner", "getOwner")),
        method_with_body("getGroup", Vec::new(), Some(mixed_type()), stat_method_body("filegroup", "getGroup")),
        method_with_body("getATime", Vec::new(), Some(mixed_type()), stat_method_body("fileatime", "getATime")),
        method_with_body("getMTime", Vec::new(), Some(TypeExpr::Int), stat_method_body("filemtime", "getMTime")),
        method_with_body("getCTime", Vec::new(), Some(mixed_type()), stat_method_body("filectime", "getCTime")),
        method_with_body("getType", Vec::new(), Some(mixed_type()), return_body(function_call("filetype", vec![file_path_arg_expr()]))),
        method_with_body("isWritable", Vec::new(), Some(TypeExpr::Bool), return_body(function_call("is_writable", vec![file_path_arg_expr()]))),
        method_with_body("isWriteable", Vec::new(), Some(TypeExpr::Bool), return_body(function_call("is_writeable", vec![file_path_arg_expr()]))),
        method_with_body("isReadable", Vec::new(), Some(TypeExpr::Bool), return_body(function_call("is_readable", vec![file_path_arg_expr()]))),
        method_with_body("isExecutable", Vec::new(), Some(TypeExpr::Bool), return_body(function_call("is_executable", vec![file_path_arg_expr()]))),
        method_with_body("isFile", Vec::new(), Some(TypeExpr::Bool), return_body(function_call("is_file", vec![file_path_arg_expr()]))),
        method_with_body("isDir", Vec::new(), Some(TypeExpr::Bool), return_body(function_call("is_dir", vec![file_path_arg_expr()]))),
        method_with_body("isLink", Vec::new(), Some(TypeExpr::Bool), return_body(function_call("is_link", vec![file_path_arg_expr()]))),
        method_with_body("getLinkTarget", Vec::new(), Some(mixed_type()), return_body(function_call("readlink", vec![file_path_arg_expr()]))),
        method_with_body("getRealPath", Vec::new(), Some(mixed_type()), return_body(function_call("realpath", vec![file_path_arg_expr()]))),
        method_with_body(
            "getFileInfo",
            vec![param_default("class", TypeExpr::Nullable(Box::new(TypeExpr::Str)), null_expr())],
            Some(named_type("SplFileInfo")),
            return_body(new_dynamic_object_expr(
                null_coalesce_expr(var_expr("class"), property_access(this_expr(), "infoClass")),
                "SplFileInfo",
                "SplFileInfo",
                vec![file_path_arg_expr()],
            )),
        ),
        method_with_body(
            "getPathInfo",
            vec![param_default("class", TypeExpr::Nullable(Box::new(TypeExpr::Str)), null_expr())],
            Some(named_type("SplFileInfo")),
            return_body(new_dynamic_object_expr(
                null_coalesce_expr(var_expr("class"), property_access(this_expr(), "infoClass")),
                "SplFileInfo",
                "SplFileInfo",
                vec![function_call("dirname", vec![file_path_arg_expr()])],
            )),
        ),
        method_with_body(
            "openFile",
            vec![
                param_default("mode", TypeExpr::Str, string_expr("r")),
                param_default("useIncludePath", TypeExpr::Bool, bool_expr(false)),
                param_default("context", mixed_type(), null_expr()),
            ],
            Some(named_type("SplFileObject")),
            return_body(new_dynamic_object_expr(
                property_access(this_expr(), "fileClass"),
                "SplFileObject",
                "SplFileObject",
                vec![
                    file_path_arg_expr(),
                    var_expr("mode"),
                    var_expr("useIncludePath"),
                    var_expr("context"),
                ],
            )),
        ),
        method_with_body(
            "setFileClass",
            vec![param_default("class", TypeExpr::Str, string_expr("SplFileObject"))],
            Some(TypeExpr::Void),
            vec![
                if_stmt(
                    crate::synthetic_class::e_not(function_call(
                        "is_a",
                        vec![
                            var_expr("class"),
                            string_expr("SplFileObject"),
                            bool_expr(true),
                        ],
                    )),
                    vec![crate::synthetic_class::s_throw(crate::synthetic_class::e_new(
                        "TypeError",
                        vec![crate::synthetic_class::e_concat_all(vec![
                            string_expr("SplFileInfo::setFileClass(): Argument #1 ($class) must be a class name derived from SplFileObject, "),
                            var_expr("class"),
                            string_expr(" given"),
                        ])],
                    ))],
                    None,
                ),
                property_assign_stmt(this_expr(), "fileClass", var_expr("class")),
            ],
        ),
        method_with_body(
            "setInfoClass",
            vec![param_default("class", TypeExpr::Str, string_expr("SplFileInfo"))],
            Some(TypeExpr::Void),
            vec![
                if_stmt(
                    crate::synthetic_class::e_not(function_call(
                        "is_a",
                        vec![
                            var_expr("class"),
                            string_expr("SplFileInfo"),
                            bool_expr(true),
                        ],
                    )),
                    vec![crate::synthetic_class::s_throw(crate::synthetic_class::e_new(
                        "TypeError",
                        vec![crate::synthetic_class::e_concat_all(vec![
                            string_expr("SplFileInfo::setInfoClass(): Argument #1 ($class) must be a class name derived from SplFileInfo, "),
                            var_expr("class"),
                            string_expr(" given"),
                        ])],
                    ))],
                    None,
                ),
                property_assign_stmt(this_expr(), "infoClass", var_expr("class")),
            ],
        ),
    ]
}

/// Builds SplFileObject methods.
fn spl_file_object_methods() -> Vec<ClassMethod> {
    vec![
        method_with_body(
            "__construct",
            vec![
                param("filename", TypeExpr::Str),
                param_default("mode", TypeExpr::Str, string_expr("r")),
                param_default("useIncludePath", TypeExpr::Bool, bool_expr(false)),
                param_default("context", mixed_type(), null_expr()),
            ],
            Some(TypeExpr::Void),
            spl_file_object_construct_body(var_expr("filename"), var_expr("mode")),
        ),
        method_with_body("current", Vec::new(), Some(mixed_type()), spl_file_object_current_body()),
        method_with_body("key", Vec::new(), Some(mixed_type()), return_body(file_line_number_expr())),
        method_with_body("next", Vec::new(), Some(TypeExpr::Void), spl_file_object_next_body()),
        method_with_body("rewind", Vec::new(), Some(TypeExpr::Void), spl_file_object_rewind_body()),
        method_with_body("valid", Vec::new(), Some(TypeExpr::Bool), spl_file_object_valid_body()),
        method_with_body("eof", Vec::new(), Some(TypeExpr::Bool), return_body(function_call("feof", vec![file_stream_expr()]))),
        method_with_body("fgets", Vec::new(), Some(mixed_type()), spl_file_object_fgets_body()),
        // `SplFileObject::getCurrentLine` is PHP's alias of `fgets`: it returns the current line and
        // advances to the next one.
        method_with_body("getCurrentLine", Vec::new(), Some(mixed_type()), spl_file_object_get_current_line_body()),
        method_with_body(
            "fgetc",
            Vec::new(),
            Some(mixed_type()),
            vec![
                assign_stmt("__ch", function_call("fgetc", vec![file_stream_expr()])),
                // php advances the line number when fgetc() consumes a newline.
                if_stmt(
                    binary_expr(var_expr("__ch"), BinOp::StrictEq, string_expr("\n")),
                    vec![property_assign_stmt(
                        this_expr(),
                        "lineNumber",
                        binary_expr(file_line_number_expr(), BinOp::Add, int_expr(1)),
                    )],
                    None,
                ),
                return_stmt(var_expr("__ch")),
            ],
        ),
        method_with_body(
            "fread",
            vec![param("length", TypeExpr::Int)],
            Some(TypeExpr::Str),
            return_body(function_call("fread", vec![file_stream_expr(), var_expr("length")])),
        ),
        method_with_body(
            "fwrite",
            vec![
                param("data", TypeExpr::Str),
                param_default("length", TypeExpr::Nullable(Box::new(TypeExpr::Int)), null_expr()),
            ],
            Some(TypeExpr::Int),
            spl_file_object_fwrite_body(),
        ),
        method_with_body("fflush", Vec::new(), Some(TypeExpr::Bool), return_body(function_call("fflush", vec![file_stream_expr()]))),
        method_with_body("flock", vec![param("operation", TypeExpr::Int)], Some(TypeExpr::Bool), return_body(function_call("flock", vec![file_stream_expr(), var_expr("operation")]))),
        method_with_body("ftruncate", vec![param("size", TypeExpr::Int)], Some(TypeExpr::Bool), spl_file_object_ftruncate_body()),
        method_with_body("fstat", Vec::new(), Some(mixed_type()), return_body(function_call("fstat", vec![file_stream_expr()]))),
        method_with_body("ftell", Vec::new(), Some(TypeExpr::Int), return_body(function_call("ftell", vec![file_stream_expr()]))),
        method_with_body(
            "fseek",
            vec![
                param("offset", TypeExpr::Int),
                param_default("whence", TypeExpr::Int, int_expr(0)),
            ],
            Some(TypeExpr::Int),
            spl_file_object_fseek_body(),
        ),
        method_with_body(
            "seek",
            vec![param("line", TypeExpr::Int)],
            Some(TypeExpr::Void),
            vec![
                // php rejects a negative line before moving the cursor.
                if_stmt(
                    binary_expr(var_expr("line"), BinOp::Lt, int_expr(0)),
                    vec![throw_stmt(new_object_expr(
                        "ValueError",
                        vec![string_expr(
                            "SplFileObject::seek(): Argument #1 ($line) must be greater than or equal to 0",
                        )],
                    ))],
                    None,
                ),
                // Reposition via the class's own rewind()/fgets() so the temp-file buffer
                // variant (which keeps its cursor in tempPosition, not a stream) works too:
                // rewind, discard `line` lines, then land on the requested line number.
                expr_stmt(method_call(this_expr(), "rewind", Vec::new())),
                assign_stmt("__skip", int_expr(0)),
                while_stmt(
                    binary_expr(var_expr("__skip"), BinOp::Lt, var_expr("line")),
                    vec![
                        expr_stmt(method_call(this_expr(), "fgets", Vec::new())),
                        assign_stmt(
                            "__skip",
                            binary_expr(var_expr("__skip"), BinOp::Add, int_expr(1)),
                        ),
                    ],
                ),
                property_assign_stmt(
                    this_expr(),
                    "lineNumber",
                    crate::synthetic_class::e_ternary(
                        binary_expr(var_expr("line"), BinOp::Gt, count_expr(file_lines_expr())),
                        count_expr(file_lines_expr()),
                        var_expr("line"),
                    ),
                ),
            ],
        ),
        method_with_body("getFlags", Vec::new(), Some(TypeExpr::Int), return_body(file_object_flags_expr())),
        method_with_body("setFlags", vec![param("flags", TypeExpr::Int)], Some(TypeExpr::Void), vec![property_assign_stmt(this_expr(), "flags", var_expr("flags"))]),
        method_with_body("getMaxLineLen", Vec::new(), Some(TypeExpr::Int), return_body(property_access(this_expr(), "maxLineLen"))),
        method_with_body(
            "setMaxLineLen",
            vec![param("maxLength", TypeExpr::Int)],
            Some(TypeExpr::Void),
            vec![
                // php rejects a negative maximum line length before storing it.
                if_stmt(
                    binary_expr(var_expr("maxLength"), BinOp::Lt, int_expr(0)),
                    vec![throw_stmt(new_object_expr(
                        "ValueError",
                        vec![string_expr(
                            "SplFileObject::setMaxLineLen(): Argument #1 ($maxLength) must be greater than or equal to 0",
                        )],
                    ))],
                    None,
                ),
                property_assign_stmt(this_expr(), "maxLineLen", var_expr("maxLength")),
            ],
        ),
        method_with_body(
            "setCsvControl",
            vec![
                param_default("separator", TypeExpr::Str, string_expr(",")),
                param_default("enclosure", TypeExpr::Str, string_expr("\"")),
                param_default("escape", TypeExpr::Str, string_expr(CSV_CONTROL_UNSET)),
            ],
            Some(TypeExpr::Void),
            spl_file_object_set_csv_control_body(),
        ),
        method_with_body("getCsvControl", Vec::new(), Some(array_type()), spl_file_object_get_csv_control_body()),
        method_with_body(
            "fgetcsv",
            vec![
                param_default("separator", TypeExpr::Str, string_expr(CSV_CONTROL_UNSET)),
                param_default("enclosure", TypeExpr::Str, string_expr(CSV_CONTROL_UNSET)),
                param_default("escape", TypeExpr::Str, string_expr(CSV_CONTROL_UNSET)),
            ],
            Some(mixed_type()),
            spl_file_object_fgetcsv_body(),
        ),
        method_with_body(
            "fputcsv",
            vec![
                // php coerces every field to a string, so a heterogeneous array of scalars is
                // accepted; the body casts each element.
                param("fields", mixed_type()),
                param_default("separator", TypeExpr::Str, string_expr(",")),
                param_default("enclosure", TypeExpr::Str, string_expr("\"")),
                param_default("escape", TypeExpr::Str, string_expr("\\")),
                param_default("eol", TypeExpr::Str, string_expr("\n")),
            ],
            Some(TypeExpr::Int),
            spl_file_object_fputcsv_body(),
        ),
        method_with_body(
            "fpassthru",
            Vec::new(),
            Some(TypeExpr::Int),
            return_body(function_call("fpassthru", vec![file_stream_expr()])),
        ),
        method_with_body(
            "fscanf",
            vec![param("format", TypeExpr::Str)],
            Some(mixed_type()),
            vec![
                assign_stmt("line", function_call("fgets", vec![file_stream_expr()])),
                if_stmt(
                    binary_expr(function_call("gettype", vec![var_expr("line")]), BinOp::StrictEq, string_expr("string")),
                    vec![
                        assign_stmt(
                            "parts",
                            function_call("explode", vec![string_expr(" "), function_call("trim", vec![var_expr("line")])]),
                        ),
                        return_stmt(expr(crate::parser::ast::ExprKind::ArrayLiteral(vec![array_access(
                            var_expr("parts"),
                            int_expr(0),
                        )]))),
                    ],
                    Some(vec![return_stmt(bool_expr(false))]),
                ),
            ],
        ),
        method_with_body("hasChildren", Vec::new(), Some(TypeExpr::Bool), return_body(bool_expr(false))),
        method_with_body(
            "getChildren",
            Vec::new(),
            Some(TypeExpr::Nullable(Box::new(named_type("RecursiveIterator")))),
            null_return_body(),
        ),
    ]
}

/// Builds SplTempFileObject methods.
fn spl_temp_file_object_methods() -> Vec<ClassMethod> {
    vec![
        method_with_body(
            "__construct",
            vec![param_default("maxMemory", TypeExpr::Int, int_expr(i64::MIN))],
            Some(TypeExpr::Void),
            spl_temp_file_object_construct_body(),
        ),
        method_with_body("eof", Vec::new(), Some(TypeExpr::Bool), spl_temp_file_object_eof_body()),
        method_with_body("fgets", Vec::new(), Some(mixed_type()), spl_temp_file_object_fgets_body()),
        method_with_body(
            "fputcsv",
            vec![
                param("fields", mixed_type()),
                param_default("separator", TypeExpr::Str, string_expr(",")),
                param_default("enclosure", TypeExpr::Str, string_expr("\"")),
                param_default("escape", TypeExpr::Str, string_expr("\\")),
                param_default("eol", TypeExpr::Str, string_expr("\n")),
            ],
            Some(TypeExpr::Int),
            spl_temp_file_object_fputcsv_body(),
        ),
        method_with_body("fgetc", Vec::new(), Some(mixed_type()), spl_temp_file_object_fgetc_body()),
        method_with_body(
            "fread",
            vec![param("length", TypeExpr::Int)],
            Some(TypeExpr::Str),
            spl_temp_file_object_fread_body(),
        ),
        method_with_body(
            "fwrite",
            vec![
                param("data", TypeExpr::Str),
                param_default("length", TypeExpr::Nullable(Box::new(TypeExpr::Int)), null_expr()),
            ],
            Some(TypeExpr::Int),
            spl_temp_file_object_fwrite_body(),
        ),
        method_with_body("fflush", Vec::new(), Some(TypeExpr::Bool), spl_temp_file_object_fflush_body()),
        method_with_body("ftruncate", vec![param("size", TypeExpr::Int)], Some(TypeExpr::Bool), spl_temp_file_object_ftruncate_body()),
        method_with_body("fstat", Vec::new(), Some(mixed_type()), spl_temp_file_object_fstat_body()),
        method_with_body("ftell", Vec::new(), Some(TypeExpr::Int), spl_temp_file_object_ftell_body()),
        method_with_body(
            "fseek",
            vec![
                param("offset", TypeExpr::Int),
                param_default("whence", TypeExpr::Int, int_expr(0)),
            ],
            Some(TypeExpr::Int),
            spl_temp_file_object_fseek_body(),
        ),
        method_with_body("rewind", Vec::new(), Some(TypeExpr::Void), spl_temp_file_object_rewind_body()),
        protected_method_with_body(
            "__elephcSpillToFile",
            Vec::new(),
            Some(TypeExpr::Void),
            spl_temp_file_object_spill_body(),
        ),
    ]
}

/// Prepends the "Object not initialized" guard to a DirectoryIterator method body.
///
/// PHP raises this Error when any iterator method runs before the constructor initialized
/// the internal state; the synthetic `position` property stays uninitialized in exactly that
/// case, and `isset()` on an uninitialized typed property is false.
fn directory_guarded_body(body: Vec<Stmt>) -> Vec<Stmt> {
    let mut out = vec![crate::synthetic_class::s_if(
        crate::synthetic_class::e_not(function_call(
            "isset",
            vec![property_access(this_expr(), "position")],
        )),
        vec![crate::synthetic_class::s_throw(crate::synthetic_class::e_new(
            "Error",
            vec![string_expr("Object not initialized")],
        ))],
        Vec::new(),
        None,
    )];
    out.extend(body);
    out
}

/// Builds DirectoryIterator methods.
fn directory_iterator_methods() -> Vec<ClassMethod> {
    vec![
        method_with_body(
            "__construct",
            vec![param("directory", TypeExpr::Str)],
            Some(TypeExpr::Void),
            directory_construct_body(var_expr("directory"), int_expr(0), false, false, "DirectoryIterator"),
        ),
        method_with_body(
            "current",
            Vec::new(),
            Some(mixed_type()),
            return_body(this_expr()),
        ),
        method_with_body("key", Vec::new(), Some(mixed_type()), directory_guarded_body(return_body(directory_position_expr()))),
        method_with_body("next", Vec::new(), Some(TypeExpr::Void), directory_guarded_body(directory_next_body())),
        method_with_body("rewind", Vec::new(), Some(TypeExpr::Void), directory_guarded_body(directory_rewind_body())),
        method_with_body("seek", vec![param("offset", TypeExpr::Int)], Some(TypeExpr::Void), directory_guarded_body(directory_seek_body())),
        method_with_body("valid", Vec::new(), Some(TypeExpr::Bool), directory_guarded_body(directory_valid_body())),
        method_with_body("isDot", Vec::new(), Some(TypeExpr::Bool), directory_guarded_body(return_body(directory_is_dot_expr()))),
        method_with_body("__toString", Vec::new(), Some(TypeExpr::Str), return_body(function_call("basename", vec![file_path_arg_expr()]))),
        protected_method_with_body("__elephcRefreshPath", Vec::new(), Some(TypeExpr::Void), directory_refresh_path_body()),
    ]
}

/// Builds FilesystemIterator methods.
fn filesystem_iterator_methods() -> Vec<ClassMethod> {
    vec![
        method_with_body(
            "__construct",
            vec![
                param("directory", TypeExpr::Str),
                param_default("flags", TypeExpr::Int, int_expr(FS_SKIP_DOTS)),
            ],
            Some(TypeExpr::Void),
            directory_construct_body(
                var_expr("directory"),
                var_expr("flags"),
                true,
                false,
                "FilesystemIterator",
            ),
        ),
        method_with_body("current", Vec::new(), Some(mixed_type()), filesystem_current_body()),
        method_with_body("key", Vec::new(), Some(mixed_type()), filesystem_key_body()),
        method_with_body("getFlags", Vec::new(), Some(TypeExpr::Int), return_body(filesystem_flags_expr())),
        method_with_body("setFlags", vec![param("flags", TypeExpr::Int)], Some(TypeExpr::Void), filesystem_set_flags_body()),
    ]
}

/// Builds GlobIterator methods.
fn glob_iterator_methods() -> Vec<ClassMethod> {
    vec![
        method_with_body(
            "__construct",
            vec![
                param("pattern", TypeExpr::Str),
                param_default("flags", TypeExpr::Int, int_expr(FS_CURRENT_AS_FILEINFO)),
            ],
            Some(TypeExpr::Void),
            glob_iterator_construct_body(),
        ),
        method_with_body("count", Vec::new(), Some(TypeExpr::Int), return_body(count_expr(directory_entries_expr()))),
        method_with_body("setFlags", vec![param("flags", TypeExpr::Int)], Some(TypeExpr::Void), vec![property_assign_stmt(this_expr(), "fsFlags", var_expr("flags"))]),
    ]
}

/// Builds RecursiveDirectoryIterator methods.
fn recursive_directory_iterator_methods() -> Vec<ClassMethod> {
    vec![
        method_with_body(
            "__construct",
            vec![
                param("directory", TypeExpr::Str),
                param_default("flags", TypeExpr::Int, int_expr(FS_CURRENT_AS_FILEINFO)),
            ],
            Some(TypeExpr::Void),
            directory_construct_body(
                var_expr("directory"),
                var_expr("flags"),
                true,
                false,
                "RecursiveDirectoryIterator",
            ),
        ),
        method_with_body("hasChildren", Vec::new(), Some(TypeExpr::Bool), recursive_directory_has_children_body()),
        method_with_body(
            "getChildren",
            Vec::new(),
            Some(TypeExpr::Nullable(Box::new(named_type("RecursiveIterator")))),
            recursive_directory_get_children_body(),
        ),
    ]
}

/// Builds RecursiveCachingIterator methods.
fn recursive_caching_iterator_methods() -> Vec<ClassMethod> {
    vec![
        method_with_body(
            "__construct",
            vec![
                param("iterator", named_type("RecursiveIterator")),
                param_default("flags", TypeExpr::Int, int_expr(1)),
            ],
            Some(TypeExpr::Void),
            recursive_caching_construct_body(),
        ),
        method_with_body("hasChildren", Vec::new(), Some(TypeExpr::Bool), recursive_caching_has_children_body()),
        method_with_body(
            "getChildren",
            Vec::new(),
            Some(TypeExpr::Nullable(Box::new(named_type("RecursiveCachingIterator")))),
            recursive_caching_get_children_body(),
        ),
        method_with_body(
            "__elephcAssumeRecursiveIterator",
            vec![param("iterator", mixed_type())],
            Some(named_type("RecursiveIterator")),
            assume_recursive_iterator_body("RecursiveCachingIterator::__construct()"),
        ),
    ]
}

/// Builds a protected synthetic method.
fn protected_method_with_body(
    name: &str,
    params: Vec<(String, Option<TypeExpr>, Option<Expr>, bool)>,
    return_type: Option<TypeExpr>,
    body: Vec<Stmt>,
) -> ClassMethod {
    let mut method = method_with_body(name, params, return_type, body);
    method.visibility = Visibility::Protected;
    method
}

/// Returns `$this->path`.
fn file_path_expr() -> Expr {
    property_access(this_expr(), "path")
}

/// Returns a copied `$this->path` for filesystem builtins that may consume string temporaries.
fn file_path_arg_expr() -> Expr {
    string_copy_expr(file_path_expr())
}

/// Builds the body of one SplFileInfo stat accessor.
///
/// php runs the stat through the class and raises a catchable
/// `RuntimeException: SplFileInfo::{method}(): stat failed for {path}` when it fails; the
/// plain `file{...}` builtins answer `false` with a warning instead, so the synthetic body
/// bridges the two. `method` is spelled in the message even when the receiver is a subclass
/// (php names the declaring class) — which the corpus asserts verbatim.
fn stat_method_body(builtin: &str, method: &str) -> Vec<Stmt> {
    vec![
        assign_stmt("result", function_call(builtin, vec![file_path_arg_expr()])),
        if_stmt(
            binary_expr(var_expr("result"), BinOp::StrictEq, bool_expr(false)),
            vec![crate::synthetic_class::s_throw(crate::synthetic_class::e_new(
                "RuntimeException",
                vec![binary_expr(
                    binary_expr(
                        string_expr(&format!("SplFileInfo::{method}(): stat failed for ")),
                        BinOp::Concat,
                        file_path_expr(),
                    ),
                    BinOp::Concat,
                    string_expr(""),
                )],
            ))],
            None,
        ),
        return_stmt(var_expr("result")),
    ]
}

/// Returns `$this->backingPath`.
fn file_backing_path_expr() -> Expr {
    property_access(this_expr(), "backingPath")
}

/// Returns a copied `$this->backingPath` for stream-backed file storage.
fn file_backing_path_arg_expr() -> Expr {
    string_copy_expr(file_backing_path_expr())
}

/// Builds a string copy expression by concatenating an empty string.
fn string_copy_expr(value: Expr) -> Expr {
    binary_expr(value, BinOp::Concat, string_expr(""))
}

/// Returns `$this->lines`.
fn file_lines_expr() -> Expr {
    property_access(this_expr(), "lines")
}

/// Returns `$this->lineNumber`.
fn file_line_number_expr() -> Expr {
    property_access(this_expr(), "lineNumber")
}

/// Returns `$this->flags` for SplFileObject.
fn file_object_flags_expr() -> Expr {
    property_access(this_expr(), "flags")
}

/// Returns `$this->stream` for SplFileObject.
fn file_stream_expr() -> Expr {
    property_access(this_expr(), "stream")
}

/// Returns `$this->tempMaxMemory` for SplTempFileObject.
fn temp_max_memory_expr() -> Expr {
    property_access(this_expr(), "tempMaxMemory")
}

/// Returns `$this->tempBuffer` for SplTempFileObject.
fn temp_buffer_expr() -> Expr {
    property_access(this_expr(), "tempBuffer")
}

/// Returns a copied `$this->tempBuffer` for string builtins that may consume temporaries.
fn temp_buffer_arg_expr() -> Expr {
    string_copy_expr(temp_buffer_expr())
}

/// Returns `$this->tempPosition` for SplTempFileObject.
fn temp_position_expr() -> Expr {
    property_access(this_expr(), "tempPosition")
}

/// Returns `$this->tempSpilled` for SplTempFileObject.
fn temp_spilled_expr() -> Expr {
    property_access(this_expr(), "tempSpilled")
}

/// Returns `$this->directory`.
fn directory_path_expr() -> Expr {
    property_access(this_expr(), "directory")
}

/// Returns `$this->entries`.
fn directory_entries_expr() -> Expr {
    property_access(this_expr(), "entries")
}

/// Returns `$this->position`.
fn directory_position_expr() -> Expr {
    property_access(this_expr(), "position")
}

/// Returns `$this->fsFlags`.
fn filesystem_flags_expr() -> Expr {
    property_access(this_expr(), "fsFlags")
}

/// Returns `$this->entriesArePathnames`.
fn entries_are_pathnames_expr() -> Expr {
    property_access(this_expr(), "entriesArePathnames")
}

/// Returns the directory entry at the current position.
fn directory_current_entry_expr() -> Expr {
    array_access(directory_entries_expr(), directory_position_expr())
}

/// Builds `$directory . "/" . $entry`.
fn path_join_expr(directory: Expr, entry: Expr) -> Expr {
    binary_expr(binary_expr(directory, BinOp::Concat, string_expr("/")), BinOp::Concat, entry)
}

/// Tests whether a flag bit is set in `flags`.
fn flag_enabled_expr(flags: Expr, bit: i64) -> Expr {
    binary_expr(
        binary_expr(flags, BinOp::BitAnd, int_expr(bit)),
        BinOp::NotEq,
        int_expr(0),
    )
}

/// Tests whether a flag mask resolves to `value`.
fn flag_mode_is_expr(flags: Expr, mask: i64, value: i64) -> Expr {
    binary_expr(
        binary_expr(flags, BinOp::BitAnd, int_expr(mask)),
        BinOp::StrictEq,
        int_expr(value),
    )
}

/// Tests whether `entry` is not "." or "..".
fn not_dot_name_expr(entry: Expr) -> Expr {
    binary_expr(
        binary_expr(entry.clone(), BinOp::StrictNotEq, string_expr(".")),
        BinOp::And,
        binary_expr(entry, BinOp::StrictNotEq, string_expr("..")),
    )
}

/// Tests whether the current directory entry is a dot entry.
fn directory_is_dot_expr() -> Expr {
    not_expr(not_dot_name_expr(function_call("basename", vec![file_path_arg_expr()])))
}

/// Returns the current file line expression.
fn file_current_line_expr() -> Expr {
    array_access(file_lines_expr(), file_line_number_expr())
}

/// Returns true when the file object is positioned at a valid line.
fn file_object_valid_expr() -> Expr {
    binary_expr(file_line_number_expr(), BinOp::Lt, count_expr(file_lines_expr()))
}

/// Tests whether an expression has PHP runtime type "array".
fn gettype_is_array_expr(value: Expr) -> Expr {
    binary_expr(
        function_call("gettype", vec![value]),
        BinOp::StrictEq,
        string_expr("array"),
    )
}

/// Builds the SplFileInfo constructor body.
fn spl_file_info_construct_body() -> Vec<Stmt> {
    vec![
        property_assign_stmt(this_expr(), "path", string_copy_expr(var_expr("filename"))),
        property_assign_stmt(this_expr(), "pathName", string_copy_expr(var_expr("filename"))),
        property_assign_stmt(
            this_expr(),
            "fileName",
            function_call("basename", vec![var_expr("filename")]),
        ),
        property_assign_stmt(this_expr(), "fileClass", string_expr("SplFileObject")),
        property_assign_stmt(this_expr(), "infoClass", string_expr("SplFileInfo")),
    ]
}

/// Builds the shared SplFileObject initialization body for a path and stream mode.
fn spl_file_object_construct_body(path: Expr, mode: Expr) -> Vec<Stmt> {
    spl_file_object_construct_body_with_backing(path.clone(), path, mode)
}

/// Builds SplFileObject initialization with separate logical and backing paths.
fn spl_file_object_construct_body_with_backing(path: Expr, backing_path: Expr, mode: Expr) -> Vec<Stmt> {
    let mut body = vec![
        // php rejects directories up front: a SplFileObject reads a file, not a listing.
        if_stmt(
            function_call("is_dir", vec![path.clone()]),
            vec![throw_stmt(new_object_expr(
                "LogicException",
                vec![string_expr("Cannot use SplFileObject with directories")],
            ))],
            None,
        ),
        property_assign_stmt(this_expr(), "fileName", function_call("basename", vec![path.clone()])),
        property_assign_stmt(this_expr(), "path", string_copy_expr(path.clone())),
        property_assign_stmt(this_expr(), "pathName", string_copy_expr(path.clone())),
        property_assign_stmt(this_expr(), "backingPath", string_copy_expr(backing_path.clone())),
        property_assign_stmt(this_expr(), "openMode", string_copy_expr(mode.clone())),
        property_assign_stmt(
            this_expr(),
            "stream",
            function_call("fopen", vec![string_copy_expr(backing_path.clone()), mode]),
        ),
        property_assign_stmt(this_expr(), "fileClass", string_expr("SplFileObject")),
        property_assign_stmt(this_expr(), "infoClass", string_expr("SplFileInfo")),
        property_assign_stmt(this_expr(), "lineNumber", int_expr(0)),
        property_assign_stmt(this_expr(), "flags", int_expr(0)),
        property_assign_stmt(this_expr(), "delimiter", string_expr(",")),
        property_assign_stmt(this_expr(), "enclosure", string_expr("\"")),
        property_assign_stmt(this_expr(), "escape", string_expr("\\")),
        property_assign_stmt(this_expr(), "__elephcCsvEscapeSet", bool_expr(false)),
        property_assign_stmt(this_expr(), "maxLineLen", int_expr(0)),
    ];
    body.extend(file_object_load_lines_body(string_copy_expr(backing_path)));
    body
}

/// Builds statements that reload SplFileObject line storage from a filesystem path.
fn file_object_load_lines_body(path: Expr) -> Vec<Stmt> {
    vec![
        property_assign_stmt(this_expr(), "lines", empty_array_expr()),
        foreach_stmt(
            function_call("file", vec![path]),
            None,
            "line",
            vec![property_array_push_stmt(this_expr(), "lines", var_expr("line"))],
        ),
    ]
}

/// Builds the SplTempFileObject constructor body.
fn spl_temp_file_object_construct_body() -> Vec<Stmt> {
    let body = vec![
        // php's rule: an omitted argument yields "php://temp", a negative one "php://memory",
        // and an explicit non-negative one "php://temp/maxmemory:N" (i64::MIN marks "omitted").
        if_stmt(
            binary_expr(var_expr("maxMemory"), BinOp::StrictEq, int_expr(i64::MIN)),
            vec![assign_stmt("path", string_expr("php://temp"))],
            Some(vec![if_stmt(
                binary_expr(var_expr("maxMemory"), BinOp::Lt, int_expr(0)),
                vec![assign_stmt("path", string_expr("php://memory"))],
                Some(vec![assign_stmt(
                    "path",
                    binary_expr(string_expr("php://temp/maxmemory:"), BinOp::Concat, var_expr("maxMemory")),
                )]),
            )]),
        ),
        property_assign_stmt(this_expr(), "path", string_copy_expr(var_expr("path"))),
        property_assign_stmt(this_expr(), "pathName", string_copy_expr(var_expr("path"))),
        property_assign_stmt(this_expr(), "fileName", string_copy_expr(var_expr("path"))),
        property_assign_stmt(this_expr(), "openMode", string_expr("wb")),
        property_assign_stmt(this_expr(), "backingPath", string_expr("")),
        property_assign_stmt(this_expr(), "stream", null_expr()),
        property_assign_stmt(this_expr(), "lines", empty_array_expr()),
        property_assign_stmt(this_expr(), "fileClass", string_expr("SplFileObject")),
        property_assign_stmt(this_expr(), "infoClass", string_expr("SplFileInfo")),
        property_assign_stmt(this_expr(), "lineNumber", int_expr(0)),
        property_assign_stmt(this_expr(), "flags", int_expr(0)),
        property_assign_stmt(this_expr(), "delimiter", string_expr(",")),
        property_assign_stmt(this_expr(), "enclosure", string_expr("\"")),
        property_assign_stmt(this_expr(), "escape", string_expr("\\")),
        property_assign_stmt(this_expr(), "__elephcCsvEscapeSet", bool_expr(false)),
        property_assign_stmt(this_expr(), "maxLineLen", int_expr(0)),
        property_assign_stmt(
            this_expr(),
            "tempMaxMemory",
            crate::synthetic_class::e_ternary(
                binary_expr(var_expr("maxMemory"), BinOp::StrictEq, int_expr(i64::MIN)),
                int_expr(2_097_152),
                var_expr("maxMemory"),
            ),
        ),
        property_assign_stmt(this_expr(), "tempBuffer", string_expr("")),
        property_assign_stmt(this_expr(), "tempPosition", int_expr(0)),
        property_assign_stmt(this_expr(), "tempSpilled", bool_expr(false)),
    ];
    body
}

/// Builds SplTempFileObject eof() with memory-buffer and spilled-stream paths.
fn spl_temp_file_object_eof_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            temp_spilled_expr(),
            return_body(function_call("feof", vec![file_stream_expr()])),
            None,
        ),
        return_stmt(binary_expr(
            temp_position_expr(),
            BinOp::GtEq,
            function_call("strlen", vec![temp_buffer_arg_expr()]),
        )),
    ]
}

/// Builds SplTempFileObject fgets() over the memory buffer until spill occurs.
fn spl_temp_file_object_fgets_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            temp_spilled_expr(),
            return_body(function_call("fgets", vec![file_stream_expr()])),
            None,
        ),
        assign_stmt("line", string_expr("")),
        while_stmt(
            binary_expr(
                temp_position_expr(),
                BinOp::Lt,
                function_call("strlen", vec![temp_buffer_arg_expr()]),
            ),
            vec![
                assign_stmt(
                    "ch",
                    function_call("substr", vec![temp_buffer_arg_expr(), temp_position_expr(), int_expr(1)]),
                ),
                property_assign_stmt(
                    this_expr(),
                    "tempPosition",
                    binary_expr(temp_position_expr(), BinOp::Add, int_expr(1)),
                ),
                assign_stmt("line", binary_expr(var_expr("line"), BinOp::Concat, var_expr("ch"))),
                if_stmt(
                    binary_expr(var_expr("ch"), BinOp::StrictEq, string_expr("\n")),
                    spl_temp_file_object_return_line_body(),
                    None,
                ),
            ],
        ),
        if_stmt(
            binary_expr(function_call("strlen", vec![var_expr("line")]), BinOp::Gt, int_expr(0)),
            vec![property_assign_stmt(
                this_expr(),
                "lineNumber",
                binary_expr(file_line_number_expr(), BinOp::Add, int_expr(1)),
            )],
            None,
        ),
        return_stmt(var_expr("line")),
    ]
}

/// Builds statements that increment the line number and return `$line`.
fn spl_temp_file_object_return_line_body() -> Vec<Stmt> {
    vec![
        property_assign_stmt(
            this_expr(),
            "lineNumber",
            binary_expr(file_line_number_expr(), BinOp::Add, int_expr(1)),
        ),
        return_stmt(var_expr("line")),
    ]
}

/// Builds SplTempFileObject fgetc() over the memory buffer until spill occurs.
fn spl_temp_file_object_fgetc_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            temp_spilled_expr(),
            vec![
                assign_stmt("ch", function_call("fgetc", vec![file_stream_expr()])),
                if_stmt(
                    binary_expr(var_expr("ch"), BinOp::StrictEq, string_expr("\n")),
                    vec![property_assign_stmt(
                        this_expr(),
                        "lineNumber",
                        binary_expr(file_line_number_expr(), BinOp::Add, int_expr(1)),
                    )],
                    None,
                ),
                return_stmt(var_expr("ch")),
            ],
            None,
        ),
        if_stmt(
            binary_expr(
                temp_position_expr(),
                BinOp::GtEq,
                function_call("strlen", vec![temp_buffer_arg_expr()]),
            ),
            return_body(bool_expr(false)),
            None,
        ),
        assign_stmt(
            "ch",
            function_call("substr", vec![temp_buffer_arg_expr(), temp_position_expr(), int_expr(1)]),
        ),
        property_assign_stmt(
            this_expr(),
            "tempPosition",
            binary_expr(temp_position_expr(), BinOp::Add, int_expr(1)),
        ),
        if_stmt(
            binary_expr(var_expr("ch"), BinOp::StrictEq, string_expr("\n")),
            vec![property_assign_stmt(
                this_expr(),
                "lineNumber",
                binary_expr(file_line_number_expr(), BinOp::Add, int_expr(1)),
            )],
            None,
        ),
        return_stmt(var_expr("ch")),
    ]
}

/// Builds SplTempFileObject fread() with memory-buffer slicing before spill.
fn spl_temp_file_object_fread_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            temp_spilled_expr(),
            return_body(function_call("fread", vec![file_stream_expr(), var_expr("length")])),
            None,
        ),
        assign_stmt(
            "chunk",
            function_call("substr", vec![temp_buffer_arg_expr(), temp_position_expr(), var_expr("length")]),
        ),
        property_assign_stmt(
            this_expr(),
            "tempPosition",
            binary_expr(
                temp_position_expr(),
                BinOp::Add,
                function_call("strlen", vec![var_expr("chunk")]),
            ),
        ),
        return_stmt(var_expr("chunk")),
    ]
}

/// Builds SplTempFileObject fwrite() with threshold-based spill to a temp file.
fn spl_temp_file_object_fwrite_body() -> Vec<Stmt> {
    let mut body = vec![
        fwrite_length_clamp_stmt(),
        if_stmt(
            temp_spilled_expr(),
            spl_temp_file_object_spilled_fwrite_body(),
            None,
        ),
        assign_stmt("bytes", function_call("strlen", vec![var_expr("data")])),
        assign_stmt("writeEnd", binary_expr(temp_position_expr(), BinOp::Add, var_expr("bytes"))),
        assign_stmt("tail", string_expr("")),
        if_stmt(
            binary_expr(
                var_expr("writeEnd"),
                BinOp::Lt,
                function_call("strlen", vec![temp_buffer_arg_expr()]),
            ),
            vec![assign_stmt(
                "tail",
                function_call("substr", vec![temp_buffer_arg_expr(), var_expr("writeEnd")]),
            )],
            None,
        ),
        property_assign_stmt(
            this_expr(),
            "tempBuffer",
            binary_expr(
                binary_expr(
                    function_call("substr", vec![temp_buffer_arg_expr(), int_expr(0), temp_position_expr()]),
                    BinOp::Concat,
                    var_expr("data"),
                ),
                BinOp::Concat,
                var_expr("tail"),
            ),
        ),
        property_assign_stmt(this_expr(), "tempPosition", var_expr("writeEnd")),
    ];
    body.extend(spl_temp_file_object_reload_lines_from_buffer_body());
    body.push(if_stmt(
        spl_temp_file_object_should_spill_expr(),
        vec![expr_stmt(method_call(this_expr(), "__elephcSpillToFile", Vec::new()))],
        None,
    ));
    body.push(return_stmt(var_expr("bytes")));
    body
}

/// Builds the spilled-stream fwrite() branch for SplTempFileObject.
fn spl_temp_file_object_spilled_fwrite_body() -> Vec<Stmt> {
    let mut body = vec![assign_stmt(
        "bytes",
        function_call("fwrite", vec![file_stream_expr(), var_expr("data")]),
    )];
    body.extend(file_object_load_lines_body(file_backing_path_arg_expr()));
    body.push(return_stmt(var_expr("bytes")));
    body
}

/// Builds SplTempFileObject fflush() with no-op success for memory-only storage.
fn spl_temp_file_object_fflush_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            temp_spilled_expr(),
            return_body(function_call("fflush", vec![file_stream_expr()])),
            None,
        ),
        return_stmt(bool_expr(true)),
    ]
}

/// Builds SplTempFileObject ftruncate() with memory-buffer truncation before spill.
fn spl_temp_file_object_ftruncate_body() -> Vec<Stmt> {
    let mut body = vec![
        if_stmt(
            temp_spilled_expr(),
            spl_temp_file_object_spilled_ftruncate_body(),
            None,
        ),
        if_stmt(
            binary_expr(var_expr("size"), BinOp::Lt, function_call("strlen", vec![temp_buffer_arg_expr()])),
            vec![property_assign_stmt(
                this_expr(),
                "tempBuffer",
                function_call("substr", vec![temp_buffer_arg_expr(), int_expr(0), var_expr("size")]),
            )],
            None,
        ),
        if_stmt(
            binary_expr(temp_position_expr(), BinOp::Gt, var_expr("size")),
            vec![property_assign_stmt(this_expr(), "tempPosition", var_expr("size"))],
            None,
        ),
    ];
    body.extend(spl_temp_file_object_reload_lines_from_buffer_body());
    body.push(return_stmt(bool_expr(true)));
    body
}

/// Builds the spilled-stream ftruncate() branch for SplTempFileObject.
fn spl_temp_file_object_spilled_ftruncate_body() -> Vec<Stmt> {
    let mut body = vec![assign_stmt(
        "ok",
        function_call("ftruncate", vec![file_stream_expr(), var_expr("size")]),
    )];
    body.extend(file_object_load_lines_body(file_backing_path_arg_expr()));
    body.push(return_stmt(var_expr("ok")));
    body
}

/// Builds SplTempFileObject fstat() with a small memory-backed stat array before spill.
fn spl_temp_file_object_fstat_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            temp_spilled_expr(),
            return_body(function_call("fstat", vec![file_stream_expr()])),
            None,
        ),
        assign_stmt("size", function_call("strlen", vec![temp_buffer_arg_expr()])),
        return_stmt(spl_temp_file_object_memory_fstat_expr()),
    ]
}

/// Builds a PHP-like fstat array for memory-backed SplTempFileObject storage.
fn spl_temp_file_object_memory_fstat_expr() -> Expr {
    expr(ExprKind::ArrayLiteralAssoc(vec![
        (int_expr(0), int_expr(0)),
        (string_expr("dev"), int_expr(0)),
        (int_expr(1), int_expr(0)),
        (string_expr("ino"), int_expr(0)),
        (int_expr(2), int_expr(0)),
        (string_expr("mode"), int_expr(0)),
        (int_expr(3), int_expr(0)),
        (string_expr("nlink"), int_expr(0)),
        (int_expr(4), int_expr(0)),
        (string_expr("uid"), int_expr(0)),
        (int_expr(5), int_expr(0)),
        (string_expr("gid"), int_expr(0)),
        (int_expr(6), int_expr(0)),
        (string_expr("rdev"), int_expr(0)),
        (int_expr(7), var_expr("size")),
        (string_expr("size"), var_expr("size")),
        (int_expr(8), int_expr(0)),
        (string_expr("atime"), int_expr(0)),
        (int_expr(9), int_expr(0)),
        (string_expr("mtime"), int_expr(0)),
        (int_expr(10), int_expr(0)),
        (string_expr("ctime"), int_expr(0)),
        (int_expr(11), int_expr(0)),
        (string_expr("blksize"), int_expr(0)),
        (int_expr(12), int_expr(0)),
        (string_expr("blocks"), int_expr(0)),
    ]))
}

/// Builds SplTempFileObject ftell() over the memory cursor until spill occurs.
fn spl_temp_file_object_ftell_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            temp_spilled_expr(),
            return_body(function_call("ftell", vec![file_stream_expr()])),
            None,
        ),
        return_stmt(temp_position_expr()),
    ]
}

/// Builds SplTempFileObject fseek() over the memory cursor until spill occurs.
fn spl_temp_file_object_fseek_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            temp_spilled_expr(),
            return_body(function_call(
                "fseek",
                vec![file_stream_expr(), var_expr("offset"), var_expr("whence")],
            )),
            None,
        ),
        if_stmt(
            binary_expr(var_expr("whence"), BinOp::StrictEq, int_expr(1)),
            vec![assign_stmt("newPosition", binary_expr(temp_position_expr(), BinOp::Add, var_expr("offset")))],
            Some(vec![if_stmt(
                binary_expr(var_expr("whence"), BinOp::StrictEq, int_expr(2)),
                vec![assign_stmt(
                    "newPosition",
                    binary_expr(
                        function_call("strlen", vec![temp_buffer_arg_expr()]),
                        BinOp::Add,
                        var_expr("offset"),
                    ),
                )],
                Some(vec![assign_stmt("newPosition", var_expr("offset"))]),
            )]),
        ),
        if_stmt(
            binary_expr(var_expr("newPosition"), BinOp::Lt, int_expr(0)),
            vec![assign_stmt("newPosition", int_expr(0))],
            None,
        ),
        property_assign_stmt(this_expr(), "tempPosition", var_expr("newPosition")),
        return_stmt(int_expr(0)),
    ]
}

/// Builds SplTempFileObject rewind() for memory and spilled-stream storage.
/// Builds SplTempFileObject fgetcsv(): materializes the memory buffer into the shared line
/// storage (so the inherited CSV parser works), honors SKIP_EMPTY, then delegates to the parent.
fn spl_temp_file_object_rewind_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            temp_spilled_expr(),
            vec![expr_stmt(function_call("rewind", vec![file_stream_expr()]))],
            None,
        ),
        property_assign_stmt(this_expr(), "tempPosition", int_expr(0)),
        property_assign_stmt(this_expr(), "lineNumber", int_expr(0)),
    ]
}

/// Builds the hidden spill helper that moves the memory buffer into a temp file.
fn spl_temp_file_object_spill_body() -> Vec<Stmt> {
    let mut body = vec![
        if_stmt(temp_spilled_expr(), vec![return_void_stmt()], None),
        property_assign_stmt(
            this_expr(),
            "backingPath",
            function_call("tempnam", vec![function_call("sys_get_temp_dir", Vec::new()), string_expr("elephc")]),
        ),
        expr_stmt(function_call("file_put_contents", vec![file_backing_path_arg_expr(), temp_buffer_arg_expr()])),
        property_assign_stmt(
            this_expr(),
            "stream",
            function_call("fopen", vec![file_backing_path_arg_expr(), string_expr("r+")]),
        ),
        property_assign_stmt(this_expr(), "tempSpilled", bool_expr(true)),
        expr_stmt(function_call("fseek", vec![file_stream_expr(), temp_position_expr()])),
    ];
    body.extend(file_object_load_lines_body(file_backing_path_arg_expr()));
    body
}

/// Returns true when the in-memory temp buffer has crossed its configured spill threshold.
fn spl_temp_file_object_should_spill_expr() -> Expr {
    binary_expr(
        binary_expr(temp_max_memory_expr(), BinOp::GtEq, int_expr(0)),
        BinOp::And,
        binary_expr(
            function_call("strlen", vec![temp_buffer_arg_expr()]),
            BinOp::Gt,
            temp_max_memory_expr(),
        ),
    )
}

/// Builds statements that refresh inherited line storage from the memory buffer.
fn spl_temp_file_object_reload_lines_from_buffer_body() -> Vec<Stmt> {
    // Like file(), every line keeps its trailing newline; explode("\n") drops them, so re-append
    // "\n" to each part except a final part when the buffer does not end with a newline.
    vec![
        property_assign_stmt(this_expr(), "lines", empty_array_expr()),
        if_stmt(
            binary_expr(function_call("strlen", vec![temp_buffer_arg_expr()]), BinOp::StrictEq, int_expr(0)),
            Vec::new(),
            Some(vec![
                assign_stmt(
                    "parts",
                    function_call("explode", vec![string_expr("\n"), temp_buffer_arg_expr()]),
                ),
                assign_stmt("n", count_expr(var_expr("parts"))),
                assign_stmt(
                    "endsNl",
                    binary_expr(
                        function_call(
                            "substr",
                            vec![
                                temp_buffer_arg_expr(),
                                binary_expr(function_call("strlen", vec![temp_buffer_arg_expr()]), BinOp::Sub, int_expr(1)),
                                int_expr(1),
                            ],
                        ),
                        BinOp::StrictEq,
                        string_expr("\n"),
                    ),
                ),
                foreach_stmt(
                    var_expr("parts"),
                    Some("i"),
                    "part",
                    vec![
                        if_stmt(
                            binary_expr(var_expr("i"), BinOp::StrictEq, binary_expr(var_expr("n"), BinOp::Sub, int_expr(1))),
                            vec![if_stmt(
                                var_expr("endsNl"),
                                Vec::new(),
                                Some(vec![property_array_push_stmt(this_expr(), "lines", var_expr("part"))]),
                            )],
                            Some(vec![property_array_push_stmt(
                                this_expr(),
                                "lines",
                                binary_expr(var_expr("part"), BinOp::Concat, string_expr("\n")),
                            )]),
                        ),
                    ],
                ),
            ]),
        ),
    ]
}

/// Builds SplFileObject current() with lightweight READ_CSV support.
fn spl_file_object_current_body() -> Vec<Stmt> {
    vec![
        // An out-of-range seek leaves php's `current()` at `false` without reading the line.
        if_stmt(
            not_expr(file_object_valid_expr()),
            return_body(bool_expr(false)),
            None,
        ),
        if_stmt(
            flag_enabled_expr(file_object_flags_expr(), SPL_FILE_READ_CSV),
            vec![
                assign_stmt(
                    "__fields",
                    function_call(
                        "explode",
                        vec![
                            string_copy_expr(property_access(this_expr(), "delimiter")),
                            function_call(
                                "rtrim",
                                vec![string_copy_expr(file_current_line_expr()), string_expr("\r\n")],
                            ),
                        ],
                    ),
                ),
                assign_stmt("__csv", empty_array_expr()),
                foreach_stmt(
                    var_expr("__fields"),
                    None,
                    "__field",
                    vec![array_push_stmt(
                        "__csv",
                        function_call(
                            "trim",
                            vec![
                                var_expr("__field"),
                                string_copy_expr(property_access(this_expr(), "enclosure")),
                            ],
                        ),
                    )],
                ),
                return_stmt(var_expr("__csv")),
            ],
            None,
        ),
        return_stmt(file_current_line_expr()),
    ]
}

/// Builds SplFileObject next().
fn spl_file_object_next_body() -> Vec<Stmt> {
    vec![property_assign_stmt(
        this_expr(),
        "lineNumber",
        binary_expr(file_line_number_expr(), BinOp::Add, int_expr(1)),
    )]
}

/// Builds SplFileObject rewind().
fn spl_file_object_rewind_body() -> Vec<Stmt> {
    vec![
        expr_stmt(function_call("rewind", vec![file_stream_expr()])),
        property_assign_stmt(this_expr(), "lineNumber", int_expr(0)),
    ]
}

/// Builds SplFileObject valid().
fn spl_file_object_valid_body() -> Vec<Stmt> {
    return_body(file_object_valid_expr())
}

/// Builds SplFileObject fgets().
fn spl_file_object_fgets_body() -> Vec<Stmt> {
    vec![
        assign_stmt("line", function_call("fgets", vec![file_stream_expr()])),
        if_stmt(
            binary_expr(function_call("gettype", vec![var_expr("line")]), BinOp::StrictEq, string_expr("string")),
            vec![property_assign_stmt(
                this_expr(),
                "lineNumber",
                binary_expr(file_line_number_expr(), BinOp::Add, int_expr(1)),
            )],
            None,
        ),
        return_stmt(var_expr("line")),
    ]
}

/// Builds SplFileObject getCurrentLine(): the current line, then advance to the next.
fn spl_file_object_get_current_line_body() -> Vec<Stmt> {
    vec![
        assign_stmt("line", file_current_line_expr()),
        // `setMaxLineLen()` caps the returned line when it is positive (0 means unlimited).
        if_stmt(
            binary_expr(
                property_access(this_expr(), "maxLineLen"),
                BinOp::Gt,
                int_expr(0),
            ),
            vec![assign_stmt(
                "line",
                function_call(
                    "substr",
                    vec![
                        var_expr("line"),
                        int_expr(0),
                        property_access(this_expr(), "maxLineLen"),
                    ],
                ),
            )],
            None,
        ),
        property_assign_stmt(
            this_expr(),
            "lineNumber",
            binary_expr(file_line_number_expr(), BinOp::Add, int_expr(1)),
        ),
        return_stmt(var_expr("line")),
    ]
}

/// Builds SplFileObject fwrite().
fn spl_file_object_fwrite_body() -> Vec<Stmt> {
    let mut body = vec![
        fwrite_length_clamp_stmt(),
        assign_stmt("bytes", function_call("fwrite", vec![file_stream_expr(), var_expr("data")])),
    ];
    body.extend(file_object_load_lines_body(file_backing_path_arg_expr()));
    body.push(return_stmt(var_expr("bytes")));
    body
}

/// Builds the `$length` clamp shared by both `fwrite()` implementations.
///
/// php's `?int $length` is null when omitted (write the whole string) and an explicit byte count
/// otherwise, so a shorter request truncates `$data` before it is written: `0` writes nothing and
/// an oversized request still writes everything (`substr()` caps at the string length).
fn fwrite_length_clamp_stmt() -> Stmt {
    if_stmt(
        binary_expr(var_expr("length"), BinOp::StrictNotEq, null_expr()),
        vec![assign_stmt(
            "data",
            function_call(
                "substr",
                vec![var_expr("data"), int_expr(0), var_expr("length")],
            ),
        )],
        None,
    )
}

/// Builds SplFileObject ftruncate().
fn spl_file_object_ftruncate_body() -> Vec<Stmt> {
    let mut body = vec![assign_stmt(
        "ok",
        function_call("ftruncate", vec![file_stream_expr(), var_expr("size")]),
    )];
    body.extend(file_object_load_lines_body(file_backing_path_arg_expr()));
    body.push(return_stmt(var_expr("ok")));
    body
}

/// Builds SplFileObject fseek().
fn spl_file_object_fseek_body() -> Vec<Stmt> {
    return_body(function_call(
        "fseek",
        vec![file_stream_expr(), var_expr("offset"), var_expr("whence")],
    ))
}

/// Builds SplFileObject setCsvControl().
fn spl_file_object_set_csv_control_body() -> Vec<Stmt> {
    let invalid = |message: &str| {
        throw_stmt(new_object_expr("ValueError", vec![string_expr(message)]))
    };
    let strlen = |name: &str| function_call("strlen", vec![var_expr(name)]);
    vec![
        // Detect an omitted `$escape` through the sentinel default, restore php's real default,
        // then validate: php raises the control ValueError BEFORE the omission deprecation.
        assign_stmt(
            "__escapeOmitted",
            binary_expr(
                var_expr("escape"),
                BinOp::StrictEq,
                string_expr(CSV_CONTROL_UNSET),
            ),
        ),
        if_stmt(
            var_expr("__escapeOmitted"),
            vec![assign_stmt("escape", string_expr("\\"))],
            None,
        ),
        property_assign_stmt(
            this_expr(),
            "__elephcCsvEscapeSet",
            not_expr(var_expr("__escapeOmitted")),
        ),
        // php validates the CSV controls before storing them.
        if_stmt(
            binary_expr(strlen("separator"), BinOp::StrictNotEq, int_expr(1)),
            vec![invalid(
                "SplFileObject::setCsvControl(): Argument #1 ($separator) must be a single character",
            )],
            None,
        ),
        if_stmt(
            binary_expr(strlen("enclosure"), BinOp::StrictNotEq, int_expr(1)),
            vec![invalid(
                "SplFileObject::setCsvControl(): Argument #2 ($enclosure) must be a single character",
            )],
            None,
        ),
        if_stmt(
            binary_expr(strlen("escape"), BinOp::Gt, int_expr(1)),
            vec![invalid(
                "SplFileObject::setCsvControl(): Argument #3 ($escape) must be empty or a single character",
            )],
            None,
        ),
        if_stmt(
            var_expr("__escapeOmitted"),
            vec![expr_stmt(function_call(
                "trigger_error",
                vec![
                    string_expr(
                        "SplFileObject::setCsvControl(): the $escape parameter must be provided as its default value will change",
                    ),
                    crate::synthetic_class::e_const("E_USER_DEPRECATED"),
                ],
            ))],
            None,
        ),
        property_assign_stmt(this_expr(), "delimiter", var_expr("separator")),
        property_assign_stmt(this_expr(), "enclosure", var_expr("enclosure")),
        property_assign_stmt(this_expr(), "escape", var_expr("escape")),
    ]
}

/// Builds SplFileObject getCsvControl().
fn spl_file_object_get_csv_control_body() -> Vec<Stmt> {
    return_body(expr(crate::parser::ast::ExprKind::ArrayLiteral(vec![
        property_access(this_expr(), "delimiter"),
        property_access(this_expr(), "enclosure"),
        property_access(this_expr(), "escape"),
    ])))
}

/// Builds SplFileObject fgetcsv().
///
/// Parses the current line with the configured separator/enclosure/escape. The manual parser is
/// what makes the escape meaningful: inside an enclosure, `escape` quotes the next byte verbatim
/// (php's `"b""bb"` with escape `"` reads back as `b"bb`), while a doubled enclosure with an empty
/// escape is a quoted quote.
fn spl_file_object_fgetcsv_body() -> Vec<Stmt> {
    let line_char = || {
        function_call(
            "substr",
            vec![var_expr("line"), var_expr("i"), int_expr(1)],
        )
    };
    // A physical line's trailing CR/LF is the record terminator, not field content, so it is
    // stripped; a newline that ends up inside a quoted field is re-added explicitly.
    let physical_line = || {
        function_call(
            "rtrim",
            vec![string_copy_expr(file_current_line_expr()), string_expr("\r\n")],
        )
    };
    let next_char = || {
        function_call(
            "substr",
            vec![
                var_expr("line"),
                binary_expr(var_expr("i"), BinOp::Add, int_expr(1)),
                int_expr(1),
            ],
        )
    };
    let append = |value: Expr| {
        assign_stmt(
            "field",
            binary_expr(var_expr("field"), BinOp::Concat, value),
        )
    };
    let in_quotes = || var_expr("inquotes");
    // Quoted context: a doubled enclosure is a literal enclosure, a lone enclosure closes the
    // field, and (when distinct) the escape char captures the next byte verbatim.
    let quoted_body = vec![if_stmt(
        binary_expr(var_expr("c"), BinOp::StrictEq, var_expr("enclosure")),
        vec![if_stmt(
            binary_expr(next_char(), BinOp::StrictEq, var_expr("enclosure")),
            vec![
                append(var_expr("enclosure")),
                assign_stmt("i", binary_expr(var_expr("i"), BinOp::Add, int_expr(2))),
            ],
            Some(vec![
                assign_stmt("inquotes", bool_expr(false)),
                increment_stmt("i"),
            ]),
        )],
        Some(vec![if_stmt(
            binary_expr(var_expr("c"), BinOp::StrictEq, var_expr("escape")),
            vec![
                // php keeps the escape character itself and copies the byte it captures.
                append(var_expr("escape")),
                increment_stmt("i"),
                append(line_char()),
                increment_stmt("i"),
            ],
            Some(vec![append(var_expr("c")), increment_stmt("i")]),
        )]),
    )];
    // Unquoted context: separator splits, enclosure opens, anything else is literal.
    let unquoted_body = vec![if_stmt(
        binary_expr(var_expr("c"), BinOp::StrictEq, var_expr("separator")),
        vec![
            array_push_stmt("fields", var_expr("field")),
            assign_stmt("field", string_expr("")),
            increment_stmt("i"),
        ],
        Some(vec![if_stmt(
            binary_expr(var_expr("c"), BinOp::StrictEq, var_expr("enclosure")),
            vec![
                assign_stmt("inquotes", bool_expr(true)),
                increment_stmt("i"),
            ],
            Some(vec![append(var_expr("c")), increment_stmt("i")]),
        )]),
    )];
    let strlen = |name: &str| function_call("strlen", vec![var_expr(name)]);
    let invalid = |message: &str| {
        throw_stmt(new_object_expr(
            "ValueError",
            vec![string_expr(message)],
        ))
    };
    vec![
        // An omitted control falls back to the object's CONFIGURED value (php semantics), detected
        // through the sentinel defaults. The omission deprecation is emitted AFTER validation.
        assign_stmt(
            "__escapeOmitted",
            binary_expr(
                var_expr("escape"),
                BinOp::StrictEq,
                string_expr(CSV_CONTROL_UNSET),
            ),
        ),
        if_stmt(
            binary_expr(
                var_expr("separator"),
                BinOp::StrictEq,
                string_expr(CSV_CONTROL_UNSET),
            ),
            vec![assign_stmt(
                "separator",
                property_access(this_expr(), "delimiter"),
            )],
            None,
        ),
        if_stmt(
            binary_expr(
                var_expr("enclosure"),
                BinOp::StrictEq,
                string_expr(CSV_CONTROL_UNSET),
            ),
            vec![assign_stmt(
                "enclosure",
                property_access(this_expr(), "enclosure"),
            )],
            None,
        ),
        if_stmt(
            var_expr("__escapeOmitted"),
            vec![assign_stmt(
                "escape",
                property_access(this_expr(), "escape"),
            )],
            None,
        ),
        // php validates the CSV controls before reading.
        if_stmt(
            binary_expr(strlen("separator"), BinOp::StrictNotEq, int_expr(1)),
            vec![invalid(
                "SplFileObject::fgetcsv(): Argument #1 ($separator) must be a single character",
            )],
            None,
        ),
        if_stmt(
            binary_expr(strlen("enclosure"), BinOp::StrictNotEq, int_expr(1)),
            vec![invalid(
                "SplFileObject::fgetcsv(): Argument #2 ($enclosure) must be a single character",
            )],
            None,
        ),
        if_stmt(
            binary_expr(strlen("escape"), BinOp::Gt, int_expr(1)),
            vec![invalid(
                "SplFileObject::fgetcsv(): Argument #3 ($escape) must be empty or a single character",
            )],
            None,
        ),
        if_stmt(
            binary_expr(
                var_expr("__escapeOmitted"),
                BinOp::And,
                not_expr(property_access(this_expr(), "__elephcCsvEscapeSet")),
            ),
            vec![expr_stmt(function_call(
                "trigger_error",
                vec![
                    string_expr(
                        "SplFileObject::fgetcsv(): the $escape parameter must be provided, as its default value will change, either explicitly or via SplFileObject::setCsvControl()",
                    ),
                    crate::synthetic_class::e_const("E_USER_DEPRECATED"),
                ],
            ))],
            None,
        ),
        // A completely empty file still answers one blank record `[null]` (php's
        // `php_bc_fgetcsv_empty_line`), unless SKIP_EMPTY is set; afterwards it is EOF.
        if_stmt(
            binary_expr(
                binary_expr(file_line_number_expr(), BinOp::StrictEq, int_expr(0)),
                BinOp::And,
                binary_expr(
                    binary_expr(count_expr(file_lines_expr()), BinOp::StrictEq, int_expr(0)),
                    BinOp::And,
                    not_expr(flag_mode_is_expr(
                        file_object_flags_expr(),
                        SPL_FILE_SKIP_EMPTY,
                        SPL_FILE_SKIP_EMPTY,
                    )),
                ),
            ),
            vec![
                property_assign_stmt(this_expr(), "lineNumber", int_expr(1)),
                return_stmt(expr(ExprKind::ArrayLiteral(vec![null_expr()]))),
            ],
            None,
        ),
        // `fgetcsv()` at end of file answers false.
        if_stmt(
            not_expr(file_object_valid_expr()),
            return_body(bool_expr(false)),
            None,
        ),
        assign_stmt("line", physical_line()),
        property_assign_stmt(
            this_expr(),
            "lineNumber",
            binary_expr(file_line_number_expr(), BinOp::Add, int_expr(1)),
        ),
        // An empty line answers `[null]`, matching php's `fgetcsv()`.
        if_stmt(
            binary_expr(
                function_call("strlen", vec![var_expr("line")]),
                BinOp::StrictEq,
                int_expr(0),
            ),
            return_body(expr(ExprKind::ArrayLiteral(vec![null_expr()]))),
            None,
        ),
        assign_stmt("fields", empty_array_expr()),
        assign_stmt("field", string_expr("")),
        assign_stmt("inquotes", bool_expr(false)),
        assign_stmt("i", int_expr(0)),
        assign_stmt("n", function_call("strlen", vec![var_expr("line")])),
        // A quoted field may span several physical lines: while the current line is exhausted but
        // the enclosure is still open, pull the next line (newline included) and keep scanning.
        while_stmt(
            binary_expr(
                binary_expr(var_expr("i"), BinOp::Lt, var_expr("n")),
                BinOp::Or,
                var_expr("inquotes"),
            ),
            vec![
                if_stmt(
                    binary_expr(var_expr("i"), BinOp::GtEq, var_expr("n")),
                    vec![
                        if_stmt(
                            not_expr(file_object_valid_expr()),
                            vec![crate::synthetic_class::s_break(1)],
                            None,
                        ),
                        assign_stmt(
                            "line",
                            binary_expr(
                                binary_expr(var_expr("line"), BinOp::Concat, string_expr("\n")),
                                BinOp::Concat,
                                physical_line(),
                            ),
                        ),
                        property_assign_stmt(
                            this_expr(),
                            "lineNumber",
                            binary_expr(file_line_number_expr(), BinOp::Add, int_expr(1)),
                        ),
                        assign_stmt("n", function_call("strlen", vec![var_expr("line")])),
                    ],
                    None,
                ),
                assign_stmt("c", line_char()),
                if_stmt(in_quotes(), quoted_body, Some(unquoted_body)),
            ],
        ),
        array_push_stmt("fields", var_expr("field")),
        return_stmt(var_expr("fields")),
    ]
}

/// Builds SplFileObject fputcsv().
///
/// Joins the fields with the configured separator/enclosure/eol, quoting a field that contains the
/// separator, the enclosure, or a line break and doubling each enclosure inside it. The bytes go
/// straight to the stream (the builtin uses a fixed comma/quote pair), and the line storage is
/// reloaded so a later read sees the write.
fn spl_file_object_fputcsv_line_body() -> Vec<Stmt> {
    let contains = |needle: Expr| function_call("str_contains", vec![var_expr("s"), needle]);
    // php quotes a field carrying the separator, the enclosure, the escape, or any whitespace.
    let whitespace = || {
        binary_expr(
            contains(string_expr(" ")),
            BinOp::Or,
            binary_expr(
                contains(string_expr("\t")),
                BinOp::Or,
                binary_expr(contains(string_expr("\n")), BinOp::Or, contains(string_expr("\r"))),
            ),
        )
    };
    let escape_set = binary_expr(
        binary_expr(
            function_call("strlen", vec![var_expr("escape")]),
            BinOp::Gt,
            int_expr(0),
        ),
        BinOp::And,
        contains(var_expr("escape")),
    );
    let needs_quote = binary_expr(
        contains(var_expr("separator")),
        BinOp::Or,
        binary_expr(
            contains(var_expr("enclosure")),
            BinOp::Or,
            binary_expr(whitespace(), BinOp::Or, escape_set),
        ),
    );
    let quoted = binary_expr(
        var_expr("enclosure"),
        BinOp::Concat,
        binary_expr(var_expr("esc"), BinOp::Concat, var_expr("enclosure")),
    );
    let append_to = |target: &str, value: Expr| {
        assign_stmt(
            target,
            binary_expr(var_expr(target), BinOp::Concat, value),
        )
    };
    // php escapes a field byte by byte: the escape captures the next byte verbatim, and every
    // other enclosure is doubled.
    let escape_field = vec![
        assign_stmt("esc", string_expr("")),
        assign_stmt("j", int_expr(0)),
        assign_stmt("m", function_call("strlen", vec![var_expr("s")])),
        while_stmt(
            binary_expr(var_expr("j"), BinOp::Lt, var_expr("m")),
            vec![
                assign_stmt(
                    "ch",
                    function_call(
                        "substr",
                        vec![var_expr("s"), var_expr("j"), int_expr(1)],
                    ),
                ),
                if_stmt(
                    binary_expr(
                        binary_expr(
                            function_call("strlen", vec![var_expr("escape")]),
                            BinOp::Gt,
                            int_expr(0),
                        ),
                        BinOp::And,
                        binary_expr(
                            binary_expr(var_expr("ch"), BinOp::StrictEq, var_expr("escape")),
                            BinOp::And,
                            binary_expr(
                                binary_expr(
                                    var_expr("j"),
                                    BinOp::Add,
                                    int_expr(1),
                                ),
                                BinOp::Lt,
                                var_expr("m"),
                            ),
                        ),
                    ),
                    vec![
                        append_to(
                            "esc",
                            binary_expr(
                                var_expr("ch"),
                                BinOp::Concat,
                                function_call(
                                    "substr",
                                    vec![
                                        var_expr("s"),
                                        binary_expr(var_expr("j"), BinOp::Add, int_expr(1)),
                                        int_expr(1),
                                    ],
                                ),
                            ),
                        ),
                        assign_stmt("j", binary_expr(var_expr("j"), BinOp::Add, int_expr(2))),
                    ],
                    Some(vec![if_stmt(
                        binary_expr(var_expr("ch"), BinOp::StrictEq, var_expr("enclosure")),
                        vec![
                            append_to(
                                "esc",
                                binary_expr(
                                    var_expr("enclosure"),
                                    BinOp::Concat,
                                    var_expr("enclosure"),
                                ),
                            ),
                            increment_stmt("j"),
                        ],
                        Some(vec![
                            append_to("esc", var_expr("ch")),
                            increment_stmt("j"),
                        ]),
                    )]),
                ),
            ],
        ),
        append_to("line", quoted),
    ];
    let mut body = vec![
        // php validates the CSV controls before writing.
        if_stmt(
            binary_expr(
                function_call("strlen", vec![var_expr("separator")]),
                BinOp::StrictNotEq,
                int_expr(1),
            ),
            vec![throw_stmt(new_object_expr(
                "ValueError",
                vec![string_expr(
                    "SplFileObject::fputcsv(): Argument #2 ($separator) must be a single character",
                )],
            ))],
            None,
        ),
        if_stmt(
            binary_expr(
                function_call("strlen", vec![var_expr("enclosure")]),
                BinOp::StrictNotEq,
                int_expr(1),
            ),
            vec![throw_stmt(new_object_expr(
                "ValueError",
                vec![string_expr(
                    "SplFileObject::fputcsv(): Argument #3 ($enclosure) must be a single character",
                )],
            ))],
            None,
        ),
        if_stmt(
            binary_expr(
                function_call("strlen", vec![var_expr("escape")]),
                BinOp::Gt,
                int_expr(1),
            ),
            vec![throw_stmt(new_object_expr(
                "ValueError",
                vec![string_expr(
                    "SplFileObject::fputcsv(): Argument #4 ($escape) must be empty or a single character",
                )],
            ))],
            None,
        ),
        assign_stmt("line", string_expr("")),
        assign_stmt("first", bool_expr(true)),
        foreach_stmt(
            var_expr("fields"),
            None,
            "field",
            vec![
                if_stmt(
                    not_expr(var_expr("first")),
                    vec![assign_stmt(
                        "line",
                        binary_expr(var_expr("line"), BinOp::Concat, var_expr("separator")),
                    )],
                    None,
                ),
                assign_stmt("first", bool_expr(false)),
                assign_stmt(
                    "s",
                    crate::synthetic_class::e_cast(
                        crate::parser::ast::CastType::String,
                        var_expr("field"),
                    ),
                ),
                if_stmt(
                    needs_quote,
                    escape_field,
                    Some(vec![assign_stmt(
                        "line",
                        binary_expr(var_expr("line"), BinOp::Concat, var_expr("s")),
                    )]),
                ),
            ],
        ),
        assign_stmt(
            "line",
            binary_expr(var_expr("line"), BinOp::Concat, var_expr("eol")),
        ),
    ];
    body
}

/// SplFileObject fputcsv(): writes the built line to the backing stream, then reloads lines.
fn spl_file_object_fputcsv_body() -> Vec<Stmt> {
    let mut body = spl_file_object_fputcsv_line_body();
    body.push(assign_stmt(
        "bytes",
        function_call("fwrite", vec![file_stream_expr(), var_expr("line")]),
    ));
    body.extend(file_object_load_lines_body(file_backing_path_arg_expr()));
    body.push(return_stmt(var_expr("bytes")));
    body
}

/// SplTempFileObject fputcsv(): writes the built line through the temp-buffer fwrite path
/// so php://temp storage stays consistent (the backing path is empty until a spill).
fn spl_temp_file_object_fputcsv_body() -> Vec<Stmt> {
    let mut body = spl_file_object_fputcsv_line_body();
    body.push(assign_stmt("data", var_expr("line")));
    body.push(assign_stmt("length", null_expr()));
    body.extend(spl_temp_file_object_fwrite_body());
    body
}

/// Builds a directory constructor body.
fn directory_construct_body(
    directory: Expr,
    flags: Expr,
    filter_dots: bool,
    entries_are_paths: bool,
    class_name: &str,
) -> Vec<Stmt> {
    let mut body = vec![
        // php rejects an empty directory path before touching the filesystem; the
        // diagnostic names the concrete class the caller constructed.
        if_stmt(
            binary_expr(directory.clone(), BinOp::StrictEq, string_expr("")),
            vec![throw_stmt(new_object_expr(
                "ValueError",
                vec![string_expr(&format!(
                    "{class_name}::__construct(): Argument #1 ($directory) must not be empty"
                ))],
            ))],
            None,
        ),
        property_assign_stmt(this_expr(), "directory", string_copy_expr(directory.clone())),
        property_assign_stmt(this_expr(), "fsFlags", flags.clone()),
        property_assign_stmt(this_expr(), "entriesArePathnames", bool_expr(entries_are_paths)),
    ];
    body.extend(directory_rebuild_entries_body(directory, flags, filter_dots));
    body.extend(vec![
        property_assign_stmt(this_expr(), "position", int_expr(0)),
        // DirectoryIterator overrides SplFileInfo::__construct, so the inherited backing-class
        // strings are never seeded by the parent. php keeps them as the SplFileInfo defaults;
        // leaving them null also makes a shallow `clone` dereference a null string.
        property_assign_stmt(this_expr(), "fileClass", string_expr("SplFileObject")),
        property_assign_stmt(this_expr(), "infoClass", string_expr("SplFileInfo")),
        expr_stmt(method_call(this_expr(), "__elephcRefreshPath", Vec::new())),
    ]);
    body
}

/// Builds statements that populate the directory entry snapshot.
fn directory_rebuild_entries_body(directory: Expr, flags: Expr, filter_dots: bool) -> Vec<Stmt> {
    if !filter_dots {
        return vec![
            property_assign_stmt(this_expr(), "entries", empty_array_expr()),
            foreach_stmt(
                function_call("scandir", vec![string_copy_expr(directory)]),
                None,
                "entry",
                vec![property_array_push_stmt(this_expr(), "entries", var_expr("entry"))],
            ),
        ];
    }
    vec![
        property_assign_stmt(this_expr(), "entries", empty_array_expr()),
        foreach_stmt(
            function_call("scandir", vec![string_copy_expr(directory)]),
            None,
            "entry",
            vec![if_stmt(
                binary_expr(
                    not_expr(flag_enabled_expr(flags, FS_SKIP_DOTS)),
                    BinOp::Or,
                    not_dot_name_expr(var_expr("entry")),
                ),
                vec![property_array_push_stmt(this_expr(), "entries", var_expr("entry"))],
                None,
            )],
        ),
    ]
}

/// Builds DirectoryIterator refresh-path helper body.
fn directory_refresh_path_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            binary_expr(directory_position_expr(), BinOp::Lt, count_expr(directory_entries_expr())),
            vec![if_stmt(
                entries_are_pathnames_expr(),
                vec![property_assign_stmt(
                    this_expr(),
                    "path",
                    string_copy_expr(directory_current_entry_expr()),
                )],
                Some(vec![property_assign_stmt(
                    this_expr(),
                    "path",
                    path_join_expr(
                        string_copy_expr(directory_path_expr()),
                        string_copy_expr(directory_current_entry_expr()),
                    ),
                )]),
            )],
            Some(vec![property_assign_stmt(this_expr(), "path", string_expr(""))]),
        ),
        // SplFileInfo keeps fileName in sync with the current path on every advance.
        property_assign_stmt(
            this_expr(),
            "fileName",
            function_call("basename", vec![property_access(this_expr(), "path")]),
        ),
    ]
}

/// Builds DirectoryIterator next().
fn directory_next_body() -> Vec<Stmt> {
    vec![
        property_assign_stmt(
            this_expr(),
            "position",
            binary_expr(directory_position_expr(), BinOp::Add, int_expr(1)),
        ),
        expr_stmt(method_call(this_expr(), "__elephcRefreshPath", Vec::new())),
    ]
}

/// Builds DirectoryIterator rewind().
fn directory_rewind_body() -> Vec<Stmt> {
    vec![
        property_assign_stmt(this_expr(), "position", int_expr(0)),
        expr_stmt(method_call(this_expr(), "__elephcRefreshPath", Vec::new())),
    ]
}

/// Builds DirectoryIterator seek().
fn directory_seek_body() -> Vec<Stmt> {
    vec![
        // php rejects a seek past the last entry (or before the first) up front.
        if_stmt(
            binary_expr(
                binary_expr(var_expr("offset"), BinOp::Lt, int_expr(0)),
                BinOp::Or,
                binary_expr(var_expr("offset"), BinOp::GtEq, count_expr(directory_entries_expr())),
            ),
            vec![throw_stmt(new_object_expr(
                "OutOfBoundsException",
                vec![binary_expr(
                    binary_expr(string_expr("Seek position "), BinOp::Concat, var_expr("offset")),
                    BinOp::Concat,
                    string_expr(" is out of range"),
                )],
            ))],
            None,
        ),
        property_assign_stmt(this_expr(), "position", var_expr("offset")),
        expr_stmt(method_call(this_expr(), "__elephcRefreshPath", Vec::new())),
    ]
}

/// Builds DirectoryIterator valid().
fn directory_valid_body() -> Vec<Stmt> {
    return_body(binary_expr(directory_position_expr(), BinOp::Lt, count_expr(directory_entries_expr())))
}

/// Builds FilesystemIterator current().
fn filesystem_current_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            flag_mode_is_expr(filesystem_flags_expr(), FS_CURRENT_MODE_MASK, FS_CURRENT_AS_PATHNAME),
            return_body(file_path_expr()),
            None,
        ),
        if_stmt(
            flag_mode_is_expr(filesystem_flags_expr(), FS_CURRENT_MODE_MASK, FS_CURRENT_AS_SELF),
            return_body(this_expr()),
            None,
        ),
        return_stmt(new_object_expr("SplFileInfo", vec![file_path_arg_expr()])),
    ]
}

/// Builds FilesystemIterator key().
fn filesystem_key_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            flag_mode_is_expr(filesystem_flags_expr(), FS_KEY_MODE_MASK, FS_KEY_AS_FILENAME),
            return_body(function_call("basename", vec![file_path_arg_expr()])),
            None,
        ),
        return_stmt(file_path_expr()),
    ]
}

/// Builds FilesystemIterator setFlags().
fn filesystem_set_flags_body() -> Vec<Stmt> {
    let mut body = vec![
        // php masks incoming flags to CURRENT_MODE_MASK | KEY_MODE_MASK | OTHER_MODE_MASK (0x7FF0)
        property_assign_stmt(
            this_expr(),
            "fsFlags",
            binary_expr(var_expr("flags"), BinOp::BitAnd, int_expr(0x7FF0)),
        ),
        property_assign_stmt(this_expr(), "entriesArePathnames", bool_expr(false)),
    ];
    body.extend(directory_rebuild_entries_body(directory_path_expr(), var_expr("flags"), true));
    body.extend(vec![
        property_assign_stmt(this_expr(), "position", int_expr(0)),
        expr_stmt(method_call(this_expr(), "__elephcRefreshPath", Vec::new())),
    ]);
    body
}

/// Builds GlobIterator constructor.
fn glob_iterator_construct_body() -> Vec<Stmt> {
    vec![
        // php rejects an empty pattern before expanding it.
        if_stmt(
            binary_expr(var_expr("pattern"), BinOp::StrictEq, string_expr("")),
            vec![throw_stmt(new_object_expr(
                "ValueError",
                vec![string_expr(
                    "GlobIterator::__construct(): Argument #1 ($pattern) must not be empty",
                )],
            ))],
            None,
        ),
        property_assign_stmt(this_expr(), "pattern", string_copy_expr(var_expr("pattern"))),
        property_assign_stmt(
            this_expr(),
            "directory",
            function_call("dirname", vec![string_copy_expr(var_expr("pattern"))]),
        ),
        property_assign_stmt(this_expr(), "fsFlags", var_expr("flags")),
        property_assign_stmt(this_expr(), "entriesArePathnames", bool_expr(true)),
        property_assign_stmt(this_expr(), "entries", empty_array_expr()),
        foreach_stmt(
            function_call("glob", vec![string_copy_expr(var_expr("pattern"))]),
            None,
            "entry",
            vec![property_array_push_stmt(this_expr(), "entries", var_expr("entry"))],
        ),
        property_assign_stmt(this_expr(), "position", int_expr(0)),
        // GlobIterator overrides SplFileInfo::__construct too, so seed the inherited
        // backing-class strings before the clone-relevant path refresh runs.
        property_assign_stmt(this_expr(), "fileClass", string_expr("SplFileObject")),
        property_assign_stmt(this_expr(), "infoClass", string_expr("SplFileInfo")),
        expr_stmt(method_call(this_expr(), "__elephcRefreshPath", Vec::new())),
    ]
}

/// Builds RecursiveDirectoryIterator hasChildren().
fn recursive_directory_has_children_body() -> Vec<Stmt> {
    return_body(binary_expr(
        binary_expr(
            function_call("is_dir", vec![file_path_arg_expr()]),
            BinOp::And,
            binary_expr(
                flag_enabled_expr(filesystem_flags_expr(), FS_FOLLOW_SYMLINKS),
                BinOp::Or,
                not_expr(function_call("is_link", vec![file_path_arg_expr()])),
            ),
        ),
        BinOp::And,
        not_expr(directory_is_dot_expr()),
    ))
}

/// Builds RecursiveDirectoryIterator getChildren().
fn recursive_directory_get_children_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            not_expr(method_call(this_expr(), "hasChildren", Vec::new())),
            return_body(null_expr()),
            None,
        ),
        return_stmt(new_object_expr(
            "RecursiveDirectoryIterator",
            vec![file_path_arg_expr(), filesystem_flags_expr()],
        )),
    ]
}

/// Builds RecursiveCachingIterator constructor.
fn recursive_caching_construct_body() -> Vec<Stmt> {
    vec![
        property_assign_stmt(this_expr(), "inner", var_expr("iterator")),
        property_assign_stmt(this_expr(), "recursiveInner", var_expr("iterator")),
        property_assign_stmt(this_expr(), "flags", var_expr("flags")),
        property_assign_stmt(this_expr(), "cache", empty_assoc_array_expr()),
        property_assign_stmt(this_expr(), "currentKey", null_expr()),
        property_assign_stmt(this_expr(), "currentValue", null_expr()),
        property_assign_stmt(this_expr(), "currentValid", bool_expr(false)),
        property_assign_stmt(this_expr(), "cachedHasNext", bool_expr(false)),
    ]
}

/// Builds RecursiveCachingIterator getChildren().
fn recursive_caching_get_children_body() -> Vec<Stmt> {
    vec![
        assign_stmt("value", method_call(this_expr(), "current", Vec::new())),
        if_stmt(
            instanceof_expr(var_expr("value"), "RecursiveIterator"),
            return_body(new_object_expr(
                "RecursiveCachingIterator",
                vec![
                    method_call(this_expr(), "__elephcAssumeRecursiveIterator", vec![var_expr("value")]),
                    method_call(this_expr(), "getFlags", Vec::new()),
                ],
            )),
            None,
        ),
        if_stmt(
            gettype_is_array_expr(var_expr("value")),
            return_body(new_object_expr(
                "RecursiveCachingIterator",
                vec![
                    new_object_expr("RecursiveArrayIterator", vec![var_expr("value")]),
                    method_call(this_expr(), "getFlags", Vec::new()),
                ],
            )),
            None,
        ),
        return_stmt(null_expr()),
    ]
}

/// Builds RecursiveCachingIterator hasChildren().
fn recursive_caching_has_children_body() -> Vec<Stmt> {
    vec![
        assign_stmt("value", method_call(this_expr(), "current", Vec::new())),
        return_stmt(binary_expr(
            instanceof_expr(var_expr("value"), "RecursiveIterator"),
            BinOp::Or,
            gettype_is_array_expr(var_expr("value")),
        )),
    ]
}
