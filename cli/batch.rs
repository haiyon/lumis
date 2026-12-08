use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use glob::glob;
use lumis_image::{CompressionOptions, ImageFormat, Optimizer};
use rayon::prelude::*;
use serde::Serialize;
use walkdir::WalkDir;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BatchEntry {
    pub(crate) input_path: PathBuf,
    pub(crate) output_stem: PathBuf,
}

#[derive(Serialize)]
pub(crate) struct BatchReport {
    pub(crate) total_items: usize,
    pub(crate) successes: usize,
    pub(crate) failures: usize,
    pub(crate) total_savings_bytes: i64,
    pub(crate) total_savings_human: String,
    pub(crate) results: Vec<BatchItemReport>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum BatchItemReport {
    Success {
        input: String,
        output: String,
        format: String,
        original_size: u64,
        optimized_size: u64,
        savings_bytes: i64,
        savings_percent: f64,
        skipped_because_larger: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        ssim: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        psnr: Option<f64>,
    },
    Failure {
        input: String,
        error: String,
    },
}

pub(crate) fn run_batch(
    entries: &[BatchEntry],
    output_dir: &Path,
    options: CompressionOptions,
    workers: Option<usize>,
    include_metrics: bool,
) -> Result<Vec<BatchItemReport>> {
    let mut builder = rayon::ThreadPoolBuilder::new();
    if let Some(worker_count) = workers {
        builder = builder.num_threads(worker_count);
    }

    let pool = builder
        .build()
        .context("failed to build batch thread pool")?;
    Ok(pool.install(|| {
        entries
            .par_iter()
            .map(|entry| process_batch_item(entry, output_dir, &options, include_metrics))
            .collect()
    }))
}

fn process_batch_item(
    entry: &BatchEntry,
    output_dir: &Path,
    options: &CompressionOptions,
    include_metrics: bool,
) -> BatchItemReport {
    let optimizer = Optimizer::new();
    let input_path = &entry.input_path;
    let input = input_path.display().to_string();

    let metadata = match optimizer.analyze(input.clone()) {
        Ok(metadata) => metadata,
        Err(error) => {
            return BatchItemReport::Failure {
                input,
                error: error.to_string(),
            };
        }
    };

    let target_format =
        resolved_batch_output_format(metadata.detected_format, metadata.has_alpha, options.format);
    let target_path = batch_target_path(output_dir, &entry.output_stem, target_format);

    if let Some(parent) = target_path.parent() {
        if let Err(error) = std::fs::create_dir_all(parent) {
            return BatchItemReport::Failure {
                input,
                error: format!(
                    "failed to create output directory {}: {}",
                    parent.display(),
                    error
                ),
            };
        }
    }

    match optimizer.compress(
        input.clone(),
        target_path.display().to_string(),
        options.clone(),
    ) {
        Ok(result) => BatchItemReport::Success {
            input,
            output: result.output_path,
            format: crate::format_label(result.output_format).to_string(),
            original_size: result.original_size,
            optimized_size: result.optimized_size,
            savings_bytes: result.savings_bytes,
            savings_percent: result.savings_percent,
            skipped_because_larger: result.skipped_because_larger,
            ssim: include_metrics.then_some(result.ssim).flatten(),
            psnr: include_metrics.then_some(result.psnr).flatten(),
        },
        Err(error) => BatchItemReport::Failure {
            input,
            error: error.to_string(),
        },
    }
}

pub(crate) fn build_batch_report(results: Vec<BatchItemReport>) -> BatchReport {
    let total_items = results.len();
    let successes = results
        .iter()
        .filter(|result| matches!(result, BatchItemReport::Success { .. }))
        .count();
    let failures = total_items - successes;
    let total_savings_bytes = results.iter().fold(0_i64, |acc, result| match result {
        BatchItemReport::Success { savings_bytes, .. } => acc + savings_bytes,
        BatchItemReport::Failure { .. } => acc,
    });

    BatchReport {
        total_items,
        successes,
        failures,
        total_savings_bytes,
        total_savings_human: format_byte_count(total_savings_bytes),
        results,
    }
}

pub(crate) fn collect_batch_entries(
    pattern: Option<&str>,
    input_dir: Option<&Path>,
) -> Result<Vec<BatchEntry>> {
    match (pattern, input_dir) {
        (Some(pattern), None) => collect_batch_entries_from_pattern(pattern),
        (None, Some(input_dir)) => collect_batch_entries_from_directory(input_dir),
        (None, None) => bail!("batch requires either --pattern or --input-dir"),
        (Some(_), Some(_)) => bail!("choose either --pattern or --input-dir, not both"),
    }
}

pub(crate) fn collect_batch_entries_from_pattern(pattern: &str) -> Result<Vec<BatchEntry>> {
    let mut paths = Vec::new();

    for expanded_pattern in expand_brace_patterns(pattern)? {
        for result in glob(&expanded_pattern)
            .with_context(|| format!("invalid glob pattern: {}", expanded_pattern))?
        {
            let path = result.with_context(|| {
                format!("failed to read a path matched by {}", expanded_pattern)
            })?;
            if path.is_file() && is_supported_input(&path) {
                paths.push(path);
            }
        }
    }

    paths.sort();
    paths.dedup();
    let entries = paths
        .into_iter()
        .map(|input_path| BatchEntry {
            output_stem: output_stem_from_file_name(&input_path),
            input_path,
        })
        .collect();

    Ok(disambiguate_batch_entries(entries))
}

pub(crate) fn disambiguate_batch_entries(entries: Vec<BatchEntry>) -> Vec<BatchEntry> {
    let mut seen_output_stems = HashSet::new();

    entries
        .into_iter()
        .map(|mut entry| {
            let key = entry.output_stem.to_string_lossy().to_ascii_lowercase();
            if seen_output_stems.insert(key) {
                return entry;
            }

            let base_stem = entry.output_stem.clone();
            let hash = short_path_hash(&entry.input_path);
            let mut candidate = append_output_stem_suffix(&base_stem, &hash);
            let mut counter = 2usize;
            while !seen_output_stems.insert(candidate.to_string_lossy().to_ascii_lowercase()) {
                candidate = append_output_stem_suffix(&base_stem, &format!("{hash}-{counter}"));
                counter += 1;
            }
            entry.output_stem = candidate;
            entry
        })
        .collect()
}

pub(crate) fn expand_brace_patterns(pattern: &str) -> Result<Vec<String>> {
    let Some((open_idx, close_idx)) = find_top_level_brace_pair(pattern)? else {
        return Ok(vec![pattern.to_string()]);
    };

    let prefix = &pattern[..open_idx];
    let suffix = &pattern[close_idx + 1..];
    let choices = split_brace_choices(&pattern[open_idx + 1..close_idx])?;
    let expanded_suffixes = expand_brace_patterns(suffix)?;
    let mut expanded = Vec::new();

    for choice in choices {
        let combined_prefix = format!("{prefix}{choice}");
        for suffix in &expanded_suffixes {
            expanded.push(format!("{combined_prefix}{suffix}"));
        }
    }

    Ok(expanded)
}

fn find_top_level_brace_pair(pattern: &str) -> Result<Option<(usize, usize)>> {
    let mut open_idx = None;
    let mut depth = 0usize;

    for (idx, ch) in pattern.char_indices() {
        match ch {
            '{' => {
                if depth == 0 {
                    open_idx = Some(idx);
                }
                depth += 1;
            }
            '}' => {
                if depth == 0 {
                    bail!("invalid brace pattern: unmatched }} in {}", pattern);
                }
                depth -= 1;
                if depth == 0 {
                    return Ok(open_idx.map(|open| (open, idx)));
                }
            }
            _ => {}
        }
    }

    if depth != 0 {
        bail!("invalid brace pattern: unmatched {{ in {}", pattern);
    }

    Ok(None)
}

fn split_brace_choices(body: &str) -> Result<Vec<&str>> {
    let mut choices = Vec::new();
    let mut segment_start = 0usize;
    let mut depth = 0usize;

    for (idx, ch) in body.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                if depth == 0 {
                    bail!("invalid brace pattern: unmatched }} in {{{}}}", body);
                }
                depth -= 1;
            }
            ',' if depth == 0 => {
                choices.push(&body[segment_start..idx]);
                segment_start = idx + 1;
            }
            _ => {}
        }
    }

    if depth != 0 {
        bail!("invalid brace pattern: unmatched {{ in {{{}}}", body);
    }

    choices.push(&body[segment_start..]);
    Ok(choices)
}

