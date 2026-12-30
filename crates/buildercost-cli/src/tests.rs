use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{Duration as ChronoDuration, Utc};

use crate::autoresearch_cmd::{
    append_results_tsv, is_ignored_results_artifact, parse_and_validate_single_file_git_status,
    parse_best_keep_loss_from_tsv, parse_eval_split, parse_eval_target, sanitize_tsv_field,
    validate_editable_target_path, validate_ratchet_branch, ResultsTsvRow, ALLOWED_EDIT_TARGETS,
};
use crate::github::detect_repo_root;
use crate::msi_build::{stage_payload, verify_staged_payload};
use crate::release_msi::build_release_notes;
use crate::secrets::verify_blank_secret_defaults;
use crate::wix_util::{
    build_trusted_signing_metadata_json, decode_base64, deterministic_guid, deterministic_id,
    generate_service_rc_source, generate_wix_payload_fragment, is_fatal_non_tsa_signtool_error,
    is_forbidden_staged_dirname, is_forbidden_staged_filename, normalize_thumbprint,
    parse_wix_ice_output, sha1_digest, validate_authenticode_info,
    validate_authenticode_info_strict, AuthenticodeInfo, TrustedSigningConfig,
    SERVICE_COMPONENT_ID, SERVICE_EXE_NAME, SERVICE_FILE_ID,
};

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "{prefix}_{}_{}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_file_tree(base: &Path, rel: &str, content: &[u8]) {
    let full = base.join(rel);
    if let Some(p) = full.parent() {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(full, content).unwrap();
}

#[test]
fn real_repo_blank_secret_defaults_pass() {
    let root = detect_repo_root();
    let checked = verify_blank_secret_defaults(&root, None)
        .expect("Real repository config.rs and backend/.env.example must pass blank secret audit");
    assert!(checked.len() >= 24);
    assert!(checked.contains(&"openai_api_key".to_string()));
    assert!(checked.contains(&"onebuild_api_key".to_string()));
}

#[test]
fn verify_blank_secrets_rejects_non_blank_and_dynamic_secret_fields() {
    let root = detect_repo_root();
    let real_cfg = fs::read_to_string(
        root.join("crates")
            .join("buildercost-core")
            .join("src")
            .join("config.rs"),
    )
    .unwrap();
    let real_env = fs::read_to_string(root.join("backend").join(".env.example")).unwrap();

    // Case 1: non-blank known secret in config.rs
    let tmp1 = unique_temp_dir("bc_cli_sec_nonblank");
    let bad_cfg = real_cfg.replacen(
        "openai_api_key: String::new(),",
        "openai_api_key: \"sk-leaked-secret\".to_string(),",
        1,
    );
    write_file_tree(&tmp1, "crates/buildercost-core/src/config.rs", bad_cfg.as_bytes());
    write_file_tree(&tmp1, "backend/.env.example", real_env.as_bytes());
    let err1 = verify_blank_secret_defaults(&tmp1, None).unwrap_err().to_string();
    assert!(err1.contains("openai_api_key"), "Expected openai_api_key failure, got: {err1}");
    let _ = fs::remove_dir_all(&tmp1);

    // Case 2: dynamically discovered *token* / *password* field with non-blank default
    let tmp2 = unique_temp_dir("bc_cli_sec_dyn");
    let dyn_cfg = real_cfg
        .replacen(
            "pub onebuild_api_key: String,",
            "pub onebuild_api_key: String,\n    pub custom_vendor_token: String,",
            1,
        )
        .replacen(
            "onebuild_api_key: String::new(),",
            "onebuild_api_key: String::new(),\n            custom_vendor_token: \"tok-123\".to_string(),",
            1,
        );
    let dyn_env = format!("{real_env}\nCUSTOM_VENDOR_TOKEN=\n");
    write_file_tree(&tmp2, "crates/buildercost-core/src/config.rs", dyn_cfg.as_bytes());
    write_file_tree(&tmp2, "backend/.env.example", dyn_env.as_bytes());
    let err2 = verify_blank_secret_defaults(&tmp2, None).unwrap_err().to_string();
    assert!(
        err2.contains("custom_vendor_token"),
        "Expected dynamic field failure, got: {err2}"
    );
    let _ = fs::remove_dir_all(&tmp2);

    // Case 3: non-blank secret in .env.example
    let tmp3 = unique_temp_dir("bc_cli_sec_env");
    let bad_env = real_env.replacen("GEMINI_API_KEY=", "GEMINI_API_KEY=AIzaSyFakeSecret", 1);
    write_file_tree(&tmp3, "crates/buildercost-core/src/config.rs", real_cfg.as_bytes());
    write_file_tree(&tmp3, "backend/.env.example", bad_env.as_bytes());
    let err3 = verify_blank_secret_defaults(&tmp3, None).unwrap_err().to_string();
    assert!(
        err3.contains("GEMINI_API_KEY"),
        "Expected GEMINI_API_KEY failure in .env.example, got: {err3}"
    );
    let _ = fs::remove_dir_all(&tmp3);
}

fn create_synthetic_rust_repo(root: &Path) {
    let real_root = detect_repo_root();
    let real_cfg = fs::read(
        real_root
            .join("crates")
            .join("buildercost-core")
            .join("src")
            .join("config.rs"),
    )
    .unwrap();
    let real_env = fs::read(real_root.join("backend").join(".env.example")).unwrap();

    write_file_tree(root, "crates/buildercost-core/src/config.rs", &real_cfg);
    write_file_tree(root, "backend/.env.example", &real_env);
    // Add legacy Python/Node/C# files in repo root to prove stage_payload excludes ALL of them!
    write_file_tree(root, "backend/app/main.py", b"print('legacy')\n");
    write_file_tree(root, "backend/requirements.txt", b"fastapi\n");
    write_file_tree(root, "frontend/server.js", b"console.log('legacy');\n");
    write_file_tree(root, "frontend/node_modules/express/package.json", b"{}");
    write_file_tree(root, "start.py", b"print('legacy')\n");

    write_file_tree(root, "README.md", b"# BuilderCost Studio\n");
    write_file_tree(root, "SECURITY.md", b"# Security\n");
    write_file_tree(root, "docs/GUIDE.md", b"# Guide\n");
    write_file_tree(root, "frontend/public/index.html", b"<html></html>");
    write_file_tree(root, "frontend/public/app.js", b"console.log('ok');");
    write_file_tree(root, "frontend/public/styles.css", b"body {}");
    write_file_tree(root, "frontend/public/favicon.ico", b"\x00\x00\x01\x00");
    write_file_tree(root, "lean_validator/lean-toolchain", b"leanprover/lean4:v4.36.0\n");
    write_file_tree(root, "lean_validator/lakefile.toml", b"name = \"buildercost_validator\"\n");
    write_file_tree(root, "lean_validator/lake-manifest.json", b"{}\n");
    write_file_tree(root, "lean_validator/BuilderCost.lean", b"import BuilderCost.Validator\n");
    write_file_tree(root, "lean_validator/Main.lean", b"def main : IO Unit := pure ()\n");
    write_file_tree(root, "lean_validator/BuilderCost/Validator.lean", b"def ok : Bool := true\n");
    write_file_tree(
        root,
        "lean_validator/.lake/build/bin/buildercost_validator.exe",
        b"MZ-stub-lean",
    );
    write_file_tree(root, "dist/service-bin/BuilderCostService.exe", b"MZ-stub-svc");
}

