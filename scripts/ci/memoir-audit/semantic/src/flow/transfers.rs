//! Purpose: model transfers of raw owners through standard collection and pointer APIs.
//! Called from: MIR normal call edges, after resolving the callee.
//! Key details: dropping a container of raw pointers does not retire the allocations.

use super::*;

impl State {
    /// Resolve borrowed container receivers and borrowed scalar keys.
    fn referent(&self, key: &Slot) -> Slot {
        match self.bindings.get(key) {
            Some(Fact::Address(addr)) => addr.clone(),
            _ => key.clone(),
        }
    }

    /// Execute a supported operation on the normal edge. Leave cleanup edges untouched.
    pub fn transfer(
        &mut self,
        tcx: TyCtxt<'_>,
        def: DefId,
        keys: &[Option<Slot>],
        numbers: &[Option<u128>],
        dest: Place<'_>,
        stride: Option<i128>,
    ) -> Result<Option<bool>, &'static str> {
        if !matches!(tcx.crate_name(def.krate).as_str(), "alloc" | "std" | "core") {
            return Ok(None);
        }
        let path = tcx.def_path_str(def);
        let item = tcx.item_name(def);
        let name = item.as_str();
        let target = self.slot(dest)?;
        if path.contains("::vec::Vec") && name == "with_capacity" {
            if let Some(Some(n)) = numbers.first() {
                self.clear(&target);
                self.bindings.insert(target, Fact::Sequence(vec![], *n as usize));
                return Ok(Some(true));
            }
        }
        let Some(Some(first)) = keys.first() else {
            return Ok(None);
        };
        let base = self.referent(first);
        let mut may_unwind = false;
        let receiver = self.bindings.get(&base);
        let value = keys.last().and_then(|k| self.owner(k.as_ref()?));
        let mut output = None;
        let mut optional = false;
        if path.contains("::ptr::")
            && matches!(
                name,
                "add"
                    | "sub"
                    | "offset"
                    | "wrapping_add"
                    | "wrapping_sub"
                    | "wrapping_offset"
                    | "byte_add"
                    | "byte_sub"
                    | "byte_offset"
                    | "wrapping_byte_add"
                    | "wrapping_byte_sub"
                    | "wrapping_byte_offset"
                    | "cast"
                    | "cast_const"
                    | "cast_mut"
            )
        {
            let Some(Fact::Owner(o) | Fact::Interior(o, _)) = receiver else {
                return Ok(None);
            };
            if self.retired.contains(o) {
                return Err("use after release");
            }
            output = if matches!(name, "cast" | "cast_const" | "cast_mut") || numbers.get(1) == Some(&Some(0))
            {
                receiver.cloned()
            } else {
                let base = match receiver {
                    Some(Fact::Interior(_, delta)) => *delta,
                    _ => Some(0),
                };
                let delta = || {
                    let bytes = if name.contains("byte") { 1 } else { stride? };
                    let mut n = i128::try_from(numbers.get(1).copied().flatten()?).ok()?;
                    if name.ends_with("sub") {
                        n = n.checked_neg()?;
                    }
                    if name.ends_with("offset") {
                        n = (n as i64) as i128;
                    }
                    base?.checked_add(n.checked_mul(bytes)?)
                };
                match delta() {
                    Some(0) => Some(Fact::Owner(*o)),
                    known => Some(Fact::Interior(*o, known)),
                }
            };
        } else if path.contains("::vec::Vec") && matches!(name, "push" | "pop" | "remove" | "swap_remove") {
            if value.is_none() && !matches!(receiver, Some(Fact::Sequence(..))) {
                return Ok(None);
            }
            let seq = self
                .bindings
                .entry(base)
                .or_insert_with(|| Fact::Sequence(vec![], 0));
            let Fact::Sequence(seq, reserved) = seq else {
                return Err("unknown vector storage");
            };
            match name {
                "push" => {
                    may_unwind = seq.len() >= *reserved;
                    seq.push(value.ok_or("mixed vector elements")?);
                }
                "pop" => {
                    optional = true;
                    output = seq.pop().map(Fact::Owner);
                }
                _ => {
                    let index = numbers[1].ok_or("dynamic vector index")? as usize;
                    if index >= seq.len() {
                        return Err("untracked vector index");
                    }
                    output = Some(Fact::Owner(if name == "remove" {
                        seq.remove(index)
                    } else {
                        seq.swap_remove(index)
                    }));
                }
            }
        } else if (path.contains("::HashMap") || path.contains("::BTreeMap"))
            && matches!(name, "insert" | "remove")
        {
            if value.is_none() && !matches!(receiver, Some(Fact::Map(_))) {
                return Ok(None);
            }
            may_unwind = true;
            let key = numbers[1]
                .or_else(|| match self.bindings.get(&self.referent(keys[1].as_ref()?)) {
                    Some(Fact::Number(n)) => Some(*n),
                    _ => None,
                })
                .ok_or("dynamic map key")?;
            let map = self
                .bindings
                .entry(base)
                .or_insert_with(|| Fact::Map(BTreeMap::new()));
            let Fact::Map(map) = map else {
                return Err("unknown map storage");
            };
            optional = true;
            output = if name == "insert" {
                map.insert(key, value.ok_or("mixed map elements")?)
            } else {
                map.remove(&key)
            }
            .map(Fact::Owner);
        } else if path.contains("::option::Option") && matches!(name, "unwrap" | "expect") {
            let Some(o) = self.owner(&base.field(0)) else {
                return Ok(None);
            };
            output = Some(Fact::Owner(o));
        } else {
            return Ok(None);
        }
        self.clear(&target);
        if optional {
            self.bindings
                .insert(target.clone(), Fact::Number(output.is_some() as u128));
            if let Some(value) = output {
                self.bindings.insert(target.field(0), value);
            }
        } else if let Some(value) = output {
            self.bindings.insert(target, value);
        }
        Ok(Some(may_unwind))
    }
}
