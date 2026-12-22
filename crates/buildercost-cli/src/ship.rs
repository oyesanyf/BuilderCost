use std::collections::BTreeSet;
use std::io::Write;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use chrono::Local;
use reqwest::Method;
use serde_json::json;

use crate::github::{
    build_http_client, detect_repo_root, get_github_token, gh_api_json, run_git,
    verify_repo_boundary, DEFAULT_REPO, USER_AGENT_SHIP,
};

pub const DEFAULT_WAIT_TIMEOUT_SECS: u64 = 1800;

pub const DEFAULT_REQUIRED_CHECKS: [&str; 5] = [
    "RAPTOR Security Scan (Semgrep, Cargo Audit, Clippy, Gitleaks)",
    "CodeQL SAST (rust)",
    "CodeQL SAST (javascript-typescript)",
    "Lean 4 Formal Verification & Rust Security Tests",
    "Security Invariant Gate & Solo-Dev Review",
];

#[derive(Debug, Clone)]
pub struct ShipOptions {
    pub title: String,
    pub body: String,
    pub wait_timeout: u64,
    pub no_merge: bool,
    pub required_checks: Vec<String>,
}

pub fn run_ship(opts: ShipOptions) -> Result<()> {
    let repo_root = detect_repo_root();
    verify_repo_boundary(&repo_root, DEFAULT_REPO)?;
    let token = get_github_token()?;
    let client = build_http_client(30)?;

    run_git(&repo_root, &["fetch", "origin", "main", "--quiet"], true)?;

    let status_out = run_git(&repo_root, &["status", "--porcelain"], true)?;
    let status = String::from_utf8_lossy(&status_out.stdout)
        .trim()
        .to_string();
    let head_out = run_git(&repo_root, &["rev-parse", "HEAD"], true)?;
    let head_sha = String::from_utf8_lossy(&head_out.stdout).trim().to_string();
    let orig_out = run_git(&repo_root, &["rev-parse", "origin/main"], true)?;
    let origin_main_sha = String::from_utf8_lossy(&orig_out.stdout).trim().to_string();

    let branch_name = format!("pr/solo-{}", Local::now().format("%Y%m%d-%H%M%S"));

    if !status.is_empty() {
        println!("[1/5] Staging working tree changes onto {branch_name}...");
        run_git(&repo_root, &["checkout", "-b", &branch_name], true)?;
        run_git(&repo_root, &["add", "-A"], true)?;
        run_git(&repo_root, &["commit", "-m", &opts.title], true)?;
    } else if head_sha != origin_main_sha {
        println!("[1/5] Moving local commits ahead of origin/main onto {branch_name}...");
        run_git(&repo_root, &["branch", &branch_name, "HEAD"], true)?;
        run_git(&repo_root, &["reset", "--hard", "origin/main"], true)?;
        run_git(&repo_root, &["checkout", &branch_name], true)?;
    } else {
        println!("Working tree is clean and HEAD matches origin/main. Nothing to ship.");
        return Ok(());
    }

    println!("[2/5] Pushing {branch_name} to origin...");
    run_git(&repo_root, &["push", "-u", "origin", &branch_name], true)?;

    println!("[3/5] Opening Pull Request {branch_name} -> main...");
    let pulls_url = format!("https://api.github.com/repos/{DEFAULT_REPO}/pulls");
    let (code, pr) = gh_api_json(
        &client,
        &token,
        USER_AGENT_SHIP,
        Method::POST,
        &pulls_url,
        Some(&json!({
            "title": opts.title,
            "body": opts.body,
            "head": branch_name,
            "base": "main",
        })),
    )?;
    if code != 200 && code != 201 {
        bail!("Failed to create PR: HTTP {code} {pr}");
    }

    let pr_num = pr["number"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("Missing PR number in response: {pr}"))?;
    let pr_url = pr["html_url"].as_str().unwrap_or("");
    let pr_sha = pr["head"]["sha"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("Missing PR head SHA in response: {pr}"))?
        .to_string();
    println!("      Opened PR #{pr_num}: {pr_url}");

    let required_checks: BTreeSet<String> = if opts.required_checks.is_empty() {
        DEFAULT_REQUIRED_CHECKS
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    } else {
        opts.required_checks.into_iter().collect()
    };

    println!("[4/5] Waiting for Invariant Review Bot and all required RAPTOR / CodeQL / Lean 4 check-runs...");
    let deadline = Instant::now() + Duration::from_secs(opts.wait_timeout);
    let mut attempt = 0usize;
    let mut required_ready_since: Option<Instant> = None;

    let checks_url =
        format!("https://api.github.com/repos/{DEFAULT_REPO}/commits/{pr_sha}/check-runs?per_page=100");
    let pr_detail_url = format!("https://api.github.com/repos/{DEFAULT_REPO}/pulls/{pr_num}");

    let mut checks_passed = false;
    while Instant::now() < deadline {
        attempt += 1;
        std::thread::sleep(Duration::from_secs(10));

        let (_, checks) = gh_api_json(
            &client,
            &token,
            USER_AGENT_SHIP,
            Method::GET,
            &checks_url,
            None,
        )?;
        let runs = checks["check_runs"]
            .as_array()
            .cloned()
            .unwrap_or_default();

        let failed: Vec<(String, String)> = runs
            .iter()
            .filter_map(|r| {
                let concl = r["conclusion"].as_str()?;
                if matches!(
                    concl,
                    "failure" | "cancelled" | "timed_out" | "action_required"
                ) {
                    Some((
                        r["name"].as_str().unwrap_or("").to_string(),
                        concl.to_string(),
                    ))
                } else {
                    None
                }
            })
            .collect();
        if !failed.is_empty() {
            bail!("CI check failed on PR #{pr_num}: {:?}", failed);
        }

        let pending: Vec<&serde_json::Value> = runs
            .iter()
            .filter(|r| r["status"].as_str() != Some("completed"))
            .collect();
        let in_progress: Vec<&&serde_json::Value> = pending
            .iter()
            .filter(|r| r["status"].as_str() == Some("in_progress"))
            .collect();
        let passed_names: BTreeSet<String> = runs
            .iter()
            .filter_map(|r| {
                if r["status"].as_str() == Some("completed")
                    && matches!(
                        r["conclusion"].as_str(),
                        Some("success" | "neutral" | "skipped")
                    )
                {
                    r["name"].as_str().map(ToOwned::to_owned)
                } else {
                    None
                }
            })
            .collect();

        let missing_required: Vec<String> = required_checks
            .difference(&passed_names)
            .cloned()
            .collect();

        if missing_required.is_empty() {
            if pending.is_empty() {
                println!(
                    "      All {} check-run(s) including all required security/Lean4 gates passed cleanly!",
                    runs.len()
                );
                checks_passed = true;
                break;
            }
            let ready_at = *required_ready_since.get_or_insert_with(Instant::now);
            if in_progress.is_empty() && ready_at.elapsed() >= Duration::from_secs(20) {
                let (_, pr_info) = gh_api_json(
                    &client,
                    &token,
                    USER_AGENT_SHIP,
                    Method::GET,
                    &pr_detail_url,
                    None,
                )?;
                let mergeable_state = pr_info["mergeable_state"].as_str().unwrap_or("");
                if matches!(mergeable_state, "clean" | "unstable") {
                    let queued_names: Vec<&str> = pending
                        .iter()
                        .filter_map(|r| r["name"].as_str())
                        .collect();
                    println!(
                        "      All {} required gates passed and PR is mergeable ({mergeable_state}; skipping lingering queued check-runs: {:?})!",
                        required_checks.len(),
                        queued_names
                    );
                    checks_passed = true;
                    break;
                }
            }
        }

        println!(
            "      Waiting ({attempt}): total={}, pending={}, awaiting_required={}...",
            runs.len(),
            pending.len(),
            missing_required.len()
        );
        let _ = std::io::stdout().flush();
    }

    if !checks_passed {
        bail!("Timed out waiting for CI checks on PR #{pr_num}: {pr_url}");
    }

    if opts.no_merge {
        println!("[5/5] --no-merge set; PR #{pr_num} is ready to merge: {pr_url}");
        return Ok(());
    }

    println!("[5/5] Squash-merging PR #{pr_num} into main...");
    let merge_url = format!("https://api.github.com/repos/{DEFAULT_REPO}/pulls/{pr_num}/merge");
    let (m_code, m_res) = gh_api_json(
        &client,
        &token,
        USER_AGENT_SHIP,
        Method::PUT,
        &merge_url,
        Some(&json!({
            "commit_title": format!("{} (#{pr_num})", opts.title),
            "merge_method": "squash",
        })),
    )?;
    if m_code != 200 && m_code != 201 {
        bail!("Failed to merge PR #{pr_num}: HTTP {m_code} {m_res}");
    }

    let _ = run_git(&repo_root, &["push", "origin", "--delete", &branch_name], false);
    run_git(&repo_root, &["fetch", "origin", "main", "--quiet"], true)?;
    run_git(&repo_root, &["checkout", "main"], true)?;
    run_git(&repo_root, &["reset", "--hard", "origin/main"], true)?;
    let _ = run_git(&repo_root, &["branch", "-D", &branch_name], false);

    println!("[SUCCESS] PR #{pr_num} squash-merged into protected main and local branch synced!");
    Ok(())
}
