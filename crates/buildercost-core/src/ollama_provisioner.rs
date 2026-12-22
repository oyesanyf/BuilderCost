//! Ollama model inspection, dynamic free RAM/VRAM tier sizing, live 1-token runner
//! health probes, and auto-provisioning. Mirrors `backend/app/ollama_provisioner.py`.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use regex::Regex;
use reqwest::Client;
use serde_json::{Value, json};
use sysinfo::{MemoryRefreshKind, RefreshKind, System};

use crate::config::{Settings, get_settings};
use crate::estimator::round_dp;
use crate::process::{command as spawn_hidden_cmd, tokio_command as spawn_hidden_tokio_cmd};
use crate::schemas::{
    HostHardwareInfo, OllamaModelInfo, OllamaProvisionResponse, OllamaProvisionStatus,
    OllamaStatusInfo,
};

const VISION_NAME_HINTS: &[&str] = &[
    "moondream",
    "llava",
    "bakllava",
    "vision",
    "minicpm-v",
    "qwen2-vl",
    "qwen2.5vl",
    "llama3.2-vision",
    "granite-vision",
];

/// Valid 16x16 white PNG used to smoke-test multimodal Ollama runner startup without false-green `/api/tags`.
pub const PROBE_TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAI0lEQVR4nGP8//8/AymAiSTVDKMaiANMRKqDg1ENxACSQwkAVW0DHeN02ZEAAAAASUVORK5CYII=";

pub const RUNNER_HEALTHY_TTL_SEC: f64 = 120.0;
pub const RUNNER_UNHEALTHY_TTL_SEC: f64 = 8.0;

type RunnerHealthMap = HashMap<String, (Instant, bool, String)>;

static RUNNER_HEALTH_CACHE: OnceLock<Mutex<RunnerHealthMap>> = OnceLock::new();

fn health_cache() -> &'static Mutex<RunnerHealthMap> {
    RUNNER_HEALTH_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn normalize_base(base_url: &str) -> String {
    base_url.trim_end_matches('/').to_string()
}

pub fn extract_ollama_error_detail(body_text: &str) -> String {
    let mut raw = String::new();
    if let Ok(payload) = serde_json::from_str::<Value>(body_text) {
        if let Some(obj) = payload.as_object() {
            if let Some(err_val) = obj.get("error") {
                if let Some(s) = err_val.as_str() {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        raw = trimmed.to_string();
                    }
                } else if let Some(err_obj) = err_val.as_object() {
                    if let Some(msg) = err_obj.get("message").and_then(|v| v.as_str()) {
                        raw = msg.trim().to_string();
                    } else {
                        raw = err_val.to_string();
                    }
                }
            }
        }
    }
    if raw.is_empty() {
        raw = body_text.trim().to_string();
    }
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(400)
        .collect()
}

pub fn is_deterministic_runner_failure(raw_error: &str) -> bool {
    let low = raw_error.to_lowercase();
    [
        "llama-server binary not found",
        "error starting llama-server",
        "no such file or directory",
        "cannot find the file specified",
        "not a valid win32 application",
        "missing runner",
    ]
    .iter()
    .any(|m| low.contains(m))
}

pub fn format_ollama_runner_remediation(raw_error: &str, status_code: Option<u16>) -> String {
    let cleaned: String = raw_error
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(320)
        .collect();
    let low = cleaned.to_lowercase();
    let http_prefix = status_code
        .map(|c| format!("HTTP {c}: "))
        .unwrap_or_default();

    if low.contains("llama-server binary not found") || low.contains("error starting llama-server") {
        return format!(
            "Ollama inference runner is missing or damaged ({http_prefix}llama-server binary not found — \
             usually caused by an interrupted Ollama auto-update while ollama.exe was locked). \
             Close/stop Ollama completely, re-run OllamaSetup.exe (or reinstall Ollama) to restore its runner libraries, then retry."
        );
    }
    if low.contains("out of memory")
        || low.contains("unable to allocate")
        || low.contains("requires more system memory")
    {
        return format!(
            "Ollama ran out of memory ({http_prefix}{cleaned}). \
             Close memory-heavy apps or choose a smaller local model (e.g. moondream:latest / qwen2.5:3b)."
        );
    }
    if !cleaned.is_empty() {
        return format!("{http_prefix}{cleaned}");
    }
    if let Some(code) = status_code {
        return format!("Ollama returned HTTP {code}.");
    }
    "Ollama inference runner error.".to_string()
}

pub fn clear_ollama_runner_health_cache(base_url: Option<&str>) {
    if let Ok(mut guard) = health_cache().lock() {
        match base_url {
            None => guard.clear(),
            Some(url) => {
                guard.remove(&normalize_base(url));
            }
        }
    }
}

pub fn record_ollama_runner_health(base_url: &str, healthy: bool, error: &str) {
    let key = normalize_base(base_url);
    if let Ok(mut guard) = health_cache().lock() {
        guard.insert(
            key,
            (
                Instant::now(),
                healthy,
                if healthy {
                    String::new()
                } else {
                    error.to_string()
                },
            ),
        );
    }
}

