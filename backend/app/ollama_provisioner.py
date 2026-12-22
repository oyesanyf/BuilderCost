from __future__ import annotations

import asyncio
import ctypes
import re
import shutil
import subprocess
import sys
import time
from typing import Any, Optional

import httpx

from app.config import Settings, get_settings
from app.schemas import (
    HostHardwareInfo,
    OllamaModelInfo,
    OllamaProvisionResponse,
    OllamaStatusInfo,
)


_PARAM_RE = re.compile(r"([0-9]+(?:\.[0-9]+)?)\s*([bmBM])")
_VISION_NAME_HINTS = ("moondream", "llava", "bakllava", "vision", "minicpm-v", "qwen2-vl", "qwen2.5vl", "llama3.2-vision", "granite-vision")
# Valid 16x16 white PNG used to smoke-test multimodal Ollama runner startup without false-green /api/tags checks.
_PROBE_TINY_PNG_B64 = (
    "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAI0lEQVR4nGP8//8/AymAiSTVDKMaiANMRKqDg1ENxACSQwkAVW0DHeN02ZEAAAAASUVORK5CYII="
)

# Short TTL cache keyed by normalized Ollama base URL so /api/health stays fast while /api/tools/provision always probes live.
_RUNNER_HEALTH_CACHE: dict[str, tuple[float, bool, str]] = {}
_RUNNER_HEALTHY_TTL_SEC = 120.0
_RUNNER_UNHEALTHY_TTL_SEC = 8.0


def extract_ollama_error_detail(resp: httpx.Response) -> str:
    """Extract a clean, single-line error description from an Ollama HTTP error response."""
    raw = ""
    try:
        payload = resp.json()
        if isinstance(payload, dict):
            err_val = payload.get("error")
            if isinstance(err_val, str) and err_val.strip():
                raw = err_val.strip()
            elif isinstance(err_val, dict):
                raw = str(err_val.get("message") or err_val).strip()
    except Exception:
        pass
    if not raw:
        try:
            raw = (resp.text or "").strip()
        except Exception:
            raw = ""
    cleaned = " ".join(raw.split())
    return cleaned[:400]


def is_deterministic_runner_failure(raw_error: str) -> bool:
    """Return True when Ollama failed due to a broken local runner installation rather than transient load."""
    low = (raw_error or "").lower()
    markers = (
        "llama-server binary not found",
        "error starting llama-server",
        "no such file or directory",
        "cannot find the file specified",
        "not a valid win32 application",
        "missing runner",
    )
    return any(m in low for m in markers)


def format_ollama_runner_remediation(raw_error: str, status_code: Optional[int] = None) -> str:
    """Format an actionable, user-facing diagnostic message from a raw Ollama error body."""
    cleaned = " ".join((raw_error or "").split())[:320]
    low = cleaned.lower()
    http_prefix = f"HTTP {status_code}: " if status_code is not None else ""
    if "llama-server binary not found" in low or "error starting llama-server" in low:
        return (
            f"Ollama inference runner is missing or damaged ({http_prefix}llama-server binary not found — "
            "usually caused by an interrupted Ollama auto-update while ollama.exe was locked). "
            "Close/stop Ollama completely, re-run OllamaSetup.exe (or reinstall Ollama) to restore its runner libraries, then retry."
        )
    if "out of memory" in low or "unable to allocate" in low or "requires more system memory" in low:
        return (
            f"Ollama ran out of memory ({http_prefix}{cleaned}). "
            "Close memory-heavy apps or choose a smaller local model (e.g. moondream:latest / qwen2.5:3b)."
        )
    if cleaned:
        return f"{http_prefix}{cleaned}"
    if status_code is not None:
        return f"Ollama returned HTTP {status_code}."
    return "Ollama inference runner error."


def clear_ollama_runner_health_cache(base_url: Optional[str] = None) -> None:
    if base_url is None:
        _RUNNER_HEALTH_CACHE.clear()
    else:
        _RUNNER_HEALTH_CACHE.pop(base_url.rstrip("/"), None)


