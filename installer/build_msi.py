#!/usr/bin/env python3
"""Build, ICE-validate, manifest, and Authenticode-sign the Windows MSI installer.

Produces a self-contained, single-file per-machine WiX v5 MSI that registers
and starts the `BuilderCostStudio` Windows Service and opens the browser:
    BuilderCostStudio-<version>-x64.msi

Key guarantees:
  1. Compiles the zero-dependency native Windows Service host (`BuilderCostService.exe`)
     from `installer/service/BuilderCostService.cs` (C#/.NET Framework 4.x).
  2. Explicitly enumerates & counts every staged file and directory (zero wildcards).
  3. Generates a deterministic WiX v5 payload fragment (GeneratedPayload.wxs) with:
       - One Component per file, each with a deterministic UUIDv5 GUID and KeyPath="yes".
       - Explicit nested <Directory> declarations and <RemoveFolder On="uninstall" />
         for INSTALLFOLDER and every staged subdirectory.
       - Dedicated `BuilderCostServiceComponent` in Product.wxs registering Windows Service
         `BuilderCostStudio` (Delayed Auto-Start) + post-install browser launch CustomAction.
  4. Enforces fail-closed security gates:
       - Zero .env, *.db*, *.pfx, *.p12, *.key, *.pem, *.pyc, or *.log files staged.
       - All 24 paid/optional AI and pricing API keys strictly blank by default.
       - Exact 1:1 count match across source modules, staged files, manifest, and MSI File table.
  5. Runs WiX v5 ICE validation (`wix msi validate`) and fails on any ICE error.
  6. Authenticode-signs `BuilderCostService.exe`, `buildercost_validator.exe`, and the final
     `.msi` with SHA-256 + RFC 3161 SHA-256 timestamping via `signtool.exe`.
"""

from __future__ import annotations

import argparse
import ast
import base64
import hashlib
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unicodedata
import uuid
import xml.etree.ElementTree as ET
from dataclasses import asdict, dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Iterable, Optional

REPO_ROOT = Path(__file__).resolve().parents[1]
INSTALLER_DIR = Path(__file__).resolve().parent
WXS_PATH = INSTALLER_DIR / "Product.wxs"
LAUNCH_CMD = INSTALLER_DIR / "Launch-BuilderCost.cmd"
SERVICE_SOURCE_CS = INSTALLER_DIR / "service" / "BuilderCostService.cs"
SERVICE_EXE_NAME = "BuilderCostService.exe"
WINDOWS_SERVICE_NAME = "BuilderCostStudio"
WINDOWS_SERVICE_DISPLAY_NAME = "BuilderCost Studio"
SERVICE_COMPONENT_ID = "BuilderCostServiceComponent"
SERVICE_COMPONENT_GUID = "F2E4D6C8-1A3B-4C5D-8E7F-9A0B1C2D3E4F"
SERVICE_FILE_ID = "Fil_BuilderCostServiceExe"
LEAN_BIN = REPO_ROOT / "lean_validator" / ".lake" / "build" / "bin" / "buildercost_validator.exe"

DEFAULT_VERSION = "1.2.3"
WIX_UI_EXTENSION = "WixToolset.UI.wixext/5.0.2"
DEFAULT_SIGN_SUBJECT = "CN=BuilderCost Studio (oyesanyf), O=BuilderCost Studio, C=US"
DEFAULT_SIGN_FRIENDLY_NAME = "BuilderCost Studio Code Signing"
DEFAULT_DESCRIPTION = "BuilderCost Studio - AI & Lean 4 Construction Cost Estimator"
DEFAULT_INFO_URL = "https://github.com/oyesanyf/BuilderCost"

# Deterministic UUIDv5 namespace for stable MSI Component GUIDs across rebuilds
MSI_COMPONENT_NAMESPACE = uuid.UUID("7f3b9c42-8e14-4d6f-9a21-6c5e8b40f1a3")
DIRECTORY_CLEANUP_GUID = "D4E7A912-3B6C-48E1-9F20-8A5D1C7E3B49"

TIMESTAMP_SERVERS = (
    "http://timestamp.digicert.com",
    "http://timestamp.sectigo.com",
    "http://time.certum.pl",
)

# All 24 paid/optional AI and pricing API settings that MUST remain strictly blank by default
BLANK_SECRET_SETTING_FIELDS: tuple[str, ...] = (
    "paid_ai_provider",
    "gemini_api_key",
    "gemini_model",
    "gemini_base_url",
    "openai_api_key",
    "openai_model",
    "openai_base_url",
    "anthropic_api_key",
    "anthropic_model",
    "anthropic_base_url",
    "bls_api_key",
    "fred_api_key",
    "census_api_key",
    "google_cse_api_key",
    "google_cse_cx",
    "geoapify_api_key",
    "opencage_api_key",
    "exchangerate_api_key",
    "serpapi_api_key",
    "serper_api_key",
    "brave_search_api_key",
    "tavily_api_key",
    "exa_api_key",
    "onebuild_api_key",
)

FORBIDDEN_STAGE_NAMES = frozenset({".env", ".env.local"})
ALLOWED_DOTENV_NAMES = frozenset({".env.example"})
FORBIDDEN_STAGE_DIRS = frozenset(
    {"__pycache__", ".venv", ".git", ".pytest_cache", ".mypy_cache", ".ruff_cache"}
)
FORBIDDEN_STAGE_SUFFIXES = (
    ".db",
    ".db-wal",
    ".db-shm",
    ".sqlite",
    ".sqlite3",
    ".local.env",
    ".pfx",
    ".p12",
    ".key",
    ".pem",
    ".pvk",
    ".spc",
    ".cer",
    ".crt",
    ".msi",
    ".wixpdb",
    ".cab",
    ".pyc",
    ".pyo",
    ".log",
)
DYNAMIC_SECRET_KEYWORDS = ("api_key", "secret", "token", "password")

NODE_MODULES_EXCLUDE_DIRS = (
    ".bin",
    ".cache",
    ".github",
    "__pycache__",
    "test",
    "tests",
    "__tests__",
    "docs",
    "doc",
    "example",
    "examples",
)
NODE_MODULES_EXCLUDE_SUFFIXES = (
    ".map",
    ".ts",
    ".md",
    ".markdown",
    ".yml",
    ".yaml",
    ".eslintrc",
    ".nycrc",
    ".editorconfig",
    ".npmignore",
    ".jshintrc",
    ".gitattributes",
) + FORBIDDEN_STAGE_SUFFIXES
NODE_MODULES_EXCLUDE_NAMES = (
    ".eslintrc",
    ".eslintrc.json",
    ".eslintrc.js",
    ".nycrc",
    ".editorconfig",
    ".npmignore",
    ".jshintrc",
    ".gitattributes",
    ".travis.yml",
    "Makefile",
)

WIX_NS = "http://wixtoolset.org/schemas/v4/wxs"


def is_forbidden_staged_filename(
    name: str,
    *,
    extra_names: Iterable[str] = (),
    extra_suffixes: Iterable[str] = (),
) -> bool:
    """Case-insensitive fail-closed check for forbidden staged filenames (safe for Windows NTFS)."""
    low = name.lower()
    if low in ALLOWED_DOTENV_NAMES:
        return False
    if low == ".env" or low.startswith(".env."):
        return True
    if low in FORBIDDEN_STAGE_NAMES or low in {n.lower() for n in extra_names}:
        return True
    all_suffixes = tuple(s.lower() for s in (*FORBIDDEN_STAGE_SUFFIXES, *extra_suffixes))
    return low.endswith(all_suffixes)


def is_forbidden_staged_dirname(name: str, *, extra_dirs: Iterable[str] = ()) -> bool:
    """Case-insensitive check for forbidden staged directory names."""
    low = name.lower()
    return low in FORBIDDEN_STAGE_DIRS or low in {d.lower() for d in extra_dirs}


def normalize_thumbprint(raw: str) -> str:
    """Normalize a SHA-1 certificate thumbprint (strips spaces, colons, hyphens, and invisible Unicode marks)."""
    cleaned = "".join(
        ch for ch in raw if unicodedata.category(ch) != "Cf" and ch not in " \t\r\n:-"
    ).upper()
    if not cleaned:
        return ""
    if not re.fullmatch(r"[0-9A-F]{40}", cleaned):
        raise ValueError(
            f"Invalid SHA-1 certificate thumbprint '{raw}' (expected 40 hex characters after normalization)."
        )
    return cleaned


@dataclass(frozen=True)
class StagedFileEntry:
    rel_posix: str
    size: int
    sha256: str
    dir_id: str
    component_id: str
    component_guid: str
    file_id: str
    registry_name: str


@dataclass(frozen=True)
class SigningResult:
    signed: bool
    thumbprint: str
    subject: str
    timestamp_server: str
    status: str
    status_message: str
    public_cer_path: Optional[str]


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def deterministic_id(prefix: str, key: str) -> str:
    """Return a valid <= 20-char MSI Identifier derived deterministically from key."""
    digest = hashlib.sha256(key.lower().encode("utf-8")).hexdigest()[:16]
    return f"{prefix}_{digest}"


def deterministic_guid(key: str) -> str:
    """Return an uppercase deterministic UUIDv5 GUID string for MSI Components."""
    return str(uuid.uuid5(MSI_COMPONENT_NAMESPACE, key.lower())).upper()


def resolve_wix_exe() -> Path:
    found = shutil.which("wix")
    if found:
        return Path(found)
    dotnet_tool = Path.home() / ".dotnet" / "tools" / "wix.exe"
    if dotnet_tool.is_file():
        return dotnet_tool
    raise RuntimeError(
        "WiX Toolset v5 ('wix.exe') not found. Install via: dotnet tool install --global wix --version 5.0.2"
    )


