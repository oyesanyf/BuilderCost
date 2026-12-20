#!/usr/bin/env python3
"""Build self-contained Windows MSI installer (BuilderCostStudio-<version>-x64.msi) via WiX v5."""

from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Iterable

REPO_ROOT = Path(__file__).resolve().parents[1]
INSTALLER_DIR = Path(__file__).resolve().parent
WXS_PATH = INSTALLER_DIR / "Product.wxs"
LAUNCH_CMD = INSTALLER_DIR / "Launch-BuilderCost.cmd"
LEAN_BIN = REPO_ROOT / "lean_validator" / ".lake" / "build" / "bin" / "buildercost_validator.exe"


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


def copy_tree_clean(
    src: Path,
    dst: Path,
    *,
    exclude_dirs: Iterable[str] = ("__pycache__", ".pytest_cache", ".venv", ".git", ".lake", "data"),
    exclude_suffixes: Iterable[str] = (".pyc", ".pyo", ".db", ".db-wal", ".db-shm", ".log"),
    exclude_names: Iterable[str] = (".env",),
) -> int:
    if not src.is_dir():
        raise FileNotFoundError(f"Required source directory missing: {src}")
    excl_dirs = set(exclude_dirs)
    excl_sufs = tuple(exclude_suffixes)
    excl_names = set(exclude_names)
    copied = 0
    for root, dirs, files in os.walk(src):
        dirs[:] = [d for d in dirs if d not in excl_dirs]
        rel_root = Path(root).relative_to(src)
        target_dir = dst / rel_root
        target_dir.mkdir(parents=True, exist_ok=True)
        for fname in files:
            if fname in excl_names or fname.endswith(excl_sufs):
                continue
            shutil.copy2(Path(root) / fname, target_dir / fname)
            copied += 1
    return copied


def ensure_prerequisites(skip_lean_build: bool, skip_npm_install: bool) -> None:
    if not LEAN_BIN.is_file():
        if skip_lean_build:
            raise FileNotFoundError(f"Lean 4 validator binary missing at {LEAN_BIN}")
        env = os.environ.copy()
        elan_bin = Path.home() / ".elan" / "bin"
        if elan_bin.is_dir():
            env["PATH"] = f"{elan_bin}{os.pathsep}{env.get('PATH', '')}"
        print("[MSI] Compiling Lean 4 validator binary via lake build...", flush=True)
        res = subprocess.run(["lake", "build"], cwd=str(REPO_ROOT / "lean_validator"), env=env)
        if res.returncode != 0 or not LEAN_BIN.is_file():
            raise RuntimeError(f"lake build failed (exit {res.returncode})")

    express_dir = REPO_ROOT / "frontend" / "node_modules" / "express"
    if not express_dir.is_dir():
        if skip_npm_install:
            raise FileNotFoundError(f"frontend/node_modules missing at {express_dir}")
        npm_exe = shutil.which("npm.cmd") or shutil.which("npm")
        if not npm_exe:
            raise RuntimeError("npm executable not found on PATH")
        print("[MSI] Installing production frontend dependencies...", flush=True)
        res = subprocess.run(
            [npm_exe, "ci", "--omit=dev", "--ignore-scripts"],
            cwd=str(REPO_ROOT / "frontend"),
        )
        if res.returncode != 0:
            raise RuntimeError(f"npm ci failed (exit {res.returncode})")


