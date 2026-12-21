mod args;
mod batch;
mod dedupe;
mod media;
mod output;
mod safety;
mod similar;

#[cfg(test)]
mod tests;

use anyhow::{bail, Context, Result};
use clap::Parser;
use lumis_image::Optimizer;

use crate::args::{resolve_single_output_path, Cli, Command};
use crate::batch::{
    build_batch_report, build_dry_run_report, collect_batch_entries, run_batch,
    validate_batch_directory_boundaries, BatchDestination, BatchItemReport, BatchReport,
};
use crate::dedupe::scan_duplicates;
use crate::media::{
    classify_media_kind, inspect_audio_dual_layer, inspect_video_dual_layer, run_audio_compression,
    run_video_compression, AudioCommandConfig, MediaKind, VideoCommandConfig,
};
use crate::output::{
    format_byte_count, format_label, print_metrics, print_metrics_with_indent, AnalyzeJsonOutput,
    CompareJsonOutput, CompressJsonOutput, FingerprintJsonOutput, InfoJsonOutput,
    InspectJsonOutput, PaletteJsonOutput, PaletteSwatchJson, SvgJsonOutput,
};
use crate::similar::find_similar_images;
use lumis_video::FfmpegToolchain;

fn main() -> Result<()> {
    let cli = Cli::parse();
    let optimizer = Optimizer::new();

    match cli.command {
        Command::Info { json } => {
            let caps = optimizer.capabilities();
            let formats: Vec<String> = caps
                .supported_formats
                .iter()
                .map(|format| format_label(*format).to_string())
                .collect();
            let audio_builtin = lumis_audio::capabilities();
            let ffmpeg = FfmpegToolchain::detect();

            if json {
                let payload = InfoJsonOutput {
                    version: caps.version,
                    os: std::env::consts::OS.to_string(),
                    arch: std::env::consts::ARCH.to_string(),
                    default_workers: safety::default_worker_count(),
                    max_workers: safety::HARD_MAX_WORKERS,
                    supported_formats: formats,
                    max_input_bytes: caps.max_input_bytes,
                    max_image_width: caps.max_image_width,
                    max_image_height: caps.max_image_height,
                    max_image_pixels: caps.max_image_pixels,
                    max_webp_dimension: caps.max_webp_dimension,
                    audio_builtin,
                    ffmpeg,
                };
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!(
                    "lumis {} ({}/{})",
                    caps.version,
                    std::env::consts::OS,
                    std::env::consts::ARCH
                );
                println!("Image Formats: {}", formats.join(", "));
                println!(
                    "Audio (built-in): encode [{}] | decode [{}]",
                    audio_builtin.encode_formats.join(", "),
                    audio_builtin.decode_formats.join(", ")
                );
                if ffmpeg.available {
                    let ver = ffmpeg.ffmpeg_version.as_deref().unwrap_or("detected");
                    let hw = if ffmpeg.hw_encoders.is_empty() {
                        "software only".to_string()
                    } else {
                        format!("hw: {}", ffmpeg.hw_encoders.join(", "))
                    };
                    println!("FFmpeg: {ver} ({hw})");
                } else {
                    println!(
                        "FFmpeg: not found (optional; install ffmpeg for video & MP3/AAC/OGG audio)"
                    );
                }
                println!(
                    "Workers: {} default (max {})",
                    safety::default_worker_count(),
                    safety::HARD_MAX_WORKERS
                );
                println!(
                    "Limits: {} max image input, {}x{} max dimensions ({} WebP), {}M max pixels",
                    format_byte_count(caps.max_input_bytes as i64),
                    caps.max_image_width,
                    caps.max_image_height,
                    caps.max_webp_dimension,
                    caps.max_image_pixels / 1_000_000
                );
            }
        }
        Command::Inspect {
            input,
            palette,
            colors,
            deep,
            json,
        } => match classify_media_kind(&input) {
            MediaKind::Audio => {
                let report = inspect_audio_dual_layer(&input, deep)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    println!("Input: {}", report.input);
                    println!("Type: audio (probe: {})", report.probe_backend);
                    println!("Container: {}", report.container);
                    println!("Codec: {}", report.codec);
                    println!("Size: {} bytes", report.file_size);
                    if let Some(duration) = report.duration_seconds {
                        println!("Duration: {duration:.2}s");
                    }
                    if let Some(sr) = report.sample_rate {
                        println!("Sample Rate: {sr} Hz");
                    }
                    if let Some(ch) = report.channels {
                        if let Some(layout) = &report.channel_layout {
                            println!("Channels: {ch} ({layout})");
                        } else {
                            println!("Channels: {ch}");
                        }
                    }
                    if let Some(bps) = report.bits_per_sample {
                        println!("Bit Depth: {bps}-bit");
                    }
                    if let Some(kbps) = report.bitrate_kbps {
                        println!("Bitrate: {kbps} kbps");
                    }
                    println!("SHA-256: {}", report.sha256);
                }
            }
            MediaKind::Video => {
                let report = inspect_video_dual_layer(&input, deep)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    println!("Input: {}", report.input);
                    println!("Type: video (probe: {})", report.probe_backend);
                    println!("Container: {}", report.container);
                    println!("Size: {} bytes", report.file_size);
                    if let Some(duration) = report.duration_seconds {
                        println!("Duration: {duration:.2}s");
                    }
                    if let Some(kbps) = report.bitrate_kbps {
                        println!("Bitrate: {kbps} kbps");
                    }
                    if let Some(v) = &report.video {
                        let dims = match (v.width, v.height) {
                            (Some(w), Some(h)) => format!(" {w}x{h}"),
                            _ => String::new(),
                        };
                        let fps = v.fps.map(|f| format!(" @ {f:.2} fps")).unwrap_or_default();
                        let pix = v
                            .pixel_format
                            .as_deref()
                            .map(|p| format!(" ({p})"))
                            .unwrap_or_default();
                        println!("Video: {}{dims}{fps}{pix}", v.codec);
                    }
                    if let Some(a) = &report.audio {
                        let sr = a
                            .sample_rate
                            .map(|r| format!(" {r} Hz"))
                            .unwrap_or_default();
                        let ch = a.channels.map(|c| format!(" {c}ch")).unwrap_or_default();
                        let br = a
                            .bitrate_kbps
                            .map(|b| format!(" {b} kbps"))
                            .unwrap_or_default();
                        println!("Audio: {}{sr}{ch}{br}", a.codec);
                    }
                    println!("SHA-256: {}", report.sha256);
                }
            }
            MediaKind::Image => {
                let inspection = optimizer
                    .analyze_and_fingerprint(input.display().to_string())
                    .with_context(|| format!("failed to inspect {}", input.display()))?;
                let swatches = if palette {
                    let extracted = optimizer
                        .extract_palette(input.display().to_string(), Some(colors))
                        .with_context(|| {
                            format!("failed to extract palette from {}", input.display())
                        })?;
                    Some(
                        extracted
                            .swatches
                            .into_iter()
                            .map(|s| PaletteSwatchJson {
                                hex: s.hex,
                                r: s.r,
                                g: s.g,
                                b: s.b,
                                coverage: s.coverage,
                            })
                            .collect::<Vec<_>>(),
                    )
                } else {
                    None
                };

                if json {
                    let payload = InspectJsonOutput {
                        input: inspection.metadata.input_path,
                        format: format_label(inspection.metadata.detected_format).to_string(),
                        file_size: inspection.metadata.file_size,
                        width: inspection.metadata.width,
                        height: inspection.metadata.height,
                        has_alpha: inspection.metadata.has_alpha,
                        sha256: inspection.sha256,
                        dhash: inspection.dhash,
                        dominant_color: inspection.dominant_color,
                        palette: swatches,
                    };
                    println!("{}", serde_json::to_string_pretty(&payload)?);
                } else {
                    println!("Input: {}", inspection.metadata.input_path);
                    println!(
                        "Format: {}",
                        format_label(inspection.metadata.detected_format)
                    );
                    println!("Size: {} bytes", inspection.metadata.file_size);
                    println!(
                        "Dimensions: {}x{}",
                        inspection.metadata.width, inspection.metadata.height
                    );
                    println!(
                        "Alpha: {}",
                        if inspection.metadata.has_alpha {
                            "yes"
                        } else {
                            "no"
                        }
                    );
                    println!("SHA-256: {}", inspection.sha256);
                    println!("dHash: {}", inspection.dhash);
                    if let Some(color) = inspection.dominant_color {
                        println!("Dominant Color: {color}");
                    }
                    if let Some(swatches) = swatches {
                        println!("Palette:");
                        for (index, swatch) in swatches.iter().enumerate() {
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
            }
        },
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
            in_place,
            compression,
            json,
        } => {
            let target_output =
                resolve_single_output_path(&input, output, in_place, compression.format)?;
            let options = compression.to_options();
            let include_metrics = compression.metrics;

            safety::validate_input_file_safety(&input)?;
            let mut result = safety::write_output_atomically(&target_output, |staged_output| {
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
                            target_output.display()
                        )
                    })
            })?;
            result.output_path = target_output.display().to_string();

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
                    ssim: if include_metrics { result.ssim } else { None },
                    psnr: if include_metrics { result.psnr } else { None },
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
                if include_metrics {
                    print_metrics(result.ssim, result.psnr);
                }
            }
        }
        Command::Batch {
            inputs,
            pattern,
            input_dir,
            output_dir,
            in_place,
            compression,
            workers,
            dry_run,
            json,
        } => {
            if workers == Some(0) {
                bail!("--workers must be greater than zero");
            }
            if in_place && compression.format.is_some() {
                bail!("--in-place cannot be combined with --format; pass --output-dir to convert formats");
            }
            let destination = match (output_dir, in_place) {
                (Some(dir), false) => {
                    if !dry_run && !dir.exists() {
                        std::fs::create_dir_all(&dir).with_context(|| {
                            format!("failed to create output directory {}", dir.display())
                        })?;
                    }
                    if let Some(input_dir) = input_dir.as_deref() {
                        if dir.exists() {
                            validate_batch_directory_boundaries(input_dir, &dir)?;
                        }
                    }
                    BatchDestination::Directory(dir)
                }
                (None, true) => BatchDestination::InPlace,
                _ => bail!("batch requires either -o/--output-dir <DIR> or --in-place"),
            };

            let entries = collect_batch_entries(&inputs, pattern.as_deref(), input_dir.as_deref())?;
            if dry_run {
                let report = build_dry_run_report(&entries, &destination);
                if json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else if entries.is_empty() {
                    println!("No supported files matched.");
                } else if report.in_place {
                    println!(
                        "Dry run: {} file(s) would be updated in place:",
                        report.total_items
                    );
                    for item in &report.items {
                        println!("  {} (in-place)", item.input);
                    }
                } else {
                    println!(
                        "Dry run: {} file(s) would be written under {}:",
                        report.total_items,
                        report.output_dir.as_deref().unwrap_or(".")
                    );
                    for item in &report.items {
                        println!("  {} -> {}", item.input, item.output_stem);
                    }
                }
                return Ok(());
            }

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

            let options = compression.to_options();
            let include_metrics = compression.metrics;
            let reports = run_batch(&entries, &destination, options, workers, include_metrics)?;
            let report = build_batch_report(reports);

            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                for result in &report.results {
                    match result {
                        BatchItemReport::Success {
                            input, ssim, psnr, ..
                        } => {
                            println!("✓ {input}");
                            if include_metrics {
                                print_metrics_with_indent(*ssim, *psnr, "  ");
                            }
                        }
                        BatchItemReport::Failure { input, error } => {
                            eprintln!("✗ {input}: {error}");
                        }
                    }
                }

                println!("\nBatch Summary:");
                println!("  Total:       {}", report.total_items);
                println!("  Success:     {}", report.successes);
                println!("  Failures:    {}", report.failures);
                println!(
                    "  Net Savings: {} ({})",
                    report.total_savings_bytes, report.total_savings_human
                );
            }

            if report.failures > 0 {
                bail!("batch processing failed for {} item(s)", report.failures);
            }
        }
        Command::Compare { left, right, json } => {
            safety::validate_input_file_safety(&left)?;
            safety::validate_input_file_safety(&right)?;
            let left_fp = optimizer
                .fingerprint(left.display().to_string())
                .with_context(|| format!("failed to inspect {}", left.display()))?;
            let right_fp = optimizer
                .fingerprint(right.display().to_string())
                .with_context(|| format!("failed to inspect {}", right.display()))?;
            let exact_match = left_fp.sha256 == right_fp.sha256;
            let similarity = optimizer.compare_similarity(left_fp.clone(), right_fp.clone());
            let size_delta_bytes = right_fp.file_size as i64 - left_fp.file_size as i64;
            let left_dims = left_fp.width.zip(left_fp.height).map(|(w, h)| [w, h]);
            let right_dims = right_fp.width.zip(right_fp.height).map(|(w, h)| [w, h]);

            if json {
                let payload = CompareJsonOutput {
                    left: left_fp.input_path,
                    right: right_fp.input_path,
                    exact_match,
                    score: similarity.score,
                    dhash_distance: similarity.dhash_distance,
                    color_distance: similarity.color_distance,
                    aspect_similarity: similarity.aspect_similarity,
                    left_size: left_fp.file_size,
                    right_size: right_fp.file_size,
                    size_delta_bytes,
                    left_dimensions: left_dims,
                    right_dimensions: right_dims,
                };
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!(
                    "Left:  {} ({} bytes)",
                    left_fp.input_path, left_fp.file_size
                );
                println!(
                    "Right: {} ({} bytes)",
                    right_fp.input_path, right_fp.file_size
                );
                println!("Exact Match: {}", if exact_match { "yes" } else { "no" });
                println!("Similarity: {:.1}%", similarity.score * 100.0);
                if let Some(dist) = similarity.dhash_distance {
                    println!("dHash Distance: {dist}");
                }
                if let Some(color_dist) = similarity.color_distance {
                    println!("Color Distance: {color_dist:.3}");
                }
                if let Some(aspect) = similarity.aspect_similarity {
                    println!("Aspect Similarity: {:.1}%", aspect * 100.0);
                }
                println!(
                    "Size Delta: {} bytes ({})",
                    size_delta_bytes,
                    format_byte_count(size_delta_bytes)
                );
            }
        }
        Command::Svg {
            input,
            output,
            in_place,
            precision,
            prefer_smaller_output,
            no_prefer_smaller_output,
            json,
        } => {
            let target_output = resolve_single_output_path(&input, output, in_place, None)?;
            safety::validate_input_file_safety(&input)?;
            let mut result = safety::write_output_atomically(&target_output, |staged_output| {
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
                            target_output.display()
                        )
                    })
            })?;
            result.output_path = target_output.display().to_string();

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
        Command::Audio {
            input,
            output,
            in_place,
            format,
            bitrate,
            sample_rate,
            channels,
            effort,
            speech,
            normalize,
            strip_metadata,
            no_strip_metadata,
            prefer_smaller_output,
            no_prefer_smaller_output,
            backend,
            json,
        } => {
            let result = run_audio_compression(AudioCommandConfig {
                input,
                output,
                in_place,
                format,
                bitrate,
                sample_rate,
                channels,
                effort,
                speech,
                normalize,
                strip_metadata: strip_metadata && !no_strip_metadata,
                prefer_smaller_output: prefer_smaller_output && !no_prefer_smaller_output,
                backend,
            })?;

            if json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                println!("Input: {}", result.input);
                println!("Output: {}", result.output);
                println!("Backend: {}", result.backend);
                println!("Format: {}", result.format);
                println!("Original: {} bytes", result.original_size);
                println!("Optimized: {} bytes", result.optimized_size);
                if let Some(sr) = result.sample_rate {
                    if let Some(ch) = result.channels {
                        println!("Audio: {sr} Hz, {ch} ch");
                    } else {
                        println!("Sample Rate: {sr} Hz");
                    }
                }
                if let Some(dur) = result.duration_seconds {
                    println!("Duration: {dur:.2}s");
                }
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
            }
        }
        Command::Video {
            input,
            output,
            in_place,
            format,
            preset,
            codec,
            crf,
            max_height,
            fps,
            audio_bitrate,
            mute,
            hw,
            strip_metadata,
            no_strip_metadata,
            prefer_smaller_output,
            no_prefer_smaller_output,
            json,
        } => {
            let result = run_video_compression(VideoCommandConfig {
                input,
                output,
                in_place,
                format,
                preset,
                codec,
                crf,
                max_height,
                fps,
                audio_bitrate,
                mute,
                hw,
                strip_metadata: strip_metadata && !no_strip_metadata,
                prefer_smaller_output: prefer_smaller_output && !no_prefer_smaller_output,
            })?;

            if json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                println!("Input: {}", result.input);
                println!("Output: {}", result.output);
                println!(
                    "Backend: {} ({}{})",
                    result.backend,
                    result.encoder,
                    if result.hw_accelerated { ", hw" } else { "" }
                );
                println!("Format: {}", result.format);
                println!("Original: {} bytes", result.original_size);
                println!("Optimized: {} bytes", result.optimized_size);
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
            }
        }
    }

    Ok(())
}
