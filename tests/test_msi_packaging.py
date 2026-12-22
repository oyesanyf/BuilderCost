"""Automated tests for BuilderCost Studio MSI staging, explicit file counting,
zero-ICE-error WiX fragment generation, Authenticode validation, and fail-closed security gates.
"""

from __future__ import annotations

import importlib.util
import os
import re
import subprocess
import xml.etree.ElementTree as ET
from datetime import datetime, timedelta, timezone
from pathlib import Path

import pytest

from conftest import ROOT_DIR

WIX_NS = "{http://wixtoolset.org/schemas/v4/wxs}"
MSI_IDENT_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_.]{0,71}$")


def _load_build_msi():
    spec = importlib.util.spec_from_file_location("buildercost_build_msi", ROOT_DIR / "installer" / "build_msi.py")
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    import sys

    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


def test_product_wxs_registers_windows_service_browser_launch_and_remember_property() -> None:
    wxs_path = ROOT_DIR / "installer" / "Product.wxs"
    tree = ET.parse(wxs_path)
    root = tree.getroot()

    pkg = root.find(f"{WIX_NS}Package")
    assert pkg is not None
    assert pkg.attrib["Scope"] == "perMachine"
    assert pkg.attrib["Language"] == "1033"
    assert pkg.attrib["Compressed"] == "yes"

    upgrade = pkg.find(f"{WIX_NS}MajorUpgrade")
    assert upgrade is not None
    assert upgrade.attrib.get("AllowSameVersionUpgrades") == "yes"

    # Wildcard <Files Include="..."/> must NOT exist
    assert root.findall(f".//{WIX_NS}Files") == []

    # Feature must include Windows Service, explicit files, cleanup, and shortcut ComponentGroups
    refs = {el.attrib["Id"] for el in root.findall(f".//{WIX_NS}ComponentGroupRef")}
    assert {
        "BuilderCostWindowsServiceGroup",
        "StagedApplicationFiles",
        "StagedDirectoryCleanup",
        "ApplicationShortcuts",
    }.issubset(refs)

    # Native Windows Service installation & lifecycle control
    svc_install = root.find(f".//{WIX_NS}ServiceInstall")
    assert svc_install is not None
    assert svc_install.attrib["Name"] == "BuilderCostStudio"
    assert svc_install.attrib["DisplayName"] == "BuilderCost Studio"
    assert svc_install.attrib["Type"] == "ownProcess"
    assert svc_install.attrib["Start"] == "auto"

    svc_ctrl = root.find(f".//{WIX_NS}ServiceControl")
    assert svc_ctrl is not None
    assert svc_ctrl.attrib["Name"] == "BuilderCostStudio"
    assert svc_ctrl.attrib["Start"] == "install"
    assert svc_ctrl.attrib["Stop"] == "both"
    assert svc_ctrl.attrib["Remove"] == "uninstall"
    assert svc_ctrl.attrib["Wait"] == "yes"

    # Interactive post-install browser launch CustomAction (UISequence for Full UI, ExecuteSequence for Basic UI, skipped in /qn)
    ca = root.find(f".//{WIX_NS}CustomAction[@Id='LaunchBrowserAfterInstall']")
    assert ca is not None
    assert ca.attrib["FileRef"] == "Fil_BuilderCostServiceExe"
    assert "--open-browser" in ca.attrib["ExeCommand"]
    assert ca.attrib["Execute"] == "immediate"
    assert ca.attrib["Return"] == "asyncNoWait"

    ui_seq = root.find(f".//{WIX_NS}InstallUISequence/{WIX_NS}Custom[@Action='LaunchBrowserAfterInstall']")
    assert ui_seq is not None
    assert ui_seq.attrib["After"] == "ExecuteAction"
    assert "UILevel >= 4" in (ui_seq.attrib.get("Condition") or "")

    legacy_seq = root.find(f".//{WIX_NS}InstallUISequence/{WIX_NS}Custom[@Action='UninstallLegacyPerUserMsi']")
    assert legacy_seq is not None
    assert legacy_seq.attrib["Before"] == "ExecuteAction"
    legacy_cond = legacy_seq.attrib.get("Condition") or ""
    assert "NOT Installed" in legacy_cond
    assert "LEGACY_PER_USER_INSTALLFOLDER" in legacy_cond

    # Fast cabinet extraction (mszip instead of slow LZX high) and fast-install flags (skip multi-minute VSS restore)
    media = root.find(f".//{WIX_NS}MediaTemplate")
    assert media is not None
    assert media.attrib.get("EmbedCab") == "yes"
    assert media.attrib.get("CompressionLevel") == "mszip"

    # Zero-touch PATH invariant: never mutate HKCU/HKLM PATH via WiX <Environment>
    assert root.findall(f".//{WIX_NS}Environment") == []

    exec_seq = root.find(f".//{WIX_NS}InstallExecuteSequence/{WIX_NS}Custom[@Action='LaunchBrowserAfterInstall']")
    assert exec_seq is not None
    assert exec_seq.attrib["After"] == "InstallFinalize"
    assert "UILevel = 3" in (exec_seq.attrib.get("Condition") or "")

    # Automatic UAC elevation wizard (WixUI_Minimal + MSIUSEREALADMINDETECTION=1, no Privileged LaunchCondition blocking UAC)
    props = {el.attrib["Id"]: el.attrib.get("Value", "") for el in root.findall(f".//{WIX_NS}Property")}
    assert props.get("MSIUSEREALADMINDETECTION") == "1"
    fast_flags = int(props.get("MSIFASTINSTALL", "0"))
    assert (fast_flags & 1) != 0, "MSIFASTINSTALL must set bit 1 to skip slow Windows System Restore VSS snapshots"
    assert (fast_flags & 4) != 0, "MSIFASTINSTALL must set bit 4 to reduce UI progress message overhead"

    legacy_searches = root.findall(f".//{WIX_NS}Property[@Id='LEGACY_PER_USER_INSTALLFOLDER']/{WIX_NS}RegistrySearch")
    assert len(legacy_searches) == 1
    assert legacy_searches[0].attrib["Root"] == "HKCU"
    assert legacy_searches[0].attrib["Name"] == "InstallFolder"
    wix_ui = root.find(".//{http://wixtoolset.org/schemas/v4/wxs/ui}WixUI")
    assert wix_ui is not None
    assert wix_ui.attrib.get("Id") in ("WixUI_Minimal", "WixUI_InstallDir")
    assert root.findall(f".//{WIX_NS}Launch") == []

    # ARPINSTALLLOCATION + WiX Remember Property Pattern (HKLM) for custom INSTALLFOLDER repair/uninstall/upgrade
    set_props = {el.attrib["Id"]: el for el in root.findall(f".//{WIX_NS}SetProperty")}
    assert set_props["ARPINSTALLLOCATION"].attrib.get("Value") == "[INSTALLFOLDER]"
    assert set_props["INSTALLFOLDER"].attrib.get("Value") == "[REMEMBERED_INSTALLFOLDER]"
    assert "NOT INSTALLFOLDER" in (set_props["INSTALLFOLDER"].attrib.get("Condition") or "")

    reg_searches = root.findall(f".//{WIX_NS}Property[@Id='REMEMBERED_INSTALLFOLDER']/{WIX_NS}RegistrySearch")
    assert len(reg_searches) == 1
    assert reg_searches[0].attrib["Root"] == "HKLM"
    assert reg_searches[0].attrib["Name"] == "InstallFolder"

    reg_vals = {
        el.attrib.get("Name"): el.attrib
        for el in root.findall(f".//{WIX_NS}ComponentGroup[@Id='ApplicationShortcuts']//{WIX_NS}RegistryValue")
    }
    assert "InstallFolder" in reg_vals
    assert reg_vals["InstallFolder"]["Root"] == "HKLM"
    assert reg_vals["InstallFolder"]["Value"] == "[INSTALLFOLDER]"
    assert reg_vals["InstallFolder"]["KeyPath"] == "yes"
    assert reg_vals["ServiceName"]["Value"] == "BuilderCostStudio"