def build_msi(
    *,
    version: str,
    output_dir: Path,
    skip_lean_build: bool = False,
    skip_npm_install: bool = False,
    copy_artifact_dir: Path | None = None,
) -> tuple[Path, Path]:
    wix_exe = resolve_wix_exe()
    ver_out = subprocess.run([str(wix_exe), "--version"], capture_output=True, text=True, check=True)
    print(f"[MSI] Using WiX Toolset: {wix_exe} ({ver_out.stdout.strip()})", flush=True)

    ensure_prerequisites(skip_lean_build=skip_lean_build, skip_npm_install=skip_npm_install)

    stage_dir = REPO_ROOT / "dist" / "msi-stage"
    if stage_dir.exists():
        shutil.rmtree(stage_dir)
    stage_dir.mkdir(parents=True, exist_ok=True)
    output_dir.mkdir(parents=True, exist_ok=True)

    print(f"[MSI] Staging self-contained payload into {stage_dir} ...", flush=True)
    for top in ("start.py", "start.ps1", "README.md", "SECURITY.md"):
        shutil.copy2(REPO_ROOT / top, stage_dir / top)
    shutil.copy2(LAUNCH_CMD, stage_dir / "Launch-BuilderCost.cmd")

    # Extensive docs
    copy_tree_clean(REPO_ROOT / "docs", stage_dir / "docs")

    # Backend source + requirements + .env.example
    (stage_dir / "backend").mkdir(parents=True, exist_ok=True)
    for bf in ("requirements.txt", ".env.example"):
        src_bf = REPO_ROOT / "backend" / bf
        if src_bf.is_file():
            shutil.copy2(src_bf, stage_dir / "backend" / bf)
    copy_tree_clean(REPO_ROOT / "backend" / "app", stage_dir / "backend" / "app")

    # Frontend UI + production node_modules
    (stage_dir / "frontend").mkdir(parents=True, exist_ok=True)
    for ff in ("server.js", "package.json", "package-lock.json"):
        src_ff = REPO_ROOT / "frontend" / ff
        if src_ff.is_file():
            shutil.copy2(src_ff, stage_dir / "frontend" / ff)
    copy_tree_clean(REPO_ROOT / "frontend" / "public", stage_dir / "frontend" / "public")
    copy_tree_clean(
        REPO_ROOT / "frontend" / "node_modules",
        stage_dir / "frontend" / "node_modules",
        exclude_dirs=(".bin", ".cache", "__pycache__"),
        exclude_suffixes=(".map", ".ts"),
    )

    # Lean 4 proof source + standalone Windows validator binary
    lean_stage_bin = stage_dir / "lean_validator" / ".lake" / "build" / "bin"
    lean_stage_bin.mkdir(parents=True, exist_ok=True)
    for lf in ("lean-toolchain", "lakefile.toml", "lake-manifest.json", "Main.lean"):
        src_lf = REPO_ROOT / "lean_validator" / lf
        if src_lf.is_file():
            shutil.copy2(src_lf, stage_dir / "lean_validator" / lf)
    copy_tree_clean(REPO_ROOT / "lean_validator" / "BuilderCost", stage_dir / "lean_validator" / "BuilderCost")
    shutil.copy2(LEAN_BIN, lean_stage_bin / "buildercost_validator.exe")

    # Security sanity gate: zero secrets, .env, or runtime .db files inside MSI
    forbidden = [
        p
        for p in stage_dir.rglob("*")
        if p.is_file() and (p.name == ".env" or p.name.endswith((".db", ".db-wal", ".db-shm")))
    ]
    if forbidden:
        raise RuntimeError(f"Refusing to package forbidden runtime/secret files: {forbidden}")

    staged_files = [p for p in stage_dir.rglob("*") if p.is_file()]
    staged_mb = sum(p.stat().st_size for p in staged_files) / (1024 * 1024)
    print(f"[MSI] Staged {len(staged_files)} files ({staged_mb:.2f} MB uncompressed). Running wix build...", flush=True)

    msi_name = f"BuilderCostStudio-{version}-x64.msi"
    msi_path = output_dir / msi_name
    sha_path = Path(f"{msi_path}.sha256")

    cmd = [
        str(wix_exe),
        "build",
        "-arch",
        "x64",
        "-d",
        f"ProductVersion={version}",
        "-b",
        f"StageDir={stage_dir}",
        "-o",
        str(msi_path),
        str(WXS_PATH),
    ]
    res = subprocess.run(cmd, cwd=str(REPO_ROOT))
    if res.returncode != 0 or not msi_path.is_file():
        raise RuntimeError(f"WiX build failed with exit code {res.returncode}")

    wixpdb = msi_path.with_suffix(".wixpdb")
    if wixpdb.is_file():
        wixpdb.unlink(missing_ok=True)

    # SHA-256 digest
    digest = hashlib.sha256()
    with msi_path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    sha_hex = digest.hexdigest()
    sha_path.write_text(f"{sha_hex}  {msi_name}\n", encoding="ascii")

    if copy_artifact_dir is not None:
        copy_artifact_dir.mkdir(parents=True, exist_ok=True)
        shutil.copy2(msi_path, copy_artifact_dir / msi_name)
        shutil.copy2(sha_path, copy_artifact_dir / sha_path.name)
        print(f"[MSI] Copied MSI + SHA-256 to artifact directory: {copy_artifact_dir}", flush=True)

    msi_mb = msi_path.stat().st_size / (1024 * 1024)
    print("", flush=True)
    print("============================================================", flush=True)
    print(f" MSI Build Complete: {msi_path}", flush=True)
    print(f" Size   : {msi_mb:.2f} MB (single-file EmbedCab)", flush=True)
    print(f" SHA256 : {sha_hex}", flush=True)
    print("============================================================", flush=True)
    return msi_path, sha_path


def main() -> int:
    parser = argparse.ArgumentParser(description="Build BuilderCost Studio Windows MSI installer.")
    parser.add_argument("--version", default="1.0.0", help="MSI version (default: 1.0.0)")
    parser.add_argument("--output-dir", default="dist/msi", help="Output directory (default: dist/msi)")
    parser.add_argument("--skip-lean-build", action="store_true", help="Fail if Lean 4 binary is missing instead of building")
    parser.add_argument("--skip-npm-install", action="store_true", help="Fail if frontend/node_modules is missing")
    parser.add_argument("--copy-artifact-dir", default="", help="Optional directory to also copy the built MSI + SHA-256")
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
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