#[test]
fn stage_payload_is_all_rust_zero_python_zero_node_and_passes_audit() {
    let tmp = unique_temp_dir("bc_cli_stage_clean");
    let repo = tmp.join("repo");
    let stage = tmp.join("stage");
    create_synthetic_rust_repo(&repo);

    stage_payload(&repo, &stage, None, None, true, true).expect("stage_payload should succeed");
    let counts = verify_staged_payload(&stage, &repo, true, true)
        .expect("verify_staged_payload should pass on clean all-Rust stage");
    assert!(counts.total_files >= 13);
    assert!(!stage.join("backend/app").exists());
    assert!(!stage.join("backend/requirements.txt").exists());
    assert!(!stage.join("frontend/server.js").exists());
    assert!(!stage.join("frontend/node_modules").exists());
    assert!(!stage.join("start.py").exists());

    // Inject forbidden .py file -> fail closed
    write_file_tree(&stage, "docs/sneaky.py", b"import os\n");
    let err_py = verify_staged_payload(&stage, &repo, true, true).unwrap_err().to_string();
    assert!(err_py.contains("forbidden"), "Expected forbidden error for .py: {err_py}");
    fs::remove_file(stage.join("docs/sneaky.py")).unwrap();

    // Inject ghost empty directory -> fail closed
    fs::create_dir_all(stage.join("docs/ghost_empty_dir")).unwrap();
    let err_empty = verify_staged_payload(&stage, &repo, true, true).unwrap_err().to_string();
    assert!(err_empty.contains("ghost empty"), "Expected ghost empty dir error: {err_empty}");
    fs::remove_dir(stage.join("docs/ghost_empty_dir")).unwrap();

    // Inject .env -> fail closed
    write_file_tree(&stage, "backend/.env", b"OPENAI_API_KEY=bad\n");
    let err_env = verify_staged_payload(&stage, &repo, true, true).unwrap_err().to_string();
    assert!(err_env.contains("forbidden"), "Expected forbidden error for .env: {err_env}");

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn forbidden_filename_and_dirname_filters_cover_all_unsafe_types() {
    assert!(!is_forbidden_staged_filename(".env.example", &[], &[]));
    assert!(is_forbidden_staged_filename(".env", &[], &[]));
    assert!(is_forbidden_staged_filename(".env.local", &[], &[]));
    assert!(is_forbidden_staged_filename(".env.production", &[], &[]));
    assert!(is_forbidden_staged_filename("buildercost.db", &[], &[]));
    assert!(is_forbidden_staged_filename("buildercost.db-wal", &[], &[]));
    assert!(is_forbidden_staged_filename("codesign.pfx", &[], &[]));
    assert!(is_forbidden_staged_filename("private.key", &[], &[]));
    assert!(is_forbidden_staged_filename("cert.pem", &[], &[]));
    assert!(is_forbidden_staged_filename("module.pyc", &[], &[]));
    assert!(is_forbidden_staged_filename("service.log", &[], &[]));
    assert!(is_forbidden_staged_filename("main.py", &[], &[]));
    assert!(is_forbidden_staged_filename("Launch.cmd", &[], &[]));
    assert!(is_forbidden_staged_filename("start.ps1", &[], &[]));
    assert!(is_forbidden_staged_filename("BuilderCostService.cs", &[], &[]));
    assert!(!is_forbidden_staged_filename("BuilderCostService.exe", &[], &[]));
    assert!(!is_forbidden_staged_filename("index.html", &[], &[]));

    assert!(is_forbidden_staged_dirname("__pycache__", &[]));
    assert!(is_forbidden_staged_dirname(".venv", &[]));
    assert!(is_forbidden_staged_dirname(".git", &[]));
    assert!(is_forbidden_staged_dirname(".pytest_cache", &[]));
    assert!(is_forbidden_staged_dirname("node_modules", &[]));
    assert!(!is_forbidden_staged_dirname("public", &[]));
}

#[test]
fn sha1_and_deterministic_wix_ids_and_xml_fragment_are_stable() {
    // Official FIPS 180-4 / RFC 3174 SHA-1 vectors
    assert_eq!(
        hex::encode(sha1_digest(b"")),
        "da39a3ee5e6b4b0d3255bfef95601890afd80709"
    );
    assert_eq!(
        hex::encode(sha1_digest(b"abc")),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    assert_eq!(
        hex::encode(sha1_digest(
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
        )),
        "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
    );

    // RFC 4122 UUIDv5 vector: NAMESPACE_DNS ("6ba7b810-9dad-11d1-80b4-00c04fd430c8") + "python.org"
    let ns_dns = [
        0x6b, 0xa7, 0xb8, 0x10, 0x9d, 0xad, 0x11, 0xd1, 0x80, 0xb4, 0x00, 0xc0, 0x4f, 0xd4, 0x30,
        0xc8,
    ];
    assert_eq!(
        crate::wix_util::uuidv5_upper(&ns_dns, b"python.org"),
        "886313E1-3B8A-5372-9B90-0C9AEE199E5D"
    );

    let id1 = deterministic_id("Fil", "frontend/public/app.js");
    let id2 = deterministic_id("Fil", "FRONTEND/PUBLIC/APP.JS");
    assert_eq!(id1, id2);
    assert!(id1.len() <= 72);
    assert_eq!(
        deterministic_guid("frontend/public/app.js"),
        deterministic_guid("FRONTEND/PUBLIC/APP.JS")
    );

    let tmp = unique_temp_dir("bc_cli_wxs");
    let repo = tmp.join("repo");
    let stage = tmp.join("stage");
    let wxs1 = tmp.join("gen1.wxs");
    let wxs2 = tmp.join("gen2.wxs");
    create_synthetic_rust_repo(&repo);
    stage_payload(&repo, &stage, None, None, true, true).unwrap();

    let (dirs1, files1) = generate_wix_payload_fragment(&stage, &wxs1).unwrap();
    let (dirs2, files2) = generate_wix_payload_fragment(&stage, &wxs2).unwrap();
    assert_eq!(dirs1, dirs2);
    assert_eq!(files1, files2);

    let xml1 = fs::read_to_string(&wxs1).unwrap();
    let xml2 = fs::read_to_string(&wxs2).unwrap();
    assert_eq!(xml1, xml2, "GeneratedPayload.wxs must be byte-for-byte deterministic");
    assert!(xml1.contains("<DirectoryRef Id=\"INSTALLFOLDER\">"));
    assert!(xml1.contains("<ComponentGroup Id=\"StagedApplicationFiles\">"));
    assert!(xml1.contains("<ComponentGroup Id=\"StagedDirectoryCleanup\">"));
    assert!(xml1.contains("<RemoveFolder Id=\"Rem_INSTALLFOLDER\" Directory=\"INSTALLFOLDER\" On=\"uninstall\" />"));
    assert!(xml1.contains("Name=\"DirectoriesInstalled\""));
    // BuilderCostService.exe is owned by Product.wxs BuilderCostServiceComponent, NOT duplicated in StagedApplicationFiles
    assert!(!xml1.contains(SERVICE_FILE_ID));
    let svc_entry = files1
        .iter()
        .find(|f| f.rel_posix == SERVICE_EXE_NAME)
        .expect("BuilderCostService.exe must still be tracked in file_entries");
    assert_eq!(svc_entry.component_id, SERVICE_COMPONENT_ID);
    assert_eq!(svc_entry.file_id, SERVICE_FILE_ID);

    // Every generated ID is unique and <= 72 chars
    let mut ids = HashSet::new();
    for d in &dirs1 {
        assert!(ids.insert(deterministic_id("Dir", d)));
        assert!(ids.insert(deterministic_id("Rem", d)));
    }
    for f in &files1 {
        assert!(f.component_id.len() <= 72);
        assert!(f.file_id.len() <= 72);
        assert!(ids.insert(f.component_id.clone()));
        assert!(ids.insert(f.file_id.clone()));
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn parse_wix_ice_output_is_fail_closed() {
    let (errs, warns) = parse_wix_ice_output(
        0,
        "ICE64: warning LGHT1076: Folder will not be removed.\nAll checks clean.\n",
        "",
    )
    .expect("Warnings alone with rc=0 should pass");
    assert_eq!(errs, 0);
    assert_eq!(warns.len(), 1);

    let err_ice = parse_wix_ice_output(
        0,
        "BuilderCost.msi : error ICE03 : Invalid identifier\n",
        "",
    )
    .unwrap_err()
    .to_string();
    assert!(err_ice.contains("ICE validation FAILED"));

    let err_rc = parse_wix_ice_output(1, "", "fatal failure").unwrap_err().to_string();
    assert!(err_rc.contains("non-zero code 1"));
}

#[test]
fn validate_authenticode_info_enforces_strict_allowlist() {
    let now = Utc::now();
    let base_info = AuthenticodeInfo {
        status: "Valid".to_string(),
        status_message: "Signature verified.".to_string(),
        signature_type: "Authenticode".to_string(),
        signer_thumbprint: "0123456789ABCDEF0123456789ABCDEF01234567".to_string(),
        signer_subject: "CN=BuilderCost Studio".to_string(),
        signer_not_before_utc: (now - ChronoDuration::days(1)).to_rfc3339(),
        signer_not_after_utc: (now + ChronoDuration::days(365)).to_rfc3339(),
        has_code_signing_eku: true,
        timestamper_subject: String::new(),
    };

    validate_authenticode_info(
        &base_info,
        "BuilderCostService.exe",
        Some("0123456789abcdef0123456789abcdef01234567"),
        Some(now),
    )
    .expect("Valid Authenticode signature must pass");

    // Self-signed untrusted root UnknownError is allowed
    let mut self_signed = base_info.clone();
    self_signed.status = "UnknownError".to_string();
    self_signed.status_message =
        "A certificate chain processed, but terminated in a root certificate which is not trusted by the trust provider (0x800b0109)."
            .to_string();
    validate_authenticode_info(&self_signed, "BuilderCostService.exe", None, Some(now))
        .expect("Self-signed 0x800b0109 UnknownError should pass");

    // Other UnknownError must fail closed
    let mut bad_unknown = base_info.clone();
    bad_unknown.status = "UnknownError".to_string();
    bad_unknown.status_message = "Timestamp signature invalid".to_string();
    assert!(validate_authenticode_info(&bad_unknown, "test.msi", None, Some(now)).is_err());

    // HashMismatch must fail closed
    let mut hash_mismatch = base_info.clone();
    hash_mismatch.status = "HashMismatch".to_string();
    assert!(validate_authenticode_info(&hash_mismatch, "test.msi", None, Some(now)).is_err());

    // Missing EKU must fail closed
    let mut no_eku = base_info.clone();
    no_eku.has_code_signing_eku = false;
    assert!(validate_authenticode_info(&no_eku, "test.msi", None, Some(now)).is_err());

    // Expired cert must fail closed
    let mut expired = base_info.clone();
    expired.signer_not_after_utc = (now - ChronoDuration::hours(1)).to_rfc3339();
    assert!(validate_authenticode_info(&expired, "test.msi", None, Some(now)).is_err());

    // Thumbprint mismatch must fail closed
    assert!(
        validate_authenticode_info(
            &base_info,
            "test.msi",
            Some("FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF"),
            Some(now)
        )
        .is_err()
    );
}

#[test]
fn normalize_thumbprint_handles_colons_spaces_and_unicode_cf() {
    let raw = "\u{200E}ab:cd:ef:01 23-45-67-89-ab-cd-ef-01-23-45-67-89-ab-cd-ef-01\u{FEFF}";
    assert_eq!(
        normalize_thumbprint(raw).unwrap(),
        "ABCDEF0123456789ABCDEF0123456789ABCDEF01"
    );
    assert_eq!(normalize_thumbprint("   ").unwrap(), "");
    assert!(normalize_thumbprint("1234").is_err());
    assert!(normalize_thumbprint("ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ").is_err());
}

#[test]
fn base64_and_signtool_fatal_classifier_and_release_notes_work() {
    assert_eq!(decode_base64("").unwrap(), b"");
    assert_eq!(decode_base64("Zg==").unwrap(), b"f");
    assert_eq!(decode_base64("Zm8=").unwrap(), b"fo");
    assert_eq!(decode_base64("Zm9v").unwrap(), b"foo");
    assert_eq!(decode_base64("Zm9vYmFy\n").unwrap(), b"foobar");
    assert!(decode_base64("abc").is_err());

    assert!(is_fatal_non_tsa_signtool_error(
        "SignTool Error: The specified PFX password is not correct. (0x80070056)"
    ));
    assert!(!is_fatal_non_tsa_signtool_error(
        "SignTool Error: The timestamp server could not be reached."
    ));

    let notes = build_release_notes(
        "v1.2.4",
        "BuilderCostStudio-1.2.4-x64.msi",
        24.5,
        "deadbeef",
        Some("BuilderCostStudio-1.2.4-x64.manifest.json"),
        Some("BuilderCostStudio-CodeSigning.cer"),
    );
    assert!(notes.contains("100% native **Rust Windows Service**"));
    assert!(!notes.contains("FastAPI"));
    assert!(!notes.contains("node_modules"));
    assert!(!notes.contains("Venv"));
}

#[test]
fn cli_crate_contains_zero_raw_command_new_calls() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let src_dir = manifest_dir.join("src");
    let needle = ["Command", "::new"].concat();
    for entry in fs::read_dir(&src_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            let content = fs::read_to_string(&path).unwrap();
            assert!(
                !content.contains(&needle),
                "Forbidden raw Command constructor in {}",
                path.display()
            );
        }
    }
}

fn decode_xml_entities(raw: &str) -> String {
    raw.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn parse_xml_attributes(tag_inner: &str) -> BTreeMap<String, String> {
    let mut attrs = BTreeMap::new();
    let bytes = tag_inner.as_bytes();
    let mut i = 0usize;
    // Skip tag name
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        if key_start == i {
            break;
        }
        let key = &tag_inner[key_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
            let quote = bytes[i];
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let val = decode_xml_entities(&tag_inner[val_start..i]);
            attrs.insert(key.to_string(), val);
            if i < bytes.len() {
                i += 1;
            }
        }
    }
    attrs
}

fn extract_xml_tag_attrs(xml: &str, tag_name: &str) -> Vec<BTreeMap<String, String>> {
    let mut out = Vec::new();
    let open_prefix = format!("<{tag_name}");
    let mut pos = 0usize;
    while let Some(rel) = xml[pos..].find(&open_prefix) {
        let start = pos + rel;
        let after_name = start + open_prefix.len();
        if let Some(&next_b) = xml.as_bytes().get(after_name) {
            if !next_b.is_ascii_whitespace() && next_b != b'>' && next_b != b'/' {
                pos = after_name;
                continue;
            }
        }
        // Scan to matching '>' respecting quotes
        let bytes = xml.as_bytes();
        let mut i = start + 1;
        let mut in_quote: Option<u8> = None;
        while i < bytes.len() {
            match in_quote {
                Some(q) if bytes[i] == q => in_quote = None,
                Some(_) => {}
                None if bytes[i] == b'"' || bytes[i] == b'\'' => in_quote = Some(bytes[i]),
                None if bytes[i] == b'>' => break,
                None => {}
            }
            i += 1;
        }
        let inner = &xml[start + 1..i];
        out.push(parse_xml_attributes(inner));
        pos = (i + 1).min(xml.len());
    }
    out
}

fn extract_xml_section<'a>(xml: &'a str, tag_name: &str, id_attr: Option<&str>) -> &'a str {
    let open_prefix = format!("<{tag_name}");
    let close_tag = format!("</{tag_name}>");
    let mut pos = 0usize;
    while let Some(rel) = xml[pos..].find(&open_prefix) {
        let start = pos + rel;
        let after_name = start + open_prefix.len();
        if let Some(&next_b) = xml.as_bytes().get(after_name) {
            if !next_b.is_ascii_whitespace() && next_b != b'>' {
                pos = after_name;
                continue;
            }
        }
        let end_open = start + xml[start..].find('>').expect("unclosed open tag");
        let open_inner = &xml[start + 1..end_open];
        if open_inner.trim_end().ends_with('/') {
            pos = end_open + 1;
            continue;
        }
        let attrs = parse_xml_attributes(open_inner);
        let matches_id = id_attr.is_none_or(|want| attrs.get("Id").map(String::as_str) == Some(want));
        if matches_id {
            let end_close = xml[end_open..].find(&close_tag).expect("unclosed section");
            return &xml[start..end_open + end_close + close_tag.len()];
        }
        pos = end_open + 1;
    }
    panic!("Expected XML section <{tag_name} Id={id_attr:?}>");
}

