use std::io::Write;
use std::path::Path;

pub fn is_safe_loopback_http_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }

    let lower = trimmed.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("http://") else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }

    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }

    let (host, port_opt) = if let Some((h, p_str)) = authority.rsplit_once(':') {
        if p_str.is_empty() {
            return false;
        }
        let Ok(p) = p_str.parse::<u16>() else {
            return false;
        };
        if p == 0 {
            return false;
        }
        (h, Some(p))
    } else {
        (authority, None)
    };

    let _ = port_opt;
    host == "127.0.0.1" || host == "localhost"
}

#[cfg(windows)]
pub fn write_console_text(text: &str, stderr: bool) {
    use std::mem::ManuallyDrop;
    use std::os::windows::io::{FromRawHandle, RawHandle};
    use std::sync::OnceLock;
    use windows::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows::Win32::System::Console::{
        AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };

    static ATTACHED: OnceLock<bool> = OnceLock::new();

    let std_id = if stderr {
        STD_ERROR_HANDLE
    } else {
        STD_OUTPUT_HANDLE
    };

    let initial_handle = unsafe { GetStdHandle(std_id) };
    let has_valid_handle = matches!(
        initial_handle,
        Ok(h) if !h.is_invalid() && !h.0.is_null() && h != INVALID_HANDLE_VALUE
    );

    if has_valid_handle {
        if stderr {
            let mut err = std::io::stderr();
            let _ = err.write_all(text.as_bytes());
            let _ = err.flush();
        } else {
            let mut out = std::io::stdout();
            let _ = out.write_all(text.as_bytes());
            let _ = out.flush();
        }
        return;
    }

    // Never call AllocConsole(). Only attach to an existing parent console if present.
    let attached = *ATTACHED.get_or_init(|| unsafe { AttachConsole(ATTACH_PARENT_PROCESS).is_ok() });
    if !attached {
        return;
    }

    if let Ok(h) = unsafe { GetStdHandle(std_id) } {
        if !h.is_invalid() && !h.0.is_null() && h != INVALID_HANDLE_VALUE {
            let mut f = ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(h.0 as RawHandle) });
            let _ = f.write_all(text.as_bytes());
            let _ = f.flush();
        }
    }
}

#[cfg(not(windows))]
pub fn write_console_text(text: &str, stderr: bool) {
    if stderr {
        let mut err = std::io::stderr();
        let _ = err.write_all(text.as_bytes());
        let _ = err.flush();
    } else {
        let mut out = std::io::stdout();
        let _ = out.write_all(text.as_bytes());
        let _ = out.flush();
    }
}

pub fn write_console_line(line: &str, stderr: bool) {
    let mut buf = String::with_capacity(line.len() + 1);
    buf.push_str(line);
    buf.push('\n');
    write_console_text(&buf, stderr);
}

