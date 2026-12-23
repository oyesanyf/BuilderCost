use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::{bail, Result};
use reqwest::Method;
use serde_json::json;

use crate::github::{
    build_http_client, detect_repo_root, get_github_token, gh_api_bytes, gh_api_json,
    percent_encode_query_value, verify_repo_boundary, DEFAULT_REPO, USER_AGENT_RELEASE,
};
use crate::wix_util::sha256_file;

#[derive(Debug, Clone)]
pub struct ReleaseMsiOptions {
    pub version: String,
    pub tag: String,
    pub msi_dir: PathBuf,
}

pub fn build_release_notes(
    tag: &str,
    msi_name: &str,
    msi_mb: f64,
    msi_sha: &str,
    manifest_name: Option<&str>,
    cer_name: Option<&str>,
) -> String {
    let mut body = format!(
        "# BuilderCost Studio {tag} — Signed 100% Native Rust Windows Service Installer\n\n\
        AI & Lean 4 formally verified residential construction cost estimator compiled as a 100% native **Rust Windows Service** \
        (`BuilderCostStudio` / display name `BuilderCost Studio`, Automatic startup) with zero Python runtime, zero virtual environments, \
        zero Node.js runtime, and zero console/DOS window popups.\n\n\
        Includes embedded Axum HTTP/static server, SQLite WAL persistence (`C:\\ProgramData\\BuilderCostStudio\\data`), \
        13 free & paid pricing/search APIs (strictly blank by default), Developer Price Review, 9-sheet Excel report with dedicated \
        itemized `LOW Estimate`, `MEDIUM Estimate`, and `HIGH Estimate` tabs (live penny-for-penny formulas & all calculation inputs), \
        global current-year benchmarks, architectural room coding (`RM-101`..), pure-Rust PDF rasterization & image auto-enhancement, \
        Continuous RL, dynamic port assignment, and Page Theme Settings.\n\n\
        ## Windows Service Details\n\
        - **Service Name (`services.msc`):** `BuilderCostStudio` (`DisplayName`: `BuilderCost Studio`)\n\
        - **Install Path:** `C:\\Program Files\\BuilderCost Studio`\n\
        - **Persistent Data & Logs:** `C:\\ProgramData\\BuilderCostStudio` (`logs\\service.log`, `data\\buildercost.db`, `data\\rl_memory.db`, `runtime.json`)\n\
        - **Auto-Open Browser:** Automatically opens the live Web UI in your browser after interactive install and on every Desktop/Start Menu shortcut click via native GUI-subsystem `BuilderCostService.exe`.\n\n\
        ## Release Assets\n\
        - **`{msi_name}`** ({msi_mb:.2} MB, Authenticode-signed single-file `EmbedCab` WiX v5 MSI with 0 ICE errors — \
        bundles signed native Rust `BuilderCostService.exe` with embedded HTTP server & static Web UI, \
        pre-compiled signed Lean 4 `buildercost_validator.exe`, custom icons, Start Menu & Desktop shortcuts, and complete offline docs)\n\
        - **`{msi_name}.sha256`** (`{msi_sha}`)\n"
    );
    if let Some(m) = manifest_name {
        body.push_str(&format!(
            "- **`{m}`** (Complete per-file SHA-256 manifest, WiX IDs, ICE validation & signing metadata)\n"
        ));
    }
    if let Some(c) = cer_name {
        body.push_str(&format!(
            "- **`{c}`** (Public X.509 Code Signing certificate for publisher verification)\n"
        ));
    }
    body.push_str(
        "\n## Privacy & Security Verification\n\
        All release binaries (`BuilderCostService.exe`, `buildercost_validator.exe`) and the `.msi` installer are Authenticode SHA-256 + RFC 3161 timestamp signed and verified by RAPTOR/Semgrep, CodeQL, Gitleaks, `cargo-audit`, and Lean 4 formal proofs.\n\
        This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.\n\
        See the full [Code signing & security verification policy](https://github.com/oyesanyf/BuilderCost#code-signing--security-verification) and [MIT License](https://github.com/oyesanyf/BuilderCost/blob/main/LICENSE).\n",
    );
    body
}

