use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use glob::glob;
use lumis_image::{CompressionOptions, ImageFormat, Optimizer};
use rayon::prelude::*;
use serde::Serialize;
use walkdir::WalkDir;

use crate::output::{format_byte_count, format_extension, format_label};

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

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum BatchDestination {
    Directory(PathBuf),
    InPlace,
}

#[derive(Serialize)]
pub(crate) struct BatchDryRunItem {
    pub(crate) input: String,
    pub(crate) output_stem: String,
}

#[derive(Serialize)]
pub(crate) struct BatchDryRunReport {
    pub(crate) dry_run: bool,
    pub(crate) in_place: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) output_dir: Option<String>,
    pub(crate) total_items: usize,
    pub(crate) items: Vec<BatchDryRunItem>,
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

pub(crate) fn build_dry_run_report(
    entries: &[BatchEntry],
    destination: &BatchDestination,
) -> BatchDryRunReport {
    let (in_place, output_dir) = match destination {
        BatchDestination::Directory(dir) => (false, Some(dir.display().to_string())),
        BatchDestination::InPlace => (true, None),
    };
    BatchDryRunReport {
        dry_run: true,
        in_place,
        output_dir,
        total_items: entries.len(),
        items: entries
            .iter()
            .map(|entry| BatchDryRunItem {
                input: entry.input_path.display().to_string(),
                output_stem: if in_place {
                    entry.input_path.display().to_string()
                } else {
                    entry.output_stem.display().to_string()
                },
            })
            .collect(),
    }
}

pub(crate) fn run_batch(
    entries: &[BatchEntry],
    destination: &BatchDestination,
    options: CompressionOptions,
    workers: Option<usize>,
    include_metrics: bool,
) -> Result<Vec<BatchItemReport>> {
    let pool = crate::safety::build_bounded_thread_pool(workers, entries.len(), "batch")?;
    let optimizer = Optimizer::new();
    Ok(pool.install(|| {
        entries
            .par_iter()
            .map(|entry| {
                process_batch_item(&optimizer, entry, destination, &options, include_metrics)
            })
            .collect()
    }))
}

fn is_svg_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"))
}

fn process_batch_item(
    optimizer: &Optimizer,
    entry: &BatchEntry,
    destination: &BatchDestination,
    options: &CompressionOptions,
    include_metrics: bool,
) -> BatchItemReport {
    let input_path = &entry.input_path;
    let input = input_path.display().to_string();

    if is_svg_path(input_path) {
        let target_path = match destination {
            BatchDestination::Directory(output_dir) => {
                let mut path = output_dir.join(&entry.output_stem).into_os_string();
                path.push(".svg");
                PathBuf::from(path)
            }
            BatchDestination::InPlace => input_path.clone(),
        };
        let final_output = target_path.display().to_string();
        return match crate::safety::write_output_atomically(&target_path, |staged_output| {
            optimizer
                .optimize_svg(
                    input.clone(),
                    staged_output.display().to_string(),
                    None,
                    options.prefer_smaller_output,
                )
                .map_err(anyhow::Error::from)
        }) {
            Ok(result) => BatchItemReport::Success {
                input,
                output: final_output,
                format: "SVG".to_string(),
                original_size: result.original_size,
                optimized_size: result.optimized_size,
                savings_bytes: result.savings_bytes,
                savings_percent: result.savings_percent,
                skipped_because_larger: result.skipped_because_larger,
                ssim: None,
                psnr: None,
            },
            Err(error) => BatchItemReport::Failure {
                input,
                error: error.to_string(),
            },
        };
    }

    let target_path = match (destination, options.format) {
        (BatchDestination::InPlace, _) => input_path.clone(),
        (BatchDestination::Directory(output_dir), Some(requested_format)) => {
            batch_target_path(output_dir, &entry.output_stem, requested_format)
        }
        (BatchDestination::Directory(output_dir), None) => {
            let metadata = match optimizer.analyze(input.clone()) {
                Ok(metadata) => metadata,
                Err(error) => {
                    return BatchItemReport::Failure {
                        input,
                        error: error.to_string(),
                    };
                }
            };
            let target_format = resolved_batch_output_format(
                metadata.detected_format,
                metadata.has_alpha,
                options.format,
            );
            batch_target_path(output_dir, &entry.output_stem, target_format)
        }
    };

    let final_output = target_path.display().to_string();
    match crate::safety::write_output_atomically(&target_path, |staged_output| {
        optimizer
            .compress(
                input.clone(),
                staged_output.display().to_string(),
                options.clone(),
            )
            .map_err(anyhow::Error::from)
    }) {
        Ok(result) => BatchItemReport::Success {
            input,
            output: final_output,
            format: format_label(result.output_format).to_string(),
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
    inputs: &[PathBuf],
    pattern: Option<&str>,
    input_dir: Option<&Path>,
) -> Result<Vec<BatchEntry>> {
    match (!inputs.is_empty(), pattern, input_dir) {
        (true, None, None) => collect_batch_entries_from_paths(inputs),
        (false, Some(pattern), None) => collect_batch_entries_from_pattern(pattern),
        (false, None, Some(input_dir)) => collect_batch_entries_from_directory(input_dir),
        (false, None, None) => {
            bail!("batch requires positional input paths, --pattern, or --input-dir")
        }
        _ => bail!("specify only one input source: positional paths, --pattern, or --input-dir"),
    }
}

pub(crate) fn collect_batch_entries_from_paths(inputs: &[PathBuf]) -> Result<Vec<BatchEntry>> {
    let mut paths = Vec::new();
    for path in inputs {
        if !path.exists() {
            bail!("input path does not exist: {}", path.display());
        }
        if crate::safety::is_safe_regular_file(path, None) && is_supported_input(path) {
            paths.push(path.clone());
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

pub(crate) fn collect_batch_entries_from_pattern(pattern: &str) -> Result<Vec<BatchEntry>> {
    let mut paths = Vec::new();

    for expanded_pattern in expand_brace_patterns(pattern)? {
        for result in glob(&expanded_pattern)
            .with_context(|| format!("invalid glob pattern: {expanded_pattern}"))?
        {
            let path = result
                .with_context(|| format!("failed to read a path matched by {expanded_pattern}"))?;
            if crate::safety::is_safe_regular_file(&path, None) && is_supported_input(&path) {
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
                    bail!("invalid brace pattern: unmatched }} in {pattern}");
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
        bail!("invalid brace pattern: unmatched {{ in {pattern}");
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
                    bail!("invalid brace pattern: unmatched }} in {{{body}}}");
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
        bail!("invalid brace pattern: unmatched {{ in {{{body}}}");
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

    let canonical_root = std::fs::canonicalize(input_dir).ok();
    let mut paths = Vec::new();
    for entry in WalkDir::new(input_dir)
        .into_iter()
        .filter_entry(|entry| !crate::safety::is_hidden_entry(entry))
    {
        let entry = entry.with_context(|| {
            format!(
                "failed while scanning input directory {}",
                input_dir.display()
            )
        })?;
        if crate::safety::is_safe_regular_file(entry.path(), canonical_root.as_deref())
            && is_supported_input(entry.path())
        {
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
                "png" | "jpg" | "jpeg" | "jpe" | "jfif" | "gif" | "webp" | "avif" | "svg"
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