#[cfg(windows)]
pub fn launch_default_browser(url: &str) -> anyhow::Result<()> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW};

    if !is_safe_loopback_http_url(url) {
        anyhow::bail!("Refusing to launch non-loopback URL: {url}");
    }

    let op = HSTRING::from("open");
    let target = HSTRING::from(url);
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        lpVerb: PCWSTR(op.as_ptr()),
        lpFile: PCWSTR(target.as_ptr()),
        nShow: 1, // SW_SHOWNORMAL
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut sei) }
        .map_err(|e| anyhow::anyhow!("ShellExecuteExW failed launching browser: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
pub fn launch_default_browser(url: &str) -> anyhow::Result<()> {
    if !is_safe_loopback_http_url(url) {
        anyhow::bail!("Refusing to launch non-loopback URL: {url}");
    }
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = buildercost_core::process::command(opener).arg(url).spawn()?;
    Ok(())
}

#[cfg(windows)]
pub struct WinJobObject {
    handle: windows::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for WinJobObject {}
#[cfg(windows)]
unsafe impl Sync for WinJobObject {}

#[cfg(windows)]
impl WinJobObject {
    pub fn create_kill_on_close() -> Option<Self> {
        use std::mem::size_of;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        let job = unsafe { CreateJobObjectW(None, None) }.ok()?;
        if job.is_invalid() || job.0.is_null() {
            return None;
        }

        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

        let ok = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok.is_err() {
            unsafe {
                let _ = CloseHandle(job);
            }
            return None;
        }
        Some(Self { handle: job })
    }

    pub fn assign_child(&self, child: &std::process::Child) {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::AssignProcessToJobObject;

        let raw = child.as_raw_handle();
        let proc_handle = HANDLE(raw);
        unsafe {
            let _ = AssignProcessToJobObject(self.handle, proc_handle);
        }
    }
}

#[cfg(windows)]
impl Drop for WinJobObject {
    fn drop(&mut self) {
        use windows::Win32::Foundation::CloseHandle;
        if !self.handle.is_invalid() && !self.handle.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(not(windows))]
pub struct WinJobObject;

#[cfg(not(windows))]
impl WinJobObject {
    pub fn create_kill_on_close() -> Option<Self> {
        Some(Self)
    }

    pub fn assign_child(&self, _child: &std::process::Child) {}
}

fn is_product_code_guid(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 38 || bytes[0] != b'{' || bytes[37] != b'}' {
        return false;
    }
    for (idx, &b) in bytes[1..37].iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

#[cfg(windows)]
pub fn uninstall_legacy_per_user_msi() -> i32 {
    use std::collections::BTreeSet;
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
        KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    };

    let mut product_codes = BTreeSet::new();
    let base_subkey = HSTRING::from(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall");

    for view_flag in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        let mut h_uninstall = HKEY::default();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                &base_subkey,
                Some(0),
                KEY_READ | view_flag,
                &mut h_uninstall,
            )
        };
        if rc != ERROR_SUCCESS {
            continue;
        }

        let mut idx = 0_u32;
        loop {
            let mut name_buf = [0_u16; 256];
            let mut name_len = name_buf.len() as u32;
            let enum_rc = unsafe {
                RegEnumKeyExW(
                    h_uninstall,
                    idx,
                    Some(PWSTR(name_buf.as_mut_ptr())),
                    &mut name_len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            idx += 1;
            if enum_rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if enum_rc != ERROR_SUCCESS {
                continue;
            }

            let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            if !is_product_code_guid(&sub_name) {
                continue;
            }

            let entry_path = HSTRING::from(format!(
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{sub_name}"
            ));
            let mut h_entry = HKEY::default();
            let entry_rc = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    &entry_path,
                    Some(0),
                    KEY_READ | view_flag,
                    &mut h_entry,
                )
            };
            if entry_rc != ERROR_SUCCESS {
                continue;
            }

            let display_name = read_reg_string(h_entry, "DisplayName");
            let win_installer = read_reg_dword_or_int(h_entry, "WindowsInstaller");
            unsafe {
                let _ = RegCloseKey(h_entry);
            }

            if win_installer == Some(1)
                && display_name
                    .as_deref()
                    .is_some_and(|d| d.eq_ignore_ascii_case("BuilderCost Studio"))
            {
                product_codes.insert(sub_name);
            }
        }

        unsafe {
            let _ = RegCloseKey(h_uninstall);
        }
    }

    for code in product_codes {
        write_console_line(
            &format!("Uninstalling legacy per-user BuilderCost Studio MSI: {code}"),
            false,
        );
        let _ = buildercost_core::process::command("msiexec.exe")
            .args(["/x", &code, "/qn", "/norestart"])
            .status();
    }
    0
}

#[cfg(windows)]
fn read_reg_string(hkey: windows::Win32::System::Registry::HKEY, name: &str) -> Option<String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegQueryValueExW, REG_SZ, REG_VALUE_TYPE};

    let val_name = HSTRING::from(name);
    let mut val_type = REG_VALUE_TYPE::default();
    let mut buf = vec![0_u8; 512];
    let mut buf_len = buf.len() as u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            &val_name,
            None,
            Some(&mut val_type),
            Some(buf.as_mut_ptr()),
            Some(&mut buf_len),
        )
    };
    if rc != ERROR_SUCCESS || val_type != REG_SZ || buf_len < 2 {
        return None;
    }
    let words_len = (buf_len as usize) / 2;
    let mut words = Vec::with_capacity(words_len);
    for i in 0..words_len {
        words.push(u16::from_le_bytes([buf[i * 2], buf[i * 2 + 1]]));
    }
    while words.last() == Some(&0) {
        words.pop();
    }
    Some(String::from_utf16_lossy(&words))
}

#[cfg(windows)]
fn read_reg_dword_or_int(hkey: windows::Win32::System::Registry::HKEY, name: &str) -> Option<u32> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegQueryValueExW, REG_DWORD, REG_SZ, REG_VALUE_TYPE};

    let val_name = HSTRING::from(name);
    let mut val_type = REG_VALUE_TYPE::default();
    let mut buf = vec![0_u8; 64];
    let mut buf_len = buf.len() as u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            &val_name,
            None,
            Some(&mut val_type),
            Some(buf.as_mut_ptr()),
            Some(&mut buf_len),
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    if val_type == REG_DWORD && buf_len >= 4 {
        return Some(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]));
    }
    if val_type == REG_SZ && buf_len >= 2 {
        return read_reg_string(hkey, name)?.trim().parse::<u32>().ok();
    }
    None
}

#[cfg(not(windows))]
pub fn uninstall_legacy_per_user_msi() -> i32 {
    let _ = is_product_code_guid("{00000000-0000-0000-0000-000000000000}");
    0
}

/// Inspect the PE OptionalHeader Subsystem field of a Windows executable.
/// Returns `2` for `IMAGE_SUBSYSTEM_WINDOWS_GUI` and `3` for `IMAGE_SUBSYSTEM_WINDOWS_CUI`.
#[allow(dead_code)]
pub fn pe_subsystem_of_file(path: &Path) -> anyhow::Result<u16> {
    let data = std::fs::read(path)?;
    if data.len() < 0x40 || &data[0..2] != b"MZ" {
        anyhow::bail!("Not a valid MZ executable: {}", path.display());
    }
    let e_lfanew = u32::from_le_bytes([data[0x3C], data[0x3D], data[0x3E], data[0x3F]]) as usize;
    if e_lfanew + 24 > data.len() || &data[e_lfanew..e_lfanew + 4] != b"PE\0\0" {
        anyhow::bail!("Missing PE signature in {}", path.display());
    }
    let opt_offset = e_lfanew + 24;
    if opt_offset + 70 > data.len() {
        anyhow::bail!("Truncated PE optional header in {}", path.display());
    }
    let magic = u16::from_le_bytes([data[opt_offset], data[opt_offset + 1]]);
    if magic != 0x10B && magic != 0x20B {
        anyhow::bail!("Unsupported PE optional header magic 0x{magic:04x}");
    }
    // Offset 68 in both PE32 and PE32+ Optional Header is `Subsystem` (WORD).
    let subsys = u16::from_le_bytes([data[opt_offset + 68], data[opt_offset + 69]]);
    Ok(subsys)
}
