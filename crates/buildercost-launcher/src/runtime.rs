use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener as StdTcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::net::TcpListener as TokioTcpListener;

use crate::logging::{utc_timestamp_iso, ServiceLogger};
use crate::win_util::{is_safe_loopback_http_url, launch_default_browser, write_console_line, WinJobObject};

pub const WINDOWS_SERVICE_NAME: &str = "BuilderCostStudio";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeState {
    pub service_name: String,
    pub mode: String,
    pub frontend_url: String,
    pub backend_url: String,
    pub frontend_port: u16,
    pub backend_port: u16,
    pub pid: u32,
    pub started_at_utc: String,
}

impl RuntimeState {
    pub fn new(
        frontend_url: String,
        backend_url: String,
        frontend_port: u16,
        backend_port: u16,
        service_mode: bool,
    ) -> Self {
        Self {
            service_name: WINDOWS_SERVICE_NAME.to_string(),
            mode: if service_mode {
                "service".to_string()
            } else {
                "desktop".to_string()
            },
            frontend_url,
            backend_url,
            frontend_port,
            backend_port,
            pid: std::process::id(),
            started_at_utc: utc_timestamp_iso(),
        }
    }
}

pub fn resolve_install_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("BUILDERCOST_INSTALL_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() && Path::new(trimmed).is_dir() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            if parent.join("frontend").join("public").is_dir() {
                return parent.to_path_buf();
            }
            let mut cur = Some(parent);
            while let Some(dir) = cur {
                if dir.join("frontend").join("public").is_dir()
                    || dir.join("lean_validator").is_dir()
                {
                    return dir.to_path_buf();
                }
                cur = dir.parent();
            }
            return parent.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn resolve_program_data_dir() -> PathBuf {
    if let Ok(ov) = std::env::var("BUILDERCOST_PROGRAM_DATA") {
        let trimmed = ov.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if cfg!(windows) {
        let base = std::env::var("ProgramData")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| r"C:\ProgramData".to_string());
        PathBuf::from(base).join("BuilderCostStudio")
    } else if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".local").join("share").join("BuilderCostStudio")
    } else {
        PathBuf::from("/tmp/BuilderCostStudio")
    }
}

pub fn resolve_user_local_app_dir() -> PathBuf {
    if cfg!(windows) {
        let base = std::env::var("LOCALAPPDATA")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                std::env::var("USERPROFILE")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(|p| format!(r"{p}\AppData\Local"))
            })
            .unwrap_or_else(|| std::env::temp_dir().to_string_lossy().to_string());
        PathBuf::from(base).join("BuilderCostStudio")
    } else if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".local").join("share").join("BuilderCostStudio")
    } else {
        std::env::temp_dir().join("BuilderCostStudio")
    }
}

pub fn resolve_runtime_file(explicit: &str, service_mode: bool) -> Option<PathBuf> {
    let trimmed = explicit.trim();
    if !trimmed.is_empty() {
        return Some(PathBuf::from(trimmed));
    }
    if let Ok(env_rt) = std::env::var("BUILDERCOST_RUNTIME_FILE") {
        let t = env_rt.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t));
        }
    }
    if service_mode {
        return Some(resolve_program_data_dir().join("runtime.json"));
    }
    if let Ok(data_dir) = std::env::var("BUILDERCOST_DATA_DIR") {
        let t = data_dir.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t).join("runtime.json"));
        }
    }
    Some(resolve_user_local_app_dir().join("runtime.json"))
}

pub fn resolve_runtime_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(env_rt) = std::env::var("BUILDERCOST_RUNTIME_FILE") {
        let t = env_rt.trim();
        if !t.is_empty() {
            out.push(PathBuf::from(t));
        }
    }
    out.push(resolve_program_data_dir().join("runtime.json"));
    out.push(resolve_user_local_app_dir().join("runtime.json"));
    out
}

pub fn write_runtime_state(path: &Path, state: &RuntimeState) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let json_text = format!("{}\n", serde_json::to_string_pretty(state)?);
    fs::write(&tmp, json_text.as_bytes())?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn clear_runtime_state(path: &Path) {
    if path.is_file() {
        let _ = fs::remove_file(path);
    }
}

pub fn read_runtime_frontend_url(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&content).ok()?;
    let url = val.get("frontend_url")?.as_str()?.trim();
    if is_safe_loopback_http_url(url) {
        Some(url.to_string())
    } else {
        None
    }
}

