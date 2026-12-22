"""Tests for runtime/tool readiness inspection and auto-provisioning (GET/POST /api/tools/*)."""

from __future__ import annotations

import asyncio
import json
import os
from pathlib import Path
from typing import Optional

import httpx
import pytest

from conftest import MockAIHTTPServer, STANDARD_HARDWARE_OLLAMA_MODELS, make_backend_client


def test_api_tools_status_endpoint(monkeypatch: pytest.MonkeyPatch) -> None:
    with MockAIHTTPServer(models=STANDARD_HARDWARE_OLLAMA_MODELS) as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        resp = client.get("/api/tools/status")
        assert resp.status_code == 200, resp.text
        data = resp.json()

        for key in (
            "overall_ready",
            "python_env",
            "node_frontend",
            "lean4",
            "ollama_service",
            "ollama_models",
        ):
            assert key in data, f"Missing key {key} in /api/tools/status"

        assert data["python_env"]["ready"] is True
        assert data["python_env"]["missing_packages"] == []
        assert data["node_frontend"]["ready"] is True
        assert data["node_frontend"]["node_modules_present"] is True
        assert data["lean4"]["ready"] is True
        assert data["lean4"]["validator_binary_built"] is True
        assert data["ollama_service"]["ready"] is True
        assert data["ollama_service"]["reachable"] is True
        assert data["ollama_models"]["ready"] is True
        assert data["overall_ready"] is True


