use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use lumis_image::{AssetFingerprint, Optimizer};
use rayon::prelude::*;
use serde::Serialize;
use walkdir::WalkDir;

use crate::output::format_byte_count;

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

    let canonical_root = std::fs::canonicalize(dir).ok();
    let mut files: Vec<PathBuf> = WalkDir::new(dir)
        .into_iter()
        .filter_entry(|entry| !crate::safety::is_hidden_entry(entry))
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            crate::safety::is_safe_regular_file(entry.path(), canonical_root.as_deref())
        })
        .map(|entry| entry.into_path())
        .collect();
    files.sort();

    let pool = crate::safety::build_bounded_thread_pool(workers, files.len(), "dedupe")?;

    let results: Vec<std::result::Result<AssetFingerprint, String>> = pool.install(|| {
        files
            .par_iter()
            .map(|path| {
                Optimizer::new()
                    .fingerprint(path.display().to_string())
                    .map_err(|error| format!("{}: {error}", path.display()))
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
        // Pre-parse 64-bit dHashes once in O(N) so the O(N^2) pair scan executes a single
        // hardware POPCNT instruction per pair with zero heap allocations.
        let parsed_reps: Vec<(&AssetFingerprint, &str, u64)> = unique_visual_reps
            .iter()
            .filter_map(|&(fp, dhash)| {
                let trimmed = dhash.trim();
                if trimmed.len() == 16 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
                    u64::from_str_radix(trimmed, 16)
                        .ok()
                        .map(|bits| (fp, dhash, bits))
                } else {
                    None
                }
            })
            .collect();

        let reps = parsed_reps.as_slice();
        if reps.len() >= 128 {
            similar_pairs = pool.install(|| {
                (0..reps.len())
                    .into_par_iter()
                    .flat_map_iter(|i| {
                        let (fp_a, dhash_a, bits_a) = reps[i];
                        reps[(i + 1)..]
                            .iter()
                            .filter_map(move |&(fp_b, dhash_b, bits_b)| {
                                let distance = (bits_a ^ bits_b).count_ones();
                                if distance <= threshold {
                                    Some(SimilarImagePair {
                                        file_a: fp_a.input_path.clone(),
                                        file_b: fp_b.input_path.clone(),
                                        dhash_a: dhash_a.to_string(),
                                        dhash_b: dhash_b.to_string(),
                                        hamming_distance: distance,
                                    })
                                } else {
                                    None
                                }
                            })
                    })
                    .collect()
            });
        } else {
            for i in 0..parsed_reps.len() {
                let (fp_a, dhash_a, bits_a) = parsed_reps[i];
                for &(fp_b, dhash_b, bits_b) in &parsed_reps[(i + 1)..] {
                    let distance = (bits_a ^ bits_b).count_ones();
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
        similar_pairs.sort_by(|lhs, rhs| {
            lhs.hamming_distance
                .cmp(&rhs.hamming_distance)
                .then_with(|| lhs.file_a.cmp(&rhs.file_a))
                .then_with(|| lhs.file_b.cmp(&rhs.file_b))
        });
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
