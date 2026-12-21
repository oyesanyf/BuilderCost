"""Self-contained Playwright Chromium E2E tests for Builder Cost Estimator."""

from __future__ import annotations

import os
import subprocess
import sys
import time
import urllib.request
from pathlib import Path
from typing import Generator, Tuple

import pytest
from playwright.sync_api import sync_playwright

from conftest import BACKEND_DIR, FIXTURES_DIR, FRONTEND_DIR, ROOT_DIR, MockAIHTTPServer, find_free_port


def _wait_for_http_ok(url: str, timeout_s: float = 30.0) -> None:
    deadline = time.monotonic() + timeout_s
    last_err: Exception | None = None
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=2.0) as resp:
                if resp.status == 200:
                    return
        except Exception as exc:
            last_err = exc
        time.sleep(0.25)
    raise RuntimeError(f"Timed out waiting for {url} (last error: {last_err})")


def _terminate_process(proc: subprocess.Popen[str]) -> None:
    if proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=6)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=4)


@pytest.fixture(scope="module")
def live_stack() -> Generator[Tuple[str, str, MockAIHTTPServer], None, None]:
    """Launch backend uvicorn + frontend node server on ephemeral ports and tear down cleanly."""
    venv_python = BACKEND_DIR / ".venv" / "Scripts" / "python.exe"
    python_exe = str(venv_python) if venv_python.exists() else sys.executable
    backend_port = find_free_port()
    frontend_port = find_free_port()
    backend_url = f"http://127.0.0.1:{backend_port}"
    frontend_url = f"http://127.0.0.1:{frontend_port}"

    with MockAIHTTPServer() as mock_ai:
        use_live_ollama = os.environ.get("E2E_LIVE_OLLAMA", "").strip() == "1"
        ollama_url = "http://127.0.0.1:11434" if use_live_ollama else mock_ai.base_url

        import tempfile
        import uuid as _uuid

        backend_env = os.environ.copy()
        backend_env["OLLAMA_BASE_URL"] = ollama_url
        backend_env["PYTHONUNBUFFERED"] = "1"
        backend_env["APP_DB_PATH"] = str(Path(tempfile.gettempdir()) / f"buildercost_e2e_app_{_uuid.uuid4().hex[:10]}.db")
        backend_env["RL_DB_PATH"] = str(Path(tempfile.gettempdir()) / f"buildercost_e2e_rl_{_uuid.uuid4().hex[:10]}.db")
        # Ensure blank paid provider and optional pricing API settings in environment
        for var in (
            "PAID_AI_PROVIDER",
            "GEMINI_API_KEY",
            "GEMINI_MODEL",
            "GEMINI_BASE_URL",
            "OPENAI_API_KEY",
            "OPENAI_MODEL",
            "OPENAI_BASE_URL",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_MODEL",
            "ANTHROPIC_BASE_URL",
            "BLS_API_KEY",
            "FRED_API_KEY",
            "CENSUS_API_KEY",
            "GOOGLE_CSE_API_KEY",
            "GOOGLE_CSE_CX",
            "GEOAPIFY_API_KEY",
            "OPENCAGE_API_KEY",
            "EXCHANGERATE_API_KEY",
            "SERPAPI_API_KEY",
            "SERPER_API_KEY",
            "BRAVE_SEARCH_API_KEY",
            "TAVILY_API_KEY",
            "EXA_API_KEY",
            "ONEBUILD_API_KEY",
        ):
            backend_env.pop(var, None)

        frontend_env = os.environ.copy()
        frontend_env["FRONTEND_PORT"] = str(frontend_port)
        frontend_env["PORT"] = str(frontend_port)
        frontend_env["BACKEND_URL"] = backend_url

        backend_proc = subprocess.Popen(
            [
                python_exe,
                "-m",
                "uvicorn",
                "app.main:app",
                "--host",
                "127.0.0.1",
                "--port",
                str(backend_port),
            ],
            cwd=str(BACKEND_DIR),
            env=backend_env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.STDOUT,
        )
        frontend_proc = subprocess.Popen(
            ["node", str(FRONTEND_DIR / "server.js")],
            cwd=str(FRONTEND_DIR),
            env=frontend_env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.STDOUT,
        )

        try:
            _wait_for_http_ok(f"{backend_url}/api/health", timeout_s=30.0)
            _wait_for_http_ok(f"{frontend_url}/healthz", timeout_s=20.0)
            yield frontend_url, backend_url, mock_ai
        finally:
            _terminate_process(frontend_proc)
            _terminate_process(backend_proc)


