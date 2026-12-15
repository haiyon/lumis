use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{bail, Context, Result};
use walkdir::DirEntry;

/// Upper bound on automatic default worker count to avoid saturating host CPUs and memory.
pub(crate) const DEFAULT_MAX_WORKERS: usize = 8;

/// Hard safety ceiling on explicit `--workers` requests.
pub(crate) const HARD_MAX_WORKERS: usize = 32;

/// Maximum single-file input size (512 MiB) accepted for CLI inspection and processing.
pub(crate) const MAX_SAFE_INPUT_BYTES: u64 = 512 * 1024 * 1024;

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Returns a balanced default worker count (`clamp(cpus / 2, 1, 8)`).
pub(crate) fn default_worker_count() -> usize {
    let cpus = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(2);
    (cpus / 2).clamp(1, DEFAULT_MAX_WORKERS)
}

/// Resolves an optional `--workers` flag into a validated, bounded worker count.
pub(crate) fn resolve_worker_count(requested: Option<usize>) -> Result<usize> {
    let cpus = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(2);
    let upper_bound = cpus.clamp(1, HARD_MAX_WORKERS);

    match requested {
        Some(0) => bail!("--workers must be greater than zero"),
        Some(count) => Ok(count.min(upper_bound).max(1)),
        None => Ok(default_worker_count()),
    }
}

/// Builds a Rayon thread pool bounded by both the resolved worker limit and item count.
pub(crate) fn build_bounded_thread_pool(
    requested_workers: Option<usize>,
    item_count: usize,
    label: &str,
) -> Result<rayon::ThreadPool> {
    let resolved = resolve_worker_count(requested_workers)?;
    let thread_count = resolved.min(item_count.max(1)).max(1);
    rayon::ThreadPoolBuilder::new()
        .num_threads(thread_count)
        .build()
        .with_context(|| format!("failed to build {label} thread pool"))
}

/// Returns `true` for dot-prefixed entries below the traversal root.
pub(crate) fn is_hidden_entry(entry: &DirEntry) -> bool {
    entry.depth() > 0
        && entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with('.'))
}

/// Checks whether `path` is a regular, non-symlink file within `root_canonical` (when supplied)
/// and within `MAX_SAFE_INPUT_BYTES`.
pub(crate) fn is_safe_regular_file(path: &Path, root_canonical: Option<&Path>) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_file() || meta.file_type().is_symlink() {
        return false;
    }
    if meta.len() > MAX_SAFE_INPUT_BYTES {
        return false;
    }
    if let Some(root) = root_canonical {
        let Ok(canonical) = std::fs::canonicalize(path) else {
            return false;
        };
        if !canonical.starts_with(root) {
            return false;
        }
    }
    true
}

/// Validates a direct input path before compression or optimization.
pub(crate) fn validate_input_file_safety(path: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("cannot inspect input file {}", path.display()))?;
    if meta.file_type().is_symlink() {
        let target_meta = std::fs::metadata(path)
            .with_context(|| format!("broken symlink input {}", path.display()))?;
        if !target_meta.is_file() {
            bail!("input path is not a regular file: {}", path.display());
        }
        if target_meta.len() > MAX_SAFE_INPUT_BYTES {
            bail!(
                "input file exceeds maximum safe size ({} bytes): {}",
                MAX_SAFE_INPUT_BYTES,
                path.display()
            );
        }
        return Ok(());
    }
    if !meta.is_file() {
        bail!("input path is not a regular file: {}", path.display());
    }
    if meta.len() > MAX_SAFE_INPUT_BYTES {
        bail!(
            "input file exceeds maximum safe size ({} bytes): {}",
            MAX_SAFE_INPUT_BYTES,
            path.display()
        );
    }
    Ok(())
}

/// Generates a unique hidden sibling temp path preserving the destination file extension.
fn staging_path_for(target_path: &Path, suffix: &str) -> PathBuf {
    let parent = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let pid = std::process::id();
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let ext = target_path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty());

    let file_name = match ext {
        Some(ext) => format!(".lumis-{suffix}-{pid}-{seq}.{ext}"),
        None => format!(".lumis-{suffix}-{pid}-{seq}"),
    };
    parent.join(file_name)
}

/// Replaces `target_path` with `staging` safely across Unix and Windows.
pub(crate) fn replace_file_atomically(staging: &Path, target_path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        std::fs::rename(staging, target_path)
            .with_context(|| format!("failed to finalize output file {}", target_path.display()))?;
        Ok(())
    }

    #[cfg(windows)]
    {
        if !target_path.exists() {
            std::fs::rename(staging, target_path).with_context(|| {
                format!("failed to finalize output file {}", target_path.display())
            })?;
            return Ok(());
        }
        let backup = staging_path_for(target_path, "bak");
        std::fs::rename(target_path, &backup).with_context(|| {
            format!(
                "failed to stage backup for existing output {}",
                target_path.display()
            )
        })?;
        match std::fs::rename(staging, target_path) {
            Ok(()) => {
                let _ = std::fs::remove_file(&backup);
                Ok(())
            }
            Err(error) => {
                let _ = std::fs::rename(&backup, target_path);
                Err(error).with_context(|| {
                    format!("failed to finalize output file {}", target_path.display())
                })
            }
        }
    }
}

/// Writes output via a sibling temporary file and replaces `target_path` on success,
/// removing the temporary file if the operation fails so partial outputs are never left behind.
pub(crate) fn write_output_atomically<T, F>(target_path: &Path, writer: F) -> Result<T>
where
    F: FnOnce(&Path) -> Result<T>,
{
    if let Some(parent) = target_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create output directory {}", parent.display()))?;
    }

    let staging = staging_path_for(target_path, "tmp");
    match writer(&staging) {
        Ok(value) => {
            if let Err(error) = replace_file_atomically(&staging, target_path) {
                let _ = std::fs::remove_file(&staging);
                return Err(error);
            }
            Ok(value)
        }
        Err(error) => {
            let _ = std::fs::remove_file(&staging);
            Err(error)
        }
    }
}
