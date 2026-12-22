//! System tool inspection and auto-provisioning (`Lean 4` / `lake` validator, `Ollama` service
//! & models, plus native Rust descriptors for `python_env` & `node_frontend` JSON compatibility).
//! Mirrors `backend/app/tool_provisioner.py`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use reqwest::Client;

use crate::config::{Settings, detect_workspace_dir as default_workspace_dir, get_settings};
use crate::ollama_provisioner::{check_ollama_reachable, inspect_ollama, provision_ollama};
use crate::process::tokio_command as spawn_hidden_tokio_cmd;
use crate::schemas::{
    Lean4ToolStatus, NodeFrontendToolStatus, OllamaModelsToolStatus, OllamaServiceToolStatus,
    PythonEnvToolStatus, ToolsProvisionResponse, ToolsProvisionStatus, ToolsStatusResponse,
};

pub const ELAN_INIT_URL: &str = "https://win.elan.run/elan-init.exe";
pub const OLLAMA_SETUP_URL: &str = "https://ollama.com/download/OllamaSetup.exe";
pub const OLLAMA_MACOS_ZIP_URL: &str = "https://ollama.com/download/Ollama-darwin.zip";
pub const OLLAMA_LINUX_INSTALL_URL: &str = "https://ollama.com/install.sh";

#[derive(Debug, Clone)]
pub struct CommandResult {
    pub returncode: i32,
    pub stdout: String,
    pub stderr: String,
}

pub async fn run_cmd(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    path_override: Option<&str>,
    timeout_secs: f64,
) -> CommandResult {
    let mut cmd = spawn_hidden_tokio_cmd(program);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    if let Some(path_env) = path_override {
        cmd.env("PATH", path_env);
    }
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return CommandResult {
                returncode: 1,
                stdout: String::new(),
                stderr: format!("Failed to spawn '{program}': {e}"),
            };
        }
    };

    let dur = Duration::from_secs_f64(timeout_secs.max(1.0));
    match tokio::time::timeout(dur, child.wait_with_output()).await {
        Ok(Ok(out)) => CommandResult {
            returncode: out.status.code().unwrap_or(1),
            stdout: String::from_utf8_lossy(&out.stdout).trim().to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        },
        Ok(Err(e)) => CommandResult {
            returncode: 1,
            stdout: String::new(),
            stderr: format!("Command error for '{program}': {e}"),
        },
        Err(_) => CommandResult {
            returncode: 124,
            stdout: String::new(),
            stderr: format!("Command timed out after {timeout_secs}s"),
        },
    }
}