def _launch_chromium(pw):
    """Launch headless Chromium, falling back to cached ms-playwright / system browser if revision differs."""
    try:
        return pw.chromium.launch(headless=True)
    except Exception:
        local_app_data = Path(os.environ.get("LOCALAPPDATA", str(Path.home() / "AppData" / "Local")))
        ms_pw = local_app_data / "ms-playwright"
        if ms_pw.exists():
            candidates = sorted(
                list(ms_pw.glob("chromium-*/chrome-win64/chrome.exe"))
                + list(ms_pw.glob("chromium_headless_shell-*/chrome-headless-shell-win64/chrome-headless-shell.exe")),
                reverse=True,
            )
            for exe in candidates:
                if exe.exists():
                    return pw.chromium.launch(headless=True, executable_path=str(exe))
        for channel in ("chrome", "msedge"):
            try:
                return pw.chromium.launch(headless=True, channel=channel)
            except Exception:
                continue
        raise


def test_e2e_browser_full_workflow(live_stack: Tuple[str, str, MockAIHTTPServer]) -> None:
    frontend_url, _backend_url, mock_ai = live_stack

    with sync_playwright() as pw:
        browser = _launch_chromium(pw)
        context = browser.new_context(viewport={"width": 1440, "height": 960})
        page = context.new_page()

        page_errors: list[str] = []
        console_errors: list[str] = []
        page.on("pageerror", lambda err: page_errors.append(str(err)))
        page.on(
            "console",
            lambda msg: console_errors.append(msg.text) if msg.type == "error" else None,
        )

        try:
            page.goto(frontend_url, wait_until="networkidle", timeout=30_000)

            # 1. Verify initial UI state: default Ollama + blank paid settings
            provider_select = page.get_by_test_id("provider-select")
            assert provider_select.input_value() == "ollama"

            api_key_input = page.get_by_test_id("paid-api-key-input")
            model_input = page.get_by_test_id("paid-model-input")
            base_url_input = page.get_by_test_id("paid-base-url-input")
            assert api_key_input.input_value() == ""
            assert model_input.input_value() == ""
            assert base_url_input.input_value() == ""

            # 1a. Verify topbar API Keys Settings drawer opens cleanly and all 14 free & paid API fields start blank
            assert "0 KEYS" in page.get_by_test_id("pricing-apis-active-tag").inner_text().upper()
            page.get_by_test_id("api-settings-btn").click()
            api_panel = page.get_by_test_id("api-settings-panel")
            api_panel.wait_for(state="visible", timeout=5_000)
            for key_testid in (
                "pricing-key-fred",
                "pricing-key-bls",
                "pricing-key-census",
                "pricing-key-google-cse",
                "pricing-key-google-cx",
                "pricing-key-geoapify",
                "pricing-key-opencage",
                "pricing-key-exchangerate",
                "pricing-key-serper",
                "pricing-key-serpapi",
                "pricing-key-tavily",
                "pricing-key-brave",
                "pricing-key-exa",
                "pricing-key-onebuild",
            ):
                assert page.get_by_test_id(key_testid).input_value() == ""
            page.get_by_test_id("pricing-key-fred").fill("demo-temp-key")
            assert "1 API KEY ACTIVE" in page.get_by_test_id("pricing-apis-active-tag").inner_text().upper()
            page.get_by_test_id("api-keys-clear-btn").click()
            assert page.get_by_test_id("pricing-key-fred").input_value() == ""
            assert "0 KEYS" in page.get_by_test_id("pricing-apis-active-tag").inner_text().upper()
            page.get_by_test_id("api-settings-close-btn").click()
            api_panel.wait_for(state="hidden", timeout=5_000)

            # 1b. Verify tools-status-panel readiness pills & provision-all-tools-btn flow
            tools_panel = page.get_by_test_id("tools-status-panel")
            tools_panel.wait_for(state="visible", timeout=15_000)
            page.wait_for_function(
                """() => {
                    const panel = document.querySelector('[data-testid="tools-status-panel"]');
                    const txt = panel ? panel.innerText : '';
                    return txt.includes('Lean 4 Validator: Ready')
                      && txt.includes('Python Backend: Ready')
                      && txt.includes('SQLite DB: Ready');
                }""",
                timeout=15_000,
            )
            tools_text = tools_panel.inner_text()
            assert "Lean 4 Validator: Ready" in tools_text
            assert "Ollama Service & Models: Ready" in tools_text
            assert "Python Backend: Ready" in tools_text
            assert "Node.js Web UI: Ready" in tools_text
            assert "SQLite DB: Ready" in tools_text

            with page.expect_response(
                lambda r: r.url.endswith("/api/tools/provision") and r.request.method == "POST",
                timeout=30_000,
            ) as prov_resp_info:
                page.get_by_test_id("provision-all-tools-btn").click()
            assert prov_resp_info.value.status == 200
            page.wait_for_function(
                """() => {
                    const btn = document.querySelector('[data-testid="provision-all-tools-btn"]');
                    const fb = document.getElementById('tools-provision-feedback');
                    return btn && !btn.disabled && fb && !fb.hidden && /Status:/i.test(fb.textContent || '');
                }""",
                timeout=15_000,
            )
            assert page_errors == []
            assert console_errors == []

            # 2. Selecting paid provider without API key shows clear error without crashing
            provider_select.select_option("gemini")
            assert api_key_input.is_visible()
            assert api_key_input.input_value() == ""
            page.get_by_test_id("diagram-input").set_input_files(
                str(FIXTURES_DIR / "sample_house_2story.png")
            )
            page.get_by_test_id("location-input").fill("Austin, TX, USA")
            page.get_by_test_id("estimate-submit-btn").click()

            # Wait briefly for client-side or server-side error feedback to render
            page.wait_for_timeout(800)
            body_text_after_err = page.locator("body").inner_text().lower()
            assert (
                "api key" in body_text_after_err
                or "missing" in body_text_after_err
                or "required" in body_text_after_err
            ), "Expected clear validation error when submitting paid provider with blank API key"
            assert len(page_errors) == 0

            # Clear any console error from an intentional 400 validation probe before happy-path assertions
            console_errors.clear()

            # 3. Switch back to default Ollama and run all 4 diagram formats across US & International locations
            provider_select.select_option("ollama")

            scenarios = [
                ("sample_house_2story.png", "Austin, TX, USA", "USD"),
                ("sample_cottage_1story.jpg", "San Francisco, CA, USA", "USD"),
                ("sample_modern_townhome.webp", "London, UK", "GBP"),
                ("sample_house_plan.pdf", "Tokyo, Japan", "JPY"),
            ]
            grand_totals_text: dict[str, str] = {}

            for filename, location, expected_ccy in scenarios:
                fixture = FIXTURES_DIR / filename
                assert fixture.exists()

                page.get_by_test_id("diagram-input").set_input_files(str(fixture))
                page.get_by_test_id("location-input").fill(location)
                with page.expect_response(
                    lambda r: r.url.endswith("/api/estimate") and r.request.method == "POST",
                    timeout=45_000,
                ) as resp_info:
                    page.get_by_test_id("estimate-submit-btn").click()
                assert resp_info.value.status == 200

                # Wait for UI to finish rendering the new response
                lean_badge = page.get_by_test_id("lean-status-badge")
                lean_badge.wait_for(state="visible", timeout=15_000)
                page.wait_for_function(
                    """(ccy) => {
                        const btn = document.querySelector('[data-testid="estimate-submit-btn"]');
                        const badge = document.querySelector('[data-testid="lean-status-badge"]');
                        const matRows = document.querySelectorAll('[data-testid="materials-table"] tbody tr');
                        const labRows = document.querySelectorAll('[data-testid="labor-table"] tbody tr');
                        const bodyText = document.body.innerText || '';
                        return btn && !btn.disabled && badge && /PASS/i.test(badge.textContent || '') && matRows.length > 0 && labRows.length > 0 && bodyText.includes(ccy);
                    }""",
                    arg=expected_ccy,
                    timeout=15_000,
                )

                assert "PASS" in lean_badge.inner_text().upper()
                mat_text = page.get_by_test_id("materials-table").inner_text()
                lab_text = page.get_by_test_id("labor-table").inner_text()
                assert len(mat_text.strip()) > 20
                assert len(lab_text.strip()) > 20
                assert (
                    "Live API" in mat_text
                    or "Live Web" in mat_text
                    or "Regional Baseline" in mat_text
                    or "Fallback" in mat_text
                )

                lean_details = page.get_by_test_id("lean-details-panel").inner_text()
                assert "validateEstimate_sound" in lean_details

                page_text = page.locator("body").inner_text()
                assert expected_ccy in page_text
                assert "$" in page_text
                grand_totals_text[location] = page_text

                # Verify Low / Medium / High tier switcher updates Grand Total cleanly
                tier_bar = page.get_by_test_id("tier-comparison-bar")
                assert tier_bar.is_visible()
                med_total = page.locator("#kpi-grand-total-usd").inner_text()
                page.get_by_test_id("tier-btn-low").click()
                low_total = page.locator("#kpi-grand-total-usd").inner_text()
                page.get_by_test_id("tier-btn-high").click()
                high_total = page.locator("#kpi-grand-total-usd").inner_text()
                page.get_by_test_id("tier-btn-medium").click()
                assert low_total != med_total and high_total != med_total
                assert page.locator("#kpi-grand-total-usd").inner_text() == med_total

            # 3b. Verify Cement/Block + POP Ceiling + Permits + Debris + Cross-Country Currency Override in Web UI
            page.get_by_test_id("diagram-input").set_input_files(
                str(FIXTURES_DIR / "sample_house_2story.png")
            )
            page.get_by_test_id("location-input").fill("Lagos, Nigeria")
            page.get_by_test_id("currency-select").select_option("GBP")
            page.get_by_test_id("structure-type-select").select_option("cement_block_rc")
            page.get_by_test_id("ceiling-type-select").select_option("pop_and_suspended")
            page.get_by_test_id("permit-scope-select").select_option("full_permits")
            page.get_by_test_id("debris-scope-select").select_option("full_debris_haul")
            with page.expect_response(
                lambda r: r.url.endswith("/api/estimate") and r.request.method == "POST",
                timeout=60_000,
            ) as spec_resp_info:
                page.get_by_test_id("estimate-submit-btn").click()
            assert spec_resp_info.value.status == 200
            page.wait_for_function(
                """() => {
                    const matText = (document.querySelector('[data-testid="materials-table"]')?.innerText || '').toLowerCase();
                    const kpi = document.getElementById('kpi-grand-total-usd')?.innerText || '';
                    return matText.includes('cement') && matText.includes('pop') && matText.includes('debris') && matText.includes('permit') && kpi.includes('£');
                }""",
                timeout=15_000,
            )
            # Reset dropdowns back to auto for the paid-provider test
            page.get_by_test_id("currency-select").select_option("AUTO")
            page.get_by_test_id("structure-type-select").select_option("auto")
            page.get_by_test_id("ceiling-type-select").select_option("auto")

            # 3c. Verify Lean 4 Certified Printable Report Preview Modal & live /api/report/verify check
            with page.expect_response(
                lambda r: r.url.endswith("/api/report/verify") and r.request.method == "POST",
                timeout=30_000,
            ) as cert_resp_info:
                page.get_by_test_id("preview-report-btn").click()
            assert cert_resp_info.value.status == 200
            report_modal = page.get_by_test_id("certified-report-modal")
            report_modal.wait_for(state="visible", timeout=10_000)
            sheet_text = page.get_by_test_id("certified-report-sheet").inner_text()
            assert "LEAN 4 FORMAL ACCURACY CERTIFICATE" in sheet_text.upper()
            assert "VALIDATEESTIMATE_SOUND" in sheet_text.upper()
            assert "SHA-256" in sheet_text.upper()
            assert "CERTIFIED GRAND TOTAL" in sheet_text.upper()
            assert "TOTAL ITEMIZED MATERIALS" in sheet_text.upper()
            assert "TOTAL ITEMIZED TRADE LABOR" in sheet_text.upper()
            assert "FINAL CERTIFIED COST SUMMARY" in sheet_text.upper()
            assert "TOTAL ALL-IN PROJECT ESTIMATE" in sheet_text.upper()
            page.get_by_test_id("report-modal-close-btn").click()
            report_modal.wait_for(state="hidden", timeout=5_000)

            # 3c-ii. Verify Developer Price Review: Check All Agreed (autosaves to SQLite), Save button, edit price, Regenerate with Lean 4
            orig_grand_text = page.locator("#kpi-grand-total-usd").inner_text()
            with page.expect_response(
                lambda r: r.url.endswith("/agreements") and r.request.method == "PATCH",
                timeout=10_000,
            ) as agree_patch_info:
                page.get_by_test_id("check-all-agreed-btn").click()
            assert agree_patch_info.value.status == 200
            agree_summary = page.get_by_test_id("review-agreement-summary").inner_text()
            assert "AGREED:" in agree_summary.upper()
            assert page.get_by_test_id("save-estimate-btn").is_visible()
            first_mat_agree = page.get_by_test_id("mat-agree-mat-1")
            assert first_mat_agree.is_checked()
            first_mat_agree.uncheck()
            assert not first_mat_agree.is_checked()

            first_mat_price = page.get_by_test_id("mat-price-mat-1")
            cur_p = float(first_mat_price.input_value())
            first_mat_price.fill(f"{cur_p + 50.0:.2f}")
            assert page.get_by_test_id("pending-edits-badge").is_visible()

            with page.expect_response(
                lambda r: r.url.endswith("/api/estimate/recalculate") and r.request.method == "POST",
                timeout=30_000,
            ) as recalc_resp_info:
                page.get_by_test_id("regenerate-estimate-btn").click()
            assert recalc_resp_info.value.status == 200
            page.get_by_test_id("recalc-status-banner").wait_for(state="visible", timeout=10_000)
            assert "Lean 4 re-verified" in page.get_by_test_id("recalc-status-banner").inner_text()
            new_grand_text = page.locator("#kpi-grand-total-usd").inner_text()
            assert new_grand_text != orig_grand_text
            assert "Developer Edited" in page.get_by_test_id("materials-table").inner_text()

            # Explicit Save button persists cleanly to SQLite
            with page.expect_response(
                lambda r: r.url.endswith("/agreements") and r.request.method == "PATCH",
                timeout=10_000,
            ) as explicit_save_info:
                page.get_by_test_id("save-estimate-btn").click()
            assert explicit_save_info.value.status == 200

            # 3d. Verify Room-Coded Plan Schedule, Regional Benchmark, Continuous RL Feedback, Session Reload & Clear button
            assert page.get_by_test_id("room-schedule-card").is_visible()
            assert "RM-101" in page.get_by_test_id("room-schedule-table").inner_text()
            assert page.get_by_test_id("benchmark-card").is_visible()
            assert page.get_by_test_id("rl-card").is_visible()

            with page.expect_response(
                lambda r: r.url.endswith("/api/rl/feedback") and r.request.method == "POST",
                timeout=15_000,
            ) as rl_fb_resp:
                page.get_by_test_id("rl-thumbs-up-btn").click()
            assert rl_fb_resp.value.status == 200
            page.get_by_test_id("rl-feedback-msg").wait_for(state="visible", timeout=5_000)

            # Verify Page Theme Settings & session persistence across reload
            page.get_by_test_id("theme-settings-btn").click()
            page.get_by_test_id("theme-settings-panel").wait_for(state="visible", timeout=5_000)
            page.get_by_test_id("theme-choice-emerald").click()
            assert page.evaluate("document.documentElement.dataset.theme") == "emerald"

            # Reload page and verify session persistence restores estimate, theme & breadcrumbs
            page.reload(wait_until="networkidle")
            page.get_by_test_id("session-status-badge").wait_for(state="visible", timeout=10_000)
            assert page.locator("#results-dashboard").is_visible()
            assert page.evaluate("document.documentElement.dataset.theme") == "emerald"

            # Click Clear / New Estimate button and confirm clean restart
            page.get_by_test_id("clear-session-btn").click()
            page.locator("#empty-state").wait_for(state="visible", timeout=5_000)

            # 4. Paid provider E2E smoke (OpenAI against mock_ai) verifying API key never leaks into DOM/storage/console
            secret_e2e_key = "sk-e2e-browser-secret-DO-NOT-LEAK-777"
            provider_select.select_option("openai")
            api_key_input.fill(secret_e2e_key)
            base_url_input.fill(mock_ai.base_url)
            page.get_by_test_id("diagram-input").set_input_files(
                str(FIXTURES_DIR / "sample_house_2story.png")
            )
            page.get_by_test_id("location-input").fill("Austin, TX, USA")
            with page.expect_response(
                lambda r: r.url.endswith("/api/estimate") and r.request.method == "POST",
                timeout=30_000,
            ) as paid_resp_info:
                page.get_by_test_id("estimate-submit-btn").click()
            assert paid_resp_info.value.status == 200

            page.wait_for_function(
                """() => {
                    const btn = document.querySelector('[data-testid="estimate-submit-btn"]');
                    const badge = document.querySelector('[data-testid="lean-status-badge"]');
                    return btn && !btn.disabled && badge && /PASS/i.test(badge.textContent || '');
                }""",
                timeout=15_000,
            )

            dom_html = page.content()
            storage_dump = page.evaluate(
                "() => JSON.stringify({ls: {...localStorage}, ss: {...sessionStorage}})"
            )
            assert secret_e2e_key not in dom_html, "Paid API key leaked into DOM!"
            assert secret_e2e_key not in storage_dump, "Paid API key leaked into Web Storage!"
            assert all(secret_e2e_key not in msg for msg in console_errors)

            assert page_errors == [], f"Uncaught page errors: {page_errors}"
            assert console_errors == [], f"Browser console errors during happy-path E2E: {console_errors}"
        finally:
            context.close()
            browser.close()
