//! Layer 3 (Knowledge Vault): incremental FTS5 indexing over the user's
//! Markdown (Obsidian-style) vault plus safe BM25 search and
//! write-back.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use nexus_ledger::{Ledger, MemoryHit, NewMemoryDoc};

use crate::{MemoryError, Result};

/// Skip individual markdown files larger than 512 KiB (raw dumps / exports).
const MAX_VAULT_FILE_BYTES: u64 = 512 * 1024;

const SKIP_DIRS: &[&str] = &[".git", ".obsidian", "tmp", "logs", "node_modules"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultSyncReport {
    pub indexed: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub skipped: usize,
}

/// Incrementally synchronizes all markdown notes in `vault_root` into
/// `memory_docs` + `memory_fts` under scope `"vault"`.
pub async fn sync_vault(ledger: &Ledger, vault_root: &Path) -> Result<VaultSyncReport> {
    if !vault_root.is_dir() {
        return Err(MemoryError::VaultNotFound(vault_root.to_path_buf()));
    }

    let existing: HashMap<String, nexus_ledger::MemoryDoc> = ledger
        .list_memory_docs_by_scope("vault")
        .await?
        .into_iter()
        .map(|d| (d.doc_id.clone(), d))
        .collect();

    let mut files = Vec::new();
    let mut skipped = 0usize;
    let mut had_read_errors = false;
    collect_markdown_files(
        vault_root,
        vault_root,
        &mut files,
        &mut skipped,
        &mut had_read_errors,
    )?;

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);

    let mut seen = HashSet::with_capacity(files.len());
    let mut report = VaultSyncReport {
        skipped,
        ..VaultSyncReport::default()
    };

    for (rel, full_path) in files {
        let doc_id = format!("vault:{rel}");
        seen.insert(doc_id.clone());

        let meta = match fs::metadata(&full_path) {
            Ok(m) => m,
            Err(_) => {
                report.skipped += 1;
                had_read_errors = true;
                continue;
            }
        };
        if meta.len() > MAX_VAULT_FILE_BYTES {
            report.skipped += 1;
            continue;
        }
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);

        // Fast-path only when mtime is strictly in the past (avoids missing
        // same-second edits) AND the file byte length matches the stored hash.
        let expected_len_prefix = format!("{}:", meta.len());
        if let Some(prev) = existing.get(&doc_id)
            && prev.mtime_secs == mtime
            && mtime > 0
            && mtime < now_secs
            && prev.content_hash.starts_with(&expected_len_prefix)
        {
            report.unchanged += 1;
            continue;
        }

        let bytes = match fs::read(&full_path) {
            Ok(b) => b,
            Err(_) => {
                report.skipped += 1;
                had_read_errors = true;
                continue;
            }
        };
        let hash = content_hash(&bytes);
        if let Some(prev) = existing.get(&doc_id)
            && prev.content_hash == hash
        {
            report.unchanged += 1;
            continue;
        }

        let content = String::from_utf8_lossy(&bytes);
        let title = extract_title(&content, &rel);
        let path_str = full_path.to_string_lossy();
        ledger
            .upsert_memory_doc(&NewMemoryDoc {
                doc_id: &doc_id,
                scope: "vault",
                source_path: Some(&path_str),
                title: &title,
                content: &content,
                mtime_secs: mtime,
                content_hash: &hash,
            })
            .await?;
        report.indexed += 1;
    }

    // Never purge missing docs after an incomplete scan (e.g. transient EACCES/IO error).
    if !had_read_errors {
        for doc_id in existing.keys() {
            if !seen.contains(doc_id) {
                ledger.delete_memory_doc(doc_id).await?;
                report.removed += 1;
            }
        }
    }

    Ok(report)
}

