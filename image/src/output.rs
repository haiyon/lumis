use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::api::LumisError;

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

static STAGED_OUTPUT_NONCE: AtomicU64 = AtomicU64::new(0);

/// RAII handle for a staged temporary file created adjacent to the final output.
/// Deletes the temporary file on drop unless committed cleanly via `commit_to` or `discard`.
pub(crate) struct StagedOutput {
    path: PathBuf,
    armed: bool,
}

impl StagedOutput {
    pub(crate) fn reserve(output: &Path) -> Result<Self, LumisError> {
        let path = staged_output_path(output)?;
        Ok(Self { path, armed: true })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn discard(mut self) -> Result<(), LumisError> {
        if self.path.exists() {
            fs::remove_file(&self.path)?;
        }
        self.armed = false;
        Ok(())
    }

    pub(crate) fn commit_to(mut self, output: &Path) -> Result<(), LumisError> {
        enforce_private_permissions(&self.path)?;
        replace_file(&self.path, output)?;
        self.armed = false;
        Ok(())
    }
}

impl Drop for StagedOutput {
    fn drop(&mut self) {
        if self.armed && self.path.exists() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub(crate) fn staged_output_path(output: &Path) -> Result<PathBuf, LumisError> {
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let base_name = output
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("lumis-output");
    for _ in 0..128 {
        let nonce = STAGED_OUTPUT_NONCE.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{base_name}.{}.{}.tmp", process::id(), nonce));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        match options.open(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }

    Err(LumisError::Io(format!(
        "failed to reserve a temporary output beside {}",
        output.display()
    )))
}

pub(crate) fn write_staged_bytes(path: &Path, data: &[u8]) -> Result<(), LumisError> {
    let mut options = OpenOptions::new();
    options.write(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

pub(crate) fn copy_original_to_output(input: &Path, output: &Path) -> Result<(), LumisError> {
    if input == output {
        return Ok(());
    }
    let staged = StagedOutput::reserve(output)?;
    fs::copy(input, staged.path())?;
    staged.commit_to(output)
}

/// Replaces `output` with `staged_output` safely across Unix and Windows.
pub(crate) fn replace_file(staged_output: &Path, output: &Path) -> Result<(), LumisError> {
    #[cfg(unix)]
    {
        fs::rename(staged_output, output)?;
        Ok(())
    }

    #[cfg(windows)]
    {
        if !output.exists() {
            fs::rename(staged_output, output)?;
            return Ok(());
        }
        let parent = output
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let base_name = output
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("lumis-output");
        let nonce = STAGED_OUTPUT_NONCE.fetch_add(1, Ordering::Relaxed);
        let backup = parent.join(format!(".{base_name}.{}.{}.bak", process::id(), nonce));

        fs::rename(output, &backup)?;
        match fs::rename(staged_output, output) {
            Ok(()) => {
                let _ = fs::remove_file(&backup);
                Ok(())
            }
            Err(error) => {
                let _ = fs::rename(&backup, output);
                Err(error.into())
            }
        }
    }
}

fn enforce_private_permissions(path: &Path) -> Result<(), LumisError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}
