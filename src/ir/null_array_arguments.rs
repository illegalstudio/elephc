//! Purpose:
//! Names the arguments PHP declares as a plain `array`, so a null one is reported as PHP does.
//!
//! Called from:
//! - `crate::builtins::semantics::resolve_builtin_effects()`, which marks such a call as throwing.
//! - `crate::codegen::lower_inst::null_containers`, which emits the check before the call.
//!
//! Key details:
//! - A value typed `array<T>` can still be null at run time: a missed element read keeps the
//!   element's type. Boxed arguments carry their own tag and are checked by each emitter.
//! - Only parameters PHP refuses null for are listed. `array_splice()`'s `$replacement` and
//!   `array_fill_keys()`'s `$value` accept it, and `count()` has its own check.
//! - PHP names a parameter in the message only when it is not variadic.

use super::RuntimeFnId;

impl RuntimeFnId {
    /// Returns PHP's `TypeError` message for a null argument at `index`, when PHP refuses it.
    pub fn null_array_argument_error(self, index: usize) -> Option<String> {
        let function = self.as_eir();
        let position = index + 1;
        if matches!(self, Self::Implode | Self::Join) {
            // PHP blames the separator slot: without an array there, the first argument has to be one.
            return (index < 2).then(|| {
                format!("{function}(): Argument #1 ($array) must be of type array, string given")
            });
        }
        if matches!(self, Self::IteratorToArray | Self::IteratorCount) {
            return (index == 0).then(|| format!(
                "{function}(): Argument #1 ($iterator) must be of type Traversable|array, null given"
            ));
        }
        let parameter = match self.array_parameter(index)? {
            Some(name) => format!(" (${name})"),
            None => String::new(),
        };
        Some(format!(
            "{function}(): Argument #{position}{parameter} must be of type array, null given"
        ))
    }

    /// Returns the PHP name of the array parameter at `index`: `Some(None)` for a variadic one,
    /// `None` when the parameter is not a plain `array`.
    fn array_parameter(self, index: usize) -> Option<Option<&'static str>> {
        use RuntimeFnId::*;
        let variadic = |first: usize| (index >= first).then_some(None);
        let named = |position: usize, name: &'static str| (index == position).then_some(Some(name));
        match self {
            ArrayAll | ArrayAny | ArrayChangeKeyCase | ArrayChunk | ArrayColumn | ArrayCountValues
            | ArrayFilter | ArrayFind | ArrayFindKey | ArrayFirst | ArrayFlip | ArrayIsList
            | ArrayKeyFirst | ArrayKeyLast | ArrayKeys | ArrayLast | ArrayPad | ArrayPop
            | ArrayProduct | ArrayPush | ArrayReduce | ArrayReverse | ArrayShift | ArraySlice
            | ArraySplice | ArraySum | ArrayUnique | ArrayUnshift | ArrayValues | ArrayWalk
            | ArrayWalkRecursive | Arsort | Asort | Krsort | Ksort | Natcasesort | Natsort | Rsort
            | Shuffle | Sort | Uasort | Uksort | Usort => named(0, "array"),
            ArrayCombine => named(0, "keys").or(named(1, "values")),
            ArrayFillKeys => named(0, "keys"),
            ArrayDiff | ArrayDiffAssoc | ArrayDiffKey | ArrayIntersect | ArrayIntersectAssoc
            | ArrayIntersectKey | ArrayReplace | ArrayReplaceRecursive => {
                named(0, "array").or(variadic(1))
            }
            ArrayUdiff | ArrayUintersect | ArrayDiffUkey | ArrayIntersectUkey | ArrayDiffUassoc
            | ArrayIntersectUassoc | ArrayUdiffAssoc | ArrayUintersectAssoc | ArrayUdiffUassoc
            | ArrayUintersectUassoc => {
                // The trailing operands are the comparison callbacks.
                named(0, "array").or((index == 1).then_some(None))
            }
            ArrayMerge | ArrayMergeRecursive => variadic(0),
            ArrayMap => named(1, "array").or(variadic(2)),
            ArrayKeyExists => named(1, "array"),
            ArraySearch | InArray => named(1, "haystack"),
            CallUserFuncArray | ForwardStaticCallArray => named(1, "args"),
            HttpBuildQuery => named(0, "data"),
            // Only the one-argument form takes an array; the backend skips the others.
            Max | Min => named(0, "value"),
            Vprintf | Vsprintf => named(1, "values"),
            Vfprintf => named(2, "values"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::ir::RuntimeFnId;

    /// The messages match PHP 8.3 for named, later, variadic and specially worded parameters.
    #[test]
    fn null_array_messages_follow_php() {
        let message = |function: RuntimeFnId, index| function.null_array_argument_error(index);
        assert_eq!(
            message(RuntimeFnId::ArrayKeys, 0).as_deref(),
            Some("array_keys(): Argument #1 ($array) must be of type array, null given"),
        );
        assert_eq!(
            message(RuntimeFnId::InArray, 1).as_deref(),
            Some("in_array(): Argument #2 ($haystack) must be of type array, null given"),
        );
        assert_eq!(
            message(RuntimeFnId::ArrayMerge, 0).as_deref(),
            Some("array_merge(): Argument #1 must be of type array, null given"),
        );
        assert_eq!(
            message(RuntimeFnId::ArrayMap, 2).as_deref(),
            Some("array_map(): Argument #3 must be of type array, null given"),
        );
        assert_eq!(
            message(RuntimeFnId::Implode, 1).as_deref(),
            Some("implode(): Argument #1 ($array) must be of type array, string given"),
        );
        assert_eq!(
            message(RuntimeFnId::IteratorToArray, 0).as_deref(),
            Some("iterator_to_array(): Argument #1 ($iterator) must be of type Traversable|array, null given"),
        );
    }

    /// Parameters that accept null stay unchecked.
    #[test]
    fn nullable_parameters_are_not_refused() {
        for (function, index) in [
            (RuntimeFnId::ArraySplice, 3),
            (RuntimeFnId::ArrayFillKeys, 1),
            (RuntimeFnId::InArray, 0),
            (RuntimeFnId::JsonEncode, 0),
            (RuntimeFnId::ArrayUdiff, 2),
        ] {
            assert_eq!(function.null_array_argument_error(index), None, "{function:?} #{index}");
        }
    }
}
