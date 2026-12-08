use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

const VALID_CAPABILITIES: [&str; 4] = ["ocr", "translation", "upload", "textAction"];
const VALID_FIELD_KINDS: [&str; 7] = [
    "text",
    "url",
    "secret",
    "multiline",
    "menu",
    "boolean",
    "number",
];
const MAX_SCRIPT_BYTES: u64 = 512 * 1024;

#[derive(Serialize, Debug)]
pub(crate) struct ExtensionValidationItem {
    pub(crate) path: String,
    pub(crate) valid: bool,
    pub(crate) identifier: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) errors: Vec<String>,
}

#[derive(Serialize, Debug)]
pub(crate) struct ExtensionValidationReport {
    pub(crate) checked: usize,
    pub(crate) passed: usize,
    pub(crate) failed: usize,
    pub(crate) items: Vec<ExtensionValidationItem>,
}

pub(crate) fn init_extension(
    name: &str,
    dir: Option<&Path>,
    capability: &str,
    identifier: Option<&str>,
) -> Result<PathBuf> {
    let slug = sanitize_slug(name);
    if slug.is_empty() {
        bail!("extension name must contain at least one alphanumeric character");
    }

    if !VALID_CAPABILITIES.contains(&capability) {
        bail!(
            "invalid extension capability '{capability}'; expected one of: {}",
            VALID_CAPABILITIES.join(", ")
        );
    }

    let target_dir = dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(&slug));

    if target_dir.join("package.json").exists() {
        bail!(
            "extension already exists at {}",
            target_dir.join("package.json").display()
        );
    }

    let resolved_id = identifier
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| format!("local.gloso.{slug}"));

    if !is_valid_identifier(&resolved_id) {
        bail!("invalid identifier '{resolved_id}': must match ^[A-Za-z][A-Za-z0-9._-]{{0,127}}$");
    }

    fs::create_dir_all(&target_dir)
        .with_context(|| format!("failed to create directory {}", target_dir.display()))?;

    let display_name = name.trim();
    let provider_key = provider_array_key(capability);
    let manifest = json!({
        "$schema": "../../docs/extension-package.schema.json",
        "name": slug,
        "displayName": display_name,
        "version": "1.0.0",
        "description": format!("Custom Gloso {capability} extension."),
        "main": "main.js",
        "gloso": {
            "schemaVersion": 2,
            "identifier": resolved_id,
            "runtime": "javascript",
            "capabilities": [capability],
            provider_key: [
                {
                    "id": slug,
                    "name": display_name,
                    "summary": format!("Sandboxed JavaScript {capability} provider."),
                    "systemImage": "puzzlepiece.extension",
                    "configurationFields": [
                        {
                            "id": "api_key",
                            "title": "API Key",
                            "placeholder": "Optional credential stored in Keychain",
                            "kind": "secret",
                            "required": false
                        }
                    ]
                }
            ]
        }
    });

    let manifest_text = serde_json::to_string_pretty(&manifest)?;
    fs::write(
        target_dir.join("package.json"),
        format!("{manifest_text}\n"),
    )
    .context("failed to write package.json")?;

    let entry_body = match capability {
        "translation" => {
            "function translate(query, completion) {\n  completion({ result: { from: query.from || 'en', to: query.to || 'zh-Hans', toParagraphs: [query.text] } });\n}\n"
        }
        "ocr" => {
            "function ocr(query, completion) {\n  completion({ result: { texts: [{ text: '' }], from: 'en' } });\n}\n"
        }
        "upload" => {
            "function upload(query, completion) {\n  completion({ error: { message: 'Configure upload endpoint in main.js' } });\n}\n"
        }
        "textAction" => {
            "function performTextAction(query, completion) {\n  completion({ result: { outputText: query.text.trim(), summary: 'Trimmed text' } });\n}\n"
        }
        _ => "",
    };

    let script = format!(
        "// Sandboxed JavaScriptCore extension for Gloso.\n\
         // Globals available: $info, $option, $http, $crypto, $data, $log\n\n\
         function supportLanguages() {{\n\
           return ['en', 'zh-Hans', 'ja', 'ko'];\n\
         }}\n\n\
         {entry_body}"
    );
    fs::write(target_dir.join("main.js"), script).context("failed to write main.js")?;

    let readme = format!(
        "# {display_name}\n\nCustom Gloso `{capability}` extension packaged with standard `package.json`.\n"
    );
    fs::write(target_dir.join("README.md"), readme).context("failed to write README.md")?;

    Ok(target_dir)
}

