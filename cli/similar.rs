use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use lumis_image::{AssetFingerprint, Optimizer};
use rayon::prelude::*;
use serde::Serialize;
use walkdir::WalkDir;

#[derive(Serialize, Debug)]
pub(crate) struct SimilarMatchItem {
    pub(crate) path: String,
    pub(crate) score: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dhash_distance: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dominant_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) height: Option<u32>,
}

#[derive(Serialize, Debug)]
pub(crate) struct SimilarSearchReport {
    pub(crate) target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) target_dominant_color: Option<String>,
    pub(crate) scanned_files: usize,
    pub(crate) matches: Vec<SimilarMatchItem>,
    pub(crate) failures: Vec<String>,
}

pub(crate) fn find_similar_images(
    target: &Path,
    dir: &Path,
    limit: usize,
    min_score: f64,
    workers: Option<usize>,
) -> Result<SimilarSearchReport> {
    if !target.exists() || !target.is_file() {
        bail!("target file does not exist: {}", target.display());
    }
    if !dir.exists() || !dir.is_dir() {
        bail!("search directory does not exist: {}", dir.display());
    }

    let optimizer = Optimizer::new();
    let target_fp = optimizer
        .fingerprint(target.display().to_string())
        .with_context(|| format!("failed to fingerprint target {}", target.display()))?;
    let target_canonical = std::fs::canonicalize(target).ok();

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
        .filter(|path| {
            if let (Some(ref target_canon), Ok(cand_canon)) =
                (&target_canonical, std::fs::canonicalize(path))
            {
                return cand_canon != *target_canon;
            }
            path != target
        })
        .collect();
    files.sort();

    let mut builder = rayon::ThreadPoolBuilder::new();
    if let Some(count) = workers {
        builder = builder.num_threads(count);
    }
    let pool = builder
        .build()
        .context("failed to build similar search thread pool")?;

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

    let mut matches = Vec::new();
    let mut failures = Vec::new();
    let mut scanned_files = 0usize;

    for result in results {
        match result {
            Ok(candidate_fp) => {
                scanned_files += 1;
                let sim = optimizer.compare_similarity(target_fp.clone(), candidate_fp.clone());
                if sim.score >= min_score {
                    matches.push(SimilarMatchItem {
                        path: candidate_fp.input_path,
                        score: sim.score,
                        dhash_distance: sim.dhash_distance,
                        dominant_color: candidate_fp.dominant_color,
                        width: candidate_fp.width,
                        height: candidate_fp.height,
                    });
                }
            }
            Err(err) => failures.push(err),
        }
    }

    matches.sort_by(|lhs, rhs| {
        rhs.score
            .total_cmp(&lhs.score)
            .then_with(|| lhs.path.cmp(&rhs.path))
    });
    matches.truncate(limit);

    Ok(SimilarSearchReport {
        target: target_fp.input_path,
        target_dominant_color: target_fp.dominant_color,
        scanned_files,
        matches,
        failures,
    })
}
