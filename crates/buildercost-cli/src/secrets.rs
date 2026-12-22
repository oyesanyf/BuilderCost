use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use buildercost_core::config::BLANK_SECRET_SETTING_FIELDS;

pub const DYNAMIC_SECRET_KEYWORDS: [&str; 4] = ["api_key", "secret", "token", "password"];

/// Strip Rust `//` and `/* ... */` comments while preserving string/raw-string literals.
fn strip_rust_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < bytes.len() {
        // Line comment
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment (supports nesting)
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            let mut depth = 1usize;
            i += 2;
            while i < bytes.len() && depth > 0 {
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    if bytes[i] == b'\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
            }
            continue;
        }
        // Raw string literal: r"..." or r#"..."#
        if bytes[i] == b'r' {
            let prev_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            if prev_ok {
                let mut j = i + 1;
                let mut hashes = 0usize;
                while j < bytes.len() && bytes[j] == b'#' {
                    hashes += 1;
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'"' {
                    out.push_str(&src[i..=j]);
                    j += 1;
                    while j < bytes.len() {
                        if bytes[j] == b'"' {
                            let mut match_hashes = 0usize;
                            while match_hashes < hashes
                                && j + 1 + match_hashes < bytes.len()
                                && bytes[j + 1 + match_hashes] == b'#'
                            {
                                match_hashes += 1;
                            }
                            if match_hashes == hashes {
                                out.push_str(&src[j..=j + hashes]);
                                j += 1 + hashes;
                                break;
                            }
                        }
                        let ch = src[j..].chars().next().unwrap();
                        out.push(ch);
                        j += ch.len_utf8();
                    }
                    i = j;
                    continue;
                }
            }
        }
        // Normal string literal
        if bytes[i] == b'"' {
            out.push('"');
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    let ch1 = src[i..].chars().next().unwrap();
                    out.push(ch1);
                    i += ch1.len_utf8();
                    if i < bytes.len() {
                        let ch2 = src[i..].chars().next().unwrap();
                        out.push(ch2);
                        i += ch2.len_utf8();
                    }
                    continue;
                }
                let ch = src[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
                if ch == '"' {
                    break;
                }
            }
            continue;
        }
        let ch = src[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn find_matching_brace(src: &str, open_brace_idx: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut depth = 0usize;
    let mut i = open_brace_idx;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'{' {
            depth += 1;
        } else if bytes[i] == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn parse_struct_fields(clean_src: &str) -> Result<Vec<String>> {
    let marker = "struct Settings";
    let pos = clean_src
        .find(marker)
        .ok_or_else(|| anyhow::anyhow!("Could not locate `struct Settings` in config.rs"))?;
    let brace_rel = clean_src[pos..]
        .find('{')
        .ok_or_else(|| anyhow::anyhow!("Malformed `struct Settings` body in config.rs"))?;
    let open = pos + brace_rel;
    let close = find_matching_brace(clean_src, open)
        .ok_or_else(|| anyhow::anyhow!("Unclosed `struct Settings` body in config.rs"))?;
    let body = &clean_src[open + 1..close];

    let mut fields = Vec::new();
    for raw_line in body.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("pub ") {
            line = rest.trim();
        } else if let Some(rest) = line.strip_prefix("pub(") {
            if let Some(end_paren) = rest.find(')') {
                line = rest[end_paren + 1..].trim();
            }
        }
        if let Some((name, _ty)) = line.split_once(':') {
            let ident = name.trim();
            if !ident.is_empty() && ident.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                fields.push(ident.to_string());
            }
        }
    }
    Ok(fields)
}

