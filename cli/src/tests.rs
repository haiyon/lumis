use std::path::{Path, PathBuf};

use clap::Parser;
use lumis_image::{CompressionOptions, ImageFormat, Optimizer};
use tempfile::TempDir;

use crate::args::{
    resolve_single_output_path, Cli, Command, CompressionArgs, EffortArg, FormatArg,
};
use crate::batch::{
    batch_target_path, collect_batch_entries, collect_batch_entries_from_directory,
    collect_batch_entries_from_pattern, disambiguate_batch_entries, expand_brace_patterns,
    resolved_batch_output_format, validate_batch_directory_boundaries, BatchEntry,
};
use crate::dedupe::scan_duplicates;

#[test]
fn compression_args_keeps_metadata_switches_distinct() {
    let args = CompressionArgs {
        quality: 82,
        format: Some(FormatArg::Webp),
        max_dimension: Some(2560),
        effort: EffortArg::Balanced,
        keep_larger: false,
        keep_metadata: false,
        prefer_smaller_output: true,
        strip_metadata: false,
        strip_exif: true,
        strip_gps: true,
        preserve_icc: true,
        lossy_png: true,
        metrics: false,
    };
    let options = args.to_options();

    assert_eq!(options.format, Some(ImageFormat::WebP));
    assert!(!options.strip_metadata);
    assert!(options.strip_exif);
    assert!(options.strip_gps);
    assert!(options.preserve_icc);
    assert!(!options.compute_metrics);
    assert!(options.lossy_png);
}

#[test]
fn optimizer_capabilities_and_default_options_are_consistent() {
    let caps = Optimizer::new().capabilities();
    assert!(!caps.version.is_empty());
    assert_eq!(caps.supported_formats.len(), 5);
    assert!(caps.max_input_bytes > 0);
    assert!(caps.max_image_width >= caps.max_webp_dimension);

    let defaults = CompressionOptions::default();
    assert_eq!(defaults.quality, 82);
    assert!(defaults.prefer_smaller_output);
    assert!(defaults.strip_metadata);
    assert!(!defaults.compute_metrics);
}

#[test]
fn resolve_single_output_path_supports_explicit_in_place_and_format_derivation() {
    let input = Path::new("photos/hero.png");

    assert_eq!(
        resolve_single_output_path(input, Some(PathBuf::from("out/hero.webp")), false, None)
            .unwrap(),
        PathBuf::from("out/hero.webp")
    );
    assert_eq!(
        resolve_single_output_path(input, None, true, None).unwrap(),
        PathBuf::from("photos/hero.png")
    );
    assert_eq!(
        resolve_single_output_path(input, None, false, Some(FormatArg::Webp)).unwrap(),
        PathBuf::from("photos/hero.webp")
    );
    assert!(resolve_single_output_path(input, None, false, Some(FormatArg::Png)).is_err());
    assert!(resolve_single_output_path(input, None, false, None).is_err());
    // Reject --in-place cross-format conversion, allow same-format --in-place
    assert!(resolve_single_output_path(input, None, true, Some(FormatArg::Webp)).is_err());
    assert_eq!(
        resolve_single_output_path(input, None, true, Some(FormatArg::Png)).unwrap(),
        PathBuf::from("photos/hero.png")
    );
}

#[test]
fn resolved_batch_output_format_preserves_gif_by_default() {
    assert_eq!(
        resolved_batch_output_format(ImageFormat::Gif, true, None),
        ImageFormat::Gif
    );
    assert_eq!(
        resolved_batch_output_format(ImageFormat::Gif, false, Some(ImageFormat::WebP)),
        ImageFormat::WebP
    );
}

