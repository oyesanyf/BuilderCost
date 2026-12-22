from __future__ import annotations

import asyncio
import importlib.util
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from dataclasses import dataclass
from pathlib import Path
from typing import Awaitable, Callable, Optional

import httpx

from app.config import BACKEND_DIR, WORKSPACE_DIR, Settings, get_settings
from app.ollama_provisioner import check_ollama_reachable, inspect_ollama, provision_ollama
from app.schemas import (
    Lean4ToolStatus,
    NodeFrontendToolStatus,
    OllamaModelsToolStatus,
    OllamaServiceToolStatus,
    PythonEnvToolStatus,
    ToolsProvisionResponse,
    ToolsStatusResponse,
)


REQUIRED_PYTHON_PACKAGES: list[tuple[tuple[str, ...], str]] = [
    (("fastapi",), "fastapi"),
    (("uvicorn",), "uvicorn"),
    (("pydantic",), "pydantic"),
    (("pydantic_settings",), "pydantic-settings"),
    (("httpx",), "httpx"),
    (("PIL",), "pillow"),
    (("pypdfium2",), "pypdfium2"),
    (("python_multipart", "multipart"), "python-multipart"),
    (("ddgs",), "ddgs"),
    (("openpyxl",), "openpyxl"),
    (("pytest",), "pytest"),
    (("playwright",), "playwright"),
]

ELAN_INIT_URL = "https://win.elan.run/elan-init.exe"
OLLAMA_SETUP_URL = "https://ollama.com/download/OllamaSetup.exe"
OLLAMA_MACOS_ZIP_URL = "https://ollama.com/download/Ollama-darwin.zip"
OLLAMA_LINUX_INSTALL_URL = "https://ollama.com/install.sh"
_LEAN_VERSION_RE = re.compile(r"version\s+([0-9]+\.[0-9]+\.[0-9]+)")


@dataclass(frozen=True)
class CommandResult:
    returncode: int
    stdout: str
    stderr: str


RunCmdFn = Callable[[list[str], Optional[Path], Optional[dict[str, str]], float], Awaitable[CommandResult]]
DownloadFileFn = Callable[[str, Path], Awaitable[None]]
SpawnDetachedFn = Callable[[list[str], Optional[dict[str, str]]], None]
WhichFn = Callable[[str, Optional[str]], Optional[str]]


async def default_run_cmd(
    args: list[str],
    cwd: Optional[Path] = None,
    env: Optional[dict[str, str]] = None,
    timeout: float = 180.0,
) -> CommandResult:
    proc = await asyncio.create_subprocess_exec(
        *args,
        cwd=str(cwd) if cwd else None,
        env=env,
        stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.PIPE,
    )
    try:
        out_b, err_b = await asyncio.wait_for(proc.communicate(), timeout=timeout)
    except asyncio.TimeoutError:
        try:
            proc.kill()
        except Exception:
            pass
        return CommandResult(returncode=124, stdout="", stderr=f"Command timed out after {timeout}s")

    return CommandResult(
        returncode=proc.returncode if proc.returncode is not None else 1,
        stdout=out_b.decode("utf-8", errors="replace").strip(),
        stderr=err_b.decode("utf-8", errors="replace").strip(),
    )


async def default_download_file(url: str, dest: Path) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    timeout = httpx.Timeout(connect=20.0, read=180.0, write=60.0, pool=20.0)
    async with httpx.AsyncClient(follow_redirects=True, timeout=timeout) as client:
        async with client.stream("GET", url, headers={"User-Agent": "BuilderCostProvisioner/1.0"}) as resp:
            resp.raise_for_status()
            with dest.open("wb") as fh:
                async for chunk in resp.aiter_bytes(chunk_size=1024 * 1024):
                    if chunk:
                        fh.write(chunk)


def default_spawn_detached(args: list[str], env: Optional[dict[str, str]] = None) -> None:
    kwargs: dict[str, object] = {
        "stdout": subprocess.DEVNULL,
        "stderr": subprocess.DEVNULL,
        "stdin": subprocess.DEVNULL,
        "env": env,
    }
    if os.name == "nt":
        detached = getattr(subprocess, "DETACHED_PROCESS", 0x00000008)
        new_group = getattr(subprocess, "CREATE_NEW_PROCESS_GROUP", 0x00000200)
        kwargs["creationflags"] = detached | new_group
    else:
        kwargs["start_new_session"] = True
    subprocess.Popen(args, **kwargs)  # type: ignore[arg-type]


