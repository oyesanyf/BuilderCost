use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use buildercost_core::autoresearch::{
    run_autoresearch_eval, AutoresearchEvalOptions, AutoresearchReport, EvalSplit, EvalTarget,
    SplitSummary,
};
use buildercost_core::config::Settings;
use buildercost_core::process::command;
use chrono::Utc;

use crate::github::{detect_repo_root, run_git, verify_repo_boundary, DEFAULT_REPO};
use crate::secrets::verify_blank_secret_defaults;

pub const RESULTS_TSV_HEADER: &str = "timestamp_utc\tcommit\ttarget\tsplit\ttrain_loss\tholdout_loss\tlean_passed\tlean_total\tcorpus_sha256\tstatus\tduration_ms\tdescription";

/// Strict single-file allowlist that an autonomous research iteration is permitted to modify.
/// Everything else (evaluator, Lean 4 formal proofs, CI, CLI tests, Cargo manifests) is locked.
pub const ALLOWED_EDIT_TARGETS: &[&str] = &[
    "crates/buildercost-core/src/build_spec.rs",
    "crates/buildercost-core/src/benchmarks.rs",
    "crates/buildercost-core/src/diagram_loader.rs",
    "crates/buildercost-core/src/pricing_engine.rs",
    "crates/buildercost-core/src/rl_engine.rs",
    "crates/buildercost-core/src/ai_providers.rs",
    "crates/buildercost-core/src/chat_engine.rs",
];

#[derive(Debug, Clone)]
pub struct AutoresearchEvalCliOptions {
    pub repo_root: Option<PathBuf>,
    pub split: String,
    pub target: String,
    pub json: bool,
    pub record_tsv: Option<PathBuf>,
    pub status: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct AutoresearchRatchetCliOptions {
    pub repo_root: Option<PathBuf>,
    pub target_file: String,
    pub target: String,
    pub description: String,
    pub baseline_loss: Option<f64>,
    pub min_improvement: f64,
    pub results_tsv: PathBuf,
    pub json: bool,
}

#[derive(Debug, Clone)]
pub struct ResultsTsvRow {
    pub timestamp_utc: String,
    pub commit: String,
    pub target: String,
    pub split: String,
    pub train_loss: f64,
    pub holdout_loss: Option<f64>,
    pub lean_passed: usize,
    pub lean_total: usize,
    pub corpus_sha256: String,
    pub status: String,
    pub duration_ms: u64,
    pub description: String,
}

pub fn parse_eval_split(raw: &str) -> Result<EvalSplit> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "train" => Ok(EvalSplit::Train),
        "holdout" => Ok(EvalSplit::Holdout),
        "all" => Ok(EvalSplit::All),
        other => bail!("Invalid --split '{other}'. Expected one of: train, holdout, all."),
    }
}

pub fn parse_eval_target(raw: &str) -> Result<EvalTarget> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "all" => Ok(EvalTarget::All),
        "calibration" => Ok(EvalTarget::Calibration),
        "nlp" => Ok(EvalTarget::Nlp),
        "pricing" => Ok(EvalTarget::Pricing),
        "rl" => Ok(EvalTarget::Rl),
        other => bail!(
            "Invalid --target '{other}'. Expected one of: all, calibration, nlp, pricing, rl."
        ),
    }
}

pub fn normalize_rel_path(path: &str) -> String {
    let replaced = path.trim().replace('\\', "/");
    let stripped = replaced.strip_prefix("./").unwrap_or(&replaced);
    stripped.trim_matches('"').to_string()
}

pub fn validate_ratchet_branch(branch: &str) -> Result<()> {
    let trimmed = branch.trim();
    if trimmed.is_empty() || trimmed == "HEAD" {
        bail!(
            "FAIL-CLOSED RATCHET GUARD: Detached HEAD is not allowed. Checkout a dedicated `research/<topic>` or `pr/<topic>` branch first."
        );
    }
    if trimmed.eq_ignore_ascii_case("main") || trimmed.eq_ignore_ascii_case("master") {
        bail!(
            "FAIL-CLOSED RATCHET GUARD: Refusing to run autoresearch ratchet directly on protected branch '{trimmed}'. Create a `research/<topic>` branch first."
        );
    }
    if !(trimmed.starts_with("research/") || trimmed.starts_with("pr/")) {
        bail!(
            "FAIL-CLOSED RATCHET GUARD: Branch '{trimmed}' is not a research branch. Use `research/<topic>` or `pr/<topic>`."
        );
    }
    Ok(())
}