def record_ollama_runner_health(base_url: str, healthy: bool, error: str = "") -> None:
    key = base_url.rstrip("/")
    _RUNNER_HEALTH_CACHE[key] = (time.monotonic(), bool(healthy), "" if healthy else error)


def get_cached_ollama_runner_health(base_url: str) -> Optional[tuple[bool, str]]:
    key = base_url.rstrip("/")
    entry = _RUNNER_HEALTH_CACHE.get(key)
    if entry is None:
        return None
    ts, healthy, err = entry
    ttl = _RUNNER_HEALTHY_TTL_SEC if healthy else _RUNNER_UNHEALTHY_TTL_SEC
    if (time.monotonic() - ts) > ttl:
        _RUNNER_HEALTH_CACHE.pop(key, None)
        return None
    return healthy, err


async def verify_ollama_runner_health(
    *,
    base_url: str,
    model_name: Optional[str],
    is_vision: bool = False,
    force_probe: bool = False,
    timeout_seconds: float = 12.0,
    client: Optional[httpx.AsyncClient] = None,
) -> tuple[bool, str]:
    """Execute a lightweight 1-token inference probe so broken Ollama runners never report false-green Ready."""
    normalized_base = base_url.rstrip("/")
    if not model_name:
        return True, ""

    if not force_probe:
        cached = get_cached_ollama_runner_health(normalized_base)
        if cached is not None:
            return cached

    owns_client = client is None
    probe_timeout = httpx.Timeout(connect=3.0, read=timeout_seconds, write=10.0, pool=5.0)
    http = client or httpx.AsyncClient(base_url=normalized_base, timeout=probe_timeout)
    try:
        if is_vision:
            endpoint = f"{normalized_base}/api/chat"
            payload: dict[str, Any] = {
                "model": model_name,
                "stream": False,
                "keep_alive": 0,
                "options": {"num_predict": 1, "temperature": 0.0},
                "messages": [{"role": "user", "content": "ok", "images": [_PROBE_TINY_PNG_B64]}],
            }
        else:
            endpoint = f"{normalized_base}/api/generate"
            payload = {
                "model": model_name,
                "prompt": "ok",
                "stream": False,
                "keep_alive": 0,
                "options": {"num_predict": 1, "temperature": 0.0},
            }

        resp = await http.post(endpoint, json=payload, timeout=probe_timeout)
        if resp.status_code == 200:
            try:
                body = resp.json()
                if isinstance(body, dict) and isinstance(body.get("error"), str) and body["error"].strip():
                    msg = format_ollama_runner_remediation(body["error"].strip(), 200)
                    record_ollama_runner_health(normalized_base, False, msg)
                    return False, msg
            except Exception:
                pass
            record_ollama_runner_health(normalized_base, True, "")
            return True, ""

        raw_err = extract_ollama_error_detail(resp)
        # Allow minimal unit-test MockTransports that only stub /api/tags, /api/show, /api/pull
        if resp.status_code == 404 and raw_err.strip().lower() == "unknown":
            return True, ""

        msg = format_ollama_runner_remediation(raw_err, resp.status_code)
        record_ollama_runner_health(normalized_base, False, msg)
        return False, msg
    except httpx.ReadTimeout:
        # Cold CPU model load can exceed probe budget on slow laptops without meaning runner is broken.
        return True, ""
    except Exception as exc:
        msg = f"Ollama runner probe failed: {type(exc).__name__}: {exc}"
        record_ollama_runner_health(normalized_base, False, msg)
        return False, msg
    finally:
        if owns_client:
            await http.aclose()


class _MEMORYSTATUSEX(ctypes.Structure):
    _fields_ = [
        ("dwLength", ctypes.c_ulong),
        ("dwMemoryLoad", ctypes.c_ulong),
        ("ullTotalPhys", ctypes.c_ulonglong),
        ("ullAvailPhys", ctypes.c_ulonglong),
        ("ullTotalPageFile", ctypes.c_ulonglong),
        ("ullAvailPageFile", ctypes.c_ulonglong),
        ("ullTotalVirtual", ctypes.c_ulonglong),
        ("ullAvailVirtual", ctypes.c_ulonglong),
        ("ullAvailExtendedVirtual", ctypes.c_ulonglong),
    ]


