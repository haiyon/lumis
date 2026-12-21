use std::fs;
use std::path::Path;

use crate::api::{LumisError, SvgOptimizationResult};
use crate::formats::read_bounded_input_bytes;
use crate::output::{copy_original_to_output, write_staged_bytes, StagedOutput};

const DEFAULT_PRECISION: u8 = 2;
const MAX_PRECISION: u8 = 6;

pub(crate) fn optimize_svg_file(
    input_path: String,
    output_path: String,
    precision: Option<u8>,
    prefer_smaller_output: bool,
) -> Result<SvgOptimizationResult, LumisError> {
    let input = Path::new(&input_path);
    let output = Path::new(&output_path);

    let input_bytes = read_bounded_input_bytes(input)?;
    let original_size = input_bytes.len() as u64;

    let raw_svg = std::str::from_utf8(&input_bytes).map_err(|_| {
        LumisError::InvalidInput(format!("SVG input is not valid UTF-8: {}", input.display()))
    })?;

    let digits = precision.unwrap_or(DEFAULT_PRECISION).min(MAX_PRECISION);
    let optimized_svg = optimize_svg_str(raw_svg, digits)?;
    let optimized_bytes = optimized_svg.as_bytes();

    let staged = StagedOutput::reserve(output)?;
    let skipped_because_larger =
        prefer_smaller_output && (optimized_bytes.len() as u64) >= original_size;

    if skipped_because_larger {
        staged.discard()?;
        copy_original_to_output(input, output)?;
    } else {
        write_staged_bytes(staged.path(), optimized_bytes)?;
        staged.commit_to(output)?;
    }

    let optimized_size = if skipped_because_larger {
        original_size
    } else {
        fs::metadata(output)?.len()
    };

    let savings_bytes = original_size as i64 - optimized_size as i64;
    let savings_percent = if original_size > 0 {
        savings_bytes as f64 / original_size as f64 * 100.0
    } else {
        0.0
    };

    Ok(SvgOptimizationResult {
        input_path,
        output_path,
        original_size,
        optimized_size,
        savings_bytes,
        savings_percent,
        skipped_because_larger,
    })
}

pub(crate) fn optimize_svg_str(input: &str, precision: u8) -> Result<String, LumisError> {
    let trimmed = input.trim_start_matches('\u{feff}').trim();
    if !contains_svg_root(trimmed) {
        return Err(LumisError::InvalidInput(
            "input does not contain an <svg> root element".to_string(),
        ));
    }

    let precision = precision.min(MAX_PRECISION);
    let mut output = String::with_capacity(trimmed.len());
    let mut rest = trimmed;
    let mut preserve_text_depth: usize = 0;

    while !rest.is_empty() {
        if rest.starts_with("<![CDATA[") {
            if let Some(end) = rest.find("]]>") {
                let end_idx = end + 3;
                output.push_str(&rest[..end_idx]);
                rest = &rest[end_idx..];
                continue;
            }
            output.push_str(rest);
            break;
        }

        if rest.starts_with("<!--") {
            if let Some(end) = rest.find("-->") {
                rest = &rest[end + 3..];
                continue;
            }
            break;
        }

        if rest.starts_with("<?") {
            if let Some(end) = rest.find("?>") {
                rest = &rest[end + 2..];
                continue;
            }
            break;
        }

        if starts_with_ignore_ascii_case(rest, "<!DOCTYPE") {
            if let Some(end) = find_doctype_end(rest) {
                rest = &rest[end..];
                continue;
            }
            break;
        }

        if rest.starts_with('<') {
            let Some(tag_end) = find_tag_end(rest) else {
                output.push_str(rest);
                break;
            };
            let raw_tag = &rest[..=tag_end];
            rest = &rest[tag_end + 1..];

            if let Some(stripped_block_end) = should_strip_block_element(raw_tag) {
                if !raw_tag.ends_with("/>") {
                    if let Some(close_idx) = find_closing_tag_end(rest, stripped_block_end) {
                        rest = &rest[close_idx..];
                    }
                }
                continue;
            }

            if is_editor_self_closing_element(raw_tag) {
                continue;
            }

            if let Some(raw_block_tag) = raw_preserved_block_tag(raw_tag) {
                output.push_str(&minify_tag(raw_tag, precision, false));
                if !raw_tag.ends_with("/>") {
                    if let Some(close_idx) = find_closing_tag_end(rest, raw_block_tag) {
                        let inner_and_close = &rest[..close_idx];
                        output.push_str(inner_and_close);
                        rest = &rest[close_idx..];
                    }
                }
                continue;
            }

            let tag_name = extract_tag_name(raw_tag);
            let is_closing = raw_tag.starts_with("</");
            let is_self_closing = raw_tag.ends_with("/>");

            if is_text_preserving_tag(&tag_name) {
                if is_closing {
                    preserve_text_depth = preserve_text_depth.saturating_sub(1);
                } else if !is_self_closing {
                    preserve_text_depth += 1;
                }
            }

            let in_text = preserve_text_depth > 0;
            output.push_str(&minify_tag(raw_tag, precision, in_text));
        } else {
            let next_tag = rest.find('<').unwrap_or(rest.len());
            let text_chunk = &rest[..next_tag];
            rest = &rest[next_tag..];

            if preserve_text_depth > 0 {
                output.push_str(text_chunk);
            } else if !text_chunk.trim().is_empty() {
                output.push_str(text_chunk.trim());
            }
        }
    }

    let cleaned = collapse_empty_containers(&output);
    Ok(cleaned)
}

