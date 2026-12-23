---
name: buildercost-ollama-runner-health
description: >-
  Use this skill whenever diagnosing Ollama HTTP 500 errors, verifying local AI
  readiness, or updating `/api/health`, `/api/providers/status`, `/api/tools/status`,
  `/api/tools/provision`, or `crates/buildercost-core/src/ai_providers.rs`,
  `crates/buildercost-core/src/ollama_provisioner.rs`, `crates/buildercost-server/src/lib.rs`,
  and `frontend/public/app.js`.
---

# BuilderCost Studio Honest Ollama Runner Health & Diagnostics Runbook

Never trust `GET /api/tags` or `POST /api/show` alone to claim Ollama is "Ready". On Windows, an interrupted Ollama Inno Setup auto-update (e.g., locked `ollama.exe` in another session) can delete `%LOCALAPPDATA%\Programs\Ollama\lib\ollama\*` (including `llama-server.exe`) while `ollama.exe` keeps returning `200 OK` on `/api/tags` and `HTTP 500` on every `/api/chat` and `/api/generate` call.

## Invariants

1. **Live 1-Token Runner Smoke Probe (Never False-Green)**:
   - `verify_ollama_runner_health()` in `crates/buildercost-core/src/ollama_provisioner.rs` MUST execute a real 1-token inference request (`POST /api/chat` with a tiny valid 16x16 PNG for vision models, or `POST /api/generate` with `prompt="ok"`, `num_predict=1`, `keep_alive=0`). Never probe with empty `prompt=""` + `keep_alive=0`, which Ollama treats as an unload no-op (`200 OK`) without starting the runner.
   - `GET /api/health` (via `probe_ollama_reachability_and_runner`), `GET /api/tools/status`, `GET /api/providers/status`, `POST /api/tools/provision`, and `POST /api/providers/ollama/provision` in `crates/buildercost-server/src/lib.rs` MUST surface `ollama_runner_healthy=false` / `runner_healthy=false`, `ollama_service.ready=false`, `ollama_models.ready=false`, `overall_ready=false`, and `status="partial"`/`"runner_error"` whenever the probe fails with HTTP 5xx or runner errors — even on a cold or TTL-expired runner cache.
2. **Never Swallow Ollama Error Bodies**:
   - `crates/buildercost-core/src/ai_providers.rs` MUST extract `resp.json()["error"]` via `extract_ollama_error_detail()` and wrap deterministic runner errors (`llama-server binary not found`, OOM) with actionable remediation via `format_ollama_runner_remediation()`.
   - Fail fast on deterministic broken-runner errors (`is_deterministic_runner_failure()`) instead of retrying, and immediately record the failure via `record_ollama_runner_health()`.
3. **Honest UI Status Pills, Self-Healing Provisioning & Zero-Console Auto-Start**:
   - Both `#pillOllama` and `#toolPillOllama` in `frontend/public/app.js` MUST turn red (`err`) showing `Runner Error` and display the exact `runner_error` message (and tooltip) whenever `runner_healthy === false`.
   - When Ollama is absent on a fresh machine, `ensure_ollama_service_running()` in `crates/buildercost-core/src/tool_provisioner.rs` auto-installs it via `winget` or `OllamaSetup.exe /VERYSILENT /NORESTART` and starts `ollama serve`.
   - When the user explicitly clicks `Auto-Provision All Tools` (`POST /api/tools/provision` with `auto_install=true`) and the local Ollama runner fails deterministically (`llama-server binary not found`), `repair_ollama_runner()` in `crates/buildercost-core/src/tool_provisioner.rs` gracefully stops locked `ollama.exe` / `ollama app.exe`, re-runs `OllamaSetup.exe /VERYSILENT /NORESTART /DIR=<install_dir>`, restarts `ollama serve` with `OLLAMA_MODELS` preserved, and re-probes live inference health.
   - Background `ollama serve` startup in `crates/buildercost-core/src/tool_provisioner.rs` and `crates/buildercost-launcher/src/runtime.rs` MUST launch through `buildercost_core::process::command` (`CREATE_NO_WINDOW`) and preserve `OLLAMA_MODELS` when running under `LocalSystem`.
   - `renderOllamaStatus()` and `renderToolsStatus()` in `frontend/public/app.js` MUST clear stale `#ollama-provision-status` / `#tools-provision-feedback` runner-error banners as soon as `runner_healthy` recovers to `true`.
4. **Stage 2 Ollama JSON Extraction Token Budget & `<think>` Hygiene**:
   - `run_ollama_extraction()` in `crates/buildercost-core/src/ai_providers.rs` MUST allocate `OLLAMA_STAGE2_NUM_CTX >= 4096` and `OLLAMA_STAGE2_NUM_PREDICT >= 1536` (`OLLAMA_STAGE2_RETRY_NUM_PREDICT >= 2048` on retry). Lower values (e.g., `460`) truncate pretty-printed JSON from local models such as `mistral:latest` mid-object (`done_reason = "length"`).
   - `extract_json_object()` MUST strip `<think>...</think>` blocks and use balanced brace scanning before falling back to `find('{')..rfind('}')`.

## Troubleshooting & Verification Steps

1. Reproduce Ollama runner behavior directly:
   ```powershell
   Invoke-RestMethod -Uri http://127.0.0.1:11434/api/generate -Method Post -ContentType 'application/json' -Body '{"model":"moondream:latest","prompt":"ok","stream":false,"keep_alive":0,"options":{"num_predict":1}}'
   ```
2. If `llama-server binary not found` appears, inspect `%LOCALAPPDATA%\Ollama\upgrade.log` and `%LOCALAPPDATA%\Programs\Ollama\lib\`. Close/stop Ollama completely and re-run `OllamaSetup.exe` (never mutate user/system `PATH`).
3. Run native Rust Ollama and runner-health regression tests:
   ```powershell
   cargo test --workspace
   ```
