use std::fs;

use tempfile::TempDir;

use crate::api::{GlosoError, Optimizer};

#[test]
fn test_optimize_svg_cleans_metadata_colors_and_precision() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("icon.svg");
    let output = temp_dir.path().join("icon.min.svg");

    let raw_svg = r##"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">
<!-- Exported by Editor -->
<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" viewBox="0.0000 0.0000 24.0000 24.0000" inkscape:version="1.3">
  <metadata><rdf:RDF>editor junk</rdf:RDF></metadata>
  <style>.a { fill: #ff0000; }</style>
  <g></g>
  <path d="M 1.23456 2.5000 L 10.0000 20.9999 Z" fill="#AABBCC" stroke="#FFFFFF" data-name="layer-1" />
  <text x="4.000" y="12.500">  Keep  Spaces  </text>
</svg>"##;

    fs::write(&input, raw_svg).unwrap();

    let result = Optimizer::new()
        .optimize_svg(
            input.display().to_string(),
            output.display().to_string(),
            Some(2),
            true,
        )
        .unwrap();

    assert!(result.savings_bytes > 0);
    assert!(!result.skipped_because_larger);

    let optimized = fs::read_to_string(&output).unwrap();
    assert!(!optimized.contains("<?xml"));
    assert!(!optimized.contains("<!DOCTYPE"));
    assert!(!optimized.contains("Exported by Editor"));
    assert!(!optimized.contains("<metadata>"));
    assert!(!optimized.contains("inkscape:"));
    assert!(!optimized.contains("data-name"));
    assert!(!optimized.contains("<g></g>"));
    assert!(optimized.contains("fill=\"#abc\""));
    assert!(optimized.contains("stroke=\"#fff\""));
    assert!(optimized.contains("1.23"));
    assert!(optimized.contains("2.5"));
    assert!(optimized.contains("<style>.a { fill: #ff0000; }</style>"));
    assert!(optimized.contains("  Keep  Spaces  "));
}

#[test]
fn test_optimize_svg_rejects_non_svg_input() {
    let temp_dir = TempDir::new().unwrap();
    let input = temp_dir.path().join("bad.svg");
    let output = temp_dir.path().join("bad.min.svg");
    fs::write(&input, "<html><body>not an svg</body></html>").unwrap();

    let error = Optimizer::new()
        .optimize_svg(
            input.display().to_string(),
            output.display().to_string(),
            None,
            true,
        )
        .unwrap_err();

    assert!(matches!(error, GlosoError::InvalidInput(_)));
}