#[test]
fn collect_batch_entries_from_directory_recurses_supported_files() {
    let temp_dir = TempDir::new().unwrap();
    let nested_dir = temp_dir.path().join("nested");
    std::fs::create_dir_all(&nested_dir).unwrap();
    std::fs::write(temp_dir.path().join("one.png"), b"png").unwrap();
    std::fs::write(nested_dir.join("two.avif"), b"avif").unwrap();
    std::fs::write(nested_dir.join("three.svg"), b"<svg/>").unwrap();
    std::fs::write(nested_dir.join("ignored.txt"), b"txt").unwrap();

    let entries = collect_batch_entries_from_directory(temp_dir.path()).unwrap();

    assert_eq!(entries.len(), 3);
    assert!(entries
        .iter()
        .any(|entry| entry.input_path.ends_with("one.png")));
    assert!(entries
        .iter()
        .any(|entry| entry.input_path.ends_with("two.avif")));
    assert!(entries
        .iter()
        .any(|entry| entry.input_path.ends_with("three.svg")));
    assert!(entries
        .iter()
        .any(|entry| entry.output_stem == Path::new("one")));
    assert!(entries
        .iter()
        .any(|entry| entry.output_stem == Path::new("nested/two")));
    assert!(entries
        .iter()
        .any(|entry| entry.output_stem == Path::new("nested/three")));
}

#[test]
fn collect_batch_entries_supports_positional_paths() {
    let temp_dir = TempDir::new().unwrap();
    let a = temp_dir.path().join("alpha.png");
    let b = temp_dir.path().join("beta.jpg");
    std::fs::write(&a, b"png").unwrap();
    std::fs::write(&b, b"jpg").unwrap();

    let entries = collect_batch_entries(&[a, b], None, None).unwrap();
    assert_eq!(entries.len(), 2);
}

#[test]
fn disambiguate_batch_entries_keeps_duplicate_output_stems_distinct() {
    let temp_dir = TempDir::new().unwrap();
    let first_input = temp_dir.path().join("first").join("logo.png");
    let second_input = temp_dir.path().join("second").join("logo.jpg");
    let entries = disambiguate_batch_entries(vec![
        BatchEntry {
            input_path: first_input,
            output_stem: PathBuf::from("logo"),
        },
        BatchEntry {
            input_path: second_input,
            output_stem: PathBuf::from("logo"),
        },
    ]);

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].output_stem, Path::new("logo"));
    assert_ne!(entries[0].output_stem, entries[1].output_stem);
    assert!(entries[1]
        .output_stem
        .file_name()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.starts_with("logo-")));
}

#[test]
fn batch_target_path_preserves_relative_and_dotted_stems() {
    let output_stem = PathBuf::from("nested").join("photo.v1.final");
    assert_eq!(
        batch_target_path(Path::new("out"), &output_stem, ImageFormat::WebP),
        PathBuf::from("out")
            .join("nested")
            .join("photo.v1.final.webp")
    );
}

#[test]
fn disambiguate_batch_entries_avoids_case_insensitive_collisions() {
    let temp_dir = TempDir::new().unwrap();
    let entries = disambiguate_batch_entries(vec![
        BatchEntry {
            input_path: temp_dir.path().join("a").join("Photo.png"),
            output_stem: PathBuf::from("Photo"),
        },
        BatchEntry {
            input_path: temp_dir.path().join("b").join("photo.jpg"),
            output_stem: PathBuf::from("photo"),
        },
    ]);

    assert_ne!(
        entries[0]
            .output_stem
            .to_string_lossy()
            .to_ascii_lowercase(),
        entries[1]
            .output_stem
            .to_string_lossy()
            .to_ascii_lowercase()
    );
}

#[test]
fn cli_supports_negation_in_place_and_json_flags() {
    let cli = Cli::try_parse_from([
        "lumis",
        "compress",
        "in.png",
        "--in-place",
        "--no-prefer-smaller-output",
        "--no-strip-metadata",
        "--lossy-png",
        "--json",
    ])
    .unwrap();

    match cli.command {
        Command::Compress {
            in_place,
            compression,
            json,
            ..
        } => {
            let options = compression.to_options();
            assert!(in_place);
            assert!(!options.prefer_smaller_output);
            assert!(!options.strip_metadata);
            assert!(options.lossy_png);
            assert!(json);
        }
        _ => panic!("expected Compress command"),
    }

    let cli_batch = Cli::try_parse_from([
        "lumis",
        "batch",
        "--input-dir",
        "in",
        "--output-dir",
        "out",
        "--format",
        "gif",
        "--prefer-smaller-output",
        "false",
        "--strip-metadata",
        "false",
        "--dry-run",
    ])
    .unwrap();

    match cli_batch.command {
        Command::Batch {
            compression,
            dry_run,
            ..
        } => {
            let options = compression.to_options();
            assert!(!options.prefer_smaller_output);
            assert!(!options.strip_metadata);
            assert_eq!(options.format, Some(ImageFormat::Gif));
            assert!(dry_run);
        }
        _ => panic!("expected Batch command"),
    }
}