pub fn get_cached_ollama_runner_health(base_url: &str) -> Option<(bool, String)> {
    let key = normalize_base(base_url);
    let mut guard = health_cache().lock().ok()?;
    let (ts, healthy, err) = guard.get(&key)?.clone();
    let ttl = if healthy {
        RUNNER_HEALTHY_TTL_SEC
    } else {
        RUNNER_UNHEALTHY_TTL_SEC
    };
    if ts.elapsed().as_secs_f64() > ttl {
        guard.remove(&key);
        return None;
    }
    Some((healthy, err))
}

pub async fn verify_ollama_runner_health(
    base_url: &str,
    model_name: Option<&str>,
    is_vision: bool,
    force_probe: bool,
    timeout_seconds: f64,
    client: Option<&Client>,
) -> (bool, String) {
    let normalized_base = normalize_base(base_url);
    let Some(model) = model_name.map(str::trim).filter(|s| !s.is_empty()) else {
        return (true, String::new());
    };

    if !force_probe {
        if let Some(cached) = get_cached_ollama_runner_health(&normalized_base) {
            return cached;
        }
    }

    let timeout_dur = Duration::from_secs_f64(timeout_seconds.max(1.0));
    let owned_client;
    let http = match client {
        Some(c) => c,
        None => {
            owned_client = Client::builder()
                .connect_timeout(Duration::from_secs(3))
                .timeout(timeout_dur)
                .build()
                .unwrap_or_else(|_| Client::new());
            &owned_client
        }
    };

    let (endpoint, payload) = if is_vision {
        (
            format!("{normalized_base}/api/chat"),
            json!({
                "model": model,
                "stream": false,
                "keep_alive": 0,
                "options": {"num_predict": 1, "temperature": 0.0},
                "messages": [{"role": "user", "content": "ok", "images": [PROBE_TINY_PNG_B64]}]
            }),
        )
    } else {
        (
            format!("{normalized_base}/api/generate"),
            json!({
                "model": model,
                "prompt": "ok",
                "stream": false,
                "keep_alive": 0,
                "options": {"num_predict": 1, "temperature": 0.0}
            }),
        )
    };

    match http.post(&endpoint).json(&payload).timeout(timeout_dur).send().await {
        Ok(resp) => {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if status.as_u16() == 200 {
                if let Ok(body) = serde_json::from_str::<Value>(&text) {
                    if let Some(err_str) = body.get("error").and_then(|v| v.as_str()) {
                        let trimmed = err_str.trim();
                        if !trimmed.is_empty() {
                            let msg = format_ollama_runner_remediation(trimmed, Some(200));
                            record_ollama_runner_health(&normalized_base, false, &msg);
                            return (false, msg);
                        }
                    }
                }
                record_ollama_runner_health(&normalized_base, true, "");
                return (true, String::new());
            }

            let raw_err = extract_ollama_error_detail(&text);
            if status.as_u16() == 404 && raw_err.trim().eq_ignore_ascii_case("unknown") {
                return (true, String::new());
            }
            let msg = format_ollama_runner_remediation(&raw_err, Some(status.as_u16()));
            record_ollama_runner_health(&normalized_base, false, &msg);
            (false, msg)
        }
        Err(exc) => {
            if exc.is_timeout() {
                return (true, String::new());
            }
            let msg = format!("Ollama runner probe failed: {exc}");
            record_ollama_runner_health(&normalized_base, false, &msg);
            (false, msg)
        }
    }
}

// ---------------------------------------------------------------------------
// Hardware Detection (sysinfo + nvidia-smi + Windows Registry Display Adapter)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct MemoryProbe {
    pub total_ram_gb: f64,
    pub free_ram_gb: f64,
}

pub fn detect_system_memory() -> MemoryProbe {
    let sys = System::new_with_specifics(
        RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
    );
    let total_bytes = sys.total_memory();
    let avail_bytes = sys.available_memory();
    let gib = (1024_u64 * 1024 * 1024) as f64;
    let total_gb = if total_bytes > 0 {
        round_dp((total_bytes as f64) / gib, 2)
    } else {
        16.0
    };
    let free_gb = if avail_bytes > 0 {
        round_dp((avail_bytes as f64) / gib, 2)
    } else {
        round_dp(total_gb * 0.5, 2)
    };
    MemoryProbe {
        total_ram_gb: total_gb,
        free_ram_gb: free_gb,
    }
}

/// Select the safest Qwen2.5 tier strictly against runtime free/available RAM & VRAM.
pub fn select_dynamic_qwen_tier(free_ram_gb: f64, free_vram_mb: f64) -> &'static str {
    let free_vram_gb = free_vram_mb / 1024.0;
    if free_ram_gb >= 48.0 || free_vram_gb >= 24.0 {
        "qwen2.5:32b"
    } else if free_ram_gb >= 24.0 || free_vram_gb >= 14.0 {
        "qwen2.5:14b"
    } else if free_ram_gb >= 12.0 || free_vram_gb >= 4.5 {
        "qwen2.5:7b"
    } else if free_ram_gb >= 6.0 || free_vram_gb >= 2.0 {
        "qwen2.5:3b"
    } else {
        "qwen2.5:1.5b"
    }
}

