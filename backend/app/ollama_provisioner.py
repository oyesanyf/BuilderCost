from __future__ import annotations

import asyncio
import ctypes
import re
import shutil
import subprocess
import sys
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
        if nvidia_smi:
            try:
                proc = subprocess.run(
                    [nvidia_smi, "--query-gpu=name", "--format=csv,noheader"],
                    capture_output=True,
                    text=True,
                    timeout=2.0,
                    check=False,
                )
                if proc.returncode == 0 and proc.stdout.strip():
                    detected_nvidia = True
                    detected_gpu = proc.stdout.strip().splitlines()[0].strip()
            except Exception:
                pass
        if has_nvidia is None:
            has_nvidia = detected_nvidia
        if gpu_name is None:
            gpu_name = detected_gpu if detected_gpu else _detect_windows_display_adapter()

    hard_limit_gb = max(8.0, round(ram_gb * 0.55, 2))
    recommended_max_gb = (
        round(min(hard_limit_gb, max(8.0, ram_gb * 0.65)), 2)
        if has_nvidia
        else min(16.0, hard_limit_gb)
    )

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
    if not hardware.has_discrete_nvidia_gpu:
        compatible = size_gb <= min(hard_limit_gb, hardware.recommended_max_model_gb)
    else:
        compatible = size_gb <= hard_limit_gb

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
    finally:
        if owns_client:
            await http.aclose()

    compatible_vision = [m for m in scored_models if m.compatible and m.vision_score > 0]
    compatible_vision.sort(key=lambda m: m.vision_score, reverse=True)
    selected_vision = compatible_vision[0].name if compatible_vision else None

    compatible_reasoning = [m for m in scored_models if m.compatible and m.reasoning_score > 0]
    compatible_reasoning.sort(key=lambda m: m.reasoning_score, reverse=True)
    selected_reasoning = compatible_reasoning[0].name if compatible_reasoning else None

    compatible_search = [m for m in scored_models if m.compatible and m.search_score > 0]
    compatible_search.sort(key=lambda m: m.search_score, reverse=True)
    selected_search = compatible_search[0].name if compatible_search else selected_reasoning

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
    settings: Optional[Settings] = None,
    hardware: Optional[HostHardwareInfo] = None,
    client: Optional[httpx.AsyncClient] = None,
) -> OllamaProvisionResponse:
    cfg = settings or get_settings()
    hw = hardware or detect_host_hardware()
    base_url = cfg.ollama_base_url.rstrip("/")

    status, scoring_log = await inspect_ollama(settings=cfg, hardware=hw, client=client)
    if not status.reachable:
        return OllamaProvisionResponse(
            status="unavailable",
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

        status, post_log = await inspect_ollama(settings=cfg, hardware=hw, client=client)
        scoring_log.extend(post_log)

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

    result_status: str = "pulled" if pulled_models else "ready"
    if not selected_vision and not selected_reasoning:
        result_status = "unavailable"

    return OllamaProvisionResponse(
        status=result_status,  # type: ignore[arg-type]
        selected_vision_model=selected_vision,
        selected_reasoning_model=selected_reasoning,
        selected_search_model=selected_search,
        pulled_models=pulled_models,
        installed_models=status.installed_models,
        scoring_log=scoring_log,
    )