#[test]
fn cli_parses_all_universal_subcommands() {
    assert!(matches!(
        Cli::try_parse_from(["lumis", "info", "--json"])
            .unwrap()
            .command,
        Command::Info { json: true }
    ));

    assert!(matches!(
        Cli::try_parse_from([
            "lumis",
            "inspect",
            "photo.png",
            "--palette",
            "--colors",
            "5",
            "--json"
        ])
        .unwrap()
        .command,
        Command::Inspect {
            palette: true,
            colors: 5,
            json: true,
            ..
        }
    ));

    assert!(matches!(
        Cli::try_parse_from(["lumis", "analyze", "in.png", "--json"])
            .unwrap()
            .command,
        Command::Analyze { json: true, .. }
    ));

    assert!(matches!(
        Cli::try_parse_from([
            "lumis",
            "svg",
            "icon.svg",
            "--in-place",
            "--precision",
            "3",
            "--json",
        ])
        .unwrap()
        .command,
        Command::Svg {
            in_place: true,
            precision: Some(3),
            json: true,
            ..
        }
    ));

    assert!(matches!(
        Cli::try_parse_from(["lumis", "fingerprint", "photo.png", "--json"])
            .unwrap()
            .command,
        Command::Fingerprint { json: true, .. }
    ));

    assert!(matches!(
        Cli::try_parse_from(["lumis", "palette", "hero.png", "--colors", "5", "--json"])
            .unwrap()
            .command,
        Command::Palette {
            colors: 5,
            json: true,
            ..
        }
    ));

    assert!(matches!(
        Cli::try_parse_from([
            "lumis",
            "similar",
            "hero.png",
            "library",
            "--limit",
            "8",
            "--min-score",
            "0.5",
            "--json",
        ])
        .unwrap()
        .command,
        Command::Similar {
            limit: 8,
            json: true,
            ..
        }
    ));

    assert!(matches!(
        Cli::try_parse_from([
            "lumis",
            "batch",
            "--input-dir",
            "assets",
            "--in-place",
            "--dry-run",
            "--json",
        ])
        .unwrap()
        .command,
        Command::Batch {
            in_place: true,
            output_dir: None,
            dry_run: true,
            json: true,
            ..
        }
    ));

    assert!(matches!(
        Cli::try_parse_from(["lumis", "compare", "a.png", "b.webp", "--json"])
            .unwrap()
            .command,
        Command::Compare { json: true, .. }
    ));

    assert!(matches!(
        Cli::try_parse_from([
            "lumis",
            "dedupe",
            "assets",
            "--threshold",
            "8",
            "--exact-only",
            "--json",
        ])
        .unwrap()
        .command,
        Command::Dedupe {
            threshold: 8,
            exact_only: true,
            json: true,
            ..
        }
    ));
}

#[test]
fn dedupe_detects_exact_duplicates() {
    let temp_dir = TempDir::new().unwrap();
    std::fs::write(temp_dir.path().join("a.txt"), b"identical-payload").unwrap();
    std::fs::write(temp_dir.path().join("b.txt"), b"identical-payload").unwrap();
    std::fs::write(temp_dir.path().join("c.txt"), b"different-payload").unwrap();

    let report = scan_duplicates(temp_dir.path(), 5, true, Some(2)).unwrap();
    assert_eq!(report.scanned_files, 3);
    assert_eq!(report.exact_duplicate_groups.len(), 1);
    assert_eq!(report.exact_duplicate_groups[0].files.len(), 2);
    assert_eq!(report.total_reclaimable_bytes, 17);
}

#[test]
fn batch_directory_boundaries_reject_nested_output_directory() {
    let temp_dir = TempDir::new().unwrap();
    let input_dir = temp_dir.path().join("input");
    let output_dir = input_dir.join("output");
    std::fs::create_dir_all(&output_dir).unwrap();

    assert!(validate_batch_directory_boundaries(&input_dir, &output_dir).is_err());
}