def test_launch_cmd_avoids_windowsapps_stub_and_batch_syntax_traps(tmp_path: Path) -> None:
    cmd_path = ROOT_DIR / "installer" / "Launch-BuilderCost.cmd"
    cmd_text = cmd_path.read_text(encoding="utf-8")
    assert "AI ^& Lean 4" in cmd_text
    assert "AI & Lean 4" not in cmd_text
    assert "enabledelayedexpansion" not in cmd_text.lower()
    assert "sys.version_info >= (3, 10)" in cmd_text
    assert "node -v" in cmd_text
    assert "start.py" in cmd_text

    if os.name == "nt":
        # Execute Launch-BuilderCost.cmd with a PATH containing (x86) + quoted paths and NO python
        # to verify zero cmd.exe syntax errors and zero unescaped '&' command execution.
        cmd_copy = tmp_path / "Launch-BuilderCost.cmd"
        cmd_copy.write_text(cmd_text, encoding="utf-8")
        tricky_env = os.environ.copy()
        tricky_env["PATH"] = r'C:\Windows\System32;C:\Program Files (x86)\Common Files;"C:\Program Files (x86)\Quoted"'
        res = subprocess.run(
            ["cmd.exe", "/c", str(cmd_copy)],
            input="\r\n",
            env=tricky_env,
            capture_output=True,
            text=True,
            timeout=15,
        )
        assert res.returncode == 1
        assert "'Lean' is not recognized" not in res.stderr
        assert "was unexpected at this time" not in res.stderr
        assert "Python 3.10+ is required" in res.stdout