pub fn validate_editable_target_path(rel_path: &str) -> Result<String> {
    let norm = normalize_rel_path(rel_path);
    if norm.is_empty() || norm.contains("..") || norm.starts_with('/') {
        bail!("FAIL-CLOSED RATCHET GUARD: Unsafe or empty target path '{rel_path}'.");
    }
    if norm == "crates/buildercost-core/src/autoresearch.rs"
        || norm == "crates/buildercost-cli/src/autoresearch_cmd.rs"
        || norm == "crates/buildercost-cli/src/tests.rs"
        || norm.starts_with("lean_validator/")
        || norm.starts_with(".github/")
        || norm == "Cargo.toml"
        || norm == "Cargo.lock"
    {
        bail!(
            "FAIL-CLOSED TAMPER GUARD: '{norm}' is LOCKED (evaluator, Lean 4 proof kernel, CI, or test harness) and may NEVER be edited by autoresearch."
        );
    }
    if !ALLOWED_EDIT_TARGETS.contains(&norm.as_str()) {
        bail!(
            "FAIL-CLOSED RATCHET GUARD: '{norm}' is outside the editable allowlist ({}).",
            ALLOWED_EDIT_TARGETS.join(", ")
        );
    }
    Ok(norm)
}

pub fn is_ignored_results_artifact(rel_path: &str) -> bool {
    let norm = normalize_rel_path(rel_path);
    norm == "results.tsv"
        || (norm.starts_with("autoresearch/") && norm.ends_with(".tsv"))
        || (norm.starts_with("autoresearch/results") && norm.ends_with(".json"))
}

pub fn parse_and_validate_single_file_git_status(
    porcelain: &str,
    expected_target: &str,
) -> Result<String> {
    let expected = validate_editable_target_path(expected_target)?;
    let mut changed: Vec<String> = Vec::new();
    for raw_line in porcelain.lines() {
        if raw_line.trim().is_empty() {
            continue;
        }
        if raw_line.len() < 4 {
            bail!("Unexpected git status --porcelain line: '{raw_line}'");
        }
        let xy = &raw_line[0..2];
        let path_part = raw_line[3..].trim();
        let candidate = if let Some((_, rhs)) = path_part.split_once(" -> ") {
            normalize_rel_path(rhs)
        } else {
            normalize_rel_path(path_part)
        };
        if is_ignored_results_artifact(&candidate) {
            continue;
        }
        if xy.contains('D') || xy.contains('R') {
            bail!(
                "FAIL-CLOSED RATCHET GUARD: File deletion/rename ('{xy} {candidate}') is forbidden during single-file ratchet."
            );
        }
        changed.push(candidate);
    }

    if changed.is_empty() {
        bail!(
            "FAIL-CLOSED RATCHET GUARD: Working tree has no modifications to '{expected}'. Edit that single file before running autoresearch-ratchet."
        );
    }
    if changed.len() != 1 || changed[0] != expected {
        bail!(
            "FAIL-CLOSED SINGLE-FILE GUARD: Expected ONLY '{expected}' to be modified, found: [{}]. Revert extra edits before ratcheting.",
            changed.join(", ")
        );
    }
    Ok(expected)
}

pub fn sanitize_tsv_field(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    let mut last_space = false;
    for ch in raw.chars() {
        if ch.is_whitespace() || (u32::from(ch) < 32) || ch == '\u{FFFD}' {
            if !last_space {
                cleaned.push(' ');
                last_space = true;
            }
        } else {
            cleaned.push(ch);
            last_space = false;
        }
    }
    cleaned.trim().to_string()
}

