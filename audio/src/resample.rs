use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

use crate::decode::DecodedAudio;
use crate::error::AudioError;
use crate::limits::{MAX_SAMPLE_RATE, MIN_SAMPLE_RATE};

/// Downmixes or upmixes interleaved PCM samples to `target_channels` (1 or 2).
///
/// Takes ownership so the no-op path (matching channel count) is zero-copy.
pub(crate) fn remix_channels(
    audio: DecodedAudio,
    target_channels: u16,
) -> Result<DecodedAudio, AudioError> {
    if target_channels != 1 && target_channels != 2 {
        return Err(AudioError::InvalidInput(format!(
            "unsupported target channel count: {target_channels} (expected 1 or 2)"
        )));
    }
    if audio.channels == target_channels {
        return Ok(audio);
    }

    let src_ch = usize::from(audio.channels);
    let frames = audio.frame_count();
    let mut out = Vec::with_capacity(frames * usize::from(target_channels));

    match (audio.channels, target_channels) {
        (_, 1) => {
            // Average all channels to mono.
            let inv = 1.0_f32 / src_ch as f32;
            for frame in audio.samples.chunks_exact(src_ch) {
                let sum: f32 = frame.iter().copied().sum();
                out.push((sum * inv).clamp(-1.0, 1.0));
            }
        }
        (1, 2) => {
            // Duplicate mono to stereo.
            for &sample in &audio.samples {
                out.push(sample);
                out.push(sample);
            }
        }
        (_, 2) => {
            // Standard multi-channel fold-down to stereo: keep FL/FR + blend center/surrounds softly.
            for frame in audio.samples.chunks_exact(src_ch) {
                let mut left = frame[0];
                let mut right = frame[1];
                if src_ch >= 3 {
                    let center = frame[2] * 0.707_106_77;
                    left += center;
                    right += center;
                }
                for extra in &frame[3.min(src_ch)..] {
                    left += *extra * 0.5;
                    right += *extra * 0.5;
                }
                out.push(left.clamp(-1.0, 1.0));
                out.push(right.clamp(-1.0, 1.0));
            }
        }
        _ => unreachable!(),
    }

    Ok(DecodedAudio {
        samples: out,
        sample_rate: audio.sample_rate,
        channels: target_channels,
        source_bits_per_sample: audio.source_bits_per_sample,
    })
}

/// Resamples interleaved PCM audio to `target_rate` Hz using high-quality windowed sinc interpolation
/// with proper filter delay compensation and tail flushing.
/// Takes ownership so the no-op path (matching sample rate) is zero-copy.
pub(crate) fn resample_audio(
    audio: DecodedAudio,
    target_rate: u32,
) -> Result<DecodedAudio, AudioError> {
    if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&target_rate) {
        return Err(AudioError::InvalidInput(format!(
            "target sample rate out of range ({MIN_SAMPLE_RATE}..={MAX_SAMPLE_RATE} Hz): {target_rate}"
        )));
    }
    if audio.sample_rate == target_rate {
        return Ok(audio);
    }

    let ch = usize::from(audio.channels);
    let frames = audio.frame_count();
    if frames == 0 {
        return Ok(DecodedAudio {
            samples: Vec::new(),
            sample_rate: target_rate,
            channels: audio.channels,
            source_bits_per_sample: audio.source_bits_per_sample,
        });
    }

    // Deinterleave into planar channels.
    let mut planar: Vec<Vec<f32>> = vec![Vec::with_capacity(frames); ch];
    for frame in audio.samples.chunks_exact(ch) {
        for (c, &s) in frame.iter().enumerate() {
            planar[c].push(s);
        }
    }

    let ratio = f64::from(target_rate) / f64::from(audio.sample_rate);
    let expected_out_frames = ((frames as f64) * ratio).round() as usize;

    let params = SincInterpolationParameters {
        sinc_len: 128,
        f_cutoff: 0.95,
        interpolation: SincInterpolationType::Linear,
        oversampling_factor: 128,
        window: WindowFunction::BlackmanHarris2,
    };
    let chunk_size = frames.clamp(16, 1024);
    let mut resampler = SincFixedIn::<f32>::new(ratio, 2.0, params, chunk_size, ch)
        .map_err(|err| AudioError::Encode(format!("failed to construct resampler: {err}")))?;

    let delay = resampler.output_delay();
    let mut out_planar: Vec<Vec<f32>> =
        vec![Vec::with_capacity(expected_out_frames + delay + chunk_size); ch];

    let mut offset = 0usize;
    let mut slice_refs: Vec<&[f32]> = Vec::with_capacity(ch);
    while offset + chunk_size <= frames {
        slice_refs.clear();
        slice_refs.extend(planar.iter().map(|c| &c[offset..offset + chunk_size]));
        let processed = resampler
            .process(&slice_refs, None)
            .map_err(|err| AudioError::Encode(format!("resampling failed: {err}")))?;
        for (c, data) in processed.into_iter().enumerate() {
            out_planar[c].extend_from_slice(&data);
        }
        offset += chunk_size;
    }

    if offset < frames {
        slice_refs.clear();
        slice_refs.extend(planar.iter().map(|c| &c[offset..]));
        let processed = resampler
            .process_partial(Some(&slice_refs), None)
            .map_err(|err| AudioError::Encode(format!("resampling tail failed: {err}")))?;
        for (c, data) in processed.into_iter().enumerate() {
            out_planar[c].extend_from_slice(&data);
        }
    }

    // Flush the sinc filter delay buffer by feeding empty input until we have covered
    // `delay + expected_out_frames` output samples.
    let target_total = delay.saturating_add(expected_out_frames);
    let mut flush_rounds = 0usize;
    while out_planar.first().map(Vec::len).unwrap_or(0) < target_total && flush_rounds < 8 {
        let flushed = resampler
            .process_partial::<&[f32]>(None, None)
            .map_err(|err| AudioError::Encode(format!("resampling flush failed: {err}")))?;
        let produced = flushed.first().map(Vec::len).unwrap_or(0);
        if produced == 0 {
            break;
        }
        for (c, data) in flushed.into_iter().enumerate() {
            out_planar[c].extend_from_slice(&data);
        }
        flush_rounds += 1;
    }

    // Strip the leading filter group delay and trim to the exact expected output length.
    let raw_frames = out_planar.first().map(Vec::len).unwrap_or(0);
    let start = delay.min(raw_frames);
    let end = start.saturating_add(expected_out_frames).min(raw_frames);
    let final_frames = end.saturating_sub(start);

    let mut interleaved = Vec::with_capacity(final_frames * ch);
    for idx in start..end {
        for chan in &out_planar {
            interleaved.push(chan[idx].clamp(-1.0, 1.0));
        }
    }

    Ok(DecodedAudio {
        samples: interleaved,
        sample_rate: target_rate,
        channels: audio.channels,
        source_bits_per_sample: audio.source_bits_per_sample,
    })
}

/// Applies peak normalization to `-1.0 dBFS` (linear ~0.891) if the signal is non-silent.
pub(crate) fn peak_normalize(audio: &mut DecodedAudio) {
    let peak = audio
        .samples
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    if peak < 1e-6 {
        return;
    }
    let target_peak = 0.891_250_9_f32; // -1.0 dBFS
    let gain = target_peak / peak;
    for sample in &mut audio.samples {
        *sample = (*sample * gain).clamp(-1.0, 1.0);
    }
}
