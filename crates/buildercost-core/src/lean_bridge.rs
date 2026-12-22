use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncWriteExt;

use crate::config::Settings;
use crate::process;
use crate::schemas::{LeanEstimateInput, ValidationResult};

pub fn find_lean_exe(project_dir: &Path) -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        "buildercost_validator.exe"
    } else {
        "buildercost_validator"
    };
    let candidate = project_dir
        .join(".lake")
        .join("build")
        .join("bin")
        .join(exe_name);
    if candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

pub fn find_lake_exe(elan_bin: &Path, path_env: Option<&OsString>) -> Option<PathBuf> {
    let lake_name = if cfg!(windows) { "lake.exe" } else { "lake" };
    let elan_candidate = elan_bin.join(lake_name);
    if elan_candidate.is_file() {
        return Some(elan_candidate);
    }
    if let Some(raw_path) = path_env {
        for dir in std::env::split_paths(raw_path) {
            let candidate = dir.join(lake_name);
            if candidate.is_file() {
                return Some(candidate);
            }
            #[cfg(windows)]
            {
                let cmd_cand = dir.join("lake.cmd");
                if cmd_cand.is_file() {
                    return Some(cmd_cand);
                }
            }
        }
    }
    None
}

fn is_lean_validator_ready_with(
    settings: &Settings,
    elan_bin: &Path,
    path_env: Option<&OsString>,
) -> bool {
    let explicit_exe = settings.resolved_lean_exe();
    if explicit_exe.is_file() {
        return true;
    }
    let project_dir = settings.resolved_lean_project_dir();
    if find_lean_exe(&project_dir).is_some() {
        return true;
    }
    project_dir.join("Main.lean").is_file() && find_lake_exe(elan_bin, path_env).is_some()
}

pub fn is_lean_validator_ready(settings: &Settings) -> bool {
    let elan_bin = settings.resolved_elan_bin();
    let path_env = std::env::var_os("PATH");
    is_lean_validator_ready_with(settings, &elan_bin, path_env.as_ref())
}

fn child_path_with_elan(settings: &Settings) -> OsString {
    let elan_bin = settings.resolved_elan_bin();
    let existing = std::env::var_os("PATH").unwrap_or_default();
    if elan_bin.exists() {
        let mut paths = vec![elan_bin];
        paths.extend(std::env::split_paths(&existing));
        std::env::join_paths(paths).unwrap_or(existing)
    } else {
        existing
    }
}

