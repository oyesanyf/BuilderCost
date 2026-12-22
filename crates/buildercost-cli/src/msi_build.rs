use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use buildercost_core::process::command;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::github::detect_repo_root;
use crate::secrets::verify_blank_secret_defaults;
use crate::wix_util::{
    build_trusted_signing_metadata_json, decode_base64, generate_service_rc_source,
    generate_wix_payload_fragment, is_fatal_non_tsa_signtool_error, is_forbidden_staged_dirname,
    is_forbidden_staged_filename, normalize_thumbprint, parse_wix_ice_output, sha256_file,
    validate_authenticode_info_strict, AuthenticodeInfo, SigningResult, TrustedSigningConfig,
    AZURE_TRUSTED_SIGNING_TSA, DEFAULT_DESCRIPTION, DEFAULT_INFO_URL, DEFAULT_SIGN_FRIENDLY_NAME,
    SERVICE_EXE_NAME, TIMESTAMP_SERVERS, WINDOWS_SERVICE_DISPLAY_NAME, WINDOWS_SERVICE_NAME,
};

pub const DEFAULT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const WIX_UI_EXTENSION: &str = "WixToolset.UI.wixext/5.0.2";

#[derive(Debug, Clone)]
pub struct MsiBuildOptions {
    pub repo_root: Option<PathBuf>,
    pub version: String,
    pub output_dir: PathBuf,
    pub skip_lean_build: bool,
    pub skip_service_build: bool,
    pub copy_artifact_dir: Option<PathBuf>,
    pub sign_thumbprint: String,
    pub sign_pfx: String,
    pub sign_pfx_password: String,
    pub sign_subject: String,
    pub require_trusted_cert: bool,
    pub trusted_signing_endpoint: String,
    pub trusted_signing_account: String,
    pub trusted_signing_profile: String,
    pub trusted_signing_dlib: String,
    pub allow_unsigned: bool,
    pub skip_ice_validation: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AreaCounts {
    pub root: usize,
    pub docs: usize,
    pub backend: usize,
    pub frontend_public: usize,
    pub lean_validator: usize,
    pub other: usize,
    pub total_files: usize,
}

struct TempPfxGuard {
    dir: PathBuf,
    pfx_path: PathBuf,
}

impl Drop for TempPfxGuard {
    fn drop(&mut self) {
        if let Ok(meta) = fs::metadata(&self.pfx_path) {
            let zeros = vec![0u8; meta.len() as usize];
            let _ = fs::write(&self.pfx_path, zeros);
        }
        let _ = fs::remove_file(&self.pfx_path);
        let _ = fs::remove_dir_all(&self.dir);
    }
}

struct TempDirGuard {
    dir: PathBuf,
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Create an exclusive ephemeral signing directory inside the private build output directory
/// (never using shared OS `temp_dir()`) with `create_dir` collision checks to prevent TOCTOU races.
fn create_private_signing_workdir(output_dir: &Path, prefix: &str) -> Result<PathBuf> {
    fs::create_dir_all(output_dir)?;
    let pid = std::process::id();
    for attempt in 0..32_u32 {
        let nanos = Utc::now().timestamp_nanos_opt().unwrap_or_default();
        let candidate = output_dir.join(format!(".{prefix}_{pid}_{nanos}_{attempt}"));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(e).with_context(|| {
                    format!(
                        "Failed creating private signing workdir {}",
                        candidate.display()
                    )
                })
            }
        }
    }
    bail!(
        "Could not allocate unique private signing directory under {}",
        output_dir.display()
    )
}

fn write_exclusive_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("Failed creating exclusive signing file {}", path.display()))?;
    std::io::Write::write_all(&mut f, bytes)?;
    Ok(())
}

fn env_flag_truthy(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

fn resolve_trusted_signing_dlib(explicit: &str) -> Result<PathBuf> {
    let trimmed = explicit.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return Ok(p);
        }
        bail!(
            "Microsoft Artifact Signing dlib not found at explicit path: {}",
            p.display()
        );
    }
    if let Ok(env_p) = std::env::var("AZURE_TRUSTED_SIGNING_DLIB") {
        let t = env_p.trim();
        if !t.is_empty() {
            let p = PathBuf::from(t);
            if p.is_file() {
                return Ok(p);
            }
            bail!(
                "AZURE_TRUSTED_SIGNING_DLIB points to missing file: {}",
                p.display()
            );
        }
    }

    let mut search_roots = Vec::new();
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        if !local_app.trim().is_empty() {
            search_roots.push(
                PathBuf::from(&local_app)
                    .join("Microsoft")
                    .join("MicrosoftArtifactSigningClientTools"),
            );
            search_roots.push(
                PathBuf::from(&local_app)
                    .join("Microsoft")
                    .join("MicrosoftTrustedSigningClientTools"),
            );
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        if !profile.trim().is_empty() {
            search_roots.push(
                PathBuf::from(&profile)
                    .join(".nuget")
                    .join("packages")
                    .join("microsoft.trusted.signing.client"),
            );
        }
    }

    let mut candidates = Vec::new();
    for root in search_roots {
        if !root.is_dir() {
            continue;
        }
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("Azure.CodeSigning.Dlib.dll"))
                {
                    let norm = p.to_string_lossy().to_ascii_lowercase();
                    if norm.contains("\\x64\\") || norm.contains("/x64/") || !norm.contains("\\x86\\")
                    {
                        candidates.push(p);
                    }
                }
            }
        }
    }
    candidates.sort();
    candidates.pop().ok_or_else(|| {
        anyhow!(
            "Microsoft Artifact Signing configured, but Azure.CodeSigning.Dlib.dll was not found. Install the Microsoft.Trusted.Signing.Client NuGet package or pass --trusted-signing-dlib / AZURE_TRUSTED_SIGNING_DLIB."
        )
    })
}

fn sign_file_with_trusted_signing(
    target_path: &Path,
    signtool_exe: &Path,
    dlib_path: &Path,
    metadata_path: &Path,
    description: &str,
) -> Result<String> {
    if !target_path.is_file() {
        bail!("Cannot sign missing file: {}", target_path.display());
    }
    let args = vec![
        "sign".to_string(),
        "/v".to_string(),
        "/fd".to_string(),
        "SHA256".to_string(),
        "/tr".to_string(),
        AZURE_TRUSTED_SIGNING_TSA.to_string(),
        "/td".to_string(),
        "SHA256".to_string(),
        "/d".to_string(),
        description.to_string(),
        "/du".to_string(),
        DEFAULT_INFO_URL.to_string(),
        "/dlib".to_string(),
        dlib_path.to_string_lossy().into_owned(),
        "/dmdf".to_string(),
        metadata_path.to_string_lossy().into_owned(),
        target_path.to_string_lossy().into_owned(),
    ];
    let res = command(signtool_exe)
        .args(&args)
        .output()
        .with_context(|| {
            format!(
                "Failed spawning signtool with Microsoft Artifact Signing for {}",
                target_path.display()
            )
        })?;
    if !res.status.success() {
        let err_s = String::from_utf8_lossy(&res.stderr);
        let out_s = String::from_utf8_lossy(&res.stdout);
        let detail = if !err_s.trim().is_empty() {
            err_s.trim().to_string()
        } else {
            out_s.trim().to_string()
        };
        bail!(
            "Microsoft Artifact Signing failed for {} (exit {:?}): {detail}",
            target_path.file_name().unwrap_or_default().to_string_lossy(),
            res.status.code()
        );
    }
    Ok(AZURE_TRUSTED_SIGNING_TSA.to_string())
}

