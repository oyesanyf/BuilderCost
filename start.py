#!/usr/bin/env python3
"""BuilderCost Studio — One-command auto-provisioning launcher (Python stdlib only).

Idempotently verifies and auto-provisions all required tools & runtimes:
  1. Python backend virtual environment (backend/.venv) & requirements.txt
  2. Node.js frontend dependencies (frontend/node_modules)
  3. Lean 4 toolchain (elan / lake) & formal validator binary
  4. Local Ollama CLI & background service (http://127.0.0.1:11434)
  5. FastAPI backend + Node.js Express Web UI + Ollama model provisioning

Usage:
  python start.py
  python start.py --backend-port 8000 --frontend-port 3000
  python start.py --no-open
  python start.py --check-only
"""

from __future__ import annotations

import argparse
import json
import os
import platform


def _disabled_wmi_query(*_args, **_kwargs):
    raise OSError("WMI query disabled to prevent stalled winmgmt RPC hangs")


if os.name == "nt" and hasattr(platform, "_wmi_query"):
    # Prevent stalled Windows WMI RPC from hanging platform.system() during service/launcher startup
    # across CPython 3.12-3.14 (stdlib catches OSError and falls back to sys.getwindowsversion()).
    platform._wmi_query = _disabled_wmi_query  # type: ignore[attr-defined]
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
import webbrowser
import zipfile
from datetime import datetime, timezone
from pathlib import Path
from typing import Optional

IS_WINDOWS = os.name == "nt"
ROOT_DIR = Path(__file__).resolve().parent
LEAN_DIR = ROOT_DIR / "lean_validator"
LEAN_BIN_NAME = "buildercost_validator.exe" if IS_WINDOWS else "buildercost_validator"
LEAN_EXE = LEAN_DIR / ".lake" / "build" / "bin" / LEAN_BIN_NAME
BACKEND_DIR = ROOT_DIR / "backend"
_VENV_ENV = os.environ.get("BUILDERCOST_VENV_DIR", "").strip()
VENV_DIR = Path(_VENV_ENV) if _VENV_ENV else (BACKEND_DIR / ".venv")
VENV_PYTHON = VENV_DIR / ("Scripts/python.exe" if IS_WINDOWS else "bin/python")
REQUIREMENTS_TXT = BACKEND_DIR / "requirements.txt"
FRONTEND_DIR = ROOT_DIR / "frontend"
EXPRESS_DIR = FRONTEND_DIR / "node_modules" / "express"

LEAN_TOOLCHAIN = "leanprover/lean4:v4.36.0"
ELAN_WINDOWS_URLS = (
    "https://github.com/leanprover/elan/releases/latest/download/elan-x86_64-pc-windows-msvc.zip",
    "https://raw.githubusercontent.com/leanprover/elan/master/elan-init.exe",
)
ELAN_POSIX_URL = "https://elan.lean-lang.org/elan-init.sh"
OLLAMA_WINDOWS_SETUP_URL = "https://ollama.com/download/OllamaSetup.exe"
OLLAMA_MACOS_ZIP_URL = "https://ollama.com/download/Ollama-darwin.zip"
OLLAMA_LINUX_INSTALL_URL = "https://ollama.com/install.sh"

REQUIRED_IMPORTS_CHECK = (
    "import fastapi, uvicorn, httpx, PIL, pypdfium2, pydantic, pydantic_settings, ddgs, openpyxl, playwright"
)


def log(msg: str, level: str = "INFO") -> None:
    prefix = f"[BuilderCost]" if level == "INFO" else f"[BuilderCost:{level}]"
    print(f"{prefix} {msg}", flush=True)


def run_checked(
    cmd: list[str],
    *,
    cwd: Optional[Path] = None,
    env: Optional[dict[str, str]] = None,
    label: Optional[str] = None,
) -> None:
    res = subprocess.run(cmd, cwd=str(cwd) if cwd else None, env=env)
    if res.returncode != 0:
        name = label or " ".join(cmd)
        raise RuntimeError(f"{name} failed with exit code {res.returncode}")


