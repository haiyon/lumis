use opus_pure::{Application, OggOpusWriter, OpusEncoder, OpusHead, MAX_PACKET_BYTES};

use crate::decode::DecodedAudio;
use crate::error::AudioError;
use crate::limits::{MAX_OPUS_BITRATE_KBPS, MIN_OPUS_BITRATE_KBPS};
use crate::types::{AudioCompressionOptions, AudioEffort};

/// Encodes decoded interleaved `f32` audio into an Ogg Opus stream using `opus-pure`.
pub(crate) fn encode_opus(
    audio: &DecodedAudio,
    options: &AudioCompressionOptions,
) -> Result<Vec<u8>, AudioError> {
    let channels = usize::from(audio.channels);
    if channels == 0 || channels > 2 {
        return Err(AudioError::InvalidInput(format!(
            "Opus encoder supports 1 or 2 channels, got {channels}"
        )));
    }

    let application = if options.speech {
        Application::Voip
    } else {
        Application::Audio
    };

    let mut encoder = OpusEncoder::new(audio.sample_rate as i32, channels, application)
        .map_err(|err| AudioError::Encode(format!("failed to initialize Opus encoder: {err:?}")))?;

    let default_bitrate = if options.speech {
        32
    } else if channels == 1 {
        64
    } else {
        96
    };
    let bitrate_kbps = options
        .bitrate_kbps
        .unwrap_or(default_bitrate)
        .clamp(MIN_OPUS_BITRATE_KBPS, MAX_OPUS_BITRATE_KBPS);
    encoder.bitrate_bps = (bitrate_kbps * 1_000) as i32;

    encoder.complexity = match options.effort {
        AudioEffort::Fast => 4,
        AudioEffort::Balanced => 8,
        AudioEffort::Best => 10,
    };

    let head = OpusHead::for_encoder(&encoder, audio.sample_rate);
    let pre_skip = u64::from(head.pre_skip);

    // 20 ms Opus frames (standard RFC 6716 / RFC 7845 framing).
    let frame_size = (audio.sample_rate as usize) / 50;
    let frame_samples = frame_size * channels;

    let mut writer = OggOpusWriter::new(Vec::new(), head)
        .map_err(|err| AudioError::Encode(format!("failed to create Ogg Opus writer: {err:?}")))?;

    let mut packet_buf = vec![0_u8; MAX_PACKET_BYTES];
    let mut padded_frame = vec![0.0_f32; frame_samples];

    // Total 48 kHz granule duration for gapless RFC 7845 end-trimming.
    let total_input_frames = audio.frame_count() as u64;
    let audio_samples_48k =
        (total_input_frames.saturating_mul(48_000)).div_ceil(u64::from(audio.sample_rate));
    let target_final_granule = pre_skip.saturating_add(audio_samples_48k);

    // Append encoder lookahead silence so the tail of the signal is flushed cleanly.
    let lookahead_samples = encoder.lookahead() * channels;
    let total_samples = audio.samples.len() + lookahead_samples;
    let mut offset = 0;

    while offset < total_samples {
        let end = (offset + frame_samples).min(total_samples);
        let is_last = end >= total_samples;

        let pcm = if end <= audio.samples.len() && (end - offset) == frame_samples {
            &audio.samples[offset..end]
        } else {
            padded_frame.fill(0.0);
            if offset < audio.samples.len() {
                let copy_end = end.min(audio.samples.len());
                let len = copy_end - offset;
                padded_frame[..len].copy_from_slice(&audio.samples[offset..copy_end]);
            }
            &padded_frame
        };

        let written = encoder
            .encode(pcm, frame_size, &mut packet_buf)
            .map_err(|err| AudioError::Encode(format!("Opus frame encode failed: {err:?}")))?;

        if is_last {
            let current_granule = writer.granule().max(0) as u64;
            let remaining = target_final_granule.saturating_sub(current_granule);
            let packet_48k =
                opus_pure::packet::samples_48k(&packet_buf[..written]).unwrap_or(960) as u64;
            let duration_48k = if remaining > 0 && remaining <= packet_48k {
                remaining as u32
            } else {
                packet_48k as u32
            };
            writer
                .write_packet_with_duration(&packet_buf[..written], duration_48k)
                .map_err(|err| {
                    AudioError::Encode(format!("failed writing final Ogg Opus packet: {err:?}"))
                })?;
        } else {
            writer.write_packet(&packet_buf[..written]).map_err(|err| {
                AudioError::Encode(format!("failed writing Ogg Opus packet: {err:?}"))
            })?;
        }

        offset = end;
    }

    writer
        .finish()
        .map_err(|err| AudioError::Encode(format!("failed finalizing Ogg Opus stream: {err:?}")))
}
