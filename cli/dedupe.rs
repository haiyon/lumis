use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use lumis_image::{AssetFingerprint, Optimizer};
use rayon::prelude::*;
use serde::Serialize;
use walkdir::WalkDir;

use crate::batch::format_byte_count;

#[derive(Serialize, Debug)]
pub(crate) struct ExactDuplicateGroup {
    pub(crate) sha256: String,
    pub(crate) file_size: u64,
    pub(crate) reclaimable_bytes: u64,
    pub(crate) files: Vec<String>,
}

#[derive(Serialize, Debug)]
pub(crate) struct SimilarImagePair {
    pub(crate) file_a: String,
    pub(crate) file_b: String,
    pub(crate) dhash_a: String,
    pub(crate) dhash_b: String,
    pub(crate) hamming_distance: u32,
}

#[derive(Serialize, Debug)]
pub(crate) struct DedupeReport {
    pub(crate) scanned_files: usize,
    pub(crate) exact_duplicate_groups: Vec<ExactDuplicateGroup>,
    pub(crate) total_reclaimable_bytes: u64,
    pub(crate) total_reclaimable_human: String,
    pub(crate) similar_pairs: Vec<SimilarImagePair>,
    pub(crate) failures: Vec<String>,
}

pub(crate) fn scan_duplicates(
    dir: &Path,
    threshold: u32,
    exact_only: bool,
    workers: Option<usize>,
) -> Result<DedupeReport> {
    if !dir.exists() {
        bail!("directory does not exist: {}", dir.display());
    }
    if !dir.is_dir() {
        bail!("path is not a directory: {}", dir.display());
    }

    let mut files: Vec<PathBuf> = WalkDir::new(dir)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0
                || entry
                    .file_name()
                    .to_str()
                    .is_none_or(|name| !name.starts_with('.'))
        })
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.into_path())
        .collect();
    files.sort();

    let mut builder = rayon::ThreadPoolBuilder::new();
    if let Some(count) = workers {
        builder = builder.num_threads(count);
    }
    let pool = builder
        .build()
        .context("failed to build dedupe thread pool")?;

    let results: Vec<std::result::Result<AssetFingerprint, String>> = pool.install(|| {
        files
            .par_iter()
            .map(|path| {
                Optimizer::new()
                    .fingerprint(path.display().to_string())
                    .map_err(|error| format!("{}: {}", path.display(), error))
            })
            .collect()
    });

    let mut fingerprints = Vec::with_capacity(results.len());
    let mut failures = Vec::new();
    for item in results {
        match item {
            Ok(fp) => fingerprints.push(fp),
            Err(err) => failures.push(err),
        }
    }

    let mut by_sha: BTreeMap<String, Vec<&AssetFingerprint>> = BTreeMap::new();
    for fp in &fingerprints {
        by_sha.entry(fp.sha256.clone()).or_default().push(fp);
    }

    let mut exact_duplicate_groups = Vec::new();
    let mut total_reclaimable_bytes = 0_u64;
    let mut unique_visual_reps: Vec<(&AssetFingerprint, &str)> = Vec::new();

    for (sha256, group) in &by_sha {
        if let Some(first) = group.first() {
            if let Some(dhash) = first.dhash.as_deref() {
                unique_visual_reps.push((first, dhash));
            }
        }
        if group.len() > 1 {
            let file_size = group[0].file_size;
            let reclaimable = file_size.saturating_mul((group.len() - 1) as u64);
            total_reclaimable_bytes = total_reclaimable_bytes.saturating_add(reclaimable);
            let mut paths: Vec<String> = group.iter().map(|fp| fp.input_path.clone()).collect();
            paths.sort();
            exact_duplicate_groups.push(ExactDuplicateGroup {
                sha256: sha256.clone(),
                file_size,
                reclaimable_bytes: reclaimable,
                files: paths,
            });
        }
    }

    let mut similar_pairs = Vec::new();
    if !exact_only {
        let optimizer = Optimizer::new();
        for i in 0..unique_visual_reps.len() {
            for j in (i + 1)..unique_visual_reps.len() {
                let (fp_a, dhash_a) = unique_visual_reps[i];
                let (fp_b, dhash_b) = unique_visual_reps[j];
                if let Ok(distance) =
                    optimizer.hamming_distance(dhash_a.to_string(), dhash_b.to_string())
                {
                    if distance <= threshold {
                        similar_pairs.push(SimilarImagePair {
                            file_a: fp_a.input_path.clone(),
                            file_b: fp_b.input_path.clone(),
                            dhash_a: dhash_a.to_string(),
                            dhash_b: dhash_b.to_string(),
                            hamming_distance: distance,
                        });
                    }
                }
            }
        }
        similar_pairs.sort_by_key(|pair| (pair.hamming_distance, pair.file_a.clone()));
    }

    Ok(DedupeReport {
        scanned_files: fingerprints.len(),
        exact_duplicate_groups,
        total_reclaimable_bytes,
        total_reclaimable_human: format_byte_count(total_reclaimable_bytes as i64),
        similar_pairs,
        failures,
    })
}
