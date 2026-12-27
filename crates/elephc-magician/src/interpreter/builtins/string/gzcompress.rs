//! Purpose:
//! Declarative eval registry entry for `gzcompress`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Runtime dispatch is declared here and implemented through the gzip/zlib hook.

eval_builtin! {
    contract: "gzcompress",
    area: String,
    direct: Gzip,
    values: Gzip,
}

use super::super::super::*;
use flate2::read::{DeflateDecoder, ZlibDecoder};
use flate2::write::{DeflateEncoder, ZlibEncoder};
use flate2::Compression;
use std::io::{Read, Write};

/// Evaluates PHP `gzcompress(...)` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_gzcompress(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    super::gzcompress::eval_builtin_gzip_named("gzcompress", args, context, scope, values)
}

/// Applies PHP `gzcompress(...)` to already evaluated arguments.
pub(in crate::interpreter) fn eval_gzcompress_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    super::gzcompress::eval_gzip_named_result("gzcompress", evaluated_args, values)
}

/// Evaluates a named gzip/zlib builtin over eval expressions.
pub(in crate::interpreter) fn eval_builtin_gzip_named(
    name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut evaluated_args = Vec::with_capacity(args.len());
    for arg in args {
        evaluated_args.push(eval_expr(arg, context, scope, values)?);
    }
    match eval_gzip_dispatch(name, &evaluated_args, values)? {
        Ok(result) => Ok(result),
        Err(message) => {
            let exception = values.new_object("ValueError")?;
            let message = values.string(&message)?;
            let code = values.int(0)?;
            values.construct_object(exception, vec![message, code])?;
            context.set_pending_throw(exception);
            Err(EvalStatus::UncaughtThrowable)
        }
    }
}

/// Dispatches one materialized gzip/zlib builtin call.
///
/// This entry has no eval context to raise php's `ValueError` through, so an invalid `$level` or
/// `$encoding` reaching it stops the call as a runtime fatal; the direct entry throws it.
pub(in crate::interpreter) fn eval_gzip_named_result(
    name: &str,
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_gzip_dispatch(name, evaluated_args, values)?.map_err(|_| EvalStatus::RuntimeFatal)
}

/// php's `ZLIB_ENCODING_RAW`, `ZLIB_ENCODING_DEFLATE` and `ZLIB_ENCODING_GZIP`.
const ZLIB_ENCODING_RAW: i64 = -15;
const ZLIB_ENCODING_DEFLATE: i64 = 15;
const ZLIB_ENCODING_GZIP: i64 = 31;

/// Runs a gzip/zlib builtin; the inner `Err` is the message of php's `ValueError`.
fn eval_gzip_dispatch(
    name: &str,
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<Result<RuntimeCellHandle, String>, EvalStatus> {
    let (data, option, encoding) = match evaluated_args {
        [data] => (*data, None, None),
        [data, option] => (*data, Some(*option), None),
        [data, option, encoding] => (*data, Some(*option), Some(*encoding)),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    let default_encoding = match name {
        "gzcompress" => ZLIB_ENCODING_DEFLATE,
        "gzdeflate" => ZLIB_ENCODING_RAW,
        "gzuncompress" => {
            let data = values.string_bytes(data)?;
            return eval_gz_decode(data, true, values).map(Ok);
        }
        "gzinflate" => {
            let data = values.string_bytes(data)?;
            return eval_gz_decode(data, false, values).map(Ok);
        }
        _ => return Err(EvalStatus::UnsupportedConstruct),
    };
    // php checks `$level`, then `$encoding`, before reading `$data`.
    let level = match option {
        Some(level) => eval_int_value(level, values)?,
        None => -1,
    };
    if !(-1..=9).contains(&level) {
        return Ok(Err(format!("{name}(): Argument #2 ($level) must be between -1 and 9")));
    }
    let encoding = match encoding {
        Some(encoding) => eval_int_value(encoding, values)?,
        None => default_encoding,
    };
    if ![ZLIB_ENCODING_RAW, ZLIB_ENCODING_DEFLATE, ZLIB_ENCODING_GZIP].contains(&encoding) {
        return Ok(Err(format!(
            "{name}(): Argument #3 ($encoding) must be one of ZLIB_ENCODING_RAW, \
             ZLIB_ENCODING_GZIP, or ZLIB_ENCODING_DEFLATE"
        )));
    }
    let data = values.string_bytes(data)?;
    eval_gz_encode(data, level, encoding, values).map(Ok)
}

/// Encodes data with the zlib wrapper, the gzip wrapper or none, as `encoding` selects.
fn eval_gz_encode(
    data: Vec<u8>,
    level: i64,
    encoding: i64,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let compression = eval_gz_compression(level);
    let compressed = match encoding {
        ZLIB_ENCODING_DEFLATE => {
            let mut encoder = ZlibEncoder::new(Vec::new(), compression);
            eval_gz_write_all(&mut encoder, &data)?;
            encoder.finish().map_err(|_| EvalStatus::RuntimeFatal)?
        }
        ZLIB_ENCODING_GZIP => {
            // zlib's own header, as php writes it: no name, no mtime, zlib's OS_CODE.
            let os = if cfg!(target_os = "macos") { 19 } else { 3 };
            let mut encoder =
                flate2::GzBuilder::new().operating_system(os).write(Vec::new(), compression);
            eval_gz_write_all(&mut encoder, &data)?;
            encoder.finish().map_err(|_| EvalStatus::RuntimeFatal)?
        }
        _ => {
            let mut encoder = DeflateEncoder::new(Vec::new(), compression);
            eval_gz_write_all(&mut encoder, &data)?;
            encoder.finish().map_err(|_| EvalStatus::RuntimeFatal)?
        }
    };
    values.string_bytes_value(&compressed)
}

/// Decodes zlib-wrapped or raw-DEFLATE bytes and returns false on inflate errors.
fn eval_gz_decode(
    data: Vec<u8>,
    zlib_wrapped: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let decoded = if zlib_wrapped {
        eval_gz_read(ZlibDecoder::new(data.as_slice()))
    } else {
        eval_gz_read(DeflateDecoder::new(data.as_slice()))
    };
    match decoded {
        Ok(decoded) => values.string_bytes_value(&decoded),
        Err(_) => values.bool_value(false),
    }
}

/// Converts a validated php compression level (`-1` = zlib's default) to a flate2 value.
fn eval_gz_compression(level: i64) -> Compression {
    match u32::try_from(level) {
        Ok(level) => Compression::new(level),
        Err(_) => Compression::default(),
    }
}

/// Writes all source bytes into a compression stream.
fn eval_gz_write_all<W: Write>(
    encoder: &mut W,
    data: &[u8],
) -> Result<(), EvalStatus> {
    encoder
        .write_all(data)
        .map_err(|_| EvalStatus::RuntimeFatal)
}

/// Reads all bytes from a decompression stream.
fn eval_gz_read<R: Read>(mut decoder: R) -> std::io::Result<Vec<u8>> {
    let mut decoded = Vec::new();
    decoder.read_to_end(&mut decoded)?;
    Ok(decoded)
}
