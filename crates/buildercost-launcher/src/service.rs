use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

use buildercost_core::config::Settings;
use buildercost_core::tool_provisioner::provision_all_tools;
use buildercost_server::{resolve_frontend_dir, serve_dual_listeners, AppState};

use crate::logging::ServiceLogger;
use crate::runtime::{
    bind_port_with_retry, clear_runtime_state, resolve_install_dir, resolve_program_data_dir,
    resolve_runtime_file, resolve_user_local_app_dir, start_ollama_if_installed,
    std_to_tokio_listener, write_runtime_state, RuntimeState, WINDOWS_SERVICE_NAME,
};
use crate::win_util::{launch_default_browser, WinJobObject};

#[derive(Debug, Clone)]
pub struct ServerLaunchConfig {
    pub host: String,
    pub backend_port: u16,
    pub frontend_port: u16,
    pub strict_ports: bool,
    pub ollama_url: String,
    pub open_browser: bool,
    pub no_provision_models: bool,
    pub service_mode: bool,
    pub runtime_file: String,
    pub exit_after_seconds: u64,
    pub data_dir_override: Option<PathBuf>,
}

pub fn resolve_log_dir(service_mode: bool) -> PathBuf {
    if let Ok(ov) = std::env::var("BUILDERCOST_LOG_DIR") {
        let t = ov.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    if service_mode {
        resolve_program_data_dir().join("logs")
    } else {
        resolve_user_local_app_dir().join("logs")
    }
}

pub fn run_embedded_server_blocking(
    cfg: ServerLaunchConfig,
    logger: Arc<ServiceLogger>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let install_dir = resolve_install_dir();
    let runtime_file = resolve_runtime_file(&cfg.runtime_file, cfg.service_mode);

    let mut settings = Settings::from_env();
    settings.workspace_dir = install_dir.clone();
    if !cfg.ollama_url.trim().is_empty() {
        settings.ollama_base_url = cfg.ollama_url.trim().to_string();
    }
    if let Some(ref ov) = cfg.data_dir_override {
        let _ = fs::create_dir_all(ov);
        settings.data_dir_override = ov.to_string_lossy().to_string();
    } else if cfg.service_mode {
        let data_dir = resolve_program_data_dir().join("data");
        let _ = fs::create_dir_all(&data_dir);
        settings.data_dir_override = data_dir.to_string_lossy().to_string();
    } else if settings.data_dir_override.trim().is_empty() {
        if let Ok(env_d) = std::env::var("BUILDERCOST_DATA_DIR") {
            if !env_d.trim().is_empty() {
                settings.data_dir_override = env_d.trim().to_string();
            }
        } else {
            let data_dir = resolve_user_local_app_dir().join("data");
            let _ = fs::create_dir_all(&data_dir);
            settings.data_dir_override = data_dir.to_string_lossy().to_string();
        }
    }

    let frontend_dir = resolve_frontend_dir(&settings);
    let (std_backend, backend_port) =
        bind_port_with_retry(&cfg.host, cfg.backend_port, &[], cfg.strict_ports, 100)?;
    let (std_frontend, frontend_port) = bind_port_with_retry(
        &cfg.host,
        cfg.frontend_port,
        &[backend_port],
        cfg.strict_ports,
        100,
    )?;

    let backend_url = format!("http://{}:{backend_port}", cfg.host);
    let frontend_url = format!("http://{}:{frontend_port}", cfg.host);

    let mut cors_parts = vec![
        format!("http://{}:{frontend_port}", cfg.host),
        format!("http://127.0.0.1:{frontend_port}"),
        format!("http://localhost:{frontend_port}"),
        "http://127.0.0.1:3000".to_string(),
        "http://localhost:3000".to_string(),
    ];
    cors_parts.dedup();
    settings.cors_origins = cors_parts.join(",");

    logger.info(&format!(
        "Starting {} embedded server (mode={}, install_dir='{}', frontend_dir='{}', frontend={}, backend={})",
        WINDOWS_SERVICE_NAME,
        if cfg.service_mode { "service" } else { "desktop" },
        install_dir.display(),
        frontend_dir.display(),
        frontend_url,
        backend_url,
    ));

    let job = WinJobObject::create_kill_on_close();
    // Non-blocking Ollama startup so SCM & /healthz start immediately.
    let mut ollama_child =
        start_ollama_if_installed(&settings.ollama_base_url, job.as_ref(), Some(&logger));

    let rt_state = RuntimeState::new(
        frontend_url.clone(),
        backend_url.clone(),
        frontend_port,
        backend_port,
        cfg.service_mode,
    );
    if let Some(ref rt_path) = runtime_file {
        if let Err(e) = write_runtime_state(rt_path, &rt_state) {
            logger.warn(&format!("Failed writing {}: {e}", rt_path.display()));
        } else {
            logger.info(&format!("Wrote runtime state to {}", rt_path.display()));
        }
    }

    let tokio_rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let rt_logger = Arc::clone(&logger);
    let result = tokio_rt.block_on(async move {
        let tokio_backend = std_to_tokio_listener(std_backend)?;
        let tokio_frontend = std_to_tokio_listener(std_frontend)?;

        let app_state = Arc::new(AppState::new(
            settings.clone(),
            frontend_dir,
            frontend_port,
            backend_port,
            backend_url.clone(),
        ));

        if !cfg.no_provision_models {
            let prov_settings = settings.clone();
            let prov_logger = Arc::clone(&rt_logger);
            tokio::spawn(async move {
                let res = provision_all_tools(
                    false,
                    true,
                    true,
                    false,
                    Some(&prov_settings),
                    None,
                    Some(&prov_settings.workspace_dir),
                    10,
                    0.5,
                )
                .await;
                prov_logger.info(&format!(
                    "Background tool readiness completed: status={:?}, actions={}",
                    res.status,
                    res.actions_taken.len()
                ));
            });
        }

        if cfg.open_browser && !cfg.service_mode {
            let url_to_open = frontend_url.clone();
            let open_logger = Arc::clone(&rt_logger);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(250)).await;
                if let Err(e) = launch_default_browser(&url_to_open) {
                    open_logger.warn(&format!("Failed launching default browser: {e}"));
                } else {
                    open_logger.info(&format!("Opened Web UI in browser: {url_to_open}"));
                }
            });
        }

        let (internal_tx, internal_rx) = watch::channel(false);
        let fwd_tx = internal_tx.clone();
        let exit_secs = cfg.exit_after_seconds;

        tokio::spawn(async move {
            if exit_secs > 0 {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(exit_secs)) => {}
                    _ = async {
                        while !*shutdown_rx.borrow() {
                            if shutdown_rx.changed().await.is_err() {
                                break;
                            }
                        }
                    } => {}
                }
            } else {
                while !*shutdown_rx.borrow() {
                    if shutdown_rx.changed().await.is_err() {
                        break;
                    }
                }
            }
            let _ = fwd_tx.send(true);
        });

        serve_dual_listeners(tokio_backend, tokio_frontend, app_state, internal_rx).await
    });

    if let Some(ref rt_path) = runtime_file {
        clear_runtime_state(rt_path);
    }

    if let Some(ref mut child) = ollama_child {
        let _ = child.kill();
        let _ = child.wait();
    }
    #[cfg(windows)]
    drop(job);
    #[cfg(not(windows))]
    let _ = job;

    logger.info("BuilderCost Studio server stopped cleanly.");
    result
}