fn contains_svg_root(input: &str) -> bool {
    let bytes = input.as_bytes();
    for window in bytes.windows(4) {
        if window.eq_ignore_ascii_case(b"<svg") {
            return true;
        }
    }
    false
}

fn starts_with_ignore_ascii_case(haystack: &str, prefix: &str) -> bool {
    haystack
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn find_doctype_end(s: &str) -> Option<usize> {
    let mut bracket_depth = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            '>' if bracket_depth == 0 => return Some(idx + 1),
            _ => {}
        }
    }
    None
}

fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (idx, ch) in s.char_indices() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(idx),
                _ => {}
            },
        }
    }
    None
}

fn extract_tag_name(raw_tag: &str) -> String {
    let trimmed = raw_tag
        .trim_start_matches("</")
        .trim_start_matches('<')
        .trim_end_matches("/>")
        .trim_end_matches('>');
    trimmed
        .split(|c: char| c.is_ascii_whitespace() || c == '/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn should_strip_block_element(raw_tag: &str) -> Option<&'static str> {
    if raw_tag.starts_with("</") {
        return None;
    }
    match extract_tag_name(raw_tag).as_str() {
        "metadata" => Some("metadata"),
        "i:pgf" => Some("i:pgf"),
        "sodipodi:namedview" => Some("sodipodi:namedview"),
        _ => None,
    }
}

fn is_editor_self_closing_element(raw_tag: &str) -> bool {
    if !raw_tag.ends_with("/>") {
        return false;
    }
    let name = extract_tag_name(raw_tag);
    name.starts_with("sodipodi:")
        || name.starts_with("inkscape:")
        || name.starts_with("sketch:")
        || name.starts_with("illustrator:")
}

fn raw_preserved_block_tag(raw_tag: &str) -> Option<&'static str> {
    if raw_tag.starts_with("</") {
        return None;
    }
    match extract_tag_name(raw_tag).as_str() {
        "script" => Some("script"),
        "style" => Some("style"),
        _ => None,
    }
}

fn is_text_preserving_tag(name: &str) -> bool {
    matches!(
        name,
        "text" | "tspan" | "textpath" | "pre" | "title" | "desc"
    )
}

fn find_closing_tag_end(rest: &str, tag_name: &str) -> Option<usize> {
    let needle = format!("</{tag_name}");
    let lower = rest.to_ascii_lowercase();
    let start = lower.find(&needle)?;
    let after_name = &rest[start + needle.len()..];
    let rel_end = after_name.find('>')?;
    Some(start + needle.len() + rel_end + 1)
}

fn minify_tag(raw_tag: &str, precision: u8, in_text: bool) -> String {
    if raw_tag.starts_with("</") {
        let name = raw_tag
            .trim_start_matches("</")
            .trim_end_matches('>')
            .trim();
        return format!("</{name}>");
    }

    let is_self_closing = raw_tag.ends_with("/>");
    let inner = raw_tag
        .trim_start_matches('<')
        .trim_end_matches("/>")
        .trim_end_matches('>')
        .trim();

    let name_end = inner
        .find(|c: char| c.is_ascii_whitespace())
        .unwrap_or(inner.len());
    let tag_name = &inner[..name_end];
    let attr_str = inner[name_end..].trim();

    let mut out = String::with_capacity(raw_tag.len());
    out.push('<');
    out.push_str(tag_name);

    for (name, value, quote) in parse_attributes(attr_str) {
        if should_drop_attribute(name, value, in_text) {
            continue;
        }
        let optimized_val = optimize_attribute_value(name, value, precision);
        out.push(' ');
        out.push_str(name);
        out.push('=');
        out.push(quote);
        out.push_str(&optimized_val);
        out.push(quote);
    }

    if is_self_closing {
        out.push_str("/>");
    } else {
        out.push('>');
    }
    out
}

fn parse_attributes(mut s: &str) -> Vec<(&str, &str, char)> {
    let mut attrs = Vec::new();
    while !s.is_empty() {
        s = s.trim_start();
        if s.is_empty() {
            break;
        }
        let Some(eq_idx) = s.find('=') else {
            break;
        };
        let name = s[..eq_idx].trim();
        s = s[eq_idx + 1..].trim_start();

        let mut chars = s.chars();
        let Some(quote) = chars.next().filter(|&c| c == '"' || c == '\'') else {
            break;
        };
        let rest = &s[quote.len_utf8()..];
        let Some(close_idx) = rest.find(quote) else {
            break;
        };
        let value = &rest[..close_idx];
        s = &rest[close_idx + quote.len_utf8()..];
        attrs.push((name, value, quote));
    }
    attrs
}

fn should_drop_attribute(name: &str, value: &str, in_text: bool) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("inkscape:")
        || lower.starts_with("sodipodi:")
        || lower.starts_with("sketch:")
        || lower.starts_with("serif:")
        || lower.starts_with("xmlns:inkscape")
        || lower.starts_with("xmlns:sodipodi")
        || lower.starts_with("xmlns:sketch")
        || lower.starts_with("xmlns:serif")
        || lower.starts_with("xmlns:dc")
        || lower.starts_with("xmlns:cc")
        || lower.starts_with("xmlns:rdf")
    {
        return true;
    }

    if lower == "data-name" {
        return true;
    }

    if !in_text && lower == "xml:space" && value.eq_ignore_ascii_case("preserve") {
        return true;
    }

    false
}