def test_blank_secret_defaults_verified_in_repo_config_and_env_example() -> None:
    mod = _load_build_msi()
    mod.verify_blank_secret_defaults(repo_root=ROOT_DIR)
    assert len(mod.BLANK_SECRET_SETTING_FIELDS) == 24


def test_blank_secret_defaults_unaffected_by_build_host_env_vars(monkeypatch: pytest.MonkeyPatch) -> None:
    mod = _load_build_msi()
    monkeypatch.setenv("OPENAI_API_KEY", "sk-host-only-must-not-break-msi-build")
    monkeypatch.setenv("SERPAPI_API_KEY", "serp-host-only")
    mod.verify_blank_secret_defaults(repo_root=ROOT_DIR)


def test_stage_and_generate_explicit_zero_ice_wix_fragment(tmp_path: Path) -> None:
    mod = _load_build_msi()

    # Create tiny dummy binaries so test runs cleanly on both Linux CI and Windows
    dummy_lean = tmp_path / "buildercost_validator.exe"
    dummy_lean.write_bytes(b"MZ-test-lean-validator")
    dummy_service = tmp_path / "BuilderCostService.exe"
    dummy_service.write_bytes(b"MZ-test-service-host")

    stage_dir = tmp_path / "stage"
    has_node_modules = (ROOT_DIR / "frontend" / "node_modules" / "express").is_dir()
    mod.stage_payload(
        repo_root=ROOT_DIR,
        stage_dir=stage_dir,
        lean_bin=dummy_lean,
        service_bin=dummy_service,
        require_lean_bin=True,
        require_service_bin=True,
        require_node_modules=has_node_modules,
    )

    counts = mod.verify_staged_payload(
        stage_dir,
        repo_root=ROOT_DIR,
        require_lean_bin=True,
        require_service_bin=True,
        require_node_modules=has_node_modules,
    )
    assert counts["total_files"] >= 41
    # Previously missed Lean root module and Windows Service host must both be staged!
    assert (stage_dir / "BuilderCostService.exe").is_file()
    assert (stage_dir / "lean_validator" / "BuilderCost.lean").is_file()
    assert (stage_dir / "backend" / "app" / "persistence.py").is_file()
    assert (stage_dir / "backend" / "app" / "excel_report.py").is_file()
    # Ghost empty directory (iconv-lite/types containing only .d.ts) must NOT be staged!
    assert not (stage_dir / "frontend" / "node_modules" / "iconv-lite" / "types").exists()
    # Verifying staged config.py must NEVER emit __pycache__/*.pyc into stage_dir!
    assert not (stage_dir / "backend" / "app" / "__pycache__").exists()
    assert list(stage_dir.rglob("*.pyc")) == []

    wxs_a = tmp_path / "GeneratedPayload_A.wxs"
    wxs_b = tmp_path / "GeneratedPayload_B.wxs"
    dirs_a, files_a = mod.generate_wix_payload_fragment(stage_dir=stage_dir, output_wxs=wxs_a)
    dirs_b, files_b = mod.generate_wix_payload_fragment(stage_dir=stage_dir, output_wxs=wxs_b)

    # Exact determinism across repeated runs
    assert dirs_a == dirs_b
    assert files_a == files_b
    assert wxs_a.read_text(encoding="utf-8") == wxs_b.read_text(encoding="utf-8")

    # Every directory in dirs_a must contain at least one file (directly or via descendant)
    dirs_with_files: set[str] = set()
    for f in files_a:
        parts = f.rel_posix.split("/")[:-1]
        for idx in range(1, len(parts) + 1):
            dirs_with_files.add("/".join(parts[:idx]))
    assert set(dirs_a) == dirs_with_files

    # Parse and verify every single per-machine WiX invariant in the generated XML
    tree = ET.parse(wxs_a)
    root = tree.getroot()
    assert root.findall(f".//{WIX_NS}Files") == []

    # Check Directory tree
    declared_dirs = {el.attrib["Id"] for el in root.findall(f".//{WIX_NS}Directory")}
    assert len(declared_dirs) == len(dirs_a)
    for d_id in declared_dirs:
        assert MSI_IDENT_RE.match(d_id), f"Invalid MSI Directory Id: {d_id}"

    # Check StagedApplicationFiles: total_files - 1 (BuilderCostService.exe lives in Product.wxs)
    cg_files = root.find(f".//{WIX_NS}ComponentGroup[@Id='StagedApplicationFiles']")
    assert cg_files is not None
    components = cg_files.findall(f"{WIX_NS}Component")
    assert len(components) == len(files_a) - 1 == counts["total_files"] - 1

    seen_comp_ids: set[str] = set()
    seen_file_ids: set[str] = set()
    seen_guids: set[str] = set()
    for comp in components:
        cid = comp.attrib["Id"]
        guid = comp.attrib["Guid"]
        cdir = comp.attrib["Directory"]
        assert MSI_IDENT_RE.match(cid)
        assert cid not in seen_comp_ids
        assert guid not in seen_guids
        assert cdir == "INSTALLFOLDER" or cdir in declared_dirs
        seen_comp_ids.add(cid)
        seen_guids.add(guid)

        file_els = comp.findall(f"{WIX_NS}File")
        assert len(file_els) == 1

        fid = file_els[0].attrib["Id"]
        assert MSI_IDENT_RE.match(fid)
        assert fid not in seen_file_ids
        assert file_els[0].attrib.get("KeyPath") == "yes"
        assert file_els[0].attrib["Source"].startswith("!(bindpath.StageDir)\\")
        assert not file_els[0].attrib["Source"].endswith("\\BuilderCostService.exe")
        seen_file_ids.add(fid)

    # Check StagedDirectoryCleanup: RemoveFolder for INSTALLFOLDER & every subdir
    cg_cleanup = root.find(f".//{WIX_NS}ComponentGroup[@Id='StagedDirectoryCleanup']")
    assert cg_cleanup is not None
    cleanup_comp = cg_cleanup.find(f"{WIX_NS}Component")
    assert cleanup_comp is not None
    cleanup_reg = cleanup_comp.find(f"{WIX_NS}RegistryValue")
    assert cleanup_reg is not None and cleanup_reg.attrib["Root"] == "HKLM" and cleanup_reg.attrib["KeyPath"] == "yes"

    removed_dirs = {el.attrib["Directory"] for el in cleanup_comp.findall(f"{WIX_NS}RemoveFolder")}
    expected_removed = {"INSTALLFOLDER"} | declared_dirs
    assert removed_dirs == expected_removed
    for el in cleanup_comp.findall(f"{WIX_NS}RemoveFolder"):
        assert el.attrib["On"] == "uninstall"
        assert MSI_IDENT_RE.match(el.attrib["Id"])