def default_which(name: str, path_env: Optional[str] = None) -> Optional[str]:
    found = shutil.which(name, path=path_env)
    if found:
        return found
    if name.lower() in ("ollama", "ollama.exe"):
        candidates: list[Path] = []
        if os.name == "nt":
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
            # Under LocalSystem Windows Service, LOCALAPPDATA points to systemprofile; inspect per-user installs too.
            sys_drive = os.environ.get("SystemDrive", "C:")
            users_root = Path(f"{sys_drive}\\Users")
            if users_root.is_dir():
                try:
                    for user_dir in sorted(users_root.iterdir()):
                        if user_dir.is_dir():
                            candidates.append(user_dir / "AppData" / "Local" / "Programs" / "Ollama" / "ollama.exe")
                except OSError:
                    pass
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


def _lean_env(settings: Settings) -> dict[str, str]:
    env = os.environ.copy()
    elan_bin = settings.resolved_elan_bin()
    if elan_bin.exists():
        env["PATH"] = f"{elan_bin}{os.pathsep}{env.get('PATH', '')}"
    return env


def _check_python_env() -> PythonEnvToolStatus:
    missing: list[str] = []
    for import_names, pip_name in REQUIRED_PYTHON_PACKAGES:
        if not any(importlib.util.find_spec(mod) is not None for mod in import_names):
            missing.append(pip_name)
    return PythonEnvToolStatus(
        ready=(len(missing) == 0),
        executable=sys.executable,
        python_version=platform.python_version(),
        missing_packages=missing,
    )


async def inspect_all_tools(
    *,
    settings: Optional[Settings] = None,
    run_cmd: Optional[RunCmdFn] = None,
    which_fn: Optional[WhichFn] = None,
    ollama_client: Optional[httpx.AsyncClient] = None,
    workspace_dir: Optional[Path] = None,
    verify_ollama_runner: bool = True,
    force_ollama_runner_probe: bool = False,
) -> ToolsStatusResponse:
    cfg = settings or get_settings()
    runner = run_cmd or default_run_cmd
    which = which_fn or default_which
    ws = workspace_dir or WORKSPACE_DIR

    python_env = _check_python_env()

    # Node.js & frontend/node_modules
    node_exe = which("node", os.environ.get("PATH"))
    node_version = ""
    if node_exe:
        try:
            res = await runner([node_exe, "-v"], None, None, 5.0)
            if res.returncode == 0:
                node_version = res.stdout.strip()
        except Exception:
            node_version = ""
    node_modules_present = (ws / "frontend" / "node_modules" / "express").is_dir()
    node_frontend = NodeFrontendToolStatus(
        ready=bool(node_version) and node_modules_present,
        node_version=node_version,
        node_modules_present=node_modules_present,
    )

    # Lean 4 toolchain & validator binary
    lean_env = _lean_env(cfg)
    lean_exe = which("lean", lean_env.get("PATH"))
    lean_version = ""
    elan_installed = bool(lean_exe)
    if lean_exe:
        try:
            res = await runner([lean_exe, "--version"], None, lean_env, 10.0)
            if res.returncode == 0:
                m = _LEAN_VERSION_RE.search(res.stdout)
                lean_version = m.group(1) if m else res.stdout.splitlines()[0].strip()
        except Exception:
            pass
    validator_exe = cfg.resolved_lean_exe()
    validator_built = validator_exe.is_file()
    lean4 = Lean4ToolStatus(
        ready=validator_built,
        elan_installed=elan_installed,
        lean_version=lean_version,
        validator_binary_built=validator_built,
        binary_path=str(validator_exe),
    )

    # Ollama service & models (with real runner inference probe so broken runners never report false-green Ready)
    ollama_exe = which("ollama", os.environ.get("PATH"))
    ollama_info, _ = await inspect_ollama(
        settings=cfg,
        client=ollama_client,
        verify_runner=verify_ollama_runner,
        force_runner_probe=force_ollama_runner_probe,
    )
    ollama_service = OllamaServiceToolStatus(
        ready=ollama_info.reachable and ollama_info.runner_healthy,
        binary_found=bool(ollama_exe),
        reachable=ollama_info.reachable,
        base_url=ollama_info.base_url,
        runner_healthy=ollama_info.runner_healthy,
        runner_error=ollama_info.runner_error,
    )
    ollama_models = OllamaModelsToolStatus(
        ready=(
            ollama_info.reachable
            and ollama_info.runner_healthy
            and (len(ollama_info.missing_required_roles) == 0)
        ),
        selected_vision_model=ollama_info.selected_vision_model,
        selected_reasoning_model=ollama_info.selected_reasoning_model,
        selected_search_model=ollama_info.selected_search_model,
        missing_required_roles=ollama_info.missing_required_roles,
    )

    overall_ready = (
        python_env.ready
        and node_frontend.ready
        and lean4.ready
        and ollama_service.ready
        and ollama_models.ready
    )

    return ToolsStatusResponse(
        overall_ready=overall_ready,
        python_env=python_env,
        node_frontend=node_frontend,
        lean4=lean4,
        ollama_service=ollama_service,
        ollama_models=ollama_models,
    )


