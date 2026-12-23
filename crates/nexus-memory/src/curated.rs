//! Layer 1 (Curated Memory): `USER.md` and `MEMORY.md`, with safe one-time
//! import from Hermes (`~/.hermes/memories/`).

use std::fs;
use std::path::{Path, PathBuf};

use nexus_ledger::{Ledger, NewMemoryDoc};

use crate::vault::content_hash;
use crate::{MemoryError, Result};

/// Hard size cap for `MEMORY.md` so curated context stays compact.
pub const MAX_MEMORY_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub copied: Vec<String>,
    pub skipped_existing: Vec<String>,
    pub missing_source: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CuratedStore {
    dir: PathBuf,
}

impl CuratedStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn user_path(&self) -> PathBuf {
        self.dir.join("USER.md")
    }

    pub fn memory_path(&self) -> PathBuf {
        self.dir.join("MEMORY.md")
    }

    pub fn read_user(&self) -> Result<String> {
        read_optional(&self.user_path())
    }

    pub fn read_memory(&self) -> Result<String> {
        read_optional(&self.memory_path())
    }

    /// Copies `USER.md` and `MEMORY.md` from `hermes_dir` into the curated
    /// store. Existing destination files are preserved unless `force` is true.
    pub fn import_from_hermes(&self, hermes_dir: &Path, force: bool) -> Result<ImportReport> {
        fs::create_dir_all(&self.dir)?;
        let mut report = ImportReport::default();
        for file in ["USER.md", "MEMORY.md"] {
            let src = hermes_dir.join(file);
            let dst = self.dir.join(file);
            if !src.is_file() {
                report.missing_source.push(file.to_owned());
                continue;
            }
            if dst.exists() && !force {
                report.skipped_existing.push(file.to_owned());
                continue;
            }
            fs::copy(&src, &dst)?;
            report.copied.push(file.to_owned());
        }
        Ok(report)
    }

    /// Appends one durable fact to `MEMORY.md` unless an equivalent line
    /// already exists or the file would exceed [`MAX_MEMORY_BYTES`].
    /// Returns `true` when the fact was written.
    pub fn append_fact(&self, fact: &str) -> Result<bool> {
        let clean: String = fact
            .trim()
            .trim_start_matches("- ")
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .collect();
        let clean = clean.trim();
        if clean.is_empty() {
            return Ok(false);
        }

        fs::create_dir_all(&self.dir)?;
        let path = self.memory_path();
        let mut existing = read_optional(&path)?;
        let needle = clean.to_ascii_lowercase();
        if existing
            .lines()
            .any(|l| l.trim().trim_start_matches("- ").to_ascii_lowercase() == needle)
        {
            return Ok(false);
        }

        let line = format!("- {clean}\n");
        if existing.len() + line.len() > MAX_MEMORY_BYTES {
            return Err(MemoryError::CuratedCapExceeded(MAX_MEMORY_BYTES));
        }
        if !existing.is_empty() && !existing.ends_with('\n') {
            existing.push('\n');
        }
        existing.push_str(&line);
        fs::write(&path, existing)?;
        Ok(true)
    }

    /// Indexes `USER.md` and `MEMORY.md` into `memory_fts` under scope `"curated"`.
    pub async fn sync_to_fts(&self, ledger: &Ledger) -> Result<usize> {
        let mut synced = 0;
        for (file, title) in [("USER.md", "User Profile"), ("MEMORY.md", "Curated Memory")] {
            let path = self.dir.join(file);
            let doc_id = format!("curated:{file}");
            if !path.is_file() {
                ledger.delete_memory_doc(&doc_id).await?;
                continue;
            }
            let content = fs::read_to_string(&path)?;
            let mtime = file_mtime(&path);
            let hash = content_hash(content.as_bytes());
            let path_str = path.to_string_lossy();
            ledger
                .upsert_memory_doc(&NewMemoryDoc {
                    doc_id: &doc_id,
                    scope: "curated",
                    source_path: Some(&path_str),
                    title,
                    content: &content,
                    mtime_secs: mtime,
                    content_hash: &hash,
                })
                .await?;
            synced += 1;
        }
        Ok(synced)
    }
}

fn read_optional(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}

fn file_mtime(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_hermes_and_deduplicates_facts() {
        let tmp = tempfile::tempdir().unwrap();
        let hermes = tmp.path().join("hermes");
        let curated = tmp.path().join("curated");
        fs::create_dir_all(&hermes).unwrap();
        fs::write(hermes.join("USER.md"), "Name: Ana\n").unwrap();
        fs::write(hermes.join("MEMORY.md"), "- Uses Rust and TypeScript\n").unwrap();

        let store = CuratedStore::new(curated);
        let r1 = store.import_from_hermes(&hermes, false).unwrap();
        assert_eq!(r1.copied, vec!["USER.md", "MEMORY.md"]);
        assert!(store.read_user().unwrap().contains("Ana"));

        // Second import without force skips existing files.
        let r2 = store.import_from_hermes(&hermes, false).unwrap();
        assert_eq!(r2.skipped_existing, vec!["USER.md", "MEMORY.md"]);

        // Fact dedup is case-insensitive.
        assert!(!store.append_fact("uses rust and typescript").unwrap());
        assert!(store.append_fact("Prefers subscription-only pool").unwrap());
        assert!(
            store
                .read_memory()
                .unwrap()
                .contains("- Prefers subscription-only pool")
        );
    }
}