#[test]
fn product_wxs_registers_windows_service_shortcuts_and_fast_install_invariants() {
    let root = detect_repo_root();
    let wxs_path = root.join("installer").join("Product.wxs");
    let wxs = fs::read_to_string(&wxs_path).expect("Product.wxs must exist");

    let pkgs = extract_xml_tag_attrs(&wxs, "Package");
    assert_eq!(pkgs.len(), 1);
    assert_eq!(pkgs[0].get("Scope").map(String::as_str), Some("perMachine"));
    assert_eq!(pkgs[0].get("Language").map(String::as_str), Some("1033"));
    assert_eq!(pkgs[0].get("Compressed").map(String::as_str), Some("yes"));

    let upgrades = extract_xml_tag_attrs(&wxs, "MajorUpgrade");
    assert_eq!(upgrades.len(), 1);
    assert_eq!(
        upgrades[0].get("AllowSameVersionUpgrades").map(String::as_str),
        Some("yes")
    );

    // Wildcard <Files Include="..."/> and <Environment> must NEVER exist
    assert!(extract_xml_tag_attrs(&wxs, "Files").is_empty());
    assert!(extract_xml_tag_attrs(&wxs, "Environment").is_empty());
    assert!(extract_xml_tag_attrs(&wxs, "Launch").is_empty());

    let refs: HashSet<String> = extract_xml_tag_attrs(&wxs, "ComponentGroupRef")
        .into_iter()
        .filter_map(|a| a.get("Id").cloned())
        .collect();
    for required in [
        "BuilderCostWindowsServiceGroup",
        "StagedApplicationFiles",
        "StagedDirectoryCleanup",
        "ApplicationShortcuts",
    ] {
        assert!(refs.contains(required), "Missing ComponentGroupRef {required}");
    }

    let svc_installs = extract_xml_tag_attrs(&wxs, "ServiceInstall");
    assert_eq!(svc_installs.len(), 1);
    assert_eq!(
        svc_installs[0].get("Name").map(String::as_str),
        Some("BuilderCostStudio")
    );
    assert_eq!(
        svc_installs[0].get("DisplayName").map(String::as_str),
        Some("BuilderCost Studio")
    );
    assert_eq!(
        svc_installs[0].get("Type").map(String::as_str),
        Some("ownProcess")
    );
    assert_eq!(
        svc_installs[0].get("Start").map(String::as_str),
        Some("auto")
    );

    let svc_ctrls = extract_xml_tag_attrs(&wxs, "ServiceControl");
    assert_eq!(svc_ctrls.len(), 1);
    assert_eq!(
        svc_ctrls[0].get("Name").map(String::as_str),
        Some("BuilderCostStudio")
    );
    assert_eq!(svc_ctrls[0].get("Start").map(String::as_str), Some("install"));
    assert_eq!(svc_ctrls[0].get("Stop").map(String::as_str), Some("both"));
    assert_eq!(
        svc_ctrls[0].get("Remove").map(String::as_str),
        Some("uninstall")
    );
    assert_eq!(svc_ctrls[0].get("Wait").map(String::as_str), Some("yes"));

    let custom_actions = extract_xml_tag_attrs(&wxs, "CustomAction");
    let launch_ca = custom_actions
        .iter()
        .find(|a| a.get("Id").map(String::as_str) == Some("LaunchBrowserAfterInstall"))
        .expect("Missing LaunchBrowserAfterInstall CustomAction");
    assert_eq!(
        launch_ca.get("FileRef").map(String::as_str),
        Some("Fil_BuilderCostServiceExe")
    );
    assert!(launch_ca
        .get("ExeCommand")
        .is_some_and(|c| c.contains("--open-browser")));
    assert_eq!(
        launch_ca.get("Execute").map(String::as_str),
        Some("immediate")
    );
    assert_eq!(
        launch_ca.get("Return").map(String::as_str),
        Some("asyncNoWait")
    );

    let legacy_ca = custom_actions
        .iter()
        .find(|a| a.get("Id").map(String::as_str) == Some("UninstallLegacyPerUserMsi"))
        .expect("Missing UninstallLegacyPerUserMsi CustomAction");
    assert_eq!(
        legacy_ca.get("Execute").map(String::as_str),
        Some("firstSequence")
    );

    let ui_seq_xml = extract_xml_section(&wxs, "InstallUISequence", None);
    let ui_customs = extract_xml_tag_attrs(ui_seq_xml, "Custom");
    let ui_launch = ui_customs
        .iter()
        .find(|a| a.get("Action").map(String::as_str) == Some("LaunchBrowserAfterInstall"))
        .expect("Missing LaunchBrowserAfterInstall in InstallUISequence");
    assert_eq!(
        ui_launch.get("After").map(String::as_str),
        Some("ExecuteAction")
    );
    assert!(ui_launch
        .get("Condition")
        .is_some_and(|c| c.contains("UILevel >= 4")));

    let legacy_ui = ui_customs
        .iter()
        .find(|a| a.get("Action").map(String::as_str) == Some("UninstallLegacyPerUserMsi"))
        .expect("Missing UninstallLegacyPerUserMsi in InstallUISequence");
    assert_eq!(
        legacy_ui.get("After").map(String::as_str),
        Some("AppSearch")
    );
    assert!(legacy_ui
        .get("Condition")
        .is_some_and(|c| c.contains("NOT Installed") && c.contains("LEGACY_PER_USER_INSTALLFOLDER")));

    let exec_seq_xml = extract_xml_section(&wxs, "InstallExecuteSequence", None);
    let exec_customs = extract_xml_tag_attrs(exec_seq_xml, "Custom");
    let legacy_exec = exec_customs
        .iter()
        .find(|a| a.get("Action").map(String::as_str) == Some("UninstallLegacyPerUserMsi"))
        .expect("Missing UninstallLegacyPerUserMsi in InstallExecuteSequence");
    assert_eq!(
        legacy_exec.get("After").map(String::as_str),
        Some("AppSearch")
    );
    assert!(legacy_exec
        .get("Condition")
        .is_some_and(|c| c.contains("NOT Installed") && c.contains("LEGACY_PER_USER_INSTALLFOLDER")));
    let exec_launch = exec_customs
        .iter()
        .find(|a| a.get("Action").map(String::as_str) == Some("LaunchBrowserAfterInstall"))
        .expect("Missing LaunchBrowserAfterInstall in InstallExecuteSequence");
    assert_eq!(
        exec_launch.get("After").map(String::as_str),
        Some("InstallFinalize")
    );
    assert!(exec_launch
        .get("Condition")
        .is_some_and(|c| c.contains("UILevel = 3")));

    let media = extract_xml_tag_attrs(&wxs, "MediaTemplate");
    assert_eq!(media.len(), 1);
    assert_eq!(media[0].get("EmbedCab").map(String::as_str), Some("yes"));
    assert_eq!(
        media[0].get("CompressionLevel").map(String::as_str),
        Some("mszip")
    );

    let props: BTreeMap<String, String> = extract_xml_tag_attrs(&wxs, "Property")
        .into_iter()
        .filter_map(|a| Some((a.get("Id")?.clone(), a.get("Value").cloned().unwrap_or_default())))
        .collect();
    assert_eq!(props.get("MSIUSEREALADMINDETECTION").map(String::as_str), Some("1"));
    let fast_flags: u32 = props
        .get("MSIFASTINSTALL")
        .expect("Missing MSIFASTINSTALL")
        .parse()
        .expect("MSIFASTINSTALL must be integer");
    assert_ne!(fast_flags & 1, 0, "MSIFASTINSTALL bit 1 must be set");
    assert_ne!(fast_flags & 4, 0, "MSIFASTINSTALL bit 4 must be set");

    let wix_ui = extract_xml_tag_attrs(&wxs, "ui:WixUI");
    assert_eq!(wix_ui.len(), 1);
    assert!(matches!(
        wix_ui[0].get("Id").map(String::as_str),
        Some("WixUI_Minimal" | "WixUI_InstallDir")
    ));

    let legacy_sec = extract_xml_section(&wxs, "Property", Some("LEGACY_PER_USER_INSTALLFOLDER"));
    let legacy_search = extract_xml_tag_attrs(legacy_sec, "RegistrySearch");
    assert_eq!(legacy_search.len(), 1);
    assert_eq!(legacy_search[0].get("Root").map(String::as_str), Some("HKCU"));
    assert_eq!(
        legacy_search[0].get("Name").map(String::as_str),
        Some("InstallFolder")
    );

    let rem_sec = extract_xml_section(&wxs, "Property", Some("REMEMBERED_INSTALLFOLDER"));
    let rem_search = extract_xml_tag_attrs(rem_sec, "RegistrySearch");
    assert_eq!(rem_search.len(), 1);
    assert_eq!(rem_search[0].get("Root").map(String::as_str), Some("HKLM"));
    assert_eq!(
        rem_search[0].get("Name").map(String::as_str),
        Some("InstallFolder")
    );

    let set_props = extract_xml_tag_attrs(&wxs, "SetProperty");
    let arp_sp = set_props
        .iter()
        .find(|a| a.get("Id").map(String::as_str) == Some("ARPINSTALLLOCATION"))
        .expect("Missing ARPINSTALLLOCATION SetProperty");
    assert_eq!(
        arp_sp.get("Value").map(String::as_str),
        Some("[INSTALLFOLDER]")
    );
    let inst_sp = set_props
        .iter()
        .find(|a| a.get("Id").map(String::as_str) == Some("INSTALLFOLDER"))
        .expect("Missing INSTALLFOLDER SetProperty");
    assert_eq!(
        inst_sp.get("Value").map(String::as_str),
        Some("[REMEMBERED_INSTALLFOLDER]")
    );
    assert!(inst_sp
        .get("Condition")
        .is_some_and(|c| c.contains("NOT INSTALLFOLDER")));

    let rd_sp = set_props
        .iter()
        .find(|a| a.get("Id").map(String::as_str) == Some("ROOTDRIVE"))
        .expect("Missing ROOTDRIVE SetProperty (prevents CostInitialize drive-enumeration stall)");
    assert_eq!(
        rd_sp.get("Value").map(String::as_str),
        Some("[WindowsVolume]")
    );
    assert_eq!(
        rd_sp.get("Before").map(String::as_str),
        Some("CostInitialize")
    );
    assert_eq!(rd_sp.get("Sequence").map(String::as_str), Some("both"));
    assert_eq!(
        rd_sp.get("Condition").map(String::as_str),
        Some("NOT ROOTDRIVE")
    );

    let shortcuts_sec = extract_xml_section(&wxs, "ComponentGroup", Some("ApplicationShortcuts"));
    let reg_vals: BTreeMap<String, BTreeMap<String, String>> =
        extract_xml_tag_attrs(shortcuts_sec, "RegistryValue")
            .into_iter()
            .filter_map(|a| Some((a.get("Name")?.clone(), a)))
            .collect();
    let inst_reg = reg_vals.get("InstallFolder").expect("Missing HKLM InstallFolder");
    assert_eq!(inst_reg.get("Root").map(String::as_str), Some("HKLM"));
    assert_eq!(
        inst_reg.get("Value").map(String::as_str),
        Some("[INSTALLFOLDER]")
    );
    assert_eq!(inst_reg.get("KeyPath").map(String::as_str), Some("yes"));
    assert_eq!(
        reg_vals
            .get("ServiceName")
            .and_then(|r| r.get("Value"))
            .map(String::as_str),
        Some("BuilderCostStudio")
    );

    // Native Rust GUI-subsystem shortcut targets only (zero .cmd/.bat/.ps1!)
    let shortcuts = extract_xml_tag_attrs(shortcuts_sec, "Shortcut");
    for sc_id in ["StartMenuLaunchShortcut", "DesktopLaunchShortcut"] {
        let sc = shortcuts
            .iter()
            .find(|a| a.get("Id").map(String::as_str) == Some(sc_id))
            .unwrap_or_else(|| panic!("Missing Shortcut {sc_id}"));
        assert_eq!(
            sc.get("Target").map(String::as_str),
            Some("[INSTALLFOLDER]BuilderCostService.exe")
        );
        assert_eq!(
            sc.get("Arguments").map(String::as_str),
            Some("--launch-shortcut")
        );
        assert_eq!(
            sc.get("WorkingDirectory").map(String::as_str),
            Some("INSTALLFOLDER")
        );
        assert_eq!(
            sc.get("Icon").map(String::as_str),
            Some("BuilderCostIcon.ico")
        );
    }
    for sc in &shortcuts {
        let tgt = sc
            .get("Target")
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        assert!(
            !tgt.ends_with(".cmd") && !tgt.ends_with(".bat") && !tgt.ends_with(".ps1"),
            "Forbidden batch/script shortcut target in Product.wxs: {tgt}"
        );
    }
}

