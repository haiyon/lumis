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
        prefer_smaller_output: true,
        no_prefer_smaller_output: false,
        max_dimension: Some(2560),
        effort: EffortArg::Balanced,
        strip_metadata: false,
        no_strip_metadata: false,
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