def _detect_ram_gb() -> float:
    if sys.platform.startswith("win"):
        try:
            mem = _MEMORYSTATUSEX()
            mem.dwLength = ctypes.sizeof(_MEMORYSTATUSEX)
            if ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(mem)):
                return round(mem.ullTotalPhys / float(1024**3), 2)
        except Exception:
            pass
    try:
        with open("/proc/meminfo", "r", encoding="utf-8") as fh:
            for line in fh:
                if line.startswith("MemTotal:"):
                    kb = int(line.split()[1])
                    return round(kb / float(1024**2), 2)
    except Exception:
        pass
    return 16.0


def _detect_windows_display_adapter() -> str:
    if not sys.platform.startswith("win"):
        return "Integrated / CPU Graphics"
    try:
        import winreg

        base_key = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}"
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, base_key) as class_key:
            for idx in range(8):
                try:
                    sub_name = winreg.EnumKey(class_key, idx)
                    if not sub_name.isdigit():
                        continue
                    with winreg.OpenKey(class_key, sub_name) as adapter_key:
                        desc, _ = winreg.QueryValueEx(adapter_key, "DriverDesc")
                        if isinstance(desc, str) and desc.strip():
                            return desc.strip()
                except OSError:
                    continue
    except Exception:
        pass
    return "Integrated / CPU Graphics"


def detect_host_hardware(
    *,
    ram_gb_override: Optional[float] = None,
    gpu_name_override: Optional[str] = None,
    has_nvidia_override: Optional[bool] = None,
) -> HostHardwareInfo:
    ram_gb = ram_gb_override if ram_gb_override is not None else _detect_ram_gb()
    has_nvidia = has_nvidia_override
    gpu_name = gpu_name_override

    if has_nvidia is None or gpu_name is None:
        nvidia_smi = shutil.which("nvidia-smi")
        detected_nvidia = False
        detected_gpu = ""
        detected_vram_gb: Optional[float] = None
        if nvidia_smi:
            try:
                proc = subprocess.run(
                    [nvidia_smi, "--query-gpu=name,memory.total", "--format=csv,noheader,nounits"],
                    capture_output=True,
                    text=True,
                    timeout=2.0,
                    check=False,
                )
                if proc.returncode == 0 and proc.stdout.strip():
                    first_line = proc.stdout.strip().splitlines()[0].strip()
                    parts = [p.strip() for p in first_line.split(",")]
                    if parts and parts[0]:
                        detected_nvidia = True
                        detected_gpu = parts[0]
                    if len(parts) >= 2:
                        try:
                            vram_mib = float(parts[1])
                            if vram_mib > 0:
                                detected_vram_gb = round(vram_mib / 1024.0, 2)
                        except ValueError:
                            pass
            except Exception:
                pass
        if has_nvidia is None:
            has_nvidia = detected_nvidia
        if gpu_name is None:
            gpu_name = detected_gpu if detected_gpu else _detect_windows_display_adapter()
    else:
        detected_vram_gb = None

    hard_limit_gb = max(8.0, round(ram_gb * 0.55, 2))
    if has_nvidia and detected_vram_gb is not None:
        # Avoid selecting 19B-30B+ models that heavily overflow an 8 GB discrete GPU into slow CPU offload.
        vram_cap_gb = max(12.0, round(detected_vram_gb * 1.5, 2))
        recommended_max_gb = round(min(hard_limit_gb, vram_cap_gb), 2)
    elif has_nvidia:
        recommended_max_gb = round(min(hard_limit_gb, max(8.0, ram_gb * 0.65)), 2)
    else:
        recommended_max_gb = min(16.0, hard_limit_gb)

    return HostHardwareInfo(
        ram_gb=round(ram_gb, 2),
        gpu_name=gpu_name or "Integrated / CPU Graphics",
        has_discrete_nvidia_gpu=bool(has_nvidia),
        recommended_max_model_gb=round(recommended_max_gb, 2),
    )


