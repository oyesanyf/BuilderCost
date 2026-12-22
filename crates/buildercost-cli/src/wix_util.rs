use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const SERVICE_EXE_NAME: &str = "BuilderCostService.exe";
pub const WINDOWS_SERVICE_NAME: &str = "BuilderCostStudio";
pub const WINDOWS_SERVICE_DISPLAY_NAME: &str = "BuilderCost Studio";
pub const SERVICE_COMPONENT_ID: &str = "BuilderCostServiceComponent";
pub const SERVICE_COMPONENT_GUID: &str = "F2E4D6C8-1A3B-4C5D-8E7F-9A0B1C2D3E4F";
pub const SERVICE_FILE_ID: &str = "Fil_BuilderCostServiceExe";

pub const DEFAULT_SIGN_SUBJECT: &str =
    "CN=BuilderCost Studio (oyesanyf), O=BuilderCost Studio, C=US";
pub const DEFAULT_SIGN_FRIENDLY_NAME: &str = "BuilderCost Studio Code Signing";
pub const DEFAULT_DESCRIPTION: &str =
    "BuilderCost Studio - AI & Lean 4 Construction Cost Estimator";
pub const DEFAULT_INFO_URL: &str = "https://github.com/oyesanyf/BuilderCost";

/// Deterministic UUIDv5 namespace (`7f3b9c42-8e14-4d6f-9a21-6c5e8b40f1a3`) for stable MSI Component GUIDs.
pub const MSI_COMPONENT_NAMESPACE_BYTES: [u8; 16] = [
    0x7f, 0x3b, 0x9c, 0x42, 0x8e, 0x14, 0x4d, 0x6f, 0x9a, 0x21, 0x6c, 0x5e, 0x8b, 0x40, 0xf1, 0xa3,
];
pub const DIRECTORY_CLEANUP_GUID: &str = "D4E7A912-3B6C-48E1-9F20-8A5D1C7E3B49";
pub const WIX_NS: &str = "http://wixtoolset.org/schemas/v4/wxs";

pub const TIMESTAMP_SERVERS: [&str; 3] = [
    "http://timestamp.digicert.com",
    "http://timestamp.sectigo.com",
    "http://time.certum.pl",
];

