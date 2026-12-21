use std::path::Path;

use crate::error::VideoError;

/// Maximum media input file size accepted by `lumis_video` (4 GiB).
pub const MAX_VIDEO_INPUT_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Maximum number of characters retained from external `ffmpeg`/`ffprobe` stderr diagnostics.
pub const MAX_STDERR_DIAGNOSTIC_CHARS: usize = 600;

/// Validates that `path` is a non-empty regular file (never a symbolic link) within `MAX_VIDEO_INPUT_BYTES`.
pub fn validate_video_input(path: &Path) -> Result<u64, VideoError> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(VideoError::InvalidInput(format!(
            "refusing to read symbolic link: {}",
            path.display()
        )));
    }
    if !meta.is_file() {
        return Err(VideoError::InvalidInput(format!(
            "input path is not a regular file: {}",
            path.display()
        )));
    }
    if meta.len() == 0 {
        return Err(VideoError::InvalidInput(format!(
            "input file is empty: {}",
            path.display()
        )));
    }
    if meta.len() > MAX_VIDEO_INPUT_BYTES {
        return Err(VideoError::InvalidInput(format!(
            "input file exceeds maximum supported video size ({} bytes): {}",
            MAX_VIDEO_INPUT_BYTES,
            path.display()
        )));
    }
    Ok(meta.len())
}

/// Truncates external process stderr output cleanly for concise error diagnostics.
pub(crate) fn summarize_stderr(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let trimmed = text.trim();
    if trimmed.chars().count() <= MAX_STDERR_DIAGNOSTIC_CHARS {
        return trimmed.to_string();
    }
    let truncated: String = trimmed.chars().take(MAX_STDERR_DIAGNOSTIC_CHARS).collect();
    format!("{truncated}... (truncated)")
}