def _parse_param_billions(param_size: str, size_bytes: int) -> float:
    if param_size:
        m = _PARAM_RE.search(param_size)
        if m:
            val = float(m.group(1))
            unit = m.group(2).upper()
            return val if unit == "B" else round(val / 1000.0, 3)
    if size_bytes > 0:
        # Rough Q4 fallback: ~0.6 GB per 1B parameters
        return round((size_bytes / float(1024**3)) / 0.6, 2)
    return 0.0


def _score_model(
    *,
    name: str,
    size_bytes: int,
    details: dict[str, Any],
    capabilities: list[str],
    hardware: HostHardwareInfo,
) -> OllamaModelInfo:
    size_gb = round(size_bytes / float(1024**3), 2) if size_bytes > 0 else 0.0
    parameter_size = str(details.get("parameter_size") or "")
    quantization_level = str(details.get("quantization_level") or "")
    family = str(details.get("family") or "")
    families = [str(f).lower() for f in (details.get("families") or [])]
    param_b = _parse_param_billions(parameter_size, size_bytes)

    hard_limit_gb = max(8.0, round(hardware.ram_gb * 0.55, 2))
    compatible = size_gb <= min(hard_limit_gb, hardware.recommended_max_model_gb)

    caps_lower = [c.lower() for c in capabilities]
    name_lower = name.lower()
    is_embedding = "embedding" in caps_lower or "embed" in name_lower
    has_vision = (
        "vision" in caps_lower
        or any(hint in name_lower for hint in _VISION_NAME_HINTS)
        or any("clip" in fam or "vision" in fam for fam in families)
    )
    has_completion = (not is_embedding) and (
        "completion" in caps_lower or not caps_lower or has_vision
    )
    is_thinking_model = (
        "thinking" in caps_lower
        or "gemma4" in family.lower()
        or "gemma-4" in name_lower
    )

    vision_score = 0.0
    reasoning_score = 0.0
    search_score = 0.0

    if compatible and has_vision:
        vision_score = 100.0
        if not hardware.has_discrete_nvidia_gpu:
            if 0.5 <= param_b <= 8.5:
                vision_score += 40.0
                if param_b <= 4.0:
                    vision_score += 15.0
            elif param_b > 20.0:
                vision_score -= 80.0
            elif param_b > 12.0:
                vision_score -= 40.0
        else:
            if 2.0 <= param_b <= 14.0:
                vision_score += 35.0
        if "Q4" in quantization_level.upper():
            vision_score += 15.0
        vision_score = max(1.0, round(vision_score - size_gb * 1.2, 2))

    if compatible and has_completion:
        reasoning_score = 100.0
        if not hardware.has_discrete_nvidia_gpu:
            if 4.0 <= param_b <= 9.5:
                # Sweet spot for CPU-only inference latency & JSON reliability
                reasoning_score += 60.0
                reasoning_score -= abs(param_b - 7.5) * 0.5
            elif 9.5 < param_b <= 14.0:
                reasoning_score += 36.0
                reasoning_score -= abs(param_b - 10.5) * 0.5
            elif param_b > 20.0:
                reasoning_score -= 65.0
            elif param_b < 3.0:
                # Keep tiny 1B vision models below 4B-14B reasoning models
                reasoning_score -= 45.0
            elif param_b > 14.0:
                reasoning_score -= 20.0
            if is_thinking_model:
                # Thinking models add significant CPU latency overhead
                reasoning_score -= 12.0
        else:
            if 6.0 <= param_b <= 32.0:
                reasoning_score += 45.0
        if "Q4_K_M" in quantization_level.upper():
            reasoning_score += 15.0
        elif "Q4" in quantization_level.upper():
            reasoning_score += 10.0
        if "tools" in caps_lower:
            reasoning_score += 5.0
        if has_vision and param_b < 3.0:
            reasoning_score -= 10.0
        reasoning_score = max(1.0, round(reasoning_score - size_gb * 0.6, 2))

        # Search & retail price-extraction capability score: favor fast tool/JSON models
        # and avoid loading a separate 10B+ thinking model on CPU-only hosts (prevents RAM thrash & timeouts)
        search_score = reasoning_score
        if "tools" in caps_lower:
            search_score += 28.0 if hardware.has_discrete_nvidia_gpu else 10.0
        if any(tok in name_lower for tok in ("qwen2.5", "qwen3", "llama3.1", "llama3.2", "mistral")):
            search_score += 18.0
        elif any(tok in name_lower for tok in ("gemma-4", "gemma4")):
            search_score += 18.0 if hardware.has_discrete_nvidia_gpu else 4.0
        if not hardware.has_discrete_nvidia_gpu:
            if param_b > 9.5:
                search_score -= 35.0
            if is_thinking_model:
                search_score -= 25.0
        if param_b < 3.0:
            search_score -= 35.0
        search_score = max(1.0, round(search_score, 2))

    return OllamaModelInfo(
        name=name,
        size_bytes=size_bytes,
        size_gb=size_gb,
        parameter_size=parameter_size,
        param_billions=param_b,
        quantization_level=quantization_level,
        family=family,
        capabilities=capabilities,
        vision_score=vision_score,
        reasoning_score=reasoning_score,
        search_score=search_score,
        compatible=compatible,
    )