def ensure_wix_ui_extension(wix_exe: Path) -> None:
    """Ensure WixToolset.UI.wixext/5.0.2 is installed so WixUI_Minimal renders the UAC shield wizard."""
    res = subprocess.run([str(wix_exe), "extension", "list", "-g"], capture_output=True, text=True, timeout=60)
    if res.returncode == 0 and "WixToolset.UI.wixext" in (res.stdout or ""):
        return
    print(f"[MSI] Installing WiX UI extension ({WIX_UI_EXTENSION})...", flush=True)
    add = subprocess.run([str(wix_exe), "extension", "add", "-g", WIX_UI_EXTENSION], capture_output=True, text=True, timeout=120)
    if add.returncode != 0:
        detail = (add.stderr or add.stdout or "").strip()
        raise RuntimeError(f"Failed installing {WIX_UI_EXTENSION} (exit {add.returncode}): {detail}")


def resolve_csc_exe() -> Path:
    """Locate built-in Windows .NET Framework 4.x C# compiler (`csc.exe`)."""
    win_dir = Path(os.environ.get("SystemRoot", r"C:\Windows"))
    candidates = [
        win_dir / "Microsoft.NET" / "Framework64" / "v4.0.30319" / "csc.exe",
        win_dir / "Microsoft.NET" / "Framework" / "v4.0.30319" / "csc.exe",
    ]
    for cand in candidates:
        if cand.is_file():
            return cand
    found = shutil.which("csc.exe") or shutil.which("csc")
    if found:
        return Path(found)
    raise RuntimeError(
        "C# compiler ('csc.exe') not found under Windows\\Microsoft.NET\\Framework64\\v4.0.30319 or PATH."
    )


def compile_service_host(
    *,
    output_exe: Path,
    repo_root: Path = REPO_ROOT,
) -> Path:
    """Compile native x64 BuilderCostService.exe directly from installer/service/BuilderCostService.cs."""
    source_cs = repo_root / "installer" / "service" / "BuilderCostService.cs"
    if not source_cs.is_file():
        raise FileNotFoundError(f"Required Windows Service host source missing: {source_cs}")

    csc_exe = resolve_csc_exe()
    output_exe.parent.mkdir(parents=True, exist_ok=True)
    cmd = [
        str(csc_exe),
        "/nologo",
        "/target:exe",
        "/platform:x64",
        "/optimize+",
        "/warn:4",
        "/warnaserror+",
        "/r:System.dll",
        "/r:System.ServiceProcess.dll",
        f"/out:{output_exe}",
    ]
    icon_path = repo_root / "frontend" / "public" / "favicon.ico"
    if icon_path.is_file():
        cmd.append(f"/win32icon:{icon_path}")
    cmd.append(str(source_cs))

    res = subprocess.run(cmd, capture_output=True, text=True, timeout=120)
    if res.returncode != 0 or not output_exe.is_file():
        detail = (res.stderr or res.stdout or "").strip()
        raise RuntimeError(f"Failed compiling {SERVICE_EXE_NAME} (exit {res.returncode}): {detail}")
    return output_exe


def resolve_signtool_exe() -> Path:
    found = shutil.which("signtool.exe") or shutil.which("signtool")
    if found:
        return Path(found)
    kits_root = Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "Windows Kits" / "10" / "bin"
    if kits_root.is_dir():
        candidates = sorted(kits_root.glob("*/x64/signtool.exe"), reverse=True)
        for cand in candidates:
            if cand.is_file():
                return cand
        candidates_x86 = sorted(kits_root.glob("*/x86/signtool.exe"), reverse=True)
        for cand in candidates_x86:
            if cand.is_file():
                return cand
    app_cert = (
        Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)"))
        / "Windows Kits"
        / "10"
        / "App Certification Kit"
        / "signtool.exe"
    )
    if app_cert.is_file():
        return app_cert
    raise RuntimeError(
        "Windows SDK 'signtool.exe' not found on PATH or in Windows Kits 10. "
        "Install the Windows 10/11 SDK Signing Tools."
    )


def copy_tree_clean(
    src: Path,
    dst: Path,
    *,
    exclude_dirs: Iterable[str] = ("__pycache__", ".pytest_cache", ".venv", ".git", ".lake", "data"),
    exclude_suffixes: Iterable[str] = FORBIDDEN_STAGE_SUFFIXES,
    exclude_names: Iterable[str] = FORBIDDEN_STAGE_NAMES,
) -> int:
    if not src.is_dir():
        raise FileNotFoundError(f"Required source directory missing: {src}")
    excl_dirs_low = {d.lower() for d in exclude_dirs}
    copied = 0
    for root, dirs, files in os.walk(src):
        dirs[:] = sorted(d for d in dirs if d.lower() not in excl_dirs_low)
        rel_root = Path(root).relative_to(src)
        target_dir = dst / rel_root
        dir_created = False
        for fname in sorted(files):
            if is_forbidden_staged_filename(fname, extra_names=exclude_names, extra_suffixes=exclude_suffixes):
                continue
            if not dir_created:
                target_dir.mkdir(parents=True, exist_ok=True)
                dir_created = True
            shutil.copy2(Path(root) / fname, target_dir / fname)
            copied += 1
    return copied


def verify_blank_secret_defaults(repo_root: Path = REPO_ROOT, stage_dir: Optional[Path] = None) -> None:
    """Fail closed if any paid/optional AI or pricing API key default is non-blank.

    Verifies BOTH backend/app/config.py (stdlib AST + Pydantic model_fields defaults when available,
    isolated from build-host environment variables) AND backend/.env.example.
    """
    config_py = (stage_dir / "backend" / "app" / "config.py") if stage_dir else (repo_root / "backend" / "app" / "config.py")
    if not config_py.is_file():
        raise FileNotFoundError(f"Expected backend config at {config_py}")

    tree = ast.parse(config_py.read_text(encoding="utf-8"), filename=str(config_py))
    settings_defaults: dict[str, object] = {}
    for node in tree.body:
        if isinstance(node, ast.ClassDef) and node.name == "Settings":
            for stmt in node.body:
                if isinstance(stmt, ast.AnnAssign) and isinstance(stmt.target, ast.Name):
                    if isinstance(stmt.value, ast.Constant):
                        settings_defaults[stmt.target.id] = stmt.value.value
                    else:
                        settings_defaults[stmt.target.id] = "<non-constant>"

    missing_cfg = [f for f in BLANK_SECRET_SETTING_FIELDS if f not in settings_defaults]
    if missing_cfg:
        raise RuntimeError(f"Expected blank secret field(s) missing from Settings AST in {config_py}: {missing_cfg}")

    # Enforce blank defaults on all 24 known fields PLUS any dynamically discovered secret/key/token/password field
    checked_fields = list(BLANK_SECRET_SETTING_FIELDS)
    for field_name in sorted(settings_defaults):
        if field_name not in checked_fields and any(kw in field_name.lower() for kw in DYNAMIC_SECRET_KEYWORDS):
            checked_fields.append(field_name)

    non_blank_ast = [f for f in checked_fields if settings_defaults.get(f) != ""]
    if non_blank_ast:
        raise RuntimeError(f"Refusing to package non-blank secret default(s) in {config_py}: {non_blank_ast}")

    # Also verify Pydantic Settings.model_fields defaults directly on the target config_py
    # without being polluted by unrelated API keys in the build machine's shell environment
    # and without emitting __pycache__/*.pyc into stage_dir.
    prev_dont_write_bytecode = sys.dont_write_bytecode
    sys.dont_write_bytecode = True
    try:
        mod_name = f"_buildercost_cfg_check_{uuid.uuid4().hex}"
        spec = importlib.util.spec_from_file_location(mod_name, config_py)
        if spec and spec.loader:
            cfg_mod = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(cfg_mod)
            settings_cls = getattr(cfg_mod, "Settings", None)
            if settings_cls is not None and hasattr(settings_cls, "model_fields"):
                non_blank_model = [
                    f
                    for f in checked_fields
                    if f not in settings_cls.model_fields or str(settings_cls.model_fields[f].default or "").strip() != ""
                ]
                if non_blank_model:
                    raise RuntimeError(
                        f"Refusing to package non-blank secret defaults in Settings.model_fields: {non_blank_model}"
                    )
    except ModuleNotFoundError:
        pass
    finally:
        sys.dont_write_bytecode = prev_dont_write_bytecode

    env_example = (stage_dir / "backend" / ".env.example") if stage_dir else (repo_root / "backend" / ".env.example")
    if not env_example.is_file():
        raise FileNotFoundError(f"Expected .env.example at {env_example}")

    env_upper_keys = {f.upper() for f in checked_fields}
    seen_keys: set[str] = set()
    bad_env_keys: list[str] = []
    for raw_line in env_example.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        k, v = line.split("=", 1)
        k_up = k.strip().upper()
        is_secret_key = k_up in env_upper_keys or any(kw.upper() in k_up for kw in DYNAMIC_SECRET_KEYWORDS)
        if is_secret_key:
            seen_keys.add(k_up)
            if v.strip() != "":
                bad_env_keys.append(k_up)

    if bad_env_keys:
        raise RuntimeError(f"Non-blank secret value(s) in {env_example}: {bad_env_keys}")
    missing_env_keys = sorted(env_upper_keys - seen_keys)
    if missing_env_keys:
        raise RuntimeError(f"Missing expected blank key entries in {env_example}: {missing_env_keys}")