#[cfg(windows)]
fn detect_windows_display_adapter() -> String {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW,
        RegQueryValueExW,
    };
    use windows::core::HSTRING;

    let base = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    for idx in 0..8 {
        let subkey_str = format!(r"{base}\{:04}", idx);
        let subkey = HSTRING::from(&subkey_str);
        let value_name = HSTRING::from("DriverDesc");
        let mut hkey = HKEY::default();
        let open_err = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                &subkey,
                Some(0),
                KEY_READ,
                &mut hkey,
            )
        };
        if open_err != ERROR_SUCCESS {
            continue;
        }
        let mut val_type = REG_VALUE_TYPE::default();
        let mut buf = vec![0_u8; 512];
        let mut buf_len = buf.len() as u32;
        let query_err = unsafe {
            RegQueryValueExW(
                hkey,
                &value_name,
                None,
                Some(&mut val_type),
                Some(buf.as_mut_ptr()),
                Some(&mut buf_len),
            )
        };
        let _ = unsafe { RegCloseKey(hkey) };
        if query_err == ERROR_SUCCESS && val_type == REG_SZ && buf_len >= 2 {
            let word_count = (buf_len as usize) / 2;
            let mut words = Vec::with_capacity(word_count);
            for i in 0..word_count {
                words.push(u16::from_le_bytes([buf[i * 2], buf[i * 2 + 1]]));
            }
            while words.last() == Some(&0) {
                words.pop();
            }
            let desc = String::from_utf16_lossy(&words).trim().to_string();
            if !desc.is_empty() {
                return desc;
            }
        }
    }
    "Integrated / CPU Graphics".to_string()
}

#[cfg(not(windows))]
fn detect_windows_display_adapter() -> String {
    "Integrated / CPU Graphics".to_string()
}

#[derive(Debug, Clone, Default)]
pub struct NvidiaProbeResult {
    pub has_nvidia: bool,
    pub gpu_name: String,
    pub total_vram_gb: Option<f64>,
    pub free_vram_mb: f64,
}

fn parse_nvidia_smi_output(stdout: &str) -> NvidiaProbeResult {
    let Some(first_line) = stdout.lines().map(str::trim).find(|l| !l.is_empty()) else {
        return NvidiaProbeResult::default();
    };
    let parts: Vec<&str> = first_line.split(',').map(str::trim).collect();
    let mut out = NvidiaProbeResult::default();
    if let Some(name) = parts.first().filter(|s| !s.is_empty()) {
        out.has_nvidia = true;
        out.gpu_name = (*name).to_string();
    }
    if let Some(total_mib_str) = parts.get(1) {
        if let Ok(mib) = total_mib_str.parse::<f64>() {
            if mib > 0.0 {
                out.total_vram_gb = Some(round_dp(mib / 1024.0, 2));
            }
        }
    }
    if let Some(free_mib_str) = parts.get(2) {
        if let Ok(free_mib) = free_mib_str.parse::<f64>() {
            if free_mib > 0.0 {
                out.free_vram_mb = free_mib;
            }
        }
    }
    out
}

fn probe_nvidia_smi_sync() -> NvidiaProbeResult {
    let output = spawn_hidden_cmd("nvidia-smi")
        .args([
            "--query-gpu=name,memory.total,memory.free",
            "--format=csv,noheader,nounits",
        ])
        .output();
    match output {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            parse_nvidia_smi_output(&text)
        }
        _ => NvidiaProbeResult::default(),
    }
}

async fn probe_nvidia_smi_async() -> NvidiaProbeResult {
    let fut = spawn_hidden_tokio_cmd("nvidia-smi")
        .args([
            "--query-gpu=name,memory.total,memory.free",
            "--format=csv,noheader,nounits",
        ])
        .output();
    match tokio::time::timeout(Duration::from_secs(2), fut).await {
        Ok(Ok(out)) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            parse_nvidia_smi_output(&text)
        }
        _ => NvidiaProbeResult::default(),
    }
}

fn build_host_hardware_info(
    mem: MemoryProbe,
    nvidia: NvidiaProbeResult,
    ram_gb_override: Option<f64>,
    gpu_name_override: Option<&str>,
    has_nvidia_override: Option<bool>,
) -> HostHardwareInfo {
    let ram_gb = ram_gb_override.unwrap_or(mem.total_ram_gb);
    let has_nvidia = has_nvidia_override.unwrap_or(nvidia.has_nvidia);
    let gpu_name = gpu_name_override
        .map(str::to_string)
        .unwrap_or_else(|| {
            if !nvidia.gpu_name.is_empty() {
                nvidia.gpu_name
            } else {
                detect_windows_display_adapter()
            }
        });

    let hard_limit_gb = round_dp(ram_gb * 0.55, 2).max(8.0);
    let recommended_max_gb = if has_nvidia {
        if let Some(vram_gb) = nvidia.total_vram_gb {
            let vram_cap_gb = round_dp(vram_gb * 1.5, 2).max(12.0);
            round_dp(hard_limit_gb.min(vram_cap_gb), 2)
        } else {
            round_dp(hard_limit_gb.min((ram_gb * 0.65).max(8.0)), 2)
        }
    } else {
        hard_limit_gb.min(16.0)
    };

    HostHardwareInfo {
        ram_gb: round_dp(ram_gb, 2),
        gpu_name: if gpu_name.is_empty() {
            "Integrated / CPU Graphics".to_string()
        } else {
            gpu_name
        },
        has_discrete_nvidia_gpu: has_nvidia,
        recommended_max_model_gb: round_dp(recommended_max_gb, 2),
    }
}