fn find_in_path(candidates: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for cand in candidates {
            let full = dir.join(cand);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

fn user_home_dir() -> Option<PathBuf> {
    for var in ["USERPROFILE", "HOME"] {
        if let Ok(v) = std::env::var(var) {
            let t = v.trim();
            if !t.is_empty() {
                return Some(PathBuf::from(t));
            }
        }
    }
    None
}

pub fn resolve_wix_exe() -> Result<PathBuf> {
    if let Some(p) = find_in_path(&["wix.exe", "wix"]) {
        return Ok(p);
    }
    if let Some(home) = user_home_dir() {
        let dotnet_tool = home.join(".dotnet").join("tools").join("wix.exe");
        if dotnet_tool.is_file() {
            return Ok(dotnet_tool);
        }
    }
    bail!(
        "WiX Toolset v5 ('wix.exe') not found. Install via: dotnet tool install --global wix --version 5.0.2"
    );
}

pub fn ensure_wix_ui_extension(wix_exe: &Path) -> Result<()> {
    let list = command(wix_exe)
        .args(["extension", "list", "-g"])
        .output()
        .context("Failed executing `wix extension list -g`")?;
    let stdout = String::from_utf8_lossy(&list.stdout);
    if list.status.success() && stdout.contains("WixToolset.UI.wixext") {
        return Ok(());
    }
    println!("[MSI] Installing WiX UI extension ({WIX_UI_EXTENSION})...");
    let add = command(wix_exe)
        .args(["extension", "add", "-g", WIX_UI_EXTENSION])
        .output()
        .context("Failed executing `wix extension add -g`")?;
    if !add.status.success() {
        let detail = String::from_utf8_lossy(&add.stderr);
        let detail = if detail.trim().is_empty() {
            String::from_utf8_lossy(&add.stdout).trim().to_string()
        } else {
            detail.trim().to_string()
        };
        bail!(
            "Failed installing {WIX_UI_EXTENSION} (exit {:?}): {detail}",
            add.status.code()
        );
    }
    Ok(())
}

pub fn resolve_signtool_exe() -> Result<PathBuf> {
    if let Some(p) = find_in_path(&["signtool.exe", "signtool"]) {
        return Ok(p);
    }
    let pf86 = std::env::var("ProgramFiles(x86)")
        .unwrap_or_else(|_| r"C:\Program Files (x86)".to_string());
    let kits_root = PathBuf::from(&pf86)
        .join("Windows Kits")
        .join("10")
        .join("bin");
    if kits_root.is_dir() {
        let mut ver_dirs: Vec<PathBuf> = fs::read_dir(&kits_root)?
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .collect();
        ver_dirs.sort();
        ver_dirs.reverse();
        for arch in ["x64", "x86"] {
            for vd in &ver_dirs {
                let cand = vd.join(arch).join("signtool.exe");
                if cand.is_file() {
                    return Ok(cand);
                }
            }
        }
    }
    let app_cert = PathBuf::from(&pf86)
        .join("Windows Kits")
        .join("10")
        .join("App Certification Kit")
        .join("signtool.exe");
    if app_cert.is_file() {
        return Ok(app_cert);
    }
    bail!(
        "Windows SDK 'signtool.exe' not found on PATH or in Windows Kits 10. \
         Install the Windows 10/11 SDK Signing Tools."
    );
}

pub fn ensure_lean_binary(repo_root: &Path, skip_lean_build: bool) -> Result<PathBuf> {
    let exe_name = if cfg!(windows) {
        "buildercost_validator.exe"
    } else {
        "buildercost_validator"
    };
    let lean_dir = repo_root.join("lean_validator");
    let lean_bin = lean_dir
        .join(".lake")
        .join("build")
        .join("bin")
        .join(exe_name);
    if lean_bin.is_file() {
        return Ok(lean_bin);
    }
    if skip_lean_build {
        bail!("Lean 4 validator binary missing at {}", lean_bin.display());
    }

    let mut cmd = command("lake");
    cmd.arg("build").current_dir(&lean_dir);
    if let Some(home) = user_home_dir() {
        let elan_bin = home.join(".elan").join("bin");
        if elan_bin.is_dir() {
            let mut paths = vec![elan_bin];
            if let Some(existing) = std::env::var_os("PATH") {
                paths.extend(std::env::split_paths(&existing));
            }
            if let Ok(joined) = std::env::join_paths(paths) {
                cmd.env("PATH", joined);
            }
        }
    }
    println!("[MSI] Compiling Lean 4 validator binary via lake build...");
    let status = cmd
        .status()
        .context("Failed spawning `lake build` for Lean 4 validator")?;
    if !status.success() || !lean_bin.is_file() {
        bail!("lake build failed (exit {:?})", status.code());
    }
    Ok(lean_bin)
}

fn resolve_rc_exe() -> Option<PathBuf> {
    if let Some(p) = find_in_path(&["rc.exe", "rc"]) {
        return Some(p);
    }
    let pf86 = std::env::var("ProgramFiles(x86)")
        .unwrap_or_else(|_| r"C:\Program Files (x86)".to_string());
    let kits_root = PathBuf::from(&pf86)
        .join("Windows Kits")
        .join("10")
        .join("bin");
    if kits_root.is_dir() {
        let mut ver_dirs: Vec<PathBuf> = fs::read_dir(&kits_root)
            .ok()?
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .collect();
        ver_dirs.sort();
        ver_dirs.reverse();
        for arch in ["x64", "x86"] {
            for vd in &ver_dirs {
                let cand = vd.join(arch).join("rc.exe");
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

pub fn build_service_host(
    repo_root: &Path,
    version: &str,
    skip_service_build: bool,
) -> Result<PathBuf> {
    let service_bin = repo_root
        .join("dist")
        .join("service-bin")
        .join(SERVICE_EXE_NAME);

    if !skip_service_build {
        let mut res_link_arg: Option<String> = None;
        if cfg!(windows) {
            if let Some(rc_exe) = resolve_rc_exe() {
                let gen_dir = repo_root.join("dist").join("msi-gen");
                fs::create_dir_all(&gen_dir)?;
                let icon_path = repo_root
                    .join("frontend")
                    .join("public")
                    .join("favicon.ico");
                let rc_src = generate_service_rc_source(
                    version,
                    if icon_path.is_file() {
                        Some(icon_path.as_path())
                    } else {
                        None
                    },
                );
                let rc_path = gen_dir.join("buildercost_service.rc");
                let res_path = gen_dir.join("buildercost_service.res");
                fs::write(&rc_path, rc_src.as_bytes())?;
                let rc_out = command(&rc_exe)
                    .args([
                        "/nologo",
                        "/fo",
                        &res_path.to_string_lossy(),
                        &rc_path.to_string_lossy(),
                    ])
                    .output()
                    .with_context(|| format!("Failed executing {}", rc_exe.display()))?;
                if !rc_out.status.success() || !res_path.is_file() {
                    bail!(
                        "rc.exe failed compiling Win32 VERSIONINFO resource (exit {:?}): {}",
                        rc_out.status.code(),
                        String::from_utf8_lossy(&rc_out.stderr).trim()
                    );
                }
                println!(
                    "[MSI] Compiled Win32 VERSIONINFO + icon resource via {} ({})",
                    rc_exe.display(),
                    res_path.display()
                );
                res_link_arg = Some(res_path.to_string_lossy().into_owned());
            }
        }

        println!("[MSI] Compiling native Rust Windows Service host ({SERVICE_EXE_NAME})...");
        let status = if let Some(res_arg) = res_link_arg.as_deref() {
            command("cargo")
                .args([
                    "rustc",
                    "--release",
                    "-p",
                    "buildercost-launcher",
                    "--bin",
                    "BuilderCostService",
                    "--",
                    "-C",
                    &format!("link-arg={res_arg}"),
                ])
                .current_dir(repo_root)
                .status()
                .context("Failed running `cargo rustc --release -p buildercost-launcher`")?
        } else {
            command("cargo")
                .args(["build", "--release", "-p", "buildercost-launcher"])
                .current_dir(repo_root)
                .status()
                .context("Failed running `cargo build --release -p buildercost-launcher`")?
        };
        if !status.success() {
            bail!(
                "Building buildercost-launcher release binary failed (exit {:?})",
                status.code()
            );
        }
    } else if service_bin.is_file() {
        return Ok(service_bin);
    }

    let target_root = std::env::var("CARGO_TARGET_DIR")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root.join("target"));
    let release_dir = target_root.join("release");

    let candidates = [
        release_dir.join(SERVICE_EXE_NAME),
        release_dir.join("buildercost-launcher.exe"),
        release_dir.join("buildercost-launcher"),
    ];
    if let Some(built) = candidates.into_iter().find(|p| p.is_file()) {
        if let Some(parent) = service_bin.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&built, &service_bin).with_context(|| {
            format!(
                "Failed copying {} to {}",
                built.display(),
                service_bin.display()
            )
        })?;
        return Ok(service_bin);
    }

    if service_bin.is_file() {
        return Ok(service_bin);
    }

    bail!(
        "Required compiled Windows Service binary missing at {} (and no release build found in {})",
        service_bin.display(),
        release_dir.display()
    );
}

pub fn copy_tree_clean(
    src: &Path,
    dst: &Path,
    exclude_dirs: &[&str],
    exclude_suffixes: &[&str],
    exclude_names: &[&str],
) -> Result<usize> {
    if !src.is_dir() {
        bail!("Required source directory missing: {}", src.display());
    }
    let excl_dirs_low: BTreeSet<String> = exclude_dirs
        .iter()
        .map(|d| d.to_ascii_lowercase())
        .collect();

    fn recurse(
        src_cur: &Path,
        dst_cur: &Path,
        excl_dirs_low: &BTreeSet<String>,
        exclude_suffixes: &[&str],
        exclude_names: &[&str],
        copied: &mut usize,
    ) -> Result<()> {
        let mut entries: Vec<_> = fs::read_dir(src_cur)?
            .collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());

        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in entries {
            let ft = entry.file_type()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                if !excl_dirs_low.contains(&name.to_ascii_lowercase()) {
                    dirs.push((name, entry.path()));
                }
            } else if ft.is_file() {
                files.push((name, entry.path()));
            }
        }

        let mut dir_created = false;
        for (fname, fpath) in files {
            if is_forbidden_staged_filename(&fname, exclude_names, exclude_suffixes) {
                continue;
            }
            if !dir_created {
                fs::create_dir_all(dst_cur)?;
                dir_created = true;
            }
            fs::copy(&fpath, dst_cur.join(&fname)).with_context(|| {
                format!("Failed copying {} into staging tree", fpath.display())
            })?;
            *copied += 1;
        }

        for (dname, dpath) in dirs {
            recurse(
                &dpath,
                &dst_cur.join(&dname),
                excl_dirs_low,
                exclude_suffixes,
                exclude_names,
                copied,
            )?;
        }
        Ok(())
    }

    let mut copied = 0usize;
    recurse(
        src,
        dst,
        &excl_dirs_low,
        exclude_suffixes,
        exclude_names,
        &mut copied,
    )?;
    Ok(copied)
}

/// Stage the all-Rust, zero-Python, zero-Node payload into `stage_dir`.
pub fn stage_payload(
    repo_root: &Path,
    stage_dir: &Path,
    lean_bin: Option<&Path>,
    service_bin: Option<&Path>,
    require_lean_bin: bool,
    require_service_bin: bool,
) -> Result<()> {
    if stage_dir.exists() {
        fs::remove_dir_all(stage_dir).with_context(|| {
            format!("Failed cleaning staging dir {}", stage_dir.display())
        })?;
    }
    fs::create_dir_all(stage_dir)?;

    // Top-level docs
    for top in ["README.md", "SECURITY.md"] {
        let src_top = repo_root.join(top);
        if !src_top.is_file() {
            bail!("Required top-level file missing: {}", src_top.display());
        }
        fs::copy(&src_top, stage_dir.join(top))?;
    }

    // Native Rust Windows Service binary
    let default_svc = repo_root
        .join("dist")
        .join("service-bin")
        .join(SERVICE_EXE_NAME);
    let resolved_service = service_bin.unwrap_or(&default_svc);
    if resolved_service.is_file() {
        fs::copy(resolved_service, stage_dir.join(SERVICE_EXE_NAME))?;
    } else if require_service_bin {
        bail!(
            "Required compiled Windows Service binary missing: {}",
            resolved_service.display()
        );
    }

    // Documentation suite
    let default_excl_dirs = [
        "__pycache__",
        ".pytest_cache",
        ".venv",
        ".git",
        ".lake",
        "data",
        "node_modules",
    ];
    copy_tree_clean(
        &repo_root.join("docs"),
        &stage_dir.join("docs"),
        &default_excl_dirs,
        &[],
        &[],
    )?;

    // Backend config template only (ZERO .py, ZERO requirements.txt, ZERO .venv, ZERO .env, ZERO *.db*)
    let backend_stage = stage_dir.join("backend");
    fs::create_dir_all(&backend_stage)?;
    let env_example = repo_root.join("backend").join(".env.example");
    if !env_example.is_file() {
        bail!("Required backend file missing: {}", env_example.display());
    }
    fs::copy(&env_example, backend_stage.join(".env.example"))?;

    // Static Web UI only (ZERO frontend/server.js, ZERO node_modules)
    copy_tree_clean(
        &repo_root.join("frontend").join("public"),
        &stage_dir.join("frontend").join("public"),
        &default_excl_dirs,
        &[],
        &[],
    )?;

    // Lean 4 formal proof sources + standalone validator binary
    let lean_stage = stage_dir.join("lean_validator");
    fs::create_dir_all(&lean_stage)?;
    for lf in [
        "lean-toolchain",
        "lakefile.toml",
        "lake-manifest.json",
        "BuilderCost.lean",
        "Main.lean",
    ] {
        let src_lf = repo_root.join("lean_validator").join(lf);
        if !src_lf.is_file() {
            bail!("Required Lean 4 source file missing: {}", src_lf.display());
        }
        fs::copy(&src_lf, lean_stage.join(lf))?;
    }
    copy_tree_clean(
        &repo_root.join("lean_validator").join("BuilderCost"),
        &lean_stage.join("BuilderCost"),
        &default_excl_dirs,
        &[],
        &[],
    )?;

    let default_lean = repo_root
        .join("lean_validator")
        .join(".lake")
        .join("build")
        .join("bin")
        .join("buildercost_validator.exe");
    let resolved_lean = lean_bin.unwrap_or(&default_lean);
    if resolved_lean.is_file() {
        let lean_stage_bin = lean_stage.join(".lake").join("build").join("bin");
        fs::create_dir_all(&lean_stage_bin)?;
        let fname = resolved_lean
            .file_name()
            .ok_or_else(|| anyhow!("Invalid Lean binary path"))?;
        fs::copy(resolved_lean, lean_stage_bin.join(fname))?;
    } else if require_lean_bin {
        bail!(
            "Required compiled Lean 4 binary missing: {}",
            resolved_lean.display()
        );
    }

    Ok(())
}

fn collect_relative_nonforbidden_files(base: &Path) -> Result<Vec<String>> {
    if !base.is_dir() {
        bail!("Expected directory missing: {}", base.display());
    }
    let excl: BTreeSet<&str> = [
        "__pycache__",
        ".pytest_cache",
        ".venv",
        ".git",
        ".lake",
        "data",
        "node_modules",
    ]
    .into_iter()
    .collect();

    let mut out = Vec::new();
    fn walk(
        root: &Path,
        cur: &Path,
        excl: &BTreeSet<&str>,
        out: &mut Vec<String>,
    ) -> Result<()> {
        for entry in fs::read_dir(cur)? {
            let entry = entry?;
            let path = entry.path();
            let ft = entry.file_type()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                if !excl.contains(name.to_ascii_lowercase().as_str()) {
                    walk(root, &path, excl, out)?;
                }
            } else if ft.is_file() && !is_forbidden_staged_filename(&name, &[], &[]) {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push(rel);
            }
        }
        Ok(())
    }
    walk(base, base, &excl, &mut out)?;
    out.sort();
    Ok(out)
}

/// Audit every staged file and directory; fail closed on any missing, empty, or forbidden entry.
pub fn verify_staged_payload(
    stage_dir: &Path,
    repo_root: &Path,
    require_lean_bin: bool,
    require_service_bin: bool,
) -> Result<AreaCounts> {
    verify_blank_secret_defaults(repo_root, Some(stage_dir))?;

    let mut forbidden_files: Vec<String> = Vec::new();
    let mut forbidden_dirs: Vec<String> = Vec::new();
    let mut bad_wix_chars: Vec<String> = Vec::new();
    let mut empty_dirs: Vec<String> = Vec::new();
    let mut all_rel_files: Vec<String> = Vec::new();

    fn audit_walk(
        base: &Path,
        cur: &Path,
        forbidden_files: &mut Vec<String>,
        forbidden_dirs: &mut Vec<String>,
        bad_wix_chars: &mut Vec<String>,
        empty_dirs: &mut Vec<String>,
        all_rel_files: &mut Vec<String>,
    ) -> Result<()> {
        let entries: Vec<_> = fs::read_dir(cur)?
            .collect::<std::io::Result<Vec<_>>>()?;
        if cur != base && entries.is_empty() {
            let rel = cur
                .strip_prefix(base)
                .unwrap()
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            empty_dirs.push(rel);
        }
        for entry in entries {
            let path = entry.path();
            let ft = entry.file_type()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let rel_low = rel.to_ascii_lowercase();

            if ft.is_dir() {
                if is_forbidden_staged_dirname(&name, &[]) || rel_low == "backend/data" {
                    forbidden_dirs.push(path.display().to_string());
                }
                if name.contains("$(") || name.contains("!(") {
                    bad_wix_chars.push(path.display().to_string());
                }
                audit_walk(
                    base,
                    &path,
                    forbidden_files,
                    forbidden_dirs,
                    bad_wix_chars,
                    empty_dirs,
                    all_rel_files,
                )?;
            } else if ft.is_file() {
                if is_forbidden_staged_filename(&name, &["server.js"], &[])
                    || rel_low == "frontend/server.js"
                    || rel_low == "backend/requirements.txt"
                {
                    forbidden_files.push(path.display().to_string());
                }
                if name.contains("$(") || name.contains("!(") {
                    bad_wix_chars.push(path.display().to_string());
                }
                all_rel_files.push(rel);
            }
        }
        Ok(())
    }

    audit_walk(
        stage_dir,
        stage_dir,
        &mut forbidden_files,
        &mut forbidden_dirs,
        &mut bad_wix_chars,
        &mut empty_dirs,
        &mut all_rel_files,
    )?;

    if !forbidden_dirs.is_empty() {
        bail!(
            "Refusing to package forbidden directories: {:?}",
            forbidden_dirs
        );
    }
    if !forbidden_files.is_empty() {
        bail!(
            "Refusing to package forbidden runtime/secret files: {:?}",
            forbidden_files
        );
    }
    if !bad_wix_chars.is_empty() {
        bail!(
            "Unsupported WiX preprocessor sequence in staged path(s): {:?}",
            bad_wix_chars
        );
    }
    if !empty_dirs.is_empty() {
        bail!(
            "Refusing to package ghost empty directories (not created on disk by MSI): {:?}",
            empty_dirs
        );
    }

    for rel_tree in ["frontend/public", "docs", "lean_validator/BuilderCost"] {
        let src_list = collect_relative_nonforbidden_files(&repo_root.join(rel_tree))?;
        let stg_list = collect_relative_nonforbidden_files(&stage_dir.join(rel_tree))?;
        if src_list != stg_list {
            let src_set: BTreeSet<_> = src_list.iter().cloned().collect();
            let stg_set: BTreeSet<_> = stg_list.iter().cloned().collect();
            let missing: Vec<_> = src_set.difference(&stg_set).cloned().collect();
            let extra: Vec<_> = stg_set.difference(&src_set).cloned().collect();
            bail!(
                "File parity mismatch in {rel_tree}: missing={:?}, extra={:?}",
                missing,
                extra
            );
        }
    }

    let mut required_exact = vec![
        "README.md",
        "SECURITY.md",
        "backend/.env.example",
        "frontend/public/index.html",
        "frontend/public/app.js",
        "frontend/public/styles.css",
        "frontend/public/favicon.ico",
        "lean_validator/lean-toolchain",
        "lean_validator/lakefile.toml",
        "lean_validator/lake-manifest.json",
        "lean_validator/BuilderCost.lean",
        "lean_validator/Main.lean",
    ];
    if require_lean_bin {
        required_exact.push("lean_validator/.lake/build/bin/buildercost_validator.exe");
    }
    if require_service_bin {
        required_exact.push(SERVICE_EXE_NAME);
    }

    let missing_required: Vec<&str> = required_exact
        .into_iter()
        .filter(|rel| !stage_dir.join(rel).is_file())
        .collect();
    if !missing_required.is_empty() {
        bail!("Missing required staged file(s): {:?}", missing_required);
    }

    let mut counts = AreaCounts::default();
    for rel in &all_rel_files {
        counts.total_files += 1;
        if !rel.contains('/') {
            counts.root += 1;
        } else if rel.starts_with("docs/") {
            counts.docs += 1;
        } else if rel.starts_with("backend/") {
            counts.backend += 1;
        } else if rel.starts_with("frontend/public/") {
            counts.frontend_public += 1;
        } else if rel.starts_with("lean_validator/") {
            counts.lean_validator += 1;
        } else {
            counts.other += 1;
        }
    }

    Ok(counts)
}

fn run_powershell(script: &str, extra_env: &[(&str, &str)]) -> Result<std::process::Output> {
    let mut cmd = command("powershell.exe");
    cmd.env_remove("PSModulePath");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ]);
    cmd.output()
        .context("Failed invoking powershell.exe for Windows MSI/Authenticode inspection")
}