def is_port_available(host: str, port: int) -> bool:
    """Return True iff TCP (host, port) can be exclusively bound right now."""
    if port <= 0 or port > 65535:
        return False
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        if IS_WINDOWS and hasattr(socket, "SO_EXCLUSIVEADDRUSE"):
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
        sock.bind((host, port))
        return True
    except OSError:
        return False
    finally:
        sock.close()


def pick_available_port(
    host: str,
    preferred_port: int,
    *,
    exclude: Optional[set[int]] = None,
    strict: bool = False,
    max_attempts: int = 100,
) -> int:
    """Resolve an available TCP port, falling back dynamically when preferred_port is busy."""
    excluded = set(exclude or ())
    if preferred_port == 0:
        for _ in range(20):
            sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            try:
                sock.bind((host, 0))
                assigned = int(sock.getsockname()[1])
            finally:
                sock.close()
            if assigned not in excluded:
                return assigned
        raise RuntimeError(f"Could not allocate an ephemeral free port on {host}.")

    if preferred_port not in excluded and is_port_available(host, preferred_port):
        return preferred_port

    if strict:
        raise RuntimeError(
            f"Requested port {preferred_port} on {host} is already in use (--strict-ports enabled)."
        )

    for offset in range(1, max_attempts + 1):
        candidate = preferred_port + offset
        if candidate > 65535:
            break
        if candidate in excluded:
            continue
        if is_port_available(host, candidate):
            return candidate

    # Final fallback: ask OS for any free ephemeral port
    return pick_available_port(host, 0, exclude=excluded, strict=False)


def http_get_ok(url: str, timeout: float = 2.0) -> bool:
    req = urllib.request.Request(url, method="GET")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return resp.status == 200
    except Exception:
        return False


def download_file(url: str, dest: Path, timeout: float = 120.0) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    req = urllib.request.Request(
        url,
        headers={"User-Agent": "BuilderCostStarter/1.0"},
    )
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        if resp.status != 200:
            raise RuntimeError(f"HTTP {resp.status} downloading {url}")
        with dest.open("wb") as fh:
            shutil.copyfileobj(resp, fh)


def wait_endpoint_ready(
    url: str,
    proc: Optional[subprocess.Popen[bytes]],
    label: str,
    timeout_seconds: float = 120.0,
) -> None:
    deadline = time.monotonic() + timeout_seconds
    while time.monotonic() < deadline:
        if proc is not None:
            rc = proc.poll()
            if rc is not None:
                raise RuntimeError(f"{label} exited prematurely with code {rc}.")
        if http_get_ok(url, timeout=5.0):
            return
        time.sleep(0.4)
    raise TimeoutError(f"Timed out waiting for {label} at {url}")


def find_ollama_exe(path_env: Optional[str] = None) -> Optional[str]:
    found = shutil.which("ollama", path=path_env)
    if found:
        return found
    candidates: list[Path] = []
    if IS_WINDOWS:
        local_app = os.environ.get("LOCALAPPDATA", "")
        prog_files = os.environ.get("ProgramFiles", r"C:\Program Files")
        if local_app:
            candidates.extend(
                [
                    Path(local_app) / "Programs" / "Ollama" / "ollama.exe",
                    Path(local_app) / "Ollama" / "ollama.exe",
                ]
            )
        candidates.append(Path(prog_files) / "Ollama" / "ollama.exe")
        users_root = Path(os.environ.get("SystemDrive", "C:") + "\\Users")
        if users_root.is_dir():
            for user_dir in sorted(users_root.iterdir()):
                if not user_dir.is_dir():
                    continue
                for rel in ("AppData/Local/Programs/Ollama/ollama.exe", "AppData/Local/Ollama/ollama.exe"):
                    cand = user_dir / rel
                    if cand.is_file():
                        candidates.append(cand)
    elif platform.system() == "Darwin":
        candidates.extend(
            [
                Path("/Applications/Ollama.app/Contents/Resources/ollama"),
                Path.home() / "Applications" / "Ollama.app" / "Contents" / "Resources" / "ollama",
                Path("/opt/homebrew/bin/ollama"),
                Path("/usr/local/bin/ollama"),
            ]
        )
    else:
        candidates.extend(
            [
                Path("/usr/local/bin/ollama"),
                Path("/usr/bin/ollama"),
                Path.home() / ".local" / "bin" / "ollama",
            ]
        )
    for cand in candidates:
        if cand.is_file():
            return str(cand)
    return None


