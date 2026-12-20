from __future__ import annotations

import asyncio
import json
import os
from pathlib import Path
from typing import Optional

from app.config import Settings, get_settings
from app.schemas import LeanComputedTotals, LeanEstimateInput, ValidationResult


def is_lean_validator_ready(settings: Optional[Settings] = None) -> bool:
    cfg = settings or get_settings()
    exe = cfg.resolved_lean_exe()
    if exe.is_file():
        return True
    project_dir = cfg.resolved_lean_project_dir()
    return (project_dir / "Main.lean").is_file()


async def validate_with_lean(
    estimate_input: LeanEstimateInput,
    *,
    settings: Optional[Settings] = None,
) -> ValidationResult:
    cfg = settings or get_settings()
    exe = cfg.resolved_lean_exe()
    project_dir = cfg.resolved_lean_project_dir()
    elan_bin = cfg.resolved_elan_bin()

    payload_bytes = estimate_input.model_dump_json().encode("utf-8")

    env = os.environ.copy()
    if elan_bin.exists():
        env["PATH"] = f"{elan_bin}{os.pathsep}{env.get('PATH', '')}"

    if not exe.is_file() and (project_dir / "lakefile.toml").is_file():
        try:
            from app.tool_provisioner import ensure_lean_binary_built

            await ensure_lean_binary_built(settings=cfg, auto_install=True)
        except Exception:
            pass

    if exe.is_file():
        cmd = [str(exe), "--stdin"]
        cwd = str(project_dir) if project_dir.exists() else None
    elif (project_dir / "lakefile.toml").is_file():
        lake_exe = elan_bin / ("lake.exe" if os.name == "nt" else "lake")
        cmd = [str(lake_exe if lake_exe.is_file() else "lake"), "exe", "buildercost_validator", "--stdin"]
        cwd = str(project_dir)
    else:
        return ValidationResult(
            valid=False,
            exit_code=1,
            errors=[f"Lean 4 validator binary not found at {exe}"],
        )

    proc = await asyncio.create_subprocess_exec(
        *cmd,
        stdin=asyncio.subprocess.PIPE,
        stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.PIPE,
        cwd=cwd,
        env=env,
    )
    stdout_bytes, stderr_bytes = await asyncio.wait_for(
        proc.communicate(input=payload_bytes),
        timeout=30.0,
    )
    stdout_text = stdout_bytes.decode("utf-8", errors="replace").strip()
    stderr_text = stderr_bytes.decode("utf-8", errors="replace").strip()
    rc = proc.returncode if proc.returncode is not None else 1

    if not stdout_text:
        return ValidationResult(
            valid=False,
            exit_code=rc,
            errors=[f"Lean validator produced no output (exit={rc}): {stderr_text or 'unknown error'}"],
        )

    try:
        parsed = json.loads(stdout_text)
    except json.JSONDecodeError as exc:
        return ValidationResult(
            valid=False,
            exit_code=rc,
            errors=[f"Malformed JSON from Lean validator: {exc}; stdout={stdout_text[:300]}"],
        )

    computed_raw = parsed.get("computed")
    computed = LeanComputedTotals(**computed_raw) if isinstance(computed_raw, dict) else None

    return ValidationResult(
        valid=bool(parsed.get("valid", False)) and rc == 0,
        exit_code=int(parsed.get("exit_code", rc)),
        lean_version=str(parsed.get("lean_version") or "4.36.0"),
        theorem_ref=str(parsed.get("theorem_ref") or "BuilderCost.validateEstimate_sound"),
        checked_invariants=[str(x) for x in (parsed.get("checked_invariants") or [])],
        errors=[str(x) for x in (parsed.get("errors") or [])],
        computed=computed,
    )
