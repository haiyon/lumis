use std::f32::consts::PI;
use std::path::Path;

use hound::{SampleFormat, WavSpec, WavWriter};
use tempfile::tempdir;

use crate::{
    capabilities, compress_audio, probe_audio, AudioCompressionOptions, AudioEffort, AudioFormat,
};

fn write_test_wav(path: &Path, sample_rate: u32, channels: u16, duration_secs: f32) {
    let spec = WavSpec {
        channels,
        sample_rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(path, spec).expect("create test wav");
    let total_frames = (sample_rate as f32 * duration_secs) as usize;
    for i in 0..total_frames {
        let t = i as f32 / sample_rate as f32;
        let left = (2.0 * PI * 440.0 * t).sin() * 0.4;
        let right = (2.0 * PI * 554.37 * t).sin() * 0.3;
        writer.write_sample((left * 32767.0) as i16).unwrap();
        if channels == 2 {
            writer.write_sample((right * 32767.0) as i16).unwrap();
        }
    }
    writer.finalize().unwrap();
}

#[test]
fn capabilities_report_supported_formats() {
    let caps = capabilities();
    assert!(caps.encode_formats.contains(&"Opus".to_string()));
    assert!(caps.encode_formats.contains(&"FLAC".to_string()));
    assert!(caps.encode_formats.contains(&"WAV".to_string()));
    assert!(caps.decode_formats.contains(&"MP3".to_string()));
}

#[test]
fn wav_to_opus_roundtrip_and_probe() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("tone.wav");
    let opus_out = dir.path().join("tone.opus");
    let wav_out = dir.path().join("decoded.wav");
    write_test_wav(&input, 44_100, 2, 1.5);

    let probed = probe_audio(&input).expect("probe wav");
    assert_eq!(probed.sample_rate, Some(44_100));
    assert_eq!(probed.channels, Some(2));
    assert!(probed.duration_seconds.unwrap_or(0.0) > 1.4);

    let options = AudioCompressionOptions {
        format: Some(AudioFormat::Opus),
        bitrate_kbps: Some(64),
        effort: AudioEffort::Balanced,
        ..Default::default()
    };
    let result = compress_audio(&input, &opus_out, &options).expect("compress wav -> opus");
    assert_eq!(result.output_format, AudioFormat::Opus);
    assert_eq!(result.sample_rate, 48_000);
    assert_eq!(result.channels, 2);
    assert!(result.optimized_size < result.original_size / 5);

    let probed_opus = probe_audio(&opus_out).expect("probe opus");
    assert_eq!(probed_opus.codec, "Opus");
    assert_eq!(probed_opus.channels, Some(2));

    let wav_result = compress_audio(
        &opus_out,
        &wav_out,
        &AudioCompressionOptions {
            format: Some(AudioFormat::Wav),
            channels: Some(1),
            normalize: true,
            ..Default::default()
        },
    )
    .expect("decode opus -> mono wav");
    assert_eq!(wav_result.output_format, AudioFormat::Wav);
    assert_eq!(wav_result.channels, 1);
    assert!(wav_result.duration_seconds > 1.4);
}

#[test]
fn wav_to_flac_lossless_compression() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("tone.wav");
    let flac_out = dir.path().join("tone.flac");
    write_test_wav(&input, 48_000, 2, 1.0);

    let result = compress_audio(
        &input,
        &flac_out,
        &AudioCompressionOptions {
            format: Some(AudioFormat::Flac),
            effort: AudioEffort::Best,
            ..Default::default()
        },
    )
    .expect("compress wav -> flac");
    assert_eq!(result.output_format, AudioFormat::Flac);
    assert!(result.optimized_size < result.original_size);

    let probed = probe_audio(&flac_out).expect("probe flac");
    assert_eq!(probed.sample_rate, Some(48_000));
    assert_eq!(probed.channels, Some(2));
}

#[test]
fn speech_mode_downmixes_to_mono() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("stereo.wav");
    let opus_out = dir.path().join("speech.opus");
    write_test_wav(&input, 48_000, 2, 1.0);

    let result = compress_audio(
        &input,
        &opus_out,
        &AudioCompressionOptions {
            format: Some(AudioFormat::Opus),
            speech: true,
            ..Default::default()
        },
    )
    .expect("compress speech opus");
    assert_eq!(result.channels, 1);
    assert!(result.optimized_size < result.original_size / 10);
}