pub fn detect_host_hardware(
    ram_gb_override: Option<f64>,
    gpu_name_override: Option<&str>,
    has_nvidia_override: Option<bool>,
) -> HostHardwareInfo {
    let mem = detect_system_memory();
    let nvidia = if has_nvidia_override.is_none() || gpu_name_override.is_none() {
        probe_nvidia_smi_sync()
    } else {
        NvidiaProbeResult::default()
    };
    build_host_hardware_info(
        mem,
        nvidia,
        ram_gb_override,
        gpu_name_override,
        has_nvidia_override,
    )
}

pub async fn detect_host_hardware_async(
    ram_gb_override: Option<f64>,
    gpu_name_override: Option<&str>,
    has_nvidia_override: Option<bool>,
) -> (HostHardwareInfo, MemoryProbe, f64) {
    let mem = detect_system_memory();
    let nvidia = if has_nvidia_override.is_none() || gpu_name_override.is_none() {
        probe_nvidia_smi_async().await
    } else {
        NvidiaProbeResult::default()
    };
    let free_vram_mb = nvidia.free_vram_mb;
    let info = build_host_hardware_info(
        mem,
        nvidia,
        ram_gb_override,
        gpu_name_override,
        has_nvidia_override,
    );
    (info, mem, free_vram_mb)
}

// ---------------------------------------------------------------------------
// Model Scoring & Inspection / Provisioning
// ---------------------------------------------------------------------------

pub fn parse_param_billions(param_size: &str, size_bytes: u64) -> f64 {
    static PARAM_RE: OnceLock<Regex> = OnceLock::new();
    let re = PARAM_RE.get_or_init(|| Regex::new(r"([0-9]+(?:\.[0-9]+)?)\s*([bmBM])").unwrap());
    if !param_size.is_empty() {
        if let Some(caps) = re.captures(param_size) {
            if let Ok(val) = caps[1].parse::<f64>() {
                let unit = caps[2].to_uppercase();
                return if unit == "B" {
                    val
                } else {
                    round_dp(val / 1000.0, 3)
                };
            }
        }
    }
    if size_bytes > 0 {
        return round_dp(((size_bytes as f64) / ((1024_u64.pow(3)) as f64)) / 0.6, 2);
    }
    0.0
}

pub fn score_model(
    name: &str,
    size_bytes: u64,
    details: &serde_json::Map<String, Value>,
    capabilities: Vec<String>,
    hardware: &HostHardwareInfo,
) -> OllamaModelInfo {
    let size_gb = if size_bytes > 0 {
        round_dp((size_bytes as f64) / ((1024_u64.pow(3)) as f64), 2)
    } else {
        0.0
    };
    let parameter_size = details
        .get("parameter_size")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let quantization_level = details
        .get("quantization_level")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let family = details
        .get("family")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let families: Vec<String> = details
        .get("families")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.to_lowercase())
                .collect()
        })
        .unwrap_or_default();

    let param_b = parse_param_billions(&parameter_size, size_bytes);
    let hard_limit_gb = round_dp(hardware.ram_gb * 0.55, 2).max(8.0);
    let compatible = size_gb <= hard_limit_gb.min(hardware.recommended_max_model_gb);

    let caps_lower: Vec<String> = capabilities.iter().map(|c| c.to_lowercase()).collect();
    let name_lower = name.to_lowercase();
    let is_embedding = caps_lower.iter().any(|c| c.contains("embedding"))
        || name_lower.contains("embed");
    let has_vision = caps_lower.iter().any(|c| c.contains("vision"))
        || VISION_NAME_HINTS.iter().any(|h| name_lower.contains(h))
        || families
            .iter()
            .any(|f| f.contains("clip") || f.contains("vision"));
    let has_completion = !is_embedding
        && (caps_lower.iter().any(|c| c.contains("completion"))
            || caps_lower.is_empty()
            || has_vision);
    let is_thinking_model = caps_lower.iter().any(|c| c.contains("thinking"))
        || family.to_lowercase().contains("gemma4")
        || name_lower.contains("gemma-4");

    let mut vision_score = 0.0_f64;
    let mut reasoning_score = 0.0_f64;
    let mut search_score = 0.0_f64;

    if compatible && has_vision {
        vision_score = 100.0;
        if !hardware.has_discrete_nvidia_gpu {
            if (0.5..=8.5).contains(&param_b) {
                vision_score += 40.0;
                if param_b <= 4.0 {
                    vision_score += 15.0;
                }
            } else if param_b > 20.0 {
                vision_score -= 80.0;
            } else if param_b > 12.0 {
                vision_score -= 40.0;
            }
        } else if (2.0..=14.0).contains(&param_b) {
            vision_score += 35.0;
        }
        if quantization_level.to_uppercase().contains("Q4") {
            vision_score += 15.0;
        }
        vision_score = round_dp(vision_score - size_gb * 1.2, 2).max(1.0);
    }

    if compatible && has_completion {
        reasoning_score = 100.0;
        if !hardware.has_discrete_nvidia_gpu {
            if (4.0..=9.5).contains(&param_b) {
                reasoning_score += 60.0;
                reasoning_score -= (param_b - 7.5).abs() * 0.5;
            } else if param_b > 9.5 && param_b <= 14.0 {
                reasoning_score += 36.0;
                reasoning_score -= (param_b - 10.5).abs() * 0.5;
            } else if param_b > 20.0 {
                reasoning_score -= 65.0;
            } else if param_b < 3.0 {
                reasoning_score -= 45.0;
            } else if param_b > 14.0 {
                reasoning_score -= 20.0;
            }
            if is_thinking_model {
                reasoning_score -= 12.0;
            }
        } else if (6.0..=32.0).contains(&param_b) {
            reasoning_score += 45.0;
        }
        let q_up = quantization_level.to_uppercase();
        if q_up.contains("Q4_K_M") {
            reasoning_score += 15.0;
        } else if q_up.contains("Q4") {
            reasoning_score += 10.0;
        }
        if caps_lower.iter().any(|c| c == "tools") {
            reasoning_score += 5.0;
        }
        if has_vision && param_b < 3.0 {
            reasoning_score -= 10.0;
        }
        reasoning_score = round_dp(reasoning_score - size_gb * 0.6, 2).max(1.0);

        search_score = reasoning_score;
        if caps_lower.iter().any(|c| c == "tools") {
            search_score += if hardware.has_discrete_nvidia_gpu {
                28.0
            } else {
                10.0
            };
        }
        if ["qwen2.5", "qwen3", "llama3.1", "llama3.2", "mistral"]
            .iter()
            .any(|t| name_lower.contains(t))
        {
            search_score += 18.0;
        } else if name_lower.contains("gemma-4") || name_lower.contains("gemma4") {
            search_score += if hardware.has_discrete_nvidia_gpu {
                18.0
            } else {
                4.0
            };
        }
        if !hardware.has_discrete_nvidia_gpu {
            if param_b > 9.5 {
                search_score -= 35.0;
            }
            if is_thinking_model {
                search_score -= 25.0;
            }
        }
        if param_b < 3.0 {
            search_score -= 35.0;
        }
        search_score = round_dp(search_score, 2).max(1.0);
    }

    OllamaModelInfo {
        name: name.to_string(),
        size_bytes,
        size_gb,
        parameter_size,
        param_billions: param_b,
        quantization_level,
        family,
        capabilities,
        vision_score,
        reasoning_score,
        search_score,
        compatible,
    }
}