fn optimize_attribute_value(name: &str, value: &str, precision: u8) -> String {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "fill" | "stroke" | "stop-color" | "color" => shorten_hex_color(value.trim()),
        "d" | "points" | "viewbox" => round_numeric_tokens(value, precision),
        "x" | "y" | "width" | "height" | "cx" | "cy" | "r" | "rx" | "ry" | "x1" | "y1" | "x2"
        | "y2" | "stroke-width" | "opacity" | "fill-opacity" | "stroke-opacity" => {
            round_single_number_with_unit(value.trim(), precision)
        }
        _ => value.to_string(),
    }
}

fn shorten_hex_color(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit()) {
        let lower = [
            bytes[1].to_ascii_lowercase(),
            bytes[2].to_ascii_lowercase(),
            bytes[3].to_ascii_lowercase(),
            bytes[4].to_ascii_lowercase(),
            bytes[5].to_ascii_lowercase(),
            bytes[6].to_ascii_lowercase(),
        ];
        if lower[0] == lower[1] && lower[2] == lower[3] && lower[4] == lower[5] {
            let short = [b'#', lower[0], lower[2], lower[4]];
            return std::str::from_utf8(&short).unwrap_or(value).to_string();
        }
        let full = [
            b'#', lower[0], lower[1], lower[2], lower[3], lower[4], lower[5],
        ];
        return std::str::from_utf8(&full).unwrap_or(value).to_string();
    }
    value.to_string()
}