pub fn parse_best_keep_loss_from_tsv(tsv_content: &str, target: &str) -> Option<f64> {
    let wanted_target = target.trim().to_ascii_lowercase();
    let mut best: Option<f64> = None;
    for (idx, line) in tsv_content.lines().enumerate() {
        if idx == 0 && line.starts_with("timestamp_utc\t") {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 10 {
            continue;
        }
        let row_target = cols[2].trim().to_ascii_lowercase();
        let row_status = cols[9].trim().to_ascii_lowercase();
        if row_status != "keep" || row_target != wanted_target {
            continue;
        }
        if let Ok(loss) = cols[4].trim().parse::<f64>() {
            if loss.is_finite() {
                best = Some(match best {
                    Some(prev) => prev.min(loss),
                    None => loss,
                });
            }
        }
    }
    best
}

pub fn append_results_tsv(path: &Path, row: &ResultsTsvRow) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).with_context(|| {
                format!("Failed creating parent directory for {}", path.display())
            })?;
        }
    }
    let needs_header = match fs::metadata(path) {
        Ok(meta) => meta.len() == 0,
        Err(_) => true,
    };
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("Failed opening TSV log {}", path.display()))?;
    if needs_header {
        writeln!(file, "{RESULTS_TSV_HEADER}")?;
    }
    let holdout_str = row
        .holdout_loss
        .map(|v| format!("{v:.6}"))
        .unwrap_or_else(|| "-".to_string());
    writeln!(
        file,
        "{}\t{}\t{}\t{}\t{:.6}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        sanitize_tsv_field(&row.timestamp_utc),
        sanitize_tsv_field(&row.commit),
        sanitize_tsv_field(&row.target),
        sanitize_tsv_field(&row.split),
        row.train_loss,
        holdout_str,
        row.lean_passed,
        row.lean_total,
        sanitize_tsv_field(&row.corpus_sha256),
        sanitize_tsv_field(&row.status),
        row.duration_ms,
        sanitize_tsv_field(&row.description),
    )?;
    Ok(())
}

fn current_short_commit(repo_root: &Path) -> String {
    match run_git(repo_root, &["rev-parse", "--short", "HEAD"], false) {
        Ok(out) if out.status.success() => {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if s.is_empty() {
                "local".to_string()
            } else {
                s
            }
        }
        _ => "local".to_string(),
    }
}

fn print_split_summary(label: &str, s: &SplitSummary) {
    println!(
        "  [{label}] composite_loss={:.6} | lean4={}/{} ({})",
        s.composite_loss,
        s.lean_passed,
        s.lean_total,
        if s.lean_gate_passed { "PASS" } else { "FAIL" }
    );
    if let Some(cal) = &s.calibration {
        println!(
            "    - calibration: loss={:.6} | aligned={}/{} ({:.1}%) | mean_abs_var={:.2}% | max_abs_var={:.2}% | roundtrip_drift={:.4}%",
            cal.loss,
            cal.aligned_count,
            cal.cases_evaluated,
            cal.alignment_rate * 100.0,
            cal.mean_abs_variance_pct,
            cal.max_abs_variance_pct,
            cal.max_roundtrip_drift_pct,
        );
    }
    if let Some(nlp) = &s.nlp {
        println!(
            "    - nlp:         loss={:.6} | scope_acc={:.1}% | retained_f1={:.3} | replace_f1={:.3} | deliv_f1={:.3} | addr_acc={:.1}% | fp_deliv={}",
            nlp.loss,
            nlp.scope_accuracy * 100.0,
            nlp.retained_f1,
            nlp.replace_f1,
            nlp.deliverable_f1,
            nlp.address_accuracy * 100.0,
            nlp.false_positive_deliverables,
        );
    }
    if let Some(px) = &s.pricing {
        println!(
            "    - pricing:     loss={:.6} | trap_reject={}/{} ({:.1}%) | median_mape={:.2}% | tier_order={:.1}%",
            px.loss,
            px.trap_rejected,
            px.trap_total,
            px.trap_rejection_rate * 100.0,
            px.median_mape_pct,
            px.tier_order_rate * 100.0,
        );
    }
    if let Some(rl) = &s.rl {
        println!(
            "    - rl ({}): loss={:.6} | margin_vs_best={:+.4} | json_parse={:.1}% | cat_acc={:.1}%",
            rl.backend_label,
            rl.loss,
            rl.learned_vs_best_baseline_margin,
            rl.json_parse_rate * 100.0,
            rl.category_norm_accuracy * 100.0,
        );
        for b in &rl.baselines {
            println!(
                "        * {:<11} reward={:.4} +/- {:.4} (95% CI, n={}) | mape={:.2}%",
                b.baseline, b.mean_reward, b.ci95_half_width, b.episodes, b.mean_price_mape_pct,
            );
        }
    }
}