pub fn spawn_detached(program: &str, args: &[&str]) -> anyhow::Result<()> {
    let mut cmd = crate::process::command(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(crate::process::CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    let _child = cmd.spawn()?;
    Ok(())
}

pub fn default_which(name: &str, path_env: Option<&str>) -> Option<PathBuf> {
    let search_path = path_env
        .map(str::to_string)
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default();

    #[cfg(windows)]
    let exts: Vec<&str> = if !name.contains('.') {
        vec!["", ".exe", ".cmd", ".bat"]
    } else {
        vec![""]
    };
    #[cfg(not(windows))]
    let exts: Vec<&str> = vec![""];

    for dir in std::env::split_paths(&search_path) {
        for ext in &exts {
            let candidate = dir.join(format!("{name}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if name.eq_ignore_ascii_case("ollama") || name.eq_ignore_ascii_case("ollama.exe") {
        let mut candidates: Vec<PathBuf> = Vec::new();
        #[cfg(windows)]
        {
            if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
                if !local_app.is_empty() {
                    candidates.push(Path::new(&local_app).join("Programs").join("Ollama").join("ollama.exe"));
                    candidates.push(Path::new(&local_app).join("Ollama").join("ollama.exe"));
                }
            }
            let prog_files = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());
            candidates.push(Path::new(&prog_files).join("Ollama").join("ollama.exe"));

            let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
            let users_root = PathBuf::from(format!("{sys_drive}\\Users"));
            if users_root.is_dir() {
                if let Ok(entries) = std::fs::read_dir(&users_root) {
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if p.is_dir() {
                            candidates.push(
                                p.join("AppData")
                                    .join("Local")
                                    .join("Programs")
                                    .join("Ollama")
                                    .join("ollama.exe"),
                            );
                        }
                    }
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            candidates.push(PathBuf::from("/Applications/Ollama.app/Contents/Resources/ollama"));
            if let Ok(home) = std::env::var("HOME") {
                candidates.push(
                    PathBuf::from(home).join("Applications/Ollama.app/Contents/Resources/ollama"),
                );
            }
            candidates.push(PathBuf::from("/opt/homebrew/bin/ollama"));
            candidates.push(PathBuf::from("/usr/local/bin/ollama"));
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            candidates.push(PathBuf::from("/usr/local/bin/ollama"));
            candidates.push(PathBuf::from("/usr/bin/ollama"));
            if let Ok(home) = std::env::var("HOME") {
                candidates.push(PathBuf::from(home).join(".local/bin/ollama"));
            }
        }
        for cand in candidates {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    None
}

fn lean_env_path(settings: &Settings) -> String {
    let cur = std::env::var("PATH").unwrap_or_default();
    let elan_bin = settings.resolved_elan_bin();
    if elan_bin.exists() {
        let sep = if cfg!(windows) { ";" } else { ":" };
        if cur.is_empty() {
            elan_bin.to_string_lossy().to_string()
        } else {
            format!("{}{sep}{cur}", elan_bin.to_string_lossy())
        }
    } else {
        cur
    }
}

fn native_python_env_descriptor() -> PythonEnvToolStatus {
    PythonEnvToolStatus {
        ready: true,
        executable: std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "native-rust-core".to_string()),
        python_version: format!("native-rust-{}", env!("CARGO_PKG_VERSION")),
        missing_packages: Vec::new(),
    }
}

fn native_node_frontend_descriptor(ws: &Path) -> NodeFrontendToolStatus {
    let static_index_present = ws.join("frontend").join("public").join("index.html").is_file();
    let node_modules_present =
        ws.join("frontend").join("node_modules").join("express").is_dir() || static_index_present;
    NodeFrontendToolStatus {
        ready: true,
        node_version: "native-rust-static".to_string(),
        node_modules_present,
    }
}

async fn download_file(url: &str, dest: &Path) -> anyhow::Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(180))
        .build()?;
    let resp = client
        .get(url)
        .header("User-Agent", "BuilderCostProvisioner/1.0")
        .send()
        .await?
        .error_for_status()?;
    let bytes = resp.bytes().await?;
    let dest_owned = dest.to_path_buf();
    let bytes_vec = bytes.to_vec();
    tokio::task::spawn_blocking(move || {
        if let Some(parent) = dest_owned.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&dest_owned, &bytes_vec)
    })
    .await??;
    Ok(())
}

pub async fn inspect_all_tools(
    settings: Option<&Settings>,
    ollama_client: Option<&Client>,
    workspace_dir: Option<&Path>,
    verify_ollama_runner: bool,
    force_ollama_runner_probe: bool,
) -> ToolsStatusResponse {
    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };
    let ws = workspace_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(default_workspace_dir);

    let python_env = native_python_env_descriptor();
    let node_frontend = native_node_frontend_descriptor(&ws);

    let lean_path = lean_env_path(cfg);
    let lean_exe = default_which("lean", Some(&lean_path));
    let elan_installed = lean_exe.is_some();
    let mut lean_version = String::new();
    if let Some(ref exe) = lean_exe {
        static LEAN_VERSION_RE: OnceLock<Regex> = OnceLock::new();
        let re = LEAN_VERSION_RE.get_or_init(|| Regex::new(r"version\s+([0-9]+\.[0-9]+\.[0-9]+)").unwrap());
        let res = run_cmd(
            &exe.to_string_lossy(),
            &["--version"],
            None,
            Some(&lean_path),
            10.0,
        )
        .await;
        if res.returncode == 0 && !res.stdout.is_empty() {
            if let Some(caps) = re.captures(&res.stdout) {
                lean_version = caps[1].to_string();
            } else {
                lean_version = res.stdout.lines().next().unwrap_or("").trim().to_string();
            }
        }
    }

    let validator_exe = cfg.resolved_lean_exe();
    let validator_built = validator_exe.is_file();
    let lean4 = Lean4ToolStatus {
        ready: validator_built,
        elan_installed,
        lean_version,
        validator_binary_built: validator_built,
        binary_path: validator_exe.to_string_lossy().to_string(),
    };

    let ollama_exe = default_which("ollama", None);
    let (ollama_info, _) = inspect_ollama(
        Some(cfg),
        None,
        ollama_client,
        verify_ollama_runner,
        force_ollama_runner_probe,
    )
    .await;

    let ollama_service = OllamaServiceToolStatus {
        ready: ollama_info.reachable && ollama_info.runner_healthy,
        binary_found: ollama_exe.is_some(),
        reachable: ollama_info.reachable,
        base_url: ollama_info.base_url.clone(),
        runner_healthy: ollama_info.runner_healthy,
        runner_error: ollama_info.runner_error.clone(),
    };
    let ollama_models = OllamaModelsToolStatus {
        ready: ollama_info.reachable
            && ollama_info.runner_healthy
            && ollama_info.missing_required_roles.is_empty(),
        selected_vision_model: ollama_info.selected_vision_model.clone(),
        selected_reasoning_model: ollama_info.selected_reasoning_model.clone(),
        selected_search_model: ollama_info.selected_search_model.clone(),
        missing_required_roles: ollama_info.missing_required_roles.clone(),
    };

    let overall_ready = python_env.ready
        && node_frontend.ready
        && lean4.ready
        && ollama_service.ready
        && ollama_models.ready;

    ToolsStatusResponse {
        overall_ready,
        python_env,
        node_frontend,
        lean4,
        ollama_service,
        ollama_models,
    }
}

pub async fn ensure_lean_binary_built(
    settings: Option<&Settings>,
    auto_install: bool,
) -> (bool, Vec<String>, Vec<String>) {
    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };
    let mut actions = Vec::new();
    let mut errors = Vec::new();

    let exe = cfg.resolved_lean_exe();
    if exe.is_file() {
        return (true, actions, errors);
    }

    let mut lean_path = lean_env_path(cfg);
    let mut lake_exe = default_which("lake", Some(&lean_path));
    if lake_exe.is_none() && auto_install {
        let tmp_dir = std::env::temp_dir().join(format!("buildercost_elan_{}", uuid::Uuid::new_v4()));
        let installer = tmp_dir.join("elan-init.exe");
        match download_file(ELAN_INIT_URL, &installer).await {
            Ok(()) => {
                let res = run_cmd(
                    &installer.to_string_lossy(),
                    &["-y", "--default-toolchain", "leanprover/lean4:v4.36.0"],
                    None,
                    Some(&lean_path),
                    180.0,
                )
                .await;
                if res.returncode == 0 {
                    actions.push("Installed Lean 4 toolchain via elan-init".to_string());
                    lean_path = lean_env_path(cfg);
                    lake_exe = default_which("lake", Some(&lean_path));
                } else {
                    let msg = if !res.stderr.is_empty() { res.stderr } else { res.stdout };
                    errors.push(format!("elan-init failed (exit {}): {msg}", res.returncode));
                }
            }
            Err(e) => {
                errors.push(format!("Failed to install Lean 4 via elan: {e}"));
            }
        }
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    let Some(lake) = lake_exe else {
        if errors.is_empty() {
            errors.push("Lean 4 / Lake CLI not found and auto_install is disabled or failed.".to_string());
        }
        return (false, actions, errors);
    };

    let project_dir = cfg.resolved_lean_project_dir();
    if !project_dir.join("lakefile.toml").is_file() {
        errors.push(format!(
            "Lean project directory missing lakefile.toml at {}",
            project_dir.display()
        ));
        return (false, actions, errors);
    }

    let res = run_cmd(
        &lake.to_string_lossy(),
        &["build"],
        Some(&project_dir),
        Some(&lean_path),
        240.0,
    )
    .await;
    if res.returncode == 0 && exe.is_file() {
        actions.push("Built Lean 4 validator binary via lake build".to_string());
        return (true, actions, errors);
    }
    let detail = if !res.stderr.is_empty() { res.stderr } else { res.stdout };
    errors.push(format!("lake build failed (exit {}): {detail}", res.returncode));
    (false, actions, errors)
}

pub async fn ensure_ollama_service_running(
    settings: Option<&Settings>,
    auto_install: bool,
    auto_start: bool,
    ollama_client: Option<&Client>,
    poll_attempts: usize,
    poll_interval_seconds: f64,
    install_wait_attempts: usize,
) -> (bool, Vec<String>, Vec<String>) {
    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };
    let mut actions = Vec::new();
    let mut errors = Vec::new();

    if check_ollama_reachable(Some(cfg), ollama_client).await {
        return (true, actions, errors);
    }

    let mut ollama_exe = default_which("ollama", None);
    if ollama_exe.is_none() && auto_install {
        let mut installed_ok = false;
        if cfg!(windows) {
            if let Some(winget_exe) = default_which("winget", None) {
                let res = run_cmd(
                    &winget_exe.to_string_lossy(),
                    &[
                        "install",
                        "-e",
                        "--id",
                        "Ollama.Ollama",
                        "--silent",
                        "--accept-package-agreements",
                        "--accept-source-agreements",
                    ],
                    None,
                    None,
                    420.0,
                )
                .await;
                if res.returncode == 0 {
                    actions.push("Installed Ollama via winget".to_string());
                    installed_ok = true;
                }
            }
            if !installed_ok {
                let tmp_dir = std::env::temp_dir().join(format!("buildercost_ollama_{}", uuid::Uuid::new_v4()));
                let setup_exe = tmp_dir.join("OllamaSetup.exe");
                match download_file(OLLAMA_SETUP_URL, &setup_exe).await {
                    Ok(()) => {
                        let res = run_cmd(
                            &setup_exe.to_string_lossy(),
                            &["/VERYSILENT", "/NORESTART"],
                            None,
                            None,
                            420.0,
                        )
                        .await;
                        if res.returncode == 0 {
                            actions.push("Installed Ollama via OllamaSetup.exe".to_string());
                        } else {
                            let detail = if !res.stderr.is_empty() { res.stderr } else { res.stdout };
                            errors.push(format!("OllamaSetup.exe failed (exit {}): {detail}", res.returncode));
                        }
                    }
                    Err(e) => {
                        errors.push(format!("Failed to download/install Ollama: {e}"));
                    }
                }
                let _ = std::fs::remove_dir_all(&tmp_dir);
            }
        } else {
            let tmp_dir = std::env::temp_dir().join(format!("buildercost_ollama_{}", uuid::Uuid::new_v4()));
            let install_sh = tmp_dir.join("ollama-install.sh");
            match download_file(OLLAMA_LINUX_INSTALL_URL, &install_sh).await {
                Ok(()) => {
                    let sh = default_which("sh", None).unwrap_or_else(|| PathBuf::from("/bin/sh"));
                    let res = run_cmd(
                        &sh.to_string_lossy(),
                        &[&install_sh.to_string_lossy()],
                        None,
                        None,
                        420.0,
                    )
                    .await;
                    if res.returncode == 0 {
                        actions.push("Installed Ollama via ollama.com/install.sh".to_string());
                    } else {
                        let detail = if !res.stderr.is_empty() { res.stderr } else { res.stdout };
                        errors.push(format!("Ollama Linux install.sh failed (exit {}): {detail}", res.returncode));
                    }
                }
                Err(e) => {
                    errors.push(format!("Failed to download/install Ollama: {e}"));
                }
            }
            let _ = std::fs::remove_dir_all(&tmp_dir);
        }

        for _ in 0..install_wait_attempts.max(1) {
            if check_ollama_reachable(Some(cfg), ollama_client).await {
                return (true, actions, errors);
            }
            ollama_exe = default_which("ollama", None);
            if ollama_exe.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_secs_f64(poll_interval_seconds)).await;
        }
    }

    if check_ollama_reachable(Some(cfg), ollama_client).await {
        return (true, actions, errors);
    }

    let Some(exe) = ollama_exe else {
        if errors.is_empty() {
            errors.push("Ollama CLI binary not found.".to_string());
        }
        return (false, actions, errors);
    };

    if auto_start {
        match spawn_detached(&exe.to_string_lossy(), &["serve"]) {
            Ok(()) => {
                actions.push("Started local Ollama server (ollama serve)".to_string());
            }
            Err(e) => {
                errors.push(format!("Failed to start ollama serve: {e}"));
                return (false, actions, errors);
            }
        }
        for _ in 0..poll_attempts.max(1) {
            if check_ollama_reachable(Some(cfg), ollama_client).await {
                return (true, actions, errors);
            }
            tokio::time::sleep(Duration::from_secs_f64(poll_interval_seconds)).await;
        }
        errors.push(format!(
            "Ollama service did not become reachable at {} after startup.",
            cfg.ollama_base_url
        ));
    }

    (false, actions, errors)
}

