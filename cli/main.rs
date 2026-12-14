mod batch;
mod dedupe;
mod ext;
mod safety;
mod similar;

#[cfg(test)]
mod tests;

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use lumis_image::{CompressionEffort, CompressionOptions, ImageFormat, Optimizer};
use serde::Serialize;

use crate::batch::{
    build_batch_report, collect_batch_entries, format_byte_count, run_batch,
    validate_batch_directory_boundaries, BatchItemReport, BatchReport,
};
use crate::dedupe::scan_duplicates;
use crate::ext::{init_extension, validate_extensions};
use crate::similar::find_similar_images;

#[derive(Parser, Debug)]
#[command(
    name = "lumis",
    about = "CLI utilities for the Gloso media optimization and asset management engine"
)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Subcommand, Debug)]
pub(crate) enum Command {
    /// Inspect a supported image file and print its metadata.
    Analyze {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        /// Emit metadata as JSON instead of human-readable text.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Compress a supported image input (.png, .jpeg, .gif, .webp, .avif) to a target path.
    Compress {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        #[arg(short, long, value_name = "OUTPUT")]
        output: PathBuf,
        #[arg(short, long, default_value_t = 82)]
        quality: u8,
        #[arg(long)]
        format: Option<FormatArg>,
        /// Keep original when compressed output is not smaller unless --no-prefer-smaller-output is set.
        #[arg(
            long,
            action = clap::ArgAction::Set,
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            overrides_with = "no_prefer_smaller_output"
        )]
        prefer_smaller_output: bool,
        /// Always keep the re-encoded output even when it is larger than the input.
        #[arg(long = "no-prefer-smaller-output", action = clap::ArgAction::SetTrue)]
        no_prefer_smaller_output: bool,
        #[arg(long)]
        max_dimension: Option<u32>,
        #[arg(long, value_enum, default_value_t = EffortArg::Balanced)]
        effort: EffortArg,
        /// Strip image metadata unless --no-strip-metadata is set.
        #[arg(
            long,
            action = clap::ArgAction::Set,
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            overrides_with = "no_strip_metadata"
        )]
        strip_metadata: bool,
        /// Preserve image metadata unless selectively stripped by --strip-exif or --strip-gps.
        #[arg(long = "no-strip-metadata", action = clap::ArgAction::SetTrue)]
        no_strip_metadata: bool,
        #[arg(long, default_value_t = false)]
        strip_exif: bool,
        #[arg(long, default_value_t = false)]
        strip_gps: bool,
        #[arg(long, default_value_t = false)]
        preserve_icc: bool,
        /// Enable lossy palette quantization + Floyd-Steinberg dithering for PNG output.
        #[arg(long, default_value_t = false)]
        lossy_png: bool,
        /// Emit compression result as JSON instead of human-readable text.
        #[arg(long, default_value_t = false)]
        json: bool,
        #[arg(long, default_value_t = false)]
        metrics: bool,
    },
    /// Batch compress supported images using either a glob pattern or an input directory.
    Batch {
        /// Glob pattern for input files (for example: "photos/**/*.{png,jpg,avif,gif}").
        #[arg(long, conflicts_with = "input_dir")]
        pattern: Option<String>,
        /// Input directory to scan recursively for supported images.
        #[arg(long, value_name = "DIR", conflicts_with = "pattern")]
        input_dir: Option<PathBuf>,
        /// Output directory.
        #[arg(short, long)]
        output_dir: PathBuf,
        #[arg(short, long, default_value_t = 82)]
        quality: u8,
        #[arg(long)]
        format: Option<FormatArg>,
        /// Keep original when compressed output is not smaller unless --no-prefer-smaller-output is set.
        #[arg(
            long,
            action = clap::ArgAction::Set,
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            overrides_with = "no_prefer_smaller_output"
        )]
        prefer_smaller_output: bool,
        /// Always keep the re-encoded output even when it is larger than the input.
        #[arg(long = "no-prefer-smaller-output", action = clap::ArgAction::SetTrue)]
        no_prefer_smaller_output: bool,
        #[arg(long)]
        max_dimension: Option<u32>,
        #[arg(long, value_enum, default_value_t = EffortArg::Balanced)]
        effort: EffortArg,
        /// Strip image metadata unless --no-strip-metadata is set.
        #[arg(
            long,
            action = clap::ArgAction::Set,
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            overrides_with = "no_strip_metadata"
        )]
        strip_metadata: bool,
        /// Preserve image metadata unless selectively stripped by --strip-exif or --strip-gps.
        #[arg(long = "no-strip-metadata", action = clap::ArgAction::SetTrue)]
        no_strip_metadata: bool,
        #[arg(long, default_value_t = false)]
        strip_exif: bool,
        #[arg(long, default_value_t = false)]
        strip_gps: bool,
        #[arg(long, default_value_t = false)]
        preserve_icc: bool,
        /// Enable lossy palette quantization + Floyd-Steinberg dithering for PNG output.
        #[arg(long, default_value_t = false)]
        lossy_png: bool,
        /// Number of parallel workers (default is Rayon automatic sizing).
        #[arg(short, long)]
        workers: Option<usize>,
        /// Emit a JSON report instead of the standard text summary.
        #[arg(long, default_value_t = false)]
        json: bool,
        /// Include SSIM and PSNR metrics in text and JSON output when available.
        #[arg(long, default_value_t = false)]
        metrics: bool,
    },
    /// Optimize an SVG file by stripping comments, editor metadata, and trimming numeric precision.
    Svg {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        #[arg(short, long, value_name = "OUTPUT")]
        output: PathBuf,
        /// Decimal digits to preserve for numeric coordinates (0..=6, default 2).
        #[arg(short, long)]
        precision: Option<u8>,
        /// Keep original when optimized output is not smaller unless --no-prefer-smaller-output is set.
        #[arg(
            long,
            action = clap::ArgAction::Set,
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            overrides_with = "no_prefer_smaller_output"
        )]
        prefer_smaller_output: bool,
        /// Always write the optimized SVG even if it is not smaller than the input.
        #[arg(long = "no-prefer-smaller-output", action = clap::ArgAction::SetTrue)]
        no_prefer_smaller_output: bool,
        /// Emit optimization result as JSON instead of human-readable text.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Compute SHA-256, 64-bit perceptual dHash, and dominant color fingerprint for any asset file.
    Fingerprint {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        /// Emit fingerprint as JSON instead of human-readable text.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Extract a perceptual multi-color palette (#RRGGBB swatches with coverage) from an image.
    Palette {
        #[arg(value_name = "INPUT")]
        input: PathBuf,
        /// Maximum number of distinct palette colors to extract (1..=16, default 6).
        #[arg(short, long, default_value_t = 6)]
        colors: u32,
        /// Emit palette as JSON instead of human-readable text.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Find visually similar images in a directory using dHash, dominant color, and aspect ratio.
    Similar {
        #[arg(value_name = "TARGET")]
        target: PathBuf,
        #[arg(value_name = "DIR")]
        dir: PathBuf,
        /// Maximum number of matches to return (default 12).
        #[arg(short, long, default_value_t = 12)]
        limit: usize,
        /// Minimum similarity score (0.0..=1.0, default 0.35).
        #[arg(long, default_value_t = 0.35)]
        min_score: f64,
        /// Number of parallel workers.
        #[arg(short, long)]
        workers: Option<usize>,
        /// Emit similarity results as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Scan a directory in parallel for exact (SHA-256) and visually similar (dHash) duplicates.
    Dedupe {
        #[arg(value_name = "DIR")]
        dir: PathBuf,
        /// Maximum Hamming distance (0..=64) to treat two images as visually similar.
        #[arg(short, long, default_value_t = 5)]
        threshold: u32,
        /// Only detect byte-identical SHA-256 duplicates and skip perceptual dHash comparison.
        #[arg(long, default_value_t = false)]
        exact_only: bool,
        /// Number of parallel workers.
        #[arg(short, long)]
        workers: Option<usize>,
        /// Emit duplicate scan report as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Scaffold or validate standard package.json-based Gloso extensions.
    Ext {
        #[command(subcommand)]
        action: ExtCommand,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum ExtCommand {
    /// Initialize a new Gloso extension directory with a standard package.json manifest.
    Init {
        /// Human-readable name for the extension.
        #[arg(value_name = "NAME")]
        name: String,
        /// Target directory (defaults to the slugified extension name).
        #[arg(short, long, value_name = "DIR")]
        dir: Option<PathBuf>,
        /// Extension capability (ocr, translation, upload, textAction).
        #[arg(short, long, default_value = "translation")]
        capability: String,
        /// Reverse-DNS extension identifier (defaults to local.gloso.<slug>).
        #[arg(long)]
        identifier: Option<String>,
    },
    /// Validate one or more Gloso extension package.json manifests.
    Validate {
        /// Extension directory, parent directory of extensions, or package.json path.
        #[arg(value_name = "PATH")]
        path: PathBuf,
        /// Emit validation report as JSON.
        #[arg(long, default_value_t = false)]
        json: bool,
    },
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub(crate) enum FormatArg {
    Png,
    Jpeg,
    Gif,
    Webp,
    Avif,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub(crate) enum EffortArg {
    Fast,
    Balanced,
    Best,
}

impl From<FormatArg> for ImageFormat {
    fn from(value: FormatArg) -> Self {
        match value {
            FormatArg::Png => ImageFormat::Png,
            FormatArg::Jpeg => ImageFormat::Jpeg,
            FormatArg::Gif => ImageFormat::Gif,
            FormatArg::Webp => ImageFormat::WebP,
            FormatArg::Avif => ImageFormat::Avif,
        }
    }
}

impl From<EffortArg> for CompressionEffort {
    fn from(value: EffortArg) -> Self {
        match value {
            EffortArg::Fast => CompressionEffort::Fast,
            EffortArg::Balanced => CompressionEffort::Balanced,
            EffortArg::Best => CompressionEffort::Best,
        }
    }
}

#[derive(Copy, Clone)]
pub(crate) struct CompressionOptionArgs {
    pub(crate) quality: u8,
    pub(crate) format: Option<FormatArg>,
    pub(crate) prefer_smaller_output: bool,
    pub(crate) max_dimension: Option<u32>,
    pub(crate) effort: EffortArg,
    pub(crate) strip_metadata: bool,
    pub(crate) strip_exif: bool,
    pub(crate) strip_gps: bool,
    pub(crate) preserve_icc: bool,
    pub(crate) compute_metrics: bool,
    pub(crate) lossy_png: bool,
}

#[derive(Serialize)]
struct AnalyzeJsonOutput {
    input: String,
    format: String,
    file_size: u64,
    width: u32,
    height: u32,
    has_alpha: bool,
}

#[derive(Serialize)]
struct CompressJsonOutput {
    input: String,
    output: String,
    format: String,
    original_size: u64,
    optimized_size: u64,
    width: u32,
    height: u32,
    savings_bytes: i64,
    savings_percent: f64,
    skipped_because_larger: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    ssim: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    psnr: Option<f64>,
}

#[derive(Serialize)]
struct SvgJsonOutput {
    input: String,
    output: String,
    original_size: u64,
    optimized_size: u64,
    savings_bytes: i64,
    savings_percent: f64,
    skipped_because_larger: bool,
}

#[derive(Serialize)]
struct FingerprintJsonOutput {
    input: String,
    file_size: u64,
    sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    dhash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dominant_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<String>,
}

#[derive(Serialize)]
struct PaletteSwatchJson {
    hex: String,
    r: u8,
    g: u8,
    b: u8,
    coverage: f64,
}

#[derive(Serialize)]
struct PaletteJsonOutput {
    input: String,
    width: u32,
    height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    dominant_color: Option<String>,
    swatches: Vec<PaletteSwatchJson>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let optimizer = Optimizer::new();

    match cli.command {
        Command::Analyze { input, json } => {
            let metadata = optimizer
                .analyze(input.display().to_string())
                .with_context(|| format!("failed to analyze {}", input.display()))?;

            if json {
                let payload = AnalyzeJsonOutput {
                    input: metadata.input_path,
                    format: format_label(metadata.detected_format).to_string(),
                    file_size: metadata.file_size,
                    width: metadata.width,
                    height: metadata.height,
                    has_alpha: metadata.has_alpha,
                };
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!("Input: {}", metadata.input_path);
                println!("Format: {}", format_label(metadata.detected_format));
                println!("Size: {} bytes", metadata.file_size);
                println!("Dimensions: {}x{}", metadata.width, metadata.height);
                println!("Alpha: {}", if metadata.has_alpha { "yes" } else { "no" });
            }
        }
        Command::Compress {
            input,
            output,
            quality,
            format,
            prefer_smaller_output,
            no_prefer_smaller_output,
            max_dimension,
            effort,
            strip_metadata,
            no_strip_metadata,
            strip_exif,
            strip_gps,
            preserve_icc,
            lossy_png,
            json,
            metrics,
        } => {
            let options = build_compression_options(CompressionOptionArgs {
                quality,
                format,
                prefer_smaller_output: prefer_smaller_output && !no_prefer_smaller_output,
                max_dimension,
                effort,
                strip_metadata: strip_metadata && !no_strip_metadata,
                strip_exif,
                strip_gps,
                preserve_icc,
                compute_metrics: metrics,
                lossy_png,
            });

            safety::validate_input_file_safety(&input)?;
            let mut result = safety::write_output_atomically(&output, |staged_output| {
                optimizer
                    .compress(
                        input.display().to_string(),
                        staged_output.display().to_string(),
                        options.clone(),
                    )
                    .with_context(|| {
                        format!(
                            "failed to compress {} -> {}",
                            input.display(),
                            output.display()
                        )
                    })
            })?;
            result.output_path = output.display().to_string();

            if json {
                let payload = CompressJsonOutput {
                    input: result.input_path,
                    output: result.output_path,
                    format: format_label(result.output_format).to_string(),
                    original_size: result.original_size,
                    optimized_size: result.optimized_size,
                    width: result.width,
                    height: result.height,
                    savings_bytes: result.savings_bytes,
                    savings_percent: result.savings_percent,
                    skipped_because_larger: result.skipped_because_larger,
                    ssim: if metrics { result.ssim } else { None },
                    psnr: if metrics { result.psnr } else { None },
                };
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!("Input: {}", result.input_path);
                println!("Output: {}", result.output_path);
                println!("Format: {}", format_label(result.output_format));
                println!("Original: {} bytes", result.original_size);
                println!("Optimized: {} bytes", result.optimized_size);
                println!("Dimensions: {}x{}", result.width, result.height);
                println!(
                    "Savings: {} bytes ({:.2}%)",
                    result.savings_bytes, result.savings_percent
                );
                println!(
                    "Result: {}",
                    if result.skipped_because_larger {
                        "kept original because optimized output was larger"
                    } else {
                        "optimized output written"
                    }
                );
                if metrics {
                    print_metrics(result.ssim, result.psnr);
                }
            }
        }
        Command::Batch {
            pattern,
            input_dir,
            output_dir,
            quality,
            format,
            prefer_smaller_output,
            no_prefer_smaller_output,
            max_dimension,
            effort,
            strip_metadata,
            no_strip_metadata,
            strip_exif,
            strip_gps,
            preserve_icc,
            lossy_png,
            workers,
            json,
            metrics,
        } => {
            if workers == Some(0) {
                bail!("--workers must be greater than zero");
            }
            if !output_dir.exists() {
                std::fs::create_dir_all(&output_dir).with_context(|| {
                    format!("failed to create output directory {}", output_dir.display())
                })?;
            }

            if let Some(input_dir) = input_dir.as_deref() {
                validate_batch_directory_boundaries(input_dir, &output_dir)?;
            }

            let entries = collect_batch_entries(pattern.as_deref(), input_dir.as_deref())?;
            if entries.is_empty() {
                let empty_report = BatchReport {
                    total_items: 0,
                    successes: 0,
                    failures: 0,
                    total_savings_bytes: 0,
                    total_savings_human: format_byte_count(0),
                    results: Vec::new(),
                };

                if json {
                    println!("{}", serde_json::to_string_pretty(&empty_report)?);
                } else {
                    println!("No supported files found for batch processing.");
                }
                return Ok(());
            }

            if !json {
                eprintln!(
                    "Found {} files. Starting batch processing...",
                    entries.len()
                );
            }

            let options = build_compression_options(CompressionOptionArgs {
                quality,
                format,
                prefer_smaller_output: prefer_smaller_output && !no_prefer_smaller_output,
                max_dimension,
                effort,
                strip_metadata: strip_metadata && !no_strip_metadata,
                strip_exif,
                strip_gps,
                preserve_icc,
                compute_metrics: metrics,
                lossy_png,
            });

            let reports = run_batch(&entries, &output_dir, options, workers, metrics)?;
            let report = build_batch_report(reports);

            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                for result in &report.results {
                    match result {
                        BatchItemReport::Success {
                            input, ssim, psnr, ..
                        } => {
                            println!("✓ {}", input);
                            if metrics {
                                print_metrics_with_indent(*ssim, *psnr, "  ");
                            }
                        }
                        BatchItemReport::Failure { input, error } => {
                            eprintln!("✗ {}: {}", input, error)
                        }
                    }
                }

                println!("\nBatch Summary:");
                println!("  Total:     {}", report.total_items);
                println!("  Success:   {}", report.successes);
                println!("  Failures:  {}", report.failures);
                println!(
                    "  Net Savings: {} ({})",
                    report.total_savings_bytes, report.total_savings_human
                );
            }

            if report.failures > 0 {
                bail!("batch processing failed for {} item(s)", report.failures);
            }
        }
        Command::Svg {
            input,
            output,
            precision,
            prefer_smaller_output,
            no_prefer_smaller_output,
            json,
        } => {
            safety::validate_input_file_safety(&input)?;
            let mut result = safety::write_output_atomically(&output, |staged_output| {
                optimizer
                    .optimize_svg(
                        input.display().to_string(),
                        staged_output.display().to_string(),
                        precision,
                        prefer_smaller_output && !no_prefer_smaller_output,
                    )
                    .with_context(|| {
                        format!(
                            "failed to optimize SVG {} -> {}",
                            input.display(),
                            output.display()
                        )
                    })
            })?;
            result.output_path = output.display().to_string();

            if json {
                let payload = SvgJsonOutput {
                    input: result.input_path,
                    output: result.output_path,
                    original_size: result.original_size,
                    optimized_size: result.optimized_size,
                    savings_bytes: result.savings_bytes,
                    savings_percent: result.savings_percent,
                    skipped_because_larger: result.skipped_because_larger,
                };
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!("Input: {}", result.input_path);
                println!("Output: {}", result.output_path);
                println!("Original: {} bytes", result.original_size);
                println!("Optimized: {} bytes", result.optimized_size);
                println!(
                    "Savings: {} bytes ({:.2}%)",
                    result.savings_bytes, result.savings_percent
                );
            }
        }
        Command::Fingerprint { input, json } => {
            let fp = optimizer
                .fingerprint(input.display().to_string())
                .with_context(|| format!("failed to fingerprint {}", input.display()))?;

            if json {
                let payload = FingerprintJsonOutput {
                    input: fp.input_path,
                    file_size: fp.file_size,
                    sha256: fp.sha256,
                    dhash: fp.dhash,
                    dominant_color: fp.dominant_color,
                    width: fp.width,
                    height: fp.height,
                    format: fp.detected_format.map(|f| format_label(f).to_string()),
                };
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!("Input: {}", fp.input_path);
                println!("Size: {} bytes", fp.file_size);
                println!("SHA-256: {}", fp.sha256);
                if let Some(format) = fp.detected_format {
                    println!("Format: {}", format_label(format));
                }
                if let (Some(w), Some(h)) = (fp.width, fp.height) {
                    println!("Dimensions: {w}x{h}");
                }
                if let Some(dhash) = fp.dhash {
                    println!("dHash: {dhash}");
                }
                if let Some(color) = fp.dominant_color {
                    println!("Dominant Color: {color}");
                }
            }
        }
        Command::Palette {
            input,
            colors,
            json,
        } => {
            let result = optimizer
                .extract_palette(input.display().to_string(), Some(colors))
                .with_context(|| format!("failed to extract palette from {}", input.display()))?;

            if json {
                let payload = PaletteJsonOutput {
                    input: result.input_path,
                    width: result.width,
                    height: result.height,
                    dominant_color: result.dominant_color,
                    swatches: result
                        .swatches
                        .into_iter()
                        .map(|s| PaletteSwatchJson {
                            hex: s.hex,
                            r: s.r,
                            g: s.g,
                            b: s.b,
                            coverage: s.coverage,
                        })
                        .collect(),
                };
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!("Input: {}", result.input_path);
                println!("Dimensions: {}x{}", result.width, result.height);
                if let Some(dominant) = result.dominant_color {
                    println!("Dominant: {dominant}");
                }
                for (index, swatch) in result.swatches.iter().enumerate() {
                    println!(
                        "  {}. {}  rgb({}, {}, {})  ({:.1}%)",
                        index + 1,
                        swatch.hex,
                        swatch.r,
                        swatch.g,
                        swatch.b,
                        swatch.coverage * 100.0
                    );
                }
            }
        }
        Command::Similar {
            target,
            dir,
            limit,
            min_score,
            workers,
            json,
        } => {
            if workers == Some(0) {
                bail!("--workers must be greater than zero");
            }
            let report = find_similar_images(&target, &dir, limit, min_score, workers)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("Target: {}", report.target);
                if let Some(color) = &report.target_dominant_color {
                    println!("Target Dominant Color: {color}");
                }
                println!("Scanned {} candidate file(s).", report.scanned_files);
                if report.matches.is_empty() {
                    println!("No visually similar images found above score {min_score:.2}.");
                } else {
                    for (index, item) in report.matches.iter().enumerate() {
                        let dhash_info = item
                            .dhash_distance
                            .map(|d| format!(" dHash={d}"))
                            .unwrap_or_default();
                        let color_info = item
                            .dominant_color
                            .as_deref()
                            .map(|c| format!(" color={c}"))
                            .unwrap_or_default();
                        println!(
                            "  {}. [{:.0}%{}{}] {}",
                            index + 1,
                            item.score * 100.0,
                            dhash_info,
                            color_info,
                            item.path
                        );
                    }
                }
            }
        }
        Command::Dedupe {
            dir,
            threshold,
            exact_only,
            workers,
            json,
        } => {
            if workers == Some(0) {
                bail!("--workers must be greater than zero");
            }
            let report = scan_duplicates(&dir, threshold, exact_only, workers)?;

            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("Scanned {} file(s).", report.scanned_files);
                if report.exact_duplicate_groups.is_empty() {
                    println!("No exact SHA-256 duplicates found.");
                } else {
                    println!(
                        "Found {} exact duplicate group(s) ({} reclaimable):",
                        report.exact_duplicate_groups.len(),
                        report.total_reclaimable_human
                    );
                    for group in &report.exact_duplicate_groups {
                        println!(
                            "  [{}] ({} bytes x{})",
                            &group.sha256[..12],
                            group.file_size,
                            group.files.len()
                        );
                        for file in &group.files {
                            println!("    - {file}");
                        }
                    }
                }

                if !exact_only {
                    if report.similar_pairs.is_empty() {
                        println!(
                            "No visually similar image pairs found within Hamming distance <= {threshold}."
                        );
                    } else {
                        println!(
                            "Found {} visually similar image pair(s) (threshold <= {threshold}):",
                            report.similar_pairs.len()
                        );
                        for pair in &report.similar_pairs {
                            println!(
                                "  [d={}] {} <-> {}",
                                pair.hamming_distance, pair.file_a, pair.file_b
                            );
                        }
                    }
                }

                if !report.failures.is_empty() {
                    eprintln!("Failed to inspect {} file(s).", report.failures.len());
                }
            }
        }
        Command::Ext { action } => match action {
            ExtCommand::Init {
                name,
                dir,
                capability,
                identifier,
            } => {
                let created_dir =
                    init_extension(&name, dir.as_deref(), &capability, identifier.as_deref())?;
                println!("Initialized Gloso extension at {}", created_dir.display());
            }
            ExtCommand::Validate { path, json } => {
                let report = validate_extensions(&path)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    for item in &report.items {
                        if item.valid {
                            println!(
                                "✓ {} ({})",
                                item.path,
                                item.identifier.as_deref().unwrap_or("unknown")
                            );
                        } else {
                            eprintln!("✗ {}", item.path);
                            for err in &item.errors {
                                eprintln!("    - {err}");
                            }
                        }
                    }
                    println!(
                        "Checked {} extension(s): {} passed, {} failed.",
                        report.checked, report.passed, report.failed
                    );
                }

                if report.failed > 0 {
                    bail!("{} extension manifest(s) failed validation", report.failed);
                }
            }
        },
    }

    Ok(())
}

pub(crate) fn build_compression_options(args: CompressionOptionArgs) -> CompressionOptions {
    CompressionOptions {
        quality: args.quality,
        format: args.format.map(ImageFormat::from),
        prefer_smaller_output: args.prefer_smaller_output,
        max_dimension: args.max_dimension,
        effort: args.effort.into(),
        strip_metadata: args.strip_metadata,
        strip_exif: args.strip_exif,
        strip_gps: args.strip_gps,
        preserve_icc: args.preserve_icc,
        compute_metrics: args.compute_metrics,
        lossy_png: args.lossy_png,
    }
}

fn print_metrics(ssim: Option<f64>, psnr: Option<f64>) {
    print_metrics_with_indent(ssim, psnr, "");
}

fn print_metrics_with_indent(ssim: Option<f64>, psnr: Option<f64>, indent: &str) {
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

pub(crate) fn format_label(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "PNG",
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Gif => "GIF",
        ImageFormat::WebP => "WebP",
        ImageFormat::Avif => "AVIF",
    }
}