#[cfg(windows)]
fn set_exclusive_addr_use(sock: &StdTcpListener) {
    use std::os::windows::io::AsRawSocket;
    const SOL_SOCKET: i32 = 0xffff;
    const SO_EXCLUSIVEADDRUSE: i32 = -5; // !SO_REUSEADDR
    extern "system" {
        fn setsockopt(s: usize, level: i32, optname: i32, optval: *const i32, optlen: i32) -> i32;
    }
    let val: i32 = 1;
    let raw = sock.as_raw_socket() as usize;
    unsafe {
        let _ = setsockopt(raw, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, &val, 4);
    }
}

#[cfg(not(windows))]
fn set_exclusive_addr_use(_sock: &StdTcpListener) {}

#[allow(dead_code)]
pub fn is_port_available(host: &str, port: u16) -> bool {
    if port == 0 {
        return false;
    }
    let Ok(mut addrs) = (host, port).to_socket_addrs() else {
        return false;
    };
    let Some(addr) = addrs.next() else {
        return false;
    };
    match StdTcpListener::bind(addr) {
        Ok(listener) => {
            set_exclusive_addr_use(&listener);
            drop(listener);
            true
        }
        Err(_) => false,
    }
}

pub fn bind_port_with_retry(
    host: &str,
    preferred_port: u16,
    exclude: &[u16],
    strict: bool,
    max_attempts: u16,
) -> anyhow::Result<(StdTcpListener, u16)> {
    let bind_one = |p: u16| -> std::io::Result<(StdTcpListener, u16)> {
        let addr: SocketAddr = (host, p)
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid host"))?;
        let listener = StdTcpListener::bind(addr)?;
        set_exclusive_addr_use(&listener);
        listener.set_nonblocking(true)?;
        let assigned = listener.local_addr()?.port();
        Ok((listener, assigned))
    };

    if preferred_port == 0 {
        for _ in 0..20 {
            if let Ok((l, p)) = bind_one(0) {
                if !exclude.contains(&p) {
                    return Ok((l, p));
                }
            }
        }
        anyhow::bail!("Could not allocate an ephemeral free port on {host}.");
    }

    if !exclude.contains(&preferred_port) {
        if let Ok(pair) = bind_one(preferred_port) {
            return Ok(pair);
        }
    }

    if strict {
        anyhow::bail!(
            "Requested port {preferred_port} on {host} is already in use (--strict-ports enabled)."
        );
    }

    for offset in 1..=max_attempts {
        let Some(candidate) = preferred_port.checked_add(offset) else {
            break;
        };
        if exclude.contains(&candidate) {
            continue;
        }
        if let Ok(pair) = bind_one(candidate) {
            return Ok(pair);
        }
    }

    bind_port_with_retry(host, 0, exclude, false, max_attempts)
}

#[allow(dead_code)]
pub fn pick_available_port(
    host: &str,
    preferred_port: u16,
    exclude: &[u16],
    strict: bool,
    max_attempts: u16,
) -> anyhow::Result<u16> {
    let (listener, port) =
        bind_port_with_retry(host, preferred_port, exclude, strict, max_attempts)?;
    drop(listener);
    Ok(port)
}

pub fn std_to_tokio_listener(std_listener: StdTcpListener) -> anyhow::Result<TokioTcpListener> {
    std_listener.set_nonblocking(true)?;
    Ok(TokioTcpListener::from_std(std_listener)?)
}

/// Lightweight loopback HTTP/1.1 GET probe with strict timeout (never hangs UI or service).
pub fn http_get_loopback(url: &str, timeout_ms: u64) -> Option<(u16, String)> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower.strip_prefix("http://")?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&trimmed[7..7 + idx], &trimmed[7 + idx..]),
        None => (&trimmed[7..], "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p_str)) => (h, p_str.parse::<u16>().ok()?),
        None => (authority, 80),
    };
    if !host.eq_ignore_ascii_case("127.0.0.1") && !host.eq_ignore_ascii_case("localhost") {
        return None;
    }

    let addr: SocketAddr = (host, port).to_socket_addrs().ok()?.next()?;
    let timeout = Duration::from_millis(timeout_ms.max(100));
    let mut stream = TcpStream::connect_timeout(&addr, timeout).ok()?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\nAccept: application/json\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).ok()?;

    let mut raw = Vec::with_capacity(4096);
    let mut buf = [0_u8; 2048];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > 256 * 1024 {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let text = String::from_utf8_lossy(&raw);
    let mut lines = text.split("\r\n");
    let status_line = lines.next()?;
    let code = status_line.split_whitespace().nth(1)?.parse::<u16>().ok()?;
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    Some((code, body))
}