def find_npm_exe(path_env: Optional[str] = None) -> Optional[str]:
    if IS_WINDOWS:
        return shutil.which("npm.cmd", path=path_env) or shutil.which("npm", path=path_env)
    return shutil.which("npm", path=path_env)


def prepend_elan_to_path(env: dict[str, str]) -> Path:
    elan_bin = Path.home() / ".elan" / "bin"
    if elan_bin.is_dir():
        cur_path = env.get("PATH", "")
        parts = cur_path.split(os.pathsep) if cur_path else []
        if str(elan_bin) not in parts:
            env["PATH"] = f"{elan_bin}{os.pathsep}{cur_path}" if cur_path else str(elan_bin)
    return elan_bin


# ==============================================================================
# Step 1: Python .venv & Dependencies
# ==============================================================================
def ensure_python_venv() -> Path:
    log("Step 1/5: Checking Python virtual environment...")
    python_ready = False
    if VENV_PYTHON.is_file():
        probe = subprocess.run(
            [str(VENV_PYTHON), "-c", REQUIRED_IMPORTS_CHECK],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        python_ready = probe.returncode == 0

    if not python_ready:
        if not VENV_PYTHON.is_file():
            log(f"Creating Python virtual environment in {VENV_DIR}...")
            run_checked([sys.executable, "-m", "venv", str(VENV_DIR)], label="python -m venv")
            if not VENV_PYTHON.is_file():
                raise RuntimeError(f"Failed to create Python virtual environment at {VENV_DIR}")

        if not REQUIREMENTS_TXT.is_file():
            raise FileNotFoundError(f"Backend requirements file not found at {REQUIREMENTS_TXT}")

        log("Installing Python backend packages from requirements.txt...")
        run_checked(
            [str(VENV_PYTHON), "-m", "pip", "install", "-r", str(REQUIREMENTS_TXT)],
            cwd=BACKEND_DIR,
            label="pip install -r requirements.txt",
        )

    log(f"Python backend environment ready: {VENV_PYTHON}")
    return VENV_PYTHON


# ==============================================================================
# Step 2: Node.js frontend/node_modules
# ==============================================================================
def ensure_node_frontend(env: dict[str, str]) -> str:
    log("Step 2/5: Checking Node.js frontend dependencies...")
    node_exe = shutil.which("node", path=env.get("PATH"))
    if not node_exe:
        raise RuntimeError("Node.js ('node') not found on PATH. Install Node.js 18+ and re-run start.py.")

    if not EXPRESS_DIR.is_dir():
        npm_exe = find_npm_exe(env.get("PATH"))
        if not npm_exe:
            raise RuntimeError("npm executable not found on PATH. Install Node.js/npm and re-run start.py.")
        log(f"Installing Node.js frontend dependencies via {Path(npm_exe).name}...")
        run_checked([npm_exe, "install"], cwd=FRONTEND_DIR, env=env, label="npm install")

    log("Node.js frontend dependencies ready.")
    return node_exe


# ==============================================================================
# Step 3: Lean 4 Toolchain & buildercost_validator binary
# ==============================================================================
def ensure_lean_validator(env: dict[str, str]) -> Path:
    log("Step 3/5: Checking Lean 4 toolchain and validator binary...")
    elan_bin = prepend_elan_to_path(env)
    if LEAN_EXE.is_file():
        log(f"Lean 4 validator binary ready: {LEAN_EXE}")
        return LEAN_EXE

    lake_name = "lake.exe" if IS_WINDOWS else "lake"
    lake_exe = shutil.which(lake_name, path=env.get("PATH")) or shutil.which("lake", path=env.get("PATH"))

    if not lake_exe:
        log(f"{lake_name} not found; installing official elan ({LEAN_TOOLCHAIN})...")
        with tempfile.TemporaryDirectory(prefix="buildercost_elan_") as tmpdir:
            tmp_path = Path(tmpdir)
            if IS_WINDOWS:
                installer = tmp_path / "elan-init.exe"
                downloaded = False
                for url in ELAN_WINDOWS_URLS:
                    try:
                        if url.lower().endswith(".zip"):
                            zip_dest = tmp_path / "elan-win.zip"
                            download_file(url, zip_dest, timeout=60.0)
                            with zipfile.ZipFile(zip_dest, "r") as zf:
                                zf.extractall(tmp_path / "elan-win")
                            found_inits = list((tmp_path / "elan-win").rglob("elan-init.exe"))
                            if found_inits and found_inits[0].stat().st_size > 0:
                                installer = found_inits[0]
                                downloaded = True
                                break
                        else:
                            download_file(url, installer, timeout=60.0)
                            if installer.is_file() and installer.stat().st_size > 0:
                                downloaded = True
                                break
                    except Exception as exc:
                        log(f"Download attempt failed from {url}: {exc}", level="WARN")
                if not downloaded:
                    raise RuntimeError(
                        "Unable to download elan-init.exe (network unavailable or blocked). "
                        "Install elan manually and re-run start.py."
                    )
                run_checked(
                    [str(installer), "-y", "--default-toolchain", LEAN_TOOLCHAIN],
                    env=env,
                    label="elan-init.exe",
                )
            else:
                installer = tmp_path / "elan-init.sh"
                download_file(ELAN_POSIX_URL, installer, timeout=60.0)
                run_checked(
                    ["sh", str(installer), "-y", "--default-toolchain", LEAN_TOOLCHAIN],
                    env=env,
                    label="elan-init.sh",
                )

        prepend_elan_to_path(env)
        lake_exe = shutil.which(lake_name, path=env.get("PATH")) or shutil.which("lake", path=env.get("PATH"))
        if not lake_exe:
            raise RuntimeError(f"elan finished, but {lake_name} was not found on PATH or in {elan_bin}")

    if not LEAN_EXE.is_file():
        if not LEAN_DIR.is_dir():
            raise FileNotFoundError(f"Lean validator directory not found at {LEAN_DIR}")
        log("Building Lean 4 validator binary via lake build...")
        run_checked([lake_exe, "build"], cwd=LEAN_DIR, env=env, label="lake build")

    if not LEAN_EXE.is_file():
        raise FileNotFoundError(f"Expected Lean 4 validator executable at {LEAN_EXE}")

    log(f"Lean 4 validator ready: {LEAN_EXE}")
    return LEAN_EXE


# ==============================================================================
# Step 4: Local Ollama Service
# ==============================================================================
def ensure_ollama_service(
    ollama_url: str,
    env: dict[str, str],
    *,
    service_mode: bool = False,
) -> Optional[subprocess.Popen[bytes]]:
    log("Step 4/5: Checking local Ollama service...")
    tags_url = f"{ollama_url.rstrip('/')}/api/tags"
    if http_get_ok(tags_url, timeout=2.0):
        log(f"Ollama service already reachable at {ollama_url}.")
        return None

    ollama_exe = find_ollama_exe(env.get("PATH"))
    if not ollama_exe and service_mode:
        log(
            "Running in Windows Service mode and Ollama is not installed yet; "
            "skipping interactive installer so Web UI starts immediately (install Ollama or configure an API key in Settings).",
            level="WARN",
        )
        return None
    if not ollama_exe:
        log("Ollama not found on this computer; installing Ollama automatically...")
        sys_name = platform.system()
        if IS_WINDOWS:
            winget = shutil.which("winget", path=env.get("PATH"))
            if winget:
                try:
                    log("Installing Ollama via winget (Ollama.Ollama)...")
                    subprocess.run(
                        [
                            winget,
                            "install",
                            "--id",
                            "Ollama.Ollama",
                            "-e",
                            "--silent",
                            "--accept-package-agreements",
                            "--accept-source-agreements",
                        ],
                        env=env,
                        check=False,
                    )
                except Exception as exc:
                    log(f"winget Ollama install attempt failed: {exc}", level="WARN")
                ollama_exe = find_ollama_exe(env.get("PATH"))

            if not ollama_exe and not http_get_ok(tags_url, timeout=2.0):
                with tempfile.TemporaryDirectory(prefix="buildercost_ollama_") as tmpdir:
                    setup_exe = Path(tmpdir) / "OllamaSetup.exe"
                    try:
                        log(f"Downloading official Windows installer ({OLLAMA_WINDOWS_SETUP_URL})...")
                        download_file(OLLAMA_WINDOWS_SETUP_URL, setup_exe, timeout=600.0)
                        log("Running silent Ollama installer (OllamaSetup.exe /VERYSILENT /NORESTART)...")
                        res = subprocess.run([str(setup_exe), "/VERYSILENT", "/NORESTART"], check=False)
                        if res.returncode != 0:
                            log(f"OllamaSetup.exe exited with code {res.returncode}", level="WARN")
                    except Exception as exc:
                        log(f"Could not download/install Ollama automatically: {exc}", level="WARN")

        elif sys_name == "Darwin":
            brew = shutil.which("brew", path=env.get("PATH"))
            if brew:
                try:
                    log("Installing Ollama via Homebrew...")
                    res = subprocess.run([brew, "install", "--cask", "ollama"], env=env, check=False)
                    if res.returncode != 0:
                        subprocess.run([brew, "install", "ollama"], env=env, check=False)
                except Exception as exc:
                    log(f"Homebrew Ollama install attempt failed: {exc}", level="WARN")
                ollama_exe = find_ollama_exe(env.get("PATH"))

            if not ollama_exe and not http_get_ok(tags_url, timeout=2.0):
                with tempfile.TemporaryDirectory(prefix="buildercost_ollama_") as tmpdir:
                    zip_path = Path(tmpdir) / "Ollama-darwin.zip"
                    try:
                        log(f"Downloading official macOS Ollama bundle ({OLLAMA_MACOS_ZIP_URL})...")
                        download_file(OLLAMA_MACOS_ZIP_URL, zip_path, timeout=600.0)
                        apps_dir = Path("/Applications")
                        if not (apps_dir.exists() and os.access(str(apps_dir), os.W_OK)):
                            apps_dir = Path.home() / "Applications"
                            apps_dir.mkdir(parents=True, exist_ok=True)
                        with zipfile.ZipFile(zip_path, "r") as zf:
                            zf.extractall(apps_dir)
                        log(f"Extracted Ollama.app into {apps_dir}.")
                    except Exception as exc:
                        log(f"Could not download/install Ollama for macOS automatically: {exc}", level="WARN")

        else:
            with tempfile.TemporaryDirectory(prefix="buildercost_ollama_") as tmpdir:
                install_sh = Path(tmpdir) / "install.sh"
                try:
                    log(f"Downloading official Linux Ollama installer ({OLLAMA_LINUX_INSTALL_URL})...")
                    download_file(OLLAMA_LINUX_INSTALL_URL, install_sh, timeout=180.0)
                    subprocess.run(["sh", str(install_sh)], env=env, check=False)
                except Exception as exc:
                    log(f"Could not download/install Ollama automatically: {exc}", level="WARN")

        # Wait briefly for async installer extraction or auto-started Ollama service
        wait_deadline = time.monotonic() + 20.0
        while time.monotonic() < wait_deadline:
            if http_get_ok(tags_url, timeout=2.0):
                log(f"Ollama installed and already reachable at {ollama_url}.")
                return None
            ollama_exe = find_ollama_exe(env.get("PATH"))
            if ollama_exe:
                break
            time.sleep(0.75)

    if ollama_exe:
        ollama_dir = str(Path(ollama_exe).parent)
        cur_path = env.get("PATH", "")
        if ollama_dir and ollama_dir not in cur_path.split(os.pathsep):
            env["PATH"] = f"{ollama_dir}{os.pathsep}{cur_path}" if cur_path else ollama_dir

    if http_get_ok(tags_url, timeout=2.0):
        log(f"Ollama service is reachable at {ollama_url}.")
        return None

    if not ollama_exe:
        log(
            "Ollama executable not found and automatic install was unavailable. "
            "Continuing without local Ollama (paid providers remain available).",
            level="WARN",
        )
        return None

    log(f"Launching Ollama service ({ollama_exe} serve)...")
    popen_kwargs: dict[str, object] = {
        "stdout": subprocess.DEVNULL,
        "stderr": subprocess.DEVNULL,
        "stdin": subprocess.DEVNULL,
        "env": env,
    }
    if IS_WINDOWS:
        popen_kwargs["creationflags"] = (
            getattr(subprocess, "CREATE_NO_WINDOW", 0x08000000)
            | getattr(subprocess, "CREATE_NEW_PROCESS_GROUP", 0x00000200)
        )
    else:
        popen_kwargs["start_new_session"] = True

    ollama_proc = subprocess.Popen([ollama_exe, "serve"], **popen_kwargs)  # type: ignore[arg-type]
    deadline = time.monotonic() + 30.0
    while time.monotonic() < deadline:
        if http_get_ok(tags_url, timeout=2.0):
            log(f"Ollama service is reachable at {ollama_url}.")
            return ollama_proc
        time.sleep(0.5)

    log(
        f"Ollama service did not become reachable at {ollama_url} within 30s; "
        "continuing (paid providers or UI auto-provision remain available).",
        level="WARN",
    )
    return ollama_proc


# ==============================================================================
# Step 5: Launch FastAPI Backend, Node.js Web UI, & Auto-Provision Models
# ==============================================================================
def trigger_backend_provisioning(backend_url: str, timeout: float = 360.0) -> None:
    log("Verifying and auto-provisioning all tools & Ollama models...")
    payload = json.dumps(
        {
            "auto_install": True,
            "auto_start_ollama": True,
            "auto_pull_models": True,
            "build_lean": True,
        }
    ).encode("utf-8")
    req = urllib.request.Request(
        f"{backend_url}/api/tools/provision",
        data=payload,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            body = json.loads(resp.read().decode("utf-8", errors="replace"))
        status = body.get("status", "unknown")
        log(f"Tool auto-provisioning status: {status}")
        actions = body.get("actions_taken") or []
        if actions:
            log("Actions taken: " + "; ".join(str(a) for a in actions))
        errors = body.get("errors") or []
        if errors:
            log("Provisioning warnings: " + "; ".join(str(e) for e in errors), level="WARN")
    except Exception as exc:
        log(f"Auto-provision endpoint warning: {exc}", level="WARN")


def terminate_process_tree(proc: Optional[subprocess.Popen[bytes]]) -> None:
    if proc is None or proc.poll() is not None:
        return
    if IS_WINDOWS:
        try:
            subprocess.run(
                ["taskkill", "/PID", str(proc.pid), "/T", "/F"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=False,
            )
            return
        except Exception:
            pass
    try:
        proc.terminate()
        proc.wait(timeout=5)
    except Exception:
        try:
            proc.kill()
        except Exception:
            pass


def parse_args(argv: Optional[list[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="BuilderCost Studio one-command auto-provisioning launcher.",
    )
    parser.add_argument("--host", default="127.0.0.1", help="Bind host (default: 127.0.0.1)")
    parser.add_argument(
        "--backend-port",
        type=int,
        default=int(os.environ.get("BACKEND_PORT", "8000")),
        help="Preferred FastAPI backend port (default: 8000; 0 = auto; dynamically reassigned if busy)",
    )
    parser.add_argument(
        "--frontend-port",
        type=int,
        default=int(os.environ.get("FRONTEND_PORT", "3000")),
        help="Preferred Node.js Web UI port (default: 3000; 0 = auto; dynamically reassigned if busy)",
    )
    parser.add_argument(
        "--strict-ports",
        action="store_true",
        help="Fail instead of dynamically assigning a free port when a preferred port is already in use.",
    )
    parser.add_argument(
        "--ollama-url",
        default=os.environ.get("OLLAMA_BASE_URL", "http://127.0.0.1:11434"),
        help="Ollama server base URL (default: http://127.0.0.1:11434)",
    )
    parser.add_argument(
        "--open",
        dest="open_browser",
        action="store_true",
        default=True,
        help="Auto-open the Web UI in your default browser once ready (default: enabled).",
    )
    parser.add_argument(
        "--no-open",
        dest="open_browser",
        action="store_false",
        help="Do not automatically open a browser window on startup.",
    )
    parser.add_argument(
        "--no-provision-models",
        action="store_true",
        help="Skip calling POST /api/tools/provision after startup.",
    )
    parser.add_argument(
        "--check-only",
        action="store_true",
        help="Auto-provision/verify all local tools (Python, Node, Lean 4, Ollama) and exit without starting servers.",
    )
    parser.add_argument(
        "--service",
        action="store_true",
        help="Run in non-interactive Windows Service mode (no Session-0 browser popups, non-blocking model provisioning, writes runtime.json).",
    )
    parser.add_argument(
        "--runtime-file",
        default=os.environ.get("BUILDERCOST_RUNTIME_FILE", ""),
        help="Optional JSON file path updated with live Web UI and Backend URLs while running.",
    )
    return parser.parse_args(argv)


def _resolve_runtime_file(explicit: str) -> Optional[Path]:
    if explicit.strip():
        return Path(explicit.strip())
    data_dir = os.environ.get("BUILDERCOST_DATA_DIR", "").strip()
    if data_dir:
        return Path(data_dir) / "runtime.json"
    return None


def write_runtime_state(
    runtime_file: Optional[Path],
    *,
    frontend_url: str,
    backend_url: str,
    frontend_port: int,
    backend_port: int,
    service_mode: bool,
) -> None:
    if runtime_file is None:
        return
    try:
        runtime_file.parent.mkdir(parents=True, exist_ok=True)
        payload = {
            "service_name": "BuilderCostStudio",
            "mode": "service" if service_mode else "desktop",
            "frontend_url": frontend_url,
            "backend_url": backend_url,
            "frontend_port": frontend_port,
            "backend_port": backend_port,
            "pid": os.getpid(),
            "started_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        }
        tmp = runtime_file.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
        tmp.replace(runtime_file)
    except OSError as exc:
        log(f"Could not write runtime state file {runtime_file}: {exc}", level="WARN")


def clear_runtime_state(runtime_file: Optional[Path]) -> None:
    if runtime_file is None:
        return
    try:
        if runtime_file.is_file():
            runtime_file.unlink(missing_ok=True)
    except OSError:
        pass


def ensure_git_hooks_configured() -> None:
    """Keep `.githooks` active so every local commit on `main` ships via solo PR."""
    if (ROOT_DIR / ".git").exists() and (ROOT_DIR / ".githooks" / "post-commit").is_file():
        git_exe = shutil.which("git")
        if git_exe:
            subprocess.run(
                [git_exe, "config", "core.hooksPath", ".githooks"],
                cwd=str(ROOT_DIR),
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=False,
            )


def main(argv: Optional[list[str]] = None) -> int:
    args = parse_args(argv)
    if args.service:
        args.open_browser = False
    runtime_file = _resolve_runtime_file(args.runtime_file)
    ensure_git_hooks_configured()
    env = os.environ.copy()

    venv_python = ensure_python_venv()
    node_exe = ensure_node_frontend(env)
    ensure_lean_validator(env)
    ollama_proc = ensure_ollama_service(args.ollama_url, env, service_mode=args.service)

    if args.check_only:
        log("All local tools verified and ready (--check-only).")
        return 0

    backend_port = pick_available_port(args.host, args.backend_port, strict=args.strict_ports)
    if backend_port != args.backend_port:
        if args.backend_port == 0:
            log(f"Dynamically assigned FastAPI backend port {backend_port}.")
        else:
            log(
                f"Preferred backend port {args.backend_port} is in use; dynamically assigned port {backend_port}.",
                level="WARN",
            )

    frontend_port = pick_available_port(
        args.host,
        args.frontend_port,
        exclude={backend_port},
        strict=args.strict_ports,
    )
    if frontend_port != args.frontend_port:
        if args.frontend_port == 0:
            log(f"Dynamically assigned Node.js Web UI port {frontend_port}.")
        else:
            log(
                f"Preferred frontend port {args.frontend_port} is in use; dynamically assigned port {frontend_port}.",
                level="WARN",
            )

    backend_url = f"http://{args.host}:{backend_port}"
    frontend_url = f"http://{args.host}:{frontend_port}"

    cors_origins = ",".join(
        dict.fromkeys(
            [
                f"http://{args.host}:{frontend_port}",
                f"http://127.0.0.1:{frontend_port}",
                f"http://localhost:{frontend_port}",
                "http://127.0.0.1:3000",
                "http://localhost:3000",
            ]
        )
    )

    child_env = env.copy()
    child_env["BACKEND_PORT"] = str(backend_port)
    child_env["FRONTEND_PORT"] = str(frontend_port)
    child_env["BACKEND_URL"] = backend_url
    child_env["CORS_ORIGINS"] = cors_origins
    child_env["OLLAMA_BASE_URL"] = args.ollama_url
    if args.service:
        child_env["PYTHONDONTWRITEBYTECODE"] = "1"
    if args.strict_ports:
        child_env["STRICT_PORT"] = "1"

    backend_proc: Optional[subprocess.Popen[bytes]] = None
    frontend_proc: Optional[subprocess.Popen[bytes]] = None
    stop_requested = False

    def _handle_signal(signum: int, _frame: object) -> None:
        nonlocal stop_requested
        stop_requested = True

    signal.signal(signal.SIGINT, _handle_signal)
    if hasattr(signal, "SIGTERM"):
        signal.signal(signal.SIGTERM, _handle_signal)
    if hasattr(signal, "SIGBREAK"):
        signal.signal(signal.SIGBREAK, _handle_signal)

    try:
        log(f"Step 5/5: Starting FastAPI backend on {backend_url} ...")
        backend_proc = subprocess.Popen(
            [
                str(venv_python),
                "-m",
                "uvicorn",
                "app.main:app",
                "--host",
                args.host,
                "--port",
                str(backend_port),
            ],
            cwd=str(BACKEND_DIR),
            env=child_env,
        )
        wait_endpoint_ready(f"{backend_url}/api/health", backend_proc, "FastAPI backend")
        log(f"FastAPI backend ready at {backend_url}")

        log(f"Starting Node.js Web UI on {frontend_url} ...")
        frontend_proc = subprocess.Popen(
            [node_exe, "server.js"],
            cwd=str(FRONTEND_DIR),
            env=child_env,
        )
        wait_endpoint_ready(f"{frontend_url}/healthz", frontend_proc, "Node.js Web UI")

        write_runtime_state(
            runtime_file,
            frontend_url=frontend_url,
            backend_url=backend_url,
            frontend_port=frontend_port,
            backend_port=backend_port,
            service_mode=args.service,
        )

        if not args.no_provision_models:
            if args.service:
                # In Windows Service mode, run model provisioning asynchronously so the Web UI
                # is immediately available to the auto-opened browser while models warm up.
                prov_thread = threading.Thread(
                    target=trigger_backend_provisioning,
                    args=(backend_url,),
                    daemon=True,
                )
                prov_thread.start()
            else:
                trigger_backend_provisioning(backend_url)

        print("", flush=True)
        print("============================================================", flush=True)
        print(" BuilderCost Studio is running!", flush=True)
        print(f" Web UI  : {frontend_url}", flush=True)
        print(f" Backend : {backend_url}", flush=True)
        print(" Press Ctrl+C to stop services cleanly.", flush=True)
        print("============================================================", flush=True)
        print("", flush=True)

        if args.open_browser:
            log(f"Opening Web UI in default browser: {frontend_url}")
            webbrowser.open(frontend_url, new=2)

        while not stop_requested:
            if backend_proc.poll() is not None:
                log(f"FastAPI backend stopped with exit code {backend_proc.returncode}.", level="WARN")
                return backend_proc.returncode or 1
            if frontend_proc.poll() is not None:
                log(f"Node.js Web UI stopped with exit code {frontend_proc.returncode}.", level="WARN")
                return frontend_proc.returncode or 1
            time.sleep(0.5)

        return 0
    finally:
        clear_runtime_state(runtime_file)
        log("Shutting down child processes...")
        for proc in (frontend_proc, backend_proc, ollama_proc):
            terminate_process_tree(proc)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit(0)
    except Exception as exc:
        log(str(exc), level="ERROR")
        sys.exit(1)