#[test]
fn lean_lakefile_enables_symbol_stripping_for_fast_msi() {
    let root = detect_repo_root();
    let lakefile = fs::read_to_string(root.join("lean_validator").join("lakefile.toml"))
        .expect("lean_validator/lakefile.toml must exist");
    assert!(lakefile.contains("name = \"buildercost_validator\""));
    let link_line = lakefile
        .lines()
        .find(|l| l.trim_start().starts_with("moreLinkArgs"))
        .expect("moreLinkArgs must be configured in lakefile.toml");
    assert!(
        link_line.contains("\"-s\""),
        "moreLinkArgs must include \"-s\" to strip dead COFF symbols: {link_line}"
    );
}

#[test]
fn workspace_skills_exist_with_valid_frontmatter_and_clean_utf8() {
    let root = detect_repo_root();
    let skills_root = root.join(".agents").join("skills");
    assert!(skills_root.is_dir(), "Missing {}", skills_root.display());

    for skill_name in [
        "buildercost-msi-fast-install",
        "buildercost-ollama-runner-health",
        "buildercost-estimation-and-lean4",
        "buildercost-test-and-ship",
        "buildercost-ui-zero-clipping",
    ] {
        let skill_md = skills_root.join(skill_name).join("SKILL.md");
        assert!(skill_md.is_file(), "Missing {}", skill_md.display());
        let raw = fs::read_to_string(&skill_md).unwrap();
        assert!(
            !raw.contains('\u{FFFD}'),
            "Replacement char U+FFFD found in {}",
            skill_md.display()
        );
        assert!(
            !raw.chars()
                .any(|ch| u32::from(ch) < 32 && ch != '\n' && ch != '\r' && ch != '\t'),
            "Control char found in {}",
            skill_md.display()
        );
        let normalized = raw.replace("\r\n", "\n");
        assert!(
            normalized.starts_with("---\n"),
            "Missing YAML frontmatter start in {}",
            skill_md.display()
        );
        let fm_end = normalized[4..]
            .find("\n---\n")
            .map(|idx| idx + 4)
            .expect("Missing YAML frontmatter closing delimiter");
        let frontmatter = &normalized[4..fm_end];
        assert!(frontmatter.contains(&format!("name: {skill_name}")));
        assert!(frontmatter.contains("description:"));
    }
}

