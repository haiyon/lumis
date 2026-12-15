use std::path::{Path, PathBuf};

use clap::Parser;
use tempfile::TempDir;

use crate::batch::{
    batch_target_path, collect_batch_entries_from_directory, collect_batch_entries_from_pattern,
    disambiguate_batch_entries, expand_brace_patterns, resolved_batch_output_format,
    validate_batch_directory_boundaries, BatchEntry,
};
use crate::dedupe::scan_duplicates;
use crate::ext::{init_extension, validate_extensions};
use crate::{
    build_compression_options, Cli, Command, CompressionOptionArgs, EffortArg, ExtCommand,
    FormatArg,
};
use lumis_image::ImageFormat;

#[test]
fn build_compression_options_keeps_metadata_switches_distinct() {
    let options = build_compression_options(CompressionOptionArgs {
        quality: 82,
        format: Some(FormatArg::Webp),
        prefer_smaller_output: true,
        max_dimension: Some(2560),
        effort: EffortArg::Balanced,
        strip_metadata: false,
        strip_exif: true,
        strip_gps: true,
        preserve_icc: true,
        compute_metrics: false,
        lossy_png: true,
    });

    assert_eq!(options.format, Some(ImageFormat::WebP));
    assert!(!options.strip_metadata);
    assert!(options.strip_exif);
    assert!(options.strip_gps);
    assert!(options.preserve_icc);
    assert!(!options.compute_metrics);
    assert!(options.lossy_png);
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
    std::fs::write(nested_dir.join("ignored.txt"), b"txt").unwrap();

    let entries = collect_batch_entries_from_directory(temp_dir.path()).unwrap();

    assert_eq!(entries.len(), 2);
    assert!(entries
        .iter()
        .any(|entry| entry.input_path.ends_with("one.png")));
    assert!(entries
        .iter()
        .any(|entry| entry.input_path.ends_with("two.avif")));
    assert!(entries
        .iter()
        .any(|entry| entry.output_stem == Path::new("one")));
    assert!(entries
        .iter()
        .any(|entry| entry.output_stem == Path::new("nested/two")));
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
fn batch_target_path_preserves_relative_output_stem() {
    let output_stem = PathBuf::from("nested").join("two");

    assert_eq!(
        batch_target_path(Path::new("out"), &output_stem, ImageFormat::WebP),
        PathBuf::from("out").join("nested").join("two.webp")
    );
}

#[test]
fn batch_target_path_preserves_dotted_stems() {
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
fn cli_supports_negation_and_json_flags() {
    let cli = Cli::try_parse_from([
        "lumis",
        "compress",
        "in.png",
        "--output",
        "out.webp",
        "--no-prefer-smaller-output",
        "--no-strip-metadata",
        "--lossy-png",
        "--json",
    ])
    .unwrap();

    match cli.command {
        Command::Compress {
            prefer_smaller_output,
            no_prefer_smaller_output,
            strip_metadata,
            no_strip_metadata,
            lossy_png,
            json,
            ..
        } => {
            assert!(!(prefer_smaller_output && !no_prefer_smaller_output));
            assert!(!(strip_metadata && !no_strip_metadata));
            assert!(lossy_png);
            assert!(json);
        }
        _ => panic!("expected Compress command"),
    }

    let cli_explicit_false = Cli::try_parse_from([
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
    ])
    .unwrap();

    match cli_explicit_false.command {
        Command::Batch {
            prefer_smaller_output,
            no_prefer_smaller_output,
            strip_metadata,
            no_strip_metadata,
            format,
            ..
        } => {
            assert!(!(prefer_smaller_output && !no_prefer_smaller_output));
            assert!(!(strip_metadata && !no_strip_metadata));
            assert!(matches!(format, Some(FormatArg::Gif)));
        }
        _ => panic!("expected Batch command"),
    }

    let cli_analyze = Cli::try_parse_from(["lumis", "analyze", "in.png", "--json"]).unwrap();
    assert!(matches!(
        cli_analyze.command,
        Command::Analyze { json: true, .. }
    ));
}

#[test]
fn cli_parses_svg_fingerprint_dedupe_and_ext_subcommands() {
    let svg_cli = Cli::try_parse_from([
        "lumis",
        "svg",
        "icon.svg",
        "-o",
        "icon.min.svg",
        "--precision",
        "3",
        "--json",
    ])
    .unwrap();
    assert!(matches!(
        svg_cli.command,
        Command::Svg {
            precision: Some(3),
            json: true,
            ..
        }
    ));

    let fp_cli = Cli::try_parse_from(["lumis", "fingerprint", "photo.png", "--json"]).unwrap();
    assert!(matches!(
        fp_cli.command,
        Command::Fingerprint { json: true, .. }
    ));

    let dedupe_cli = Cli::try_parse_from([
        "lumis",
        "dedupe",
        "assets",
        "--threshold",
        "8",
        "--exact-only",
        "--json",
    ])
    .unwrap();
    assert!(matches!(
        dedupe_cli.command,
        Command::Dedupe {
            threshold: 8,
            exact_only: true,
            json: true,
            ..
        }
    ));

    let ext_init = Cli::try_parse_from([
        "lumis",
        "ext",
        "init",
        "My Translator",
        "--capability",
        "translation",
    ])
    .unwrap();
    assert!(matches!(
        ext_init.command,
        Command::Ext {
            action: ExtCommand::Init { .. }
        }
    ));

    let ext_validate =
        Cli::try_parse_from(["lumis", "ext", "validate", "extensions", "--json"]).unwrap();
    assert!(matches!(
        ext_validate.command,
        Command::Ext {
            action: ExtCommand::Validate { json: true, .. }
        }
    ));

    let palette_cli =
        Cli::try_parse_from(["lumis", "palette", "hero.png", "--colors", "5", "--json"]).unwrap();
    assert!(matches!(
        palette_cli.command,
        Command::Palette {
            colors: 5,
            json: true,
            ..
        }
    ));

    let similar_cli = Cli::try_parse_from([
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
    .unwrap();
    assert!(matches!(
        similar_cli.command,
        Command::Similar {
            limit: 8,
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
fn ext_init_and_validate_round_trip() {
    let temp_dir = TempDir::new().unwrap();
    let ext_dir = temp_dir.path().join("my-translator");

    init_extension("My Translator", Some(&ext_dir), "translation", None).unwrap();
    let report = validate_extensions(&ext_dir).unwrap();
    assert_eq!(report.checked, 1);
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 0);

    let broken_dir = temp_dir.path().join("broken");
    std::fs::create_dir_all(&broken_dir).unwrap();
    std::fs::write(
        broken_dir.join("package.json"),
        r#"{"name": "broken", "version": "not-semver"}"#,
    )
    .unwrap();
    let broken_report = validate_extensions(&broken_dir).unwrap();
    assert_eq!(broken_report.failed, 1);
}

#[test]
fn ext_validate_supports_nested_multi_capability_extensions() {
    let temp_dir = TempDir::new().unwrap();
    for (name, capability) in [
        ("Alpha Translator", "translation"),
        ("Beta OCR", "ocr"),
        ("Gamma Uploader", "upload"),
        ("Delta Text Action", "textAction"),
    ] {
        let dir = temp_dir
            .path()
            .join(name.to_ascii_lowercase().replace(' ', "-"));
        init_extension(name, Some(&dir), capability, None).unwrap();
    }

    let report = validate_extensions(temp_dir.path()).unwrap();
    assert_eq!(report.checked, 4);
    assert_eq!(report.passed, 4);
    assert_eq!(report.failed, 0, "unexpected failures: {:?}", report.items);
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
fn write_output_atomically_cleans_up_temp_file_on_error() {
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
        std::fs::write(staged, b"final-bytes")?;
        Ok(())
    })
    .unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"final-bytes");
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