fn ensure_local_codesign_cert(
    subject: &str,
    friendly_name: &str,
    public_cer_out: &Path,
    auto_create: bool,
) -> Result<(String, String)> {
    if let Some(parent) = public_cer_out.parent() {
        fs::create_dir_all(parent)?;
    }
    let ps_script = r#"
$ErrorActionPreference = 'Stop'
Import-Module Microsoft.PowerShell.Security -ErrorAction SilentlyContinue
Import-Module PKI -ErrorAction SilentlyContinue
$subj = $env:BUILDERCOST_CERT_SUBJECT
$friendly = $env:BUILDERCOST_CERT_FRIENDLY
$cerOut = $env:BUILDERCOST_CER_OUT
$autoCreate = $env:BUILDERCOST_AUTO_CREATE -eq '1'
$now = Get-Date

$existing = Get-ChildItem Cert:\CurrentUser\My | Where-Object {
    $_.HasPrivateKey -and
    $_.Subject -eq $subj -and
    $_.NotAfter -gt $now.AddDays(30) -and
    ($_.EnhancedKeyUsageList | Where-Object { $_.ObjectId -eq '1.3.6.1.5.5.7.3.3' })
} | Sort-Object NotAfter -Descending | Select-Object -First 1

if ($null -eq $existing) {
    if (-not $autoCreate) {
        throw "No valid Code Signing certificate found in Cert:\CurrentUser\My matching '$subj'."
    }
    $existing = New-SelfSignedCertificate `
        -Type CodeSigningCert `
        -Subject $subj `
        -FriendlyName $friendly `
        -KeyAlgorithm RSA `
        -KeyLength 4096 `
        -HashAlgorithm SHA256 `
        -KeyExportPolicy Exportable `
        -KeyUsage DigitalSignature `
        -CertStoreLocation 'Cert:\CurrentUser\My' `
        -NotAfter $now.AddYears(5)
}

Export-Certificate -Cert $existing -FilePath $cerOut -Force | Out-Null

$alreadyTrusted = Get-ChildItem Cert:\CurrentUser\TrustedPublisher -ErrorAction SilentlyContinue |
    Where-Object { $_.Thumbprint -eq $existing.Thumbprint } | Select-Object -First 1
if ($null -eq $alreadyTrusted) {
    Import-Certificate -FilePath $cerOut -CertStoreLocation 'Cert:\CurrentUser\TrustedPublisher' | Out-Null
}

@{
    thumbprint = $existing.Thumbprint
    subject = $existing.Subject
    not_after = $existing.NotAfter.ToString('o')
} | ConvertTo-Json -Compress
"#;

    let cer_str = public_cer_out.to_string_lossy().into_owned();
    let auto_str = if auto_create { "1" } else { "0" };
    let res = run_powershell(
        ps_script,
        &[
            ("BUILDERCOST_CERT_SUBJECT", subject),
            ("BUILDERCOST_CERT_FRIENDLY", friendly_name),
            ("BUILDERCOST_CER_OUT", &cer_str),
            ("BUILDERCOST_AUTO_CREATE", auto_str),
        ],
    )?;
    if !res.status.success() {
        let stderr = String::from_utf8_lossy(&res.stderr);
        let stdout = String::from_utf8_lossy(&res.stdout);
        bail!(
            "Failed resolving/creating Code Signing certificate: {}",
            if !stderr.trim().is_empty() {
                stderr.trim()
            } else {
                stdout.trim()
            }
        );
    }
    let last_line = String::from_utf8_lossy(&res.stdout)
        .lines()
        .last()
        .unwrap_or("")
        .trim()
        .to_string();
    let parsed: Value = serde_json::from_str(&last_line)
        .with_context(|| format!("Invalid JSON from code signing cert script: {last_line}"))?;
    let thumb = parsed["thumbprint"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let subj = parsed["subject"].as_str().unwrap_or("").to_string();
    Ok((thumb, subj))
}

fn sign_file_with_signtool(
    target_path: &Path,
    signtool_exe: &Path,
    thumbprint: Option<&str>,
    pfx_path: Option<&Path>,
    pfx_unlock: Option<&str>,
    description: &str,
) -> Result<String> {
    if !target_path.is_file() {
        bail!("Cannot sign missing file: {}", target_path.display());
    }
    let build_base_args = |use_machine_store: bool| -> Result<Vec<String>> {
        let mut base = vec![
            "sign".to_string(),
            "/fd".to_string(),
            "SHA256".to_string(),
            "/d".to_string(),
            description.to_string(),
            "/du".to_string(),
            DEFAULT_INFO_URL.to_string(),
        ];
        if let Some(pfx) = pfx_path {
            base.push("/f".to_string());
            base.push(pfx.to_string_lossy().into_owned());
            if let Some(pw) = pfx_unlock.filter(|s| !s.is_empty()) {
                base.push("/p".to_string());
                base.push(pw.to_string());
            }
        } else if let Some(tp) = thumbprint.filter(|s| !s.is_empty()) {
            let norm = normalize_thumbprint(tp)?;
            if use_machine_store {
                base.push("/sm".to_string());
            }
            base.push("/s".to_string());
            base.push("My".to_string());
            base.push("/sha1".to_string());
            base.push(norm);
        } else {
            bail!("Either thumbprint or pfx_path must be supplied for signing.");
        }
        Ok(base)
    };

    let mut base_args = build_base_args(false)?;
    let target_str = target_path.to_string_lossy().into_owned();
    let mut last_err = String::new();
    let mut tried_machine_store = false;

    'store_retry: loop {
        for tsa in TIMESTAMP_SERVERS {
            let mut args = base_args.clone();
            args.push("/tr".to_string());
            args.push(tsa.to_string());
            args.push("/td".to_string());
            args.push("SHA256".to_string());
            args.push(target_str.clone());
            let res = command(signtool_exe)
                .args(&args)
                .output()
                .with_context(|| format!("Failed spawning signtool for {}", target_path.display()))?;
            if res.status.success() {
                return Ok(tsa.to_string());
            }
            let err_s = String::from_utf8_lossy(&res.stderr);
            let out_s = String::from_utf8_lossy(&res.stdout);
            last_err = if !err_s.trim().is_empty() {
                err_s.trim().to_string()
            } else {
                out_s.trim().to_string()
            };
            if pfx_path.is_none()
                && !tried_machine_store
                && last_err
                    .to_ascii_lowercase()
                    .contains("no certificates were found")
            {
                tried_machine_store = true;
                base_args = build_base_args(true)?;
                continue 'store_retry;
            }
            if is_fatal_non_tsa_signtool_error(&last_err) {
                bail!(
                    "signtool sign failed for {} (exit {:?}): {last_err}",
                    target_path.file_name().unwrap_or_default().to_string_lossy(),
                    res.status.code()
                );
            }
        }
        break;
    }

    println!(
        "[MSI:WARN] RFC 3161 timestamp servers unreachable ({last_err}); signing with SHA-256 without external TSA..."
    );
    let mut no_ts_args = base_args;
    no_ts_args.push(target_str);
    let res = command(signtool_exe).args(&no_ts_args).output()?;
    if !res.status.success() {
        let err_s = String::from_utf8_lossy(&res.stderr);
        let out_s = String::from_utf8_lossy(&res.stdout);
        let detail = if !err_s.trim().is_empty() {
            err_s.trim().to_string()
        } else {
            out_s.trim().to_string()
        };
        bail!(
            "signtool sign failed for {} (exit {:?}): {detail}",
            target_path.file_name().unwrap_or_default().to_string_lossy(),
            res.status.code()
        );
    }
    Ok(String::new())
}