pub fn run_autoresearch_eval_cmd(opts: AutoresearchEvalCliOptions) -> Result<AutoresearchReport> {
    let split = parse_eval_split(&opts.split)?;
    let target = parse_eval_target(&opts.target)?;
    let repo_root = opts.repo_root.unwrap_or_else(detect_repo_root);
    let mut settings = Settings::from_env();
    settings.workspace_dir = repo_root.clone();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("Failed starting multi-threaded Tokio runtime for autoresearch-eval")?;

    let report = rt.block_on(run_autoresearch_eval(
        &AutoresearchEvalOptions { split, target },
        &settings,
    ));

    if let Some(tsv_path) = &opts.record_tsv {
        let train_loss = report
            .train
            .as_ref()
            .map(|t| t.composite_loss)
            .unwrap_or(report.composite_loss);
        let holdout_loss = report.holdout.as_ref().map(|h| h.composite_loss);
        let status = if !report.lean_gate_passed {
            "crash_lean".to_string()
        } else if opts.status.trim().is_empty() {
            "eval".to_string()
        } else {
            opts.status.clone()
        };
        append_results_tsv(
            tsv_path,
            &ResultsTsvRow {
                timestamp_utc: report.evaluated_at_utc.clone(),
                commit: current_short_commit(&repo_root),
                target: report.target.clone(),
                split: report.split.clone(),
                train_loss,
                holdout_loss,
                lean_passed: report.lean_passed,
                lean_total: report.lean_total,
                corpus_sha256: report.corpus_sha256.clone(),
                status,
                duration_ms: report.duration_ms,
                description: opts.description.clone(),
            },
        )?;
    }

    if opts.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("BuilderCost Studio Autoresearch Evaluation ({})", report.corpus_version);
        println!(
            "  target={} | split={} | composite_loss={:.6} | lean4={}/{} ({}) | duration={}ms",
            report.target,
            report.split,
            report.composite_loss,
            report.lean_passed,
            report.lean_total,
            if report.lean_gate_passed { "PASS" } else { "FAIL" },
            report.duration_ms,
        );
        println!("  corpus_sha256={}", report.corpus_sha256);
        if let Some(tr) = &report.train {
            print_split_summary("train", tr);
        }
        if let Some(ho) = &report.holdout {
            print_split_summary("holdout", ho);
        }
        if let Some(gap) = report.holdout_generalization_gap {
            println!("  holdout_generalization_gap={gap:+.6} (holdout_loss - train_loss)");
        }
    }

    if !report.lean_gate_passed {
        bail!(
            "FAIL-CLOSED LEAN 4 PROOF GATE FAILED: only {}/{} proofs passed.",
            report.lean_passed,
            report.lean_total
        );
    }

    Ok(report)
}

fn run_cargo_checked(repo_root: &Path, args: &[&str]) -> Result<(bool, String)> {
    let out = command("cargo")
        .args(args)
        .current_dir(repo_root)
        .output()
        .with_context(|| format!("Failed invoking cargo {:?}", args))?;
    let mut combined = String::new();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !stderr.trim().is_empty() {
        combined.push_str(stderr.trim());
    }
    if !stdout.trim().is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(stdout.trim());
    }
    Ok((out.status.success(), combined))
}

fn discard_single_file(repo_root: &Path, rel_target: &str) -> Result<()> {
    let _ = run_git(repo_root, &["checkout", "--", rel_target], true)?;
    Ok(())
}