fn parse_default_initializers(clean_src: &str) -> Result<BTreeMap<String, String>> {
    let impl_pos = clean_src
        .find("impl Default for Settings")
        .ok_or_else(|| anyhow::anyhow!("Could not locate `impl Default for Settings` in config.rs"))?;
    let impl_open_rel = clean_src[impl_pos..]
        .find('{')
        .ok_or_else(|| anyhow::anyhow!("Malformed `impl Default for Settings` block"))?;
    let impl_open = impl_pos + impl_open_rel;
    let impl_close = find_matching_brace(clean_src, impl_open)
        .ok_or_else(|| anyhow::anyhow!("Unclosed `impl Default for Settings` block"))?;
    let impl_body = &clean_src[impl_open + 1..impl_close];

    // Step into `fn default(...) -> Self { ... }` first so we don't match `-> Self {`.
    let fn_body = if let Some(fn_pos) = impl_body.find("fn default") {
        let fn_open_rel = impl_body[fn_pos..]
            .find('{')
            .ok_or_else(|| anyhow::anyhow!("Malformed `fn default` in `impl Default for Settings`"))?;
        let fn_open = fn_pos + fn_open_rel;
        let fn_close = find_matching_brace(impl_body, fn_open)
            .ok_or_else(|| anyhow::anyhow!("Unclosed `fn default` in `impl Default for Settings`"))?;
        &impl_body[fn_open + 1..fn_close]
    } else {
        impl_body
    };

    // Find `Self {` or `Settings {` struct literal inside `fn default`
    let struct_lit_pos = fn_body
        .find("Self {")
        .or_else(|| fn_body.find("Self{"))
        .or_else(|| fn_body.find("Settings {"))
        .or_else(|| fn_body.find("Settings{"))
        .ok_or_else(|| anyhow::anyhow!("Could not locate `Self {{ ... }}` in `impl Default for Settings`"))?;
    let open_rel = fn_body[struct_lit_pos..].find('{').unwrap();
    let open = struct_lit_pos + open_rel;
    let close = find_matching_brace(fn_body, open)
        .ok_or_else(|| anyhow::anyhow!("Unclosed `Self {{ ... }}` in `impl Default for Settings`"))?;
    let lit_body = &fn_body[open + 1..close];

    let mut map = BTreeMap::new();
    // Split top-level comma-separated entries (respecting parens, brackets, braces, and string literals)
    let bytes = lit_body.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut paren = 0usize;
    let mut brace = 0usize;
    let mut bracket = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        match bytes[i] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b',' if paren == 0 && brace == 0 && bracket == 0 => {
                let entry = lit_body[start..i].trim();
                if !entry.is_empty() {
                    if let Some((k, v)) = entry.split_once(':') {
                        map.insert(k.trim().to_string(), v.trim().to_string());
                    } else if entry.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                        map.insert(entry.to_string(), entry.to_string());
                    }
                }
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let tail = lit_body[start..].trim();
    if !tail.is_empty() {
        if let Some((k, v)) = tail.split_once(':') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        } else if tail.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            map.insert(tail.to_string(), tail.to_string());
        }
    }

    Ok(map)
}

fn is_blank_rust_string_expr(expr: &str) -> bool {
    let compact: String = expr.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    matches!(
        compact.as_str(),
        "String::new()"
            | "\"\".to_string()"
            | "String::from(\"\")"
            | "\"\".into()"
            | "\"\".to_owned()"
            | "\"\""
    )
}

pub fn resolve_config_rs(repo_root: &Path, stage_dir: Option<&Path>) -> PathBuf {
    if let Some(sd) = stage_dir {
        let candidate = sd
            .join("crates")
            .join("buildercost-core")
            .join("src")
            .join("config.rs");
        if candidate.is_file() {
            return candidate;
        }
    }
    repo_root
        .join("crates")
        .join("buildercost-core")
        .join("src")
        .join("config.rs")
}

pub fn resolve_env_example(repo_root: &Path, stage_dir: Option<&Path>) -> PathBuf {
    if let Some(sd) = stage_dir {
        sd.join("backend").join(".env.example")
    } else {
        repo_root.join("backend").join(".env.example")
    }
}