pub async fn validate_with_lean(
    estimate_input: &LeanEstimateInput,
    settings: &Settings,
) -> ValidationResult {
    let exe = settings.resolved_lean_exe();
    let project_dir = settings.resolved_lean_project_dir();
    let elan_bin = settings.resolved_elan_bin();

    let payload_bytes = match serde_json::to_vec(estimate_input) {
        Ok(b) => b,
        Err(exc) => {
            return ValidationResult {
                valid: false,
                exit_code: 1,
                lean_version: "4.36.0".to_string(),
                theorem_ref: "BuilderCost.validateEstimate_sound".to_string(),
                checked_invariants: Vec::new(),
                errors: vec![format!("Failed to serialize LeanEstimateInput: {exc}")],
                computed: None,
            };
        }
    };

    let mut cmd = if exe.is_file() {
        let mut c = process::tokio_command(&exe);
        c.arg("--stdin");
        if project_dir.exists() {
            c.current_dir(&project_dir);
        }
        c
    } else if let Some(found_exe) = find_lean_exe(&project_dir) {
        let mut c = process::tokio_command(&found_exe);
        c.arg("--stdin");
        if project_dir.exists() {
            c.current_dir(&project_dir);
        }
        c
    } else if project_dir.join("lakefile.toml").is_file() {
        let lake_prog = find_lake_exe(&elan_bin, std::env::var_os("PATH").as_ref())
            .map(|p| p.into_os_string())
            .unwrap_or_else(|| OsString::from("lake"));
        let mut c = process::tokio_command(lake_prog);
        c.args(["exe", "buildercost_validator", "--stdin"]);
        c.current_dir(&project_dir);
        c
    } else {
        return ValidationResult {
            valid: false,
            exit_code: 1,
            lean_version: "4.36.0".to_string(),
            theorem_ref: "BuilderCost.validateEstimate_sound".to_string(),
            checked_invariants: Vec::new(),
            errors: vec![format!(
                "Lean 4 validator binary not found at {}",
                exe.display()
            )],
            computed: None,
        };
    };

    cmd.env("PATH", child_path_with_elan(settings));
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(exc) => {
            return ValidationResult {
                valid: false,
                exit_code: 1,
                lean_version: "4.36.0".to_string(),
                theorem_ref: "BuilderCost.validateEstimate_sound".to_string(),
                checked_invariants: Vec::new(),
                errors: vec![format!("Failed to spawn Lean validator: {exc}")],
                computed: None,
            };
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&payload_bytes).await;
        let _ = stdin.shutdown().await;
    }

    let output = match tokio::time::timeout(Duration::from_secs(30), child.wait_with_output()).await
    {
        Ok(Ok(out)) => out,
        Ok(Err(exc)) => {
            return ValidationResult {
                valid: false,
                exit_code: 1,
                lean_version: "4.36.0".to_string(),
                theorem_ref: "BuilderCost.validateEstimate_sound".to_string(),
                checked_invariants: Vec::new(),
                errors: vec![format!("Failed waiting for Lean validator: {exc}")],
                computed: None,
            };
        }
        Err(_) => {
            return ValidationResult {
                valid: false,
                exit_code: 1,
                lean_version: "4.36.0".to_string(),
                theorem_ref: "BuilderCost.validateEstimate_sound".to_string(),
                checked_invariants: Vec::new(),
                errors: vec!["Lean validator timed out after 30s".to_string()],
                computed: None,
            };
        }
    };

    let rc = output.status.code().unwrap_or(1);
    let stdout_text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr_text = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if stdout_text.is_empty() {
        let detail = if stderr_text.is_empty() {
            "unknown error".to_string()
        } else {
            stderr_text
        };
        return ValidationResult {
            valid: false,
            exit_code: rc,
            lean_version: "4.36.0".to_string(),
            theorem_ref: "BuilderCost.validateEstimate_sound".to_string(),
            checked_invariants: Vec::new(),
            errors: vec![format!(
                "Lean validator produced no output (exit={rc}): {detail}"
            )],
            computed: None,
        };
    }

    match serde_json::from_str::<ValidationResult>(&stdout_text) {
        Ok(mut parsed) => {
            parsed.valid = parsed.valid && rc == 0;
            if parsed.lean_version.is_empty() {
                parsed.lean_version = "4.36.0".to_string();
            }
            if parsed.theorem_ref.is_empty() {
                parsed.theorem_ref = "BuilderCost.validateEstimate_sound".to_string();
            }
            parsed
        }
        Err(exc) => {
            let preview: String = stdout_text.chars().take(300).collect();
            ValidationResult {
                valid: false,
                exit_code: rc,
                lean_version: "4.36.0".to_string(),
                theorem_ref: "BuilderCost.validateEstimate_sound".to_string(),
                checked_invariants: Vec::new(),
                errors: vec![format!(
                    "Malformed JSON from Lean validator: {exc}; stdout={preview}"
                )],
                computed: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schemas::{LeanComponentInput, LeanLaborInput};

    fn sample_valid_lean_input() -> LeanEstimateInput {
        LeanEstimateInput {
            footprint_sqft_milli: 1_400_000,
            conditioned_sqft_milli: 2_400_000,
            stories: 2,
            material_multiplier_bps: 9800,
            labor_multiplier_bps: 9500,
            overhead_bps: 1000,
            material_adjusted_total_cents: 200_160,
            labor_adjusted_total_cents: 1_280_000,
            subtotal_adjusted_cents: 1_480_160,
            overhead_cents: 148_016,
            grand_total_cents: 1_628_176,
            components: vec![LeanComponentInput {
                name: "2x4 SPF Framing Lumber".into(),
                category: "framing".into(),
                unit: "stud".into(),
                qty_milli: 480_000,
                base_unit_cost_cents: 425,
                adjusted_unit_cost_cents: 417,
                adjusted_total_cents: 200_160,
            }],
            labor: vec![LeanLaborInput {
                trade: "Rough Carpentry & Framing".into(),
                hours_milli: 320_000,
                base_hourly_rate_cents: 4211,
                adjusted_hourly_rate_cents: 4000,
                adjusted_total_cents: 1_280_000,
            }],
        }
    }

    #[tokio::test]
    async fn lean_validator_binary_validates_and_rejects_tampered() {
        let settings = Settings::from_env();
        assert!(is_lean_validator_ready(&settings));
        assert!(
            settings.resolved_lean_exe().is_file(),
            "Expected compiled Lean validator binary at {}",
            settings.resolved_lean_exe().display()
        );

        let valid_input = sample_valid_lean_input();
        let res = validate_with_lean(&valid_input, &settings).await;
        assert!(res.valid, "Expected valid Lean result, got: {:?}", res.errors);
        assert_eq!(res.exit_code, 0);
        assert!(res.errors.is_empty());
        assert_eq!(
            res.computed.as_ref().map(|c| c.grand_total_cents),
            Some(1_628_176)
        );

        let mut tampered = valid_input.clone();
        tampered.grand_total_cents += 1;
        let bad = validate_with_lean(&tampered, &settings).await;
        assert!(!bad.valid);
        assert_eq!(bad.exit_code, 2);
        assert!(!bad.errors.is_empty());

        let mut dim_bad = valid_input.clone();
        dim_bad.stories = 1;
        dim_bad.footprint_sqft_milli = 500_000;
        dim_bad.conditioned_sqft_milli = 5_000_000;
        let bad2 = validate_with_lean(&dim_bad, &settings).await;
        assert!(!bad2.valid);
        assert_eq!(bad2.exit_code, 2);
    }

    #[test]
    fn missing_binary_and_missing_lake_returns_not_ready() {
        let tmp = std::env::temp_dir().join(format!(
            "bc_lean_ready_test_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let empty_elan = tmp.join("no_elan");
        std::fs::create_dir_all(&empty_elan).unwrap();

        let cfg = Settings {
            lean_project_dir: tmp.to_string_lossy().to_string(),
            lean_validator_exe: tmp
                .join("missing_validator.exe")
                .to_string_lossy()
                .to_string(),
            ..Settings::default()
        };

        // Empty project dir -> not ready
        assert!(!is_lean_validator_ready_with(&cfg, &empty_elan, None));
        assert!(!is_lean_validator_ready(&cfg));

        // Main.lean alone without compiled binary or lake -> MUST still return false
        std::fs::write(tmp.join("Main.lean"), "def main : IO Unit := pure ()\n").unwrap();
        assert!(
            !is_lean_validator_ready_with(&cfg, &empty_elan, None),
            "Main.lean without binary or discoverable lake must not report ready"
        );

        // When lake executable is actually discoverable alongside Main.lean -> ready
        let lake_name = if cfg!(windows) { "lake.exe" } else { "lake" };
        std::fs::write(empty_elan.join(lake_name), b"").unwrap();
        assert!(is_lean_validator_ready_with(&cfg, &empty_elan, None));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
