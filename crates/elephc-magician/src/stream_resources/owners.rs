//! Purpose:
//! Detaches every PHP runtime cell owned by eval-local resource records.
//!
//! Called from:
//! - Eval context teardown before release callbacks can re-enter Magician.
//!
//! Key details:
//! - Remaining foreign handles are dropped with their owning resource records.
//! - PHP owner records disappear as one batch before any destructor can execute.

use super::*;

impl EvalStreamResources {
    /// Borrows one outgoing PHP edge held by a registered resource cell.
    #[cfg(not(test))]
    pub(crate) fn owned_child(&self, id: i64, index: usize, request_shutdown: bool) -> Option<RuntimeCellHandle> {
        // PHP traces object-backed handles during ordinary GC. Ordinary streams
        // keep their receiver until explicit close or terminal request cleanup.
        if request_shutdown && index == 0 {
            let owner = self.stream_contexts.get(&id).map(|context| &context.options)
                .or_else(|| self.user_wrapper_streams.get(&id).map(|stream| &stream.object))
                .or_else(|| self.user_wrapper_directories.get(&id).map(|directory| &directory.object));
            if let Some(owner) = owner {
                return (!owner.is_empty()).then(|| owner.borrowed());
            }
        }
        #[cfg(feature = "curl")]
        return self.curl_owned_child(id, index);
        #[cfg(not(feature = "curl"))]
        None
    }

    /// Reports whether any resource record still publishes a PHP runtime-cell owner.
    pub(crate) fn has_php_cell_owners(&self) -> bool {
        !self.default_directory.is_empty() || self.stream_contexts
            .values()
            .any(|context| !context.options.is_empty())
            || self
                .user_wrapper_streams
                .values()
                .any(|stream| !stream.object.is_empty())
            || self
                .user_wrapper_directories
                .values()
                .any(|directory| !directory.object.is_empty())
            || {
                #[cfg(feature = "curl")]
                {
                    self.has_curl_php_owners()
                }
                #[cfg(not(feature = "curl"))]
                {
                    false
                }
            }
    }

    /// Detaches ambient and unpublished owners. Canonical cells retire their own records.
    pub(crate) fn take_php_cell_owners(
        &mut self,
        live: &HashSet<i64>,
    ) -> elephc_memoir::runtime_owners::RuntimeOwnerBatch {
        self.default_stream_context = None;
        let mut owners = elephc_memoir::runtime_owners::RuntimeOwnerBatch::new(
            self.stream_contexts
                .extract_if(|id, _| !live.contains(id))
                .filter_map(|(_, context)| context.options.take_optional()),
        );
        owners.extend(self.default_directory.take_optional());
        owners.extend(
            self.user_wrapper_streams
                .extract_if(|id, _| !live.contains(id))
                .filter_map(|(_, stream)| stream.object.take_optional()),
        );
        owners.extend(
            self.user_wrapper_directories
                .extract_if(|id, _| !live.contains(id))
                .filter_map(|(_, directory)| directory.object.take_optional()),
        );
        #[cfg(feature = "curl")]
        owners.append(self.take_curl_php_owners(live));
        owners
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ordinary context transfers options at cell retirement, while the ambient context stays owned.
    #[test]
    fn resource_cell_retirement_distinguishes_ordinary_and_ambient_contexts() {
        let mut resources = EvalStreamResources::default();
        let options = RuntimeCellHandle::from_raw(8usize as *mut _);
        let ordinary = resources.open_stream_context(Some(options));
        let ambient = resources.default_stream_context();
        assert!(resources.has_resource_finalizer(ordinary));
        assert!(!resources.has_resource_finalizer(ambient));
        assert_eq!(resources.retire_resource_metadata(ordinary), Some(options));
        assert_eq!(resources.resource_type(ordinary), None);
        assert_eq!(resources.resource_type(ambient), Some("stream-context"));
    }

    /// An alias release or repeated cleanup can consume an unfinalized handle only once.
    #[test]
    fn hash_context_retirement_consumes_the_foreign_record_once() {
        let mut resources = EvalStreamResources::default();
        let first = resources.open_hash_context(b"sha256").unwrap();
        let clone = resources.clone_hash_context(first).unwrap();
        let clone = resources.insert_hash_context(clone);
        assert!(resources.retire_hash_context(first));
        assert!(!resources.retire_hash_context(first));
        assert!(resources.update_hash_context(clone, b"still live"));
        assert_eq!(resources.finalize_hash_context(clone).unwrap().len(), 32);
        assert!(!resources.retire_hash_context(clone));
    }

    /// Teardown removes every resource record that can publish a PHP owner.
    #[test]
    fn resource_owner_batch_detaches_stream_contexts_and_wrappers() {
        let mut resources = EvalStreamResources::default();
        let options = RuntimeCellHandle::from_raw(8usize as *mut _);
        let stream = RuntimeCellHandle::from_raw(16usize as *mut _);
        let directory = RuntimeCellHandle::from_raw(24usize as *mut _);
        resources.open_stream_context(Some(options));
        resources.open_user_wrapper_stream(stream, "Wrapper", "test://stream", "r");
        resources.open_user_wrapper_directory(directory, "Wrapper");

        assert!(resources.has_php_cell_owners());

        let mut owners = resources.take_php_cell_owners(&HashSet::new()).iter().collect::<Vec<_>>();
        owners.sort_by_key(|owner| owner.as_ptr() as usize);
        assert_eq!(owners, vec![options, stream, directory]);
        assert!(resources.stream_contexts.is_empty());
        assert!(resources.user_wrapper_streams.is_empty());
        assert!(resources.user_wrapper_directories.is_empty());
        assert!(!resources.has_php_cell_owners());
    }
}