fn verify_authenticode_signature(
    target_path: &Path,
    expected_thumbprint: Option<&str>,
    require_trusted_root: bool,
) -> Result<AuthenticodeInfo> {
    let ps_script = r#"
$ErrorActionPreference = 'Stop'
$sig = Get-AuthenticodeSignature -FilePath $env:BUILDERCOST_TARGET_FILE
$hasEku = $false
if ($sig.SignerCertificate) {
    $eku = $sig.SignerCertificate.EnhancedKeyUsageList | Where-Object { $_.ObjectId -eq '1.3.6.1.5.5.7.3.3' }
    $hasEku = ($null -ne $eku)
}
@{
    status = [string]$sig.Status
    status_message = [string]$sig.StatusMessage
    signature_type = [string]$sig.SignatureType
    signer_thumbprint = if ($sig.SignerCertificate) { [string]$sig.SignerCertificate.Thumbprint } else { '' }
    signer_subject = if ($sig.SignerCertificate) { [string]$sig.SignerCertificate.Subject } else { '' }
    signer_not_before_utc = if ($sig.SignerCertificate) { $sig.SignerCertificate.NotBefore.ToUniversalTime().ToString('o') } else { '' }
    signer_not_after_utc = if ($sig.SignerCertificate) { $sig.SignerCertificate.NotAfter.ToUniversalTime().ToString('o') } else { '' }
    has_code_signing_eku = [bool]$hasEku
    timestamper_subject = if ($sig.TimeStamperCertificate) { [string]$sig.TimeStamperCertificate.Subject } else { '' }
} | ConvertTo-Json -Compress
"#;
    let target_str = target_path.to_string_lossy().into_owned();
    let res = run_powershell(ps_script, &[("BUILDERCOST_TARGET_FILE", &target_str)])?;
    if !res.status.success() {
        bail!(
            "Get-AuthenticodeSignature failed for {}: {}",
            target_path.display(),
            String::from_utf8_lossy(&res.stderr).trim()
        );
    }
    let last_line = String::from_utf8_lossy(&res.stdout)
        .lines()
        .last()
        .unwrap_or("")
        .trim()
        .to_string();
    let info: AuthenticodeInfo = serde_json::from_str(&last_line)
        .with_context(|| format!("Invalid JSON from Get-AuthenticodeSignature: {last_line}"))?;
    validate_authenticode_info_strict(
        &info,
        &target_str,
        expected_thumbprint,
        None,
        require_trusted_root,
    )?;
    Ok(info)
}