fn round_single_number_with_unit(value: &str, precision: u8) -> String {
    let bytes = value.as_bytes();
    let mut num_end = 0;
    if num_end < bytes.len() && (bytes[num_end] == b'+' || bytes[num_end] == b'-') {
        num_end += 1;
    }
    let mut saw_digit = false;
    let mut saw_dot = false;
    while num_end < bytes.len() {
        let b = bytes[num_end];
        if b.is_ascii_digit() {
            saw_digit = true;
            num_end += 1;
        } else if b == b'.' && !saw_dot {
            saw_dot = true;
            num_end += 1;
        } else {
            break;
        }
    }

    if !saw_digit || !saw_dot {
        return value.to_string();
    }

    let num_part = &value[..num_end];
    let unit_part = &value[num_end..];
    if let Ok(parsed) = num_part.parse::<f64>() {
        format!("{}{}", format_rounded(parsed, precision), unit_part)
    } else {
        value.to_string()
    }
}

fn round_numeric_tokens(value: &str, precision: u8) -> String {
    let bytes = value.as_bytes();
    let mut out = String::with_capacity(value.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if !out.is_empty() && !out.ends_with(' ') && i < bytes.len() {
                out.push(' ');
            }
            continue;
        }

        let is_num_start = bytes[i].is_ascii_digit()
            || (bytes[i] == b'.' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit())
            || ((bytes[i] == b'-' || bytes[i] == b'+')
                && i + 1 < bytes.len()
                && (bytes[i + 1].is_ascii_digit() || bytes[i + 1] == b'.'));

        if is_num_start {
            let start = i;
            if bytes[i] == b'-' || bytes[i] == b'+' {
                i += 1;
            }
            let mut saw_dot = false;
            while i < bytes.len() {
                if bytes[i].is_ascii_digit() {
                    i += 1;
                } else if bytes[i] == b'.' && !saw_dot {
                    saw_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            // Do not split scientific notation (e.g. 1e-5); preserve verbatim
            if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
                i += 1;
                if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
                    i += 1;
                }
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                out.push_str(&value[start..i]);
                continue;
            }

            let token = &value[start..i];
            if saw_dot {
                if let Ok(parsed) = token.parse::<f64>() {
                    out.push_str(&format_rounded(parsed, precision));
                    continue;
                }
            }
            out.push_str(token);
        } else {
            let Some(ch) = value[i..].chars().next() else {
                break;
            };
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    out.trim().to_string()
}

fn format_rounded(value: f64, precision: u8) -> String {
    let factor = 10_f64.powi(i32::from(precision));
    let mut rounded = (value * factor).round() / factor;
    if rounded == 0.0 {
        rounded = 0.0;
    }
    let mut formatted = format!("{rounded:.*}", usize::from(precision));
    if formatted.contains('.') {
        while formatted.ends_with('0') {
            formatted.pop();
        }
        if formatted.ends_with('.') {
            formatted.pop();
        }
    }
    if formatted == "-0" {
        "0".to_string()
    } else {
        formatted
    }
}

fn collapse_empty_containers(input: &str) -> String {
    if !input.contains("<g></g>")
        && !input.contains("<defs></defs>")
        && !input.contains("<g/>")
        && !input.contains("<defs/>")
    {
        return input.to_string();
    }
    let mut current = input.to_string();
    loop {
        let next = current
            .replace("<g></g>", "")
            .replace("<defs></defs>", "")
            .replace("<g/>", "")
            .replace("<defs/>", "");
        if next.len() == current.len() {
            return next;
        }
        current = next;
    }
}