fn ollama_client(settings: &Settings) -> Client {
    let read_s = settings.ollama_timeout_seconds.max(360.0);
    Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs_f64(read_s))
        .build()
        .unwrap_or_else(|_| Client::new())
}

pub async fn check_ollama_reachable(
    settings: Option<&Settings>,
    client: Option<&Client>,
) -> bool {
    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };
    let base_url = normalize_base(&cfg.ollama_base_url);
    let owned_client;
    let http = match client {
        Some(c) => c,
        None => {
            owned_client = Client::builder()
                .connect_timeout(Duration::from_millis(800))
                .timeout(Duration::from_millis(1200))
                .build()
                .unwrap_or_else(|_| Client::new());
            &owned_client
        }
    };
    match http.get(format!("{base_url}/api/tags")).send().await {
        Ok(resp) => resp.status().as_u16() == 200,
        Err(_) => false,
    }
}

/// Check Ollama reachability AND verify inference runner health even when the short TTL cache
/// is cold or expired, so `GET /api/health` never reports false-green `ollama_runner_healthy=true`
/// while `/api/chat` or `/api/generate` fails with HTTP 500 (e.g. missing `llama-server`).
pub async fn probe_ollama_reachability_and_runner(
    settings: Option<&Settings>,
    client: Option<&Client>,
) -> (bool, bool, String) {
    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };
    let base_url = normalize_base(&cfg.ollama_base_url);
    let owned_client;
    let http = match client {
        Some(c) => c,
        None => {
            owned_client = Client::builder()
                .connect_timeout(Duration::from_millis(800))
                .timeout(Duration::from_millis(1500))
                .build()
                .unwrap_or_else(|_| Client::new());
            &owned_client
        }
    };

    let resp = match http.get(format!("{base_url}/api/tags")).send().await {
        Ok(r) if r.status().as_u16() == 200 => r,
        _ => return (false, false, String::new()),
    };

    if let Some((healthy, err)) = get_cached_ollama_runner_health(&base_url) {
        return (true, healthy, err);
    }

    let body = resp.json::<Value>().await.unwrap_or(Value::Null);
    let model_names: Vec<String> = body
        .get("models")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    item.get("name")
                        .or_else(|| item.get("model"))
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();

    let vision_candidate = model_names.iter().find(|name| {
        let low = name.to_ascii_lowercase();
        !low.contains("embed") && VISION_NAME_HINTS.iter().any(|h| low.contains(h))
    });
    let text_candidate = model_names
        .iter()
        .find(|name| !name.to_ascii_lowercase().contains("embed"));

    let (probe_model, is_vision) = if let Some(v) = vision_candidate {
        (Some(v.as_str()), true)
    } else if let Some(t) = text_candidate {
        (Some(t.as_str()), false)
    } else {
        (None, false)
    };

    if let Some(model) = probe_model {
        let (ok, err) =
            verify_ollama_runner_health(&base_url, Some(model), is_vision, false, 6.0, client)
                .await;
        return (true, ok, err);
    }

    (true, true, String::new())
}