fn export_public_cer_from_signed_file(signed_path: &Path, cer_out: &Path) -> Result<PathBuf> {
    if let Some(parent) = cer_out.parent() {
        fs::create_dir_all(parent)?;
    }
    let ps_script = r#"
$ErrorActionPreference = 'Stop'
$sig = Get-AuthenticodeSignature -FilePath $env:BUILDERCOST_SIGNED_FILE
if ($null -eq $sig.SignerCertificate) {
    throw "No SignerCertificate present on $env:BUILDERCOST_SIGNED_FILE"
}
$bytes = $sig.SignerCertificate.Export([System.Security.Cryptography.X509Certificates.X509ContentType]::Cert)
[System.IO.File]::WriteAllBytes($env:BUILDERCOST_CER_OUT, $bytes)
"#;
    let signed_str = signed_path.to_string_lossy().into_owned();
    let cer_str = cer_out.to_string_lossy().into_owned();
    let res = run_powershell(
        ps_script,
        &[
            ("BUILDERCOST_SIGNED_FILE", &signed_str),
            ("BUILDERCOST_CER_OUT", &cer_str),
        ],
    )?;
    if !res.status.success() || !cer_out.is_file() {
        bail!(
            "Failed exporting public signer certificate: {}",
            String::from_utf8_lossy(&res.stderr).trim()
        );
    }
    Ok(cer_out.to_path_buf())
}

pub fn verify_msi_file_table_count(msi_path: &Path, expected_count: usize) -> Result<usize> {
    let ps_script = r#"
$ErrorActionPreference = 'Stop'
$wi = New-Object -ComObject WindowsInstaller.Installer
$db = $wi.OpenDatabase($env:BUILDERCOST_MSI_PATH, 0)
$view = $db.OpenView("SELECT File FROM File")
$view.Execute()
$count = 0
while ($null -ne ($rec = $view.Fetch())) { $count++ }
$view.Close()
[System.Runtime.InteropServices.Marshal]::ReleaseComObject($view) | Out-Null
[System.Runtime.InteropServices.Marshal]::ReleaseComObject($db) | Out-Null
[System.Runtime.InteropServices.Marshal]::ReleaseComObject($wi) | Out-Null
Write-Output $count
"#;
    let msi_str = msi_path.to_string_lossy().into_owned();
    let res = run_powershell(ps_script, &[("BUILDERCOST_MSI_PATH", &msi_str)])?;
    if !res.status.success() {
        bail!(
            "Failed reading MSI File table: {}",
            String::from_utf8_lossy(&res.stderr).trim()
        );
    }
    let last_line = String::from_utf8_lossy(&res.stdout)
        .lines()
        .last()
        .unwrap_or("")
        .trim()
        .to_string();
    let actual: usize = last_line
        .parse()
        .with_context(|| format!("Invalid File table count '{last_line}'"))?;
    if actual != expected_count {
        bail!("MSI File table count mismatch: expected {expected_count}, found {actual}");
    }
    Ok(actual)
}

fn value_as_vec_objects(val: &Value) -> Vec<Value> {
    if val.is_object() {
        vec![val.clone()]
    } else if let Some(arr) = val.as_array() {
        arr.iter().filter(|v| v.is_object()).cloned().collect()
    } else {
        Vec::new()
    }
}

fn value_as_vec_strings(val: &Value) -> Vec<String> {
    if let Some(s) = val.as_str() {
        vec![s.to_string()]
    } else if let Some(arr) = val.as_array() {
        arr.iter()
            .filter_map(|v| v.as_str().map(ToOwned::to_owned))
            .collect()
    } else {
        Vec::new()
    }
}

fn contains_ascii_ci_word(haystack: &str, needle: &str) -> bool {
    let low = haystack.to_ascii_lowercase();
    let nlow = needle.to_ascii_lowercase();
    let bytes = low.as_bytes();
    let mut start = 0usize;
    while let Some(pos) = low[start..].find(&nlow) {
        let abs = start + pos;
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let after = abs + nlow.len();
        let right_ok = after == bytes.len() || !bytes[after].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + nlow.len();
    }
    false
}