#[test]
fn release_service_binary_uses_windows_gui_subsystem_when_present() {
    let root = detect_repo_root();
    let candidates = [
        root.join("target").join("release").join("BuilderCostService.exe"),
        root.join("dist").join("service-bin").join("BuilderCostService.exe"),
    ];
    let Some(exe_path) = candidates.into_iter().find(|p| p.is_file()) else {
        return;
    };
    let bytes = fs::read(&exe_path).unwrap();
    assert!(bytes.len() > 0x100, "PE binary too small: {}", exe_path.display());
    assert_eq!(&bytes[0..2], b"MZ", "Missing MZ header");
    let e_lfanew = u32::from_le_bytes([bytes[0x3C], bytes[0x3D], bytes[0x3E], bytes[0x3F]]) as usize;
    assert_eq!(&bytes[e_lfanew..e_lfanew + 4], b"PE\0\0", "Missing PE signature");
    let opt_off = e_lfanew + 24;
    let magic = u16::from_le_bytes([bytes[opt_off], bytes[opt_off + 1]]);
    assert!(
        magic == 0x010B || magic == 0x020B,
        "Unexpected PE optional header magic: 0x{magic:04X}"
    );
    let subsystem = u16::from_le_bytes([bytes[opt_off + 68], bytes[opt_off + 69]]);
    assert_eq!(
        subsystem, 2,
        "BuilderCostService.exe must use IMAGE_SUBSYSTEM_WINDOWS_GUI (2) to guarantee zero DOS console windows; got {subsystem}"
    );
}

