#!/usr/bin/env python3
"""Configure solo-developer branch protection, rulesets, Actions permissions,
and security features on GitHub (oyesanyf/BuilderCost).

Adapted from the Git Credential Manager + GitHub REST API pattern used across
oyesanyf's repositories (AgentOctopus, ModelFusion, arxiv-to-code) — requires
only Python stdlib (no `gh` CLI needed).

Usage:
    python scripts/setup_solo_branch_protection.py
    python scripts/setup_solo_branch_protection.py --repo oyesanyf/BuilderCost --branch main
    python scripts/setup_solo_branch_protection.py --verify-only
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Optional

REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_REPO = "oyesanyf/BuilderCost"
DEFAULT_BRANCH = "main"
RULESET_JSON_PATH = REPO_ROOT / ".github" / "rulesets" / "main-solo-dev.json"
USER_AGENT = "BuilderCost-Solo-Governance/1.0"


def get_github_token() -> str:
    """Resolve GitHub token from env or Git Credential Manager (never prints token)."""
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
    raise RuntimeError(
        "Unable to obtain GitHub token from GH_TOKEN/GITHUB_TOKEN or 'git credential fill'."
    )


def verify_repo_boundary(expected_repo: str) -> None:
    """Fail-closed repository boundary check matching AgentOctopus / RFCHunt protocol."""
    origin = subprocess.run(
        ["git", "remote", "get-url", "origin"],
        cwd=str(REPO_ROOT),
        text=True,
        capture_output=True,
        check=True,
    ).stdout.strip()
    normalized = origin.rstrip("/").removesuffix(".git").lower()
    expected_suffix = f"github.com/{expected_repo.lower()}"
    if not normalized.endswith(expected_suffix):
        raise RuntimeError(
            f"FAIL-CLOSED REPOSITORY BOUNDARY VIOLATION: origin '{origin}' does not match '{expected_repo}'."
        )


def gh_api(
    token: str,
    method: str,
    path: str,
    data: Optional[dict[str, Any]] = None,
) -> tuple[int, Any]:
    url = f"https://api.github.com{path}"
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
            parsed = json.loads(raw) if raw else {}
        except Exception:
            parsed = {"message": raw}
        return exc.code, parsed


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Configure solo-developer branch protection and security settings on GitHub."
    )
    parser.add_argument("--repo", default=DEFAULT_REPO, help=f"GitHub owner/repo (default: {DEFAULT_REPO})")
    parser.add_argument("--branch", default=DEFAULT_BRANCH, help=f"Protected branch (default: {DEFAULT_BRANCH})")
    parser.add_argument("--verify-only", action="store_true", help="Inspect current remote protection without modifying it.")
    args = parser.parse_args()

    verify_repo_boundary(args.repo)
    token = get_github_token()
    owner = args.repo.split("/", 1)[0]

    print(f"============================================================")
    print(f" BuilderCost Solo-Developer GitHub Governance Setup")
    print(f" Repository : {args.repo}")
    print(f" Branch     : {args.branch}")
    print(f" Sole Owner : @{owner}")
    print(f"============================================================")

    # 1. Inspect repo metadata & collaborators
    code, repo_info = gh_api(token, "GET", f"/repos/{args.repo}")
    if code != 200:
        raise RuntimeError(f"Failed to read repository {args.repo}: HTTP {code} {repo_info}")
    visibility = "private" if repo_info.get("private") else "public"
    print(f"[1/6] Verified repository access ({visibility}, default_branch={repo_info.get('default_branch')}).")

    c_code, collabs = gh_api(token, "GET", f"/repos/{args.repo}/collaborators")
    if c_code == 200 and isinstance(collabs, list):
        logins = [c.get("login") for c in collabs]
        outside = [u for u in logins if u and u.lower() != owner.lower()]
        print(f"[2/6] Collaborators audit: {logins}")
        if outside:
            print(f"      [WARN] Additional collaborators detected besides @{owner}: {outside}")
        else:
            print(f"      [OK] Solo-developer access confirmed — ONLY @{owner} has push/admin access.")
    else:
        print(f"[2/6] Collaborators check returned HTTP {c_code}: {collabs.get('message', '')}")

    if args.verify_only:
        r_code, rulesets = gh_api(token, "GET", f"/repos/{args.repo}/rulesets")
        p_code, prot = gh_api(token, "GET", f"/repos/{args.repo}/branches/{args.branch}/protection")
        print(f"[VERIFY] Rulesets HTTP {r_code}: {[r.get('name') for r in rulesets] if isinstance(rulesets, list) else rulesets}")
        print(f"[VERIFY] Classic Branch Protection HTTP {p_code}: enabled={p_code == 200}")
        return 0

    # 2. Configure GitHub Actions workflow permissions (allow solo auto-review bot to approve PRs)
    wf_code, wf_res = gh_api(
        token,
        "PUT",
        f"/repos/{args.repo}/actions/permissions/workflow",
        {
            "default_workflow_permissions": "read",
            "can_approve_pull_request_reviews": True,
        },
    )
    if wf_code in (200, 204):
        print("[3/6] [OK] GitHub Actions workflow permissions set (default=read, can_approve_pull_request_reviews=true).")
    else:
        print(f"[3/6] [WARN] Actions workflow permissions returned HTTP {wf_code}: {wf_res.get('message', wf_res)}")

    # 3. Enable Dependabot vulnerability alerts & automated security fixes
    va_code, va_res = gh_api(token, "PUT", f"/repos/{args.repo}/vulnerability-alerts")
    af_code, af_res = gh_api(token, "PUT", f"/repos/{args.repo}/automated-security-fixes")
    print(
        f"[4/6] Security alerts: vulnerability-alerts=HTTP {va_code}, "
        f"automated-security-fixes=HTTP {af_code}"
    )

    # 4. Apply Repository Ruleset from .github/rulesets/main-solo-dev.json (preferred modern API)
    if not RULESET_JSON_PATH.is_file():
        raise FileNotFoundError(f"Ruleset manifest missing: {RULESET_JSON_PATH}")
    ruleset_payload = json.loads(RULESET_JSON_PATH.read_text(encoding="utf-8"))
    ruleset_name = ruleset_payload.get("name", "Solo Developer Main Branch Protection")

    # Ensure ref targets requested branch
    ruleset_payload["conditions"] = {
        "ref_name": {
            "include": [f"refs/heads/{args.branch}"],
            "exclude": [],
        }
    }

    existing_id = None
    list_code, existing_rulesets = gh_api(token, "GET", f"/repos/{args.repo}/rulesets")
    if list_code == 200 and isinstance(existing_rulesets, list):
        for rs in existing_rulesets:
            if rs.get("name") == ruleset_name:
                existing_id = rs.get("id")
                break

    ruleset_applied = False
    if existing_id is not None:
        rs_code, rs_res = gh_api(token, "PUT", f"/repos/{args.repo}/rulesets/{existing_id}", ruleset_payload)
    else:
        rs_code, rs_res = gh_api(token, "POST", f"/repos/{args.repo}/rulesets", ruleset_payload)

    if rs_code in (200, 201):
        ruleset_applied = True
        print(
            f"[5/6] [OK] GitHub Repository Ruleset active: '{rs_res.get('name')}' "
            f"(ID={rs_res.get('id')}, enforcement={rs_res.get('enforcement')})."
        )
    else:
        print(f"[5/6] [WARN] Ruleset API returned HTTP {rs_code}: {rs_res.get('message', rs_res)}")

    # 5. Also configure classic branch protection on main (solo-dev safe: blocks force-push/deletion,
    #    requires RAPTOR + Lean 4 checks, allows sole admin @oyesanyf via enforce_admins=False or PR bot)
    required_contexts = [
        "RAPTOR Security Scan (Semgrep, Bandit, Gitleaks, SCA)",
        "CodeQL SAST (python)",
        "CodeQL SAST (javascript-typescript)",
        "Lean 4 Formal Verification & Backend Security Tests",
    ]
    classic_payload = {
        "required_status_checks": {
            "strict": True,
            "contexts": required_contexts,
        },
        "enforce_admins": False,
        "required_pull_request_reviews": {
            "dismiss_stale_reviews": True,
            "require_code_owner_reviews": False,
            "required_approving_review_count": 0,
        },
        "restrictions": None,
        "required_linear_history": True,
        "allow_force_pushes": False,
        "allow_deletions": False,
        "required_conversation_resolution": True,
    }
    bp_code, bp_res = gh_api(
        token,
        "PUT",
        f"/repos/{args.repo}/branches/{args.branch}/protection",
        classic_payload,
    )
    if bp_code in (200, 201):
        print(
            f"[6/6] [OK] Classic Branch Protection active on '{args.branch}' "
            f"(force_push=false, deletions=false, linear_history=true, required_checks={len(required_contexts)})."
        )
    else:
        print(f"[6/6] [WARN] Classic Branch Protection API returned HTTP {bp_code}: {bp_res.get('message', bp_res)}")

    if not ruleset_applied and bp_code not in (200, 201):
        print(
            "\n[ERROR] Neither Repository Rulesets nor Classic Branch Protection could be applied.\n"
            "        If this repository is private on a GitHub Free plan, GitHub requires GitHub Pro or a public repository for branch protection."
        )
        return 1

    # Also enable squash-merge-only clean settings & auto-delete head branches
    gh_api(
        token,
        "PATCH",
        f"/repos/{args.repo}",
        {
            "allow_squash_merge": True,
            "allow_merge_commit": False,
            "allow_rebase_merge": True,
            "delete_branch_on_merge": True,
        },
    )

    print("\n[SUCCESS] Solo-developer governance & branch protection verified on GitHub!")
    print(f"          Settings -> Rules    : https://github.com/{args.repo}/settings/rules")
    print(f"          Settings -> Branches : https://github.com/{args.repo}/settings/branches")
    print(f"          Actions / RAPTOR CI  : https://github.com/{args.repo}/actions")
    return 0


if __name__ == "__main__":
    sys.exit(main())