pub async fn inspect_ollama(
    settings: Option<&Settings>,
    hardware: Option<&HostHardwareInfo>,
    client: Option<&Client>,
    verify_runner: bool,
    force_runner_probe: bool,
) -> (OllamaStatusInfo, Vec<String>) {
    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };
    let hw = match hardware {
        Some(h) => h.clone(),
        None => detect_host_hardware_async(None, None, None).await.0,
    };
    let base_url = normalize_base(&cfg.ollama_base_url);
    let mut scoring_log: Vec<String> = Vec::new();

    let owned_client;
    let http = match client {
        Some(c) => c,
        None => {
            owned_client = ollama_client(cfg);
            &owned_client
        }
    };

    let tags_res = http.get(format!("{base_url}/api/tags")).send().await;
    let raw_models: Vec<Value> = match tags_res {
        Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
            Ok(v) => v
                .get("models")
                .and_then(|m| m.as_array())
                .cloned()
                .unwrap_or_default(),
            Err(exc) => {
                let err_msg = format!("Ollama unreachable at {base_url}: {exc}");
                scoring_log.push(err_msg.clone());
                return (
                    OllamaStatusInfo {
                        base_url,
                        reachable: false,
                        runner_healthy: false,
                        runner_error: err_msg,
                        installed_models: Vec::new(),
                        selected_vision_model: None,
                        selected_reasoning_model: None,
                        selected_search_model: None,
                        missing_required_roles: vec!["vision".to_string(), "reasoning".to_string()],
                    },
                    scoring_log,
                );
            }
        },
        Ok(resp) => {
            let err_msg = format!("Ollama unreachable at {base_url}: HTTP {}", resp.status().as_u16());
            scoring_log.push(err_msg.clone());
            return (
                OllamaStatusInfo {
                    base_url,
                    reachable: false,
                    runner_healthy: false,
                    runner_error: err_msg,
                    installed_models: Vec::new(),
                    selected_vision_model: None,
                    selected_reasoning_model: None,
                    selected_search_model: None,
                    missing_required_roles: vec!["vision".to_string(), "reasoning".to_string()],
                },
                scoring_log,
            );
        }
        Err(exc) => {
            let err_msg = format!("Ollama unreachable at {base_url}: {exc}");
            scoring_log.push(err_msg.clone());
            return (
                OllamaStatusInfo {
                    base_url,
                    reachable: false,
                    runner_healthy: false,
                    runner_error: err_msg,
                    installed_models: Vec::new(),
                    selected_vision_model: None,
                    selected_reasoning_model: None,
                    selected_search_model: None,
                    missing_required_roles: vec!["vision".to_string(), "reasoning".to_string()],
                },
                scoring_log,
            );
        }
    };

    let mut futs = Vec::with_capacity(raw_models.len());
    for item in raw_models {
        let base_url_ref = base_url.clone();
        let hw_ref = hw.clone();
        let http_c = http.clone();
        futs.push(async move {
            let model_name = item
                .get("name")
                .or_else(|| item.get("model"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if model_name.is_empty() {
                return None;
            }
            let size_bytes = item.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            let mut details = item
                .get("details")
                .and_then(|v| v.as_object())
                .cloned()
                .unwrap_or_default();
            let mut capabilities: Vec<String> = Vec::new();
            let mut log_note: Option<String> = None;

            match http_c
                .post(format!("{base_url_ref}/api/show"))
                .json(&json!({"name": model_name}))
                .send()
                .await
            {
                Ok(show_resp) if show_resp.status().as_u16() == 200 => {
                    if let Ok(show_json) = show_resp.json::<Value>().await {
                        if let Some(caps) = show_json.get("capabilities").and_then(|v| v.as_array()) {
                            capabilities = caps
                                .iter()
                                .filter_map(|c| c.as_str())
                                .map(str::to_string)
                                .collect();
                        }
                        if let Some(d_obj) = show_json.get("details").and_then(|v| v.as_object()) {
                            for (k, v) in d_obj {
                                details.insert(k.clone(), v.clone());
                            }
                        }
                    }
                }
                Ok(_) => {}
                Err(exc) => {
                    log_note = Some(format!("/api/show failed for {model_name}: {exc}"));
                }
            }

            let info = score_model(&model_name, size_bytes, &details, capabilities, &hw_ref);
            let score_msg = format!(
                "{}: {}B ({} GB, {}) compatible={} vision={} reasoning={}",
                info.name,
                info.param_billions,
                info.size_gb,
                if info.quantization_level.is_empty() {
                    "unknown"
                } else {
                    &info.quantization_level
                },
                info.compatible,
                info.vision_score,
                info.reasoning_score
            );
            Some((info, log_note, score_msg))
        });
    }

    let joined = futures_join_all(futs).await;
    let mut scored_models = Vec::new();
    for entry in joined.into_iter().flatten() {
        if let Some(note) = entry.1 {
            scoring_log.push(note);
        }
        scoring_log.push(entry.2);
        scored_models.push(entry.0);
    }

    let mut compatible_vision: Vec<&OllamaModelInfo> = scored_models
        .iter()
        .filter(|m| m.compatible && m.vision_score > 0.0)
        .collect();
    compatible_vision.sort_by(|a, b| b.vision_score.total_cmp(&a.vision_score));
    let selected_vision = compatible_vision.first().map(|m| m.name.clone());

    let mut compatible_reasoning: Vec<&OllamaModelInfo> = scored_models
        .iter()
        .filter(|m| m.compatible && m.reasoning_score > 0.0)
        .collect();
    compatible_reasoning.sort_by(|a, b| b.reasoning_score.total_cmp(&a.reasoning_score));
    let selected_reasoning = compatible_reasoning.first().map(|m| m.name.clone());

    let mut compatible_search: Vec<&OllamaModelInfo> = scored_models
        .iter()
        .filter(|m| m.compatible && m.search_score > 0.0)
        .collect();
    compatible_search.sort_by(|a, b| b.search_score.total_cmp(&a.search_score));
    let selected_search = compatible_search
        .first()
        .map(|m| m.name.clone())
        .or_else(|| selected_reasoning.clone());

    let mut runner_healthy = true;
    let mut runner_error = String::new();
    if verify_runner {
        if let Some(probe_model) = selected_vision.as_deref().or(selected_reasoning.as_deref()) {
            let is_vis = selected_vision.as_deref() == Some(probe_model);
            let (ok, err) = verify_ollama_runner_health(
                &base_url,
                Some(probe_model),
                is_vis,
                force_runner_probe,
                12.0,
                Some(http),
            )
            .await;
            runner_healthy = ok;
            runner_error = err;
            if !runner_healthy {
                scoring_log.push(format!(
                    "Runner health probe FAILED for '{probe_model}': {runner_error}"
                ));
            }
        }
    } else if let Some((ok, err)) = get_cached_ollama_runner_health(&base_url) {
        runner_healthy = ok;
        runner_error = err;
    }

    let has_dedicated_reasoning = scored_models.iter().any(|m| {
        m.compatible
            && m.reasoning_score > 0.0
            && (m.param_billions >= 3.0
                || !m
                    .capabilities
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case("vision")))
    });

    let mut missing_roles = Vec::new();
    if selected_vision.is_none() {
        missing_roles.push("vision".to_string());
    }
    if selected_reasoning.is_none() || !has_dedicated_reasoning {
        missing_roles.push("reasoning".to_string());
    }

    (
        OllamaStatusInfo {
            base_url,
            reachable: true,
            runner_healthy,
            runner_error,
            installed_models: scored_models,
            selected_vision_model: selected_vision,
            selected_reasoning_model: selected_reasoning,
            selected_search_model: selected_search,
            missing_required_roles: missing_roles,
        },
        scoring_log,
    )
}

