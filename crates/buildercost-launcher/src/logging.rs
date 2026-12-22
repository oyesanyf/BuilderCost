use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use buildercost_core::process::CREATE_NO_WINDOW;

pub const DEFAULT_MAX_LOG_BYTES: u64 = 10 * 1024 * 1024; // 10 MB per log segment

pub struct ServiceLogger {
    log_path: PathBuf,
    max_log_bytes: u64,
    mirror_to_console: bool,
    sync: Mutex<()>,
}

impl ServiceLogger {
    pub fn new(log_dir: impl AsRef<Path>, mirror_to_console: bool) -> Self {
        Self::with_max_bytes(log_dir, DEFAULT_MAX_LOG_BYTES, mirror_to_console)
    }

    pub fn with_max_bytes(
        log_dir: impl AsRef<Path>,
        max_log_bytes: u64,
        mirror_to_console: bool,
    ) -> Self {
        let dir = log_dir.as_ref();
        let _ = fs::create_dir_all(dir);
        Self {
            log_path: dir.join("service.log"),
            max_log_bytes: max_log_bytes.max(1024),
            mirror_to_console,
            sync: Mutex::new(()),
        }
    }

    #[allow(dead_code)]
    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    pub fn log(&self, level: &str, message: &str) {
        let _keep_const = CREATE_NO_WINDOW;
        let line = format!("[{}] [{}] {}", utc_timestamp_millis(), level, message);

        let _guard = self.sync.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.rotate_if_needed();
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
        {
            let _ = writeln!(file, "{line}");
        }

        if self.mirror_to_console {
            crate::win_util::write_console_line(&line, level == "ERROR");
        }
    }

    pub fn info(&self, message: &str) {
        self.log("INFO", message);
    }

    pub fn warn(&self, message: &str) {
        self.log("WARN", message);
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn error(&self, message: &str) {
        self.log("ERROR", message);
    }

    fn rotate_if_needed(&self) -> std::io::Result<()> {
        let Ok(meta) = fs::metadata(&self.log_path) else {
            return Ok(());
        };
        if meta.len() < self.max_log_bytes {
            return Ok(());
        }

        let prev2 = PathBuf::from(format!("{}.2", self.log_path.display()));
        let prev1 = PathBuf::from(format!("{}.1", self.log_path.display()));
        if prev2.exists() {
            let _ = fs::remove_file(&prev2);
        }
        if prev1.exists() {
            fs::rename(&prev1, &prev2)?;
        }
        fs::rename(&self.log_path, &prev1)?;
        Ok(())
    }
}

pub fn utc_timestamp_millis() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs();
    let millis = dur.subsec_millis();
    let (year, month, day, hour, minute, second) = civil_utc_from_epoch_secs(total_secs);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

pub fn utc_timestamp_iso() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let total_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (year, month, day, hour, minute, second) = civil_utc_from_epoch_secs(total_secs);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn civil_utc_from_epoch_secs(total_secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (total_secs / 86_400) as i64;
    let rem = total_secs % 86_400;
    let hour = (rem / 3_600) as u32;
    let minute = ((rem % 3_600) / 60) as u32;
    let second = (rem % 60) as u32;

    // Howard Hinnant's civil_from_days algorithm (days since 1970-01-01)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32, hour, minute, second)
}
