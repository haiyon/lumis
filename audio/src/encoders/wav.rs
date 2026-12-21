use std::io::Cursor;

use hound::{SampleFormat, WavSpec, WavWriter};

use crate::decode::DecodedAudio;
use crate::error::AudioError;

/// Encodes decoded interleaved `f32` audio into a standard 16-bit PCM WAV buffer.
pub(crate) fn encode_wav(audio: &DecodedAudio) -> Result<Vec<u8>, AudioError> {
    let spec = WavSpec {
        channels: audio.channels,
        sample_rate: audio.sample_rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };

    let mut cursor = Cursor::new(Vec::with_capacity(
        44 + audio.samples.len().saturating_mul(2),
    ));
    {
        let mut writer = WavWriter::new(&mut cursor, spec)
            .map_err(|err| AudioError::Encode(format!("failed to initialize WAV writer: {err}")))?;

        for &sample in &audio.samples {
            let clamped = sample.clamp(-1.0, 1.0);
            let scaled = (clamped * 32767.0).round() as i16;
            writer
                .write_sample(scaled)
                .map_err(|err| AudioError::Encode(format!("failed writing WAV sample: {err}")))?;
        }

        writer
            .finalize()
            .map_err(|err| AudioError::Encode(format!("failed finalizing WAV output: {err}")))?;
    }

    Ok(cursor.into_inner())
}