#[cfg(windows)]
mod win_scm {
    use super::*;
    use std::ffi::OsString;
    use std::sync::Mutex;
    use windows_service::service::{
        ServiceAccess, ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState,
        ServiceStatus, ServiceType,
    };
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::service_dispatcher;
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    static SERVICE_LAUNCH_CFG: Mutex<Option<ServerLaunchConfig>> = Mutex::new(None);

    windows_service::define_windows_service!(ffi_service_main, builder_cost_service_main);

    pub fn dispatch(cfg: ServerLaunchConfig) -> Result<(), bool> {
        if let Ok(mut guard) = SERVICE_LAUNCH_CFG.lock() {
            *guard = Some(cfg);
        }
        match service_dispatcher::start(WINDOWS_SERVICE_NAME, ffi_service_main) {
            Ok(()) => Ok(()),
            Err(windows_service::Error::Winapi(io_err))
                if io_err.raw_os_error() == Some(1063) =>
            {
                // ERROR_FAILED_SERVICE_CONTROLLER_CONNECT: launched interactively outside SCM.
                Err(true)
            }
            Err(_) => Err(false),
        }
    }

    fn builder_cost_service_main(_args: Vec<OsString>) {
        let cfg = SERVICE_LAUNCH_CFG
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_else(|| ServerLaunchConfig {
                host: "127.0.0.1".to_string(),
                backend_port: 8000,
                frontend_port: 3000,
                strict_ports: false,
                ollama_url: "http://127.0.0.1:11434".to_string(),
                open_browser: false,
                no_provision_models: false,
                service_mode: true,
                runtime_file: String::new(),
                exit_after_seconds: 0,
                data_dir_override: None,
            });

        let mut svc_cfg = cfg;
        svc_cfg.service_mode = true;
        svc_cfg.open_browser = false;

        let logger = Arc::new(ServiceLogger::new(resolve_log_dir(true), false));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let tx_for_handler = shutdown_tx.clone();

        let status_handle = match service_control_handler::register(
            WINDOWS_SERVICE_NAME,
            move |control_event| match control_event {
                ServiceControl::Stop | ServiceControl::Shutdown => {
                    let _ = tx_for_handler.send(true);
                    ServiceControlHandlerResult::NoError
                }
                ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
                _ => ServiceControlHandlerResult::NotImplemented,
            },
        ) {
            Ok(h) => h,
            Err(e) => {
                logger.error(&format!("Failed to register SCM service control handler: {e}"));
                return;
            }
        };

        // Immediately report RUNNING so SCM never times out with Error 1053.
        let _ = status_handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: ServiceState::Running,
            controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        });

        let run_res = run_embedded_server_blocking(svc_cfg, Arc::clone(&logger), shutdown_rx);
        let exit_code = if let Err(e) = run_res {
            logger.error(&format!("Service server exited with error: {e}"));
            ServiceExitCode::Win32(1)
        } else {
            ServiceExitCode::Win32(0)
        };

        let _ = status_handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: ServiceState::Stopped,
            controls_accepted: ServiceControlAccept::empty(),
            exit_code,
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        });
    }

    pub fn query_status() -> String {
        let Ok(mgr) = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        else {
            return "NotInstalled".to_string();
        };
        let Ok(svc) = mgr.open_service(WINDOWS_SERVICE_NAME, ServiceAccess::QUERY_STATUS) else {
            return "NotInstalled".to_string();
        };
        let Ok(st) = svc.query_status() else {
            return "Unknown".to_string();
        };
        match st.current_state {
            ServiceState::Stopped => "Stopped",
            ServiceState::StartPending => "StartPending",
            ServiceState::StopPending => "StopPending",
            ServiceState::Running => "Running",
            ServiceState::ContinuePending => "ContinuePending",
            ServiceState::PausePending => "PausePending",
            ServiceState::Paused => "Paused",
        }
        .to_string()
    }

    pub fn start_service() -> anyhow::Result<()> {
        let mgr = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
        let svc = mgr.open_service(
            WINDOWS_SERVICE_NAME,
            ServiceAccess::START | ServiceAccess::QUERY_STATUS,
        )?;
        svc.start(&[] as &[&str])?;
        Ok(())
    }
}

#[cfg(windows)]
pub use win_scm::{
    dispatch as dispatch_windows_service, query_status as query_windows_service_status,
    start_service as start_windows_service_via_scm,
};

#[cfg(not(windows))]
pub fn dispatch_windows_service(cfg: ServerLaunchConfig) -> Result<(), bool> {
    let logger = Arc::new(ServiceLogger::new(resolve_log_dir(true), false));
    let (_tx, rx) = watch::channel(false);
    run_embedded_server_blocking(cfg, logger, rx).map_err(|_| false)
}

#[cfg(not(windows))]
pub fn query_windows_service_status() -> String {
    "NotInstalled".to_string()
}

#[cfg(not(windows))]
pub fn start_windows_service_via_scm() -> anyhow::Result<()> {
    anyhow::bail!("Windows SCM is only supported on Windows")
}