async def ensure_lean_binary_built(
    *,
    settings: Optional[Settings] = None,
    auto_install: bool = True,
    run_cmd: Optional[RunCmdFn] = None,
    download_file: Optional[DownloadFileFn] = None,
    which_fn: Optional[WhichFn] = None,
) -> tuple[bool, list[str], list[str]]:
    cfg = settings or get_settings()
    runner = run_cmd or default_run_cmd
    downloader = download_file or default_download_file
    which = which_fn or default_which

    actions: list[str] = []
    errors: list[str] = []

    exe = cfg.resolved_lean_exe()
    if exe.is_file():
        return True, actions, errors

    lean_env = _lean_env(cfg)
    lake_exe = which("lake", lean_env.get("PATH"))
    if not lake_exe and auto_install:
        with tempfile.TemporaryDirectory() as tmpdir:
            installer = Path(tmpdir) / "elan-init.exe"
            try:
                await downloader(ELAN_INIT_URL, installer)
                res = await runner(
                    [str(installer), "-y", "--default-toolchain", "leanprover/lean4:v4.36.0"],
                    None,
                    lean_env,
                    180.0,
                )
                if res.returncode == 0:
                    actions.append("Installed Lean 4 toolchain via elan-init")
                    lean_env = _lean_env(cfg)
                    lake_exe = which("lake", lean_env.get("PATH"))
                else:
                    errors.append(f"elan-init failed (exit {res.returncode}): {res.stderr or res.stdout}")
            except Exception as exc:
                errors.append(f"Failed to install Lean 4 via elan: {type(exc).__name__}: {exc}")

    if not lake_exe:
        if not errors:
            errors.append("Lean 4 / Lake CLI not found and auto_install is disabled or failed.")
        return False, actions, errors

    project_dir = cfg.resolved_lean_project_dir()
    if not (project_dir / "lakefile.toml").is_file():
        errors.append(f"Lean project directory missing lakefile.toml at {project_dir}")
        return False, actions, errors

    res = await runner([lake_exe, "build"], project_dir, lean_env, 240.0)
    if res.returncode == 0 and exe.is_file():
        actions.append("Built Lean 4 validator binary via lake build")
        return True, actions, errors

    errors.append(f"lake build failed (exit {res.returncode}): {res.stderr or res.stdout}")
    return False, actions, errors


