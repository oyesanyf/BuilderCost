//! System tool inspection and auto-provisioning (`Lean 4` / `lake` validator, `Ollama` service
//! & models, plus native Rust descriptors for `python_env` & `node_frontend` JSON compatibility).
//! Mirrors `backend/app/tool_provisioner.py`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use reqwest::Client;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, Signal, System};

use crate::config::{Settings, detect_workspace_dir as default_workspace_dir, get_settings};
use crate::ollama_provisioner::{
    check_ollama_reachable, clear_ollama_runner_health_cache, inspect_ollama,
    is_deterministic_runner_failure, provision_ollama,
};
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
    spawn_detached_with_env(program, args, &[])
}

pub fn spawn_detached_with_env(
    program: &str,
    args: &[&str],
    extra_env: &[(&str, &str)],
) -> anyhow::Result<()> {
    let mut cmd = crate::process::command(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(crate::process::CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    let _child = cmd.spawn()?;
    Ok(())
}

/// True only when `base_url` targets local loopback (`127.0.0.1`, `localhost`, or `[::1]`).
pub fn is_local_ollama_base_url(base_url: &str) -> bool {
    let trimmed = base_url.trim();
    let rest = if let Some(r) = trimmed.strip_prefix("http://") {
        r
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        r
    } else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        match stripped.find(']') {
            Some(end) => &stripped[..end],
            None => return false,
        }
    } else if let Some((h, _)) = authority.rsplit_once(':') {
        h
    } else {
        authority
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

/// Infer the owning user's `.ollama/models` directory from `ollama_exe` so a Windows Service
/// (`LocalSystem`) restarting `ollama serve` preserves access to per-user downloaded models.
pub fn infer_ollama_models_dir(ollama_exe: &Path) -> Option<PathBuf> {
    if let Ok(env_models) = std::env::var("OLLAMA_MODELS") {
        let trimmed = env_models.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    for ancestor in ollama_exe.ancestors() {
        let is_app_data = ancestor
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("AppData"));
        if is_app_data {
            if let Some(user_home) = ancestor.parent() {
                let models_dir = user_home.join(".ollama").join("models");
                if models_dir.is_dir() {
                    return Some(models_dir);
                }
            }
        }
    }
    None
}

/// Check whether a target executable path is unlocked for writing (or absent).
pub fn is_file_unlocked_for_write(path: &Path) -> bool {
    if !path.exists() {
        return true;
    }
    std::fs::OpenOptions::new().write(true).open(path).is_ok()
}

/// Build the official silent Inno Setup arguments for `OllamaSetup.exe`.
pub fn build_ollama_setup_silent_args(install_dir: Option<&Path>) -> Vec<String> {
    let mut args = vec![
        "/CLOSEAPPLICATIONS".to_string(),
        "/FORCECLOSEAPPLICATIONS".to_string(),
        "/SP".to_string(),
        "/NOCANCEL".to_string(),
        "/VERYSILENT".to_string(),
        "/SUPPRESSMSGBOXES".to_string(),
        "/NORESTART".to_string(),
    ];
    if let Some(dir) = install_dir {
        args.push(format!("/DIR={}", dir.display()));
    }
    args
}

fn is_ollama_process_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    matches!(
        low.as_str(),
        "ollama"
            | "ollama.exe"
            | "ollama app.exe"
            | "ollama_llama_server"
            | "ollama_llama_server.exe"
            | "llama-server"
            | "llama-server.exe"
    )
}

fn count_running_ollama_processes() -> usize {
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing().with_processes(ProcessRefreshKind::nothing()),
    );
    sys.refresh_processes(ProcessesToUpdate::All, true);
    sys.processes()
        .values()
        .filter(|p| is_ollama_process_name(&p.name().to_string_lossy()))
        .count()
}

fn signal_ollama_processes(graceful: bool) -> usize {
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing().with_processes(ProcessRefreshKind::nothing()),
    );
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let mut matched = 0usize;
    for proc in sys.processes().values() {
        if is_ollama_process_name(&proc.name().to_string_lossy()) {
            matched += 1;
            if graceful {
                let _ = proc.kill_with(Signal::Term);
            } else {
                let _ = proc.kill();
            }
        }
    }
    matched
}