@pytest.mark.parametrize(
    "forbidden_rel",
    [
        "backend/.env",
        "backend/.ENV",
        "backend/.env.production",
        "backend/data/buildercost.db",
        "backend/data/backup.DB",
        "backend/data/rl_memory.db-wal",
        "backend/data/app.sqlite3",
        "signing.pfx",
        "cert.PFX",
        "private.key",
        "secret.KEY",
        "secret.pem",
        "public.cer",
        "nested.msi",
        "backend/app/foo.pyc",
    ],
)
def test_verify_staged_payload_rejects_forbidden_files_case_insensitive(tmp_path: Path, forbidden_rel: str) -> None:
    mod = _load_build_msi()
    dummy_lean = tmp_path / "buildercost_validator.exe"
    dummy_lean.write_bytes(b"MZ-test")
    dummy_service = tmp_path / "BuilderCostService.exe"
    dummy_service.write_bytes(b"MZ-svc")
    stage_dir = tmp_path / "stage"
    mod.stage_payload(
        repo_root=ROOT_DIR,
        stage_dir=stage_dir,
        lean_bin=dummy_lean,
        service_bin=dummy_service,
        require_lean_bin=True,
        require_service_bin=True,
        require_node_modules=False,
    )

    bad_file = stage_dir / forbidden_rel
    bad_file.parent.mkdir(parents=True, exist_ok=True)
    bad_file.write_text("SECRET_OR_RUNTIME_ARTIFACT", encoding="utf-8")

    with pytest.raises(RuntimeError, match="forbidden"):
        mod.verify_staged_payload(
            stage_dir,
            repo_root=ROOT_DIR,
            require_lean_bin=True,
            require_service_bin=True,
            require_node_modules=False,
        )


