use std::path::Path;

use crate::fingerprint::{dhash_hamming_distance, fingerprint_file};
use crate::input::analyze_input;
use crate::limits::{
    MAX_IMAGE_HEIGHT, MAX_IMAGE_PIXELS, MAX_IMAGE_WIDTH, MAX_INPUT_BYTES, MAX_WEBP_DIMENSION,
};
use crate::palette::extract_palette_file;
use crate::pipeline::compress_image;
use crate::similarity::compare_fingerprints;
use crate::svg::optimize_svg_file;

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum LumisError {
    #[error("IO error: {0}")]
    Io(String),
    #[error("Invalid input: {0}")]
    InvalidInput(String),
    #[error("Unsupported format: {0}")]
    UnsupportedFormat(String),
    #[error("Compression error: {0}")]
    Compression(String),
}

impl From<std::io::Error> for LumisError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    WebP,
    Avif,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompressionEffort {
    Fast,
    #[default]
    Balanced,
    Best,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct CompressionOptions {
    #[uniffi(default = 82)]
    pub quality: u8,
    #[uniffi(default = None)]
    pub format: Option<ImageFormat>,
    #[uniffi(default = true)]
    pub prefer_smaller_output: bool,
    #[uniffi(default = None)]
    pub max_dimension: Option<u32>,
    pub effort: CompressionEffort,
    #[uniffi(default = true)]
    pub strip_metadata: bool,
    #[uniffi(default = false)]
    pub strip_exif: bool,
    #[uniffi(default = false)]
    pub strip_gps: bool,
    #[uniffi(default = false)]
    pub preserve_icc: bool,
    #[uniffi(default = false)]
    pub compute_metrics: bool,
    #[uniffi(default = false)]
    pub lossy_png: bool,
}

impl Default for CompressionOptions {
    fn default() -> Self {
        Self {
            quality: 82,
            format: None,
            prefer_smaller_output: true,
            max_dimension: None,
            effort: CompressionEffort::Balanced,
            strip_metadata: true,
            strip_exif: false,
            strip_gps: false,
            preserve_icc: false,
            compute_metrics: false,
            lossy_png: false,
        }
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct EngineCapabilities {
    pub version: String,
    pub supported_formats: Vec<ImageFormat>,
    pub max_input_bytes: u64,
    pub max_image_width: u32,
    pub max_image_height: u32,
    pub max_image_pixels: u64,
    pub max_webp_dimension: u32,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct ImageMetadata {
    pub input_path: String,
    pub detected_format: ImageFormat,
    pub file_size: u64,
    pub width: u32,
    pub height: u32,
    pub has_alpha: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct CompressionResult {
    pub input_path: String,
    pub output_path: String,
    pub output_format: ImageFormat,
    pub original_size: u64,
    pub optimized_size: u64,
    pub savings_bytes: i64,
    pub savings_percent: f64,
    pub width: u32,
    pub height: u32,
    pub ssim: Option<f64>,
    pub psnr: Option<f64>,
    pub skipped_because_larger: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct SvgOptimizationResult {
    pub input_path: String,
    pub output_path: String,
    pub original_size: u64,
    pub optimized_size: u64,
    pub savings_bytes: i64,
    pub savings_percent: f64,
    pub skipped_because_larger: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct AssetFingerprint {
    pub input_path: String,
    pub file_size: u64,
    pub sha256: String,
    pub dhash: Option<String>,
    pub dominant_color: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub detected_format: Option<ImageFormat>,
    pub has_alpha: Option<bool>,
}

/// Combined single-pass image metadata, cryptographic/perceptual fingerprint, and optional palette.
#[derive(uniffi::Record, Clone, Debug)]
pub struct ImageInspectionResult {
    pub metadata: ImageMetadata,
    pub sha256: String,
    pub dhash: String,
    pub dominant_color: Option<String>,
    pub palette: Option<Vec<PaletteSwatch>>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct PaletteSwatch {
    pub hex: String,
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub coverage: f64,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct ColorPaletteResult {
    pub input_path: String,
    pub width: u32,
    pub height: u32,
    pub dominant_color: Option<String>,
    pub swatches: Vec<PaletteSwatch>,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct VisualSimilarityResult {
    pub score: f64,
    pub dhash_distance: Option<u32>,
    pub color_distance: Option<f64>,
    pub aspect_similarity: Option<f64>,
}

#[derive(uniffi::Object)]
pub struct Optimizer;

impl Default for Optimizer {
    fn default() -> Self {
        Self::new()
    }
}

#[uniffi::export]
impl Optimizer {
    #[uniffi::constructor]
    pub fn new() -> Self {
        crate::init_worker_pool_once();
        Self
    }

    pub fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            version: env!("CARGO_PKG_VERSION").to_string(),
            supported_formats: vec![
                ImageFormat::Png,
                ImageFormat::Jpeg,
                ImageFormat::Gif,
                ImageFormat::WebP,
                ImageFormat::Avif,
            ],
            max_input_bytes: MAX_INPUT_BYTES,
            max_image_width: MAX_IMAGE_WIDTH,
            max_image_height: MAX_IMAGE_HEIGHT,
            max_image_pixels: MAX_IMAGE_PIXELS,
            max_webp_dimension: MAX_WEBP_DIMENSION,
        }
    }

    pub fn analyze(&self, input_path: String) -> Result<ImageMetadata, LumisError> {
        analyze_input(Path::new(&input_path))
    }

    /// Inspects an image (metadata, SHA-256, dHash, dominant color, and optional palette) in one pass.
    #[uniffi::method(default(palette_colors = None))]
    pub fn inspect(
        &self,
        input_path: String,
        palette_colors: Option<u32>,
    ) -> Result<ImageInspectionResult, LumisError> {
        crate::fingerprint::inspect_image_file(input_path, palette_colors)
    }

    pub fn sha256_file(&self, input_path: String) -> Result<String, LumisError> {
        crate::fingerprint::sha256_validated_file(Path::new(&input_path))
    }

    pub fn compress(
        &self,
        input_path: String,
        output_path: String,
        options: CompressionOptions,
    ) -> Result<CompressionResult, LumisError> {
        compress_image(input_path, output_path, options)
    }

    #[uniffi::method(default(precision = None, prefer_smaller_output = true))]
    pub fn optimize_svg(
        &self,
        input_path: String,
        output_path: String,
        precision: Option<u8>,
        prefer_smaller_output: bool,
    ) -> Result<SvgOptimizationResult, LumisError> {
        optimize_svg_file(input_path, output_path, precision, prefer_smaller_output)
    }

    pub fn fingerprint(&self, input_path: String) -> Result<AssetFingerprint, LumisError> {
        fingerprint_file(input_path)
    }

    pub fn hamming_distance(&self, hash_a: String, hash_b: String) -> Result<u32, LumisError> {
        dhash_hamming_distance(&hash_a, &hash_b)
    }

    #[uniffi::method(default(max_colors = None))]
    pub fn extract_palette(
        &self,
        input_path: String,
        max_colors: Option<u32>,
    ) -> Result<ColorPaletteResult, LumisError> {
        extract_palette_file(input_path, max_colors.unwrap_or(6))
    }

    pub fn compare_similarity(
        &self,
        a: AssetFingerprint,
        b: AssetFingerprint,
    ) -> VisualSimilarityResult {
        compare_fingerprints(&a, &b)
    }
}
