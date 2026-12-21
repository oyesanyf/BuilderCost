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


def test_product_wxs_uses_explicit_groups_remember_property_and_upgrade_settings() -> None:
    wxs_path = ROOT_DIR / "installer" / "Product.wxs"
    tree = ET.parse(wxs_path)
    root = tree.getroot()

    pkg = root.find(f"{WIX_NS}Package")
    assert pkg is not None
    assert pkg.attrib["Scope"] == "perUser"
    assert pkg.attrib["Language"] == "1033"
    assert pkg.attrib["Compressed"] == "yes"

    upgrade = pkg.find(f"{WIX_NS}MajorUpgrade")
    assert upgrade is not None
    assert upgrade.attrib.get("AllowSameVersionUpgrades") == "yes"

    # Wildcard <Files Include="..."/> must NOT exist (caused 722 ICE38/ICE64 errors)
    assert root.findall(f".//{WIX_NS}Files") == []

    # Feature must include explicit file, cleanup, and shortcut ComponentGroups
    refs = {el.attrib["Id"] for el in root.findall(f".//{WIX_NS}ComponentGroupRef")}
    assert {"StagedApplicationFiles", "StagedDirectoryCleanup", "ApplicationShortcuts"}.issubset(refs)

    # ARPINSTALLLOCATION + WiX Remember Property Pattern for custom INSTALLFOLDER repair/uninstall/upgrade
    set_props = {el.attrib["Id"]: el for el in root.findall(f".//{WIX_NS}SetProperty")}
    assert set_props["ARPINSTALLLOCATION"].attrib.get("Value") == "[INSTALLFOLDER]"
    assert set_props["INSTALLFOLDER"].attrib.get("Value") == "[REMEMBERED_INSTALLFOLDER]"
    assert "NOT INSTALLFOLDER" in (set_props["INSTALLFOLDER"].attrib.get("Condition") or "")

    reg_searches = root.findall(f".//{WIX_NS}Property[@Id='REMEMBERED_INSTALLFOLDER']/{WIX_NS}RegistrySearch")
    assert len(reg_searches) == 1
    assert reg_searches[0].attrib["Root"] == "HKCU"
    assert reg_searches[0].attrib["Name"] == "InstallFolder"

    reg_vals = {
        el.attrib.get("Name"): el.attrib
        for el in root.findall(f".//{WIX_NS}ComponentGroup[@Id='ApplicationShortcuts']//{WIX_NS}RegistryValue")
    }
    assert "InstallFolder" in reg_vals
    assert reg_vals["InstallFolder"]["Value"] == "[INSTALLFOLDER]"
    assert reg_vals["InstallFolder"]["KeyPath"] == "yes"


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

    # Create a tiny dummy validator binary so test runs cleanly on both Linux CI and Windows
    dummy_lean = tmp_path / "buildercost_validator.exe"
    dummy_lean.write_bytes(b"MZ-test-lean-validator")

    stage_dir = tmp_path / "stage"
    has_node_modules = (ROOT_DIR / "frontend" / "node_modules" / "express").is_dir()
    mod.stage_payload(
        repo_root=ROOT_DIR,
        stage_dir=stage_dir,
        lean_bin=dummy_lean,
        require_lean_bin=True,
        require_node_modules=has_node_modules,
    )

    counts = mod.verify_staged_payload(
        stage_dir,
        repo_root=ROOT_DIR,
        require_lean_bin=True,
        require_node_modules=has_node_modules,
    )
    assert counts["total_files"] >= 40
    # Previously missed Lean root module must be staged!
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

    # Parse and verify every single ICE38 and ICE64 invariant in the generated XML
    tree = ET.parse(wxs_a)
    root = tree.getroot()
    assert root.findall(f".//{WIX_NS}Files") == []

    # Check Directory tree
    declared_dirs = {el.attrib["Id"] for el in root.findall(f".//{WIX_NS}Directory")}
    assert len(declared_dirs) == len(dirs_a)
    for d_id in declared_dirs:
        assert MSI_IDENT_RE.match(d_id), f"Invalid MSI Directory Id: {d_id}"

    # Check StagedApplicationFiles: 1:1 count, every Component has HKCU KeyPath (ICE38)
    cg_files = root.find(f".//{WIX_NS}ComponentGroup[@Id='StagedApplicationFiles']")
    assert cg_files is not None
    components = cg_files.findall(f"{WIX_NS}Component")
    assert len(components) == len(files_a) == counts["total_files"]

    seen_comp_ids: set[str] = set()
    seen_file_ids: set[str] = set()
    seen_guids: set[str] = set()
    seen_reg_names: set[str] = set()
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
        reg_els = comp.findall(f"{WIX_NS}RegistryValue")
        assert len(file_els) == 1
        assert len(reg_els) == 1

        fid = file_els[0].attrib["Id"]
        assert MSI_IDENT_RE.match(fid)
        assert fid not in seen_file_ids
        assert file_els[0].attrib.get("KeyPath") == "no"
        assert file_els[0].attrib["Source"].startswith("!(bindpath.StageDir)\\")
        seen_file_ids.add(fid)

        reg = reg_els[0]
        assert reg.attrib["Root"] == "HKCU"
        assert reg.attrib["KeyPath"] == "yes"
        assert reg.attrib["Name"] not in seen_reg_names
        seen_reg_names.add(reg.attrib["Name"])

    # Check StagedDirectoryCleanup: RemoveFolder for ProgramsLocalFolder, INSTALLFOLDER & every subdir (ICE64)
    cg_cleanup = root.find(f".//{WIX_NS}ComponentGroup[@Id='StagedDirectoryCleanup']")
    assert cg_cleanup is not None
    cleanup_comp = cg_cleanup.find(f"{WIX_NS}Component")
    assert cleanup_comp is not None
    cleanup_reg = cleanup_comp.find(f"{WIX_NS}RegistryValue")
    assert cleanup_reg is not None and cleanup_reg.attrib["Root"] == "HKCU" and cleanup_reg.attrib["KeyPath"] == "yes"

    removed_dirs = {el.attrib["Directory"] for el in cleanup_comp.findall(f"{WIX_NS}RemoveFolder")}
    expected_removed = {"ProgramsLocalFolder", "INSTALLFOLDER"} | declared_dirs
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
    stage_dir = tmp_path / "stage"
    mod.stage_payload(
        repo_root=ROOT_DIR,
        stage_dir=stage_dir,
        lean_bin=dummy_lean,
        require_lean_bin=True,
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
            require_node_modules=False,
        )