#[test]
fn magic_bytes_probe_and_decode_ogg_opus_with_ogg_or_no_extension() {
    let dir = tempdir().unwrap();
    let wav = dir.path().join("src.wav");
    let opus = dir.path().join("src.opus");
    write_test_wav(&wav, 48_000, 1, 1.0);

    compress_audio(
        &wav,
        &opus,
        &AudioCompressionOptions {
            format: Some(AudioFormat::Opus),
            bitrate_kbps: Some(48),
            ..Default::default()
        },
    )
    .unwrap();

    // Copy the Ogg Opus file to `.ogg` and an extensionless filename.
    let as_ogg = dir.path().join("disguised.ogg");
    let no_ext = dir.path().join("disguised_audio");
    std::fs::copy(&opus, &as_ogg).unwrap();
    std::fs::copy(&opus, &no_ext).unwrap();

    for candidate in [&as_ogg, &no_ext] {
        assert_eq!(
            crate::sniff_audio_container(candidate),
            Some(crate::AudioSignature::OggOpus)
        );
        let meta = probe_audio(candidate).expect("probe misnamed opus");
        assert_eq!(meta.codec, "Opus");
        assert_eq!(meta.container, "OGG");

        let decoded_wav = dir.path().join(format!(
            "{}_out.wav",
            candidate.file_name().unwrap().to_string_lossy()
        ));
        let res = compress_audio(
            candidate,
            &decoded_wav,
            &AudioCompressionOptions {
                format: Some(AudioFormat::Wav),
                ..Default::default()
            },
        )
        .expect("decode misnamed opus");
        assert!(res.duration_seconds > 0.95);
    }
}

#[test]
fn resampling_preserves_exact_duration_with_delay_compensation() {
    let dir = tempdir().unwrap();
    let wav_44k = dir.path().join("tone_44k.wav");
    let wav_48k = dir.path().join("tone_48k.wav");
    write_test_wav(&wav_44k, 44_100, 2, 1.0);

    let res = compress_audio(
        &wav_44k,
        &wav_48k,
        &AudioCompressionOptions {
            format: Some(AudioFormat::Wav),
            sample_rate: Some(48_000),
            prefer_smaller_output: false,
            ..Default::default()
        },
    )
    .expect("resample 44.1k -> 48k");

    assert_eq!(res.sample_rate, 48_000);
    assert!(
        (res.duration_seconds - 1.0).abs() < 0.005,
        "expected ~1.0s after delay compensation, got {:.4}s",
        res.duration_seconds
    );
}

#[test]
fn prefer_smaller_output_protects_same_format_reencode() {
    let dir = tempdir().unwrap();
    let wav = dir.path().join("tone.wav");
    let small_opus = dir.path().join("small.opus");
    let reencoded_opus = dir.path().join("reencoded.opus");
    write_test_wav(&wav, 48_000, 1, 1.0);

    compress_audio(
        &wav,
        &small_opus,
        &AudioCompressionOptions {
            format: Some(AudioFormat::Opus),
            bitrate_kbps: Some(24),
            ..Default::default()
        },
    )
    .unwrap();

    // Re-encoding 24 kbps Opus at 256 kbps would enlarge the file; prefer_smaller_output keeps original.
    let res = compress_audio(
        &small_opus,
        &reencoded_opus,
        &AudioCompressionOptions {
            format: Some(AudioFormat::Opus),
            bitrate_kbps: Some(256),
            prefer_smaller_output: true,
            ..Default::default()
        },
    )
    .unwrap();

    assert!(res.skipped_because_larger);
    assert_eq!(res.optimized_size, res.original_size);
    assert_eq!(
        std::fs::read(&small_opus).unwrap(),
        std::fs::read(&reencoded_opus).unwrap()
    );
}

#[test]
fn multichannel_5_1_downmixes_to_stereo_and_mono() {
    use crate::decode::DecodedAudio;
    use crate::resample::remix_channels;

    let frames = 1000usize;
    let mut samples = Vec::with_capacity(frames * 6);
    for _ in 0..frames {
        samples.extend_from_slice(&[0.2, -0.2, 0.4, 0.1, 0.1, 0.1]);
    }
    let audio = DecodedAudio {
        samples,
        sample_rate: 48_000,
        channels: 6,
        source_bits_per_sample: Some(16),
    };

    let stereo = remix_channels(audio.clone(), 2).unwrap();
    assert_eq!(stereo.channels, 2);
    assert_eq!(stereo.frame_count(), frames);

    let mono = remix_channels(audio, 1).unwrap();
    assert_eq!(mono.channels, 1);
    assert_eq!(mono.frame_count(), frames);
}

#[cfg(unix)]
#[test]
fn probe_audio_rejects_symlinks() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let wav = dir.path().join("real.wav");
    let link = dir.path().join("link.wav");
    write_test_wav(&wav, 48_000, 1, 0.5);
    symlink(&wav, &link).unwrap();

    let err = probe_audio(&link).unwrap_err();
    assert!(err.to_string().contains("symbolic link"));
}
