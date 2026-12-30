//! Purpose:
//! Allocates resource ids and inserts file, ephemeral, Phar, TCP, directory,
//! hash, and context storage entries.
//!
//! Called from:
//! - Resource-opening and registration modules in this tree.
//!
//! Key details:
//! - Every storage table draws from the same Memoir payload namespace.
//! - Hash contexts use the payload as a storage key without consuming a PHP display id.

use super::*;

impl EvalStreamResources {
    /// Inserts a file stream and returns the assigned resource payload.
    pub(super) fn insert(&mut self, stream: EvalFileStream) -> i64 {
        let id = reserve_eval_resource_payload();
        self.streams.insert(id, stream);
        self.resource_types.insert(id, "stream");
        id
    }

    /// Opens one unlinked temporary file as the backing storage for wrapper streams.
    pub(super) fn open_ephemeral_stream(
        &mut self,
        uri: &str,
        mode: &EvalOpenMode,
        initial: &[u8],
        flush_target: Option<EvalStreamFlushTarget>,
        append: bool,
    ) -> Option<i64> {
        let path = eval_tmpfile_path();
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .ok()?;
        let _ = std::fs::remove_file(&path);
        file.write_all(initial).ok()?;
        if append {
            file.seek(SeekFrom::End(0)).ok()?;
        } else {
            file.seek(SeekFrom::Start(0)).ok()?;
        }
        Some(self.insert(EvalFileStream::new_with_flush_target(
            file,
            uri.to_string(),
            mode.label.clone(),
            flush_target,
        )))
    }

    /// Opens a `phar://` entry for reading or buffered write-back on close.
    pub(super) fn open_phar_stream(
        &mut self,
        path: &str,
        mode: &EvalOpenMode,
    ) -> Option<i64> {
        let url = path.as_bytes();
        if mode.write {
            let initial = if mode.truncate {
                Vec::new()
            } else {
                match elephc_phar::extract_url_bytes(url) {
                    Some(bytes) => bytes,
                    None if mode.create => Vec::new(),
                    None => return None,
                }
            };
            return self.open_ephemeral_stream(
                path,
                mode,
                &initial,
                Some(EvalStreamFlushTarget::PharUrl(url.to_vec())),
                mode.append,
            );
        }
        let bytes = elephc_phar::extract_url_bytes(url)?;
        self.open_ephemeral_stream(path, mode, &bytes, None, false)
    }

    /// Inserts a TCP stream as a File-backed eval stream and records endpoint names.
    pub(super) fn insert_tcp_stream(&mut self, stream: TcpStream) -> Option<i64> {
        let local = stream.local_addr().ok()?.to_string();
        let peer = stream.peer_addr().ok().map(|addr| addr.to_string());
        let file = unsafe {
            // The TcpStream is moved into the File-backed eval stream.
            File::from_raw_fd(stream.into_raw_fd())
        };
        let id = self.insert(EvalFileStream::new(file, local.clone(), "r+".to_string()));
        self.socket_names
            .insert(id, EvalSocketNames { local, peer });
        Some(id)
    }

    /// Inserts a directory stream and returns the assigned resource payload.
    pub(super) fn insert_directory(&mut self, directory: EvalDirectoryStream) -> i64 {
        let id = reserve_eval_resource_payload();
        self.directories.insert(id, directory);
        self.resource_types.insert(id, "stream");
        id
    }

    /// Inserts a hash context and returns the assigned resource payload.
    pub(crate) fn insert_hash_context(&mut self, context: EvalHashContext) -> i64 {
        let id = reserve_eval_resource_payload();
        self.hash_contexts.insert(id, context);
        id
    }

    /// Inserts a stream context and returns the assigned resource payload.
    pub(super) fn insert_stream_context(&mut self, context: EvalStreamContext) -> i64 {
        let id = reserve_eval_resource_payload();
        self.stream_contexts.insert(id, context);
        self.resource_types.insert(id, "stream-context");
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Separate activation tables get distinct keys even when each opens its first resource.
    #[test]
    fn eval_activation_tables_use_distinct_resource_payloads() {
        let mut outer = EvalStreamResources::default();
        let mut inner = EvalStreamResources::default();
        let outer_context = outer.open_stream_context(None);
        let inner_context = inner.open_stream_context(None);
        assert_ne!(outer_context, inner_context);
        assert!(outer.is_live(outer_context));
        assert!(!inner.is_live(outer_context));
    }
}
