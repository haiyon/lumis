use lumis_audio::AudioCapabilities;
use lumis_image::ImageFormat;
use lumis_video::FfmpegToolchain;
use serde::Serialize;

#[derive(Serialize)]
pub(crate) struct InfoJsonOutput {
    pub(crate) version: String,
    pub(crate) os: String,
    pub(crate) arch: String,
    pub(crate) default_workers: usize,
    pub(crate) max_workers: usize,
    pub(crate) supported_formats: Vec<String>,
    pub(crate) max_input_bytes: u64,
    pub(crate) max_image_width: u32,
    pub(crate) max_image_height: u32,
    pub(crate) max_image_pixels: u64,
    pub(crate) max_webp_dimension: u32,
    pub(crate) audio_builtin: AudioCapabilities,
    pub(crate) ffmpeg: FfmpegToolchain,
}

#[derive(Serialize)]
pub(crate) struct InspectJsonOutput {
    pub(crate) input: String,
    pub(crate) format: String,
    pub(crate) file_size: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) has_alpha: bool,
    pub(crate) sha256: String,
    pub(crate) dhash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dominant_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) palette: Option<Vec<PaletteSwatchJson>>,
}

#[derive(Serialize)]
pub(crate) struct AnalyzeJsonOutput {
    pub(crate) input: String,
    pub(crate) format: String,
    pub(crate) file_size: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) has_alpha: bool,
}

#[derive(Serialize)]
pub(crate) struct CompressJsonOutput {
    pub(crate) input: String,
    pub(crate) output: String,
    pub(crate) format: String,
    pub(crate) original_size: u64,
    pub(crate) optimized_size: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) savings_bytes: i64,
    pub(crate) savings_percent: f64,
    pub(crate) skipped_because_larger: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) ssim: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) psnr: Option<f64>,
}

#[derive(Serialize)]
pub(crate) struct SvgJsonOutput {
    pub(crate) input: String,
    pub(crate) output: String,
    pub(crate) original_size: u64,
    pub(crate) optimized_size: u64,
    pub(crate) savings_bytes: i64,
    pub(crate) savings_percent: f64,
    pub(crate) skipped_because_larger: bool,
}

#[derive(Serialize)]
pub(crate) struct FingerprintJsonOutput {
    pub(crate) input: String,
    pub(crate) file_size: u64,
    pub(crate) sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dhash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dominant_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) format: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct PaletteSwatchJson {
    pub(crate) hex: String,
    pub(crate) r: u8,
    pub(crate) g: u8,
    pub(crate) b: u8,
    pub(crate) coverage: f64,
}

#[derive(Serialize)]
pub(crate) struct PaletteJsonOutput {
    pub(crate) input: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dominant_color: Option<String>,
    pub(crate) swatches: Vec<PaletteSwatchJson>,
}

#[derive(Serialize)]
pub(crate) struct CompareJsonOutput {
    pub(crate) left: String,
    pub(crate) right: String,
    pub(crate) exact_match: bool,
    pub(crate) score: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dhash_distance: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) color_distance: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) aspect_similarity: Option<f64>,
    pub(crate) left_size: u64,
    pub(crate) right_size: u64,
    pub(crate) size_delta_bytes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) left_dimensions: Option<[u32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) right_dimensions: Option<[u32; 2]>,
}

pub(crate) fn format_label(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "PNG",
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Gif => "GIF",
        ImageFormat::WebP => "WebP",
        ImageFormat::Avif => "AVIF",
    }
}

pub(crate) fn format_extension(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Gif => "gif",
        ImageFormat::WebP => "webp",
        ImageFormat::Avif => "avif",
    }
}

pub(crate) fn format_byte_count(bytes: i64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let sign = if bytes < 0 { "-" } else { "" };
    let mut size = bytes.unsigned_abs() as f64;
    let mut unit_idx = 0;
    while size >= 1024.0 && unit_idx < units.len() - 1 {
        size /= 1024.0;
        unit_idx += 1;
    }
    format!("{sign}{size:.2} {}", units[unit_idx])
}

pub(crate) fn print_metrics(ssim: Option<f64>, psnr: Option<f64>) {
    print_metrics_with_indent(ssim, psnr, "");
}

pub(crate) fn print_metrics_with_indent(ssim: Option<f64>, psnr: Option<f64>, indent: &str) {
    match (ssim, psnr) {
        (Some(ssim), Some(psnr)) => {
            println!("{indent}SSIM: {ssim:.4}");
            if psnr.is_infinite() {
                println!("{indent}PSNR: inf dB");
            } else {
                println!("{indent}PSNR: {psnr:.2} dB");
            }
        }
        _ => println!("{indent}Metrics: unavailable"),
    }
}
