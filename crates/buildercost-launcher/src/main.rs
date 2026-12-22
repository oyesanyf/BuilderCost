#![cfg_attr(windows, windows_subsystem = "windows")]

mod logging;
mod runtime;
mod service;
mod win_util;

use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;

use clap::Parser;
use serde_json::json;
use tokio::sync::watch;

use buildercost_core::config::Settings;
use buildercost_server::{has_static_ui, resolve_frontend_dir};

use crate::logging::ServiceLogger;
use crate::runtime::{
    open_browser_when_ready, read_runtime_frontend_url, resolve_install_dir,
    resolve_program_data_dir, resolve_runtime_candidates, resolve_runtime_file,
    resolve_user_local_app_dir, WINDOWS_SERVICE_NAME,
};
use crate::service::{
    dispatch_windows_service, query_windows_service_status, resolve_log_dir,
    run_embedded_server_blocking, start_windows_service_via_scm, ServerLaunchConfig,
};
use crate::win_util::{uninstall_legacy_per_user_msi, write_console_line, write_console_text};

#[derive(Debug, Parser)]
#[command(
    name = "BuilderCostService",
    version,
    about = "BuilderCost Studio — Native Rust Windows Service & Dual-Port Web UI Launcher"
)]
struct CliArgs {
    #[arg(long, default_value = "127.0.0.1")]
    host: String,

    #[arg(long)]
    backend_port: Option<u16>,

    #[arg(long)]
    frontend_port: Option<u16>,

    #[arg(long)]
    strict_ports: bool,

    #[arg(long)]
    ollama_url: Option<String>,

    #[arg(long, overrides_with = "no_open")]
    open: bool,

    #[arg(long, overrides_with = "open")]
    no_open: bool,

    #[arg(long)]
    no_provision_models: bool,

    #[arg(long)]
    check_only: bool,

    #[arg(long)]
    service: bool,

    #[arg(long)]
    runtime_file: Option<String>,

    #[arg(long)]
    open_browser: bool,

    #[arg(long)]
    console: bool,

    #[arg(long)]
    service_status: bool,

    #[arg(long)]
    uninstall_legacy_per_user: bool,

    #[arg(long, default_value_t = 180)]
    wait_seconds: u64,

    #[arg(long)]
    no_wait_if_stopped: bool,

    #[arg(long, default_value_t = 0)]
    exit_after_seconds: u64,

    #[arg(long)]
    url: Option<String>,

    #[arg(long)]
    launch_shortcut: bool,
}

impl CliArgs {
    fn resolved_backend_port(&self) -> u16 {
        self.backend_port
            .or_else(|| {
                std::env::var("BACKEND_PORT")
                    .ok()
                    .and_then(|v| v.trim().parse().ok())
            })
            .unwrap_or(8000)
    }

    fn resolved_frontend_port(&self) -> u16 {
        self.frontend_port
            .or_else(|| {
                std::env::var("FRONTEND_PORT")
                    .ok()
                    .and_then(|v| v.trim().parse().ok())
            })
            .unwrap_or(3000)
    }

