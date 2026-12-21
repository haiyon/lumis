use flacenc::bitsink::ByteSink;
use flacenc::component::BitRepr;
use flacenc::config::Encoder as FlacEncoderConfig;
use flacenc::error::Verify;
use flacenc::source::MemSource;

use crate::decode::DecodedAudio;
use crate::error::AudioError;
use crate::types::{AudioCompressionOptions, AudioEffort};

/// Encodes decoded interleaved `f32` audio into a pure-Rust FLAC bitstream.
pub(crate) fn encode_flac(
    audio: &DecodedAudio,
    options: &AudioCompressionOptions,
) -> Result<Vec<u8>, AudioError> {
    let bits_per_sample: usize = match audio.source_bits_per_sample {
        Some(24) => 24,
        _ => 16,
    };
    let max_val = ((1_i64 << (bits_per_sample - 1)) - 1) as f64;
    let interleaved: Vec<i32> = audio
        .samples
        .iter()
        .map(|&sample| (f64::from(sample.clamp(-1.0, 1.0)) * max_val).round() as i32)
        .collect();

    let mut config = FlacEncoderConfig::default();
    match options.effort {
        AudioEffort::Fast => {
            config.block_size = 1152;
        }
        AudioEffort::Balanced => {
            config.block_size = 4096;
        }
        AudioEffort::Best => {
            config.block_size = 4608;
        }
    }

    let verified = config
        .into_verified()
        .map_err(|(_, err)| AudioError::Encode(format!("invalid FLAC encoder config: {err:?}")))?;

    let source = MemSource::from_samples(
        &interleaved,
        usize::from(audio.channels),
        bits_per_sample,
        audio.sample_rate as usize,
    );

    let mut flac_stream =
        flacenc::encode_with_fixed_block_size(&verified, source, verified.block_size)
            .map_err(|err| AudioError::Encode(format!("FLAC encoding failed: {err:?}")))?;

    // Per RFC 9639 §8.2, fixed-blocksize streams must report min_block_size == max_block_size
    // in STREAMINFO even when the final frame is shorter; flacenc's add_frame shrinks
    // min_block_size to the trailing frame's length, which strict decoders (e.g. Symphonia)
    // interpret as a variable-blocksize mismatch.
    flac_stream
        .stream_info_mut()
        .set_block_sizes(verified.block_size, verified.block_size)
        .map_err(|err| AudioError::Encode(format!("invalid FLAC block size: {err:?}")))?;

    let mut sink = ByteSink::new();
    flac_stream
        .write(&mut sink)
        .map_err(|err| AudioError::Encode(format!("failed serializing FLAC stream: {err:?}")))?;

    Ok(sink.as_slice().to_vec())
}