pub const ALLOWED_DOTENV_NAMES: [&str; 1] = [".env.example"];
pub const FORBIDDEN_STAGE_NAMES: [&str; 2] = [".env", ".env.local"];
pub const FORBIDDEN_STAGE_DIRS: [&str; 7] = [
    "__pycache__",
    ".venv",
    ".git",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    "node_modules",
];
pub const FORBIDDEN_STAGE_SUFFIXES: [&str; 25] = [
    ".db",
    ".db-wal",
    ".db-shm",
    ".sqlite",
    ".sqlite3",
    ".local.env",
    ".pfx",
    ".p12",
    ".key",
    ".pem",
    ".pvk",
    ".spc",
    ".cer",
    ".crt",
    ".msi",
    ".wixpdb",
    ".cab",
    ".pyc",
    ".pyo",
    ".log",
    ".py",
    ".cmd",
    ".bat",
    ".ps1",
    ".cs",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StagedFileEntry {
    pub rel_posix: String,
    pub size: u64,
    pub sha256: String,
    pub dir_id: String,
    pub component_id: String,
    pub component_guid: String,
    pub file_id: String,
    pub registry_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SigningResult {
    pub signed: bool,
    pub thumbprint: String,
    pub subject: String,
    pub timestamp_server: String,
    pub status: String,
    pub status_message: String,
    pub public_cer_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthenticodeInfo {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub status_message: String,
    #[serde(default)]
    pub signature_type: String,
    #[serde(default)]
    pub signer_thumbprint: String,
    #[serde(default)]
    pub signer_subject: String,
    #[serde(default)]
    pub signer_not_before_utc: String,
    #[serde(default)]
    pub signer_not_after_utc: String,
    #[serde(default)]
    pub has_code_signing_eku: bool,
    #[serde(default)]
    pub timestamper_subject: String,
}

/// Pure-Rust FIPS 180-4 SHA-1 digest (used solely for RFC 4122 UUIDv5 Component GUID generation).
pub fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in w[..16].iter_mut().enumerate() {
            let off = i * 4;
            *word = u32::from_be_bytes([
                chunk[off],
                chunk[off + 1],
                chunk[off + 2],
                chunk[off + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

/// Format an uppercase RFC 4122 UUIDv5 string from a 16-byte namespace UUID and name bytes.
pub fn uuidv5_upper(namespace_bytes: &[u8; 16], name: &[u8]) -> String {
    let mut input = Vec::with_capacity(16 + name.len());
    input.extend_from_slice(namespace_bytes);
    input.extend_from_slice(name);
    let digest = sha1_digest(&input);
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0F) | 0x50;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;

    format!(
        "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}

pub fn deterministic_id(prefix: &str, key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(key.to_lowercase().as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("{prefix}_{}", &digest[..16])
}

pub fn deterministic_guid(key: &str) -> String {
    uuidv5_upper(&MSI_COMPONENT_NAMESPACE_BYTES, key.to_lowercase().as_bytes())
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut fh = fs::File::open(path)
        .with_context(|| format!("Failed opening file for SHA-256: {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = fh.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Pure-Rust Base64 decoder (ignores ASCII whitespace; validates alphabet and padding).
pub fn decode_base64(input: &str) -> Result<Vec<u8>> {
    let cleaned: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    if !cleaned.len().is_multiple_of(4) {
        bail!("Invalid Base64 length ({})", cleaned.len());
    }
    let val = |b: u8| -> Result<u8> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(anyhow!("Invalid Base64 byte: 0x{b:02X}")),
        }
    };
    let mut out = Vec::with_capacity((cleaned.len() / 4) * 3);
    let total_chunks = cleaned.len() / 4;
    for (idx, chunk) in cleaned.as_chunks::<4>().0.iter().enumerate() {
        let is_last = idx + 1 == total_chunks;
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        match (chunk[2], chunk[3]) {
            (b'=', b'=') => {
                if !is_last {
                    bail!("Unexpected Base64 padding before final quantum");
                }
                out.push((a << 2) | (b >> 4));
            }
            (c_byte, b'=') => {
                if !is_last {
                    bail!("Unexpected Base64 padding before final quantum");
                }
                let c = val(c_byte)?;
                out.push((a << 2) | (b >> 4));
                out.push((b << 4) | (c >> 2));
            }
            (b'=', _) => {
                bail!("Malformed Base64 padding");
            }
            (c_byte, d_byte) => {
                let c = val(c_byte)?;
                let d = val(d_byte)?;
                out.push((a << 2) | (b >> 4));
                out.push((b << 4) | (c >> 2));
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

fn is_unicode_format_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

/// Normalize a SHA-1 certificate thumbprint (strips spaces, colons, hyphens, and invisible Unicode Cf marks).
pub fn normalize_thumbprint(raw: &str) -> Result<String> {
    let cleaned: String = raw
        .chars()
        .filter(|&ch| !is_unicode_format_char(ch) && !matches!(ch, ' ' | '\t' | '\r' | '\n' | ':' | '-'))
        .collect::<String>()
        .to_ascii_uppercase();
    if cleaned.is_empty() {
        return Ok(String::new());
    }
    if cleaned.len() != 40 || !cleaned.bytes().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F')) {
        bail!(
            "Invalid SHA-1 certificate thumbprint '{}' (expected 40 hex characters after normalization).",
            raw
        );
    }
    Ok(cleaned)
}

pub fn is_forbidden_staged_filename(
    name: &str,
    extra_names: &[&str],
    extra_suffixes: &[&str],
) -> bool {
    let low = name.to_ascii_lowercase();
    if ALLOWED_DOTENV_NAMES.contains(&low.as_str()) {
        return false;
    }
    if low == ".env" || low.starts_with(".env.") {
        return true;
    }
    if FORBIDDEN_STAGE_NAMES.contains(&low.as_str())
        || extra_names.iter().any(|n| n.eq_ignore_ascii_case(&low))
    {
        return true;
    }
    FORBIDDEN_STAGE_SUFFIXES
        .iter()
        .chain(extra_suffixes.iter())
        .any(|sfx| low.ends_with(&sfx.to_ascii_lowercase()))
}

pub fn is_forbidden_staged_dirname(name: &str, extra_dirs: &[&str]) -> bool {
    let low = name.to_ascii_lowercase();
    FORBIDDEN_STAGE_DIRS.contains(&low.as_str())
        || extra_dirs.iter().any(|d| d.eq_ignore_ascii_case(&low))
}

pub fn is_fatal_non_tsa_signtool_error(detail: &str) -> bool {
    let low = detail.to_ascii_lowercase();
    const FATAL_MARKERS: [&str; 11] = [
        "invalid sha1 hash",
        "no certificates were found",
        "specified pfx password is not correct",
        "password is not correct",
        "file not found",
        "cannot find the file",
        "invalid parameter",
        "cannot be signed",
        "0x80070056",
        "0x80092006",
        "0x800b0101",
    ];
    FATAL_MARKERS.iter().any(|m| low.contains(m))
}

pub const AZURE_TRUSTED_SIGNING_TSA: &str = "http://timestamp.acs.microsoft.com";

/// Generate a Win32 `.rc` resource script embedding `VERSIONINFO` metadata and optional
/// application icon (`favicon.ico`) into `BuilderCostService.exe` via Windows SDK `rc.exe`.
pub fn generate_service_rc_source(version: &str, icon_path: Option<&Path>) -> String {
    let clean = version.split('-').next().unwrap_or(version);
    let mut parts = clean.split('.').map(|p| p.parse::<u16>().unwrap_or(0));
    let maj = parts.next().unwrap_or(1);
    let min = parts.next().unwrap_or(0);
    let pat = parts.next().unwrap_or(0);
    let bld = parts.next().unwrap_or(0);
    let ver_str = format!("{maj}.{min}.{pat}.{bld}");

    let icon_line = match icon_path {
        Some(p) => {
            let escaped = p.to_string_lossy().replace('\\', "\\\\");
            format!("1 ICON \"{escaped}\"\r\n")
        }
        None => String::new(),
    };

    format!(
        "#pragma code_page(65001)\r\n\
{icon_line}\
1 VERSIONINFO\r\n\
FILEVERSION {maj},{min},{pat},{bld}\r\n\
PRODUCTVERSION {maj},{min},{pat},{bld}\r\n\
FILEFLAGSMASK 0x3fL\r\n\
FILEFLAGS 0x0L\r\n\
FILEOS 0x40004L\r\n\
FILETYPE 0x1L\r\n\
FILESUBTYPE 0x0L\r\n\
BEGIN\r\n\
    BLOCK \"StringFileInfo\"\r\n\
    BEGIN\r\n\
        BLOCK \"040904B0\"\r\n\
        BEGIN\r\n\
            VALUE \"CompanyName\", \"BuilderCost Studio\\0\"\r\n\
            VALUE \"FileDescription\", \"BuilderCost Studio Native Rust Service & Web UI Host\\0\"\r\n\
            VALUE \"FileVersion\", \"{ver_str}\\0\"\r\n\
            VALUE \"InternalName\", \"BuilderCostService\\0\"\r\n\
            VALUE \"LegalCopyright\", \"Copyright (c) BuilderCost Studio\\0\"\r\n\
            VALUE \"OriginalFilename\", \"BuilderCostService.exe\\0\"\r\n\
            VALUE \"ProductName\", \"BuilderCost Studio\\0\"\r\n\
            VALUE \"ProductVersion\", \"{ver_str}\\0\"\r\n\
        END\r\n\
    END\r\n\
    BLOCK \"VarFileInfo\"\r\n\
    BEGIN\r\n\
        VALUE \"Translation\", 0x0409, 1200\r\n\
    END\r\n\
END\r\n"
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedSigningConfig {
    pub endpoint: String,
    pub account_name: String,
    pub certificate_profile_name: String,
    pub dlib_path: PathBuf,
}

/// Build the SignTool `/dmdf` metadata JSON required by Microsoft Artifact Signing
/// (`Azure.CodeSigning.Dlib.dll`).
pub fn build_trusted_signing_metadata_json(cfg: &TrustedSigningConfig) -> Result<String> {
    let endpoint = cfg.endpoint.trim();
    let account = cfg.account_name.trim();
    let profile = cfg.certificate_profile_name.trim();
    if endpoint.is_empty() || !endpoint.starts_with("https://") {
        bail!(
            "Invalid Microsoft Artifact Signing endpoint '{}' (must start with https://).",
            cfg.endpoint
        );
    }
    if account.is_empty() {
        bail!("Microsoft Artifact Signing account name must not be empty.");
    }
    if profile.is_empty() {
        bail!("Microsoft Artifact Signing certificate profile name must not be empty.");
    }
    let payload = serde_json::json!({
        "Endpoint": endpoint,
        "CodeSigningAccountName": account,
        "CertificateProfileName": profile,
    });
    Ok(serde_json::to_string_pretty(&payload)?)
}

/// Strict allowlist verification of parsed `Get-AuthenticodeSignature` metadata.
#[cfg(test)]
pub fn validate_authenticode_info(
    info: &AuthenticodeInfo,
    target_label: &str,
    expected_thumbprint: Option<&str>,
    now_utc: Option<DateTime<Utc>>,
) -> Result<()> {
    validate_authenticode_info_strict(info, target_label, expected_thumbprint, now_utc, false)
}

/// Strict allowlist verification of parsed `Get-AuthenticodeSignature` metadata with optional
/// public-CA trust enforcement (`require_trusted_root = true` rejects self-signed `UnknownError`).
pub fn validate_authenticode_info_strict(
    info: &AuthenticodeInfo,
    target_label: &str,
    expected_thumbprint: Option<&str>,
    now_utc: Option<DateTime<Utc>>,
    require_trusted_root: bool,
) -> Result<()> {
    let signer_thumb = info.signer_thumbprint.trim();
    if info.signature_type != "Authenticode" || signer_thumb.is_empty() {
        bail!(
            "Authenticode signature missing on {target_label}: {:?}",
            info
        );
    }
    if !info.has_code_signing_eku {
        bail!(
            "Signer certificate lacks Code Signing EKU (1.3.6.1.5.5.7.3.3) on {target_label}: {:?}",
            info
        );
    }

    let now = now_utc.unwrap_or_else(Utc::now);
    let nb_raw = info.signer_not_before_utc.trim();
    let na_raw = info.signer_not_after_utc.trim();
    if !nb_raw.is_empty() && !na_raw.is_empty() {
        let nb = DateTime::parse_from_rfc3339(nb_raw)
            .with_context(|| format!("Invalid signer_not_before_utc '{nb_raw}' on {target_label}"))?
            .with_timezone(&Utc);
        let na = DateTime::parse_from_rfc3339(na_raw)
            .with_context(|| format!("Invalid signer_not_after_utc '{na_raw}' on {target_label}"))?
            .with_timezone(&Utc);
        if now < nb || now > na {
            bail!(
                "Signer certificate is outside its validity period [{nb_raw}, {na_raw}] on {target_label}."
            );
        }
    }

    match info.status.as_str() {
        "Valid" => {}
        "UnknownError" => {
            if require_trusted_root {
                bail!(
                    "Publicly trusted Code Signing certificate required on {target_label}, but signature terminated in an untrusted/self-signed root (Status=UnknownError). Windows 11 Smart App Control requires a publicly trusted Code Signing certificate (e.g., Microsoft Artifact Signing or DigiCert/Sectigo/GlobalSign): {:?}",
                    info
                );
            }
            let msg_low = info.status_message.to_ascii_lowercase();
            let is_untrusted_root = msg_low
                .contains("terminated in a root certificate which is not trusted")
                || msg_low.contains("untrusted root")
                || msg_low.contains("0x800b0109");
            if !is_untrusted_root {
                bail!(
                    "Authenticode signature rejected (UnknownError not due to untrusted self-signed root) on {target_label}: {:?}",
                    info
                );
            }
        }
        _ => {
            bail!(
                "Authenticode signature invalid on {target_label}: {:?}",
                info
            );
        }
    }

    if let Some(exp) = expected_thumbprint {
        let exp_norm = normalize_thumbprint(exp)?;
        if !exp_norm.is_empty() && !signer_thumb.eq_ignore_ascii_case(&exp_norm) {
            bail!(
                "Signer thumbprint mismatch on {target_label}: expected {exp_norm}, got {signer_thumb}"
            );
        }
    }
    Ok(())
}

fn contains_word_token(line_lower: &str, keyword: &str) -> bool {
    let bytes = line_lower.as_bytes();
    let kw = keyword.as_bytes();
    let mut start = 0usize;
    while let Some(pos) = line_lower[start..].find(keyword) {
        let abs = start + pos;
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let after = abs + kw.len();
        if left_ok && after < bytes.len() {
            // Check either `:<ws>*<keyword>\b` or `\b<keyword><ws>+[a-z]+\d+\b`
            let right_is_boundary = !bytes[after].is_ascii_alphanumeric();
            if right_is_boundary {
                // Case 1: preceded by `:` + optional whitespace (e.g., `error ICE03:` or `ICE03 : error ...`)
                let prefix = line_lower[..abs].trim_end();
                if prefix.ends_with(':') {
                    return true;
                }
                // Case 2: followed by whitespace + alphanumeric letters + digits (e.g., `error ICE03`, `warning LGHT1076`)
                let rest = line_lower[after..].trim_start_matches([' ', '\t']);
                if !rest.is_empty() && rest.len() < line_lower[after..].len() {
                    let token: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric())
                        .collect();
                    let alpha_count = token.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
                    let digit_count = token[alpha_count..]
                        .bytes()
                        .take_while(|b| b.is_ascii_digit())
                        .count();
                    if alpha_count > 0
                        && digit_count > 0
                        && alpha_count + digit_count == token.len()
                    {
                        return true;
                    }
                }
            }
        }
        start = abs + kw.len();
    }
    false
}

/// Fail-closed parser for `wix msi validate` output and exit status.
pub fn parse_wix_ice_output(
    returncode: i32,
    stdout: &str,
    stderr: &str,
) -> Result<(usize, Vec<String>)> {
    let mut combined = Vec::new();
    if !stdout.is_empty() {
        combined.extend(stdout.lines().map(ToOwned::to_owned));
    }
    if !stderr.is_empty() {
        combined.extend(stderr.lines().map(ToOwned::to_owned));
    }

    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for line in &combined {
        let low = line.to_ascii_lowercase();
        if contains_word_token(&low, "error") {
            errors.push(line.clone());
        } else if contains_word_token(&low, "warning") {
            warnings.push(line.clone());
        }
    }

    if !errors.is_empty() {
        let preview = errors
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        bail!(
            "WiX ICE validation FAILED with {} error(s) (first 25 shown):\n{}",
            errors.len(),
            preview
        );
    }
    if returncode != 0 {
        let preview = combined
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        bail!("WiX ICE validation exited with non-zero code {returncode}:\n{preview}");
    }
    Ok((errors.len(), warnings))
}

/// Deterministically enumerate every single staged subdirectory and every staged file.
pub fn enumerate_staged_tree(stage_dir: &Path) -> Result<(Vec<String>, Vec<StagedFileEntry>)> {
    let mut dir_rel_set: BTreeSet<String> = BTreeSet::new();
    let mut file_paths: Vec<(String, std::path::PathBuf, String)> = Vec::new();

    let mut seen_ids: HashSet<String> = [
        "INSTALLFOLDER",
        "ProgramDataAppFolder",
        "ApplicationProgramsFolder",
        SERVICE_COMPONENT_ID,
        SERVICE_FILE_ID,
        "StagedDirectoryCleanupComponent",
        "Rem_INSTALLFOLDER",
    ]
    .into_iter()
    .map(ToOwned::to_owned)
    .collect();
    let mut seen_ci_paths: HashSet<String> = HashSet::new();

    fn walk_dir(
        base: &Path,
        current: &Path,
        dir_rel_set: &mut BTreeSet<String>,
        file_paths: &mut Vec<(String, std::path::PathBuf, String)>,
    ) -> Result<()> {
        let mut entries: Vec<_> = fs::read_dir(current)
            .with_context(|| format!("Failed reading staged dir {}", current.display()))?
            .collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());

        for entry in entries {
            let path = entry.path();
            let ft = entry.file_type()?;
            let rel = path
                .strip_prefix(base)
                .expect("walk path must remain under base");
            let rel_posix = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");

            if ft.is_dir() {
                dir_rel_set.insert(rel_posix);
                walk_dir(base, &path, dir_rel_set, file_paths)?;
            } else if ft.is_file() {
                let rel_dir_posix = rel
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(|p| {
                        p.components()
                            .map(|c| c.as_os_str().to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join("/")
                    })
                    .unwrap_or_default();
                file_paths.push((rel_posix, path, rel_dir_posix));
            }
        }
        Ok(())
    }

    walk_dir(stage_dir, stage_dir, &mut dir_rel_set, &mut file_paths)?;

    let dir_rel_list: Vec<String> = dir_rel_set.into_iter().collect();
    for rel_dir in &dir_rel_list {
        let dir_id = deterministic_id("Dir", rel_dir);
        if dir_id.len() > 72 {
            bail!("MSI Directory Identifier exceeds 72 chars: {dir_id}");
        }
        if !seen_ids.insert(dir_id.clone()) {
            bail!("Deterministic Directory ID collision for {rel_dir}: {dir_id}");
        }
        let rem_id = deterministic_id("Rem", rel_dir);
        if rem_id.len() > 72 {
            bail!("MSI RemoveFolder Identifier exceeds 72 chars: {rem_id}");
        }
        if !seen_ids.insert(rem_id.clone()) {
            bail!("Deterministic RemoveFolder ID collision for {rel_dir}: {rem_id}");
        }
    }

    let mut file_entries = Vec::with_capacity(file_paths.len());
    for (rel_posix, fpath, rel_dir_posix) in file_paths {
        let ci_key = rel_posix.to_ascii_lowercase();
        if !seen_ci_paths.insert(ci_key.clone()) {
            bail!("Case-insensitive duplicate file path in staging tree: {rel_posix}");
        }
        let dir_id = if rel_dir_posix.is_empty() {
            "INSTALLFOLDER".to_string()
        } else {
            deterministic_id("Dir", &rel_dir_posix)
        };

        let (component_id, component_guid, file_id, registry_name) =
            if ci_key == SERVICE_EXE_NAME.to_ascii_lowercase() {
                (
                    SERVICE_COMPONENT_ID.to_string(),
                    SERVICE_COMPONENT_GUID.to_string(),
                    SERVICE_FILE_ID.to_string(),
                    "service_host_exe".to_string(),
                )
            } else {
                let comp_id = deterministic_id("Cmp", &rel_posix);
                let comp_guid = deterministic_guid(&rel_posix);
                let file_id = deterministic_id("Fil", &rel_posix);
                let reg_name = deterministic_id("f", &rel_posix);
                for ident in [&comp_id, &file_id] {
                    if ident.len() > 72 {
                        bail!("MSI Identifier exceeds 72 chars: {ident}");
                    }
                    if !seen_ids.insert(ident.clone()) {
                        bail!(
                            "Deterministic MSI Identifier collision for {rel_posix}: {ident}"
                        );
                    }
                }
                (comp_id, comp_guid, file_id, reg_name)
            };

        let size = fs::metadata(&fpath)?.len();
        let sha256 = sha256_file(&fpath)?;
        file_entries.push(StagedFileEntry {
            rel_posix,
            size,
            sha256,
            dir_id,
            component_id,
            component_guid,
            file_id,
            registry_name,
        });
    }

    file_entries.sort_by(|a, b| a.rel_posix.cmp(&b.rel_posix));
    Ok((dir_rel_list, file_entries))
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

#[derive(Debug, Default)]
struct DirTreeNode {
    id: String,
    name: String,
    children: BTreeMap<String, DirTreeNode>,
}

fn write_dir_tree(buf: &mut String, node: &DirTreeNode, indent: usize) {
    let pad = " ".repeat(indent);
    if node.children.is_empty() {
        buf.push_str(&format!(
            "{pad}<Directory Id=\"{}\" Name=\"{}\" />\n",
            xml_escape(&node.id),
            xml_escape(&node.name)
        ));
    } else {
        buf.push_str(&format!(
            "{pad}<Directory Id=\"{}\" Name=\"{}\">\n",
            xml_escape(&node.id),
            xml_escape(&node.name)
        ));
        for child in node.children.values() {
            write_dir_tree(buf, child, indent + 2);
        }
        buf.push_str(&format!("{pad}</Directory>\n"));
    }
}

/// Generate `GeneratedPayload.wxs` deterministically with nested Directories, ComponentGroups, and RemoveFolder rows.
pub fn generate_wix_payload_fragment(
    stage_dir: &Path,
    output_wxs: &Path,
) -> Result<(Vec<String>, Vec<StagedFileEntry>)> {
    let (dir_rel_list, file_entries) = enumerate_staged_tree(stage_dir)?;

    let mut root_dir = DirTreeNode {
        id: "INSTALLFOLDER".to_string(),
        name: String::new(),
        children: BTreeMap::new(),
    };
    let mut dir_ids: BTreeMap<String, String> = BTreeMap::new();
    dir_ids.insert(String::new(), "INSTALLFOLDER".to_string());

    for rel_dir in &dir_rel_list {
        let d_id = deterministic_id("Dir", rel_dir);
        dir_ids.insert(rel_dir.clone(), d_id.clone());

        let parts: Vec<&str> = rel_dir.split('/').collect();
        let mut cursor = &mut root_dir;
        for (idx, part) in parts.iter().enumerate() {
            let is_leaf = idx + 1 == parts.len();
            if is_leaf {
                cursor.children.entry((*part).to_string()).or_insert_with(|| DirTreeNode {
                    id: d_id.clone(),
                    name: (*part).to_string(),
                    children: BTreeMap::new(),
                });
            } else {
                cursor = cursor
                    .children
                    .get_mut(*part)
                    .expect("parent directory must appear before child in sorted list");
            }
        }
    }

    let mut xml = String::with_capacity(16 * 1024);
    xml.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    xml.push_str(&format!("<Wix xmlns=\"{WIX_NS}\">\n"));
    xml.push_str("  <Fragment>\n");

    if root_dir.children.is_empty() {
        xml.push_str("    <DirectoryRef Id=\"INSTALLFOLDER\" />\n");
    } else {
        xml.push_str("    <DirectoryRef Id=\"INSTALLFOLDER\">\n");
        for child in root_dir.children.values() {
            write_dir_tree(&mut xml, child, 6);
        }
        xml.push_str("    </DirectoryRef>\n");
    }

    xml.push_str("    <ComponentGroup Id=\"StagedApplicationFiles\">\n");
    for entry in &file_entries {
        if entry.rel_posix.eq_ignore_ascii_case(SERVICE_EXE_NAME) {
            continue;
        }
        let rel_win = entry.rel_posix.replace('/', "\\");
        xml.push_str(&format!(
            "      <Component Id=\"{}\" Directory=\"{}\" Guid=\"{}\">\n",
            xml_escape(&entry.component_id),
            xml_escape(&entry.dir_id),
            xml_escape(&entry.component_guid),
        ));
        xml.push_str(&format!(
            "        <File Id=\"{}\" Source=\"!(bindpath.StageDir)\\{}\" KeyPath=\"yes\" />\n",
            xml_escape(&entry.file_id),
            xml_escape(&rel_win),
        ));
        xml.push_str("      </Component>\n");
    }
    xml.push_str("    </ComponentGroup>\n");

    xml.push_str("    <ComponentGroup Id=\"StagedDirectoryCleanup\">\n");
    xml.push_str(&format!(
        "      <Component Id=\"StagedDirectoryCleanupComponent\" Directory=\"INSTALLFOLDER\" Guid=\"{DIRECTORY_CLEANUP_GUID}\">\n"
    ));
    xml.push_str(
        "        <RemoveFolder Id=\"Rem_INSTALLFOLDER\" Directory=\"INSTALLFOLDER\" On=\"uninstall\" />\n",
    );
    for rel_dir in &dir_rel_list {
        let d_id = &dir_ids[rel_dir];
        let rem_id = deterministic_id("Rem", rel_dir);
        xml.push_str(&format!(
            "        <RemoveFolder Id=\"{}\" Directory=\"{}\" On=\"uninstall\" />\n",
            xml_escape(&rem_id),
            xml_escape(d_id),
        ));
    }
    xml.push_str(
        "        <RegistryValue Root=\"HKLM\" Key=\"Software\\BuilderCostStudio\" Name=\"DirectoriesInstalled\" Type=\"integer\" Value=\"1\" KeyPath=\"yes\" />\n",
    );
    xml.push_str("      </Component>\n");
    xml.push_str("    </ComponentGroup>\n");
    xml.push_str("  </Fragment>\n");
    xml.push_str("</Wix>\n");

    if let Some(parent) = output_wxs.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(output_wxs, xml.as_bytes())
        .with_context(|| format!("Failed writing {}", output_wxs.display()))?;

    Ok((dir_rel_list, file_entries))
}
