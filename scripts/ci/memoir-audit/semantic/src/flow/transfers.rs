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
        full_range: bool,
    ) -> Result<Option<bool>, &'static str> {
        if !matches!(tcx.crate_name(def.krate).as_str(), "alloc" | "std" | "core") {
            return Ok(None);
        }
        let path = tcx.def_path_str(def);
        let item = tcx.item_name(def);
        let name = item.as_str();
        let target = self.slot(dest)?;
        let sequence = path.contains("::vec::Vec") || path.contains("::VecDeque");
        if sequence && name == "with_capacity" {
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
        let value = keys
            .last()
            .and_then(|k| self.bindings.get(k.as_ref()?))
            .filter(|v| {
                matches!(
                    v,
                    Fact::Owner(_) | Fact::Sequence(..) | Fact::Set(_) | Fact::Map(_)
                )
            })
            .cloned();
        let mut output = None;
        let mut optional = false;
        if name == "is_null"
            && path.contains("::ptr::")
            && let Some(Fact::Owner(o)) = receiver
        {
            if self.retired.contains(o) {
                return Err(if self.families.get(o) == Some(&"curl") {
                    "expired output borrow"
                } else {
                    "use after release"
                });
            }
            output = Some(if self.nulls.contains(o) {
                Fact::Number(1)
            } else if self.families.get(o) == Some(&"box") {
                Fact::Number(0)
            } else {
                Fact::NullTest(*o)
            });
        } else if path.contains("::ptr::")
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
                    _ => Some(bounds::Offset::default()),
                };
                let delta = || {
                    let stride = if name.contains("byte") { 1 } else { stride? };
                    let factor = if name.ends_with("sub") { -stride } else { stride };
                    let mut offset = base?;
                    if let Some(Some(n)) = numbers.get(1) {
                        let n = if name.ends_with("offset") {
                            (*n as i64) as i128
                        } else {
                            i128::try_from(*n).ok()?
                        };
                        offset.bytes = offset.bytes.checked_add(n.checked_mul(factor)?)?;
                    } else if let Some(Fact::Symbol(symbol, max)) = self.bindings.get(keys.get(1)?.as_ref()?)
                    {
                        if offset.factor != 0 && offset.symbol != *symbol {
                            if max.is_some() || offset.max.is_some() {
                                return None;
                            }
                            let (other, prior) = offset.second.unwrap_or((*symbol, 0));
                            if other != *symbol {
                                return None;
                            }
                            let k = prior.checked_add(factor)?;
                            offset.second = (k != 0).then_some((other, k));
                            return Some(offset);
                        }
                        offset.symbol = *symbol;
                        offset.max = *max;
                        offset.factor = offset.factor.checked_add(factor)?;
                    } else {
                        return None;
                    }
                    Some(offset)
                };
                match delta() {
                    Some(d) if d.bytes == 0 && d.factor == 0 && d.second.is_none() => Some(Fact::Owner(*o)),
                    known => Some(Fact::Interior(*o, known)),
                }
            };
        } else if name == "retain" && sequence && matches!(receiver, Some(Fact::Sequence(..))) {
            let Some(Fact::Function(f)) = keys.get(1).and_then(|k| self.bindings.get(k.as_ref()?)) else {
                return Err("unknown retain predicate");
            };
            if !f.is_local() || !tcx.is_mir_available(*f) {
                return Err("unknown retain predicate");
            }
            let body = tcx.optimized_mir(*f);
            let block = &body.basic_blocks[START_BLOCK];
            if !matches!(block.terminator().kind, TerminatorKind::Return) {
                return Err("effectful retain predicate");
            }
            let mut keep = None;
            for stmt in &block.statements {
                match &stmt.kind {
                    StatementKind::Assign(a) if a.0.as_local() == Some(RETURN_PLACE) => {
                        if let Rvalue::Use(Operand::Constant(c), ..) = &a.1 {
                            keep = c.const_.try_to_scalar_int().map(|n| n.to_bits(n.size()) != 0)
                        } else {
                            return Err("unknown retain predicate");
                        }
                    }
                    StatementKind::StorageDead(_) | StatementKind::StorageLive(_) | StatementKind::Nop => {}
                    _ => return Err("effectful retain predicate"),
                }
            }
            if !keep.ok_or("unknown retain predicate")?
                && let Some(Fact::Sequence(v, _)) = self.bindings.get_mut(&base)
            {
                v.clear()
            }
        } else if name == "clear"
            && matches!(receiver, Some(Fact::Sequence(..) | Fact::Map(_) | Fact::Set(_)))
        {
            // Clearing raw pointers removes aliases but never consumes an owner.
            match self.bindings.get_mut(&base) {
                Some(Fact::Sequence(v, _)) => v.clear(),
                Some(Fact::Map(m)) => m.clear(),
                Some(Fact::Set(s)) => s.clear(),
                _ => unreachable!(),
            }
        } else if matches!(receiver, Some(Fact::Sequence(..)))
            && matches!(name, "into_iter" | "drain" | "next" | "next_back")
        {
            if name == "drain" && !full_range {
                return Err("partial drain");
            }
            let Some(Fact::Sequence(v, _)) = self.bindings.get_mut(&base) else {
                unreachable!()
            };
            match name {
                "into_iter" | "drain" => output = Some(Fact::Sequence(std::mem::take(v), 0)),
                _ => {
                    optional = true;
                    output = if name == "next" {
                        (!v.is_empty()).then(|| v.remove(0))
                    } else {
                        v.pop()
                    };
                }
            }
        } else if sequence
            && matches!(
                name,
                "push"
                    | "push_back"
                    | "push_front"
                    | "pop"
                    | "pop_front"
                    | "pop_back"
                    | "remove"
                    | "swap_remove"
            )
        {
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
                "push" | "push_back" | "push_front" => {
                    may_unwind = seq.len() >= *reserved;
                    let index = if name == "push_front" { 0 } else { seq.len() };
                    seq.insert(index, value.ok_or("mixed vector elements")?);
                }
                "pop" | "pop_front" | "pop_back" => {
                    optional = true;
                    output = if name == "pop_front" {
                        (!seq.is_empty()).then(|| seq.remove(0))
                    } else {
                        seq.pop()
                    };
                }
                _ => {
                    let index = numbers[1].ok_or("dynamic vector index")? as usize;
                    if index >= seq.len() {
                        return Err("untracked vector index");
                    }
                    optional = path.contains("::VecDeque");
                    output = Some(if name == "remove" {
                        seq.remove(index)
                    } else {
                        seq.swap_remove(index)
                    });
                }
            }
        } else if (path.contains("::HashSet") || path.contains("::BTreeSet"))
            && matches!(name, "insert" | "remove" | "take" | "replace")
        {
            let Some(Fact::Owner(o)) = keys
                .get(1)
                .and_then(|k| self.bindings.get(&self.referent(k.as_ref()?)))
            else {
                return Ok(None);
            };
            let o = *o;
            if self.retired.contains(&o) {
                return Err("use after release");
            }
            let Fact::Set(set) = self
                .bindings
                .entry(base)
                .or_insert_with(|| Fact::Set(BTreeSet::new()))
            else {
                return Err("unknown set storage");
            };
            may_unwind = true;
            let changed = if matches!(name, "insert" | "replace") {
                set.insert(o)
            } else {
                set.remove(&o)
            };
            optional = matches!(name, "take" | "replace");
            output = if optional {
                (changed == (name == "take")).then_some(Fact::Owner(o))
            } else {
                Some(Fact::Number(changed as u128))
            };
        } else if (path.contains("::HashMap") || path.contains("::BTreeMap"))
            && matches!(name, "insert" | "remove")
        {
            if value.is_none() && !matches!(receiver, Some(Fact::Map(_))) {
                return Ok(None);
            }
            may_unwind = true;
            let key = numbers[1]
                .map(Ok)
                .or_else(|| match self.bindings.get(&self.referent(keys[1].as_ref()?)) {
                    Some(Fact::Number(n)) => Some(Ok(*n)),
                    Some(Fact::Symbol(i, _)) => Some(Err(*i)),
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
            if map.keys().any(|k| k != &key && (k.is_err() || key.is_err())) {
                return Err("possibly aliasing map keys");
            }
            optional = true;
            output = if name == "insert" {
                map.insert(key, value.ok_or("mixed map elements")?)
            } else {
                map.remove(&key)
            };
        } else if path.contains("::option::Option") && matches!(name, "unwrap" | "expect") {
            let Some(o) = self.bindings.get(&base.field(0)) else {
                return Ok(None);
            };
            output = Some(o.clone());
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
