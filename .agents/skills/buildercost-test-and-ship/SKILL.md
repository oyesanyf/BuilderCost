---
name: buildercost-test-and-ship
description: >-
  Use this skill whenever running the full BuilderCost Studio Rust workspace
  test/clippy suite, validating workspace skills, shipping changes via
  `buildercost-cli`, or verifying GitHub Actions RAPTOR, CodeQL, Lean 4, and
  Windows MSI CI checks.
---

# BuilderCost Studio Testing & Solo-Dev PR Shipping Runbook

## Pre-Ship Verification Steps

1. **Verify Repository Boundary**:
   ```powershell
   git rev-parse --show-toplevel
   git remote get-url origin
   ```
   Both MUST resolve to `D:/harfile/BuilderCost` and `https://github.com/oyesanyf/BuilderCost.git`. Never commit or push BuilderCost work to a parent or sibling repository.
2. **Verify Blank Secret Defaults & Clean UTF-8**:
   ```powershell
   cargo run -q -p buildercost-cli -- verify-blank-secrets
   ```
   Ensure all edited files are clean UTF-8 without backtick-escaped control characters or `U+FFFD`.
3. **Run Clippy (`-D warnings`) & Complete Rust Workspace Tests**:
   ```powershell
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
   Every test and lint MUST pass before shipping. Never skip, weaken, or delete tests to force green results.
4. **Verify Release GUI Service Binary & Optional Local MSI Build**:
   ```powershell
   cargo build --release -p buildercost-launcher
   cargo run -q -p buildercost-cli -- msi-build --output-dir dist/msi
   ```
5. **Ship via Solo-Dev Rust CLI Workflow** (or publish MSI / audit branch protection):
   ```powershell
   cargo run -q -p buildercost-cli -- ship --title "<conventional commit title>" --body "<concise summary>"
   # Optional release & governance commands:
   # cargo run -q -p buildercost-cli -- release-msi --version 1.2.6 --msi-dir dist/msi
   # cargo run -q -p buildercost-cli -- setup-branch-protection --verify-only
   ```
6. **Confirm ALL GitHub Actions Workflows Succeed**:
   - Monitor both the PR check-runs and the post-merge `main` run of `raptor-security-ci.yml` (`RAPTOR Security Scan`, `CodeQL SAST`, `Lean 4 Formal Verification`, `Rust Workspace Clippy & Test Suite`, and `Build Windows MSI Installer Artifact` including the live Windows Service install/upgrade/uninstall E2E step):
   ```powershell
   gh run list --branch main --limit 5
   ```
   - Never conclude while any workflow is `failure`, `cancelled`, `timed_out`, or unverified. If any check fails, inspect `gh run view <run-id> --log-failed`, fix the root cause, re-run tests, and ship the fix.