pub fn run_release_msi(opts: ReleaseMsiOptions) -> Result<()> {
    let repo_root = detect_repo_root();
    verify_repo_boundary(&repo_root, DEFAULT_REPO)?;

    let tag = if opts.tag.trim().is_empty() {
        format!("v{}", opts.version)
    } else {
        opts.tag.trim().to_string()
    };
    let msi_dir = if opts.msi_dir.is_absolute() {
        opts.msi_dir
    } else {
        repo_root.join(&opts.msi_dir)
    };

    let msi_name = format!("BuilderCostStudio-{}-x64.msi", opts.version);
    let msi_path = msi_dir.join(&msi_name);
    let sha_path = msi_dir.join(format!("{msi_name}.sha256"));
    let manifest_path = msi_dir.join(format!("BuilderCostStudio-{}-x64.manifest.json", opts.version));
    let cer_path = msi_dir.join("BuilderCostStudio-CodeSigning.cer");

    if !msi_path.is_file() {
        bail!(
            "MSI installer not found at {}. Run `buildercost-cli msi-build` first.",
            msi_path.display()
        );
    }

    let msi_sha = sha256_file(&msi_path)?;
    if !sha_path.is_file() {
        fs::write(&sha_path, format!("{msi_sha}  {msi_name}\n").as_bytes())?;
    }
    let msi_mb = fs::metadata(&msi_path)?.len() as f64 / (1024.0 * 1024.0);
    let token = get_github_token()?;
    let client = build_http_client(300)?;

    let body = build_release_notes(
        &tag,
        &msi_name,
        msi_mb,
        &msi_sha,
        manifest_path
            .is_file()
            .then(|| manifest_path.file_name().unwrap().to_string_lossy().into_owned())
            .as_deref(),
        cer_path
            .is_file()
            .then(|| cer_path.file_name().unwrap().to_string_lossy().into_owned())
            .as_deref(),
    );

    let api_base = format!("https://api.github.com/repos/{DEFAULT_REPO}");
    let uploads_base = format!("https://uploads.github.com/repos/{DEFAULT_REPO}");

    let tag_enc = percent_encode_query_value(&tag);
    let (code, rel) = gh_api_json(
        &client,
        &token,
        USER_AGENT_RELEASE,
        Method::GET,
        &format!("{api_base}/releases/tags/{tag_enc}"),
        None,
    )?;

    let rel_id: u64 = if code == 200 {
        let id = rel["id"]
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("Missing release id in response: {rel}"))?;
        println!("[INFO] Updating existing release {tag} (ID={id})...");
        let (p_code, p_res) = gh_api_json(
            &client,
            &token,
            USER_AGENT_RELEASE,
            Method::PATCH,
            &format!("{api_base}/releases/{id}"),
            Some(&json!({
                "name": format!("BuilderCost Studio {tag}"),
                "body": body,
                "draft": false,
                "prerelease": false,
                "make_latest": "true",
            })),
        )?;
        if p_code != 200 {
            bail!("Failed updating release {tag}: HTTP {p_code} {p_res}");
        }
        id
    } else if code == 404 {
        println!("[INFO] Creating GitHub Release {tag}...");
        let (c_code, c_rel) = gh_api_json(
            &client,
            &token,
            USER_AGENT_RELEASE,
            Method::POST,
            &format!("{api_base}/releases"),
            Some(&json!({
                "tag_name": tag,
                "target_commitish": "main",
                "name": format!("BuilderCost Studio {tag}"),
                "body": body,
                "draft": false,
                "prerelease": false,
                "make_latest": "true",
            })),
        )?;
        if c_code != 200 && c_code != 201 {
            bail!("Failed creating release {tag}: HTTP {c_code} {c_rel}");
        }
        c_rel["id"]
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("Missing release id in created release: {c_rel}"))?
    } else {
        bail!("Failed inspecting release {tag}: HTTP {code} {rel}");
    };

    let (_, rel_detail) = gh_api_json(
        &client,
        &token,
        USER_AGENT_RELEASE,
        Method::GET,
        &format!("{api_base}/releases/{rel_id}"),
        None,
    )?;
    let mut existing_assets: BTreeMap<String, u64> = BTreeMap::new();
    if let Some(arr) = rel_detail["assets"].as_array() {
        for a in arr {
            if let (Some(name), Some(id)) = (a["name"].as_str(), a["id"].as_u64()) {
                existing_assets.insert(name.to_string(), id);
            }
        }
    }

    let mut upload_items: Vec<(PathBuf, &str)> = vec![
        (msi_path, "application/x-msi"),
        (sha_path, "text/plain"),
    ];
    if manifest_path.is_file() {
        upload_items.push((manifest_path, "application/json"));
    }
    if cer_path.is_file() {
        upload_items.push((cer_path, "application/pkix-cert"));
    }

    for (local_file, content_type) in upload_items {
        let name = local_file
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let bytes = fs::read(&local_file)?;
        let size = bytes.len();
        if let Some(&old_id) = existing_assets.get(&name) {
            println!("[INFO] Removing previous asset {name} (ID={old_id})...");
            let _ = gh_api_json(
                &client,
                &token,
                USER_AGENT_RELEASE,
                Method::DELETE,
                &format!("{api_base}/releases/assets/{old_id}"),
                None,
            )?;
        }
        println!(
            "[INFO] Uploading {name} ({:.2} MB)...",
            size as f64 / (1024.0 * 1024.0)
        );
        let upload_url = format!(
            "{uploads_base}/releases/{rel_id}/assets?name={}",
            percent_encode_query_value(&name)
        );
        let (u_code, u_res) = gh_api_bytes(
            &client,
            &token,
            USER_AGENT_RELEASE,
            Method::POST,
            &upload_url,
            content_type,
            bytes,
        )?;
        if u_code != 200 && u_code != 201 {
            bail!("Failed uploading {name}: HTTP {u_code} {u_res}");
        }
        println!(
            "[OK] Uploaded {name}: {}",
            u_res["browser_download_url"].as_str().unwrap_or("")
        );
    }

    println!("\n[SUCCESS] Release {tag} published at https://github.com/{DEFAULT_REPO}/releases/tag/{tag}");
    Ok(())
}
