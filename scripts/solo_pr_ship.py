#!/usr/bin/env python3
"""Solo-developer PR shipper for oyesanyf/BuilderCost.

Adapted from AgentOctopus/scripts/solo_pr_ship.ps1 and ModelFusion PR shippers
into pure cross-platform Python (zero PowerShell execution-policy friction,
zero `gh` CLI dependency).

Workflow:
  1. Verifies fail-closed repository boundary (oyesanyf/BuilderCost)
  2. Creates pr/solo-YYYYMMDD-HHMMSS from current uncommitted/ahead changes
  3. Pushes branch and opens a Pull Request against main
  4. Waits for Security Invariant Auto-Review Bot & RAPTOR CI check-runs
  5. Squash-merges into protected main, deletes feature branch, syncs local main
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Optional

REPO_ROOT = Path(__file__).resolve().parents[1]
EXPECTED_REPO = "oyesanyf/BuilderCost"
USER_AGENT = "BuilderCost-Solo-PR-Ship/1.0"


def run_git(*args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    env = os.environ.copy()
    env["BUILDERCOST_SKIP_POST_COMMIT_HOOK"] = "1"
    return subprocess.run(
        ["git", *args],
        cwd=str(REPO_ROOT),
        env=env,
        text=True,
        encoding="utf-8",
        capture_output=True,
        check=check,
    )


def get_github_token() -> str:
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


def gh_api(token: str, method: str, path: str, data: Optional[dict[str, Any]] = None) -> tuple[int, Any]:
    url = f"https://api.github.com/repos/{EXPECTED_REPO}{path}"
    body = json.dumps(data).encode("utf-8") if data is not None else None
    headers = {
        "Authorization": f"Bearer {token}",
        "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28",
        "User-Agent": USER_AGENT,
    }
    if body is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=body, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            raw = resp.read().decode("utf-8", errors="replace").strip()
            return resp.status, (json.loads(raw) if raw else {})
    except urllib.error.HTTPError as exc:
        raw = exc.read().decode("utf-8", errors="replace").strip()
        try:
            return exc.code, json.loads(raw)
        except Exception:
            return exc.code, {"message": raw}


def main() -> int:
    parser = argparse.ArgumentParser(description="Ship changes via solo-developer reviewed PR to protected main.")
    parser.add_argument("--title", default="chore: verified BuilderCost Studio update", help="Commit & PR title")
    parser.add_argument("--body", default="Automated Solo-Developer PR verified by BuilderCost Invariant Bot, RAPTOR Security Scans, and Lean 4 formal proofs.", help="PR body")
    parser.add_argument("--wait-timeout", type=int, default=900, help="Seconds to wait for CI checks (default: 900)")
    parser.add_argument("--no-merge", action="store_true", help="Open PR and wait for checks without auto-merging")
    args = parser.parse_args()

    origin = run_git("remote", "get-url", "origin").stdout.strip()
    if not origin.rstrip("/").removesuffix(".git").lower().endswith(f"github.com/{EXPECTED_REPO.lower()}"):
        raise RuntimeError(f"Repository boundary mismatch: origin='{origin}' != '{EXPECTED_REPO}'")

    token = get_github_token()
    run_git("fetch", "origin", "main", "--quiet")

    status = run_git("status", "--porcelain").stdout.strip()
    head_sha = run_git("rev-parse", "HEAD").stdout.strip()
    origin_main_sha = run_git("rev-parse", "origin/main").stdout.strip()
    branch_name = f"pr/solo-{datetime.datetime.now().strftime('%Y%m%d-%H%M%S')}"

    if status:
        print(f"[1/5] Staging working tree changes onto {branch_name}...")
        run_git("checkout", "-b", branch_name)
        run_git("add", "-A")
        run_git("commit", "-m", args.title)
    elif head_sha != origin_main_sha:
        print(f"[1/5] Moving local commits ahead of origin/main onto {branch_name}...")
        run_git("branch", branch_name, "HEAD")
        run_git("reset", "--hard", "origin/main")
        run_git("checkout", branch_name)
    else:
        print("Working tree is clean and HEAD matches origin/main. Nothing to ship.")
        return 0

    print(f"[2/5] Pushing {branch_name} to origin...")
    run_git("push", "-u", "origin", branch_name)

    print(f"[3/5] Opening Pull Request {branch_name} -> main...")
    code, pr = gh_api(token, "POST", "/pulls", {
        "title": args.title,
        "body": args.body,
        "head": branch_name,
        "base": "main",
    })
    if code not in (200, 201):
        raise RuntimeError(f"Failed to create PR: HTTP {code} {pr}")

    pr_num = pr["number"]
    pr_url = pr["html_url"]
    pr_sha = pr["head"]["sha"]
    print(f"      Opened PR #{pr_num}: {pr_url}")

    REQUIRED_CHECKS = {
        "RAPTOR Security Scan (Semgrep, Bandit, Gitleaks, SCA)",
        "CodeQL SAST (python)",
        "CodeQL SAST (javascript-typescript)",
        "Lean 4 Formal Verification & Backend Security Tests",
        "Security Invariant Gate & Solo-Dev Review",
    }

    print("[4/5] Waiting for Invariant Review Bot and all required RAPTOR / CodeQL / Lean 4 check-runs...")
    deadline = time.monotonic() + args.wait_timeout
    attempt = 0
    required_ready_since: Optional[float] = None
    while time.monotonic() < deadline:
        attempt += 1
        time.sleep(10)
        _, checks = gh_api(token, "GET", f"/commits/{pr_sha}/check-runs?per_page=100")
        runs = checks.get("check_runs", []) if isinstance(checks, dict) else []
        failed = [r for r in runs if r.get("conclusion") in ("failure", "cancelled", "timed_out", "action_required")]
        if failed:
            raise RuntimeError(f"CI check failed on PR #{pr_num}: {[(r.get('name'), r.get('conclusion')) for r in failed]}")
        pending = [r for r in runs if r.get("status") != "completed"]
        in_progress = [r for r in pending if r.get("status") == "in_progress"]
        passed_names = {
            r.get("name")
            for r in runs
            if r.get("status") == "completed" and r.get("conclusion") in ("success", "neutral", "skipped")
        }
        missing_required = sorted(REQUIRED_CHECKS - passed_names)
        if not missing_required:
            if not pending:
                print(f"      All {len(runs)} check-run(s) including all required security/Lean4 gates passed cleanly!")
                break
            if required_ready_since is None:
                required_ready_since = time.monotonic()
            # GitHub's synthetic SARIF aggregation check-runs (e.g. 'CodeQL', 'Semgrep OSS')
            # can remain 'queued' even after every workflow job succeeds and the PR is mergeable.
            if not in_progress and (time.monotonic() - required_ready_since) >= 20.0:
                _, pr_info = gh_api(token, "GET", f"/pulls/{pr_num}")
                if isinstance(pr_info, dict) and pr_info.get("mergeable_state") in ("clean", "unstable"):
                    queued_names = [r.get("name") for r in pending]
                    print(
                        f"      All {len(REQUIRED_CHECKS)} required gates passed and PR is mergeable "
                        f"({pr_info.get('mergeable_state')}; skipping lingering queued check-runs: {queued_names})!"
                    )
                    break
        print(
            f"      Waiting ({attempt}): total={len(runs)}, pending={len(pending)}, "
            f"awaiting_required={len(missing_required)}...",
            flush=True,
        )
    else:
        raise TimeoutError(f"Timed out waiting for CI checks on PR #{pr_num}: {pr_url}")

    if args.no_merge:
        print(f"[5/5] --no-merge set; PR #{pr_num} is ready to merge: {pr_url}")
        return 0

    print(f"[5/5] Squash-merging PR #{pr_num} into main...")
    m_code, m_res = gh_api(token, "PUT", f"/pulls/{pr_num}/merge", {
        "commit_title": f"{args.title} (#{pr_num})",
        "merge_method": "squash",
    })
    if m_code not in (200, 201):
        raise RuntimeError(f"Failed to merge PR #{pr_num}: HTTP {m_code} {m_res}")

    run_git("push", "origin", "--delete", branch_name, check=False)
    run_git("fetch", "origin", "main", "--quiet")
    run_git("checkout", "main")
    run_git("reset", "--hard", "origin/main")
    run_git("branch", "-D", branch_name, check=False)
    print(f"[SUCCESS] PR #{pr_num} squash-merged into protected main and local branch synced!")
    return 0


if __name__ == "__main__":
    sys.exit(main())