#[test]
fn trusted_signing_metadata_json_and_strict_trusted_cert_gate_work() {
    let cfg = TrustedSigningConfig {
        endpoint: "https://eus.codesigning.azure.net/".to_string(),
        account_name: "buildercost-signing".to_string(),
        certificate_profile_name: "buildercost-public-trust".to_string(),
        dlib_path: PathBuf::from(r"C:\tools\Azure.CodeSigning.Dlib.dll"),
    };
    let meta = build_trusted_signing_metadata_json(&cfg).expect("valid config must serialize");
    let parsed: serde_json::Value = serde_json::from_str(&meta).unwrap();
    assert_eq!(parsed["Endpoint"], "https://eus.codesigning.azure.net/");
    assert_eq!(parsed["CodeSigningAccountName"], "buildercost-signing");
    assert_eq!(
        parsed["CertificateProfileName"],
        "buildercost-public-trust"
    );

    let mut bad_endpoint = cfg.clone();
    bad_endpoint.endpoint = "http://insecure.example.com".to_string();
    assert!(build_trusted_signing_metadata_json(&bad_endpoint).is_err());

    let now = Utc::now();
    let valid_ca = AuthenticodeInfo {
        status: "Valid".to_string(),
        status_message: "Signature verified.".to_string(),
        signature_type: "Authenticode".to_string(),
        signer_thumbprint: "0123456789ABCDEF0123456789ABCDEF01234567".to_string(),
        signer_subject: "CN=BuilderCost Studio, O=BuilderCost Studio, C=US".to_string(),
        signer_not_before_utc: (now - ChronoDuration::days(1)).to_rfc3339(),
        signer_not_after_utc: (now + ChronoDuration::days(365)).to_rfc3339(),
        has_code_signing_eku: true,
        timestamper_subject: "CN=Microsoft Public RSA Timestamping CA 2020".to_string(),
    };
    validate_authenticode_info_strict(&valid_ca, "BuilderCostService.exe", None, Some(now), true)
        .expect("Public CA Valid signature must pass strict trusted-root gate");

    let mut self_signed = valid_ca.clone();
    self_signed.status = "UnknownError".to_string();
    self_signed.status_message =
        "A certificate chain processed, but terminated in a root certificate which is not trusted by the trust provider (0x800b0109)."
            .to_string();
    let err = validate_authenticode_info_strict(
        &self_signed,
        "BuilderCostService.exe",
        None,
        Some(now),
        true,
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("Smart App Control") && err.contains("Publicly trusted"),
        "Strict gate must reject self-signed root with actionable message: {err}"
    );
}

#[test]
fn service_rc_generator_embeds_win32_versioninfo_and_icon() {
    let icon = PathBuf::from(r"D:\repo\frontend\public\favicon.ico");
    let rc = generate_service_rc_source("1.2.6", Some(&icon));
    for required in [
        "1 ICON \"D:\\\\repo\\\\frontend\\\\public\\\\favicon.ico\"",
        "1 VERSIONINFO",
        "FILEVERSION 1,2,6,0",
        "PRODUCTVERSION 1,2,6,0",
        "VALUE \"CompanyName\", \"BuilderCost Studio\\0\"",
        "VALUE \"FileDescription\", \"BuilderCost Studio Native Rust Service & Web UI Host\\0\"",
        "VALUE \"OriginalFilename\", \"BuilderCostService.exe\\0\"",
        "VALUE \"ProductName\", \"BuilderCost Studio\\0\"",
        "VALUE \"FileVersion\", \"1.2.6.0\\0\"",
    ] {
        assert!(
            rc.contains(required),
            "Missing Win32 VERSIONINFO entry '{required}' in generated RC script:\n{rc}"
        );
    }

    let rc_no_icon = generate_service_rc_source("2.3.4-beta", None);
    assert!(!rc_no_icon.contains("1 ICON"));
    assert!(rc_no_icon.contains("FILEVERSION 2,3,4,0"));
}

#[test]
fn oss_mit_license_and_privacy_signing_policy_are_present() {
    let root = detect_repo_root();
    let license_txt = fs::read_to_string(root.join("LICENSE")).expect("LICENSE file must exist");
    assert!(license_txt.contains("MIT License"));
    assert!(license_txt.contains("Permission is hereby granted, free of charge"));

    let cargo_toml = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(
        cargo_toml.contains("license = \"MIT\""),
        "Workspace Cargo.toml must declare OSI-approved MIT license"
    );

    let readme = fs::read_to_string(root.join("README.md")).unwrap();
    assert!(readme.contains("## Code signing & security verification"));
    assert!(readme.contains("Authenticode SHA-256"));
    assert!(readme.contains(
        "This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it"
    ));

    let rtf = fs::read_to_string(root.join("installer").join("BuilderCostLicense.rtf")).unwrap();
    assert!(
        !rtf.to_ascii_lowercase().contains("python virtual environment"),
        "Stale Python virtual environment text must not appear in BuilderCostLicense.rtf"
    );
    assert!(rtf.contains("This program will not transfer any information to other networked systems"));

    let notes = build_release_notes(
        "v1.2.8",
        "BuilderCostStudio-1.2.8-x64.msi",
        64.6,
        "deadbeef",
        None,
        None,
    );
    assert!(notes.contains("## Privacy & Security Verification"));
    assert!(notes.contains("MIT License"));
}