pub fn verify_msi_service_tables(msi_path: &Path) -> Result<Value> {
    let ps_script = r#"
$ErrorActionPreference = 'Stop'
$wi = New-Object -ComObject WindowsInstaller.Installer
$db = $wi.OpenDatabase($env:BUILDERCOST_MSI_PATH, 0)

function Get-MsiString($rec, [int]$idx) {
    $v = $rec.GetType().InvokeMember('StringData', 'GetProperty', $null, $rec, @($idx))
    if ($null -eq $v) { return '' }
    return [string]$v
}

$si = $db.GetType().InvokeMember('SummaryInformation', 'GetProperty', $null, $db, @(0))
$wordCount = [int]$si.GetType().InvokeMember('Property', 'GetProperty', $null, $si, @(15))

$props = @{}
$vp = $db.OpenView("SELECT Property, Value FROM Property WHERE Property='ALLUSERS' OR Property='MSIUSEREALADMINDETECTION' OR Property='LAUNCH_BROWSER_ON_INSTALL' OR Property='MSIFASTINSTALL'")
$vp.Execute()
while ($null -ne ($r = $vp.Fetch())) {
    $props[(Get-MsiString $r 1)] = (Get-MsiString $r 2)
}
$vp.Close()

$launchConds = @()
$vlc = $db.OpenView("SELECT Condition FROM LaunchCondition")
$vlc.Execute()
while ($null -ne ($r = $vlc.Fetch())) {
    $launchConds += (Get-MsiString $r 1)
}
$vlc.Close()

$shieldControls = @()
$vctrl = $db.OpenView("SELECT Dialog_, Control, Attributes FROM Control WHERE Control='Install'")
$vctrl.Execute()
while ($null -ne ($r = $vctrl.Fetch())) {
    $attrs = [int](Get-MsiString $r 3)
    if (($attrs -band 8388608) -ne 0) {
        $shieldControls += ((Get-MsiString $r 1) + '.' + (Get-MsiString $r 2))
    }
}
$vctrl.Close()

$svcInstall = @()
$v1 = $db.OpenView("SELECT Name, DisplayName, ServiceType, StartType, Component_ FROM ServiceInstall")
$v1.Execute()
while ($null -ne ($r = $v1.Fetch())) {
    $svcInstall += [PSCustomObject]@{
        name = (Get-MsiString $r 1)
        display_name = (Get-MsiString $r 2)
        service_type = (Get-MsiString $r 3)
        start_type = (Get-MsiString $r 4)
        component = (Get-MsiString $r 5)
    }
}
$v1.Close()

$svcControl = @()
$v2 = $db.OpenView("SELECT Name, Event, Wait FROM ServiceControl")
$v2.Execute()
while ($null -ne ($r = $v2.Fetch())) {
    $svcControl += [PSCustomObject]@{
        name = (Get-MsiString $r 1)
        event = (Get-MsiString $r 2)
        wait = (Get-MsiString $r 3)
    }
}
$v2.Close()

$browserExec = @()
$v3 = $db.OpenView("SELECT Action, Condition, Sequence FROM InstallExecuteSequence WHERE Action='LaunchBrowserAfterInstall'")
$v3.Execute()
while ($null -ne ($r = $v3.Fetch())) {
    $browserExec += [PSCustomObject]@{
        action = (Get-MsiString $r 1)
        condition = (Get-MsiString $r 2)
        sequence = (Get-MsiString $r 3)
    }
}
$v3.Close()

$browserUi = @()
$v4 = $db.OpenView("SELECT Action, Condition, Sequence FROM InstallUISequence WHERE Action='LaunchBrowserAfterInstall'")
$v4.Execute()
while ($null -ne ($r = $v4.Fetch())) {
    $browserUi += [PSCustomObject]@{
        action = (Get-MsiString $r 1)
        condition = (Get-MsiString $r 2)
        sequence = (Get-MsiString $r 3)
    }
}
$v4.Close()

$rootDriveAction = @()
$v5 = $db.OpenView("SELECT Action, Source, Target FROM CustomAction WHERE Action='SetROOTDRIVE'")
$v5.Execute()
while ($null -ne ($r = $v5.Fetch())) {
    $rootDriveAction += [PSCustomObject]@{
        action = (Get-MsiString $r 1)
        source = (Get-MsiString $r 2)
        target = (Get-MsiString $r 3)
    }
}
$v5.Close()

$uiSeqMap = @{}
$v6 = $db.OpenView("SELECT Action, Sequence FROM InstallUISequence WHERE Action='SetROOTDRIVE' OR Action='CostInitialize' OR Action='AppSearch' OR Action='UninstallLegacyPerUserMsi'")
$v6.Execute()
while ($null -ne ($r = $v6.Fetch())) {
    $uiSeqMap[(Get-MsiString $r 1)] = [int](Get-MsiString $r 2)
}
$v6.Close()

$execSeqMap = @{}
$v7 = $db.OpenView("SELECT Action, Sequence FROM InstallExecuteSequence WHERE Action='SetROOTDRIVE' OR Action='CostInitialize' OR Action='AppSearch' OR Action='UninstallLegacyPerUserMsi'")
$v7.Execute()
while ($null -ne ($r = $v7.Fetch())) {
    $execSeqMap[(Get-MsiString $r 1)] = [int](Get-MsiString $r 2)
}
$v7.Close()

foreach ($obj in @($vp, $vlc, $vctrl, $v1, $v2, $v3, $v4, $v5, $v6, $v7, $si, $db, $wi)) {
    [System.Runtime.InteropServices.Marshal]::ReleaseComObject($obj) | Out-Null
}

@{
    word_count = $wordCount
    properties = $props
    launch_conditions = $launchConds
    uac_shield_controls = $shieldControls
    service_install = $svcInstall
    service_control = $svcControl
    browser_exec_action = $browserExec
    browser_ui_action = $browserUi
    rootdrive_action = $rootDriveAction
    ui_sequences = $uiSeqMap
    exec_sequences = $execSeqMap
} | ConvertTo-Json -Depth 4 -Compress
"#;
    let msi_str = msi_path.to_string_lossy().into_owned();
    let res = run_powershell(ps_script, &[("BUILDERCOST_MSI_PATH", &msi_str)])?;
    if !res.status.success() {
        bail!(
            "Failed inspecting MSI service/UAC tables: {}",
            String::from_utf8_lossy(&res.stderr).trim()
        );
    }
    let last_line = String::from_utf8_lossy(&res.stdout)
        .lines()
        .last()
        .unwrap_or("")
        .trim()
        .to_string();
    let data: Value = serde_json::from_str(&last_line)
        .with_context(|| format!("Invalid JSON from MSI table inspection: {last_line}"))?;

    let word_count = data["word_count"].as_i64().unwrap_or(0);
    if (word_count & 8) != 0 {
        bail!(
            "MSI SummaryInformation WordCount={word_count} has bit 0x08 (NoElevatedPrivileges) set; UAC auto-elevation disabled!"
        );
    }

    let props = &data["properties"];
    if props["ALLUSERS"].as_str() != Some("1") {
        bail!("MSI missing ALLUSERS=1 property for per-machine UAC elevation: {props}");
    }
    if props["MSIUSEREALADMINDETECTION"].as_str() != Some("1") {
        bail!("MSI missing MSIUSEREALADMINDETECTION=1 property: {props}");
    }
    let fast_install_flags: i64 = props["MSIFASTINSTALL"]
        .as_str()
        .unwrap_or("0")
        .trim()
        .parse()
        .unwrap_or(0);
    if (fast_install_flags & 1) == 0 {
        bail!("MSI missing MSIFASTINSTALL with bit 1 (skip slow VSS System Restore point): {props}");
    }

    for cond in value_as_vec_strings(&data["launch_conditions"]) {
        if contains_ascii_ci_word(&cond, "Privileged") || contains_ascii_ci_word(&cond, "AdminUser") {
            bail!(
                "MSI LaunchCondition '{cond}' blocks standard users BEFORE Windows UAC elevation prompt can appear!"
            );
        }
    }

    let shield_controls = value_as_vec_strings(&data["uac_shield_controls"]);
    if shield_controls.is_empty() {
        bail!("MSI WixUI is missing an Install button with UAC ElevationShield (0x00800000) enabled.");
    }

    let install_rows = value_as_vec_objects(&data["service_install"]);
    let control_rows = value_as_vec_objects(&data["service_control"]);
    let browser_exec_rows = value_as_vec_objects(&data["browser_exec_action"]);
    let browser_ui_rows = value_as_vec_objects(&data["browser_ui_action"]);

    let matching_install: Vec<&Value> = install_rows
        .iter()
        .filter(|r| {
            r["name"].as_str() == Some(WINDOWS_SERVICE_NAME)
                && r["display_name"].as_str() == Some(WINDOWS_SERVICE_DISPLAY_NAME)
        })
        .collect();
    if matching_install.is_empty() {
        bail!(
            "MSI ServiceInstall table missing '{WINDOWS_SERVICE_NAME}': {:?}",
            install_rows
        );
    }
    let svc_type = matching_install[0]["service_type"].as_str().unwrap_or("");
    let start_type = matching_install[0]["start_type"].as_str().unwrap_or("");
    if svc_type != "16" || start_type != "2" {
        bail!(
            "MSI ServiceInstall expected ownProcess (16) & auto-start (2), got: {}",
            matching_install[0]
        );
    }

    let matching_control: Vec<&Value> = control_rows
        .iter()
        .filter(|r| r["name"].as_str() == Some(WINDOWS_SERVICE_NAME))
        .collect();
    if matching_control.is_empty() {
        bail!(
            "MSI ServiceControl table missing '{WINDOWS_SERVICE_NAME}': {:?}",
            control_rows
        );
    }

    if browser_ui_rows
        .first()
        .and_then(|r| r["action"].as_str())
        != Some("LaunchBrowserAfterInstall")
    {
        bail!(
            "MSI InstallUISequence missing LaunchBrowserAfterInstall action: {:?}",
            browser_ui_rows
        );
    }
    if browser_exec_rows
        .first()
        .and_then(|r| r["action"].as_str())
        != Some("LaunchBrowserAfterInstall")
    {
        bail!(
            "MSI InstallExecuteSequence missing LaunchBrowserAfterInstall action: {:?}",
            browser_exec_rows
        );
    }

    let rootdrive_rows = value_as_vec_objects(&data["rootdrive_action"]);
    let rd_ok = rootdrive_rows.first().is_some_and(|r| {
        r["source"].as_str() == Some("ROOTDRIVE")
            && r["target"].as_str() == Some("[WindowsVolume]")
    });
    if !rd_ok {
        bail!(
            "MSI CustomAction table missing SetROOTDRIVE -> [WindowsVolume] fast-costing action: {:?}",
            rootdrive_rows
        );
    }

    for (seq_label, seq_map) in [
        ("InstallUISequence", &data["ui_sequences"]),
        ("InstallExecuteSequence", &data["exec_sequences"]),
    ] {
        let rd_seq = seq_map["SetROOTDRIVE"].as_i64().unwrap_or(i64::MAX);
        let cost_seq = seq_map["CostInitialize"].as_i64().unwrap_or(0);
        if rd_seq >= cost_seq || cost_seq <= 0 {
            bail!(
                "MSI {seq_label} must schedule SetROOTDRIVE ({rd_seq}) strictly before CostInitialize ({cost_seq}) to prevent multi-minute drive-enumeration stalls!"
            );
        }
        let app_seq = seq_map["AppSearch"].as_i64().unwrap_or(0);
        let legacy_seq = seq_map["UninstallLegacyPerUserMsi"].as_i64().unwrap_or(0);
        if legacy_seq <= app_seq || app_seq <= 0 {
            bail!(
                "MSI {seq_label} must schedule UninstallLegacyPerUserMsi ({legacy_seq}) strictly after AppSearch ({app_seq}) so LEGACY_PER_USER_INSTALLFOLDER is populated!"
            );
        }
    }

    Ok(json!({
        "service_name": WINDOWS_SERVICE_NAME,
        "display_name": WINDOWS_SERVICE_DISPLAY_NAME,
        "service_type": svc_type.parse::<i64>().unwrap_or(16),
        "start_type": start_type.parse::<i64>().unwrap_or(2),
        "startup_type": "auto",
        "service_control_event": matching_control[0]["event"].as_str().unwrap_or("0").parse::<i64>().unwrap_or(0),
        "uac_auto_elevation": true,
        "fast_install_flags": fast_install_flags,
        "rootdrive_pre_cost_fast_path": true,
        "summary_word_count": word_count,
        "uac_shield_controls": shield_controls,
        "auto_open_browser_on_install": true,
        "browser_ui_condition": browser_ui_rows[0]["condition"].as_str().unwrap_or(""),
        "browser_exec_condition": browser_exec_rows[0]["condition"].as_str().unwrap_or(""),
    }))
}

pub fn run_wix_ice_validation(wix_exe: &Path, msi_path: &Path) -> Result<(usize, Vec<String>)> {
    let msi_str = msi_path.to_string_lossy().into_owned();
    let res = command(wix_exe)
        .args(["msi", "validate", &msi_str])
        .output()
        .context("Failed executing `wix msi validate`")?;
    let code = res.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&res.stdout);
    let stderr = String::from_utf8_lossy(&res.stderr);
    parse_wix_ice_output(code, &stdout, &stderr)
}

fn extract_ice_code(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        let left_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if left_ok
            && line[i..].len() >= 4
            && line[i..i + 3].eq_ignore_ascii_case("ICE")
            && bytes[i + 3].is_ascii_digit()
        {
            let mut end = i + 3;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
            if right_ok {
                return line[i..end].to_ascii_uppercase();
            }
        }
        i += 1;
    }
    "OTHER".to_string()
}