#[test]
fn expand_brace_patterns_expands_multiple_extensions() {
    let expanded = expand_brace_patterns("photos/**/*.{png,jpg,avif}").unwrap();

    assert_eq!(
        expanded,
        vec![
            "photos/**/*.png".to_string(),
            "photos/**/*.jpg".to_string(),
            "photos/**/*.avif".to_string()
        ]
    );
}

#[test]
fn collect_batch_entries_from_pattern_supports_brace_expansion() {
    let temp_dir = TempDir::new().unwrap();
    std::fs::write(temp_dir.path().join("one.jpg"), b"jpg").unwrap();
    std::fs::write(temp_dir.path().join("two.png"), b"png").unwrap();
    std::fs::write(temp_dir.path().join("three.txt"), b"txt").unwrap();

    let pattern = format!("{}/*.{{jpg,png}}", temp_dir.path().display());
    let entries = collect_batch_entries_from_pattern(&pattern).unwrap();

    assert_eq!(entries.len(), 2);
    assert!(entries
        .iter()
        .any(|entry| entry.input_path.ends_with("one.jpg")));
    assert!(entries
        .iter()
        .any(|entry| entry.input_path.ends_with("two.png")));
}

#[test]
fn resolve_worker_count_bounds_default_and_rejects_zero() {
    assert!(crate::safety::resolve_worker_count(Some(0)).is_err());
    let default_workers = crate::safety::resolve_worker_count(None).unwrap();
    assert!((1..=crate::safety::DEFAULT_MAX_WORKERS).contains(&default_workers));
    let capped = crate::safety::resolve_worker_count(Some(999)).unwrap();
    assert!(capped <= crate::safety::HARD_MAX_WORKERS);
}

#[test]
fn write_output_atomically_overwrites_existing_and_cleans_up_on_error() {
    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("result.webp");

    let err: anyhow::Result<()> = crate::safety::write_output_atomically(&target, |staged| {
        std::fs::write(staged, b"partial-bytes")?;
        anyhow::bail!("simulated failure")
    });
    assert!(err.is_err());
    assert!(!target.exists());
    let leftovers: Vec<_> = std::fs::read_dir(temp_dir.path()).unwrap().collect();
    assert!(leftovers.is_empty());

    crate::safety::write_output_atomically(&target, |staged| {
        std::fs::write(staged, b"first-bytes")?;
        Ok(())
    })
    .unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"first-bytes");

    crate::safety::write_output_atomically(&target, |staged| {
        std::fs::write(staged, b"updated-bytes")?;
        Ok(())
    })
    .unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"updated-bytes");
}

#[cfg(unix)]
#[test]
fn is_safe_regular_file_rejects_symlinks() {
    use std::os::unix::fs::symlink;

    let temp_dir = TempDir::new().unwrap();
    let real_file = temp_dir.path().join("real.png");
    let link_file = temp_dir.path().join("link.png");
    std::fs::write(&real_file, b"png").unwrap();
    symlink(&real_file, &link_file).unwrap();

    let canonical_root = std::fs::canonicalize(temp_dir.path()).unwrap();
    assert!(crate::safety::is_safe_regular_file(
        &real_file,
        Some(&canonical_root)
    ));
    assert!(!crate::safety::is_safe_regular_file(
        &link_file,
        Some(&canonical_root)
    ));
}

