---
name: buildercost-ollama-runner-health
description: >-
  Use this skill whenever diagnosing Ollama HTTP 500 errors, verifying local AI
  readiness, or updating `/api/health`, `/api/providers/status`, `/api/tools/status`,
  `/api/tools/provision`, or `backend/app/ai_providers.py` and `frontend/public/app.js`.
---

# BuilderCost Studio Honest Ollama Runner Health & Diagnostics Runbook

Never trust `GET /api/tags` or `POST /api/show` alone to claim Ollama is "Ready". On Windows, an interrupted Ollama Inno Setup auto-update (e.g., locked `ollama.exe` in another session) can delete `%LOCALAPPDATA%\Programs\Ollama\lib\ollama\*` (including `llama-server.exe`) while `ollama.exe` keeps returning `200 OK` on `/api/tags` and `HTTP 500` on every `/api/chat` and `/api/generate` call.

## Invariants

1. **Live 1-Token Runner Smoke Probe (Never False-Green)**:
   - `verify_ollama_runner_health()` in `backend/app/ollama_provisioner.py` MUST execute a real 1-token inference request (`POST /api/chat` with a tiny valid 16x16 PNG for vision models, or `POST /api/generate` with `prompt="ok"`, `num_predict=1`, `keep_alive=0`). Never probe with empty `prompt=""` + `keep_alive=0`, which Ollama treats as an unload no-op (`200 OK`) without starting the runner.
   - `GET /api/tools/status`, `GET /api/providers/status`, `POST /api/tools/provision` (`force_probe=True`), and `POST /api/providers/ollama/provision` (`force_probe=True`) MUST set `runner_healthy=False`, `ollama_service.ready=False`, `ollama_models.ready=False`, `overall_ready=False`, and `status="partial"`/`"runner_error"` whenever the probe fails with HTTP 5xx or runner errors.
2. **Never Swallow Ollama Error Bodies**:
   - `backend/app/ai_providers.py` MUST extract `resp.json()["error"]` via `extract_ollama_error_detail()` and wrap deterministic runner errors (`llama-server binary not found`, OOM) with actionable remediation via `format_ollama_runner_remediation()`.
   - Fail fast on deterministic broken-runner errors (`is_deterministic_runner_failure()`) instead of wasting time retrying, and immediately record the failure via `record_ollama_runner_health()`.
3. **Honest UI Status Pills**:
   - Both the header `#pillOllama` and readiness bar `#toolPillOllama` in `frontend/public/app.js` MUST turn red (`err`) showing `Runner Error` and display the exact `runner_error` message whenever `runner_healthy === false`.

## Troubleshooting & Verification Steps

1. Reproduce Ollama runner behavior directly:
   ```powershell
   Invoke-RestMethod -Uri http://127.0.0.1:11434/api/generate -Method Post -ContentType 'application/json' -Body '{"model":"moondream:latest","prompt":"ok","stream":false,"keep_alive":0,"options":{"num_predict":1}}'
   ```
2. If `llama-server binary not found` appears, inspect `%LOCALAPPDATA%\Ollama\upgrade.log` and `%LOCALAPPDATA%\Programs\Ollama\lib\`. Have the user close/stop Ollama completely and re-run `OllamaSetup.exe` (never mutate user/system `PATH` from scripts).
3. Run Ollama and tool-provisioning regression tests:
   ```powershell
   pytest tests/test_ollama_and_providers.py tests/test_tool_provisioning.py -v
   ```
