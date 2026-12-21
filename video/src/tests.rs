use tempfile::tempdir;

use crate::{
    capabilities, compress_video_to_path, probe_video, probe_video_builtin, resolve_video_codec,
    sniff_video_bytes, transcode_audio_ffmpeg_to_path, validate_video_input, FfmpegAudioEffort,
    FfmpegAudioFormat, FfmpegAudioOptions, FfmpegToolchain, HwAccelMode, ResolvedVideoCodec,
    VideoCodec, VideoCompressionOptions, VideoFormat, VideoPreset, VideoSignature,
    MAX_VIDEO_INPUT_BYTES,
};

#[test]
fn capabilities_and_codec_resolution_rules() {
    let caps = capabilities();
    assert_eq!(caps.max_input_bytes, MAX_VIDEO_INPUT_BYTES);
    assert!(caps.builtin_probe_containers.contains(&"MP4".to_string()));

    assert_eq!(
        resolve_video_codec(VideoFormat::Mp4, VideoPreset::Web, VideoCodec::Auto).unwrap(),
        ResolvedVideoCodec::H264
    );
    assert_eq!(
        resolve_video_codec(VideoFormat::Mp4, VideoPreset::Small, VideoCodec::Auto).unwrap(),
        ResolvedVideoCodec::Hevc
    );
    assert_eq!(
        resolve_video_codec(VideoFormat::Webm, VideoPreset::Balanced, VideoCodec::Auto).unwrap(),
        ResolvedVideoCodec::Vp9
    );
    assert!(resolve_video_codec(VideoFormat::Webm, VideoPreset::Web, VideoCodec::H264).is_err());
}

#[test]
fn video_and_ffmpeg_audio_option_validation_rejects_invalid_bounds() {
    use crate::{validate_ffmpeg_audio_options, validate_video_options};

    // Valid defaults
    assert!(validate_video_options(
        &VideoCompressionOptions::default(),
        Some(ResolvedVideoCodec::H264)
    )
    .is_ok());

    // CRF bounds: H.264/HEVC max 51, AV1/VP9 max 63
    assert!(validate_video_options(
        &VideoCompressionOptions {
            crf: Some(52),
            ..Default::default()
        },
        Some(ResolvedVideoCodec::H264)
    )
    .is_err());
    assert!(validate_video_options(
        &VideoCompressionOptions {
            crf: Some(60),
            ..Default::default()
        },
        Some(ResolvedVideoCodec::Av1)
    )
    .is_ok());
    assert!(validate_video_options(
        &VideoCompressionOptions {
            crf: Some(64),
            ..Default::default()
        },
        Some(ResolvedVideoCodec::Vp9)
    )
    .is_err());

    // Height, fps, and audio bitrate bounds
    assert!(validate_video_options(
        &VideoCompressionOptions {
            max_height: Some(0),
            ..Default::default()
        },
        Some(ResolvedVideoCodec::H264)
    )
    .is_err());
    for bad_fps in [0.0, -24.0, f64::NAN, f64::INFINITY, 500.0] {
        assert!(validate_video_options(
            &VideoCompressionOptions {
                fps: Some(bad_fps),
                ..Default::default()
            },
            Some(ResolvedVideoCodec::H264)
        )
        .is_err());
    }
    assert!(validate_video_options(
        &VideoCompressionOptions {
            audio_bitrate_kbps: Some(0),
            ..Default::default()
        },
        Some(ResolvedVideoCodec::H264)
    )
    .is_err());

    // FFmpeg audio bounds
    assert!(validate_ffmpeg_audio_options(&FfmpegAudioOptions {
        format: FfmpegAudioFormat::Mp3,
        bitrate_kbps: Some(0),
        sample_rate: None,
        channels: None,
        effort: FfmpegAudioEffort::Balanced,
        speech: false,
        normalize: false,
        strip_metadata: true,
        prefer_smaller_output: true,
    })
    .is_err());
    assert!(validate_ffmpeg_audio_options(&FfmpegAudioOptions {
        format: FfmpegAudioFormat::Mp3,
        bitrate_kbps: Some(128),
        sample_rate: Some(100),
        channels: None,
        effort: FfmpegAudioEffort::Balanced,
        speech: false,
        normalize: false,
        strip_metadata: true,
        prefer_smaller_output: true,
    })
    .is_err());
    assert!(validate_ffmpeg_audio_options(&FfmpegAudioOptions {
        format: FfmpegAudioFormat::Mp3,
        bitrate_kbps: Some(128),
        sample_rate: Some(48_000),
        channels: Some(0),
        effort: FfmpegAudioEffort::Balanced,
        speech: false,
        normalize: false,
        strip_metadata: true,
        prefer_smaller_output: true,
    })
    .is_err());
}