pub fn is_health_endpoint_ok(base_url: &str, timeout_ms: u64) -> bool {
    if !is_safe_loopback_http_url(base_url) {
        return false;
    }
    let health_url = format!("{}/healthz", base_url.trim_end_matches('/'));
    match http_get_loopback(&health_url, timeout_ms) {
        Some((200, body)) => body.to_ascii_lowercase().contains("backend_url"),
        _ => false,
    }
}

pub fn find_ollama_exe() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) { "ollama.exe" } else { "ollama" };
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let cand = dir.join(exe_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    let mut candidates = Vec::new();
    if cfg!(windows) {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            candidates.push(PathBuf::from(&local_app).join("Programs").join("Ollama").join("ollama.exe"));
            candidates.push(PathBuf::from(&local_app).join("Ollama").join("ollama.exe"));
        }
        let prog_files = std::env::var("ProgramFiles")
            .unwrap_or_else(|_| r"C:\Program Files".to_string());
        candidates.push(PathBuf::from(prog_files).join("Ollama").join("ollama.exe"));

        let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
        let users_root = PathBuf::from(format!(r"{sys_drive}\Users"));
        if let Ok(entries) = fs::read_dir(users_root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    candidates.push(p.join(r"AppData\Local\Programs\Ollama\ollama.exe"));
                    candidates.push(p.join(r"AppData\Local\Ollama\ollama.exe"));
                }
            }
        }
    } else {
        candidates.push(PathBuf::from("/usr/local/bin/ollama"));
        candidates.push(PathBuf::from("/usr/bin/ollama"));
        if let Ok(home) = std::env::var("HOME") {
            candidates.push(PathBuf::from(home).join(".local").join("bin").join("ollama"));
        }
    }

    candidates.into_iter().find(|c| c.is_file())
}

pub fn start_ollama_if_installed(
    ollama_url: &str,
    job: Option<&WinJobObject>,
    logger: Option<&ServiceLogger>,
) -> Option<Child> {
    let tags_url = format!("{}/api/tags", ollama_url.trim_end_matches('/'));
    if matches!(http_get_loopback(&tags_url, 400), Some((200, _))) {
        if let Some(l) = logger {
            l.info(&format!("Ollama service already reachable at {ollama_url}."));
        }
        return None;
    }

    let Some(ollama_exe) = find_ollama_exe() else {
        if let Some(l) = logger {
            l.warn("Ollama executable not found; continuing without local Ollama auto-start.");
        }
        return None;
    };

    if let Some(l) = logger {
        l.info(&format!(
            "Launching local Ollama service ({} serve)...",
            ollama_exe.display()
        ));
    }

    let mut cmd = buildercost_core::process::command(&ollama_exe);
    cmd.arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(models_dir) = buildercost_core::tool_provisioner::infer_ollama_models_dir(&ollama_exe) {
        cmd.env("OLLAMA_MODELS", models_dir);
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(
            buildercost_core::process::CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP,
        );
    }

    match cmd.spawn() {
        Ok(child) => {
            if let Some(j) = job {
                j.assign_child(&child);
            }
            Some(child)
        }
        Err(e) => {
            if let Some(l) = logger {
                l.warn(&format!("Failed to start Ollama serve: {e}"));
            }
            None
        }
    }
}

pub fn open_browser_when_ready<F>(
    wait_seconds: u64,
    no_wait_if_stopped: bool,
    explicit_url: Option<&str>,
    service_status_fn: F,
) -> i32
where
    F: Fn() -> String,
{
    let deadline = Instant::now() + Duration::from_secs(wait_seconds.max(1));

    loop {
        let mut urls_to_try = Vec::new();
        if let Some(u) = explicit_url.filter(|s| is_safe_loopback_http_url(s)) {
            urls_to_try.push(u.to_string());
        }
        for rt in resolve_runtime_candidates() {
            if let Some(u) = read_runtime_frontend_url(&rt) {
                if !urls_to_try.contains(&u) {
                    urls_to_try.push(u);
                }
            }
        }
        let default_u = "http://127.0.0.1:3000".to_string();
        if !urls_to_try.contains(&default_u) {
            urls_to_try.push(default_u);
        }

        for candidate in &urls_to_try {
            if is_health_endpoint_ok(candidate, 1200) {
                if let Err(e) = launch_default_browser(candidate) {
                    write_console_line(&format!("Failed to open browser: {e}"), true);
                    return 1;
                }
                write_console_line(
                    &format!("Opened BuilderCost Studio in default browser: {candidate}"),
                    false,
                );
                return 0;
            }
        }

        if no_wait_if_stopped {
            let st = service_status_fn();
            if !st.eq_ignore_ascii_case("Running") && !st.eq_ignore_ascii_case("StartPending") {
                return 2;
            }
        }

        if Instant::now() >= deadline {
            return 1;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}