/// Gracefully stop running Ollama processes first, then force-unlock any remaining file locks
/// (`ollama app.exe`, `ollama.exe`, `llama-server.exe`, `ollama_llama_server.exe`) using native
/// Rust `sysinfo` process handles so `OllamaSetup.exe` never hits RestartManager file locks.
pub async fn gracefully_stop_and_unlock_ollama(existing_exe: Option<&Path>) -> bool {
    if cfg!(windows) {
        // Phase 1: Graceful stop via SCM (if registered as a service) + SIGTERM/WM_CLOSE signal.
        let _ = run_cmd("sc", &["stop", "Ollama"], None, None, 10.0).await;
    }
    let _ = signal_ollama_processes(true);
    for _ in 0..6 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let unlocked = existing_exe.is_none_or(is_file_unlocked_for_write);
        if unlocked && count_running_ollama_processes() == 0 {
            return true;
        }
    }

    // Phase 2: Force-unlock any lingering locked processes holding executable/DLL handles.
    let _ = signal_ollama_processes(false);
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let unlocked = existing_exe.is_none_or(is_file_unlocked_for_write);
        if unlocked && count_running_ollama_processes() == 0 {
            return true;
        }
    }
    existing_exe.is_none_or(is_file_unlocked_for_write)
}

/// Find a valid cached `OllamaSetup.exe` (>1 MB) alongside an existing Windows Ollama install.
pub fn find_cached_ollama_setup_exe(ollama_exe: Option<&Path>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(exe) = ollama_exe {
        for ancestor in exe.ancestors() {
            let is_local = ancestor
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("Local"));
            if is_local {
                candidates.push(ancestor.join("Ollama").join("OllamaSetup.exe"));
                break;
            }
        }
    }
    if cfg!(windows) {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            if !local_app.trim().is_empty() {
                candidates.push(Path::new(&local_app).join("Ollama").join("OllamaSetup.exe"));
            }
        }
        let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
        let users_root = PathBuf::from(format!(r"{sys_drive}\Users"));
        if let Ok(entries) = std::fs::read_dir(&users_root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    candidates.push(p.join("AppData").join("Local").join("Ollama").join("OllamaSetup.exe"));
                }
            }
        }
    }
    candidates.into_iter().find(|p| {
        p.is_file()
            && std::fs::metadata(p)
                .map(|m| m.len() >= 1_000_000)
                .unwrap_or(false)
    })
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
                let mut temp_dir_to_clean: Option<PathBuf> = None;
                let setup_exe_res: anyhow::Result<PathBuf> =
                    if let Some(cached) = find_cached_ollama_setup_exe(None) {
                        Ok(cached)
                    } else {
                        let tmp_dir = std::env::temp_dir()
                            .join(format!("buildercost_ollama_{}", uuid::Uuid::new_v4()));
                        let dest = tmp_dir.join("OllamaSetup.exe");
                        match download_file(OLLAMA_SETUP_URL, &dest).await {
                            Ok(()) => {
                                temp_dir_to_clean = Some(tmp_dir);
                                Ok(dest)
                            }
                            Err(e) => {
                                let _ = std::fs::remove_dir_all(&tmp_dir);
                                Err(e)
                            }
                        }
                    };
                match setup_exe_res {
                    Ok(setup_exe) => {
                        let running_as_system = std::env::var("USERPROFILE")
                            .map(|p| p.to_ascii_lowercase().contains("systemprofile"))
                            .unwrap_or(false);
                        let target_dir = if running_as_system {
                            let pf = std::env::var("ProgramFiles")
                                .unwrap_or_else(|_| r"C:\Program Files".to_string());
                            Some(PathBuf::from(pf).join("Ollama"))
                        } else {
                            None
                        };
                        let args = build_ollama_setup_silent_args(target_dir.as_deref());
                        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
                        let res =
                            run_cmd(&setup_exe.to_string_lossy(), &arg_refs, None, None, 420.0)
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
                if let Some(ref tmp) = temp_dir_to_clean {
                    let _ = std::fs::remove_dir_all(tmp);
                }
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
        let models_env_val = infer_ollama_models_dir(&exe).map(|p| p.to_string_lossy().into_owned());
        let extra_env: Vec<(&str, &str)> = models_env_val
            .as_deref()
            .map(|v| vec![("OLLAMA_MODELS", v)])
            .unwrap_or_default();
        match spawn_detached_with_env(&exe.to_string_lossy(), &["serve"], &extra_env) {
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

/// Self-heal a deterministically damaged local Ollama runner (for example, `llama-server binary
/// not found` after an interrupted Inno Setup auto-update while `ollama.exe` was locked).
/// Invoked ONLY when the user explicitly requests `Auto-Provision All Tools` (`auto_install=true`).
pub async fn repair_ollama_runner(
    settings: Option<&Settings>,
    ollama_client: Option<&Client>,
    poll_attempts: usize,
    poll_interval_seconds: f64,
) -> (bool, Vec<String>, Vec<String>) {
    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };
    let mut actions = Vec::new();
    let mut errors = Vec::new();

    if !is_local_ollama_base_url(&cfg.ollama_base_url) {
        return (false, actions, errors);
    }

    if cfg!(windows) {
        let existing_exe = default_which("ollama", None);
        let install_dir = existing_exe
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let models_dir = existing_exe.as_deref().and_then(infer_ollama_models_dir);

        // 1. Gracefully stop and unlock all Ollama processes/handles before running Inno Setup.
        let unlocked = gracefully_stop_and_unlock_ollama(existing_exe.as_deref()).await;
        if unlocked {
            actions.push("Gracefully stopped and unlocked Ollama processes".to_string());
        }

        // 2. Reuse cached OllamaSetup.exe if available, otherwise download official installer.
        let mut temp_dir_to_clean: Option<PathBuf> = None;
        let setup_exe = if let Some(cached) = find_cached_ollama_setup_exe(existing_exe.as_deref())
        {
            cached
        } else {
            let tmp_dir = std::env::temp_dir()
                .join(format!("buildercost_ollama_repair_{}", uuid::Uuid::new_v4()));
            let dest = tmp_dir.join("OllamaSetup.exe");
            match download_file(OLLAMA_SETUP_URL, &dest).await {
                Ok(()) => {
                    temp_dir_to_clean = Some(tmp_dir);
                    dest
                }
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&tmp_dir);
                    errors.push(format!("Failed downloading OllamaSetup.exe to repair runner: {e}"));
                    return (false, actions, errors);
                }
            }
        };

        // 3. Reinstall into the exact existing install directory so lib\ollama\llama-server.exe
        // is restored even when running under the BuilderCostStudio LocalSystem Windows Service.
        let args = build_ollama_setup_silent_args(install_dir.as_deref());
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let res = run_cmd(&setup_exe.to_string_lossy(), &arg_refs, None, None, 420.0).await;
        if let Some(ref tmp) = temp_dir_to_clean {
            let _ = std::fs::remove_dir_all(tmp);
        }
        if res.returncode != 0 {
            let detail = if !res.stderr.is_empty() {
                res.stderr
            } else {
                res.stdout
            };
            errors.push(format!(
                "Ollama runner repair via OllamaSetup.exe failed (exit {}): {detail}",
                res.returncode
            ));
            return (false, actions, errors);
        }

        clear_ollama_runner_health_cache(Some(&cfg.ollama_base_url));

        // 4. Restart ollama serve detached (preserving OLLAMA_MODELS) if not already listening.
        let mut reachable = false;
        for _ in 0..4 {
            if check_ollama_reachable(Some(cfg), ollama_client).await {
                reachable = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if !reachable {
            let repaired_exe = install_dir
                .as_ref()
                .map(|d| d.join("ollama.exe"))
                .filter(|p| p.is_file())
                .or_else(|| default_which("ollama", None));
            if let Some(exe) = repaired_exe {
                let models_env_val = models_dir
                    .or_else(|| infer_ollama_models_dir(&exe))
                    .map(|p| p.to_string_lossy().into_owned());
                let extra_env: Vec<(&str, &str)> = models_env_val
                    .as_deref()
                    .map(|v| vec![("OLLAMA_MODELS", v)])
                    .unwrap_or_default();
                if let Err(e) =
                    spawn_detached_with_env(&exe.to_string_lossy(), &["serve"], &extra_env)
                {
                    errors.push(format!("Repaired Ollama installer, but failed restarting ollama serve: {e}"));
                    return (false, actions, errors);
                }
                for _ in 0..poll_attempts.max(1) {
                    if check_ollama_reachable(Some(cfg), ollama_client).await {
                        reachable = true;
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs_f64(poll_interval_seconds)).await;
                }
            }
        }

        if reachable {
            let dir_note = install_dir
                .as_ref()
                .map(|d| format!(" in {}", d.display()))
                .unwrap_or_default();
            actions.push(format!(
                "Repaired damaged Ollama inference runner via OllamaSetup.exe{dir_note} and restarted ollama serve"
            ));
            return (true, actions, errors);
        }

        errors.push(format!(
            "OllamaSetup.exe completed, but Ollama did not become reachable at {} afterward.",
            cfg.ollama_base_url
        ));
        return (false, actions, errors);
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

    let mut refreshed = inspect_all_tools(Some(cfg), ollama_client, Some(&ws), true, true).await;

    // Self-heal deterministically broken local Ollama runner (e.g. missing llama-server.exe)
    // when the user explicitly invokes Auto-Provision All Tools (auto_install=true).
    if auto_install
        && refreshed.ollama_service.reachable
        && !refreshed.ollama_service.runner_healthy
        && is_deterministic_runner_failure(&refreshed.ollama_service.runner_error)
        && is_local_ollama_base_url(&cfg.ollama_base_url)
    {
        let (_repaired, repair_actions, repair_errors) =
            repair_ollama_runner(Some(cfg), ollama_client, poll_attempts, poll_interval_seconds)
                .await;
        actions_taken.extend(repair_actions);
        errors.extend(repair_errors);
        refreshed = inspect_all_tools(Some(cfg), ollama_client, Some(&ws), true, true).await;
    }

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

    #[test]
    fn local_ollama_url_and_models_dir_and_cached_setup_helpers() {
        assert!(is_local_ollama_base_url("http://127.0.0.1:11434"));
        assert!(is_local_ollama_base_url("http://localhost:11434/"));
        assert!(is_local_ollama_base_url("http://[::1]:11434"));
        assert!(!is_local_ollama_base_url("https://ollama.example.com:11434"));
        assert!(!is_local_ollama_base_url("http://10.0.0.5:11434"));

        let tmp = std::env::temp_dir().join(format!(
            "bc_ollama_repair_test_{}",
            uuid::Uuid::new_v4()
        ));
        let user_root = tmp.join("Users").join("tester");
        let ollama_exe = user_root
            .join("AppData")
            .join("Local")
            .join("Programs")
            .join("Ollama")
            .join("ollama.exe");
        let models_dir = user_root.join(".ollama").join("models");
        let setup_exe = user_root
            .join("AppData")
            .join("Local")
            .join("Ollama")
            .join("OllamaSetup.exe");
        std::fs::create_dir_all(ollama_exe.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&models_dir).unwrap();
        std::fs::create_dir_all(setup_exe.parent().unwrap()).unwrap();
        std::fs::write(&ollama_exe, b"stub").unwrap();
        std::fs::write(&setup_exe, vec![0_u8; 1_050_000]).unwrap();

        if std::env::var("OLLAMA_MODELS")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .is_none()
        {
            assert_eq!(infer_ollama_models_dir(&ollama_exe), Some(models_dir));
        }
        assert_eq!(find_cached_ollama_setup_exe(Some(&ollama_exe)), Some(setup_exe));
        assert!(is_file_unlocked_for_write(&ollama_exe));
        assert!(is_file_unlocked_for_write(&user_root.join("nonexistent.exe")));
        assert!(is_ollama_process_name("ollama.exe"));
        assert!(is_ollama_process_name("Ollama App.exe"));
        assert!(is_ollama_process_name("llama-server.exe"));
        assert!(!is_ollama_process_name("explorer.exe"));

        let args = build_ollama_setup_silent_args(Some(ollama_exe.parent().unwrap()));
        assert!(args.iter().any(|a| a == "/VERYSILENT"));
        assert!(args.iter().any(|a| a == "/NORESTART"));
        assert!(args.iter().any(|a| a == "/CLOSEAPPLICATIONS"));
        assert!(args.iter().any(|a| a == "/FORCECLOSEAPPLICATIONS"));
        assert!(args.iter().any(|a| a.starts_with("/DIR=")));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