fn collect_markdown_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, PathBuf)>,
    skipped: &mut usize,
    had_read_errors: &mut bool,
) -> Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => {
            *skipped += 1;
            *had_read_errors = true;
            return Ok(());
        }
    };
    for entry in entries {
        let Ok(entry) = entry else {
            *skipped += 1;
            *had_read_errors = true;
            continue;
        };
        let Ok(ft) = entry.file_type() else {
            *skipped += 1;
            *had_read_errors = true;
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if ft.is_dir() {
            if SKIP_DIRS.iter().any(|&s| s == name_str) {
                continue;
            }
            collect_markdown_files(root, &path, out, skipped, had_read_errors)?;
        } else if ft.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push((normalize_rel_path(rel), path));
        }
    }
    Ok(())
}

fn normalize_rel_path(rel: &Path) -> String {
    rel.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Searches across `memory_fts` (curated + vault + episodic). Tries an `AND`
/// query first for precision, then falls back to `OR` for conversational prose.
pub async fn search_memory(
    ledger: &Ledger,
    raw_query: &str,
    scope: Option<&str>,
    limit: usize,
) -> Result<Vec<MemoryHit>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let terms = extract_query_terms(raw_query);
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let limit_i64 = i64::try_from(limit).unwrap_or(50);

    let strict = join_fts_terms(&terms, " AND ");
    let hits = ledger.search_memory_fts(&strict, scope, limit_i64).await?;
    if !hits.is_empty() || terms.len() == 1 {
        return Ok(hits);
    }

    let broad = join_fts_terms(&terms, " OR ");
    Ok(ledger.search_memory_fts(&broad, scope, limit_i64).await?)
}

/// Appends a durable markdown note inside `vault_root` using OS-level append,
/// rejecting path traversal and any intermediate or leaf symlink escaping `vault_root`.
pub fn write_vault_note(vault_root: &Path, rel_topic: &str, entry: &str) -> Result<PathBuf> {
    let rel = rel_topic.trim().trim_end_matches(".md");
    if rel.is_empty() {
        return Err(MemoryError::InvalidVaultPath(rel_topic.to_owned()));
    }
    let rel_path = Path::new(rel);
    let mut parts = Vec::new();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(s) => parts.push(s.to_os_string()),
            _ => return Err(MemoryError::InvalidVaultPath(rel_topic.to_owned())),
        }
    }
    let canonical_root = nexus_protocol::os::canonicalize(vault_root)?;
    let mut cur = canonical_root.clone();
    // Create and verify every parent directory without following symlinks outside root.
    for dir_comp in &parts[..parts.len().saturating_sub(1)] {
        cur.push(dir_comp);
        if let Ok(meta) = fs::symlink_metadata(&cur) {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(MemoryError::InvalidVaultPath(rel_topic.to_owned()));
            }
        } else {
            fs::create_dir(&cur)?;
        }
        let canon = nexus_protocol::os::canonicalize(&cur)?;
        if !canon.starts_with(&canonical_root) {
            return Err(MemoryError::InvalidVaultPath(rel_topic.to_owned()));
        }
    }
    let file_name = format!(
        "{}.md",
        parts.last().expect("non-empty parts").to_string_lossy()
    );
    let target = cur.join(file_name);
    if let Ok(meta) = fs::symlink_metadata(&target)
        && meta.file_type().is_symlink()
    {
        return Err(MemoryError::InvalidVaultPath(rel_topic.to_owned()));
    }

    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    let mut file = opts.open(&target)?;
    let canon_target = nexus_protocol::os::canonicalize(&target)?;
    if !canon_target.starts_with(&canonical_root) {
        return Err(MemoryError::InvalidVaultPath(rel_topic.to_owned()));
    }
    writeln!(file, "{}", entry.trim_end())?;
    Ok(target)
}

/// Stable FNV-1a 64-bit hash + byte length for incremental change detection.
pub fn content_hash(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{}:{h:016x}", bytes.len())
}

fn extract_title(content: &str, rel_path: &str) -> String {
    for line in content.lines().take(12) {
        let t = line.trim();
        if let Some(h) = t.strip_prefix("# ") {
            let h = h.trim();
            if !h.is_empty() {
                return h.to_owned();
            }
        }
    }
    Path::new(rel_path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel_path.to_owned())
}

