use std::path::Path;

use crate::decode::decode_audio_file;
use crate::encoders;
use crate::error::AudioError;
use crate::probe::validate_audio_input;
use crate::resample::{peak_normalize, remix_channels, resample_audio};
use crate::types::{AudioCompressionOptions, AudioCompressionResult, AudioFormat};

/// Compresses an audio file in-process using pure-Rust decoders and encoders.
pub fn compress_audio(
    input_path: &Path,
    output_path: &Path,
    options: &AudioCompressionOptions,
) -> Result<AudioCompressionResult, AudioError> {
    let original_size = validate_audio_input(input_path)?;

    let target_format = options
        .format
        .or_else(|| {
            output_path
                .extension()
                .and_then(|e| e.to_str())
                .and_then(AudioFormat::from_extension)
        })
        .unwrap_or(AudioFormat::Opus);

    let mut audio = decode_audio_file(input_path)?;

    // Channel remixing.
    let desired_channels = match options.channels {
        Some(ch) => ch,
        None if options.speech && audio.channels > 1 => 1,
        None if audio.channels > 2 => 2,
        None => audio.channels,
    };
    audio = remix_channels(audio, desired_channels)?;

    // Sample rate selection (Opus supports 8/12/16/24/48 kHz; default to 48 kHz for Opus).
    let desired_rate = match target_format {
        AudioFormat::Opus => {
            let requested = options.sample_rate.unwrap_or(48_000);
            nearest_opus_sample_rate(requested)
        }
        AudioFormat::Flac | AudioFormat::Wav => options.sample_rate.unwrap_or(audio.sample_rate),
    };
    audio = resample_audio(audio, desired_rate)?;

    if options.normalize {
        peak_normalize(&mut audio);
    }

    let duration_seconds = audio.duration_seconds();

    let encoded_bytes = match target_format {
        AudioFormat::Opus => encoders::opus::encode_opus(&audio, options)?,
        AudioFormat::Flac => encoders::flac::encode_flac(&audio, options)?,
        AudioFormat::Wav => encoders::wav::encode_wav(&audio)?,
    };

    let same_format = input_path
        .extension()
        .and_then(|e| e.to_str())
        .and_then(AudioFormat::from_extension)
        .is_some_and(|src| src == target_format);

    let (final_bytes, skipped_because_larger) = if options.prefer_smaller_output
        && same_format
        && encoded_bytes.len() as u64 >= original_size
    {
        (std::fs::read(input_path)?, true)
    } else {
        (encoded_bytes, false)
    };

    std::fs::write(output_path, &final_bytes)?;
    let optimized_size = final_bytes.len() as u64;
    let savings_bytes = original_size as i64 - optimized_size as i64;
    let savings_percent = if original_size > 0 {
        (savings_bytes as f64 / original_size as f64) * 100.0
    } else {
        0.0
    };

    Ok(AudioCompressionResult {
        input_path: input_path.display().to_string(),
        output_path: output_path.display().to_string(),
        output_format: target_format,
        original_size,
        optimized_size,
        savings_bytes,
        savings_percent,
        sample_rate: audio.sample_rate,
        channels: audio.channels,
        duration_seconds,
        skipped_because_larger,
    })
}

fn nearest_opus_sample_rate(rate: u32) -> u32 {
    const VALID: [u32; 5] = [8_000, 12_000, 16_000, 24_000, 48_000];
    if VALID.contains(&rate) {
        return rate;
    }
    // Always preserve quality by snapping upward to 48 kHz unless explicitly lower.
    for &candidate in &VALID {
        if candidate >= rate {
            return candidate;
        }
    }
    48_000
}