def test_verify_staged_payload_rejects_ghost_empty_directory(tmp_path: Path) -> None:
    mod = _load_build_msi()
    dummy_lean = tmp_path / "buildercost_validator.exe"
    dummy_lean.write_bytes(b"MZ-test")
    dummy_service = tmp_path / "BuilderCostService.exe"
    dummy_service.write_bytes(b"MZ-svc")
    stage_dir = tmp_path / "stage"
    mod.stage_payload(
        repo_root=ROOT_DIR,
        stage_dir=stage_dir,
        lean_bin=dummy_lean,
        service_bin=dummy_service,
        require_lean_bin=True,
        require_service_bin=True,
        require_node_modules=False,
    )
    (stage_dir / "frontend" / "empty_ghost_dir").mkdir(parents=True, exist_ok=True)

    with pytest.raises(RuntimeError, match="empty directories"):
        mod.verify_staged_payload(
            stage_dir,
            repo_root=ROOT_DIR,
            require_lean_bin=True,
            require_service_bin=True,
            require_node_modules=False,
        )


def test_verify_blank_secret_defaults_rejects_non_blank_env_example(tmp_path: Path) -> None:
    mod = _load_build_msi()
    dummy_lean = tmp_path / "buildercost_validator.exe"
    dummy_lean.write_bytes(b"MZ-test")
    dummy_service = tmp_path / "BuilderCostService.exe"
    dummy_service.write_bytes(b"MZ-svc")
    stage_dir = tmp_path / "stage"
    mod.stage_payload(
        repo_root=ROOT_DIR,
        stage_dir=stage_dir,
        lean_bin=dummy_lean,
        service_bin=dummy_service,
        require_lean_bin=True,
        require_service_bin=True,
        require_node_modules=False,
    )

    env_ex = stage_dir / "backend" / ".env.example"
    content = env_ex.read_text(encoding="utf-8").replace("OPENAI_API_KEY=", "OPENAI_API_KEY=sk-leaked-123")
    env_ex.write_text(content, encoding="utf-8")

    with pytest.raises(RuntimeError, match="Non-blank secret"):
        mod.verify_blank_secret_defaults(repo_root=ROOT_DIR, stage_dir=stage_dir)


def test_verify_blank_secret_defaults_rejects_non_blank_config_py_and_dynamic_keys(tmp_path: Path) -> None:
    mod = _load_build_msi()
    dummy_lean = tmp_path / "buildercost_validator.exe"
    dummy_lean.write_bytes(b"MZ-test")
    dummy_service = tmp_path / "BuilderCostService.exe"
    dummy_service.write_bytes(b"MZ-svc")
    stage_dir = tmp_path / "stage"
    mod.stage_payload(
        repo_root=ROOT_DIR,
        stage_dir=stage_dir,
        lean_bin=dummy_lean,
        service_bin=dummy_service,
        require_lean_bin=True,
        require_service_bin=True,
        require_node_modules=False,
    )

    cfg_py = stage_dir / "backend" / "app" / "config.py"
    orig = cfg_py.read_text(encoding="utf-8")

    # Known secret field non-blank
    cfg_py.write_text(orig.replace('serpapi_api_key: str = ""', 'serpapi_api_key: str = "leaked"'), encoding="utf-8")
    with pytest.raises(RuntimeError, match="non-blank secret default"):
        mod.verify_blank_secret_defaults(repo_root=ROOT_DIR, stage_dir=stage_dir)

    # Newly added dynamic *_api_key field non-blank
    cfg_py.write_text(
        orig.replace('onebuild_api_key: str = ""', 'onebuild_api_key: str = ""\n    new_vendor_api_key: str = "leaked-new"'),
        encoding="utf-8",
    )
    with pytest.raises(RuntimeError, match="new_vendor_api_key"):
        mod.verify_blank_secret_defaults(repo_root=ROOT_DIR, stage_dir=stage_dir)


def test_normalize_thumbprint_strips_spaces_colons_and_unicode_lrm() -> None:
    mod = _load_build_msi()
    raw = "\u200e88 07 ff 60:e5-4c ab a9 86 8b 07 26 83 c4 5b f0 c1 d6 6d 2d"
    assert mod.normalize_thumbprint(raw) == "8807FF60E54CABA9868B072683C45BF0C1D66D2D"
    assert mod.normalize_thumbprint("   ") == ""
    with pytest.raises(ValueError, match="Invalid SHA-1"):
        mod.normalize_thumbprint("NOT_A_VALID_HASH")


