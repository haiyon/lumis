use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde::Serialize;

use crate::error::VideoError;

/// Hardware video encoders probed from `ffmpeg -hide_banner -encoders`.
const KNOWN_HW_ENCODERS: &[&str] = &[
    "h264_videotoolbox",
    "hevc_videotoolbox",
    "h264_nvenc",
    "hevc_nvenc",
    "av1_nvenc",
    "h264_qsv",
    "hevc_qsv",
    "av1_qsv",
    "h264_amf",
    "hevc_amf",
    "h264_vaapi",
    "hevc_vaapi",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedVideoCodec {
    H264,
    Hevc,
    Av1,
    Vp9,
}

impl ResolvedVideoCodec {
    pub fn label(self) -> &'static str {
        match self {
            ResolvedVideoCodec::H264 => "H.264",
            ResolvedVideoCodec::Hevc => "HEVC",
            ResolvedVideoCodec::Av1 => "AV1",
            ResolvedVideoCodec::Vp9 => "VP9",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct FfmpegToolchain {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ffmpeg_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ffmpeg_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ffprobe_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ffprobe_version: Option<String>,
    pub hw_encoders: Vec<String>,
}

static CACHED_TOOLCHAIN: OnceLock<FfmpegToolchain> = OnceLock::new();

impl FfmpegToolchain {
    /// Detects the host `ffmpeg`/`ffprobe` toolchain once per process and caches the result.
    pub fn detect() -> Self {
        CACHED_TOOLCHAIN.get_or_init(Self::detect_fresh).clone()
    }

    /// Performs an uncached host probe for `ffmpeg`, `ffprobe`, and hardware video encoders.
    pub fn detect_fresh() -> Self {
        let ffmpeg_bin = find_binary("ffmpeg");
        let ffprobe_bin = find_binary("ffprobe");

        let ffmpeg_version = ffmpeg_bin.as_deref().and_then(probe_binary_version);
        let ffprobe_version = ffprobe_bin.as_deref().and_then(probe_binary_version);
        let hw_encoders = ffmpeg_bin
            .as_deref()
            .map(detect_hw_encoders)
            .unwrap_or_default();

        Self {
            available: ffmpeg_bin.is_some(),
            ffmpeg_path: ffmpeg_bin.map(|p| p.display().to_string()),
            ffmpeg_version,
            ffprobe_path: ffprobe_bin.map(|p| p.display().to_string()),
            ffprobe_version,
            hw_encoders,
        }
    }

    pub fn ffmpeg_binary(&self) -> Option<PathBuf> {
        self.ffmpeg_path.as_ref().map(PathBuf::from)
    }

    pub fn ffprobe_binary(&self) -> Option<PathBuf> {
        self.ffprobe_path.as_ref().map(PathBuf::from)
    }

    pub fn pick_hw_encoder(&self, codec: ResolvedVideoCodec) -> Option<&str> {
        let candidates: &[&str] = match codec {
            ResolvedVideoCodec::H264 => &[
                "h264_videotoolbox",
                "h264_nvenc",
                "h264_qsv",
                "h264_amf",
                "h264_vaapi",
            ],
            ResolvedVideoCodec::Hevc => &[
                "hevc_videotoolbox",
                "hevc_nvenc",
                "hevc_qsv",
                "hevc_amf",
                "hevc_vaapi",
            ],
            ResolvedVideoCodec::Av1 => &["av1_nvenc", "av1_qsv"],
            ResolvedVideoCodec::Vp9 => &[],
        };
        candidates
            .iter()
            .copied()
            .find(|candidate| self.hw_encoders.iter().any(|enc| enc == candidate))
    }
}

pub fn missing_ffmpeg_error(feature: &str) -> VideoError {
    let hint = if cfg!(target_os = "macos") {
        "Install with Homebrew: `brew install ffmpeg`"
    } else if cfg!(target_os = "windows") {
        "Install with winget: `winget install Gyan.FFmpeg`"
    } else {
        "Install with your package manager (for example: `sudo apt install ffmpeg`)"
    };
    VideoError::MissingToolchain(format!(
        "{feature} requires `ffmpeg` on PATH, but no `ffmpeg` binary was detected. {hint}"
    ))
}

/// Detects the default Linux VAAPI DRM render node when available.
pub(crate) fn detect_vaapi_device() -> Option<&'static str> {
    #[cfg(target_os = "linux")]
    {
        for node in ["/dev/dri/renderD128", "/dev/dri/renderD129"] {
            if Path::new(node).exists() {
                return Some(node);
            }
        }
    }
    None
}

fn find_binary(name: &str) -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };

    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join(&exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    #[cfg(unix)]
    {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
            let candidate = Path::new(dir).join(&exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

fn probe_binary_version(binary: &Path) -> Option<String> {
    let output = Command::new(binary).arg("-version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let first_line = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()?
        .trim()
        .to_string();
    let parts: Vec<&str> = first_line.split_whitespace().collect();
    if parts.len() >= 3 && parts[1].eq_ignore_ascii_case("version") {
        Some(parts[2].to_string())
    } else {
        Some(first_line)
    }
}

fn detect_hw_encoders(ffmpeg: &Path) -> Vec<String> {
    let Ok(output) = Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut found = Vec::new();
    for line in stdout.lines() {
        let mut cols = line.split_whitespace();
        let Some(_flags) = cols.next() else {
            continue;
        };
        let Some(name) = cols.next() else {
            continue;
        };
        if KNOWN_HW_ENCODERS.contains(&name) && !found.iter().any(|e: &String| e == name) {
            found.push(name.to_string());
        }
    }
    found
}
