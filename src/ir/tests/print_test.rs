//! Purpose:
//! Verifies deterministic textual EIR printer output.
//!
//! Called from:
//! - `crate::ir::tests`.
//!
//! Key details:
//! - Printer tests intentionally assert substrings instead of full snapshots
//!   until Phase 03 introduces `--emit-ir` fixtures.

use crate::codegen::platform::{Arch, Platform, Target};
use crate::ir::{print_module, Builder, Function, IrType, Module, Terminator};
use crate::types::PhpType;

/// Prints a minimal integer-returning function.
#[test]
fn prints_minimal_function() {
    let mut module = Module::new(Target::new(Platform::MacOS, Arch::AArch64));
    let mut function = Function::new("ret_seven".to_string(), IrType::I64, PhpType::Int);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let value = builder.emit_const_i64(7);
        builder.terminate(Terminator::Return { value: Some(value) });
    }
    module.add_function(function);

    let printed = print_module(&module);
    assert!(printed.contains("module target=macos-aarch64"));
    assert!(printed.contains("function ret_seven"));
    assert!(printed.contains("const_i64 7"));
    assert!(printed.contains("return v0"));
}

/// Prints block parameters and branch arguments in a stable order.
#[test]
fn prints_block_params_and_branch_args() {
    let mut module = Module::new(Target::new(Platform::Linux, Arch::X86_64));
    let mut function = Function::new("branch".to_string(), IrType::I64, PhpType::Int);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        let body = builder.create_named_block("body", vec![(IrType::I64, PhpType::Int)]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let value = builder.emit_const_i64(3);
        builder.terminate(Terminator::Br {
            target: body,
            args: vec![value],
        });
        let param = builder.block_param(body, 0);
        builder.position_at_end(body);
        builder.terminate(Terminator::Return { value: Some(param) });
    }
    module.add_function(function);

    let printed = print_module(&module);
    assert!(printed.contains("body(v0: I64 php=int):"));
    assert!(printed.contains("br bb1(v1)"));
}

/// A sink that records the size of every write it receives.
struct RecordingSink {
    bytes: Vec<u8>,
    writes: Vec<usize>,
}

impl std::io::Write for RecordingSink {
    /// Appends the buffer and notes how large this single write was.
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.bytes.extend_from_slice(buffer);
        self.writes.push(buffer.len());
        Ok(buffer.len())
    }

    /// Nothing is buffered.
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Streaming the module writes the same text as `print_module`, one function per write, so no
/// write (and no live string) grows with the number of functions.
#[test]
fn write_module_streams_one_function_per_write() {
    let mut module = Module::new(Target::new(Platform::MacOS, Arch::AArch64));
    for index in 0..50 {
        let mut function = Function::new(format!("ret_{index}"), IrType::I64, PhpType::Int);
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", vec![]);
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let value = builder.emit_const_i64(index);
            builder.terminate(Terminator::Return { value: Some(value) });
        }
        module.add_function(function);
    }
    let mut sink = RecordingSink { bytes: Vec::new(), writes: Vec::new() };
    crate::ir::write_module(&module, &mut sink).unwrap();
    assert_eq!(String::from_utf8(sink.bytes.clone()).unwrap(), print_module(&module));
    let total = sink.bytes.len();
    assert!(sink.writes.len() >= 52, "header, 50 functions and the closing brace: {:?}", sink.writes.len());
    assert!(sink.writes.iter().all(|size| *size * 10 < total), "no write carries the module: {:?}", sink.writes);
}