#[test]
fn ui_zero_clipping_expandable_views_and_intuitive_recalc_invariants() {
    let root = detect_repo_root();
    let styles = fs::read_to_string(root.join("frontend").join("public").join("styles.css"))
        .expect("styles.css must exist");
    let html = fs::read_to_string(root.join("frontend").join("public").join("index.html"))
        .expect("index.html must exist");
    let app_js = fs::read_to_string(root.join("frontend").join("public").join("app.js"))
        .expect("app.js must exist");

    // 1. CSS zero-clipping & specificity invariants
    for required_css in [
        "overflow-x: clip;",
        "input[type=\"number\"].inline-edit-input {",
        "input[type=\"number\"].inline-edit-input.inline-qty-input {",
        "html[data-layout=\"expanded\"] .workspace-grid",
        ".card.card-expanded {",
        ".report-modal-dialog.report-modal-expanded {",
        ".rpt-table-wrap {",
        "flex-direction: column;",
        "overscroll-behavior-x: contain;",
        "@page {",
        ".btn-danger {",
        ".btn-danger-ghost {",
        ".history-action-group {",
        "dialog.confirm-dialog {",
        ".scope-of-work-box {",
        ".scope-selector-block {",
        ".results-scope-bar {",
        ".estimate-chat-card {",
        ".chat-messages-log {",
        ".chat-input-textarea {",
        ".tools-panel.tools-collapsed .tools-details-body",
        "details.sidebar-collapsible",
        ".submit-cta-bar {",
        ".quick-jump-sticky {",
        ".chat-verdict-card,",
        ".chat-diff-card {",
        ".cat-bar-btn {",
        ".room-floor-cell {",
        "html[data-theme=\"obsidian\"] .cat-pill",
        "html[data-theme=\"obsidian\"] .room-code-pill",
        "html[data-theme=\"obsidian\"] .recalc-status-banner",
        "body.has-expanded-card .back-to-top-btn",
        ".estimate-chat-card.chat-collapsed .chat-card-body",
        "scroll-margin-top: 68px;",
    ] {
        assert!(
            styles.contains(required_css),
            "Missing zero-clipping / expandable-view CSS invariant: {required_css}"
        );
    }

    // 2. HTML accessible tables, expandable views, and intuitive review controls
    assert_eq!(
        html.matches("class=\"table-scroll\"").count(),
        html.matches("class=\"table-scroll\" role=\"region\" tabindex=\"0\"").count(),
        "Every .table-scroll wrapper in index.html must be a keyboard-accessible region"
    );
    for required_html in [
        "id=\"expand-results-btn\"",
        "id=\"expand-results-inline-btn\"",
        "data-expand-card=\"cost-analytics-card\"",
        "data-expand-card=\"room-schedule-card\"",
        "data-expand-card=\"benchmark-card\"",
        "data-expand-card=\"materials-card\"",
        "data-expand-card=\"labor-card\"",
        "data-expand-card=\"rl-card\"",
        "data-expand-card=\"lean-details-panel\"",
        "data-expand-card=\"history-card\"",
        "data-expand-card=\"estimate-chat-card\"",
        "id=\"scope-of-work-input\"",
        "id=\"scope-file-input\"",
        "id=\"plan-dropzone\"",
        "id=\"diagram-clear-btn\"",
        "id=\"analyze-scope-btn\"",
        "id=\"diagram-scope-banner\"",
        "id=\"scope-auto-btn\"",
        "id=\"scope-new-build-btn\"",
        "id=\"scope-renovation-btn\"",
        "id=\"results-renovation-btn\"",
        "id=\"estimate-chat-card\"",
        "id=\"chat-messages-log\"",
        "id=\"chat-input\"",
        "id=\"chat-send-btn\"",
        "id=\"history-drawer-btn\"",
        "id=\"history-delete-current-btn\"",
        "id=\"history-delete-all-btn\"",
        "id=\"delete-confirm-dialog\"",
        "id=\"delete-confirm-ok-btn\"",
        "id=\"delete-confirm-cancel-btn\"",
        "SQLite Estimate &amp; Revision History",
        "id=\"report-modal-expand-btn\"",
        "id=\"card-expand-backdrop\"",
        "Price &amp; Quantity Review",
        "Discard Edits",
        "Learn my price edits (RL)",
        "id=\"open-chat-topbar-btn\"",
        "id=\"tools-summary-chip\"",
        "id=\"tools-collapse-btn\"",
        "id=\"spec-summary-badge\"",
        "id=\"ai-summary-badge\"",
        "id=\"estimate-submit-cta-bar\"",
        "id=\"empty-import-diagram-chat-btn\"",
        "id=\"empty-import-plan-chat-btn\"",
        "id=\"chat-diagram-file-input\"",
        "id=\"chat-plan-file-input\"",
        "id=\"chat-import-diagram-btn\"",
        "id=\"chat-import-plan-btn\"",
        "id=\"chat-composer-diagram-btn\"",
        "id=\"chat-composer-plan-btn\"",
        "id=\"chat-attachment-pills\"",
        "id=\"results-quick-jump\"",
        "id=\"results-benchmark-pill\"",
        "data-results-reno-preset=\"light\"",
        "data-results-reno-preset=\"gut\"",
        "id=\"materials-category-filter-chip\"",
        "id=\"labor-uncheck-all-btn\"",
        "id=\"chat-collapse-btn\"",
        "id=\"global-action-alert\"",
        "Saved · Re-Verify Totals",
    ] {
        assert!(
            html.contains(required_html),
            "Missing required UI control or zero-clipping attribute in index.html: {required_html}"
        );
    }
    assert!(
        !html.contains("Save &amp; Regenerate (Lean 4)"),
        "Confusing 'Save & Regenerate (Lean 4)' button text must not appear in index.html"
    );
    assert!(
        !html.contains("DuckDuckGo"),
        "Stale 'DuckDuckGo' label must not appear in index.html"
    );
    assert!(
        !html.contains("backend/.env"),
        "Stale 'backend/.env' path must not appear in index.html"
    );
    assert!(
        !html.contains("id=\"estimate-chat-card\" class=\"card card-accent-violet estimate-chat-card\" data-testid=\"estimate-chat-card\" hidden"),
        "Estimate & Plan Import Chatbox must be visible on initial load (never hidden by default)"
    );

    // 3. JS intuitive recalculation wording, expandable view handlers, and report wrappers
    for required_js in [
        "Apply & Recalculate (",
        "Saved · Re-Verify Totals",
        "setResultsExpandedLayout",
        "toggleCardExpanded",
        "collapseExpandedCard",
        "td.className = 'source-col';",
        "<div class=\"rpt-table-wrap\">",
        "refreshRevisionHistory",
        "restoreRevisionFromSqlite",
        "requestDeleteSqliteEstimate",
        "requestDeleteAllSqliteEstimates",
        "openDeleteConfirmDialog",
        "resetDeletedActiveEstimateUi",
        "/api/history?limit=50",
        "/api/estimate/scope",
        "/api/estimate/chat",
        "applyScopeToCurrentEstimate",
        "sendEstimateChatMessage",
        "renderScopeAnalysisBanner",
        "clearTimeout(priceAutosaveTimer);",
        "/api/estimate/chat/import-plan",
        "importDiagramViaChat",
        "importPlanDocViaChat",
        "handleSelectedPlanFile",
        "inspectUploadedInputs",
        "importPlanViaChat",
        "renderPlanVerdictCardEl",
        "renderBreakableToken",
        "setActiveCategoryFilter",
        "hydrateMissingReportCertificate",
        "updateToolsRibbonSummary",
        "updateSidebarSummaryBadges",
        "syncLocationChipHighlight",
        "syncOverheadInputFromEstimate",
        "setChatCardCollapsed",
        "msg.before_grand_total_usd !== null",
    ] {
        assert!(
            app_js.contains(required_js),
            "Missing expected UI behavior in app.js: {required_js}"
        );
    }
    assert!(
        !app_js.contains("Save & Regenerate"),
        "Confusing 'Save & Regenerate' label must not appear in app.js"
    );
}

#[test]
fn frontend_clears_stale_ollama_runner_error_banner_after_recovery() {
    let root = detect_repo_root();
    let app_js = fs::read_to_string(root.join("frontend").join("public").join("app.js")).unwrap();
    assert!(
        app_js.contains("else if (ollama.reachable && ollama.runner_healthy !== false && ollamaProvisionStatus)"),
        "renderOllamaStatus must clear stale #ollama-provision-status runner errors when runner_healthy recovers"
    );
    assert!(
        app_js.contains("toolsProvisionFeedback.textContent || '').startsWith('Ollama Runner Error:')"),
        "renderToolsStatus must clear stale Ollama Runner Error banner once tools recover"
    );
}