pub fn build_msi(opts: MsiBuildOptions) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let repo_root = opts.repo_root.unwrap_or_else(detect_repo_root);
    let output_dir = if opts.output_dir.is_absolute() {
        opts.output_dir
    } else {
        repo_root.join(&opts.output_dir)
    };
    let wxs_path = repo_root.join("installer").join("Product.wxs");
    if !wxs_path.is_file() {
        bail!("Required WiX source missing: {}", wxs_path.display());
    }

    let wix_exe = resolve_wix_exe()?;
    let ver_out = command(&wix_exe)
        .arg("--version")
        .output()
        .context("Failed executing `wix --version`")?;
    if !ver_out.status.success() {
        bail!("`wix --version` failed with exit {:?}", ver_out.status.code());
    }
    println!(
        "[MSI] Using WiX Toolset: {} ({})",
        wix_exe.display(),
        String::from_utf8_lossy(&ver_out.stdout).trim()
    );
    ensure_wix_ui_extension(&wix_exe)?;

    let lean_bin = ensure_lean_binary(&repo_root, opts.skip_lean_build)?;
    let service_bin = build_service_host(&repo_root, &opts.version, opts.skip_service_build)?;

    let stage_dir = repo_root.join("dist").join("msi-stage");
    let gen_wxs = repo_root
        .join("dist")
        .join("msi-gen")
        .join("GeneratedPayload.wxs");
    fs::create_dir_all(&output_dir)?;

    println!(
        "[MSI] Staging self-contained all-Rust payload into {} ...",
        stage_dir.display()
    );
    stage_payload(
        &repo_root,
        &stage_dir,
        Some(&lean_bin),
        Some(&service_bin),
        true,
        true,
    )?;

    let area_counts = verify_staged_payload(&stage_dir, &repo_root, true, true)?;
    println!(
        "[MSI] Security & parity gates PASSED: {} files verified (root={}, docs={}, backend={}, frontend_public={}, lean_validator={}).",
        area_counts.total_files,
        area_counts.root,
        area_counts.docs,
        area_counts.backend,
        area_counts.frontend_public,
        area_counts.lean_validator,
    );

    let mut signtool_exe: Option<PathBuf> = None;
    let raw_thumbprint = if !opts.sign_thumbprint.trim().is_empty() {
        opts.sign_thumbprint.trim().to_string()
    } else {
        std::env::var("MSI_SIGN_THUMBPRINT")
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let mut resolved_thumbprint = if raw_thumbprint.is_empty() {
        String::new()
    } else {
        normalize_thumbprint(&raw_thumbprint)?
    };
    let mut resolved_pfx: Option<PathBuf> = None;
    let resolved_pfx_unlock = if !opts.sign_pfx_password.is_empty() {
        opts.sign_pfx_password.clone()
    } else {
        std::env::var("MSI_SIGN_PFX_PASSWORD").unwrap_or_default()
    };
    let mut _temp_pfx_guard: Option<TempPfxGuard> = None;
    let mut _temp_ts_guard: Option<TempDirGuard> = None;
    let mut public_cer_path: Option<PathBuf> = None;
    let mut resolved_trusted_signing: Option<(PathBuf, PathBuf)> = None;

    let ts_endpoint = if !opts.trusted_signing_endpoint.trim().is_empty() {
        opts.trusted_signing_endpoint.trim().to_string()
    } else {
        std::env::var("AZURE_TRUSTED_SIGNING_ENDPOINT")
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let ts_account = if !opts.trusted_signing_account.trim().is_empty() {
        opts.trusted_signing_account.trim().to_string()
    } else {
        std::env::var("AZURE_TRUSTED_SIGNING_ACCOUNT")
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let ts_profile = if !opts.trusted_signing_profile.trim().is_empty() {
        opts.trusted_signing_profile.trim().to_string()
    } else {
        std::env::var("AZURE_TRUSTED_SIGNING_PROFILE")
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let require_trusted_root = opts.require_trusted_cert
        || env_flag_truthy("MSI_REQUIRE_TRUSTED_CERT")
        || !ts_endpoint.is_empty();

    if !opts.allow_unsigned {
        let st = resolve_signtool_exe()?;
        println!("[MSI] Using SignTool: {}", st.display());
        signtool_exe = Some(st.clone());

        let pfx_arg = if !opts.sign_pfx.trim().is_empty() {
            opts.sign_pfx.trim().to_string()
        } else {
            std::env::var("MSI_SIGN_PFX_PATH")
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        let pfx_b64 = std::env::var("MSI_SIGN_PFX_BASE64")
            .unwrap_or_default()
            .trim()
            .to_string();

        if !ts_endpoint.is_empty() || !ts_account.is_empty() || !ts_profile.is_empty() {
            let dlib = resolve_trusted_signing_dlib(&opts.trusted_signing_dlib)?;
            let ts_cfg = TrustedSigningConfig {
                endpoint: ts_endpoint.clone(),
                account_name: ts_account.clone(),
                certificate_profile_name: ts_profile.clone(),
                dlib_path: dlib.clone(),
            };
            let metadata_json = build_trusted_signing_metadata_json(&ts_cfg)?;
            let tmp_dir = create_private_signing_workdir(&output_dir, "buildercost_ts")?;
            let metadata_path = tmp_dir.join("trusted_signing_metadata.json");
            write_exclusive_file(&metadata_path, metadata_json.as_bytes())?;
            resolved_trusted_signing = Some((dlib.clone(), metadata_path));
            _temp_ts_guard = Some(TempDirGuard { dir: tmp_dir });
            println!("[MSI] Microsoft Artifact Signing configured (public-trust mode enabled).");
        } else if !pfx_arg.is_empty() {
            let p = PathBuf::from(&pfx_arg);
            if !p.is_file() {
                bail!("Signing PFX file not found: {}", p.display());
            }
            resolved_pfx = Some(p);
        } else if !pfx_b64.is_empty() {
            let decoded = decode_base64(&pfx_b64)
                .context("Failed decoding MSI_SIGN_PFX_BASE64")?;
            let tmp_dir = create_private_signing_workdir(&output_dir, "buildercost_sign")?;
            let pfx_path = tmp_dir.join("codesign.pfx");
            write_exclusive_file(&pfx_path, &decoded)?;
            resolved_pfx = Some(pfx_path.clone());
            _temp_pfx_guard = Some(TempPfxGuard {
                dir: tmp_dir,
                pfx_path,
            });
        } else if resolved_thumbprint.is_empty() {
            if require_trusted_root {
                bail!(
                    "--require-trusted-cert / MSI_REQUIRE_TRUSTED_CERT is enabled, refusing to fall back to a local self-signed certificate. Configure Microsoft Artifact Signing (AZURE_TRUSTED_SIGNING_ENDPOINT / ACCOUNT / PROFILE), a trusted PFX (--sign-pfx / MSI_SIGN_PFX_BASE64), or a trusted cert store thumbprint (--sign-thumbprint / MSI_SIGN_THUMBPRINT)."
                );
            }
            let cer_out = output_dir.join("BuilderCostStudio-CodeSigning.cer");
            let (tp, _resolved_subject) = ensure_local_codesign_cert(
                &opts.sign_subject,
                DEFAULT_SIGN_FRIENDLY_NAME,
                &cer_out,
                true,
            )?;
            resolved_thumbprint = tp;
            public_cer_path = Some(cer_out);
            println!("[MSI] Code Signing certificate ready (public .cer exported).");
        }

        for (exe_path, exe_desc) in [
            (
                stage_dir.join(SERVICE_EXE_NAME),
                "BuilderCost Studio Windows Service Host",
            ),
            (
                stage_dir
                    .join("lean_validator")
                    .join(".lake")
                    .join("build")
                    .join("bin")
                    .join("buildercost_validator.exe"),
                "BuilderCost Studio Lean 4 Formal Validator",
            ),
        ] {
            let exe_tsa = if let Some((dlib, metadata)) = resolved_trusted_signing.as_ref() {
                sign_file_with_trusted_signing(&exe_path, &st, dlib, metadata, exe_desc)?
            } else {
                sign_file_with_signtool(
                    &exe_path,
                    &st,
                    if resolved_thumbprint.is_empty() {
                        None
                    } else {
                        Some(&resolved_thumbprint)
                    },
                    resolved_pfx.as_deref(),
                    if resolved_pfx_unlock.is_empty() {
                        None
                    } else {
                        Some(&resolved_pfx_unlock)
                    },
                    exe_desc,
                )?
            };
            let exe_sig = verify_authenticode_signature(
                &exe_path,
                if resolved_thumbprint.is_empty() {
                    None
                } else {
                    Some(&resolved_thumbprint)
                },
                require_trusted_root,
            )?;
            println!(
                "[MSI] Signed staged executable {}: status={}, tsa={}, thumbprint={}",
                exe_path.file_name().unwrap_or_default().to_string_lossy(),
                exe_sig.status,
                if exe_tsa.is_empty() { "none" } else { &exe_tsa },
                exe_sig.signer_thumbprint
            );
        }
    }

    verify_staged_executables_launchable(&stage_dir)?;

    let (dir_rel_list, file_entries) = generate_wix_payload_fragment(&stage_dir, &gen_wxs)?;
    let total_bytes: u64 = file_entries.iter().map(|e| e.size).sum();
    let staged_mb = total_bytes as f64 / (1024.0 * 1024.0);
    println!(
        "[MSI] Generated explicit WiX manifest ({}): {} files across {} subdirectories ({staged_mb:.2} MB uncompressed).",
        gen_wxs.file_name().unwrap_or_default().to_string_lossy(),
        file_entries.len(),
        dir_rel_list.len(),
    );

    let msi_name = format!("BuilderCostStudio-{}-x64.msi", opts.version);
    let msi_path = output_dir.join(&msi_name);
    let sha_path = output_dir.join(format!("{msi_name}.sha256"));
    let manifest_path = output_dir.join(format!("BuilderCostStudio-{}-x64.manifest.json", opts.version));

    let wix_status = command(&wix_exe)
        .args([
            "build",
            "-arch",
            "x64",
            "-ext",
            "WixToolset.UI.wixext",
            "-d",
            &format!("ProductVersion={}", opts.version),
            "-b",
            &format!("StageDir={}", stage_dir.display()),
            "-o",
            &msi_path.to_string_lossy(),
            &wxs_path.to_string_lossy(),
            &gen_wxs.to_string_lossy(),
        ])
        .current_dir(&repo_root)
        .status()
        .context("Failed executing `wix build`")?;
    if !wix_status.success() || !msi_path.is_file() {
        bail!("WiX build failed with exit code {:?}", wix_status.code());
    }

    let wixpdb = msi_path.with_extension("wixpdb");
    if wixpdb.is_file() {
        let _ = fs::remove_file(&wixpdb);
    }

    let msi_file_count = verify_msi_file_table_count(&msi_path, file_entries.len())?;
    println!("[MSI] Verified MSI File table count == {msi_file_count} (exact 1:1 match).");

    let service_table_info = verify_msi_service_tables(&msi_path)?;
    println!(
        "[MSI] Verified Windows Service & UAC MSI tables: ServiceName={}, UACAutoElevate={}, ShieldControls={}, AutoOpenBrowser=True.",
        service_table_info["service_name"],
        service_table_info["uac_auto_elevation"],
        service_table_info["uac_shield_controls"]
    );

    let mut ice_errors = 0usize;
    let mut ice_warnings = Vec::new();
    if !opts.skip_ice_validation {
        println!("[MSI] Running WiX v5 ICE validation (`wix msi validate`)...");
        let (errs, warns) = run_wix_ice_validation(&wix_exe, &msi_path)?;
        ice_errors = errs;
        ice_warnings = warns;
        let mut warn_summary: BTreeMap<String, usize> = BTreeMap::new();
        for w in &ice_warnings {
            *warn_summary.entry(extract_ice_code(w)).or_insert(0) += 1;
        }
        println!(
            "[MSI] WiX ICE validation PASSED: 0 errors, {} informational warning(s) ({:?}).",
            ice_warnings.len(),
            warn_summary
        );
    }

    let mut signing_result = SigningResult {
        signed: false,
        thumbprint: String::new(),
        subject: String::new(),
        timestamp_server: String::new(),
        status: "NotSigned".to_string(),
        status_message: "Built with --allow-unsigned".to_string(),
        public_cer_path: None,
    };

    if !opts.allow_unsigned {
        if let Some(st) = signtool_exe.as_deref() {
            println!("[MSI] Authenticode-signing {msi_name} with SHA-256 + RFC 3161 timestamp...");
            let msi_tsa = if let Some((dlib, metadata)) = resolved_trusted_signing.as_ref() {
                sign_file_with_trusted_signing(
                    &msi_path,
                    st,
                    dlib,
                    metadata,
                    DEFAULT_DESCRIPTION,
                )?
            } else {
                sign_file_with_signtool(
                    &msi_path,
                    st,
                    if resolved_thumbprint.is_empty() {
                        None
                    } else {
                        Some(&resolved_thumbprint)
                    },
                    resolved_pfx.as_deref(),
                    if resolved_pfx_unlock.is_empty() {
                        None
                    } else {
                        Some(&resolved_pfx_unlock)
                    },
                    DEFAULT_DESCRIPTION,
                )?
            };
            let sig_info = verify_authenticode_signature(
                &msi_path,
                if resolved_thumbprint.is_empty() {
                    None
                } else {
                    Some(&resolved_thumbprint)
                },
                require_trusted_root,
            )?;
            if public_cer_path.is_none() {
                let cer = export_public_cer_from_signed_file(
                    &msi_path,
                    &output_dir.join("BuilderCostStudio-CodeSigning.cer"),
                )?;
                public_cer_path = Some(cer);
            }
            println!(
                "[MSI] Authenticode signature verified: type={}, status={}, thumbprint={}, timestamper={}",
                sig_info.signature_type,
                sig_info.status,
                sig_info.signer_thumbprint,
                if sig_info.timestamper_subject.is_empty() {
                    "none"
                } else {
                    &sig_info.timestamper_subject
                }
            );
            signing_result = SigningResult {
                signed: true,
                thumbprint: sig_info.signer_thumbprint,
                subject: sig_info.signer_subject,
                timestamp_server: msi_tsa,
                status: sig_info.status,
                status_message: sig_info.status_message,
                public_cer_path: public_cer_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
            };
        }
    }

    let sha_hex = sha256_file(&msi_path)?;
    fs::write(&sha_path, format!("{sha_hex}  {msi_name}\n").as_bytes())?;

    let msi_size = fs::metadata(&msi_path)?.len();
    let manifest = json!({
        "product_name": "BuilderCost Studio",
        "version": opts.version,
        "install_scope": "perMachine",
        "windows_service": service_table_info,
        "msi_filename": msi_name,
        "msi_size_bytes": msi_size,
        "msi_sha256": sha_hex,
        "built_at_utc": Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        "total_files": file_entries.len(),
        "msi_file_table_rows": msi_file_count,
        "total_directories": dir_rel_list.len(),
        "total_uncompressed_bytes": total_bytes,
        "area_counts": area_counts,
        "ice_validation": {
            "executed": !opts.skip_ice_validation,
            "error_count": ice_errors,
            "warning_count": ice_warnings.len(),
        },
        "signing": signing_result,
        "staged_exe_smoke_test_passed": true,
        "directories": dir_rel_list,
        "files": file_entries,
    });
    fs::write(
        &manifest_path,
        format!("{}\n", serde_json::to_string_pretty(&manifest)?),
    )?;

    if let Some(copy_dir) = opts.copy_artifact_dir {
        let resolved_copy = if copy_dir.is_absolute() {
            copy_dir
        } else {
            repo_root.join(copy_dir)
        };
        let canon_out = fs::canonicalize(&output_dir).unwrap_or_else(|_| output_dir.clone());
        let canon_copy = fs::canonicalize(&resolved_copy).unwrap_or_else(|_| resolved_copy.clone());
        if canon_copy != canon_out {
            fs::create_dir_all(&resolved_copy)?;
            fs::copy(&msi_path, resolved_copy.join(&msi_name))?;
            fs::copy(
                &sha_path,
                resolved_copy.join(sha_path.file_name().unwrap()),
            )?;
            fs::copy(
                &manifest_path,
                resolved_copy.join(manifest_path.file_name().unwrap()),
            )?;
            if let Some(cer) = public_cer_path.as_ref().filter(|p| p.is_file()) {
                fs::copy(cer, resolved_copy.join(cer.file_name().unwrap()))?;
            }
            println!(
                "[MSI] Copied MSI, SHA-256, manifest & public cert to: {}",
                resolved_copy.display()
            );
        }
    }

    let msi_mb = msi_size as f64 / (1024.0 * 1024.0);
    println!();
    println!("============================================================");
    println!(" MSI Build Complete : {}", msi_path.display());
    println!(
        " Files Counted      : {} files / {} dirs (MSI File table = {})",
        file_entries.len(),
        dir_rel_list.len(),
        msi_file_count
    );
    println!(" ICE Errors         : {ice_errors}");
    println!(
        " Signed             : {} ({})",
        signing_result.signed,
        if signing_result.thumbprint.is_empty() {
            "unsigned"
        } else {
            &signing_result.thumbprint
        }
    );
    println!(" Size               : {msi_mb:.2} MB (single-file EmbedCab)");
    println!(" SHA256             : {sha_hex}");
    println!("============================================================");

    Ok((msi_path, sha_path, manifest_path))
}

/// Execute the staged (and signed, when signing is enabled) executables BEFORE `wix build`
/// so Windows Smart App Control / WDAC / AppLocker blocks (`os error 4551`) or runtime startup
/// regressions fail closed at packaging time rather than producing an MSI that hits Error 1920.
pub fn verify_staged_executables_launchable(stage_dir: &Path) -> Result<()> {
    #[cfg(not(windows))]
    {
        let _ = stage_dir;
        Ok(())
    }

    #[cfg(windows)]
    {
        let svc_exe = stage_dir.join(SERVICE_EXE_NAME);
        let svc_out = command(&svc_exe)
            .arg("--check-only")
            .output()
            .with_context(|| {
                format!(
                    "Failed executing staged {} --check-only (possible Windows Application Control policy block / os error 4551)",
                    svc_exe.display()
                )
            })?;
        let svc_stdout = String::from_utf8_lossy(&svc_out.stdout);
        let svc_stderr = String::from_utf8_lossy(&svc_out.stderr);
        if !svc_out.status.success() {
            bail!(
                "Staged {} --check-only exited with {:?}.\nSTDOUT: {}\nSTDERR: {}",
                svc_exe.display(),
                svc_out.status.code(),
                svc_stdout.trim(),
                svc_stderr.trim()
            );
        }
        let parsed: Value = serde_json::from_str(svc_stdout.trim()).with_context(|| {
            format!(
                "Staged {} --check-only did not emit valid JSON: {}",
                svc_exe.display(),
                svc_stdout.trim()
            )
        })?;
        if parsed.get("rust_native").and_then(Value::as_bool) != Some(true)
            || parsed.get("server_embedded").and_then(Value::as_bool) != Some(true)
            || parsed.get("lean_exe_exists").and_then(Value::as_bool) != Some(true)
        {
            bail!(
                "Staged {} --check-only JSON invariant failed: {}",
                svc_exe.display(),
                parsed
            );
        }

        let lean_exe = stage_dir
            .join("lean_validator")
            .join(".lake")
            .join("build")
            .join("bin")
            .join("buildercost_validator.exe");
        let lean_out = command(&lean_exe).output().with_context(|| {
            format!(
                "Failed executing staged {} (possible Windows Smart App Control / Application Control os error 4551 block)",
                lean_exe.display()
            )
        })?;
        let lean_stderr = String::from_utf8_lossy(&lean_out.stderr);
        if !lean_stderr.contains("Usage: buildercost_validator") {
            bail!(
                "Staged {} smoke probe unexpected output (code={:?}, stderr={})",
                lean_exe.display(),
                lean_out.status.code(),
                lean_stderr.trim()
            );
        }

        println!(
            "[MSI] Verified staged signed executables launch cleanly (zero Smart App Control / os error 4551 blocks): {} --check-only & buildercost_validator.exe.",
            SERVICE_EXE_NAME
        );
        Ok(())
    }
}
