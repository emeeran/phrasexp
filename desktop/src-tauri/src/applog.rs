//! Persistent, rotating file log (4.1). The app lives in the tray, so stderr is
//! discarded for normal launches: errors used to vanish without a trace. Every
//! `log_error!` / `log_warn!` / `log_info!` line goes to stderr *and* to
//! `<app data>/logs/phrasexp.log`, rotated at 1 MB with two older files kept.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const MAX_BYTES: u64 = 1024 * 1024;
const KEEP: usize = 2; // phrasexp.log.1, phrasexp.log.2
const FILE: &str = "phrasexp.log";

static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Start writing to `<data_dir>/logs`. Before this (or if it fails) lines go to stderr only.
pub fn init(data_dir: &Path) {
    let dir = data_dir.join("logs");
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = LOG_DIR.set(dir);
    }
}

/// Folder holding the log files, once initialized.
pub fn dir() -> Option<&'static Path> {
    LOG_DIR.get().map(PathBuf::as_path)
}

pub fn error(msg: &str) {
    write("ERROR", msg);
}
pub fn warn(msg: &str) {
    write("WARN", msg);
}
pub fn info(msg: &str) {
    write("INFO", msg);
}
pub fn debug(msg: &str) {
    write("DEBUG", msg);
}

fn write(level: &str, msg: &str) {
    eprintln!("[phrasexp] {msg}");
    let Some(dir) = LOG_DIR.get() else { return };
    let _g = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = dir.join(FILE);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() >= MAX_BYTES) {
        rotate(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        let _ = writeln!(f, "{ts} {level:5} {msg}");
    }
}

fn rotate(dir: &Path) {
    let name = |i: usize| if i == 0 { dir.join(FILE) } else { dir.join(format!("{FILE}.{i}")) };
    let _ = std::fs::remove_file(name(KEEP));
    for i in (0..KEEP).rev() {
        let _ = std::fs::rename(name(i), name(i + 1));
    }
}

/// The last `n` lines of the current log file (for the diagnostics view).
pub fn tail(n: usize) -> Vec<String> {
    let Some(dir) = LOG_DIR.get() else { return Vec::new() };
    let text = std::fs::read_to_string(dir.join(FILE)).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].iter().map(|s| s.to_string()).collect()
}

/// `log_error!("…{x}")` — format, then log at ERROR.
#[macro_export]
macro_rules! log_error {
    ($($t:tt)*) => { $crate::applog::error(&format!($($t)*)) };
}
/// `log_warn!("…")` — format, then log at WARN.
#[macro_export]
macro_rules! log_warn {
    ($($t:tt)*) => { $crate::applog::warn(&format!($($t)*)) };
}
/// `log_info!("…")` — format, then log at INFO.
#[macro_export]
macro_rules! log_info {
    ($($t:tt)*) => { $crate::applog::info(&format!($($t)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotate_keeps_two_older_files() {
        let dir = std::env::temp_dir().join(format!("phrasexp-log-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for gen in ["a", "b", "c", "d"] {
            std::fs::write(dir.join(FILE), gen).unwrap();
            rotate(&dir);
        }
        let read = |n: &str| std::fs::read_to_string(dir.join(n)).ok();
        assert_eq!(read(FILE), None);
        assert_eq!(read("phrasexp.log.1").as_deref(), Some("d"));
        assert_eq!(read("phrasexp.log.2").as_deref(), Some("c"));
        assert_eq!(read("phrasexp.log.3"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