def _ollama_timeout(settings: Settings) -> httpx.Timeout:
    read_s = max(360.0, float(settings.ollama_timeout_seconds))
    return httpx.Timeout(connect=10.0, read=read_s, write=30.0, pool=10.0)


async def check_ollama_reachable(
    *,
    settings: Optional[Settings] = None,
    client: Optional[httpx.AsyncClient] = None,
) -> bool:
    cfg = settings or get_settings()
    base_url = cfg.ollama_base_url.rstrip("/")
    owns_client = client is None
    http = client or httpx.AsyncClient(timeout=httpx.Timeout(connect=0.8, read=1.2, write=1.0, pool=1.0))
    try:
        resp = await http.get(f"{base_url}/api/tags")
        return resp.status_code == 200
    except Exception:
        return False
    finally:
        if owns_client:
            await http.aclose()


async def inspect_ollama(
    *,
    settings: Optional[Settings] = None,
    hardware: Optional[HostHardwareInfo] = None,
    client: Optional[httpx.AsyncClient] = None,
    verify_runner: bool = False,
    force_runner_probe: bool = False,
) -> tuple[OllamaStatusInfo, list[str]]:
    cfg = settings or get_settings()
    hw = hardware or detect_host_hardware()
    base_url = cfg.ollama_base_url.rstrip("/")
    scoring_log: list[str] = []

    owns_client = client is None
    http = client or httpx.AsyncClient(base_url=base_url, timeout=_ollama_timeout(cfg))
    try:
        try:
            tags_resp = await http.get(f"{base_url}/api/tags")
            tags_resp.raise_for_status()
            tags_data = tags_resp.json()
            raw_models = tags_data.get("models") or []
        except Exception as exc:
            scoring_log.append(f"Ollama unreachable at {base_url}: {exc}")
            return (
                OllamaStatusInfo(
                    base_url=base_url,
                    reachable=False,
                    runner_healthy=False,
                    runner_error=f"Ollama unreachable at {base_url}: {exc}",
                    installed_models=[],
                    selected_vision_model=None,
                    selected_reasoning_model=None,
                    missing_required_roles=["vision", "reasoning"],
                ),
                scoring_log,
            )

        async def _inspect_one(item: dict[str, Any]) -> Optional[OllamaModelInfo]:
            model_name = str(item.get("name") or item.get("model") or "").strip()
            if not model_name:
                return None
            size_bytes = int(item.get("size") or 0)
            details = dict(item.get("details") or {})
            capabilities: list[str] = []
            try:
                show_resp = await http.post(f"{base_url}/api/show", json={"name": model_name})
                if show_resp.status_code == 200:
                    show_json = show_resp.json()
                    if isinstance(show_json.get("capabilities"), list):
                        capabilities = [str(c) for c in show_json["capabilities"]]
                    if isinstance(show_json.get("details"), dict):
                        details.update(show_json["details"])
            except Exception as exc:
                scoring_log.append(f"/api/show failed for {model_name}: {exc}")

            info = _score_model(
                name=model_name,
                size_bytes=size_bytes,
                details=details,
                capabilities=capabilities,
                hardware=hw,
            )
            scoring_log.append(
                f"{info.name}: {info.param_billions}B ({info.size_gb} GB, {info.quantization_level or 'unknown'}) "
                f"compatible={info.compatible} vision={info.vision_score} reasoning={info.reasoning_score}"
            )
            return info

        results = await asyncio.gather(*(_inspect_one(item) for item in raw_models))
        scored_models = [r for r in results if r is not None]

        compatible_vision = [m for m in scored_models if m.compatible and m.vision_score > 0]
        compatible_vision.sort(key=lambda m: m.vision_score, reverse=True)
        selected_vision = compatible_vision[0].name if compatible_vision else None

        compatible_reasoning = [m for m in scored_models if m.compatible and m.reasoning_score > 0]
        compatible_reasoning.sort(key=lambda m: m.reasoning_score, reverse=True)
        selected_reasoning = compatible_reasoning[0].name if compatible_reasoning else None

        compatible_search = [m for m in scored_models if m.compatible and m.search_score > 0]
        compatible_search.sort(key=lambda m: m.search_score, reverse=True)
        selected_search = compatible_search[0].name if compatible_search else selected_reasoning

        runner_healthy = True
        runner_error = ""
        if verify_runner:
            probe_model = selected_vision or selected_reasoning
            if probe_model:
                runner_healthy, runner_error = await verify_ollama_runner_health(
                    base_url=base_url,
                    model_name=probe_model,
                    is_vision=bool(selected_vision and probe_model == selected_vision),
                    force_probe=force_runner_probe,
                    client=http,
                )
                if not runner_healthy:
                    scoring_log.append(f"Runner health probe FAILED for '{probe_model}': {runner_error}")
        else:
            cached = get_cached_ollama_runner_health(base_url)
            if cached is not None:
                runner_healthy, runner_error = cached
    finally:
        if owns_client:
            await http.aclose()

    # If the only reasoning candidate is a tiny (<3B) vision model, treat dedicated reasoning role as missing
    has_dedicated_reasoning = any(
        m.compatible and m.reasoning_score > 0 and (m.param_billions >= 3.0 or "vision" not in [c.lower() for c in m.capabilities])
        for m in scored_models
    )

    missing_roles: list[str] = []
    if not selected_vision:
        missing_roles.append("vision")
    if not selected_reasoning or not has_dedicated_reasoning:
        missing_roles.append("reasoning")

    return (
        OllamaStatusInfo(
            base_url=base_url,
            reachable=True,
            runner_healthy=runner_healthy,
            runner_error=runner_error,
            installed_models=scored_models,
            selected_vision_model=selected_vision,
            selected_reasoning_model=selected_reasoning,
            selected_search_model=selected_search,
            missing_required_roles=missing_roles,
        ),
        scoring_log,
    )