def test_parse_wix_ice_output_fails_closed_on_errors_and_nonzero_exit() -> None:
    mod = _load_build_msi()

    # Clean pass with informational ICE91 warning only
    errs, warns = mod.parse_wix_ice_output(0, "pkg.msi : warning WIX1076: ICE91: per user", "")
    assert errs == 0 and len(warns) == 1

    # Non-zero exit code MUST fail even when warnings are also present
    with pytest.raises(RuntimeError, match="non-zero code 1"):
        mod.parse_wix_ice_output(1, "pkg.msi : warning WIX1076: ICE91: per user", "unexpected failure")

    # ICE error in either WIX or direct ICE format MUST fail
    with pytest.raises(RuntimeError, match="FAILED with 1 error"):
        mod.parse_wix_ice_output(0, "pkg.msi : error ICE38: Component installs to user profile", "")


def test_validate_authenticode_info_uses_strict_allowlist() -> None:
    mod = _load_build_msi()
    now = datetime(2026, 12, 21, 0, 0, tzinfo=timezone.utc)
    base = {
        "signature_type": "Authenticode",
        "signer_thumbprint": "8807FF60E54CABA9868B072683C45BF0C1D66D2D",
        "signer_subject": "CN=BuilderCost Studio",
        "signer_not_before_utc": (now - timedelta(days=1)).isoformat(),
        "signer_not_after_utc": (now + timedelta(days=365)).isoformat(),
        "has_code_signing_eku": True,
        "timestamper_subject": "CN=DigiCert",
    }

    # Valid status passes
    mod.validate_authenticode_info({**base, "status": "Valid", "status_message": "Signature verified."}, target_label="test.msi", now_utc=now)

    # Self-signed untrusted root passes ONLY with specific root message + valid dates + EKU
    mod.validate_authenticode_info(
        {
            **base,
            "status": "UnknownError",
            "status_message": "A certificate chain processed, but terminated in a root certificate which is not trusted by the trust provider",
        },
        target_label="test.msi",
        expected_thumbprint="88 07 ff 60 e5 4c ab a9 86 8b 07 26 83 c4 5b f0 c1 d6 6d 2d",
        now_utc=now,
    )

    # NotTrusted MUST be rejected
    with pytest.raises(RuntimeError, match="invalid"):
        mod.validate_authenticode_info({**base, "status": "NotTrusted", "status_message": "Publisher explicitly untrusted"}, target_label="test.msi", now_utc=now)

    # UnknownError NOT caused by untrusted root MUST be rejected
    with pytest.raises(RuntimeError, match="UnknownError not due to untrusted self-signed root"):
        mod.validate_authenticode_info({**base, "status": "UnknownError", "status_message": "Certificate was revoked"}, target_label="test.msi", now_utc=now)

    # Expired cert MUST be rejected
    with pytest.raises(RuntimeError, match="outside its validity period"):
        mod.validate_authenticode_info(
            {**base, "status": "Valid", "signer_not_after_utc": (now - timedelta(seconds=1)).isoformat()},
            target_label="test.msi",
            now_utc=now,
        )

    # Missing Code Signing EKU MUST be rejected
    with pytest.raises(RuntimeError, match="Code Signing EKU"):
        mod.validate_authenticode_info({**base, "status": "Valid", "has_code_signing_eku": False}, target_label="test.msi", now_utc=now)


