use std::ffi::OsStr;

/// Win32 process creation flag that suppresses console/DOS window creation.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Create a `std::process::Command` with `CREATE_NO_WINDOW` unconditionally enforced on Windows.
pub fn command<S: AsRef<OsStr>>(program: S) -> std::process::Command {
    #[allow(clippy::disallowed_methods)]
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Create a `tokio::process::Command` with `CREATE_NO_WINDOW` unconditionally enforced on Windows
/// and `kill_on_drop(true)` so timed-out child processes are terminated cleanly when dropped.
pub fn tokio_command<S: AsRef<OsStr>>(program: S) -> tokio::process::Command {
    #[allow(clippy::disallowed_methods)]
    let mut cmd = tokio::process::Command::new(program);
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().and_then(|n| n.to_str()) == Some("target") {
                    continue;
                }
                collect_rs_files(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }

    #[test]
    fn audit_no_raw_command_new_outside_process_rs() {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let crates_dir = manifest_dir
            .parent()
            .expect("buildercost-core must live under crates/");
        let mut rs_files = Vec::new();
        collect_rs_files(crates_dir, &mut rs_files);
        assert!(
            !rs_files.is_empty(),
            "Expected .rs files under {}",
            crates_dir.display()
        );

        let forbidden_needle = ["Command", "::new"].concat();
        let mut violations = Vec::new();
        let mut found_process_rs = false;

        for file in rs_files {
            let is_process_rs = file.ends_with(Path::new("src").join("process.rs"));
            let content = fs::read_to_string(&file)
                .unwrap_or_else(|e| panic!("Failed to read {}: {e}", file.display()));

            if is_process_rs {
                found_process_rs = true;
                assert!(
                    content.contains("0x0800_0000") || content.contains("0x08000000"),
                    "process.rs must define CREATE_NO_WINDOW (0x08000000)"
                );
                assert!(
                    content.contains("creation_flags(CREATE_NO_WINDOW)"),
                    "process.rs must invoke .creation_flags(CREATE_NO_WINDOW)"
                );
                assert!(
                    content.contains("kill_on_drop(true)"),
                    "process.rs must enforce .kill_on_drop(true) on tokio_command"
                );
                continue;
            }

            if content.contains(&forbidden_needle) {
                violations.push(file.display().to_string());
            }
        }

        assert!(found_process_rs, "Audit must locate src/process.rs");
        assert!(
            violations.is_empty(),
            "Forbidden direct Command::new usage found outside process.rs: {:?}",
            violations
        );
    }

    #[test]
    fn wrapper_builders_construct_commands() {
        let _std_cmd = command("echo");
        let _tokio_cmd = tokio_command("echo");
    }
}
