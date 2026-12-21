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
    EngineCapabilities, ImageFormat, ImageInspectionResult, ImageMetadata, LumisError, Optimizer,
    PaletteSwatch, SvgOptimizationResult, VisualSimilarityResult,
};
pub use fingerprint::inspect_image_with_palette;
pub use similarity::compare_fingerprints;

static RAYON_POOL_INIT: Once = Once::new();

pub(crate) fn init_worker_pool_once() {
    RAYON_POOL_INIT.call_once(|| {
        if std::env::var_os("RAYON_NUM_THREADS").is_some() {
            return;
        }
        let workers = default_worker_threads();
        let builder = rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .thread_name(|index| format!("lumis-worker-{index}"));
        #[cfg(target_os = "macos")]
        let builder = builder.start_handler(|_| {
            promote_current_thread_qos_to_user_initiated();
        });
        let _ = builder.build_global();
    });
}

#[cfg(target_os = "macos")]
fn promote_current_thread_qos_to_user_initiated() {
    // QOS_CLASS_USER_INITIATED (0x19) from <sys/qos.h> prevents macOS priority
    // inversion when User-initiated tasks wait on Rayon worker threads.
    const QOS_CLASS_USER_INITIATED: u32 = 0x19;
    extern "C" {
        fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
    }
    unsafe {
        let _ = pthread_set_qos_class_self_np(QOS_CLASS_USER_INITIATED, 0);
    }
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
