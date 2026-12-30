//! Purpose:
//! Dispatches one bounded group of typed builtin runtime targets.
//!
//! Called from:
//! - `super::lower()` while lowering typed EIR runtime calls.
//!
//! Key details:
//! - Dispatch is by enum identity, never by PHP function-name strings.
//! - Extracted bodies remain thin calls into target-aware backend emitters.

use crate::context::FunctionContext;
use crate::Result;
use elephc_ir::{Instruction, RuntimeFnId};

/// Lowers a target owned by bounded dispatch group 02, or returns `None`.
pub fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Option<Result<()>> {
    match target {
        RuntimeFnId::CloneWith => Some({
            crate::lower_inst::builtins::clone_with::lower_clone_with(ctx, inst)
        }),
        RuntimeFnId::GetClass => Some({
            crate::lower_inst::builtins::types::lower_class_name_lookup(ctx, inst, "get_class")
        }),
        RuntimeFnId::GetObjectVars => Some({
            crate::lower_inst::builtins::types::lower_get_object_vars(ctx, inst)
        }),
        RuntimeFnId::GetDeclaredClasses => Some({
            crate::lower_inst::builtins::types::lower_get_declared_names(
                    ctx,
                    inst,
                    "get_declared_classes",
                )
        }),
        RuntimeFnId::GetDeclaredInterfaces => Some({
            crate::lower_inst::builtins::types::lower_get_declared_names(
                    ctx,
                    inst,
                    "get_declared_interfaces",
                )
        }),
        RuntimeFnId::GetDeclaredTraits => Some({
            crate::lower_inst::builtins::types::lower_get_declared_names(
                    ctx,
                    inst,
                    "get_declared_traits",
                )
        }),
        RuntimeFnId::GetLoadedExtensions => Some({
            crate::lower_inst::builtins::types::lower_get_loaded_extensions(ctx, inst)
        }),
        RuntimeFnId::GetParentClass => Some({
            crate::lower_inst::builtins::types::lower_class_name_lookup(
                    ctx,
                    inst,
                    "get_parent_class",
                )
        }),
        RuntimeFnId::InterfaceExists => Some({
            crate::lower_inst::builtins::lower_class_like_exists(
                    ctx,
                    inst,
                    "interface_exists",
                )
        }),
        RuntimeFnId::IsA => Some({
            crate::lower_inst::builtins::types::lower_is_a_relation(ctx, inst, "is_a")
        }),
        RuntimeFnId::IsSubclassOf => Some({
            crate::lower_inst::builtins::types::lower_is_a_relation(
                    ctx,
                    inst,
                    "is_subclass_of",
                )
        }),
        RuntimeFnId::PregReplaceCallback => Some({
            crate::lower_inst::builtins::regex::lower_preg_replace_callback(ctx, inst)
        }),
        RuntimeFnId::TraitExists => Some({
            crate::lower_inst::builtins::lower_class_like_exists(ctx, inst, "trait_exists")
        }),
        RuntimeFnId::ElephcPharBzip2Archive => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_bzip2_archive(ctx, inst)
        }),
        RuntimeFnId::ElephcPharDecompressArchive => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_decompress_archive(ctx, inst)
        }),
        RuntimeFnId::ElephcPharGetFileMetadata => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_get_file_metadata(ctx, inst)
        }),
        RuntimeFnId::ElephcPharGetMetadata => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_get_metadata(ctx, inst)
        }),
        RuntimeFnId::ElephcPharGetSignatureHash => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_get_signature_hash(ctx, inst)
        }),
        RuntimeFnId::ElephcPharGetSignatureType => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_get_signature_type(ctx, inst)
        }),
        RuntimeFnId::ElephcPharArchiveError => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_archive_error(ctx, inst)
        }),
        RuntimeFnId::ElephcPharGetStub => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_get_stub(ctx, inst)
        }),
        RuntimeFnId::ElephcPharGzipArchive => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_gzip_archive(ctx, inst)
        }),
        RuntimeFnId::ElephcPharEntryOp => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_entry_op(ctx, inst)
        }),
        RuntimeFnId::ElephcPharHasEntry => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_has_entry(ctx, inst)
        }),
        RuntimeFnId::ElephcPharListEntries => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_list_entries(ctx, inst)
        }),
        RuntimeFnId::ElephcPharSetCompression => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_set_compression(ctx, inst)
        }),
        RuntimeFnId::ElephcPharSetFileMetadata => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_set_file_metadata(ctx, inst)
        }),
        RuntimeFnId::ElephcPharSetMetadata => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_set_metadata(ctx, inst)
        }),
        RuntimeFnId::ElephcPharSetStub => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_set_stub(ctx, inst)
        }),
        RuntimeFnId::ElephcPharSetZipPassword => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_set_zip_password(ctx, inst)
        }),
        RuntimeFnId::ElephcPharSignHash => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_sign_hash(ctx, inst)
        }),
        RuntimeFnId::ElephcPharSignOpenssl => Some({
            crate::lower_inst::builtins::io::lower_elephc_phar_sign_openssl(ctx, inst)
        }),
        RuntimeFnId::Basename => Some({
            crate::lower_inst::builtins::io::lower_basename(ctx, inst)
        }),
        RuntimeFnId::Chdir => Some({
            crate::lower_inst::builtins::io::lower_chdir(ctx, inst)
        }),
        RuntimeFnId::Chgrp => Some({
            crate::lower_inst::builtins::io::lower_chgrp(ctx, inst)
        }),
        RuntimeFnId::Chmod => Some({
            crate::lower_inst::builtins::io::lower_chmod(ctx, inst)
        }),
        RuntimeFnId::Chown => Some({
            crate::lower_inst::builtins::io::lower_chown(ctx, inst)
        }),
        RuntimeFnId::Clearstatcache => Some({
            crate::lower_inst::builtins::io::lower_clearstatcache(ctx, inst)
        }),
        RuntimeFnId::Closedir => Some({
            crate::lower_inst::builtins::io::lower_closedir(ctx, inst)
        }),
        RuntimeFnId::Copy => Some({
            crate::lower_inst::builtins::io::lower_copy(ctx, inst)
        }),
        RuntimeFnId::Dirname => Some({
            crate::lower_inst::builtins::io::lower_dirname(ctx, inst)
        }),
        _ => None,
    }
}