fn write_synthetic_wav(path: &Path) {
    let sample_rate: u32 = 48_000;
    let channels: u16 = 2;
    let bits_per_sample: u16 = 16;
    let frames: u32 = sample_rate; // 1.0 second
    let data_len = frames * u32::from(channels) * u32::from(bits_per_sample / 8);
    let byte_rate = sample_rate * u32::from(channels) * u32::from(bits_per_sample / 8);
    let block_align = channels * (bits_per_sample / 8);

    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&block_align.to_le_bytes());
    bytes.extend_from_slice(&bits_per_sample.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());

    for i in 0..frames {
        let t = i as f64 / f64::from(sample_rate);
        let sample = ((2.0 * std::f64::consts::PI * 440.0 * t).sin() * 12_000.0) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn cli_parses_audio_video_and_deep_inspect_commands() {
    assert!(matches!(
        Cli::try_parse_from(["lumis", "inspect", "clip.mp4", "--deep", "--json"])
            .unwrap()
            .command,
        Command::Inspect {
            deep: true,
            json: true,
            ..
        }
    ));

    assert!(matches!(
        Cli::try_parse_from([
            "lumis",
            "audio",
            "voice.wav",
            "--format",
            "opus",
            "--speech",
            "--bitrate",
            "32",
            "--backend",
            "builtin",
            "--json",
        ])
        .unwrap()
        .command,
        Command::Audio {
            speech: true,
            bitrate: Some(32),
            backend: crate::args::AudioBackendArg::Builtin,
            json: true,
            ..
        }
    ));

    assert!(matches!(
        Cli::try_parse_from([
            "lumis",
            "video",
            "demo.mov",
            "--preset",
            "web",
            "--codec",
            "h264",
            "--hw",
            "auto",
            "--max-height",
            "720",
            "--mute",
            "--json",
        ])
        .unwrap()
        .command,
        Command::Video {
            preset: crate::args::VideoPresetArg::Web,
            codec: crate::args::VideoCodecArg::H264,
            hw: crate::args::HwAccelArg::Auto,
            max_height: Some(720),
            mute: true,
            json: true,
            ..
        }
    ));
}

#[test]
fn media_kind_classification_and_output_path_resolution() {
    use crate::media::{classify_media_kind, resolve_media_output_path, MediaKind};

    assert_eq!(classify_media_kind(Path::new("song.wav")), MediaKind::Audio);
    assert_eq!(
        classify_media_kind(Path::new("podcast.opus")),
        MediaKind::Audio
    );
    assert_eq!(classify_media_kind(Path::new("clip.mp4")), MediaKind::Video);
    assert_eq!(
        classify_media_kind(Path::new("screen.mov")),
        MediaKind::Video
    );
    assert_eq!(classify_media_kind(Path::new("hero.png")), MediaKind::Image);

    let derived =
        resolve_media_output_path(Path::new("audio/voice.wav"), None, false, "opus").unwrap();
    assert_eq!(derived, PathBuf::from("audio/voice.opus"));
    assert!(resolve_media_output_path(Path::new("audio/voice.opus"), None, false, "opus").is_err());
    assert_eq!(
        resolve_media_output_path(Path::new("audio/voice.opus"), None, true, "opus").unwrap(),
        PathBuf::from("audio/voice.opus")
    );
    // Reject cross-format --in-place, allow equivalent media extensions (m4v -> mp4, aac -> m4a)
    assert!(resolve_media_output_path(Path::new("audio/voice.wav"), None, true, "opus").is_err());
    assert!(resolve_media_output_path(Path::new("video/clip.mov"), None, true, "mp4").is_err());
    assert_eq!(
        resolve_media_output_path(Path::new("video/clip.m4v"), None, true, "mp4").unwrap(),
        PathBuf::from("video/clip.m4v")
    );
    assert_eq!(
        resolve_media_output_path(Path::new("audio/track.aac"), None, true, "m4a").unwrap(),
        PathBuf::from("audio/track.aac")
    );
}

#[test]
fn cli_supports_concise_short_flags_and_policy_overrides() {
    let audio = Cli::try_parse_from([
        "lumis",
        "audio",
        "voice.wav",
        "-f",
        "opus",
        "-b",
        "48",
        "-r",
        "24000",
        "-c",
        "1",
        "-e",
        "best",
        "--keep-metadata",
        "--keep-larger",
    ])
    .unwrap();
    match audio.command {
        Command::Audio {
            format,
            bitrate,
            sample_rate,
            channels,
            effort,
            policy,
            ..
        } => {
            assert_eq!(format, Some(crate::args::AudioFormatArg::Opus));
            assert_eq!(bitrate, Some(48));
            assert_eq!(sample_rate, Some(24_000));
            assert_eq!(channels, Some(1));
            assert_eq!(effort, crate::args::AudioEffortArg::Best);
            assert!(policy.keep_metadata);
            assert!(policy.keep_larger);
        }
        _ => panic!("expected Audio command"),
    }

    let video = Cli::try_parse_from([
        "lumis",
        "video",
        "demo.mov",
        "-f",
        "mp4",
        "-p",
        "small",
        "-c",
        "hevc",
        "--height",
        "720",
        "--keep-metadata",
        "--keep-larger",
    ])
    .unwrap();
    match video.command {
        Command::Video {
            format,
            preset,
            codec,
            max_height,
            policy,
            ..
        } => {
            assert_eq!(format, Some(crate::args::VideoFormatArg::Mp4));
            assert_eq!(preset, crate::args::VideoPresetArg::Small);
            assert_eq!(codec, crate::args::VideoCodecArg::Hevc);
            assert_eq!(max_height, Some(720));
            assert!(policy.keep_metadata);
            assert!(policy.keep_larger);
        }
        _ => panic!("expected Video command"),
    }
}

#[test]
fn audio_builtin_wav_to_opus_flac_and_inspect_dual_layer() {
    use crate::args::{AudioBackendArg, AudioEffortArg, AudioFormatArg};
    use crate::media::{inspect_audio_dual_layer, run_audio_compression, AudioCommandConfig};

    let temp_dir = TempDir::new().unwrap();
    let wav_path = temp_dir.path().join("tone.wav");
    write_synthetic_wav(&wav_path);

    // Built-in probe of WAV
    let wav_info = inspect_audio_dual_layer(&wav_path, false).unwrap();
    assert_eq!(wav_info.media_type, "audio");
    assert_eq!(wav_info.probe_backend, "builtin");
    assert_eq!(wav_info.sample_rate, Some(48_000));
    assert_eq!(wav_info.channels, Some(2));

    // Built-in WAV -> Opus (speech mode)
    let opus_path = temp_dir.path().join("tone.opus");
    let opus_res = run_audio_compression(AudioCommandConfig {
        input: wav_path.clone(),
        output: Some(opus_path.clone()),
        in_place: false,
        format: Some(AudioFormatArg::Opus),
        bitrate: Some(32),
        sample_rate: None,
        channels: None,
        effort: AudioEffortArg::Balanced,
        speech: true,
        normalize: true,
        strip_metadata: true,
        prefer_smaller_output: true,
        backend: AudioBackendArg::Builtin,
    })
    .unwrap();
    assert_eq!(opus_res.backend, "builtin");
    assert_eq!(opus_res.format, "Opus");
    assert!(opus_res.optimized_size < opus_res.original_size);
    assert_eq!(opus_res.channels, Some(1));

    let opus_info = inspect_audio_dual_layer(&opus_path, false).unwrap();
    assert_eq!(opus_info.codec, "Opus");

    // Built-in WAV -> FLAC
    let flac_path = temp_dir.path().join("tone.flac");
    let flac_res = run_audio_compression(AudioCommandConfig {
        input: wav_path.clone(),
        output: Some(flac_path.clone()),
        in_place: false,
        format: Some(AudioFormatArg::Flac),
        bitrate: None,
        sample_rate: None,
        channels: None,
        effort: AudioEffortArg::Balanced,
        speech: false,
        normalize: false,
        strip_metadata: true,
        prefer_smaller_output: true,
        backend: AudioBackendArg::Builtin,
    })
    .unwrap();
    assert_eq!(flac_res.backend, "builtin");
    assert_eq!(flac_res.format, "FLAC");
    assert!(flac_res.optimized_size < flac_res.original_size);

    let flac_info = inspect_audio_dual_layer(&flac_path, false).unwrap();
    assert_eq!(flac_info.codec, "FLAC");

    // Built-in backend rejects MP3 clearly
    let mp3_err = run_audio_compression(AudioCommandConfig {
        input: wav_path,
        output: Some(temp_dir.path().join("tone.mp3")),
        in_place: false,
        format: Some(AudioFormatArg::Mp3),
        bitrate: None,
        sample_rate: None,
        channels: None,
        effort: AudioEffortArg::Balanced,
        speech: false,
        normalize: false,
        strip_metadata: true,
        prefer_smaller_output: true,
        backend: AudioBackendArg::Builtin,
    });
    assert!(mp3_err.is_err());
}

#[test]
fn ffmpeg_dual_layer_video_inspect_compression_and_mp3_audio() {
    use crate::args::{
        AudioBackendArg, AudioEffortArg, AudioFormatArg, HwAccelArg, VideoCodecArg, VideoFormatArg,
        VideoPresetArg,
    };
    use crate::media::{
        inspect_video_dual_layer, run_audio_compression, run_video_compression, AudioCommandConfig,
        VideoCommandConfig,
    };
    use lumis_video::FfmpegToolchain;

    let toolchain = FfmpegToolchain::detect();
    if !toolchain.available {
        return;
    }

    let temp_dir = TempDir::new().unwrap();
    let ffmpeg = toolchain.ffmpeg_binary().unwrap();

    // Synthesize a 1-second 320x240 MP4 with audio using ffmpeg.
    let mp4_path = temp_dir.path().join("sample.mp4");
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
    assert!(
        gen.status.success(),
        "failed to generate synthetic mp4: {}",
        String::from_utf8_lossy(&gen.stderr)
    );

    // Fast-path inspect (builtin MP4 container probe)
    let fast_info = inspect_video_dual_layer(&mp4_path, false).unwrap();
    assert_eq!(fast_info.media_type, "video");
    assert_eq!(fast_info.probe_backend, "builtin");
    assert!(fast_info.video.is_some());

    // Deep inspect (builtin + ffprobe)
    let deep_info = inspect_video_dual_layer(&mp4_path, true).unwrap();
    assert_eq!(deep_info.probe_backend, "builtin+ffprobe");
    let vtrack = deep_info.video.unwrap();
    assert_eq!(vtrack.width, Some(320));
    assert_eq!(vtrack.height, Some(240));
    assert!(vtrack.fps.is_some());

    // Video compression (MP4 web preset with auto HW acceleration + fallback)
    let out_mp4 = temp_dir.path().join("sample_web.mp4");
    let video_res = run_video_compression(VideoCommandConfig {
        input: mp4_path.clone(),
        output: Some(out_mp4.clone()),
        in_place: false,
        format: Some(VideoFormatArg::Mp4),
        preset: VideoPresetArg::Web,
        codec: VideoCodecArg::Auto,
        crf: None,
        max_height: Some(240),
        fps: None,
        audio_bitrate: None,
        mute: false,
        hw: HwAccelArg::Auto,
        strip_metadata: true,
        prefer_smaller_output: false,
    })
    .unwrap();
    assert_eq!(video_res.backend, "ffmpeg");
    assert_eq!(video_res.format, "MP4");
    assert!(out_mp4.is_file());
    assert!(video_res.optimized_size > 0);

    // Video-to-GIF palette-optimized export
    let out_gif = temp_dir.path().join("sample.gif");
    let gif_res = run_video_compression(VideoCommandConfig {
        input: mp4_path,
        output: Some(out_gif.clone()),
        in_place: false,
        format: Some(VideoFormatArg::Gif),
        preset: VideoPresetArg::Web,
        codec: VideoCodecArg::Auto,
        crf: None,
        max_height: Some(160),
        fps: Some(10.0),
        audio_bitrate: None,
        mute: false,
        hw: HwAccelArg::Off,
        strip_metadata: true,
        prefer_smaller_output: false,
    })
    .unwrap();
    assert_eq!(gif_res.format, "GIF");
    assert_eq!(gif_res.encoder, "gif(palettegen+paletteuse)");
    assert!(out_gif.is_file());
    assert!(gif_res.optimized_size > 0);

    // Audio MP3 via auto backend -> routes to ffmpeg
    let wav_path = temp_dir.path().join("tone.wav");
    write_synthetic_wav(&wav_path);
    let mp3_path = temp_dir.path().join("tone.mp3");
    let mp3_res = run_audio_compression(AudioCommandConfig {
        input: wav_path,
        output: Some(mp3_path.clone()),
        in_place: false,
        format: Some(AudioFormatArg::Mp3),
        bitrate: Some(128),
        sample_rate: None,
        channels: None,
        effort: AudioEffortArg::Balanced,
        speech: false,
        normalize: false,
        strip_metadata: true,
        prefer_smaller_output: true,
        backend: AudioBackendArg::Auto,
    })
    .unwrap();
    assert_eq!(mp3_res.backend, "ffmpeg");
    assert_eq!(mp3_res.format, "MP3");
    assert!(mp3_path.is_file());
    assert!(mp3_res.optimized_size < mp3_res.original_size);
    // Verify symmetric metadata backfill for ffmpeg audio backend
    assert_eq!(mp3_res.sample_rate, Some(48_000));
    assert_eq!(mp3_res.channels, Some(2));
    assert!(mp3_res.duration_seconds.unwrap_or(0.0) > 0.9);
}
