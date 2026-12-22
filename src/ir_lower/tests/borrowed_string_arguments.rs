//! Purpose:
//! Pins the two lowerings that keep string scanning and building linear: a local string lent to a
//! call without a copy, and a compound right side of `.=` appended in place.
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

/// Counts in-place append transactions in the whole module.
fn appends(source: &str) -> usize {
    super::lower_source(source).functions.iter()
        .flat_map(|function| &function.instructions)
        .filter(|inst| inst.op == Op::StrAppend).count()
}

/// Concatenations, casts and calls on the right side append in place.
#[test]
fn compound_right_side_appends_in_place() {
    for rhs in ["\"item\".($i+$argc).\";\"", "tag($i)", "$i", "$i>0?tag($i):'no'"] {
        let source = format!(
            "<?php function tag(int $n):string{{return '<'.$n;}}
            $s='';for($i=0;$i<$argc;$i++){{$s.={rhs};}}echo$s;"
        );
        assert_eq!(appends(&source), 1, "{rhs}");
    }
}

/// A right side that names or may write the destination keeps ordinary concatenation.
#[test]
fn right_side_naming_the_destination_keeps_ordinary_concat() {
    for rhs in ["($s='x'.$argc)", "cat($s)", "substr($s,0,1)", "rtrim($s)", "\"$s!\"", "eval('return 1;')"] {
        let source = format!(
            "<?php function cat(string $x):string{{return $x.'!';}}
            $s='a'.$argc;for($i=0;$i<$argc;$i++){{$s.={rhs};}}echo$s;"
        );
        assert_eq!(appends(&source), 0, "{rhs}");
    }
}

/// A slice of a lent local is persisted, since later statements may replace the local.
#[test]
fn slice_of_a_lent_local_is_persisted() {
    let module = super::lower_source(
        "<?php function len():int{return 3;} function cut(string $s):string{return substr($s,1,len());}
        echo cut('abcdef'.$argc);",
    );
    let cut = function(&module, "cut");
    assert_eq!(copies_of_local(cut, "s"), 0);
    assert!(cut.instructions.iter().any(|inst| inst.op == Op::StrPersist));
}