def test_api_tools_provision_pulls_missing_ollama_models(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    # Start with no vision/compatible reasoning models so /api/tools/provision pulls them
    with MockAIHTTPServer(models=[STANDARD_HARDWARE_OLLAMA_MODELS[-1]]) as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        resp = client.post(
            "/api/tools/provision",
            json={
                "auto_install": False,
                "auto_start_ollama": False,
                "auto_pull_models": True,
                "build_lean": False,
            },
        )
        assert resp.status_code == 200, resp.text
        data = resp.json()
        assert data["status"] in ("provisioned", "ready")
        assert len(mock.state.pulled_models) >= 1
        assert any("Pulled Ollama model" in act for act in data["actions_taken"])
        assert data["tools_status"]["ollama_models"]["ready"] is True


def test_provision_all_tools_mocked_hooks_full_bootstrap(tmp_path: Path) -> None:
    from app.config import Settings
    from app.tool_provisioner import CommandResult, provision_all_tools

    ws = tmp_path / "workspace"
    lean_dir = ws / "lean_validator"
    lean_dir.mkdir(parents=True)
    (lean_dir / "lakefile.toml").write_text('name = "buildercost_validator"\n', encoding="utf-8")
    lean_exe = lean_dir / ".lake" / "build" / "bin" / "buildercost_validator.exe"

    frontend_dir = ws / "frontend"
    frontend_dir.mkdir(parents=True)
    (frontend_dir / "package.json").write_text('{"name":"frontend","dependencies":{"express":"^5.0.0"}}', encoding="utf-8")

    state = {
        "elan_installed": False,
        "ollama_running": False,
        "models": [],
        "pulled": [],
        "downloaded_urls": [],
        "commands": [],
        "spawned": [],
    }

    def fake_which(name: str, path_env: Optional[str] = None) -> Optional[str]:
        low = name.lower()
        if low in ("node", "node.exe"):
            return "C:/tools/node.exe"
        if low in ("npm.cmd", "npm"):
            return "C:/tools/npm.cmd"
        if low in ("lean", "lean.exe", "lake", "lake.exe"):
            return f"C:/elan/bin/{low}" if state["elan_installed"] else None
        if low in ("ollama", "ollama.exe"):
            return "C:/tools/ollama.exe"
        return None

    async def fake_download(url: str, dest: Path) -> None:
        state["downloaded_urls"].append(url)
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(b"MZ-mock-installer")

    async def fake_run_cmd(
        args: list[str],
        cwd: Optional[Path] = None,
        env: Optional[dict[str, str]] = None,
        timeout: float = 180.0,
    ) -> CommandResult:
        state["commands"].append(args)
        joined = " ".join(args).lower()
        if "node.exe" in joined and "-v" in joined:
            return CommandResult(0, "v26.15.0", "")
        if "lean" in joined and "--version" in joined:
            return CommandResult(0, "Lean (version 4.36.0, x86_64-w64-windows-gnu)", "")
        if "elan-init.exe" in joined:
            state["elan_installed"] = True
            return CommandResult(0, "installed lean 4.36.0", "")
        if "lake" in joined and "build" in joined:
            lean_exe.parent.mkdir(parents=True, exist_ok=True)
            lean_exe.write_bytes(b"MZ-mock-validator")
            return CommandResult(0, "Build completed successfully", "")
        if "npm" in joined and "install" in joined:
            (frontend_dir / "node_modules" / "express").mkdir(parents=True, exist_ok=True)
            return CommandResult(0, "added 1 package", "")
        return CommandResult(1, "", f"unexpected mock command: {args}")

    def fake_spawn_detached(args: list[str], env: Optional[dict[str, str]] = None) -> None:
        state["spawned"].append(args)
        state["ollama_running"] = True

    def ollama_transport_handler(request: httpx.Request) -> httpx.Response:
        if not state["ollama_running"]:
            raise httpx.ConnectError("Ollama not running yet", request=request)
        path = request.url.path
        if request.method == "GET" and path == "/api/tags":
            return httpx.Response(200, json={"models": state["models"]})
        if request.method == "POST" and path == "/api/show":
            body = json.loads(request.content.decode("utf-8"))
            name = body.get("model", "")
            for m in state["models"]:
                if m["name"] == name:
                    return httpx.Response(
                        200,
                        json={
                            "details": m["details"],
                            "capabilities": m["capabilities"],
                        },
                    )
            return httpx.Response(404, json={"error": "not found"})
        if request.method == "POST" and path == "/api/pull":
            body = json.loads(request.content.decode("utf-8"))
            name = body.get("model", "moondream:latest")
            state["pulled"].append(name)
            is_vision = "moondream" in name.lower()
            state["models"].append(
                {
                    "name": name,
                    "model": name,
                    "size": 1_700_000_000 if is_vision else 4_700_000_000,
                    "details": {"parameter_size": "1B" if is_vision else "7B", "quantization_level": "Q4_K_M"},
                    "capabilities": ["completion", "vision"] if is_vision else ["completion"],
                }
            )
            return httpx.Response(200, json={"status": "success"})
        return httpx.Response(404, json={"error": "unknown"})

    cfg = Settings(
        lean_project_dir=str(lean_dir),
        lean_validator_exe=str(lean_exe),
        ollama_base_url="http://127.0.0.1:11434",
    )

    async def _run():
        async with httpx.AsyncClient(
            base_url="http://127.0.0.1:11434",
            transport=httpx.MockTransport(ollama_transport_handler),
        ) as mock_ollama_client:
            return await provision_all_tools(
                auto_install=True,
                auto_start_ollama=True,
                auto_pull_models=True,
                build_lean=True,
                settings=cfg,
                run_cmd=fake_run_cmd,
                download_file=fake_download,
                spawn_detached=fake_spawn_detached,
                which_fn=fake_which,
                ollama_client=mock_ollama_client,
                workspace_dir=ws,
                poll_attempts=3,
                poll_interval_seconds=0.01,
            )

    result = asyncio.run(_run())
    assert result.status == "provisioned"
    assert result.errors == []
    assert result.tools_status.overall_ready is True
    assert result.tools_status.lean4.ready is True
    assert result.tools_status.node_frontend.ready is True
    assert result.tools_status.ollama_service.ready is True
    assert result.tools_status.ollama_models.ready is True
    assert any("elan-init" in a for a in result.actions_taken)
    assert any("lake build" in a for a in result.actions_taken)
    assert any("npm install" in a for a in result.actions_taken)
    assert any("ollama serve" in a for a in result.actions_taken)
    assert len(state["pulled"]) >= 2


@pytest.mark.parametrize(
    "target_os,has_pkg_mgr,expected_action_fragment",
    [
        ("Windows", False, "OllamaSetup.exe"),
        ("Windows", True, "winget"),
        ("Darwin", False, "Ollama-darwin.zip"),
        ("Linux", False, "install.sh"),
    ],
)
def test_auto_installs_ollama_when_missing_across_platforms(
    tmp_path: Path,
    target_os: str,
    has_pkg_mgr: bool,
    expected_action_fragment: str,
) -> None:
    import zipfile
    from app.config import Settings
    from app.tool_provisioner import CommandResult, ensure_ollama_service_running

    state = {
        "installed": False,
        "running": False,
        "downloaded": [],
        "commands": [],
        "spawned": [],
    }

    def fake_which(name: str, path_env: Optional[str] = None) -> Optional[str]:
        low = name.lower()
        if low in ("ollama", "ollama.exe"):
            return "C:/Programs/Ollama/ollama.exe" if state["installed"] else None
        if low == "winget" and target_os == "Windows" and has_pkg_mgr:
            return "C:/Windows/System32/winget.exe"
        if low == "sh" and target_os == "Linux":
            return "/bin/sh"
        return None

    async def fake_download(url: str, dest: Path) -> None:
        state["downloaded"].append(url)
        dest.parent.mkdir(parents=True, exist_ok=True)
        if url.endswith(".zip"):
            with zipfile.ZipFile(dest, "w") as zf:
                zf.writestr("Ollama.app/Contents/Resources/ollama", "#!/bin/sh\n")
            state["installed"] = True
        else:
            dest.write_bytes(b"mock-ollama-installer")

    async def fake_run_cmd(
        args: list[str],
        cwd: Optional[Path] = None,
        env: Optional[dict[str, str]] = None,
        timeout: float = 180.0,
    ) -> CommandResult:
        state["commands"].append(args)
        state["installed"] = True
        # Simulate winget / Windows installer auto-starting Ollama daemon on Windows+winget
        if target_os == "Windows" and has_pkg_mgr:
            state["running"] = True
        return CommandResult(0, "Ollama installed successfully", "")

    def fake_spawn_detached(args: list[str], env: Optional[dict[str, str]] = None) -> None:
        state["spawned"].append(args)
        state["running"] = True

    def ollama_handler(request: httpx.Request) -> httpx.Response:
        if not state["running"]:
            raise httpx.ConnectError("Ollama not running yet", request=request)
        return httpx.Response(200, json={"models": []})

    cfg = Settings(ollama_base_url="http://127.0.0.1:11434")

    async def _run():
        async with httpx.AsyncClient(
            base_url="http://127.0.0.1:11434",
            transport=httpx.MockTransport(ollama_handler),
        ) as client:
            return await ensure_ollama_service_running(
                settings=cfg,
                auto_install=True,
                auto_start=True,
                run_cmd=fake_run_cmd,
                download_file=fake_download,
                spawn_detached=fake_spawn_detached,
                which_fn=fake_which,
                ollama_client=client,
                poll_attempts=3,
                poll_interval_seconds=0.01,
                install_wait_attempts=2,
                platform_system=target_os,
            )

    ok, actions, errors = asyncio.run(_run())
    assert ok is True, f"Expected Ollama install/start success on {target_os}, got errors={errors}"
    assert errors == []
    assert any(expected_action_fragment in a for a in actions), f"Actions were: {actions}"
    if target_os == "Windows" and has_pkg_mgr:
        # Should NOT double-spawn ollama serve when installer already launched Ollama
        assert state["spawned"] == []
    else:
        assert len(state["spawned"]) == 1


def test_dynamic_port_assignment_skips_occupied_ports() -> None:
    import importlib.util
    import socket

    from conftest import ROOT_DIR

    spec = importlib.util.spec_from_file_location("buildercost_start", ROOT_DIR / "start.py")
    assert spec and spec.loader
    start_mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(start_mod)

    # Occupy an ephemeral port exclusively and ensure pick_available_port dynamically moves to another free port
    blocker = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        if hasattr(socket, "SO_EXCLUSIVEADDRUSE"):
            blocker.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
        blocker.bind(("127.0.0.1", 0))
        blocker.listen(1)
        busy_port = int(blocker.getsockname()[1])

        reassigned = start_mod.pick_available_port("127.0.0.1", busy_port)
        assert reassigned != busy_port
        assert 1 <= reassigned <= 65535

        # Ephemeral port=0 honors exclude set
        ephemeral = start_mod.pick_available_port("127.0.0.1", 0, exclude={busy_port, reassigned})
        assert ephemeral not in (busy_port, reassigned)

        # Strict mode refuses reassignment on collision
        with pytest.raises(RuntimeError, match="already in use"):
            start_mod.pick_available_port("127.0.0.1", busy_port, strict=True)
    finally:
        blocker.close()


def test_frontend_server_dynamic_port_fallback_when_port_in_use() -> None:
    import socket
    import subprocess
    import time

    from conftest import FRONTEND_DIR

    blocker = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    proc = None
    try:
        if hasattr(socket, "SO_EXCLUSIVEADDRUSE"):
            blocker.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
        blocker.bind(("127.0.0.1", 0))
        blocker.listen(1)
        busy_port = int(blocker.getsockname()[1])

        env = dict(os.environ)
        env["FRONTEND_PORT"] = str(busy_port)
        env["BACKEND_URL"] = "http://127.0.0.1:8000"
        env.pop("STRICT_PORT", None)

        proc = subprocess.Popen(
            ["node", "server.js"],
            cwd=str(FRONTEND_DIR),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
        )

        bound_port = None
        deadline = time.monotonic() + 10.0
        assert proc.stdout is not None
        while time.monotonic() < deadline:
            line = proc.stdout.readline()
            if not line:
                if proc.poll() is not None:
                    break
                time.sleep(0.05)
                continue
            if "listening at http://127.0.0.1:" in line:
                tail = line.split("http://127.0.0.1:", 1)[1].split(" ", 1)[0].strip()
                bound_port = int(tail)
                break

        assert bound_port is not None, "Frontend server did not report bound port"
        assert bound_port != busy_port, f"Expected fallback port different from occupied {busy_port}"

        resp = httpx.get(f"http://127.0.0.1:{bound_port}/healthz", timeout=3.0)
        assert resp.status_code == 200
        body = resp.json()
        assert body["status"] == "ok"
        assert body["port"] == bound_port
    finally:
        if proc is not None and proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except Exception:
                proc.kill()
        blocker.close()


def test_tools_status_and_provision_never_lie_ready_when_ollama_runner_returns_500(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    broken_err = (
        "error starting llama-server: llama-server binary not found "
        "(checked: C:\\Users\\demo\\AppData\\Local\\Programs\\Ollama\\llama-server.exe)"
    )
    with MockAIHTTPServer(models=STANDARD_HARDWARE_OLLAMA_MODELS) as mock:
        mock.state.force_ollama_runner_500 = broken_err
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)

        # GET /api/tools/status must detect HTTP 500 runner failure and mark overall_ready=False
        st = client.get("/api/tools/status")
        assert st.status_code == 200, st.text
        st_data = st.json()
        assert st_data["ollama_service"]["reachable"] is True
        assert st_data["ollama_service"]["runner_healthy"] is False
        assert st_data["ollama_service"]["ready"] is False
        assert "llama-server binary not found" in st_data["ollama_service"]["runner_error"]
        assert st_data["ollama_models"]["ready"] is False
        assert st_data["overall_ready"] is False

        # POST /api/tools/provision must report status='partial' with explicit errors (never 'ready')
        pr = client.post(
            "/api/tools/provision",
            json={
                "auto_install": False,
                "auto_start_ollama": False,
                "auto_pull_models": False,
                "build_lean": False,
            },
        )
        assert pr.status_code == 200, pr.text
        pr_data = pr.json()
        assert pr_data["status"] == "partial"
        assert pr_data["tools_status"]["overall_ready"] is False
        assert pr_data["tools_status"]["ollama_service"]["runner_healthy"] is False
        assert any("llama-server binary not found" in e for e in pr_data["errors"])

        # Once Ollama runner is repaired, POST /api/tools/provision forces a fresh live probe and recovers to 'ready'
        mock.state.force_ollama_runner_500 = None
        pr_ok = client.post(
            "/api/tools/provision",
            json={
                "auto_install": False,
                "auto_start_ollama": False,
                "auto_pull_models": False,
                "build_lean": False,
            },
        )
        assert pr_ok.status_code == 200, pr_ok.text
        ok_data = pr_ok.json()
        assert ok_data["status"] == "ready"
        assert ok_data["errors"] == []
        assert ok_data["tools_status"]["overall_ready"] is True
        assert ok_data["tools_status"]["ollama_service"]["ready"] is True
        assert ok_data["tools_status"]["ollama_service"]["runner_healthy"] is True


def test_frontend_app_js_surfaces_ollama_runner_error_and_never_lies_ready() -> None:
    from conftest import FRONTEND_DIR

    app_js = (FRONTEND_DIR / "public" / "app.js").read_text(encoding="utf-8")
    assert "Ollama: Runner Error" in app_js
    assert "Ollama Service: Runner Error" in app_js
    assert "ollamaSvc.runner_healthy" in app_js
    assert "healthData.ollama_runner_healthy === false" in app_js
    assert "data.runner_healthy === false" in app_js


def test_windows_wmi_hang_guard_active_on_backend_import() -> None:
    import platform
    import app  # noqa: F401

    if os.name == "nt" and hasattr(platform, "_wmi_query"):
        with pytest.raises(OSError):
            platform._wmi_query("OS", "Version")  # type: ignore[attr-defined]
        rel, ver, _, _ = platform.win32_ver()
        assert isinstance(rel, str) and isinstance(ver, str)
    assert platform.system() in ("Windows", "Linux", "Darwin")