pub(crate) fn collect_batch_entries_from_directory(input_dir: &Path) -> Result<Vec<BatchEntry>> {
    if !input_dir.exists() {
        bail!("input directory does not exist: {}", input_dir.display());
    }
    if !input_dir.is_dir() {
        bail!("input path is not a directory: {}", input_dir.display());
    }

    let mut paths = Vec::new();
    for entry in WalkDir::new(input_dir) {
        let entry = entry.with_context(|| {
            format!(
                "failed while scanning input directory {}",
                input_dir.display()
            )
        })?;
        if entry.file_type().is_file() && is_supported_input(entry.path()) {
            paths.push(entry.into_path());
        }
    }
    paths.sort();
    paths.dedup();
    let entries = paths
        .into_iter()
        .map(|input_path| {
            let output_stem = input_path
                .strip_prefix(input_dir)
                .map(output_stem_from_relative_path)
                .unwrap_or_else(|_| output_stem_from_file_name(&input_path));
            BatchEntry {
                input_path,
                output_stem,
            }
        })
        .collect();

    Ok(disambiguate_batch_entries(entries))
}

pub(crate) fn validate_batch_directory_boundaries(
    input_dir: &Path,
    output_dir: &Path,
) -> Result<()> {
    let canonical_input = input_dir
        .canonicalize()
        .with_context(|| format!("failed to resolve input directory {}", input_dir.display()))?;
    let canonical_output = output_dir.canonicalize().with_context(|| {
        format!(
            "failed to resolve output directory {}",
            output_dir.display()
        )
    })?;

    if canonical_output == canonical_input || canonical_output.starts_with(&canonical_input) {
        bail!(
            "output directory must not be the input directory or one of its descendants: {}",
            output_dir.display()
        );
    }

    Ok(())
}