def ensure_prerequisites(
    *,
    skip_lean_build: bool,
    skip_npm_install: bool,
    repo_root: Path = REPO_ROOT,
) -> Path:
    lean_bin = repo_root / "lean_validator" / ".lake" / "build" / "bin" / "buildercost_validator.exe"
    if not lean_bin.is_file():
        if skip_lean_build:
            raise FileNotFoundError(f"Lean 4 validator binary missing at {lean_bin}")
        env = os.environ.copy()
        elan_bin = Path.home() / ".elan" / "bin"
        if elan_bin.is_dir():
            env["PATH"] = f"{elan_bin}{os.pathsep}{env.get('PATH', '')}"
        print("[MSI] Compiling Lean 4 validator binary via lake build...", flush=True)
        res = subprocess.run(["lake", "build"], cwd=str(repo_root / "lean_validator"), env=env)
        if res.returncode != 0 or not lean_bin.is_file():
            raise RuntimeError(f"lake build failed (exit {res.returncode})")

    express_dir = repo_root / "frontend" / "node_modules" / "express"
    if not express_dir.is_dir():
        if skip_npm_install:
            raise FileNotFoundError(f"frontend/node_modules missing at {express_dir}")
        npm_exe = shutil.which("npm.cmd") or shutil.which("npm")
        if not npm_exe:
            raise RuntimeError("npm executable not found on PATH")
        print("[MSI] Installing production frontend dependencies...", flush=True)
        res = subprocess.run(
            [npm_exe, "ci", "--omit=dev", "--ignore-scripts"],
            cwd=str(repo_root / "frontend"),
        )
        if res.returncode != 0:
            raise RuntimeError(f"npm ci failed (exit {res.returncode})")

    return lean_bin


def stage_payload(
    *,
    repo_root: Path = REPO_ROOT,
    stage_dir: Optional[Path] = None,
    lean_bin: Optional[Path] = None,
    service_bin: Optional[Path] = None,
    require_lean_bin: bool = True,
    require_service_bin: bool = True,
    require_node_modules: bool = True,
) -> Path:
    """Stage every single runtime file into a clean directory tree."""
    dst = stage_dir or (repo_root / "dist" / "msi-stage")
    if dst.exists():
        shutil.rmtree(dst)
    dst.mkdir(parents=True, exist_ok=True)

    # Top-level launchers, Windows Service host & docs
    for top in ("start.py", "start.ps1", "README.md", "SECURITY.md"):
        src_top = repo_root / top
        if not src_top.is_file():
            raise FileNotFoundError(f"Required top-level file missing: {src_top}")
        shutil.copy2(src_top, dst / top)
    launch_src = repo_root / "installer" / "Launch-BuilderCost.cmd"
    if not launch_src.is_file():
        raise FileNotFoundError(f"Required launcher missing: {launch_src}")
    shutil.copy2(launch_src, dst / "Launch-BuilderCost.cmd")

    resolved_service_bin = service_bin or (repo_root / "dist" / "service-bin" / SERVICE_EXE_NAME)
    if resolved_service_bin.is_file():
        shutil.copy2(resolved_service_bin, dst / SERVICE_EXE_NAME)
    elif require_service_bin:
        raise FileNotFoundError(f"Required compiled Windows Service binary missing: {resolved_service_bin}")

    # Documentation suite
    copy_tree_clean(repo_root / "docs", dst / "docs")

    # Backend source + requirements + .env.example (zero .venv, zero .env, zero *.db)
    (dst / "backend").mkdir(parents=True, exist_ok=True)
    for bf in ("requirements.txt", ".env.example"):
        src_bf = repo_root / "backend" / bf
        if not src_bf.is_file():
            raise FileNotFoundError(f"Required backend file missing: {src_bf}")
        shutil.copy2(src_bf, dst / "backend" / bf)
    copy_tree_clean(repo_root / "backend" / "app", dst / "backend" / "app")

    # Frontend server, manifests, public UI, and production node_modules
    (dst / "frontend").mkdir(parents=True, exist_ok=True)
    for ff in ("server.js", "package.json", "package-lock.json"):
        src_ff = repo_root / "frontend" / ff
        if not src_ff.is_file():
            raise FileNotFoundError(f"Required frontend file missing: {src_ff}")
        shutil.copy2(src_ff, dst / "frontend" / ff)
    copy_tree_clean(repo_root / "frontend" / "public", dst / "frontend" / "public")

    nm_src = repo_root / "frontend" / "node_modules"
    if nm_src.is_dir():
        copy_tree_clean(
            nm_src,
            dst / "frontend" / "node_modules",
            exclude_dirs=NODE_MODULES_EXCLUDE_DIRS,
            exclude_suffixes=NODE_MODULES_EXCLUDE_SUFFIXES,
            exclude_names=NODE_MODULES_EXCLUDE_NAMES,
        )
    elif require_node_modules:
        raise FileNotFoundError(f"Required frontend/node_modules missing: {nm_src}")

    # Lean 4 full proof sources (including root BuilderCost.lean!) + standalone validator binary
    lean_stage = dst / "lean_validator"
    lean_stage.mkdir(parents=True, exist_ok=True)
    for lf in ("lean-toolchain", "lakefile.toml", "lake-manifest.json", "BuilderCost.lean", "Main.lean"):
        src_lf = repo_root / "lean_validator" / lf
        if not src_lf.is_file():
            raise FileNotFoundError(f"Required Lean 4 source file missing: {src_lf}")
        shutil.copy2(src_lf, lean_stage / lf)
    copy_tree_clean(repo_root / "lean_validator" / "BuilderCost", lean_stage / "BuilderCost")

    resolved_lean_bin = lean_bin or (repo_root / "lean_validator" / ".lake" / "build" / "bin" / "buildercost_validator.exe")
    if resolved_lean_bin.is_file():
        lean_stage_bin = lean_stage / ".lake" / "build" / "bin"
        lean_stage_bin.mkdir(parents=True, exist_ok=True)
        shutil.copy2(resolved_lean_bin, lean_stage_bin / resolved_lean_bin.name)
    elif require_lean_bin:
        raise FileNotFoundError(f"Required compiled Lean 4 binary missing: {resolved_lean_bin}")

    return dst


def verify_staged_payload(
    stage_dir: Path,
    *,
    repo_root: Path = REPO_ROOT,
    require_lean_bin: bool = True,
    require_service_bin: bool = True,
    require_node_modules: bool = True,
) -> dict[str, int]:
    """Audit every staged file and directory; fail closed on any missing, empty, or forbidden entry."""
    # Verify blank default secrets FIRST (so any accidental side-effect would still be caught below)
    verify_blank_secret_defaults(repo_root=repo_root, stage_dir=stage_dir)

    forbidden_files: list[str] = []
    forbidden_dirs: list[str] = []
    bad_wix_chars: list[str] = []
    empty_dirs: list[str] = []

    for root, dirs, files in os.walk(stage_dir):
        root_path = Path(root)
        rel_root = root_path.relative_to(stage_dir)
        if rel_root != Path(".") and not dirs and not files:
            empty_dirs.append(rel_root.as_posix())
        for d in dirs:
            dp = root_path / d
            rel_d = dp.relative_to(stage_dir).as_posix().lower()
            if is_forbidden_staged_dirname(d) or rel_d == "backend/data":
                forbidden_dirs.append(str(dp))
            if "$(" in d or "!(" in d:
                bad_wix_chars.append(str(dp))
        for f in files:
            fp = root_path / f
            if is_forbidden_staged_filename(f):
                forbidden_files.append(str(fp))
            if "$(" in f or "!(" in f:
                bad_wix_chars.append(str(fp))

    if forbidden_dirs:
        raise RuntimeError(f"Refusing to package forbidden directories: {forbidden_dirs}")
    if forbidden_files:
        raise RuntimeError(f"Refusing to package forbidden runtime/secret files: {forbidden_files}")
    if bad_wix_chars:
        raise RuntimeError(f"Unsupported WiX preprocessor sequence in staged path(s): {bad_wix_chars}")
    if empty_dirs:
        raise RuntimeError(f"Refusing to package ghost empty directories (not created on disk by MSI): {empty_dirs}")

    # Verify exact 1:1 count parity for all first-party application trees (all non-forbidden files)
    def _count_files(base: Path) -> list[str]:
        result: list[str] = []
        excl_dirs_low = {"__pycache__", ".pytest_cache", ".venv", ".git", ".lake", "data"}
        for root, dirs, files in os.walk(base):
            dirs[:] = [d for d in dirs if d.lower() not in excl_dirs_low]
            for fn in sorted(files):
                if is_forbidden_staged_filename(fn):
                    continue
                result.append(Path(root, fn).relative_to(base).as_posix())
        return sorted(result)

    for rel_tree in (
        "backend/app",
        "frontend/public",
        "docs",
        "lean_validator/BuilderCost",
    ):
        src_list = _count_files(repo_root / rel_tree)
        stg_list = _count_files(stage_dir / rel_tree)
        if src_list != stg_list:
            missing = sorted(set(src_list) - set(stg_list))
            extra = sorted(set(stg_list) - set(src_list))
            raise RuntimeError(
                f"File parity mismatch in {rel_tree}: missing={missing}, extra={extra}"
            )

    required_exact = [
        "start.py",
        "start.ps1",
        "Launch-BuilderCost.cmd",
        "README.md",
        "SECURITY.md",
        "backend/requirements.txt",
        "backend/.env.example",
        "backend/app/main.py",
        "backend/app/persistence.py",
        "backend/app/excel_report.py",
        "backend/app/pricing_engine.py",
        "backend/app/rl_engine.py",
        "backend/app/config.py",
        "frontend/server.js",
        "frontend/package.json",
        "frontend/package-lock.json",
        "frontend/public/index.html",
        "frontend/public/app.js",
        "frontend/public/styles.css",
        "frontend/public/favicon.ico",
        "lean_validator/lean-toolchain",
        "lean_validator/lakefile.toml",
        "lean_validator/lake-manifest.json",
        "lean_validator/BuilderCost.lean",
        "lean_validator/Main.lean",
    ]
    if require_node_modules:
        required_exact.append("frontend/node_modules/express/package.json")
    if require_lean_bin:
        required_exact.append("lean_validator/.lake/build/bin/buildercost_validator.exe")
    if require_service_bin:
        required_exact.append(SERVICE_EXE_NAME)

    missing_required = [rel for rel in required_exact if not (stage_dir / rel).is_file()]
    if missing_required:
        raise RuntimeError(f"Missing required staged file(s): {missing_required}")

    # Compute exact area breakdown counts
    counts = {
        "root": 0,
        "docs": 0,
        "backend": 0,
        "frontend_public": 0,
        "frontend_core": 0,
        "frontend_node_modules": 0,
        "lean_validator": 0,
        "other": 0,
    }
    total_files = 0
    for p in sorted(stage_dir.rglob("*")):
        if not p.is_file():
            continue
        total_files += 1
        rel = p.relative_to(stage_dir).as_posix()
        if "/" not in rel:
            counts["root"] += 1
        elif rel.startswith("docs/"):
            counts["docs"] += 1
        elif rel.startswith("backend/"):
            counts["backend"] += 1
        elif rel.startswith("frontend/public/"):
            counts["frontend_public"] += 1
        elif rel.startswith("frontend/node_modules/"):
            counts["frontend_node_modules"] += 1
        elif rel.startswith("frontend/"):
            counts["frontend_core"] += 1
        elif rel.startswith("lean_validator/"):
            counts["lean_validator"] += 1
        else:
            counts["other"] += 1
    counts["total_files"] = total_files
    return counts


