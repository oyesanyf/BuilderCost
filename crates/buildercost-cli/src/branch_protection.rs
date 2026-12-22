use std::fs;

use anyhow::{bail, Context, Result};
use reqwest::Method;
use serde_json::{json, Value};

use crate::github::{
    build_http_client, detect_repo_root, get_github_token, gh_api_json, verify_repo_boundary,
    USER_AGENT_GOVERNANCE,
};

pub const DEFAULT_FALLBACK_CONTEXTS: [&str; 4] = [
    "RAPTOR Security Scan (Semgrep, Cargo Audit, Clippy, Gitleaks)",
    "CodeQL SAST (rust)",
    "CodeQL SAST (javascript-typescript)",
    "Lean 4 Formal Verification & Rust Security Tests",
];

#[derive(Debug, Clone)]
pub struct BranchProtectionOptions {
    pub repo: String,
    pub branch: String,
    pub verify_only: bool,
}

fn extract_contexts_from_ruleset(payload: &Value) -> Vec<String> {
    let mut contexts = Vec::new();
    if let Some(rules) = payload["rules"].as_array() {
        for rule in rules {
            if rule["type"].as_str() == Some("required_status_checks") {
                if let Some(checks) = rule["parameters"]["required_status_checks"].as_array() {
                    for chk in checks {
                        if let Some(ctx) = chk["context"].as_str() {
                            if !ctx.trim().is_empty() {
                                contexts.push(ctx.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    if contexts.is_empty() {
        DEFAULT_FALLBACK_CONTEXTS
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    } else {
        contexts
    }
}

pub fn run_setup_branch_protection(opts: BranchProtectionOptions) -> Result<()> {
    let repo_root = detect_repo_root();
    verify_repo_boundary(&repo_root, &opts.repo)?;
    let token = get_github_token()?;
    let client = build_http_client(30)?;
    let owner = opts.repo.split('/').next().unwrap_or("oyesanyf");

    println!("============================================================");
    println!(" BuilderCost Solo-Developer GitHub Governance Setup");
    println!(" Repository : {}", opts.repo);
    println!(" Branch     : {}", opts.branch);
    println!(" Sole Owner : @{owner}");
    println!("============================================================");

    let api_base = "https://api.github.com";

    // 1. Inspect repo metadata & collaborators
    let (code, repo_info) = gh_api_json(
        &client,
        &token,
        USER_AGENT_GOVERNANCE,
        Method::GET,
        &format!("{api_base}/repos/{}", opts.repo),
        None,
    )?;
    if code != 200 {
        bail!(
            "Failed to read repository {}: HTTP {code} {repo_info}",
            opts.repo
        );
    }
    let visibility = if repo_info["private"].as_bool().unwrap_or(false) {
        "private"
    } else {
        "public"
    };
    println!(
        "[1/6] Verified repository access ({visibility}, default_branch={}).",
        repo_info["default_branch"].as_str().unwrap_or("")
    );

    let (c_code, collabs) = gh_api_json(
        &client,
        &token,
        USER_AGENT_GOVERNANCE,
        Method::GET,
        &format!("{api_base}/repos/{}/collaborators", opts.repo),
        None,
    )?;
    if c_code == 200 {
        if let Some(arr) = collabs.as_array() {
            let logins: Vec<String> = arr
                .iter()
                .filter_map(|c| c["login"].as_str().map(ToOwned::to_owned))
                .collect();
            let outside: Vec<&String> = logins
                .iter()
                .filter(|u| !u.eq_ignore_ascii_case(owner))
                .collect();
            println!("[2/6] Collaborators audit: {:?}", logins);
            if !outside.is_empty() {
                println!(
                    "      [WARN] Additional collaborators detected besides @{owner}: {:?}",
                    outside
                );
            } else {
                println!(
                    "      [OK] Solo-developer access confirmed — ONLY @{owner} has push/admin access."
                );
            }
        }
    } else {
        println!(
            "[2/6] Collaborators check returned HTTP {c_code}: {}",
            collabs["message"].as_str().unwrap_or("")
        );
    }

    if opts.verify_only {
        let (r_code, rulesets) = gh_api_json(
            &client,
            &token,
            USER_AGENT_GOVERNANCE,
            Method::GET,
            &format!("{api_base}/repos/{}/rulesets", opts.repo),
            None,
        )?;
        let (p_code, _) = gh_api_json(
            &client,
            &token,
            USER_AGENT_GOVERNANCE,
            Method::GET,
            &format!(
                "{api_base}/repos/{}/branches/{}/protection",
                opts.repo, opts.branch
            ),
            None,
        )?;
        let rs_names: Vec<String> = rulesets
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|r| r["name"].as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        println!("[VERIFY] Rulesets HTTP {r_code}: {:?}", rs_names);
        println!(
            "[VERIFY] Classic Branch Protection HTTP {p_code}: enabled={}",
            p_code == 200
        );
        return Ok(());
    }

    // 2. Configure GitHub Actions workflow permissions
    let (wf_code, wf_res) = gh_api_json(
        &client,
        &token,
        USER_AGENT_GOVERNANCE,
        Method::PUT,
        &format!("{api_base}/repos/{}/actions/permissions/workflow", opts.repo),
        Some(&json!({
            "default_workflow_permissions": "read",
            "can_approve_pull_request_reviews": true,
        })),
    )?;
    if wf_code == 200 || wf_code == 204 {
        println!(
            "[3/6] [OK] GitHub Actions workflow permissions set (default=read, can_approve_pull_request_reviews=true)."
        );
    } else {
        println!(
            "[3/6] [WARN] Actions workflow permissions returned HTTP {wf_code}: {}",
            wf_res["message"].as_str().unwrap_or("")
        );
    }

    // 3. Enable Dependabot vulnerability alerts & automated security fixes
    let (va_code, _) = gh_api_json(
        &client,
        &token,
        USER_AGENT_GOVERNANCE,
        Method::PUT,
        &format!("{api_base}/repos/{}/vulnerability-alerts", opts.repo),
        None,
    )?;
    let (af_code, _) = gh_api_json(
        &client,
        &token,
        USER_AGENT_GOVERNANCE,
        Method::PUT,
        &format!("{api_base}/repos/{}/automated-security-fixes", opts.repo),
        None,
    )?;
    println!(
        "[4/6] Security alerts: vulnerability-alerts=HTTP {va_code}, automated-security-fixes=HTTP {af_code}"
    );

    // 4. Apply Repository Ruleset from .github/rulesets/main-solo-dev.json
    let ruleset_path = repo_root
        .join(".github")
        .join("rulesets")
        .join("main-solo-dev.json");
    if !ruleset_path.is_file() {
        bail!("Ruleset manifest missing: {}", ruleset_path.display());
    }
    let ruleset_raw = fs::read_to_string(&ruleset_path)
        .with_context(|| format!("Failed reading {}", ruleset_path.display()))?;
    let mut ruleset_payload: Value = serde_json::from_str(&ruleset_raw)
        .with_context(|| format!("Invalid JSON in {}", ruleset_path.display()))?;

    let ruleset_name = ruleset_payload["name"]
        .as_str()
        .unwrap_or("Solo Developer Main Branch Protection")
        .to_string();

    ruleset_payload["conditions"] = json!({
        "ref_name": {
            "include": [format!("refs/heads/{}", opts.branch)],
            "exclude": [],
        }
    });

    let (list_code, existing_rulesets) = gh_api_json(
        &client,
        &token,
        USER_AGENT_GOVERNANCE,
        Method::GET,
        &format!("{api_base}/repos/{}/rulesets", opts.repo),
        None,
    )?;
    let mut existing_id: Option<u64> = None;
    if list_code == 200 {
        if let Some(arr) = existing_rulesets.as_array() {
            for rs in arr {
                if rs["name"].as_str() == Some(&ruleset_name) {
                    existing_id = rs["id"].as_u64();
                    break;
                }
            }
        }
    }

    let (rs_code, rs_res) = if let Some(id) = existing_id {
        gh_api_json(
            &client,
            &token,
            USER_AGENT_GOVERNANCE,
            Method::PUT,
            &format!("{api_base}/repos/{}/rulesets/{id}", opts.repo),
            Some(&ruleset_payload),
        )?
    } else {
        gh_api_json(
            &client,
            &token,
            USER_AGENT_GOVERNANCE,
            Method::POST,
            &format!("{api_base}/repos/{}/rulesets", opts.repo),
            Some(&ruleset_payload),
        )?
    };

    let ruleset_applied = rs_code == 200 || rs_code == 201;
    if ruleset_applied {
        println!(
            "[5/6] [OK] GitHub Repository Ruleset active: '{}' (ID={}, enforcement={}).",
            rs_res["name"].as_str().unwrap_or(&ruleset_name),
            rs_res["id"],
            rs_res["enforcement"].as_str().unwrap_or("")
        );
    } else {
        println!(
            "[5/6] [WARN] Ruleset API returned HTTP {rs_code}: {}",
            rs_res["message"].as_str().unwrap_or("")
        );
    }

    // 5. Classic branch protection
    let required_contexts = extract_contexts_from_ruleset(&ruleset_payload);
    let classic_payload = json!({
        "required_status_checks": {
            "strict": true,
            "contexts": required_contexts,
        },
        "enforce_admins": false,
        "required_pull_request_reviews": {
            "dismiss_stale_reviews": true,
            "require_code_owner_reviews": false,
            "required_approving_review_count": 0,
        },
        "restrictions": Value::Null,
        "required_linear_history": true,
        "allow_force_pushes": false,
        "allow_deletions": false,
        "required_conversation_resolution": true,
    });
    let (bp_code, bp_res) = gh_api_json(
        &client,
        &token,
        USER_AGENT_GOVERNANCE,
        Method::PUT,
        &format!(
            "{api_base}/repos/{}/branches/{}/protection",
            opts.repo, opts.branch
        ),
        Some(&classic_payload),
    )?;
    if bp_code == 200 || bp_code == 201 {
        println!(
            "[6/6] [OK] Classic Branch Protection active on '{}' (force_push=false, deletions=false, linear_history=true, required_checks={}).",
            opts.branch,
            required_contexts.len()
        );
    } else {
        println!(
            "[6/6] [WARN] Classic Branch Protection API returned HTTP {bp_code}: {}",
            bp_res["message"].as_str().unwrap_or("")
        );
    }

    if !ruleset_applied && bp_code != 200 && bp_code != 201 {
        bail!(
            "Neither Repository Rulesets nor Classic Branch Protection could be applied. \
             If this repository is private on a GitHub Free plan, GitHub requires GitHub Pro or a public repository for branch protection."
        );
    }

    let _ = gh_api_json(
        &client,
        &token,
        USER_AGENT_GOVERNANCE,
        Method::PATCH,
        &format!("{api_base}/repos/{}", opts.repo),
        Some(&json!({
            "allow_squash_merge": true,
            "allow_merge_commit": false,
            "allow_rebase_merge": true,
            "delete_branch_on_merge": true,
        })),
    )?;

    println!("\n[SUCCESS] Solo-developer governance & branch protection verified on GitHub!");
    println!("          Settings -> Rules    : https://github.com/{}/settings/rules", opts.repo);
    println!("          Settings -> Branches : https://github.com/{}/settings/branches", opts.repo);
    println!("          Actions / RAPTOR CI  : https://github.com/{}/actions", opts.repo);
    Ok(())
}