def test_verify_staged_payload_rejects_ghost_empty_directory(tmp_path: Path) -> None:
    mod = _load_build_msi()
    dummy_lean = tmp_path / "buildercost_validator.exe"
    dummy_lean.write_bytes(b"MZ-test")
    stage_dir = tmp_path / "stage"
    mod.stage_payload(
        repo_root=ROOT_DIR,
        stage_dir=stage_dir,
        lean_bin=dummy_lean,
        require_lean_bin=True,
        require_node_modules=False,
    )
    (stage_dir / "frontend" / "empty_ghost_dir").mkdir(parents=True, exist_ok=True)

    with pytest.raises(RuntimeError, match="empty directories"):
        mod.verify_staged_payload(
            stage_dir,
            repo_root=ROOT_DIR,
            require_lean_bin=True,
            require_node_modules=False,
        )


def test_verify_blank_secret_defaults_rejects_non_blank_env_example(tmp_path: Path) -> None:
    mod = _load_build_msi()
    dummy_lean = tmp_path / "buildercost_validator.exe"
    dummy_lean.write_bytes(b"MZ-test")
    stage_dir = tmp_path / "stage"
    mod.stage_payload(
        repo_root=ROOT_DIR,
        stage_dir=stage_dir,
        lean_bin=dummy_lean,
        require_lean_bin=True,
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
    stage_dir = tmp_path / "stage"
    mod.stage_payload(
        repo_root=ROOT_DIR,
        stage_dir=stage_dir,
        lean_bin=dummy_lean,
        require_lean_bin=True,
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