fn is_supported_input(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "jpe" | "jfif" | "gif" | "webp" | "avif"
            )
        })
        .unwrap_or(false)
}

pub(crate) fn resolved_batch_output_format(
    detected_format: ImageFormat,
    _has_alpha: bool,
    requested_format: Option<ImageFormat>,
) -> ImageFormat {
    requested_format.unwrap_or(detected_format)
}

pub(crate) fn batch_target_path(
    output_dir: &Path,
    output_stem: &Path,
    target_format: ImageFormat,
) -> PathBuf {
    let mut path = output_dir.join(output_stem).into_os_string();
    path.push(".");
    path.push(format_extension(target_format));
    PathBuf::from(path)
}

fn output_stem_from_file_name(input_path: &Path) -> PathBuf {
    let base_name = input_path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("lumis-output");
    PathBuf::from(base_name)
}

fn output_stem_from_relative_path(relative_path: &Path) -> PathBuf {
    let mut output_stem = PathBuf::new();
    if let Some(parent) = relative_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        output_stem.push(parent);
    }
    output_stem.push(output_stem_from_file_name(relative_path));
    output_stem
}

fn append_output_stem_suffix(output_stem: &Path, suffix: &str) -> PathBuf {
    let mut suffixed = PathBuf::new();
    if let Some(parent) = output_stem
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        suffixed.push(parent);
    }

    let base_name = output_stem
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "lumis-output".to_string());
    suffixed.push(format!("{base_name}-{suffix}"));
    suffixed
}

fn short_path_hash(path: &Path) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in path.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:08x}", hash & 0xffff_ffff)
}

fn format_extension(format: ImageFormat) -> &'static str {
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
    format!("{}{:.2} {}", sign, size, units[unit_idx])
}