    fn resolved_ollama_url(&self) -> String {
        self.ollama_url
            .clone()
            .or_else(|| {
                std::env::var("OLLAMA_BASE_URL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or_else(|| "http://127.0.0.1:11434".to_string())
    }

    fn resolved_runtime_file(&self) -> String {
        self.runtime_file
            .clone()
            .or_else(|| std::env::var("BUILDERCOST_RUNTIME_FILE").ok())
            .unwrap_or_default()
    }

    fn effective_open_browser(&self) -> bool {
        if self.no_open || self.service {
            false
        } else {
            self.open || !self.console
        }
    }

    fn to_server_config(&self, service_mode: bool) -> ServerLaunchConfig {
        ServerLaunchConfig {
            host: self.host.clone(),
            backend_port: self.resolved_backend_port(),
            frontend_port: self.resolved_frontend_port(),
            strict_ports: self.strict_ports,
            ollama_url: self.resolved_ollama_url(),
            open_browser: !service_mode && !self.no_open && (self.open || self.console),
            no_provision_models: self.no_provision_models,
            service_mode,
            runtime_file: self.resolved_runtime_file(),
            exit_after_seconds: self.exit_after_seconds,
            data_dir_override: None,
        }
    }
}

pub fn build_check_only_report(
    install_dir: &Path,
    program_data_dir: &Path,
    runtime_file_override: Option<&Path>,
) -> (serde_json::Value, bool) {
    let mut settings = Settings::from_env();
    settings.workspace_dir = install_dir.to_path_buf();
    let frontend_dir = resolve_frontend_dir(&settings);
    let lean_exe = settings.resolved_lean_exe();
    let svc_status = query_windows_service_status();

    let live_url = runtime_file_override
        .and_then(read_runtime_frontend_url)
        .or_else(|| {
            resolve_runtime_candidates()
                .iter()
                .find_map(|p| read_runtime_frontend_url(p))
        });

    let ui_ready = install_dir.is_dir() && has_static_ui(&frontend_dir);

    let payload = json!({
        "service_name": WINDOWS_SERVICE_NAME,
        "service_status": svc_status,
        "install_dir": install_dir.to_string_lossy(),
        "program_data_dir": program_data_dir.to_string_lossy(),
        "rust_native": true,
        "server_embedded": true,
        "lean_exe_exists": lean_exe.is_file(),
        "runtime_frontend_url": live_url,
        "no_python_venv_required": true,
    });
    (payload, ui_ready)
}

fn run_check_only(args: &CliArgs) -> i32 {
    let install_dir = resolve_install_dir();
    let program_data = resolve_program_data_dir();
    let rt_override = resolve_runtime_file(&args.resolved_runtime_file(), false);
    let (payload, ok) = build_check_only_report(&install_dir, &program_data, rt_override.as_deref());
    let pretty = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    write_console_line(&pretty, false);
    if ok { 0 } else { 1 }
}

fn run_console_mode(args: &CliArgs) -> i32 {
    let open = !args.no_open;
    let mut cfg = args.to_server_config(false);
    cfg.open_browser = open;
    let logger = Arc::new(ServiceLogger::new(resolve_log_dir(false), true));
    let (tx, rx) = watch::channel(false);

    let tx_ctrlc = tx.clone();
    std::thread::spawn(move || {
        if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            rt.block_on(async move {
                let _ = tokio::signal::ctrl_c().await;
                let _ = tx_ctrlc.send(true);
            });
        }
    });

    match run_embedded_server_blocking(cfg, logger, rx) {
        Ok(()) => 0,
        Err(e) => {
            write_console_line(&format!("[BuilderCost:ERROR] {e}"), true);
            1
        }
    }
}

/// Exact 3-step shortcut fallback matching `Launch-BuilderCost.cmd` with zero DOS popups:
/// 1. Running service / live `/healthz` -> open browser
/// 2. Stopped Windows Service -> `StartService` via SCM & wait -> open browser
/// 3. Non-admin / SCM unavailable -> detached user-space `BuilderCostService.exe --console --no-open`
///    with `BUILDERCOST_DATA_DIR=%LOCALAPPDATA%\BuilderCostStudio\data`, wait for `/healthz`, open browser.
fn run_launch_shortcut(args: &CliArgs) -> i32 {
    // Step 1: Check already-running service or local user instance.
    let rc1 = open_browser_when_ready(
        8,
        true,
        args.url.as_deref(),
        query_windows_service_status,
    );
    if rc1 == 0 {
        return 0;
    }

    // Step 2: Try starting Windows Service via SCM.
    let st = query_windows_service_status();
    if !st.eq_ignore_ascii_case("NotInstalled") && start_windows_service_via_scm().is_ok() {
        let rc2 = open_browser_when_ready(
            args.wait_seconds.min(90),
            false,
            args.url.as_deref(),
            query_windows_service_status,
        );
        if rc2 == 0 {
            return 0;
        }
    }

    // Step 3: Launch detached user-space GUI-subsystem server in %LOCALAPPDATA%\BuilderCostStudio\data.
    let user_app_dir = resolve_user_local_app_dir();
    let user_data_dir = user_app_dir.join("data");
    let user_log_dir = user_app_dir.join("logs");
    let user_runtime = user_app_dir.join("runtime.json");
    let _ = fs::create_dir_all(&user_data_dir);
    let _ = fs::create_dir_all(&user_log_dir);

    let Ok(exe) = std::env::current_exe() else {
        write_console_line("Could not resolve current BuilderCostService executable path.", true);
        return 1;
    };

    let mut cmd = buildercost_core::process::command(&exe);
    cmd.args([
        "--console",
        "--no-open",
        "--host",
        &args.host,
        "--backend-port",
        &args.resolved_backend_port().to_string(),
        "--frontend-port",
        &args.resolved_frontend_port().to_string(),
        "--ollama-url",
        &args.resolved_ollama_url(),
        "--runtime-file",
        &user_runtime.to_string_lossy(),
    ])
    .env("BUILDERCOST_DATA_DIR", &user_data_dir)
    .env("BUILDERCOST_LOG_DIR", &user_log_dir)
    .env("BUILDERCOST_RUNTIME_FILE", &user_runtime)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(
            buildercost_core::process::CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP,
        );
    }

    if let Err(e) = cmd.spawn() {
        write_console_line(&format!("Failed starting user-space BuilderCost session: {e}"), true);
        return 1;
    }

    open_browser_when_ready(
        60,
        false,
        args.url.as_deref(),
        || "Running".to_string(),
    )
}

fn real_main() -> i32 {
    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let has_args = raw_args.len() > 1;

    let args = match CliArgs::try_parse_from(&raw_args) {
        Ok(a) => a,
        Err(err) => {
            let is_err = err.use_stderr();
            write_console_text(&err.render().to_string(), is_err);
            return err.exit_code();
        }
    };

    if args.check_only {
        return run_check_only(&args);
    }
    if args.service_status {
        write_console_line(&query_windows_service_status(), false);
        return 0;
    }
    if args.uninstall_legacy_per_user {
        return uninstall_legacy_per_user_msi();
    }
    if args.open_browser {
        return open_browser_when_ready(
            args.wait_seconds,
            args.no_wait_if_stopped,
            args.url.as_deref(),
            query_windows_service_status,
        );
    }
    if args.launch_shortcut {
        return run_launch_shortcut(&args);
    }
    if args.console {
        return run_console_mode(&args);
    }
    if args.service {
        let cfg = args.to_server_config(true);
        return match dispatch_windows_service(cfg) {
            Ok(()) => 0,
            Err(_) => 1,
        };
    }

    // Zero args (or only shared flags): try SCM dispatcher on Windows; if launched interactively
    // outside SCM (ERROR_FAILED_SERVICE_CONTROLLER_CONNECT 1063), fall through to 3-step shortcut launch!
    let _ = args.effective_open_browser();
    if cfg!(windows) {
        let cfg = args.to_server_config(true);
        match dispatch_windows_service(cfg) {
            Ok(()) => 0,
            Err(true) => run_launch_shortcut(&args),
            Err(false) => {
                if has_args {
                    run_console_mode(&args)
                } else {
                    run_launch_shortcut(&args)
                }
            }
        }
    } else {
        run_console_mode(&args)
    }
}

fn main() {
    let code = real_main();
    if code != 0 {
        std::process::exit(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use crate::logging::DEFAULT_MAX_LOG_BYTES;
    use crate::runtime::{
        clear_runtime_state, http_get_loopback, is_health_endpoint_ok, pick_available_port,
        write_runtime_state, RuntimeState,
    };
    use crate::win_util::{is_safe_loopback_http_url, pe_subsystem_of_file};

    fn unique_tmp_dir(tag: &str) -> PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("bc_launch_{tag}_{}_{}", std::process::id(), nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn windows_subsystem_gui_attribute_is_line_one() {
        let src = include_str!("main.rs");
        let first_line = src.lines().next().unwrap_or("");
        assert_eq!(
            first_line.trim(),
            "#![cfg_attr(windows, windows_subsystem = \"windows\")]"
        );
    }

    #[test]
    fn safe_loopback_url_validation() {
        assert!(is_safe_loopback_http_url("http://127.0.0.1:3000"));
        assert!(is_safe_loopback_http_url("http://localhost:8000/healthz"));
        assert!(is_safe_loopback_http_url("HTTP://LOCALHOST:3001"));

        assert!(!is_safe_loopback_http_url(""));
        assert!(!is_safe_loopback_http_url("https://127.0.0.1:3000"));
        assert!(!is_safe_loopback_http_url("http://example.com:3000"));
        assert!(!is_safe_loopback_http_url("http://169.254.169.254:80"));
        assert!(!is_safe_loopback_http_url("http://user@127.0.0.1:3000"));
        assert!(!is_safe_loopback_http_url("http://127.0.0.1:0"));
        assert!(!is_safe_loopback_http_url("javascript:alert(1)"));
    }

    #[test]
    fn runtime_json_atomic_write_and_cleanup() {
        let dir = unique_tmp_dir("rt");
        let rt_path = dir.join("runtime.json");
        let state = RuntimeState::new(
            "http://127.0.0.1:3123".to_string(),
            "http://127.0.0.1:8123".to_string(),
            3123,
            8123,
            true,
        );
        write_runtime_state(&rt_path, &state).unwrap();
        assert!(rt_path.is_file());
        assert!(!rt_path.with_extension("json.tmp").exists());
        assert_eq!(
            read_runtime_frontend_url(&rt_path).as_deref(),
            Some("http://127.0.0.1:3123")
        );

        let raw: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&rt_path).unwrap()).unwrap();
        assert_eq!(raw["service_name"], "BuilderCostStudio");
        assert_eq!(raw["mode"], "service");
        assert_eq!(raw["frontend_port"], 3123);
        assert_eq!(raw["backend_port"], 8123);

        clear_runtime_state(&rt_path);
        assert!(!rt_path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn service_log_10mb_rotation_logic() {
        assert_eq!(DEFAULT_MAX_LOG_BYTES, 10 * 1024 * 1024);
        let dir = unique_tmp_dir("logrot");
        let logger = ServiceLogger::with_max_bytes(&dir, 1024, false);
        for i in 0..45 {
            logger.info(&format!("rotation test log entry number {i:03} padding-0123456789abcdef"));
        }
        assert!(dir.join("service.log").is_file());
        assert!(dir.join("service.log.1").is_file());
        assert!(dir.join("service.log.2").is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_only_report_and_binary_piped_stdout_and_pe_subsystem() {
        let install_dir = resolve_install_dir();
        let prog_data = resolve_program_data_dir();
        let (report, ok) = build_check_only_report(&install_dir, &prog_data, None);
        assert!(ok, "expected check_only report ok for {}", install_dir.display());
        assert_eq!(report["service_name"], "BuilderCostStudio");
        assert_eq!(report["rust_native"], true);
        assert_eq!(report["server_embedded"], true);
        assert_eq!(report["no_python_venv_required"], true);
        assert!(report["lean_exe_exists"].as_bool().is_some());

        // Minimal synthetic PE32+ check
        let mut fake_pe = vec![0u8; 256];
        fake_pe[0] = b'M';
        fake_pe[1] = b'Z';
        fake_pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        fake_pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        let opt = 0x80 + 24;
        fake_pe[opt..opt + 2].copy_from_slice(&0x20Bu16.to_le_bytes());
        fake_pe[opt + 68..opt + 70].copy_from_slice(&2u16.to_le_bytes());
        let tmp = unique_tmp_dir("pe");
        let fake_exe = tmp.join("fake_gui.exe");
        fs::write(&fake_exe, &fake_pe).unwrap();
        assert_eq!(pe_subsystem_of_file(&fake_exe).unwrap(), 2);
        let _ = fs::remove_dir_all(&tmp);

        // If BuilderCostService binary is already built in target/{debug,release}, verify PE subsystem & --check-only pipe!
        let ws = Settings::from_env().workspace_dir;
        for profile in ["release", "debug"] {
            let bin_name = if cfg!(windows) {
                "BuilderCostService.exe"
            } else {
                "BuilderCostService"
            };
            let cand = ws.join("target").join(profile).join(bin_name);
            if cand.is_file() {
                if cfg!(windows) {
                    assert_eq!(
                        pe_subsystem_of_file(&cand).unwrap(),
                        2,
                        "{} must have IMAGE_SUBSYSTEM_WINDOWS_GUI (2)",
                        cand.display()
                    );
                }
                let out = buildercost_core::process::command(&cand)
                    .arg("--check-only")
                    .output()
                    .unwrap();
                assert!(out.status.success(), "--check-only failed on {}", cand.display());
                let stdout = String::from_utf8_lossy(&out.stdout);
                let parsed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
                assert_eq!(parsed["rust_native"], true);
                assert_eq!(parsed["server_embedded"], true);
                assert_eq!(parsed["no_python_venv_required"], true);
            }
        }
    }

    #[test]
    fn live_dual_port_server_healthz_and_api_health_roundtrip() {
        let dir = unique_tmp_dir("live");
        let rt_path = dir.join("runtime.json");
        let data_dir = dir.join("data");
        fs::create_dir_all(&data_dir).unwrap();

        let p_back = pick_available_port("127.0.0.1", 0, &[], false, 100).unwrap();
        let p_front = pick_available_port("127.0.0.1", 0, &[p_back], false, 100).unwrap();

        let cfg = ServerLaunchConfig {
            host: "127.0.0.1".to_string(),
            backend_port: p_back,
            frontend_port: p_front,
            strict_ports: false,
            ollama_url: "http://127.0.0.1:1".to_string(),
            open_browser: false,
            no_provision_models: true,
            service_mode: false,
            runtime_file: rt_path.to_string_lossy().to_string(),
            exit_after_seconds: 0,
            data_dir_override: Some(data_dir),
        };
        let logger = Arc::new(ServiceLogger::new(dir.join("logs"), false));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let handle = std::thread::spawn(move || {
            let _ = run_embedded_server_blocking(cfg, logger, shutdown_rx);
        });

        let front_url = format!("http://127.0.0.1:{p_front}");
        let mut ready = false;
        for _ in 0..40 {
            if is_health_endpoint_ok(&front_url, 400) {
                ready = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(ready, "live dual-port server failed to respond on /healthz");

        let (code_hz, body_hz) = http_get_loopback(&format!("{front_url}/healthz"), 1000).unwrap();
        assert_eq!(code_hz, 200);
        let hz_json: serde_json::Value = serde_json::from_str(&body_hz).unwrap();
        assert_eq!(hz_json["status"], "ok");
        assert_eq!(hz_json["port"], p_front);
        assert_eq!(hz_json["backend_url"], format!("http://127.0.0.1:{p_back}"));

        let (code_api, body_api) =
            http_get_loopback(&format!("{front_url}/api/health"), 1500).unwrap();
        assert_eq!(code_api, 200);
        let api_json: serde_json::Value = serde_json::from_str(&body_api).unwrap();
        assert_eq!(api_json["status"], "ok");
        assert_eq!(api_json["lean_validator_ready"], true);

        assert!(rt_path.is_file());
        let _ = shutdown_tx.send(true);
        handle.join().unwrap();
        assert!(!rt_path.exists(), "runtime.json must be cleaned up on shutdown");

        let _ = fs::remove_dir_all(&dir);
    }
}