async def ensure_ollama_service_running(
    *,
    settings: Optional[Settings] = None,
    auto_install: bool = True,
    auto_start: bool = True,
    run_cmd: Optional[RunCmdFn] = None,
    download_file: Optional[DownloadFileFn] = None,
    spawn_detached: Optional[SpawnDetachedFn] = None,
    which_fn: Optional[WhichFn] = None,
    ollama_client: Optional[httpx.AsyncClient] = None,
    poll_attempts: int = 20,
    poll_interval_seconds: float = 0.75,
    install_wait_attempts: int = 16,
    platform_system: Optional[str] = None,
) -> tuple[bool, list[str], list[str]]:
    cfg = settings or get_settings()
    runner = run_cmd or default_run_cmd
    downloader = download_file or default_download_file
    spawner = spawn_detached or default_spawn_detached
    which = which_fn or default_which
    target_os = (platform_system or platform.system()).strip().lower()

    actions: list[str] = []
    errors: list[str] = []

    if await check_ollama_reachable(settings=cfg, client=ollama_client):
        return True, actions, errors

    ollama_exe = which("ollama", os.environ.get("PATH"))
    if not ollama_exe and auto_install:
        installed_ok = False
        if target_os == "windows":
            winget_exe = which("winget", os.environ.get("PATH"))
            if winget_exe:
                try:
                    res = await runner(
                        [
                            winget_exe,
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
                    if res.returncode == 0:
                        actions.append("Installed Ollama via winget")
                        installed_ok = True
                except Exception as exc:
                    errors.append(f"winget Ollama install error: {type(exc).__name__}: {exc}")

            if not installed_ok:
                with tempfile.TemporaryDirectory() as tmpdir:
                    setup_exe = Path(tmpdir) / "OllamaSetup.exe"
                    try:
                        await downloader(OLLAMA_SETUP_URL, setup_exe)
                        res = await runner([str(setup_exe), "/VERYSILENT", "/NORESTART"], None, None, 420.0)
                        if res.returncode == 0:
                            actions.append("Installed Ollama via OllamaSetup.exe")
                            installed_ok = True
                        else:
                            errors.append(
                                f"OllamaSetup.exe failed (exit {res.returncode}): {res.stderr or res.stdout}"
                            )
                    except Exception as exc:
                        errors.append(f"Failed to download/install Ollama: {type(exc).__name__}: {exc}")

        elif target_os == "darwin":
            brew_exe = which("brew", os.environ.get("PATH"))
            if brew_exe:
                try:
                    res = await runner([brew_exe, "install", "--cask", "ollama"], None, None, 420.0)
                    if res.returncode != 0:
                        res = await runner([brew_exe, "install", "ollama"], None, None, 420.0)
                    if res.returncode == 0:
                        actions.append("Installed Ollama via Homebrew")
                        installed_ok = True
                except Exception as exc:
                    errors.append(f"Homebrew Ollama install error: {type(exc).__name__}: {exc}")

            if not installed_ok:
                with tempfile.TemporaryDirectory() as tmpdir:
                    zip_path = Path(tmpdir) / "Ollama-darwin.zip"
                    try:
                        await downloader(OLLAMA_MACOS_ZIP_URL, zip_path)
                        apps_dir = Path("/Applications")
                        if not (apps_dir.exists() and os.access(str(apps_dir), os.W_OK)):
                            apps_dir = Path.home() / "Applications"
                            apps_dir.mkdir(parents=True, exist_ok=True)
                        with zipfile.ZipFile(zip_path, "r") as zf:
                            zf.extractall(apps_dir)
                        actions.append(f"Installed Ollama.app from Ollama-darwin.zip into {apps_dir}")
                        installed_ok = True
                    except Exception as exc:
                        errors.append(f"Failed to download/extract Ollama for macOS: {type(exc).__name__}: {exc}")

        else:
            with tempfile.TemporaryDirectory() as tmpdir:
                install_sh = Path(tmpdir) / "ollama-install.sh"
                try:
                    await downloader(OLLAMA_LINUX_INSTALL_URL, install_sh)
                    sh_exe = which("sh", os.environ.get("PATH")) or "/bin/sh"
                    res = await runner([sh_exe, str(install_sh)], None, None, 420.0)
                    if res.returncode == 0:
                        actions.append("Installed Ollama via ollama.com/install.sh")
                        installed_ok = True
                    else:
                        errors.append(
                            f"Ollama Linux install.sh failed (exit {res.returncode}): {res.stderr or res.stdout}"
                        )
                except Exception as exc:
                    errors.append(f"Failed to download/install Ollama on Linux: {type(exc).__name__}: {exc}")

        # Give async OS installers (e.g., Inno Setup / launchd / systemd) a brief window to finish extracting or auto-starting
        for _ in range(max(1, install_wait_attempts)):
            if await check_ollama_reachable(settings=cfg, client=ollama_client):
                return True, actions, errors
            ollama_exe = which("ollama", os.environ.get("PATH"))
            if ollama_exe:
                break
            await asyncio.sleep(poll_interval_seconds)

        if ollama_exe:
            ollama_dir = str(Path(ollama_exe).parent)
            cur_path = os.environ.get("PATH", "")
            if ollama_dir and ollama_dir not in cur_path.split(os.pathsep):
                os.environ["PATH"] = f"{ollama_dir}{os.pathsep}{cur_path}" if cur_path else ollama_dir

    # Installer may have automatically launched Ollama (common on Windows OllamaSetup.exe & Linux systemd)
    if await check_ollama_reachable(settings=cfg, client=ollama_client):
        return True, actions, errors

    if not ollama_exe:
        if not errors:
            errors.append("Ollama CLI binary not found.")
        return False, actions, errors

    if auto_start:
        try:
            spawner([ollama_exe, "serve"], os.environ.copy())
            actions.append("Started local Ollama server (ollama serve)")
        except Exception as exc:
            errors.append(f"Failed to start ollama serve: {type(exc).__name__}: {exc}")
            return False, actions, errors

        for _ in range(max(1, poll_attempts)):
            if await check_ollama_reachable(settings=cfg, client=ollama_client):
                return True, actions, errors
            await asyncio.sleep(poll_interval_seconds)

        errors.append(f"Ollama service did not become reachable at {cfg.ollama_base_url} after startup.")
        return False, actions, errors

    return False, actions, errors


async def provision_all_tools(
    *,
    auto_install: bool = True,
    auto_start_ollama: bool = True,
    auto_pull_models: bool = True,
    build_lean: bool = True,
    settings: Optional[Settings] = None,
    run_cmd: Optional[RunCmdFn] = None,
    download_file: Optional[DownloadFileFn] = None,
    spawn_detached: Optional[SpawnDetachedFn] = None,
    which_fn: Optional[WhichFn] = None,
    ollama_client: Optional[httpx.AsyncClient] = None,
    workspace_dir: Optional[Path] = None,
    poll_attempts: int = 12,
    poll_interval_seconds: float = 0.75,
) -> ToolsProvisionResponse:
    cfg = settings or get_settings()
    runner = run_cmd or default_run_cmd
    which = which_fn or default_which
    ws = workspace_dir or WORKSPACE_DIR

    actions_taken: list[str] = []
    errors: list[str] = []

    initial = await inspect_all_tools(
        settings=cfg,
        run_cmd=runner,
        which_fn=which,
        ollama_client=ollama_client,
        workspace_dir=ws,
        verify_ollama_runner=False,
    )

    # 1. Lean 4 toolchain + validator binary
    if build_lean and not initial.lean4.ready:
        _, lean_actions, lean_errors = await ensure_lean_binary_built(
            settings=cfg,
            auto_install=auto_install,
            run_cmd=runner,
            download_file=download_file,
            which_fn=which,
        )
        actions_taken.extend(lean_actions)
        errors.extend(lean_errors)

    # 2. Node.js frontend dependencies
    if auto_install and not initial.node_frontend.node_modules_present:
        frontend_dir = ws / "frontend"
        npm_name = "npm.cmd" if os.name == "nt" else "npm"
        npm_exe = which(npm_name, os.environ.get("PATH")) or which("npm", os.environ.get("PATH"))
        if npm_exe and (frontend_dir / "package.json").is_file():
            res = await runner([npm_exe, "install"], frontend_dir, None, 240.0)
            if res.returncode == 0:
                actions_taken.append("Installed frontend Node.js dependencies via npm install")
            else:
                errors.append(f"npm install failed (exit {res.returncode}): {res.stderr or res.stdout}")
        elif not npm_exe:
            errors.append("npm executable not found for Node.js frontend provisioning.")

    # 3. Python backend dependencies
    if auto_install and initial.python_env.missing_packages:
        req_file = BACKEND_DIR / "requirements.txt"
        if req_file.is_file():
            res = await runner(
                [sys.executable, "-m", "pip", "install", "-r", str(req_file)],
                BACKEND_DIR,
                None,
                300.0,
            )
            if res.returncode == 0:
                actions_taken.append("Installed missing Python dependencies from requirements.txt")
            else:
                errors.append(f"pip install failed (exit {res.returncode}): {res.stderr or res.stdout}")

    # 4. Ollama service
    ollama_reachable = initial.ollama_service.reachable
    if not ollama_reachable and (auto_install or auto_start_ollama):
        ollama_reachable, ol_actions, ol_errors = await ensure_ollama_service_running(
            settings=cfg,
            auto_install=auto_install,
            auto_start=auto_start_ollama,
            run_cmd=runner,
            download_file=download_file,
            spawn_detached=spawn_detached,
            which_fn=which,
            ollama_client=ollama_client,
            poll_attempts=poll_attempts,
            poll_interval_seconds=poll_interval_seconds,
        )
        actions_taken.extend(ol_actions)
        errors.extend(ol_errors)

    # 5. Ollama models
    if auto_pull_models and ollama_reachable:
        prov_res = await provision_ollama(
            auto_pull=True,
            settings=cfg,
            client=ollama_client,
        )
        for pulled in prov_res.pulled_models:
            actions_taken.append(f"Pulled Ollama model '{pulled}'")

    refreshed = await inspect_all_tools(
        settings=cfg,
        run_cmd=runner,
        which_fn=which,
        ollama_client=ollama_client,
        workspace_dir=ws,
        verify_ollama_runner=True,
        force_ollama_runner_probe=True,
    )

    if refreshed.ollama_service.reachable and not refreshed.ollama_service.runner_healthy:
        err_msg = refreshed.ollama_service.runner_error or "Ollama inference runner failed live health probe."
        if err_msg not in errors:
            errors.append(err_msg)

    if refreshed.overall_ready and not errors:
        status: str = "provisioned" if actions_taken else "ready"
    else:
        status = "partial"

    return ToolsProvisionResponse(
        status=status,  # type: ignore[arg-type]
        actions_taken=actions_taken,
        errors=errors,
        tools_status=refreshed,
    )
