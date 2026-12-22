---
name: buildercost-test-and-ship
description: >-
  Use this skill whenever running the full BuilderCost Studio unit/regression test
  suite, validating workspace skills, shipping changes via `scripts/solo_pr_ship.py`,
  or verifying GitHub Actions RAPTOR, CodeQL, Lean 4, and Windows MSI CI checks.
---

# BuilderCost Studio Testing & Solo-Dev PR Shipping Runbook

## Pre-Ship Verification Steps

1. **Verify Repository Boundary**:
   ```powershell
   git rev-parse --show-toplevel
   git remote get-url origin
   ```
   Both MUST resolve to `D:/harfile/BuilderCost` and `https://github.com/oyesanyf/BuilderCost.git`. Never commit or push BuilderCost work to a parent or sibling repository.
2. **Verify Blank Secret Defaults & Zero Control Characters**:
   - Run `python -c "import sys; sys.path.insert(0, 'installer'); import build_msi; build_msi.verify_blank_secret_defaults()"`
   - Ensure all edited files are clean UTF-8 without backtick-escaped control characters or `U+FFFD`.
3. **Run Complete Local Test Suite (Unit + Regression + MSI + Lean 4)**:
   ```powershell
   pytest tests --ignore=tests/test_e2e_browser.py -v --tb=short
   ```
   Every test MUST pass before shipping. Never skip, weaken, or delete tests to force green results.
4. **Ship via Solo-Dev PR Workflow**:
   ```powershell
   python scripts/solo_pr_ship.py --title "<conventional commit title>" --body "<concise summary>"
   ```
5. **Confirm ALL GitHub Actions Workflows Succeed**:
   - Monitor both the PR check-runs and the post-merge `main` run of `raptor-security-ci.yml` (`RAPTOR Security Scan`, `CodeQL SAST (python)`, `CodeQL SAST (javascript-typescript)`, `Lean 4 Formal Verification & Backend Security Tests`, and `Build Windows MSI Installer Artifact` including the live Windows Service install/upgrade/uninstall E2E step):
   ```powershell
   gh run list --branch main --limit 5
   ```
   - Never conclude while any workflow is `failure`, `cancelled`, `timed_out`, or unverified. If any check fails, inspect `gh run view <run-id> --log-failed`, fix the root cause, re-run tests, and ship the fix.
