use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::error::AudioError;
use crate::limits::{MAX_CHANNELS, MAX_DECODED_SAMPLES, MAX_SAMPLE_RATE, MIN_SAMPLE_RATE};
use crate::probe::validate_audio_input;
use crate::sniff::{sniff_audio_container, AudioSignature};

#[derive(Clone, Debug)]
pub(crate) struct DecodedAudio {
    /// Interleaved normalized `f32` samples in `[-1.0, 1.0]`.
    pub(crate) samples: Vec<f32>,
    pub(crate) sample_rate: u32,
    pub(crate) channels: u16,
    pub(crate) source_bits_per_sample: Option<u32>,
}

impl DecodedAudio {
    pub(crate) fn frame_count(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / usize::from(self.channels)
        }
    }

    pub(crate) fn duration_seconds(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.frame_count() as f64 / f64::from(self.sample_rate)
        }
    }
}

pub(crate) fn decode_audio_file(path: &Path) -> Result<DecodedAudio, AudioError> {
    let _ = validate_audio_input(path)?;
    let sniffed = sniff_audio_container(path);

    // Decode Ogg Opus via opus-pure regardless of whether extension is `.opus`, `.ogg`, or omitted.
    let is_opus = sniffed == Some(AudioSignature::OggOpus)
        || (sniffed.is_none()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("opus")));
    if is_opus {
        return decode_ogg_opus(path);
    }

    decode_via_symphonia(path, sniffed)
}

fn decode_ogg_opus(path: &Path) -> Result<DecodedAudio, AudioError> {
    let file = File::open(path)?;
    let mut reader = opus_pure::OggOpusReader::new(BufReader::new(file))
        .map_err(|err| AudioError::Decode(format!("failed to open Ogg Opus stream: {err:?}")))?;
    let head = reader.head().clone();
    let channels = u16::from(head.channel_count);
    if channels == 0 || channels > 2 {
        return Err(AudioError::UnsupportedFormat(format!(
            "unsupported Opus channel count: {channels} (only mono/stereo supported)"
        )));
    }

    let sample_rate = 48_000_u32;
    let mut decoder = head
        .decoder(sample_rate as i32)
        .map_err(|err| AudioError::Decode(format!("failed to initialize Opus decoder: {err:?}")))?;
    let mut trim = opus_pure::Trim::new(&head, sample_rate as i32, usize::from(channels))
        .map_err(|err| AudioError::Decode(format!("failed to initialize Opus trimmer: {err:?}")))?;

    let mut frame_buf = vec![0.0_f32; opus_pure::MAX_PACKET_SAMPLES * usize::from(channels)];
    let mut samples = Vec::new();

    for packet_result in reader.packets() {
        let pkt = packet_result
            .map_err(|err| AudioError::Decode(format!("failed reading Opus packet: {err:?}")))?;
        let decoded_frames = decoder
            .decode(&pkt.data, opus_pure::MAX_PACKET_SAMPLES, &mut frame_buf)
            .map_err(|err| AudioError::Decode(format!("Opus decode failed: {err:?}")))?;
        let count = decoded_frames * usize::from(channels);
        let usable = trim.keep(&pkt, &frame_buf[..count]);

        if samples.len().saturating_add(usable.len()) > MAX_DECODED_SAMPLES {
            return Err(AudioError::InvalidInput(
                "decoded audio exceeds in-process sample limit; use --backend ffmpeg for very long files"
                    .to_string(),
            ));
        }
        samples.extend_from_slice(usable);
    }

    if samples.is_empty() {
        return Err(AudioError::Decode("no audio samples decoded".to_string()));
    }

    Ok(DecodedAudio {
        samples,
        sample_rate,
        channels,
        source_bits_per_sample: None,
    })
}

fn decode_via_symphonia(
    path: &Path,
    sniffed: Option<AudioSignature>,
) -> Result<DecodedAudio, AudioError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(sig) = sniffed {
        hint.with_extension(sig.symphonia_extension_hint());
    } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|err| AudioError::UnsupportedFormat(format!("unsupported audio input: {err}")))?;

    let track = probed
        .format
        .default_track()
        .or_else(|| {
            probed
                .format
                .tracks()
                .iter()
                .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        })
        .ok_or_else(|| {
            AudioError::UnsupportedFormat("no decodable audio track found".to_string())
        })?;

    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let source_bits_per_sample = codec_params.bits_per_sample;

    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|err| {
            AudioError::UnsupportedFormat(format!("no built-in decoder for codec: {err}"))
        })?;

    let mut sample_rate = codec_params.sample_rate.unwrap_or(0);
    let mut channels = codec_params.channels.map(|c| c.count() as u16).unwrap_or(0);
    let estimated_samples = codec_params
        .n_frames
        .and_then(|n| usize::try_from(n).ok())
        .map(|n| n.saturating_mul(usize::from(channels.max(1))))
        .unwrap_or(0)
        .min(MAX_DECODED_SAMPLES);
    let mut samples: Vec<f32> = Vec::with_capacity(estimated_samples);
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match probed.format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(err) => {
                return Err(AudioError::Decode(format!(
                    "failed reading audio packet: {err}"
                )));
            }
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(err) => return Err(AudioError::Decode(format!("audio decode failed: {err}"))),
        };

        let spec = *decoded.spec();
        if sample_rate == 0 {
            sample_rate = spec.rate;
        }
        if channels == 0 {
            channels = spec.channels.count() as u16;
        }
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate) {
            return Err(AudioError::InvalidInput(format!(
                "unsupported sample rate: {sample_rate} Hz"
            )));
        }
        if channels == 0 || channels > MAX_CHANNELS {
            return Err(AudioError::InvalidInput(format!(
                "unsupported channel count: {channels}"
            )));
        }

        let capacity = decoded.capacity() as u64;
        let buf = match &mut sample_buf {
            Some(buf) if buf.capacity() >= decoded.capacity() * usize::from(channels) => buf,
            slot => slot.insert(SampleBuffer::<f32>::new(capacity, spec)),
        };
        buf.copy_interleaved_ref(decoded);
        let chunk = buf.samples();

        if samples.len().saturating_add(chunk.len()) > MAX_DECODED_SAMPLES {
            return Err(AudioError::InvalidInput(
                "decoded audio exceeds in-process sample limit; use --backend ffmpeg for very long files"
                    .to_string(),
            ));
        }
        samples.extend_from_slice(chunk);
    }

    if samples.is_empty() || sample_rate == 0 || channels == 0 {
        return Err(AudioError::Decode(
            "no audio samples were decoded from input".to_string(),
        ));
    }

    Ok(DecodedAudio {
        samples,
        sample_rate,
        channels,
        source_bits_per_sample,
    })
}