def enumerate_staged_tree(stage_dir: Path) -> tuple[list[str], list[StagedFileEntry]]:
    """Deterministically enumerate every single staged subdirectory and every staged file."""
    dir_rel_list: list[str] = []
    file_entries: list[StagedFileEntry] = []

    seen_ids: set[str] = {
        "INSTALLFOLDER",
        "ProgramDataAppFolder",
        "ApplicationProgramsFolder",
        SERVICE_COMPONENT_ID,
        SERVICE_FILE_ID,
    }
    seen_case_insensitive_paths: set[str] = set()

    for root, dirs, files in os.walk(stage_dir):
        dirs[:] = sorted(dirs)
        files = sorted(files)
        rel_dir = Path(root).relative_to(stage_dir)
        rel_dir_posix = "" if rel_dir == Path(".") else rel_dir.as_posix()

        if rel_dir_posix:
            dir_rel_list.append(rel_dir_posix)
            dir_id = deterministic_id("Dir", rel_dir_posix)
            if dir_id in seen_ids:
                raise RuntimeError(f"Deterministic Directory ID collision for {rel_dir_posix}: {dir_id}")
            seen_ids.add(dir_id)
        else:
            dir_id = "INSTALLFOLDER"

        for fname in files:
            fpath = Path(root) / fname
            rel_posix = f"{rel_dir_posix}/{fname}" if rel_dir_posix else fname
            ci_key = rel_posix.lower()
            if ci_key in seen_case_insensitive_paths:
                raise RuntimeError(f"Case-insensitive duplicate file path in staging tree: {rel_posix}")
            seen_case_insensitive_paths.add(ci_key)

            if ci_key == SERVICE_EXE_NAME.lower():
                comp_id = SERVICE_COMPONENT_ID
                comp_guid = SERVICE_COMPONENT_GUID
                file_id = SERVICE_FILE_ID
                reg_name = "service_host_exe"
            else:
                comp_id = deterministic_id("Cmp", rel_posix)
                comp_guid = deterministic_guid(rel_posix)
                file_id = deterministic_id("Fil", rel_posix)
                reg_name = deterministic_id("f", rel_posix)
                for ident in (comp_id, file_id):
                    if len(ident) > 72:
                        raise RuntimeError(f"MSI Identifier exceeds 72 chars: {ident}")
                    if ident in seen_ids:
                        raise RuntimeError(f"Deterministic MSI Identifier collision for {rel_posix}: {ident}")
                    seen_ids.add(ident)

            file_entries.append(
                StagedFileEntry(
                    rel_posix=rel_posix,
                    size=fpath.stat().st_size,
                    sha256=sha256_file(fpath),
                    dir_id=dir_id,
                    component_id=comp_id,
                    component_guid=comp_guid,
                    file_id=file_id,
                    registry_name=reg_name,
                )
            )

    dir_rel_list.sort()
    file_entries.sort(key=lambda e: e.rel_posix)
    return dir_rel_list, file_entries


def generate_wix_payload_fragment(
    *,
    stage_dir: Path,
    output_wxs: Path,
) -> tuple[list[str], list[StagedFileEntry]]:
    """Generate GeneratedPayload.wxs with explicit per-file HKCU KeyPaths and RemoveFolder rows."""
    dir_rel_list, file_entries = enumerate_staged_tree(stage_dir)

    ET.register_namespace("", WIX_NS)

    def _el(tag: str, attrib: Optional[dict[str, str]] = None) -> ET.Element:
        return ET.Element(f"{{{WIX_NS}}}{tag}", attrib or {})

    root = _el("Wix")
    fragment = _el("Fragment")
    root.append(fragment)

    # 1. Explicit nested Directory hierarchy under INSTALLFOLDER
    dir_ref = _el("DirectoryRef", {"Id": "INSTALLFOLDER"})
    fragment.append(dir_ref)

    dir_nodes: dict[str, ET.Element] = {"": dir_ref}
    dir_ids: dict[str, str] = {"": "INSTALLFOLDER"}
    for rel_dir in dir_rel_list:
        parent_rel = rel_dir.rsplit("/", 1)[0] if "/" in rel_dir else ""
        leaf_name = rel_dir.rsplit("/", 1)[1] if "/" in rel_dir else rel_dir
        d_id = deterministic_id("Dir", rel_dir)
        d_el = _el("Directory", {"Id": d_id, "Name": leaf_name})
        dir_nodes[parent_rel].append(d_el)
        dir_nodes[rel_dir] = d_el
        dir_ids[rel_dir] = d_id

    # 2. Explicit one-Component-per-file group with native per-machine File KeyPath="yes"
    #    (BuilderCostService.exe is owned by BuilderCostServiceComponent in Product.wxs with ServiceInstall/ServiceControl)
    cg_files = _el("ComponentGroup", {"Id": "StagedApplicationFiles"})
    fragment.append(cg_files)

    for entry in file_entries:
        if entry.rel_posix.lower() == SERVICE_EXE_NAME.lower():
            continue
        rel_win = entry.rel_posix.replace("/", "\\")
        comp = _el(
            "Component",
            {
                "Id": entry.component_id,
                "Directory": entry.dir_id,
                "Guid": entry.component_guid,
            },
        )
        comp.append(
            _el(
                "File",
                {
                    "Id": entry.file_id,
                    "Source": f"!(bindpath.StageDir)\\{rel_win}",
                    "KeyPath": "yes",
                },
            )
        )
        cg_files.append(comp)

    # 3. Explicit RemoveFolder cleanup for INSTALLFOLDER and every staged subdirectory
    cg_cleanup = _el("ComponentGroup", {"Id": "StagedDirectoryCleanup"})
    fragment.append(cg_cleanup)

    cleanup_comp = _el(
        "Component",
        {
            "Id": "StagedDirectoryCleanupComponent",
            "Directory": "INSTALLFOLDER",
            "Guid": DIRECTORY_CLEANUP_GUID,
        },
    )
    cleanup_comp.append(
        _el(
            "RemoveFolder",
            {
                "Id": "Rem_INSTALLFOLDER",
                "Directory": "INSTALLFOLDER",
                "On": "uninstall",
            },
        )
    )
    for rel_dir in dir_rel_list:
        d_id = dir_ids[rel_dir]
        cleanup_comp.append(
            _el(
                "RemoveFolder",
                {
                    "Id": deterministic_id("Rem", rel_dir),
                    "Directory": d_id,
                    "On": "uninstall",
                },
            )
        )
    cleanup_comp.append(
        _el(
            "RegistryValue",
            {
                "Root": "HKLM",
                "Key": r"Software\BuilderCostStudio",
                "Name": "DirectoriesInstalled",
                "Type": "integer",
                "Value": "1",
                "KeyPath": "yes",
            },
        )
    )
    cg_cleanup.append(cleanup_comp)

    output_wxs.parent.mkdir(parents=True, exist_ok=True)
    tree = ET.ElementTree(root)
    if hasattr(ET, "indent"):
        ET.indent(tree, space="  ")
    tree.write(output_wxs, encoding="utf-8", xml_declaration=True)
    return dir_rel_list, file_entries


