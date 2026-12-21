#!/usr/bin/env python3
"""Publish BuilderCostStudio Windows MSI & SHA-256 checksum to GitHub Releases.

Adapted from ModelFusion/IDE/upload_release_asset.py using Git Credential
Manager + GitHub REST API (Python stdlib only, zero `gh` CLI needed).

Usage:
    python scripts/upload_msi_release.py
    python scripts/upload_msi_release.py --version 1.1.0 --tag v1.1.0
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any, Optional

REPO_ROOT = Path(__file__).resolve().parents[1]
REPO = "oyesanyf/BuilderCost"
API_URL = f"https://api.github.com/repos/{REPO}"
UPLOADS_URL = f"https://uploads.github.com/repos/{REPO}"
USER_AGENT = "BuilderCost-Release-Pipeline/1.0"


def get_token() -> str:
    token = (os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN") or "").strip()
    if token:
        return token
    proc = subprocess.run(
        ["git", "credential", "fill"],
        input="protocol=https\nhost=github.com\n\n",
        text=True,
        encoding="utf-8",
        capture_output=True,
        check=True,
    )
    for line in proc.stdout.splitlines():
        if line.startswith("password="):
            pw = line.split("=", 1)[1].strip()
            if pw:
                return pw
    raise RuntimeError("Missing GitHub token from GH_TOKEN/GITHUB_TOKEN or git credential fill.")


def api_request(
    url: str,
    *,
    method: str = "GET",
    data: Optional[Any] = None,
    headers: Optional[dict[str, str]] = None,
    token: str,
) -> tuple[int, Any]:
    req_headers = {
        "User-Agent": USER_AGENT,
        "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28",
        "Authorization": f"Bearer {token}",
    }
    if headers:
        req_headers.update(headers)
    body = None
    if data is not None:
        if isinstance(data, (dict, list)):
            body = json.dumps(data).encode("utf-8")
            req_headers["Content-Type"] = "application/json"
        elif isinstance(data, bytes):
            body = data
        else:
            body = str(data).encode("utf-8")
    req = urllib.request.Request(url, data=body, headers=req_headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=300) as resp:
            raw = resp.read().decode("utf-8", errors="replace").strip()
            return resp.status, (json.loads(raw) if raw else {})
    except urllib.error.HTTPError as exc:
        raw = exc.read().decode("utf-8", errors="replace").strip()
        try:
            return exc.code, json.loads(raw)
        except Exception:
            return exc.code, {"message": raw}


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description="Upload BuilderCost Studio MSI installer to GitHub Releases.")
    parser.add_argument("--version", default="1.2.2", help="Package version (default: 1.2.2)")
    parser.add_argument("--tag", default="", help="GitHub release tag (default: v<version>)")
    parser.add_argument("--msi-dir", default="dist/msi", help="Directory containing built MSI & .sha256")
    args = parser.parse_args()

    tag = args.tag.strip() or f"v{args.version}"
    msi_dir = Path(args.msi_dir)
    if not msi_dir.is_absolute():
        msi_dir = REPO_ROOT / msi_dir

    msi_name = f"BuilderCostStudio-{args.version}-x64.msi"
    msi_path = msi_dir / msi_name
    sha_path = msi_dir / f"{msi_name}.sha256"
    manifest_path = msi_dir / f"BuilderCostStudio-{args.version}-x64.manifest.json"
    cer_path = msi_dir / "BuilderCostStudio-CodeSigning.cer"

    if not msi_path.is_file():
        raise FileNotFoundError(f"MSI installer not found at {msi_path}. Run installer/build_msi.py first.")
    if not sha_path.is_file():
        digest = sha256_file(msi_path)
        sha_path.write_text(f"{digest}  {msi_name}\n", encoding="ascii")

    msi_sha = sha256_file(msi_path)
    msi_mb = msi_path.stat().st_size / (1024 * 1024)
    token = get_token()

    body = (
        f"# BuilderCost Studio {tag} — Signed Windows Service Installer\n\n"
        "AI & Lean 4 formally verified residential construction cost estimator packaged as a native **Windows Service** "
        "(`BuilderCostStudio` / display name `BuilderCost Studio`, Automatic startup) that automatically launches the Web UI "
        "in your default browser on interactive installation and connects instantly from the Desktop / Start Menu shortcuts.\n\n"
        "Includes SQLite WAL persistence (`C:\\ProgramData\\BuilderCostStudio\\data`), 13 free & paid pricing/search APIs "
        "(strictly blank by default), Developer Price Review, 9-sheet Excel report with dedicated itemized `LOW Estimate`, "
        "`MEDIUM Estimate`, and `HIGH Estimate` tabs (live penny-for-penny formulas & all calculation inputs), global current-year "
        "benchmarks, architectural room coding (`RM-101`..), poor-image auto-enhancement, Continuous RL, dynamic port "
        "assignment, and Page Theme Settings.\n\n"
        "## Windows Service Details\n"
        "- **Service Name (`services.msc`):** `BuilderCostStudio` (`DisplayName`: `BuilderCost Studio`)\n"
        "- **Install Path:** `C:\\Program Files\\BuilderCost Studio`\n"
        "- **Persistent Data, Logs & Venv:** `C:\\ProgramData\\BuilderCostStudio` (`logs\\service.log`, `data\\buildercost.db`, `runtime.json`)\n"
        "- **Auto-Open Browser:** Automatically opens the live Web UI in your browser after interactive install and on every Desktop/Start Menu shortcut click.\n\n"
        "## Release Assets\n"
        f"- **`{msi_name}`** ({msi_mb:.2f} MB, Authenticode-signed single-file `EmbedCab` WiX v5 MSI with 0 ICE errors — "
        "bundles signed native `BuilderCostService.exe`, Python FastAPI backend, Node.js Express 5 Web UI + `node_modules`, "
        "pre-compiled signed Lean 4 `buildercost_validator.exe`, auto-provisioning launchers, custom icons, Start Menu & Desktop shortcuts, and complete offline docs)\n"
        f"- **`{msi_name}.sha256`** (`{msi_sha}`)\n"
    )
    if manifest_path.is_file():
        body += f"- **`{manifest_path.name}`** (Complete per-file SHA-256 manifest, WiX IDs, ICE validation & signing metadata)\n"
    if cer_path.is_file():
        body += f"- **`{cer_path.name}`** (Public X.509 Code Signing certificate for publisher verification)\n"

    code, rel = api_request(f"{API_URL}/releases/tags/{urllib.parse.quote(tag)}", token=token)
    if code == 200:
        rel_id = rel["id"]
        print(f"[INFO] Updating existing release {tag} (ID={rel_id})...")
        api_request(
            f"{API_URL}/releases/{rel_id}",
            method="PATCH",
            data={"name": f"BuilderCost Studio {tag}", "body": body, "draft": False, "prerelease": False, "make_latest": "true"},
            token=token,
        )
    elif code == 404:
        print(f"[INFO] Creating GitHub Release {tag}...")
        c_code, rel = api_request(
            f"{API_URL}/releases",
            method="POST",
            data={
                "tag_name": tag,
                "target_commitish": "main",
                "name": f"BuilderCost Studio {tag}",
                "body": body,
                "draft": False,
                "prerelease": False,
                "make_latest": "true",
            },
            token=token,
        )
        if c_code not in (200, 201):
            raise RuntimeError(f"Failed creating release {tag}: HTTP {c_code} {rel}")
        rel_id = rel["id"]
    else:
        raise RuntimeError(f"Failed inspecting release {tag}: HTTP {code} {rel}")

    # Refresh existing assets list
    _, rel_detail = api_request(f"{API_URL}/releases/{rel_id}", token=token)
    existing_assets = {a["name"]: a for a in rel_detail.get("assets", [])}

    upload_items: list[tuple[Path, str]] = [
        (msi_path, "application/x-msi"),
        (sha_path, "text/plain"),
    ]
    if manifest_path.is_file():
        upload_items.append((manifest_path, "application/json"))
    if cer_path.is_file():
        upload_items.append((cer_path, "application/pkix-cert"))

    for local_file, content_type in upload_items:
        name = local_file.name
        size = local_file.stat().st_size
        if name in existing_assets:
            old = existing_assets[name]
            print(f"[INFO] Removing previous asset {name} (ID={old['id']})...")
            api_request(f"{API_URL}/releases/assets/{old['id']}", method="DELETE", token=token)
        print(f"[INFO] Uploading {name} ({size / (1024 * 1024):.2f} MB)...")
        upload_url = f"{UPLOADS_URL}/releases/{rel_id}/assets?name={urllib.parse.quote(name)}"
        u_code, u_res = api_request(
            upload_url,
            method="POST",
            data=local_file.read_bytes(),
            headers={"Content-Type": content_type, "Content-Length": str(size)},
            token=token,
        )
        if u_code not in (200, 201):
            raise RuntimeError(f"Failed uploading {name}: HTTP {u_code} {u_res}")
        print(f"[OK] Uploaded {name}: {u_res.get('browser_download_url')}")

    print(f"\n[SUCCESS] Release {tag} published at https://github.com/{REPO}/releases/tag/{tag}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