fn extract_query_terms(raw: &str) -> Vec<String> {
    const STOP: &[&str] = &[
        "a", "o", "as", "os", "de", "da", "do", "das", "dos", "em", "no", "na", "nos", "nas", "um",
        "uma", "para", "por", "com", "que", "e", "ou", "se", "eu", "voce", "ele", "ela", "the",
        "and", "for", "with", "that", "this", "from", "what", "how", "about", "into",
    ];
    let mut seen = HashSet::new();
    let mut all = Vec::new();
    for tok in raw.split(|c: char| !c.is_alphanumeric() && c != '_') {
        let t = tok.trim().to_lowercase();
        if t.chars().count() < 2 {
            continue;
        }
        if seen.insert(t.clone()) {
            all.push(t);
        }
    }
    let filtered: Vec<String> = all
        .iter()
        .filter(|t| !STOP.contains(&t.as_str()))
        .cloned()
        .collect();
    let mut terms = if filtered.is_empty() { all } else { filtered };
    terms.truncate(12);
    terms
}

fn join_fts_terms(terms: &[String], op: &str) -> String {
    terms
        .iter()
        .map(|t| format!("\"{}\"", t.replace('"', "")))
        .collect::<Vec<_>>()
        .join(op)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sync_vault_is_incremental_and_handles_deletions() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        fs::create_dir_all(vault.join("notes")).unwrap();
        fs::create_dir_all(vault.join(".obsidian")).unwrap();
        fs::create_dir_all(vault.join("work/logs")).unwrap();
        fs::write(
            vault.join("notes/pricing.md"),
            "# Pricing\nThe basic plan costs 10 USD.\n",
        )
        .unwrap();
        fs::write(vault.join(".obsidian/ignore.md"), "internal").unwrap();
        fs::write(vault.join("work/logs/dump.md"), "raw dump").unwrap();

        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let r1 = sync_vault(&ledger, &vault).await.unwrap();
        assert_eq!(r1.indexed, 1);
        assert_eq!(r1.unchanged, 0);
        assert_eq!(r1.removed, 0);

        // Second sync without changes hits fast-path unchanged.
        let r2 = sync_vault(&ledger, &vault).await.unwrap();
        assert_eq!(r2.indexed, 0);
        assert_eq!(r2.unchanged, 1);

        // Search works even with conversational Portuguese punctuation.
        let hits = search_memory(
            &ledger,
            "o que diz a nota de pricing (USD)?",
            Some("vault"),
            5,
        )
        .await
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Pricing");

        // Deleting file removes it from FTS on next sync.
        fs::remove_file(vault.join("notes/pricing.md")).unwrap();
        let r3 = sync_vault(&ledger, &vault).await.unwrap();
        assert_eq!(r3.removed, 1);
        assert!(
            search_memory(&ledger, "pricing", None, 5)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn write_vault_note_rejects_traversal_and_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&outside).unwrap();
        assert!(write_vault_note(&vault, "../escape", "bad").is_err());
        assert!(write_vault_note(&vault, "/abs/path", "bad").is_err());

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, vault.join("linkdir")).unwrap();
            assert!(write_vault_note(&vault, "linkdir/escape", "bad").is_err());
            let target_out = outside.join("victim.md");
            fs::write(&target_out, "keep\n").unwrap();
            std::os::unix::fs::symlink(&target_out, vault.join("linkfile.md")).unwrap();
            assert!(write_vault_note(&vault, "linkfile", "bad").is_err());
            assert_eq!(fs::read_to_string(&target_out).unwrap(), "keep\n");
        }

        let p = write_vault_note(&vault, "misc/test_note", "hello").unwrap();
        write_vault_note(&vault, "misc/test_note", "second").unwrap();
        assert_eq!(fs::read_to_string(p).unwrap(), "hello\nsecond\n");
    }
}