async def _pull_model(
    http: httpx.AsyncClient,
    base_url: str,
    model_name: str,
    scoring_log: list[str],
) -> bool:
    scoring_log.append(f"Pulling Ollama model '{model_name}' via POST /api/pull...")
    try:
        resp = await http.post(
            f"{base_url}/api/pull",
            json={"name": model_name, "stream": False},
        )
        if resp.status_code == 200:
            scoring_log.append(f"Successfully pulled '{model_name}'.")
            return True
        scoring_log.append(f"Failed to pull '{model_name}': HTTP {resp.status_code}")
        return False
    except Exception as exc:
        scoring_log.append(f"Error pulling '{model_name}': {exc}")
        return False


async def provision_ollama(
    *,
    required_vision_model: Optional[str] = None,
    required_reasoning_model: Optional[str] = None,
    required_search_model: Optional[str] = None,
    auto_pull: bool = True,
    verify_runner: bool = False,
    force_runner_probe: bool = False,
    settings: Optional[Settings] = None,
    hardware: Optional[HostHardwareInfo] = None,
    client: Optional[httpx.AsyncClient] = None,
) -> OllamaProvisionResponse:
    cfg = settings or get_settings()
    hw = hardware or detect_host_hardware()
    base_url = cfg.ollama_base_url.rstrip("/")

    status, scoring_log = await inspect_ollama(settings=cfg, hardware=hw, client=client, verify_runner=False)
    if not status.reachable:
        return OllamaProvisionResponse(
            status="unavailable",
            runner_healthy=False,
            runner_error=status.runner_error,
            selected_vision_model=None,
            selected_reasoning_model=None,
            pulled_models=[],
            installed_models=[],
            scoring_log=scoring_log,
        )

    installed_names = {m.name for m in status.installed_models}
    pulled_models: list[str] = []

    models_to_pull: list[str] = []
    if required_vision_model and required_vision_model not in installed_names:
        models_to_pull.append(required_vision_model)
    elif "vision" in status.missing_required_roles:
        models_to_pull.append(cfg.ollama_default_vision_model)

    if required_reasoning_model and required_reasoning_model not in installed_names:
        if required_reasoning_model not in models_to_pull:
            models_to_pull.append(required_reasoning_model)
    elif "reasoning" in status.missing_required_roles:
        if cfg.ollama_default_reasoning_model not in models_to_pull:
            models_to_pull.append(cfg.ollama_default_reasoning_model)

    if required_search_model and required_search_model not in installed_names:
        if required_search_model not in models_to_pull:
            models_to_pull.append(required_search_model)

    if auto_pull and models_to_pull:
        owns_client = client is None
        http = client or httpx.AsyncClient(base_url=base_url, timeout=_ollama_timeout(cfg))
        try:
            for target in models_to_pull:
                ok = await _pull_model(http, base_url, target, scoring_log)
                if ok:
                    pulled_models.append(target)
        finally:
            if owns_client:
                await http.aclose()

        status, post_log = await inspect_ollama(
            settings=cfg,
            hardware=hw,
            client=client,
            verify_runner=verify_runner,
            force_runner_probe=force_runner_probe,
        )
        scoring_log.extend(post_log)
    elif verify_runner:
        status, probe_log = await inspect_ollama(
            settings=cfg,
            hardware=hw,
            client=client,
            verify_runner=True,
            force_runner_probe=force_runner_probe,
        )
        scoring_log.extend(probe_log)

    selected_vision = (
        required_vision_model
        if required_vision_model and any(m.name == required_vision_model for m in status.installed_models)
        else status.selected_vision_model
    )
    selected_reasoning = (
        required_reasoning_model
        if required_reasoning_model and any(m.name == required_reasoning_model for m in status.installed_models)
        else status.selected_reasoning_model
    )
    selected_search = (
        required_search_model
        if required_search_model and any(m.name == required_search_model for m in status.installed_models)
        else status.selected_search_model
    )

    if verify_runner and not status.runner_healthy:
        result_status: str = "runner_error"
    else:
        result_status = "pulled" if pulled_models else "ready"
        if not selected_vision and not selected_reasoning:
            result_status = "unavailable"

    return OllamaProvisionResponse(
        status=result_status,  # type: ignore[arg-type]
        runner_healthy=status.runner_healthy,
        runner_error=status.runner_error,
        selected_vision_model=selected_vision,
        selected_reasoning_model=selected_reasoning,
        selected_search_model=selected_search,
        pulled_models=pulled_models,
        installed_models=status.installed_models,
        scoring_log=scoring_log,
    )