#[test]
fn solo_developer_branch_protection_ruleset_allows_only_admin_bypass_and_requires_owner_approval() {
    let root = detect_repo_root();
    let codeowners = fs::read_to_string(root.join(".github").join("CODEOWNERS")).unwrap();
    assert!(codeowners.contains("* @oyesanyf"));

    let ruleset_raw = fs::read_to_string(
        root.join(".github")
            .join("rulesets")
            .join("main-solo-dev.json"),
    )
    .unwrap();
    let ruleset: serde_json::Value = serde_json::from_str(&ruleset_raw).unwrap();
    assert_eq!(ruleset["enforcement"], "active");
    let bypass = ruleset["bypass_actors"].as_array().unwrap();
    assert_eq!(bypass.len(), 1);
    assert_eq!(bypass[0]["actor_id"], 5);
    assert_eq!(bypass[0]["actor_type"], "RepositoryRole");
    assert_eq!(bypass[0]["bypass_mode"], "always");

    let pr_rule = ruleset["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["type"] == "pull_request")
        .expect("pull_request rule must exist");
    assert_eq!(pr_rule["parameters"]["required_approving_review_count"], 1);
    assert_eq!(pr_rule["parameters"]["require_code_owner_review"], true);
    assert_eq!(pr_rule["parameters"]["dismiss_stale_reviews_on_push"], true);
    assert_eq!(
        pr_rule["parameters"]["required_review_thread_resolution"],
        true
    );

    let bp_src = fs::read_to_string(
        root.join("crates")
            .join("buildercost-cli")
            .join("src")
            .join("branch_protection.rs"),
    )
    .unwrap();
    assert!(bp_src.contains("\"enforce_admins\": false"));
    assert!(bp_src.contains("\"require_code_owner_reviews\": true"));
    assert!(bp_src.contains("\"required_approving_review_count\": 1"));
}

#[test]
fn ci_workflow_derives_msi_version_dynamically_from_cargo_toml() {
    let root = detect_repo_root();
    let wf = fs::read_to_string(
        root.join(".github")
            .join("workflows")
            .join("raptor-security-ci.yml"),
    )
    .expect("raptor-security-ci.yml must exist");
    assert!(
        wf.contains("msi-build --version $pkgVer"),
        "CI MSI build must pass dynamic $pkgVer parsed from Cargo.toml instead of a hardcoded version"
    );
    assert!(
        wf.contains("DisplayVersion -ne $pkgVer"),
        "CI ARP version assertion must validate against dynamic $pkgVer parsed from Cargo.toml"
    );
}

#[test]
fn autoresearch_ratchet_guards_enforce_branch_allowlist_and_single_file_scope() {
    // 1. Branch protection guard: reject main, master, detached HEAD, arbitrary branches
    assert!(validate_ratchet_branch("main").is_err());
    assert!(validate_ratchet_branch("MAIN").is_err());
    assert!(validate_ratchet_branch("master").is_err());
    assert!(validate_ratchet_branch("HEAD").is_err());
    assert!(validate_ratchet_branch("").is_err());
    assert!(validate_ratchet_branch("feature/foo").is_err());
    assert!(validate_ratchet_branch("research/calibration-1").is_ok());
    assert!(validate_ratchet_branch("pr/solo-123").is_ok());

    // 2. Tamper-locked files must ALWAYS be rejected
    for locked in [
        "crates/buildercost-core/src/autoresearch.rs",
        "crates\\buildercost-core\\src\\autoresearch.rs",
        "crates/buildercost-cli/src/autoresearch_cmd.rs",
        "crates/buildercost-cli/src/tests.rs",
        "lean_validator/BuilderCost/Validator.lean",
        "lean_validator/BuilderCost/Tests.lean",
        ".github/workflows/raptor-security-ci.yml",
        "Cargo.toml",
        "Cargo.lock",
        "../outside.rs",
        "/etc/passwd",
        "crates/buildercost-core/src/config.rs",
    ] {
        assert!(
            validate_editable_target_path(locked).is_err(),
            "Locked or non-allowlisted path must fail closed: {locked}"
        );
    }

    // Every allowlisted target passes validation
    for allowed in ALLOWED_EDIT_TARGETS {
        assert_eq!(validate_editable_target_path(allowed).unwrap(), *allowed);
    }

    // 3. Single-file porcelain diff guard
    let target = "crates/buildercost-core/src/diagram_loader.rs";
    // Empty diff fails closed
    assert!(parse_and_validate_single_file_git_status("", target).is_err());
    // Single matching target + ignored results.tsv succeeds
    let valid_status = " M crates/buildercost-core/src/diagram_loader.rs\n?? results.tsv\n?? autoresearch/run1.tsv\n";
    assert_eq!(
        parse_and_validate_single_file_git_status(valid_status, target).unwrap(),
        target
    );
    // Multi-file diff fails closed
    let multi_status = " M crates/buildercost-core/src/diagram_loader.rs\n M crates/buildercost-core/src/pricing_engine.rs\n";
    assert!(parse_and_validate_single_file_git_status(multi_status, target).is_err());
    // Editing locked evaluator alongside target fails closed
    let tamper_status = " M crates/buildercost-core/src/diagram_loader.rs\n M crates/buildercost-core/src/autoresearch.rs\n";
    assert!(parse_and_validate_single_file_git_status(tamper_status, target).is_err());
    // Wrong file edited fails closed
    let wrong_file = " M crates/buildercost-core/src/pricing_engine.rs\n";
    assert!(parse_and_validate_single_file_git_status(wrong_file, target).is_err());
    // Deletion of target fails closed
    let deleted = " D crates/buildercost-core/src/diagram_loader.rs\n";
    assert!(parse_and_validate_single_file_git_status(deleted, target).is_err());

    // 4. Split/Target parsers fail closed on invalid values
    assert!(parse_eval_split("train").is_ok());
    assert!(parse_eval_split("holdout").is_ok());
    assert!(parse_eval_split("all").is_ok());
    assert!(parse_eval_split("cheat").is_err());
    assert!(parse_eval_target("all").is_ok());
    assert!(parse_eval_target("calibration").is_ok());
    assert!(parse_eval_target("nlp").is_ok());
    assert!(parse_eval_target("pricing").is_ok());
    assert!(parse_eval_target("rl").is_ok());
    assert!(parse_eval_target("bogus").is_err());
    assert!(is_ignored_results_artifact("results.tsv"));
    assert!(is_ignored_results_artifact("autoresearch/exp.tsv"));
    assert!(!is_ignored_results_artifact("autoresearch/program.md"));
}

#[test]
fn autoresearch_tsv_logging_sanitizes_control_chars_and_finds_best_keep_loss() {
    let tmp = unique_temp_dir("bc_cli_autoresearch_tsv");
    let tsv = tmp.join("results.tsv");

    assert_eq!(sanitize_tsv_field("ok\twith\nctrl\x07\u{FFFD}text"), "ok with ctrl text");

    append_results_tsv(
        &tsv,
        &ResultsTsvRow {
            timestamp_utc: "2026-12-30T10:00:00Z".to_string(),
            commit: "abc1234".to_string(),
            target: "all".to_string(),
            split: "train".to_string(),
            train_loss: 0.145000,
            holdout_loss: None,
            lean_passed: 20,
            lean_total: 20,
            corpus_sha256: "deadbeef".to_string(),
            status: "keep".to_string(),
            duration_ms: 4200,
            description: "baseline\twith\nnewline".to_string(),
        },
    )
    .unwrap();
    append_results_tsv(
        &tsv,
        &ResultsTsvRow {
            timestamp_utc: "2026-12-30T10:05:00Z".to_string(),
            commit: "def5678".to_string(),
            target: "all".to_string(),
            split: "train".to_string(),
            train_loss: 0.131250,
            holdout_loss: None,
            lean_passed: 20,
            lean_total: 20,
            corpus_sha256: "deadbeef".to_string(),
            status: "keep".to_string(),
            duration_ms: 4100,
            description: "improved nlp".to_string(),
        },
    )
    .unwrap();
    append_results_tsv(
        &tsv,
        &ResultsTsvRow {
            timestamp_utc: "2026-12-30T10:06:00Z".to_string(),
            commit: "def5678".to_string(),
            target: "all".to_string(),
            split: "train".to_string(),
            train_loss: 0.010000,
            holdout_loss: None,
            lean_passed: 0,
            lean_total: 20,
            corpus_sha256: "deadbeef".to_string(),
            status: "crash_lean".to_string(),
            duration_ms: 3900,
            description: "broken lean must be ignored".to_string(),
        },
    )
    .unwrap();

    let raw = fs::read_to_string(&tsv).unwrap();
    assert_eq!(raw.lines().count(), 4); // header + 3 rows
    assert!(
        !raw.chars()
            .any(|ch| u32::from(ch) < 32 && ch != '\n' && ch != '\r' && ch != '\t'),
        "TSV must contain zero ASCII control characters"
    );
    let best = parse_best_keep_loss_from_tsv(&raw, "all").expect("best keep loss");
    assert!((best - 0.13125).abs() < 1e-6);
    assert!(parse_best_keep_loss_from_tsv(&raw, "nlp").is_none());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn autoresearch_program_gitignore_and_zero_msi_bloat_invariants() {
    let root = detect_repo_root();
    let program = fs::read_to_string(root.join("autoresearch").join("program.md"))
        .expect("autoresearch/program.md must exist");
    assert!(program.contains("autoresearch-eval"));
    assert!(program.contains("autoresearch-ratchet"));
    assert!(program.contains("BuilderCost.validateBundle_sound"));
    assert!(program.contains("results.tsv"));
    assert!(
        !program
            .chars()
            .any(|ch| u32::from(ch) < 32 && ch != '\n' && ch != '\r' && ch != '\t'),
        "autoresearch/program.md must contain zero control characters"
    );

    let gitignore = fs::read_to_string(root.join(".gitignore")).expect(".gitignore must exist");
    assert!(gitignore.contains("results.tsv"));
    assert!(gitignore.contains("autoresearch/*.tsv"));

    // Verify MSI stage_payload NEVER copies autoresearch/ or results.tsv into the Windows installer
    let tmp = unique_temp_dir("bc_cli_stage_no_autoresearch");
    let repo = tmp.join("repo");
    let stage = tmp.join("stage");
    create_synthetic_rust_repo(&repo);
    write_file_tree(&repo, "autoresearch/program.md", b"# Research\n");
    write_file_tree(&repo, "results.tsv", b"header\n");
    stage_payload(&repo, &stage, None, None, true, true).unwrap();
    assert!(!stage.join("autoresearch").exists());
    assert!(!stage.join("results.tsv").exists());
    let _ = fs::remove_dir_all(&tmp);
}
