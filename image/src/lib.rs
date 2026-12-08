use std::sync::Once;

mod api;
mod codecs;
mod fingerprint;
mod formats;
mod input;
mod limits;
mod metadata;
mod metrics;
mod output;
mod palette;
mod pipeline;
mod probe;
mod probe_avif;
mod similarity;
mod svg;

#[cfg(test)]
mod tests;

pub use api::{
    AssetFingerprint, ColorPaletteResult, CompressionEffort, CompressionOptions, CompressionResult,
    GlosoError, ImageFormat, ImageMetadata, Optimizer, PaletteSwatch, SvgOptimizationResult,
    VisualSimilarityResult,
};

static RAYON_POOL_INIT: Once = Once::new();

pub(crate) fn init_worker_pool_once() {
    RAYON_POOL_INIT.call_once(|| {
        if std::env::var_os("RAYON_NUM_THREADS").is_some() {
            return;
        }
        let workers = default_worker_threads();
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .thread_name(|index| format!("lumis-worker-{index}"))
            .build_global();
    });
}

fn default_worker_threads() -> usize {
    let cpus = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4);
    if cpus <= 2 {
        cpus
    } else {
        cpus.saturating_sub(2).clamp(2, 6)
    }
}

uniffi::setup_scaffolding!();