async fn futures_join_all<F, T>(futs: Vec<F>) -> Vec<T>
where
    F: std::future::Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let sem = crate::parallel::io_semaphore();
    let total = futs.len();
    let mut set = tokio::task::JoinSet::new();
    for (idx, f) in futs.into_iter().enumerate() {
        let sem_c = sem.clone();
        set.spawn(async move {
            let _permit = sem_c.acquire_owned().await.ok();
            (idx, f.await)
        });
    }
    let mut slots: Vec<Option<T>> = (0..total).map(|_| None).collect();
    while let Some(res) = set.join_next().await {
        if let Ok((idx, val)) = res {
            slots[idx] = Some(val);
        }
    }
    slots.into_iter().flatten().collect()
}

async fn pull_model(
    http: &Client,
    base_url: &str,
    model_name: &str,
    scoring_log: &mut Vec<String>,
) -> bool {
    scoring_log.push(format!("Pulling Ollama model '{model_name}' via POST /api/pull..."));
    match http
        .post(format!("{base_url}/api/pull"))
        .json(&json!({"name": model_name, "stream": false}))
        .send()
        .await
    {
        Ok(resp) if resp.status().as_u16() == 200 => {
            scoring_log.push(format!("Successfully pulled '{model_name}'."));
            true
        }
        Ok(resp) => {
            scoring_log.push(format!(
                "Failed to pull '{model_name}': HTTP {}",
                resp.status().as_u16()
            ));
            false
        }
        Err(exc) => {
            scoring_log.push(format!("Error pulling '{model_name}': {exc}"));
            false
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn provision_ollama(
    required_vision_model: Option<&str>,
    required_reasoning_model: Option<&str>,
    required_search_model: Option<&str>,
    auto_pull: bool,
    verify_runner: bool,
    force_runner_probe: bool,
    settings: Option<&Settings>,
    hardware: Option<&HostHardwareInfo>,
    client: Option<&Client>,
) -> OllamaProvisionResponse {
    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };
    let (detected_hw, mem_probe, free_vram_mb) = match hardware {
        Some(h) => (h.clone(), detect_system_memory(), 0.0),
        None => detect_host_hardware_async(None, None, None).await,
    };
    let base_url = normalize_base(&cfg.ollama_base_url);

    // Invalidate cached health on explicit provision request.
    clear_ollama_runner_health_cache(Some(&base_url));

    let (mut status, mut scoring_log) =
        inspect_ollama(Some(cfg), Some(&detected_hw), client, false, false).await;

    if !status.reachable {
        return OllamaProvisionResponse {
            status: OllamaProvisionStatus::Unavailable,
            runner_healthy: false,
            runner_error: status.runner_error,
            selected_vision_model: None,
            selected_reasoning_model: None,
            selected_search_model: None,
            pulled_models: Vec::new(),
            installed_models: Vec::new(),
            scoring_log,
        };
    }

    let installed_names: HashSet<String> = status
        .installed_models
        .iter()
        .map(|m| m.name.clone())
        .collect();
    let mut pulled_models: Vec<String> = Vec::new();
    let mut models_to_pull: Vec<String> = Vec::new();

    if let Some(vis) = required_vision_model.filter(|s| !s.is_empty()) {
        if !installed_names.contains(vis) {
            models_to_pull.push(vis.to_string());
        }
    } else if status.missing_required_roles.iter().any(|r| r == "vision") {
        models_to_pull.push(cfg.ollama_default_vision_model.clone());
    }

    // Dynamic free RAM/VRAM tier selection for fallback reasoning model when none explicitly requested.
    let dynamic_reasoning = select_dynamic_qwen_tier(mem_probe.free_ram_gb, free_vram_mb);
    let default_reasoning = if cfg.ollama_default_reasoning_model == "qwen2.5:7b"
        && mem_probe.free_ram_gb < 12.0
        && (free_vram_mb / 1024.0) < 4.5
    {
        dynamic_reasoning.to_string()
    } else {
        cfg.ollama_default_reasoning_model.clone()
    };

    if let Some(reas) = required_reasoning_model.filter(|s| !s.is_empty()) {
        if !installed_names.contains(reas) && !models_to_pull.iter().any(|m| m == reas) {
            models_to_pull.push(reas.to_string());
        }
    } else if status
        .missing_required_roles
        .iter()
        .any(|r| r == "reasoning")
        && !models_to_pull.iter().any(|m| m == &default_reasoning)
    {
        models_to_pull.push(default_reasoning);
    }

    if let Some(srch) = required_search_model.filter(|s| !s.is_empty()) {
        if !installed_names.contains(srch) && !models_to_pull.iter().any(|m| m == srch) {
            models_to_pull.push(srch.to_string());
        }
    }

    if auto_pull && !models_to_pull.is_empty() {
        let owned_client;
        let http = match client {
            Some(c) => c,
            None => {
                owned_client = ollama_client(cfg);
                &owned_client
            }
        };
        for target in &models_to_pull {
            if pull_model(http, &base_url, target, &mut scoring_log).await {
                pulled_models.push(target.clone());
            }
        }
        let (post_status, post_log) = inspect_ollama(
            Some(cfg),
            Some(&detected_hw),
            client,
            verify_runner,
            force_runner_probe,
        )
        .await;
        status = post_status;
        scoring_log.extend(post_log);
    } else if verify_runner {
        let (probe_status, probe_log) = inspect_ollama(
            Some(cfg),
            Some(&detected_hw),
            client,
            true,
            force_runner_probe,
        )
        .await;
        status = probe_status;
        scoring_log.extend(probe_log);
    }

    let has_installed = |target: &str| status.installed_models.iter().any(|m| m.name == target);

    let selected_vision = required_vision_model
        .filter(|m| !m.is_empty() && has_installed(m))
        .map(str::to_string)
        .or(status.selected_vision_model);

    let selected_reasoning = required_reasoning_model
        .filter(|m| !m.is_empty() && has_installed(m))
        .map(str::to_string)
        .or(status.selected_reasoning_model);

    let selected_search = required_search_model
        .filter(|m| !m.is_empty() && has_installed(m))
        .map(str::to_string)
        .or(status.selected_search_model);

    let result_status = if verify_runner && !status.runner_healthy {
        OllamaProvisionStatus::RunnerError
    } else if selected_vision.is_none() && selected_reasoning.is_none() {
        OllamaProvisionStatus::Unavailable
    } else if !pulled_models.is_empty() {
        OllamaProvisionStatus::Pulled
    } else {
        OllamaProvisionStatus::Ready
    };

    OllamaProvisionResponse {
        status: result_status,
        runner_healthy: status.runner_healthy,
        runner_error: status.runner_error,
        selected_vision_model: selected_vision,
        selected_reasoning_model: selected_reasoning,
        selected_search_model: selected_search,
        pulled_models,
        installed_models: status.installed_models,
        scoring_log,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_qwen_tiers_match_free_memory_thresholds() {
        assert_eq!(select_dynamic_qwen_tier(50.0, 0.0), "qwen2.5:32b");
        assert_eq!(select_dynamic_qwen_tier(8.0, 25_000.0), "qwen2.5:32b");
        assert_eq!(select_dynamic_qwen_tier(24.0, 0.0), "qwen2.5:14b");
        assert_eq!(select_dynamic_qwen_tier(12.0, 0.0), "qwen2.5:7b");
        assert_eq!(select_dynamic_qwen_tier(6.0, 0.0), "qwen2.5:3b");
        assert_eq!(select_dynamic_qwen_tier(4.0, 1_024.0), "qwen2.5:1.5b");
    }

    #[test]
    fn runner_cache_and_error_classification() {
        let base = "http://127.0.0.1:11434";
        clear_ollama_runner_health_cache(Some(base));
        assert!(get_cached_ollama_runner_health(base).is_none());

        record_ollama_runner_health(base, true, "");
        assert_eq!(
            get_cached_ollama_runner_health(base),
            Some((true, String::new()))
        );

        clear_ollama_runner_health_cache(Some(base));
        assert!(get_cached_ollama_runner_health(base).is_none());

        assert!(is_deterministic_runner_failure("llama-server binary not found"));
        assert!(!is_deterministic_runner_failure("connection reset"));
        let msg = format_ollama_runner_remediation("error starting llama-server", Some(500));
        assert!(msg.contains("OllamaSetup.exe"));
    }

    #[test]
    fn hardware_detection_works_without_panicking() {
        let hw = detect_host_hardware(None, None, None);
        assert!(hw.ram_gb >= 1.0);
        assert!(!hw.gpu_name.is_empty());
        assert!(hw.recommended_max_model_gb >= 8.0);
    }
}
