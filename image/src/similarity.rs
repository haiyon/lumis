use crate::api::{AssetFingerprint, VisualSimilarityResult};
use crate::fingerprint::dhash_hamming_distance;

/// Computes a unified multi-signal visual similarity score (`0.0..=1.0`) between two asset fingerprints.
/// Combines perceptual dHash Hamming distance, weighted perceptual RGB color distance, and aspect ratio proximity.
pub(crate) fn compare_fingerprints(
    a: &AssetFingerprint,
    b: &AssetFingerprint,
) -> VisualSimilarityResult {
    let mut weighted_sum = 0.0;
    let mut weight_total = 0.0;

    let dhash_distance = match (a.dhash.as_deref(), b.dhash.as_deref()) {
        (Some(ha), Some(hb)) => dhash_hamming_distance(ha, hb).ok(),
        _ => None,
    };

    if let Some(dist) = dhash_distance {
        let normalized = (1.0 - (f64::from(dist) / 64.0)).clamp(0.0, 1.0);
        let dhash_score = normalized * normalized;
        weighted_sum += dhash_score * 0.55;
        weight_total += 0.55;
    }

    let color_distance = match (
        a.dominant_color.as_deref().and_then(parse_hex_rgb),
        b.dominant_color.as_deref().and_then(parse_hex_rgb),
    ) {
        (Some((r1, g1, b1)), Some((r2, g2, b2))) => {
            let dr = r1 - r2;
            let dg = g1 - g2;
            let db = b1 - b2;
            Some((2.0 * dr * dr + 4.0 * dg * dg + 3.0 * db * db).sqrt())
        }
        _ => None,
    };

    if let Some(dist) = color_distance {
        let normalized = (1.0 - (dist / 420.0)).clamp(0.0, 1.0);
        let color_score = normalized * normalized;
        weighted_sum += color_score * 0.30;
        weight_total += 0.30;
    }

    let aspect_similarity = match (aspect_ratio(a), aspect_ratio(b)) {
        (Some(ra), Some(rb)) => Some(ra.min(rb) / ra.max(rb)),
        _ => None,
    };

    if let Some(aspect) = aspect_similarity {
        weighted_sum += aspect * 0.15;
        weight_total += 0.15;
    }

    let score = if weight_total > 0.0 {
        (weighted_sum / weight_total).clamp(0.0, 1.0)
    } else if a.sha256 == b.sha256 {
        1.0
    } else {
        0.0
    };

    VisualSimilarityResult {
        score,
        dhash_distance,
        color_distance,
        aspect_similarity,
    }
}

fn aspect_ratio(fp: &AssetFingerprint) -> Option<f64> {
    match (fp.width, fp.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Some(f64::from(w) / f64::from(h)),
        _ => None,
    }
}

fn parse_hex_rgb(hex: &str) -> Option<(f64, f64, f64)> {
    let cleaned = hex.trim().trim_start_matches('#');
    if cleaned.len() != 6 {
        return None;
    }
    let rgb = u32::from_str_radix(cleaned, 16).ok()?;
    Some((
        f64::from((rgb >> 16) & 0xFF),
        f64::from((rgb >> 8) & 0xFF),
        f64::from(rgb & 0xFF),
    ))
}
