use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use buildercost_core::process::command;
use reqwest::blocking::Client;
use reqwest::Method;
use serde_json::Value;

pub const DEFAULT_REPO: &str = "oyesanyf/BuilderCost";
pub const USER_AGENT_SHIP: &str = "BuilderCost-Solo-PR-Ship/1.0";
pub const USER_AGENT_RELEASE: &str = "BuilderCost-Release-Pipeline/1.0";
pub const USER_AGENT_GOVERNANCE: &str = "BuilderCost-Solo-Governance/1.0";

pub fn detect_repo_root() -> PathBuf {
    if let Ok(output) = command("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
    {
        if output.status.success() {
            let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !s.is_empty() {
                return PathBuf::from(s);
            }
        }
    }
    buildercost_core::config::detect_workspace_dir()
}

pub fn run_git(repo_root: &Path, args: &[&str], check: bool) -> Result<Output> {
    let output = command("git")
        .args(args)
        .current_dir(repo_root)
        .env("BUILDERCOST_SKIP_POST_COMMIT_HOOK", "1")
        .output()
        .with_context(|| format!("Failed executing git {:?}", args))?;
    if check && !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        bail!(
            "git {:?} failed (exit {:?}): {}{}",
            args,
            output.status.code(),
            stderr.trim(),
            if stderr.trim().is_empty() {
                stdout.trim()
            } else {
                ""
            }
        );
    }
    Ok(output)
}

pub fn verify_repo_boundary(repo_root: &Path, expected_repo: &str) -> Result<String> {
    let toplevel_out = run_git(repo_root, &["rev-parse", "--show-toplevel"], true)?;
    let toplevel_str = String::from_utf8_lossy(&toplevel_out.stdout).trim().to_string();
    let canonical_top = std::fs::canonicalize(&toplevel_str)
        .unwrap_or_else(|_| PathBuf::from(&toplevel_str));
    let canonical_root = std::fs::canonicalize(repo_root)
        .unwrap_or_else(|_| repo_root.to_path_buf());
    if canonical_top != canonical_root {
        bail!(
            "FAIL-CLOSED REPOSITORY BOUNDARY VIOLATION: git toplevel '{}' != '{}'",
            canonical_top.display(),
            canonical_root.display()
        );
    }

    let origin_out = run_git(repo_root, &["remote", "get-url", "origin"], true)?;
    let origin = String::from_utf8_lossy(&origin_out.stdout).trim().to_string();
    let trimmed = origin.trim_end_matches('/');
    let stripped = trimmed.strip_suffix(".git").unwrap_or(trimmed).to_ascii_lowercase();
    let expected_suffix = format!("github.com/{}", expected_repo.to_ascii_lowercase());
    if !stripped.ends_with(&expected_suffix) {
        bail!(
            "FAIL-CLOSED REPOSITORY BOUNDARY VIOLATION: origin '{origin}' does not match '{expected_repo}'."
        );
    }
    Ok(origin)
}

pub fn get_github_token() -> Result<String> {
    for key in ["GH_TOKEN", "GITHUB_TOKEN"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Ok(trimmed.to_string());
            }
        }
    }

    let mut child = command("git")
        .args(["credential", "fill"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Failed spawning `git credential fill`")?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(b"protocol=https\nhost=github.com\n\n")?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!(
            "Unable to obtain GitHub token from GH_TOKEN/GITHUB_TOKEN or `git credential fill` (exit {:?}).",
            output.status.code()
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        if let Some(pw) = line.strip_prefix("password=") {
            let trimmed = pw.trim();
            if !trimmed.is_empty() {
                return Ok(trimmed.to_string());
            }
        }
    }
    bail!("Missing GitHub token from GH_TOKEN/GITHUB_TOKEN or `git credential fill`.")
}

pub fn build_http_client(timeout_secs: u64) -> Result<Client> {
    Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .context("Failed initializing rustls HTTP client")
}

pub fn gh_api_json(
    client: &Client,
    token: &str,
    user_agent: &str,
    method: Method,
    full_url: &str,
    json_body: Option<&Value>,
) -> Result<(u16, Value)> {
    let mut req = client
        .request(method, full_url)
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header("User-Agent", user_agent);
    if let Some(body) = json_body {
        req = req.json(body);
    }
    let resp = req
        .send()
        .with_context(|| format!("GitHub API request failed for {full_url}"))?;
    let status = resp.status().as_u16();
    let raw = resp.text().unwrap_or_default();
    let trimmed = raw.trim();
    let parsed = if trimmed.is_empty() {
        Value::Object(Default::default())
    } else {
        serde_json::from_str(trimmed)
            .unwrap_or_else(|_| serde_json::json!({ "message": trimmed }))
    };
    Ok((status, parsed))
}

pub fn gh_api_bytes(
    client: &Client,
    token: &str,
    user_agent: &str,
    method: Method,
    full_url: &str,
    content_type: &str,
    bytes: Vec<u8>,
) -> Result<(u16, Value)> {
    let len = bytes.len();
    let resp = client
        .request(method, full_url)
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header("User-Agent", user_agent)
        .header("Content-Type", content_type)
        .header("Content-Length", len.to_string())
        .body(bytes)
        .send()
        .with_context(|| format!("GitHub upload request failed for {full_url}"))?;
    let status = resp.status().as_u16();
    let raw = resp.text().unwrap_or_default();
    let trimmed = raw.trim();
    let parsed = if trimmed.is_empty() {
        Value::Object(Default::default())
    } else {
        serde_json::from_str(trimmed)
            .unwrap_or_else(|_| serde_json::json!({ "message": trimmed }))
    };
    Ok((status, parsed))
}

pub fn percent_encode_query_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