def _run_powershell(script: str, extra_env: Optional[dict[str, str]] = None, timeout: float = 120.0) -> subprocess.CompletedProcess[str]:
    env = {k: v for k, v in os.environ.items() if k.lower() != "psmodulepath"}
    if extra_env:
        env.update(extra_env)
    return subprocess.run(
        [
            "powershell.exe",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ],
        env=env,
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def ensure_local_codesign_cert(
    *,
    subject: str = DEFAULT_SIGN_SUBJECT,
    friendly_name: str = DEFAULT_SIGN_FRIENDLY_NAME,
    public_cer_out: Path,
    auto_create: bool = True,
) -> tuple[str, str]:
    """Find or create a 4096-bit RSA SHA-256 Code Signing cert in Cert:\\CurrentUser\\My.

    Also exports the PUBLIC .cer file (never the private key) and registers it in
    Cert:\\CurrentUser\\TrustedPublisher (silent, zero UI prompt).
    """
    public_cer_out.parent.mkdir(parents=True, exist_ok=True)
    ps_script = r"""
$ErrorActionPreference = 'Stop'
Import-Module Microsoft.PowerShell.Security -ErrorAction SilentlyContinue
Import-Module PKI -ErrorAction SilentlyContinue
$subj = $env:BUILDERCOST_CERT_SUBJECT
$friendly = $env:BUILDERCOST_CERT_FRIENDLY
$cerOut = $env:BUILDERCOST_CER_OUT
$autoCreate = $env:BUILDERCOST_AUTO_CREATE -eq '1'
$now = Get-Date

$existing = Get-ChildItem Cert:\CurrentUser\My | Where-Object {
    $_.HasPrivateKey -and
    $_.Subject -eq $subj -and
    $_.NotAfter -gt $now.AddDays(30) -and
    ($_.EnhancedKeyUsageList | Where-Object { $_.ObjectId -eq '1.3.6.1.5.5.7.3.3' })
} | Sort-Object NotAfter -Descending | Select-Object -First 1

if ($null -eq $existing) {
    if (-not $autoCreate) {
        throw "No valid Code Signing certificate found in Cert:\CurrentUser\My matching '$subj'."
    }
    $existing = New-SelfSignedCertificate `
        -Type CodeSigningCert `
        -Subject $subj `
        -FriendlyName $friendly `
        -KeyAlgorithm RSA `
        -KeyLength 4096 `
        -HashAlgorithm SHA256 `
        -KeyExportPolicy Exportable `
        -KeyUsage DigitalSignature `
        -CertStoreLocation 'Cert:\CurrentUser\My' `
        -NotAfter $now.AddYears(5)
}

Export-Certificate -Cert $existing -FilePath $cerOut -Force | Out-Null

# Silently register public cert in CurrentUser\TrustedPublisher (no Win32 prompt)
$alreadyTrusted = Get-ChildItem Cert:\CurrentUser\TrustedPublisher -ErrorAction SilentlyContinue |
    Where-Object { $_.Thumbprint -eq $existing.Thumbprint } | Select-Object -First 1
if ($null -eq $alreadyTrusted) {
    Import-Certificate -FilePath $cerOut -CertStoreLocation 'Cert:\CurrentUser\TrustedPublisher' | Out-Null
}

@{
    thumbprint = $existing.Thumbprint
    subject = $existing.Subject
    not_after = $existing.NotAfter.ToString('o')
} | ConvertTo-Json -Compress
"""
    res = _run_powershell(
        ps_script,
        extra_env={
            "BUILDERCOST_CERT_SUBJECT": subject,
            "BUILDERCOST_CERT_FRIENDLY": friendly_name,
            "BUILDERCOST_CER_OUT": str(public_cer_out),
            "BUILDERCOST_AUTO_CREATE": "1" if auto_create else "0",
        },
    )
    if res.returncode != 0:
        raise RuntimeError(f"Failed resolving/creating Code Signing certificate: {res.stderr.strip() or res.stdout.strip()}")
    data = json.loads(res.stdout.strip().splitlines()[-1])
    return str(data["thumbprint"]), str(data["subject"])


def _is_fatal_non_tsa_signtool_error(detail: str) -> bool:
    """Return True when signtool failed due to certificate/PFX/parameter errors rather than TSA connectivity."""
    low = detail.lower()
    fatal_markers = (
        "invalid sha1 hash",
        "no certificates were found",
        "specified pfx password is not correct",
        "password is not correct",
        "file not found",
        "cannot find the file",
        "invalid parameter",
        "cannot be signed",
        "0x80070056",  # ERROR_INVALID_PASSWORD
        "0x80092006",  # CRYPT_E_NO_PROVIDER
        "0x800b0101",  # CERT_E_EXPIRED
    )
    return any(marker in low for marker in fatal_markers)


def sign_file_with_signtool(
    target_path: Path,
    *,
    signtool_exe: Path,
    thumbprint: Optional[str] = None,
    pfx_path: Optional[Path] = None,
    pfx_unlock: Optional[str] = None,
    description: str = DEFAULT_DESCRIPTION,
    info_url: str = DEFAULT_INFO_URL,
) -> str:
    """Sign a PE (.exe/.dll) or Windows Installer (.msi) with SHA-256 + RFC 3161 timestamp."""
    if not target_path.is_file():
        raise FileNotFoundError(f"Cannot sign missing file: {target_path}")

    base_cmd = [str(signtool_exe), "sign", "/fd", "SHA256", "/d", description, "/du", info_url]
    if pfx_path is not None:
        base_cmd.extend(["/f", str(pfx_path)])
        if pfx_unlock:
            base_cmd.extend(["/p", pfx_unlock])
    elif thumbprint:
        norm_thumb = normalize_thumbprint(thumbprint)
        base_cmd.extend(["/s", "My", "/sha1", norm_thumb])
    else:
        raise ValueError("Either thumbprint or pfx_path must be supplied for signing.")

    last_err = ""
    for tsa in TIMESTAMP_SERVERS:
        cmd = [*base_cmd, "/tr", tsa, "/td", "SHA256", str(target_path)]
        res = subprocess.run(cmd, capture_output=True, text=True, timeout=90)
        if res.returncode == 0:
            return tsa
        last_err = (res.stderr or res.stdout or "").strip()
        if _is_fatal_non_tsa_signtool_error(last_err):
            raise RuntimeError(f"signtool sign failed for {target_path.name} (exit {res.returncode}): {last_err}")

    # Fallback: sign without external timestamp ONLY if TSA servers are unreachable
    print(
        f"[MSI:WARN] RFC 3161 timestamp servers unreachable ({last_err}); signing with SHA-256 without external TSA...",
        flush=True,
    )
    cmd_no_ts = [*base_cmd, str(target_path)]
    res = subprocess.run(cmd_no_ts, capture_output=True, text=True, timeout=60)
    if res.returncode != 0:
        detail = (res.stderr or res.stdout or "").strip()
        raise RuntimeError(f"signtool sign failed for {target_path.name} (exit {res.returncode}): {detail}")
    return ""


def validate_authenticode_info(
    info: dict[str, object],
    *,
    target_label: str,
    expected_thumbprint: Optional[str] = None,
    now_utc: Optional[datetime] = None,
) -> dict[str, object]:
    """Strict allowlist verification of parsed Get-AuthenticodeSignature metadata."""
    sig_type = str(info.get("signature_type", ""))
    signer_thumb = str(info.get("signer_thumbprint", "")).strip()
    status = str(info.get("status", ""))
    status_msg = str(info.get("status_message", ""))

    if sig_type != "Authenticode" or not signer_thumb:
        raise RuntimeError(f"Authenticode signature missing on {target_label}: {info}")

    if not bool(info.get("has_code_signing_eku", False)):
        raise RuntimeError(f"Signer certificate lacks Code Signing EKU (1.3.6.1.5.5.7.3.3) on {target_label}: {info}")

    now = now_utc or datetime.now(timezone.utc)
    not_before_raw = str(info.get("signer_not_before_utc", "")).strip()
    not_after_raw = str(info.get("signer_not_after_utc", "")).strip()
    if not_before_raw and not_after_raw:
        not_before = datetime.fromisoformat(not_before_raw.replace("Z", "+00:00"))
        not_after = datetime.fromisoformat(not_after_raw.replace("Z", "+00:00"))
        if now < not_before or now > not_after:
            raise RuntimeError(
                f"Signer certificate is outside its validity period [{not_before_raw}, {not_after_raw}] on {target_label}."
            )

    if status == "Valid":
        pass
    elif status == "UnknownError":
        msg_low = status_msg.lower()
        is_untrusted_root = (
            "terminated in a root certificate which is not trusted" in msg_low
            or "untrusted root" in msg_low
            or "0x800b0109" in msg_low
        )
        if not is_untrusted_root:
            raise RuntimeError(f"Authenticode signature rejected (UnknownError not due to untrusted self-signed root) on {target_label}: {info}")
    else:
        # Rejects NotSigned, HashMismatch, NotTrusted, NotSupportedFileFormat, Incompatible, etc.
        raise RuntimeError(f"Authenticode signature invalid on {target_label}: {info}")

    if expected_thumbprint:
        exp_norm = normalize_thumbprint(expected_thumbprint)
        if signer_thumb.upper() != exp_norm:
            raise RuntimeError(
                f"Signer thumbprint mismatch on {target_label}: expected {exp_norm}, got {signer_thumb}"
            )
    return info


def verify_authenticode_signature(
    target_path: Path,
    *,
    expected_thumbprint: Optional[str] = None,
) -> dict[str, object]:
    """Inspect and assert valid Authenticode cryptographic integrity on target_path."""
    ps_script = r"""
$ErrorActionPreference = 'Stop'
$sig = Get-AuthenticodeSignature -FilePath $env:BUILDERCOST_TARGET_FILE
$hasEku = $false
if ($sig.SignerCertificate) {
    $eku = $sig.SignerCertificate.EnhancedKeyUsageList | Where-Object { $_.ObjectId -eq '1.3.6.1.5.5.7.3.3' }
    $hasEku = ($null -ne $eku)
}
@{
    status = [string]$sig.Status
    status_message = [string]$sig.StatusMessage
    signature_type = [string]$sig.SignatureType
    signer_thumbprint = if ($sig.SignerCertificate) { [string]$sig.SignerCertificate.Thumbprint } else { '' }
    signer_subject = if ($sig.SignerCertificate) { [string]$sig.SignerCertificate.Subject } else { '' }
    signer_not_before_utc = if ($sig.SignerCertificate) { $sig.SignerCertificate.NotBefore.ToUniversalTime().ToString('o') } else { '' }
    signer_not_after_utc = if ($sig.SignerCertificate) { $sig.SignerCertificate.NotAfter.ToUniversalTime().ToString('o') } else { '' }
    has_code_signing_eku = [bool]$hasEku
    timestamper_subject = if ($sig.TimeStamperCertificate) { [string]$sig.TimeStamperCertificate.Subject } else { '' }
} | ConvertTo-Json -Compress
"""
    res = _run_powershell(ps_script, extra_env={"BUILDERCOST_TARGET_FILE": str(target_path)})
    if res.returncode != 0:
        raise RuntimeError(f"Get-AuthenticodeSignature failed for {target_path}: {res.stderr.strip()}")
    info = json.loads(res.stdout.strip().splitlines()[-1])
    return validate_authenticode_info(info, target_label=str(target_path), expected_thumbprint=expected_thumbprint)


def export_public_cer_from_signed_file(signed_path: Path, cer_out: Path) -> Path:
    """Export ONLY the public X.509 SignerCertificate (.cer, never private key) from a signed file."""
    cer_out.parent.mkdir(parents=True, exist_ok=True)
    ps_script = r"""
$ErrorActionPreference = 'Stop'
$sig = Get-AuthenticodeSignature -FilePath $env:BUILDERCOST_SIGNED_FILE
if ($null -eq $sig.SignerCertificate) {
    throw "No SignerCertificate present on $env:BUILDERCOST_SIGNED_FILE"
}
$bytes = $sig.SignerCertificate.Export([System.Security.Cryptography.X509Certificates.X509ContentType]::Cert)
[System.IO.File]::WriteAllBytes($env:BUILDERCOST_CER_OUT, $bytes)
"""
    res = _run_powershell(
        ps_script,
        extra_env={
            "BUILDERCOST_SIGNED_FILE": str(signed_path),
            "BUILDERCOST_CER_OUT": str(cer_out),
        },
    )
    if res.returncode != 0 or not cer_out.is_file():
        raise RuntimeError(f"Failed exporting public signer certificate: {res.stderr.strip() or res.stdout.strip()}")
    return cer_out


def verify_msi_file_table_count(msi_path: Path, expected_count: int) -> int:
    """Query the MSI File table via WindowsInstaller COM and assert 1:1 file count parity."""
    ps_script = r"""
$ErrorActionPreference = 'Stop'
$wi = New-Object -ComObject WindowsInstaller.Installer
$db = $wi.OpenDatabase($env:BUILDERCOST_MSI_PATH, 0)
$view = $db.OpenView("SELECT File FROM File")
$view.Execute()
$count = 0
while ($null -ne ($rec = $view.Fetch())) { $count++ }
$view.Close()
[System.Runtime.InteropServices.Marshal]::ReleaseComObject($view) | Out-Null
[System.Runtime.InteropServices.Marshal]::ReleaseComObject($db) | Out-Null
[System.Runtime.InteropServices.Marshal]::ReleaseComObject($wi) | Out-Null
Write-Output $count
"""
    res = _run_powershell(ps_script, extra_env={"BUILDERCOST_MSI_PATH": str(msi_path)})
    if res.returncode != 0:
        raise RuntimeError(f"Failed reading MSI File table: {res.stderr.strip() or res.stdout.strip()}")
    actual = int(res.stdout.strip().splitlines()[-1])
    if actual != expected_count:
        raise RuntimeError(f"MSI File table count mismatch: expected {expected_count}, found {actual}")
    return actual


def verify_msi_service_tables(msi_path: Path) -> dict[str, object]:
    """Verify ServiceInstall, ServiceControl, automatic UAC elevation flags/shield, and browser launch rows."""
    ps_script = r"""
$ErrorActionPreference = 'Stop'
$wi = New-Object -ComObject WindowsInstaller.Installer
$db = $wi.OpenDatabase($env:BUILDERCOST_MSI_PATH, 0)

function Get-MsiString($rec, [int]$idx) {
    $v = $rec.GetType().InvokeMember('StringData', 'GetProperty', $null, $rec, @($idx))
    if ($null -eq $v) { return '' }
    return [string]$v
}

$si = $db.GetType().InvokeMember('SummaryInformation', 'GetProperty', $null, $db, @(0))
$wordCount = [int]$si.GetType().InvokeMember('Property', 'GetProperty', $null, $si, @(15))

$props = @{}
$vp = $db.OpenView("SELECT Property, Value FROM Property WHERE Property='ALLUSERS' OR Property='MSIUSEREALADMINDETECTION' OR Property='LAUNCH_BROWSER_ON_INSTALL' OR Property='MSIFASTINSTALL'")
$vp.Execute()
while ($null -ne ($r = $vp.Fetch())) {
    $props[(Get-MsiString $r 1)] = (Get-MsiString $r 2)
}
$vp.Close()

$launchConds = @()
$vlc = $db.OpenView("SELECT Condition FROM LaunchCondition")
$vlc.Execute()
while ($null -ne ($r = $vlc.Fetch())) {
    $launchConds += (Get-MsiString $r 1)
}
$vlc.Close()

$shieldControls = @()
$vctrl = $db.OpenView("SELECT Dialog_, Control, Attributes FROM Control WHERE Control='Install'")
$vctrl.Execute()
while ($null -ne ($r = $vctrl.Fetch())) {
    $attrs = [int](Get-MsiString $r 3)
    if (($attrs -band 8388608) -ne 0) {
        $shieldControls += ((Get-MsiString $r 1) + '.' + (Get-MsiString $r 2))
    }
}
$vctrl.Close()

$svcInstall = @()
$v1 = $db.OpenView("SELECT Name, DisplayName, ServiceType, StartType, Component_ FROM ServiceInstall")
$v1.Execute()
while ($null -ne ($r = $v1.Fetch())) {
    $svcInstall += [PSCustomObject]@{
        name = (Get-MsiString $r 1)
        display_name = (Get-MsiString $r 2)
        service_type = (Get-MsiString $r 3)
        start_type = (Get-MsiString $r 4)
        component = (Get-MsiString $r 5)
    }
}
$v1.Close()

$svcControl = @()
$v2 = $db.OpenView("SELECT Name, Event, Wait FROM ServiceControl")
$v2.Execute()
while ($null -ne ($r = $v2.Fetch())) {
    $svcControl += [PSCustomObject]@{
        name = (Get-MsiString $r 1)
        event = (Get-MsiString $r 2)
        wait = (Get-MsiString $r 3)
    }
}
$v2.Close()

$browserExec = @()
$v3 = $db.OpenView("SELECT Action, Condition, Sequence FROM InstallExecuteSequence WHERE Action='LaunchBrowserAfterInstall'")
$v3.Execute()
while ($null -ne ($r = $v3.Fetch())) {
    $browserExec += [PSCustomObject]@{
        action = (Get-MsiString $r 1)
        condition = (Get-MsiString $r 2)
        sequence = (Get-MsiString $r 3)
    }
}
$v3.Close()

$browserUi = @()
$v4 = $db.OpenView("SELECT Action, Condition, Sequence FROM InstallUISequence WHERE Action='LaunchBrowserAfterInstall'")
$v4.Execute()
while ($null -ne ($r = $v4.Fetch())) {
    $browserUi += [PSCustomObject]@{
        action = (Get-MsiString $r 1)
        condition = (Get-MsiString $r 2)
        sequence = (Get-MsiString $r 3)
    }
}
$v4.Close()

foreach ($obj in @($vp, $vlc, $vctrl, $v1, $v2, $v3, $v4, $si, $db, $wi)) {
    [System.Runtime.InteropServices.Marshal]::ReleaseComObject($obj) | Out-Null
}

@{
    word_count = $wordCount
    properties = $props
    launch_conditions = $launchConds
    uac_shield_controls = $shieldControls
    service_install = $svcInstall
    service_control = $svcControl
    browser_exec_action = $browserExec
    browser_ui_action = $browserUi
} | ConvertTo-Json -Depth 4 -Compress
"""
    res = _run_powershell(ps_script, extra_env={"BUILDERCOST_MSI_PATH": str(msi_path)})
    if res.returncode != 0:
        raise RuntimeError(f"Failed inspecting MSI service/UAC tables: {res.stderr.strip() or res.stdout.strip()}")
    data = json.loads(res.stdout.strip().splitlines()[-1])

    def _norm_objs(val: object) -> list[dict[str, object]]:
        if not val:
            return []
        if isinstance(val, dict):
            return [val]
        if isinstance(val, list):
            return [item for item in val if isinstance(item, dict)]
        return []

    def _norm_strs(val: object) -> list[str]:
        if not val:
            return []
        if isinstance(val, str):
            return [val]
        if isinstance(val, list):
            return [str(x) for x in val]
        return []

    word_count = int(data.get("word_count", 0))
    if (word_count & 8) != 0:
        raise RuntimeError(
            f"MSI SummaryInformation WordCount={word_count} has bit 0x08 (NoElevatedPrivileges) set; UAC auto-elevation disabled!"
        )

    props = data.get("properties") or {}
    if str(props.get("ALLUSERS")) != "1":
        raise RuntimeError(f"MSI missing ALLUSERS=1 property for per-machine UAC elevation: {props}")
    if str(props.get("MSIUSEREALADMINDETECTION")) != "1":
        raise RuntimeError(f"MSI missing MSIUSEREALADMINDETECTION=1 property: {props}")
    try:
        fast_install_flags = int(str(props.get("MSIFASTINSTALL", "0")).strip() or "0")
    except ValueError:
        fast_install_flags = 0
    if (fast_install_flags & 1) == 0:
        raise RuntimeError(
            f"MSI missing MSIFASTINSTALL with bit 1 (skip slow VSS System Restore point): {props}"
        )

    launch_conds = _norm_strs(data.get("launch_conditions"))
    for cond in launch_conds:
        if re.search(r"\b(Privileged|AdminUser)\b", cond, re.IGNORECASE):
            raise RuntimeError(
                f"MSI LaunchCondition '{cond}' blocks standard users BEFORE Windows UAC elevation prompt can appear!"
            )

    shield_controls = _norm_strs(data.get("uac_shield_controls"))
    if not shield_controls:
        raise RuntimeError("MSI WixUI is missing an Install button with UAC ElevationShield (0x00800000) enabled.")

    install_rows = _norm_objs(data.get("service_install"))
    control_rows = _norm_objs(data.get("service_control"))
    browser_exec_rows = _norm_objs(data.get("browser_exec_action"))
    browser_ui_rows = _norm_objs(data.get("browser_ui_action"))

    matching_install = [
        r
        for r in install_rows
        if r.get("name") == WINDOWS_SERVICE_NAME and r.get("display_name") == WINDOWS_SERVICE_DISPLAY_NAME
    ]
    if not matching_install:
        raise RuntimeError(f"MSI ServiceInstall table missing '{WINDOWS_SERVICE_NAME}': {install_rows}")
    if str(matching_install[0].get("service_type")) != "16" or str(matching_install[0].get("start_type")) != "2":
        raise RuntimeError(
            f"MSI ServiceInstall expected ownProcess (16) & auto-start (2), got: {matching_install[0]}"
        )

    matching_control = [r for r in control_rows if r.get("name") == WINDOWS_SERVICE_NAME]
    if not matching_control:
        raise RuntimeError(f"MSI ServiceControl table missing '{WINDOWS_SERVICE_NAME}': {control_rows}")

    if not browser_ui_rows or browser_ui_rows[0].get("action") != "LaunchBrowserAfterInstall":
        raise RuntimeError(f"MSI InstallUISequence missing LaunchBrowserAfterInstall action: {browser_ui_rows}")
    if not browser_exec_rows or browser_exec_rows[0].get("action") != "LaunchBrowserAfterInstall":
        raise RuntimeError(f"MSI InstallExecuteSequence missing LaunchBrowserAfterInstall action: {browser_exec_rows}")

    return {
        "service_name": WINDOWS_SERVICE_NAME,
        "display_name": WINDOWS_SERVICE_DISPLAY_NAME,
        "service_type": int(str(matching_install[0]["service_type"])),
        "start_type": int(str(matching_install[0]["start_type"])),
        "startup_type": "auto",
        "service_control_event": int(str(matching_control[0]["event"])),
        "uac_auto_elevation": True,
        "fast_install_flags": fast_install_flags,
        "summary_word_count": word_count,
        "uac_shield_controls": shield_controls,
        "auto_open_browser_on_install": True,
        "browser_ui_condition": str(browser_ui_rows[0].get("condition", "")),
        "browser_exec_condition": str(browser_exec_rows[0].get("condition", "")),
    }


def parse_wix_ice_output(returncode: int, stdout: str, stderr: str) -> tuple[int, list[str]]:
    """Fail-closed parser for `wix msi validate` output and exit status."""
    combined = "\n".join(part for part in (stdout, stderr) if part).splitlines()
    errors = [
        line
        for line in combined
        if re.search(r"(:\s*error\b|\berror\s+[A-Za-z]+\d+\b)", line, re.IGNORECASE)
    ]
    warnings = [
        line
        for line in combined
        if re.search(r"(:\s*warning\b|\bwarning\s+[A-Za-z]+\d+\b)", line, re.IGNORECASE)
    ]

    if errors:
        preview = "\n".join(errors[:25])
        raise RuntimeError(
            f"WiX ICE validation FAILED with {len(errors)} error(s) (first 25 shown):\n{preview}"
        )
    if returncode != 0:
        preview = "\n".join(combined[:25])
        raise RuntimeError(f"WiX ICE validation exited with non-zero code {returncode}:\n{preview}")
    return len(errors), warnings


def run_wix_ice_validation(wix_exe: Path, msi_path: Path) -> tuple[int, list[str]]:
    """Run `wix msi validate` and fail closed if ANY ICE error or non-zero exit code occurs."""
    res = subprocess.run(
        [str(wix_exe), "msi", "validate", str(msi_path)],
        capture_output=True,
        text=True,
        timeout=180,
    )
    return parse_wix_ice_output(res.returncode, res.stdout or "", res.stderr or "")


def build_msi(
    *,
    version: str = DEFAULT_VERSION,
    output_dir: Path,
    skip_lean_build: bool = False,
    skip_npm_install: bool = False,
    copy_artifact_dir: Optional[Path] = None,
    allow_unsigned: bool = False,
    sign_thumbprint: str = "",
    sign_pfx: str = "",
    sign_pfx_password: str = "",
    sign_subject: str = DEFAULT_SIGN_SUBJECT,
    skip_ice_validation: bool = False,
) -> tuple[Path, Path, Path]:
    wix_exe = resolve_wix_exe()
    ver_out = subprocess.run([str(wix_exe), "--version"], capture_output=True, text=True, check=True)
    print(f"[MSI] Using WiX Toolset: {wix_exe} ({ver_out.stdout.strip()})", flush=True)
    ensure_wix_ui_extension(wix_exe)

    lean_bin = ensure_prerequisites(
        skip_lean_build=skip_lean_build,
        skip_npm_install=skip_npm_install,
        repo_root=REPO_ROOT,
    )

    service_bin = REPO_ROOT / "dist" / "service-bin" / SERVICE_EXE_NAME
    print(f"[MSI] Compiling native Windows Service host ({SERVICE_EXE_NAME})...", flush=True)
    compile_service_host(output_exe=service_bin, repo_root=REPO_ROOT)

    stage_dir = REPO_ROOT / "dist" / "msi-stage"
    gen_wxs = REPO_ROOT / "dist" / "msi-gen" / "GeneratedPayload.wxs"
    output_dir.mkdir(parents=True, exist_ok=True)

    print(f"[MSI] Staging self-contained payload into {stage_dir} ...", flush=True)
    stage_payload(repo_root=REPO_ROOT, stage_dir=stage_dir, lean_bin=lean_bin, service_bin=service_bin)

    area_counts = verify_staged_payload(stage_dir, repo_root=REPO_ROOT)
    print(
        f"[MSI] Security & parity gates PASSED: {area_counts['total_files']} files verified "
        f"(root={area_counts['root']}, docs={area_counts['docs']}, backend={area_counts['backend']}, "
        f"frontend_core={area_counts['frontend_core']}, frontend_public={area_counts['frontend_public']}, "
        f"node_modules={area_counts['frontend_node_modules']}, lean_validator={area_counts['lean_validator']}).",
        flush=True,
    )

    # Resolve signing material before generating manifest so buildercost_validator.exe is signed & hashed accurately
    signtool_exe: Optional[Path] = None
    raw_thumbprint = (sign_thumbprint or os.environ.get("MSI_SIGN_THUMBPRINT", "")).strip()
    resolved_thumbprint: str = normalize_thumbprint(raw_thumbprint) if raw_thumbprint else ""
    resolved_subject: str = sign_subject
    resolved_pfx: Optional[Path] = None
    resolved_pfx_unlock: str = sign_pfx_password or os.environ.get("MSI_SIGN_PFX_PASSWORD", "")
    temp_pfx_dir: Optional[tempfile.TemporaryDirectory[str]] = None
    public_cer_path: Optional[Path] = None

    try:
        if not allow_unsigned:
            signtool_exe = resolve_signtool_exe()
            print(f"[MSI] Using SignTool: {signtool_exe}", flush=True)

            pfx_arg = (sign_pfx or os.environ.get("MSI_SIGN_PFX_PATH", "")).strip()
            pfx_b64 = os.environ.get("MSI_SIGN_PFX_BASE64", "").strip()
            if pfx_arg:
                resolved_pfx = Path(pfx_arg)
                if not resolved_pfx.is_file():
                    raise FileNotFoundError(f"Signing PFX file not found: {resolved_pfx}")
            elif pfx_b64:
                temp_pfx_dir = tempfile.TemporaryDirectory(prefix="buildercost_sign_")
                resolved_pfx = Path(temp_pfx_dir.name) / "codesign.pfx"
                resolved_pfx.write_bytes(base64.b64decode(pfx_b64))
            elif not resolved_thumbprint:
                public_cer_path = output_dir / "BuilderCostStudio-CodeSigning.cer"
                resolved_thumbprint, resolved_subject = ensure_local_codesign_cert(
                    subject=sign_subject,
                    public_cer_out=public_cer_path,
                    auto_create=True,
                )
                print(
                    f"[MSI] Code Signing cert ready: {resolved_subject} (Thumbprint={resolved_thumbprint})",
                    flush=True,
                )

            # Sign BOTH staged native executables BEFORE hashing/packing
            for exe_path, exe_desc in (
                (stage_dir / SERVICE_EXE_NAME, "BuilderCost Studio Windows Service Host"),
                (
                    stage_dir / "lean_validator" / ".lake" / "build" / "bin" / "buildercost_validator.exe",
                    "BuilderCost Studio Lean 4 Formal Validator",
                ),
            ):
                exe_tsa = sign_file_with_signtool(
                    exe_path,
                    signtool_exe=signtool_exe,
                    thumbprint=resolved_thumbprint or None,
                    pfx_path=resolved_pfx,
                    pfx_unlock=resolved_pfx_unlock or None,
                    description=exe_desc,
                )
                exe_sig_info = verify_authenticode_signature(
                    exe_path,
                    expected_thumbprint=resolved_thumbprint or None,
                )
                print(
                    f"[MSI] Signed staged executable {exe_path.name}: status={exe_sig_info['status']}, "
                    f"tsa={exe_tsa or 'none'}, thumbprint={exe_sig_info['signer_thumbprint']}",
                    flush=True,
                )

        # Explicitly enumerate every single directory & file and generate GeneratedPayload.wxs
        dir_rel_list, file_entries = generate_wix_payload_fragment(stage_dir=stage_dir, output_wxs=gen_wxs)
        total_bytes = sum(e.size for e in file_entries)
        staged_mb = total_bytes / (1024 * 1024)
        print(
            f"[MSI] Generated explicit WiX manifest ({gen_wxs.name}): "
            f"{len(file_entries)} files across {len(dir_rel_list)} subdirectories ({staged_mb:.2f} MB uncompressed).",
            flush=True,
        )

        msi_name = f"BuilderCostStudio-{version}-x64.msi"
        msi_path = output_dir / msi_name
        sha_path = Path(f"{msi_path}.sha256")
        manifest_path = output_dir / f"BuilderCostStudio-{version}-x64.manifest.json"

        cmd = [
            str(wix_exe),
            "build",
            "-arch",
            "x64",
            "-ext",
            "WixToolset.UI.wixext",
            "-d",
            f"ProductVersion={version}",
            "-b",
            f"StageDir={stage_dir}",
            "-o",
            str(msi_path),
            str(WXS_PATH),
            str(gen_wxs),
        ]
        res = subprocess.run(cmd, cwd=str(REPO_ROOT))
        if res.returncode != 0 or not msi_path.is_file():
            raise RuntimeError(f"WiX build failed with exit code {res.returncode}")

        wixpdb = msi_path.with_suffix(".wixpdb")
        if wixpdb.is_file():
            wixpdb.unlink(missing_ok=True)

        # Verify MSI File table contains the EXACT counted number of files
        msi_file_count = verify_msi_file_table_count(msi_path, len(file_entries))
        print(f"[MSI] Verified MSI File table count == {msi_file_count} (exact 1:1 match).", flush=True)

        # Verify MSI Windows Service registration + automatic UAC elevation + post-install browser launch rows
        service_table_info = verify_msi_service_tables(msi_path)
        print(
            f"[MSI] Verified Windows Service & UAC MSI tables: ServiceName={service_table_info['service_name']}, "
            f"UACAutoElevate={service_table_info['uac_auto_elevation']}, "
            f"ShieldControls={service_table_info['uac_shield_controls']}, AutoOpenBrowser=True.",
            flush=True,
        )

        # Mandatory ICE Validation gate (zero ICE errors allowed!)
        ice_errors = 0
        ice_warnings: list[str] = []
        if not skip_ice_validation:
            print("[MSI] Running WiX v5 ICE validation (`wix msi validate`)...", flush=True)
            ice_errors, ice_warnings = run_wix_ice_validation(wix_exe, msi_path)
            warn_summary: dict[str, int] = {}
            for w in ice_warnings:
                m = re.search(r"\b(ICE\d+)\b", w)
                code = m.group(1) if m else "OTHER"
                warn_summary[code] = warn_summary.get(code, 0) + 1
            print(
                f"[MSI] WiX ICE validation PASSED: 0 errors, {len(ice_warnings)} informational warning(s) ({warn_summary}).",
                flush=True,
            )

        # Authenticode-sign the MSI itself
        signing_result = SigningResult(
            signed=False,
            thumbprint="",
            subject="",
            timestamp_server="",
            status="NotSigned",
            status_message="Built with --allow-unsigned",
            public_cer_path=None,
        )
        if not allow_unsigned and signtool_exe is not None:
            print(f"[MSI] Authenticode-signing {msi_name} with SHA-256 + RFC 3161 timestamp...", flush=True)
            msi_tsa = sign_file_with_signtool(
                msi_path,
                signtool_exe=signtool_exe,
                thumbprint=resolved_thumbprint or None,
                pfx_path=resolved_pfx,
                pfx_unlock=resolved_pfx_unlock or None,
            )
            sig_info = verify_authenticode_signature(
                msi_path,
                expected_thumbprint=resolved_thumbprint or None,
            )
            if public_cer_path is None:
                public_cer_path = export_public_cer_from_signed_file(
                    msi_path, output_dir / "BuilderCostStudio-CodeSigning.cer"
                )
            signing_result = SigningResult(
                signed=True,
                thumbprint=str(sig_info["signer_thumbprint"]),
                subject=str(sig_info["signer_subject"]),
                timestamp_server=msi_tsa,
                status=str(sig_info["status"]),
                status_message=str(sig_info["status_message"]),
                public_cer_path=str(public_cer_path) if public_cer_path else None,
            )
            print(
                f"[MSI] Authenticode signature verified: type={sig_info['signature_type']}, "
                f"status={sig_info['status']}, thumbprint={sig_info['signer_thumbprint']}, "
                f"timestamper={sig_info['timestamper_subject'] or 'none'}",
                flush=True,
            )

        # Compute SHA-256 digest AFTER signing
        sha_hex = sha256_file(msi_path)
        sha_path.write_text(f"{sha_hex}  {msi_name}\n", encoding="ascii")

        # Write complete counted file manifest JSON
        manifest = {
            "product_name": "BuilderCost Studio",
            "version": version,
            "install_scope": "perMachine",
            "windows_service": service_table_info,
            "msi_filename": msi_name,
            "msi_size_bytes": msi_path.stat().st_size,
            "msi_sha256": sha_hex,
            "built_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "total_files": len(file_entries),
            "msi_file_table_rows": msi_file_count,
            "total_directories": len(dir_rel_list),
            "total_uncompressed_bytes": total_bytes,
            "area_counts": area_counts,
            "ice_validation": {
                "executed": not skip_ice_validation,
                "error_count": ice_errors,
                "warning_count": len(ice_warnings),
            },
            "signing": asdict(signing_result),
            "directories": dir_rel_list,
            "files": [asdict(e) for e in file_entries],
        }
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

        if copy_artifact_dir is not None and copy_artifact_dir.resolve() != output_dir.resolve():
            copy_artifact_dir.mkdir(parents=True, exist_ok=True)
            shutil.copy2(msi_path, copy_artifact_dir / msi_name)
            shutil.copy2(sha_path, copy_artifact_dir / sha_path.name)
            shutil.copy2(manifest_path, copy_artifact_dir / manifest_path.name)
            if public_cer_path and public_cer_path.is_file():
                shutil.copy2(public_cer_path, copy_artifact_dir / public_cer_path.name)
            print(f"[MSI] Copied MSI, SHA-256, manifest & public cert to: {copy_artifact_dir}", flush=True)

        msi_mb = msi_path.stat().st_size / (1024 * 1024)
        print("", flush=True)
        print("============================================================", flush=True)
        print(f" MSI Build Complete : {msi_path}", flush=True)
        print(f" Files Counted      : {len(file_entries)} files / {len(dir_rel_list)} dirs (MSI File table = {msi_file_count})", flush=True)
        print(f" ICE Errors         : {ice_errors}", flush=True)
        print(f" Signed             : {signing_result.signed} ({signing_result.thumbprint or 'unsigned'})", flush=True)
        print(f" Size               : {msi_mb:.2f} MB (single-file EmbedCab)", flush=True)
        print(f" SHA256             : {sha_hex}", flush=True)
        print("============================================================", flush=True)
        return msi_path, sha_path, manifest_path
    finally:
        if temp_pfx_dir is not None:
            try:
                tmp_pfx = Path(temp_pfx_dir.name) / "codesign.pfx"
                if tmp_pfx.is_file():
                    tmp_pfx.write_bytes(b"\x00" * tmp_pfx.stat().st_size)
            except OSError:
                pass
            temp_pfx_dir.cleanup()


def main() -> int:
    parser = argparse.ArgumentParser(description="Build, validate, and sign BuilderCost Studio Windows MSI installer.")
    parser.add_argument("--version", default=DEFAULT_VERSION, help=f"MSI version (default: {DEFAULT_VERSION})")
    parser.add_argument("--output-dir", default="dist/msi", help="Output directory (default: dist/msi)")
    parser.add_argument("--skip-lean-build", action="store_true", help="Fail if Lean 4 binary is missing instead of building")
    parser.add_argument("--skip-npm-install", action="store_true", help="Fail if frontend/node_modules is missing")
    parser.add_argument("--copy-artifact-dir", default="", help="Optional directory to also copy built MSI, SHA-256, manifest & .cer")
    parser.add_argument("--sign-thumbprint", default="", help="Thumbprint of Code Signing cert in Cert:\\CurrentUser\\My")
    parser.add_argument("--sign-pfx", default="", help="Path to PKCS#12 (.pfx) Code Signing certificate")
    parser.add_argument("--sign-pfx-password", default="", help="Password for --sign-pfx (or use MSI_SIGN_PFX_PASSWORD env var)")
    parser.add_argument("--sign-subject", default=DEFAULT_SIGN_SUBJECT, help="Subject DN for auto-created local Code Signing cert")
    parser.add_argument("--allow-unsigned", action="store_true", help="Skip Authenticode signing (NOT recommended)")
    parser.add_argument("--skip-ice-validation", action="store_true", help="Skip `wix msi validate` ICE check")
    args = parser.parse_args()

    out_dir = Path(args.output_dir)
    if not out_dir.is_absolute():
        out_dir = REPO_ROOT / out_dir
    artifact_dir = Path(args.copy_artifact_dir) if args.copy_artifact_dir.strip() else None

    build_msi(
        version=args.version,
        output_dir=out_dir,
        skip_lean_build=args.skip_lean_build,
        skip_npm_install=args.skip_npm_install,
        copy_artifact_dir=artifact_dir,
        allow_unsigned=args.allow_unsigned,
        sign_thumbprint=args.sign_thumbprint,
        sign_pfx=args.sign_pfx,
        sign_pfx_password=args.sign_pfx_password,
        sign_subject=args.sign_subject,
        skip_ice_validation=args.skip_ice_validation,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