fn commit_single_file_utf8(repo_root: &Path, rel_target: &str, message: &str) -> Result<String> {
    let _ = run_git(repo_root, &["add", "--", rel_target], true)?;
    let msg_path = std::env::temp_dir().join(format!(
        "buildercost_ratchet_commit_{}_{}.txt",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::write(&msg_path, message.as_bytes())
        .with_context(|| format!("Failed writing commit message file {}", msg_path.display()))?;
    let msg_path_str = msg_path.to_string_lossy().to_string();
    let commit_res = run_git(repo_root, &["commit", "-F", &msg_path_str], true);
    let _ = fs::remove_file(&msg_path);
    commit_res?;
    Ok(current_short_commit(repo_root))
}

pub fn run_autoresearch_ratchet_cmd(opts: AutoresearchRatchetCliOptions) -> Result<()> {
    let target_enum = parse_eval_target(&opts.target)?;
    let repo_root = opts.repo_root.unwrap_or_else(detect_repo_root);
    let _origin = verify_repo_boundary(&repo_root, DEFAULT_REPO)?;

    let branch_out = run_git(&repo_root, &["rev-parse", "--abbrev-ref", "HEAD"], true)?;
    let branch = String::from_utf8_lossy(&branch_out.stdout).trim().to_string();
    validate_ratchet_branch(&branch)?;

    let porcelain_out = run_git(&repo_root, &["status", "--porcelain"], true)?;
    let porcelain = String::from_utf8_lossy(&porcelain_out.stdout).to_string();
    let normalized_target =
        parse_and_validate_single_file_git_status(&porcelain, &opts.target_file)?;

    let tsv_path = if opts.results_tsv.is_absolute() {
        opts.results_tsv.clone()
    } else {
        repo_root.join(&opts.results_tsv)
    };

    let baseline_loss = match opts.baseline_loss {
        Some(v) if v.is_finite() => v,
        Some(_) => bail!("--baseline-loss must be a finite number."),
        None => {
            let existing = fs::read_to_string(&tsv_path).unwrap_or_default();
            match parse_best_keep_loss_from_tsv(&existing, target_enum.as_str()) {
                Some(best) => best,
                None => bail!(
                    "No prior `keep` baseline found in {} for target '{}'. Record a clean baseline first:\n  cargo run -q -p buildercost-cli -- autoresearch-eval --split train --target {} --record-tsv {} --status keep --description \"baseline\"",
                    tsv_path.display(),
                    target_enum.as_str(),
                    target_enum.as_str(),
                    opts.results_tsv.display()
                ),
            }
        }
    };

    let started = std::time::Instant::now();
    let head_before = current_short_commit(&repo_root);
    let corpus_sha = buildercost_core::autoresearch::compute_corpus_sha256();

    // Gate 1: Blank secret defaults audit
    if let Err(err) = verify_blank_secret_defaults(&repo_root, None) {
        discard_single_file(&repo_root, &normalized_target)?;
        append_results_tsv(
            &tsv_path,
            &ResultsTsvRow {
                timestamp_utc: Utc::now().to_rfc3339(),
                commit: head_before,
                target: target_enum.as_str().to_string(),
                split: "train".to_string(),
                train_loss: baseline_loss,
                holdout_loss: None,
                lean_passed: 0,
                lean_total: 0,
                corpus_sha256: corpus_sha,
                status: "crash_secrets".to_string(),
                duration_ms: started.elapsed().as_millis() as u64,
                description: format!("{} (secrets gate failed: {})", opts.description, err),
            },
        )?;
        println!("RATCHET_DECISION=DISCARD (crash_secrets: {err})");
        return Ok(());
    }

    // Gate 2: Zero-warning Clippy across full workspace (CREATE_NO_WINDOW via process::command)
    let (clippy_ok, clippy_log) = run_cargo_checked(
        &repo_root,
        &["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"],
    )?;
    if !clippy_ok {
        discard_single_file(&repo_root, &normalized_target)?;
        let snippet: String = clippy_log.chars().take(180).collect();
        append_results_tsv(
            &tsv_path,
            &ResultsTsvRow {
                timestamp_utc: Utc::now().to_rfc3339(),
                commit: head_before,
                target: target_enum.as_str().to_string(),
                split: "train".to_string(),
                train_loss: baseline_loss,
                holdout_loss: None,
                lean_passed: 0,
                lean_total: 0,
                corpus_sha256: corpus_sha,
                status: "crash_clippy".to_string(),
                duration_ms: started.elapsed().as_millis() as u64,
                description: format!("{} (clippy failed: {})", opts.description, snippet),
            },
        )?;
        println!("RATCHET_DECISION=DISCARD (crash_clippy)");
        return Ok(());
    }

    // Gate 3: Full workspace tests (includes Lean 4 proofs & CLI security invariants)
    let (test_ok, test_log) = run_cargo_checked(&repo_root, &["test", "--workspace"])?;
    if !test_ok {
        discard_single_file(&repo_root, &normalized_target)?;
        let snippet: String = test_log.chars().take(180).collect();
        append_results_tsv(
            &tsv_path,
            &ResultsTsvRow {
                timestamp_utc: Utc::now().to_rfc3339(),
                commit: head_before,
                target: target_enum.as_str().to_string(),
                split: "train".to_string(),
                train_loss: baseline_loss,
                holdout_loss: None,
                lean_passed: 0,
                lean_total: 0,
                corpus_sha256: corpus_sha,
                status: "crash_test".to_string(),
                duration_ms: started.elapsed().as_millis() as u64,
                description: format!("{} (cargo test failed: {})", opts.description, snippet),
            },
        )?;
        println!("RATCHET_DECISION=DISCARD (crash_test)");
        return Ok(());
    }

    // Gate 4: Recompile & run locked Train evaluator against the freshly modified candidate file
    let eval_out = command("cargo")
        .args([
            "run",
            "-q",
            "-p",
            "buildercost-cli",
            "--",
            "autoresearch-eval",
            "--split",
            "train",
            "--target",
            target_enum.as_str(),
            "--json",
        ])
        .current_dir(&repo_root)
        .output()
        .context("Failed executing freshly compiled autoresearch-eval")?;

    let eval_stdout = String::from_utf8_lossy(&eval_out.stdout).to_string();
    let parsed_report: Result<AutoresearchReport> =
        serde_json::from_str(&eval_stdout).context("Failed parsing autoresearch-eval JSON output");

    let report = match parsed_report {
        Ok(r) => r,
        Err(err) => {
            discard_single_file(&repo_root, &normalized_target)?;
            append_results_tsv(
                &tsv_path,
                &ResultsTsvRow {
                    timestamp_utc: Utc::now().to_rfc3339(),
                    commit: head_before,
                    target: target_enum.as_str().to_string(),
                    split: "train".to_string(),
                    train_loss: baseline_loss,
                    holdout_loss: None,
                    lean_passed: 0,
                    lean_total: 0,
                    corpus_sha256: corpus_sha,
                    status: "crash_eval".to_string(),
                    duration_ms: started.elapsed().as_millis() as u64,
                    description: format!("{} (eval crashed: {})", opts.description, err),
                },
            )?;
            println!("RATCHET_DECISION=DISCARD (crash_eval)");
            return Ok(());
        }
    };

    let candidate_loss = report.composite_loss;
    let improved = eval_out.status.success()
        && report.lean_gate_passed
        && candidate_loss.is_finite()
        && (candidate_loss + opts.min_improvement < baseline_loss);

    let (status, final_commit) = if !report.lean_gate_passed {
        discard_single_file(&repo_root, &normalized_target)?;
        ("crash_lean", head_before)
    } else if improved {
        let delta = baseline_loss - candidate_loss;
        let commit_msg = format!(
            "research({}): {} (loss {:.6} -> {:.6}, -{:.6})\n\nTarget file: {}\nCorpus SHA-256: {}\nLean 4 proofs: {}/{} PASS",
            target_enum.as_str(),
            sanitize_tsv_field(&opts.description),
            baseline_loss,
            candidate_loss,
            delta,
            normalized_target,
            report.corpus_sha256,
            report.lean_passed,
            report.lean_total,
        );
        let sha = commit_single_file_utf8(&repo_root, &normalized_target, &commit_msg)?;
        ("keep", sha)
    } else {
        discard_single_file(&repo_root, &normalized_target)?;
        ("discard", head_before)
    };

    append_results_tsv(
        &tsv_path,
        &ResultsTsvRow {
            timestamp_utc: Utc::now().to_rfc3339(),
            commit: final_commit.clone(),
            target: target_enum.as_str().to_string(),
            split: "train".to_string(),
            train_loss: candidate_loss,
            holdout_loss: None,
            lean_passed: report.lean_passed,
            lean_total: report.lean_total,
            corpus_sha256: report.corpus_sha256.clone(),
            status: status.to_string(),
            duration_ms: started.elapsed().as_millis() as u64,
            description: opts.description.clone(),
        },
    )?;

    if opts.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "decision": status.to_uppercase(),
                "commit": final_commit,
                "target_file": normalized_target,
                "target": target_enum.as_str(),
                "baseline_loss": baseline_loss,
                "candidate_loss": candidate_loss,
                "delta": baseline_loss - candidate_loss,
                "lean_gate_passed": report.lean_gate_passed,
                "lean_passed": report.lean_passed,
                "lean_total": report.lean_total,
                "results_tsv": tsv_path.display().to_string(),
            }))?
        );
    } else {
        println!(
            "RATCHET_DECISION={} | commit={} | baseline={:.6} -> candidate={:.6} (delta={:+.6}) | lean4={}/{}",
            status.to_uppercase(),
            final_commit,
            baseline_loss,
            candidate_loss,
            baseline_loss - candidate_loss,
            report.lean_passed,
            report.lean_total,
        );
    }

    Ok(())
}