#[allow(clippy::too_many_arguments)]
pub async fn provision_all_tools(
    auto_install: bool,
    auto_start_ollama: bool,
    auto_pull_models: bool,
    build_lean: bool,
    settings: Option<&Settings>,
    ollama_client: Option<&Client>,
    workspace_dir: Option<&Path>,
    poll_attempts: usize,
    poll_interval_seconds: f64,
) -> ToolsProvisionResponse {
    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };
    let ws = workspace_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(default_workspace_dir);

    let mut actions_taken = Vec::new();
    let mut errors = Vec::new();

    let initial = inspect_all_tools(Some(cfg), ollama_client, Some(&ws), false, false).await;

    if build_lean && !initial.lean4.ready {
        let (_, lean_actions, lean_errors) = ensure_lean_binary_built(Some(cfg), auto_install).await;
        actions_taken.extend(lean_actions);
        errors.extend(lean_errors);
    }

    let mut ollama_reachable = initial.ollama_service.reachable;
    if !ollama_reachable && (auto_install || auto_start_ollama) {
        let (ok, ol_actions, ol_errors) = ensure_ollama_service_running(
            Some(cfg),
            auto_install,
            auto_start_ollama,
            ollama_client,
            poll_attempts,
            poll_interval_seconds,
            16,
        )
        .await;
        ollama_reachable = ok;
        actions_taken.extend(ol_actions);
        errors.extend(ol_errors);
    }

    if auto_pull_models && ollama_reachable {
        let prov_res =
            provision_ollama(None, None, None, true, false, false, Some(cfg), None, ollama_client)
                .await;
        for pulled in prov_res.pulled_models {
            actions_taken.push(format!("Pulled Ollama model '{pulled}'"));
        }
    }

    let refreshed = inspect_all_tools(Some(cfg), ollama_client, Some(&ws), true, true).await;
    if refreshed.ollama_service.reachable && !refreshed.ollama_service.runner_healthy {
        let err_msg = if refreshed.ollama_service.runner_error.is_empty() {
            "Ollama inference runner failed live health probe.".to_string()
        } else {
            refreshed.ollama_service.runner_error.clone()
        };
        if !errors.contains(&err_msg) {
            errors.push(err_msg);
        }
    }

    let status = if refreshed.overall_ready && errors.is_empty() {
        if actions_taken.is_empty() {
            ToolsProvisionStatus::Ready
        } else {
            ToolsProvisionStatus::Provisioned
        }
    } else {
        ToolsProvisionStatus::Partial
    };

    ToolsProvisionResponse {
        status,
        actions_taken,
        errors,
        tools_status: refreshed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_descriptors_preserve_expected_keys() {
        let py = native_python_env_descriptor();
        assert!(py.ready);
        assert!(py.missing_packages.is_empty());

        let ws = default_workspace_dir();
        let node = native_node_frontend_descriptor(&ws);
        assert!(node.ready);
    }
}