/// Fail closed if any paid/optional AI or pricing API key default is non-blank or missing.
/// Verifies BOTH `crates/buildercost-core/src/config.rs` (`Settings` struct + `impl Default for Settings`)
/// AND `backend/.env.example`.
pub fn verify_blank_secret_defaults(repo_root: &Path, stage_dir: Option<&Path>) -> Result<Vec<String>> {
    let config_rs = resolve_config_rs(repo_root, stage_dir);
    if !config_rs.is_file() {
        bail!("Expected Rust config at {}", config_rs.display());
    }

    let raw_cfg = fs::read_to_string(&config_rs)
        .with_context(|| format!("Failed reading {}", config_rs.display()))?;
    let clean_cfg = strip_rust_comments(&raw_cfg);
    let struct_fields = parse_struct_fields(&clean_cfg)?;
    let struct_field_set: BTreeSet<String> = struct_fields.iter().cloned().collect();
    let default_inits = parse_default_initializers(&clean_cfg)?;

    let missing_struct: Vec<&str> = BLANK_SECRET_SETTING_FIELDS
        .iter()
        .copied()
        .filter(|f| !struct_field_set.contains(*f))
        .collect();
    if !missing_struct.is_empty() {
        bail!(
            "Expected blank secret field(s) missing from `struct Settings` in {}: {:?}",
            config_rs.display(),
            missing_struct
        );
    }

    let mut checked_fields: Vec<String> = BLANK_SECRET_SETTING_FIELDS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let mut sorted_struct = struct_fields;
    sorted_struct.sort();
    for field_name in sorted_struct {
        let low = field_name.to_ascii_lowercase();
        if !checked_fields.contains(&field_name)
            && DYNAMIC_SECRET_KEYWORDS.iter().any(|kw| low.contains(kw))
        {
            checked_fields.push(field_name);
        }
    }

    let mut non_blank_or_missing = Vec::new();
    for field in &checked_fields {
        match default_inits.get(field) {
            Some(expr) if is_blank_rust_string_expr(expr) => {}
            Some(expr) => non_blank_or_missing.push(format!("{field}={expr}")),
            None => non_blank_or_missing.push(format!("{field}=<missing_in_default>")),
        }
    }
    if !non_blank_or_missing.is_empty() {
        bail!(
            "Refusing to package non-blank secret default(s) in {}: {:?}",
            config_rs.display(),
            non_blank_or_missing
        );
    }

    let env_example = resolve_env_example(repo_root, stage_dir);
    if !env_example.is_file() {
        bail!("Expected .env.example at {}", env_example.display());
    }
    let env_raw = fs::read_to_string(&env_example)
        .with_context(|| format!("Failed reading {}", env_example.display()))?;

    let env_upper_keys: BTreeSet<String> = checked_fields
        .iter()
        .map(|f| f.to_ascii_uppercase())
        .collect();
    let mut seen_keys: BTreeSet<String> = BTreeSet::new();
    let mut bad_env_keys: Vec<String> = Vec::new();

    for raw_line in env_raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k_up = k.trim().to_ascii_uppercase();
        let is_secret_key = env_upper_keys.contains(&k_up)
            || DYNAMIC_SECRET_KEYWORDS
                .iter()
                .any(|kw| k_up.contains(&kw.to_ascii_uppercase()));
        if is_secret_key {
            seen_keys.insert(k_up.clone());
            if !v.trim().is_empty() {
                bad_env_keys.push(k_up);
            }
        }
    }

    if !bad_env_keys.is_empty() {
        bail!(
            "Non-blank secret value(s) in {}: {:?}",
            env_example.display(),
            bad_env_keys
        );
    }
    let missing_env_keys: Vec<String> = env_upper_keys
        .difference(&seen_keys)
        .cloned()
        .collect();
    if !missing_env_keys.is_empty() {
        bail!(
            "Missing expected blank key entries in {}: {:?}",
            env_example.display(),
            missing_env_keys
        );
    }

    Ok(checked_fields)
}
