//! Purpose:
//! Pins the lowering that keeps string scanning linear: a local string lent to a call without a
//! copy.
//!
//! Called from:
//! - `cargo test --lib ir_lower::tests::borrowed_string_arguments`.
//!
//! Key details:
//! - Assertions read EIR only, so they hold on every target and do not measure time.

use crate::ir::{Function, Immediate, Module, Op};

/// Returns the lowered function called `name`.
fn function<'m>(module: &'m Module, name: &str) -> &'m Function {
    module.functions.iter().find(|function| function.name == name).expect("lowered function")
}

/// Counts instructions that duplicate a string read straight from the local named `local`.
fn copies_of_local(function: &Function, local: &str) -> usize {
    function.instructions.iter().filter(|inst| {
        if !matches!(inst.op, Op::Acquire | Op::StrPersist) {
            return false;
        }
        inst.operands.first().and_then(|value| function.value(*value))
            .and_then(|value| match value.def {
                crate::ir::ValueDef::Instruction { inst, .. } => function.instruction(inst),
                _ => None,
            })
            .is_some_and(|load| load.op == Op::LoadLocal && matches!(load.immediate,
                Some(Immediate::LocalSlot(slot))
                    if function.locals[slot.as_raw() as usize].name.as_deref() == Some(local)))
    }).count()
}

/// A scan loop whose offset is a reassigned Mixed never duplicates the scanned string.
#[test]
fn scan_loop_lends_the_subject_to_every_call() {
    let module = super::lower_source(
        "<?php function len(string $s,int $p):int{return strlen($s)+$p;}
        function scan(string $s):int{$pos=0;$t=0;while(($p=strpos($s,';',$pos))!==false){
        $t+=strlen(substr($s,$pos,$p-$pos))+len($s,$pos)+len(p:$pos,s:$s);$pos=$p+1;}return$t;}
        echo scan(str_repeat('a;',$argc));",
    );
    assert_eq!(copies_of_local(function(&module, "scan"), "s"), 0);
}

/// Later writes and by-reference siblings of the same variable keep the copy.
#[test]
fn writable_local_keeps_its_copy() {
    for body in [
        "return two($s,$s='x'.$n);",
        "return two($s,$s.=$n);",
        "return ref($s,$s);",
    ] {
        let source = format!(
            "<?php function two(string $a,string $b):string{{return $a.$b;}}
            function ref(string &$a,string $b):string{{$a.='w';return $b.$a;}}
            function run(int $n):string{{$s='s'.$n;{body}}} echo run($argc);"
        );
        let module = super::lower_source(&source);
        let run = function(&module, "run");
        assert!(run.instructions.iter().any(|inst| matches!(inst.op, Op::Acquire | Op::StrPersist)), "{body}");
    }
}