def test_service_host_source_and_programdata_config_resolution(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    svc_cs = ROOT_DIR / "installer" / "service" / "BuilderCostService.cs"
    src = svc_cs.read_text(encoding="utf-8")
    assert 'WindowsServiceName = "BuilderCostStudio"' in src
    assert "ServiceBase" in src
    assert "JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE" in src
    assert "OpenBrowserWhenReady" in src
    assert "IsSafeLoopbackHttpUrl" in src
    assert "UninstallLegacyPerUserInstallations" in src
    assert "--uninstall-legacy-per-user" in src

    # Verify BUILDERCOST_DATA_DIR override routes both SQLite DBs cleanly to ProgramData
    from app.config import Settings

    custom_data = tmp_path / "ProgramData_BuilderCostStudio" / "data"
    monkeypatch.setenv("BUILDERCOST_DATA_DIR", str(custom_data))
    cfg = Settings()
    assert cfg.resolved_app_db_path() == custom_data / "buildercost.db"
    assert cfg.resolved_rl_db_path() == custom_data / "rl_memory.db"


@pytest.mark.skipif(os.name != "nt", reason="Windows .NET Framework csc.exe test")
def test_compile_service_host_and_check_only_on_windows(tmp_path: Path) -> None:
    import json

    mod = _load_build_msi()
    exe_out = tmp_path / "BuilderCostService.exe"
    built = mod.compile_service_host(output_exe=exe_out, repo_root=ROOT_DIR)
    assert built.is_file() and built.stat().st_size > 4096

    env = os.environ.copy()
    env["BUILDERCOST_INSTALL_DIR"] = str(ROOT_DIR)
    res = subprocess.run([str(built), "--check-only"], env=env, capture_output=True, text=True, timeout=20)
    assert res.returncode == 0, res.stderr or res.stdout
    info = json.loads(res.stdout)
    assert info["service_name"] == "BuilderCostStudio"
    assert info["start_py_exists"] is True
    assert Path(info["python_exe"]).is_file()
    assert Path(info["node_exe"]).is_file()


def test_lean_lakefile_enables_symbol_stripping_for_fast_msi() -> None:
    lakefile = (ROOT_DIR / "lean_validator" / "lakefile.toml").read_text(encoding="utf-8")
    assert 'name = "buildercost_validator"' in lakefile
    assert re.search(r'moreLinkArgs\s*=\s*\[[^\]]*"-s"', lakefile), (
        "lean_validator/lakefile.toml must pass '-s' in moreLinkArgs to strip ~35 MB dead COFF symbols for fast MSI installs"
    )


def test_node_modules_staging_prunes_non_runtime_bloat_while_preserving_express(tmp_path: Path) -> None:
    mod = _load_build_msi()
    src_nm = tmp_path / "src_nm"
    dst_nm = tmp_path / "dst_nm"

    # Runtime files that MUST survive staging
    (src_nm / "express").mkdir(parents=True)
    (src_nm / "express" / "package.json").write_text('{"name":"express","main":"index.js"}', encoding="utf-8")
    (src_nm / "express" / "index.js").write_text("module.exports = () => 'ok';\n", encoding="utf-8")
    (src_nm / "express" / "LICENSE").write_text("MIT\n", encoding="utf-8")
    (src_nm / "qs" / "lib").mkdir(parents=True)
    (src_nm / "qs" / "lib" / "parse.js").write_text("module.exports = {};\n", encoding="utf-8")

    # Non-runtime bloat that MUST be excluded from MSI Components
    (src_nm / "qs" / "test").mkdir(parents=True)
    (src_nm / "qs" / "test" / "parse.js").write_text("/* huge test suite */\n", encoding="utf-8")
    (src_nm / "qs" / ".github" / "workflows").mkdir(parents=True)
    (src_nm / "qs" / ".github" / "workflows" / "ci.yml").write_text("name: ci\n", encoding="utf-8")
    (src_nm / "qs" / "CHANGELOG.md").write_text("# changelog\n", encoding="utf-8")
    (src_nm / "qs" / ".eslintrc").write_text("{}\n", encoding="utf-8")
    (src_nm / "qs" / ".nycrc").write_text("{}\n", encoding="utf-8")
    (src_nm / "qs" / ".editorconfig").write_text("root = true\n", encoding="utf-8")
    (src_nm / "qs" / "Makefile").write_text("all:\n", encoding="utf-8")
    (src_nm / "express" / "docs").mkdir(parents=True)
    (src_nm / "express" / "docs" / "guide.md").write_text("# docs\n", encoding="utf-8")
    (src_nm / "iconv-lite" / "types").mkdir(parents=True)
    (src_nm / "iconv-lite" / "types" / "index.d.ts").write_text("export {};\n", encoding="utf-8")

    copied = mod.copy_tree_clean(
        src_nm,
        dst_nm,
        exclude_dirs=mod.NODE_MODULES_EXCLUDE_DIRS,
        exclude_suffixes=mod.NODE_MODULES_EXCLUDE_SUFFIXES,
        exclude_names=mod.NODE_MODULES_EXCLUDE_NAMES,
    )
    assert copied == 4
    assert (dst_nm / "express" / "package.json").is_file()
    assert (dst_nm / "express" / "index.js").is_file()
    assert (dst_nm / "express" / "LICENSE").is_file()
    assert (dst_nm / "qs" / "lib" / "parse.js").is_file()

    # Excluded bloat & ghost empty directories must NOT exist
    for forbidden in (
        dst_nm / "qs" / "test",
        dst_nm / "qs" / ".github",
        dst_nm / "qs" / "CHANGELOG.md",
        dst_nm / "qs" / ".eslintrc",
        dst_nm / "qs" / ".nycrc",
        dst_nm / "qs" / ".editorconfig",
        dst_nm / "qs" / "Makefile",
        dst_nm / "express" / "docs",
        dst_nm / "iconv-lite" / "types",
        dst_nm / "iconv-lite",
    ):
        assert not forbidden.exists(), f"Non-runtime bloat leaked into staged node_modules: {forbidden}"

    # When real frontend/node_modules is present, verify dramatic file-count reduction AND Express boots cleanly
    real_nm = ROOT_DIR / "frontend" / "node_modules"
    if (real_nm / "express").is_dir():
        real_dst = tmp_path / "real_stage" / "node_modules"
        raw_count = sum(1 for p in real_nm.rglob("*") if p.is_file())
        staged_count = mod.copy_tree_clean(
            real_nm,
            real_dst,
            exclude_dirs=mod.NODE_MODULES_EXCLUDE_DIRS,
            exclude_suffixes=mod.NODE_MODULES_EXCLUDE_SUFFIXES,
            exclude_names=mod.NODE_MODULES_EXCLUDE_NAMES,
        )
        assert staged_count < raw_count * 0.65, (
            f"Expected node_modules pruning to remove >35% non-runtime bloat (raw={raw_count}, staged={staged_count})"
        )
        # Verify pruned Express still requires cleanly in Node.js (must reside under a directory named 'node_modules')
        node_check = subprocess.run(
            ["node", "-e", "const express = require(process.argv[1]); if (typeof express !== 'function') process.exit(2);", str(real_dst / "express")],
            capture_output=True,
            text=True,
            timeout=15,
        )
        assert node_check.returncode == 0, f"Pruned express failed to load: {node_check.stderr}"


def test_workspace_skills_exist_with_valid_frontmatter_for_all_steps() -> None:
    expected_skills = (
        "buildercost-msi-fast-install",
        "buildercost-ollama-runner-health",
        "buildercost-estimation-and-lean4",
        "buildercost-test-and-ship",
    )
    skills_root = ROOT_DIR / ".agents" / "skills"
    assert skills_root.is_dir(), f"Expected workspace skills directory at {skills_root}"

    for skill_name in expected_skills:
        skill_md = skills_root / skill_name / "SKILL.md"
        assert skill_md.is_file(), f"Missing workspace skill file: {skill_md}"
        content = skill_md.read_text(encoding="utf-8")
        assert "\ufffd" not in content, f"Replacement character U+FFFD found in {skill_md}"
        assert not any(ord(ch) < 32 and ch not in ("\n", "\r", "\t") for ch in content), (
            f"Control character found in {skill_md}"
        )
        assert content.startswith("---\n"), f"Skill missing YAML frontmatter start: {skill_md}"
        fm_end = content.find("\n---\n", 4)
        assert fm_end > 4, f"Skill missing YAML frontmatter closing delimiter: {skill_md}"
        frontmatter = content[4:fm_end]
        assert f"name: {skill_name}" in frontmatter
        assert "description:" in frontmatter


@pytest.mark.skipif(os.name != "nt", reason="Full WiX v5 MSI build & ICE validation test requires Windows")
def test_full_msi_build_ice_validation_and_fast_tables_when_wix_available(tmp_path: Path) -> None:
    import json
    import time

    mod = _load_build_msi()
    try:
        mod.resolve_wix_exe()
    except RuntimeError:
        pytest.skip("WiX Toolset v5 ('wix.exe') not installed in this local environment")

    lean_bin = ROOT_DIR / "lean_validator" / ".lake" / "build" / "bin" / "buildercost_validator.exe"
    if not lean_bin.is_file() or not (ROOT_DIR / "frontend" / "node_modules" / "express").is_dir():
        pytest.skip("Prebuilt Lean binary or frontend/node_modules not present locally")

    out_dir = tmp_path / "msi-out"
    t0 = time.monotonic()
    msi_path, sha_path, manifest_path = mod.build_msi(
        version=mod.DEFAULT_VERSION,
        output_dir=out_dir,
        skip_lean_build=True,
        skip_npm_install=True,
        allow_unsigned=True,
        skip_ice_validation=False,
    )
    elapsed = time.monotonic() - t0

    assert msi_path.is_file() and msi_path.stat().st_size > 1_000_000
    assert sha_path.is_file()
    assert manifest_path.is_file()
    assert elapsed < 120.0, f"MSI build + ICE validation took too long ({elapsed:.1f}s)"

    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    assert manifest["ice_validation"]["executed"] is True
    assert manifest["ice_validation"]["error_count"] == 0
    assert manifest["total_files"] == manifest["msi_file_table_rows"]
    assert manifest["total_files"] <= 380, (
        f"Staged MSI file count regressed ({manifest['total_files']} > 380; baseline before pruning was 552); check node_modules pruning!"
    )
    assert manifest["windows_service"]["uac_auto_elevation"] is True
    assert (manifest["windows_service"]["fast_install_flags"] & 1) != 0
    assert manifest["msi_size_bytes"] < 45 * 1024 * 1024, (
        f"MSI unexpectedly bloated ({manifest['msi_size_bytes'] / (1024 * 1024):.1f} MB)"
    )