#[test]
fn magic_byte_sniffing_distinguishes_video_from_audio_and_images() {
    // MP4 isom brand
    assert_eq!(
        sniff_video_bytes(b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00"),
        Some(VideoSignature::Mp4)
    );
    // QuickTime MOV
    assert_eq!(
        sniff_video_bytes(b"\x00\x00\x00\x14ftypqt  \x20\x05\x03\x00"),
        Some(VideoSignature::Mov)
    );
    // Audio-only M4A and image AVIF must NOT be classified as video
    assert_eq!(
        sniff_video_bytes(b"\x00\x00\x00\x18ftypM4A \x00\x00\x00\x00"),
        None
    );
    assert_eq!(
        sniff_video_bytes(b"\x00\x00\x00\x1cftypavif\x00\x00\x00\x00"),
        None
    );
    // WebM vs MKV EBML headers
    assert_eq!(
        sniff_video_bytes(b"\x1A\x45\xDF\xA3\x9F\x42\x82\x84webm"),
        Some(VideoSignature::Webm)
    );
    assert_eq!(
        sniff_video_bytes(b"\x1A\x45\xDF\xA3\x9F\x42\x82\x88matroska"),
        Some(VideoSignature::Mkv)
    );
    // RIFF AVI
    assert_eq!(
        sniff_video_bytes(b"RIFF\x24\x00\x00\x00AVI LIST"),
        Some(VideoSignature::Avi)
    );
}

#[test]
fn validate_video_input_rejects_empty_files_and_symlinks() {
    let dir = tempdir().unwrap();
    let empty = dir.path().join("empty.mp4");
    std::fs::write(&empty, b"").unwrap();
    assert!(validate_video_input(&empty).is_err());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let real = dir.path().join("real.mp4");
        let link = dir.path().join("link.mp4");
        std::fs::write(&real, b"\x00\x00\x00\x18ftypisom").unwrap();
        symlink(&real, &link).unwrap();

        let err = validate_video_input(&link).unwrap_err();
        assert!(err.to_string().contains("symbolic link"));
    }
}

#[test]
fn ffmpeg_end_to_end_probe_hevc_and_compression() {
    let toolchain = FfmpegToolchain::detect();
    if !toolchain.available {
        return;
    }
    let ffmpeg = toolchain.ffmpeg_binary().unwrap();
    let dir = tempdir().unwrap();

    // Generate H.264 MP4
    let mp4_path = dir.path().join("clip.mp4");
    let gen = std::process::Command::new(&ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=320x240:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&mp4_path)
        .output()
        .unwrap();
    assert!(gen.status.success());

    // Extensionless file should still be probed via magic bytes
    let extensionless = dir.path().join("clip_no_ext");
    std::fs::copy(&mp4_path, &extensionless).unwrap();
    let builtin = probe_video_builtin(&extensionless).unwrap();
    assert_eq!(builtin.container, "MP4");
    assert_eq!(builtin.video.as_ref().unwrap().codec, "H.264");

    // Deep dual-layer probe
    let deep = probe_video(&mp4_path, true).unwrap();
    assert_eq!(deep.probe_backend, "builtin+ffprobe");
    assert_eq!(deep.container, "MP4");
    assert_eq!(deep.video.as_ref().unwrap().width, Some(320));

    // Compress to HEVC MP4 and verify built-in HEVC marker detection
    let hevc_out = dir.path().join("clip_hevc.mp4");
    let hevc_res = compress_video_to_path(
        &toolchain,
        &mp4_path,
        &hevc_out,
        &VideoCompressionOptions {
            format: VideoFormat::Mp4,
            preset: VideoPreset::Small,
            codec: VideoCodec::Hevc,
            hw: HwAccelMode::Off,
            prefer_smaller_output: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(hevc_res.optimized_size > 0);
    let hevc_builtin = probe_video_builtin(&hevc_out).unwrap();
    assert_eq!(hevc_builtin.video.as_ref().unwrap().codec, "HEVC");

    // Transcode audio track to AAC (.m4a using standard mp4 muxer)
    let m4a_out = dir.path().join("audio.m4a");
    let aac_res = transcode_audio_ffmpeg_to_path(
        &toolchain,
        &mp4_path,
        &m4a_out,
        &FfmpegAudioOptions {
            format: FfmpegAudioFormat::Aac,
            bitrate_kbps: Some(96),
            sample_rate: None,
            channels: None,
            effort: FfmpegAudioEffort::Balanced,
            speech: false,
            normalize: false,
            strip_metadata: true,
            prefer_smaller_output: false,
        },
    )
    .unwrap();
    assert!(aac_res.optimized_size > 0);
}