pub(crate) fn validate_extensions(path: &Path) -> Result<ExtensionValidationReport> {
    if !path.exists() {
        bail!("path does not exist: {}", path.display());
    }

    let manifests = collect_manifest_paths(path)?;
    if manifests.is_empty() {
        bail!("no package.json manifests found under {}", path.display());
    }

    let items: Vec<ExtensionValidationItem> = manifests
        .iter()
        .map(|manifest_path| validate_single_manifest(manifest_path))
        .collect();

    let checked = items.len();
    let passed = items.iter().filter(|item| item.valid).count();
    let failed = checked - passed;

    Ok(ExtensionValidationReport {
        checked,
        passed,
        failed,
        items,
    })
}

fn collect_manifest_paths(path: &Path) -> Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }

    let direct = path.join("package.json");
    if direct.is_file() {
        return Ok(vec![direct]);
    }

    let mut manifests = Vec::new();
    for entry in fs::read_dir(path)
        .with_context(|| format!("failed to read directory {}", path.display()))?
    {
        let entry = entry?;
        let candidate = entry.path().join("package.json");
        if candidate.is_file() {
            manifests.push(candidate);
        }
    }
    manifests.sort();
    Ok(manifests)
}

fn validate_single_manifest(manifest_path: &Path) -> ExtensionValidationItem {
    let path_str = manifest_path.display().to_string();
    let content = match fs::read_to_string(manifest_path) {
        Ok(text) => text,
        Err(error) => {
            return ExtensionValidationItem {
                path: path_str,
                valid: false,
                identifier: None,
                version: None,
                errors: vec![format!("failed to read file: {error}")],
            };
        }
    };

    let parsed: Value = match serde_json::from_str(&content) {
        Ok(value) => value,
        Err(error) => {
            return ExtensionValidationItem {
                path: path_str,
                valid: false,
                identifier: None,
                version: None,
                errors: vec![format!("invalid JSON: {error}")],
            };
        }
    };

    let mut errors = Vec::new();
    for field in ["name", "displayName", "version"] {
        let valid = parsed
            .get(field)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if !valid {
            errors.push(format!("missing or empty top-level field '{field}'"));
        }
    }

    let version = parsed
        .get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    if let Some(v) = version.as_deref() {
        if !is_basic_semver(v) {
            errors.push(format!(
                "version '{v}' is not valid semver (major.minor[.patch])"
            ));
        }
    }

    let Some(gloso) = parsed.get("gloso").and_then(Value::as_object) else {
        errors.push("missing required 'gloso' object in package.json".to_string());
        return ExtensionValidationItem {
            path: path_str,
            valid: false,
            identifier: None,
            version,
            errors,
        };
    };

    let identifier = gloso
        .get("identifier")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    match identifier.as_deref() {
        Some(id) if is_valid_identifier(id) => {}
        _ => errors.push("gloso.identifier must match ^[A-Za-z][A-Za-z0-9._-]{0,127}$".to_string()),
    }

    let schema_version = gloso.get("schemaVersion").and_then(Value::as_u64);
    if !matches!(schema_version, Some(1 | 2)) {
        errors.push("gloso.schemaVersion must be 1 or 2".to_string());
    }

    let runtime = gloso.get("runtime").and_then(Value::as_str);
    let main_entry = parsed
        .get("main")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let is_js = runtime == Some("javascript") || (runtime.is_none() && main_entry.is_some());
    if let Some(rt) = runtime {
        if rt != "declarative" && rt != "javascript" {
            errors.push("gloso.runtime must be 'declarative' or 'javascript'".to_string());
        }
    }

    if is_js {
        if schema_version != Some(2) {
            errors.push("JavaScript extensions require gloso.schemaVersion = 2".to_string());
        }
        let entry_name = main_entry.unwrap_or("main.js");
        if let Some(pkg_dir) = manifest_path.parent() {
            let entry_path = pkg_dir.join(entry_name);
            if entry_name.contains("..")
                || entry_path.is_absolute() && !entry_path.starts_with(pkg_dir)
            {
                errors.push(format!(
                    "entry script '{entry_name}' escapes package directory"
                ));
            } else if !entry_path.is_file() {
                errors.push(format!("missing entry script '{entry_name}'"));
            } else if let Ok(meta) = fs::symlink_metadata(&entry_path) {
                if meta.file_type().is_symlink() {
                    errors.push(format!("entry script '{entry_name}' must not be a symlink"));
                } else if meta.len() > MAX_SCRIPT_BYTES {
                    errors.push(format!(
                        "entry script '{entry_name}' exceeds {MAX_SCRIPT_BYTES} bytes"
                    ));
                }
            }
        }
    }

    let capabilities = gloso
        .get("capabilities")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if capabilities.is_empty() {
        errors.push("gloso.capabilities must be a non-empty array".to_string());
    }

    let mut seen_providers = HashSet::new();
    let mut total_providers = 0usize;
    for cap_val in &capabilities {
        let Some(cap) = cap_val.as_str() else {
            errors.push("gloso.capabilities entries must be strings".to_string());
            continue;
        };
        if !VALID_CAPABILITIES.contains(&cap) {
            errors.push(format!("unsupported capability '{cap}'"));
            continue;
        }
        let key = provider_array_key(cap);
        let Some(providers) = gloso.get(key).and_then(Value::as_array) else {
            errors.push(format!(
                "capability '{cap}' declared without non-empty '{key}'"
            ));
            continue;
        };
        if providers.is_empty() {
            errors.push(format!(
                "capability '{cap}' declared without non-empty '{key}'"
            ));
            continue;
        }
        for provider in providers {
            total_providers += 1;
            let Some(provider_obj) = provider.as_object() else {
                errors.push(format!("invalid provider entry in '{key}'"));
                continue;
            };
            let pid = provider_obj.get("id").and_then(Value::as_str).unwrap_or("");
            if !is_valid_identifier(pid) {
                errors.push(format!("invalid provider id '{pid}' in '{key}'"));
            } else if !seen_providers.insert(pid.to_string()) {
                errors.push(format!("duplicate provider id '{pid}'"));
            }
            if !provider_obj
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
            {
                errors.push(format!("provider '{pid}' is missing a name"));
            }
            if let Some(fields) = provider_obj
                .get("configurationFields")
                .and_then(Value::as_array)
            {
                let mut seen_fields = HashSet::new();
                for field in fields {
                    let Some(fobj) = field.as_object() else {
                        errors.push(format!("provider '{pid}' has invalid configurationField"));
                        continue;
                    };
                    let fid = fobj.get("id").and_then(Value::as_str).unwrap_or("");
                    let fkind = fobj.get("kind").and_then(Value::as_str).unwrap_or("");
                    if !is_valid_identifier(fid) {
                        errors.push(format!("provider '{pid}' has invalid field id '{fid}'"));
                    } else if !seen_fields.insert(fid.to_string()) {
                        errors.push(format!("provider '{pid}' has duplicate field id '{fid}'"));
                    }
                    if !VALID_FIELD_KINDS.contains(&fkind) {
                        errors.push(format!(
                            "provider '{pid}' field '{fid}' has invalid kind '{fkind}'"
                        ));
                    }
                    if fkind == "menu"
                        && !fobj
                            .get("options")
                            .and_then(Value::as_array)
                            .is_some_and(|opts| !opts.is_empty())
                    {
                        errors.push(format!(
                            "provider '{pid}' menu field '{fid}' must define options"
                        ));
                    }
                }
            }
            if !is_js
                && (!provider_obj.get("request").is_some_and(Value::is_object)
                    || !provider_obj.get("response").is_some_and(Value::is_object))
            {
                errors.push(format!(
                    "declarative provider '{pid}' must define 'request' and 'response'"
                ));
            }
        }
    }

    if total_providers == 0 {
        errors.push("extension must declare at least one provider".to_string());
    }

    ExtensionValidationItem {
        path: path_str,
        valid: errors.is_empty(),
        identifier,
        version,
        errors,
    }
}

fn provider_array_key(capability: &str) -> &'static str {
    match capability {
        "ocr" => "ocrProviders",
        "translation" => "translationProviders",
        "upload" => "uploadProviders",
        "textAction" => "textActionProviders",
        _ => "providers",
    }
}

fn is_valid_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    bytes[0].is_ascii_alphabetic()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn sanitize_slug(name: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    slug.trim_end_matches('-').to_string()
}

fn is_basic_semver(value: &str) -> bool {
    let core = value.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    (2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}
